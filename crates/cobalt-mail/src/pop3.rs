//! The POP3 side of the incoming server.
//!
//! POP3 is a much smaller protocol than IMAP: one mailbox, no flags, no
//! folders, no server-side move. What it can do is listed here and the rest
//! reports [`MailError::Unsupported`] rather than pretending
//! (`design/07_data_model.md` §6.1 allows either protocol, so both have to be
//! honest about what they offer).
//!
//! The protocol is simple enough to speak directly, which avoids a dependency
//! for a handful of line-oriented commands.

use cobalt_core::models::common::MailEncryption;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::error::{MailError, MailResult};
use crate::message::{parse_message, parse_summary, FetchedMessage, HeaderSummary};
use crate::Credentials;

/// How many header lines to ask for when listing.
///
/// `TOP <n> 0` returns the header block and no body, which is all the listing
/// needs and keeps a mailbox of large mails cheap to sync.
const HEADER_ONLY: u32 = 0;

/// A POP3 conversation, either plain or over TLS.
pub struct Pop3Session {
    stream: Stream,
}

/// The transport, kept behind one type so the command helpers are written
/// once. The TLS variant is boxed for the same reason as the IMAP one.
enum Stream {
    Plain(BufReader<TcpStream>),
    Tls(Box<BufReader<async_native_tls::TlsStream<TcpStream>>>),
}

impl Stream {
    /// Send one command and read its single-line reply.
    async fn command(&mut self, line: &str) -> MailResult<String> {
        match self {
            Self::Plain(stream) => exchange(stream, line).await,
            Self::Tls(stream) => exchange(stream, line).await,
        }
    }

    /// Send one command and read a reply terminated by a lone dot.
    async fn multiline(&mut self, line: &str) -> MailResult<Vec<u8>> {
        match self {
            Self::Plain(stream) => exchange_multiline(stream, line).await,
            Self::Tls(stream) => exchange_multiline(stream, line).await,
        }
    }
}

impl Pop3Session {
    /// Connect and authenticate with USER/PASS.
    ///
    /// # Errors
    /// [`MailError::Connect`] or [`MailError::Authenticate`].
    pub async fn open(credentials: Credentials<'_>) -> MailResult<Self> {
        let config = credentials.config;
        let socket = TcpStream::connect((config.host.as_str(), config.port))
            .await
            .map_err(|error| MailError::Connect(error.to_string()))?;

        let mut stream = match config.encryption {
            MailEncryption::None => Stream::Plain(BufReader::new(socket)),
            // 最初から暗号化されている口（既定では995）。
            MailEncryption::SslTls => Stream::Tls(Box::new(BufReader::new(
                wrap(config.host.as_str(), socket).await?,
            ))),
            // 平文で開く口（既定では110）を、挨拶を受けてから切り替える。
            // **いきなり握手してはならない**——サーバの平文の挨拶を TLS の
            // 返事として読もうとして失敗する（`imap.rs` の同じ箇所を参照）。
            MailEncryption::Starttls => Stream::Tls(Box::new(BufReader::new(
                upgrade(config.host.as_str(), socket).await?,
            ))),
        };

        // 挨拶は促さずに届く。STARTTLS のときは切り替えの前に読んである。
        if config.encryption != MailEncryption::Starttls {
            read_status(&mut stream).await?;
        }
        stream
            .command(&format!("USER {}", config.username))
            .await
            .map_err(|error| MailError::Authenticate(error.to_string()))?;
        stream
            .command(&format!("PASS {}", credentials.password))
            .await
            .map_err(|error| MailError::Authenticate(error.to_string()))?;
        Ok(Self { stream })
    }

    /// The headers of the mailbox, newest last.
    ///
    /// POP3 numbers messages within the session and offers UIDL for a stable
    /// identifier; the UIDL value is what cobalt stores, and the session
    /// number is resolved from it each time.
    ///
    /// # Errors
    /// [`MailError::Protocol`] when the server answers unexpectedly.
    pub async fn headers_since(
        &mut self,
        since_uid: Option<&str>,
        limit: usize,
    ) -> MailResult<Vec<HeaderSummary>> {
        let numbering = self.uid_list().await?;
        // Everything after the one already held; without one, the last page.
        let start = match since_uid {
            Some(uid) => numbering
                .iter()
                .position(|(_, held)| held == uid)
                .map_or(0, |at| at + 1),
            None => numbering.len().saturating_sub(limit),
        };

        let mut summaries = Vec::new();
        for (number, uid) in numbering.iter().skip(start).take(limit) {
            let raw = self
                .stream
                .multiline(&format!("TOP {number} {HEADER_ONLY}"))
                .await?;
            // POP3 keeps no read state, so a fetched mail is reported unread
            // and cobalt's own record is what the screen goes by.
            summaries.push(parse_summary(uid, &raw, false, None));
        }
        Ok(summaries)
    }

    /// One whole message.
    ///
    /// # Errors
    /// [`MailError::NotFound`] when the identifier is no longer in the
    /// mailbox.
    pub async fn fetch_message(&mut self, uid: &str) -> MailResult<FetchedMessage> {
        let number = self.number_of(uid).await?;
        let raw = self.stream.multiline(&format!("RETR {number}")).await?;
        Ok(parse_message(uid, &raw, true))
    }

    /// Delete a message from the mailbox.
    ///
    /// # Errors
    /// [`MailError::NotFound`] when the identifier is unknown.
    pub async fn delete_message(&mut self, uid: &str) -> MailResult<()> {
        let number = self.number_of(uid).await?;
        self.stream.command(&format!("DELE {number}")).await?;
        Ok(())
    }

    /// The session number that currently carries `uid`.
    async fn number_of(&mut self, uid: &str) -> MailResult<u32> {
        self.uid_list()
            .await?
            .into_iter()
            .find(|(_, held)| held == uid)
            .map(|(number, _)| number)
            .ok_or(MailError::NotFound)
    }

    /// `UIDL` — every message as (session number, stable identifier).
    async fn uid_list(&mut self) -> MailResult<Vec<(u32, String)>> {
        let raw = self.stream.multiline("UIDL").await?;
        let text = String::from_utf8_lossy(&raw);
        Ok(text
            .lines()
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                let number = parts.next()?.parse().ok()?;
                Some((number, parts.next()?.to_string()))
            })
            .collect())
    }

    /// Say goodbye, which is also what commits any `DELE`.
    pub async fn close(mut self) {
        let _ = self.stream.command("QUIT").await;
    }
}

/// Write one command and read the status line.
async fn exchange<S>(stream: &mut BufReader<S>, line: &str) -> MailResult<String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    stream
        .write_all(format!("{line}\r\n").as_bytes())
        .await
        .map_err(|error| MailError::Protocol(error.to_string()))?;
    stream
        .flush()
        .await
        .map_err(|error| MailError::Protocol(error.to_string()))?;
    read_line(stream).await
}

/// Write one command and read until the terminating dot.
async fn exchange_multiline<S>(stream: &mut BufReader<S>, line: &str) -> MailResult<Vec<u8>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    exchange(stream, line).await?;

    let mut collected = Vec::new();
    loop {
        let mut buffer = String::new();
        let read = stream
            .read_line(&mut buffer)
            .await
            .map_err(|error| MailError::Protocol(error.to_string()))?;
        if read == 0 {
            return Err(MailError::Protocol("応答が途中で終わりました".into()));
        }
        let trimmed = buffer.trim_end_matches(['\r', '\n']);
        if trimmed == "." {
            break;
        }
        // A leading dot is doubled on the wire (RFC 1939 §3).
        let unstuffed = trimmed.strip_prefix('.').unwrap_or(trimmed);
        collected.extend_from_slice(unstuffed.as_bytes());
        collected.extend_from_slice(b"\r\n");
    }
    Ok(collected)
}

/// Read one status line, turning `-ERR` into an error.
async fn read_line<S>(stream: &mut BufReader<S>) -> MailResult<String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut buffer = String::new();
    let read = stream
        .read_line(&mut buffer)
        .await
        .map_err(|error| MailError::Protocol(error.to_string()))?;
    if read == 0 {
        return Err(MailError::Protocol("応答がありません".into()));
    }
    let line = buffer.trim_end_matches(['\r', '\n']).to_string();
    if let Some(reason) = line.strip_prefix("-ERR") {
        return Err(MailError::Protocol(reason.trim().to_string()));
    }
    Ok(line)
}

/// Begin encryption on a socket that is already speaking TLS.
async fn wrap(host: &str, socket: TcpStream) -> MailResult<async_native_tls::TlsStream<TcpStream>> {
    async_native_tls::TlsConnector::new()
        .connect(host, socket)
        .await
        .map_err(|error| MailError::Connect(error.to_string()))
}

/// Ask a plaintext POP3 connection to switch to TLS, then switch (RFC 2595 §4).
///
/// The greeting is consumed here, so the caller must not read it again.
async fn upgrade(
    host: &str,
    socket: TcpStream,
) -> MailResult<async_native_tls::TlsStream<TcpStream>> {
    use tokio::io::AsyncWriteExt;

    let mut reader = BufReader::new(socket);
    // 挨拶。`-ERR` なら `read_line` が理由を添えて返す。
    read_line(&mut reader).await?;
    reader
        .get_mut()
        .write_all(b"STLS\r\n")
        .await
        .map_err(|error| MailError::Connect(error.to_string()))?;
    let answer = read_line(&mut reader).await?;
    if !answer.starts_with("+OK") {
        return Err(MailError::Connect(format!(
            "STLS を受け付けませんでした: {}",
            answer.trim()
        )));
    }
    wrap(host, reader.into_inner()).await
}

/// Read the greeting.
async fn read_status(stream: &mut Stream) -> MailResult<String> {
    match stream {
        Stream::Plain(inner) => read_line(inner).await,
        Stream::Tls(inner) => read_line(inner).await,
    }
}

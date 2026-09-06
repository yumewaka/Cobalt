//! The IMAP side of the incoming server.
//!
//! One session holds one authenticated connection and reselects folders as
//! needed. UIDs, not sequence numbers, identify messages everywhere: a
//! sequence number shifts when anything is expunged, and cobalt stores the
//! identifier between syncs (`design/07_data_model.md` §6.3).

use async_imap::types::{Fetch, Flag, Name};
use async_imap::Session as RawSession;
use async_native_tls::TlsStream;
use cobalt_core::models::common::MailEncryption;
use cobalt_core::models::mail::MailFolderRole;
use futures::StreamExt;
use tokio::net::TcpStream;

use crate::error::{MailError, MailResult};
use crate::message::{parse_message, parse_summary, FetchedMessage, HeaderSummary, RemoteFolder};
use crate::Credentials;

/// Either a plain or a TLS-wrapped connection.
///
/// With its `runtime-tokio` feature `async-imap` speaks tokio's own
/// `AsyncRead`/`AsyncWrite`, so the sockets go in as they are.
/// The TLS variant is much the larger of the two; boxing it keeps the enum
/// small, and a connection is set up once per session either way.
enum Transport {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

/// An authenticated IMAP conversation.
pub struct ImapSession {
    session: Kind,
    /// Which folder is currently selected, so a reselect is skipped when the
    /// caller stays in one place.
    selected: Option<String>,
}

/// The session, one variant per transport.
enum Kind {
    Plain(Box<RawSession<TcpStream>>),
    Tls(Box<RawSession<TlsStream<TcpStream>>>),
}

/// Run the same expression against whichever transport is in use.
///
/// The two session types are distinct and share no trait that covers the
/// commands, so the alternative is writing every call twice.
macro_rules! on_session {
    ($self:expr, $session:ident => $body:expr) => {
        match &mut $self.session {
            Kind::Plain($session) => $body,
            Kind::Tls($session) => $body,
        }
    };
}

impl ImapSession {
    /// Connect, negotiate TLS as configured, and log in.
    ///
    /// # Errors
    /// [`MailError::Connect`] or [`MailError::Authenticate`].
    pub async fn open(credentials: Credentials<'_>) -> MailResult<Self> {
        let config = credentials.config;
        let transport = connect(&config.host, config.port, config.encryption).await?;

        let session = match transport {
            Transport::Plain(stream) => {
                let client = async_imap::Client::new(stream);
                Kind::Plain(Box::new(
                    client
                        .login(&config.username, credentials.password)
                        .await
                        .map_err(|(error, _)| MailError::Authenticate(error.to_string()))?,
                ))
            }
            Transport::Tls(stream) => {
                let client = async_imap::Client::new(*stream);
                Kind::Tls(Box::new(
                    client
                        .login(&config.username, credentials.password)
                        .await
                        .map_err(|(error, _)| MailError::Authenticate(error.to_string()))?,
                ))
            }
        };
        Ok(Self {
            session,
            selected: None,
        })
    }

    /// Every folder the account holds.
    ///
    /// # Errors
    /// [`MailError::Protocol`] when the listing fails.
    pub async fn folders(&mut self) -> MailResult<Vec<RemoteFolder>> {
        let names: Vec<Name> = on_session!(self, session => {
            let mut stream = session
                .list(Some(""), Some("*"))
                .await
                .map_err(|error| MailError::Protocol(error.to_string()))?;
            let mut collected = Vec::new();
            while let Some(name) = stream.next().await {
                collected.push(name.map_err(|error| MailError::Protocol(error.to_string()))?);
            }
            collected
        });

        Ok(names
            .into_iter()
            .map(|name| RemoteFolder {
                role: role_of(name.name(), name.attributes()),
                remote_name: name.name().to_string(),
            })
            .collect())
    }

    /// Select `folder`, unless it is already selected.
    async fn select(&mut self, folder: &str) -> MailResult<()> {
        if self.selected.as_deref() == Some(folder) {
            return Ok(());
        }
        on_session!(self, session => {
            session
                .select(folder)
                .await
                .map_err(|error| MailError::Protocol(error.to_string()))?
        });
        self.selected = Some(folder.to_string());
        Ok(())
    }

    /// The newest headers of `folder`, or everything after `since_uid`.
    ///
    /// # Errors
    /// [`MailError::Protocol`] when the fetch fails.
    pub async fn headers_since(
        &mut self,
        folder: &str,
        since_uid: Option<&str>,
        limit: usize,
    ) -> MailResult<Vec<HeaderSummary>> {
        self.select(folder).await?;

        // `<uid>:*` asks for everything at or beyond that identifier, which is
        // how an incremental sync is expressed; without one, take the tail.
        let range = match since_uid.and_then(|uid| uid.parse::<u32>().ok()) {
            Some(uid) => format!("{}:*", uid.saturating_add(1)),
            None => format!("1:{limit}"),
        };
        let query = "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER])";

        let fetches: Vec<Fetch> = on_session!(self, session => {
            let mut stream = session
                .uid_fetch(&range, query)
                .await
                .map_err(|error| MailError::Protocol(error.to_string()))?;
            let mut collected = Vec::new();
            while let Some(item) = stream.next().await {
                collected.push(item.map_err(|error| MailError::Protocol(error.to_string()))?);
            }
            collected
        });

        let mut summaries: Vec<HeaderSummary> = fetches
            .iter()
            .filter_map(|fetch| {
                let uid = fetch.uid?;
                let header = fetch.header()?;
                Some(parse_summary(
                    &uid.to_string(),
                    header,
                    fetch.flags().any(|flag| flag == Flag::Seen),
                    fetch.size.map(u64::from),
                ))
            })
            .collect();
        // Newest last, matching the order the list is drawn in.
        summaries.sort_by_key(|summary| summary.sent_at);
        if summaries.len() > limit {
            summaries.drain(..summaries.len() - limit);
        }
        Ok(summaries)
    }

    /// One whole message.
    ///
    /// `BODY.PEEK` rather than `BODY`: opening a mail marks it read through
    /// [`Self::set_seen`], which the caller decides, rather than as a side
    /// effect of fetching it.
    ///
    /// # Errors
    /// [`MailError::NotFound`] when the UID is gone.
    pub async fn fetch_message(&mut self, folder: &str, uid: &str) -> MailResult<FetchedMessage> {
        self.select(folder).await?;

        let fetches: Vec<Fetch> = on_session!(self, session => {
            let mut stream = session
                .uid_fetch(uid, "(UID FLAGS BODY.PEEK[])")
                .await
                .map_err(|error| MailError::Protocol(error.to_string()))?;
            let mut collected = Vec::new();
            while let Some(item) = stream.next().await {
                collected.push(item.map_err(|error| MailError::Protocol(error.to_string()))?);
            }
            collected
        });

        let fetch = fetches.first().ok_or(MailError::NotFound)?;
        let body = fetch.body().ok_or(MailError::NotFound)?;
        let seen = fetch.flags().any(|flag| flag == Flag::Seen);
        Ok(parse_message(uid, body, seen))
    }

    /// Set or clear the `\Seen` flag.
    ///
    /// # Errors
    /// [`MailError::Protocol`] when the store fails.
    pub async fn set_seen(&mut self, folder: &str, uid: &str, seen: bool) -> MailResult<()> {
        self.select(folder).await?;
        let command = if seen {
            "+FLAGS (\\Seen)"
        } else {
            "-FLAGS (\\Seen)"
        };
        on_session!(self, session => {
            let mut stream = session
                .uid_store(uid, command)
                .await
                .map_err(|error| MailError::Protocol(error.to_string()))?;
            while let Some(item) = stream.next().await {
                item.map_err(|error| MailError::Protocol(error.to_string()))?;
            }
        });
        Ok(())
    }

    /// Move a message between folders.
    ///
    /// # Errors
    /// [`MailError::Protocol`] when the server refuses the move.
    pub async fn move_message(&mut self, from: &str, uid: &str, to: &str) -> MailResult<()> {
        self.select(from).await?;
        on_session!(self, session => {
            session
                .uid_mv(uid, to)
                .await
                .map_err(|error| MailError::Protocol(error.to_string()))?
        });
        Ok(())
    }

    /// Flag a message deleted and expunge it.
    ///
    /// # Errors
    /// [`MailError::Protocol`] when either step fails.
    pub async fn delete_message(&mut self, folder: &str, uid: &str) -> MailResult<()> {
        self.select(folder).await?;
        on_session!(self, session => {
            let mut stream = session
                .uid_store(uid, "+FLAGS (\\Deleted)")
                .await
                .map_err(|error| MailError::Protocol(error.to_string()))?;
            while let Some(item) = stream.next().await {
                item.map_err(|error| MailError::Protocol(error.to_string()))?;
            }
        });
        on_session!(self, session => {
            let stream = session
                .expunge()
                .await
                .map_err(|error| MailError::Protocol(error.to_string()))?;
            // This one is not `Unpin`, unlike the fetch streams.
            let mut stream = Box::pin(stream);
            while let Some(item) = stream.next().await {
                item.map_err(|error| MailError::Protocol(error.to_string()))?;
            }
        });
        Ok(())
    }

    /// Add a message to a folder — the sent copy, or a draft.
    ///
    /// # Errors
    /// [`MailError::Protocol`] when the append is refused.
    pub async fn append(&mut self, folder: &str, raw: &[u8], seen: bool) -> MailResult<()> {
        let flags = if seen { "(\\Seen)" } else { "()" };
        on_session!(self, session => {
            session
                .append(folder, Some(flags), None, raw)
                .await
                .map_err(|error| MailError::Protocol(error.to_string()))?
        });
        Ok(())
    }

    /// Log out. A failure is ignored — the work is done either way.
    pub async fn close(mut self) {
        let _ = on_session!(self, session => session.logout().await);
    }
}

/// Open the socket and wrap it as the encryption setting requires.
async fn connect(host: &str, port: u16, encryption: MailEncryption) -> MailResult<Transport> {
    let stream = TcpStream::connect((host, port))
        .await
        .map_err(|error| MailError::Connect(error.to_string()))?;

    match encryption {
        MailEncryption::None => Ok(Transport::Plain(stream)),
        // 最初から暗号化されている口（既定では993）。挨拶より前に握手する。
        MailEncryption::SslTls => Ok(Transport::Tls(Box::new(wrap(host, stream).await?))),
        // 平文で開く口（既定では143）を、話の途中で暗号化に切り替える。
        // **いきなり握手してはならない。** サーバは平文で挨拶を返すので、
        // それを TLS の返事として読もうとして握手が失敗する。
        MailEncryption::Starttls => {
            let stream = upgrade(host, stream).await?;
            Ok(Transport::Tls(Box::new(stream)))
        }
    }
}

/// Begin encryption on a socket that is already speaking TLS.
async fn wrap(host: &str, stream: TcpStream) -> MailResult<TlsStream<TcpStream>> {
    async_native_tls::TlsConnector::new()
        .connect(host, stream)
        .await
        .map_err(|error| MailError::Connect(error.to_string()))
}

/// Ask a plaintext IMAP connection to switch to TLS, then switch (RFC 3501 §6.2.1).
///
/// `async-imap` cannot do this for us — its `Client` offers no way to send a
/// command before logging in — but at this point the conversation is still
/// plain lines, so the exchange is written out here.
async fn upgrade(host: &str, mut stream: TcpStream) -> MailResult<TlsStream<TcpStream>> {
    use tokio::io::{AsyncWriteExt, BufReader};

    /// The tag on our one command. Nothing else is in flight to collide with.
    const TAG: &str = "cobalt1";

    let mut reader = BufReader::new(&mut stream);
    let mut line = String::new();

    // サーバの挨拶。`* OK` なら続けてよい。`* BYE` は追い返されている。
    read_line(&mut reader, &mut line).await?;
    if line.starts_with("* BYE") {
        return Err(MailError::Connect(line.trim().to_string()));
    }

    reader
        .get_mut()
        .write_all(format!("{TAG} STARTTLS\r\n").as_bytes())
        .await
        .map_err(|error| MailError::Connect(error.to_string()))?;

    // 返事が来るまで読む。途中の `*` から始まる行はこちらへの返事ではない。
    loop {
        read_line(&mut reader, &mut line).await?;
        let Some(rest) = line.strip_prefix(TAG) else {
            continue;
        };
        let rest = rest.trim_start();
        if rest.starts_with("OK") {
            break;
        }
        // 対応していない、あるいは断られた。何と言われたかを添える——
        // これは資格情報ではなくサーバの返事なので、記録に残してよい。
        return Err(MailError::Connect(format!(
            "STARTTLS を受け付けませんでした: {}",
            rest.trim()
        )));
    }

    wrap(host, stream).await
}

/// Read one line, treating a closed connection as a failure to connect.
async fn read_line<S>(reader: &mut tokio::io::BufReader<S>, line: &mut String) -> MailResult<()>
where
    S: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::AsyncBufReadExt;

    line.clear();
    let read = reader
        .read_line(line)
        .await
        .map_err(|error| MailError::Connect(error.to_string()))?;
    if read == 0 {
        return Err(MailError::Connect("接続が切れました".into()));
    }
    Ok(())
}

/// Work out what a folder is for.
///
/// The special-use attributes come first because they are what the server
/// itself says; the names are the fallback for servers that do not publish
/// them, and cover the spellings in common use.
fn role_of(name: &str, attributes: &[async_imap::types::NameAttribute<'_>]) -> MailFolderRole {
    use async_imap::types::NameAttribute;

    for attribute in attributes {
        if let NameAttribute::Extension(extension) = attribute {
            match extension.as_ref() {
                "\\Sent" => return MailFolderRole::Sent,
                "\\Drafts" => return MailFolderRole::Drafts,
                "\\Trash" => return MailFolderRole::Trash,
                _ => {}
            }
        }
    }

    let folded = name.to_ascii_lowercase();
    let leaf = folded.rsplit(['/', '.']).next().unwrap_or(&folded);
    match leaf {
        "inbox" | "受信トレイ" => MailFolderRole::Inbox,
        "sent" | "sent items" | "sent messages" | "送信済み" => MailFolderRole::Sent,
        "drafts" | "draft" | "下書き" => MailFolderRole::Drafts,
        "trash" | "deleted items" | "ごみ箱" | "ゴミ箱" => MailFolderRole::Trash,
        _ => MailFolderRole::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_well_known_names_are_recognised() {
        assert_eq!(role_of("INBOX", &[]), MailFolderRole::Inbox);
        assert_eq!(role_of("Sent", &[]), MailFolderRole::Sent);
        assert_eq!(role_of("[Gmail]/Drafts", &[]), MailFolderRole::Drafts);
        assert_eq!(role_of("Deleted Items", &[]), MailFolderRole::Trash);
        assert_eq!(role_of("Projects/2026", &[]), MailFolderRole::Other);
    }

    #[test]
    fn what_the_server_declares_wins_over_the_name() {
        let attributes = [async_imap::types::NameAttribute::Extension("\\Sent".into())];
        assert_eq!(role_of("Archive", &attributes), MailFolderRole::Sent);
    }
}

//! What a fetched mail looks like once the protocol is out of the way.
//!
//! These are the shapes the rest of cobalt works in. Parsing happens here so
//! that neither the IMAP nor the POP3 path has to know about MIME, and so both
//! produce the same thing from the same bytes.

use chrono::{DateTime, TimeZone, Utc};
use cobalt_core::models::mail::MailFolderRole;
use mail_parser::{MessageParser, MimeHeaders};

/// One folder as the server names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFolder {
    pub remote_name: String,
    pub role: MailFolderRole,
}

/// Enough of one mail to draw a row of the list (C-08-03).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderSummary {
    pub remote_uid: String,
    pub from_address: String,
    pub from_name: Option<String>,
    pub to_addresses: Vec<String>,
    pub subject: Option<String>,
    pub sent_at: DateTime<Utc>,
    pub has_attachment: bool,
    pub seen: bool,
    pub size: Option<u64>,
}

/// One attachment, held only for as long as the response takes.
#[derive(Debug, Clone)]
pub struct FetchedAttachment {
    pub name: String,
    pub content_type: String,
    pub content: Vec<u8>,
}

/// A whole mail, as fetched at the moment it was opened.
#[derive(Debug, Clone)]
pub struct FetchedMessage {
    pub header: HeaderSummary,
    /// The plain-text body, when the mail has one.
    pub text: Option<String>,
    /// The HTML body, when the mail has one. Shown only after sanitising, and
    /// with its external images withheld (E-08-17).
    pub html: Option<String>,
    pub cc_addresses: Vec<String>,
    pub attachments: Vec<FetchedAttachment>,
}

/// Read a whole RFC 5322 message.
///
/// A mail that cannot be parsed still yields something: the identifier and the
/// raw size are known from the protocol, so the reader sees a row rather than
/// a gap. That matters because a malformed mail is the sender's doing, not the
/// reader's, and hiding it would be worse than showing it empty.
pub fn parse_message(uid: &str, raw: &[u8], seen: bool) -> FetchedMessage {
    let Some(parsed) = MessageParser::default().parse(raw) else {
        return FetchedMessage {
            header: fallback_summary(uid, raw.len() as u64, seen),
            text: None,
            html: None,
            cc_addresses: Vec::new(),
            attachments: Vec::new(),
        };
    };

    let attachments: Vec<FetchedAttachment> = parsed
        .attachments()
        .enumerate()
        .map(|(index, part)| FetchedAttachment {
            name: part
                .attachment_name()
                .map_or_else(|| format!("添付{}", index + 1), str::to_string),
            content_type: part
                .content_type()
                .map(|kind| match kind.subtype() {
                    Some(subtype) => format!("{}/{}", kind.ctype(), subtype),
                    None => kind.ctype().to_string(),
                })
                .unwrap_or_else(|| "application/octet-stream".to_string()),
            content: part.contents().to_vec(),
        })
        .collect();

    let header = HeaderSummary {
        remote_uid: uid.to_string(),
        from_address: first_address(parsed.from()).unwrap_or_default(),
        from_name: first_name(parsed.from()),
        to_addresses: all_addresses(parsed.to()),
        subject: parsed.subject().map(str::to_string),
        sent_at: parsed
            .date()
            .and_then(|date| Utc.timestamp_opt(date.to_timestamp(), 0).single())
            .unwrap_or_else(Utc::now),
        has_attachment: !attachments.is_empty(),
        seen,
        size: Some(raw.len() as u64),
    };

    FetchedMessage {
        header,
        text: parsed.body_text(0).map(|body| body.to_string()),
        html: parsed.body_html(0).map(|body| body.to_string()),
        cc_addresses: all_addresses(parsed.cc()),
        attachments,
    }
}

/// Read only the header block, for the listing.
pub fn parse_summary(uid: &str, raw: &[u8], seen: bool, size: Option<u64>) -> HeaderSummary {
    let Some(parsed) = MessageParser::default().parse_headers(raw) else {
        return fallback_summary(uid, size.unwrap_or(raw.len() as u64), seen);
    };
    HeaderSummary {
        remote_uid: uid.to_string(),
        from_address: first_address(parsed.from()).unwrap_or_default(),
        from_name: first_name(parsed.from()),
        to_addresses: all_addresses(parsed.to()),
        subject: parsed.subject().map(str::to_string),
        sent_at: parsed
            .date()
            .and_then(|date| Utc.timestamp_opt(date.to_timestamp(), 0).single())
            .unwrap_or_else(Utc::now),
        // Whether something is attached is settled by the content type: the
        // list only needs the paperclip, and opening the mail is what reads
        // the parts.
        has_attachment: looks_like_multipart(raw),
        seen,
        size: size.or(Some(raw.len() as u64)),
    }
}

/// What to show for a mail that could not be read at all.
fn fallback_summary(uid: &str, size: u64, seen: bool) -> HeaderSummary {
    HeaderSummary {
        remote_uid: uid.to_string(),
        from_address: String::new(),
        from_name: None,
        to_addresses: Vec::new(),
        subject: None,
        sent_at: Utc::now(),
        has_attachment: false,
        seen,
        size: Some(size),
    }
}

/// Whether the header block declares a multipart body, which is the cheap
/// stand-in for 「添付あり」 in a listing.
fn looks_like_multipart(raw: &[u8]) -> bool {
    let head = &raw[..raw.len().min(8 * 1024)];
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    text.contains("content-type: multipart/mixed")
        || text.contains("content-disposition: attachment")
}

/// The first address of a header, if it carries one.
fn first_address(addresses: Option<&mail_parser::Address<'_>>) -> Option<String> {
    addresses?
        .first()
        .and_then(|address| address.address())
        .map(str::to_string)
}

/// The display name that goes with the first address.
fn first_name(addresses: Option<&mail_parser::Address<'_>>) -> Option<String> {
    addresses?
        .first()
        .and_then(|address| address.name())
        .map(str::to_string)
}

/// Every address of a header.
fn all_addresses(addresses: Option<&mail_parser::Address<'_>>) -> Vec<String> {
    let Some(addresses) = addresses else {
        return Vec::new();
    };
    addresses
        .iter()
        .filter_map(|address| address.address().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIMPLE: &[u8] = b"From: Yamada Shoji <yamada@example.com>\r\n\
To: sato@example.jp\r\n\
Cc: hanako@example.jp\r\n\
Subject: Test subject\r\n\
Date: Fri, 8 Aug 2026 09:15:00 +0900\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Hello there.\r\n";

    #[test]
    fn a_plain_mail_yields_its_header_and_body() {
        let message = parse_message("42", SIMPLE, false);
        assert_eq!(message.header.from_address, "yamada@example.com");
        assert_eq!(message.header.from_name.as_deref(), Some("Yamada Shoji"));
        assert_eq!(message.header.to_addresses, vec!["sato@example.jp"]);
        assert_eq!(message.cc_addresses, vec!["hanako@example.jp"]);
        assert_eq!(message.header.subject.as_deref(), Some("Test subject"));
        assert!(message.text.unwrap().contains("Hello there"));
        assert!(!message.header.has_attachment);
    }

    #[test]
    fn the_summary_agrees_with_the_full_parse() {
        let summary = parse_summary("42", SIMPLE, true, None);
        let full = parse_message("42", SIMPLE, true);
        assert_eq!(summary.from_address, full.header.from_address);
        assert_eq!(summary.subject, full.header.subject);
        assert_eq!(summary.sent_at, full.header.sent_at);
        assert!(summary.seen);
    }

    #[test]
    fn an_attachment_is_found_and_named() {
        let raw = b"From: a@example.com\r\n\
To: b@example.jp\r\n\
Subject: With attachment\r\n\
Date: Fri, 8 Aug 2026 09:15:00 +0900\r\n\
Content-Type: multipart/mixed; boundary=\"BOUND\"\r\n\
\r\n\
--BOUND\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
See attached.\r\n\
--BOUND\r\n\
Content-Type: application/pdf\r\n\
Content-Disposition: attachment; filename=\"mitsumori.pdf\"\r\n\
\r\n\
PDFBYTES\r\n\
--BOUND--\r\n";
        let message = parse_message("7", raw, false);
        assert!(message.header.has_attachment);
        assert_eq!(message.attachments.len(), 1);
        assert_eq!(message.attachments[0].name, "mitsumori.pdf");
        assert_eq!(message.attachments[0].content_type, "application/pdf");
        // The listing spots it too, without reading the parts.
        assert!(parse_summary("7", raw, false, None).has_attachment);
    }

    #[test]
    fn a_mail_that_cannot_be_read_still_yields_a_row() {
        let message = parse_message("9", b"\x00\x01 not a mail at all", false);
        assert_eq!(message.header.remote_uid, "9");
        assert!(message.header.subject.is_none());
        assert!(message.attachments.is_empty());
    }
}

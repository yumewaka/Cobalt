//! Building the message that goes out (S-08-2).
//!
//! The composed bytes are handed to SMTP and also appended to 送信済み, so the
//! copy the sender keeps is exactly what the recipient received.

use crate::error::{MailError, MailResult};

/// Longest subject the screen accepts (`design/screen_mail.md` §5).
pub const SUBJECT_MAX: usize = 200;
/// Longest body (`design/05_non_functional.md` §7).
pub const BODY_MAX: usize = 1024 * 1024;
/// Largest total of attachments (same).
pub const ATTACHMENT_TOTAL_MAX: u64 = cobalt_core::validation::MAIL_ATTACHMENT_TOTAL_BYTES;

/// One file going out with a message.
#[derive(Debug, Clone)]
pub struct OutgoingAttachment {
    pub name: String,
    pub content_type: String,
    pub content: Vec<u8>,
}

/// A message about to be sent.
#[derive(Debug, Clone, Default)]
pub struct Outgoing {
    pub from_name: String,
    pub from_address: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub body: String,
    pub attachments: Vec<OutgoingAttachment>,
    /// Set when replying, so threading clients can follow the conversation.
    pub in_reply_to: Option<String>,
}

impl Outgoing {
    /// Check the message against `design/screen_mail.md` §5.
    ///
    /// The screen checks the same rules; this is the second check the server
    /// always makes (`design/05_non_functional.md` §6.3).
    ///
    /// # Errors
    /// [`MailError::Compose`] naming the rule that failed.
    pub fn validate(&self) -> MailResult<()> {
        if self.to.is_empty() {
            return Err(MailError::Compose("宛先を入力してください".into()));
        }
        for address in self.to.iter().chain(&self.cc).chain(&self.bcc) {
            if cobalt_core::validation::validate_email("address", address).is_err() {
                return Err(MailError::Compose(
                    "メールアドレスの形式が正しくありません".into(),
                ));
            }
        }
        if self.subject.chars().count() > SUBJECT_MAX {
            return Err(MailError::Compose(
                "件名は200文字以内で入力してください".into(),
            ));
        }
        if self.body.len() > BODY_MAX {
            return Err(MailError::Compose("本文が長すぎます".into()));
        }
        let total: u64 = self
            .attachments
            .iter()
            .map(|attachment| attachment.content.len() as u64)
            .sum();
        if total > ATTACHMENT_TOTAL_MAX {
            return Err(MailError::Compose(
                "添付ファイルの合計サイズが上限を超えています".into(),
            ));
        }
        Ok(())
    }

    /// Turn the message into the bytes that travel.
    ///
    /// # Errors
    /// [`MailError::Compose`] when an address will not parse or the builder
    /// refuses the parts.
    pub fn build(&self) -> MailResult<lettre::Message> {
        use lettre::message::header::ContentType;
        use lettre::message::{Attachment, Mailbox, MessageBuilder, MultiPart, SinglePart};

        self.validate()?;

        let sender: Mailbox = format!("{} <{}>", self.from_name, self.from_address)
            .parse()
            .or_else(|_| self.from_address.parse())
            .map_err(|_| MailError::Compose("差出人のアドレスが正しくありません".into()))?;

        let mut builder: MessageBuilder = lettre::Message::builder().from(sender);
        for address in &self.to {
            builder = builder.to(parse_mailbox(address)?);
        }
        for address in &self.cc {
            builder = builder.cc(parse_mailbox(address)?);
        }
        for address in &self.bcc {
            builder = builder.bcc(parse_mailbox(address)?);
        }
        builder = builder.subject(&self.subject);
        if let Some(reference) = &self.in_reply_to {
            builder = builder.in_reply_to(reference.clone());
        }

        let text = SinglePart::builder()
            .header(ContentType::TEXT_PLAIN)
            .body(self.body.clone());

        let message = if self.attachments.is_empty() {
            builder.singlepart(text)
        } else {
            let mut parts = MultiPart::mixed().singlepart(text);
            for attachment in &self.attachments {
                let kind: ContentType = attachment
                    .content_type
                    .parse()
                    .unwrap_or(ContentType::TEXT_PLAIN);
                parts = parts.singlepart(
                    Attachment::new(attachment.name.clone()).body(attachment.content.clone(), kind),
                );
            }
            builder.multipart(parts)
        };
        message.map_err(|error| MailError::Compose(error.to_string()))
    }
}

/// Read one address into a mailbox.
fn parse_mailbox(address: &str) -> MailResult<lettre::message::Mailbox> {
    address
        .parse()
        .map_err(|_| MailError::Compose("メールアドレスの形式が正しくありません".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Outgoing {
        Outgoing {
            from_name: "佐藤 太郎".into(),
            from_address: "sato@example.jp".into(),
            to: vec!["yamada@example.com".into()],
            subject: "見積のご確認について".into(),
            body: "お世話になっております。".into(),
            ..Outgoing::default()
        }
    }

    #[test]
    fn a_message_without_a_recipient_is_refused() {
        let mut outgoing = draft();
        outgoing.to.clear();
        let refused = outgoing.validate().unwrap_err().to_string();
        assert!(refused.contains("宛先"), "{refused}");
    }

    #[test]
    fn a_malformed_address_is_refused_wherever_it_sits() {
        for field in ["to", "cc", "bcc"] {
            let mut outgoing = draft();
            match field {
                "to" => outgoing.to = vec!["not-an-address".into()],
                "cc" => outgoing.cc = vec!["not-an-address".into()],
                _ => outgoing.bcc = vec!["not-an-address".into()],
            }
            assert!(outgoing.validate().is_err(), "{field}");
        }
    }

    #[test]
    fn an_empty_subject_is_allowed() {
        // §5 のとおり件名は任意。空のまま送るかは画面が確認する（E-08-12）。
        let mut outgoing = draft();
        outgoing.subject.clear();
        assert!(outgoing.validate().is_ok());
    }

    #[test]
    fn the_caps_are_enforced() {
        let mut outgoing = draft();
        outgoing.subject = "あ".repeat(SUBJECT_MAX + 1);
        assert!(outgoing.validate().is_err());

        let mut outgoing = draft();
        outgoing.attachments = vec![OutgoingAttachment {
            name: "big.bin".into(),
            content_type: "application/octet-stream".into(),
            content: vec![0; (ATTACHMENT_TOTAL_MAX + 1) as usize],
        }];
        let refused = outgoing.validate().unwrap_err().to_string();
        assert!(refused.contains("添付ファイルの合計サイズ"), "{refused}");
    }

    #[test]
    fn a_valid_message_builds() {
        let built = draft().build().expect("builds");
        let raw = String::from_utf8_lossy(&built.formatted()).to_string();
        assert!(raw.contains("To: yamada@example.com"), "{raw}");
        assert!(raw.contains("From:"), "{raw}");
    }

    #[test]
    fn an_attachment_makes_it_multipart() {
        let mut outgoing = draft();
        outgoing.attachments = vec![OutgoingAttachment {
            name: "mitsumori.pdf".into(),
            content_type: "application/pdf".into(),
            content: b"PDF".to_vec(),
        }];
        let raw = String::from_utf8_lossy(&outgoing.build().unwrap().formatted()).to_string();
        assert!(raw.contains("multipart/mixed"), "{raw}");
        assert!(raw.contains("mitsumori.pdf"), "{raw}");
    }
}

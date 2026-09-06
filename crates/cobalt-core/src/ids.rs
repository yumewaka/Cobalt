//! Identifiers.
//!
//! `design/07_data_model.md` §11.1 left the concrete format to the build phase.
//! The decision taken here: **`<PREFIX>-XXXXXXXX`**, where the body is eight
//! characters of Crockford Base32 (digits plus consonant-heavy letters, with
//! `I` `L` `O` `U` removed) drawn from the OS random source.
//!
//! - Readable and dictatable over the phone: no character pair is easy to
//!   confuse, and the prefix says what the identifier refers to.
//! - 32^8 ≈ 1.1×10^12 values, far beyond the 500-user / 1,000-space scale of
//!   `design/05_non_functional.md` §1, so collisions are practically absent.
//!   The unique index in the database is still the authority — the caller
//!   retries on the (vanishingly rare) collision.
//!
//! Parsing is case-insensitive and normalises to upper case, so an identifier
//! typed by hand into a search box resolves.

use std::fmt;

use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Alphabet of the identifier body: Crockford Base32 without `I` `L` `O` `U`.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Number of random characters after the prefix.
const BODY_LEN: usize = 8;

/// Generate a random body of [`BODY_LEN`] characters.
fn random_body() -> String {
    let mut rng = rand::thread_rng();
    (0..BODY_LEN)
        .map(|_| char::from(ALPHABET[rng.gen_range(0..ALPHABET.len())]))
        .collect()
}

/// Number of characters in an unguessable token.
///
/// Identifiers are short because they are meant to be read out and typed. A
/// join URL is neither: holding it is what lets someone ask to join
/// (`design/07_data_model.md` §7.3), so it has to be long enough that guessing
/// is hopeless. 26 characters of this alphabet carry 130 bits.
const TOKEN_LEN: usize = 26;

/// Generate a value that cannot be guessed, for use in a URL.
///
/// Not an identifier: it names nothing and is never shown as one. Kept beside
/// them because it draws on the same alphabet, which avoids the characters
/// people confuse when a link is retyped.
#[must_use]
pub fn unguessable_token() -> String {
    let mut rng = rand::thread_rng();
    (0..TOKEN_LEN)
        .map(|_| char::from(ALPHABET[rng.gen_range(0..ALPHABET.len())]))
        .collect()
}

/// Normalise and check `raw` against `prefix`, returning the canonical form.
fn parse_with_prefix(prefix: &str, raw: &str) -> Result<String, CoreError> {
    let normalized = raw.trim().to_ascii_uppercase();
    let Some(body) = normalized
        .strip_prefix(prefix)
        .and_then(|r| r.strip_prefix('-'))
    else {
        return Err(CoreError::InvalidId);
    };
    if body.len() != BODY_LEN || !body.bytes().all(|b| ALPHABET.contains(&b)) {
        return Err(CoreError::InvalidId);
    }
    Ok(normalized)
}

/// Define a typed identifier newtype with its prefix.
macro_rules! define_id {
    ($(#[$doc:meta])* $name:ident, $prefix:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// The prefix every value of this type carries.
            pub const PREFIX: &'static str = $prefix;

            /// Mint a new random identifier.
            pub fn generate() -> Self {
                Self(format!("{}-{}", $prefix, random_body()))
            }

            /// Parse a user-supplied identifier, normalising case.
            ///
            /// # Errors
            /// [`CoreError::InvalidId`] if the prefix or the body is malformed.
            pub fn parse(raw: &str) -> Result<Self, CoreError> {
                parse_with_prefix($prefix, raw).map(Self)
            }

            /// Borrow the canonical text form.
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// Consume into the canonical text form.
            pub fn into_string(self) -> String {
                self.0
            }

            /// Wrap a value already known to be canonical (read back from the
            /// database, where it was written by [`Self::generate`]).
            pub fn from_stored(stored: impl Into<String>) -> Self {
                Self(stored.into())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

define_id!(
    /// Identifier of an organization (`design/07_data_model.md` §3.1).
    OrganizationId,
    "ORG"
);
define_id!(
    /// Identifier of a department (§3.2).
    DepartmentId,
    "DEPT"
);
define_id!(
    /// Identifier of a user (§3.3).
    UserId,
    "USER"
);
define_id!(
    /// Identifier of an affiliation (§3.4).
    AffiliationId,
    "AFFL"
);
define_id!(
    /// Identifier of an administrative grant (§3.5).
    AdminGrantId,
    "GRANT"
);
define_id!(
    /// Identifier of a persisted session (§3.8). Never shown to the user; the
    /// value doubles as the session cookie, so it is a secret.
    SessionId,
    "SESS"
);
define_id!(
    /// Identifier of a chat space (§4.1). Also the name of the attachment
    /// directory under the organization (`design/09_runtime_spec.md` §2).
    ChatSpaceId,
    "SPACE"
);
define_id!(
    /// Identifier of a chat message (§4.2).
    MessageId,
    "MSG"
);
define_id!(
    /// Identifier of a storage node — directory or file (§5.1).
    StorageNodeId,
    "NODE"
);
define_id!(
    /// Identifier of a mail account (§6.1).
    MailAccountId,
    "MACC"
);
define_id!(
    /// Identifier of a mail folder (§6.2).
    MailFolderId,
    "MBOX"
);
define_id!(
    /// Identifier of a stored mail header (§6.3).
    MailHeaderId,
    "MHDR"
);
define_id!(
    /// Identifier of a calendar event (§7.1).
    EventId,
    "EVENT"
);
define_id!(
    /// Identifier of a recurrence exception (§7.2).
    EventExceptionId,
    "EXCPT"
);
define_id!(
    /// Identifier of a web meeting (§7.3).
    MeetingId,
    "MEET"
);
define_id!(
    /// Identifier of a meeting participation record (§7.4).
    ParticipationId,
    "PART"
);
define_id!(
    /// Identifier of a wiki page (§8.1).
    WikiPageId,
    "WIKI"
);
define_id!(
    /// Identifier of a project (§12.1).
    ProjectId,
    "PROJ"
);
define_id!(
    /// Identifier of an issue ticket (§12.3).
    IssueId,
    "ISSUE"
);
define_id!(
    /// Identifier of one person's attendance for one day (§12.4).
    AttendanceId,
    "ATTND"
);
define_id!(
    /// Identifier of a request form (§13.1).
    RequestFormId,
    "FORM"
);
define_id!(
    /// Identifier of a submitted request (§13.3).
    RequestId,
    "REQ"
);
define_id!(
    /// Identifier of a delegation (§13.5).
    DelegationId,
    "DLGT"
);
define_id!(
    /// Identifier of a notification (§9.1).
    NotificationId,
    "NOTIF"
);
define_id!(
    /// Identifier of a push subscription (§9.3).
    PushSubscriptionId,
    "PUSH"
);
define_id!(
    /// Identifier of a backup generation (§9.5).
    BackupGenerationId,
    "BKUP"
);
define_id!(
    /// Identifier of an audit log entry (§9.6).
    AuditLogId,
    "AUDIT"
);
define_id!(
    /// Identifier of a reaction (§4.3).
    ReactionId,
    "REACT"
);
define_id!(
    /// Identifier of a read mark (§4.4).
    ReadMarkId,
    "READ"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_ids_round_trip_through_parse() {
        let id = UserId::generate();
        assert!(id.as_str().starts_with("USER-"));
        assert_eq!(UserId::parse(id.as_str()).unwrap(), id);
    }

    #[test]
    fn parsing_is_case_insensitive_and_trims() {
        let id = OrganizationId::generate();
        let typed = format!("  {}  ", id.as_str().to_ascii_lowercase());
        assert_eq!(OrganizationId::parse(&typed).unwrap(), id);
    }

    #[test]
    fn a_prefix_of_another_type_is_rejected() {
        let org = OrganizationId::generate();
        assert_eq!(UserId::parse(org.as_str()), Err(CoreError::InvalidId));
    }

    #[test]
    fn ambiguous_letters_never_appear() {
        for _ in 0..200 {
            let id = UserId::generate();
            assert!(!id.as_str()["USER-".len()..].contains(['I', 'L', 'O', 'U']));
        }
    }
}

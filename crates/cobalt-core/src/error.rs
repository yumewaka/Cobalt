//! Domain-level errors.
//!
//! Every variant carries wording that may be shown to the user as-is; the
//! phrases come from the screen specifications so the server and the UI cannot
//! drift apart (`design/screen_common.md` §3).

use thiserror::Error;

/// A failure of a domain rule.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CoreError {
    /// Input did not satisfy a validation rule. Holds the field label and the
    /// message to render beneath that field.
    #[error("{message}")]
    Validation { field: String, message: String },

    /// The actor lacks the permission for the operation. Deliberately does not
    /// reveal whether the target exists (`design/08_authz.md` §11).
    #[error("{}", crate::messages::FORBIDDEN)]
    Forbidden,

    /// The target does not exist and revealing that is acceptable.
    #[error("{}", crate::messages::NOT_FOUND)]
    NotFound,

    /// A domain invariant would be broken (last administrator, zero
    /// affiliations, …). Holds the specific wording of that rule.
    #[error("{0}")]
    Conflict(String),

    /// A malformed identifier was supplied.
    #[error("{}", crate::messages::INVALID_ID)]
    InvalidId,
}

impl CoreError {
    /// Build a [`CoreError::Validation`] for `field` with `message`.
    pub fn validation(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Validation {
            field: field.into(),
            message: message.into(),
        }
    }

    /// Build a [`CoreError::Conflict`] with the given wording.
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::Conflict(message.into())
    }
}

/// Convenience alias for domain results.
pub type CoreResult<T> = Result<T, CoreError>;

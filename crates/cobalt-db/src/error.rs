//! Failures of the persistence layer.

use cobalt_core::CoreError;
use thiserror::Error;

/// Something the database layer could not do.
#[derive(Debug, Error)]
pub enum DbError {
    /// The embedded database itself failed.
    #[error("データベースエラー: {0}")]
    Surreal(#[from] surrealdb::Error),

    /// A row could not be shaped into, or out of, its model.
    #[error("データの変換に失敗しました: {0}")]
    Serialization(#[from] serde_json::Error),

    /// The data directory could not be prepared.
    #[error("データディレクトリを準備できません: {0}")]
    Io(#[from] std::io::Error),

    /// Password hashing or verification failed.
    #[error("パスワードの処理に失敗しました: {0}")]
    PasswordHash(String),

    /// A domain rule refused the write. Carries the wording to show.
    #[error("{0}")]
    Domain(#[from] CoreError),

    /// The row the caller named is not there.
    #[error("{}", cobalt_core::messages::NOT_FOUND)]
    NotFound,
}

impl DbError {
    /// Build a [`DbError::Domain`] refusal with the given wording.
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::Domain(CoreError::conflict(message))
    }
}

/// Convenience alias for database results.
pub type DbResult<T> = Result<T, DbError>;

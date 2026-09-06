//! Failures of the file-system half of the web storage.

use std::path::PathBuf;

use thiserror::Error;

/// A file-system operation that could not be carried out.
#[derive(Debug, Error)]
pub enum StorageError {
    /// The storage root is not configured yet, so no file operation is
    /// possible. Features that need files report themselves as unavailable
    /// (`design/09_runtime_spec.md` §1.1 step 5).
    #[error("ストレージrootが設定されていません")]
    RootNotConfigured,

    /// The configured root cannot be reached or written to. Startup continues
    /// and the file-bearing features are switched off (§11).
    #[error("ストレージrootに到達できません: {path}")]
    RootUnavailable { path: PathBuf },

    /// A relative path tried to escape the root, or carried a segment the file
    /// system cannot represent.
    #[error("パスが不正です: {path}")]
    InvalidPath { path: String },

    /// The entry the caller named is not there.
    #[error("ファイルの実体が見つかりません")]
    NotFound,

    /// Something already occupies the target name.
    #[error("同じ名称が既に存在します")]
    AlreadyExists,

    /// Anything the operating system reported.
    #[error("ファイル操作に失敗しました: {0}")]
    Io(#[from] std::io::Error),
}

/// Convenience alias for storage results.
pub type StorageResult<T> = Result<T, StorageError>;

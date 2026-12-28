//! `cobalt-storage` — the bytes behind the web storage tree.
//!
//! The split of `design/09_runtime_spec.md` §2.1 is the whole design of this
//! crate: **the file system holds the content, the database holds everything
//! else**. Names, ACLs and relationships are the database's business; this
//! crate only ever turns a root-relative path into an operation on disk, and
//! refuses any path that could leave the root
//! (`design/05_non_functional.md` §6.4).
//!
//! Writes follow "content first, metadata second" (§2.2), so the caller
//! sequences the two and undoes the file-system step when the database step
//! fails. That ordering lives in the caller because only it holds both halves.

mod content;
mod error;
mod paths;
mod root;

pub use content::{content_type_for, hash_of, ContentHasher};
pub use error::{StorageError, StorageResult};
pub use paths::{join_relative, parent_of, validate_relative_path, PERSONAL_ROOT_NAME};
pub use root::{Capacity, Incoming, RootStatus, Staged, StorageRoot};

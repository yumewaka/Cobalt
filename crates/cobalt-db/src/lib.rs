//! `cobalt-db` — the single embedded database that every feature reads and
//! writes (`design/01_requirements.md` §7).
//!
//! Server-only: it links SurrealDB and argon2, and never reaches the WASM
//! bundle. The crate holds persistence and the invariants that need a query to
//! check ("is this the last member of the 「管理者」 organization?"); the rules
//! that are pure functions of already-loaded data live in
//! [`cobalt_core::authz`].

mod attachments;
mod attendance;
mod audit;
mod backup;
mod bootstrap;
mod chat_messages;
mod chat_spaces;
mod context;
mod credentials;
mod error;
mod issues;
mod lifecycle;
mod mail;
mod mail_sync;
mod meetings;
mod notifications;
mod organizations;
mod preferences;
mod projects;
mod provisioning;
mod requests;
mod rows;
mod schedule;
mod search;
mod secrets;
mod sessions;
mod settings;
mod sso;
mod storage_nodes;
mod storage_tree;
mod store;
mod users;
mod wiki;

pub use attendance::PrincipalAffiliation;
pub use audit::{AuditPage, AuditQuery, NewAuditEntry};
pub use backup::{generation_dir, label_for, DATABASE_DUMP, STORAGE_DIR, TABLES};
pub use bootstrap::{BootstrapOutcome, InitialAdmin};
pub use chat_messages::{ResolvedMentions, MESSAGE_PAGE};
pub use credentials::{generate_temporary_password, LoginOutcome};
pub use error::{DbError, DbResult};
pub use issues::IssueDraft;
pub use mail::{NewMailHeader, HEADER_PAGE};
pub use mail_sync::{is_due, FetchedFolder, SyncOutcome, MAX_BACKOFF_MINUTES};
pub use meetings::Standing;
pub use notifications::NewNotification;
pub use projects::ProjectDraft;
pub use provisioning::Provisioned;
pub use requests::FormDraft;
pub use schedule::{DatedEvent, EventDraft, Scope};
pub use search::{department_path, FoundGroup, FoundPrincipal, SearchOutcome, SearchRequest};
pub use secrets::SecretCipher;
pub use storage_nodes::DirectorySpec;
pub use storage_tree::{display_name, Crumb, APPLY_TO_DESCENDANTS_LIMIT};
pub use store::Db;
pub use wiki::{PublishSettings, WikiFilter};

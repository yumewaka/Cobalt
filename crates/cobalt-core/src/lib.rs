//! `cobalt-core` — the domain of the cobalt groupware, shared by the server and
//! the WASM UI.
//!
//! It carries no persistence and no I/O: identifiers ([`ids`]), the data model
//! of `design/07_data_model.md` ([`models`]), the permission rules of
//! `design/08_authz.md` ([`authz`]), input validation
//! (`design/screen_common.md` §5, [`validation`]) and the user-facing wording
//! ([`messages`]).

pub mod authz;
pub mod delivery;
pub mod error;
pub mod files;
pub mod ids;
pub mod markdown;
pub mod media;
pub mod mentions;
pub mod messages;
pub mod models;
pub mod overtime;
pub mod password;
pub mod recurrence;
pub mod routing;
pub mod search;
pub mod settings;
pub mod validation;

pub use error::{CoreError, CoreResult};

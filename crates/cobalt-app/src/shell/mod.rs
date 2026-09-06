//! The application shell of `design/screen_common.md` (S-00).

pub mod layout;
pub mod nav;

pub use layout::{use_current_user, AuthenticatedShell, GoTo};
pub use nav::{Feature, FEATURES};

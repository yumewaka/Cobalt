//! The standard UI kit of `design/10_standard_ui.md`.
//!
//! Screens are written by composing these; a screen never redefines how a
//! standard part behaves, and never writes a raw colour — everything goes
//! through the tokens in `style/main.scss`.

pub mod keys;
pub mod member_picker;
pub mod modal;
pub mod node_picker;
pub mod profile_card;
pub mod push_client;
pub mod state;
pub mod toast;
pub mod upload;

pub use keys::key_of;
pub use member_picker::{MemberPicker, PickerScope, Selection};
pub use modal::{ConfirmDialog, Modal};
pub use node_picker::{ChosenNode, NodeChoice, NodePicker};
pub use profile_card::UserProfileCard;
pub use state::{EmptyState, ErrorState, ForbiddenState, ListSkeleton};
pub use toast::{provide_toasts, ToastKind, ToastStack, Toasts};

/// Put `text` on the clipboard (`design/10_standard_ui.md` §3.3).
///
/// The browser's answer is not awaited: a refusal shows nothing to copy
/// into, and the toast the caller raises already says what was meant.
pub fn copy_to_clipboard(text: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(window) = web_sys::window() {
        let _ = window.navigator().clipboard().write_text(text);
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = text;
}

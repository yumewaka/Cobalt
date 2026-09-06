//! メールクライアント（S-08）と、そのアカウント設定（S-13-3）.
//!
//! The client is two views over one screen: the list with the body beside it
//! (S-08-1), and the compose form that replaces the body (S-08-2). The account
//! settings live in 個人設定 but belong to this feature, so they sit here too.

mod compose;
mod list;
mod settings;

pub use list::MailPage;
pub use settings::MailAccountsPage;

use leptos::prelude::*;

/// What the compose form was opened for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Composing {
    /// 新規作成 (E-08-07).
    Blank,
    /// 返信・全員に返信・転送, starting from one mail (E-08-08 to E-08-10).
    From { header_id: String, mode: String },
}

/// What the panes of the mail screen share.
#[derive(Debug, Clone, Copy)]
pub struct MailState {
    /// The chosen account, or `None` before one is loaded.
    pub account: RwSignal<Option<String>>,
    /// The chosen mailbox.
    pub folder: RwSignal<Option<String>>,
    /// The mail being read.
    pub reading: RwSignal<Option<String>>,
    /// Set while the compose form is open, which replaces the body pane.
    pub composing: RwSignal<Option<Composing>>,
    /// Bumped when anything was received, sent or deleted.
    pub revision: RwSignal<u32>,
}

impl MailState {
    /// Note that the mailboxes are worth re-reading.
    pub fn refresh(&self) {
        self.revision.update(|value| *value += 1);
    }
}

/// Put the shared state in reach of the panes.
pub fn provide_mail_state() {
    provide_context(MailState {
        account: RwSignal::new(None),
        folder: RwSignal::new(None),
        reading: RwSignal::new(None),
        composing: RwSignal::new(None),
        revision: RwSignal::new(0),
    });
}

/// The shared state.
pub fn use_mail_state() -> MailState {
    expect_context::<MailState>()
}

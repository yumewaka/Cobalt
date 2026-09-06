//! Chat（S-06）.
//!
//! Four views over one screen: the conversation (S-06-1), the space settings
//! (S-06-2), a thread (S-06-3) and the in-space search (S-06-4). The last two
//! open as a right-hand pane beside the conversation rather than replacing it,
//! which is what the transition diagram in §6 describes.

mod composer;
mod conversation;
mod settings;
mod spaces;
mod thread;

pub use spaces::ChatPage;

use leptos::prelude::*;

/// Which right-hand pane is open, if any.
///
/// One value rather than two flags: the thread and the search occupy the same
/// space, so opening one must close the other.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SidePane {
    #[default]
    None,
    /// S-06-3, hanging from this message.
    Thread(String),
    /// S-06-4.
    Search,
}

/// A message the composer is editing in place rather than adding to (E-06-10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editing {
    pub message_id: String,
    pub body: String,
}

/// What every pane of the screen shares.
#[derive(Debug, Clone, Copy)]
pub struct ChatState {
    /// The open space, or `None` before one is chosen.
    pub current: RwSignal<Option<String>>,
    /// Bumped whenever anything in the open space changed, which every pane
    /// watches so a live event redraws all of them at once.
    pub revision: RwSignal<u32>,
    pub side: RwSignal<SidePane>,
    pub editing: RwSignal<Option<Editing>>,
    /// Set while the live connection is down (§3, 接続断).
    pub offline: RwSignal<bool>,
    /// The viewer's own last message in the open space, as `(id, body)`.
    ///
    /// Kept here rather than looked up on demand so that `↑` in an empty input
    /// can open it for editing without a round trip (§4 ショートカット).
    pub own_last: RwSignal<Option<(String, String)>>,
    /// The last message already reported as read, as `(space, message)`.
    ///
    /// **Kept on the screen rather than in the conversation pane**, because
    /// that pane is rebuilt whenever `revision` moves — and a guard that is
    /// rebuilt guards nothing. See [`ChatState::already_read`].
    pub marked: RwSignal<Option<(String, String)>>,
}

impl ChatState {
    /// Note that the open space changed and everything should be re-read.
    pub fn refresh(&self) {
        self.revision.update(|value| *value += 1);
    }

    /// Whether this message has already been reported as read.
    ///
    /// **Without this the screen loops.** Marking a space read is delivered to
    /// everyone watching it, this viewer included (`09_runtime_spec.md` §4.4);
    /// that delivery bumps [`Self::revision`]; that re-reads the conversation;
    /// and a re-read that marks again closes the circle. Every turn writes to
    /// the database, so it does not merely flicker — it saturates the store
    /// until nothing answers at all.
    ///
    /// E-06-04 says 「会話を表示し、未読を既読にする」. Showing the same
    /// conversation again is not showing something new.
    pub fn already_read(&self, space: &str, message: &str) -> bool {
        self.marked
            .with_untracked(|held| {
                held.as_ref()
                    .map(|(seen_space, seen)| seen_space == space && seen == message)
            })
            .unwrap_or(false)
    }

    /// Remember that it has been reported.
    pub fn note_read(&self, space: &str, message: &str) {
        self.marked
            .set(Some((space.to_string(), message.to_string())));
    }
}

/// Put the shared state in reach of the panes.
pub fn provide_chat_state() {
    provide_context(ChatState {
        current: RwSignal::new(None),
        revision: RwSignal::new(0),
        side: RwSignal::new(SidePane::None),
        editing: RwSignal::new(None),
        offline: RwSignal::new(false),
        own_last: RwSignal::new(None),
        marked: RwSignal::new(None),
    });
}

/// The shared state.
pub fn use_chat_state() -> ChatState {
    expect_context::<ChatState>()
}

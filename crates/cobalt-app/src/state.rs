//! Server-side state (SSR only): the database, the encryption key and the web
//! storage root that every server function works against.
//!
//! It is installed once, at startup, and read from anywhere on the server
//! rather than passed through the Leptos context. Two reasons:
//!
//! - during server-side rendering a server function may be polled from a task
//!   that no longer carries the reactive owner, and a context lookup there
//!   fails — silently turning a card into an error state;
//! - there is exactly one of each anyway. `design/05_non_functional.md` §9
//!   requires that a single process hold the data directory, so a per-request
//!   copy would be a copy of the same thing.

use std::sync::{Arc, OnceLock};

use cobalt_core::ids::ChatSpaceId;
use cobalt_db::{Db, SecretCipher};
use cobalt_mail::Outbox;
use cobalt_storage::{RootStatus, StorageRoot};
use tokio::sync::{broadcast, RwLock};

/// The one state of this process, set by [`install`].
static STATE: OnceLock<AppState> = OnceLock::new();

/// Install the state. Called once, from the server's startup sequence.
///
/// # Panics
/// If called twice — two states would mean two databases.
pub fn install(state: AppState) {
    STATE
        .set(state)
        .unwrap_or_else(|_| panic!("アプリケーション状態は1度しか設定できません"));
}

/// The state of this process.
///
/// # Panics
/// If [`install`] has not run. That can only happen if a server function is
/// reached before the startup sequence completes, which the wiring prevents.
pub fn current() -> &'static AppState {
    STATE
        .get()
        .expect("アプリケーション状態が未設定のままサーバ関数が呼ばれました")
}

/// What the server shares with every request.
#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    /// The key that the secrets held at rest are encrypted with
    /// (`design/05_non_functional.md` §6.1). It is supplied from the
    /// environment, never from the database, and its absence stops the process
    /// before this state is built.
    pub encryption_key: Arc<str>,
    /// The cipher derived from that key, which is what actually seals and
    /// opens a mail account's connection password. Derived once: the key
    /// schedule is the same for every call.
    pub cipher: SecretCipher,
    /// The web storage root, absent until the initial setup names one
    /// (`design/09_runtime_spec.md` §1.2). It can change while the server
    /// runs, so it sits behind a lock rather than being fixed at startup.
    pub storage: Arc<RwLock<Option<StorageRoot>>>,
    /// Result of the last root probe, shown on the system settings screen
    /// (S-14) and used to switch the file-bearing features off (§1.1 step 5).
    pub storage_status: Arc<RwLock<RootStatus>>,
    /// Which chat spaces have just changed (`design/09_runtime_spec.md` §4.4).
    pub chat_feed: ChatFeed,
    /// Where attachments wait between being chosen in the compose form and
    /// the mail going out (S-08-2 C-08-10). Under the data directory, not the
    /// web storage: nobody browses it, and the daily sweep empties it.
    pub outbox: Outbox,
    /// True while a restore is running (`design/09_runtime_spec.md` §8.2 step 2).
    ///
    /// Everything that writes checks this: the database is being replaced
    /// underneath, and a request that lands mid-way would read half of one
    /// state and half of another.
    pub maintenance: Arc<RwLock<bool>>,
    /// SSO logins that went to the issuer and have not come back yet
    /// (`sso_service`). Process memory: one process, ten-minute lifetime.
    pub sso_pending: crate::sso_service::PendingLogins,
}

/// The nudge that tells a listening browser one space is worth re-reading.
///
/// Only the identifier travels. Whether a given listener may see what changed
/// is decided when they ask for it, which is what §4.4 requires — the check
/// happens at every delivery, not once when the connection opened. It also
/// means no message content passes through a channel that has not been
/// permission-checked.
#[derive(Clone)]
pub struct ChatFeed {
    sender: broadcast::Sender<ChatSpaceId>,
}

impl ChatFeed {
    /// How many nudges a slow listener may fall behind before it is dropped.
    ///
    /// A listener that loses its place simply re-reads the conversation, so a
    /// small buffer is enough and keeps a stalled browser from holding memory.
    const BACKLOG: usize = 64;

    /// Announce that a space changed.
    pub fn publish(&self, space: &ChatSpaceId) {
        // An error means nobody is listening, which is not a problem.
        let _ = self.sender.send(space.clone());
    }

    /// Listen for changes to any space.
    pub fn subscribe(&self) -> broadcast::Receiver<ChatSpaceId> {
        self.sender.subscribe()
    }
}

impl Default for ChatFeed {
    fn default() -> Self {
        let (sender, _) = broadcast::channel(Self::BACKLOG);
        Self { sender }
    }
}

impl AppState {
    /// Assemble the state from an open database and a probed root.
    pub fn new(
        db: Db,
        encryption_key: impl Into<Arc<str>>,
        storage: Option<StorageRoot>,
        storage_status: RootStatus,
        outbox_root: impl Into<std::path::PathBuf>,
    ) -> Self {
        let encryption_key: Arc<str> = encryption_key.into();
        Self {
            db,
            cipher: SecretCipher::new(&encryption_key),
            encryption_key,
            storage: Arc::new(RwLock::new(storage)),
            storage_status: Arc::new(RwLock::new(storage_status)),
            chat_feed: ChatFeed::default(),
            outbox: Outbox::new(outbox_root),
            maintenance: Arc::new(RwLock::new(false)),
            sso_pending: crate::sso_service::PendingLogins::default(),
        }
    }

    /// Take a newly configured root into use (E-14-01).
    ///
    /// Applied to the running process rather than left for the next start:
    /// somebody who has just told the system where to put files expects the
    /// file screens to work, not to be told to restart the server.
    pub async fn adopt_storage(&self, root: StorageRoot) {
        let status = root.probe().await;
        *self.storage.write().await = Some(root);
        *self.storage_status.write().await = status;
    }

    /// Whether a restore is in progress (§8.2).
    pub async fn under_maintenance(&self) -> bool {
        *self.maintenance.read().await
    }

    /// Enter or leave maintenance.
    pub async fn set_maintenance(&self, on: bool) {
        *self.maintenance.write().await = on;
    }

    /// The storage root, when one is configured and usable.
    pub async fn usable_storage(&self) -> Option<StorageRoot> {
        if !self.storage_status.read().await.is_ready() {
            return None;
        }
        self.storage.read().await.clone()
    }
}

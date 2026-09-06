//! Toasts (`design/10_standard_ui.md` §1.5).
//!
//! Bottom right, at most three at once. A success disappears after four
//! seconds; an error stays until it is dismissed, because the reader may need
//! to act on it.

use leptos::prelude::*;

/// How urgent a toast is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Error,
    Info,
}

impl ToastKind {
    fn class(self) -> &'static str {
        match self {
            Self::Success => "toast toast-success",
            Self::Error => "toast toast-error",
            Self::Info => "toast",
        }
    }

    /// Whether it clears itself. Errors do not
    /// (`design/screen_common.md` C-00-13).
    fn is_transient(self) -> bool {
        self != Self::Error
    }
}

/// One queued toast.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Toast {
    id: u32,
    kind: ToastKind,
    message: String,
}

/// The toast queue, provided once by the shell and reachable from any screen.
#[derive(Debug, Clone, Copy)]
pub struct Toasts {
    items: RwSignal<Vec<Toast>>,
    next_id: RwSignal<u32>,
}

/// The most toasts on screen at one time.
const MAX_VISIBLE: usize = 3;

/// How long a self-clearing toast lasts.
const TRANSIENT_MS: u64 = 4_000;

impl Toasts {
    /// Queue a toast.
    pub fn push(self, kind: ToastKind, message: impl Into<String>) {
        let id = self.next_id.get_untracked().wrapping_add(1);
        self.next_id.set(id);
        self.items.update(|items| {
            items.push(Toast {
                id,
                kind,
                message: message.into(),
            });
            // Oldest first out, so the newest is always visible.
            while items.len() > MAX_VISIBLE {
                items.remove(0);
            }
        });
        if kind.is_transient() {
            self.schedule_dismiss(id);
        }
    }

    /// 「保存しました」 and the like.
    pub fn success(self, message: impl Into<String>) {
        self.push(ToastKind::Success, message);
    }

    /// A failure the reader must acknowledge.
    pub fn error(self, message: impl Into<String>) {
        self.push(ToastKind::Error, message);
    }

    /// Remove one toast.
    pub fn dismiss(self, id: u32) {
        self.items
            .update(|items| items.retain(|toast| toast.id != id));
    }

    /// Clear a transient toast once its time is up. Server-rendered markup is
    /// replaced on hydration, so the timer only exists in the browser.
    fn schedule_dismiss(self, id: u32) {
        #[cfg(feature = "hydrate")]
        leptos::prelude::set_timeout(
            move || self.dismiss(id),
            std::time::Duration::from_millis(TRANSIENT_MS),
        );
        #[cfg(not(feature = "hydrate"))]
        let _ = (id, TRANSIENT_MS);
    }
}

/// Provide the toast queue to the tree below.
pub fn provide_toasts() -> Toasts {
    let toasts = Toasts {
        items: RwSignal::new(Vec::new()),
        next_id: RwSignal::new(0),
    };
    provide_context(toasts);
    toasts
}

/// Draw the queued toasts.
#[component]
pub fn ToastStack() -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    view! {
        <div class="toast-stack" aria-live="polite">
            <For
                each=move || toasts.items.get()
                key=|toast| toast.id
                let:toast
            >
                {
                    let id = toast.id;
                    view! {
                        <div class=toast.kind.class() role="status">
                            <span>{toast.message.clone()}</span>
                            <button
                                class="btn btn-icon"
                                aria-label="閉じる"
                                title="閉じる"
                                on:click=move |_| toasts.dismiss(id)
                            >
                                "✕"
                            </button>
                        </div>
                    }
                }
            </For>
        </div>
    }
}

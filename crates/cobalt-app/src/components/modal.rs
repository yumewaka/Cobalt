//! Modals and the confirmation dialog (`design/10_standard_ui.md` §1.4).
//!
//! A modal covers the page, closes on `Esc`, and — for anything destructive —
//! names what it is about to act on. The primary button says what will happen
//! (「削除する」), never 「はい」 (§5).

use leptos::prelude::*;

/// A modal panel.
#[component]
pub fn Modal(
    /// Heading of the panel.
    #[prop(into)]
    title: String,
    /// Runs when the panel is dismissed.
    on_close: Callback<()>,
    children: Children,
) -> impl IntoView {
    view! {
        <div
            class="modal-overlay"
            role="presentation"
            on:click=move |_| on_close.run(())
        >
            <div
                class="modal"
                role="dialog"
                aria-modal="true"
                tabindex="-1"
                // A click inside must not reach the backdrop's dismissal.
                on:click=|event| event.stop_propagation()
                // `event.key()` を直に呼ばない。ブラウザが自動入力した
                // ときの keydown には key が無く、呼ぶとアプリごと落ちる
                // （`components/keys.rs`）。
                on:keydown=move |event| {
                    if crate::components::key_of(&event) == "Escape" {
                        on_close.run(());
                    }
                }
            >
                <h2 class="section-heading">{title}</h2>
                {children()}
            </div>
        </div>
    }
}

/// A confirmation before something destructive (C-00-12).
#[component]
pub fn ConfirmDialog(
    /// Heading of the dialog.
    #[prop(into)]
    title: String,
    /// What is about to be acted on. Always named, never implied.
    #[prop(into)]
    target: String,
    /// Label of the primary button — a verb, e.g. 「削除する」.
    #[prop(into)]
    confirm_label: String,
    /// Extra explanation shown above the buttons.
    #[prop(optional)]
    children: Option<Children>,
    on_confirm: Callback<()>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    view! {
        <Modal title=title on_close=on_cancel>
            <p>{target}</p>
            {children.map(|children| children())}
            <div class="modal-actions">
                <button class="btn btn-secondary" on:click=move |_| on_cancel.run(())>
                    "キャンセル"
                </button>
                <button class="btn btn-danger" on:click=move |_| on_confirm.run(())>
                    {confirm_label}
                </button>
            </div>
        </Modal>
    }
}

//! The standard rendering of the shared states
//! (`design/screen_common.md` §3, `design/10_standard_ui.md` §2).

use cobalt_core::messages;
use leptos::prelude::*;

/// Nothing to show. Carries an optional primary action, which the caller
/// supplies only when the viewer may in fact create something.
#[component]
pub fn EmptyState(
    /// Overrides the default 「表示できるものがありません」.
    #[prop(into, default = String::new())]
    message: String,
    /// The primary action, shown only when the viewer has the permission.
    #[prop(optional)]
    children: Option<Children>,
) -> impl IntoView {
    let message = if message.is_empty() {
        messages::EMPTY.to_string()
    } else {
        message
    };
    view! {
        <div class="state-block">
            <p>{message}</p>
            {children.map(|children| children())}
        </div>
    }
}

/// A failed fetch, with the retry the specification requires. The area around
/// it keeps working — a card's failure never empties the screen.
#[component]
pub fn ErrorState(
    /// Overrides the default 「読み込みに失敗しました。…」.
    #[prop(into, default = String::new())]
    message: String,
    /// Runs the fetch again.
    #[prop(optional)]
    on_retry: Option<Callback<()>>,
) -> impl IntoView {
    let message = if message.is_empty() {
        messages::LOAD_FAILED.to_string()
    } else {
        message
    };
    view! {
        <div class="state-block">
            <p class="alert alert-error">{message}</p>
            {on_retry.map(|retry| {
                view! {
                    <button
                        class="btn btn-secondary"
                        on:click=move |_| retry.run(())
                    >
                        "再試行"
                    </button>
                }
            })}
        </div>
    }
}

/// The viewer may not see this. Says nothing about whether it exists
/// (`design/08_authz.md` §11).
#[component]
pub fn ForbiddenState(
    /// Where 「戻る」 leads.
    #[prop(into)]
    back_href: String,
    /// Label of that link.
    #[prop(into, default = String::from("前の画面へ戻る"))]
    back_label: String,
) -> impl IntoView {
    view! {
        <div class="state-block">
            <p>{messages::FORBIDDEN}</p>
            <a class="btn btn-text" href=back_href>
                {back_label}
            </a>
        </div>
    }
}

/// Placeholder rows shaped like the list they stand in for. Whatever is
/// already on screen stays put while these show
/// (`design/screen_common.md` §3).
#[component]
pub fn ListSkeleton(
    /// How many rows to draw.
    #[prop(default = 3)]
    rows: usize,
) -> impl IntoView {
    view! {
        <div aria-hidden="true">
            {(0..rows).map(|_| view! { <div class="skeleton"></div> }).collect_view()}
        </div>
    }
}

//! Stand-ins for the features that are specified but not yet built.
//!
//! Each names the screen it will become and the specification that defines it,
//! so the navigation of `design/screen_common.md` §1.1 is complete and
//! walkable from the first release, and no entry leads nowhere.

use leptos::prelude::*;

/// A screen that is designed but not implemented yet.
#[component]
pub fn PlaceholderPage(
    /// The title the finished screen will carry.
    #[prop(into)]
    title: String,
    /// Screen identifier, e.g. `S-06`.
    #[prop(into)]
    screen_id: String,
    /// The specification file that defines it.
    #[prop(into)]
    spec: String,
) -> impl IntoView {
    view! {
        <main class="pane-main">
            <h1 class="pane-title">{title}</h1>
            <div class="state-block">
                <p>"この機能は準備中です。"</p>
                <p class="caption">{format!("画面 {screen_id} ／ 仕様: design/{spec}")}</p>
            </div>
        </main>
    }
}

/// A route that matches nothing (`design/screen_common.md` §3, 未検出).
#[component]
pub fn NotFoundPage() -> impl IntoView {
    view! {
        <main class="pane-main">
            <h1 class="pane-title">"未検出"</h1>
            <div class="state-block">
                <p>{cobalt_core::messages::NOT_FOUND}</p>
                <a class="btn btn-text" href="/">
                    "ホームへ戻る"
                </a>
            </div>
        </main>
    }
}

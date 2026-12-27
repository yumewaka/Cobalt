//! 個人設定（S-13）.
//!
//! Five views over one person. The menu is pane 2 and the open view pane 3,
//! the same shape as システム設定 (S-14). Two of the views come from the
//! features that own their data — S-13-3 from メール, S-13-4 from 通知 — and
//! are only placed here.

pub mod display;
mod profile;
mod security;

use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

use crate::pages::account::display::DisplayView;
use crate::pages::account::profile::ProfileView;
use crate::pages::account::security::SecurityView;
use crate::pages::mail::MailAccountsPage;
use crate::pages::notifications::NotificationSettingsView;

/// Which view is open (C-13-01).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountPane {
    Profile,
    Security,
    Mail,
    Notifications,
    Display,
}

impl AccountPane {
    fn label(self) -> &'static str {
        match self {
            Self::Profile => "プロフィール",
            Self::Security => "ログインとセキュリティ",
            Self::Mail => "メールアカウント",
            Self::Notifications => "通知設定",
            Self::Display => "表示設定",
        }
    }

    /// The `?view=` value other screens link with (`/account?view=mail`).
    fn from_key(key: &str) -> Option<Self> {
        match key {
            "profile" => Some(Self::Profile),
            "security" => Some(Self::Security),
            "mail" => Some(Self::Mail),
            "notifications" => Some(Self::Notifications),
            "display" => Some(Self::Display),
            _ => None,
        }
    }
}

/// The menu, in the order of §1.
const PANES: [AccountPane; 5] = [
    AccountPane::Profile,
    AccountPane::Security,
    AccountPane::Mail,
    AccountPane::Notifications,
    AccountPane::Display,
];

/// S-13.
#[component]
pub fn AccountPage() -> impl IntoView {
    // 開く先は URL で決まり、以後はこの画面の中で切り替える。サーバも
    // ブラウザも同じ URL から同じ値を読むので、最初の組み立てが食い違わない。
    let query = use_query_map();
    let opening = query
        .get_untracked()
        .get("view")
        .as_deref()
        .and_then(AccountPane::from_key)
        .unwrap_or(AccountPane::Profile);
    let chosen = RwSignal::new(opening);

    view! {
        <aside class="pane-list">
            <div class="pane-header">
                <h2 class="section-heading">"個人設定"</h2>
            </div>
            <ul class="plain-list">
                {PANES
                    .into_iter()
                    .map(|pane| {
                        view! {
                            <li>
                                <button
                                    class="btn btn-text settings-menu-item"
                                    class:selected=move || chosen.get() == pane
                                    on:click=move |_| chosen.set(pane)
                                >
                                    {pane.label()}
                                </button>
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
        </aside>

        <main class="pane-main">
            // 読んでいるのは素の信号だけ。資源を持つ部品はこの中で組み立てて
            // よい——信号が動いたときにだけ作り直され、水和の最中には動かない。
            {move || match chosen.get() {
                AccountPane::Profile => view! { <ProfileView /> }.into_any(),
                AccountPane::Security => view! { <SecurityView /> }.into_any(),
                AccountPane::Mail => view! { <MailAccountsPage /> }.into_any(),
                AccountPane::Notifications => view! { <NotificationSettingsView /> }.into_any(),
                AccountPane::Display => view! { <DisplayView /> }.into_any(),
            }}
        </main>
    }
}

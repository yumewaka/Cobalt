//! システム設定（S-14）.
//!
//! Five views over one record. The menu on the left marks the ones nothing has
//! been put into yet (C-14-01), because the whole point of this screen on a
//! fresh instance is to show what is still missing.
//!
//! Every view saves only its own fields, and the server applies the change on
//! top of what is stored. So two people editing different views cannot undo
//! each other, and no view has to send back settings it never showed.

mod auth;
mod backup;
pub use backup::readable_size;
mod meeting;
mod notification;
mod setup;
mod storage;

use leptos::prelude::*;

use crate::components::{ErrorState, ListSkeleton};
use crate::pages::admin::readable;
use crate::pages::settings::auth::AuthView;
use crate::pages::settings::backup::BackupView;
use crate::pages::settings::meeting::MeetingView;
use crate::pages::settings::notification::NotificationView;
use crate::pages::settings::setup::SetupView;
use crate::pages::settings::storage::StorageView;
use crate::server_fns::settings::get_settings;
use crate::server_fns::views::SettingsView;

/// Which of the views is open (C-14-01).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPane {
    Storage,
    Auth,
    Notification,
    Meeting,
    /// バックアップ・復旧（S-14-6、F-16）。
    Backup,
    /// Shown instead of the rest until the root is named (§3 初期セットアップ).
    Setup,
}

impl SettingsPane {
    fn label(self) -> &'static str {
        match self {
            Self::Storage => "ストレージ",
            Self::Auth => "認証・SSO",
            Self::Notification => "通知・メール送信",
            Self::Meeting => "Web会議",
            Self::Backup => "バックアップ・復旧",
            Self::Setup => "初期セットアップ",
        }
    }

    /// Whether this view still has nothing in it, which puts a ● beside it.
    fn unset(self, settings: &SettingsView) -> bool {
        match self {
            Self::Storage => settings.storage_root_path.trim().is_empty(),
            Self::Auth => !settings.sso_enabled,
            Self::Notification => !settings.smtp_enabled,
            Self::Meeting => settings.media_server_url.trim().is_empty(),
            // 保存先が決まっていなければ、取りようがない。
            Self::Backup => settings.backup_path.trim().is_empty(),
            Self::Setup => false,
        }
    }
}

/// The four views the menu offers, in the order of §1.
const PANES: [SettingsPane; 5] = [
    SettingsPane::Storage,
    SettingsPane::Auth,
    SettingsPane::Notification,
    SettingsPane::Meeting,
    SettingsPane::Backup,
];

/// S-14.
#[component]
pub fn SettingsPage() -> impl IntoView {
    let revision = RwSignal::new(0_u32);
    let chosen = RwSignal::new(Option::<SettingsPane>::None);

    let settings = Resource::new(
        move || revision.get(),
        |_| async move { get_settings().await },
    );

    view! {
        <Suspense fallback=|| {
            view! {
                <aside class="pane-list">
                    <ListSkeleton rows=4 />
                </aside>
                <main class="pane-main">
                    <ListSkeleton rows=8 />
                </main>
            }
        }>
            {move || settings.get().map(|__loaded| {
                match __loaded {
                    Ok(loaded) => view! { <Panes loaded=loaded chosen=chosen revision=revision /> }
                        .into_any(),
                    // 「管理者」組織でなければ、ここで共通の権限なし表示に落ちる。
                    Err(error) => {
                        view! {
                            <main class="pane-main">
                                <ErrorState message=readable(&error) />
                            </main>
                        }
                            .into_any()
                    }
                }
            })}
        </Suspense>
    }
}

/// The menu and whichever view it points at.
#[component]
fn Panes(
    loaded: SettingsView,
    chosen: RwSignal<Option<SettingsPane>>,
    revision: RwSignal<u32>,
) -> impl IntoView {
    let held = StoredValue::new(loaded.clone());
    // root が無いうちは、まず初期セットアップに案内する（§3）。選び直せば
    // 他のビューにも入れる——設定の途中で見比べたいことはある。
    let opening = if loaded.setup_completed {
        SettingsPane::Storage
    } else {
        SettingsPane::Setup
    };
    let showing = move || chosen.get().unwrap_or(opening);

    view! {
        <aside class="pane-list">
            <div class="pane-header">
                <h2 class="section-heading">"システム設定"</h2>
            </div>
            <ul class="plain-list">
                {PANES
                    .into_iter()
                    .map(|pane| {
                        let settings = held.get_value();
                        view! {
                            <li>
                                <button
                                    class="btn btn-text settings-menu-item"
                                    class:selected=move || showing() == pane
                                    on:click=move |_| chosen.set(Some(pane))
                                >
                                    {pane.label()}
                                    // 未設定の項目には●を付ける（C-14-01）。
                                    <Show when=move || pane.unset(&settings)>
                                        <span class="unset-mark" title="未設定">"●"</span>
                                    </Show>
                                </button>
                            </li>
                        }
                    })
                    .collect_view()}
                <Show when=move || !held.get_value().setup_completed>
                    <li>
                        <button
                            class="btn btn-text settings-menu-item"
                            class:selected=move || showing() == SettingsPane::Setup
                            on:click=move |_| chosen.set(Some(SettingsPane::Setup))
                        >
                            {SettingsPane::Setup.label()}
                        </button>
                    </li>
                </Show>
            </ul>
        </aside>

        <main class="pane-main">
            {move || {
                let settings = held.get_value();
                match showing() {
                    SettingsPane::Storage => {
                        view! { <StorageView settings=settings revision=revision /> }.into_any()
                    }
                    SettingsPane::Auth => {
                        view! { <AuthView settings=settings revision=revision /> }.into_any()
                    }
                    SettingsPane::Notification => {
                        view! { <NotificationView settings=settings revision=revision /> }
                            .into_any()
                    }
                    SettingsPane::Meeting => {
                        view! { <MeetingView settings=settings revision=revision /> }.into_any()
                    }
                    SettingsPane::Backup => view! { <BackupView /> }.into_any(),
                    SettingsPane::Setup => {
                        view! { <SetupView settings=settings chosen=chosen /> }.into_any()
                    }
                }
            }}
            <AuditLine settings=held.get_value() />
        </main>
    }
}

/// 最終更新者と更新日時（C-14-15）.
#[component]
fn AuditLine(settings: SettingsView) -> impl IntoView {
    let when = crate::pages::settings::storage::readable_time(&settings.updated_at);
    view! {
        <p class="caption muted settings-audit">
            "最終更新：" {settings.updated_by} " / " {when}
        </p>
    }
}

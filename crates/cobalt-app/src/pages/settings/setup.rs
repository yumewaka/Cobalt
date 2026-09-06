//! 初期セットアップ（S-14-5）.
//!
//! Only one item actually blocks an instance: without a storage root, nothing
//! that touches files can run (§7 設定の依存関係). The rest can be filled in
//! later, so they are listed as what is still missing rather than as steps to
//! be marched through.

use leptos::prelude::*;

use crate::pages::settings::SettingsPane;
use crate::server_fns::views::SettingsView;

/// S-14-5.
#[component]
pub fn SetupView(settings: SettingsView, chosen: RwSignal<Option<SettingsPane>>) -> impl IntoView {
    let storage_done = !settings.storage_root_path.trim().is_empty();
    let steps = [
        (
            SettingsPane::Storage,
            "Webストレージ root",
            storage_done,
            true,
            "ファイル・添付・録画の置き場所です。設定するまで、これらの機能は利用できません。",
        ),
        (
            SettingsPane::Notification,
            "メール送信（SMTP）",
            settings.smtp_enabled,
            false,
            "通知メールと予定の招待メールに使います。後から設定できます。",
        ),
        (
            SettingsPane::Auth,
            "SSO(OIDC)",
            settings.sso_enabled,
            false,
            "外部の認証基盤と繋ぐ場合に設定します。ローカル認証だけでも運用できます。",
        ),
        (
            SettingsPane::Meeting,
            "メディアサーバ",
            !settings.media_server_url.trim().is_empty(),
            false,
            "Web会議に使います。後から設定できます。",
        ),
    ];

    view! {
        <section class="settings-form">
            <header class="main-header">
                <h2>"初期セットアップ"</h2>
            </header>

            <Show when=move || !storage_done>
                <p class="alert alert-warning">
                    "Webストレージの root を設定するまで、ファイルを扱う機能は利用できません"
                </p>
            </Show>
            <Show when=move || storage_done>
                <p class="alert alert-success">
                    "必須の設定は完了しています。残りは必要になったときで構いません。"
                </p>
            </Show>

            <ul class="plain-list setup-steps">
                {steps
                    .into_iter()
                    .map(|(pane, title, done, required, note)| {
                        view! {
                            <li class="setup-step">
                                <span class="setup-mark">{if done { "✅" } else { "○" }}</span>
                                <div class="setup-body">
                                    <strong>{title}</strong>
                                    <Show when=move || required>
                                        <span class="field-required-mark">"必須"</span>
                                    </Show>
                                    <p class="caption muted">{note}</p>
                                </div>
                                <button
                                    class="btn btn-secondary"
                                    on:click=move |_| chosen.set(Some(pane))
                                >
                                    {if done { "確認" } else { "設定" }}
                                </button>
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
        </section>
    }
}

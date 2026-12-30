//! 通知・メール送信（S-14-3）.
//!
//! This is the setting the rest of the system waits on: until an SMTP server
//! is here, the invitation mail of S-09 and every mail notification of S-12
//! have nowhere to go. So the screen says that plainly rather than leaving it
//! to be discovered (§3 未設定の警告).

use leptos::prelude::*;

use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::pages::settings::auth::ProbeLine;
use crate::server_fns::settings::{
    regenerate_push_keys, save_delivery_settings, test_smtp_settings,
};
use crate::server_fns::views::SettingsView;

/// S-14-3.
#[component]
pub fn NotificationView(settings: SettingsView, revision: RwSignal<u32>) -> impl IntoView {
    let toasts = expect_context::<Toasts>();

    let enabled = RwSignal::new(settings.smtp_enabled);
    let host = RwSignal::new(settings.smtp_host.clone());
    let port = RwSignal::new(settings.smtp_port.to_string());
    let encryption = RwSignal::new(settings.smtp_encryption.clone());
    let username = RwSignal::new(settings.smtp_username.clone());
    let password = RwSignal::new(String::new());
    let from = RwSignal::new(settings.smtp_from_address.clone());
    let password_stored = settings.smtp_password_stored;
    let push_public = settings.push_public_key.clone();
    let regenerating = RwSignal::new(false);
    let confirming_keys = RwSignal::new(false);

    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);
    let probe = RwSignal::new(None::<(bool, String)>);
    let probing = RwSignal::new(false);

    let store = move |_| {
        saving.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            let outcome = save_delivery_settings(
                enabled.get_untracked(),
                host.get_untracked(),
                port.get_untracked().trim().parse().unwrap_or(0),
                encryption.get_untracked(),
                username.get_untracked(),
                password.get_untracked(),
                from.get_untracked(),
                // 鍵は貼らせない。起動時に作り、ここでは再生成だけ。
                String::new(),
            )
            .await;
            match outcome {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    password.set(String::new());
                    revision.update(|value| *value += 1);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    // テストは保存済みの設定で走る（サーバ側が鍵を持っているのはそちらだけ）。
    let try_smtp = move |_| {
        probing.set(true);
        probe.set(None);
        leptos::task::spawn_local(async move {
            match test_smtp_settings().await {
                Ok(result) => probe.set(Some((result.ok, result.detail))),
                Err(failure) => probe.set(Some((false, readable(&failure)))),
            }
            probing.set(false);
        });
    };

    view! {
        <section class="settings-form">
            <header class="main-header">
                <h2>"通知・メール送信"</h2>
            </header>

            <Show when=move || !enabled.get()>
                <p class="alert alert-warning">
                    "メール送信が設定されていないため、メール通知は届きません"
                </p>
            </Show>

            <label class="field-check">
                <input
                    type="checkbox"
                    prop:checked=move || enabled.get()
                    on:change=move |event| enabled.set(event_target_checked(&event))
                />
                " システム共通の SMTP を使う"
            </label>

            <div class="field-row">
                <div class="field">
                    <label class="field-label" for="smtp-host">"サーバ"</label>
                    <input
                        id="smtp-host"
                        class="input"
                        placeholder="smtp.example.jp"
                        prop:value=move || host.get()
                        on:input=move |event| host.set(event_target_value(&event))
                    />
                </div>
                <div class="field">
                    <label class="field-label" for="smtp-port">"ポート"</label>
                    <input
                        id="smtp-port"
                        class="input input-narrow"
                        type="number"
                        min="1"
                        max="65535"
                        prop:value=move || port.get()
                        on:input=move |event| port.set(event_target_value(&event))
                    />
                </div>
                <div class="field">
                    <label class="field-label" for="smtp-enc">"暗号化"</label>
                    <select
                        id="smtp-enc"
                        class="input input-narrow"
                        on:change=move |event| encryption.set(event_target_value(&event))
                    >
                        {[("starttls", "STARTTLS"), ("ssl_tls", "SSL/TLS"), ("none", "なし")]
                            .into_iter()
                            .map(|(value, label)| {
                                view! {
                                    <option
                                        value=value
                                        selected=move || encryption.get() == value
                                    >
                                        {label}
                                    </option>
                                }
                            })
                            .collect_view()}
                    </select>
                </div>
            </div>

            <div class="field">
                <label class="field-label" for="smtp-user">"ユーザ名"</label>
                <input
                    id="smtp-user"
                    class="input"
                    prop:value=move || username.get()
                    on:input=move |event| username.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="smtp-pass">"パスワード"</label>
                <input
                    id="smtp-pass"
                    class="input"
                    type="password"
                    autocomplete="new-password"
                    placeholder=if password_stored { "保存済み（変更する場合のみ入力）" } else { "" }
                    prop:value=move || password.get()
                    on:input=move |event| password.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="smtp-from">"差出人アドレス"</label>
                <input
                    id="smtp-from"
                    class="input"
                    placeholder="no-reply@example.jp"
                    prop:value=move || from.get()
                    on:input=move |event| from.set(event_target_value(&event))
                />
            </div>

            <div class="dialog-actions">
                <button
                    class="btn btn-secondary"
                    prop:disabled=move || probing.get() || !password_stored
                    on:click=try_smtp
                >
                    {move || if probing.get() { "送信中…" } else { "接続テスト" }}
                </button>
            </div>
            <Show when=move || !password_stored>
                <p class="caption muted">
                    "接続テストは、保存した設定に対して行います。先に保存してください。"
                </p>
            </Show>
            <ProbeLine probe=probe />

            <h3 class="section-heading">"ブラウザプッシュ"</h3>
            // 鍵は起動時に自動で作られる（VAPID）。管理者が触るのは再生成だけ。
            <p class="caption">
                {if push_public.is_empty() {
                    "配信用の鍵：未生成（サーバを起動すると自動で作られます）".to_string()
                } else {
                    format!(
                        "配信用の鍵：生成済み（公開鍵 {}…）",
                        push_public.chars().take(12).collect::<String>()
                    )
                }}
            </p>
            <Show when=move || !confirming_keys.get()>
                <button
                    class="btn btn-secondary btn-small"
                    on:click=move |_| confirming_keys.set(true)
                >
                    "鍵を再生成"
                </button>
            </Show>
            <Show when=move || confirming_keys.get()>
                <p class="alert">
                    "再生成すると、登録済みの端末はすべて無効になり、各自が端末で登録し直す必要があります。"
                </p>
                <div class="dialog-actions">
                    <button
                        class="btn btn-secondary"
                        prop:disabled=move || regenerating.get()
                        on:click=move |_| confirming_keys.set(false)
                    >
                        "やめる"
                    </button>
                    <button
                        class="btn btn-danger"
                        prop:disabled=move || regenerating.get()
                        on:click=move |_| {
                            regenerating.set(true);
                            leptos::task::spawn_local(async move {
                                match regenerate_push_keys().await {
                                    Ok(_) => {
                                        toasts.success("鍵を再生成しました");
                                        confirming_keys.set(false);
                                        revision.update(|value| *value += 1);
                                    }
                                    Err(failure) => error.set(Some(readable(&failure))),
                                }
                                let _ = regenerating.try_set(false);
                            });
                        }
                    >
                        {move || if regenerating.get() { "再生成中…" } else { "再生成する" }}
                    </button>
                </div>
            </Show>

            <Show when=move || error.get().is_some()>
                <p class="alert alert-error">{move || error.get()}</p>
            </Show>
            <div class="dialog-actions">
                <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=store>
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
            </div>
        </section>
    }
}

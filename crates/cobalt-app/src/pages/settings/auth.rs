//! 認証・SSO（S-14-2）.
//!
//! The client secret follows the rule the mail settings established: it is
//! never read back, the box shows only whether one is on record, and leaving
//! it empty keeps what is stored (§7).
//!
//! Turning SSO on is refused while the connection settings are incomplete
//! (E-14-04). The check runs here as well as on the server, so the switch does
//! not appear to work and then fail on save.

use leptos::prelude::*;

use crate::components::{ConfirmDialog, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::settings::{save_auth_settings, test_sso_settings};
use crate::server_fns::views::SettingsView;

/// S-14-2.
#[component]
pub fn AuthView(settings: SettingsView, revision: RwSignal<u32>) -> impl IntoView {
    let toasts = expect_context::<Toasts>();

    let sso_enabled = RwSignal::new(settings.sso_enabled);
    let issuer = RwSignal::new(settings.sso_issuer_url.clone());
    let client_id = RwSignal::new(settings.sso_client_id.clone());
    let client_secret = RwSignal::new(String::new());
    let match_key = RwSignal::new(if settings.sso_match_key.is_empty() {
        "email".to_string()
    } else {
        settings.sso_match_key.clone()
    });
    let min_length = RwSignal::new(settings.password_min_length.to_string());
    let want_upper = RwSignal::new(settings.password_require_upper);
    let want_lower = RwSignal::new(settings.password_require_lower);
    let want_digit = RwSignal::new(settings.password_require_digit);
    let want_symbol = RwSignal::new(settings.password_require_symbol);
    let hours = RwSignal::new(settings.session_hours.to_string());
    let days = RwSignal::new(settings.session_persistent_days.to_string());
    let attempts = RwSignal::new(settings.login_attempt_limit.to_string());
    let lock_minutes = RwSignal::new(settings.login_lock_minutes.to_string());

    let secret_stored = settings.sso_client_secret_stored;
    let was_enabled = settings.sso_enabled;
    let redirect = settings.redirect_uri.clone();

    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);
    let probe = RwSignal::new(None::<(bool, String)>);
    let probing = RwSignal::new(false);
    // SSO を切るときだけ確認する（E-14-07）。
    let confirming = RwSignal::new(false);

    let store = move || {
        saving.set(true);
        error.set(None);
        confirming.set(false);
        leptos::task::spawn_local(async move {
            let outcome = save_auth_settings(
                sso_enabled.get_untracked(),
                issuer.get_untracked(),
                client_id.get_untracked(),
                client_secret.get_untracked(),
                match_key.get_untracked(),
                min_length.get_untracked().trim().parse().unwrap_or(0),
                want_upper.get_untracked(),
                want_lower.get_untracked(),
                want_digit.get_untracked(),
                want_symbol.get_untracked(),
                hours.get_untracked().trim().parse().unwrap_or(0),
                days.get_untracked().trim().parse().unwrap_or(0),
                attempts.get_untracked().trim().parse().unwrap_or(0),
                lock_minutes.get_untracked().trim().parse().unwrap_or(0),
            )
            .await;
            match outcome {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    // 入力欄には残さない。保存済みは表示で伝える。
                    client_secret.set(String::new());
                    revision.update(|value| *value += 1);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    let submit = move |_| {
        // SSO でログイン中の人がいる状態で切るのは、次回の入り方が変わる（E-14-07）。
        if was_enabled && !sso_enabled.get_untracked() {
            confirming.set(true);
            return;
        }
        store();
    };

    let try_issuer = move |_| {
        probing.set(true);
        probe.set(None);
        leptos::task::spawn_local(async move {
            match test_sso_settings(issuer.get_untracked()).await {
                Ok(result) => probe.set(Some((result.ok, result.detail))),
                Err(failure) => probe.set(Some((false, readable(&failure)))),
            }
            probing.set(false);
        });
    };

    // E-14-04: 接続設定が埋まるまでは、有効にさせない。
    let sso_ready = move || {
        cobalt_core::settings::issuer_scheme_allowed(issuer.get().trim())
            && !client_id.get().trim().is_empty()
            && (secret_stored || !client_secret.get().trim().is_empty())
    };

    view! {
        <section class="settings-form">
            <header class="main-header">
                <h2>"認証・SSO"</h2>
            </header>

            <label class="field-check">
                <input
                    type="checkbox"
                    prop:checked=move || sso_enabled.get()
                    prop:disabled=move || !sso_ready() && !sso_enabled.get()
                    on:change=move |event| sso_enabled.set(event_target_checked(&event))
                />
                " SSO(OIDC) を有効にする"
            </label>
            <Show when=move || !sso_ready() && !sso_enabled.get()>
                <p class="caption muted">"SSO の接続設定を入力してください"</p>
            </Show>

            <div class="field">
                <label class="field-label" for="sso-issuer">"発行者URL"</label>
                <input
                    id="sso-issuer"
                    class="input"
                    placeholder="https://sso.example.jp"
                    prop:value=move || issuer.get()
                    on:input=move |event| issuer.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="sso-client">"クライアントID"</label>
                <input
                    id="sso-client"
                    class="input"
                    prop:value=move || client_id.get()
                    on:input=move |event| client_id.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="sso-secret">"クライアント秘密"</label>
                <input
                    id="sso-secret"
                    class="input"
                    type="password"
                    autocomplete="new-password"
                    placeholder=if secret_stored { "保存済み（変更する場合のみ入力）" } else { "" }
                    prop:value=move || client_secret.get()
                    on:input=move |event| client_secret.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <span class="field-label">"リダイレクトURI"</span>
                <p class="caption">
                    "SSO 側には、cobalt の公開URLに " <code>{redirect.clone()}</code>
                    " を足したものを登録してください"
                </p>
            </div>
            <div class="field">
                <label class="field-label" for="sso-key">"ユーザ突合キー"</label>
                <select
                    id="sso-key"
                    class="input input-narrow"
                    on:change=move |event| match_key.set(event_target_value(&event))
                >
                    {[
                        ("email", "メールアドレス"),
                        ("user_id", "ユーザID"),
                        ("external_id", "外部識別子"),
                    ]
                        .into_iter()
                        .map(|(value, label)| {
                            view! {
                                <option value=value selected=move || match_key.get() == value>
                                    {label}
                                </option>
                            }
                        })
                        .collect_view()}
                </select>
            </div>

            <div class="dialog-actions">
                <button
                    class="btn btn-secondary"
                    prop:disabled=move || probing.get()
                    on:click=try_issuer
                >
                    {move || if probing.get() { "確認中…" } else { "接続テスト" }}
                </button>
            </div>
            <ProbeLine probe=probe />

            <h3 class="section-heading">"パスワード要件"</h3>
            <div class="field-row">
                <div class="field">
                    <label class="field-label" for="pw-min">"最小文字数"</label>
                    <input
                        id="pw-min"
                        class="input input-narrow"
                        type="number"
                        min="8"
                        max="128"
                        prop:value=move || min_length.get()
                        on:input=move |event| min_length.set(event_target_value(&event))
                    />
                </div>
            </div>
            <div class="field-row">
                {[
                    ("英大文字", want_upper),
                    ("英小文字", want_lower),
                    ("数字", want_digit),
                    ("記号", want_symbol),
                ]
                    .into_iter()
                    .map(|(label, flag)| {
                        view! {
                            <label class="field-check">
                                <input
                                    type="checkbox"
                                    prop:checked=move || flag.get()
                                    on:change=move |event| flag.set(event_target_checked(&event))
                                />
                                " " {label}
                            </label>
                        }
                    })
                    .collect_view()}
            </div>
            <p class="caption muted">
                "既存のパスワードには遡って適用されず、次回の変更時から効きます"
            </p>

            <h3 class="section-heading">"セッション"</h3>
            <div class="field-row">
                <div class="field">
                    <label class="field-label" for="ses-hours">"有効期間（通常）"</label>
                    <input
                        id="ses-hours"
                        class="input input-narrow"
                        type="number"
                        min="1"
                        max="24"
                        prop:value=move || hours.get()
                        on:input=move |event| hours.set(event_target_value(&event))
                    />
                    " 時間"
                </div>
                <div class="field">
                    <label class="field-label" for="ses-days">"有効期間（保持時）"</label>
                    <input
                        id="ses-days"
                        class="input input-narrow"
                        type="number"
                        min="1"
                        max="90"
                        prop:value=move || days.get()
                        on:input=move |event| days.set(event_target_value(&event))
                    />
                    " 日"
                </div>
            </div>
            <div class="field-row">
                <div class="field">
                    <label class="field-label" for="try-limit">"ログイン試行の上限"</label>
                    <input
                        id="try-limit"
                        class="input input-narrow"
                        type="number"
                        min="3"
                        max="20"
                        prop:value=move || attempts.get()
                        on:input=move |event| attempts.set(event_target_value(&event))
                    />
                    " 回"
                </div>
                <div class="field">
                    <label class="field-label" for="lock-min">"ロック時間"</label>
                    <input
                        id="lock-min"
                        class="input input-narrow"
                        type="number"
                        min="1"
                        prop:value=move || lock_minutes.get()
                        on:input=move |event| lock_minutes.set(event_target_value(&event))
                    />
                    " 分"
                </div>
            </div>
            <p class="caption muted">"既存のセッションには、次回ログインから反映されます"</p>

            <Show when=move || error.get().is_some()>
                <p class="alert alert-error">{move || error.get()}</p>
            </Show>
            <div class="dialog-actions">
                <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=submit>
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
            </div>
        </section>

        <Show when=move || confirming.get()>
            <ConfirmDialog
                title="SSO を無効にします"
                target="SSO(OIDC)"
                confirm_label="無効にする"
                on_confirm=Callback::new(move |()| store())
                on_cancel=Callback::new(move |()| confirming.set(false))
            >
                <p>
                    "SSO を無効にすると、SSO でログインしているユーザーは次回からローカル認証が必要になります。"
                </p>
            </ConfirmDialog>
        </Show>
    }
}

/// The result of a connection test (§3).
#[component]
pub fn ProbeLine(probe: RwSignal<Option<(bool, String)>>) -> impl IntoView {
    view! {
        <Show when=move || probe.get().is_some()>
            {move || {
                probe
                    .get()
                    .map(|(ok, detail)| {
                        let class = if ok { "alert alert-success" } else { "alert alert-error" };
                        view! { <p class=class>{detail}</p> }
                    })
            }}
        </Show>
    }
}

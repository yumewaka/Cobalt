//! Login (S-01) and the forced password change (S-01-2).
//!
//! This screen sits outside the shell: no feature switcher, no header
//! (`design/screen_login.md` §0).

use cobalt_core::messages;
use leptos::prelude::*;
use leptos_router::hooks::use_query_map;

use crate::shell::GoTo;

use crate::server_fns::auth::{
    get_current_user, get_login_screen_info, ChangeOwnPassword, LocalLogin, LoginResponse,
    LoginScreenInfo,
};

/// S-01. Redirects onward once a session exists, and switches to S-01-2 while
/// a temporary password is in force.
#[component]
pub fn LoginPage() -> impl IntoView {
    let session = Resource::new(|| (), |()| get_current_user());
    let info = Resource::new(|| (), |()| get_login_screen_info());

    view! {
        <div class="login-screen">
            <div class="login-card">
                <h1 class="login-brand">"cobalt"</h1>
                <Suspense fallback=|| view! { <crate::components::ListSkeleton rows=3 /> }>
                    // 揃った値を読む（`storage/tree.rs` の同じ箇所を参照）。
                    {move || session.get().zip(info.get()).map(|(held_session, held_info)| {
                        let current = held_session.ok().flatten();
                        let screen = held_info.unwrap_or(LoginScreenInfo {
                            sso_enabled: false,
                            password_min_length: 12,
                            password_requirements: "英大文字・英小文字・数字".to_string(),
                        });
                        match current {
                            // Signed in and past the temporary password: this
                            // screen has nothing left to do.
                            Some(user) if !user.must_change_password => {
                                view! { <GoTo path=return_path() /> }.into_any()
                            }
                            Some(_) => view! { <PasswordChangeView info=screen /> }.into_any(),
                            None => view! { <LoginForm info=screen /> }.into_any(),
                        }
                    })}
                </Suspense>
            </div>
        </div>
    }
}

/// S-01-1 — the credential form.
#[component]
fn LoginForm(info: LoginScreenInfo) -> impl IntoView {
    let login = ServerAction::<LocalLogin>::new();
    let identifier = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let persistent = RwSignal::new(false);
    let reveal = RwSignal::new(false);
    let identifier_error = RwSignal::new(Option::<String>::None);
    let password_error = RwSignal::new(Option::<String>::None);
    let form_error = RwSignal::new(Option::<String>::None);
    let destination = return_path();
    // SSO の戻り口（`/api/sso/callback`）は結果を `?sso=` に載せてここへ戻す
    // （E-01-09、screen_login.md §7）。
    let sso_notice = sso_notice();

    // A rejected attempt clears the password field and puts the cursor back
    // in it (`design/screen_login.md` E-01-03).
    Effect::new(move |_| {
        let Some(result) = login.value().get() else {
            return;
        };
        match result {
            Ok(LoginResponse::Success { must_change }) => {
                form_error.set(None);
                // A temporary password keeps the visitor on S-01-2; the
                // address they were headed for waits in `next`.
                if must_change {
                    navigate_to(&format!("/login?next={destination}"));
                } else {
                    navigate_to(&destination);
                }
            }
            Ok(LoginResponse::Invalid) => {
                password.set(String::new());
                form_error.set(Some(messages::LOGIN_FAILED.to_string()));
            }
            Ok(LoginResponse::Locked {
                retry_after_seconds,
            }) => {
                password.set(String::new());
                form_error.set(Some(format!(
                    "{}（残り約{}分）",
                    messages::LOGIN_LOCKED,
                    retry_after_seconds.div_euclid(60) + 1
                )));
            }
            Err(_) => {
                form_error.set(Some(messages::LOGIN_UNREACHABLE.to_string()));
            }
        }
    });

    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        // Validation runs before anything is sent (E-01-01).
        let id_value = identifier.get_untracked().trim().to_string();
        let password_value = password.get_untracked();
        identifier_error.set(
            id_value
                .is_empty()
                .then(|| messages::LOGIN_ID_REQUIRED.to_string()),
        );
        password_error.set(
            password_value
                .is_empty()
                .then(|| messages::LOGIN_PASSWORD_REQUIRED.to_string()),
        );
        if id_value.is_empty() || password_value.is_empty() {
            return;
        }
        form_error.set(None);
        login.dispatch(LocalLogin {
            identifier: id_value,
            password: password_value,
            persistent: persistent.get_untracked(),
        });
    };

    let pending = login.pending();
    let sso_enabled = info.sso_enabled;

    view! {
        <form on:submit=submit>
            {sso_notice.map(|notice| view! {
                <p class="alert alert-error" role="alert">{notice}</p>
            })}
            <Show when=move || form_error.get().is_some()>
                <p class="alert alert-error" role="alert">
                    {move || form_error.get().unwrap_or_default()}
                </p>
            </Show>

            <div class="field">
                <label class="field-label field-required" for="identifier">
                    "ユーザID または メールアドレス"
                </label>
                <input
                    id="identifier"
                    class="input"
                    class:input-invalid=move || identifier_error.get().is_some()
                    type="text"
                    autocomplete="username"
                    autofocus
                    prop:value=move || identifier.get()
                    disabled=move || pending.get()
                    on:input=move |event| identifier.set(event_target_value(&event))
                    on:blur=move |_| {
                        identifier_error.set(
                            identifier
                                .get_untracked()
                                .trim()
                                .is_empty()
                                .then(|| messages::LOGIN_ID_REQUIRED.to_string()),
                        )
                    }
                />
                <Show when=move || identifier_error.get().is_some()>
                    <span class="field-error">
                        {move || identifier_error.get().unwrap_or_default()}
                    </span>
                </Show>
            </div>

            <div class="field">
                <label class="field-label field-required" for="password">
                    "パスワード"
                </label>
                <div class="input-with-affix">
                    <input
                        id="password"
                        class="input"
                        class:input-invalid=move || password_error.get().is_some()
                        type=move || if reveal.get() { "text" } else { "password" }
                        autocomplete="current-password"
                        prop:value=move || password.get()
                        disabled=move || pending.get()
                        on:input=move |event| password.set(event_target_value(&event))
                    />
                    <button
                        class="btn btn-icon"
                        type="button"
                        title="パスワードの表示を切り替える"
                        aria-label="パスワードの表示を切り替える"
                        on:click=move |_| reveal.update(|shown| *shown = !*shown)
                    >
                        <span aria-hidden="true">"👁"</span>
                    </button>
                </div>
                <Show when=move || password_error.get().is_some()>
                    <span class="field-error">
                        {move || password_error.get().unwrap_or_default()}
                    </span>
                </Show>
            </div>

            <label class="checkbox">
                <input
                    type="checkbox"
                    prop:checked=move || persistent.get()
                    disabled=move || pending.get()
                    on:change=move |event| persistent.set(event_target_checked(&event))
                />
                <span>"ログイン状態を保持する"</span>
            </label>

            <div class="field" style="margin-top: var(--space-lg)">
                <button class="btn btn-primary btn-block" type="submit" disabled=move || pending.get()>
                    {move || if pending.get() { "ログイン中…" } else { "ログイン" }}
                </button>
            </div>

            // SSO が無効なときはボタン自体を描画しない（screen_login.md §7）。
            <Show when=move || sso_enabled>
                <div class="login-separator">"または"</div>
                // ここもルータに渡してはならない。認証基盤へ送り出す経路で
                // あって、画面ではない（`chat/conversation.rs` を参照）。
                <a class="btn btn-secondary btn-block" rel="external" href="/api/sso/start">
                    "SSO でログイン"
                </a>
            </Show>
        </form>
    }
}

/// S-01-2 — replacing a temporary password. Nothing else is reachable until
/// this succeeds.
#[component]
fn PasswordChangeView(info: LoginScreenInfo) -> impl IntoView {
    let change = ServerAction::<ChangeOwnPassword>::new();
    let new_password = RwSignal::new(String::new());
    let confirmation = RwSignal::new(String::new());
    let reveal = RwSignal::new(false);
    let error = RwSignal::new(Option::<String>::None);
    let destination = return_path();

    Effect::new(move |_| {
        let Some(result) = change.value().get() else {
            return;
        };
        match result {
            Ok(()) => navigate_to(&destination),
            Err(failure) => error.set(Some(readable(&failure))),
        }
    });

    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let password = new_password.get_untracked();
        let confirm = confirmation.get_untracked();
        if password != confirm {
            error.set(Some(messages::PASSWORD_MISMATCH.to_string()));
            return;
        }
        error.set(None);
        change.dispatch(ChangeOwnPassword {
            new_password: password,
            confirmation: confirm,
        });
    };

    let pending = change.pending();
    let requirement_length = format!("{}文字以上", info.password_min_length);
    let requirement_classes = format!("{}を含む", info.password_requirements);

    view! {
        <form on:submit=submit>
            <h2 class="section-heading">"パスワードの変更が必要です"</h2>
            <p class="muted">
                "仮パスワードでログインしました。新しいパスワードを設定してください。"
            </p>

            <Show when=move || error.get().is_some()>
                <p class="alert alert-error" role="alert">
                    {move || error.get().unwrap_or_default()}
                </p>
            </Show>

            <div class="field">
                <label class="field-label field-required" for="new-password">
                    "新しいパスワード"
                </label>
                <div class="input-with-affix">
                    <input
                        id="new-password"
                        class="input"
                        type=move || if reveal.get() { "text" } else { "password" }
                        autocomplete="new-password"
                        prop:value=move || new_password.get()
                        disabled=move || pending.get()
                        on:input=move |event| new_password.set(event_target_value(&event))
                    />
                    <button
                        class="btn btn-icon"
                        type="button"
                        title="パスワードの表示を切り替える"
                        aria-label="パスワードの表示を切り替える"
                        on:click=move |_| reveal.update(|shown| *shown = !*shown)
                    >
                        <span aria-hidden="true">"👁"</span>
                    </button>
                </div>
            </div>

            <div class="field">
                <label class="field-label field-required" for="confirm-password">
                    "新しいパスワード（確認）"
                </label>
                <input
                    id="confirm-password"
                    class="input"
                    type=move || if reveal.get() { "text" } else { "password" }
                    autocomplete="new-password"
                    prop:value=move || confirmation.get()
                    disabled=move || pending.get()
                    on:input=move |event| confirmation.set(event_target_value(&event))
                />
            </div>

            <ul class="login-requirements">
                <li>{requirement_length}</li>
                <li>{requirement_classes}</li>
            </ul>

            <button class="btn btn-primary btn-block" type="submit" disabled=move || pending.get()>
                {move || if pending.get() { "変更中…" } else { "変更して続行" }}
            </button>
        </form>
    }
}

/// Where to go once the visitor is signed in.
///
/// The gate in front of the application puts the address that was originally
/// asked for in `next` (`design/screen_login.md` E-01-10). It has already been
/// restricted to a plain internal path, and the check is repeated here so a
/// hand-typed value cannot send anyone off-site.
fn return_path() -> String {
    let query = use_query_map();
    query
        .with_untracked(|params| params.get("next").map(|value| value.to_string()))
        .filter(|next| next.starts_with('/') && !next.starts_with("//"))
        .unwrap_or_else(|| "/".to_string())
}

/// What the SSO callback reported, as the sentence the screen shows.
fn sso_notice() -> Option<&'static str> {
    let query = use_query_map();
    let word = query.with_untracked(|params| params.get("sso").map(|value| value.to_string()))?;
    match word.as_str() {
        "unregistered" => Some(messages::LOGIN_SSO_UNREGISTERED),
        "unavailable" => Some("SSO は現在利用できません。システム設定を確認してください"),
        _ => Some(messages::LOGIN_SSO_FAILED),
    }
}

/// Move the browser to `path`. A full navigation, so the shell's session gate
/// re-runs against the newly set cookie.
fn navigate_to(path: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_href(path);
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = path;
}

/// The message a server function carried, without the transport wrapping.
fn readable(error: &ServerFnError) -> String {
    match error {
        ServerFnError::ServerError(message) => message.clone(),
        other => other.to_string(),
    }
}

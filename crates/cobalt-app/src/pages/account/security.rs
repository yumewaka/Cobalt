//! ログインとセキュリティ（S-13-2）.
//!
//! The password form asks for the current password as well as the new one:
//! the screen may have been left unlocked, and the person at the keyboard
//! has not proven anything yet. Below it, the devices signed in as this
//! person, each of which can be signed out from here except the one in use.

use leptos::prelude::*;

use crate::components::{ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::account::{
    change_password_with_current, get_security_info, revoke_my_session,
};
use crate::server_fns::views::{SecurityInfoView, SessionRow};
use cobalt_core::messages;

/// S-13-2.
#[component]
pub fn SecurityView() -> impl IntoView {
    let revision = RwSignal::new(0_u32);
    let info = Resource::new(
        move || revision.get(),
        |_| async move { get_security_info().await },
    );

    view! {
        <section class="settings-section">
            <header class="main-header">
                <h2>"ログインとセキュリティ"</h2>
            </header>
            <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
                {move || info.get().map(|__loaded| {
                    match __loaded {
                        Ok(loaded) => view! { <Body info=loaded revision=revision /> }.into_any(),
                        Err(error) => {
                            view! { <ErrorState message=readable(&error) /> }.into_any()
                        }
                    }
                })}
            </Suspense>
        </section>
    }
}

/// Everything below the heading, once the facts are in.
#[component]
fn Body(info: SecurityInfoView, revision: RwSignal<u32>) -> impl IntoView {
    let sessions = info.sessions.clone();
    view! {
        <h3 class="section-heading">"パスワード変更"</h3>
        // SSO 利用者で、ローカルのパスワードが無ければ変更欄を出さない（§3）。
        {if info.has_local_credential {
            view! { <PasswordForm info=info.clone() revision=revision /> }.into_any()
        } else {
            view! {
                <p class="muted">
                    "SSO でログインしています。パスワードは SSO 側で管理されています。"
                </p>
            }
                .into_any()
        }}

        // C-13-07。SSO が無効なら項目ごと出さない（§3）。
        <Show when=move || info.sso_enabled>
            <h3 class="section-heading">"SSO 連携"</h3>
            <p>
                {if info.signed_in_with_sso {
                    "連携済み（SSO でログイン中）"
                } else {
                    "未連携"
                }}
            </p>
        </Show>

        <h3 class="section-heading">"ログイン中の端末"</h3>
        <SessionList sessions=sessions revision=revision />
    }
}

/// C-13-06 (E-13-04〜E-13-06).
#[component]
fn PasswordForm(info: SecurityInfoView, revision: RwSignal<u32>) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let current = RwSignal::new(String::new());
    let new_password = RwSignal::new(String::new());
    let confirmation = RwSignal::new(String::new());
    let reveal = RwSignal::new(false);
    let error = RwSignal::new(Option::<String>::None);
    let saving = RwSignal::new(false);
    let sso_note = info.signed_in_with_sso;
    let requirement_length = format!("{}文字以上", info.password_min_length);
    let requirement_classes = format!("{}を含む", info.password_requirements);

    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if current.get_untracked().is_empty() {
            error.set(Some("現在のパスワードを入力してください".to_string()));
            return;
        }
        if new_password.get_untracked() != confirmation.get_untracked() {
            error.set(Some(messages::PASSWORD_MISMATCH.to_string()));
            return;
        }
        error.set(None);
        saving.set(true);
        leptos::task::spawn_local(async move {
            let result = change_password_with_current(
                current.get_untracked(),
                new_password.get_untracked(),
                confirmation.get_untracked(),
            )
            .await;
            saving.set(false);
            match result {
                Ok(()) => {
                    toasts.success("パスワードを変更しました");
                    current.set(String::new());
                    new_password.set(String::new());
                    confirmation.set(String::new());
                    // 他の端末は切れたので、一覧を引き直す。
                    revision.update(|value| *value += 1);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
        });
    };

    view! {
        <form on:submit=submit class="password-form">
            <Show when=move || sso_note>
                <p class="muted">"SSO でログインしています。"</p>
            </Show>
            <Show when=move || error.get().is_some()>
                <p class="alert alert-error" role="alert">
                    {move || error.get().unwrap_or_default()}
                </p>
            </Show>
            // ブラウザが「ログイン欄」と見なして保存済みの値を流し込まないよう、
            // 新しい欄には `new-password`、現在の欄には `current-password` を付ける。
            <div class="field">
                <label class="field-label field-required" for="current-password">
                    "現在のパスワード"
                </label>
                <input
                    id="current-password"
                    class="input"
                    type=move || if reveal.get() { "text" } else { "password" }
                    autocomplete="current-password"
                    prop:value=move || current.get()
                    disabled=move || saving.get()
                    on:input=move |event| current.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label field-required" for="account-new-password">
                    "新しいパスワード"
                </label>
                <div class="input-with-affix">
                    <input
                        id="account-new-password"
                        class="input"
                        type=move || if reveal.get() { "text" } else { "password" }
                        autocomplete="new-password"
                        prop:value=move || new_password.get()
                        disabled=move || saving.get()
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
                <label class="field-label field-required" for="account-confirm-password">
                    "新しいパスワード（確認）"
                </label>
                <input
                    id="account-confirm-password"
                    class="input"
                    type=move || if reveal.get() { "text" } else { "password" }
                    autocomplete="new-password"
                    prop:value=move || confirmation.get()
                    disabled=move || saving.get()
                    on:input=move |event| confirmation.set(event_target_value(&event))
                />
            </div>
            <ul class="login-requirements">
                <li>{requirement_length}</li>
                <li>{requirement_classes}</li>
            </ul>
            <p class="caption muted">"変更すると、この端末以外のログインは無効になります。"</p>
            <div class="modal-actions">
                <button class="btn btn-primary" type="submit" disabled=move || saving.get()>
                    {move || if saving.get() { "変更中…" } else { "パスワードを変更" }}
                </button>
            </div>
        </form>
    }
}

/// C-13-08 (E-13-07).
#[component]
fn SessionList(sessions: Vec<SessionRow>, revision: RwSignal<u32>) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let revoke = move |id: String| {
        leptos::task::spawn_local(async move {
            match revoke_my_session(id).await {
                Ok(()) => {
                    toasts.success("端末のログインを無効化しました");
                    revision.update(|value| *value += 1);
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <ul class="plain-list">
            {sessions
                .into_iter()
                .map(|row| {
                    let id = row.id.clone();
                    let is_current = row.is_current;
                    view! {
                        <li class="list-row">
                            <span aria-hidden="true">"💻"</span>
                            <span style="flex: 1">
                                {row.label.clone()}
                                <Show when=move || is_current>
                                    <span class="caption">" （この端末）"</span>
                                </Show>
                                <Show when=move || row.persistent>
                                    <span class="caption">" ・ログイン状態を保持"</span>
                                </Show>
                            </span>
                            <span class="caption mono">{row.remote_addr.clone()}</span>
                            <span class="caption" title=format!("ログイン {}", row.issued_label)>
                                "最終利用 " {row.last_seen_label.clone()}
                            </span>
                            <Show when=move || !is_current>
                                <button
                                    class="btn btn-text"
                                    on:click={
                                        let id = id.clone();
                                        move |_| revoke(id.clone())
                                    }
                                >
                                    "無効化"
                                </button>
                            </Show>
                        </li>
                    }
                })
                .collect_view()}
        </ul>
    }
}

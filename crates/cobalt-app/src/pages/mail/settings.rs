//! メールアカウント（S-13-3）.
//!
//! The one rule that shapes this form: a stored password is never read back
//! (`design/05_non_functional.md` §6.1). The field shows whether one is on
//! record and is otherwise empty; leaving it empty on save keeps what is
//! there, and typing into it replaces it.

use leptos::prelude::*;

use crate::components::{ConfirmDialog, ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::mail::{
    delete_mail_account, get_mail_account_form, get_mail_accounts, save_mail_account,
    test_mail_connection,
};
use crate::server_fns::views::{MailAccountForm, MailAccountRow};

/// S-13-3, shown inside 個人設定.
#[component]
pub fn MailAccountsPage() -> impl IntoView {
    let revision = RwSignal::new(0_u32);
    // `Some("")` opens the form for a new account; `Some(id)` for an existing.
    let editing = RwSignal::new(Option::<String>::None);

    let accounts = Resource::new(
        move || revision.get(),
        |_| async move { get_mail_accounts().await },
    );

    view! {
        <section class="settings-section">
            <header class="main-header">
                <h2>"メールアカウント"</h2>
                <button
                    class="btn btn-secondary"
                    on:click=move |_| editing.set(Some(String::new()))
                >
                    "＋ 追加"
                </button>
            </header>

            <Suspense fallback=|| view! { <ListSkeleton rows=3 /> }>
                {move || accounts.get().map(|__loaded| {
                    match __loaded {
                        Ok(rows) if rows.is_empty() => {
                            view! {
                                <p class="muted">"メールアカウントが設定されていません"</p>
                            }
                                .into_any()
                        }
                        Ok(rows) => view! { <AccountList rows=rows editing=editing /> }.into_any(),
                        Err(error) => {
                            view! { <ErrorState message=readable(&error) /> }.into_any()
                        }
                    }
                })}
            </Suspense>

            {move || {
                editing
                    .get()
                    .map(|id| {
                        view! {
                            <AccountEditor
                                account_id=id
                                revision=revision
                                on_close=Callback::new(move |()| editing.set(None))
                            />
                        }
                    })
            }}
        </section>
    }
}

/// The configured accounts with their connection badges (C-13-09).
#[component]
fn AccountList(rows: Vec<MailAccountRow>, editing: RwSignal<Option<String>>) -> impl IntoView {
    view! {
        <ul class="plain-list">
            {rows
                .into_iter()
                .map(|row| {
                    let id = row.id.clone();
                    let failing = row.last_error.clone();
                    view! {
                        <li class="member-row">
                            <span aria-hidden="true">"✉"</span>
                            " "
                            {row.address.clone()}
                            {match failing {
                                Some(reason) => {
                                    view! { <span class="badge badge-error">{reason}</span> }
                                        .into_any()
                                }
                                None => {
                                    view! {
                                        <span class="caption">
                                            "✅接続OK"
                                            {row
                                                .last_sync_label
                                                .clone()
                                                .map(|at| format!("（{at}）"))}
                                        </span>
                                    }
                                        .into_any()
                                }
                            }}
                            <button
                                class="btn btn-text"
                                on:click=move |_| editing.set(Some(id.clone()))
                            >
                                "編集"
                            </button>
                        </li>
                    }
                })
                .collect_view()}
        </ul>
    }
}

/// The editor for one account (C-13-10).
#[component]
fn AccountEditor(
    /// Empty for a new account.
    #[prop(into)]
    account_id: String,
    revision: RwSignal<u32>,
    on_close: Callback<()>,
) -> impl IntoView {
    let id = StoredValue::new(account_id);
    let existing = Resource::new(
        move || id.get_value(),
        |id| async move {
            if id.is_empty() {
                return Ok(None);
            }
            get_mail_account_form(id).await.map(Some)
        },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
            {move || existing.get().map(|__loaded| {
                match __loaded {
                    Ok(held) => {
                        view! {
                            <EditorForm
                                held=held
                                revision=revision
                                on_close=on_close
                            />
                        }
                            .into_any()
                    }
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// The fields themselves.
#[component]
fn EditorForm(
    held: Option<MailAccountForm>,
    revision: RwSignal<u32>,
    on_close: Callback<()>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let saved_id = StoredValue::new(
        held.as_ref()
            .map(|form| form.id.clone())
            .unwrap_or_default(),
    );
    let has_incoming_password = held.as_ref().is_some_and(|form| form.has_incoming_password);
    let has_outgoing_password = held.as_ref().is_some_and(|form| form.has_outgoing_password);

    let display_name = RwSignal::new(
        held.as_ref()
            .map_or(String::new(), |f| f.display_name.clone()),
    );
    let address = RwSignal::new(held.as_ref().map_or(String::new(), |f| f.address.clone()));
    let in_protocol = RwSignal::new(
        held.as_ref()
            .map_or_else(|| "imap".to_string(), |f| f.incoming_protocol.clone()),
    );
    let in_host = RwSignal::new(
        held.as_ref()
            .map_or(String::new(), |f| f.incoming_host.clone()),
    );
    let in_port = RwSignal::new(
        held.as_ref()
            .map_or(993_u16, |f| f.incoming_port)
            .to_string(),
    );
    let in_encryption = RwSignal::new(
        held.as_ref()
            .map_or_else(|| "ssl_tls".to_string(), |f| f.incoming_encryption.clone()),
    );
    let in_username = RwSignal::new(
        held.as_ref()
            .map_or(String::new(), |f| f.incoming_username.clone()),
    );
    let in_password = RwSignal::new(String::new());
    let out_host = RwSignal::new(
        held.as_ref()
            .map_or(String::new(), |f| f.outgoing_host.clone()),
    );
    let out_port = RwSignal::new(
        held.as_ref()
            .map_or(587_u16, |f| f.outgoing_port)
            .to_string(),
    );
    let out_encryption = RwSignal::new(
        held.as_ref()
            .map_or_else(|| "starttls".to_string(), |f| f.outgoing_encryption.clone()),
    );
    let out_username = RwSignal::new(
        held.as_ref()
            .map_or(String::new(), |f| f.outgoing_username.clone()),
    );
    let out_password = RwSignal::new(String::new());
    let same_auth = RwSignal::new(held.as_ref().is_none_or(|f| f.use_incoming_auth_for_smtp));
    let interval = RwSignal::new(
        held.as_ref()
            .map_or(5_u32, |f| f.sync_interval_minutes)
            .to_string(),
    );

    let error = RwSignal::new(Option::<String>::None);
    let notice = RwSignal::new(Option::<String>::None);
    let saving = RwSignal::new(false);
    let confirming_delete = RwSignal::new(false);

    let persist = move || {
        saving.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            let outcome = save_mail_account(
                saved_id.get_value(),
                display_name.get_untracked(),
                address.get_untracked(),
                in_protocol.get_untracked(),
                in_host.get_untracked(),
                in_port.get_untracked().parse().unwrap_or(993),
                in_encryption.get_untracked(),
                in_username.get_untracked(),
                in_password.get_untracked(),
                out_host.get_untracked(),
                out_port.get_untracked().parse().unwrap_or(587),
                out_encryption.get_untracked(),
                out_username.get_untracked(),
                out_password.get_untracked(),
                same_auth.get_untracked(),
                interval.get_untracked().parse().unwrap_or(5),
            )
            .await;
            match outcome {
                Ok(id) => {
                    saved_id.set_value(id);
                    // Typed passwords are dropped as soon as they are stored.
                    in_password.set(String::new());
                    out_password.set(String::new());
                    revision.update(|value| *value += 1);
                    toasts.success(cobalt_core::messages::SAVED);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    // C-13-11: **保存前に確かめられる。** 未保存の新規でも試せる——
    // 保存してからでないと試せないのでは、設定を詰めるのに毎回書き込む
    // ことになる。
    let test = move |_| {
        notice.set(Some("接続を確認しています…".to_string()));
        leptos::task::spawn_local(async move {
            // **入力中の値で試す**（C-13-11 保存前に接続を確認する）。
            // 保存済みの値で試していたため、直したばかりのパスワードが
            // 古いもので判定され、正しい設定なのに認証失敗と出ていた。
            let outcome = test_mail_connection(
                saved_id.get_value(),
                in_protocol.get_untracked(),
                in_host.get_untracked(),
                in_port.get_untracked().parse().unwrap_or(993),
                in_encryption.get_untracked(),
                in_username.get_untracked(),
                in_password.get_untracked(),
                out_host.get_untracked(),
                out_port.get_untracked().parse().unwrap_or(587),
                out_encryption.get_untracked(),
                out_username.get_untracked(),
                out_password.get_untracked(),
                same_auth.get_untracked(),
            )
            .await;
            match outcome {
                Ok(message) => notice.set(Some(message)),
                Err(failure) => notice.set(Some(readable(&failure))),
            }
        });
    };

    let delete = move |()| {
        let id = saved_id.get_value();
        leptos::task::spawn_local(async move {
            match delete_mail_account(id).await {
                Ok(()) => {
                    confirming_delete.set(false);
                    revision.update(|value| *value += 1);
                    toasts.success(cobalt_core::messages::DELETED);
                    on_close.run(());
                }
                Err(failure) => {
                    confirming_delete.set(false);
                    toasts.error(readable(&failure));
                }
            }
        });
    };

    view! {
        <div class="account-editor">
            <h3>"アカウントを編集"</h3>

            <div class="field">
                <label class="field-label field-required" for="mail-display">"表示名"</label>
                <input
                    id="mail-display"
                    class="input"
                    prop:value=move || display_name.get()
                    on:input=move |event| display_name.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label field-required" for="mail-address">"メールアドレス"</label>
                <input
                    id="mail-address"
                    class="input"
                    prop:value=move || address.get()
                    on:input=move |event| address.set(event_target_value(&event))
                />
            </div>

            <h4>"受信"</h4>
            <div class="field-row">
                <select
                    class="input"
                    aria-label="受信の方式"
                    on:change=move |event| in_protocol.set(event_target_value(&event))
                >
                    <option value="imap" selected=move || in_protocol.get() == "imap">"IMAP"</option>
                    <option value="pop3" selected=move || in_protocol.get() == "pop3">"POP3"</option>
                </select>
                <input
                    class="input"
                    aria-label="受信サーバ"
                    placeholder="imap.example.jp"
                    prop:value=move || in_host.get()
                    on:input=move |event| in_host.set(event_target_value(&event))
                />
                <input
                    class="input input-narrow"
                    aria-label="受信ポート"
                    prop:value=move || in_port.get()
                    on:input=move |event| in_port.set(event_target_value(&event))
                />
                <select
                    class="input"
                    aria-label="受信の暗号化"
                    on:change=move |event| in_encryption.set(event_target_value(&event))
                >
                    <option value="ssl_tls" selected=move || in_encryption.get() == "ssl_tls">
                        "SSL/TLS"
                    </option>
                    <option value="starttls" selected=move || in_encryption.get() == "starttls">
                        "STARTTLS"
                    </option>
                    <option value="none" selected=move || in_encryption.get() == "none">
                        "なし"
                    </option>
                </select>
            </div>
            <div class="field-row">
                <input
                    class="input"
                    aria-label="受信のユーザ名"
                    autocomplete="off"
                    prop:value=move || in_username.get()
                    on:input=move |event| in_username.set(event_target_value(&event))
                />
                // **`new-password` を指定する。** 指定が無いと、ブラウザは
                // ここを「ログイン欄」と見なして保存済みのパスワード
                //（cobalt 自身のもの）を勝手に入れる。空欄は「変えない」の
                // 意味なので、入れられた値がそのまま保存され、メールの
                // パスワードが別物に置き換わる（実機確認 2026-09-03）。
                // 他の秘密の欄は元からこの指定を持っており、ここだけ
                // 抜けていた。
                <input
                    class="input"
                    type="password"
                    aria-label="受信のパスワード"
                    autocomplete="new-password"
                    placeholder=move || {
                        if has_incoming_password { "保存済み（変更する場合のみ入力）" } else { "パスワード" }
                    }
                    prop:value=move || in_password.get()
                    on:input=move |event| in_password.set(event_target_value(&event))
                />
            </div>

            <h4>"送信"</h4>
            <div class="field-row">
                <input
                    class="input"
                    aria-label="送信サーバ"
                    placeholder="smtp.example.jp"
                    prop:value=move || out_host.get()
                    on:input=move |event| out_host.set(event_target_value(&event))
                />
                <input
                    class="input input-narrow"
                    aria-label="送信ポート"
                    prop:value=move || out_port.get()
                    on:input=move |event| out_port.set(event_target_value(&event))
                />
                <select
                    class="input"
                    aria-label="送信の暗号化"
                    on:change=move |event| out_encryption.set(event_target_value(&event))
                >
                    <option value="starttls" selected=move || out_encryption.get() == "starttls">
                        "STARTTLS"
                    </option>
                    <option value="ssl_tls" selected=move || out_encryption.get() == "ssl_tls">
                        "SSL/TLS"
                    </option>
                    <option value="none" selected=move || out_encryption.get() == "none">
                        "なし"
                    </option>
                </select>
            </div>
            <label class="field-check">
                <input
                    type="checkbox"
                    prop:checked=move || same_auth.get()
                    on:change=move |event| same_auth.set(event_target_checked(&event))
                />
                " 受信と同じ認証情報を使う"
            </label>
            <Show when=move || !same_auth.get()>
                <div class="field-row">
                    <input
                        class="input"
                        aria-label="送信のユーザ名"
                        autocomplete="off"
                        prop:value=move || out_username.get()
                        on:input=move |event| out_username.set(event_target_value(&event))
                    />
                    // 同上——指定が無いとブラウザが勝手に入れる。
                    <input
                        class="input"
                        type="password"
                        aria-label="送信のパスワード"
                        autocomplete="new-password"
                        placeholder=move || {
                            if has_outgoing_password { "保存済み（変更する場合のみ入力）" } else { "パスワード" }
                        }
                        prop:value=move || out_password.get()
                        on:input=move |event| out_password.set(event_target_value(&event))
                    />
                </div>
            </Show>

            <div class="field">
                <label class="field-label" for="mail-interval">"受信の間隔（分）"</label>
                <input
                    id="mail-interval"
                    class="input input-narrow"
                    prop:value=move || interval.get()
                    on:input=move |event| interval.set(event_target_value(&event))
                />
            </div>

            <Show when=move || notice.get().is_some()>
                <p class="alert" role="status">{move || notice.get().unwrap_or_default()}</p>
            </Show>
            <Show when=move || error.get().is_some()>
                <p class="alert alert-error" role="alert">
                    {move || error.get().unwrap_or_default()}
                </p>
            </Show>

            <div class="dialog-actions">
                <button class="btn btn-secondary" on:click=test>"接続テスト"</button>
                <Show when=move || !saved_id.get_value().is_empty()>
                    <button class="btn btn-danger" on:click=move |_| confirming_delete.set(true)>
                        "削除"
                    </button>
                </Show>
                <button class="btn btn-secondary" on:click=move |_| on_close.run(())>
                    "キャンセル"
                </button>
                <button
                    class="btn btn-primary"
                    prop:disabled=move || saving.get()
                    on:click=move |_| persist()
                >
                    "保存"
                </button>
            </div>
        </div>

        <Show when=move || confirming_delete.get()>
            <ConfirmDialog
                title="メールアカウントの削除"
                target=address.get_untracked()
                confirm_label="削除する"
                on_confirm=Callback::new(delete)
                on_cancel=Callback::new(move |()| confirming_delete.set(false))
            >
                <p>"cobalt が持っている一覧を消します。メールサーバ上のメールはそのままです。"</p>
            </ConfirmDialog>
        </Show>
    }
}

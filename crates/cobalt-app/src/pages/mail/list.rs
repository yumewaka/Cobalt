//! メール一覧＋本文（S-08-1）.
//!
//! Pane 2 holds the account switcher, the mailboxes and the list; pane 3 shows
//! the body, or the compose form in its place.

use leptos::prelude::*;

use crate::components::{ConfirmDialog, EmptyState, ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::pages::mail::compose::ComposePane;
use crate::pages::mail::{use_mail_state, Composing};
use crate::server_fns::mail::{
    delete_mail, get_mail_accounts, get_mail_list, get_mailboxes, read_mail, sync_mail_account,
};
use crate::server_fns::views::{MailAccountRow, MailBodyView, MailboxRow};

/// S-08.
#[component]
pub fn MailPage() -> impl IntoView {
    let mail = use_mail_state();
    let accounts = Resource::new(
        move || mail.revision.get(),
        |_| async move { get_mail_accounts().await },
    );

    // Open the first account, so the screen is never blank for someone who has
    // one configured.
    Effect::new(move |_| {
        if mail.account.get_untracked().is_some() {
            return;
        }
        if let Some(Ok(found)) = accounts.get() {
            if let Some(first) = found.first() {
                mail.account.set(Some(first.id.clone()));
            }
        }
    });

    view! {
        <Suspense fallback=|| {
            view! {
                <aside class="pane-list"><ListSkeleton rows=5 /></aside>
                <main class="pane-main"><ListSkeleton rows=6 /></main>
            }
        }>
            {move || accounts.get().map(|__loaded| {
                let rows = match __loaded {
                    Ok(rows) => rows,
                    Err(error) => {
                        let message = readable(&error);
                        return view! {
                            <aside class="pane-list"></aside>
                            <main class="pane-main"><ErrorState message=message /></main>
                        }
                            .into_any();
                    }
                };
                if rows.is_empty() {
                    // §3, 未設定。設定は個人設定（S-13-3）にある。
                    return view! {
                        <aside class="pane-list"></aside>
                        <main class="pane-main">
                            <div class="state-block">
                                <p>"メールアカウントが設定されていません"</p>
                                <a class="btn btn-primary" href="/account?view=mail">"個人設定を開く"</a>
                            </div>
                        </main>
                    }
                        .into_any();
                }

                let first = rows.first().map(|row| row.id.clone());
                view! {
                    <aside class="pane-list">
                        <MailSidebar accounts=rows default_account=first.clone() />
                    </aside>
                    <main class="pane-main">
                        {move || {
                            let chosen = mail.account.get().or_else(|| first.clone());
                            match (mail.composing.get(), chosen) {
                                (Some(composing), Some(account)) => {
                                    view! { <ComposePane account_id=account opened_for=composing /> }
                                        .into_any()
                                }
                                (_, Some(_)) => view! { <BodyPane /> }.into_any(),
                                (_, None) => ().into_any(),
                            }
                        }}
                    </main>
                }
                    .into_any()
            })}
        </Suspense>
    }
}

/// The account switcher, the mailboxes and the mail list (C-08-01 to C-08-04).
#[component]
fn MailSidebar(
    accounts: Vec<MailAccountRow>,
    /// Which account to show before one is chosen. The choice itself is made
    /// by an effect, which does not run while the server draws the page — so
    /// the fallback is what fills the first paint.
    default_account: Option<String>,
) -> impl IntoView {
    let mail = use_mail_state();
    let toasts = expect_context::<Toasts>();
    let filter = RwSignal::new(String::new());
    let receiving = RwSignal::new(false);
    let held = StoredValue::new(accounts);
    let fallback_account = StoredValue::new(default_account);
    // What every read below goes by: the chosen account, or the first one.
    let current_account =
        Signal::derive(move || mail.account.get().or_else(|| fallback_account.get_value()));

    let mailboxes = Resource::new(
        move || (current_account.get(), mail.revision.get()),
        |(account, _)| async move {
            match account {
                Some(account) => get_mailboxes(account).await,
                None => Ok(Vec::new()),
            }
        },
    );

    // Choose the inbox once the mailboxes are known.
    Effect::new(move |_| {
        if mail.folder.get_untracked().is_some() {
            return;
        }
        if let Some(Ok(found)) = mailboxes.get() {
            if let Some(inbox) = found.iter().find(|row| row.role == "inbox") {
                mail.folder.set(Some(inbox.id.clone()));
            }
        }
    });

    let receive = move |_| {
        let Some(account) = current_account.get_untracked() else {
            return;
        };
        receiving.set(true);
        leptos::task::spawn_local(async move {
            match sync_mail_account(account).await {
                Ok(0) => toasts.success("新着はありません"),
                Ok(count) => toasts.success(format!("新着 {count}件を受信しました")),
                Err(failure) => toasts.error(readable(&failure)),
            }
            receiving.set(false);
            mail.refresh();
        });
    };

    view! {
        <div class="pane-header">
            <select
                class="input"
                aria-label="メールアカウント"
                on:change=move |event| {
                    mail.account.set(Some(event_target_value(&event)));
                    mail.folder.set(None);
                    mail.reading.set(None);
                }
            >
                {held
                    .get_value()
                    .into_iter()
                    .map(|row| {
                        let label = if row.unread > 0 {
                            format!("{} ({})", row.address, row.unread)
                        } else {
                            row.address.clone()
                        };
                        view! {
                            <option value=row.id.clone() selected=move || {
                                current_account.get().as_deref() == Some(row.id.as_str())
                            }>
                                {label}
                            </option>
                        }
                    })
                    .collect_view()}
            </select>
            // 接続に失敗しているアカウントは、その場で理由を示す（§3）。
            {move || {
                let current = current_account.get();
                held.get_value()
                    .into_iter()
                    .find(|row| Some(&row.id) == current.as_ref())
                    .and_then(|row| row.last_error)
                    .map(|reason| {
                        view! {
                            <p class="alert alert-error" role="alert">
                                {reason}
                                <a class="btn btn-text" href="/account?view=mail">"設定を確認"</a>
                            </p>
                        }
                    })
            }}
        </div>

        // **一覧より上に置く。** 下端に置くと、メールが増えるほど遠ざかり、
        // いちばんよく押すものが探しにくくなる（実機確認 2026-09-03）。
        // `design/screen_mail.md` の枠線図も合わせて直した。
        <div class="pane-actions">
            <button
                class="btn btn-primary"
                on:click=move |_| {
                    mail.reading.set(None);
                    mail.composing.set(Some(Composing::Blank));
                }
            >
                "✉ 新規作成"
            </button>
            <button
                class="btn btn-secondary"
                prop:disabled=move || receiving.get()
                on:click=receive
            >
                {move || if receiving.get() { "受信しています…" } else { "⬇ 受信" }}
            </button>
        </div>

        <Suspense fallback=|| view! { <ListSkeleton rows=4 /> }>
            {move || mailboxes.get().map(|__loaded| {
                let boxes = __loaded.unwrap_or_default();
                // Which mailbox to show before anyone has clicked. Applied while
                // rendering rather than from an effect, so the server-drawn page
                // already lists the inbox instead of an empty box that then fills.
                let default_folder = boxes
                    .iter()
                    .find(|row| row.role == "inbox")
                    .or_else(|| boxes.first())
                    .map(|row| row.id.clone());
                view! {
                    <MailboxList boxes=boxes />

                    <div class="pane-header">
                        <input
                            class="input"
                            type="search"
                            placeholder="🔍 絞り込み"
                            aria-label="メールの絞り込み"
                            prop:value=move || filter.get()
                            on:input=move |event| filter.set(event_target_value(&event))
                        />
                    </div>

                    <MailList filter=filter default_folder=default_folder />
                }
            })}
        </Suspense>

    }
}

/// The mailboxes of the chosen account (C-08-02).
#[component]
fn MailboxList(boxes: Vec<MailboxRow>) -> impl IntoView {
    let mail = use_mail_state();
    view! {
        <ul class="plain-list">
            {boxes
                .into_iter()
                .map(|row| {
                    let id = row.id.clone();
                    let selected = move || mail.folder.get().as_deref() == Some(id.as_str());
                    let target = row.id.clone();
                    view! {
                        <li class="mailbox-row" class:selected=selected>
                            <button
                                class="btn btn-text"
                                on:click=move |_| {
                                    mail.folder.set(Some(target.clone()));
                                    mail.reading.set(None);
                                    mail.composing.set(None);
                                }
                            >
                                <span aria-hidden="true">{row.icon.clone()}</span>
                                " "
                                {row.name.clone()}
                            </button>
                            <Show when=move || { row.unread > 0 }>
                                <span class="badge">{row.unread}</span>
                            </Show>
                        </li>
                    }
                })
                .collect_view()}
        </ul>
    }
}

/// The mails of the chosen mailbox (C-08-03).
#[component]
fn MailList(
    filter: RwSignal<String>,
    /// Which mailbox to show before one is chosen.
    default_folder: Option<String>,
) -> impl IntoView {
    let mail = use_mail_state();
    let fallback = StoredValue::new(default_folder);
    let rows = Resource::new(
        move || {
            (
                mail.folder.get().or_else(|| fallback.get_value()),
                filter.get(),
                mail.revision.get(),
            )
        },
        |(folder, filter, _)| async move {
            match folder {
                Some(folder) => get_mail_list(folder, filter).await,
                None => Ok(Vec::new()),
            }
        },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
            {move || rows.get().map(|__loaded| {
                match __loaded {
                    Ok(found) if found.is_empty() => {
                        view! { <EmptyState message="このメールボックスにメールはありません" /> }
                            .into_any()
                    }
                    Ok(found) => {
                        view! {
                            <ul class="plain-list mail-list">
                                {found
                                    .into_iter()
                                    .map(|row| {
                                        let id = row.id.clone();
                                        let selected = move || {
                                            mail.reading.get().as_deref() == Some(id.as_str())
                                        };
                                        let target = row.id.clone();
                                        view! {
                                            // 未読は太字＋左端の印（C-08-03）。
                                            <li
                                                class="mail-row"
                                                class:unread=!row.seen
                                                class:selected=selected
                                            >
                                                <button
                                                    class="btn btn-text"
                                                    on:click=move |_| {
                                                        mail.composing.set(None);
                                                        mail.reading.set(Some(target.clone()));
                                                    }
                                                >
                                                    <span class="mail-from">
                                                        {row.from_label.clone()}
                                                    </span>
                                                    <span class="caption">
                                                        {row.sent_label.clone()}
                                                    </span>
                                                    <br />
                                                    {row.subject.clone()}
                                                    <Show when=move || row.has_attachment>
                                                        <span aria-label="添付あり">" 📎"</span>
                                                    </Show>
                                                </button>
                                            </li>
                                        }
                                    })
                                    .collect_view()}
                            </ul>
                        }
                            .into_any()
                    }
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// The body of the chosen mail (C-08-05).
#[component]
fn BodyPane() -> impl IntoView {
    let mail = use_mail_state();
    let body = Resource::new(
        move || (mail.reading.get(), mail.revision.get()),
        |(header, _)| async move {
            match header {
                Some(header) => read_mail(header).await.map(Some),
                None => Ok(None),
            }
        },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
            {move || body.get().map(|__loaded| {
                match __loaded {
                    Ok(None) => {
                        view! { <EmptyState message="左の一覧からメールを選択してください" /> }
                            .into_any()
                    }
                    Ok(Some(view)) => view! { <MailBody body=view /> }.into_any(),
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// One opened mail, its attachments and the actions on it.
#[component]
fn MailBody(body: MailBodyView) -> impl IntoView {
    let mail = use_mail_state();
    let toasts = expect_context::<Toasts>();
    let confirming = RwSignal::new(false);
    // E-08-17: 既定では読み込まず、求められたときだけ元のまま出す。
    let showing_images = RwSignal::new(false);
    let id = StoredValue::new(body.id.clone());
    // `Show` の条件は再評価されるので、判定に使う値は先に取り出しておく。
    let has_remote_images = body.has_remote_images;
    let has_cc = !body.cc_addresses.is_empty();
    let has_attachments = !body.attachments.is_empty();

    let open_compose = move |mode: &'static str| {
        mail.composing.set(Some(Composing::From {
            header_id: id.get_value(),
            mode: mode.to_string(),
        }));
    };

    let delete = move |()| {
        let header = id.get_value();
        leptos::task::spawn_local(async move {
            match delete_mail(header).await {
                Ok(()) => {
                    confirming.set(false);
                    mail.reading.set(None);
                    mail.refresh();
                    toasts.success(cobalt_core::messages::DELETED);
                }
                Err(failure) => {
                    confirming.set(false);
                    toasts.error(readable(&failure));
                }
            }
        });
    };

    view! {
        <article class="mail-body">
            <h2>{body.subject.clone()}</h2>
            <dl class="mail-header">
                <dt>"差出人"</dt>
                <dd>{format!("{} <{}>", body.from_label, body.from_address)}</dd>
                <dt>"宛先"</dt>
                <dd>{body.to_addresses.join(", ")}</dd>
                <Show when=move || has_cc>
                    <dt>"Cc"</dt>
                    <dd>{body.cc_addresses.join(", ")}</dd>
                </Show>
                <dt>"日時"</dt>
                <dd>{body.sent_label.clone()}</dd>
            </dl>

            <Show when=move || { has_remote_images && !showing_images.get() }>
                <p class="alert" role="status">
                    "外部の画像は読み込んでいません"
                    <button class="btn btn-text" on:click=move |_| showing_images.set(true)>
                        "画像を表示する"
                    </button>
                </p>
            </Show>
            // 表示に切り替えても、無害化した本文をそのまま出す。取り込む対象を
            // 選べるようにするのは F-13 以降の課題。
            <div class="message-body" inner_html=body.body_html.clone()></div>

            <Show when=move || has_attachments>
                <ul class="attachment-list">
                    {body
                        .attachments
                        .clone()
                        .into_iter()
                        .map(|attachment| {
                            let download = format!(
                                "/mail/attachment/{}/{}",
                                body.id,
                                attachment.index,
                            );
                            view! {
                                <li>
                                    "📎 " {attachment.name.clone()}
                                    <span class="caption">{attachment.size_label.clone()}</span>
                                    // `download` の理由は
                                    // `chat/conversation.rs` の同じ箇所を参照。
                                    <a
                                        class="btn btn-text"
                                        href=download
                                        download=attachment.name.clone()
                                        title="ダウンロード"
                                    >
                                        "⬇"
                                    </a>
                                </li>
                            }
                        })
                        .collect_view()}
                </ul>
            </Show>

            <div class="toolbar">
                <button class="btn btn-secondary" on:click=move |_| open_compose("reply")>
                    "返信"
                </button>
                <button class="btn btn-secondary" on:click=move |_| open_compose("all")>
                    "全員に返信"
                </button>
                <button class="btn btn-secondary" on:click=move |_| open_compose("forward")>
                    "転送"
                </button>
                <button class="btn btn-danger" on:click=move |_| confirming.set(true)>
                    "🗑"
                </button>
            </div>
        </article>

        <Show when=move || confirming.get()>
            <ConfirmDialog
                title="メールの削除"
                target=body.subject.clone()
                confirm_label="削除する"
                on_confirm=Callback::new(delete)
                on_cancel=Callback::new(move |()| confirming.set(false))
            >
                <p>"ゴミ箱へ移します。ゴミ箱の中では完全に削除します。"</p>
            </ConfirmDialog>
        </Show>
    }
}

//! メール作成（S-08-2）.
//!
//! The same form serves a new mail, a reply and a forward; what differs is
//! only what it opens with, which the server works out from the original
//! (E-08-08 to E-08-10).

use leptos::prelude::*;

use cobalt_core::validation::MAIL_ATTACHMENT_TOTAL_BYTES;

use crate::components::{Modal, Toasts};
use crate::pages::admin::readable;
use crate::pages::mail::{use_mail_state, Composing};
use crate::pages::settings::readable_size;
use crate::server_fns::mail::{
    build_reply, discard_mail_attachments, save_mail_draft, send_mail, suggest_recipients,
};
use crate::server_fns::views::{ComposeDraft, OutgoingMail};

/// The compose form, which takes the place of the body pane.
#[component]
pub fn ComposePane(#[prop(into)] account_id: String, opened_for: Composing) -> impl IntoView {
    let account = StoredValue::new(account_id);
    let opened = StoredValue::new(opened_for);

    // What the form starts with. A reply asks the server, because building the
    // quotation means reading the original from the mail server.
    let initial = Resource::new(
        move || opened.get_value(),
        |opened| async move {
            match opened {
                Composing::Blank => Ok(ComposeDraft::default()),
                Composing::From { header_id, mode } => build_reply(header_id, mode).await,
            }
        },
    );

    view! {
        <Suspense fallback=|| view! { <crate::components::ListSkeleton rows=5 /> }>
            {move || initial.get().map(|__loaded| {
                let draft = __loaded.unwrap_or_default();
                view! { <ComposeForm account_id=account.get_value() draft=draft /> }
            })}
        </Suspense>
    }
}

/// The form itself.
#[component]
fn ComposeForm(#[prop(into)] account_id: String, draft: ComposeDraft) -> impl IntoView {
    let mail = use_mail_state();
    let toasts = expect_context::<Toasts>();
    let account = StoredValue::new(account_id);
    let in_reply_to = StoredValue::new(draft.in_reply_to.clone());

    let to = RwSignal::new(draft.to.clone());
    let cc = RwSignal::new(draft.cc.clone());
    let bcc = RwSignal::new(draft.bcc.clone());
    let subject = RwSignal::new(draft.subject.clone());
    let body = RwSignal::new(draft.body.clone());
    // 添付（C-08-10）。実体はサーバの置き場にあり、ここには控えだけを持つ。
    let attachments = RwSignal::new(draft.attachments.clone());
    let uploading = RwSignal::new(false);
    let file_input = NodeRef::<leptos::html::Input>::new();
    let attachment_ids = move || {
        attachments
            .get_untracked()
            .iter()
            .map(|held| held.id.clone())
            .collect::<Vec<_>>()
            .join(",")
    };
    let sending = RwSignal::new(false);
    let error = RwSignal::new(Option::<String>::None);
    // E-08-12: 件名が空のときだけ、送る前に一度尋ねる。
    let confirming_subject = RwSignal::new(false);
    // E-08-15: 入力があるまま閉じるときに尋ねる。
    let confirming_close = RwSignal::new(false);

    // E-08-18: 宛先の候補。cobalt のユーザと、過去の送信先から。
    let suggestions = Resource::new(
        move || to.get(),
        |typed| async move {
            // The last address being typed is what to complete.
            let tail = typed
                .rsplit([',', ';'])
                .next()
                .unwrap_or_default()
                .trim()
                .to_string();
            if tail.chars().count() < 2 {
                return Ok(Vec::new());
            }
            suggest_recipients(tail).await
        },
    );

    let dispatch = move || {
        let account = account.get_value();
        sending.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            let outcome = send_mail(OutgoingMail {
                account_id: account,
                to: to.get_untracked(),
                cc: cc.get_untracked(),
                bcc: bcc.get_untracked(),
                subject: subject.get_untracked(),
                body: body.get_untracked(),
                in_reply_to: in_reply_to.get_value(),
                attachment_ids: attachment_ids(),
            })
            .await;
            match outcome {
                Ok(()) => {
                    toasts.success("メールを送信しました");
                    mail.composing.set(None);
                    mail.refresh();
                }
                // §3, 送信失敗: 書いたものを保持したまま選ばせる。
                Err(failure) => error.set(Some(readable(&failure))),
            }
            sending.set(false);
        });
    };

    let attempt_send = move || {
        if to.get_untracked().trim().is_empty() {
            error.set(Some("宛先を入力してください".to_string()));
            return;
        }
        if subject.get_untracked().trim().is_empty() {
            confirming_subject.set(true);
            return;
        }
        dispatch();
    };

    let keep_draft = move || {
        let account = account.get_value();
        leptos::task::spawn_local(async move {
            match save_mail_draft(OutgoingMail {
                account_id: account,
                to: to.get_untracked(),
                cc: cc.get_untracked(),
                bcc: bcc.get_untracked(),
                subject: subject.get_untracked(),
                body: body.get_untracked(),
                in_reply_to: String::new(),
                attachment_ids: attachment_ids(),
            })
            .await
            {
                Ok(()) => {
                    toasts.success("下書きに保存しました");
                    mail.composing.set(None);
                    mail.refresh();
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    // 選んだファイルを置き場へ送る（C-08-10）。合計は先に見る（§5）——送って
    // から断られるより、選んだその場で分かるほうがよい。
    let attach = move |_: leptos::ev::Event| {
        #[cfg(feature = "hydrate")]
        {
            let Some(input) = file_input.get_untracked() else {
                return;
            };
            let Some(files) = input.files() else { return };
            if files.length() == 0 {
                return;
            }
            let mut total: u64 = attachments
                .get_untracked()
                .iter()
                .map(|held| held.size)
                .sum();
            let form = web_sys::FormData::new().expect("form data");
            for index in 0..files.length() {
                if let Some(file) = files.get(index) {
                    // ファイルの大きさは整数のバイト数で、f64 で返るだけ。
                    total += file.size() as u64;
                    let _ = form.append_with_blob("file", &file);
                }
            }
            input.set_value("");
            if total > MAIL_ATTACHMENT_TOTAL_BYTES {
                error.set(Some(
                    "添付ファイルの合計サイズが上限を超えています".to_string(),
                ));
                return;
            }
            uploading.set(true);
            leptos::task::spawn_local(async move {
                match crate::components::upload::post_files("/mail/outbox", &form).await {
                    Ok(outcomes) => {
                        let mut failures = Vec::new();
                        attachments.update(|held| {
                            for outcome in outcomes {
                                match (outcome.id, outcome.error) {
                                    (Some(id), None) => {
                                        held.push(crate::server_fns::views::ComposeAttachment {
                                            id,
                                            name: outcome.name,
                                            size: outcome.size.unwrap_or_default(),
                                        })
                                    }
                                    (_, reason) => failures.push(format!(
                                        "{} を添付できませんでした: {}",
                                        outcome.name,
                                        reason.unwrap_or_default()
                                    )),
                                }
                            }
                        });
                        if !failures.is_empty() {
                            toasts.error(failures.join(" / "));
                        }
                    }
                    Err(message) => toasts.error(message),
                }
                uploading.set(false);
            });
        }
    };

    // 外した添付は置き場からも消す。失敗しても掃除が拾うので、画面には出さない。
    let detach = move |id: String| {
        attachments.update(|held| held.retain(|kept| kept.id != id));
        leptos::task::spawn_local(async move {
            let _ = discard_mail_attachments(id).await;
        });
    };

    let close = move |_| {
        let untouched = to.get_untracked().trim().is_empty()
            && subject.get_untracked().trim().is_empty()
            && body.get_untracked().trim().is_empty()
            && attachments.get_untracked().is_empty();
        if untouched {
            mail.composing.set(None);
            return;
        }
        confirming_close.set(true);
    };

    // Ctrl+Enter で送信（§4 ショートカット）。
    let on_key = move |event: leptos::ev::KeyboardEvent| {
        if crate::components::key_of(&event) == "Enter" && event.ctrl_key() {
            event.prevent_default();
            attempt_send();
        }
    };

    view! {
        <section class="compose">
            <header class="main-header">
                <h2>"メールの作成"</h2>
                <button class="btn btn-text" title="閉じる" on:click=close>"✕"</button>
            </header>

            <div class="field">
                <label class="field-label field-required" for="mail-to">"宛先"</label>
                <input
                    id="mail-to"
                    class="input"
                    prop:value=move || to.get()
                    on:input=move |event| to.set(event_target_value(&event))
                />
                <Suspense fallback=|| ()>
                    {move || suggestions.get().map(|__loaded| {
                        let offers = __loaded.unwrap_or_default();
                        let any = !offers.is_empty();
                        view! {
                            <Show when=move || any>
                                <ul class="mention-menu" aria-label="宛先の候補">
                                    {offers
                                        .clone()
                                        .into_iter()
                                        .map(|address| {
                                            let chosen = address.clone();
                                            view! {
                                                <li>
                                                    <button
                                                        class="btn btn-text"
                                                        on:click=move |_| {
                                                            // 入力途中の1件だけを置き換える。
                                                            to.update(|held| {
                                                                let keep = match held.rfind([',', ';']) {
                                                                    Some(at) => held[..=at].to_string(),
                                                                    None => String::new(),
                                                                };
                                                                *held = format!("{keep}{chosen}");
                                                            })
                                                        }
                                                    >
                                                        {address.clone()}
                                                    </button>
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            </Show>
                        }
                    })}
                </Suspense>
            </div>

            <div class="field">
                <label class="field-label" for="mail-cc">"Cc"</label>
                <input
                    id="mail-cc"
                    class="input"
                    prop:value=move || cc.get()
                    on:input=move |event| cc.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="mail-bcc">"Bcc"</label>
                <input
                    id="mail-bcc"
                    class="input"
                    prop:value=move || bcc.get()
                    on:input=move |event| bcc.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="mail-subject">"件名"</label>
                <input
                    id="mail-subject"
                    class="input"
                    maxlength="200"
                    prop:value=move || subject.get()
                    on:input=move |event| subject.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="mail-body">"本文"</label>
                <textarea
                    id="mail-body"
                    class="input compose-input"
                    rows="14"
                    prop:value=move || body.get()
                    on:input=move |event| body.set(event_target_value(&event))
                    on:keydown=on_key
                ></textarea>
            </div>

            <div class="field">
                <span class="field-label">"添付"</span>
                <ul class="attachment-list">
                    {move || attachments.get().into_iter().map(|held| {
                        let id = held.id.clone();
                        let name = held.name.clone();
                        view! {
                            <li>
                                <span>{held.name.clone()}</span>
                                <span class="caption">{readable_size(held.size)}</span>
                                <button
                                    class="btn btn-text"
                                    title="外す"
                                    aria-label=format!("{name} を外す")
                                    on:click=move |_| detach(id.clone())
                                >
                                    "✕"
                                </button>
                            </li>
                        }
                    }).collect_view()}
                </ul>
                <label class="btn btn-secondary">
                    {move || if uploading.get() { "添付しています…" } else { "📎 ファイルを添付" }}
                    <input
                        type="file"
                        multiple
                        style="display: none"
                        node_ref=file_input
                        on:change=attach
                    />
                </label>
                <span class="caption">
                    {move || {
                        let total: u64 = attachments.get().iter().map(|held| held.size).sum();
                        format!(
                            "　合計 {} / {}",
                            readable_size(total),
                            readable_size(MAIL_ATTACHMENT_TOTAL_BYTES)
                        )
                    }}
                </span>
            </div>

            <Show when=move || error.get().is_some()>
                <div class="alert alert-error" role="alert">
                    <p>{move || error.get().unwrap_or_default()}</p>
                    <button class="btn btn-secondary" on:click=move |_| dispatch()>"再送信"</button>
                    <button class="btn btn-text" on:click=move |_| keep_draft()>
                        "下書きに保存"
                    </button>
                </div>
            </Show>

            <div class="dialog-actions">
                <button class="btn btn-text" on:click=move |_| keep_draft()>"下書きに保存"</button>
                <button class="btn btn-secondary" on:click=close>"キャンセル"</button>
                <button class="btn btn-primary" prop:disabled=move || sending.get() on:click=move |_| attempt_send()>
                    {move || if sending.get() { "送信しています…" } else { "送信" }}
                </button>
            </div>
            <p class="caption">"Ctrl+Enter で送信"</p>
        </section>

        <Show when=move || confirming_subject.get()>
            <Modal
                title="件名が空です"
                on_close=Callback::new(move |()| confirming_subject.set(false))
            >
                <p>"件名が空のまま送信しますか？"</p>
                <div class="dialog-actions">
                    <button
                        class="btn btn-secondary"
                        on:click=move |_| confirming_subject.set(false)
                    >
                        "戻る"
                    </button>
                    <button
                        class="btn btn-primary"
                        on:click=move |_| {
                            confirming_subject.set(false);
                            dispatch();
                        }
                    >
                        "送信する"
                    </button>
                </div>
            </Modal>
        </Show>

        <Show when=move || confirming_close.get()>
            <Modal
                title="作成を閉じます"
                on_close=Callback::new(move |()| confirming_close.set(false))
            >
                <p>"下書きとして保存しますか？"</p>
                <div class="dialog-actions">
                    <button
                        class="btn btn-danger"
                        on:click=move |_| {
                            confirming_close.set(false);
                            // 置き場の添付も要らなくなる。
                            let ids = attachment_ids();
                            if !ids.is_empty() {
                                leptos::task::spawn_local(async move {
                                    let _ = discard_mail_attachments(ids).await;
                                });
                            }
                            mail.composing.set(None);
                        }
                    >
                        "破棄"
                    </button>
                    <button
                        class="btn btn-secondary"
                        on:click=move |_| confirming_close.set(false)
                    >
                        "戻る"
                    </button>
                    <button
                        class="btn btn-primary"
                        on:click=move |_| {
                            confirming_close.set(false);
                            keep_draft();
                        }
                    >
                        "下書きに保存"
                    </button>
                </div>
            </Modal>
        </Show>
    }
}

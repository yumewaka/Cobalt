//! メッセージ入力（C-06-04 から C-06-07）.
//!
//! One component serves the conversation, a thread and an in-place edit: the
//! difference is only where the text ends up. `parent_id` sends it into a
//! thread (E-06-14); an editing state in [`ChatState`] turns it into a rewrite
//! of an existing message (E-06-10).
//!
//! [`ChatState`]: crate::pages::chat::ChatState

use leptos::prelude::*;

#[cfg(feature = "hydrate")]
use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::pages::chat::use_chat_state;
use crate::server_fns::chat::{edit_chat_message, get_mention_candidates, post_chat_message};
use crate::server_fns::views::kind_icon;

/// The word being typed after a trailing `@`, if the caret is in one.
///
/// The menu is offered while the run is still short: a `@` followed by a line
/// break or by something already long enough to be a whole sentence is not
/// someone reaching for a name.
fn mention_run(draft: &str) -> Option<String> {
    /// Longest run that still counts as a name being typed.
    const RUN_MAX: usize = 40;

    let at = draft.rfind('@')?;
    // Not a mention when it follows a word, the same rule the resolver uses.
    if let Some(before) = draft[..at].chars().next_back() {
        if before.is_alphanumeric() {
            return None;
        }
    }
    let run = &draft[at + 1..];
    if run.contains('\n') || run.chars().count() > RUN_MAX {
        return None;
    }
    Some(run.to_string())
}

/// A file waiting to go with the next message.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pending {
    node_id: String,
    name: String,
}

/// A message on its way, or one that did not make it.
///
/// Held so a failed send can be shown as a provisional entry with 再送 and
/// 破棄 rather than losing what was written (`design/screen_chat.md` §3).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Unsent {
    body: String,
    attachments: Vec<Pending>,
}

/// The input box, its preview toggle and its attachments.
#[component]
pub fn Composer(
    #[prop(into)] space_id: String,
    /// Set when writing inside a thread; empty in the main conversation.
    #[prop(into)]
    parent_id: String,
) -> impl IntoView {
    let chat = use_chat_state();
    // Only the attachment upload reports through it, and that path is
    // browser-only.
    #[cfg(feature = "hydrate")]
    let toasts = expect_context::<Toasts>();
    let space = StoredValue::new(space_id);
    let parent = StoredValue::new(parent_id);

    let draft = RwSignal::new(String::new());
    let previewing = RwSignal::new(false);
    let attachments = RwSignal::new(Vec::<Pending>::new());
    let pending_send = RwSignal::new(Option::<Unsent>::None);
    let failed = RwSignal::new(Option::<Unsent>::None);
    let uploading = RwSignal::new(false);
    let error = RwSignal::new(Option::<String>::None);
    let file_input = NodeRef::<leptos::html::Input>::new();

    // Opening an edit fills the box with what is being rewritten.
    Effect::new(move |_| {
        if let Some(editing) = chat.editing.get() {
            draft.set(editing.body);
            previewing.set(false);
        }
    });

    let cancel_edit = move |_| {
        chat.editing.set(None);
        draft.set(String::new());
    };

    let send = move || {
        // E-06-06: 本文も添付も無ければ送らない。
        let body = draft.get_untracked();
        let held = attachments.get_untracked();
        if body.trim().is_empty() && held.is_empty() {
            return;
        }
        if chat.offline.get_untracked() {
            return;
        }
        let editing = chat.editing.get_untracked();
        let space_id = space.get_value();
        let parent_id = parent.get_value();
        let names = held
            .iter()
            .map(|pending| pending.node_id.clone())
            .collect::<Vec<_>>()
            .join(",");

        // 送信中は仮表示にし、入力欄はすぐ空ける（§3, 送信中）。失敗したら
        // 書いたものを取り戻せるよう、本文と添付を握っておく。
        let unsent = Unsent {
            body: body.clone(),
            attachments: held,
        };
        draft.set(String::new());
        pending_send.set(Some(unsent));
        failed.set(None);
        error.set(None);

        leptos::task::spawn_local(async move {
            let outcome = match &editing {
                Some(editing) => edit_chat_message(editing.message_id.clone(), body)
                    .await
                    .map(|()| String::new()),
                None => post_chat_message(space_id, body, parent_id, names).await,
            };
            match outcome {
                Ok(_) => {
                    attachments.set(Vec::new());
                    previewing.set(false);
                    chat.editing.set(None);
                    chat.refresh();
                }
                // §3, 送信失敗: 仮表示に [再送] [破棄] を添える。
                Err(failure) => {
                    error.set(Some(readable(&failure)));
                    failed.set(pending_send.get_untracked());
                }
            }
            pending_send.set(None);
        });
    };

    // 再送は書いたものを入力欄へ戻してからもう一度送る。
    let resend = move |_| {
        let Some(held) = failed.get_untracked() else {
            return;
        };
        draft.set(held.body);
        attachments.set(held.attachments);
        failed.set(None);
        send();
    };

    let discard = move |_| {
        failed.set(None);
        attachments.set(Vec::new());
        error.set(None);
    };

    // §4 のショートカット。Shift+Enter は既定のまま改行させる。
    let on_key = move |event: leptos::ev::KeyboardEvent| {
        match crate::components::key_of(&event).as_str() {
            "Enter" if event.ctrl_key() => {
                event.prevent_default();
                send();
            }
            // 入力欄が空のときの ↑ で、自分の最後の発言を編集する。
            "ArrowUp" if draft.get_untracked().is_empty() => {
                let Some(last) = chat.own_last.get_untracked() else {
                    return;
                };
                event.prevent_default();
                chat.editing.set(Some(crate::pages::chat::Editing {
                    message_id: last.0,
                    body: last.1,
                }));
            }
            _ => {}
        }
    };

    // `@` の直後に書いている語。None ならメニューは出さない（E-06-05）。
    let mention_prefix = Signal::derive(move || mention_run(&draft.get()));
    let candidates = Resource::new(
        move || (space.get_value(), mention_prefix.get()),
        |(space, prefix): (String, Option<String>)| async move {
            match prefix {
                None => Ok(Vec::new()),
                Some(prefix) => get_mention_candidates(space, prefix).await,
            }
        },
    );

    // Replace the half-typed name with the chosen one.
    let choose_mention = move |name: String| {
        draft.update(|text| {
            if let Some(at) = text.rfind('@') {
                text.truncate(at + 1);
                text.push_str(&name);
                text.push(' ');
            }
        });
    };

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
            let form = web_sys::FormData::new().expect("form data");
            for index in 0..files.length() {
                if let Some(file) = files.get(index) {
                    let _ = form.append_with_blob("file", &file);
                }
            }
            input.set_value("");
            let space_id = space.get_value();
            uploading.set(true);
            leptos::task::spawn_local(async move {
                match send_attachments(&space_id, &form).await {
                    Ok(stored) => {
                        attachments.update(|held| {
                            held.extend(
                                stored
                                    .into_iter()
                                    .map(|(node_id, name)| Pending { node_id, name }),
                            )
                        });
                    }
                    Err(message) => toasts.error(message),
                }
                uploading.set(false);
            });
        }
    };

    view! {
        <div class="composer">
            <Show when=move || chat.editing.get().is_some()>
                <p class="alert" role="status">
                    "メッセージを編集しています"
                    <button class="btn btn-text" on:click=cancel_edit>"やめる"</button>
                </p>
            </Show>

            <Show
                when=move || previewing.get()
                fallback=move || {
                    view! {
                        <textarea
                            class="input composer-input"
                            rows="3"
                            maxlength="10000"
                            placeholder="メッセージを入力（Markdown可）"
                            aria-label="メッセージ"
                            prop:value=move || draft.get()
                            on:input=move |event| draft.set(event_target_value(&event))
                            on:keydown=on_key
                        ></textarea>
                    }
                }
            >
                // C-06-05: 入力中の Markdown を、投稿と同じ描画で確かめる。
                <div
                    class="message-body composer-preview"
                    inner_html=move || cobalt_core::markdown::to_safe_html(&draft.get())
                ></div>
            </Show>

            // E-06-05: `@` を打つと、このスペースが届く相手だけを候補に出す。
            <Show when=move || mention_prefix.get().is_some() && !previewing.get()>
                <Suspense fallback=|| ()>
                    // 読み込み中に捨てられても落ちないよう `.get()` で読む
                    // （`conversation.rs` の同じ箇所を参照）。
                    {move || candidates.get().map(|loaded| {
                        let offers = loaded.unwrap_or_default();
                        view! {
                            <ul class="mention-menu" role="listbox" aria-label="メンション候補">
                                {offers
                                    .into_iter()
                                    .map(|offer| {
                                        let name = offer.name.clone();
                                        view! {
                                            <li>
                                                <button
                                                    class="btn btn-text"
                                                    on:click=move |_| choose_mention(name.clone())
                                                >
                                                    <span aria-hidden="true">
                                                        {kind_icon(offer.kind)}
                                                    </span>
                                                    " "
                                                    {offer.name.clone()}
                                                    <span class="caption">
                                                        {offer.principal_id.clone()}
                                                    </span>
                                                </button>
                                            </li>
                                        }
                                    })
                                    .collect_view()}
                            </ul>
                        }
                    })}
                </Suspense>
            </Show>

            <ul class="attachment-list">
                {move || {
                    attachments
                        .get()
                        .into_iter()
                        .map(|pending| {
                            let node_id = pending.node_id.clone();
                            view! {
                                <li>
                                    "📎 " {pending.name.clone()}
                                    <button
                                        class="btn btn-text"
                                        title="外す"
                                        on:click=move |_| {
                                            let node_id = node_id.clone();
                                            attachments
                                                .update(|held| {
                                                    held.retain(|kept| kept.node_id != node_id)
                                                });
                                        }
                                    >
                                        "✕"
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ul>

            <Show when=move || uploading.get()>
                <p class="caption">"添付を送信しています…"</p>
            </Show>
            // §3, 送信中: 半透明の仮表示。
            <Show when=move || pending_send.get().is_some()>
                <p class="message pending" aria-live="polite">
                    {move || pending_send.get().map(|held| held.body).unwrap_or_default()}
                </p>
            </Show>
            // §3, 送信失敗: 書いたものを残したまま選ばせる。
            <Show when=move || failed.get().is_some()>
                <div class="alert alert-error" role="alert">
                    <p>
                        {move || {
                            error.get().unwrap_or_else(|| "送信できませんでした".to_string())
                        }}
                    </p>
                    <p class="message pending">
                        {move || failed.get().map(|held| held.body).unwrap_or_default()}
                    </p>
                    <button class="btn btn-secondary" on:click=resend>"再送"</button>
                    <button class="btn btn-text" on:click=discard>"破棄"</button>
                </div>
            </Show>

            <div class="composer-actions">
                <button
                    class="btn btn-text"
                    class:selected=move || !previewing.get()
                    on:click=move |_| previewing.set(false)
                >
                    "編集"
                </button>
                <button
                    class="btn btn-text"
                    class:selected=move || previewing.get()
                    on:click=move |_| previewing.set(true)
                >
                    "プレビュー"
                </button>
                <label class="btn btn-text" title="添付">
                    "📎"
                    <input
                        type="file"
                        multiple
                        style="display: none"
                        node_ref=file_input
                        on:change=attach
                    />
                </label>
                <button
                    class="btn btn-primary"
                    // 接続断のあいだは送信させない（§3）。
                    prop:disabled=move || pending_send.get().is_some() || chat.offline.get()
                    on:click=move |_| send()
                >
                    "送信"
                </button>
            </div>
            <p class="caption">"Ctrl+Enter で送信、Shift+Enter で改行"</p>
        </div>
    }
}

/// Post the chosen files to the attachment route.
///
/// Returns the stored node identifiers with the names they ended up under,
/// which may be numbered when one was already taken.
#[cfg(feature = "hydrate")]
async fn send_attachments(
    space: &str,
    form: &web_sys::FormData,
) -> Result<Vec<(String, String)>, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or("ブラウザの状態を取得できません")?;
    let options = web_sys::RequestInit::new();
    options.set_method("POST");
    options.set_body(form);
    let request =
        web_sys::Request::new_with_str_and_init(&format!("/chat/attach?space={space}"), &options)
            .map_err(|_| "リクエストを組み立てられません".to_string())?;

    let response = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|_| "添付に失敗しました".to_string())?
        .dyn_into::<web_sys::Response>()
        .map_err(|_| "応答を読み取れません".to_string())?;
    let text = JsFuture::from(
        response
            .text()
            .map_err(|_| "応答を読み取れません".to_string())?,
    )
    .await
    .map_err(|_| "応答を読み取れません".to_string())?
    .as_string()
    .unwrap_or_default();

    if !response.ok() {
        let message = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|value| value["message"].as_str().map(str::to_string))
            .unwrap_or_else(|| "添付に失敗しました".to_string());
        return Err(message);
    }

    #[derive(serde::Deserialize)]
    struct Outcome {
        name: String,
        id: Option<String>,
        error: Option<String>,
    }
    let outcomes: Vec<Outcome> = serde_json::from_str(&text).unwrap_or_default();
    let failures: Vec<String> = outcomes
        .iter()
        .filter_map(|outcome| {
            outcome
                .error
                .as_ref()
                .map(|reason| format!("{} を添付できませんでした: {reason}", outcome.name))
        })
        .collect();
    if !failures.is_empty() {
        return Err(failures.join(" / "));
    }
    Ok(outcomes
        .into_iter()
        .filter_map(|outcome| outcome.id.map(|id| (id, outcome.name)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::mention_run;

    #[test]
    fn a_trailing_at_offers_the_whole_list() {
        assert_eq!(mention_run("よろしく @"), Some(String::new()));
    }

    #[test]
    fn the_run_is_what_follows_the_last_at() {
        assert_eq!(mention_run("@営業"), Some("営業".to_string()));
        assert_eq!(mention_run("@田中 さんと @佐藤"), Some("佐藤".to_string()));
    }

    #[test]
    fn an_address_offers_nothing() {
        assert_eq!(mention_run("hanako@cobalt.test"), None);
    }

    #[test]
    fn the_menu_closes_once_the_line_moves_on() {
        assert_eq!(mention_run("@営業部\n本文"), None);
        assert_eq!(mention_run(&format!("@{}", "あ".repeat(41))), None);
        assert_eq!(mention_run("メンションなし"), None);
    }
}

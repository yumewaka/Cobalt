//! 会話（S-06-1 のペイン3）.
//!
//! The list is drawn oldest first, and the composer sits under it. A live
//! event only nudges: what redraws the pane is the ordinary server function,
//! so what a reader ends up seeing has been through the permission check
//! (`design/09_runtime_spec.md` §4.4).

use leptos::prelude::*;

use crate::components::{ConfirmDialog, ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::pages::chat::composer::Composer;
use crate::pages::chat::{use_chat_state, Editing, SidePane};
use crate::server_fns::chat::{
    get_conversation, mark_space_read, revoke_chat_message, toggle_chat_reaction,
};
use crate::server_fns::views::{ConversationView, MessageView};

/// The emoji offered on the reaction menu (C-06-09).
///
/// A fixed set rather than a full picker: `design/07_data_model.md` §4.3 asks
/// only for one emoji per reaction, and a short row keeps the menu usable
/// without pulling in a picker component.
const OFFERED_EMOJI: [&str; 6] = ["👍", "🙏", "😀", "🎉", "👀", "❓"];

/// The conversation of one space.
#[component]
pub fn Conversation(#[prop(into)] space_id: String) -> impl IntoView {
    let chat = use_chat_state();
    let id = StoredValue::new(space_id);
    // The page currently loaded from; empty means the newest.
    let before = RwSignal::new(String::new());

    let conversation = Resource::new(
        move || (id.get_value(), chat.revision.get(), before.get()),
        |(space, _, before)| async move { get_conversation(space, before).await },
    );

    // Opening the space marks it read (E-06-04), and remembers the viewer's
    // own last message so `↑` can reopen it (§4 ショートカット).
    Effect::new(move |_| {
        let Some(Ok(view)) = conversation.get() else {
            return;
        };
        chat.own_last.set(
            view.messages
                .iter()
                .rev()
                .find(|message| message.mine && !message.revoked)
                .map(|message| (message.id.clone(), message.body.clone())),
        );
        let Some(last) = view.messages.last() else {
            return;
        };
        let last = last.id.clone();
        let space = view.space_id.clone();
        // 見張りは画面が持つ（`ChatState::already_read`）。この部品は
        // revision が動くたびに作り直されるので、ここに置いても消える。
        if chat.already_read(&space, &last) {
            return;
        }
        // 先に控える。返事を待ってからでは、その間に走る読み直しが
        // 同じ既読をもう一度送ってしまう。
        chat.note_read(&space, &last);
        leptos::task::spawn_local(async move {
            let _ = mark_space_read(space, last).await;
        });
    });

    view! {
        // **会話を1つの器にまとめる。** 中身は見出し・本文・入力欄の3段で、
        // 縦に積んで本文だけが流れる形（`.chat-thread`）。器が無いと、この
        // 3つが `.chat-panes` の横並びに直接並び、入力欄が会話の右隣に、
        // スペース名がその左に出てしまう（実機確認 2026-09-02）。
        // 隣の `ThreadPane`／`SearchPane` は元から `.chat-side` を持っている。
        <div class="chat-thread">
        <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
            // `.await` ではなく `.get()` で読む。**読み込みの途中でこの部品が
            // 捨てられると、`.await` は「破棄済みの値に触れた」として落ちる**。
            // 落ちるのは画面全体で、以降は何を押しても動かない——要求は出て
            // おらず、CPU も回らず、ただ死んでいる。`.get()` なら、捨てられた
            // 後は `None` を返すだけで済む。
            {move || conversation.get().map(|loaded| match loaded {
                Ok(view) => view! { <ConversationBody view=view before=before /> }.into_any(),
                Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
            })}
        </Suspense>
        </div>
    }
}

/// A name for one listening, unique to this page.
///
/// The server knows the feed by this name, so the page can end exactly the one
/// it opened — not somebody else's, and not all of its own.
#[cfg(feature = "hydrate")]
fn feed_name() -> String {
    let stamp = js_sys::Date::now() as u64;
    let noise = (js_sys::Math::random() * 1e9) as u64;
    format!("{stamp:x}-{noise:x}")
}

/// Open the live feed for one space, redrawing when it reports a change
/// (E-06-24).
///
/// **Called from the screen, not from this pane.** The pane is rebuilt every
/// time `revision` moves, and an effect that is rebuilt never sees its own
/// previous value — so the connection it opened last time is never closed.
/// They pile up, each one re-checking permission on every delivery, until the
/// database is doing nothing else.
#[cfg(feature = "hydrate")]
pub(super) fn watch_space(
    space: &str,
    chat: crate::pages::chat::ChatState,
) -> Option<web_sys::EventSource> {
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::JsCast;

    // この聴取に名前を付ける。頁が消えるときに、その名前で終わらせてもらう。
    let name = feed_name();
    let source =
        web_sys::EventSource::new(&format!("/chat/stream?space={space}&feed={name}")).ok()?;

    let on_message = Closure::<dyn FnMut()>::new(move || {
        chat.offline.set(false);
        chat.refresh();
    });
    source
        .add_event_listener_with_callback("space-changed", on_message.as_ref().unchecked_ref())
        .ok()?;
    on_message.forget();

    // The browser reconnects on its own; the banner says so meanwhile (§3).
    let on_open = Closure::<dyn FnMut()>::new(move || chat.offline.set(false));
    source.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    on_open.forget();

    let on_error = Closure::<dyn FnMut()>::new(move || chat.offline.set(true));
    source.set_onerror(Some(on_error.as_ref().unchecked_ref()));
    on_error.forget();

    // 頁を離れるときに、閉じたうえで**サーバにも伝える**。
    //
    // 閉じるだけでは足りなかった。再読み込みを重ねても、サーバ側には
    // 「開いた」しか記録されず、接続は握られたままだった（実機確認
    // 2026-08-27：3本開いて0本閉じ、以降その頁は要求を出せなくなった）。
    // ブラウザが1つの相手に張れるのは6本程度しかない。
    //
    // `sendBeacon` は**頁が消える途中でも届く**ために用意された経路である。
    if let Some(window) = web_sys::window() {
        let closing = source.clone();
        let leaving = name.clone();
        let on_leaving = Closure::<dyn FnMut()>::new(move || {
            closing.close();
            if let Some(window) = web_sys::window() {
                let _ = window
                    .navigator()
                    .send_beacon(&format!("/chat/leave?feed={leaving}"));
            }
        });
        for moment in ["pagehide", "beforeunload"] {
            let _ = window
                .add_event_listener_with_callback(moment, on_leaving.as_ref().unchecked_ref());
        }
        on_leaving.forget();
    }

    Some(source)
}

/// The header, the messages and the composer.
#[component]
fn ConversationBody(view: ConversationView, before: RwSignal<String>) -> impl IntoView {
    let chat = use_chat_state();
    let space_id = StoredValue::new(view.space_id.clone());
    let oldest = view
        .messages
        .first()
        .map(|message| message.id.clone())
        .unwrap_or_default();
    let has_more = view.has_more;
    let empty = view.messages.is_empty();

    view! {
        <header class="main-header">
            // スマホでは一覧が隠れているので、戻る道を置く（`phone-only` は
            // 640px 以下でだけ出る）。**ブラウザの「戻る」は使えない**
            // ——スペースの選択は URL に入っていないため。
            <button
                class="btn btn-text phone-only"
                aria-label="スペース一覧へ戻る"
                on:click=move |_| chat.current.set(None)
            >
                "‹"
            </button>
            <h2>"# " {view.space_name.clone()}</h2>
            <span class="caption">"👤" {view.member_count}</span>
            <button
                class="btn btn-text"
                title="スペース内を検索"
                on:click=move |_| chat.side.set(SidePane::Search)
            >
                "🔍"
            </button>
        </header>

        // 接続断（§3）。送信は Composer 側で止める。
        <Show when=move || chat.offline.get()>
            <p class="alert" role="status">"接続が切れています。再接続しています…"</p>
        </Show>

        <div class="chat-log">
            <Show when=move || has_more>
                <button
                    class="btn btn-text"
                    on:click={
                        let oldest = oldest.clone();
                        move |_| before.set(oldest.clone())
                    }
                >
                    "過去のメッセージを読み込む"
                </button>
            </Show>
            <Show when=move || !before.get().is_empty()>
                <button class="btn btn-text" on:click=move |_| before.set(String::new())>
                    "最新へ戻る"
                </button>
            </Show>

            <Show
                when=move || !empty
                fallback=|| {
                    view! {
                        <div class="state-block">
                            <p>"まだメッセージがありません。最初のメッセージを送りましょう"</p>
                        </div>
                    }
                }
            >
                <ul class="plain-list">
                    {view
                        .messages
                        .clone()
                        .into_iter()
                        .map(|message| view! { <MessageRow message=message /> })
                        .collect_view()}
                </ul>
            </Show>
        </div>

        <Composer space_id=space_id.get_value() parent_id=String::new() />
    }
}

/// One message and everything hung off it.
#[component]
pub fn MessageRow(message: MessageView) -> impl IntoView {
    let chat = use_chat_state();
    let toasts = expect_context::<Toasts>();
    let confirming = RwSignal::new(false);
    let reacting = RwSignal::new(false);

    let id = StoredValue::new(message.id.clone());
    let body = StoredValue::new(message.body.clone());
    let mine = message.mine;
    let revoked = message.revoked;
    let replies = message.replies;

    let revoke = move |()| {
        let id = id.get_value();
        leptos::task::spawn_local(async move {
            match revoke_chat_message(id).await {
                Ok(()) => {
                    confirming.set(false);
                    chat.refresh();
                }
                Err(failure) => {
                    confirming.set(false);
                    toasts.error(readable(&failure));
                }
            }
        });
    };

    let react = move |emoji: String| {
        let id = id.get_value();
        reacting.set(false);
        leptos::task::spawn_local(async move {
            match toggle_chat_reaction(id, emoji).await {
                Ok(_) => chat.refresh(),
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        // 自分がメンションされたものは太字＋左端の縦線で示す（§7）。
        <li class="message" class:mentioned=message.mentions_me class:revoked=revoked>
            <div class="message-head">
                <span class="message-author">{message.author_name.clone()}</span>
                <span class="caption">{message.sent_label.clone()}</span>
            </div>

            <Show
                when=move || !revoked
                fallback=|| {
                    view! { <p class="muted">"このメッセージは取り消されました"</p> }
                }
            >
                <div class="message-body" inner_html=message.body_html.clone()></div>
                <Show when=move || message.edited>
                    <span class="caption">"✏編集済み"</span>
                </Show>

                <ul class="attachment-list">
                    {message
                        .attachments
                        .clone()
                        .into_iter()
                        .map(|attachment| {
                            view! {
                                <li>
                                    // `download` が無いとルータがクリックを
                                    // 横取りし、要求を出さないまま「未検出」を
                                    // 描く（`location/mod.rs:346`）。
                                    <a
                                        class="btn btn-text"
                                        href=format!("/chat/attachment/{}", attachment.node_id)
                                        download=attachment.name.clone()
                                    >
                                        "📎 " {attachment.name.clone()}
                                    </a>
                                    <span class="caption">{attachment.size_label.clone()}</span>
                                </li>
                            }
                        })
                        .collect_view()}
                </ul>

                <div class="reaction-row">
                    {message
                        .reactions
                        .clone()
                        .into_iter()
                        .map(|chip| {
                            let emoji = chip.emoji.clone();
                            view! {
                                <button
                                    class="chip"
                                    class:mine=chip.mine
                                    on:click=move |_| react(emoji.clone())
                                >
                                    {chip.emoji.clone()} " " {chip.count}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
            </Show>

            <div class="message-actions">
                <Show when=move || !revoked>
                    <button class="btn btn-text" on:click=move |_| reacting.set(!reacting.get())>
                        "😀 リアクション"
                    </button>
                    <button
                        class="btn btn-text"
                        on:click={
                            let id = id.get_value();
                            move |_| chat.side.set(SidePane::Thread(id.clone()))
                        }
                    >
                        {move || {
                            if replies > 0 {
                                format!("💬 返信 {replies}件")
                            } else {
                                "💬 返信".to_string()
                            }
                        }}
                    </button>
                </Show>
                // 他人のメッセージには編集・取り消しを出さない（E-06-13）。
                <Show when=move || mine && !revoked>
                    <button
                        class="btn btn-text"
                        on:click=move |_| {
                            chat.editing
                                .set(
                                    Some(Editing {
                                        message_id: id.get_value(),
                                        body: body.get_value(),
                                    }),
                                )
                        }
                    >
                        "✏編集"
                    </button>
                    <button class="btn btn-text" on:click=move |_| confirming.set(true)>
                        "取り消し"
                    </button>
                </Show>
            </div>

            <Show when=move || reacting.get()>
                <div class="reaction-picker" role="group" aria-label="リアクションを選ぶ">
                    {OFFERED_EMOJI
                        .iter()
                        .map(|emoji| {
                            let emoji = (*emoji).to_string();
                            let label = emoji.clone();
                            view! {
                                <button class="chip" on:click=move |_| react(emoji.clone())>
                                    {label}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
            </Show>

            {message
                .read_tally
                .map(|(read, total)| {
                    view! { <span class="caption read-tally">{format!("既読 {read}/{total}")}</span> }
                })}

            <Show when=move || confirming.get()>
                <ConfirmDialog
                    title="メッセージの取り消し"
                    target="このメッセージを取り消します。本文は「このメッセージは取り消されました」に置き換わります。"
                    confirm_label="取り消す"
                    on_confirm=Callback::new(revoke)
                    on_cancel=Callback::new(move |()| confirming.set(false))
                />
            </Show>
        </li>
    }
}

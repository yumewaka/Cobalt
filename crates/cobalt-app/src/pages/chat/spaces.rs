//! スペース一覧と画面の骨格（S-06-1）.
//!
//! Pane 2 lists the spaces the viewer may open; pane 3 holds the conversation
//! and, beside it, whichever of the thread or the search is open.

use leptos::prelude::*;

use crate::components::{ListSkeleton, MemberPicker, Modal, PickerScope, Selection, Toasts};
use crate::pages::admin::readable;
use crate::pages::chat::conversation::Conversation;
use crate::pages::chat::settings::SpaceSettings;
use crate::pages::chat::thread::{SearchPane, ThreadPane};
use crate::pages::chat::{use_chat_state, SidePane};
use crate::server_fns::chat::{create_chat_space, get_chat_spaces};
use crate::server_fns::views::{PrincipalKind, SpaceRow};

/// S-06.
#[component]
pub fn ChatPage() -> impl IntoView {
    let chat = use_chat_state();
    let settings_for = RwSignal::new(Option::<String>::None);
    let creating = RwSignal::new(false);

    let spaces = Resource::new(
        move || chat.revision.get(),
        |_| async move { get_chat_spaces().await },
    );

    // 生配信の購読は画面の側で持ち、開いているスペースが変わったときだけ
    // 張り替える。`revision` は勘定に入れない——入れると、配信を受けるたびに
    // 購読し直すことになる。
    //
    // **接続は画面と一緒に畳む。** Effect の「前の値」だけに頼ると、画面を
    // 離れて戻ったときに前の画面の接続が残る。ブラウザが1つの相手に張れる
    // 接続は6本程度なので、行き来するうちに枠を使い切り、以降その頁からの
    // 要求はすべて順番待ちのまま返らなくなる——サーバは何も悪くないのに
    // 画面だけが固まる。
    #[cfg(feature = "hydrate")]
    {
        // `EventSource` はブラウザのものなので、送れる値ではない。画面と
        // 寿命を共にする局所の置き場に持たせる。
        let held = StoredValue::new_local(None::<web_sys::EventSource>);
        let close = move || {
            if let Some(Some(source)) = held.try_get_value() {
                source.close();
            }
            held.try_set_value(None);
        };

        Effect::new(move |_| {
            close();
            let next = chat
                .current
                .get()
                .and_then(|space| crate::pages::chat::conversation::watch_space(&space, chat));
            held.try_set_value(next);
        });

        on_cleanup(close);
    }

    // Start in the first space the viewer can see, applied while rendering so
    // the server-drawn page already shows a conversation.
    Effect::new(move |_| {
        if chat.current.get_untracked().is_some() {
            return;
        }
        if let Some(Ok(found)) = spaces.get() {
            if let Some(first) = found.first() {
                chat.current.set(Some(first.id.clone()));
            }
        }
    });

    // 画面ぜんたいの Ctrl+F（§4 ショートカット）。会話の側に置くと、
    // 会話が描き直されるたびに登録が1つ増え、外れない。
    #[cfg(feature = "hydrate")]
    Effect::new(move |previous: Option<()>| {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::JsCast;

        if previous.is_some() {
            return;
        }
        let Some(document) = web_sys::window().and_then(|window| window.document()) else {
            return;
        };
        let handler = Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
            move |event: web_sys::KeyboardEvent| {
                if crate::components::key_of(&event) == "f"
                    && event.ctrl_key()
                    && !event.shift_key()
                {
                    event.prevent_default();
                    chat.side.set(SidePane::Search);
                }
            },
        );
        let _ =
            document.add_event_listener_with_callback("keydown", handler.as_ref().unchecked_ref());
        handler.forget();
    });

    // 一覧が空かどうかは、一覧を読めたときにだけ分かる。開いている
    // スペースが無く、かつ一覧が空のときだけ「参加していません」を出す。
    // **`Memo` にしない。** `Memo` は自分の中で計算するので、`<Suspense>` の
    // 中から読んでも資源の読み取りは囲いの外で起き、ブラウザが頁と一緒に
    // 届いた値を見ない（`design/HANDOFF.md` の確定事項 2026-08-29）。
    let no_spaces = Signal::derive(move || {
        spaces
            .get()
            .and_then(Result::ok)
            .is_some_and(|rows| rows.is_empty())
    });

    view! {
        // 一覧だけを Suspense に入れる。
        //
        // **会話をこの中に入れてはならない。** 一覧は `revision` を鍵に
        // しているので、メッセージが1つ届くだけで読み直しが走る。会話が
        // 内側にあると、そのたびに会話・入力欄・確認ダイアログ・登録した
        // ハンドラまで丸ごと壊されて作り直される。編集中の本文が戻る、
        // 押した確認ボタンが効かない、リアクションが反映されない——
        // どれも同じここから出ていた。
        <Suspense fallback=|| {
            view! { <aside class="pane-list"><ListSkeleton rows=5 /></aside> }
        }>
            // 読み込み中に捨てられても落ちないよう `.get()` で読む
            // （`conversation.rs` の同じ箇所を参照）。
            {move || spaces.get().map(|loaded| match loaded {
                Ok(rows) => view! {
                    // スマホでは、スペースを開いている間だけ一覧を隠す。
                    // 390px を2つで分けると、どちらも読めない。
                    <aside
                        class="pane-list"
                        class:phone-hidden=move || chat.current.get().is_some()
                    >
                        <SpaceList rows=rows settings_for=settings_for creating=creating />
                    </aside>
                }.into_any(),
                Err(error) => {
                    let message = readable(&error);
                    view! {
                        <aside class="pane-list">
                            <crate::components::ErrorState message=message />
                        </aside>
                    }.into_any()
                }
            })}
        </Suspense>

        // 会話は一覧の外に置き、開いているスペースだけで決める。
        <main class="pane-main">
            {move || match (settings_for.get(), chat.current.get()) {
                (Some(space), _) => {
                    view! {
                        <SpaceSettings
                            space_id=space
                            on_close=Callback::new(move |()| settings_for.set(None))
                        />
                    }
                        .into_any()
                }
                (None, Some(space)) => {
                    view! {
                        <div class="chat-panes">
                            <Conversation space_id=space.clone() />
                            {move || match chat.side.get() {
                                SidePane::None => ().into_any(),
                                SidePane::Thread(message) => {
                                    view! { <ThreadPane message_id=message /> }.into_any()
                                }
                                SidePane::Search => {
                                    view! { <SearchPane space_id=space.clone() /> }.into_any()
                                }
                            }}
                        </div>
                    }
                        .into_any()
                }
                // 一覧が空かどうかは資源を読まないと分からないので、その
                // 読み取りだけを囲う。ここには資源を持つ部品が無いので、
                // 作り直されても害が無い（`shell/layout.rs` を参照）。
                (None, None) => {
                    view! {
                        <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
                            {move || {
                                if no_spaces.get() {
                                    view! {
                                        <div class="state-block">
                                            <p>"参加しているチャットスペースがありません"</p>
                                            <button
                                                class="btn btn-primary"
                                                on:click=move |_| creating.set(true)
                                            >
                                                "＋ スペース作成"
                                            </button>
                                        </div>
                                    }
                                        .into_any()
                                } else {
                                    view! { <ListSkeleton rows=6 /> }.into_any()
                                }
                            }}
                        </Suspense>
                    }
                        .into_any()
                }
            }}
        </main>

        <Show when=move || creating.get()>
            <CreateSpaceDialog on_close=Callback::new(move |()| creating.set(false)) />
        </Show>
    }
}

/// The list itself (C-06-01).
#[component]
fn SpaceList(
    rows: Vec<SpaceRow>,
    settings_for: RwSignal<Option<String>>,
    creating: RwSignal<bool>,
) -> impl IntoView {
    let chat = use_chat_state();
    let filter = RwSignal::new(String::new());
    let all = StoredValue::new(rows);

    view! {
        <div class="pane-header">
            <input
                class="input"
                type="search"
                placeholder="🔍 絞り込み"
                aria-label="スペースの絞り込み"
                prop:value=move || filter.get()
                on:input=move |event| filter.set(event_target_value(&event))
            />
        </div>

        <ul class="plain-list">
            {move || {
                let needle = filter.get().trim().to_lowercase();
                all.get_value()
                    .into_iter()
                    .filter(|row| {
                        needle.is_empty() || row.name.to_lowercase().contains(&needle)
                    })
                    .map(|row| {
                        let id = row.id.clone();
                        let for_settings = row.id.clone();
                        let selected = chat.current.get() == Some(row.id.clone());
                        view! {
                            <li class="space-row" class:selected=selected>
                                <button
                                    class="btn btn-text"
                                    // 自分宛のメンションを含む未読は強調する（§7）。
                                    class:mentioned=row.mentions_me
                                    on:click=move |_| {
                                        chat.current.set(Some(id.clone()));
                                        chat.side.set(SidePane::None);
                                        chat.editing.set(None);
                                    }
                                >
                                    "# " {row.name.clone()}
                                </button>
                                <Show when=move || { row.unread > 0 }>
                                    <span class="badge" aria-label=format!("未読 {}件", row.unread)>
                                        {row.unread}
                                    </span>
                                </Show>
                                <Show when=move || row.can_administer>
                                    <button
                                        class="btn btn-text"
                                        title="スペース設定"
                                        on:click={
                                            let id = for_settings.clone();
                                            move |_| settings_for.set(Some(id.clone()))
                                        }
                                    >
                                        "⚙"
                                    </button>
                                </Show>
                            </li>
                        }
                    })
                    .collect_view()
            }}
        </ul>

        <div class="pane-footer">
            <button class="btn btn-secondary" on:click=move |_| creating.set(true)>
                "＋ スペース作成"
            </button>
        </div>
    }
}

/// Making a space (E-06-01, E-06-02).
#[component]
fn CreateSpaceDialog(on_close: Callback<()>) -> impl IntoView {
    let chat = use_chat_state();
    let toasts = expect_context::<Toasts>();
    let name = RwSignal::new(String::new());
    let picked = RwSignal::new(Vec::<Selection>::new());
    let picking = RwSignal::new(false);
    let error = RwSignal::new(Option::<String>::None);
    let saving = RwSignal::new(false);

    let save = move |_| {
        let name = name.get_untracked();
        // Everyone chosen starts at 参照 and can be raised in the settings,
        // which is what E-06-20 says the default is.
        let members = picked
            .get_untracked()
            .iter()
            .map(|selection| format!("{}:{}:view", kind_word(selection.kind), selection.id))
            .collect::<Vec<_>>()
            .join(",");
        saving.set(true);
        leptos::task::spawn_local(async move {
            match create_chat_space(name, members).await {
                Ok(id) => {
                    chat.current.set(Some(id));
                    chat.refresh();
                    toasts.success("チャットスペースを作成しました");
                    on_close.run(());
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    view! {
        <Modal title="チャットスペースの作成" on_close=on_close>
            <div class="field">
                <label class="field-label field-required" for="space-name">"名称"</label>
                <input
                    id="space-name"
                    class="input"
                    maxlength="100"
                    prop:value=move || name.get()
                    on:input=move |event| name.set(event_target_value(&event))
                />
            </div>

            <div class="field">
                <span class="field-label">"メンバー"</span>
                <ul class="plain-list">
                    {move || {
                        picked
                            .get()
                            .into_iter()
                            .map(|selection| {
                                let id = selection.id.clone();
                                view! {
                                    <li>
                                        {selection.name.clone()}
                                        <button
                                            class="btn btn-text"
                                            title="外す"
                                            on:click=move |_| {
                                                let id = id.clone();
                                                picked
                                                    .update(|held| held.retain(|kept| kept.id != id));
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
                <button class="btn btn-secondary" on:click=move |_| picking.set(true)>
                    "＋ 追加"
                </button>
                <p class="caption">
                    "作成した本人には編集権限が自動で付きます。"
                </p>
            </div>

            <Show when=move || error.get().is_some()>
                <p class="alert alert-error" role="alert">
                    {move || error.get().unwrap_or_default()}
                </p>
            </Show>

            <div class="dialog-actions">
                <button class="btn btn-secondary" on:click=move |_| on_close.run(())>
                    "キャンセル"
                </button>
                <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=save>
                    "作成"
                </button>
            </div>
        </Modal>

        // 越境メンバーも加えられる（screen_chat.md §7）。
        <Show when=move || picking.get()>
            <MemberPicker
                title="メンバーを選択"
                kinds=vec![
                    PrincipalKind::Organization,
                    PrincipalKind::Department,
                    PrincipalKind::User,
                ]
                scope=PickerScope::Own { allow_cross: true }
                on_cancel=Callback::new(move |()| picking.set(false))
                on_confirm=Callback::new(move |chosen: Vec<Selection>| {
                    picked
                        .update(|held| {
                            for selection in chosen {
                                if !held.iter().any(|kept| kept.id == selection.id) {
                                    held.push(selection);
                                }
                            }
                        });
                    picking.set(false);
                })
            />
        </Show>
    }
}

/// The wire word for a principal kind, matching what the server parses.
pub fn kind_word(kind: PrincipalKind) -> &'static str {
    match kind {
        PrincipalKind::Organization => "organization",
        PrincipalKind::Department => "department",
        PrincipalKind::User => "user",
    }
}

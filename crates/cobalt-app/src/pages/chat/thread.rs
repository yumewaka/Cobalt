//! スレッド（S-06-3）とスペース内検索（S-06-4）.
//!
//! Both open as the right-hand pane beside the conversation rather than
//! replacing it, so the reader keeps their place in the main flow.

use leptos::prelude::*;

use crate::components::{EmptyState, ErrorState, ListSkeleton};
use crate::pages::admin::readable;
use crate::pages::chat::composer::Composer;
use crate::pages::chat::conversation::MessageRow;
use crate::pages::chat::{use_chat_state, SidePane};
use crate::server_fns::chat::{get_thread, search_in_space};

/// The replies to one message (S-06-3).
#[component]
pub fn ThreadPane(#[prop(into)] message_id: String) -> impl IntoView {
    let chat = use_chat_state();
    let id = StoredValue::new(message_id);
    let thread = Resource::new(
        move || (id.get_value(), chat.revision.get()),
        |(id, _)| async move { get_thread(id).await },
    );

    view! {
        <aside class="chat-side" aria-label="スレッド">
            <header class="main-header">
                <h2>"スレッド"</h2>
                <button
                    class="btn btn-text"
                    title="閉じる"
                    on:click=move |_| chat.side.set(SidePane::None)
                >
                    "✕"
                </button>
            </header>

            <Suspense fallback=|| view! { <ListSkeleton rows=4 /> }>
                // 読み込み中に捨てられても落ちないよう `.get()` で読む
                // （`conversation.rs` の同じ箇所を参照）。
                {move || thread.get().map(|loaded| match loaded {
                        Ok(view) => {
                            let parent_id = view.parent.id.clone();
                            let space_id = view.space_id.clone();
                            view! {
                                <ul class="plain-list">
                                    <MessageRow message=view.parent.clone() />
                                    {view
                                        .replies
                                        .clone()
                                        .into_iter()
                                        .map(|reply| view! { <MessageRow message=reply /> })
                                        .collect_view()}
                                </ul>
                                <Composer space_id=space_id parent_id=parent_id />
                            }
                                .into_any()
                        }
                        Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                })}
            </Suspense>
        </aside>
    }
}

/// Search inside the open space (S-06-4).
#[component]
pub fn SearchPane(#[prop(into)] space_id: String) -> impl IntoView {
    let chat = use_chat_state();
    let id = StoredValue::new(space_id);
    let query = RwSignal::new(String::new());
    // Only a pressed search reaches the server, so typing does not scan the
    // conversation on every keystroke.
    let submitted = RwSignal::new(String::new());

    let hits = Resource::new(
        move || (id.get_value(), submitted.get()),
        |(space, query): (String, String)| async move {
            if query.trim().is_empty() {
                return Ok(Vec::new());
            }
            search_in_space(space, query).await
        },
    );

    view! {
        <aside class="chat-side" aria-label="スペース内検索">
            <header class="main-header">
                <h2>"スペース内を検索"</h2>
                <button
                    class="btn btn-text"
                    title="閉じる"
                    on:click=move |_| chat.side.set(SidePane::None)
                >
                    "✕"
                </button>
            </header>

            <div class="field">
                <input
                    class="input"
                    type="search"
                    placeholder="本文・送信者・添付名"
                    aria-label="検索語"
                    prop:value=move || query.get()
                    on:input=move |event| query.set(event_target_value(&event))
                    on:keydown=move |event: leptos::ev::KeyboardEvent| {
                        if crate::components::key_of(&event) == "Enter" {
                            submitted.set(query.get_untracked());
                        }
                    }
                />
                <button
                    class="btn btn-secondary"
                    on:click=move |_| submitted.set(query.get_untracked())
                >
                    "検索"
                </button>
            </div>

            <Suspense fallback=|| view! { <ListSkeleton rows=4 /> }>
                // 同上。
                {move || hits.get().map(|loaded| match loaded {
                        Ok(found) if found.is_empty() => {
                            view! { <EmptyState message=cobalt_core::messages::NO_MATCH /> }
                                .into_any()
                        }
                        Ok(found) => {
                            view! {
                                <ul class="plain-list">
                                    {found
                                        .into_iter()
                                        .map(|hit| {
                                            let id = hit.id.clone();
                                            view! {
                                                <li>
                                                    <button
                                                        class="btn btn-text"
                                                        // 該当メッセージのスレッドを開いて示す
                                                        // （E-06-18 の「たどり着ける」に相当）。
                                                        on:click=move |_| {
                                                            chat.side.set(SidePane::Thread(id.clone()))
                                                        }
                                                    >
                                                        <span class="message-author">
                                                            {hit.author_name.clone()}
                                                        </span>
                                                        " "
                                                        <span class="caption">
                                                            {hit.sent_label.clone()}
                                                        </span>
                                                        <br />
                                                        {hit.excerpt.clone()}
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
                })}
            </Suspense>
        </aside>
    }
}

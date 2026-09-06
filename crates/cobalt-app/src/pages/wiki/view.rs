//! 閲覧（S-11-2）.
//!
//! The body arrives as Markdown and is rendered here, through
//! `cobalt_core::markdown::to_safe_html` — the same layer the chat messages go
//! through, which drops raw HTML and allows only `http`, `https`, `mailto` and
//! relative links. Nothing else in this module may put a string into
//! `inner_html`.

use leptos::prelude::*;

use crate::components::{ConfirmDialog, ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::pages::wiki::{readable_time, use_wiki_state, Viewing};
use crate::server_fns::views::WikiDetail;
use crate::server_fns::wiki::{delete_wiki_page, get_wiki_page};

/// S-11-2.
#[component]
pub fn WikiReader(page_id: String) -> impl IntoView {
    let wiki = use_wiki_state();
    let held = StoredValue::new(page_id);

    let page = Resource::new(
        move || (held.get_value(), wiki.revision.get()),
        |(id, _)| async move { get_wiki_page(id).await },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=8 /> }>
            {move || page.get().map(|__loaded| {
                match __loaded {
                    Ok(loaded) => view! { <Body page=loaded /> }.into_any(),
                    // 参照できないものは、存在の有無も含めて同じ断り方になる。
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// The page as it reads.
#[component]
fn Body(page: WikiDetail) -> impl IntoView {
    let wiki = use_wiki_state();
    let toasts = expect_context::<Toasts>();
    let id = StoredValue::new(page.page_id.clone());
    let confirming = RwSignal::new(false);
    let title = StoredValue::new(page.title.clone());

    // 生HTMLを捨てる層を必ず通す。ここを迂回した文字列を渡さないこと。
    let rendered = cobalt_core::markdown::to_safe_html(&page.body);
    let empty = page.body.trim().is_empty();

    let remove = move |_| {
        confirming.set(false);
        leptos::task::spawn_local(async move {
            match delete_wiki_page(id.get_value()).await {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::DELETED);
                    wiki.viewing.set(Viewing::Nothing);
                    wiki.refresh();
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <article class="wiki-page">
            <header class="main-header">
                <h2>{page.title.clone()}</h2>
                <Show when=move || page.editable>
                    <button
                        class="btn btn-secondary"
                        on:click=move |_| wiki.viewing.set(Viewing::Writing(id.get_value()))
                    >
                        "編集"
                    </button>
                </Show>
                // 公開設定と削除は作成者のみ（C-11-07・E-11-19）。
                <Show when=move || page.administrable>
                    <button
                        class="btn btn-icon"
                        title="公開設定"
                        on:click=move |_| wiki.configuring.set(Some(id.get_value()))
                    >
                        <span aria-hidden="true">"⚙"</span>
                    </button>
                    <button class="btn btn-danger" on:click=move |_| confirming.set(true)>
                        "削除"
                    </button>
                </Show>
            </header>

            <p class="wiki-meta">
                <span class="wiki-scope">
                    {if page.status == "published" { "🌐 " } else { "🔒 " }}
                    {page.scope_label.clone()}
                </span>
                <span class="caption muted">
                    "作成: " {page.author_name.clone()}
                    " / 更新: " {readable_time(&page.updated_at)}
                    " (" {page.updated_by.clone()} ")"
                </span>
            </p>

            <Show
                when=move || !empty
                fallback=|| view! { <p class="muted">"本文がまだありません"</p> }
            >
                <div class="wiki-body markdown" inner_html=rendered.clone()></div>
            </Show>
        </article>

        <Show when=move || confirming.get()>
            <ConfirmDialog
                title="Wiki を削除します"
                target=title.get_value()
                confirm_label="削除する"
                on_confirm=Callback::new(move |()| remove(()))
                on_cancel=Callback::new(move |()| confirming.set(false))
            >
                <p>"他の Wiki からのリンクは、リンク切れとして扱われます。"</p>
            </ConfirmDialog>
        </Show>
    }
}

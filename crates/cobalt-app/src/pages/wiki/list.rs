//! Wiki一覧（S-11-1）と画面全体の組み立て.

use leptos::prelude::*;

use crate::components::{ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::pages::wiki::editor::WikiEditor;
use crate::pages::wiki::publication::PublicationDialog;
use crate::pages::wiki::view::WikiReader;
use crate::pages::wiki::{matches_query, use_wiki_state, Viewing, FILTERS};
use crate::server_fns::views::WikiRow;
use crate::server_fns::wiki::{create_wiki_page, get_wiki_pages};

/// S-11.
#[component]
pub fn WikiPage() -> impl IntoView {
    let wiki = use_wiki_state();

    view! {
        <aside class="pane-list">
            <WikiList />
        </aside>
        <main class="pane-main">
            {move || match wiki.viewing.get() {
                Viewing::Nothing => {
                    view! {
                        <p class="muted wiki-unselected">"左の一覧から Wiki を選択してください"</p>
                    }
                        .into_any()
                }
                Viewing::Reading(id) => view! { <WikiReader page_id=id /> }.into_any(),
                Viewing::Writing(id) => view! { <WikiEditor page_id=id /> }.into_any(),
            }}
        </main>

        <Show when=move || wiki.configuring.get().is_some()>
            {move || {
                wiki.configuring
                    .get()
                    .map(|id| view! { <PublicationDialog page_id=id /> })
            }}
        </Show>
    }
}

/// The list itself (C-11-01).
#[component]
fn WikiList() -> impl IntoView {
    let wiki = use_wiki_state();
    let toasts = expect_context::<Toasts>();
    let creating = RwSignal::new(false);

    let pages = Resource::new(
        move || (wiki.filter.get().word().to_string(), wiki.revision.get()),
        |(filter, _)| async move { get_wiki_pages(filter).await },
    );

    // 新規は非公開で作り、そのまま編集へ入る（E-11-01）。
    let create = move |_| {
        creating.set(true);
        leptos::task::spawn_local(async move {
            match create_wiki_page("無題の Wiki".to_string()).await {
                Ok(id) => {
                    wiki.viewing.set(Viewing::Writing(id));
                    wiki.refresh();
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
            creating.set(false);
        });
    };

    view! {
        <div class="pane-header wiki-filters">
            <input
                class="input"
                placeholder="🔍 絞り込み"
                aria-label="表題で絞り込む"
                prop:value=move || wiki.query.get()
                on:input=move |event| wiki.query.set(event_target_value(&event))
            />
            <select
                class="input"
                aria-label="表示する Wiki"
                on:change=move |event| {
                    let word = event_target_value(&event);
                    if let Some(found) = FILTERS.into_iter().find(|f| f.word() == word) {
                        wiki.filter.set(found);
                    }
                }
            >
                {FILTERS
                    .into_iter()
                    .map(|filter| {
                        view! {
                            <option
                                value=filter.word()
                                selected=move || wiki.filter.get() == filter
                            >
                                {filter.label()}
                            </option>
                        }
                    })
                    .collect_view()}
            </select>
        </div>

        <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
            {move || pages.get().map(|__loaded| {
                match __loaded {
                    Ok(rows) => view! { <Rows rows=rows /> }.into_any(),
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>

        <div class="pane-footer">
            <button
                class="btn btn-secondary btn-block"
                prop:disabled=move || creating.get()
                on:click=create
            >
                "＋ Wiki作成"
            </button>
        </div>
    }
}

/// The rows, after the typed filter has been applied.
#[component]
fn Rows(rows: Vec<WikiRow>) -> impl IntoView {
    let wiki = use_wiki_state();
    let held = StoredValue::new(rows);

    view! {
        {move || {
            let query = wiki.query.get();
            let shown: Vec<WikiRow> = held
                .get_value()
                .into_iter()
                .filter(|row| matches_query(&row.title, &query))
                .collect();
            if shown.is_empty() {
                // 絞り込みの結果が0件なのか、そもそも1件も無いのかを区別する。
                let message = if query.trim().is_empty() {
                    "表示できる Wiki がありません"
                } else {
                    cobalt_core::messages::NO_MATCH
                };
                return view! { <p class="muted wiki-empty">{message}</p> }.into_any();
            }
            view! {
                <ul class="plain-list wiki-list">
                    {shown
                        .into_iter()
                        .map(|row| {
                            let id = StoredValue::new(row.page_id.clone());
                            let chosen = {
                                let page_id = row.page_id.clone();
                                move || wiki.viewing.get() == Viewing::Reading(page_id.clone())
                            };
                            view! {
                                <li>
                                    <button
                                        class="btn btn-text wiki-row"
                                        class:selected=chosen
                                        on:click=move |_| {
                                            wiki.viewing.set(Viewing::Reading(id.get_value()))
                                        }
                                    >
                                        // 非公開は🔒、公開は📄（C-11-01）。
                                        <span aria-hidden="true">
                                            {if row.status == "published" { "📄" } else { "🔒" }}
                                        </span>
                                        " "
                                        {row.title.clone()}
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()}
                </ul>
            }
                .into_any()
        }}
    }
}

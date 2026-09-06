//! 編集（S-11-3）.
//!
//! The clash rule of E-11-07 is what shapes this screen. The editor holds the
//! `body_updated_at` it started from and sends it back with the save; if
//! somebody else saved in between, the server refuses and the person is asked
//! what to do rather than having their work silently overwritten — or silently
//! overwriting somebody else's.

use leptos::prelude::*;

use crate::components::{
    ChosenNode, ErrorState, ListSkeleton, Modal, NodeChoice, NodePicker, Toasts,
};
use crate::pages::admin::readable;
use crate::pages::wiki::{use_wiki_state, Viewing};
use crate::server_fns::views::WikiDetail;
use crate::server_fns::wiki::{get_wiki_page, get_wiki_pages, save_wiki_body};

/// S-11-3.
#[component]
pub fn WikiEditor(page_id: String) -> impl IntoView {
    let held = StoredValue::new(page_id);
    let page = Resource::new(
        move || held.get_value(),
        |id| async move { get_wiki_page(id).await },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=8 /> }>
            {move || page.get().map(|__loaded| {
                match __loaded {
                    Ok(loaded) => view! { <Form page=loaded /> }.into_any(),
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// Which link the insert button is asking about (C-11-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Inserting {
    /// Choosing a file from the storage tree (E-11-08).
    File,
    /// Choosing another wiki page (E-11-09).
    Wiki,
    /// Typing an external address (E-11-10).
    Url,
}

/// The editor proper.
#[component]
fn Form(page: WikiDetail) -> impl IntoView {
    let wiki = use_wiki_state();
    let toasts = expect_context::<Toasts>();
    let id = StoredValue::new(page.page_id.clone());

    let title = RwSignal::new(page.title.clone());
    let body = RwSignal::new(page.body.clone());
    // 開いたときの版。保存のたびに新しいものへ持ち直す。
    let seen_at = RwSignal::new(page.body_updated_at.clone());
    let previewing = RwSignal::new(false);
    let saving = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let inserting = RwSignal::new(None::<Inserting>);
    // 競合が出たときだけ立てる（E-11-07）。
    let clashed = RwSignal::new(false);

    let store = move |overwrite: bool| {
        saving.set(true);
        error.set(None);
        clashed.set(false);
        leptos::task::spawn_local(async move {
            let outcome = save_wiki_body(
                id.get_value(),
                title.get_untracked(),
                body.get_untracked(),
                seen_at.get_untracked(),
                overwrite,
            )
            .await;
            match outcome {
                Ok(stamp) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    seen_at.set(stamp);
                    wiki.refresh();
                    wiki.viewing.set(Viewing::Reading(id.get_value()));
                }
                Err(failure) => {
                    let message = readable(&failure);
                    if message.contains(cobalt_core::messages::WIKI_CONFLICT) {
                        clashed.set(true);
                    } else {
                        error.set(Some(message));
                    }
                }
            }
            saving.set(false);
        });
    };

    // 挿入は、いまの本文の末尾に足す。差し込み位置を取るには
    // textarea の選択位置が要り、そこまでは仕様が求めていない。
    let append = move |snippet: String| {
        body.update(|held| {
            if !held.is_empty() && !held.ends_with('\n') {
                held.push('\n');
            }
            held.push_str(&snippet);
            held.push('\n');
        });
        inserting.set(None);
    };

    view! {
        <section class="wiki-editor">
            <header class="main-header">
                <input
                    class="input wiki-title-input"
                    aria-label="表題"
                    maxlength="200"
                    prop:value=move || title.get()
                    on:input=move |event| title.set(event_target_value(&event))
                />
                <button
                    class="btn btn-secondary"
                    on:click=move |_| wiki.viewing.set(Viewing::Reading(id.get_value()))
                >
                    "キャンセル"
                </button>
                <button
                    class="btn btn-primary"
                    prop:disabled=move || saving.get()
                    on:click=move |_| store(false)
                >
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
            </header>

            <div class="view-tabs">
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
                <div class="insert-links">
                    <button
                        class="btn btn-text"
                        on:click=move |_| inserting.set(Some(Inserting::File))
                    >
                        "📎 ファイル"
                    </button>
                    <button
                        class="btn btn-text"
                        on:click=move |_| inserting.set(Some(Inserting::Wiki))
                    >
                        "📖 別の Wiki"
                    </button>
                    <button
                        class="btn btn-text"
                        on:click=move |_| inserting.set(Some(Inserting::Url))
                    >
                        "🔗 外部URL"
                    </button>
                </div>
            </div>

            <Show
                when=move || previewing.get()
                fallback=move || {
                    view! {
                        <textarea
                            class="input wiki-textarea"
                            aria-label="本文（Markdown）"
                            prop:value=move || body.get()
                            on:input=move |event| body.set(event_target_value(&event))
                        ></textarea>
                    }
                }
            >
                // プレビューも同じ無害化を通す。編集中の文字列だからといって
                // 素の HTML を差し込まない。
                <div
                    class="wiki-body markdown wiki-preview"
                    inner_html=move || cobalt_core::markdown::to_safe_html(&body.get())
                ></div>
            </Show>

            <Show when=move || error.get().is_some()>
                <p class="alert alert-error">{move || error.get()}</p>
            </Show>
        </section>

        // --- リンクの挿入 ---
        <Show when=move || inserting.get() == Some(Inserting::File)>
            <NodePicker
                title="挿入するファイルを選択"
                choice=NodeChoice::File
                on_cancel=Callback::new(move |()| inserting.set(None))
                on_confirm=Callback::new(move |chosen: ChosenNode| {
                    append(format!("[{}](/storage?node={})", chosen.name, chosen.id));
                })
            />
        </Show>
        <Show when=move || inserting.get() == Some(Inserting::Wiki)>
            <WikiLinkPicker
                on_cancel=Callback::new(move |()| inserting.set(None))
                on_confirm=Callback::new(move |title: String| {
                    // 仕様の書式に合わせる（§1 の「関連: [[リリース手順]]」）。
                    append(format!("[[{title}]]"));
                })
            />
        </Show>
        <Show when=move || inserting.get() == Some(Inserting::Url)>
            <UrlDialog
                on_cancel=Callback::new(move |()| inserting.set(None))
                on_confirm=Callback::new(move |(label, url): (String, String)| {
                    append(format!("[{label}]({url})"));
                })
            />
        </Show>

        // --- 編集競合（E-11-07） ---
        <Show when=move || clashed.get()>
            <Modal
                title="他のユーザーが先に保存しました"
                on_close=Callback::new(move |()| clashed.set(false))
            >
                <p>{cobalt_core::messages::WIKI_CONFLICT}</p>
                <p class="caption muted">
                    "上書きすると、相手の変更は失われます。破棄すると、あなたの変更が失われます。"
                </p>
                <div class="dialog-actions">
                    <button class="btn btn-secondary" on:click=move |_| clashed.set(false)>
                        "編集を続ける"
                    </button>
                    <button
                        class="btn btn-secondary"
                        on:click=move |_| {
                            clashed.set(false);
                            wiki.refresh();
                            wiki.viewing.set(Viewing::Reading(id.get_value()));
                        }
                    >
                        "破棄して再読込"
                    </button>
                    <button class="btn btn-danger" on:click=move |_| store(true)>
                        "上書き保存"
                    </button>
                </div>
            </Modal>
        </Show>
    }
}

/// Choose another wiki page to link to (E-11-09).
#[component]
fn WikiLinkPicker(on_confirm: Callback<String>, on_cancel: Callback<()>) -> impl IntoView {
    // 参照できるものしか出ない。サーバが絞っている。
    let pages = Resource::new(
        || (),
        |()| async move { get_wiki_pages("all".into()).await },
    );

    view! {
        <Modal title="リンクする Wiki を選択" on_close=on_cancel>
            <Suspense fallback=|| view! { <ListSkeleton rows=5 /> }>
                {move || pages.get().map(|__loaded| {
                    match __loaded {
                        Ok(rows) if rows.is_empty() => {
                            view! { <p class="muted">"リンクできる Wiki がありません"</p> }
                                .into_any()
                        }
                        Ok(rows) => {
                            view! {
                                <ul class="plain-list">
                                    {rows
                                        .into_iter()
                                        .map(|row| {
                                            let title = StoredValue::new(row.title.clone());
                                            view! {
                                                <li>
                                                    <button
                                                        class="btn btn-text"
                                                        on:click=move |_| {
                                                            on_confirm.run(title.get_value())
                                                        }
                                                    >
                                                        {row.title.clone()}
                                                    </button>
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            }
                                .into_any()
                        }
                        Err(error) => {
                            view! { <ErrorState message=readable(&error) /> }.into_any()
                        }
                    }
                })}
            </Suspense>
        </Modal>
    }
}

/// Type an external address (E-11-10).
#[component]
fn UrlDialog(on_confirm: Callback<(String, String)>, on_cancel: Callback<()>) -> impl IntoView {
    let label = RwSignal::new(String::new());
    let url = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);

    let confirm = move |_| {
        // 綴りはここでも見る。javascript: を本文へ入れさせない。
        match cobalt_core::validation::validate_external_url("url", &url.get_untracked()) {
            Ok(checked) => {
                let shown = label.get_untracked();
                let shown = if shown.trim().is_empty() {
                    checked.clone()
                } else {
                    shown
                };
                on_confirm.run((shown, checked));
            }
            Err(_) => error.set(Some(cobalt_core::messages::URL_SCHEME_INVALID.to_string())),
        }
    };

    view! {
        <Modal title="外部URLを挿入" on_close=on_cancel>
            <div class="field">
                <label class="field-label" for="link-url">"URL"</label>
                <input
                    id="link-url"
                    class="input"
                    placeholder="https://example.jp/"
                    prop:value=move || url.get()
                    on:input=move |event| url.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="link-label">"表示文言"</label>
                <input
                    id="link-label"
                    class="input"
                    placeholder="省略すると URL をそのまま出します"
                    prop:value=move || label.get()
                    on:input=move |event| label.set(event_target_value(&event))
                />
            </div>
            <Show when=move || error.get().is_some()>
                <p class="field-error">{move || error.get()}</p>
            </Show>
            <div class="dialog-actions">
                <button class="btn btn-secondary" on:click=move |_| on_cancel.run(())>
                    "キャンセル"
                </button>
                <button class="btn btn-primary" on:click=confirm>"挿入"</button>
            </div>
        </Modal>
    }
}

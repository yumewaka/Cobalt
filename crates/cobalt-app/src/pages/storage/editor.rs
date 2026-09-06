//! テキスト編集（S-07-3）.
//!
//! The editor is opened with the file's fingerprint and hands it back on save.
//! If someone else saved first the fingerprint no longer matches, and the
//! reader is told plainly what overwriting would cost rather than having their
//! colleague's work vanish (E-07-13).

use leptos::prelude::*;

use crate::components::{ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::storage::{read_text_file, save_text_file};
use crate::server_fns::views::TextFileView;

/// The editor, filling pane 3.
#[component]
pub fn TextEditor(
    /// The file being edited, or nothing when the listing has the pane.
    node_id: Signal<Option<String>>,
    /// Leaves the editor and returns to the listing.
    on_close: Callback<()>,
    /// Bumped after a save, so the listing shows the new size and time.
    revision: RwSignal<u32>,
) -> impl IntoView {
    let file = Resource::new(
        move || node_id.get(),
        |id| async move {
            match id {
                Some(id) => read_text_file(id).await.map(Some),
                None => Ok(None),
            }
        },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
            {move || file.get().map(|__loaded| {
                match __loaded {
                    Ok(None) => ().into_any(),
                    Ok(Some(file)) => {
                        view! { <Editing file=file on_close=on_close revision=revision /> }
                            .into_any()
                    }
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// The editor with the file loaded.
#[component]
fn Editing(file: TextFileView, on_close: Callback<()>, revision: RwSignal<u32>) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let content = RwSignal::new(file.content.clone());
    // The fingerprint moves forward on every successful save, so a second save
    // from the same editor is not mistaken for a conflict.
    let known_hash = RwSignal::new(file.content_hash.clone());
    let conflict = RwSignal::new(false);
    let error = RwSignal::new(Option::<String>::None);
    let previewing = RwSignal::new(false);

    let id = StoredValue::new(file.id.clone());
    let is_markdown = file.is_markdown;

    let store = move |force: bool| {
        let node = id.get_value();
        let text = content.get_untracked();
        let expected = if force {
            String::new()
        } else {
            known_hash.get_untracked()
        };
        leptos::task::spawn_local(async move {
            match save_text_file(node, text, expected).await {
                Ok(hash) => {
                    known_hash.set(hash);
                    conflict.set(false);
                    error.set(None);
                    revision.update(|value| *value += 1);
                    toasts.success(cobalt_core::messages::SAVED);
                }
                Err(failure) => {
                    let message = readable(&failure);
                    if message.contains("他のユーザーによって更新されました") {
                        conflict.set(true);
                    } else {
                        error.set(Some(message));
                    }
                }
            }
        });
    };

    let reload = move |_| {
        // Throw away this editor's text and start again from what is stored.
        let node = id.get_value();
        leptos::task::spawn_local(async move {
            match read_text_file(node).await {
                Ok(fresh) => {
                    content.set(fresh.content);
                    known_hash.set(fresh.content_hash);
                    conflict.set(false);
                    error.set(None);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
        });
    };

    view! {
        <div style="display: flex; align-items: center; gap: var(--space-md)">
            <h1 class="pane-title" style="margin: 0; flex: 1">
                {file.name.clone()}
            </h1>
            <Show when=move || is_markdown>
                <button
                    class="btn btn-secondary"
                    on:click=move |_| previewing.update(|on| *on = !*on)
                >
                    {move || if previewing.get() { "編集" } else { "プレビュー" }}
                </button>
            </Show>
            <button class="btn btn-primary" on:click=move |_| store(false)>
                "保存"
            </button>
            <button class="btn btn-secondary" on:click=move |_| on_close.run(())>
                "閉じる"
            </button>
        </div>

        <Show when=move || error.get().is_some()>
            <p class="alert alert-error" role="alert">
                {move || error.get().unwrap_or_default()}
            </p>
        </Show>

        <Show when=move || conflict.get()>
            <div class="alert alert-warning" style="flex-direction: column; align-items: stretch">
                <p style="margin: 0">
                    "このファイルは他のユーザーによって更新されました。上書きすると相手の変更が失われます"
                </p>
                <div style="display: flex; gap: var(--space-sm); margin-top: var(--space-sm)">
                    <button class="btn btn-danger" on:click=move |_| store(true)>
                        "上書き保存"
                    </button>
                    <button class="btn btn-secondary" on:click=reload>
                        "破棄して再読込"
                    </button>
                </div>
            </div>
        </Show>

        <Show
            when=move || previewing.get()
            fallback=move || {
                view! {
                    <textarea
                        class="input editor"
                        aria-label="本文"
                        spellcheck="false"
                        prop:value=move || content.get()
                        on:input=move |event| content.set(event_target_value(&event))
                    ></textarea>
                }
            }
        >
            // 描画は cobalt-core が行い、原文中のHTMLは通さない
            // （05_non_functional §6.4）。安全性はそちらのテストで担保する。
            <div
                class="editor preview markdown"
                inner_html=move || cobalt_core::markdown::to_safe_html(&content.get())
            ></div>
        </Show>
    }
}

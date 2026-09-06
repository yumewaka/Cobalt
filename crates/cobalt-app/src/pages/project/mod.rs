//! プロジェクト管理（S-16）.
//!
//! The screen never decides who may see the rate. It draws what the server
//! sent, and the server leaves the field out for anyone who may not see it
//! (`design/08_authz.md` §12). So there is no `if can_see` around a value that
//! is already in hand — the value is simply not there.
//!
//! Both switches are drawn only for a manager, because only a manager is told
//! their state.

mod detail;
mod members;

use leptos::prelude::*;

use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::server_fns::projects::{create_project, list_projects};

use detail::ProjectDetail;

/// S-16.
#[component]
pub fn ProjectScreen() -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let revision = RwSignal::new(0_u32);
    let opened = RwSignal::new(None::<String>);
    let name = RwSignal::new(String::new());
    let creating = RwSignal::new(false);

    let projects = Resource::new(
        move || revision.get(),
        move |_| async move { list_projects().await },
    );

    let make = move |_| {
        creating.set(true);
        leptos::task::spawn_local(async move {
            match create_project(name.get_untracked()).await {
                Ok(id) => {
                    name.set(String::new());
                    revision.update(|value| *value += 1);
                    opened.set(Some(id));
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
            creating.set(false);
        });
    };

    // 名前にかかる絞り込み（他画面と同じ扱い）。
    let filter = RwSignal::new(String::new());

    view! {
        <div class="split-pane">
            <nav class="pane-list">
                <div class="pane-header">
                    <div class="field">
                        <label class="field-label" for="project-name">"プロジェクト名"</label>
                        <input
                            id="project-name"
                            class="input"
                            prop:value=move || name.get()
                            on:input=move |event| name.set(event_target_value(&event))
                        />
                        <button
                            class="btn btn-primary btn-small"
                            prop:disabled=move || creating.get()
                            on:click=make
                        >
                            {move || if creating.get() { "作成中…" } else { "＋作成" }}
                        </button>
                    </div>
                    <input
                        class="input"
                        type="search"
                        placeholder="🔍 絞り込み"
                        aria-label="プロジェクトの絞り込み"
                        prop:value=move || filter.get()
                        on:input=move |event| filter.set(event_target_value(&event))
                    />
                </div>

                <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
                    {move || projects.get().map(|loaded| match loaded {
                        Err(failure) => view! {
                            <p class="alert alert-error">{readable(&failure)}</p>
                        }.into_any(),
                        Ok(rows) if rows.is_empty() => view! {
                            <p class="muted">"参加しているプロジェクトはありません"</p>
                        }.into_any(),
                        Ok(rows) => view! {
                            <ul class="plain-list">
                                {rows.into_iter().filter(|row| {
                                    let word = filter.get().trim().to_lowercase();
                                    word.is_empty() || row.name.to_lowercase().contains(&word)
                                }).map(|row| {
                                    let id = row.project_id.clone();
                                    let chosen = row.project_id.clone();
                                    view! {
                                        <li class:selected=move || opened.get().as_deref() == Some(chosen.as_str())>
                                            <button
                                                class="link-button"
                                                on:click=move |_| opened.set(Some(id.clone()))
                                            >
                                                {row.name}
                                            </button>
                                            <span class="muted">
                                                {if row.is_manager { "👑" } else { "" }}
                                                " " {row.member_count} "人"
                                                {if row.ended { "・終了" } else { "" }}
                                            </span>
                                        </li>
                                    }
                                }).collect_view()}
                            </ul>
                        }.into_any(),
                    })}
                </Suspense>
            </nav>

            <section class="pane-main">
                <Show
                    when=move || opened.get().is_some()
                    fallback=|| view! {
                        <p class="muted">"プロジェクトを選んでください"</p>
                    }
                >
                    <ProjectDetail
                        project_id=opened.get().unwrap_or_default()
                        on_changed=Callback::new(move |()| revision.update(|value| *value += 1))
                        on_removed=Callback::new(move |()| {
                            opened.set(None);
                            revision.update(|value| *value += 1);
                        })
                    />
                </Show>
            </section>
        </div>
    }
}

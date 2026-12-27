//! 課題の発行と編集（S-17-3）.
//!
//! One form for both. A blank identifier means a new ticket, which is what the
//! server function already expects — two nearly identical forms would drift
//! apart the first time a field is added to one of them.

use leptos::prelude::*;

use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::server_fns::issues::{get_issue, save_issue};
use crate::server_fns::projects::get_project;
use crate::server_fns::views::IssueEdit;

/// S-17-3.
#[component]
pub fn IssueForm(
    project_id: String,
    /// `None` for a new ticket.
    issue_id: Option<String>,
    on_done: Callback<Option<String>>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let project = StoredValue::new(project_id.clone());
    let existing = StoredValue::new(issue_id.clone());

    let title = RwSignal::new(String::new());
    let body = RwSignal::new(String::new());
    let starts = RwSignal::new(String::new());
    let due = RwSignal::new(String::new());
    let finished = RwSignal::new(String::new());
    let primary = RwSignal::new(String::new());
    let assignees = RwSignal::new(Vec::<String>::new());
    let progress = RwSignal::new("0".to_string());
    let status = RwSignal::new("open".to_string());
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    // 担当の候補はプロジェクトの参加者だけ。外の人を並べても選べない。
    let candidates = Resource::new(
        move || project.get_value(),
        move |chosen| async move { get_project(chosen).await },
    );

    // 編集のときだけ、いまの内容を読み込む。
    let loaded = Resource::new(
        move || existing.get_value(),
        move |wanted| async move {
            match wanted {
                Some(id) => get_issue(id).await.map(Some),
                None => Ok(None),
            }
        },
    );
    Effect::new(move |_| {
        let Some(Ok(Some(view))) = loaded.get() else {
            return;
        };
        title.set(view.title);
        body.set(view.body);
        starts.set(view.starts_on);
        due.set(view.due_on);
        finished.set(view.finished_on);
        primary.set(view.primary_assignee_id);
        assignees.set(view.assignees.into_iter().map(|(id, _)| id).collect());
        progress.set(view.progress.to_string());
        status.set(view.status);
    });

    let submit = move |_| {
        saving.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            let outcome = save_issue(IssueEdit {
                issue_id: existing.get_value().unwrap_or_default(),
                project_id: project.get_value(),
                title: title.get_untracked(),
                body: body.get_untracked(),
                starts_on: starts.get_untracked(),
                due_on: due.get_untracked(),
                finished_on: finished.get_untracked(),
                primary_assignee: primary.get_untracked(),
                assignees: assignees.get_untracked().join(","),
                progress: progress.get_untracked(),
                status: status.get_untracked(),
            })
            .await;
            match outcome {
                Ok(id) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    on_done.run(Some(id));
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    view! {
        <section class="settings-form">
            <header class="main-header">
                <h2>{move || if existing.get_value().is_some() { "課題の編集" } else { "課題の発行" }}</h2>
            </header>

            <div class="field">
                <label class="field-label" for="i-title">"タイトル"</label>
                <input
                    id="i-title"
                    class="input"
                    prop:value=move || title.get()
                    on:input=move |event| title.set(event_target_value(&event))
                />
            </div>

            <div class="field">
                <label class="field-label" for="i-primary">"主担当"</label>
                // **「選択してください」を先頭に置く。** これが無いと、
                // ブラウザは先頭の候補を表示するのに `change` は起きず、
                // 埋まって見えるまま値は空で、保存時に弾かれる
                //（実機確認 2026-09-03）。
                <select
                    id="i-primary"
                    class="input"
                    on:change=move |event| primary.set(event_target_value(&event))
                >
                    <option value="" selected=move || primary.get().is_empty()>
                        "（選択してください）"
                    </option>
                    <Suspense fallback=|| ()>
                        {move || candidates.get().and_then(Result::ok).map(|view| {
                            let chosen = primary.get();
                            view.members.into_iter().map(|member| {
                                view! {
                                    <option
                                        value=member.user_id.clone()
                                        selected=chosen == member.user_id
                                    >{member.name}</option>
                                }
                            }).collect_view()
                        })}
                    </Suspense>
                </select>
            </div>

            <div class="field">
                <label class="field-label">"担当者"</label>
                <Suspense fallback=|| ()>
                    {move || candidates.get().and_then(Result::ok).map(|view| {
                        view.members.into_iter().map(|member| {
                            let user = member.user_id.clone();
                            let held = assignees.get().contains(&user);
                            let toggled = user.clone();
                            view! {
                                <label class="field-check">
                                    <input
                                        type="checkbox"
                                        prop:checked=held
                                        on:change=move |_| assignees.update(|list| {
                                            if let Some(at) = list.iter().position(|held| held == &toggled) {
                                                list.remove(at);
                                            } else {
                                                list.push(toggled.clone());
                                            }
                                        })
                                    />
                                    " " {member.name}
                                </label>
                            }
                        }).collect_view()
                    })}
                </Suspense>
            </div>

            <div class="field">
                <label class="field-label" for="i-starts">"開始日"</label>
                <input
                    id="i-starts"
                    class="input input-narrow"
                    type="date"
                    prop:value=move || starts.get()
                    on:input=move |event| starts.set(event_target_value(&event))
                />
                " 期限 "
                <input
                    class="input input-narrow"
                    type="date"
                    prop:value=move || due.get()
                    on:input=move |event| due.set(event_target_value(&event))
                />
                " 終了日 "
                <input
                    class="input input-narrow"
                    type="date"
                    prop:value=move || finished.get()
                    on:input=move |event| finished.set(event_target_value(&event))
                />
            </div>

            <div class="field">
                <label class="field-label" for="i-status">"状態"</label>
                <select
                    id="i-status"
                    class="input input-narrow"
                    on:change=move |event| status.set(event_target_value(&event))
                >
                    // 選択は閉包で読む。部品本体で `.get()` すると追跡外の読み取りに
                    // なり、開くたびに警告が4件出ていた（実機 2026-12-27）。
                    {["open", "in_progress", "resolved", "closed"].into_iter().map(|word| {
                        view! {
                            <option value=word selected=move || status.get() == word>
                                {match word {
                                    "in_progress" => "対応中",
                                    "resolved" => "解決済",
                                    "closed" => "終了",
                                    _ => "未着手",
                                }}
                            </option>
                        }
                    }).collect_view()}
                </select>
                " 進捗 "
                <input
                    class="input input-narrow"
                    type="number"
                    min="0"
                    max="100"
                    prop:value=move || progress.get()
                    on:input=move |event| progress.set(event_target_value(&event))
                />
                " %"
            </div>

            <div class="field">
                <label class="field-label" for="i-body">"内容"</label>
                <textarea
                    id="i-body"
                    class="input"
                    rows="8"
                    prop:value=move || body.get()
                    on:input=move |event| body.set(event_target_value(&event))
                ></textarea>
            </div>

            <Show when=move || error.get().is_some()>
                <p class="alert alert-error">{move || error.get()}</p>
            </Show>
            <div class="dialog-actions">
                <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=submit>
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
                <button class="btn btn-secondary" on:click=move |_| on_done.run(None)>"取消"</button>
            </div>
        </section>
    }
}

//! 課題管理（S-17）.
//!
//! Everything here is gated by the project, not by the ticket
//! (`design/08_authz.md` §13). So the screen picks a project first and the
//! issues follow; a person who takes part in none sees the invitation to pick
//! one rather than an empty list of tickets.

mod form;

use leptos::prelude::*;

use crate::components::upload::post_chosen;
use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::server_fns::issues::{delete_issue, get_issue, list_issues};
use crate::server_fns::projects::list_projects;

use form::IssueForm;

/// S-17.
#[component]
pub fn IssueScreen() -> impl IntoView {
    let revision = RwSignal::new(0_u32);
    let project = RwSignal::new(None::<String>);
    let opened = RwSignal::new(None::<String>);
    let editing = RwSignal::new(false);
    let mine_only = RwSignal::new(false);

    let projects = Resource::new(|| (), |()| async move { list_projects().await });

    // 最初のプロジェクトを既定で開く。選ばせるだけの一手間を省く。
    Effect::new(move |_| {
        if project.get_untracked().is_some() {
            return;
        }
        if let Some(Ok(rows)) = projects.get() {
            if let Some(first) = rows.first() {
                project.set(Some(first.project_id.clone()));
            }
        }
    });

    let issues = Resource::new(
        move || (project.get(), revision.get()),
        move |(chosen, _)| async move {
            match chosen {
                Some(id) => list_issues(id).await,
                None => Ok(Vec::new()),
            }
        },
    );

    // 題名・担当・状態にかかる絞り込み（他画面と同じ扱い）。
    let filter = RwSignal::new(String::new());

    view! {
        // **一度に1枚。** 一覧は桁の多い表なので幅がいる。開いたら
        // 入れ替える——Web会議と同じ形（実機確認 2026-09-05）。
        <Show
            when=move || opened.get().is_some() || editing.get()
            fallback=move || {
                view! {
                    <section class="issue-screen">
                        <header class="main-header">
                            <h2>"課題"</h2>
                        </header>

                        <div class="field">
                            <label class="field-label" for="issue-project">"プロジェクト"</label>
                            <select
                                id="issue-project"
                                class="input input-wide"
                                on:change=move |event| {
                                    opened.set(None);
                                    project.set(Some(event_target_value(&event)));
                                }
                            >
                                <Suspense fallback=|| ()>
                                    {move || projects.get().and_then(Result::ok).map(|rows| {
                                        rows.into_iter().map(|row| {
                                            let chosen = project.get();
                                            view! {
                                                <option
                                                    value=row.project_id.clone()
                                                    selected=chosen.as_deref()
                                                        == Some(row.project_id.as_str())
                                                >{row.name}</option>
                                            }
                                        }).collect_view()
                                    })}
                                </Suspense>
                            </select>
                            <input
                                class="input input-wide"
                                type="search"
                                placeholder="🔍 絞り込み"
                                aria-label="課題の絞り込み"
                                prop:value=move || filter.get()
                                on:input=move |event| filter.set(event_target_value(&event))
                            />
                            <label class="checkbox">
                                <input
                                    type="checkbox"
                                    prop:checked=move || mine_only.get()
                                    on:change=move |event| {
                                        mine_only.set(event_target_checked(&event))
                                    }
                                />
                                " 自分の担当のみ"
                            </label>
                            <button
                                class="btn btn-primary btn-small"
                                prop:disabled=move || project.get().is_none()
                                on:click=move |_| {
                                    opened.set(None);
                                    editing.set(true);
                                }
                            >"＋発行"</button>
                        </div>

                        <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
                            {move || issues.get().map(|loaded| match loaded {
                                Err(failure) => view! {
                                    <p class="alert alert-error">{readable(&failure)}</p>
                                }.into_any(),
                                Ok(rows) => {
                                    let word = filter.get().trim().to_lowercase();
                                    let shown: Vec<_> = rows
                                        .into_iter()
                                        .filter(|row| !mine_only.get() || row.mine)
                                        .filter(|row| {
                                            word.is_empty()
                                                || row.title.to_lowercase().contains(&word)
                                                || row
                                                    .primary_assignee
                                                    .to_lowercase()
                                                    .contains(&word)
                                        })
                                        .collect();
                                    if shown.is_empty() {
                                        return view! {
                                            <p class="muted">"該当する課題はありません"</p>
                                        }.into_any();
                                    }
                                    view! {
                                        <table class="data-table">
                                            <thead>
                                                <tr>
                                                    <th class="cell-wrap">"題名"</th>
                                                    <th>"状態"</th>
                                                    <th>"主担当"</th>
                                                    <th>"期限"</th>
                                                    <th>"進捗"</th>
                                                </tr>
                                            </thead>
                                            <tbody>
                                                {shown.into_iter().map(|row| {
                                                    let id = row.issue_id.clone();
                                                    let overdue = row.overdue;
                                                    view! {
                                                        <tr
                                                            class:overdue=overdue
                                                            on:click=move |_| {
                                                                editing.set(false);
                                                                opened.set(Some(id.clone()));
                                                            }
                                                        >
                                                            <td class="cell-wrap">
                                                                {if overdue { "⚠ " } else { "" }}
                                                                {row.title}
                                                            </td>
                                                            <td>{status_label(&row.status)}</td>
                                                            <td>{row.primary_assignee}</td>
                                                            <td>
                                                                {if row.due_on.is_empty() {
                                                                    "—".to_string()
                                                                } else {
                                                                    row.due_on.clone()
                                                                }}
                                                            </td>
                                                            <td>{format!("{}%", row.progress)}</td>
                                                        </tr>
                                                    }
                                                }).collect_view()}
                                            </tbody>
                                        </table>
                                    }.into_any()
                                }
                            })}
                        </Suspense>
                    </section>
                }
            }
        >
            <section class="issue-screen">
                <header class="main-header">
                    <button
                        class="btn btn-text"
                        on:click=move |_| {
                            editing.set(false);
                            opened.set(None);
                        }
                    >"← 一覧へ"</button>
                </header>
                <Show
                    when=move || editing.get()
                    fallback=move || view! {
                        <IssueDetail
                            issue_id=opened.get()
                            on_edit=Callback::new(move |()| editing.set(true))
                            on_removed=Callback::new(move |()| {
                                opened.set(None);
                                revision.update(|value| *value += 1);
                            })
                        />
                    }
                >
                    <IssueForm
                        project_id=project.get().unwrap_or_default()
                        issue_id=opened.get()
                        on_done=Callback::new(move |saved: Option<String>| {
                            editing.set(false);
                            if let Some(id) = saved {
                                opened.set(Some(id));
                                revision.update(|value| *value += 1);
                            }
                        })
                    />
                </Show>
            </section>
        </Show>
    }
}

/// S-17-2.
#[component]
fn IssueDetail(
    issue_id: Option<String>,
    on_edit: Callback<()>,
    on_removed: Callback<()>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let chosen = StoredValue::new(issue_id.clone());
    // 添付を足したら読み直す。
    let revision = RwSignal::new(0_u32);
    let issue = Resource::new(
        move || (issue_id.clone(), revision.get()),
        move |(wanted, _)| async move {
            match wanted {
                Some(id) => get_issue(id).await.map(Some),
                None => Ok(None),
            }
        },
    );

    // 添付（E-17-05）。選んだ端から上げ、済んだら票を読み直す。
    let uploading = RwSignal::new(false);
    let file_input = NodeRef::<leptos::html::Input>::new();
    let attach = move |_: leptos::ev::Event| {
        let Some(id) = chosen.get_value() else {
            return;
        };
        post_chosen(
            file_input,
            format!("/attachments/issue?issue={id}"),
            uploading,
            toasts,
            Callback::new(move |stored: Vec<(String, String)>| {
                toasts.success(format!("{} 件を添付しました", stored.len()));
                revision.update(|value| *value += 1);
            }),
        );
    };

    let remove = move |_| {
        let Some(id) = chosen.get_value() else {
            return;
        };
        leptos::task::spawn_local(async move {
            match delete_issue(id).await {
                Ok(()) => on_removed.run(()),
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
            {move || issue.get().map(|loaded| match loaded {
                Err(failure) => view! {
                    <p class="alert alert-error">{readable(&failure)}</p>
                }.into_any(),
                Ok(None) => view! {
                    <p class="muted">"課題を選んでください"</p>
                }.into_any(),
                Ok(Some(view)) => {
                    let can_delete = view.can_delete;
                    view! {
                        <header class="main-header">
                            <h2>{view.title.clone()}</h2>
                            <button
                                class="btn btn-secondary btn-small"
                                on:click=move |_| on_edit.run(())
                            >"編集"</button>
                            // 消せるかどうかはサーバの答えに従う。
                            <Show when=move || can_delete>
                                <button class="btn btn-danger btn-small" on:click=remove>
                                    "削除"
                                </button>
                            </Show>
                        </header>

                        <p class="muted">"プロジェクト：" {view.project_name.clone()}</p>
                        <p>
                            "状態：" {status_label(&view.status)}
                            "　進捗：" {view.progress} "%"
                        </p>
                        <p>
                            "主担当：" {view.primary_assignee.clone()}
                            {(!view.assignees.is_empty()).then(|| {
                                let names: Vec<String> = view
                                    .assignees
                                    .iter()
                                    .map(|(_, name)| name.clone())
                                    .collect();
                                format!("　担当者：{}", names.join("、"))
                            })}
                        </p>
                        <p>
                            "開始：" {blank_as_dash(&view.starts_on)}
                            "　期限：" {blank_as_dash(&view.due_on)}
                            {view.overdue.then_some(" ⚠超過")}
                            "　終了：" {blank_as_dash(&view.finished_on)}
                        </p>
                        <article class="markdown-body" inner_html=view.body_html.clone()></article>

                        // 添付（C-17-13）。課題に到達できる人なら誰でも読め、足せる。
                        <h3 class="section-heading">"添付"</h3>
                        <ul class="attachment-list">
                            {view.attachments.iter().map(|(id, name)| view! {
                                <li>
                                    <a
                                        href=format!("/attachments/issue/{id}")
                                        target="_blank"
                                        rel="noopener"
                                    >"📎 " {name.clone()}</a>
                                </li>
                            }).collect_view()}
                        </ul>
                        <label class="btn btn-secondary btn-small">
                            {move || if uploading.get() { "アップロード中…" } else { "ファイルを添付" }}
                            <input
                                type="file"
                                multiple
                                style="display: none"
                                node_ref=file_input
                                on:change=attach
                            />
                        </label>
                    }.into_any()
                }
            })}
        </Suspense>
    }
}

/// 状態の表示名.
fn status_label(status: &str) -> &'static str {
    match status {
        "in_progress" => "対応中",
        "resolved" => "解決済",
        "closed" => "終了",
        _ => "未着手",
    }
}

/// 空欄は「—」で埋める。空白のままだと項目が抜けたように見える。
fn blank_as_dash(value: &str) -> String {
    if value.is_empty() {
        "—".to_string()
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_reads_in_japanese() {
        assert_eq!(status_label("open"), "未着手");
        assert_eq!(status_label("in_progress"), "対応中");
        assert_eq!(status_label("resolved"), "解決済");
        assert_eq!(status_label("closed"), "終了");
        // 知らない語も未着手として読む。空白を出さない。
        assert_eq!(status_label("知らない語"), "未着手");
    }

    #[test]
    fn an_empty_date_shows_a_dash() {
        assert_eq!(blank_as_dash(""), "—");
        assert_eq!(blank_as_dash("2026-08-18"), "2026-08-18");
    }
}

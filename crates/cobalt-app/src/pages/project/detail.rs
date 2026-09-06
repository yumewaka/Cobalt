//! プロジェクト詳細と編集（S-16-2・S-16-3）.
//!
//! The rate and the period are drawn only when the view says they may be. The
//! view is built per caller and leaves the field out otherwise, so there is
//! nothing here to accidentally reveal.

use leptos::prelude::*;

use crate::components::{ConfirmDialog, Toasts};
use crate::pages::admin::readable;
use crate::pages::project::members::MemberPanel;
use crate::server_fns::projects::{delete_project, get_project, save_project};
use crate::server_fns::views::ProjectDetailView;
use crate::server_fns::views::ProjectEdit;

/// S-16-2 / S-16-3.
#[component]
pub fn ProjectDetail(
    project_id: String,
    on_changed: Callback<()>,
    on_removed: Callback<()>,
) -> impl IntoView {
    let id = StoredValue::new(project_id);
    let revision = RwSignal::new(0_u32);
    let editing = RwSignal::new(false);
    let confirming = RwSignal::new(false);

    let project = Resource::new(
        move || (id.get_value(), revision.get()),
        move |(chosen, _)| async move { get_project(chosen).await },
    );

    let remove = move |()| {
        confirming.set(false);
        leptos::task::spawn_local(async move {
            match delete_project(id.get_value()).await {
                Ok(()) => on_removed.run(()),
                Err(failure) => expect_context::<Toasts>().error(readable(&failure)),
            }
        });
    };

    view! {
        <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
            {move || project.get().map(|loaded| match loaded {
                Err(failure) => view! {
                    <p class="alert alert-error">{readable(&failure)}</p>
                }.into_any(),
                Ok(view) if editing.get() => view! {
                    <EditForm
                        project=view
                        on_done=Callback::new(move |changed: bool| {
                            editing.set(false);
                            if changed {
                                revision.update(|value| *value += 1);
                                on_changed.run(());
                            }
                        })
                    />
                }.into_any(),
                Ok(view) => {
                    let is_manager = view.is_manager;
                    view! {
                        <header class="main-header">
                            <h2>{view.name.clone()}</h2>
                            <Show when=move || is_manager>
                                <button
                                    class="btn btn-secondary btn-small"
                                    on:click=move |_| editing.set(true)
                                >"編集"</button>
                                <button
                                    class="btn btn-danger btn-small"
                                    on:click=move |_| confirming.set(true)
                                >"削除"</button>
                            </Show>
                        </header>

                        <Show when={let has = !view.department.is_empty(); move || has}>
                            <p class="muted">"部署：" {view.department.clone()}</p>
                        </Show>

                        // 見せない相手には欄そのものを出さない。「非公開」と書いて
                        // 枠だけ見せると、値があること自体を伝えてしまう。
                        <Show when={let show = view.can_see_period; move || show}>
                            <p>
                                "期間："
                                {view.starts_on.clone().unwrap_or_else(|| "—".into())}
                                " 〜 "
                                {view.ends_on.clone().unwrap_or_else(|| "—".into())}
                            </p>
                        </Show>
                        <Show when={let show = view.can_see_rate; move || show}>
                            <p>
                                "月額単価："
                                {view.monthly_rate.map_or_else(
                                    || "—".to_string(),
                                    |yen| format!("{} 円", with_separators(yen)),
                                )}
                                <Show when={let open = view.disclose_rate; move || !open && is_manager}>
                                    <span class="muted">" 🔒メンバー非公開"</span>
                                </Show>
                            </p>
                        </Show>

                        <MemberPanel
                            project_id=view.project_id.clone()
                            members=view.members.clone()
                            is_manager=is_manager
                            on_changed=Callback::new(move |()| {
                                revision.update(|value| *value += 1);
                                on_changed.run(());
                            })
                        />
                    }.into_any()
                }
            })}
        </Suspense>

        <Show when=move || confirming.get()>
            <ConfirmDialog
                title="プロジェクトを削除します"
                target="プロジェクト"
                confirm_label="削除する"
                on_confirm=Callback::new(remove)
                on_cancel=Callback::new(move |()| confirming.set(false))
            >
                <p>"紐づく課題も参照できなくなります。"</p>
            </ConfirmDialog>
        </Show>
    }
}

/// S-16-3。マネージャーだけが到達する。
#[component]
fn EditForm(project: ProjectDetailView, on_done: Callback<bool>) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let id = StoredValue::new(project.project_id.clone());
    let name = RwSignal::new(project.name.clone());
    let rate = RwSignal::new(
        project
            .monthly_rate
            .map(|yen| yen.to_string())
            .unwrap_or_default(),
    );
    let starts = RwSignal::new(project.starts_on.clone().unwrap_or_default());
    let ends = RwSignal::new(project.ends_on.clone().unwrap_or_default());
    let open_rate = RwSignal::new(project.disclose_rate);
    let open_period = RwSignal::new(project.disclose_period);
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    let submit = move |_| {
        saving.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            let outcome = save_project(ProjectEdit {
                project_id: id.get_value(),
                name: name.get_untracked(),
                department_id: String::new(),
                monthly_rate: rate.get_untracked(),
                starts_on: starts.get_untracked(),
                ends_on: ends.get_untracked(),
                disclose_rate: open_rate.get_untracked(),
                disclose_period: open_period.get_untracked(),
            })
            .await;
            match outcome {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    on_done.run(true);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    view! {
        <section class="settings-form">
            <header class="main-header"><h2>"プロジェクトの編集"</h2></header>

            <div class="field">
                <label class="field-label" for="p-name">"プロジェクト名"</label>
                <input
                    id="p-name"
                    class="input"
                    prop:value=move || name.get()
                    on:input=move |event| name.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="p-rate">"月額単価"</label>
                <input
                    id="p-rate"
                    class="input input-narrow"
                    type="number"
                    min="0"
                    prop:value=move || rate.get()
                    on:input=move |event| rate.set(event_target_value(&event))
                />
                " 円"
            </div>
            <label class="field-check">
                <input
                    type="checkbox"
                    prop:checked=move || open_rate.get()
                    on:change=move |event| open_rate.set(event_target_checked(&event))
                />
                " 月額単価をメンバーに見せる"
            </label>

            <div class="field">
                <label class="field-label" for="p-from">"期間"</label>
                <input
                    id="p-from"
                    class="input input-narrow"
                    type="date"
                    prop:value=move || starts.get()
                    on:input=move |event| starts.set(event_target_value(&event))
                />
                " 〜 "
                <input
                    class="input input-narrow"
                    type="date"
                    prop:value=move || ends.get()
                    on:input=move |event| ends.set(event_target_value(&event))
                />
            </div>
            <label class="field-check">
                <input
                    type="checkbox"
                    prop:checked=move || open_period.get()
                    on:change=move |event| open_period.set(event_target_checked(&event))
                />
                " 期間をメンバーに見せる"
            </label>

            <Show when=move || error.get().is_some()>
                <p class="alert alert-error">{move || error.get()}</p>
            </Show>
            <div class="dialog-actions">
                <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=submit>
                    {move || if saving.get() { "保存中…" } else { "保存" }}
                </button>
                <button
                    class="btn btn-secondary"
                    on:click=move |_| on_done.run(false)
                >"取消"</button>
            </div>
        </section>
    }
}

/// 3桁ごとに区切る。金額は桁が読めないと意味を持たない。
fn with_separators(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::with_separators;

    #[test]
    fn a_figure_is_grouped_in_threes() {
        assert_eq!(with_separators(1_200_000), "1,200,000");
        assert_eq!(with_separators(999), "999");
        assert_eq!(with_separators(1_000), "1,000");
        assert_eq!(with_separators(0), "0");
    }
}

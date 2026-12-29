//! 申請の詳細と判断（S-19-3）.
//!
//! The route is drawn with the waiting step marked, and every settled step
//! carries who decided it and when. When a delegate decided, **both names are
//! shown** — 「B が A に代わって承認」 — because whose authority was used is
//! part of the record (`design/07_data_model.md` §13.5).
//!
//! A reason is required to reject or send back. Approval needs none: 「はい」
//! explains itself, 「いいえ」 does not.

use leptos::prelude::*;

use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::pages::request::form::FieldInputs;
use crate::pages::request::{decision_label, status_label};
use crate::server_fns::requests::{
    decide_request, get_request, resubmit_request, withdraw_request,
};

/// S-19-3.
#[component]
pub fn RequestDetail(
    request_id: Option<String>,
    on_changed: Callback<()>,
    /// 複製（E-19-09）：様式と入力値を新規の画面へ渡す。下書きの行は作らない——
    /// 申請は提出した時点で初めて記録になる（この画面の他の操作と同じ）。
    on_duplicate: Callback<(String, Vec<(String, String)>)>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let chosen = StoredValue::new(request_id.clone());
    let comment = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let acting = RwSignal::new(false);
    let revision = RwSignal::new(0_u32);
    // 差し戻された申請を直している間（E-19-07）。
    let editing = RwSignal::new(false);
    let entered = RwSignal::new(std::collections::BTreeMap::<String, String>::new());

    let request = Resource::new(
        move || (request_id.clone(), revision.get()),
        move |(wanted, _)| async move {
            match wanted {
                Some(id) => get_request(id).await.map(Some),
                None => Ok(None),
            }
        },
    );

    let decide = move |verdict: &'static str| {
        let Some(id) = chosen.get_value() else {
            return;
        };
        acting.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            match decide_request(id, verdict.to_string(), comment.get_untracked()).await {
                Ok(()) => {
                    comment.set(String::new());
                    toasts.success(cobalt_core::messages::SAVED);
                    revision.update(|value| *value += 1);
                    on_changed.run(());
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            acting.set(false);
        });
    };

    let resubmit = move || {
        let Some(id) = chosen.get_value() else {
            return;
        };
        acting.set(true);
        error.set(None);
        let payload =
            serde_json::to_string(&entered.get_untracked()).unwrap_or_else(|_| "{}".into());
        leptos::task::spawn_local(async move {
            match resubmit_request(id, payload).await {
                Ok(()) => {
                    toasts.success("出し直しました");
                    editing.set(false);
                    revision.update(|value| *value += 1);
                    on_changed.run(());
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            acting.set(false);
        });
    };

    let withdraw = move |_| {
        let Some(id) = chosen.get_value() else {
            return;
        };
        leptos::task::spawn_local(async move {
            match withdraw_request(id).await {
                Ok(()) => {
                    toasts.success("取り下げました");
                    revision.update(|value| *value += 1);
                    on_changed.run(());
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
            {move || request.get().map(|loaded| match loaded {
                Err(failure) => view! {
                    <p class="alert alert-error">{readable(&failure)}</p>
                }.into_any(),
                Ok(None) => view! {
                    <p class="muted">"申請を選んでください"</p>
                }.into_any(),
                Ok(Some(view)) => {
                    let can_decide = view.can_decide;
                    let can_edit = view.can_edit;
                    let edit_fields = StoredValue::new(view.fields.clone());
                    let edit_values = StoredValue::new(view.values.clone());
                    let edit_form = StoredValue::new(view.form_id.clone());
                    let can_withdraw = view.can_withdraw;
                    let copy_from = StoredValue::new((view.form_id.clone(), view.values.clone()));
                    view! {
                        <header class="main-header">
                            <h2>{view.form_name.clone()}</h2>
                            <span class="muted">{status_label(&view.status)}</span>
                            // 参照できる人なら誰でも（C-19-09）。毎月同じ申請を
                            // 書き直させないための釦なので、状態を問わない。
                            <button
                                class="btn btn-secondary btn-small"
                                title="この内容で新しい申請を書き始める"
                                on:click=move |_| on_duplicate.run(copy_from.get_value())
                            >
                                "複製して出し直す"
                            </button>
                        </header>
                        <p class="muted">
                            "申請者：" {view.applicant.clone()}
                            "　提出：" {view.submitted_at.clone()}
                        </p>

                        // 焼き付けた定義で描く。様式が変わっても、この申請の
                        // 見え方は変わらない（07 §13.0）。
                        {view.fields.iter().map(|field| {
                            let value = view
                                .values
                                .iter()
                                .find(|(key, _)| key == &field.key)
                                .map(|(_, value)| value.clone())
                                .unwrap_or_default();
                            if field.field_type == "attachment" {
                                // 添付は名前を並べ、押せば落ちる（到達できる人だけ）。
                                let listed = cobalt_core::models::request::attachment_entries(&value);
                                return view! {
                                    <div>
                                        {field.label.clone()} "："
                                        {listed.is_empty().then_some("—")}
                                        <ul class="attachment-list">
                                            {listed.into_iter().map(|entry| view! {
                                                <li>
                                                    <a
                                                        href=format!("/attachments/request/{}", entry.id)
                                                        target="_blank"
                                                        rel="noopener"
                                                    >"📎 " {entry.name}</a>
                                                </li>
                                            }).collect_view()}
                                        </ul>
                                    </div>
                                }.into_any();
                            }
                            view! {
                                <p>
                                    {field.label.clone()} "："
                                    {if value.is_empty() { "—".to_string() } else { value.replace('/', " 〜 ") }}
                                </p>
                            }.into_any()
                        }).collect_view()}

                        <h3 class="section-heading">"承認の経路"</h3>
                        <ul class="plain-list">
                            {view.steps.iter().map(|step| {
                                let current = step.current;
                                let by = if step.on_behalf_of.is_empty() {
                                    step.decided_by.clone()
                                } else {
                                    // 誰の権限で誰が決めたか。両方残す。
                                    format!("{} が {} に代わって", step.decided_by, step.on_behalf_of)
                                };
                                view! {
                                    <li class:selected=current>
                                        {step.order} "段 "
                                        {step.candidates.join("、")}
                                        "　" {decision_label(&step.decision)}
                                        {(!by.is_empty()).then(|| format!("（{by}）"))}
                                        {(!step.decided_at.is_empty()).then(|| format!(" {}", step.decided_at))}
                                        {current.then_some(" ← いまここ")}
                                        {(!step.comment.is_empty()).then(|| format!("　「{}」", step.comment))}
                                        {(!step.skipped_reason.is_empty())
                                            .then(|| format!("　{}", step.skipped_reason))}
                                    </li>
                                }
                            }).collect_view()}
                        </ul>

                        <Show when=move || error.get().is_some()>
                            <p class="alert alert-error">{move || error.get()}</p>
                        </Show>

                        <Show when=move || can_decide>
                            <div class="field">
                                <label class="field-label" for="r-comment">"コメント"</label>
                                <input
                                    id="r-comment"
                                    class="input"
                                    placeholder="却下・差し戻しには理由が必要です"
                                    prop:value=move || comment.get()
                                    on:input=move |event| comment.set(event_target_value(&event))
                                />
                            </div>
                            <div class="dialog-actions">
                                <button
                                    class="btn btn-primary"
                                    prop:disabled=move || acting.get()
                                    on:click=move |_| decide("approve")
                                >"承認"</button>
                                <button
                                    class="btn btn-secondary"
                                    prop:disabled=move || acting.get()
                                    on:click=move |_| decide("return")
                                >"差し戻し"</button>
                                <button
                                    class="btn btn-danger"
                                    prop:disabled=move || acting.get()
                                    on:click=move |_| decide("reject")
                                >"却下"</button>
                            </div>
                        </Show>

                        // 差し戻された申請は、申請者が直してその段から出し直す（E-19-07）。
                        <Show when=move || can_edit && !editing.get()>
                            <div class="dialog-actions">
                                <button
                                    class="btn btn-primary btn-small"
                                    on:click=move |_| {
                                        entered.set(edit_values.get_value().into_iter().collect());
                                        editing.set(true);
                                    }
                                >
                                    "直して出し直す"
                                </button>
                            </div>
                        </Show>
                        <Show when=move || can_edit && editing.get()>
                            <FieldInputs
                                fields=edit_fields.get_value()
                                entered=entered
                                form_id=edit_form.get_value()
                            />
                            <div class="dialog-actions">
                                <button
                                    class="btn btn-secondary"
                                    prop:disabled=move || acting.get()
                                    on:click=move |_| editing.set(false)
                                >
                                    "やめる"
                                </button>
                                <button
                                    class="btn btn-primary"
                                    prop:disabled=move || acting.get()
                                    on:click=move |_| resubmit()
                                >
                                    "出し直す"
                                </button>
                            </div>
                        </Show>

                        <Show when=move || can_withdraw>
                            <div class="dialog-actions">
                                <button class="btn btn-secondary btn-small" on:click=withdraw>
                                    "取り下げる"
                                </button>
                            </div>
                        </Show>
                    }.into_any()
                }
            })}
        </Suspense>
    }
}

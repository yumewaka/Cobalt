//! 申請の作成（S-19-3）.
//!
//! Inputs are drawn from the form's definition, which is why there are only
//! six shapes (`design/07_data_model.md` §13.2) — a screen that has to render
//! arbitrary field types is a screen nobody can finish.
//!
//! There is no approver picker. The route comes from the chart at submission.

use leptos::prelude::*;

use cobalt_core::models::request::{attachment_entries, attachment_value, AttachmentEntry};

use crate::components::upload::post_chosen;
use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::server_fns::requests::{get_form_fields, list_request_forms, submit_request};
use crate::server_fns::views::FormFieldView;

/// S-19-3（新規）.
#[component]
pub fn NewRequest(
    on_submitted: Callback<String>,
    /// 複製元（E-19-09）：様式と、その申請に入っていた値。
    #[prop(optional_no_strip)]
    copy_of: Option<(String, Vec<(String, String)>)>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let copied = copy_of.is_some();
    let (first_form, first_values) = copy_of.unwrap_or_default();
    let chosen = RwSignal::new(first_form);
    let entered = RwSignal::new(
        first_values
            .into_iter()
            .collect::<std::collections::BTreeMap<String, String>>(),
    );
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    let forms = Resource::new(|| (), |()| async move { list_request_forms().await });

    // 最初の様式を既定で開く。選ばせるだけの一手間を省く。
    // 複製元の様式が今は選べない（無効化された・所属が変わった）なら、
    // そう言って最初の様式に戻す——値は写せないので空にする。
    Effect::new(move |_| {
        let Some(Ok(all)) = forms.get() else {
            return;
        };
        let wanted = chosen.get_untracked();
        if !wanted.is_empty() && all.iter().any(|(id, _, _)| *id == wanted) {
            return;
        }
        if !wanted.is_empty() {
            error.set(Some(
                "複製元の様式は今は使えません。様式を選び直してください".to_string(),
            ));
            entered.set(std::collections::BTreeMap::new());
        }
        if let Some((id, _, _)) = all.first() {
            chosen.set(id.clone());
        }
    });

    let fields = Resource::new(
        move || chosen.get(),
        move |form| async move {
            if form.is_empty() {
                return Ok(Vec::new());
            }
            get_form_fields(form).await
        },
    );

    let submit = move |_| {
        saving.set(true);
        error.set(None);
        let payload =
            serde_json::to_string(&entered.get_untracked()).unwrap_or_else(|_| "{}".into());
        leptos::task::spawn_local(async move {
            match submit_request(chosen.get_untracked(), payload).await {
                Ok(id) => {
                    toasts.success("申請しました");
                    on_submitted.run(id);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    view! {
        <section class="settings-form">
            <header class="main-header"><h2>"申請"</h2></header>
            <Show when=move || copied>
                <p class="muted">
                    "前の申請の内容を写してあります。直すところだけ直して提出してください。"
                </p>
            </Show>

            <div class="field">
                <label class="field-label" for="r-form">"様式"</label>
                <select
                    id="r-form"
                    class="input"
                    on:change=move |event| {
                        entered.set(std::collections::BTreeMap::new());
                        chosen.set(event_target_value(&event));
                    }
                >
                    <Suspense fallback=|| ()>
                        {move || forms.get().and_then(Result::ok).map(|all| {
                            let picked = chosen.get();
                            all.into_iter().map(|(id, name, _)| {
                                let selected = picked == id;
                                view! { <option value=id selected=selected>{name}</option> }
                            }).collect_view()
                        })}
                    </Suspense>
                </select>
            </div>

            <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
                {move || fields.get().map(|loaded| match loaded {
                    Err(failure) => view! {
                        <p class="alert alert-error">{readable(&failure)}</p>
                    }.into_any(),
                    Ok(all) => view! {
                        <FieldInputs fields=all entered=entered form_id=chosen.get() />
                    }.into_any(),
                })}
            </Suspense>

            <Show when=move || error.get().is_some()>
                <p class="alert alert-error">{move || error.get()}</p>
            </Show>
            <div class="dialog-actions">
                <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=submit>
                    {move || if saving.get() { "提出中…" } else { "提出" }}
                </button>
            </div>
        </section>
    }
}

/// The inputs of one form, drawn from its definition (C-19-03).
///
/// Shared by a new request and a returned one being corrected (E-19-07):
/// `entered` starts empty for the first and with the earlier values for the
/// second, and every input shows what it holds.
#[component]
pub fn FieldInputs(
    fields: Vec<FormFieldView>,
    entered: RwSignal<std::collections::BTreeMap<String, String>>,
    /// 添付の項目が、どの様式の領域へファイルを上げるか。
    form_id: String,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let form = StoredValue::new(form_id);
    let value_of = move |key: &str| entered.with(|held| held.get(key).cloned().unwrap_or_default());
    fields
        .into_iter()
        .map(|field| {
            let key = field.key.clone();
            let required = field.required;
            let label = field.label.clone();
            match field.field_type.as_str() {
                // 添付（field_type=attachment）：選んだ端から様式の領域へ上げ、
                // 値には識別子と名前の一覧を持つ。提出が申請に結び付ける。
                "attachment" => {
                    let list_key = key.clone();
                    let add_key = key.clone();
                    let uploading = RwSignal::new(false);
                    let file_input = NodeRef::<leptos::html::Input>::new();
                    let attach = move |_: leptos::ev::Event| {
                        let key = add_key.clone();
                        post_chosen(
                            file_input,
                            format!("/attachments/request?form={}", form.get_value()),
                            uploading,
                            toasts,
                            Callback::new(move |stored: Vec<(String, String)>| {
                                entered.update(|held| {
                                    let mut listed = attachment_entries(
                                        held.get(&key).map(String::as_str).unwrap_or_default(),
                                    );
                                    listed.extend(
                                        stored
                                            .into_iter()
                                            .map(|(id, name)| AttachmentEntry { id, name }),
                                    );
                                    held.insert(key.clone(), attachment_value(&listed));
                                });
                            }),
                        );
                    };
                    view! {
                        <div class="field">
                            <label class="field-label">
                                {label} {required.then_some(" *")}
                            </label>
                            <ul class="attachment-list">
                                {move || {
                                    attachment_entries(&value_of(&list_key))
                                        .into_iter()
                                        .map(|entry| {
                                            let remove_id = entry.id.clone();
                                            let remove_key = list_key.clone();
                                            view! {
                                                <li>
                                                    <a
                                                        href=format!("/attachments/request/{}", entry.id)
                                                        target="_blank"
                                                        rel="noopener"
                                                    >"📎 " {entry.name.clone()}</a>
                                                    <button
                                                        class="btn btn-text"
                                                        title="外す"
                                                        on:click=move |_| entered.update(|held| {
                                                            let kept: Vec<AttachmentEntry> = attachment_entries(
                                                                held.get(&remove_key).map(String::as_str).unwrap_or_default(),
                                                            )
                                                            .into_iter()
                                                            .filter(|kept| kept.id != remove_id)
                                                            .collect();
                                                            held.insert(remove_key.clone(), attachment_value(&kept));
                                                        })
                                                    >"×"</button>
                                                </li>
                                            }
                                        })
                                        .collect_view()
                                }}
                            </ul>
                            <label class="btn btn-secondary btn-small">
                                {move || if uploading.get() { "アップロード中…" } else { "ファイルを追加" }}
                                <input
                                    type="file"
                                    multiple
                                    style="display: none"
                                    node_ref=file_input
                                    on:change=attach
                                />
                            </label>
                        </div>
                    }
                        .into_any()
                }
                "date_range" => {
                    let from_key = key.clone();
                    let to_key = key.clone();
                    let shown_from = key.clone();
                    let shown_to = key.clone();
                    view! {
                        <div class="field">
                            <label class="field-label">
                                {label} {required.then_some(" *")}
                            </label>
                            <input
                                class="input input-narrow"
                                type="date"
                                prop:value=move || range_half(&value_of(&shown_from), true)
                                on:input=move |event| set_range(
                                    entered, &from_key, true, &event_target_value(&event),
                                )
                            />
                            " 〜 "
                            <input
                                class="input input-narrow"
                                type="date"
                                prop:value=move || range_half(&value_of(&shown_to), false)
                                on:input=move |event| set_range(
                                    entered, &to_key, false, &event_target_value(&event),
                                )
                            />
                        </div>
                    }
                        .into_any()
                }
                "choice" => {
                    let pick_key = key.clone();
                    let shown_empty = key.clone();
                    view! {
                        <div class="field">
                            <label class="field-label">
                                {label} {required.then_some(" *")}
                            </label>
                            <select
                                class="input"
                                on:change=move |event| entered.update(|held| {
                                    held.insert(pick_key.clone(), event_target_value(&event));
                                })
                            >
                                <option value="" selected=move || value_of(&shown_empty).is_empty()>
                                    "—"
                                </option>
                                {field.choices.into_iter().map(|choice| {
                                    let label = choice.clone();
                                    let this = choice.clone();
                                    let shown = key.clone();
                                    view! {
                                        <option value=choice selected=move || value_of(&shown) == this>
                                            {label}
                                        </option>
                                    }
                                }).collect_view()}
                            </select>
                        </div>
                    }
                        .into_any()
                }
                other => {
                    let text_key = key.clone();
                    let shown = key.clone();
                    let input_type = match other {
                        "number" => "number",
                        "date" => "date",
                        _ => "text",
                    };
                    view! {
                        <div class="field">
                            <label class="field-label">
                                {label} {required.then_some(" *")}
                            </label>
                            <input
                                class="input"
                                type=input_type
                                prop:value=move || value_of(&shown)
                                on:input=move |event| entered.update(|held| {
                                    held.insert(text_key.clone(), event_target_value(&event));
                                })
                            />
                        </div>
                    }
                        .into_any()
                }
            }
        })
        .collect_view()
}

/// One half of a `<from>/<to>` range.
fn range_half(joined: &str, from: bool) -> String {
    let mut parts = joined.splitn(2, '/');
    let first = parts.next().unwrap_or_default();
    let second = parts.next().unwrap_or_default();
    if from { first } else { second }.to_string()
}

/// Hold a range as `<from>/<to>` in one value.
///
/// The two halves arrive from separate inputs, so each has to fold into the
/// pair without losing the other.
fn set_range(
    entered: RwSignal<std::collections::BTreeMap<String, String>>,
    key: &str,
    is_from: bool,
    value: &str,
) {
    entered.update(|held| {
        let current = held.get(key).cloned().unwrap_or_default();
        let mut parts = current.splitn(2, '/');
        let from = parts.next().unwrap_or_default().to_string();
        let to = parts.next().unwrap_or_default().to_string();
        let joined = if is_from {
            format!("{value}/{to}")
        } else {
            format!("{from}/{value}")
        };
        held.insert(key.to_string(), joined);
    });
}

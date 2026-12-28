//! 様式の管理（S-19-4）.
//!
//! An administrator defines a form's name, kind, depth and inputs. What they do
//! **not** define is who approves it: the route comes from the organization
//! chart, so the only routing decision here is 段数 — how far up to go
//! (`design/09_runtime_spec.md` §13.1).
//!
//! Retiring a form leaves requests already travelling alone. They carry their
//! own copy of the definition and of the route (`07_data_model.md` §13.0), so
//! there is nothing here that can disturb them.

use leptos::prelude::*;

use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::server_fns::requests::{
    disable_request_form, form_organizations, list_managed_forms, save_request_form,
};
use crate::server_fns::views::{FormEdit, FormFieldEdit, RequestFormView};

/// The six shapes an input may take (`design/07_data_model.md` §13.2),
/// with the words the screen shows for them.
const FIELD_TYPES: [(&str, &str); 6] = [
    ("text", "文字"),
    ("number", "数値"),
    ("date", "日付"),
    ("date_range", "日付範囲"),
    ("choice", "選択"),
    ("attachment", "添付"),
];

/// The three kinds a form may be (§13.6).
const KINDS: [(&str, &str); 3] = [("general", "一般"), ("leave", "休暇"), ("expense", "経費")];

/// S-19-4.
#[component]
pub fn RequestForms() -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let revision = RwSignal::new(0_u32);
    let editing = RwSignal::new(None::<FormEdit>);
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    let forms = Resource::new(
        move || revision.get(),
        move |_| async move { list_managed_forms().await },
    );
    let organizations = Resource::new(|| (), |()| async move { form_organizations().await });

    let start_new = move |_| {
        error.set(None);
        // 組織は下の Effect が埋める。ここで資源を読むと、一覧が届く前に
        // 押された場合に空のまま保存へ行き、「IDの形式が正しくありません」
        // になった（実機 2026-12-27：画面には最初の組織が選ばれて見えていた）。
        editing.set(Some(FormEdit {
            form_id: String::new(),
            organization_id: String::new(),
            name: String::new(),
            kind: "general".into(),
            steps: 1,
            remind_after_days: String::new(),
            description: String::new(),
            // 空の様式は保存できないので、1件は最初から置く。
            fields: vec![blank_field()],
        }));
    };

    // 新しい様式の組織は、一覧が届き次第、最初のものにする。`<select>` が
    // 最初の候補を選んで見せるのと同じ値を、送る側にも持たせる。
    Effect::new(move |_| {
        let Some(Ok(all)) = organizations.get() else {
            return;
        };
        let Some((first, _)) = all.first() else {
            return;
        };
        // 編集の開始も追う。一覧が先に届いていて、後から＋様式を押す順のほうが多い。
        let needs_default = editing.with(|held| {
            held.as_ref()
                .is_some_and(|draft| draft.form_id.is_empty() && draft.organization_id.is_empty())
        });
        if needs_default {
            let first = first.clone();
            editing.update(|held| {
                if let Some(draft) = held {
                    draft.organization_id = first;
                }
            });
        }
    });

    let start_edit = move |form: &RequestFormView| {
        error.set(None);
        editing.set(Some(FormEdit {
            form_id: form.form_id.clone(),
            organization_id: String::new(),
            name: form.name.clone(),
            kind: form.kind.clone(),
            steps: form.steps,
            remind_after_days: form.remind_after_days.clone(),
            description: form.description.clone(),
            fields: form
                .fields
                .iter()
                .map(|field| FormFieldEdit {
                    key: field.key.clone(),
                    label: field.label.clone(),
                    field_type: field.field_type.clone(),
                    required: field.required,
                    choices: field.choices.join("、"),
                })
                .collect(),
        }));
    };

    let save = move |_| {
        let Some(draft) = editing.get_untracked() else {
            return;
        };
        if draft.form_id.is_empty() && draft.organization_id.trim().is_empty() {
            error.set(Some("組織を選んでください".to_string()));
            return;
        }
        saving.set(true);
        error.set(None);
        leptos::task::spawn_local(async move {
            match save_request_form(draft).await {
                Ok(_) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    editing.set(None);
                    revision.update(|value| *value += 1);
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    let retire = move |form_id: String| {
        leptos::task::spawn_local(async move {
            match disable_request_form(form_id).await {
                Ok(()) => {
                    toasts.success("無効にしました");
                    revision.update(|value| *value += 1);
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <section class="settings-form">
            <header class="main-header">
                <h2>"様式の管理"</h2>
                <button class="btn btn-primary btn-small" on:click=start_new>"＋様式"</button>
            </header>

            <Show when=move || editing.get().is_none()>
                <p class="muted">
                    "承認者は選びません。段数だけ決めれば、経路は所属部署の管理権限から決まります。"
                </p>
                <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
                    {move || forms.get().map(|loaded| match loaded {
                        Err(failure) => view! {
                            <p class="alert alert-error">{readable(&failure)}</p>
                        }.into_any(),
                        Ok(all) if all.is_empty() => view! {
                            <p class="muted">"様式がありません。まず1つ作ってください"</p>
                        }.into_any(),
                        Ok(all) => view! {
                            <ul class="plain-list">
                                {all.into_iter().map(|form| {
                                    let held = form.clone();
                                    let id = form.form_id.clone();
                                    view! {
                                        <li>
                                            <button
                                                class="link-button"
                                                on:click=move |_| start_edit(&held)
                                            >{form.name.clone()}</button>
                                            <span class="muted">
                                                "　" {kind_label(&form.kind)}
                                                "　" {form.steps} "段"
                                                "　" {form.fields.len()} "項目"
                                                "　" {form.organization.clone()}
                                            </span>
                                            <button
                                                class="btn btn-danger btn-small"
                                                on:click=move |_| retire(id.clone())
                                            >"無効にする"</button>
                                        </li>
                                    }
                                }).collect_view()}
                            </ul>
                        }.into_any(),
                    })}
                </Suspense>
            </Show>

            <Show when=move || editing.get().is_some()>
                {move || editing.get().map(|draft| {
                    let creating = draft.form_id.is_empty();
                    view! {
                        <h3 class="section-heading">
                            {if creating { "新しい様式" } else { "様式の変更" }}
                        </h3>

                        <Show when=move || creating>
                            <div class="field">
                                <label class="field-label" for="f-org">"組織"</label>
                                <select
                                    id="f-org"
                                    class="input"
                                    on:change=move |event| update(editing, |held| {
                                        held.organization_id = event_target_value(&event);
                                    })
                                >
                                    <Suspense fallback=|| ()>
                                        {move || organizations.get().and_then(Result::ok).map(|all| {
                                            all.into_iter().map(|(id, name)| {
                                                view! { <option value=id>{name}</option> }
                                            }).collect_view()
                                        })}
                                    </Suspense>
                                </select>
                            </div>
                        </Show>

                        <div class="field">
                            <label class="field-label" for="f-name">"様式名"</label>
                            <input
                                id="f-name"
                                class="input"
                                prop:value=move || editing.get().map(|held| held.name).unwrap_or_default()
                                on:input=move |event| update(editing, |held| {
                                    held.name = event_target_value(&event);
                                })
                            />
                        </div>

                        <div class="field">
                            <label class="field-label" for="f-kind">"種別"</label>
                            <select
                                id="f-kind"
                                class="input"
                                on:change=move |event| update(editing, |held| {
                                    held.kind = event_target_value(&event);
                                })
                            >
                                {KINDS.iter().map(|(wire, label)| {
                                    let wire = (*wire).to_string();
                                    let selected = draft.kind == wire;
                                    view! {
                                        <option value=wire selected=selected>{*label}</option>
                                    }
                                }).collect_view()}
                            </select>
                            // 種別だけが意味を持つ（07 §13.6）。休暇は勤怠が読む。
                            <p class="muted">
                                "「休暇」の様式は勤怠が読みます。日付範囲の項目が必要です"
                            </p>
                        </div>

                        <div class="field">
                            <label class="field-label" for="f-steps">"段数"</label>
                            <input
                                id="f-steps"
                                class="input input-narrow"
                                type="number"
                                min="1"
                                max="5"
                                prop:value=move || {
                                    editing.get().map(|held| held.steps).unwrap_or(1).to_string()
                                }
                                on:input=move |event| update(editing, |held| {
                                    held.steps = event_target_value(&event).parse().unwrap_or(1);
                                })
                            />
                            <p class="muted">"所属部署から何段上まで承認を求めるか（1〜5）"</p>
                        </div>

                        <div class="field">
                            <label class="field-label" for="f-remind">"催促（日）"</label>
                            <input
                                id="f-remind"
                                class="input input-narrow"
                                type="number"
                                min="0"
                                prop:value=move || {
                                    editing.get().map(|held| held.remind_after_days).unwrap_or_default()
                                }
                                on:input=move |event| update(editing, |held| {
                                    held.remind_after_days = event_target_value(&event);
                                })
                            />
                            <p class="muted">"空欄なら催促しません。時間切れで承認されることはありません"</p>
                        </div>

                        <div class="field">
                            <label class="field-label" for="f-desc">"説明"</label>
                            <input
                                id="f-desc"
                                class="input"
                                prop:value=move || {
                                    editing.get().map(|held| held.description).unwrap_or_default()
                                }
                                on:input=move |event| update(editing, |held| {
                                    held.description = event_target_value(&event);
                                })
                            />
                        </div>

                        <h4 class="section-heading">"入力項目"</h4>
                        {draft.fields.iter().enumerate().map(|(at, field)| {
                            let is_choice = field.field_type == "choice";
                            view! {
                                <div class="field field-row">
                                    <input
                                        class="input input-narrow"
                                        placeholder="キー（英数字と _）"
                                        prop:value=field.key.clone()
                                        on:input=move |event| update(editing, |held| {
                                            if let Some(one) = held.fields.get_mut(at) {
                                                one.key = event_target_value(&event);
                                            }
                                        })
                                    />
                                    <input
                                        class="input input-narrow"
                                        placeholder="表示名"
                                        prop:value=field.label.clone()
                                        on:input=move |event| update(editing, |held| {
                                            if let Some(one) = held.fields.get_mut(at) {
                                                one.label = event_target_value(&event);
                                            }
                                        })
                                    />
                                    <select
                                        class="input input-narrow"
                                        on:change=move |event| update(editing, |held| {
                                            if let Some(one) = held.fields.get_mut(at) {
                                                one.field_type = event_target_value(&event);
                                            }
                                        })
                                    >
                                        {FIELD_TYPES.iter().map(|(wire, label)| {
                                            let wire = (*wire).to_string();
                                            let selected = field.field_type == wire;
                                            view! {
                                                <option value=wire selected=selected>{*label}</option>
                                            }
                                        }).collect_view()}
                                    </select>
                                    <label class="checkbox">
                                        <input
                                            type="checkbox"
                                            prop:checked=field.required
                                            on:change=move |event| update(editing, |held| {
                                                if let Some(one) = held.fields.get_mut(at) {
                                                    one.required = event_target_checked(&event);
                                                }
                                            })
                                        />
                                        "必須"
                                    </label>
                                    <Show when=move || is_choice>
                                        <input
                                            class="input"
                                            placeholder="選択肢を、で区切る"
                                            prop:value=move || {
                                                editing.get()
                                                    .and_then(|held| held.fields.get(at).cloned())
                                                    .map(|one| one.choices)
                                                    .unwrap_or_default()
                                            }
                                            on:input=move |event| update(editing, |held| {
                                                if let Some(one) = held.fields.get_mut(at) {
                                                    one.choices = event_target_value(&event);
                                                }
                                            })
                                        />
                                    </Show>
                                    <button
                                        class="btn btn-secondary btn-small"
                                        on:click=move |_| update(editing, |held| {
                                            // 最後の1件は残す。項目の無い様式は保存できない。
                                            if held.fields.len() > 1 {
                                                held.fields.remove(at);
                                            }
                                        })
                                    >"削除"</button>
                                </div>
                            }
                        }).collect_view()}

                        <div class="dialog-actions">
                            <button
                                class="btn btn-secondary btn-small"
                                on:click=move |_| update(editing, |held| {
                                    held.fields.push(blank_field());
                                })
                            >"＋項目"</button>
                        </div>

                        <Show when=move || error.get().is_some()>
                            <p class="alert alert-error">{move || error.get()}</p>
                        </Show>
                        <div class="dialog-actions">
                            <button
                                class="btn btn-primary"
                                prop:disabled=move || saving.get()
                                on:click=save
                            >
                                {move || if saving.get() { "保存中…" } else { "保存" }}
                            </button>
                            <button
                                class="btn btn-secondary"
                                on:click=move |_| { editing.set(None); error.set(None); }
                            >"やめる"</button>
                        </div>
                    }
                })}
            </Show>
        </section>
    }
}

/// Change the draft in place.
fn update(editing: RwSignal<Option<FormEdit>>, change: impl FnOnce(&mut FormEdit)) {
    editing.update(|held| {
        if let Some(draft) = held.as_mut() {
            change(draft);
        }
    });
}

/// A newly added row.
fn blank_field() -> FormFieldEdit {
    FormFieldEdit {
        key: String::new(),
        label: String::new(),
        field_type: "text".into(),
        required: false,
        choices: String::new(),
    }
}

/// 種別の表示名（§13.6）.
#[must_use]
pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "leave" => "休暇",
        "expense" => "経費",
        _ => "一般",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_the_model_allows_can_be_chosen_on_the_screen() {
        // 6種と決めたのは、様式を組める人を残すため（07 §13.2）。
        // 画面がその一部しか出せないと、決めた意味が消える。
        use cobalt_core::models::request::FieldType;
        for (wire, _) in FIELD_TYPES {
            assert_eq!(FieldType::from_wire(wire).as_wire(), wire, "{wire}");
        }
        assert_eq!(FIELD_TYPES.len(), 6);
    }

    #[test]
    fn every_kind_the_model_allows_can_be_chosen_on_the_screen() {
        use cobalt_core::models::request::FormKind;
        for (wire, _) in KINDS {
            assert_eq!(FormKind::from_wire(wire).as_wire(), wire, "{wire}");
        }
        assert_eq!(KINDS.len(), 3);
    }

    #[test]
    fn a_new_form_starts_with_one_row_because_an_empty_one_cannot_be_saved() {
        assert_eq!(blank_field().field_type, "text");
    }

    #[test]
    fn an_unknown_kind_does_not_blank_the_screen() {
        assert_eq!(kind_label("知らない語"), "一般");
        assert_eq!(kind_label("leave"), "休暇");
    }
}

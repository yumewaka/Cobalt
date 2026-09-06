//! 公開設定（S-11-4）.
//!
//! Only the author reaches this, and the server refuses even to *read* the
//! settings for anybody else — who has been given edit rights is the author's
//! business (§6).
//!
//! Turning a published page back to private is confirmed (E-11-18): people who
//! could read it yesterday will not find it today, and that is worth saying
//! out loud before it happens.

use leptos::prelude::*;

use crate::components::{
    ConfirmDialog, ErrorState, ListSkeleton, MemberPicker, Modal, PickerScope, Selection, Toasts,
};
use crate::pages::admin::readable;
use crate::pages::wiki::use_wiki_state;
use crate::server_fns::views::{PrincipalKind, PrincipalSummary, WikiPublication};
use crate::server_fns::wiki::{get_wiki_publication, save_wiki_publication};

/// S-11-4.
#[component]
pub fn PublicationDialog(page_id: String) -> impl IntoView {
    let wiki = use_wiki_state();
    let held = StoredValue::new(page_id);
    let settings = Resource::new(
        move || held.get_value(),
        |id| async move { get_wiki_publication(id).await },
    );

    view! {
        <Modal
            title="公開設定"
            on_close=Callback::new(move |()| wiki.configuring.set(None))
        >
            <Suspense fallback=|| view! { <ListSkeleton rows=5 /> }>
                {move || settings.get().map(|__loaded| {
                    match __loaded {
                        Ok(loaded) => view! { <Form loaded=loaded /> }.into_any(),
                        Err(error) => {
                            view! { <ErrorState message=readable(&error) /> }.into_any()
                        }
                    }
                })}
            </Suspense>
        </Modal>
    }
}

/// The settings themselves.
#[component]
fn Form(loaded: WikiPublication) -> impl IntoView {
    let wiki = use_wiki_state();
    let toasts = expect_context::<Toasts>();
    let id = StoredValue::new(loaded.page_id.clone());
    let was_published = loaded.status == "published";

    let published = RwSignal::new(was_published);
    let scope = RwSignal::new(if loaded.scope.is_empty() {
        "organization".to_string()
    } else {
        loaded.scope.clone()
    });
    let departments = RwSignal::new(loaded.departments.clone());
    let editors = RwSignal::new(loaded.editors.clone());
    let descendants = RwSignal::new(loaded.include_descendants);

    let picking_department = RwSignal::new(false);
    let picking_editor = RwSignal::new(false);
    let confirming_private = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    let store = move || {
        saving.set(true);
        error.set(None);
        confirming_private.set(false);
        let wire = |list: Vec<PrincipalSummary>| {
            list.into_iter()
                .map(|entry| entry.id)
                .collect::<Vec<_>>()
                .join(",")
        };
        let (department_ids, editor_ids) = (
            wire(departments.get_untracked()),
            wire(editors.get_untracked()),
        );
        let status = if published.get_untracked() {
            "published"
        } else {
            "private"
        };
        // 非公開のときは範囲を送らない。空の範囲が残ると、後で公開に
        // 戻したときに前の設定が生き返って見える。
        let scope_word = if published.get_untracked() {
            scope.get_untracked()
        } else {
            String::new()
        };

        leptos::task::spawn_local(async move {
            let outcome = save_wiki_publication(
                id.get_value(),
                status.to_string(),
                scope_word,
                department_ids,
                descendants.get_untracked(),
                editor_ids,
            )
            .await;
            match outcome {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    wiki.configuring.set(None);
                    wiki.refresh();
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    let submit = move |_| {
        // 公開していたものを閉じるときだけ尋ねる（E-11-18）。
        if was_published && !published.get_untracked() {
            confirming_private.set(true);
            return;
        }
        store();
    };

    view! {
        <p class="caption muted">{loaded.title.clone()}</p>

        <div class="field">
            <span class="field-label">"状態"</span>
            <label class="field-check">
                <input
                    type="radio"
                    name="wiki-status"
                    prop:checked=move || !published.get()
                    on:change=move |_| published.set(false)
                />
                " 非公開（自分と編集を許可した人のみ）"
            </label>
            <label class="field-check">
                <input
                    type="radio"
                    name="wiki-status"
                    prop:checked=move || published.get()
                    on:change=move |_| published.set(true)
                />
                " 公開"
            </label>
        </div>

        <Show when=move || published.get()>
            <div class="field">
                <span class="field-label field-required">"公開範囲"</span>
                <label class="field-check">
                    <input
                        type="radio"
                        name="wiki-scope"
                        prop:checked=move || scope.get() == "organization"
                        on:change=move |_| scope.set("organization".into())
                    />
                    " 自組織全体"
                </label>
                <label class="field-check">
                    <input
                        type="radio"
                        name="wiki-scope"
                        prop:checked=move || scope.get() == "departments"
                        on:change=move |_| scope.set("departments".into())
                    />
                    " 部署を指定"
                </label>
            </div>

            <Show when=move || scope.get() == "departments">
                <Chips
                    entries=departments
                    empty="部署が指定されていません"
                    on_add=Callback::new(move |()| picking_department.set(true))
                />
                <label class="field-check">
                    <input
                        type="checkbox"
                        prop:checked=move || descendants.get()
                        on:change=move |event| descendants.set(event_target_checked(&event))
                    />
                    " 配下の子部署も含める"
                </label>
            </Show>
        </Show>

        <div class="field">
            <span class="field-label">"編集を許可するユーザ"</span>
            <p class="caption muted">"公開範囲に関わらず、参照と編集ができます"</p>
            <Chips
                entries=editors
                empty="誰にも許可していません"
                on_add=Callback::new(move |()| picking_editor.set(true))
            />
        </div>

        <Show when=move || error.get().is_some()>
            <p class="alert alert-error">{move || error.get()}</p>
        </Show>
        <div class="dialog-actions">
            <button
                class="btn btn-secondary"
                on:click=move |_| wiki.configuring.set(None)
            >
                "キャンセル"
            </button>
            <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=submit>
                {move || if saving.get() { "保存中…" } else { "保存" }}
            </button>
        </div>

        // 公開範囲は自組織の部署のみ（E-11-16）。
        <Show when=move || picking_department.get()>
            <MemberPicker
                title="公開する部署を選択"
                kinds=vec![PrincipalKind::Department]
                scope=PickerScope::Own { allow_cross: false }
                on_cancel=Callback::new(move |()| picking_department.set(false))
                on_confirm=Callback::new(move |chosen: Vec<Selection>| {
                    departments
                        .update(|held| {
                            for selection in chosen {
                                if !held.iter().any(|entry| entry.id == selection.id) {
                                    held.push(PrincipalSummary {
                                        id: selection.id,
                                        name: selection.name,
                                    });
                                }
                            }
                        });
                    picking_department.set(false);
                })
            />
        </Show>
        // 編集権も自組織のユーザのみ（E-11-17）。
        <Show when=move || picking_editor.get()>
            <MemberPicker
                title="編集を許可するユーザを選択"
                kinds=vec![PrincipalKind::User]
                scope=PickerScope::Own { allow_cross: false }
                on_cancel=Callback::new(move |()| picking_editor.set(false))
                on_confirm=Callback::new(move |chosen: Vec<Selection>| {
                    editors
                        .update(|held| {
                            for selection in chosen {
                                if !held.iter().any(|entry| entry.id == selection.id) {
                                    held.push(PrincipalSummary {
                                        id: selection.id,
                                        name: selection.name,
                                    });
                                }
                            }
                        });
                    picking_editor.set(false);
                })
            />
        </Show>

        <Show when=move || confirming_private.get()>
            <ConfirmDialog
                title="非公開に戻します"
                target=loaded.title.clone()
                confirm_label="非公開にする"
                on_confirm=Callback::new(move |()| store())
                on_cancel=Callback::new(move |()| confirming_private.set(false))
            >
                <p>"作成者と編集権を持つ人以外からは見えなくなります。"</p>
            </ConfirmDialog>
        </Show>
    }
}

/// A removable list of chosen principals.
#[component]
fn Chips(
    entries: RwSignal<Vec<PrincipalSummary>>,
    empty: &'static str,
    on_add: Callback<()>,
) -> impl IntoView {
    view! {
        <ul class="plain-list chip-list">
            {move || {
                let held = entries.get();
                if held.is_empty() {
                    return view! { <li class="muted caption">{empty}</li> }.into_any();
                }
                held.into_iter()
                    .map(|entry| {
                        let id = StoredValue::new(entry.id.clone());
                        view! {
                            <li class="chip">
                                {entry.name.clone()}
                                <button
                                    class="btn btn-text"
                                    title="外す"
                                    on:click=move |_| {
                                        let target = id.get_value();
                                        entries.update(|held| held.retain(|e| e.id != target));
                                    }
                                >
                                    "✕"
                                </button>
                            </li>
                        }
                    })
                    .collect_view()
                    .into_any()
            }}
        </ul>
        <button class="btn btn-secondary" on:click=move |_| on_add.run(())>
            "＋ 追加"
        </button>
    }
}

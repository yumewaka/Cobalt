//! ACL 設定（S-07-2）.
//!
//! The entries are edited in the browser and written in one go, so a mistake
//! costs nothing until 保存 is pressed. Two things are confirmed before they
//! happen: applying to a subtree says how many nodes that is (E-07-17), and
//! removing one's own edit rights says what it will cost (E-07-18).

use leptos::prelude::*;

use crate::components::{ListSkeleton, MemberPicker, Modal, PickerScope, Selection, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::storage::{count_storage_descendants, get_storage_acl, set_storage_acl};
use crate::server_fns::views::{kind_icon, AclRow, AclView, PrincipalKind};

/// The ACL editor, shown over the listing.
#[component]
pub fn AclDialog(
    /// The node being permissioned. Clearing it closes the dialog.
    node_id: RwSignal<Option<String>>,
    /// The signed-in user, so the dialog can notice them removing their own
    /// edit rights.
    self_user_id: Signal<String>,
    /// Bumped once the ACL is saved.
    revision: RwSignal<u32>,
) -> impl IntoView {
    let view = Resource::new(
        move || node_id.get(),
        |id| async move {
            match id {
                Some(id) => get_storage_acl(id).await.map(Some),
                None => Ok(None),
            }
        },
    );
    let close = Callback::new(move |()| node_id.set(None));

    view! {
        <Show when=move || node_id.get().is_some()>
            <Suspense fallback=move || {
                view! {
                    <Modal title="権限設定" on_close=close>
                        <ListSkeleton rows=3 />
                    </Modal>
                }
            }>
                {move || view.get().map(|__loaded| {
                    match __loaded {
                        Ok(Some(acl)) => {
                            view! {
                                <AclEditor
                                    acl=acl
                                    self_user_id=self_user_id.get()
                                    revision=revision
                                    on_close=close
                                />
                            }
                                .into_any()
                        }
                        Ok(None) => ().into_any(),
                        Err(error) => {
                            view! {
                                <Modal title="権限設定" on_close=close>
                                    <p class="alert alert-error">{readable(&error)}</p>
                                </Modal>
                            }
                                .into_any()
                        }
                    }
                })}
            </Suspense>
        </Show>
    }
}

/// The editor itself, once the current entries are known.
#[component]
fn AclEditor(
    acl: AclView,
    self_user_id: String,
    revision: RwSignal<u32>,
    on_close: Callback<()>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let entries = RwSignal::new(acl.entries.clone());
    let apply_to_descendants = RwSignal::new(false);
    let picking = RwSignal::new(false);
    let error = RwSignal::new(Option::<String>::None);
    let confirming = RwSignal::new(Option::<String>::None);

    let node_id = StoredValue::new(acl.node_id.clone());
    let self_user = StoredValue::new(self_user_id);
    let organization = StoredValue::new(acl.organization_id.clone().unwrap_or_default());
    let is_directory = acl.is_directory;

    // The wire form: `kind:id:level`, comma separated.
    let encoded = move || {
        entries
            .get_untracked()
            .iter()
            .map(|entry| {
                format!(
                    "{}:{}:{}",
                    entry.kind.as_str(),
                    entry.principal_id,
                    entry.level
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    };

    let write = move || {
        let id = node_id.get_value();
        let payload = encoded();
        let descend = apply_to_descendants.get_untracked();
        leptos::task::spawn_local(async move {
            match set_storage_acl(id, payload, descend).await {
                Ok(written) => {
                    revision.update(|value| *value += 1);
                    toasts.success(format!("{written}件に権限を適用しました"));
                    on_close.run(());
                }
                Err(failure) => {
                    confirming.set(None);
                    error.set(Some(readable(&failure)));
                }
            }
        });
    };

    let save = move |_| {
        error.set(None);
        // Losing one's own edit rights means losing the ability to undo it, so
        // it is said plainly first (E-07-18).
        let keeps_own_edit = entries.get_untracked().iter().any(|entry| {
            entry.kind == PrincipalKind::User
                && entry.principal_id == self_user.get_value()
                && entry.level == "edit"
        });
        if !keeps_own_edit {
            confirming.set(Some(
                "自分の編集権限を外すと、この対象の権限を変更できなくなります".to_string(),
            ));
            return;
        }
        // Applying to a subtree says how many nodes that is first (E-07-17).
        if apply_to_descendants.get_untracked() && is_directory {
            let id = node_id.get_value();
            leptos::task::spawn_local(async move {
                match count_storage_descendants(id).await {
                    Ok(count) => confirming.set(Some(format!(
                        "配下の{count}件に同じ権限を適用します。よろしいですか？"
                    ))),
                    Err(failure) => error.set(Some(readable(&failure))),
                }
            });
            return;
        }
        write();
    };

    let add = move |picked: Vec<Selection>| {
        picking.set(false);
        entries.update(|held| {
            for selection in picked {
                if held.iter().any(|entry| entry.principal_id == selection.id) {
                    continue;
                }
                held.push(AclRow {
                    kind: selection.kind,
                    principal_id: selection.id,
                    name: selection.name,
                    // 参照 by default: the weaker choice is the safer one to
                    // arrive at by accident.
                    level: "view".to_string(),
                    inherited: false,
                });
            }
        });
    };

    view! {
        <Modal title=format!("権限設定：{}", acl.node_name) on_close=on_close>
            <Show when=move || error.get().is_some()>
                <p class="alert alert-error" role="alert">
                    {move || error.get().unwrap_or_default()}
                </p>
            </Show>

            <table class="table">
                <thead>
                    <tr>
                        <th>"対象"</th>
                        <th>"権限"</th>
                        <th></th>
                    </tr>
                </thead>
                <tbody>
                    <For
                        each=move || entries.get()
                        key=|entry| entry.principal_id.clone()
                        let:entry
                    >
                        {
                            let target = entry.principal_id.clone();
                            let for_level = target.clone();
                            view! {
                                <tr>
                                    <td>
                                        <span aria-hidden="true">{kind_icon(entry.kind)}</span>
                                        " "
                                        {entry.name.clone()}
                                        <Show when=move || entry.inherited>
                                            <span class="caption">"（上位から適用）"</span>
                                        </Show>
                                    </td>
                                    <td>
                                        <select
                                            class="input"
                                            aria-label=format!("{} の権限", entry.name)
                                            on:change=move |event| {
                                                let level = event_target_value(&event);
                                                let target = for_level.clone();
                                                entries
                                                    .update(|held| {
                                                        if let Some(row)
                                                            = held.iter_mut().find(|row| row.principal_id == target)
                                                        {
                                                            row.level = level;
                                                        }
                                                    });
                                            }
                                        >
                                            <option value="view" selected=entry.level == "view">
                                                "参照"
                                            </option>
                                            <option value="edit" selected=entry.level == "edit">
                                                "編集"
                                            </option>
                                        </select>
                                    </td>
                                    <td>
                                        <button
                                            class="btn btn-text"
                                            aria-label=format!("{} を外す", entry.name)
                                            on:click=move |_| {
                                                let target = target.clone();
                                                entries
                                                    .update(|held| {
                                                        held.retain(|row| row.principal_id != target)
                                                    });
                                            }
                                        >
                                            "✕"
                                        </button>
                                    </td>
                                </tr>
                            }
                        }
                    </For>
                </tbody>
            </table>

            <div style="display: flex; justify-content: flex-end">
                <button class="btn btn-secondary" on:click=move |_| picking.set(true)>
                    "＋ 追加"
                </button>
            </div>

            <Show when=move || is_directory>
                <label class="checkbox" style="margin-top: var(--space-md)">
                    <input
                        type="checkbox"
                        prop:checked=move || apply_to_descendants.get()
                        on:change=move |event| {
                            apply_to_descendants.set(event_target_checked(&event))
                        }
                    />
                    <span>"配下のディレクトリ・ファイルにも同じ権限を適用する"</span>
                </label>
            </Show>

            <div class="modal-actions">
                <button class="btn btn-secondary" on:click=move |_| on_close.run(())>
                    "キャンセル"
                </button>
                <button class="btn btn-primary" on:click=save>
                    "保存"
                </button>
            </div>
        </Modal>

        // ACL の相手は自組織内に限る（screen_storage.md §5）。
        <Show when=move || picking.get()>
            <MemberPicker
                title="権限を与える相手を選択"
                kinds=vec![PrincipalKind::Department, PrincipalKind::User]
                scope=PickerScope::Organizations(
                    vec![organization.get_value()].into_iter().filter(|id| !id.is_empty()).collect(),
                )
                on_cancel=Callback::new(move |()| picking.set(false))
                on_confirm=Callback::new(move |picked: Vec<Selection>| add(picked))
            />
        </Show>

        <Show when=move || confirming.get().is_some()>
            <Modal
                title="確認"
                on_close=Callback::new(move |()| confirming.set(None))
            >
                <p>{move || confirming.get().unwrap_or_default()}</p>
                <div class="modal-actions">
                    <button
                        class="btn btn-secondary"
                        on:click=move |_| confirming.set(None)
                    >
                        "キャンセル"
                    </button>
                    <button class="btn btn-primary" on:click=move |_| write()>
                        "適用する"
                    </button>
                </div>
            </Modal>
        </Show>
    }
}

//! スペース設定（S-06-2）.
//!
//! The one thing this pane must never allow is a space nobody can administer:
//! both the dropdown (E-06-21) and the removal (E-06-22) refuse the move that
//! would leave no editor. The server checks again, since a screen can be
//! bypassed (`design/05_non_functional.md` §6.3).

use leptos::prelude::*;

use crate::components::{
    ConfirmDialog, ErrorState, ListSkeleton, MemberPicker, PickerScope, Selection, Toasts,
};
use crate::pages::admin::readable;
use crate::pages::chat::spaces::kind_word;
use crate::pages::chat::use_chat_state;
use crate::server_fns::chat::{delete_chat_space, get_space_settings, save_space_settings};
use crate::server_fns::views::{kind_icon, PrincipalKind, SpaceMemberRow, SpaceSettingsView};

/// The settings of one space.
#[component]
pub fn SpaceSettings(#[prop(into)] space_id: String, on_close: Callback<()>) -> impl IntoView {
    let id = StoredValue::new(space_id);
    let settings = Resource::new(
        move || id.get_value(),
        |id| async move { get_space_settings(id).await },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=5 /> }>
            // 読み込み中に捨てられても落ちないよう `.get()` で読む
            // （`conversation.rs` の同じ箇所を参照）。
            {move || settings.get().map(|loaded| match loaded {
                Ok(view) => view! { <SettingsForm view=view on_close=on_close /> }.into_any(),
                Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
            })}
        </Suspense>
    }
}

/// The editable form itself.
#[component]
fn SettingsForm(view: SpaceSettingsView, on_close: Callback<()>) -> impl IntoView {
    let chat = use_chat_state();
    let toasts = expect_context::<Toasts>();
    let space_id = StoredValue::new(view.space_id.clone());

    let name = RwSignal::new(view.name.clone());
    let members = RwSignal::new(view.members.clone());
    let picking = RwSignal::new(false);
    let confirming_delete = RwSignal::new(false);
    let error = RwSignal::new(Option::<String>::None);
    let saving = RwSignal::new(false);

    // Whether an edit entry would remain, which both the dropdown and the
    // removal consult before letting the change through.
    let editors_left = move |after: &[SpaceMemberRow]| after.iter().any(|row| row.level == "edit");

    let change_level = move |principal_id: String, level: String| {
        let mut after = members.get_untracked();
        if let Some(row) = after
            .iter_mut()
            .find(|row| row.principal_id == principal_id)
        {
            row.level = level;
        }
        if !editors_left(&after) {
            error.set(Some("編集権限を持つメンバーが必要です".to_string()));
            return;
        }
        error.set(None);
        members.set(after);
    };

    let remove = move |principal_id: String| {
        let after: Vec<SpaceMemberRow> = members
            .get_untracked()
            .into_iter()
            .filter(|row| row.principal_id != principal_id)
            .collect();
        if !editors_left(&after) {
            error.set(Some("編集権限を持つメンバーが必要です".to_string()));
            return;
        }
        error.set(None);
        members.set(after);
    };

    let save = move |_| {
        let wire = members
            .get_untracked()
            .iter()
            .map(|row| format!("{}:{}:{}", kind_word(row.kind), row.principal_id, row.level))
            .collect::<Vec<_>>()
            .join(",");
        let name = name.get_untracked();
        let id = space_id.get_value();
        saving.set(true);
        leptos::task::spawn_local(async move {
            match save_space_settings(id, name, wire).await {
                Ok(()) => {
                    chat.refresh();
                    toasts.success(cobalt_core::messages::SAVED);
                    on_close.run(());
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    let delete = move |()| {
        let id = space_id.get_value();
        leptos::task::spawn_local(async move {
            match delete_chat_space(id).await {
                Ok(()) => {
                    confirming_delete.set(false);
                    chat.current.set(None);
                    chat.refresh();
                    toasts.success(cobalt_core::messages::DELETED);
                    on_close.run(());
                }
                Err(failure) => {
                    confirming_delete.set(false);
                    toasts.error(readable(&failure));
                }
            }
        });
    };

    view! {
        <header class="main-header">
            <h2>"スペース設定"</h2>
            <button class="btn btn-text" title="閉じる" on:click=move |_| on_close.run(())>
                "✕"
            </button>
        </header>

        <div class="field">
            <span class="field-label">"スペースID"</span>
            <code>{view.space_id.clone()}</code>
        </div>

        <div class="field">
            <label class="field-label field-required" for="space-rename">"名称"</label>
            <input
                id="space-rename"
                class="input"
                maxlength="100"
                prop:value=move || name.get()
                on:input=move |event| name.set(event_target_value(&event))
            />
        </div>

        <div class="field">
            <span class="field-label">"メンバー"</span>
            <ul class="plain-list">
                {move || {
                    members
                        .get()
                        .into_iter()
                        .map(|row| {
                            let for_level = row.principal_id.clone();
                            let for_remove = row.principal_id.clone();
                            let level = row.level.clone();
                            view! {
                                <li class="member-row">
                                    <span aria-hidden="true">{kind_icon(row.kind)}</span>
                                    " "
                                    {row.name.clone()}
                                    <Show when=move || row.is_me>
                                        <span class="caption">"（自分）"</span>
                                    </Show>
                                    <select
                                        class="input"
                                        aria-label=format!("{} の権限", row.name)
                                        prop:value=level.clone()
                                        on:change={
                                            let id = for_level.clone();
                                            move |event| {
                                                change_level(id.clone(), event_target_value(&event))
                                            }
                                        }
                                    >
                                        <option value="view">"参照"</option>
                                        <option value="edit">"編集"</option>
                                    </select>
                                    <button
                                        class="btn btn-text"
                                        title="外す"
                                        on:click={
                                            let id = for_remove.clone();
                                            move |_| remove(id.clone())
                                        }
                                    >
                                        "✕"
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ul>
            <button class="btn btn-secondary" on:click=move |_| picking.set(true)>
                "＋ 追加"
            </button>
        </div>

        <Show when=move || error.get().is_some()>
            <p class="alert alert-error" role="alert">
                {move || error.get().unwrap_or_default()}
            </p>
        </Show>

        <div class="dialog-actions">
            <button class="btn btn-danger" on:click=move |_| confirming_delete.set(true)>
                "削除"
            </button>
            <button class="btn btn-secondary" on:click=move |_| on_close.run(())>
                "キャンセル"
            </button>
            <button class="btn btn-primary" prop:disabled=move || saving.get() on:click=save>
                "保存"
            </button>
        </div>

        // 越境メンバーも加えられる（screen_chat.md §7）。
        <Show when=move || picking.get()>
            <MemberPicker
                title="メンバーを選択"
                kinds=vec![
                    PrincipalKind::Organization,
                    PrincipalKind::Department,
                    PrincipalKind::User,
                ]
                scope=PickerScope::Own { allow_cross: true }
                on_cancel=Callback::new(move |()| picking.set(false))
                on_confirm=Callback::new(move |chosen: Vec<Selection>| {
                    members
                        .update(|held| {
                            for selection in chosen {
                                if held.iter().any(|row| row.principal_id == selection.id) {
                                    continue;
                                }
                                // 追加時の既定は参照（E-06-20）。
                                held.push(SpaceMemberRow {
                                    kind: selection.kind,
                                    principal_id: selection.id,
                                    name: selection.name,
                                    level: "view".to_string(),
                                    is_me: false,
                                });
                            }
                        });
                    picking.set(false);
                })
            />
        </Show>

        <Show when=move || confirming_delete.get()>
            <ConfirmDialog
                title="チャットスペースの削除"
                target=view.name.clone()
                confirm_label="削除する"
                on_confirm=Callback::new(delete)
                on_cancel=Callback::new(move |()| confirming_delete.set(false))
            >
                <p>"会話は残りますが、誰も開けなくなります。"</p>
            </ConfirmDialog>
        </Show>
    }
}

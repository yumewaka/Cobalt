//! メンバー管理（S-16-4）.
//!
//! The whole set is sent at once (`design/09_runtime_spec.md` の方針と同じ形):
//! the rule that matters — at least one manager — is about the set, and
//! sending changes one at a time would let an intermediate state break it.
//!
//! So the screen edits a local copy and submits it whole. Refusals come back
//! from the server, which is where the rule actually lives.

use leptos::prelude::*;

use crate::components::{MemberPicker, PickerScope, Selection, Toasts};
use crate::pages::admin::readable;
use crate::server_fns::projects::save_project_members;
use crate::server_fns::views::ProjectMemberView;

/// S-16-4.
#[component]
pub fn MemberPanel(
    project_id: String,
    members: Vec<ProjectMemberView>,
    is_manager: bool,
    on_changed: Callback<()>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let id = StoredValue::new(project_id);
    let held = RwSignal::new(members);
    let picking = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);

    let commit = move || {
        saving.set(true);
        error.set(None);
        let current = held.get_untracked();
        let managers = joined(&current, true);
        let plain = joined(&current, false);
        leptos::task::spawn_local(async move {
            match save_project_members(id.get_value(), managers, plain).await {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    on_changed.run(());
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
            saving.set(false);
        });
    };

    let toggle_role = move |user: String| {
        held.update(|list| {
            if let Some(found) = list.iter_mut().find(|member| member.user_id == user) {
                found.is_manager = !found.is_manager;
            }
        });
        commit();
    };
    let drop_member = move |user: String| {
        held.update(|list| list.retain(|member| member.user_id != user));
        commit();
    };

    view! {
        <h3 class="section-heading">"メンバー"</h3>
        <Show when=move || error.get().is_some()>
            <p class="alert alert-error">{move || error.get()}</p>
        </Show>

        <ul class="plain-list">
            <For
                each=move || held.get()
                key=|member| (member.user_id.clone(), member.is_manager)
                let:member
            >
                <li class="guest-request">
                    <span>
                        {if member.is_manager { "👑 " } else { "👤 " }}
                        {member.name.clone()}
                    </span>
                    <Show when={let allowed = is_manager; move || allowed}>
                        {
                            let switch = member.user_id.clone();
                            let removed = member.user_id.clone();
                            let label = if member.is_manager { "メンバーにする" } else { "マネージャーにする" };
                            view! {
                                <button
                                    class="btn btn-secondary btn-small"
                                    prop:disabled=move || saving.get()
                                    on:click=move |_| toggle_role(switch.clone())
                                >{label}</button>
                                <button
                                    class="btn btn-secondary btn-small"
                                    prop:disabled=move || saving.get()
                                    on:click=move |_| drop_member(removed.clone())
                                >"外す"</button>
                            }
                        }
                    </Show>
                </li>
            </For>
        </ul>

        <Show when={let allowed = is_manager; move || allowed}>
            <div class="dialog-actions">
                <button class="btn btn-secondary btn-small" on:click=move |_| picking.set(true)>
                    "＋メンバーを追加"
                </button>
            </div>
        </Show>

        <Show when=move || picking.get()>
            <MemberPicker
                title="メンバーを追加"
                kinds=vec![cobalt_core::models::common::PrincipalKind::User]
                // 越境しない。プロジェクトは組織の内側のもの（08_authz §12）。
                scope=PickerScope::Own { allow_cross: false }
                on_confirm=Callback::new(move |picked: Vec<Selection>| {
                    picking.set(false);
                    held.update(|list| {
                        for one in picked {
                            if list.iter().any(|member| member.user_id == one.id) {
                                continue;
                            }
                            list.push(ProjectMemberView {
                                user_id: one.id,
                                name: one.name,
                                is_manager: false,
                            });
                        }
                    });
                    commit();
                })
                on_cancel=Callback::new(move |()| picking.set(false))
            />
        </Show>
    }
}

/// Gather the identifiers of one role into the comma-separated form the server
/// function takes. Form encoding has no way to express an empty list, so the
/// two roles travel as two strings.
fn joined(members: &[ProjectMemberView], managers: bool) -> String {
    members
        .iter()
        .filter(|member| member.is_manager == managers)
        .map(|member| member.user_id.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(id: &str, is_manager: bool) -> ProjectMemberView {
        ProjectMemberView {
            user_id: id.to_string(),
            name: "誰か".to_string(),
            is_manager,
        }
    }

    #[test]
    fn the_two_roles_travel_apart() {
        let held = vec![
            member("USER-A", true),
            member("USER-B", false),
            member("USER-C", false),
        ];
        assert_eq!(joined(&held, true), "USER-A");
        assert_eq!(joined(&held, false), "USER-B,USER-C");
    }

    #[test]
    fn an_empty_role_is_an_empty_string() {
        let held = vec![member("USER-A", true)];
        assert_eq!(joined(&held, false), "");
    }
}

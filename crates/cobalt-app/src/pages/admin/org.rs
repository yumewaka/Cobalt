//! 組織・部署管理（S-03）.
//!
//! Pane 2 is the 組織→部署 tree, pane 3 the detail of whatever is selected.
//! Only what the viewer may act on is drawn: a control they are not entitled
//! to is absent, never disabled (`design/screen_common.md` §7).

use leptos::prelude::*;

use crate::components::{
    ConfirmDialog, EmptyState, ErrorState, ListSkeleton, PickerScope, Selection, Toasts,
};
use crate::pages::admin::{
    readable, use_expanded_nodes, AdminTabs, PickerAsk, PickerOutlet, PickerSlot,
};
use crate::server_fns::org::{
    add_department_grant, attach_department, create_department, create_organization,
    get_department_detail, get_org_tree, get_organization_detail, remove_grant,
    set_department_disabled, set_organization_disabled, update_department, update_organization,
};
use crate::server_fns::users::{add_affiliation, remove_affiliation};
use crate::server_fns::views::{
    DepartmentDetail, GrantSource, MemberKind, OrganizationDetail, PrincipalKind, TreeKind,
    TreeNode,
};

/// What pane 3 is showing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pane {
    /// Nothing picked yet.
    Empty,
    Organization(String),
    Department(String),
    /// Creating an organization.
    NewOrganization,
    /// Creating a department under `parent`, or directly under the
    /// organization when it is `None`.
    NewDepartment {
        organization: String,
        parent: Option<String>,
    },
}

/// S-03.
#[component]
pub fn OrgAdminPage() -> impl IntoView {
    // 選択画面は**この階層で描く**。`<Suspense>` の内側に置くと、検索の
    // たびに囲いごと作り直されてモーダルが外れる（不具合報告 2026-09-12）。
    let picker = PickerSlot(RwSignal::new(None));
    provide_context(picker);
    let pane = RwSignal::new(Pane::Empty);
    let filter = RwSignal::new(String::new());
    // Bumped after every change so the tree and the detail refetch together.
    let revision = RwSignal::new(0_u32);

    let tree = Resource::new(
        move || revision.get(),
        |_| async move { get_org_tree().await },
    );

    view! {
        <aside class="pane-list">
            <AdminTabs current="org" />
            <div class="list-filter">
                <input
                    class="input"
                    type="search"
                    placeholder="絞り込み"
                    aria-label="組織・部署の絞り込み"
                    prop:value=move || filter.get()
                    on:input=move |event| filter.set(event_target_value(&event))
                />
            </div>
            <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
                {move || tree.get().map(|__loaded| {
                    match __loaded {
                        Ok(nodes) if nodes.is_empty() => {
                            view! { <EmptyState /> }.into_any()
                        }
                        Ok(nodes) => {
                            view! {
                                <ul class="list">
                                    {nodes
                                        .into_iter()
                                        .map(|node| {
                                            view! {
                                                <TreeBranch node=node depth=0 pane=pane filter=filter />
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            }
                                .into_any()
                        }
                        Err(_) => {
                            view! { <ErrorState on_retry=Callback::new(move |()| tree.refetch()) /> }
                                .into_any()
                        }
                    }
                })}
            </Suspense>
            <div class="list-footer">
                <button
                    class="btn btn-secondary"
                    on:click=move |_| pane.set(Pane::NewOrganization)
                >
                    "＋ 組織"
                </button>
            </div>
        </aside>

        <main class="pane-main">
            {move || {
                let revision = revision;
                match pane.get() {
                    Pane::Empty => {
                        view! {
                            <div class="state-block">
                                <p>"左の一覧から組織または部署を選択してください"</p>
                            </div>
                        }
                            .into_any()
                    }
                    Pane::Organization(id) => {
                        view! { <OrganizationPane id=id pane=pane revision=revision /> }.into_any()
                    }
                    Pane::Department(id) => {
                        view! { <DepartmentPane id=id pane=pane revision=revision /> }.into_any()
                    }
                    Pane::NewOrganization => {
                        view! { <NewOrganizationForm pane=pane revision=revision /> }.into_any()
                    }
                    Pane::NewDepartment { organization, parent } => {
                        view! {
                            <NewDepartmentForm
                                organization=organization
                                parent=parent
                                pane=pane
                                revision=revision
                            />
                        }
                            .into_any()
                    }
                }
            }}
        </main>

        // **`<Suspense>` の外**で描く。中に置くと、検索のたびに囲いごと
        // 作り直されてモーダルが DOM から外れ、入力の焦点が飛ぶ
        //（不具合報告 2026-09-12）。
        <PickerOutlet picker=picker />
    }
}

/// One branch of the tree, drawn recursively.
///
/// The return type is spelled out rather than left opaque: a component that
/// renders itself cannot have its own type inferred from its body.
#[component]
fn TreeBranch(
    node: TreeNode,
    depth: usize,
    pane: RwSignal<Pane>,
    filter: RwSignal<String>,
) -> AnyView {
    let expanded = use_expanded_nodes();
    let id = node.id.clone();
    let has_children = !node.children.is_empty();
    let is_open = Memo::new({
        let id = id.clone();
        move |_| expanded.is_open(&id)
    });

    // A branch stays visible when it or anything below it matches, so a hit
    // deep in the tree is still reachable.
    let matches = Memo::new({
        let node = node.clone();
        move |_| {
            let needle = filter.get().trim().to_lowercase();
            needle.is_empty() || subtree_matches(&node, &needle)
        }
    });

    let selected_id = StoredValue::new(id.clone());
    let selected_kind = node.kind;
    let selected = move || match (selected_kind, pane.get()) {
        (TreeKind::Organization, Pane::Organization(open)) => open == selected_id.get_value(),
        (TreeKind::Department, Pane::Department(open)) => open == selected_id.get_value(),
        _ => false,
    };

    // Held in a `StoredValue` so the handlers stay `Copy`, which is what lets
    // them be created afresh on every render of the branch.
    let node_id = StoredValue::new(id.clone());
    let kind = node.kind;
    let select = move |_| {
        let id = node_id.get_value();
        pane.set(match kind {
            TreeKind::Organization => Pane::Organization(id),
            TreeKind::Department => Pane::Department(id),
        })
    };
    let toggle = move |event: leptos::ev::MouseEvent| {
        event.stop_propagation();
        expanded.toggle(&node_id.get_value());
    };

    let icon = match node.kind {
        TreeKind::Organization => "🏢",
        TreeKind::Department => "📁",
    };
    let label = if node.disabled {
        format!("{}{}", node.name, cobalt_core::messages::DELETED_SUFFIX)
    } else {
        node.name.clone()
    };
    let children = StoredValue::new(node.children.clone());
    let indent = format!("padding-left: calc(var(--space-md) + {depth} * var(--space-md))");

    let is_disabled = node.disabled;
    view! {
        <Show when=move || matches.get()>
            <li>
                <div
                    class="list-row"
                    class:list-row-selected=selected
                    class:muted=move || is_disabled
                    style=indent.clone()
                    role="button"
                    tabindex="0"
                    on:click=select
                >
                    <Show
                        when=move || has_children
                        fallback=|| view! { <span style="width: 1em"></span> }
                    >
                        <button
                            class="btn btn-text"
                            style="padding: 0"
                            aria-label="開閉"
                            on:click=toggle
                        >
                            {move || if is_open.get() { "▾" } else { "▸" }}
                        </button>
                    </Show>
                    <span aria-hidden="true">{icon}</span>
                    <span>{label.clone()}</span>
                </div>
                <Show when=move || has_children && is_open.get()>
                    <ul class="list" style="overflow: visible">
                        {children
                            .get_value()
                            .into_iter()
                            .map(|child| {
                                view! {
                                    <TreeBranch
                                        node=child
                                        depth=depth + 1
                                        pane=pane
                                        filter=filter
                                    />
                                }
                            })
                            .collect_view()}
                    </ul>
                </Show>
            </li>
        </Show>
    }
    .into_any()
}

/// Whether a branch or anything under it matches the filter.
fn subtree_matches(node: &TreeNode, needle: &str) -> bool {
    node.name.to_lowercase().contains(needle)
        || node
            .children
            .iter()
            .any(|child| subtree_matches(child, needle))
}

/// The detail pane for an organization.
#[component]
fn OrganizationPane(id: String, pane: RwSignal<Pane>, revision: RwSignal<u32>) -> impl IntoView {
    let key = id.clone();
    let detail = Resource::new(
        move || (key.clone(), revision.get()),
        |(id, _)| async move { get_organization_detail(id).await },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=5 /> }>
            {move || detail.get().map(|__loaded| {
                match __loaded {
                    Ok(organization) => {
                        view! {
                            <OrganizationDetailView
                                organization=organization
                                pane=pane
                                revision=revision
                            />
                        }
                            .into_any()
                    }
                    Err(error) => {
                        view! { <ErrorState message=readable(&error) /> }.into_any()
                    }
                }
            })}
        </Suspense>
    }
}

/// Viewing and editing one organization.
#[component]
fn OrganizationDetailView(
    organization: OrganizationDetail,
    pane: RwSignal<Pane>,
    revision: RwSignal<u32>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let editing = RwSignal::new(false);
    let name = RwSignal::new(organization.name.clone());
    let mailing_list = RwSignal::new(organization.mailing_list.clone().unwrap_or_default());
    let error = RwSignal::new(Option::<String>::None);
    let confirming = RwSignal::new(false);

    // `StoredValue` keeps the handlers `Copy`, so the view can use each of
    // them in more than one place.
    let stored_id = StoredValue::new(organization.id.clone());
    let display_name = if organization.disabled {
        format!(
            "{}{}",
            organization.name,
            cobalt_core::messages::DELETED_SUFFIX
        )
    } else {
        organization.name.clone()
    };

    let save = {
        move |_| {
            let id = stored_id.get_value();
            leptos::task::spawn_local(async move {
                match update_organization(id, name.get_untracked(), mailing_list.get_untracked())
                    .await
                {
                    Ok(()) => {
                        error.set(None);
                        editing.set(false);
                        revision.update(|value| *value += 1);
                        toasts.success(cobalt_core::messages::SAVED);
                    }
                    Err(failure) => error.set(Some(readable(&failure))),
                }
            });
        }
    };

    let set_disabled = {
        move |disabled: bool| {
            let id = stored_id.get_value();
            leptos::task::spawn_local(async move {
                match set_organization_disabled(id, disabled).await {
                    Ok(()) => {
                        confirming.set(false);
                        revision.update(|value| *value += 1);
                        toasts.success(if disabled {
                            cobalt_core::messages::DELETED
                        } else {
                            "再有効化しました"
                        });
                    }
                    Err(failure) => {
                        confirming.set(false);
                        toasts.error(readable(&failure));
                    }
                }
            });
        }
    };

    let disable = set_disabled;
    let enable = set_disabled;
    let organization_id = organization.id.clone();
    let can_edit = organization.can_edit;
    let can_delete = organization.can_delete;
    let can_create_department = organization.can_create_department;
    let can_manage_members = organization.can_manage_members;
    let disabled = organization.disabled;

    view! {
        <div style="display: flex; align-items: center; gap: var(--space-md)">
            <h1 class="pane-title" style="margin: 0; flex: 1">
                {display_name}
            </h1>
            <Show when=move || can_edit && !editing.get() && !disabled>
                <button class="btn btn-secondary" on:click=move |_| editing.set(true)>
                    "編集"
                </button>
            </Show>
        </div>

        <Show when=move || organization.is_system_admin_org>
            <p class="alert" style="margin-bottom: var(--space-md)">
                "「管理者」組織は名称・削除・部署の作成を変更できません。メンバーの追加と削除のみ行えます。"
            </p>
        </Show>

        <Show when=move || error.get().is_some()>
            <p class="alert alert-error" role="alert">
                {move || error.get().unwrap_or_default()}
            </p>
        </Show>

        <Show
            when=move || editing.get()
            fallback={
                let organization = organization.clone();
                move || {
                    view! {
                        <dl>
                            <Field label="組織ID" value=organization.id.clone() mono=true />
                            <Field label="組織名" value=organization.name.clone() />
                            <Field
                                label="メーリングリスト"
                                value=organization
                                    .mailing_list
                                    .clone()
                                    .unwrap_or_else(|| "（未設定）".to_string())
                            />
                        </dl>
                    }
                }
            }
        >
            <div class="field">
                <label class="field-label field-required" for="org-name">
                    "組織名"
                </label>
                <input
                    id="org-name"
                    class="input"
                    prop:value=move || name.get()
                    on:input=move |event| name.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="org-ml">
                    "メーリングリストアドレス"
                </label>
                <input
                    id="org-ml"
                    class="input"
                    prop:value=move || mailing_list.get()
                    on:input=move |event| mailing_list.set(event_target_value(&event))
                />
            </div>
            <div class="modal-actions" style="justify-content: flex-start">
                <button class="btn btn-primary" on:click=save>
                    "保存"
                </button>
                <button class="btn btn-secondary" on:click=move |_| editing.set(false)>
                    "キャンセル"
                </button>
            </div>
        </Show>

        <hr style="border: none; border-top: 1px solid var(--color-border); margin: var(--space-lg) 0" />

        <MemberSection
            members=organization.members.clone()
            organization=organization_id.clone()
            department=None
            can_manage=can_manage_members
            pane=pane
            revision=revision
        />

        <Show when=move || can_create_department>
            <button
                class="btn btn-secondary"
                style="margin-top: var(--space-lg)"
                on:click={
                    let organization = organization_id.clone();
                    move |_| {
                        pane
                            .set(Pane::NewDepartment {
                                organization: organization.clone(),
                                parent: None,
                            })
                    }
                }
            >
                "＋ 部署"
            </button>
        </Show>

        <Show when=move || can_delete && !disabled>
            <div style="margin-top: var(--space-xl)">
                <button class="btn btn-danger" on:click=move |_| confirming.set(true)>
                    "削除"
                </button>
            </div>
        </Show>
        <Show when=move || can_delete && disabled>
            <div style="margin-top: var(--space-xl)">
                <button
                    class="btn btn-secondary"
                    on:click=move |_| enable(false)
                >
                    "再有効化"
                </button>
            </div>
        </Show>

        <Show when=move || confirming.get()>
            <ConfirmDialog
                title="組織を削除しますか？"
                target=format!("対象: {}", organization.name)
                confirm_label="削除する"
                on_confirm=Callback::new(move |()| disable(true))
                on_cancel=Callback::new(move |()| confirming.set(false))
            >
                <p class="caption">
                    "配下の部署も併せて無効化されます。所属ユーザが他に組織を持たない場合は削除できません。"
                </p>
            </ConfirmDialog>
        </Show>
    }
}

/// The detail pane for a department.
#[component]
fn DepartmentPane(id: String, pane: RwSignal<Pane>, revision: RwSignal<u32>) -> impl IntoView {
    let key = id.clone();
    let detail = Resource::new(
        move || (key.clone(), revision.get()),
        |(id, _)| async move { get_department_detail(id).await },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=5 /> }>
            {move || detail.get().map(|__loaded| {
                match __loaded {
                    Ok(department) => {
                        view! {
                            <DepartmentDetailView
                                department=department
                                pane=pane
                                revision=revision
                            />
                        }
                            .into_any()
                    }
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// Viewing and editing one department.
#[component]
fn DepartmentDetailView(
    department: DepartmentDetail,
    pane: RwSignal<Pane>,
    revision: RwSignal<u32>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let editing = RwSignal::new(false);
    let name = RwSignal::new(department.name.clone());
    let mailing_list = RwSignal::new(department.mailing_list.clone().unwrap_or_default());
    let extra_info = RwSignal::new(department.extra_info.clone().unwrap_or_default());
    let error = RwSignal::new(Option::<String>::None);
    let confirming = RwSignal::new(false);
    let cascade = RwSignal::new(true);

    let stored_id = StoredValue::new(department.id.clone());
    let stored_parent = StoredValue::new(department.parent_id.clone().unwrap_or_default());
    let display_name = if department.disabled {
        format!(
            "{}{}",
            department.name,
            cobalt_core::messages::DELETED_SUFFIX
        )
    } else {
        department.name.clone()
    };

    let save = {
        move |_| {
            let id = stored_id.get_value();
            let parent_id = stored_parent.get_value();
            leptos::task::spawn_local(async move {
                match update_department(
                    id,
                    name.get_untracked(),
                    parent_id,
                    mailing_list.get_untracked(),
                    extra_info.get_untracked(),
                )
                .await
                {
                    Ok(()) => {
                        error.set(None);
                        editing.set(false);
                        revision.update(|value| *value += 1);
                        toasts.success(cobalt_core::messages::SAVED);
                    }
                    Err(failure) => error.set(Some(readable(&failure))),
                }
            });
        }
    };

    let set_disabled = {
        move |disabled: bool| {
            let id = stored_id.get_value();
            let with_children = cascade.get_untracked();
            leptos::task::spawn_local(async move {
                match set_department_disabled(id, disabled, with_children).await {
                    Ok(()) => {
                        confirming.set(false);
                        revision.update(|value| *value += 1);
                        toasts.success(if disabled {
                            cobalt_core::messages::DELETED
                        } else {
                            "再有効化しました"
                        });
                    }
                    Err(failure) => {
                        confirming.set(false);
                        toasts.error(readable(&failure));
                    }
                }
            });
        }
    };
    let disable = set_disabled;
    let enable = set_disabled;

    let can_edit = department.can_edit;
    let disabled = department.disabled;
    let organization_id = department.organization_id.clone();
    let department_id = department.id.clone();

    view! {
        <div style="display: flex; align-items: center; gap: var(--space-md)">
            <h1 class="pane-title" style="margin: 0; flex: 1">
                {display_name}
            </h1>
            <Show when=move || can_edit && !editing.get() && !disabled>
                <button class="btn btn-secondary" on:click=move |_| editing.set(true)>
                    "編集"
                </button>
            </Show>
        </div>

        <Show when=move || error.get().is_some()>
            <p class="alert alert-error" role="alert">
                {move || error.get().unwrap_or_default()}
            </p>
        </Show>

        <Show
            when=move || editing.get()
            fallback={
                let department = department.clone();
                move || {
                    view! {
                        <dl>
                            <Field label="部署ID" value=department.id.clone() mono=true />
                            <Field label="部署名" value=department.name.clone() />
                            <Field
                                label="所属組織"
                                value=format!("{}（変更不可）", department.organization_name)
                            />
                            <Field
                                label="親部署"
                                value=department
                                    .parent_path
                                    .clone()
                                    .unwrap_or_else(|| "（組織直下）".to_string())
                            />
                            <Field
                                label="メーリングリスト"
                                value=department
                                    .mailing_list
                                    .clone()
                                    .unwrap_or_else(|| "（未設定）".to_string())
                            />
                            <Field
                                label="付加情報"
                                value=department
                                    .extra_info
                                    .clone()
                                    .unwrap_or_else(|| "（未設定）".to_string())
                            />
                        </dl>
                    }
                }
            }
        >
            <div class="field">
                <label class="field-label field-required" for="dept-name">
                    "部署名"
                </label>
                <input
                    id="dept-name"
                    class="input"
                    prop:value=move || name.get()
                    on:input=move |event| name.set(event_target_value(&event))
                />
            </div>
            // 所属組織は作成後に変えられないため、編集モードでも入力させない
            // （screen_org.md E-03-08）。
            <div class="field">
                <label class="field-label">"所属組織"</label>
                <input class="input" disabled prop:value=department.organization_name.clone() />
            </div>
            <div class="field">
                <label class="field-label" for="dept-ml">
                    "メーリングリストアドレス"
                </label>
                <input
                    id="dept-ml"
                    class="input"
                    prop:value=move || mailing_list.get()
                    on:input=move |event| mailing_list.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="dept-extra">
                    "付加情報"
                </label>
                <input
                    id="dept-extra"
                    class="input"
                    prop:value=move || extra_info.get()
                    on:input=move |event| extra_info.set(event_target_value(&event))
                />
            </div>
            <div class="modal-actions" style="justify-content: flex-start">
                <button class="btn btn-primary" on:click=save>
                    "保存"
                </button>
                <button class="btn btn-secondary" on:click=move |_| editing.set(false)>
                    "キャンセル"
                </button>
            </div>
        </Show>

        <hr style="border: none; border-top: 1px solid var(--color-border); margin: var(--space-lg) 0" />

        <MemberSection
            members=department.members.clone()
            organization=organization_id.clone()
            department=Some(department_id.clone())
            can_manage=can_edit
            pane=pane
            revision=revision
        />

        <hr style="border: none; border-top: 1px solid var(--color-border); margin: var(--space-lg) 0" />

        <GrantSection
            title="この部署が持つ管理権限"
            grants=department.grants.clone()
            organizations=vec![organization_id.clone()]
            holder_department=Some(department_id.clone())
            holder_user=None
            can_manage=can_edit
            revision=revision
        />

        <Show when=move || can_edit>
            <button
                class="btn btn-secondary"
                style="margin-top: var(--space-lg)"
                on:click={
                    let organization = organization_id.clone();
                    let parent = department_id.clone();
                    move |_| {
                        pane
                            .set(Pane::NewDepartment {
                                organization: organization.clone(),
                                parent: Some(parent.clone()),
                            })
                    }
                }
            >
                "＋ 子部署"
            </button>
        </Show>

        <Show when=move || can_edit && !disabled>
            <div style="margin-top: var(--space-xl)">
                <button class="btn btn-danger" on:click=move |_| confirming.set(true)>
                    "削除"
                </button>
            </div>
        </Show>
        <Show when=move || can_edit && disabled>
            <div style="margin-top: var(--space-xl)">
                <button
                    class="btn btn-secondary"
                    on:click=move |_| enable(false)
                >
                    "再有効化"
                </button>
            </div>
        </Show>

        <Show when=move || confirming.get()>
            <ConfirmDialog
                title="部署を削除しますか？"
                target=format!("対象: {}", department.name)
                confirm_label="削除する"
                on_confirm=Callback::new(move |()| disable(true))
                on_cancel=Callback::new(move |()| confirming.set(false))
            >
                <label class="checkbox">
                    <input
                        type="checkbox"
                        prop:checked=move || cascade.get()
                        on:change=move |event| cascade.set(event_target_checked(&event))
                    />
                    <span>"配下の子部署も併せて無効化する"</span>
                </label>
                <p class="caption">
                    "所属していたユーザは、その組織の直下所属に移ります。"
                </p>
            </ConfirmDialog>
        </Show>
    }
}

/// One read-only field of a detail pane.
#[component]
fn Field(
    #[prop(into)] label: String,
    #[prop(into)] value: String,
    #[prop(optional)] mono: bool,
) -> impl IntoView {
    view! {
        <div style="display: flex; gap: var(--space-md); margin-bottom: var(--space-sm)">
            <dt class="caption" style="width: 8em; flex-shrink: 0">
                {label}
            </dt>
            <dd style="margin: 0" class=move || if mono { "mono" } else { "" }>
                {value}
            </dd>
        </div>
    }
}

/// The メンバー list, with the add and remove operations (C-03-05, C-03-06).
#[component]
fn MemberSection(
    members: Vec<crate::server_fns::views::MemberRow>,
    organization: String,
    department: Option<String>,
    can_manage: bool,
    pane: RwSignal<Pane>,
    revision: RwSignal<u32>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let picker = expect_context::<PickerSlot>();
    let no_members = members.is_empty();
    let stored_organization = StoredValue::new(organization.clone());
    let stored_department = StoredValue::new(department.clone().unwrap_or_default());

    // What the picker hands back: people join by affiliation, departments by
    // being re-parented here (`design/screen_org.md` E-03-10).
    let add = move |picked: Vec<Selection>| {
        let organization = stored_organization.get_value();
        let department = stored_department.get_value();
        leptos::task::spawn_local(async move {
            let mut failures = Vec::new();
            for selection in picked {
                let outcome = match selection.kind {
                    PrincipalKind::User => {
                        add_affiliation(selection.id, organization.clone(), department.clone())
                            .await
                    }
                    PrincipalKind::Department => {
                        attach_department(selection.id, department.clone(), organization.clone())
                            .await
                    }
                    PrincipalKind::Organization => continue,
                };
                if let Err(failure) = outcome {
                    failures.push(format!("{}: {}", selection.name, readable(&failure)));
                }
            }
            revision.update(|value| *value += 1);
            if failures.is_empty() {
                toasts.success("メンバーを追加しました");
            } else {
                toasts.error(failures.join(" / "));
            }
        });
    };

    let remove = move |affiliation_id: String| {
        leptos::task::spawn_local(async move {
            match remove_affiliation(affiliation_id).await {
                Ok(()) => {
                    revision.update(|value| *value += 1);
                    toasts.success("メンバーから外しました");
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <div style="display: flex; align-items: center; gap: var(--space-md)">
            <h2 class="section-heading" style="margin: 0; flex: 1">
                "メンバー"
            </h2>
            <Show when=move || can_manage>
                <button
                    class="btn btn-secondary"
                    on:click=move |_| {
                        picker
                            .ask(PickerAsk {
                                title: "メンバーを選択".to_string(),
                                kinds: vec![PrincipalKind::User, PrincipalKind::Department],
                                // 部署はこの組織のものだけ、ユーザは見える範囲すべて
                                // から。越境不可（`design/screen_search.md` §7）。
                                scope: PickerScope::AddingTo(stored_organization.get_value()),
                                on_confirm: Callback::new(move |picked| add(picked)),
                            })
                    }
                >
                    "＋ 追加"
                </button>
            </Show>
        </div>

        <Show when=move || no_members>
            <p class="muted">"メンバーはいません"</p>
        </Show>
        <ul class="list" style="overflow: visible">
            {members
                .into_iter()
                .map(|member| {
                    let icon = match member.kind {
                        MemberKind::Department => "📁",
                        MemberKind::User => "👤",
                    };
                    let name = if member.disabled {
                        format!("{}{}", member.name, cobalt_core::messages::DELETED_SUFFIX)
                    } else {
                        member.name.clone()
                    };
                    let removable = can_manage && member.affiliation_id.is_some();
                    let affiliation = member.affiliation_id.clone().unwrap_or_default();
                    let target = member.id.clone();
                    let is_department = member.kind == MemberKind::Department;
                    let is_disabled = member.disabled;
                    view! {
                        <li class="list-row" class:muted=move || is_disabled>
                            <span aria-hidden="true">{icon}</span>
                            <span style="flex: 1">{name}</span>
                            {member
                                .note
                                .clone()
                                .map(|note| view! { <span class="caption">{note}</span> })}
                            <Show when=move || is_department>
                                <button
                                    class="btn btn-text"
                                    on:click={
                                        let target = target.clone();
                                        move |_| pane.set(Pane::Department(target.clone()))
                                    }
                                >
                                    "開く"
                                </button>
                            </Show>
                            <Show when=move || removable>
                                <button
                                    class="btn btn-text"
                                    on:click={
                                        let affiliation = affiliation.clone();
                                        move |_| remove(affiliation.clone())
                                    }
                                >
                                    "外す"
                                </button>
                            </Show>
                        </li>
                    }
                })
                .collect_view()}
        </ul>

    }
}

/// A 管理権限 list with its add and remove operations.
#[component]
pub fn GrantSection(
    #[prop(into)] title: String,
    grants: Vec<crate::server_fns::views::GrantRow>,
    /// The organizations whose departments may be chosen as targets: the one
    /// department's own for S-03, and every organization the person belongs to
    /// for S-04 (`design/screen_search.md` §7).
    organizations: Vec<String>,
    /// Set when the holder is a department (S-03).
    holder_department: Option<String>,
    /// Set when the holder is a person (S-04).
    holder_user: Option<String>,
    can_manage: bool,
    revision: RwSignal<u32>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let picker = expect_context::<PickerSlot>();
    let include_descendants = RwSignal::new(true);
    let no_grants = grants.is_empty();
    let stored_holder_department = StoredValue::new(holder_department.clone());
    let stored_holder_user = StoredValue::new(holder_user.clone());
    let stored_organizations = StoredValue::new(organizations.clone());

    let add = move |picked: Vec<Selection>| {
        let holder_department = stored_holder_department.get_value();
        let holder_user = stored_holder_user.get_value();
        let descendants = include_descendants.get_untracked();
        leptos::task::spawn_local(async move {
            let mut failures = Vec::new();
            for selection in picked {
                let outcome = if let Some(department) = holder_department.clone() {
                    add_department_grant(department, selection.id, descendants).await
                } else if let Some(user) = holder_user.clone() {
                    crate::server_fns::users::add_user_grant(user, selection.id, descendants).await
                } else {
                    continue;
                };
                if let Err(failure) = outcome {
                    failures.push(format!("{}: {}", selection.name, readable(&failure)));
                }
            }
            revision.update(|value| *value += 1);
            if failures.is_empty() {
                toasts.success("管理権限を付与しました");
            } else {
                toasts.error(failures.join(" / "));
            }
        });
    };

    let revoke = move |grant_id: String| {
        leptos::task::spawn_local(async move {
            match remove_grant(grant_id).await {
                Ok(()) => {
                    revision.update(|value| *value += 1);
                    toasts.success("管理権限を剥奪しました");
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <div style="display: flex; align-items: center; gap: var(--space-md)">
            <h2 class="section-heading" style="margin: 0; flex: 1">
                {title}
            </h2>
            <Show when=move || can_manage>
                <button
                    class="btn btn-secondary"
                    on:click=move |_| {
                        picker
                            .ask(PickerAsk {
                                title: "管理権限の対象部署を選択".to_string(),
                                kinds: vec![PrincipalKind::Department],
                                scope: PickerScope::Organizations(
                                    stored_organizations.get_value(),
                                ),
                                on_confirm: Callback::new(move |picked| add(picked)),
                            })
                    }
                >
                    "＋ 追加"
                </button>
            </Show>
        </div>

        <Show when=move || no_grants>
            <p class="muted">"管理権限はありません"</p>
        </Show>
        <ul class="list" style="overflow: visible">
            {grants
                .into_iter()
                .map(|grant| {
                    let inherited = matches!(grant.source, GrantSource::Inherited { .. });
                    let from = match &grant.source {
                        GrantSource::Inherited { department_name, .. } => {
                            Some(format!("部署から継承：{department_name}"))
                        }
                        GrantSource::Direct => None,
                    };
                    let scope = if grant.include_descendants {
                        "（配下含む）"
                    } else {
                        ""
                    };
                    let id = grant.id.clone();
                    view! {
                        <li class="list-row">
                            <span aria-hidden="true">"📁"</span>
                            <span style="flex: 1">
                                {format!("{}{}", grant.target_department_path, scope)}
                            </span>
                            {from.map(|note| view! { <span class="caption">{note}</span> })}
                            <Show when=move || can_manage && !inherited>
                                <button
                                    class="btn btn-text"
                                    on:click={
                                        let id = id.clone();
                                        move |_| revoke(id.clone())
                                    }
                                >
                                    "剥奪"
                                </button>
                            </Show>
                        </li>
                    }
                })
                .collect_view()}
        </ul>

        // 配下を含めるかは選ぶ前に決めておく。ピッカーは対象を選ぶだけの
        // 部品なので、付与の条件はここに置く。
        <Show when=move || can_manage>
            <label class="checkbox" style="margin-top: var(--space-sm)">
                <input
                    type="checkbox"
                    prop:checked=move || include_descendants.get()
                    on:change=move |event| include_descendants.set(event_target_checked(&event))
                />
                <span>"追加する権限は配下の部署も含める"</span>
            </label>
        </Show>

    }
}

/// The organization creation form (E-03-03 / E-03-04).
#[component]
fn NewOrganizationForm(pane: RwSignal<Pane>, revision: RwSignal<u32>) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let name = RwSignal::new(String::new());
    let mailing_list = RwSignal::new(String::new());
    let error = RwSignal::new(Option::<String>::None);

    let save = move |_| {
        leptos::task::spawn_local(async move {
            match create_organization(name.get_untracked(), mailing_list.get_untracked()).await {
                Ok(id) => {
                    error.set(None);
                    revision.update(|value| *value += 1);
                    pane.set(Pane::Organization(id));
                    toasts.success("組織を作成しました");
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
        });
    };

    view! {
        <h1 class="pane-title">"組織の作成"</h1>
        <Show when=move || error.get().is_some()>
            <p class="alert alert-error" role="alert">
                {move || error.get().unwrap_or_default()}
            </p>
        </Show>
        <div class="field">
            <label class="field-label field-required" for="new-org-name">
                "組織名"
            </label>
            <input
                id="new-org-name"
                class="input"
                autofocus
                prop:value=move || name.get()
                on:input=move |event| name.set(event_target_value(&event))
            />
            <span class="caption">
                "Webストレージのディレクトリ名になります。\\ / : * ? \" < > | は使用できません。"
            </span>
        </div>
        <div class="field">
            <label class="field-label" for="new-org-ml">
                "メーリングリストアドレス"
            </label>
            <input
                id="new-org-ml"
                class="input"
                prop:value=move || mailing_list.get()
                on:input=move |event| mailing_list.set(event_target_value(&event))
            />
        </div>
        <div class="modal-actions" style="justify-content: flex-start">
            <button class="btn btn-primary" on:click=save>
                "保存"
            </button>
            <button class="btn btn-secondary" on:click=move |_| pane.set(Pane::Empty)>
                "キャンセル"
            </button>
        </div>
    }
}

/// The department creation form (E-03-06 / E-03-07).
#[component]
fn NewDepartmentForm(
    organization: String,
    parent: Option<String>,
    pane: RwSignal<Pane>,
    revision: RwSignal<u32>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let name = RwSignal::new(String::new());
    let mailing_list = RwSignal::new(String::new());
    let extra_info = RwSignal::new(String::new());
    let error = RwSignal::new(Option::<String>::None);

    let save = {
        let organization = organization.clone();
        let parent = parent.clone();
        move |_| {
            let organization = organization.clone();
            let parent = parent.clone().unwrap_or_default();
            leptos::task::spawn_local(async move {
                match create_department(
                    organization,
                    parent,
                    name.get_untracked(),
                    mailing_list.get_untracked(),
                    extra_info.get_untracked(),
                )
                .await
                {
                    Ok(id) => {
                        error.set(None);
                        revision.update(|value| *value += 1);
                        pane.set(Pane::Department(id));
                        toasts.success("部署を作成しました");
                    }
                    Err(failure) => error.set(Some(readable(&failure))),
                }
            });
        }
    };

    view! {
        <h1 class="pane-title">"部署の作成"</h1>
        <Show when=move || error.get().is_some()>
            <p class="alert alert-error" role="alert">
                {move || error.get().unwrap_or_default()}
            </p>
        </Show>
        <div class="field">
            <label class="field-label field-required" for="new-dept-name">
                "部署名"
            </label>
            <input
                id="new-dept-name"
                class="input"
                autofocus
                prop:value=move || name.get()
                on:input=move |event| name.set(event_target_value(&event))
            />
        </div>
        <div class="field">
            <label class="field-label" for="new-dept-ml">
                "メーリングリストアドレス"
            </label>
            <input
                id="new-dept-ml"
                class="input"
                prop:value=move || mailing_list.get()
                on:input=move |event| mailing_list.set(event_target_value(&event))
            />
        </div>
        <div class="field">
            <label class="field-label" for="new-dept-extra">
                "付加情報"
            </label>
            <input
                id="new-dept-extra"
                class="input"
                prop:value=move || extra_info.get()
                on:input=move |event| extra_info.set(event_target_value(&event))
            />
        </div>
        <div class="modal-actions" style="justify-content: flex-start">
            <button class="btn btn-primary" on:click=save>
                "保存"
            </button>
            <button class="btn btn-secondary" on:click=move |_| pane.set(Pane::Empty)>
                "キャンセル"
            </button>
        </div>
    }
}

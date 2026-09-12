//! ユーザ管理・管理権限（S-04）.
//!
//! Pane 2 lists the people of one organization, pane 3 shows and edits one of
//! them. Only people within the viewer's administrative reach appear at all
//! (`design/screen_user.md` §1).

use leptos::prelude::*;

use crate::components::{
    ConfirmDialog, EmptyState, ErrorState, ListSkeleton, Modal, PickerScope, Selection, Toasts,
};
use crate::pages::admin::org::GrantSection;
use crate::pages::admin::{readable, AdminTabs, PickerAsk, PickerOutlet, PickerSlot};
use crate::server_fns::org::{list_department_options, list_managed_organizations};
use crate::server_fns::users::{
    add_affiliation, get_user_detail, list_users, register_user, reissue_password,
    remove_affiliation, set_user_disabled, update_user,
};
use crate::server_fns::views::{PrincipalKind, TemporaryPassword, UserDetail};

/// What pane 3 is showing.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pane {
    Empty,
    User(String),
    NewUser,
}

/// S-04.
#[component]
pub fn UserAdminPage() -> impl IntoView {
    // 選択画面は**この階層で描く**。`<Suspense>` の内側に置くと、検索の
    // たびに囲いごと作り直されてモーダルが外れる（不具合報告 2026-09-12）。
    let picker = PickerSlot(RwSignal::new(None));
    provide_context(picker);
    let organizations = Resource::new(|| (), |()| list_managed_organizations());
    let organization = RwSignal::new(String::new());
    let filter = RwSignal::new(String::new());
    let pane = RwSignal::new(Pane::Empty);
    let revision = RwSignal::new(0_u32);
    // Shown once, then gone for good (`design/screen_user.md` §3).
    let issued = RwSignal::new(Option::<TemporaryPassword>::None);

    // Land on the first organization the viewer may administer.
    Effect::new(move |_| {
        if !organization.get_untracked().is_empty() {
            return;
        }
        if let Some(Ok(options)) = organizations.get() {
            if let Some(first) = options.first() {
                organization.set(first.id.clone());
            }
        }
    });

    let users = Resource::new(
        move || (organization.get(), filter.get(), revision.get()),
        |(organization, filter, _)| async move {
            if organization.is_empty() {
                return Ok(Vec::new());
            }
            list_users(organization, filter).await
        },
    );

    view! {
        <aside class="pane-list">
            <AdminTabs current="users" />
            <div class="list-filter">
                <Suspense fallback=|| view! { <ListSkeleton rows=1 /> }>
                    {move || organizations.get().map(|__loaded| {
                        let options = __loaded.unwrap_or_default();
                        view! {
                            <select
                                class="input"
                                aria-label="組織で絞り込む"
                                style="margin-bottom: var(--space-sm)"
                                on:change=move |event| {
                                    organization.set(event_target_value(&event));
                                    pane.set(Pane::Empty);
                                }
                            >
                                {options
                                    .into_iter()
                                    .map(|option| {
                                        view! {
                                            <option
                                                value=option.id.clone()
                                                selected=move || organization.get() == option.id
                                            >
                                                {option.name}
                                            </option>
                                        }
                                    })
                                    .collect_view()}
                            </select>
                        }
                    })}
                </Suspense>
                <input
                    class="input"
                    type="search"
                    placeholder="氏名・ユーザID・メール・付加情報"
                    aria-label="ユーザの絞り込み"
                    prop:value=move || filter.get()
                    on:input=move |event| filter.set(event_target_value(&event))
                />
            </div>

            <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
                {move || users.get().map(|__loaded| {
                    match __loaded {
                        Ok(rows) if rows.is_empty() => {
                            view! { <EmptyState message="該当するユーザがいません" /> }.into_any()
                        }
                        Ok(rows) => {
                            view! {
                                <ul class="list">
                                    {rows
                                        .into_iter()
                                        .map(|row| {
                                            let id = row.id.clone();
                                            let selected = {
                                                let id = id.clone();
                                                move || pane.get() == Pane::User(id.clone())
                                            };
                                            let name = if row.disabled {
                                                format!(
                                                    "{}{}",
                                                    row.display_name,
                                                    cobalt_core::messages::DELETED_SUFFIX,
                                                )
                                            } else {
                                                row.display_name.clone()
                                            };
                                            let note = [row.title.clone().unwrap_or_default(), row.department_path]
                                                .into_iter()
                                                .filter(|part| !part.is_empty())
                                                .collect::<Vec<_>>()
                                                .join(" / ");
                                            view! {
                                                <li
                                                    class="list-row"
                                                    class:list-row-selected=selected
                                                    class:muted=move || row.disabled
                                                    role="button"
                                                    tabindex="0"
                                                    on:click={
                                                        let id = id.clone();
                                                        move |_| pane.set(Pane::User(id.clone()))
                                                    }
                                                >
                                                    <span aria-hidden="true">"👤"</span>
                                                    <span style="flex: 1">{name}</span>
                                                    <span class="caption">{note}</span>
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            }
                                .into_any()
                        }
                        Err(error) => {
                            view! { <ErrorState message=readable(&error) /> }.into_any()
                        }
                    }
                })}
            </Suspense>

            <div class="list-footer">
                <button
                    class="btn btn-secondary"
                    on:click=move |_| pane.set(Pane::NewUser)
                >
                    "＋ ユーザ登録"
                </button>
            </div>
        </aside>

        <main class="pane-main">
            {move || match pane.get() {
                Pane::Empty => {
                    view! {
                        <div class="state-block">
                            <p>"左の一覧からユーザを選択してください"</p>
                        </div>
                    }
                        .into_any()
                }
                Pane::User(id) => {
                    view! { <UserPane id=id revision=revision issued=issued /> }.into_any()
                }
                Pane::NewUser => {
                    view! {
                        <RegisterUserForm
                            organization=organization
                            pane=pane
                            revision=revision
                            issued=issued
                        />
                    }
                        .into_any()
                }
            }}
        </main>

        <Show when=move || issued.get().is_some()>
            <TemporaryPasswordDialog issued=issued />
        </Show>

        <PickerOutlet picker=picker />
    }
}

/// The one-time display of a temporary password (`design/screen_user.md` §3).
#[component]
fn TemporaryPasswordDialog(issued: RwSignal<Option<TemporaryPassword>>) -> impl IntoView {
    let close = Callback::new(move |()| issued.set(None));
    view! {
        {move || {
            issued
                .get()
                .map(|password| {
                    view! {
                        <Modal title="仮パスワードを発行しました" on_close=close>
                            <p>{format!("対象: {}", password.display_name)}</p>
                            <p class="mono" style="font-size: 18px; user-select: all">
                                {password.password.clone()}
                            </p>
                            <p class="alert alert-warning">
                                "この画面を閉じると再表示できません。"
                            </p>
                            {password
                                .storage_warning
                                .clone()
                                .map(|warning| view! { <p class="alert alert-warning">{warning}</p> })}
                            <div class="modal-actions">
                                <button class="btn btn-primary" on:click=move |_| close.run(())>
                                    "閉じる"
                                </button>
                            </div>
                        </Modal>
                    }
                })
        }}
    }
}

/// The detail pane for one person.
#[component]
fn UserPane(
    id: String,
    revision: RwSignal<u32>,
    issued: RwSignal<Option<TemporaryPassword>>,
) -> impl IntoView {
    let key = id.clone();
    let detail = Resource::new(
        move || (key.clone(), revision.get()),
        |(id, _)| async move { get_user_detail(id).await },
    );

    view! {
        <Suspense fallback=|| view! { <ListSkeleton rows=6 /> }>
            {move || detail.get().map(|__loaded| {
                match __loaded {
                    Ok(user) => {
                        view! { <UserDetailView user=user revision=revision issued=issued /> }
                            .into_any()
                    }
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// Viewing and editing one person.
#[component]
fn UserDetailView(
    user: UserDetail,
    revision: RwSignal<u32>,
    issued: RwSignal<Option<TemporaryPassword>>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let editing = RwSignal::new(false);
    let family_name = RwSignal::new(user.family_name.clone());
    let given_name = RwSignal::new(user.given_name.clone());
    let title = RwSignal::new(user.title.clone().unwrap_or_default());
    let email = RwSignal::new(user.email.clone());
    let extra_info = RwSignal::new(user.extra_info.clone().unwrap_or_default());
    let error = RwSignal::new(Option::<String>::None);
    let confirming_delete = RwSignal::new(false);
    let confirming_reissue = RwSignal::new(false);

    let id = user.id.clone();
    // `StoredValue` keeps the handlers `Copy`, so the view can use each of them
    // in more than one place.
    let stored_id = StoredValue::new(id.clone());
    let display_name = StoredValue::new({
        let name = format!("{} {}", user.family_name, user.given_name);
        if user.disabled {
            format!("{}{}", name, cobalt_core::messages::DELETED_SUFFIX)
        } else {
            name
        }
    });

    let save = {
        move |_| {
            let id = stored_id.get_value();
            leptos::task::spawn_local(async move {
                match update_user(
                    id,
                    family_name.get_untracked(),
                    given_name.get_untracked(),
                    title.get_untracked(),
                    email.get_untracked(),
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
            leptos::task::spawn_local(async move {
                match set_user_disabled(id, disabled).await {
                    Ok(()) => {
                        confirming_delete.set(false);
                        revision.update(|value| *value += 1);
                        toasts.success(if disabled {
                            cobalt_core::messages::DELETED
                        } else {
                            "再有効化しました"
                        });
                    }
                    Err(failure) => {
                        confirming_delete.set(false);
                        toasts.error(readable(&failure));
                    }
                }
            });
        }
    };
    let disable = set_disabled;
    let enable = set_disabled;

    let reissue = {
        move |()| {
            let id = stored_id.get_value();
            leptos::task::spawn_local(async move {
                match reissue_password(id).await {
                    Ok(password) => {
                        confirming_reissue.set(false);
                        issued.set(Some(password));
                        revision.update(|value| *value += 1);
                    }
                    Err(failure) => {
                        confirming_reissue.set(false);
                        toasts.error(readable(&failure));
                    }
                }
            });
        }
    };

    let copy_id = {
        let id = id.clone();
        move |_| {
            copy_to_clipboard(&id);
            toasts.success("ユーザIDをコピーしました");
        }
    };

    let can_edit = user.can_edit;
    let can_delete = user.can_delete;
    let disabled = user.disabled;
    let is_self = user.is_self;
    let login_methods = format!(
        "{}{}",
        if user.has_local_credential {
            "ローカル"
        } else {
            "ローカル未設定"
        },
        if user.sso_linked {
            " / SSO 連携済み"
        } else {
            ""
        }
    );
    // Authority may only be granted over a department of an organization the
    // person actually belongs to (`design/screen_user.md` E-04-09), so the
    // picker searches exactly those.
    let member_organizations: Vec<String> = user
        .affiliations
        .iter()
        .map(|affiliation| affiliation.organization_id.clone())
        .collect();
    // Direct grants first, then the inherited ones, in one list where each row
    // says where it came from (`design/screen_user.md` §1).
    let all_grants: Vec<_> = user
        .grants
        .iter()
        .cloned()
        .chain(user.inherited_grants.iter().cloned())
        .collect();

    view! {
        <div style="display: flex; align-items: center; gap: var(--space-md)">
            <h1 class="pane-title" style="margin: 0; flex: 1">
                {display_name.get_value()}
            </h1>
            <Show when=move || can_edit && !editing.get() && !disabled>
                <button class="btn btn-secondary" on:click=move |_| editing.set(true)>
                    "編集"
                </button>
            </Show>
        </div>

        <Show when=move || is_self>
            <p class="alert" style="margin-bottom: var(--space-md)">
                "自分自身の無効化と管理権限の編集はできません。"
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
                let user = user.clone();
                let copy_id = copy_id.clone();
                let login_methods = login_methods.clone();
                move || {
                    view! {
                        <dl>
                            <div style="display: flex; gap: var(--space-md); margin-bottom: var(--space-sm)">
                                <dt class="caption" style="width: 8em; flex-shrink: 0">
                                    "ユーザID"
                                </dt>
                                <dd style="margin: 0" class="mono">
                                    {user.id.clone()}
                                    <button
                                        class="btn btn-text"
                                        on:click=copy_id.clone()
                                        title="ユーザIDをコピー"
                                    >
                                        "コピー"
                                    </button>
                                </dd>
                            </div>
                            <Row label="姓 / 名" value=format!("{} / {}", user.family_name, user.given_name) />
                            <Row
                                label="肩書"
                                value=user.title.clone().unwrap_or_else(|| "（未設定）".to_string())
                            />
                            <Row label="メール" value=user.email.clone() />
                            <Row
                                label="付加情報"
                                value=user
                                    .extra_info
                                    .clone()
                                    .unwrap_or_else(|| "（未設定）".to_string())
                            />
                            <Row label="ログイン" value=login_methods.clone() />
                        </dl>
                    }
                }
            }
        >
            <div class="field">
                <label class="field-label field-required" for="user-family">
                    "姓"
                </label>
                <input
                    id="user-family"
                    class="input"
                    prop:value=move || family_name.get()
                    on:input=move |event| family_name.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label field-required" for="user-given">
                    "名"
                </label>
                <input
                    id="user-given"
                    class="input"
                    prop:value=move || given_name.get()
                    on:input=move |event| given_name.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="user-title">
                    "肩書"
                </label>
                <input
                    id="user-title"
                    class="input"
                    prop:value=move || title.get()
                    on:input=move |event| title.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label field-required" for="user-email">
                    "メールアドレス"
                </label>
                <input
                    id="user-email"
                    class="input"
                    type="email"
                    prop:value=move || email.get()
                    on:input=move |event| email.set(event_target_value(&event))
                />
            </div>
            <div class="field">
                <label class="field-label" for="user-extra">
                    "付加情報"
                </label>
                <input
                    id="user-extra"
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

        <AffiliationSection
            user_id=user.id.clone()
            affiliations=user.affiliations.clone()
            can_manage=can_edit
            revision=revision
        />

        <hr style="border: none; border-top: 1px solid var(--color-border); margin: var(--space-lg) 0" />

        <GrantSection
            title="管理権限"
            grants=all_grants
            organizations=member_organizations
            holder_department=None
            holder_user=Some(user.id.clone())
            can_manage=can_edit && !is_self
            revision=revision
        />

        <Show when=move || can_edit>
            <div style="margin-top: var(--space-xl); display: flex; gap: var(--space-sm)">
                <button
                    class="btn btn-secondary"
                    on:click=move |_| confirming_reissue.set(true)
                >
                    "パスワード再発行"
                </button>
                <Show when=move || can_delete && !disabled>
                    <button class="btn btn-danger" on:click=move |_| confirming_delete.set(true)>
                        "削除"
                    </button>
                </Show>
                <Show when=move || disabled>
                    <button
                        class="btn btn-secondary"
                        on:click=move |_| enable(false)
                    >
                        "再有効化"
                    </button>
                </Show>
            </div>
        </Show>

        <Show when=move || confirming_delete.get()>
            <ConfirmDialog
                title="ユーザを削除しますか？"
                target=format!("対象: {}", display_name.get_value())
                confirm_label="削除する"
                on_confirm=Callback::new(move |()| disable(true))
                on_cancel=Callback::new(move |()| confirming_delete.set(false))
            >
                <p class="caption">
                    "以後ログインできず、検索・選択候補にも出ません。過去の記録には「（削除済み）」を添えて残ります。"
                </p>
            </ConfirmDialog>
        </Show>

        <Show when=move || confirming_reissue.get()>
            <ConfirmDialog
                title="仮パスワードを発行しますか？"
                target=format!("対象: {}", display_name.get_value())
                confirm_label="発行する"
                on_confirm=Callback::new(move |()| reissue(()))
                on_cancel=Callback::new(move |()| confirming_reissue.set(false))
            >
                <p class="caption">"このユーザの既存セッションはすべて無効になります。"</p>
            </ConfirmDialog>
        </Show>
    }
}

/// One read-only row of the detail pane.
#[component]
fn Row(#[prop(into)] label: String, #[prop(into)] value: String) -> impl IntoView {
    view! {
        <div style="display: flex; gap: var(--space-md); margin-bottom: var(--space-sm)">
            <dt class="caption" style="width: 8em; flex-shrink: 0">
                {label}
            </dt>
            <dd style="margin: 0">{value}</dd>
        </div>
    }
}

/// The 所属 list with its add and remove operations (C-04-06, C-04-07).
#[component]
fn AffiliationSection(
    user_id: String,
    affiliations: Vec<crate::server_fns::views::AffiliationRow>,
    can_manage: bool,
    revision: RwSignal<u32>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let picker = expect_context::<PickerSlot>();
    let stored_user = StoredValue::new(user_id.clone());

    // The picker offers organizations and departments; picking a department
    // names its organization implicitly, so the server derives it
    // (`design/screen_search.md` §7).
    let add = move |picked: Vec<Selection>| {
        let user_id = stored_user.get_value();
        leptos::task::spawn_local(async move {
            let mut failures = Vec::new();
            for selection in picked {
                let (organization, department) = match selection.kind {
                    PrincipalKind::Organization => (selection.id.clone(), String::new()),
                    PrincipalKind::Department => (String::new(), selection.id.clone()),
                    PrincipalKind::User => continue,
                };
                if let Err(failure) =
                    add_affiliation(user_id.clone(), organization, department).await
                {
                    failures.push(format!("{}: {}", selection.name, readable(&failure)));
                }
            }
            revision.update(|value| *value += 1);
            if failures.is_empty() {
                toasts.success("所属を追加しました");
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
                    toasts.success("所属を外しました");
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <div style="display: flex; align-items: center; gap: var(--space-md)">
            <h2 class="section-heading" style="margin: 0; flex: 1">
                "所属"
            </h2>
            <Show when=move || can_manage>
                <button
                    class="btn btn-secondary"
                    on:click=move |_| {
                        picker
                            .ask(PickerAsk {
                                title: "所属先を選択".to_string(),
                                kinds: vec![
                                    PrincipalKind::Organization,
                                    PrincipalKind::Department,
                                ],
                                scope: PickerScope::Own { allow_cross: false },
                                on_confirm: Callback::new(move |picked| add(picked)),
                            })
                    }
                >
                    "＋ 追加"
                </button>
            </Show>
        </div>

        <ul class="list" style="overflow: visible">
            {affiliations
                .clone()
                .into_iter()
                .map(|affiliation| {
                    let id = affiliation.id.clone();
                    view! {
                        <li class="list-row">
                            <span aria-hidden="true">"🏢"</span>
                            <span style="flex: 1">
                                {affiliation.organization_name.clone()}
                                {affiliation
                                    .department_path
                                    .clone()
                                    .map(|path| format!(" / {path}"))
                                    .unwrap_or_default()}
                            </span>
                            <Show when=move || affiliation.is_primary>
                                <span class="caption">"主たる所属"</span>
                            </Show>
                            <Show when=move || can_manage>
                                <button
                                    class="btn btn-text"
                                    on:click={
                                        let id = id.clone();
                                        move |_| remove(id.clone())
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

/// The registration form (E-04-03 … E-04-05).
#[component]
fn RegisterUserForm(
    organization: RwSignal<String>,
    pane: RwSignal<Pane>,
    revision: RwSignal<u32>,
    issued: RwSignal<Option<TemporaryPassword>>,
) -> impl IntoView {
    let family_name = RwSignal::new(String::new());
    let given_name = RwSignal::new(String::new());
    let title = RwSignal::new(String::new());
    let email = RwSignal::new(String::new());
    let extra_info = RwSignal::new(String::new());
    let department = RwSignal::new(String::new());
    let error = RwSignal::new(Option::<String>::None);

    // 所属組織は**選ばせる**。以前は一覧の絞り込みに使っている組織を黙って
    // 使っており、既定のまま「管理者」組織に入ってしまっていた
    //（不具合報告 2026-09-12）。
    let organizations = Resource::new(|| (), |()| list_managed_organizations());

    let departments = Resource::new(
        move || organization.get(),
        |organization| async move {
            if organization.is_empty() {
                return Ok(Vec::new());
            }
            list_department_options(organization).await
        },
    );

    let save = move |_| {
        let chosen_organization = organization.get_untracked();
        if chosen_organization.is_empty() {
            error.set(Some(
                cobalt_core::messages::AFFILIATION_REQUIRED.to_string(),
            ));
            return;
        }
        leptos::task::spawn_local(async move {
            match register_user(
                family_name.get_untracked(),
                given_name.get_untracked(),
                title.get_untracked(),
                email.get_untracked(),
                extra_info.get_untracked(),
                chosen_organization,
                department.get_untracked(),
            )
            .await
            {
                Ok(password) => {
                    error.set(None);
                    let id = password.user_id.clone();
                    issued.set(Some(password));
                    revision.update(|value| *value += 1);
                    pane.set(Pane::User(id));
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
        });
    };

    view! {
        <h1 class="pane-title">"ユーザの登録"</h1>
        <p class="caption">"ユーザIDは保存時に自動で採番されます。"</p>

        <Show when=move || error.get().is_some()>
            <p class="alert alert-error" role="alert">
                {move || error.get().unwrap_or_default()}
            </p>
        </Show>

        <div class="field">
            <label class="field-label field-required" for="new-user-family">
                "姓"
            </label>
            <input
                id="new-user-family"
                class="input"
                autofocus
                prop:value=move || family_name.get()
                on:input=move |event| family_name.set(event_target_value(&event))
            />
        </div>
        <div class="field">
            <label class="field-label field-required" for="new-user-given">
                "名"
            </label>
            <input
                id="new-user-given"
                class="input"
                prop:value=move || given_name.get()
                on:input=move |event| given_name.set(event_target_value(&event))
            />
        </div>
        <div class="field">
            <label class="field-label" for="new-user-title">
                "肩書"
            </label>
            <input
                id="new-user-title"
                class="input"
                prop:value=move || title.get()
                on:input=move |event| title.set(event_target_value(&event))
            />
        </div>
        <div class="field">
            <label class="field-label field-required" for="new-user-email">
                "メールアドレス"
            </label>
            <input
                id="new-user-email"
                class="input"
                type="email"
                prop:value=move || email.get()
                on:input=move |event| email.set(event_target_value(&event))
            />
        </div>
        <div class="field">
            <label class="field-label" for="new-user-extra">
                "付加情報"
            </label>
            <input
                id="new-user-extra"
                class="input"
                prop:value=move || extra_info.get()
                on:input=move |event| extra_info.set(event_target_value(&event))
            />
        </div>
        <div class="field">
            <label class="field-label field-required" for="new-user-org">
                "所属組織"
            </label>
            <Suspense fallback=|| view! { <ListSkeleton rows=1 /> }>
                {move || organizations.get().map(|__loaded| {
                    let options = __loaded.unwrap_or_default();
                    view! {
                        <select
                            id="new-user-org"
                            class="input"
                            on:change=move |event| {
                                organization.set(event_target_value(&event));
                                // 組織が変われば部署は選び直し。前の組織の
                                // 部署を送ると「所属組織に含まれない部署」で
                                // 弾かれる。
                                department.set(String::new());
                            }
                        >
                            {options
                                .into_iter()
                                .map(|option| {
                                    let id = option.id.clone();
                                    view! {
                                        <option
                                            value=option.id
                                            selected=move || organization.get() == id
                                        >
                                            {option.name}
                                        </option>
                                    }
                                })
                                .collect_view()}
                        </select>
                    }
                })}
            </Suspense>
        </div>
        <div class="field">
            <label class="field-label" for="new-user-dept">
                "所属部署（任意）"
            </label>
            <Suspense fallback=|| view! { <ListSkeleton rows=1 /> }>
                {move || departments.get().map(|__loaded| {
                    let options = __loaded.unwrap_or_default();
                    view! {
                        <select
                            id="new-user-dept"
                            class="input"
                            on:change=move |event| department.set(event_target_value(&event))
                        >
                            <option value="">"（組織直下）"</option>
                            {options
                                .into_iter()
                                .map(|option| {
                                    view! { <option value=option.id>{option.path}</option> }
                                })
                                .collect_view()}
                        </select>
                    }
                })}
            </Suspense>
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

/// Put `text` on the clipboard (`design/10_standard_ui.md` §3.3).
fn copy_to_clipboard(text: &str) {
    #[cfg(feature = "hydrate")]
    if let Some(window) = web_sys::window() {
        let _ = window.navigator().clipboard().write_text(text);
    }
    #[cfg(not(feature = "hydrate"))]
    let _ = text;
}

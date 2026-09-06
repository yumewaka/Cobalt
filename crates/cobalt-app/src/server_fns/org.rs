//! Organizations and departments (F-02 / F-03, screen S-03).
//!
//! Every function re-establishes the caller and re-checks their authority
//! against `design/08_authz.md` §3 before touching anything, and records what
//! it did in the audit log (`design/09_runtime_spec.md` §10).

use leptos::prelude::*;

use crate::server_fns::views::{
    DepartmentDetail, DepartmentOption, OrganizationDetail, OrganizationOption, TreeNode,
};

/// The 組織→部署 tree, limited to what the caller may see (C-03-01).
///
/// Members of the 「管理者」 organization see every organization; everyone else
/// sees the organizations they belong to and those they hold authority in
/// (`design/screen_org.md` §7). The 「管理者」 organization is always first.
#[server(GetOrgTree, "/api")]
pub async fn get_org_tree() -> Result<Vec<TreeNode>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;
    use crate::server_fns::views::TreeKind;
    use cobalt_core::authz::can_view_organization;

    let context = require_context().await?;
    let db = &state().db;

    let organizations = db.list_organizations(true).await.map_err(to_server_error)?;
    let departments = db.list_all_departments().await.map_err(to_server_error)?;

    let mut nodes = Vec::new();
    for organization in organizations {
        if !can_view_organization(&context, &organization.id) {
            continue;
        }
        let children = build_department_children(&departments, &organization.id, None);
        nodes.push(TreeNode {
            kind: TreeKind::Organization,
            id: organization.id.as_str().to_string(),
            name: organization.name.clone(),
            disabled: organization.meta.disabled,
            is_system_admin_org: organization.is_system_admin_org,
            children,
        });
    }
    // 「管理者」 first, then by name, so the tree reads the same every time.
    nodes.sort_by(|left, right| {
        right
            .is_system_admin_org
            .cmp(&left.is_system_admin_org)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(nodes)
}

/// Assemble the department subtree under `parent` within one organization.
#[cfg(feature = "ssr")]
fn build_department_children(
    all: &[cobalt_core::models::org::Department],
    organization: &cobalt_core::ids::OrganizationId,
    parent: Option<&cobalt_core::ids::DepartmentId>,
) -> Vec<TreeNode> {
    use crate::server_fns::views::TreeKind;

    let mut children: Vec<TreeNode> = all
        .iter()
        .filter(|department| {
            department.organization == *organization && department.parent.as_ref() == parent
        })
        .map(|department| TreeNode {
            kind: TreeKind::Department,
            id: department.id.as_str().to_string(),
            name: department.name.clone(),
            disabled: department.meta.disabled,
            is_system_admin_org: false,
            children: build_department_children(all, organization, Some(&department.id)),
        })
        .collect();
    children.sort_by(|left, right| left.name.cmp(&right.name));
    children
}

/// The detail pane for an organization.
#[server(GetOrganizationDetail, "/api")]
pub async fn get_organization_detail(
    organization_id: String,
) -> Result<OrganizationDetail, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, state};
    use crate::server_fns::support::{department_path, parse_id, to_server_error};
    use crate::server_fns::views::{MemberKind, MemberRow};
    use cobalt_core::authz::{
        can_create_department, can_manage_organizations, can_view_organization,
    };
    use cobalt_core::ids::OrganizationId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&organization_id, OrganizationId::parse)?;

    if !can_view_organization(&context, &id) {
        return Err(forbidden());
    }
    let organization = db
        .find_organization(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    let departments = db.list_all_departments().await.map_err(to_server_error)?;

    // Members shown here are the departments directly under the organization
    // and the people affiliated with it without a department.
    let mut members: Vec<MemberRow> = departments
        .iter()
        .filter(|department| department.organization == id && department.parent.is_none())
        .map(|department| MemberRow {
            kind: MemberKind::Department,
            id: department.id.as_str().to_string(),
            name: department.name.clone(),
            note: None,
            affiliation_id: None,
            disabled: department.meta.disabled,
        })
        .collect();

    for affiliation in db
        .list_affiliations_of_organization(&id)
        .await
        .map_err(to_server_error)?
    {
        let Some(user) = db
            .find_user(&affiliation.user)
            .await
            .map_err(to_server_error)?
        else {
            continue;
        };
        let note = affiliation
            .department
            .as_ref()
            .map(|department| department_path(&departments, department))
            .or_else(|| user.title.clone());
        members.push(MemberRow {
            kind: MemberKind::User,
            id: user.id.as_str().to_string(),
            name: user.display_name(),
            note,
            affiliation_id: Some(affiliation.id.as_str().to_string()),
            disabled: user.meta.disabled,
        });
    }

    // The 「管理者」 organization keeps its name, its address and its existence;
    // only its membership is open (`design/08_authz.md` §2.1).
    let is_system = organization.is_system_admin_org;
    let system_admin = can_manage_organizations(&context);
    Ok(OrganizationDetail {
        id: organization.id.as_str().to_string(),
        name: organization.name.clone(),
        mailing_list: organization.mailing_list.clone(),
        is_system_admin_org: is_system,
        disabled: organization.meta.disabled,
        can_edit: system_admin && !is_system,
        can_delete: system_admin && !is_system,
        can_create_department: !is_system && can_create_department(&context, &id, None),
        can_manage_members: system_admin || context.admin_organizations.contains(&id),
        members,
    })
}

/// The detail pane for a department.
#[server(GetDepartmentDetail, "/api")]
pub async fn get_department_detail(
    department_id: String,
) -> Result<DepartmentDetail, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, state};
    use crate::server_fns::support::{
        department_path, direct_department_grants, parse_id, to_server_error,
    };
    use crate::server_fns::views::{MemberKind, MemberRow};
    use cobalt_core::authz::{can_manage_department, can_view_organization};
    use cobalt_core::ids::DepartmentId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&department_id, DepartmentId::parse)?;

    let department = db
        .find_department(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    if !can_view_organization(&context, &department.organization) {
        return Err(forbidden());
    }
    let organization = db
        .find_organization(&department.organization)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    let departments = db.list_all_departments().await.map_err(to_server_error)?;

    let mut members: Vec<MemberRow> = departments
        .iter()
        .filter(|candidate| candidate.parent.as_ref() == Some(&id))
        .map(|candidate| MemberRow {
            kind: MemberKind::Department,
            id: candidate.id.as_str().to_string(),
            name: candidate.name.clone(),
            note: None,
            affiliation_id: None,
            disabled: candidate.meta.disabled,
        })
        .collect();

    for affiliation in db
        .list_affiliations_of_department(&id)
        .await
        .map_err(to_server_error)?
    {
        let Some(user) = db
            .find_user(&affiliation.user)
            .await
            .map_err(to_server_error)?
        else {
            continue;
        };
        members.push(MemberRow {
            kind: MemberKind::User,
            id: user.id.as_str().to_string(),
            name: user.display_name(),
            note: user.title.clone(),
            affiliation_id: Some(affiliation.id.as_str().to_string()),
            disabled: user.meta.disabled,
        });
    }

    let grants = db
        .list_grants_of_department(&id)
        .await
        .map_err(to_server_error)?;

    Ok(DepartmentDetail {
        id: department.id.as_str().to_string(),
        organization_id: organization.id.as_str().to_string(),
        organization_name: organization.name.clone(),
        name: department.name.clone(),
        parent_id: department
            .parent
            .as_ref()
            .map(|parent| parent.as_str().to_string()),
        parent_path: department
            .parent
            .as_ref()
            .map(|parent| department_path(&departments, parent)),
        mailing_list: department.mailing_list.clone(),
        extra_info: department.extra_info.clone(),
        disabled: department.meta.disabled,
        can_edit: can_manage_department(&context, &department),
        members,
        grants: direct_department_grants(&departments, &grants),
    })
}

/// The organizations the caller may administer, for the pickers
/// (C-04-01, and the parent choices in S-03).
#[server(ListManagedOrganizations, "/api")]
pub async fn list_managed_organizations() -> Result<Vec<OrganizationOption>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;

    let context = require_context().await?;
    let db = &state().db;
    let organizations = db
        .list_organizations(false)
        .await
        .map_err(to_server_error)?;

    Ok(organizations
        .into_iter()
        .filter(|organization| {
            context.is_system_admin
                || context.admin_organizations.contains(&organization.id)
                || context.organizations.contains(&organization.id)
        })
        .map(|organization| OrganizationOption {
            id: organization.id.as_str().to_string(),
            name: organization.name,
            is_system_admin_org: organization.is_system_admin_org,
        })
        .collect())
}

/// The departments of one organization, as picker options.
#[server(ListDepartmentOptions, "/api")]
pub async fn list_department_options(
    organization_id: String,
) -> Result<Vec<DepartmentOption>, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, state};
    use crate::server_fns::support::{department_path, parse_id, to_server_error};
    use cobalt_core::authz::can_view_organization;
    use cobalt_core::ids::OrganizationId;

    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&organization_id, OrganizationId::parse)?;
    if !can_view_organization(&context, &id) {
        return Err(forbidden());
    }

    let all = db.list_all_departments().await.map_err(to_server_error)?;
    let mut options: Vec<DepartmentOption> = all
        .iter()
        .filter(|department| department.organization == id)
        .map(|department| DepartmentOption {
            id: department.id.as_str().to_string(),
            path: department_path(&all, &department.id),
        })
        .collect();
    options.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(options)
}

/// Create an organization (E-03-04).
///
/// The storage area is prepared as part of the same operation; when the root
/// is usable but the directory cannot be made, the organization is **not**
/// created (E-03-05).
#[server(CreateOrganization, "/api")]
pub async fn create_organization(
    name: String,
    mailing_list: String,
) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, to_domain_error, to_server_error};
    use chrono::Utc;
    use cobalt_core::authz::can_manage_organizations;
    use cobalt_core::ids::OrganizationId;
    use cobalt_core::models::common::{ActorRef, Meta};
    use cobalt_core::models::org::Organization;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_core::validation::{validate_optional_email, validate_path_segment, NAME_MAX};
    use cobalt_db::{NewAuditEntry, Provisioned};

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_manage_organizations(&context) {
        return Err(forbidden());
    }
    let app = state();
    let db = &app.db;

    // The name becomes a directory, so it is held to the file-system rules
    // (`design/screen_org.md` §7).
    let name = validate_path_segment("name", &name, NAME_MAX).map_err(to_domain_error)?;
    let mailing_list =
        validate_optional_email("mailing_list", Some(&mailing_list)).map_err(to_domain_error)?;

    let organization = Organization {
        id: OrganizationId::generate(),
        name: name.clone(),
        mailing_list,
        is_system_admin_org: false,
        storage_quota_bytes: None,
        working_hours: cobalt_core::models::WorkingHours::default(),
        meta: Meta::created(ActorRef::User(session.user.clone()), Utc::now()),
    };
    db.create_organization(&organization)
        .await
        .map_err(to_server_error)?;

    let storage = app.usable_storage().await;
    match db
        .provision_organization_storage(&organization.id, storage.as_ref(), &session.user)
        .await
    {
        Ok(Provisioned::Complete | Provisioned::Deferred) => {}
        Err(error) => {
            // Undo the record: an organization whose area could not be made
            // must not linger half-created (E-03-05).
            let mut rollback = organization.clone();
            rollback
                .meta
                .disable(ActorRef::User(session.user.clone()), Utc::now());
            let _ = db.save_organization(&rollback).await;
            return Err(to_server_error(error));
        }
    }

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Organization,
            "create",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("organization", organization.id.as_str(), &organization.name),
    )
    .await
    .map_err(to_server_error)?;

    Ok(organization.id.as_str().to_string())
}

/// Rename an organization or change its mailing list.
#[server(UpdateOrganization, "/api")]
pub async fn update_organization(
    organization_id: String,
    name: String,
    mailing_list: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_domain_error, to_server_error};
    use chrono::Utc;
    use cobalt_core::authz::can_manage_organizations;
    use cobalt_core::ids::OrganizationId;
    use cobalt_core::messages;
    use cobalt_core::models::common::ActorRef;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_core::validation::{validate_optional_email, validate_path_segment, NAME_MAX};
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_manage_organizations(&context) {
        return Err(forbidden());
    }
    let db = &state().db;
    let id = parse_id(&organization_id, OrganizationId::parse)?;
    let mut organization = db
        .find_organization(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    if organization.is_system_admin_org {
        return Err(ServerFnError::new(messages::SYSTEM_ORG_IMMUTABLE));
    }

    let previous = organization.name.clone();
    organization.name = validate_path_segment("name", &name, NAME_MAX).map_err(to_domain_error)?;
    organization.mailing_list =
        validate_optional_email("mailing_list", Some(&mailing_list)).map_err(to_domain_error)?;
    organization
        .meta
        .touch(ActorRef::User(session.user.clone()), Utc::now());
    db.save_organization(&organization)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Organization,
            "update",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("organization", organization.id.as_str(), &organization.name)
        .detail(format!("組織名: {previous} → {}", organization.name)),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// Disable or re-enable an organization (E-03-14 / E-03-17).
#[server(SetOrganizationDisabled, "/api")]
pub async fn set_organization_disabled(
    organization_id: String,
    disabled: bool,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::authz::can_manage_organizations;
    use cobalt_core::ids::OrganizationId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_manage_organizations(&context) {
        return Err(forbidden());
    }
    let db = &state().db;
    let id = parse_id(&organization_id, OrganizationId::parse)?;

    if disabled {
        db.disable_organization(&id, &session.user)
            .await
            .map_err(to_server_error)?;
    } else {
        db.enable_organization(&id, &session.user)
            .await
            .map_err(to_server_error)?;
    }

    let label = db
        .find_organization(&id)
        .await
        .map_err(to_server_error)?
        .map(|organization| organization.name)
        .unwrap_or_default();
    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Organization,
            if disabled { "disable" } else { "enable" },
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("organization", id.as_str(), label),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// Create a department under an organization or another department (E-03-07).
#[server(CreateDepartment, "/api")]
pub async fn create_department(
    organization_id: String,
    parent_id: String,
    name: String,
    mailing_list: String,
    extra_info: String,
) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_domain_error, to_server_error};
    use chrono::Utc;
    use cobalt_core::authz::can_create_department;
    use cobalt_core::ids::{DepartmentId, OrganizationId};
    use cobalt_core::models::common::{ActorRef, Meta};
    use cobalt_core::models::org::Department;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_core::validation::{validate_extra_info, validate_name, validate_optional_email};
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;

    let organization = parse_id(&organization_id, OrganizationId::parse)?;
    let parent = match parent_id.trim() {
        "" => None,
        raw => Some(parse_id(raw, DepartmentId::parse)?),
    };
    if !can_create_department(&context, &organization, parent.as_ref()) {
        return Err(forbidden());
    }

    let department = Department {
        id: DepartmentId::generate(),
        organization,
        name: validate_name("name", &name).map_err(to_domain_error)?,
        parent,
        mailing_list: validate_optional_email("mailing_list", Some(&mailing_list))
            .map_err(to_domain_error)?,
        extra_info: validate_extra_info("extra_info", Some(&extra_info))
            .map_err(to_domain_error)?,
        meta: Meta::created(ActorRef::User(session.user.clone()), Utc::now()),
    };
    db.create_department(&department)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Department,
            "create",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("department", department.id.as_str(), &department.name),
    )
    .await
    .map_err(to_server_error)?;
    Ok(department.id.as_str().to_string())
}

/// Update a department. Its organization is fixed at creation (E-03-08).
#[server(UpdateDepartment, "/api")]
pub async fn update_department(
    department_id: String,
    name: String,
    parent_id: String,
    mailing_list: String,
    extra_info: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_domain_error, to_server_error};
    use chrono::Utc;
    use cobalt_core::authz::can_manage_department;
    use cobalt_core::ids::DepartmentId;
    use cobalt_core::models::common::ActorRef;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_core::validation::{validate_extra_info, validate_name, validate_optional_email};
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&department_id, DepartmentId::parse)?;

    let mut department = db
        .find_department(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    if !can_manage_department(&context, &department) {
        return Err(forbidden());
    }

    let parent = match parent_id.trim() {
        "" => None,
        raw => Some(parse_id(raw, DepartmentId::parse)?),
    };
    if let Some(parent) = &parent {
        // A department cannot sit under itself or under one of its own
        // descendants (`design/screen_org.md` §5).
        let all = db.list_all_departments().await.map_err(to_server_error)?;
        if *parent == id || is_descendant_of(&all, parent, &id) {
            return Err(ServerFnError::new(
                "自身または配下の部署を親に指定することはできません",
            ));
        }
        let parent_record = db
            .find_department(parent)
            .await
            .map_err(to_server_error)?
            .ok_or_else(forbidden)?;
        if parent_record.organization != department.organization {
            return Err(ServerFnError::new("同一組織内の部署のみ親に指定できます"));
        }
    }

    department.name = validate_name("name", &name).map_err(to_domain_error)?;
    department.parent = parent;
    department.mailing_list =
        validate_optional_email("mailing_list", Some(&mailing_list)).map_err(to_domain_error)?;
    department.extra_info =
        validate_extra_info("extra_info", Some(&extra_info)).map_err(to_domain_error)?;
    department
        .meta
        .touch(ActorRef::User(session.user.clone()), Utc::now());
    db.save_department(&department)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Department,
            "update",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("department", department.id.as_str(), &department.name),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// Move a department under an organization or another department
/// (`design/screen_org.md` E-03-10: a department picked as a member).
///
/// This is the same operation as changing its parent; a department "belongs
/// to" whatever it hangs from. The organization never changes — that is fixed
/// at creation (E-03-08) — so a department from elsewhere cannot be adopted.
#[server(AttachDepartment, "/api")]
pub async fn attach_department(
    department_id: String,
    parent_id: String,
    organization_id: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use chrono::Utc;
    use cobalt_core::authz::{can_create_department, can_manage_department};
    use cobalt_core::ids::{DepartmentId, OrganizationId};
    use cobalt_core::models::common::ActorRef;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;

    let id = parse_id(&department_id, DepartmentId::parse)?;
    let organization = parse_id(&organization_id, OrganizationId::parse)?;
    let parent = match parent_id.trim() {
        "" => None,
        raw => Some(parse_id(raw, DepartmentId::parse)?),
    };

    let mut department = db
        .find_department(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    if department.organization != organization {
        return Err(ServerFnError::new(
            "他の組織の部署をメンバーに加えることはできません",
        ));
    }
    // Authority over both ends: the department being moved, and where it is
    // going (`design/08_authz.md` §3.2).
    if !can_manage_department(&context, &department)
        || !can_create_department(&context, &organization, parent.as_ref())
    {
        return Err(forbidden());
    }
    let all = db.list_all_departments().await.map_err(to_server_error)?;
    if let Some(parent) = &parent {
        if *parent == id || is_descendant_of(&all, parent, &id) {
            return Err(ServerFnError::new(
                "自身または配下の部署を親に指定することはできません",
            ));
        }
    }

    department.parent = parent;
    department
        .meta
        .touch(ActorRef::User(session.user.clone()), Utc::now());
    db.save_department(&department)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Department,
            "reparent",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("department", department.id.as_str(), &department.name),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// Whether `candidate` sits below `ancestor`.
#[cfg(feature = "ssr")]
fn is_descendant_of(
    all: &[cobalt_core::models::org::Department],
    candidate: &cobalt_core::ids::DepartmentId,
    ancestor: &cobalt_core::ids::DepartmentId,
) -> bool {
    let mut current = Some(candidate.clone());
    for _ in 0..=all.len() {
        let Some(at) = current.clone() else {
            return false;
        };
        if at == *ancestor {
            return true;
        }
        current = all
            .iter()
            .find(|department| department.id == at)
            .and_then(|department| department.parent.clone());
    }
    false
}

/// Disable or re-enable a department (E-03-13 / E-03-17).
///
/// `cascade` decides whether the departments below it go too; otherwise they
/// are lifted onto this one's parent.
#[server(SetDepartmentDisabled, "/api")]
pub async fn set_department_disabled(
    department_id: String,
    disabled: bool,
    cascade: bool,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::authz::can_manage_department;
    use cobalt_core::ids::DepartmentId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&department_id, DepartmentId::parse)?;

    let department = db
        .find_department(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    if !can_manage_department(&context, &department) {
        return Err(forbidden());
    }

    if disabled {
        db.disable_department(&id, cascade, &session.user)
            .await
            .map_err(to_server_error)?;
    } else {
        db.enable_department(&id, &session.user)
            .await
            .map_err(to_server_error)?;
    }

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Department,
            if disabled { "disable" } else { "enable" },
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("department", id.as_str(), &department.name),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// Give a department authority over another one (E-03-12).
///
/// Everyone affiliated with the holder inherits it
/// (`design/08_authz.md` §3.1).
#[server(AddDepartmentGrant, "/api")]
pub async fn add_department_grant(
    department_id: String,
    target_department_id: String,
    include_descendants: bool,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use chrono::Utc;
    use cobalt_core::authz::{can_grant_admin, can_manage_department};
    use cobalt_core::ids::{AdminGrantId, DepartmentId};
    use cobalt_core::models::common::{ActorRef, Meta, PrincipalRef};
    use cobalt_core::models::org::AdminGrant;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let holder = parse_id(&department_id, DepartmentId::parse)?;
    let target = parse_id(&target_department_id, DepartmentId::parse)?;

    let department = db
        .find_department(&holder)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    if !can_manage_department(&context, &department) || !can_grant_admin(&context, &target) {
        return Err(forbidden());
    }

    let grant = AdminGrant {
        id: AdminGrantId::generate(),
        holder: PrincipalRef::Department(holder),
        target_department: target.clone(),
        include_descendants,
        meta: Meta::created(ActorRef::User(session.user.clone()), Utc::now()),
    };
    db.create_admin_grant(&grant)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Permission,
            "grant",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("department", department.id.as_str(), &department.name)
        .detail(format!("管理権限の対象部署: {target}")),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// Withdraw an administrative grant (S-03 / S-04).
#[server(RemoveGrant, "/api")]
pub async fn remove_grant(grant_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::authz::can_grant_admin;
    use cobalt_core::ids::AdminGrantId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&grant_id, AdminGrantId::parse)?;

    let grant = db
        .find_admin_grant(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    if !can_grant_admin(&context, &grant.target_department) {
        return Err(forbidden());
    }
    db.disable_admin_grant(&id, &session.user)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Permission,
            "revoke",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("admin_grant", id.as_str(), grant.target_department.as_str()),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

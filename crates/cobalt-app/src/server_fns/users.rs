//! Users, affiliations and administrative grants (F-04 / F-05, screen S-04).

use leptos::prelude::*;

use crate::server_fns::views::{TemporaryPassword, UserDetail, UserRow};

/// The people of one organization the caller may administer (C-04-02).
///
/// `filter` matches name, identifier, mail address and 付加情報
/// (`design/screen_user.md` §7).
#[server(ListUsers, "/api")]
pub async fn list_users(
    organization_id: String,
    filter: String,
) -> Result<Vec<UserRow>, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, state};
    use crate::server_fns::support::{department_path, may_manage_user, parse_id, to_server_error};
    use cobalt_core::authz::can_view_organization;
    use cobalt_core::ids::OrganizationId;

    let context = require_context().await?;
    let db = &state().db;
    let organization = parse_id(&organization_id, OrganizationId::parse)?;
    if !can_view_organization(&context, &organization) {
        return Err(forbidden());
    }

    let needle = filter.trim().to_lowercase();
    let departments = db.list_all_departments().await.map_err(to_server_error)?;
    let mut rows = Vec::new();

    for user in db
        .list_users_of_organization(&organization)
        .await
        .map_err(to_server_error)?
    {
        let affiliations = db
            .list_affiliations_of_user(&user.id)
            .await
            .map_err(to_server_error)?;
        // Only people within the caller's reach are listed at all
        // (`design/screen_user.md` §1).
        if !may_manage_user(&context, &affiliations) {
            continue;
        }
        if !needle.is_empty() {
            let haystack = format!(
                "{} {} {} {}",
                user.display_name(),
                user.id,
                user.email,
                user.extra_info.clone().unwrap_or_default()
            )
            .to_lowercase();
            if !haystack.contains(&needle) {
                continue;
            }
        }
        let department_path = affiliations
            .iter()
            .find(|affiliation| affiliation.organization == organization)
            .and_then(|affiliation| affiliation.department.as_ref())
            .map(|department| department_path(&departments, department))
            .unwrap_or_default();

        rows.push(UserRow {
            id: user.id.as_str().to_string(),
            display_name: user.display_name(),
            title: user.title.clone(),
            department_path,
            disabled: user.meta.disabled,
        });
    }
    Ok(rows)
}

/// The detail pane for a user.
#[server(GetUserDetail, "/api")]
pub async fn get_user_detail(user_id: String) -> Result<UserDetail, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{
        department_path, grant_rows, inherited_grant_rows, may_manage_user, parse_id,
        to_server_error,
    };
    use crate::server_fns::views::{AffiliationRow, GrantSource};
    use cobalt_core::ids::UserId;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&user_id, UserId::parse)?;

    let user = db
        .find_user(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    let affiliations = db
        .list_affiliations_of_user(&id)
        .await
        .map_err(to_server_error)?;
    let is_self = id == session.user;
    if !is_self && !may_manage_user(&context, &affiliations) {
        return Err(forbidden());
    }

    let departments = db.list_all_departments().await.map_err(to_server_error)?;
    let mut affiliation_rows = Vec::new();
    for affiliation in &affiliations {
        let Some(organization) = db
            .find_organization(&affiliation.organization)
            .await
            .map_err(to_server_error)?
        else {
            continue;
        };
        affiliation_rows.push(AffiliationRow {
            id: affiliation.id.as_str().to_string(),
            organization_id: organization.id.as_str().to_string(),
            organization_name: organization.name.clone(),
            department_id: affiliation
                .department
                .as_ref()
                .map(|department| department.as_str().to_string()),
            department_path: affiliation
                .department
                .as_ref()
                .map(|department| department_path(&departments, department)),
            is_primary: affiliation.is_primary,
        });
    }

    let direct = db.list_grants_of_user(&id).await.map_err(to_server_error)?;
    let inherited = inherited_grant_rows(db, &departments, &id).await?;

    // Editing oneself is refused for the administrative parts, but a person
    // may always be looked at (`design/08_authz.md` §3.4).
    let can_edit = !is_self && may_manage_user(&context, &affiliations);
    Ok(UserDetail {
        id: user.id.as_str().to_string(),
        family_name: user.family_name.clone(),
        given_name: user.given_name.clone(),
        title: user.title.clone(),
        email: user.email.clone(),
        extra_info: user.extra_info.clone(),
        disabled: user.meta.disabled,
        has_local_credential: db
            .find_credential(&id)
            .await
            .map_err(to_server_error)?
            .is_some(),
        sso_linked: db
            .sso_link_of(&id)
            .await
            .map_err(to_server_error)?
            .is_some(),
        affiliations: affiliation_rows,
        grants: grant_rows(&departments, &direct, GrantSource::Direct),
        inherited_grants: inherited,
        can_edit,
        can_delete: can_edit,
        is_self,
    })
}

/// Register a user (E-04-05).
///
/// Mints the identifier, files the affiliation, prepares the storage area and
/// issues a temporary password, which the caller shows once.
#[server(RegisterUser, "/api")]
pub async fn register_user(
    family_name: String,
    given_name: String,
    title: String,
    email: String,
    extra_info: String,
    organization_id: String,
    department_id: String,
) -> Result<TemporaryPassword, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_domain_error, to_server_error};
    use chrono::Utc;
    use cobalt_core::authz::can_register_user;
    use cobalt_core::ids::{AffiliationId, DepartmentId, OrganizationId, UserId};
    use cobalt_core::models::common::{ActorRef, Meta};
    use cobalt_core::models::org::{Affiliation, User};
    use cobalt_core::models::system::AuditCategory;
    use cobalt_core::validation::{validate_email, validate_extra_info, validate_optional_text};
    use cobalt_db::{generate_temporary_password, NewAuditEntry, Provisioned};

    let session = require_session().await?;
    let context = require_context().await?;
    let app = state();
    let db = &app.db;

    let organization = parse_id(&organization_id, OrganizationId::parse)?;
    if !can_register_user(&context, &organization) {
        return Err(forbidden());
    }
    let department = match department_id.trim() {
        "" => None,
        raw => Some(parse_id(raw, DepartmentId::parse)?),
    };
    if let Some(department) = &department {
        let record = db
            .find_department(department)
            .await
            .map_err(to_server_error)?
            .ok_or_else(forbidden)?;
        if record.organization != organization {
            return Err(ServerFnError::new(
                "所属組織に含まれない部署は選択できません",
            ));
        }
    }

    let now = Utc::now();
    let actor = ActorRef::User(session.user.clone());
    let user = User {
        id: UserId::generate(),
        family_name: validate_name_part("姓", &family_name)?,
        given_name: validate_name_part("名", &given_name)?,
        title: validate_optional_text(
            "title",
            Some(&title),
            50,
            "肩書は50文字以内で入力してください",
        )
        .map_err(to_domain_error)?,
        email: validate_email("email", &email).map_err(to_domain_error)?,
        extra_info: validate_extra_info("extra_info", Some(&extra_info))
            .map_err(to_domain_error)?,
        locale_timezone: None,
        meta: Meta::created(actor.clone(), now),
    };
    db.create_user(&user).await.map_err(to_server_error)?;

    db.create_affiliation(&Affiliation {
        id: AffiliationId::generate(),
        user: user.id.clone(),
        organization,
        department,
        is_primary: true,
        meta: Meta::created(actor.clone(), now),
    })
    .await
    .map_err(to_server_error)?;

    // The storage area follows automatically; a failure warns but does not
    // undo the registration (`design/09_runtime_spec.md` §3.1).
    let storage = app.usable_storage().await;
    let provisioned = db
        .provision_user_storage(&user.id, storage.as_ref(), &session.user)
        .await
        .map_err(to_server_error)?;

    let password = generate_temporary_password();
    db.set_password(&user.id, &password, true, actor)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::User,
            "create",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("user", user.id.as_str(), user.display_name()),
    )
    .await
    .map_err(to_server_error)?;

    Ok(TemporaryPassword {
        user_id: user.id.as_str().to_string(),
        display_name: user.display_name(),
        password,
        storage_warning: (provisioned == Provisioned::Deferred).then(|| {
            "Webストレージの個人用領域はまだ作成されていません。ストレージrootの設定後に補完されます。"
                .to_string()
        }),
    })
}

/// Check one of the two name halves (`design/screen_user.md` §5).
#[cfg(feature = "ssr")]
pub(crate) fn validate_name_part(label: &str, value: &str) -> Result<String, ServerFnError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 50 {
        return Err(ServerFnError::new(format!(
            "{label}は1〜50文字で入力してください"
        )));
    }
    Ok(trimmed.to_string())
}

/// Update a user's own particulars.
#[server(UpdateUser, "/api")]
pub async fn update_user(
    user_id: String,
    family_name: String,
    given_name: String,
    title: String,
    email: String,
    extra_info: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{
        actor_label, may_manage_user, parse_id, to_domain_error, to_server_error,
    };
    use chrono::Utc;
    use cobalt_core::ids::UserId;
    use cobalt_core::models::common::ActorRef;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_core::validation::{validate_email, validate_extra_info, validate_optional_text};
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&user_id, UserId::parse)?;

    let mut user = db
        .find_user(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    let affiliations = db
        .list_affiliations_of_user(&id)
        .await
        .map_err(to_server_error)?;
    if !may_manage_user(&context, &affiliations) {
        return Err(forbidden());
    }

    user.family_name = validate_name_part("姓", &family_name)?;
    user.given_name = validate_name_part("名", &given_name)?;
    user.title = validate_optional_text(
        "title",
        Some(&title),
        50,
        "肩書は50文字以内で入力してください",
    )
    .map_err(to_domain_error)?;
    user.email = validate_email("email", &email).map_err(to_domain_error)?;
    user.extra_info =
        validate_extra_info("extra_info", Some(&extra_info)).map_err(to_domain_error)?;
    user.meta
        .touch(ActorRef::User(session.user.clone()), Utc::now());
    db.save_user(&user).await.map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::User,
            "update",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("user", user.id.as_str(), user.display_name()),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// Disable or re-enable a user (E-04-13 / E-04-15).
#[server(SetUserDisabled, "/api")]
pub async fn set_user_disabled(user_id: String, disabled: bool) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, may_manage_user, parse_id, to_server_error};
    use cobalt_core::ids::UserId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&user_id, UserId::parse)?;

    let user = db
        .find_user(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    let affiliations = db
        .list_affiliations_of_user(&id)
        .await
        .map_err(to_server_error)?;
    if !may_manage_user(&context, &affiliations) {
        return Err(forbidden());
    }

    if disabled {
        db.disable_user(&id, &session.user)
            .await
            .map_err(to_server_error)?;
    } else {
        db.enable_user(&id, &session.user)
            .await
            .map_err(to_server_error)?;
    }

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::User,
            if disabled { "disable" } else { "enable" },
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("user", user.id.as_str(), user.display_name()),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// Issue a fresh temporary password (E-04-12).
///
/// Every session of that user is dropped, and the password is shown once.
#[server(ReissuePassword, "/api")]
pub async fn reissue_password(user_id: String) -> Result<TemporaryPassword, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, may_manage_user, parse_id, to_server_error};
    use cobalt_core::ids::UserId;
    use cobalt_core::models::common::ActorRef;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::{generate_temporary_password, NewAuditEntry};

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&user_id, UserId::parse)?;

    let user = db
        .find_user(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    let affiliations = db
        .list_affiliations_of_user(&id)
        .await
        .map_err(to_server_error)?;
    if !may_manage_user(&context, &affiliations) {
        return Err(forbidden());
    }

    let password = generate_temporary_password();
    db.set_password(&id, &password, true, ActorRef::User(session.user.clone()))
        .await
        .map_err(to_server_error)?;
    db.delete_sessions_of_user(&id, None)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::User,
            "reissue_password",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("user", user.id.as_str(), user.display_name()),
    )
    .await
    .map_err(to_server_error)?;

    Ok(TemporaryPassword {
        user_id: user.id.as_str().to_string(),
        display_name: user.display_name(),
        password,
        storage_warning: None,
    })
}

/// Add an affiliation (E-04-06, and 「メンバー追加」 on S-03).
///
/// The organization's directory permission follows automatically
/// (`design/08_authz.md` §5.3).
#[server(AddAffiliation, "/api")]
pub async fn add_affiliation(
    user_id: String,
    organization_id: String,
    department_id: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use chrono::Utc;
    use cobalt_core::authz::can_register_user;
    use cobalt_core::ids::{AffiliationId, DepartmentId, OrganizationId, UserId};
    use cobalt_core::models::common::{ActorRef, Meta};
    use cobalt_core::models::org::Affiliation;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let app = state();
    let db = &app.db;

    let user = parse_id(&user_id, UserId::parse)?;
    let department = match department_id.trim() {
        "" => None,
        raw => Some(parse_id(raw, DepartmentId::parse)?),
    };

    // Picking a department names its organization implicitly, so the caller
    // may leave the organization empty (S-05 returns one or the other).
    let organization = match organization_id.trim() {
        "" => {
            let Some(department) = &department else {
                return Err(ServerFnError::new(cobalt_core::messages::required("組織")));
            };
            db.find_department(department)
                .await
                .map_err(to_server_error)?
                .ok_or_else(forbidden)?
                .organization
        }
        raw => parse_id(raw, OrganizationId::parse)?,
    };
    if !can_register_user(&context, &organization) {
        return Err(forbidden());
    }
    if let Some(department) = &department {
        let record = db
            .find_department(department)
            .await
            .map_err(to_server_error)?
            .ok_or_else(forbidden)?;
        if record.organization != organization {
            return Err(ServerFnError::new(
                "所属組織に含まれない部署は選択できません",
            ));
        }
    }

    let existing = db
        .list_affiliations_of_user(&user)
        .await
        .map_err(to_server_error)?;
    db.create_affiliation(&Affiliation {
        id: AffiliationId::generate(),
        user: user.clone(),
        organization: organization.clone(),
        department,
        // The first affiliation is the primary one; later ones are not.
        is_primary: existing.is_empty(),
        meta: Meta::created(ActorRef::User(session.user.clone()), Utc::now()),
    })
    .await
    .map_err(to_server_error)?;

    let storage = app.usable_storage().await;
    db.provision_user_storage(&user, storage.as_ref(), &session.user)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::User,
            "add_affiliation",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("user", user.as_str(), user.as_str())
        .detail(format!("所属組織を追加: {organization}")),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// Remove an affiliation (E-04-07 / E-04-08, and 「メンバー削除」 on S-03).
#[server(RemoveAffiliation, "/api")]
pub async fn remove_affiliation(affiliation_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, may_manage_user, parse_id, to_server_error};
    use cobalt_core::ids::AffiliationId;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let id = parse_id(&affiliation_id, AffiliationId::parse)?;

    let affiliation = db
        .find_affiliation(&id)
        .await
        .map_err(to_server_error)?
        .ok_or_else(forbidden)?;
    let affiliations = db
        .list_affiliations_of_user(&affiliation.user)
        .await
        .map_err(to_server_error)?;
    if !may_manage_user(&context, &affiliations) {
        return Err(forbidden());
    }

    db.remove_affiliation(&id, &session.user)
        .await
        .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::User,
            "remove_affiliation",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("user", affiliation.user.as_str(), affiliation.user.as_str())
        .detail(format!("所属組織から除外: {}", affiliation.organization)),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

/// Give one person authority over a department (E-04-09).
#[server(AddUserGrant, "/api")]
pub async fn add_user_grant(
    user_id: String,
    target_department_id: String,
    include_descendants: bool,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{
        actor_label, may_manage_user, parse_id, to_server_error, user_holder,
    };
    use chrono::Utc;
    use cobalt_core::authz::can_grant_admin;
    use cobalt_core::ids::{AdminGrantId, DepartmentId, UserId};
    use cobalt_core::models::common::{ActorRef, Meta};
    use cobalt_core::models::org::AdminGrant;
    use cobalt_core::models::system::AuditCategory;
    use cobalt_db::NewAuditEntry;

    let session = require_session().await?;
    let context = require_context().await?;
    let db = &state().db;
    let user = parse_id(&user_id, UserId::parse)?;
    let target = parse_id(&target_department_id, DepartmentId::parse)?;

    let affiliations = db
        .list_affiliations_of_user(&user)
        .await
        .map_err(to_server_error)?;
    if !may_manage_user(&context, &affiliations) || !can_grant_admin(&context, &target) {
        return Err(forbidden());
    }
    // Editing one's own authority is refused (`design/08_authz.md` §3.4).
    if user == session.user {
        return Err(ServerFnError::new(
            "自分の管理権限を編集することはできません",
        ));
    }

    // The database refuses a target outside the holder's organizations, with
    // the wording the screen expects (§3.3).
    db.create_admin_grant(&AdminGrant {
        id: AdminGrantId::generate(),
        holder: user_holder(&user),
        target_department: target.clone(),
        include_descendants,
        meta: Meta::created(ActorRef::User(session.user.clone()), Utc::now()),
    })
    .await
    .map_err(to_server_error)?;

    db.append_audit(
        NewAuditEntry::success(
            AuditCategory::Permission,
            "grant",
            actor_label(db, &session.user).await?,
        )
        .by(session.user.clone())
        .on("user", user.as_str(), user.as_str())
        .detail(format!("管理権限の対象部署: {target}")),
    )
    .await
    .map_err(to_server_error)?;
    Ok(())
}

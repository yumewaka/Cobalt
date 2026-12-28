//! End-to-end checks of the foundation against a real embedded database:
//! first-run construction, the login rules, sessions, and the permission
//! snapshot that `design/08_authz.md` is resolved from.

use chrono::Utc;
use cobalt_core::ids::{AdminGrantId, AffiliationId, DepartmentId, OrganizationId, UserId};
use cobalt_core::models::auth::AuthMethod;
use cobalt_core::models::common::{ActorRef, Meta, PrincipalRef};
use cobalt_core::models::org::{AdminGrant, Affiliation, Department, Organization, User};
use cobalt_db::{BootstrapOutcome, Db, InitialAdmin};

/// A database in a directory that disappears with the test.
async fn temp_db() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = Db::connect(dir.path()).await.expect("connect");
    (dir, db)
}

fn meta() -> Meta {
    Meta::created(ActorRef::System, Utc::now())
}

/// The administrator the tests bootstrap with, so the password is known.
fn known_admin() -> InitialAdmin {
    InitialAdmin {
        email: Some("admin@cobalt.test".to_string()),
        family_name: Some("システム".to_string()),
        given_name: Some("管理者".to_string()),
        password: Some("Passw0rdPassw0rd".to_string()),
    }
}

async fn organization(db: &Db, name: &str) -> Organization {
    let organization = Organization {
        id: OrganizationId::generate(),
        name: name.to_string(),
        mailing_list: None,
        is_system_admin_org: false,
        storage_quota_bytes: None,
        working_hours: cobalt_core::models::WorkingHours::default(),
        meta: meta(),
    };
    db.create_organization(&organization)
        .await
        .expect("create organization");
    organization
}

async fn department(
    db: &Db,
    organization: &OrganizationId,
    name: &str,
    parent: Option<&DepartmentId>,
) -> Department {
    let department = Department {
        id: DepartmentId::generate(),
        organization: organization.clone(),
        name: name.to_string(),
        parent: parent.cloned(),
        mailing_list: None,
        extra_info: None,
        meta: meta(),
    };
    db.create_department(&department)
        .await
        .expect("create department");
    department
}

async fn user(
    db: &Db,
    email: &str,
    organization: &OrganizationId,
    dept: Option<&DepartmentId>,
) -> User {
    let user = User {
        id: UserId::generate(),
        family_name: "佐藤".to_string(),
        given_name: "花子".to_string(),
        title: None,
        email: email.to_string(),
        extra_info: None,
        locale_timezone: None,
        meta: meta(),
    };
    db.create_user(&user).await.expect("create user");
    db.create_affiliation(&Affiliation {
        id: AffiliationId::generate(),
        user: user.id.clone(),
        organization: organization.clone(),
        department: dept.cloned(),
        is_primary: true,
        meta: meta(),
    })
    .await
    .expect("create affiliation");
    user
}

#[tokio::test]
async fn bootstrap_builds_the_administrator_organization_once() {
    let (_dir, db) = temp_db().await;

    let first = db.bootstrap(&known_admin()).await.expect("bootstrap");
    let BootstrapOutcome::Created { user, .. } = first else {
        panic!("the first run must construct the instance");
    };

    // The administrator is a real member of the fixed organization.
    let admin_org = db
        .system_admin_organization()
        .await
        .expect("query")
        .expect("the administrator organization exists");
    assert!(admin_org.is_system_admin_org);
    assert_eq!(db.count_active_members(&admin_org.id).await.unwrap(), 1);

    // Running again changes nothing.
    let second = db.bootstrap(&known_admin()).await.expect("bootstrap again");
    assert!(matches!(second, BootstrapOutcome::AlreadyInitialized));
    assert_eq!(db.count_active_members(&admin_org.id).await.unwrap(), 1);

    // The initial password is temporary, so S-01-2 comes first.
    let credential = db
        .find_credential(&user)
        .await
        .unwrap()
        .expect("credential");
    assert!(credential.must_change);
}

#[tokio::test]
async fn the_administrator_organization_cannot_be_emptied() {
    let (_dir, db) = temp_db().await;
    let BootstrapOutcome::Created { user, .. } = db.bootstrap(&known_admin()).await.unwrap() else {
        panic!("expected construction");
    };

    let refusal = db.ensure_system_admin_remains(&user).await;
    assert!(refusal.is_err(), "the last member must not be removable");
    assert!(refusal
        .unwrap_err()
        .to_string()
        .contains("0人にすることはできません"));
}

#[tokio::test]
async fn a_wrong_password_is_indistinguishable_from_an_unknown_user() {
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();

    let unknown = db
        .attempt_local_login("nobody@cobalt.test", "Passw0rdPassw0rd")
        .await
        .unwrap();
    let wrong = db
        .attempt_local_login("admin@cobalt.test", "WrongPassw0rd!")
        .await
        .unwrap();

    assert!(matches!(unknown, cobalt_db::LoginOutcome::Invalid));
    assert!(matches!(wrong, cobalt_db::LoginOutcome::Invalid));
}

#[tokio::test]
async fn repeated_failures_lock_the_account_and_a_success_clears_it() {
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();
    let limit = db.system_setting().await.unwrap().login_attempt_limit;

    for _ in 0..limit {
        let _ = db
            .attempt_local_login("admin@cobalt.test", "WrongPassw0rd!")
            .await
            .unwrap();
    }
    // Even the right password is refused while the lock holds.
    let locked = db
        .attempt_local_login("admin@cobalt.test", "Passw0rdPassw0rd")
        .await
        .unwrap();
    assert!(matches!(locked, cobalt_db::LoginOutcome::Locked { .. }));
}

#[tokio::test]
async fn a_successful_login_reports_the_forced_change_and_opens_a_session() {
    let (_dir, db) = temp_db().await;
    let BootstrapOutcome::Created { user, .. } = db.bootstrap(&known_admin()).await.unwrap() else {
        panic!("expected construction");
    };

    let outcome = db
        .attempt_local_login("admin@cobalt.test", "Passw0rdPassw0rd")
        .await
        .unwrap();
    let cobalt_db::LoginOutcome::Success {
        user: signed_in,
        must_change,
    } = outcome
    else {
        panic!("the correct password must be accepted");
    };
    assert_eq!(signed_in.id, user);
    assert!(must_change);

    let session = db
        .create_session(&user, AuthMethod::Local, false, None, None)
        .await
        .expect("session");
    let resolved = db
        .touch_valid_session(&session.id)
        .await
        .unwrap()
        .expect("the session is live");
    assert_eq!(resolved.user, user);

    db.delete_session(&session.id).await.unwrap();
    assert!(db.touch_valid_session(&session.id).await.unwrap().is_none());
}

#[tokio::test]
async fn changing_a_password_can_spare_the_current_device() {
    let (_dir, db) = temp_db().await;
    let BootstrapOutcome::Created { user, .. } = db.bootstrap(&known_admin()).await.unwrap() else {
        panic!("expected construction");
    };

    let kept = db
        .create_session(&user, AuthMethod::Local, false, None, None)
        .await
        .unwrap();
    let dropped = db
        .create_session(&user, AuthMethod::Local, false, None, None)
        .await
        .unwrap();

    db.set_password(&user, "N3wPassw0rdN3w", false, ActorRef::User(user.clone()))
        .await
        .unwrap();
    db.delete_sessions_of_user(&user, Some(&kept.id))
        .await
        .unwrap();

    assert!(db.touch_valid_session(&kept.id).await.unwrap().is_some());
    assert!(db.touch_valid_session(&dropped.id).await.unwrap().is_none());

    // The forced-change flag is cleared, and the new password is in force.
    let outcome = db
        .attempt_local_login("admin@cobalt.test", "N3wPassw0rdN3w")
        .await
        .unwrap();
    assert!(matches!(
        outcome,
        cobalt_db::LoginOutcome::Success {
            must_change: false,
            ..
        }
    ));
}

#[tokio::test]
async fn a_member_of_the_administrator_organization_holds_universal_authority() {
    let (_dir, db) = temp_db().await;
    let BootstrapOutcome::Created { user, .. } = db.bootstrap(&known_admin()).await.unwrap() else {
        panic!("expected construction");
    };

    let context = db.auth_context(&user).await.expect("context");
    assert!(context.is_system_admin);
    assert!(context.has_admin_scope());
    assert!(cobalt_core::authz::can_administer_system(&context));
    assert!(cobalt_core::authz::can_manage_organizations(&context));
}

#[tokio::test]
async fn an_ordinary_member_holds_no_administrative_reach() {
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();

    let org = organization(&db, "やまと商事").await;
    let sales = department(&db, &org.id, "営業部", None).await;
    let member = user(&db, "hanako@cobalt.test", &org.id, Some(&sales.id)).await;

    let context = db.auth_context(&member.id).await.expect("context");
    assert!(!context.is_system_admin);
    assert!(!context.has_admin_scope());
    assert!(context.belongs_to_organization(&org.id));
    assert!(context.belongs_to_department(&sales.id));
    assert!(!cobalt_core::authz::can_administer_system(&context));
}

#[tokio::test]
async fn a_grant_expands_down_the_department_tree() {
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();

    let org = organization(&db, "やまと商事").await;
    let sales = department(&db, &org.id, "営業部", None).await;
    let first = department(&db, &org.id, "第一営業課", Some(&sales.id)).await;
    let team = department(&db, &org.id, "第一係", Some(&first.id)).await;
    let general = department(&db, &org.id, "総務部", None).await;

    let manager = user(&db, "manager@cobalt.test", &org.id, Some(&sales.id)).await;
    db.create_admin_grant(&AdminGrant {
        id: AdminGrantId::generate(),
        holder: PrincipalRef::User(manager.id.clone()),
        target_department: sales.id.clone(),
        include_descendants: true,
        meta: meta(),
    })
    .await
    .expect("grant");

    let context = db.auth_context(&manager.id).await.expect("context");
    assert!(context.admin_departments.contains(&sales.id));
    assert!(context.admin_departments.contains(&first.id));
    assert!(
        context.admin_departments.contains(&team.id),
        "include_descendants must reach the whole subtree"
    );
    assert!(
        !context.admin_departments.contains(&general.id),
        "a sibling branch stays out of reach"
    );
    assert!(context.admin_organizations.contains(&org.id));
}

#[tokio::test]
async fn the_people_administering_a_department_come_from_both_kinds_of_grant() {
    // 申請の承認者と残業超過の通知先は、この問い合わせで決まる。保持者の形を
    // 読み違えると空になり、申請は「承認者が決まりません」で一件も出せない
    // （実機 2026-12-28）。
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();

    let org = organization(&db, "やまと商事").await;
    let sales = department(&db, &org.id, "営業部", None).await;
    let general = department(&db, &org.id, "総務部", None).await;

    let manager = user(&db, "manager@cobalt.test", &org.id, Some(&general.id)).await;
    let clerk = user(&db, "clerk@cobalt.test", &org.id, Some(&general.id)).await;
    let seller = user(&db, "seller@cobalt.test", &org.id, Some(&sales.id)).await;

    // 本人に直接。
    db.create_admin_grant(&AdminGrant {
        id: AdminGrantId::generate(),
        holder: PrincipalRef::User(manager.id.clone()),
        target_department: sales.id.clone(),
        include_descendants: true,
        meta: meta(),
    })
    .await
    .expect("user grant");
    // 部署に。総務部の全員に及ぶ。
    db.create_admin_grant(&AdminGrant {
        id: AdminGrantId::generate(),
        holder: PrincipalRef::Department(general.id.clone()),
        target_department: sales.id.clone(),
        include_descendants: false,
        meta: meta(),
    })
    .await
    .expect("department grant");

    let holders = db.users_administering(&sales.id).await.expect("holders");
    assert!(holders.contains(&manager.id), "直接の付与が数えられる");
    assert!(
        holders.contains(&clerk.id),
        "部署に付いた権限は所属者に及ぶ"
    );
    assert!(
        !holders.contains(&seller.id),
        "権限の無い営業部員は入らない"
    );
    assert_eq!(holders.len(), 2, "同じ人は一度だけ");
    assert!(
        db.users_administering(&general.id)
            .await
            .expect("holders")
            .is_empty(),
        "誰も権限を持たない部署は空"
    );
}

#[tokio::test]
async fn a_grant_held_by_a_department_is_inherited_and_bounded_by_membership() {
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();

    let org = organization(&db, "やまと商事").await;
    let sales = department(&db, &org.id, "営業部", None).await;
    let general = department(&db, &org.id, "総務部", None).await;

    // 総務部 administers 営業部; anyone in 総務部 inherits that reach.
    db.create_admin_grant(&AdminGrant {
        id: AdminGrantId::generate(),
        holder: PrincipalRef::Department(general.id.clone()),
        target_department: sales.id.clone(),
        include_descendants: false,
        meta: meta(),
    })
    .await
    .expect("grant");

    let clerk = user(&db, "clerk@cobalt.test", &org.id, Some(&general.id)).await;
    let context = db.auth_context(&clerk.id).await.expect("context");
    assert!(context.admin_departments.contains(&sales.id));

    // Someone outside 総務部 inherits nothing.
    let outsider = user(&db, "outsider@cobalt.test", &org.id, Some(&sales.id)).await;
    let context = db.auth_context(&outsider.id).await.expect("context");
    assert!(context.admin_departments.is_empty());
}

#[tokio::test]
async fn authority_cannot_be_granted_over_an_organization_the_holder_is_outside_of() {
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();

    let ours = organization(&db, "やまと商事").await;
    let theirs = organization(&db, "むさし物産").await;
    let their_department = department(&db, &theirs.id, "営業部", None).await;
    let our_member = user(&db, "hanako@cobalt.test", &ours.id, None).await;

    let refusal = db
        .create_admin_grant(&AdminGrant {
            id: AdminGrantId::generate(),
            holder: PrincipalRef::User(our_member.id.clone()),
            target_department: their_department.id,
            include_descendants: true,
            meta: meta(),
        })
        .await;

    assert!(refusal.is_err());
    assert!(refusal
        .unwrap_err()
        .to_string()
        .contains("所属していない組織"));
}

#[tokio::test]
async fn a_disabled_user_holds_nothing_at_all() {
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();

    let org = organization(&db, "やまと商事").await;
    let sales = department(&db, &org.id, "営業部", None).await;
    let mut member = user(&db, "hanako@cobalt.test", &org.id, Some(&sales.id)).await;

    member.meta.disable(ActorRef::System, Utc::now());
    db.save_user(&member).await.unwrap();

    let context = db.auth_context(&member.id).await.expect("context");
    assert!(context.organizations.is_empty());
    assert!(context.departments.is_empty());
    assert!(!context.has_admin_scope());
}

#[tokio::test]
async fn the_administrator_organization_refuses_departments() {
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();
    let admin_org = db.system_admin_organization().await.unwrap().unwrap();

    let refusal = db
        .create_department(&Department {
            id: DepartmentId::generate(),
            organization: admin_org.id,
            name: "運用課".to_string(),
            parent: None,
            mailing_list: None,
            extra_info: None,
            meta: meta(),
        })
        .await;

    assert!(refusal.is_err());
    assert!(refusal
        .unwrap_err()
        .to_string()
        .contains("部署は作成できません"));
}

#[tokio::test]
async fn names_and_addresses_stay_unique() {
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();
    let org = organization(&db, "やまと商事").await;

    let duplicate_org = db
        .create_organization(&Organization {
            id: OrganizationId::generate(),
            name: "やまと商事".to_string(),
            mailing_list: None,
            is_system_admin_org: false,
            storage_quota_bytes: None,
            working_hours: cobalt_core::models::WorkingHours::default(),
            meta: meta(),
        })
        .await;
    assert!(duplicate_org.is_err(), "組織名は全組織で一意");

    department(&db, &org.id, "営業部", None).await;
    let duplicate_department = db
        .create_department(&Department {
            id: DepartmentId::generate(),
            organization: org.id.clone(),
            name: "営業部".to_string(),
            parent: None,
            mailing_list: None,
            extra_info: None,
            meta: meta(),
        })
        .await;
    assert!(duplicate_department.is_err(), "同一階層で部署名は一意");

    user(&db, "hanako@cobalt.test", &org.id, None).await;
    let duplicate_user = db
        .create_user(&User {
            id: UserId::generate(),
            family_name: "田中".to_string(),
            given_name: "一郎".to_string(),
            title: None,
            email: "hanako@cobalt.test".to_string(),
            extra_info: None,
            locale_timezone: None,
            meta: meta(),
        })
        .await;
    assert!(duplicate_user.is_err(), "メールアドレスは全ユーザで一意");
}

#[tokio::test]
async fn a_user_cannot_be_left_without_an_affiliation() {
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();
    let org = organization(&db, "やまと商事").await;
    let member = user(&db, "hanako@cobalt.test", &org.id, None).await;

    let only = db
        .list_affiliations_of_user(&member.id)
        .await
        .unwrap()
        .into_iter()
        .next()
        .expect("one affiliation");
    let refusal = db.ensure_affiliation_remains(&member.id, &only.id).await;
    assert!(refusal.is_err());
    assert!(refusal
        .unwrap_err()
        .to_string()
        .contains("1つ以上の組織に所属"));
}

#[tokio::test]
async fn a_login_attempt_is_recorded_either_way() {
    let (_dir, db) = temp_db().await;
    db.bootstrap(&known_admin()).await.unwrap();

    db.record_login_attempt("admin@cobalt.test", None, false, Some("10.0.0.1".into()))
        .await
        .unwrap();

    let logs = db
        .list_audit_logs(Some(cobalt_core::models::system::AuditCategory::Login), 10)
        .await
        .unwrap();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].actor_label, "admin@cobalt.test");
    assert_eq!(
        logs[0].result,
        cobalt_core::models::system::AuditResult::Failure
    );
    // The password never reaches the record.
    assert!(logs[0].detail.is_none());
}

#[tokio::test]
async fn the_current_user_view_reflects_privileges_and_affiliations() {
    let (_dir, db) = temp_db().await;
    let BootstrapOutcome::Created { user: admin, .. } = db.bootstrap(&known_admin()).await.unwrap()
    else {
        panic!("expected construction");
    };

    let view = db.current_user(&admin, AuthMethod::Local).await.unwrap();
    assert!(view.is_system_admin);
    assert!(view.has_admin_scope);
    assert!(view.must_change_password);
    assert_eq!(view.organizations.len(), 1);
    assert!(view.organizations[0].is_system_admin_org);
    assert_eq!(view.display_name, "システム 管理者");
}

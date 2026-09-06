//! The consequences that follow from managing the organization
//! (F-02 … F-05): storage provisioning, the disabling chains, and the rules
//! that refuse to leave the instance in an impossible state.

use chrono::Utc;
use cobalt_core::ids::{AdminGrantId, AffiliationId, DepartmentId, OrganizationId, UserId};
use cobalt_core::models::common::{ActorRef, Meta, PermissionLevel, PrincipalRef};
use cobalt_core::models::org::{AdminGrant, Affiliation, Department, Organization, User};
use cobalt_db::{Db, InitialAdmin, Provisioned};
use cobalt_storage::{StorageRoot, PERSONAL_ROOT_NAME};

/// A database and a usable storage root, both discarded with the test.
async fn fixture() -> (
    tempfile::TempDir,
    tempfile::TempDir,
    Db,
    StorageRoot,
    UserId,
) {
    let db_dir = tempfile::tempdir().expect("db dir");
    let storage_dir = tempfile::tempdir().expect("storage dir");
    let db = Db::connect(db_dir.path()).await.expect("connect");
    let storage = StorageRoot::new(storage_dir.path());
    assert!(storage.probe().await.is_ready());

    let outcome = db
        .bootstrap(&InitialAdmin {
            email: Some("admin@cobalt.test".into()),
            password: Some("Passw0rdPassw0rd".into()),
            ..InitialAdmin::default()
        })
        .await
        .expect("bootstrap");
    let cobalt_db::BootstrapOutcome::Created { user, .. } = outcome else {
        panic!("expected construction");
    };
    (db_dir, storage_dir, db, storage, user)
}

fn meta() -> Meta {
    Meta::created(ActorRef::System, Utc::now())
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
        family_name: "佐藤".into(),
        given_name: "花子".into(),
        title: None,
        email: email.into(),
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
async fn creating_an_organization_prepares_its_storage_area() {
    let (_db_dir, _storage_dir, db, storage, admin) = fixture().await;
    let org = organization(&db, "やまと商事").await;

    let outcome = db
        .provision_organization_storage(&org.id, Some(&storage), &admin)
        .await
        .expect("provision");
    assert_eq!(outcome, Provisioned::Complete);

    // Both the organization directory and its 個人用 container exist on disk…
    assert!(storage.exists("やまと商事").await.unwrap());
    assert!(storage
        .exists(&format!("やまと商事/{PERSONAL_ROOT_NAME}"))
        .await
        .unwrap());

    // …and are recorded, with the roles that keep 個人用 out of the listing.
    let org_node = db
        .find_storage_node_by_path("やまと商事")
        .await
        .unwrap()
        .expect("organization node");
    assert_eq!(
        org_node.node_role,
        cobalt_core::models::storage::NodeRole::OrgRoot
    );
    let personal = db
        .find_storage_node_by_path(&format!("やまと商事/{PERSONAL_ROOT_NAME}"))
        .await
        .unwrap()
        .expect("personal root node");
    assert!(!personal.node_role.is_listable());
}

#[tokio::test]
async fn without_a_storage_root_the_records_are_written_and_the_directories_wait() {
    let (_db_dir, _storage_dir, db, _storage, admin) = fixture().await;
    let org = organization(&db, "やまと商事").await;

    let outcome = db
        .provision_organization_storage(&org.id, None, &admin)
        .await
        .expect("provision");
    assert_eq!(
        outcome,
        Provisioned::Deferred,
        "an unconfigured root must not stop the organization from being managed"
    );
}

#[tokio::test]
async fn registering_a_user_grants_read_access_and_makes_a_personal_area() {
    let (_db_dir, _storage_dir, db, storage, admin) = fixture().await;
    let org = organization(&db, "やまと商事").await;
    db.provision_organization_storage(&org.id, Some(&storage), &admin)
        .await
        .unwrap();

    let member = user(&db, "hanako@cobalt.test", &org.id, None).await;
    let outcome = db
        .provision_user_storage(&member.id, Some(&storage), &admin)
        .await
        .expect("provision");
    assert_eq!(outcome, Provisioned::Complete);

    let personal_path = format!("やまと商事/{PERSONAL_ROOT_NAME}/{}", member.id);
    assert!(storage.exists(&personal_path).await.unwrap());
    let personal = db
        .find_storage_node_by_path(&personal_path)
        .await
        .unwrap()
        .expect("personal node");
    assert_eq!(personal.owner_user, Some(member.id.clone()));

    // The organization's directory is now readable by the newcomer.
    let org_node = db
        .find_storage_node_by_path("やまと商事")
        .await
        .unwrap()
        .expect("organization node");
    let entry = org_node
        .acl
        .iter()
        .find(|entry| entry.principal == PrincipalRef::User(member.id.clone()))
        .expect("read permission");
    assert_eq!(entry.level, PermissionLevel::View);
}

#[tokio::test]
async fn an_automatic_grant_never_weakens_an_existing_one() {
    let (_db_dir, _storage_dir, db, storage, admin) = fixture().await;
    let org = organization(&db, "やまと商事").await;
    db.provision_organization_storage(&org.id, Some(&storage), &admin)
        .await
        .unwrap();
    let member = user(&db, "hanako@cobalt.test", &org.id, None).await;

    // Hand the member edit access, as an administrator might.
    let mut org_node = db
        .find_storage_node_by_path("やまと商事")
        .await
        .unwrap()
        .expect("organization node");
    db.grant_on_node_if_absent(
        &mut org_node,
        PrincipalRef::User(member.id.clone()),
        PermissionLevel::Edit,
        &admin,
    )
    .await
    .unwrap();

    // The automatic read grant must leave that alone (`08_authz.md` §5.3).
    db.provision_user_storage(&member.id, Some(&storage), &admin)
        .await
        .unwrap();

    let org_node = db
        .find_storage_node_by_path("やまと商事")
        .await
        .unwrap()
        .expect("organization node");
    let entries: Vec<_> = org_node
        .acl
        .iter()
        .filter(|entry| entry.principal == PrincipalRef::User(member.id.clone()))
        .collect();
    assert_eq!(entries.len(), 1, "the grant must not be duplicated");
    assert_eq!(entries[0].level, PermissionLevel::Edit);
}

#[tokio::test]
async fn disabling_a_department_moves_its_people_up_and_stops_its_grants() {
    let (_db_dir, _storage_dir, db, _storage, admin) = fixture().await;
    let org = organization(&db, "やまと商事").await;
    let sales = department(&db, &org.id, "営業部", None).await;
    let general = department(&db, &org.id, "総務部", None).await;
    let member = user(&db, "hanako@cobalt.test", &org.id, Some(&sales.id)).await;

    db.create_admin_grant(&AdminGrant {
        id: AdminGrantId::generate(),
        holder: PrincipalRef::Department(sales.id.clone()),
        target_department: general.id.clone(),
        include_descendants: false,
        meta: meta(),
    })
    .await
    .expect("grant");
    assert!(db
        .auth_context(&member.id)
        .await
        .unwrap()
        .admin_departments
        .contains(&general.id));

    db.disable_department(&sales.id, true, &admin)
        .await
        .expect("disable");

    // The person stays in the organization, now directly under it.
    let affiliations = db.list_affiliations_of_user(&member.id).await.unwrap();
    assert_eq!(affiliations.len(), 1);
    assert_eq!(affiliations[0].organization, org.id);
    assert_eq!(affiliations[0].department, None);

    // The authority the department conferred is gone with it.
    let context = db.auth_context(&member.id).await.unwrap();
    assert!(context.admin_departments.is_empty());
}

#[tokio::test]
async fn disabling_a_department_without_cascade_lifts_its_children() {
    let (_db_dir, _storage_dir, db, _storage, admin) = fixture().await;
    let org = organization(&db, "やまと商事").await;
    let sales = department(&db, &org.id, "営業部", None).await;
    let first = department(&db, &org.id, "第一営業課", Some(&sales.id)).await;

    db.disable_department(&sales.id, false, &admin)
        .await
        .expect("disable");

    let remaining = db.list_departments(&org.id).await.unwrap();
    let child = remaining
        .iter()
        .find(|department| department.id == first.id)
        .expect("the child survives");
    assert_eq!(child.parent, None, "it moves under the organization");
}

#[tokio::test]
async fn an_organization_cannot_be_disabled_while_someone_depends_on_it() {
    let (_db_dir, _storage_dir, db, _storage, admin) = fixture().await;
    let org = organization(&db, "やまと商事").await;
    let member = user(&db, "hanako@cobalt.test", &org.id, None).await;

    let refusal = db.disable_organization(&org.id, &admin).await;
    assert!(refusal.is_err());
    assert!(refusal
        .unwrap_err()
        .to_string()
        .contains("他に所属組織がないため"));

    // Give them somewhere else to be, and it goes through.
    let other = organization(&db, "むさし物産").await;
    db.create_affiliation(&Affiliation {
        id: AffiliationId::generate(),
        user: member.id.clone(),
        organization: other.id,
        department: None,
        is_primary: false,
        meta: meta(),
    })
    .await
    .unwrap();
    db.disable_organization(&org.id, &admin)
        .await
        .expect("disable");
}

#[tokio::test]
async fn the_administrator_organization_itself_can_never_be_disabled() {
    let (_db_dir, _storage_dir, db, _storage, admin) = fixture().await;
    let admin_org = db.system_admin_organization().await.unwrap().unwrap();

    let refusal = db.disable_organization(&admin_org.id, &admin).await;
    assert!(refusal.is_err());
}

#[tokio::test]
async fn leaving_an_organization_withdraws_the_authority_held_there() {
    let (_db_dir, _storage_dir, db, _storage, admin) = fixture().await;
    let first_org = organization(&db, "やまと商事").await;
    let second_org = organization(&db, "むさし物産").await;
    let sales = department(&db, &first_org.id, "営業部", None).await;
    let member = user(&db, "hanako@cobalt.test", &first_org.id, Some(&sales.id)).await;

    let second = Affiliation {
        id: AffiliationId::generate(),
        user: member.id.clone(),
        organization: second_org.id.clone(),
        department: None,
        is_primary: false,
        meta: meta(),
    };
    db.create_affiliation(&second).await.unwrap();

    db.create_admin_grant(&AdminGrant {
        id: AdminGrantId::generate(),
        holder: PrincipalRef::User(member.id.clone()),
        target_department: sales.id.clone(),
        include_descendants: true,
        meta: meta(),
    })
    .await
    .expect("grant");

    let first_affiliation = db
        .list_affiliations_of_user(&member.id)
        .await
        .unwrap()
        .into_iter()
        .find(|affiliation| affiliation.organization == first_org.id)
        .expect("the first affiliation");
    db.remove_affiliation(&first_affiliation.id, &admin)
        .await
        .expect("remove");

    let context = db.auth_context(&member.id).await.unwrap();
    assert!(
        context.admin_departments.is_empty(),
        "authority over an organization one has left cannot be kept"
    );
    assert!(context.belongs_to_organization(&second_org.id));
}

#[tokio::test]
async fn the_last_affiliation_cannot_be_removed() {
    let (_db_dir, _storage_dir, db, _storage, admin) = fixture().await;
    let org = organization(&db, "やまと商事").await;
    let member = user(&db, "hanako@cobalt.test", &org.id, None).await;

    let only = db
        .list_affiliations_of_user(&member.id)
        .await
        .unwrap()
        .into_iter()
        .next()
        .expect("one affiliation");
    let refusal = db.remove_affiliation(&only.id, &admin).await;
    assert!(refusal.is_err());
    assert!(refusal
        .unwrap_err()
        .to_string()
        .contains("1つ以上の組織に所属"));
}

#[tokio::test]
async fn a_user_cannot_disable_themselves() {
    let (_db_dir, _storage_dir, db, _storage, admin) = fixture().await;

    let refusal = db.disable_user(&admin, &admin).await;
    assert!(refusal.is_err());
    assert!(refusal
        .unwrap_err()
        .to_string()
        .contains("自分自身を無効化"));
}

#[tokio::test]
async fn disabling_a_user_ends_their_sessions() {
    let (_db_dir, _storage_dir, db, _storage, admin) = fixture().await;
    let org = organization(&db, "やまと商事").await;
    let member = user(&db, "hanako@cobalt.test", &org.id, None).await;

    let session = db
        .create_session(
            &member.id,
            cobalt_core::models::auth::AuthMethod::Local,
            false,
            None,
            None,
        )
        .await
        .unwrap();
    db.disable_user(&member.id, &admin).await.expect("disable");

    assert!(db.touch_valid_session(&session.id).await.unwrap().is_none());
    let context = db.auth_context(&member.id).await.unwrap();
    assert!(context.organizations.is_empty());
}

#[tokio::test]
async fn a_user_cannot_come_back_while_their_organization_is_gone() {
    let (_db_dir, _storage_dir, db, _storage, admin) = fixture().await;
    let org = organization(&db, "やまと商事").await;
    let other = organization(&db, "むさし物産").await;
    let member = user(&db, "hanako@cobalt.test", &org.id, None).await;

    // A second member keeps the organization removable without stranding
    // anyone; disable the organization after moving everyone out.
    db.create_affiliation(&Affiliation {
        id: AffiliationId::generate(),
        user: member.id.clone(),
        organization: other.id.clone(),
        department: None,
        is_primary: false,
        meta: meta(),
    })
    .await
    .unwrap();
    db.disable_user(&member.id, &admin).await.unwrap();
    db.disable_organization(&org.id, &admin).await.unwrap();
    db.disable_organization(&other.id, &admin).await.unwrap();

    let refusal = db.enable_user(&member.id, &admin).await;
    assert!(refusal.is_err());
    assert!(refusal
        .unwrap_err()
        .to_string()
        .contains("有効な所属組織がないため"));
}

#[tokio::test]
async fn a_department_cannot_come_back_while_its_organization_is_gone() {
    let (_db_dir, _storage_dir, db, _storage, admin) = fixture().await;
    let org = organization(&db, "やまと商事").await;
    let sales = department(&db, &org.id, "営業部", None).await;

    db.disable_organization(&org.id, &admin).await.unwrap();
    let refusal = db.enable_department(&sales.id, &admin).await;
    assert!(refusal.is_err());
    assert!(refusal.unwrap_err().to_string().contains("所属組織が無効"));
}

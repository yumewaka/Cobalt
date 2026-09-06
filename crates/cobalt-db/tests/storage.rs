//! The web storage against a real database and a real directory (F-08).
//!
//! The rules worth pinning down are the ones a reader of the code cannot
//! check by eye: who sees what, what an automatic grant does, and that the
//! bytes and the records stay in step.

use chrono::Utc;

use cobalt_core::ids::{AffiliationId, OrganizationId, StorageNodeId, UserId};
use cobalt_core::models::common::{ActorRef, Meta, PermissionLevel, PrincipalRef};
use cobalt_core::models::org::{Affiliation, Organization, User};
use cobalt_db::{Db, InitialAdmin};
use cobalt_storage::{StorageRoot, PERSONAL_ROOT_NAME};

/// A database, a storage root, an organization, and one ordinary member of it.
struct Fixture {
    _db_dir: tempfile::TempDir,
    _storage_dir: tempfile::TempDir,
    db: Db,
    storage: StorageRoot,
    organization: OrganizationId,
    /// The organization's directory.
    org_root: StorageNodeId,
    /// An ordinary member, with read access to the organization directory.
    member: UserId,
    /// The initial administrator, who holds universal authority.
    admin: UserId,
}

async fn fixture() -> Fixture {
    let db_dir = tempfile::tempdir().expect("db dir");
    let storage_dir = tempfile::tempdir().expect("storage dir");
    let db = Db::connect(db_dir.path()).await.expect("connect");
    let storage = StorageRoot::new(storage_dir.path());
    assert!(storage.probe().await.is_ready());

    let cobalt_db::BootstrapOutcome::Created { user: admin, .. } = db
        .bootstrap(&InitialAdmin {
            email: Some("admin@cobalt.test".into()),
            password: Some("Passw0rdPassw0rd".into()),
            ..InitialAdmin::default()
        })
        .await
        .expect("bootstrap")
    else {
        panic!("expected construction");
    };

    let organization = Organization {
        id: OrganizationId::generate(),
        name: "やまと商事".into(),
        mailing_list: None,
        is_system_admin_org: false,
        storage_quota_bytes: None,
        working_hours: cobalt_core::models::WorkingHours::default(),
        meta: meta(),
    };
    db.create_organization(&organization).await.expect("create");
    let member = add_user(&db, "hanako@cobalt.test", &organization.id).await;
    db.provision_organization_storage(&organization.id, Some(&storage), &admin)
        .await
        .expect("provision");
    db.provision_user_storage(&member, Some(&storage), &admin)
        .await
        .expect("provision user");

    let org_root = db
        .find_storage_node_by_path("やまと商事")
        .await
        .unwrap()
        .expect("organization directory")
        .id;

    Fixture {
        _db_dir: db_dir,
        _storage_dir: storage_dir,
        db,
        storage,
        organization: organization.id,
        org_root,
        member,
        admin,
    }
}

fn meta() -> Meta {
    Meta::created(ActorRef::System, Utc::now())
}

async fn add_user(db: &Db, email: &str, organization: &OrganizationId) -> UserId {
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
        department: None,
        is_primary: true,
        meta: meta(),
    })
    .await
    .expect("affiliate");
    user.id
}

#[tokio::test]
async fn a_member_starts_at_their_organization_and_their_own_area() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.member).await.expect("context");

    let roots = it.db.storage_roots(&context, false).await.expect("roots");
    let names: Vec<String> = roots.iter().map(cobalt_db::display_name).collect();

    assert!(names.contains(&"やまと商事".to_string()));
    assert!(
        names.contains(&PERSONAL_ROOT_NAME.to_string()),
        "the personal area shows as 個人用, not as a user identifier: {names:?}"
    );
    // 個人用 の入れ物そのものは一覧に出さない（08_authz §5.4）。
    assert_eq!(
        names
            .iter()
            .filter(|name| *name == PERSONAL_ROOT_NAME)
            .count(),
        1
    );
}

#[tokio::test]
async fn the_personal_container_never_appears_in_a_listing() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.member).await.expect("context");

    let children = it
        .db
        .list_visible_children(&context, &it.org_root)
        .await
        .expect("listing");
    assert!(
        children.is_empty(),
        "個人用 is inside the organization but must not be listed: {:?}",
        children.iter().map(|node| &node.name).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn creating_a_directory_gives_its_creator_edit_rights() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.member).await.expect("context");

    // A member has read access to the organization directory, so they cannot
    // create there.
    let refused = it
        .db
        .create_directory(&context, &it.org_root, "営業部", &it.storage)
        .await;
    assert!(refused.is_err(), "read access is not enough to create");

    // The administrator can, and then hands the member edit rights.
    let admin_context = it.db.auth_context(&it.admin).await.expect("context");
    let created = it
        .db
        .create_directory(&admin_context, &it.org_root, "営業部", &it.storage)
        .await
        .expect("create");
    assert!(it.storage.exists("やまと商事/営業部").await.unwrap());
    assert_eq!(
        cobalt_core::authz::storage_node_level(&admin_context, &created),
        Some(PermissionLevel::Edit)
    );

    let mut node = created.clone();
    it.db
        .grant_on_node_if_absent(
            &mut node,
            PrincipalRef::User(it.member.clone()),
            PermissionLevel::Edit,
            &it.admin,
        )
        .await
        .unwrap();
    let inner = it
        .db
        .create_directory(&context, &node.id, "2026年度", &it.storage)
        .await
        .expect("create as member");
    assert_eq!(
        cobalt_core::authz::storage_node_level(&context, &inner),
        Some(PermissionLevel::Edit),
        "the creator gets edit rights automatically (08_authz §5.3)"
    );
}

#[tokio::test]
async fn a_duplicate_name_is_refused_unless_overwriting_was_asked_for() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.admin).await.expect("context");
    let folder = it
        .db
        .create_directory(&context, &it.org_root, "資料", &it.storage)
        .await
        .expect("create");

    it.db
        .store_file(&context, &folder.id, "計画.md", b"one", false, &it.storage)
        .await
        .expect("first write");

    let refused = it
        .db
        .store_file(&context, &folder.id, "計画.md", b"two", false, &it.storage)
        .await;
    assert!(refused.is_err());
    assert!(refused
        .unwrap_err()
        .to_string()
        .contains("同名のファイルが既に存在します"));

    let replaced = it
        .db
        .store_file(&context, &folder.id, "計画.md", b"two", true, &it.storage)
        .await
        .expect("overwrite");
    assert_eq!(replaced.size, Some(3));
    assert_eq!(
        it.storage
            .read_file("やまと商事/資料/計画.md")
            .await
            .unwrap(),
        b"two"
    );
    // Overwriting reuses the record rather than making a second one.
    let children = it.db.list_storage_children(&folder.id).await.unwrap();
    assert_eq!(children.len(), 1);
}

#[tokio::test]
async fn a_stored_file_knows_its_type_and_whether_it_can_be_edited() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.admin).await.expect("context");
    let folder = it
        .db
        .create_directory(&context, &it.org_root, "資料", &it.storage)
        .await
        .unwrap();

    let text = it
        .db
        .store_file(
            &context,
            &folder.id,
            "計画.md",
            b"# plan",
            false,
            &it.storage,
        )
        .await
        .unwrap();
    assert_eq!(text.content_type.as_deref(), Some("text/markdown"));
    assert!(text.editable_text);

    let binary = it
        .db
        .store_file(&context, &folder.id, "資料.zip", b"PK", false, &it.storage)
        .await
        .unwrap();
    assert_eq!(binary.content_type.as_deref(), Some("application/zip"));
    assert!(!binary.editable_text);
}

#[tokio::test]
async fn renaming_moves_the_bytes_and_everything_underneath() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.admin).await.expect("context");
    let folder = it
        .db
        .create_directory(&context, &it.org_root, "旧名", &it.storage)
        .await
        .unwrap();
    let inner = it
        .db
        .create_directory(&context, &folder.id, "内側", &it.storage)
        .await
        .unwrap();
    it.db
        .store_file(&context, &inner.id, "計画.md", b"x", false, &it.storage)
        .await
        .unwrap();

    it.db
        .rename_storage_node(&context, &folder.id, "新名", &it.storage)
        .await
        .expect("rename");

    assert!(it
        .storage
        .exists("やまと商事/新名/内側/計画.md")
        .await
        .unwrap());
    assert!(!it.storage.exists("やまと商事/旧名").await.unwrap());
    let moved = it
        .db
        .find_storage_node(&inner.id)
        .await
        .unwrap()
        .expect("the child");
    assert_eq!(
        moved.fs_path, "やまと商事/新名/内側",
        "the recorded position follows the move (09 §2.4)"
    );
}

#[tokio::test]
async fn deleting_a_directory_takes_its_contents_but_leaves_the_bytes() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.admin).await.expect("context");
    let folder = it
        .db
        .create_directory(&context, &it.org_root, "資料", &it.storage)
        .await
        .unwrap();
    let file = it
        .db
        .store_file(&context, &folder.id, "計画.md", b"x", false, &it.storage)
        .await
        .unwrap();

    it.db
        .disable_storage_node(&context, &folder.id)
        .await
        .expect("delete");

    assert!(it
        .db
        .list_visible_children(&context, &it.org_root)
        .await
        .unwrap()
        .is_empty());
    let gone = it.db.find_storage_node(&file.id).await.unwrap().unwrap();
    assert!(gone.meta.disabled, "the contents go with the directory");
    assert!(
        it.storage.exists("やまと商事/資料/計画.md").await.unwrap(),
        "deletion is logical; the bytes are the operator's to remove (09 §2.5)"
    );
}

#[tokio::test]
async fn a_name_that_was_deleted_can_be_used_again() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.admin).await.expect("context");

    let first = it
        .db
        .create_directory(&context, &it.org_root, "資料", &it.storage)
        .await
        .unwrap();
    it.db
        .disable_storage_node(&context, &first.id)
        .await
        .expect("delete");

    // 削除は論理削除なので、消した節点は経路を抱えたまま残る。経路に一意の
    // 制約が掛かっていると、同じ名前を作り直せない——**しかも書き込みの
    // 失敗を誰も見ていなかったため、「作成しました」と出たまま一覧に現れ
    // ない**という形でしか表に出なかった（実機確認 2026-08-26）。
    let again = it
        .db
        .create_directory(&context, &it.org_root, "資料", &it.storage)
        .await
        .expect("消した名前は作り直せる");
    assert_ne!(again.id, first.id, "作り直したものは別の節点である");

    let listed = it
        .db
        .list_visible_children(&context, &it.org_root)
        .await
        .unwrap();
    assert_eq!(
        listed.iter().filter(|node| node.name == "資料").count(),
        1,
        "作り直したものが一覧に出て、消したものは出ない"
    );
}

#[tokio::test]
async fn a_file_whose_name_was_deleted_can_be_uploaded_again() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.admin).await.expect("context");

    let first = it
        .db
        .store_file(
            &context,
            &it.org_root,
            "計画.md",
            b"old",
            false,
            &it.storage,
        )
        .await
        .unwrap();
    it.db
        .disable_storage_node(&context, &first.id)
        .await
        .expect("delete");

    let again = it
        .db
        .store_file(
            &context,
            &it.org_root,
            "計画.md",
            b"new",
            false,
            &it.storage,
        )
        .await
        .expect("消した名前は上げ直せる");
    assert_ne!(again.id, first.id);
    assert_eq!(
        it.db
            .list_visible_children(&context, &it.org_root)
            .await
            .unwrap()
            .iter()
            .filter(|node| node.name == "計画.md")
            .count(),
        1
    );
}

#[tokio::test]
async fn applying_a_permission_to_a_subtree_copies_it_down() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.admin).await.expect("context");
    let folder = it
        .db
        .create_directory(&context, &it.org_root, "資料", &it.storage)
        .await
        .unwrap();
    let inner = it
        .db
        .create_directory(&context, &folder.id, "上期", &it.storage)
        .await
        .unwrap();

    let entry = cobalt_core::models::common::PermissionEntry::direct(
        PrincipalRef::User(it.member.clone()),
        PermissionLevel::View,
        it.admin.clone(),
        Utc::now(),
    );
    let written = it
        .db
        .set_storage_acl(&context, &folder.id, vec![entry], true)
        .await
        .expect("apply");
    assert_eq!(written, 2, "the directory and the one below it");

    let child = it.db.find_storage_node(&inner.id).await.unwrap().unwrap();
    let copied = child.acl.first().expect("the copied entry");
    assert_eq!(copied.level, PermissionLevel::View);
    assert_eq!(
        copied.inherited_from.as_ref(),
        Some(&folder.id),
        "the copy records where it came from (08_authz §5.1)"
    );

    // The member can now see it, having had nothing before.
    let member_context = it.db.auth_context(&it.member).await.unwrap();
    let visible = it
        .db
        .list_visible_children(&member_context, &folder.id)
        .await
        .unwrap();
    assert_eq!(visible.len(), 1);
}

#[tokio::test]
async fn a_permission_cannot_be_given_to_another_tenant() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.admin).await.expect("context");
    let other = Organization {
        id: OrganizationId::generate(),
        name: "むさし物産".into(),
        mailing_list: None,
        is_system_admin_org: false,
        storage_quota_bytes: None,
        working_hours: cobalt_core::models::WorkingHours::default(),
        meta: meta(),
    };
    it.db.create_organization(&other).await.unwrap();
    let outsider = add_user(&it.db, "outsider@cobalt.test", &other.id).await;

    let folder = it
        .db
        .create_directory(&context, &it.org_root, "資料", &it.storage)
        .await
        .unwrap();
    let refused = it
        .db
        .set_storage_acl(
            &context,
            &folder.id,
            vec![cobalt_core::models::common::PermissionEntry::direct(
                PrincipalRef::User(outsider),
                PermissionLevel::View,
                it.admin.clone(),
                Utc::now(),
            )],
            false,
        )
        .await;

    assert!(refused.is_err());
    assert!(refused
        .unwrap_err()
        .to_string()
        .contains("他組織のユーザ・部署には権限を付与できません"));
}

#[tokio::test]
async fn an_edit_that_lands_after_someone_elses_is_refused() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.admin).await.expect("context");
    let folder = it
        .db
        .create_directory(&context, &it.org_root, "資料", &it.storage)
        .await
        .unwrap();
    let file = it
        .db
        .store_file(&context, &folder.id, "計画.md", b"one", false, &it.storage)
        .await
        .unwrap();
    let opened_with = file.content_hash.clone().expect("a fingerprint");

    // Someone else saves first.
    it.db
        .save_text_file(
            &context,
            &file.id,
            "theirs",
            Some(&opened_with),
            &it.storage,
        )
        .await
        .expect("their save");

    // The stale editor is told rather than silently winning.
    let refused = it
        .db
        .save_text_file(&context, &file.id, "mine", Some(&opened_with), &it.storage)
        .await;
    assert!(refused.is_err());
    assert!(refused
        .unwrap_err()
        .to_string()
        .contains("他のユーザーによって更新されました"));

    // Overwriting deliberately goes through.
    it.db
        .save_text_file(&context, &file.id, "mine", None, &it.storage)
        .await
        .expect("forced save");
    assert_eq!(
        it.storage
            .read_file("やまと商事/資料/計画.md")
            .await
            .unwrap(),
        b"mine"
    );
}

#[tokio::test]
async fn a_zip_holds_only_what_the_taker_may_see() {
    let it = fixture().await;
    let admin_context = it.db.auth_context(&it.admin).await.expect("context");
    let folder = it
        .db
        .create_directory(&admin_context, &it.org_root, "資料", &it.storage)
        .await
        .unwrap();
    let open = it
        .db
        .store_file(
            &admin_context,
            &folder.id,
            "公開.md",
            b"a",
            false,
            &it.storage,
        )
        .await
        .unwrap();
    it.db
        .store_file(
            &admin_context,
            &folder.id,
            "秘密.md",
            b"b",
            false,
            &it.storage,
        )
        .await
        .unwrap();

    // The member may see the directory and one file inside it.
    for (node, level) in [
        (folder.id.clone(), PermissionLevel::View),
        (open.id.clone(), PermissionLevel::View),
    ] {
        let mut record = it.db.find_storage_node(&node).await.unwrap().unwrap();
        it.db
            .grant_on_node_if_absent(
                &mut record,
                PrincipalRef::User(it.member.clone()),
                level,
                &it.admin,
            )
            .await
            .unwrap();
    }

    let member_context = it.db.auth_context(&it.member).await.unwrap();
    let root = it.db.find_storage_node(&folder.id).await.unwrap().unwrap();
    let taken = it
        .db
        .collect_downloadable(&member_context, &root)
        .await
        .unwrap();
    let names: Vec<&String> = taken.iter().map(|(path, _)| path).collect();
    assert_eq!(names, vec!["資料/公開.md"]);

    // The administrator takes both (`08_authz.md` §2.1).
    let all = it
        .db
        .collect_downloadable(&admin_context, &root)
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
}

#[tokio::test]
async fn something_shared_below_an_unseen_directory_is_still_reachable() {
    let it = fixture().await;
    let admin_context = it.db.auth_context(&it.admin).await.expect("context");
    let hidden = it
        .db
        .create_directory(&admin_context, &it.org_root, "非公開", &it.storage)
        .await
        .unwrap();
    let shared = it
        .db
        .create_directory(&admin_context, &hidden.id, "共有", &it.storage)
        .await
        .unwrap();

    let mut node = it.db.find_storage_node(&shared.id).await.unwrap().unwrap();
    it.db
        .grant_on_node_if_absent(
            &mut node,
            PrincipalRef::User(it.member.clone()),
            PermissionLevel::View,
            &it.admin,
        )
        .await
        .unwrap();

    // Its parent is invisible, so navigation would never arrive; it is offered
    // as a starting point instead (`08_authz.md` §5.1).
    let member_context = it.db.auth_context(&it.member).await.unwrap();
    let roots = it
        .db
        .storage_roots(&member_context, false)
        .await
        .expect("roots");
    assert!(
        roots.iter().any(|root| root.id == shared.id),
        "the shared directory must be reachable: {:?}",
        roots
            .iter()
            .map(cobalt_db::display_name)
            .collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn the_path_shown_admits_the_steps_it_cannot_name() {
    let it = fixture().await;
    let admin_context = it.db.auth_context(&it.admin).await.expect("context");
    let hidden = it
        .db
        .create_directory(&admin_context, &it.org_root, "非公開", &it.storage)
        .await
        .unwrap();
    let shared = it
        .db
        .create_directory(&admin_context, &hidden.id, "共有", &it.storage)
        .await
        .unwrap();
    let mut node = it.db.find_storage_node(&shared.id).await.unwrap().unwrap();
    it.db
        .grant_on_node_if_absent(
            &mut node,
            PrincipalRef::User(it.member.clone()),
            PermissionLevel::View,
            &it.admin,
        )
        .await
        .unwrap();

    let member_context = it.db.auth_context(&it.member).await.unwrap();
    let crumbs = it
        .db
        .breadcrumb(&member_context, &node)
        .await
        .expect("breadcrumb");
    let unseen = crumbs
        .iter()
        .find(|crumb| crumb.id == hidden.id)
        .expect("the step is there");
    assert!(
        unseen.name.is_none(),
        "the step exists in the path but is not named"
    );
    let organization = crumbs
        .iter()
        .find(|crumb| crumb.id == it.org_root)
        .expect("the organization");
    assert_eq!(organization.name.as_deref(), Some("やまと商事"));
}

#[tokio::test]
async fn the_path_steps_over_the_containers_nobody_is_meant_to_see() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.member).await.expect("context");
    let personal = it
        .db
        .personal_areas_of(&it.member)
        .await
        .expect("personal area")
        .pop()
        .expect("one area");
    let inside = it
        .db
        .create_directory(&context, &personal.id, "下書き", &it.storage)
        .await
        .expect("create");

    let crumbs = it.db.breadcrumb(&context, &inside).await.expect("path");
    // 「個人用」 the container sits between the organization and the person's
    // own area, and must not appear as a rung of its own.
    assert!(
        crumbs.iter().all(|crumb| crumb.name.is_some()),
        "no nameless step: {crumbs:?}"
    );
    let names: Vec<_> = crumbs
        .iter()
        .filter_map(|crumb| crumb.name.clone())
        .collect();
    assert_eq!(names, vec!["やまと商事".to_string(), "個人用".to_string()]);
}

#[tokio::test]
async fn a_name_the_file_system_would_mangle_never_reaches_the_disk() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.admin).await.expect("context");

    for name in ["..", "a/b", "報告."] {
        let refused = it
            .db
            .create_directory(&context, &it.org_root, name, &it.storage)
            .await;
        assert!(refused.is_err(), "{name} must be refused");
    }
    // Nothing escaped the organization's directory.
    assert!(!it.storage.exists("a").await.unwrap());
    let _ = it.organization;
}

//! Chat against a real database and a real directory (F-07).
//!
//! The rules pinned here are the ones a reader cannot check by eye: who a
//! membership entry actually covers as affiliations change, that speaking
//! needs only 参照権限 while editing is the author's alone, and that a mention
//! reaches each person once and only when it is new.

use chrono::Utc;

use cobalt_core::ids::{AffiliationId, DepartmentId, OrganizationId, UserId};
use cobalt_core::models::common::{
    ActorRef, AttachmentRef, Meta, PermissionEntry, PermissionLevel, PrincipalRef,
};
use cobalt_core::models::org::{Affiliation, Department, Organization, User};
use cobalt_db::{Db, InitialAdmin};
use cobalt_storage::StorageRoot;

/// A database, a storage root, one organization with a department, and three
/// people: the administrator, a member of the department, and an outsider.
struct Fixture {
    _db_dir: tempfile::TempDir,
    _storage_dir: tempfile::TempDir,
    db: Db,
    storage: StorageRoot,
    organization: OrganizationId,
    department: DepartmentId,
    /// Belongs to the department.
    hanako: UserId,
    /// Belongs to the organization but not the department.
    taro: UserId,
    /// Belongs to another organization entirely.
    outsider: UserId,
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

    let organization = make_organization(&db, "やまと商事", &storage, &admin).await;
    let elsewhere = make_organization(&db, "みなと物産", &storage, &admin).await;

    let department = Department {
        id: DepartmentId::generate(),
        organization: organization.clone(),
        name: "営業部".into(),
        parent: None,
        mailing_list: None,
        extra_info: None,
        meta: meta(),
    };
    db.create_department(&department).await.expect("department");

    let hanako = add_user(
        &db,
        ("田中", "花子"),
        "hanako@cobalt.test",
        &organization,
        Some(&department.id),
    )
    .await;
    let taro = add_user(
        &db,
        ("佐藤", "太郎"),
        "taro@cobalt.test",
        &organization,
        None,
    )
    .await;
    let outsider = add_user(
        &db,
        ("山本", "一郎"),
        "ichiro@cobalt.test",
        &elsewhere,
        None,
    )
    .await;

    Fixture {
        _db_dir: db_dir,
        _storage_dir: storage_dir,
        db,
        storage,
        organization,
        department: department.id,
        hanako,
        taro,
        outsider,
        admin,
    }
}

fn meta() -> Meta {
    Meta::created(ActorRef::System, Utc::now())
}

async fn make_organization(
    db: &Db,
    name: &str,
    storage: &StorageRoot,
    admin: &UserId,
) -> OrganizationId {
    let organization = Organization {
        id: OrganizationId::generate(),
        name: name.into(),
        mailing_list: None,
        is_system_admin_org: false,
        storage_quota_bytes: None,
        working_hours: cobalt_core::models::WorkingHours::default(),
        meta: meta(),
    };
    db.create_organization(&organization).await.expect("create");
    db.provision_organization_storage(&organization.id, Some(storage), admin)
        .await
        .expect("provision");
    organization.id
}

async fn add_user(
    db: &Db,
    name: (&str, &str),
    email: &str,
    organization: &OrganizationId,
    department: Option<&DepartmentId>,
) -> UserId {
    let user = User {
        id: UserId::generate(),
        family_name: name.0.into(),
        given_name: name.1.into(),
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
        department: department.cloned(),
        is_primary: true,
        meta: meta(),
    })
    .await
    .expect("affiliate");
    user.id
}

fn entry(principal: PrincipalRef, level: PermissionLevel, by: &UserId) -> PermissionEntry {
    PermissionEntry::direct(principal, level, by.clone(), Utc::now())
}

/// A space owned by 花子 with the department as a viewing member.
async fn space_with_department(it: &Fixture) -> cobalt_core::models::chat::ChatSpace {
    let context = it.db.auth_context(&it.hanako).await.expect("context");
    it.db
        .create_chat_space(
            &context,
            "開発チーム",
            vec![entry(
                PrincipalRef::Department(it.department.clone()),
                PermissionLevel::View,
                &it.hanako,
            )],
            Some(&it.storage),
        )
        .await
        .expect("create space")
}

#[tokio::test]
async fn creating_a_space_makes_its_attachment_directory_and_names_the_creator_an_editor() {
    let it = fixture().await;
    let space = space_with_department(&it).await;

    assert_eq!(space.owner_organization, it.organization);
    let directory = it
        .db
        .find_storage_node(&space.attachment_dir)
        .await
        .unwrap()
        .expect("attachment directory");
    assert_eq!(directory.fs_path, format!("やまと商事/{}", space.id));
    assert!(
        it.storage.exists(&directory.fs_path).await.unwrap(),
        "the directory exists on disk"
    );
    // 一覧に出さない容器として記録されている（screen_storage §7）。
    assert!(!directory.node_role.is_listable());

    let creator = space
        .members
        .iter()
        .find(|entry| entry.principal == PrincipalRef::User(it.hanako.clone()))
        .expect("the creator is a member");
    assert_eq!(creator.level, PermissionLevel::Edit);
}

#[tokio::test]
async fn a_space_is_not_written_when_its_directory_cannot_be_made() {
    let it = fixture().await;
    let context = it.db.auth_context(&it.hanako).await.expect("context");

    // ストレージrootが無い状態＝E-06-03。
    let refused = it
        .db
        .create_chat_space(&context, "開発チーム", Vec::new(), None)
        .await;
    let message = refused.expect_err("must be refused").to_string();
    assert!(message.contains("添付用の領域"), "{message}");
    assert!(
        it.db
            .visible_chat_spaces(&context)
            .await
            .unwrap()
            .is_empty(),
        "nothing was left behind"
    );
}

#[tokio::test]
async fn a_department_member_sees_the_space_and_an_outsider_does_not() {
    let it = fixture().await;
    let space = space_with_department(&it).await;

    for (user, expected) in [(&it.hanako, true), (&it.taro, false), (&it.outsider, false)] {
        let context = it.db.auth_context(user).await.unwrap();
        let visible = it.db.visible_chat_spaces(&context).await.unwrap();
        assert_eq!(
            visible.iter().any(|held| held.id == space.id),
            expected,
            "visibility of {user}"
        );
    }

    // 「管理者」組織は全スペースに届く（08_authz §4.1）。
    let admin = it.db.auth_context(&it.admin).await.unwrap();
    assert!(it
        .db
        .visible_chat_spaces(&admin)
        .await
        .unwrap()
        .iter()
        .any(|held| held.id == space.id));
}

#[tokio::test]
async fn membership_follows_a_transfer_without_touching_the_space() {
    let it = fixture().await;
    let space = space_with_department(&it).await;

    // 太郎を営業部に入れると、スペースを書き換えずに見えるようになる。
    it.db
        .create_affiliation(&Affiliation {
            id: AffiliationId::generate(),
            user: it.taro.clone(),
            organization: it.organization.clone(),
            department: Some(it.department.clone()),
            is_primary: false,
            meta: meta(),
        })
        .await
        .expect("affiliate");

    let context = it.db.auth_context(&it.taro).await.unwrap();
    assert!(it
        .db
        .visible_chat_spaces(&context)
        .await
        .unwrap()
        .iter()
        .any(|held| held.id == space.id));

    let stored = it.db.find_chat_space(&space.id).await.unwrap().unwrap();
    assert_eq!(
        stored.members, space.members,
        "the space itself is untouched"
    );
}

#[tokio::test]
async fn a_viewer_may_speak_but_not_change_the_settings() {
    let it = fixture().await;
    let space = space_with_department(&it).await;
    // 太郎を参照権限だけで加える。
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let mut members = space.members.clone();
    members.push(entry(
        PrincipalRef::User(it.taro.clone()),
        PermissionLevel::View,
        &it.hanako,
    ));
    it.db
        .set_chat_space_members(&owner, &space.id, members)
        .await
        .expect("set members");

    let taro = it.db.auth_context(&it.taro).await.unwrap();
    it.db
        .post_message(&taro, &space.id, "確認しました", None, Vec::new())
        .await
        .expect("参照権限でも発言できる");
    let refused = it
        .db
        .rename_chat_space(&taro, &space.id, "勝手に改称")
        .await;
    assert!(refused.is_err(), "設定は触れない");
}

#[tokio::test]
async fn only_the_author_may_edit_or_withdraw() {
    let it = fixture().await;
    let space = space_with_department(&it).await;
    let hanako = it.db.auth_context(&it.hanako).await.unwrap();
    let (message, _) = it
        .db
        .post_message(&hanako, &space.id, "最初の一言", None, Vec::new())
        .await
        .unwrap();

    // スペースの編集権限でも、「管理者」組織でも、他人の発言には及ばない。
    let admin = it.db.auth_context(&it.admin).await.unwrap();
    assert!(it
        .db
        .edit_message(&admin, &message.id, "書き換え")
        .await
        .is_err());
    assert!(it.db.revoke_message(&admin, &message.id).await.is_err());

    let (edited, _) = it
        .db
        .edit_message(&hanako, &message.id, "言い直し")
        .await
        .expect("author may edit");
    assert_eq!(edited.body, "言い直し");
    assert!(edited.edited_at.is_some(), "「編集済み」の印が付く");
}

#[tokio::test]
async fn a_withdrawn_message_keeps_its_row_and_loses_its_reactions() {
    let it = fixture().await;
    let space = space_with_department(&it).await;
    let hanako = it.db.auth_context(&it.hanako).await.unwrap();
    let (message, _) = it
        .db
        .post_message(&hanako, &space.id, "取り消す予定", None, Vec::new())
        .await
        .unwrap();
    it.db
        .toggle_reaction(&hanako, &message.id, "👍")
        .await
        .unwrap();

    it.db.revoke_message(&hanako, &message.id).await.unwrap();

    let stored = it.db.find_message(&message.id).await.unwrap().unwrap();
    assert!(stored.revoked);
    assert_eq!(stored.body, "取り消す予定", "データは保持する");
    assert!(it
        .db
        .reactions_to(std::slice::from_ref(&message.id))
        .await
        .unwrap()
        .is_empty());
    // 取り消し済みには反応も編集もできない。
    assert!(it
        .db
        .toggle_reaction(&hanako, &message.id, "👍")
        .await
        .is_err());
    assert!(it
        .db
        .edit_message(&hanako, &message.id, "戻す")
        .await
        .is_err());
}

#[tokio::test]
async fn a_reaction_is_a_toggle() {
    let it = fixture().await;
    let space = space_with_department(&it).await;
    let hanako = it.db.auth_context(&it.hanako).await.unwrap();
    let (message, _) = it
        .db
        .post_message(&hanako, &space.id, "どうでしょう", None, Vec::new())
        .await
        .unwrap();

    assert!(it
        .db
        .toggle_reaction(&hanako, &message.id, "👍")
        .await
        .unwrap());
    assert_eq!(
        it.db
            .reactions_to(std::slice::from_ref(&message.id))
            .await
            .unwrap()
            .len(),
        1
    );
    // 同じ絵文字をもう一度で取り消し。
    assert!(!it
        .db
        .toggle_reaction(&hanako, &message.id, "👍")
        .await
        .unwrap());
    assert!(it
        .db
        .reactions_to(std::slice::from_ref(&message.id))
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_mention_reaches_each_person_once_and_leaves_unknown_names_alone() {
    let it = fixture().await;
    let space = space_with_department(&it).await;
    let hanako = it.db.auth_context(&it.hanako).await.unwrap();

    // 営業部と田中 花子の両方を名指ししても、花子は送信者なので宛先にならず、
    // 部署の側から届く人だけが残る。
    let (_, resolved) = it
        .db
        .post_message(
            &hanako,
            &space.id,
            "@営業部 と @田中 花子 と @誰でもない人 へ",
            None,
            Vec::new(),
        )
        .await
        .unwrap();
    assert!(
        !resolved.recipients.contains(&it.hanako),
        "送信者自身は宛先にしない"
    );
    assert!(
        resolved
            .principals
            .contains(&PrincipalRef::Department(it.department.clone())),
        "部署は解決される: {:?}",
        resolved.principals
    );
    assert_eq!(
        resolved.principals.len(),
        2,
        "解決できない表記は残さない: {:?}",
        resolved.principals
    );
}

#[tokio::test]
async fn editing_tells_only_the_people_the_message_did_not_already_reach() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    // 太郎も参照権限で加えておく。
    let space = it
        .db
        .create_chat_space(
            &owner,
            "連絡",
            vec![
                entry(
                    PrincipalRef::Department(it.department.clone()),
                    PermissionLevel::View,
                    &it.hanako,
                ),
                entry(
                    PrincipalRef::User(it.taro.clone()),
                    PermissionLevel::View,
                    &it.hanako,
                ),
            ],
            Some(&it.storage),
        )
        .await
        .unwrap();

    let (message, first) = it
        .db
        .post_message(
            &owner,
            &space.id,
            "@佐藤 太郎 お願いします",
            None,
            Vec::new(),
        )
        .await
        .unwrap();
    assert_eq!(first.recipients, vec![it.taro.clone()]);

    // 同じ相手を残したまま書き換えても、再通知はしない（E-06-11）。
    let (_, again) = it
        .db
        .edit_message(&owner, &message.id, "@佐藤 太郎 やはり急ぎです")
        .await
        .unwrap();
    assert!(again.is_empty(), "既存の宛先には再通知しない: {again:?}");
}

#[tokio::test]
async fn a_thread_stays_one_level_deep() {
    let it = fixture().await;
    let space = space_with_department(&it).await;
    let hanako = it.db.auth_context(&it.hanako).await.unwrap();
    let (root, _) = it
        .db
        .post_message(&hanako, &space.id, "親", None, Vec::new())
        .await
        .unwrap();
    let (reply, _) = it
        .db
        .post_message(&hanako, &space.id, "子", Some(&root.id), Vec::new())
        .await
        .unwrap();
    // 返信への返信は、同じスレッドに並ぶ。
    let (grandchild, _) = it
        .db
        .post_message(&hanako, &space.id, "孫", Some(&reply.id), Vec::new())
        .await
        .unwrap();
    assert_eq!(grandchild.parent, Some(root.id.clone()));

    let (parent, replies) = it.db.thread_of(&hanako, &root.id).await.unwrap();
    assert_eq!(parent.id, root.id);
    assert_eq!(replies.len(), 2);
    // 会話の本流にはスレッド返信を混ぜない。
    let top = it.db.list_messages(&hanako, &space.id, None).await.unwrap();
    assert_eq!(top.len(), 1);
    assert_eq!(top[0].id, root.id);
}

#[tokio::test]
async fn the_read_tally_counts_the_others_who_reached_this_far() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let space = it
        .db
        .create_chat_space(
            &owner,
            "連絡",
            vec![entry(
                PrincipalRef::User(it.taro.clone()),
                PermissionLevel::View,
                &it.hanako,
            )],
            Some(&it.storage),
        )
        .await
        .unwrap();
    let (message, _) = it
        .db
        .post_message(&owner, &space.id, "読んでください", None, Vec::new())
        .await
        .unwrap();

    // 分母は送信者を除いた閲覧者、つまり太郎ひとり。
    assert_eq!(it.db.read_tally(&space, &message).await.unwrap(), (0, 1));

    let taro = it.db.auth_context(&it.taro).await.unwrap();
    it.db
        .mark_read(&taro, &space.id, &message.id)
        .await
        .unwrap();
    assert_eq!(it.db.read_tally(&space, &message).await.unwrap(), (1, 1));
}

#[tokio::test]
async fn the_unread_count_ignores_ones_own_messages_and_flags_a_mention() {
    let it = fixture().await;
    let space = space_with_department(&it).await;
    let hanako = it.db.auth_context(&it.hanako).await.unwrap();
    let admin = it.db.auth_context(&it.admin).await.unwrap();

    it.db
        .post_message(&hanako, &space.id, "自分の発言", None, Vec::new())
        .await
        .unwrap();
    let stored = it.db.find_chat_space(&space.id).await.unwrap().unwrap();
    assert_eq!(it.db.unread_of(&hanako, &stored).await.unwrap(), (0, false));

    it.db
        .post_message(
            &admin,
            &space.id,
            "@田中 花子 確認をお願いします",
            None,
            Vec::new(),
        )
        .await
        .unwrap();
    let (count, mentioned) = it.db.unread_of(&hanako, &stored).await.unwrap();
    assert_eq!(count, 1);
    assert!(mentioned, "自分宛のメンションは強調する");
}

#[tokio::test]
async fn a_space_cannot_be_left_without_anyone_to_administer_it() {
    let it = fixture().await;
    let space = space_with_department(&it).await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();

    let refused = it
        .db
        .set_chat_space_members(
            &owner,
            &space.id,
            vec![entry(
                PrincipalRef::Department(it.department.clone()),
                PermissionLevel::View,
                &it.hanako,
            )],
        )
        .await;
    let message = refused.expect_err("must be refused").to_string();
    assert!(message.contains("編集権限を持つメンバー"), "{message}");
}

#[tokio::test]
async fn searching_a_space_covers_the_body_the_sender_and_the_attachment() {
    let it = fixture().await;
    let space = space_with_department(&it).await;
    let hanako = it.db.auth_context(&it.hanako).await.unwrap();

    it.db
        .post_message(
            &hanako,
            &space.id,
            "リリース手順を更新しました",
            None,
            Vec::new(),
        )
        .await
        .unwrap();
    it.db
        .post_message(
            &hanako,
            &space.id,
            "",
            None,
            vec![AttachmentRef {
                node: space.attachment_dir.clone(),
                display_name: "議事録.md".into(),
                size: 12,
            }],
        )
        .await
        .unwrap();
    let (revoked, _) = it
        .db
        .post_message(&hanako, &space.id, "リリースは中止", None, Vec::new())
        .await
        .unwrap();
    it.db.revoke_message(&hanako, &revoked.id).await.unwrap();

    let by_body = it
        .db
        .search_in_space(&hanako, &space.id, "リリース")
        .await
        .unwrap();
    assert_eq!(by_body.len(), 1, "取り消し済みは探せない");
    let by_attachment = it
        .db
        .search_in_space(&hanako, &space.id, "議事録")
        .await
        .unwrap();
    assert_eq!(by_attachment.len(), 1);
    let by_sender = it
        .db
        .search_in_space(&hanako, &space.id, "田中")
        .await
        .unwrap();
    assert_eq!(by_sender.len(), 2, "送信者名でも探せる");
}

#[tokio::test]
async fn a_notification_about_the_same_thing_is_refreshed_rather_than_repeated() {
    let it = fixture().await;
    let space = space_with_department(&it).await;
    let source = space.id.to_string();
    let note = cobalt_db::NewNotification {
        category: cobalt_core::models::notification::NotificationCategory::Mention,
        source_kind: cobalt_core::models::notification::NotificationSource::Message,
        source: &source,
        actor: Some(&it.admin),
        summary: "メンションされました",
    };

    it.db
        .notify(std::slice::from_ref(&it.hanako), &note)
        .await
        .unwrap();
    it.db
        .notify(std::slice::from_ref(&it.hanako), &note)
        .await
        .unwrap();
    assert_eq!(
        it.db.unread_notification_count(&it.hanako).await.unwrap(),
        1,
        "未読が残っている間は積み上げない（08_notification §2）"
    );

    // 発生させた本人には出さない。
    it.db
        .notify(std::slice::from_ref(&it.admin), &note)
        .await
        .unwrap();
    assert_eq!(it.db.unread_notification_count(&it.admin).await.unwrap(), 0);
}

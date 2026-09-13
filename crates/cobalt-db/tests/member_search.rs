//! Member search (F-06) against a real database, with the tenant boundary of
//! `design/08_authz.md` §10 as the thing most worth pinning down.

use chrono::Utc;
use cobalt_core::authz::AuthContext;
use cobalt_core::ids::{AffiliationId, DepartmentId, OrganizationId, UserId};
use cobalt_core::models::common::{ActorRef, Meta, PrincipalKind};
use cobalt_core::models::org::{Affiliation, Department, Organization, User};
use cobalt_db::{Db, FoundGroup, InitialAdmin, SearchRequest};

async fn temp_db() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = Db::connect(dir.path()).await.expect("connect");
    db.bootstrap(&InitialAdmin {
        email: Some("admin@cobalt.test".into()),
        password: Some("Passw0rdPassw0rd".into()),
        ..InitialAdmin::default()
    })
    .await
    .expect("bootstrap");
    (dir, db)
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
    db.create_organization(&organization).await.expect("create");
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
    db.create_department(&department).await.expect("create");
    department
}

async fn user(
    db: &Db,
    family: &str,
    given: &str,
    email: &str,
    extra: Option<&str>,
    organization: &OrganizationId,
    dept: Option<&DepartmentId>,
) -> User {
    let user = User {
        id: UserId::generate(),
        family_name: family.into(),
        given_name: given.into(),
        title: None,
        email: email.into(),
        extra_info: extra.map(str::to_string),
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

/// Everything a person searching from `organization` sees.
fn context_in(user: &UserId, organization: &OrganizationId) -> AuthContext {
    let mut context = AuthContext::new(user.clone());
    context.organizations.insert(organization.clone());
    context
}

fn request(needle: &str) -> SearchRequest {
    SearchRequest {
        needle: cobalt_core::search::normalize_query(needle)
            .expect("valid")
            .expect("a term"),
        kinds: vec![
            PrincipalKind::Organization,
            PrincipalKind::Department,
            PrincipalKind::User,
        ],
        organizations: Vec::new(),
        cross_organization: None,
        department_organizations: Vec::new(),
        all_organizations: false,
    }
}

fn names(group: &FoundGroup) -> Vec<&str> {
    group.hits.iter().map(|hit| hit.name.as_str()).collect()
}

#[tokio::test]
async fn a_search_finds_people_departments_and_the_organization_itself() {
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let sales = department(&db, &org.id, "営業部", None).await;
    department(&db, &org.id, "第一営業課", Some(&sales.id)).await;
    let member = user(
        &db,
        "田中",
        "花子",
        "tanaka@example.jp",
        None,
        &org.id,
        Some(&sales.id),
    )
    .await;

    let context = context_in(&member.id, &org.id);
    let outcome = db
        .search_principals(&context, &request("営業"))
        .await
        .expect("search");

    assert_eq!(outcome.groups.len(), 1);
    let found = names(&outcome.groups[0]);
    assert!(found.contains(&"営業部"));
    assert!(
        found.contains(&"第一営業課"),
        "matching is partial, not from the start of the name"
    );
}

#[tokio::test]
async fn a_search_reaches_a_person_by_name_identifier_address_or_extra_info() {
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let member = user(
        &db,
        "田中",
        "花子",
        "tanaka@example.jp",
        Some("EMP-1042"),
        &org.id,
        None,
    )
    .await;
    let context = context_in(&member.id, &org.id);

    for term in ["田中", "tanaka@example.jp", "emp-1042", member.id.as_str()] {
        let outcome = db
            .search_principals(&context, &request(term))
            .await
            .expect("search");
        assert_eq!(outcome.groups.len(), 1, "no hit for {term}");
        assert!(names(&outcome.groups[0]).contains(&"田中 花子"), "{term}");
    }
}

#[tokio::test]
async fn an_ordinary_search_never_leaves_the_searchers_organizations() {
    let (_dir, db) = temp_db().await;
    let ours = organization(&db, "やまと商事").await;
    let theirs = organization(&db, "むさし物産").await;
    let ours_member = user(&db, "田中", "花子", "tanaka@ours.jp", None, &ours.id, None).await;
    user(
        &db,
        "田中",
        "健一",
        "tanaka@theirs.jp",
        None,
        &theirs.id,
        None,
    )
    .await;

    let context = context_in(&ours_member.id, &ours.id);
    let outcome = db
        .search_principals(&context, &request("田中"))
        .await
        .expect("search");

    assert_eq!(outcome.groups.len(), 1);
    assert_eq!(outcome.groups[0].organization, ours.id);
    assert_eq!(names(&outcome.groups[0]), vec!["田中 花子"]);
}

#[tokio::test]
async fn naming_an_organization_reaches_it_and_keeps_the_result_apart() {
    let (_dir, db) = temp_db().await;
    let ours = organization(&db, "やまと商事").await;
    let theirs = organization(&db, "むさし物産").await;
    let ours_member = user(&db, "田中", "花子", "tanaka@ours.jp", None, &ours.id, None).await;
    user(
        &db,
        "田中",
        "健一",
        "tanaka@theirs.jp",
        None,
        &theirs.id,
        None,
    )
    .await;

    let context = context_in(&ours_member.id, &ours.id);
    let mut search = request("田中");
    search.cross_organization = Some(theirs.id.clone());
    let outcome = db
        .search_principals(&context, &search)
        .await
        .expect("search");

    assert_eq!(outcome.groups.len(), 2);
    let crossed = outcome
        .groups
        .iter()
        .find(|group| group.organization == theirs.id)
        .expect("the named organization's group");
    assert!(!crossed.is_own, "the group is marked as another tenant's");
    assert_eq!(names(crossed), vec!["田中 健一"]);
}

#[tokio::test]
async fn a_mail_address_is_not_a_way_to_probe_another_organization() {
    let (_dir, db) = temp_db().await;
    let ours = organization(&db, "やまと商事").await;
    let theirs = organization(&db, "むさし物産").await;
    let ours_member = user(&db, "佐藤", "太郎", "sato@ours.jp", None, &ours.id, None).await;
    user(
        &db,
        "田中",
        "健一",
        "secret@theirs.jp",
        Some("THEIR-EMP-7"),
        &theirs.id,
        None,
    )
    .await;

    let context = context_in(&ours_member.id, &ours.id);
    for term in ["secret@theirs.jp", "their-emp-7"] {
        let mut search = request(term);
        search.cross_organization = Some(theirs.id.clone());
        let outcome = db
            .search_principals(&context, &search)
            .await
            .expect("search");
        assert!(
            outcome.groups.is_empty(),
            "{term} must not confirm anything across the boundary"
        );
        assert!(outcome.cross_organization_empty);
    }

    // The same person is still reachable by name, which is what §10 allows.
    let mut by_name = request("田中");
    by_name.cross_organization = Some(theirs.id.clone());
    let outcome = db
        .search_principals(&context, &by_name)
        .await
        .expect("search");
    assert_eq!(outcome.groups.len(), 1);
}

#[tokio::test]
async fn an_unknown_organization_identifier_says_only_that() {
    let (_dir, db) = temp_db().await;
    let ours = organization(&db, "やまと商事").await;
    let member = user(&db, "佐藤", "太郎", "sato@ours.jp", None, &ours.id, None).await;

    let context = context_in(&member.id, &ours.id);
    let mut search = request("田中");
    search.cross_organization = Some(OrganizationId::generate());
    let outcome = db
        .search_principals(&context, &search)
        .await
        .expect("search");

    assert!(outcome.cross_organization_missing);
    assert!(outcome.groups.is_empty());
}

#[tokio::test]
async fn a_disabled_organization_is_indistinguishable_from_an_absent_one() {
    let (_dir, db) = temp_db().await;
    let ours = organization(&db, "やまと商事").await;
    let mut theirs = organization(&db, "むさし物産").await;
    let member = user(&db, "佐藤", "太郎", "sato@ours.jp", None, &ours.id, None).await;

    theirs.meta.disable(ActorRef::System, Utc::now());
    db.save_organization(&theirs).await.unwrap();

    let context = context_in(&member.id, &ours.id);
    let mut search = request("田中");
    search.cross_organization = Some(theirs.id);
    let outcome = db
        .search_principals(&context, &search)
        .await
        .expect("search");

    assert!(outcome.cross_organization_missing);
}

#[tokio::test]
async fn a_disabled_person_drops_out_of_the_candidates() {
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let searcher = user(&db, "佐藤", "太郎", "sato@ours.jp", None, &org.id, None).await;
    let mut leaver = user(&db, "田中", "花子", "tanaka@ours.jp", None, &org.id, None).await;

    let context = context_in(&searcher.id, &org.id);
    assert_eq!(
        db.search_principals(&context, &request("田中"))
            .await
            .unwrap()
            .groups
            .len(),
        1
    );

    leaver.meta.disable(ActorRef::System, Utc::now());
    db.save_user(&leaver).await.unwrap();

    assert!(
        db.search_principals(&context, &request("田中"))
            .await
            .unwrap()
            .groups
            .is_empty(),
        "a disabled person must not appear as a candidate"
    );
}

#[tokio::test]
async fn the_kind_filter_decides_what_can_come_back() {
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "営業商事").await;
    department(&db, &org.id, "営業部", None).await;
    let member = user(&db, "営業", "太郎", "eigyo@ours.jp", None, &org.id, None).await;
    let context = context_in(&member.id, &org.id);

    let mut only_departments = request("営業");
    only_departments.kinds = vec![PrincipalKind::Department];
    let outcome = db
        .search_principals(&context, &only_departments)
        .await
        .expect("search");
    assert_eq!(names(&outcome.groups[0]), vec!["営業部"]);
}

#[tokio::test]
async fn a_member_of_the_administrator_organization_searches_everywhere() {
    let (_dir, db) = temp_db().await;
    let admin = db
        .list_users_of_organization(&db.system_admin_organization().await.unwrap().unwrap().id)
        .await
        .unwrap()
        .into_iter()
        .next()
        .expect("the initial administrator");
    let ours = organization(&db, "やまと商事").await;
    let theirs = organization(&db, "むさし物産").await;
    user(&db, "田中", "花子", "tanaka@ours.jp", None, &ours.id, None).await;
    user(
        &db,
        "田中",
        "健一",
        "tanaka@theirs.jp",
        None,
        &theirs.id,
        None,
    )
    .await;

    // Universal authority (`design/08_authz.md` §2.1) reaches the search too;
    // without it a system administrator could not pick anyone to administer.
    let context = db.auth_context(&admin.id).await.expect("context");
    assert!(context.is_system_admin);
    let outcome = db
        .search_principals(&context, &request("田中"))
        .await
        .expect("search");
    assert_eq!(outcome.groups.len(), 2);
}

#[tokio::test]
async fn a_confined_search_ignores_organizations_out_of_reach() {
    let (_dir, db) = temp_db().await;
    let ours = organization(&db, "やまと商事").await;
    let theirs = organization(&db, "むさし物産").await;
    let member = user(&db, "田中", "花子", "tanaka@ours.jp", None, &ours.id, None).await;
    user(
        &db,
        "田中",
        "健一",
        "tanaka@theirs.jp",
        None,
        &theirs.id,
        None,
    )
    .await;

    // Naming another tenant's organization in the confined list is not a way
    // in: the caller has to be able to see it.
    let context = context_in(&member.id, &ours.id);
    let mut search = request("田中");
    search.organizations = vec![theirs.id.clone()];
    let outcome = db
        .search_principals(&context, &search)
        .await
        .expect("search");
    assert!(outcome.groups.is_empty());
}

/// 組織へメンバーを足す場面（S-03）の候補。
///
/// **ユーザは全組織から選べる。** 同じ組織の中だけを探すと、既に所属して
/// いる人しか出ず、追加そのものが成立しない——実機でそうなった
///（不具合報告 2026-09-12）。見える範囲に閉じても、他組織の人を足せない
/// ままなので、管理者には全組織を許す（要望 2026-09-13）。
///
/// **部署は当該組織のものだけ。** 他の組織の部署を足せてしまってはいけない。
#[tokio::test]
async fn adding_to_an_organization_offers_everyone_but_only_its_own_departments() {
    let (_dir, db) = temp_db().await;
    let admin_org = organization(&db, "管理者組織").await;
    let sales = organization(&db, "営業部門").await;
    let far = organization(&db, "遠い会社").await;
    let sales_department = department(&db, &sales.id, "第一営業課", None).await;
    user(
        &db,
        "山田",
        "太郎",
        "yamada@sales.jp",
        None,
        &sales.id,
        None,
    )
    .await;
    user(&db, "山田", "次郎", "yamada@far.jp", None, &far.id, None).await;
    let insider = user(
        &db,
        "山田",
        "花子",
        "yamada@admin.jp",
        None,
        &admin_org.id,
        None,
    )
    .await;

    // 「管理者組織」しか見えないが、そこの管理権限は持っている人。
    let mut context = AuthContext::new(insider.id.clone());
    context.organizations.insert(admin_org.id.clone());
    context.admin_organizations.insert(admin_org.id.clone());

    let mut ask = request("山田");
    ask.department_organizations = vec![admin_org.id.clone()];
    ask.all_organizations = true;
    let outcome = db.search_principals(&context, &ask).await.expect("search");
    let found: Vec<&str> = outcome.groups.iter().flat_map(names).collect();
    assert!(found.contains(&"山田 太郎"), "別組織の人が出る: {found:?}");
    assert!(
        found.contains(&"山田 次郎"),
        "遠い組織の人も出る: {found:?}"
    );
    assert!(found.contains(&"山田 花子"), "既に居る人も出る: {found:?}");

    // 他組織の部署は出ない。
    let mut ask = request("第一営業課");
    ask.department_organizations = vec![admin_org.id];
    ask.all_organizations = true;
    let outcome = db.search_principals(&context, &ask).await.expect("search");
    let found: Vec<&str> = outcome.groups.iter().flat_map(names).collect();
    assert!(
        !found.contains(&sales_department.name.as_str()),
        "他組織の部署は候補に出さない: {found:?}"
    );
}

/// 全組織の検索は**権限のある管理者だけ**。
///
/// 画面が組織を名乗っただけでは広がらないことを、サーバ関数の判定
///（`can_register_user`）と同じ形で確かめる。ここは素の検索が自組織に
/// 閉じたままであることの担保。
#[tokio::test]
async fn without_the_wider_flag_the_search_stays_inside_what_is_visible() {
    let (_dir, db) = temp_db().await;
    let ours = organization(&db, "やまと商事").await;
    let theirs = organization(&db, "むさし物産").await;
    let ours_member = user(&db, "山田", "花子", "yamada@ours.jp", None, &ours.id, None).await;
    user(
        &db,
        "山田",
        "太郎",
        "yamada@theirs.jp",
        None,
        &theirs.id,
        None,
    )
    .await;

    let context = context_in(&ours_member.id, &ours.id);
    let mut ask = request("山田");
    ask.department_organizations = vec![ours.id.clone()];
    // 権限が無ければサーバはここを立てない。
    ask.all_organizations = false;
    let outcome = db.search_principals(&context, &ask).await.expect("search");

    let found: Vec<&str> = outcome.groups.iter().flat_map(names).collect();
    assert_eq!(found, vec!["山田 花子"], "自組織に閉じたまま: {found:?}");
}

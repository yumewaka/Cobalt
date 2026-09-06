//! Events against a real database (F-10).
//!
//! The rules worth pinning here are the ones the expansion alone cannot show:
//! who sees how much of an event, and what each of the three edit scopes
//! actually does to the stored records (`design/09_runtime_spec.md` §5.3).

use chrono::{DateTime, Duration, Utc};

use cobalt_core::authz::EventAccess;
use cobalt_core::ids::{AffiliationId, DepartmentId, OrganizationId, UserId};
use cobalt_core::models::common::{
    ActorRef, Meta, PrincipalRef, RecurrenceEnd, RecurrenceFrequency, RecurrenceRule, TimeRange,
};
use cobalt_core::models::org::{Affiliation, Department, Organization, User};
use cobalt_core::models::schedule::{EventVisibility, ExceptionKind};
use cobalt_db::{Db, EventDraft, InitialAdmin, Scope};

/// A database, one organization with a department, and three people.
struct Fixture {
    _db_dir: tempfile::TempDir,
    db: Db,
    organization: OrganizationId,
    department: DepartmentId,
    /// Organizes the events in most tests.
    hanako: UserId,
    /// A colleague in the same organization.
    taro: UserId,
    /// Somebody in a different organization.
    outsider: UserId,
}

async fn fixture() -> Fixture {
    let db_dir = tempfile::tempdir().expect("db dir");
    let db = Db::connect(db_dir.path()).await.expect("connect");
    let cobalt_db::BootstrapOutcome::Created { .. } = db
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

    let organization = make_organization(&db, "やまと商事").await;
    let elsewhere = make_organization(&db, "みなと物産").await;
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
        db,
        organization,
        department: department.id,
        hanako,
        taro,
        outsider,
    }
}

fn meta() -> Meta {
    Meta::created(ActorRef::System, Utc::now())
}

async fn make_organization(db: &Db, name: &str) -> OrganizationId {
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

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .expect("timestamp")
        .with_timezone(&Utc)
}

fn span(from: &str, to: &str) -> TimeRange {
    TimeRange {
        start_at: at(from),
        end_at: at(to),
        all_day: false,
    }
}

fn draft(title: &str, period: TimeRange) -> EventDraft {
    EventDraft {
        title: title.into(),
        period,
        location: Some("第1会議室".into()),
        note: None,
        visibility: EventVisibility::Title,
        recurrence: None,
        participants: Vec::new(),
        notify_by_mail: false,
    }
}

/// Every Monday from 3 August, with no end.
fn weekly() -> RecurrenceRule {
    RecurrenceRule {
        frequency: RecurrenceFrequency::Weekly,
        interval: 1,
        by_weekday: Vec::new(),
        by_monthday: None,
        end_kind: RecurrenceEnd::Never,
        count: None,
        until: None,
    }
}

#[tokio::test]
async fn a_colleague_sees_the_title_but_a_stranger_sees_nothing() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let event = it
        .db
        .create_event(
            &owner,
            draft(
                "定例会議",
                span("2026-08-10T10:00:00Z", "2026-08-10T11:00:00Z"),
            ),
        )
        .await
        .expect("create");
    assert_eq!(event.organization, it.organization);

    let window = span("2026-08-10T00:00:00Z", "2026-08-11T00:00:00Z");
    // 同組織の同僚には「表題まで」。
    let colleague = it.db.auth_context(&it.taro).await.unwrap();
    let seen = it
        .db
        .events_in_window(&colleague, std::slice::from_ref(&it.hanako), window.clone())
        .await
        .unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].access, EventAccess::TitleOnly);

    // 他組織からは1件も見えない。
    let stranger = it.db.auth_context(&it.outsider).await.unwrap();
    let hidden = it
        .db
        .events_in_window(&stranger, std::slice::from_ref(&it.hanako), window)
        .await
        .unwrap();
    assert!(hidden.is_empty());
}

#[tokio::test]
async fn a_private_event_shows_only_that_the_time_is_taken() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let mut secret = draft("面談", span("2026-08-10T10:00:00Z", "2026-08-10T11:00:00Z"));
    secret.visibility = EventVisibility::Private;
    it.db.create_event(&owner, secret).await.expect("create");

    let window = span("2026-08-10T00:00:00Z", "2026-08-11T00:00:00Z");
    let colleague = it.db.auth_context(&it.taro).await.unwrap();
    let seen = it
        .db
        .events_in_window(&colleague, std::slice::from_ref(&it.hanako), window.clone())
        .await
        .unwrap();
    assert_eq!(seen[0].access, EventAccess::BusyOnly);

    // 本人には全部見える。
    let mine = it
        .db
        .events_in_window(&owner, std::slice::from_ref(&it.hanako), window)
        .await
        .unwrap();
    assert_eq!(mine[0].access, EventAccess::Full);
}

#[tokio::test]
async fn an_invitation_cannot_leave_the_organization() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let mut inviting = draft(
        "打合せ",
        span("2026-08-10T10:00:00Z", "2026-08-10T11:00:00Z"),
    );
    inviting.participants = vec![PrincipalRef::User(it.outsider.clone())];

    let refused = it.db.create_event(&owner, inviting).await;
    let message = refused.expect_err("must be refused").to_string();
    assert!(message.contains("他組織のユーザー"), "{message}");
}

#[tokio::test]
async fn a_participant_sees_everything_and_gets_it_on_their_calendar() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let mut inviting = draft(
        "打合せ",
        span("2026-08-10T10:00:00Z", "2026-08-10T11:00:00Z"),
    );
    inviting.visibility = EventVisibility::Private;
    inviting.participants = vec![PrincipalRef::Department(it.department.clone())];
    it.db.create_event(&owner, inviting).await.expect("create");

    // 太郎は営業部ではないので、非公開の予定は「予定あり」まで。
    let taro = it.db.auth_context(&it.taro).await.unwrap();
    let window = span("2026-08-10T00:00:00Z", "2026-08-11T00:00:00Z");
    let seen = it
        .db
        .events_in_window(&taro, std::slice::from_ref(&it.hanako), window.clone())
        .await
        .unwrap();
    assert_eq!(seen[0].access, EventAccess::BusyOnly);

    // 部署ごと招かれた花子自身は主催者。営業部に太郎を入れると全内容が見える。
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
        .unwrap();
    let taro = it.db.auth_context(&it.taro).await.unwrap();
    let seen = it
        .db
        .events_in_window(&taro, std::slice::from_ref(&it.hanako), window)
        .await
        .unwrap();
    assert_eq!(seen[0].access, EventAccess::Full, "招待は所属に追従する");
}

#[tokio::test]
async fn only_the_organizer_may_change_an_event() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let event = it
        .db
        .create_event(
            &owner,
            draft(
                "定例会議",
                span("2026-08-10T10:00:00Z", "2026-08-10T11:00:00Z"),
            ),
        )
        .await
        .unwrap();

    let colleague = it.db.auth_context(&it.taro).await.unwrap();
    let refused = it
        .db
        .update_event(
            &colleague,
            &event.id,
            None,
            draft(
                "横取り",
                span("2026-08-10T10:00:00Z", "2026-08-10T11:00:00Z"),
            ),
            Scope::All,
        )
        .await;
    assert!(refused.is_err());
    assert!(it
        .db
        .delete_event(&colleague, &event.id, None, Scope::All)
        .await
        .is_err());
}

#[tokio::test]
async fn this_one_only_becomes_an_exception() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let mut repeating = draft(
        "定例会議",
        span("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
    );
    repeating.recurrence = Some(weekly());
    let event = it.db.create_event(&owner, repeating).await.unwrap();

    // 8/10 の回だけ 14 時に動かす。
    let mut moved = draft(
        "定例会議",
        span("2026-08-10T14:00:00Z", "2026-08-10T15:00:00Z"),
    );
    moved.recurrence = Some(weekly());
    it.db
        .update_event(
            &owner,
            &event.id,
            Some(at("2026-08-10T10:00:00Z")),
            moved,
            Scope::ThisOne,
        )
        .await
        .expect("update");

    let exceptions = it.db.exceptions_of(&event.id).await.unwrap();
    assert_eq!(exceptions.len(), 1);
    assert_eq!(exceptions[0].kind, ExceptionKind::Modified);

    // 予定そのものは動いていない。他の回は元のまま。
    let stored = it.db.find_event(&event.id).await.unwrap().unwrap();
    assert_eq!(stored.period.start_at, at("2026-08-03T10:00:00Z"));

    let seen = it
        .db
        .events_in_window(
            &owner,
            std::slice::from_ref(&it.hanako),
            span("2026-08-03T00:00:00Z", "2026-08-25T00:00:00Z"),
        )
        .await
        .unwrap();
    let starts: Vec<String> = seen
        .iter()
        .map(|dated| dated.occurrence.period.start_at.to_rfc3339())
        .collect();
    assert!(
        starts.iter().any(|s| s.starts_with("2026-08-10T14:00")),
        "動かした回: {starts:?}"
    );
    assert!(
        starts.iter().any(|s| s.starts_with("2026-08-17T10:00")),
        "後の回は元のまま"
    );
}

#[tokio::test]
async fn this_and_following_cuts_the_series_and_starts_a_new_one() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let mut repeating = draft(
        "定例会議",
        span("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
    );
    repeating.recurrence = Some(weekly());
    let original = it.db.create_event(&owner, repeating).await.unwrap();

    // 8/17 以降を 15 時に。
    let mut later = draft(
        "定例会議（時間変更）",
        span("2026-08-17T15:00:00Z", "2026-08-17T16:00:00Z"),
    );
    later.recurrence = Some(weekly());
    let successor = it
        .db
        .update_event(
            &owner,
            &original.id,
            Some(at("2026-08-17T10:00:00Z")),
            later,
            Scope::ThisAndFollowing,
        )
        .await
        .expect("split");
    assert_ne!(successor.id, original.id, "新しい予定ができる");

    // 元の予定は 8/17 の直前で打ち切られている。
    let stored = it.db.find_event(&original.id).await.unwrap().unwrap();
    let rule = stored.recurrence.expect("規則");
    assert_eq!(rule.end_kind, RecurrenceEnd::Until);
    assert!(rule.until.unwrap() < at("2026-08-17T10:00:00Z"));

    let seen = it
        .db
        .events_in_window(
            &owner,
            std::slice::from_ref(&it.hanako),
            span("2026-08-01T00:00:00Z", "2026-09-01T00:00:00Z"),
        )
        .await
        .unwrap();
    let starts: Vec<String> = seen
        .iter()
        .map(|dated| dated.occurrence.period.start_at.to_rfc3339())
        .collect();
    // 8/3・8/10 は元のまま10時、8/17 以降は15時。重複しない。
    assert!(starts.iter().any(|s| s.starts_with("2026-08-03T10:00")));
    assert!(starts.iter().any(|s| s.starts_with("2026-08-10T10:00")));
    assert!(starts.iter().any(|s| s.starts_with("2026-08-17T15:00")));
    assert!(
        !starts.iter().any(|s| s.starts_with("2026-08-17T10:00")),
        "元の回は残らない: {starts:?}"
    );
}

#[tokio::test]
async fn changing_the_timing_of_the_whole_series_discards_the_exceptions() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let mut repeating = draft(
        "定例会議",
        span("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
    );
    repeating.recurrence = Some(weekly());
    let event = it.db.create_event(&owner, repeating).await.unwrap();

    // まず1回だけ動かして例外を作る。
    let mut moved = draft(
        "定例会議",
        span("2026-08-10T14:00:00Z", "2026-08-10T15:00:00Z"),
    );
    moved.recurrence = Some(weekly());
    it.db
        .update_event(
            &owner,
            &event.id,
            Some(at("2026-08-10T10:00:00Z")),
            moved,
            Scope::ThisOne,
        )
        .await
        .unwrap();
    assert_eq!(it.db.exceptions_of(&event.id).await.unwrap().len(), 1);

    // 件名だけ変える「すべて」は、回の対応が崩れないので例外を残す。
    let mut renamed = draft(
        "週次会議",
        span("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
    );
    renamed.recurrence = Some(weekly());
    it.db
        .update_event(&owner, &event.id, None, renamed, Scope::All)
        .await
        .unwrap();
    assert_eq!(
        it.db.exceptions_of(&event.id).await.unwrap().len(),
        1,
        "日時が動かないなら例外は残る"
    );

    // 日時の規則が動く「すべて」は、回の対応が取れなくなるので例外を捨てる（§5.3）。
    let mut rescheduled = draft(
        "週次会議",
        span("2026-08-04T10:00:00Z", "2026-08-04T11:00:00Z"),
    );
    rescheduled.recurrence = Some(weekly());
    it.db
        .update_event(&owner, &event.id, None, rescheduled, Scope::All)
        .await
        .unwrap();
    assert!(
        it.db.exceptions_of(&event.id).await.unwrap().is_empty(),
        "日時が動いたら例外は破棄する"
    );
}

#[tokio::test]
async fn deleting_one_occurrence_leaves_the_rest() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let mut repeating = draft(
        "定例会議",
        span("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
    );
    repeating.recurrence = Some(weekly());
    let event = it.db.create_event(&owner, repeating).await.unwrap();

    it.db
        .delete_event(
            &owner,
            &event.id,
            Some(at("2026-08-10T10:00:00Z")),
            Scope::ThisOne,
        )
        .await
        .expect("delete one");

    let exceptions = it.db.exceptions_of(&event.id).await.unwrap();
    assert_eq!(exceptions[0].kind, ExceptionKind::Cancelled);

    let seen = it
        .db
        .events_in_window(
            &owner,
            std::slice::from_ref(&it.hanako),
            span("2026-08-01T00:00:00Z", "2026-08-25T00:00:00Z"),
        )
        .await
        .unwrap();
    let days: Vec<u32> = seen
        .iter()
        .map(|dated| chrono::Datelike::day(&dated.occurrence.period.start_at))
        .collect();
    assert_eq!(days, vec![3, 17, 24]);
}

#[tokio::test]
async fn deleting_from_one_occurrence_ends_the_series_there() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let mut repeating = draft(
        "定例会議",
        span("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
    );
    repeating.recurrence = Some(weekly());
    let event = it.db.create_event(&owner, repeating).await.unwrap();

    it.db
        .delete_event(
            &owner,
            &event.id,
            Some(at("2026-08-17T10:00:00Z")),
            Scope::ThisAndFollowing,
        )
        .await
        .expect("delete following");

    let seen = it
        .db
        .events_in_window(
            &owner,
            std::slice::from_ref(&it.hanako),
            span("2026-08-01T00:00:00Z", "2026-09-01T00:00:00Z"),
        )
        .await
        .unwrap();
    let days: Vec<u32> = seen
        .iter()
        .map(|dated| chrono::Datelike::day(&dated.occurrence.period.start_at))
        .collect();
    assert_eq!(days, vec![3, 10], "17日以降は無くなる");
}

#[tokio::test]
async fn deleting_the_whole_event_removes_it_from_every_calendar() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let event = it
        .db
        .create_event(
            &owner,
            draft(
                "定例会議",
                span("2026-08-10T10:00:00Z", "2026-08-10T11:00:00Z"),
            ),
        )
        .await
        .unwrap();

    it.db
        .delete_event(&owner, &event.id, None, Scope::All)
        .await
        .unwrap();
    let seen = it
        .db
        .events_in_window(
            &owner,
            std::slice::from_ref(&it.hanako),
            span("2026-08-01T00:00:00Z", "2026-09-01T00:00:00Z"),
        )
        .await
        .unwrap();
    assert!(seen.is_empty());
    // 直接指定しても届かない。
    assert!(it
        .db
        .require_visible_event(&owner, &event.id)
        .await
        .is_err());
}

#[tokio::test]
async fn a_draft_is_checked_before_anything_is_written() {
    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();

    let mut backwards = draft(
        "定例会議",
        span("2026-08-10T11:00:00Z", "2026-08-10T10:00:00Z"),
    );
    backwards.title = "定例会議".into();
    assert!(it.db.create_event(&owner, backwards).await.is_err());

    let mut nameless = draft("", span("2026-08-10T10:00:00Z", "2026-08-10T11:00:00Z"));
    nameless.title = "   ".into();
    assert!(it.db.create_event(&owner, nameless).await.is_err());

    let mut over_counted = draft(
        "定例会議",
        span("2026-08-10T10:00:00Z", "2026-08-10T11:00:00Z"),
    );
    over_counted.recurrence = Some(RecurrenceRule {
        end_kind: RecurrenceEnd::Count,
        count: Some(501),
        ..weekly()
    });
    assert!(it.db.create_event(&owner, over_counted).await.is_err());

    // 何も書かれていない。
    let seen = it
        .db
        .events_in_window(
            &owner,
            std::slice::from_ref(&it.hanako),
            span("2026-08-01T00:00:00Z", "2026-09-01T00:00:00Z"),
        )
        .await
        .unwrap();
    assert!(seen.is_empty());
}

#[tokio::test]
async fn a_calendar_shows_only_the_people_asked_for() {
    let it = fixture().await;
    let hanako = it.db.auth_context(&it.hanako).await.unwrap();
    let taro = it.db.auth_context(&it.taro).await.unwrap();
    it.db
        .create_event(
            &hanako,
            draft(
                "花子の予定",
                span("2026-08-10T10:00:00Z", "2026-08-10T11:00:00Z"),
            ),
        )
        .await
        .unwrap();
    it.db
        .create_event(
            &taro,
            draft(
                "太郎の予定",
                span("2026-08-10T13:00:00Z", "2026-08-10T14:00:00Z"),
            ),
        )
        .await
        .unwrap();

    let window = span("2026-08-10T00:00:00Z", "2026-08-11T00:00:00Z");
    // 同じ組織でも、頼んだ相手の分しか出さない。
    let only_hanako = it
        .db
        .events_in_window(&hanako, std::slice::from_ref(&it.hanako), window.clone())
        .await
        .unwrap();
    assert_eq!(only_hanako.len(), 1);
    assert_eq!(only_hanako[0].event.title, "花子の予定");

    let both = it
        .db
        .events_in_window(&hanako, &[it.hanako.clone(), it.taro.clone()], window)
        .await
        .unwrap();
    assert_eq!(both.len(), 2);
    // 時系列に並ぶ。
    assert!(both[0].occurrence.period.start_at < both[1].occurrence.period.start_at);
}

#[tokio::test]
async fn the_reminder_looks_only_a_day_ahead() {
    use cobalt_core::recurrence::next_occurrence;

    let it = fixture().await;
    let owner = it.db.auth_context(&it.hanako).await.unwrap();
    let mut repeating = draft(
        "定例会議",
        span("2026-08-03T10:00:00Z", "2026-08-03T11:00:00Z"),
    );
    repeating.recurrence = Some(weekly());
    let event = it.db.create_event(&owner, repeating).await.unwrap();
    let exceptions = it.db.exceptions_of(&event.id).await.unwrap();

    let now = at("2026-08-09T12:00:00Z");
    let horizon = now + Duration::hours(24);
    let next = next_occurrence(&event, &exceptions, now, horizon).expect("翌日の回");
    assert_eq!(next.period.start_at, at("2026-08-10T10:00:00Z"));

    // 2日先の回は、24時間の窓には入らない。
    let quiet = at("2026-08-11T12:00:00Z");
    assert!(next_occurrence(&event, &exceptions, quiet, quiet + Duration::hours(24)).is_none());
}

//! End-to-end checks of the workflow store against a real embedded database
//! (`design/07_data_model.md` §13, `design/08_authz.md` §15).
//!
//! What is worth checking here is the machinery that only exists once a
//! database is involved: that a delegation cannot be arranged twice over the
//! same day, that it may not reach across organizations, and that retiring a
//! form leaves the requests already travelling alone.

use chrono::{NaiveDate, Utc};
use cobalt_core::ids::{AdminGrantId, AffiliationId, DepartmentId, OrganizationId, UserId};
use cobalt_core::models::common::{ActorRef, Meta, PrincipalRef};
use cobalt_core::models::org::{AdminGrant, Affiliation, Department, Organization, User};
use cobalt_core::models::request::{FieldType, FormField, FormKind, RequestStatus, StepDecision};
use cobalt_db::{Db, FormDraft};

/// A database in a directory that disappears with the test.
async fn temp_db() -> (tempfile::TempDir, Db) {
    let dir = tempfile::tempdir().expect("temp dir");
    let db = Db::connect(dir.path()).await.expect("connect");
    (dir, db)
}

fn meta() -> Meta {
    Meta::created(ActorRef::System, Utc::now())
}

fn day(raw: &str) -> NaiveDate {
    raw.parse().expect("date")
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

fn leave_draft() -> FormDraft {
    FormDraft {
        name: "有給休暇申請".to_string(),
        kind: FormKind::Leave,
        steps: 1,
        fields: vec![FormField {
            key: "period".to_string(),
            label: "期間".to_string(),
            field_type: FieldType::DateRange,
            required: true,
            choices: Vec::new(),
            order: 1,
        }],
        remind_after_days: Some(3),
        description: String::new(),
    }
}

// --- 様式 ------------------------------------------------------------------

#[tokio::test]
async fn a_form_key_that_cannot_address_a_value_is_refused() {
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let admin = user(&db, "admin@cobalt.test", &org.id, None).await;

    for bad in ["期間", "start date", "start-date", ""] {
        let mut draft = leave_draft();
        draft.fields[0].key = bad.to_string();
        draft.fields[0].field_type = FieldType::DateRange;
        let refusal = db
            .save_request_form(&admin.id, org.id.clone(), None, &draft)
            .await;
        // 鍵は提出された値との対応づけに使う。読めない鍵を許すと、どの項目の
        // 値なのかが後から分からなくなる。
        assert!(refusal.is_err(), "「{bad}」 must not be accepted as a key");
    }

    let mut good = leave_draft();
    good.fields[0].key = "period_2".to_string();
    db.save_request_form(&admin.id, org.id, None, &good)
        .await
        .expect("an ascii key with an underscore is fine");
}

#[tokio::test]
async fn a_leave_form_without_a_range_is_refused_because_attendance_reads_it() {
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let admin = user(&db, "admin@cobalt.test", &org.id, None).await;

    let mut draft = leave_draft();
    draft.fields[0].field_type = FieldType::Text;
    let refusal = db.save_request_form(&admin.id, org.id, None, &draft).await;
    assert!(
        refusal.is_err(),
        "受理されても何日を休むのか読めない様式は保存できない"
    );
}

#[tokio::test]
async fn retiring_a_form_takes_it_off_the_list_without_disturbing_it() {
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let admin = user(&db, "admin@cobalt.test", &org.id, None).await;

    let form = db
        .save_request_form(&admin.id, org.id.clone(), None, &leave_draft())
        .await
        .expect("save");
    assert_eq!(db.list_request_forms(&org.id).await.unwrap().len(), 1);

    db.disable_request_form(&admin.id, &form.id)
        .await
        .expect("retire");

    // 新規の申請には選べなくなる（E-19-11）。
    assert!(db.list_request_forms(&org.id).await.unwrap().is_empty());
    // ただし記録は残る。進行中の申請は焼き付けた定義で動き続ける。
    let held = db
        .find_request_form(&form.id)
        .await
        .unwrap()
        .expect("the record itself survives");
    assert!(!held.meta.is_active());
}

// --- 委任 ------------------------------------------------------------------

#[tokio::test]
async fn a_delegation_takes_effect_only_within_its_stretch() {
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let owner = user(&db, "owner@cobalt.test", &org.id, None).await;
    let stand_in = user(&db, "standin@cobalt.test", &org.id, None).await;

    let today = Utc::now().date_naive();
    db.save_delegation(&owner.id, &stand_in.id, today, today, None)
        .await
        .expect("arrange");

    assert_eq!(
        db.delegates_of(&owner.id).await.unwrap(),
        vec![stand_in.id.clone()]
    );
    assert_eq!(
        db.delegating_to(&stand_in.id).await.unwrap(),
        vec![owner.id.clone()]
    );
    // 委任は片道。代理人の番を本人が取れるようにはならない。
    assert!(db.delegates_of(&stand_in.id).await.unwrap().is_empty());

    // 過ぎた期間のものは効かないが、画面には残る。
    let past = day("2020-01-01");
    db.save_delegation(&owner.id, &stand_in.id, past, past, None)
        .await
        .expect("a past stretch may be recorded");
    assert_eq!(db.list_delegations(&owner.id).await.unwrap().len(), 2);
    assert_eq!(db.delegates_of(&owner.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn two_delegations_may_not_share_a_day() {
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let owner = user(&db, "owner@cobalt.test", &org.id, None).await;
    let first = user(&db, "first@cobalt.test", &org.id, None).await;
    let second = user(&db, "second@cobalt.test", &org.id, None).await;

    let held = db
        .save_delegation(
            &owner.id,
            &first.id,
            day("2026-08-01"),
            day("2026-08-10"),
            None,
        )
        .await
        .expect("arrange");

    // 1日でも重なれば拒む。両方が効いている日は、記録のどこを読んでも
    // どちらの権限で決まったのか分からない。
    let clash = db
        .save_delegation(
            &owner.id,
            &second.id,
            day("2026-08-10"),
            day("2026-08-20"),
            None,
        )
        .await;
    assert!(clash.is_err(), "重なる期間は設定できない");

    // 端が接するだけなら重ならない。
    db.save_delegation(
        &owner.id,
        &second.id,
        day("2026-08-11"),
        day("2026-08-20"),
        None,
    )
    .await
    .expect("adjacent stretches are fine");

    // 自分自身を直すときは、自分との重なりを数えない。
    db.save_delegation(
        &owner.id,
        &first.id,
        day("2026-08-01"),
        day("2026-08-05"),
        Some(held.id.clone()),
    )
    .await
    .expect("correcting one must not clash with itself");
}

#[tokio::test]
async fn a_delegate_must_share_an_organization() {
    let (_dir, db) = temp_db().await;
    let mine = organization(&db, "やまと商事").await;
    let theirs = organization(&db, "さくら物産").await;
    let owner = user(&db, "owner@cobalt.test", &mine.id, None).await;
    let outsider = user(&db, "outsider@cobalt.test", &theirs.id, None).await;

    let today = Utc::now().date_naive();
    let refusal = db
        .save_delegation(&owner.id, &outsider.id, today, today, None)
        .await;
    assert!(refusal.is_err(), "組織をまたぐ委任は設定できない");

    // 自分を自分の代理にもできない。委任にならない。
    let pointless = db
        .save_delegation(&owner.id, &owner.id, today, today, None)
        .await;
    assert!(pointless.is_err());
}

#[tokio::test]
async fn withdrawing_a_delegation_stops_it_without_erasing_it() {
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let owner = user(&db, "owner@cobalt.test", &org.id, None).await;
    let stand_in = user(&db, "standin@cobalt.test", &org.id, None).await;

    let today = Utc::now().date_naive();
    let held = db
        .save_delegation(&owner.id, &stand_in.id, today, today, None)
        .await
        .expect("arrange");

    db.disable_delegation(&owner.id, &held.id)
        .await
        .expect("withdraw");
    assert!(db.delegates_of(&owner.id).await.unwrap().is_empty());
    assert!(db.list_delegations(&owner.id).await.unwrap().is_empty());

    // 取り消したあとなら、同じ期間をもう一度組める。
    db.save_delegation(&owner.id, &stand_in.id, today, today, None)
        .await
        .expect("the withdrawn one must not block a new one");
}

#[tokio::test]
async fn one_person_cannot_touch_another_persons_delegation() {
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let owner = user(&db, "owner@cobalt.test", &org.id, None).await;
    let stand_in = user(&db, "standin@cobalt.test", &org.id, None).await;
    let stranger = user(&db, "stranger@cobalt.test", &org.id, None).await;

    let today = Utc::now().date_naive();
    let held = db
        .save_delegation(&owner.id, &stand_in.id, today, today, None)
        .await
        .expect("arrange");

    // 他人の委任を消そうとしても何も起きず、答えも変わらない。存在の有無を
    // 示さないため（08_authz §11）。
    db.disable_delegation(&stranger.id, &held.id)
        .await
        .expect("no error is reported either way");
    assert_eq!(db.delegates_of(&owner.id).await.unwrap().len(), 1);

    assert!(db.list_delegations(&stranger.id).await.unwrap().is_empty());
}

// --- 経路 ------------------------------------------------------------------

#[tokio::test]
async fn a_submission_routes_to_whoever_administers_the_applicants_department() {
    // 承認者は人が選ばず、所属部署に管理権限を持つ人から導く（09 §13.1）。
    // この段を通す試験が無かったため、保持者を読めない誤りに4か月気づけず、
    // 申請は一件も提出できなかった（実機 2026-12-28）。
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let sales = department(&db, &org.id, "営業部", None).await;
    let general = department(&db, &org.id, "総務部", None).await;
    let applicant = user(&db, "a@cobalt.test", &org.id, Some(&sales.id)).await;
    let lonely = user(&db, "c@cobalt.test", &org.id, Some(&general.id)).await;
    let manager = user(&db, "b@cobalt.test", &org.id, None).await;
    db.create_admin_grant(&AdminGrant {
        id: AdminGrantId::generate(),
        holder: PrincipalRef::User(manager.id.clone()),
        target_department: sales.id.clone(),
        include_descendants: true,
        meta: meta(),
    })
    .await
    .expect("grant");

    let mut draft = leave_draft();
    draft.name = "一般申請".to_string();
    draft.kind = FormKind::General;
    draft.fields = vec![FormField {
        key: "reason".to_string(),
        label: "理由".to_string(),
        field_type: FieldType::Text,
        required: true,
        choices: Vec::new(),
        order: 1,
    }];
    let form = db
        .save_request_form(&manager.id, org.id.clone(), None, &draft)
        .await
        .expect("form");
    let values = std::collections::BTreeMap::from([("reason".to_string(), "検証".to_string())]);

    // 権限者のいない部署からは出せない。黙って誰かへ回さない。
    let refused = db
        .submit_request(&lonely.id, &form.id, values.clone())
        .await
        .expect_err("no approver");
    assert!(
        refused.to_string().contains("承認者が決まりません"),
        "the refusal names the cause: {refused}"
    );

    let request = db
        .submit_request(&applicant.id, &form.id, values)
        .await
        .expect("submit");
    assert_eq!(request.status, RequestStatus::Pending);
    assert_eq!(request.steps.len(), 1, "1段の様式は1段の経路");
    assert_eq!(request.steps[0].candidates, vec![manager.id.clone()]);

    let decided = db
        .decide_request(
            &manager.id,
            &request.id,
            StepDecision::Approved,
            "確認しました",
        )
        .await
        .expect("approve");
    assert_eq!(decided.status, RequestStatus::Approved);
}

#[tokio::test]
async fn a_returned_request_is_corrected_by_the_applicant_and_resumes_the_same_step() {
    // E-19-07：差し戻されたら申請者が直して出し直し、その段からやり直す。
    let (_dir, db) = temp_db().await;
    let org = organization(&db, "やまと商事").await;
    let sales = department(&db, &org.id, "営業部", None).await;
    let applicant = user(&db, "a@cobalt.test", &org.id, Some(&sales.id)).await;
    let manager = user(&db, "b@cobalt.test", &org.id, None).await;
    db.create_admin_grant(&AdminGrant {
        id: AdminGrantId::generate(),
        holder: PrincipalRef::User(manager.id.clone()),
        target_department: sales.id.clone(),
        include_descendants: true,
        meta: meta(),
    })
    .await
    .expect("grant");
    let mut draft = leave_draft();
    draft.name = "一般申請".to_string();
    draft.kind = FormKind::General;
    draft.fields = vec![FormField {
        key: "reason".to_string(),
        label: "理由".to_string(),
        field_type: FieldType::Text,
        required: true,
        choices: Vec::new(),
        order: 1,
    }];
    let form = db
        .save_request_form(&manager.id, org.id.clone(), None, &draft)
        .await
        .expect("form");
    let values =
        |text: &str| std::collections::BTreeMap::from([("reason".to_string(), text.to_string())]);

    let request = db
        .submit_request(&applicant.id, &form.id, values("最初の記載"))
        .await
        .expect("submit");
    let returned = db
        .decide_request(
            &manager.id,
            &request.id,
            StepDecision::Returned,
            "記載を直してください",
        )
        .await
        .expect("return");
    assert_eq!(
        returned.status,
        RequestStatus::Pending,
        "差し戻しは状態にしない（§13.2）"
    );
    assert!(returned.sent_back());
    assert!(
        !returned.awaits(&manager.id),
        "直されるまで承認者の番ではない"
    );
    assert!(
        db.requests_awaiting(&manager.id)
            .await
            .expect("awaiting")
            .is_empty(),
        "承認待ちの一覧にも出ない"
    );

    // 承認者は出し直せない。直すのは申請者だけ。
    db.resubmit_request(&manager.id, &request.id, values("勝手に直す"))
        .await
        .expect_err("not the applicant");
    // 必須が空なら出し直せない。
    db.resubmit_request(&applicant.id, &request.id, values(""))
        .await
        .expect_err("required field");

    let resubmitted = db
        .resubmit_request(&applicant.id, &request.id, values("直した記載"))
        .await
        .expect("resubmit");
    assert_eq!(
        resubmitted.values.get("reason").map(String::as_str),
        Some("直した記載")
    );
    assert!(!resubmitted.sent_back());
    assert!(resubmitted.awaits(&manager.id), "同じ段からやり直す");
    assert_eq!(resubmitted.steps[0].decision, StepDecision::Pending);

    // 動き出した申請は、もう直せない。
    db.resubmit_request(&applicant.id, &request.id, values("二度目"))
        .await
        .expect_err("no longer editable");

    let approved = db
        .decide_request(&manager.id, &request.id, StepDecision::Approved, "")
        .await
        .expect("approve");
    assert_eq!(approved.status, RequestStatus::Approved);
}

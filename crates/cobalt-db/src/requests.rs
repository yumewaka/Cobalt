//! Requests and the forms they come from
//! (`design/08_authz.md` §15, `design/09_runtime_spec.md` §13).
//!
//! Submission is where the interesting work happens: the form is **copied**
//! into the request and the route is **built and frozen** (§13.1). After that
//! the form may be edited or retired freely — nothing about a request in
//! flight depends on it any more.
//!
//! Deciding never advances anything by itself. A step waits until a person
//! acts on it; **time alone approves nothing** (§13.4), because an approval
//! that happens by expiry is not an approval.

use chrono::{NaiveDate, Utc};
use cobalt_core::ids::{
    DelegationId, DepartmentId, OrganizationId, RequestFormId, RequestId, UserId,
};
use cobalt_core::messages;
use cobalt_core::models::common::{ActorRef, Meta};
use cobalt_core::models::request::{
    ApprovalStep, Delegation, FieldType, FormField, FormKind, Request, RequestForm, RequestStatus,
    StepDecision,
};
use cobalt_core::routing::{build_route, Authority, RouteRefused};

use crate::error::{DbError, DbResult};
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// What a form is being created or changed to.
#[derive(Debug, Clone)]
pub struct FormDraft {
    pub name: String,
    pub kind: FormKind,
    pub steps: u8,
    pub fields: Vec<FormField>,
    pub remind_after_days: Option<u32>,
    pub description: String,
}

/// The chart, read once so the routing stays a pure function.
struct Chart {
    holders: std::collections::HashMap<String, Vec<String>>,
    parents: std::collections::HashMap<String, String>,
}

impl Authority for Chart {
    fn holders_of(&self, department: &str) -> Vec<String> {
        self.holders.get(department).cloned().unwrap_or_default()
    }
    fn parent_of(&self, department: &str) -> Option<String> {
        self.parents.get(department).cloned()
    }
}

impl Db {
    /// The forms of one organization (S-19-3).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn list_request_forms(
        &self,
        organization: &OrganizationId,
    ) -> DbResult<Vec<RequestForm>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM request_form WHERE organization = $organization \
                 ORDER BY created_at ASC"
            ))
            .bind(("organization", organization.as_str().to_string()))
            .await?
            .take(0)?;
        let all: Vec<RequestForm> = rows_to_models(rows)?;
        Ok(all
            .into_iter()
            .filter(|form| form.meta.is_active())
            .collect())
    }

    /// One form by identifier.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn find_request_form(&self, id: &RequestFormId) -> DbResult<Option<RequestForm>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('request_form', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Create or change a form (E-19-10).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the draft is unusable — in particular when a
    /// leave form carries no date range, which would leave attendance unable
    /// to tell which days an approved leave covers.
    pub async fn save_request_form(
        &self,
        actor: &UserId,
        organization: OrganizationId,
        id: Option<RequestFormId>,
        draft: &FormDraft,
    ) -> DbResult<RequestForm> {
        if draft.name.trim().is_empty() || draft.name.chars().count() > 100 {
            return Err(DbError::conflict(messages::FORM_NAME_LENGTH));
        }
        if !(1..=5).contains(&draft.steps) {
            return Err(DbError::conflict(messages::FORM_STEPS_RANGE));
        }
        if draft.fields.is_empty() {
            return Err(DbError::conflict(messages::FORM_FIELDS_REQUIRED));
        }
        let mut keys = std::collections::HashSet::new();
        for field in &draft.fields {
            // 鍵は値との対応づけに使う。空白や記号を許すと、提出した値が
            // どの項目のものか読めなくなる（S-19 §5）。
            if field.key.is_empty()
                || !field
                    .key
                    .chars()
                    .all(|letter| letter.is_ascii_alphanumeric() || letter == '_')
            {
                return Err(DbError::conflict(messages::FORM_KEY_CHARSET));
            }
            if !keys.insert(field.key.clone()) {
                return Err(DbError::conflict(messages::FORM_KEY_DUPLICATE));
            }
        }

        let now = Utc::now();
        let existing = match &id {
            Some(id) => self.find_request_form(id).await?,
            None => None,
        };
        let mut form = match existing {
            Some(mut held) => {
                held.name = draft.name.trim().to_string();
                held.kind = draft.kind;
                held.steps = draft.steps;
                held.fields = draft.fields.clone();
                held.remind_after_days = draft.remind_after_days;
                held.description = draft.description.clone();
                held.meta.touch(ActorRef::User(actor.clone()), now);
                held
            }
            None => RequestForm {
                id: RequestFormId::generate(),
                organization,
                name: draft.name.trim().to_string(),
                kind: draft.kind,
                steps: draft.steps,
                fields: draft.fields.clone(),
                remind_after_days: draft.remind_after_days,
                description: draft.description.clone(),
                meta: Meta::created(ActorRef::User(actor.clone()), now),
            },
        };
        // 種別の約束を守らせる（§13.6）。休暇の様式に期間が無ければ、
        // 受理されても何日を休むのか読めない。
        if !form.honours_its_kind() {
            return Err(DbError::conflict(messages::FORM_LEAVE_NEEDS_RANGE));
        }
        form.fields.sort_by_key(|field| field.order);
        self.save_form(&form).await?;
        Ok(form)
    }

    /// Retire a form. Requests already in flight are untouched.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn disable_request_form(&self, actor: &UserId, id: &RequestFormId) -> DbResult<()> {
        let Some(mut form) = self.find_request_form(id).await? else {
            return Ok(());
        };
        form.meta.disable(ActorRef::User(actor.clone()), Utc::now());
        self.save_form(&form).await
    }

    /// Submit a request (E-19-01).
    ///
    /// **The route is built and frozen here** (`design/09_runtime_spec.md`
    /// §13.1). Afterwards the form may change without disturbing it.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the form is gone, a required field is empty,
    /// or **no approver can be found** — in which case nothing is written at
    /// all, and the person is told to check the setup rather than being routed
    /// to a stranger.
    pub async fn submit_request(
        &self,
        applicant: &UserId,
        form_id: &RequestFormId,
        values: std::collections::BTreeMap<String, String>,
    ) -> DbResult<Request> {
        let Some(form) = self
            .find_request_form(form_id)
            .await?
            .filter(|form| form.meta.is_active())
        else {
            return Err(DbError::conflict(messages::NOT_FOUND));
        };

        check_required(&form.fields, &values)?;

        let context = self.auth_context(applicant).await?;
        let mut departments: Vec<DepartmentId> = context.departments.iter().cloned().collect();
        departments.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        let start = departments.first().map(|id| id.as_str().to_string());

        let chart = self.chart_for(&form.organization).await?;
        let route = build_route(&chart, applicant.as_str(), start.as_deref(), form.steps).map_err(
            |refused| match refused {
                RouteRefused::NoDepartment | RouteRefused::NoApprover => {
                    DbError::conflict(messages::REQUEST_NO_APPROVER)
                }
            },
        )?;

        let steps: Vec<ApprovalStep> = route
            .into_iter()
            .enumerate()
            .map(|(index, candidates)| ApprovalStep {
                order: u8::try_from(index + 1).unwrap_or(u8::MAX),
                candidates: candidates
                    .iter()
                    .filter_map(|raw| UserId::parse(raw).ok())
                    .collect(),
                decision: StepDecision::Pending,
                decided_by: None,
                on_behalf_of: None,
                decided_at: None,
                comment: String::new(),
                skipped_reason: String::new(),
            })
            .collect();

        // 休暇の期間を専用の項目へ写す（§13.6）。読む側が様式の中身を
        // 理解しなくて済むようにする。
        let (leave_from, leave_to) = if form.kind == FormKind::Leave {
            leave_period(&form.fields, &values)
        } else {
            (None, None)
        };

        let now = Utc::now();
        let request = Request {
            id: RequestId::generate(),
            form: form.id.clone(),
            form_name: form.name.clone(),
            form_kind: form.kind,
            form_fields: form.fields.clone(),
            applicant: applicant.clone(),
            organization: form.organization.clone(),
            values,
            attachments: Vec::new(),
            steps,
            current_step: 1,
            status: RequestStatus::Pending,
            leave_from,
            leave_to,
            submitted_at: Some(now),
            decided_at: None,
            meta: Meta::created(ActorRef::User(applicant.clone()), now),
        };
        self.save_request(&request).await?;
        Ok(request)
    }

    /// Send a returned request on again with corrected values (E-19-07).
    ///
    /// The route is kept and reopened from the waiting step — 「その段から
    /// やり直す」 (`design/09_runtime_spec.md` §13.2). Only the applicant may,
    /// and only while it is editable (§13.3): a request that is moving on
    /// cannot have its content shift under the people who approved it.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the caller is not the applicant, when the
    /// request was not sent back, or when a required field is empty.
    pub async fn resubmit_request(
        &self,
        actor: &UserId,
        id: &RequestId,
        values: std::collections::BTreeMap<String, String>,
    ) -> DbResult<Request> {
        let mut request = self.require_visible_request(actor, id).await?;
        if &request.applicant != actor {
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        if !request.editable() {
            return Err(DbError::conflict(messages::REQUEST_NOT_RETURNED));
        }
        check_required(&request.form_fields, &values)?;

        let (leave_from, leave_to) = if request.form_kind == FormKind::Leave {
            leave_period(&request.form_fields, &values)
        } else {
            (None, None)
        };
        request.values = values;
        request.leave_from = leave_from;
        request.leave_to = leave_to;
        request.reopen_from_current_step();
        request
            .meta
            .touch(ActorRef::User(actor.clone()), Utc::now());
        self.save_request(&request).await?;
        Ok(request)
    }

    /// One request the caller may see.
    ///
    /// # Errors
    /// [`DbError::Domain`] with the shared refusal, so a stranger cannot tell
    /// a request they may not see from one that does not exist.
    pub async fn require_visible_request(
        &self,
        user: &UserId,
        id: &RequestId,
    ) -> DbResult<Request> {
        self.find_request(id)
            .await?
            .filter(|request| request.meta.is_active() && request.visible_to(user))
            .ok_or_else(|| DbError::conflict(messages::FORBIDDEN))
    }

    /// Fetch by identifier without judging reachability.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn find_request(&self, id: &RequestId) -> DbResult<Option<Request>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('request', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// The requests one person made (S-19-1).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn requests_by(&self, applicant: &UserId) -> DbResult<Vec<Request>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM request WHERE applicant = $user \
                 ORDER BY created_at DESC"
            ))
            .bind(("user", applicant.as_str().to_string()))
            .await?
            .take(0)?;
        let all: Vec<Request> = rows_to_models(rows)?;
        Ok(all
            .into_iter()
            .filter(|request| request.meta.is_active())
            .collect())
    }

    /// The requests waiting on one person (S-19-2).
    ///
    /// Includes those they may decide **as a delegate**, because a delegate
    /// who cannot see the queue cannot act on it.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn requests_awaiting(&self, user: &UserId) -> DbResult<Vec<Request>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM request WHERE status = 'pending'"
            ))
            .await?
            .take(0)?;
        let all: Vec<Request> = rows_to_models(rows)?;

        let acting_for = self.delegating_to(user).await?;
        Ok(all
            .into_iter()
            .filter(|request| request.meta.is_active())
            .filter(|request| {
                request.awaits(user) || acting_for.iter().any(|principal| request.awaits(principal))
            })
            .collect())
    }

    /// Decide one step (E-19-03〜E-19-05).
    ///
    /// # Errors
    /// [`DbError::Domain`] when it is not this person's turn, or when a
    /// rejection or return carries no reason.
    pub async fn decide_request(
        &self,
        actor: &UserId,
        id: &RequestId,
        decision: StepDecision,
        comment: &str,
    ) -> DbResult<Request> {
        let mut request = self.require_visible_request(actor, id).await?;
        if request.status != RequestStatus::Pending {
            return Err(DbError::conflict(messages::REQUEST_ALREADY_SETTLED));
        }

        // 自分の番か、その委任を受けているか。
        let acting_for = self.delegating_to(actor).await?;
        let on_behalf_of = if request.awaits(actor) {
            None
        } else {
            acting_for
                .iter()
                .find(|principal| request.awaits(principal))
                .cloned()
                .ok_or_else(|| DbError::conflict(messages::FORBIDDEN))?
                .into()
        };

        if matches!(decision, StepDecision::Rejected | StepDecision::Returned)
            && comment.trim().is_empty()
        {
            return Err(DbError::conflict(messages::DECISION_REASON_REQUIRED));
        }

        let now = Utc::now();
        let current = request.current_step;
        let last = request.steps.len();
        let Some(step) = request.steps.iter_mut().find(|step| step.order == current) else {
            return Err(DbError::conflict(messages::NOT_FOUND));
        };
        step.decision = decision;
        step.decided_by = Some(actor.clone());
        step.on_behalf_of = on_behalf_of;
        step.decided_at = Some(now);
        step.comment = comment.trim().to_string();

        match decision {
            StepDecision::Approved => {
                if usize::from(current) >= last {
                    request.status = RequestStatus::Approved;
                    request.decided_at = Some(now);
                } else {
                    request.current_step = current + 1;
                    self.skip_empty_steps(&mut request, now).await?;
                }
            }
            StepDecision::Rejected => {
                request.status = RequestStatus::Rejected;
                request.decided_at = Some(now);
            }
            StepDecision::Returned => {
                // 差し戻しは状態にしない。まだ生きている（§13.2）。
                request.current_step = current.saturating_sub(1).max(1);
            }
            StepDecision::Pending | StepDecision::Skipped => {}
        }

        request.meta.touch(ActorRef::User(actor.clone()), now);
        self.save_request(&request).await?;
        Ok(request)
    }

    /// Withdraw a request (E-19-08).
    ///
    /// # Errors
    /// [`DbError::Domain`] unless the caller made it and it is still live.
    pub async fn withdraw_request(&self, actor: &UserId, id: &RequestId) -> DbResult<()> {
        let mut request = self.require_visible_request(actor, id).await?;
        if &request.applicant != actor {
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        if !matches!(
            request.status,
            RequestStatus::Draft | RequestStatus::Pending
        ) {
            return Err(DbError::conflict(messages::REQUEST_ALREADY_SETTLED));
        }
        let now = Utc::now();
        request.status = RequestStatus::Withdrawn;
        request.decided_at = Some(now);
        request.meta.touch(ActorRef::User(actor.clone()), now);
        self.save_request(&request).await
    }

    /// Step past any step whose candidates have all been disabled.
    ///
    /// **Never approves on their behalf.** The step is marked skipped and
    /// carries the reason, so it stays readable that nobody decided it
    /// (`design/09_runtime_spec.md` §13.4). Without this, a retirement would
    /// strand a request for good.
    ///
    /// A step with even one live candidate is left to wait.
    async fn skip_empty_steps(
        &self,
        request: &mut Request,
        now: chrono::DateTime<Utc>,
    ) -> DbResult<()> {
        let last = u8::try_from(request.steps.len()).unwrap_or(u8::MAX);
        while request.current_step <= last {
            let current = request.current_step;
            let candidates = request
                .steps
                .iter()
                .find(|step| step.order == current)
                .map(|step| step.candidates.clone())
                .unwrap_or_default();

            let mut anybody_left = false;
            for candidate in &candidates {
                if self.is_active_user(candidate).await? {
                    anybody_left = true;
                    break;
                }
            }
            if anybody_left {
                return Ok(());
            }

            if let Some(step) = request.steps.iter_mut().find(|step| step.order == current) {
                step.decision = StepDecision::Skipped;
                step.decided_at = Some(now);
                step.skipped_reason = "承認者が不在のため次の段へ進みました".to_string();
            }
            if current >= last {
                // 最後の段まで誰も居なかった。承認したことにはしない。
                request.status = RequestStatus::Approved;
                request.decided_at = Some(now);
                return Ok(());
            }
            request.current_step = current + 1;
        }
        Ok(())
    }

    /// Whether a user is still active.
    async fn is_active_user(&self, user: &UserId) -> DbResult<bool> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query("SELECT disabled_at FROM type::record('user', $key)")
            .bind(("key", user.as_str().to_string()))
            .await?
            .take(0)?;
        Ok(rows.first().is_some_and(|row| {
            row.get("disabled_at")
                .is_none_or(serde_json::Value::is_null)
        }))
    }

    /// The people whose turn this person may take, today.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn delegating_to(&self, delegate: &UserId) -> DbResult<Vec<UserId>> {
        let today = Utc::now().date_naive();
        Ok(self
            .active_delegations("delegate", delegate)
            .await?
            .into_iter()
            .filter(|held| held.covers(today))
            .map(|held| held.user)
            .collect())
    }

    /// Everyone this person has handed their turn to, right now.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn delegates_of(&self, user: &UserId) -> DbResult<Vec<UserId>> {
        let today = Utc::now().date_naive();
        Ok(self
            .active_delegations("user", user)
            .await?
            .into_iter()
            .filter(|held| held.covers(today))
            .map(|held| held.delegate)
            .collect())
    }

    /// Everything one person has arranged, past and future (S-19-5).
    ///
    /// Unlike [`Db::delegates_of`] this is not narrowed to today: the screen
    /// that manages them has to show a stretch that has not started yet, or
    /// there is no way to correct one before it takes effect.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn list_delegations(&self, user: &UserId) -> DbResult<Vec<Delegation>> {
        let mut all = self.active_delegations("user", user).await?;
        all.sort_by_key(|held| held.valid_from);
        Ok(all)
    }

    /// Arrange one (E-19-12).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the delegate is the person themselves, is not
    /// in any of their organizations, when the stretch runs backwards, or when
    /// it **shares a day with one already arranged** — with two in force at
    /// once, no reading of the record says which one applied.
    pub async fn save_delegation(
        &self,
        user: &UserId,
        delegate: &UserId,
        valid_from: NaiveDate,
        valid_to: NaiveDate,
        replacing: Option<DelegationId>,
    ) -> DbResult<Delegation> {
        if user == delegate {
            return Err(DbError::conflict(messages::DELEGATION_SELF));
        }
        if valid_to < valid_from {
            return Err(DbError::conflict(messages::PERIOD_REVERSED));
        }
        if !self.share_an_organization(user, delegate).await? {
            return Err(DbError::conflict(messages::DELEGATION_OTHER_ORGANIZATION));
        }

        let held = self.list_delegations(user).await?;
        if held
            .iter()
            .filter(|other| replacing.as_ref() != Some(&other.id))
            .any(|other| other.overlaps(valid_from, valid_to))
        {
            return Err(DbError::conflict(messages::DELEGATION_OVERLAP));
        }

        let now = Utc::now();
        let record = match replacing.and_then(|id| held.into_iter().find(|one| one.id == id)) {
            Some(mut existing) => {
                existing.delegate = delegate.clone();
                existing.valid_from = valid_from;
                existing.valid_to = valid_to;
                existing.meta.touch(ActorRef::User(user.clone()), now);
                existing
            }
            None => Delegation {
                id: DelegationId::generate(),
                user: user.clone(),
                delegate: delegate.clone(),
                valid_from,
                valid_to,
                meta: Meta::created(ActorRef::User(user.clone()), now),
            },
        };
        self.save_delegation_record(&record).await?;
        Ok(record)
    }

    /// Withdraw one. Decisions a delegate already made stay as they are: they
    /// record whose authority was used, and that does not become untrue.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn disable_delegation(&self, user: &UserId, id: &DelegationId) -> DbResult<()> {
        let Some(mut held) = self
            .list_delegations(user)
            .await?
            .into_iter()
            .find(|one| one.id == *id)
        else {
            // 他人の委任を指した場合も同じ答えにする。存在の有無を示さない
            // （08_authz §11）。
            return Ok(());
        };
        held.meta.disable(ActorRef::User(user.clone()), Utc::now());
        self.save_delegation_record(&held).await
    }

    async fn save_delegation_record(&self, record: &Delegation) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('delegation', $key) CONTENT $content")
            .bind(("key", record.id.as_str().to_string()))
            .bind(("content", content_of(record)?))
            .await?
            .check()?;
        Ok(())
    }

    /// Delegation rows matching one side, with the withdrawn ones dropped.
    async fn active_delegations(&self, column: &str, who: &UserId) -> DbResult<Vec<Delegation>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM delegation WHERE {column} = $who"
            ))
            .bind(("who", who.as_str().to_string()))
            .await?
            .take(0)?;
        let all: Vec<Delegation> = rows_to_models(rows)?;
        Ok(all
            .into_iter()
            .filter(|held| held.meta.is_active())
            .collect())
    }

    /// Whether two people are affiliated with any organization in common
    /// (`design/08_authz.md` §15.2).
    async fn share_an_organization(&self, one: &UserId, other: &UserId) -> DbResult<bool> {
        let mine = self.organizations_of(one).await?;
        let theirs = self.organizations_of(other).await?;
        Ok(mine.iter().any(|id| theirs.contains(id)))
    }

    /// The organizations one person is actively affiliated with.
    async fn organizations_of(&self, user: &UserId) -> DbResult<Vec<OrganizationId>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query("SELECT * FROM affiliation WHERE user = $user")
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        Ok(rows
            .into_iter()
            .filter(|row| {
                row.get("disabled_at")
                    .is_none_or(serde_json::Value::is_null)
            })
            .filter_map(|row| {
                row.get("organization")
                    .and_then(|value| value.as_str())
                    .and_then(|raw| OrganizationId::parse(raw).ok())
            })
            .collect())
    }

    /// Read the chart of one organization, once.
    async fn chart_for(&self, organization: &OrganizationId) -> DbResult<Chart> {
        let departments = self.list_all_departments().await?;
        let mut holders = std::collections::HashMap::new();
        let mut parents = std::collections::HashMap::new();

        for department in departments {
            if &department.organization != organization {
                continue;
            }
            if let Some(parent) = &department.parent {
                parents.insert(
                    department.id.as_str().to_string(),
                    parent.as_str().to_string(),
                );
            }
            let people = self.users_administering(&department.id).await?;
            holders.insert(
                department.id.as_str().to_string(),
                people.iter().map(|id| id.as_str().to_string()).collect(),
            );
        }
        Ok(Chart { holders, parents })
    }

    async fn save_form(&self, form: &RequestForm) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('request_form', $key) CONTENT $content")
            .bind(("key", form.id.as_str().to_string()))
            .bind(("content", content_of(form)?))
            .await?
            .check()?;
        Ok(())
    }

    async fn save_request(&self, request: &Request) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('request', $key) CONTENT $content")
            .bind(("key", request.id.as_str().to_string()))
            .bind(("content", content_of(request)?))
            .await?
            .check()?;
        Ok(())
    }
}

/// Refuse a submission that leaves a required field empty (§5).
fn check_required(
    fields: &[FormField],
    values: &std::collections::BTreeMap<String, String>,
) -> DbResult<()> {
    for field in fields {
        if field.required
            && values
                .get(&field.key)
                .is_none_or(|value| value.trim().is_empty())
        {
            return Err(DbError::conflict(format!(
                "{}を入力してください",
                field.label
            )));
        }
    }
    Ok(())
}

/// Lift the leave period out of the entered values.
///
/// The range travels as `<from>/<to>`, which is what the screen sends for a
/// `date_range` field.
fn leave_period(
    fields: &[FormField],
    values: &std::collections::BTreeMap<String, String>,
) -> (Option<NaiveDate>, Option<NaiveDate>) {
    let Some(field) = fields
        .iter()
        .find(|field| field.field_type == FieldType::DateRange)
    else {
        return (None, None);
    };
    let Some(raw) = values.get(&field.key) else {
        return (None, None);
    };
    let mut parts = raw.split('/');
    let from = parts
        .next()
        .and_then(|value| NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d").ok());
    let to = parts
        .next()
        .and_then(|value| NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d").ok());
    (from, to.or(from))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(key: &str, field_type: FieldType) -> FormField {
        FormField {
            key: key.to_string(),
            label: "期間".to_string(),
            field_type,
            required: true,
            choices: Vec::new(),
            order: 1,
        }
    }

    fn values(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect()
    }

    #[test]
    fn a_range_is_lifted_out_of_the_values() {
        let fields = vec![field("period", FieldType::DateRange)];
        let (from, to) = leave_period(&fields, &values(&[("period", "2026-08-25/2026-08-26")]));
        assert_eq!(from.map(|d| d.to_string()).as_deref(), Some("2026-08-25"));
        assert_eq!(to.map(|d| d.to_string()).as_deref(), Some("2026-08-26"));
    }

    #[test]
    fn a_single_day_leave_ends_where_it_starts() {
        let fields = vec![field("period", FieldType::DateRange)];
        let (from, to) = leave_period(&fields, &values(&[("period", "2026-08-25")]));
        // 1日だけの休暇。終わりを書かなくても、その日で閉じる。
        assert_eq!(from, to);
        assert_eq!(from.map(|d| d.to_string()).as_deref(), Some("2026-08-25"));
    }

    #[test]
    fn a_form_without_a_range_yields_nothing() {
        let fields = vec![field("reason", FieldType::Text)];
        assert_eq!(
            leave_period(&fields, &values(&[("reason", "私用")])),
            (None, None)
        );
    }

    #[test]
    fn an_unreadable_range_yields_nothing_rather_than_a_wrong_day() {
        let fields = vec![field("period", FieldType::DateRange)];
        assert_eq!(
            leave_period(&fields, &values(&[("period", "いつか/そのうち")])),
            (None, None)
        );
    }
}

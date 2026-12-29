//! Request forms and the requests made from them
//! (`design/07_data_model.md` §13).
//!
//! The distinction that matters is between the **form**, which an
//! administrator may edit, and the **request**, which never changes once
//! submitted. A request carries its own copy of the form and of the route it
//! must travel; editing the form afterwards leaves it untouched.
//!
//! Without that copy, correcting a form would silently rewrite what past
//! requests meant — 「あの申請は誰の承認で通ったのか」 would stop being
//! answerable, which is the worst way this kind of machinery fails.

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{DelegationId, OrganizationId, RequestFormId, RequestId, StorageNodeId, UserId};
use crate::models::common::Meta;

/// What a form is for. **The kind is the only thing that carries meaning**
/// across the otherwise generic container (`design/07_data_model.md` §13.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormKind {
    /// Attendance reads these, and nothing else about requests
    /// (`design/07_data_model.md` §12.6).
    Leave,
    Expense,
    General,
}

impl FormKind {
    /// The word that travels to the screen and back.
    #[must_use]
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::Leave => "leave",
            Self::Expense => "expense",
            Self::General => "general",
        }
    }

    /// Read a word from the screen.
    #[must_use]
    pub fn from_wire(raw: &str) -> Self {
        match raw {
            "leave" => Self::Leave,
            "expense" => Self::Expense,
            _ => Self::General,
        }
    }
}

/// The shapes an input may take. **Six and no more** — narrowing the set is
/// what keeps forms buildable by whoever runs the organization
/// (`design/07_data_model.md` §13.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Text,
    Number,
    Date,
    /// The one a leave form must carry.
    DateRange,
    Choice,
    Attachment,
}

impl FieldType {
    /// The word that travels to the screen and back.
    #[must_use]
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "number",
            Self::Date => "date",
            Self::DateRange => "date_range",
            Self::Choice => "choice",
            Self::Attachment => "attachment",
        }
    }

    /// Read a word from the screen.
    #[must_use]
    pub fn from_wire(raw: &str) -> Self {
        match raw {
            "number" => Self::Number,
            "date" => Self::Date,
            "date_range" => Self::DateRange,
            "choice" => Self::Choice,
            "attachment" => Self::Attachment,
            _ => Self::Text,
        }
    }
}

/// One input on a form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormField {
    /// Unique within the form. Ties an input to its value.
    pub key: String,
    pub label: String,
    pub field_type: FieldType,
    pub required: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    pub order: u32,
}

/// One file named in the value of an `attachment` field.
///
/// The value travels as JSON `[{"id":…,"name":…}]`: the screen uploads first
/// and submits identifiers, the same way a chat message refers to files
/// that already arrived.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentEntry {
    pub id: String,
    pub name: String,
}

/// The files an `attachment` value names. Anything unreadable names none.
#[must_use]
pub fn attachment_entries(value: &str) -> Vec<AttachmentEntry> {
    serde_json::from_str(value).unwrap_or_default()
}

/// The value for an `attachment` field that names these files.
#[must_use]
pub fn attachment_value(entries: &[AttachmentEntry]) -> String {
    serde_json::to_string(entries).unwrap_or_else(|_| "[]".to_string())
}

/// Every storage node the form's `attachment` fields name, in field order.
///
/// This is what ties uploaded files to the request at submission
/// (`design/07_data_model.md` §13: `attachments` = field_type=attachment の実体).
#[must_use]
pub fn attachments_in(
    fields: &[FormField],
    values: &std::collections::BTreeMap<String, String>,
) -> Vec<StorageNodeId> {
    fields
        .iter()
        .filter(|field| field.field_type == FieldType::Attachment)
        .flat_map(|field| {
            values
                .get(&field.key)
                .map(|value| attachment_entries(value))
                .unwrap_or_default()
        })
        .filter_map(|entry| StorageNodeId::parse(&entry.id).ok())
        .collect()
}

/// A form an administrator maintains.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestForm {
    pub id: RequestFormId,
    pub organization: OrganizationId,
    pub name: String,
    pub kind: FormKind,
    /// 1–5. **No branching** — a form whose route depends on an amount is a
    /// separate form (`design/07_data_model.md` §13.1).
    pub steps: u8,
    pub fields: Vec<FormField>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remind_after_days: Option<u32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(flatten)]
    pub meta: Meta,
}

impl RequestForm {
    /// Whether a leave form carries the range attendance needs.
    ///
    /// The promise of the kind (`§13.6`): without it, an approved leave says
    /// nothing about which days it covers.
    #[must_use]
    pub fn honours_its_kind(&self) -> bool {
        if self.kind != FormKind::Leave {
            return true;
        }
        self.fields
            .iter()
            .any(|field| field.field_type == FieldType::DateRange)
    }
}

/// What one step of the route decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepDecision {
    Pending,
    Approved,
    Rejected,
    /// Sent back for correction. The request stays alive.
    Returned,
    /// Nobody was left to decide (`design/09_runtime_spec.md` §13.4).
    Skipped,
}

/// One step of the route, frozen at submission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalStep {
    pub order: u8,
    /// **Frozen.** Any one of them may decide.
    pub candidates: Vec<UserId>,
    pub decision: StepDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<UserId>,
    /// Whose turn it actually was, when a delegate decided. **Both are kept**
    /// so that 「誰の権限で誰が決めたか」 stays readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_behalf_of: Option<UserId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub skipped_reason: String,
}

/// Where a request stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    Draft,
    /// Under way. **A returned request is still `Pending`** — it is alive, and
    /// only the step it sits at has moved back (`design/09_runtime_spec.md` §13.2).
    Pending,
    Approved,
    Rejected,
    Withdrawn,
}

/// A submitted request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: RequestId,
    /// Where it came from, for the record only.
    pub form: RequestFormId,
    /// Frozen copies. The form may change; this does not.
    pub form_name: String,
    pub form_kind: FormKind,
    pub form_fields: Vec<FormField>,
    pub applicant: UserId,
    pub organization: OrganizationId,
    /// Field key to entered value.
    #[serde(default)]
    pub values: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<StorageNodeId>,
    pub steps: Vec<ApprovalStep>,
    /// Which step is waiting. 1-based.
    pub current_step: u8,
    pub status: RequestStatus,
    /// Lifted out of `values` at submission **so attendance need not read the
    /// form** (`design/07_data_model.md` §13.6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leave_from: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leave_to: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submitted_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<DateTime<Utc>>,
    #[serde(flatten)]
    pub meta: Meta,
}

impl Request {
    /// The step waiting on somebody, if any.
    #[must_use]
    pub fn awaiting(&self) -> Option<&ApprovalStep> {
        if self.status != RequestStatus::Pending {
            return None;
        }
        self.steps
            .iter()
            .find(|step| step.order == self.current_step)
    }

    /// Whether this person is one of the candidates of the waiting step.
    ///
    /// Not while it has been sent back: then it is the applicant's turn, and
    /// the step reopens when they resubmit (E-19-07). Without this an approver
    /// could approve the uncorrected content, and the request would sit in
    /// their list as if it were waiting on them.
    #[must_use]
    pub fn awaits(&self, user: &UserId) -> bool {
        !self.sent_back()
            && self
                .awaiting()
                .is_some_and(|step| step.candidates.contains(user))
    }

    /// Whether some step sent it back and the applicant has not resubmitted.
    ///
    /// Not a state of its own (`design/09_runtime_spec.md` §13.2), so it is
    /// read off the steps.
    #[must_use]
    pub fn sent_back(&self) -> bool {
        self.status == RequestStatus::Pending
            && self
                .steps
                .iter()
                .any(|step| step.decision == StepDecision::Returned)
    }

    /// Whether this person can see the request at all
    /// (`design/08_authz.md` §15.1).
    ///
    /// Candidates of *later* steps may read it too — a decision made with the
    /// content withheld until the last moment is a worse decision.
    #[must_use]
    pub fn visible_to(&self, user: &UserId) -> bool {
        &self.applicant == user || self.steps.iter().any(|step| step.candidates.contains(user))
    }

    /// Whether the applicant may still edit it.
    ///
    /// Only while it is a draft, or just after it came back — otherwise what
    /// was approved would shift under the people who approved it.
    #[must_use]
    pub fn editable(&self) -> bool {
        match self.status {
            RequestStatus::Draft => true,
            RequestStatus::Pending => self.sent_back(),
            _ => false,
        }
    }

    /// Reopen the route from the waiting step, after the applicant corrected
    /// a returned request (E-19-07).
    ///
    /// 「その段からやり直す」 (`design/09_runtime_spec.md` §13.2): the step that
    /// sent it back and any step after it forget their decision; the steps
    /// before it stand.
    pub fn reopen_from_current_step(&mut self) {
        let current = self.current_step;
        for step in self.steps.iter_mut().filter(|step| step.order >= current) {
            step.decision = StepDecision::Pending;
            step.decided_by = None;
            step.on_behalf_of = None;
            step.decided_at = None;
            step.comment.clear();
            step.skipped_reason.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::common::ActorRef;

    fn field(field_type: FieldType) -> FormField {
        FormField {
            key: "period".to_string(),
            label: "期間".to_string(),
            field_type,
            required: true,
            choices: Vec::new(),
            order: 1,
        }
    }

    fn form(kind: FormKind, fields: Vec<FormField>) -> RequestForm {
        RequestForm {
            id: RequestFormId::generate(),
            organization: OrganizationId::generate(),
            name: "有給休暇申請".to_string(),
            kind,
            steps: 1,
            fields,
            remind_after_days: Some(3),
            description: String::new(),
            meta: Meta::created(ActorRef::System, Utc::now()),
        }
    }

    fn step(order: u8, candidates: Vec<UserId>, decision: StepDecision) -> ApprovalStep {
        ApprovalStep {
            order,
            candidates,
            decision,
            decided_by: None,
            on_behalf_of: None,
            decided_at: None,
            comment: String::new(),
            skipped_reason: String::new(),
        }
    }

    fn request(status: RequestStatus, current: u8, steps: Vec<ApprovalStep>) -> Request {
        Request {
            id: RequestId::generate(),
            form: RequestFormId::generate(),
            form_name: "有給休暇申請".to_string(),
            form_kind: FormKind::Leave,
            form_fields: Vec::new(),
            applicant: UserId::generate(),
            organization: OrganizationId::generate(),
            values: std::collections::BTreeMap::new(),
            attachments: Vec::new(),
            steps,
            current_step: current,
            status,
            leave_from: None,
            leave_to: None,
            submitted_at: None,
            decided_at: None,
            meta: Meta::created(ActorRef::System, Utc::now()),
        }
    }

    #[test]
    fn a_returned_request_waits_on_the_applicant_until_resubmitted() {
        let approver = UserId::generate();
        let mut sent_back = request(
            RequestStatus::Pending,
            1,
            vec![step(1, vec![approver.clone()], StepDecision::Returned)],
        );
        assert!(sent_back.sent_back());
        assert!(sent_back.editable(), "差し戻された直後は直せる（§13.3）");
        assert!(
            !sent_back.awaits(&approver),
            "差し戻した側の番ではない。出し直すまで待つ"
        );

        sent_back.reopen_from_current_step();
        assert!(!sent_back.sent_back());
        assert!(!sent_back.editable(), "出し直したら、また動かせない");
        assert!(sent_back.awaits(&approver), "同じ段からやり直す");
    }

    #[test]
    fn reopening_keeps_the_steps_already_passed() {
        let first = UserId::generate();
        let second = UserId::generate();
        let mut returned_at_second = request(
            RequestStatus::Pending,
            // 2段目で差し戻され、current_step は1つ前へ戻っている（§13.2）。
            1,
            vec![
                step(1, vec![first.clone()], StepDecision::Approved),
                step(2, vec![second.clone()], StepDecision::Returned),
            ],
        );
        returned_at_second.reopen_from_current_step();
        assert_eq!(returned_at_second.steps[0].decision, StepDecision::Pending);
        assert_eq!(returned_at_second.steps[1].decision, StepDecision::Pending);
        assert!(returned_at_second.awaits(&first), "戻った段からやり直す");
        assert!(!returned_at_second.awaits(&second));
    }

    #[test]
    fn a_leave_form_must_carry_a_range() {
        assert!(form(FormKind::Leave, vec![field(FieldType::DateRange)]).honours_its_kind());
        // 期間が無ければ、受理されても何日を休むのか読めない。
        assert!(!form(FormKind::Leave, vec![field(FieldType::Text)]).honours_its_kind());
    }

    #[test]
    fn other_kinds_promise_nothing() {
        assert!(form(FormKind::General, vec![field(FieldType::Text)]).honours_its_kind());
        assert!(form(FormKind::Expense, Vec::new()).honours_its_kind());
    }

    #[test]
    fn only_the_waiting_step_may_decide() {
        let first = UserId::generate();
        let second = UserId::generate();
        let running = request(
            RequestStatus::Pending,
            1,
            vec![
                step(1, vec![first.clone()], StepDecision::Pending),
                step(2, vec![second.clone()], StepDecision::Pending),
            ],
        );
        assert!(running.awaits(&first));
        // 2段目の人はまだ番ではない。
        assert!(!running.awaits(&second));
        // だが内容は読める。判断の材料を後出しにしない。
        assert!(running.visible_to(&second));
    }

    #[test]
    fn a_stranger_sees_nothing() {
        let running = request(
            RequestStatus::Pending,
            1,
            vec![step(1, vec![UserId::generate()], StepDecision::Pending)],
        );
        assert!(!running.visible_to(&UserId::generate()));
    }

    #[test]
    fn a_settled_request_awaits_nobody() {
        let holder = UserId::generate();
        let done = request(
            RequestStatus::Approved,
            1,
            vec![step(1, vec![holder.clone()], StepDecision::Approved)],
        );
        assert!(done.awaiting().is_none());
        assert!(!done.awaits(&holder));
        // 決着しても、関わった人は読める。
        assert!(done.visible_to(&holder));
    }

    #[test]
    fn an_attachment_value_names_its_files_or_nothing() {
        let listed = attachment_entries(r#"[{"id":"NODE-A","name":"見積.pdf"}]"#);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "見積.pdf");
        assert!(attachment_entries("").is_empty());
        assert!(attachment_entries("見積.pdf").is_empty());
        assert_eq!(
            attachment_value(&listed),
            r#"[{"id":"NODE-A","name":"見積.pdf"}]"#
        );
    }

    #[test]
    fn only_attachment_fields_tie_files_to_the_request() {
        let fields = vec![
            FormField {
                key: "memo".to_string(),
                label: "備考".to_string(),
                field_type: FieldType::Text,
                required: false,
                choices: Vec::new(),
                order: 1,
            },
            FormField {
                key: "files".to_string(),
                label: "内訳".to_string(),
                field_type: FieldType::Attachment,
                required: false,
                choices: Vec::new(),
                order: 2,
            },
        ];
        let node = StorageNodeId::generate();
        let mut values = std::collections::BTreeMap::new();
        values.insert(
            "memo".to_string(),
            format!(r#"[{{"id":"{}","name":"x"}}]"#, node.as_str()),
        );
        values.insert(
            "files".to_string(),
            format!(
                r#"[{{"id":"{}","name":"内訳.xlsx"}},{{"id":"not-an-id","name":"y"}}]"#,
                node.as_str()
            ),
        );
        assert_eq!(attachments_in(&fields, &values), vec![node]);
    }

    #[test]
    fn a_draft_may_be_edited() {
        assert!(request(RequestStatus::Draft, 1, Vec::new()).editable());
    }

    #[test]
    fn a_request_under_way_may_not_be_edited() {
        let running = request(
            RequestStatus::Pending,
            2,
            vec![
                step(1, vec![UserId::generate()], StepDecision::Approved),
                step(2, vec![UserId::generate()], StepDecision::Pending),
            ],
        );
        // 承認が進んだ内容が変わると、何を承認したのかが揺らぐ。
        assert!(!running.editable());
    }

    #[test]
    fn a_returned_request_may_be_edited() {
        let sent_back = request(
            RequestStatus::Pending,
            1,
            vec![
                step(1, vec![UserId::generate()], StepDecision::Pending),
                step(2, vec![UserId::generate()], StepDecision::Returned),
            ],
        );
        // 直せなければ差し戻す意味がない。
        assert!(sent_back.editable());
    }

    #[test]
    fn a_settled_request_may_not_be_edited() {
        for status in [
            RequestStatus::Approved,
            RequestStatus::Rejected,
            RequestStatus::Withdrawn,
        ] {
            assert!(!request(status, 1, Vec::new()).editable());
        }
    }
}

/// One person handing their turn to another while they are away
/// (`design/07_data_model.md` §13.5).
///
/// Note what this is *not*: a transfer. The step still belongs to the person
/// whose turn it is, and a delegate who decides is recorded as having acted
/// **on their behalf** — 「誰の権限で誰が決めたか」 stays readable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delegation {
    pub id: DelegationId,
    /// The person handing their turn over.
    pub user: UserId,
    /// Who may take it. Must share an organization with `user` (§15.2).
    pub delegate: UserId,
    pub valid_from: NaiveDate,
    pub valid_to: NaiveDate,
    pub meta: Meta,
}

impl Delegation {
    /// Whether this delegation covers any day of `from`〜`to`.
    ///
    /// Two stretches share a day exactly when each begins on or before the
    /// other ends. Only one delegation may cover a given day (§13.5): with two,
    /// there is no reading of the record that says which one applied.
    #[must_use]
    pub fn overlaps(&self, from: NaiveDate, to: NaiveDate) -> bool {
        self.valid_from <= to && from <= self.valid_to
    }

    /// Whether it applies on `day`.
    #[must_use]
    pub fn covers(&self, day: NaiveDate) -> bool {
        self.overlaps(day, day)
    }
}

#[cfg(test)]
mod delegation_tests {
    use super::*;
    use crate::models::common::ActorRef;
    use chrono::Utc;

    fn delegation(from: &str, to: &str) -> Delegation {
        Delegation {
            id: DelegationId::generate(),
            user: UserId::generate(),
            delegate: UserId::generate(),
            valid_from: from.parse().expect("date"),
            valid_to: to.parse().expect("date"),
            meta: Meta::created(ActorRef::System, Utc::now()),
        }
    }

    fn day(raw: &str) -> NaiveDate {
        raw.parse().expect("date")
    }

    #[test]
    fn stretches_that_share_a_single_day_overlap() {
        let held = delegation("2026-08-01", "2026-08-10");
        // 境界そのもの。1日でも重なれば、その日はどちらが効くのか読めない。
        assert!(held.overlaps(day("2026-08-10"), day("2026-08-20")));
        assert!(held.overlaps(day("2026-07-20"), day("2026-08-01")));
    }

    #[test]
    fn stretches_that_merely_touch_end_to_end_do_not_overlap() {
        let held = delegation("2026-08-01", "2026-08-10");
        assert!(!held.overlaps(day("2026-08-11"), day("2026-08-20")));
        assert!(!held.overlaps(day("2026-07-20"), day("2026-07-31")));
    }

    #[test]
    fn one_stretch_wholly_inside_another_overlaps() {
        let held = delegation("2026-08-01", "2026-08-31");
        assert!(held.overlaps(day("2026-08-10"), day("2026-08-12")));
        assert!(
            delegation("2026-08-10", "2026-08-12").overlaps(day("2026-08-01"), day("2026-08-31"))
        );
    }

    #[test]
    fn a_single_day_delegation_covers_only_that_day() {
        let held = delegation("2026-08-15", "2026-08-15");
        assert!(held.covers(day("2026-08-15")));
        assert!(!held.covers(day("2026-08-14")));
        assert!(!held.covers(day("2026-08-16")));
    }
}

//! Issue tickets (`design/07_data_model.md` §12.3).
//!
//! An issue belongs to a project, and reaching the project is the whole of
//! reaching the issue — there is no permission of its own
//! (`design/08_authz.md` §13). What the ticket carries is the work: who holds
//! it, when it is due, how far along it is.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::ids::{IssueId, ProjectId, StorageNodeId, UserId};
use crate::models::common::Meta;

/// How far along a ticket is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueStatus {
    Open,
    InProgress,
    Resolved,
    Closed,
}

impl IssueStatus {
    /// Whether the ticket is finished.
    ///
    /// A finished ticket is left out of the deadline notices
    /// (`design/08_notification.md` §8): telling somebody their closed work is
    /// due today is noise, and noise is how notices stop being read.
    #[must_use]
    pub const fn is_finished(self) -> bool {
        matches!(self, Self::Closed)
    }

    /// The word that travels to the screen and back.
    #[must_use]
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::InProgress => "in_progress",
            Self::Resolved => "resolved",
            Self::Closed => "closed",
        }
    }

    /// Read a word from the screen. Anything unknown stays `Open` rather than
    /// failing — a ticket with no state would be worse than one that is new.
    #[must_use]
    pub fn from_wire(raw: &str) -> Self {
        match raw {
            "in_progress" => Self::InProgress,
            "resolved" => Self::Resolved,
            "closed" => Self::Closed,
            _ => Self::Open,
        }
    }
}

/// An issue ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub id: IssueId,
    /// Fixed at creation. Moving a ticket between projects would move who can
    /// see it, silently.
    pub project: ProjectId,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_on: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_on: Option<NaiveDate>,
    /// The one person who holds it.
    pub primary_assignee: UserId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assignees: Vec<UserId>,
    /// 0–100.
    pub progress: u8,
    pub status: IssueStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<StorageNodeId>,
    #[serde(flatten)]
    pub meta: Meta,
}

impl Issue {
    /// Everyone who should hear about this ticket, without repeats.
    ///
    /// The primary holder is often also listed among the others; a person
    /// should not be told twice about one change
    /// (`design/08_notification.md` §1).
    #[must_use]
    pub fn interested(&self) -> Vec<UserId> {
        let mut out = vec![self.primary_assignee.clone()];
        for user in &self.assignees {
            if !out.contains(user) {
                out.push(user.clone());
            }
        }
        out
    }

    /// Whether the deadline has passed and the work has not finished.
    #[must_use]
    pub fn is_overdue(&self, today: NaiveDate) -> bool {
        !self.status.is_finished() && self.due_on.is_some_and(|due| due < today)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::common::ActorRef;

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).expect("実在する日付")
    }

    fn issue(primary: UserId, others: Vec<UserId>) -> Issue {
        Issue {
            id: IssueId::generate(),
            project: ProjectId::generate(),
            title: "認証まわりの設計見直し".to_string(),
            body: String::new(),
            starts_on: None,
            due_on: Some(day(2026, 8, 18)),
            finished_on: None,
            primary_assignee: primary,
            assignees: others,
            progress: 40,
            status: IssueStatus::InProgress,
            attachments: Vec::new(),
            meta: Meta::created(ActorRef::System, chrono::Utc::now()),
        }
    }

    #[test]
    fn the_holder_is_not_told_twice() {
        let holder = UserId::generate();
        let other = UserId::generate();
        // 主担当が担当者にも並んでいる、よくある形。
        let both = issue(holder.clone(), vec![holder.clone(), other.clone()]);
        assert_eq!(both.interested(), vec![holder, other]);
    }

    #[test]
    fn everyone_holding_it_is_told() {
        let holder = UserId::generate();
        let one = UserId::generate();
        let two = UserId::generate();
        let shared = issue(holder.clone(), vec![one.clone(), two.clone()]);
        assert_eq!(shared.interested(), vec![holder, one, two]);
    }

    #[test]
    fn a_finished_ticket_is_never_overdue() {
        let mut done = issue(UserId::generate(), Vec::new());
        done.status = IssueStatus::Closed;
        // 期限は過ぎているが、終わっている。
        assert!(!done.is_overdue(day(2026, 8, 20)));
    }

    #[test]
    fn an_unfinished_ticket_past_its_date_is_overdue() {
        let running = issue(UserId::generate(), Vec::new());
        assert!(running.is_overdue(day(2026, 8, 20)));
        // 期限当日は、まだ超過ではない。
        assert!(!running.is_overdue(day(2026, 8, 18)));
    }

    #[test]
    fn a_ticket_without_a_deadline_is_never_overdue() {
        let mut open_ended = issue(UserId::generate(), Vec::new());
        open_ended.due_on = None;
        assert!(!open_ended.is_overdue(day(2030, 1, 1)));
    }

    #[test]
    fn a_state_survives_the_round_trip() {
        for state in [
            IssueStatus::Open,
            IssueStatus::InProgress,
            IssueStatus::Resolved,
            IssueStatus::Closed,
        ] {
            assert_eq!(IssueStatus::from_wire(state.as_wire()), state);
        }
        // 知らない語は新規として扱う。状態を持たない票を作らない。
        assert_eq!(IssueStatus::from_wire("知らない語"), IssueStatus::Open);
    }
}

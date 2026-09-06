//! Attendance for one person on one day (`design/07_data_model.md` §12.4–§12.5).
//!
//! The rule that shapes this file is that **the hours worked and the hours
//! accounted for must agree** before a day can be settled
//! (`design/09_runtime_spec.md` §12.2). Everything else follows: the details
//! carry lengths rather than clock times, because their order does not matter
//! and only their sum is checked.

use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};

use crate::ids::{AttendanceId, OrganizationId, ProjectId, UserId};
use crate::models::common::Meta;

/// Whether the day has been settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttendanceStatus {
    /// Still being written. Kept as it is; nothing is thrown away.
    Draft,
    /// Settled. The hours and the details agreed.
    Fixed,
}

/// What one stretch of the day went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkKind {
    Project,
    Break,
}

/// One line of the day's account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkDetail {
    pub kind: WorkKind,
    /// Present when `kind` is `Project`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    /// **A length, not a span.** The order of the day is not asked for, so
    /// writing start and end times would only add work for the person filling
    /// it in.
    pub minutes: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// One person's day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attendance {
    pub id: AttendanceId,
    pub user: UserId,
    /// Whose 36協定 decides the overtime — the person's principal affiliation
    /// (`design/09_runtime_spec.md` §12.1).
    pub organization: OrganizationId,
    pub work_date: NaiveDate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<NaiveTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<NaiveTime>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<WorkDetail>,
    pub status: AttendanceStatus,
    /// A day covered by an approved leave. Nothing may be entered on it.
    pub on_leave: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(flatten)]
    pub meta: Meta,
}

/// Minutes between two times on one day.
///
/// An end before the start is read as the next day, which is how a night shift
/// is written (`design/09_runtime_spec.md` §12.2).
#[must_use]
pub fn worked_minutes(started_at: NaiveTime, ended_at: NaiveTime) -> u32 {
    let day = 24 * 60;
    let from = i64::from(
        started_at
            .signed_duration_since(NaiveTime::MIN)
            .num_minutes() as i32,
    );
    let to = i64::from(ended_at.signed_duration_since(NaiveTime::MIN).num_minutes() as i32);
    let span = if to >= from {
        to - from
    } else {
        to + day - from
    };
    u32::try_from(span).unwrap_or(0)
}

/// How the day's hours and its account compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Balance {
    /// The two agree. The day may be settled.
    Even,
    /// The account falls short by this many minutes.
    Short(u32),
    /// The account overshoots by this many minutes.
    Over(u32),
    /// No hours were given, so there is nothing to compare.
    NoHours,
}

impl Balance {
    /// Whether the day may be settled (`design/09_runtime_spec.md` §12.2).
    #[must_use]
    pub const fn may_fix(self) -> bool {
        matches!(self, Self::Even)
    }

    /// What to tell the person. **The difference is named**, because 「一致
    /// しません」 alone leaves them nothing to correct.
    #[must_use]
    pub fn message(self) -> Option<String> {
        match self {
            Self::Even => None,
            Self::Short(minutes) => Some(format!("作業明細が{minutes}分足りません")),
            Self::Over(minutes) => Some(format!("作業明細が{minutes}分多くなっています")),
            Self::NoHours => Some("勤務時間を入力してください".to_string()),
        }
    }
}

impl Attendance {
    /// The hours worked, from the clock times.
    #[must_use]
    pub fn worked(&self) -> Option<u32> {
        match (self.started_at, self.ended_at) {
            (Some(from), Some(to)) => Some(worked_minutes(from, to)),
            _ => None,
        }
    }

    /// The hours accounted for, breaks included.
    #[must_use]
    pub fn accounted(&self) -> u32 {
        self.details.iter().map(|detail| detail.minutes).sum()
    }

    /// How the two compare.
    #[must_use]
    pub fn balance(&self) -> Balance {
        let Some(worked) = self.worked() else {
            return Balance::NoHours;
        };
        let accounted = self.accounted();
        match accounted.cmp(&worked) {
            std::cmp::Ordering::Equal => Balance::Even,
            std::cmp::Ordering::Less => Balance::Short(worked - accounted),
            std::cmp::Ordering::Greater => Balance::Over(accounted - worked),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::common::ActorRef;

    fn at(hour: u32, minute: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(hour, minute, 0).expect("実在する時刻")
    }

    fn detail(minutes: u32, kind: WorkKind) -> WorkDetail {
        WorkDetail {
            kind,
            project: matches!(kind, WorkKind::Project).then(ProjectId::generate),
            minutes,
            note: String::new(),
        }
    }

    fn day(from: Option<NaiveTime>, to: Option<NaiveTime>, details: Vec<WorkDetail>) -> Attendance {
        Attendance {
            id: AttendanceId::generate(),
            user: UserId::generate(),
            organization: OrganizationId::generate(),
            work_date: NaiveDate::from_ymd_opt(2026, 8, 20).expect("実在する日付"),
            started_at: from,
            ended_at: to,
            details,
            status: AttendanceStatus::Draft,
            on_leave: false,
            fixed_at: None,
            meta: Meta::created(ActorRef::System, chrono::Utc::now()),
        }
    }

    #[test]
    fn an_ordinary_day_is_counted_end_to_end() {
        assert_eq!(worked_minutes(at(9, 0), at(18, 0)), 540);
        assert_eq!(worked_minutes(at(9, 0), at(18, 15)), 555);
    }

    #[test]
    fn an_end_before_the_start_is_the_next_day() {
        // 夜勤。22:00 から 翌 06:00 まで働けば8時間。
        assert_eq!(worked_minutes(at(22, 0), at(6, 0)), 480);
    }

    #[test]
    fn hours_and_account_agreeing_allows_the_day_to_be_settled() {
        let settled = day(
            Some(at(9, 0)),
            Some(at(18, 0)),
            vec![detail(480, WorkKind::Project), detail(60, WorkKind::Break)],
        );
        assert_eq!(settled.balance(), Balance::Even);
        assert!(settled.balance().may_fix());
        assert_eq!(settled.balance().message(), None);
    }

    #[test]
    fn a_short_account_names_the_difference() {
        let short = day(
            Some(at(9, 0)),
            Some(at(18, 0)),
            vec![detail(450, WorkKind::Project), detail(60, WorkKind::Break)],
        );
        assert_eq!(short.balance(), Balance::Short(30));
        assert!(!short.balance().may_fix());
        // 「一致しません」だけでは直しようがない。差を言う。
        assert_eq!(
            short.balance().message().as_deref(),
            Some("作業明細が30分足りません")
        );
    }

    #[test]
    fn an_overshooting_account_names_the_difference_too() {
        let over = day(
            Some(at(9, 0)),
            Some(at(18, 0)),
            vec![detail(540, WorkKind::Project), detail(30, WorkKind::Break)],
        );
        assert_eq!(over.balance(), Balance::Over(30));
        assert_eq!(
            over.balance().message().as_deref(),
            Some("作業明細が30分多くなっています")
        );
    }

    #[test]
    fn without_hours_there_is_nothing_to_compare() {
        let blank = day(None, None, vec![detail(480, WorkKind::Project)]);
        assert_eq!(blank.balance(), Balance::NoHours);
        assert!(!blank.balance().may_fix());
    }

    #[test]
    fn breaks_count_towards_the_account() {
        // 休憩を除くと合わない。休憩も勤務時間の内側にある。
        let with_break = day(
            Some(at(9, 0)),
            Some(at(18, 0)),
            vec![detail(480, WorkKind::Project)],
        );
        assert_eq!(with_break.balance(), Balance::Short(60));
    }
}

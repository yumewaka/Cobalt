//! Shaping attendance for the screen (`design/09_runtime_spec.md` §12).
//!
//! The month's overtime is worked out here, on the way out, rather than kept
//! beside the days. It depends on the organization's standard hours, and an
//! administrator may change those; a stored figure would quietly disagree.

use cobalt_core::authz::AuthContext;
use cobalt_core::ids::{OrganizationId, ProjectId, UserId};
use cobalt_core::models::attendance::{Attendance, AttendanceStatus, WorkDetail, WorkKind};
use cobalt_core::overtime::{monthly_minutes, Standard, THRESHOLD_HOURS};
use leptos::prelude::ServerFnError;

use crate::server_fns::views::{
    AttendanceDayView, AttendanceMonthView, ThresholdView, WorkDetailInput,
};

/// Whose attendance the caller is asking about, and whether they may.
///
/// Writing never comes through here — a person writes only their own day, so
/// the write path takes no subject at all (`design/08_authz.md` §14).
///
/// # Errors
/// [`ServerFnError`] with the shared refusal when the caller has no
/// administrative reach over that person's department.
pub async fn reachable_user(user_id: &str) -> Result<(AuthContext, UserId), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};

    let context = require_context().await?;
    if user_id.trim().is_empty() {
        let user = context.user.clone();
        return Ok((context, user));
    }

    let subject: UserId = parse_id(user_id, UserId::parse)?;
    if subject == context.user {
        return Ok((context, subject));
    }

    // 他人の勤怠は、その所属部署に管理権限を持つ者だけが読める（§14）。
    // 「管理者」組織の特権はここには及ばない——個人の労働時間は
    // システムの維持に要る情報ではない。
    let app = state();
    // 相手の所属部署は、相手の権限文脈を組み立てれば分かる。同じ解決を
    // 二度書かない（`08_authz.md` §3.1）。
    let theirs = app
        .db
        .auth_context(&subject)
        .await
        .map_err(to_server_error)?;
    let reachable = theirs
        .departments
        .iter()
        .any(|department| context.admin_departments.contains(department));
    if !reachable {
        return Err(ServerFnError::new(cobalt_core::messages::FORBIDDEN));
    }
    Ok((context, subject))
}

/// One month, with the overtime worked out.
///
/// # Errors
/// Propagates a database failure.
pub async fn month_view(
    context: &AuthContext,
    subject: &UserId,
    year: i32,
    month: u32,
) -> Result<AttendanceMonthView, ServerFnError> {
    use crate::server_fns::guard::state;
    use crate::server_fns::support::to_server_error;
    use cobalt_db::PrincipalAffiliation;

    let app = state();
    let affiliation = app
        .db
        .principal_affiliation(subject)
        .await
        .map_err(to_server_error)?;

    // 主たる所属が決まっていなければ、まずそれを選ばせる。黙って1つ選ぶと、
    // 残業の上限がなぜその値なのか誰も説明できない（§12.1）。
    let (organization, choices) = match affiliation {
        PrincipalAffiliation::Decided(id) => (Some(id), Vec::new()),
        PrincipalAffiliation::Undecided(all) => (None, all),
        PrincipalAffiliation::None => (None, Vec::new()),
    };

    let mut needs_choice = Vec::new();
    for id in &choices {
        let name = app
            .db
            .find_organization(id)
            .await
            .map_err(to_server_error)?
            .map(|record| record.name)
            .unwrap_or_default();
        needs_choice.push((id.as_str().to_string(), name));
    }

    let Some(organization) = organization else {
        return Ok(AttendanceMonthView {
            year,
            month,
            organization: String::new(),
            needs_choice,
            days: Vec::new(),
            worked_minutes: 0,
            overtime_minutes: 0,
            thresholds: Vec::new(),
            is_self: &context.user == subject,
        });
    };

    let standard = app
        .db
        .standard_for(&organization)
        .await
        .map_err(to_server_error)?;
    let organization_name = app
        .db
        .find_organization(&organization)
        .await
        .map_err(to_server_error)?
        .map(|record| record.name)
        .unwrap_or_default();

    let worked = app
        .db
        .worked_days(subject, year, month, standard)
        .await
        .map_err(to_server_error)?;
    let overtime = monthly_minutes(&worked, year, month, standard);
    let total: u32 = worked.iter().map(|day| day.minutes).sum();

    let from = chrono::NaiveDate::from_ymd_opt(year, month, 1)
        .ok_or_else(|| ServerFnError::new("月の指定が正しくありません"))?;
    // **月のすべての日を並べる。** 記録のある日だけを返していたので、まだ
    // 何も入れていない月では一覧が空になり、日を選ぶ手段そのものが無かった
    //（実機確認 2026-09-03）。仕様も記録の無い日を `—` として並べる
    //（`design/screen_attendance.md` S-18-1）。
    let until = last_day(year, month)?;
    let recorded = app
        .db
        .list_attendance(subject, from, until)
        .await
        .map_err(to_server_error)?;
    let mut days = Vec::new();
    let mut day = from;
    while day <= until {
        match recorded.iter().find(|record| record.work_date == day) {
            Some(record) => days.push(day_view(record, standard)),
            None => days.push(empty_day(day)),
        }
        let Some(next) = day.succ_opt() else { break };
        day = next;
    }

    Ok(AttendanceMonthView {
        year,
        month,
        organization: organization_name,
        needs_choice: Vec::new(),
        days,
        worked_minutes: total,
        overtime_minutes: overtime,
        thresholds: THRESHOLD_HOURS
            .iter()
            .map(|hours| ThresholdView {
                hours: *hours,
                passed: overtime > hours * 60,
            })
            .collect(),
        is_self: &context.user == subject,
    })
}

/// One day, with its balance already judged.
#[must_use]
/// A day with nothing recorded yet, so the month can list it all the same.
fn empty_day(day: chrono::NaiveDate) -> AttendanceDayView {
    AttendanceDayView {
        work_date: day.to_string(),
        started_at: String::new(),
        ended_at: String::new(),
        details: Vec::new(),
        worked_minutes: 0,
        accounted_minutes: 0,
        balance_message: String::new(),
        can_settle: false,
        fixed: false,
        on_leave: false,
        overtime_minutes: 0,
    }
}

pub fn day_view(record: &Attendance, standard: Standard) -> AttendanceDayView {
    let worked = record.worked().unwrap_or(0);
    AttendanceDayView {
        work_date: record.work_date.to_string(),
        started_at: record
            .started_at
            .map(|at| at.format("%H:%M").to_string())
            .unwrap_or_default(),
        ended_at: record
            .ended_at
            .map(|at| at.format("%H:%M").to_string())
            .unwrap_or_default(),
        details: record
            .details
            .iter()
            .map(|detail| WorkDetailInput {
                target: detail
                    .project
                    .as_ref()
                    .map(|id| id.as_str().to_string())
                    .unwrap_or_else(|| "break".to_string()),
                minutes: detail.minutes.to_string(),
                note: detail.note.clone(),
            })
            .collect(),
        worked_minutes: worked,
        accounted_minutes: record.accounted(),
        // 差はサーバで判じて文言まで作る。画面ごとに言い方が変わらないように。
        balance_message: record.balance().message().unwrap_or_default(),
        can_settle: record.balance().may_fix(),
        fixed: record.status == AttendanceStatus::Fixed,
        on_leave: record.on_leave,
        overtime_minutes: worked.saturating_sub(standard.daily_minutes),
    }
}

/// Read the detail lines the screen sends.
///
/// # Errors
/// [`ServerFnError`] when a line is unreadable.
pub fn parse_details(raw: &str) -> Result<Vec<WorkDetail>, ServerFnError> {
    let lines: Vec<WorkDetailInput> = if raw.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(raw)
            .map_err(|_| ServerFnError::new("作業明細を読み取れませんでした"))?
    };
    lines.iter().map(detail_from_input).collect()
}

/// One line, turned into what the database holds.
///
/// # Errors
/// [`ServerFnError`] when the target or the length is unusable.
pub fn detail_from_input(input: &WorkDetailInput) -> Result<WorkDetail, ServerFnError> {
    let minutes: u32 = input
        .minutes
        .trim()
        .parse()
        .map_err(|_| ServerFnError::new(cobalt_core::messages::WORK_DETAIL_EMPTY))?;

    if input.target == "break" {
        return Ok(WorkDetail {
            kind: WorkKind::Break,
            project: None,
            minutes,
            note: input.note.clone(),
        });
    }
    let project = ProjectId::parse(&input.target)
        .map_err(|_| ServerFnError::new(cobalt_core::messages::WORK_DETAIL_NO_TARGET))?;
    Ok(WorkDetail {
        kind: WorkKind::Project,
        project: Some(project),
        minutes,
        note: input.note.clone(),
    })
}

/// The last day of a month.
fn last_day(year: i32, month: u32) -> Result<chrono::NaiveDate, ServerFnError> {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    chrono::NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .and_then(|first| first.pred_opt())
        .ok_or_else(|| ServerFnError::new("月の指定が正しくありません"))
}

/// Which organization a day was reckoned against, for the notices.
#[must_use]
pub fn organization_of(record: &Attendance) -> OrganizationId {
    record.organization.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_break_needs_no_project() {
        let line = WorkDetailInput {
            target: "break".to_string(),
            minutes: "60".to_string(),
            note: String::new(),
        };
        let parsed = detail_from_input(&line).expect("読める");
        assert_eq!(parsed.kind, WorkKind::Break);
        assert!(parsed.project.is_none());
        assert_eq!(parsed.minutes, 60);
    }

    #[test]
    fn a_line_without_a_length_is_refused() {
        let blank = WorkDetailInput {
            target: "break".to_string(),
            minutes: String::new(),
            note: String::new(),
        };
        assert!(detail_from_input(&blank).is_err());
    }

    #[test]
    fn an_unreadable_target_is_refused() {
        let nonsense = WorkDetailInput {
            target: "そんなプロジェクトはない".to_string(),
            minutes: "60".to_string(),
            note: String::new(),
        };
        assert!(detail_from_input(&nonsense).is_err());
    }

    #[test]
    fn an_empty_account_reads_as_no_lines() {
        assert!(parse_details("").expect("読める").is_empty());
        assert!(parse_details("   ").expect("読める").is_empty());
    }

    #[test]
    fn a_month_ends_where_the_calendar_says() {
        assert_eq!(last_day(2026, 2).expect("2月").to_string(), "2026-02-28");
        assert_eq!(last_day(2026, 12).expect("12月").to_string(), "2026-12-31");
    }
}

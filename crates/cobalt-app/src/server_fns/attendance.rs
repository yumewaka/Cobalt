//! 勤怠管理（F-92, screens S-18）.
//!
//! Writing is the person's own act and takes no target argument at all — the
//! caller *is* the subject (`design/08_authz.md` §14). Reading takes one,
//! because a department's administrator may look.
//!
//! The month's overtime is worked out on the way out rather than stored. It
//! depends on the organization's standard hours, which an administrator may
//! change; a figure kept alongside the days would quietly disagree with them.

use leptos::prelude::*;

use crate::server_fns::views::{AttendanceDayView, AttendanceMonthView};

/// One month for one person (S-18-1).
///
/// `user_id` empty means the caller. Anyone else needs administrative reach
/// over their department.
#[server(GetAttendanceMonth, "/api")]
pub async fn get_attendance_month(
    user_id: String,
    year: i32,
    month: u32,
) -> Result<AttendanceMonthView, ServerFnError> {
    use crate::attendance_service::{month_view, reachable_user};

    let (context, subject) = reachable_user(&user_id).await?;
    month_view(&context, &subject, year, month).await
}

/// Write one day (E-18-02〜E-18-06).
#[server(SaveAttendanceDay, "/api")]
pub async fn save_attendance_day(
    work_date: String,
    started_at: String,
    ended_at: String,
    details: String,
    settle: bool,
) -> Result<AttendanceDayView, ServerFnError> {
    use crate::attendance_service::{day_view, parse_details};
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;

    let context = require_context().await?;
    let app = state();
    let day = chrono::NaiveDate::parse_from_str(work_date.trim(), "%Y-%m-%d")
        .map_err(|_| ServerFnError::new("日付の形式が正しくありません"))?;

    let record = app
        .db
        .save_attendance(
            &context.user,
            day,
            parse_time(&started_at)?,
            parse_time(&ended_at)?,
            parse_details(&details)?,
            settle,
        )
        .await
        .map_err(to_server_error)?;

    let standard = app
        .db
        .standard_for(&record.organization)
        .await
        .map_err(to_server_error)?;
    Ok(day_view(&record, standard))
}

/// Choose which affiliation decides the standard hours (E-18-10).
#[server(SetPrincipalAffiliation, "/api")]
pub async fn set_principal_affiliation(organization_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::OrganizationId;

    let context = require_context().await?;
    let app = state();
    let organization = parse_id(&organization_id, OrganizationId::parse)?;
    app.db
        .set_principal_affiliation(&context.user, &organization)
        .await
        .map_err(to_server_error)?;
    Ok(())
}

/// The projects the caller may account time against (C-18-08).
///
/// **Every organization they take part in**, not merely the principal one:
/// which organization sets the standard and which projects they work on are
/// separate questions (`design/09_runtime_spec.md` §12.1).
#[server(ListWorkTargets, "/api")]
pub async fn list_work_targets() -> Result<Vec<(String, String)>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;

    let context = require_context().await?;
    let app = state();
    Ok(app
        .db
        .list_projects(&context)
        .await
        .map_err(to_server_error)?
        .into_iter()
        .map(|project| (project.id.as_str().to_string(), project.name))
        .collect())
}

/// Read a time, treating a blank as absent.
#[cfg(feature = "ssr")]
fn parse_time(raw: &str) -> Result<Option<chrono::NaiveTime>, ServerFnError> {
    match raw.trim() {
        "" => Ok(None),
        value => chrono::NaiveTime::parse_from_str(value, "%H:%M")
            .map(Some)
            .map_err(|_| ServerFnError::new("時刻の形式が正しくありません")),
    }
}

/// The identifier and label of `WorkDetailInput`, kept beside the parsing so
/// the two stay in step.
#[cfg(feature = "ssr")]
pub use crate::attendance_service::detail_from_input;

#[cfg(feature = "ssr")]
#[allow(unused_imports, reason = "型の再輸出を読み手に見せるため")]
use crate::server_fns::views::WorkDetailInput as _WorkDetailInput;

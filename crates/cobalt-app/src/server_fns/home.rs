//! Home screen server functions (S-02).
//!
//! Each card is fetched on its own so one failure cannot empty the screen
//! (`design/screen_home.md` §3, `design/05_non_functional.md` §5).

use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// The greeting line and the affiliation beneath it (C-02-01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeGreeting {
    pub display_name: String,
    /// One line per affiliation, primary first, phrased 「組織 / 部署」
    /// (`design/10_standard_ui.md` §3.5).
    pub affiliations: Vec<String>,
}

/// One of today's appointments (C-02-02).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodayEvent {
    pub event_id: String,
    /// Already formatted in the viewer's zone, as `HH:MM`.
    pub start_label: String,
    pub title: String,
    /// Present when the appointment carries a web meeting, which is what puts
    /// a 参加 button on the row.
    pub meeting_id: Option<String>,
}

/// One unread counter (C-02-03).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadEntry {
    pub kind: UnreadKind,
    pub target_id: String,
    pub label: String,
    pub count: u32,
}

/// What an unread counter refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnreadKind {
    ChatSpace,
    MailAccount,
}

/// One recent notification (C-02-04).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationEntry {
    pub notification_id: String,
    pub summary: String,
    /// Relative phrasing for the recent ones (`design/10_standard_ui.md` §3.4).
    pub occurred_label: String,
}

/// The greeting and affiliation display.
#[server(GetHomeGreeting, "/api")]
pub async fn get_home_greeting() -> Result<HomeGreeting, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};

    let session = require_session().await?;
    let state = state();
    let db = &state.db;

    let user = db
        .find_user(&session.user)
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))?
        .ok_or_else(|| ServerFnError::new(cobalt_core::messages::NOT_FOUND))?;

    let mut affiliations = db
        .list_affiliations_of_user(&session.user)
        .await
        .map_err(|error| ServerFnError::new(error.to_string()))?;
    affiliations.sort_by_key(|affiliation| !affiliation.is_primary);

    let mut lines = Vec::new();
    for affiliation in affiliations {
        let Some(organization) = db
            .find_organization(&affiliation.organization)
            .await
            .map_err(|error| ServerFnError::new(error.to_string()))?
        else {
            continue;
        };
        let line = match &affiliation.department {
            Some(department) => {
                let name = db
                    .find_department(department)
                    .await
                    .map_err(|error| ServerFnError::new(error.to_string()))?
                    .map(|found| found.name)
                    .unwrap_or_default();
                if name.is_empty() {
                    organization.name
                } else {
                    format!("{} / {}", organization.name, name)
                }
            }
            None => organization.name,
        };
        lines.push(line);
    }

    Ok(HomeGreeting {
        display_name: user.display_name(),
        affiliations: lines,
    })
}

/// Today's appointments, earliest first, at most five (C-02-02).
#[server(GetTodaySchedule, "/api")]
pub async fn get_today_schedule() -> Result<Vec<TodayEvent>, ServerFnError> {
    use crate::server_fns::guard::require_session;

    // Authentication still applies: the card must never be reachable
    // anonymously, even while the schedule feature itself is unbuilt.
    require_session().await?;
    // F-10 is not implemented yet, so there is nothing to show. The card
    // renders its 「今日の予定はありません」 empty state.
    Ok(Vec::new())
}

/// Unread chat spaces and mail accounts (C-02-03).
#[server(GetUnreadSummary, "/api")]
pub async fn get_unread_summary() -> Result<Vec<UnreadEntry>, ServerFnError> {
    use crate::server_fns::guard::require_session;

    require_session().await?;
    // F-07 and F-09 are not implemented yet.
    Ok(Vec::new())
}

/// The most recent unread notifications, newest first, at most five (C-02-04).
#[server(GetRecentNotifications, "/api")]
pub async fn get_recent_notifications() -> Result<Vec<NotificationEntry>, ServerFnError> {
    use crate::server_fns::guard::require_session;

    require_session().await?;
    // F-13 is not implemented yet.
    Ok(Vec::new())
}

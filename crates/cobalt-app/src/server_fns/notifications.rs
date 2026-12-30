//! 通知（F-13, screens S-12・S-13-4）.
//!
//! Everything here is about one person's own notifications. There is no
//! reading of somebody else's, so the permission question is answered by the
//! session alone: every query is scoped to `session.user` in the database
//! layer rather than filtered afterwards.
//!
//! The rows carry a link but never the content that caused them. A summary was
//! composed at the moment the notification was raised, when the permission to
//! see the thing still held; re-deriving it now would mean reading a message
//! or an event here, and the notification centre has no business doing that.

use leptos::prelude::*;

use crate::server_fns::views::{NotificationFeed, NotificationSettingsView};

/// How many rows the panel shows before 「すべて見る」 (C-12-06).
pub const PANEL_PAGE: usize = 20;
/// How many the full view adds at a time (E-12-10).
pub const FULL_PAGE: usize = 50;

/// The notification list, newest first (C-12-02).
///
/// `filter` is one of the tab words — empty for 「すべて」.
#[server(GetNotifications, "/api")]
pub async fn get_notifications(
    filter: String,
    before: String,
    limit: u32,
) -> Result<NotificationFeed, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::to_server_error;

    let session = require_session().await?;
    let db = &state().db;

    let categories = categories_of(&filter);
    let before = parse_before(&before)?;
    // 1件多く読んで、その先があるかを知る。件数を数え直すより安い。
    let wanted = (limit as usize).clamp(1, FULL_PAGE);
    let mut found = db
        .list_notifications(&session.user, &categories, before, wanted + 1)
        .await
        .map_err(to_server_error)?;
    let has_more = found.len() > wanted;
    found.truncate(wanted);

    let unread = db
        .unread_notification_count(&session.user)
        .await
        .map_err(to_server_error)?;

    Ok(NotificationFeed {
        rows: found.iter().map(to_row).collect(),
        unread,
        has_more,
    })
}

/// Just the badge, for the header bell.
///
/// Kept separate from the list so the shell can ask cheaply on every page
/// without pulling twenty rows it will not draw.
#[server(GetUnreadCount, "/api")]
pub async fn get_unread_count() -> Result<usize, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::to_server_error;

    let session = require_session().await?;
    state()
        .db
        .unread_notification_count(&session.user)
        .await
        .map_err(to_server_error)
}

/// Mark one notification read (E-12-02, E-12-03).
#[server(MarkNotificationRead, "/api")]
pub async fn mark_notification_read(notification_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::NotificationId;

    let session = require_session().await?;
    let id = parse_id(&notification_id, NotificationId::parse)?;
    state()
        .db
        .mark_notification_read(&session.user, &id)
        .await
        .map_err(to_server_error)
}

/// Mark the whole visible filter read (E-12-04).
#[server(MarkAllNotificationsRead, "/api")]
pub async fn mark_all_notifications_read(filter: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::to_server_error;

    let session = require_session().await?;
    state()
        .db
        .mark_notifications_read(&session.user, &categories_of(&filter))
        .await
        .map_err(to_server_error)
}

/// The notification settings table (S-13-4).
#[server(GetNotificationSettings, "/api")]
pub async fn get_notification_settings() -> Result<NotificationSettingsView, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::to_server_error;

    let session = require_session().await?;
    let app = state();
    let preference = app
        .db
        .notification_preference(&session.user)
        .await
        .map_err(to_server_error)?;
    let setting = app.db.system_setting().await.map_err(to_server_error)?;
    let subscriptions = app
        .db
        .push_subscriptions(&session.user)
        .await
        .map_err(to_server_error)?;

    let rows = SETTING_ROWS
        .iter()
        .map(|(categories, label)| {
            // 行がまたぐ category は同じ設定になる。片方だけ違う状態は
            // 画面から作れないので、先頭の値を代表として読む。
            let first = categories[0];
            let rule = preference
                .rules
                .iter()
                .find(|rule| rule.category == first)
                .copied()
                .unwrap_or_else(|| cobalt_core::delivery::default_rule(first));
            crate::server_fns::views::NotificationRuleRow {
                categories: categories
                    .iter()
                    .map(|category| category_word(*category))
                    .collect::<Vec<_>>()
                    .join(","),
                label: (*label).to_string(),
                mail: rule.mail,
                push: rule.push,
            }
        })
        .collect();

    Ok(NotificationSettingsView {
        rows,
        quiet_hours_enabled: preference.quiet_hours_enabled,
        quiet_from: preference.quiet_from.map(clock_word).unwrap_or_default(),
        quiet_to: preference.quiet_to.map(clock_word).unwrap_or_default(),
        smtp_configured: setting.smtp.is_some() && setting.smtp_from_address.is_some(),
        push_subscriptions: subscriptions.len(),
        push_public_key: crate::push_service::public_key(&app.db, &app.cipher)
            .await
            .unwrap_or_default(),
    })
}

/// Save the notification settings (S-13-4).
///
/// `rules` arrives as `categories:mail:push` items separated by commas — the
/// same variadic-as-a-string convention the other screens use, because a form
/// encoding has no way to send an empty list.
#[server(SaveNotificationSettings, "/api")]
pub async fn save_notification_settings(
    rules: String,
    quiet_hours_enabled: bool,
    quiet_from: String,
    quiet_to: String,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::delivery::default_rule;
    use cobalt_core::models::notification::NotificationRule;

    let session = require_session().await?;
    let app = state();
    let mut preference = app
        .db
        .notification_preference(&session.user)
        .await
        .map_err(to_server_error)?;

    // 送られてきた行だけを差し替える。触れていない category は既定のまま。
    let mut updated: Vec<NotificationRule> = cobalt_core::delivery::CATEGORIES
        .into_iter()
        .map(|category| {
            preference
                .rules
                .iter()
                .find(|rule| rule.category == category)
                .copied()
                .unwrap_or_else(|| default_rule(category))
        })
        .collect();
    for item in rules.split(',').filter(|piece| !piece.trim().is_empty()) {
        let parts: Vec<&str> = item.split(':').collect();
        let [word, mail, push] = parts.as_slice() else {
            return Err(ServerFnError::new(cobalt_core::messages::INVALID_ID));
        };
        let Some(category) = parse_category(word) else {
            return Err(ServerFnError::new(cobalt_core::messages::INVALID_ID));
        };
        if let Some(rule) = updated.iter_mut().find(|rule| rule.category == category) {
            rule.mail = *mail == "1";
            rule.push = *push == "1";
        }
    }
    preference.rules = updated;

    // 有効にするなら両端が要る。片方だけでは静音の範囲が決まらない。
    let (from, to) = (parse_clock(&quiet_from), parse_clock(&quiet_to));
    if quiet_hours_enabled && (from.is_none() || to.is_none()) {
        return Err(ServerFnError::new(
            "通知しない時間帯の開始と終了を入力してください".to_string(),
        ));
    }
    preference.quiet_hours_enabled = quiet_hours_enabled;
    preference.quiet_from = from;
    preference.quiet_to = to;

    app.db
        .save_notification_preference(&preference)
        .await
        .map_err(to_server_error)
}

// --- 内側の道具 ------------------------------------------------------------

/// The rows of S-13-4, in the order the wireframe lists them.
///
/// Two categories share a row where the specification groups them; the stored
/// rules stay one per category, so the grouping can change without a migration.
#[cfg(feature = "ssr")]
const SETTING_ROWS: &[(
    &[cobalt_core::models::notification::NotificationCategory],
    &str,
)] = {
    use cobalt_core::models::notification::NotificationCategory as C;
    &[
        (&[C::Mention], "メンション"),
        (&[C::ThreadReply], "スレッド返信"),
        (&[C::EventInvite, C::EventChange], "予定の招待・変更"),
        (&[C::EventReminder], "予定の事前通知(10分前)"),
        (&[C::EventStart], "予定の開始通知"),
        (
            &[C::MeetingInvite, C::MeetingGuestRequest],
            "会議への招待・参加要求",
        ),
        (&[C::MailNew], "新着メール"),
        (&[C::PermissionGranted], "権限の付与"),
        (&[C::Account], "アカウント"),
        (&[C::System], "システムからの連絡"),
    ]
};

/// Which categories a filter tab covers (C-12-01).
#[cfg(feature = "ssr")]
fn categories_of(filter: &str) -> Vec<cobalt_core::models::notification::NotificationCategory> {
    use cobalt_core::models::notification::NotificationCategory as C;
    match filter {
        "mention" => vec![C::Mention, C::ThreadReply],
        "schedule" => vec![
            C::EventInvite,
            C::EventChange,
            C::EventReminder,
            C::EventStart,
        ],
        "meeting" => vec![C::MeetingInvite, C::MeetingGuestRequest],
        "mail" => vec![C::MailNew],
        // 「すべて」は空。絞り込まない意味を空集合で表す。
        _ => Vec::new(),
    }
}

/// Which tab a notification appears under.
#[cfg(feature = "ssr")]
fn filter_of(category: cobalt_core::models::notification::NotificationCategory) -> &'static str {
    use cobalt_core::models::notification::NotificationCategory as C;
    match category {
        C::Mention | C::ThreadReply => "mention",
        C::EventInvite | C::EventChange | C::EventReminder | C::EventStart => "schedule",
        C::MeetingInvite | C::MeetingGuestRequest => "meeting",
        C::MailNew => "mail",
        // 残りはタブを持たないので「すべて」でだけ見える。
        _ => "other",
    }
}

/// The icon of the wireframe (§1).
#[cfg(feature = "ssr")]
fn icon_of(category: cobalt_core::models::notification::NotificationCategory) -> &'static str {
    use cobalt_core::models::notification::NotificationCategory as C;
    match category {
        C::Mention | C::ThreadReply => "💬",
        C::EventInvite | C::EventChange | C::EventReminder | C::EventStart => "📅",
        C::MeetingInvite | C::MeetingGuestRequest => "🎥",
        C::MailNew => "✉",
        C::PermissionGranted => "📁",
        C::IssueAssigned | C::IssueChanged | C::IssueDue => "🎫",
        C::Overtime => "⏱",
        C::RequestPending | C::RequestDecided | C::RequestReturned | C::RequestReminder => "📋",
        C::Account => "👤",
        C::System => "🛠",
    }
}

/// Where a notification opens (§3 遷移先).
#[cfg(feature = "ssr")]
fn link_of(notification: &cobalt_core::models::notification::Notification) -> String {
    use cobalt_core::models::notification::NotificationSource as S;
    match notification.source_kind {
        S::Message => "/chat".to_string(),
        // 予定の通知の source は `<予定ID>#<回>` の形をとる（F-10）。
        // 画面はまだ回まで開けないので、カレンダーへ送る。
        S::Event => "/schedule".to_string(),
        S::Meeting => "/meeting".to_string(),
        S::MailAccount => "/mail".to_string(),
        S::StorageNode => "/storage".to_string(),
        S::WikiPage => "/wiki".to_string(),
        // 課題は一覧まで。個々の票を開くのはプロジェクトを選んでからになる。
        S::Issue => "/issues".to_string(),
        S::Attendance => "/attendance".to_string(),
        S::Request => "/requests".to_string(),
        S::User => "/account".to_string(),
        S::System => "/settings".to_string(),
    }
}

/// Shape one row for the screen.
#[cfg(feature = "ssr")]
fn to_row(
    notification: &cobalt_core::models::notification::Notification,
) -> crate::server_fns::views::NotificationRow {
    crate::server_fns::views::NotificationRow {
        notification_id: notification.id.as_str().to_string(),
        category: category_word(notification.category).to_string(),
        filter: filter_of(notification.category).to_string(),
        icon: icon_of(notification.category).to_string(),
        summary: notification.summary.clone(),
        link: link_of(notification),
        read: notification.read,
        occurred_at: notification.occurred_at.to_rfc3339(),
    }
}

/// The wire word of a category.
#[cfg(feature = "ssr")]
fn category_word(
    category: cobalt_core::models::notification::NotificationCategory,
) -> &'static str {
    use cobalt_core::models::notification::NotificationCategory as C;
    match category {
        C::Mention => "mention",
        C::ThreadReply => "thread_reply",
        C::EventInvite => "event_invite",
        C::EventChange => "event_change",
        C::EventReminder => "event_reminder",
        C::EventStart => "event_start",
        C::MeetingInvite => "meeting_invite",
        C::MeetingGuestRequest => "meeting_guest_request",
        C::IssueAssigned => "issue_assigned",
        C::IssueChanged => "issue_changed",
        C::IssueDue => "issue_due",
        C::Overtime => "overtime",
        C::RequestPending => "request_pending",
        C::RequestDecided => "request_decided",
        C::RequestReturned => "request_returned",
        C::RequestReminder => "request_reminder",
        C::MailNew => "mail_new",
        C::PermissionGranted => "permission_granted",
        C::Account => "account",
        C::System => "system",
    }
}

/// Read a category back.
#[cfg(feature = "ssr")]
fn parse_category(word: &str) -> Option<cobalt_core::models::notification::NotificationCategory> {
    use cobalt_core::models::notification::NotificationCategory as C;
    Some(match word {
        "mention" => C::Mention,
        "thread_reply" => C::ThreadReply,
        "event_invite" => C::EventInvite,
        "event_change" => C::EventChange,
        "event_reminder" => C::EventReminder,
        "event_start" => C::EventStart,
        "meeting_invite" => C::MeetingInvite,
        "meeting_guest_request" => C::MeetingGuestRequest,
        "mail_new" => C::MailNew,
        "permission_granted" => C::PermissionGranted,
        "account" => C::Account,
        "system" => C::System,
        _ => return None,
    })
}

/// 「18:00」 from a stored time.
#[cfg(feature = "ssr")]
fn clock_word(at: cobalt_core::models::common::ClockTime) -> String {
    at.format("%H:%M").to_string()
}

/// Read 「18:00」 back. Anything unparsable is treated as absent.
#[cfg(feature = "ssr")]
fn parse_clock(raw: &str) -> Option<cobalt_core::models::common::ClockTime> {
    cobalt_core::models::common::ClockTime::parse_from_str(raw.trim(), "%H:%M").ok()
}

/// The paging cursor, absent on the first page.
#[cfg(feature = "ssr")]
fn parse_before(raw: &str) -> Result<Option<chrono::DateTime<chrono::Utc>>, ServerFnError> {
    if raw.trim().is_empty() {
        return Ok(None);
    }
    chrono::DateTime::parse_from_rfc3339(raw.trim())
        .map(|at| Some(at.with_timezone(&chrono::Utc)))
        .map_err(|_| ServerFnError::new("日時の形式が正しくありません"))
}

/// Register this browser for push (S-13-4; `08_notification.md` §4.3).
///
/// Returns how many browsers the person now has. The endpoint is unique
/// across users, so a shared browser moves to whoever registered last.
#[server(RegisterPushSubscription, "/api")]
pub async fn register_push_subscription(
    endpoint: String,
    p256dh: String,
    auth: String,
    label: String,
) -> Result<usize, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::to_server_error;

    let session = require_session().await?;
    let app = state();
    let endpoint = endpoint.trim();
    if !endpoint.starts_with("https://") {
        return Err(ServerFnError::new("配信先の URL が正しくありません"));
    }
    let sealed = crate::push_service::seal_subscription_keys(&app.cipher, &p256dh, &auth)
        .map_err(ServerFnError::new)?;
    let label = label.trim();
    app.db
        .save_push_subscription(
            &session.user,
            endpoint,
            sealed,
            (!label.is_empty()).then_some(label),
        )
        .await
        .map_err(to_server_error)?;
    Ok(app
        .db
        .push_subscriptions(&session.user)
        .await
        .map_err(to_server_error)?
        .len())
}

/// Drop this browser's registration. Returns how many remain.
#[server(UnregisterPushSubscription, "/api")]
pub async fn unregister_push_subscription(endpoint: String) -> Result<usize, ServerFnError> {
    use crate::server_fns::guard::{require_session, state};
    use crate::server_fns::support::to_server_error;

    let session = require_session().await?;
    let app = state();
    let mine = app
        .db
        .push_subscriptions(&session.user)
        .await
        .map_err(to_server_error)?;
    let mut left = mine.len();
    for subscription in mine {
        if subscription.endpoint == endpoint.trim() {
            app.db
                .delete_push_subscription(&subscription.id)
                .await
                .map_err(to_server_error)?;
            left -= 1;
        }
    }
    Ok(left)
}

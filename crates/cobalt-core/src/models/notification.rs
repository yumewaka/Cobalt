//! Notifications, per-user preferences and push subscriptions
//! (`design/07_data_model.md` §9.1–§9.3).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{NotificationId, PushSubscriptionId, UserId};
use crate::models::common::{ClockTime, EncryptedSecret, Meta};

/// Why a notification was raised (`design/screen_notification.md` §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationCategory {
    Mention,
    ThreadReply,
    EventInvite,
    EventChange,
    EventReminder,
    EventStart,
    IssueAssigned,
    IssueChanged,
    IssueDue,
    Overtime,
    RequestPending,
    RequestDecided,
    RequestReturned,
    RequestReminder,
    MeetingInvite,
    MeetingGuestRequest,
    MailNew,
    PermissionGranted,
    Account,
    System,
}

impl NotificationCategory {
    /// Every category, in the order the settings screen lists them.
    pub const ALL: [Self; 20] = [
        Self::Mention,
        Self::ThreadReply,
        Self::EventInvite,
        Self::EventChange,
        Self::EventReminder,
        Self::EventStart,
        Self::IssueAssigned,
        Self::IssueChanged,
        Self::IssueDue,
        Self::Overtime,
        Self::RequestPending,
        Self::RequestDecided,
        Self::RequestReturned,
        Self::RequestReminder,
        Self::MeetingInvite,
        Self::MeetingGuestRequest,
        Self::MailNew,
        Self::PermissionGranted,
        Self::Account,
        Self::System,
    ];
}

/// How a notification reached the recipient (confirmed 2026-08-08: three
/// routes, no desktop agent).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryChannel {
    InApp,
    Mail,
    Push,
}

/// What kind of record a notification points back to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationSource {
    Message,
    Event,
    Meeting,
    Issue,
    Attendance,
    Request,
    MailAccount,
    StorageNode,
    WikiPage,
    User,
    System,
}

/// One notification addressed to one user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub id: NotificationId,
    pub recipient: UserId,
    pub category: NotificationCategory,
    pub source_kind: NotificationSource,
    /// Identifier of the originating record; drives where opening it goes.
    pub source: String,
    /// Absent when the system itself raised the notification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<UserId>,
    /// The sentence shown in the list.
    pub summary: String,
    pub read: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<DateTime<Utc>>,
    pub occurred_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delivered_channels: Vec<DeliveryChannel>,
    #[serde(flatten)]
    pub meta: Meta,
}

/// Whether one category goes out by mail and by push. In-app delivery is
/// always on, so it is not stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationRule {
    pub category: NotificationCategory,
    pub mail: bool,
    pub push: bool,
}

/// Appearance of the application (S-13-5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// Follow the operating system.
    #[default]
    System,
    Light,
    Dark,
}

/// Row height of listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    #[default]
    Normal,
    Compact,
}

/// First column of the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeekStart {
    Sunday,
    #[default]
    Monday,
}

// The three choices cross the wire as the words they serialise to, so the
// screen (S-13-5) and the store cannot drift apart on spelling.
impl Theme {
    /// The key this value serialises to.
    pub fn as_key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    /// The inverse of [`Self::as_key`].
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

impl Density {
    /// The key this value serialises to.
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Compact => "compact",
        }
    }

    /// The inverse of [`Self::as_key`].
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "normal" => Some(Self::Normal),
            "compact" => Some(Self::Compact),
            _ => None,
        }
    }
}

impl WeekStart {
    /// The key this value serialises to.
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Sunday => "sunday",
            Self::Monday => "monday",
        }
    }

    /// The inverse of [`Self::as_key`].
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "sunday" => Some(Self::Sunday),
            "monday" => Some(Self::Monday),
            _ => None,
        }
    }
}

/// One user's notification and display preferences
/// (`design/07_data_model.md` §9.2). Exactly one record per user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationPreference {
    pub user: UserId,
    pub rules: Vec<NotificationRule>,
    pub quiet_hours_enabled: bool,
    /// Required while quiet hours are on. A span may wrap past midnight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_from: Option<ClockTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_to: Option<ClockTime>,
    pub theme: Theme,
    pub density: Density,
    pub week_start: WeekStart,
    #[serde(flatten)]
    pub meta: Meta,
}

/// A browser endpoint that push notifications are sent to
/// (`design/07_data_model.md` §9.3). Removed outright after repeated failures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSubscription {
    pub id: PushSubscriptionId,
    pub user: UserId,
    /// Unique across all subscriptions.
    pub endpoint: String,
    pub keys_enc: EncryptedSecret,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_success_at: Option<DateTime<Utc>>,
    /// Deliveries that failed since the last success. Retired at a limit
    /// (§4.3 — 一定回数の失敗で削除).
    #[serde(default)]
    pub failures: u32,
}

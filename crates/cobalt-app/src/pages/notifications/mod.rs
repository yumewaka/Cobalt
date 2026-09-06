//! 通知センター（S-12）.
//!
//! The same list appears twice: as a panel under the header bell, and as a
//! full screen that can page back through the old ones (C-12-06). They share
//! one component and differ only in how many rows they ask for, so the two
//! cannot drift apart.
//!
//! Clicking a row marks it read *and* navigates (E-12-02). The order matters:
//! the mark is sent first and the navigation does not wait for it, because a
//! slow database must not delay opening what somebody just clicked.

mod panel;
mod settings;

pub use panel::{NotificationBell, NotificationPanel};
pub use settings::NotificationSettingsView;

use crate::server_fns::views::NotificationRow;

/// The filter tabs of C-12-01.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Mention,
    Schedule,
    Meeting,
    Mail,
}

impl Filter {
    /// The wire word the server expects.
    pub fn word(self) -> &'static str {
        match self {
            Self::All => "",
            Self::Mention => "mention",
            Self::Schedule => "schedule",
            Self::Meeting => "meeting",
            Self::Mail => "mail",
        }
    }

    /// What the tab says.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "すべて",
            Self::Mention => "メンション",
            Self::Schedule => "予定",
            Self::Meeting => "会議",
            Self::Mail => "メール",
        }
    }

    /// What 「この種類の通知はありません」 turns into for this tab (§4).
    pub fn empty_message(self) -> &'static str {
        match self {
            Self::All => "通知はありません",
            _ => "この種類の通知はありません",
        }
    }
}

/// The tabs in the order the wireframe lists them.
pub const FILTERS: [Filter; 5] = [
    Filter::All,
    Filter::Mention,
    Filter::Schedule,
    Filter::Meeting,
    Filter::Mail,
];

/// How long ago, as the list shows it: 「3分前」「昨日」.
///
/// Relative rather than absolute because the list is read at a glance and the
/// question is always 「how fresh is this」, never 「on what date」.
pub fn how_long_ago(raw: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let Ok(at) = chrono::DateTime::parse_from_rfc3339(raw) else {
        return String::new();
    };
    let elapsed = now - at.with_timezone(&chrono::Utc);
    let minutes = elapsed.num_minutes();
    if minutes < 1 {
        return "たった今".to_string();
    }
    if minutes < 60 {
        return format!("{minutes}分前");
    }
    let hours = elapsed.num_hours();
    if hours < 24 {
        return format!("{hours}時間前");
    }
    let days = elapsed.num_days();
    match days {
        1 => "昨日".to_string(),
        2..=6 => format!("{days}日前"),
        _ => at.format("%Y-%m-%d").to_string(),
    }
}

/// Whether a row can be opened (§4 発生元が消えた).
pub fn openable(row: &NotificationRow) -> bool {
    !row.link.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(text)
            .expect("timestamp")
            .with_timezone(&chrono::Utc)
    }

    #[test]
    fn freshness_reads_the_way_the_wireframe_shows_it() {
        let now = at("2026-08-12T10:00:00Z");
        assert_eq!(how_long_ago("2026-08-12T09:57:00Z", now), "3分前");
        assert_eq!(how_long_ago("2026-08-12T09:00:00Z", now), "1時間前");
        assert_eq!(how_long_ago("2026-08-11T10:00:00Z", now), "昨日");
        assert_eq!(how_long_ago("2026-08-09T10:00:00Z", now), "3日前");
    }

    #[test]
    fn something_just_now_does_not_say_zero_minutes() {
        let now = at("2026-08-12T10:00:00Z");
        assert_eq!(how_long_ago("2026-08-12T09:59:30Z", now), "たった今");
    }

    #[test]
    fn anything_older_than_a_week_gets_a_date() {
        let now = at("2026-08-12T10:00:00Z");
        assert_eq!(how_long_ago("2026-07-01T10:00:00Z", now), "2026-07-01");
    }

    #[test]
    fn an_unreadable_stamp_shows_nothing_rather_than_a_wrong_time() {
        let now = at("2026-08-12T10:00:00Z");
        assert_eq!(how_long_ago("いつか", now), "");
    }

    #[test]
    fn every_tab_has_its_own_empty_message() {
        assert_eq!(Filter::All.empty_message(), "通知はありません");
        for filter in FILTERS.into_iter().filter(|f| *f != Filter::All) {
            assert_eq!(filter.empty_message(), "この種類の通知はありません");
        }
    }
}

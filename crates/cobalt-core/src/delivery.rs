//! Deciding where a notification goes (`design/08_notification.md` §3・§5).
//!
//! Three rules make this worth having as a pure function rather than as
//! branches inside the sender.
//!
//! **In-app is not negotiable.** It is recorded whatever the preferences say,
//! including inside quiet hours, so that one record of everything exists and
//! nothing is silently lost (§3, 取りこぼしのない記録先を1つ確保するため).
//!
//! **Quiet hours suppress, they do not defer.** A notification that falls
//! inside the span goes to the notification centre and nowhere else. It is not
//! queued for the morning: an alert about a meeting that started last night is
//! noise by the time it arrives.
//!
//! **A route that cannot work is not attempted.** Mail without an SMTP server
//! and push without a subscription are dropped here, so the sender never has
//! to ask why nothing happened.

use crate::models::common::ClockTime;
use crate::models::notification::{
    DeliveryChannel, NotificationCategory, NotificationPreference, NotificationRule,
};

/// The categories in the order S-13-4 lists them.
///
/// The screen groups some together — 「予定の招待・変更」 is two categories on
/// one row — but the stored rules stay one per category so that the grouping
/// can change without a migration.
pub const CATEGORIES: [NotificationCategory; 12] = [
    NotificationCategory::Mention,
    NotificationCategory::ThreadReply,
    NotificationCategory::EventInvite,
    NotificationCategory::EventChange,
    NotificationCategory::EventReminder,
    NotificationCategory::EventStart,
    NotificationCategory::MeetingInvite,
    NotificationCategory::MeetingGuestRequest,
    NotificationCategory::MailNew,
    NotificationCategory::PermissionGranted,
    NotificationCategory::Account,
    NotificationCategory::System,
];

/// What a category does by default (§5).
///
/// `mail_new` deliberately has no mail: telling somebody by mail that they
/// have mail helps nobody.
pub fn default_rule(category: NotificationCategory) -> NotificationRule {
    use NotificationCategory as C;
    let (mail, push) = match category {
        C::Mention => (true, true),
        C::ThreadReply => (false, true),
        C::EventInvite => (true, false),
        C::EventChange => (true, false),
        C::EventReminder => (false, true),
        C::EventStart => (false, true),
        C::MeetingInvite => (true, true),
        C::MeetingGuestRequest => (false, true),
        C::MailNew => (false, false),
        C::PermissionGranted => (true, false),
        C::Account => (true, false),
        C::System => (true, true),
        C::IssueAssigned => (true, true),
        // 進捗率の1％の更新までメールが飛ぶと、肝心の発行と期限の知らせが
        // 埋もれる（`design/08_notification.md` §5）。
        C::IssueChanged => (false, true),
        C::IssueDue => (true, true),
        C::Overtime => (true, true),
        C::RequestPending => (true, true),
        C::RequestDecided => (true, true),
        C::RequestReturned => (true, true),
        // 催促は急を要さない。プッシュまで鳴らす筋合いはない。
        C::RequestReminder => (true, false),
    };
    NotificationRule {
        category,
        mail,
        push,
    }
}

/// Every category at its default, for a user who has never changed anything.
pub fn default_rules() -> Vec<NotificationRule> {
    CATEGORIES.into_iter().map(default_rule).collect()
}

/// What is available to deliver through, at this moment, for this user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Available {
    /// The system has an SMTP server configured (§3 step 4).
    pub smtp_configured: bool,
    /// The user has at least one live push subscription (§3 step 5).
    pub has_push_subscription: bool,
}

/// Which routes one notification takes.
///
/// `now` is the recipient's wall-clock time, which is what quiet hours are
/// expressed in.
pub fn channels_for(
    category: NotificationCategory,
    preference: Option<&NotificationPreference>,
    available: Available,
    now: ClockTime,
) -> Vec<DeliveryChannel> {
    // 1. アプリ内は常に。利用者は無効にできない。
    let mut channels = vec![DeliveryChannel::InApp];

    // 2. 設定が無い category は既定値を使う。
    let rule = preference
        .and_then(|held| {
            held.rules
                .iter()
                .find(|rule| rule.category == category)
                .copied()
        })
        .unwrap_or_else(|| default_rule(category));

    // 3. 通知しない時間帯なら、外へ出る経路は使わない。
    if let Some(held) = preference {
        if held.quiet_hours_enabled {
            if let (Some(from), Some(to)) = (held.quiet_from, held.quiet_to) {
                if within(now, from, to) {
                    return channels;
                }
            }
        }
    }

    // 4・5. 届けようのない経路は試さない。
    if rule.mail && available.smtp_configured {
        channels.push(DeliveryChannel::Mail);
    }
    if rule.push && available.has_push_subscription {
        channels.push(DeliveryChannel::Push);
    }
    channels
}

/// Whether `now` falls in the span `from`..`to`, which may wrap past midnight.
///
/// 「18:00〜09:00」 is the ordinary way to say 「evening and overnight」, so a
/// span whose end is before its start covers the two pieces either side of
/// midnight rather than being empty.
pub fn within(now: ClockTime, from: ClockTime, to: ClockTime) -> bool {
    use chrono::Timelike;
    let minutes = |at: ClockTime| at.hour() * 60 + at.minute();
    let (now, from, to) = (minutes(now), minutes(from), minutes(to));
    if from == to {
        // 端が同じなら丸一日。設定として書ける以上、意味を与えておく。
        return true;
    }
    if from < to {
        (from..to).contains(&now)
    } else {
        now >= from || now < to
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::UserId;
    use crate::models::common::{ActorRef, Meta};
    use crate::models::notification::{Density, Theme, WeekStart};
    use chrono::Utc;

    fn at(hour: u32, minute: u32) -> ClockTime {
        ClockTime::from_hms_opt(hour, minute, 0).expect("時刻")
    }

    fn preference(rules: Vec<NotificationRule>) -> NotificationPreference {
        NotificationPreference {
            user: UserId::generate(),
            rules,
            quiet_hours_enabled: false,
            quiet_from: None,
            quiet_to: None,
            theme: Theme::System,
            density: Density::Normal,
            week_start: WeekStart::Monday,
            meta: Meta::created(ActorRef::System, Utc::now()),
        }
    }

    const BOTH: Available = Available {
        smtp_configured: true,
        has_push_subscription: true,
    };

    #[test]
    fn in_app_is_always_there() {
        let mut held = preference(vec![NotificationRule {
            category: NotificationCategory::Mention,
            mail: false,
            push: false,
        }]);
        held.quiet_hours_enabled = true;
        held.quiet_from = Some(at(0, 0));
        held.quiet_to = Some(at(23, 59));

        let channels = channels_for(NotificationCategory::Mention, Some(&held), BOTH, at(12, 0));
        assert_eq!(channels, vec![DeliveryChannel::InApp], "何を切っても残る");
    }

    #[test]
    fn a_category_without_a_rule_falls_back_to_the_default() {
        // 設定はあるが mention の行が無い。
        let held = preference(Vec::new());
        let channels = channels_for(NotificationCategory::Mention, Some(&held), BOTH, at(12, 0));
        assert_eq!(
            channels,
            vec![
                DeliveryChannel::InApp,
                DeliveryChannel::Mail,
                DeliveryChannel::Push
            ],
            "§5 の既定（mention は両方）"
        );
    }

    #[test]
    fn no_preference_at_all_uses_the_defaults() {
        let channels = channels_for(NotificationCategory::MailNew, None, BOTH, at(12, 0));
        assert_eq!(
            channels,
            vec![DeliveryChannel::InApp],
            "新着メールをメールで知らせない"
        );
    }

    #[test]
    fn quiet_hours_keep_it_to_the_notification_centre() {
        let mut held = preference(default_rules());
        held.quiet_hours_enabled = true;
        held.quiet_from = Some(at(18, 0));
        held.quiet_to = Some(at(9, 0));

        let night = channels_for(NotificationCategory::Mention, Some(&held), BOTH, at(23, 30));
        assert_eq!(night, vec![DeliveryChannel::InApp], "夜中は外へ出さない");

        let day = channels_for(NotificationCategory::Mention, Some(&held), BOTH, at(12, 0));
        assert_eq!(day.len(), 3, "昼は普通に出る");
    }

    #[test]
    fn a_span_that_wraps_midnight_covers_both_sides() {
        let (from, to) = (at(18, 0), at(9, 0));
        assert!(within(at(18, 0), from, to), "始まりちょうど");
        assert!(within(at(23, 59), from, to), "日付をまたぐ前");
        assert!(within(at(0, 0), from, to), "またいだ後");
        assert!(within(at(8, 59), from, to), "終わりの直前");
        assert!(!within(at(9, 0), from, to), "終わりちょうどは外");
        assert!(!within(at(12, 0), from, to), "昼は外");
    }

    #[test]
    fn a_span_inside_one_day_is_read_plainly() {
        let (from, to) = (at(12, 0), at(13, 0));
        assert!(within(at(12, 30), from, to));
        assert!(!within(at(11, 59), from, to));
        assert!(!within(at(13, 0), from, to));
    }

    #[test]
    fn a_route_with_nowhere_to_go_is_not_taken() {
        let held = preference(default_rules());
        // mention は既定でメールもプッシュも有効。
        let nothing = channels_for(
            NotificationCategory::Mention,
            Some(&held),
            Available {
                smtp_configured: false,
                has_push_subscription: false,
            },
            at(12, 0),
        );
        assert_eq!(nothing, vec![DeliveryChannel::InApp]);

        let mail_only = channels_for(
            NotificationCategory::Mention,
            Some(&held),
            Available {
                smtp_configured: true,
                has_push_subscription: false,
            },
            at(12, 0),
        );
        assert_eq!(
            mail_only,
            vec![DeliveryChannel::InApp, DeliveryChannel::Mail]
        );
    }

    #[test]
    fn quiet_hours_left_half_set_do_nothing() {
        let mut held = preference(default_rules());
        held.quiet_hours_enabled = true;
        held.quiet_from = Some(at(18, 0));
        held.quiet_to = None;
        // 片方しか無い設定で全部止めてしまうと、原因が分からないまま
        // 通知が来なくなる。両方揃うまでは効かせない。
        let channels = channels_for(NotificationCategory::Mention, Some(&held), BOTH, at(23, 0));
        assert_eq!(channels.len(), 3);
    }

    #[test]
    fn every_category_has_a_default() {
        for category in CATEGORIES {
            let rule = default_rule(category);
            assert_eq!(rule.category, category);
        }
        assert_eq!(default_rules().len(), CATEGORIES.len());
    }

    #[test]
    fn the_defaults_match_the_table_in_the_specification() {
        use NotificationCategory as C;
        let expected = [
            (C::Mention, true, true),
            (C::ThreadReply, false, true),
            (C::EventInvite, true, false),
            (C::EventChange, true, false),
            (C::EventReminder, false, true),
            (C::EventStart, false, true),
            (C::MeetingInvite, true, true),
            (C::MeetingGuestRequest, false, true),
            (C::MailNew, false, false),
            (C::PermissionGranted, true, false),
            (C::Account, true, false),
            (C::System, true, true),
        ];
        for (category, mail, push) in expected {
            let rule = default_rule(category);
            assert_eq!(rule.mail, mail, "{category:?} のメール");
            assert_eq!(rule.push, push, "{category:?} のプッシュ");
        }
    }
}

//! Watching the month's overtime (`design/09_runtime_spec.md` §12.4).
//!
//! **A threshold is announced once.** Somebody told the same thing every
//! morning stops reading it, and the telling that matters — 80 hours — then
//! arrives buried among the ones that did not.
//!
//! What has already been said is read back from the notices themselves rather
//! than kept in a record of its own. The `source` of an overtime notice is
//! `<user>-<year><month>-<threshold>`, which is unique per announcement, so
//! its presence *is* the bookkeeping. The schedule reminders settled on the
//! same approach for the same reason (`design/08_notification.md` §7), and
//! `Db::notification_exists` is shared with them.
//!
//! One caveat, written down rather than left to be discovered: notices are
//! swept after 90 days (`design/09_runtime_spec.md` §7). A month older than
//! that could in principle be announced again — but the sweep here only ever
//! looks at the current month, so it never happens in practice.

use chrono::Datelike;
use cobalt_core::ids::UserId;
use cobalt_core::models::notification::{NotificationCategory, NotificationSource};
use cobalt_core::overtime::{monthly_minutes, newly_crossed, threshold_message};
use cobalt_db::{Db, NewNotification, PrincipalAffiliation};
use tracing::warn;

/// The key one announcement is remembered by.
#[must_use]
pub fn announcement_key(user: &UserId, year: i32, month: u32, threshold: u32) -> String {
    format!("{}-{year}{month:02}-{threshold}", user.as_str())
}

/// Look at one person's month and say what has not been said.
///
/// Returns how many notices were raised.
pub async fn review(db: &Db, user: &UserId, year: i32, month: u32) -> usize {
    let Ok(PrincipalAffiliation::Decided(organization)) = db.principal_affiliation(user).await
    else {
        // 主たる所属が決まっていない人の残業は判定できない。基準が無い。
        return 0;
    };
    let Ok(standard) = db.standard_for(&organization).await else {
        return 0;
    };
    let Ok(days) = db.worked_days(user, year, month, standard).await else {
        return 0;
    };
    let minutes = monthly_minutes(&days, year, month, standard);

    let special_clause = db
        .find_organization(&organization)
        .await
        .ok()
        .flatten()
        .is_some_and(|record| record.working_hours.special_clause);

    let mut already = Vec::new();
    for threshold in cobalt_core::overtime::THRESHOLD_HOURS {
        let key = announcement_key(user, year, month, threshold);
        if db
            .notification_exists(NotificationCategory::Overtime, &key)
            .await
            .unwrap_or(false)
        {
            already.push(threshold);
        }
    }

    let mut raised = 0;
    for threshold in newly_crossed(minutes, &already) {
        let summary = threshold_message(threshold, special_clause);
        let key = announcement_key(user, year, month, threshold);
        // 本人と、その所属部署に管理権限を持つ者へ（§14）。超過は把握され
        // なければ是正につながらない。
        let mut recipients = vec![user.clone()];
        recipients.extend(watchers_of(db, user).await);
        recipients.dedup();

        match db
            .notify(
                &recipients,
                &NewNotification {
                    category: NotificationCategory::Overtime,
                    source_kind: NotificationSource::Attendance,
                    source: &key,
                    // 超過は誰かの行いではない。
                    actor: None,
                    summary: &summary,
                },
            )
            .await
        {
            Ok(sent) => raised += sent,
            Err(error) => warn!(%error, "残業の通知を作れませんでした"),
        }
    }
    raised
}

/// Who else should hear about this person's overtime.
///
/// Whoever holds administrative authority over a department they belong to
/// (`design/08_authz.md` §14). The 「管理者」 organization is **not** included:
/// working hours are not information the system needs to keep itself running.
async fn watchers_of(db: &Db, user: &UserId) -> Vec<UserId> {
    let Ok(theirs) = db.auth_context(user).await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for department in &theirs.departments {
        let Ok(holders) = db.users_administering(department).await else {
            continue;
        };
        for holder in holders {
            if &holder != user && !out.contains(&holder) {
                out.push(holder);
            }
        }
    }
    out
}

/// Look at everybody's current month.
///
/// Returns how many notices were raised across everyone.
pub async fn sweep(db: &Db) -> usize {
    let today = chrono::Utc::now().date_naive();
    let (year, month) = (today.year(), today.month());

    let Ok(users) = db.list_all_active_users().await else {
        return 0;
    };
    let mut raised = 0;
    for user in users {
        raised += review(db, &user, year, month).await;
    }
    raised
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_announcement_is_keyed_by_person_month_and_threshold() {
        let user = UserId::parse("USER-ABCD1234").expect("読める");
        assert_eq!(
            announcement_key(&user, 2026, 8, 45),
            "USER-ABCD1234-202608-45"
        );
        // 月は2桁で揃える。202608 と 20268 が混ざらないように。
        assert_eq!(
            announcement_key(&user, 2026, 9, 30),
            "USER-ABCD1234-202609-30"
        );
    }

    #[test]
    fn different_thresholds_are_remembered_apart() {
        let user = UserId::parse("USER-ABCD1234").expect("読める");
        assert_ne!(
            announcement_key(&user, 2026, 8, 30),
            announcement_key(&user, 2026, 8, 40)
        );
    }

    #[test]
    fn the_same_threshold_in_another_month_is_a_separate_announcement() {
        let user = UserId::parse("USER-ABCD1234").expect("読める");
        assert_ne!(
            announcement_key(&user, 2026, 8, 45),
            announcement_key(&user, 2026, 9, 45)
        );
    }
}

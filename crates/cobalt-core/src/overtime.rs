//! Overtime against the 36協定 (`design/09_runtime_spec.md` §12.4).
//!
//! Two things are decided here and nowhere else.
//!
//! **What counts as overtime.** A month's figure is the larger of two
//! readings — the daily excesses added up, and the weekly excesses added up.
//! Taking the larger keeps a pattern of long days and a pattern of long weeks
//! both visible; adding them together would count the same hour twice.
//!
//! **When to say something.** Thresholds are crossed once. A person who is
//! told the same thing every day stops reading it, and the one telling that
//! matters — 80 hours — arrives buried in the ones that did not.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};

/// The hours a month may reach before somebody should hear about it.
///
/// From `system-image.md`. 45 is the ordinary ceiling of the agreement and 80
/// the one that carries weight whatever the agreement says.
pub const THRESHOLD_HOURS: [u32; 4] = [30, 40, 45, 80];

/// The standard hours an organization works to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standard {
    pub daily_minutes: u32,
    pub weekly_minutes: u32,
}

impl Default for Standard {
    /// 8 hours a day, 40 a week — the defaults of `07_data_model.md` §12.7.
    fn default() -> Self {
        Self {
            daily_minutes: 8 * 60,
            weekly_minutes: 40 * 60,
        }
    }
}

/// One day's worked minutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkedDay {
    pub date: NaiveDate,
    pub minutes: u32,
}

/// The Monday of the week a date falls in.
///
/// Weeks start on Monday (`design/09_runtime_spec.md` §12.4).
#[must_use]
pub fn week_start(date: NaiveDate) -> NaiveDate {
    let back = i64::from(date.weekday().num_days_from_monday());
    date - chrono::Duration::days(back)
}

/// The overtime of one month, in minutes.
///
/// Days from other months are ignored, so a caller may hand over a whole
/// stretch without trimming it. A week that straddles two months contributes
/// only its days inside this one — the hours belong to the month they were
/// worked in, not to the month the week began.
#[must_use]
pub fn monthly_minutes(days: &[WorkedDay], year: i32, month: u32, standard: Standard) -> u32 {
    let inside: Vec<&WorkedDay> = days
        .iter()
        .filter(|day| day.date.year() == year && day.date.month() == month)
        .collect();

    let by_day: u32 = inside
        .iter()
        .map(|day| day.minutes.saturating_sub(standard.daily_minutes))
        .sum();

    let mut weeks: BTreeMap<NaiveDate, u32> = BTreeMap::new();
    for day in &inside {
        *weeks.entry(week_start(day.date)).or_default() += day.minutes;
    }
    let by_week: u32 = weeks
        .values()
        .map(|worked| worked.saturating_sub(standard.weekly_minutes))
        .sum();

    // 大きい方を採る。足し合わせると同じ1時間を二度数える。
    by_day.max(by_week)
}

/// Which thresholds a figure has passed that have not been announced yet.
///
/// `already` is what has been said for this month. The answer is in ascending
/// order, so a jump past several at once reads in the order they were crossed.
#[must_use]
pub fn newly_crossed(minutes: u32, already: &[u32]) -> Vec<u32> {
    THRESHOLD_HOURS
        .iter()
        .copied()
        // 分のまま比べる。時間に丸めてから比べると、30時間1分が
        // 「30時間を超えた」に数えられない。
        .filter(|threshold| minutes > threshold * 60 && !already.contains(threshold))
        .collect()
}

/// What to say about one threshold.
///
/// The wording depends on whether the organization signed the special clause,
/// because **a number alone does not say whether it breaks the agreement**.
#[must_use]
pub fn threshold_message(threshold: u32, special_clause: bool) -> String {
    match threshold {
        80 => format!("今月の残業が{threshold}時間を超えました。ただちに確認してください"),
        45 if !special_clause => {
            format!("今月の残業が{threshold}時間を超えました。特別条項が締結されていません")
        }
        _ => format!("今月の残業が{threshold}時間を超えました"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(month: u32, day: u32, minutes: u32) -> WorkedDay {
        WorkedDay {
            date: NaiveDate::from_ymd_opt(2026, month, day).expect("実在する日付"),
            minutes,
        }
    }

    fn standard() -> Standard {
        Standard::default()
    }

    #[test]
    fn a_week_begins_on_monday() {
        // 2026-08-20 は木曜。その週の始まりは 08-17 の月曜。
        assert_eq!(
            week_start(NaiveDate::from_ymd_opt(2026, 8, 20).expect("実在する日付")),
            NaiveDate::from_ymd_opt(2026, 8, 17).expect("実在する日付")
        );
        // 月曜そのものは動かない。
        let monday = NaiveDate::from_ymd_opt(2026, 8, 17).expect("実在する日付");
        assert_eq!(week_start(monday), monday);
        // 日曜は前の月曜に属する。
        assert_eq!(
            week_start(NaiveDate::from_ymd_opt(2026, 8, 23).expect("実在する日付")),
            monday
        );
    }

    #[test]
    fn a_day_within_the_standard_produces_no_overtime() {
        let ordinary = vec![day(8, 17, 480), day(8, 18, 480)];
        assert_eq!(monthly_minutes(&ordinary, 2026, 8, standard()), 0);
    }

    #[test]
    fn long_days_are_counted_one_by_one() {
        // 10時間 と 9時間 → 2時間 + 1時間 = 3時間。週の合計は19時間で
        // 週の基準（40時間）には届かない。
        let stretched = vec![day(8, 17, 600), day(8, 18, 540)];
        assert_eq!(monthly_minutes(&stretched, 2026, 8, standard()), 180);
    }

    #[test]
    fn a_long_week_of_ordinary_days_still_counts() {
        // 1日8時間ちょうどを6日。日ごとの超過は0だが、週は48時間で8時間超える。
        let six_days: Vec<WorkedDay> = (17..=22).map(|d| day(8, d, 480)).collect();
        assert_eq!(monthly_minutes(&six_days, 2026, 8, standard()), 8 * 60);
    }

    #[test]
    fn the_larger_reading_wins_rather_than_the_sum() {
        // 12時間を4日。日ごと: 4時間×4 = 16時間。週: 48時間 − 40 = 8時間。
        // 足すと24時間になるが、同じ時間を二度数えている。
        let heavy: Vec<WorkedDay> = (17..=20).map(|d| day(8, d, 720)).collect();
        assert_eq!(monthly_minutes(&heavy, 2026, 8, standard()), 16 * 60);
    }

    #[test]
    fn days_outside_the_month_are_left_out() {
        let across = vec![day(7, 31, 720), day(8, 3, 480)];
        // 7月分は数えない。
        assert_eq!(monthly_minutes(&across, 2026, 8, standard()), 0);
    }

    #[test]
    fn a_week_straddling_two_months_contributes_only_its_days_inside() {
        // 2026-08-31 は月曜。9月へ続く週だが、8月の集計に入るのは31日だけ。
        let straddling = vec![day(8, 31, 720), day(9, 1, 720)];
        // 8月：日ごと4時間、週は12時間で40に届かない → 4時間。
        assert_eq!(monthly_minutes(&straddling, 2026, 8, standard()), 4 * 60);
    }

    #[test]
    fn a_threshold_is_announced_once() {
        // 31時間。30を超えたので知らせる。
        assert_eq!(newly_crossed(31 * 60, &[]), vec![30]);
        // 既に知らせていれば、二度は言わない。
        assert!(newly_crossed(31 * 60, &[30]).is_empty());
    }

    #[test]
    fn passing_several_at_once_reads_in_order() {
        assert_eq!(newly_crossed(46 * 60, &[]), vec![30, 40, 45]);
        assert_eq!(newly_crossed(46 * 60, &[30, 40]), vec![45]);
    }

    #[test]
    fn a_threshold_exactly_reached_is_not_yet_crossed() {
        // 30時間ちょうどは「超えた」ではない。
        assert!(newly_crossed(30 * 60, &[]).is_empty());
        assert_eq!(newly_crossed(30 * 60 + 1, &[]), vec![30]);
    }

    #[test]
    fn the_wording_says_whether_the_agreement_allows_it() {
        // 数字だけでは、協定違反にあたるのかが読めない。
        assert!(threshold_message(45, false).contains("特別条項が締結されていません"));
        assert!(!threshold_message(45, true).contains("特別条項"));
        // 80時間は締結の有無によらず重く扱う。
        assert!(threshold_message(80, true).contains("ただちに"));
        assert!(threshold_message(80, false).contains("ただちに"));
    }
}

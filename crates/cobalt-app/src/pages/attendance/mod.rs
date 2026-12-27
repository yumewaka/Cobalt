//! 勤怠管理（S-18）.
//!
//! The screen shows **which organization's agreement is being applied**, at the
//! top, always. The overtime figures mean nothing without it, and a person who
//! cannot explain why their ceiling is 45 hours cannot act on it.
//!
//! When the principal affiliation is undecided the month is not drawn at all —
//! choosing comes first (`design/09_runtime_spec.md` §12.1).

mod day;

use leptos::prelude::*;

use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::server_fns::attendance::{get_attendance_month, set_principal_affiliation};

use day::DayForm;

/// S-18.
#[component]
pub fn AttendanceScreen() -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let today = chrono::Utc::now().date_naive();
    let year = RwSignal::new(chrono::Datelike::year(&today));
    let month = RwSignal::new(chrono::Datelike::month(&today));
    let opened = RwSignal::new(None::<String>);
    let revision = RwSignal::new(0_u32);

    let attendance = Resource::new(
        move || (year.get(), month.get(), revision.get()),
        move |(year, month, _)| async move { get_attendance_month(String::new(), year, month).await },
    );

    let step = move |forward: bool| {
        let (mut y, mut m) = (year.get_untracked(), month.get_untracked());
        if forward {
            if m == 12 {
                y += 1;
                m = 1;
            } else {
                m += 1;
            }
        } else if m == 1 {
            y -= 1;
            m = 12;
        } else {
            m -= 1;
        }
        opened.set(None);
        year.set(y);
        month.set(m);
    };

    let choose = move |organization: String| {
        leptos::task::spawn_local(async move {
            match set_principal_affiliation(organization).await {
                Ok(()) => revision.update(|value| *value += 1),
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <div class="split-pane">
            <nav class="pane-list">
                <div class="dialog-actions">
                    <button class="btn btn-secondary btn-small" on:click=move |_| step(false)>"◀"</button>
                    <span>{move || format!("{}年{}月", year.get(), month.get())}</span>
                    <button class="btn btn-secondary btn-small" on:click=move |_| step(true)>"▶"</button>
                </div>

                <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
                    {move || attendance.get().map(|loaded| match loaded {
                        Err(failure) => view! {
                            <p class="alert alert-error">{readable(&failure)}</p>
                        }.into_any(),
                        Ok(view) if !view.needs_choice.is_empty() => view! {
                            <p class="alert alert-warning">
                                "主たる所属の組織を選んでください。残業の基準がこの組織の\
                                 36協定で決まります。"
                            </p>
                            <ul class="plain-list">
                                {view.needs_choice.into_iter().map(|(id, name)| {
                                    view! {
                                        <li>
                                            <button
                                                class="btn btn-primary btn-small"
                                                on:click=move |_| choose(id.clone())
                                            >{name}</button>
                                        </li>
                                    }
                                }).collect_view()}
                            </ul>
                        }.into_any(),
                        Ok(view) => view! {
                            // 月ぜんたいの数字。器にまとめて、枠線から離す。
                            <div class="pane-section">
                                // 基準がどの組織かを必ず出す。数字だけでは説明できない。
                                <p class="muted">
                                    "基準：" {view.organization.clone()} "（主たる所属）"
                                </p>
                                <p>
                                    "合計 " {duration(view.worked_minutes)}
                                    "　残業 " {duration(view.overtime_minutes)}
                                </p>
                                // 閾値の目安（C-18-04）は**メーター**で出す。数字の
                                // 列だけでは何の値か分からなかった（実機 2026-12-25：
                                // 「30時間 40時間 45時間 80時間」が説明なしに並んだ）。
                                <p class="caption">"残業の目安（36協定・月）"</p>
                                <ul class="plain-list threshold-list">
                                    {view.thresholds.iter().map(|mark| {
                                        let passed = mark.passed;
                                        view! {
                                            <li class:overdue=passed>
                                                <span class="threshold-label">
                                                    {mark.hours} "時間"
                                                </span>
                                                <meter
                                                    class="threshold-meter"
                                                    min="0"
                                                    max=(mark.hours * 60).to_string()
                                                    value=view.overtime_minutes.to_string()
                                                    aria-label=format!(
                                                        "残業 {} に対する現在地",
                                                        duration(mark.hours * 60),
                                                    )
                                                ></meter>
                                                {passed.then_some("⚠ 超過")}
                                            </li>
                                        }
                                    }).collect_view()}
                                </ul>
                            </div>
                            // **カレンダーで選ばせる。** 縦一列に並べると
                            // 月末を選ぶのに目で追う距離が長く、日付の横に
                            // 時間まで置くと日付が読めない。時間はその日を
                            // 開いた先にある（実機確認 2026-09-05）。
                            <div class="calendar-grid">
                                {["日", "月", "火", "水", "木", "金", "土"]
                                    .into_iter()
                                    .map(|name| view! {
                                        <div class="calendar-heading">{name}</div>
                                    })
                                    .collect_view()}
                                // 1日の曜日まで空ける。
                                {(0..first_weekday(&view.days))
                                    .map(|_| view! { <div class="calendar-gap"></div> })
                                    .collect_view()}
                                {view.days.into_iter().map(|entry| {
                                    let chosen = entry.work_date.clone();
                                    let here = entry.work_date.clone();
                                    let day = day_of(&entry.work_date);
                                    let blank = entry.started_at.is_empty() && !entry.on_leave;
                                    let mark = if entry.on_leave {
                                        "休"
                                    } else if blank {
                                        ""
                                    } else if entry.fixed {
                                        "✓"
                                    } else {
                                        "✎"
                                    };
                                    view! {
                                        <button
                                            class="calendar-day"
                                            class:blank=blank
                                            class:settled=entry.fixed
                                            class:selected=move || {
                                                opened.get().as_deref() == Some(here.as_str())
                                            }
                                            on:click=move |_| opened.set(Some(chosen.clone()))
                                        >
                                            {day}
                                            <span class="calendar-mark">{mark}</span>
                                        </button>
                                    }
                                }).collect_view()}
                            </div>
                        }.into_any(),
                    })}
                </Suspense>
            </nav>

            <section class="pane-main">
                <Show
                    when=move || opened.get().is_some()
                    fallback=|| view! { <p class="muted">"日付を選んでください"</p> }
                >
                    <DayForm
                        work_date=opened.get().unwrap_or_default()
                        on_saved=Callback::new(move |()| revision.update(|value| *value += 1))
                    />
                </Show>
            </section>
        </div>
    }
}

/// The weekday the month starts on, as a count of empty cells before it.
///
/// Sunday is the first column, matching the headings.
fn first_weekday(days: &[crate::server_fns::views::AttendanceDayView]) -> u32 {
    use chrono::Datelike;

    days.first()
        .and_then(|entry| chrono::NaiveDate::parse_from_str(&entry.work_date, "%Y-%m-%d").ok())
        .map_or(0, |date| date.weekday().num_days_from_sunday())
}

/// The day of the month, for the face of a calendar cell.
fn day_of(work_date: &str) -> String {
    work_date
        .rsplit('-')
        .next()
        .map(|day| day.trim_start_matches('0').to_string())
        .unwrap_or_default()
}

/// 分を「9:15」の形にする。分のままでは長さが読めない。
#[must_use]
pub fn duration(minutes: u32) -> String {
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::duration;

    #[test]
    fn a_length_reads_as_hours_and_minutes() {
        assert_eq!(duration(555), "9:15");
        assert_eq!(duration(480), "8:00");
        assert_eq!(duration(0), "0:00");
        // 1桁の分は0で埋める。「9:5」は9時5分に読めてしまう。
        assert_eq!(duration(545), "9:05");
    }

    #[test]
    fn a_long_month_keeps_counting_past_a_day() {
        assert_eq!(duration(10_110), "168:30");
    }
}

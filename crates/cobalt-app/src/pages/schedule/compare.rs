//! メンバーの予定比較（S-09-3）.
//!
//! One row per person, showing only when they are busy. What they are doing
//! never reaches this view — finding a free hour does not require knowing
//! anyone's business, and the server sends only the spans.

use chrono::{DateTime, Duration, Utc};
use leptos::prelude::*;

use crate::components::{ErrorState, ListSkeleton};
use crate::pages::admin::readable;
use crate::pages::schedule::calendar::fraction_in_column;
use crate::pages::schedule::grid::{clock, place_on, time_at};
use crate::pages::schedule::{use_schedule_state, Editing};
use crate::server_fns::schedule::compare_availability;
use crate::server_fns::views::AvailabilityRow;

/// The comparison pane.
#[component]
pub fn ComparePane() -> impl IntoView {
    let schedule = use_schedule_state();

    let rows = Resource::new(
        move || {
            let (from, to) = schedule.window();
            let subjects: Vec<String> = schedule
                .overlaid
                .get()
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            (
                from.to_rfc3339(),
                to.to_rfc3339(),
                subjects.join(","),
                schedule.revision.get(),
            )
        },
        |(from, to, subjects, _)| async move { compare_availability(from, to, subjects).await },
    );

    view! {
        <header class="main-header">
            <h2>"メンバーの予定"</h2>
            <button
                class="btn btn-text"
                title="閉じる"
                on:click=move |_| schedule.comparing.set(false)
            >
                "✕"
            </button>
        </header>

        <Suspense fallback=|| view! { <ListSkeleton rows=5 /> }>
            {move || rows.get().map(|__loaded| {
                match __loaded {
                    Ok(found) => view! { <Rows rows=found /> }.into_any(),
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// One row per person, over the days of the window.
#[component]
fn Rows(rows: Vec<AvailabilityRow>) -> impl IntoView {
    let schedule = use_schedule_state();
    let (from, to) = schedule.window_untracked();
    let days = crate::pages::schedule::grid::days_between(from, to);
    let everyone: Vec<String> = rows.iter().map(|row| row.user_id.clone()).collect();
    let held = StoredValue::new(everyone);

    view! {
        <p class="caption">
            "空いている時間をクリックすると、その時間帯で予定を作れます。"
        </p>
        <div class="availability">
            {rows
                .into_iter()
                .map(|row| {
                    view! {
                        <div class="availability-row">
                            <div class="availability-name">{row.name.clone()}</div>
                            <div class="availability-days">
                                {days
                                    .clone()
                                    .into_iter()
                                    .map(|day| {
                                        let busy: Vec<(f32, f32)> = row
                                            .busy
                                            .iter()
                                            .filter_map(|span| {
                                                let start = parse(&span.start_at)?;
                                                let end = parse(&span.end_at)?;
                                                let placed = place_on(day, start, end)?;
                                                Some((placed.top, placed.height))
                                            })
                                            .collect();
                                        view! {
                                            <div
                                                class="availability-day"
                                                title=crate::pages::schedule::grid::day_label(day)
                                                // E-09-15: 空きを押すとその時間帯で作る。
                                                // 比較で選んでいた相手をそのまま参加者にする。
                                                on:click=move |event| {
                                                    let start = match fraction_in_column(&event) {
                                                        Some(fraction) => time_at(day, fraction),
                                                        None => day + Duration::hours(10),
                                                    };
                                                    schedule.comparing.set(false);
                                                    schedule
                                                        .editing
                                                        .set(
                                                            Some(Editing::New {
                                                                start_at: start,
                                                                end_at: start + Duration::hours(1),
                                                                participants: held.get_value(),
                                                            }),
                                                        );
                                                }
                                            >
                                                {busy
                                                    .into_iter()
                                                    .map(|(top, height)| {
                                                        let style = format!(
                                                            "top:{:.4}%;height:{:.4}%",
                                                            top * 100.0,
                                                            height * 100.0,
                                                        );
                                                        view! { <span class="busy" style=style></span> }
                                                    })
                                                    .collect_view()}
                                            </div>
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        </div>
                    }
                })
                .collect_view()}
        </div>
        <p class="caption">
            {format!("{} 〜 {}", clock(from), clock(to))}
        </p>
    }
}

/// Read a timestamp the server sent.
fn parse(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

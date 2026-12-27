//! カレンダー（S-09-1）.
//!
//! Pane 2 lists whose calendars are overlaid; pane 3 is the grid, or the form
//! or the comparison in its place.

use leptos::prelude::*;

use crate::components::{
    ErrorState, ListSkeleton, MemberPicker, Modal, PickerScope, Selection, Toasts,
};
use crate::pages::admin::readable;
use crate::pages::schedule::compare::ComparePane;
use crate::pages::schedule::form::EventForm;
use crate::pages::schedule::grid::{clock, day_label, days_between, place_on, time_at};
use crate::pages::schedule::{use_schedule_state, CalendarView, Editing};
use crate::server_fns::schedule::{get_calendar, move_event};
use crate::server_fns::views::{CalendarBlock, PrincipalKind};

use chrono::{DateTime, Duration, Utc};

/// S-09.
#[component]
pub fn SchedulePage() -> impl IntoView {
    let schedule = use_schedule_state();
    let picking = RwSignal::new(false);

    // 週の始まりは利用者の表示設定（S-13-5 C-13-16）。読めたら合わせ、錨も
    // その週の頭へ揃え直す。Effect はブラウザでしか走らないので、サーバの
    // 描画は月曜始まりのまま——水和の直後に1度だけ描き直る。
    let user = crate::shell::use_current_user();
    Effect::new(move |_| {
        let Some(Ok(Some(current))) = user.get() else {
            return;
        };
        if schedule.week_start.get_untracked() == current.week_start {
            return;
        }
        schedule.week_start.set(current.week_start);
        let view = schedule.view.get_untracked();
        schedule
            .anchor
            .update(|at| *at = crate::pages::schedule::align(*at, view, current.week_start));
    });

    view! {
        <aside class="pane-list">
            <MemberList picking=picking />
        </aside>
        <main class="pane-main">
            {move || {
                if schedule.comparing.get() {
                    return view! { <ComparePane /> }.into_any();
                }
                match schedule.editing.get() {
                    Some(editing) => view! { <EventForm opened_for=editing /> }.into_any(),
                    None => view! { <CalendarPane /> }.into_any(),
                }
            }}
        </main>

        // 重ねる相手は自組織のみ（E-09-12）。
        <Show when=move || picking.get()>
            <MemberPicker
                title="カレンダーに重ねる相手を選択"
                kinds=vec![PrincipalKind::User]
                scope=PickerScope::Own { allow_cross: false }
                on_cancel=Callback::new(move |()| picking.set(false))
                on_confirm=Callback::new(move |chosen: Vec<Selection>| {
                    schedule
                        .overlaid
                        .update(|held| {
                            for selection in chosen {
                                if !held.iter().any(|(id, _)| *id == selection.id) {
                                    held.push((selection.id, selection.name));
                                }
                            }
                        });
                    picking.set(false);
                })
            />
        </Show>
    }
}

/// Whose calendars are drawn (C-09-05, C-09-06).
#[component]
fn MemberList(picking: RwSignal<bool>) -> impl IntoView {
    let schedule = use_schedule_state();
    view! {
        <div class="pane-header">
            <h2 class="section-heading">"表示中"</h2>
        </div>
        <ul class="plain-list">
            <li class="member-row">
                <label class="field-check">
                    <input type="checkbox" checked disabled />
                    " 自分"
                </label>
            </li>
            {move || {
                schedule
                    .overlaid
                    .get()
                    .into_iter()
                    .map(|(id, name)| {
                        let for_toggle = id.clone();
                        let for_remove = id.clone();
                        let shown = {
                            let id = id.clone();
                            move || !schedule.hidden.get().contains(&id)
                        };
                        view! {
                            <li class="member-row">
                                <label class="field-check">
                                    <input
                                        type="checkbox"
                                        prop:checked=shown
                                        on:change=move |_| {
                                            // 外しても覚えておく（E-09-13）。
                                            let id = for_toggle.clone();
                                            schedule
                                                .hidden
                                                .update(|held| {
                                                    if let Some(at)
                                                        = held.iter().position(|kept| *kept == id)
                                                    {
                                                        held.remove(at);
                                                    } else {
                                                        held.push(id.clone());
                                                    }
                                                })
                                        }
                                    />
                                    " " {name.clone()}
                                </label>
                                <button
                                    class="btn btn-text"
                                    title="外す"
                                    on:click=move |_| {
                                        let id = for_remove.clone();
                                        schedule
                                            .overlaid
                                            .update(|held| held.retain(|(kept, _)| *kept != id));
                                    }
                                >
                                    "✕"
                                </button>
                            </li>
                        }
                    })
                    .collect_view()
            }}
        </ul>
        <div class="pane-footer">
            <button class="btn btn-secondary" on:click=move |_| picking.set(true)>
                "＋ 表示追加"
            </button>
            <button class="btn btn-secondary" on:click=move |_| schedule.comparing.set(true)>
                "👥 比較"
            </button>
        </div>
    }
}

/// The grid itself.
#[component]
fn CalendarPane() -> impl IntoView {
    let schedule = use_schedule_state();

    let blocks = Resource::new(
        move || {
            let (from, to) = schedule.window();
            let shown: Vec<String> = schedule
                .overlaid
                .get()
                .into_iter()
                .map(|(id, _)| id)
                .filter(|id| !schedule.hidden.get().contains(id))
                .collect();
            (
                from.to_rfc3339(),
                to.to_rfc3339(),
                shown.join(","),
                schedule.revision.get(),
            )
        },
        |(from, to, subjects, _)| async move { get_calendar(from, to, subjects).await },
    );

    view! {
        <header class="main-header">
            <button class="btn btn-text" title="前へ" on:click=move |_| schedule.shift(false)>
                "◀"
            </button>
            <h2>{move || heading(schedule.window().0, schedule.view.get())}</h2>
            <button class="btn btn-text" title="次へ" on:click=move |_| schedule.shift(true)>
                "▶"
            </button>
            <button
                class="btn btn-text"
                on:click=move |_| {
                    schedule
                        .anchor
                        .set(
                            crate::pages::schedule::align(
                                Utc::now(),
                                schedule.view.get_untracked(),
                                schedule.week_start.get_untracked(),
                            ),
                        )
                }
            >
                "今日"
            </button>
            <div class="view-tabs">
                {[CalendarView::Month, CalendarView::Week, CalendarView::Day]
                    .into_iter()
                    .map(|view| {
                        view! {
                            <button
                                class="btn btn-text"
                                class:selected=move || schedule.view.get() == view
                                on:click=move |_| {
                                    schedule.view.set(view);
                                    schedule
                                        .anchor
                                        .update(|at| {
                                            *at = crate::pages::schedule::align(
                                                *at,
                                                view,
                                                schedule.week_start.get_untracked(),
                                            )
                                        });
                                }
                            >
                                {view.label()}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <button
                class="btn btn-primary"
                on:click=move |_| {
                    // 既定は翌営業時間帯の1時間。空き枠クリックはその枠を使う。
                    let start = schedule.window().0 + Duration::hours(10);
                    schedule
                        .editing
                        .set(
                            Some(Editing::New {
                                start_at: start,
                                end_at: start + Duration::hours(1),
                                participants: Vec::new(),
                            }),
                        )
                }
            >
                "＋ 予定"
            </button>
        </header>

        <Suspense fallback=|| view! { <ListSkeleton rows=8 /> }>
            {move || blocks.get().map(|__loaded| {
                match __loaded {
                    Ok(found) => view! { <Grid blocks=found /> }.into_any(),
                    Err(error) => view! { <ErrorState message=readable(&error) /> }.into_any(),
                }
            })}
        </Suspense>
    }
}

/// The columns and the blocks on them.
#[component]
fn Grid(blocks: Vec<CalendarBlock>) -> impl IntoView {
    let schedule = use_schedule_state();
    let (from, to) = schedule.window_untracked();
    let columns = days_between(from, to);
    let held = StoredValue::new(blocks);
    let empty = held.get_value().is_empty();
    // 月の枡は1時間ぶんが数ピクセルにしかならないので、時刻の位置に置くのを
    // やめて上から順に積む。ブロック自身が開始時刻を出すので、時間帯は読める。
    let stacked = schedule.view.get_untracked() == CalendarView::Month;
    // 掴んでいるブロックと、離した先で尋ねる内容（E-09-04）。
    let dragging: RwSignal<Option<Dragging>> = RwSignal::new(None);
    let asking: RwSignal<Option<Proposal>> = RwSignal::new(None);

    view! {
        <div class="calendar" class:calendar-month=move || schedule.view.get() == CalendarView::Month>
            // 時刻の目盛り。月表示には時間の軸が無いので出さない。
            <Show when=move || !stacked>
                <div class="calendar-hours">
                    <div class="calendar-day-head"></div>
                    <div class="calendar-hours-body">
                        {(0_u8..24)
                            .map(|hour| {
                                let style = format!("top:{:.4}%", f32::from(hour) / 24.0 * 100.0);
                                view! {
                                    <span class="calendar-hour" style=style>
                                        {format!("{hour}:00")}
                                    </span>
                                }
                            })
                            .collect_view()}
                    </div>
                </div>
            </Show>
            {columns
                .into_iter()
                .map(|day| {
                    let mut placed: Vec<(CalendarBlock, f32, f32)> = held
                        .get_value()
                        .into_iter()
                        .filter_map(|block| {
                            let start = parse(&block.start_at)?;
                            let end = parse(&block.end_at)?;
                            let placement = place_on(day, start, end)?;
                            Some((block, placement.top, placement.height))
                        })
                        .collect();
                    // 積む表示では並び順がそのまま時間順になる。
                    placed.sort_by(|left, right| left.1.total_cmp(&right.1));

                    view! {
                        <div class="calendar-day">
                            <div class="calendar-day-head">{day_label(day)}</div>
                            <div
                                class="calendar-day-body"
                                // 空き枠クリックは、押した高さの時間帯から作る（E-09-01）。
                                on:click=move |event| {
                                    // 月の枡には時間の軸が無いので、そこは既定の10時から。
                                    let start = match fraction_in_column(&event) {
                                        Some(fraction) if !stacked => time_at(day, fraction),
                                        _ => day + Duration::hours(10),
                                    };
                                    schedule
                                        .editing
                                        .set(
                                            Some(Editing::New {
                                                start_at: start,
                                                end_at: start + Duration::hours(1),
                                                participants: Vec::new(),
                                            }),
                                        )
                                }
                                // 既定の動作を止めない限り、そもそも落とせない。
                                on:dragover=move |event| {
                                    if dragging.get_untracked().is_some() {
                                        event.prevent_default();
                                    }
                                }
                                on:drop=move |event| {
                                    event.prevent_default();
                                    let Some(held) = dragging.get_untracked() else {
                                        return;
                                    };
                                    dragging.set(None);
                                    let Some(fraction) = fraction_in_column(&event) else {
                                        return;
                                    };
                                    if let Some(proposal) = held.dropped_at(day, fraction) {
                                        asking.set(Some(proposal));
                                    }
                                }
                            >
                                {placed
                                    .into_iter()
                                    .map(|(block, top, height)| {
                                        view! {
                                            <EventBlock
                                                block=block
                                                top=top
                                                height=height
                                                stacked=stacked
                                                dragging=dragging
                                            />
                                        }
                                    })
                                    .collect_view()}
                            </div>
                        </div>
                    }
                })
                .collect_view()}
        </div>
        <Show when=move || empty>
            <p class="calendar-empty muted">"この期間に予定はありません"</p>
        </Show>
        <MoveDialog asking=asking />
    }
}

/// A block being dragged, and which of its edges is being moved (E-09-04).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Dragging {
    event_id: String,
    occurrence_start: String,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
    repeating: bool,
    /// Set when the bottom edge was taken, so only the length changes.
    resizing: bool,
}

impl Dragging {
    /// What the drop is asking for, or `None` when it asks for nothing.
    ///
    /// A resize that would end at or before the start is refused rather than
    /// clamped: there is no sensible length to guess, and an event of no
    /// duration is not what the hand meant.
    fn dropped_at(&self, day: DateTime<Utc>, fraction: f32) -> Option<Proposal> {
        let (start_at, end_at) = if self.resizing {
            let end = time_at(day, fraction);
            if end <= self.start_at {
                return None;
            }
            (self.start_at, end)
        } else {
            let start = time_at(day, fraction);
            (start, start + (self.end_at - self.start_at))
        };
        if start_at == self.start_at && end_at == self.end_at {
            return None;
        }
        Some(Proposal {
            event_id: self.event_id.clone(),
            occurrence_start: self.occurrence_start.clone(),
            start_at,
            end_at,
            repeating: self.repeating,
        })
    }
}

/// The change a drop is proposing, held until it is confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Proposal {
    event_id: String,
    occurrence_start: String,
    start_at: DateTime<Utc>,
    end_at: DateTime<Utc>,
    repeating: bool,
}

/// Ask before moving, and ask how far when the event repeats
/// (E-09-04 「確認の後に保存する」・E-09-10).
#[component]
fn MoveDialog(asking: RwSignal<Option<Proposal>>) -> impl IntoView {
    let schedule = use_schedule_state();
    let toasts = expect_context::<Toasts>();
    let error = RwSignal::new(None::<String>);

    let apply = move |scope: &'static str| {
        let Some(proposal) = asking.get_untracked() else {
            return;
        };
        error.set(None);
        leptos::task::spawn_local(async move {
            let outcome = move_event(
                proposal.event_id,
                proposal.occurrence_start,
                scope.to_string(),
                proposal.start_at.to_rfc3339(),
                proposal.end_at.to_rfc3339(),
            )
            .await;
            match outcome {
                Ok(()) => {
                    toasts.success(cobalt_core::messages::SAVED);
                    asking.set(None);
                    schedule.refresh();
                }
                Err(failure) => error.set(Some(readable(&failure))),
            }
        });
    };

    view! {
        <Show when=move || asking.get().is_some()>
            <Modal title="予定を移動します" on_close=Callback::new(move |()| asking.set(None))>
                <p>
                    {move || {
                        asking
                            .get()
                            .map(|proposal| {
                                format!(
                                    "{} 〜 {} に変更します。",
                                    span_label(proposal.start_at),
                                    clock(proposal.end_at),
                                )
                            })
                    }}
                </p>
                <Show when=move || error.get().is_some()>
                    <p class="alert alert-error">{move || error.get()}</p>
                </Show>
                <div class="dialog-actions">
                    <Show
                        when=move || asking.get().is_some_and(|proposal| proposal.repeating)
                        fallback=move || {
                            view! {
                                <button class="btn btn-secondary" on:click=move |_| asking.set(None)>
                                    "キャンセル"
                                </button>
                                <button class="btn btn-primary" on:click=move |_| apply("all")>
                                    "移動する"
                                </button>
                            }
                        }
                    >
                        {["this", "following", "all"]
                            .into_iter()
                            .map(|scope| {
                                let label = match scope {
                                    "this" => "この回のみ",
                                    "following" => "この回以降すべて",
                                    _ => "すべて",
                                };
                                view! {
                                    <button
                                        class="btn btn-secondary"
                                        on:click=move |_| apply(scope)
                                    >
                                        {label}
                                    </button>
                                }
                            })
                            .collect_view()}
                    </Show>
                </div>
            </Modal>
        </Show>
    }
}

/// 「8月10日 10:00」 — enough to see what the drop chose.
fn span_label(at: DateTime<Utc>) -> String {
    use chrono::Datelike;
    format!("{}月{}日 {}", at.month(), at.day(), clock(at))
}

/// One block drawn on a day column.
///
/// `stacked` is the month view, where the blocks flow from the top of the cell
/// instead of sitting at their hour.
#[component]
fn EventBlock(
    block: CalendarBlock,
    top: f32,
    height: f32,
    stacked: bool,
    dragging: RwSignal<Option<Dragging>>,
) -> impl IntoView {
    let schedule = use_schedule_state();
    let openable = block.openable;
    let event_id = StoredValue::new(block.event_id.clone());
    let occurrence = StoredValue::new(block.occurrence_start.clone());
    let style =
        (!stacked).then(|| format!("top:{:.4}%;height:{:.4}%", top * 100.0, height * 100.0));
    // 「予定あり」しか見えない相手には、件名の入る場所そのものが無い。
    let label = block
        .title
        .clone()
        .unwrap_or_else(|| "予定あり".to_string());
    let start = parse(&block.start_at);

    // 動かせるのは自分の予定だけ。月表示には時間の軸が無いので掴ませない。
    let period = start.zip(parse(&block.end_at));
    let movable = block.editable && !stacked && period.is_some();
    let repeating = block.repeating;
    let grab = move |resizing: bool| {
        let Some((start_at, end_at)) = period else {
            return;
        };
        dragging.set(Some(Dragging {
            event_id: event_id.get_value(),
            occurrence_start: occurrence.get_value(),
            start_at,
            end_at,
            repeating,
            resizing,
        }));
    };

    view! {
        <button
            class="calendar-block"
            class:busy-only=!openable
            class:has-meeting=block.has_meeting
            class:stacked=stacked
            class:movable=movable
            style=style
            prop:disabled=!openable
            prop:draggable=movable
            on:dragstart=move |_| grab(false)
            on:dragend=move |_| dragging.set(None)
            on:click=move |event| {
                // 枠のクリックが下の「新規作成」に届かないようにする。
                event.stop_propagation();
                if !openable {
                    return;
                }
                schedule
                    .editing
                    .set(
                        Some(Editing::Existing {
                            event_id: event_id.get_value(),
                            occurrence_start: occurrence.get_value(),
                        }),
                    );
            }
        >
            <span class="caption">{start.map(clock).unwrap_or_default()}</span>
            " "
            {label}
            <Show when=move || block.has_meeting>
                <span aria-label="Web会議あり">"🎥"</span>
            </Show>
            // 下端をつまむと長さだけが変わる（E-09-04）。
            <Show when=move || movable>
                <span
                    class="calendar-block-grip"
                    aria-hidden="true"
                    draggable="true"
                    on:dragstart=move |event| {
                        event.stop_propagation();
                        grab(true);
                    }
                    on:dragend=move |_| dragging.set(None)
                ></span>
            </Show>
        </button>
    }
}

/// Where in a day column a pointer landed, as a fraction from its top.
///
/// Measured against the column the handler is on rather than the element under
/// the pointer, so a drop that lands on a block still reads as a time.
#[cfg(feature = "hydrate")]
pub(super) fn fraction_in_column(event: &web_sys::MouseEvent) -> Option<f32> {
    use wasm_bindgen::JsCast;

    let column = event
        .current_target()?
        .dyn_into::<web_sys::HtmlElement>()
        .ok()?;
    let bounds = column.get_bounding_client_rect();
    let height = bounds.height();
    if height <= 0.0 {
        return None;
    }
    Some(((f64::from(event.client_y()) - bounds.top()) / height) as f32)
}

/// On the server there is no pointer to read.
#[cfg(not(feature = "hydrate"))]
pub(super) fn fraction_in_column(_event: &web_sys::MouseEvent) -> Option<f32> {
    None
}

/// Read a timestamp the server sent.
fn parse(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|at| at.with_timezone(&Utc))
}

/// What the header says for the span being shown.
fn heading(from: DateTime<Utc>, view: CalendarView) -> String {
    use chrono::Datelike;
    match view {
        CalendarView::Day => format!("{}年{}月{}日", from.year(), from.month(), from.day()),
        CalendarView::Week => {
            let to = from + Duration::days(6);
            format!(
                "{}年{}月 {}日〜{}日",
                from.year(),
                from.month(),
                from.day(),
                to.day()
            )
        }
        CalendarView::Month => format!("{}年{}月", from.year(), from.month()),
    }
}

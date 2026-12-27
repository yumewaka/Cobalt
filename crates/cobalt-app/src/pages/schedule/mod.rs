//! スケジュール（S-09）.
//!
//! Three views over one screen: the calendar (S-09-1), the detail and edit
//! form (S-09-2), and the availability comparison (S-09-3).
//!
//! The window the calendar is showing is the one piece of state everything
//! else follows: moving through the weeks re-reads the events, and creating
//! one puts it back on the same grid.

mod calendar;
mod compare;
mod form;
mod grid;

pub use calendar::SchedulePage;

use chrono::{DateTime, Datelike, Duration, TimeZone, Utc};
use cobalt_core::models::notification::WeekStart;
use leptos::prelude::*;

/// Which span the calendar draws (C-09-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarView {
    Month,
    /// The default (C-09-02).
    Week,
    Day,
}

impl CalendarView {
    /// The wire word, for the toggle.
    pub fn word(self) -> &'static str {
        match self {
            Self::Month => "month",
            Self::Week => "week",
            Self::Day => "day",
        }
    }

    /// What the tab says.
    pub fn label(self) -> &'static str {
        match self {
            Self::Month => "月",
            Self::Week => "週",
            Self::Day => "日",
        }
    }
}

/// What the form was opened for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Editing {
    /// A new event, starting from the slot that was clicked (E-09-01).
    New {
        start_at: DateTime<Utc>,
        end_at: DateTime<Utc>,
        /// Pre-filled when the comparison view sent us here (E-09-15).
        participants: Vec<String>,
    },
    /// An existing one, at a particular occurrence (E-09-02).
    Existing {
        event_id: String,
        occurrence_start: String,
    },
}

/// What the panes of the schedule screen share.
#[derive(Debug, Clone, Copy)]
pub struct ScheduleState {
    /// The first day of the span being drawn, at midnight UTC.
    pub anchor: RwSignal<DateTime<Utc>>,
    pub view: RwSignal<CalendarView>,
    /// The first column of a week (C-13-16). Monday until the signed-in
    /// user's display setting has been read (`calendar.rs`).
    pub week_start: RwSignal<WeekStart>,
    /// The colleagues whose calendars are overlaid (C-09-05), as user ids.
    pub overlaid: RwSignal<Vec<(String, String)>>,
    /// Which of them are ticked. Unticking hides without forgetting (E-09-13).
    pub hidden: RwSignal<Vec<String>>,
    pub editing: RwSignal<Option<Editing>>,
    /// Set while the comparison view is open (S-09-3).
    pub comparing: RwSignal<bool>,
    /// Bumped when anything was saved or deleted.
    pub revision: RwSignal<u32>,
}

impl ScheduleState {
    /// Note that the calendar is worth re-reading.
    pub fn refresh(&self) {
        self.revision.update(|value| *value += 1);
    }

    /// The span currently drawn, as the server wants it.
    pub fn window(&self) -> (DateTime<Utc>, DateTime<Utc>) {
        window_of(self.anchor.get(), self.view.get(), self.week_start.get())
    }

    /// The same span, read without subscribing.
    ///
    /// For code that runs once while a part is built. Such a part is rebuilt
    /// by whatever reads the resource keyed on the window, so subscribing
    /// here would only add a warning about reading outside a tracking
    /// context (seen on every load of S-09, 2026-12-25).
    pub fn window_untracked(&self) -> (DateTime<Utc>, DateTime<Utc>) {
        window_of(
            self.anchor.get_untracked(),
            self.view.get_untracked(),
            self.week_start.get_untracked(),
        )
    }

    /// Move one span forward or back (C-09-01).
    pub fn shift(&self, forward: bool) {
        let step = match self.view.get_untracked() {
            CalendarView::Month => Duration::days(30),
            CalendarView::Week => Duration::weeks(1),
            CalendarView::Day => Duration::days(1),
        };
        let week_start = self.week_start.get_untracked();
        self.anchor.update(|at| {
            *at = if forward { *at + step } else { *at - step };
            // Keep the anchor on the first day of the span, so the grid does
            // not drift as the weeks are paged through.
            *at = align(*at, CalendarView::Week, week_start);
        });
    }
}

/// The span a view covers, starting from its anchor.
pub fn window_of(
    anchor: DateTime<Utc>,
    view: CalendarView,
    week_start: WeekStart,
) -> (DateTime<Utc>, DateTime<Utc>) {
    let start = align(anchor, view, week_start);
    let end = match view {
        // A month view draws whole weeks, so it reaches six of them.
        CalendarView::Month => start + Duration::weeks(6),
        CalendarView::Week => start + Duration::weeks(1),
        CalendarView::Day => start + Duration::days(1),
    };
    (start, end)
}

/// Move a moment back to the start of the span it belongs to.
pub fn align(at: DateTime<Utc>, view: CalendarView, week_start: WeekStart) -> DateTime<Utc> {
    let midnight = Utc
        .with_ymd_and_hms(at.year(), at.month(), at.day(), 0, 0, 0)
        .single()
        .unwrap_or(at);
    match view {
        CalendarView::Day => midnight,
        // Where a week begins is the display preference of S-13-5; Monday is
        // the default of `design/07_data_model.md` §9.2.
        CalendarView::Week | CalendarView::Month => {
            let into_week = match week_start {
                WeekStart::Monday => midnight.weekday().num_days_from_monday(),
                WeekStart::Sunday => midnight.weekday().num_days_from_sunday(),
            };
            midnight - Duration::days(i64::from(into_week))
        }
    }
}

/// Where the overlay choice is kept between visits (E-09-13).
///
/// The browser holds it rather than the server: which colleagues one has on
/// screen is a display preference, and 07 has nowhere to put it until the
/// display settings (S-13-5) arrive with F-13.
const OVERLAID_KEY: &str = "cobalt.schedule.overlaid";
const HIDDEN_KEY: &str = "cobalt.schedule.hidden";

/// Put the shared state in reach of the panes.
pub fn provide_schedule_state() {
    let overlaid = RwSignal::new(Vec::<(String, String)>::new());
    let hidden = RwSignal::new(Vec::<String>::new());

    // 一本の効果で「読んでから書く」を守る。二本に分けると、保存側が先に
    // 走った回に空を書き戻してしまい、覚えていたはずの選択が消える。
    // 描画の後に載せるのは、サーバ側には無い値だから——最初の描画に
    // 混ぜると hydration が食い違う。
    Effect::new(move |loaded: Option<bool>| {
        if loaded.is_none() {
            let kept = stored::<Vec<(String, String)>>(OVERLAID_KEY);
            let out = stored::<Vec<String>>(HIDDEN_KEY);
            // 差し替える前に購読しておく。以降の変更でここへ戻ってくる。
            let _ = overlaid.get();
            let _ = hidden.get();
            if let Some(kept) = kept {
                overlaid.set(kept);
            }
            if let Some(out) = out {
                hidden.set(out);
            }
            return true;
        }
        remember(OVERLAID_KEY, &overlaid.get());
        remember(HIDDEN_KEY, &hidden.get());
        true
    });

    provide_context(ScheduleState {
        anchor: RwSignal::new(align(Utc::now(), CalendarView::Week, WeekStart::Monday)),
        view: RwSignal::new(CalendarView::Week),
        week_start: RwSignal::new(WeekStart::Monday),
        overlaid,
        hidden,
        editing: RwSignal::new(None),
        comparing: RwSignal::new(false),
        revision: RwSignal::new(0),
    });
}

/// Read a remembered value out of the browser.
#[cfg(feature = "hydrate")]
fn stored<T: serde::de::DeserializeOwned>(key: &str) -> Option<T> {
    let raw = web_sys::window()?
        .local_storage()
        .ok()??
        .get_item(key)
        .ok()??;
    serde_json::from_str(&raw).ok()
}

/// There is nothing to read on the server.
#[cfg(not(feature = "hydrate"))]
fn stored<T: serde::de::DeserializeOwned>(_key: &str) -> Option<T> {
    None
}

/// Keep a value for the next visit. A browser that refuses is not an error.
#[cfg(feature = "hydrate")]
fn remember<T: serde::Serialize>(key: &str, value: &T) {
    let Some(storage) = web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    else {
        return;
    };
    if let Ok(raw) = serde_json::to_string(value) {
        let _ = storage.set_item(key, &raw);
    }
}

/// Nothing to keep on the server.
#[cfg(not(feature = "hydrate"))]
fn remember<T: serde::Serialize>(_key: &str, _value: &T) {}

/// The shared state.
pub fn use_schedule_state() -> ScheduleState {
    expect_context::<ScheduleState>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .expect("timestamp")
            .with_timezone(&Utc)
    }

    #[test]
    fn a_week_begins_on_monday() {
        // 2026-08-06 is a Thursday.
        let aligned = align(
            at("2026-08-06T15:30:00Z"),
            CalendarView::Week,
            WeekStart::Monday,
        );
        assert_eq!(aligned, at("2026-08-03T00:00:00Z"));
    }

    #[test]
    fn a_week_may_begin_on_sunday_instead() {
        // S-13-5 C-13-16. The same Thursday, counted from the Sunday before.
        let aligned = align(
            at("2026-08-06T15:30:00Z"),
            CalendarView::Week,
            WeekStart::Sunday,
        );
        assert_eq!(aligned, at("2026-08-02T00:00:00Z"));
    }

    #[test]
    fn a_day_view_begins_at_midnight() {
        let aligned = align(
            at("2026-08-06T15:30:00Z"),
            CalendarView::Day,
            WeekStart::Monday,
        );
        assert_eq!(aligned, at("2026-08-06T00:00:00Z"));
    }

    #[test]
    fn each_view_covers_its_own_span() {
        let anchor = at("2026-08-06T09:00:00Z");
        let (start, end) = window_of(anchor, CalendarView::Day, WeekStart::Monday);
        assert_eq!(end - start, Duration::days(1));

        let (start, end) = window_of(anchor, CalendarView::Week, WeekStart::Monday);
        assert_eq!(end - start, Duration::weeks(1));
        assert_eq!(start, at("2026-08-03T00:00:00Z"));

        // 月表示は週単位で描くので6週ぶん。どの月も収まる。
        let (start, end) = window_of(anchor, CalendarView::Month, WeekStart::Monday);
        assert_eq!(end - start, Duration::weeks(6));
        assert_eq!(start.weekday().num_days_from_monday(), 0);
    }
}

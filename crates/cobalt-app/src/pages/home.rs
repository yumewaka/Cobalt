//! Home (S-02) — 「自分が今日対応すべきこと」 at a glance.
//!
//! The three cards are fetched independently, so one failure shows inside that
//! card and leaves the rest of the screen working
//! (`design/screen_home.md` §3).

use leptos::prelude::*;

use crate::components::{EmptyState, ErrorState, ListSkeleton};
use crate::server_fns::home::{
    get_home_greeting, get_recent_notifications, get_today_schedule, get_unread_summary, UnreadKind,
};

/// S-02.
#[component]
pub fn HomePage() -> impl IntoView {
    let greeting = Resource::new(|| (), |()| get_home_greeting());

    view! {
        <main class="pane-main">
        <h1 class="pane-title">"ホーム"</h1>

        <Suspense fallback=|| view! { <ListSkeleton rows=2 /> }>
            {move || greeting.get().map(|__loaded| {
                match __loaded {
                    Ok(greeting) => {
                        view! {
                            <section style="margin-bottom: var(--space-lg)">
                                <p>{format!("おはようございます、{}さん", greeting.display_name)}</p>
                                {greeting
                                    .affiliations
                                    .into_iter()
                                    .map(|line| view! { <p class="caption">{line}</p> })
                                    .collect_view()}
                            </section>
                        }
                            .into_any()
                    }
                    Err(_) => view! { <ErrorState /> }.into_any(),
                }
            })}
        </Suspense>

        <div class="card-grid">
            <TodayScheduleCard />
            <UnreadCard />
        </div>
        <div style="margin-top: var(--space-md)">
            <NotificationsCard />
        </div>
        </main>
    }
}

/// C-02-02 — today's appointments, earliest first.
#[component]
fn TodayScheduleCard() -> impl IntoView {
    let events = Resource::new(|| (), |()| get_today_schedule());

    view! {
        <section class="card">
            <h2 class="section-heading">"今日の予定"</h2>
            <Suspense fallback=|| view! { <ListSkeleton rows=3 /> }>
                {move || events.get().map(|__loaded| {
                    match __loaded {
                        Ok(events) if events.is_empty() => {
                            view! { <EmptyState message="今日の予定はありません" /> }.into_any()
                        }
                        Ok(events) => {
                            view! {
                                <ul class="list">
                                    {events
                                        .into_iter()
                                        .map(|event| {
                                            view! {
                                                <li class="list-row">
                                                    <span class="mono">{event.start_label}</span>
                                                    <span>{event.title}</span>
                                                    {event
                                                        .meeting_id
                                                        .map(|id| {
                                                            view! {
                                                                <a
                                                                    class="btn btn-text"
                                                                    href=format!("/meeting/{id}")
                                                                >
                                                                    "参加"
                                                                </a>
                                                            }
                                                        })}
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            }
                                .into_any()
                        }
                        Err(_) => {
                            view! { <ErrorState on_retry=Callback::new(move |()| events.refetch()) /> }
                                .into_any()
                        }
                    }
                })}
            </Suspense>
        </section>
    }
}

/// C-02-03 — unread chat spaces and mail accounts.
#[component]
fn UnreadCard() -> impl IntoView {
    let unread = Resource::new(|| (), |()| get_unread_summary());

    view! {
        <section class="card">
            <h2 class="section-heading">"未読"</h2>
            <Suspense fallback=|| view! { <ListSkeleton rows=3 /> }>
                {move || unread.get().map(|__loaded| {
                    match __loaded {
                        Ok(entries) if entries.is_empty() => {
                            view! { <EmptyState message="未読はありません" /> }.into_any()
                        }
                        Ok(entries) => {
                            view! {
                                <ul class="list">
                                    {entries
                                        .into_iter()
                                        .map(|entry| {
                                            let href = match entry.kind {
                                                UnreadKind::ChatSpace => {
                                                    format!("/chat/{}", entry.target_id)
                                                }
                                                UnreadKind::MailAccount => {
                                                    format!("/mail/{}", entry.target_id)
                                                }
                                            };
                                            view! {
                                                <li>
                                                    <a class="list-row list-row-unread" href=href>
                                                        <span>{entry.label}</span>
                                                        <span class="caption">{entry.count}</span>
                                                    </a>
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            }
                                .into_any()
                        }
                        Err(_) => {
                            view! { <ErrorState on_retry=Callback::new(move |()| unread.refetch()) /> }
                                .into_any()
                        }
                    }
                })}
            </Suspense>
        </section>
    }
}

/// C-02-04 — the newest unread notifications.
#[component]
fn NotificationsCard() -> impl IntoView {
    let notifications = Resource::new(|| (), |()| get_recent_notifications());

    view! {
        <section class="card">
            <h2 class="section-heading">"最近の通知"</h2>
            <Suspense fallback=|| view! { <ListSkeleton rows=3 /> }>
                {move || notifications.get().map(|__loaded| {
                    match __loaded {
                        Ok(entries) if entries.is_empty() => {
                            view! { <EmptyState message="新しい通知はありません" /> }.into_any()
                        }
                        Ok(entries) => {
                            view! {
                                <ul class="list">
                                    {entries
                                        .into_iter()
                                        .map(|entry| {
                                            view! {
                                                <li class="list-row">
                                                    <span>{entry.summary}</span>
                                                    <span class="caption">{entry.occurred_label}</span>
                                                </li>
                                            }
                                        })
                                        .collect_view()}
                                </ul>
                            }
                                .into_any()
                        }
                        Err(_) => {
                            view! {
                                <ErrorState on_retry=Callback::new(move |()| notifications.refetch()) />
                            }
                                .into_any()
                        }
                    }
                })}
            </Suspense>
            <div class="list-footer">
                <a class="btn btn-text" href="/notifications">
                    "すべて見る >"
                </a>
            </div>
        </section>
    }
}

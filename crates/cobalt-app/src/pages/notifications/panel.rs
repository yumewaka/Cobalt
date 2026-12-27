//! 通知パネルと全画面表示（S-12）.

use leptos::prelude::*;

use crate::components::{ErrorState, ListSkeleton, Toasts};
use crate::pages::admin::readable;
use crate::pages::notifications::{how_long_ago, openable, Filter, FILTERS};
use crate::server_fns::notifications::{
    get_notifications, get_unread_count, mark_all_notifications_read, mark_notification_read,
    FULL_PAGE, PANEL_PAGE,
};
use crate::server_fns::views::{NotificationFeed, NotificationRow};

/// The bell in the header, with its badge (E-12-01).
#[component]
pub fn NotificationBell(open: RwSignal<bool>, revision: RwSignal<u32>) -> impl IntoView {
    let unread = Resource::new(
        move || revision.get(),
        |_| async move { get_unread_count().await.unwrap_or(0) },
    );

    view! {
        <button
            class="btn btn-icon bell"
            title="通知"
            aria-label="通知"
            on:click=move |_| open.update(|shown| *shown = !*shown)
        >
            <span aria-hidden="true">"🔔"</span>
            <Transition fallback=|| ()>
                {move || unread.get().map(|__loaded| {
                    let count = __loaded;
                    // 0 のときにバッジそのものを出さない。「0」は情報ではない。
                    (count > 0)
                        .then(|| {
                            let shown = if count > 99 { "99+".to_string() } else { count.to_string() };
                            view! { <span class="bell-badge" aria-label="未読">{shown}</span> }
                        })
                })}
            </Transition>
        </button>
    }
}

/// The list, as a panel under the bell or as a whole screen.
#[component]
pub fn NotificationPanel(
    /// Set when this is the full-screen view (C-12-06).
    #[prop(optional)]
    full: bool,
    revision: RwSignal<u32>,
    /// Called when a row was opened, so the panel can close itself.
    #[prop(optional)]
    on_open: Option<Callback<()>>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let filter = RwSignal::new(Filter::All);
    let page = if full { FULL_PAGE } else { PANEL_PAGE };

    let feed = Resource::new(
        move || (filter.get().word().to_string(), revision.get()),
        move |(word, _)| async move { get_notifications(word, String::new(), page as u32).await },
    );

    let read_all = move |_| {
        let word = filter.get_untracked().word().to_string();
        leptos::task::spawn_local(async move {
            match mark_all_notifications_read(word).await {
                Ok(()) => revision.update(|value| *value += 1),
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <section class=if full { "notification-full" } else { "notification-panel" }>
            <header class="main-header">
                <h2>"通知"</h2>
                <button class="btn btn-text" on:click=read_all>"すべて既読にする"</button>
                <a class="btn btn-icon" href="/account?view=notifications" title="通知設定">
                    <span aria-hidden="true">"⚙"</span>
                </a>
            </header>

            <div class="view-tabs notification-filters">
                {FILTERS
                    .into_iter()
                    .map(|tab| {
                        view! {
                            <button
                                class="btn btn-text"
                                class:selected=move || filter.get() == tab
                                on:click=move |_| filter.set(tab)
                            >
                                {tab.label()}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>

            <Suspense fallback=|| view! { <ListSkeleton rows=5 /> }>
                {move || feed.get().map(|__loaded| {
                    match __loaded {
                        Ok(loaded) => {
                            view! {
                                <Rows
                                    loaded=loaded
                                    empty=filter.get_untracked().empty_message()
                                    revision=revision
                                    on_open=on_open
                                />
                            }
                                .into_any()
                        }
                        Err(_) => {
                            view! {
                                <ErrorState
                                    message="通知を読み込めませんでした"
                                    on_retry=Callback::new(move |()| feed.refetch())
                                />
                            }
                                .into_any()
                        }
                    }
                })}
            </Suspense>

            <Show when=move || !full>
                <div class="pane-footer">
                    <a class="btn btn-text" href="/notifications">"すべて見る >"</a>
                </div>
            </Show>
        </section>
    }
}

/// The rows themselves.
#[component]
fn Rows(
    loaded: NotificationFeed,
    empty: &'static str,
    revision: RwSignal<u32>,
    on_open: Option<Callback<()>>,
) -> impl IntoView {
    let now = chrono::Utc::now();
    if loaded.rows.is_empty() {
        return view! { <p class="muted notification-empty">{empty}</p> }.into_any();
    }
    view! {
        <ul class="plain-list notification-list">
            {loaded
                .rows
                .into_iter()
                .map(|row| {
                    view! { <Row row=row now=now revision=revision on_open=on_open /> }
                })
                .collect_view()}
        </ul>
    }
    .into_any()
}

/// One notification (C-12-02).
#[component]
fn Row(
    row: NotificationRow,
    now: chrono::DateTime<chrono::Utc>,
    revision: RwSignal<u32>,
    on_open: Option<Callback<()>>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let id = StoredValue::new(row.notification_id.clone());
    let link = StoredValue::new(row.link.clone());
    let can_open = openable(&row);
    let when = how_long_ago(&row.occurred_at, now);

    let open = move |_| {
        // 既読は投げるだけで待たない。押した先を開くのを遅らせない。
        let held = id.get_value();
        leptos::task::spawn_local(async move {
            let _ = mark_notification_read(held).await;
            revision.update(|value| *value += 1);
        });
        if let Some(close) = on_open {
            close.run(());
        }
        if can_open {
            let where_to = link.get_value();
            if let Some(window) = web_sys::window() {
                let _ = window.location().set_href(&where_to);
            }
        } else {
            // 発生元が消えていても通知は残す。開けないことだけを伝える（§4）。
            toasts.push(crate::components::ToastKind::Info, "参照先が見つかりません");
        }
    };

    view! {
        <li class="notification-row" class:unread=!row.read>
            <button class="notification-open" on:click=open>
                <span class="notification-mark" aria-hidden="true">
                    {if row.read { " " } else { "●" }}
                </span>
                <span class="notification-icon" aria-hidden="true">{row.icon}</span>
                <span class="notification-summary">{row.summary}</span>
                <span class="notification-when caption muted">{when}</span>
            </button>
        </li>
    }
}

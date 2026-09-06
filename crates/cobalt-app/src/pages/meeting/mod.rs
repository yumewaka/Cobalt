//! Web会議（S-10）.
//!
//! Three screens, and which one shows is decided by what is held rather than
//! by a route: the listing until a meeting is picked, the lobby until a
//! credential is granted, the room once it is. The credential is the pivot —
//! nothing reaches the room without one, and only the server issues them
//! (`design/09_runtime_spec.md` §6.3).
//!
//! Reaching a meeting by its join URL lands in the lobby the same way as
//! picking it from the listing — holding the URL is enough to *ask*, never
//! enough to enter (`design/08_authz.md` §9).

mod bridge;
mod lobby;
mod probe;
mod room;
mod whiteboard;

pub use probe::Route;

use leptos::prelude::*;

use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::server_fns::meetings::{create_meeting, my_meetings};
use crate::server_fns::views::JoinGrantView;

use lobby::Lobby;
use room::Room;

/// S-10.
#[component]
pub fn MeetingScreen() -> impl IntoView {
    let revision = RwSignal::new(0_u32);
    let opened = RwSignal::new(None::<String>);
    // 資格情報が入って初めて会議室へ移る。ロビーは持たない。
    let joined = RwSignal::new(None::<(String, JoinGrantView, bool)>);

    // 参加URLで来た場合は、そのままロビーを開く（E-10-04〜E-10-06）。
    Effect::new(move |started: Option<bool>| {
        if started.is_some() {
            return true;
        }
        if let Some(reference) = reference_in_url() {
            opened.set(Some(reference));
        }
        true
    });

    view! {
        <Show
            when=move || joined.get().is_some()
            fallback=move || {
                view! { <BeforeTheRoom opened=opened joined=joined revision=revision /> }
            }
        >
            {move || joined.get().map(|(name, grant, is_host)| view! {
                <Room
                    title=name
                    grant=grant
                    is_host=is_host
                    on_leave=Callback::new(move |()| {
                        joined.set(None);
                        opened.set(None);
                        revision.update(|value| *value += 1);
                    })
                />
            })}
        </Show>
    }
}

/// 一覧（S-10-1）とロビー（S-10-2）.
#[component]
fn BeforeTheRoom(
    opened: RwSignal<Option<String>>,
    joined: RwSignal<Option<(String, JoinGrantView, bool)>>,
    revision: RwSignal<u32>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let title = RwSignal::new(String::new());
    let creating = RwSignal::new(false);

    let meetings = Resource::new(
        move || revision.get(),
        move |_| async move { my_meetings().await },
    );

    let make = move |_| {
        creating.set(true);
        leptos::task::spawn_local(async move {
            match create_meeting(title.get_untracked()).await {
                Ok(id) => {
                    title.set(String::new());
                    revision.update(|value| *value += 1);
                    opened.set(Some(id));
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
            creating.set(false);
        });
    };

    view! {
        <Show
            when=move || opened.get().is_some()
            fallback=move || {
                view! {
                    <section class="meeting-list">
                        <header class="main-header">
                            <h2>"Web会議"</h2>
                        </header>

                        <div class="field">
                            <label class="field-label" for="meeting-title">"会議名"</label>
                            <input
                                id="meeting-title"
                                class="input"
                                prop:value=move || title.get()
                                on:input=move |event| title.set(event_target_value(&event))
                            />
                        </div>
                        <div class="dialog-actions">
                            <button
                                class="btn btn-primary"
                                prop:disabled=move || creating.get()
                                on:click=make
                            >
                                {move || if creating.get() { "作成中…" } else { "会議を作成" }}
                            </button>
                        </div>

                        <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
                            {move || meetings.get().map(|loaded| match loaded {
                                Err(failure) => view! {
                                    <p class="alert alert-error">{readable(&failure)}</p>
                                }.into_any(),
                                Ok(rows) if rows.is_empty() => view! {
                                    <p class="muted">"会議はまだありません"</p>
                                }.into_any(),
                                // 桁を分ける。並べて書くと会議名と状態が
                                // 地続きに見えて読めない（実機確認 2026-09-05）。
                                Ok(rows) => view! {
                                    <table class="data-table">
                                        <thead>
                                            <tr>
                                                <th class="cell-wrap">"会議名"</th>
                                                <th>"状態"</th>
                                                <th>"立場"</th>
                                            </tr>
                                        </thead>
                                        <tbody>
                                            {rows.into_iter().map(|row| {
                                                let id = row.meeting_id.clone();
                                                view! {
                                                    <tr on:click=move |_| opened.set(Some(id.clone()))>
                                                        <td class="cell-wrap">{row.title}</td>
                                                        <td>{status_label(&row.status)}</td>
                                                        <td>
                                                            {if row.is_host { "開催者" } else { "参加者" }}
                                                        </td>
                                                    </tr>
                                                }
                                            }).collect_view()}
                                        </tbody>
                                    </table>
                                }.into_any(),
                            })}
                        </Suspense>
                    </section>
                }
            }
        >
            <Lobby
                meeting_id=opened.get().unwrap_or_default()
                on_close=Callback::new(move |()| {
                    opened.set(None);
                    revision.update(|value| *value += 1);
                })
                on_enter=Callback::new(move |entered| joined.set(Some(entered)))
            />
        </Show>
    }
}

/// 状態の表示名.
fn status_label(status: &str) -> &'static str {
    match status {
        "active" => "開催中",
        "ended" => "終了",
        _ => "予定",
    }
}

/// `?join=<値>` を読む。参加URLはこの形で配る。
#[cfg(feature = "hydrate")]
fn reference_in_url() -> Option<String> {
    let search = leptos::web_sys::window()?.location().search().ok()?;
    search
        .trim_start_matches('?')
        .split('&')
        .find_map(|pair| pair.strip_prefix("join="))
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

#[cfg(not(feature = "hydrate"))]
const fn reference_in_url() -> Option<String> {
    None
}

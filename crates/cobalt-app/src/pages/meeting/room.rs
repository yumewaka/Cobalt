//! 会議室（S-10-3）.
//!
//! Everything on this screen is drawn from the last snapshot the media server
//! sent, because the media server is the authority for who is connected
//! (`design/09_runtime_spec.md` §6.1). Nothing about presence is remembered
//! here: a value kept across snapshots is a value that can disagree with the
//! room.
//!
//! The video tiles are the one exception, and they are not drawn here at all —
//! `meeting.js` owns the inside of `#meeting-stage`. Leptos and the library
//! would otherwise both claim those nodes.

use leptos::prelude::*;

use crate::components::{ConfirmDialog, Toasts};
use crate::pages::admin::readable;
use crate::pages::meeting::bridge::RoomState;
use crate::pages::meeting::lobby::GuestPanel;
use crate::pages::meeting::whiteboard::{who_answers, Board, Message, Stroke, Whiteboard};
use crate::server_fns::meetings::{start_recording, stop_recording};
use crate::server_fns::views::JoinGrantView;

/// S-10-3.
#[component]
pub fn Room(
    title: String,
    grant: JoinGrantView,
    /// 開催者だけが録画を始められる（`design/09_runtime_spec.md` §6.5）。
    is_host: bool,
    on_leave: Callback<()>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let state = RwSignal::new(RoomState::default());
    let failure = RwSignal::new(None::<String>);
    let confirming_share = RwSignal::new(false);
    let grant = StoredValue::new(grant);
    // ホワイトボードは参加者どうしのもの。cobalt は内容を持たない（§6.7）。
    let board = RwSignal::new(Board::default());
    // 誰が居たかを覚えておくのは、新しく入った人を見つけるためだけ。
    let seen = RwSignal::new(Vec::<String>::new());
    // 参加の要求（開催者だけ）。ゲストが来たことはメディアサーバの通知に
    // 載らない——待機はまだ部屋の外なので、cobalt に聞きに行くしかない。
    let requests = RwSignal::new(0u32);
    if is_host {
        keep_asking(requests);
    }

    Effect::new(move |joined: Option<bool>| {
        if joined.is_some() {
            return true;
        }
        enter_room(grant.get_value(), state, failure, board);
        true
    });

    // 誰かが入ってきたら、板を持っている人のうち1人が追いつきを送る。
    // 規則は全員が同じ答えを出すので、返事は1通で足りる。
    Effect::new(move |_| {
        let now = state.get();
        let Some(me) = now.me().map(|person| person.identity.clone()) else {
            return;
        };
        let present: Vec<String> = now
            .participants
            .iter()
            .map(|person| person.identity.clone())
            .collect();
        let known = seen.get_untracked();
        let arrived: Vec<String> = present
            .iter()
            .filter(|identity| !known.contains(identity) && **identity != me)
            .cloned()
            .collect();
        seen.set(present.clone());
        if known.is_empty() || arrived.is_empty() {
            // 自分が入った直後は、まだ誰が居たか分からない。
            return;
        }
        let borrowed: Vec<&str> = present.iter().map(String::as_str).collect();
        for newcomer in arrived {
            if who_answers(&borrowed, &newcomer) == Some(me.as_str()) {
                let payload = board.get_untracked().as_sync().write();
                say(payload, vec![newcomer]);
            }
        }
    });

    let microphone_on =
        Memo::new(move |_| state.get().me().is_some_and(|person| person.microphone));
    let camera_on = Memo::new(move |_| state.get().me().is_some_and(|person| person.camera));
    let sharing_on = Memo::new(move |_| state.get().me().is_some_and(|person| person.sharing));

    let toggle_microphone = move |_| toggle(Control::Microphone, !microphone_on.get(), toasts);
    let toggle_camera = move |_| toggle(Control::Camera, !camera_on.get(), toasts);

    let toggle_share = move |_| {
        let wanted = !sharing_on.get();
        // 他の人が共有しているところへ割り込むなら、一度確かめる（E-10-13）。
        if wanted && state.get().someone_else_is_sharing() {
            confirming_share.set(true);
            return;
        }
        toggle(Control::Screen, wanted, toasts);
    };

    let leave = move |_| {
        depart_room();
        on_leave.run(());
    };

    let toggle_board = move |_| {
        // 開閉は全員に効く（E-10-14）。自分だけの見え方にはしない。
        let opening = !board.get_untracked().open;
        board.update(|current| current.open = opening);
        say(
            if opening {
                Message::Open
            } else {
                Message::Close
            }
            .write(),
            Vec::new(),
        );
    };
    let wipe = move |_| {
        board.update(|current| current.strokes.clear());
        say(Message::Clear.write(), Vec::new());
    };
    let drew = Callback::new(move |stroke: Stroke| {
        say(Message::Draw { stroke }.write(), Vec::new());
    });

    let meeting_id = StoredValue::new(grant.get_value().room);
    let switching = RwSignal::new(false);
    let toggle_recording = move |_| {
        // いま録画中かはメディアサーバの言い分に従う（§6.1）。
        let recording = state.get_untracked().recording;
        switching.set(true);
        leptos::task::spawn_local(async move {
            let outcome = if recording {
                stop_recording(meeting_id.get_value()).await
            } else {
                start_recording(meeting_id.get_value()).await
            };
            if let Err(failure) = outcome {
                toasts.error(readable(&failure));
            }
            switching.set(false);
        });
    };

    view! {
        <section class="meeting-room">
            <header class="main-header">
                <h2>{title.clone()}</h2>
                <Show when=move || state.get().recording>
                    // 録画中は常時見せる（screen_meeting §7）。消えない位置に置く。
                    <span class="recording-badge">"● 録画中"</span>
                </Show>
            </header>

            <Show when=move || failure.get().is_some()>
                <p class="alert alert-error">{move || failure.get()}</p>
            </Show>
            <Show when=move || failure.get().is_none() && !state.get().connected>
                <p class="muted">"接続しています…"</p>
            </Show>

            // 中身は meeting.js が入れる。ここから触らない。
            <div id="meeting-stage" class="meeting-stage" class:aside=move || board.get().open></div>

            <Show when=move || board.get().open>
                <Whiteboard board=board on_draw=drew />
                <div class="dialog-actions">
                    <button class="btn btn-secondary btn-small" on:click=wipe>"全部消す"</button>
                </div>
            </Show>

            <Show when=move || state.get().sharing.is_some()>
                <p class="muted">
                    {move || state.get().sharing.unwrap_or_default()} " が画面を共有しています"
                </p>
            </Show>

            <h3 class="section-heading">"参加者"</h3>
            <ul class="participant-list">
                <For
                    each=move || state.get().participants
                    key=|person| person.identity.clone()
                    let:person
                >
                    <li class:speaking=person.speaking>
                        {person.name.clone()}
                        {if person.self_ { "（自分）" } else { "" }}
                        <Show when={let muted = !person.microphone; move || muted}>
                            <span class="muted">" 🔇"</span>
                        </Show>
                    </li>
                </For>
            </ul>

            <Show when=move || is_host>
                <GuestPanel
                    meeting_id=grant.get_value().room
                    revision=requests
                    toasts=toasts
                />
            </Show>

            <div class="room-controls">
                <button class="btn btn-secondary" on:click=toggle_microphone>
                    {move || if microphone_on.get() { "マイクを切る" } else { "マイクを入れる" }}
                </button>
                <button class="btn btn-secondary" on:click=toggle_camera>
                    {move || if camera_on.get() { "カメラを切る" } else { "カメラを入れる" }}
                </button>
                <button class="btn btn-secondary" on:click=toggle_share>
                    {move || if sharing_on.get() { "画面共有をやめる" } else { "画面を共有" }}
                </button>
                <button class="btn btn-secondary" on:click=toggle_board>
                    {move || if board.get().open { "ホワイトボードを閉じる" } else { "ホワイトボード" }}
                </button>
                <Show when=move || is_host>
                    <button
                        class="btn btn-secondary"
                        prop:disabled=move || switching.get()
                        on:click=toggle_recording
                    >
                        {move || if state.get().recording { "録画を停止" } else { "録画を開始" }}
                    </button>
                </Show>
                <button class="btn btn-danger" on:click=leave>"退出"</button>
            </div>
        </section>

        <Show when=move || confirming_share.get()>
            <ConfirmDialog
                title="画面共有を切り替えます"
                target=state.get().sharing.unwrap_or_default()
                confirm_label="切り替える"
                on_confirm=Callback::new(move |()| {
                    confirming_share.set(false);
                    toggle(Control::Screen, true, toasts);
                })
                on_cancel=Callback::new(move |()| confirming_share.set(false))
            >
                <p>
                    {move || state.get().sharing.unwrap_or_default()}
                    " が画面を共有しています。切り替えますか？"
                </p>
            </ConfirmDialog>
        </Show>
    }
}

/// Which switch was pressed.
#[derive(Debug, Clone, Copy)]
enum Control {
    Microphone,
    Camera,
    Screen,
}

// --- ブラウザ側 ------------------------------------------------------------

/// Bump `revision` every few seconds for as long as the room is on screen.
///
/// Stops by itself: once the room is gone the signal is disposed and
/// `try_update` returns `None`. Nothing to cancel, nothing to leak.
#[cfg(feature = "hydrate")]
fn keep_asking(revision: RwSignal<u32>) {
    leptos::task::spawn_local(async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(5_000).await;
            if revision.try_update(|value| *value += 1).is_none() {
                break;
            }
        }
    });
}

#[cfg(not(feature = "hydrate"))]
fn keep_asking(_revision: RwSignal<u32>) {}

#[cfg(feature = "hydrate")]
fn enter_room(
    grant: JoinGrantView,
    state: RwSignal<RoomState>,
    failure: RwSignal<Option<String>>,
    board: RwSignal<Board>,
) {
    use crate::pages::meeting::bridge;

    leptos::task::spawn_local(async move {
        let outcome = bridge::enter(
            &grant,
            move |json| state.set(RoomState::read(&json)),
            move |payload, _from| {
                // 読めないものは黙って捨てる。共有の通り道なので、
                // 知らない形が流れてくること自体は誤りではない（§6.7）。
                if let Some(message) = Message::read(&payload) {
                    if message == Message::Hello {
                        // 誰が答えるかは参加者の一覧から決める。ここでは何もしない。
                        return;
                    }
                    board.update(|current| current.apply(message));
                }
            },
        )
        .await;
        match outcome {
            Ok(()) => say(Message::Hello.write(), Vec::new()),
            Err(reason) => failure.set(Some(reason)),
        }
    });
}

#[cfg(not(feature = "hydrate"))]
fn enter_room(
    _grant: JoinGrantView,
    _state: RwSignal<RoomState>,
    _failure: RwSignal<Option<String>>,
    _board: RwSignal<Board>,
) {
}

/// Say one thing to the others. Failing to be heard is not worth a toast.
#[cfg(feature = "hydrate")]
fn say(payload: String, destinations: Vec<String>) {
    leptos::task::spawn_local(async move {
        let _ = crate::pages::meeting::bridge::send(&payload, &destinations).await;
    });
}

#[cfg(not(feature = "hydrate"))]
fn say(_payload: String, _destinations: Vec<String>) {}

#[cfg(feature = "hydrate")]
fn depart_room() {
    leptos::task::spawn_local(async move {
        crate::pages::meeting::bridge::depart().await;
    });
}

#[cfg(not(feature = "hydrate"))]
fn depart_room() {}

#[cfg(feature = "hydrate")]
fn toggle(control: Control, on: bool, toasts: Toasts) {
    use crate::pages::meeting::bridge;

    leptos::task::spawn_local(async move {
        let outcome = match control {
            Control::Microphone => bridge::microphone(on).await,
            Control::Camera => bridge::camera(on).await,
            Control::Screen => bridge::screen_share(on).await,
        };
        if let Err(reason) = outcome {
            toasts.error(reason);
        }
    });
}

#[cfg(not(feature = "hydrate"))]
fn toggle(_control: Control, _on: bool, _toasts: Toasts) {}

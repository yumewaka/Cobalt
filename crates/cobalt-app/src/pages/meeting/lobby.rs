//! 入室前確認（S-10-2）.
//!
//! Two jobs, and they are separate on purpose.
//!
//! The first is the person's own machine: camera, microphone, and whether this
//! line can reach the media server at all. All of it runs in the browser and
//! none of it involves the meeting, so it answers "will this work for me?"
//! before anyone else is watching (`design/screen_meeting.md` §7).
//!
//! The second is permission. A guest waits here until the host decides
//! (E-10-05), and the button that enters the room is not what grants entry —
//! the server decides that again when it is pressed
//! (`design/09_runtime_spec.md` §6.3).

use leptos::prelude::*;

use crate::components::copy_to_clipboard;
use crate::components::Toasts;
use crate::pages::admin::readable;
use crate::pages::meeting::probe::Route;
use crate::server_fns::meetings::{decide_guest, guest_requests, join_meeting, open_meeting};
use crate::server_fns::views::{JoinGrantView, MeetingLobbyView};

/// S-10-2.
#[component]
pub fn Lobby(
    meeting_id: String,
    on_close: Callback<()>,
    /// 資格情報が取れたら会議室へ渡す。ロビーは入室の可否を決めない。
    on_enter: Callback<(String, JoinGrantView, bool)>,
) -> impl IntoView {
    let toasts = expect_context::<Toasts>();
    let revision = RwSignal::new(0_u32);
    let entering = RwSignal::new(false);
    let route = RwSignal::new(None::<Result<Route, String>>);
    let devices = RwSignal::new(None::<Result<(usize, usize), String>>);

    let id = StoredValue::new(meeting_id);
    // 描いた会議名と立場。入室時に資源を読み直すと「囲いの外で読んだ」になる。
    let shown = StoredValue::new((String::new(), false));
    let lobby = Resource::new(
        move || revision.get(),
        move |_| async move { open_meeting(id.get_value()).await },
    );

    // 機器の確認は画面を開いた時点で始める。押させる理由が無い。
    Effect::new(move |started: Option<bool>| {
        if started.is_some() {
            return true;
        }
        check_devices(devices);
        true
    });

    // 待機中は、開催者が決めるまで見に行き続ける（E-10-05）。
    // **`Memo` にしない。** `Memo` は自分の中で計算するので、`<Suspense>` の
    // 中から読んでも資源の読み取りは囲いの外で起き、ブラウザが頁と一緒に
    // 届いた値を見ない（`design/HANDOFF.md` の確定事項 2026-08-29）。
    let waiting = Signal::derive(move || {
        lobby
            .get()
            .and_then(Result::ok)
            .is_some_and(|view| view.state == "waiting")
    });
    Effect::new(move |_| {
        if waiting.get() {
            set_timeout_revision(revision);
        }
    });

    let enter = move || {
        entering.set(true);
        leptos::task::spawn_local(async move {
            match join_meeting(id.get_value()).await {
                Ok(grant) => {
                    // 回線の判定は、受け取った中継の設定で実際に試す。
                    probe_route(grant.ice_servers.clone(), route);
                    // 会議名と立場は、いま表示しているものをそのまま渡す。
                    let (title, host) = shown.get_value();
                    // **ここから先、ロビーの信号に触らない。** 会議室に替わった
                    // 時点でロビーは畳まれており、`entering` を戻そうとすると
                    // 畳まれた値を読む閉包が走ってアプリごと落ちる。
                    on_enter.run((title, grant, host));
                }
                Err(failure) => {
                    toasts.error(readable(&failure));
                    let _ = entering.try_set(false);
                }
            }
        });
    };

    // 待たされていた人は、許可が下りたらそのまま入る（`screen_meeting.md` の
    // 状態遷移「ゲスト待機 → 会議室：開催者が許可」）。釦に戻すだけだと、
    // 席を外していたゲストが戻るまで開催者は空席を見ることになる
    // （実機 2026-12-29）。許可の前から押せる人（招待済み・開催者）は対象外。
    let was_waiting = StoredValue::new(false);
    Effect::new(move |_| {
        let Some(Ok(view)) = lobby.get() else {
            return;
        };
        if view.state == "waiting" {
            was_waiting.set_value(true);
            return;
        }
        let admitted = view.state == "admitted" && view.media_configured && view.status != "ended";
        if admitted && was_waiting.get_value() && !entering.get_untracked() {
            was_waiting.set_value(false);
            enter();
        }
    });

    view! {
        <section class="lobby">
            <Suspense fallback=|| view! { <p class="muted">"読み込み中…"</p> }>
                {move || lobby.get().map(|loaded| match loaded {
                    Err(failure) => view! {
                        <p class="alert alert-error">{readable(&failure)}</p>
                    }.into_any(),
                    Ok(view) => {
                        shown.set_value((view.title.clone(), view.standing == "host"));
                        lobby_body(
                            view,
                            devices,
                            route,
                            entering,
                            revision,
                            move |_| enter(),
                            on_close,
                            toasts,
                        )
                    }
                })}
            </Suspense>
        </section>
    }
}

/// The lobby once the meeting is known.
#[allow(clippy::too_many_arguments)]
fn lobby_body(
    view: MeetingLobbyView,
    devices: RwSignal<Option<Result<(usize, usize), String>>>,
    route: RwSignal<Option<Result<Route, String>>>,
    entering: RwSignal<bool>,
    revision: RwSignal<u32>,
    enter: impl Fn(leptos::ev::MouseEvent) + 'static,
    on_close: Callback<()>,
    toasts: Toasts,
) -> AnyView {
    let ended = view.status == "ended";
    let waiting = view.state == "waiting";
    let rejected = view.state == "rejected";
    let admitted = view.state == "admitted";
    let is_host = view.standing == "host";
    let meeting_id = StoredValue::new(view.meeting_id.clone());
    let can_enter = admitted && view.media_configured && !ended;
    let join_path = format!("/meeting?join={}", view.meeting_id);
    let join_path_for_copy = join_path.clone();

    view! {
        <header class="main-header">
            <h2>{view.title.clone()}</h2>
            <button class="btn btn-secondary" on:click=move |_| on_close.run(())>"戻る"</button>
        </header>
        <p class="muted">"開催者：" {view.host_name.clone()}</p>
        // 参加URL（E-10-01）。文字は相対のまま出す——サーバとブラウザで同じ文字列に
        // ならないと水和が合わない。複製するときだけ、その場で絶対URLにする。
        <p class="caption">
            "参加URL："
            <span class="mono">{join_path.clone()}</span>
            <button
                class="btn btn-text"
                title="参加URLをコピー"
                on:click=move |_| {
                    copy_to_clipboard(&absolute(&join_path_for_copy));
                    toasts.success("参加URLをコピーしました");
                }
            >
                "コピー"
            </button>
        </p>

        <Show when=move || ended>
            <p class="alert alert-warning">"この会議は終了しています"</p>
        </Show>
        <Show when=move || !view.media_configured>
            <p class="alert alert-error">
                "Web会議を利用できません。システム設定でメディアサーバを登録してください"
            </p>
        </Show>

        <h3 class="section-heading">"カメラとマイク"</h3>
        {move || match devices.get() {
            None => view! { <p class="muted">"確認しています…"</p> }.into_any(),
            Some(Err(reason)) => view! {
                <p class="alert alert-warning">{reason}</p>
            }.into_any(),
            Some(Ok((cameras, microphones))) => view! {
                <p>"カメラ " {cameras} " 台／マイク " {microphones} " 台を使用できます"</p>
            }.into_any(),
        }}

        <h3 class="section-heading">"回線"</h3>
        {move || match route.get() {
            // 入室を押すまでは試さない。中継の資格情報は、その時に受け取る。
            None => view! {
                <p class="muted">"入室時に確認します"</p>
            }.into_any(),
            Some(Err(reason)) => view! {
                <p class="alert alert-warning">{reason}</p>
            }.into_any(),
            Some(Ok(found)) => {
                let style = if found.is_trouble() { "alert alert-error" } else { "alert" };
                view! { <p class=style>{found.message()}</p> }.into_any()
            }
        }}
        <Show when=move || !view.relay_configured>
            <p class="muted">
                "中継サーバが設定されていないため、制限の厳しい回線からは接続できないことがあります"
            </p>
        </Show>

        <Show when=move || waiting>
            <p class="alert">"開催者の許可を待っています…"</p>
        </Show>
        <Show when=move || rejected>
            <p class="alert alert-error">"この会議への参加が許可されませんでした"</p>
        </Show>

        <Show when=move || is_host>
            <GuestPanel meeting_id=meeting_id.get_value() revision=revision toasts=toasts />
        </Show>

        <div class="dialog-actions">
            <button
                class="btn btn-primary"
                prop:disabled=move || entering.get() || !can_enter
                on:click=enter
            >
                {move || if entering.get() { "入室中…" } else { "参加する" }}
            </button>
        </div>
    }
    .into_any()
}

/// The host's view of who is waiting (C-10-15).
/// The host's list of people waiting to be let in, with 許可／拒否.
///
/// Shown in the lobby **and** in the room: the host is usually already inside
/// when a guest opens the URL (`design/02_usecases.md` UC の基本フロー 3〜4)。
/// 会議室に無いと、開催者は一度退出しないと許可できない
/// （実機 2026-12-29）。
#[component]
pub(super) fn GuestPanel(
    meeting_id: String,
    revision: RwSignal<u32>,
    toasts: Toasts,
) -> impl IntoView {
    let id = StoredValue::new(meeting_id);
    let waiting = Resource::new(
        move || revision.get(),
        move |_| async move { guest_requests(id.get_value()).await },
    );

    let decide = move |user: String, admit: bool| {
        leptos::task::spawn_local(async move {
            match decide_guest(id.get_value(), user, admit).await {
                Ok(()) => {
                    toasts.success(if admit {
                        "参加を許可しました"
                    } else {
                        "参加を拒否しました"
                    });
                    revision.update(|value| *value += 1);
                }
                Err(failure) => toasts.error(readable(&failure)),
            }
        });
    };

    view! {
        <Suspense fallback=|| ()>
            {move || waiting.get().and_then(Result::ok).map(|guests| {
                if guests.is_empty() {
                    return ().into_any();
                }
                view! {
                    <h3 class="section-heading">"参加の要求"</h3>
                    <ul class="plain-list">
                        {guests.into_iter().map(|guest| {
                            let admit = guest.user_id.clone();
                            let reject = guest.user_id.clone();
                            view! {
                                <li class="guest-request">
                                    <span>{guest.name} " が参加を求めています"</span>
                                    <button
                                        class="btn btn-primary btn-small"
                                        on:click=move |_| decide(admit.clone(), true)
                                    >"許可"</button>
                                    <button
                                        class="btn btn-secondary btn-small"
                                        on:click=move |_| decide(reject.clone(), false)
                                    >"拒否"</button>
                                </li>
                            }
                        }).collect_view()}
                    </ul>
                }.into_any()
            })}
        </Suspense>
    }
}

// --- ブラウザ側 ------------------------------------------------------------

#[cfg(feature = "hydrate")]
fn check_devices(into: RwSignal<Option<Result<(usize, usize), String>>>) {
    use crate::pages::meeting::probe;

    leptos::task::spawn_local(async move {
        match probe::cameras_and_microphones().await {
            Ok((stream, list)) => {
                let counted = (list.cameras.len(), list.microphones.len());
                // 数を数えたら返す。ロビーで映像を出し続ける必要は無い。
                probe::stop(&stream);
                // ロビーが畳まれた後に届くことがある（入室が早かったとき）。
                // 畳まれた信号へ書くとアプリごと落ちるので、黙って捨てる。
                let _ = into.try_set(Some(Ok(counted)));
            }
            Err(reason) => {
                let _ = into.try_set(Some(Err(reason)));
            }
        }
    });
}

#[cfg(not(feature = "hydrate"))]
fn check_devices(_into: RwSignal<Option<Result<(usize, usize), String>>>) {}

#[cfg(feature = "hydrate")]
fn probe_route(
    relays: Vec<crate::server_fns::views::IceServerView>,
    into: RwSignal<Option<Result<Route, String>>>,
) {
    use crate::pages::meeting::probe;

    leptos::task::spawn_local(async move {
        // 入室と同時に始めるので、結果が届く頃にはロビーは畳まれている
        // （実機 2026-12-29：ここで落ちて会議室の釦が全部効かなくなった）。
        let _ = into.try_set(Some(probe::gather(&relays).await));
    });
}

#[cfg(not(feature = "hydrate"))]
fn probe_route(
    _relays: Vec<crate::server_fns::views::IceServerView>,
    _into: RwSignal<Option<Result<Route, String>>>,
) {
}

/// Look again in a moment.
#[cfg(feature = "hydrate")]
fn set_timeout_revision(revision: RwSignal<u32>) {
    leptos::task::spawn_local(async move {
        gloo_timers::future::TimeoutFuture::new(3_000).await;
        let _ = revision.try_update(|value| *value += 1);
    });
}

#[cfg(not(feature = "hydrate"))]
fn set_timeout_revision(_revision: RwSignal<u32>) {}

/// Turn a path into the address another person can open.
#[cfg(feature = "hydrate")]
fn absolute(path: &str) -> String {
    let origin = leptos::web_sys::window()
        .and_then(|window| window.location().origin().ok())
        .unwrap_or_default();
    format!("{origin}{path}")
}

/// Nobody copies on the server.
#[cfg(not(feature = "hydrate"))]
fn absolute(path: &str) -> String {
    path.to_string()
}

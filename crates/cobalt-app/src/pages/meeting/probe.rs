//! What the lobby can find out about this machine and this line (S-10-2).
//!
//! All of it is plain browser API. The media server's own library is not
//! needed until the room itself (S-10-3), which is worth knowing: the lobby
//! answers "will this work for me?" without depending on anything that could
//! change with the media server.
//!
//! The interesting half is [`gather`]. A participant reaches the server
//! directly or through a relay, and which one it will be is settled during ICE
//! gathering — so gathering once, here, tells the person whether the meeting
//! will work before they are in front of anybody
//! (`design/screen_meeting.md` §7).

/// What kind of route this line can offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Reaches the server without help. The common case.
    Direct,
    /// Only through a relay. Works, but depends on the relay being there.
    Relayed,
    /// Nothing came back. The meeting will not connect from this line.
    Blocked,
}

impl Route {
    /// The sentence for the screen.
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::Direct => "この回線から直接つながります",
            Self::Relayed => "この回線は中継が必要です",
            Self::Blocked => "この回線からは会議に接続できません",
        }
    }

    /// Whether to draw it as a warning rather than as plain information.
    #[must_use]
    pub const fn is_trouble(self) -> bool {
        matches!(self, Self::Blocked)
    }
}

/// Decide the route from the kinds of candidate that were gathered.
///
/// Split out from the gathering so the rule can be tested without a browser.
/// `host` candidates are ignored on purpose: every machine produces them and
/// they say nothing about whether the server is reachable.
///
/// Only the browser build gathers candidates to feed it, but the rule is
/// tested on both — the rule is where the thinking is.
#[cfg_attr(
    not(feature = "hydrate"),
    allow(dead_code, reason = "ブラウザ側からのみ呼ぶ。規則自体は両方で試験する")
)]
#[must_use]
pub fn route_of(kinds: &[String]) -> Route {
    let reflexive = kinds.iter().any(|kind| kind == "srflx" || kind == "prflx");
    let relayed = kinds.iter().any(|kind| kind == "relay");
    if reflexive {
        Route::Direct
    } else if relayed {
        Route::Relayed
    } else {
        Route::Blocked
    }
}

#[cfg(feature = "hydrate")]
// `DeviceList` は `cameras_and_microphones` が返す型なので、呼ぶ側から
// 名前で触れるように出しておく。今はまだ誰も名前では書いていない。
#[allow(
    unused_imports,
    reason = "戻り値の型を呼ぶ側から名指しできるようにする"
)]
pub use browser::{cameras_and_microphones, gather, stop, DeviceList};

#[cfg(feature = "hydrate")]
mod browser {
    use leptos::web_sys;
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen_futures::JsFuture;

    use crate::server_fns::views::IceServerView;

    use super::{route_of, Route};

    /// The cameras and microphones this machine offers (C-10-04, C-10-05).
    pub struct DeviceList {
        pub cameras: Vec<(String, String)>,
        pub microphones: Vec<(String, String)>,
    }

    /// Ask for a preview stream and list the devices.
    ///
    /// The listing has to come after permission is given: before that the
    /// browser hides the labels, and a menu of blank entries is worse than no
    /// menu.
    pub async fn cameras_and_microphones() -> Result<(web_sys::MediaStream, DeviceList), String> {
        let devices = web_sys::window()
            .ok_or("ウィンドウがありません")?
            .navigator()
            .media_devices()
            .map_err(|_| "この環境ではカメラとマイクを扱えません".to_string())?;

        let wanted = web_sys::MediaStreamConstraints::new();
        wanted.set_audio(&wasm_bindgen::JsValue::TRUE);
        wanted.set_video(&wasm_bindgen::JsValue::TRUE);
        let stream = JsFuture::from(
            devices
                .get_user_media_with_constraints(&wanted)
                .map_err(|_| "カメラとマイクを使用できません".to_string())?,
        )
        .await
        .map_err(|_| "カメラとマイクの使用が許可されませんでした".to_string())?
        .dyn_into::<web_sys::MediaStream>()
        .map_err(|_| "カメラの映像を取得できません".to_string())?;

        let listed = JsFuture::from(
            devices
                .enumerate_devices()
                .map_err(|_| "機器を一覧できません".to_string())?,
        )
        .await
        .map_err(|_| "機器を一覧できません".to_string())?;

        let mut list = DeviceList {
            cameras: Vec::new(),
            microphones: Vec::new(),
        };
        for entry in js_sys::Array::from(&listed) {
            let Ok(info) = entry.dyn_into::<web_sys::MediaDeviceInfo>() else {
                continue;
            };
            let pair = (info.device_id(), info.label());
            match info.kind() {
                web_sys::MediaDeviceKind::Videoinput => list.cameras.push(pair),
                web_sys::MediaDeviceKind::Audioinput => list.microphones.push(pair),
                _ => {}
            }
        }
        Ok((stream, list))
    }

    /// Give the camera back.
    ///
    /// Leaving it running would keep the indicator light on after the person
    /// has moved elsewhere, which reads as being recorded.
    pub fn stop(stream: &web_sys::MediaStream) {
        for track in stream.get_tracks() {
            if let Ok(track) = track.dyn_into::<web_sys::MediaStreamTrack>() {
                track.stop();
            }
        }
    }

    /// Find out how this line can reach the media server.
    ///
    /// Runs a real ICE gathering against the relays the server handed over,
    /// then reads the kinds of candidate that came back. Nothing is sent and
    /// no meeting is joined — the connection is thrown away immediately.
    pub async fn gather(relays: &[IceServerView]) -> Result<Route, String> {
        let servers = js_sys::Array::new();
        for relay in relays {
            let entry = web_sys::RtcIceServer::new();
            let urls = js_sys::Array::new();
            for url in &relay.urls {
                urls.push(&wasm_bindgen::JsValue::from_str(url));
            }
            entry.set_urls(&urls);
            entry.set_username(&relay.username);
            entry.set_credential(&relay.credential);
            servers.push(&entry);
        }

        let configuration = web_sys::RtcConfiguration::new();
        configuration.set_ice_servers(&servers);
        let connection = web_sys::RtcPeerConnection::new_with_configuration(&configuration)
            .map_err(|_| "この環境では会議を利用できません".to_string())?;

        // 候補を出させるには送るものが要る。データチャネルがいちばん軽い。
        let _channel = connection.create_data_channel("probe");
        let offer = JsFuture::from(connection.create_offer())
            .await
            .map_err(|_| "接続を試せませんでした".to_string())?;
        let offer = offer
            .dyn_into::<web_sys::RtcSessionDescriptionInit>()
            .map_err(|_| "接続を試せませんでした".to_string())?;
        JsFuture::from(connection.set_local_description(&offer))
            .await
            .map_err(|_| "接続を試せませんでした".to_string())?;

        let kinds = collect_kinds(&connection).await;
        connection.close();
        Ok(route_of(&kinds))
    }

    /// Watch candidates arrive until gathering finishes or time runs out.
    async fn collect_kinds(connection: &web_sys::RtcPeerConnection) -> Vec<String> {
        use futures::channel::mpsc;
        use futures::{FutureExt as _, StreamExt as _};
        use wasm_bindgen::prelude::Closure;

        let (sender, mut receiver) = mpsc::unbounded::<Option<String>>();
        let on_candidate = Closure::<dyn FnMut(web_sys::RtcPeerConnectionIceEvent)>::new({
            let sender = sender.clone();
            move |event: web_sys::RtcPeerConnectionIceEvent| {
                // candidate が無い通知は「収集が終わった」の合図。
                let kind = event
                    .candidate()
                    .map(|candidate| candidate_kind(&candidate.candidate()));
                let _ = sender.unbounded_send(kind);
            }
        });
        connection.set_onicecandidate(Some(on_candidate.as_ref().unchecked_ref()));

        let mut kinds = Vec::new();
        // 収集が終わらない回線もある。待ち続けず、見えた分で判断する。
        let deadline = gloo_timers::future::TimeoutFuture::new(5_000).fuse();
        futures::pin_mut!(deadline);
        loop {
            futures::select! {
                arrived = receiver.next() => match arrived {
                    Some(Some(kind)) => kinds.push(kind),
                    // 終わりの合図、または送り手が消えた。
                    _ => break,
                },
                () = deadline => break,
            }
        }
        connection.set_onicecandidate(None);
        drop(on_candidate);
        kinds
    }

    /// Read the `typ` out of one candidate line.
    fn candidate_kind(candidate: &str) -> String {
        let mut parts = candidate.split_whitespace();
        while let Some(word) = parts.next() {
            if word == "typ" {
                return parts.next().unwrap_or_default().to_string();
            }
        }
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(list: &[&str]) -> Vec<String> {
        list.iter().map(|kind| (*kind).to_string()).collect()
    }

    #[test]
    fn seeing_the_outside_world_means_a_direct_route() {
        assert_eq!(route_of(&kinds(&["host", "srflx"])), Route::Direct);
        // 中継も取れているが、直接つながるならそちらが使われる。
        assert_eq!(route_of(&kinds(&["host", "srflx", "relay"])), Route::Direct);
    }

    #[test]
    fn only_a_relay_means_the_relay_is_load_bearing() {
        assert_eq!(route_of(&kinds(&["host", "relay"])), Route::Relayed);
        assert!(!Route::Relayed.is_trouble());
    }

    #[test]
    fn host_candidates_alone_say_nothing_good() {
        // どの端末でも出るので、これだけでは外に届く証拠にならない。
        assert_eq!(route_of(&kinds(&["host"])), Route::Blocked);
        assert_eq!(route_of(&[]), Route::Blocked);
        assert!(Route::Blocked.is_trouble());
    }
}

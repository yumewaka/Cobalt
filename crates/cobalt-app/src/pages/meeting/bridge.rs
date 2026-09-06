//! 会議室と LiveKit の間（S-10-3）.
//!
//! The media server's own library is JavaScript, so this is where Rust stops
//! and the browser takes over. Two things keep that boundary narrow.
//!
//! **The library is loaded only when a room is entered.** It is over half a
//! megabyte; every other screen would pay for it on the first load otherwise.
//!
//! **State crosses as one whole snapshot, never as a diff.** Keeping a
//! difference on both sides is how the two drift apart, and the screen would
//! then show people who left.
//!
//! What is *not* here is any decision about who may join. The token arrives
//! already issued (`design/09_runtime_spec.md` §6.3); this only carries it.

use serde::Deserialize;

/// One person as the room currently sees them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Participant {
    pub identity: String,
    pub name: String,
    /// Whether this is the person looking at the screen.
    #[serde(default, rename = "self")]
    pub self_: bool,
    #[serde(default)]
    pub speaking: bool,
    #[serde(default)]
    pub microphone: bool,
    #[serde(default)]
    pub camera: bool,
    #[serde(default)]
    pub sharing: bool,
}

/// Everything the room knows, as of one moment.
///
/// The media server is the authority for all of it
/// (`design/09_runtime_spec.md` §6.1), so none of it is stored — it is
/// redrawn from whatever the last snapshot said.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct RoomState {
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub participants: Vec<Participant>,
    /// Shown to everyone the whole time it is true
    /// (`design/screen_meeting.md` §7).
    #[serde(default)]
    pub recording: bool,
    /// Who is sharing their screen, if anyone (E-10-13).
    #[serde(default)]
    pub sharing: Option<String>,
}

impl RoomState {
    /// Read a snapshot.
    ///
    /// Anything unreadable becomes an empty room rather than an error: a
    /// snapshot that cannot be parsed says nothing about who is present, and
    /// the next one is a moment away.
    ///
    /// Only the browser build has a library to receive snapshots from, but the
    /// reading is tested on both — that is where the thinking is.
    #[cfg_attr(
        not(feature = "hydrate"),
        allow(dead_code, reason = "ブラウザ側からのみ呼ぶ。読み取りは両方で試験する")
    )]
    #[must_use]
    pub fn read(json: &str) -> Self {
        serde_json::from_str(json).unwrap_or_default()
    }

    /// The person looking at the screen.
    #[must_use]
    pub fn me(&self) -> Option<&Participant> {
        self.participants.iter().find(|person| person.self_)
    }

    /// Whether somebody other than me is sharing (E-10-13).
    #[must_use]
    pub fn someone_else_is_sharing(&self) -> bool {
        self.participants
            .iter()
            .any(|person| person.sharing && !person.self_)
    }
}

#[cfg(feature = "hydrate")]
pub use browser::{camera, depart, enter, microphone, screen_share, send};

#[cfg(feature = "hydrate")]
mod browser {
    use leptos::web_sys;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;

    use crate::server_fns::views::JoinGrantView;

    /// The two files the room needs, in the order they must arrive.
    const SCRIPTS: [&str; 2] = ["/vendor/livekit-client.umd.js", "/meeting.js"];

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = cobaltRoom, catch)]
        async fn connect(
            url: &str,
            token: &str,
            ice_servers: &str,
            on_state: &JsValue,
            on_data: &JsValue,
        ) -> Result<JsValue, JsValue>;

        #[wasm_bindgen(js_namespace = cobaltRoom, js_name = sendData, catch)]
        async fn send_data(payload: &str, destinations: &str) -> Result<JsValue, JsValue>;

        #[wasm_bindgen(js_namespace = cobaltRoom, catch)]
        async fn leave() -> Result<JsValue, JsValue>;

        #[wasm_bindgen(js_namespace = cobaltRoom, js_name = setMicrophone, catch)]
        async fn set_microphone(on: bool) -> Result<JsValue, JsValue>;

        #[wasm_bindgen(js_namespace = cobaltRoom, js_name = setCamera, catch)]
        async fn set_camera(on: bool) -> Result<JsValue, JsValue>;

        #[wasm_bindgen(js_namespace = cobaltRoom, js_name = setScreenShare, catch)]
        async fn set_screen_share(on: bool) -> Result<JsValue, JsValue>;
    }

    /// Enter the room, loading the library first if this is the first time.
    ///
    /// The closure that receives snapshots is deliberately leaked: it lives as
    /// long as the room does, and the room outlives every call here. Dropping
    /// it would silence the screen.
    pub async fn enter(
        grant: &JoinGrantView,
        on_state: impl Fn(String) + 'static,
        on_data: impl Fn(String, String) + 'static,
    ) -> Result<(), String> {
        for source in SCRIPTS {
            load(source).await?;
        }
        let relay = serde_json::to_string(&grant.ice_servers).unwrap_or_else(|_| "[]".to_string());
        let callback = Closure::<dyn Fn(String)>::new(on_state);
        let data = Closure::<dyn Fn(String, String)>::new(on_data);
        let result = connect(
            &grant.media_server_url,
            &grant.token,
            &relay,
            callback.as_ref(),
            data.as_ref(),
        )
        .await;
        callback.forget();
        data.forget();
        result
            .map(|_| ())
            .map_err(|_| "会議室に接続できませんでした".to_string())
    }

    /// Leave, and let go of the camera.
    pub async fn depart() {
        let _ = leave().await;
    }

    /// Say something to the others over the data channel (§6.7).
    ///
    /// An empty `destinations` reaches everyone; naming people reaches only
    /// them, which is how a latecomer is caught up without troubling the rest.
    pub async fn send(payload: &str, destinations: &[String]) -> Result<(), String> {
        let to = serde_json::to_string(destinations).unwrap_or_else(|_| "[]".to_string());
        send_data(payload, &to)
            .await
            .map(|_| ())
            // 1通届かなかったことで会議を止める理由はない。
            .map_err(|_| "ホワイトボードの内容を送れませんでした".to_string())
    }

    /// Turn the microphone on or off (E-10-10).
    pub async fn microphone(on: bool) -> Result<(), String> {
        set_microphone(on)
            .await
            .map(|_| ())
            .map_err(|_| "マイクを切り替えられませんでした".to_string())
    }

    /// Turn the camera on or off (E-10-10).
    pub async fn camera(on: bool) -> Result<(), String> {
        set_camera(on)
            .await
            .map(|_| ())
            .map_err(|_| "カメラを切り替えられませんでした".to_string())
    }

    /// Start or stop sharing the screen (E-10-12).
    pub async fn screen_share(on: bool) -> Result<(), String> {
        set_screen_share(on)
            .await
            .map(|_| ())
            // 共有の取り消しは利用者の判断でも起きる。失敗として騒がない。
            .map_err(|_| "画面共有を切り替えられませんでした".to_string())
    }

    /// Put one script into the page, once.
    async fn load(source: &str) -> Result<(), String> {
        let document = web_sys::window()
            .and_then(|window| window.document())
            .ok_or("ページを読み込めていません")?;
        let selector = format!("script[src=\"{source}\"]");
        if document.query_selector(&selector).ok().flatten().is_some() {
            return Ok(());
        }

        let element = document
            .create_element("script")
            .map_err(|_| "会議の部品を読み込めません".to_string())?;
        element
            .set_attribute("src", source)
            .map_err(|_| "会議の部品を読み込めません".to_string())?;

        let promise = js_sys::Promise::new(&mut |resolve, reject| {
            let done = Closure::once_into_js(move || {
                let _ = resolve.call0(&JsValue::NULL);
            });
            let failed = Closure::once_into_js(move || {
                let _ = reject.call0(&JsValue::NULL);
            });
            let _ = element.add_event_listener_with_callback("load", done.unchecked_ref());
            let _ = element.add_event_listener_with_callback("error", failed.unchecked_ref());
            if let Some(head) = document.head() {
                let _ = head.append_child(&element);
            }
        });
        JsFuture::from(promise)
            .await
            .map(|_| ())
            .map_err(|_| "会議の部品を読み込めません".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SNAPSHOT: &str = r#"{
        "connected": true,
        "recording": false,
        "sharing": null,
        "participants": [
            {"identity":"USER-A","name":"佐藤 太郎","self":true,
             "speaking":false,"microphone":true,"camera":true,"sharing":false},
            {"identity":"USER-B","name":"鈴木 花子","self":false,
             "speaking":true,"microphone":true,"camera":false,"sharing":false}
        ]
    }"#;

    #[test]
    fn a_snapshot_names_everyone_present() {
        let state = RoomState::read(SNAPSHOT);
        assert!(state.connected);
        assert_eq!(state.participants.len(), 2);
        assert_eq!(
            state.me().map(|person| person.name.as_str()),
            Some("佐藤 太郎")
        );
    }

    #[test]
    fn nobody_is_sharing_until_somebody_is() {
        let state = RoomState::read(SNAPSHOT);
        assert!(!state.someone_else_is_sharing());

        let sharing = SNAPSHOT.replace(
            r#""name":"鈴木 花子","self":false,
             "speaking":true,"microphone":true,"camera":false,"sharing":false"#,
            r#""name":"鈴木 花子","self":false,
             "speaking":true,"microphone":true,"camera":false,"sharing":true"#,
        );
        assert!(RoomState::read(&sharing).someone_else_is_sharing());
    }

    #[test]
    fn my_own_sharing_is_not_somebody_elses() {
        // 自分が共有しているときに「他の人が共有中です」と出したら誤り。
        let mine = SNAPSHOT.replace(
            r#""name":"佐藤 太郎","self":true,
             "speaking":false,"microphone":true,"camera":true,"sharing":false"#,
            r#""name":"佐藤 太郎","self":true,
             "speaking":false,"microphone":true,"camera":true,"sharing":true"#,
        );
        let state = RoomState::read(&mine);
        assert!(!state.someone_else_is_sharing());
    }

    #[test]
    fn an_unreadable_snapshot_empties_the_room_rather_than_lying() {
        // 読めないものを前の状態のまま見せると、退出した人が残り続ける。
        for rubbish in ["", "not json", "{", "null", "[]"] {
            let state = RoomState::read(rubbish);
            assert!(!state.connected);
            assert!(state.participants.is_empty());
            assert!(!state.recording);
        }
    }

    #[test]
    fn recording_is_carried_through() {
        let recording = SNAPSHOT.replace(r#""recording": false"#, r#""recording": true"#);
        assert!(RoomState::read(&recording).recording);
    }
}

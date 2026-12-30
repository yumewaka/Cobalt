//! The browser side of push subscriptions (S-13-4, E-12-11).
//!
//! The work — registering the service worker, asking the browser for a
//! subscription — happens in `/push.js`; this is the typed seam, loaded on
//! first use the same way the meeting room loads its library.

use serde::Deserialize;

/// What the browser handed over.
#[derive(Debug, Clone, Deserialize)]
pub struct Subscribed {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    #[serde(default)]
    pub label: String,
}

#[cfg(feature = "hydrate")]
mod live {
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;

    use super::Subscribed;

    const SCRIPT: &str = "/push.js";

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = cobaltPush, catch)]
        async fn status() -> Result<JsValue, JsValue>;

        #[wasm_bindgen(js_namespace = cobaltPush, catch)]
        async fn subscribe(public_key: &str) -> Result<JsValue, JsValue>;

        #[wasm_bindgen(js_namespace = cobaltPush, catch)]
        async fn unsubscribe() -> Result<JsValue, JsValue>;
    }

    /// Ask the browser for a subscription against `public_key`.
    pub async fn subscribe_here(public_key: &str) -> Result<Subscribed, String> {
        load().await?;
        let value = subscribe(public_key).await.map_err(describe)?;
        let text = value
            .as_string()
            .ok_or_else(|| "ブラウザの応答が読めません".to_string())?;
        serde_json::from_str(&text).map_err(|_| "ブラウザの応答が読めません".to_string())
    }

    /// Drop this browser's subscription; the endpoint it had, or empty.
    pub async fn unsubscribe_here() -> Result<String, String> {
        load().await?;
        let value = unsubscribe().await.map_err(describe)?;
        Ok(value.as_string().unwrap_or_default())
    }

    /// `"unsupported" | "denied" | "subscribed" | "granted" | "default"`.
    pub async fn status_here() -> String {
        if load().await.is_err() {
            return "unsupported".to_string();
        }
        status()
            .await
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_else(|| "unsupported".to_string())
    }

    fn describe(error: JsValue) -> String {
        if let Some(text) = error.as_string() {
            return text;
        }
        js_sys::Reflect::get(&error, &JsValue::from_str("message"))
            .ok()
            .and_then(|message| message.as_string())
            .unwrap_or_else(|| "ブラウザがプッシュの登録を受け付けませんでした".to_string())
    }

    /// Put the script into the page, once.
    async fn load() -> Result<(), String> {
        let document = web_sys::window()
            .and_then(|window| window.document())
            .ok_or("ページを読み込めていません")?;
        let selector = format!("script[src=\"{SCRIPT}\"]");
        if document.query_selector(&selector).ok().flatten().is_some() {
            return Ok(());
        }
        let element = document
            .create_element("script")
            .map_err(|_| "部品を読み込めません".to_string())?;
        element
            .set_attribute("src", SCRIPT)
            .map_err(|_| "部品を読み込めません".to_string())?;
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
            .map_err(|_| "部品を読み込めません".to_string())
    }
}

#[cfg(feature = "hydrate")]
pub use live::{status_here, subscribe_here, unsubscribe_here};

/// Nothing subscribes on the server.
#[cfg(not(feature = "hydrate"))]
pub async fn subscribe_here(_public_key: &str) -> Result<Subscribed, String> {
    Err("ブラウザでのみ使えます".to_string())
}

#[cfg(not(feature = "hydrate"))]
pub async fn unsubscribe_here() -> Result<String, String> {
    Ok(String::new())
}

#[cfg(not(feature = "hydrate"))]
pub async fn status_here() -> String {
    "unsupported".to_string()
}

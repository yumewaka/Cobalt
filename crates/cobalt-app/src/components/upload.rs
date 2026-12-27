//! Posting chosen files to one of the multipart routes.
//!
//! The chat attachment, the storage upload and the mail outbox all take the
//! same shape of request and answer with the same shape of list — one entry
//! per file, with either an identifier or a reason. This is the one place
//! that speaks it, so a screen only decides what to do with the answer.

use serde::Deserialize;

/// What the server says about one posted file.
#[derive(Debug, Clone, Deserialize)]
pub struct UploadOutcome {
    pub name: String,
    pub id: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    pub error: Option<String>,
}

/// Post `form` to `url` and read the per-file outcomes.
///
/// A refusal of the whole request (no session, storage unavailable, …) comes
/// back as the server's `message`; per-file failures are left in the list for
/// the caller to show beside the names.
///
/// # Errors
/// The reason the request as a whole could not be made or was refused.
#[cfg(feature = "hydrate")]
pub async fn post_files(url: &str, form: &web_sys::FormData) -> Result<Vec<UploadOutcome>, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or("ブラウザの状態を取得できません")?;
    let options = web_sys::RequestInit::new();
    options.set_method("POST");
    options.set_body(form);
    let request = web_sys::Request::new_with_str_and_init(url, &options)
        .map_err(|_| "リクエストを組み立てられません".to_string())?;

    let response = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|_| "送信に失敗しました".to_string())?
        .dyn_into::<web_sys::Response>()
        .map_err(|_| "応答を読み取れません".to_string())?;
    let text = JsFuture::from(
        response
            .text()
            .map_err(|_| "応答を読み取れません".to_string())?,
    )
    .await
    .map_err(|_| "応答を読み取れません".to_string())?
    .as_string()
    .unwrap_or_default();

    if !response.ok() {
        let message = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|value| value["message"].as_str().map(str::to_string))
            .unwrap_or_else(|| "送信に失敗しました".to_string());
        return Err(message);
    }
    Ok(serde_json::from_str(&text).unwrap_or_default())
}

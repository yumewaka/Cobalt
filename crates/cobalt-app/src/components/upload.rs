//! Posting chosen files to one of the multipart routes.
//!
//! The chat attachment, the storage upload and the mail outbox all take the
//! same shape of request and answer with the same shape of list — one entry
//! per file, with either an identifier or a reason. This is the one place
//! that speaks it, so a screen only decides what to do with the answer.

use leptos::prelude::*;
use serde::Deserialize;

use crate::components::Toasts;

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

/// Post the files chosen in `input` to `url`, then hand the stored
/// (identifier, name) pairs to `on_stored`.
///
/// Failures are shown as one toast and do not stop the others; the input is
/// cleared so the same file can be chosen again. `busy` is held while the
/// request is out, with `try_set` at the end because the screen may be gone
/// by then (`design/HANDOFF.md` 2026-12-29 の会議室の項).
#[cfg(feature = "hydrate")]
pub fn post_chosen(
    input: NodeRef<leptos::html::Input>,
    url: String,
    busy: RwSignal<bool>,
    toasts: Toasts,
    on_stored: Callback<Vec<(String, String)>>,
) {
    let Some(input) = input.get_untracked() else {
        return;
    };
    let Some(files) = input.files() else {
        return;
    };
    if files.length() == 0 {
        return;
    }
    let Ok(form) = web_sys::FormData::new() else {
        return;
    };
    for index in 0..files.length() {
        if let Some(file) = files.get(index) {
            let _ = form.append_with_blob("file", &file);
        }
    }
    input.set_value("");
    busy.set(true);
    leptos::task::spawn_local(async move {
        match post_files(&url, &form).await {
            Ok(outcomes) => {
                let failures: Vec<String> = outcomes
                    .iter()
                    .filter_map(|outcome| {
                        outcome.error.as_ref().map(|reason| {
                            format!("{} を添付できませんでした: {reason}", outcome.name)
                        })
                    })
                    .collect();
                if !failures.is_empty() {
                    toasts.error(failures.join(" / "));
                }
                let stored: Vec<(String, String)> = outcomes
                    .into_iter()
                    .filter_map(|outcome| outcome.id.map(|id| (id, outcome.name)))
                    .collect();
                if !stored.is_empty() {
                    on_stored.run(stored);
                }
            }
            Err(message) => toasts.error(message),
        }
        let _ = busy.try_set(false);
    });
}

/// Nothing is chosen on the server.
#[cfg(not(feature = "hydrate"))]
pub fn post_chosen(
    _input: NodeRef<leptos::html::Input>,
    _url: String,
    _busy: RwSignal<bool>,
    _toasts: Toasts,
    _on_stored: Callback<Vec<(String, String)>>,
) {
}

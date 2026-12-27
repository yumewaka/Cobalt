//! Attachment routes for the mail client (F-09, screen S-08).
//!
//! An attachment is fetched from the mail server at the moment it is asked
//! for: cobalt keeps headers only (`design/07_data_model.md` §6.3). There is
//! therefore nothing to look up — the message is re-read and the part is taken
//! by position, which is the only handle a thing that is not stored can have.
//!
//! Two destinations, from `design/screen_mail.md` §1: the reader's own machine
//! (E-08-05), and the web storage (E-08-06). The second is the one place where
//! a mail attachment becomes a file cobalt holds.

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use cobalt_app::state::AppState;
use cobalt_core::ids::{MailHeaderId, StorageNodeId};
use cobalt_core::models::system::AuditCategory;
use cobalt_db::NewAuditEntry;
use serde::{Deserialize, Serialize};

use crate::files::{attachment_disposition, caller, refuse, Caller};

/// The routes, mounted under `/mail`.
pub fn router(state: AppState) -> axum::Router<leptos::config::LeptosOptions> {
    use axum::routing::{get, post};

    axum::Router::new()
        .route("/mail/attachment/{header_id}/{index}", get(download))
        .route("/mail/attachment/{header_id}/{index}/store", post(store))
        .route("/mail/outbox", post(stage))
        // axum は既定で本文を 2MB で切る。添付は合計 25MB まで受ける
        // （`05_non_functional.md` §7）ので、この経路だけ枠を広げる。
        .route_layer(DefaultBodyLimit::max(
            usize::try_from(cobalt_core::validation::MAIL_ATTACHMENT_TOTAL_BYTES)
                .unwrap_or(usize::MAX)
                .saturating_add(1024 * 1024),
        ))
        .with_state(state)
}

/// What became of one posted file.
#[derive(Debug, Serialize)]
struct StageOutcome {
    name: String,
    id: Option<String>,
    size: Option<u64>,
    error: Option<String>,
}

/// Put files aside for a mail being written (S-08-2 C-08-10).
///
/// They wait in the outbox until 送信 or 下書きに保存 takes them, or the
/// daily sweep does. Nothing is sent from here.
async fn stage(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Response {
    let caller = match caller(&state.db, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let mut outcomes: Vec<StageOutcome> = Vec::new();
    loop {
        let field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(%error, "添付の受信に失敗しました");
                outcomes.push(StageOutcome {
                    name: String::new(),
                    id: None,
                    size: None,
                    error: Some("転送に失敗しました".to_string()),
                });
                break;
            }
        };
        let Some(name) = field.file_name().map(str::to_string) else {
            outcomes.push(StageOutcome {
                name: String::new(),
                id: None,
                size: None,
                error: Some("ファイル名がありません".to_string()),
            });
            continue;
        };
        let content_type = field.content_type().map(str::to_string).unwrap_or_default();
        let bytes = match field.bytes().await {
            Ok(bytes) => bytes,
            Err(error) => {
                outcomes.push(StageOutcome {
                    name,
                    id: None,
                    size: None,
                    error: Some(format!("転送に失敗しました: {error}")),
                });
                continue;
            }
        };
        // ファイルの書き込みは塞ぐので、作業スレッドへ回す。
        let outbox = state.outbox.clone();
        let user = caller.user.as_str().to_string();
        let file_name = name.clone();
        let staged = tokio::task::spawn_blocking(move || {
            outbox.stage(&user, &file_name, &content_type, &bytes)
        })
        .await;
        match staged {
            Ok(Ok(staged)) => outcomes.push(StageOutcome {
                name: staged.name,
                id: Some(staged.id),
                size: Some(staged.size),
                error: None,
            }),
            Ok(Err(error)) => outcomes.push(StageOutcome {
                name,
                id: None,
                size: None,
                error: Some(error.to_string()),
            }),
            Err(error) => {
                tracing::warn!(%error, "添付の保存に失敗しました");
                outcomes.push(StageOutcome {
                    name,
                    id: None,
                    size: None,
                    error: Some("保存に失敗しました".to_string()),
                });
            }
        }
    }
    Json(outcomes).into_response()
}

/// Send one attachment to the reader's machine (E-08-05).
async fn download(
    State(state): State<AppState>,
    Path((header_id, index)): Path<(String, usize)>,
    headers: HeaderMap,
) -> Response {
    let caller = match caller(&state.db, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let attachment = match fetch_attachment(&state, &caller, &header_id, index).await {
        Ok(attachment) => attachment,
        Err(response) => return response,
    };

    let _ = state
        .db
        .append_audit(
            NewAuditEntry::success(AuditCategory::File, "download_attachment", &caller.label)
                .by(caller.user.clone())
                .on("mail_header", &header_id, &attachment.name),
        )
        .await;

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, attachment.content_type.clone()),
            (
                header::CONTENT_DISPOSITION,
                attachment_disposition(&attachment.name),
            ),
        ],
        Body::from(attachment.content),
    )
        .into_response()
}

/// Where a 「📁保存」 is going.
#[derive(Debug, Deserialize)]
struct StoreTarget {
    /// The directory chosen with the node picker (S-07-4).
    parent: String,
}

/// Put one attachment into the web storage (E-08-06).
///
/// The ordinary storage rules apply from here on: the caller must be able to
/// write into the directory, and the file lands with its own ACL
/// (`design/08_authz.md` §5).
async fn store(
    State(state): State<AppState>,
    Path((header_id, index)): Path<(String, usize)>,
    Query(target): Query<StoreTarget>,
    headers: HeaderMap,
) -> Response {
    let caller = match caller(&state.db, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Some(storage) = state.usable_storage().await else {
        return refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "Webストレージを利用できません。システム設定でストレージrootを確認してください",
        );
    };
    let Ok(parent) = StorageNodeId::parse(&target.parent) else {
        return refuse(StatusCode::BAD_REQUEST, cobalt_core::messages::INVALID_ID);
    };

    let attachment = match fetch_attachment(&state, &caller, &header_id, index).await {
        Ok(attachment) => attachment,
        Err(response) => return response,
    };

    match state
        .db
        .store_file(
            &caller.context,
            &parent,
            &attachment.name,
            &attachment.content,
            false,
            &storage,
        )
        .await
    {
        Ok(node) => {
            let _ = state
                .db
                .append_audit(
                    NewAuditEntry::success(AuditCategory::File, "store_attachment", &caller.label)
                        .by(caller.user.clone())
                        .on("storage_node", node.id.as_str(), &node.name),
                )
                .await;
            Json(serde_json::json!({ "id": node.id.as_str(), "name": node.name })).into_response()
        }
        Err(error) => refuse(StatusCode::CONFLICT, &error.to_string()),
    }
}

/// Re-read the mail and take the part at `index`.
///
/// # Errors
/// A prepared response: `403` when the mail is not the caller's — the same
/// answer whether it is missing or out of reach (`design/08_authz.md` §11) —
/// and `404` when the part is no longer there.
// 誤り値が `Response` なのは意図である。断るときの応答（本文・状態・
// ヘッダ）は**その場で組み上がっている**——呼ぶ側はそのまま返すだけで、
// 何の話だったかを知らずに済む。`Box` に入れると、その素直さが消える。
#[allow(clippy::result_large_err)]
async fn fetch_attachment(
    state: &AppState,
    caller: &Caller,
    header_id: &str,
    index: usize,
) -> Result<cobalt_mail::FetchedAttachment, Response> {
    let Ok(id) = MailHeaderId::parse(header_id) else {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            cobalt_core::messages::INVALID_ID,
        ));
    };
    let (header, folder, account) = state
        .db
        .require_own_header(&caller.user, &id)
        .await
        .map_err(|error| refuse(StatusCode::FORBIDDEN, &error.to_string()))?;

    let password = cobalt_app::mail_service::incoming_password(&state.cipher, &account)
        .map_err(|error| refuse(StatusCode::SERVICE_UNAVAILABLE, &error.to_string()))?;
    let mut session = cobalt_mail::Session::open(cobalt_mail::Credentials {
        config: &account.incoming,
        password: &password,
    })
    .await
    .map_err(|error| refuse(StatusCode::BAD_GATEWAY, &error.to_string()))?;

    let fetched = session
        .fetch_message(&folder.remote_name, &header.remote_uid)
        .await;
    session.close().await;

    let fetched = fetched.map_err(|error| refuse(StatusCode::BAD_GATEWAY, &error.to_string()))?;
    fetched
        .attachments
        .into_iter()
        .nth(index)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "添付が見つかりません"))
}

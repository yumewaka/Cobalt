//! 課題と申請の添付の受け口（E-17-05／E-17-06、`field_type=attachment`）.
//!
//! The same shape as `chat.rs`: files arrive as multipart and are answered
//! one by one; a download carries the content type recorded when the file
//! was stored (`design/05_non_functional.md` §6.4). Who may read what is the
//! database layer's answer (`cobalt_db` の `attachments.rs`).

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use cobalt_app::state::AppState;
use cobalt_core::ids::{IssueId, RequestFormId, StorageNodeId};
use cobalt_core::models::system::AuditCategory;
use cobalt_db::NewAuditEntry;
use serde::Deserialize;
use tracing::warn;

use crate::files::{attachment_disposition, caller, receive_field, refuse};

pub fn router(state: AppState) -> axum::Router<leptos::config::LeptosOptions> {
    use axum::routing::{get, post};

    axum::Router::new()
        .route("/attachments/issue", post(attach_to_issue))
        .route("/attachments/issue/{node_id}", get(fetch_issue_attachment))
        .route("/attachments/request", post(attach_to_request))
        .route(
            "/attachments/request/{node_id}",
            get(fetch_request_attachment),
        )
        // 本文の既定上限（2MB）を外す。上限は設定の `max_file_size_gb` で、
        // 受け取りながら見る（`files.rs` の `receive_field`）。
        .route_layer(DefaultBodyLimit::disable())
        .with_state(state)
}

#[derive(Debug, Deserialize)]
struct IssueTarget {
    issue: String,
}

#[derive(Debug, Deserialize)]
struct FormTarget {
    form: String,
}

/// What the server says about one posted file — the shape every upload
/// route answers with (`cobalt_app::components::upload`).
#[derive(Debug, serde::Serialize)]
struct Outcome {
    name: String,
    id: Option<String>,
    size: Option<u64>,
    error: Option<String>,
}

/// What a file is being put on.
enum Owner {
    Issue(IssueId),
    Form(RequestFormId),
}

async fn attach_to_issue(
    State(state): State<AppState>,
    Query(target): Query<IssueTarget>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Response {
    let Ok(id) = IssueId::parse(&target.issue) else {
        return refuse(StatusCode::BAD_REQUEST, cobalt_core::messages::INVALID_ID);
    };
    receive_all(state, headers, multipart, Owner::Issue(id)).await
}

async fn attach_to_request(
    State(state): State<AppState>,
    Query(target): Query<FormTarget>,
    headers: HeaderMap,
    multipart: Multipart,
) -> Response {
    let Ok(id) = RequestFormId::parse(&target.form) else {
        return refuse(StatusCode::BAD_REQUEST, cobalt_core::messages::INVALID_ID);
    };
    receive_all(state, headers, multipart, Owner::Form(id)).await
}

/// Receive every part, placing each as it completes.
async fn receive_all(
    state: AppState,
    headers: HeaderMap,
    mut multipart: Multipart,
    owner: Owner,
) -> Response {
    let db = &state.db;
    let caller = match caller(db, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Some(storage) = state.usable_storage().await else {
        return refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "Webストレージを利用できません。システム設定でストレージrootを確認してください",
        );
    };
    let limit_gb = db
        .system_setting()
        .await
        .map(|setting| setting.max_file_size_gb)
        .unwrap_or(2);

    let mut outcomes: Vec<Outcome> = Vec::new();
    loop {
        let mut field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(error) => {
                warn!(%error, "添付の受信に失敗しました");
                outcomes.push(Outcome {
                    name: String::new(),
                    id: None,
                    size: None,
                    error: Some("転送に失敗しました".to_string()),
                });
                break;
            }
        };
        let Some(name) = field.file_name().map(str::to_string) else {
            outcomes.push(Outcome {
                name: String::new(),
                id: None,
                size: None,
                error: Some("ファイル名がありません".to_string()),
            });
            continue;
        };
        let staged = match receive_field(&mut field, &storage, limit_gb).await {
            Ok(staged) => staged,
            Err(reason) => {
                outcomes.push(Outcome {
                    name,
                    id: None,
                    size: None,
                    error: Some(reason),
                });
                continue;
            }
        };

        let stored = match &owner {
            Owner::Issue(id) => {
                db.store_staged_issue_attachment(&caller.context, id, &name, staged, &storage)
                    .await
            }
            Owner::Form(id) => {
                db.store_staged_request_attachment(&caller.context, id, &name, staged, &storage)
                    .await
            }
        };
        match stored {
            Ok(node) => {
                let _ = db
                    .append_audit(
                        NewAuditEntry::success(AuditCategory::File, "attach", &caller.label)
                            .by(caller.user.clone())
                            .on("storage_node", node.id.as_str(), &node.name),
                    )
                    .await;
                outcomes.push(Outcome {
                    name: node.name.clone(),
                    id: Some(node.id.as_str().to_string()),
                    size: node.size,
                    error: None,
                });
            }
            Err(error) => outcomes.push(Outcome {
                name,
                id: None,
                size: None,
                error: Some(error.to_string()),
            }),
        }
    }

    Json(outcomes).into_response()
}

/// Which rule decides whether a file may be read.
#[derive(Debug, Clone, Copy)]
enum Through {
    Issue,
    Request,
}

async fn fetch_issue_attachment(
    State(state): State<AppState>,
    Path(node_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    send(state, headers, &node_id, Through::Issue).await
}

async fn fetch_request_attachment(
    State(state): State<AppState>,
    Path(node_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    send(state, headers, &node_id, Through::Request).await
}

/// Send one attachment (E-17-06).
async fn send(state: AppState, headers: HeaderMap, node_id: &str, through: Through) -> Response {
    let db = &state.db;
    let caller = match caller(db, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Some(storage) = state.usable_storage().await else {
        return refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "Webストレージを利用できません",
        );
    };
    let Ok(id) = StorageNodeId::parse(node_id) else {
        return refuse(StatusCode::BAD_REQUEST, cobalt_core::messages::INVALID_ID);
    };

    let node = match through {
        Through::Issue => db.readable_issue_attachment(&caller.context, &id).await,
        Through::Request => db.readable_request_attachment(&caller.context, &id).await,
    };
    let node = match node {
        Ok(node) => node,
        // The same refusal whether it is missing or out of reach
        // (`design/08_authz.md` §11).
        Err(error) => return refuse(StatusCode::FORBIDDEN, &error.to_string()),
    };
    let content = match storage.read_file(&node.fs_path).await {
        Ok(content) => content,
        Err(error) => {
            warn!(path = %node.fs_path, %error, "添付の実体を読めませんでした");
            return refuse(StatusCode::NOT_FOUND, "ファイルの実体が見つかりません");
        }
    };

    let _ = db
        .append_audit(
            NewAuditEntry::success(AuditCategory::File, "download", &caller.label)
                .by(caller.user.clone())
                .on("storage_node", node.id.as_str(), &node.name),
        )
        .await;

    (
        StatusCode::OK,
        [
            (
                header::CONTENT_TYPE,
                node.content_type
                    .unwrap_or_else(|| "application/octet-stream".to_string()),
            ),
            (
                header::CONTENT_DISPOSITION,
                attachment_disposition(&node.name),
            ),
        ],
        Body::from(content),
    )
        .into_response()
}

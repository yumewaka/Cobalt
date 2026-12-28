//! Moving the bytes: upload, download and zip (F-08, screen S-07).
//!
//! These are plain HTTP routes rather than server functions. A file can be
//! gigabytes (`design/05_non_functional.md` §7), and an argument to a server
//! function is a value held in memory — a request body is not.
//!
//! Every route re-establishes the caller and re-checks the permission on the
//! node, exactly as the server functions do
//! (`design/05_non_functional.md` §6.3), and records the file operation in the
//! audit log (F-15).

use std::io::Write;

use axum::body::Body;
use axum::extract::multipart::Field;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use cobalt_app::state::AppState;
use cobalt_core::authz::AuthContext;
use cobalt_core::ids::{SessionId, StorageNodeId};
use cobalt_core::models::storage::StorageNode;
use cobalt_core::models::system::AuditCategory;
use cobalt_db::{Db, NewAuditEntry};
use serde::Deserialize;
use tracing::warn;

/// Name of the session cookie, matching the one the server functions set.
const SESSION_COOKIE: &str = "cobalt_session";

/// The routes, mounted under `/files`.
pub fn router(state: AppState) -> axum::Router<leptos::config::LeptosOptions> {
    use axum::routing::{get, post};

    axum::Router::new()
        .route("/files/upload", post(upload))
        .route("/files/download/{node_id}", get(download))
        .route("/files/zip", get(download_zip))
        // 本文の既定上限（2MB）を外す。1ファイルの上限は設定の `max_file_size_gb`
        // で、受け取った後に DB 層が見る（`storage_tree.rs`）。`chat.rs` の注記を参照。
        .route_layer(DefaultBodyLimit::disable())
        .with_state(state)
}

/// Take one multipart part into the storage's incoming area, piece by piece,
/// refusing as soon as the configured size is passed.
///
/// On refusal the partial file is removed and the reason is the one the
/// sender sees beside the file name.
pub(crate) async fn receive_field(
    field: &mut Field<'_>,
    storage: &cobalt_storage::StorageRoot,
    limit_gb: u32,
) -> Result<cobalt_storage::Staged, String> {
    let mut incoming = storage
        .begin_incoming()
        .await
        .map_err(|error| error.to_string())?;
    loop {
        match field.chunk().await {
            Ok(Some(chunk)) => {
                if let Err(error) = incoming.write(&chunk).await {
                    incoming.abandon().await;
                    return Err(error.to_string());
                }
                if cobalt_core::files::exceeds_size_limit(incoming.size(), limit_gb) {
                    incoming.abandon().await;
                    return Err("ファイルサイズが上限を超えています".to_string());
                }
            }
            Ok(None) => break,
            Err(error) => {
                incoming.abandon().await;
                return Err(format!("転送に失敗しました: {error}"));
            }
        }
    }
    incoming.finish().await.map_err(|error| error.to_string())
}

/// Who is asking, and what they may do.
pub(crate) struct Caller {
    pub user: cobalt_core::ids::UserId,
    pub label: String,
    pub context: AuthContext,
}

/// Resolve the caller, or refuse.
// 誤り値が `Response` なのは意図である。断るときの応答（本文・状態・
// ヘッダ）は**その場で組み上がっている**——呼ぶ側はそのまま返すだけで、
// 何の話だったかを知らずに済む。`Box` に入れると、その素直さが消える。
#[allow(clippy::result_large_err)]
pub(crate) async fn caller(db: &Db, request_headers: &HeaderMap) -> Result<Caller, Response> {
    let token = request_headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|header| {
            header.split(';').find_map(|pair| {
                let (name, value) = pair.split_once('=')?;
                (name.trim() == SESSION_COOKIE).then(|| value.trim().to_string())
            })
        })
        .ok_or_else(|| {
            refuse(
                StatusCode::UNAUTHORIZED,
                cobalt_core::messages::SESSION_EXPIRED,
            )
        })?;

    let id = SessionId::parse(&token).map_err(|_| {
        refuse(
            StatusCode::UNAUTHORIZED,
            cobalt_core::messages::SESSION_EXPIRED,
        )
    })?;
    let session = db
        .touch_valid_session(&id)
        .await
        .map_err(|error| refuse(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()))?
        .ok_or_else(|| {
            refuse(
                StatusCode::UNAUTHORIZED,
                cobalt_core::messages::SESSION_EXPIRED,
            )
        })?;

    let context = db
        .auth_context(&session.user)
        .await
        .map_err(|error| refuse(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()))?;
    let label = db
        .find_user(&session.user)
        .await
        .ok()
        .flatten()
        .map(|user| user.display_name())
        .unwrap_or_else(|| session.user.to_string());

    Ok(Caller {
        user: session.user,
        label,
        context,
    })
}

/// A refusal the browser can show.
pub(crate) fn refuse(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "message": message }))).into_response()
}

/// Where an upload is going.
#[derive(Debug, Deserialize)]
struct UploadTarget {
    /// The directory to put the files in.
    parent: String,
    /// Replace a file of the same name rather than refusing
    /// (`design/screen_storage.md` E-07-05).
    #[serde(default)]
    overwrite: bool,
}

/// What one upload produced, per file.
#[derive(Debug, serde::Serialize)]
struct UploadOutcome {
    name: String,
    /// The stored node, when it worked.
    id: Option<String>,
    /// Why it did not, when it failed. Reported per file so the ones that
    /// worked are kept (`design/screen_storage.md` §3).
    error: Option<String>,
}

/// Receive one or more files into a directory (E-07-04).
async fn upload(
    State(state): State<AppState>,
    Query(target): Query<UploadTarget>,
    headers: HeaderMap,
    mut multipart: Multipart,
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
    let Ok(parent) = StorageNodeId::parse(&target.parent) else {
        return refuse(StatusCode::BAD_REQUEST, cobalt_core::messages::INVALID_ID);
    };

    // 上限は受け取りながら見る（設定の `max_file_size_gb`）。読めなければ既定の 2GB。
    let limit_gb = db
        .system_setting()
        .await
        .map(|setting| setting.max_file_size_gb)
        .unwrap_or(2);

    let mut outcomes: Vec<UploadOutcome> = Vec::new();
    loop {
        let mut field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            // The stream is no longer intelligible, so the parts after this
            // one are lost too. Say so rather than answering with a bare empty
            // list, which would read as "nothing was sent".
            Err(error) => {
                warn!(%error, "アップロードの受信に失敗しました");
                outcomes.push(UploadOutcome {
                    name: String::new(),
                    id: None,
                    error: Some("転送に失敗しました".to_string()),
                });
                break;
            }
        };
        // A part with no file name is a malformed request; inventing one would
        // put a file nobody asked for into the directory.
        let Some(name) = field.file_name().map(str::to_string) else {
            outcomes.push(UploadOutcome {
                name: String::new(),
                id: None,
                error: Some("ファイル名がありません".to_string()),
            });
            continue;
        };
        // 届いた端から書く。丸ごと持つと、2GB のファイルは 2GB のメモリになる。
        let staged = match receive_field(&mut field, &storage, limit_gb).await {
            Ok(staged) => staged,
            Err(reason) => {
                outcomes.push(UploadOutcome {
                    name,
                    id: None,
                    error: Some(reason),
                });
                continue;
            }
        };
        let size = staged.size;

        match db
            .store_staged_file(
                &caller.context,
                &parent,
                &name,
                staged,
                target.overwrite,
                &storage,
            )
            .await
        {
            Ok(node) => {
                let _ = db
                    .append_audit(
                        NewAuditEntry::success(AuditCategory::File, "upload", caller.label.clone())
                            .by(caller.user.clone())
                            .on("storage_node", node.id.as_str(), &node.name)
                            .detail(format!("{size} バイト")),
                    )
                    .await;
                outcomes.push(UploadOutcome {
                    name,
                    id: Some(node.id.as_str().to_string()),
                    error: None,
                });
            }
            Err(error) => outcomes.push(UploadOutcome {
                name,
                id: None,
                error: Some(error.to_string()),
            }),
        }
    }

    Json(outcomes).into_response()
}

/// Send one file (E-07-06).
async fn download(
    State(state): State<AppState>,
    Path(node_id): Path<String>,
    headers: HeaderMap,
) -> Response {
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
    let Ok(id) = StorageNodeId::parse(&node_id) else {
        return refuse(StatusCode::BAD_REQUEST, cobalt_core::messages::INVALID_ID);
    };

    let node = match db.require_visible_node(&caller.context, &id).await {
        Ok(node) => node,
        Err(error) => return refuse(StatusCode::FORBIDDEN, &error.to_string()),
    };
    if node.is_directory() {
        return zip_response(&state, &caller, vec![node]).await;
    }

    let content = match storage.read_file(&node.fs_path).await {
        Ok(content) => content,
        Err(error) => return refuse(StatusCode::NOT_FOUND, &error.to_string()),
    };

    let _ = db
        .append_audit(
            NewAuditEntry::success(AuditCategory::File, "download", caller.label.clone())
                .by(caller.user.clone())
                .on("storage_node", node.id.as_str(), &node.name),
        )
        .await;

    // The stored type is what the response says, never a guess at the bytes
    // (`design/05_non_functional.md` §6.4).
    let content_type = node
        .content_type
        .clone()
        .unwrap_or_else(|| "application/octet-stream".to_string());
    (
        [
            (header::CONTENT_TYPE, content_type),
            (
                header::CONTENT_DISPOSITION,
                attachment_disposition(&node.name),
            ),
        ],
        content,
    )
        .into_response()
}

/// Which nodes to archive.
#[derive(Debug, Deserialize)]
struct ZipTarget {
    /// Comma-separated node identifiers.
    ids: String,
}

/// Send several nodes, or a whole directory, as one archive (E-07-07, E-07-21).
async fn download_zip(
    State(state): State<AppState>,
    Query(target): Query<ZipTarget>,
    headers: HeaderMap,
) -> Response {
    let db = &state.db;
    let caller = match caller(db, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };

    let mut nodes = Vec::new();
    for raw in target
        .ids
        .split(',')
        .filter(|piece| !piece.trim().is_empty())
    {
        let Ok(id) = StorageNodeId::parse(raw.trim()) else {
            return refuse(StatusCode::BAD_REQUEST, cobalt_core::messages::INVALID_ID);
        };
        match db.require_visible_node(&caller.context, &id).await {
            Ok(node) => nodes.push(node),
            Err(error) => return refuse(StatusCode::FORBIDDEN, &error.to_string()),
        }
    }
    if nodes.is_empty() {
        return refuse(StatusCode::BAD_REQUEST, "対象が選択されていません");
    }
    zip_response(&state, &caller, nodes).await
}

/// Build the archive.
///
/// Only what the caller may see goes in; a directory contributes the part of
/// its subtree they are entitled to (`design/screen_storage.md` E-07-07).
async fn zip_response(state: &AppState, caller: &Caller, nodes: Vec<StorageNode>) -> Response {
    let db = &state.db;
    let Some(storage) = state.usable_storage().await else {
        return refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "Webストレージを利用できません",
        );
    };

    let mut wanted: Vec<(String, StorageNode)> = Vec::new();
    for node in &nodes {
        match db.collect_downloadable(&caller.context, node).await {
            Ok(found) => wanted.extend(found),
            Err(error) => return refuse(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
        }
    }

    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for (path, node) in &wanted {
        match storage.read_file(&node.fs_path).await {
            Ok(content) => entries.push((path.clone(), content)),
            // A file whose bytes have gone is left out rather than failing the
            // whole archive (`design/09_runtime_spec.md` §2.3).
            Err(error) => warn!(path = %path, %error, "zip から除外しました"),
        }
    }

    // Compression is CPU work; keep it off the async workers.
    let archive = match tokio::task::spawn_blocking(move || build_zip(entries)).await {
        Ok(Ok(archive)) => archive,
        Ok(Err(error)) => {
            return refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("圧縮に失敗しました: {error}"),
            )
        }
        Err(error) => {
            return refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("圧縮に失敗しました: {error}"),
            )
        }
    };

    for (_, node) in &wanted {
        let _ = db
            .append_audit(
                NewAuditEntry::success(AuditCategory::File, "download", caller.label.clone())
                    .by(caller.user.clone())
                    .on("storage_node", node.id.as_str(), &node.name),
            )
            .await;
    }

    let name = if nodes.len() == 1 {
        format!("{}.zip", cobalt_db::display_name(&nodes[0]))
    } else {
        "cobalt-files.zip".to_string()
    };
    (
        [
            (header::CONTENT_TYPE, "application/zip".to_string()),
            (header::CONTENT_DISPOSITION, attachment_disposition(&name)),
        ],
        Body::from(archive),
    )
        .into_response()
}

/// Pack the entries into a zip in memory.
fn build_zip(entries: Vec<(String, Vec<u8>)>) -> std::io::Result<Vec<u8>> {
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut buffer);
        let options: zip::write::FileOptions<'_, ()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (path, content) in entries {
            writer.start_file(path, options)?;
            writer.write_all(&content)?;
        }
        writer.finish()?;
    }
    Ok(buffer.into_inner())
}

/// A `Content-Disposition` that survives a non-ASCII name.
///
/// The plain `filename` is kept ASCII for old clients; `filename*` carries the
/// real one, which matters because most names here are Japanese.
pub(crate) fn attachment_disposition(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    format!(
        "attachment; filename=\"{ascii}\"; filename*=UTF-8''{}",
        percent_encode(name)
    )
}

/// Percent-encode everything outside the unreserved set.
fn percent_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(*byte as char);
            }
            other => encoded.push_str(&format!("%{other:02X}")),
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_japanese_name_survives_the_download_header() {
        let disposition = attachment_disposition("議事録.md");
        assert!(
            disposition.contains("filename=\"___.md\""),
            "the plain form stays ASCII: {disposition}"
        );
        assert!(
            disposition.contains("filename*=UTF-8''%E8%AD%B0%E4%BA%8B%E9%8C%B2.md"),
            "the real name rides in filename*: {disposition}"
        );
    }

    #[test]
    fn the_archive_holds_what_it_was_given() {
        let archive = build_zip(vec![
            ("上期/計画.md".to_string(), b"# plan".to_vec()),
            ("上期/実績.csv".to_string(), b"a,b".to_vec()),
        ])
        .expect("zip");
        // A zip starts with the local file header signature.
        assert_eq!(&archive[..4], b"PK\x03\x04");
        assert!(archive.len() > 40);
    }
}

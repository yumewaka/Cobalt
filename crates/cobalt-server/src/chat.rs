//! The two things chat needs beyond server functions (F-07, screen S-06):
//! moving attachment bytes, and the live feed.
//!
//! Both are plain HTTP routes. An attachment is a request body rather than an
//! argument, for the same reason the storage upload is
//! (`design/05_non_functional.md` §7); and the feed is a long-lived response,
//! which a server function cannot be.
//!
//! Access to an attachment is decided by the space it hangs in, never by an
//! ACL on the directory it sits in (`design/08_authz.md` §4.3). The feed
//! re-checks on every delivery rather than once at connect, so someone who
//! loses their membership stops hearing about the space
//! (`design/09_runtime_spec.md` §4.4).

use std::convert::Infallible;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use cobalt_app::state::AppState;
use cobalt_core::ids::{ChatSpaceId, StorageNodeId};
use cobalt_core::models::system::AuditCategory;
use cobalt_db::NewAuditEntry;
use futures::stream::Stream;
use serde::Deserialize;
use tracing::warn;

use crate::files::{attachment_disposition, caller, receive_field, refuse};

/// How often the feed sends a comment to keep a proxy from closing it.
const KEEPALIVE: Duration = Duration::from_secs(15);

/// How long one feed lives before the browser is asked to open another.
///
/// A reader that has gone away without closing looks exactly like a reader
/// with nothing to say, so the connection is held indefinitely. Ending it on a
/// schedule bounds that: `EventSource` reconnects on its own, so a reader who
/// is still there notices nothing.
const FEED_LIFETIME: Duration = Duration::from_secs(10 * 60);

/// How many live feeds are open right now.
///
/// A browser may hold only about six connections to one origin, and a feed
/// holds one of them for as long as it lives. If feeds are opened without being
/// closed, the browser runs out of connections and every later request waits
/// forever — the page freezes while the server sits idle. Counting them turns
/// that from a guess into a number.
static OPEN_FEEDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Decrements the count when the feed's stream is dropped.
struct FeedGuard;

impl Drop for FeedGuard {
    fn drop(&mut self) {
        let left = OPEN_FEEDS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed) - 1;
        tracing::info!(open = left, "Chatの生配信を1本閉じました");
    }
}

/// The routes, mounted under `/chat`.
pub fn router(state: AppState) -> axum::Router<leptos::config::LeptosOptions> {
    use axum::routing::{get, post};

    axum::Router::new()
        .route("/chat/attach", post(attach))
        .route("/chat/attachment/{node_id}", get(fetch_attachment))
        .route("/chat/stream", get(stream))
        // 離脱の合図。頁が消える途中でも届く（`sendBeacon`）。
        .route("/chat/leave", post(leave))
        // **axum は既定で本文を 2MB で切る。** 添付の上限は設定の
        // `max_file_size_gb`（1〜100GB）で、受け取った後に DB 層が見る
        // （`chat_spaces.rs`）。層の上限は固定値しか持てないので外し、
        // 判断は設定を読む側に任せる。実測 2026-12-28：3MB の添付が
        // 「Error parsing multipart/form-data」で落ちていた（2026-08-23 の
        // 「理由が不明」な2件も同じ）。
        .route_layer(DefaultBodyLimit::disable())
        .with_state(state)
}

/// Which space an attachment is going to.
#[derive(Debug, Deserialize)]
struct AttachTarget {
    space: String,
}

/// What one attachment upload produced, per file.
#[derive(Debug, serde::Serialize)]
struct AttachOutcome {
    /// The name as stored, which may be numbered when one was already taken.
    name: String,
    id: Option<String>,
    size: Option<u64>,
    error: Option<String>,
}

/// Receive files into a space's attachment directory (E-06-08).
///
/// The message itself is posted separately, once the sender presses 送信 — so
/// a file that arrives here and is never referenced simply sits in the
/// directory, which is the same state a cancelled upload leaves behind.
async fn attach(
    State(state): State<AppState>,
    Query(target): Query<AttachTarget>,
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
    let Ok(space) = ChatSpaceId::parse(&target.space) else {
        return refuse(StatusCode::BAD_REQUEST, cobalt_core::messages::INVALID_ID);
    };

    let limit_gb = db
        .system_setting()
        .await
        .map(|setting| setting.max_file_size_gb)
        .unwrap_or(2);

    let mut outcomes: Vec<AttachOutcome> = Vec::new();
    loop {
        let mut field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(error) => {
                warn!(%error, "添付の受信に失敗しました");
                outcomes.push(AttachOutcome {
                    name: String::new(),
                    id: None,
                    size: None,
                    error: Some("転送に失敗しました".to_string()),
                });
                break;
            }
        };
        let Some(name) = field.file_name().map(str::to_string) else {
            outcomes.push(AttachOutcome {
                name: String::new(),
                id: None,
                size: None,
                error: Some("ファイル名がありません".to_string()),
            });
            continue;
        };
        // 届いた端から書く（`files.rs` の注記を参照）。
        let staged = match receive_field(&mut field, &storage, limit_gb).await {
            Ok(staged) => staged,
            Err(reason) => {
                outcomes.push(AttachOutcome {
                    name,
                    id: None,
                    size: None,
                    error: Some(reason),
                });
                continue;
            }
        };

        match db
            .store_staged_space_attachment(&caller.context, &space, &name, staged, &storage)
            .await
        {
            Ok(node) => {
                let _ = db
                    .append_audit(
                        NewAuditEntry::success(AuditCategory::File, "attach", &caller.label)
                            .by(caller.user.clone())
                            .on("storage_node", node.id.as_str(), &node.name),
                    )
                    .await;
                outcomes.push(AttachOutcome {
                    name: node.name.clone(),
                    id: Some(node.id.as_str().to_string()),
                    size: node.size,
                    error: None,
                });
            }
            Err(error) => outcomes.push(AttachOutcome {
                name,
                id: None,
                size: None,
                error: Some(error.to_string()),
            }),
        }
    }

    Json(outcomes).into_response()
}

/// Send one attachment (E-06-09).
///
/// The content type is the one recorded when the file was stored, never a
/// guess from the bytes (`design/05_non_functional.md` §6.4).
async fn fetch_attachment(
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

    let node = match db.readable_attachment(&caller.context, &id).await {
        Ok(node) => node,
        // The same refusal whether it is missing or out of reach
        // (`design/08_authz.md` §11).
        Err(error) => return refuse(StatusCode::FORBIDDEN, &error.to_string()),
    };
    let content = match storage.read_file(&node.fs_path).await {
        Ok(content) => content,
        Err(error) => {
            // どの経路が読めなかったのかを残す。「見つかりません」だけでは、
            // 保存先が変わったのか、書けていなかったのか、名前が食い違って
            // いるのかを後から見分けられない。**中身は残さない**
            // （`design/05_non_functional.md` §8）。
            warn!(
                path = %node.fs_path,
                %error,
                "添付の実体を読めませんでした"
            );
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

/// Which space a listener is watching, and which listening it is.
#[derive(Debug, Deserialize)]
struct StreamTarget {
    space: String,
    /// The page's name for this listening, so it can end it by name.
    #[serde(default)]
    feed: String,
}

/// The listenings that can still be ended by name.
static LISTENINGS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, tokio::sync::watch::Sender<bool>>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Which listening is ending.
///
/// A type of its own: the beacon sends only the name, and reusing the stream's
/// shape would demand a space it has no reason to repeat — the request would be
/// refused and **the leaving would never arrive**.
#[derive(Debug, Deserialize)]
struct LeaveTarget {
    feed: String,
}

/// End one listening, named by the page that opened it (`/chat/leave`).
///
/// Answers the same way whether or not the name is known: the caller is telling
/// us something, not asking.
async fn leave(Query(target): Query<LeaveTarget>) -> Response {
    if let Ok(mut held) = LISTENINGS.lock() {
        if let Some(stop) = held.remove(&target.feed) {
            let _ = stop.send(true);
            tracing::info!(feed = %target.feed, "Chatの生配信に離脱を伝えられました");
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

/// The live feed of one space (`design/09_runtime_spec.md` §4.4).
///
/// Each event carries only the space identifier: the browser re-reads the
/// conversation through the ordinary server function, which applies the
/// permission check afresh. Nothing that has not been checked is ever pushed
/// down this connection.
///
/// The connection is opened only for someone who may see the space at that
/// moment, and each event is gated again — a membership lost mid-connection
/// stops the events rather than waiting for a reconnect.
async fn stream(
    State(state): State<AppState>,
    Query(target): Query<StreamTarget>,
    headers: HeaderMap,
) -> Response {
    let db = state.db.clone();
    let caller = match caller(&db, &headers).await {
        Ok(caller) => caller,
        Err(response) => return response,
    };
    let Ok(space) = ChatSpaceId::parse(&target.space) else {
        return refuse(StatusCode::BAD_REQUEST, cobalt_core::messages::INVALID_ID);
    };
    if db
        .require_visible_space(&caller.context, &space)
        .await
        .is_err()
    {
        return refuse(StatusCode::FORBIDDEN, cobalt_core::messages::FORBIDDEN);
    }

    let feed = state.chat_feed.subscribe();
    let user = caller.user.clone();
    let (stop, leaving) = tokio::sync::watch::channel(false);
    if !target.feed.is_empty() {
        if let Ok(mut held) = LISTENINGS.lock() {
            // 同じ名前で開き直されたら、前のものは終わらせる。
            if let Some(previous) = held.insert(target.feed.clone(), stop) {
                let _ = previous.send(true);
            }
        }
    }
    let open = OPEN_FEEDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    tracing::info!(open, space = %space.as_str(), "Chatの生配信を1本開きました");
    Sse::new(space_events(db, feed, space, user, leaving))
        .keep_alive(KeepAlive::new().interval(KEEPALIVE))
        .into_response()
}

/// Turn the process-wide feed into the events one listener should receive.
fn space_events(
    db: cobalt_db::Db,
    feed: tokio::sync::broadcast::Receiver<ChatSpaceId>,
    space: ChatSpaceId,
    user: cobalt_core::ids::UserId,
    mut leaving: tokio::sync::watch::Receiver<bool>,
) -> impl Stream<Item = Result<Event, Infallible>> {
    use tokio_stream::wrappers::BroadcastStream;
    use tokio_stream::StreamExt;

    let watched = space.clone();
    // ストリームと一緒に落ちる。閉じた本数を数えるため。
    let guard = std::sync::Arc::new(FeedGuard);
    // 決まった時間で切り上げる。相手が去ったまま握られている接続を、
    // いつまでも抱え込まないため（`FEED_LIFETIME`）。
    // 終わる合図は2つ——頁からの離脱と、握られたままの接続を切り上げる寿命。
    let ending = Box::pin(async move {
        let over = tokio::time::sleep(FEED_LIFETIME);
        tokio::pin!(over);
        loop {
            tokio::select! {
                () = &mut over => return,
                changed = leaving.changed() => match changed {
                    Ok(()) if *leaving.borrow() => return,
                    Ok(()) => continue,
                    Err(_) => return,
                },
            }
        }
    });
    let events = BroadcastStream::new(feed)
        .filter_map(move |changed| {
            let changed = changed.ok()?;
            if changed != watched {
                return None;
            }
            Some(Ok(Event::default()
                .event("space-changed")
                .data(changed.as_str())))
        })
        // The permission is re-read per event rather than trusted from connect
        // time; `then` keeps the stream in order while that query runs.
        .then(move |event| {
            let db = db.clone();
            let user = user.clone();
            let space = space.clone();
            let guard = std::sync::Arc::clone(&guard);
            async move {
                let _ = &guard;
                let allowed = match db.auth_context(&user).await {
                    Ok(context) => db.require_visible_space(&context, &space).await.is_ok(),
                    Err(_) => false,
                };
                if allowed {
                    event
                } else {
                    // Say nothing rather than close: the browser keeps the
                    // connection and simply stops being told about this space,
                    // and its next read of the list drops it (E-06-26).
                    Ok(Event::default().comment("skipped"))
                }
            }
        });

    // `tokio_stream` と `futures` の双方が同じ名前の拡張を持つので、
    // どちらの `take_until` かを名前で示す。
    futures::stream::StreamExt::take_until(events, ending)
}

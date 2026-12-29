//! What the media server tells us (`design/09_runtime_spec.md` §6.2).
//!
//! The lifecycle of a meeting is driven from here rather than from the screen,
//! because the media server is the only party that knows when somebody's
//! browser actually went away. A person closing a laptop lid sends no message.
//!
//! Two rules hold this route together.
//!
//! **Nothing is believed without a signature.** The request arrives from
//! outside with no session behind it, so the signature is the only thing
//! separating it from anyone who can reach the port. An unverifiable request
//! is dropped, and the sender is told nothing that would help them try again.
//!
//! **A late notification cannot reopen a closed meeting.** They arrive out of
//! order under load, and `set_meeting_status` refuses to move a meeting out of
//! `ended` — so the ordering does not have to be trusted.

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use cobalt_app::state::AppState;
use cobalt_core::ids::{MeetingId, UserId};
use cobalt_core::media::verify_notification;
use cobalt_core::models::meeting::MeetingStatus;
use serde::Deserialize;
use tracing::{debug, warn};

/// The route, mounted under `/meeting`.
pub fn router(state: AppState) -> axum::Router<leptos::config::LeptosOptions> {
    use axum::routing::post;

    axum::Router::new()
        .route("/meeting/events", post(events))
        .with_state(state)
}

/// One notification, in as much detail as is used.
///
/// Everything else the media server sends is ignored on purpose: a field read
/// here is a field that has to keep meaning the same across upgrades.
#[derive(Debug, Deserialize)]
struct Event {
    #[serde(default)]
    event: String,
    #[serde(default)]
    room: Option<Room>,
    #[serde(default)]
    participant: Option<Participant>,
    /// Present on the recording notifications.
    #[serde(default, alias = "egressInfo")]
    egress_info: Option<EgressInfo>,
}

#[derive(Debug, Deserialize)]
struct Room {
    /// The meeting identifier, which is what the room was named on creation.
    #[serde(default)]
    name: String,
}

/// The part of an `egress_ended` notification that matters (§6.5).
#[derive(Debug, Deserialize)]
struct EgressInfo {
    #[serde(default, alias = "roomName")]
    room_name: String,
    #[serde(default, alias = "fileResults")]
    file_results: Vec<FileResult>,
    /// `EGRESS_COMPLETE`, `EGRESS_ABORTED`, `EGRESS_FAILED`, …
    #[serde(default)]
    status: String,
    /// The media server's own words when it did not finish.
    #[serde(default)]
    error: String,
}

#[derive(Debug, Deserialize)]
struct FileResult {
    #[serde(default)]
    filename: String,
}

#[derive(Debug, Deserialize)]
struct Participant {
    /// Whatever went into the join token's `sub` — a cobalt user id (§6.3).
    #[serde(default)]
    identity: String,
}

/// Receive one notification.
///
/// Always answers `204` once the signature holds, whatever the body turned out
/// to describe. An event about a meeting that no longer exists is not the
/// sender's problem to solve, and retries would not help.
async fn events(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let Ok(setting) = state.db.system_setting().await else {
        // 設定が読めない状態で受けても、正しさを確かめようがない。
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Some(secret) = setting
        .media_server_secret_enc
        .as_ref()
        .and_then(|sealed| state.cipher.open(sealed).ok())
    else {
        warn!("メディアサーバの秘密が無いため、通知を確かめられません");
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };

    let authorization = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if let Err(refused) = verify_notification(authorization, &body, &secret, Utc::now().timestamp())
    {
        // 何が悪かったかは伝えない。総当たりの手がかりになる（08 §11）。
        warn!(?refused, "確かめられない通知を破棄しました");
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let Ok(event) = serde_json::from_slice::<Event>(&body) else {
        warn!("通知の中身を読めませんでした");
        return StatusCode::NO_CONTENT.into_response();
    };
    apply(&state, &event).await;
    StatusCode::NO_CONTENT.into_response()
}

/// Move cobalt's own records to match what happened.
async fn apply(state: &AppState, event: &Event) {
    if event.event == "egress_ended" {
        take_recording(state, event).await;
        return;
    }
    let Some(meeting) = event
        .room
        .as_ref()
        .and_then(|room| MeetingId::parse(&room.name).ok())
    else {
        // cobalt が作っていない部屋。同じサーバを他と共有している場合に起きる。
        debug!(event = %event.event, "cobalt の会議ではない通知を読み飛ばしました");
        return;
    };
    let now = Utc::now();

    match event.event.as_str() {
        "room_started" | "participant_joined" => {
            // 最初の1人が入った時点で始まる（§6.2）。二度目以降は
            // started_at を書き換えないので、繰り返し届いても差し支えない。
            let _ = state
                .db
                .set_meeting_status(&meeting, MeetingStatus::Active, now)
                .await;
        }
        "room_finished" => {
            let _ = state
                .db
                .set_meeting_status(&meeting, MeetingStatus::Ended, now)
                .await;
        }
        "participant_left" => {
            let Some(user) = event
                .participant
                .as_ref()
                .and_then(|participant| UserId::parse(&participant.identity).ok())
            else {
                return;
            };
            let _ = state.db.mark_left(&meeting, &user, now).await;
        }
        other => debug!(event = %other, "扱わない通知です"),
    }
}

/// Take delivery of a finished recording (§6.5).
///
/// Driven by the notification rather than by the request that stopped it: the
/// file does not exist yet when `StopEgress` answers, and a meeting can end
/// while a recording is still being written out.
async fn take_recording(state: &AppState, event: &Event) {
    let Some(info) = event.egress_info.as_ref() else {
        return;
    };
    let Ok(id) = MeetingId::parse(&info.room_name) else {
        debug!("cobalt の会議ではない録画を読み飛ばしました");
        return;
    };
    let Ok(Some(meeting)) = state.db.find_meeting(&id).await else {
        warn!(meeting = %info.room_name, "録画の会議が見つかりません");
        return;
    };
    let Ok(setting) = state.db.system_setting().await else {
        return;
    };
    let storage = state.storage.read().await;
    let Some(storage) = storage.as_ref() else {
        warn!("Webストレージが未設定のため、録画を保存できません");
        return;
    };

    // 書き出しが成らなかった録画。ファイル名は載っていても実体は無い
    // （実機 2026-12-29：誰も映像を出さないうちに停止 → `EGRESS_ABORTED`
    // "Start signal not received"。取りに行って「見つからない」と言うより、
    // 始まらなかったと伝える）。
    if matches!(
        info.status.as_str(),
        "EGRESS_ABORTED" | "EGRESS_FAILED" | "EGRESS_LIMIT_REACHED"
    ) || !info.error.is_empty()
    {
        let reason = if info.error.contains("Start signal not received") {
            "映像も音声も出ないうちに止めたため、録画は始まりませんでした".to_string()
        } else if info.error.is_empty() {
            format!(
                "メディアサーバが録画を完了しませんでした（{}）",
                info.status
            )
        } else {
            format!("メディアサーバが録画を完了しませんでした（{}）", info.error)
        };
        warn!(meeting = %id.as_str(), status = %info.status, error = %info.error,
              "録画が残りませんでした");
        notify_host(state, &meeting, &reason).await;
        return;
    }

    for file in &info.file_results {
        if file.filename.is_empty() {
            continue;
        }
        if let Err(reason) = cobalt_app::recording_service::import(
            &state.db,
            storage,
            &setting,
            &meeting,
            &file.filename,
        )
        .await
        {
            // 開催者に伝える経路は通知（§6.5 step 6）。ここでは記録に残す。
            warn!(meeting = %id.as_str(), file = %file.filename, %reason,
                  "録画を保存できませんでした");
            notify_host(state, &meeting, &reason).await;
        }
    }
}

/// Tell the host a recording did not survive (§6.5 step 6).
async fn notify_host(
    state: &AppState,
    meeting: &cobalt_core::models::meeting::Meeting,
    reason: &str,
) {
    use cobalt_core::models::notification::{NotificationCategory, NotificationSource};
    use cobalt_db::NewNotification;

    let summary = format!(
        "「{}」の録画を保存できませんでした（{reason}）",
        meeting.title
    );
    let _ = state
        .db
        .notify(
            std::slice::from_ref(&meeting.host),
            &NewNotification {
                category: NotificationCategory::System,
                source_kind: NotificationSource::Meeting,
                source: meeting.id.as_str(),
                actor: None,
                summary: &summary,
            },
        )
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 実物の LiveKit が送った通知。`cobalt-core` の署名試験と同じもの。
    const REAL: &str = include_str!("../../cobalt-core/tests/livekit_notification.json");

    #[test]
    fn a_real_notification_reads() {
        let event: Event = serde_json::from_str(REAL).expect("実物が読める");
        assert_eq!(event.event, "room_started");
        assert_eq!(
            event.room.as_ref().map(|room| room.name.as_str()),
            Some("fixture")
        );
    }

    #[test]
    fn a_room_that_is_not_a_meeting_is_not_mistaken_for_one() {
        // 実物の部屋名は cobalt の会議IDではない。同じサーバを他と分け合う場合に
        // 起きる形であり、読み飛ばせることがそのまま試験になる。
        let event: Event = serde_json::from_str(REAL).expect("読める");
        let name = event.room.expect("部屋がある").name;
        assert!(MeetingId::parse(&name).is_err());
    }

    #[test]
    fn a_meeting_room_gives_up_its_identifier() {
        let body = REAL.replace("\"name\":\"fixture\"", "\"name\":\"MEET-ABCD1234\"");
        let event: Event = serde_json::from_str(&body).expect("読める");
        let name = event.room.expect("部屋がある").name;
        assert_eq!(
            MeetingId::parse(&name)
                .expect("会議IDとして読める")
                .as_str(),
            "MEET-ABCD1234"
        );
    }

    #[test]
    fn a_notification_missing_everything_is_still_readable() {
        // 知らない種類の通知でも、落ちずに読み飛ばせること。
        let event: Event = serde_json::from_str("{}").expect("空でも読める");
        assert!(event.event.is_empty());
        assert!(event.room.is_none());
        assert!(event.participant.is_none());
    }

    #[test]
    fn a_participant_carries_the_user_id_we_put_in_the_token() {
        let body = r#"{"event":"participant_left",
            "room":{"name":"MEET-ABCD1234"},
            "participant":{"identity":"USER-ABCD1234"}}"#;
        let event: Event = serde_json::from_str(body).expect("読める");
        let identity = event.participant.expect("参加者がいる").identity;
        assert_eq!(
            UserId::parse(&identity)
                .expect("ユーザIDとして読める")
                .as_str(),
            "USER-ABCD1234"
        );
    }
}

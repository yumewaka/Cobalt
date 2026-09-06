//! 会議の録画（`design/09_runtime_spec.md` §6.5）.
//!
//! Recording happens on the media server, not in anybody's browser: it must
//! not depend on one participant's machine staying awake, and §6.1 puts what
//! happens inside the room on that side of the line.
//!
//! So cobalt does three things and no more — ask for recording to start, ask
//! for it to stop, and take delivery of the file afterwards. **Whether a
//! recording is running is never stored.** The media server knows, and a
//! second copy of that answer would sooner or later disagree with it; asking
//! costs one request.
//!
//! The file arrives through a directory both sides can see. The two of them
//! may know that directory by different names — a recorder in a container has
//! its own mount points — which is why the setting has two halves and why
//! `import` reads by basename rather than by the path the recorder reported.

use std::path::{Path, PathBuf};

use cobalt_core::ids::MeetingId;
use cobalt_core::media::recorder_token;
use cobalt_core::models::meeting::{Meeting, ParticipantState};
use cobalt_core::models::system::SystemSetting;
use cobalt_db::{Db, SecretCipher};
use cobalt_storage::StorageRoot;
use tracing::{info, warn};

/// How long a recorder token lives. Long enough for one call.
const TOKEN_TTL_SECONDS: i64 = 300;

/// Where the media server's HTTP interface sits, given the address the clients
/// were told to use.
///
/// The two differ only by scheme: participants connect over a WebSocket, and
/// the control interface is the same host over HTTP.
fn api_base(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    if let Some(rest) = url.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if let Some(rest) = url.strip_prefix("ws://") {
        format!("http://{rest}")
    } else {
        url.to_string()
    }
}

/// The name a recording is given while it is being made.
///
/// The meeting is in it so that a directory of them can be read by eye, and
/// the moment is in it so that a second recording of the same meeting does not
/// land on the first.
#[must_use]
pub fn file_name(meeting: &MeetingId, started: chrono::DateTime<chrono::Utc>) -> String {
    format!(
        "{}-{}.mp4",
        meeting.as_str(),
        started.format("%Y%m%d_%H%M%S")
    )
}

/// What the settings must hold before recording can be asked for.
///
/// Deliberately not `Debug`: it holds a token, and a type that can be printed
/// eventually is printed (`design/05_non_functional.md` §8).
struct Reachable {
    base: String,
    token: String,
    egress_dir: String,
}

/// Read the settings, or say what is missing.
fn reachable(setting: &SystemSetting, cipher: &SecretCipher) -> Result<Reachable, String> {
    if !setting.recording_enabled {
        return Err("録画は許可されていません".to_string());
    }
    let url = setting
        .media_server_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .ok_or("Web会議を利用できません")?;
    let api_key = setting
        .media_server_api_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .ok_or("Web会議を利用できません")?;
    let secret = setting
        .media_server_secret_enc
        .as_ref()
        .ok_or("Web会議を利用できません")?;
    let secret = cipher
        .open(secret)
        .map_err(|_| "メディアサーバの設定を読み取れません".to_string())?;
    let egress_dir = setting
        .recording_egress_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .ok_or("録画の書き出し先が設定されていません")?;

    Ok(Reachable {
        base: api_base(url),
        token: recorder_token(
            api_key,
            &secret,
            chrono::Utc::now().timestamp(),
            TOKEN_TTL_SECONDS,
        ),
        egress_dir: egress_dir.trim_end_matches('/').to_string(),
    })
}

/// Ask the media server to begin recording (`design/09_runtime_spec.md` §6.5).
///
/// # Errors
/// The wording to show, when the settings are incomplete or the media server
/// refuses.
pub async fn start(
    setting: &SystemSetting,
    cipher: &SecretCipher,
    meeting: &MeetingId,
) -> Result<String, String> {
    let ready = reachable(setting, cipher)?;
    let name = file_name(meeting, chrono::Utc::now());
    let body = serde_json::json!({
        "room_name": meeting.as_str(),
        "layout": "grid",
        "file_outputs": [{ "filepath": format!("{}/{name}", ready.egress_dir) }],
    });

    let answered = call(&ready, "livekit.Egress/StartRoomCompositeEgress", &body).await?;
    let egress = answered
        .get("egressId")
        .or_else(|| answered.get("egress_id"))
        .and_then(serde_json::Value::as_str)
        .ok_or("録画を開始できませんでした")?;
    info!(meeting = %meeting.as_str(), %egress, "録画を開始しました");
    Ok(egress.to_string())
}

/// Ask for recording to stop.
///
/// The identifier is looked up rather than remembered: the media server is the
/// authority for what is running (§6.1).
///
/// # Errors
/// The wording to show.
pub async fn stop(
    setting: &SystemSetting,
    cipher: &SecretCipher,
    meeting: &MeetingId,
) -> Result<(), String> {
    let ready = reachable(setting, cipher)?;
    let Some(egress) = running(&ready, meeting).await? else {
        return Err("録画は行われていません".to_string());
    };
    call(
        &ready,
        "livekit.Egress/StopEgress",
        &serde_json::json!({ "egress_id": egress }),
    )
    .await?;
    info!(meeting = %meeting.as_str(), %egress, "録画を停止しました");
    Ok(())
}

/// Whether a recording is running for this meeting right now.
///
/// # Errors
/// The wording to show.
pub async fn is_running(
    setting: &SystemSetting,
    cipher: &SecretCipher,
    meeting: &MeetingId,
) -> Result<bool, String> {
    let ready = reachable(setting, cipher)?;
    Ok(running(&ready, meeting).await?.is_some())
}

/// The identifier of the recording in progress, if there is one.
async fn running(ready: &Reachable, meeting: &MeetingId) -> Result<Option<String>, String> {
    let answered = call(
        ready,
        "livekit.Egress/ListEgress",
        &serde_json::json!({ "room_name": meeting.as_str(), "active": true }),
    )
    .await?;
    Ok(answered
        .get("items")
        .and_then(serde_json::Value::as_array)
        .and_then(|items| items.first())
        .and_then(|item| {
            item.get("egressId")
                .or_else(|| item.get("egress_id"))
                .and_then(serde_json::Value::as_str)
        })
        .map(str::to_string))
}

/// One call to the media server's control interface.
async fn call(
    ready: &Reachable,
    method: &str,
    body: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let response = reqwest::Client::new()
        .post(format!("{}/twirp/{method}", ready.base))
        .bearer_auth(&ready.token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(serde_json::to_vec(body).unwrap_or_default())
        .send()
        .await
        .map_err(|_| "メディアサーバへ接続できません".to_string())?;

    if !response.status().is_success() {
        // 本文には内部の事情が入りうるのでログにとどめ、画面には出さない。
        let detail = response.text().await.unwrap_or_default();
        warn!(%method, detail = %detail.chars().take(200).collect::<String>(),
              "メディアサーバが要求を拒みました");
        return Err("メディアサーバが要求を拒みました".to_string());
    }
    let body = response
        .text()
        .await
        .map_err(|_| "メディアサーバの応答を読み取れません".to_string())?;
    serde_json::from_str(&body).map_err(|_| "メディアサーバの応答を読み取れません".to_string())
}

/// Take delivery of a finished recording (`design/09_runtime_spec.md` §6.5).
///
/// Reads the file out of the shared directory, puts it in the meeting's own
/// folder under the organization, and gives the host editing rights and every
/// admitted participant viewing rights.
///
/// Nothing is written to the database unless the bytes actually arrive. A
/// node with no file behind it shows in the listing as a recording that cannot
/// be played, which is worse than the recording plainly being absent.
///
/// # Errors
/// The wording to show the host.
pub async fn import(
    db: &Db,
    storage: &StorageRoot,
    setting: &SystemSetting,
    meeting: &Meeting,
    reported: &str,
) -> Result<(), String> {
    let exchange = setting
        .recording_exchange_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .ok_or("録画の受け渡し先が設定されていません")?;

    // 相手が言ってきた場所ではなく、こちらが見えている場所で探す。
    // 容器の割り当てが違えば、同じファイルでもパスが違う。
    let name = Path::new(reported)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("録画のファイル名を読み取れません")?;
    let source = PathBuf::from(exchange).join(name);

    let content = tokio::fs::read(&source).await.map_err(|error| {
        warn!(path = %source.display(), %error, "録画を取り出せませんでした");
        "録画を取り出せませんでした".to_string()
    })?;
    if content.is_empty() {
        return Err("録画が空でした".to_string());
    }

    let node = db
        .store_meeting_recording(meeting, name, &content, storage)
        .await
        .map_err(|error| {
            warn!(%error, "録画を保存できませんでした");
            error.to_string()
        })?;

    // 保存できたら、受け渡し先からは消す。二重に容量を使わない。
    if let Err(error) = tokio::fs::remove_file(&source).await {
        warn!(path = %source.display(), %error, "受け渡しの録画を消せませんでした");
    }
    info!(meeting = %meeting.id.as_str(), node = %node.as_str(), "録画を保存しました");
    Ok(())
}

/// Who should be able to see a recording once it is saved (§6.5 step 5).
#[must_use]
pub fn viewers(
    participations: &[cobalt_core::models::meeting::MeetingParticipation],
) -> Vec<cobalt_core::ids::UserId> {
    participations
        .iter()
        // 許可された相手だけ。待機のまま終わった人や拒否された人は含めない。
        .filter(|record| {
            matches!(
                record.state,
                ParticipantState::Admitted | ParticipantState::Left
            )
        })
        .map(|record| record.user.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    #[test]
    fn the_control_interface_is_the_same_host_over_http() {
        assert_eq!(api_base("ws://127.0.0.1:7880"), "http://127.0.0.1:7880");
        assert_eq!(
            api_base("wss://media.example.jp"),
            "https://media.example.jp"
        );
        // 末尾の / が二重にならないこと。
        assert_eq!(api_base("ws://host:7880/"), "http://host:7880");
        // 既に http なら触らない。
        assert_eq!(
            api_base("https://media.example.jp"),
            "https://media.example.jp"
        );
    }

    #[test]
    fn a_recording_is_named_for_its_meeting_and_its_moment() {
        let at = chrono::Utc.with_ymd_and_hms(2026, 8, 15, 9, 30, 0).unwrap();
        let name = file_name(&MeetingId::parse("MEET-ABCD1234").expect("読める"), at);
        assert_eq!(name, "MEET-ABCD1234-20260815_093000.mp4");
    }

    #[test]
    fn two_recordings_of_one_meeting_do_not_collide() {
        let meeting = MeetingId::parse("MEET-ABCD1234").expect("読める");
        let first = chrono::Utc.with_ymd_and_hms(2026, 8, 15, 9, 30, 0).unwrap();
        let second = chrono::Utc.with_ymd_and_hms(2026, 8, 15, 10, 0, 0).unwrap();
        assert_ne!(file_name(&meeting, first), file_name(&meeting, second));
    }

    #[test]
    fn recording_has_to_be_allowed_before_it_can_be_asked_for() {
        let cipher = SecretCipher::new("test-key-for-recording");
        let mut setting = cobalt_core::models::system::SystemSetting::defaults(
            cobalt_core::models::common::Meta::created(
                cobalt_core::models::common::ActorRef::System,
                chrono::Utc::now(),
            ),
        );
        setting.recording_enabled = false;
        assert_eq!(
            reachable(&setting, &cipher).err().as_deref(),
            Some("録画は許可されていません")
        );
    }

    #[test]
    fn a_recording_without_a_place_to_write_is_refused_before_anything_starts() {
        let cipher = SecretCipher::new("test-key-for-recording");
        let mut setting = cobalt_core::models::system::SystemSetting::defaults(
            cobalt_core::models::common::Meta::created(
                cobalt_core::models::common::ActorRef::System,
                chrono::Utc::now(),
            ),
        );
        setting.media_server_url = Some("ws://127.0.0.1:7880".to_string());
        setting.media_server_api_key = Some("cobalt".to_string());
        setting.media_server_secret_enc = Some(cipher.seal("secret").expect("seal"));
        // 書き出し先だけが無い。始めてから気づくと、録画が失われる。
        assert_eq!(
            reachable(&setting, &cipher).err().as_deref(),
            Some("録画の書き出し先が設定されていません")
        );
    }
}

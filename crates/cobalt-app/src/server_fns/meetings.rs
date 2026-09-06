//! Web会議（F-11, screens S-10）.
//!
//! The rule that shapes this module is `design/09_runtime_spec.md` §6.4: a
//! credential is minted only for someone already entitled to enter, and a
//! guest who is still waiting gets nothing. So the entitlement is worked out
//! again inside [`join_meeting`] rather than trusted from whatever the lobby
//! decided a moment earlier — the host may have refused in between
//! (`design/05_non_functional.md` §6.3).
//!
//! Tokens are never logged and never rendered into a page. They travel as the
//! answer to a call the participant made, and nowhere else
//! (`design/05_non_functional.md` §8).

use leptos::prelude::*;

use crate::server_fns::views::{GuestRequestView, JoinGrantView, MeetingLobbyView, MeetingRowView};

/// Create a meeting (E-10-01).
#[server(CreateMeeting, "/api")]
pub async fn create_meeting(title: String) -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;

    let context = require_context().await?;
    let title = title.trim().to_string();
    if title.is_empty() || title.chars().count() > 200 {
        return Err(ServerFnError::new("会議名は200文字以内で入力してください"));
    }
    let app = state();

    // 録画の置き場を先に作る（E-10-01）。作れないまま会議だけできると、
    // 録画のときになって初めて失敗する。
    let roots = app
        .db
        .storage_roots(&context, false)
        .await
        .map_err(to_server_error)?;
    // 個人用領域も root として返る（`storage_roots`）。録画は組織の下に置くと
    // 決まっているので、役割で選ぶ（`design/07_data_model.md` §7.3）。
    let Some(root) = roots
        .into_iter()
        .find(|node| node.node_role == cobalt_core::models::storage::NodeRole::OrgRoot)
    else {
        return Err(ServerFnError::new(
            "Webストレージが未設定のため、会議を作成できません",
        ));
    };
    let storage = app.storage.read().await;
    let Some(storage) = storage.as_ref() else {
        return Err(ServerFnError::new(
            "Webストレージが未設定のため、会議を作成できません",
        ));
    };

    // 組織 root には必ず組織が付く。付いていなければ会議の置き場が決まらない。
    let Some(organization) = root.organization.clone() else {
        return Err(ServerFnError::new(
            "Webストレージが未設定のため、会議を作成できません",
        ));
    };
    let meeting_id = cobalt_core::ids::MeetingId::generate();
    let directory = app
        .db
        .create_meeting_directory(&context, &root.id, meeting_id.as_str(), storage)
        .await
        .map_err(to_server_error)?;

    let meeting = app
        .db
        .create_meeting(&context, meeting_id, organization, &title, directory.id)
        .await
        .map_err(to_server_error)?;
    Ok(meeting.id.as_str().to_string())
}

/// The meetings this person can reach (S-10-1).
#[server(MyMeetings, "/api")]
pub async fn my_meetings() -> Result<Vec<MeetingRowView>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::to_server_error;

    let context = require_context().await?;
    let app = state();
    let meetings = app
        .db
        .meetings_for(&context.user)
        .await
        .map_err(to_server_error)?;

    Ok(meetings
        .into_iter()
        .map(|meeting| MeetingRowView {
            is_host: meeting.host == context.user,
            meeting_id: meeting.id.as_str().to_string(),
            title: meeting.title.clone(),
            status: status_word(meeting.status).to_string(),
            join_url_token: meeting.join_url_token,
        })
        .collect())
}

/// Open the lobby (E-10-03〜E-10-06).
///
/// Takes either the identifier from the listing or the value out of a join
/// URL. Someone arriving by URL who was not invited becomes a waiting guest
/// here, and the host is told (E-10-05).
#[server(OpenMeeting, "/api")]
pub async fn open_meeting(reference: String) -> Result<MeetingLobbyView, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{actor_label, to_server_error};
    use cobalt_core::models::meeting::ParticipantState;
    use cobalt_db::Db;

    let context = require_context().await?;
    let app = state();
    let reference = reference.trim();

    // まず参加URLの値として引き、だめなら識別子として引く。順序に意味は無いが、
    // 見つからないときの応答は同じにする（08 §11）。
    let found = match app
        .db
        .find_meeting_by_token(reference)
        .await
        .map_err(to_server_error)?
    {
        Some(meeting) => Some(meeting),
        None => match cobalt_core::ids::MeetingId::parse(reference) {
            Ok(id) => app.db.find_meeting(&id).await.map_err(to_server_error)?,
            Err(_) => None,
        },
    };
    let Some(meeting) = found else {
        return Err(ServerFnError::new(cobalt_core::messages::NOT_FOUND));
    };

    let standing = Db::standing_in(&meeting, &context.user);
    let participation = app
        .db
        .enter_meeting(&meeting, &context.user, standing)
        .await
        .map_err(to_server_error)?;

    if participation.state == ParticipantState::Waiting {
        notify_host(&app.db, &meeting, &context.user).await;
    }

    let setting = app.db.system_setting().await.map_err(to_server_error)?;
    Ok(MeetingLobbyView {
        meeting_id: meeting.id.as_str().to_string(),
        title: meeting.title.clone(),
        host_name: actor_label(&app.db, &meeting.host).await?,
        standing: standing_word(standing).to_string(),
        state: state_word(participation.state).to_string(),
        status: status_word(meeting.status).to_string(),
        media_configured: setting
            .media_server_url
            .as_deref()
            .is_some_and(|url| !url.trim().is_empty())
            && setting.media_server_secret_enc.is_some(),
        relay_configured: !setting.turn_endpoints.is_empty() && setting.turn_secret_enc.is_some(),
    })
}

/// Hand over what is needed to enter the room (§6.3, §6.4).
///
/// Refuses a waiting guest. The check is made here, against the record as it
/// stands right now, because the lobby's answer may be seconds old and the
/// host may have decided since.
#[server(JoinMeeting, "/api")]
pub async fn join_meeting(meeting_id: String) -> Result<JoinGrantView, ServerFnError> {
    use crate::meeting_service::grant;
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::ids::MeetingId;
    use cobalt_core::models::meeting::{MeetingStatus, ParticipantState};

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&meeting_id, MeetingId::parse)?;
    let Some(meeting) = app.db.find_meeting(&id).await.map_err(to_server_error)? else {
        return Err(ServerFnError::new(cobalt_core::messages::NOT_FOUND));
    };
    if meeting.status == MeetingStatus::Ended {
        return Err(ServerFnError::new("この会議は終了しています"));
    }

    let participation = app
        .db
        .find_participation(&id, &context.user)
        .await
        .map_err(to_server_error)?;
    // 許可されている記録が無ければ渡さない。待機も拒否も、ここでは同じ扱い。
    let admitted = participation
        .as_ref()
        .is_some_and(|record| record.state == ParticipantState::Admitted);
    if !admitted {
        return Err(ServerFnError::new(cobalt_core::messages::FORBIDDEN));
    }

    let setting = app.db.system_setting().await.map_err(to_server_error)?;
    let display_name = actor_label(&app.db, &context.user).await?;
    grant(
        &setting,
        &app.cipher,
        context.user.as_str(),
        &display_name,
        meeting.id.as_str(),
        chrono::Utc::now().timestamp(),
    )
    .map_err(|refused| ServerFnError::new(refused.message()))
}

/// Guests waiting on the host's decision (C-10-15).
#[server(GuestRequests, "/api")]
pub async fn guest_requests(meeting_id: String) -> Result<Vec<GuestRequestView>, ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::ids::MeetingId;
    use cobalt_core::models::meeting::ParticipantState;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&meeting_id, MeetingId::parse)?;
    let Some(meeting) = app.db.find_meeting(&id).await.map_err(to_server_error)? else {
        return Err(ServerFnError::new(cobalt_core::messages::NOT_FOUND));
    };
    if meeting.host != context.user {
        // 開催者以外には、待っている人がいるかどうかも伝えない。
        return Err(ServerFnError::new(cobalt_core::messages::FORBIDDEN));
    }

    let mut waiting = Vec::new();
    for participation in app
        .db
        .list_participations(&id)
        .await
        .map_err(to_server_error)?
    {
        if participation.state == ParticipantState::Waiting {
            waiting.push(GuestRequestView {
                name: actor_label(&app.db, &participation.user).await?,
                user_id: participation.user.as_str().to_string(),
            });
        }
    }
    Ok(waiting)
}

/// The host's decision on a waiting guest (E-10-07, E-10-08).
#[server(DecideGuest, "/api")]
pub async fn decide_guest(
    meeting_id: String,
    user_id: String,
    admit: bool,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::{MeetingId, UserId};

    let context = require_context().await?;
    let app = state();
    let id = parse_id(&meeting_id, MeetingId::parse)?;
    let guest = parse_id(&user_id, UserId::parse)?;
    let Some(meeting) = app.db.find_meeting(&id).await.map_err(to_server_error)? else {
        return Err(ServerFnError::new(cobalt_core::messages::NOT_FOUND));
    };

    app.db
        .decide_guest(&meeting, &context.user, &guest, admit)
        .await
        .map_err(to_server_error)?;
    Ok(())
}

// --- 内側の道具 ------------------------------------------------------------

#[cfg(feature = "ssr")]
const fn status_word(status: cobalt_core::models::meeting::MeetingStatus) -> &'static str {
    use cobalt_core::models::meeting::MeetingStatus;
    match status {
        MeetingStatus::Scheduled => "scheduled",
        MeetingStatus::Active => "active",
        MeetingStatus::Ended => "ended",
    }
}

#[cfg(feature = "ssr")]
const fn state_word(state: cobalt_core::models::meeting::ParticipantState) -> &'static str {
    use cobalt_core::models::meeting::ParticipantState;
    match state {
        ParticipantState::Waiting => "waiting",
        ParticipantState::Admitted => "admitted",
        ParticipantState::Rejected => "rejected",
        ParticipantState::Left => "left",
    }
}

#[cfg(feature = "ssr")]
const fn standing_word(standing: cobalt_db::Standing) -> &'static str {
    match standing {
        cobalt_db::Standing::Host => "host",
        cobalt_db::Standing::Invited => "invited",
        cobalt_db::Standing::Guest => "guest",
    }
}

/// Tell the host somebody is waiting (E-10-05, UC-02).
#[cfg(feature = "ssr")]
async fn notify_host(
    db: &cobalt_db::Db,
    meeting: &cobalt_core::models::meeting::Meeting,
    guest: &cobalt_core::ids::UserId,
) {
    use cobalt_core::models::notification::{NotificationCategory, NotificationSource};
    use cobalt_db::NewNotification;

    let summary = format!("「{}」への参加を求めています", meeting.title);
    // 通知に失敗しても待機そのものは成立する。開催者の画面にも一覧で出る。
    let _ = db
        .notify(
            std::slice::from_ref(&meeting.host),
            &NewNotification {
                category: NotificationCategory::MeetingGuestRequest,
                source_kind: NotificationSource::Meeting,
                source: meeting.id.as_str(),
                actor: Some(guest),
                summary: &summary,
            },
        )
        .await;
}

/// Start recording (`design/09_runtime_spec.md` §6.5).
///
/// The host's decision alone. A participant who could start one would be
/// recording the others without their say-so, and the badge that tells them
/// (`design/screen_meeting.md` §7) is the only warning they get.
#[server(StartRecording, "/api")]
pub async fn start_recording(meeting_id: String) -> Result<(), ServerFnError> {
    let (app, meeting) = host_of(&meeting_id).await?;
    let setting = app
        .db
        .system_setting()
        .await
        .map_err(crate::server_fns::support::to_server_error)?;
    crate::recording_service::start(&setting, &app.cipher, &meeting.id)
        .await
        .map(|_| ())
        .map_err(ServerFnError::new)
}

/// Stop recording, which is what makes the file appear (§6.5 step 1).
#[server(StopRecording, "/api")]
pub async fn stop_recording(meeting_id: String) -> Result<(), ServerFnError> {
    let (app, meeting) = host_of(&meeting_id).await?;
    let setting = app
        .db
        .system_setting()
        .await
        .map_err(crate::server_fns::support::to_server_error)?;
    crate::recording_service::stop(&setting, &app.cipher, &meeting.id)
        .await
        .map_err(ServerFnError::new)
}

/// The meeting, if the caller runs it.
///
/// Written once because both recording calls need exactly this, and a second
/// copy of a permission check is a second place for it to drift.
#[cfg(feature = "ssr")]
async fn host_of(
    meeting_id: &str,
) -> Result<
    (
        &'static crate::state::AppState,
        cobalt_core::models::meeting::Meeting,
    ),
    ServerFnError,
> {
    use crate::server_fns::guard::{require_context, state};
    use crate::server_fns::support::{parse_id, to_server_error};
    use cobalt_core::ids::MeetingId;

    let context = require_context().await?;
    let app = state();
    let id = parse_id(meeting_id, MeetingId::parse)?;
    let Some(meeting) = app.db.find_meeting(&id).await.map_err(to_server_error)? else {
        return Err(ServerFnError::new(cobalt_core::messages::NOT_FOUND));
    };
    if meeting.host != context.user {
        // 開催者以外には、その会議があることも伝えない。
        return Err(ServerFnError::new(cobalt_core::messages::FORBIDDEN));
    }
    Ok((app, meeting))
}

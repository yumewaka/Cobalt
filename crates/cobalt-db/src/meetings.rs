//! Web meetings and who took part (`design/09_runtime_spec.md` §6, screens S-10).
//!
//! The division of `§6.1` decides the shape of everything here: **cobalt holds
//! who may take part, and the media server holds who is currently connected.**
//! So there is no method for "is this person in the room" — that question goes
//! to the media server. What is stored is permission and its history.
//!
//! A meeting is reached two ways: by its identifier, from the listing, and by
//! the unguessable value in its join URL. Both are here, and they answer
//! differently: holding the URL is enough to *ask* to join, but never enough to
//! be admitted (`design/08_authz.md` §9).

use chrono::{DateTime, Utc};
use cobalt_core::authz::AuthContext;
use cobalt_core::ids::{MeetingId, OrganizationId, ParticipationId, StorageNodeId, UserId};
use cobalt_core::messages;
use cobalt_core::models::common::{ActorRef, Meta, PrincipalRef};
use cobalt_core::models::meeting::{
    Meeting, MeetingParticipation, MeetingStatus, ParticipantRole, ParticipantState,
};

use crate::error::{DbError, DbResult};
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// In what capacity someone may enter, worked out afresh on every request.
///
/// Not stored: a decision cached at invitation time would outlive the
/// invitation being withdrawn (`design/05_non_functional.md` §6.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Runs the meeting: admits guests, ends it, controls recording.
    Host,
    /// Invited beforehand; walks straight in.
    Invited,
    /// Holds the URL but was not invited. Waits for the host (E-10-05).
    Guest,
}

impl Standing {
    /// Whether a join token may be minted right now
    /// (`design/09_runtime_spec.md` §6.4 の表).
    #[must_use]
    pub const fn may_enter_now(self) -> bool {
        matches!(self, Self::Host | Self::Invited)
    }

    const fn role(self) -> ParticipantRole {
        match self {
            Self::Host => ParticipantRole::Host,
            Self::Invited => ParticipantRole::Invited,
            Self::Guest => ParticipantRole::Guest,
        }
    }
}

impl Db {
    /// Create a meeting (E-10-01).
    ///
    /// # Errors
    /// Propagates a database failure.
    /// The identifier is passed in rather than made here: the recording folder
    /// is named after it and has to exist first, so both sides must be talking
    /// about the same meeting. Generating one here as well produced a folder
    /// named after a meeting that did not exist.
    pub async fn create_meeting(
        &self,
        context: &AuthContext,
        id: MeetingId,
        organization: OrganizationId,
        title: &str,
        recording_dir: StorageNodeId,
    ) -> DbResult<Meeting> {
        let now = Utc::now();
        let meeting = Meeting {
            id,
            host: context.user.clone(),
            organization,
            title: title.trim().to_string(),
            // 参加URLに載る値。IDとは別に、推測できないものを使う（07 §7.3）。
            join_url_token: cobalt_core::ids::unguessable_token(),
            invited: Vec::new(),
            status: MeetingStatus::Scheduled,
            started_at: None,
            ended_at: None,
            recording_dir,
            recordings: Vec::new(),
            meta: Meta::created(ActorRef::User(context.user.clone()), now),
        };
        self.save_meeting(&meeting).await?;
        Ok(meeting)
    }

    /// Fetch a meeting by identifier.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn find_meeting(&self, id: &MeetingId) -> DbResult<Option<Meeting>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('meeting', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Fetch a meeting by the value in its join URL (E-10-04〜E-10-06).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn find_meeting_by_token(&self, token: &str) -> DbResult<Option<Meeting>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                // 束縛名に `token` は使えない。SurrealDB の予約変数と衝突する。
                "SELECT {SELECT_ID} FROM meeting WHERE join_url_token = $wanted LIMIT 1"
            ))
            .bind(("wanted", token.to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Work out in what capacity someone may enter.
    ///
    /// The meeting having ended is not represented here — that is the caller's
    /// check, because an ended meeting refuses everyone alike.
    #[must_use]
    pub fn standing_in(meeting: &Meeting, user: &UserId) -> Standing {
        if &meeting.host == user {
            return Standing::Host;
        }
        let invited = meeting.invited.iter().any(|principal| match principal {
            PrincipalRef::User(invitee) => invitee == user,
            // 部署・組織あての招待は S-05 が個人に展開して積むため、
            // ここでは個人だけを見る。
            _ => false,
        });
        if invited {
            Standing::Invited
        } else {
            Standing::Guest
        }
    }

    /// Record that someone is taking part, or is waiting to.
    ///
    /// Returns the participation as it now stands. Re-entering an existing
    /// meeting reuses the row rather than piling up a second one: a rejected
    /// guest who reloads the page must not become a fresh, undecided request.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn enter_meeting(
        &self,
        meeting: &Meeting,
        user: &UserId,
        standing: Standing,
    ) -> DbResult<MeetingParticipation> {
        let now = Utc::now();
        if let Some(mut existing) = self.find_participation(&meeting.id, user).await? {
            // 拒否された相手は、開催者が改めて許可するまで待機に戻さない。
            if existing.state == ParticipantState::Rejected {
                return Ok(existing);
            }
            if standing.may_enter_now() {
                existing.state = ParticipantState::Admitted;
                existing.joined_at.get_or_insert(now);
                existing.left_at = None;
            } else if existing.state == ParticipantState::Left {
                // 一度退出したゲストは、もう一度許可を求める。
                existing.state = ParticipantState::Waiting;
                existing.left_at = None;
            }
            existing.meta.touch(ActorRef::User(user.clone()), now);
            self.save_participation(&existing).await?;
            return Ok(existing);
        }

        let participation = MeetingParticipation {
            id: ParticipationId::generate(),
            meeting: meeting.id.clone(),
            user: user.clone(),
            role: standing.role(),
            state: if standing.may_enter_now() {
                ParticipantState::Admitted
            } else {
                ParticipantState::Waiting
            },
            joined_at: standing.may_enter_now().then_some(now),
            left_at: None,
            meta: Meta::created(ActorRef::User(user.clone()), now),
        };
        self.save_participation(&participation).await?;
        Ok(participation)
    }

    /// The host's answer to a waiting guest (E-10-07, E-10-08).
    ///
    /// # Errors
    /// [`DbError::Domain`] unless the actor runs the meeting, worded so that a
    /// stranger cannot tell a missing request from a forbidden one; the same
    /// when there is no such request.
    pub async fn decide_guest(
        &self,
        meeting: &Meeting,
        actor: &UserId,
        guest: &UserId,
        admit: bool,
    ) -> DbResult<MeetingParticipation> {
        if &meeting.host != actor {
            // 開催者以外には、その要求があるかどうかも伝えない（08 §11）。
            return Err(DbError::conflict(messages::FORBIDDEN));
        }
        let Some(mut participation) = self.find_participation(&meeting.id, guest).await? else {
            return Err(DbError::conflict(messages::NOT_FOUND));
        };
        let now = Utc::now();
        participation.state = if admit {
            participation.joined_at.get_or_insert(now);
            ParticipantState::Admitted
        } else {
            ParticipantState::Rejected
        };
        participation.meta.touch(ActorRef::User(actor.clone()), now);
        self.save_participation(&participation).await?;
        Ok(participation)
    }

    /// Everyone recorded against one meeting (C-10-09, C-10-15).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn list_participations(
        &self,
        meeting: &MeetingId,
    ) -> DbResult<Vec<MeetingParticipation>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM meeting_participation \
                 WHERE meeting = $meeting ORDER BY created_at ASC"
            ))
            .bind(("meeting", meeting.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// One person's standing in one meeting.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn find_participation(
        &self,
        meeting: &MeetingId,
        user: &UserId,
    ) -> DbResult<Option<MeetingParticipation>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM meeting_participation \
                 WHERE meeting = $meeting AND user = $user LIMIT 1"
            ))
            .bind(("meeting", meeting.as_str().to_string()))
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// The meetings one person can reach (S-10-1).
    ///
    /// Hosting and being invited both count; so does having taken part, so a
    /// guest who was admitted once can find the room again. Someone who only
    /// holds the URL sees nothing here — they reach it by the URL, which is
    /// the point of the URL.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn meetings_for(&self, user: &UserId) -> DbResult<Vec<Meeting>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM meeting                  WHERE host = $user                  OR invited CONTAINS $principal                  OR id IN (SELECT VALUE meeting FROM meeting_participation WHERE user = $user)                  ORDER BY created_at DESC"
            ))
            .bind(("user", user.as_str().to_string()))
            .bind(("principal", serde_json::json!({ "user": user.as_str() })))
            .await?
            .take(0)?;
        let meetings: Vec<Meeting> = rows_to_models(rows)?;
        Ok(meetings
            .into_iter()
            .filter(|meeting| meeting.meta.is_active())
            .collect())
    }

    /// Move a meeting's own state along (`design/09_runtime_spec.md` §6.2).
    ///
    /// Driven by what the media server reports, not by the screen.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn set_meeting_status(
        &self,
        meeting: &MeetingId,
        status: MeetingStatus,
        at: DateTime<Utc>,
    ) -> DbResult<()> {
        let Some(mut found) = self.find_meeting(meeting).await? else {
            return Ok(());
        };
        // 一度終わった会議は戻らない。遅れて届いた通知で開き直らないようにする。
        if found.status == MeetingStatus::Ended {
            return Ok(());
        }
        match status {
            MeetingStatus::Active => {
                found.started_at.get_or_insert(at);
            }
            MeetingStatus::Ended => found.ended_at = Some(at),
            MeetingStatus::Scheduled => {}
        }
        found.status = status;
        found.meta.touch(ActorRef::System, at);
        self.save_meeting(&found).await
    }

    /// Record that someone left (`design/09_runtime_spec.md` §6.2).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn mark_left(
        &self,
        meeting: &MeetingId,
        user: &UserId,
        at: DateTime<Utc>,
    ) -> DbResult<()> {
        let Some(mut participation) = self.find_participation(meeting, user).await? else {
            return Ok(());
        };
        // 拒否された記録は退出で上書きしない。理由が読めなくなる。
        if participation.state == ParticipantState::Rejected {
            return Ok(());
        }
        participation.state = ParticipantState::Left;
        participation.left_at = Some(at);
        participation.meta.touch(ActorRef::System, at);
        self.save_participation(&participation).await
    }

    async fn save_meeting(&self, meeting: &Meeting) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('meeting', $key) CONTENT $content")
            .bind(("key", meeting.id.as_str().to_string()))
            .bind(("content", content_of(meeting)?))
            .await?
            .check()?;
        Ok(())
    }

    async fn save_participation(&self, participation: &MeetingParticipation) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('meeting_participation', $key) CONTENT $content")
            .bind(("key", participation.id.as_str().to_string()))
            .bind(("content", content_of(participation)?))
            .await?
            .check()?;
        Ok(())
    }
}

impl Db {
    /// Take a finished recording into the meeting's folder
    /// (`design/09_runtime_spec.md` §6.5 steps 3〜5).
    ///
    /// Driven by the media server rather than by a person, so there is no
    /// `AuthContext` here — and the permissions are not the caller's to
    /// choose. They follow from who ran the meeting and who was let in, which
    /// is exactly what §6.5 step 5 says.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the meeting has no folder, or the bytes cannot
    /// be written; propagates a database failure.
    pub async fn store_meeting_recording(
        &self,
        meeting: &Meeting,
        name: &str,
        content: &[u8],
        storage: &cobalt_storage::StorageRoot,
    ) -> DbResult<StorageNodeId> {
        use cobalt_core::models::common::{PermissionEntry, PermissionLevel};
        use cobalt_core::models::storage::{NodeKind, NodeRole, StorageNode};
        use cobalt_storage::join_relative;

        let name = cobalt_core::files::validate_file_name(name)?;
        let Some(directory) = self.find_storage_node(&meeting.recording_dir).await? else {
            return Err(DbError::conflict("録画の保存先が見つかりません"));
        };

        let fs_path = join_relative(&directory.fs_path, &name)
            .map_err(|error| DbError::conflict(error.to_string()))?;
        storage
            .write_file(&fs_path, content)
            .await
            .map_err(|error| DbError::conflict(error.to_string()))?;

        let now = Utc::now();
        let actor = ActorRef::System;
        let mut acl = vec![PermissionEntry::direct(
            PrincipalRef::User(meeting.host.clone()),
            PermissionLevel::Edit,
            meeting.host.clone(),
            now,
        )];
        for participation in self.list_participations(&meeting.id).await? {
            // 許可された相手だけ。待機のまま終わった人や拒否された人は含めない。
            if participation.user == meeting.host
                || !matches!(
                    participation.state,
                    ParticipantState::Admitted | ParticipantState::Left
                )
            {
                continue;
            }
            acl.push(PermissionEntry::direct(
                PrincipalRef::User(participation.user.clone()),
                PermissionLevel::View,
                meeting.host.clone(),
                now,
            ));
        }

        let node = StorageNode {
            id: StorageNodeId::generate(),
            kind: NodeKind::File,
            name,
            parent: Some(directory.id.clone()),
            organization: directory.organization.clone(),
            node_role: NodeRole::MeetingRecording,
            owner_user: None,
            acl,
            size: Some(content.len() as u64),
            content_type: Some("video/mp4".to_string()),
            editable_text: false,
            fs_path: fs_path.clone(),
            content_hash: None,
            meta: Meta::created(actor, now),
        };
        if let Err(error) = self.save_storage_node(&node).await {
            // 実体だけが残ると、誰にも見えない容量になる。
            let _ = storage.remove_file(&fs_path).await;
            return Err(error);
        }

        let mut updated = meeting.clone();
        updated.recordings.push(node.id.clone());
        updated.meta.touch(ActorRef::System, now);
        self.save_meeting(&updated).await?;
        Ok(node.id)
    }
}

impl Db {
    /// Disable recordings past their keeping time
    /// (`design/09_runtime_spec.md` §7).
    ///
    /// The bytes stay where they are. What ends is reachability — the same
    /// meaning deletion has everywhere else in cobalt
    /// (`design/07_data_model.md` §10.2), and the only one that lets a
    /// mistaken retention setting be undone.
    ///
    /// Returns how many were disabled.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn expire_recordings(&self, keep_days: u32) -> DbResult<usize> {
        if keep_days == 0 {
            // 0 は無期限。何もしない。
            return Ok(0);
        }
        let cutoff = Utc::now() - chrono::Duration::days(i64::from(keep_days));
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM storage_node \
                 WHERE node_role = 'meeting_recording' \
                 AND disabled_at = NONE AND created_at < $cutoff"
            ))
            .bind(("cutoff", cutoff.to_rfc3339()))
            .await?
            .take(0)?;

        let nodes: Vec<cobalt_core::models::storage::StorageNode> = rows_to_models(rows)?;
        let mut retired = 0;
        for mut node in nodes {
            node.meta.disable(ActorRef::System, Utc::now());
            self.save_storage_node(&node).await?;
            retired += 1;
        }
        Ok(retired)
    }
}

impl Db {
    /// Make the folder a meeting's recordings live in (E-10-01).
    ///
    /// A thin turn around [`Db::create_directory`] that stamps the role. The
    /// role decides how the folder is treated elsewhere, and a recording
    /// folder that claims to be an ordinary one would be moved and renamed
    /// like one.
    ///
    /// # Errors
    /// Propagates whatever the directory creation refused.
    pub async fn create_meeting_directory(
        &self,
        context: &AuthContext,
        parent: &StorageNodeId,
        name: &str,
        storage: &cobalt_storage::StorageRoot,
    ) -> DbResult<cobalt_core::models::storage::StorageNode> {
        use cobalt_core::models::storage::NodeRole;

        let mut node = self
            .create_directory(context, parent, name, storage)
            .await?;
        node.node_role = NodeRole::MeetingRecording;
        self.save_storage_node(&node).await?;
        Ok(node)
    }

    /// Close out participations the media server never told us about
    /// (`design/09_runtime_spec.md` §7).
    ///
    /// A safety net, not the usual path: notifications carry the leaving
    /// (§6.2), and this only catches the ones that never arrived. Without it a
    /// row says somebody is in a meeting that ended days ago.
    ///
    /// Returns how many were closed.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn sweep_stale_participations(&self, idle_minutes: i64) -> DbResult<usize> {
        let cutoff = Utc::now() - chrono::Duration::minutes(idle_minutes);
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM meeting_participation                  WHERE state = 'admitted' AND updated_at < $cutoff"
            ))
            .bind(("cutoff", cutoff.to_rfc3339()))
            .await?
            .take(0)?;

        let stale: Vec<MeetingParticipation> = rows_to_models(rows)?;
        let mut closed = 0;
        for participation in stale {
            // 会議がまだ続いているなら触らない。長い会議は珍しくない。
            let still_running = matches!(
                self.find_meeting(&participation.meeting).await?,
                Some(meeting) if meeting.status != MeetingStatus::Ended
            );
            if still_running {
                continue;
            }
            self.mark_left(&participation.meeting, &participation.user, Utc::now())
                .await?;
            closed += 1;
        }
        Ok(closed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_host_and_the_invited_walk_straight_in() {
        assert!(Standing::Host.may_enter_now());
        assert!(Standing::Invited.may_enter_now());
        // 待機中のゲストにトークンを渡さないことが §6.4 の要。
        assert!(!Standing::Guest.may_enter_now());
    }

    #[test]
    fn a_standing_keeps_its_role() {
        assert_eq!(Standing::Host.role(), ParticipantRole::Host);
        assert_eq!(Standing::Invited.role(), ParticipantRole::Invited);
        assert_eq!(Standing::Guest.role(), ParticipantRole::Guest);
    }
}

//! Persisted sessions (`design/07_data_model.md` §3.8,
//! `design/09_runtime_spec.md` §9).
//!
//! Sessions live in the database so a restart does not sign everyone out, and
//! they are removed outright rather than disabled — an expired session leaves
//! nothing behind worth keeping.

use chrono::{DateTime, Duration, Utc};
use cobalt_core::ids::{SessionId, UserId};
use cobalt_core::models::auth::{AuthMethod, Session};

use crate::error::DbResult;
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// How stale the recorded visit must be before it is written again.
///
/// `design/09_runtime_spec.md` §9 says the visit is recorded 「操作のたび」.
/// Taken literally that is **a write to the same row on every request**, and a
/// screen issues several requests at once: they collide, and under an embedded
/// key-value store the collisions do not stay local — they slow everything that
/// touches the database (実機確認 2026-08-26、`Transaction conflict: Resource
/// busy` が連続して記録された)。
///
/// Nothing decides anything from `last_seen_at`: expiry is judged by
/// `expires_at`, and the only reader is the device list a person looks at. A
/// minute's granularity tells that person exactly as much, at a fraction of the
/// cost.
const VISIT_RECORD_INTERVAL: chrono::TimeDelta = chrono::TimeDelta::minutes(1);

/// Whether this visit is far enough from the recorded one to write again.
///
/// A clock that jumped backwards must not stop the record advancing forever,
/// so anything that is not *within* the interval counts as worth recording.
#[must_use]
pub fn worth_recording(recorded: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    (now - recorded) >= VISIT_RECORD_INTERVAL || now < recorded
}

/// When each session's visit was last written, by this process.
///
/// Without it, every request of a burst reads the same stale value from the
/// database and every one of them writes.
static RECORDED_VISITS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, DateTime<Utc>>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

/// Whether this request is the one that records the visit.
///
/// Returns true at most once per interval per session, however many requests
/// arrive together.
fn claim_visit_record(session: &SessionId, recorded: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    let Ok(mut held) = RECORDED_VISITS.lock() else {
        // 記録の目的で錠を取れないなら、書かないほうが害が小さい。
        return false;
    };
    let known = held
        .get(session.as_str())
        .copied()
        .map_or(recorded, |seen| seen.max(recorded));
    if !worth_recording(known, now) {
        return false;
    }
    held.insert(session.as_str().to_string(), now);
    true
}

impl Db {
    /// Open a session for `user`, its length taken from the system settings —
    /// the ordinary period, or the long one when 「ログイン状態を保持する」 was
    /// ticked (`design/05_non_functional.md` §6.2).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn create_session(
        &self,
        user: &UserId,
        auth_method: AuthMethod,
        persistent: bool,
        remote_addr: Option<String>,
        client_label: Option<String>,
    ) -> DbResult<Session> {
        let setting = self.system_setting().await?;
        let now = Utc::now();
        let lifetime = if persistent {
            Duration::days(i64::from(setting.session_persistent_days))
        } else {
            Duration::hours(i64::from(setting.session_hours))
        };
        let session = Session {
            id: SessionId::generate(),
            user: user.clone(),
            issued_at: now,
            expires_at: now + lifetime,
            persistent,
            auth_method,
            client_label,
            last_seen_at: now,
            remote_addr,
        };
        self.inner
            .query("CREATE type::record('session', $key) CONTENT $body")
            .bind(("key", session.id.as_str().to_string()))
            .bind(("body", content_of(&session)?))
            .await?
            .check()?;
        Ok(session)
    }

    /// Fetch a session that is still within its validity, refreshing
    /// `last_seen_at`. An expired one is removed and reported as absent
    /// (`design/09_runtime_spec.md` §9).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn touch_valid_session(&self, id: &SessionId) -> DbResult<Option<Session>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('session', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        let Some(mut session) = first_row_to_model::<Session>(rows)? else {
            return Ok(None);
        };
        let now = Utc::now();
        if !session.is_valid_at(now) {
            self.delete_session(&session.id).await?;
            return Ok(None);
        }
        let mine = claim_visit_record(&session.id, session.last_seen_at, now);
        session.last_seen_at = now;
        if !mine {
            return Ok(Some(session));
        }

        // 最終アクセス時刻は**記録であって判断ではない**。書けなかったことを
        // 理由に要求を拒んではならない。失敗は残すが、要求は通す。
        let written = async {
            self.inner
                .query("UPDATE type::record('session', $key) SET last_seen_at = $seen")
                .bind(("key", session.id.as_str().to_string()))
                .bind(("seen", now.to_rfc3339()))
                .await?
                .check()
        }
        .await;
        if let Err(error) = written {
            tracing::warn!(%error, "セッションの最終アクセス時刻を記録できませんでした");
        }
        Ok(Some(session))
    }

    /// Every live session of one user, for the device list in personal
    /// settings (S-13).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_sessions_of_user(&self, user: &UserId) -> DbResult<Vec<Session>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM session WHERE user = $user ORDER BY last_seen_at DESC"
            ))
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Drop one session — a logout.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn delete_session(&self, id: &SessionId) -> DbResult<()> {
        self.inner
            .query("DELETE type::record('session', $key)")
            .bind(("key", id.as_str().to_string()))
            .await?
            .check()?;
        Ok(())
    }

    /// Drop every session of a user, optionally sparing the one in hand.
    ///
    /// A password change spares the current device; a password re-issue by an
    /// administrator and a user being disabled spare nothing
    /// (`design/09_runtime_spec.md` §9).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn delete_sessions_of_user(
        &self,
        user: &UserId,
        except: Option<&SessionId>,
    ) -> DbResult<()> {
        match except {
            Some(keep) => {
                self.inner
                    .query("DELETE session WHERE user = $user AND record::id(id) != $keep")
                    .bind(("user", user.as_str().to_string()))
                    .bind(("keep", keep.as_str().to_string()))
                    .await?
                    .check()?;
            }
            None => {
                self.inner
                    .query("DELETE session WHERE user = $user")
                    .bind(("user", user.as_str().to_string()))
                    .await?
                    .check()?;
            }
        }
        Ok(())
    }

    /// Remove every session past its expiry — the hourly sweep of
    /// `design/09_runtime_spec.md` §7, also run once at startup.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn purge_expired_sessions(&self) -> DbResult<()> {
        self.inner
            .query("DELETE session WHERE expires_at < $now")
            .bind(("now", Utc::now().to_rfc3339()))
            .await?
            .check()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::worth_recording;
    use chrono::{TimeDelta, Utc};

    #[test]
    fn a_visit_moments_after_the_last_one_is_not_written_again() {
        // これを書くと、画面が同時に出す問い合わせが同じ行を取り合い、
        // 書き込みが衝突する。訪問の記録は分単位で足りる。
        let recorded = Utc::now();
        assert!(!worth_recording(recorded, recorded));
        assert!(!worth_recording(
            recorded,
            recorded + TimeDelta::milliseconds(50)
        ));
        assert!(!worth_recording(
            recorded,
            recorded + TimeDelta::seconds(59)
        ));
    }

    #[test]
    fn a_visit_a_minute_later_is_written() {
        let recorded = Utc::now();
        assert!(worth_recording(recorded, recorded + TimeDelta::seconds(60)));
        assert!(worth_recording(recorded, recorded + TimeDelta::hours(3)));
    }

    #[test]
    fn a_clock_that_went_backwards_does_not_freeze_the_record() {
        // 記録の側が未来に飛んでいると、差は常に負になる。そのままでは
        // **二度と更新されない**ので、その場合も書き直す。
        let recorded = Utc::now();
        assert!(worth_recording(recorded, recorded - TimeDelta::seconds(1)));
        assert!(worth_recording(recorded, recorded - TimeDelta::days(1)));
    }
}

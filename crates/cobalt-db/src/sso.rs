//! SSO 連携（`design/07_data_model.md` §3.7）.
//!
//! One row per user at most, found by (issuer, subject) — the unique index
//! `sso_link_subject` is declared in `store.rs`. Nothing here decides who may
//! log in; that is `cobalt_app::sso_service`, which asks these three
//! questions and nothing more.

use chrono::{DateTime, Utc};
use cobalt_core::ids::UserId;
use cobalt_core::models::auth::SsoLink;
use cobalt_core::models::common::{ActorRef, Meta};

use crate::error::DbResult;
use crate::rows::content_of;
use crate::store::Db;

impl Db {
    /// The link for a subject the issuer has authenticated, if one was made.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn find_sso_link(&self, issuer: &str, subject: &str) -> DbResult<Option<SsoLink>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query("SELECT * OMIT id FROM sso_link WHERE issuer = $issuer AND subject = $subject LIMIT 1")
            .bind(("issuer", issuer.to_string()))
            .bind(("subject", subject.to_string()))
            .await?
            .take(0)?;
        Ok(rows
            .into_iter()
            .next()
            .and_then(|row| serde_json::from_value(row).ok()))
    }

    /// The link a user carries, if any (S-04 の「SSO 連携済み」).
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn sso_link_of(&self, user: &UserId) -> DbResult<Option<SsoLink>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query("SELECT * OMIT id FROM sso_link WHERE user = $user LIMIT 1")
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        Ok(rows
            .into_iter()
            .next()
            .and_then(|row| serde_json::from_value(row).ok()))
    }

    /// Tie a user to the subject the issuer knows them by.
    ///
    /// Made once, at the first SSO login that matched by the configured key;
    /// from then on the subject alone identifies the person
    /// (`design/HANDOFF.md` 2026-12-30).
    ///
    /// # Errors
    /// Propagates a database failure — including the unique index refusing a
    /// second user for the same subject.
    pub async fn link_sso(
        &self,
        user: &UserId,
        issuer: &str,
        subject: &str,
        now: DateTime<Utc>,
    ) -> DbResult<SsoLink> {
        let link = SsoLink {
            user: user.clone(),
            subject: subject.to_string(),
            issuer: issuer.to_string(),
            linked_at: now,
            meta: Meta::created(ActorRef::User(user.clone()), now),
        };
        self.inner
            .query("CREATE sso_link CONTENT $body")
            .bind(("body", content_of(&link)?))
            .await?
            .check()?;
        Ok(link)
    }
}

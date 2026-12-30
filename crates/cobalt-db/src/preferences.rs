//! One person's notification and display preferences
//! (`design/07_data_model.md` §9.2, screens S-13-4 and S-13-5).
//!
//! A record is created on first read rather than at registration. Somebody who
//! has never opened the settings behaves exactly like somebody who saved the
//! defaults, so there is nothing to migrate when the default table changes —
//! `design/08_notification.md` §5 is consulted for any category the stored
//! rules do not mention.

use chrono::Utc;
use cobalt_core::delivery::default_rules;
use cobalt_core::ids::{PushSubscriptionId, UserId};
use cobalt_core::models::common::{ActorRef, EncryptedSecret, Meta};
use cobalt_core::models::notification::{
    Density, NotificationPreference, PushSubscription, Theme, WeekStart,
};

use crate::error::DbResult;
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

impl Db {
    /// Read somebody's preferences, falling back to the defaults.
    ///
    /// Nothing is written by a read: the absence of a record *is* the default
    /// state, and creating one on sight would turn every page view into a
    /// write.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn notification_preference(&self, user: &UserId) -> DbResult<NotificationPreference> {
        if let Some(existing) = self.find_notification_preference(user).await? {
            return Ok(existing);
        }
        Ok(NotificationPreference {
            user: user.clone(),
            rules: default_rules(),
            quiet_hours_enabled: false,
            quiet_from: None,
            quiet_to: None,
            theme: Theme::default(),
            density: Density::default(),
            week_start: WeekStart::default(),
            meta: Meta::created(ActorRef::System, Utc::now()),
        })
    }

    /// Read the stored preferences, if this user has ever saved any.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_notification_preference(
        &self,
        user: &UserId,
    ) -> DbResult<Option<NotificationPreference>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM notification_preference \
                 WHERE user = $user LIMIT 1"
            ))
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Store somebody's preferences, keyed by the user so there is exactly one.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_notification_preference(
        &self,
        preference: &NotificationPreference,
    ) -> DbResult<()> {
        let mut row = preference.clone();
        row.meta.touch(ActorRef::User(row.user.clone()), Utc::now());
        self.inner
            .query("UPSERT type::record('notification_preference', $key) CONTENT $content")
            .bind(("key", row.user.as_str().to_string()))
            .bind(("content", content_of(&row)?))
            .await?
            .check()?;
        Ok(())
    }

    /// The browsers this person has registered for push (§4.3).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn push_subscriptions(&self, user: &UserId) -> DbResult<Vec<PushSubscription>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM push_subscription WHERE user = $user"
            ))
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Register a browser, or refresh the one already on this endpoint.
    ///
    /// The endpoint is unique across all users: a shared machine that switches
    /// account must not leave the previous person's subscription pointing at
    /// the same browser, or the wrong person's notifications arrive there.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_push_subscription(
        &self,
        user: &UserId,
        endpoint: &str,
        keys: EncryptedSecret,
        label: Option<&str>,
    ) -> DbResult<PushSubscription> {
        let existing: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM push_subscription WHERE endpoint = $endpoint LIMIT 1"
            ))
            .bind(("endpoint", endpoint.to_string()))
            .await?
            .take(0)?;
        let held: Option<PushSubscription> = first_row_to_model(existing)?;

        let row = PushSubscription {
            id: held
                .as_ref()
                .map_or_else(PushSubscriptionId::generate, |kept| kept.id.clone()),
            user: user.clone(),
            endpoint: endpoint.to_string(),
            keys_enc: keys,
            client_label: label.map(str::to_string),
            last_success_at: held.and_then(|kept| kept.last_success_at),
            // 登録し直したら数え直す。
            failures: 0,
        };
        self.inner
            .query("UPSERT type::record('push_subscription', $key) CONTENT $content")
            .bind(("key", row.id.as_str().to_string()))
            .bind(("content", content_of(&row)?))
            .await?
            .check()?;
        Ok(row)
    }

    /// Remove a subscription outright (§4.3 — 物理削除).
    ///
    /// A browser that has revoked permission or been replaced is not a record
    /// worth keeping: nothing refers to it and nothing can be sent to it.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn delete_push_subscription(&self, id: &PushSubscriptionId) -> DbResult<()> {
        self.inner
            .query("DELETE type::record('push_subscription', $key)")
            .bind(("key", id.as_str().to_string()))
            .await?
            .check()?;
        Ok(())
    }

    /// Count one more failed delivery; the new total.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn note_push_failure(&self, id: &PushSubscriptionId) -> DbResult<u32> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('push_subscription', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        let Some(held): Option<PushSubscription> = first_row_to_model(rows)? else {
            return Ok(0);
        };
        let failures = held.failures.saturating_add(1);
        self.inner
            .query("UPDATE type::record('push_subscription', $key) SET failures = $failures")
            .bind(("key", id.as_str().to_string()))
            .bind(("failures", failures))
            .await?
            .check()?;
        Ok(failures)
    }

    /// Forget every subscription — the instance key they were made for is gone.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn delete_all_push_subscriptions(&self) -> DbResult<()> {
        self.inner
            .query("DELETE push_subscription")
            .await?
            .check()?;
        Ok(())
    }

    /// Note that a delivery reached this browser.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn touch_push_subscription(&self, id: &PushSubscriptionId) -> DbResult<()> {
        self.inner
            .query("UPDATE type::record('push_subscription', $key) SET last_success_at = $now, failures = 0")
            .bind(("key", id.as_str().to_string()))
            .bind(("now", Utc::now().to_rfc3339()))
            .await?
            .check()?;
        Ok(())
    }
}

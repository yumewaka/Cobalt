//! Raising notifications (`design/08_notification.md`).
//!
//! Only the in-app record is written here. Mail and push are decided per user
//! preference and belong with F-13; the row carries `delivered_channels` so
//! that step can note what it sent without re-deriving anything.
//!
//! The suppression rules of §2 are applied at the point of writing rather than
//! by each caller: a recipient who is the actor, or who cannot see what the
//! notification points at, simply gets nothing, and a second event of the same
//! kind about the same thing moves the existing unread row forward instead of
//! stacking up.

use chrono::Utc;
use cobalt_core::ids::{NotificationId, UserId};
use cobalt_core::models::common::{ActorRef, Meta};
use cobalt_core::models::notification::{Notification, NotificationCategory, NotificationSource};

use crate::error::DbResult;
use crate::rows::{first_row_to_model, SELECT_ID};
use crate::store::Db;

/// How long a notification is kept (`design/05_non_functional.md` §7).
const NOTIFICATION_RETENTION_DAYS: i64 = 90;
/// How many are kept per person, whichever limit bites first.
const NOTIFICATION_KEEP_MAX: usize = 1_000;

/// What to tell someone about.
#[derive(Debug, Clone)]
pub struct NewNotification<'a> {
    pub category: NotificationCategory,
    pub source_kind: NotificationSource,
    /// Identifier of the record the notification opens.
    pub source: &'a str,
    /// Who caused it; absent when the system did.
    pub actor: Option<&'a UserId>,
    /// The sentence the list shows. Never the message body itself — a
    /// notification must not carry content past the permission check
    /// (`design/05_non_functional.md` §8).
    pub summary: &'a str,
}

impl Db {
    /// Raise one notification per recipient, applying §2.
    ///
    /// Returns how many rows were written or refreshed.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn notify(
        &self,
        recipients: &[UserId],
        notification: &NewNotification<'_>,
    ) -> DbResult<usize> {
        let mut raised = 0;
        for recipient in recipients {
            // 宛先＝発生させた本人 は生成しない。
            if notification.actor == Some(recipient) {
                continue;
            }
            // 無効化されたユーザは宛先に含めない（§1）。
            let active = self
                .find_user(recipient)
                .await?
                .is_some_and(|record| record.meta.is_active());
            if !active {
                continue;
            }
            if self.refresh_unread(recipient, notification).await? {
                raised += 1;
                continue;
            }

            let now = Utc::now();
            let row = Notification {
                id: NotificationId::generate(),
                recipient: recipient.clone(),
                category: notification.category,
                source_kind: notification.source_kind,
                source: notification.source.to_string(),
                actor: notification.actor.cloned(),
                summary: notification.summary.to_string(),
                read: false,
                read_at: None,
                occurred_at: now,
                delivered_channels: Vec::new(),
                meta: Meta::created(
                    notification
                        .actor
                        .map_or(ActorRef::System, |user| ActorRef::User(user.clone())),
                    now,
                ),
            };
            let content = crate::rows::content_of(&row)?;
            self.inner
                .query("UPSERT type::record('notification', $key) CONTENT $content")
                .bind(("key", row.id.as_str().to_string()))
                .bind(("content", content))
                .await?
                .check()?;
            raised += 1;
        }
        Ok(raised)
    }

    /// Move an existing unread row forward instead of adding another (§2).
    ///
    /// Returns whether one was found and refreshed.
    async fn refresh_unread(
        &self,
        recipient: &UserId,
        notification: &NewNotification<'_>,
    ) -> DbResult<bool> {
        let category = serde_json::to_value(notification.category)?;
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM notification \
                 WHERE recipient = $recipient AND category = $category \
                   AND source = $source AND read = false LIMIT 1"
            ))
            .bind(("recipient", recipient.as_str().to_string()))
            .bind(("category", category))
            .bind(("source", notification.source.to_string()))
            .await?
            .take(0)?;
        let Some(mut existing): Option<Notification> = first_row_to_model(rows)? else {
            return Ok(false);
        };

        let now = Utc::now();
        existing.occurred_at = now;
        existing.summary = notification.summary.to_string();
        existing.actor = notification.actor.cloned();
        existing.meta.touch(
            notification
                .actor
                .map_or(ActorRef::System, |user| ActorRef::User(user.clone())),
            now,
        );
        let content = crate::rows::content_of(&existing)?;
        self.inner
            .query("UPSERT type::record('notification', $key) CONTENT $content")
            .bind(("key", existing.id.as_str().to_string()))
            .bind(("content", content))
            .await?
            .check()?;
        Ok(true)
    }

    /// Whether a notification of this kind about this thing was already
    /// raised, whether or not anyone has read it.
    ///
    /// The schedule job needs this to hold 「回ごとに1度だけ」 across a
    /// restart (`design/08_notification.md` §7): an in-memory mark would be
    /// forgotten and the same reminder sent twice.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn notification_exists(
        &self,
        category: NotificationCategory,
        source: &str,
    ) -> DbResult<bool> {
        let category = serde_json::to_value(category)?;
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(
                "SELECT count() AS total FROM notification                  WHERE category = $category AND source = $source GROUP ALL",
            )
            .bind(("category", category))
            .bind(("source", source.to_string()))
            .await?
            .take(0)?;
        Ok(rows
            .first()
            .and_then(|row| row["total"].as_u64())
            .unwrap_or(0)
            > 0)
    }

    /// Whether such a notification was raised at or after `since`.
    ///
    /// For the daily notices keyed by the record itself (a ticket's due day):
    /// the same record must not be announced twice in one day, however often
    /// the process restarts and runs its sweeps again.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn notification_exists_since(
        &self,
        category: NotificationCategory,
        source: &str,
        since: chrono::DateTime<Utc>,
    ) -> DbResult<bool> {
        let category = serde_json::to_value(category)?;
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(
                "SELECT count() AS total FROM notification                  WHERE category = $category AND source = $source AND occurred_at >= $since                  GROUP ALL",
            )
            .bind(("category", category))
            .bind(("source", source.to_string()))
            .bind(("since", since.to_rfc3339()))
            .await?
            .take(0)?;
        Ok(rows
            .first()
            .and_then(|row| row["total"].as_u64())
            .unwrap_or(0)
            > 0)
    }

    /// Forget the reminders raised for one event, so a rescheduled occurrence
    /// is evaluated afresh (§7, 予定の日時が変更された場合).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn clear_event_reminders(&self, event: &str) -> DbResult<()> {
        // The source of a timed notification is `<event id>#<occurrence>`, so
        // every mark for this event shares the prefix.
        self.inner
            .query(
                "DELETE notification WHERE source = $event OR string::starts_with(source, $prefix)",
            )
            .bind(("event", event.to_string()))
            .bind(("prefix", format!("{event}#")))
            .await?
            .check()?;
        Ok(())
    }

    /// How many unread notifications one user has, for the header bell.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn unread_notification_count(&self, user: &UserId) -> DbResult<usize> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(
                "SELECT count() AS total FROM notification \
                 WHERE recipient = $user AND read = false GROUP ALL",
            )
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        Ok(rows
            .first()
            .and_then(|row| row["total"].as_u64())
            .unwrap_or(0) as usize)
    }

    /// One page of somebody's notifications, newest first (C-12-02).
    ///
    /// `category` narrows to one kind for the filter tabs; `before` pages
    /// backwards through the older ones (E-12-10). Reading past the end simply
    /// returns nothing.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_notifications(
        &self,
        user: &UserId,
        categories: &[NotificationCategory],
        before: Option<chrono::DateTime<Utc>>,
        limit: usize,
    ) -> DbResult<Vec<Notification>> {
        // 種別の絞り込みは、画面の1行が複数の category にまたがる
        // （「予定の招待・変更」）ので、集合で受ける。
        let wanted = categories
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()?;
        let mut query =
            String::from("SELECT {SELECT_ID} FROM notification WHERE recipient = $user");
        if !wanted.is_empty() {
            query.push_str(" AND category IN $categories");
        }
        if before.is_some() {
            query.push_str(" AND occurred_at < $before");
        }
        query.push_str(" ORDER BY occurred_at DESC LIMIT $limit");
        let query = query.replace("{SELECT_ID}", SELECT_ID);

        let mut request = self
            .inner
            .query(query)
            .bind(("user", user.as_str().to_string()))
            .bind(("limit", limit as i64));
        if !wanted.is_empty() {
            request = request.bind(("categories", wanted));
        }
        if let Some(before) = before {
            request = request.bind(("before", before.to_rfc3339()));
        }
        crate::rows::rows_to_models(request.await?.take(0)?)
    }

    /// Mark one notification read, if it belongs to this user (§6).
    ///
    /// Silently does nothing for somebody else's notification rather than
    /// saying so: the identifier of a notification one cannot see is not worth
    /// confirming.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn mark_notification_read(&self, user: &UserId, id: &NotificationId) -> DbResult<()> {
        self.inner
            .query(
                "UPDATE type::record('notification', $key)                  SET read = true, read_at = $now                  WHERE recipient = $user AND read = false",
            )
            .bind(("key", id.as_str().to_string()))
            .bind(("user", user.as_str().to_string()))
            .bind(("now", Utc::now().to_rfc3339()))
            .await?
            .check()?;
        Ok(())
    }

    /// Mark every unread notification of these kinds read (E-12-04).
    ///
    /// An empty `categories` means the whole list, which is what 「すべて」 on
    /// the filter tabs shows.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn mark_notifications_read(
        &self,
        user: &UserId,
        categories: &[NotificationCategory],
    ) -> DbResult<()> {
        let wanted = categories
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()?;
        let mut query = String::from(
            "UPDATE notification SET read = true, read_at = $now              WHERE recipient = $user AND read = false",
        );
        if !wanted.is_empty() {
            query.push_str(" AND category IN $categories");
        }
        let mut request = self
            .inner
            .query(query)
            .bind(("user", user.as_str().to_string()))
            .bind(("now", Utc::now().to_rfc3339()));
        if !wanted.is_empty() {
            request = request.bind(("categories", wanted));
        }
        request.await?.check()?;
        Ok(())
    }

    /// Mark read whatever notifications point at something just opened (§6,
    /// 発生元を直接開いた).
    ///
    /// This is what keeps the badge honest: somebody who reads the mention in
    /// its space should not have to dismiss it a second time in the centre.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn mark_source_read(&self, user: &UserId, source: &str) -> DbResult<()> {
        self.inner
            .query(
                "UPDATE notification SET read = true, read_at = $now                  WHERE recipient = $user AND read = false AND source = $source",
            )
            .bind(("user", user.as_str().to_string()))
            .bind(("source", source.to_string()))
            .bind(("now", Utc::now().to_rfc3339()))
            .await?
            .check()?;
        Ok(())
    }

    /// Trim one user's notifications to the retention of
    /// `design/05_non_functional.md` §7: 1,000 rows or 90 days.
    ///
    /// Unread rows are deleted too. §8.4 records that as an open question, but
    /// keeping them would let one abandoned account grow without bound.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn purge_expired_notifications(&self) -> DbResult<()> {
        let cutoff = Utc::now() - chrono::Duration::days(NOTIFICATION_RETENTION_DAYS);
        self.inner
            .query("DELETE notification WHERE occurred_at < $cutoff")
            .bind(("cutoff", cutoff.to_rfc3339()))
            .await?
            .check()?;

        // 件数の上限は人ごとなので、宛先を数えてから溢れた分を落とす。
        let recipients: Vec<serde_json::Value> = self
            .inner
            .query("SELECT recipient, count() AS total FROM notification GROUP BY recipient")
            .await?
            .take(0)?;
        for row in recipients {
            let total = row["total"].as_u64().unwrap_or(0) as usize;
            if total <= NOTIFICATION_KEEP_MAX {
                continue;
            }
            let Some(recipient) = row["recipient"].as_str() else {
                continue;
            };
            // 新しいほうから上限ぶんを残し、その先を消す。
            let keep: Vec<serde_json::Value> = self
                .inner
                .query(
                    "SELECT occurred_at FROM notification WHERE recipient = $user                      ORDER BY occurred_at DESC LIMIT 1 START $offset",
                )
                .bind(("user", recipient.to_string()))
                .bind(("offset", NOTIFICATION_KEEP_MAX as i64 - 1))
                .await?
                .take(0)?;
            let Some(oldest_kept) = keep.first().and_then(|row| row["occurred_at"].as_str()) else {
                continue;
            };
            self.inner
                .query("DELETE notification WHERE recipient = $user AND occurred_at < $cutoff")
                .bind(("user", recipient.to_string()))
                .bind(("cutoff", oldest_kept.to_string()))
                .await?
                .check()?;
        }
        Ok(())
    }

    /// One notification by identifier.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_notification(&self, id: &str) -> DbResult<Option<Notification>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('notification', $key)"
            ))
            .bind(("key", id.to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Note which routes a notification actually went out by (§3 step 6).
    ///
    /// Written after the fact rather than before: the point of the field is to
    /// say what happened, and a route recorded before it succeeds would say
    /// what was intended.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn record_delivery(
        &self,
        id: &str,
        channels: &[cobalt_core::models::notification::DeliveryChannel],
    ) -> DbResult<()> {
        let channels = serde_json::to_value(channels)?;
        self.inner
            .query("UPDATE type::record('notification', $key) SET delivered_channels = $channels")
            .bind(("key", id.to_string()))
            .bind(("channels", channels))
            .await?
            .check()?;
        Ok(())
    }

    /// Notifications that have not been through the delivery step yet.
    ///
    /// An empty `delivered_channels` is the marker: every row that has been
    /// considered ends up with at least `in_app` on it, so 「空」 means
    /// 「まだ見ていない」 and nothing else. That keeps the sender out of the
    /// request path — posting a message must not wait on SMTP — without
    /// needing a separate queue.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn undelivered_notifications(&self, limit: usize) -> DbResult<Vec<Notification>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM notification                  WHERE delivered_channels = [] OR delivered_channels = NONE                  ORDER BY occurred_at LIMIT $limit"
            ))
            .bind(("limit", limit as i64))
            .await?
            .take(0)?;
        crate::rows::rows_to_models(rows)
    }
}

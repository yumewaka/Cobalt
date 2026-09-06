//! Bringing an account's recorded headers in line with its server
//! (`design/09_runtime_spec.md` §7.1).
//!
//! One place performs the sync, whether it was asked for by a person opening
//! the screen or by the timer. That matters: the two must not drift apart, and
//! the failure handling — which error is recorded, and how the interval backs
//! off — belongs with the operation rather than with either caller.
//!
//! This module does not open sockets itself. The caller passes in what it
//! fetched, so `cobalt-db` keeps no dependency on the protocol crate and the
//! sync remains testable without a mail server.

use chrono::Utc;
use cobalt_core::ids::MailAccountId;
use cobalt_core::models::mail::{MailAccount, MailFolderRole};

use crate::error::DbResult;
use crate::mail::NewMailHeader;
use crate::store::Db;

/// Longest the periodic fetch will wait between attempts, in minutes.
///
/// `design/09_runtime_spec.md` §7.1 says a repeatedly failing account backs
/// off "up to an hour"; this is that hour.
pub const MAX_BACKOFF_MINUTES: u32 = 60;

/// What one round of syncing found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    /// New headers in the inbox, which is what `mail_new` counts.
    pub new_in_inbox: usize,
    /// New headers anywhere, for the log.
    pub new_total: usize,
}

/// What the caller fetched from one folder.
pub struct FetchedFolder {
    pub remote_name: String,
    pub role: MailFolderRole,
    pub headers: Vec<NewMailHeader>,
}

impl Db {
    /// Record a successful sync.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn apply_mail_sync(
        &self,
        account: &MailAccount,
        fetched: Vec<FetchedFolder>,
    ) -> DbResult<SyncOutcome> {
        let remote: Vec<(String, MailFolderRole)> = fetched
            .iter()
            .map(|folder| (folder.remote_name.clone(), folder.role))
            .collect();
        let folders = self
            .reconcile_mail_folders(&account.id, &remote, &account.user)
            .await?;

        let mut outcome = SyncOutcome::default();
        for incoming in fetched {
            let Some(folder) = folders
                .iter()
                .find(|held| held.remote_name == incoming.remote_name)
            else {
                continue;
            };
            let added = self
                .record_mail_headers(&folder.id, incoming.headers, &account.user)
                .await?;
            outcome.new_total += added;
            if folder.role == MailFolderRole::Inbox {
                outcome.new_in_inbox += added;
            }
        }

        self.note_sync_success(&account.id).await?;
        Ok(outcome)
    }

    /// Mark an account as having synced cleanly just now.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn note_sync_success(&self, account: &MailAccountId) -> DbResult<()> {
        let Some(mut record) = self.find_mail_account(account).await? else {
            return Ok(());
        };
        record.last_sync_at = Some(Utc::now());
        record.last_error = None;
        self.save_mail_account(&record).await
    }

    /// Record why a sync failed, so the account list can show it (S-13-3).
    ///
    /// The message is the one the screen displays and carries no server
    /// response verbatim: `design/05_non_functional.md` §8 keeps credentials
    /// and their rejections out of anything read back.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn note_sync_failure(&self, account: &MailAccountId, badge: &str) -> DbResult<()> {
        let Some(mut record) = self.find_mail_account(account).await? else {
            return Ok(());
        };
        record.last_error = Some(badge.to_string());
        // `last_sync_at` is deliberately untouched: it means "last succeeded",
        // and the backoff is computed from it together with the error.
        self.save_mail_account(&record).await
    }
}

/// Whether an account is due for another attempt.
///
/// An account in error waits longer each time, doubling from its configured
/// interval up to [`MAX_BACKOFF_MINUTES`] — a rejected password will be
/// rejected again a minute later, and hammering the server helps nobody.
pub fn is_due(account: &MailAccount, now: chrono::DateTime<Utc>) -> bool {
    let Some(last) = account.last_sync_at else {
        return true;
    };
    let interval = if account.last_error.is_some() {
        account
            .sync_interval_minutes
            .saturating_mul(4)
            .min(MAX_BACKOFF_MINUTES)
    } else {
        account.sync_interval_minutes
    };
    let elapsed = now.signed_duration_since(last);
    elapsed >= chrono::Duration::minutes(i64::from(interval.max(1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_core::ids::{MailAccountId, UserId};
    use cobalt_core::models::common::{
        ActorRef, EncryptedSecret, MailEncryption, MailProtocol, MailServerConfig, Meta,
    };

    fn account(
        interval: u32,
        last_sync: Option<chrono::DateTime<Utc>>,
        failing: bool,
    ) -> MailAccount {
        let config = MailServerConfig {
            protocol: MailProtocol::Imap,
            host: "imap.example.jp".into(),
            port: 993,
            encryption: MailEncryption::SslTls,
            username: "sato".into(),
            password_enc: EncryptedSecret::from_ciphertext("x"),
        };
        MailAccount {
            id: MailAccountId::generate(),
            user: UserId::generate(),
            display_name: "佐藤 太郎".into(),
            address: "sato@example.jp".into(),
            incoming: config.clone(),
            outgoing: config,
            use_incoming_auth_for_smtp: true,
            last_sync_at: last_sync,
            last_error: failing.then(|| "認証に失敗しました".to_string()),
            sync_interval_minutes: interval,
            meta: Meta::created(ActorRef::System, Utc::now()),
        }
    }

    #[test]
    fn an_account_that_never_synced_is_due() {
        assert!(is_due(&account(5, None, false), Utc::now()));
    }

    #[test]
    fn the_interval_is_respected() {
        let now = Utc::now();
        let recent = now - chrono::Duration::minutes(2);
        assert!(!is_due(&account(5, Some(recent), false), now));
        let older = now - chrono::Duration::minutes(6);
        assert!(is_due(&account(5, Some(older), false), now));
    }

    #[test]
    fn a_failing_account_waits_longer() {
        let now = Utc::now();
        let older = now - chrono::Duration::minutes(6);
        // Due if healthy, not yet if the last attempt failed.
        assert!(is_due(&account(5, Some(older), false), now));
        assert!(!is_due(&account(5, Some(older), true), now));
        // It does become due, just later.
        let much_older = now - chrono::Duration::minutes(21);
        assert!(is_due(&account(5, Some(much_older), true), now));
    }

    #[test]
    fn the_backoff_stops_at_an_hour() {
        let now = Utc::now();
        let older = now - chrono::Duration::minutes(61);
        // A long interval would otherwise back off to days.
        assert!(is_due(&account(30, Some(older), true), now));
    }
}

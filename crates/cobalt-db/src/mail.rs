//! Mail accounts, folders and header summaries (F-09, screens S-08 and
//! S-13-3).
//!
//! Mail is the one part of cobalt with no administrative dimension: the only
//! question ever asked is whether the account belongs to the caller
//! (`design/08_authz.md` §7). No management authority reaches it, and neither
//! does the 「管理者」 organization's.
//!
//! Bodies and attachments are never written here. What is stored is the header
//! summary that draws the list (`design/07_data_model.md` §6.3); opening a mail
//! goes back to the server.

use chrono::{DateTime, Utc};
use cobalt_core::ids::{MailAccountId, MailFolderId, MailHeaderId, UserId};
use cobalt_core::messages;
use cobalt_core::models::common::{ActorRef, Meta};
use cobalt_core::models::mail::{MailAccount, MailFolder, MailFolderRole, MailHeader};

use crate::error::{DbError, DbResult};
use crate::rows::{first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// Most headers one listing returns.
///
/// A mailbox can hold far more than a person will scroll through; the sync
/// keeps the recent tail and the screen pages no further back than this.
pub const HEADER_PAGE: usize = 200;

impl Db {
    /// The caller's own accounts, in the order they were added.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn mail_accounts_of(&self, user: &UserId) -> DbResult<Vec<MailAccount>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM mail_account \
                 WHERE user = $user AND disabled = false ORDER BY created_at ASC"
            ))
            .bind(("user", user.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// Every active account, whoever owns it — for the periodic fetch only
    /// (`design/09_runtime_spec.md` §7.1), which runs without a caller.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn all_mail_accounts(&self) -> DbResult<Vec<MailAccount>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM mail_account WHERE disabled = false"
            ))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// One account, whoever owns it. Callers that act for a person must use
    /// [`Db::require_own_account`] instead.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_mail_account(&self, id: &MailAccountId) -> DbResult<Option<MailAccount>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('mail_account', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Fetch an account the caller owns, refusing without saying whether it
    /// exists (`design/08_authz.md` §11).
    ///
    /// # Errors
    /// [`DbError::Domain`] carrying 「この情報を参照する権限がありません」.
    pub async fn require_own_account(
        &self,
        user: &UserId,
        id: &MailAccountId,
    ) -> DbResult<MailAccount> {
        self.find_mail_account(id)
            .await?
            .filter(|account| account.meta.is_active())
            .filter(|account| account.user == *user)
            .ok_or_else(|| DbError::conflict(messages::FORBIDDEN))
    }

    /// Write an account back.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_mail_account(&self, account: &MailAccount) -> DbResult<()> {
        let content = crate::rows::content_of(account)?;
        self.inner
            .query("UPSERT type::record('mail_account', $key) CONTENT $content")
            .bind(("key", account.id.as_str().to_string()))
            .bind(("content", content))
            .await?
            .check()?;
        Ok(())
    }

    /// Remove an account and everything that hangs from it.
    ///
    /// Physical, not logical: `design/09_runtime_spec.md` §7.1 says the folders
    /// and headers go with it. Nothing of value is lost — the mail itself lives
    /// on the mail server, and cobalt held only a cached index of it.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the account is not the caller's.
    pub async fn delete_mail_account(&self, user: &UserId, id: &MailAccountId) -> DbResult<()> {
        self.require_own_account(user, id).await?;
        for folder in self.mail_folders_of(id).await? {
            self.inner
                .query("DELETE mail_header WHERE folder = $folder")
                .bind(("folder", folder.id.as_str().to_string()))
                .await?
                .check()?;
        }
        self.inner
            .query("DELETE mail_folder WHERE account = $account")
            .bind(("account", id.as_str().to_string()))
            .await?
            .check()?;
        self.inner
            .query("DELETE type::record('mail_account', $key)")
            .bind(("key", id.as_str().to_string()))
            .await?
            .check()?;
        Ok(())
    }

    /// The folders of one account, the standard ones first.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn mail_folders_of(&self, account: &MailAccountId) -> DbResult<Vec<MailFolder>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM mail_folder WHERE account = $account"
            ))
            .bind(("account", account.as_str().to_string()))
            .await?
            .take(0)?;
        let mut folders: Vec<MailFolder> = rows_to_models(rows)?;
        folders.sort_by_key(|folder| (role_order(folder.role), folder.remote_name.clone()));
        Ok(folders)
    }

    /// One folder, with the account it belongs to for the ownership check.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the folder is not reachable by this user.
    pub async fn require_own_folder(
        &self,
        user: &UserId,
        id: &MailFolderId,
    ) -> DbResult<(MailFolder, MailAccount)> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('mail_folder', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        let folder: MailFolder =
            first_row_to_model(rows)?.ok_or_else(|| DbError::conflict(messages::FORBIDDEN))?;
        let account = self.require_own_account(user, &folder.account).await?;
        Ok((folder, account))
    }

    /// Bring the recorded folders in line with what the server offers.
    ///
    /// Folders that vanished server-side are removed together with their
    /// headers: keeping them would leave the screen offering a mailbox that no
    /// longer exists.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn reconcile_mail_folders(
        &self,
        account: &MailAccountId,
        remote: &[(String, MailFolderRole)],
        actor: &UserId,
    ) -> DbResult<Vec<MailFolder>> {
        let existing = self.mail_folders_of(account).await?;

        for (remote_name, role) in remote {
            match existing
                .iter()
                .find(|folder| folder.remote_name == *remote_name)
            {
                Some(held) if held.role == *role => {}
                Some(held) => {
                    let mut updated = held.clone();
                    updated.role = *role;
                    updated
                        .meta
                        .touch(ActorRef::User(actor.clone()), Utc::now());
                    self.save_mail_folder(&updated).await?;
                }
                None => {
                    self.save_mail_folder(&MailFolder {
                        id: MailFolderId::generate(),
                        account: account.clone(),
                        remote_name: remote_name.clone(),
                        role: *role,
                        unread_count: 0,
                        meta: Meta::created(ActorRef::User(actor.clone()), Utc::now()),
                    })
                    .await?;
                }
            }
        }

        for held in &existing {
            if remote.iter().any(|(name, _)| *name == held.remote_name) {
                continue;
            }
            self.inner
                .query("DELETE mail_header WHERE folder = $folder")
                .bind(("folder", held.id.as_str().to_string()))
                .await?
                .check()?;
            self.inner
                .query("DELETE type::record('mail_folder', $key)")
                .bind(("key", held.id.as_str().to_string()))
                .await?
                .check()?;
        }
        self.mail_folders_of(account).await
    }

    /// Write a folder back.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_mail_folder(&self, folder: &MailFolder) -> DbResult<()> {
        let content = crate::rows::content_of(folder)?;
        self.inner
            .query("UPSERT type::record('mail_folder', $key) CONTENT $content")
            .bind(("key", folder.id.as_str().to_string()))
            .bind(("content", content))
            .await?
            .check()?;
        Ok(())
    }

    /// The headers of one folder, newest first.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn mail_headers_of(&self, folder: &MailFolderId) -> DbResult<Vec<MailHeader>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM mail_header \
                 WHERE folder = $folder ORDER BY sent_at DESC LIMIT {HEADER_PAGE}"
            ))
            .bind(("folder", folder.as_str().to_string()))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// One header, checked against its owner.
    ///
    /// # Errors
    /// [`DbError::Domain`] when it is not the caller's.
    pub async fn require_own_header(
        &self,
        user: &UserId,
        id: &MailHeaderId,
    ) -> DbResult<(MailHeader, MailFolder, MailAccount)> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('mail_header', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        let header: MailHeader =
            first_row_to_model(rows)?.ok_or_else(|| DbError::conflict(messages::FORBIDDEN))?;
        let (folder, account) = self.require_own_folder(user, &header.folder).await?;
        Ok((header, folder, account))
    }

    /// The highest identifier already recorded in a folder, which is where the
    /// next sync starts from.
    ///
    /// Compared numerically when both sides look like numbers — IMAP UIDs do —
    /// and lexically otherwise, which is the best that can be said for a POP3
    /// UIDL.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn newest_remote_uid(&self, folder: &MailFolderId) -> DbResult<Option<String>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query("SELECT remote_uid FROM mail_header WHERE folder = $folder")
            .bind(("folder", folder.as_str().to_string()))
            .await?
            .take(0)?;
        let uids: Vec<String> = rows
            .iter()
            .filter_map(|row| row["remote_uid"].as_str().map(str::to_string))
            .collect();
        Ok(uids.into_iter().max_by(|left, right| {
            match (left.parse::<u64>(), right.parse::<u64>()) {
                (Ok(left), Ok(right)) => left.cmp(&right),
                _ => left.cmp(right),
            }
        }))
    }

    /// Record the headers a sync brought back.
    ///
    /// Returns how many were new, which is what decides whether a `mail_new`
    /// notification goes out (`design/08_notification.md` §1).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn record_mail_headers(
        &self,
        folder: &MailFolderId,
        summaries: Vec<NewMailHeader>,
        actor: &UserId,
    ) -> DbResult<usize> {
        let mut added = 0;
        for summary in summaries {
            if let Some(existing) = self.find_header_by_uid(folder, &summary.remote_uid).await? {
                // A header already held is refreshed rather than duplicated:
                // its read state may have changed on the server.
                let mut updated = existing;
                updated.seen = summary.seen;
                self.save_mail_header(&updated).await?;
                continue;
            }
            self.save_mail_header(&MailHeader {
                id: MailHeaderId::generate(),
                folder: folder.clone(),
                remote_uid: summary.remote_uid,
                from_address: summary.from_address,
                from_name: summary.from_name,
                to_addresses: summary.to_addresses,
                subject: summary.subject,
                sent_at: summary.sent_at,
                has_attachment: summary.has_attachment,
                seen: summary.seen,
                size: summary.size,
                meta: Meta::created(ActorRef::User(actor.clone()), Utc::now()),
            })
            .await?;
            added += 1;
        }
        self.refresh_unread_count(folder).await?;
        Ok(added)
    }

    /// One header of a folder by its server-side identifier.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_header_by_uid(
        &self,
        folder: &MailFolderId,
        remote_uid: &str,
    ) -> DbResult<Option<MailHeader>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM mail_header \
                 WHERE folder = $folder AND remote_uid = $uid LIMIT 1"
            ))
            .bind(("folder", folder.as_str().to_string()))
            .bind(("uid", remote_uid.to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Write a header back and keep the folder's unread count in step.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn save_mail_header(&self, header: &MailHeader) -> DbResult<()> {
        let content = crate::rows::content_of(header)?;
        self.inner
            .query("UPSERT type::record('mail_header', $key) CONTENT $content")
            .bind(("key", header.id.as_str().to_string()))
            .bind(("content", content))
            .await?
            .check()?;
        Ok(())
    }

    /// Forget one header — the record of a mail that has moved or gone.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn forget_mail_header(&self, header: &MailHeader) -> DbResult<()> {
        self.inner
            .query("DELETE type::record('mail_header', $key)")
            .bind(("key", header.id.as_str().to_string()))
            .await?
            .check()?;
        self.refresh_unread_count(&header.folder).await
    }

    /// Recount a folder's unread mails from the headers it holds.
    ///
    /// Derived rather than adjusted: an increment can drift out of step with
    /// what is actually there, and the count is small enough to recompute.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn refresh_unread_count(&self, folder: &MailFolderId) -> DbResult<()> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(
                "SELECT count() AS total FROM mail_header \
                 WHERE folder = $folder AND seen = false GROUP ALL",
            )
            .bind(("folder", folder.as_str().to_string()))
            .await?
            .take(0)?;
        let unread = rows
            .first()
            .and_then(|row| row["total"].as_u64())
            .unwrap_or(0);

        let held: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('mail_folder', $key)"
            ))
            .bind(("key", folder.as_str().to_string()))
            .await?
            .take(0)?;
        let Some(mut record): Option<MailFolder> = first_row_to_model(held)? else {
            return Ok(());
        };
        let counted = u32::try_from(unread).unwrap_or(u32::MAX);
        if record.unread_count == counted {
            return Ok(());
        }
        record.unread_count = counted;
        self.save_mail_folder(&record).await
    }
}

/// The parts of a fetched header that go into the record.
///
/// Kept separate from [`MailHeader`] so `cobalt-mail` does not have to build
/// identifiers or metadata it knows nothing about.
#[derive(Debug, Clone)]
pub struct NewMailHeader {
    pub remote_uid: String,
    pub from_address: String,
    pub from_name: Option<String>,
    pub to_addresses: Vec<String>,
    pub subject: Option<String>,
    pub sent_at: DateTime<Utc>,
    pub has_attachment: bool,
    pub seen: bool,
    pub size: Option<u64>,
}

/// The order the mailbox list draws the standard folders in
/// (`design/screen_mail.md` §1).
fn role_order(role: MailFolderRole) -> u8 {
    match role {
        MailFolderRole::Inbox => 0,
        MailFolderRole::Sent => 1,
        MailFolderRole::Drafts => 2,
        MailFolderRole::Trash => 3,
        MailFolderRole::Other => 4,
    }
}

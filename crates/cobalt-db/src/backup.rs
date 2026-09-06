//! Taking and restoring backups (`design/09_runtime_spec.md` §8).
//!
//! The database is copied **logically**, through SurrealDB's own export: a
//! SurrealQL dump taken from a consistent read, which is what §8.1 asks for
//! (「一貫した時点の写しを取得する（取得中の書き込みを妨げない）」).
//! `09_runtime_spec.md` §12.5 left the mechanism to this phase because it
//! depends on what the embedded engine offers; this is what it offers, and a
//! file-level copy of a live RocksDB directory would not be consistent.
//!
//! Restoring is the dangerous half, so it is built around one rule from §8.2:
//! **a failed restore must leave the instance as it was.** The current state is
//! exported first and kept until the new one is in place. Nothing is deleted
//! before there is something to go back to.

use std::path::{Path, PathBuf};

use chrono::Utc;
use cobalt_core::ids::BackupGenerationId;
use cobalt_core::models::common::{ActorRef, Meta};
use cobalt_core::models::system::{BackupGeneration, BackupStatus, BackupTarget, BackupTrigger};

use crate::error::{DbError, DbResult};
use crate::rows::{content_of, first_row_to_model, rows_to_models, SELECT_ID};
use crate::store::Db;

/// What the database dump inside a generation is called.
pub const DATABASE_DUMP: &str = "database.surql";
/// What the storage copy inside a generation is called.
pub const STORAGE_DIR: &str = "storage";

impl Db {
    /// The generations, newest first (C-14-18).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_backup_generations(&self) -> DbResult<Vec<BackupGeneration>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM backup_generation ORDER BY started_at DESC"
            ))
            .await?
            .take(0)?;
        rows_to_models(rows)
    }

    /// One generation by identifier.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn find_backup_generation(
        &self,
        id: &BackupGenerationId,
    ) -> DbResult<Option<BackupGeneration>> {
        let rows: Vec<serde_json::Value> = self
            .inner
            .query(format!(
                "SELECT {SELECT_ID} FROM type::record('backup_generation', $key)"
            ))
            .bind(("key", id.as_str().to_string()))
            .await?
            .take(0)?;
        first_row_to_model(rows)
    }

    /// Open a generation as `running` before any work starts (§8.1 step 1).
    ///
    /// Recorded first so that a run which dies partway leaves a `running` row
    /// rather than no trace: an operator who sees one knows a backup was
    /// attempted, which they could not know from an absence.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn begin_backup(
        &self,
        label: &str,
        targets: &[BackupTarget],
        trigger: BackupTrigger,
        path: &Path,
        actor: ActorRef,
    ) -> DbResult<BackupGeneration> {
        let now = Utc::now();
        let generation = BackupGeneration {
            id: BackupGenerationId::generate(),
            label: label.to_string(),
            targets: targets.to_vec(),
            size_bytes: None,
            started_at: now,
            finished_at: None,
            status: BackupStatus::Running,
            trigger,
            error_message: None,
            path: Some(path.display().to_string()),
            meta: Meta::created(actor, now),
        };
        self.save_backup_generation(&generation).await?;
        Ok(generation)
    }

    /// Close a generation, one way or the other (§8.1 step 5).
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn finish_backup(
        &self,
        mut generation: BackupGeneration,
        outcome: Result<u64, String>,
    ) -> DbResult<BackupGeneration> {
        let now = Utc::now();
        generation.finished_at = Some(now);
        match outcome {
            Ok(size) => {
                generation.status = BackupStatus::Succeeded;
                generation.size_bytes = Some(size);
            }
            Err(reason) => {
                generation.status = BackupStatus::Failed;
                // 理由は運用者が直すためのもの。秘密は載らない
                // （経路とエラーの文言まで）。
                generation.error_message = Some(reason);
            }
        }
        generation
            .meta
            .touch(generation.meta.created_by.clone(), now);
        self.save_backup_generation(&generation).await?;
        Ok(generation)
    }

    /// Forget a generation's record (E-14-25).
    ///
    /// The files are removed by the caller, which owns the file system; this
    /// only drops the row. A physical delete, unlike everything else in cobalt:
    /// a generation whose files are gone is not a historical fact worth
    /// keeping, and the list would fill with entries nobody can restore from.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn delete_backup_generation(&self, id: &BackupGenerationId) -> DbResult<()> {
        self.inner
            .query("DELETE type::record('backup_generation', $key)")
            .bind(("key", id.as_str().to_string()))
            .await?
            .check()?;
        Ok(())
    }

    /// The generations past the number to keep, oldest first (§8.1 step 6).
    ///
    /// Only successful ones count towards the limit: a run that failed holds
    /// no data, so keeping five of them would push out five real backups.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn backup_generations_to_prune(
        &self,
        keep: usize,
    ) -> DbResult<Vec<BackupGeneration>> {
        let all = self.list_backup_generations().await?;
        let succeeded: Vec<BackupGeneration> = all
            .into_iter()
            .filter(|generation| generation.status == BackupStatus::Succeeded)
            .collect();
        if succeeded.len() <= keep {
            return Ok(Vec::new());
        }
        Ok(succeeded.into_iter().skip(keep).collect())
    }

    /// Write a consistent dump of the database to `file` (§8.1 step 2).
    ///
    /// # Errors
    /// [`DbError::Domain`] when the engine refuses.
    pub async fn export_to(&self, file: &Path) -> DbResult<()> {
        self.inner
            .export(file.display().to_string())
            .await
            .map_err(|error| DbError::conflict(format!("データベースを書き出せません: {error}")))
    }

    /// Replace the database with the contents of `file`.
    ///
    /// **Everything currently stored is removed first.** §8.2 calls a restore
    /// 「全体の置き換え」 — importing on top would merge the two, leaving rows
    /// that the chosen generation never contained.
    ///
    /// # Errors
    /// [`DbError::Domain`] when the clearing or the import fails. The caller is
    /// expected to hold a stash and put it back.
    pub async fn import_from(&self, file: &Path) -> DbResult<()> {
        self.clear_all().await?;
        self.inner
            .import(file)
            .await
            .map_err(|error| DbError::conflict(format!("データベースを復元できません: {error}")))
    }

    /// Remove every record, leaving the schema definitions to be re-applied by
    /// the import.
    async fn clear_all(&self) -> DbResult<()> {
        // 記録のある表を1つずつ空にする。`REMOVE DATABASE` は接続そのものが
        // 参照している定義まで落とすため、書き戻しの途中で入れ物を失う。
        for table in TABLES {
            self.inner
                .query(format!("DELETE {table}"))
                .await?
                .check()
                .map_err(|error| DbError::conflict(format!("{table} を空にできません: {error}")))?;
        }
        Ok(())
    }

    /// Write the record, whatever changed.
    async fn save_backup_generation(&self, generation: &BackupGeneration) -> DbResult<()> {
        self.inner
            .query("UPSERT type::record('backup_generation', $key) CONTENT $content")
            .bind(("key", generation.id.as_str().to_string()))
            .bind(("content", content_of(generation)?))
            .await?
            .check()?;
        Ok(())
    }

    /// Put generation records back after a restore replaced them.
    ///
    /// The dump carries whatever generations existed when it was taken, so a
    /// restore to an old backup would drop every newer one from the list —
    /// while their files sit on disk, unreachable from the screen. The rows
    /// are metadata about backups rather than the data being restored, so they
    /// are written back and the operator keeps the ability to move forward
    /// again.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn restore_generation_records(
        &self,
        generations: &[BackupGeneration],
    ) -> DbResult<()> {
        for generation in generations {
            self.save_backup_generation(generation).await?;
        }
        Ok(())
    }
}

/// Every table cobalt writes to.
///
/// Listed rather than discovered so that clearing is deliberate: a table added
/// later and forgotten here would survive a restore and mix old rows into the
/// restored state. A test walks this list against the schema.
///
/// **Everything is cleared, including the audit log and the generation list.**
/// The dump carries those tables too, so leaving a row in place makes the
/// import collide with it — which is how the first version of this failed.
pub const TABLES: [&str; 33] = [
    "organization",
    "department",
    "user",
    "affiliation",
    "admin_grant",
    "local_credential",
    "sso_link",
    "session",
    "chat_space",
    "message",
    "reaction",
    "read_mark",
    "storage_node",
    "mail_account",
    "mail_folder",
    "mail_header",
    "event",
    "event_exception",
    "meeting",
    "meeting_participation",
    "wiki_page",
    "project",
    "issue",
    "attendance",
    "request_form",
    "request",
    "delegation",
    "notification",
    "notification_preference",
    "push_subscription",
    "system_setting",
    // 監査ログは置き換わる。`09_runtime_spec.md` §8.2 step 6 が
    // 「復旧後のDBには、復旧前の記録は含まれない」と明記しており、
    // だからこそ復旧の事実を標準出力にも残している。
    "audit_log",
    // 世代の記録も一度消す。ダンプに含まれているので、残すと取り込みが
    // 衝突する。復旧の後で、消える前の一覧を書き戻す（`restore` を参照）。
    "backup_generation",
];

/// The label a generation gets, from the moment it started.
pub fn label_for(at: chrono::DateTime<Utc>) -> String {
    at.format("%Y-%m-%d_%H%M%S").to_string()
}

/// Where one generation's files live under the configured backup path.
pub fn generation_dir(root: &Path, label: &str) -> PathBuf {
    root.join(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_reads_as_the_specification_writes_it() {
        let at = chrono::DateTime::parse_from_rfc3339("2026-08-08T02:00:00Z")
            .expect("timestamp")
            .with_timezone(&Utc);
        // 07 §9.5 の例は `2026-08-08_020000`。
        assert_eq!(label_for(at), "2026-08-08_020000");
    }

    #[test]
    fn a_generation_sits_in_its_own_directory() {
        let path = generation_dir(Path::new("/var/backups/cobalt"), "2026-08-08_020000");
        assert!(path.ends_with("2026-08-08_020000"));
    }

    #[test]
    fn the_table_list_has_no_duplicates() {
        let mut sorted = TABLES.to_vec();
        sorted.sort_unstable();
        let before = sorted.len();
        sorted.dedup();
        assert_eq!(sorted.len(), before, "同じ表が二度並んでいる");
    }

    #[test]
    fn the_clear_list_covers_every_table_the_schema_declares() {
        // 表を足してここへ書き忘れると、その行だけが復旧を生き延びて
        // 復元した状態に古いものが混ざる。読み落としでは気づけないので、
        // スキーマの宣言と突き合わせる。
        let store = include_str!("store.rs");
        // 表名は、空白でも引用符でも閉じ括弧でも終わる。`ON TABLE x")` の
        // ように行末に来る形（`REMOVE INDEX`）があるため、空白だけを区切りに
        // 見ると `x")` を表名として拾ってしまう。
        let mut declared: Vec<&str> = store
            .split("ON TABLE ")
            .skip(1)
            .filter_map(|tail| tail.split([' ', '"', ')', '\n']).next())
            .filter(|name| !name.is_empty())
            .chain(
                store
                    .split("DEFINE TABLE IF NOT EXISTS ")
                    .skip(1)
                    .filter_map(|tail| tail.split(['"', ' ']).next()),
            )
            .collect();
        declared.sort_unstable();
        declared.dedup();

        let missing: Vec<&str> = declared
            .into_iter()
            .filter(|table| !TABLES.contains(table))
            .collect();
        assert!(missing.is_empty(), "消す一覧に無い表: {missing:?}");
    }

    #[test]
    fn nothing_is_left_behind_for_the_import_to_collide_with() {
        // ダンプは全表を含む。1つでも残すと「既に存在します」で
        // 取り込みが止まり、しかも退避からの復元も同じ理由で止まる。
        for table in ["audit_log", "backup_generation"] {
            assert!(TABLES.contains(&table), "{table} も消す必要がある");
        }
    }
}

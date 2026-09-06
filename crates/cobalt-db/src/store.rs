//! The embedded database (`design/01_requirements.md` §7): one SurrealDB
//! instance over RocksDB, opened by the single cobalt process.
//!
//! Repositories are inherent methods on [`Db`], grouped by subject in the
//! sibling modules. Cloning a [`Db`] is cheap — it shares one connection —
//! which is what lets it sit in the request state and in the background jobs
//! at the same time.

use std::path::Path;
use std::sync::Arc;

use surrealdb::engine::local::{Db as LocalDb, RocksDb};
use surrealdb::Surreal;

use crate::error::DbResult;

/// Namespace holding every cobalt table.
const NAMESPACE: &str = "cobalt";
/// The single database inside that namespace.
const DATABASE: &str = "main";

/// Handle to the embedded database.
#[derive(Clone)]
pub struct Db {
    pub(crate) inner: Arc<Surreal<LocalDb>>,
    /// Serialises the first-run construction of `design/09_runtime_spec.md`
    /// §1.2, so two concurrent starts cannot both decide the 「管理者」
    /// organization is missing.
    pub(crate) bootstrap_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Db {
    /// Open the database at `path`, creating the directory and the schema when
    /// they are absent.
    ///
    /// RocksDB takes an exclusive lock on the directory, so exactly one handle
    /// may hold it — which matches the constraint of
    /// `design/05_non_functional.md` §9 that the data directory is never opened
    /// by two processes at once.
    ///
    /// # Errors
    /// [`DbError::Io`](crate::DbError::Io) when the directory cannot be made,
    /// [`DbError::Surreal`](crate::DbError::Surreal) when the store cannot be
    /// opened or the schema cannot be applied.
    pub async fn connect(path: impl AsRef<Path>) -> DbResult<Self> {
        let path = path.as_ref();
        std::fs::create_dir_all(path)?;
        let inner = Surreal::new::<RocksDb>(path).await?;
        inner.use_ns(NAMESPACE).use_db(DATABASE).await?;
        let db = Self {
            inner: Arc::new(inner),
            bootstrap_lock: Arc::new(tokio::sync::Mutex::new(())),
        };
        db.apply_schema().await?;
        Ok(db)
    }

    /// Declare the tables and the indexes that back cobalt's uniqueness and
    /// lookup guarantees.
    ///
    /// Every statement is `IF NOT EXISTS`, so this runs on each start and is
    /// the place a later schema revision is added
    /// (`design/09_runtime_spec.md` §1.3).
    async fn apply_schema(&self) -> DbResult<()> {
        self.inner
            // --- 基盤 -----------------------------------------------------
            // 組織名は全組織で一意（07 §3.1）。ストレージのディレクトリ名に
            // なるため、無効化された組織も含めて衝突を許さない。
            .query("DEFINE INDEX IF NOT EXISTS organization_name ON TABLE organization COLUMNS name UNIQUE")
            .query("DEFINE INDEX IF NOT EXISTS department_org ON TABLE department COLUMNS organization")
            .query("DEFINE INDEX IF NOT EXISTS department_parent ON TABLE department COLUMNS parent")
            // メールアドレスは全ユーザで一意（07 §3.3）。
            .query("DEFINE INDEX IF NOT EXISTS user_email ON TABLE user COLUMNS email UNIQUE")
            .query("DEFINE INDEX IF NOT EXISTS affiliation_user ON TABLE affiliation COLUMNS user")
            .query("DEFINE INDEX IF NOT EXISTS affiliation_org ON TABLE affiliation COLUMNS organization")
            .query("DEFINE INDEX IF NOT EXISTS affiliation_dept ON TABLE affiliation COLUMNS department")
            .query("DEFINE INDEX IF NOT EXISTS admin_grant_target ON TABLE admin_grant COLUMNS target_department")
            .query("DEFINE TABLE IF NOT EXISTS local_credential")
            .query("DEFINE INDEX IF NOT EXISTS sso_link_subject ON TABLE sso_link COLUMNS issuer, subject UNIQUE")
            .query("DEFINE INDEX IF NOT EXISTS session_user ON TABLE session COLUMNS user")
            .query("DEFINE INDEX IF NOT EXISTS session_expires ON TABLE session COLUMNS expires_at")
            // --- Chat -----------------------------------------------------
            // The space table is declared outright: the screen reads the list
            // before anything has been written, and a SELECT from a table that
            // does not exist is an error rather than an empty answer.
            .query("DEFINE TABLE IF NOT EXISTS chat_space")
            .query("DEFINE TABLE IF NOT EXISTS message")
            .query("DEFINE TABLE IF NOT EXISTS reaction")
            .query("DEFINE TABLE IF NOT EXISTS read_mark")
            .query("DEFINE INDEX IF NOT EXISTS message_space ON TABLE message COLUMNS space")
            .query("DEFINE INDEX IF NOT EXISTS message_sent ON TABLE message COLUMNS sent_at")
            .query("DEFINE INDEX IF NOT EXISTS reaction_message ON TABLE reaction COLUMNS message")
            .query("DEFINE INDEX IF NOT EXISTS read_mark_space ON TABLE read_mark COLUMNS space, user UNIQUE")
            // --- ストレージ -----------------------------------------------
            .query("DEFINE INDEX IF NOT EXISTS storage_node_parent ON TABLE storage_node COLUMNS parent")
            // 経路の一意制約は**外す**。削除は論理削除なので、消した節点は
            // 経路を抱えたまま残る。同じ名前を作り直すと同じ経路になり、
            // 制約に触れて書き込みが拒まれる——しかも `.check()` を通す前は
            // それが黙って捨てられ、「作成しました」と出たまま一覧に現れない
            // という形で表に出ていた（実機確認 2026-08-26）。
            //
            // 同じ名前が同じ親の下に2つできないことは `find_child_by_name`
            // が見ており、そちらは**生きている節点だけ**を数える。制約は
            // 索引としてだけ残す。
            .query("REMOVE INDEX IF EXISTS storage_node_path ON TABLE storage_node")
            .query("DEFINE INDEX IF NOT EXISTS storage_node_fs_path ON TABLE storage_node COLUMNS fs_path")
            .query("DEFINE INDEX IF NOT EXISTS storage_node_owner ON TABLE storage_node COLUMNS owner_user")
            // --- メール ---------------------------------------------------
            // 宣言しておく理由は chat_space と同じ：画面は何も書かれていない
            // 状態から一覧を読む。
            .query("DEFINE TABLE IF NOT EXISTS mail_account")
            .query("DEFINE TABLE IF NOT EXISTS mail_folder")
            .query("DEFINE TABLE IF NOT EXISTS mail_header")
            .query("DEFINE INDEX IF NOT EXISTS mail_account_user ON TABLE mail_account COLUMNS user")
            .query("DEFINE INDEX IF NOT EXISTS mail_folder_account ON TABLE mail_folder COLUMNS account")
            .query("DEFINE INDEX IF NOT EXISTS mail_header_folder ON TABLE mail_header COLUMNS folder, remote_uid UNIQUE")
            // --- スケジュール・会議 ---------------------------------------
            .query("DEFINE TABLE IF NOT EXISTS event")
            .query("DEFINE TABLE IF NOT EXISTS event_exception")
            .query("DEFINE INDEX IF NOT EXISTS event_org ON TABLE event COLUMNS organization")
            .query("DEFINE INDEX IF NOT EXISTS event_organizer ON TABLE event COLUMNS organizer")
            .query("DEFINE INDEX IF NOT EXISTS event_exception_event ON TABLE event_exception COLUMNS event")
            .query("DEFINE INDEX IF NOT EXISTS meeting_token ON TABLE meeting COLUMNS join_url_token UNIQUE")
            .query("DEFINE INDEX IF NOT EXISTS participation_meeting ON TABLE meeting_participation COLUMNS meeting")
            // --- Wiki -----------------------------------------------------
            // 宣言しておく理由は chat_space と同じ：S-11-1 は、まだ1件も
            // 書かれていない状態から一覧を読む。
            .query("DEFINE TABLE IF NOT EXISTS wiki_page")
            .query("DEFINE INDEX IF NOT EXISTS wiki_page_org ON TABLE wiki_page COLUMNS organization")
            .query("DEFINE INDEX IF NOT EXISTS wiki_page_author ON TABLE wiki_page COLUMNS author")
            // --- 横断 -----------------------------------------------------
            .query("DEFINE TABLE IF NOT EXISTS notification")
            .query("DEFINE INDEX IF NOT EXISTS notification_recipient ON TABLE notification COLUMNS recipient, occurred_at")
            .query("DEFINE TABLE IF NOT EXISTS notification_preference")
            // 宣言しておく理由は chat_space と同じ：S-13-4 は、まだ何も
            // 登録されていない状態から購読の一覧を読む。
            .query("DEFINE TABLE IF NOT EXISTS push_subscription")
            .query("DEFINE INDEX IF NOT EXISTS push_subscription_endpoint ON TABLE push_subscription COLUMNS endpoint UNIQUE")
            .query("DEFINE TABLE IF NOT EXISTS system_setting")
            .query("DEFINE INDEX IF NOT EXISTS backup_label ON TABLE backup_generation COLUMNS label UNIQUE")
            .query("DEFINE INDEX IF NOT EXISTS audit_log_at ON TABLE audit_log COLUMNS occurred_at")
            .query("DEFINE INDEX IF NOT EXISTS audit_log_category ON TABLE audit_log COLUMNS category")
            // --- プロジェクト・課題・勤怠・ワークフロー -------------------
            // 宣言しておく理由は chat_space と同じ：これらの画面はどれも、
            // まだ1件も書かれていない状態から一覧を読む。加えて定期処理が
            // 起動直後に走るため、宣言が無いと誰かが最初の1件を作るまで
            // 毎回「テーブルがありません」を記録し続ける。
            .query("DEFINE TABLE IF NOT EXISTS project")
            .query("DEFINE TABLE IF NOT EXISTS issue")
            .query("DEFINE TABLE IF NOT EXISTS attendance")
            .query("DEFINE TABLE IF NOT EXISTS request_form")
            .query("DEFINE TABLE IF NOT EXISTS request")
            .query("DEFINE TABLE IF NOT EXISTS delegation")
            .query("DEFINE INDEX IF NOT EXISTS project_org ON TABLE project COLUMNS organization")
            .query("DEFINE INDEX IF NOT EXISTS issue_project ON TABLE issue COLUMNS project")
            .query("DEFINE INDEX IF NOT EXISTS issue_due ON TABLE issue COLUMNS due_on")
            // 1人1日1件（07 §14.1）。二重登録は集計を静かに狂わせるので、
            // 一意にして書き込みの時点で止める。
            .query("DEFINE INDEX IF NOT EXISTS attendance_user_day ON TABLE attendance COLUMNS user, work_date UNIQUE")
            .query("DEFINE INDEX IF NOT EXISTS request_form_org ON TABLE request_form COLUMNS organization")
            .query("DEFINE INDEX IF NOT EXISTS request_applicant ON TABLE request COLUMNS applicant")
            .query("DEFINE INDEX IF NOT EXISTS request_status ON TABLE request COLUMNS status")
            .query("DEFINE INDEX IF NOT EXISTS delegation_delegate ON TABLE delegation COLUMNS delegate")
            .query("DEFINE INDEX IF NOT EXISTS delegation_user ON TABLE delegation COLUMNS user")
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The domain identifier becomes the record key and comes back as a plain
    /// string, which is the assumption [`crate::rows`] rests on.
    #[tokio::test]
    async fn a_record_key_projects_back_to_a_plain_string() {
        let dir = tempfile::tempdir().expect("temp dir");
        let db = Db::connect(dir.path()).await.expect("connect");

        db.inner
            .query("CREATE type::record('organization', $key) CONTENT $body")
            .bind(("key", "ORG-ABC12345"))
            .bind(("body", serde_json::json!({ "name": "やまと商事" })))
            .await
            .expect("create");

        let rows: Vec<serde_json::Value> = db
            .inner
            .query(format!(
                "SELECT {} FROM organization",
                crate::rows::SELECT_ID
            ))
            .await
            .expect("select")
            .take(0)
            .expect("take");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["cobalt_id"], serde_json::json!("ORG-ABC12345"));
    }
}

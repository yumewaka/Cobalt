//! The append-only audit log (`design/07_data_model.md` §9.6,
//! `design/09_runtime_spec.md` §10).
//!
//! Recording is synchronous and a failure to record fails the operation that
//! caused it: a gap in the log is not acceptable. Labels are captured at the
//! moment of writing so a later rename or deletion cannot rewrite history.

use chrono::{DateTime, Duration, Utc};
use cobalt_core::ids::{AuditLogId, UserId};
use cobalt_core::models::system::{AuditCategory, AuditLog, AuditResult};

use crate::error::DbResult;
use crate::rows::{content_of, rows_to_models, SELECT_ID};
use crate::store::Db;

/// One record about to be appended.
///
/// Message bodies, mail bodies, file contents, passwords and secrets never
/// belong in `detail` (`design/05_non_functional.md` §6.5).
#[derive(Debug, Clone)]
pub struct NewAuditEntry {
    /// Absent for an event with no identifiable actor, such as a failed login
    /// against an unknown identifier.
    pub actor: Option<UserId>,
    /// The actor as they were named at this moment.
    pub actor_label: String,
    pub category: AuditCategory,
    /// `create` / `update` / `disable` / `download` / `restore` / …
    pub action: String,
    pub target_kind: Option<String>,
    pub target: Option<String>,
    pub target_label: Option<String>,
    pub result: AuditResult,
    pub detail: Option<String>,
    pub remote_addr: Option<String>,
}

impl NewAuditEntry {
    /// A successful entry with only the mandatory parts filled in.
    pub fn success(
        category: AuditCategory,
        action: impl Into<String>,
        actor_label: impl Into<String>,
    ) -> Self {
        Self {
            actor: None,
            actor_label: actor_label.into(),
            category,
            action: action.into(),
            target_kind: None,
            target: None,
            target_label: None,
            result: AuditResult::Success,
            detail: None,
            remote_addr: None,
        }
    }

    /// A failed entry with only the mandatory parts filled in.
    pub fn failure(
        category: AuditCategory,
        action: impl Into<String>,
        actor_label: impl Into<String>,
    ) -> Self {
        Self {
            result: AuditResult::Failure,
            ..Self::success(category, action, actor_label)
        }
    }

    /// Attach the acting user.
    pub fn by(mut self, actor: UserId) -> Self {
        self.actor = Some(actor);
        self
    }

    /// Attach what was operated on.
    pub fn on(
        mut self,
        kind: impl Into<String>,
        id: impl Into<String>,
        label: impl Into<String>,
    ) -> Self {
        self.target_kind = Some(kind.into());
        self.target = Some(id.into());
        self.target_label = Some(label.into());
        self
    }

    /// Attach the client address.
    pub fn from_address(mut self, address: Option<String>) -> Self {
        self.remote_addr = address;
        self
    }

    /// Attach a description of what changed.
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// What S-15 is asking for.
#[derive(Debug, Clone, Default)]
pub struct AuditQuery {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    /// Matched against the actor's name as recorded, and their identifier.
    pub actor: Option<String>,
    pub category: Option<AuditCategory>,
    pub result: Option<AuditResult>,
    /// Matched against the target's name as recorded, and its identifier.
    pub target: Option<String>,
    pub limit: usize,
    pub offset: usize,
}

/// One page of results, and how many there are in total.
#[derive(Debug, Clone)]
pub struct AuditPage {
    pub entries: Vec<AuditLog>,
    pub total: usize,
}

impl AuditQuery {
    /// The `WHERE` clause and the values it needs.
    ///
    /// Built as a string with bound parameters rather than by interpolating
    /// the values: everything a person typed goes in through a binding, so a
    /// search box cannot become a query.
    fn to_sql(&self) -> (String, Vec<(&'static str, serde_json::Value)>) {
        let mut clauses: Vec<&'static str> = Vec::new();
        let mut bindings: Vec<(&'static str, serde_json::Value)> = Vec::new();

        if let Some(from) = self.from {
            clauses.push("occurred_at >= $from");
            bindings.push(("from", serde_json::Value::String(from.to_rfc3339())));
        }
        if let Some(to) = self.to {
            clauses.push("occurred_at <= $to");
            bindings.push(("to", serde_json::Value::String(to.to_rfc3339())));
        }
        if let Some(category) = self.category {
            clauses.push("category = $category");
            bindings.push((
                "category",
                serde_json::to_value(category).unwrap_or(serde_json::Value::Null),
            ));
        }
        if let Some(result) = self.result {
            clauses.push("result = $result");
            bindings.push((
                "result",
                serde_json::to_value(result).unwrap_or(serde_json::Value::Null),
            ));
        }
        if let Some(actor) = self
            .actor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            clauses.push(
                "(string::contains(actor_label, $actor) OR string::contains(actor ?? '', $actor))",
            );
            bindings.push(("actor", serde_json::Value::String(actor.to_string())));
        }
        if let Some(target) = self
            .target
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            clauses.push(
                "(string::contains(target_label ?? '', $target) OR string::contains(target ?? '', $target))",
            );
            bindings.push(("target", serde_json::Value::String(target.to_string())));
        }

        let clause = if clauses.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", clauses.join(" AND "))
        };
        (clause, bindings)
    }
}

impl Db {
    /// Append one audit record.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure. The caller must treat
    /// that as the whole operation failing (`design/09_runtime_spec.md` §10).
    pub async fn append_audit(&self, entry: NewAuditEntry) -> DbResult<AuditLog> {
        let record = AuditLog {
            id: AuditLogId::generate(),
            occurred_at: Utc::now(),
            actor: entry.actor,
            actor_label: entry.actor_label,
            category: entry.category,
            action: entry.action,
            target_kind: entry.target_kind,
            target: entry.target,
            target_label: entry.target_label,
            result: entry.result,
            detail: entry.detail,
            remote_addr: entry.remote_addr,
        };
        self.inner
            .query("CREATE type::record('audit_log', $key) CONTENT $body")
            .bind(("key", record.id.as_str().to_string()))
            .bind(("body", content_of(&record)?))
            .await?
            .check()?;
        Ok(record)
    }

    /// Read the log newest first, narrowed by category, and capped.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn list_audit_logs(
        &self,
        category: Option<AuditCategory>,
        limit: usize,
    ) -> DbResult<Vec<AuditLog>> {
        let rows: Vec<serde_json::Value> = match category {
            Some(category) => {
                let category = serde_json::to_value(category)?;
                self.inner
                    .query(format!(
                        "SELECT {SELECT_ID} FROM audit_log \
                         WHERE category = $category ORDER BY occurred_at DESC LIMIT $limit"
                    ))
                    .bind(("category", category))
                    .bind(("limit", limit as i64))
                    .await?
                    .take(0)?
            }
            None => self
                .inner
                .query(format!(
                    "SELECT {SELECT_ID} FROM audit_log ORDER BY occurred_at DESC LIMIT $limit"
                ))
                .bind(("limit", limit as i64))
                .await?
                .take(0)?,
        };
        rows_to_models(rows)
    }

    /// Delete records past their retention, per category
    /// (`design/05_non_functional.md` §6.5). The deletion itself is not
    /// recorded — that would grow without bound.
    ///
    /// # Errors
    /// Propagates a database failure.
    pub async fn purge_expired_audit_logs(&self) -> DbResult<()> {
        let retention = self.system_setting().await?.audit_retention_days;
        let now = Utc::now();
        for category in [
            AuditCategory::Login,
            AuditCategory::Organization,
            AuditCategory::Department,
            AuditCategory::User,
            AuditCategory::Permission,
            AuditCategory::File,
            AuditCategory::SystemSetting,
            AuditCategory::Backup,
        ] {
            let days = i64::from(category.retention_days(&retention));
            let cutoff = now - Duration::days(days);
            self.inner
                .query("DELETE audit_log WHERE category = $category AND occurred_at < $cutoff")
                .bind(("category", serde_json::to_value(category)?))
                .bind(("cutoff", cutoff.to_rfc3339()))
                .await?
                .check()?;
        }
        Ok(())
    }

    /// One page of the audit log, with the total the filter matches (S-15).
    ///
    /// The count travels with the page because C-15-06 shows 「1〜50件 / 1,284件」
    /// and E-15-05 refuses an export that would exceed the limit — both need to
    /// know how many there are without fetching them.
    ///
    /// Text filters match anywhere in the stored label. The labels are what was
    /// written at the time, so searching for somebody's name finds what they
    /// did under that name even after a rename (§7 の「変更前後の値」と同じ考え）.
    ///
    /// # Errors
    /// Propagates a database or serialisation failure.
    pub async fn search_audit_logs(&self, query: &AuditQuery) -> DbResult<AuditPage> {
        let (where_clause, bindings) = query.to_sql();

        let counted: Vec<serde_json::Value> = {
            let mut request = self.inner.query(format!(
                "SELECT count() AS total FROM audit_log {where_clause} GROUP ALL"
            ));
            for (name, value) in &bindings {
                request = request.bind((*name, value.clone()));
            }
            request.await?.take(0)?
        };
        let total = counted
            .first()
            .and_then(|row| row["total"].as_u64())
            .unwrap_or(0) as usize;

        let rows: Vec<serde_json::Value> = {
            let mut request = self
                .inner
                .query(format!(
                    "SELECT {SELECT_ID} FROM audit_log {where_clause}                      ORDER BY occurred_at DESC LIMIT $take START $skip"
                ))
                .bind(("take", query.limit as i64))
                .bind(("skip", query.offset as i64));
            for (name, value) in &bindings {
                request = request.bind((*name, value.clone()));
            }
            request.await?.take(0)?
        };

        Ok(AuditPage {
            entries: rows_to_models(rows)?,
            total,
        })
    }
}

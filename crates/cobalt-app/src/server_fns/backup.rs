//! バックアップ・復旧（F-16, screen S-14-6）.
//!
//! Reaching any of this needs the 「管理者」 organization, like the rest of
//! S-14. Restoring additionally throws every session away when it succeeds, so
//! the person who ran it is signed out along with everybody else — that is what
//! §8.2 step 5 asks for, and it falls out of replacing the session table.

use leptos::prelude::*;

use crate::server_fns::views::BackupSettingsView;

/// The generations and the settings S-14-6 shows.
#[server(GetBackupSettings, "/api")]
pub async fn get_backup_settings() -> Result<BackupSettingsView, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, state};
    use crate::server_fns::support::to_server_error;
    use cobalt_core::authz::can_administer_system;
    use cobalt_core::models::system::BackupTarget;

    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();
    let setting = app.db.system_setting().await.map_err(to_server_error)?;
    let generations = app
        .db
        .list_backup_generations()
        .await
        .map_err(to_server_error)?;

    Ok(BackupSettingsView {
        path: setting.backup_path.clone().unwrap_or_default(),
        include_database: setting.backup_targets.is_empty()
            || setting.backup_targets.contains(&BackupTarget::Database),
        include_storage: setting.backup_targets.is_empty()
            || setting.backup_targets.contains(&BackupTarget::Storage),
        schedule_enabled: setting.backup_schedule_enabled,
        schedule_time: setting
            .backup_time
            .map(|at| at.format("%H:%M").to_string())
            .unwrap_or_else(|| "02:00".to_string()),
        keep_generations: setting.backup_keep_generations,
        rows: generations.iter().map(to_row).collect(),
        // 保守モード中は画面から何もさせない。
        under_maintenance: app.under_maintenance().await,
    })
}

/// Save the backup settings (E-14-21).
#[server(SaveBackupSettings, "/api")]
pub async fn save_backup_settings(
    path: String,
    include_database: bool,
    include_storage: bool,
    schedule_enabled: bool,
    schedule_time: String,
    keep_generations: u32,
) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, to_domain_error, to_server_error};
    use cobalt_core::authz::can_administer_system;
    use cobalt_core::models::system::BackupTarget;
    use cobalt_core::settings::validate_backup_path;

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();
    let setting = app.db.system_setting().await.map_err(to_server_error)?;

    let wanted = path.trim().to_string();
    if !wanted.is_empty() {
        // ストレージ root の配下は不可（§5）。root ごと失う置き方を防ぐ。
        validate_backup_path(&wanted, setting.storage_root_path.as_deref())
            .map_err(to_domain_error)?;
    }
    if !(1..=100).contains(&keep_generations) {
        return Err(ServerFnError::new(cobalt_core::messages::RANGE_1_TO_100));
    }
    let at =
        cobalt_core::models::common::ClockTime::parse_from_str(schedule_time.trim(), "%H:%M").ok();
    if schedule_enabled && at.is_none() {
        return Err(ServerFnError::new("定期実行の時刻を入力してください"));
    }

    let mut targets = Vec::new();
    if include_database {
        targets.push(BackupTarget::Database);
    }
    if include_storage {
        targets.push(BackupTarget::Storage);
    }
    if targets.is_empty() {
        return Err(ServerFnError::new(
            "バックアップの対象を1つ以上選んでください",
        ));
    }

    let actor = cobalt_core::models::common::ActorRef::User(session.user.clone());
    app.db
        .update_system_setting(actor, |setting| {
            setting.backup_path = (!wanted.is_empty()).then(|| wanted.clone());
            setting.backup_targets = targets;
            setting.backup_schedule_enabled = schedule_enabled;
            setting.backup_time = at;
            setting.backup_keep_generations = keep_generations;
        })
        .await
        .map_err(to_server_error)?;

    let label = actor_label(&app.db, &session.user).await?;
    audit(
        &app.db,
        &session.user,
        &label,
        "update",
        "バックアップ設定",
        true,
    )
    .await;
    Ok(())
}

/// Take a backup now (E-14-17).
///
/// Runs to completion before answering. §4 shows a progress display, but the
/// honest thing for one request is to finish and report: a percentage that
/// nothing can actually measure would be decoration.
#[server(RunBackupNow, "/api")]
pub async fn run_backup_now() -> Result<String, ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, to_server_error};
    use cobalt_core::authz::can_administer_system;
    use cobalt_core::models::common::ActorRef;
    use cobalt_core::models::system::{BackupStatus, BackupTrigger};

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();
    if app.under_maintenance().await {
        return Err(ServerFnError::new("復旧作業中です"));
    }
    let setting = app.db.system_setting().await.map_err(to_server_error)?;
    let label = actor_label(&app.db, &session.user).await?;

    let generation = crate::backup_service::run(
        &app.db,
        &setting,
        BackupTrigger::Manual,
        ActorRef::User(session.user.clone()),
    )
    .await
    .map_err(ServerFnError::new)?;

    let succeeded = generation.status == BackupStatus::Succeeded;
    audit(
        &app.db,
        &session.user,
        &label,
        "backup",
        &generation.label,
        succeeded,
    )
    .await;

    if succeeded {
        Ok(generation.label)
    } else {
        Err(ServerFnError::new(generation.error_message.unwrap_or_else(
            || "バックアップに失敗しました".to_string(),
        )))
    }
}

/// Remove one generation and its files (E-14-25).
#[server(DeleteBackupGeneration, "/api")]
pub async fn delete_backup_generation(generation_id: String) -> Result<(), ServerFnError> {
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::authz::can_administer_system;
    use cobalt_core::ids::BackupGenerationId;

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();
    let id = parse_id(&generation_id, BackupGenerationId::parse)?;
    let Some(generation) = app
        .db
        .find_backup_generation(&id)
        .await
        .map_err(to_server_error)?
    else {
        return Err(ServerFnError::new(cobalt_core::messages::NOT_FOUND));
    };

    // ファイルを先に消す。記録だけ残ると、戻せない世代が一覧に残る。
    crate::backup_service::remove_files(&generation).await;
    app.db
        .delete_backup_generation(&id)
        .await
        .map_err(to_server_error)?;

    let label = actor_label(&app.db, &session.user).await?;
    audit(
        &app.db,
        &session.user,
        &label,
        "delete",
        &generation.label,
        true,
    )
    .await;
    Ok(())
}

/// Restore from one generation (E-14-22〜24).
///
/// Answers with what happened, in the words the screen shows. The three
/// outcomes are kept apart deliberately: 「戻せた」 and 「戻せなかった」 call
/// for different actions from whoever is watching.
#[server(RestoreBackup, "/api")]
pub async fn restore_backup(generation_id: String) -> Result<String, ServerFnError> {
    use crate::backup_service::Restored;
    use crate::server_fns::guard::{forbidden, require_context, require_session, state};
    use crate::server_fns::support::{actor_label, parse_id, to_server_error};
    use cobalt_core::authz::can_administer_system;
    use cobalt_core::ids::BackupGenerationId;

    let session = require_session().await?;
    let context = require_context().await?;
    if !can_administer_system(&context) {
        return Err(forbidden());
    }
    let app = state();
    let id = parse_id(&generation_id, BackupGenerationId::parse)?;
    let Some(generation) = app
        .db
        .find_backup_generation(&id)
        .await
        .map_err(to_server_error)?
    else {
        return Err(ServerFnError::new(cobalt_core::messages::NOT_FOUND));
    };
    let label = actor_label(&app.db, &session.user).await?;

    // 復旧の事実は、置き換わる前に記録しておく。復旧後のDBには
    // この記録は含まれない（§8.2 step 6）。
    audit(
        &app.db,
        &session.user,
        &label,
        "restore_start",
        &generation.label,
        true,
    )
    .await;
    // 記録が失われる以上、ログにも残す。運用者が後から追える唯一の跡になる。
    tracing::warn!(
        actor = %label,
        generation = %generation.label,
        "復旧を開始します（この記録は復旧後のDBには残りません）"
    );

    // 2. 保守モードへ。
    app.set_maintenance(true).await;
    let setting = app.db.system_setting().await.map_err(to_server_error)?;
    let stash = std::path::Path::new(&std::env::temp_dir()).join("cobalt-restore-stash");

    let outcome = crate::backup_service::restore(&app.db, &setting, &generation, &stash).await;
    app.set_maintenance(false).await;

    match outcome {
        Restored::Done => {
            tracing::warn!(generation = %generation.label, "復旧が完了しました");
            Ok("復旧しました。もう一度ログインしてください".to_string())
        }
        Restored::RolledBack { reason } => Err(ServerFnError::new(format!(
            "復旧に失敗しました（{reason}）。元の状態に戻しました"
        ))),
        Restored::Stranded { reason } => {
            Err(ServerFnError::new(format!("復旧に失敗しました。{reason}")))
        }
    }
}

// --- 内側の道具 ------------------------------------------------------------

/// Shape one generation for the table (C-14-18).
#[cfg(feature = "ssr")]
fn to_row(
    generation: &cobalt_core::models::system::BackupGeneration,
) -> crate::server_fns::views::BackupGenerationRow {
    use cobalt_core::models::system::{BackupStatus, BackupTarget, BackupTrigger};

    crate::server_fns::views::BackupGenerationRow {
        generation_id: generation.id.as_str().to_string(),
        label: generation.label.clone(),
        size_bytes: generation.size_bytes.unwrap_or(0),
        started_at: generation.started_at.to_rfc3339(),
        status: match generation.status {
            BackupStatus::Running => "running",
            BackupStatus::Succeeded => "succeeded",
            BackupStatus::Failed => "failed",
        }
        .to_string(),
        trigger: match generation.trigger {
            BackupTrigger::Manual => "手動",
            BackupTrigger::Scheduled => "定期",
        }
        .to_string(),
        targets: generation
            .targets
            .iter()
            .map(|target| match target {
                BackupTarget::Database => "データベース",
                BackupTarget::Storage => "ストレージ",
            })
            .collect::<Vec<_>>()
            .join("・"),
        error_message: generation.error_message.clone().unwrap_or_default(),
        // 取得に失敗した世代からは戻せない。
        restorable: generation.status == BackupStatus::Succeeded,
    }
}

/// Record a backup operation (`screen_audit.md` §3 の「バックアップ・復旧」).
#[cfg(feature = "ssr")]
async fn audit(
    db: &cobalt_db::Db,
    actor: &cobalt_core::ids::UserId,
    label: &str,
    action: &str,
    target: &str,
    succeeded: bool,
) {
    use cobalt_core::models::system::{AuditCategory, AuditResult};
    use cobalt_db::NewAuditEntry;

    let _ = db
        .append_audit(NewAuditEntry {
            actor: Some(actor.clone()),
            actor_label: label.to_string(),
            category: AuditCategory::Backup,
            action: action.to_string(),
            target_kind: Some("backup_generation".to_string()),
            target: None,
            target_label: Some(target.to_string()),
            result: if succeeded {
                AuditResult::Success
            } else {
                AuditResult::Failure
            },
            detail: None,
            remote_addr: None,
        })
        .await;
}

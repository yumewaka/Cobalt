//! The startup sequence of `design/09_runtime_spec.md` §1.1.
//!
//! The order matters and the failure behaviour differs per step: a missing
//! encryption key or an unopenable database stops the process, while an
//! unreachable storage root or an unconfigured external dependency only
//! switches the affected feature off (§11).

use cobalt_db::{BootstrapOutcome, Db, InitialAdmin};
use cobalt_storage::{RootStatus, StorageRoot};
use tracing::{info, warn};

/// What the checks concluded, which the system settings screen (S-14) shows.
#[derive(Debug, Clone)]
pub struct StartupReport {
    pub storage: RootStatus,
    /// Whether the initial setup is finished — that is, a storage root has
    /// been named (§1.2 step 5).
    pub setup_completed: bool,
    pub sso_configured: bool,
    pub smtp_configured: bool,
    pub media_server_configured: bool,
    pub push_configured: bool,
}

/// Steps 3 to 7: settings, first-run construction, the storage probe, the
/// external-dependency survey and the housekeeping sweeps.
///
/// # Errors
/// Propagates a database failure — at that point nothing can be trusted, so
/// the process must not begin accepting requests.
pub async fn prepare(
    db: &Db,
    cipher: &cobalt_db::SecretCipher,
    admin: &InitialAdmin,
    storage_root: Option<&std::path::Path>,
) -> anyhow::Result<(Option<StorageRoot>, StartupReport)> {
    // 3. Settings, created with their defaults when absent.
    let mut setting = db.system_setting().await?;

    // プッシュ配信の鍵は、無ければここで作る（2026-12-30 の確認事項 2）。
    // 管理者に鍵を作らせる理由が無い——配信先のブラウザは公開鍵を受け取るだけ。
    match cobalt_app::push_service::ensure_keys(db, cipher).await {
        Ok(true) => {
            info!("プッシュ配信の鍵を生成しました");
            setting = db.system_setting().await?;
        }
        Ok(false) => {}
        Err(reason) => warn!(%reason, "プッシュ配信の鍵を用意できませんでした"),
    }

    // Adopt a root supplied from the environment while the initial setup
    // screen (S-14-5) is unbuilt. A root already recorded wins: the setting is
    // the authority once it exists.
    if setting.storage_root_path.is_none() {
        if let Some(path) = storage_root {
            setting.storage_root_path = Some(path.display().to_string());
            setting.setup_completed = true;
            db.save_system_setting(&setting).await?;
            info!(path = %path.display(), "ストレージrootを環境変数から設定しました");
        }
    }

    // 4. The 「管理者」 organization and its first member.
    match db.bootstrap(admin).await? {
        BootstrapOutcome::AlreadyInitialized => {}
        BootstrapOutcome::Created {
            user,
            temporary_password,
            ..
        } => {
            info!(%user, "初期管理ユーザを作成しました。ログイン後にシステム設定へ進んでください");
            if let Some(password) = temporary_password {
                // 意図して1度だけ出す。他に入る手立てが無い（§1.2 step 2）。
                //
                // **記録が消える置き方では取り逃す。** Pod を作り直すとログ
                // ごと消え、入れなくなる（配備報告 2026-09-09 F-09）。
                // `COBALT_ADMIN_PASSWORD` を与えて初回を起こすのが確実。
                warn!(
                    %user,
                    "初期管理ユーザの仮パスワード: {password}（初回ログイン後に変更してください）"
                );
            }
        }
    }

    // 5. The storage root. An unusable root does not stop the server; the
    //    features that need files report themselves unavailable.
    let (storage, storage_status) = match &setting.storage_root_path {
        None => {
            warn!("ストレージrootが未設定です。初期セットアップ（S-14-5）で指定してください");
            (None, RootStatus::NotConfigured)
        }
        Some(path) => {
            let root = StorageRoot::new(path);
            let status = root.probe().await;
            match &status {
                RootStatus::Ready => {
                    info!(path = %path, "ストレージrootを確認しました");
                    cobalt_app::storage_service::reconcile(db, &root).await;
                }
                RootStatus::Unavailable { reason } => {
                    warn!(path = %path, %reason, "ストレージrootを利用できません。ファイルを扱う機能は停止します");
                }
                RootStatus::NotConfigured => {}
            }
            (Some(root), status)
        }
    };

    // 6. External dependencies. All optional; each absence only narrows what
    //    the instance can do.
    let report = StartupReport {
        storage: storage_status,
        setup_completed: setting.setup_completed,
        sso_configured: setting.sso_enabled && setting.sso_issuer_url.is_some(),
        smtp_configured: setting.smtp.is_some(),
        media_server_configured: setting.media_server_url.is_some(),
        push_configured: setting.push_keys_enc.is_some(),
    };
    log_dependencies(&report);

    // 7. Housekeeping that would otherwise wait for the first scheduled run.
    db.purge_expired_sessions().await?;
    db.purge_expired_audit_logs().await?;

    Ok((storage, report))
}

/// Fill in the storage areas that are missing
/// (`design/09_runtime_spec.md` §2.3 and §3.1).
///
/// This is what completes the work that could not be done earlier: an
/// organization created while the root was unset has no directory yet, and a
/// Write the outcome of step 6 to the log, as the specification requires.
fn log_dependencies(report: &StartupReport) {
    for (name, configured) in [
        ("SSO(OIDC)", report.sso_configured),
        ("SMTP（通知メール）", report.smtp_configured),
        ("メディアサーバ（Web会議）", report.media_server_configured),
        ("プッシュ配信", report.push_configured),
    ] {
        if configured {
            info!("外部依存 {name}: 設定済み");
        } else {
            info!("外部依存 {name}: 未設定（該当機能は利用できません）");
        }
    }
    if !report.setup_completed {
        warn!("初期セットアップが未完了です（S-14-5）");
    }
}

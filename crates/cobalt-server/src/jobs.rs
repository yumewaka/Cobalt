//! The recurring work of `design/09_runtime_spec.md` §7.
//!
//! Running: the session sweep, the audit and notification retention, the mail
//! fetch, the schedule reminders, the notification delivery and the scheduled
//! backup. The remaining rows of that table — the storage-capacity check and
//! the recording retention — join with F-14's monitoring and F-11.

use std::time::Duration;

use cobalt_app::state::AppState;
use cobalt_db::Db;
use tokio::sync::watch;
use tracing::{info, warn};

/// How often expired sessions are swept (§7).
const SESSION_SWEEP: Duration = Duration::from_secs(60 * 60);
/// How often the audit log is trimmed to its retention (§7).
const AUDIT_SWEEP: Duration = Duration::from_secs(60 * 60 * 24);
/// How often notifications past their retention are removed (§7).
const NOTIFICATION_SWEEP: Duration = Duration::from_secs(60 * 60 * 24);

/// 録画の保持期間の見回り（`design/09_runtime_spec.md` §7）。
const RECORDING_SWEEP: Duration = Duration::from_secs(60 * 60 * 24);

/// 申請の滞留の見回り（`design/08_notification.md` §11）。
const REQUEST_REMINDER_SWEEP: Duration = Duration::from_secs(60 * 60 * 24);

/// 残業の見回り（`design/09_runtime_spec.md` §12.4）。
const OVERTIME_SWEEP: Duration = Duration::from_secs(60 * 60 * 24);

/// 課題の期限の見回り（`design/08_notification.md` §8）。
const ISSUE_DUE_SWEEP: Duration = Duration::from_secs(60 * 60 * 24);

/// 会議参加の取り残しの見回り（§7）。
const PARTICIPATION_SWEEP: Duration = Duration::from_secs(60 * 5);

/// これだけ動きが無ければ、退出したものとして扱う。
const PARTICIPATION_IDLE_MINUTES: i64 = 30;
/// How often the calendar is checked for occurrences coming due (§7).
const SCHEDULE_TICK: Duration = Duration::from_secs(60);
/// How often notifications waiting to go out by mail or push are picked up.
///
/// The in-app row is already written when a notification is raised, so this
/// interval is the mail latency, not the notification latency
/// (`design/05_non_functional.md` §5 gives the latter three seconds).
const DELIVERY_TICK: Duration = Duration::from_secs(15);
/// How many are taken in one round, so a burst cannot hold the loop.
const DELIVERY_BATCH: usize = 50;
/// How often the configured backup time is checked (§7).
const BACKUP_TICK: Duration = Duration::from_secs(60);
/// How often the storage's incoming area is cleared of uploads whose request
/// died before they were placed, and how long one may wait there.
const INCOMING_SWEEP: Duration = Duration::from_secs(60 * 60 * 24);
const INCOMING_KEEP: Duration = Duration::from_secs(60 * 60 * 24);

/// How often the mail outbox is cleared of attachments nobody sent, and how
/// long one may wait there (S-08-2 C-08-10).
const OUTBOX_SWEEP: Duration = Duration::from_secs(60 * 60 * 24);
const OUTBOX_KEEP: Duration = Duration::from_secs(60 * 60 * 24);

/// How often the mail accounts are looked at.
///
/// Each account has its own interval (§7.1, five minutes by default); this is
/// how often the list is examined for ones that have come due, so the finest
/// interval a person can set is honoured to the minute.
const MAIL_TICK: Duration = Duration::from_secs(60);

/// Start the background jobs. Each stops when `shutdown` turns true.
pub fn spawn(state: &AppState, shutdown: &watch::Receiver<bool>) {
    let db = &state.db;
    spawn_sweep(
        db.clone(),
        shutdown.clone(),
        SESSION_SWEEP,
        FirstRun::AfterOnePeriod,
        "セッションの掃除",
        |db| async move { db.purge_expired_sessions().await.map_err(|e| e.to_string()) },
    );
    spawn_sweep(
        db.clone(),
        shutdown.clone(),
        AUDIT_SWEEP,
        FirstRun::AfterOnePeriod,
        "監査ログの掃除",
        |db| async move {
            db.purge_expired_audit_logs()
                .await
                .map_err(|e| e.to_string())
        },
    );
    spawn_sweep(
        db.clone(),
        shutdown.clone(),
        NOTIFICATION_SWEEP,
        FirstRun::AtStart,
        "通知の掃除",
        |db| async move {
            db.purge_expired_notifications()
                .await
                .map_err(|e| e.to_string())
        },
    );
    spawn_mail_fetch(state.clone(), shutdown.clone());
    spawn_outbox_sweep(state.clone(), shutdown.clone());
    spawn_incoming_sweep(state.clone(), shutdown.clone());
    spawn_schedule_reminders(state.clone(), shutdown.clone());
    spawn_delivery(state.clone(), shutdown.clone());
    spawn_sweep(
        db.clone(),
        shutdown.clone(),
        PARTICIPATION_SWEEP,
        FirstRun::AtStart,
        "会議参加の取り残し",
        |db| async move {
            db.sweep_stale_participations(PARTICIPATION_IDLE_MINUTES)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        },
    );
    spawn_issue_deadlines(state.clone(), shutdown.clone());
    spawn_sweep(
        db.clone(),
        shutdown.clone(),
        REQUEST_REMINDER_SWEEP,
        FirstRun::AtStart,
        "申請の滞留の催促",
        |db| async move {
            // 催促は送るが、決めるのは人。時間切れで承認はしない。
            cobalt_app::request_service::remind_stalled(&db).await;
            Ok(())
        },
    );
    spawn_sweep(
        db.clone(),
        shutdown.clone(),
        OVERTIME_SWEEP,
        FirstRun::AtStart,
        "残業の判定",
        |db| async move {
            // 越えた閾値だけを、月ごとに1回。同じことを毎朝言わない。
            cobalt_app::overtime_service::sweep(&db).await;
            Ok(())
        },
    );
    spawn_recording_retention(state.clone(), shutdown.clone());
    spawn_backup(state.clone(), shutdown.clone());
    info!("定期処理を開始しました");
}

/// Tell whoever holds a ticket that its day has come
/// (`design/08_notification.md` §8).
///
/// Only the day itself. A ticket that slipped is not announced again every
/// morning — repetition is how notices stop being read. The listing shows the
/// delay instead (S-17).
fn spawn_issue_deadlines(state: AppState, mut shutdown: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(ISSUE_DUE_SWEEP);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let today = chrono::Utc::now().date_naive();
                    let due = match state.db.issues_due_on(today).await {
                        Ok(found) => found,
                        Err(error) => {
                            warn!(%error, "課題の期限を調べられませんでした");
                            continue;
                        }
                    };
                    let mut told = 0_usize;
                    for issue in due {
                        told += raise_issue_due(&state, &issue).await;
                    }
                    if told > 0 {
                        info!(told, "課題の期限を知らせました");
                    }
                }
                _ = shutdown.changed() => break,
            }
        }
    });
}

/// One ticket's notice. Returns how many people were told.
async fn raise_issue_due(state: &AppState, issue: &cobalt_core::models::issue::Issue) -> usize {
    use cobalt_core::models::notification::{NotificationCategory, NotificationSource};
    use cobalt_db::NewNotification;

    // 同じ日に二度は言わない。この見回りは起動のたびに走る（`FirstRun`）ので、
    // 再起動が重なった日に同じ票の期限が何度も届くことになる。
    let start_of_today = chrono::Utc::now()
        .date_naive()
        .and_time(chrono::NaiveTime::MIN)
        .and_utc();
    if state
        .db
        .notification_exists_since(
            NotificationCategory::IssueDue,
            issue.id.as_str(),
            start_of_today,
        )
        .await
        .unwrap_or(false)
    {
        return 0;
    }

    let summary = format!("課題の期限です：{}", issue.title);
    state
        .db
        .notify(
            &issue.interested(),
            &NewNotification {
                category: NotificationCategory::IssueDue,
                source_kind: NotificationSource::Issue,
                source: issue.id.as_str(),
                // 期限が来たのは誰のせいでもない。
                actor: None,
                summary: &summary,
            },
        )
        .await
        .unwrap_or(0)
}

/// Clear partial uploads left in the storage's incoming area
/// (`design/09_runtime_spec.md` §2.2).
fn spawn_incoming_sweep(state: AppState, mut shutdown: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(INCOMING_SWEEP);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let Some(storage) = state.usable_storage().await else {
                        continue;
                    };
                    match storage.sweep_incoming(INCOMING_KEEP).await {
                        Ok(0) => {}
                        Ok(removed) => info!(removed, "途中で止まったアップロードを片付けました"),
                        Err(error) => warn!(%error, "受け入れ場所を掃除できませんでした"),
                    }
                }
                _ = shutdown.changed() => break,
            }
        }
    });
}

/// Clear attachments left in the mail outbox by a form that was closed
/// without sending (S-08-2 C-08-10).
fn spawn_outbox_sweep(state: AppState, mut shutdown: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(OUTBOX_SWEEP);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let outbox = state.outbox.clone();
                    let swept = tokio::task::spawn_blocking(move || outbox.sweep(OUTBOX_KEEP)).await;
                    match swept {
                        Ok(Ok(0)) => {}
                        Ok(Ok(removed)) => info!(removed, "送られなかった添付を片付けました"),
                        Ok(Err(error)) => warn!(%error, "添付の置き場を掃除できませんでした"),
                        Err(error) => warn!(%error, "添付の置き場の掃除が中断しました"),
                    }
                }
                _ = shutdown.changed() => break,
            }
        }
    });
}

/// Retire recordings that have outlived their keeping time (§7).
///
/// The period is read on each pass rather than at start-up: an administrator
/// who shortens it should not have to restart the server for it to take.
fn spawn_recording_retention(state: AppState, mut shutdown: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(RECORDING_SWEEP);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let Ok(setting) = state.db.system_setting().await else {
                        continue;
                    };
                    let Some(days) = setting.recording_retention_days else {
                        // 保持期間が無ければ無期限。何もしない。
                        continue;
                    };
                    match state.db.expire_recordings(days).await {
                        Ok(0) => {}
                        Ok(retired) => info!(retired, "保持期間を過ぎた録画を無効化しました"),
                        Err(error) => warn!(%error, "録画の保持期間を処理できませんでした"),
                    }
                }
                _ = shutdown.changed() => break,
            }
        }
    });
}

/// Raise the reminders and start notices a calendar owes
/// (`design/08_notification.md` §7).
fn spawn_schedule_reminders(state: AppState, mut shutdown: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(SCHEDULE_TICK);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let raised = cobalt_app::schedule_service::tick(
                        &state.db,
                        chrono::Utc::now(),
                    )
                    .await;
                    if raised > 0 {
                        info!(raised, "予定の通知を生成しました");
                    }
                }
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        info!(job = "予定の通知判定", "定期処理を停止しました");
                        return;
                    }
                }
            }
        }
    });
}

/// Take the scheduled backup when its minute comes round
/// (`design/09_runtime_spec.md` §7・§8.1).
fn spawn_backup(state: AppState, mut shutdown: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(BACKUP_TICK);
        loop {
            tokio::select! {
                _ = ticker.tick() => run_scheduled_backup(&state).await,
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        info!(job = "バックアップ", "定期処理を停止しました");
                        return;
                    }
                }
            }
        }
    });
}

/// One round: take a backup if the clock says so, then prune old generations.
async fn run_scheduled_backup(state: &AppState) {
    use cobalt_core::models::common::ActorRef;
    use cobalt_core::models::system::{BackupStatus, BackupTrigger};

    // 復旧の最中は触らない。置き換わっている途中を写しても意味がない。
    if state.under_maintenance().await {
        return;
    }
    let Ok(setting) = state.db.system_setting().await else {
        return;
    };
    if !cobalt_app::backup_service::is_due(&setting, chrono::Utc::now()) {
        return;
    }

    let outcome = cobalt_app::backup_service::run(
        &state.db,
        &setting,
        BackupTrigger::Scheduled,
        ActorRef::System,
    )
    .await;
    match outcome {
        Ok(generation) if generation.status == BackupStatus::Succeeded => {
            info!(label = %generation.label, "定期バックアップを取得しました");
            prune_generations(state, setting.backup_keep_generations as usize).await;
        }
        Ok(generation) => {
            let reason = generation.error_message.unwrap_or_default();
            warn!(%reason, "定期バックアップに失敗しました");
            notify_administrators(state, &format!("バックアップに失敗しました（{reason}）")).await;
        }
        Err(reason) => {
            warn!(%reason, "定期バックアップを開始できませんでした");
            notify_administrators(
                state,
                &format!("バックアップを開始できませんでした（{reason}）"),
            )
            .await;
        }
    }
}

/// Drop the generations past the number to keep (§8.1 step 6).
async fn prune_generations(state: &AppState, keep: usize) {
    let Ok(old) = state.db.backup_generations_to_prune(keep).await else {
        return;
    };
    for generation in old {
        cobalt_app::backup_service::remove_files(&generation).await;
        if let Err(error) = state.db.delete_backup_generation(&generation.id).await {
            warn!(%error, label = %generation.label, "古い世代を削除できませんでした");
        }
    }
}

/// Tell the 「管理者」 organization something went wrong
/// (`design/08_notification.md` §1, row 13).
async fn notify_administrators(state: &AppState, summary: &str) {
    use cobalt_core::models::notification::{NotificationCategory, NotificationSource};
    use cobalt_db::NewNotification;

    let Ok(Some(organization)) = state.db.system_admin_organization().await else {
        return;
    };
    let Ok(members) = state.db.list_users_of_organization(&organization.id).await else {
        return;
    };
    let recipients: Vec<_> = members
        .into_iter()
        .filter(|user| user.meta.is_active())
        .map(|user| user.id)
        .collect();
    if recipients.is_empty() {
        return;
    }
    let _ = state
        .db
        .notify(
            &recipients,
            &NewNotification {
                category: NotificationCategory::System,
                source_kind: NotificationSource::System,
                source: "backup",
                actor: None,
                summary,
            },
        )
        .await;
}

/// Send the notifications waiting on mail or push
/// (`design/08_notification.md` §3・§4).
fn spawn_delivery(state: AppState, mut shutdown: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(DELIVERY_TICK);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let sent = cobalt_app::notification_service::deliver_pending(
                        &state.db,
                        DELIVERY_BATCH,
                    )
                    .await;
                    if sent > 0 {
                        info!(sent, "通知を配信しました");
                    }
                }
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        info!(job = "通知の配信", "定期処理を停止しました");
                        return;
                    }
                }
            }
        }
    });
}

/// Poll the mail accounts that have come due (§7.1).
///
/// Runs whether or not anyone is signed in: the connection passwords are held
/// encrypted precisely so that new mail is noticed while nobody is looking
/// (`design/screen_mail.md` §7).
fn spawn_mail_fetch(state: AppState, mut shutdown: watch::Receiver<bool>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(MAIL_TICK);
        loop {
            tokio::select! {
                _ = ticker.tick() => fetch_due_accounts(&state).await,
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        info!(job = "メールの定期受信", "定期処理を停止しました");
                        return;
                    }
                }
            }
        }
    });
}

/// One round: every account whose interval has elapsed.
async fn fetch_due_accounts(state: &AppState) {
    let accounts = match state.db.all_mail_accounts().await {
        Ok(accounts) => accounts,
        Err(error) => {
            warn!(%error, "メールアカウントを取得できませんでした");
            return;
        }
    };

    let now = chrono::Utc::now();
    for account in accounts {
        if !cobalt_db::is_due(&account, now) {
            continue;
        }
        match cobalt_app::mail_service::sync_account(&state.db, &state.cipher, &account).await {
            Ok(outcome) if outcome.new_in_inbox > 0 => {
                notify_new_mail(state, &account, outcome.new_in_inbox).await;
            }
            Ok(_) => {}
            // The reason is already recorded on the account, which is what the
            // settings screen shows; the log keeps it for an operator too.
            // The address is named, never the credentials or a body.
            Err(error) => {
                warn!(account = %account.address, %error, "メールを受信できませんでした");
            }
        }
    }
}

/// Tell the owner about new mail (`design/08_notification.md` §1, mail_new).
///
/// One notification per account rather than per mail, and the count is
/// refreshed on the unread row rather than stacked — which is what §2 asks for
/// when the same thing happens repeatedly.
async fn notify_new_mail(
    state: &AppState,
    account: &cobalt_core::models::mail::MailAccount,
    count: usize,
) {
    use cobalt_core::models::notification::{NotificationCategory, NotificationSource};
    use cobalt_db::NewNotification;

    let source = account.id.as_str().to_string();
    let summary = format!("新着メール {count}件（{}）", account.address);
    let recipient = cobalt_app::mail_service::owner_of(account).clone();
    if let Err(error) = state
        .db
        .notify(
            &[recipient],
            &NewNotification {
                category: NotificationCategory::MailNew,
                source_kind: NotificationSource::MailAccount,
                source: &source,
                // Raised by the system, not by a person.
                actor: None,
                summary: &summary,
            },
        )
        .await
    {
        warn!(%error, "新着メールの通知を作成できませんでした");
    }
}

/// Run `task` every `period` until shutdown, logging a failure rather than
/// letting it end the loop.
/// When a periodic job runs for the first time.
///
/// `interval` fires at once, so a job that startup has already done would run
/// twice back to back. But a job that startup does **not** do must take that
/// first tick: skipping it means a daily job needs a day of uptime before it
/// runs even once, and a process restarted more often than that never runs it
/// (実測 2026-12-29：残業超過の通知が一度も出ていなかった).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FirstRun {
    /// Run as soon as the job starts, then every period.
    AtStart,
    /// Startup already did it; wait one period.
    AfterOnePeriod,
}

fn spawn_sweep<F, Fut>(
    db: Db,
    mut shutdown: watch::Receiver<bool>,
    period: Duration,
    first: FirstRun,
    name: &'static str,
    task: F,
) where
    F: Fn(Db) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send,
{
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(period);
        if first == FirstRun::AfterOnePeriod {
            // 最初の tick は即座に来る。起動時に済ませた仕事なら、それは飛ばす。
            ticker.tick().await;
        }
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if let Err(error) = task(db.clone()).await {
                        warn!(job = name, %error, "定期処理に失敗しました");
                    }
                }
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        info!(job = name, "定期処理を停止しました");
                        return;
                    }
                }
            }
        }
    });
}

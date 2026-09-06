//! Running backups and restores (SSR only, `design/09_runtime_spec.md` §8).
//!
//! The order of operations in [`restore`] is the whole point of this module.
//! §8.2 requires that a failure leave the instance as it was, so the current
//! state is exported **before** anything is removed, and put back if the new
//! one will not go in. Every step that could fail happens while a way back
//! still exists.
//!
//! A backup, by contrast, is allowed to fail freely: it writes only into its
//! own directory and touches nothing that is running.

use std::path::{Path, PathBuf};

use chrono::Utc;
use cobalt_core::models::common::ActorRef;
use cobalt_core::models::system::{
    BackupGeneration, BackupStatus, BackupTarget, BackupTrigger, SystemSetting,
};
use cobalt_db::{generation_dir, label_for, Db, DATABASE_DUMP, STORAGE_DIR};
use tokio::fs;
use tracing::{info, warn};

/// Take one backup (§8.1).
///
/// Returns the closed generation, succeeded or failed. The caller decides what
/// to tell whom; nothing here notifies, because the scheduled and the manual
/// run report differently.
pub async fn run(
    db: &Db,
    setting: &SystemSetting,
    trigger: BackupTrigger,
    actor: ActorRef,
) -> Result<BackupGeneration, String> {
    let Some(root) = setting
        .backup_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
    else {
        return Err("バックアップ保存先が設定されていません".to_string());
    };
    let targets = if setting.backup_targets.is_empty() {
        // 何も選ばれていないなら両方。設定を空のまま実行した人が
        // 「取れているつもり」で何も取れていない状態を避ける。
        vec![BackupTarget::Database, BackupTarget::Storage]
    } else {
        setting.backup_targets.clone()
    };

    let started = Utc::now();
    let label = label_for(started);
    let directory = generation_dir(Path::new(root), &label);

    let generation = db
        .begin_backup(&label, &targets, trigger, &directory, actor)
        .await
        .map_err(|error| error.to_string())?;

    let outcome = write_generation(db, setting, &targets, &directory).await;
    if let Err(reason) = &outcome {
        warn!(%label, %reason, "バックアップに失敗しました");
        // 中途半端な世代を残さない。次に一覧を見た人が、
        // 使えないものを使えると思わないように。
        let _ = fs::remove_dir_all(&directory).await;
    } else {
        info!(%label, "バックアップを取得しました");
    }

    db.finish_backup(generation, outcome)
        .await
        .map_err(|error| error.to_string())
}

/// Write one generation's files, returning the total size.
async fn write_generation(
    db: &Db,
    setting: &SystemSetting,
    targets: &[BackupTarget],
    directory: &Path,
) -> Result<u64, String> {
    fs::create_dir_all(directory)
        .await
        .map_err(|error| format!("保存先を作成できません: {error}"))?;

    let mut total = 0_u64;
    if targets.contains(&BackupTarget::Database) {
        let dump = directory.join(DATABASE_DUMP);
        db.export_to(&dump)
            .await
            .map_err(|error| error.to_string())?;
        total += size_of(&dump).await;
    }
    if targets.contains(&BackupTarget::Storage) {
        if let Some(root) = setting
            .storage_root_path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
        {
            let into = directory.join(STORAGE_DIR);
            copy_tree(Path::new(root), &into).await?;
            total += size_of(&into).await;
        }
        // root が未設定なら、ストレージには何も無い。取るものが無いのは
        // 失敗ではない。
    }
    Ok(total)
}

/// What a restore did, for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Restored {
    /// The chosen generation is now in place.
    Done,
    /// It would not go in, and the previous state was put back.
    RolledBack { reason: String },
    /// It would not go in **and** the previous state would not come back.
    ///
    /// The worst outcome, and the one worth naming separately: an operator has
    /// to be told plainly rather than shown 「失敗しました」 and left to guess
    /// which state they are in.
    Stranded { reason: String },
}

/// Replace everything with the contents of one generation (§8.2).
///
/// `stash` is where the current state is kept while the new one goes in. It is
/// written before anything is removed and deleted only once the restore has
/// succeeded.
pub async fn restore(
    db: &Db,
    setting: &SystemSetting,
    generation: &BackupGeneration,
    stash: &Path,
) -> Restored {
    if generation.status != BackupStatus::Succeeded {
        return Restored::RolledBack {
            reason: "この世代は取得に失敗しています".to_string(),
        };
    }
    let Some(source) = generation.path.as_deref().map(PathBuf::from) else {
        return Restored::RolledBack {
            reason: "この世代の保存先が記録されていません".to_string(),
        };
    };

    // 3. 現在の状態を退避する。ここが失敗したら、まだ何も壊していない。
    if let Err(reason) = write_stash(db, setting, stash).await {
        return Restored::RolledBack {
            reason: format!("現在の状態を退避できませんでした: {reason}"),
        };
    }
    // 世代の一覧は、復旧の後で書き戻す。ダンプに含まれる古い一覧で
    // 置き換わると、いま在るファイルへ戻る手段が画面から消える。
    let known = db.list_backup_generations().await.unwrap_or_default();

    // 4. 置き換える。
    match apply(db, setting, &source).await {
        Ok(()) => {
            info!(label = %generation.label, "復旧しました");
            if let Err(error) = db.restore_generation_records(&known).await {
                // 復旧そのものは済んでいる。一覧が薄いだけなので止めない。
                warn!(%error, "世代の一覧を書き戻せませんでした");
            }
            let _ = fs::remove_dir_all(stash).await;
            Restored::Done
        }
        Err(reason) => {
            warn!(label = %generation.label, %reason, "復旧に失敗しました。退避から戻します");
            // 5. 失敗 → 退避した状態へ戻す。
            match apply(db, setting, stash).await {
                Ok(()) => {
                    let _ = db.restore_generation_records(&known).await;
                    Restored::RolledBack { reason }
                }
                Err(second) => {
                    // ここへ来たら、自動では直せない。何が起きたかを
                    // 包み隠さず伝えるほうが、綺麗な文言よりずっと役に立つ。
                    warn!(%second, "退避からも戻せませんでした");
                    Restored::Stranded {
                        reason: format!(
                            "復旧に失敗し（{reason}）、退避した状態にも戻せませんでした（{second}）。\
                             退避は {} に残してあります",
                            stash.display()
                        ),
                    }
                }
            }
        }
    }
}

/// Put one directory's contents in place of the live state.
async fn apply(db: &Db, setting: &SystemSetting, from: &Path) -> Result<(), String> {
    let dump = from.join(DATABASE_DUMP);
    if fs::metadata(&dump).await.is_ok() {
        db.import_from(&dump)
            .await
            .map_err(|error| error.to_string())?;
    }

    let stored = from.join(STORAGE_DIR);
    if fs::metadata(&stored).await.is_ok() {
        if let Some(root) = setting
            .storage_root_path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
        {
            let root = Path::new(root);
            // 先に消してから入れる。残したままだと、この世代に無いファイルが
            // 生き残り、「その時点の状態」にならない（§8.2 全体の置き換え）。
            let _ = fs::remove_dir_all(root).await;
            copy_tree(&stored, root).await?;
        }
    }
    Ok(())
}

/// Export the live state into `stash`, whatever the backup settings say.
///
/// Both halves are taken regardless of `backup_targets`: the stash exists to
/// undo a restore, and a restore replaces whatever the generation carries.
async fn write_stash(db: &Db, setting: &SystemSetting, stash: &Path) -> Result<(), String> {
    let _ = fs::remove_dir_all(stash).await;
    fs::create_dir_all(stash)
        .await
        .map_err(|error| format!("退避先を作成できません: {error}"))?;

    db.export_to(&stash.join(DATABASE_DUMP))
        .await
        .map_err(|error| error.to_string())?;
    if let Some(root) = setting
        .storage_root_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
    {
        if fs::metadata(root).await.is_ok() {
            copy_tree(Path::new(root), &stash.join(STORAGE_DIR)).await?;
        }
    }
    Ok(())
}

/// Copy a directory tree, creating the destination.
///
/// Written by hand rather than shelling out so the behaviour is the same on
/// every platform the container images target.
async fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to)
        .await
        .map_err(|error| format!("{} を作成できません: {error}", to.display()))?;

    let mut pending = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((source, destination)) = pending.pop() {
        let mut entries = fs::read_dir(&source)
            .await
            .map_err(|error| format!("{} を読めません: {error}", source.display()))?;
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|error| format!("{} を読めません: {error}", source.display()))?
        {
            let kind = entry
                .file_type()
                .await
                .map_err(|error| format!("種別を判定できません: {error}"))?;
            let into = destination.join(entry.file_name());
            if kind.is_dir() {
                fs::create_dir_all(&into)
                    .await
                    .map_err(|error| format!("{} を作成できません: {error}", into.display()))?;
                pending.push((entry.path(), into));
            } else if kind.is_file() {
                fs::copy(entry.path(), &into)
                    .await
                    .map_err(|error| format!("{} を複製できません: {error}", into.display()))?;
            }
            // 記号連結はたどらない。root の外を指していた場合に、
            // バックアップが際限なく広がる。
        }
    }
    Ok(())
}

/// How much room something takes, following directories.
async fn size_of(path: &Path) -> u64 {
    let Ok(meta) = fs::metadata(path).await else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    let mut total = 0;
    let mut pending = vec![path.to_path_buf()];
    while let Some(current) = pending.pop() {
        let Ok(mut entries) = fs::read_dir(&current).await else {
            continue;
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            match entry.metadata().await {
                Ok(meta) if meta.is_dir() => pending.push(entry.path()),
                Ok(meta) => total += meta.len(),
                Err(_) => {}
            }
        }
    }
    total
}

/// Remove one generation's files (E-14-25).
pub async fn remove_files(generation: &BackupGeneration) {
    let Some(path) = generation.path.as_deref() else {
        return;
    };
    if let Err(error) = fs::remove_dir_all(path).await {
        // 記録は消せているので、残骸が残っても運用は続く。
        warn!(%error, path, "世代のファイルを削除できませんでした");
    }
}

/// Whether a scheduled run is due at this minute (§7 の表).
///
/// Compared to the minute rather than to a window: the job runs every minute,
/// so the configured time is crossed exactly once.
pub fn is_due(setting: &SystemSetting, now: chrono::DateTime<Utc>) -> bool {
    use chrono::Timelike;

    if !setting.backup_schedule_enabled {
        return false;
    }
    let Some(at) = setting.backup_time else {
        return false;
    };
    now.hour() == at.hour() && now.minute() == at.minute()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_core::models::common::{ClockTime, Meta};

    fn setting(enabled: bool, at: Option<ClockTime>) -> SystemSetting {
        let mut held = SystemSetting::defaults(Meta::created(ActorRef::System, Utc::now()));
        held.backup_schedule_enabled = enabled;
        held.backup_time = at;
        held
    }

    fn at(text: &str) -> chrono::DateTime<Utc> {
        chrono::DateTime::parse_from_rfc3339(text)
            .expect("timestamp")
            .with_timezone(&Utc)
    }

    #[test]
    fn a_schedule_fires_on_its_minute() {
        let held = setting(true, ClockTime::from_hms_opt(2, 0, 0));
        assert!(is_due(&held, at("2026-08-08T02:00:00Z")));
        assert!(is_due(&held, at("2026-08-08T02:00:59Z")), "同じ分の間は真");
        assert!(!is_due(&held, at("2026-08-08T02:01:00Z")));
        assert!(!is_due(&held, at("2026-08-08T01:59:00Z")));
    }

    #[test]
    fn a_schedule_that_is_off_never_fires() {
        let held = setting(false, ClockTime::from_hms_opt(2, 0, 0));
        assert!(!is_due(&held, at("2026-08-08T02:00:00Z")));
    }

    #[test]
    fn a_schedule_without_a_time_never_fires() {
        // 有効なのに時刻が無い状態。設定では止めているが、
        // 古い記録が来ても暴発しない。
        let held = setting(true, None);
        assert!(!is_due(&held, at("2026-08-08T02:00:00Z")));
    }

    #[test]
    fn the_three_outcomes_of_a_restore_are_distinguishable() {
        // 「戻せた」と「戻せなかった」を同じ失敗にまとめない。
        // 運用者が次に取る行動が違う。
        let rolled = Restored::RolledBack { reason: "x".into() };
        let stranded = Restored::Stranded { reason: "y".into() };
        assert_ne!(rolled, stranded);
        assert_ne!(Restored::Done, rolled);
    }
}

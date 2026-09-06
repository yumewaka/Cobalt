//! The configured storage root and the operations performed under it.

use std::path::{Path, PathBuf};

use tokio::fs;
use tracing::warn;

use crate::error::{StorageError, StorageResult};
use crate::paths::validate_relative_path;

/// Outcome of probing the root at startup
/// (`design/09_runtime_spec.md` §1.1 step 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootStatus {
    /// No root has been configured yet; the initial setup is unfinished.
    NotConfigured,
    /// Reachable and writable.
    Ready,
    /// Configured but unusable. The server still starts; the features that
    /// need files report themselves unavailable (§11).
    Unavailable { reason: String },
}

impl RootStatus {
    /// Whether file-bearing features may run.
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }
}

/// A handle on the directory the whole web storage lives under.
///
/// Cloning is cheap. Every method takes a **root-relative** path and refuses
/// one that could leave the root.
#[derive(Debug, Clone)]
pub struct StorageRoot {
    root: PathBuf,
}

/// Room on the volume the storage root sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capacity {
    pub available_bytes: u64,
    pub total_bytes: u64,
}

impl Capacity {
    /// How full the volume is, 0.0 to 1.0. An empty volume reads as full so a
    /// nonsensical reading errs towards warning rather than reassuring.
    pub fn used_fraction(self) -> f64 {
        if self.total_bytes == 0 {
            return 1.0;
        }
        let used = self.total_bytes.saturating_sub(self.available_bytes);
        used as f64 / self.total_bytes as f64
    }
}

impl StorageRoot {
    /// Point at `root` without touching the disk. Use [`Self::probe`] to find
    /// out whether it is usable.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The configured root directory.
    pub fn path(&self) -> &Path {
        &self.root
    }

    /// Create the root if missing and confirm it can be written to.
    ///
    /// Never fails the caller: an unusable root is reported as
    /// [`RootStatus::Unavailable`] so the server can still start.
    pub async fn probe(&self) -> RootStatus {
        if let Err(error) = fs::create_dir_all(&self.root).await {
            warn!(path = %self.root.display(), %error, "ストレージrootを作成できません");
            return RootStatus::Unavailable {
                reason: error.to_string(),
            };
        }
        let probe_file = self.root.join(".cobalt-write-probe");
        match fs::write(&probe_file, b"cobalt").await {
            Ok(()) => {
                let _ = fs::remove_file(&probe_file).await;
                RootStatus::Ready
            }
            Err(error) => {
                warn!(path = %self.root.display(), %error, "ストレージrootに書き込めません");
                RootStatus::Unavailable {
                    reason: error.to_string(),
                }
            }
        }
    }

    /// How much room the volume holding the root has (C-14-03).
    ///
    /// Returns `None` when no volume can be matched — a container may present
    /// a mount the enumeration does not list, and a settings screen that says
    /// nothing is better than one that quotes the wrong disk.
    pub fn capacity(&self) -> Option<Capacity> {
        let disks = sysinfo::Disks::new_with_refreshed_list();
        // 一番深く前方一致するマウント点が、その道を載せている volume。
        // `/` と `/var` の両方が挙がったとき、短いほうを選ぶと桁が変わる。
        let holding = disks
            .list()
            .iter()
            .filter(|disk| self.root.starts_with(disk.mount_point()))
            .max_by_key(|disk| disk.mount_point().as_os_str().len())?;
        Some(Capacity {
            available_bytes: holding.available_space(),
            total_bytes: holding.total_space(),
        })
    }

    /// Turn a root-relative path into an absolute one.
    ///
    /// # Errors
    /// [`StorageError::InvalidPath`] when the path is unsafe.
    pub fn absolute(&self, relative: &str) -> StorageResult<PathBuf> {
        let relative = validate_relative_path(relative)?;
        let mut absolute = self.root.clone();
        for segment in relative.split('/').filter(|s| !s.is_empty()) {
            absolute.push(segment);
        }
        Ok(absolute)
    }

    /// Whether something exists at `relative`.
    ///
    /// # Errors
    /// [`StorageError::InvalidPath`] when the path is unsafe.
    pub async fn exists(&self, relative: &str) -> StorageResult<bool> {
        Ok(fs::metadata(self.absolute(relative)?).await.is_ok())
    }

    /// Create the directory at `relative`, including any missing ancestor.
    ///
    /// Succeeds when the directory is already there, which is what makes the
    /// startup reconciliation of §2.3 idempotent.
    ///
    /// # Errors
    /// [`StorageError::Io`] when the directory cannot be created.
    pub async fn create_directory(&self, relative: &str) -> StorageResult<()> {
        fs::create_dir_all(self.absolute(relative)?).await?;
        Ok(())
    }

    /// Write `content` to `relative`, replacing whatever was there.
    ///
    /// # Errors
    /// [`StorageError::Io`] when the parent is missing or the write fails.
    pub async fn write_file(&self, relative: &str, content: &[u8]) -> StorageResult<()> {
        let absolute = self.absolute(relative)?;
        if let Some(parent) = absolute.parent() {
            fs::create_dir_all(parent).await?;
        }
        fs::write(&absolute, content).await?;
        Ok(())
    }

    /// Read the bytes at `relative`.
    ///
    /// # Errors
    /// [`StorageError::NotFound`] when the content is gone. The database row
    /// is deliberately left alone in that case: a missing file is shown as
    /// 「ファイルの実体が見つかりません」 and never silently deleted (§2.3).
    pub async fn read_file(&self, relative: &str) -> StorageResult<Vec<u8>> {
        let absolute = self.absolute(relative)?;
        match fs::read(&absolute).await {
            Ok(bytes) => Ok(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(StorageError::NotFound)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Move `from` to `to`, which is how a rename is carried out (§2.2, §2.4).
    ///
    /// # Errors
    /// [`StorageError::AlreadyExists`] when the destination is taken,
    /// [`StorageError::NotFound`] when the source is gone.
    pub async fn rename(&self, from: &str, to: &str) -> StorageResult<()> {
        let source = self.absolute(from)?;
        let destination = self.absolute(to)?;
        if fs::metadata(&source).await.is_err() {
            return Err(StorageError::NotFound);
        }
        if fs::metadata(&destination).await.is_ok() {
            return Err(StorageError::AlreadyExists);
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).await?;
        }
        fs::rename(&source, &destination).await?;
        Ok(())
    }

    /// Remove the file at `relative`.
    ///
    /// Deletion in cobalt is logical, so this is reserved for undoing a
    /// half-finished write (§2.2), not for a user's delete operation.
    ///
    /// # Errors
    /// [`StorageError::Io`] when removal fails for a reason other than the
    /// file already being absent.
    pub async fn remove_file(&self, relative: &str) -> StorageResult<()> {
        match fs::remove_file(self.absolute(relative)?).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Remove the empty directory at `relative`; used to undo a failed create.
    ///
    /// # Errors
    /// [`StorageError::Io`] when removal fails for a reason other than the
    /// directory already being absent.
    pub async fn remove_directory(&self, relative: &str) -> StorageResult<()> {
        match fs::remove_dir(self.absolute(relative)?).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Size in bytes of the file at `relative`.
    ///
    /// # Errors
    /// [`StorageError::NotFound`] when the content is gone.
    pub async fn file_size(&self, relative: &str) -> StorageResult<u64> {
        match fs::metadata(self.absolute(relative)?).await {
            Ok(metadata) => Ok(metadata.len()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(StorageError::NotFound)
            }
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> (tempfile::TempDir, StorageRoot) {
        let dir = tempfile::tempdir().expect("temp dir");
        let root = StorageRoot::new(dir.path());
        (dir, root)
    }

    #[tokio::test]
    async fn a_fresh_directory_probes_as_ready() {
        let (_dir, root) = temp_root();
        assert_eq!(root.probe().await, RootStatus::Ready);
        // The probe leaves nothing behind.
        assert!(!root.exists(".cobalt-write-probe").await.unwrap());
    }

    #[tokio::test]
    async fn absolute_paths_stay_under_the_root() {
        let (_dir, root) = temp_root();
        let resolved = root.absolute("営業部/資料.md").unwrap();
        assert!(resolved.starts_with(root.path()));
        assert!(root.absolute("../escape").is_err());
    }

    #[tokio::test]
    async fn creating_the_same_directory_twice_succeeds() {
        let (_dir, root) = temp_root();
        root.create_directory("組織/個人用").await.unwrap();
        root.create_directory("組織/個人用").await.unwrap();
        assert!(root.exists("組織/個人用").await.unwrap());
    }

    #[tokio::test]
    async fn a_missing_file_reports_not_found_rather_than_an_io_error() {
        let (_dir, root) = temp_root();
        assert!(matches!(
            root.read_file("組織/無い.md").await,
            Err(StorageError::NotFound)
        ));
    }

    #[tokio::test]
    async fn renaming_onto_an_existing_name_is_refused() {
        let (_dir, root) = temp_root();
        root.write_file("組織/a.md", b"a").await.unwrap();
        root.write_file("組織/b.md", b"b").await.unwrap();
        assert!(matches!(
            root.rename("組織/a.md", "組織/b.md").await,
            Err(StorageError::AlreadyExists)
        ));
        // The original is untouched.
        assert_eq!(root.read_file("組織/a.md").await.unwrap(), b"a");
    }

    #[tokio::test]
    async fn a_write_then_read_round_trips() {
        let (_dir, root) = temp_root();
        root.write_file("組織/議事録.md", "# 見出し".as_bytes())
            .await
            .unwrap();
        assert_eq!(
            root.read_file("組織/議事録.md").await.unwrap(),
            "# 見出し".as_bytes()
        );
        assert_eq!(root.file_size("組織/議事録.md").await.unwrap(), 11);
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::*;

    #[test]
    fn the_volume_holding_the_root_is_found() {
        // 実際のディスクを読む。桁が合っていることまでを見る。
        let root = StorageRoot::new(std::env::temp_dir());
        let Some(capacity) = root.capacity() else {
            // 列挙に出ないマウント（一部の容器）では None が正しい。
            return;
        };
        assert!(capacity.total_bytes > 0, "総容量が0ということはない");
        assert!(
            capacity.available_bytes <= capacity.total_bytes,
            "空きが総量を超えることはない"
        );
        let used = capacity.used_fraction();
        assert!((0.0..=1.0).contains(&used), "使用率は0〜1: {used}");
    }

    #[test]
    fn a_volume_of_no_size_reads_as_full() {
        let capacity = Capacity {
            available_bytes: 0,
            total_bytes: 0,
        };
        assert_eq!(capacity.used_fraction(), 1.0);
    }
}

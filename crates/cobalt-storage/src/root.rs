//! The configured storage root and the operations performed under it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::fs;
use tokio::io::AsyncWriteExt;
use tracing::warn;

use crate::content::ContentHasher;
use crate::error::{StorageError, StorageResult};
use crate::paths::validate_relative_path;

/// Where files wait while they arrive, beside the organizations. On the same
/// file system as their destination, so placing one is a rename and never a
/// second copy of the bytes.
const INCOMING_DIR: &str = ".incoming";

/// Tells two files begun in the same nanosecond apart.
static INCOMING_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A file that has arrived in full and waits in the incoming area.
///
/// Carries what the database row needs — size and fingerprint — so the bytes
/// are read exactly once, while they come in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staged {
    /// The file's name in the incoming area.
    pub token: String,
    pub size: u64,
    pub hash: String,
}

/// A file arriving in pieces (`design/09_runtime_spec.md` §2.2).
///
/// An upload used to be held whole in memory until it was complete; a 2GB
/// file cost 2GB. This writes each piece as it comes and keeps only the
/// running size and fingerprint.
pub struct Incoming {
    path: PathBuf,
    token: String,
    file: fs::File,
    size: u64,
    hasher: ContentHasher,
}

impl Incoming {
    /// Append the next piece.
    ///
    /// # Errors
    /// [`StorageError::Io`] when the disk refuses.
    pub async fn write(&mut self, chunk: &[u8]) -> StorageResult<()> {
        self.file.write_all(chunk).await?;
        self.size += chunk.len() as u64;
        self.hasher.update(chunk);
        Ok(())
    }

    /// How much has arrived so far, for a caller enforcing a limit.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Close the file and hand back what is needed to place it.
    ///
    /// # Errors
    /// [`StorageError::Io`] when the last bytes cannot be flushed.
    pub async fn finish(self) -> StorageResult<Staged> {
        let Self {
            path: _,
            token,
            mut file,
            size,
            hasher,
        } = self;
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        Ok(Staged {
            token,
            size,
            hash: hasher.finish(),
        })
    }

    /// Give up: close and remove the partial file. Nothing to report — the
    /// caller already knows why.
    pub async fn abandon(self) {
        let Self { path, file, .. } = self;
        drop(file);
        let _ = fs::remove_file(path).await;
    }
}

/// A name for a new incoming file that no other will share.
fn next_incoming_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_nanos())
        .unwrap_or_default();
    let sequence = INCOMING_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:x}-{sequence:x}")
}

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

    /// Open a file in the incoming area, to be written piece by piece.
    ///
    /// # Errors
    /// [`StorageError::Io`] when the area cannot be created or written.
    pub async fn begin_incoming(&self) -> StorageResult<Incoming> {
        let dir = self.root.join(INCOMING_DIR);
        fs::create_dir_all(&dir).await?;
        let token = next_incoming_token();
        let path = dir.join(format!("{token}.part"));
        let file = fs::File::create(&path).await?;
        Ok(Incoming {
            path,
            token,
            file,
            size: 0,
            hasher: ContentHasher::new(),
        })
    }

    /// Stage bytes already in hand, for the callers that have them whole
    /// (a mail attachment, a recording, a test).
    ///
    /// # Errors
    /// [`StorageError::Io`] when the incoming area cannot be written.
    pub async fn stage_bytes(&self, content: &[u8]) -> StorageResult<Staged> {
        let mut incoming = self.begin_incoming().await?;
        incoming.write(content).await?;
        incoming.finish().await
    }

    /// Move a staged file to `relative`, replacing whatever was there.
    ///
    /// # Errors
    /// [`StorageError::NotFound`] when the staged file is gone (placed
    /// already, or swept), [`StorageError::InvalidPath`] when the destination
    /// is unsafe, [`StorageError::Io`] when the move fails.
    pub async fn place_staged(&self, staged: &Staged, relative: &str) -> StorageResult<()> {
        let source = self.incoming_path(&staged.token);
        let destination = self.absolute(relative)?;
        if fs::metadata(&source).await.is_err() {
            return Err(StorageError::NotFound);
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).await?;
        }
        // 同じファイルシステム上の改名。既にあるものは置き換わる（上書き保存）。
        fs::rename(&source, &destination).await?;
        Ok(())
    }

    /// Remove a staged file that will not be placed. Already gone is fine.
    pub async fn discard_staged(&self, staged: &Staged) {
        let _ = fs::remove_file(self.incoming_path(&staged.token)).await;
    }

    /// Remove incoming files older than `older_than`: uploads whose request
    /// died before they were placed. Returns how many went.
    ///
    /// # Errors
    /// [`StorageError::Io`] when the area cannot be read.
    pub async fn sweep_incoming(&self, older_than: Duration) -> StorageResult<usize> {
        let dir = self.root.join(INCOMING_DIR);
        let mut entries = match fs::read_dir(&dir).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error.into()),
        };
        let now = SystemTime::now();
        let mut removed = 0;
        while let Some(entry) = entries.next_entry().await? {
            let age = entry
                .metadata()
                .await?
                .modified()
                .ok()
                .and_then(|at| now.duration_since(at).ok())
                .unwrap_or_default();
            if age >= older_than {
                fs::remove_file(entry.path()).await?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    fn incoming_path(&self, token: &str) -> PathBuf {
        self.root.join(INCOMING_DIR).join(format!("{token}.part"))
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
    async fn a_file_arriving_in_pieces_is_placed_whole_with_the_same_fingerprint() {
        let (_dir, root) = temp_root();
        let mut incoming = root.begin_incoming().await.unwrap();
        incoming.write(b"hello, ").await.unwrap();
        incoming.write("世界".as_bytes()).await.unwrap();
        assert_eq!(incoming.size(), "hello, 世界".len() as u64);
        let staged = incoming.finish().await.unwrap();
        assert_eq!(staged.size, "hello, 世界".len() as u64);
        assert_eq!(staged.hash, crate::hash_of("hello, 世界".as_bytes()));

        root.place_staged(&staged, "組織/挨拶.txt").await.unwrap();
        assert_eq!(
            root.read_file("組織/挨拶.txt").await.unwrap(),
            "hello, 世界".as_bytes()
        );
        // 置いたら受け入れ場所からは消えている。二度は置けない。
        assert!(matches!(
            root.place_staged(&staged, "組織/別.txt").await,
            Err(StorageError::NotFound)
        ));
    }

    #[tokio::test]
    async fn placing_replaces_and_the_sweep_clears_what_was_left() {
        let (_dir, root) = temp_root();
        root.write_file("組織/a.md", b"old").await.unwrap();
        let staged = root.stage_bytes(b"new").await.unwrap();
        root.place_staged(&staged, "組織/a.md").await.unwrap();
        assert_eq!(root.read_file("組織/a.md").await.unwrap(), b"new");

        let abandoned = root.stage_bytes(b"x").await.unwrap();
        root.discard_staged(&abandoned).await;
        assert_eq!(root.sweep_incoming(Duration::ZERO).await.unwrap(), 0);

        let _left_behind = root.stage_bytes(b"y").await.unwrap();
        assert_eq!(
            root.sweep_incoming(Duration::from_secs(3600))
                .await
                .unwrap(),
            0,
            "まだ新しいものは残す"
        );
        assert_eq!(root.sweep_incoming(Duration::ZERO).await.unwrap(), 1);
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

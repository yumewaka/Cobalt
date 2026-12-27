//! 送信用の添付の一時置き場（S-08-2 C-08-10）.
//!
//! cobalt keeps no mail bodies or attachments (`design/09_runtime_spec.md`
//! §6). The one exception is the short while between a person choosing a
//! file in the compose form and pressing 送信: the bytes have to wait
//! somewhere on the server. This is that somewhere. A staged file is removed
//! when the mail goes out (or is kept as a draft), and anything left behind —
//! a form closed without sending — is swept after a day.
//!
//! It is not the web storage: nothing here is listed, shared or permissioned.
//! Each person has a directory of their own, and a file is reachable only by
//! the identifier handed back when it was staged, scoped to that person.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::compose::{OutgoingAttachment, ATTACHMENT_TOTAL_MAX};

/// One staged file, as the compose form lists it. The bytes are not carried.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedAttachment {
    pub id: String,
    pub name: String,
    pub content_type: String,
    pub size: u64,
}

/// The staging area, rooted in one directory.
#[derive(Debug, Clone)]
pub struct Outbox {
    root: PathBuf,
}

impl Outbox {
    /// Use `root` (created on first write).
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Where the staging area lives.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Put one file aside for `user`.
    ///
    /// A single file larger than the whole allowance is refused here rather
    /// than at send time, so the person hears it while the file is still in
    /// front of them.
    ///
    /// # Errors
    /// `InvalidInput` for a bad user id or an oversized file; otherwise the
    /// file-system failure.
    pub fn stage(
        &self,
        user: &str,
        name: &str,
        content_type: &str,
        content: &[u8],
    ) -> io::Result<StagedAttachment> {
        if content.len() as u64 > ATTACHMENT_TOTAL_MAX {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "添付ファイルの合計サイズが上限を超えています",
            ));
        }
        let dir = self.user_dir(user)?;
        fs::create_dir_all(&dir)?;
        let staged = StagedAttachment {
            id: new_id(),
            name: name.to_string(),
            content_type: if content_type.trim().is_empty() {
                "application/octet-stream".to_string()
            } else {
                content_type.to_string()
            },
            size: content.len() as u64,
        };
        // 実体を先に、控えを後に。控えだけがある状態は作らない——一覧は
        // 控えで引くので、実体の無い項目が見えてしまう。
        fs::write(dir.join(format!("{}.bin", staged.id)), content)?;
        let meta = serde_json::to_vec(&staged).map_err(io::Error::other)?;
        fs::write(dir.join(format!("{}.json", staged.id)), meta)?;
        Ok(staged)
    }

    /// The metadata of `ids`, in the order given. Unknown ids are skipped.
    ///
    /// # Errors
    /// `InvalidInput` for a bad user id; otherwise the file-system failure.
    pub fn list(&self, user: &str, ids: &[String]) -> io::Result<Vec<StagedAttachment>> {
        let dir = self.user_dir(user)?;
        let mut found = Vec::new();
        for id in ids {
            if !valid_id(id) {
                continue;
            }
            match fs::read(dir.join(format!("{id}.json"))) {
                Ok(raw) => {
                    if let Ok(staged) = serde_json::from_slice::<StagedAttachment>(&raw) {
                        found.push(staged);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(found)
    }

    /// Read `ids` back as attachments to send, in the order given.
    ///
    /// Nothing is removed: the caller discards after the send succeeded, so a
    /// failed send leaves the files for the retry (§3 送信失敗).
    ///
    /// # Errors
    /// `NotFound` when any id is missing — a mail must not go out with fewer
    /// attachments than the person saw listed; otherwise the file-system
    /// failure.
    pub fn take(&self, user: &str, ids: &[String]) -> io::Result<Vec<OutgoingAttachment>> {
        let dir = self.user_dir(user)?;
        let mut taken = Vec::with_capacity(ids.len());
        for id in ids {
            if !valid_id(id) {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "添付ファイルが見つかりません",
                ));
            }
            let raw = fs::read(dir.join(format!("{id}.json")))?;
            let staged: StagedAttachment =
                serde_json::from_slice(&raw).map_err(io::Error::other)?;
            let content = fs::read(dir.join(format!("{id}.bin")))?;
            taken.push(OutgoingAttachment {
                name: staged.name,
                content_type: staged.content_type,
                content,
            });
        }
        Ok(taken)
    }

    /// Forget `ids`. Ids that are already gone are not an error.
    ///
    /// # Errors
    /// `InvalidInput` for a bad user id; otherwise the file-system failure.
    pub fn discard(&self, user: &str, ids: &[String]) -> io::Result<()> {
        let dir = self.user_dir(user)?;
        for id in ids {
            if !valid_id(id) {
                continue;
            }
            for suffix in ["bin", "json"] {
                match fs::remove_file(dir.join(format!("{id}.{suffix}"))) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    /// Remove everything older than `older_than`, for the daily sweep.
    ///
    /// Returns how many files went. A missing root is an empty area, not an
    /// error.
    ///
    /// # Errors
    /// The file-system failure, if a directory cannot be read.
    pub fn sweep(&self, older_than: Duration) -> io::Result<usize> {
        let users = match fs::read_dir(&self.root) {
            Ok(users) => users,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error),
        };
        let now = SystemTime::now();
        let mut removed = 0;
        for user in users {
            let user = user?;
            if !user.file_type()?.is_dir() {
                continue;
            }
            for entry in fs::read_dir(user.path())? {
                let entry = entry?;
                let age = entry
                    .metadata()?
                    .modified()
                    .ok()
                    .and_then(|at| now.duration_since(at).ok())
                    .unwrap_or_default();
                if age >= older_than {
                    fs::remove_file(entry.path())?;
                    removed += 1;
                }
            }
            // 空になった人のディレクトリは畳む。失敗しても害は無い。
            let _ = fs::remove_dir(user.path());
        }
        Ok(removed)
    }

    /// The person's own directory. The id is checked before it becomes part
    /// of a path, so a crafted value cannot climb out of the root.
    fn user_dir(&self, user: &str) -> io::Result<PathBuf> {
        let safe = !user.is_empty()
            && user
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !safe {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "ユーザIDの形式が正しくありません",
            ));
        }
        Ok(self.root.join(user))
    }
}

/// A fresh identifier: 32 hex digits, nothing a path could misread.
fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Whether `id` is one of ours, before it is used in a file name.
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> (tempfile::TempDir, Outbox) {
        let dir = tempfile::tempdir().expect("temp dir");
        let outbox = Outbox::new(dir.path().join("outbox"));
        (dir, outbox)
    }

    #[test]
    fn a_staged_file_comes_back_whole_and_in_order() {
        let (_dir, outbox) = scratch();
        let first = outbox
            .stage("USER-1", "見積.pdf", "application/pdf", b"pdf-bytes")
            .expect("stage");
        let second = outbox
            .stage("USER-1", "写真.png", "", b"png-bytes")
            .expect("stage");

        let ids = vec![second.id.clone(), first.id.clone()];
        let listed = outbox.list("USER-1", &ids).expect("list");
        assert_eq!(
            listed.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["写真.png", "見積.pdf"]
        );
        assert_eq!(listed[0].content_type, "application/octet-stream");

        let taken = outbox.take("USER-1", &ids).expect("take");
        assert_eq!(taken[0].content, b"png-bytes");
        assert_eq!(taken[1].content, b"pdf-bytes");
        assert_eq!(taken[1].content_type, "application/pdf");
    }

    #[test]
    fn another_person_cannot_reach_it() {
        let (_dir, outbox) = scratch();
        let staged = outbox
            .stage("USER-1", "a.txt", "text/plain", b"a")
            .expect("stage");
        let error = outbox
            .take("USER-2", std::slice::from_ref(&staged.id))
            .expect_err("other user");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(outbox
            .list("USER-2", &[staged.id])
            .expect("list")
            .is_empty());
    }

    #[test]
    fn a_crafted_id_or_user_never_becomes_a_path() {
        let (_dir, outbox) = scratch();
        assert_eq!(
            outbox
                .stage("../etc", "a", "", b"a")
                .expect_err("bad user")
                .kind(),
            io::ErrorKind::InvalidInput
        );
        let error = outbox
            .take("USER-1", &["../../secret".to_string()])
            .expect_err("bad id");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        // 捨てる側は黙って無視する。
        outbox
            .discard("USER-1", &["../../secret".to_string()])
            .expect("discard ignores");
    }

    #[test]
    fn discarding_and_sweeping_remove_both_halves() {
        let (_dir, outbox) = scratch();
        let kept = outbox.stage("USER-1", "a", "", b"a").expect("stage");
        let gone = outbox.stage("USER-1", "b", "", b"b").expect("stage");
        outbox
            .discard("USER-1", std::slice::from_ref(&gone.id))
            .expect("discard");
        assert!(outbox.list("USER-1", &[gone.id]).expect("list").is_empty());
        assert_eq!(
            outbox
                .list("USER-1", std::slice::from_ref(&kept.id))
                .expect("list")
                .len(),
            1
        );

        // 十分に古いものだけを消す：今作ったものは1時間の掃除では残り、
        // 猶予0の掃除では消える。
        assert_eq!(outbox.sweep(Duration::from_secs(3600)).expect("sweep"), 0);
        assert_eq!(outbox.sweep(Duration::ZERO).expect("sweep"), 2);
        assert!(outbox.list("USER-1", &[kept.id]).expect("list").is_empty());
        assert_eq!(outbox.sweep(Duration::ZERO).expect("sweep on empty"), 0);
    }

    #[test]
    fn one_file_over_the_whole_allowance_is_refused() {
        let (_dir, outbox) = scratch();
        let big = vec![0_u8; (ATTACHMENT_TOTAL_MAX + 1) as usize];
        let error = outbox
            .stage("USER-1", "big.bin", "", &big)
            .expect_err("too big");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}

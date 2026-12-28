//! What a file is, and whether it has changed.

use sha2::{Digest, Sha256};

/// The media type to answer a download with.
///
/// Decided from the name at the moment the file is stored, and then recorded.
/// `design/05_non_functional.md` §6.4 requires the response to follow the
/// stored type rather than a guess made from the bytes, so that an uploaded
/// file cannot talk the browser into treating it as something executable.
pub fn content_type_for(name: &str) -> String {
    mime_guess::from_path(name)
        .first_raw()
        .unwrap_or("application/octet-stream")
        .to_string()
}

/// A fingerprint of a file's contents.
///
/// Used to notice that a file changed under an editor's feet
/// (`design/09_runtime_spec.md` §2.2): the stored value is compared with the
/// one the editor was opened with, never recomputed from disk. SHA-256, so
/// that a file arriving in pieces ([`ContentHasher`]) and one held whole give
/// the same answer — a non-cryptographic hasher promises nothing about split
/// writes. Values stored before 2026-12-29 are shorter; they still compare
/// equal to themselves, which is all the check needs.
pub fn hash_of(content: &[u8]) -> String {
    let mut hasher = ContentHasher::new();
    hasher.update(content);
    hasher.finish()
}

/// The same fingerprint, fed a piece at a time.
#[derive(Default)]
pub struct ContentHasher {
    inner: Sha256,
}

impl ContentHasher {
    /// Start a fingerprint.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed the next piece.
    pub fn update(&mut self, chunk: &[u8]) {
        self.inner.update(chunk);
    }

    /// The fingerprint of everything fed so far.
    pub fn finish(self) -> String {
        format!("{:x}", self.inner.finalize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_and_the_whole_give_the_same_fingerprint() {
        let whole = hash_of("hello, 世界".as_bytes());
        let mut pieces = ContentHasher::new();
        pieces.update(b"hello, ");
        pieces.update("世界".as_bytes());
        assert_eq!(pieces.finish(), whole);
        assert_ne!(whole, hash_of(b"hello, "));
    }

    #[test]
    fn the_type_follows_the_name() {
        assert_eq!(content_type_for("計画.md"), "text/markdown");
        assert_eq!(content_type_for("実績.csv"), "text/csv");
        assert_eq!(content_type_for("資料.zip"), "application/zip");
    }

    #[test]
    fn an_unknown_name_is_served_as_opaque_bytes() {
        assert_eq!(content_type_for("拡張子なし"), "application/octet-stream");
        assert_eq!(
            content_type_for("thing.unheardof"),
            "application/octet-stream"
        );
    }

    #[test]
    fn the_fingerprint_changes_with_the_content() {
        assert_eq!(hash_of(b"same"), hash_of(b"same"));
        assert_ne!(hash_of(b"before"), hash_of(b"after"));
    }
}

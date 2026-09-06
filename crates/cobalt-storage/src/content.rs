//! What a file is, and whether it has changed.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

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

/// A short fingerprint of a file's contents.
///
/// Used only to notice that a file changed under an editor's feet
/// (`design/09_runtime_spec.md` §2.2): a mismatch means someone else saved
/// first. It is not a security check, so a fast non-cryptographic hash is the
/// right tool.
pub fn hash_of(content: &[u8]) -> String {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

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

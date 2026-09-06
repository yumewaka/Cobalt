//! Root-relative paths.
//!
//! Every position in the web storage is expressed as a path relative to the
//! root, held on the node record as `fs_path`
//! (`design/09_runtime_spec.md` §2.1). Storing it relative is what lets the
//! root be moved without rewriting the tree (§2.6).
//!
//! `/` separates the segments regardless of the host operating system; the
//! conversion to a native path happens once, in
//! [`StorageRoot`](crate::StorageRoot).

use cobalt_core::validation::{validate_path_segment, FILE_NAME_MAX};

use crate::error::{StorageError, StorageResult};

/// Name of the directory that holds every personal area of an organization
/// (`design/system-image.md`, web storage layout).
pub const PERSONAL_ROOT_NAME: &str = "個人用";

/// Check that `path` is a safe root-relative path and return it normalised.
///
/// Rejects absolute paths, drive letters, `.`/`..` segments and any segment
/// the file system cannot carry, which is what keeps a crafted name from
/// reaching outside the root (`design/05_non_functional.md` §6.4).
///
/// # Errors
/// [`StorageError::InvalidPath`] when any segment fails the check.
pub fn validate_relative_path(path: &str) -> StorageResult<String> {
    let invalid = || StorageError::InvalidPath {
        path: path.to_string(),
    };
    let trimmed = path.trim().replace('\\', "/");
    if trimmed.starts_with('/') || trimmed.contains(':') {
        return Err(invalid());
    }
    let segments: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        // The empty path denotes the root itself, which is legitimate.
        return Ok(String::new());
    }
    for segment in &segments {
        validate_path_segment("path", segment, FILE_NAME_MAX).map_err(|_| invalid())?;
    }
    Ok(segments.join("/"))
}

/// Append `name` to the root-relative directory `parent`.
///
/// # Errors
/// [`StorageError::InvalidPath`] when either part is unsafe.
pub fn join_relative(parent: &str, name: &str) -> StorageResult<String> {
    let parent = validate_relative_path(parent)?;
    let name = validate_relative_path(name)?;
    if name.is_empty() {
        return Err(StorageError::InvalidPath {
            path: name.to_string(),
        });
    }
    if parent.is_empty() {
        Ok(name)
    } else {
        Ok(format!("{parent}/{name}"))
    }
}

/// The directory containing `path`, or `None` when `path` is at the top.
pub fn parent_of(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(parent, _)| parent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_traversal_attempt_is_refused() {
        assert!(validate_relative_path("../secret").is_err());
        assert!(validate_relative_path("組織/../../etc").is_err());
        assert!(validate_relative_path("/etc/passwd").is_err());
        assert!(validate_relative_path("C:/Windows").is_err());
    }

    #[test]
    fn backslashes_are_normalised_and_empty_segments_dropped() {
        assert_eq!(
            validate_relative_path("組織\\部署//資料.md").unwrap(),
            "組織/部署/資料.md"
        );
    }

    #[test]
    fn the_empty_path_denotes_the_root() {
        assert_eq!(validate_relative_path("").unwrap(), "");
        assert_eq!(validate_relative_path("   ").unwrap(), "");
        // A leading separator is an absolute path, not the root.
        assert!(validate_relative_path("/").is_err());
    }

    #[test]
    fn joining_onto_the_root_yields_the_name_itself() {
        assert_eq!(join_relative("", "営業部").unwrap(), "営業部");
        assert_eq!(
            join_relative("営業部", "資料.md").unwrap(),
            "営業部/資料.md"
        );
        assert!(join_relative("営業部", "").is_err());
        assert!(join_relative("営業部", "..").is_err());
    }

    #[test]
    fn the_parent_of_a_top_level_entry_is_the_root() {
        assert_eq!(parent_of("営業部/資料.md"), Some("営業部"));
        assert_eq!(parent_of("営業部"), None);
    }
}

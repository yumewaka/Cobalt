//! What may be edited in place, and how a file's name is judged
//! (`design/screen_storage.md` §5, §7).
//!
//! `design/10_standard_ui.md` and the storage screen both leave the exact list
//! of editable formats to the build phase; it is settled here.

use crate::error::CoreResult;
use crate::validation::{validate_path_segment, FILE_NAME_MAX};

/// Extensions that open in the in-place editor (S-07-3).
///
/// The rule behind the list: a format a person would reasonably hand-edit as
/// text — plain prose, Markdown, tabular text, and the configuration formats
/// an operator keeps alongside their files (confirmed 2026-08-08: text only;
/// Office formats and images are out of scope).
pub const EDITABLE_EXTENSIONS: [&str; 14] = [
    "txt", "md", "markdown", "csv", "tsv", "log", "json", "yaml", "yml", "toml", "ini", "conf",
    "cfg", "xml",
];

/// Extensions rendered with a Markdown preview alongside the editor.
pub const MARKDOWN_EXTENSIONS: [&str; 2] = ["md", "markdown"];

/// The lower-cased extension of `name`, if it has one.
pub fn extension_of(name: &str) -> Option<String> {
    let (_, extension) = name.rsplit_once('.')?;
    (!extension.is_empty()).then(|| extension.to_lowercase())
}

/// Whether the file may be edited in place.
pub fn is_editable_text(name: &str) -> bool {
    extension_of(name).is_some_and(|extension| {
        EDITABLE_EXTENSIONS
            .iter()
            .any(|candidate| *candidate == extension)
    })
}

/// Whether the editor should offer a preview (S-07-3).
pub fn is_markdown(name: &str) -> bool {
    extension_of(name).is_some_and(|extension| {
        MARKDOWN_EXTENSIONS
            .iter()
            .any(|candidate| *candidate == extension)
    })
}

/// Whether a file of `size` bytes is over the configured ceiling.
///
/// The setting is in whole gigabytes (`design/07_data_model.md` §9.4), so the
/// comparison happens here rather than at each call site, where getting the
/// multiplication wrong would either reject legitimate files or accept ones
/// that fill the disk.
pub fn exceeds_size_limit(size: u64, max_gigabytes: u32) -> bool {
    const GIGABYTE: u64 = 1024 * 1024 * 1024;
    size > u64::from(max_gigabytes) * GIGABYTE
}

/// Check a file or directory name.
///
/// Beyond the shared path rules, the storage screen forbids a trailing period:
/// Windows silently drops it, which would make two names collide that the
/// database considers distinct (`design/screen_storage.md` §5).
///
/// # Errors
/// [`CoreError::Validation`](crate::CoreError::Validation) with
/// 「名称に使用できない文字が含まれています」 or the length message.
pub fn validate_file_name(name: &str) -> CoreResult<String> {
    let checked = validate_path_segment("name", name, FILE_NAME_MAX)?;
    if checked.ends_with('.') {
        return Err(crate::CoreError::validation(
            "name",
            "名称に使用できない文字が含まれています",
        ));
    }
    Ok(checked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_formats_open_in_the_editor_and_others_do_not() {
        assert!(is_editable_text("計画.md"));
        assert!(is_editable_text("実績.CSV"), "the extension is case-blind");
        assert!(is_editable_text("settings.toml"));
        assert!(!is_editable_text("資料.zip"));
        assert!(!is_editable_text("提案書.docx"));
        assert!(!is_editable_text("写真.png"));
        assert!(!is_editable_text("拡張子なし"));
    }

    #[test]
    fn only_markdown_gets_a_preview() {
        assert!(is_markdown("手順.md"));
        assert!(is_markdown("README.markdown"));
        assert!(!is_markdown("実績.csv"));
    }

    #[test]
    fn the_size_ceiling_counts_in_whole_gigabytes() {
        const GIGABYTE: u64 = 1024 * 1024 * 1024;
        assert!(
            !exceeds_size_limit(GIGABYTE, 1),
            "exactly at the limit fits"
        );
        assert!(exceeds_size_limit(GIGABYTE + 1, 1));
        assert!(!exceeds_size_limit(2 * GIGABYTE, 2));
        assert!(!exceeds_size_limit(1_000, 1));
    }

    #[test]
    fn a_name_that_the_file_system_would_mangle_is_refused() {
        assert!(validate_file_name("議事録 2026.md").is_ok());
        assert!(validate_file_name("a/b.txt").is_err());
        assert!(validate_file_name("..").is_err());
        assert!(
            validate_file_name("報告.").is_err(),
            "a trailing period is dropped by the file system, so two names would collide"
        );
        assert!(validate_file_name("").is_err());
    }
}

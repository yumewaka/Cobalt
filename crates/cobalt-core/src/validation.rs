//! Input validation shared by the UI and the server.
//!
//! `design/screen_common.md` §5 requires the same rules on both sides: the
//! screen checks on blur and on save, and the server checks again because a
//! client can be bypassed (`design/05_non_functional.md` §6.3). Both call the
//! functions here so the two can never disagree.

use crate::error::{CoreError, CoreResult};
use crate::messages;

/// Longest name accepted for an organization, department, space or wiki page.
pub const NAME_MAX: usize = 100;
/// Longest free-text 付加情報.
pub const EXTRA_INFO_MAX: usize = 200;
/// Longest file or directory name (`design/07_data_model.md` §5.1).
pub const FILE_NAME_MAX: usize = 255;
/// Longest event or meeting title.
pub const TITLE_MAX: usize = 200;
/// Longest chat message body (`design/07_data_model.md` §4.2).
pub const MESSAGE_BODY_MAX: usize = 10_000;
/// Longest event note (`design/screen_schedule.md` §5).
pub const EVENT_NOTE_MAX: usize = 5_000;
/// Most repetitions a recurrence may be asked for (same).
pub const RECURRENCE_COUNT_MAX: u32 = 500;
/// Longest wiki body, in bytes (`design/05_non_functional.md` §2: 1MB).
///
/// Counted in bytes rather than characters because the limit exists to bound
/// what is stored and sent, and a Japanese page costs three bytes a character.
pub const WIKI_BODY_MAX_BYTES: usize = 1024 * 1024;
/// Largest total of attachments on one outgoing mail
/// (`design/05_non_functional.md` §7: 25MB). Shared by the compose form,
/// the staging route and the final check before sending.
pub const MAIL_ATTACHMENT_TOTAL_BYTES: u64 = 25 * 1024 * 1024;

/// Characters a file system cannot carry in a single path segment.
const FORBIDDEN_NAME_CHARS: [char; 9] = ['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

/// Trim the surrounding whitespace, as every name field does before it is
/// checked or stored.
pub fn normalize(value: &str) -> &str {
    value.trim()
}

/// Require a non-empty value, reporting 「<項目名>は必須です」.
///
/// # Errors
/// [`CoreError::Validation`] when the value is empty after trimming.
pub fn require_present(field: &str, label: &str, value: &str) -> CoreResult<()> {
    if normalize(value).is_empty() {
        return Err(CoreError::validation(field, messages::required(label)));
    }
    Ok(())
}

/// Validate a name field: present and at most [`NAME_MAX`] characters.
///
/// # Errors
/// [`CoreError::Validation`] with 「名称は1〜100文字で入力してください」.
pub fn validate_name(field: &str, value: &str) -> CoreResult<String> {
    let trimmed = normalize(value);
    if trimmed.is_empty() || trimmed.chars().count() > NAME_MAX {
        return Err(CoreError::validation(field, messages::NAME_LENGTH));
    }
    Ok(trimmed.to_string())
}

/// Validate a name that also becomes a directory on disk — an organization
/// name, a file name, a directory name.
///
/// Beyond the length, it rejects anything that could escape the storage root:
/// path separators, `..`, and the reserved dot entries
/// (`design/05_non_functional.md` §6.4).
///
/// # Errors
/// [`CoreError::Validation`] describing which rule failed.
pub fn validate_path_segment(field: &str, value: &str, max_len: usize) -> CoreResult<String> {
    let trimmed = normalize(value);
    if trimmed.is_empty() || trimmed.chars().count() > max_len {
        return Err(CoreError::validation(
            field,
            format!("名称は1〜{max_len}文字で入力してください"),
        ));
    }
    if trimmed == "." || trimmed == ".." {
        return Err(CoreError::validation(
            field,
            "この名称は使用できません".to_string(),
        ));
    }
    if trimmed.contains(FORBIDDEN_NAME_CHARS) || trimmed.chars().any(char::is_control) {
        return Err(CoreError::validation(
            field,
            "名称に使用できない文字が含まれています".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Validate a mail address.
///
/// The check is deliberately structural rather than a full RFC parse: exactly
/// one `@`, both sides non-empty, a dot in the domain, and no whitespace.
///
/// # Errors
/// [`CoreError::Validation`] with 「メールアドレスの形式が正しくありません」.
pub fn validate_email(field: &str, value: &str) -> CoreResult<String> {
    let trimmed = normalize(value);
    let invalid = || CoreError::validation(field, messages::EMAIL_FORMAT);
    if trimmed.is_empty() || trimmed.chars().count() > 256 || trimmed.contains(char::is_whitespace)
    {
        return Err(invalid());
    }
    let mut parts = trimmed.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(invalid());
    };
    if local.is_empty() || domain.is_empty() || !domain.contains('.') || domain.starts_with('.') {
        return Err(invalid());
    }
    if domain.ends_with('.') || domain.contains("..") {
        return Err(invalid());
    }
    // **小文字に畳んで返す。** 探すときは小文字にしてから突き合わせるので、
    // 大文字のまま保存すると本人のメールアドレスで一致しなくなる——初期管理者は
    // 環境変数から小文字で入るのに、画面から作った利用者はメールでログイン
    // できない、という食い違いが実機で出た（不具合報告 2026-09-12）。
    Ok(trimmed.to_lowercase())
}

/// Validate an optional mail address: absent or empty passes.
///
/// # Errors
/// [`CoreError::Validation`] when a non-empty value is malformed.
pub fn validate_optional_email(field: &str, value: Option<&str>) -> CoreResult<Option<String>> {
    match value.map(normalize).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => validate_email(field, v).map(Some),
    }
}

/// Validate 付加情報 or any other capped free text.
///
/// # Errors
/// [`CoreError::Validation`] when the value is longer than `max_len`.
pub fn validate_optional_text(
    field: &str,
    value: Option<&str>,
    max_len: usize,
    message: &str,
) -> CoreResult<Option<String>> {
    match value.map(normalize).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) if v.chars().count() > max_len => Err(CoreError::validation(field, message)),
        Some(v) => Ok(Some(v.to_string())),
    }
}

/// Validate 付加情報 with its standard 200-character cap.
///
/// # Errors
/// [`CoreError::Validation`] with 「付加情報は200文字以内で入力してください」.
pub fn validate_extra_info(field: &str, value: Option<&str>) -> CoreResult<Option<String>> {
    validate_optional_text(field, value, EXTRA_INFO_MAX, messages::EXTRA_INFO_LENGTH)
}

/// Validate the timing of an event (`design/screen_schedule.md` §5).
///
/// # Errors
/// [`CoreError::Validation`] when the end is not after the start. A zero-length
/// event is refused too: nothing on a calendar occupies no time, and one would
/// draw as an invisible block.
pub fn validate_period(field: &str, period: &crate::models::common::TimeRange) -> CoreResult<()> {
    if period.end_at <= period.start_at {
        return Err(CoreError::validation(
            field,
            messages::EVENT_END_BEFORE_START,
        ));
    }
    Ok(())
}

/// Validate a recurrence rule against its end condition (§5).
///
/// # Errors
/// [`CoreError::Validation`] when a count is out of range, or an end date is
/// not after the first occurrence.
pub fn validate_recurrence(
    rule: &crate::models::common::RecurrenceRule,
    first_start: chrono::DateTime<chrono::Utc>,
) -> CoreResult<()> {
    use crate::models::common::RecurrenceEnd;

    match rule.end_kind {
        RecurrenceEnd::Count => {
            let count = rule.count.unwrap_or(0);
            if !(1..=RECURRENCE_COUNT_MAX).contains(&count) {
                return Err(CoreError::validation(
                    "recurrence_count",
                    messages::RECURRENCE_COUNT_RANGE,
                ));
            }
        }
        RecurrenceEnd::Until => {
            let Some(until) = rule.until else {
                return Err(CoreError::validation(
                    "recurrence_until",
                    messages::RECURRENCE_UNTIL_BEFORE_START,
                ));
            };
            if until <= first_start {
                return Err(CoreError::validation(
                    "recurrence_until",
                    messages::RECURRENCE_UNTIL_BEFORE_START,
                ));
            }
        }
        RecurrenceEnd::Never => {}
    }
    Ok(())
}

/// Validate a chat message (`design/screen_chat.md` §5).
///
/// The body may be empty only when something is attached; the trailing
/// whitespace of a multi-line message is dropped but its inner line breaks are
/// kept, since the body is Markdown.
///
/// # Errors
/// [`CoreError::Validation`] when the body is too long, or when neither a body
/// nor an attachment was given.
pub fn validate_message_body(field: &str, value: &str, has_attachment: bool) -> CoreResult<String> {
    let trimmed = value.trim_end();
    if trimmed.chars().count() > MESSAGE_BODY_MAX {
        return Err(CoreError::validation(field, messages::MESSAGE_TOO_LONG));
    }
    if trimmed.trim_start().is_empty() && !has_attachment {
        return Err(CoreError::validation(field, messages::MESSAGE_EMPTY));
    }
    Ok(trimmed.to_string())
}

/// Validate a wiki page's title (`design/screen_wiki.md` §5).
///
/// Duplicates within an organization are allowed — the screen warns but does
/// not refuse — so nothing here looks at the other pages.
///
/// # Errors
/// [`CoreError::Validation`] with 「表題は1〜200文字で入力してください」.
pub fn validate_wiki_title(field: &str, value: &str) -> CoreResult<String> {
    let trimmed = normalize(value);
    if trimmed.is_empty() || trimmed.chars().count() > TITLE_MAX {
        return Err(CoreError::validation(field, messages::WIKI_TITLE_LENGTH));
    }
    Ok(trimmed.to_string())
}

/// Validate a wiki page's body.
///
/// Only the size is checked. The body is Markdown and is rendered through
/// `crate::markdown`, which is where safety is decided; trimming or rewriting
/// it here would silently change what somebody wrote.
///
/// # Errors
/// [`CoreError::Validation`] with 「本文が長すぎます」.
pub fn validate_wiki_body(field: &str, value: &str) -> CoreResult<()> {
    if value.len() > WIKI_BODY_MAX_BYTES {
        return Err(CoreError::validation(field, messages::WIKI_BODY_TOO_LONG));
    }
    Ok(())
}

/// Validate a link somebody is inserting (E-11-10).
///
/// Only `http` and `https` pass. A `javascript:` or `data:` URL in a page that
/// others read is a way to run code in their browser, and the Markdown
/// renderer refuses those too — this is the same rule, said earlier so the
/// person typing gets told rather than silently losing the link.
///
/// # Errors
/// [`CoreError::Validation`] with 「URL の形式が正しくありません」.
pub fn validate_external_url(field: &str, value: &str) -> CoreResult<String> {
    let trimmed = normalize(value);
    let allowed = trimmed.starts_with("http://") || trimmed.starts_with("https://");
    if !allowed || trimmed.len() <= "https://".len() {
        return Err(CoreError::validation(field, messages::URL_SCHEME_INVALID));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_capped() {
        assert_eq!(validate_name("name", "  営業部  ").unwrap(), "営業部");
        assert!(validate_name("name", "   ").is_err());
        assert!(validate_name("name", &"あ".repeat(NAME_MAX + 1)).is_err());
        assert!(validate_name("name", &"あ".repeat(NAME_MAX)).is_ok());
    }

    #[test]
    fn a_path_segment_cannot_escape_the_storage_root() {
        assert!(validate_path_segment("name", "..", FILE_NAME_MAX).is_err());
        assert!(validate_path_segment("name", "../etc", FILE_NAME_MAX).is_err());
        assert!(validate_path_segment("name", "a/b", FILE_NAME_MAX).is_err());
        assert!(validate_path_segment("name", "C:\\tmp", FILE_NAME_MAX).is_err());
        assert!(validate_path_segment("name", "議事録 2026.md", FILE_NAME_MAX).is_ok());
    }

    #[test]
    fn mail_addresses_need_one_at_and_a_dotted_domain() {
        assert!(validate_email("email", "sato@example.co.jp").is_ok());
        assert!(validate_email("email", "sato@example").is_err());
        assert!(validate_email("email", "sato@@example.jp").is_err());
        assert!(validate_email("email", "@example.jp").is_err());
        assert!(validate_email("email", "sa to@example.jp").is_err());
        assert!(validate_email("email", "sato@example..jp").is_err());
    }

    /// **小文字に畳んで保存する。**
    ///
    /// 探すときは小文字にしてから突き合わせるので、大文字のまま保存すると
    /// 本人のメールアドレスで一致しなくなる。画面から作った利用者が
    /// メールでログインできず、ユーザIDでしか入れなかった
    ///（不具合報告 2026-09-12）。
    #[test]
    fn mail_addresses_are_folded_to_lowercase() {
        assert_eq!(
            validate_email("email", "  Yamada.Taro@Cobalt.Test  ").unwrap(),
            "yamada.taro@cobalt.test"
        );
        assert_eq!(
            validate_optional_email("email", Some("SATO@EXAMPLE.JP")).unwrap(),
            Some("sato@example.jp".to_string())
        );
    }

    #[test]
    fn an_absent_optional_address_is_accepted() {
        assert_eq!(validate_optional_email("ml", None).unwrap(), None);
        assert_eq!(validate_optional_email("ml", Some("  ")).unwrap(), None);
        assert!(validate_optional_email("ml", Some("bad")).is_err());
    }

    #[test]
    fn an_event_must_end_after_it_starts() {
        use crate::models::common::TimeRange;
        let at = |text: &str| {
            chrono::DateTime::parse_from_rfc3339(text)
                .unwrap()
                .with_timezone(&chrono::Utc)
        };
        let sound = TimeRange {
            start_at: at("2026-08-10T10:00:00Z"),
            end_at: at("2026-08-10T11:00:00Z"),
            all_day: false,
        };
        assert!(validate_period("period", &sound).is_ok());

        // 長さゼロの予定はカレンダー上で描けないので拒む。
        let instant = TimeRange {
            end_at: sound.start_at,
            ..sound.clone()
        };
        assert!(validate_period("period", &instant).is_err());

        let backwards = TimeRange {
            start_at: sound.end_at,
            end_at: sound.start_at,
            all_day: false,
        };
        assert!(validate_period("period", &backwards).is_err());
    }

    #[test]
    fn a_recurrence_is_checked_against_its_end_condition() {
        use crate::models::common::{RecurrenceEnd, RecurrenceFrequency, RecurrenceRule};
        let start = chrono::DateTime::parse_from_rfc3339("2026-08-10T10:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let base = RecurrenceRule {
            frequency: RecurrenceFrequency::Weekly,
            interval: 1,
            by_weekday: Vec::new(),
            by_monthday: None,
            end_kind: RecurrenceEnd::Never,
            count: None,
            until: None,
        };
        // 無期限は条件を要さない。
        assert!(validate_recurrence(&base, start).is_ok());

        let counted = |count: Option<u32>| RecurrenceRule {
            end_kind: RecurrenceEnd::Count,
            count,
            ..base.clone()
        };
        assert!(validate_recurrence(&counted(Some(1)), start).is_ok());
        assert!(validate_recurrence(&counted(Some(RECURRENCE_COUNT_MAX)), start).is_ok());
        assert!(validate_recurrence(&counted(Some(0)), start).is_err());
        assert!(validate_recurrence(&counted(Some(RECURRENCE_COUNT_MAX + 1)), start).is_err());
        assert!(validate_recurrence(&counted(None), start).is_err());

        let ending = |until: Option<chrono::DateTime<chrono::Utc>>| RecurrenceRule {
            end_kind: RecurrenceEnd::Until,
            until,
            ..base.clone()
        };
        assert!(
            validate_recurrence(&ending(Some(start + chrono::Duration::days(7))), start).is_ok()
        );
        assert!(validate_recurrence(&ending(Some(start)), start).is_err());
        assert!(validate_recurrence(&ending(None), start).is_err());
    }

    #[test]
    fn a_message_needs_a_body_or_an_attachment() {
        assert!(validate_message_body("body", "", false).is_err());
        assert!(validate_message_body("body", "  \n ", false).is_err());
        // Nothing typed, but a file is going with it.
        assert_eq!(validate_message_body("body", "", true).unwrap(), "");
    }

    #[test]
    fn a_message_keeps_its_line_breaks_and_is_capped() {
        assert_eq!(
            validate_message_body("body", "一行目\n二行目\n\n", false).unwrap(),
            "一行目\n二行目"
        );
        let long = "あ".repeat(MESSAGE_BODY_MAX + 1);
        assert!(validate_message_body("body", &long, false).is_err());
    }

    #[test]
    fn extra_info_is_capped_at_two_hundred_characters() {
        let long = "あ".repeat(EXTRA_INFO_MAX + 1);
        assert!(validate_extra_info("extra", Some(&long)).is_err());
        assert!(validate_extra_info("extra", Some("社員番号 1234")).is_ok());
    }

    #[test]
    fn a_wiki_title_is_one_to_two_hundred_characters() {
        assert_eq!(
            validate_wiki_title("title", "  用語集  ").unwrap(),
            "用語集"
        );
        assert!(validate_wiki_title("title", "").is_err());
        assert!(validate_wiki_title("title", "   ").is_err());
        assert!(validate_wiki_title("title", &"あ".repeat(TITLE_MAX)).is_ok());
        assert!(validate_wiki_title("title", &"あ".repeat(TITLE_MAX + 1)).is_err());
    }

    #[test]
    fn a_wiki_body_is_bounded_in_bytes() {
        assert!(validate_wiki_body("body", "").is_ok());
        assert!(validate_wiki_body("body", &"a".repeat(WIKI_BODY_MAX_BYTES)).is_ok());
        assert!(validate_wiki_body("body", &"a".repeat(WIKI_BODY_MAX_BYTES + 1)).is_err());
    }

    #[test]
    fn a_wiki_body_is_kept_exactly_as_written() {
        // 前後の空白も改行も、書いた人のもの。検証で削らない。
        let body = "  # 見出し

本文  
";
        assert!(validate_wiki_body("body", body).is_ok());
    }

    #[test]
    fn only_http_and_https_may_be_inserted() {
        assert_eq!(
            validate_external_url("url", " https://example.jp/a ").unwrap(),
            "https://example.jp/a"
        );
        assert!(validate_external_url("url", "http://example.jp").is_ok());
        for refused in [
            "javascript:alert(1)",
            "data:text/html,<script>",
            "file:///etc/passwd",
            "example.jp",
            "https://",
            "",
        ] {
            assert!(
                validate_external_url("url", refused).is_err(),
                "{refused} を通してはいけない"
            );
        }
    }
}

/// Validate a project's name (`design/07_data_model.md` §12.1).
///
/// # Errors
/// [`CoreError::Validation`] with 「プロジェクト名は200文字以内で入力してください」.
pub fn validate_project_name(value: &str) -> CoreResult<String> {
    let trimmed = normalize(value);
    if trimmed.is_empty() || trimmed.chars().count() > TITLE_MAX {
        return Err(CoreError::validation("name", messages::PROJECT_NAME_LENGTH));
    }
    Ok(trimmed.to_string())
}

/// Validate an issue's title (`design/07_data_model.md` §12.3).
///
/// # Errors
/// [`CoreError::Validation`] with 「タイトルは200文字以内で入力してください」.
pub fn validate_issue_title(value: &str) -> CoreResult<String> {
    let trimmed = normalize(value);
    if trimmed.is_empty() || trimmed.chars().count() > TITLE_MAX {
        return Err(CoreError::validation("title", messages::ISSUE_TITLE_LENGTH));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod project_tests {
    use super::*;

    #[test]
    fn a_project_needs_a_name() {
        assert!(validate_project_name("基幹システム刷新").is_ok());
        assert!(validate_project_name("   ").is_err());
        assert!(validate_project_name("").is_err());
    }

    #[test]
    fn a_project_name_is_bounded_and_trimmed() {
        assert_eq!(
            validate_project_name("  保守運用2026  ").expect("読める"),
            "保守運用2026"
        );
        assert!(validate_project_name(&"あ".repeat(200)).is_ok());
        assert!(validate_project_name(&"あ".repeat(201)).is_err());
    }
}

//! How a search term is compared (F-06, `design/screen_search.md` §7).
//!
//! Two rules, and they are the whole of it: matching is **partial**, not from
//! the start of the value, and it **ignores case**. Both live here rather than
//! at the call site so every search in cobalt behaves the same way.

/// Longest search term accepted (`design/screen_search.md` §5).
pub const QUERY_MAX: usize = 100;

/// Normalise a term typed by a person.
///
/// Returns `None` when there is nothing to search for, which is the signal to
/// show the initial guidance rather than an empty result (§3).
///
/// # Errors
/// [`CoreError::Validation`](crate::CoreError::Validation) when the term is
/// longer than [`QUERY_MAX`].
pub fn normalize_query(raw: &str) -> crate::CoreResult<Option<String>> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > QUERY_MAX {
        return Err(crate::CoreError::validation(
            "query",
            format!("検索語は{QUERY_MAX}文字以内で入力してください"),
        ));
    }
    if trimmed.is_empty() {
        return Ok(None);
    }
    Ok(Some(trimmed.to_lowercase()))
}

/// Whether any of `fields` contains `needle`.
///
/// `needle` must already have been through [`normalize_query`]; the fields are
/// lowered here.
pub fn matches(fields: &[&str], needle: &str) -> bool {
    fields
        .iter()
        .any(|field| field.to_lowercase().contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_term_is_trimmed_and_lowered() {
        assert_eq!(
            normalize_query("  Tanaka  ").unwrap().as_deref(),
            Some("tanaka")
        );
    }

    #[test]
    fn an_empty_term_asks_for_the_initial_state() {
        assert_eq!(normalize_query("").unwrap(), None);
        assert_eq!(normalize_query("   ").unwrap(), None);
    }

    #[test]
    fn an_overlong_term_is_refused_with_the_screens_wording() {
        let error = normalize_query(&"あ".repeat(QUERY_MAX + 1)).unwrap_err();
        assert!(error.to_string().contains("100文字以内"));
        assert!(normalize_query(&"あ".repeat(QUERY_MAX)).is_ok());
    }

    #[test]
    fn matching_is_partial_and_case_insensitive() {
        let needle = normalize_query("TANAKA").unwrap().expect("a term");
        assert!(matches(&["田中 花子", "user-tanaka01"], &needle));
        assert!(!matches(&["佐藤 太郎", "USER-4K7QX2M9"], &needle));

        let japanese = normalize_query("営業").unwrap().expect("a term");
        assert!(
            matches(&["第一営業課"], &japanese),
            "a hit in the middle of a name must count"
        );
    }
}

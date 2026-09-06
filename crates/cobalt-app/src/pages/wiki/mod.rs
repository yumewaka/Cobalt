//! Wiki（S-11）.
//!
//! Pane 2 is the list of what the reader may see; pane 3 is one page, either
//! read (S-11-2) or being written (S-11-3). The publication settings (S-11-4)
//! open over the top as a dialog, because they belong to the page rather than
//! to a place in the layout.
//!
//! A page that cannot be read is never in the list, and asking for it directly
//! is refused the same way a missing one is — the server decides that, and
//! nothing here filters afterwards.

mod editor;
mod list;
mod publication;
mod view;

pub use list::WikiPage as WikiScreen;

use leptos::prelude::*;

/// What pane 3 is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Viewing {
    /// Nothing chosen yet.
    Nothing,
    /// Reading a page (S-11-2).
    Reading(String),
    /// Writing one (S-11-3).
    Writing(String),
}

/// The filters of C-11-02.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WikiFilter {
    All,
    Mine,
    Editable,
    Private,
}

impl WikiFilter {
    /// The wire word.
    pub fn word(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Mine => "mine",
            Self::Editable => "editable",
            Self::Private => "private",
        }
    }

    /// What the dropdown says.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "すべて",
            Self::Mine => "自分が作成",
            Self::Editable => "自分が編集できる",
            Self::Private => "非公開",
        }
    }
}

/// The filters in the order C-11-02 lists them.
pub const FILTERS: [WikiFilter; 4] = [
    WikiFilter::All,
    WikiFilter::Mine,
    WikiFilter::Editable,
    WikiFilter::Private,
];

/// What the panes of the wiki screen share.
#[derive(Debug, Clone, Copy)]
pub struct WikiState {
    pub viewing: RwSignal<Viewing>,
    pub filter: RwSignal<WikiFilter>,
    /// Typed into the 絞り込み box (E-11-21).
    pub query: RwSignal<String>,
    /// The page whose publication settings are open (S-11-4).
    pub configuring: RwSignal<Option<String>>,
    /// Bumped when anything was saved or deleted.
    pub revision: RwSignal<u32>,
}

impl WikiState {
    /// Note that the list is worth re-reading.
    pub fn refresh(&self) {
        self.revision.update(|value| *value += 1);
    }
}

/// Put the shared state in reach of the panes.
pub fn provide_wiki_state() {
    provide_context(WikiState {
        viewing: RwSignal::new(Viewing::Nothing),
        filter: RwSignal::new(WikiFilter::All),
        query: RwSignal::new(String::new()),
        configuring: RwSignal::new(None),
        revision: RwSignal::new(0),
    });
}

/// The shared state.
pub fn use_wiki_state() -> WikiState {
    expect_context::<WikiState>()
}

/// Whether a title matches what was typed into the filter box (E-11-21).
///
/// Case-insensitive on the ASCII part so that 「readme」 finds 「README」;
/// Japanese has no case to fold, so nothing else is normalised.
pub fn matches_query(title: &str, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    title.to_lowercase().contains(&query.to_lowercase())
}

/// 「2026-08-08 11:20」 as the header line shows it.
pub fn readable_time(raw: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|at| at.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| raw.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_query_matches_everything() {
        assert!(matches_query("用語集", ""));
        assert!(matches_query("用語集", "   "));
    }

    #[test]
    fn a_query_matches_part_of_the_title() {
        assert!(matches_query("開発環境の構築手順", "環境"));
        assert!(matches_query("開発環境の構築手順", "開発"));
        assert!(!matches_query("開発環境の構築手順", "リリース"));
    }

    #[test]
    fn the_ascii_part_is_case_insensitive() {
        assert!(matches_query("README の書き方", "readme"));
        assert!(matches_query("readme の書き方", "README"));
    }

    #[test]
    fn every_filter_has_a_word_and_a_label() {
        for filter in FILTERS {
            assert!(!filter.word().is_empty());
            assert!(!filter.label().is_empty());
        }
    }

    #[test]
    fn a_stamp_that_cannot_be_read_is_shown_as_it_came() {
        assert_eq!(readable_time("2026-08-08T11:20:00Z"), "2026-08-08 11:20");
        assert_eq!(readable_time("いつか"), "いつか");
    }
}

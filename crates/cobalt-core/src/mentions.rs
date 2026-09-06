//! Finding the `@…` in a message body (`design/09_runtime_spec.md` §4.1).
//!
//! Resolution happens in two steps, because a name may contain a space
//! (「田中 花子」) and so a blank cannot end a token. First [`runs_in`] takes
//! the text after each `@` up to the punctuation that can only sit outside a
//! name. Then the caller, which knows the directory, asks [`longest_match`]
//! which known name that run begins with. A run nobody answers to stays as
//! plain text and raises no notification.

/// Longest name a mention may carry, matching [`NAME_MAX`].
///
/// [`NAME_MAX`]: crate::validation::NAME_MAX
const RUN_MAX: usize = crate::validation::NAME_MAX;

/// Characters that end a run. A blank is deliberately absent — see the module
/// documentation.
const RUN_END: [char; 12] = [
    '\n', '\r', '\t', ',', '、', '。', '，', '(', ')', '（', '）', '@',
];

/// The text following each `@` in `body`, in order, without repeats.
///
/// `@` immediately after a letter or digit is not a mention, so a mail address
/// is left alone.
pub fn runs_in(body: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let characters: Vec<char> = body.chars().collect();
    for (index, character) in characters.iter().enumerate() {
        if *character != '@' {
            continue;
        }
        // `user@example.test` is an address, not a mention of `example.test`.
        if index > 0 && is_name_character(characters[index - 1]) {
            continue;
        }
        let run: String = characters[index + 1..]
            .iter()
            .take_while(|candidate| !RUN_END.contains(candidate))
            .take(RUN_MAX)
            .collect();
        // A blank right after the `@` means it is punctuation, not a mention.
        if run.starts_with(char::is_whitespace) {
            continue;
        }
        let run = run.trim_end();
        if run.is_empty() {
            continue;
        }
        if !found.iter().any(|held| held == run) {
            found.push(run.to_string());
        }
    }
    found
}

/// The longest of `known` that `run` starts with, if any.
///
/// Longest wins so that 「営業部第一課」 is preferred over 「営業部」 when both
/// exist and the writer meant the former.
pub fn longest_match<'a>(run: &str, known: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    known
        .into_iter()
        .filter(|name| !name.is_empty() && run.starts_with(name))
        .max_by_key(|name| name.chars().count())
}

/// Whether `character` can sit inside a name, and so cannot precede a mention.
fn is_name_character(character: char) -> bool {
    character.is_alphanumeric() || character == '.' || character == '_' || character == '-'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_reaches_to_the_punctuation() {
        assert_eq!(runs_in("@営業部、よろしく"), vec!["営業部"]);
        assert_eq!(runs_in("(@開発部) 対応中"), vec!["開発部"]);
        assert_eq!(runs_in("@佐藤 太郎\n次の行"), vec!["佐藤 太郎"]);
    }

    #[test]
    fn a_name_with_a_blank_is_recovered_by_the_longest_match() {
        let run = &runs_in("@田中 花子 確認しました")[0];
        assert_eq!(run, "田中 花子 確認しました");
        assert_eq!(longest_match(run, ["田中 花子", "田中"]), Some("田中 花子"));
    }

    #[test]
    fn a_run_nobody_answers_to_resolves_to_nothing() {
        assert_eq!(longest_match("誰でもない人", ["田中 花子"]), None);
    }

    #[test]
    fn an_address_is_not_a_mention() {
        assert!(runs_in("hanako@cobalt.test まで").is_empty());
    }

    #[test]
    fn the_same_run_is_listed_once() {
        assert_eq!(
            runs_in("@開発部\nもう一度 @開発部\n"),
            vec!["開発部".to_string()]
        );
    }

    #[test]
    fn a_bare_at_sign_is_not_a_mention() {
        assert!(runs_in("@ とだけ書いた").is_empty());
        assert!(runs_in("@").is_empty());
    }
}

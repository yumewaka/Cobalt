//! Rendering Markdown safely (`design/10_standard_ui.md` §3.6).
//!
//! Chat messages and wiki pages are written by people and read by other
//! people, so the rendering must not be a way to run code in a colleague's
//! browser (`design/05_non_functional.md` §6.4). Two things make that true
//! here, and both are enforced by construction rather than by filtering the
//! output afterwards:
//!
//! - **Raw HTML in the source is dropped.** The parser reports it as its own
//!   kind of event, and those events are discarded before anything is written.
//!   Nothing the author types can therefore become markup.
//! - **Only ordinary link schemes survive.** A `javascript:` or `data:` target
//!   is replaced, so a link cannot carry a payload.
//!
//! The supported syntax is the list in §3.6: headings, lists, emphasis, code,
//! quotes, tables, links and rules.

use pulldown_cmark::{html, Event, Options, Parser, Tag};

/// Where a link that was refused points instead.
const NEUTRALISED: &str = "#";

/// Render `source` to HTML that is safe to insert into the page.
pub fn to_safe_html(source: &str) -> String {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);

    let events = Parser::new_ext(source, options).filter_map(|event| match event {
        // Anything the author wrote as literal markup is thrown away rather
        // than escaped: cobalt's Markdown is text, not a way to write HTML.
        Event::Html(_) | Event::InlineHtml(_) => None,
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) => Some(Event::Start(Tag::Link {
            link_type,
            dest_url: sanitize_url(&dest_url).into(),
            title,
            id,
        })),
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) => Some(Event::Start(Tag::Image {
            link_type,
            dest_url: sanitize_url(&dest_url).into(),
            title,
            id,
        })),
        other => Some(other),
    });

    let mut rendered = String::new();
    html::push_html(&mut rendered, events);
    rendered
}

/// Whether a link target may be kept.
///
/// Relative paths and fragments are fine — they stay inside cobalt. Absolute
/// addresses are allowed for the ordinary web and mail schemes only; anything
/// else, including the schemes that can carry code, is refused.
fn sanitize_url(url: &str) -> String {
    let trimmed = url.trim();
    let Some((scheme, _)) = trimmed.split_once(':') else {
        // No scheme at all: a relative path or a fragment.
        return trimmed.to_string();
    };
    // A colon inside a path (`./a:b`) is not a scheme.
    if scheme.contains('/') || scheme.contains('#') || scheme.contains('?') {
        return trimmed.to_string();
    }
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" | "mailto" => trimmed.to_string(),
        _ => NEUTRALISED.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_supported_syntax_renders() {
        let html = to_safe_html("# 見出し\n\n- 一つ目\n- 二つ目\n\n**強調** と `コード`");
        assert!(html.contains("<h1>見出し</h1>"));
        assert!(html.contains("<li>一つ目</li>"));
        assert!(html.contains("<strong>強調</strong>"));
        assert!(html.contains("<code>コード</code>"));
    }

    #[test]
    fn tables_and_quotes_render() {
        let html = to_safe_html("| a | b |\n|---|---|\n| 1 | 2 |\n\n> 引用");
        assert!(html.contains("<table>"));
        assert!(html.contains("<blockquote>"));
    }

    #[test]
    fn literal_markup_never_becomes_markup() {
        let html = to_safe_html("<script>alert(1)</script>\n\n本文");
        assert!(
            !html.contains("<script"),
            "raw HTML must not survive: {html}"
        );
        assert!(html.contains("本文"));

        let inline = to_safe_html("これは <b>太字</b> ではない");
        assert!(
            !inline.contains("<b>"),
            "inline HTML must not survive: {inline}"
        );
    }

    #[test]
    fn a_link_that_could_carry_code_is_defused() {
        let html = to_safe_html("[押して](javascript:alert(1))");
        assert!(!html.contains("javascript:"), "{html}");
        assert!(html.contains("href=\"#\""), "{html}");

        let data = to_safe_html("![絵](data:text/html;base64,PHNjcmlwdD4=)");
        assert!(!data.contains("data:"), "{data}");
    }

    #[test]
    fn ordinary_links_are_left_alone() {
        let html = to_safe_html(
            "[社内](https://example.jp/a) [資料](../資料.md) [連絡](mailto:a@example.jp)",
        );
        assert!(html.contains("https://example.jp/a"));
        assert!(
            html.contains("../"),
            "a relative link stays as written: {html}"
        );
        assert!(html.contains("mailto:a@example.jp"));
    }

    #[test]
    fn text_that_looks_like_markup_is_escaped_not_dropped() {
        let html = to_safe_html("a < b かつ b > c");
        assert!(html.contains("&lt;"), "{html}");
        assert!(html.contains("&gt;"), "{html}");
    }
}

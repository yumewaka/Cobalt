//! Turning a mail body into something safe to put on a page.
//!
//! Two rules from the specification meet here.
//!
//! Nothing arriving from outside may execute (`design/05_non_functional.md`
//! §6.4). A mail body is the least trustworthy input cobalt handles — anyone
//! can send one — so the HTML is reduced to a whitelist of formatting rather
//! than filtered for known-bad patterns.
//!
//! External images are not fetched (`design/screen_mail.md` E-08-17). Loading
//! one tells the sender the mail was opened, which is the reader's to decide.
//! The `src` is dropped and the fact recorded, so the screen can offer
//! 「画像を表示する」.

/// What a body became once it was made safe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeBody {
    pub html: String,
    /// Whether an image was held back, which the screen tells the reader.
    pub has_remote_images: bool,
}

/// Render an HTML mail.
pub fn html_body(source: &str) -> SafeBody {
    // Whether anything would have been loaded is decided before the strip, on
    // the original: afterwards there is nothing left to notice.
    let has_remote_images = mentions_remote_image(source);
    let html = ammonia::Builder::default()
        // Stripping the tag rather than the attribute leaves no broken-image
        // placeholder for a reader to puzzle over.
        .rm_tags(["img"])
        // A mail must never navigate the application; every link opens away
        // from it and carries no referrer.
        .link_rel(Some("noopener noreferrer nofollow"))
        .clean(source)
        .to_string();
    SafeBody {
        html,
        has_remote_images,
    }
}

/// Render a plain-text mail.
///
/// Escaped, with its line breaks kept: a text mail relies on them, and
/// collapsing the layout would make quoted replies unreadable.
pub fn text_body(source: &str) -> SafeBody {
    let mut html = String::with_capacity(source.len() + 16);
    html.push_str("<pre class=\"mail-text\">");
    for character in source.chars() {
        match character {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            other => html.push(other),
        }
    }
    html.push_str("</pre>");
    SafeBody {
        html,
        has_remote_images: false,
    }
}

/// Whether the source would have pulled an image from somewhere else.
///
/// An inline `data:` image is already in the mail and tells the sender
/// nothing, so it does not count.
fn mentions_remote_image(source: &str) -> bool {
    let folded = source.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = folded[from..].find("<img") {
        let start = from + at;
        let end = folded[start..]
            .find('>')
            .map_or(folded.len(), |o| start + o);
        let tag = &folded[start..end];
        if let Some(src_at) = tag.find("src") {
            let value = &tag[src_at..];
            if !value.contains("data:") && !value.contains("cid:") {
                return true;
            }
        }
        from = end.max(start + 4);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_never_survives() {
        let rendered = html_body("<p>hello</p><script>alert(1)</script>");
        assert!(rendered.html.contains("hello"));
        assert!(!rendered.html.contains("script"), "{}", rendered.html);
    }

    #[test]
    fn an_event_handler_is_stripped() {
        let rendered = html_body(r#"<p onclick="steal()">tap</p>"#);
        assert!(!rendered.html.contains("onclick"), "{}", rendered.html);
        assert!(rendered.html.contains("tap"));
    }

    #[test]
    fn a_remote_image_is_withheld_and_reported() {
        let rendered = html_body(r#"<p>hi</p><img src="https://tracker.example/x.gif">"#);
        assert!(rendered.has_remote_images);
        assert!(
            !rendered.html.contains("tracker.example"),
            "{}",
            rendered.html
        );
    }

    #[test]
    fn an_inline_image_does_not_count_as_remote() {
        let rendered = html_body(r#"<img src="data:image/gif;base64,AAAA">"#);
        assert!(!rendered.has_remote_images);
    }

    #[test]
    fn a_link_keeps_its_address_but_leaves_the_application() {
        let rendered = html_body(r#"<a href="https://example.com/a">see</a>"#);
        assert!(
            rendered.html.contains("https://example.com/a"),
            "{}",
            rendered.html
        );
        assert!(rendered.html.contains("noopener"), "{}", rendered.html);
    }

    #[test]
    fn a_javascript_link_is_refused() {
        let rendered = html_body(r#"<a href="javascript:alert(1)">tap</a>"#);
        assert!(!rendered.html.contains("javascript"), "{}", rendered.html);
    }

    #[test]
    fn plain_text_is_escaped_and_keeps_its_shape() {
        let rendered = text_body("1 < 2 & 3\nsecond line");
        assert!(
            rendered.html.contains("1 &lt; 2 &amp; 3"),
            "{}",
            rendered.html
        );
        assert!(rendered.html.contains('\n'), "line breaks are kept");
        assert!(!rendered.has_remote_images);
    }
}

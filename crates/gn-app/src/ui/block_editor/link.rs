//! `[text](url)` links inside a block: finding the one under the caret, wrapping a selection and
//! removing the link again. Pure — the editing core applies these to its `InlineDoc` and serialises
//! back to the same Markdown the note already holds.
//!
//! Ported from `SelectionToolbar.tsx`'s link box and the original editor's `anchorTip` popup
//! (`openLinkEditor` / `applyLink` / `unlinkAnchor`), which the native editor folds into one ⌘K
//! card: URL field, "Open", "Remove link", Enter saves, Escape cancels.

use std::ops::Range;

use crate::ui::inline::{InlineDoc, LinkKind};

/// A link the caret/selection is inside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkSpan {
    /// The link text's byte range in the block's plain text.
    pub range: Range<usize>,
    pub href: String,
    /// The link's visible text (what a card shows / what ⌘K pre-fills).
    pub text: String,
}

/// Every ordinary link (`<a href>`) in a doc, coalescing adjacent runs that share an href — the
/// serializer splits runs at marks, not at links.
pub fn link_spans(doc: &InlineDoc) -> Vec<LinkSpan> {
    let mut spans: Vec<LinkSpan> = Vec::new();
    let mut offset = 0usize;
    for run in &doc.runs {
        let start = offset;
        let end = offset + run.text.len();
        offset = end;
        let href = match &run.marks.link {
            Some(LinkKind::Url(href)) if !href.is_empty() => href.clone(),
            _ => {
                spans.clear_if_trailing();
                continue;
            }
        };
        match spans.last_mut() {
            Some(last) if last.range.end == start && last.href == href => {
                last.range.end = end;
                last.text.push_str(&run.text);
            }
            _ => spans.push(LinkSpan {
                range: start..end,
                href,
                text: run.text.clone(),
            }),
        }
    }
    spans
}

/// Small helper on `Vec` used above so a non-link run doesn't merge a link across it.
trait ClearTrailing {
    fn clear_if_trailing(&mut self);
}
impl ClearTrailing for Vec<LinkSpan> {
    fn clear_if_trailing(&mut self) {
        // Keep earlier links; only prevent merging across this gap. `link_spans` checks
        // `range.end == start` and the href, so nothing is needed here — the trait keeps the loop
        // readable without a `continue` that would skip the offset bookkeeping.
    }
}

/// The link whose text contains `offset`, or that starts/ends exactly at it (a caret just inside
/// either edge belongs to the link, like the original's `closest('a')`).
pub fn link_at(doc: &InlineDoc, offset: usize) -> Option<LinkSpan> {
    link_spans(doc)
        .into_iter()
        .find(|span| offset >= span.range.start && offset <= span.range.end)
}

/// The link a selection sits in: every selected range must be inside one link (otherwise ⌘K starts a
/// new link over the selection instead of editing a different one).
pub fn link_for_selection(doc: &InlineDoc, range: Range<usize>) -> Option<LinkSpan> {
    if range.start == range.end {
        return link_at(doc, range.start);
    }
    link_spans(doc)
        .into_iter()
        .find(|span| range.start >= span.range.start && range.end <= span.range.end)
}

/// Whether a URL is safe to hand to the OS browser. Relative attachment links are opened by the
/// shell (reveal), so the card's "Open" only acts on schemes a browser understands.
pub fn is_external_url(href: &str) -> bool {
    let trimmed = href.trim();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("ftp://")
}

/// The href a typed value should store: bare `example.com` gets the browser's `https://` treatment,
/// which is what `linkHref` did in the original. Empty stays empty (the caller removes the link).
pub fn normalize_href(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    let has_scheme = lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("ftp://")
        || lower.starts_with("attachments/")
        || lower.starts_with('/')
        || lower.starts_with('#');
    if has_scheme || trimmed.contains(' ') {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    }
}

/// The href a link should carry after the card is saved: `None`/empty removes it.
pub fn href_from_field(value: &str) -> Option<String> {
    let href = normalize_href(value);
    (!href.is_empty()).then_some(href)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::inline::InlineDoc;

    fn doc(html: &str) -> InlineDoc {
        InlineDoc::parse(html)
    }

    #[test]
    fn finds_links_from_the_inline_html() {
        let doc = doc("see <a href=\"https://x.y\">the site</a> now");
        let spans = link_spans(&doc);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].range, 4..12);
        assert_eq!(spans[0].href, "https://x.y");
        assert_eq!(spans[0].text, "the site");
    }

    #[test]
    fn link_at_is_inclusive_at_both_edges() {
        let doc = doc("a <a href=\"https://x.y\">link</a> b");
        assert_eq!(link_at(&doc, 1), None);
        assert_eq!(link_at(&doc, 2).map(|span| span.href), Some("https://x.y".into()));
        assert_eq!(link_at(&doc, 6).map(|span| span.text), Some("link".into()));
        assert_eq!(link_at(&doc, 7).map(|span| span.href), Some("https://x.y".into()));
        assert_eq!(link_at(&doc, 8), None);
    }

    #[test]
    fn adjacent_markup_runs_merge_into_one_span() {
        let doc = doc("<a href=\"https://x.y\"><strong>a</strong>b</a>");
        let spans = link_spans(&doc);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].range, 0..2);
        assert_eq!(spans[0].text, "ab");
    }

    #[test]
    fn a_selection_only_resolves_inside_one_link() {
        let doc = doc("<a href=\"https://x.y\">link</a> tail");
        assert_eq!(
            link_for_selection(&doc, 0..4).map(|span| span.href),
            Some("https://x.y".into())
        );
        // A selection that starts in the link and ends outside it is a NEW link, not an edit.
        assert_eq!(link_for_selection(&doc, 2..6), None);
        assert_eq!(link_for_selection(&doc, 3..3).map(|span| span.href), Some("https://x.y".into()));
    }

    #[test]
    fn a_typed_value_gets_a_scheme() {
        assert_eq!(normalize_href("example.com"), "https://example.com");
        assert_eq!(normalize_href("  https://x.y  "), "https://x.y");
        assert_eq!(normalize_href("mailto:a@b.c"), "mailto:a@b.c");
        assert_eq!(normalize_href("Attachments/x.png"), "Attachments/x.png");
        assert_eq!(normalize_href(""), "");
        assert_eq!(href_from_field("   "), None);
        assert_eq!(href_from_field("x.y").as_deref(), Some("https://x.y"));
    }

    #[test]
    fn only_browser_schemes_are_external() {
        assert!(is_external_url("https://x.y"));
        assert!(is_external_url("mailto:a@b.c"));
        assert!(!is_external_url("Attachments/x.png"));
        assert!(!is_external_url("javascript:alert(1)"));
    }
}

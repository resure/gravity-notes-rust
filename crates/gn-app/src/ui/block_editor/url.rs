//! Bare `http(s)://` URLs as links in the editor, the way `[[wiki links]]` are (see `decorate.rs`):
//! a style-only decoration, so the Markdown on disk stays byte-identical and a caret offset is
//! never touched by a pass.
//!
//! Ported from `blockEditor/urlDecorate.ts` and its tests. The original wraps a URL in a
//! `<span class="url-link">` inside the block's inner HTML because that HTML is what the DOM
//! re-serialises on every keystroke; the native editor paints styled runs instead, so this module
//! only finds the byte ranges and `layout` paints them in the link ink. The document is not
//! rewritten at all, which also makes the original's round-trip guard unnecessary: escaped text
//! like `\~https://x~` keeps its backslashes because the editor never re-serialises a decoration.
//! (The original skipped decoration in those escaped-marker edge cases because its wrapper could
//! have changed the escaping; here the URL is decorated, which is the only visible difference.)
//!
//! The scanning rules are the original's exactly:
//!
//! * explicit `http://` / `https://` schemes only (a bare `example.com` stays text);
//! * a leading `\b` (so `foo_https://…` is not a URL, matching the ASCII word class of JS `\b`);
//! * the body runs to whitespace or one of `<>"'` + backtick (JS's `[^\s<>"'`]+`, with JS's own
//!   whitespace set rather than `char::is_whitespace`'s slightly different one);
//! * sentence punctuation and an unopened closing bracket are trimmed off the end ([`trim_url`]);
//! * something has to follow `//` (a bare `https://` is not a URL);
//! * text inside `<code>`/`<a>` and inside a wiki chip is opaque, and — because the original walks
//!   the HTML string — a URL split by an inline tag boundary (`https://**x**.com`) is not found
//!   either; scanning therefore works run by run, with the caller's opaque ranges splitting a run.

use std::ops::Range;

use gn_core::block_model::BlockType;

use crate::ui::inline::{InlineDoc, Marks};

/// Bytes a URL never ends with (`TRAILING` in urlDecorate.ts).
const TRAILING: &[u8] = b".,;:!?'\"*_~";

/// Bracket pairs whose trailing closers are trimmed while they are unopened (`BRACKETS`).
const BRACKETS: [(u8, u8); 2] = [(b'(', b')'), (b'[', b']')];

/// Where a URL found in prose really ends: sentence punctuation and an unopened bracket are not part
/// of it. Mirrors `trimUrl` exactly, walking indexes rather than re-slicing, so a run of thousands of
/// `)` stays linear.
pub fn trim_url(url: &str) -> &str {
    let bytes = url.as_bytes();
    let mut end = trim_trailing(bytes, bytes.len());
    for (open, close) in BRACKETS {
        let mut opens = 0usize;
        let mut closes = 0usize;
        for &byte in &bytes[..end] {
            if byte == open {
                opens += 1;
            } else if byte == close {
                closes += 1;
            }
        }
        // An unopened closer at the end is sentence punctuation; a balanced pair (`Foo_(bar)`) is
        // part of the URL and stays.
        while end > 0 && bytes[end - 1] == close && opens < closes {
            end -= 1;
            closes -= 1;
            end = trim_trailing(bytes, end);
        }
    }
    &url[..end]
}

fn trim_trailing(bytes: &[u8], mut end: usize) -> usize {
    while end > 0 && TRAILING.contains(&bytes[end - 1]) {
        end -= 1;
    }
    end
}

/// Every bare URL in one run of plain text, as byte ranges into it.
///
/// Mirrors the original's `URL_PATTERN` walk: `\bhttps?://[^\s<>"'\`]+`, then [`trim_url`], then the
/// "something after `//`" check. `index` always advances past a full regex match (not just the
/// trimmed URL), because the JS regex's `lastIndex` does too.
pub fn find_urls(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if is_scheme_start(bytes[index])
            && is_word_boundary(bytes, index)
            && let Some(end) = url_match_end(text, index)
        {
            let trimmed = trim_url(&text[index..end]);
            // `url.length > url.indexOf('//') + 2`: the scheme needs at least one body character.
            let after_slashes = trimmed.find("//").map_or(0, |at| at + 2);
            if trimmed.len() > after_slashes {
                found.push(index..index + trimmed.len());
            }
            index = end;
            continue;
        }
        index += 1;
    }
    found
}

/// The end of a `\bhttps?://…` match starting at `start` (a `h`/`H`), or `None` when the scheme is
/// malformed. The body keeps running to the first JS-whitespace character or one of `<>"'` + backtick.
fn url_match_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut cursor = start + "http".len();
    if matches!(bytes.get(cursor), Some(b's') | Some(b'S')) {
        cursor += 1;
    }
    // `get(..)` rather than a range slice: `h`, `htt`, `http` are text, not a panic.
    if !bytes
        .get(cursor..)
        .is_some_and(|rest| rest.starts_with(b"://"))
    {
        return None;
    }
    cursor += "://".len();
    let body_start = cursor;
    for (offset, ch) in text[cursor..].char_indices() {
        if is_url_stop(ch) {
            // The `+` in the pattern needs at least one body character.
            return (offset > 0).then_some(body_start + offset);
        }
    }
    (text.len() > body_start).then_some(text.len())
}

fn is_scheme_start(byte: u8) -> bool {
    byte == b'h' || byte == b'H'
}

/// JS `\b` at `index`, where the character to the right is the word character `h`: a boundary exists
/// unless the byte before is an ASCII word character. A UTF-8 continuation byte is non-ASCII, which JS
/// also counts as a non-word character, so `—https://…` links.
fn is_word_boundary(bytes: &[u8], index: usize) -> bool {
    match index
        .checked_sub(1)
        .and_then(|previous| bytes.get(previous))
    {
        Some(previous) => !(previous.is_ascii_alphanumeric() || *previous == b'_'),
        None => true,
    }
}

/// The pattern's stop set: `\s` (JS's exact set, which is not quite `char::is_whitespace`) and the
/// four markup delimiters.
fn is_url_stop(ch: char) -> bool {
    is_js_whitespace(ch) || matches!(ch, '<' | '>' | '"' | '\'' | '`')
}

/// ECMAScript `\s`: it includes U+FEFF (which Rust's `char::is_whitespace` does not) and excludes
/// U+0085 (which Rust's does include).
fn is_js_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'
            | '\u{000a}'
            | '\u{000b}'
            | '\u{000c}'
            | '\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// Whether a run's text is opaque to URL decoration: `<code>` and `<a>` are left alone by the
/// original, and a wiki chip's text is too (`[[https://…]]` links to a note, not to a URL).
fn is_opaque(marks: &Marks) -> bool {
    marks.code || marks.link.is_some()
}

/// Whether a block kind's text is prose the editor decorates with bare URLs.
///
/// The original's `decorate` skips code blocks for both decorations (`type === 'code'` calls only
/// `undecorateWikiLinks`), so a URL in a fence is code: it is neither inked like a link nor opened by
/// a ⌘-click. Tables/images/dividers have no inline text at all; every other block kind is prose.
pub fn block_type_decorates(block_type: BlockType) -> bool {
    block_type != BlockType::Code
}

/// Every bare URL in an inline doc, as byte ranges into its plain text.
///
/// One run at a time: the original's pattern works on DOM text nodes, so an inline mark inside a URL
/// (`https://**x**.com`) breaks the match. `opaque` lists source ranges that are not prose (the
/// caller's wiki links); they split a run exactly like a tag boundary would.
pub fn doc_urls(doc: &InlineDoc, opaque: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut urls = Vec::new();
    let mut run_start = 0usize;
    for run in &doc.runs {
        let run_end = run_start + run.text.len();
        if !run.text.is_empty() && !is_opaque(&run.marks) {
            collect_run_urls(&run.text, run_start, opaque, &mut urls);
        }
        run_start = run_end;
    }
    urls
}

fn collect_run_urls(text: &str, base: usize, opaque: &[Range<usize>], out: &mut Vec<Range<usize>>) {
    let end = base + text.len();
    let mut cursor = base;
    for range in opaque {
        let from = range.start.max(base);
        let to = range.end.min(end);
        if from >= to || from < cursor {
            continue;
        }
        push_urls(&text[cursor - base..from - base], cursor, out);
        cursor = to;
    }
    if cursor < end {
        push_urls(&text[cursor - base..], cursor, out);
    }
}

fn push_urls(chunk: &str, base: usize, out: &mut Vec<Range<usize>>) {
    for range in find_urls(chunk) {
        out.push(base + range.start..base + range.end);
    }
}

/// The URL whose run contains `offset` (inclusive at both edges), if any: what a ⌘-click opens.
///
/// Inclusive like `link::link_at`: a click on the first or last URL character resolves to a caret
/// offset inside the span, and the original's `closest('.url-link')` treats a click on the wrapper's
/// edge as the link too.
pub fn url_at(urls: &[Range<usize>], offset: usize) -> Option<Range<usize>> {
    urls.iter()
        .find(|range| offset >= range.start && offset <= range.end)
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::block_editor::decorate;

    /// The URLs the editor would paint in `html`, as their plain-text spellings.
    fn urls_in(html: &str) -> Vec<String> {
        let doc = InlineDoc::parse(html);
        let text = doc.text();
        let wiki = decorate::wiki_spans(&text);
        let opaque: Vec<Range<usize>> = wiki.iter().map(|span| span.range.clone()).collect();
        doc_urls(&doc, &opaque)
            .into_iter()
            .map(|range| text[range].to_string())
            .collect()
    }

    /// The URLs [`find_urls`] finds in a plain string.
    fn scan(text: &str) -> Vec<String> {
        find_urls(text)
            .into_iter()
            .map(|range| text[range].to_string())
            .collect()
    }

    #[test]
    fn wraps_a_bare_url_and_leaves_sentence_punctuation_outside_it() {
        assert_eq!(
            scan("see https://example.com/a. Then"),
            ["https://example.com/a"]
        );
        assert_eq!(scan("(at https://example.com)"), ["https://example.com"]);
        assert_eq!(
            scan("https://en.wikipedia.org/wiki/Foo_(bar), ok"),
            ["https://en.wikipedia.org/wiki/Foo_(bar)"]
        );
        // The original's own `trimUrl` case: the `).` at the end is trimmed, the balanced pair is
        // kept (the `(` here is unopened, so the `)` has to go before the `.` does).
        assert_eq!(trim_url("https://a.com/x)."), "https://a.com/x");
    }

    #[test]
    fn short_scheme_prefixes_are_text_not_a_panic() {
        // The window between a leading `h` and "://" must be bounds-checked: a one-letter block or
        // `http` at the end of a paragraph is ordinary text, not a URL.
        for text in [
            "h", "ht", "htt", "http", "https", "http:", "https:", "h ", "xhttp", "https",
        ] {
            assert!(find_urls(text).is_empty(), "{text:?}");
        }
        assert!(scan("http://").is_empty());
        assert_eq!(scan("http://x"), ["http://x"]);
    }

    #[test]
    fn keeps_entities_whole_wherever_the_url_ends() {
        // The inline parser decodes entities before the scan, like the original's `decodeWithOffsets`:
        // the URL covers the whole decoded run and the trailing text stays outside it.
        assert_eq!(
            urls_in("https://x.com/?a=1&amp;b=2 next"),
            ["https://x.com/?a=1&b=2"]
        );
        assert_eq!(urls_in("https://x.com/a&amp;"), ["https://x.com/a&"]);
        // `&nbsp;` is U+00A0, which JS's `\s` (and the URL stop set) treats as whitespace.
        assert_eq!(urls_in("https://x.com&nbsp;tail"), ["https://x.com"]);
        assert_eq!(scan("https://x.com\u{a0}tail"), ["https://x.com"]);
    }

    #[test]
    fn is_idempotent_and_drops_a_run_that_stopped_being_a_url() {
        let once = scan("go https://example.com now");
        assert_eq!(scan("go https://example.com now"), once);
        // A wrapper the URL decoration used to leave behind is just text here: the scanner needs the
        // scheme, so `https:/example.com` is not decorated (the original's `NEEDS_PASS`/length check).
        assert!(scan("go https:/example.com now").is_empty());
        assert!(scan("https:// here").is_empty());
        // `///` is body, not a missing host: the original's check is "something after `//`".
        assert_eq!(scan("https:///x"), ["https:///x"]);
    }

    #[test]
    fn code_blocks_are_not_url_prose() {
        assert!(!block_type_decorates(BlockType::Code));
        for block_type in [
            BlockType::Text,
            BlockType::Heading1,
            BlockType::Heading3,
            BlockType::Bulleted,
            BlockType::Numbered,
            BlockType::Todo,
            BlockType::Toggle,
            BlockType::Quote,
            BlockType::Callout,
        ] {
            assert!(block_type_decorates(block_type), "{block_type:?}");
        }
    }

    #[test]
    fn leaves_links_code_and_wiki_links_alone_but_reaches_into_colour_spans() {
        assert!(urls_in("<a href=\"https://a.com\">https://a.com</a>").is_empty());
        assert!(urls_in("<code>https://a.com</code>").is_empty());
        // `[[https://…]]` is a link to a note; its text is not prose.
        assert!(urls_in("[[https://a.com]]").is_empty());
        assert_eq!(
            urls_in("<span class=\"gn-color--red\">https://a.com</span>"),
            ["https://a.com"]
        );
        // A URL surrounded by marks is still one URL when the whole URL carries the mark.
        assert_eq!(
            urls_in("<strong>https://a.com/x</strong>"),
            ["https://a.com/x"]
        );
    }

    #[test]
    fn needs_a_scheme_and_something_after_it() {
        assert!(scan("example.com and www.example.com").is_empty());
        assert!(scan("just https:// here").is_empty());
        assert!(scan("https://").is_empty());
        // Only the explicit schemes: `ftp://` and `mailto:` are text in the original too.
        assert!(scan("ftp://example.com mailto:a@b.c").is_empty());
    }

    #[test]
    fn a_url_split_by_an_inline_mark_is_not_decorated() {
        // The original walks the HTML string, so a tag boundary inside the URL breaks the match: this
        // is byte-for-byte what `decorateUrls('https://<em>x</em>.com')` leaves alone.
        assert!(urls_in("<em>https://</em>x<em>.com</em>").is_empty());
        // Two runs can therefore split one URL: each half is scanned on its own, and a half without
        // a body (`https://`) is not a URL by itself.
        assert!(urls_in("https://<em>x</em>").is_empty());
        assert!(urls_in("<em>https</em>://x").is_empty());
    }

    #[test]
    fn the_leading_word_boundary_is_js_ascii() {
        // `\b` before `h`: a word character immediately before it hides the URL (`_` is a word
        // character in JS, a non-ASCII letter is not).
        assert!(scan("foo_https://a.com").is_empty());
        assert!(scan("9https://a.com").is_empty());
        assert_eq!(scan("èhttps://a.com"), ["https://a.com"]);
        assert_eq!(scan("(https://a.com)"), ["https://a.com"]);
    }

    #[test]
    fn never_changes_what_a_block_is_written_as() {
        // The scanner only produces ranges: the inline doc (and so the Markdown the editor writes)
        // is identical before and after. This is the native counterpart of the original's
        // `inlineHtmlToMarkdown(decorateUrls(html))` round-trip guard, including its review
        // regressions (`\~https://example.com~` etc. keep their escaping because no run is split).
        let samples = [
            "see https://example.com/a_b_c and more",
            "a <strong>bold https://x.com/y</strong> end",
            "ends with https://x.com/path.",
            "(https://x.com/q?a=1&amp;b=2) and <code>https://code.com</code>",
            "two https://a.com https://b.com/~user/x*y",
            "<a href=\"https://link.com\">label</a> next to https://bare.com",
            "[[https://wiki.com]] and https://after.com!",
            "<span class=\"gn-color--red\">https://coloured.com</span>",
            "escaped \\_ https://x.com/\\_a",
        ];
        for html in samples {
            let doc = InlineDoc::parse(html);
            let before = doc.to_html();
            let text = doc.text();
            let urls = doc_urls(&doc, &[]);
            assert_eq!(doc.to_html(), before, "{html}");
            for range in &urls {
                assert!(text.is_char_boundary(range.start), "{html} {range:?}");
                assert!(text.is_char_boundary(range.end), "{html} {range:?}");
                assert!(range.end > range.start, "{html} {range:?}");
            }
        }
    }

    #[test]
    fn trims_a_long_run_of_unmatched_brackets_in_linear_time() {
        let url = format!("https://example.com/{}", ")".repeat(200_000));
        assert_eq!(trim_url(&url), "https://example.com/");
        let url = format!("https://example.com/{}", "]".repeat(200_000));
        assert_eq!(trim_url(&url), "https://example.com/");
        // Balanced brackets deep in a long URL are kept.
        let url = format!("https://example.com/{}", "(x)".repeat(50_000));
        assert_eq!(trim_url(&url), url);
    }

    #[test]
    fn a_click_offset_lands_on_the_url_inclusive_at_both_edges() {
        let urls = find_urls("see https://example.com/a now");
        let range = urls.first().cloned().expect("one url");
        assert_eq!(range.start, 4);
        assert_eq!(url_at(&urls, 3), None, "the space before is not the link");
        assert_eq!(
            url_at(&urls, range.start),
            Some(range.clone()),
            "first character"
        );
        assert_eq!(
            url_at(&urls, range.end - 1),
            Some(range.clone()),
            "last character"
        );
        assert_eq!(
            url_at(&urls, range.end),
            Some(range.clone()),
            "the caret after it"
        );
        assert_eq!(url_at(&urls, range.end + 1), None, "past the end");
    }

    #[test]
    fn wiki_chips_split_the_scan_and_may_not_swallow_a_neighbouring_url() {
        // A URL right after a chip is found; the chip's own text is not. The chip range is opaque, so
        // the URL cannot bleed into the hidden brackets the way it would if the scan saw only text.
        assert_eq!(urls_in("[[Note]]https://a.com"), ["https://a.com"]);
        assert_eq!(urls_in("https://a.com [[Note]]"), ["https://a.com"]);
        assert!(urls_in("[[https://a.com]]").is_empty());
        // `https://x[[Note]]` ends at the chip: the URL run is the text before it.
        assert_eq!(urls_in("https://x[[Note]]"), ["https://x"]);
    }
}

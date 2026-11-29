//! Inline HTML ↔ inline Markdown, for the span level only (block structure lives in
//! `to_markdown`/`from_markdown`) — the port of `src/markdown/inline.ts`.
//!
//! The editor stores a block's content as the inner HTML of its contentEditable, restricted to a
//! small allowlist (`<strong> <b> <em> <i> <u> <s> <strike> <code> <a> <br>` plus the `<div>`/`<p>`
//! wrappers the browser sometimes normalizes into). Notes on disk are Markdown, so every save
//! converts one to the other.
//!
//! Both directions are hand-rolled rather than DOM-based, exactly like the original: the grammar is
//! small enough that a scanner is clearer than a parser dependency.
//!
//! Round-trip losses are deliberate and documented in the original's ARCHITECTURE.md:
//! - `<u>` has no Markdown spelling, so it survives as literal inline HTML (Markdown allows it);
//! - unknown tags are dropped by the editor's own sanitizer long before they reach here.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use super::color::{color_class_for, color_from_class, color_from_token, color_token};
use super::{char_at, char_before, find_from, is_js_whitespace, js_trim};

/// Decode the handful of entities the editor's own markup can contain.
pub fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        if text.as_bytes()[index] == b'&' {
            if let Some((decoded, next)) = decode_entity_at(text, index) {
                out.push_str(&decoded);
                index = next;
                continue;
            }
        }
        match char_at(text, index) {
            Some(ch) => {
                out.push(ch);
                index += ch.len_utf8();
            }
            None => break,
        }
    }
    out
}

/// Decode the entity starting at the `&` at `amp`, returning its replacement and the index after it.
fn decode_entity_at(text: &str, amp: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let mut index = amp + 1;
    if bytes.get(index) == Some(&b'#') {
        index += 1;
        let hex = bytes.get(index) == Some(&b'x');
        if hex {
            index += 1;
        }
        let digits_start = index;
        while index < bytes.len() && bytes[index].is_ascii_hexdigit() {
            index += 1;
        }
        if index == digits_start || bytes.get(index) != Some(&b';') {
            return None;
        }
        let body = &text[digits_start..index];
        let code = if hex {
            u64::from_str_radix(body, 16).ok()
        } else {
            // `Number.parseInt` ignores trailing non-digits, so a decimal body with hex letters
            // parses its digit prefix (`&#1a;` is code 1 to the original too).
            let prefix: String = body.chars().take_while(char::is_ascii_digit).collect();
            prefix.parse::<u64>().ok()
        };
        let code = code?;
        // The upper bound matters: `String.fromCodePoint` throws past U+10FFFF, and this runs on the
        // save path. Surrogates have no Rust `char`, so they stay literal (the original emitted a
        // lone surrogate, which is not valid UTF-8 anyway).
        let decoded = u32::try_from(code)
            .ok()
            .filter(|code| *code > 0 && *code <= 0x10ffff)
            .and_then(char::from_u32)?;
        return Some((decoded.to_string(), index + 1));
    }

    let letters_start = index;
    while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
        index += 1;
    }
    if index == letters_start || bytes.get(index) != Some(&b';') {
        return None;
    }
    let name = text[letters_start..index].to_ascii_lowercase();
    let decoded = named_entity(&name)?;
    Some((decoded.to_string(), index + 1))
}

fn named_entity(name: &str) -> Option<&'static str> {
    match name {
        "amp" => Some("&"),
        "lt" => Some("<"),
        "gt" => Some(">"),
        "quot" => Some("\""),
        "apos" => Some("'"),
        "nbsp" => Some("\u{00a0}"),
        _ => None,
    }
}

/// Escape text for HTML content/attributes, in the original's replacement order.
pub fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Characters that would otherwise be read back as inline Markdown syntax.
const ESCAPABLE: &[char] = &['`', '*', '[', ']'];

const YFM_MARK_CHARS: &str = "=+#~^";

/// The class the editor puts on a `[[wiki link]]`'s styling wrapper.
///
/// The wrapper is STYLE-ONLY: its text content stays the literal `[[Title]]` bytes, so serializing
/// it back is just "drop the tag, keep the text". That is the whole reason the wrapper is safe: the
/// block engine re-serializes the entire document from the live DOM on every keystroke, so a
/// decoration that HID the brackets would rewrite every `[[Title]]` in the file to a bare `Title` on
/// the first edit anywhere in it.
pub const WIKI_LINK_CLASS: &str = "wiki-link";

/// Markdown delimiters for the tags that have one.
fn wrapper_for(name: &str) -> Option<&'static str> {
    match name {
        "strong" | "b" => Some("**"),
        "em" | "i" => Some("*"),
        "s" | "strike" | "del" => Some("~~"),
        "mark" => Some("=="),
        "ins" => Some("++"),
        "sub" => Some("~"),
        "sup" => Some("^"),
        "samp" => Some("##"),
        _ => None,
    }
}

/// Whether `ch` is CommonMark ASCII punctuation (what a backslash may escape).
pub(crate) fn is_ascii_punctuation(ch: char) -> bool {
    matches!(ch,
        '!'..='/' | ':'..='@' | '['..='`' | '{'..='~')
}

/// A backslash that would otherwise be READ as something: one before ASCII punctuation (CommonMark's
/// escape) or one at the end of a line (a hard break). Every OTHER backslash is already literal, and
/// escaping it anyway doubled it on disk the first time such a note was saved — `\pi` became `\\pi`,
/// `\d+` became `\\d+`, `C:\Users` became `C:\\Users`. Harmless-looking, except `\\` is a line break
/// in LaTeX, so a note edited here rendered differently in every other tool afterwards.
fn escape_meaningful_backslashes(run: &str) -> String {
    let mut out = String::with_capacity(run.len());
    let mut chars = run.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.peek() {
                Some(next) if *next == '\n' || is_ascii_punctuation(*next) => {
                    out.push_str("\\\\");
                }
                None => out.push_str("\\\\"),
                Some(_) => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Two or more `~` in a row — the strikethrough delimiter, and the only form of `~` that carries
/// meaning (a lone tilde is literal in CommonMark, exactly like an intra-word `_`). Escaping every
/// `~` rewrote `~4 min` and `~$117` on disk the first time such a note was saved.
fn escape_strike_runs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let Some(ch) = char_at(text, index) else {
            break;
        };
        if ch != '~' {
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }
        let mut run = 0;
        while char_at(text, index + run) == Some('~') {
            run += 1;
        }
        if run >= 2 {
            for _ in 0..run {
                out.push_str("\\~");
            }
        } else {
            out.push('~');
        }
        index += run;
    }
    out
}

/// Escape one run of plain text (no `[[wiki links]]` inside it) so it survives a Markdown round trip.
fn escape_run(run: &str) -> String {
    // Backslashes first: escaping them after the others would also double the ones those rules added.
    let text = escape_meaningful_backslashes(run);
    // Literal backticks must not open a code span for the YFM match scan.
    let scan = text.replace('`', "\u{0001}");
    let mut marked = String::with_capacity(text.len());
    for (index, ch) in text.char_indices() {
        if YFM_MARK_CHARS.contains(ch) && match_yfm_mark(&scan, index).is_some() {
            marked.push('\\');
        }
        marked.push(ch);
    }
    let mut escapable = String::with_capacity(marked.len());
    for ch in marked.chars() {
        if ESCAPABLE.contains(&ch) {
            escapable.push('\\');
        }
        escapable.push(ch);
    }
    escape_strike_runs(&escapable)
}

static WIKI_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[[^\[\]\n]+\]\]").expect("wikilink pattern"));

/// Escape a plain-text run so it survives a Markdown round-trip as literal text.
///
/// Deliberate exemptions, all carried from the original:
/// - **`[[wiki links]]` are never escaped** — they are the literal bytes Obsidian writes, which is
///   what makes a vault work in both apps;
/// - **`_` is not escaped** — CommonMark ignores intra-word underscores, so escaping them would turn
///   every `snake_case` identifier into `snake\_case`;
/// - **a lone `~` is not escaped** — only `~~` opens strikethrough;
/// - **a backslash is escaped only where it would be read as one**.
pub fn escape_markdown_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for found in WIKI_LINK.find_iter(text) {
        out.push_str(&escape_run(&text[last..found.start()]));
        out.push_str(found.as_str());
        last = found.end();
    }
    out.push_str(&escape_run(&text[last..]));
    out
}

/// Length of the longest consecutive run of `ch` in `text`.
pub fn longest_run_of(text: &str, ch: char) -> usize {
    let mut longest = 0;
    let mut current = 0;
    for candidate in text.chars() {
        if candidate == ch {
            current += 1;
        } else {
            current = 0;
        }
        if current > longest {
            longest = current;
        }
    }
    longest
}

/// One parsed `<...>` tag body (already stripped of its angle brackets).
#[derive(Clone, Debug, Default)]
struct Tag {
    name: String,
    closing: bool,
    #[allow(dead_code)]
    self_closing: bool,
    attrs: HashMap<String, String>,
}

static ATTR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([a-zA-Z-]+)\s*=\s*"([^"]*)"|([a-zA-Z-]+)\s*=\s*'([^']*)'"#)
        .expect("attribute pattern")
});

impl Tag {
    fn parse(raw: &str) -> Option<Tag> {
        let bytes = raw.as_bytes();
        let mut index = 0;
        let closing = bytes.first() == Some(&b'/');
        if closing {
            index += 1;
        }
        let Some(first) = bytes.get(index) else {
            return None;
        };
        if !first.is_ascii_alphabetic() {
            return None;
        }
        let name_start = index;
        index += 1;
        while bytes.get(index).is_some_and(u8::is_ascii_alphanumeric) {
            index += 1;
        }
        let name = raw[name_start..index].to_ascii_lowercase();
        let rest = &raw[index..];
        // The original's regex is `(\/?)([a-zA-Z][a-zA-Z0-9]*)([\s\S]*?)(\/?)$`; a trailing slash is
        // the self-closing marker, everything before it is the attribute soup.
        let self_closing = rest.ends_with('/');
        let attrs_raw = if self_closing {
            &rest[..rest.len() - 1]
        } else {
            rest
        };
        let mut attrs = HashMap::new();
        for captures in ATTR.captures_iter(attrs_raw) {
            let (key, value) = match (captures.get(1), captures.get(2)) {
                (Some(key), Some(value)) => (key, value),
                _ => match (captures.get(3), captures.get(4)) {
                    (Some(key), Some(value)) => (key, value),
                    _ => continue,
                },
            };
            attrs.insert(
                key.as_str().to_ascii_lowercase(),
                decode_entities(value.as_str()),
            );
        }
        Some(Tag {
            name,
            closing,
            self_closing,
            attrs,
        })
    }

    fn class(&self) -> &str {
        self.attrs.get("class").map(String::as_str).unwrap_or("")
    }
}

struct OpenLink {
    href: String,
    title: Option<String>,
    autolink: bool,
    /// Where this anchor's content begins in the output, so an autolink whose label was EDITED can
    /// rewind and re-emit itself in the `[label](href)` form.
    start: usize,
    text: String,
}

/// State for [`inline_html_to_markdown`]'s single pass over the html.
struct HtmlToMarkdown {
    out: String,
    /// Inside a `<code>` span nothing is escaped and no nested markup applies.
    code_depth: usize,
    /// The delimiter the open `<code>` chose, held so the matching close can repeat it.
    code_fence: String,
    /// Whether the open code span was padded, so its close is padded to match.
    code_padded: bool,
    open_links: Vec<OpenLink>,
    /// One entry per open `<span>`: its colour token, or `None` for a span that writes nothing.
    open_spans: Vec<Option<String>>,
    /// Parallel to `open_spans`: whether each is a `[[wiki link]]` wrapper. Text inside one is
    /// written verbatim — escaping a lone `[[` would put `\[\[` on disk where Obsidian expects the
    /// literal link.
    wiki_spans: Vec<bool>,
    wiki_depth: usize,
    /// The delimiter a closing tag just wrote, so an identical opener right after it can merge into
    /// one span: `**a****b**` does not read back as two adjacent spans.
    closed: Option<(String, usize)>,
    /// Where the last text run ended, so a literal marker character touching a wrapper is escaped.
    text_end: Option<usize>,
}

impl HtmlToMarkdown {
    fn new() -> Self {
        Self {
            out: String::new(),
            code_depth: 0,
            code_fence: "`".to_string(),
            code_padded: false,
            open_links: Vec::new(),
            open_spans: Vec::new(),
            wiki_spans: Vec::new(),
            wiki_depth: 0,
            closed: None,
            text_end: None,
        }
    }

    fn push_text(&mut self, text: &str) {
        let after = self.closed.take();
        let decoded = decode_entities(text);
        // An autolink's label IS its destination, so while it still matches the href the text
        // carries no information and must not be emitted twice — but it is a live contentEditable,
        // and text typed inside one has to survive. Collect it and let the close decide.
        if let Some(open) = self.open_links.last_mut() {
            if open.autolink {
                open.text.push_str(&decoded);
                return;
            }
        }
        if self.code_depth > 0 {
            self.out.push_str(&decoded);
            return;
        }
        if self.wiki_depth > 0 {
            self.out.push_str(&decoded);
            self.text_end = Some(self.out.len());
            return;
        }
        let escaped = escape_markdown_text(&decoded);
        let touching = match &after {
            Some((wrapper, end)) => {
                *end == self.out.len()
                    && wrapper
                        .chars()
                        .next()
                        .is_some_and(|ch| YFM_MARK_CHARS.contains(ch))
            }
            None => false,
        };
        if let (Some((wrapper, _)), true) = (&after, touching) {
            if let Some(ch) = wrapper.chars().next() {
                if escaped.starts_with(ch) {
                    self.out.push('\\');
                }
            }
        }
        self.out.push_str(&escaped);
        self.text_end = Some(self.out.len());
    }

    fn write(mut self, html: &str) -> String {
        let mut index = 0;
        while index < html.len() {
            let lt = match find_from(html, index, "<") {
                Some(lt) => lt,
                None => {
                    self.push_text(&html[index..]);
                    break;
                }
            };
            if lt > index {
                self.push_text(&html[index..lt]);
            }
            let Some(gt) = find_from(html, lt, ">") else {
                self.push_text(&html[lt..]);
                break;
            };
            let tag = Tag::parse(&html[lt + 1..gt]);
            index = gt + 1;
            let Some(tag) = tag else { continue };
            let previous = self.closed.take();

            match tag.name.as_str() {
                "br" => {
                    self.out.push('\n');
                    continue;
                }
                "div" | "p" => {
                    // A wrapper boundary is a line break, but only between content (never leading).
                    if !self.out.is_empty() && !self.out.ends_with('\n') {
                        self.out.push('\n');
                    }
                    continue;
                }
                "code" => {
                    if tag.closing {
                        self.code_depth = self.code_depth.saturating_sub(1);
                        if self.code_padded {
                            self.out.push(' ');
                        }
                        self.out.push_str(&self.code_fence);
                        self.code_fence = "`".to_string();
                        self.code_padded = false;
                        continue;
                    }
                    // Size the fence to the content BEFORE opening it: a span holding a backtick
                    // needs a longer delimiter, exactly as the block-level writer does.
                    let close = find_case_insensitive(html, index, "</code>");
                    let body_end = close.unwrap_or(html.len());
                    let body = decode_entities(&html[index..body_end]);
                    self.code_fence = "`".repeat(longest_run_of(&body, '`') + 1);
                    self.code_depth += 1;
                    self.out.push_str(&self.code_fence);
                    // A span that opens or ends with a backtick needs padding on BOTH ends, which
                    // the reader strips as a pair; so does one that opens and ends with a space, or
                    // the reader would strip that space as padding.
                    self.code_padded = body.starts_with('`')
                        || body.ends_with('`')
                        || (body.starts_with(' ')
                            && body.ends_with(' ')
                            && !js_trim(&body).is_empty());
                    if self.code_padded {
                        self.out.push(' ');
                    }
                    continue;
                }
                "u" => {
                    // No Markdown equivalent — keep the literal tag (Markdown passes inline HTML).
                    self.out.push_str(if tag.closing { "</u>" } else { "<u>" });
                    continue;
                }
                "span" => {
                    // EVERY span pushes, so a close can always tell which one it is closing: the
                    // `[[wiki link]]` wrapper contributes no characters, a coloured one contributes
                    // the wrapper the reader above matches.
                    if tag.closing {
                        if self.wiki_spans.pop().unwrap_or(false) {
                            self.wiki_depth = self.wiki_depth.saturating_sub(1);
                        }
                        if self.open_spans.pop().flatten().is_some() {
                            self.out.push(')');
                        }
                        continue;
                    }
                    let class = tag.class();
                    let is_wiki = class.split_whitespace().any(|name| name == WIKI_LINK_CLASS);
                    self.wiki_spans.push(is_wiki);
                    if is_wiki {
                        self.wiki_depth += 1;
                    }
                    let token = color_token(color_from_class(class));
                    self.open_spans.push(token.clone());
                    if let Some(token) = token {
                        self.out.push('{');
                        self.out.push_str(&token);
                        self.out.push_str("}(");
                    }
                    continue;
                }
                "a" => {
                    if tag.closing {
                        self.close_link();
                    } else {
                        let autolink = tag.attrs.contains_key("data-autolink");
                        let link = OpenLink {
                            href: tag.attrs.get("href").cloned().unwrap_or_default(),
                            title: tag.attrs.get("title").cloned(),
                            autolink,
                            start: self.out.len(),
                            text: String::new(),
                        };
                        self.open_links.push(link);
                        if !autolink {
                            self.out.push('[');
                        }
                    }
                    continue;
                }
                _ => {}
            }

            let Some(wrapper) = wrapper_for(&tag.name) else {
                continue;
            };
            if tag.closing {
                self.out.push_str(wrapper);
                self.closed = Some((wrapper.to_string(), self.out.len()));
                continue;
            }
            if let Some((previous_wrapper, previous_end)) = &previous {
                if previous_wrapper == wrapper && *previous_end == self.out.len() {
                    let trimmed = self.out.len() - wrapper.len();
                    self.out.truncate(trimmed);
                    continue;
                }
            }
            if let Some(ch) = wrapper.chars().next() {
                if YFM_MARK_CHARS.contains(ch)
                    && self.text_end == Some(self.out.len())
                    && self.out.ends_with(ch)
                    && !is_escaped(&self.out, self.out.len() - ch.len_utf8())
                {
                    self.out.truncate(self.out.len() - ch.len_utf8());
                    self.out.push('\\');
                    self.out.push(ch);
                }
            }
            self.out.push_str(wrapper);
        }

        let mut out = self.out;
        while out.ends_with('\n') {
            out.pop();
        }
        out
    }

    fn close_link(&mut self) {
        let Some(link) = self.open_links.pop() else {
            self.out.push_str("]()");
            return;
        };
        if link.autolink {
            // The caret can sit inside a rendered link, so its label is editable. Once it stops
            // matching the href it is no longer an autolink and has to be written in the form that
            // can hold both halves.
            if link.start <= self.out.len() {
                self.out.truncate(link.start);
            }
            if link.text.is_empty() || link.text == link.href {
                self.out.push('<');
                self.out.push_str(&link.href);
                self.out.push('>');
            } else {
                self.out.push('[');
                self.out.push_str(&escape_markdown_text(&link.text));
                self.out.push_str("](");
                self.out.push_str(&encode_link_destination(&link.href));
                self.out.push(')');
            }
        } else {
            // CommonMark's optional title rides after the destination. Without this it was read as
            // part of the href, which then contained a space — so the writer wrapped the lot in
            // `<>` and the link was rewritten on every save.
            self.out.push_str("](");
            self.out.push_str(&encode_link_destination(&link.href));
            if let Some(title) = &link.title {
                self.out.push_str(" \"");
                self.out.push_str(title);
                self.out.push('"');
            }
            self.out.push(')');
        }
    }
}

/// Serialize a block's inner HTML to inline Markdown.
///
/// A `<br>` (and the `<div>`/`<p>` boundaries the browser normalizes multi-line content into)
/// becomes a plain newline — a Markdown soft break, which the block parser folds back into a `<br>`,
/// so a soft-broken paragraph stays ONE block across a save/load cycle.
pub fn inline_html_to_markdown(html: &str) -> String {
    HtmlToMarkdown::new().write(html)
}

/// Find `needle` in `haystack` at or after `from`, ASCII-case-insensitively.
fn find_case_insensitive(haystack: &str, from: usize, needle: &str) -> Option<usize> {
    let bytes = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    let mut index = from;
    while index + needle.len() <= bytes.len() {
        if bytes[index..index + needle.len()].eq_ignore_ascii_case(needle) {
            return Some(index);
        }
        index += 1;
    }
    None
}

static SIZED_IMAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\S+ =(?:\d+x\d*|\d*x\d+)$").expect("sized-image pattern"));

/// Wrap a URL in `<>` when it contains characters that would break the `(...)` destination.
///
/// Whitespace always needs the wrapper. Parentheses only need it when they are UNBALANCED: the reader
/// counts nesting, so `…/Rust_(programming_language)` closes correctly on its own, and wrapping it
/// anyway meant every note holding a Wikipedia link was rewritten the first time it was saved.
///
/// The one whitespace exception is a YFM image SIZE suffix (`url =206x116`): that space is part of
/// the image syntax rather than part of the URL, both halves of this module read it back correctly,
/// and it is what this app itself writes for a sized image.
pub fn encode_link_destination(href: &str) -> String {
    if SIZED_IMAGE.is_match(href) {
        return href.to_string();
    }
    if href.chars().any(is_js_whitespace) || !has_balanced_parens(href) {
        format!("<{href}>")
    } else {
        href.to_string()
    }
}

fn has_balanced_parens(text: &str) -> bool {
    let mut depth: i32 = 0;
    for ch in text.chars() {
        if ch == '(' {
            depth += 1;
        } else if ch == ')' {
            depth -= 1;
            if depth < 0 {
                return false;
            }
        }
    }
    depth == 0
}

/// True at `index` when the character is not escaped by a preceding backslash.
fn is_escaped(text: &str, index: usize) -> bool {
    let bytes = text.as_bytes();
    let mut backslashes = 0;
    let mut at = index;
    while at > 0 && bytes[at - 1] == b'\\' {
        backslashes += 1;
        at -= 1;
    }
    backslashes % 2 == 1
}

/// True when `text` starting at `start` is the `[[]]` shape of a wiki link.
fn is_wiki_link(raw: &str) -> bool {
    let inner = raw
        .strip_prefix("[[")
        .and_then(|rest| rest.strip_suffix("]]"));
    match inner {
        Some(inner) => !inner.is_empty() && !inner.contains(['[', ']', '\n']),
        None => false,
    }
}

/// Inline Markdown → the editor's inner HTML. Inverse of [`inline_html_to_markdown`].
pub fn inline_markdown_to_html(markdown: &str) -> String {
    parse_inline(markdown)
}

fn flush(out: &mut String, plain: &mut String) {
    out.push_str(&escape_html(plain));
    plain.clear();
}

fn parse_inline(text: &str) -> String {
    let mut out = String::new();
    let mut plain = String::new();
    let mut index = 0;
    while index < text.len() {
        let Some(ch) = char_at(text, index) else {
            break;
        };

        // A line break inside one block's text — soft (plain newline, what we write) or hard
        // (backslash, which foreign files may use) — is the editor's <br>.
        if ch == '\n' {
            flush(&mut out, &mut plain);
            out.push_str("<br>");
            index += 1;
            continue;
        }

        if ch == '\\' {
            let next = char_at(text, index + 1);
            match next {
                Some('\n') => {
                    flush(&mut out, &mut plain);
                    out.push_str("<br>");
                    index += 2;
                    continue;
                }
                // CommonMark lets ANY ASCII punctuation be backslash-escaped, so unescape all of it.
                Some(next) if is_ascii_punctuation(next) => {
                    plain.push(next);
                    index += 1 + next.len_utf8();
                    continue;
                }
                _ => {
                    plain.push('\\');
                    index += 1;
                    continue;
                }
            }
        }

        // A wiki link is opaque: its brackets are content, not link syntax. It gets a style-only
        // wrapper whose text is still the literal `[[Title]]`.
        if ch == '[' && char_at(text, index + 1) == Some('[') {
            if let Some(end) = find_from(text, index + 2, "]]") {
                let raw = &text[index..end + 2];
                if is_wiki_link(raw) {
                    flush(&mut out, &mut plain);
                    out.push_str("<span class=\"");
                    out.push_str(WIKI_LINK_CLASS);
                    out.push_str("\">");
                    out.push_str(&escape_html(raw));
                    out.push_str("</span>");
                } else {
                    plain.push_str(raw);
                }
                index = end + 2;
                continue;
            }
        }

        // `{red}(text)` / `{bg:red}(text)` — a colour, the one piece of markup this app writes that
        // no other Markdown tool reads.
        if ch == '{' {
            if let Some(colored) = match_color(text, index) {
                flush(&mut out, &mut plain);
                out.push_str("<span class=\"");
                out.push_str(&color_class_for(colored.color));
                out.push_str("\">");
                out.push_str(&parse_inline(colored.inner));
                out.push_str("</span>");
                index = colored.end;
                continue;
            }
        }

        if ch == '`' {
            let mut fence_len = 0;
            while char_at(text, index + fence_len) == Some('`') {
                fence_len += 1;
            }
            let fence = &text[index..index + fence_len];
            if let Some(close) = find_from(text, index + fence_len, fence) {
                flush(&mut out, &mut plain);
                let mut body = &text[index + fence_len..close];
                // CommonMark: one leading AND trailing space is padding (it is what lets a span
                // start or end with a backtick), not content. The writer adds it for exactly that.
                if body.chars().count() > 2 && body.starts_with(' ') && body.ends_with(' ') {
                    body = &body[1..body.len() - 1];
                }
                out.push_str("<code>");
                out.push_str(&escape_html(body));
                out.push_str("</code>");
                index = close + fence.len();
                continue;
            }
        }

        if ch == '<' {
            // Inline HTML the writer emits verbatim (`<u>`, `<br>`).
            if let Some((written, len)) = match_u_or_br(text, index) {
                flush(&mut out, &mut plain);
                out.push_str(written);
                index += len;
                continue;
            }
            // CommonMark autolink: `<https://example.com>` renders as a real link. Restricted to the
            // schemes the app will actually open.
            if let Some((href, len)) = match_autolink(text, index) {
                flush(&mut out, &mut plain);
                let href = escape_html(href);
                out.push_str("<a href=\"");
                out.push_str(&href);
                out.push_str("\" data-autolink=\"\" rel=\"noopener noreferrer\">");
                out.push_str(&href);
                out.push_str("</a>");
                index += len;
                continue;
            }
        }

        if ch == '[' {
            if let Some(link) = match_link(text, index) {
                flush(&mut out, &mut plain);
                out.push_str("<a href=\"");
                out.push_str(&escape_html(link.href));
                out.push('"');
                if let Some(title) = link.title {
                    out.push_str(" title=\"");
                    out.push_str(&escape_html(title));
                    out.push('"');
                }
                out.push_str(" rel=\"noopener noreferrer\">");
                out.push_str(&parse_inline(link.label));
                out.push_str("</a>");
                index = link.end;
                continue;
            }
        }

        if let Some(yfm) = match_yfm_mark(text, index) {
            flush(&mut out, &mut plain);
            out.push('<');
            out.push_str(yfm.tag);
            out.push('>');
            out.push_str(&parse_inline(yfm.inner));
            out.push_str("</");
            out.push_str(yfm.tag);
            out.push('>');
            index = yfm.end;
            continue;
        }

        if matches!(ch, '*' | '~' | '_') {
            if let Some(emphasis) = match_emphasis(text, index) {
                flush(&mut out, &mut plain);
                out.push('<');
                out.push_str(emphasis.tag);
                out.push('>');
                out.push_str(&parse_inline(emphasis.inner));
                out.push_str("</");
                out.push_str(emphasis.tag);
                out.push('>');
                index = emphasis.end;
                continue;
            }
        }

        plain.push(ch);
        index += ch.len_utf8();
    }
    flush(&mut out, &mut plain);
    out
}

/// Match `<u>`, `</u>`, `<br>` or `<br/>` at `start`; returns the html written and its length.
fn match_u_or_br(text: &str, start: usize) -> Option<(&'static str, usize)> {
    if text.as_bytes().get(start) != Some(&b'<') {
        return None;
    }
    let mut index = start + 1;
    let closing = text.as_bytes().get(index) == Some(&b'/');
    if closing {
        index += 1;
    }
    let rest = text[index..].as_bytes();
    let (name, written): (&str, &'static str) =
        if rest.len() >= 2 && rest[..2].eq_ignore_ascii_case(b"br") {
            ("br", "<br>")
        } else if rest
            .first()
            .is_some_and(|byte| byte.eq_ignore_ascii_case(&b'u'))
        {
            ("u", if closing { "</u>" } else { "<u>" })
        } else {
            return None;
        };
    let mut at = index + name.len();
    // `\s*`
    while char_at(text, at).is_some_and(is_js_whitespace) {
        let ch = char_at(text, at)?;
        at += ch.len_utf8();
    }
    if text.as_bytes().get(at) == Some(&b'/') {
        at += 1;
    }
    if text.as_bytes().get(at) != Some(&b'>') {
        return None;
    }
    Some((written, at + 1 - start))
}

/// Match a CommonMark autolink whose scheme is one the app will actually follow, at `start`.
fn match_autolink(text: &str, start: usize) -> Option<(&str, usize)> {
    if text.as_bytes().get(start) != Some(&b'<') {
        return None;
    }
    let rest = &text[start + 1..];
    let scheme_len = ["https:", "http:", "mailto:", "tel:"]
        .iter()
        .find(|scheme| {
            rest.len() >= scheme.len() && rest[..scheme.len()].eq_ignore_ascii_case(scheme)
        })
        .map(|scheme| scheme.len())?;
    let mut index = scheme_len;
    while index < rest.len() {
        match char_at(rest, index) {
            Some('>') => {
                if index == scheme_len {
                    return None;
                }
                return Some((&rest[..index], index + 2));
            }
            Some(ch) if is_js_whitespace(ch) || ch == '<' => return None,
            Some(ch) => index += ch.len_utf8(),
            None => return None,
        }
    }
    None
}

/// A `{token}(text)` colour match.
struct ColorMatch<'a> {
    color: crate::block_model::BlockColor,
    inner: &'a str,
    end: usize,
}

/// Match `{red}(text)` starting at `start` (which must be the `{`).
///
/// Parentheses are counted, not escaped — which is what the colour extension's own reader does, so
/// the two agree on where a wrapper ends. Content holding an unbalanced `)` therefore closes the
/// wrapper early in BOTH, which shifts the colour's extent by a character or two and writes back the
/// same bytes: a visible oddity, never a lost or rewritten word.
fn match_color(text: &str, start: usize) -> Option<ColorMatch<'_>> {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'{') {
        return None;
    }
    let token_start = start + 1;
    let mut index = token_start;
    while index < bytes.len() && (bytes[index].is_ascii_lowercase() || bytes[index] == b':') {
        index += 1;
    }
    if index == token_start
        || bytes.get(index) != Some(&b'}')
        || bytes.get(index + 1) != Some(&b'(')
    {
        return None;
    }
    let color = color_from_token(&text[token_start..index])?;
    let inner_start = index + 2;
    let mut depth = 1usize;
    let mut at = inner_start;
    while at < bytes.len() {
        match bytes[at] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(ColorMatch {
                        color,
                        inner: &text[inner_start..at],
                        end: at + 1,
                    });
                }
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// A `[label](destination "title")` match.
struct LinkMatch<'a> {
    label: &'a str,
    href: &'a str,
    title: Option<&'a str>,
    end: usize,
}

/// Match `[label](destination)` starting at `start` (which must be the `[`).
fn match_link(text: &str, start: usize) -> Option<LinkMatch<'_>> {
    let mut depth: i32 = 0;
    let mut index = start;
    while index < text.len() {
        let Some(current) = char_at(text, index) else {
            break;
        };
        if !is_escaped(text, index) {
            match current {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        index += current.len_utf8();
    }
    if depth != 0 || char_at(text, index + 1) != Some('(') {
        return None;
    }
    let destination = match_destination(text, index + 2)?;
    Some(LinkMatch {
        label: &text[start + 1..index],
        href: destination.href,
        title: destination.title,
        end: destination.end,
    })
}

struct Destination<'a> {
    href: &'a str,
    title: Option<&'a str>,
    end: usize,
}

static QUOTED_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^(\S+)\s+"([^"]*)"$"#).expect("quoted title pattern"));

/// Read a link destination starting just after the `(`, returning the href and the index past `)`.
///
/// Two forms: the `<…>`-wrapped one (which protects whitespace and unbalanced parentheses) and the
/// bare one, which balances nested parens instead of stopping at the first one — what CommonMark does
/// and what makes `…/Foo_(bar)` survive without the wrapper at all.
fn match_destination(text: &str, start: usize) -> Option<Destination<'_>> {
    let mut index = start;
    while char_at(text, index).is_some_and(is_js_whitespace) {
        index += char_at(text, index)?.len_utf8();
    }

    if char_at(text, index) == Some('<') {
        let close = find_from(text, index + 1, ">")?;
        let href = &text[index + 1..close];
        let tail = match_title(text, close + 1)?;
        return Some(Destination {
            href,
            title: tail.title,
            end: tail.end,
        });
    }

    let mut depth: i32 = 0;
    let from = index;
    while index < text.len() {
        let Some(current) = char_at(text, index) else {
            break;
        };
        if is_escaped(text, index) {
            index += current.len_utf8();
            continue;
        }
        match current {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    // The destination may be followed by a TITLE. Splitting it off here is what
                    // keeps `[x](url "Title")` from folding the whole thing into the href.
                    let raw = js_trim(&text[from..index]);
                    if let Some(captures) = QUOTED_TITLE.captures(raw) {
                        let href = captures.get(1)?.as_str();
                        let title = captures.get(2)?.as_str();
                        return Some(Destination {
                            href,
                            title: Some(title),
                            end: index + 1,
                        });
                    }
                    return Some(Destination {
                        href: raw,
                        title: None,
                        end: index + 1,
                    });
                }
                depth -= 1;
            }
            _ => {}
        }
        index += current.len_utf8();
    }
    None
}

/// After a `<…>` destination: optional whitespace, an optional `"title"`, then the closing `)`.
fn match_title(text: &str, start: usize) -> Option<Destination<'_>> {
    let mut index = start;
    while char_at(text, index).is_some_and(is_js_whitespace) {
        index += char_at(text, index)?.len_utf8();
    }
    if char_at(text, index) == Some('"') {
        let close = find_from(text, index + 1, "\"")?;
        let title = &text[index + 1..close];
        let mut after = close + 1;
        while char_at(text, after).is_some_and(is_js_whitespace) {
            after += char_at(text, after)?.len_utf8();
        }
        if char_at(text, after) != Some(')') {
            return None;
        }
        return Some(Destination {
            href: "",
            title: Some(title),
            end: after + 1,
        });
    }
    if char_at(text, index) != Some(')') {
        return None;
    }
    Some(Destination {
        href: "",
        title: None,
        end: index + 1,
    })
}

/// A YFM inline mark (`==mark==`, `++ins++`, `##samp##`, `~sub~`, `^sup^`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct YfmMark<'a> {
    pub tag: &'static str,
    pub inner: &'a str,
    pub end: usize,
}

fn yfm_mark_for(marker: &str) -> Option<&'static str> {
    match marker {
        "==" => Some("mark"),
        "++" => Some("ins"),
        "##" => Some("samp"),
        "~" => Some("sub"),
        "^" => Some("sup"),
        _ => None,
    }
}

/// Match a YFM inline mark at `start`.
///
/// This is the rule `previewInline.ts` registers with markdown-it, exposed as a pure function so the
/// app's own preview renderer can decorate the same shapes — see [`super::preview_inline`].
pub fn match_yfm_mark(text: &str, start: usize) -> Option<YfmMark<'_>> {
    let ch = char_at(text, start)?;
    if !YFM_MARK_CHARS.contains(ch) || is_escaped(text, start) {
        return None;
    }
    let marker = if matches!(ch, '~' | '^') {
        ch.to_string()
    } else {
        format!("{ch}{ch}")
    };
    if !text[start..].starts_with(&marker) {
        return None;
    }
    if char_before(text, start) == Some(ch) && !is_escaped(text, start - 1) {
        return None;
    }
    if char_at(text, start + marker.len()) == Some(ch) {
        return None;
    }
    let from = start + marker.len();
    let Some(first) = char_at(text, from) else {
        return None;
    };
    if is_js_whitespace(first) {
        return None;
    }
    let mut end = from;
    while end < text.len() {
        let Some(current) = char_at(text, end) else {
            break;
        };
        if current == '`' && !is_escaped(text, end) {
            let mut fence_len = 0;
            while char_at(text, end + fence_len) == Some('`') {
                fence_len += 1;
            }
            let fence = &text[end..end + fence_len];
            match find_from(text, end + fence_len, fence) {
                Some(close) => end = close + fence_len,
                None => end += fence_len,
            }
            continue;
        }
        if !text[end..].starts_with(&marker) || is_escaped(text, end) {
            end += current.len_utf8();
            continue;
        }
        if char_before(text, end) == Some(ch) || char_at(text, end + marker.len()) == Some(ch) {
            end += current.len_utf8();
            continue;
        }
        let inner = &text[from..end];
        if inner.chars().next_back().is_some_and(is_js_whitespace) {
            end += current.len_utf8();
            continue;
        }
        if marker.len() == 1 && inner.chars().any(is_js_whitespace) {
            return None;
        }
        if inner.contains('\n') {
            return None;
        }
        return Some(YfmMark {
            tag: yfm_mark_for(&marker)?,
            inner,
            end: end + marker.len(),
        });
    }
    None
}

struct EmphasisMatch<'a> {
    tag: &'static str,
    inner: &'a str,
    end: usize,
}

/// Match `**strong**`, `*em*`, `_em_`, or `~~strike~~` starting at `start`.
fn match_emphasis(text: &str, start: usize) -> Option<EmphasisMatch<'_>> {
    let ch = char_at(text, start)?;
    let double = char_at(text, start + ch.len_utf8()) == Some(ch);
    let marker = if double {
        format!("{ch}{ch}")
    } else {
        ch.to_string()
    };
    if ch == '~' && !double {
        return None; // single ~ is literal
    }
    if ch == '_' && !double {
        // Intra-word underscores are literal (matching the escape policy in escape_markdown_text).
        if char_before(text, start)
            .is_some_and(|before| before.is_ascii_alphanumeric() || before == '_')
        {
            return None;
        }
    }
    let from = start + marker.len();
    let Some(first) = char_at(text, from) else {
        return None;
    };
    if is_js_whitespace(first) {
        return None;
    }
    let mut index = from;
    while index < text.len() {
        let Some(next) = find_from(text, index, &marker) else {
            return None;
        };
        if is_escaped(text, next) {
            index = next + marker.len();
            continue;
        }
        if char_before(text, next).is_some_and(is_js_whitespace) {
            index = next + marker.len();
            continue;
        }
        let mut run = 0;
        while char_at(text, next + run) == Some(ch) {
            run += 1;
        }
        // A closing run longer than this marker is shared with a NESTED span, and which end of it we
        // take decides who gets the surplus. Settle it by asking whether the content would be left
        // holding an unpaired marker:
        //
        //   `**bold *and italic***` — content has one unpaired `*`, so that `*` must close it: the
        //   outer `**` takes the LAST two markers.
        //   `**a***b*` — content `a` is balanced, so the surplus belongs to the span that FOLLOWS:
        //   the `**` takes the FIRST two and leaves a `*` to open the italic.
        let mut unpaired = 0;
        let mut at = from;
        while at < next {
            let Some(candidate) = char_at(text, at) else {
                break;
            };
            if candidate == ch && !is_escaped(text, at) {
                unpaired += 1;
            }
            at += candidate.len_utf8();
        }
        let close_at = if unpaired % 2 == 1 && run > marker.len() {
            next + run - marker.len()
        } else {
            next
        };
        let tag = if ch == '~' {
            "s"
        } else if double {
            "strong"
        } else {
            "em"
        };
        return Some(EmphasisMatch {
            tag,
            inner: &text[from..close_at],
            end: close_at + marker.len(),
        });
    }
    None
}

static BR_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>").expect("br tag"));
static ANY_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").expect("tag pattern"));
static CLOSE_WRAPPER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</(?:div|p)>").expect("wrapper pattern"));

/// Plain text of a block's inner HTML — for titles, previews, and table-free comparisons.
pub fn inline_html_to_text(html: &str) -> String {
    let without_breaks = BR_TAG.replace_all(html, " ");
    let without_tags = ANY_TAG.replace_all(&without_breaks, "");
    decode_entities(&without_tags)
}

/// Plain text of a block's inner HTML, preserving line structure — for CODE blocks, whose content is
/// literal text spread over real lines.
///
/// [`inline_html_to_text`] flattens a `<br>` to a space, which is right for a title or a preview and
/// catastrophic here: `Turn into ▸ Code` copies a paragraph's html verbatim, `<br>`s included, so
/// serializing through the flattening version collapsed a multi-line snippet onto one line and
/// autosaved it that way.
pub fn inline_html_to_code_text(html: &str) -> String {
    let with_breaks = BR_TAG.replace_all(html, "\n");
    let with_wrappers = CLOSE_WRAPPER.replace_all(&with_breaks, "\n");
    let without_tags = ANY_TAG.replace_all(&with_wrappers, "");
    let decoded = decode_entities(&without_tags);
    match decoded.strip_suffix('\n') {
        Some(stripped) => stripped.to_string(),
        None => decoded,
    }
}

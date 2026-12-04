//! Inline HTML ↔ styled runs.
//!
//! The original stores a block's content as the inner HTML of a contentEditable, restricted to a
//! small allowlist (see `gn_core::markdown`'s UI-facing report): `<strong>/<b>`, `<em>/<i>`,
//! `<s>/<strike>/<del>`, `<mark>`, `<ins>`, `<sub>`, `<sup>`, `<samp>`, `<u>`, `<code>`,
//! `<a href …>` (with `data-autolink` for the `<url>` spelling), `<span class="wiki-link">`,
//! `<span class="gn-color gn-color--red">`, `<br>`, and HTML entities.
//!
//! This module parses that vocabulary into [`InlineDoc`]: a flat list of styled runs plus the plain
//! text they spell. The editor edits the plain text and re-serialises; the preview and the block
//! editor both shape the runs into gpui text. Unknown tags are dropped while keeping their text,
//! exactly like the original editor's sanitizer.

use gpui::{FontStyle, FontWeight, Hsla, SharedString, TextRun, UnderlineStyle, px};

use crate::theme::NoteColor;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkKind {
    /// An ordinary link; `href` is the destination.
    Url(String),
    /// `[[Title]]` / `[[Title|alias]]`; the text is the literal bracket spelling.
    Wiki,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub mark: bool,
    pub sup: bool,
    pub sub: bool,
    pub samp: bool,
    pub color: Option<NoteColor>,
    pub bg_color: Option<NoteColor>,
    pub link: Option<LinkKind>,
}

impl Marks {
    pub fn is_plain(&self) -> bool {
        *self == Marks::default()
    }

    /// Whether `other` is this mark set plus at most one new mark — the editor's inline-mark toggle
    /// checks whether a selection is entirely `other` (and splits runs accordingly).
    pub fn difference(&self) -> u8 {
        let mut count = 0;
        for on in [
            self.bold,
            self.italic,
            self.underline,
            self.strike,
            self.code,
            self.mark,
            self.sup,
            self.sub,
            self.samp,
        ] {
            if on {
                count += 1;
            }
        }
        count
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub marks: Marks,
}

/// A parsed inline HTML fragment: styled runs plus their concatenated plain text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InlineDoc {
    pub runs: Vec<Run>,
}

impl InlineDoc {
    /// The plain text the runs spell.
    pub fn text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.runs.iter().all(|run| run.text.is_empty())
    }

    /// The byte offset in [`InlineDoc::text`] where `run_index` starts.
    pub fn run_start(&self, run_index: usize) -> usize {
        self.runs[..run_index]
            .iter()
            .map(|run| run.text.len())
            .sum()
    }

    /// The mark set at a plain-text byte offset (the run covering it, or the preceding run).
    pub fn marks_at(&self, offset: usize) -> Marks {
        let mut start = 0;
        for run in &self.runs {
            let end = start + run.text.len();
            if offset < end {
                return run.marks.clone();
            }
            if offset == end {
                return run.marks.clone();
            }
            start = end;
        }
        self.runs
            .last()
            .map(|run| run.marks.clone())
            .unwrap_or_default()
    }

    /// Apply a text edit: replace the byte range `[edit_start, edit_end)` of the plain text with
    /// `inserted`, keeping every run's marks and splitting runs at the edit boundaries. Inserted
    /// text inherits the marks at the edit point (the run to the left, else the run to the right).
    pub fn apply_edit(&mut self, edit_start: usize, edit_end: usize, inserted: &str) {
        let edit_start = edit_start.min(edit_end);
        let edit_end = edit_end.max(edit_start);
        let inserted_marks = if edit_start == 0 && edit_end == 0 {
            self.runs
                .first()
                .map(|r| r.marks.clone())
                .unwrap_or_default()
        } else {
            self.marks_at(edit_start)
        };

        let mut out: Vec<Run> = Vec::new();
        let mut offset = 0usize;
        let mut inserted_once = false;
        for run in &self.runs {
            let start = offset;
            let end = offset + run.text.len();
            offset = end;

            // The portion of this run before the replaced range (or the whole run if after it).
            let mut segments: Vec<(usize, usize)> = Vec::new();
            if start < edit_start {
                segments.push((start, end.min(edit_start)));
            }
            if end > edit_end || (end == edit_end && start >= edit_end) {
                segments.push((start.max(edit_end), end));
            }
            for (seg_start, seg_end) in segments {
                if seg_start >= seg_end {
                    continue;
                }
                if !inserted_once && seg_start >= edit_start {
                    if !inserted.is_empty() {
                        out.push(Run {
                            text: inserted.to_string(),
                            marks: inserted_marks.clone(),
                        });
                    }
                    inserted_once = true;
                }
                out.push(Run {
                    text: run.text[seg_start - start..seg_end - start].to_string(),
                    marks: run.marks.clone(),
                });
            }
        }
        if !inserted_once && !inserted.is_empty() {
            out.push(Run {
                text: inserted.to_string(),
                marks: inserted_marks,
            });
        }
        out.retain(|run| !run.text.is_empty());
        self.runs = coalesce(out);
    }

    /// Set one mark across a plain-text byte range (splitting runs as needed).
    pub fn set_mark(&mut self, range: std::ops::Range<usize>, apply: impl Fn(&mut Marks)) {
        let mut out: Vec<Run> = Vec::new();
        let mut offset = 0usize;
        for run in &self.runs {
            let start = offset;
            let end = offset + run.text.len();
            offset = end;
            if end <= range.start || start >= range.end {
                out.push(run.clone());
                continue;
            }
            let head_len = range.start.saturating_sub(start).min(run.text.len());
            let tail_start = range.end.saturating_sub(start).min(run.text.len());
            if head_len > 0 {
                out.push(Run {
                    text: run.text[..head_len].to_string(),
                    marks: run.marks.clone(),
                });
            }
            let mut marks = run.marks.clone();
            apply(&mut marks);
            out.push(Run {
                text: run.text[head_len..tail_start].to_string(),
                marks,
            });
            if tail_start < run.text.len() {
                out.push(Run {
                    text: run.text[tail_start..].to_string(),
                    marks: run.marks.clone(),
                });
            }
        }
        out.retain(|run| !run.text.is_empty());
        self.runs = coalesce(out);
    }

    /// Serialise back to the inline HTML vocabulary the block model stores.
    pub fn to_html(&self) -> String {
        let mut out = String::new();
        for run in &self.runs {
            serialize_run(run, &mut out);
        }
        out
    }

    /// Parse inline HTML into runs.
    pub fn parse(html: &str) -> Self {
        let tokens = tokenize(html);
        let mut runs: Vec<Run> = Vec::new();
        let mut current = Marks::default();
        for token in tokens {
            match token {
                Token::Open(tag) => apply_open_tag(&mut current, &tag),
                Token::Close(tag) => apply_close_tag(&mut current, &tag),
                Token::Br => runs.push(Run {
                    text: " ".to_string(),
                    marks: current.clone(),
                }),
                Token::Text(text) => {
                    if !text.is_empty() {
                        runs.push(Run {
                            text,
                            marks: current.clone(),
                        });
                    }
                }
            }
        }
        Self {
            runs: coalesce(runs),
        }
    }
}

fn coalesce(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.marks == run.marks => last.text.push_str(&run.text),
            _ => out.push(run),
        }
    }
    out
}

/// A simple HTML tokenizer for the inline vocabulary.
enum Token {
    Open(String),
    Close(String),
    Br,
    Text(String),
}

fn tokenize(html: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let bytes = html.as_bytes();
    let mut index = 0usize;
    let mut text_start = 0usize;
    let flush_text = |tokens: &mut Vec<Token>, text: &str| {
        if !text.is_empty() {
            tokens.push(Token::Text(decode_entities(text)));
        }
    };
    while index < bytes.len() {
        if bytes[index] == b'<' {
            flush_text(&mut tokens, &html[text_start..index]);
            let Some(close) = html[index..].find('>') else {
                // Unterminated tag: treat the rest as text.
                break;
            };
            let inner = &html[index + 1..index + close];
            index += close + 1;
            text_start = index;
            if let Some(tag_name) = inner.strip_prefix('/') {
                tokens.push(Token::Close(tag_name.trim().to_lowercase()));
            } else if inner.starts_with('!') {
                // Comments/doctype: ignore.
            } else if inner.trim().eq_ignore_ascii_case("br")
                || inner.trim().eq_ignore_ascii_case("br/")
            {
                tokens.push(Token::Br);
            } else {
                tokens.push(Token::Open(inner.to_string()));
            }
        } else {
            index += 1;
        }
    }
    flush_text(&mut tokens, &html[text_start.min(html.len())..]);
    tokens
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.find(';') else {
            out.push_str(rest);
            return out;
        };
        let entity = &rest[1..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            _ => {
                if let Some(hex) = entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = entity.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        match decoded {
            Some(ch) => out.push(ch),
            None => out.push_str(&rest[..=semi]),
        }
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
    out
}

fn apply_open_tag(marks: &mut Marks, tag: &str) {
    let name = tag
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_end_matches('/')
        .to_lowercase();
    match name.as_str() {
        "strong" | "b" => marks.bold = true,
        "em" | "i" => marks.italic = true,
        "u" => marks.underline = true,
        "s" | "strike" | "del" => marks.strike = true,
        "code" => marks.code = true,
        "mark" => marks.mark = true,
        "ins" => marks.underline = true,
        "sup" => marks.sup = true,
        "sub" => marks.sub = true,
        "samp" => marks.samp = true,
        "a" => {
            let href = attr(tag, "href").unwrap_or_default();
            marks.link = Some(LinkKind::Url(href));
        }
        "span" => {
            let class = attr(tag, "class").unwrap_or_default();
            if class.split_whitespace().any(|c| c == "wiki-link") {
                marks.link = Some(LinkKind::Wiki);
            }
            for part in class.split_whitespace() {
                if let Some(token) = part.strip_prefix("gn-color--") {
                    if let Some(color) = NoteColor::ALL
                        .into_iter()
                        .find(|c| c.key() == token.trim_end_matches("_background"))
                    {
                        if token.ends_with("_background") {
                            marks.bg_color = Some(color);
                        } else {
                            marks.color = Some(color);
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

fn apply_close_tag(marks: &mut Marks, tag: &str) {
    match tag {
        "strong" | "b" => marks.bold = false,
        "em" | "i" => marks.italic = false,
        "u" | "ins" => marks.underline = false,
        "s" | "strike" | "del" => marks.strike = false,
        "code" => marks.code = false,
        "mark" => marks.mark = false,
        "sup" => marks.sup = false,
        "sub" => marks.sub = false,
        "samp" => marks.samp = false,
        "a" => marks.link = None,
        "span" => {
            marks.link = None;
            marks.color = None;
            marks.bg_color = None;
        }
        _ => {}
    }
}

/// Extract an attribute value from a raw tag body (`a href="…" title="…"`).
fn attr(tag: &str, name: &str) -> Option<String> {
    let key = format!("{name}=");
    let start = tag.find(&key)? + key.len();
    let rest = tag[start..].trim_start();
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        let end = rest[1..].find(quote)?;
        Some(rest[1..1 + end].to_string())
    } else {
        let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
        Some(rest[..end].to_string())
    }
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn serialize_run(run: &Run, out: &mut String) {
    let m = &run.marks;
    let mut closers: Vec<&'static str> = Vec::new();
    if m.bold {
        out.push_str("<strong>");
        closers.push("</strong>");
    }
    if m.italic {
        out.push_str("<em>");
        closers.push("</em>");
    }
    if m.strike {
        out.push_str("<s>");
        closers.push("</s>");
    }
    if m.underline {
        out.push_str("<u>");
        closers.push("</u>");
    }
    if m.code {
        out.push_str("<code>");
        closers.push("</code>");
    } else {
        if m.mark {
            out.push_str("<mark>");
            closers.push("</mark>");
        }
        if m.sup {
            out.push_str("<sup>");
            closers.push("</sup>");
        }
        if m.sub {
            out.push_str("<sub>");
            closers.push("</sub>");
        }
        if m.samp {
            out.push_str("<samp>");
            closers.push("</samp>");
        }
        if m.color.is_some() || m.bg_color.is_some() {
            let mut class = String::from("class=\"gn-color");
            if let Some(color) = m.color {
                class.push_str(&format!(" gn-color--{}", color.key()));
            }
            if let Some(color) = m.bg_color {
                class.push_str(&format!(" gn-color--{}_background", color.key()));
            }
            class.push('"');
            out.push_str(&format!("<span {class}>"));
            closers.push("</span>");
        }
        match &m.link {
            Some(LinkKind::Wiki) => {
                out.push_str("<span class=\"wiki-link\">");
                closers.push("</span>");
            }
            Some(LinkKind::Url(href)) => {
                out.push_str(&format!("<a href=\"{}\">", escape_html(href)));
                closers.push("</a>");
            }
            None => {}
        }
    }
    out.push_str(&escape_html(&run.text));
    for closer in closers.into_iter().rev() {
        out.push_str(closer);
    }
}

/// The visual style a run paints with, resolved against the app theme. The caller turns this into
/// gpui `TextRun`s at its base size (so one inline doc can render in the editor and the preview).
#[derive(Clone, Debug, PartialEq)]
pub struct RunStyle {
    pub color: Hsla,
    pub background: Option<Hsla>,
    pub underline: bool,
    pub strike: bool,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub sup: bool,
    pub sub: bool,
    pub samp: bool,
    pub link: bool,
}

/// Resolve a run's marks into concrete colours for one theme.
pub fn resolve_style(run: &Run, theme: &crate::theme::Theme) -> RunStyle {
    let mut style = RunStyle {
        color: theme.text_1,
        background: None,
        underline: run.marks.underline,
        strike: run.marks.strike,
        bold: run.marks.bold,
        italic: run.marks.italic,
        code: run.marks.code,
        sup: run.marks.sup,
        sub: run.marks.sub,
        samp: run.marks.samp,
        link: run.marks.link.is_some(),
    };
    if run.marks.mark {
        style.background = Some(theme.accent_soft_strong);
    }
    if let Some(color) = run.marks.color {
        let index = NoteColor::ALL.iter().position(|c| *c == color).unwrap_or(0);
        style.color = theme.note_colors[index];
    }
    if let Some(color) = run.marks.bg_color {
        let index = NoteColor::ALL.iter().position(|c| *c == color).unwrap_or(0);
        style.background = Some(theme.note_color_bgs[index]);
    }
    if run.marks.link.is_some() {
        style.color = theme.link;
        style.underline = true;
    }
    style
}

/// Turn an inline doc into gpui text runs for `shape_line`/`shape_text`, at the given family/size.
/// Returns the plain text and the runs (each run's `len` in bytes).
#[allow(dead_code)] // kept for callers that still use the plain-run helper.
pub fn text_runs(
    doc: &InlineDoc,
    theme: &crate::theme::Theme,
    family: &SharedString,
    _font_size: f32,
    base_color: Hsla,
) -> (SharedString, Vec<TextRun>) {
    let text = doc.text();
    let mut runs = Vec::new();
    for run in &doc.runs {
        let style = resolve_style(run, theme);
        let mut font = gpui::font(family.clone());
        if style.bold {
            font.weight = FontWeight::BOLD;
        }
        if style.italic {
            font.style = FontStyle::Italic;
        }
        let underline = style.underline.then(|| UnderlineStyle {
            color: Some(style.color),
            thickness: px(1.0),
            wavy: false,
        });
        runs.push(TextRun {
            len: run.text.len(),
            font,
            color: if style.color.a > 0.0 {
                style.color
            } else {
                base_color
            },
            background_color: style.background,
            underline,
            strikethrough: style.strike.then(|| gpui::StrikethroughStyle {
                color: Some(style.color),
                thickness: px(1.0),
            }),
            letter_spacing: None,
        });
    }
    (SharedString::from(text), runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_editor_vocabulary() {
        let doc = InlineDoc::parse(
            "plain <strong>bold</strong> <em>it</em> <s>gone</s> <u>u</u> \
             <code>a&amp;b</code> <mark>hi</mark> <sup>2</sup>",
        );
        assert_eq!(doc.text(), "plain bold it gone u a&b hi 2");
        let bold = doc.runs.iter().find(|r| r.marks.bold).unwrap();
        assert_eq!(bold.text, "bold");
        let code = doc.runs.iter().find(|r| r.marks.code).unwrap();
        assert_eq!(code.text, "a&b");
    }

    #[test]
    fn round_trips_html_through_the_model() {
        let html = "Hello <strong>world</strong> and <code>x &lt; y</code> \
                    <span class=\"wiki-link\">[[Note|alias]]</span> \
                    <span class=\"gn-color gn-color--red\">red</span> \
                    <a href=\"https://example.com\">link</a><br>end";
        let doc = InlineDoc::parse(html);
        let again = InlineDoc::parse(&doc.to_html());
        assert_eq!(doc, again);
        assert_eq!(
            doc.text(),
            "Hello world and x < y [[Note|alias]] red link end"
        );
    }

    #[test]
    fn edits_keep_marks_at_the_edit_point() {
        let mut doc = InlineDoc::parse("ab<strong>cd</strong>ef");
        // Inserting at the START of the bold run types plain text (like contentEditable).
        doc.apply_edit(2, 2, "XY");
        assert_eq!(doc.text(), "abXYcdef");
        let bold: String = doc
            .runs
            .iter()
            .filter(|r| r.marks.bold)
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(bold, "cd");
        // Inserting at the END of the bold run inherits its marks.
        let mut doc2 = InlineDoc::parse("ab<strong>cd</strong>ef");
        doc2.apply_edit(4, 4, "XY");
        assert_eq!(doc2.text(), "abcdXYef");
        let bold: String = doc2
            .runs
            .iter()
            .filter(|r| r.marks.bold)
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(bold, "cdXY");
        // Delete across the boundary.
        doc.apply_edit(1, 5, "");
        assert_eq!(doc.text(), "adef");
    }

    #[test]
    fn set_mark_splits_runs() {
        let mut doc = InlineDoc::parse("hello world");
        doc.set_mark(6..11, |m| m.bold = true);
        assert_eq!(doc.text(), "hello world");
        assert!(doc.runs.iter().any(|r| r.text == "world" && r.marks.bold));
    }

    #[test]
    fn auto_links_and_data_attributes() {
        let doc = InlineDoc::parse(
            "<a href=\"https://x.y\" data-autolink=\"\" rel=\"noopener noreferrer\">https://x.y</a>",
        );
        assert_eq!(doc.text(), "https://x.y");
        assert_eq!(
            doc.runs[0].marks.link,
            Some(LinkKind::Url("https://x.y".into()))
        );
    }
}

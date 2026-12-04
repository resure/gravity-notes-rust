//! Syntax highlighting — the original's two highlighters, ported without their engines.
//!
//! The original gets its colours from two third-party systems, and this module reproduces both
//! palettes so the native surfaces paint the same tokens:
//!
//! * **Fenced code** (read-only preview + block-editor code blocks): highlight.js, loaded through
//!   `blockEditor/codeHighlight.ts` (editor) and `@diplodoc/transform` (preview), coloured by YFM's
//!   `.hljs-*` CSS. The token palette is YFM's light highlight.js theme; the app remaps the public
//!   `--yfm-color-hljs-*` variables in dark mode (`index.css`), and the app's own `editor.css`
//!   `::highlight(gn-hl-*)` rules paint the editor with the same variables. [`CodePalette`] holds
//!   the resolved values; every colour here is the **measured computed style** of a live token in
//!   the original dev build (light and dark, one span per hljs class), not a guess from the CSS.
//! * **Raw Markdown source mode**: `@codemirror/lang-markdown` + the app's `markdownStyle`
//!   (`SourceEditor.tsx`). [`SourceSyntax`] carries the Sol-derived colours the theme maps
//!   (`--text-1/2/3`, `--link`) plus YFM's code tokens the theme mostly reuses, and
//!   [`markdown_line_spans`] detects the Markdown spans the Lezer markdown grammar tags. The
//!   `#`/`**`/`` ` ``/`[` delimiters are `processingInstruction` → `--text-3`; heading/strong are
//!   bold `--text-1`; emphasis italic; strikethrough struck; inline code `hljs-deletion`; links
//!   `--link`; blockquotes `--text-2`.
//!
//! Both highlighters are hand-written tokenizers here — no tree-sitter, no highlight.js grammar
//! port. They cover the languages the app's picker offers and the demo/reference notes use:
//! JSON, JavaScript/TypeScript, Rust, Python, SQL, HTML/XML, CSS, Bash and Markdown; anything else
//! is one plain run (what highlight.js does for an unregistered language).
//!
//! # Painting contract
//!
//! [`code_runs`] (preview), [`block_editor_code_runs`] and [`source_code_runs`] return
//! [`CodeRun`]s whose ranges **partition the text exactly**: they are contiguous, start at 0, end
//! at `text.len()` and never overlap, so a caller can map them straight onto gpui [`TextRun`]s
//! (gpui shapes runs sequentially and drops any tail not covered by a run). Adjacent runs with the
//! same style are coalesced. Callers keep their own geometry; nothing here measures text.
//!
//! Source-mode Markdown is a per-line state machine: [`MarkdownState`] carries the fenced-code
//! state from line to line, so the source editor can tokenize only the lines it paints.

use std::ops::Range;

use gpui::{FontWeight, Hsla, rgb};

use crate::theme::{Accent, Theme, ThemeMode};

/// `#rrggbb` → [`Hsla`] (the highlight.js palette is stated in hex by the original CSS).
fn hex(value: u32) -> Hsla {
    Hsla::from(rgb(value))
}

/// A style span in the original's highlight.js/YFM palette, resolved for one theme mode.
///
/// The values are the browser's computed `color` for a token span in the original dev build
/// (`/tmp/web-syn/*.json`, one entry per `hljs-*` class). The dark column is the app's remap in
/// `index.css`; `comment` and `meta-string` are deliberately not remapped there and keep their
/// light values in both themes, exactly like the reference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CodePalette {
    pub dark: bool,
    /// Text with no highlight class: `#444` light / `--text-1` dark (`.hljs`/`.hljs-subst`).
    pub base: Hsla,
    /// `.hljs-comment` — `#888888` in both themes.
    pub comment: Hsla,
    /// `.hljs-string` family (strings, numbers, types, deletion, selector id/class, template tag).
    pub string: Hsla,
    /// `.hljs-title` / `.hljs-section` (function and class names) — bold in the preview.
    pub section: Hsla,
    /// `.hljs-variable` family (variables, symbols, regexp, links, selector pseudo).
    pub pseudo: Hsla,
    /// `.hljs-literal` (`true` / `false` / `null`).
    pub literal: Hsla,
    /// `.hljs-built_in` family (built-ins, bullets, inline code, additions).
    pub addition: Hsla,
    /// `.hljs-meta` (decorators, HTML `<!doctype>`).
    pub meta: Hsla,
    /// `.hljs-meta-string`.
    pub meta_string: Hsla,
    /// `.hljs-subst` (template substitutions): `#444` light, `--text-1` dark.
    pub subst: Hsla,
}

impl CodePalette {
    /// The preview's palette: YFM's highlight.js theme as the app remaps it.
    pub fn from_theme(theme: &Theme) -> Self {
        match theme.mode {
            ThemeMode::Light => Self {
                dark: false,
                base: hex(0x444444),
                comment: hex(0x888888),
                string: hex(0x880000),
                section: hex(0x880000),
                pseudo: hex(0xbc6060),
                literal: hex(0x78a960),
                addition: hex(0x397300),
                meta: hex(0x1f7199),
                meta_string: hex(0x4d99bf),
                subst: hex(0x444444),
            },
            ThemeMode::Dark => Self {
                dark: true,
                base: theme.text_1,
                comment: hex(0x888888),
                string: hex(0xe06c75),
                section: hex(0xe5c07b),
                pseudo: hex(0x56b6c2),
                literal: hex(0xd19a66),
                addition: hex(0x61afef),
                meta: hex(0xc678dd),
                meta_string: hex(0x4d99bf),
                subst: theme.text_1,
            },
        }
    }

    /// The palette for a surface that only knows its body ink (the block editor's
    /// [`BlockEditorOptions`](crate::ui::block_editor::BlockEditorOptions) has no `Theme`): the
    /// light/dark split is recovered from the ink's lightness, which is `--text-1` in both themes.
    pub fn detect(text_1: Hsla) -> Self {
        let dark = text_1.l > 0.5;
        match dark {
            false => Self {
                dark,
                base: hex(0x444444),
                comment: hex(0x888888),
                string: hex(0x880000),
                section: hex(0x880000),
                pseudo: hex(0xbc6060),
                literal: hex(0x78a960),
                addition: hex(0x397300),
                meta: hex(0x1f7199),
                meta_string: hex(0x4d99bf),
                subst: hex(0x444444),
            },
            true => Self {
                dark,
                base: text_1,
                comment: hex(0x888888),
                string: hex(0xe06c75),
                section: hex(0xe5c07b),
                pseudo: hex(0x56b6c2),
                literal: hex(0xd19a66),
                addition: hex(0x61afef),
                meta: hex(0xc678dd),
                meta_string: hex(0x4d99bf),
                subst: text_1,
            },
        }
    }
}

/// The source surface's palette: the app's CodeMirror `markdownStyle` (`SourceEditor.tsx`).
///
/// Unlike [`CodePalette`], these colours are Sol tokens wherever the theme uses one: the CodeMirror
/// theme reads `var(--text-1)`, `var(--text-2)`, `var(--text-3)` and `var(--link)`; the rest are
/// the YFM code tokens the theme reuses for embedded fenced-code highlighting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceSyntax {
    pub dark: bool,
    /// `--text-1`: body ink, headings, strong text, keyword ink.
    pub text_1: Hsla,
    /// `--text-2`: blockquote content.
    pub text_2: Hsla,
    /// `--text-3`: Markdown delimiters, list markers, fenced-code markers.
    pub text_3: Hsla,
    /// `--link`: links, wiki links and their URLs.
    pub link: Hsla,
    /// `hljs-deletion` (`#880000` light / `#e06c75` dark): inline code, and code strings/numbers/
    /// types in an embedded fence.
    pub deletion: Hsla,
    /// `hljs-section` (`#880000` light / `#e5c07b` dark): function/class/definition names in code.
    pub section: Hsla,
    /// `hljs-literal`: `true` / `false` / `null` in an embedded fence.
    pub literal: Hsla,
    /// `hljs-addition` (`#397300` / `#61afef`): built-in function names.
    pub addition: Hsla,
    /// `hljs-meta` (`#1f7199` / `#c678dd`): annotations, HTML attribute names.
    pub meta: Hsla,
    /// `hljs-comment` — `#888888` in both themes.
    pub comment: Hsla,
}

impl SourceSyntax {
    /// The source surface's palette from the resolved theme.
    pub fn from_theme(theme: &Theme) -> Self {
        let dark = theme.is_dark();
        let (deletion, section, literal, addition, meta) = if dark {
            (
                hex(0xe06c75),
                hex(0xe5c07b),
                hex(0xd19a66),
                hex(0x61afef),
                hex(0xc678dd),
            )
        } else {
            (
                hex(0x880000),
                hex(0x880000),
                hex(0x78a960),
                hex(0x397300),
                hex(0x1f7199),
            )
        };
        Self {
            dark,
            text_1: theme.text_1,
            text_2: theme.text_2,
            text_3: theme.text_3,
            link: theme.link,
            deletion,
            section,
            literal,
            addition,
            meta,
            comment: hex(0x888888),
        }
    }

    /// Recover the palette from the two colours a [`SourceEditorTheme`]
    /// (crate::editor::source_editor::SourceEditorTheme) carries: the body ink (mode) and the
    /// selection wash, whose RGB is `--gn-accent-rgb` — the accent swatch the theme was built with.
    /// The app constructs the source editor inside `app.rs` and only hands it those colours, so the
    /// editor reconstructs the theme instead of the app growing a second styling path.
    pub fn detect(text_1: Hsla, selection: Hsla) -> Self {
        let mode = if text_1.l > 0.5 {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        let wash = selection.to_rgb();
        let detected = Accent::ALL.into_iter().find(|accent| {
            let swatch = accent.swatch();
            (swatch.r - wash.r).abs() < 0.006
                && (swatch.g - wash.g).abs() < 0.006
                && (swatch.b - wash.b).abs() < 0.006
        });
        Self::from_theme(&Theme::new(mode, detected.unwrap_or(Accent::Amber)))
    }
}

// ── Code runs ─────────────────────────────────────────────────────────────────────────────────

/// One styled slice of code, in byte offsets. Callers build gpui `TextRun`s from these.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeRun {
    pub range: Range<usize>,
    pub color: Hsla,
    /// The preview's highlight.js theme bolds keywords, names/attributes and titles; the editor's
    /// CSS Custom Highlight API cannot change font weight, so the block editor ignores this.
    pub bold: bool,
}

/// Tokenize fenced code for the read-only preview (YFM's highlight.js palette).
///
/// `language` is the fence's info string (`None`/unknown ⇒ one plain run). The returned runs
/// partition `text` exactly.
pub fn code_runs(language: Option<&str>, text: &str, theme: &Theme) -> Vec<CodeRun> {
    let palette = CodePalette::from_theme(theme);
    let tokens = tokenize(language, text);
    tokens
        .into_iter()
        .map(|token| {
            let (color, bold) = preview_style(token.kind, &palette);
            CodeRun {
                range: token.range,
                color,
                bold,
            }
        })
        .collect()
}

/// Tokenize fenced code for the block editor's `contentEditable` code block.
///
/// The original colours this surface with the CSS Custom Highlight API (`GN_HL_GROUPS` in
/// `codeHighlight.ts`), which can only set a colour — never a weight — and only for the classes in
/// its `GROUPS` table; every other class keeps the block's own ink. That is reproduced here: kinds
/// outside the group table fall back to `base` (the block's resolved colour) and nothing is bold.
/// `text_1` is the editor's `--text-1`, used to recover the light/dark palette.
pub fn block_editor_code_runs(
    language: Option<&str>,
    text: &str,
    text_1: Hsla,
    base: Hsla,
) -> Vec<CodeRun> {
    let palette = CodePalette::detect(text_1);
    let tokens = tokenize(language, text);
    tokens
        .into_iter()
        .map(|token| CodeRun {
            range: token.range,
            color: editor_style(token.kind, &palette).unwrap_or(base),
            bold: false,
        })
        .collect()
}

/// Tokenize one line of fenced-code content for the source surface (CodeMirror's embedded-language
/// highlighting in `markdown({codeLanguages: languages})`). Runs partition `text` exactly.
pub fn source_code_runs(language: &str, text: &str, syntax: &SourceSyntax) -> Vec<CodeRun> {
    let tokens = tokenize(Some(language), text);
    tokens
        .into_iter()
        .map(|token| {
            let (color, bold) = source_style(token.kind, syntax);
            CodeRun {
                range: token.range,
                color,
                bold,
            }
        })
        .collect()
}

/// The preview's `.hljs-*` class → colour/weight rules (YFM's `base.css` token rules).
fn preview_style(kind: TokenKind, palette: &CodePalette) -> (Hsla, bool) {
    use TokenKind::*;
    match kind {
        Comment => (palette.comment, false),
        // `.hljs-type, .hljs-string, .hljs-number, .hljs-selector-id, .hljs-selector-class,
        //  .hljs-quote, .hljs-template-tag, .hljs-deletion { color: …deletion }`.
        String | Number | Type | Deletion | SelectorId | SelectorClass | TemplateTag | Quote => {
            (palette.string, false)
        }
        // `.hljs-title, .hljs-section { color: …section; font-weight: 700 }`.
        Title | Function | Class | Section => (palette.section, true),
        // `.hljs-regexp, .hljs-symbol, .hljs-variable, .hljs-template-variable, .hljs-link,
        //  .hljs-selector-attr, .hljs-selector-pseudo { color: …pseudo }`.
        Variable | Symbol | Regexp | TemplateVariable | Link | SelectorAttr | SelectorPseudo => {
            (palette.pseudo, false)
        }
        Literal => (palette.literal, false),
        // `.hljs-built_in, .hljs-bullet, .hljs-code, .hljs-addition { color: …addition }`.
        Builtin | Bullet | Code | Addition => (palette.addition, false),
        Meta => (palette.meta, false),
        MetaString => (palette.meta_string, false),
        // `.hljs-keyword, .hljs-attribute, .hljs-selector-tag, .hljs-meta-keyword, .hljs-doctag,
        //  .hljs-name { font-weight: 700 }` (no colour of their own: they keep `.hljs`'s).
        Keyword | Attribute | SelectorTag | MetaKeyword | Doctag | Name => (palette.base, true),
        Subst => (palette.subst, false),
        // `.hljs-strong { font-weight: 700 }` (hljs markdown); `.hljs-emphasis` is italic, which a
        // [`CodeRun`] cannot express — it keeps the base ink and weight.
        Strong => (palette.base, true),
        // Plain text, punctuation, operators, params, tag chrome, HTML attribute names and this
        // module's minor kinds: `.hljs`'s own ink, no weight change.
        _ => (palette.base, false),
    }
}

/// `codeHighlight.ts`'s `GROUPS` table: hljs class → CSS custom-highlight group. The values are
/// `None` when the class is not in the table (the text keeps the block's ink).
fn editor_style(kind: TokenKind, palette: &CodePalette) -> Option<Hsla> {
    use TokenKind::*;
    match kind {
        Comment => Some(palette.comment),
        String | Number | Type | Deletion | SelectorId | SelectorClass | TemplateTag | Quote => {
            Some(palette.string)
        }
        Title | Function | Class | Section => Some(palette.section),
        Variable | Symbol | Regexp | TemplateVariable | Link | SelectorAttr | SelectorPseudo => {
            Some(palette.pseudo)
        }
        Literal => Some(palette.literal),
        Builtin | Bullet | Code | Addition => Some(palette.addition),
        Meta => Some(palette.meta),
        Subst => Some(palette.subst),
        // `keyword`, `attribute`, `selector-tag`, `meta-keyword`, `doctag`, `name`, `meta-string`,
        // punctuation/operators/params and the tag chrome are absent from GROUPS on purpose.
        _ => None,
    }
}

/// The app's CodeMirror `markdownStyle` applied to embedded fenced-code tokens (`SourceEditor.tsx`).
fn source_style(kind: TokenKind, syntax: &SourceSyntax) -> (Hsla, bool) {
    use TokenKind::*;
    match kind {
        Comment => (syntax.comment, false),
        String | Number | Type | Regexp | Deletion | Symbol | Name | Variable => {
            (syntax.deletion, false)
        }
        Title | Function | Class | Section | Definition | SelectorClass | SelectorId
        | SelectorTag => (syntax.section, false),
        Keyword | MetaKeyword | Doctag => (syntax.text_1, true),
        Literal => (syntax.literal, false),
        Builtin | Addition => (syntax.addition, false),
        Attr => (syntax.meta, false),
        Key | Property => (syntax.text_1, false),
        Link | WikiLink => (syntax.link, false),
        // Everything else keeps the editor's body ink and no decoration.
        _ => (syntax.text_1, false),
    }
}

// ── Source-mode Markdown ─────────────────────────────────────────────────────────────────────

/// One styled span on a source-mode Markdown line (byte offsets relative to the line).
#[derive(Clone, Debug, PartialEq)]
pub struct MarkdownSpan {
    pub range: Range<usize>,
    /// `None` keeps the editor's body ink.
    pub color: Option<Hsla>,
    pub weight: Option<FontWeight>,
    pub italic: bool,
    pub strikethrough: bool,
}

impl MarkdownSpan {
    fn new(range: Range<usize>) -> Self {
        Self {
            range,
            color: None,
            weight: None,
            italic: false,
            strikethrough: false,
        }
    }

    fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = Some(weight);
        self
    }

    fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    fn strikethrough(mut self) -> Self {
        self.strikethrough = true;
        self
    }
}

/// An open fenced code block, carried from line to line by [`MarkdownState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fence {
    /// The fence character (`` ` `` or `~`).
    pub marker: char,
    /// How many of them opened the block.
    pub length: usize,
    /// The info string (`rust`, `json`, …), lower-cased and trimmed to the first word.
    pub language: Option<String>,
}

impl Fence {
    /// Whether `line` closes this fence: up to three spaces, the same character, at least as many
    /// of them as opened it, then only whitespace.
    pub fn closes(&self, line: &str) -> bool {
        let trimmed = line.trim_start_matches(' ');
        if line.len() - trimmed.len() > 3 {
            return false;
        }
        let run = trimmed.chars().take_while(|ch| *ch == self.marker).count();
        if run < self.length || run < 3 {
            return false;
        }
        trimmed[run * self.marker.len_utf8()..].trim().is_empty()
    }
}

/// The source-mode Markdown tokenizer's cross-line state (the open fence, if any).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkdownState {
    pub fence: Option<Fence>,
}

/// Parse the fenced-code opener at the start of `line`, if there is one.
///
/// CommonMark: up to three spaces of indent, then three or more backticks or tildes; a backtick
/// fence's info string may not contain a backtick. The info string is only recognised after
/// whitespace (` ```rust `), matching the markdown grammar.
pub fn fence_open(line: &str) -> Option<(Range<usize>, Fence)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let marker = rest.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let run = rest.chars().take_while(|ch| *ch == marker).count();
    if run < 3 {
        return None;
    }
    let info = rest[run..].trim();
    if marker == '`' && info.contains('`') {
        return None;
    }
    let language = info
        .split_whitespace()
        .next()
        .filter(|word| !word.is_empty())
        .map(|word| word.to_ascii_lowercase());
    Some((
        indent..indent + run,
        Fence {
            marker,
            length: run,
            language,
        },
    ))
}

/// Whether `line` is a YFM callout opener/fence (`:::tip`, `:::warning`, `:::`).
///
/// The original's CodeMirror grammar does not know the YFM extension, so callout lines render as
/// plain text there; the native source surface marks them as block markers (`--text-3`) so the
/// app's own first-class block reads as one. That is a deliberate, documented deviation.
fn callout_marker(line: &str) -> Option<Range<usize>> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    if !rest.starts_with(":::") {
        return None;
    }
    Some(indent..line.len())
}

/// Tokenize one logical line of a Markdown note for the raw source surface.
///
/// The returned spans are relative to `line`. Block-level constructs are emitted first (heading
/// weight, blockquote ink), then their delimiter markers and inline spans, mirroring the Lezer
/// tags: `.running` text keeps `--text-1`, delimiters are `processingInstruction` → `--text-3`,
/// and the nesting of the app's theme gives each construct its weight/style.
///
/// When the line is inside a fenced code block the Markdown grammar is not parsed at all: the
/// embedded-language highlighter (or nothing, for an unknown info string) runs instead and the
/// fence's info string keeps the body ink.
pub fn markdown_line_spans(
    line: &str,
    state: &mut MarkdownState,
    syntax: &SourceSyntax,
) -> Vec<MarkdownSpan> {
    if let Some(fence) = state.fence.clone() {
        if fence.closes(line) {
            let mut spans = Vec::new();
            if let Some((range, _)) = fence_open(line) {
                spans.push(MarkdownSpan::new(range).color(syntax.text_3));
            }
            state.fence = None;
            return spans;
        }
        if fence
            .language
            .as_deref()
            .is_some_and(|language| language == "markdown" || language == "md")
        {
            return markdown_inline_spans(line, 0, syntax, false);
        }
        let language = fence.language.clone().unwrap_or_default();
        if language.is_empty() {
            return Vec::new();
        }
        return source_code_runs(&language, line, syntax)
            .into_iter()
            .map(|run| {
                let mut span = MarkdownSpan::new(run.range).color(run.color);
                if run.bold {
                    span = span.weight(FontWeight::BOLD);
                }
                span
            })
            .collect();
    }

    if let Some((marker, fence)) = fence_open(line) {
        let spans = vec![MarkdownSpan::new(marker).color(syntax.text_3)];
        state.fence = Some(fence);
        return spans;
    }

    if let Some(range) = callout_marker(line) {
        return vec![MarkdownSpan::new(range).color(syntax.text_3)];
    }

    markdown_inline_spans(line, 0, syntax, false)
}

/// Block prefixes + inline Markdown spans for `line[from..]`.
fn markdown_inline_spans(
    line: &str,
    from: usize,
    syntax: &SourceSyntax,
    in_code_fence: bool,
) -> Vec<MarkdownSpan> {
    let mut spans: Vec<MarkdownSpan> = Vec::new();
    let indent = line.len() - line.trim_start_matches(' ').len();
    let body_start = indent.min(line.len());

    // Headings: `# Heading` … `###### Heading`. The `#` run is `text_3`; the text is bold `text_1`
    // (the heading tag also bolds the marker, as the CodeMirror tag nesting does).
    if !in_code_fence {
        if let Some((marker_end, heading_end)) = heading(line) {
            spans.push(
                MarkdownSpan::new(body_start..heading_end)
                    .color(syntax.text_1)
                    .weight(FontWeight::BOLD),
            );
            spans.push(MarkdownSpan::new(indent..marker_end).color(syntax.text_3));
            if marker_end < heading_end {
                spans.extend(inline_spans(line, marker_end, heading_end, syntax));
            }
            return spans;
        }
        // Setext underlines (`===`/`---`) and horizontal rules are `contentSeparator` → text_3.
        if let Some(range) = horizontal_rule(line) {
            return vec![MarkdownSpan::new(range).color(syntax.text_3)];
        }
        // Blockquotes: every `>` marker is a `QuoteMark`, the content keeps `--text-2`.
        if let Some((markers, content_start)) = quote_markers(line) {
            for marker in markers {
                spans.push(MarkdownSpan::new(marker).color(syntax.text_3));
            }
            if content_start < line.len() {
                spans.push(MarkdownSpan::new(content_start..line.len()).color(syntax.text_2));
                spans.extend(inline_spans(line, content_start, line.len(), syntax));
            }
            return spans;
        }
        // List bullets / numbers are `ListMark` (`processingInstruction`).
        if let Some((marker, content_start)) = list_marker(line) {
            spans.push(MarkdownSpan::new(marker).color(syntax.text_3));
            if content_start < line.len() {
                spans.extend(inline_spans(line, content_start, line.len(), syntax));
            }
            return spans;
        }
    }
    let start = from.max(body_start).min(line.len());
    spans.extend(inline_spans(line, start, line.len(), syntax));
    spans
}

/// `# …` heading: returns `(marker_end, line_len)` when `line` opens an ATX heading.
fn heading(line: &str) -> Option<(usize, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let hashes = rest.chars().take_while(|ch| *ch == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let after = &rest[hashes..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    Some((indent + hashes, line.len()))
}

/// `---`, `***`, `___` (3+) at the start of the line: `contentSeparator` → `text_3`.
fn horizontal_rule(line: &str) -> Option<Range<usize>> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let marker = rest.chars().next()?;
    if !matches!(marker, '-' | '*' | '_') {
        return None;
    }
    let stripped: String = rest
        .chars()
        .filter(|ch| *ch != ' ' && *ch != '\t')
        .collect();
    if stripped.len() >= 3 && stripped.chars().all(|ch| ch == marker) {
        Some(indent..line.len())
    } else {
        None
    }
}

/// Blockquote prefix: `( {0,3}> ?)+`. Returns `(marker ranges including trailing space,
/// content start)`.
fn quote_markers(line: &str) -> Option<(Vec<Range<usize>>, usize)> {
    let mut markers = Vec::new();
    let mut position = 0;
    loop {
        let rest = &line[position..];
        let indent = rest.len() - rest.trim_start_matches(' ').len();
        if indent > 3 {
            break;
        }
        let absolute = position + indent;
        if !line[absolute..].starts_with('>') {
            break;
        }
        markers.push(absolute..absolute + 1);
        position = absolute + 1;
    }
    if markers.is_empty() {
        None
    } else {
        Some((markers, position))
    }
}

/// A list marker (`-`, `*`, `+`, `1.`, `1)`) plus the spaces after it.
fn list_marker(line: &str) -> Option<(Range<usize>, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = &line[indent..];
    let mut end = indent;
    let mut chars = rest.char_indices();
    match chars.next()? {
        (_, ch @ ('-' | '*' | '+')) => end += ch.len_utf8(),
        (_, ch) if ch.is_ascii_digit() => {
            let mut digits = 1;
            for (index, next) in chars {
                if next.is_ascii_digit() && digits < 9 {
                    digits += 1;
                    continue;
                }
                if matches!(next, '.' | ')') {
                    end = indent + index + 1;
                }
                break;
            }
            if end == indent {
                return None;
            }
        }
        _ => return None,
    }
    let after = &line[end..];
    if !after.starts_with(' ') && !after.starts_with('\t') {
        return None;
    }
    let spaces = after.len() - after.trim_start_matches([' ', '\t']).len();
    Some((indent..end, end + spaces))
}

/// Inline Markdown spans in `line[from..to]`: emphasis, strong, strikethrough, inline code,
/// links and wiki links. Delimiters are `text_3`; the content carries the construct's style.
fn inline_spans(line: &str, from: usize, to: usize, syntax: &SourceSyntax) -> Vec<MarkdownSpan> {
    let mut spans = Vec::new();
    let mut index = from;
    while index < to {
        let ch = match line[index..].chars().next() {
            Some(ch) => ch,
            None => break,
        };
        let next = index + ch.len_utf8();
        // Backslash escape: the escaped character is literal text (`tags.escape`, unstyled here).
        if ch == '\\' {
            if next < to {
                index = next + line[next..].chars().next().map_or(0, |ch| ch.len_utf8());
            } else {
                index = next;
            }
            continue;
        }
        // Wiki links `[[Target]]` / `[[Target|alias]]`: the outer brackets and the text are links;
        // the inner pair is Markdown link punctuation (`text_3`), exactly what the reference shows.
        if ch == '[' && line[next..].starts_with('[') {
            if let Some(close) = line[next + 1..to].find("]]") {
                let close = next + 1 + close;
                if !line[next + 1..close].contains(['[', ']', '\n']) {
                    spans.push(MarkdownSpan::new(index..next).color(syntax.link));
                    spans.push(MarkdownSpan::new(next..next + 1).color(syntax.text_3));
                    if next + 1 < close {
                        spans.push(MarkdownSpan::new(next + 1..close).color(syntax.link));
                    }
                    spans.push(MarkdownSpan::new(close..close + 1).color(syntax.text_3));
                    spans.push(MarkdownSpan::new(close + 1..close + 2).color(syntax.link));
                    index = close + 2;
                    continue;
                }
            }
        }
        // Inline code: a backtick run closed by a run of the same length.
        if ch == '`' {
            let run = line[index..to].chars().take_while(|ch| *ch == '`').count();
            let content_start = index + run;
            let mut search = content_start;
            let mut close = None;
            while let Some(offset) = line[search..to].find('`') {
                let at = search + offset;
                let close_run = line[at..to].chars().take_while(|ch| *ch == '`').count();
                if close_run == run {
                    close = Some(at);
                    break;
                }
                search = at + close_run;
            }
            if let Some(close) = close {
                spans.push(MarkdownSpan::new(index..content_start).color(syntax.text_3));
                if content_start < close {
                    spans.push(MarkdownSpan::new(content_start..close).color(syntax.deletion));
                }
                spans.push(MarkdownSpan::new(close..close + run).color(syntax.text_3));
                index = close + run;
                continue;
            }
            index = content_start;
            continue;
        }
        // Links `[text](url)`.
        if ch == '[' {
            if let Some(end) = link_at(line, index, to) {
                let (text_range, url_range, marker_ranges, end) = end;
                for marker in marker_ranges {
                    spans.push(MarkdownSpan::new(marker).color(syntax.text_3));
                }
                if let Some(text_range) = text_range {
                    spans.push(MarkdownSpan::new(text_range.clone()).color(syntax.link));
                    // Inline marks inside the link text keep their weight on top of link ink.
                    for span in inline_spans(line, text_range.start, text_range.end, syntax) {
                        if span.color.is_none() {
                            spans.push(span);
                        }
                    }
                }
                if let Some(url_range) = url_range {
                    spans.push(MarkdownSpan::new(url_range).color(syntax.link));
                }
                index = end;
                continue;
            }
        }
        // Strong `**…**` / `__…__`.
        if let Some((marker_len, content, close)) = delimited(line, index, to, "**", "__") {
            let after = index + marker_len;
            spans.push(
                MarkdownSpan::new(index..after)
                    .color(syntax.text_3)
                    .weight(FontWeight::BOLD),
            );
            if content.start < content.end {
                spans.push(MarkdownSpan::new(content.clone()).weight(FontWeight::BOLD));
                for span in inline_spans(line, content.start, content.end, syntax) {
                    spans.push(span);
                }
            }
            spans.push(
                MarkdownSpan::new(close..close + marker_len)
                    .color(syntax.text_3)
                    .weight(FontWeight::BOLD),
            );
            index = close + marker_len;
            continue;
        }
        // Strikethrough `~~…~~`.
        if line[index..to].starts_with("~~") {
            if let Some(offset) = line[index + 2..to].find("~~") {
                let close = index + 2 + offset;
                spans.push(
                    MarkdownSpan::new(index..index + 2)
                        .color(syntax.text_3)
                        .strikethrough(),
                );
                if index + 2 < close {
                    spans.push(MarkdownSpan::new(index + 2..close).strikethrough());
                    for span in inline_spans(line, index + 2, close, syntax) {
                        spans.push(span);
                    }
                }
                spans.push(
                    MarkdownSpan::new(close..close + 2)
                        .color(syntax.text_3)
                        .strikethrough(),
                );
                index = close + 2;
                continue;
            }
        }
        // Emphasis `*…*` / `_…_` (single delimiters; the runs above already took doubles).
        if let Some((marker_len, content, close)) = delimited(line, index, to, "*", "_") {
            let after = index + marker_len;
            spans.push(
                MarkdownSpan::new(index..after)
                    .color(syntax.text_3)
                    .italic(),
            );
            if content.start < content.end {
                spans.push(MarkdownSpan::new(content.clone()).italic());
                for span in inline_spans(line, content.start, content.end, syntax) {
                    spans.push(span);
                }
            }
            spans.push(
                MarkdownSpan::new(close..close + marker_len)
                    .color(syntax.text_3)
                    .italic(),
            );
            index = close + marker_len;
            continue;
        }
        // Autolinks / bare URLs keep the link ink (`tags.url`).
        if (ch == 'h' || ch == 'H')
            && (line[index..].starts_with("http://") || line[index..].starts_with("https://"))
        {
            let end = line[index..to]
                .find(|ch: char| ch.is_whitespace() || matches!(ch, ')' | '>' | ',' | ';'))
                .map_or(to, |offset| index + offset);
            spans.push(MarkdownSpan::new(index..end).color(syntax.link));
            index = end;
            continue;
        }
        index = next;
    }
    spans
}

/// A `[text](url)` link at `start`: returns `(text range, url range, marker ranges, end)`.
#[allow(clippy::type_complexity)]
fn link_at(
    line: &str,
    start: usize,
    to: usize,
) -> Option<(
    Option<Range<usize>>,
    Option<Range<usize>>,
    Vec<Range<usize>>,
    usize,
)> {
    let close_text = start + 1 + line[start + 1..to].find(']')?;
    if !line[close_text + 1..to].starts_with('(') {
        return None;
    }
    let close_url = close_text + 2 + line[close_text + 2..to].find(')')?;
    let url = close_text + 2..close_url;
    let mut markers = vec![
        start..start + 1,
        close_text..close_text + 1,
        close_text + 1..close_text + 2,
        close_url..close_url + 1,
    ];
    markers.retain(|range| range.start < range.end);
    let text = start + 1..close_text;
    Some((
        (text.start < text.end).then_some(text),
        (url.start < url.end).then_some(url),
        markers,
        close_url + 1,
    ))
}

/// A pair of equal delimiters starting at `start` (`**`/`__` or `*`/`_`).
fn delimited(
    line: &str,
    start: usize,
    to: usize,
    first: &str,
    second: &str,
) -> Option<(usize, Range<usize>, usize)> {
    let rest = &line[start..to];
    let (marker, marker_len) = if rest.starts_with(first) {
        (first, first.len())
    } else if rest.starts_with(second) {
        (second, second.len())
    } else {
        return None;
    };
    // A lone `*` inside a word (`snake_case`, `a * b`) is not emphasis; the closing delimiter must
    // not be preceded by whitespace and the opener must not be followed by whitespace.
    let content_start = start + marker_len;
    if content_start >= to {
        return None;
    }
    if line[content_start..]
        .chars()
        .next()
        .is_some_and(char::is_whitespace)
    {
        return None;
    }
    let mut search = content_start;
    while let Some(offset) = line[search..to].find(marker) {
        let at = search + offset;
        if at == content_start {
            search = at + marker_len;
            continue;
        }
        let content = content_start..at;
        if line[..at].chars().last().is_some_and(char::is_whitespace) {
            search = at + marker_len;
            continue;
        }
        if at + marker_len > to {
            return None;
        }
        return Some((marker_len, content, at));
    }
    None
}

// ── Fenced-code tokenizer ────────────────────────────────────────────────────────────────────

/// A language the hand-written tokenizer understands (aliases are folded in [`Language::parse`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Json,
    JavaScript,
    TypeScript,
    Rust,
    Python,
    Sql,
    Html,
    Css,
    Bash,
    Markdown,
}

impl Language {
    /// `json`, `js`, `ts`, `rust`, `py`, `sql`, `html`/`xml`, `css`, `bash`/`sh`, `markdown` plus
    /// highlight.js aliases.
    pub fn parse(language: &str) -> Option<Self> {
        let language = language.trim().to_ascii_lowercase();
        let language = language
            .split(|ch: char| ch.is_whitespace() || ch == '{' || ch == '}')
            .next()
            .unwrap_or("");
        Some(match language {
            "json" | "jsonc" => Self::Json,
            "js" | "javascript" | "jsx" | "mjs" | "cjs" => Self::JavaScript,
            "ts" | "typescript" | "tsx" | "mts" | "cts" => Self::TypeScript,
            "rust" | "rs" => Self::Rust,
            "python" | "py" | "gyp" => Self::Python,
            "sql" | "pgsql" | "plsql" => Self::Sql,
            "html" | "xml" | "xhtml" | "svg" | "htm" | "vue" => Self::Html,
            "css" | "scss" | "less" => Self::Css,
            "bash" | "sh" | "shell" | "zsh" | "console" => Self::Bash,
            "markdown" | "md" | "mdx" => Self::Markdown,
            _ => return None,
        })
    }
}

/// One highlight.js class (or the small set of extra classes the CodeMirror markdown theme needs).
#[allow(dead_code)]
// `Params`, `Tag`, `Class`… are part of the palette mapping even when a
// language's scanner folds them into a neighbouring token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    /// No class: the surface's own ink.
    Plain,
    Comment,
    Punctuation,
    Operator,
    Params,
    Tag,
    // Keyword family — bold in the preview.
    Keyword,
    Attribute,
    SelectorTag,
    MetaKeyword,
    Doctag,
    Name,
    // String family.
    String,
    Number,
    Type,
    Deletion,
    SelectorId,
    SelectorClass,
    TemplateTag,
    Quote,
    // Title family.
    Title,
    Function,
    Class,
    Section,
    // Variable family.
    Variable,
    Symbol,
    Regexp,
    TemplateVariable,
    Link,
    SelectorAttr,
    SelectorPseudo,
    // Literals, built-ins, meta.
    Literal,
    Builtin,
    Bullet,
    Code,
    Addition,
    Meta,
    MetaString,
    Subst,
    // This module's extras (CodeMirror's markdown grammar / small disambiguations).
    /// An identifier bound by `let`/`const`/`var`/`def`/parameters — `definition(variableName)` in
    /// CodeMirror, plain text in highlight.js.
    Definition,
    /// A Rust macro name (`println!`) — `built_in` in highlight.js, untagged in CodeMirror's Rust.
    Macro,
    /// A CSS property name (`color:`) — `hljs-attribute` (bold) in the preview, `attributeName` in
    /// CodeMirror.
    Property,
    /// An HTML attribute name — `hljs-attr` in the preview, `attributeName` in CodeMirror.
    Attr,
    /// A JSON object key — `hljs-attr` in the preview, untagged (body ink) in CodeMirror's JSON.
    Key,
    /// A wiki link (only produced by the markdown-fence scanner).
    WikiLink,
    Emphasis,
    Strong,
}

/// One tokenised slice: a byte range and its highlight.js-ish class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub range: Range<usize>,
    pub kind: TokenKind,
}

/// Tokenize fenced code for `language`. Unknown languages yield one [`TokenKind::Plain`] run; the
/// returned tokens partition `text` exactly.
pub fn tokenize(language: Option<&str>, text: &str) -> Vec<Token> {
    if text.is_empty() {
        return Vec::new();
    }
    let Some(language) = language.and_then(Language::parse) else {
        return vec![Token {
            range: 0..text.len(),
            kind: TokenKind::Plain,
        }];
    };
    let mut lexer = Lexer::new(text);
    match language {
        Language::Json => lexer.json(),
        Language::JavaScript => lexer.javascript(false),
        Language::TypeScript => lexer.javascript(true),
        Language::Rust => lexer.rust(),
        Language::Python => lexer.python(),
        Language::Sql => lexer.sql(),
        Language::Html => lexer.html(),
        Language::Css => lexer.css(),
        Language::Bash => lexer.bash(),
        Language::Markdown => lexer.markdown(),
    }
    lexer.finish()
}

struct Lexer<'a> {
    text: &'a str,
    position: usize,
    tokens: Vec<Token>,
}

impl<'a> Lexer<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            position: 0,
            tokens: Vec::new(),
        }
    }

    fn len(&self) -> usize {
        self.text.len()
    }

    fn rest(&self) -> &'a str {
        let text = self.text;
        &text[self.position.min(text.len())..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.rest()
            .get(offset..)
            .and_then(|rest| rest.chars().next())
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn bump(&mut self) {
        if let Some(ch) = self.peek() {
            self.position += ch.len_utf8();
        }
    }

    fn bump_by(&mut self, bytes: usize) {
        self.position = (self.position + bytes).min(self.len());
    }

    /// Append `start..end` as `kind` (empty ranges are dropped).
    fn emit(&mut self, start: usize, end: usize, kind: TokenKind) {
        let start = start.min(self.len());
        let end = end.max(start).min(self.len());
        if end > start {
            self.tokens.push(Token {
                range: start..end,
                kind,
            });
        }
    }

    /// Consume through `end` and append it as `kind`.
    fn take(&mut self, end: usize, kind: TokenKind) {
        let start = self.position;
        let end = end.max(start).min(self.len());
        if end > start {
            self.tokens.push(Token {
                range: start..end,
                kind,
            });
            self.position = end;
        }
    }

    fn bump_char(&mut self, kind: TokenKind) {
        let start = self.position;
        self.bump();
        self.emit(start, self.position, kind);
    }

    fn is_ident_start(ch: char) -> bool {
        ch.is_alphabetic() || ch == '_' || ch == '$'
    }

    fn is_ident_continue(ch: char) -> bool {
        ch.is_alphanumeric() || ch == '_' || ch == '$'
    }

    /// Consume an identifier; returns its start and text.
    fn word(&mut self) -> (usize, &'a str) {
        let start = self.position;
        while let Some(ch) = self.peek() {
            if !Self::is_ident_continue(ch) {
                break;
            }
            self.bump();
        }
        (start, &self.text[start..self.position])
    }

    /// The last Identifier-ish word before `offset` in the source (used to classify `fn name`).
    fn previous_word(&self, offset: usize) -> Option<&'a str> {
        let before = self.text[..offset].trim_end();
        let start = before
            .rfind(|ch: char| !Self::is_ident_continue(ch))
            .map_or(0, |index| index + 1);
        let word = &before[start..];
        (!word.is_empty()).then_some(word)
    }

    fn skip_space(&mut self) -> bool {
        let start = self.position;
        while let Some(ch) = self.peek() {
            if !ch.is_whitespace() {
                break;
            }
            self.bump();
        }
        self.position > start
    }

    /// A number: digits (with `_`), an optional fraction/exponent, then language suffixes
    /// (`7u32`, `10n`, `2.0f64`).
    fn number(&mut self) {
        let start = self.position;
        let bytes = self.text.as_bytes();
        let mut index = self.position;
        if bytes[index] == b'0'
            && index + 1 < bytes.len()
            && matches!(bytes[index + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O')
        {
            index += 2;
            while index < bytes.len() && (bytes[index].is_ascii_hexdigit() || bytes[index] == b'_')
            {
                index += 1;
            }
        } else {
            while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'_') {
                index += 1;
            }
            if index + 1 < bytes.len() && bytes[index] == b'.' && bytes[index + 1].is_ascii_digit()
            {
                index += 1;
                while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'_')
                {
                    index += 1;
                }
            }
            if index < bytes.len() && matches!(bytes[index], b'e' | b'E') {
                let mut lookahead = index + 1;
                if lookahead < bytes.len() && matches!(bytes[lookahead], b'+' | b'-') {
                    lookahead += 1;
                }
                if lookahead < bytes.len() && bytes[lookahead].is_ascii_digit() {
                    index = lookahead;
                    while index < bytes.len() && bytes[index].is_ascii_digit() {
                        index += 1;
                    }
                }
            }
        }
        // Numeric suffixes: `u32`, `i64`, `usize`, `f64`, `n`, `L`, `d`, `j` …
        while index < bytes.len() && (bytes[index].is_ascii_alphabetic() || bytes[index] == b'_') {
            index += 1;
        }
        self.position = start;
        self.take(index, TokenKind::Number);
    }

    /// Scan a quoted string (single-line unless `multiline`). Escaped characters never terminate it.
    fn scan_quoted(&self, start: usize, quote: char, multiline: bool) -> usize {
        let bytes = self.text.as_bytes();
        let mut index = start + quote.len_utf8();
        while index < bytes.len() {
            let byte = bytes[index];
            if byte == b'\\' {
                index += 1;
                if index < self.len() {
                    index += self.text[index..]
                        .chars()
                        .next()
                        .map_or(1, |ch| ch.len_utf8());
                }
                continue;
            }
            if byte == b'\n' && !multiline {
                return index;
            }
            if byte == quote as u8 {
                return index + 1;
            }
            index += self.text[index..]
                .chars()
                .next()
                .map_or(1, |ch| ch.len_utf8());
        }
        self.len()
    }

    /// Consume a quoted string as `kind`.
    fn string(&mut self, quote: char, kind: TokenKind) {
        let start = self.position;
        let end = self.scan_quoted(start, quote, false);
        self.position = start;
        self.take(end, kind);
    }

    fn line_comment(&mut self) {
        let end = self
            .rest()
            .find('\n')
            .map_or(self.len(), |offset| self.position + offset);
        self.take(end, TokenKind::Comment);
    }

    fn block_comment(&mut self, close: &str) {
        let mut index = self.position;
        while index < self.len() {
            if self.text[index..].starts_with(close) {
                self.take(index + close.len(), TokenKind::Comment);
                return;
            }
            index += self.text[index..]
                .chars()
                .next()
                .map_or(1, |ch| ch.len_utf8());
        }
        self.take(self.len(), TokenKind::Comment);
    }

    /// Run `classify` for an identifier: consume it and tag it with the returned kind.
    fn classified_word<F>(&mut self, classify: F)
    where
        F: FnOnce(&Lexer<'a>, &'a str, usize) -> TokenKind,
    {
        let start = self.position;
        let (_, word) = self.word();
        let kind = classify(self, word, start);
        self.emit(start, self.position, kind);
    }

    // ── JSON ────────────────────────────────────────────────────────────────────────────────

    fn json(&mut self) {
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            match ch {
                '{' | '}' | '[' | ']' | ',' | ':' => self.bump_char(TokenKind::Punctuation),
                '"' => {
                    let start = self.position;
                    let end = self.scan_quoted(start, '"', false);
                    // A string followed by `:` is an object key (`hljs-attr` in highlight.js).
                    let mut lookahead = end;
                    while lookahead < self.len()
                        && self.text.as_bytes()[lookahead].is_ascii_whitespace()
                    {
                        lookahead += 1;
                    }
                    let kind = if self.text[lookahead..].starts_with(':') {
                        TokenKind::Key
                    } else {
                        TokenKind::String
                    };
                    self.position = start;
                    self.take(end, kind);
                }
                't' | 'f' | 'n' => {
                    let start = self.position;
                    let (_, word) = self.word();
                    let kind = if matches!(word, "true" | "false" | "null") {
                        TokenKind::Literal
                    } else {
                        TokenKind::Plain
                    };
                    self.emit(start, self.position, kind);
                }
                '-' | '0'..='9' => {
                    if ch == '-' {
                        self.bump();
                    }
                    self.number();
                }
                _ => self.bump(),
            }
        }
    }

    // ── JavaScript / TypeScript ────────────────────────────────────────────────────────────

    fn javascript(&mut self, typescript: bool) {
        const KEYWORDS: &[&str] = &[
            "const",
            "let",
            "var",
            "function",
            "return",
            "if",
            "else",
            "for",
            "while",
            "do",
            "switch",
            "case",
            "break",
            "continue",
            "new",
            "class",
            "extends",
            "import",
            "export",
            "default",
            "from",
            "as",
            "typeof",
            "instanceof",
            "in",
            "of",
            "this",
            "super",
            "throw",
            "try",
            "catch",
            "finally",
            "delete",
            "void",
            "yield",
            "await",
            "async",
            "static",
            "get",
            "set",
            "with",
            "debugger",
        ];
        const TS_KEYWORDS: &[&str] = &[
            "interface",
            "type",
            "enum",
            "implements",
            "readonly",
            "public",
            "private",
            "protected",
            "declare",
            "namespace",
            "abstract",
            "keyof",
            "infer",
            "is",
            "asserts",
            "satisfies",
            "override",
            "module",
            "require",
            "string",
            "number",
            "boolean",
            "any",
            "unknown",
            "never",
            "object",
            "symbol",
            "bigint",
        ];
        const LITERALS: &[&str] = &["true", "false", "null", "undefined", "NaN", "Infinity"];
        const BUILTINS: &[&str] = &[
            "console",
            "Math",
            "JSON",
            "Object",
            "Array",
            "String",
            "Number",
            "Boolean",
            "Promise",
            "Map",
            "Set",
            "Date",
            "Error",
            "RegExp",
            "Symbol",
            "BigInt",
            "parseInt",
            "parseFloat",
            "isNaN",
            "setTimeout",
            "setInterval",
            "window",
            "document",
            "globalThis",
        ];
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if self.starts_with("//") {
                self.line_comment();
            } else if self.starts_with("/*") {
                self.block_comment("*/");
            } else if matches!(ch, '"' | '\'') {
                self.string(ch, TokenKind::String);
            } else if ch == '`' {
                self.template_string();
            } else if ch.is_ascii_digit()
                || (ch == '.' && self.peek_at(1).is_some_and(|next| next.is_ascii_digit()))
            {
                self.number();
            } else if Self::is_ident_start(ch) {
                self.classified_word(|lexer, word, start| {
                    match lexer.previous_word(start) {
                        Some("function") | Some("class") => return TokenKind::Title,
                        Some("const") | Some("let") | Some("var") => return TokenKind::Definition,
                        _ => {}
                    }
                    if LITERALS.contains(&word) {
                        TokenKind::Literal
                    } else if KEYWORDS.contains(&word)
                        || (typescript && TS_KEYWORDS.contains(&word))
                    {
                        TokenKind::Keyword
                    } else if BUILTINS.contains(&word) {
                        TokenKind::Builtin
                    } else {
                        TokenKind::Plain
                    }
                });
            } else if matches!(
                ch,
                '{' | '}' | '(' | ')' | '[' | ']' | ';' | ',' | '.' | ':'
            ) {
                self.bump_char(TokenKind::Punctuation);
            } else {
                self.bump_char(TokenKind::Operator);
            }
        }
    }

    /// A JS template string: literal chunks are strings, `${…}` substitutions are `hljs-subst`.
    fn template_string(&mut self) {
        let start = self.position;
        let mut index = start + 1;
        let mut chunk = start;
        while index < self.len() {
            let ch = self.text[index..].chars().next().unwrap();
            if ch == '\\' {
                index += 1;
                if index < self.len() {
                    index += self.text[index..]
                        .chars()
                        .next()
                        .map_or(1, |c| c.len_utf8());
                }
                continue;
            }
            if ch == '`' {
                index += 1;
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if ch == '$' && self.text[index..].starts_with("${") {
                self.emit(chunk, index, TokenKind::String);
                let mut depth = 0usize;
                let mut scan = index;
                while scan < self.len() {
                    let next = self.text[scan..].chars().next().unwrap();
                    match next {
                        '{' => depth += 1,
                        '}' => {
                            depth -= 1;
                            if depth == 0 {
                                scan += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    scan += next.len_utf8();
                }
                self.emit(index, scan, TokenKind::Subst);
                index = scan;
                chunk = scan;
                continue;
            }
            index += ch.len_utf8();
        }
        self.emit(chunk, self.len(), TokenKind::String);
        self.position = self.len();
    }

    // ── Rust ────────────────────────────────────────────────────────────────────────────────

    fn rust(&mut self) {
        const KEYWORDS: &[&str] = &[
            "fn",
            "let",
            "mut",
            "const",
            "static",
            "struct",
            "enum",
            "impl",
            "trait",
            "for",
            "while",
            "loop",
            "if",
            "else",
            "match",
            "return",
            "break",
            "continue",
            "use",
            "mod",
            "pub",
            "crate",
            "super",
            "self",
            "Self",
            "where",
            "as",
            "in",
            "ref",
            "move",
            "dyn",
            "async",
            "await",
            "unsafe",
            "extern",
            "type",
            "box",
            "yield",
            "macro_rules",
        ];
        const LITERALS: &[&str] = &["true", "false"];
        const TYPES: &[&str] = &[
            "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
            "f32", "f64", "bool", "char", "str",
        ];
        const BUILTINS: &[&str] = &[
            "String",
            "Vec",
            "Option",
            "Result",
            "Box",
            "Rc",
            "Arc",
            "Cell",
            "RefCell",
            "HashMap",
            "HashSet",
            "BTreeMap",
            "Some",
            "None",
            "Ok",
            "Err",
            "Default",
            "Clone",
            "Copy",
            "Iterator",
            "IntoIterator",
        ];
        const MACROS: &[&str] = &[
            "println",
            "print",
            "eprintln",
            "eprint",
            "format",
            "vec",
            "panic",
            "assert",
            "assert_eq",
            "assert_ne",
            "debug_assert",
            "write",
            "writeln",
            "matches",
            "todo",
            "unimplemented",
            "unreachable",
            "include_str",
            "include_bytes",
            "concat",
            "stringify",
            "cfg",
        ];
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if self.starts_with("//") {
                self.line_comment();
            } else if self.starts_with("/*") {
                self.block_comment("*/");
            } else if ch == 'r' && (self.peek_at(1) == Some('"') || self.peek_at(1) == Some('#')) {
                // Raw string `r"…"` / `r#"…"#`.
                let hashes = self.rest()[1..].chars().take_while(|c| *c == '#').count();
                let quote_at = self.position + 1 + hashes;
                if self.text[quote_at..].starts_with('"') {
                    let terminator = format!("\"{}", "#".repeat(hashes));
                    let body = quote_at + 1;
                    let end = self.text[body..]
                        .find(&terminator)
                        .map_or(self.len(), |offset| body + offset + terminator.len());
                    self.take(end, TokenKind::String);
                } else {
                    self.bump_char(TokenKind::Plain);
                }
            } else if ch == '"' {
                self.string('"', TokenKind::String);
            } else if ch == '\'' {
                // A lifetime (`'a`) is plain; a char literal (`'a'`) is a string token.
                let char_literal = self.peek_at(1).is_some() && self.peek_at(2) == Some('\'');
                if char_literal {
                    self.string('\'', TokenKind::String);
                } else {
                    self.bump_char(TokenKind::Plain);
                }
            } else if ch.is_ascii_digit() {
                self.number();
            } else if Self::is_ident_start(ch) {
                let is_macro = MACROS
                    .iter()
                    .any(|mac| self.rest().starts_with(&format!("{mac}!")));
                if is_macro {
                    let start = self.position;
                    self.word();
                    self.bump();
                    self.emit(start, self.position, TokenKind::Macro);
                    continue;
                }
                self.classified_word(|lexer, word, start| {
                    if LITERALS.contains(&word) {
                        return TokenKind::Literal;
                    }
                    if KEYWORDS.contains(&word) {
                        return TokenKind::Keyword;
                    }
                    if TYPES.contains(&word) {
                        return TokenKind::Type;
                    }
                    if BUILTINS.contains(&word) {
                        return TokenKind::Builtin;
                    }
                    match lexer.previous_word(start) {
                        Some("fn") | Some("struct") | Some("enum") | Some("trait") => {
                            TokenKind::Title
                        }
                        Some("let") | Some("const") | Some("static") | Some("mut") => {
                            TokenKind::Definition
                        }
                        _ => TokenKind::Plain,
                    }
                });
            } else if matches!(
                ch,
                '{' | '}' | '(' | ')' | '[' | ']' | ';' | ',' | ':' | '.' | '#'
            ) {
                self.bump_char(TokenKind::Punctuation);
            } else {
                self.bump_char(TokenKind::Operator);
            }
        }
    }

    // ── Python ──────────────────────────────────────────────────────────────────────────────

    fn python(&mut self) {
        const KEYWORDS: &[&str] = &[
            "def", "class", "return", "if", "elif", "else", "for", "while", "in", "not", "and",
            "or", "is", "lambda", "yield", "import", "from", "as", "with", "try", "except",
            "finally", "raise", "pass", "break", "continue", "global", "nonlocal", "assert", "del",
            "await", "async", "match", "case",
        ];
        const LITERALS: &[&str] = &["True", "False", "None"];
        const BUILTINS: &[&str] = &[
            "print",
            "len",
            "range",
            "str",
            "int",
            "float",
            "list",
            "dict",
            "set",
            "tuple",
            "open",
            "type",
            "isinstance",
            "super",
            "self",
            "enumerate",
            "zip",
            "map",
            "filter",
            "sorted",
            "reversed",
            "sum",
            "min",
            "max",
            "abs",
            "any",
            "all",
            "repr",
            "input",
        ];
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if ch == '#' {
                self.line_comment();
            } else if ch == '@' {
                // Decorator: `@staticmethod` — `hljs-meta`, CodeMirror `annotation`.
                let start = self.position;
                self.bump();
                while let Some(ch) = self.peek() {
                    if !Self::is_ident_continue(ch) && ch != '.' {
                        break;
                    }
                    self.bump();
                }
                self.emit(start, self.position, TokenKind::Meta);
            } else if let Some((quote_len, prefix_len)) = self.python_string_prefix() {
                self.python_string(quote_len, prefix_len);
            } else if ch.is_ascii_digit() {
                self.number();
            } else if Self::is_ident_start(ch) {
                self.classified_word(|lexer, word, start| {
                    if LITERALS.contains(&word) {
                        return TokenKind::Literal;
                    }
                    if KEYWORDS.contains(&word) {
                        return TokenKind::Keyword;
                    }
                    if BUILTINS.contains(&word) {
                        return TokenKind::Builtin;
                    }
                    match lexer.previous_word(start) {
                        Some("def") | Some("class") => TokenKind::Title,
                        _ => TokenKind::Plain,
                    }
                });
            } else if matches!(
                ch,
                '{' | '}' | '(' | ')' | '[' | ']' | ';' | ',' | '.' | ':'
            ) {
                self.bump_char(TokenKind::Punctuation);
            } else {
                self.bump_char(TokenKind::Operator);
            }
        }
    }

    /// `(quote length, prefix length)` if a Python string starts here (`r"…"`, `f'''…'''`, …).
    fn python_string_prefix(&self) -> Option<(usize, usize)> {
        let rest = self.rest();
        let prefix_len = rest
            .chars()
            .take_while(|c| matches!(c, 'r' | 'R' | 'b' | 'B' | 'f' | 'F' | 'u' | 'U'))
            .count();
        let after = &rest[prefix_len..];
        let quote = after.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let quote_len = if after.starts_with(&format!("{quote}{quote}{quote}")) {
            3
        } else {
            1
        };
        Some((quote_len, prefix_len))
    }

    fn python_string(&mut self, quote_len: usize, prefix_len: usize) {
        let start = self.position;
        let quote = self.text[start + prefix_len..].chars().next().unwrap();
        let quote_len = quote_len.max(1);
        let end;
        if quote_len == 3 {
            let triple = format!("{quote}{quote}{quote}");
            let body = start + prefix_len + 3;
            let mut index = body;
            while index < self.len() {
                if self.text[index..].starts_with('\\') {
                    index += 1;
                    if index < self.len() {
                        index += self.text[index..]
                            .chars()
                            .next()
                            .map_or(1, |c| c.len_utf8());
                    }
                    continue;
                }
                if self.text[index..].starts_with(&triple) {
                    index += 3;
                    break;
                }
                index += self.text[index..]
                    .chars()
                    .next()
                    .map_or(1, |c| c.len_utf8());
            }
            end = index.min(self.len());
        } else {
            let quote_end = self.scan_quoted(start + prefix_len, quote, false);
            end = quote_end;
        }
        let is_f = self.text[start..start + prefix_len]
            .chars()
            .any(|c| matches!(c, 'f' | 'F'));
        if is_f && end > start && quote_len == 1 {
            // An f-string's `{…}` substitutions are `hljs-subst`.
            let body_start = start + prefix_len + 1;
            let body_end = end.saturating_sub(1).max(body_start);
            let mut index = body_start;
            let mut chunk = start;
            while index < body_end {
                let ch = self.text[index..].chars().next().unwrap();
                if ch == '{' && !self.text[index..].starts_with("{{") {
                    self.emit(chunk, index, TokenKind::String);
                    let mut depth = 0usize;
                    let mut scan = index;
                    while scan < body_end {
                        let next = self.text[scan..].chars().next().unwrap();
                        match next {
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    scan += 1;
                                    break;
                                }
                            }
                            _ => {}
                        }
                        scan += next.len_utf8();
                    }
                    self.emit(index, scan, TokenKind::Subst);
                    index = scan;
                    chunk = scan;
                    continue;
                }
                index += ch.len_utf8();
            }
            self.emit(chunk, end, TokenKind::String);
            self.position = end;
            return;
        }
        self.position = start;
        self.take(end, TokenKind::String);
    }

    // ── SQL ─────────────────────────────────────────────────────────────────────────────────

    fn sql(&mut self) {
        const KEYWORDS: &[&str] = &[
            "select",
            "from",
            "where",
            "and",
            "or",
            "not",
            "insert",
            "into",
            "values",
            "update",
            "set",
            "delete",
            "create",
            "index",
            "table",
            "on",
            "join",
            "left",
            "right",
            "inner",
            "outer",
            "full",
            "cross",
            "group",
            "by",
            "order",
            "having",
            "limit",
            "offset",
            "as",
            "distinct",
            "union",
            "all",
            "case",
            "when",
            "then",
            "else",
            "end",
            "primary",
            "key",
            "foreign",
            "references",
            "default",
            "if",
            "exists",
            "in",
            "is",
            "like",
            "between",
            "asc",
            "desc",
            "drop",
            "alter",
            "add",
            "column",
            "constraint",
            "unique",
            "check",
            "view",
            "with",
            "returning",
            "begin",
            "commit",
            "rollback",
            "explain",
            "analyze",
            "verbose",
            "using",
            "natural",
            "except",
            "intersect",
            "grant",
            "revoke",
            "trigger",
            "procedure",
            "function",
            "returns",
            "language",
            "cascade",
            "restrict",
            "over",
            "partition",
            "window",
            "filter",
        ];
        const LITERALS: &[&str] = &["true", "false", "null"];
        const TYPES: &[&str] = &[
            "int",
            "integer",
            "bigint",
            "smallint",
            "text",
            "varchar",
            "char",
            "boolean",
            "date",
            "timestamp",
            "timestamptz",
            "numeric",
            "decimal",
            "serial",
            "bigserial",
            "uuid",
            "jsonb",
            "json",
            "float",
            "real",
            "double",
            "precision",
            "bytea",
        ];
        const BUILTINS: &[&str] = &[
            "count",
            "sum",
            "avg",
            "min",
            "max",
            "coalesce",
            "now",
            "lower",
            "upper",
            "length",
            "substr",
            "round",
            "cast",
            "date_trunc",
            "extract",
            "row_number",
            "rank",
        ];
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if self.starts_with("--") {
                self.line_comment();
            } else if self.starts_with("/*") {
                self.block_comment("*/");
            } else if ch == '\'' || ch == '"' {
                // SQL escapes a quote by doubling it.
                let start = self.position;
                let mut end = start + 1;
                let doubled = format!("{ch}{ch}");
                while end < self.len() {
                    if self.text[end..].starts_with(&doubled) {
                        end += 2;
                        continue;
                    }
                    let next = self.text[end..].chars().next().unwrap();
                    end += next.len_utf8();
                    if next == ch {
                        break;
                    }
                }
                self.position = start;
                self.take(end, TokenKind::String);
            } else if ch.is_ascii_digit() {
                self.number();
            } else if Self::is_ident_start(ch) {
                self.classified_word(|_lexer, word, _start| {
                    let lower = word.to_ascii_lowercase();
                    if LITERALS.contains(&lower.as_str()) {
                        TokenKind::Literal
                    } else if KEYWORDS.contains(&lower.as_str()) {
                        TokenKind::Keyword
                    } else if TYPES.contains(&lower.as_str()) {
                        TokenKind::Type
                    } else if BUILTINS.contains(&lower.as_str()) {
                        TokenKind::Builtin
                    } else {
                        TokenKind::Plain
                    }
                });
            } else if matches!(ch, '(' | ')' | '[' | ']' | ';' | ',' | '.') {
                self.bump_char(TokenKind::Punctuation);
            } else {
                self.bump_char(TokenKind::Operator);
            }
        }
    }

    // ── HTML / XML ──────────────────────────────────────────────────────────────────────────

    fn html(&mut self) {
        loop {
            let Some(ch) = self.peek() else { break };
            if ch != '<' {
                // Text + entities (`&amp;`): highlight.js tags entities as `hljs-symbol`.
                if ch == '&' {
                    if let Some(semicolon) = self.rest().find(';') {
                        if semicolon <= 12
                            && self.rest()[1..semicolon]
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || c == '#')
                        {
                            let start = self.position;
                            self.bump_by(semicolon + 1);
                            self.emit(start, self.position, TokenKind::Symbol);
                            continue;
                        }
                    }
                }
                self.bump();
                continue;
            }
            if self.starts_with("<!--") {
                self.block_comment("-->");
                continue;
            }
            if self.starts_with("<!") || self.starts_with("<?") {
                let close = if self.starts_with("<?") { "?>" } else { ">" };
                let end = self
                    .rest()
                    .find(close)
                    .map_or(self.len(), |offset| self.position + offset + close.len());
                self.take(end, TokenKind::Meta);
                continue;
            }
            // `<[/]name attr="value" …>`.
            self.bump_char(TokenKind::Punctuation); // `<`
            if self.peek() == Some('/') {
                self.bump_char(TokenKind::Punctuation);
            }
            let name_start = self.position;
            while let Some(ch) = self.peek() {
                if ch.is_ascii_whitespace() || matches!(ch, '>' | '/') {
                    break;
                }
                self.bump();
            }
            self.emit(name_start, self.position, TokenKind::Name);
            loop {
                let Some(ch) = self.peek() else { break };
                if ch == '>' {
                    self.bump_char(TokenKind::Punctuation);
                    break;
                }
                if ch == '/' {
                    self.bump_char(TokenKind::Punctuation);
                    continue;
                }
                if ch.is_whitespace() {
                    self.bump();
                    continue;
                }
                if ch == '=' {
                    self.bump_char(TokenKind::Operator);
                    continue;
                }
                if ch == '"' || ch == '\'' {
                    self.string(ch, TokenKind::String);
                    continue;
                }
                // Attribute name (`hljs-attr` in the preview, `attributeName` in CodeMirror).
                let start = self.position;
                while let Some(next) = self.peek() {
                    if next.is_ascii_whitespace() || matches!(next, '=' | '>' | '/') {
                        break;
                    }
                    self.bump();
                }
                self.emit(start, self.position, TokenKind::Attr);
            }
        }
    }

    // ── CSS ─────────────────────────────────────────────────────────────────────────────────

    fn css(&mut self) {
        let mut in_block = false;
        let mut property_next = false;
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if self.starts_with("/*") {
                self.block_comment("*/");
            } else if self.starts_with("<!--") {
                self.block_comment("-->");
            } else if ch == '{' {
                in_block = true;
                property_next = true;
                self.bump_char(TokenKind::Punctuation);
            } else if ch == '}' {
                in_block = false;
                self.bump_char(TokenKind::Punctuation);
            } else if matches!(ch, ';' | ',' | ':' | '(' | ')' | '[' | ']') {
                if ch == ':' {
                    property_next = false;
                }
                self.bump_char(TokenKind::Punctuation);
            } else if ch == '"' || ch == '\'' {
                self.string(ch, TokenKind::String);
            } else if ch.is_ascii_digit()
                || (ch == '.' && self.peek_at(1).is_some_and(|next| next.is_ascii_digit()))
            {
                // `4px`, `1.5em`, `100%`: highlight.js keeps the unit inside the number token.
                let start = self.position;
                let mut index = self.css_number_end(start);
                while index < self.len()
                    && (self.text.as_bytes()[index].is_ascii_alphabetic()
                        || self.text.as_bytes()[index] == b'%')
                {
                    index += 1;
                }
                self.take(index, TokenKind::Number);
            } else if ch == '#' {
                let start = self.position;
                let digits = self.rest()[1..]
                    .chars()
                    .take_while(|c| c.is_ascii_hexdigit())
                    .count();
                if in_block && digits >= 3 {
                    self.take(start + 1 + digits, TokenKind::Number);
                } else if !in_block {
                    self.bump();
                    self.bump_by(digits);
                    self.emit(start, self.position, TokenKind::SelectorId);
                } else {
                    self.bump_char(TokenKind::Punctuation);
                }
            } else if ch == '.' && !in_block {
                let start = self.position;
                self.bump();
                while let Some(next) = self.peek() {
                    if !Self::is_ident_continue(next) && next != '-' {
                        break;
                    }
                    self.bump();
                }
                self.emit(start, self.position, TokenKind::SelectorClass);
            } else if ch == '@' && !in_block {
                let start = self.position;
                self.bump();
                self.word();
                self.emit(start, self.position, TokenKind::SelectorPseudo);
            } else if ch == ':' && !in_block {
                // `:hover` / `::before`.
                let start = self.position;
                self.bump();
                while let Some(next) = self.peek() {
                    if !Self::is_ident_continue(next) {
                        break;
                    }
                    self.bump();
                }
                self.emit(start, self.position, TokenKind::SelectorPseudo);
            } else if Self::is_ident_start(ch) {
                let start = self.position;
                let (_, word) = self.word();
                let is_property =
                    in_block && property_next && self.rest().trim_start().starts_with(':');
                let kind = if is_property {
                    property_next = false;
                    TokenKind::Property
                } else if !in_block {
                    TokenKind::SelectorTag
                } else if word.starts_with("--") {
                    TokenKind::Variable
                } else {
                    TokenKind::Plain
                };
                self.emit(start, self.position, kind);
            } else if matches!(ch, '>' | '+' | '~' | '*' | '=' | '|') {
                self.bump_char(TokenKind::Operator);
            } else {
                self.bump();
            }
        }
    }

    fn css_number_end(&self, start: usize) -> usize {
        let bytes = self.text.as_bytes();
        let mut index = start;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index + 1 < bytes.len() && bytes[index] == b'.' && bytes[index + 1].is_ascii_digit() {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
        }
        index
    }

    // ── Bash ────────────────────────────────────────────────────────────────────────────────

    fn bash(&mut self) {
        const KEYWORDS: &[&str] = &[
            "for", "in", "do", "done", "while", "until", "if", "then", "elif", "else", "fi",
            "case", "esac", "function", "select", "time", "return", "local",
        ];
        const BUILTINS: &[&str] = &[
            "echo", "printf", "cd", "pwd", "read", "export", "declare", "unset", "source", "alias",
            "set", "shift", "exit", "test", "eval", "exec", "trap", "wait", "kill", "pushd",
            "popd", "mkdir", "rm", "mv", "cp", "cat", "ls", "grep", "sed", "awk", "find", "xargs",
            "chmod", "chown", "touch", "head", "tail", "sort", "uniq", "wc", "true", "false",
        ];
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if ch == '#' {
                self.line_comment();
            } else if ch == '"' {
                self.double_quoted_shell();
            } else if ch == '\'' {
                self.string('\'', TokenKind::String);
            } else if ch == '$' {
                let end = self.shell_variable_end(self.position);
                self.take(end, TokenKind::Variable);
            } else if ch.is_ascii_digit() {
                self.number();
            } else if Self::is_ident_start(ch) {
                self.classified_word(|_lexer, word, _start| {
                    if KEYWORDS.contains(&word) {
                        TokenKind::Keyword
                    } else if BUILTINS.contains(&word) {
                        TokenKind::Builtin
                    } else {
                        TokenKind::Plain
                    }
                });
            } else if matches!(
                ch,
                '(' | ')' | '{' | '}' | '[' | ']' | ';' | ',' | '<' | '>'
            ) {
                self.bump_char(TokenKind::Punctuation);
            } else if matches!(ch, '|' | '&' | '=' | '!' | '+') {
                self.bump_char(TokenKind::Operator);
            } else {
                self.bump();
            }
        }
    }

    fn shell_variable_end(&self, start: usize) -> usize {
        let mut index = start + 1;
        if index < self.len() && self.text.as_bytes()[index] == b'{' {
            index += 1;
            while index < self.len() && self.text.as_bytes()[index] != b'}' {
                index += 1;
            }
            return (index + 1).min(self.len());
        }
        while index < self.len() {
            let ch = self.text[index..].chars().next().unwrap();
            if ch.is_alphanumeric() || ch == '_' {
                index += ch.len_utf8();
            } else {
                break;
            }
        }
        index.max(start + 1)
    }

    fn double_quoted_shell(&mut self) {
        let start = self.position;
        let mut index = start + 1;
        let mut chunk = start;
        while index < self.len() {
            let ch = self.text[index..].chars().next().unwrap();
            if ch == '\\' {
                index += 1;
                if index < self.len() {
                    index += self.text[index..]
                        .chars()
                        .next()
                        .map_or(1, |c| c.len_utf8());
                }
                continue;
            }
            if ch == '"' {
                index += 1;
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if ch == '$' {
                self.emit(chunk, index, TokenKind::String);
                let end = self.shell_variable_end(index);
                self.emit(index, end, TokenKind::Variable);
                index = end;
                chunk = end;
                continue;
            }
            index += ch.len_utf8();
        }
        self.emit(chunk, self.len(), TokenKind::String);
        self.position = self.len();
    }

    // ── Markdown (inside a ```markdown fence) ──────────────────────────────────────────────

    fn markdown(&mut self) {
        let mut line_start = 0usize;
        while line_start <= self.len() {
            let line_end = self.text[line_start..]
                .find('\n')
                .map_or(self.len(), |offset| line_start + offset);
            let line = &self.text[line_start..line_end];
            self.markdown_line(line_start, line);
            if line_end >= self.len() {
                break;
            }
            line_start = line_end + 1;
        }
    }

    fn markdown_line(&mut self, offset: usize, line: &str) {
        let indent = line.len() - line.trim_start().len();
        let trimmed = &line[indent..];
        if trimmed.is_empty() {
            return;
        }
        if trimmed.starts_with('#') {
            let hashes = trimmed.chars().take_while(|c| *c == '#').count();
            if hashes <= 6 && trimmed[hashes..].starts_with(' ') {
                self.emit(offset, offset + line.len(), TokenKind::Section);
                return;
            }
        }
        if trimmed.starts_with('>') {
            self.emit(offset + indent, offset + line.len(), TokenKind::Quote);
            return;
        }
        let unordered =
            trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ");
        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        let ordered = digits > 0
            && digits <= 9
            && trimmed[digits..].starts_with(['.', ')'])
            && trimmed[digits + 1..].starts_with(' ');
        if unordered || ordered {
            let marker_len = if unordered { 1 } else { digits + 1 };
            self.emit(
                offset + indent,
                offset + indent + marker_len,
                TokenKind::Bullet,
            );
        }
        self.markdown_inline(offset + indent, trimmed);
    }

    fn markdown_inline(&mut self, offset: usize, line: &str) {
        let mut index = 0usize;
        while index < line.len() {
            let rest = &line[index..];
            if rest.starts_with("**") || rest.starts_with("__") {
                let marker = &rest[..2];
                if let Some(close) = line[index + 2..].find(marker) {
                    self.emit(
                        offset + index,
                        offset + index + 2 + close + 2,
                        TokenKind::Strong,
                    );
                    index += 2 + close + 2;
                    continue;
                }
            }
            if let Some(after) = rest.strip_prefix('`') {
                if let Some(close) = after.find('`') {
                    self.emit(
                        offset + index,
                        offset + index + 1 + close + 1,
                        TokenKind::Code,
                    );
                    index += 1 + close + 1;
                    continue;
                }
            }
            if rest.starts_with('[') {
                if let (Some(text_close), Some(url_close)) = (rest.find(']'), rest.find(')')) {
                    if url_close > text_close + 1 && rest[text_close..].starts_with("](") {
                        self.emit(
                            offset + index + 1,
                            offset + index + text_close,
                            TokenKind::String,
                        );
                        self.emit(
                            offset + index + text_close + 2,
                            offset + index + url_close,
                            TokenKind::Link,
                        );
                        index += url_close + 1;
                        continue;
                    }
                }
            }
            if rest.starts_with('*') {
                if let Some(close) = rest[1..].find('*') {
                    self.emit(
                        offset + index,
                        offset + index + 1 + close + 1,
                        TokenKind::Emphasis,
                    );
                    index += 1 + close + 1;
                    continue;
                }
            }
            index += rest.chars().next().map_or(1, |c| c.len_utf8());
        }
    }

    /// Coalesce adjacent same-kind tokens and guarantee an exact, gap-free partition of the text.
    fn finish(mut self) -> Vec<Token> {
        let text_len = self.text.len();
        let mut output: Vec<Token> = Vec::with_capacity(self.tokens.len());
        let mut cursor = 0usize;
        for token in self.tokens.drain(..) {
            let start = token.range.start.max(cursor).min(text_len);
            let end = token.range.end.max(start).min(text_len);
            if start > cursor {
                push_token(&mut output, cursor..start, TokenKind::Plain);
            }
            if end > start {
                push_token(&mut output, start..end, token.kind);
            }
            cursor = end.max(cursor);
        }
        if cursor < text_len {
            push_token(&mut output, cursor..text_len, TokenKind::Plain);
        }
        output
    }
}

fn push_token(tokens: &mut Vec<Token>, range: Range<usize>, kind: TokenKind) {
    if range.start >= range.end {
        return;
    }
    if let Some(last) = tokens.last_mut() {
        if last.kind == kind && last.range.end == range.start {
            last.range.end = range.end;
            return;
        }
    }
    tokens.push(Token { range, kind });
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Accent, Theme, ThemeMode};

    fn light() -> Theme {
        Theme::new(ThemeMode::Light, Accent::Amber)
    }

    fn dark() -> Theme {
        Theme::new(ThemeMode::Dark, Accent::Amber)
    }

    fn hex_of(color: Hsla) -> String {
        let rgba = color.to_rgb();
        format!(
            "#{:02x}{:02x}{:02x}",
            (rgba.r * 255.0).round() as u8,
            (rgba.g * 255.0).round() as u8,
            (rgba.b * 255.0).round() as u8
        )
    }

    /// Every run list starts at 0, ends at the text length and has no gaps or overlaps.
    fn assert_exact_partition(runs: &[CodeRun], text: &str) {
        let mut cursor = 0;
        for run in runs {
            assert_eq!(
                run.range.start, cursor,
                "run does not continue from {cursor}: {run:?}"
            );
            assert!(run.range.end > run.range.start, "empty run: {run:?}");
            cursor = run.range.end;
        }
        assert_eq!(cursor, text.len(), "runs do not cover the text: {runs:?}");
    }

    fn kind_of(tokens: &[Token], needle: &str, text: &str) -> TokenKind {
        let start = text
            .find(needle)
            .unwrap_or_else(|| panic!("{needle:?} not in {text:?}"));
        tokens
            .iter()
            .find(|token| token.range.start <= start && token.range.end > start)
            .map(|token| token.kind)
            .unwrap_or_else(|| panic!("no token covers {needle:?}"))
    }

    const CORPUS: &[(&str, &str)] = &[
        (
            "json",
            "{\"name\": \"gravity\", \"version\": 2, \"ok\": true, \"nested\": {\"level\": null}}",
        ),
        (
            "js",
            "// comment\nconst answer = 42;\nfunction greet(name) { return `hello ${name}`; }",
        ),
        (
            "rust",
            "fn main() { let x: u32 = 7; println!(\"hello {x}\"); }",
        ),
        (
            "python",
            "def greet(name):\n    return f\"hello {name}\"  # comment",
        ),
        (
            "sql",
            "SELECT id, name FROM users WHERE id = 1 AND active = true; -- note",
        ),
        (
            "html",
            "<div class=\"card\" data-id=\"7\">Hi &amp; bye</div>",
        ),
        ("css", ".card { color: #ff0000; margin: 4px 8px; }"),
        ("bash", "for f in *.txt; do echo \"$f\"; done  # loop"),
        (
            "markdown",
            "# Heading\n\nSome **bold** text and a [link](https://example.com).",
        ),
        ("unknown-language", "anything at all \\ \"unterminated"),
    ];

    #[test]
    fn tokenizer_partitions_every_language_exactly() {
        for (language, text) in CORPUS {
            let tokens = tokenize(Some(language), text);
            let mut cursor = 0;
            for token in &tokens {
                assert_eq!(
                    token.range.start, cursor,
                    "{language}: gap/overlap at {token:?}"
                );
                assert!(
                    token.range.end > token.range.start,
                    "{language}: empty token"
                );
                cursor = token.range.end;
            }
            assert_eq!(cursor, text.len(), "{language}: tail not covered");
        }
    }

    #[test]
    fn code_runs_partition_the_text_for_every_language_and_theme() {
        for theme in [light(), dark()] {
            for (language, text) in CORPUS {
                let runs = code_runs(Some(language), text, &theme);
                assert_exact_partition(&runs, text);
            }
        }
    }

    #[test]
    fn unknown_language_is_one_plain_run() {
        for language in [None, Some("brainfuck"), Some("")] {
            let text = "one plain run";
            let runs = code_runs(language, text, &light());
            assert_eq!(runs.len(), 1);
            assert_eq!(runs[0].range, 0..text.len());
            assert_eq!(runs[0].color, hex(0x444444));
        }
        assert!(code_runs(None, "", &light()).is_empty());
    }

    #[test]
    fn json_keys_values_literals_and_numbers_are_distinguished() {
        let text = "{\"key\": \"value\", \"on\": true, \"n\": 2, \"nil\": null}";
        let tokens = tokenize(Some("json"), text);
        assert_eq!(kind_of(&tokens, "\"key\"", text), TokenKind::Key);
        assert_eq!(kind_of(&tokens, "\"value\"", text), TokenKind::String);
        assert_eq!(kind_of(&tokens, "true", text), TokenKind::Literal);
        assert_eq!(kind_of(&tokens, "2", text), TokenKind::Number);
        assert_eq!(kind_of(&tokens, "null", text), TokenKind::Literal);

        let runs = code_runs(Some("json"), text, &light());
        let string = runs
            .iter()
            .find(|run| &text[run.range.clone()] == "\"value\"")
            .unwrap();
        assert!(!string.bold);
        assert_eq!(hex_of(string.color), "#880000");
        let literal = runs
            .iter()
            .find(|run| &text[run.range.clone()] == "true")
            .unwrap();
        assert_eq!(hex_of(literal.color), "#78a960");
    }

    #[test]
    fn escaped_quotes_stay_inside_one_string() {
        let text = "let s = \"a \\\"quoted\\\" value\";";
        let tokens = tokenize(Some("js"), text);
        let string = tokens
            .iter()
            .find(|token| text[token.range.clone()].contains("quoted"))
            .expect("the escaped string is one token");
        assert_eq!(string.kind, TokenKind::String);
        assert_eq!(&text[string.range.clone()], "\"a \\\"quoted\\\" value\"");
        assert_exact_partition(&code_runs(Some("js"), text, &light()), text);
    }

    #[test]
    fn block_comments_swallow_quotes_and_line_breaks() {
        let text = "/* a \" b\n c */ let x = 1;";
        let tokens = tokenize(Some("js"), text);
        let comment = &tokens[0];
        assert_eq!(comment.kind, TokenKind::Comment);
        assert_eq!(&text[comment.range.clone()], "/* a \" b\n c */");
    }

    #[test]
    fn preview_bolds_keywords_and_titles_but_the_editor_does_not() {
        let text = "const greet = 1;";
        let preview = code_runs(Some("js"), text, &light());
        let keyword = &preview[0];
        assert_eq!(&text[keyword.range.clone()], "const");
        assert!(keyword.bold);
        assert_eq!(hex_of(keyword.color), "#444444");

        let editor = block_editor_code_runs(Some("js"), text, light().text_1, light().text_1);
        assert!(
            editor.iter().all(|run| !run.bold),
            "highlights cannot set weight"
        );
        // `keyword` is not one of the editor's colour groups: it keeps the block's ink.
        assert_eq!(editor[0].color, light().text_1);
    }

    #[test]
    fn editor_groups_follow_the_original_custom_highlight_table() {
        let text = "{\"key\": \"value\", \"on\": true}";
        let runs = block_editor_code_runs(Some("json"), text, light().text_1, light().text_1);
        assert_exact_partition(&runs, text);
        let value = runs
            .iter()
            .find(|run| &text[run.range.clone()] == "\"value\"")
            .unwrap();
        assert_eq!(hex_of(value.color), "#880000");
        let literal = runs
            .iter()
            .find(|run| &text[run.range.clone()] == "true")
            .unwrap();
        assert_eq!(hex_of(literal.color), "#78a960");
        // Punctuation keeps the base ink in the editor.
        let punct = runs
            .iter()
            .find(|run| &text[run.range.clone()] == "{")
            .unwrap();
        assert_eq!(punct.color, light().text_1);
    }

    #[test]
    fn dark_preview_palette_matches_the_reference_remap() {
        let text = "const answer = 42; // note";
        let runs = code_runs(Some("js"), text, &dark());
        assert_exact_partition(&runs, text);
        let number = runs
            .iter()
            .find(|run| &text[run.range.clone()] == "42")
            .unwrap();
        assert_eq!(hex_of(number.color), "#e06c75");
        let comment = runs
            .iter()
            .find(|run| text[run.range.clone()].starts_with("//"))
            .unwrap();
        assert_eq!(hex_of(comment.color), "#888888");
        let keyword = runs
            .iter()
            .find(|run| &text[run.range.clone()] == "const")
            .unwrap();
        assert_eq!(keyword.color, dark().text_1);
        assert!(keyword.bold);
    }

    #[test]
    fn code_palette_detects_the_theme_from_body_ink() {
        for theme in [light(), dark()] {
            let detected = CodePalette::detect(theme.text_1);
            assert_eq!(detected.dark, theme.is_dark());
            if theme.is_dark() {
                assert_eq!(detected.base, theme.text_1);
                assert_eq!(detected.string, hex(0xe06c75));
            } else {
                assert_eq!(hex_of(detected.base), "#444444");
                assert_eq!(hex_of(detected.string), "#880000");
            }
        }
    }

    #[test]
    fn source_syntax_detects_mode_and_accent_from_the_editor_colours() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for accent in Accent::ALL {
                let theme = Theme::new(mode, accent);
                let detected = SourceSyntax::detect(theme.text_1, theme.text_selection());
                let expected = SourceSyntax::from_theme(&theme);
                assert_eq!(detected, expected, "{mode:?}/{accent:?}");
            }
        }
    }

    #[test]
    fn markdown_headings_and_markers_use_the_codemirror_theme() {
        let syntax = SourceSyntax::from_theme(&light());
        let mut state = MarkdownState::default();
        let line = "# Markdown spans";
        let spans = markdown_line_spans(line, &mut state, &syntax);
        let marker = spans
            .iter()
            .find(|span| &line[span.range.clone()] == "#")
            .unwrap();
        assert_eq!(marker.color, Some(syntax.text_3));
        // The heading ink/weight span covers the whole line (so the `#` markers inherit the bold);
        // the marker span then overrides their colour.
        let heading = spans
            .iter()
            .find(|span| span.weight == Some(FontWeight::BOLD) && span.range.start == 0)
            .unwrap();
        assert_eq!(heading.color, Some(syntax.text_1));
        assert_eq!(heading.range, 0..line.len());
        assert!(state.fence.is_none());
    }

    #[test]
    fn markdown_inline_marks_and_delimiters_are_highlighted() {
        let syntax = SourceSyntax::from_theme(&light());
        let mut state = MarkdownState::default();
        let line = "Some **bold**, *italic*, ~~strike~~ and `code`.";
        let spans = markdown_line_spans(line, &mut state, &syntax);

        let bold = spans
            .iter()
            .find(|span| &line[span.range.clone()] == "bold")
            .unwrap();
        assert_eq!(bold.weight, Some(FontWeight::BOLD));
        let bold_marker = spans
            .iter()
            .find(|span| &line[span.range.clone()] == "**")
            .unwrap();
        assert_eq!(bold_marker.color, Some(syntax.text_3));

        let italic = spans
            .iter()
            .find(|span| &line[span.range.clone()] == "italic")
            .unwrap();
        assert!(italic.italic);
        let strike = spans
            .iter()
            .find(|span| &line[span.range.clone()] == "strike")
            .unwrap();
        assert!(strike.strikethrough);
        let code = spans
            .iter()
            .find(|span| &line[span.range.clone()] == "code")
            .unwrap();
        assert_eq!(code.color, Some(syntax.deletion));
        let backtick = spans
            .iter()
            .find(|span| &line[span.range.clone()] == "`")
            .unwrap();
        assert_eq!(backtick.color, Some(syntax.text_3));
    }

    #[test]
    fn markdown_links_wiki_links_and_quotes_are_coloured() {
        let syntax = SourceSyntax::from_theme(&light());
        let mut state = MarkdownState::default();
        let line = "see [docs](https://example.com) and [[Wiki Link]]";
        let spans = markdown_line_spans(line, &mut state, &syntax);
        let text = spans
            .iter()
            .find(|span| &line[span.range.clone()] == "docs")
            .unwrap();
        assert_eq!(text.color, Some(syntax.link));
        let url = spans
            .iter()
            .find(|span| &line[span.range.clone()] == "https://example.com")
            .unwrap();
        assert_eq!(url.color, Some(syntax.link));
        let wiki = spans
            .iter()
            .find(|span| &line[span.range.clone()] == "Wiki Link")
            .unwrap();
        assert_eq!(wiki.color, Some(syntax.link));

        let mut state = MarkdownState::default();
        let quote = markdown_line_spans("> A block quote line", &mut state, &syntax);
        let marker = quote
            .iter()
            .find(|span| &"> A block quote line"[span.range.clone()] == ">")
            .unwrap();
        assert_eq!(marker.color, Some(syntax.text_3));
        let content = quote
            .iter()
            .find(|span| &"> A block quote line"[span.range.clone()] == " A block quote line")
            .unwrap();
        assert_eq!(content.color, Some(syntax.text_2));
    }

    #[test]
    fn markdown_list_markers_and_hr_are_processing_instructions() {
        let syntax = SourceSyntax::from_theme(&light());
        let mut state = MarkdownState::default();
        let bullet = markdown_line_spans("- item", &mut state, &syntax);
        let marker = bullet
            .iter()
            .find(|span| &"- item"[span.range.clone()] == "-")
            .unwrap();
        assert_eq!(marker.color, Some(syntax.text_3));
        let ordered = markdown_line_spans("1. first", &mut state, &syntax);
        let marker = ordered
            .iter()
            .find(|span| &"1. first"[span.range.clone()] == "1.")
            .unwrap();
        assert_eq!(marker.color, Some(syntax.text_3));
        let rule = markdown_line_spans("---", &mut state, &syntax);
        assert_eq!(rule.len(), 1);
        assert_eq!(rule[0].color, Some(syntax.text_3));
    }

    #[test]
    fn markdown_fences_track_state_and_highlight_code_content() {
        let syntax = SourceSyntax::from_theme(&light());
        let mut state = MarkdownState::default();
        let open = markdown_line_spans("```sql", &mut state, &syntax);
        assert_eq!(open.len(), 1);
        assert_eq!(&"```sql"[open[0].range.clone()], "```");
        assert_eq!(
            state.fence.as_ref().unwrap().language.as_deref(),
            Some("sql")
        );

        let code = "SELECT id FROM users WHERE id = 1;";
        let spans = markdown_line_spans(code, &mut state, &syntax);
        assert!(!spans.is_empty());
        let keyword = spans
            .iter()
            .find(|span| &code[span.range.clone()] == "SELECT")
            .unwrap();
        assert_eq!(keyword.color, Some(syntax.text_1));
        assert_eq!(keyword.weight, Some(FontWeight::BOLD));
        let number = spans
            .iter()
            .find(|span| &code[span.range.clone()] == "1")
            .unwrap();
        assert_eq!(number.color, Some(syntax.deletion));

        let close = markdown_line_spans("```", &mut state, &syntax);
        assert_eq!(close.len(), 1);
        assert!(state.fence.is_none());
    }

    #[test]
    fn markdown_fence_with_unknown_language_stays_plain() {
        let syntax = SourceSyntax::from_theme(&light());
        let mut state = MarkdownState::default();
        markdown_line_spans("```foo", &mut state, &syntax);
        let line = "anything goes here";
        let spans = markdown_line_spans(line, &mut state, &syntax);
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(&line[spans[0].range.clone()], line);
        assert_eq!(spans[0].color, Some(syntax.text_1));
        assert!(state.fence.is_some());
    }

    #[test]
    fn markdown_escapes_do_not_open_emphasis() {
        let syntax = SourceSyntax::from_theme(&light());
        let mut state = MarkdownState::default();
        let line = "a \\*not italic\\* b";
        let spans = markdown_line_spans(line, &mut state, &syntax);
        assert!(spans.iter().all(|span| !span.italic), "{spans:?}");
    }

    #[test]
    fn markdown_callout_markers_are_processing_instructions() {
        let syntax = SourceSyntax::from_theme(&light());
        let mut state = MarkdownState::default();
        let spans = markdown_line_spans(":::tip", &mut state, &syntax);
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].color, Some(syntax.text_3));
        assert_eq!(&":::tip"[spans[0].range.clone()], ":::tip");
    }

    #[test]
    fn dark_source_palette_uses_the_dark_remap() {
        let syntax = SourceSyntax::from_theme(&dark());
        let mut state = MarkdownState::default();
        let spans = markdown_line_spans("`inline code`", &mut state, &syntax);
        let code = spans
            .iter()
            .find(|span| &"`inline code`"[span.range.clone()] == "inline code")
            .unwrap();
        assert_eq!(hex_of(code.color.unwrap()), "#e06c75");
    }

    #[test]
    fn code_palette_matches_the_measured_browser_values() {
        // Every value below is the browser's computed `color` for the matching `.hljs-*` span in the
        // original dev build (extracted into /tmp/web-syn/{light,dark}.json): light = YFM's theme,
        // dark = the app's `index.css` remap. `comment` and `meta-string` are not remapped.
        let light = CodePalette::from_theme(&Theme::new(ThemeMode::Light, Accent::Amber));
        let dark_theme = Theme::new(ThemeMode::Dark, Accent::Amber);
        let dark = CodePalette::from_theme(&dark_theme);
        let rows: &[(Hsla, &str, Hsla, &str)] = &[
            (light.comment, "#888888", dark.comment, "#888888"),
            (light.string, "#880000", dark.string, "#e06c75"),
            (light.section, "#880000", dark.section, "#e5c07b"),
            (light.pseudo, "#bc6060", dark.pseudo, "#56b6c2"),
            (light.literal, "#78a960", dark.literal, "#d19a66"),
            (light.addition, "#397300", dark.addition, "#61afef"),
            (light.meta, "#1f7199", dark.meta, "#c678dd"),
            (light.meta_string, "#4d99bf", dark.meta_string, "#4d99bf"),
            (light.base, "#444444", dark.base, ""),
            (light.subst, "#444444", dark.subst, ""),
        ];
        for (light_value, light_hex, dark_value, dark_hex) in rows {
            assert_eq!(hex_of(*light_value), *light_hex);
            if dark_hex.is_empty() {
                // Remapped to the theme's text-1 (`oklch(0.94 0.008 75)` in the browser).
                assert_eq!(*dark_value, dark_theme.text_1);
            } else {
                assert_eq!(hex_of(*dark_value), *dark_hex);
            }
        }
        assert!(light.dark == false && dark.dark);
    }

    #[test]
    fn source_palette_matches_the_measured_codemirror_theme() {
        // Computed styles from the original's source mode (`/tmp/web-syn/source-{light,dark}.json`).
        let light_theme = Theme::new(ThemeMode::Light, Accent::Amber);
        let dark_theme = Theme::new(ThemeMode::Dark, Accent::Amber);
        let light = SourceSyntax::from_theme(&light_theme);
        let dark = SourceSyntax::from_theme(&dark_theme);
        // Sol tokens the theme maps: `--text-1/2/3` and `--link`.
        assert_eq!(light.text_1, light_theme.text_1);
        assert_eq!(light.text_2, light_theme.text_2);
        assert_eq!(light.text_3, light_theme.text_3);
        assert_eq!(light.link, light_theme.link);
        assert_eq!(dark.text_3, dark_theme.text_3);
        assert_eq!(dark.link, dark_theme.link);
        // YFM's code tokens: `.cm-*` computed colours, `#888888` comments in both modes.
        assert_eq!(hex_of(light.comment), "#888888");
        assert_eq!(hex_of(dark.comment), "#888888");
        assert_eq!(hex_of(light.deletion), "#880000");
        assert_eq!(hex_of(dark.deletion), "#e06c75");
        assert_eq!(hex_of(light.section), "#880000");
        assert_eq!(hex_of(dark.section), "#e5c07b");
        assert_eq!(hex_of(light.literal), "#78a960");
        assert_eq!(hex_of(dark.literal), "#d19a66");
        assert_eq!(hex_of(light.addition), "#397300");
        assert_eq!(hex_of(dark.addition), "#61afef");
        assert_eq!(hex_of(light.meta), "#1f7199");
        assert_eq!(hex_of(dark.meta), "#c678dd");
    }

    #[test]
    fn source_markdown_spans_match_the_measured_reference_lines() {
        // The exact reference note's lines + the browser's computed styles per token (`source-light
        // .json`): colours must come out token-for-token. This is the capture-independent evidence
        // that the source surface paints what the CodeMirror theme paints.
        let syntax = SourceSyntax::from_theme(&Theme::new(ThemeMode::Light, Accent::Amber));
        let mut state = MarkdownState::default();
        let line = "# Markdown spans";
        let spans = markdown_line_spans(line, &mut state, &syntax);
        let span = |text: &str| -> MarkdownSpan {
            spans
                .iter()
                .find(|span| &line[span.range.clone()] == text)
                .unwrap_or_else(|| panic!("no span covers {text:?}: {spans:?}"))
                .clone()
        };
        let marker = span("#");
        assert_eq!(marker.color, Some(syntax.text_3));
        // The heading's bold/ink span covers the whole line, so the `#` markers inherit the weight
        // (CodeMirror tags the heading node, with `HeaderMark` overriding only the colour).
        let heading = spans
            .iter()
            .find(|span| span.range.start == 0 && span.weight == Some(FontWeight::BOLD))
            .unwrap();
        assert_eq!(heading.color, Some(syntax.text_1));
        assert_eq!(heading.range, 0..line.len());
    }

    #[test]
    fn measured_inline_source_runs_match_the_reference() {
        let syntax = SourceSyntax::from_theme(&Theme::new(ThemeMode::Light, Accent::Amber));
        let mut state = MarkdownState::default();
        let line = "Some **bold**, *italic*, ~~strike~~, `inline code` and a [link](https://example.com) plus [[Wiki Link]].";
        let spans = markdown_line_spans(line, &mut state, &syntax);
        let find = |text: &str| {
            spans
                .iter()
                .find(|span| &line[span.range.clone()] == text)
                .cloned()
        };
        let strong_marker = find("**").expect("strong marker");
        assert_eq!(strong_marker.color, Some(syntax.text_3));
        assert_eq!(strong_marker.weight, Some(FontWeight::BOLD));
        let bold = find("bold").expect("bold");
        assert_eq!(bold.weight, Some(FontWeight::BOLD));
        assert_eq!(bold.color, None, "strong text keeps the body ink");
        let italic_marker = find("*").expect("emphasis marker");
        assert_eq!(italic_marker.color, Some(syntax.text_3));
        assert!(italic_marker.italic);
        let italic = find("italic").expect("italic");
        assert!(italic.italic && italic.weight.is_none());
        let strike_marker = find("~~").expect("strike marker");
        assert_eq!(strike_marker.color, Some(syntax.text_3));
        assert!(strike_marker.strikethrough);
        assert!(find("strike").expect("strike").strikethrough);
        let inline_code = find("inline code").expect("inline code");
        assert_eq!(inline_code.color, Some(syntax.deletion));
        assert_eq!(hex_of(inline_code.color.unwrap()), "#880000");
        let backtick = find("`").expect("code marker");
        assert_eq!(backtick.color, Some(syntax.text_3));
        let text = find("link").expect("link text");
        assert_eq!(text.color, Some(syntax.link));
        let url = find("https://example.com").expect("link url");
        assert_eq!(url.color, Some(syntax.link));
        let wiki = find("Wiki Link").expect("wiki link text");
        assert_eq!(wiki.color, Some(syntax.link));
        // The wiki link's outer brackets are the link colour; the inner pair is link punctuation.
        // Bracket colours in order: the ordinary link's `[` is Markdown punctuation (`text_3`);
        // the wiki link's outer `[` is the link, its inner `[` is punctuation.
        let brackets = spans
            .iter()
            .filter(|span| &line[span.range.clone()] == "[")
            .map(|span| span.color)
            .collect::<Vec<_>>();
        assert_eq!(
            brackets,
            vec![Some(syntax.text_3), Some(syntax.link), Some(syntax.text_3)]
        );
    }

    #[test]
    fn measured_quote_list_and_fence_runs_match_the_reference() {
        let syntax = SourceSyntax::from_theme(&Theme::new(ThemeMode::Light, Accent::Amber));
        let mut state = MarkdownState::default();
        let quote_line = "> A block quote line";
        let spans = markdown_line_spans(quote_line, &mut state, &syntax);
        let quote = spans
            .iter()
            .find(|span| &quote_line[span.range.clone()] == " A block quote line")
            .unwrap();
        assert_eq!(quote.color, Some(syntax.text_2));
        let marker = spans
            .iter()
            .find(|span| &quote_line[span.range.clone()] == ">")
            .unwrap();
        assert_eq!(marker.color, Some(syntax.text_3));

        let bullet_line = "- bullet item";
        let mut state = MarkdownState::default();
        let spans = markdown_line_spans(bullet_line, &mut state, &syntax);
        assert_eq!(
            spans
                .iter()
                .find(|span| &bullet_line[span.range.clone()] == "-")
                .unwrap()
                .color,
            Some(syntax.text_3)
        );
        let ordered_line = "1. numbered item";
        let mut state = MarkdownState::default();
        let spans = markdown_line_spans(ordered_line, &mut state, &syntax);
        assert_eq!(
            spans
                .iter()
                .find(|span| &ordered_line[span.range.clone()] == "1.")
                .unwrap()
                .color,
            Some(syntax.text_3)
        );

        // ```sql: the fence run is text_3; the info string is `labelName` (no theme rule → body ink).
        let fence_line = "```sql";
        let mut state = MarkdownState::default();
        let spans = markdown_line_spans(fence_line, &mut state, &syntax);
        assert_eq!(&fence_line[spans[0].range.clone()], "```");
        assert_eq!(spans[0].color, Some(syntax.text_3));
        assert!(
            spans.iter().all(|span| span.range.start != 3),
            "the language label is unstyled"
        );

        // The SQL body: keywords bold body ink, numbers deletion, comment `#888888`.
        let sql = "SELECT id, name FROM users WHERE id = 1 AND active = true; -- note";
        let spans = markdown_line_spans(sql, &mut state, &syntax);
        let keyword = spans
            .iter()
            .find(|span| &sql[span.range.clone()] == "SELECT")
            .unwrap();
        assert_eq!(keyword.color, Some(syntax.text_1));
        assert_eq!(keyword.weight, Some(FontWeight::BOLD));
        let number = spans
            .iter()
            .find(|span| &sql[span.range.clone()] == "1")
            .unwrap();
        assert_eq!(number.color, Some(syntax.deletion));
        let literal = spans
            .iter()
            .find(|span| &sql[span.range.clone()] == "true")
            .unwrap();
        assert_eq!(literal.color, Some(syntax.literal));
        let comment = spans
            .iter()
            .find(|span| &sql[span.range.clone()] == "-- note")
            .unwrap();
        assert_eq!(comment.color, Some(syntax.comment));
    }

    #[test]
    fn measured_json_source_runs_match_the_reference() {
        let syntax = SourceSyntax::from_theme(&Theme::new(ThemeMode::Light, Accent::Amber));
        let mut state = MarkdownState::default();
        markdown_line_spans("```json", &mut state, &syntax);
        let json =
            "{\"name\": \"gravity\", \"version\": 2, \"ok\": true, \"nested\": {\"level\": null}}";
        let spans = markdown_line_spans(json, &mut state, &syntax);
        let find = |text: &str| {
            spans
                .iter()
                .find(|span| &json[span.range.clone()] == text)
                .cloned()
        };
        assert_eq!(
            find("\"gravity\"").expect("string").color,
            Some(syntax.deletion)
        );
        assert_eq!(find("2").expect("number").color, Some(syntax.deletion));
        assert_eq!(find("true").expect("literal").color, Some(syntax.literal));
        assert_eq!(find("null").expect("literal").color, Some(syntax.literal));
        // JSON keys are `hljs-attr` → body ink in the CodeMirror theme.
        assert_eq!(find("\"name\"").expect("key").color, Some(syntax.text_1));
    }

    #[test]
    fn source_syntax_detect_falls_back_without_a_known_accent() {
        // A selection wash whose RGB matches no swatch (a future theme, or a transparent value)
        // keeps the amber link ink and the correct light/dark split instead of panicking.
        let theme = Theme::new(ThemeMode::Light, Accent::Amber);
        let odd_wash = Hsla::from(rgb(0x123456));
        let detected = SourceSyntax::detect(theme.text_1, odd_wash);
        assert_eq!(detected, SourceSyntax::from_theme(&theme));
        // Mid-lightness ink counts as dark; the two real `--text-1` values are far apart.
        assert!(SourceSyntax::detect(gpui::white(), gpui::black()).dark);
        assert!(!SourceSyntax::detect(gpui::black(), gpui::white()).dark);
    }

    #[test]
    fn source_embedded_code_uses_the_codemirror_token_rules() {
        let syntax = SourceSyntax::from_theme(&light());
        let text = "const answer = 42; // note";
        let runs = source_code_runs("js", text, &syntax);
        let mut cursor = 0;
        for run in &runs {
            assert_eq!(run.range.start, cursor);
            cursor = run.range.end;
        }
        assert_eq!(cursor, text.len());
        let keyword = runs
            .iter()
            .find(|run| &text[run.range.clone()] == "const")
            .unwrap();
        assert!(keyword.bold);
        assert_eq!(keyword.color, syntax.text_1);
        let number = runs
            .iter()
            .find(|run| &text[run.range.clone()] == "42")
            .unwrap();
        assert_eq!(number.color, syntax.deletion);
        let comment = runs
            .iter()
            .find(|run| text[run.range.clone()].starts_with("//"))
            .unwrap();
        assert_eq!(comment.color, syntax.comment);
    }
}

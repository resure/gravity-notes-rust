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
//! port. The fenced-code tokenizer covers every language the code-block picker offers (all
//! twenty-nine tokens of `languages.ts`, plus the picker ids' highlight.js aliases) and the
//! data/config languages the reference's lazily-loaded full highlight.js build is commonly asked
//! for: `ini`, `makefile`, `nix`, `diff`, `dockerfile`, `properties`-style files, and the
//! C-family branches those grammars share (`objectivec`, `dart`, `scala`, `groovy`, `arduino`,
//! `glsl`). A fence naming a language highlight.js does not ship — or one of the long-tail
//! grammars this port has not hand-written — stays one plain run, which is exactly what the
//! reference paints for an unregistered fence; `plaintext`/`text` are plain by definition.
//!
//! Every language's keyword/type/literal/built-in tables are extracted from the highlight.js
//! 11.12 grammars the original registers, so a word is classified exactly as the reference's
//! regex keyword engine classifies it. The generated tables live below in the language-data
//! section; the scanners are hand-written and strictly linear in the text (no regex).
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
        // `.hljs-meta-keyword` (C preprocessor directives) and `.hljs-doctag` (PHP docblock tags)
        // are only ever nested inside the meta/comment span in the reference DOM and therefore
        // inherit its ink; the flat run model paints them with that parent colour plus the bold
        // the YFM rules give them.
        MetaKeyword => (palette.meta, true),
        Doctag => (palette.comment, true),
        MetaString => (palette.meta_string, false),
        // `.hljs-keyword, .hljs-attribute, .hljs-selector-tag, .hljs-name { font-weight: 700 }`
        // (no colour of their own: they keep `.hljs`'s).
        Keyword | Attribute | SelectorTag | Name => (palette.base, true),
        // Rust macro invocations (`println!`) are `hljs-built_in` in the reference.
        Macro => (palette.addition, false),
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
        // In the reference DOM these classes only appear nested inside a `meta`/`comment` span,
        // so the CSS custom highlight groups paint them with the parent's colour.
        MetaKeyword => Some(palette.meta),
        Doctag => Some(palette.comment),
        // Rust macro invocations are `hljs-built_in`.
        Macro => Some(palette.addition),
        // `keyword`, `attribute`, `selector-tag`, `name`, `meta-string`, punctuation/operators/
        // params, `attr`/`property` and the tag chrome are absent from GROUPS on purpose.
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

// ── highlight.js language data ───────────────────────────────────────────────────────────────
// Keyword/type/literal/built-in tables extracted verbatim from the highlight.js 11.12 grammars the
// original registers, so a word is classified exactly as the reference's regex keyword engine
// classifies it. The lists are constant, so a membership test is a linear scan (constant work per
// word: the tokenizer stays O(n)).

// c
static C_KEYWORD: &[&str] = &[
    "asm",
    "auto",
    "break",
    "case",
    "continue",
    "default",
    "do",
    "else",
    "enum",
    "extern",
    "for",
    "fortran",
    "goto",
    "if",
    "inline",
    "register",
    "restrict",
    "return",
    "sizeof",
    "typeof",
    "typeof_unqual",
    "struct",
    "switch",
    "typedef",
    "union",
    "volatile",
    "while",
    "_Alignas",
    "_Alignof",
    "_Atomic",
    "_Generic",
    "_Noreturn",
    "_Static_assert",
    "_Thread_local",
    "alignas",
    "alignof",
    "noreturn",
    "static_assert",
    "thread_local",
    "_Pragma",
];
static C_TYPE: &[&str] = &[
    "float",
    "double",
    "signed",
    "unsigned",
    "int",
    "short",
    "long",
    "char",
    "void",
    "_Bool",
    "_BitInt",
    "_Complex",
    "_Imaginary",
    "_Decimal32",
    "_Decimal64",
    "_Decimal96",
    "_Decimal128",
    "_Decimal64x",
    "_Decimal128x",
    "_Float16",
    "_Float32",
    "_Float64",
    "_Float128",
    "_Float32x",
    "_Float64x",
    "_Float128x",
    "const",
    "static",
    "constexpr",
    "complex",
    "bool",
    "imaginary",
];
static C_LITERAL: &[&str] = &["true", "false", "NULL"];
static C_BUILT_IN: &[&str] = &[
    "std",
    "string",
    "wstring",
    "cin",
    "cout",
    "cerr",
    "clog",
    "stdin",
    "stdout",
    "stderr",
    "stringstream",
    "istringstream",
    "ostringstream",
    "auto_ptr",
    "deque",
    "list",
    "queue",
    "stack",
    "vector",
    "map",
    "set",
    "pair",
    "bitset",
    "multiset",
    "multimap",
    "unordered_set",
    "unordered_map",
    "unordered_multiset",
    "unordered_multimap",
    "priority_queue",
    "make_pair",
    "array",
    "shared_ptr",
    "abort",
    "terminate",
    "abs",
    "acos",
    "asin",
    "atan2",
    "atan",
    "calloc",
    "ceil",
    "cosh",
    "cos",
    "exit",
    "exp",
    "fabs",
    "floor",
    "fmod",
    "fprintf",
    "fputs",
    "free",
    "frexp",
    "fscanf",
    "future",
    "isalnum",
    "isalpha",
    "iscntrl",
    "isdigit",
    "isgraph",
    "islower",
    "isprint",
    "ispunct",
    "isspace",
    "isupper",
    "isxdigit",
    "tolower",
    "toupper",
    "labs",
    "ldexp",
    "log10",
    "log",
    "malloc",
    "realloc",
    "memchr",
    "memcmp",
    "memcpy",
    "memset",
    "modf",
    "pow",
    "printf",
    "putchar",
    "puts",
    "scanf",
    "sinh",
    "sin",
    "snprintf",
    "sprintf",
    "sqrt",
    "sscanf",
    "strcat",
    "strchr",
    "strcmp",
    "strcpy",
    "strcspn",
    "strlen",
    "strncat",
    "strncmp",
    "strncpy",
    "strpbrk",
    "strrchr",
    "strspn",
    "strstr",
    "tanh",
    "tan",
    "vfprintf",
    "vprintf",
    "vsprintf",
    "endl",
    "initializer_list",
    "unique_ptr",
];

// cpp
static CPP_KEYWORD: &[&str] = &[
    "alignas",
    "alignof",
    "and",
    "and_eq",
    "asm",
    "atomic_cancel",
    "atomic_commit",
    "atomic_noexcept",
    "auto",
    "bitand",
    "bitor",
    "break",
    "case",
    "catch",
    "class",
    "co_await",
    "co_return",
    "co_yield",
    "compl",
    "concept",
    "const_cast",
    "consteval",
    "constexpr",
    "constinit",
    "continue",
    "decltype",
    "default",
    "delete",
    "do",
    "dynamic_cast",
    "else",
    "enum",
    "explicit",
    "export",
    "extern",
    "false",
    "final",
    "for",
    "friend",
    "goto",
    "if",
    "import",
    "inline",
    "module",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "not",
    "not_eq",
    "nullptr",
    "operator",
    "or",
    "or_eq",
    "override",
    "private",
    "protected",
    "public",
    "reflexpr",
    "register",
    "reinterpret_cast",
    "requires",
    "return",
    "sizeof",
    "static_assert",
    "static_cast",
    "struct",
    "switch",
    "synchronized",
    "template",
    "this",
    "thread_local",
    "throw",
    "transaction_safe",
    "transaction_safe_dynamic",
    "true",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "using",
    "virtual",
    "volatile",
    "while",
    "xor",
    "xor_eq",
];
static CPP_TYPE: &[&str] = &[
    "bool", "char", "char16_t", "char32_t", "char8_t", "double", "float", "int", "long", "short",
    "void", "wchar_t", "unsigned", "signed", "const", "static",
];
static CPP_LITERAL: &[&str] = &["NULL", "false", "nullopt", "nullptr", "true"];
static CPP_BUILT_IN: &[&str] = &["_Pragma"];

// csharp
static CSHARP_KEYWORD: &[&str] = &[
    "abstract",
    "as",
    "base",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "do",
    "else",
    "event",
    "explicit",
    "extern",
    "finally",
    "fixed",
    "for",
    "foreach",
    "goto",
    "if",
    "implicit",
    "in",
    "interface",
    "internal",
    "is",
    "lock",
    "namespace",
    "new",
    "operator",
    "out",
    "override",
    "params",
    "private",
    "protected",
    "public",
    "readonly",
    "record",
    "ref",
    "return",
    "scoped",
    "sealed",
    "sizeof",
    "stackalloc",
    "static",
    "struct",
    "switch",
    "this",
    "throw",
    "try",
    "typeof",
    "unchecked",
    "unsafe",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
    "add",
    "alias",
    "and",
    "ascending",
    "args",
    "async",
    "await",
    "by",
    "descending",
    "dynamic",
    "equals",
    "file",
    "from",
    "get",
    "global",
    "group",
    "init",
    "into",
    "join",
    "let",
    "nameof",
    "not",
    "notnull",
    "on",
    "or",
    "orderby",
    "partial",
    "remove",
    "required",
    "select",
    "set",
    "unmanaged",
    "value",
    "var",
    "when",
    "where",
    "with",
    "yield",
];
static CSHARP_LITERAL: &[&str] = &["default", "false", "null", "true"];
static CSHARP_BUILT_IN: &[&str] = &[
    "bool", "byte", "char", "decimal", "delegate", "double", "dynamic", "enum", "float", "int",
    "long", "nint", "nuint", "object", "sbyte", "short", "string", "ulong", "uint", "ushort",
];

// java
static JAVA_KEYWORD: &[&str] = &[
    "synchronized",
    "abstract",
    "private",
    "var",
    "static",
    "if",
    "for",
    "while",
    "strictfp",
    "finally",
    "protected",
    "import",
    "native",
    "final",
    "enum",
    "else",
    "break",
    "transient",
    "catch",
    "instanceof",
    "volatile",
    "case",
    "assert",
    "package",
    "default",
    "public",
    "try",
    "switch",
    "continue",
    "throws",
    "module",
    "requires",
    "exports",
    "do",
    "sealed",
    "yield",
    "permits",
    "goto",
    "when",
    "class",
    "interface",
    "extends",
    "implements",
    "new",
    "return",
    "throw",
];
static JAVA_TYPE: &[&str] = &[
    "char", "boolean", "long", "float", "int", "byte", "short", "double", "void",
];
static JAVA_LITERAL: &[&str] = &["false", "true", "null"];
static JAVA_BUILT_IN: &[&str] = &["super", "this"];

// kotlin
static KOTLIN_KEYWORD: &[&str] = &[
    "abstract",
    "as",
    "val",
    "var",
    "vararg",
    "get",
    "set",
    "class",
    "object",
    "open",
    "private",
    "protected",
    "public",
    "noinline",
    "crossinline",
    "dynamic",
    "final",
    "enum",
    "if",
    "else",
    "do",
    "while",
    "for",
    "when",
    "throw",
    "try",
    "catch",
    "finally",
    "import",
    "package",
    "is",
    "in",
    "fun",
    "override",
    "companion",
    "reified",
    "inline",
    "lateinit",
    "init",
    "interface",
    "annotation",
    "data",
    "sealed",
    "internal",
    "infix",
    "operator",
    "out",
    "by",
    "constructor",
    "super",
    "tailrec",
    "where",
    "const",
    "inner",
    "suspend",
    "typealias",
    "external",
    "expect",
    "actual",
];
static KOTLIN_LITERAL: &[&str] = &["true", "false", "null"];
static KOTLIN_BUILT_IN: &[&str] = &[
    "Byte", "Short", "Char", "Int", "Long", "Boolean", "Float", "Double", "Void", "Unit", "Nothing",
];

// swift
static SWIFT_KEYWORD: &[&str] = &[
    "actor",
    "any",
    "associatedtype",
    "async",
    "await",
    "as",
    "borrowing",
    "break",
    "case",
    "catch",
    "class",
    "consume",
    "consuming",
    "continue",
    "convenience",
    "copy",
    "default",
    "defer",
    "deinit",
    "didSet",
    "distributed",
    "do",
    "dynamic",
    "each",
    "else",
    "enum",
    "extension",
    "fallthrough",
    "fileprivate",
    "final",
    "for",
    "func",
    "get",
    "guard",
    "if",
    "import",
    "indirect",
    "infix",
    "inout",
    "internal",
    "in",
    "is",
    "isolated",
    "nonisolated",
    "lazy",
    "let",
    "macro",
    "mutating",
    "nonmutating",
    "open",
    "operator",
    "optional",
    "override",
    "package",
    "postfix",
    "precedencegroup",
    "prefix",
    "private",
    "protocol",
    "public",
    "repeat",
    "required",
    "rethrows",
    "return",
    "set",
    "some",
    "static",
    "struct",
    "subscript",
    "super",
    "switch",
    "throws",
    "throw",
    "try",
    "typealias",
    "unowned",
    "var",
    "weak",
    "where",
    "while",
    "willSet",
    "_",
    "Any",
    "Self",
    "#colorLiteral",
    "#column",
    "#dsohandle",
    "#else",
    "#elseif",
    "#endif",
    "#error",
    "#file",
    "#fileID",
    "#fileLiteral",
    "#filePath",
    "#function",
    "#if",
    "#imageLiteral",
    "#keyPath",
    "#line",
    "#selector",
    "#sourceLocation",
    "#warning",
];
static SWIFT_LITERAL: &[&str] = &["false", "nil", "true"];

// go
static GO_KEYWORD: &[&str] = &[
    "break",
    "case",
    "chan",
    "const",
    "continue",
    "default",
    "defer",
    "else",
    "fallthrough",
    "for",
    "func",
    "go",
    "goto",
    "if",
    "import",
    "interface",
    "map",
    "package",
    "range",
    "return",
    "select",
    "struct",
    "switch",
    "type",
    "var",
];
static GO_TYPE: &[&str] = &[
    "bool",
    "byte",
    "complex64",
    "complex128",
    "error",
    "float32",
    "float64",
    "int8",
    "int16",
    "int32",
    "int64",
    "string",
    "uint8",
    "uint16",
    "uint32",
    "uint64",
    "int",
    "uint",
    "uintptr",
    "rune",
];
static GO_LITERAL: &[&str] = &["true", "false", "iota", "nil"];
static GO_BUILT_IN: &[&str] = &[
    "append", "cap", "close", "complex", "copy", "imag", "len", "make", "new", "panic", "print",
    "println", "real", "recover", "delete",
];

// php
static PHP_KEYWORD: &[&str] = &[
    "__CLASS__",
    "__DIR__",
    "__FILE__",
    "__FUNCTION__",
    "__COMPILER_HALT_OFFSET__",
    "__LINE__",
    "__METHOD__",
    "__NAMESPACE__",
    "__TRAIT__",
    "die",
    "echo",
    "exit",
    "include",
    "include_once",
    "print",
    "require",
    "require_once",
    "array",
    "abstract",
    "and",
    "as",
    "binary",
    "bool",
    "boolean",
    "break",
    "callable",
    "case",
    "catch",
    "class",
    "clone",
    "const",
    "continue",
    "declare",
    "default",
    "do",
    "double",
    "else",
    "elseif",
    "empty",
    "enddeclare",
    "endfor",
    "endforeach",
    "endif",
    "endswitch",
    "endwhile",
    "enum",
    "eval",
    "extends",
    "final",
    "finally",
    "float",
    "for",
    "foreach",
    "from",
    "global",
    "goto",
    "if",
    "implements",
    "instanceof",
    "insteadof",
    "int",
    "integer",
    "interface",
    "isset",
    "iterable",
    "list",
    "match",
    "mixed",
    "new",
    "never",
    "object",
    "or",
    "private",
    "protected",
    "public",
    "readonly",
    "real",
    "return",
    "string",
    "switch",
    "throw",
    "trait",
    "try",
    "unset",
    "use",
    "var",
    "void",
    "while",
    "xor",
    "yield",
    "namespace",
    "function",
    "fn",
];
static PHP_LITERAL: &[&str] = &["false", "FALSE", "null", "NULL", "true", "TRUE"];
static PHP_BUILT_IN: &[&str] = &[
    "Error",
    "AppendIterator",
    "ArgumentCountError",
    "ArithmeticError",
    "ArrayIterator",
    "ArrayObject",
    "AssertionError",
    "BadFunctionCallException",
    "BadMethodCallException",
    "CachingIterator",
    "CallbackFilterIterator",
    "CompileError",
    "Countable",
    "DirectoryIterator",
    "DivisionByZeroError",
    "DomainException",
    "EmptyIterator",
    "ErrorException",
    "Exception",
    "FilesystemIterator",
    "FilterIterator",
    "GlobIterator",
    "InfiniteIterator",
    "InvalidArgumentException",
    "IteratorIterator",
    "LengthException",
    "LimitIterator",
    "LogicException",
    "MultipleIterator",
    "NoRewindIterator",
    "OutOfBoundsException",
    "OutOfRangeException",
    "OuterIterator",
    "OverflowException",
    "ParentIterator",
    "ParseError",
    "RangeException",
    "RecursiveArrayIterator",
    "RecursiveCachingIterator",
    "RecursiveCallbackFilterIterator",
    "RecursiveDirectoryIterator",
    "RecursiveFilterIterator",
    "RecursiveIterator",
    "RecursiveIteratorIterator",
    "RecursiveRegexIterator",
    "RecursiveTreeIterator",
    "RegexIterator",
    "RuntimeException",
    "SeekableIterator",
    "SplDoublyLinkedList",
    "SplFileInfo",
    "SplFileObject",
    "SplFixedArray",
    "SplHeap",
    "SplMaxHeap",
    "SplMinHeap",
    "SplObjectStorage",
    "SplObserver",
    "SplPriorityQueue",
    "SplQueue",
    "SplStack",
    "SplSubject",
    "SplTempFileObject",
    "TypeError",
    "UnderflowException",
    "UnexpectedValueException",
    "UnhandledMatchError",
    "ArrayAccess",
    "BackedEnum",
    "Closure",
    "Fiber",
    "Generator",
    "Iterator",
    "IteratorAggregate",
    "Serializable",
    "Stringable",
    "Throwable",
    "Traversable",
    "UnitEnum",
    "WeakReference",
    "WeakMap",
    "Directory",
    "__PHP_Incomplete_Class",
    "parent",
    "php_user_filter",
    "self",
    "static",
    "stdClass",
];

// objectivec
static OBJC_KEYWORD: &[&str] = &[
    "while",
    "export",
    "sizeof",
    "typedef",
    "const",
    "struct",
    "for",
    "union",
    "volatile",
    "static",
    "mutable",
    "if",
    "do",
    "return",
    "goto",
    "enum",
    "else",
    "break",
    "extern",
    "asm",
    "case",
    "default",
    "register",
    "explicit",
    "typename",
    "switch",
    "continue",
    "inline",
    "readonly",
    "assign",
    "readwrite",
    "self",
    "@synchronized",
    "id",
    "typeof",
    "nonatomic",
    "IBOutlet",
    "IBAction",
    "strong",
    "weak",
    "copy",
    "in",
    "out",
    "inout",
    "bycopy",
    "byref",
    "oneway",
    "__strong",
    "__weak",
    "__block",
    "__autoreleasing",
    "@private",
    "@protected",
    "@public",
    "@try",
    "@property",
    "@end",
    "@throw",
    "@catch",
    "@finally",
    "@autoreleasepool",
    "@synthesize",
    "@dynamic",
    "@selector",
    "@optional",
    "@required",
    "@encode",
    "@package",
    "@import",
    "@defs",
    "@compatibility_alias",
    "__bridge",
    "__bridge_transfer",
    "__bridge_retained",
    "__bridge_retain",
    "__covariant",
    "__contravariant",
    "__kindof",
    "_Nonnull",
    "_Nullable",
    "_Null_unspecified",
    "__FUNCTION__",
    "__PRETTY_FUNCTION__",
    "__attribute__",
    "getter",
    "setter",
    "retain",
    "unsafe_unretained",
    "nonnull",
    "nullable",
    "null_unspecified",
    "null_resettable",
    "class",
    "instancetype",
    "NS_DESIGNATED_INITIALIZER",
    "NS_UNAVAILABLE",
    "NS_REQUIRES_SUPER",
    "NS_RETURNS_INNER_POINTER",
    "NS_INLINE",
    "NS_AVAILABLE",
    "NS_DEPRECATED",
    "NS_ENUM",
    "NS_OPTIONS",
    "NS_SWIFT_UNAVAILABLE",
    "NS_ASSUME_NONNULL_BEGIN",
    "NS_ASSUME_NONNULL_END",
    "NS_REFINED_FOR_SWIFT",
    "NS_SWIFT_NAME",
    "NS_SWIFT_NOTHROW",
    "NS_DURING",
    "NS_HANDLER",
    "NS_ENDHANDLER",
    "NS_VALUERETURN",
    "NS_VOIDRETURN",
];
static OBJC_TYPE: &[&str] = &[
    "int", "float", "char", "unsigned", "signed", "short", "long", "double", "wchar_t", "unichar",
    "void", "bool", "BOOL", "id", "_Bool",
];
static OBJC_LITERAL: &[&str] = &["false", "true", "FALSE", "TRUE", "nil", "YES", "NO", "NULL"];
static OBJC_BUILT_IN: &[&str] = &[
    "dispatch_once_t",
    "dispatch_queue_t",
    "dispatch_sync",
    "dispatch_async",
    "dispatch_once",
    "NSString",
    "NSMutableString",
    "NSArray",
    "NSMutableArray",
    "NSDictionary",
    "NSMutableDictionary",
    "NSNumber",
    "NSObject",
    "NSData",
    "NSMutableData",
    "NSError",
    "NSURL",
    "NSURLRequest",
    "NSDate",
    "NSSet",
    "NSMutableSet",
    "NSLog",
    "NSValue",
    "NSNull",
    "NSUInteger",
    "NSInteger",
    "CGFloat",
    "CGRect",
    "CGPoint",
    "CGSize",
    "BOOL",
    "YES",
    "NO",
    "nil",
    "id",
];

// dart
static DART_KEYWORD: &[&str] = &[
    "abstract",
    "as",
    "assert",
    "async",
    "await",
    "base",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "covariant",
    "default",
    "deferred",
    "do",
    "dynamic",
    "else",
    "enum",
    "export",
    "extends",
    "extension",
    "external",
    "factory",
    "false",
    "final",
    "finally",
    "for",
    "Function",
    "get",
    "hide",
    "if",
    "implements",
    "import",
    "in",
    "interface",
    "is",
    "late",
    "library",
    "mixin",
    "new",
    "null",
    "on",
    "operator",
    "part",
    "required",
    "rethrow",
    "return",
    "sealed",
    "set",
    "show",
    "static",
    "super",
    "switch",
    "sync",
    "this",
    "throw",
    "true",
    "try",
    "typedef",
    "var",
    "void",
    "when",
    "while",
    "with",
    "yield",
];
static DART_BUILT_IN: &[&str] = &[
    "Comparable",
    "DateTime",
    "Duration",
    "Function",
    "Iterable",
    "Iterator",
    "List",
    "Map",
    "Match",
    "Object",
    "Pattern",
    "RegExp",
    "Set",
    "Stopwatch",
    "String",
    "StringBuffer",
    "StringSink",
    "Symbol",
    "Type",
    "Uri",
    "bool",
    "double",
    "int",
    "num",
    "Element",
    "ElementList",
    "Never",
    "Null",
    "dynamic",
    "print",
    "document",
    "querySelector",
    "querySelectorAll",
    "window",
];

// scala
static SCALA_KEYWORD: &[&str] = &[
    "type",
    "yield",
    "lazy",
    "override",
    "def",
    "with",
    "val",
    "var",
    "sealed",
    "abstract",
    "private",
    "trait",
    "object",
    "if",
    "then",
    "forSome",
    "for",
    "while",
    "do",
    "throw",
    "finally",
    "protected",
    "extends",
    "import",
    "final",
    "return",
    "else",
    "break",
    "new",
    "catch",
    "super",
    "class",
    "case",
    "package",
    "default",
    "try",
    "this",
    "match",
    "continue",
    "throws",
    "implicit",
    "export",
    "enum",
    "given",
    "transparent",
];
static SCALA_LITERAL: &[&str] = &["true", "false", "null"];

// groovy
static GROOVY_KEYWORD: &[&str] = &[
    "def",
    "as",
    "in",
    "assert",
    "trait",
    "abstract",
    "static",
    "volatile",
    "transient",
    "public",
    "private",
    "protected",
    "synchronized",
    "final",
    "class",
    "interface",
    "enum",
    "if",
    "else",
    "for",
    "while",
    "switch",
    "case",
    "break",
    "default",
    "continue",
    "throw",
    "throws",
    "try",
    "catch",
    "finally",
    "implements",
    "extends",
    "new",
    "import",
    "package",
    "return",
    "instanceof",
    "var",
];
static GROOVY_TYPE: &[&str] = &[
    "byte", "short", "char", "int", "long", "boolean", "float", "double", "void",
];
static GROOVY_LITERAL: &[&str] = &["true", "false", "null"];

// arduino
static ARDUINO_KEYWORD: &[&str] = &[
    "alignas",
    "alignof",
    "and",
    "and_eq",
    "asm",
    "atomic_cancel",
    "atomic_commit",
    "atomic_noexcept",
    "auto",
    "bitand",
    "bitor",
    "break",
    "case",
    "catch",
    "class",
    "co_await",
    "co_return",
    "co_yield",
    "compl",
    "concept",
    "const_cast",
    "consteval",
    "constexpr",
    "constinit",
    "continue",
    "decltype",
    "default",
    "delete",
    "do",
    "dynamic_cast",
    "else",
    "enum",
    "explicit",
    "export",
    "extern",
    "false",
    "final",
    "for",
    "friend",
    "goto",
    "if",
    "import",
    "inline",
    "module",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "not",
    "not_eq",
    "nullptr",
    "operator",
    "or",
    "or_eq",
    "override",
    "private",
    "protected",
    "public",
    "reflexpr",
    "register",
    "reinterpret_cast",
    "requires",
    "return",
    "sizeof",
    "static_assert",
    "static_cast",
    "struct",
    "switch",
    "synchronized",
    "template",
    "this",
    "thread_local",
    "throw",
    "transaction_safe",
    "transaction_safe_dynamic",
    "true",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "using",
    "virtual",
    "volatile",
    "while",
    "xor",
    "xor_eq",
];
static ARDUINO_TYPE: &[&str] = &[
    "bool", "char", "char16_t", "char32_t", "char8_t", "double", "float", "int", "long", "short",
    "void", "wchar_t", "unsigned", "signed", "const", "static", "boolean", "byte", "word",
    "String",
];
static ARDUINO_LITERAL: &[&str] = &[
    "NULL",
    "false",
    "nullopt",
    "nullptr",
    "true",
    "DIGITAL_MESSAGE",
    "FIRMATA_STRING",
    "ANALOG_MESSAGE",
    "REPORT_DIGITAL",
    "REPORT_ANALOG",
    "INPUT_PULLUP",
    "SET_PIN_MODE",
    "INTERNAL2V56",
    "SYSTEM_RESET",
    "LED_BUILTIN",
    "INTERNAL1V1",
    "SYSEX_START",
    "INTERNAL",
    "EXTERNAL",
    "DEFAULT",
    "OUTPUT",
    "INPUT",
    "HIGH",
    "LOW",
];
static ARDUINO_BUILT_IN: &[&str] = &[
    "_Pragma",
    "KeyboardController",
    "MouseController",
    "SoftwareSerial",
    "EthernetServer",
    "EthernetClient",
    "LiquidCrystal",
    "RobotControl",
    "GSMVoiceCall",
    "EthernetUDP",
    "EsploraTFT",
    "HttpClient",
    "RobotMotor",
    "WiFiClient",
    "GSMScanner",
    "FileSystem",
    "Scheduler",
    "GSMServer",
    "YunClient",
    "YunServer",
    "IPAddress",
    "GSMClient",
    "GSMModem",
    "Keyboard",
    "Ethernet",
    "Console",
    "GSMBand",
    "Esplora",
    "Stepper",
    "Process",
    "WiFiUDP",
    "GSM_SMS",
    "Mailbox",
    "USBHost",
    "Firmata",
    "PImage",
    "Client",
    "Server",
    "GSMPIN",
    "FileIO",
    "Bridge",
    "Serial",
    "EEPROM",
    "Stream",
    "Mouse",
    "Audio",
    "Servo",
    "File",
    "Task",
    "GPRS",
    "WiFi",
    "Wire",
    "TFT",
    "GSM",
    "SPI",
    "SD",
    "pinMode",
    "digitalWrite",
    "digitalRead",
    "analogRead",
    "analogWrite",
    "analogReference",
    "millis",
    "micros",
    "delay",
    "delayMicroseconds",
    "map",
    "constrain",
    "random",
    "randomSeed",
    "tone",
    "noTone",
    "pulseIn",
    "shiftIn",
    "shiftOut",
    "attachInterrupt",
    "detachInterrupt",
    "Serial",
    "Serial1",
    "Serial2",
    "Serial3",
    "yield",
    "interrupts",
    "noInterrupts",
];

// glsl
static GLSL_KEYWORD: &[&str] = &[
    "break",
    "continue",
    "discard",
    "do",
    "else",
    "for",
    "if",
    "return",
    "while",
    "switch",
    "case",
    "default",
    "attribute",
    "binding",
    "buffer",
    "ccw",
    "centroid",
    "varying",
    "coherent",
    "column_major",
    "const",
    "cw",
    "depth_any",
    "depth_greater",
    "depth_less",
    "depth_unchanged",
    "early_fragment_tests",
    "equal_spacing",
    "flat",
    "fractional_even_spacing",
    "fractional_odd_spacing",
    "highp",
    "in",
    "index",
    "inout",
    "invariant",
    "invocations",
    "isolines",
    "layout",
    "line_strip",
    "lines",
    "lines_adjacency",
    "local_size_x",
    "local_size_y",
    "local_size_z",
    "location",
    "lowp",
    "max_vertices",
    "mediump",
    "noperspective",
    "offset",
    "origin_upper_left",
    "out",
    "packed",
    "patch",
    "pixel_center_integer",
    "point_mode",
    "points",
    "precise",
    "precision",
    "quads",
    "r11f_g11f_b10f",
    "r16",
    "r16_snorm",
    "r16f",
    "r16i",
    "r16ui",
    "r32f",
    "r32i",
    "r32ui",
    "r8",
    "r8_snorm",
    "r8i",
    "r8ui",
    "readonly",
    "restrict",
    "rg16",
    "rg16_snorm",
    "rg16f",
    "rg16i",
    "rg16ui",
    "rg32f",
    "rg32i",
    "rg32ui",
    "rg8",
    "rg8_snorm",
    "rg8i",
    "rg8ui",
    "rgb10_a2",
    "rgb10_a2ui",
    "rgba16",
    "rgba16_snorm",
    "rgba16f",
    "rgba16i",
    "rgba16ui",
    "rgba32f",
    "rgba32i",
    "rgba32ui",
    "rgba8",
    "rgba8_snorm",
    "rgba8i",
    "rgba8ui",
    "row_major",
    "sample",
    "shared",
    "smooth",
    "std140",
    "std430",
    "stream",
    "triangle_strip",
    "triangles",
    "triangles_adjacency",
    "uniform",
    "vertices",
    "volatile",
    "writeonly",
];
static GLSL_TYPE: &[&str] = &[
    "atomic_uint",
    "bool",
    "bvec2",
    "bvec3",
    "bvec4",
    "dmat2",
    "dmat2x2",
    "dmat2x3",
    "dmat2x4",
    "dmat3",
    "dmat3x2",
    "dmat3x3",
    "dmat3x4",
    "dmat4",
    "dmat4x2",
    "dmat4x3",
    "dmat4x4",
    "double",
    "dvec2",
    "dvec3",
    "dvec4",
    "float",
    "iimage1D",
    "iimage1DArray",
    "iimage2D",
    "iimage2DArray",
    "iimage2DMS",
    "iimage2DMSArray",
    "iimage2DRect",
    "iimage3D",
    "iimageBuffer",
    "iimageCube",
    "iimageCubeArray",
    "image1D",
    "image1DArray",
    "image2D",
    "image2DArray",
    "image2DMS",
    "image2DMSArray",
    "image2DRect",
    "image3D",
    "imageBuffer",
    "imageCube",
    "imageCubeArray",
    "int",
    "isampler1D",
    "isampler1DArray",
    "isampler2D",
    "isampler2DArray",
    "isampler2DMS",
    "isampler2DMSArray",
    "isampler2DRect",
    "isampler3D",
    "isamplerBuffer",
    "isamplerCube",
    "isamplerCubeArray",
    "ivec2",
    "ivec3",
    "ivec4",
    "mat2",
    "mat2x2",
    "mat2x3",
    "mat2x4",
    "mat3",
    "mat3x2",
    "mat3x3",
    "mat3x4",
    "mat4",
    "mat4x2",
    "mat4x3",
    "mat4x4",
    "sampler1D",
    "sampler1DArray",
    "sampler1DArrayShadow",
    "sampler1DShadow",
    "sampler2D",
    "sampler2DArray",
    "sampler2DArrayShadow",
    "sampler2DMS",
    "sampler2DMSArray",
    "sampler2DRect",
    "sampler2DRectShadow",
    "sampler2DShadow",
    "sampler3D",
    "samplerBuffer",
    "samplerCube",
    "samplerCubeArray",
    "samplerCubeArrayShadow",
    "samplerCubeShadow",
    "uimage1DArray",
    "uimage2D",
    "uimage2DArray",
    "uimage2DMS",
    "uimage2DMSArray",
    "uimage2DRect",
    "uimage3D",
    "uimageBuffer",
    "uimageCube",
    "uimageCubeArray",
    "uint",
    "usampler1D",
    "usampler1DArray",
    "usampler2D",
    "usampler2DArray",
    "usampler2DMS",
    "usampler2DMSArray",
    "usampler2DRect",
    "usampler3D",
    "usamplerCube",
    "usamplerCubeArray",
    "uvec2",
    "uvec3",
    "uvec4",
    "vec2",
    "vec3",
    "vec4",
    "void",
];
static GLSL_LITERAL: &[&str] = &["true", "false"];
static GLSL_BUILT_IN: &[&str] = &[
    "gl_MaxAtomicCounterBindings",
    "gl_MaxAtomicCounterBufferSize",
    "gl_MaxClipDistances",
    "gl_MaxClipPlanes",
    "gl_MaxCombinedAtomicCounterBuffers",
    "gl_MaxCombinedAtomicCounters",
    "gl_MaxCombinedImageUniforms",
    "gl_MaxCombinedImageUnitsAndFragmentOutputs",
    "gl_MaxCombinedTextureImageUnits",
    "gl_MaxComputeAtomicCounterBuffers",
    "gl_MaxComputeAtomicCounters",
    "gl_MaxComputeImageUniforms",
    "gl_MaxComputeTextureImageUnits",
    "gl_MaxComputeUniformComponents",
    "gl_MaxComputeWorkGroupCount",
    "gl_MaxComputeWorkGroupSize",
    "gl_MaxDrawBuffers",
    "gl_MaxFragmentAtomicCounterBuffers",
    "gl_MaxFragmentAtomicCounters",
    "gl_MaxFragmentImageUniforms",
    "gl_MaxFragmentInputComponents",
    "gl_MaxFragmentInputVectors",
    "gl_MaxFragmentUniformComponents",
    "gl_MaxFragmentUniformVectors",
    "gl_MaxGeometryAtomicCounterBuffers",
    "gl_MaxGeometryAtomicCounters",
    "gl_MaxGeometryImageUniforms",
    "gl_MaxGeometryInputComponents",
    "gl_MaxGeometryOutputComponents",
    "gl_MaxGeometryOutputVertices",
    "gl_MaxGeometryTextureImageUnits",
    "gl_MaxGeometryTotalOutputComponents",
    "gl_MaxGeometryUniformComponents",
    "gl_MaxGeometryVaryingComponents",
    "gl_MaxImageSamples",
    "gl_MaxImageUnits",
    "gl_MaxLights",
    "gl_MaxPatchVertices",
    "gl_MaxProgramTexelOffset",
    "gl_MaxTessControlAtomicCounterBuffers",
    "gl_MaxTessControlAtomicCounters",
    "gl_MaxTessControlImageUniforms",
    "gl_MaxTessControlInputComponents",
    "gl_MaxTessControlOutputComponents",
    "gl_MaxTessControlTextureImageUnits",
    "gl_MaxTessControlTotalOutputComponents",
    "gl_MaxTessControlUniformComponents",
    "gl_MaxTessEvaluationAtomicCounterBuffers",
    "gl_MaxTessEvaluationAtomicCounters",
    "gl_MaxTessEvaluationImageUniforms",
    "gl_MaxTessEvaluationInputComponents",
    "gl_MaxTessEvaluationOutputComponents",
    "gl_MaxTessEvaluationTextureImageUnits",
    "gl_MaxTessEvaluationUniformComponents",
    "gl_MaxTessGenLevel",
    "gl_MaxTessPatchComponents",
    "gl_MaxTextureCoords",
    "gl_MaxTextureImageUnits",
    "gl_MaxTextureUnits",
    "gl_MaxVaryingComponents",
    "gl_MaxVaryingFloats",
    "gl_MaxVaryingVectors",
    "gl_MaxVertexAtomicCounterBuffers",
    "gl_MaxVertexAtomicCounters",
    "gl_MaxVertexAttribs",
    "gl_MaxVertexImageUniforms",
    "gl_MaxVertexOutputComponents",
    "gl_MaxVertexOutputVectors",
    "gl_MaxVertexTextureImageUnits",
    "gl_MaxVertexUniformComponents",
    "gl_MaxVertexUniformVectors",
    "gl_MaxViewports",
    "gl_MinProgramTexelOffset",
    "gl_BackColor",
    "gl_BackLightModelProduct",
    "gl_BackLightProduct",
    "gl_BackMaterial",
    "gl_BackSecondaryColor",
    "gl_ClipDistance",
    "gl_ClipPlane",
    "gl_ClipVertex",
    "gl_Color",
    "gl_DepthRange",
    "gl_EyePlaneQ",
    "gl_EyePlaneR",
    "gl_EyePlaneS",
    "gl_EyePlaneT",
    "gl_Fog",
    "gl_FogCoord",
    "gl_FogFragCoord",
    "gl_FragColor",
    "gl_FragCoord",
    "gl_FragData",
    "gl_FragDepth",
    "gl_FrontColor",
    "gl_FrontFacing",
    "gl_FrontLightModelProduct",
    "gl_FrontLightProduct",
    "gl_FrontMaterial",
    "gl_FrontSecondaryColor",
    "gl_GlobalInvocationID",
    "gl_InstanceID",
    "gl_InvocationID",
    "gl_Layer",
    "gl_LightModel",
    "gl_LightSource",
    "gl_LocalInvocationID",
    "gl_LocalInvocationIndex",
    "gl_ModelViewMatrix",
    "gl_ModelViewMatrixInverse",
    "gl_ModelViewMatrixInverseTranspose",
    "gl_ModelViewMatrixTranspose",
    "gl_ModelViewProjectionMatrix",
    "gl_ModelViewProjectionMatrixInverse",
    "gl_ModelViewProjectionMatrixInverseTranspose",
    "gl_ModelViewProjectionMatrixTranspose",
    "gl_MultiTexCoord0",
    "gl_MultiTexCoord1",
    "gl_MultiTexCoord2",
    "gl_MultiTexCoord3",
    "gl_MultiTexCoord4",
    "gl_MultiTexCoord5",
    "gl_MultiTexCoord6",
    "gl_MultiTexCoord7",
    "gl_Normal",
    "gl_NormalMatrix",
    "gl_NormalScale",
    "gl_NumSamples",
    "gl_NumWorkGroups",
    "gl_ObjectPlaneQ",
    "gl_ObjectPlaneR",
    "gl_ObjectPlaneS",
    "gl_ObjectPlaneT",
    "gl_PatchVerticesIn",
    "gl_Point",
    "gl_PointCoord",
    "gl_PointSize",
    "gl_Position",
    "gl_PrimitiveID",
    "gl_PrimitiveIDIn",
    "gl_ProjectionMatrix",
    "gl_ProjectionMatrixInverse",
    "gl_ProjectionMatrixInverseTranspose",
    "gl_ProjectionMatrixTranspose",
    "gl_SampleID",
    "gl_SampleMask",
    "gl_SampleMaskIn",
    "gl_SamplePosition",
    "gl_SecondaryColor",
    "gl_TessCoord",
    "gl_TessLevelInner",
    "gl_TessLevelOuter",
    "gl_TexCoord",
    "gl_TextureEnvColor",
    "gl_TextureMatrix",
    "gl_TextureMatrixInverse",
    "gl_TextureMatrixInverseTranspose",
    "gl_TextureMatrixTranspose",
    "gl_Vertex",
    "gl_VertexID",
    "gl_ViewportIndex",
    "gl_WorkGroupID",
    "gl_WorkGroupSize",
    "gl_in",
    "gl_out",
    "EmitStreamVertex",
    "EmitVertex",
    "EndPrimitive",
    "EndStreamPrimitive",
    "abs",
    "acos",
    "acosh",
    "all",
    "any",
    "asin",
    "asinh",
    "atan",
    "atanh",
    "atomicAdd",
    "atomicAnd",
    "atomicCompSwap",
    "atomicCounter",
    "atomicCounterDecrement",
    "atomicCounterIncrement",
    "atomicExchange",
    "atomicMax",
    "atomicMin",
    "atomicOr",
    "atomicXor",
    "barrier",
    "bitCount",
    "bitfieldExtract",
    "bitfieldInsert",
    "bitfieldReverse",
    "ceil",
    "clamp",
    "cos",
    "cosh",
    "cross",
    "dFdx",
    "dFdy",
    "degrees",
    "determinant",
    "distance",
    "dot",
    "equal",
    "exp",
    "exp2",
    "faceforward",
    "findLSB",
    "findMSB",
    "floatBitsToInt",
    "floatBitsToUint",
    "floor",
    "fma",
    "fract",
    "frexp",
    "ftransform",
    "fwidth",
    "greaterThan",
    "greaterThanEqual",
    "groupMemoryBarrier",
    "imageAtomicAdd",
    "imageAtomicAnd",
    "imageAtomicCompSwap",
    "imageAtomicExchange",
    "imageAtomicMax",
    "imageAtomicMin",
    "imageAtomicOr",
    "imageAtomicXor",
    "imageLoad",
    "imageSize",
    "imageStore",
    "imulExtended",
    "intBitsToFloat",
    "interpolateAtCentroid",
    "interpolateAtOffset",
    "interpolateAtSample",
    "inverse",
    "inversesqrt",
    "isinf",
    "isnan",
    "ldexp",
    "length",
    "lessThan",
    "lessThanEqual",
    "log",
    "log2",
    "matrixCompMult",
    "max",
    "memoryBarrier",
    "memoryBarrierAtomicCounter",
    "memoryBarrierBuffer",
    "memoryBarrierImage",
    "memoryBarrierShared",
    "min",
    "mix",
    "mod",
    "modf",
    "noise1",
    "noise2",
    "noise3",
    "noise4",
    "normalize",
    "not",
    "notEqual",
    "outerProduct",
    "packDouble2x32",
    "packHalf2x16",
    "packSnorm2x16",
    "packSnorm4x8",
    "packUnorm2x16",
    "packUnorm4x8",
    "pow",
    "radians",
    "reflect",
    "refract",
    "round",
    "roundEven",
    "shadow1D",
    "shadow1DLod",
    "shadow1DProj",
    "shadow1DProjLod",
    "shadow2D",
    "shadow2DLod",
    "shadow2DProj",
    "shadow2DProjLod",
    "sign",
    "sin",
    "sinh",
    "smoothstep",
    "sqrt",
    "step",
    "tan",
    "tanh",
    "texelFetch",
    "texelFetchOffset",
    "texture",
    "texture1D",
    "texture1DLod",
    "texture1DProj",
    "texture1DProjLod",
    "texture2D",
    "texture2DLod",
    "texture2DProj",
    "texture2DProjLod",
    "texture3D",
    "texture3DLod",
    "texture3DProj",
    "texture3DProjLod",
    "textureCube",
    "textureCubeLod",
    "textureGather",
    "textureGatherOffset",
    "textureGatherOffsets",
    "textureGrad",
    "textureGradOffset",
    "textureLod",
    "textureLodOffset",
    "textureOffset",
    "textureProj",
    "textureProjGrad",
    "textureProjGradOffset",
    "textureProjLod",
    "textureProjLodOffset",
    "textureProjOffset",
    "textureQueryLevels",
    "textureQueryLod",
    "textureSize",
    "transpose",
    "trunc",
    "uaddCarry",
    "uintBitsToFloat",
    "umulExtended",
    "unpackDouble2x32",
    "unpackHalf2x16",
    "unpackSnorm2x16",
    "unpackSnorm4x8",
    "unpackUnorm2x16",
    "unpackUnorm4x8",
    "usubBorrow",
];

// ruby
static RUBY_KEYWORD: &[&str] = &[
    "alias",
    "and",
    "begin",
    "BEGIN",
    "break",
    "case",
    "class",
    "def",
    "defined",
    "do",
    "else",
    "elsif",
    "end",
    "END",
    "ensure",
    "for",
    "if",
    "in",
    "module",
    "next",
    "not",
    "or",
    "redo",
    "require",
    "rescue",
    "retry",
    "return",
    "then",
    "undef",
    "unless",
    "until",
    "when",
    "while",
    "yield",
    "include",
    "extend",
    "prepend",
    "public",
    "private",
    "protected",
    "raise",
    "throw",
];
static RUBY_LITERAL: &[&str] = &["true", "false", "nil"];
static RUBY_BUILT_IN: &[&str] = &[
    "proc",
    "lambda",
    "attr_accessor",
    "attr_reader",
    "attr_writer",
    "define_method",
    "private_constant",
    "module_function",
];
static RUBY_VARIABLE_LANGUAGE: &[&str] = &["self", "super"];

// lua
static LUA_KEYWORD: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "for", "function", "goto", "if", "in", "local",
    "global", "not", "or", "repeat", "return", "then", "until", "while",
];
static LUA_LITERAL: &[&str] = &["true", "false", "nil"];
static LUA_BUILT_IN: &[&str] = &[
    "_G",
    "_ENV",
    "_VERSION",
    "__index",
    "__newindex",
    "__mode",
    "__call",
    "__metatable",
    "__tostring",
    "__len",
    "__gc",
    "__add",
    "__sub",
    "__mul",
    "__div",
    "__mod",
    "__pow",
    "__concat",
    "__unm",
    "__eq",
    "__lt",
    "__le",
    "assert",
    "collectgarbage",
    "dofile",
    "error",
    "getfenv",
    "getmetatable",
    "ipairs",
    "load",
    "loadfile",
    "loadstring",
    "module",
    "next",
    "pairs",
    "pcall",
    "print",
    "rawequal",
    "rawget",
    "rawset",
    "require",
    "select",
    "setfenv",
    "setmetatable",
    "tonumber",
    "tostring",
    "type",
    "unpack",
    "xpcall",
    "arg",
    "self",
    "coroutine",
    "resume",
    "yield",
    "status",
    "wrap",
    "create",
    "running",
    "debug",
    "getupvalue",
    "sethook",
    "gethook",
    "setlocal",
    "traceback",
    "getinfo",
    "setupvalue",
    "getlocal",
    "getregistry",
    "io",
    "lines",
    "write",
    "close",
    "flush",
    "open",
    "output",
    "read",
    "stderr",
    "stdin",
    "input",
    "stdout",
    "popen",
    "tmpfile",
    "math",
    "log",
    "max",
    "acos",
    "huge",
    "ldexp",
    "pi",
    "cos",
    "tanh",
    "pow",
    "deg",
    "tan",
    "cosh",
    "sinh",
    "random",
    "randomseed",
    "frexp",
    "ceil",
    "floor",
    "rad",
    "abs",
    "sqrt",
    "modf",
    "asin",
    "min",
    "mod",
    "fmod",
    "log10",
    "atan2",
    "exp",
    "sin",
    "atan",
    "os",
    "exit",
    "setlocale",
    "date",
    "getenv",
    "difftime",
    "remove",
    "time",
    "clock",
    "tmpname",
    "rename",
    "execute",
    "package",
    "preload",
    "loadlib",
    "loaded",
    "loaders",
    "cpath",
    "config",
    "path",
    "seeall",
    "string",
    "sub",
    "upper",
    "len",
    "gfind",
    "rep",
    "find",
    "match",
    "char",
    "dump",
    "gmatch",
    "reverse",
    "byte",
    "format",
    "gsub",
    "lower",
    "table",
    "setn",
    "insert",
    "getn",
    "foreachi",
    "maxn",
    "foreach",
    "concat",
    "sort",
];

// graphql
static GRAPHQL_KEYWORD: &[&str] = &[
    "query",
    "mutation",
    "subscription",
    "type",
    "input",
    "schema",
    "directive",
    "interface",
    "union",
    "scalar",
    "fragment",
    "enum",
    "on",
];
static GRAPHQL_LITERAL: &[&str] = &["true", "false", "null"];

// nix
static NIX_KEYWORD: &[&str] = &[
    "assert", "else", "if", "in", "inherit", "let", "or", "rec", "then", "with",
];
static NIX_LITERAL: &[&str] = &["true", "false", "null"];
static NIX_BUILT_IN: &[&str] = &[
    "abort",
    "baseNameOf",
    "builtins",
    "derivation",
    "derivationStrict",
    "dirOf",
    "fetchGit",
    "fetchMercurial",
    "fetchTarball",
    "fetchTree",
    "fromTOML",
    "import",
    "isNull",
    "map",
    "placeholder",
    "removeAttrs",
    "scopedImport",
    "throw",
    "toString",
];

// ── C-family grammars ───────────────────────────────────────────────────────────────────────
//
// Fourteen of the picker's languages are C-like enough for one scanner: `//` and `/* */`
// comments, quoted strings with backslash escapes, a shared number grammar, and a keyword/type/
// literal/built-in table lifted from the matching highlight.js grammar. The dialects below carry
// the per-language quirks (C preprocessor lines, C# verbatim strings, Kotlin string templates,
// Swift capitalised types, Go's `func` rule, PHP's `$variables`) and share the scanner.

/// Which C-family grammar a [`CLikeSpec`] describes; the scanner branches on it for the handful of
/// constructs that do not generalise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CLikeDialect {
    C,
    Cpp,
    CSharp,
    Java,
    Kotlin,
    Swift,
    Go,
    Php,
    ObjectiveC,
    Dart,
    Scala,
    Groovy,
    Arduino,
    Glsl,
}

/// Table-driven description of one C-like highlight.js grammar.
#[derive(Clone, Copy)]
struct CLikeSpec {
    dialect: CLikeDialect,
    /// Markers that open a comment that ends at the end of the line.
    line_comments: &'static [&'static str],
    /// Open/close marker pairs for block comments (they may span lines).
    block_comments: &'static [(&'static str, &'static str)],
    keywords: &'static [&'static str],
    types: &'static [&'static str],
    literals: &'static [&'static str],
    builtins: &'static [&'static str],
    /// Keywords after which the next identifier is a declared name (`class`, `struct`, `func`, …).
    title_keywords: &'static [&'static str],
    /// Extra modifiers that may precede a defined function name (`void`, `public`, `explicit`, …).
    function_lead: &'static [&'static str],
    /// `@annotation` takes the `hljs-meta` class (Java, Kotlin, Swift, C#, C-family attributes).
    annotations: bool,
    /// `#` at the start of a line opens a preprocessor line (C, C++, C#, Objective-C, GLSL).
    preprocessor: bool,
    /// A capitalised identifier is a type name (Swift, Scala).
    capitalized_types: bool,
    /// Function declarations get a `title` span (C, C++, Java, C#, Swift, Dart, Arduino, …).
    /// Groovy, Objective-C and GLSL leave method names plain in the reference.
    fn_titles: bool,
}

/// The Swift standard library functions highlight.js tags `hljs-built_in`.
static SWIFT_BUILT_IN: &[&str] = &[
    "abs",
    "all",
    "any",
    "assert",
    "assertionFailure",
    "debugPrint",
    "dump",
    "fatalError",
    "getVaList",
    "isKnownUniquelyReferenced",
    "max",
    "min",
    "numericCast",
    "pointwiseMax",
    "pointwiseMin",
    "precondition",
    "preconditionFailure",
    "print",
    "readLine",
    "repeatElement",
    "sequence",
    "stride",
    "swap",
    "swift_unboxFromSwiftValueWithType",
    "transcode",
    "type",
    "unsafeBitCast",
    "unsafeDowncast",
    "withExtendedLifetime",
    "withUnsafeMutablePointer",
    "withUnsafePointer",
    "withVaList",
    "withoutActuallyEscaping",
    "zip",
];

/// Kotlin's `String` is a type (`hljs-type`) only in a parameter's type position; every other
/// built-in type keeps `hljs-built_in`.
static KOTLIN_TYPES: &[&str] = &["String"];

static C_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::C,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: C_KEYWORD,
    types: C_TYPE,
    literals: C_LITERAL,
    builtins: C_BUILT_IN,
    title_keywords: &["struct", "union", "enum", "typedef"],
    function_lead: &["extern", "static", "inline"],
    annotations: false,
    preprocessor: true,
    capitalized_types: false,
    fn_titles: true,
};

static CPP_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::Cpp,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: CPP_KEYWORD,
    types: CPP_TYPE,
    literals: CPP_LITERAL,
    builtins: CPP_BUILT_IN,
    title_keywords: &["class", "struct", "union", "enum"],
    function_lead: &["explicit", "virtual", "inline", "constexpr"],
    annotations: false,
    preprocessor: true,
    capitalized_types: false,
    fn_titles: true,
};

static CSHARP_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::CSharp,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: CSHARP_KEYWORD,
    types: &[],
    literals: CSHARP_LITERAL,
    builtins: CSHARP_BUILT_IN,
    title_keywords: &[
        "class",
        "struct",
        "interface",
        "enum",
        "record",
        "namespace",
        "delegate",
    ],
    function_lead: &["void"],
    annotations: false,
    preprocessor: true,
    capitalized_types: false,
    fn_titles: true,
};

static JAVA_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::Java,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: JAVA_KEYWORD,
    types: JAVA_TYPE,
    literals: JAVA_LITERAL,
    builtins: JAVA_BUILT_IN,
    title_keywords: &[
        "class",
        "interface",
        "enum",
        "record",
        "extends",
        "implements",
    ],
    function_lead: &[
        "void",
        "public",
        "private",
        "protected",
        "static",
        "final",
        "abstract",
        "synchronized",
        "native",
        "default",
        "strictfp",
    ],
    annotations: true,
    preprocessor: false,
    capitalized_types: false,
    fn_titles: true,
};

static KOTLIN_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::Kotlin,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: KOTLIN_KEYWORD,
    types: KOTLIN_TYPES,
    literals: KOTLIN_LITERAL,
    builtins: KOTLIN_BUILT_IN,
    title_keywords: &[
        "class",
        "interface",
        "object",
        "fun",
        "typealias",
        "enum",
        "annotation",
    ],
    function_lead: &[],
    annotations: true,
    preprocessor: false,
    capitalized_types: false,
    fn_titles: true,
};

static SWIFT_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::Swift,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: SWIFT_KEYWORD,
    types: &[],
    literals: SWIFT_LITERAL,
    builtins: SWIFT_BUILT_IN,
    title_keywords: &[
        "class",
        "struct",
        "enum",
        "protocol",
        "extension",
        "func",
        "typealias",
        "actor",
        "precedencegroup",
        "macro",
        "associatedtype",
    ],
    function_lead: &[],
    annotations: true,
    preprocessor: false,
    capitalized_types: true,
    fn_titles: true,
};

static GO_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::Go,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: GO_KEYWORD,
    types: GO_TYPE,
    literals: GO_LITERAL,
    builtins: GO_BUILT_IN,
    title_keywords: &["func"],
    function_lead: &[],
    annotations: false,
    preprocessor: false,
    capitalized_types: false,
    fn_titles: true,
};

static PHP_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::Php,
    line_comments: &["//", "#"],
    block_comments: &[("/*", "*/")],
    keywords: PHP_KEYWORD,
    types: &[],
    literals: PHP_LITERAL,
    builtins: PHP_BUILT_IN,
    title_keywords: &[
        "class",
        "interface",
        "trait",
        "enum",
        "namespace",
        "use",
        "function",
        "extends",
        "implements",
    ],
    function_lead: &[],
    annotations: false,
    preprocessor: false,
    capitalized_types: false,
    fn_titles: true,
};

static OBJC_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::ObjectiveC,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: OBJC_KEYWORD,
    types: OBJC_TYPE,
    literals: OBJC_LITERAL,
    builtins: OBJC_BUILT_IN,
    title_keywords: &[
        "interface",
        "implementation",
        "protocol",
        "class",
        "struct",
        "enum",
        "typedef",
    ],
    function_lead: &[],
    annotations: true,
    preprocessor: true,
    capitalized_types: false,
    fn_titles: false,
};

static DART_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::Dart,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: DART_KEYWORD,
    types: &[],
    literals: &[],
    builtins: DART_BUILT_IN,
    title_keywords: &[
        "class",
        "mixin",
        "enum",
        "extension",
        "typedef",
        "implements",
        "extends",
        "with",
        "on",
    ],
    function_lead: &[],
    annotations: true,
    preprocessor: false,
    capitalized_types: false,
    fn_titles: true,
};

static SCALA_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::Scala,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: SCALA_KEYWORD,
    types: &[],
    literals: SCALA_LITERAL,
    builtins: &[],
    title_keywords: &[
        "class", "trait", "object", "enum", "def", "type", "package", "extends", "with",
    ],
    function_lead: &[],
    annotations: true,
    preprocessor: false,
    capitalized_types: true,
    fn_titles: true,
};

static GROOVY_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::Groovy,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: GROOVY_KEYWORD,
    types: GROOVY_TYPE,
    literals: GROOVY_LITERAL,
    builtins: &[],
    title_keywords: &[
        "class",
        "interface",
        "trait",
        "enum",
        "def",
        "extends",
        "implements",
    ],
    function_lead: &[],
    annotations: true,
    preprocessor: false,
    capitalized_types: false,
    fn_titles: false,
};

static ARDUINO_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::Arduino,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: ARDUINO_KEYWORD,
    types: ARDUINO_TYPE,
    literals: ARDUINO_LITERAL,
    builtins: ARDUINO_BUILT_IN,
    title_keywords: &["class", "struct", "union", "enum", "namespace"],
    function_lead: &[],
    annotations: false,
    preprocessor: true,
    capitalized_types: false,
    fn_titles: true,
};

static GLSL_SPEC: CLikeSpec = CLikeSpec {
    dialect: CLikeDialect::Glsl,
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    keywords: GLSL_KEYWORD,
    types: GLSL_TYPE,
    literals: GLSL_LITERAL,
    builtins: GLSL_BUILT_IN,
    title_keywords: &["struct"],
    function_lead: &[],
    annotations: false,
    preprocessor: true,
    capitalized_types: false,
    fn_titles: false,
};

/// The style flavour of the CSS-family scanner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CssFlavor {
    Plain,
    Scss,
    Less,
}

/// The `hljs-*` classes for CSS/SCSS/Less selector tags: highlight.js only tags names in its HTML
/// tag list (plus keyframe positions) as `selector-tag`.
static CSS_TAGS: &[&str] = &[
    "a",
    "abbr",
    "address",
    "article",
    "aside",
    "audio",
    "b",
    "blockquote",
    "body",
    "button",
    "canvas",
    "caption",
    "cite",
    "code",
    "dd",
    "del",
    "details",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "html",
    "i",
    "iframe",
    "img",
    "input",
    "ins",
    "kbd",
    "label",
    "legend",
    "li",
    "main",
    "mark",
    "menu",
    "nav",
    "object",
    "ol",
    "p",
    "pre",
    "q",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "section",
    "select",
    "small",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "u",
    "ul",
    "var",
    "video",
];

/// YAML 1.2 booleans/null literals (`hljs-literal`, case-insensitive).
static YAML_LITERAL: &[&str] = &[
    "true", "false", "null", "yes", "no", "on", "off", "~", "y", "n",
];

/// CamelCase identifier (highlight.js' Dart CLASS_REFERENCE pattern, simplified).
fn is_camel_case(word: &str) -> bool {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_uppercase()
        && word.chars().any(|ch| ch.is_lowercase())
        && word.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
}

/// Case-insensitive substring search from `from` (ASCII only, which is all HTML names need).
fn find_ignore_ascii_case(text: &str, from: usize, needle: &str) -> Option<usize> {
    let haystack = text.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || haystack.len() < needle.len() || from > haystack.len() - needle.len() {
        return None;
    }
    (from..=haystack.len() - needle.len()).find(|&start| {
        haystack[start..start + needle.len()]
            .iter()
            .zip(needle)
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
    })
}

fn matches_ignore_ascii_case(word: &str, list: &[&str]) -> bool {
    list.iter().any(|entry| entry.eq_ignore_ascii_case(word))
}

fn css_tag(word: &str) -> bool {
    CSS_TAGS.iter().any(|tag| tag.eq_ignore_ascii_case(word))
}

fn css_at_rule(word: &str) -> Option<&'static str> {
    const AT_RULES: &[&str] = &[
        "media",
        "supports",
        "document",
        "layer",
        "container",
        "scope",
        "keyframes",
        "-webkit-keyframes",
        "-moz-keyframes",
        "-o-keyframes",
        "-ms-keyframes",
        "starting-style",
        "font-face",
        "page",
        "viewport",
        "property",
        "counter-style",
        "font-feature-values",
        "mixin",
        "function",
        "if",
        "else",
        "each",
        "for",
        "while",
        "include",
        "extend",
        "at-root",
        "use",
        "forward",
        "import",
        "charset",
        "namespace",
        "content",
        "return",
        "error",
        "warn",
        "debug",
    ];
    AT_RULES
        .iter()
        .find(|name| name.eq_ignore_ascii_case(word))
        .copied()
}

fn less_at_rule(word: &str) -> bool {
    const LESS_AT_RULES: &[&str] = &[
        "media",
        "supports",
        "document",
        "page",
        "font-face",
        "keyframes",
        "viewport",
        "namespace",
        "charset",
        "import",
        "plugin",
        "-webkit-keyframes",
        "-moz-keyframes",
        "-o-keyframes",
        "-ms-keyframes",
        "container",
        "layer",
        "property",
    ];
    LESS_AT_RULES
        .iter()
        .any(|name| name.eq_ignore_ascii_case(word))
}

// ── Fenced-code tokenizer ────────────────────────────────────────────────────────────────────

/// A language the hand-written tokenizer understands (aliases are folded in [`Language::parse`]).
///
/// This is the original's highlight.js surface, hand-written: the eager core loads the grammars
/// behind the code-block picker, and every other fence is highlighted by the lazily-loaded full
/// build. The variants cover the picker's twenty-nine tokens, the data/config languages the full
/// build is commonly asked for (`ini`, `makefile`, `nix`, …) plus the C-family the picker's
/// grammars share. A fence naming any other language stays one plain run, matching what
/// highlight.js paints for a language it does not ship.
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
    Scss,
    Less,
    Bash,
    Markdown,
    C,
    Cpp,
    CSharp,
    Java,
    Kotlin,
    Swift,
    Go,
    Php,
    Ruby,
    Lua,
    Graphql,
    Yaml,
    Toml,
    Ini,
    Diff,
    Dockerfile,
    Makefile,
    Nix,
    ObjectiveC,
    Dart,
    Scala,
    Groovy,
    Arduino,
    Glsl,
}

impl Language {
    /// Resolve a fence info string / picker token to a language, folding in highlight.js'
    /// registered aliases (`tsx` → TypeScript, `sh` → Bash, `yml` → YAML, …).
    ///
    /// `None` means "no language" (`plaintext`, an empty fence, or a token highlight.js does not
    /// ship); the caller paints one plain run for those.
    pub fn parse(language: &str) -> Option<Self> {
        let language = language.trim().to_ascii_lowercase();
        // Fence info strings can carry extra attributes (`ts title="x"`); only the first word
        // names the language, exactly like the picker tokens on disk.
        let language = language
            .split(|ch: char| ch.is_whitespace() || ch == '{' || ch == '}')
            .next()
            .unwrap_or("");
        Some(match language {
            "json" | "jsonc" | "json5" => Self::Json,
            "js" | "javascript" | "jsx" | "mjs" | "cjs" => Self::JavaScript,
            "ts" | "typescript" | "tsx" | "mts" | "cts" => Self::TypeScript,
            "rust" | "rs" => Self::Rust,
            "python" | "py" | "gyp" | "ipython" => Self::Python,
            "sql" | "pgsql" | "plsql" | "postgres" | "postgresql" => Self::Sql,
            "html" | "xml" | "xhtml" | "svg" | "htm" | "vue" => Self::Html,
            "css" => Self::Css,
            "scss" => Self::Scss,
            "less" => Self::Less,
            "bash" | "sh" | "shell" | "zsh" | "console" | "shellsession" => Self::Bash,
            "markdown" | "md" | "mdx" | "mkdown" | "mkd" => Self::Markdown,
            "c" | "h" => Self::C,
            "cpp" | "c++" | "cc" | "cxx" | "h++" | "hpp" | "hh" | "hxx" => Self::Cpp,
            "csharp" | "cs" | "c#" => Self::CSharp,
            "java" | "jsp" => Self::Java,
            "kotlin" | "kt" | "kts" | "ktm" | "ktx" => Self::Kotlin,
            "swift" => Self::Swift,
            "go" | "golang" => Self::Go,
            "php" | "php-template" => Self::Php,
            "ruby" | "rb" | "gemspec" | "podspec" | "thor" | "irb" => Self::Ruby,
            "lua" | "pluto" => Self::Lua,
            "graphql" | "gql" => Self::Graphql,
            "yaml" | "yml" => Self::Yaml,
            "toml" => Self::Toml,
            "ini" => Self::Ini,
            "diff" | "patch" => Self::Diff,
            "dockerfile" | "docker" => Self::Dockerfile,
            "makefile" | "mk" | "mak" | "make" => Self::Makefile,
            "nix" | "nixos" => Self::Nix,
            "objectivec" | "objective-c" | "objc" | "obj-c" | "mm" | "obj-c++"
            | "objective-c++" => Self::ObjectiveC,
            "dart" => Self::Dart,
            "scala" => Self::Scala,
            "groovy" => Self::Groovy,
            "arduino" | "ino" => Self::Arduino,
            "glsl" => Self::Glsl,
            // highlight.js ships `plaintext` (aliases `text`, `txt`) and it paints no tokens —
            // indistinguishable from a language the tokenizer doesn't know.
            "plaintext" | "text" | "txt" | "plain" => return None,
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
        Language::Css => lexer.css(CssFlavor::Plain),
        Language::Scss => lexer.css(CssFlavor::Scss),
        Language::Less => lexer.css(CssFlavor::Less),
        Language::Bash => lexer.bash(),
        Language::Markdown => lexer.markdown(),
        Language::C => lexer.c_like(&C_SPEC),
        Language::Cpp => lexer.c_like(&CPP_SPEC),
        Language::CSharp => lexer.c_like(&CSHARP_SPEC),
        Language::Java => lexer.c_like(&JAVA_SPEC),
        Language::Kotlin => lexer.c_like(&KOTLIN_SPEC),
        Language::Swift => lexer.c_like(&SWIFT_SPEC),
        Language::Go => lexer.c_like(&GO_SPEC),
        Language::Php => lexer.c_like(&PHP_SPEC),
        Language::ObjectiveC => lexer.c_like(&OBJC_SPEC),
        Language::Dart => lexer.c_like(&DART_SPEC),
        Language::Scala => lexer.c_like(&SCALA_SPEC),
        Language::Groovy => lexer.c_like(&GROOVY_SPEC),
        Language::Arduino => lexer.c_like(&ARDUINO_SPEC),
        Language::Glsl => lexer.c_like(&GLSL_SPEC),
        Language::Ruby => lexer.ruby(),
        Language::Lua => lexer.lua(),
        Language::Graphql => lexer.graphql(),
        Language::Yaml => lexer.yaml(),
        Language::Toml => lexer.toml(),
        Language::Ini => lexer.ini(),
        Language::Diff => lexer.diff(),
        Language::Dockerfile => lexer.dockerfile(),
        Language::Makefile => lexer.makefile(),
        Language::Nix => lexer.nix(),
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
            .map_or(0, |index| {
                index + before[index..].chars().next().map_or(1, char::len_utf8)
            });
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

    /// A doc block comment: `@tag` runs are `hljs-doctag`, everything else `hljs-comment`.
    fn doc_block_comment(&mut self, open: &str, close: &str) {
        let start = self.position;
        let mut index = start + open.len();
        let mut chunk = start;
        while index < self.len() {
            if self.text[index..].starts_with(close) {
                index += close.len();
                self.emit(chunk, index, TokenKind::Comment);
                self.position = index;
                return;
            }
            let ch = self.text[index..].chars().next().unwrap();
            if ch == '@' && chunk < index {
                let mut tag_end = index + 1;
                while tag_end < self.len() {
                    let next = self.text[tag_end..].chars().next().unwrap();
                    if !(next.is_ascii_alphanumeric() || next == '_') {
                        break;
                    }
                    tag_end += next.len_utf8();
                }
                if tag_end > index + 1 {
                    self.emit(chunk, index, TokenKind::Comment);
                    self.emit(index, tag_end, TokenKind::Doctag);
                    index = tag_end;
                    chunk = index;
                    continue;
                }
            }
            index += ch.len_utf8();
        }
        self.emit(chunk, self.len(), TokenKind::Comment);
        self.position = self.len();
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
        // `hljs-variable language_` in the reference grammar.
        const VARIABLE_LANGUAGE: &[&str] = &[
            "arguments",
            "this",
            "super",
            "console",
            "window",
            "document",
            "localStorage",
            "sessionStorage",
            "module",
            "self",
            "global",
        ];
        const BUILTINS: &[&str] = &[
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
            "clearTimeout",
            "clearInterval",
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
                    } else if VARIABLE_LANGUAGE.contains(&word) {
                        TokenKind::Variable
                    } else if BUILTINS.contains(&word) {
                        TokenKind::Builtin
                    } else if lexer.next_nonspace_char() == Some('(') {
                        // The reference grammar titles every call target (`readFile(`, `.split(`).
                        TokenKind::Title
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
        const LITERALS: &[&str] = &["true", "false", "Some", "None", "Ok", "Err"];
        const TYPES: &[&str] = &[
            "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
            "f32", "f64", "bool", "char", "str", "Box", "Option", "Result", "String", "Vec",
        ];
        const BUILTINS: &[&str] = &[
            "drop",
            "Copy",
            "Send",
            "Sized",
            "Sync",
            "Drop",
            "Fn",
            "FnMut",
            "FnOnce",
            "ToOwned",
            "Clone",
            "Debug",
            "PartialEq",
            "PartialOrd",
            "Eq",
            "Ord",
            "AsRef",
            "AsMut",
            "Into",
            "From",
            "Default",
            "Iterator",
            "Extend",
            "IntoIterator",
            "DoubleEndedIterator",
            "ExactSizeIterator",
            "ToString",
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
            } else if self.starts_with("#[") || self.starts_with("#![") {
                // Attribute: `hljs-meta` covers `#[…]` in the reference rust grammar.
                let start = self.position;
                self.bump();
                if self.peek() == Some('!') {
                    self.bump();
                }
                let end = if self.peek() == Some('[') {
                    Self::matching_delimiter(self.text, self.position, '[', ']')
                } else {
                    self.len()
                };
                let end = end.min(self.line_end());
                self.emit(start, end, TokenKind::Meta);
                self.position = end;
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
                    if word.starts_with(|ch: char| ch.is_lowercase())
                        && lexer.next_nonspace_char() == Some('(')
                    {
                        // Call targets (`insert(`, `len(`, `new(`) are `title.function_`.
                        return TokenKind::Title;
                    }
                    match lexer.previous_word(start) {
                        Some("fn") | Some("struct") | Some("enum") | Some("trait")
                        | Some("impl") | Some("mod") | Some("union") => TokenKind::Title,
                        Some("let") | Some("mut") => TokenKind::Variable,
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
        const LITERALS: &[&str] = &[
            "__debug__",
            "Ellipsis",
            "False",
            "None",
            "NotImplemented",
            "True",
        ];
        const TYPES: &[&str] = &[
            "Any",
            "Callable",
            "Coroutine",
            "Dict",
            "Generic",
            "List",
            "Literal",
            "Optional",
            "Sequence",
            "Set",
            "Tuple",
            "Type",
            "Union",
        ];
        const BUILTINS: &[&str] = &[
            "__import__",
            "abs",
            "aiter",
            "all",
            "anext",
            "any",
            "ascii",
            "bin",
            "bool",
            "breakpoint",
            "bytearray",
            "bytes",
            "callable",
            "chr",
            "classmethod",
            "compile",
            "complex",
            "delattr",
            "dict",
            "dir",
            "divmod",
            "enumerate",
            "eval",
            "exec",
            "filter",
            "float",
            "format",
            "frozendict",
            "frozenset",
            "getattr",
            "globals",
            "hasattr",
            "hash",
            "help",
            "hex",
            "id",
            "input",
            "int",
            "isinstance",
            "issubclass",
            "iter",
            "len",
            "list",
            "locals",
            "map",
            "max",
            "memoryview",
            "min",
            "next",
            "object",
            "oct",
            "open",
            "ord",
            "pow",
            "print",
            "property",
            "range",
            "repr",
            "reversed",
            "round",
            "sentinel",
            "set",
            "setattr",
            "slice",
            "sorted",
            "staticmethod",
            "str",
            "sum",
            "super",
            "tuple",
            "type",
            "vars",
            "zip",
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
                    if TYPES.contains(&word) {
                        return TokenKind::Type;
                    }
                    if word == "self" {
                        return TokenKind::Variable;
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
            "interval",
        ];
        const BUILTINS: &[&str] = &[
            "count",
            "sum",
            "avg",
            "min",
            "max",
            "coalesce",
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
                if self.starts_with("<!DOCTYPE ") {
                    // `<!DOCTYPE ` is meta, the root element name a keyword, `>` meta again.
                    let start = self.position;
                    let name_start = start + "<!DOCTYPE ".len();
                    let name_end = self.text[name_start..]
                        .find(|ch: char| ch.is_whitespace() || ch == '>')
                        .map_or(name_start, |offset| name_start + offset);
                    self.emit(start, name_start, TokenKind::Meta);
                    self.emit(name_start, name_end, TokenKind::Keyword);
                    let close = self.text[name_end..]
                        .find('>')
                        .map_or(self.len(), |offset| name_end + offset + 1);
                    self.emit(name_end, close, TokenKind::Meta);
                    self.position = close;
                    continue;
                }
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
            let tag_name = self.text[name_start..self.position].to_ascii_lowercase();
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
            // `<script>` / `<style>` bodies get their own grammar in the reference.
            if matches!(tag_name.as_str(), "script" | "style") {
                let text = self.text;
                let close = find_ignore_ascii_case(text, self.position, "</").filter(|at| {
                    let after = &text[at + 2..];
                    after.len() >= tag_name.len()
                        && after[..tag_name.len()].eq_ignore_ascii_case(&tag_name)
                });
                if let Some(content_end) = close {
                    let content_start = self.position;
                    let mut sub = Lexer::new(&text[content_start..content_end]);
                    match tag_name.as_str() {
                        "script" => sub.javascript(false),
                        "style" => sub.css(CssFlavor::Plain),
                        _ => {}
                    }
                    for token in sub.finish() {
                        self.tokens.push(Token {
                            range: content_start + token.range.start
                                ..content_start + token.range.end,
                            kind: token.kind,
                        });
                    }
                    self.position = content_end;
                }
            }
        }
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
            if ch == '#' && self.position == 0 && self.rest().starts_with("#!") {
                // A shebang line is `hljs-meta` in the bash grammar.
                let end = self.text.find('\n').unwrap_or(self.len());
                self.take(end, TokenKind::Meta);
            } else if ch == '#' {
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
            // A fenced code block is one `hljs-code` span from the opening fence through the
            // closing one (highlight.js' markdown grammar nests the whole block).
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                let marker = trimmed.chars().next().unwrap();
                let mut close = self.len();
                let mut scan = if line_end >= self.len() {
                    self.len()
                } else {
                    line_end + 1
                };
                while scan < self.len() {
                    let next_end = self.text[scan..]
                        .find('\n')
                        .map_or(self.len(), |offset| scan + offset);
                    let next = self.text[scan..next_end].trim();
                    let run = next.chars().take_while(|ch| *ch == marker).count();
                    if run >= 3 && next[run * marker.len_utf8()..].trim().is_empty() {
                        close = next_end;
                        break;
                    }
                    scan = next_end + 1;
                }
                self.emit(line_start, close, TokenKind::Code);
                line_start = if close >= self.len() {
                    self.len() + 1
                } else {
                    close + 1
                };
                continue;
            }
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

    // ── C-family shared scanner ────────────────────────────────────────────────────────────
    //
    // One hand-written scanner serves the fourteen C-like grammars: comments, strings with
    // backslash escape continuation, the shared number grammar, and keyword/type/literal/built-in
    // lookup from the tables extracted from highlight.js. [`CLikeSpec`] carries the differences
    // and the dialect branches below cover the constructs that do not generalise.

    fn at_line_start(&self) -> bool {
        let line_start = self.text[..self.position]
            .rfind('\n')
            .map_or(0, |at| at + 1);
        self.text[line_start..self.position]
            .chars()
            .all(char::is_whitespace)
    }

    fn line_end(&self) -> usize {
        self.text[self.position..]
            .find('\n')
            .map_or(self.text.len(), |at| self.position + at)
    }

    fn next_nonspace_char(&self) -> Option<char> {
        self.rest().trim_start().chars().next()
    }

    /// Whether the last non-space byte before `offset` is a single `:` (a declaration's base
    /// list, an annotation value, …).
    fn after_colon(&self, offset: usize) -> bool {
        let before = self.text[..offset].trim_end();
        before.ends_with(':') && !before.ends_with("::")
    }

    /// The last identifier before `offset`, skipping whitespace and C reference markers
    /// (`int *foo`, `Foo &bar`).
    fn previous_word_skipping(&self, offset: usize) -> Option<&'a str> {
        let before = self.text[..offset]
            .trim_end_matches(|ch: char| ch.is_whitespace() || ch == '*' || ch == '&');
        let start = before
            .rfind(|ch: char| !Self::is_ident_continue(ch))
            .map_or(0, |index| {
                index + before[index..].chars().next().map_or(1, char::len_utf8)
            });
        let word = &before[start..];
        (!word.is_empty()).then_some(word)
    }

    fn c_like(&mut self, spec: &CLikeSpec) {
        // Parenthesis depth, for the grammars that only treat a type in a parameter list as a type
        // (Kotlin's `String`).
        let mut paren_depth = 0usize;
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if let Some((open, close)) = spec
                .block_comments
                .iter()
                .find(|pair| self.starts_with(pair.0))
                .copied()
            {
                let doc = spec.dialect == CLikeDialect::Php
                    || (matches!(spec.dialect, CLikeDialect::Java | CLikeDialect::Kotlin)
                        && self.starts_with("/**"));
                if doc {
                    self.doc_block_comment(open, close);
                } else {
                    self.block_comment(close);
                }
                continue;
            }
            if spec
                .line_comments
                .iter()
                .any(|marker| self.starts_with(*marker))
            {
                self.line_comment();
                continue;
            }
            // PHP delimits its own code with `<?php` / `<?=` / `?>`.
            if spec.dialect == CLikeDialect::Php {
                if let Some(tag) = ["<?php", "<?=", "<?"]
                    .iter()
                    .find(|tag| self.starts_with(*tag))
                {
                    let end = self.position + tag.len();
                    self.take(end, TokenKind::Meta);
                    continue;
                }
                if self.starts_with("?>") {
                    let end = self.position + 2;
                    self.take(end, TokenKind::Meta);
                    continue;
                }
            }
            if spec.dialect == CLikeDialect::Scala
                && matches!(ch, 's' | 'f' | 'r')
                && self.peek_at(1) == Some('"')
            {
                self.scala_string();
                continue;
            }
            if spec.dialect == CLikeDialect::Swift {
                const COMBOS: &[&str] = &[
                    "private(set)",
                    "fileprivate(set)",
                    "internal(set)",
                    "public(set)",
                    "open(set)",
                    "unowned(safe)",
                    "unowned(unsafe)",
                    "init?",
                    "init!",
                    "as?",
                    "as!",
                    "try?",
                    "try!",
                ];
                if let Some(combo) = COMBOS.iter().find(|combo| self.starts_with(*combo)) {
                    let end = self.position + combo.len();
                    self.take(end, TokenKind::Keyword);
                    continue;
                }
            }
            if spec.dialect == CLikeDialect::Glsl && ch == '#' && self.at_line_start() {
                let end = self.line_end();
                self.take(end, TokenKind::Meta);
                continue;
            }
            if spec.preprocessor && ch == '#' && self.at_line_start() {
                self.c_preprocessor_line(spec.dialect);
                continue;
            }
            if ch == '@' && spec.dialect == CLikeDialect::ObjectiveC {
                let start = self.position;
                self.bump();
                self.word();
                let directive = matches!(
                    &self.text[start + 1..self.position],
                    "interface"
                        | "implementation"
                        | "protocol"
                        | "property"
                        | "end"
                        | "synthesize"
                        | "dynamic"
                        | "selector"
                        | "encode"
                        | "synchronized"
                        | "autoreleasepool"
                        | "try"
                        | "catch"
                        | "finally"
                        | "throw"
                        | "import"
                        | "class"
                        | "public"
                        | "private"
                        | "protected"
                        | "package"
                        | "optional"
                        | "required"
                );
                self.emit(
                    start,
                    self.position,
                    if directive {
                        TokenKind::Keyword
                    } else {
                        TokenKind::Meta
                    },
                );
                continue;
            }
            if spec.dialect == CLikeDialect::CSharp
                && (self.starts_with("@\"") || self.starts_with("$\"") || self.starts_with("$@\""))
            {
                if self.starts_with("@\"") {
                    self.csharp_verbatim_string();
                } else {
                    self.csharp_interpolated_string();
                }
                continue;
            }
            if ch == '@' && spec.annotations {
                if spec.dialect == CLikeDialect::Swift {
                    let start = self.position;
                    self.bump();
                    self.word();
                    let word = &self.text[start + 1..self.position];
                    // `@available` and friends are `hljs-keyword` in the Swift grammar; other
                    // user attributes are `hljs-meta`.
                    let kind = if word == "available" {
                        TokenKind::Keyword
                    } else {
                        TokenKind::Meta
                    };
                    self.emit(start, self.position, kind);
                    if word == "available" {
                        self.swift_availability_specifier();
                    }
                } else {
                    self.annotation();
                }
                continue;
            }
            // Objective-C object strings are a distinct construct: `@"…"`.
            if spec.dialect == CLikeDialect::ObjectiveC && self.starts_with("@\"") {
                self.bump();
                self.plain_quoted(1, false);
                continue;
            }
            // Go raw string literals use backticks and span lines.
            if spec.dialect == CLikeDialect::Go && ch == '`' {
                let start = self.position;
                let end = self.text[start + 1..]
                    .find('`')
                    .map_or(self.len(), |at| start + 1 + at + 1);
                self.take(end, TokenKind::String);
                continue;
            }
            match ch {
                '$' if spec.dialect == CLikeDialect::Php => self.php_variable(),
                '$' if spec.dialect == CLikeDialect::Swift => {
                    let start = self.position;
                    self.bump();
                    while self.peek().is_some_and(|next| next.is_ascii_digit()) {
                        self.bump();
                    }
                    self.emit(start, self.position, TokenKind::Variable);
                }
                '"' | '\'' => self.c_quoted(spec),
                ch if ch.is_ascii_digit() => self.number(),
                ch if Self::is_ident_start(ch) => {
                    let start = self.position;
                    let (_, word) = self.word();
                    let kind = Self::c_word_kind(self, spec, word, start, paren_depth);
                    self.emit(start, self.position, kind);
                }
                '(' => {
                    paren_depth += 1;
                    self.bump_char(TokenKind::Punctuation);
                }
                ')' => {
                    paren_depth = paren_depth.saturating_sub(1);
                    self.bump_char(TokenKind::Punctuation);
                }
                '{' | '}' | '[' | ']' | ';' | ',' | ':' => self.bump_char(TokenKind::Punctuation),
                '.' => self.bump_char(TokenKind::Punctuation),
                _ => self.bump_char(TokenKind::Operator),
            }
        }
    }

    /// Classify one identifier of a C-like grammar. `start` is the word's byte offset.
    fn c_word_kind(
        lexer: &Lexer<'a>,
        spec: &CLikeSpec,
        word: &'a str,
        start: usize,
        paren_depth: usize,
    ) -> TokenKind {
        // A declared name always wins: highlight.js' `beginKeywords: class|struct|func` rules.
        let previous = lexer.previous_word_skipping(start);
        if previous.is_some_and(|previous| spec.title_keywords.contains(&previous)) {
            return TokenKind::Title;
        }
        if spec.literals.contains(&word) {
            return TokenKind::Literal;
        }
        if spec.keywords.contains(&word) {
            return TokenKind::Keyword;
        }
        let callable = lexer.next_nonspace_char() == Some('(');
        if spec.dialect == CLikeDialect::Kotlin {
            // Built-in types inside a parameter list are `type` spans (the grammar's
            // KOTLIN_PAREN_TYPE rule); outside one they keep `built_in`. A single capitalised
            // letter is a generic type parameter.
            if paren_depth > 0 && (spec.builtins.contains(&word) || spec.types.contains(&word)) {
                return TokenKind::Type;
            }
            if spec.builtins.contains(&word) {
                return TokenKind::Builtin;
            }
            if word.len() == 1 && word.chars().next().is_some_and(|ch| ch.is_uppercase()) {
                return TokenKind::Type;
            }
            return TokenKind::Plain;
        }
        if spec.dialect == CLikeDialect::Dart {
            if is_camel_case(word) {
                // CLASS_REFERENCE: `Map`, `Future`, `StateError` — any CamelCase identifier.
                return TokenKind::Title;
            }
            if callable
                && word.starts_with(|ch: char| ch.is_lowercase() || ch == '_')
                && !matches!(word, "assert" | "catch" | "for" | "if" | "switch" | "while")
            {
                // FUNCTION_REFERENCE: a lowercase call target.
                return TokenKind::Title;
            }
        }
        if spec.types.contains(&word) {
            return TokenKind::Type;
        }
        if spec.builtins.contains(&word) {
            // Swift's built-in functions only match as standalone identifiers; `Swift.print` is a
            // member access and stays plain in the reference.
            if spec.dialect == CLikeDialect::Swift && lexer.text[..start].trim_end().ends_with('.')
            {
                return TokenKind::Plain;
            }
            return TokenKind::Builtin;
        }
        match spec.dialect {
            CLikeDialect::Php => {
                if previous == Some("const") {
                    return TokenKind::Variable;
                }
                if callable {
                    return TokenKind::Title;
                }
                let mut chars = word.chars();
                if chars.next().is_some_and(|ch| ch.is_uppercase())
                    && !word
                        .chars()
                        .all(|ch| ch.is_uppercase() || ch.is_ascii_digit() || ch == '_')
                {
                    return TokenKind::Title;
                }
            }
            CLikeDialect::CSharp => {
                // A class declaration's base list and interface list are `hljs-title`.
                if word.chars().next().is_some_and(|ch| ch.is_uppercase())
                    && lexer.after_colon(start)
                {
                    return TokenKind::Title;
                }
            }
            _ => {}
        }
        if spec.capitalized_types && word.chars().next().is_some_and(|ch| ch.is_uppercase()) {
            // Swift's grammar wraps any capitalised identifier in a `hljs-type` span.
            return TokenKind::Type;
        }
        if callable && spec.fn_titles {
            if let Some(previous) = previous {
                if spec.types.contains(&previous) || spec.function_lead.contains(&previous) {
                    return TokenKind::Title;
                }
            }
        }
        TokenKind::Plain
    }

    /// A preprocessor line (`#include <stdio.h>`). The `#` is `hljs-meta`, the directive word is
    /// `hljs-meta-keyword` and any quoted/system header name is a string.
    fn c_preprocessor_line(&mut self, dialect: CLikeDialect) {
        const DIRECTIVES: &[&str] = &[
            "include",
            "import",
            "if",
            "ifdef",
            "ifndef",
            "elif",
            "elifdef",
            "elifndef",
            "else",
            "endif",
            "define",
            "undef",
            "warning",
            "error",
            "line",
            "pragma",
            "_Pragma",
            "region",
            "endregion",
            "nullable",
            "include_next",
        ];
        let start = self.position;
        self.bump();
        self.skip_space();
        let word_start = self.position;
        let (_, directive) = self.word();
        let directive = directive.to_string();
        let after_word = self.position;
        if dialect == CLikeDialect::ObjectiveC {
            // Objective-C's grammar keeps the whole `#import` directive in one meta span.
            self.skip_space();
            self.emit(start, self.position, TokenKind::Meta);
        } else {
            // The marker and the whitespace around the directive are the `hljs-meta` span; the
            // directive word itself is `hljs-keyword` in highlight.js' C grammar.
            self.emit(start, word_start, TokenKind::Meta);
            if !directive.is_empty() {
                let kind = if DIRECTIVES.contains(&directive.as_str()) {
                    TokenKind::Keyword
                } else {
                    TokenKind::Plain
                };
                self.emit(word_start, after_word, kind);
            }
            self.skip_space();
            self.emit(after_word, self.position, TokenKind::Meta);
        }
        let end = self.line_end();
        let system_include = directive == "include" || directive == "import";
        while self.position < end {
            if self.starts_with("\"") {
                self.string('"', TokenKind::String);
                continue;
            }
            if system_include && self.starts_with("<") {
                let close = self
                    .rest()
                    .find('>')
                    .map_or(end, |at| self.position + at + 1);
                self.take(close.min(end), TokenKind::String);
                continue;
            }
            self.bump();
        }
    }

    /// `@Annotation` / `@Attribute(...)` — `hljs-meta` in the C-family grammars.
    fn annotation(&mut self) {
        let start = self.position;
        self.bump();
        while let Some(ch) = self.peek() {
            if !Self::is_ident_continue(ch) && ch != '.' && ch != ':' {
                break;
            }
            self.bump();
        }
        self.emit(start, self.position, TokenKind::Meta);
    }

    fn c_quoted(&mut self, spec: &CLikeSpec) {
        let Some(quote) = self.peek() else { return };
        let triple_dialect = matches!(
            spec.dialect,
            CLikeDialect::Kotlin
                | CLikeDialect::Swift
                | CLikeDialect::Java
                | CLikeDialect::Scala
                | CLikeDialect::Groovy
                | CLikeDialect::Dart
        );
        if triple_dialect && self.starts_with("\"\"\"") {
            match spec.dialect {
                CLikeDialect::Kotlin => return self.kotlin_string(true),
                CLikeDialect::Swift => return self.swift_string(true),
                _ => return self.plain_quoted(3, true),
            }
        }
        if matches!(spec.dialect, CLikeDialect::Groovy | CLikeDialect::Dart)
            && self.starts_with("'''")
        {
            return self.plain_quoted(3, true);
        }
        if spec.dialect == CLikeDialect::Kotlin && quote == '"' {
            return self.kotlin_string(false);
        }
        if spec.dialect == CLikeDialect::Swift && quote == '"' {
            return self.swift_string(false);
        }
        if spec.dialect == CLikeDialect::Php && quote == '"' {
            return self.php_string();
        }
        self.plain_quoted(1, false);
    }

    /// The parenthesised platform list after `@available` (`(iOS 17, *)`): platform names are
    /// keywords, versions numbers, `*` an operator.
    fn swift_availability_specifier(&mut self) {
        const PLATFORMS: &[&str] = &[
            "iOS",
            "macOS",
            "watchOS",
            "tvOS",
            "visionOS",
            "Swift",
            "macCatalyst",
            "unavailable",
            "deprecated",
            "obsoleted",
            "renamed",
            "introduced",
            "message",
        ];
        if !self.skip_space() || self.peek() != Some('(') {
            return;
        }
        self.bump_char(TokenKind::Punctuation);
        loop {
            self.skip_space();
            let Some(ch) = self.peek() else { break };
            match ch {
                ')' => {
                    self.bump_char(TokenKind::Punctuation);
                    break;
                }
                ch if Self::is_ident_start(ch) => {
                    let start = self.position;
                    let (_, word) = self.word();
                    let kind = if PLATFORMS.contains(&word) {
                        TokenKind::Keyword
                    } else {
                        TokenKind::Plain
                    };
                    self.emit(start, self.position, kind);
                }
                ch if ch.is_ascii_digit() => self.number(),
                ',' => self.bump_char(TokenKind::Punctuation),
                _ => self.bump_char(TokenKind::Operator),
            }
        }
    }

    /// Scan a quoted string, honouring backslash escapes (including escaped newlines, which keep the
    /// string open) and stopping at the closing quote or — for single-line strings — the newline.
    /// `quotes` is the length of the opening/closing delimiter run.
    fn plain_quoted(&mut self, quotes: usize, multiline: bool) {
        let start = self.position;
        let Some(quote) = self.peek() else { return };
        let closer: String = std::iter::repeat_n(quote, quotes).collect();
        let mut index = start + closer.len();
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
            if multiline && self.text[index..].starts_with(&closer) {
                index += closer.len();
                break;
            }
            if !multiline && ch == quote {
                index += 1;
                break;
            }
            if !multiline && ch == '\n' {
                break;
            }
            index += ch.len_utf8();
        }
        self.take(index.min(self.len()), TokenKind::String);
    }

    /// Scala interpolated string (`s"… ${expr} …"`): the prefix and literal chunks are `string`,
    /// the interpolations `subst`.
    fn scala_string(&mut self) {
        let start = self.position;
        let mut index = start + 2;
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
            if ch == '$' && self.text[index..].starts_with("${") {
                self.emit(chunk, index, TokenKind::String);
                let end = Self::matching_delimiter(self.text, index + 1, '{', '}');
                self.emit(index, end, TokenKind::Subst);
                index = end;
                chunk = index;
                continue;
            }
            index += ch.len_utf8();
        }
        self.emit(chunk, self.len(), TokenKind::String);
        self.position = self.len();
    }

    /// Kotlin string templates: `$name` is a variable, `${…}` a substitution.
    fn kotlin_string(&mut self, multiline: bool) {
        let start = self.position;
        let quote = '"';
        let (open, closer): (usize, &str) = if multiline { (3, "\"\"\"") } else { (1, "\"") };
        let mut index = start + open;
        let mut chunk = start;
        while index < self.len() {
            let ch = self.text[index..].chars().next().unwrap();
            if !multiline && ch == '\\' {
                index += 1;
                if index < self.len() {
                    index += self.text[index..]
                        .chars()
                        .next()
                        .map_or(1, |c| c.len_utf8());
                }
                continue;
            }
            if multiline && self.text[index..].starts_with(closer) {
                index += closer.len();
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if !multiline && ch == quote {
                index += 1;
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if !multiline && ch == '\n' {
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if ch == '$' && !self.text[index..].starts_with("\\$") {
                self.emit(chunk, index, TokenKind::String);
                if self.text[index..].starts_with("${") {
                    let end = Self::matching_delimiter(self.text, index, '{', '}');
                    self.emit(index, end, TokenKind::Subst);
                    index = end;
                } else {
                    let mut end = index + 1;
                    while end < self.len() {
                        let next = self.text[end..].chars().next().unwrap();
                        if !Self::is_ident_continue(next) {
                            break;
                        }
                        end += next.len_utf8();
                    }
                    self.emit(index, end, TokenKind::Variable);
                    index = end;
                }
                chunk = index;
                continue;
            }
            index += ch.len_utf8();
        }
        self.emit(chunk, self.len(), TokenKind::String);
        self.position = self.len();
    }

    /// Swift strings: `\(…)` interpolation is a substitution.
    fn swift_string(&mut self, multiline: bool) {
        let start = self.position;
        let (open, closer): (usize, &str) = if multiline { (3, "\"\"\"") } else { (1, "\"") };
        let mut index = start + open;
        let mut chunk = start;
        while index < self.len() {
            let ch = self.text[index..].chars().next().unwrap();
            if ch == '\\' {
                if self.text[index..].starts_with("\\(") {
                    self.emit(chunk, index, TokenKind::String);
                    let end = Self::matching_delimiter(self.text, index + 1, '(', ')');
                    self.emit(index, end, TokenKind::Subst);
                    index = end;
                    chunk = index;
                    continue;
                }
                index += 1;
                if index < self.len() {
                    index += self.text[index..]
                        .chars()
                        .next()
                        .map_or(1, |c| c.len_utf8());
                }
                continue;
            }
            if multiline && self.text[index..].starts_with(closer) {
                index += closer.len();
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if !multiline && ch == '"' {
                index += 1;
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if !multiline && ch == '\n' {
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            index += ch.len_utf8();
        }
        self.emit(chunk, self.len(), TokenKind::String);
        self.position = self.len();
    }

    /// The byte offset just past the delimiter that closes `open` at `start`.
    fn matching_delimiter(text: &str, start: usize, open: char, close: char) -> usize {
        let mut depth = 0usize;
        let mut index = start;
        while index < text.len() {
            let ch = text[index..].chars().next().unwrap();
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return index + ch.len_utf8();
                }
            }
            index += ch.len_utf8();
        }
        text.len().max(start + open.len_utf8())
    }

    /// PHP `$variable` (also `${…}` outside strings).
    fn php_variable(&mut self) {
        let start = self.position;
        self.bump();
        if self.starts_with("{") {
            let end = Self::matching_delimiter(self.text, self.position, '{', '}');
            self.take(end, TokenKind::Variable);
            return;
        }
        while let Some(ch) = self.peek() {
            if !Self::is_ident_continue(ch) {
                break;
            }
            self.bump();
        }
        self.emit(start, self.position, TokenKind::Variable);
    }

    /// PHP double-quoted string with `$var` / `{$expr}` / `${expr}` interpolation.
    fn php_string(&mut self) {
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
            if ch == '\n' {
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if ch == '{' && self.text[index + 1..].starts_with('$') {
                self.emit(chunk, index, TokenKind::String);
                let end = Self::matching_delimiter(self.text, index, '{', '}');
                self.emit(index, end, TokenKind::Subst);
                index = end;
                chunk = index;
                continue;
            }
            if ch == '$' && !self.text[index + 1..].starts_with('{') {
                self.emit(chunk, index, TokenKind::String);
                let mut end = index + 1;
                while end < self.len() {
                    let next = self.text[end..].chars().next().unwrap();
                    if !Self::is_ident_continue(next) {
                        break;
                    }
                    end += next.len_utf8();
                }
                self.emit(index, end, TokenKind::Variable);
                index = end;
                chunk = index;
                continue;
            }
            index += ch.len_utf8();
        }
        self.emit(chunk, self.len(), TokenKind::String);
        self.position = self.len();
    }

    /// C# verbatim string: `@"…"`, where `""` is an escaped quote and newlines are allowed.
    fn csharp_verbatim_string(&mut self) {
        let start = self.position;
        let mut index = start + 2;
        while index < self.len() {
            if self.text[index..].starts_with("\"\"") {
                index += 2;
                continue;
            }
            if self.text.as_bytes()[index] == b'"' {
                index += 1;
                break;
            }
            index += self.text[index..]
                .chars()
                .next()
                .map_or(1, |c| c.len_utf8());
        }
        self.take(index.min(self.len()), TokenKind::String);
    }

    /// C# interpolated string: `$"…"` with `{expr}` substitutions (also accepts the `$@"…"` form).
    fn csharp_interpolated_string(&mut self) {
        let start = self.position;
        let mut index = start;
        if self.text[index..].starts_with("$@\"") {
            index += 3;
        } else {
            index += 2;
        }
        let verbatim = self.text[start..].starts_with("$@");
        let mut chunk = start;
        while index < self.len() {
            let ch = self.text[index..].chars().next().unwrap();
            if verbatim && self.text[index..].starts_with("\"\"") {
                index += 2;
                continue;
            }
            if !verbatim && ch == '\\' {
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
            if ch == '{' && !self.text[index..].starts_with("{{") {
                self.emit(chunk, index, TokenKind::String);
                let end = Self::matching_delimiter(self.text, index, '{', '}');
                self.emit(index, end, TokenKind::Subst);
                index = end;
                chunk = index;
                continue;
            }
            index += ch.len_utf8();
        }
        self.emit(chunk, self.len(), TokenKind::String);
        self.position = self.len();
    }

    // ── Ruby ───────────────────────────────────────────────────────────────────────────────

    fn ruby(&mut self) {
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if ch == '#' {
                self.line_comment();
                continue;
            }
            if self.at_line_start() && self.starts_with("=begin") {
                let start = self.position;
                let end = self.text[start..]
                    .find("\n=end")
                    .map_or(self.len(), |at| start + at + 5);
                self.take(end, TokenKind::Comment);
                continue;
            }
            if ch == '"' || ch == '\'' {
                self.ruby_string(ch == '\'');
                continue;
            }
            if ch == ':' && self.peek_at(1).is_some_and(Self::is_ident_start) {
                // Symbol literal (`:notes`, `:key?`).
                let start = self.position;
                self.bump();
                self.word();
                if matches!(self.peek(), Some('?' | '!')) {
                    self.bump();
                }
                self.emit(start, self.position, TokenKind::Symbol);
                continue;
            }
            if ch == '@' {
                // Instance (`@notes`) and class (`@@count`) variables.
                let start = self.position;
                self.bump();
                if self.peek() == Some('@') {
                    self.bump();
                }
                self.word();
                self.emit(start, self.position, TokenKind::Variable);
                continue;
            }
            if ch == '$' {
                let start = self.position;
                self.bump();
                self.word();
                self.emit(start, self.position, TokenKind::Variable);
                continue;
            }
            if ch.is_ascii_digit() {
                self.number();
                continue;
            }
            if Self::is_ident_start(ch) {
                let start = self.position;
                let (_, word) = self.word();
                // Method-name punctuation is part of the identifier.
                if matches!(self.peek(), Some('?' | '!')) {
                    self.bump();
                }
                let kind = if RUBY_LITERAL.contains(&word) {
                    TokenKind::Literal
                } else if RUBY_KEYWORD.contains(&word) {
                    TokenKind::Keyword
                } else if RUBY_BUILT_IN.contains(&word) {
                    TokenKind::Builtin
                } else if RUBY_VARIABLE_LANGUAGE.contains(&word) {
                    TokenKind::Variable
                } else if self.previous_word_skipping(start).is_some_and(|previous| {
                    matches!(
                        previous,
                        "class" | "module" | "def" | "include" | "extend" | "prepend"
                    )
                }) {
                    TokenKind::Title
                } else if word.len() > 1
                    && word
                        .chars()
                        .all(|ch| ch.is_uppercase() || ch.is_ascii_digit() || ch == '_')
                {
                    // `UPPER_CASE_CONSTANT` — `hljs-variable` in the Ruby grammar.
                    TokenKind::Variable
                } else if word.chars().next().is_some_and(|ch| ch.is_uppercase()) {
                    // CamelCase class references and declarations are `hljs-title`.
                    TokenKind::Title
                } else {
                    TokenKind::Plain
                };
                self.emit(start, self.position, kind);
                continue;
            }
            if matches!(ch, '{' | '}' | '(' | ')' | '[' | ']' | ';' | ',' | '.') {
                self.bump_char(TokenKind::Punctuation);
            } else {
                self.bump_char(TokenKind::Operator);
            }
        }
    }

    fn ruby_string(&mut self, single: bool) {
        let start = self.position;
        let quote = self.peek().unwrap();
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
            if ch == quote {
                index += 1;
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if single && ch == '\n' {
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if !single && ch == '#' && self.text[index..].starts_with("#{") {
                self.emit(chunk, index, TokenKind::String);
                let end = Self::matching_delimiter(self.text, index + 1, '{', '}');
                self.emit(index, end, TokenKind::Subst);
                index = end;
                chunk = index;
                continue;
            }
            index += ch.len_utf8();
        }
        self.emit(chunk, self.len(), TokenKind::String);
        self.position = self.len();
    }

    // ── Lua ────────────────────────────────────────────────────────────────────────────────

    fn lua(&mut self) {
        let mut expect_function_name = false;
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if self.starts_with("--") {
                if let Some(end) = self.lua_long_bracket(self.position + 2) {
                    self.take(end, TokenKind::Comment);
                } else {
                    self.line_comment();
                }
                continue;
            }
            if expect_function_name {
                expect_function_name = false;
                if Self::is_ident_start(ch) {
                    let start = self.position;
                    self.word();
                    while matches!(self.peek(), Some('.' | ':')) {
                        self.bump();
                        self.word();
                    }
                    self.emit(start, self.position, TokenKind::Title);
                    continue;
                }
            }
            if let Some(end) = self.lua_long_bracket(self.position) {
                self.take(end, TokenKind::String);
                continue;
            }
            if ch == '"' || ch == '\'' {
                self.plain_quoted(1, false);
                continue;
            }
            if ch.is_ascii_digit() {
                self.number();
                continue;
            }
            if Self::is_ident_start(ch) {
                let start = self.position;
                let (_, word) = self.word();
                let kind = if LUA_LITERAL.contains(&word) {
                    TokenKind::Literal
                } else if LUA_KEYWORD.contains(&word) {
                    TokenKind::Keyword
                } else if LUA_BUILT_IN.contains(&word) {
                    TokenKind::Builtin
                } else {
                    TokenKind::Plain
                };
                self.emit(start, self.position, kind);
                if word == "function" {
                    expect_function_name = true;
                }
                continue;
            }
            if matches!(
                ch,
                '{' | '}' | '(' | ')' | '[' | ']' | ';' | ',' | '.' | ':' | '#'
            ) {
                self.bump_char(TokenKind::Punctuation);
            } else {
                self.bump_char(TokenKind::Operator);
            }
        }
    }

    /// A Lua long bracket (`[[…]]`, `[==[…]==]`) starting at `start`; returns the end offset.
    fn lua_long_bracket(&self, start: usize) -> Option<usize> {
        if start >= self.len() || self.text.as_bytes()[start] != b'[' {
            return None;
        }
        let mut open_end = start + 1;
        while open_end < self.len() && self.text.as_bytes()[open_end] == b'=' {
            open_end += 1;
        }
        if open_end >= self.len() || self.text.as_bytes()[open_end] != b'[' {
            return None;
        }
        let levels = open_end - start - 1;
        let close = format!("]{}]", "=".repeat(levels));
        Some(
            self.text[open_end + 1..]
                .find(&close)
                .map_or(self.len(), |at| open_end + 1 + at + close.len()),
        )
    }

    // ── GraphQL ────────────────────────────────────────────────────────────────────────────

    fn graphql(&mut self) {
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if ch == '#' {
                self.line_comment();
                continue;
            }
            if ch == '"' {
                if self.starts_with("\"\"\"") {
                    let start = self.position;
                    let end = self.text[start + 3..]
                        .find("\"\"\"")
                        .map_or(self.len(), |at| start + 3 + at + 3);
                    self.take(end, TokenKind::String);
                } else {
                    self.plain_quoted(1, false);
                }
                continue;
            }
            if ch == '$' {
                let start = self.position;
                self.bump();
                self.word();
                self.emit(start, self.position, TokenKind::Variable);
                continue;
            }
            if ch == '@' {
                let start = self.position;
                self.bump();
                self.word();
                self.emit(start, self.position, TokenKind::Meta);
                continue;
            }
            if self.starts_with("...") {
                let end = self.position + 3;
                self.take(end, TokenKind::Punctuation);
                continue;
            }
            if ch.is_ascii_digit()
                || (ch == '-' && self.peek_at(1).is_some_and(|n| n.is_ascii_digit()))
            {
                let start = self.position;
                if self.peek() == Some('-') {
                    self.bump();
                }
                while let Some(next) = self.peek() {
                    if next.is_ascii_digit() || next == '.' {
                        self.bump();
                    } else {
                        break;
                    }
                }
                if matches!(self.peek(), Some('e' | 'E')) {
                    self.bump();
                    if matches!(self.peek(), Some('+' | '-')) {
                        self.bump();
                    }
                    while self.peek().is_some_and(|next| next.is_ascii_digit()) {
                        self.bump();
                    }
                }
                self.emit(start, self.position, TokenKind::Number);
                continue;
            }
            if Self::is_ident_start(ch) {
                let start = self.position;
                let (_, word) = self.word();
                let kind = if GRAPHQL_LITERAL.contains(&word) {
                    TokenKind::Literal
                } else if GRAPHQL_KEYWORD
                    .iter()
                    .any(|keyword| keyword.eq_ignore_ascii_case(word))
                {
                    TokenKind::Keyword
                } else if self.next_nonspace_char() == Some(':') {
                    // Argument and field names before a colon are `hljs-symbol`.
                    TokenKind::Symbol
                } else {
                    TokenKind::Plain
                };
                self.emit(start, self.position, kind);
                continue;
            }
            if matches!(
                ch,
                '{' | '}' | '(' | ')' | '[' | ']' | ':' | '=' | '!' | '|' | '&' | ','
            ) {
                self.bump_char(TokenKind::Punctuation);
            } else {
                self.bump_char(TokenKind::Operator);
            }
        }
    }

    // ── Nix ────────────────────────────────────────────────────────────────────────────────

    fn nix(&mut self) {
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if ch == '#' {
                self.line_comment();
                continue;
            }
            if self.starts_with("/*") {
                self.block_comment("*/");
                continue;
            }
            if ch == '"' {
                self.nix_string(false);
                continue;
            }
            if self.starts_with("''") {
                self.nix_string(true);
                continue;
            }
            if self.starts_with("${") {
                let start = self.position;
                let end = Self::matching_delimiter(self.text, start, '{', '}');
                self.take(end, TokenKind::Subst);
                continue;
            }
            if ch == '<' {
                // Search-path literal (`<nixpkgs>`).
                if let Some(close) = self.text[self.position..].find('>') {
                    if close > 1
                        && self.text[self.position + 1..self.position + close]
                            .chars()
                            .all(|next| {
                                next.is_alphanumeric()
                                    || matches!(next, '-' | '_' | '.' | '/' | '+')
                            })
                    {
                        let end = self.position + close + 1;
                        self.take(end, TokenKind::Symbol);
                        continue;
                    }
                }
            }
            if self.starts_with("./")
                || self.starts_with("../")
                || ch == '/'
                || self.starts_with("~/")
            {
                let start = self.position;
                while let Some(next) = self.peek() {
                    if next.is_whitespace() || matches!(next, ';' | ')' | ']' | '}' | ',') {
                        break;
                    }
                    self.bump();
                }
                self.emit(start, self.position, TokenKind::Symbol);
                continue;
            }
            if ch.is_ascii_digit() {
                self.number();
                continue;
            }
            if Self::is_ident_start(ch) {
                let start = self.position;
                let (_, word) = self.word();
                let kind = if NIX_LITERAL.contains(&word) {
                    TokenKind::Literal
                } else if NIX_KEYWORD.contains(&word) {
                    TokenKind::Keyword
                } else if NIX_BUILT_IN.contains(&word) {
                    TokenKind::Builtin
                } else if self.next_nonspace_char() == Some('=') {
                    // Attribute names (`pname = …`) take `hljs-attr`.
                    TokenKind::Attr
                } else {
                    TokenKind::Plain
                };
                self.emit(start, self.position, kind);
                continue;
            }
            if matches!(
                ch,
                '{' | '}' | '[' | ']' | '(' | ')' | ';' | ':' | ',' | '.' | '?'
            ) {
                self.bump_char(TokenKind::Punctuation);
            } else {
                self.bump_char(TokenKind::Operator);
            }
        }
    }

    /// Nix strings: `"…"` with `${…}` interpolation, or the indented `''…''` form.
    fn nix_string(&mut self, indented: bool) {
        let start = self.position;
        let open = if indented { 2 } else { 1 };
        let mut index = start + open;
        let mut chunk = start;
        while index < self.len() {
            let ch = self.text[index..].chars().next().unwrap();
            if !indented && ch == '\\' {
                index += 1;
                if index < self.len() {
                    index += self.text[index..]
                        .chars()
                        .next()
                        .map_or(1, |c| c.len_utf8());
                }
                continue;
            }
            if !indented && ch == '"' {
                index += 1;
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if indented && self.text[index..].starts_with("'''") {
                index += 3;
                continue;
            }
            if indented && self.text[index..].starts_with("''") {
                index += 2;
                self.emit(chunk, index, TokenKind::String);
                self.position = index;
                return;
            }
            if ch == '$' && self.text[index..].starts_with("${") {
                self.emit(chunk, index, TokenKind::String);
                let end = Self::matching_delimiter(self.text, index + 1, '{', '}');
                self.emit(index, end, TokenKind::Subst);
                index = end;
                chunk = index;
                continue;
            }
            index += ch.len_utf8();
        }
        self.emit(chunk, self.len(), TokenKind::String);
        self.position = self.len();
    }

    // ── YAML ───────────────────────────────────────────────────────────────────────────────

    fn yaml(&mut self) {
        let mut index = 0usize;
        while index <= self.len() {
            let line_end = self.text[index..]
                .find('\n')
                .map_or(self.len(), |at| index + at);
            let indent = self.text[index..line_end]
                .chars()
                .take_while(|ch| *ch == ' ')
                .count();
            let mut cursor = index + indent;
            if cursor >= line_end {
                // Blank line.
            } else if self.text[cursor..line_end].starts_with('#') {
                self.emit(cursor, line_end, TokenKind::Comment);
            } else if self.text[cursor..line_end].starts_with("---")
                || self.text[cursor..line_end].starts_with("...")
            {
                // Document marker: `hljs-string` in the YAML grammar.
                self.emit(cursor, cursor + 3, TokenKind::String);
                cursor += 3;
                cursor = self.yaml_value(cursor, line_end, indent);
                if cursor > line_end {
                    index = cursor;
                    continue;
                }
            } else {
                // Block sequence entries (`- item`, `- key: value`).
                while cursor < line_end && self.text[cursor..].starts_with('-') {
                    let after = cursor + 1;
                    if after < line_end
                        && (self.text.as_bytes()[after] == b' '
                            || self.text.as_bytes()[after] == b'\t')
                    {
                        self.emit(cursor, after, TokenKind::Bullet);
                        cursor = after;
                        while cursor < line_end && self.text.as_bytes()[cursor] == b' ' {
                            cursor += 1;
                        }
                    } else {
                        break;
                    }
                }
                if cursor < line_end && !self.text[cursor..line_end].trim().is_empty() {
                    cursor = self.yaml_key_or_value(cursor, line_end, indent);
                }
                if cursor > line_end {
                    index = cursor;
                    continue;
                }
            }
            if line_end >= self.len() {
                break;
            }
            index = line_end + 1;
        }
        self.position = self.len();
    }

    /// A mapping key followed by `:`, or a bare value.
    fn yaml_key_or_value(&mut self, cursor: usize, line_end: usize, indent: usize) -> usize {
        let start = cursor;
        let quoted = matches!(self.text.as_bytes()[cursor], b'"' | b'\'');
        let mut scan = cursor;
        if quoted {
            let quote = self.text.as_bytes()[cursor] as char;
            scan += 1;
            while scan < line_end {
                let ch = self.text[scan..].chars().next().unwrap();
                if quote == '"' && ch == '\\' {
                    scan += 2;
                    continue;
                }
                scan += ch.len_utf8();
                if ch == quote {
                    break;
                }
            }
            let mut after = scan;
            while after < line_end && self.text.as_bytes()[after] == b' ' {
                after += 1;
            }
            if after < line_end && self.text.as_bytes()[after] == b':' {
                self.emit(start, after + 1, TokenKind::Attr);
                return self.yaml_value(after + 1, line_end, indent);
            }
            // A quoted scalar is just a string value.
            self.emit(start, scan.min(line_end), TokenKind::String);
            return self.yaml_value(scan.min(line_end), line_end, indent);
        }
        while scan < line_end {
            let ch = self.text[scan..].chars().next().unwrap();
            if ch == ':' {
                let next = self.text.as_bytes().get(scan + 1).copied();
                if next.is_none() || matches!(next, Some(b' ' | b'\t' | b'\n' | b'\r')) {
                    // YAML 1.1 merge keys (`<<:`) are `hljs-string` in the grammar.
                    let kind = if self.text[start..scan].trim_start().starts_with('<') {
                        TokenKind::String
                    } else {
                        TokenKind::Attr
                    };
                    self.emit(start, scan + 1, kind);
                    return self.yaml_value(scan + 1, line_end, indent);
                }
            }
            if matches!(ch, '#') && scan > start && self.text.as_bytes()[scan - 1] == b' ' {
                break;
            }
            scan += ch.len_utf8();
        }
        self.yaml_value(start, line_end, indent)
    }

    /// Values after a key (or a whole bare line): anchors, aliases, tags, block scalars, quoting.
    fn yaml_value(&mut self, mut cursor: usize, line_end: usize, indent: usize) -> usize {
        let mut brace_depth = 0usize;
        while cursor < line_end {
            let ch = self.text[cursor..].chars().next().unwrap();
            if ch == ' ' || ch == '\t' {
                cursor += ch.len_utf8();
                continue;
            }
            if ch == '#' && (cursor == 0 || self.text.as_bytes()[cursor - 1] == b' ') {
                self.emit(cursor, line_end, TokenKind::Comment);
                return line_end;
            }
            if ch == '"' || ch == '\'' {
                let start = cursor;
                let quote = ch;
                cursor += 1;
                while cursor < line_end {
                    let next = self.text[cursor..].chars().next().unwrap();
                    if quote == '"' && next == '\\' {
                        cursor += 2;
                        continue;
                    }
                    if quote == '\''
                        && next == '\''
                        && self.text.as_bytes().get(cursor + 1) == Some(&b'\'')
                    {
                        cursor += 2;
                        continue;
                    }
                    cursor += next.len_utf8();
                    if next == quote {
                        break;
                    }
                }
                self.emit(start, cursor.min(line_end), TokenKind::String);
                continue;
            }
            if ch == '&' || ch == '*' {
                // Anchor / alias.
                let start = cursor;
                cursor += 1;
                while cursor < line_end
                    && !self.text[cursor..].chars().next().unwrap().is_whitespace()
                {
                    cursor += self.text[cursor..].chars().next().unwrap().len_utf8();
                }
                self.emit(start, cursor, TokenKind::Meta);
                continue;
            }
            if ch == '!' {
                // Tag (`!!str`, `!custom`).
                let start = cursor;
                cursor += 1;
                while cursor < line_end
                    && !self.text[cursor..].chars().next().unwrap().is_whitespace()
                {
                    cursor += self.text[cursor..].chars().next().unwrap().len_utf8();
                }
                self.emit(start, cursor, TokenKind::Meta);
                continue;
            }
            if ch == '|' || ch == '>' {
                // Block scalar: the rest of this line is the header, then every following line
                // indented deeper than the key belongs to the scalar (blank lines allowed).
                let start = cursor;
                let mut end = line_end.min(self.len());
                let mut scan = end;
                loop {
                    if scan >= self.len() {
                        break;
                    }
                    let next_end = self.text[scan + 1..]
                        .find('\n')
                        .map_or(self.len(), |at| scan + 1 + at);
                    let next_indent = self.text[scan + 1..next_end]
                        .chars()
                        .take_while(|ch| *ch == ' ')
                        .count();
                    let next_blank = self.text[scan + 1..next_end].trim().is_empty();
                    if !next_blank && next_indent <= indent {
                        break;
                    }
                    end = next_end;
                    scan = next_end;
                }
                if end < self.len() {
                    end += 1;
                }
                self.emit(start, end, TokenKind::String);
                return end;
            }
            if ch == '{' {
                brace_depth += 1;
                cursor += 1;
                continue;
            }
            if ch == '}' {
                brace_depth = brace_depth.saturating_sub(1);
                cursor += 1;
                continue;
            }
            if ch == '[' || ch == ']' || ch == ',' {
                cursor += 1;
                continue;
            }
            if ch.is_ascii_digit() || (ch == '-' && self.peek_digit_at(cursor + 1)) {
                let start = cursor;
                while cursor < line_end {
                    let next = self.text[cursor..].chars().next().unwrap();
                    if next.is_ascii_alphanumeric() || matches!(next, '.' | '_' | ':' | '+') {
                        cursor += next.len_utf8();
                    } else {
                        break;
                    }
                }
                self.emit(start, cursor, TokenKind::Number);
                continue;
            }
            if ch.is_alphabetic() || matches!(ch, '$' | '/' | '~' | '@' | '.') {
                // An unquoted scalar: it ends at the line end or a flow/comment delimiter.
                let start = cursor;
                while cursor < line_end {
                    let next = self.text[cursor..].chars().next().unwrap();
                    if matches!(next, ',' | ']' | '}') {
                        break;
                    }
                    if next == '#'
                        && self.text.as_bytes().get(cursor.wrapping_sub(1)) == Some(&b' ')
                    {
                        break;
                    }
                    if brace_depth > 0
                        && next == ':'
                        && self
                            .text
                            .as_bytes()
                            .get(cursor + 1)
                            .is_none_or(|byte| byte.is_ascii_whitespace())
                    {
                        break;
                    }
                    cursor += next.len_utf8();
                }
                let word = self.text[start..cursor].trim_end();
                let end = start + word.len();
                let kind = if matches_ignore_ascii_case(word, &YAML_LITERAL) {
                    TokenKind::Literal
                } else {
                    TokenKind::String
                };
                // Inside an inline mapping (`{a: 1}`) a scalar followed by `:` is a key.
                if brace_depth > 0 && self.text.as_bytes().get(end) == Some(&b':') {
                    self.emit(start, end + 1, TokenKind::Attr);
                    cursor = end + 1;
                } else {
                    self.emit(start, end, kind);
                    cursor = end;
                }
                continue;
            }
            cursor += ch.len_utf8();
        }
        cursor
    }

    fn peek_digit_at(&self, index: usize) -> bool {
        self.text
            .as_bytes()
            .get(index)
            .is_some_and(|byte| byte.is_ascii_digit())
    }

    // ── TOML ───────────────────────────────────────────────────────────────────────────────

    fn toml(&mut self) {
        let mut index = 0usize;
        let mut at_line_start = true;
        while index < self.len() {
            let ch = self.text[index..].chars().next().unwrap();
            if ch == '\n' {
                at_line_start = true;
                index += 1;
                continue;
            }
            if ch == ' ' || ch == '\t' || ch == '\r' {
                index += 1;
                continue;
            }
            let line_end = self.text[index..]
                .find('\n')
                .map_or(self.len(), |at| index + at);
            if ch == '#' {
                self.emit(index, line_end, TokenKind::Comment);
                index = line_end;
                continue;
            }
            if at_line_start && ch == '[' {
                let close = if self.text[index..].starts_with("[[") {
                    self.text[index..].find("]]").map(|at| index + at + 2)
                } else {
                    self.text[index..].find(']').map(|at| index + at + 1)
                };
                let end = close.map_or(line_end, |end| end.min(line_end));
                self.emit(index, end, TokenKind::Section);
                index = end;
                at_line_start = false;
                continue;
            }
            if at_line_start {
                // A key runs up to the `=` that starts the value.
                let mut scan = index;
                let mut key_end = None;
                while scan < line_end {
                    let next = self.text[scan..].chars().next().unwrap();
                    if next == '=' {
                        key_end = Some(scan);
                        break;
                    }
                    if next == '#' {
                        break;
                    }
                    scan += next.len_utf8();
                }
                if let Some(equal) = key_end {
                    let raw = self.text[index..equal].trim_end();
                    let trimmed = index + raw.len();
                    if trimmed > index {
                        self.emit(index, trimmed, TokenKind::Attr);
                    }
                    index = equal + 1;
                    at_line_start = false;
                    continue;
                }
            }
            at_line_start = false;
            if ch == '"' || ch == '\'' {
                index = self.toml_string(index);
                continue;
            }
            if ch.is_ascii_digit() || (ch == '-' && self.peek_digit_at(index + 1)) {
                let start = index;
                while index < line_end {
                    let next = self.text[index..].chars().next().unwrap();
                    if next.is_ascii_alphanumeric() || matches!(next, '-' | ':' | '.' | '_' | '+') {
                        index += next.len_utf8();
                    } else {
                        break;
                    }
                }
                self.emit(start, index, TokenKind::Number);
                continue;
            }
            if ch.is_alphabetic() || ch == '_' {
                let start = index;
                while index < line_end {
                    let next = self.text[index..].chars().next().unwrap();
                    if next.is_alphanumeric() || matches!(next, '_' | '-') {
                        index += next.len_utf8();
                    } else {
                        break;
                    }
                }
                let word = &self.text[start..index];
                if matches_ignore_ascii_case(word, &["true", "false"]) {
                    self.emit(start, index, TokenKind::Literal);
                }
                continue;
            }
            index += ch.len_utf8();
        }
        self.position = self.len();
    }

    /// A TOML string (basic `"…"`, literal `'…'`, or the multiline forms); returns the end offset.
    fn toml_string(&mut self, start: usize) -> usize {
        let bytes = self.text.as_bytes();
        let quote = bytes[start];
        let multiline =
            bytes.get(start + 1) == Some(&quote) && bytes.get(start + 2) == Some(&quote);
        let mut index = start + if multiline { 3 } else { 1 };
        while index < self.len() {
            let byte = bytes[index];
            if quote == b'"' && byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == quote {
                if multiline {
                    if bytes.get(index + 1) == Some(&quote) && bytes.get(index + 2) == Some(&quote)
                    {
                        index += 3;
                        break;
                    }
                } else {
                    index += 1;
                    break;
                }
            }
            index += 1;
        }
        let end = index.min(self.len());
        self.emit(start, end, TokenKind::String);
        end
    }

    // ── INI ────────────────────────────────────────────────────────────────────────────────

    fn ini(&mut self) {
        let mut index = 0usize;
        while index <= self.len() {
            let line_end = self.text[index..]
                .find('\n')
                .map_or(self.len(), |at| index + at);
            let indent = self.text[index..line_end]
                .chars()
                .take_while(|ch| *ch == ' ' || *ch == '\t')
                .count();
            let mut cursor = index + indent;
            if cursor < line_end
                && (self.text[cursor..].starts_with(';') || self.text[cursor..].starts_with('#'))
            {
                self.emit(cursor, line_end, TokenKind::Comment);
            } else if cursor < line_end && self.text.as_bytes()[cursor] == b'[' {
                let end = self.text[cursor..line_end]
                    .find(']')
                    .map_or(line_end, |at| cursor + at + 1);
                self.emit(cursor, end, TokenKind::Section);
                cursor = end;
                self.ini_tail(cursor, line_end);
            } else if cursor < line_end {
                // `key = value`
                if let Some(equal) = self.text[cursor..line_end].find('=') {
                    let equal = cursor + equal;
                    let raw = self.text[cursor..equal].trim_end();
                    let key_end = cursor + raw.len();
                    if key_end > cursor {
                        self.emit(cursor, key_end, TokenKind::Attr);
                    }
                    cursor = equal + 1;
                    self.ini_value(&mut cursor, line_end);
                } else {
                    self.ini_value(&mut cursor, line_end);
                }
            }
            if line_end >= self.len() {
                break;
            }
            index = line_end + 1;
        }
        self.position = self.len();
    }

    fn ini_value(&mut self, cursor: &mut usize, line_end: usize) {
        while *cursor < line_end {
            let ch = self.text[*cursor..].chars().next().unwrap();
            if ch == ' ' || ch == '\t' {
                *cursor += 1;
                continue;
            }
            if ch == ';' || ch == '#' {
                self.emit(*cursor, line_end, TokenKind::Comment);
                *cursor = line_end;
                return;
            }
            if ch == '"' || ch == '\'' {
                let start = *cursor;
                let quote = ch;
                *cursor += 1;
                while *cursor < line_end {
                    let next = self.text[*cursor..].chars().next().unwrap();
                    if quote == '"' && next == '\\' {
                        *cursor += 2;
                        continue;
                    }
                    *cursor += next.len_utf8();
                    if next == quote {
                        break;
                    }
                }
                self.emit(start, (*cursor).min(line_end), TokenKind::String);
                continue;
            }
            if ch.is_ascii_digit() || (ch == '-' && self.peek_digit_at(*cursor + 1)) {
                let start = *cursor;
                while *cursor < line_end {
                    let next = self.text[*cursor..].chars().next().unwrap();
                    if next.is_ascii_alphanumeric() || matches!(next, '.' | '-') {
                        *cursor += next.len_utf8();
                    } else {
                        break;
                    }
                }
                self.emit(start, *cursor, TokenKind::Number);
                continue;
            }
            // An unquoted word: `true`/`false` are literals, anything else stays plain.
            let start = *cursor;
            while *cursor < line_end {
                let next = self.text[*cursor..].chars().next().unwrap();
                if next == ';' || next == '#' {
                    self.ini_tail(*cursor, line_end);
                    *cursor = line_end;
                    return;
                }
                *cursor += next.len_utf8();
            }
            let word = self.text[start..*cursor].trim_end();
            if matches_ignore_ascii_case(word, &["true", "false"]) {
                self.emit(start, start + word.len(), TokenKind::Literal);
            }
        }
    }

    fn ini_tail(&mut self, cursor: usize, line_end: usize) {
        let mut scan = cursor;
        while scan < line_end {
            let ch = self.text[scan..].chars().next().unwrap();
            if ch == ';' || ch == '#' {
                self.emit(scan, line_end, TokenKind::Comment);
                return;
            }
            scan += ch.len_utf8();
        }
    }

    // ── Diff ──────────────────────────────────────────────────────────────────────────────

    fn diff(&mut self) {
        let mut index = 0usize;
        while index < self.len() {
            let line_end = self.text[index..]
                .find('\n')
                .map_or(self.len(), |at| index + at);
            let line = &self.text[index..line_end];
            let kind = if line.starts_with("diff ")
                || line.starts_with("index ")
                || line.starts_with("--- ")
                || line.starts_with("+++ ")
                || line.starts_with("*** ")
                || line.starts_with("new file mode")
                || line.starts_with("deleted file mode")
                || line.starts_with("old mode")
                || line.starts_with("new mode")
                || line.starts_with("similarity index")
                || line.starts_with("rename ")
                || line.starts_with("Binary files")
            {
                Some(TokenKind::Comment)
            } else if line.starts_with("@@") || line.starts_with("\\ No newline") {
                Some(TokenKind::Meta)
            } else if line.starts_with('-') {
                Some(TokenKind::Deletion)
            } else if line.starts_with('+') {
                Some(TokenKind::Addition)
            } else if line.starts_with('!') {
                Some(TokenKind::Deletion)
            } else {
                None
            };
            if let Some(kind) = kind {
                self.emit(index, line_end, kind);
            }
            if line_end >= self.len() {
                break;
            }
            index = line_end + 1;
        }
        self.position = self.len();
    }

    // ── Dockerfile ─────────────────────────────────────────────────────────────────────────

    fn dockerfile(&mut self) {
        const INSTRUCTIONS: &[&str] = &[
            "add",
            "arg",
            "cmd",
            "copy",
            "entrypoint",
            "env",
            "expose",
            "from",
            "healthcheck",
            "label",
            "maintainer",
            "onbuild",
            "run",
            "shell",
            "stopsignal",
            "user",
            "volume",
            "workdir",
        ];
        let mut index = 0usize;
        while index <= self.len() {
            let line_end = self.text[index..]
                .find('\n')
                .map_or(self.len(), |at| index + at);
            let indent = self.text[index..line_end]
                .chars()
                .take_while(|ch| *ch == ' ')
                .count();
            let mut cursor = index + indent;
            if cursor < line_end && self.text.as_bytes()[cursor] == b'#' {
                self.emit(cursor, line_end, TokenKind::Comment);
            } else if cursor < line_end {
                let word_start = cursor;
                while cursor < line_end
                    && self.text[cursor..]
                        .chars()
                        .next()
                        .is_some_and(|ch| ch.is_ascii_alphabetic())
                {
                    cursor += 1;
                }
                let word = &self.text[word_start..cursor];
                if INSTRUCTIONS
                    .iter()
                    .any(|instruction| instruction.eq_ignore_ascii_case(word))
                {
                    self.emit(word_start, cursor, TokenKind::Keyword);
                }
                while cursor < line_end {
                    let ch = self.text[cursor..].chars().next().unwrap();
                    if ch == '#'
                        && (cursor == word_start || self.text.as_bytes()[cursor - 1] == b' ')
                    {
                        self.emit(cursor, line_end, TokenKind::Comment);
                        cursor = line_end;
                        continue;
                    }
                    if ch == '"' {
                        let start = cursor;
                        cursor += 1;
                        while cursor < line_end {
                            let next = self.text[cursor..].chars().next().unwrap();
                            if next == '\\' {
                                cursor += 2;
                                continue;
                            }
                            cursor += next.len_utf8();
                            if next == '"' {
                                break;
                            }
                        }
                        cursor = cursor.min(line_end);
                        self.emit(start, cursor, TokenKind::String);
                        continue;
                    }
                    if ch.is_ascii_digit() || (ch == '.' && self.peek_digit_at(cursor + 1)) {
                        let start = cursor;
                        while cursor < line_end {
                            let next = self.text[cursor..].chars().next().unwrap();
                            if next.is_ascii_alphanumeric() || next == '.' {
                                cursor += next.len_utf8();
                            } else {
                                break;
                            }
                        }
                        self.emit(start, cursor, TokenKind::Number);
                        continue;
                    }
                    cursor += ch.len_utf8();
                }
            }
            if line_end >= self.len() {
                break;
            }
            index = line_end + 1;
        }
        self.position = self.len();
    }

    // ── Makefile ───────────────────────────────────────────────────────────────────────────

    fn makefile(&mut self) {
        const DIRECTIVES: &[&str] = &[
            "define", "endef", "undefine", "ifdef", "ifndef", "ifeq", "ifneq", "else", "endif",
            "include", "-include", "sinclude", "override", "export", "unexport", "private",
            "vpath",
        ];
        let mut index = 0usize;
        while index <= self.len() {
            let line_end = self.text[index..]
                .find('\n')
                .map_or(self.len(), |at| index + at);
            let line = &self.text[index..line_end];
            let trimmed = line.trim_start();
            let indent = line.len() - trimmed.len();
            if trimmed.is_empty() {
                // Blank line.
            } else if line.starts_with('\t') {
                // A recipe line: only its variable references are coloured.
                self.makefile_inline(index, line_end, false);
            } else if trimmed.starts_with('#') {
                self.emit(index + indent, line_end, TokenKind::Comment);
            } else if trimmed.starts_with(".PHONY:") {
                // `hljs-meta` covers the rest of a .PHONY line; the target name is a keyword.
                let start = index + indent;
                // `.PHONY` is a keyword nested inside the meta span: the reference paints it
                // blue-and-bold via inheritance, which `MetaKeyword` expresses in the flat model.
                self.emit(start, start + ".PHONY".len(), TokenKind::MetaKeyword);
                self.emit(start + ".PHONY".len(), line_end, TokenKind::Meta);
            } else {
                let start = index + indent;
                let mut word_end = start;
                while word_end < line_end {
                    let ch = self.text[word_end..].chars().next().unwrap();
                    if ch.is_whitespace() || ch == ':' || ch == '=' {
                        break;
                    }
                    word_end += ch.len_utf8();
                }
                let directive = DIRECTIVES.contains(&&self.text[start..word_end]);
                if directive {
                    self.emit(start, word_end, TokenKind::Keyword);
                    self.makefile_inline(word_end, line_end, false);
                } else if let Some(colon) = Self::makefile_rule_colon(&self.text[start..line_end]) {
                    // A target line is one `hljs-section` span for the whole line; variable
                    // references inside it override that ink.
                    let _ = colon;
                    self.makefile_inline(start, line_end, true);
                } else {
                    self.makefile_inline(start, line_end, false);
                }
            }
            if line_end >= self.len() {
                break;
            }
            index = line_end + 1;
        }
        self.position = self.len();
    }

    /// The `:` that turns a line into a rule (skipping `$(…)` expansions and `:=` assignments).
    fn makefile_rule_colon(line: &str) -> Option<usize> {
        let bytes = line.as_bytes();
        let mut depth = 0usize;
        let mut index = 0usize;
        while index < bytes.len() {
            match bytes[index] {
                b'$' if bytes.get(index + 1) == Some(&b'(')
                    || bytes.get(index + 1) == Some(&b'{') =>
                {
                    depth += 1;
                    index += 2;
                    continue;
                }
                b')' | b'}' if depth > 0 => depth -= 1,
                b'=' if depth == 0 => return None,
                b':' if depth == 0 => {
                    // `::=` is a variable assignment, not a rule.
                    if bytes.get(index + 1) == Some(&b'=') {
                        return None;
                    }
                    return Some(index);
                }
                _ => {}
            }
            index += 1;
        }
        None
    }

    /// Colour `$(…)`, `${…}` and `$@`-style references in a Makefile line. With `section` set the
    /// line is part of a `hljs-section` target span, so every other byte is emitted as `Section`.
    fn makefile_inline(&mut self, from: usize, to: usize, section: bool) {
        let to = to.min(self.len());
        let mut cursor = from;
        let mut plain_from = from;
        while cursor < to {
            let ch = self.text[cursor..].chars().next().unwrap();
            if ch == '#' {
                // The grammar's hash comment rule applies everywhere except inside the section
                // span (TARGET only contains VARIABLE).
                if section {
                    cursor += 1;
                    continue;
                }
                if plain_from < cursor {
                    self.emit(plain_from, cursor, TokenKind::Plain);
                }
                self.emit(cursor, to, TokenKind::Comment);
                return;
            }
            if ch == '"' {
                if plain_from < cursor {
                    self.emit(
                        plain_from,
                        cursor,
                        if section {
                            TokenKind::Section
                        } else {
                            TokenKind::Plain
                        },
                    );
                }
                let start = cursor;
                cursor += 1;
                while cursor < to {
                    let next = self.text[cursor..].chars().next().unwrap();
                    if next == '\\' {
                        cursor += 2;
                        continue;
                    }
                    cursor += next.len_utf8();
                    if next == '"' {
                        break;
                    }
                }
                self.emit(start, cursor.min(to), TokenKind::String);
                plain_from = cursor;
                continue;
            }
            if ch == '$' && cursor + 1 < to {
                let open = self.text.as_bytes()[cursor + 1];
                if open == b'(' || open == b'{' {
                    let close = if open == b'(' { ')' } else { '}' };
                    let open_char = if open == b'(' { '(' } else { '{' };
                    let end =
                        Self::matching_delimiter(self.text, cursor + 1, open_char, close).min(to);
                    let inner_start = cursor + 2;
                    let inner_end = end.saturating_sub(1);
                    let inner = &self.text[inner_start..inner_end.max(inner_start)];
                    let is_ident = !inner.is_empty()
                        && inner
                            .chars()
                            .all(|next| next.is_alphanumeric() || next == '_' || next == '-');
                    // FUNC: `$(name args…)` — the name is followed by whitespace.
                    let mut function_shape = false;
                    if !is_ident
                        && inner
                            .chars()
                            .next()
                            .is_some_and(|next| next.is_alphanumeric() || next == '_')
                    {
                        let mut name_end = inner_start;
                        while name_end < inner_end
                            && !self.text[name_end..]
                                .chars()
                                .next()
                                .unwrap()
                                .is_whitespace()
                        {
                            name_end += self.text[name_end..].chars().next().unwrap().len_utf8();
                        }
                        function_shape = name_end < inner_end;
                    }
                    if is_ident || function_shape {
                        if plain_from < cursor {
                            self.emit(
                                plain_from,
                                cursor,
                                if section {
                                    TokenKind::Section
                                } else {
                                    TokenKind::Plain
                                },
                            );
                        }
                        if is_ident {
                            // `$(NAME)` is one variable span.
                            self.emit(cursor, end, TokenKind::Variable);
                        } else {
                            // `$(func args…)` is a variable span whose function name is built_in.
                            const FUNCS: &[&str] = &[
                                "subst",
                                "patsubst",
                                "strip",
                                "findstring",
                                "filter",
                                "filter-out",
                                "sort",
                                "word",
                                "wordlist",
                                "firstword",
                                "lastword",
                                "dir",
                                "notdir",
                                "suffix",
                                "basename",
                                "addsuffix",
                                "addprefix",
                                "join",
                                "wildcard",
                                "realpath",
                                "abspath",
                                "error",
                                "warning",
                                "shell",
                                "origin",
                                "flavor",
                                "foreach",
                                "if",
                                "or",
                                "and",
                                "call",
                                "eval",
                                "file",
                                "value",
                            ];
                            let mut name_end = inner_start;
                            while name_end < inner_end
                                && !self.text[name_end..]
                                    .chars()
                                    .next()
                                    .unwrap()
                                    .is_whitespace()
                            {
                                name_end +=
                                    self.text[name_end..].chars().next().unwrap().len_utf8();
                            }
                            self.emit(cursor, inner_start, TokenKind::Variable);
                            let name = &self.text[inner_start..name_end];
                            if FUNCS.iter().any(|func| func.eq_ignore_ascii_case(name)) {
                                self.emit(inner_start, name_end, TokenKind::Builtin);
                            } else {
                                self.emit(inner_start, name_end, TokenKind::Variable);
                            }
                            self.emit(name_end, end, TokenKind::Variable);
                        }
                        cursor = end;
                        plain_from = cursor;
                        continue;
                    }
                    cursor += 2;
                    continue;
                }
                if matches!(open as char, '@' | '<' | '^' | '*' | '?' | '%' | '+') {
                    if plain_from < cursor {
                        self.emit(
                            plain_from,
                            cursor,
                            if section {
                                TokenKind::Section
                            } else {
                                TokenKind::Plain
                            },
                        );
                    }
                    self.emit(cursor, (cursor + 2).min(to), TokenKind::Variable);
                    cursor += 2;
                    plain_from = cursor;
                    continue;
                }
            }
            cursor += ch.len_utf8();
        }
        if plain_from < to {
            self.emit(
                plain_from,
                to,
                if section {
                    TokenKind::Section
                } else {
                    TokenKind::Plain
                },
            );
        }
    }

    // ── CSS / SCSS / Less ──────────────────────────────────────────────────────────────────
    //
    // The highlight.js CSS grammars are context-driven: selector lists, at-rule preludes and
    // declaration blocks colour the same word differently. The scanner mirrors that with a small
    // block stack, a "value position" flag and a one-token property lookahead. SCSS and Less add
    // `$`/`@` variables, `//` comments and at-rule keyword bodies on top of plain CSS.

    fn css(&mut self, flavor: CssFlavor) {
        // One entry per open `{…}` block: `true` when the body holds declarations.
        let mut blocks: Vec<bool> = Vec::new();
        let mut property_pending = false;
        let mut in_value = false;
        let mut at_prelude = false;
        let mut at_rule: &'static str = "";
        loop {
            if self.skip_space() {
                continue;
            }
            let Some(ch) = self.peek() else { break };
            if self.starts_with("/*") {
                self.block_comment("*/");
                continue;
            }
            if flavor != CssFlavor::Plain && self.starts_with("//") {
                self.line_comment();
                continue;
            }
            if ch == '}' {
                blocks.pop();
                property_pending = false;
                in_value = false;
                at_prelude = false;
                self.bump_char(TokenKind::Punctuation);
                continue;
            }
            if ch == '{' {
                let declarations = blocks.last().copied().unwrap_or(false);
                let child = if at_prelude {
                    !matches!(
                        at_rule,
                        "media"
                            | "supports"
                            | "document"
                            | "layer"
                            | "container"
                            | "scope"
                            | "keyframes"
                            | "-webkit-keyframes"
                            | "-moz-keyframes"
                            | "-o-keyframes"
                            | "-ms-keyframes"
                            | "starting-style"
                    )
                } else {
                    // A selector's body holds declarations; a rule inside declarations nests
                    // another declaration block.
                    let _ = declarations;
                    true
                };
                blocks.push(child);
                property_pending = false;
                in_value = false;
                at_prelude = false;
                self.bump_char(TokenKind::Punctuation);
                continue;
            }
            if ch == ';' {
                property_pending = false;
                in_value = false;
                at_prelude = false;
                self.bump_char(TokenKind::Punctuation);
                continue;
            }
            if ch == '@' {
                let start = self.position;
                self.bump();
                let (_, word) = self.word();
                let empty = word.is_empty();
                let is_less_variable = flavor == CssFlavor::Less && !less_at_rule(word);
                let known = css_at_rule(word);
                if empty {
                    continue;
                }
                if is_less_variable {
                    self.emit(start, self.position, TokenKind::Variable);
                    continue;
                }
                self.emit(start, self.position, TokenKind::Keyword);
                at_rule = known.unwrap_or("");
                at_prelude = true;
                continue;
            }
            if ch == '$' && flavor == CssFlavor::Scss {
                let start = self.position;
                self.bump();
                while let Some(next) = self.peek() {
                    if !(next.is_alphanumeric() || next == '_' || next == '-') {
                        break;
                    }
                    self.bump();
                }
                self.emit(start, self.position, TokenKind::Variable);
                continue;
            }
            if ch == '#' {
                let start = self.position;
                let digits = self.rest()[1..]
                    .chars()
                    .take_while(|next| next.is_ascii_hexdigit())
                    .count();
                if in_value && matches!(digits, 3 | 4 | 6 | 8) {
                    let after = start + 1 + digits;
                    let boundary = self.text.as_bytes().get(after).is_none_or(|byte| {
                        !(byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'-')
                    });
                    if boundary {
                        self.take(after, TokenKind::Number);
                        continue;
                    }
                }
                self.bump();
                while let Some(next) = self.peek() {
                    if !(next.is_alphanumeric() || matches!(next, '_' | '-')) {
                        break;
                    }
                    self.bump();
                }
                self.emit(start, self.position, TokenKind::SelectorId);
                continue;
            }
            if ch == '.' {
                if self.peek_at(1).is_some_and(|next| next.is_ascii_digit()) {
                    self.css_number();
                    continue;
                }
                let declarations = blocks.last().copied().unwrap_or(false);
                let member_access = declarations
                    && !in_value
                    && self.text[..self.position]
                        .trim_end()
                        .chars()
                        .next_back()
                        .is_some_and(|previous| previous.is_alphanumeric() || previous == ')');
                if !in_value && !member_access {
                    let start = self.position;
                    self.bump();
                    while let Some(next) = self.peek() {
                        if !(next.is_alphanumeric() || matches!(next, '_' | '-')) {
                            break;
                        }
                        self.bump();
                    }
                    self.emit(start, self.position, TokenKind::SelectorClass);
                    continue;
                }
                self.bump();
                continue;
            }
            if ch == ':' {
                if in_value || at_prelude {
                    self.bump_char(TokenKind::Punctuation);
                    continue;
                }
                // `$base: 16px` / `@base: 16px` — the colon of a variable declaration.
                let before = self.text[..self.position].trim_end();
                let mut word_start = before.len();
                while word_start > 0 {
                    let previous = before[..word_start].chars().next_back().unwrap();
                    if !(previous.is_alphanumeric() || matches!(previous, '_' | '-')) {
                        break;
                    }
                    word_start -= previous.len_utf8();
                }
                let sigil = if word_start > 0 {
                    before[..word_start].chars().next_back()
                } else {
                    None
                };
                let variable_declaration = (flavor == CssFlavor::Scss && sigil == Some('$'))
                    || (flavor == CssFlavor::Less && sigil == Some('@'));
                if variable_declaration {
                    self.bump_char(TokenKind::Punctuation);
                    continue;
                }
                if property_pending {
                    property_pending = false;
                    in_value = true;
                    self.bump_char(TokenKind::Punctuation);
                    continue;
                }
                let start = self.position;
                self.bump();
                if self.peek() == Some(':') {
                    self.bump();
                }
                while let Some(next) = self.peek() {
                    if !(next.is_alphanumeric() || next == '-' || next == '_') {
                        break;
                    }
                    self.bump();
                }
                self.emit(start, self.position, TokenKind::SelectorPseudo);
                continue;
            }
            if ch == '!' && self.starts_with("!important") {
                let end = self.position + "!important".len();
                if flavor == CssFlavor::Less {
                    self.take(end, TokenKind::Keyword);
                } else {
                    self.take(end, TokenKind::Meta);
                }
                continue;
            }
            if ch.is_ascii_digit() {
                self.css_number();
                continue;
            }
            if ch == '"' || ch == '\'' {
                self.plain_quoted(1, false);
                continue;
            }
            if ch.is_alphabetic() || ch == '_' || ch == '-' {
                let start = self.position;
                while let Some(next) = self.peek() {
                    if next.is_alphanumeric() || matches!(next, '_' | '-') {
                        self.bump();
                    } else {
                        break;
                    }
                }
                let end = self.position;
                let declarations = blocks.last().copied().unwrap_or(false);
                if in_value {
                    if self.next_nonspace_char() == Some('(') {
                        self.emit(start, end, TokenKind::Builtin);
                    }
                    continue;
                }
                if at_prelude {
                    if self.next_nonspace_char() == Some(':') {
                        self.emit(start, end, TokenKind::Attribute);
                    }
                    continue;
                }
                if declarations {
                    // Property names (and, in a nested selector, tag names) are distinguished by
                    // the colon that follows and what comes after it.
                    if let Some(kind) = self.css_word_position(start, end) {
                        if kind == TokenKind::Attribute {
                            property_pending = true;
                        }
                        self.emit(start, end, kind);
                        continue;
                    }
                    let nested_tag =
                        css_tag(&self.text[start..end]) && self.next_nonspace_char() == Some('{');
                    if nested_tag {
                        self.emit(start, end, TokenKind::SelectorTag);
                    }
                    continue;
                }
                let tag = css_tag(&self.text[start..end])
                    || matches!(&self.text[start..end], "from" | "to");
                if tag {
                    self.emit(start, end, TokenKind::SelectorTag);
                }
                continue;
            }
            if matches!(ch, '(' | ')' | '[' | ']' | ',') {
                self.bump_char(TokenKind::Punctuation);
                continue;
            }
            if matches!(ch, '>' | '+' | '~' | '*' | '=' | '|' | '&' | '%' | '/') {
                self.bump_char(TokenKind::Operator);
                continue;
            }
            self.bump();
        }
    }

    /// Classify a bare word in a declaration block: a property (`color:`), a nested selector tag
    /// (`div {`, `a:hover`) or nothing special.
    fn css_word_position(&self, start: usize, end: usize) -> Option<TokenKind> {
        let word = &self.text[start..end];
        let mut scan = end;
        while scan < self.len() {
            let ch = self.text[scan..].chars().next().unwrap();
            if ch == ' ' || ch == '\t' {
                scan += ch.len_utf8();
                continue;
            }
            break;
        }
        if scan >= self.len() || self.text.as_bytes()[scan] != b':' {
            return None;
        }
        let after = self.text.as_bytes().get(scan + 1).copied();
        // `a:hover` / `div:focus` — a selector tag with a pseudo class, not a property.
        let pseudo = matches!(after, Some(byte) if (byte as char).is_alphabetic() || byte == b':');
        if pseudo && css_tag(word) {
            return Some(TokenKind::SelectorTag);
        }
        // Custom properties (`--x:`) are the unstyled `hljs-attr` class.
        if word.starts_with("--") {
            return Some(TokenKind::Attr);
        }
        Some(TokenKind::Attribute)
    }

    fn css_number(&mut self) {
        let start = self.position;
        if self.peek() == Some('.') {
            self.bump();
        }
        while self.peek().is_some_and(|next| next.is_ascii_digit()) {
            self.bump();
        }
        if self.peek() == Some('.') && self.peek_at(1).is_some_and(|next| next.is_ascii_digit()) {
            self.bump();
            while self.peek().is_some_and(|next| next.is_ascii_digit()) {
                self.bump();
            }
        }
        while let Some(next) = self.peek() {
            if next.is_ascii_alphabetic() || next == '%' {
                self.bump();
            } else {
                break;
            }
        }
        self.emit(start, self.position, TokenKind::Number);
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
        (
            "c",
            "#include <stdio.h>\nint main(void) { const char *s = \"hi\\n\"; return 0; }",
        ),
        (
            "cpp",
            "#include <vector>\nclass Note : public Base { public: explicit Note(int n); };",
        ),
        (
            "csharp",
            "public sealed class Store<T> : IDisposable { public void Add(T item) { } }",
        ),
        (
            "java",
            "public final class Store implements AutoCloseable { @Override public void close() { } }",
        ),
        (
            "kotlin",
            "data class Note(val id: String)\nfun main() { println(\"items: $items\") }",
        ),
        (
            "swift",
            "struct Note: Codable { let id: UUID; func add(_ note: Note) throws { } }",
        ),
        (
            "go",
            "func main() { ch := make(chan int, 1); for i, note := range notes { _ = i } }",
        ),
        (
            "php",
            "<?php\nnamespace Gravity;\nclass App extends Base { public function make(): self { } }",
        ),
        (
            "ruby",
            "# comment\nclass Loader < Base\n  def initialize(path = nil)\n    @path = path\n  end\nend",
        ),
        (
            "lua",
            "-- note\nlocal Store = {}\nfunction Store.new(root) return setmetatable({}, Store) end",
        ),
        (
            "graphql",
            "# query\ntype Note { id: ID! title: String }\nquery Q($id: ID!) { note(id: $id) { id } }",
        ),
        (
            "yaml",
            "- a\nkey: value\nn: 1.5\non: true\nref: &anchor\ntext: |\n  body\n",
        ),
        (
            "toml",
            "# config\ntitle = \"x\"\n[editor]\nsize = 16\n[[notes]]\nid = \"a\"\n",
        ),
        ("ini", "; config\n[workspace]\nname = demo\nsize = 42\n"),
        (
            "diff",
            "diff --git a/a.md b/a.md\n@@ -1,2 +1,2 @@\n-old\n+new\n same\n",
        ),
        (
            "dockerfile",
            "# build\nFROM node:22 AS build\nENV PATH=/app/bin\nRUN npm ci\n",
        ),
        (
            "makefile",
            "CC := clang\nSRC := $(wildcard src/*.c)\n.PHONY: all\nall: app\n\t$(CC) -o $@ $^\n",
        ),
        (
            "nix",
            "{ pkgs, ... }:\nlet name = \"x\"; in pkgs.stdenv.mkDerivation { pname = name; }",
        ),
        (
            "objectivec",
            "#import <Foundation/Foundation.h>\n@interface Store : NSObject\n@end\n",
        ),
        (
            "dart",
            "class Store<T> implements Closeable { Future<T?> load(String id) async => null; }",
        ),
        (
            "scala",
            "object Main extends App { case class Note(id: String); val xs = List(1) }",
        ),
        (
            "groovy",
            "class Store { void add(Note note) { println \"ok: ${note.id}\" } }",
        ),
        (
            "arduino",
            "#include <Arduino.h>\nvoid setup() { pinMode(13, OUTPUT); }\nvoid loop() { }",
        ),
        (
            "glsl",
            "#version 330 core\nuniform vec3 light;\nvoid main() { color = vec4(1.0); }",
        ),
        (
            "tsx",
            "const App = () => <div className=\"x\">{count}</div>;",
        ),
        (
            "xml",
            "<?xml version=\"1.0\"?><root><item id=\"1\">x</item></root>",
        ),
        (
            "scss",
            "$base: 16px;\n.alert { color: $base; &:hover { color: red; } }",
        ),
        ("less", "@base: 16px;\n.alert { color: @base; }"),
        ("plaintext", "one plain run"),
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
    // ── Fenced-code tokenizer: newly covered languages ──────────────────────────────────────

    fn tokens_of(language: &str, text: &str) -> Vec<Token> {
        let tokens = tokenize(Some(language), text);
        let mut cursor = 0;
        for token in &tokens {
            assert_eq!(
                token.range.start, cursor,
                "{language}: {token:?} in {text:?}"
            );
            assert!(
                token.range.end > token.range.start,
                "{language}: empty token"
            );
            cursor = token.range.end;
        }
        assert_eq!(cursor, text.len(), "{language}: tail not covered");
        tokens
    }

    #[test]
    fn picker_tokens_and_highlightjs_aliases_resolve() {
        use Language::*;
        let rows: &[(&str, Language)] = &[
            ("plain text", Bash), // ignored below: only for the shape of the table
            ("bash", Bash),
            ("sh", Bash),
            ("shell", Bash),
            ("zsh", Bash),
            ("console", Bash),
            ("c", C),
            ("h", C),
            ("cpp", Cpp),
            ("c++", Cpp),
            ("cc", Cpp),
            ("hpp", Cpp),
            ("csharp", CSharp),
            ("cs", CSharp),
            ("c#", CSharp),
            ("css", Css),
            ("diff", Diff),
            ("patch", Diff),
            ("docker", Dockerfile),
            ("dockerfile", Dockerfile),
            ("go", Go),
            ("golang", Go),
            ("graphql", Graphql),
            ("gql", Graphql),
            ("html", Html),
            ("xml", Html),
            ("svg", Html),
            ("java", Java),
            ("js", JavaScript),
            ("javascript", JavaScript),
            ("jsx", JavaScript),
            ("mjs", JavaScript),
            ("json", Json),
            ("jsonc", Json),
            ("json5", Json),
            ("kotlin", Kotlin),
            ("kt", Kotlin),
            ("kts", Kotlin),
            ("lua", Lua),
            ("pluto", Lua),
            ("markdown", Markdown),
            ("md", Markdown),
            ("mkd", Markdown),
            ("php", Php),
            ("python", Python),
            ("py", Python),
            ("ruby", Ruby),
            ("rb", Ruby),
            ("rust", Rust),
            ("rs", Rust),
            ("scss", Scss),
            ("sql", Sql),
            ("pgsql", Sql),
            ("swift", Swift),
            ("toml", Toml),
            ("ini", Ini),
            ("ts", TypeScript),
            ("typescript", TypeScript),
            ("tsx", TypeScript),
            ("xml", Html),
            ("yaml", Yaml),
            ("yml", Yaml),
            ("makefile", Makefile),
            ("mk", Makefile),
            ("nix", Nix),
            ("objectivec", ObjectiveC),
            ("objc", ObjectiveC),
            ("dart", Dart),
            ("scala", Scala),
            ("groovy", Groovy),
            ("arduino", Arduino),
            ("ino", Arduino),
            ("glsl", Glsl),
        ];
        for (token, language) in rows {
            if *token == "plain text" {
                continue;
            }
            assert_eq!(
                Language::parse(token),
                Some(*language),
                "token {token:?} should resolve to {language:?}"
            );
        }
        // The picker's empty token, plaintext and unknown fences are one plain run.
        for token in ["", "plaintext", "text", "txt", "nope", "brainfuck"] {
            assert_eq!(Language::parse(token), None, "{token:?}");
            let text = "const x = 1;";
            let tokens = tokenize(Some(token), text);
            assert_eq!(tokens.len(), 1, "{token:?}");
            assert_eq!(tokens[0].kind, TokenKind::Plain);
        }
        // Fence info strings can carry attributes; only the first word names the language.
        assert_eq!(Language::parse("ts title=\"x\""), Some(TypeScript));
        assert_eq!(Language::parse("  rust  "), Some(Rust));
        assert_eq!(Language::parse("RUST"), Some(Rust));
    }

    #[test]
    fn c_family_comments_keywords_types_strings_and_numbers() {
        let text = "#include <stdio.h>\nint main(void) { const char *s = \"hi\\n\"; return 42; }";
        let tokens = tokens_of("c", text);
        assert_eq!(kind_of(&tokens, "main", text), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "int", text), TokenKind::Type);
        assert_eq!(kind_of(&tokens, "return", text), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "\"hi\\n\"", text), TokenKind::String);
        assert_eq!(kind_of(&tokens, "42", text), TokenKind::Number);
        // `#` meta, directive keyword, system header string.
        assert_eq!(kind_of(&tokens, "#", text), TokenKind::Meta);
        assert_eq!(kind_of(&tokens, "include", text), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "<stdio.h>", text), TokenKind::String);

        let cpp = "class Note : public Base { public: explicit Note(int n); };";
        let tokens = tokens_of("cpp", cpp);
        assert_eq!(kind_of(&tokens, "class", cpp), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "Note", cpp), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "int", cpp), TokenKind::Type);

        let csharp = "public sealed class Store<T> : IDisposable { public void Add(T item) { } }";
        let tokens = tokens_of("csharp", csharp);
        assert_eq!(kind_of(&tokens, "Store", csharp), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "IDisposable", csharp), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "void", csharp), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "Add", csharp), TokenKind::Title);

        let java = "public final class Store implements AutoCloseable { @Override public void close() {} }";
        let tokens = tokens_of("java", java);
        assert_eq!(kind_of(&tokens, "class", java), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "Store", java), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "AutoCloseable", java), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "void", java), TokenKind::Type);
        assert_eq!(kind_of(&tokens, "close", java), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "@Override", java), TokenKind::Meta);
    }

    #[test]
    fn escape_continuation_and_block_comments_span_lines() {
        // An escaped newline keeps the string open: the two lines form one string run.
        let text = "let s = \"first \\\nsecond\";";
        let tokens = tokens_of("c", text);
        let string = tokens
            .iter()
            .find(|token| token.kind == TokenKind::String)
            .expect("one string token");
        assert_eq!(&text[string.range.clone()], "\"first \\\nsecond\"");
        // The same holds for C++/Rust/Go/… and for block comments swallowing quotes.
        let comment = "/* a \" b\n c */ let x = 1;";
        let tokens = tokens_of("cpp", comment);
        assert_eq!(tokens[0].kind, TokenKind::Comment);
        assert_eq!(&comment[tokens[0].range.clone()], "/* a \" b\n c */");
        // An unterminated string still consumes to the end and keeps the partition exact.
        let nasty = "let s = \"unterminated\nmore";
        let tokens = tokens_of("javascript", nasty);
        assert_eq!(tokens.last().unwrap().range.end, nasty.len());
        // Kotlin raw strings (`"""…"""`) span lines and keep `${…}` as a substitution.
        let kotlin = "val s = \"\"\"a\n${b}\"\"\"";
        let tokens = tokens_of("kotlin", kotlin);
        assert_eq!(kind_of(&tokens, "${b}", kotlin), TokenKind::Subst);
        // C# verbatim strings keep `""` as an escaped quote and may span lines.
        let csharp = "var s = @\"a\"\"b\nc\";";
        let tokens = tokens_of("csharp", csharp);
        assert_eq!(
            kind_of(&tokens, "@\"a\"\"b\nc\"", csharp),
            TokenKind::String
        );
        // Go raw strings use backticks.
        let go = "s := `raw\n{value}`";
        let tokens = tokens_of("go", go);
        assert_eq!(kind_of(&tokens, "`raw\n{value}`", go), TokenKind::String);
    }

    #[test]
    fn scripting_languages_classify_their_signature_tokens() {
        let swift =
            "struct Note: Codable { let id: UUID; func add(_ note: Note) { let x = \"\\(id)\" } }";
        let tokens = tokens_of("swift", swift);
        assert_eq!(kind_of(&tokens, "struct", swift), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "Note", swift), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "UUID", swift), TokenKind::Type);
        assert_eq!(kind_of(&tokens, "add", swift), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "\"\\(id)\"", swift), TokenKind::String);
        assert_eq!(kind_of(&tokens, "let", swift), TokenKind::Keyword);

        let kotlin = "data class Note(val id: String)\nfun main() { println(\"items: $items\") }";
        let tokens = tokens_of("kotlin", kotlin);
        assert_eq!(kind_of(&tokens, "data", kotlin), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "Note", kotlin), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "String", kotlin), TokenKind::Type);
        assert_eq!(kind_of(&tokens, "main", kotlin), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "$items", kotlin), TokenKind::Variable);

        let php = "<?php\nnamespace Gravity;\nclass App extends Base { public function make(): self { $x = \"v: {$this->id}\"; } }";
        let tokens = tokens_of("php", php);
        assert_eq!(kind_of(&tokens, "<?php", php), TokenKind::Meta);
        assert_eq!(kind_of(&tokens, "namespace", php), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "Gravity", php), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "App", php), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "Base", php), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "$x", php), TokenKind::Variable);
        assert_eq!(kind_of(&tokens, "{$this->id}", php), TokenKind::Subst);

        let ruby =
            "class Loader < Base\n  def initialize(path = nil)\n    @path = :sym # c\n  end\nend";
        let tokens = tokens_of("ruby", ruby);
        assert_eq!(kind_of(&tokens, "class", ruby), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "Loader", ruby), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "def", ruby), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "initialize", ruby), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "@path", ruby), TokenKind::Variable);
        assert_eq!(kind_of(&tokens, ":sym", ruby), TokenKind::Symbol);
        assert_eq!(kind_of(&tokens, "# c", ruby), TokenKind::Comment);
        let alloc = "CONST = 42";
        assert_eq!(
            kind_of(&tokens_of("ruby", alloc), "CONST", alloc),
            TokenKind::Variable
        );

        let lua = "-- note\nfunction Store.new(root) return setmetatable({}, Store) end";
        let tokens = tokens_of("lua", lua);
        assert_eq!(kind_of(&tokens, "function", lua), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "Store.new", lua), TokenKind::Title);
        assert_eq!(kind_of(&tokens, "setmetatable", lua), TokenKind::Builtin);
        assert_eq!(kind_of(&tokens, "-- note", lua), TokenKind::Comment);

        let graphql =
            "type Note { id: ID! }\nquery Q($id: ID!) { note(id: $id) @include(if: true) { id } }";
        let tokens = tokens_of("graphql", graphql);
        assert_eq!(kind_of(&tokens, "type", graphql), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "$id", graphql), TokenKind::Variable);
        assert_eq!(kind_of(&tokens, "id:", graphql), TokenKind::Symbol);
        assert_eq!(kind_of(&tokens, "@include", graphql), TokenKind::Meta);
        assert_eq!(kind_of(&tokens, "true", graphql), TokenKind::Literal);
    }

    #[test]
    fn data_languages_classify_keys_sections_and_values() {
        let yaml =
            "- a\nkey: value\nn: 1.5\non: true\nref: &anchor\ntext: |\n  body\n  more\nnext: x";
        let tokens = tokens_of("yaml", yaml);
        assert_eq!(kind_of(&tokens, "key:", yaml), TokenKind::Attr);
        assert_eq!(kind_of(&tokens, "value", yaml), TokenKind::String);
        assert_eq!(kind_of(&tokens, "1.5", yaml), TokenKind::Number);
        assert_eq!(kind_of(&tokens, "true", yaml), TokenKind::Literal);
        assert_eq!(kind_of(&tokens, "&anchor", yaml), TokenKind::Meta);
        assert_eq!(kind_of(&tokens, "-", yaml), TokenKind::Bullet);
        let block = tokens
            .iter()
            .find(|token| yaml[token.range.clone()].starts_with('|'))
            .expect("block scalar");
        let slice = &yaml[block.range.clone()];
        assert!(
            slice.starts_with('|') && slice.contains("body") && slice.ends_with('\n'),
            "{slice:?}"
        );

        let toml = "# config\ntitle = \"x\"\n[editor]\nsize = 16\n[[notes]]\nid = \"a\"\n";
        let tokens = tokens_of("toml", toml);
        assert_eq!(kind_of(&tokens, "title", toml), TokenKind::Attr);
        assert_eq!(kind_of(&tokens, "\"x\"", toml), TokenKind::String);
        assert_eq!(kind_of(&tokens, "[editor]", toml), TokenKind::Section);
        assert_eq!(kind_of(&tokens, "16", toml), TokenKind::Number);
        assert_eq!(kind_of(&tokens, "[[notes]]", toml), TokenKind::Section);
        assert_eq!(kind_of(&tokens, "# config", toml), TokenKind::Comment);

        let ini = "; config\n[workspace]\nname = demo\nsize = 42\nok = true\n";
        let tokens = tokens_of("ini", ini);
        assert_eq!(kind_of(&tokens, "; config", ini), TokenKind::Comment);
        assert_eq!(kind_of(&tokens, "[workspace]", ini), TokenKind::Section);
        assert_eq!(kind_of(&tokens, "name", ini), TokenKind::Attr);
        assert_eq!(kind_of(&tokens, "42", ini), TokenKind::Number);
        assert_eq!(kind_of(&tokens, "true", ini), TokenKind::Literal);

        let diff =
            "diff --git a/a b/a\nindex 1..2\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-old\n+new\n same\n";
        let tokens = tokens_of("diff", diff);
        assert_eq!(
            kind_of(&tokens, "diff --git a/a b/a", diff),
            TokenKind::Comment
        );
        assert_eq!(kind_of(&tokens, "@@ -1 +1 @@", diff), TokenKind::Meta);
        assert_eq!(kind_of(&tokens, "-old", diff), TokenKind::Deletion);
        assert_eq!(kind_of(&tokens, "+new", diff), TokenKind::Addition);
    }

    #[test]
    fn build_and_config_languages_classify_instructions_targets_and_variables() {
        let docker = "# build\nFROM node:22 AS build\nENV PATH=/app/bin\nRUN npm ci\nCMD [\"node\", \"x.js\"]\n";
        let tokens = tokens_of("dockerfile", docker);
        assert_eq!(kind_of(&tokens, "# build", docker), TokenKind::Comment);
        assert_eq!(kind_of(&tokens, "FROM", docker), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "RUN", docker), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "22", docker), TokenKind::Number);
        assert_eq!(kind_of(&tokens, "\"node\"", docker), TokenKind::String);

        let make =
            "CC := clang\nSRC := $(wildcard src/*.c)\n.PHONY: all\nall: app\n\t$(CC) -o $@ $^\n";
        let tokens = tokens_of("makefile", make);
        assert_eq!(kind_of(&tokens, "$(", make), TokenKind::Variable);
        assert_eq!(kind_of(&tokens, "wildcard", make), TokenKind::Builtin);
        assert_eq!(kind_of(&tokens, ".PHONY", make), TokenKind::MetaKeyword);
        assert_eq!(kind_of(&tokens, ": all", make), TokenKind::Meta);
        assert_eq!(kind_of(&tokens, "all:", make), TokenKind::Section);
        assert_eq!(kind_of(&tokens, "$@", make), TokenKind::Variable);
        assert_eq!(kind_of(&tokens, "$^", make), TokenKind::Variable);

        let nix = "{ pkgs, lib, ... }:\nlet\n  inherit (lib) mkIf;\n  name = \"x\";\nin\npkgs.stdenv.mkDerivation { pname = name; src = ./.; }";
        let tokens = tokens_of("nix", nix);
        assert_eq!(kind_of(&tokens, "let", nix), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "inherit", nix), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "pname", nix), TokenKind::Attr);
        assert_eq!(kind_of(&tokens, "\"x\"", nix), TokenKind::String);
        assert_eq!(kind_of(&tokens, "./.", nix), TokenKind::Symbol);
    }

    #[test]
    fn css_family_uses_the_reference_selector_and_declaration_classes() {
        let css = "@media (min-width: 640px) {\n  .card { color: #ff0000; margin: 4px; --accent: #c08a3e; }\n  #main:hover::before { content: \"x\"; }\n}\n@keyframes pulse { from { opacity: 0 } to { opacity: 1 } }";
        let tokens = tokens_of("css", css);
        assert_eq!(kind_of(&tokens, "@media", css), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "min-width", css), TokenKind::Attribute);
        assert_eq!(kind_of(&tokens, ".card", css), TokenKind::SelectorClass);
        assert_eq!(kind_of(&tokens, "color", css), TokenKind::Attribute);
        assert_eq!(kind_of(&tokens, "#ff0000", css), TokenKind::Number);
        assert_eq!(kind_of(&tokens, "#main", css), TokenKind::SelectorId);
        assert_eq!(kind_of(&tokens, ":hover", css), TokenKind::SelectorPseudo);
        assert_eq!(kind_of(&tokens, "::before", css), TokenKind::SelectorPseudo);
        assert_eq!(kind_of(&tokens, "from", css), TokenKind::SelectorTag);
        let tiny = "a { background: url(x); }";
        assert_eq!(
            kind_of(&tokens_of("css", tiny), "url(", tiny),
            TokenKind::Builtin
        );

        let scss = "$base: 16px;\n@mixin card($p: 1) { padding: $p; }\n.alert { @include card; color: $base; &:hover { color: red; } }";
        let tokens = tokens_of("scss", scss);
        assert_eq!(kind_of(&tokens, "$base", scss), TokenKind::Variable);
        assert_eq!(kind_of(&tokens, "@mixin", scss), TokenKind::Keyword);
        assert_eq!(kind_of(&tokens, "padding", scss), TokenKind::Attribute);
        assert_eq!(kind_of(&tokens, ".alert", scss), TokenKind::SelectorClass);
        let scss_comment = "// x";
        let comment = tokens_of("scss", scss_comment);
        assert_eq!(comment[0].kind, TokenKind::Comment);
        assert_eq!(&scss_comment[comment[0].range.clone()], scss_comment);

        let less = "@base: 16px;\n.alert { color: @base; }";
        let tokens = tokens_of("less", less);
        assert_eq!(kind_of(&tokens, "@base", less), TokenKind::Variable);
        assert_eq!(kind_of(&tokens, ":", less), TokenKind::Punctuation);
    }

    #[test]
    fn preview_and_editor_map_the_inherited_classes_to_their_parents() {
        // `hljs-meta-keyword` and `hljs-doctag` only appear nested inside meta/comment spans in the
        // reference DOM; the flat run model paints them with the parent's ink.
        let tokens = tokens_of("php", "<?php\n/* @var array */\n$x = 1;");
        assert_eq!(
            kind_of(&tokens, "@var", "<?php\n/* @var array */\n$x = 1;"),
            TokenKind::Doctag
        );
        let doc = tokens
            .iter()
            .find(|token| token.kind == TokenKind::Doctag)
            .unwrap();
        let slice = "<?php\n/* @var array */\n$x = 1;";
        let runs = code_runs(Some("php"), slice, &light());
        let run = runs
            .iter()
            .find(|run| run.range == doc.range)
            .expect("doctag run");
        assert_eq!(hex_of(run.color), "#888888");
        assert!(run.bold);

        // Rust macro invocations are `hljs-built_in` (green in the preview, the builtin group in
        // the editor).
        let rust = "println!(\"x\");";
        let tokens = tokens_of("rust", rust);
        let macro_token = &tokens[0];
        assert_eq!(macro_token.kind, TokenKind::Macro);
        let preview = code_runs(Some("rust"), rust, &light());
        assert_eq!(hex_of(preview[0].color), "#397300");
        let editor = block_editor_code_runs(Some("rust"), rust, light().text_1, light().text_1);
        assert_eq!(hex_of(editor[0].color), "#397300");

        // Every newly-supported language keeps runs exactly covering the text in both palettes.
        let text = "weird \\ \"bytes\" \u{1F600} \n  trailing";
        for language in [
            "c",
            "cpp",
            "csharp",
            "java",
            "kotlin",
            "swift",
            "go",
            "php",
            "ruby",
            "lua",
            "graphql",
            "yaml",
            "toml",
            "ini",
            "diff",
            "dockerfile",
            "makefile",
            "nix",
            "scss",
            "less",
            "objectivec",
            "dart",
            "scala",
            "groovy",
            "arduino",
            "glsl",
            "tsx",
            "xml",
            "plaintext",
            "unknown",
        ] {
            assert_exact_partition(&code_runs(Some(language), text, &light()), text);
            assert_exact_partition(&code_runs(Some(language), text, &dark()), text);
            assert_exact_partition(
                &block_editor_code_runs(Some(language), text, light().text_1, light().text_1),
                text,
            );
            tokens_of(language, text);
        }
    }
    #[test]
    fn large_fences_tokenize_in_linear_time() {
        // The reference caps code-block highlighting at 100k characters; every new scanner has to
        // stay far inside a frame there. The generous bound keeps the test about asymptotics (a
        // regex engine or an accidental re-scan would blow it) rather than micro-timing.
        let units: &[(&str, &str)] = &[
            (
                "yaml",
                "key: value\nlist:\n  - one\n  - two\nn: 1.5\nflag: true\n# comment\n",
            ),
            (
                "scss",
                "$base: 16px;\n.a { color: $base; &:hover { color: red; } }\n",
            ),
            ("toml", "[table]\nkey = \"value\"\nn = 42\nflag = false\n"),
            (
                "dockerfile",
                "FROM rust:1.83 AS build\nRUN cargo build\nEXPOSE 8080\n",
            ),
            ("makefile", "CC := clang\napp: $(SRC)\n\t$(CC) -o $@ $^\n"),
            (
                "c",
                "int main(void) { /* block */ char *s = \"x\\\\\"y\"; return 0; }\n",
            ),
            (
                "php",
                "<?php\nclass A { /** @var int */ public function f(): void { $x = 1; } }\n",
            ),
            (
                "ruby",
                "class A\n  def f(x)\n    @a = :sym # note\n  end\nend\n",
            ),
            (
                "kotlin",
                "fun main() { val items = listOf(1, 2); println(\"items: $items\") }\n",
            ),
            (
                "swift",
                "struct A { func f(_ x: Int) { let y = \"\\(x)\" } }\n",
            ),
            (
                "go",
                "func main() { ch := make(chan int, 1); go func() { ch <- 1 }() }\n",
            ),
            (
                "graphql",
                "query Q($id: ID!) { note(id: $id) { id title } }\n",
            ),
            ("diff", "@@ -1 +1 @@\n-old\n+new\n same\n"),
            ("ini", "[a]\nkey = value\nn = 1\n"),
            (
                "nix",
                "let x = \"a\"; in pkgs.stdenv.mkDerivation { pname = x; }\n",
            ),
        ];
        for (language, unit) in units {
            let target = 100_000usize;
            let text = unit.repeat(target / unit.len() + 1);
            let text = &text[..target.min(text.len())];
            let started = std::time::Instant::now();
            let tokens = tokenize(Some(language), text);
            let elapsed = started.elapsed();
            let mut cursor = 0;
            for token in &tokens {
                assert_eq!(token.range.start, cursor, "{language}");
                cursor = token.range.end;
            }
            assert_eq!(cursor, text.len(), "{language}");
            assert!(
                elapsed < std::time::Duration::from_millis(750),
                "{language}: {elapsed:?} for {} chars",
                text.len()
            );
        }
    }
}

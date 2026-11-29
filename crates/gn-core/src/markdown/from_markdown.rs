//! Markdown → `Block[]`. The read half of the on-disk format; `to_markdown` is its inverse.
//! Port of `src/markdown/fromMarkdown.ts`.
//!
//! This is a deliberately small, line-oriented parser rather than a CommonMark implementation: it
//! has to recognise exactly what `to_markdown` writes (so a note round-trips byte-for-byte) and
//! degrade sensibly on everything else a hand-written or Obsidian-authored file might contain.
//!
//! Known gaps vs. full CommonMark, all of which land as plain paragraphs: setext headings, indented
//! (non-fenced) code blocks, reference links, and HTML blocks other than `<details>`.

use std::sync::LazyLock;

use regex::Regex;

use super::color::{can_carry_color, lift_block_color};
use super::inline::inline_markdown_to_html;
use super::to_markdown::{HEADING_ANCHOR, render_table_lines};
use super::{js_len, js_trim, js_trim_end, js_trim_start};
use crate::block_model::{
    Block, BlockType, ColumnAlign, ImageData, MAX_BLOCK_DEPTH, TableData, Yfm, YfmKind, new_block,
    new_table_data, uid, widest_row,
};

/// How an intentionally blank row reaches disk — see `blocks_to_markdown`.
const NBSP_ROW: &str = "&nbsp;";

/// Nesting is written two spaces per level; four-space files are normalised by the depth clamp.
const SPACES_PER_LEVEL: i32 = 2;

#[derive(Clone, Debug)]
struct Line {
    indent: i32,
    /// The exact leading-whitespace RUN, not just its width — a tab is one column but not one space.
    lead: String,
    text: String,
    /// `text` with trailing whitespace intact, for code blocks (where it is content).
    raw_text: String,
    blank: bool,
}

/// The block still accepting continuation lines, with the column its content starts at.
#[derive(Clone, Copy, Debug)]
struct OpenBlock {
    index: usize,
    content_indent: i32,
}

fn scan_lines(markdown: &str) -> Vec<Line> {
    // `\r\n?` → `\n`: normalise CRLF and lone CR before splitting.
    let mut normalised = String::with_capacity(markdown.len());
    let mut chars = markdown.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            normalised.push('\n');
        } else {
            normalised.push(ch);
        }
    }
    normalised
        .split('\n')
        .map(|raw| {
            let text = js_trim_start(raw);
            let lead = &raw[..raw.len() - text.len()];
            let raw_text = text.to_string();
            let blank = js_trim(&raw_text).is_empty();
            Line {
                indent: js_len(lead) as i32,
                lead: lead.to_string(),
                text: js_trim_end(text).to_string(),
                raw_text,
                blank,
            }
        })
        .collect()
}

/// Parse Markdown into blocks. An empty note still yields the one empty paragraph the editor needs.
pub fn markdown_to_blocks(markdown: &str) -> Vec<Block> {
    let lines = scan_lines(markdown);
    let blocks = parse_lines(&lines, 0);
    if blocks.is_empty() {
        vec![new_block(BlockType::Text, "")]
    } else {
        blocks
    }
}

/// A fresh, empty document — what an empty note opens with.
pub fn empty_document() -> Vec<Block> {
    vec![new_block(BlockType::Text, "")]
}

/// Parse a run of lines into blocks at `base_depth`.
///
/// `previous` tracking is what distinguishes a *continuation* line (no blank line since the last
/// block — a soft break inside it) from a new indented block (blank line first), which is the same
/// distinction CommonMark draws.
fn parse_lines(lines: &[Line], base_depth: i32) -> Vec<Block> {
    if lines.is_empty() {
        return Vec::new();
    }
    RangeParser::new(lines, base_depth).run()
}

struct RangeParser<'a> {
    lines: &'a [Line],
    base_depth: i32,
    blocks: Vec<Block>,
    // Null after a blank line, which is what ends a block's run of continuation lines.
    open: Option<OpenBlock>,
    max_depth: i32,
    /// Blank lines seen since the last block was pushed. The FIRST block has no predecessor, so its
    /// leading blanks are the document's own and are dropped by the trim.
    blanks_since_push: usize,
}

impl<'a> RangeParser<'a> {
    fn new(lines: &'a [Line], base_depth: i32) -> Self {
        Self {
            lines,
            base_depth,
            blocks: Vec::new(),
            open: None,
            max_depth: base_depth,
            blanks_since_push: 0,
        }
    }

    fn depth_of(&self, indent: i32) -> i32 {
        // The FIRST block of a range sits at the base depth whatever its indent: it has nothing to
        // nest under, the editor refuses to indent it, and the writer trims the document's leading
        // whitespace anyway — so reading an indent here produced a depth that could never be written
        // back, and the document could not settle.
        if self.blocks.is_empty() {
            return self.base_depth;
        }
        // Clamp to one level deeper than what precedes it, so a four-space-indented foreign file
        // nests one level rather than two.
        let raw = self.base_depth + indent / SPACES_PER_LEVEL;
        raw.min(self.max_depth + 1).max(self.base_depth)
    }

    /// Push a block and make it the open continuation target.
    fn push(&mut self, mut block: Block, content_indent: i32) {
        if !self.blocks.is_empty() {
            block.blank_before = Some(self.blanks_since_push);
        }
        self.blanks_since_push = 0;
        self.max_depth = block.depth_or_zero();
        self.blocks.push(block);
        self.open = Some(OpenBlock {
            index: self.blocks.len() - 1,
            content_indent,
        });
    }

    fn push_children(&mut self, children: Vec<Block>, fallback_depth: i32) {
        let deepest = children
            .iter()
            .map(Block::depth_or_zero)
            .max()
            .unwrap_or(fallback_depth);
        self.max_depth = self.max_depth.max(deepest);
        self.blocks.extend(children);
        self.open = None;
    }

    fn run(mut self) -> Vec<Block> {
        let mut index = 0usize;
        while index < self.lines.len() {
            let line = &self.lines[index];
            if line.blank {
                self.open = None;
                self.blanks_since_push += 1;
                index += 1;
                continue;
            }
            let depth = self.depth_of(line.indent);

            // ---- YFM containers (`{% note … %}` / `{% cut … %}`) ---------------------------------
            if let Some(yfm) = YfmOpen::parse(&line.text) {
                let yfm_end = find_yfm_end(self.lines, index, yfm.kind);
                if let Some(yfm_end) = yfm_end {
                    let mut block = new_block(
                        if yfm.kind == YfmKind::Cut {
                            BlockType::Toggle
                        } else {
                            BlockType::Callout
                        },
                        &inline_markdown_to_html(yfm.title.unwrap_or("")),
                    );
                    block.depth = Some(depth);
                    if yfm.kind == YfmKind::Cut {
                        block.collapsed = Some(true);
                    } else {
                        block.callout_kind = Some(yfm.kind_name.to_string());
                    }
                    let mut from = index + 1;
                    let mut to = yfm_end;
                    while from < to && self.lines[from].blank {
                        from += 1;
                    }
                    while to > from && self.lines[to - 1].blank {
                        to -= 1;
                    }
                    block.yfm = Some(Yfm {
                        kind: yfm.kind,
                        quoted_title: yfm.title.is_some(),
                        blank_before_body: from - index - 1,
                        blank_after_body: yfm_end - to,
                    });
                    let content_indent = line.indent;
                    self.push(block, content_indent);
                    self.open = None;
                    let adjusted: Vec<Line> = self.lines[from..to]
                        .iter()
                        .map(|child| Line {
                            indent: (child.indent - line.indent).max(0),
                            ..child.clone()
                        })
                        .collect();
                    let children = parse_lines(&adjusted, depth + 1);
                    self.push_children(children, depth);
                    index = yfm_end + 1;
                    continue;
                }
            }

            // ---- fenced code -------------------------------------------------------------------
            if let Some((fence, info)) = fence_opening(&line.text) {
                let mut body: Vec<String> = Vec::new();
                let mut end = index + 1;
                while end < self.lines.len() {
                    let raw = &self.lines[end];
                    if !raw.blank && raw.text.starts_with(&fence) {
                        break;
                    }
                    // Re-indent relative to the fence by stripping its exact leading run, not by
                    // counting columns: measuring the indent in characters turned every tab into a
                    // single space. Trailing whitespace is content here, so this reads `raw_text`.
                    body.push(if raw.blank {
                        String::new()
                    } else {
                        format!("{}{}", dedent(&raw.lead, &line.lead), raw.raw_text)
                    });
                    end += 1;
                }
                let mut block = new_block(BlockType::Code, &escape_text(&body.join("\n")));
                let info = js_trim(info);
                if !info.is_empty() {
                    block.language = Some(info.to_string());
                }
                if fence.starts_with('~') {
                    block.fence = Some('~');
                }
                block.depth = Some(depth);
                let content_indent = line.indent;
                self.push(block, content_indent);
                self.open = None;
                index = end + 1;
                continue;
            }

            // ---- <details> toggle --------------------------------------------------------------
            if let Some(details) = DetailsOpen::parse(&line.text) {
                if let Some(end) = find_details_end(self.lines, index) {
                    let inner = &self.lines[index + 1..end];
                    let summary_at = inner
                        .iter()
                        .position(|candidate| SUMMARY_OPEN.is_match(&candidate.text));
                    let summary = match summary_at {
                        None => String::new(),
                        Some(at) => SUMMARY_TEXT
                            .captures(&inner[at].text)
                            .and_then(|captures| captures.get(1))
                            .map(|found| found.as_str().to_string())
                            .unwrap_or_default(),
                    };
                    let mut block = new_block(
                        BlockType::Toggle,
                        &inline_markdown_to_html(js_trim(&summary)),
                    );
                    block.depth = Some(depth);
                    block.collapsed = Some(!details.open);
                    let content_indent = line.indent;
                    self.push(block, content_indent);
                    self.open = None;
                    // DEDENT the body by the toggle's own indent before reading it.
                    let raw_body = &inner[summary_at.map(|at| at + 1).unwrap_or(0)..];
                    // Dedent by what the body ACTUALLY shares, never by more.
                    let shared = raw_body
                        .iter()
                        .filter(|child| !child.blank)
                        .map(|child| child.indent)
                        .fold(line.indent, i32::min);
                    let body: Vec<Line> = raw_body
                        .iter()
                        .map(|child| {
                            if child.blank {
                                child.clone()
                            } else {
                                Line {
                                    indent: child.indent - shared,
                                    ..child.clone()
                                }
                            }
                        })
                        .collect();
                    let children = parse_lines(&body, depth + 1);
                    self.push_children(children, depth);
                    index = end + 1;
                    continue;
                }
            }

            // ---- table -------------------------------------------------------------------------
            if line.text.starts_with('|')
                && is_separator_row(
                    self.lines
                        .get(index + 1)
                        .map(|next| next.text.as_str())
                        .unwrap_or(""),
                )
            {
                let mut end = index + 2;
                while end < self.lines.len()
                    && !self.lines[end].blank
                    && self.lines[end].text.starts_with('|')
                {
                    end += 1;
                }
                let mut block = new_block(BlockType::Table, "");
                block.depth = Some(depth);
                let rows: Vec<String> = self.lines[index..end]
                    .iter()
                    .map(|row| row.text.clone())
                    .collect();
                block.table = Some(parse_table(&rows));
                let content_indent = line.indent;
                self.push(block, content_indent);
                self.open = None;
                index = end;
                continue;
            }

            // ---- divider -----------------------------------------------------------------------
            if DIVIDER.is_match(&line.text) {
                let mut block = new_block(BlockType::Divider, "");
                block.depth = Some(depth);
                let content_indent = line.indent;
                self.push(block, content_indent);
                self.open = None;
                index += 1;
                continue;
            }

            // ---- standalone image --------------------------------------------------------------
            if let Some(image) = parse_image_line(&line.text) {
                let mut block = new_block(BlockType::Image, "");
                block.depth = Some(depth);
                block.image = Some(image);
                let content_indent = line.indent;
                self.push(block, content_indent);
                self.open = None;
                index += 1;
                continue;
            }

            // ---- block quote / callout ---------------------------------------------------------
            if line.text.starts_with('>') {
                let mut end = index;
                let mut body: Vec<String> = Vec::new();
                while end < self.lines.len() && self.lines[end].text.starts_with('>') {
                    body.push(strip_quote_marker(&self.lines[end].text));
                    end += 1;
                }
                // Obsidian's custom callouts allow digits and hyphens.
                let callout =
                    body.first()
                        .and_then(|first| CALLOUT.captures(first))
                        .map(|captures| {
                            (
                                captures.get(1).map(|found| found.as_str().to_string()),
                                captures.get(2).map(|found| found.as_str().to_string()),
                                captures.get(0).map(|found| found.len()).unwrap_or(0),
                            )
                        });
                if let Some((_, _, length)) = &callout {
                    if let Some(first) = body.first_mut() {
                        *first = first[*length..].to_string();
                    }
                }
                let mut block = new_block(
                    if callout.is_some() {
                        BlockType::Callout
                    } else {
                        BlockType::Quote
                    },
                    &inline_markdown_to_html(&body.join("\n")),
                );
                if let Some((kind, fold, _)) = callout {
                    block.callout_kind = kind;
                    if let Some(fold) = fold {
                        block.callout_fold = fold.chars().next();
                    }
                }
                block.depth = Some(depth);
                let content_indent = line.indent;
                self.push(block, content_indent);
                self.open = None;
                index = end;
                continue;
            }

            // ---- heading -----------------------------------------------------------------------
            if let Some(captures) = HEADING.captures(&line.text) {
                let level = captures.get(1).map(|found| found.len()).unwrap_or(1);
                let rest = &line.text[level..];
                let anchor = HEADING_ANCHOR.find(rest);
                let title = match &anchor {
                    Some(found) => js_trim_start(&rest[..found.start()]),
                    None => captures.get(2).map(|found| found.as_str()).unwrap_or(""),
                };
                let block_type = heading_type(level);
                let mut block = new_block(block_type, &inline_markdown_to_html(title));
                if let Some(anchor) = anchor {
                    block.heading_anchor = Some(anchor.as_str().to_string());
                }
                block.depth = Some(depth);
                let content_indent = line.indent + level as i32 + 1;
                self.push(block, content_indent);
                index += 1;
                continue;
            }

            // ---- list items --------------------------------------------------------------------
            if let Some(captures) = LIST_ITEM.captures(&line.text) {
                let marker = captures.get(1).map(|found| found.as_str()).unwrap_or("-");
                let rest = captures.get(2).map(|found| found.as_str()).unwrap_or("");
                let todo = TODO_ITEM.captures(rest);
                let block_type = if todo.is_some() {
                    BlockType::Todo
                } else if marker.starts_with(|ch: char| ch.is_ascii_digit()) {
                    BlockType::Numbered
                } else {
                    BlockType::Bulleted
                };
                let content = match &todo {
                    Some(todo) => todo.get(2).map(|found| found.as_str()).unwrap_or(""),
                    None => rest,
                };
                let mut block = new_block(block_type, &inline_markdown_to_html(content));
                block.depth = Some(depth);
                if let Some(todo) = &todo {
                    block.checked = Some(
                        todo.get(1)
                            .map(|found| found.as_str().eq_ignore_ascii_case("x"))
                            .unwrap_or(false),
                    );
                }
                if block_type == BlockType::Numbered {
                    // Only on the first item of a run — the rest simply count on from it.
                    let continues = self.blocks.last().is_some_and(|above| {
                        above.block_type == BlockType::Numbered && above.depth_or_zero() == depth
                    });
                    if !continues {
                        block.list_start = marker
                            .chars()
                            .take_while(|ch| ch.is_ascii_digit())
                            .collect::<String>()
                            .parse::<i64>()
                            .ok();
                    }
                }
                let content_indent =
                    line.indent + js_len(marker) as i32 + 1 + if todo.is_some() { 4 } else { 0 };
                self.push(block, content_indent);
                index += 1;
                continue;
            }

            // ---- a deliberate blank row --------------------------------------------------------
            // The counterpart of the writer's rule: a line that is exactly `&nbsp;` is the spelling
            // this app uses for an empty paragraph. Read as text it showed six literal characters.
            if line.text == NBSP_ROW {
                let mut block = new_block(BlockType::Text, "");
                block.depth = Some(depth);
                let content_indent = line.indent;
                self.push(block, content_indent);
                self.open = None;
                index += 1;
                continue;
            }

            // ---- paragraph, or a continuation of the block above -------------------------------
            if let Some(open) = self.open {
                if line.indent >= open.content_indent
                    && self
                        .blocks
                        .get(open.index)
                        .is_some_and(|block| is_editable_block(block.block_type))
                {
                    if let Some(block) = self.blocks.get_mut(open.index) {
                        block.html.push_str("<br>");
                        block.html.push_str(&inline_markdown_to_html(&line.text));
                    }
                    index += 1;
                    continue;
                }
            }
            let mut block = new_block(BlockType::Text, &inline_markdown_to_html(&line.text));
            block.depth = Some(depth);
            let content_indent = line.indent;
            self.push(block, content_indent);
            index += 1;
        }

        // After the walk, not during it: a paragraph the file wrapped across several lines is only
        // whole once the last continuation has been appended, and a colour covering it can only be
        // recognised then.
        for block in &mut self.blocks {
            if !can_carry_color(block.block_type) {
                continue;
            }
            if let Some((html, color)) = lift_block_color(&block.html) {
                block.html = html;
                block.color = Some(color);
            }
        }
        self.blocks
    }
}

fn is_editable_block(block_type: BlockType) -> bool {
    !matches!(
        block_type,
        BlockType::Divider | BlockType::Table | BlockType::Image
    )
}

fn heading_type(level: usize) -> BlockType {
    match level {
        1 => BlockType::Heading1,
        2 => BlockType::Heading2,
        3 => BlockType::Heading3,
        4 => BlockType::Heading4,
        5 => BlockType::Heading5,
        _ => BlockType::Heading6,
    }
}

/// A parsed YFM opening line.
struct YfmOpen<'a> {
    kind: YfmKind,
    /// The kind word for notes (`info`, `warning`, …); `""` for a cut.
    kind_name: &'a str,
    /// The quoted title, including the empty string for `""`; `None` when unquoted.
    title: Option<&'a str>,
}

static YFM_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^\{% (note (info|tip|warning|alert)|cut)(?: "([^\n]*)")? %\}$"#)
        .expect("yfm open pattern")
});
static YFM_NESTED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\{% (note|cut)(?:\s| %\})").expect("yfm nested pattern"));
static YFM_CLOSE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\{% end(note|cut) %\}$").expect("yfm close pattern"));

impl<'a> YfmOpen<'a> {
    fn parse(text: &'a str) -> Option<YfmOpen<'a>> {
        let captures = YFM_OPEN.captures(text)?;
        let whole = captures.get(1)?.as_str();
        if whole == "cut" {
            Some(YfmOpen {
                kind: YfmKind::Cut,
                kind_name: "",
                title: captures.get(3).map(|found| found.as_str()),
            })
        } else {
            Some(YfmOpen {
                kind: YfmKind::Note,
                kind_name: captures
                    .get(2)
                    .map(|found| found.as_str())
                    .unwrap_or("info"),
                title: captures.get(3).map(|found| found.as_str()),
            })
        }
    }
}

fn find_yfm_end(lines: &[Line], start: usize, kind: YfmKind) -> Option<usize> {
    let mut stack = vec![kind];
    let mut fence: Option<String> = None;
    for (offset, line) in lines.iter().enumerate().skip(start + 1) {
        let text = &line.text;
        if let Some(active) = &fence {
            if is_fence_closing(text, active) {
                fence = None;
            }
            continue;
        }
        if let Some((opening, _)) = fence_opening(text) {
            fence = Some(opening);
            continue;
        }
        if let Some(opening) = YFM_NESTED.captures(text) {
            stack.push(if &opening[1] == "cut" {
                YfmKind::Cut
            } else {
                YfmKind::Note
            });
        }
        let Some(closing) = YFM_CLOSE.captures(text) else {
            continue;
        };
        let expected = if &closing[1] == "cut" {
            YfmKind::Cut
        } else {
            YfmKind::Note
        };
        if stack.pop() != Some(expected) {
            return None;
        }
        if stack.is_empty() {
            return Some(offset);
        }
    }
    None
}

/// Whether `text` closes a fence opened with `fence`: same character, at least as long, then
/// whitespace only.
fn is_fence_closing(text: &str, fence: &str) -> bool {
    let Some(ch) = fence.chars().next() else {
        return false;
    };
    let mut run = 0;
    while text.chars().nth(run) == Some(ch) {
        run += 1;
    }
    run >= fence.chars().count() && text.chars().skip(run).all(super::is_js_whitespace)
}

struct DetailsOpen {
    open: bool,
}

static DETAILS_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^<details(\s+open)?\s*>$").expect("details open pattern"));
static DETAILS_ANY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^<details(\s|>)").expect("details any pattern"));
static DETAILS_CLOSE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^</details>$").expect("details close pattern"));
static SUMMARY_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<summary>").expect("summary open pattern"));
static SUMMARY_TEXT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<summary>(.*?)</summary>").expect("summary text pattern"));

impl DetailsOpen {
    fn parse(text: &str) -> Option<DetailsOpen> {
        let captures = DETAILS_OPEN.captures(text)?;
        Some(DetailsOpen {
            open: captures.get(1).is_some(),
        })
    }
}

/// Index of the `</details>` closing the one opened at `start`, or `None` when there is none.
///
/// Reporting the last line for an unclosed tag DELETED content: the caller slices the body and
/// resumes after the end, so the final line would fall into neither the toggle nor the document. A
/// note that merely mentions `<details>` on its own line — an HTML snippet, a pasted README — lost
/// its last paragraph. With `None` the caller declines the toggle and lets the line degrade to a
/// paragraph, which keeps every byte.
fn find_details_end(lines: &[Line], start: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (offset, line) in lines.iter().enumerate().skip(start) {
        if DETAILS_ANY.is_match(&line.text) {
            depth += 1;
        }
        if DETAILS_CLOSE.is_match(&line.text) {
            depth -= 1;
            if depth == 0 {
                return Some(offset);
            }
        }
    }
    None
}

static FENCE_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(`{3,}|~{3,})(.*)$").expect("fence pattern"));

/// A code fence's opening line. A backtick fence's info string cannot hold a backtick (CommonMark),
/// so a line starting ```` ```` ```json ```` ```` is prose with inline code, not a fence.
pub fn fence_opening<'a>(text: &'a str) -> Option<(String, &'a str)> {
    let captures = FENCE_OPEN.captures(text)?;
    let marker = captures.get(1)?.as_str();
    let info = captures.get(2)?.as_str();
    if marker.starts_with('`') && info.contains('`') {
        return None;
    }
    Some((marker.to_string(), info))
}

/// Strip the enclosing fence's leading-whitespace run from a body line's own run.
fn dedent<'a>(lead: &'a str, fence_lead: &str) -> &'a str {
    match lead.strip_prefix(fence_lead) {
        Some(rest) => rest,
        None => lead,
    }
}

static PIPED_SEPARATOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?$").expect("piped separator pattern")
});
static BARE_SEPARATOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^:?-{2,}:?$").expect("bare separator pattern"));

/// A GFM delimiter row. ONE dash is enough where the row has pipes — `|-|-|` is legal GFM and common
/// in hand-written notes. Without pipes two are still required: a lone `-` on a line is an empty list
/// item, not a table.
fn is_separator_row(text: &str) -> bool {
    let trimmed = js_trim(text);
    if trimmed.contains('|') {
        PIPED_SEPARATOR.is_match(trimmed)
    } else {
        BARE_SEPARATOR.is_match(trimmed)
    }
}

/// Split one `| a | b |` row, honouring `\|` escapes.
fn split_row(row: &str) -> Vec<String> {
    let trimmed = js_trim(row);
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = trimmed.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'|') {
            current.push('|');
            chars.next();
            continue;
        }
        if ch == '|' {
            cells.push(js_trim(&current).to_string());
            current.clear();
            continue;
        }
        current.push(ch);
    }
    cells.push(js_trim(&current).to_string());
    cells
}

struct WrittenLayout {
    widths: Option<Vec<usize>>,
    pad: usize,
}

/// The per-column widths a table was WRITTEN at, or `None` when its rows disagree (so it was never
/// column-aligned to begin with). Measured on the raw text between the pipes, minus the one space of
/// padding either side that the aligned style always carries.
fn written_layout(rows: &[String]) -> Option<WrittenLayout> {
    let mut pad: Option<usize> = None;
    let mut widths: Option<Vec<usize>> = None;
    let mut aligned = true;
    for row in rows {
        let trimmed = js_trim(row);
        let body = trimmed.strip_prefix('|').unwrap_or(trimmed);
        let body = body.strip_suffix('|').unwrap_or(body);
        let cells: Vec<&str> = body.split('|').collect();
        // `| a | b |` pads every cell by one space; `|a|b|` pads none. A table that mixes the two is
        // hand-irregular — no layout to reproduce, so it round-trips in the default style.
        let row_pad = if cells.iter().all(|cell| cell_is_padded(cell)) {
            1
        } else if cells.iter().all(|cell| !cell_has_edge_space(cell)) {
            0
        } else {
            return None;
        };
        match pad {
            None => pad = Some(row_pad),
            Some(existing) if existing != row_pad => return None,
            _ => {}
        }
        // Widths are a SEPARATE question from padding: only a column-aligned table writes every row
        // at the same widths. An ordinary `| a | b |` table does not.
        let measured: Vec<usize> = cells
            .iter()
            .map(|cell| js_len(cell).saturating_sub(2 * row_pad))
            .collect();
        match widths.as_mut() {
            None => widths = Some(measured),
            Some(existing) => {
                if existing.len() != measured.len()
                    || existing
                        .iter()
                        .zip(&measured)
                        .any(|(left, right)| left != right)
                {
                    aligned = false;
                }
            }
        }
    }
    let pad = pad?;
    if aligned {
        Some(WrittenLayout { widths, pad })
    } else {
        Some(WrittenLayout { widths: None, pad })
    }
}

/// `^ .* $` — a cell that opens and ends with the padding space.
fn cell_is_padded(cell: &str) -> bool {
    cell.len() >= 2 && cell.starts_with(' ') && cell.ends_with(' ')
}

/// `^ | $` — a cell with an edge space.
fn cell_has_edge_space(cell: &str) -> bool {
    cell.starts_with(' ') || cell.ends_with(' ')
}

/// `:---` / `:--:` / `---:` in the separator row; anything else is the default (no marker).
fn column_align(cell: &str) -> Option<ColumnAlign> {
    let left = cell.starts_with(':');
    let right = cell.ends_with(':');
    if left && right {
        Some(ColumnAlign::Center)
    } else if right {
        Some(ColumnAlign::Right)
    } else if left {
        Some(ColumnAlign::Left)
    } else {
        None
    }
}

fn parse_table(rows: &[String]) -> TableData {
    let header = split_row(rows.first().map(String::as_str).unwrap_or(""));
    let body: Vec<Vec<String>> = rows.iter().skip(2).map(|row| split_row(row)).collect();
    let columns = header.len().max(widest_row(&body)).max(1);
    let pad_row = |row: &[String]| -> Vec<String> {
        (0..columns)
            .map(|column| {
                inline_markdown_to_html(row.get(column).map(String::as_str).unwrap_or(""))
            })
            .collect()
    };
    // An all-empty header row is how a headerless table is written (GFM demands *some* header), and
    // an all-`&nbsp;` one is how the writer spells a real header row that is empty.
    let empty_header = !header.is_empty() && header.iter().all(|cell| cell == NBSP_ROW);
    let header_row = empty_header || header.iter().any(|cell| !cell.is_empty());
    let head: Vec<String> = if empty_header {
        header.iter().map(|_| String::new()).collect()
    } else {
        header.clone()
    };
    let mut cells: Vec<Vec<String>> = Vec::new();
    if header_row {
        cells.push(pad_row(&head));
    }
    for row in &body {
        cells.push(pad_row(row));
    }
    let align: Vec<Option<ColumnAlign>> = split_row(rows.get(1).map(String::as_str).unwrap_or(""))
        .iter()
        .map(|cell| column_align(cell))
        .collect();
    let mut table = TableData {
        cells: if cells.is_empty() {
            vec![vec![String::new(); columns]]
        } else {
            cells
        },
        header_row: Some(header_row),
        header_column: None,
        align: if align.iter().any(Option::is_some) {
            Some(align)
        } else {
            None
        },
        widths: None,
        pad: None,
    };
    // Column-aligned style? Every row has to be written at the SAME widths for that to be true;
    // anything else is hand-irregular and round-trips compact. Verified against the serializer at the
    // end, so the flag can never claim a rendering it doesn't actually produce.
    if let Some(layout) = written_layout(rows) {
        table.widths = layout.widths;
        table.pad = Some(layout.pad);
        if render_table_lines(&table).join("\n") != rows.join("\n") {
            table.widths = None;
            table.pad = None;
        }
    }
    table
}

/// Code-block text is stored as escaped HTML, like every other block's content.
fn escape_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Remove the leading `>` and at most one whitespace character after it.
fn strip_quote_marker(text: &str) -> String {
    let rest = match text.strip_prefix('>') {
        Some(rest) => rest,
        None => text,
    };
    let mut chars = rest.chars();
    match chars.next() {
        Some(ch) if super::is_js_whitespace(ch) => chars.as_str().to_string(),
        _ => rest.to_string(),
    }
}

static CALLOUT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[!([A-Za-z0-9_-]+)\]([-+]?)\s*").expect("callout pattern"));
static HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(#{1,6})(?:\s+(.*))?$").expect("heading pattern"));
static LIST_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([-*+]|\d+[.)])(?:\s+(.*))?$").expect("list item pattern"));
static TODO_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[( |x|X)\](?:\s+(.*))?$").expect("todo pattern"));
static DIVIDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(-{3,}|\*{3,}|_{3,})$").expect("divider pattern"));
static IMAGE_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^!\[([^\]]*)\]\(\s*(?:<([^>]*)>|(\S+?))(?:\s+=(\d*)x(\d*))?\s*\)$")
        .expect("image pattern")
});

/// A standalone image line, with the optional YFM ` =WxH` size suffix.
fn parse_image_line(text: &str) -> Option<ImageData> {
    let captures = IMAGE_LINE.captures(text)?;
    // A degenerate ` =x` carries no size, so accepting it would drop the suffix on the way back out —
    // i.e. rewrite the line. Refuse the match instead: the note then fails the round-trip guard and
    // opens as source, which is the correct outcome for markup we can't reproduce.
    let empty_suffix = captures
        .get(4)
        .is_some_and(|found| found.as_str().is_empty())
        && captures
            .get(5)
            .is_some_and(|found| found.as_str().is_empty());
    if empty_suffix {
        return None;
    }
    let src = captures
        .get(2)
        .or_else(|| captures.get(3))
        .map(|found| found.as_str())
        .unwrap_or("");
    let alt = captures
        .get(1)
        .map(|found| found.as_str())
        .filter(|alt| !alt.is_empty())
        .map(str::to_string);
    let width = captures
        .get(4)
        .map(|found| found.as_str())
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse::<f64>().ok());
    let height = captures
        .get(5)
        .map(|found| found.as_str())
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse::<f64>().ok());
    Some(ImageData {
        src: src.to_string(),
        alt,
        width,
        height,
    })
}

/// Keep the imports the original module exposes working: `new_table_data` is used by the block model,
/// not here, but re-exporting nothing from this file keeps the API surface honest.
#[allow(dead_code)]
fn _keep_imports() {
    let _ = (new_table_data, uid, MAX_BLOCK_DEPTH);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_lines_tracks_indent_lead_and_raw_text() {
        let lines = scan_lines("  a\t\n\n\tb  \r\n");
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].indent, 2);
        assert_eq!(lines[0].lead, "  ");
        assert_eq!(lines[0].text, "a");
        assert_eq!(lines[0].raw_text, "a\t");
        assert!(lines[1].blank);
        assert_eq!(lines[2].indent, 1);
        assert_eq!(lines[2].lead, "\t");
        assert_eq!(lines[2].text, "b");
        assert_eq!(lines[2].raw_text, "b  ");
    }

    #[test]
    fn split_row_honours_pipe_escapes() {
        assert_eq!(split_row("| a | b |"), vec!["a", "b"]);
        assert_eq!(split_row("a|b"), vec!["a", "b"]);
        assert_eq!(split_row(r"a \| b|c"), vec!["a | b", "c"]);
        assert_eq!(split_row("| | |"), vec!["", ""]);
    }

    #[test]
    fn column_alignment_markers() {
        assert_eq!(column_align(":--"), Some(ColumnAlign::Left));
        assert_eq!(column_align("--:"), Some(ColumnAlign::Right));
        assert_eq!(column_align(":-:"), Some(ColumnAlign::Center));
        assert_eq!(column_align("---"), None);
    }

    #[test]
    fn separator_rows_accept_gfm_shapes() {
        assert!(is_separator_row("| --- | --- |"));
        assert!(is_separator_row("|-|-|"));
        assert!(is_separator_row("---"));
        assert!(!is_separator_row("-"));
        assert!(!is_separator_row("| a | b |"));
    }

    #[test]
    fn fence_opening_rejects_a_backtick_in_the_info_string() {
        assert_eq!(fence_opening("```rust"), Some(("```".into(), "rust")));
        assert_eq!(fence_opening("~~~"), Some(("~~~".into(), "")));
        assert_eq!(fence_opening("```` ```json ````"), None);
        assert_eq!(fence_opening("- not a fence"), None);
    }
}

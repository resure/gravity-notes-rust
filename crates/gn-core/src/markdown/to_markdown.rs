//! `Block[]` → Markdown. The write half of the on-disk format; `from_markdown` is its inverse.
//! Port of `src/markdown/toMarkdown.ts`.
//!
//! Notes are plain `.md` files, so the mapping favours what other Markdown tools understand:
//! headings, lists, task lists, block quotes, fenced code, GFM tables. The three block types with no
//! Markdown spelling get a portable encoding rather than a private one:
//!
//! - **toggle** → `<details>`/`<summary>` (GitHub and Obsidian render it, and the collapsed state
//!   survives as the presence of the `open` attribute);
//! - **callout** → an Obsidian `> [!note]` callout, which degrades to an ordinary block quote
//!   everywhere else;
//! - **image** → a normal `![alt](Attachments/…)` image.
//!
//! Deliberate losses, carried from the original: a table's header *column* flag (GFM has no such
//! concept) is not written; a block colour on a code/table/divider/image block has nowhere to live.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use super::color::wrap_block_color;
use super::inline::{
    encode_link_destination, escape_markdown_text, inline_html_to_code_text,
    inline_html_to_markdown, longest_run_of,
};
use super::{js_len, js_pad_end, js_trim, js_trim_end};
use crate::block_model::{Block, BlockType, TableData, widest_row};

/// Blocks that render as list items — the only ones packed together without a blank line.
fn is_list_type(block_type: BlockType) -> bool {
    matches!(
        block_type,
        BlockType::Bulleted | BlockType::Numbered | BlockType::Todo
    )
}

/// One indent level. Two spaces is the tightest nesting every Markdown parser agrees on.
const INDENT: &str = "  ";

/// One or more trailing YFM `{#id}` anchors on a heading line.
pub(crate) static HEADING_ANCHOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:[ \t]+\{#[^\s{}]+\})+$").expect("heading anchor pattern"));

/// The same pattern forced to cover the whole string (used to validate a field from clipboard JSON).
static HEADING_ANCHOR_FULL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[ \t]+\{#[^\s{}]+\})+$").expect("heading anchor full pattern")
});

/// Whether `value` is exactly one or more trailing heading anchors.
pub fn is_heading_anchor(value: &str) -> bool {
    HEADING_ANCHOR_FULL.is_match(value)
}

/// Serialize a whole document. An empty note is EMPTY, not a blank row: the editor always holds at
/// least one block, so a note with nothing in it arrives here as a single empty paragraph — which
/// the blank-row rule below would otherwise write to disk as `&nbsp;`.
pub fn blocks_to_markdown(blocks: &[Block]) -> String {
    if blocks.len() == 1 && blocks[0].block_type == BlockType::Text && blocks[0].html.is_empty() {
        return String::new();
    }
    // No blank-line collapsing here: `blankBefore` already says exactly how many the source had,
    // and squashing runs of two undid that for every note with a deliberate double gap. Blocks the
    // editor created carry no count and get exactly one, so a run can only come from the file.
    serialize_range(blocks, 0, blocks.len(), 0)
        .join("\n")
        .trim()
        .to_string()
}

/// Re-indent every line of a chunk, leaving its blank lines blank.
fn indent_chunk(chunk: &str, indent: &str) -> String {
    if indent.is_empty() {
        return chunk.to_string();
    }
    chunk
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{indent}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The contiguous run of blocks after `start` that are nested deeper than `depth`.
fn subtree_end(blocks: &[Block], start: usize, depth: i32) -> usize {
    let mut end = start;
    while end < blocks.len() && blocks[end].depth_or_zero() > depth {
        end += 1;
    }
    end
}

/// Serialize `blocks[from, to)`, rendering each block at its own depth relative to `base_depth`.
/// `base_depth` is what lets a `<details>` body restart at zero indent while still nesting.
fn serialize_range(blocks: &[Block], from: usize, to: usize, base_depth: i32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    // Ordinals for numbered lists, per depth. Any other block at that depth resets its counter.
    let mut ordinals: HashMap<usize, i64> = HashMap::new();
    let mut previous: Option<&Block> = None;

    let mut index = from;
    while index < to {
        let block = &blocks[index];
        let depth = (block.depth_or_zero() - base_depth).max(0) as usize;
        let indent = INDENT.repeat(depth);

        if block.block_type == BlockType::Numbered {
            // A run that starts partway through — `5. 6. 7.` after some interrupting prose — keeps
            // its first number; CommonMark numbers the whole list from it.
            let running = ordinals.get(&depth).copied();
            ordinals.insert(
                depth,
                running
                    .map(|value| value + 1)
                    .unwrap_or_else(|| block.list_start.unwrap_or(1)),
            );
        } else {
            ordinals.remove(&depth);
        }
        // Leaving a depth ends any list that was running there.
        ordinals.retain(|level, _| *level <= depth);

        // `blankBefore` records what the source actually did, and a PARSED block always carries it —
        // so a tight list under a heading, a loose list, and a deliberate double gap all round-trip
        // as written. The list-to-list default applies only to blocks the editor itself created.
        let gap = block.blank_before.unwrap_or_else(|| {
            if previous.is_some_and(|previous| is_list_type(previous.block_type))
                && is_list_type(block.block_type)
            {
                0
            } else {
                1
            }
        });
        if previous.is_some() {
            for _ in 0..gap {
                lines.push(String::new());
            }
        }

        let expected_yfm = match block.block_type {
            BlockType::Toggle => Some(crate::block_model::YfmKind::Cut),
            BlockType::Callout => Some(crate::block_model::YfmKind::Note),
            _ => None,
        };
        let is_yfm = expected_yfm
            .is_some_and(|kind| block.yfm.as_ref().is_some_and(|format| format.kind == kind));
        if block.block_type == BlockType::Toggle || is_yfm {
            let end = subtree_end(blocks, index + 1, block.depth_or_zero());
            let chunks = if is_yfm {
                yfm_lines(blocks, block, index, end, &indent)
            } else {
                toggle_lines(blocks, block, index, end, &indent)
            };
            lines.extend(chunks);
            previous = Some(block);
            index = end;
            continue;
        }

        lines.extend(block_lines(
            block,
            &indent,
            ordinals.get(&depth).copied().unwrap_or(1),
        ));
        previous = Some(block);
        index += 1;
    }
    lines
}

fn yfm_lines(
    blocks: &[Block],
    block: &Block,
    index: usize,
    end: usize,
    indent: &str,
) -> Vec<String> {
    let Some(format) = block.yfm.as_ref() else {
        return Vec::new();
    };
    let title = wrap_block_color(
        &inline_html_to_markdown(&block.html).replace('\n', " "),
        block.color,
    );
    let header = if format.kind == crate::block_model::YfmKind::Note {
        format!("note {}", block.callout_kind.as_deref().unwrap_or("info"))
    } else {
        "cut".to_string()
    };
    let quoted = if format.quoted_title || !title.is_empty() {
        format!(" \"{title}\"")
    } else {
        String::new()
    };
    let mut chunks = vec![format!("{indent}{{% {header}{quoted} %}}")];
    for _ in 0..format.blank_before_body {
        chunks.push(String::new());
    }
    for chunk in serialize_range(blocks, index + 1, end, block.depth_or_zero() + 1) {
        chunks.push(indent_chunk(&chunk, indent));
    }
    for _ in 0..format.blank_after_body {
        chunks.push(String::new());
    }
    chunks.push(format!("{indent}{{% end{} %}}", format.kind.as_str()));
    chunks
}

/// A toggle plus its whole subtree, as a `<details>` element.
fn toggle_lines(
    blocks: &[Block],
    block: &Block,
    index: usize,
    end: usize,
    indent: &str,
) -> Vec<String> {
    let summary = wrap_block_color(
        &inline_html_to_markdown(&block.html).replace('\n', " "),
        block.color,
    );
    // `collapsed` is the editor's state; `open` is the HTML one — they are opposites.
    let open_attr = if block.collapsed.unwrap_or(false) {
        ""
    } else {
        " open"
    };
    let mut lines = vec![
        format!("{indent}<details{open_attr}>"),
        format!("{indent}<summary>{summary}</summary>"),
        String::new(),
    ];
    // The body restarts at zero indent (the toggle's own indent is re-applied below), so the base
    // depth here is the children's ABSOLUTE depth, not one relative to the enclosing range.
    for chunk in serialize_range(blocks, index + 1, end, block.depth_or_zero() + 1) {
        lines.push(indent_chunk(&chunk, indent));
    }
    lines.push(String::new());
    lines.push(format!("{indent}</details>"));
    lines
}

fn block_lines(block: &Block, indent: &str, ordinal: i64) -> Vec<String> {
    // Only the types that reach `content` can carry a block colour: a fence's body is literal text
    // and a table's cells are written one by one, so neither has a place to put the wrapper.
    let content = wrap_block_color(&inline_html_to_markdown(&block.html), block.color);

    match block.block_type {
        BlockType::Divider => vec![format!("{indent}---")],

        BlockType::Code => {
            // Code is literal text: no inline Markdown, no escaping — just the fence. Read through
            // the line-preserving extractor: `Turn into ▸ Code` copies a paragraph's html verbatim,
            // so a `<br>` here is a real line break.
            let text = inline_html_to_code_text(&block.html);
            // The fence has to out-run the longest run of its OWN character in the body, whichever
            // character it is.
            let fence_char = if block.fence == Some('~') { '~' } else { '`' };
            let fence = fence_char
                .to_string()
                .repeat(3.max(longest_run_of(&text, fence_char) + 1));
            let open = format!("{fence}{}", block.language.as_deref().unwrap_or(""));
            // ONE chunk, so blank-line handling cannot reach inside it.
            let mut lines: Vec<String> = vec![open];
            lines.extend(text.split('\n').map(str::to_string));
            lines.push(fence);
            return vec![
                lines
                    .into_iter()
                    .map(|line| format!("{indent}{line}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ];
        }

        BlockType::Table => table_lines(block, indent),

        BlockType::Image => {
            // Both halves need care. An `Attachments/…` ref containing a space has to keep its `<>`
            // wrapper or it stops parsing as an image AND breaks `attachmentRefsIn`. Alt text has to
            // be escaped because a `]` in it (a file dropped as `photo [1].png`) closes the label
            // early and degrades the whole block to plain text.
            let src = encode_link_destination(
                block
                    .image
                    .as_ref()
                    .map(|image| image.src.as_str())
                    .unwrap_or(""),
            );
            let alt = escape_markdown_text(
                block
                    .image
                    .as_ref()
                    .and_then(|image| image.alt.as_deref())
                    .unwrap_or(""),
            );
            vec![format!("{indent}![{alt}]({src}{})", image_size(block))]
        }

        BlockType::Heading1
        | BlockType::Heading2
        | BlockType::Heading3
        | BlockType::Heading4
        | BlockType::Heading5
        | BlockType::Heading6 => heading_lines(block, &content, indent),

        BlockType::Quote => content
            .split('\n')
            .map(|line| {
                if line.is_empty() {
                    format!("{indent}>")
                } else {
                    format!("{indent}> {line}")
                }
            })
            .collect(),

        BlockType::Callout => {
            // `note` is the default for a callout the EDITOR created; one read from a file gives
            // back the kind and fold marker it came with.
            let marker = format!(
                "[!{}]{}",
                block.callout_kind.as_deref().unwrap_or("note"),
                block.callout_fold.map(String::from).unwrap_or_default()
            );
            content
                .split('\n')
                .enumerate()
                .map(|(at, line)| {
                    if at == 0 {
                        if line.is_empty() {
                            format!("{indent}> {marker}")
                        } else {
                            format!("{indent}> {marker} {line}")
                        }
                    } else if line.is_empty() {
                        format!("{indent}>")
                    } else {
                        format!("{indent}> {line}")
                    }
                })
                .collect()
        }

        BlockType::Bulleted => prefixed(&content, indent, "- "),
        BlockType::Numbered => prefixed(&content, indent, &format!("{ordinal}. ")),
        BlockType::Todo => prefixed(
            &content,
            indent,
            if block.checked.unwrap_or(false) {
                "- [x] "
            } else {
                "- [ ] "
            },
        ),

        _ => {
            // An empty paragraph is a blank ROW the reader put there on purpose, and Markdown has no
            // way to write one — a bare blank line is just block separation. `&nbsp;` is the spelling
            // this app has always used for it.
            if content.is_empty() {
                vec![format!("{indent}&nbsp;")]
            } else {
                prefixed(&content, indent, "")
            }
        }
    }
}

fn heading_lines(block: &Block, content: &str, indent: &str) -> Vec<String> {
    let level = block.block_type.heading_level().unwrap_or(1);
    let marker = format!("{} ", "#".repeat(level as usize));
    let mut lines = prefixed(content, indent, &marker);
    // Checked against the whole pattern because the field arrives verbatim from clipboard JSON too.
    if let Some(anchor) = block.heading_anchor.as_deref() {
        if is_heading_anchor(anchor) && !lines.is_empty() {
            lines[0].push_str(anchor);
        }
    }
    lines
}

/// Anything that would open a DIFFERENT block if it began a line.
///
/// A paragraph is written with no marker of its own, so a line inside one that happens to start with
/// `#`, `- `, `> ` or `---` was read back as a heading, a list item, a quote or a divider. It was
/// silent (the bytes matched, so the round-trip check saw nothing wrong) and the divider case LOST
/// the text outright, since a divider carries none.
///
/// `\s`, not a literal space: the parser's block patterns all use `\s+`, so `#\tfoo` is a heading to
/// it. A backtick run only opens a fence when no backtick follows it on the line.
static BLOCK_START: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:#{1,6}(?:\s|$)|[-*+](?:\s|$)|>|`{3,}[^`]*$|~{3,}|-{3,}$|_{3,}$|\*{3,}$)")
        .expect("block-start pattern")
});

static SEPARATOR_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\|(?:\s*:?-+:?\s*\|)+$").expect("separator line pattern"));

static CLOSES_TOGGLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^</details>\s*$").expect("details close pattern"));

static DETAILS_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^</?details[\s>]").expect("details tag pattern"));

/// Escape a block's lines together, so the rules that need more than one line can see it.
///
/// A `|` line only starts a table when the NEXT line is a separator row; a `<details>` only opens a
/// toggle when a later line closes it. Escaping either one unconditionally would churn ordinary
/// prose, so they are escaped exactly when the follow-on that gives them meaning is present.
fn escape_block_starts(lines: &[String]) -> Vec<String> {
    let closes_toggle = lines.iter().any(|line| CLOSES_TOGGLE.is_match(line));
    lines
        .iter()
        .enumerate()
        .map(|(at, line)| {
            if line.starts_with('|')
                && is_separator_line(lines.get(at + 1).map(String::as_str).unwrap_or(""))
            {
                return format!("\\{line}");
            }
            if closes_toggle && DETAILS_TAG.is_match(line) {
                return format!("\\{line}");
            }
            escape_block_start(line)
        })
        .collect()
}

/// The `| --- | :-: |` row that turns the line above it into a table header.
fn is_separator_line(line: &str) -> bool {
    SEPARATOR_LINE.is_match(js_trim(line))
}

fn escape_block_start(line: &str) -> String {
    // Only ASCII PUNCTUATION can carry a backslash escape in CommonMark, so `\1.` is not an escape
    // at all — the backslash stays literal text and the next save escapes THAT, gaining one more
    // every time. The escape has to land on the marker's punctuation instead: `1\. item`, which the
    // parser's `\d+[.)]` no longer matches and the inline layer unescapes straight back.
    if let Some((digits, rest)) = split_ordered_marker(line) {
        return format!("{digits}\\{rest}");
    }
    if BLOCK_START.is_match(line) {
        format!("\\{line}")
    } else {
        line.to_string()
    }
}

/// Split a leading ordered-list marker into its digits and everything from the `.`/`)` onwards.
fn split_ordered_marker(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        index += 1;
    }
    if index == 0 {
        return None;
    }
    match bytes.get(index) {
        Some(b'.') | Some(b')') => {}
        _ => return None,
    }
    let following = match line.as_bytes().get(index + 1) {
        None => true,
        Some(byte) => is_ascii_space_byte(*byte),
    };
    if !following {
        return None;
    }
    Some((&line[..index], &line[index..]))
}

fn is_ascii_space_byte(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// Lay a marker in front of a block's content. Continuation lines (a soft break inside the block)
/// are indented to the marker's width, which is what keeps them part of the same list item.
fn prefixed(content: &str, indent: &str, marker: &str) -> Vec<String> {
    let parts: Vec<&str> = content.split('\n').collect();
    let first = parts.first().copied().unwrap_or("");
    let hanging = format!("{indent}{}", " ".repeat(marker.len()));
    // Any line written WITHOUT a marker of its own has to be escaped, or it opens a different block
    // on the way back in — see `escape_block_start`. That is a paragraph's first line (it has no
    // marker at all) and every block's CONTINUATION lines.
    let parts_owned: Vec<String> = parts.iter().map(|part| part.to_string()).collect();
    let escaped = escape_block_starts(&parts_owned);
    let first_escaped = escaped.first().map(String::as_str).unwrap_or("");
    let body = if marker.is_empty() {
        first_escaped
    } else {
        first
    };
    let head = if first.is_empty() {
        format!("{indent}{}", js_trim_end(marker))
    } else {
        format!("{indent}{marker}{body}")
    };
    let mut lines = vec![head];
    for line in escaped.iter().skip(1) {
        if line.is_empty() {
            lines.push(String::new());
        } else {
            lines.push(format!("{hanging}{line}"));
        }
    }
    lines
}

/// A resized image's ` =WxH` suffix — the YFM "imsize" spelling, which is what the app's own preview
/// understands and what other Markdown tools degrade to a plain image.
fn image_size(block: &Block) -> String {
    let (width, height) = match block.image.as_ref() {
        Some(image) => (image.width, image.height),
        None => (None, None),
    };
    // Explicitly against `None`, not falsiness: the parser accepts `=0x0`, so a falsy test would read
    // that back and then drop the suffix on the way out — a rewrite of markup it demonstrably
    // understood.
    if width.is_none() && height.is_none() {
        return String::new();
    }
    format!(
        " ={}x{}",
        width.map(js_number).unwrap_or_default(),
        height.map(js_number).unwrap_or_default()
    )
}

/// Render a number the way JavaScript's default `String(number)` does for the values that reach here.
fn js_number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 9.0e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// The separator cell for a column, carrying its alignment markers.
///
/// `width` is the column's rendered width, or 0 when the table is written compact. The colons are
/// EXTRA, not carved out of the dashes — `:---` is the conventional compact spelling, so subtracting
/// them would emit `:--` and rewrite every aligned table it was meant to preserve.
fn separator_cell(align: Option<crate::block_model::ColumnAlign>, width: usize) -> String {
    use crate::block_model::ColumnAlign;
    let colons = match align {
        Some(ColumnAlign::Center) => 2,
        Some(_) => 1,
        None => 0,
    };
    let dashes = if width == 0 { 3 } else { 1 }.max(width.saturating_sub(colons));
    let rule = "-".repeat(dashes);
    match align {
        Some(ColumnAlign::Center) => format!(":{rule}:"),
        Some(ColumnAlign::Right) => format!("{rule}:"),
        Some(ColumnAlign::Left) => format!(":{rule}"),
        None => rule,
    }
}

/// A table's Markdown lines, with no block indent.
///
/// Exported for the PARSER and the tests: `from_markdown` decides whether the source was written
/// column-aligned by rendering the parsed table and comparing — asking the serializer beats guessing
/// from whitespace, and keeps the two halves honest by construction.
pub fn render_table_lines(table: &TableData) -> Vec<String> {
    table_lines_for(table, "")
}

fn table_lines(block: &Block, indent: &str) -> Vec<String> {
    match block.table.as_ref() {
        Some(table) => table_lines_for(table, indent),
        None => Vec::new(),
    }
}

fn table_lines_for(table: &TableData, indent: &str) -> Vec<String> {
    let cells = &table.cells;
    if cells.is_empty() {
        return Vec::new();
    }
    let columns = widest_row(cells);
    let align: &[Option<crate::block_model::ColumnAlign>] =
        table.align.as_deref().unwrap_or_default();
    let text = |row: Option<&Vec<String>>, column: usize| -> String {
        let cell = row
            .and_then(|row| row.get(column))
            .map(String::as_str)
            .unwrap_or("");
        inline_html_to_markdown(cell)
            .replace('|', "\\|")
            .replace('\n', " ")
    };

    // GFM has no headerless table, so a table whose first row is data gets an EMPTY header row —
    // which the parser reads back as `headerRow: false` rather than as a real row.
    let header_row = table.header_row.unwrap_or(false);
    let mut rows: Vec<Vec<String>> = Vec::new();
    if !header_row {
        rows.push(vec![String::new(); columns]);
    }
    for row in cells {
        rows.push((0..columns).map(|column| text(Some(row), column)).collect());
    }
    // That same empty row is how a REAL header row with nothing typed in it would come out, and it
    // reloaded as a headerless table one row shorter. `&nbsp;` throughout is the parser's cue.
    if header_row && rows[0].iter().all(String::is_empty) {
        rows[0] = rows[0].iter().map(|_| "&nbsp;".to_string()).collect();
    }

    // 0 when the source was compact; otherwise the width it was written at, never narrower than the
    // content it has to hold (or than the separator's own three dashes).
    let written = table.widths.as_deref();
    let widths: Vec<usize> = (0..columns)
        .map(|column| {
            let mut max = written
                .and_then(|widths| widths.get(column).copied())
                .unwrap_or(1);
            for row in &rows {
                max = max.max(js_len(&row[column]));
            }
            if written.is_some() { max } else { 0 }
        })
        .collect();
    let gap = " ".repeat(table.pad.unwrap_or(1));
    let join = |cells: &[String]| -> String {
        format!(
            "{indent}|{gap}{}{gap}|",
            cells.join(&format!("{gap}|{gap}"))
        )
    };
    let render = |row: &Vec<String>| -> String {
        join(
            &row.iter()
                .enumerate()
                .map(|(column, cell)| js_pad_end(cell, widths[column]))
                .collect::<Vec<_>>(),
        )
    };
    let separator = join(
        &(0..columns)
            .map(|column| separator_cell(align.get(column).copied().flatten(), widths[column]))
            .collect::<Vec<_>>(),
    );

    let mut lines = vec![render(&rows[0]), separator];
    lines.extend(rows.iter().skip(1).map(render));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_print_like_javascript() {
        assert_eq!(js_number(600.0), "600");
        assert_eq!(js_number(600.5), "600.5");
        assert_eq!(js_number(0.0), "0");
    }

    #[test]
    fn ordered_marker_split_lands_the_escape_on_the_punctuation() {
        assert_eq!(split_ordered_marker("1. item"), Some(("1", ". item")));
        assert_eq!(split_ordered_marker("12) item"), Some(("12", ") item")));
        assert_eq!(split_ordered_marker("1.item"), None);
        assert_eq!(split_ordered_marker("abc"), None);
    }

    #[test]
    fn separator_cells_carry_alignment() {
        use crate::block_model::ColumnAlign;
        assert_eq!(separator_cell(None, 0), "---");
        assert_eq!(separator_cell(Some(ColumnAlign::Left), 0), ":---");
        assert_eq!(separator_cell(Some(ColumnAlign::Right), 0), "---:");
        assert_eq!(separator_cell(Some(ColumnAlign::Center), 0), ":---:");
        assert_eq!(separator_cell(Some(ColumnAlign::Center), 5), ":---:");
    }
}

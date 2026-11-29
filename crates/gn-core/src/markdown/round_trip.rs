//! The safety property that makes the block editor safe to point at somebody's real notes.
//! Port of `src/markdown/roundTrip.ts`.
//!
//! The block engine has no incremental edit model: every keystroke re-serializes the WHOLE document
//! through `blocks_to_markdown`, so the file it writes is a function of what `markdown_to_blocks`
//! understood — not of what the user touched. Any construct the parser reads imperfectly is
//! therefore rewritten across the whole note the first time a single character changes anywhere in
//! it, silently and with no undo once autosave lands.
//!
//! `from_markdown` is a small line-oriented parser, not CommonMark. It recognises what
//! `to_markdown` writes, and that pair is a fixed point by construction — but a `.md` file is
//! arbitrary input, written by hand, by Obsidian, or by this app's own Markdown engine, and the
//! parser cannot be complete against all of it. Every gap is a way to corrupt a file.
//!
//! So instead of trusting the parser, we CHECK it, per note, at load: re-serialize what we parsed and
//! compare it against the bytes on disk. If they differ, this note has something the block model
//! cannot carry losslessly, and the caller opens it in the Markdown engine instead. A construct we
//! never anticipated becomes a visible fallback rather than silent data loss — which is the right
//! failure mode for a surface whose output overwrites the user's files.

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::LazyLock;

use regex::Regex;

use super::from_markdown::{fence_opening, markdown_to_blocks};
use super::to_markdown::blocks_to_markdown;
use super::{js_trim, js_trim_end};
use crate::block_model::{Block, MAX_BLOCK_DEPTH};

thread_local! {
    /// The guard's parse, handed to the next taker of the same note (the editor parses the same
    /// note in the same render, so this saves it a second parse). Thread-local because a parse is
    /// only ever handed over synchronously on the thread that made it.
    static HANDOFF: RefCell<Option<(String, Vec<Block>)>> = const { RefCell::new(None) };
}

/// Whether `markdown` survives a parse/serialize cycle byte-for-byte, i.e. whether the block editor
/// can hold this note without rewriting parts of it the user never edited.
///
/// This is the contract form: the caller passes the blocks it already parsed, so the note is not
/// parsed twice. Pass the result of [`markdown_to_blocks`] for `blocks` and this is exactly the
/// original's `isRoundTripStable(markdown)`; [`is_round_trip_stable_markdown`] spells that shorter.
pub fn is_round_trip_stable(markdown: &str, blocks: &[Block]) -> bool {
    if has_frontmatter(markdown) || has_unsupported_lines(markdown) {
        return false;
    }
    check_parsed(markdown, blocks)
}

/// [`is_round_trip_stable`] for a caller that has not parsed the note yet: parses it, checks it, and
/// keeps the parse for [`take_parsed_blocks`].
pub fn is_round_trip_stable_markdown(markdown: &str) -> bool {
    clear_handoff();
    if has_frontmatter(markdown) || has_unsupported_lines(markdown) {
        return false;
    }
    let Ok(parsed) = catch_unwind(AssertUnwindSafe(|| markdown_to_blocks(markdown))) else {
        // A parser crash is emphatically not a note we should be writing back.
        return false;
    };
    let stable = check_parsed(markdown, &parsed);
    if stable {
        set_handoff(markdown, parsed);
    }
    stable
}

/// Take the parse [`is_round_trip_stable_markdown`] offered for exactly `markdown`, once.
pub fn take_parsed_blocks(markdown: &str) -> Option<Vec<Block>> {
    HANDOFF.with(|handoff| {
        let mut slot = handoff.borrow_mut();
        match slot.as_ref() {
            Some((offered, _)) if offered == markdown => slot.take().map(|(_, blocks)| blocks),
            _ => None,
        }
    })
}

fn set_handoff(markdown: &str, blocks: Vec<Block>) {
    HANDOFF.with(|handoff| *handoff.borrow_mut() = Some((markdown.to_string(), blocks)));
}

fn clear_handoff() {
    HANDOFF.with(|handoff| *handoff.borrow_mut() = None);
}

fn check_parsed(markdown: &str, parsed: &[Block]) -> bool {
    if cannot_hold(parsed) {
        return false;
    }
    let written = blocks_to_markdown(parsed);
    // Byte-identical: nothing to argue about.
    if written == js_trim(markdown) {
        return true;
    }
    // Otherwise accept only a MEANING-PRESERVING normalisation — the same text, differing just in how
    // Markdown spells it (`\+` vs `+`, `_it_` vs `*it*`, a layout we can't reproduce).
    //
    // This compares against the ORIGINAL TEXT, not against a second parse. Comparing two parses
    // cannot work: information lost at the first parse is missing from both sides, so `#### h` vs
    // `### h` and `[!warning]` vs `[!note]` both looked identical — the two cases the guard most
    // needs to refuse.
    if canonical(markdown) != canonical(&written) {
        return false;
    }
    let reparsed = match catch_unwind(AssertUnwindSafe(|| markdown_to_blocks(&written))) {
        Ok(reparsed) => reparsed,
        Err(_) => return false,
    };
    // Belt and braces: the canonicalisation is textual, so a structural loss it cannot see has to be
    // caught here.
    if !same_content(parsed, &reparsed) {
        return false;
    }
    // …and one that SETTLES. Without this a note could be rewritten differently on every save, which
    // is how emphasis once compounded into literal asterisks over three saves.
    blocks_to_markdown(&reparsed) == written
}

/// Whether `markdown` holds structure the block model has no block for, so turning it into blocks
/// would lose it. Weaker than [`is_round_trip_stable`]: a paste has no file spelling to preserve, so
/// `1)` becoming `1.` or CRLF becoming LF is fine there, but a footnote or a tab group is not.
pub fn has_unsupported_markdown(markdown: &str) -> bool {
    if has_frontmatter(markdown) || has_unsupported_lines(markdown) {
        return true;
    }
    match catch_unwind(AssertUnwindSafe(|| markdown_to_blocks(markdown))) {
        Ok(parsed) => cannot_hold(&parsed),
        Err(_) => true,
    }
}

fn cannot_hold(parsed: &[Block]) -> bool {
    parsed
        .iter()
        .any(|block| block.depth_or_zero() > MAX_BLOCK_DEPTH as i32)
        || parsed.iter().any(has_unsupported_structure)
}

static CODE_SPAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<code>.*?</code>").expect("code span pattern"));
static UNSUPPORTED_HTML: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\{%.*?%\}|\{#[^}]+\}").expect("unsupported html pattern"));

fn has_unsupported_structure(block: &Block) -> bool {
    if block.block_type == crate::block_model::BlockType::Code {
        return false;
    }
    let html = CODE_SPAN.replace_all(&block.html, "");
    UNSUPPORTED_HTML.is_match(&html)
}

// Read from the SOURCE, not the parsed HTML: the parse has already dropped the backslash that makes
// `\[\^1\]: text` literal prose, so the HTML cannot tell it from a real footnote definition.
static LINE_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[ \t]*(?:>|[-*+]\s|\d+[.)]\s))*[ \t]*").expect("line prefix pattern")
});
static UNSUPPORTED_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[ \t]*(?:>|[-*+]\s|\d+[.)]\s))*[ \t]*(?:#\||:\s|\[[^\]\n]+\]:\s|={3,}[ \t]*$)")
        .expect("unsupported line pattern")
});

fn has_unsupported_lines(markdown: &str) -> bool {
    let mut fence: Option<String> = None;
    for line in markdown.split('\n') {
        let prefix = LINE_PREFIX.find(line).map(|found| found.end()).unwrap_or(0);
        let marker = fence_opening(&line[prefix..]).map(|(marker, _)| marker);
        if let Some(active) = &fence {
            if let Some(marker) = marker {
                let same_char = marker.chars().next() == active.chars().next();
                if same_char && marker.len() >= active.len() {
                    fence = None;
                }
            }
        } else if let Some(marker) = marker {
            fence = Some(marker);
        } else if UNSUPPORTED_LINE.is_match(line) {
            return true;
        }
    }
    false
}

/// Strip exactly the spelling differences we are willing to let the serializer make. Everything else
/// — a heading level, a callout kind, a word, a URL — must survive verbatim.
///
/// Applied to BOTH sides, so it can only ever equate two spellings of the same thing; it can never
/// hide a difference in one of them alone.
fn canonical(markdown: &str) -> String {
    // A redundant backslash escape: `\+` and `+` are the same character.
    let mut stripped = String::with_capacity(markdown.len());
    let mut chars = markdown.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.peek() {
                if super::inline_punctuation(*next) {
                    continue;
                }
            }
        }
        stripped.push(ch);
    }
    // A backslash hard break and a plain newline are the same <br> to this app.
    let mut lines: Vec<String> = stripped
        .split('\n')
        .map(|line| match line.strip_suffix('\\') {
            Some(stripped) => stripped.to_string(),
            None => line.to_string(),
        })
        .collect();
    // `_emphasis_` and `*emphasis*` are the same markup; we always write the asterisk form.
    // `*`, `+` and `-` are the same bullet; we always write the dash.
    for line in &mut lines {
        let mut rewritten = line.replace('_', "*");
        let leading_len = rewritten.len() - super::js_trim_start(&rewritten).len();
        let (leading, rest) = rewritten.split_at(leading_len);
        if let Some(after_marker) = rest.strip_prefix('*').or_else(|| rest.strip_prefix('+')) {
            if after_marker.starts_with(' ') {
                rewritten = format!("{leading}- {}", &after_marker[1..]);
            }
        }
        *line = rewritten;
    }
    // Whitespace ending a line is layout — the parser trims it, a no-break space included.
    for line in &mut lines {
        let trimmed_len = js_trim_end(line).len();
        line.truncate(trimmed_len);
    }
    // Table cell padding and trailing spaces are layout, not content.
    let joined = lines.join("\n");
    let collapsed_spaces = collapse_space_tabs(&joined);
    // `^ | $` per line: one leading space and one trailing space are layout.
    let mut lines: Vec<String> = collapsed_spaces
        .split('\n')
        .map(|line| {
            let line = line.strip_prefix(' ').unwrap_or(line);
            let line = line.strip_suffix(' ').unwrap_or(line);
            line.to_string()
        })
        .collect();
    // Inside a TABLE ROW, the spaces around the pipes and the length of a DELIMITER cell's dash run
    // are layout too — GFM reads `|-|`, `| --- |` and `| ------- |` identically.
    for line in &mut lines {
        if line.starts_with('|') && line.ends_with('|') && line.len() >= 2 {
            *line = canonical_table_row(line);
        }
    }
    // A run of blank lines means one blank line.
    let joined = lines.join("\n");
    collapse_blank_runs(&joined).trim().to_string()
}

fn canonical_table_row(row: &str) -> String {
    // ` ?\| ?` → `|`
    let mut squashed = String::with_capacity(row.len());
    let mut chars = row.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '|' {
            if squashed.ends_with(' ') {
                squashed.pop();
            }
            squashed.push('|');
            if chars.peek() == Some(&' ') {
                chars.next();
            }
        } else {
            squashed.push(ch);
        }
    }
    squashed
        .split('|')
        .map(|cell| {
            if is_dash_colon_cell(cell) {
                match cell.find('-') {
                    Some(start) => {
                        let end = cell[start..]
                            .find(|ch| ch != '-')
                            .map(|offset| start + offset)
                            .unwrap_or(cell.len());
                        format!("{}---{}", &cell[..start], &cell[end..])
                    }
                    None => cell.to_string(),
                }
            } else {
                cell.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn is_dash_colon_cell(cell: &str) -> bool {
    let inner = cell.strip_prefix(':').unwrap_or(cell);
    let inner = inner.strip_suffix(':').unwrap_or(inner);
    !inner.is_empty() && inner.chars().all(|ch| ch == '-')
}

fn collapse_space_tabs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_run = false;
    for ch in text.chars() {
        if ch == ' ' || ch == '\t' {
            if !in_run {
                out.push(' ');
                in_run = true;
            }
        } else {
            in_run = false;
            out.push(ch);
        }
    }
    out
}

fn collapse_blank_runs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut run = 0usize;
    for ch in text.chars() {
        if ch == '\n' {
            run += 1;
            if run <= 2 {
                out.push(ch);
            }
        } else {
            run = 0;
            out.push(ch);
        }
    }
    out
}

/// Do two parses carry the same content?
///
/// Ids are minted per parse, and `blankBefore` / a table's `pad` and `widths` record how the TEXT was
/// laid out — a difference there is a reformat, not a change of meaning, so it must not be what
/// decides whether the note is safe. Everything else, `html` above all, has to match exactly: that is
/// where content loss would show up.
fn same_content(left: &[Block], right: &[Block]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .all(|(left, right)| content(left) == content(right))
}

fn content(block: &Block) -> String {
    let mut copy = block.clone();
    copy.id = String::new();
    copy.blank_before = None;
    if let Some(table) = copy.table.as_mut() {
        table.pad = None;
        table.widths = None;
    }
    serde_json::to_string(&copy).unwrap_or_default()
}

/// YAML frontmatter, which the block model has no block for.
///
/// Checked SEPARATELY because byte-identity alone stopped catching it: the parser reads the `---`
/// fences as dividers and the keys as paragraphs, and once blocks began recording their own blank-line
/// spacing that mis-modelling started round-tripping byte-for-byte. The bytes survive, but the note is
/// shown as two horizontal rules around a paragraph and any structural edit near it writes that shape
/// back — so this is a case where a stable round trip is NOT the same as being able to hold the note.
fn has_frontmatter(markdown: &str) -> bool {
    let Some(rest) = markdown.strip_prefix("---\n") else {
        return false;
    };
    let mut search_from = 0;
    while let Some(offset) = rest[search_from..].find("\n---") {
        let start = search_from + offset + 4;
        // `\s*(\n|$)` after the dashes: a closing fence on its own line is what makes it frontmatter
        // rather than a leading divider.
        let mut chars = rest[start..].chars();
        loop {
            match chars.next() {
                None => return true,
                Some('\n') => return true,
                Some(ch) if super::is_js_whitespace(ch) => continue,
                Some(_) => break,
            }
        }
        search_from = start;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalises_spelling_but_not_meaning() {
        assert_eq!(canonical(r"a \+ b"), canonical("a + b"));
        assert_eq!(canonical("_it_"), canonical("*it*"));
        assert_eq!(canonical("* one"), canonical("- one"));
        assert_eq!(
            canonical("| a | b |\n| --- | --- |"),
            canonical("|a|b|\n|-|-|")
        );
        assert_ne!(canonical("#### h"), canonical("### h"));
        assert_ne!(canonical("> [!warning] x"), canonical("> [!note] x"));
        assert_eq!(canonical("a  \n\n\n\nb"), canonical("a\n\nb"));
    }

    #[test]
    fn content_ignores_ids_layout_and_blank_counts() {
        let mut first = crate::block_model::new_block(crate::block_model::BlockType::Text, "x");
        let mut second = first.clone();
        second.id = "other".to_string();
        second.blank_before = Some(3);
        assert_eq!(content(&first), content(&second));
        first.html = "y".to_string();
        assert_ne!(content(&first), content(&second));
    }

    #[test]
    fn frontmatter_needs_a_closing_fence() {
        assert!(has_frontmatter("---\ntags: work\n---\n\nbody"));
        assert!(!has_frontmatter("---\n\nbody"));
        assert!(!has_frontmatter("body\n---\n"));
        assert!(!has_frontmatter("# Title"));
    }

    #[test]
    fn unsupported_lines_are_read_from_the_source() {
        assert!(has_unsupported_lines("[^1]: Footnote body"));
        assert!(has_unsupported_lines("> [^1]: Footnote body"));
        assert!(has_unsupported_lines("#|\n|| a | b ||\n|#"));
        assert!(has_unsupported_lines("Term\n: Definition"));
        assert!(!has_unsupported_lines("```md\n[^1]: inside code\n```"));
        assert!(!has_unsupported_lines("\\[\\^1\\]: Escaped footnote text"));
    }

    #[test]
    fn unsupported_structure_ignores_code_spans() {
        let mut block = crate::block_model::new_block(
            crate::block_model::BlockType::Text,
            "Write <code>{% note info %}</code> as code.",
        );
        assert!(!has_unsupported_structure(&block));
        block.html = "real {% note info %} here".to_string();
        assert!(has_unsupported_structure(&block));
        block.block_type = crate::block_model::BlockType::Code;
        assert!(!has_unsupported_structure(&block));
    }

    #[test]
    fn has_unsupported_markdown_matches_the_original_cases() {
        assert!(has_unsupported_markdown("---\ntags: work\n---\n\nbody"));
        assert!(has_unsupported_markdown("Term\n: Definition"));
        assert!(!has_unsupported_markdown("# Title\n\nbody"));
        assert!(!has_unsupported_markdown(
            "> ```md\n> [^1]: inside code\n> ```"
        ));
    }

    #[test]
    fn guard_accepts_holdable_notes_and_rejects_the_rest() {
        assert!(is_round_trip_stable_markdown(
            "# Title\n\nbody\n\n- one\n- two"
        ));
        assert!(!is_round_trip_stable_markdown(
            "---\ntags: work\n---\n\nbody"
        ));
        assert!(!is_round_trip_stable_markdown(
            "# Heading {#anchor} with text after"
        ));
        let parsed = markdown_to_blocks("# Title\n\nbody");
        assert!(is_round_trip_stable("# Title\n\nbody", &parsed));
    }

    #[test]
    fn handoff_returns_the_guard_parse_exactly_once() {
        assert!(is_round_trip_stable_markdown("# one\n\ntwo"));
        assert!(take_parsed_blocks("# other").is_none());
        assert!(is_round_trip_stable_markdown("# one\n\ntwo"));
        let taken = take_parsed_blocks("# one\n\ntwo").expect("handed over");
        assert_eq!(
            taken
                .iter()
                .map(|block| block.block_type)
                .collect::<Vec<_>>(),
            vec![
                crate::block_model::BlockType::Heading1,
                crate::block_model::BlockType::Text
            ]
        );
        assert!(take_parsed_blocks("# one\n\ntwo").is_none());
    }

    #[test]
    fn no_handoff_for_a_note_the_editor_will_not_open_in_blocks() {
        assert!(!is_round_trip_stable_markdown("---\ntitle: x\n---\n\nbody"));
        assert!(take_parsed_blocks("---\ntitle: x\n---\n\nbody").is_none());
    }
}

/// Property tests for the seam the whole block surface rests on — the port of
/// `roundTrip.property.test.ts`.
///
/// The vault corpus proves the seam handles the notes that exist; this proves the two invariants
/// hold for documents nobody has written yet. Both are data-integrity properties: the block engine
/// re-serializes the WHOLE note on every keystroke, so an asymmetry here rewrites a real file.
#[cfg(test)]
mod property_tests {
    use super::*;
    use crate::block_model::{Block, BlockColor, BlockType, TableData, Yfm, YfmKind, new_block};

    /// The same small LCG the original uses, kept in f64 so the sequence matches JavaScript's double
    /// arithmetic exactly (the product exceeds 2^53).
    struct Rng {
        state: f64,
    }

    impl Rng {
        fn new(seed: f64) -> Self {
            Self { state: seed }
        }

        fn next(&mut self) -> f64 {
            self.state = (self.state * 1103515245.0 + 12345.0) % 2147483648.0;
            self.state / 2147483648.0
        }
    }

    const INLINE: [&str; 42] = [
        "<mark>marked <strong>bold</strong></mark>",
        "<ins>underlined</ins>",
        "H<sub>2</sub>O and x<sup>2</sup>",
        "<samp>monospace</samp>",
        "literal ==equal== ++plus++ ##hash## ~sub~ ^sup^",
        "plain words",
        "<strong>bold</strong>",
        "<em>it</em>",
        "<code>a * b</code>",
        "<s>gone</s>",
        "a &amp; b &lt;c&gt;",
        "[[Wiki Link]]",
        "<a href=\"https://x.dev\" rel=\"noopener noreferrer\">site</a>",
        "<a href=\"https://x.dev\" title=\"T\" rel=\"noopener noreferrer\">titled</a>",
        "trailing punctuation!",
        "2 * 3 = 6",
        "snake_case_name",
        "a ~ b",
        "C:\\path\\here",
        "# not a heading",
        "- not a list",
        "&gt; not a quote",
        "---",
        "1. not numbered",
        "line one<br>- line two",
        "`x` and ``y``",
        // Shapes a review pass found the seam mishandling: a marker followed by a TAB, the two block
        // starts that need a second line, and a fence character inside its own fence.
        "#\ttabbed",
        "1.\ttabbed",
        "| a | b |<br>| --- | --- |",
        "&lt;details&gt;<br>&lt;summary&gt;s&lt;/summary&gt;<br>&lt;/details&gt;",
        "code<br>~~~<br>more",
        "&gt; [!my-note] custom callout",
        // Colours: an inline one, one wrapping a whole line (which the reader lifts to a block
        // colour), a nested pair, and the shapes that must NOT be read as colour at all.
        "a <span class=\"gn-color gn-color--red\">red</span> word",
        "<span class=\"gn-color gn-color--blue_background\">whole line</span>",
        "<span class=\"gn-color gn-color--red\">outer <span class=\"gn-color gn-color--green\">inner</span></span>",
        "literal {foo}(bar)",
        "{red}(already text)",
        "unbalanced <span class=\"gn-color gn-color--red\">smile :)</span>",
        // Heading anchors: look-alikes typed into a block, and ones that are not a trailing suffix.
        "ends like an anchor {#typed}",
        "{#alone}",
        "mid {#anchor} text",
        "escaped \\{#not}",
    ];

    const ANCHORS: [&str; 4] = [" {#Computer_usage}", " {#a} {#b}", "  {#x-y}", "\t{#tab}"];
    const COLORS: [BlockColor; 3] = [
        BlockColor::Red,
        BlockColor::YellowBackground,
        BlockColor::Gray,
    ];
    const TYPES: [BlockType; 13] = [
        BlockType::Text,
        BlockType::Heading1,
        BlockType::Heading3,
        BlockType::Heading6,
        BlockType::Todo,
        BlockType::Bulleted,
        BlockType::Numbered,
        BlockType::Toggle,
        BlockType::Quote,
        BlockType::Callout,
        BlockType::Divider,
        BlockType::Code,
        BlockType::Table,
    ];

    fn pick<T: Copy>(choices: &[T], next: &mut Rng) -> T {
        let index = (next.next() * choices.len() as f64).floor() as usize;
        choices[index.min(choices.len() - 1)]
    }

    fn heading_anchor(block_type: BlockType, next: &mut Rng) -> Option<String> {
        if block_type.heading_level().is_none() || next.next() <= 0.5 {
            return None;
        }
        Some(pick(&ANCHORS, next).to_string())
    }

    fn make_blocks(next: &mut Rng, count: usize) -> Vec<Block> {
        let mut blocks: Vec<Block> = Vec::new();
        let mut previous_depth = 0i32;
        for index in 0..count {
            let block_type = pick(&TYPES, next);
            let html = pick(&INLINE, next);
            // The editor's own depth rules, so the generator explores documents it can actually
            // produce: at most one level deeper than the block above, and the FIRST block never
            // indented. Generating outside that would test the parser's clamps rather than the seam.
            let depth = if index == 0 {
                0
            } else {
                ((next.next() * 3.0).floor() as i32).min(previous_depth + 1)
            };
            previous_depth = depth;
            let mut block = new_block(block_type, html);
            block.id = format!("b{index}");
            block.depth = Some(depth);
            if matches!(block_type, BlockType::Divider | BlockType::Table) {
                block.html = String::new();
            }
            if block_type == BlockType::Todo {
                block.checked = Some(next.next() > 0.5);
            }
            if block_type == BlockType::Toggle {
                block.collapsed = Some(next.next() > 0.5);
            }
            if matches!(block_type, BlockType::Toggle | BlockType::Callout) && next.next() > 0.5 {
                block.yfm = Some(Yfm {
                    kind: if block_type == BlockType::Toggle {
                        YfmKind::Cut
                    } else {
                        YfmKind::Note
                    },
                    quoted_title: true,
                    blank_before_body: usize::from(next.next() > 0.5),
                    blank_after_body: usize::from(next.next() > 0.5),
                });
                if block_type == BlockType::Callout {
                    block.callout_kind = Some("info".to_string());
                }
            }
            block.heading_anchor = heading_anchor(block_type, next);
            if block_type == BlockType::Code {
                block.html = "const a = 1;<br>const b = 2;".to_string();
            }
            if block_type == BlockType::Callout && next.next() > 0.5 {
                block.callout_kind = Some("warning".to_string());
            }
            // A block colour on a quarter of the blocks, including the types that cannot keep one —
            // dropping it there is exactly the asymmetry this test exists to catch.
            if next.next() > 0.75 {
                block.color = Some(pick(&COLORS, next));
            }
            if block_type == BlockType::Table {
                block.table = Some(TableData {
                    cells: vec![
                        vec!["a".to_string(), "bb".to_string()],
                        vec!["c".to_string(), "d".to_string()],
                    ],
                    header_row: Some(true),
                    ..TableData::default()
                });
            }
            blocks.push(block);
        }
        blocks
    }

    #[test]
    fn blocks_to_markdown_to_blocks_to_markdown_is_a_fixed_point() {
        for seed in 1..=20_000u64 {
            let mut next = Rng::new(seed as f64);
            let count = 1 + (next.next() * 8.0).floor() as usize;
            let blocks = make_blocks(&mut next, count);
            // A file ENTERS the editor by being parsed, so that is where the invariant starts: from a
            // parsed document, serializing must be a fixed point. Between hand-built blocks and their
            // first parse the model may normalise once and that is safe precisely because it SETTLES.
            let once = blocks_to_markdown(&markdown_to_blocks(&blocks_to_markdown(&blocks)));
            let twice = blocks_to_markdown(&markdown_to_blocks(&once));
            assert_eq!(
                twice, once,
                "seed {seed}\n--- once ---\n{once}\n--- twice ---\n{twice}"
            );
        }
    }

    #[test]
    fn never_calls_a_note_stable_unless_editing_it_leaves_the_file_alone() {
        for seed in 1..=20_000u64 {
            let mut next = Rng::new(seed as f64);
            let count = 1 + (next.next() * 8.0).floor() as usize;
            let markdown = blocks_to_markdown(&make_blocks(&mut next, count));
            if !is_round_trip_stable_markdown(&markdown) {
                continue;
            }
            // The guard's whole promise: a note it admits to the block surface is one the surface can
            // write back without changing anything the user did not edit.
            let written = blocks_to_markdown(&markdown_to_blocks(&markdown));
            assert_eq!(
                blocks_to_markdown(&markdown_to_blocks(&written)),
                written,
                "seed {seed}\n--- markdown ---\n{markdown}"
            );
        }
    }
}

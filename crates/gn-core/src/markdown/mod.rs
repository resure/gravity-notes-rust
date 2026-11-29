//! Inline HTML ↔ Markdown and blocks ↔ Markdown — the Rust port of `src/markdown/`.
//!
//! The two directions are hand-rolled scanners, not a CommonMark implementation, exactly like the
//! original: `from_markdown` recognises what `to_markdown` writes (so a note round-trips
//! byte-for-byte) and degrades everything else to plain paragraphs. `round_trip` is the safety guard
//! that refuses notes the block model cannot hold, so the editor opens them as raw source instead of
//! silently rewriting them.
//!
//! A block's content is an inline-HTML string, exactly like the original. The vocabulary emitted and
//! accepted by [`inline_markdown_to_html`] / [`inline_html_to_markdown`] is:
//!
//! | html | markdown |
//! | --- | --- |
//! | `<strong>` / `<b>` | `**…**` |
//! | `<em>` / `<i>` | `*…*` |
//! | `<s>` / `<strike>` / `<del>` | `~~…~~` |
//! | `<mark>` | `==…==` |
//! | `<ins>` | `++…++` |
//! | `<sub>` | `~…~` |
//! | `<sup>` | `^…^` |
//! | `<samp>` | `##…##` |
//! | `<code>` | `` `…` `` (fence widened to out-run an interior backtick) |
//! | `<a href="…" title="…" rel="noopener noreferrer">` | `[label](href "title")` |
//! | `<a href="…" data-autolink="" rel="noopener noreferrer">` | `<https://…>` |
//! | `<u>` | literal `<u>` (Markdown has no spelling for it) |
//! | `<br>` and `<div>`/`<p>` boundaries | a newline (soft break) |
//! | `<span class="wiki-link">[[Title]]</span>` | literal `[[Title]]` |
//! | `<span class="gn-color gn-color--red">…</span>` | `{red}(…)` |
//! | `<span class="gn-color gn-color--red_background">…</span>` | `{bg:red}(…)` |
//!
//! All other tags are dropped (their text is kept), matching the editor's sanitizer. Entities
//! (`&amp; &lt; &gt; &quot; &apos; &nbsp;` and numeric forms) are decoded to characters on the way
//! out and re-escaped on the way in.
//!
//! A block colour is written as a `{token}(line)` wrapper around every line of the block, and lifted
//! back by `color::lift_block_color` when every line carries the same one.

pub mod color;
pub mod from_markdown;
pub mod inline;
pub mod preview_inline;
pub mod round_trip;
pub mod to_markdown;

pub use color::{
    COLOR_CLASS, can_carry_color, color_class_for, color_from_class, color_from_token, color_token,
    lift_block_color, wrap_block_color,
};
pub use from_markdown::{empty_document, fence_opening, markdown_to_blocks};
pub use inline::{
    WIKI_LINK_CLASS, decode_entities, escape_html, escape_markdown_text, inline_html_to_code_text,
    inline_html_to_markdown, inline_html_to_text, inline_markdown_to_html, longest_run_of,
    match_yfm_mark,
};
pub use round_trip::{
    has_unsupported_markdown, is_round_trip_stable, is_round_trip_stable_markdown,
    take_parsed_blocks,
};
pub use to_markdown::{blocks_to_markdown, is_heading_anchor, render_table_lines};

pub(crate) use inline::is_ascii_punctuation as inline_punctuation;

// ---------------------------------------------------------------------------------------------
// Small JavaScript-semantics helpers shared by the scanners.
//
// The original is JavaScript: `.length` is UTF-16 code units, `\s` is a specific set (which includes
// the no-break space and the byte-order mark but not U+0085), and `String.prototype.trim` works on
// that same set. Getting these wrong shows up as off-by-one padding in tables and as lines the
// parser wrongly treats as blank, so they live in one place.
// ---------------------------------------------------------------------------------------------

/// JavaScript's `\s` character set.
pub(crate) fn is_js_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// `String.prototype.trimStart` under [`is_js_whitespace`].
pub(crate) fn js_trim_start(text: &str) -> &str {
    text.trim_start_matches(is_js_whitespace)
}

/// `String.prototype.trimEnd` under [`is_js_whitespace`].
pub(crate) fn js_trim_end(text: &str) -> &str {
    text.trim_end_matches(is_js_whitespace)
}

/// `String.prototype.trim` under [`is_js_whitespace`].
pub(crate) fn js_trim(text: &str) -> &str {
    js_trim_end(js_trim_start(text))
}

/// `String.prototype.length`: UTF-16 code units, which is what the original measures table columns
/// and `padEnd` widths in.
pub(crate) fn js_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `String.prototype.padEnd` to a UTF-16-code-unit width.
pub(crate) fn js_pad_end(text: &str, width: usize) -> String {
    let mut padded = text.to_string();
    let current = js_len(text);
    for _ in current..width {
        padded.push(' ');
    }
    padded
}

/// The char starting at byte `index`, or `None` when out of range or not on a boundary.
pub(crate) fn char_at(text: &str, index: usize) -> Option<char> {
    text.get(index..).and_then(|rest| rest.chars().next())
}

/// The char ending just before byte `index`.
pub(crate) fn char_before(text: &str, index: usize) -> Option<char> {
    text.get(..index).and_then(|head| head.chars().next_back())
}

/// `indexOf` from a byte offset.
pub(crate) fn find_from(haystack: &str, from: usize, needle: &str) -> Option<usize> {
    haystack
        .get(from..)
        .and_then(|rest| rest.find(needle))
        .map(|offset| from + offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_model::{
        Block, BlockColor, BlockType, ColumnAlign, ImageData, TableData, new_block,
    };

    fn block(block_type: BlockType, html: &str) -> Block {
        let mut item = new_block(block_type, html);
        item.id = format!(
            "{}-{}",
            block_type.as_str(),
            html.chars().take(8).collect::<String>()
        );
        item
    }

    fn depth(mut item: Block, value: i32) -> Block {
        item.depth = Some(value);
        item
    }

    fn checked(mut item: Block, value: bool) -> Block {
        item.checked = Some(value);
        item
    }

    fn collapsed(mut item: Block, value: bool) -> Block {
        item.collapsed = Some(value);
        item
    }

    fn colored(mut item: Block, value: BlockColor) -> Block {
        item.color = Some(value);
        item
    }

    fn with_table(mut item: Block, cells: Vec<Vec<&str>>, header_row: bool) -> Block {
        item.table = Some(TableData {
            cells: cells
                .into_iter()
                .map(|row| row.into_iter().map(str::to_string).collect())
                .collect(),
            header_row: Some(header_row),
            header_column: None,
            ..TableData::default()
        });
        item
    }

    fn with_image(mut item: Block, image: ImageData) -> Block {
        item.image = Some(image);
        item
    }

    /// The shape assertions care about — ids are minted fresh on every parse, and formatting memory
    /// (`blankBefore`, a table's `pad`/`widths`) records how the SOURCE TEXT was laid out, so the
    /// original's `shape()` deliberately excludes them. They are checked by the Markdown fixed point
    /// in [`expect_round_trip`], which is the property that actually protects the user's file.
    #[derive(Debug, PartialEq)]
    struct Shape {
        block_type: BlockType,
        html: String,
        depth: i32,
        checked: Option<bool>,
        collapsed: Option<bool>,
        table: Option<ShapeTable>,
        image: Option<ImageData>,
    }

    #[derive(Debug, PartialEq)]
    struct ShapeTable {
        cells: Vec<Vec<String>>,
        header_row: Option<bool>,
        header_column: Option<bool>,
        align: Option<Vec<Option<ColumnAlign>>>,
    }

    impl Shape {
        fn at_depth(mut self, value: i32) -> Self {
            self.depth = value;
            self
        }

        fn checked(mut self, value: bool) -> Self {
            self.checked = Some(value);
            self
        }

        fn image(mut self, image: ImageData) -> Self {
            self.image = Some(image);
            self
        }
    }

    fn sh(block_type: BlockType, html: &str) -> Shape {
        Shape {
            block_type,
            html: html.to_string(),
            depth: 0,
            checked: None,
            collapsed: None,
            table: None,
            image: None,
        }
    }

    fn shape(blocks: &[Block]) -> Vec<Shape> {
        blocks
            .iter()
            .map(|item| Shape {
                block_type: item.block_type,
                html: item.html.clone(),
                depth: item.depth_or_zero(),
                checked: item.checked,
                collapsed: item.collapsed,
                table: item.table.as_ref().map(|table| ShapeTable {
                    cells: table.cells.clone(),
                    header_row: table.header_row,
                    header_column: table.header_column,
                    align: table.align.clone(),
                }),
                image: item.image.clone(),
            })
            .collect()
    }

    /// Blocks → Markdown → blocks must be a fixed point.
    fn expect_round_trip(blocks: &[Block]) {
        let markdown = blocks_to_markdown(blocks);
        assert_eq!(
            shape(&markdown_to_blocks(&markdown)),
            shape(blocks),
            "blocks\n{blocks:#?}"
        );
        // And the Markdown itself must be stable, so a load/save cycle never rewrites the file.
        assert_eq!(
            blocks_to_markdown(&markdown_to_blocks(&markdown)),
            markdown,
            "markdown"
        );
    }

    fn stable(markdown: &str) {
        assert_eq!(
            blocks_to_markdown(&markdown_to_blocks(markdown)),
            markdown,
            "source\n{markdown}"
        );
    }

    // ---- YFM containers -------------------------------------------------------------------

    #[test]
    fn refuses_a_nested_document_whose_depth_the_editor_would_clamp() {
        let blocks: Vec<Block> = (0..9)
            .map(|level| {
                collapsed(
                    depth(block(BlockType::Toggle, &format!("Title {level}")), level),
                    false,
                )
            })
            .collect();
        let source = blocks_to_markdown(&blocks);
        let parsed = markdown_to_blocks(&source);
        assert_eq!(parsed.last().map(Block::depth_or_zero), Some(8));
        assert!(!is_round_trip_stable_markdown(&source));
    }

    #[test]
    fn does_not_mistake_inline_code_examples_for_unsupported_directives() {
        assert!(is_round_trip_stable_markdown(
            "Write `{% note info %}` and `{#anchor}` as code."
        ));
    }

    #[test]
    fn keeps_the_complete_original_spelling_of_yfm_containers() {
        let sources = [
            "{% note info \"Title\" %}\n\nBody with [[Note]].\n\n{% endnote %}",
            "{% note warning %}\nBody\n{% endnote %}",
            "{% cut \"Details\" %}\n\n- first\n- second\n\n{% endcut %}",
            "{% cut \"\" %}\n{% endcut %}",
            "{% cut \"Outer\" %}\n\n{% note tip \"Inner\" %}\n\nBody\n\n{% endnote %}\n\n{% endcut %}",
            "{% note alert \"Code\" %}\n\n```text\n{% endnote %}\n```\n\n{% endnote %}",
        ];
        for source in sources {
            let parsed = markdown_to_blocks(source);
            let expected = if source.starts_with("{% cut") {
                BlockType::Toggle
            } else {
                BlockType::Callout
            };
            assert_eq!(parsed[0].block_type, expected, "source\n{source}");
            assert_eq!(blocks_to_markdown(&parsed), source, "source\n{source}");
            assert!(is_round_trip_stable_markdown(source), "source\n{source}");
        }
    }

    #[test]
    fn uses_source_for_unsupported_structure() {
        for source in [
            "{% note info \"Unclosed\" %}\nBody",
            "{% cut \"Unclosed\" %}\nBody",
            "{% list tabs %}\n- Tab\n\n  Body\n{% endlist %}",
            "# Heading {#anchor} with text after",
            "Paragraph {#anchor}",
            "- Item {#anchor}",
            "#|\n|| a | b ||\n|| c | d ||\n|#",
            "Term\n: Definition",
            "Setext title\n===",
            "[docs]: https://example.com\n\nRead [docs].",
            "[^1]: Footnote body\n\nText[^1].",
        ] {
            assert!(
                !is_round_trip_stable_markdown(source),
                "should be unsupported\n{source}"
            );
        }
    }

    #[test]
    fn treats_a_no_break_space_ending_a_line_as_layout() {
        for source in [
            "- item\u{a0}\n- next",
            "para\u{a0}\n\nnext",
            "# Title\u{a0}",
        ] {
            assert!(is_round_trip_stable_markdown(source), "source\n{source}");
        }
    }

    #[test]
    fn pads_a_code_span_on_both_ends_when_it_needs_padding() {
        for (html, written) in [
            ("<code>```html</code>", "```` ```html ````"),
            ("<code>```</code>", "```` ``` ````"),
            ("<code> x </code>", "`  x  `"),
        ] {
            assert_eq!(inline_html_to_markdown(html), written);
            assert_eq!(inline_markdown_to_html(written), html);
        }
    }

    #[test]
    fn reads_a_line_starting_with_a_backtick_run_that_holds_inline_code_as_prose() {
        let source = "Strip the fence:\n```` ```json ```` and the rest.\n\nAfter.";
        assert_eq!(
            markdown_to_blocks(source)
                .iter()
                .map(|item| item.block_type)
                .collect::<Vec<_>>(),
            vec![BlockType::Text, BlockType::Text]
        );
        assert!(is_round_trip_stable_markdown(source));
    }

    #[test]
    fn accepts_a_normalisation_that_keeps_the_meaning() {
        for source in [
            "- a\n  * nested\n  * more",
            "line one\\\nline two",
            "> **Bold**\\\n> \\\n> after",
        ] {
            assert!(is_round_trip_stable_markdown(source), "source\n{source:?}");
        }
    }

    #[test]
    fn reads_a_code_fence_inside_a_quote_as_code_not_structure() {
        assert!(!has_unsupported_markdown(
            "> ```md\n> [^1]: inside code\n> ```"
        ));
        assert!(has_unsupported_markdown("> [^1]: a real definition"));
    }

    #[test]
    fn keeps_literal_look_alikes_of_unsupported_structure_in_blocks() {
        for source in [
            "\\[\\^1\\]: Escaped footnote text\n\nText.",
            "Term\n\\: Not a definition",
            "```md\n[^1]: inside code\n```",
        ] {
            assert!(is_round_trip_stable_markdown(source), "source\n{source}");
        }
    }

    // ---- heading anchors ------------------------------------------------------------------

    #[test]
    fn heading_anchor_sources_round_trip_verbatim() {
        for source in [
            "## Computer usage {#Computer_usage}",
            "# Title {#a} {#b}",
            "### Spaced  {#x-y}",
            "## {#only-anchor}",
            "## **Bold** title {#bold}\n\nBody",
            "- nested\n\n  #### Deep {#deep}",
        ] {
            let parsed = markdown_to_blocks(source);
            assert!(
                parsed.iter().any(|item| item.heading_anchor.is_some()),
                "source\n{source}"
            );
            assert_eq!(blocks_to_markdown(&parsed), source, "source\n{source}");
            assert!(is_round_trip_stable_markdown(source), "source\n{source}");
        }
    }

    #[test]
    fn holds_the_anchor_apart_from_the_editable_title() {
        let parsed = markdown_to_blocks("## Computer usage {#Computer_usage}");
        let heading = &parsed[0];
        assert_eq!(heading.block_type, BlockType::Heading2);
        assert_eq!(heading.html, "Computer usage");
        assert_eq!(
            heading.heading_anchor.as_deref(),
            Some(" {#Computer_usage}")
        );
    }

    #[test]
    fn keeps_the_anchor_through_a_title_edit_and_a_level_change() {
        let mut heading = markdown_to_blocks("## Old {#id}").remove(0);
        heading.html = "New <em>title</em>".to_string();
        assert_eq!(
            blocks_to_markdown(&[heading.clone()]),
            "## New *title* {#id}"
        );
        let mut level_changed = heading.clone();
        level_changed.block_type = BlockType::Heading4;
        assert_eq!(
            blocks_to_markdown(&[level_changed]),
            "#### New *title* {#id}"
        );
        let mut emptied = heading;
        emptied.html = String::new();
        assert_eq!(blocks_to_markdown(&[emptied]), "## {#id}");
    }

    #[test]
    fn keeps_the_anchor_on_the_first_line_of_a_heading_with_a_soft_break() {
        let source = "## First {#id}\n   second";
        let heading = markdown_to_blocks(source).remove(0);
        assert_eq!(heading.html, "First<br>second");
        assert_eq!(blocks_to_markdown(&[heading]), source);
    }

    #[test]
    fn writes_the_anchor_after_a_block_colour() {
        let source = "## {red}(Red) {#red}";
        let heading = markdown_to_blocks(source).remove(0);
        assert_eq!(heading.html, "Red");
        assert_eq!(heading.color, Some(BlockColor::Red));
        assert_eq!(heading.heading_anchor.as_deref(), Some(" {#red}"));
        assert_eq!(blocks_to_markdown(&[heading]), source);
    }

    #[test]
    fn does_not_write_an_anchor_once_the_heading_turns_into_another_type() {
        for block_type in [
            BlockType::Text,
            BlockType::Bulleted,
            BlockType::Quote,
            BlockType::Callout,
            BlockType::Toggle,
        ] {
            let mut heading = markdown_to_blocks("## Title {#id}").remove(0);
            heading.block_type = block_type;
            let written = blocks_to_markdown(&[heading]);
            assert!(!written.contains("{#id}"), "written\n{written}");
            assert!(
                markdown_to_blocks(&written)[0].heading_anchor.is_none(),
                "type {block_type:?} written\n{written}"
            );
        }
    }

    #[test]
    fn refuses_an_anchor_field_that_is_not_one() {
        for anchor in ["{#no-space}", " {#a}\n# injected", " {#a} tail", " {# }"] {
            let mut heading = block(BlockType::Heading2, "Title");
            heading.heading_anchor = Some(anchor.to_string());
            assert_eq!(
                blocks_to_markdown(&[heading]),
                "## Title",
                "anchor {anchor:?}"
            );
        }
    }

    #[test]
    fn settles_a_typed_anchor_look_alike_as_the_anchor_it_is_in_yfm() {
        let written = blocks_to_markdown(&[block(BlockType::Heading2, "Typed {#x}")]);
        assert_eq!(written, "## Typed {#x}");
        assert_eq!(blocks_to_markdown(&markdown_to_blocks(&written)), written);
    }

    // ---- inline HTML → Markdown -----------------------------------------------------------

    #[test]
    fn preserves_the_yfm_inline_spelling() {
        for (source, html) in [
            ("==highlight==", "<mark>highlight</mark>"),
            ("++underlined++", "<ins>underlined</ins>"),
            ("H~2~O", "H<sub>2</sub>O"),
            ("x^2^", "x<sup>2</sup>"),
            ("##monospace##", "<samp>monospace</samp>"),
            (
                "==**bold** and [[Note]]==",
                "<mark><strong>bold</strong> and <span class=\"wiki-link\">[[Note]]</span></mark>",
            ),
        ] {
            assert_eq!(inline_markdown_to_html(source), html);
            assert_eq!(inline_html_to_markdown(html), source);
            assert_eq!(blocks_to_markdown(&markdown_to_blocks(source)), source);
            assert!(is_round_trip_stable_markdown(source));
        }
    }

    #[test]
    fn does_not_turn_literal_text_into_formatting_on_reload() {
        for text in [
            "==literal==",
            "++literal++",
            "##literal##",
            "~literal~",
            "^literal^",
        ] {
            let written = inline_html_to_markdown(text);
            assert_eq!(inline_markdown_to_html(&written), text, "text {text:?}");
        }
    }

    #[test]
    fn writes_literal_text_so_it_reloads_unchanged() {
        for text in [
            "==a ==b==",
            "++a ++b++",
            "##a ##b##",
            "==x===",
            "x `==a` b==",
        ] {
            let written = inline_html_to_markdown(text);
            assert_eq!(inline_markdown_to_html(&written), text, "text {text:?}");
            assert_eq!(
                inline_html_to_markdown(&inline_markdown_to_html(&written)),
                written,
                "text {text:?}"
            );
        }
    }

    #[test]
    fn keeps_a_code_span_inside_a_highlight_intact() {
        let html = "<mark>use <code>a==b</code></mark>";
        let written = inline_html_to_markdown(html);
        assert_eq!(written, "==use `a==b`==");
        assert_eq!(inline_markdown_to_html(&written), html);
    }

    #[test]
    fn merges_adjacent_identical_spans() {
        for (html, markdown, reloaded) in [
            ("<mark>a</mark><mark>b</mark>", "==ab==", "<mark>ab</mark>"),
            ("<ins>a</ins><ins>b</ins>", "++ab++", "<ins>ab</ins>"),
            (
                "<strong>a</strong><strong>b</strong>",
                "**ab**",
                "<strong>ab</strong>",
            ),
        ] {
            assert_eq!(inline_html_to_markdown(html), markdown);
            assert_eq!(inline_markdown_to_html(markdown), reloaded);
        }
    }

    #[test]
    fn keeps_a_literal_marker_touching_a_span_outside_it() {
        for html in [
            "x<sub>2</sub>~",
            "~<sub>2</sub>",
            "a=<mark>b</mark>=c",
            "^<sup>2</sup>^",
        ] {
            assert_eq!(
                inline_markdown_to_html(&inline_html_to_markdown(html)),
                html,
                "html {html:?}"
            );
        }
    }

    #[test]
    fn maps_the_editor_allowlist_to_its_markdown_spelling() {
        assert_eq!(inline_html_to_markdown("<strong>bold</strong>"), "**bold**");
        assert_eq!(inline_html_to_markdown("<b>bold</b>"), "**bold**");
        assert_eq!(inline_html_to_markdown("<em>it</em>"), "*it*");
        assert_eq!(inline_html_to_markdown("<s>gone</s>"), "~~gone~~");
        assert_eq!(inline_html_to_markdown("<code>x = 1</code>"), "`x = 1`");
    }

    #[test]
    fn keeps_u_as_literal_html_which_markdown_has_no_spelling_for() {
        assert_eq!(inline_html_to_markdown("<u>under</u>"), "<u>under</u>");
        assert_eq!(inline_markdown_to_html("<u>under</u>"), "<u>under</u>");
    }

    #[test]
    fn writes_links_angle_bracketing_destinations_that_contain_spaces() {
        assert_eq!(
            inline_html_to_markdown("<a href=\"https://x.dev\">site</a>"),
            "[site](https://x.dev)"
        );
        assert_eq!(
            inline_html_to_markdown("<a href=\"a b.md\">f</a>"),
            "[f](<a b.md>)"
        );
    }

    #[test]
    fn treats_br_and_browser_normalised_wrappers_as_soft_breaks() {
        assert_eq!(inline_html_to_markdown("one<br>two"), "one\ntwo");
        assert_eq!(
            inline_html_to_markdown("<div>one</div><div>two</div>"),
            "one\ntwo"
        );
        assert_eq!(inline_markdown_to_html("one\ntwo"), "one<br>two");
    }

    #[test]
    fn escapes_text_that_would_otherwise_read_back_as_syntax() {
        assert_eq!(inline_html_to_markdown("2 * 3 * 4"), "2 \\* 3 \\* 4");
        assert_eq!(inline_markdown_to_html("2 \\* 3 \\* 4"), "2 * 3 * 4");
        assert_eq!(inline_html_to_markdown("a [b] c"), "a \\[b\\] c");
    }

    #[test]
    fn leaves_a_lone_tilde_alone_but_escapes_the_run_that_would_open_strikethrough() {
        assert_eq!(
            inline_html_to_markdown("about ~4 min, ~$20"),
            "about ~4 min, ~$20"
        );
        assert_eq!(
            inline_markdown_to_html("about ~4 min, ~$20"),
            "about ~4 min, ~$20"
        );
        assert_eq!(
            inline_html_to_markdown("literal ~~tildes~~ here"),
            "literal \\~\\~tildes\\~\\~ here"
        );
        assert_eq!(
            inline_markdown_to_html("literal \\~\\~tildes\\~\\~ here"),
            "literal ~~tildes~~ here"
        );
        assert_eq!(inline_html_to_markdown("<s>gone</s>"), "~~gone~~");
        assert_eq!(inline_markdown_to_html("~~gone~~"), "<s>gone</s>");
    }

    #[test]
    fn leaves_snake_case_alone() {
        assert_eq!(inline_html_to_markdown("some_long_name"), "some_long_name");
        assert_eq!(inline_markdown_to_html("some_long_name"), "some_long_name");
    }

    #[test]
    fn does_not_escape_inside_code_spans() {
        assert_eq!(inline_html_to_markdown("<code>a * b</code>"), "`a * b`");
        assert_eq!(inline_markdown_to_html("`a * b`"), "<code>a * b</code>");
    }

    #[test]
    fn decodes_entities_on_the_way_out_and_re_escapes_on_the_way_in() {
        assert_eq!(inline_html_to_markdown("a &amp; b &lt;c&gt;"), "a & b <c>");
        assert_eq!(inline_markdown_to_html("a & b <c>"), "a &amp; b &lt;c&gt;");
    }

    #[test]
    fn writes_wiki_links_verbatim() {
        assert_eq!(
            inline_html_to_markdown("see [[Other Note]] now"),
            "see [[Other Note]] now"
        );
        assert_eq!(
            inline_markdown_to_html("see [[Other Note]] now"),
            "see <span class=\"wiki-link\">[[Other Note]]</span> now"
        );
        assert_eq!(
            inline_html_to_markdown("see <span class=\"wiki-link\">[[Other Note]]</span> now"),
            "see [[Other Note]] now"
        );
        assert_eq!(
            inline_html_to_markdown("an [aside] here"),
            "an \\[aside\\] here"
        );
        assert_eq!(
            inline_markdown_to_html("empty \\[\\[\\]\\] brackets"),
            "empty [[]] brackets"
        );
        assert_eq!(
            inline_markdown_to_html("see \\[\\[Other Note\\]\\] now"),
            "see [[Other Note]] now"
        );
    }

    #[test]
    fn escapes_a_backslash_only_where_it_would_be_read_as_one() {
        assert_eq!(
            inline_html_to_markdown("$e^{i\\pi}$ and \\d+ and C:\\Users"),
            "$e^{i\\pi}$ and \\d+ and C:\\Users"
        );
        for text in ["escaped \\* star", "trailing \\", "both \\\\ and \\* here"] {
            assert_eq!(
                inline_markdown_to_html(&inline_html_to_markdown(text)),
                text,
                "text {text:?}"
            );
        }
        assert_eq!(inline_html_to_markdown("trailing \\"), "trailing \\\\");
    }

    #[test]
    fn reads_and_writes_a_colour_and_leaves_unknown_tokens_as_text() {
        assert_eq!(
            inline_markdown_to_html("a {red}(warm) word"),
            "a <span class=\"gn-color gn-color--red\">warm</span> word"
        );
        assert_eq!(
            inline_html_to_markdown("a <span class=\"gn-color gn-color--red\">warm</span> word"),
            "a {red}(warm) word"
        );
        assert_eq!(
            inline_markdown_to_html("{bg:yellow}(lit)"),
            "<span class=\"gn-color gn-color--yellow_background\">lit</span>"
        );
        assert_eq!(
            inline_html_to_markdown(
                "<span class=\"gn-color gn-color--yellow_background\">lit</span>"
            ),
            "{bg:yellow}(lit)"
        );
        assert_eq!(
            inline_markdown_to_html("{red}(a **bold** bit)"),
            "<span class=\"gn-color gn-color--red\">a <strong>bold</strong> bit</span>"
        );
        assert_eq!(
            inline_markdown_to_html("a {foo}(bar) token"),
            "a {foo}(bar) token"
        );
    }

    #[test]
    fn renders_angle_autolinks_as_links_and_writes_them_back_the_same_way() {
        assert_eq!(
            inline_markdown_to_html("see <https://example.com/a> now"),
            "see <a href=\"https://example.com/a\" data-autolink=\"\" rel=\"noopener noreferrer\">https://example.com/a</a> now"
        );
        assert_eq!(
            inline_html_to_markdown(
                "see <a href=\"https://example.com/a\" data-autolink=\"\" rel=\"noopener noreferrer\">https://example.com/a</a> now"
            ),
            "see <https://example.com/a> now"
        );
        assert_eq!(
            inline_html_to_markdown(
                "<a href=\"https://example.com/a\" data-autolink=\"\">https://example.com/abcd</a>"
            ),
            "[https://example.com/abcd](https://example.com/a)"
        );
        assert_eq!(
            inline_html_to_markdown("<a href=\"https://x.dev\">https://x.dev</a>"),
            "[https://x.dev](https://x.dev)"
        );
        assert_eq!(
            inline_markdown_to_html("<javascript:alert(1)>"),
            "&lt;javascript:alert(1)&gt;"
        );
    }

    #[test]
    fn parses_nested_emphasis() {
        assert_eq!(
            inline_markdown_to_html("**bold *and italic***"),
            "<strong>bold <em>and italic</em></strong>"
        );
    }

    // ---- blocks → Markdown ----------------------------------------------------------------

    #[test]
    fn writes_each_block_type_in_its_portable_spelling() {
        let markdown = blocks_to_markdown(&[
            block(BlockType::Heading1, "Title"),
            block(BlockType::Text, "A paragraph."),
            block(BlockType::Bulleted, "one"),
            block(BlockType::Bulleted, "two"),
            block(BlockType::Numbered, "first"),
            block(BlockType::Numbered, "second"),
            checked(block(BlockType::Todo, "done"), true),
            block(BlockType::Todo, "todo"),
            block(BlockType::Quote, "quoted"),
            block(BlockType::Callout, "noted"),
            block(BlockType::Divider, ""),
            block(BlockType::Code, "const x = 1"),
        ]);
        assert_eq!(
            markdown,
            [
                "# Title",
                "",
                "A paragraph.",
                "",
                "- one",
                "- two",
                "1. first",
                "2. second",
                "- [x] done",
                "- [ ] todo",
                "",
                "> quoted",
                "",
                "> [!note] noted",
                "",
                "---",
                "",
                "```",
                "const x = 1",
                "```",
            ]
            .join("\n")
        );
    }

    #[test]
    fn numbers_each_depth_independently_and_restarts_after_an_interruption() {
        let markdown = blocks_to_markdown(&[
            block(BlockType::Numbered, "one"),
            depth(block(BlockType::Numbered, "one.a"), 1),
            depth(block(BlockType::Numbered, "one.b"), 1),
            block(BlockType::Numbered, "two"),
            block(BlockType::Text, "break"),
            block(BlockType::Numbered, "fresh"),
        ]);
        assert_eq!(
            markdown,
            [
                "1. one",
                "  1. one.a",
                "  2. one.b",
                "2. two",
                "",
                "break",
                "",
                "1. fresh",
            ]
            .join("\n")
        );
    }

    #[test]
    fn writes_a_toggle_as_details_carrying_collapsed_state_and_subtree() {
        let markdown = blocks_to_markdown(&[
            collapsed(block(BlockType::Toggle, "Summary"), true),
            depth(block(BlockType::Text, "hidden child"), 1),
            block(BlockType::Text, "after"),
        ]);
        assert_eq!(
            markdown,
            [
                "<details>",
                "<summary>Summary</summary>",
                "",
                "hidden child",
                "",
                "</details>",
                "",
                "after",
            ]
            .join("\n")
        );
        assert!(
            blocks_to_markdown(&[collapsed(block(BlockType::Toggle, "Open"), false)])
                .contains("<details open>")
        );
    }

    #[test]
    fn writes_a_gfm_table_and_an_empty_header_row_when_the_table_has_no_header() {
        let with_header = blocks_to_markdown(&[with_table(
            block(BlockType::Table, ""),
            vec![vec!["a", "b"], vec!["1", "2"]],
            true,
        )]);
        assert_eq!(
            with_header,
            ["| a | b |", "| --- | --- |", "| 1 | 2 |"].join("\n")
        );
        let headerless = blocks_to_markdown(&[with_table(
            block(BlockType::Table, ""),
            vec![vec!["1", "2"]],
            false,
        )]);
        assert_eq!(
            headerless,
            ["|  |  |", "| --- | --- |", "| 1 | 2 |"].join("\n")
        );
    }

    // ---- Markdown → blocks ----------------------------------------------------------------

    #[test]
    fn reads_the_block_types_back() {
        assert_eq!(
            shape(&markdown_to_blocks(
                "# Title\n\ntext\n\n- item\n\n1. one\n\n- [x] done"
            )),
            vec![
                sh(BlockType::Heading1, "Title"),
                sh(BlockType::Text, "text"),
                sh(BlockType::Bulleted, "item"),
                sh(BlockType::Numbered, "one"),
                sh(BlockType::Todo, "done").checked(true),
            ]
        );
    }

    #[test]
    fn reads_every_heading_level_and_stops_where_commonmark_does() {
        assert_eq!(
            markdown_to_blocks("#### four")[0].block_type,
            BlockType::Heading4
        );
        assert_eq!(
            markdown_to_blocks("##### five")[0].block_type,
            BlockType::Heading5
        );
        assert_eq!(
            markdown_to_blocks("###### six")[0].block_type,
            BlockType::Heading6
        );
        // Seven hashes is not a heading in CommonMark — it is a paragraph that starts with them.
        assert_eq!(
            markdown_to_blocks("####### seven")[0].block_type,
            BlockType::Text
        );
    }

    #[test]
    fn normalises_four_space_nesting_to_one_level_per_step() {
        let depths: Vec<i32> = markdown_to_blocks("- one\n    - two\n        - three")
            .iter()
            .map(Block::depth_or_zero)
            .collect();
        assert_eq!(depths, vec![0, 1, 2]);
    }

    #[test]
    fn folds_a_wrapped_paragraph_into_one_block_but_splits_on_a_blank_line() {
        assert_eq!(
            shape(&markdown_to_blocks("one\ntwo\n\nthree")),
            vec![
                sh(BlockType::Text, "one<br>two"),
                sh(BlockType::Text, "three"),
            ]
        );
    }

    #[test]
    fn keeps_an_indented_paragraph_after_a_blank_line_as_its_own_nested_block() {
        assert_eq!(
            shape(&markdown_to_blocks("- item\n\n  nested paragraph")),
            vec![
                sh(BlockType::Bulleted, "item"),
                sh(BlockType::Text, "nested paragraph").at_depth(1),
            ]
        );
    }

    #[test]
    fn reads_an_obsidian_callout_and_a_plain_quote_as_a_quote() {
        assert_eq!(
            shape(&markdown_to_blocks("> [!warning] careful")),
            vec![sh(BlockType::Callout, "careful")]
        );
        assert_eq!(
            shape(&markdown_to_blocks("> just quoted")),
            vec![sh(BlockType::Quote, "just quoted")]
        );
    }

    #[test]
    fn reads_fenced_code_verbatim_including_inner_markdown() {
        let blocks = markdown_to_blocks("```\n- not a list\n**not bold**\n```");
        assert_eq!(blocks[0].block_type, BlockType::Code);
        assert_eq!(blocks[0].html, "- not a list\n**not bold**");
    }

    #[test]
    fn reads_a_standalone_image_as_an_image_block() {
        assert_eq!(
            shape(&markdown_to_blocks("![a cat](Attachments/cat.png)")),
            vec![sh(BlockType::Image, "").image(ImageData {
                src: "Attachments/cat.png".to_string(),
                alt: Some("a cat".to_string()),
                width: None,
                height: None,
            })]
        );
    }

    #[test]
    fn yields_one_empty_paragraph_for_an_empty_note() {
        assert_eq!(
            shape(&markdown_to_blocks("")),
            vec![sh(BlockType::Text, "")]
        );
    }

    // ---- round trips ----------------------------------------------------------------------

    #[test]
    fn survives_a_document_using_every_block_type() {
        expect_round_trip(&[
            block(BlockType::Heading1, "Title"),
            // Links carry the editor sanitizer's `rel`, which is the canonical form the parser emits.
            block(
                BlockType::Text,
                "Intro with <strong>bold</strong> and <a href=\"https://x.dev\" rel=\"noopener noreferrer\">a link</a>.",
            ),
            block(BlockType::Heading2, "Section"),
            block(BlockType::Bulleted, "one"),
            depth(block(BlockType::Bulleted, "nested"), 1),
            block(BlockType::Numbered, "first"),
            block(BlockType::Numbered, "second"),
            checked(block(BlockType::Todo, "done"), true),
            checked(block(BlockType::Todo, "pending"), false),
            block(BlockType::Quote, "a quote"),
            block(BlockType::Callout, "a callout"),
            block(BlockType::Divider, ""),
            block(BlockType::Code, "if (a &lt; b) return"),
            with_image(
                block(BlockType::Image, ""),
                ImageData {
                    src: "Attachments/x.png".to_string(),
                    alt: Some("x".to_string()),
                    width: None,
                    height: None,
                },
            ),
            with_table(
                block(BlockType::Table, ""),
                vec![vec!["h1", "h2"], vec!["a", "b"]],
                true,
            ),
            block(BlockType::Text, "Trailing paragraph."),
        ]);
    }

    #[test]
    fn survives_a_collapsed_toggle_with_a_nested_subtree() {
        expect_round_trip(&[
            block(BlockType::Text, "before"),
            collapsed(block(BlockType::Toggle, "Summary"), true),
            depth(block(BlockType::Bulleted, "child one"), 1),
            depth(block(BlockType::Bulleted, "grandchild"), 2),
            depth(
                collapsed(block(BlockType::Toggle, "Nested toggle"), false),
                1,
            ),
            depth(block(BlockType::Text, "deep child"), 2),
            block(BlockType::Text, "after"),
        ]);
    }

    #[test]
    fn survives_text_that_looks_like_markdown_syntax() {
        expect_round_trip(&[
            block(BlockType::Text, "2 * 3 * 4 = 24"),
            block(BlockType::Text, "a [bracketed] word"),
            // Wiki links come back wearing their style-only wrapper, which the serializer drops again
            // — the bytes on disk are the literal Obsidian form either way.
            block(
                BlockType::Text,
                "a link to <span class=\"wiki-link\">[[Another Note]]</span> and to <span class=\"wiki-link\">[[Folder/Deep Note|an alias]]</span>",
            ),
            block(BlockType::Text, "backtick ` and tilde ~ and hash # here"),
            block(BlockType::Text, "snake_case_name"),
        ]);
    }

    #[test]
    fn survives_wiki_links_in_the_awkward_inline_positions() {
        expect_round_trip(&[
            block(
                BlockType::Text,
                "<strong>bold <span class=\"wiki-link\">[[Target]]</span> word</strong>",
            ),
            block(
                BlockType::Text,
                "<em><span class=\"wiki-link\">[[Target]]</span></em>",
            ),
            block(
                BlockType::Text,
                "<code>[[Not a link]]</code> but <span class=\"wiki-link\">[[Target]]</span>",
            ),
        ]);
    }

    #[test]
    fn survives_a_resized_image() {
        expect_round_trip(&[
            with_image(
                block(BlockType::Image, ""),
                ImageData {
                    src: "Attachments/a.png".to_string(),
                    alt: Some("A".to_string()),
                    width: Some(600.0),
                    height: None,
                },
            ),
            with_image(
                block(BlockType::Image, ""),
                ImageData {
                    src: "Attachments/b.png".to_string(),
                    alt: None,
                    width: Some(320.0),
                    height: Some(240.0),
                },
            ),
            with_image(
                block(BlockType::Image, ""),
                ImageData {
                    src: "Attachments/c.png".to_string(),
                    alt: None,
                    width: None,
                    height: None,
                },
            ),
        ]);
    }

    #[test]
    fn survives_soft_breaks_inside_every_kind_of_block() {
        expect_round_trip(&[
            block(BlockType::Text, "one<br>two"),
            block(BlockType::Bulleted, "item<br>continued"),
            block(BlockType::Quote, "quoted<br>across lines"),
            block(BlockType::Callout, "called<br>out"),
        ]);
    }

    #[test]
    fn survives_a_headerless_table_and_one_with_pipes_in_its_cells() {
        expect_round_trip(&[with_table(
            block(BlockType::Table, ""),
            vec![vec!["1", "2"]],
            false,
        )]);
        expect_round_trip(&[with_table(
            block(BlockType::Table, ""),
            vec![vec!["a | b", "c"]],
            false,
        )]);
    }

    #[test]
    fn survives_a_header_row_whose_cells_are_all_empty() {
        expect_round_trip(&[with_table(
            block(BlockType::Table, ""),
            vec![vec!["", ""], vec!["c", "d"]],
            true,
        )]);
    }

    #[test]
    fn survives_code_containing_a_fence() {
        expect_round_trip(&[block(BlockType::Code, "```\nnested\n```")]);
    }

    #[test]
    fn keeps_a_deliberate_blank_row_and_an_empty_note_empty() {
        let note = ["one", "", "&nbsp;", "", "two"].join("\n");
        assert_eq!(
            markdown_to_blocks(&note)
                .iter()
                .map(|item| item.html.clone())
                .collect::<Vec<_>>(),
            vec!["one", "", "two"]
        );
        assert_eq!(blocks_to_markdown(&markdown_to_blocks(&note)), note);
        assert_eq!(blocks_to_markdown(&markdown_to_blocks("")), "");
    }

    #[test]
    fn survives_a_block_colour_including_one_wrapped_across_lines() {
        expect_round_trip(&[
            colored(block(BlockType::Text, "coloured"), BlockColor::Red),
            colored(
                block(BlockType::Heading2, "headed"),
                BlockColor::BlueBackground,
            ),
            colored(block(BlockType::Bulleted, "one<br>two"), BlockColor::Green),
            colored(
                block(BlockType::Callout, "called out"),
                BlockColor::YellowBackground,
            ),
        ]);
    }

    #[test]
    fn drops_a_colour_from_the_blocks_that_have_no_text_to_carry_it() {
        let blocks = [
            colored(block(BlockType::Code, "const a = 1;"), BlockColor::Red),
            colored(block(BlockType::Divider, ""), BlockColor::Red),
        ];
        let once = blocks_to_markdown(&blocks);
        assert_eq!(blocks_to_markdown(&markdown_to_blocks(&once)), once);
        assert_eq!(
            markdown_to_blocks(&once)
                .iter()
                .map(|item| item.color)
                .collect::<Vec<_>>(),
            vec![None, None]
        );
    }

    // ---- regressions: notes the serializer used to corrupt ---------------------------------

    #[test]
    fn keeps_consecutive_blank_lines_inside_a_fence() {
        stable("```\na = 1\n\n\nb = 2\n```");
    }

    #[test]
    fn keeps_tabs_and_trailing_whitespace_inside_a_fence() {
        stable("```\ndef f():\n\tif x:\n\t\treturn 1\n```");
        stable("```\na = 1   \n```");
    }

    #[test]
    fn keeps_line_breaks_when_a_paragraph_is_turned_into_code() {
        assert_eq!(
            blocks_to_markdown(&[block(BlockType::Code, "const a = 1;<br>const b = 2;")]),
            "```\nconst a = 1;\nconst b = 2;\n```"
        );
    }

    #[test]
    fn keeps_a_url_containing_parentheses() {
        stable("[Rust](https://en.wikipedia.org/wiki/Rust_(programming_language))");
        stable("[a](<my page.html>)");
    }

    #[test]
    fn keeps_an_attachment_reference_containing_a_space() {
        stable("![photo](<Attachments/a b.png>)");
    }

    #[test]
    fn keeps_two_adjacent_emphasis_spans_distinct() {
        stable("**a***b*");
        stable("*a***b**");
        assert_eq!(
            inline_markdown_to_html("**a***b*"),
            "<strong>a</strong><em>b</em>"
        );
        assert_eq!(
            inline_markdown_to_html("*a***b**"),
            "<em>a</em><strong>b</strong>"
        );
        // …without regressing the nested form, where the surplus marker closes the INNER span.
        assert_eq!(
            inline_markdown_to_html("**bold *and italic***"),
            "<strong>bold <em>and italic</em></strong>"
        );
    }

    #[test]
    fn widens_an_inline_code_fence_around_an_interior_backtick() {
        assert_eq!(inline_html_to_markdown("<code>a`b</code>"), "``a`b``");
        assert_eq!(inline_markdown_to_html("``a`b``"), "<code>a`b</code>");
    }

    #[test]
    fn keeps_an_emptied_out_list_item_heading_or_todo_as_its_own_block() {
        stable("-");
        stable("#");
        stable("- [ ]");
    }

    #[test]
    fn keeps_a_blank_line_inside_a_quote() {
        stable("> one\n>\n> two");
    }

    #[test]
    fn does_not_swallow_the_rest_of_the_note_after_an_unclosed_details() {
        stable("text\n\n<details>\n\nmore\n\nfinal");
    }

    // ---- round-trip guard -----------------------------------------------------------------

    #[test]
    fn guard_accepts_a_note_the_block_model_can_hold() {
        assert!(is_round_trip_stable_markdown(
            "# Title\n\nbody\n\n- one\n- two"
        ));
    }

    #[test]
    fn guard_rejects_notes_whoses_constructs_the_block_model_cannot_represent() {
        assert!(!is_round_trip_stable_markdown(
            "---\ntags: work\n---\n\nbody"
        ));
    }

    #[test]
    fn guard_holds_the_constructs_the_model_was_widened_to_carry() {
        assert!(is_round_trip_stable_markdown("```python\nx = 1\n```"));
        assert!(is_round_trip_stable_markdown("~~~\nx\n~~~"));
        assert!(is_round_trip_stable_markdown(
            "| a | b |\n| :--- | ---: |\n| x | y |"
        ));
        assert!(is_round_trip_stable_markdown(
            "| a  | bb |\n| -- | -- |\n| c  | d  |"
        ));
        assert!(is_round_trip_stable_markdown(
            "## Heading\n- tight list under it"
        ));
        assert!(is_round_trip_stable_markdown("- one\n\n- loose"));
        assert!(is_round_trip_stable_markdown("#### four\n\n###### six"));
        assert!(is_round_trip_stable_markdown("> [!warning] careful"));
        assert!(is_round_trip_stable_markdown("> [!tip]- folded"));
        assert!(is_round_trip_stable_markdown("2. two\n3. three"));
        assert!(is_round_trip_stable_markdown(
            "[x](https://a.dev \"Title\")"
        ));
        assert!(is_round_trip_stable_markdown(
            "![](Attachments/a.png =206x116)"
        ));
    }

    #[test]
    fn does_not_let_a_paragraph_line_be_read_back_as_another_kind_of_block() {
        let as_text =
            |text: &str| markdown_to_blocks(&blocks_to_markdown(&[block(BlockType::Text, text)]));
        // `>` lives HTML-escaped in a block's html, which is what the editor stores.
        for text in ["# not a heading", "- not a list", "&gt; not a quote", "---"] {
            let parsed = as_text(text);
            assert_eq!(parsed.len(), 1, "text {text:?}");
            assert_eq!(parsed[0].block_type, BlockType::Text, "text {text:?}");
            assert_eq!(parsed[0].html, text, "text {text:?}");
        }
        let soft = as_text("hello<br>- item");
        assert_eq!(soft.len(), 1);
        assert_eq!(soft[0].html, "hello<br>- item");
    }

    // ---- regressions: crashes and drops on the save path ----------------------------------

    #[test]
    fn leaves_an_out_of_range_numeric_entity_alone_instead_of_panicking() {
        assert_eq!(decode_entities("a &#999999999; b"), "a &#999999999; b");
        assert_eq!(decode_entities("a &#x110000; b"), "a &#x110000; b");
        assert_eq!(
            decode_entities("&#x10FFFF;"),
            char::from_u32(0x10ffff).expect("valid scalar").to_string()
        );
        assert_eq!(decode_entities("a &amp; b"), "a & b");
    }

    #[test]
    fn sizes_a_wide_table_without_panicking() {
        let rows = vec![vec!["x".to_string()]; 200_000];
        let mut table = block(BlockType::Table, "");
        table.table = Some(TableData {
            cells: rows,
            header_row: Some(false),
            header_column: Some(false),
            ..TableData::default()
        });
        let written = blocks_to_markdown(&[table]);
        assert!(!written.is_empty());
    }

    // ---- blocksToMarkdown — reused lines --------------------------------------------------

    #[test]
    fn re_renders_a_block_whose_context_changed_not_just_its_identity() {
        let blocks = markdown_to_blocks("1. one\n2. two\n\n- three");
        assert_eq!(blocks_to_markdown(&blocks), "1. one\n2. two\n\n- three");
        assert_eq!(blocks_to_markdown(&blocks[1..]), "1. two\n\n- three");
        let mut nested = blocks.clone();
        nested[2].depth = Some(1);
        assert_eq!(blocks_to_markdown(&nested), "1. one\n2. two\n\n  - three");
    }

    // ---- takeParsedBlocks -----------------------------------------------------------------

    #[test]
    fn hands_the_guards_parse_to_the_next_taker_of_the_same_note_once() {
        assert!(is_round_trip_stable_markdown("# one\n\ntwo"));
        assert!(take_parsed_blocks("# other").is_none());
        assert!(is_round_trip_stable_markdown("# one\n\ntwo"));
        let taken = take_parsed_blocks("# one\n\ntwo").expect("handed over");
        assert_eq!(
            taken.iter().map(|item| item.block_type).collect::<Vec<_>>(),
            vec![BlockType::Heading1, BlockType::Text]
        );
        assert!(take_parsed_blocks("# one\n\ntwo").is_none());
    }

    #[test]
    fn hands_nothing_over_for_a_note_the_editor_will_not_open_in_blocks() {
        assert!(!is_round_trip_stable_markdown("---\ntitle: x\n---\n\nbody"));
        assert!(take_parsed_blocks("---\ntitle: x\n---\n\nbody").is_none());
    }
}

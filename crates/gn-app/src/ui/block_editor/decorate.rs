//! `[[wiki link]]` display decoration — the editable counterpart of `NotePreview.withWikiLinks`.
//!
//! The note stores wiki links as literal text (`[[Title]]`), so the Markdown on disk stays
//! Obsidian-compatible. Rendering a chip is therefore a *display-only* transform: this module maps
//! the block's source text into the text the editor actually shapes, hiding the parts a reader
//! shouldn't see — the brackets, and the note name when an `|alias` supplies display text — and
//! returns the byte-offset maps the caret and hit-testing need to translate between the two.
//!
//! Nothing here mutates the document. Hidden ranges depend on where the caret is, which is why the
//! maps are part of the shaped-text cache key rather than of the document model.
//!
//! Ported from `blockEditor/wikiDecorate.ts`, with one deliberate difference: the original hides the
//! brackets even while the caret sits inside a link (editing happens through the popup). Here the
//! decorated view is only collapsed while the caret/selection is **outside** the link, so a link can
//! also be re-pointed by typing its brackets directly, exactly like the rest of the editor's text.

use std::ops::Range;

use gn_core::wiki_links::normalize_target;

use crate::ui::inline::{InlineDoc, Marks};

/// One `[[target]]` occurrence in a block's plain text, with byte offsets into that plain text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiLinkSpan {
    /// The whole `[[…]]` range.
    pub range: Range<usize>,
    /// The raw text between the brackets (may carry an `|alias` / `#heading`).
    pub inner: String,
    /// The note reference, normalized of `|alias` and `#heading` (`normalize_target`).
    pub target: String,
    /// Display text from a `Note|display` spelling, if any.
    pub alias: Option<String>,
}

/// Find every wiki link in `text`. Mirrors the original's `\[\[([^\[\]\n]+)\]\]`: the inside can hold
/// no brackets and never spans a newline, and an empty/whitespace-only target does not count.
pub fn wiki_spans(text: &str) -> Vec<WikiLinkSpan> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut index = 0usize;
    while index + 1 < bytes.len() {
        if bytes[index] != b'[' || bytes[index + 1] != b'[' {
            index += 1;
            continue;
        }
        let inner_start = index + 2;
        let mut cursor = inner_start;
        let mut closing = None;
        while cursor < bytes.len() {
            match bytes[cursor] {
                b'\n' | b'[' => break,
                b']' => {
                    if cursor + 1 < bytes.len() && bytes[cursor + 1] == b']' && cursor > inner_start
                    {
                        closing = Some(cursor);
                    }
                    break;
                }
                _ => cursor += 1,
            }
        }
        let Some(closing) = closing else {
            index += 1;
            continue;
        };
        let inner = text[inner_start..closing].to_string();
        let target = normalize_target(&inner);
        if target.is_empty() {
            index += 1;
            continue;
        }
        let alias = inner
            .split_once('|')
            .map(|(_, alias)| alias)
            .filter(|alias| !alias.trim().is_empty())
            .map(str::to_string);
        spans.push(WikiLinkSpan {
            range: index..closing + 2,
            inner,
            target,
            alias,
        });
        index = closing + 2;
    }
    spans
}

/// The source ranges of a span's text that a chip hides (sorted, non-overlapping): the brackets, and
/// — with an alias — the link target and the `|` too, so only the display text shows.
pub fn hidden_ranges(span: &WikiLinkSpan) -> Vec<Range<usize>> {
    let start = span.range.start;
    let end = span.range.end;
    let mut ranges = Vec::with_capacity(2);
    match &span.alias {
        Some(_) => {
            // `[[Name|display]]`: hide `[[Name|`, show `display` (everything after the first `|`).
            let inner = &span.inner;
            if let Some(bar) = inner.find('|') {
                ranges.push(start..start + 2 + bar + 1);
            } else {
                ranges.push(start..start + 2);
            }
        }
        None => ranges.push(start..start + 2),
    }
    // The closing brackets are `end - 2 .. end`; the inner is never empty, so this cannot overlap.
    ranges.push(end - 2..end);
    ranges
}

/// What a display run is: the block's own styling, plus whether it is part of a chip and which one.
#[derive(Clone, Debug, PartialEq)]
pub struct DecoratedRun {
    pub text: String,
    pub marks: Marks,
    /// Index into [`Decorated::chips`] when this run is chip text.
    pub chip: Option<usize>,
}

/// One rendered chip: where its visible text sits in [`Decorated::text`] and whether its target
/// resolves to an existing note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipDisplay {
    /// The chip's visible byte range in the decorated text.
    pub display: Range<usize>,
    /// The whole `[[…]]` range in the source text.
    pub source: Range<usize>,
    pub broken: bool,
}

/// A block's decorated display: the text to shape plus the offset maps between it and the source.
#[derive(Clone, Debug, Default)]
pub struct Decorated {
    pub text: String,
    pub runs: Vec<DecoratedRun>,
    pub chips: Vec<ChipDisplay>,
    /// `source.byte -> display.byte` (length `source_len + 1`), or `None` when nothing is hidden
    /// (the maps are then the identity).
    pub source_to_display: Option<Vec<usize>>,
    /// `display.byte -> source.byte` (length `display_len + 1`).
    pub display_to_source: Option<Vec<usize>>,
    /// `source.len()` — the caret/selection space of the block.
    pub source_len: usize,
    /// A hash of the source text and the hidden ranges: part of the shaped-text cache key so two
    /// blocks whose display text matches but whose maps differ cannot share a shaped entry.
    pub signature: u64,
}

impl Decorated {
    /// Map a source byte offset into the decorated text (`usize::MIN`-safe, clamped).
    pub fn display_offset(&self, source: usize) -> usize {
        match &self.source_to_display {
            Some(map) => map[source.min(self.source_len)],
            None => source.min(self.text.len()),
        }
    }

    /// Map a decorated-text byte offset back into the source text.
    #[allow(dead_code)]
    pub fn source_offset(&self, display: usize) -> usize {
        match &self.display_to_source {
            Some(map) => map[display.min(self.text.len())],
            None => display.min(self.source_len),
        }
    }

    /// The chip whose source range contains `offset` (inclusive at both ends, like the original's
    /// `wikiLinkRangeAt`: "not inside it" is measured from the caret touching either bracket).
    #[allow(dead_code)]
    pub fn chip_at_source(&self, offset: usize) -> Option<&ChipDisplay> {
        self.chips
            .iter()
            .find(|chip| offset >= chip.source.start && offset <= chip.source.end)
    }

    /// Whether the decorated view differs from the source (i.e. any chip is collapsed).
    pub fn is_decorated(&self) -> bool {
        self.source_to_display.is_some()
    }
}

fn hash_signature(parts: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// Build the display form of an inline doc.
///
/// * `expanded[i]` — the caret/selection touches `spans[i]`, so the span shows its raw text (a link
///   being edited keeps its brackets; every other link renders as a chip).
/// * `broken` — the chip's target does not resolve to a note (muted, dashed styling).
///
/// The marks on each display run come from the source run the characters belong to, so `**bold**`
/// around a link (or a link inside a heading) keeps its styling.
pub fn decorate(
    doc: &InlineDoc,
    spans: &[WikiLinkSpan],
    expanded: &[bool],
    broken: impl Fn(&WikiLinkSpan) -> bool,
) -> Decorated {
    let source = doc.text();
    let source_len = source.len();
    if spans.is_empty() || spans.iter().zip(expanded).all(|(_, open)| *open) {
        return Decorated {
            runs: doc
                .runs
                .iter()
                .filter(|run| !run.text.is_empty())
                .map(|run| DecoratedRun {
                    text: run.text.clone(),
                    marks: run.marks.clone(),
                    chip: None,
                })
                .collect(),
            text: source,
            chips: Vec::new(),
            source_to_display: None,
            display_to_source: None,
            source_len,
            signature: hash_signature(("plain", spans.len())),
        };
    }

    // The source ranges to hide: every collapsed link's brackets (and name|).
    let mut hidden: Vec<Range<usize>> = Vec::new();
    for (span, open) in spans.iter().zip(expanded) {
        if !*open {
            hidden.extend(hidden_ranges(span));
        }
    }
    hidden.sort_by_key(|range| range.start);

    // Which chip (if any) a visible source char belongs to. A chip index is the span's index among
    // the COLLAPSED spans; `chips` is built in the same order.
    let mut chip_for_span: Vec<Option<usize>> = vec![None; spans.len()];
    let mut chip_sources: Vec<(Range<usize>, bool)> = Vec::new();
    for (index, (span, open)) in spans.iter().zip(expanded).enumerate() {
        if *open {
            continue;
        }
        if span.range.end > source_len {
            continue;
        }
        chip_for_span[index] = Some(chip_sources.len());
        chip_sources.push((span.range.clone(), broken(span)));
    }

    let is_hidden = |offset: usize| {
        hidden
            .iter()
            .any(|range| offset >= range.start && offset < range.end)
    };
    let span_at = |offset: usize| -> Option<usize> {
        spans
            .iter()
            .position(|span| offset >= span.range.start && offset < span.range.end)
    };

    // Emit the visible characters: display text, display runs, and the source offset of each.
    let mut text = String::with_capacity(source_len);
    let mut runs: Vec<DecoratedRun> = Vec::new();
    // (source_start, source_len, display_start) for every emitted char — used to build the maps.
    let mut emitted: Vec<(usize, usize, usize)> = Vec::new();
    // Walk the doc's runs alongside the characters: `marks_at` is left-biased at a run boundary
    // (typing at the end of a bold word inherits bold), which would bleed the wiki span's marks
    // onto the space AFTER a chip — a coloured, underlined space is a visible artifact.
    let mut run_index = 0usize;
    let mut run_end = doc.runs.first().map_or(0, |run| run.text.len());
    for (offset, ch) in source.char_indices() {
        while offset >= run_end && run_index + 1 < doc.runs.len() {
            run_index += 1;
            run_end += doc.runs[run_index].text.len();
        }
        if is_hidden(offset) {
            continue;
        }
        let ch_len = ch.len_utf8();
        let marks = doc
            .runs
            .get(run_index)
            .map(|run| run.marks.clone())
            .unwrap_or_default();
        let chip = span_at(offset).and_then(|index| chip_for_span[index]);
        let display_start = text.len();
        text.push(ch);
        match runs.last_mut() {
            Some(last) if last.marks == marks && last.chip == chip => last.text.push(ch),
            _ => runs.push(DecoratedRun {
                text: ch.to_string(),
                marks,
                chip,
            }),
        }
        emitted.push((offset, ch_len, display_start));
    }

    // The decorated text's byte boundaries → source offsets. Interior bytes of a multi-byte char
    // map to its start; the boundary *after* a visible char maps to the next visible char's start
    // (so a caret on the chip's edge is "inside" the hidden brackets' gap) and the final boundary
    // maps to the source end.
    let mut display_to_source = vec![0usize; text.len() + 1];
    for (source_start, source_char_len, display_start) in &emitted {
        display_to_source[*display_start] = *source_start;
        for byte in display_start + 1..display_start + source_char_len {
            display_to_source[byte] = *source_start;
        }
        display_to_source[display_start + source_char_len] = source_start + source_char_len;
    }
    if let Some((source_start, source_char_len, display_start)) = emitted.last() {
        display_to_source[display_start + source_char_len] = source_start + source_char_len;
    }
    display_to_source[text.len()] = source_len;

    // The source's byte boundaries → decorated offsets: hidden and multi-byte interior bytes carry
    // the mapping of the nearest visible char before them.
    let mut source_to_display = vec![usize::MAX; source_len + 1];
    for (source_start, source_char_len, display_start) in &emitted {
        for byte in *source_start..source_start + source_char_len {
            source_to_display[byte] = *display_start;
        }
        // The boundary just past a visible character sits at the end of its display glyph — so a
        // caret in the gap after a chip's text (before the hidden `]]`) paints at the chip's end.
        if source_to_display[source_start + source_char_len] == usize::MAX {
            source_to_display[source_start + source_char_len] = display_start + source_char_len;
        }
    }
    source_to_display[source_len] = text.len();
    let mut carried = 0usize;
    for boundary in 0..=source_len {
        if source_to_display[boundary] == usize::MAX {
            source_to_display[boundary] = carried;
        } else {
            carried = source_to_display[boundary];
        }
    }

    // The chips' visible ranges: from the first visible char of the span to the last one's end.
    let chips: Vec<ChipDisplay> = chip_sources
        .iter()
        .map(|(range, is_broken)| {
            let start = source_to_display[range.start];
            let end = source_to_display[range.end];
            ChipDisplay {
                display: start..end.max(start),
                source: range.clone(),
                broken: *is_broken,
            }
        })
        .collect();

    let signature = hash_signature((
        "decorated",
        &source,
        hidden
            .iter()
            .map(|range| (range.start, range.end))
            .collect::<Vec<_>>(),
    ));
    Decorated {
        text,
        runs,
        chips,
        source_to_display: Some(source_to_display),
        display_to_source: Some(display_to_source),
        source_len,
        signature,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(html: &str) -> InlineDoc {
        InlineDoc::parse(html)
    }

    #[test]
    fn finds_links_at_byte_offsets() {
        let spans = wiki_spans("See [[Note]] and [[Folder/Other|text]].");
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].range, 4..12);
        assert_eq!(spans[0].inner, "Note");
        assert_eq!(spans[0].target, "Note");
        assert_eq!(spans[0].alias, None);
        assert_eq!(spans[1].range, 17..38);
        assert_eq!(spans[1].target, "Folder/Other");
        assert_eq!(spans[1].alias.as_deref(), Some("text"));
    }

    #[test]
    fn ignores_invalid_links() {
        assert!(wiki_spans("[[a]b]]").is_empty()); // a bracket inside
        assert!(wiki_spans("[[]]").is_empty()); // empty
        assert!(wiki_spans("[[ ]]").is_empty()); // whitespace target
        assert!(wiki_spans("[[line\nbreak]]").is_empty()); // never spans lines
        assert!(wiki_spans("[[#heading]]").is_empty()); // anchor only: no note
        assert!(wiki_spans("[single]").is_empty());
    }

    #[test]
    fn hidden_ranges_cover_brackets_and_the_name_before_an_alias() {
        let spans = wiki_spans("x [[Note]] y");
        assert_eq!(hidden_ranges(&spans[0]), vec![2..4, 8..10]);
        let spans = wiki_spans("x [[Note|display]] y");
        assert_eq!(hidden_ranges(&spans[0]), vec![2..9, 16..18]);
    }

    #[test]
    fn collapsed_links_become_chips_with_offset_maps() {
        let spans = wiki_spans("a [[Note]] b");
        assert_eq!(spans.len(), 1);
        let decorated = decorate(&doc("a [[Note]] b"), &spans, &[false], |_| false);
        assert_eq!(decorated.text, "a Note b");
        assert_eq!(decorated.chips.len(), 1);
        assert_eq!(decorated.chips[0].source, 2..10);
        assert_eq!(decorated.chips[0].display, 2..6);
        // Caret in the source: before the link, inside the chip, after the chip text (before the
        // hidden closing brackets), and after the whole link.
        assert_eq!(decorated.display_offset(0), 0);
        assert_eq!(decorated.display_offset(2), 2); // just after `[[`
        assert_eq!(decorated.display_offset(4), 2); // inside the chip text
        assert_eq!(decorated.display_offset(7), 5); // last chip character
        assert_eq!(decorated.display_offset(8), 6); // between the chip text and the hidden `]]`
        assert_eq!(decorated.display_offset(10), 6); // after `]]`: the following space
        assert_eq!(decorated.display_offset(12), 8); // the source end
        // Clicks in the decorated text map back into the link's source range.
        assert_eq!(decorated.source_offset(2), 4); // 'N' of "Note"
        assert_eq!(decorated.source_offset(5), 7); // 'e'
        assert_eq!(decorated.source_offset(6), 10); // the space after `]]`
        assert_eq!(decorated.source_offset(7), 11); // 'b'
        assert_eq!(decorated.source_offset(8), 12); // the source end
    }

    #[test]
    fn alias_hides_the_name_and_keeps_the_display_text() {
        let html = "before [[Note|display text]] after";
        let spans = wiki_spans(&html);
        let decorated = decorate(&doc(&html), &spans, &[false], |_| false);
        assert_eq!(decorated.text, "before display text after");
        assert_eq!(decorated.chips[0].source, 7..28);
        assert_eq!(decorated.chips[0].display, 7..19);
        assert_eq!(decorated.source_offset(7), 14); // 'd' of the display text
        assert_eq!(decorated.source_offset(19), 28); // after `]]`
    }

    #[test]
    fn expanded_links_show_their_raw_text() {
        let html = "a [[Note]] b";
        let spans = wiki_spans(html);
        let decorated = decorate(&doc(html), &spans, &[true], |_| false);
        assert_eq!(decorated.text, html);
        assert!(decorated.chips.is_empty());
        assert!(!decorated.is_decorated());
        assert_eq!(decorated.display_offset(6), 6);
        assert_eq!(decorated.source_offset(6), 6);
    }

    #[test]
    fn marks_survive_the_decoration() {
        let html = "a <strong>[[Bold]]</strong> b";
        let spans = wiki_spans("a [[Bold]] b");
        let decorated = decorate(&doc(html), &spans, &[false], |_| false);
        assert_eq!(decorated.text, "a Bold b");
        let bold = decorated
            .runs
            .iter()
            .find(|run| run.text == "Bold")
            .expect("bold run");
        assert!(bold.marks.bold);
        assert_eq!(bold.chip, Some(0));
    }

    #[test]
    fn multiple_links_decorate_independently() {
        let html = "[[One]] and [[Two|second]]";
        let spans = wiki_spans(html);
        let decorated = decorate(&doc(html), &spans, &[false, false], |span| {
            span.target == "Two"
        });
        assert_eq!(decorated.text, "One and second");
        assert_eq!(decorated.chips.len(), 2);
        assert!(!decorated.chips[0].broken);
        assert!(decorated.chips[1].broken);
    }

    #[test]
    fn a_signature_distinguishes_maps_that_produce_the_same_display_text() {
        let left = "[[A]]B";
        let right = "A[[B]]";
        let left_spans = wiki_spans(left);
        let right_spans = wiki_spans(right);
        let left_decorated = decorate(&doc(left), &left_spans, &[false], |_| false);
        let right_decorated = decorate(&doc(right), &right_spans, &[false], |_| false);
        assert_eq!(left_decorated.text, right_decorated.text);
        assert_ne!(left_decorated.signature, right_decorated.signature);
    }

    #[test]
    fn marks_do_not_bleed_past_a_run_boundary() {
        // The wiki span ends right before a space; that space must keep the plain marks (a
        // coloured/underlined space was visible after every chip).
        let html = "See <span class=\"wiki-link\">[[X]]</span> for";
        let first = doc(html);
        let spans = wiki_spans(&first.text());
        let decorated = decorate(&first, &spans, &[false], |_| false);
        let space = decorated
            .runs
            .iter()
            .find(|run| run.text.starts_with(' ') && run.chip.is_none())
            .expect("space after chip");
        assert!(space.marks.link.is_none());
        // The same rule for every other mark: a bold run's trailing boundary does not bold what
        // follows it.
        let html = "[[Link]] <strong>bold</strong> plain";
        let second = doc(html);
        let spans = wiki_spans(&second.text());
        let decorated = decorate(&second, &spans, &[false], |_| false);
        let plain = decorated
            .runs
            .iter()
            .find(|run| run.text.contains("plain"))
            .expect("plain run");
        assert!(!plain.marks.bold);
        // And the bold run keeps its own marks.
        let bold_run = decorated
            .runs
            .iter()
            .find(|run| run.text.contains("bold"))
            .expect("bold run");
        assert!(bold_run.marks.bold);
    }

    #[test]
    fn chip_hit_testing_is_inclusive_at_the_edges() {
        let spans = wiki_spans("a [[Note]] b");
        let decorated = decorate(&doc("a [[Note]] b"), &spans, &[false], |_| false);
        assert!(decorated.chip_at_source(2).is_some());
        assert!(decorated.chip_at_source(10).is_some());
        assert!(decorated.chip_at_source(1).is_none());
        assert!(decorated.chip_at_source(11).is_none());
    }
}

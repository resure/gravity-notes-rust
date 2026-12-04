//! The `[[wiki link]]` tip popup's pure half: the link's inside split into name/display text, the
//! three edits the popup can apply (Edit text, Change note, Unlink), the note-search rows' labels,
//! and the popup's placement.
//!
//! Ported from `blockEditor/WikiLinkTip.tsx` (placement) and the tip render in `Editor.tsx`
//! (`repointLink` / `replaceWikiLink` / the Edit-text and Change-note handlers), plus the label
//! differences `WikiSuggestMenu` has for the same note rows.
//!
//! Mutations are plain literal strings — a wiki link is text, so replacing `[[…]]` with
//! `[[New|text]]` / `text` keeps the Markdown round-trip exact. What the caller does with these
//! strings (one [`super::document::EditorDocument`] range replacement, then `after_edit`) is the
//! editor's business; everything here is pure and unit tested.

use std::ops::Range;

use gn_core::types::NoteMeta;

use super::menus::{MENU_MAX_HEIGHT, Viewport};
use super::wiki::{self, WikiSuggestItem};

// ---------------------------------------------------------------------------------------------
// `[[…]]` inside
// ---------------------------------------------------------------------------------------------

/// `splitWikiTarget` from `wikiLinks.ts`: the part before the first `|` names the note, the rest is
/// display text when it is not blank. Unlike [`gn_core::wiki_links::normalize_target`] this keeps a
/// `#heading` in the name: the tip edits the literal inside, not the resolver's reference.
pub fn split_wiki_target(inner: &str) -> (String, Option<String>) {
    match inner.split_once('|') {
        Some((name, alias)) => {
            let alias = (!alias.trim().is_empty()).then(|| alias.to_string());
            (name.to_string(), alias)
        }
        None => (inner.to_string(), None),
    }
}

/// The display text the tip's Edit-text field opens with (`splitWikiTarget(inner).alias ?? ''`).
pub fn edit_text_seed(inner: &str) -> String {
    split_wiki_target(inner).1.unwrap_or_default()
}

/// The note name the Change-note search opens with, and the Edit-text field's placeholder.
pub fn note_name(inner: &str) -> String {
    split_wiki_target(inner).0
}

/// Edit text's replacement (`[[name|text]]`, or `[[name]]` when the text is empty or the same as the
/// name). The field cannot hold a bracket or a line break — those are stripped, then trimmed.
pub fn edit_text_literal(inner: &str, value: &str) -> String {
    let (name, _) = split_wiki_target(inner);
    let text = value.replace(['[', ']', '\n'], "");
    let text = text.trim();
    if !text.is_empty() && text != name {
        format!("[[{name}|{text}]]")
    } else {
        format!("[[{name}]]")
    }
}

/// Change note's replacement: re-point the target and keep the display text the link already had
/// (`repointLink` — `[[target|alias]]`, or `[[target]]` with no alias).
pub fn repoint_literal(inner: &str, target: &str) -> String {
    let (_, alias) = split_wiki_target(inner);
    match alias {
        Some(alias) => format!("[[{target}|{alias}]]"),
        None => format!("[[{target}]]"),
    }
}

/// Unlink's replacement: the words the reader actually saw stay behind — the display text when there
/// is one, otherwise the note name.
pub fn unlink_literal(inner: &str) -> String {
    let (name, alias) = split_wiki_target(inner);
    alias.unwrap_or(name)
}

/// The target a picked note-search row writes (`linkTargetFor`): a note's unambiguous spelling, or
/// the typed title stripped of what a link's inside cannot hold.
pub fn picked_target(item: &WikiSuggestItem, notes: &[NoteMeta]) -> String {
    wiki::insert_target(item, notes)
}

/// A note-search row's label. Note rows read like the `[[` picker's; the create row says what it
/// will do to the link (`Link to new note "…"`, not the picker's `Create "…"`).
pub fn suggestion_label(item: &WikiSuggestItem) -> String {
    match item {
        WikiSuggestItem::Note(note) => note.title.clone(),
        WikiSuggestItem::Create(title) => format!("Link to new note \u{201c}{title}\u{201d}"),
    }
}

/// A note row's folder crumb (`formatCrumb(dirname(id))`: `Work/Projects` → `Work / Projects`).
/// The create row has none, matching `WikiSuggestMenu`'s description slot.
pub fn suggestion_detail(item: &WikiSuggestItem) -> Option<String> {
    match item {
        WikiSuggestItem::Note(note) => {
            let folder = gn_core::note_text::dirname(&note.id);
            (!folder.is_empty()).then(|| format_crumb(&folder))
        }
        WikiSuggestItem::Create(_) => None,
    }
}

/// `formatCrumb` in `storage/noteText.ts`: folders are separated by ` / `.
pub fn format_crumb(path: &str) -> String {
    path.replace('/', " / ")
}

/// The tip popup's note search rows: the same ranked suggestions as the `[[` picker (its "Create"
/// row included, so a typed title can link to a note that does not exist yet).
pub fn note_search_rows(query: &str, notes: &[NoteMeta], from_id: &str) -> Vec<WikiSuggestItem> {
    wiki::suggest_items(query, notes, from_id)
}

/// The `[[…]]` range in a block's plain text that a replacement would target, re-validated against
/// the live text (the original's `replaceWikiLink` check: same start, same inside). `None` means
/// the link moved or changed under the popup and the replacement must be dropped.
pub fn live_span(text: &str, start: usize, inner: &str) -> Option<Range<usize>> {
    super::decorate::wiki_spans(text)
        .into_iter()
        .find(|span| span.range.start == start && span.inner == inner)
        .map(|span| span.range)
}

// ---------------------------------------------------------------------------------------------
// Tip placement (`WikiLinkTip.tsx`)
// ---------------------------------------------------------------------------------------------

/// `.wiki-tip { padding: 4px; gap: 2px }`, 13px button text at line-height 1.4: the actions row's
/// measured height on the reference capture (`offsetHeight: 32` in wikiTip.test.tsx).
pub const TIP_ACTIONS_HEIGHT: f32 = 32.0;
/// The display-text field row: `.wiki-tip-input { height: 26px }` + the wrapper's 4px padding.
pub const TIP_TEXT_HEIGHT: f32 = 34.0;
/// Change note's search header: 26px field + 4px gap + 8px wrapper padding
/// (`38 + options * 28` in wikiTip.test.tsx).
pub const TIP_SEARCH_HEADER: f32 = 38.0;
/// `.wiki-tip-option { padding: 5px 8px; font-size: 13px }` — 28px per row.
pub const TIP_OPTION_HEIGHT: f32 = 28.0;
/// `.wiki-tip-search { width: 280px }`; `.wiki-tip-input { width: 220px }`.
pub const TIP_SEARCH_WIDTH: f32 = 280.0;
pub const TIP_TEXT_WIDTH: f32 = 220.0;
/// The wrapper's own `.wiki-tip { padding: 4px }` on each side.
pub const TIP_PADDING: f32 = 4.0;
/// The buttons: `.wiki-tip-btn { padding: 3px 8px; border-radius: 4px; font-size: 13px }` and the
/// row's 2px gaps.
pub const TIP_BUTTON_PAD_X: f32 = 8.0;
pub const TIP_BUTTON_PAD_Y: f32 = 3.0;
pub const TIP_BUTTON_RADIUS: f32 = 4.0;
pub const TIP_FONT_SIZE: f32 = 13.0;
pub const TIP_LINE_HEIGHT: f32 = 18.2;
pub const TIP_ROW_GAP: f32 = 2.0;
/// The field's border/radius/background (`--r-sm`, `--accent`, `--bg-paper`).
pub const TIP_FIELD_RADIUS: f32 = 6.0;
pub const TIP_FIELD_HEIGHT: f32 = 26.0;
pub const TIP_FIELD_PAD_X: f32 = 8.0;
/// The popup's own `.overlay-menu { max-height: 320px }`.
pub const TIP_MAX_HEIGHT: f32 = MENU_MAX_HEIGHT;
/// The popup gives itself 6px of air above the link (`y = rect.bottom + 6`) and 6px below when it
/// flips above (`anchorTop - 6`).
pub const TIP_ANCHOR_GAP: f32 = 6.0;
/// `Math.max(12, …)` — the window margin every overlay keeps.
pub const TIP_VIEWPORT_MARGIN: f32 = 12.0;

/// What the tip is showing this frame, which decides its size (the original measures the rendered
/// popup; the port knows the rows up front).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipContent {
    /// The four quiet text actions.
    Actions,
    /// The display-text field.
    EditText,
    /// The note-search field plus `rows` result rows.
    ChangeNote(usize),
}

impl TipContent {
    /// The popup's natural (content) height.
    pub fn height(self) -> f32 {
        match self {
            TipContent::Actions => TIP_ACTIONS_HEIGHT,
            TipContent::EditText => TIP_TEXT_HEIGHT,
            TipContent::ChangeNote(rows) => TIP_SEARCH_HEADER + rows as f32 * TIP_OPTION_HEIGHT,
        }
    }

    /// The popup's natural width: the actions row is content-sized (the caller passes the measured
    /// buttons width), the two fields have the original's fixed measures plus the wrapper padding.
    pub fn width(self, actions_width: f32) -> f32 {
        match self {
            TipContent::Actions => actions_width,
            TipContent::EditText => TIP_TEXT_WIDTH + 2.0 * TIP_PADDING,
            TipContent::ChangeNote(_) => TIP_SEARCH_WIDTH + 2.0 * TIP_PADDING,
        }
    }
}

/// The link's rectangle in document coordinates: where the caret's link starts horizontally, and
/// the first line's top/bottom (the tip hangs under that line, as the original hangs it under the
/// chip's `getBoundingClientRect`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TipAnchor {
    pub x: f32,
    pub top: f32,
    pub bottom: f32,
}

/// Where the tip lands: its top-left in document coordinates, and the height cap it must honour
/// (the original sets `maxHeight` to the room on the chosen side and lets the popup scroll).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TipPlacement {
    pub left: f32,
    pub top: f32,
    pub max_height: f32,
}

/// `WikiLinkTip.tsx`'s layout effect: hang under the link (`y = rect.bottom + 6`), flip above the
/// link when the popup would not fit below and there is more room above (`anchorTop - 6 - height`,
/// at least 12 from the viewport edge), slide in from the right edge, and cap the height to the
/// room on the side chosen. Coordinates are in the visible document rectangle's space.
pub fn place_tip(anchor: TipAnchor, size: (f32, f32), viewport: Viewport) -> TipPlacement {
    let (width, height) = size;
    let y = anchor.bottom + TIP_ANCHOR_GAP;
    let below = (viewport.bottom - TIP_VIEWPORT_MARGIN - y).max(0.0);
    let above = (anchor.top - TIP_ANCHOR_GAP - TIP_VIEWPORT_MARGIN - viewport.top).max(0.0);
    let flip = height > below && above > below;
    let max_height = height
        .min(if flip { above } else { below })
        .min(TIP_MAX_HEIGHT);
    let top = if flip {
        (anchor.top - TIP_ANCHOR_GAP - max_height).max(viewport.top + TIP_VIEWPORT_MARGIN)
    } else {
        y.max(viewport.top + TIP_VIEWPORT_MARGIN)
    };
    let left = anchor
        .x
        .max(viewport.left + TIP_VIEWPORT_MARGIN)
        .min(viewport.right - width - TIP_VIEWPORT_MARGIN);
    TipPlacement {
        left: left.max(viewport.left + TIP_VIEWPORT_MARGIN),
        top,
        max_height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::block_editor::document::{Cursor, EditorDocument};
    use gn_core::block_model::{BlockType, new_block};

    fn note(id: &str, title: &str) -> NoteMeta {
        NoteMeta {
            id: id.to_string(),
            title: title.to_string(),
            updated_at: Some(1),
            preview: None,
        }
    }

    fn notes() -> Vec<NoteMeta> {
        vec![
            note("Welcome to Gravity Notes.md", "Welcome to Gravity Notes"),
            note("Work/Weekly Review.md", "Weekly Review"),
            note("Recipes/Weeknight Ramen.md", "Weeknight Ramen"),
        ]
    }

    // ----- splitting / replacement literals ------------------------------------------------

    #[test]
    fn splitting_a_links_inside_follows_the_original() {
        assert_eq!(
            split_wiki_target("Daily log"),
            ("Daily log".to_string(), None)
        );
        assert_eq!(
            split_wiki_target("Daily log|today"),
            ("Daily log".to_string(), Some("today".to_string()))
        );
        // A blank display text is no display text; the alias is otherwise kept verbatim.
        assert_eq!(split_wiki_target("A|   ").1, None);
        assert_eq!(split_wiki_target("A| two ").1.as_deref(), Some(" two "));
        // Only the FIRST `|` splits.
        assert_eq!(split_wiki_target("A|b|c").1.as_deref(), Some("b|c"));
        // `#heading` stays in the name: the popup edits the literal, not the resolver's reference.
        assert_eq!(split_wiki_target("A#part|text").0, "A#part");
        assert_eq!(edit_text_seed("A|text"), "text");
        assert_eq!(edit_text_seed("A"), "");
        assert_eq!(note_name("A#part|text"), "A#part");
    }

    #[test]
    fn edit_text_keeps_the_name_and_strips_what_a_link_cannot_hold() {
        // A new display text (note the `[[` picker cannot hold brackets or newlines in a link).
        assert_eq!(
            edit_text_literal("Daily log", "today"),
            "[[Daily log|today]]"
        );
        assert_eq!(
            edit_text_literal("Daily log|old", "  today  "),
            "[[Daily log|today]]"
        );
        assert_eq!(edit_text_literal("A", "a[b]c\nd"), "[[A|abcd]]");
        // Empty display text drops back to the plain link; so does the name itself.
        assert_eq!(edit_text_literal("Daily log|today", ""), "[[Daily log]]");
        assert_eq!(edit_text_literal("A", "   "), "[[A]]");
        assert_eq!(edit_text_literal("A", "A"), "[[A]]");
        // A `#heading` is part of the name and is kept untouched.
        assert_eq!(
            edit_text_literal("Note#part|old", "new"),
            "[[Note#part|new]]"
        );
    }

    #[test]
    fn repointing_keeps_the_display_text() {
        assert_eq!(
            repoint_literal("Daily log", "Weekly Review"),
            "[[Weekly Review]]"
        );
        assert_eq!(
            repoint_literal("Daily log|today", "Weekly Review"),
            "[[Weekly Review|today]]"
        );
        // The alias is preserved verbatim, blank-ish included (split already rejected blanks).
        assert_eq!(repoint_literal("A| two ", "B"), "[[B| two ]]");
    }

    #[test]
    fn unlinking_leaves_the_words_that_were_shown() {
        assert_eq!(unlink_literal("Daily log"), "Daily log");
        assert_eq!(unlink_literal("Daily log|today"), "today");
        assert_eq!(unlink_literal("A#part|text"), "text");
    }

    // ----- note-search rows ----------------------------------------------------------------

    #[test]
    fn the_change_note_rows_relabel_the_create_row_and_keep_folder_crumbs() {
        let items = note_search_rows("week", &notes(), "Inbox.md");
        assert_eq!(items.len(), 3); // Weekly Review, Weeknight Ramen, create row
        assert_eq!(suggestion_label(&items[0]), "Weekly Review");
        assert_eq!(suggestion_detail(&items[0]).as_deref(), Some("Work"));
        // The create row reads as an action on the LINK, not the picker's "Create …".
        let create = items
            .iter()
            .find(|item| matches!(item, WikiSuggestItem::Create(_)))
            .expect("create row");
        if let WikiSuggestItem::Create(title) = create {
            assert_eq!(title, "week");
        }
        assert_eq!(
            suggestion_label(create),
            "Link to new note \u{201c}week\u{201d}"
        );
        assert_eq!(suggestion_detail(create), None);
        // An exact title match leaves no create row.
        let exact = note_search_rows("weekly review", &notes(), "Inbox.md");
        assert!(
            !exact
                .iter()
                .any(|item| matches!(item, WikiSuggestItem::Create(_)))
        );
    }

    #[test]
    fn picked_targets_strip_what_a_link_cannot_hold() {
        let items = note_search_rows("brand new", &notes(), "Inbox.md");
        let create = items
            .iter()
            .find(|item| matches!(item, WikiSuggestItem::Create(_)))
            .cloned();
        if let Some(create) = create {
            assert_eq!(picked_target(&create, &notes()), "brand new");
        }
    }

    #[test]
    fn format_crumb_joins_folders_like_the_original() {
        assert_eq!(format_crumb("Work/Projects"), "Work / Projects");
        assert_eq!(format_crumb("Work"), "Work");
        assert_eq!(format_crumb(""), "");
    }

    // ----- live re-validation --------------------------------------------------------------

    #[test]
    fn a_replacement_only_applies_to_the_link_it_was_opened_on() {
        let text = "see [[Daily log|today]] now";
        assert_eq!(live_span(text, 4, "Daily log|today"), Some(4..23));
        // Moved right: the popup's saved start no longer names the same link.
        assert_eq!(live_span(text, 5, "Daily log|today"), None);
        // Changed inside (retyped under the popup): must not splice stale text.
        assert_eq!(live_span(text, 4, "Daily log"), None);
        assert_eq!(live_span("no links", 0, "X"), None);
    }

    // ----- placement -----------------------------------------------------------------------

    fn viewport() -> Viewport {
        Viewport {
            left: 0.0,
            top: 0.0,
            right: 1100.0,
            bottom: 740.0,
        }
    }

    #[test]
    fn the_tip_hangs_six_pixels_under_the_link() {
        let anchor = TipAnchor {
            x: 300.0,
            top: 100.0,
            bottom: 124.0,
        };
        let placement = place_tip(anchor, (280.0, 32.0), viewport());
        assert_eq!(placement.left, 300.0);
        assert_eq!(placement.top, 130.0);
        assert_eq!(placement.max_height, 32.0);
    }

    #[test]
    fn the_tip_flips_above_a_link_near_the_bottom_and_caps_its_height() {
        let anchor = TipAnchor {
            x: 300.0,
            top: 650.0,
            bottom: 674.0,
        };
        let placement = place_tip(anchor, (288.0, 298.0), viewport());
        // Flipped: bottom edge 6px above the link's top, height capped to the room above.
        assert_eq!(placement.top, 650.0 - 6.0 - placement.max_height);
        assert_eq!(placement.max_height, 298.0); // 650 - 6 - 12 = 632 > 298: it fits above.
        assert!(placement.top >= 12.0);
    }

    #[test]
    fn the_tip_caps_its_height_when_neither_side_has_room() {
        let tiny = Viewport {
            left: 0.0,
            top: 0.0,
            right: 400.0,
            bottom: 240.0,
        };
        let anchor = TipAnchor {
            x: 50.0,
            top: 150.0,
            bottom: 174.0,
        };
        let placement = place_tip(anchor, (288.0, 298.0), tiny);
        // Below has 48px (240 - 12 - 180), above has 132: it flips and caps to the room above.
        assert_eq!(placement.max_height, 132.0);
        assert_eq!(placement.top, 12.0);
    }

    #[test]
    fn the_tip_slides_in_from_the_right_edge() {
        let anchor = TipAnchor {
            x: 1000.0,
            top: 100.0,
            bottom: 124.0,
        };
        let placement = place_tip(anchor, (288.0, 32.0), viewport());
        assert_eq!(placement.left, 1100.0 - 288.0 - 12.0);
    }

    #[test]
    fn the_tip_content_heights_match_the_reference_measurements() {
        assert_eq!(TipContent::Actions.height(), 32.0);
        assert_eq!(TipContent::EditText.height(), 34.0);
        // The expanded note search: 38 header + 28 per option (wikiTip.test.tsx's mock).
        assert_eq!(TipContent::ChangeNote(0).height(), 38.0);
        assert_eq!(TipContent::ChangeNote(6).height(), 38.0 + 6.0 * 28.0);
        assert_eq!(TipContent::Actions.width(283.0), 283.0);
        assert_eq!(TipContent::EditText.width(0.0), 228.0);
        assert_eq!(TipContent::ChangeNote(3).width(0.0), 288.0);
    }

    // ----- the replacements round-trip through the document --------------------------------

    fn document_from(markdown: &str) -> EditorDocument {
        EditorDocument::new(gn_core::markdown::markdown_to_blocks(markdown))
    }

    fn apply_literal(document: &mut EditorDocument, start: usize, inner: &str, literal: &str) {
        let range = live_span(&document.text_of(0), start, inner).expect("live link");
        document.replace_text_range(
            Cursor::new(0, range.start),
            Cursor::new(0, range.end),
            literal,
        );
    }

    #[test]
    fn unlink_and_repoint_write_the_markdown_the_original_writes() {
        let mut document = document_from("see [[Daily log]] now");
        apply_literal(&mut document, 4, "Daily log", &unlink_literal("Daily log"));
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(document.blocks()),
            "see Daily log now"
        );

        let mut document = document_from("see [[Daily log|today]] now");
        apply_literal(
            &mut document,
            4,
            "Daily log|today",
            &repoint_literal("Daily log|today", "Weekly Review"),
        );
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(document.blocks()),
            "see [[Weekly Review|today]] now"
        );

        // The edit itself is one undo step and the old text comes back exactly.
        document.undo();
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(document.blocks()),
            "see [[Daily log|today]] now"
        );
    }

    #[test]
    fn edit_text_round_trips_through_the_same_link() {
        let mut document = document_from("see [[Daily log]] now");
        apply_literal(
            &mut document,
            4,
            "Daily log",
            &edit_text_literal("Daily log", "today"),
        );
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(document.blocks()),
            "see [[Daily log|today]] now"
        );
        // And clearing the display text again drops the alias from the file.
        apply_literal(
            &mut document,
            4,
            "Daily log|today",
            &edit_text_literal("Daily log|today", ""),
        );
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(document.blocks()),
            "see [[Daily log]] now"
        );
    }

    #[test]
    fn a_link_inside_bold_keeps_its_marks_and_markdown_spelling() {
        // The replacement is plain text; the surrounding inline markup is untouched.
        let mut block = new_block(BlockType::Text, "<strong>see [[Daily log]] now</strong>");
        block.id = "b1".to_string();
        let mut document = EditorDocument::new(vec![block]);
        let text = document.text_of(0);
        let start = text.find("[[").expect("link start");
        apply_literal(
            &mut document,
            start,
            "Daily log",
            &unlink_literal("Daily log"),
        );
        assert_eq!(
            gn_core::markdown::blocks_to_markdown(document.blocks()),
            "**see Daily log now**"
        );
    }
}

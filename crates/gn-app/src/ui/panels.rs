//! The "Linked references" drawer and the note-icon helpers.
//!
//! Ported from `../gravity-notes/src/components/BacklinksPanel.{tsx,css}` (the panel),
//! `NoteList.css`'s `.note-list__icon-tile` (the icon tile) and `IconPicker.tsx` + `icons.ts`'s
//! `resolveIcon` (the emoji / component-name split). Both live in one module because they are the
//! two pieces of the editor chrome that are pure data → pixels: the panel consumes the backlink
//! graph from [`gn_core::wiki_links`], the icon helpers consume one stored metadata string.
//!
//! ## The drawer
//!
//! The original mounts the panel as a sibling *below* the editor pane (`.workspace__editor` is a
//! flex column: editor on top, `.backlinks` at the foot), so it spans the pane's width and the
//! editor gives up the height. Closed it is the 40px header row; open it grows to at most 300px and
//! scrolls its own list. The header text is `N linked references`; the collapse state persists in
//! the original's localStorage (`gravity-notes:backlinks-collapsed`), which the app layer owns here
//! (the renderer is pure — pass `expanded` + an `on_toggle` callback).
//!
//! Deviations from `BacklinksPanel.tsx`, deliberate:
//!
//! * The original renders **nothing** when there are no backlinks; the native pane (and the web
//!   screenshot at 1100×740) shows the quiet `0 linked references` bar, so the bar stays and the
//!   expanded empty state is a "No backlinks" line.
//! * Backlinks are grouped by the linking note's folder and each row carries a folder crumb. The
//!   original is a flat, newest-updated-first list with no folder information; this port keeps that
//!   ranking *within* a folder and orders folders by their highest-ranked source.
//! * The context snippet washes the open note's title (the original has no highlighting; the 30%
//!   accent wash is `NoteList.css`'s `.note-list__match`). gpui shaped-text runs paint a square
//!   background rect, so the CSS's `border-radius: 2px` / `padding: 0 1px` cannot be expressed; the
//!   wash hugs the glyphs instead (the same trade-off the block editor's selection makes).
//!
//! ## Icons
//!
//! `IconPicker.tsx` resolves a stored value exactly like `icons.ts`'s `resolveIcon`: an ASCII
//! component name (a letter followed by letters/digits) is rendered as a stroke glyph (the unknown-name
//! fallback is `FileText`), anything else is a literal emoji rendered as a character. The list row
//! tile is `NoteList.css`'s 32px / radius-8 / 5%-ink square.

#![allow(dead_code)] // wired into the chrome by the app owner as the port lands.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, IntoElement, SharedString, StyledText, TextRun,
    Window, div, prelude::*, px,
};

use gn_core::types::NoteMeta;
use gn_core::wiki_links::{self, BacklinkSource, WikiLinkRef};

use crate::icons::{self, Icon};
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;

/// The editor pane's `--editor-gutter`: the drawer's horizontal inset, shared with the note body.
pub const EDITOR_GUTTER: f32 = crate::ui::editor_pane::EDITOR_GUTTER;

/// `.backlinks`'s collapsed height / `.backlinks__header { height: 40px }`.
pub const HEADER_HEIGHT: f32 = 40.0;

/// `.backlinks { max-height: 300px }`.
pub const MAX_HEIGHT: f32 = 300.0;

/// `.backlinks__list { gap: 10px; padding: 0 gutter 14px }`.
pub const LIST_GAP: f32 = 10.0;
pub const LIST_PADDING_BOTTOM: f32 = 14.0;

/// `.backlinks__item { gap: 2px }`.
pub const ITEM_GAP: f32 = 2.0;

/// `NoteList.css` `.note-list__icon-tile`: 32px square, `--r-md` radius, `text-1` at 5%.
pub const NOTE_ICON_TILE_SIZE: f32 = 32.0;
pub const NOTE_ICON_TILE_RADIUS: f32 = tokens::R_MD;

/// The note list's icon glyph size (`IconPickerButton size="s"` → 14px; the title's `size="l"` → 20).
pub const NOTE_ICON_ROW_SIZE: f32 = 14.0;
pub const NOTE_ICON_TITLE_SIZE: f32 = 20.0;

/// `IconPicker.css` `.icon-picker__emoji { line-height: 1; transform: translateY(0.8px) }` — the
/// optical nudge emoji glyphs need to sit on the row's centre; scaled from the original's 14px.
const EMOJI_NUDGE_RATIO: f32 = 0.8 / 14.0;

/// The emoji size relative to the caller's box: emoji glyphs are drawn taller than text, so the
/// port keeps them just under the icon size.
const EMOJI_SIZE_RATIO: f32 = 0.9;

// ── Backlinks: pure data helpers ────────────────────────────────────────────────────────────────

/// The number of linked references shown in the header: every `[[…]]` occurrence pointing at the
/// open note, not one per linking note (`count = Σ source.contexts.length`).
pub fn reference_count(backlinks: &[BacklinkSource]) -> usize {
    backlinks.iter().map(|source| source.contexts.len()).sum()
}

/// The header's label (`3 linked references`, `1 linked reference`).
pub fn header_label(count: usize) -> String {
    if count == 1 {
        "1 linked reference".to_string()
    } else {
        format!("{count} linked references")
    }
}

/// One folder's worth of backlinks: the group key is the linking notes' `dirname` (`""` = vault
/// root) and `sources` keeps the incoming rank (newest-updated first, then title, then id).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BacklinkGroup<'a> {
    pub folder: &'a str,
    pub sources: Vec<&'a BacklinkSource>,
}

/// Group backlinks by the linking note's folder, preserving the incoming ranking inside each group.
///
/// Groups are ordered by their best-ranked source (first appearance), so the panel's first row is
/// always the newest-updated backlink, exactly like the original's flat sort. A root-level note
/// (`""`) groups by itself, like any other folder.
pub fn group_by_folder(backlinks: &[BacklinkSource]) -> Vec<BacklinkGroup<'_>> {
    let mut groups: Vec<BacklinkGroup<'_>> = Vec::new();
    for source in backlinks {
        let folder = gn_core::note_text::dirname(&source.note.id);
        match groups.iter_mut().find(|group| group.folder == folder) {
            Some(group) => group.sources.push(source),
            None => groups.push(BacklinkGroup {
                folder,
                sources: vec![source],
            }),
        }
    }
    groups
}

/// Every byte range in `text` that case-insensitively matches `needle`, left to right.
///
/// This is `buildSnippet`'s "find the term in the lowercased body" rule in miniature: the needle is
/// looked up in a lowercased copy. `String::to_lowercase` can change byte lengths (`İ` grows, `ẞ`
/// shrinks), which would slip the offsets of the original text; when that happens (or a range lands
/// inside a multi-byte char) the match is dropped rather than panicking — a missing wash is
/// invisible, a wrong slice is a crash.
pub fn match_ranges(text: &str, needle: &str) -> Vec<Range<usize>> {
    if text.is_empty() || needle.is_empty() {
        return Vec::new();
    }
    let lower_text = text.to_lowercase();
    let lower_needle = needle.to_lowercase();
    if lower_text.len() != text.len() || lower_needle.len() != needle.len() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut from = 0;
    while from < lower_text.len() {
        let Some(offset) = lower_text[from..].find(&lower_needle) else {
            break;
        };
        let start = from + offset;
        let end = start + lower_needle.len();
        if text.is_char_boundary(start) && text.is_char_boundary(end) {
            ranges.push(start..end);
        }
        from = end.max(from + 1);
    }
    ranges
}

/// A context snippet split into styled spans: `start..end` over the context's bytes with whether
/// that span is a match of the backlink target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetSpan {
    pub start: usize,
    pub end: usize,
    pub matched: bool,
}

/// Split a context line into plain and washed spans for [`match_ranges`]' needles.
///
/// The spans always tile the whole string (so they can be turned straight into gpui text runs),
/// and empty text yields no spans.
pub fn snippet_spans(text: &str, needle: &str) -> Vec<SnippetSpan> {
    if text.is_empty() {
        return Vec::new();
    }
    let ranges = match_ranges(text, needle);
    if ranges.is_empty() {
        return vec![SnippetSpan {
            start: 0,
            end: text.len(),
            matched: false,
        }];
    }
    let mut spans = Vec::with_capacity(ranges.len() * 2 + 1);
    let mut cursor = 0;
    for range in ranges {
        if range.start > cursor {
            spans.push(SnippetSpan {
                start: cursor,
                end: range.start,
                matched: false,
            });
        }
        spans.push(SnippetSpan {
            start: range.start,
            end: range.end,
            matched: true,
        });
        cursor = range.end;
    }
    if cursor < text.len() {
        spans.push(SnippetSpan {
            start: cursor,
            end: text.len(),
            matched: false,
        });
    }
    spans
}

/// Extract every note's `[[wiki links]]` once, the precomputed index
/// [`wiki_links::build_backlink_index`] takes (`useCorpus`'s warm `linksById`). Cache it across
/// corpus changes that don't touch a link, exactly like the original hook.
pub fn wiki_link_index(
    content_by_id: &HashMap<String, String>,
) -> HashMap<String, Vec<WikiLinkRef>> {
    content_by_id
        .iter()
        .map(|(id, body)| (id.clone(), wiki_links::extract_wiki_links(body)))
        .collect()
}

/// The open note's backlinks, computed from the corpus (`Workspace`'s `contentById` + `notes`).
///
/// This rebuilds the inverted link graph, so the caller should cache it per notes/corpus change
/// (the original memoizes `buildBacklinkInversion` and re-slices only the open note's bucket);
/// for the app's corpus sizes building it on a note switch is fine, but not per frame.
pub fn backlinks_for(
    notes: &[NoteMeta],
    content_by_id: &HashMap<String, String>,
    open_id: &str,
) -> Vec<BacklinkSource> {
    wiki_links::build_backlinks(open_id, notes, content_by_id, None)
}

// ── Drawer expansion state (temporary, until prefs owns it) ────────────────────────────────────

/// The drawer's open/closed state. The original persists it in localStorage
/// (`gravity-notes:backlinks-collapsed`); `crate::prefs` has no slot for it yet, so the port keeps
/// it in a gpui global — one per app, exactly like localStorage is per origin. Move it to
/// `WorkspaceUiState` (and persist it in `ui-state.json`) when the settings port grows the field.
#[derive(Default)]
struct BacklinksExpanded(bool);

impl gpui::Global for BacklinksExpanded {}

/// Whether the drawer is expanded. Collapsed by default, matching the original's first read of the
/// persisted `gravity-notes:backlinks-collapsed` key.
pub fn is_expanded(cx: &App) -> bool {
    if let Some(state) = cx.try_global::<BacklinksExpanded>() {
        return state.0;
    }
    debug_expanded_requested()
}

/// Debug harness hook: `GN_DEBUG=backlinks,…` opens the drawer so a capture can see the list.
/// The original persists this flag in localStorage; the port has no prefs slot for it yet, so the
/// CLI has nothing else to flip. Compiled out of release builds.
fn debug_expanded_requested() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var("GN_DEBUG")
            .map(|script| {
                script
                    .split(',')
                    .any(|command| command.trim() == "backlinks")
            })
            .unwrap_or(false)
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

/// Toggle the drawer. Wire the header click with
/// `cx.listener(|_, _: &gpui::ClickEvent, _, cx| crate::ui::panels::toggle_expanded(cx))` and pass
/// [`is_expanded`] as `render`'s `expanded` argument.
pub fn toggle_expanded(cx: &mut App) {
    let state = cx.default_global::<BacklinksExpanded>();
    state.0 = !state.0;
}

// ── Backlinks: rendering ───────────────────────────────────────────────────────────────────────

/// Render the drawer: the 40px toggle header plus, when `expanded`, the grouped source list (its
/// own scroll, capped at 300px). Call at the bottom of the editor pane's flex column.
///
/// * `highlight` is the text washed inside every context snippet — pass the open note's title.
/// * `on_toggle` fires on the header click (the app persists `expanded`; see the module docs).
/// * `on_open` opens a linking note; it receives the note id. A `cx.listener` whose event is
///   `String` plugs straight in:
///   `on_open: cx.listener(|this, id: &String, _window, cx| this.open_note(id.clone(), cx))`.
pub fn render(
    theme: &Theme,
    backlinks: &[BacklinkSource],
    expanded: bool,
    highlight: &str,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_open: impl Fn(&String, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let t = theme.clone();
    let count = reference_count(backlinks);
    let caret = if expanded {
        "chevron-down"
    } else {
        "chevron-right"
    };

    let header = div()
        .id("backlinks-header")
        .group("backlinks")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.0))
        .w_full()
        .h(px(HEADER_HEIGHT))
        .px(px(EDITOR_GUTTER))
        .cursor_pointer()
        .font_family(tokens::UI_FONT)
        .on_click(
            move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                on_toggle(event, window, cx)
            },
        )
        .child(
            div()
                .flex_none()
                .opacity(0.6)
                .child(glyph(caret, 12.0, t.text_3)),
        )
        .child(
            div()
                .flex()
                .items_baseline()
                .text_size(px(tokens::FS_PREVIEW))
                .line_height(px(tokens::LH_PREVIEW))
                .child(
                    div()
                        .font_weight(gpui::FontWeight(550.0))
                        .text_color(t.text_1)
                        .child(SharedString::from(format!("{count}"))),
                )
                .child(
                    div()
                        .text_color(t.text_2)
                        .group_hover("backlinks", {
                            let text_1 = t.text_1;
                            move |this| this.text_color(text_1)
                        })
                        .child(linked_references_suffix(count)),
                ),
        );

    let mut section = div()
        .flex()
        .flex_none()
        .flex_col()
        .max_h(px(MAX_HEIGHT))
        .overflow_hidden()
        .border_t_1()
        .border_color(t.line)
        // `color-mix(in oklab, var(--bg-paper), var(--bg-panel-2) 45%)`; gpui has no oklab mix,
        // so this is the same wash composited over the paper.
        .bg(t.bg_paper.blend(t.bg_panel_2.opacity(0.45)))
        .font_family(tokens::UI_FONT)
        .child(header);

    if expanded {
        if backlinks.is_empty() {
            section = section.child(
                div()
                    .flex_none()
                    .px(px(EDITOR_GUTTER))
                    .pb(px(LIST_PADDING_BOTTOM))
                    .text_size(px(tokens::FS_PREVIEW))
                    .line_height(px(tokens::LH_PREVIEW))
                    .text_color(t.text_3)
                    .child("No backlinks"),
            );
        } else {
            let on_open: Rc<dyn Fn(&String, &mut Window, &mut App)> = Rc::new(on_open);
            let mut list = div()
                .id("backlinks-list")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap(px(LIST_GAP))
                .px(px(EDITOR_GUTTER))
                .pb(px(LIST_PADDING_BOTTOM))
                .overflow_y_scroll();
            for group in group_by_folder(backlinks) {
                for source in group.sources {
                    list = list.child(source_row(&t, source, highlight, on_open.clone()));
                }
            }
            section = section.child(list);
        }
    }

    section.into_any_element()
}

/// The second half of the header sentence — a leading space keeps `3 linked references` spaced
/// without a flex gap (which would break once the count changes width).
fn linked_references_suffix(count: usize) -> SharedString {
    if count == 1 {
        SharedString::new_static(" linked reference")
    } else {
        SharedString::new_static(" linked references")
    }
}

/// One linking note: the title (accent, hover-underlined like the CSS) with the folder crumb and
/// then one context line per `[[…]]` pointing at the open note.
fn source_row(
    theme: &Theme,
    source: &BacklinkSource,
    highlight: &str,
    on_open: Rc<dyn Fn(&String, &mut Window, &mut App)>,
) -> AnyElement {
    let t = theme.clone();
    let folder = gn_core::note_text::dirname(&source.note.id);
    let crumb = gn_core::note_text::format_crumb(folder);
    let note_id = source.note.id.clone();
    let title_id = note_id.clone();
    let title = source.note.title.clone();

    let title_row = div()
        .id(ElementId::Name(format!("backlink-source:{note_id}").into()))
        .flex()
        .items_center()
        .gap(px(8.0))
        .w_full()
        .min_w_0()
        .cursor_pointer()
        .on_click(
            move |_event: &ClickEvent, window: &mut Window, cx: &mut App| {
                on_open(&title_id, window, cx)
            },
        )
        .hover(move |this| this.underline())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(18.0))
                // `.backlinks__source { letter-spacing: -0.003em }` at 13px.
                .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_MENU))
                .text_color(t.accent)
                .child(title),
        )
        .when(!crumb.is_empty(), |this| {
            this.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_decoration_none()
                    .child(glyph("folder", 12.0, t.text_3))
                    .child(
                        div()
                            .max_w(px(160.0))
                            .truncate()
                            .text_size(px(tokens::FS_UI_SM))
                            .line_height(px(15.0))
                            .text_color(t.text_3)
                            .child(crumb),
                    ),
            )
        });

    let mut item = div()
        .flex()
        .flex_col()
        .gap(px(ITEM_GAP))
        .min_w_0()
        .child(title_row);
    for (index, context) in source.contexts.iter().enumerate() {
        if context.is_empty() {
            continue;
        }
        item = item.child(context_line(
            &t,
            ElementId::Name(format!("backlink-context:{note_id}:{index}").into()),
            context,
            highlight,
        ));
    }
    item.into_any_element()
}

/// One `.backlinks__context` line: 12/16 text-3, with the target washed in the accent 30% token.
fn context_line(theme: &Theme, id: ElementId, context: &str, highlight: &str) -> AnyElement {
    let font = gpui::font(tokens::UI_FONT);
    let runs: Vec<TextRun> = snippet_spans(context, highlight)
        .into_iter()
        .map(|span| TextRun {
            len: span.end - span.start,
            font: font.clone(),
            color: theme.text_3,
            background_color: span.matched.then_some(theme.accent_selection),
            underline: None,
            strikethrough: None,
            letter_spacing: None,
        })
        .collect();

    div()
        .id(id)
        .pl(px(2.0))
        .w_full()
        .min_w_0()
        .text_size(px(tokens::FS_PREVIEW))
        .line_height(px(tokens::LH_PREVIEW))
        .font_family(tokens::UI_FONT)
        .child(StyledText::new(SharedString::from(context.to_string())).with_runs(runs))
        .into_any_element()
}

// ── Note icons ────────────────────────────────────────────────────────────────────────────────

/// How a stored note-icon value renders: `IconPicker.tsx`'s `ResolvedIcon`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedNoteIcon {
    /// A Gravity component-name value: draw the ported stroke glyph.
    Glyph(Icon),
    /// A literal emoji value: draw the character itself.
    Emoji(SharedString),
}

/// `icons.ts`'s `COMPONENT_NAME = /^[A-Za-z][A-Za-z0-9]*$/`: metadata values are Gravity
/// component names when they spell one (`"Star"`, `"Gear"`, `"file"`); anything else — an emoji,
/// or any value with punctuation/spaces — is a literal character.
///
/// Note the original regex is not PascalCase-only: a lowercase `"star"` is *also* a component name
/// (and, since only the app's own glyphs are ported, resolves to the fallback file glyph).
pub fn is_component_name(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() => chars.all(|ch| ch.is_ascii_alphanumeric()),
        _ => false,
    }
}

/// Resolve a stored note-icon value for display, exactly like `icons.ts`'s `resolveIcon`:
/// unset → the default file glyph; a component name → that glyph (unknown names fall back to
/// `GravityFileText`, since only the app's own glyphs are ported); anything else → the emoji.
pub fn resolve_note_icon(value: Option<&str>) -> ResolvedNoteIcon {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return ResolvedNoteIcon::Glyph(Icon::GravityFileText);
    };
    if is_component_name(value) {
        ResolvedNoteIcon::Glyph(Icon::from_name(value).unwrap_or(Icon::GravityFileText))
    } else {
        ResolvedNoteIcon::Emoji(SharedString::from(value.to_string()))
    }
}

/// A note's icon: an emoji character at ~0.9×`size`, or a ported stroke glyph at `size`
/// (`IconPickerButton`: component names resolve through [`Icon::from_name`], falling back to
/// `GravityFileText`). The glyph is inked `text-2`, the flat `g-button`'s colour in the list/title.
pub fn note_icon(theme: &Theme, icon: Option<&str>, size: f32) -> AnyElement {
    match resolve_note_icon(icon) {
        ResolvedNoteIcon::Glyph(icon) => icons::icon(icon, size, theme.text_2).into_any_element(),
        ResolvedNoteIcon::Emoji(char_) => div()
            .flex_none()
            .relative()
            .top(px(size * EMOJI_NUDGE_RATIO))
            .text_size(px(size * EMOJI_SIZE_RATIO))
            .line_height(px(size))
            .font_family(tokens::UI_FONT)
            .text_color(theme.text_1)
            .child(char_)
            .into_any_element(),
    }
}

/// The soft rounded-square surface behind a note icon (`.note-list__icon-tile`): 32px, radius 8,
/// `color-mix(in srgb, var(--text-1) 5%, transparent)`. The row's icon-picker button fills it.
pub fn icon_tile(theme: &Theme) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(NOTE_ICON_TILE_SIZE))
        .h(px(NOTE_ICON_TILE_SIZE))
        .rounded(px(NOTE_ICON_TILE_RADIUS))
        .bg(theme.text_1.opacity(0.05))
}

/// A finished tile: the surface plus the note's icon centred at the list row's 14px glyph size.
pub fn icon_tile_with(theme: &Theme, icon: Option<&str>) -> AnyElement {
    icon_tile(theme)
        .child(note_icon(theme, icon, NOTE_ICON_ROW_SIZE))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: &str, contexts: &[&str]) -> BacklinkSource {
        BacklinkSource {
            note: NoteMeta {
                id: id.to_string(),
                title: gn_core::note_text::title_from_file_name(id),
                updated_at: None,
                preview: None,
            },
            contexts: contexts.iter().map(|context| context.to_string()).collect(),
        }
    }

    fn corpus(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(id, body)| (id.to_string(), body.to_string()))
            .collect()
    }

    #[test]
    fn reference_count_sums_every_link_not_every_note() {
        let backlinks = vec![
            source("Work/A.md", &["a [[B]] b", "c [[B]] d"]),
            source("Home/C.md", &["e [[B]] f"]),
        ];
        assert_eq!(reference_count(&backlinks), 3);
        assert_eq!(reference_count(&[]), 0);
    }

    #[test]
    fn header_label_is_singular_and_plural() {
        assert_eq!(header_label(0), "0 linked references");
        assert_eq!(header_label(1), "1 linked reference");
        assert_eq!(header_label(7), "7 linked references");
    }

    #[test]
    fn groups_folders_by_first_appearance_and_keeps_the_rank() {
        // Newest-updated first is the incoming order: Work, Home, Work.
        let backlinks = vec![
            source("Work/B.md", &["b"]),
            source("Home/A.md", &["a"]),
            source("Work/C.md", &["c"]),
        ];
        let groups = group_by_folder(&backlinks);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].folder, "Work");
        let work: Vec<&str> = groups[0]
            .sources
            .iter()
            .map(|source| source.note.id.as_str())
            .collect();
        assert_eq!(work, ["Work/B.md", "Work/C.md"]);
        assert_eq!(groups[1].folder, "Home");
    }

    #[test]
    fn root_notes_group_under_the_empty_folder() {
        let backlinks = vec![source("A.md", &["a"]), source("B.md", &["b"])];
        let groups = group_by_folder(&backlinks);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].folder, "");
        assert_eq!(groups[0].sources.len(), 2);
    }

    #[test]
    fn match_ranges_finds_every_case_insensitive_occurrence() {
        let text = "Release notes and release NOTES";
        assert_eq!(match_ranges(text, "notes"), vec![8..13, 26..31]);
        assert_eq!(
            match_ranges("nothing here", "missing"),
            Vec::<Range<usize>>::new()
        );
        assert_eq!(match_ranges("anything", ""), Vec::<Range<usize>>::new());
        assert_eq!(match_ranges("", "anything"), Vec::<Range<usize>>::new());
    }

    #[test]
    fn match_ranges_matches_at_the_edges() {
        assert_eq!(match_ranges("Note body", "note"), vec![0..4]);
        assert_eq!(match_ranges("body Note", "note"), vec![5..9]);
    }

    #[test]
    fn match_ranges_drops_matches_when_lowercasing_shifts_offsets() {
        // 'İ' lowercases to a longer sequence: the byte offsets in the original string no longer
        // line up, so the helper must skip the match instead of slicing inside a character.
        assert_eq!(
            match_ranges("İstanbul plan", "plan"),
            Vec::<Range<usize>>::new()
        );
        // A match unsupported by the lowercased copy stays safe: no range lands mid-char.
        for range in match_ranges("İstanbul plan", "istanbul") {
            assert!("İstanbul plan".is_char_boundary(range.start));
            assert!("İstanbul plan".is_char_boundary(range.end));
        }
    }

    #[test]
    fn snippet_spans_tile_the_whole_string() {
        let spans = snippet_spans("see [[Target]] for more", "Target");
        // "see [[" then "Target" then "]] for more".
        assert_eq!(
            spans,
            vec![
                SnippetSpan {
                    start: 0,
                    end: 6,
                    matched: false
                },
                SnippetSpan {
                    start: 6,
                    end: 12,
                    matched: true
                },
                SnippetSpan {
                    start: 12,
                    end: 23,
                    matched: false
                },
            ]
        );
        // Spans are contiguous and cover every byte.
        let mut cursor = 0;
        for span in &spans {
            assert_eq!(span.start, cursor);
            cursor = span.end;
        }
        assert_eq!(cursor, "see [[Target]] for more".len());
    }

    #[test]
    fn snippet_spans_without_a_match_is_one_plain_span() {
        assert!(snippet_spans("", "Target").is_empty());
        assert_eq!(
            snippet_spans("plain context", "Target"),
            vec![SnippetSpan {
                start: 0,
                end: 13,
                matched: false
            }]
        );
        assert_eq!(
            snippet_spans("plain context", ""),
            vec![SnippetSpan {
                start: 0,
                end: 13,
                matched: false
            }]
        );
    }

    #[test]
    fn snippet_spans_handles_adjacent_matches() {
        let spans = snippet_spans("abab", "ab");
        let matched: Vec<&str> = spans
            .iter()
            .filter(|span| span.matched)
            .map(|span| &"abab"[span.start..span.end])
            .collect();
        assert_eq!(matched, ["ab", "ab"]);
    }

    #[test]
    fn component_names_follow_the_icons_ts_regex() {
        assert!(is_component_name("Star"));
        assert!(is_component_name("GravityFileText"));
        assert!(is_component_name("A"));
        assert!(is_component_name("H2"));
        // The original regex accepts lowercase too (`/^[A-Za-z][A-Za-z0-9]*$/`).
        assert!(is_component_name("star"));
        assert!(!is_component_name("😀"));
        assert!(!is_component_name("Star_2"));
        assert!(!is_component_name("2Star"));
        assert!(!is_component_name(""));
        assert!(!is_component_name("smile face"));
    }

    #[test]
    fn resolve_note_icon_matches_the_original_resolution() {
        assert_eq!(
            resolve_note_icon(None),
            ResolvedNoteIcon::Glyph(Icon::GravityFileText)
        );
        assert_eq!(
            resolve_note_icon(Some("")),
            ResolvedNoteIcon::Glyph(Icon::GravityFileText)
        );
        // A ported Gravity glyph resolves by component name.
        assert_eq!(
            resolve_note_icon(Some("Gear")),
            ResolvedNoteIcon::Glyph(Icon::Gear)
        );
        // Unknown Gravity names fall back to the default file glyph (only a subset is ported).
        assert_eq!(
            resolve_note_icon(Some("Star")),
            ResolvedNoteIcon::Glyph(Icon::GravityFileText)
        );
        // Any non-component-name value is a literal emoji.
        assert_eq!(
            resolve_note_icon(Some("😀")),
            ResolvedNoteIcon::Emoji(SharedString::new_static("😀"))
        );
    }

    #[test]
    fn wiki_link_index_extracts_each_notes_links() {
        let index = wiki_link_index(&corpus(&[
            ("A.md", "links to [[B]] and [[C|alias]]"),
            ("B.md", "no links"),
        ]));
        let a = &index["A.md"];
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].target, "B");
        assert_eq!(a[1].target, "C|alias");
        assert!(index["B.md"].is_empty());
    }

    #[test]
    fn backlinks_for_finds_the_linking_notes() {
        let notes = vec![
            NoteMeta {
                id: "Learning/SQL Performance Notes.md".to_string(),
                title: "SQL Performance Notes".to_string(),
                updated_at: Some(3),
                preview: None,
            },
            NoteMeta {
                id: "Inbox.md".to_string(),
                title: "Inbox".to_string(),
                updated_at: Some(2),
                preview: None,
            },
            NoteMeta {
                id: "Work/Weekly Review.md".to_string(),
                title: "Weekly Review".to_string(),
                updated_at: Some(1),
                preview: None,
            },
        ];
        let content_by_id = corpus(&[
            ("Inbox.md", "Try [[SQL Performance Notes]] for the plan."),
            (
                "Work/Weekly Review.md",
                "Read [[SQL Performance Notes]] before Friday.",
            ),
            (
                "Learning/SQL Performance Notes.md",
                "self [[SQL Performance Notes]] is ignored",
            ),
        ]);
        let backlinks = backlinks_for(&notes, &content_by_id, "Learning/SQL Performance Notes.md");
        let ids: Vec<&str> = backlinks
            .iter()
            .map(|source| source.note.id.as_str())
            .collect();
        // Newest-updated source first; a note linking to itself is not a backlink.
        assert_eq!(ids, ["Inbox.md", "Work/Weekly Review.md"]);
        assert!(backlinks[0].contexts[0].contains("SQL Performance Notes"));
        let group = group_by_folder(&backlinks);
        assert_eq!(group.len(), 2);
    }
}

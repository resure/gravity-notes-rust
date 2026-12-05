//! "Move to…" picker — `MoveToDialog.tsx` / `MoveToDialog.css`.
//!
//! A filter field over an indented, collapsible folder tree rebuilt from
//! [`gn_core::tree::build_move_targets`]. The note's current folder is shown but disabled; the
//! Root row filters uniformly with the rest. Collapse state belongs to the picker (opening it must
//! not touch the rail's).
//!
//! The picker owns ↑/↓/↵/Esc like the original (`hooks/useListboxNav.ts`): ↑/↓ step the keyboard
//! highlight to the next *selectable* row (clamped at the ends, disabled rows skipped), ↵ commits
//! the highlighted row (nothing is highlighted on an empty filter, so plain Enter never moves the
//! note), Esc closes. The shared model lives in [`listbox`] and is also used by the workspace
//! switcher.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AsyncApp, Context, FontWeight, Hsla, KeyDownEvent, MouseMoveEvent, Pixels,
    SharedString, StyledText, TextRun, WeakEntity, Window, div, prelude::*, px,
};

use gn_core::metadata::with_renamed;
use gn_core::note_text::dirname;
use gn_core::tree::{MoveTargetRow, build_move_targets};

use crate::app::GravityNotes;
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;
use crate::ui::panels::match_ranges;

use super::chrome;
use super::session_mut;

// ── Shared filter-list keyboard model (`hooks/useListboxNav.ts`) ─────────────────────────────

/// The keyboard model the two filter dialogs share. The original binds a DOCUMENT-level keydown
/// listener per open dialog; the port keeps the highlight in a gpui global and feeds it from a
/// `key_down` handler on the dialog body (an ancestor of the focused filter field, so unbound
/// arrows bubble up to it). Enter/Escape arrive through the filter field's own submit/escape
/// callbacks, which dispatch to the commit/close paths below.
pub mod listbox {
    use gpui::{App, Context, Global, ScrollHandle};

    use crate::app::GravityNotes;
    use crate::ui::dialogs::session_mut;

    /// The live keyboard highlight of the open picker (only one picker can be open at a time).
    pub struct State {
        /// Dialog-session generation this highlight belongs to; a new opening resets it.
        generation: u64,
        /// The filter query the highlight was last seeded for; a changed query re-seeds it.
        query: String,
        /// The highlighted row index (`-1` = nothing highlighted).
        pub active: isize,
        /// A pending forced re-seed (the row list changed under the highlight, e.g. a folder was
        /// collapsed), mirroring the hook's items-effect.
        reseed: bool,
        /// Scroll handle of the row list, so the active row scrolls into view as it moves.
        pub scroll: ScrollHandle,
    }

    impl Default for State {
        fn default() -> Self {
            Self {
                generation: 0,
                query: String::new(),
                active: -1,
                reseed: false,
                scroll: ScrollHandle::new(),
            }
        }
    }

    impl Global for State {}

    /// The scroll handle for this sheet's row list (clone it onto the list with `track_scroll`).
    pub fn scroll_handle(cx: &mut App) -> ScrollHandle {
        cx.default_global::<State>().scroll.clone()
    }

    /// Resolve the highlight for this render. Re-seeds when the dialog session changes or the
    /// query changes (the original's `useEffect` on `[open]` / `[ql]` / `[entries]`), and otherwise
    /// keeps the arrow-navigated index while clamping it onto a selectable row when the list
    /// changed underneath it (the hook's clamp effect).
    pub fn sync(
        cx: &mut Context<GravityNotes>,
        query: &str,
        disabled: &[bool],
        seed: isize,
    ) -> isize {
        let generation = session_mut(cx, |session| session.generation);
        let state = cx.default_global::<State>();
        let reseed = state.generation != generation || state.query != query || state.reseed;
        if reseed {
            state.generation = generation;
            state.query = query.to_string();
            state.reseed = false;
            state.active = clamp_active(seed, disabled);
        } else {
            state.active = clamp_active(state.active, disabled);
        }
        state.active
    }

    /// Force the next [`sync`] to re-run its seed logic (called when the row list changes under an
    /// intentional highlight, e.g. a folder collapse).
    pub fn force_reseed(cx: &mut App) {
        cx.default_global::<State>().reseed = true;
    }

    /// The current highlight (`-1` = nothing highlighted).
    pub fn active(cx: &App) -> isize {
        cx.try_global::<State>().map_or(-1, |state| state.active)
    }

    /// Step the highlight one row (`useListboxNav`'s `move`): clamped at the ends, skipping
    /// disabled rows. From nothing highlighted, ↓ lands on the first selectable row and ↑ on the
    /// last.
    pub fn step(cx: &mut App, disabled: &[bool], delta: isize) {
        let state = cx.default_global::<State>();
        state.active = next_index(state.active, disabled.len(), delta, disabled);
    }

    /// Set the highlight directly (row hover / typeahead seeding).
    pub fn set_active(cx: &mut App, index: isize) {
        cx.default_global::<State>().active = index;
    }

    /// Scroll the active row into view (the hook's `scrollIntoView({block: 'nearest'})`).
    pub fn reveal(cx: &mut App) {
        let active = active(cx);
        if active >= 0 {
            cx.default_global::<State>()
                .scroll
                .scroll_to_item(active as usize);
        }
    }

    /// Clamp an index onto a selectable row. A deliberate "nothing highlighted" (`-1`) stays `-1`;
    /// a landed-on-disabled or fell-off-the-end index snaps to the nearest selectable row,
    /// searching down from the old position first, then up from the start (exactly the hook's
    /// items-effect). Returns `-1` when no row is selectable.
    pub fn clamp_active(index: isize, disabled: &[bool]) -> isize {
        if index < 0 {
            return -1;
        }
        let len = disabled.len();
        if len == 0 {
            return -1;
        }
        if (index as usize) < len && !disabled[index as usize] {
            return index;
        }
        let start = (index as usize).min(len - 1);
        for candidate in (0..=start).rev() {
            if !disabled[candidate] {
                return candidate as isize;
            }
        }
        for (candidate, is_disabled) in disabled.iter().enumerate() {
            if !is_disabled {
                return candidate as isize;
            }
        }
        -1
    }

    /// The next selectable row in `delta` direction. Clamped (no wrap-around, matching the hook);
    /// from `-1`, ↓ starts at the top and ↑ at the bottom.
    pub fn next_index(active: isize, len: usize, delta: isize, disabled: &[bool]) -> isize {
        let mut start = active;
        if active < 0 {
            start = if delta > 0 { -1 } else { len as isize };
        }
        let mut candidate = start + delta;
        while candidate >= 0 && (candidate as usize) < len {
            if !disabled[candidate as usize] {
                return candidate;
            }
            candidate += delta;
        }
        active
    }
}

// ── Match highlighting (`components/highlightMatch.tsx`) ─────────────────────────────────────

/// The first case-insensitive occurrence of `query` in `name` (`highlightMatch` marks only the
/// first match). `None` for an empty query or no match.
pub fn first_match(name: &str, query: &str) -> Option<Range<usize>> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    match_ranges(name, query).into_iter().next()
}

/// The first match of `query` in `name` washed in the sheet's accent 30% token — the port of
/// `highlightMatch(name, ql, '__match')`. Pass the row's own font/colour so the marked run paints
/// inline; gpui text runs can't carry the CSS `padding: 0 1px` + radius, so the mark is the glyph
/// background only.
pub fn highlighted_name(
    name: &str,
    query: &str,
    color: Hsla,
    highlight_bg: Hsla,
    weight: FontWeight,
    letter_spacing: Pixels,
) -> StyledText {
    let mut font = gpui::font(tokens::UI_FONT);
    font.weight = weight;
    let run = |len: usize, background: Option<Hsla>| TextRun {
        len,
        font: font.clone(),
        color,
        background_color: background,
        underline: None,
        strikethrough: None,
        letter_spacing: Some(letter_spacing),
    };
    let mut runs = Vec::new();
    match first_match(name, query) {
        None => {
            if !name.is_empty() {
                runs.push(run(name.len(), None));
            }
        }
        Some(range) => {
            if range.start > 0 {
                runs.push(run(range.start, None));
            }
            runs.push(run(range.len(), Some(highlight_bg)));
            if range.end < name.len() {
                runs.push(run(name.len() - range.end, None));
            }
        }
    }
    StyledText::new(SharedString::from(name.to_string())).with_runs(runs)
}

// ── Rows ──────────────────────────────────────────────────────────────────────────────────────

/// One keyboard/click target: the special Root row, then the filtered folder tree.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub has_children: bool,
    pub collapsed: bool,
    pub disabled: bool,
    pub matched: bool,
    pub is_root: bool,
}

pub fn render(
    state: &GravityNotes,
    note_id: String,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let theme = state.theme.clone();
    let app = cx.entity();
    let submit = {
        let app = app.clone();
        move |_window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |this, cx| submit_active(this, cx));
        }
    };
    let input = chrome::ensure_filter(cx, &theme, "Filter folders\u{2026}", submit);
    debug_apply_query(cx, &input, "moveto");
    let query = chrome::query(cx);
    let (collapsed, note_id) = {
        let collapsed = session_mut(cx, |session| session.move_to.collapsed.clone());
        (collapsed, note_id)
    };
    let entries = build_entries(state, &note_id, &collapsed, &query);
    let title = note_title(state, &note_id);
    let disabled: Vec<bool> = entries.iter().map(|entry| entry.disabled).collect();
    // Typeahead: while filtering, highlight the first matching selectable row (else the first
    // selectable one). With an empty filter highlight *nothing* — ↵ is a move, so opening the
    // picker and hitting Enter must not silently yank the note somewhere.
    let seed = seed_index(&entries, &query);
    let active = listbox::sync(cx, &query, &disabled, seed);
    let scroll = listbox::scroll_handle(cx);
    if active >= 0 {
        scroll.scroll_to_item(active as usize);
    }

    let mut list = div()
        .id("move-to-list")
        .flex()
        .flex_col()
        .mt(px(10.0))
        .p(px(4.0))
        .max_h(px(320.0))
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .border_1()
        .border_color(theme.line)
        .rounded(px(tokens::R_MD))
        .bg(theme.bg_panel_2);
    if entries.is_empty() {
        list = list.child(
            div()
                .py(px(18.0))
                .px(px(8.0))
                .text_center()
                .text_size(px(tokens::FS_MENU))
                .line_height(px(18.0))
                .text_color(theme.text_3)
                .child(format!("No folders match \u{201c}{query}\u{201d}")),
        );
    }
    for (index, entry) in entries.iter().enumerate() {
        list = list.child(entry_row(
            &theme,
            &app,
            &note_id,
            entry,
            index,
            active == index as isize,
            &query,
        ));
    }

    let body = div()
        .flex()
        .flex_col()
        .child(chrome::filter_field(&theme, &input))
        .child(list)
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
            handle_filter_key(this, event, cx)
        }));

    let close = {
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |this, cx| this.close_dialog(cx));
        }
    };
    let mut cancel = chrome::footer_button(
        &theme,
        "move-to-cancel",
        "Cancel",
        crate::widgets::button::ButtonVariant::Outlined,
    );
    cancel = cancel.on_click(close);

    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header(format!(
            "Move \u{201c}{title}\u{201d} to\u{2026}"
        )))
        .child(chrome::body(&theme, body))
        .child(chrome::footer([cancel]));
    chrome::frame(&theme, chrome::W_MOVE_TO, card, viewport, cx)
}

/// ↑/↓ filter navigation: step the shared highlight (the original's `useListboxNav` moves; ↵/Esc
/// arrive through the filter field's submit/escape callbacks). Returns early for ⌘/⌥/⇧ chords so
/// they keep their normal meaning while the field is focused.
fn handle_filter_key(
    state: &mut GravityNotes,
    event: &KeyDownEvent,
    cx: &mut Context<GravityNotes>,
) {
    if event.keystroke.modifiers.modified() {
        return;
    }
    let delta = match event.keystroke.key.as_str() {
        "down" => 1,
        "up" => -1,
        _ => return,
    };
    let disabled = disabled_flags(state, cx);
    listbox::step(cx, &disabled, delta);
    listbox::reveal(cx);
    cx.notify();
}

/// The seed highlight for a query, matching `MoveToDialog.tsx`'s typeahead effect: no filter →
/// nothing highlighted; otherwise the first matching selectable row, falling back to the first
/// selectable row.
fn seed_index(entries: &[Entry], query: &str) -> isize {
    if query.trim().is_empty() {
        return -1;
    }
    entries
        .iter()
        .position(|entry| entry.matched && !entry.disabled)
        .or_else(|| entries.iter().position(|entry| !entry.disabled))
        .map_or(-1, |index| index as isize)
}

fn disabled_flags(state: &GravityNotes, cx: &mut Context<GravityNotes>) -> Vec<bool> {
    let query = chrome::query(cx);
    let collapsed = session_mut(cx, |session| session.move_to.collapsed.clone());
    let note_id = current_note_id(state);
    build_entries(state, &note_id, &collapsed, &query)
        .into_iter()
        .map(|entry| entry.disabled)
        .collect()
}

fn current_note_id(state: &GravityNotes) -> String {
    match &state.open_dialog {
        Some(crate::app::DialogKind::MoveTo { note_id }) => note_id.clone(),
        _ => String::new(),
    }
}

fn note_title(state: &GravityNotes, note_id: &str) -> String {
    if let Some(session) = &state.session {
        if session.meta.id == note_id {
            return session.meta.title.clone();
        }
    }
    state
        .active
        .as_ref()
        .and_then(|active| active.notes.iter().find(|note| note.id == note_id))
        .map(|note| note.title.clone())
        .unwrap_or_else(|| "note".to_string())
}

/// The rows the picker shows: Root first (unless filtered out), then the move targets.
pub fn build_entries(
    state: &GravityNotes,
    note_id: &str,
    collapsed: &HashSet<String>,
    query: &str,
) -> Vec<Entry> {
    let Some(active) = &state.active else {
        return Vec::new();
    };
    let current_folder = dirname(note_id);
    let q = query.trim().to_lowercase();
    let root_shown = q.is_empty() || "root".contains(&q);
    let rows: Vec<MoveTargetRow> = build_move_targets(
        &active.folders,
        &active.notes,
        &active.metadata,
        current_folder,
        collapsed,
        query,
    );
    let mut entries: Vec<Entry> = Vec::new();
    if root_shown {
        entries.push(root_entry(current_folder, &q));
    }
    entries.extend(rows.into_iter().map(|row| Entry {
        path: row.path,
        name: row.name,
        depth: row.depth,
        has_children: row.has_children,
        collapsed: row.collapsed,
        disabled: row.disabled,
        matched: row.matched,
        is_root: false,
    }));
    entries
}

/// The special Root destination: filtered like any row (empty query, or one matching "root") and
/// disabled when the note already lives at the root.
pub fn root_entry(current_folder: &str, query: &str) -> Entry {
    Entry {
        path: String::new(),
        name: "Root".to_string(),
        depth: 0,
        has_children: false,
        collapsed: false,
        disabled: current_folder.is_empty(),
        matched: !query.is_empty() && "root".contains(query),
        is_root: true,
    }
}

fn entry_row(
    theme: &Theme,
    app: &gpui::Entity<GravityNotes>,
    note_id: &str,
    entry: &Entry,
    index: usize,
    active: bool,
    query: &str,
) -> impl IntoElement {
    let app = (*app).clone();
    let indent = 12.0 + entry.depth as f32 * 16.0;
    let mut row = div()
        .id(gpui::ElementId::Name(
            format!("move-to-row-{}", entry.path).into(),
        ))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(30.0))
        .pl(px(indent))
        .pr(px(10.0))
        .rounded(px(tokens::R_SM))
        .text_size(px(tokens::FS_UI))
        .line_height(px(tokens::LH_UI))
        .font_weight(FontWeight(500.0))
        // `.move-to__row { letter-spacing: -0.003em }` at 13.5px.
        .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_UI))
        .text_color(if entry.disabled {
            theme.text_4
        } else {
            theme.text_1
        });
    if active {
        row = row.bg(theme.bg_selected_strong);
    }
    if entry.disabled {
        row = row.cursor_default();
    } else {
        let hover_bg = theme.bg_hover;
        row = row.cursor_pointer().hover(move |this| this.bg(hover_bg));
    }
    // Hover tracks the keyboard highlight, exactly like the original's `onMouseMove` (disabled
    // rows never take it).
    {
        let app = app.clone();
        let disabled = entry.disabled;
        row = row.on_mouse_move(move |_event: &MouseMoveEvent, _window, cx: &mut App| {
            if disabled || listbox::active(cx) == index as isize {
                return;
            }
            listbox::set_active(cx, index as isize);
            let app = app.clone();
            let _ = app.update(cx, |_this, cx| cx.notify());
        });
    }

    // Caret slot: a disclosure toggle when the folder has children, else a fixed empty slot.
    if entry.has_children && !entry.is_root {
        let path = entry.path.clone();
        let collapsed = entry.collapsed;
        let toggle = {
            let app = app.clone();
            move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                let path = path.clone();
                let _ = app.update(cx, move |_this, cx| {
                    session_mut(cx, |session| {
                        if !session.move_to.collapsed.remove(&path) {
                            session.move_to.collapsed.insert(path.clone());
                        }
                    });
                    // The row list just changed under an intentional highlight: re-seed like the
                    // hook's items-effect.
                    listbox::force_reseed(cx);
                    cx.notify();
                });
            }
        };
        row = row.child(
            div()
                .id(("move-to-caret", index))
                .flex()
                .items_center()
                .justify_center()
                .w(px(16.0))
                .flex_none()
                .cursor_pointer()
                .text_color(theme.text_4)
                .child(glyph(
                    if collapsed {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    12.0,
                    theme.text_4,
                ))
                .on_click(toggle),
        );
    } else {
        row = row.child(div().w(px(16.0)).flex_none());
    }

    row = row.child(glyph(
        if entry.is_root { "house" } else { "folder" },
        15.0,
        theme.text_4,
    ));
    row = row.child(
        div()
            .flex_1()
            .min_w_0()
            .whitespace_nowrap()
            .overflow_hidden()
            .text_ellipsis()
            .child(highlighted_name(
                &entry.name,
                query,
                if entry.disabled {
                    theme.text_4
                } else {
                    theme.text_1
                },
                theme.accent_selection,
                FontWeight(500.0),
                tokens::track(tokens::TRACK_CHROME, tokens::FS_UI),
            )),
    );
    if entry.disabled {
        row = row.child(
            div()
                .flex_none()
                .text_size(px(tokens::FS_UI_SM))
                .line_height(px(tokens::LH_UI_SM))
                .text_color(theme.text_4)
                .child("current"),
        );
    }
    if !entry.disabled {
        let path = entry.path.clone();
        let note_id = note_id.to_string();
        row = row.on_click(move |_event: &gpui::ClickEvent, _window, cx: &mut App| {
            let app = app.clone();
            let path = path.clone();
            let note_id = note_id.clone();
            let _ = app.update(cx, move |this, cx| {
                move_note(this, cx, note_id.clone(), path.clone());
            });
        });
    }
    row
}

// ── Commit ────────────────────────────────────────────────────────────────────────────────────

/// Enter in the filter: commit the keyboard-highlighted row (`useListboxNav`'s `onEnter`). With an
/// empty filter nothing is highlighted, so opening the picker and hitting Enter does nothing.
pub fn submit_active(state: &mut GravityNotes, cx: &mut Context<GravityNotes>) {
    let active = listbox::active(cx);
    if active < 0 {
        return;
    }
    let note_id = current_note_id(state);
    if note_id.is_empty() {
        return;
    }
    let query = chrome::query(cx);
    let collapsed = session_mut(cx, |session| session.move_to.collapsed.clone());
    let entries = build_entries(state, &note_id, &collapsed, &query);
    let Some(entry) = entries.get(active as usize) else {
        return;
    };
    if entry.disabled {
        return;
    }
    move_note(state, cx, note_id, entry.path.clone());
}

/// Move the note into `dest_folder` (`""` = root), then refresh the workspace + open session.
pub fn move_note(
    state: &mut GravityNotes,
    cx: &mut Context<GravityNotes>,
    note_id: String,
    dest_folder: String,
) {
    let Some(active) = &state.active else {
        return;
    };
    let store = Arc::clone(&active.store);
    let this = cx.entity().downgrade();
    let moving = note_id.clone();
    let task = cx
        .background_executor()
        .spawn(async move { store.move_note(&moving, &dest_folder) });
    let task = cx.spawn(
        async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, move |this, cx| match result {
                Ok(meta) => {
                    let old_id = note_id.clone();
                    let new_id = meta.id.clone();
                    if let Some(active) = this.active.as_mut() {
                        active.metadata = with_renamed(&active.metadata, &old_id, &new_id);
                        let store = Arc::clone(&active.store);
                        let metadata = active.metadata.clone();
                        cx.background_executor()
                            .spawn(async move {
                                let _ = store.write_metadata(&metadata);
                            })
                            .detach();
                    }
                    if let Some(session) = &mut this.session {
                        if session.meta.id == old_id {
                            session.meta = meta.clone();
                        }
                    }
                    this.load_snapshot_with_window(cx);
                    this.close_dialog(cx);
                    this.toast(format!("Moved \u{201c}{}\u{201d}", meta.title), cx);
                    cx.notify();
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        },
    );
    task.detach();
}

// ── GN_DEBUG: seed the filter for captures ───────────────────────────────────────────────────

/// `GN_DEBUG=moveto:<query>` / `GN_DEBUG=workspaces:<query>` (#[cfg(debug_assertions)])
/// pre-fills a filter dialog for a capture — synthetic typing is blocked in unattended sessions.
/// The input's `on_change` is not fired by `set_text`, so the session query is seeded directly;
/// the deferred call avoids mutating an entity during its first render.
pub(crate) fn debug_apply_query(
    cx: &mut Context<GravityNotes>,
    input: &gpui::Entity<crate::widgets::text_input::TextInput>,
    verb: &str,
) {
    #[cfg(debug_assertions)]
    {
        let Some(query) = debug_query(verb) else {
            return;
        };
        if input.read(cx).content() == query {
            return;
        }
        session_mut(cx, |session| session.query = query.clone());
        let input = input.clone();
        cx.defer(move |cx| {
            let _ = input.update(cx, |input, cx| input.set_text(query, cx));
        });
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = (cx, input, verb);
    }
}

#[cfg(debug_assertions)]
fn debug_query(verb: &str) -> Option<String> {
    let script = std::env::var("GN_DEBUG").ok()?;
    let prefix = format!("{verb}:");
    script
        .split(',')
        .find_map(|command| command.trim().strip_prefix(&prefix))
        .map(str::trim)
        .filter(|query| !query.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::listbox::{clamp_active, next_index};
    use super::*;

    #[test]
    fn root_row_filters_and_disables_itself() {
        let root = root_entry("Work", "");
        assert!(!root.disabled);
        assert!(!root.matched);
        // A note already at the root can't move there again.
        assert!(root_entry("", "").disabled);
        // The root matches "root" (and partials) but not other queries.
        assert!(root_entry("", "roo").matched);
        assert!(root_entry("Work", "root").matched);
        assert!(!root_entry("Work", "xyz").matched);
        assert!(!root_entry("Work", "root").disabled);
    }

    // ── listbox: `useListboxNav`'s clamp + step semantics ───────────────────────────────────

    #[test]
    fn arrow_steps_skip_disabled_and_clamp_without_wrapping() {
        // Rows: A, B(disabled), C.
        let disabled = [false, true, false];
        // From nothing highlighted: ↓ → first selectable, ↑ → last selectable.
        assert_eq!(next_index(-1, 3, 1, &disabled), 0);
        assert_eq!(next_index(-1, 3, -1, &disabled), 2);
        assert_eq!(next_index(0, 3, 1, &disabled), 2); // skips B
        assert_eq!(next_index(2, 3, 1, &disabled), 2); // clamped at the end
        assert_eq!(next_index(0, 3, -1, &disabled), 0); // clamped at the start
        // Nothing selectable: the highlight stays put.
        assert_eq!(next_index(1, 2, 1, &[true, true]), 1);
    }

    #[test]
    fn clamp_snaps_a_stale_highlight_onto_a_selectable_row() {
        let disabled = [true, false, true, false];
        // Nothing highlighted stays nothing highlighted.
        assert_eq!(clamp_active(-1, &disabled), -1);
        // Selectable: kept as-is.
        assert_eq!(clamp_active(1, &disabled), 1);
        // A row that became disabled snaps down (toward the start) to the nearest selectable.
        assert_eq!(clamp_active(2, &disabled), 1);
        assert_eq!(clamp_active(0, &disabled), 1);
        // Fell off the end: search down from the old position, then up.
        assert_eq!(clamp_active(9, &disabled), 3);
        // Empty list / nothing selectable.
        assert_eq!(clamp_active(0, &[]), -1);
        assert_eq!(clamp_active(0, &[true, true]), -1);
    }

    #[test]
    fn typeahead_seed_leaves_an_empty_filter_unhighlighted() {
        let entries = vec![
            Entry {
                path: String::new(),
                name: "Root".into(),
                is_root: true,
                ..Entry::default()
            },
            Entry {
                path: "Work".into(),
                name: "Work".into(),
                matched: true,
                ..Entry::default()
            },
        ];
        assert_eq!(seed_index(&entries, ""), -1);
        // First matching selectable row wins.
        assert_eq!(seed_index(&entries, "wor"), 1);
        // No match in a clean tree: the first selectable row (Root) is not pre-highlighted by
        // match, but is the fallback.
        let unmatched = vec![
            Entry {
                name: "Root".into(),
                is_root: true,
                ..Entry::default()
            },
            Entry {
                path: "Work".into(),
                name: "Work".into(),
                ..Entry::default()
            },
        ];
        assert_eq!(seed_index(&unmatched, "zzz"), 0);
        // Nothing selectable (every row disabled): nothing highlighted, Enter is a no-op.
        let all_disabled = vec![Entry {
            disabled: true,
            matched: true,
            ..Entry::default()
        }];
        assert_eq!(seed_index(&all_disabled, "root"), -1);
    }

    // ── highlightMatch ────────────────────────────────────────────────────────────────────────

    #[test]
    fn first_match_is_case_insensitive_and_only_the_first() {
        assert_eq!(first_match("Weekly Review", "weekly"), Some(0..6));
        assert_eq!(first_match("Weekly review weekly", "weekly"), Some(0..6));
        assert_eq!(first_match("Work/Projects", "proj"), Some(5..9));
        assert_eq!(first_match("Work", ""), None);
        assert_eq!(first_match("Work", "zzz"), None);
    }

    #[test]
    fn highlighted_name_washes_only_the_first_match() {
        let color = gpui::black();
        let bg = gpui::red();
        let runs = highlighted_name(
            "Weekly review weekly",
            "weekly",
            color,
            bg,
            FontWeight(500.0),
            px(0.0),
        );
        // The StyledText is opaque; assert the pure range maths the runs derive from.
        let range = first_match("Weekly review weekly", "weekly").unwrap();
        assert_eq!(&"Weekly review weekly"[range], "Weekly");
        // No match / empty query → no wash at all (the original returns the plain string).
        assert_eq!(first_match("Work", ""), None);
        assert_eq!(first_match("Work", "zzz"), None);
    }
}

//! Shared machinery for the popup menus: anchor geometry, the floating card, item dispatch and the
//! small custom rows the stock [`crate::widgets::menu`] kit can't express (workspace status dots,
//! the theme submenu trigger, the note-menu segmented strips).
//!
//! Every menu is a *deferred overlay*: a transparent full-window layer whose `mouse down` closes the
//! menu, with the card floating under its anchor. Positions are recomputed from the same layout
//! constants the panes use ([`Geometry`]), so a menu stays attached while the window resizes.
//!
//! Item rows come from [`crate::widgets::menu::list`]; the action for each row is carried in a
//! parallel `Vec<MenuAction>` so the list stays a plain `&[MenuEntry]`. Selecting an item closes the
//! menu after running its action (Gravity's DropdownMenu behaviour); the in-card controls (the
//! appearance strips, the Reset link, the Theme submenu trigger) run without closing.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AsyncApp, ClipboardItem, Context, Div, ElementId, Hsla, InteractiveElement,
    IntoElement, MouseButton, Pixels, Rgba, SharedString, Size, Stateful, Subscription, WeakEntity,
    Window, div, prelude::*, px,
};

use crate::app::GravityNotes;
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;
use crate::widgets::menu::{self, MENU_ITEM_HEIGHT, MENU_PADDING, MenuEntry, MenuItemData};

pub mod note_actions;
pub mod note_row;
pub mod orb;
pub mod rail_row;
pub mod sort;

/// `.topbar { height: 40px }`.
pub const TOPBAR_HEIGHT: f32 = 40.0;
/// `.note-list__toolbar { height: 40px }`.
pub const LIST_TOOLBAR_HEIGHT: f32 = 40.0;
/// `--topbar-search-width: min(404px, calc(100vw - 2 * 190px))` in the desktop shell.
pub const SEARCH_MAX_WIDTH: f32 = 404.0;
const TOPBAR_SIDE_RESERVE: f32 = 190.0;
/// The orb target is 26px, centred in the 40px bar; Gravity's `Popup` offset is 4px.
pub const ORB_BOTTOM: f32 = (TOPBAR_HEIGHT + 26.0) / 2.0;

/// Gap between an anchor and its floating card (Gravity UI `Popup`'s default `offset`).
pub const ANCHOR_GAP: f32 = 4.0;
/// The orb's menu card — `.topbar__orb-menu { width: 228px }`.
pub const ORB_MENU_WIDTH: f32 = 228.0;
/// The note `⋯` menu — `.note-menu { width: 320px }`.
pub const NOTE_MENU_WIDTH: f32 = 320.0;

// ── Geometry ────────────────────────────────────────────────────────────────────────────────

/// Window-space anchors derived from the chrome's own layout constants.
pub struct Geometry {
    pub width: f32,
    pub height: f32,
    /// Left edge of the orb target (`search_left - 34`).
    pub orb_left: f32,
    /// Left edge of the note list (the rail's width when it is shown, else the window edge).
    pub sidebar_left: f32,
    /// The note list's width (`0` when the left panel is collapsed).
    pub sidebar_width: f32,
}

impl Geometry {
    pub fn new(state: &GravityNotes, viewport: Size<Pixels>) -> Self {
        let width = f32::from(viewport.width);
        let height = f32::from(viewport.height);
        let search_width = SEARCH_MAX_WIDTH.min(width - 2.0 * TOPBAR_SIDE_RESERVE);
        let search_left = width / 2.0 - search_width / 2.0;
        let rail_width = if state.rail_open && !state.sidebar_collapsed {
            state.rail_width
        } else {
            0.0
        };
        let sidebar_width = if state.sidebar_collapsed {
            0.0
        } else {
            state.sidebar_width
        };
        Self {
            width,
            height,
            orb_left: search_left - 34.0,
            sidebar_left: rail_width,
            sidebar_width,
        }
    }

    /// The largest height a card can take without leaving the window.
    pub fn max_card_height(&self, top: f32) -> f32 {
        (self.height - top - 8.0).max(160.0)
    }
}

/// One menu rendered: its floating card(s), already absolutely positioned in the overlay. The
/// orb's Theme submenu is the only menu with a second card.
pub struct BuiltMenu {
    pub cards: Vec<AnyElement>,
}

impl BuiltMenu {
    /// A menu that has nothing to show (its subject vanished): the overlay still catches clicks.
    pub fn empty() -> Self {
        Self { cards: Vec::new() }
    }
}

// ── Actions ──────────────────────────────────────────────────────────────────────────────────

/// One menu action. It gets the window so it can hand focus off (rename commits into the title
/// field) just like a `cx.listener` would.
pub type MenuAction = Rc<dyn Fn(&mut GravityNotes, &mut Window, &mut Context<GravityNotes>)>;

pub fn action(
    run: impl Fn(&mut GravityNotes, &mut Window, &mut Context<GravityNotes>) + 'static,
) -> MenuAction {
    Rc::new(run)
}

/// Run an action against the current view; `close` mirrors DropdownMenu (selecting an item closes).
pub fn attach_action(
    row: Stateful<Div>,
    view: &WeakEntity<GravityNotes>,
    run: MenuAction,
    close: bool,
) -> Stateful<Div> {
    let view = view.clone();
    row.on_click(move |_, window, cx| {
        run_action(&view, &run, window, cx, close);
    })
}

fn run_action(
    view: &WeakEntity<GravityNotes>,
    run: &MenuAction,
    window: &mut Window,
    cx: &mut App,
    close: bool,
) {
    let Some(view) = view.upgrade() else {
        return;
    };
    let run = run.clone();
    let _ = view.update(cx, |this, cx| {
        run(this, window, cx);
        if close {
            this.close_menu(cx);
        }
    });
}

// ── Item lists ──────────────────────────────────────────────────────────────────────────────

/// A menu's rows plus the parallel action table its `list` dispatch indexes into.
#[derive(Default)]
pub struct MenuItems {
    pub entries: Vec<MenuEntry>,
    pub actions: Vec<MenuAction>,
}

impl MenuItems {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn item(mut self, data: MenuItemData, run: MenuAction) -> Self {
        self.entries.push(MenuEntry::Item(data));
        self.actions.push(run);
        self
    }
}

/// Render a menu's rows; selecting one runs its action and closes the menu.
pub fn item_list(theme: &Theme, items: &MenuItems, view: &WeakEntity<GravityNotes>) -> Div {
    let actions = Rc::new(items.actions.clone());
    let view = view.clone();
    menu::list(theme, &items.entries, move |index, window, cx| {
        let Some(run) = actions.get(index) else {
            return;
        };
        run_action(&view, run, window, cx, true);
    })
}

/// Render several row groups with gravity.css's inset hairline between them. Group breaks live in
/// the styled separators here rather than in [`crate::widgets::menu::list`]'s plain ones, whose
/// border takes no theme colour.
pub fn group_list(theme: &Theme, groups: &[MenuItems], view: &WeakEntity<GravityNotes>) -> Div {
    let mut container = div().flex().flex_col();
    for (index, group) in groups.iter().enumerate() {
        if index > 0 {
            container = container.child(hairline(theme));
        }
        container = container.child(item_list(theme, group, view));
    }
    container
}

/// The height [`group_list`] will occupy inside a card (for anchor overflow decisions).
pub fn groups_height(groups: &[MenuItems]) -> f32 {
    if groups.is_empty() {
        return 2.0 * MENU_PADDING;
    }
    let rows: f32 = groups
        .iter()
        .map(|group| items_height(group) - 2.0 * MENU_PADDING)
        .sum();
    rows + 2.0 * MENU_PADDING + 9.0 * (groups.len() as f32 - 1.0)
}

/// The total height a set of rows will occupy inside a card (for anchor overflow decisions).
pub fn items_height(items: &MenuItems) -> f32 {
    2.0 * MENU_PADDING
        + items
            .entries
            .iter()
            .map(|entry| match entry {
                MenuEntry::Item(_) => MENU_ITEM_HEIGHT,
                MenuEntry::Separator => 9.0,
                MenuEntry::Label(_) => 24.0,
            })
            .sum::<f32>()
}

// ── The floating card ──────────────────────────────────────────────────────────────────────

/// A positioned popup card: paper, hairline + shadow-3, 10px radius, 4px padding, scrollable when
/// the window is too short. The card swallows mouse-downs so the overlay's backdrop stays closed.
pub fn card(
    theme: &Theme,
    width: Option<f32>,
    left: f32,
    top: f32,
    max_height: f32,
) -> Stateful<Div> {
    menu::popup(theme, width)
        .absolute()
        .left(px(left))
        .top(px(top))
        .max_h(px(max_height))
        .overflow_y_scroll()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
}

/// The group break from gravity.css: a 1px hairline inset 8px, 4px above and below. Painted as a
/// background (not a 1px border) so it lands on whole device pixels like the original's line.
pub fn hairline(theme: &Theme) -> Div {
    div().h(px(1.0)).mx(px(8.0)).my(px(4.0)).bg(theme.line)
}

// ── Custom rows ────────────────────────────────────────────────────────────────────────────

/// A row in the same recipe as [`crate::widgets::menu::row`], but open-ended about its leading
/// element (the orb's 7px workspace dots) and its trailing hint/chord.
pub fn row(
    theme: &Theme,
    id: impl Into<ElementId>,
    leading: AnyElement,
    label: impl IntoElement,
    hint: Option<SharedString>,
    danger: bool,
    disabled: bool,
) -> Stateful<Div> {
    let t = theme.clone();
    let text_color = if danger { t.danger } else { t.text_1 };
    let hint_color = if danger {
        Hsla {
            a: 0.75,
            ..t.danger
        }
    } else {
        t.text_3
    };
    let mut row = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_h(px(MENU_ITEM_HEIGHT))
        .px(px(8.0))
        .rounded(px(tokens::R_SM))
        .text_size(px(tokens::FS_MENU))
        .line_height(px(28.0))
        // `.g-root .g-menu__item { letter-spacing: -0.003em }`; rows are 13px so -0.039px.
        .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_MENU))
        .text_color(text_color);
    if disabled {
        row = row.opacity(0.5);
    } else {
        row = row.cursor_pointer().hover(move |this| this.bg(t.bg_hover));
    }
    row = row.child(
        div()
            .flex_none()
            .w(px(16.0))
            .h(px(16.0))
            .flex()
            .items_center()
            .justify_center()
            .child(leading),
    );
    row = row.child(
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(label),
    );
    if let Some(hint) = hint {
        row = row.child(
            div()
                .flex_none()
                .text_size(px(12.0))
                // `.gn-menu-hint { font-size: 12px; letter-spacing: 0.02em }` — overrides the row.
                .letter_spacing(tokens::track(tokens::TRACK_HINT, 12.0))
                .text_color(hint_color)
                .child(hint),
        );
    }
    row
}

/// The leading glyph of an ordinary menu row (16px, `--text-3`-ish).
pub fn leading_icon(name: &'static str, color: Hsla) -> AnyElement {
    glyph(name, 16.0, color).into_any_element()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DotKind {
    /// The workspace this window has open.
    Active,
    /// A known folder workspace.
    Neutral,
    /// The orb's save-state failure row.
    Danger,
}

/// `--topbar__ws-dot`: a 7px circle; active is the accent, otherwise an 18% ink wash.
pub fn dot(theme: &Theme, kind: DotKind) -> Div {
    let color = match kind {
        DotKind::Active => theme.accent,
        DotKind::Neutral => Hsla {
            a: 0.18,
            ..theme.text_1
        },
        DotKind::Danger => theme.danger,
    };
    div().w(px(7.0)).h(px(7.0)).rounded_full().bg(color)
}

// ── Segmented strips (the note menu's appearance controls) ─────────────────────────────────

/// One option of a segmented control.
pub struct Segment {
    pub label: SharedString,
    pub selected: bool,
    pub action: MenuAction,
}

/// `--r-md` track at `--bg-selected`, 2px padding and gap; a raised paper pill marks the selection
/// (dark mode raises by going lighter than the track). Equal-width options.
pub fn segmented(
    theme: &Theme,
    id: &'static str,
    segments: Vec<Segment>,
    view: &WeakEntity<GravityNotes>,
) -> Div {
    let t = theme.clone();
    let mut track = div()
        .flex()
        .flex_row()
        .w_full()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(tokens::R_MD))
        .bg(t.bg_selected);
    for (index, segment) in segments.into_iter().enumerate() {
        let mut option = div()
            .id((id, index))
            .flex_1()
            .min_w_0()
            .h(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(tokens::R_SM))
            .text_size(px(tokens::FS_UI_SM))
            .line_height(px(24.0))
            .text_align(gpui::TextAlign::Center)
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(segment.label),
            );
        if segment.selected {
            option = option
                .text_color(t.text_1)
                .font_weight(gpui::FontWeight::MEDIUM)
                .bg(if t.is_dark() {
                    Hsla::from(Rgba {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.1,
                    })
                } else {
                    t.bg_paper
                })
                .shadow(vec![pill_shadow(theme)]);
        } else {
            option = option.text_color(t.text_2);
        }
        let view = view.clone();
        let option = option.on_click(move |_, window, cx| {
            run_action(&view, &segment.action, window, cx, false);
        });
        track = track.child(option);
    }
    track
}

fn pill_shadow(theme: &Theme) -> gpui::BoxShadow {
    let (color, y, blur) = if theme.is_dark() {
        (
            Hsla::from(Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.35,
            }),
            0.5,
            1.0,
        )
    } else {
        (
            Hsla::from(Rgba {
                r: 52.0 / 255.0,
                g: 44.0 / 255.0,
                b: 32.0 / 255.0,
                a: 0.12,
            }),
            1.0,
            2.0,
        )
    };
    gpui::BoxShadow {
        color,
        offset: gpui::point(px(0.0), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.0),
    }
}

// ── Transient submenu state ────────────────────────────────────────────────────────────────

/// Per-window UI state the menus own but `GravityNotes` has no field for: whether the orb's Theme
/// submenu is expanded. Reset whenever the menu closes (see [`reset_transient_state`]).
#[derive(Default)]
pub struct MenuUiState {
    pub theme_submenu_open: bool,
}

impl gpui::Global for MenuUiState {}

pub fn reset_transient_state(cx: &mut App) {
    if cx.has_global::<MenuUiState>() && cx.global::<MenuUiState>().theme_submenu_open {
        cx.default_global::<MenuUiState>().theme_submenu_open = false;
    }
}

pub fn theme_submenu_open(cx: &App) -> bool {
    cx.try_global::<MenuUiState>()
        .is_some_and(|state| state.theme_submenu_open)
}

pub fn set_theme_submenu(open: bool, cx: &mut App) {
    cx.default_global::<MenuUiState>().theme_submenu_open = open;
}

// ── Escape ──────────────────────────────────────────────────────────────────────────────────

/// Holds the app-wide Escape interceptor so it isn't re-registered on every frame.
struct EscapeInterceptor(#[allow(dead_code)] Subscription);

impl gpui::Global for EscapeInterceptor {}

/// A focused text field maps Esc to its own action and consumes the keystroke before the root
/// view's `actions::Escape` handler runs, so an open menu needs a keystroke interceptor (which runs
/// before key bindings) to always swallow Esc while it is up.
pub fn install_escape_handler(cx: &mut Context<GravityNotes>) {
    if cx.has_global::<EscapeInterceptor>() {
        return;
    }
    let view = cx.entity().downgrade();
    let subscription = cx.intercept_keystrokes(move |event: &gpui::KeystrokeEvent, _window, cx| {
        if event.keystroke.key != "escape" {
            return;
        }
        let Some(view) = view.upgrade() else {
            return;
        };
        let mut handled = false;
        let _ = view.update(cx, |this, cx| {
            if this.open_menu.is_some() {
                reset_transient_state(cx);
                this.close_menu(cx);
                handled = true;
            }
        });
        if handled {
            cx.stop_propagation();
        }
    });
    cx.set_global(EscapeInterceptor(subscription));
}

// ── Misc ───────────────────────────────────────────────────────────────────────────────────

/// Copy `[[Title]]` for a note; mirrors `Workspace.tsx`'s `handleCopyNoteLink`.
pub fn copy_note_link(note_id: &str, this: &mut GravityNotes, cx: &mut Context<GravityNotes>) {
    let Some(active) = &this.active else {
        return;
    };
    let Some(note) = active.notes.iter().find(|note| note.id == note_id).cloned() else {
        this.toast("The note is no longer in this workspace", cx);
        return;
    };
    let Some(target) = gn_core::wiki_links::copyable_wiki_link_target_for(&note, &active.notes)
    else {
        this.toast("This note name cannot be represented as a wiki link", cx);
        return;
    };
    cx.write_to_clipboard(ClipboardItem::new_string(
        gn_core::clipboard::wiki_link_clipboard_text(&target),
    ));
    this.toast("Link copied", cx);
}

/// A chord label from the shared shortcut table (`⌘⇧P`, `F2`, …).
pub fn hint(keys: &str) -> SharedString {
    SharedString::from(gn_core::shortcuts::shortcut_hint(keys))
}

// ── App-level helpers the menus need ───────────────────────────────────────────────────────
//
// These live here (same crate, same `GravityNotes`) because they are menu behaviours: notes
// duplicate/trash/reveal from a row rather than from the open session, and the appearance
// overrides are written only from the note menu.

impl GravityNotes {
    /// Write one field of the open note's appearance override and persist the sidecar. `None`
    /// clears the field, so the note inherits the workspace/app value again.
    fn set_note_appearance_override(
        &mut self,
        font: Option<Option<crate::theme::EditorFont>>,
        width: Option<Option<crate::theme::TextWidth>>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let id = session.meta.id.clone();
        let Some(active) = self.active.as_mut() else {
            return;
        };
        let mut next = active
            .metadata
            .appearances
            .get(&id)
            .cloned()
            .unwrap_or_default();
        if let Some(font) = font {
            next.editor_font = font.map(|font| font.key().to_string());
        }
        if let Some(width) = width {
            next.text_width = width.map(|width| width.key().to_string());
        }
        active.metadata = gn_core::metadata::with_note_appearance(&active.metadata, &id, &next);
        let metadata = active.metadata.clone();
        let store = Arc::clone(&active.store);
        cx.background_executor()
            .spawn(async move {
                let _ = store.write_metadata(&metadata);
            })
            .detach();
        self.apply_theme(cx);
    }

    /// The note menu's Font strip: a concrete face overrides, `None` inherits.
    pub fn set_note_editor_font(
        &mut self,
        font: Option<crate::theme::EditorFont>,
        cx: &mut Context<Self>,
    ) {
        self.set_note_appearance_override(Some(font), None, cx);
    }

    /// The note menu's Text width strip.
    pub fn set_note_text_width(
        &mut self,
        width: Option<crate::theme::TextWidth>,
        cx: &mut Context<Self>,
    ) {
        self.set_note_appearance_override(None, Some(width), cx);
    }

    /// The panel's `Reset` link: drop the whole override (both strips go back to Default).
    pub fn reset_note_appearance(&mut self, cx: &mut Context<Self>) {
        self.set_note_appearance_override(Some(None), Some(None), cx);
    }

    /// Duplicate any listed note ("… copy" beside the original) — the row menu's Duplicate.
    pub fn duplicate_note_by_id(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let this = cx.entity().downgrade();
        let task = cx.background_executor().spawn(async move {
            let note = store.get(&id)?;
            let parent = gn_core::note_text::dirname(&note.meta.id).to_string();
            let title = format!("{} copy", note.meta.title);
            let meta = store.create(
                &title,
                &parent,
                gn_core::note_text::MD_EXT,
                &gn_core::types::NoteCreateOptions::default(),
            )?;
            store.save(&meta.id, &note.content, 0)?;
            Ok::<_, gn_core::storage::StoreError>(meta.id)
        });
        cx.spawn(
            async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| match task.await {
                Ok(new_id) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(active) = &mut this.active {
                            let now = crate::storage::now_ms();
                            active.metadata = gn_core::metadata::with_created_stamp(
                                &active.metadata,
                                &new_id,
                                now,
                            );
                        }
                        this.load_snapshot_with_window(cx);
                        this.open_note(new_id, cx);
                    });
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.toast(error.to_string(), cx));
                }
            },
        )
        .detach();
    }

    /// Soft-delete any listed note — the row menu's Delete (mirrors `trash_open_note`).
    pub fn trash_note_by_id(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let title = active
            .notes
            .iter()
            .find(|note| note.id == id)
            .map(|note| note.title.clone())
            .or_else(|| {
                self.session
                    .as_ref()
                    .filter(|session| session.meta.id == id)
                    .map(|session| session.meta.title.clone())
            })
            .unwrap_or_else(|| gn_core::note_text::basename(&id).to_string());
        let original_path = gn_core::note_text::dirname(&id).to_string();
        let created = active.metadata.created.get(&id).cloned();
        let icon = active.metadata.icons.get(&id).cloned();
        let appearance = active.metadata.appearances.get(&id).cloned();
        let id_for_task = id.clone();
        let task = cx
            .background_executor()
            .spawn(async move { store.trash(&id_for_task) });
        let this = cx.entity().downgrade();
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(trash_id) => {
                    let mut metadata_written = None;
                    if let Some(active) = &mut this.active {
                        let entry = gn_core::types::TrashEntry {
                            id: trash_id,
                            title: title.clone(),
                            original_path: original_path.clone(),
                            trashed_at: crate::storage::now_ms(),
                            created,
                            icon,
                            appearance,
                        };
                        active.metadata =
                            gn_core::metadata::with_trashed(&active.metadata, &id, entry);
                        if this
                            .session
                            .as_ref()
                            .is_some_and(|session| session.meta.id == id)
                        {
                            // The open note just left the vault: clear the sidecar's active id.
                            active.metadata =
                                gn_core::metadata::with_active(&active.metadata, None);
                        }
                        metadata_written =
                            Some((Arc::clone(&active.store), active.metadata.clone()));
                    }
                    if let Some((store, metadata)) = metadata_written {
                        cx.background_executor()
                            .spawn(async move {
                                let _ = store.write_metadata(&metadata);
                            })
                            .detach();
                    }
                    if this
                        .session
                        .as_ref()
                        .is_some_and(|session| session.meta.id == id)
                    {
                        this.session = None;
                    }
                    this.load_snapshot_with_window(cx);
                    this.toast(format!("Moved \u{201c}{title}\u{201d} to Trash"), cx);
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        })
        .detach();
    }

    /// Reveal a note/folder path in the OS file manager (Reveal in Finder).
    pub fn reveal_path(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let task = cx
            .background_executor()
            .spawn(async move { store.reveal(&path) });
        let this = cx.entity().downgrade();
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            if let Err(error) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.toast(format!("Could not reveal in Finder: {error}"), cx)
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_menu_rows_carry_the_item_tracking() {
        let theme = Theme::default();
        let mut row = row(
            &theme,
            "custom-row",
            div().into_any_element(),
            "Settings…",
            Some("⌘,".into()),
            false,
            false,
        );
        let spacing = gpui::Styled::text_style(&mut row)
            .as_ref()
            .and_then(|text| text.letter_spacing);
        assert_eq!(
            spacing,
            Some(tokens::track(tokens::TRACK_CHROME, tokens::FS_MENU))
        );
    }
}

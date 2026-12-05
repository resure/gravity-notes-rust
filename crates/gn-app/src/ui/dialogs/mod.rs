//! Modal dialogs — one module per sheet in the original (`SettingsDialog.tsx`,
//! `ShortcutsDialog.tsx`, `TrashDialog.tsx`, `AttachmentsDialog.tsx`, `MoveToDialog.tsx`,
//! `IconPicker.tsx`, `WorkspaceSwitcherDialog.tsx`, `AboutDialog.tsx`, …).
//!
//! Chrome comes from [`crate::widgets::dialog`] (12px radius card, hairline, shadow-4, scrim) via
//! [`chrome::frame`]. Each sheet is a pure function of the app state; its transient state (filter
//! query, async-loaded trash/attachment rows, a pending destructive confirmation) lives in the
//! [`DialogSession`] global and is reset whenever the open sheet changes. Actions dispatch through
//! `GravityNotes` methods or the module-local free functions next to each sheet.
//!
//! Closing: a click on the scrim closes the sheet (each card swallows its own clicks), and Escape
//! closes it through the app's global Escape ladder (`GravityNotes::on_escape` → `close_overlays`);
//! filter inputs additionally close on Escape so the field can't swallow the key.

use std::collections::{BTreeMap, HashSet};

use gpui::{AnyElement, Context, Entity, FocusHandle, Global, Pixels, Size};

use crate::app::{DialogKind, GravityNotes};
use crate::widgets::text_input::TextInput;

pub mod about;
pub mod attachments;
pub mod chrome;
pub mod icon_picker;
pub mod move_to;
pub mod settings;
pub mod shortcuts;
pub mod trash;
pub mod update;
pub mod workspace_switcher;

/// Everything one opening of a sheet remembers. Opening a different sheet replaces the whole
/// session, so no filter text or half-confirmed delete can leak between sheets.
pub struct DialogSession {
    /// The sheet this session belongs to (`None` when no sheet is open).
    pub active: Option<DialogKind>,
    /// The shared filter field of the sheet, created on its first render.
    pub filter: Option<Entity<TextInput>>,
    /// The sheet's own focus handle: focusing the card keeps Escape on the app's ladder instead
    /// of being swallowed by whatever field had focus when the sheet opened.
    pub focus: Option<FocusHandle>,
    /// Bumped whenever the session is replaced. Async loads capture it and drop their result if
    /// the user has since switched sheets, so a slow trash/attachments read can't land in another
    /// sheet's state.
    pub generation: u64,
    /// The live filter text.
    pub query: String,
    pub settings: SettingsState,
    pub trash: TrashState,
    pub attachments: AttachmentsState,
    pub move_to: MoveToState,
    pub icon_picker: IconPickerState,
}

impl Default for DialogSession {
    fn default() -> Self {
        Self {
            active: None,
            filter: None,
            focus: None,
            generation: 0,
            query: String::new(),
            settings: SettingsState::default(),
            trash: TrashState::default(),
            attachments: AttachmentsState::default(),
            move_to: MoveToState::default(),
            icon_picker: IconPickerState::default(),
        }
    }
}

impl Global for DialogSession {}

/// Run `f` with the live dialog session, creating it on the first sheet render. A closure keeps the
/// borrow scoped to the call (the sheets need `cx` again for callbacks between updates).
pub fn session_mut<R>(
    cx: &mut Context<GravityNotes>,
    f: impl FnOnce(&mut DialogSession) -> R,
) -> R {
    if !cx.has_global::<DialogSession>() {
        cx.set_global(DialogSession::default());
    }
    f(cx.global_mut::<DialogSession>())
}

// ── Per-sheet transient state ───────────────────────────────────────────────────────────────

#[derive(Default)]
pub struct SettingsState {
    /// Whether the "New files › Folder" inline picker is expanded.
    pub folder_picker_open: bool,
}

#[derive(Default)]
pub struct TrashState {
    pub loading: bool,
    pub loaded: bool,
    pub rows: Vec<TrashRow>,
    pub pending: Option<TrashPending>,
}

#[derive(Clone, Debug, Default)]
pub struct TrashRow {
    /// `.trash/…` handle passed back to `restore` / `purge`.
    pub id: String,
    pub title: String,
    /// Original folder (`""` = root).
    pub original_path: String,
    /// Deletion time (epoch ms); `0` when the registry has no stamp.
    pub trashed_at: i64,
}

/// A destructive Trash action waiting for confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrashPending {
    Purge { id: String, title: String },
    Empty,
}

#[derive(Default)]
pub struct AttachmentsState {
    pub loading: bool,
    pub loaded: bool,
    pub rows: Vec<AttachmentRow>,
    /// `Attachments/…` ref → number of notes (live + trashed) that reference it.
    pub usage: BTreeMap<String, usize>,
    pub sort: AttachmentsSort,
    pub pending: Option<AttachmentsPending>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AttachmentsSort {
    #[default]
    Recent,
    Size,
    Name,
}

impl AttachmentsSort {
    pub fn index(self) -> usize {
        match self {
            AttachmentsSort::Recent => 0,
            AttachmentsSort::Size => 1,
            AttachmentsSort::Name => 2,
        }
    }

    pub fn from_index(index: usize) -> Self {
        match index {
            1 => AttachmentsSort::Size,
            2 => AttachmentsSort::Name,
            _ => AttachmentsSort::Recent,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct AttachmentRow {
    /// `Attachments/<name>` reference.
    pub ref_: String,
    pub name: String,
    pub size: u64,
    pub updated_at: Option<i64>,
    pub used_by: usize,
}

/// A destructive attachment delete waiting for confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentsPending {
    pub refs: Vec<String>,
    pub used_by: usize,
    pub label: String,
    pub bulk: bool,
}

#[derive(Default)]
pub struct MoveToState {
    /// The picker's own collapse set (opening it must not touch the rail's).
    pub collapsed: HashSet<String>,
}

#[derive(Default)]
pub struct IconPickerState {
    pub tab: IconTab,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconTab {
    #[default]
    All,
    Icons,
    Emoji,
}

impl IconTab {
    pub fn index(self) -> usize {
        match self {
            IconTab::All => 0,
            IconTab::Icons => 1,
            IconTab::Emoji => 2,
        }
    }

    pub fn from_index(index: usize) -> Self {
        match index {
            1 => IconTab::Icons,
            2 => IconTab::Emoji,
            _ => IconTab::All,
        }
    }
}

// ── Render ─────────────────────────────────────────────────────────────────────────────────

/// Render the open dialog, if any, as a full-window deferred overlay.
pub fn render(
    state: &GravityNotes,
    viewport: Size<Pixels>,
    cx: &mut Context<GravityNotes>,
) -> Option<AnyElement> {
    // Start a fresh session whenever the open sheet changes (including close → open), bumping the
    // generation so in-flight loads from the previous sheet become no-ops.
    let open = state.open_dialog.clone();
    let (changed, previous_generation) = match cx.try_global::<DialogSession>() {
        Some(session) => (session.active != open, session.generation),
        None => (true, 0),
    };
    if changed {
        cx.set_global(DialogSession {
            active: open.clone(),
            generation: previous_generation.wrapping_add(1),
            ..DialogSession::default()
        });
        // Focus the sheet's card so Escape reaches the app's global ladder even when the search
        // field (or a title editor) had focus when the sheet opened. Filter sheets re-focus their
        // input on top of this a frame later.
        chrome::focus_layer(cx);
    }

    let kind = state.open_dialog.clone()?;
    Some(match kind {
        DialogKind::Settings => settings::render(state, viewport, cx),
        DialogKind::Shortcuts => shortcuts::render(state, viewport, cx),
        DialogKind::About => about::render(state, viewport, cx),
        DialogKind::Trash => trash::render(state, viewport, cx),
        DialogKind::Attachments => attachments::render(state, viewport, cx),
        DialogKind::MoveTo { note_id } => move_to::render(state, note_id, viewport, cx),
        DialogKind::IconPicker { note_id } => icon_picker::render(state, note_id, viewport, cx),
        DialogKind::WorkspaceSwitcher => workspace_switcher::render(state, viewport, cx),
        DialogKind::Update => update::render(state, viewport, cx),
        DialogKind::ConfirmDeleteFolder { path } => {
            workspace_switcher::render_confirm_delete_folder(state, path, viewport, cx)
        }
    })
}

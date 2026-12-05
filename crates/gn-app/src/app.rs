//! Application state, persistence wiring and the root workspace view.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AsyncApp, Context, Entity, Focusable as _, IntoElement, Render, SharedString, Task, WeakEntity,
    Window, WindowAppearance, div, prelude::*, px,
};

use gn_core::metadata::order_notes;
use gn_core::storage::FileSystemNoteStore;
use gn_core::storage::watch::{FolderWatcher, watch_folder};
use gn_core::tree::{FolderDisclosureMode, FolderRow, build_folder_tree, notes_in_folder};
use gn_core::types::{NoteMeta, NotesMetadata, OtherFile, SortMode};

use crate::editor::source_editor::{SourceEditor, SourceEditorOptions, SourceEditorTheme};
use crate::prefs::{
    AppPrefs, FontPref, PersistedState, ThemePref, WidthPref, WorkspaceUiState,
    effective_editor_font, effective_text_width,
};
use crate::storage::{Store, WorkspaceEntry, load_workspaces, probe_folder, touch_workspace};
use crate::theme::{self, Accent, EditorFont, TextWidth, Theme, ThemeMode};
use crate::ui;
use crate::ui::block_editor::{BlockEditor, BlockEditorOptions};
use crate::widgets::text_input::{InputStyle, TextInput};

/// Which surface the open note is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorMode {
    Blocks,
    Source,
    Preview,
}

impl Default for EditorMode {
    fn default() -> Self {
        EditorMode::Blocks
    }
}

/// Why autosave is paused: the file changed (or vanished) underneath the editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    ChangedOnDisk,
    Deleted,
}

/// The open note's live session.
pub struct NoteSession {
    pub meta: NoteMeta,
    /// Canonical body exactly as the store hands it back (`read_note_content`).
    pub content: String,
    pub loaded: bool,
    pub dirty: bool,
    pub mode: EditorMode,
    /// mtime the save baseline was taken at (optimistic concurrency).
    pub base_updated_at: i64,
    /// The note opened on the source surface because the block model can't represent it.
    pub forced_source: bool,
    /// Set when a save was refused because the file changed underneath us; autosave pauses.
    pub conflict: Option<ConflictKind>,
}

/// One open folder plus everything its panes render.
pub struct ActiveWorkspace {
    pub entry: WorkspaceEntry,
    pub store: Store,
    pub notes: Vec<NoteMeta>,
    pub folders: Vec<String>,
    pub files: Vec<OtherFile>,
    pub metadata: NotesMetadata,
    pub ready: bool,
    pub error: Option<String>,
}

impl ActiveWorkspace {
    pub fn path(&self) -> &std::path::Path {
        std::path::Path::new(&self.entry.path)
    }
}

/// Gate state before a workspace is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateState {
    /// Bootstrapping the remembered workspace — no gate UI for the first 300ms.
    Loading,
    Choosing,
    NeedsPermission(String),
    Error(String),
}

/// Breakpoint of the single-pane push layout (`useIsNarrow.ts`'s `MOBILE_MAX_WIDTH`).
pub const MOBILE_MAX_WIDTH: f32 = 700.0;

/// Which pane the narrow layout is showing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MobilePane {
    #[default]
    List,
    Editor,
}

/// Inline editing in the folder rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderEdit {
    /// Rename the folder at this path.
    Rename(String),
    /// Create a subfolder under this parent path (`""` = vault root).
    New(String),
}

/// What a freshly opened window should show. The default request restores the last-used workspace
/// and its sidecar's open note; an explicit workspace/note is used by "Open in New Window".
#[derive(Clone, Default)]
pub struct LaunchRequest {
    pub workspace: Option<crate::storage::WorkspaceEntry>,
    pub note: Option<String>,
}

/// Which popup menu is open, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuKind {
    /// The orb's app-wide menu (workspaces, export/import, theme, settings, …).
    Orb,
    /// The note list's sort picker.
    Sort,
    /// The top bar's note `⋯` menu (appearance strips + file actions).
    NoteActions,
    /// A rail row's context menu.
    RailRow(String),
    /// A note list row's `⋯` menu.
    NoteRow(String),
}

/// Which modal dialog is open, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Settings,
    Shortcuts,
    About,
    Trash,
    Attachments,
    WorkspaceSwitcher,
    MoveTo { note_id: String },
    IconPicker { note_id: String },
    ConfirmDeleteFolder { path: String },
    Update,
}

/// The software-updater state shown by [`DialogKind::Update`].
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum UpdateStatus {
    /// Never checked in this session.
    #[default]
    Idle,
    /// A manifest check is in flight.
    Checking,
    /// The manifest reports the running version (or older).
    UpToDate,
    /// A newer release exists.
    Available {
        version: String,
        notes: Option<String>,
        /// The release page to open from the dialog's Download button.
        url: String,
    },
    /// The check failed (offline, malformed manifest, …).
    Error(String),
}

/// The update manifest the original's Tauri updater polls.
pub const UPDATE_MANIFEST_URL: &str =
    "https://github.com/resure/gravity-notes/releases/latest/download/latest.json";
/// The human-facing release page the dialog's Download button opens.
pub const UPDATE_RELEASES_URL: &str = "https://github.com/resure/gravity-notes/releases/latest";

/// The in-memory full-text search index (the original's `contentById` + `lowerById`).
#[derive(Clone, Debug, Default)]
pub struct Corpus {
    pub content: std::collections::HashMap<String, String>,
    pub lower: std::collections::HashMap<String, String>,
}

/// A live divider drag.
#[derive(Clone, Copy, Debug)]
pub struct PanelResize {
    pub side: crate::ui::panel_resizer::PanelSide,
    pub start_x: f32,
    pub start_width: f32,
    pub viewport_width: f32,
}

/// A transient message over the panes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub message: String,
}

/// The orb's save indicator.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum SaveState {
    #[default]
    Saved,
    Saving,
    Error(String),
    Conflict,
}

/// Root state for one window.
pub struct GravityNotes {
    // Appearance
    pub prefs: AppPrefs,
    pub theme: Theme,
    pub system_dark: bool,
    pub persisted: PersistedState,

    // Workspaces
    pub workspaces: Vec<WorkspaceEntry>,
    pub active: Option<ActiveWorkspace>,
    pub gate: GateState,
    pub ui: WorkspaceUiState,

    // Navigation
    pub search_input: Entity<TextInput>,
    /// The note title field (commits a rename on blur/Enter).
    pub title_input: Entity<TextInput>,
    title_blur: Option<gpui::Subscription>,
    /// Bumped on every edit; a debounced save only lands if its generation is still current.
    save_generation: u64,
    pub search: String,
    pub selected_folder: Option<String>,
    pub expanded_folders: Vec<String>,
    pub rail_width: f32,
    pub sidebar_width: f32,
    pub rail_open: bool,
    pub sidebar_collapsed: bool,

    // The open note
    pub session: Option<NoteSession>,
    pub scrolling_to_open: bool,

    /// The open popup menu, if any (rendered as a deferred overlay).
    pub open_menu: Option<MenuKind>,
    /// The open modal dialog, if any.
    pub open_dialog: Option<DialogKind>,
    /// Autosave / conflict state carried by the orb.
    pub save_state: SaveState,
    /// Toasts (errors and notices) shown over the panes.
    pub toasts: Vec<Toast>,
    next_toast_id: u64,
    /// Note-visit history for ⌘⌥[ / ⌘⌥].
    pub history: Vec<String>,
    pub history_index: usize,
    /// Full-text search corpus (bodies + lowercased bodies), loaded after the workspace snapshot.
    pub corpus: Option<Corpus>,
    /// Re-applies the theme when the OS appearance changes (system theme preference).
    _appearance_subscription: Option<gpui::Subscription>,
    /// The live folder watcher for the active workspace (external edits).
    watcher: Option<FolderWatcher>,
    _watch_task: Option<Task<()>>,
    /// An in-flight panel-divider drag (width is applied live, persisted on release).
    pub resizing: Option<PanelResize>,
    /// The narrow layout's active pane (ignored on wide windows).
    pub mobile_pane: MobilePane,
    /// The narrow layout's folder drawer (the rail is an overlay there, like the original's phone UI).
    pub mobile_rail_open: bool,
    /// `⌘’` peek: with the left panel collapsed, the list opens as a transient overlay; a second
    /// press (or Escape) dismisses it. Matches the original's `peekSidebar` action.
    pub peeking_sidebar: bool,
    /// The software-updater check state (the original's Tauri updater, minus the bundle swap).
    pub update: UpdateStatus,
    /// True when this window was opened for one note ("Open in New Window"): its native title
    /// tracks the note, while workspace windows show "<workspace> — Gravity Notes".
    note_window: bool,
    /// The currently applied native window title (avoids re-setting it every frame).
    window_title: String,
    /// Inline rename in the note list: the note being renamed, and the field's entity.
    pub renaming_note: Option<String>,
    /// Inline editing in the folder rail (rename a folder or name a new subfolder).
    pub folder_edit: Option<FolderEdit>,
    pub rename_input: Entity<TextInput>,
    /// A note this window should open once its workspace snapshot lands (new-window requests).
    pending_open_note: Option<String>,
    /// Row under the pointer, for the hover-revealed `⋯` affordances.
    pub hovered_note: Option<String>,
    pub hovered_folder: Option<String>,
    /// Focus the search box once the first workspace snapshot lands (the original autofocuses it).
    search_focus_pending: bool,
    /// A mode switch or note open asked for keyboard focus on the (new) surface.
    mode_focus_pending: bool,
    /// The source-mode editor entity (recreated per note/session).
    pub source_editor: Option<gpui::Entity<SourceEditor>>,
    source_editor_note: Option<String>,
    source_editor_style: Option<(EditorFont, ThemeMode, crate::prefs::AccentPref)>,
    /// The block editor entity for the open note (Markdown notes in Blocks mode).
    pub block_editor: Option<gpui::Entity<BlockEditor>>,
    block_editor_note: Option<String>,
    block_editor_style: Option<(
        EditorFont,
        ThemeMode,
        crate::prefs::AccentPref,
        TextWidth,
        bool,
    )>,

    // async bookkeeping (dropping a Task cancels it)
    _load_task: Option<Task<()>>,
    _note_task: Option<Task<()>>,
    _save_task: Option<Task<()>>,
}

impl GravityNotes {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_with(window, cx, LaunchRequest::default())
    }

    pub fn new_with(window: &mut Window, cx: &mut Context<Self>, launch: LaunchRequest) -> Self {
        let persisted = PersistedState::load();
        let prefs = persisted.prefs();
        let system_dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let mode = prefs.theme.resolve(system_dark);
        let accent = prefs.accent.value();
        let theme = Theme::new(mode, accent);
        let mut workspaces = load_workspaces();
        if let Some(requested) = &launch.workspace {
            match workspaces.iter_mut().find(|entry| entry.id == requested.id) {
                Some(entry) => *entry = requested.clone(),
                None => workspaces.push(requested.clone()),
            }
        }
        let search_input = Self::make_search_input(&theme, cx);
        let title_input = Self::make_title_input(&theme, prefs.editor_font, cx);
        let rename_input = Self::make_rename_input(&theme, cx);

        let last = launch
            .workspace
            .as_ref()
            .map(|entry| entry.id.clone())
            .or_else(|| persisted.prefs.last_active_workspace.clone())
            .filter(|id| workspaces.iter().any(|entry| &entry.id == id))
            .or_else(|| workspaces.first().map(|entry| entry.id.clone()));

        let mut this = Self {
            prefs,
            theme,
            system_dark,
            persisted,
            workspaces,
            active: None,
            gate: if last.is_some() {
                GateState::Loading
            } else {
                GateState::Choosing
            },
            ui: WorkspaceUiState::default(),
            search_input,
            title_input,
            rename_input,
            renaming_note: None,
            folder_edit: None,
            title_blur: None,
            save_generation: 0,
            search: String::new(),
            selected_folder: None,
            expanded_folders: Vec::new(),
            rail_width: ui::folder_rail::RAIL_DEFAULT_WIDTH,
            sidebar_width: ui::note_list::SIDEBAR_DEFAULT_WIDTH,
            rail_open: true,
            sidebar_collapsed: false,
            session: None,
            scrolling_to_open: false,
            open_menu: None,
            open_dialog: None,
            save_state: SaveState::Saved,
            toasts: Vec::new(),
            next_toast_id: 1,
            history: Vec::new(),
            history_index: 0,
            corpus: None,
            _appearance_subscription: None,
            watcher: None,
            _watch_task: None,
            mobile_pane: MobilePane::List,
            mobile_rail_open: false,
            peeking_sidebar: false,
            update: UpdateStatus::Idle,
            note_window: launch.note.is_some(),
            window_title: "Gravity Notes".to_string(),
            pending_open_note: launch.note.clone(),
            resizing: None,
            hovered_note: None,
            hovered_folder: None,
            search_focus_pending: true,
            mode_focus_pending: false,
            source_editor: None,
            source_editor_note: None,
            source_editor_style: None,
            block_editor: None,
            block_editor_note: None,
            block_editor_style: None,
            _load_task: None,
            _note_task: None,
            _save_task: None,
        };

        this._appearance_subscription =
            Some(cx.observe_window_appearance(window, |this, window, cx| {
                let dark = matches!(
                    window.appearance(),
                    WindowAppearance::Dark | WindowAppearance::VibrantDark
                );
                if this.system_dark != dark {
                    this.system_dark = dark;
                    if this.prefs.theme == crate::prefs::ThemePref::System {
                        this.apply_theme(cx);
                    }
                }
            }));
        if let Some(id) = last {
            if let Some(entry) = this.workspaces.iter().find(|entry| entry.id == id).cloned() {
                let store = Self::open_store(&entry);
                match store {
                    Ok(store) => this.start_workspace(entry, store, cx),
                    Err(error) => {
                        this.gate = GateState::Error(format!(
                            "Could not open \u{201c}{}\u{201d}: {error}",
                            entry.label
                        ));
                    }
                }
            }
        }
        this
    }

    fn make_search_input(theme: &Theme, cx: &mut Context<Self>) -> Entity<TextInput> {
        let style = InputStyle {
            font_family: theme::UI_FONT.into(),
            font_weight: gpui::FontWeight::NORMAL,
            font_size: 12.5,
            line_height: 18.0,
            text_color: theme.text_1,
            placeholder_color: theme.text_3,
            selection_color: theme.text_selection(),
            caret_color: theme.text_1,
            letter_spacing: Some(theme::track(theme::TRACK_CHROME, 12.5)),
        };
        let app = cx.entity();
        let app_submit = app.clone();
        let app_escape = app.clone();
        cx.new(|cx| {
            TextInput::new(style, cx)
                .placeholder("Search or create a note\u{2026}")
                .on_change(move |text, cx| {
                    let text = text.to_string();
                    let _ = app.update(cx, |this, cx| {
                        this.set_search(text, cx);
                    });
                })
                .on_submit(move |_window, cx| {
                    let _ = app_submit.update(cx, |this, cx| this.submit_search(cx));
                })
                .on_escape(move |_window, cx| {
                    let _ = app_escape.update(cx, |this, cx| {
                        if !this.search.is_empty() {
                            let input = this.search_input.clone();
                            let _ = input.update(cx, |input, cx| input.clear(cx));
                            this.search.clear();
                            cx.notify();
                        } else {
                            this.session = None;
                            cx.notify();
                        }
                    });
                })
        })
    }

    fn make_title_input(
        theme: &Theme,
        font_pref: FontPref,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        let serif = font_pref == FontPref::Serif;
        let style = InputStyle {
            font_family: if serif {
                theme::SERIF_FONT.into()
            } else {
                theme::UI_FONT.into()
            },
            font_weight: if serif {
                gpui::FontWeight::NORMAL
            } else {
                gpui::FontWeight::SEMIBOLD
            },
            font_size: theme::FS_H1,
            line_height: theme::LH_H1,
            text_color: theme.text_1,
            placeholder_color: theme.text_4,
            selection_color: theme.text_selection(),
            caret_color: theme.text_1,
            letter_spacing: Some(theme::track(theme::TRACK_TITLE, theme::FS_H1)),
        };
        let app = cx.entity();
        let app2 = app.clone();
        cx.new(|cx| {
            TextInput::new(style, cx)
                .placeholder("Untitled")
                .on_submit(move |window, cx| {
                    let _ = app.update(cx, |this, cx| this.commit_title_and_focus_body(window, cx));
                })
                .on_escape(move |_window, cx| {
                    let _ = app2.update(cx, |this, cx| {
                        let title = this
                            .session
                            .as_ref()
                            .map(|s| s.meta.title.clone())
                            .unwrap_or_default();
                        let input = this.title_input.clone();
                        let _ = input.update(cx, |input, cx| input.set_text(title, cx));
                        cx.notify();
                    });
                })
        })
    }

    fn open_store(entry: &WorkspaceEntry) -> Result<Store, String> {
        FileSystemNoteStore::new(PathBuf::from(&entry.path))
            .map(|store| Arc::new(store) as Store)
            .map_err(|error| error.to_string())
    }

    /// Begin loading a workspace: persist it (recency), hydrate its layout, spawn the snapshot read.
    pub fn start_workspace(
        &mut self,
        mut entry: WorkspaceEntry,
        store: Store,
        cx: &mut Context<Self>,
    ) {
        if let Some(previous) = &self.active {
            crate::ui::images::forget_store(cx, &previous.store);
        }
        entry.last_opened_at = crate::storage::now_ms();
        touch_workspace(&mut self.workspaces, entry.clone());
        self.prefs.last_active_workspace = Some(entry.id.clone());
        self.persist();

        let ui = self
            .persisted
            .workspaces
            .get(&entry.id)
            .cloned()
            .unwrap_or_default();
        self.rail_open = ui.rail_open;
        self.sidebar_collapsed = ui.sidebar_collapsed;
        self.selected_folder = ui.selected_folder.clone();
        self.expanded_folders = ui.expanded_folders.clone();
        self.rail_width = ui.rail_width.max(140.0);
        self.sidebar_width = ui.sidebar_width.max(180.0);
        self.ui = ui;
        self.session = None;
        self.search = String::new();
        {
            let input = self.search_input.clone();
            let _ = input.update(cx, |input, cx| input.clear(cx));
        }
        self.apply_theme(cx);

        let workspace = ActiveWorkspace {
            entry: entry.clone(),
            store: Arc::clone(&store),
            notes: Vec::new(),
            folders: Vec::new(),
            files: Vec::new(),
            metadata: NotesMetadata::default(),
            ready: false,
            error: None,
        };
        self.active = Some(workspace);
        self.gate = GateState::Choosing;

        self.load_snapshot(cx);
        self.start_watcher(cx);
    }

    /// Re-read the workspace listing + metadata + the last-open note.
    pub fn load_snapshot(&mut self, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let store2 = Arc::clone(&store);
        let path = active.entry.path.clone();
        let task = cx.background_executor().spawn(async move {
            let snapshot = store.snapshot();
            let metadata = store.read_metadata();
            let probe = store.probe();
            (snapshot, metadata, probe, path)
        });
        let this = cx.entity().downgrade();
        let task = cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let (snapshot, metadata, probe, path) = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(active) = this.active.as_mut() else {
                    return;
                };
                if active.entry.path != path {
                    return;
                }
                match (snapshot, metadata, probe) {
                    (Ok(snapshot), Ok(metadata), Ok(true)) => {
                        let live_ids: Vec<String> =
                            snapshot.notes.iter().map(|note| note.id.clone()).collect();
                        active.notes = snapshot.notes;
                        active.folders = snapshot.folders;
                        active.files = snapshot.files;
                        active.metadata = gn_core::metadata::reconcile(
                            &metadata,
                            &live_ids,
                            store2.lists_recursively(),
                        );
                        active.ready = true;
                        active.error = None;
                        this.gate = GateState::Choosing;
                        this.load_corpus(cx);
                        // Restore the sidecar's open note when nothing is open in this window, unless
                        // this window was asked for a specific note.
                        if this.session.is_none() && this.pending_open_note.is_none() {
                            if let Some(active_id) =
                                this.active.as_ref().and_then(|a| a.metadata.active.clone())
                            {
                                if this.active.as_ref().is_some_and(|a| {
                                    a.notes.iter().any(|note| note.id == active_id)
                                }) {
                                    this.open_note(active_id, cx);
                                }
                            }
                        }
                        if let Some(note_id) = this.pending_open_note.take() {
                            if this
                                .active
                                .as_ref()
                                .is_some_and(|a| a.notes.iter().any(|note| note.id == note_id))
                            {
                                this.open_note(note_id, cx);
                            }
                        }
                        cx.notify();
                    }
                    (Err(error), _, _) | (_, Err(error), _) => {
                        active.error = Some(error.to_string());
                        active.ready = true;
                        cx.notify();
                    }
                    (_, _, Err(error)) => {
                        active.error = Some(error.to_string());
                        cx.notify();
                    }
                    (_, _, Ok(false)) => {
                        this.gate = GateState::Error(format!(
                            "The folder \u{201c}{}\u{201d} is unavailable.",
                            active.entry.label
                        ));
                        cx.notify();
                    }
                }
            });
        });
        self._load_task = Some(task);
    }

    /// Load one note's body into the editor.
    pub fn open_note(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        if self.history.get(self.history_index) != Some(&id) {
            self.history.truncate(self.history_index + 1);
            self.history.push(id.clone());
            if self.history.len() > 100 {
                self.history.remove(0);
            }
            self.history_index = self.history.len().saturating_sub(1);
        }
        let store = Arc::clone(&active.store);
        let id_for_task = id.clone();
        let task = cx
            .background_executor()
            .spawn(async move { store.get(&id_for_task) });
        let this = cx.entity().downgrade();
        let task = cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(note) => {
                        let session_content = note.content.clone();
                        // A note whose Markdown the block model cannot represent exactly opens on
                        // the source surface — the file is never rewritten to fit the editor.
                        let (mode, forced_source) = if this.note_opens_as_markdown(&note.meta.id) {
                            let blocks = gn_core::markdown::markdown_to_blocks(&note.content);
                            if gn_core::markdown::is_round_trip_stable(&note.content, &blocks) {
                                (EditorMode::Blocks, false)
                            } else {
                                (EditorMode::Source, true)
                            }
                        } else {
                            (EditorMode::Source, false)
                        };
                        this.session = Some(NoteSession {
                            meta: note.meta.clone(),
                            content: note.content,
                            loaded: true,
                            dirty: false,
                            mode,
                            forced_source,
                            base_updated_at: note.meta.updated_at.unwrap_or(0),
                            conflict: None,
                        });
                        this.mobile_pane = MobilePane::Editor;
                        this.source_editor = None;
                        this.source_editor_note = None;
                        this.block_editor = None;
                        this.block_editor_note = None;
                        this.mode_focus_pending = true;
                        // Warm the attachment-image cache for this note.
                        if let Some(active) = &this.active {
                            let refs = crate::ui::images::markdown_image_refs(&session_content);
                            crate::ui::images::prefetch(cx, &active.store, &refs);
                        }
                        // Keep the title field in sync (the source of truth is the file name).
                        let title = this
                            .session
                            .as_ref()
                            .map(|s| s.meta.title.clone())
                            .unwrap_or_default();
                        let input = this.title_input.clone();
                        let _ = input.update(cx, |input, cx| input.set_text(title, cx));
                        this.save_state = SaveState::Saved;
                        this.set_active_note_metadata(Some(&note.meta.id), cx);
                    }
                    Err(error) => {
                        if let Some(active) = this.active.as_mut() {
                            active.error = Some(error.to_string());
                        }
                    }
                }
                cx.notify();
            });
        });
        self._note_task = Some(task);
    }

    pub(crate) fn set_active_note_metadata(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        let Some(active) = &mut self.active else {
            return;
        };
        if active.metadata.active.as_deref() == id {
            return;
        }
        active.metadata = gn_core::metadata::with_active(&active.metadata, id);
        let metadata = active.metadata.clone();
        let store = Arc::clone(&active.store);
        cx.background_executor()
            .spawn(async move {
                let _ = store.write_metadata(&metadata).map_err(|error| {
                    eprintln!("failed to persist metadata: {error}");
                });
            })
            .detach();
    }

    pub fn set_search(&mut self, query: String, cx: &mut Context<Self>) {
        self.search = query;
        cx.notify();
    }

    /// The notes the middle pane shows. A non-empty query ranks the whole corpus by relevance
    /// (search spans folders, like the original); otherwise the pane shows the selected folder in
    /// pinned-first sort order.
    pub fn visible_notes(&self) -> Vec<NoteMeta> {
        let Some(active) = &self.active else {
            return Vec::new();
        };
        if !self.search.is_empty() {
            return self
                .search_results()
                .into_iter()
                .map(|result| {
                    let mut note = result.note;
                    if let Some(snippet) = result.snippet {
                        note.preview = Some(snippet);
                    }
                    note
                })
                .collect();
        }
        let scoped: Vec<NoteMeta> = notes_in_folder(&active.notes, self.selected_folder.as_deref())
            .into_iter()
            .cloned()
            .collect();
        order_notes(scoped, &active.metadata)
    }

    /// Ranked full-text results for the current query (empty when no query or no corpus yet).
    pub fn search_results(&self) -> Vec<gn_core::search::NoteSearchResult> {
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let Some(corpus) = &self.corpus else {
            return Vec::new();
        };
        gn_core::search::search_notes_in_corpus(
            &active.notes,
            &corpus.content,
            &self.search,
            Some(&corpus.lower),
        )
    }

    /// Enter in the search box: open the top result, or create a note named after the query.
    pub fn submit_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search.trim().to_string();
        if query.is_empty() {
            return;
        }
        if let Some(result) = self.search_results().into_iter().next() {
            let id = result.note.id.clone();
            self.clear_search(cx);
            self.open_note(id, cx);
            return;
        }
        self.create_note_from_search(query, cx);
    }

    pub fn clear_search(&mut self, cx: &mut Context<Self>) {
        if self.search.is_empty() {
            return;
        }
        self.search.clear();
        let input = self.search_input.clone();
        let _ = input.update(cx, |input, cx| input.clear(cx));
        cx.notify();
    }

    /// Create a note from the search query (the nvALT "type and hit Enter" path).
    pub fn create_note_from_search(&mut self, title: String, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let parent = match self.new_file_parent(true) {
            Ok(parent) => parent,
            Err(message) => {
                self.toast(message, cx);
                return;
            }
        };
        let this = cx.entity().downgrade();
        let task = cx.background_executor().spawn(async move {
            store.create(
                &title,
                &parent,
                gn_core::note_text::MD_EXT,
                &gn_core::types::NoteCreateOptions::default(),
            )
        });
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(meta) => {
                    this.clear_search(cx);
                    if let Some(active) = &mut this.active {
                        let now = crate::storage::now_ms();
                        active.metadata =
                            gn_core::metadata::with_created_stamp(&active.metadata, &meta.id, now);
                    }
                    this.load_snapshot_with_window(cx);
                    this.open_note(meta.id, cx);
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        })
        .detach();
    }

    /// Load every note body into the search corpus (one shot after the workspace snapshot).
    pub fn load_corpus(&mut self, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let this = cx.entity().downgrade();
        let task = cx
            .background_executor()
            .spawn(async move { store.get_all() });
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(notes) => {
                    let mut corpus = Corpus::default();
                    for note in notes {
                        corpus
                            .lower
                            .insert(note.meta.id.clone(), note.content.to_lowercase());
                        corpus.content.insert(note.meta.id, note.content);
                    }
                    this.corpus = Some(corpus);
                    cx.notify();
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        })
        .detach();
    }

    /// The rail's visible rows.
    pub fn folder_rows(&self) -> Vec<FolderRow> {
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let expanded: std::collections::HashSet<String> =
            self.expanded_folders.iter().cloned().collect();
        build_folder_tree(
            &active.folders,
            &active.notes,
            &active.metadata,
            &expanded,
            FolderDisclosureMode::ExpandedSet,
            &active.files,
        )
    }

    pub fn sort_mode(&self) -> SortMode {
        self.active
            .as_ref()
            .map(|active| active.metadata.sort)
            .unwrap_or_default()
    }

    pub fn set_sort_mode(&mut self, sort: SortMode, cx: &mut Context<Self>) {
        let Some(active) = &mut self.active else {
            return;
        };
        if active.metadata.sort == sort {
            return;
        }
        active.metadata = gn_core::metadata::with_sort_mode(&active.metadata, sort);
        let metadata = active.metadata.clone();
        let store = Arc::clone(&active.store);
        cx.background_executor()
            .spawn(async move {
                let _ = store.write_metadata(&metadata);
            })
            .detach();
        cx.notify();
    }

    pub fn toggle_pinned(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(active) = &mut self.active else {
            return;
        };
        active.metadata = gn_core::metadata::with_pin_toggled(&active.metadata, id);
        let metadata = active.metadata.clone();
        let store = Arc::clone(&active.store);
        cx.background_executor()
            .spawn(async move {
                let _ = store.write_metadata(&metadata);
            })
            .detach();
        cx.notify();
    }

    pub fn select_folder(&mut self, folder: Option<String>, cx: &mut Context<Self>) {
        self.mobile_rail_open = false;
        self.selected_folder = folder;
        self.persist_ui();
        cx.notify();
    }

    pub fn toggle_folder_expanded(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(index) = self.expanded_folders.iter().position(|p| p == &path) {
            self.expanded_folders.remove(index);
        } else {
            self.expanded_folders.push(path);
        }
        self.persist_ui();
        cx.notify();
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        self.persist_ui();
        cx.notify();
    }

    pub fn toggle_rail(&mut self, cx: &mut Context<Self>) {
        self.rail_open = !self.rail_open;
        self.persist_ui();
        cx.notify();
    }

    // ── Panel dividers ─────────────────────────────────────────────────────────────────────

    pub fn start_panel_resize(
        &mut self,
        side: crate::ui::panel_resizer::PanelSide,
        x: gpui::Pixels,
        viewport_width: f32,
        cx: &mut Context<Self>,
    ) {
        let start_width = match side {
            crate::ui::panel_resizer::PanelSide::Rail => self.rail_width,
            crate::ui::panel_resizer::PanelSide::List => self.sidebar_width,
        };
        self.resizing = Some(PanelResize {
            side,
            start_x: f32::from(x),
            start_width,
            viewport_width,
        });
        cx.notify();
    }

    pub fn update_panel_drag(&mut self, x: f32, cx: &mut Context<Self>) {
        use crate::ui::panel_resizer::{EDITOR_MIN_WIDTH, PanelSide, clamp_panel_width};
        let Some(resize) = self.resizing else {
            return;
        };
        let rail = if self.rail_open { self.rail_width } else { 0.0 };
        let max = match resize.side {
            PanelSide::Rail => resize.viewport_width - self.sidebar_width - EDITOR_MIN_WIDTH,
            PanelSide::List => resize.viewport_width - rail - EDITOR_MIN_WIDTH,
        };
        let width = clamp_panel_width(resize.start_width + (x - resize.start_x), max);
        match resize.side {
            PanelSide::Rail => self.rail_width = width,
            PanelSide::List => self.sidebar_width = width,
        }
        cx.notify();
    }

    pub fn finish_panel_resize(&mut self, cx: &mut Context<Self>) {
        if self.resizing.take().is_some() {
            self.persist_ui();
            cx.notify();
        }
    }

    pub fn reset_panel_width(
        &mut self,
        side: crate::ui::panel_resizer::PanelSide,
        cx: &mut Context<Self>,
    ) {
        match side {
            crate::ui::panel_resizer::PanelSide::Rail => {
                self.rail_width = ui::folder_rail::RAIL_DEFAULT_WIDTH
            }
            crate::ui::panel_resizer::PanelSide::List => {
                self.sidebar_width = ui::note_list::SIDEBAR_DEFAULT_WIDTH
            }
        }
        self.persist_ui();
        cx.notify();
    }

    // ── Appearance ──────────────────────────────────────────────────────────────────────────

    pub fn note_appearance(&self) -> (Option<String>, Option<String>) {
        let Some(session) = &self.session else {
            return (None, None);
        };
        let Some(active) = &self.active else {
            return (None, None);
        };
        let Some(override_) = active.metadata.appearances.get(&session.meta.id) else {
            return (None, None);
        };
        (override_.editor_font.clone(), override_.text_width.clone())
    }

    pub fn editor_font(&self) -> EditorFont {
        let (font, _) = self.note_appearance();
        effective_editor_font(&self.prefs, &self.ui, font.as_deref())
    }

    pub fn text_width(&self) -> TextWidth {
        let (_, width) = self.note_appearance();
        effective_text_width(&self.prefs, &self.ui, width.as_deref())
    }

    pub fn apply_theme(&mut self, cx: &mut Context<Self>) {
        let mode = self.prefs.theme.resolve(self.system_dark);
        let accent = self.effective_accent();
        self.theme =
            Theme::new(mode, accent).with_appearance(self.editor_font(), self.text_width());
        // Text fields own their colours, so a theme/font change has to restyle them too.
        let title_style = self.title_style();
        let title = self.title_input.clone();
        let _ = title.update(cx, |input, cx| input.set_style(title_style, cx));
        let search_style = InputStyle {
            font_family: theme::UI_FONT.into(),
            font_weight: gpui::FontWeight::NORMAL,
            font_size: 12.5,
            line_height: 18.0,
            text_color: self.theme.text_1,
            placeholder_color: self.theme.text_3,
            selection_color: self.theme.text_selection(),
            caret_color: self.theme.text_1,
            letter_spacing: Some(theme::track(theme::TRACK_CHROME, 12.5)),
        };
        let search = self.search_input.clone();
        let _ = search.update(cx, |input, cx| input.set_style(search_style, cx));
        cx.notify();
    }

    pub fn set_theme_pref(&mut self, pref: ThemePref, cx: &mut Context<Self>) {
        self.prefs.theme = pref;
        self.apply_theme(cx);
        self.persist();
    }

    /// Set the app-wide accent (workspace overrides, if any, still win).
    pub fn set_accent(&mut self, accent: Accent, cx: &mut Context<Self>) {
        self.prefs.accent = crate::prefs::AccentPref::from_value(accent);
        self.apply_theme(cx);
        self.persist();
    }

    /// Set this workspace's accent override (`None` = inherit the app accent).
    pub fn set_workspace_accent(&mut self, accent: Option<Accent>, cx: &mut Context<Self>) {
        self.ui.accent = accent.map(crate::prefs::AccentPref::from_value);
        self.apply_theme(cx);
        self.persist_ui();
    }

    /// The accent actually in force (workspace override → app).
    pub fn effective_accent(&self) -> Accent {
        crate::prefs::effective_accent(&self.prefs, &self.ui)
    }

    /// Whether text files open as Markdown (workspace override → app setting).
    pub fn effective_text_file_mode(&self) -> crate::prefs::TextFileModePref {
        crate::prefs::effective_text_file_mode(&self.prefs, &self.ui)
    }

    pub fn set_editor_font(&mut self, font: EditorFont, cx: &mut Context<Self>) {
        self.prefs.editor_font = FontPref::from_value(Some(font));
        self.apply_theme(cx);
        self.persist();
    }

    pub fn set_text_width(&mut self, width: TextWidth, cx: &mut Context<Self>) {
        self.prefs.text_width = WidthPref::from_value(Some(width));
        self.apply_theme(cx);
        self.persist();
    }

    // ── Persistence ─────────────────────────────────────────────────────────────────────────

    pub fn persist(&mut self) {
        self.persisted.prefs = self.prefs.clone();
        self.persisted.save();
    }

    pub fn persist_ui(&mut self) {
        self.ui.rail_open = self.rail_open;
        self.ui.sidebar_collapsed = self.sidebar_collapsed;
        self.ui.selected_folder = self.selected_folder.clone();
        self.ui.rail_width = self.rail_width;
        self.ui.sidebar_width = self.sidebar_width;
        self.ui.expanded_folders = self.expanded_folders.clone();
        if let Some(active) = &self.active {
            self.persisted
                .workspaces
                .insert(active.entry.id.clone(), self.ui.clone());
        }
        self.persisted.save();
    }

    // ── Workspace opening ───────────────────────────────────────────────────────────────────

    /// Show the native folder picker; open (or focus) the chosen folder as this window's workspace.
    pub fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose a notes folder".into()),
        });
        let this = cx.entity().downgrade();
        cx.spawn(async move |_weak, cx| {
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                let result = match result {
                    Ok(Ok(Some(paths))) => Ok(paths.into_iter().next()),
                    Ok(Ok(None)) => Ok(None),
                    Ok(Err(error)) => Err(error.to_string()),
                    Err(_) => Err("The folder picker was dismissed.".to_string()),
                };
                match result {
                    Ok(Some(path)) => {
                        let entry = WorkspaceEntry::from_path(&path);
                        this.open_entry(entry, cx);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        this.gate = GateState::Error(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Open a known workspace entry (or refocus it if already active).
    pub fn open_entry(&mut self, entry: WorkspaceEntry, cx: &mut Context<Self>) {
        if !probe_folder(std::path::Path::new(&entry.path)) {
            self.gate = GateState::Error(format!(
                "The folder \u{201c}{}\u{201d} is unavailable.",
                entry.label
            ));
            cx.notify();
            return;
        }
        match Self::open_store(&entry) {
            Ok(store) => self.start_workspace(entry, store, cx),
            Err(error) => {
                self.gate = GateState::Error(format!(
                    "Could not open \u{201c}{}\u{201d}: {error}",
                    entry.label
                ));
                cx.notify();
            }
        }
    }

    pub fn open_workspace_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.active.as_ref().map(|active| active.entry.id.as_str()) == Some(id) {
            return;
        }
        if let Some(entry) = self.workspaces.iter().find(|entry| entry.id == id).cloned() {
            self.open_entry(entry, cx);
        }
    }

    pub fn close_workspace(&mut self, cx: &mut Context<Self>) {
        self.active = None;
        self.session = None;
        self.gate = GateState::Choosing;
        cx.notify();
    }

    /// The title shown in the window chrome / accessibility tree.
    pub fn window_title(&self) -> SharedString {
        if let Some(session) = &self.session {
            return SharedString::from(session.meta.title.clone());
        }
        SharedString::from("Gravity Notes")
    }
}

impl Render for GravityNotes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_title_blur(window, cx);
        self.ensure_source_editor(window, cx);
        self.ensure_block_editor(window, cx);
        if self.mode_focus_pending {
            self.mode_focus_pending = false;
            match self.session.as_ref().map(|session| session.mode) {
                Some(EditorMode::Source) => {
                    if let Some(editor) = self.source_editor.clone() {
                        window.focus(&editor.read(cx).focus_handle(cx));
                    }
                }
                Some(EditorMode::Blocks) => {
                    if let Some(editor) = self.block_editor.clone() {
                        window.focus(&editor.read(cx).focus_handle(cx));
                    }
                }
                Some(_) => {
                    let title = self.title_input.clone();
                    let _ = title.update(cx, |input, cx| input.focus(window, cx));
                }
                None => {}
            }
        }
        if self.search_focus_pending && self.active.as_ref().is_some_and(|active| active.ready) {
            self.search_focus_pending = false;
            let input = self.search_input.clone();
            let _ = input.update(cx, |input, cx| input.focus(window, cx));
        }
        // `GN_INLINE_EDIT=note` / `=folder:<path>` / `=newfolder:<parent>` drives the inline rename
        // fields for screenshots (debug builds; the real paths are F2 and the context menus). It
        // waits for the second session render: the first one is followed by the editor/title focus
        // hand-off, which would blur and commit the field immediately.
        #[cfg(debug_assertions)]
        {
            use std::sync::OnceLock;
            use std::sync::atomic::{AtomicU32, Ordering};
            static DONE: OnceLock<()> = OnceLock::new();
            static SESSION_RENDERS: AtomicU32 = AtomicU32::new(0);
            if DONE.get().is_none()
                && self.session.is_some()
                && SESSION_RENDERS.fetch_add(1, Ordering::Relaxed) >= 1
            {
                if let Ok(request) = std::env::var("GN_INLINE_EDIT") {
                    DONE.set(()).ok();
                    match request.split_once(':') {
                        Some(("folder", path)) if !path.is_empty() => {
                            self.begin_rename_folder(path.to_string(), window, cx)
                        }
                        Some(("newfolder", parent)) => {
                            self.begin_new_subfolder(parent.to_string(), window, cx)
                        }
                        _ => {
                            if let Some(note_id) = self.session.as_ref().map(|s| s.meta.id.clone())
                            {
                                self.begin_rename_note(note_id, window, cx);
                            }
                        }
                    }
                }
            }
        }
        // Native title parity: note windows track their note, workspace windows their folder.
        let desired_title = if self.note_window {
            self.session
                .as_ref()
                .map(|session| session.meta.title.clone())
                .unwrap_or_else(|| "Gravity Notes".to_string())
        } else {
            match &self.active {
                Some(active) => format!("{} \u{2014} Gravity Notes", active.entry.label),
                None => "Gravity Notes".to_string(),
            }
        };
        if desired_title != self.window_title {
            window.set_window_title(&desired_title);
            self.window_title = desired_title;
        }
        let viewport = window.viewport_size();
        let theme = self.theme.clone();
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.bg_desk)
            .text_color(theme.text_1)
            .font_family(theme::UI_FONT)
            .text_size(px(theme::FS_UI))
            .line_height(px(theme::LH_UI))
            .on_action(
                cx.listener(|this, _: &crate::actions::FocusSearch, window, cx| {
                    this.on_focus_search(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::NewNote, window, cx| {
                    this.on_new_note(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::ToggleSidebar, window, cx| {
                    this.on_toggle_sidebar(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::ToggleRail, window, cx| {
                    this.on_toggle_rail(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::PeekSidebar, window, cx| {
                    this.on_peek_sidebar(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::OpenSettings, window, cx| {
                    this.on_open_settings(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::OpenShortcuts, window, cx| {
                    this.on_open_shortcuts(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::OpenWorkspaces, window, cx| {
                    this.on_open_workspaces(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::OpenNoteAppearance, window, cx| {
                    this.on_open_note_appearance(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::TogglePreview, window, cx| {
                    this.on_toggle_preview(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::ToggleSourceMode, window, cx| {
                    this.on_toggle_source(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::SaveNote, window, cx| {
                    this.on_save(window, cx)
                }),
            )
            // Escape cancels an in-flight pointer drag (note → folder rail, folder → folder)
            // before anything else, like the original's browser drag-and-drop. Capture phase so a
            // focused TextInput's own Escape handler can't swallow it; DnD visuals are gated on
            // `has_active_drag`, so stopping the native drag clears the dimmed source row + drop
            // highlight.
            .capture_action(
                cx.listener(|_this, _: &crate::actions::Escape, window, cx| {
                    if cx.has_active_drag() {
                        cx.stop_active_drag(window);
                        cx.notify();
                        cx.stop_propagation();
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &crate::actions::Escape, window, cx| {
                this.on_escape(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::actions::SelectNextNote, window, cx| {
                    this.on_select_next(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::SelectPrevNote, window, cx| {
                    this.on_select_prev(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::HistoryBack, window, cx| {
                    this.on_history_back(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::HistoryForward, window, cx| {
                    this.on_history_forward(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::RenameNote, window, cx| {
                    this.on_rename_note(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::DuplicateNote, window, cx| {
                    this.on_duplicate_note(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::MoveSelected, _window, cx| {
                    this.on_move_selected(cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::TrashNote, window, cx| {
                    this.on_trash_note(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::ToggleTheme, window, cx| {
                    this.on_toggle_theme(window, cx)
                }),
            );

        let mut root: gpui::AnyElement = match &self.active {
            Some(active) if active.ready => root
                .child(ui::top_bar::render(self, viewport, cx))
                .child(ui::workspace_body::render(self, viewport, cx))
                .into_any_element(),
            Some(_) | None => root
                .child(ui::folder_gate::render(self, cx))
                .into_any_element(),
        };
        if let Some(menu) = ui::menu_render::render(self, viewport, cx) {
            root = div()
                .size_full()
                .child(root)
                .child(gpui::deferred(menu))
                .into_any_element();
        }
        if let Some(dialog) = ui::dialogs::render(self, viewport, cx) {
            root = div()
                .size_full()
                .child(root)
                .child(gpui::deferred(dialog))
                .into_any_element();
        }
        if self.resizing.is_some() {
            let this = cx.entity().downgrade();
            root = div()
                .size_full()
                .child(root)
                .child(gpui::deferred(
                    gpui::canvas(
                        |_, _, _| {},
                        move |_, _, window, _cx| {
                            let this_move = this.clone();
                            window.on_mouse_event::<gpui::MouseMoveEvent>(
                                move |event: &gpui::MouseMoveEvent, _, _window, cx| {
                                    let x = f32::from(event.position.x);
                                    let _ = this_move
                                        .update(cx, |this, cx| this.update_panel_drag(x, cx));
                                },
                            );
                            let this_up = this.clone();
                            window.on_mouse_event::<gpui::MouseUpEvent>(
                                move |_event: &gpui::MouseUpEvent, _, _window, cx| {
                                    let _ =
                                        this_up.update(cx, |this, cx| this.finish_panel_resize(cx));
                                },
                            );
                        },
                    )
                    .absolute()
                    .size_full(),
                ))
                .into_any_element();
        }
        if let Some(lightbox) = ui::lightbox::render_overlay(&theme, viewport, cx) {
            root = div()
                .size_full()
                .child(root)
                .child(gpui::deferred(lightbox))
                .into_any_element();
        }
        if !self.toasts.is_empty() {
            let theme = self.theme.clone();
            let mut stack = div()
                .absolute()
                .left(px(18.0))
                .bottom(px(18.0))
                .flex()
                .flex_col()
                .gap(px(8.0));
            let mut toasts: Vec<_> = self.toasts.clone();
            toasts.reverse();
            for toast in toasts {
                stack = stack.child(toast_card(&theme, &toast));
            }
            root = div()
                .size_full()
                .child(root)
                .child(gpui::deferred(stack))
                .into_any_element();
        }
        root
    }
}

/// Formatting helpers shared by the panes (timestamps, counts).
pub mod format {
    /// `23:13` for today, `15.06.25` for an earlier date — the two shapes the note list uses.
    /// Rendered in the machine's local time zone (the original uses the browser's `Date`).
    pub fn list_time(updated_at: Option<i64>) -> String {
        use chrono::{Datelike, Local, TimeZone, Timelike};
        let Some(ms) = updated_at else {
            return String::new();
        };
        let Some(then) = Local.timestamp_millis_opt(ms).single() else {
            return String::new();
        };
        let now = Local::now();
        if then.date_naive() == now.date_naive() {
            format!("{:02}:{:02}", then.hour(), then.minute())
        } else {
            format!(
                "{:02}.{:02}.{:02}",
                then.day(),
                then.month(),
                then.year() % 100
            )
        }
    }
}

impl GravityNotes {
    /// Where a new note goes: Settings › New files (current folder / workspace root / a fixed
    /// subfolder). An unavailable configured folder is an error, never a silent fallback.
    pub fn new_file_parent(&self, for_search: bool) -> Result<String, String> {
        let configured = self.ui.new_file_folder.trim();
        let parent = match configured {
            "" => {
                if for_search {
                    String::new()
                } else {
                    self.selected_folder.clone().unwrap_or_default()
                }
            }
            "/" => String::new(),
            path => path.trim_start_matches('/').to_string(),
        };
        if configured.is_empty() || configured == "/" {
            return Ok(parent);
        }
        let exists = self
            .active
            .as_ref()
            .is_some_and(|active| active.folders.iter().any(|folder| folder == &parent));
        if !exists {
            return Err(format!(
                "The new-file folder \u{201c}{parent}\u{201d} is unavailable. Pick another in Settings."
            ));
        }
        Ok(parent)
    }

    /// Create a note in the current scope and open it.
    pub fn new_note(&mut self, cx: &mut Context<Self>) {
        if self.session.as_ref().is_some_and(|session| session.dirty) {
            self.save_now(cx);
        }
        let Some(active) = &self.active else {
            return;
        };
        let parent = match self.new_file_parent(false) {
            Ok(parent) => parent,
            Err(message) => {
                self.toast(message, cx);
                return;
            }
        };
        let store = Arc::clone(&active.store);
        let task = cx.background_executor().spawn(async move {
            store.create(
                "Untitled",
                &parent,
                ".md",
                &gn_core::types::NoteCreateOptions::default(),
            )
        });
        let this = cx.entity().downgrade();
        let task = cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(meta) => {
                    let Some(active) = &mut this.active else {
                        return;
                    };
                    let id = meta.id.clone();
                    let now = crate::storage::now_ms();
                    active.metadata =
                        gn_core::metadata::with_created_stamp(&active.metadata, &id, now);
                    this.load_snapshot_with_window(cx);
                    this.open_note(id, cx);
                }
                Err(error) => {
                    if let Some(active) = this.active.as_mut() {
                        active.error = Some(error.to_string());
                    }
                    cx.notify();
                }
            });
        });
        self._note_task = Some(task);
    }

    /// [`Self::load_snapshot`] variant for callers that only hold a window handle.
    pub fn load_snapshot_with_window(&mut self, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let path = active.entry.path.clone();
        let task = cx
            .background_executor()
            .spawn(async move { (store.snapshot(), store.read_metadata(), path) });
        let this = cx.entity().downgrade();
        let task = cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let (snapshot, metadata, path) = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(active) = this.active.as_mut() else {
                    return;
                };
                if active.entry.path != path {
                    return;
                }
                if let (Ok(snapshot), Ok(metadata)) = (snapshot, metadata) {
                    let live_ids: Vec<String> =
                        snapshot.notes.iter().map(|note| note.id.clone()).collect();
                    active.notes = snapshot.notes;
                    active.folders = snapshot.folders;
                    active.files = snapshot.files;
                    active.metadata = gn_core::metadata::reconcile(&metadata, &live_ids, true);
                    active.ready = true;
                    this.load_corpus(cx);
                }
                cx.notify();
            });
        });
        self._load_task = Some(task);
    }
}

impl GravityNotes {
    /// The orb's menu: workspace recents plus the app-wide actions.
    pub fn toggle_orb_menu(&mut self, cx: &mut Context<Self>) {
        self.toggle_menu(MenuKind::Orb, cx);
    }
}

impl GravityNotes {
    pub fn open_menu(&mut self, kind: MenuKind, cx: &mut Context<Self>) {
        self.open_dialog = None;
        self.open_menu = Some(kind);
        cx.notify();
    }

    pub fn toggle_menu(&mut self, kind: MenuKind, cx: &mut Context<Self>) {
        if self.open_menu.as_ref() == Some(&kind) {
            self.open_menu = None;
        } else {
            self.open_dialog = None;
            self.open_menu = Some(kind);
        }
        cx.notify();
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.open_menu.take().is_some() {
            cx.notify();
        }
    }

    pub fn open_dialog(&mut self, kind: DialogKind, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.open_dialog = Some(kind);
        cx.notify();
    }

    pub fn close_dialog(&mut self, cx: &mut Context<Self>) {
        if self.open_dialog.take().is_some() {
            cx.notify();
        }
    }

    pub fn close_overlays(&mut self, cx: &mut Context<Self>) {
        let changed = self.open_menu.take().is_some() | self.open_dialog.take().is_some();
        if changed {
            cx.notify();
        }
    }

    pub fn toast(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(Toast {
            id,
            message: message.into(),
        });
        let this = cx.entity().downgrade();
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(4200));
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.toasts.retain(|toast| toast.id != id);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        self.toasts.retain(|toast| toast.id != id);
        cx.notify();
    }
}

impl GravityNotes {
    /// The title field's typography follows the note's editor font.
    pub fn title_style(&self) -> InputStyle {
        let font = self.editor_font();
        InputStyle {
            font_family: font.family(),
            font_weight: if font == EditorFont::Serif {
                gpui::FontWeight::NORMAL
            } else {
                gpui::FontWeight::SEMIBOLD
            },
            font_size: theme::FS_H1,
            line_height: theme::LH_H1,
            text_color: self.theme.text_1,
            placeholder_color: self.theme.text_4,
            selection_color: self.theme.text_selection(),
            caret_color: self.theme.text_1,
            letter_spacing: Some(theme::track(theme::TRACK_TITLE, theme::FS_H1)),
        }
    }

    /// Register the title field's blur→rename subscription once per window.
    pub fn ensure_title_blur(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.title_blur.is_some() {
            return;
        }
        let handle = self.title_input.read(cx).focus_handle(cx);
        self.title_blur = Some(cx.on_blur(&handle, window, |this, _window, cx| {
            this.commit_title(cx);
        }));
    }

    /// Enter in the title: commit the rename, then hand focus to the body.
    pub fn commit_title_and_focus_body(
        &mut self,
        _window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_title(cx);
    }

    /// Commit the title field as a file rename.
    pub fn commit_title(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        let draft = self.title_input.read(cx).content().trim().to_string();
        let current = session.meta.title.clone();
        if draft == current {
            return;
        }
        if draft.is_empty() {
            let input = self.title_input.clone();
            let _ = input.update(cx, |input, cx| input.set_text(current, cx));
            return;
        }
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let old_id = session.meta.id.clone();
        let task = cx
            .background_executor()
            .spawn(async move { store.rename(&old_id, &draft) });
        let this = cx.entity().downgrade();
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(meta) => {
                    let old_id = this.session.as_ref().map(|s| s.meta.id.clone());
                    if let Some(session) = &mut this.session {
                        session.meta = meta.clone();
                    }
                    if let (Some(old_id), Some(active)) = (old_id.clone(), this.active.as_mut()) {
                        if old_id != meta.id {
                            active.metadata = gn_core::metadata::with_renamed(
                                &active.metadata,
                                &old_id,
                                &meta.id,
                            );
                        }
                    }
                    let input = this.title_input.clone();
                    let title = meta.title.clone();
                    let _ = input.update(cx, |input, cx| input.set_text(title, cx));
                    this.load_snapshot_with_window(cx);
                    cx.notify();
                }
                Err(error) => {
                    this.toast(error.to_string(), cx);
                    let title = this
                        .session
                        .as_ref()
                        .map(|s| s.meta.title.clone())
                        .unwrap_or_default();
                    let input = this.title_input.clone();
                    let _ = input.update(cx, |input, cx| input.set_text(title, cx));
                }
            });
        })
        .detach();
    }

    /// Called by the editor on every keystroke: mark dirty, debounce a save.
    pub fn edit_content(&mut self, content: String, cx: &mut Context<Self>) {
        let Some(session) = &mut self.session else {
            return;
        };
        if session.content == content {
            return;
        }
        session.content = content;
        session.dirty = true;
        if session.conflict.is_none() {
            self.save_state = SaveState::Saving;
            self.schedule_save(cx);
        }
        cx.notify();
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save_generation = self.save_generation.wrapping_add(1);
        let generation = self.save_generation;
        let this = cx.entity().downgrade();
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(600));
            timer.await;
            let _ = this.update(cx, |this, cx| {
                if this.save_generation == generation
                    && this.session.as_ref().is_some_and(|s| s.dirty)
                {
                    this.save_now(cx);
                }
            });
        })
        .detach();
    }

    /// Save the open session immediately (autosave flush, ⌘S, conflict resolution).
    pub fn save_now(&mut self, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let Some(session) = &self.session else {
            return;
        };
        if session.conflict.is_some() {
            return;
        }
        let store = Arc::clone(&active.store);
        let id = session.meta.id.clone();
        let content = session.content.clone();
        let base = session.base_updated_at;
        let canonical = match gn_core::note_text::write_note_content(&id, &content) {
            Ok(canonical) => canonical,
            Err(error) => {
                self.save_state = SaveState::Error(error);
                return;
            }
        };
        self.save_state = SaveState::Saving;
        let id_for_task = id.clone();
        let task = cx
            .background_executor()
            .spawn(async move { store.save(&id_for_task, &canonical, base) });
        let this = cx.entity().downgrade();
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(meta) => {
                        if let Some(session) = &mut this.session {
                            if session.meta.id == id {
                                session.base_updated_at = meta.updated_at.unwrap_or(0);
                                session.meta = meta.clone();
                                if session.content == content {
                                    session.dirty = false;
                                }
                            }
                        }
                        if let Some(active) = &mut this.active {
                            if let Some(row) = active.notes.iter_mut().find(|note| note.id == id) {
                                row.updated_at = meta.updated_at;
                                row.preview =
                                    Some(gn_core::note_text::preview_for_file(&id, &content));
                            }
                        }
                        this.save_state = SaveState::Saved;
                        if let Some(corpus) = &mut this.corpus {
                            corpus.lower.insert(id.clone(), content.to_lowercase());
                            corpus.content.insert(id.clone(), content.clone());
                        }
                    }
                    Err(error) if error.is_conflict() => {
                        if let Some(session) = &mut this.session {
                            session.conflict = Some(ConflictKind::ChangedOnDisk);
                        }
                        this.save_state = SaveState::Conflict;
                    }
                    Err(error) if error.is_not_found() => {
                        if let Some(session) = &mut this.session {
                            session.conflict = Some(ConflictKind::Deleted);
                        }
                        this.save_state = SaveState::Conflict;
                    }
                    Err(error) => {
                        this.save_state = SaveState::Error(error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn set_mode(&mut self, mode: EditorMode, cx: &mut Context<Self>) {
        let Some(session) = &mut self.session else {
            return;
        };
        if session.mode == mode {
            return;
        }
        session.mode = mode;
        self.mode_focus_pending = true;
        cx.notify();
    }

    // ── Conflict resolution ────────────────────────────────────────────────────────────────

    /// Replace the buffer with the disk version (discard local edits).
    pub fn reload_note_from_disk(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.session.as_ref().map(|s| s.meta.id.clone()) else {
            return;
        };
        self.open_note(id, cx);
    }

    /// Overwrite the disk version with the local buffer.
    pub fn keep_mine(&mut self, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let Some(session) = &self.session else {
            return;
        };
        let store = Arc::clone(&active.store);
        let id = session.meta.id.clone();
        let task = cx
            .background_executor()
            .spawn(async move { store.stat(&id) });
        let this = cx.entity().downgrade();
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Some(mtime)) => {
                    if let Some(session) = &mut this.session {
                        session.conflict = None;
                        session.base_updated_at = mtime;
                    }
                    this.save_now(cx);
                }
                Ok(None) => this.save_as_copy(cx),
                Err(error) => this.toast(error.to_string(), cx),
            });
        })
        .detach();
    }

    /// Save the local buffer as a new note next to the conflicted one.
    pub fn save_as_copy(&mut self, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let Some(session) = &self.session else {
            return;
        };
        let store = Arc::clone(&active.store);
        let title = format!("{} (conflict copy)", session.meta.title);
        let parent = gn_core::note_text::dirname(&session.meta.id).to_string();
        let content = session.content.clone();
        let this = cx.entity().downgrade();
        let saved = cx.background_executor().spawn(async move {
            let meta = store.create(
                &title,
                &parent,
                gn_core::note_text::MD_EXT,
                &gn_core::types::NoteCreateOptions::default(),
            )?;
            store.save(&meta.id, &content, 0)?;
            Ok::<_, gn_core::storage::StoreError>(meta.id)
        });
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = saved.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(id) => {
                    this.load_snapshot_with_window(cx);
                    this.open_note(id, cx);
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        })
        .detach();
    }

    /// Discard the local buffer and step back to the (deleted) disk state.
    pub fn discard_conflicted_note(&mut self, cx: &mut Context<Self>) {
        self.session = None;
        self.set_active_note_metadata(None, cx);
        cx.notify();
    }

    /// Whether a note is edited as Markdown: real `.md` notes always; `.txt`/extensionless files
    /// when Settings › Editor › "Open text files as" says Markdown.
    pub fn note_opens_as_markdown(&self, id: &str) -> bool {
        if gn_core::note_text::is_markdown_file(id) {
            return true;
        }
        matches!(
            self.effective_text_file_mode(),
            crate::prefs::TextFileModePref::Markdown
        )
    }

    /// Text-file notes open on the source/plain surface, Markdown on the block surface.
    pub fn default_mode_for(&self, id: &str) -> EditorMode {
        if gn_core::note_text::is_markdown_file(id) {
            EditorMode::Blocks
        } else {
            EditorMode::Source
        }
    }
}

// ── App-level action handlers (bound in main.rs, dispatched to the root view) ────────────────

impl GravityNotes {
    pub fn on_focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.search_input.clone();
        let _ = input.update(cx, |input, cx| input.focus(window, cx));
    }

    pub fn on_new_note(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.new_note(cx);
    }

    pub fn on_toggle_sidebar(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_sidebar(cx);
    }

    pub fn on_toggle_rail(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_rail(cx);
    }

    pub fn on_peek_sidebar(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        // Docked panel: nothing to peek at (the original no-ops too).
        if !self.sidebar_collapsed {
            return;
        }
        self.peeking_sidebar = !self.peeking_sidebar;
        cx.notify();
    }

    pub fn on_open_settings(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(DialogKind::Settings, cx);
    }

    pub fn on_open_shortcuts(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(DialogKind::Shortcuts, cx);
    }

    pub fn on_open_workspaces(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(DialogKind::WorkspaceSwitcher, cx);
    }

    pub fn on_open_note_appearance(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.session.is_some() {
            self.toggle_menu(MenuKind::NoteActions, cx);
        }
    }

    pub fn on_toggle_preview(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let next = if self.session.as_ref().map(|s| s.mode) == Some(EditorMode::Preview) {
            self.session
                .as_ref()
                .map(|s| self.default_mode_for(&s.meta.id))
                .unwrap_or(EditorMode::Blocks)
        } else {
            EditorMode::Preview
        };
        self.set_mode(next, cx);
    }

    pub fn on_toggle_source(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.session.as_ref().map(|s| s.mode) {
            Some(EditorMode::Source) => self
                .session
                .as_ref()
                .map(|s| self.default_mode_for(&s.meta.id))
                .unwrap_or(EditorMode::Blocks),
            _ => EditorMode::Source,
        };
        self.set_mode(next, cx);
    }

    pub fn on_save(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.save_now(cx);
    }

    /// The Esc ladder: close overlays → clear search → step back to the list → nothing.
    pub fn on_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.peeking_sidebar {
            self.peeking_sidebar = false;
            cx.notify();
            return;
        }
        if self.mobile_rail_open {
            self.mobile_rail_open = false;
            cx.notify();
            return;
        }
        if self.open_menu.is_some() || self.open_dialog.is_some() {
            self.close_overlays(cx);
            return;
        }
        if !self.search.is_empty() {
            let input = self.search_input.clone();
            let _ = input.update(cx, |input, cx| input.clear(cx));
            self.search.clear();
            cx.notify();
            return;
        }
        if self.mobile_pane == MobilePane::Editor {
            self.mobile_pane = MobilePane::List;
            cx.notify();
            return;
        }
        if self.session.is_some() {
            self.session = None;
            self.set_active_note_metadata(None, cx);
            let _ = window;
            cx.notify();
        }
    }

    /// The narrow layout's Back button: return to the list, keeping the note open underneath.
    pub fn mobile_back(&mut self, cx: &mut Context<Self>) {
        if self.mobile_pane != MobilePane::List {
            self.mobile_pane = MobilePane::List;
            cx.notify();
        }
    }

    fn step_note(&mut self, delta: isize, cx: &mut Context<Self>) {
        let notes = self.visible_notes();
        if notes.is_empty() {
            return;
        }
        let current = self
            .session
            .as_ref()
            .and_then(|session| notes.iter().position(|note| note.id == session.meta.id));
        let next = match current {
            Some(index) => {
                let len = notes.len() as isize;
                (index as isize + delta).rem_euclid(len) as usize
            }
            None => {
                if delta < 0 {
                    notes.len() - 1
                } else {
                    0
                }
            }
        };
        if let Some(note) = notes.get(next) {
            let id = note.id.clone();
            self.open_note(id, cx);
        }
    }

    pub fn on_select_next(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.step_note(1, cx);
    }

    pub fn on_select_prev(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.step_note(-1, cx);
    }

    pub fn on_history_back(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.history_index > 0 {
            self.history_index -= 1;
            if let Some(id) = self.history.get(self.history_index).cloned() {
                self.open_note(id, cx);
            }
        }
    }

    pub fn on_history_forward(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.history_index + 1 < self.history.len() {
            self.history_index += 1;
            if let Some(id) = self.history.get(self.history_index).cloned() {
                self.open_note(id, cx);
            }
        }
    }

    pub fn on_rename_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let note_id = self
            .session
            .as_ref()
            .map(|session| session.meta.id.clone())
            .or_else(|| self.visible_notes().first().map(|note| note.id.clone()));
        if let Some(note_id) = note_id {
            self.begin_rename_note(note_id, window, cx);
        }
    }

    /// ⌘M: move the open (or selected) note into another folder.
    fn on_move_selected(&mut self, cx: &mut Context<Self>) {
        let note_id = self
            .session
            .as_ref()
            .map(|session| session.meta.id.clone())
            .or_else(|| self.visible_notes().first().map(|note| note.id.clone()));
        if let Some(note_id) = note_id {
            self.open_dialog(DialogKind::MoveTo { note_id }, cx);
        }
    }

    pub fn on_duplicate_note(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let Some(session) = &self.session else {
            return;
        };
        let store = Arc::clone(&active.store);
        let title = format!("{} copy", session.meta.title);
        let parent = gn_core::note_text::dirname(&session.meta.id).to_string();
        let content = session.content.clone();
        let this = cx.entity().downgrade();
        let task = cx.background_executor().spawn(async move {
            let meta = store.create(
                &title,
                &parent,
                gn_core::note_text::MD_EXT,
                &gn_core::types::NoteCreateOptions::default(),
            )?;
            store.save(&meta.id, &content, 0)?;
            Ok::<_, gn_core::storage::StoreError>(meta.id)
        });
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(id) => {
                    this.load_snapshot_with_window(cx);
                    this.open_note(id, cx);
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn trash_open_note(&mut self, cx: &mut Context<Self>) {
        if self.session.as_ref().is_some_and(|session| session.dirty) {
            self.save_now(cx);
        }
        let Some(active) = &self.active else {
            return;
        };
        let Some(session) = &self.session else {
            return;
        };
        let store = Arc::clone(&active.store);
        let id = session.meta.id.clone();
        let title = session.meta.title.clone();
        let original_path = gn_core::note_text::dirname(&id).to_string();
        let this = cx.entity().downgrade();
        let id_for_task = id.clone();
        let task = cx
            .background_executor()
            .spawn(async move { store.trash(&id_for_task) });
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(trash_id) => {
                    if let Some(active) = &mut this.active {
                        let entry = gn_core::types::TrashEntry {
                            id: trash_id,
                            title: title.clone(),
                            original_path: original_path.clone(),
                            trashed_at: crate::storage::now_ms(),
                            ..Default::default()
                        };
                        active.metadata =
                            gn_core::metadata::with_trashed(&active.metadata, &id, entry);
                        let metadata = active.metadata.clone();
                        let store = Arc::clone(&active.store);
                        cx.background_executor()
                            .spawn(async move {
                                let _ = store.write_metadata(&metadata);
                            })
                            .detach();
                    }
                    this.session = None;
                    this.set_active_note_metadata(None, cx);
                    this.load_snapshot_with_window(cx);
                    this.toast(format!("Moved \u{201c}{title}\u{201d} to Trash"), cx);
                }
                Err(error) => this.toast(error.to_string(), cx),
            });
        })
        .detach();
    }

    pub fn on_trash_note(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.trash_open_note(cx);
    }

    pub fn on_toggle_theme(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.prefs.theme {
            crate::prefs::ThemePref::Light => crate::prefs::ThemePref::Dark,
            _ => crate::prefs::ThemePref::Light,
        };
        self.set_theme_pref(next, cx);
    }
}

fn toast_card(theme: &Theme, toast: &Toast) -> impl IntoElement {
    div()
        .max_w(px(380.0))
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(theme::R_LG))
        .border_1()
        .border_color(theme.line)
        .bg(theme.bg_paper)
        .shadow(theme.shadow_3.clone())
        .text_size(px(theme::FS_MENU))
        .line_height(px(theme::LH_MENU))
        .text_color(theme.text_1)
        .child(toast.message.clone())
}

/// Debug-harness commands (only compiled into debug builds; see `main.rs`).
#[cfg(debug_assertions)]
impl GravityNotes {
    pub fn debug_apply(&mut self, command: &str, cx: &mut Context<Self>) {
        let (verb, arg) = command.split_once(':').unwrap_or((command, ""));
        match verb {
            "theme" => match arg {
                "dark" => self.set_theme_pref(crate::prefs::ThemePref::Dark, cx),
                "light" => self.set_theme_pref(crate::prefs::ThemePref::Light, cx),
                _ => self.set_theme_pref(crate::prefs::ThemePref::System, cx),
            },
            "dialog" => {
                let kind = match arg {
                    "settings" => DialogKind::Settings,
                    "shortcuts" => DialogKind::Shortcuts,
                    "about" => DialogKind::About,
                    "trash" => DialogKind::Trash,
                    "attachments" => DialogKind::Attachments,
                    "workspaces" => DialogKind::WorkspaceSwitcher,
                    "update" => DialogKind::Update,
                    "moveto" => DialogKind::MoveTo {
                        note_id: self
                            .session
                            .as_ref()
                            .map(|s| s.meta.id.clone())
                            .unwrap_or_default(),
                    },
                    "iconpicker" => DialogKind::IconPicker {
                        note_id: self
                            .session
                            .as_ref()
                            .map(|s| s.meta.id.clone())
                            .unwrap_or_default(),
                    },
                    _ => return,
                };
                self.open_dialog(kind, cx);
            }
            "menu" => {
                let kind = match arg {
                    "orb" => MenuKind::Orb,
                    "sort" => MenuKind::Sort,
                    "note" => MenuKind::NoteActions,
                    "rail" => MenuKind::RailRow(
                        self.selected_folder
                            .clone()
                            .or_else(|| self.folder_rows().first().map(|row| row.path.clone()))
                            .unwrap_or_default(),
                    ),
                    "note-row" => MenuKind::NoteRow(
                        self.visible_notes()
                            .first()
                            .map(|note| note.id.clone())
                            .unwrap_or_default(),
                    ),
                    _ => return,
                };
                self.open_menu(kind, cx);
            }
            "mode" => {
                let mode = match arg {
                    "source" => EditorMode::Source,
                    "preview" => EditorMode::Preview,
                    _ => EditorMode::Blocks,
                };
                self.set_mode(mode, cx);
            }
            "search" => {
                let text = arg.to_string();
                let input = self.search_input.clone();
                let _ = input.update(cx, |input, cx| input.set_text(text.clone(), cx));
                self.set_search(text, cx);
            }
            "new" => self.new_note(cx),
            "submitsearch" => self.submit_search(cx),
            "clearsearch" => self.clear_search(cx),
            "save" => self.save_now(cx),
            "openid" => {
                let id = arg.to_string();
                if !id.is_empty() {
                    self.open_note(id, cx);
                }
            }
            "note" => {
                let index: usize = arg.parse().unwrap_or(0);
                if let Some(note) = self.visible_notes().get(index) {
                    let id = note.id.clone();
                    self.open_note(id, cx);
                }
            }
            "sort" => {
                if let Some(mode) = gn_core::types::SortMode::parse(arg) {
                    self.set_sort_mode(mode, cx);
                }
            }
            "move" => {
                let note_id = self
                    .session
                    .as_ref()
                    .map(|session| session.meta.id.clone())
                    .unwrap_or_default();
                if !note_id.is_empty() {
                    self.open_dialog(DialogKind::MoveTo { note_id }, cx);
                }
            }
            "newwin" => {
                let note_id = if arg.is_empty() {
                    self.session.as_ref().map(|session| session.meta.id.clone())
                } else {
                    Some(arg.to_string())
                };
                if let Some(note_id) = note_id {
                    self.open_note_in_new_window(note_id, cx);
                }
            }
            "mobile" => {
                self.mobile_pane = if arg == "editor" {
                    MobilePane::Editor
                } else {
                    MobilePane::List
                };
                cx.notify();
            }
            "toolbar" => {
                self.prefs.show_toolbar = !self.prefs.show_toolbar;
                self.persist();
                cx.notify();
            }
            "icons" => {
                self.prefs.show_note_icons = !self.prefs.show_note_icons;
                self.persist();
                cx.notify();
            }
            // Screenshot hook for the updater sheet (the real check needs network; these inject the
            // states deterministically).
            "updatestate" => {
                self.update = match arg {
                    "checking" => UpdateStatus::Checking,
                    "uptodate" => UpdateStatus::UpToDate,
                    "error" => UpdateStatus::Error(
                        "Could not reach the update server (offline).".to_string(),
                    ),
                    _ => UpdateStatus::Available {
                        version: "0.15.0".to_string(),
                        notes: Some(
                            "## What's new\n\n- Faster search on large vaults\n- Folder drag and drop\n- Fixed a crash when the vault moved".to_string(),
                        ),
                        url: UPDATE_RELEASES_URL.to_string(),
                    },
                };
                cx.notify();
            }
            "spellcheck" => {
                self.prefs.check_spelling = !self.prefs.check_spelling;
                self.persist();
                // The block editor's style key includes the preference, so this rebuilds options.
                let options = self.block_editor_options();
                if let Some(editor) = self.block_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.set_options(options, cx));
                }
                cx.notify();
            }
            "sidebar" => self.toggle_sidebar(cx),
            "rail" => self.toggle_rail(cx),
            "peek" => {
                self.peeking_sidebar = !self.peeking_sidebar;
                cx.notify();
            }
            "drawer" => {
                self.mobile_rail_open = !self.mobile_rail_open;
                cx.notify();
            }
            "font" => {
                if let Some(font) = EditorFont::parse(arg) {
                    self.set_editor_font(font, cx);
                }
            }
            "width" => {
                if let Some(width) = TextWidth::parse(arg) {
                    self.set_text_width(width, cx);
                }
            }
            "blockinsert" => {
                if let Some(editor) = self.block_editor.clone() {
                    let text = arg.replace("\\n", "\n");
                    // The edit fires the editor's on_change, which updates this entity — so it has
                    // to run after the current update finishes (debug_apply runs inside one).
                    let timer = cx
                        .background_executor()
                        .timer(std::time::Duration::from_millis(1));
                    cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
                        timer.await;
                        let _ = editor.update(cx, |editor, cx| editor.insert_plain_text(&text, cx));
                    })
                    .detach();
                }
            }
            "append" => {
                if let Some(session) = &self.session {
                    let mut content = session.content.clone();
                    content.push_str(arg);
                    self.edit_content(content, cx);
                }
            }
            "esc" => {
                self.close_overlays(cx);
            }
            _ => {}
        }
    }
}

impl GravityNotes {
    /// The source editor's appearance for the open note (mode Source).
    fn source_editor_options(&self) -> Option<SourceEditorOptions> {
        let session = self.session.as_ref()?;
        let font = self.editor_font();
        let theme = Self::source_editor_theme(&self.theme);
        let (markdown, mut options) = if gn_core::note_text::is_markdown_file(&session.meta.id) {
            (true, SourceEditorOptions::source_markdown(theme::MONO_FONT))
        } else {
            (
                false,
                SourceEditorOptions::plain_text(font.family(), font.size(), font.line_height()),
            )
        };
        let _ = markdown;
        options.theme = theme;
        options.padding_x = ui::editor_pane::EDITOR_GUTTER;
        options.padding_top = 4.0;
        options.padding_bottom = 210.0;
        Some(options)
    }

    fn source_editor_theme(theme: &Theme) -> SourceEditorTheme {
        SourceEditorTheme {
            text_color: theme.text_1,
            selection_color: theme.text_selection(),
            caret_color: theme.text_1,
            background: None,
        }
    }

    /// Make sure the source editor exists and matches the open note + current styling.
    pub fn ensure_source_editor(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            self.source_editor = None;
            self.source_editor_note = None;
            return;
        };
        let note_id = session.meta.id.clone();
        let content = session.content.clone();
        let Some(options) = self.source_editor_options() else {
            return;
        };
        let style_key = (
            self.editor_font(),
            self.prefs.theme.resolve(self.system_dark),
            self.prefs.accent,
        );
        let style_changed = self.source_editor_style.as_ref() != Some(&style_key);
        if self.source_editor.is_none() || self.source_editor_note.as_deref() != Some(&note_id) {
            let app = cx.entity();
            let editor = cx.new(|cx| {
                SourceEditor::new(
                    content.clone(),
                    options,
                    move |text, _window, cx| {
                        let _ = app.update(cx, |this, cx| this.edit_content(text, cx));
                    },
                    cx,
                )
            });
            let focus_now = self
                .session
                .as_ref()
                .is_some_and(|session| session.mode == EditorMode::Source);
            if focus_now {
                window.focus(&editor.read(cx).focus_handle(cx));
            }
            self.source_editor = Some(editor);
            self.source_editor_note = Some(note_id);
            self.source_editor_style = Some(style_key);
        } else if let Some(editor) = &self.source_editor {
            let editor = editor.clone();
            let _ = editor.update(cx, |editor, cx| {
                if editor.text() != content {
                    editor.set_text(content.clone(), cx);
                }
                if style_changed {
                    editor.set_options(options, cx);
                }
            });
            self.source_editor_style = Some(style_key);
        }
    }
}

impl GravityNotes {
    fn block_editor_options(&self) -> BlockEditorOptions {
        let mut options = BlockEditorOptions::from_theme(&self.theme);
        options.mono_family = theme::MONO_FONT.into();
        options.check_spelling = self.prefs.check_spelling;
        options
    }

    /// Make sure the block editor exists and matches the open note + current styling.
    pub fn ensure_block_editor(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            self.block_editor = None;
            self.block_editor_note = None;
            return;
        };
        if session.mode != EditorMode::Blocks {
            return;
        }
        let note_id = session.meta.id.clone();
        let content = session.content.clone();
        let options = self.block_editor_options();
        let style_key = (
            self.editor_font(),
            self.prefs.theme.resolve(self.system_dark),
            self.prefs.accent,
            self.text_width(),
            self.prefs.check_spelling,
        );
        let style_changed = self.block_editor_style.as_ref() != Some(&style_key);
        if self.block_editor.is_none() || self.block_editor_note.as_deref() != Some(&note_id) {
            let blocks = gn_core::markdown::markdown_to_blocks(&content);
            let app = cx.entity();
            let editor = cx.new(|cx| {
                BlockEditor::new(
                    blocks,
                    options,
                    move |blocks, cx| {
                        let markdown = gn_core::markdown::blocks_to_markdown(&blocks);
                        let _ = app.update(cx, |this, cx| this.edit_content(markdown, cx));
                    },
                    cx,
                )
            });
            let focus_now = self
                .session
                .as_ref()
                .is_some_and(|session| session.mode == EditorMode::Blocks);
            if focus_now {
                window.focus(&editor.read(cx).focus_handle(cx));
            }
            self.block_editor = Some(editor);
            self.block_editor_note = Some(note_id);
            self.block_editor_style = Some(style_key);
        } else if let Some(editor) = &self.block_editor {
            let editor = editor.clone();
            let current_markdown = gn_core::markdown::blocks_to_markdown(editor.read(cx).blocks());
            let blocks_changed = gn_core::note_text::strip_trailing_newlines(&current_markdown)
                != gn_core::note_text::strip_trailing_newlines(&content);
            let _ = editor.update(cx, |editor, cx| {
                if blocks_changed {
                    let blocks = gn_core::markdown::markdown_to_blocks(&content);
                    editor.set_blocks(blocks, cx);
                }
                if style_changed {
                    editor.set_options(self.block_editor_options(), cx);
                }
            });
            self.block_editor_style = Some(style_key);
        }

        // Refresh the editor's host (attachments store, note list for wiki links, follow action)
        // every frame; `set_host` no-ops when nothing changed.
        let host = self.block_editor_host(cx);
        if let Some(editor) = self.block_editor.clone() {
            let _ = editor.update(cx, |editor, cx| editor.set_host(host, cx));
        }
    }

    /// The workspace data the block editor needs (attachments store, note list for wiki links, and
    /// the one host callback that follows a `[[link]]`).
    fn block_editor_host(
        &self,
        cx: &mut Context<Self>,
    ) -> crate::ui::block_editor::BlockEditorHost {
        use crate::ui::block_editor::BlockEditorHost;
        let open_app = cx.entity().downgrade();
        BlockEditorHost {
            store: self.active.as_ref().map(|active| active.store.clone()),
            notes: self
                .active
                .as_ref()
                .map(|active| active.notes.clone())
                .unwrap_or_default(),
            note_id: self
                .session
                .as_ref()
                .map(|session| session.meta.id.clone())
                .unwrap_or_default(),
            on_open_wiki: Some(std::rc::Rc::new(move |target: &str, cx: &mut gpui::App| {
                let target = target.to_string();
                let _ = open_app.update(cx, |this, cx| this.open_wiki_link(target, cx));
            })),
        }
    }

    /// Follow a `[[wiki link]]`: open the matching note, or create it (in the open note's folder,
    /// or the vault-root path for a `/Folder/Note` spelling) and open the new note. Mirrors the
    /// original's handler minus the "exact root path already exists as a folder" toast.
    fn open_wiki_link(&mut self, target: String, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let from_id = self
            .session
            .as_ref()
            .map(|session| session.meta.id.clone())
            .unwrap_or_default();
        if let Some(id) = gn_core::wiki_links::resolve_wiki_link(&target, &from_id, &active.notes) {
            self.open_note(id, cx);
            return;
        }
        let reference = gn_core::wiki_links::normalize_target(&target);
        if reference.is_empty() {
            return;
        }
        let leaf = gn_core::note_text::basename(&reference);
        let title =
            gn_core::note_text::sanitize_title(&gn_core::note_text::title_from_file_name(leaf));
        let parent = if let Some(root_path) = reference.strip_prefix('/') {
            gn_core::note_text::sanitize_dir(gn_core::note_text::dirname(root_path))
        } else {
            gn_core::note_text::dirname(&from_id).to_string()
        };
        let store = std::sync::Arc::clone(&active.store);
        let this = cx.entity().downgrade();
        let task = cx.background_executor().spawn(async move {
            store.create(
                &title,
                &parent,
                gn_core::note_text::MD_EXT,
                &gn_core::types::NoteCreateOptions::default(),
            )
        });
        cx.spawn(
            async move |_weak: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| match result {
                    Ok(meta) => {
                        this.load_snapshot_with_window(cx);
                        this.open_note(meta.id, cx);
                    }
                    Err(error) => this.toast(error.to_string(), cx),
                });
            },
        )
        .detach();
    }
}

impl GravityNotes {
    /// Start (or restart) the folder watcher for the active workspace.
    ///
    /// The watcher debounces backend-side and calls back on its own thread; events are marshalled
    /// here through a channel and coalesced before a single UI update. Our own writes arrive as
    /// events too, which `on_external_changes` filters by comparing the open note's baseline mtime.
    pub fn start_watcher(&mut self, cx: &mut Context<Self>) {
        self.watcher = None;
        self._watch_task = None;
        let Some(active) = &self.active else {
            return;
        };
        let root = active.entry.path.clone();
        let (tx, rx) = std::sync::mpsc::channel::<Vec<String>>();
        let watcher = match watch_folder(std::path::Path::new(&root), move |paths| {
            let _ = tx.send(paths);
        }) {
            Ok(watcher) => watcher,
            Err(error) => {
                // Watching is a nicety: a folder the backend can't watch still edits fine.
                eprintln!("gravity-notes: folder watcher unavailable: {error}");
                return;
            }
        };
        self.watcher = Some(watcher);
        let this = cx.entity().downgrade();
        let task = cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                let timer = cx
                    .background_executor()
                    .timer(std::time::Duration::from_millis(220));
                timer.await;
                let mut batches: Vec<Vec<String>> = Vec::new();
                while let Ok(paths) = rx.try_recv() {
                    batches.push(paths);
                }
                if batches.is_empty() {
                    continue;
                }
                let alive = this.update(cx, |this, cx| {
                    this.on_external_changes(batches, cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        self._watch_task = Some(task);
    }

    /// Coalesce one watcher tick: an empty batch means "refresh everything".
    fn on_external_changes(&mut self, batches: Vec<Vec<String>>, cx: &mut Context<Self>) {
        let refresh_all = batches.iter().any(|paths| paths.is_empty());
        let mut paths: Vec<String> = Vec::new();
        for batch in &batches {
            for path in batch {
                if !paths.contains(path) {
                    paths.push(path.clone());
                }
            }
        }
        if self.active.is_none() {
            return;
        }
        // Self-echo: the open note's own save moves its mtime to our baseline — ignore that path.
        let open_id = self.session.as_ref().map(|session| session.meta.id.clone());
        if let Some(open_id) = &open_id {
            paths.retain(|path| path != open_id);
        }
        let touches_open_note = refresh_all
            || open_id
                .as_ref()
                .is_some_and(|id| batches.iter().flatten().any(|path| path == id));
        if refresh_all || !paths.is_empty() {
            if let Some(active) = &self.active {
                crate::ui::images::refresh(cx, &active.store);
            }
            self.load_snapshot_with_window(cx);
        }
        if touches_open_note {
            self.reload_open_note_if_clean(cx);
        }
    }

    /// If the open note changed on disk and the buffer has no unsaved edits, swap in the disk copy.
    /// A dirty buffer keeps its edits; the next save reports the conflict instead.
    pub fn reload_open_note_if_clean(&mut self, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let Some(session) = &self.session else {
            return;
        };
        if session.dirty {
            return;
        }
        let id = session.meta.id.clone();
        let base = session.base_updated_at;
        let store = Arc::clone(&active.store);
        let this = cx.entity().downgrade();
        let task = cx.background_executor().spawn(async move {
            let mtime = store.stat(&id).ok().flatten();
            if mtime.is_some_and(|mtime| mtime > base) {
                store.get(&id).ok()
            } else {
                None
            }
        });
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let reloaded = task.await;
            if let Some(note) = reloaded {
                let _ = this.update(cx, |this, cx| {
                    if let Some(session) = &mut this.session {
                        if session.meta.id == note.meta.id && !session.dirty {
                            session.content = note.content.clone();
                            session.meta = note.meta.clone();
                            session.base_updated_at = note.meta.updated_at.unwrap_or(0);
                            // Re-seed the editors with the disk copy.
                            this.block_editor = None;
                            this.block_editor_note = None;
                            this.source_editor = None;
                            this.source_editor_note = None;
                            cx.notify();
                        }
                    }
                });
            }
        })
        .detach();
    }
}

impl GravityNotes {
    /// Export every note + attachment in the workspace as a `.md` zip (the original's
    /// "Export all notes…"): a native save dialog, then the transfer runs on the background pool.
    pub fn export_notes(&mut self, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let directory = dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
        let receiver = cx.prompt_for_new_path(
            &directory,
            Some(gn_core::storage::transfer::DEFAULT_EXPORT_FILENAME),
        );
        let this = cx.entity().downgrade();
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let chosen = match receiver.await {
                Ok(Ok(Some(path))) => Some(path),
                Ok(Ok(None)) => None,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| this.toast(error.to_string(), cx));
                    None
                }
                Err(_) => None,
            };
            let Some(path) = chosen else {
                return;
            };
            let store = Arc::clone(&store);
            let exported = cx
                .background_executor()
                .spawn(async move {
                    gn_core::storage::transfer::export_notes_to_path(store.as_ref(), path)
                })
                .await;
            let _ = this.update(cx, |this, cx| match exported {
                Ok(count) => this.toast(format!("Exported {count} notes"), cx),
                Err(error) => this.toast(format!("Export failed: {error}"), cx),
            });
        })
        .detach();
    }

    /// Import `.md` files (or a previously exported zip) into the workspace.
    pub fn import_notes(&mut self, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import notes".into()),
        });
        let this = cx.entity().downgrade();
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let paths = match receiver.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) => return,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| this.toast(error.to_string(), cx));
                    return;
                }
                Err(_) => return,
            };
            if paths.is_empty() {
                return;
            }
            let store = Arc::clone(&store);
            let imported = cx
                .background_executor()
                .spawn(async move {
                    gn_core::storage::transfer::import_notes_from_paths(store.as_ref(), &paths)
                })
                .await;
            let _ = this.update(cx, |this, cx| match imported {
                Ok(count) => {
                    this.toast(format!("Imported {count} notes"), cx);
                    this.load_snapshot_with_window(cx);
                    this.load_corpus(cx);
                }
                Err(error) => this.toast(format!("Import failed: {error}"), cx),
            });
        })
        .detach();
    }
}

impl GravityNotes {
    /// Called from the window's close interception: flush pending edits synchronously.
    ///
    /// Returns `false` to keep the window open when the buffer could not be saved (an unresolved
    /// conflict, a write failure) — the original stops the close in the same situation so a
    /// half-typed note is never silently dropped. A dirty buffer is written *synchronously* here
    /// because the window (and the async executor's chance to run) is about to go away.
    pub fn flush_before_close(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = &self.session else {
            return true;
        };
        if session.conflict.is_some() {
            self.toast(
                "Resolve the conflict before closing: the note changed on disk.",
                cx,
            );
            return false;
        }
        if !session.dirty {
            return true;
        }
        let Some(active) = &self.active else {
            return true;
        };
        let id = session.meta.id.clone();
        let content = session.content.clone();
        let base = session.base_updated_at;
        let canonical = match gn_core::note_text::write_note_content(&id, &content) {
            Ok(canonical) => canonical,
            Err(error) => {
                self.toast(error, cx);
                return false;
            }
        };
        match active.store.save(&id, &canonical, base) {
            Ok(meta) => {
                if let Some(session) = &mut self.session {
                    session.base_updated_at = meta.updated_at.unwrap_or(0);
                    session.dirty = false;
                }
                true
            }
            Err(error) => {
                self.toast(format!("Could not save before closing: {error}"), cx);
                false
            }
        }
    }
}

impl GravityNotes {
    /// Open the given note in a new window (the note row's "Open in New Window").
    pub fn open_note_in_new_window(&mut self, note_id: String, cx: &mut Context<Self>) {
        let Some(entry) = self.active.as_ref().map(|active| active.entry.clone()) else {
            return;
        };
        let _ = crate::open_app_window(
            cx,
            LaunchRequest {
                workspace: Some(entry),
                note: Some(note_id),
            },
            false,
        );
    }

    /// Open a workspace in a new window (workspace switcher / orb recents).
    pub fn open_workspace_in_new_window(&mut self, workspace_id: String, cx: &mut Context<Self>) {
        let Some(entry) = self
            .workspaces
            .iter()
            .find(|entry| entry.id == workspace_id)
            .cloned()
        else {
            return;
        };
        let _ = crate::open_app_window(
            cx,
            LaunchRequest {
                workspace: Some(entry),
                note: None,
            },
            false,
        );
    }
}

impl GravityNotes {
    fn make_rename_input(theme: &Theme, cx: &mut Context<Self>) -> Entity<TextInput> {
        let style = InputStyle {
            font_family: theme::UI_FONT.into(),
            font_weight: gpui::FontWeight(560.0),
            font_size: theme::FS_UI,
            line_height: 17.0,
            text_color: theme.text_1,
            placeholder_color: theme.text_4,
            selection_color: theme.text_selection(),
            caret_color: theme.text_1,
            letter_spacing: Some(theme::track(theme::TRACK_CHROME, theme::FS_UI)),
        };
        let app = cx.entity();
        let blur_app = app.clone();
        let escape_app = app.clone();
        cx.new(|cx| {
            TextInput::new(style, cx)
                .placeholder("Untitled")
                .on_submit(move |_window, cx| {
                    let _ = app.update(cx, |this, cx| this.commit_inline_rename(cx));
                })
                .on_escape(move |_window, cx| {
                    let _ = escape_app.update(cx, |this, cx| this.cancel_inline_rename(cx));
                })
                .on_blur(move |_window, cx| {
                    let _ = blur_app.update(cx, |this, cx| {
                        if this.renaming_note.is_some() {
                            this.commit_inline_rename(cx);
                        }
                    });
                })
        })
    }

    /// Begin the list's inline rename for a note (row menu Rename / F2).
    pub fn begin_rename_note(
        &mut self,
        note_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(title) = self
            .active
            .as_ref()
            .and_then(|active| active.notes.iter().find(|note| note.id == note_id))
            .map(|note| note.title.clone())
        else {
            return;
        };
        let input = self.rename_input.clone();
        let _ = input.update(cx, |input, cx| input.set_text(title, cx));
        self.renaming_note = Some(note_id);
        self.open_menu = None;
        let input = self.rename_input.clone();
        let _ = input.update(cx, |input, cx| {
            input.select_all(cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Commit the inline rename; no-ops when the title is unchanged or empty.
    pub fn commit_inline_rename(&mut self, cx: &mut Context<Self>) {
        if self.folder_edit.is_some() {
            self.commit_folder_edit(cx);
            return;
        }
        let Some(note_id) = self.renaming_note.clone() else {
            return;
        };
        let draft = self.rename_input.read(cx).content().trim().to_string();
        let current = self
            .active
            .as_ref()
            .and_then(|active| active.notes.iter().find(|note| note.id == note_id))
            .map(|note| note.title.clone())
            .unwrap_or_default();
        if draft.is_empty() || draft == current {
            self.renaming_note = None;
            cx.notify();
            return;
        }
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let this = cx.entity().downgrade();
        let task_id = note_id.clone();
        let task = cx
            .background_executor()
            .spawn(async move { store.rename(&task_id, &draft) });
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.renaming_note = None;
                match result {
                    Ok(meta) => {
                        let old_id = note_id;
                        if let Some(session) = &mut this.session {
                            if session.meta.id == old_id {
                                session.meta = meta.clone();
                            }
                        }
                        if let Some(active) = this.active.as_mut() {
                            if old_id != meta.id {
                                active.metadata = gn_core::metadata::with_renamed(
                                    &active.metadata,
                                    &old_id,
                                    &meta.id,
                                );
                            }
                        }
                        this.load_snapshot_with_window(cx);
                    }
                    Err(error) => this.toast(error.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn cancel_inline_rename(&mut self, cx: &mut Context<Self>) {
        let had = self.renaming_note.take().is_some() | self.folder_edit.take().is_some();
        if had {
            cx.notify();
        }
    }

    /// Begin renaming a folder in the rail.
    pub fn begin_rename_folder(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = gn_core::note_text::basename(&path).to_string();
        let input = self.rename_input.clone();
        let _ = input.update(cx, |input, cx| input.set_text(name, cx));
        self.renaming_note = None;
        self.folder_edit = Some(FolderEdit::Rename(path));
        self.open_menu = None;
        let _ = input.update(cx, |input, cx| {
            input.select_all(cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    /// Begin naming a new subfolder under `parent` in the rail.
    pub fn begin_new_subfolder(
        &mut self,
        parent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.rename_input.clone();
        let _ = input.update(cx, |input, cx| input.set_text("", cx));
        self.renaming_note = None;
        self.folder_edit = Some(FolderEdit::New(parent));
        self.open_menu = None;
        let _ = input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn commit_folder_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.folder_edit.take() else {
            return;
        };
        let name = self.rename_input.read(cx).content().trim().to_string();
        let name = gn_core::note_text::sanitize_segment(&name);
        if name.is_empty() {
            cx.notify();
            return;
        }
        let Some(active) = &self.active else {
            return;
        };
        let store = Arc::clone(&active.store);
        let this = cx.entity().downgrade();
        let task = cx.background_executor().spawn(async move {
            match edit {
                FolderEdit::New(parent) => store.create_folder(&parent, &name).map(|_| None),
                FolderEdit::Rename(path) => {
                    let clean = gn_core::note_text::sanitize_segment(&name);
                    let parent = gn_core::note_text::dirname(&path);
                    let next = if parent.is_empty() {
                        clean
                    } else {
                        format!("{parent}/{clean}")
                    };
                    if next == path {
                        return Ok(None);
                    }
                    store.move_folder(&path, &next).map(|_| Some((path, next)))
                }
            }
        });
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(moved) => {
                    if let Some((old_path, new_path)) = moved {
                        if let Some(active) = this.active.as_mut() {
                            active.metadata =
                                remap_metadata_prefix(&active.metadata, &old_path, &new_path);
                        }
                        if this.selected_folder.as_deref() == Some(old_path.as_str()) {
                            this.selected_folder = Some(new_path.clone());
                        }
                        let depth = old_path.matches('/').count();
                        this.expanded_folders = this
                            .expanded_folders
                            .iter()
                            .map(|path| {
                                if path == &old_path {
                                    new_path.clone()
                                } else if let Some(rest) =
                                    path.strip_prefix(&format!("{old_path}/"))
                                {
                                    format!("{new_path}/{rest}")
                                } else {
                                    path.clone()
                                }
                            })
                            .collect();
                        let _ = depth;
                    }
                    this.load_snapshot_with_window(cx);
                    cx.notify();
                }
                Err(error) => {
                    this.toast(error.to_string(), cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

/// Rewrite note ids under a renamed folder (`old/…` → `new/…`) in the metadata sidecar, so pins,
/// icons, appearances, creation stamps and the open note survive a folder rename.
fn remap_metadata_prefix(
    metadata: &NotesMetadata,
    old_path: &str,
    new_path: &str,
) -> NotesMetadata {
    let prefix = format!("{old_path}/");
    let map_id = |id: &str| -> String {
        match id.strip_prefix(&prefix) {
            Some(rest) => format!("{new_path}/{rest}"),
            None => id.to_string(),
        }
    };
    let mut next = metadata.clone();
    next.pinned = next.pinned.iter().map(|id| map_id(id)).collect();
    next.created = next
        .created
        .iter()
        .map(|(id, at)| (map_id(id), *at))
        .collect();
    next.icons = next
        .icons
        .iter()
        .map(|(id, icon)| (map_id(id), icon.clone()))
        .collect();
    next.appearances = next
        .appearances
        .iter()
        .map(|(id, appearance)| (map_id(id), appearance.clone()))
        .collect();
    next.active = next.active.as_deref().map(map_id);
    next
}

/// Which editing surface has keyboard focus, for the macOS Edit menu's routing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusSurface {
    BlockEditor,
    SourceEditor,
    Other,
}

impl GravityNotes {
    fn focused_surface(&self, window: &Window, cx: &gpui::App) -> FocusSurface {
        let Some(focused) = window.focused(cx) else {
            return FocusSurface::Other;
        };
        if let Some(editor) = &self.block_editor {
            let handle = gpui::Focusable::focus_handle(&*editor.read(cx), cx);
            if handle == focused {
                return FocusSurface::BlockEditor;
            }
        }
        if let Some(editor) = &self.source_editor {
            let handle = gpui::Focusable::focus_handle(&*editor.read(cx), cx);
            if handle == focused {
                return FocusSurface::SourceEditor;
            }
        }
        FocusSurface::Other
    }

    pub fn on_edit_undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.focused_surface(window, cx) {
            FocusSurface::BlockEditor => {
                if let Some(editor) = self.block_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.undo_command(cx));
                }
            }
            FocusSurface::SourceEditor => {
                if let Some(editor) = self.source_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.undo_command(window, cx));
                }
            }
            FocusSurface::Other => {}
        }
    }

    pub fn on_edit_redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.focused_surface(window, cx) {
            FocusSurface::BlockEditor => {
                if let Some(editor) = self.block_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.redo_command(cx));
                }
            }
            FocusSurface::SourceEditor => {
                if let Some(editor) = self.source_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.redo_command(window, cx));
                }
            }
            FocusSurface::Other => {}
        }
    }

    pub fn on_about_app(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(DialogKind::About, cx);
    }

    pub fn on_menu_cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.focused_surface(window, cx) {
            FocusSurface::BlockEditor => {
                if let Some(editor) = self.block_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.cut_command(window, cx));
                }
            }
            FocusSurface::SourceEditor => {
                if let Some(editor) = self.source_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.cut_command(window, cx));
                }
            }
            FocusSurface::Other => {}
        }
    }

    pub fn on_menu_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.focused_surface(window, cx) {
            FocusSurface::BlockEditor => {
                if let Some(editor) = self.block_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.copy_command(cx));
                }
            }
            FocusSurface::SourceEditor => {
                if let Some(editor) = self.source_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.copy_command(cx));
                }
            }
            FocusSurface::Other => {}
        }
    }

    pub fn on_menu_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.focused_surface(window, cx) {
            FocusSurface::BlockEditor => {
                if let Some(editor) = self.block_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.paste_command(window, cx));
                }
            }
            FocusSurface::SourceEditor => {
                if let Some(editor) = self.source_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.paste_command(window, cx));
                }
            }
            FocusSurface::Other => {}
        }
    }

    pub fn on_menu_select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.focused_surface(window, cx) {
            FocusSurface::BlockEditor => {
                if let Some(editor) = self.block_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.select_all(cx));
                }
            }
            FocusSurface::SourceEditor => {
                if let Some(editor) = self.source_editor.clone() {
                    let _ = editor.update(cx, |editor, cx| editor.select_all(cx));
                }
            }
            FocusSurface::Other => {}
        }
    }
}

impl GravityNotes {
    /// Open the software-update sheet, mirroring the original: show it first, then kick a check off
    /// unless one is already running or an update is already known.
    pub fn open_update_dialog(&mut self, cx: &mut Context<Self>) {
        let should_check = !matches!(
            self.update,
            UpdateStatus::Checking | UpdateStatus::Available { .. }
        );
        self.open_dialog(DialogKind::Update, cx);
        if should_check {
            self.check_for_updates(cx);
        }
    }

    /// Fetch and compare the update manifest (the original's updater check).
    ///
    /// `curl` is used from the background executor rather than an HTTP stack: macOS ships it, the
    /// manifest is a single small JSON file, and the check must never block the UI.
    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        self.update = UpdateStatus::Checking;
        cx.notify();
        let this = cx.entity().downgrade();
        cx.spawn(async move |_weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let task = cx.background_executor().spawn(async move {
                let output = std::process::Command::new("curl")
                    .args(["-fsSL", "--max-time", "15", UPDATE_MANIFEST_URL])
                    .output();
                match output {
                    Ok(output) if output.status.success() => {
                        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
                    }
                    Ok(output) => Err(format!(
                        "Could not reach the update server (curl exited with {}).",
                        output.status
                    )),
                    Err(error) => Err(format!("Could not run curl: {error}")),
                }
            });
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.update = match result {
                    Err(error) => UpdateStatus::Error(error),
                    Ok(body) => match parse_update_manifest(&body, env!("CARGO_PKG_VERSION")) {
                        Some(status) => status,
                        None => UpdateStatus::Error(
                            "The update server returned an unexpected manifest.".to_string(),
                        ),
                    },
                };
                cx.notify();
            });
        })
        .detach();
    }
}

/// Compare a Tauri updater manifest (`{ "version": "0.15.0", "notes": "…" }`) with the running
/// version. Returns `UpToDate`, `Available`, or `None` for a malformed manifest.
pub fn parse_update_manifest(body: &str, current_version: &str) -> Option<UpdateStatus> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let version = value.get("version")?.as_str()?.trim().to_string();
    if version.is_empty() {
        return None;
    }
    if !version_is_newer(&version, current_version) {
        return Some(UpdateStatus::UpToDate);
    }
    let notes = value
        .get("notes")
        .and_then(|notes| notes.as_str())
        .filter(|notes| !notes.trim().is_empty())
        .map(|notes| notes.to_string());
    Some(UpdateStatus::Available {
        version,
        notes,
        url: UPDATE_RELEASES_URL.to_string(),
    })
}

/// Numeric, dot-separated version comparison (`0.15.0` > `0.14.9`); prerelease/build suffixes are
/// ignored (the manifest publishes plain release versions).
pub fn version_is_newer(remote: &str, current: &str) -> bool {
    fn parts(version: &str) -> Vec<u64> {
        let release = version.split(['-', '+']).next().unwrap_or(version).trim();
        release
            .split('.')
            .map(|part| {
                part.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
            })
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let mut remote = parts(remote);
    let mut current = parts(current);
    while remote.len() < current.len() {
        remote.push(0);
    }
    while current.len() < remote.len() {
        current.push(0);
    }
    remote > current
}

#[cfg(test)]
mod update_tests {
    use super::{UpdateStatus, parse_update_manifest, version_is_newer};

    #[test]
    fn version_comparison_is_numeric_and_pads_short_versions() {
        assert!(version_is_newer("0.15.0", "0.14.0"));
        assert!(version_is_newer("0.14.1", "0.14.0"));
        assert!(version_is_newer("1.0", "0.99.99"));
        assert!(!version_is_newer("0.14.0", "0.14.0"));
        assert!(!version_is_newer("0.13.9", "0.14.0"));
        // Suffixes are ignored (release manifests publish plain versions).
        assert!(!version_is_newer("0.14.0-beta.1", "0.14.0"));
        assert!(version_is_newer("0.15.0-rc.1", "0.14.9"));
    }

    #[test]
    fn manifest_parses_available_and_up_to_date() {
        let newer = r#"{"version":"0.15.0","notes":"- Faster search\n- Drag and drop","pub_date":"2026-01-01T00:00:00Z"}"#;
        match parse_update_manifest(newer, "0.14.0") {
            Some(UpdateStatus::Available {
                version,
                notes,
                url,
            }) => {
                assert_eq!(version, "0.15.0");
                assert_eq!(notes.as_deref(), Some("- Faster search\n- Drag and drop"));
                assert!(url.ends_with("/releases/latest"));
            }
            other => panic!("expected available, got {other:?}"),
        }
        let same = r#"{"version":"0.14.0"}"#;
        assert_eq!(
            parse_update_manifest(same, "0.14.0"),
            Some(UpdateStatus::UpToDate)
        );
        assert_eq!(parse_update_manifest("{}", "0.14.0"), None);
        assert_eq!(parse_update_manifest("not json", "0.14.0"), None);
    }
}

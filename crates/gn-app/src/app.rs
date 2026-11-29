//! Application state, persistence wiring and the root workspace view.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    App, AsyncApp, Context, Entity, IntoElement, Render, SharedString, Task, WeakEntity, Window,
    WindowAppearance, div, prelude::*, px,
};

use gn_core::metadata::order_notes;
use gn_core::storage::{FileSystemNoteStore, NoteStore};
use gn_core::tree::{FolderDisclosureMode, FolderRow, build_folder_tree, notes_in_folder};
use gn_core::types::{NoteMeta, NotesMetadata, OtherFile, SortMode};
use gn_core::wiki_links::extract_wiki_links;

use crate::prefs::{
    AppPrefs, FontPref, PersistedState, ThemePref, WidthPref, WorkspaceUiState,
    effective_editor_font, effective_text_width,
};
use crate::storage::{
    Store, WorkspaceEntry, folder_name_from_path, load_workspaces, probe_folder, touch_workspace,
};
use crate::theme::{self, Accent, EditorFont, TextWidth, Theme, ThemeMode};
use crate::ui;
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
    /// Set when a save was refused because the file changed underneath us.
    pub conflict: Option<String>,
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

    // async bookkeeping (dropping a Task cancels it)
    _load_task: Option<Task<()>>,
    _note_task: Option<Task<()>>,
}

impl GravityNotes {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut persisted = PersistedState::load();
        let prefs = persisted.prefs();
        let system_dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let mode = prefs.theme.resolve(system_dark);
        let accent = prefs.accent.value();
        let theme = Theme::new(mode, accent);
        let workspaces = load_workspaces();
        let search_input = Self::make_search_input(&theme, cx);

        let last = persisted
            .prefs
            .last_active_workspace
            .clone()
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
            search: String::new(),
            selected_folder: None,
            expanded_folders: Vec::new(),
            rail_width: ui::folder_rail::RAIL_DEFAULT_WIDTH,
            sidebar_width: ui::note_list::SIDEBAR_DEFAULT_WIDTH,
            rail_open: true,
            sidebar_collapsed: false,
            session: None,
            scrolling_to_open: false,
            _load_task: None,
            _note_task: None,
        };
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
            font_size: 12.5,
            line_height: 18.0,
            text_color: theme.text_1,
            placeholder_color: theme.text_3,
            selection_color: theme.text_selection(),
            caret_color: theme.text_1,
        };
        let app = cx.entity();
        cx.new(|cx| {
            TextInput::new(style, cx)
                .placeholder("Search or create a note\u{2026}")
                .on_change(move |text, cx| {
                    let text = text.to_string();
                    let _ = app.update(cx, |this, cx| {
                        this.set_search(text, cx);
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
                        let live_ids: Vec<String> = snapshot
                            .notes
                            .iter()
                            .map(|note| note.id.clone())
                            .collect();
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
                        // Restore the sidecar's open note when nothing is open in this window.
                        if this.session.is_none() {
                            if let Some(active_id) = this.active.as_ref().and_then(|a| a.metadata.active.clone()) {
                                if this.active.as_ref().is_some_and(|a| {
                                    a.notes.iter().any(|note| note.id == active_id)
                                }) {
                                    this.open_note(active_id, cx);
                                }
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
                        this.session = Some(NoteSession {
                            meta: note.meta.clone(),
                            content: note.content,
                            loaded: true,
                            dirty: false,
                            mode: EditorMode::Blocks,
                            base_updated_at: note.meta.updated_at.unwrap_or(0),
                            conflict: None,
                        });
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

    fn set_active_note_metadata(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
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

    /// The notes the middle pane shows, ordered: folder scope first, then pinned-first sort.
    pub fn visible_notes(&self) -> Vec<NoteMeta> {
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let scoped: Vec<NoteMeta> = notes_in_folder(&active.notes, self.selected_folder.as_deref())
            .into_iter()
            .cloned()
            .collect();
        order_notes(scoped, &active.metadata)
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
        (
            override_.editor_font.clone(),
            override_.text_width.clone(),
        )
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
        let accent = self.prefs.accent.value();
        self.theme = Theme::new(mode, accent)
            .with_appearance(self.editor_font(), self.text_width());
        cx.notify();
    }

    pub fn set_theme_pref(&mut self, pref: ThemePref, cx: &mut Context<Self>) {
        self.prefs.theme = pref;
        self.apply_theme(cx);
        self.persist();
    }

    pub fn set_accent(&mut self, accent: Accent, cx: &mut Context<Self>) {
        self.prefs.accent = crate::prefs::AccentPref::from_value(accent);
        self.ui.accent = self.prefs.accent;
        self.apply_theme(cx);
        self.persist();
        self.persist_ui();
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
            .line_height(px(theme::LH_UI));

        match &self.active {
            Some(active) if active.ready => root
                .child(ui::top_bar::render(self, viewport, cx))
                .child(ui::workspace_body::render(self, viewport, cx)),
            Some(_) | None => root.child(ui::folder_gate::render(self, cx)),
        }
    }
}

/// Formatting helpers shared by the panes (timestamps, counts).
pub mod format {
    /// `23:13` for today, `15.06.25` for an earlier date — the two shapes the note list uses.
    pub fn list_time(updated_at: Option<i64>) -> String {
        let Some(ms) = updated_at else {
            return String::new();
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let then = ms;
        let (y, m, d, hh, mm) = civil_from_ms(then);
        let (now_y, now_m, now_d, _, _) = civil_from_ms(now);
        if (y, m, d) == (now_y, now_m, now_d) {
            format!("{hh:02}:{mm:02}")
        } else {
            format!("{d:02}.{m:02}.{:02}", y % 100)
        }
    }

    /// A civil UTC breakdown of an epoch-ms timestamp (enough for list labels).
    pub fn civil_from_ms(ms: i64) -> (i64, u32, u32, u32, u32) {
        let seconds = ms.div_euclid(1000);
        let days = seconds.div_euclid(86_400);
        let secs_of_day = seconds.rem_euclid(86_400);
        let (y, m, d) = civil_from_days(days);
        let hh = (secs_of_day / 3600) as u32;
        let mm = ((secs_of_day % 3600) / 60) as u32;
        (y, m, d, hh, mm)
    }

    fn civil_from_days(days: i64) -> (i64, u32, u32) {
        // Howard Hinnant's civil_from_days.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        (if m <= 2 { y + 1 } else { y }, m, d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civils() {
        assert_eq!(format::civil_from_ms(0), (1970, 1, 1, 0, 0));
        assert_eq!(format::civil_from_ms(1_735_689_600_000), (2025, 1, 1, 0, 0));
    }
}

impl GravityNotes {
    /// Create a note in the current scope and open it.
    pub fn new_note(&mut self, cx: &mut Context<Self>) {
        let Some(active) = &self.active else {
            return;
        };
        let parent = self.selected_folder.clone().unwrap_or_default();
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
                }
                cx.notify();
            });
        });
        self._load_task = Some(task);
    }
}

impl GravityNotes {
    /// The orb's menu: workspace recents plus the app-wide actions. The popup itself lands with the
    /// menu system; until then the orb is inert.
    pub fn toggle_orb_menu(&mut self, cx: &mut Context<Self>) {
        let _ = cx;
    }
}

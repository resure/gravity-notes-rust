//! Application state and the root workspace view.

use gpui::{
    App, Context, IntoElement, Render, SharedString, Window, div, prelude::*, px,
};

use crate::theme::{self, Accent, EditorFont, TextWidth, Theme, ThemeMode};
use crate::ui;

/// One open notes folder. The registry of these is the original's IndexedDB workspace registry;
/// natively it is a small JSON file in Application Support.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceInfo {
    pub id: String,
    pub path: String,
    pub label: String,
}

/// Root state for one window.
pub struct GravityNotes {
    pub theme: Theme,
    pub mode: ThemeMode,
    pub accent: Accent,
    pub editor_font: EditorFont,
    pub text_width: TextWidth,

    /// Live search query (the single box that both searches and creates).
    pub search: String,
    /// Whether the folder rail is shown beside the note list.
    pub rail_open: bool,
    /// Whether both side panels are tucked away (editor fills the window).
    pub sidebar_collapsed: bool,
    /// Which rail row is selected; `None` = All Notes.
    pub selected_folder: Option<String>,
    /// The open note, if any.
    pub open_note: Option<SharedString>,
    pub workspaces: Vec<WorkspaceInfo>,
    pub active_workspace: Option<String>,
}

impl GravityNotes {
    pub fn new(theme: Theme, _cx: &mut Context<Self>) -> Self {
        Self {
            theme,
            mode: ThemeMode::Light,
            accent: Accent::Amber,
            editor_font: EditorFont::Sans,
            text_width: TextWidth::Normal,
            search: String::new(),
            rail_open: true,
            sidebar_collapsed: false,
            selected_folder: None,
            open_note: None,
            workspaces: Vec::new(),
            active_workspace: None,
        }
    }

    pub fn rebuild_theme(&mut self) {
        self.theme = Theme::new(self.mode, self.accent)
            .with_appearance(self.editor_font, self.text_width);
    }

    pub fn toggle_panels(&mut self) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
    }
}

impl Render for GravityNotes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(self.theme.bg_desk)
            .text_color(self.theme.text_1)
            .font_family(theme::UI_FONT)
            .text_size(px(theme::FS_UI))
            .line_height(px(theme::LH_UI))
            .child(ui::top_bar::render(self, viewport, cx))
            .child(ui::workspace_body::render(self, viewport, cx))
    }
}

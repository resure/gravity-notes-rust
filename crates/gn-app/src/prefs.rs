//! Durable app preferences and per-workspace UI state.
//!
//! The original keeps these in `localStorage`: app settings under `gravity-notes:settings`, theme
//! under `gravity-notes:theme`, and per-workspace layout under workspace-namespaced keys. A native
//! app has no localStorage, so the same values live in tiny JSON files under
//! `~/Library/Application Support/Gravity Notes/` — same shape, same tolerant parsing, one atomic
//! write per change.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::theme::{Accent, EditorFont, TextWidth, ThemeMode};

/// `ThemePref` from `App.tsx`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePref {
    pub fn resolve(self, system_dark: bool) -> ThemeMode {
        match self {
            ThemePref::System => {
                if system_dark {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                }
            }
            ThemePref::Light => ThemeMode::Light,
            ThemePref::Dark => ThemeMode::Dark,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            ThemePref::System => "system",
            ThemePref::Light => "light",
            ThemePref::Dark => "dark",
        }
    }
}

/// A setting that can be "Default" (inherit) or an explicit value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FontPref {
    #[default]
    Default,
    Sans,
    Serif,
    Mono,
}

impl FontPref {
    pub fn value(self) -> Option<EditorFont> {
        match self {
            FontPref::Default => None,
            FontPref::Sans => Some(EditorFont::Sans),
            FontPref::Serif => Some(EditorFont::Serif),
            FontPref::Mono => Some(EditorFont::Mono),
        }
    }

    pub fn from_value(value: Option<EditorFont>) -> Self {
        match value {
            None => FontPref::Default,
            Some(EditorFont::Sans) => FontPref::Sans,
            Some(EditorFont::Serif) => FontPref::Serif,
            Some(EditorFont::Mono) => FontPref::Mono,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            FontPref::Default => "default",
            FontPref::Sans => "sans",
            FontPref::Serif => "serif",
            FontPref::Mono => "mono",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WidthPref {
    #[default]
    Default,
    Narrow,
    Normal,
    Wide,
    Unlimited,
}

impl WidthPref {
    pub fn value(self) -> Option<TextWidth> {
        match self {
            WidthPref::Default => None,
            WidthPref::Narrow => Some(TextWidth::Narrow),
            WidthPref::Normal => Some(TextWidth::Normal),
            WidthPref::Wide => Some(TextWidth::Wide),
            WidthPref::Unlimited => Some(TextWidth::Unlimited),
        }
    }

    pub fn from_value(value: Option<TextWidth>) -> Self {
        match value {
            None => WidthPref::Default,
            Some(TextWidth::Narrow) => WidthPref::Narrow,
            Some(TextWidth::Normal) => WidthPref::Normal,
            Some(TextWidth::Wide) => WidthPref::Wide,
            Some(TextWidth::Unlimited) => WidthPref::Unlimited,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            WidthPref::Default => "default",
            WidthPref::Narrow => "narrow",
            WidthPref::Normal => "normal",
            WidthPref::Wide => "wide",
            WidthPref::Unlimited => "unlimited",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AccentPref {
    #[default]
    Amber,
    Blue,
    Gray,
}

impl AccentPref {
    pub fn value(self) -> Accent {
        match self {
            AccentPref::Amber => Accent::Amber,
            AccentPref::Blue => Accent::Blue,
            AccentPref::Gray => Accent::Gray,
        }
    }

    pub fn from_value(value: Accent) -> Self {
        match value {
            Accent::Amber => AccentPref::Amber,
            Accent::Blue => AccentPref::Blue,
            Accent::Gray => AccentPref::Gray,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            AccentPref::Amber => "amber",
            AccentPref::Blue => "blue",
            AccentPref::Gray => "gray",
        }
    }
}

/// App-wide preferences (`gravity-notes:settings` + `gravity-notes:theme`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppPrefs {
    pub theme: ThemePref,
    pub accent: AccentPref,
    pub editor_font: FontPref,
    pub text_width: WidthPref,
    pub show_toolbar: bool,
    pub show_note_icons: bool,
    pub check_spelling: bool,
    /// Settings › Editor › "Open text files as" (app-wide default; a workspace may override).
    pub text_file_mode: TextFileModePref,
    /// Workspace restored on launch (the original's `loadLastActiveId`).
    pub last_active_workspace: Option<String>,
}

impl Default for AppPrefs {
    fn default() -> Self {
        Self {
            theme: ThemePref::System,
            accent: AccentPref::Amber,
            editor_font: FontPref::Default,
            text_width: WidthPref::Default,
            show_toolbar: false,
            show_note_icons: false,
            check_spelling: false,
            text_file_mode: TextFileModePref::Default,
            last_active_workspace: None,
        }
    }
}

/// Per-workspace UI state, the native counterpart of the workspace-namespaced localStorage keys
/// (`rail-open`, `sidebar-collapsed`, selected folder, the two panel widths, expanded folders).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkspaceUiState {
    pub rail_open: bool,
    pub sidebar_collapsed: bool,
    pub selected_folder: Option<String>,
    pub rail_width: f32,
    pub sidebar_width: f32,
    pub expanded_folders: Vec<String>,
    /// Per-workspace appearance overrides ("default" = inherit the app value).
    pub editor_font: FontPref,
    pub text_width: WidthPref,
    /// `None` inherits the app accent (the original's "Default" option in this-workspace settings).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<AccentPref>,
    /// New-file destination: empty = current folder, "/" = workspace root, else a folder path.
    pub new_file_folder: String,
    /// Settings › Editor › "Open text files as markdown" (`default` = app setting).
    pub text_file_mode: TextFileModePref,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextFileModePref {
    #[default]
    Default,
    Text,
    Markdown,
}

impl Default for WorkspaceUiState {
    fn default() -> Self {
        Self {
            rail_open: true,
            sidebar_collapsed: false,
            selected_folder: None,
            rail_width: 236.0,
            sidebar_width: 324.0,
            expanded_folders: Vec::new(),
            editor_font: FontPref::Default,
            text_width: WidthPref::Default,
            accent: None,
            new_file_folder: String::new(),
            text_file_mode: TextFileModePref::Default,
        }
    }
}

/// All persisted UI state: prefs plus the per-workspace map.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PersistedState {
    pub prefs: AppPrefs,
    pub workspaces: BTreeMap<String, WorkspaceUiState>,
}

/// `~/Library/Application Support/Gravity Notes/`.
///
/// `GN_DATA_DIR` overrides the location (dev/test runs, the capture scripts and the bundled
/// test fixture use it to keep throwaway vaults and state inside the repository instead of the
/// user's real app data).
pub fn app_support_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("GN_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("Gravity Notes")
}

fn state_path() -> PathBuf {
    app_support_dir().join("ui-state.json")
}

impl PersistedState {
    pub fn load() -> Self {
        let Ok(text) = std::fs::read_to_string(state_path()) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save(&self) {
        let dir = app_support_dir();
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let Ok(text) = serde_json::to_string_pretty(self) else {
            return;
        };
        let path = state_path();
        let tmp = dir.join("ui-state.json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    pub fn prefs(&self) -> AppPrefs {
        self.prefs.clone()
    }
}

/// Resolve the effective editor font: note override → workspace → app → sans.
pub fn effective_editor_font(
    prefs: &AppPrefs,
    workspace: &WorkspaceUiState,
    note: Option<&str>,
) -> EditorFont {
    note.and_then(EditorFont::parse)
        .or_else(|| workspace.editor_font.value())
        .or_else(|| prefs.editor_font.value())
        .unwrap_or(EditorFont::Sans)
}

/// Resolve the effective text width the same way.
pub fn effective_text_width(
    prefs: &AppPrefs,
    workspace: &WorkspaceUiState,
    note: Option<&str>,
) -> TextWidth {
    note.and_then(TextWidth::parse)
        .or_else(|| workspace.text_width.value())
        .or_else(|| prefs.text_width.value())
        .unwrap_or(TextWidth::Normal)
}

/// Resolve the effective accent: workspace override → app accent (which is always concrete).
pub fn effective_accent(prefs: &AppPrefs, workspace: &WorkspaceUiState) -> Accent {
    workspace.accent.unwrap_or(prefs.accent).value()
}

/// Resolve whether text files open as Markdown: workspace override → app setting.
pub fn effective_text_file_mode(
    prefs: &AppPrefs,
    workspace: &WorkspaceUiState,
) -> TextFileModePref {
    match workspace.text_file_mode {
        TextFileModePref::Default => prefs.text_file_mode,
        mode => mode,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_original() {
        let prefs = AppPrefs::default();
        assert_eq!(prefs.theme, ThemePref::System);
        assert_eq!(prefs.accent, AccentPref::Amber);
        assert_eq!(prefs.editor_font, FontPref::Default);
        let ui = WorkspaceUiState::default();
        assert!(ui.rail_open);
        assert!(!ui.sidebar_collapsed);
        assert_eq!(ui.rail_width, 236.0);
        assert_eq!(ui.sidebar_width, 324.0);
    }

    #[test]
    fn tolerant_parse_of_stored_json() {
        let parsed: PersistedState = serde_json::from_str(
            r#"{"prefs":{"theme":"dark","accent":"blue"},"workspaces":{"tauri:/x":{"railOpen":false}}}"#,
        )
        .unwrap();
        assert_eq!(parsed.prefs.theme, ThemePref::Dark);
        assert_eq!(parsed.prefs.accent, AccentPref::Blue);
        assert_eq!(parsed.workspaces["tauri:/x"].rail_open, false);
        // Missing fields take defaults.
        assert_eq!(parsed.prefs.editor_font, FontPref::Default);
    }

    #[test]
    fn appearance_resolution_steps_outward() {
        let mut prefs = AppPrefs::default();
        prefs.editor_font = FontPref::Mono;
        let mut ui = WorkspaceUiState::default();
        assert_eq!(effective_editor_font(&prefs, &ui, None), EditorFont::Mono);
        assert_eq!(effective_accent(&prefs, &ui), Accent::Amber);
        ui.editor_font = FontPref::Serif;
        assert_eq!(effective_editor_font(&prefs, &ui, None), EditorFont::Serif);
        assert_eq!(
            effective_editor_font(&prefs, &ui, Some("sans")),
            EditorFont::Sans
        );
        assert_eq!(effective_text_width(&prefs, &ui, None), TextWidth::Normal);
    }
}

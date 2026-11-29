//! App-wide / per-workspace settings and per-note appearance resolution — the pure parts of
//! `src/hooks/useSettings.ts`.
//!
//! `localStorage` has no native equivalent, so persistence itself stays in the app layer: it reads
//! the raw stored JSON text and hands it to the tolerant loaders here, then writes back the
//! serialised struct. Everything the TS module decided about defaults, unknown stored values, and
//! the merge-into-the-freshest-stored-object semantics is reproduced, and nothing here can panic on
//! malformed stored data.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::types::NoteAppearanceOverride;

/// Declare one settings value enum (the persisted strings are the TS union values).
macro_rules! stored_string_enum {
    (
        $(#[$meta:meta])*
        $name:ident, default = $default:ident, {
            $($variant:ident => $stored:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "lowercase")]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            /// Every value, in the order the original declares them.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The persisted string form (the TS value union member).
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $stored),+
                }
            }

            /// Parse a persisted value; unknown strings yield `None` (callers fall back).
            pub fn parse(value: &str) -> Option<Self> {
                match value {
                    $($stored => Some(Self::$variant)),+,
                    _ => None,
                }
            }

            /// Tolerant stored-field read: absent, non-string or unknown values take `fallback`.
            pub fn from_stored(value: Option<&Value>, fallback: Self) -> Self {
                value
                    .and_then(Value::as_str)
                    .and_then(Self::parse)
                    .unwrap_or(fallback)
            }

            /// Tolerant in-memory read (e.g. a sidecar's raw string field).
            pub fn from_stored_str(value: Option<&str>, fallback: Self) -> Self {
                value.and_then(Self::parse).unwrap_or(fallback)
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::$default
            }
        }
    };
}

/// Declare one `'default'`-able override enum over an existing value enum.
macro_rules! stored_pref_enum {
    (
        $(#[$meta:meta])*
        $name:ident, value = $value:ident, {
            $($variant:ident => $stored:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "lowercase")]
        pub enum $name {
            /// Inherit the wider scope's value instead of overriding it.
            Default,
            $($variant),+
        }

        impl $name {
            /// `Default` first, then every concrete value in the original's order.
            pub const ALL: &'static [Self] = &[Self::Default, $(Self::$variant),+];

            /// The persisted string form: `'default'` or a value string.
            pub fn as_str(self) -> &'static str {
                match self {
                    Self::Default => "default",
                    $(Self::$variant => $stored),+
                }
            }

            /// Parse a persisted value; unknown strings yield `None` (callers fall back).
            pub fn parse(value: &str) -> Option<Self> {
                match value {
                    "default" => Some(Self::Default),
                    $($stored => Some(Self::$variant)),+,
                    _ => None,
                }
            }

            /// Tolerant stored-field read: absent, non-string or unknown values take `fallback`.
            pub fn from_stored(value: Option<&Value>, fallback: Self) -> Self {
                value
                    .and_then(Value::as_str)
                    .and_then(Self::parse)
                    .unwrap_or(fallback)
            }

            /// Tolerant in-memory read (e.g. a sidecar's raw string field).
            pub fn from_stored_str(value: Option<&str>, fallback: Self) -> Self {
                value.and_then(Self::parse).unwrap_or(fallback)
            }

            /// Whether this layer inherits instead of overriding.
            pub fn is_default(self) -> bool {
                matches!(self, Self::Default)
            }

            /// The effective value once this preference is resolved over `inherited`.
            pub fn resolve(self, inherited: $value) -> $value {
                match self {
                    Self::Default => inherited,
                    $(Self::$variant => $value::$variant),+
                }
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::Default
            }
        }
    };
}

// ---------------------------------------------------------------------------------------------
// Value types (the settings enums the UI renders as choice rows)
// ---------------------------------------------------------------------------------------------

stored_string_enum!(
    /// Font family for note CONTENT — the WYSIWYG editor + read-only preview (both `.yfm`) and the note
    /// title. Never the app chrome or the raw Markup editor. `Sans` is the native system font.
    EditorFont, default = Sans, {
        Sans => "sans",
        Serif => "serif",
        Mono => "mono",
    }
);

stored_string_enum!(
    /// Accent hue for the app mark: the orb menu, the saving-status dot, and the list-selection wash.
    AccentColor, default = Amber, {
        Amber => "amber",
        Blue => "blue",
        Gray => "gray",
    }
);

stored_string_enum!(
    /// Max text measure of the editor/preview column. `Unlimited` = no cap (fills the pane).
    TextWidth, default = Normal, {
        Narrow => "narrow",
        Normal => "normal",
        Wide => "wide",
        Unlimited => "unlimited",
    }
);

stored_string_enum!(
    /// How a plain text file (`.txt` / extensionless) is shown: as literal text or parsed as Markdown.
    TextFileMode, default = Text, {
        Text => "text",
        Markdown => "markdown",
    }
);

/// Every note-content font, in the order the original declares them.
pub const EDITOR_FONTS: &[EditorFont] = EditorFont::ALL;
/// Every accent hue, in the order the original declares them.
pub const ACCENT_COLORS: &[AccentColor] = AccentColor::ALL;
/// Every editor/preview text width, in the order the original declares them.
pub const TEXT_WIDTHS: &[TextWidth] = TextWidth::ALL;
/// Every text-file mode, in the order the original declares them.
pub const TEXT_FILE_MODES: &[TextFileMode] = TextFileMode::ALL;

// ---------------------------------------------------------------------------------------------
// Override preferences: `'default'` inherits the wider scope's value instead of overriding it.
// ---------------------------------------------------------------------------------------------

stored_pref_enum!(
    /// Per-workspace override of the app [`EditorFont`]; `Default` inherits the app value.
    EditorFontPref, value = EditorFont, {
        Sans => "sans",
        Serif => "serif",
        Mono => "mono",
    }
);

stored_pref_enum!(
    /// Per-workspace override of the app [`AccentColor`]; `Default` inherits the app value.
    AccentColorPref, value = AccentColor, {
        Amber => "amber",
        Blue => "blue",
        Gray => "gray",
    }
);

stored_pref_enum!(
    /// Per-note / per-workspace override of the app [`TextWidth`]; `Default` inherits outward.
    TextWidthPref, value = TextWidth, {
        Narrow => "narrow",
        Normal => "normal",
        Wide => "wide",
        Unlimited => "unlimited",
    }
);

stored_pref_enum!(
    /// Per-workspace override of the app [`TextFileMode`]; `Default` inherits the app value.
    TextFileModePref, value = TextFileMode, {
        Text => "text",
        Markdown => "markdown",
    }
);

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

/// App-wide user preferences (persisted in `localStorage` in the original, like theme/sidebar).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Show a per-note icon in the list + the note title (experimental; the IconPicker feature).
    pub show_note_icons: bool,
    /// Show the formatting toolbar above the note body. Off by default: the editor is keyboard-first.
    pub show_editor_toolbar: bool,
    /// Enable native spellcheck in both note-body editor modes. Off by default.
    pub spellcheck: bool,
    /// Font for the editor + preview + title (note content only). Default `sans`.
    pub editor_font: EditorFont,
    /// App accent hue. Default `amber` (the logo orange).
    pub accent_color: AccentColor,
    /// Editor/preview text column width. Default `normal` (a readable measure).
    pub text_width: TextWidth,
    /// Whether plain text files open as text or as Markdown.
    pub text_file_mode: TextFileMode,
}

/// The defaults a missing / invalid stored value falls back to.
pub const DEFAULT_SETTINGS: Settings = Settings {
    show_note_icons: false,
    show_editor_toolbar: false,
    spellcheck: false,
    editor_font: EditorFont::Sans,
    accent_color: AccentColor::Amber,
    text_width: TextWidth::Normal,
    text_file_mode: TextFileMode::Text,
};

impl Default for Settings {
    fn default() -> Self {
        DEFAULT_SETTINGS
    }
}

impl Settings {
    /// Tolerant parse of an already-decoded JSON value (the stored object, or anything else).
    /// Absent / wrong-typed / unknown fields take their [`DEFAULT_SETTINGS`] value.
    pub fn from_value(value: &Value) -> Self {
        let object = value.as_object();
        Self {
            show_note_icons: bool_stored(object, "showNoteIcons", DEFAULT_SETTINGS.show_note_icons),
            show_editor_toolbar: bool_stored(
                object,
                "showEditorToolbar",
                DEFAULT_SETTINGS.show_editor_toolbar,
            ),
            spellcheck: bool_stored(object, "spellcheck", DEFAULT_SETTINGS.spellcheck),
            editor_font: EditorFont::from_stored(
                object.and_then(|object| object.get("editorFont")),
                DEFAULT_SETTINGS.editor_font,
            ),
            accent_color: AccentColor::from_stored(
                object.and_then(|object| object.get("accentColor")),
                DEFAULT_SETTINGS.accent_color,
            ),
            text_width: TextWidth::from_stored(
                object.and_then(|object| object.get("textWidth")),
                DEFAULT_SETTINGS.text_width,
            ),
            text_file_mode: TextFileMode::from_stored(
                object.and_then(|object| object.get("textFileMode")),
                DEFAULT_SETTINGS.text_file_mode,
            ),
        }
    }

    /// Tolerant parse of the raw stored text. Absent / empty / malformed JSON → [`DEFAULT_SETTINGS`].
    pub fn from_stored(stored: Option<&str>) -> Self {
        stored
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .map(|value| Self::from_value(&value))
            .unwrap_or(DEFAULT_SETTINGS)
    }

    /// Serialise back to the storage shape: every field present, camelCase, enum values as strings.
    pub fn to_stored(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }
}

impl<'de> Deserialize<'de> for Settings {
    /// Field-wise tolerant like the TS loader: unknown values degrade to defaults instead of failing.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        Ok(Self::from_value(&value))
    }
}

/// The pure core of `usePersistedSettings.set`: re-read the freshest stored object, change one field,
/// and return the result to persist — so a concurrent writer's fields survive.
pub fn update_settings(stored: Option<&str>, update: impl FnOnce(&mut Settings)) -> Settings {
    let mut settings = Settings::from_stored(stored);
    update(&mut settings);
    settings
}

// ---------------------------------------------------------------------------------------------
// Per-workspace settings
// ---------------------------------------------------------------------------------------------

/// Per-workspace settings overrides; `Default` inherits the app-wide value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSettings {
    pub editor_font: EditorFontPref,
    pub accent_color: AccentColorPref,
    pub text_width: TextWidthPref,
    pub text_file_mode: TextFileModePref,
}

/// Every workspace override inherits by default (`'default'` in the stored JSON).
pub const DEFAULT_WORKSPACE_SETTINGS: WorkspaceSettings = WorkspaceSettings {
    editor_font: EditorFontPref::Default,
    accent_color: AccentColorPref::Default,
    text_width: TextWidthPref::Default,
    text_file_mode: TextFileModePref::Default,
};

impl Default for WorkspaceSettings {
    fn default() -> Self {
        DEFAULT_WORKSPACE_SETTINGS
    }
}

impl WorkspaceSettings {
    /// Tolerant parse of the stored overrides object; every field is a `'default'`-able pref.
    pub fn from_value(value: &Value) -> Self {
        let object = value.as_object();
        Self {
            editor_font: EditorFontPref::from_stored(
                object.and_then(|object| object.get("editorFont")),
                EditorFontPref::Default,
            ),
            accent_color: AccentColorPref::from_stored(
                object.and_then(|object| object.get("accentColor")),
                AccentColorPref::Default,
            ),
            text_width: TextWidthPref::from_stored(
                object.and_then(|object| object.get("textWidth")),
                TextWidthPref::Default,
            ),
            text_file_mode: TextFileModePref::from_stored(
                object.and_then(|object| object.get("textFileMode")),
                TextFileModePref::Default,
            ),
        }
    }

    /// Tolerant parse of the raw stored text; absent / malformed JSON → [`DEFAULT_WORKSPACE_SETTINGS`].
    pub fn from_stored(stored: Option<&str>) -> Self {
        stored
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .map(|value| Self::from_value(&value))
            .unwrap_or(DEFAULT_WORKSPACE_SETTINGS)
    }

    /// Serialise back to the storage shape (all fields present, `'default'` kept explicitly).
    pub fn to_stored(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }
}

impl<'de> Deserialize<'de> for WorkspaceSettings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        Ok(Self::from_value(&value))
    }
}

/// The pure core of the workspace-settings setter: merge a change into the freshest stored object.
pub fn update_workspace_settings(
    stored: Option<&str>,
    update: impl FnOnce(&mut WorkspaceSettings),
) -> WorkspaceSettings {
    let mut settings = WorkspaceSettings::from_stored(stored);
    update(&mut settings);
    settings
}

// ---------------------------------------------------------------------------------------------
// Per-note appearance
// ---------------------------------------------------------------------------------------------

/// Per-note overrides — the innermost layer; wins over both workspace and app. `'default'` inherits.
/// Accent is deliberately NOT overridable per-note (it's app/workspace only) — the app mark shouldn't
/// recolor as you browse notes. Persisted in the metadata sidecar (like icons), NOT in localStorage,
/// so it survives rename/move and travels with the folder; see [`note_appearance_of`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteAppearance {
    pub editor_font: EditorFontPref,
    pub text_width: TextWidthPref,
}

/// All-inherit per-note appearance (no override).
pub const DEFAULT_NOTE_APPEARANCE: NoteAppearance = NoteAppearance {
    editor_font: EditorFontPref::Default,
    text_width: TextWidthPref::Default,
};

impl Default for NoteAppearance {
    fn default() -> Self {
        DEFAULT_NOTE_APPEARANCE
    }
}

/// Resolve a note's sidecar override (raw strings, absent field = inherit) to a validated
/// [`NoteAppearance`]. Unknown / absent values degrade to `'default'`, so a sidecar written by a
/// newer build can't inject an unsupported font/width. Pass `None` for "no override" / no note.
pub fn note_appearance_of(over: Option<&NoteAppearanceOverride>) -> NoteAppearance {
    NoteAppearance {
        editor_font: EditorFontPref::from_stored_str(
            over.and_then(|over| over.editor_font.as_deref()),
            EditorFontPref::Default,
        ),
        text_width: TextWidthPref::from_stored_str(
            over.and_then(|over| over.text_width.as_deref()),
            TextWidthPref::Default,
        ),
    }
}

/// The sidecar form of a per-note appearance: only overridden fields, `'default'` becomes absent.
pub fn note_appearance_to_override(appearance: &NoteAppearance) -> NoteAppearanceOverride {
    let mut over = NoteAppearanceOverride::default();
    if appearance.editor_font != EditorFontPref::Default {
        over.editor_font = Some(appearance.editor_font.as_str().to_string());
    }
    if appearance.text_width != TextWidthPref::Default {
        over.text_width = Some(appearance.text_width.as_str().to_string());
    }
    over
}

/// True when at least one field overrides its inherited value (drives the "Reset" affordance).
pub fn is_note_appearance_overridden(appearance: &NoteAppearance) -> bool {
    appearance.editor_font != EditorFontPref::Default
        || appearance.text_width != TextWidthPref::Default
}

/// The appearance actually in effect, resolved across app → workspace → note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectiveAppearance {
    pub editor_font: EditorFont,
    pub accent_color: AccentColor,
    pub text_width: TextWidth,
}

impl Default for EffectiveAppearance {
    fn default() -> Self {
        Self {
            editor_font: DEFAULT_SETTINGS.editor_font,
            accent_color: DEFAULT_SETTINGS.accent_color,
            text_width: DEFAULT_SETTINGS.text_width,
        }
    }
}

/// Resolve the appearance actually in effect across app → workspace → note. A note override wins
/// over a workspace override, which wins over the app value; `'default'` at any layer inherits
/// outward. Accent has no note layer (it's app/workspace only), so it resolves across the outer two.
pub fn effective_appearance(
    app: &Settings,
    workspace: &WorkspaceSettings,
    note: Option<&NoteAppearance>,
) -> EffectiveAppearance {
    let note = note.copied().unwrap_or(DEFAULT_NOTE_APPEARANCE);
    EffectiveAppearance {
        editor_font: note
            .editor_font
            .resolve(workspace.editor_font.resolve(app.editor_font)),
        accent_color: workspace.accent_color.resolve(app.accent_color),
        text_width: note
            .text_width
            .resolve(workspace.text_width.resolve(app.text_width)),
    }
}

/// Whether plain text files open as literal text or as Markdown, workspace override first.
pub fn effective_text_file_mode(app: &Settings, workspace: &WorkspaceSettings) -> TextFileMode {
    workspace.text_file_mode.resolve(app.text_file_mode)
}

// ---------------------------------------------------------------------------------------------
// Storage keys (the app layer owns the actual storage; these keep the original names/namespaces)
// ---------------------------------------------------------------------------------------------

/// App-wide settings key.
pub const SETTINGS_KEY: &str = "gravity-notes:settings";

/// Per-workspace overrides key; namespaced like the other per-workspace layout keys.
pub fn workspace_settings_key(workspace_id: &str) -> String {
    format!("gravity-notes:{workspace_id}:settings")
}

/// Per-workspace new-file defaults key.
pub fn new_file_settings_key(workspace_id: &str) -> String {
    format!("gravity-notes:{workspace_id}:new-files")
}

/// Suffix of the retired per-note appearance keys.
pub const LEGACY_NOTE_KEY_SUFFIX: &str = ":appearance";

/// Prefix of the retired per-note appearance keys (`gravity-notes:<wsId>:note:<noteId>:appearance`).
pub fn legacy_note_key_prefix(workspace_id: &str) -> String {
    format!("gravity-notes:{workspace_id}:note:")
}

/// The per-note appearance override used to live in localStorage under
/// `gravity-notes:<wsId>:note:<noteId>:appearance`, which silently stranded the override whenever a
/// rename/move changed the note's id (the id IS its rel-path). It now lives in the metadata sidecar;
/// the app folds any leftover keys in once per workspace, then clears them.
///
/// Returns `id → storage key` for every key belonging to this workspace (callers enumerate their
/// storage). Keys that don't match, and keys with an empty id, are skipped.
pub fn legacy_note_appearance_keys<'a>(
    workspace_id: &str,
    keys: impl IntoIterator<Item = &'a str>,
) -> BTreeMap<String, String> {
    let prefix = legacy_note_key_prefix(workspace_id);
    let mut by_id = BTreeMap::new();
    for key in keys {
        if !key.starts_with(&prefix) || !key.ends_with(LEGACY_NOTE_KEY_SUFFIX) {
            continue;
        }
        let id = &key[prefix.len()..key.len() - LEGACY_NOTE_KEY_SUFFIX.len()];
        if !id.is_empty() {
            by_id.insert(id.to_string(), key.to_string());
        }
    }
    by_id
}

/// What a legacy-migration read pass found for one workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegacyNoteAppearances {
    /// id → migratable override (well-formed, non-empty).
    pub overrides: BTreeMap<String, NoteAppearanceOverride>,
    /// EVERY legacy key found — including corrupt/empty ones — for the post-adoption clear pass.
    pub keys: Vec<String>,
}

/// Read every legacy per-note override left for this workspace, in sidecar (override) form.
///
/// `entries` is `(storage key, stored JSON text)` for the keys the app enumerated. A corrupt value
/// contributes no override but its key is still listed so the app can clear it after adoption.
pub fn read_legacy_note_appearances<'a>(
    workspace_id: &str,
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> LegacyNoteAppearances {
    let prefix = legacy_note_key_prefix(workspace_id);
    let mut legacy = LegacyNoteAppearances::default();
    for (key, stored) in entries {
        if !key.starts_with(&prefix) || !key.ends_with(LEGACY_NOTE_KEY_SUFFIX) {
            continue;
        }
        let id = &key[prefix.len()..key.len() - LEGACY_NOTE_KEY_SUFFIX.len()];
        if id.is_empty() {
            continue;
        }
        legacy.keys.push(key.to_string());
        // Validate through the same lens as a live read (`note_appearance_of`), so the migration
        // and the sidecar reader can never disagree about which fields/values count.
        let Ok(value) = serde_json::from_str::<Value>(stored) else {
            continue; // Corrupt value — nothing to migrate.
        };
        let raw = NoteAppearanceOverride {
            editor_font: value
                .get("editorFont")
                .and_then(Value::as_str)
                .map(str::to_string),
            text_width: value
                .get("textWidth")
                .and_then(Value::as_str)
                .map(str::to_string),
        };
        let over = note_appearance_to_override(&note_appearance_of(Some(&raw)));
        if !over.is_empty() {
            legacy.overrides.insert(id.to_string(), over);
        }
    }
    legacy
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// A boolean stored field, tolerating absent / non-boolean values (TS `bool`).
fn bool_stored(object: Option<&Map<String, Value>>, key: &str, fallback: bool) -> bool {
    object
        .and_then(|object| object.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fixture from `useSettings.test.tsx`.
    fn app() -> Settings {
        Settings {
            show_note_icons: false,
            show_editor_toolbar: false,
            spellcheck: false,
            editor_font: EditorFont::Serif,
            accent_color: AccentColor::Blue,
            text_width: TextWidth::Wide,
            text_file_mode: TextFileMode::Text,
        }
    }

    // ---- defaults & value enums -----------------------------------------------------------

    #[test]
    fn defaults_app_settings() {
        let expected = Settings {
            show_note_icons: false,
            show_editor_toolbar: false,
            spellcheck: false,
            editor_font: EditorFont::Sans,
            accent_color: AccentColor::Amber,
            text_width: TextWidth::Normal,
            text_file_mode: TextFileMode::Text,
        };
        assert_eq!(DEFAULT_SETTINGS, expected);
        assert_eq!(Settings::default(), expected);
    }

    #[test]
    fn defaults_workspace_and_note_inherit() {
        assert_eq!(WorkspaceSettings::default(), DEFAULT_WORKSPACE_SETTINGS);
        assert!(DEFAULT_WORKSPACE_SETTINGS.editor_font.is_default());
        assert!(DEFAULT_WORKSPACE_SETTINGS.accent_color.is_default());
        assert!(DEFAULT_WORKSPACE_SETTINGS.text_width.is_default());
        assert!(DEFAULT_WORKSPACE_SETTINGS.text_file_mode.is_default());
        assert_eq!(NoteAppearance::default(), DEFAULT_NOTE_APPEARANCE);
        assert!(!is_note_appearance_overridden(&NoteAppearance::default()));
    }

    #[test]
    fn value_enum_string_forms_match_the_ts_unions() {
        let fonts: Vec<_> = EditorFont::ALL.iter().map(|value| value.as_str()).collect();
        assert_eq!(fonts, vec!["sans", "serif", "mono"]);
        let accents: Vec<_> = AccentColor::ALL
            .iter()
            .map(|value| value.as_str())
            .collect();
        assert_eq!(accents, vec!["amber", "blue", "gray"]);
        let widths: Vec<_> = TextWidth::ALL.iter().map(|value| value.as_str()).collect();
        assert_eq!(widths, vec!["narrow", "normal", "wide", "unlimited"]);
        let modes: Vec<_> = TextFileMode::ALL
            .iter()
            .map(|value| value.as_str())
            .collect();
        assert_eq!(modes, vec!["text", "markdown"]);
        assert_eq!(EditorFont::parse("serif"), Some(EditorFont::Serif));
        assert_eq!(EditorFont::parse("comic"), None);
        assert_eq!(
            EditorFontPref::parse("default"),
            Some(EditorFontPref::Default)
        );
        assert_eq!(TextWidthPref::parse("gigantic"), None);
    }

    // ---- tolerant loading -----------------------------------------------------------------

    #[test]
    fn settings_load_tolerates_absent_or_malformed_storage() {
        for stored in [
            None,
            Some(""),
            Some("{}"),
            Some("null"),
            Some("[]"),
            Some("\"text\""),
            Some("42"),
            Some("{invalid"),
        ] {
            assert_eq!(
                Settings::from_stored(stored),
                DEFAULT_SETTINGS,
                "stored: {stored:?}"
            );
        }
    }

    #[test]
    fn settings_load_keeps_valid_fields_and_ignores_unknown_keys() {
        let stored = r#"{"showNoteIcons":true,"spellcheck":true,"editorFont":"mono",
            "textWidth":"unlimited","accentColor":"gray","textFileMode":"markdown",
            "unknownKey":123,"fontSize":15}"#;
        let settings = Settings::from_stored(Some(stored));
        assert!(settings.show_note_icons);
        assert!(settings.spellcheck);
        assert!(!settings.show_editor_toolbar);
        assert_eq!(settings.editor_font, EditorFont::Mono);
        assert_eq!(settings.text_width, TextWidth::Unlimited);
        assert_eq!(settings.accent_color, AccentColor::Gray);
        assert_eq!(settings.text_file_mode, TextFileMode::Markdown);
    }

    #[test]
    fn settings_load_degrades_unknown_and_mistyped_values() {
        let stored = r#"{"textWidth":"gigantic","editorFont":"comic","accentColor":"pink",
            "textFileMode":"md","showNoteIcons":"yes","spellcheck":1,"showEditorToolbar":null}"#;
        let settings = Settings::from_stored(Some(stored));
        assert_eq!(settings.text_width, TextWidth::Normal);
        assert_eq!(settings.editor_font, EditorFont::Sans);
        assert_eq!(settings.accent_color, AccentColor::Amber);
        assert_eq!(settings.text_file_mode, TextFileMode::Text);
        assert!(!settings.show_note_icons);
        assert!(!settings.spellcheck);
        assert!(!settings.show_editor_toolbar);
    }

    #[test]
    fn settings_load_is_tolerant_through_plain_serde_too() {
        // The app may use serde_json directly; the same degradation must apply.
        let settings: Settings =
            serde_json::from_str(r#"{"editorFont":"comic","textWidth":"gigantic"}"#).unwrap();
        assert_eq!(settings, DEFAULT_SETTINGS);
        let settings: Settings = serde_json::from_str("null").unwrap();
        assert_eq!(settings, DEFAULT_SETTINGS);
    }

    #[test]
    fn workspace_overrides_default_every_field_and_tolerate_junk() {
        for stored in [
            None,
            Some(""),
            Some("{}"),
            Some("null"),
            Some("[]"),
            Some("{invalid"),
        ] {
            assert_eq!(
                WorkspaceSettings::from_stored(stored),
                DEFAULT_WORKSPACE_SETTINGS,
                "stored: {stored:?}"
            );
        }
        let workspace = WorkspaceSettings::from_stored(Some(
            r#"{"editorFont":"serif","accentColor":"gray","textWidth":"wide","textFileMode":"markdown"}"#,
        ));
        assert_eq!(workspace.editor_font, EditorFontPref::Serif);
        assert_eq!(workspace.accent_color, AccentColorPref::Gray);
        assert_eq!(workspace.text_width, TextWidthPref::Wide);
        assert_eq!(workspace.text_file_mode, TextFileModePref::Markdown);

        let invalid = WorkspaceSettings::from_stored(Some(
            r#"{"editorFont":"comic","accentColor":"pink","textWidth":"gigantic","textFileMode":"invalid"}"#,
        ));
        assert_eq!(invalid, DEFAULT_WORKSPACE_SETTINGS);
    }

    // ---- text file mode resolution --------------------------------------------------------

    #[test]
    fn text_file_mode_opens_text_files_as_plain_text_until_opted_in() {
        let app = Settings::default();
        let workspace = WorkspaceSettings::default();
        assert_eq!(
            effective_text_file_mode(&app, &workspace),
            TextFileMode::Text
        );

        let mut app = app;
        app.text_file_mode = TextFileMode::Markdown;
        assert_eq!(
            effective_text_file_mode(&app, &workspace),
            TextFileMode::Markdown
        );

        let mut workspace = workspace;
        workspace.text_file_mode = TextFileModePref::Text;
        assert_eq!(
            effective_text_file_mode(&app, &workspace),
            TextFileMode::Text
        );

        workspace.text_file_mode = TextFileModePref::Default;
        assert_eq!(
            effective_text_file_mode(&app, &workspace),
            TextFileMode::Markdown
        );
    }

    #[test]
    fn text_file_mode_validates_stored_modes_and_survives_merges() {
        // `'invalid'` degrades: app → text, workspace → default (inherit).
        let app = Settings::from_stored(Some(r#"{"textFileMode":"invalid"}"#));
        let workspace = WorkspaceSettings::from_stored(Some(r#"{"textFileMode":"invalid"}"#));
        assert_eq!(app.text_file_mode, TextFileMode::Text);
        assert_eq!(workspace.text_file_mode, TextFileModePref::Default);

        // A set merges into the freshest STORED object: the stored markdown mode survives.
        let stored = Some(r#"{"textFileMode":"markdown"}"#);
        let merged = update_settings(stored, |settings| settings.show_note_icons = true);
        assert!(merged.show_note_icons);
        assert_eq!(merged.text_file_mode, TextFileMode::Markdown);

        // Reopening re-reads what was written.
        let reopened = Settings::from_stored(Some(&merged.to_stored()));
        assert_eq!(reopened.text_file_mode, TextFileMode::Markdown);
    }

    // ---- persistence / merge semantics ----------------------------------------------------

    #[test]
    fn update_settings_merges_into_the_freshest_stored_object() {
        // Another window persisted an accent change after this window mounted; the set must not
        // clobber it back to this window's stale in-memory value.
        let stored = Some(r#"{"accentColor":"blue"}"#);
        let merged = update_settings(stored, |settings| settings.show_note_icons = true);
        assert!(merged.show_note_icons);
        assert_eq!(merged.accent_color, AccentColor::Blue);

        let persisted: Value = serde_json::from_str(&merged.to_stored()).unwrap();
        assert_eq!(persisted["showNoteIcons"], Value::Bool(true));
        assert_eq!(persisted["accentColor"], Value::String("blue".into()));
    }

    #[test]
    fn update_settings_persists_a_changed_appearance_setting() {
        let settings = update_settings(None, |settings| settings.text_width = TextWidth::Unlimited);
        let stored: Value = serde_json::from_str(&settings.to_stored()).unwrap();
        assert_eq!(stored["textWidth"], "unlimited");
        assert_eq!(Settings::from_stored(Some(&settings.to_stored())), settings);
    }

    #[test]
    fn update_workspace_settings_merges_into_stored_overrides() {
        let stored = Some(r#"{"textWidth":"wide"}"#);
        let merged = update_workspace_settings(stored, |settings| {
            settings.text_file_mode = TextFileModePref::Text
        });
        assert_eq!(merged.text_width, TextWidthPref::Wide);
        assert_eq!(merged.text_file_mode, TextFileModePref::Text);
        let stored: Value = serde_json::from_str(&merged.to_stored()).unwrap();
        assert_eq!(stored["textWidth"], "wide");
        assert_eq!(stored["textFileMode"], "text");
    }

    #[test]
    fn stored_json_uses_the_ts_field_names_and_value_strings() {
        let stored: Value = serde_json::from_str(&DEFAULT_SETTINGS.to_stored()).unwrap();
        let object = stored.as_object().unwrap();
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut expected = vec![
            "accentColor",
            "editorFont",
            "showEditorToolbar",
            "showNoteIcons",
            "spellcheck",
            "textFileMode",
            "textWidth",
        ];
        expected.sort_unstable();
        assert_eq!(keys, expected);
        assert_eq!(stored["editorFont"], "sans");
        assert_eq!(stored["accentColor"], "amber");
        assert_eq!(stored["textWidth"], "normal");
        assert_eq!(stored["textFileMode"], "text");

        let workspace: Value =
            serde_json::from_str(&DEFAULT_WORKSPACE_SETTINGS.to_stored()).unwrap();
        assert_eq!(workspace["editorFont"], "default");
        assert_eq!(workspace["accentColor"], "default");
        assert_eq!(workspace["textWidth"], "default");
        assert_eq!(workspace["textFileMode"], "default");
    }

    #[test]
    fn storage_keys_match_the_original_namespaces() {
        assert_eq!(SETTINGS_KEY, "gravity-notes:settings");
        assert_eq!(
            workspace_settings_key("ws-1"),
            "gravity-notes:ws-1:settings"
        );
        assert_eq!(
            new_file_settings_key("ws-1"),
            "gravity-notes:ws-1:new-files"
        );
        assert_eq!(legacy_note_key_prefix("ws-1"), "gravity-notes:ws-1:note:");
        assert_eq!(LEGACY_NOTE_KEY_SUFFIX, ":appearance");
        assert_ne!(new_file_settings_key("one"), new_file_settings_key("two"));
    }

    // ---- effective appearance -------------------------------------------------------------

    #[test]
    fn effective_appearance_inherits_the_app_value() {
        assert_eq!(
            effective_appearance(&app(), &DEFAULT_WORKSPACE_SETTINGS, None),
            EffectiveAppearance {
                editor_font: EditorFont::Serif,
                accent_color: AccentColor::Blue,
                text_width: TextWidth::Wide,
            }
        );
    }

    #[test]
    fn workspace_override_beats_the_app_value_field_by_field() {
        let workspace = WorkspaceSettings {
            editor_font: EditorFontPref::Mono,
            accent_color: AccentColorPref::Default,
            text_width: TextWidthPref::Narrow,
            text_file_mode: TextFileModePref::Default,
        };
        let effective = effective_appearance(&app(), &workspace, None);
        assert_eq!(effective.editor_font, EditorFont::Mono);
        assert_eq!(effective.accent_color, AccentColor::Blue); // app inherited
        assert_eq!(effective.text_width, TextWidth::Narrow);
    }

    #[test]
    fn note_override_beats_both_and_accent_has_no_note_layer() {
        let workspace = WorkspaceSettings {
            editor_font: EditorFontPref::Mono,
            accent_color: AccentColorPref::Gray,
            text_width: TextWidthPref::Narrow,
            text_file_mode: TextFileModePref::Default,
        };
        let note = NoteAppearance {
            editor_font: EditorFontPref::Sans,
            text_width: TextWidthPref::Default,
        };
        let effective = effective_appearance(&app(), &workspace, Some(&note));
        assert_eq!(effective.editor_font, EditorFont::Sans); // note wins
        assert_eq!(effective.accent_color, AccentColor::Gray); // workspace wins (never per-note)
        assert_eq!(effective.text_width, TextWidth::Narrow); // note default → workspace
    }

    #[test]
    fn effective_appearance_defaults_the_note_layer_to_all_inherit() {
        assert_eq!(
            effective_appearance(&app(), &DEFAULT_WORKSPACE_SETTINGS, None),
            effective_appearance(
                &app(),
                &DEFAULT_WORKSPACE_SETTINGS,
                Some(&DEFAULT_NOTE_APPEARANCE)
            )
        );
    }

    // ---- note appearance helpers ----------------------------------------------------------

    #[test]
    fn note_appearance_absent_override_is_all_inherit_and_not_overridden() {
        assert_eq!(note_appearance_of(None), DEFAULT_NOTE_APPEARANCE);
        assert!(!is_note_appearance_overridden(&note_appearance_of(None)));
    }

    #[test]
    fn note_appearance_resolves_sidecar_values_and_flags_them() {
        let over = NoteAppearanceOverride {
            editor_font: Some("serif".into()),
            text_width: Some("wide".into()),
        };
        let appearance = note_appearance_of(Some(&over));
        assert_eq!(appearance.editor_font, EditorFontPref::Serif);
        assert_eq!(appearance.text_width, TextWidthPref::Wide);
        assert!(is_note_appearance_overridden(&appearance));
    }

    #[test]
    fn note_appearance_degrades_unknown_sidecar_values_to_inherit() {
        let over = NoteAppearanceOverride {
            editor_font: Some("comic-sans".into()),
            text_width: Some("gigantic".into()),
        };
        assert_eq!(note_appearance_of(Some(&over)), DEFAULT_NOTE_APPEARANCE);
    }

    #[test]
    fn note_appearance_round_trips_through_the_override_form() {
        let over = note_appearance_to_override(&NoteAppearance {
            editor_font: EditorFontPref::Mono,
            text_width: TextWidthPref::Default,
        });
        assert_eq!(over.editor_font.as_deref(), Some("mono"));
        assert_eq!(over.text_width, None);
        assert_eq!(
            note_appearance_to_override(&DEFAULT_NOTE_APPEARANCE),
            NoteAppearanceOverride::default()
        );
        let full = NoteAppearance {
            editor_font: EditorFontPref::Serif,
            text_width: TextWidthPref::Narrow,
        };
        assert_eq!(
            note_appearance_of(Some(&note_appearance_to_override(&full))),
            full
        );
    }

    #[test]
    fn note_appearance_override_serialises_only_overridden_fields() {
        let over = note_appearance_to_override(&NoteAppearance {
            editor_font: EditorFontPref::Serif,
            text_width: TextWidthPref::Default,
        });
        let json = serde_json::to_value(&over).unwrap();
        assert_eq!(json, serde_json::json!({"editorFont": "serif"}));
    }

    // ---- legacy per-note appearance migration ---------------------------------------------

    fn legacy_key(workspace_id: &str, id: &str) -> String {
        legacy_note_key_prefix(workspace_id) + id + LEGACY_NOTE_KEY_SUFFIX
    }

    #[test]
    fn legacy_reads_overrides_skips_defaults_corrupt_values_but_lists_every_key() {
        let plan = legacy_key("ws-1", "Work/Plan.md");
        let idle = legacy_key("ws-1", "Idle.md");
        let broken = legacy_key("ws-1", "Broken.md");
        let other_workspace = legacy_key("ws-2", "Other.md");
        let entries = [
            (
                plan.as_str(),
                r#"{"editorFont":"serif","accentColor":"default","textWidth":"default"}"#,
            ),
            (
                idle.as_str(),
                r#"{"editorFont":"default","accentColor":"default","textWidth":"default"}"#,
            ),
            (broken.as_str(), "not json{"),
            (other_workspace.as_str(), "{}"),
        ];
        let legacy = read_legacy_note_appearances("ws-1", entries);
        let mut overrides: Vec<(&String, &NoteAppearanceOverride)> =
            legacy.overrides.iter().collect();
        overrides.truncate(1);
        assert_eq!(legacy.overrides.len(), 1);
        let (id, over) = overrides[0];
        assert_eq!(id, "Work/Plan.md");
        assert_eq!(over.editor_font.as_deref(), Some("serif"));
        assert_eq!(over.text_width, None);
        // All-default and corrupt entries carry nothing to migrate, but their keys still get cleared.
        let mut keys = legacy.keys.clone();
        keys.sort();
        let mut expected = vec![plan, idle, broken];
        expected.sort();
        assert_eq!(keys, expected);
    }

    #[test]
    fn legacy_handles_a_note_title_containing_the_key_separator() {
        let key = legacy_key("ws-1", "Meeting: notes.md");
        let legacy =
            read_legacy_note_appearances("ws-1", [(key.as_str(), r#"{"textWidth":"wide"}"#)]);
        let over = legacy.overrides.get("Meeting: notes.md").unwrap();
        assert_eq!(over.text_width.as_deref(), Some("wide"));
        assert_eq!(legacy.keys, vec![key]);
    }

    #[test]
    fn legacy_clear_pass_lists_exactly_this_workspaces_keys() {
        let a = legacy_key("ws-1", "A.md");
        let b = legacy_key("ws-1", "B.md");
        let other = legacy_key("ws-2", "C.md");
        let settings = SETTINGS_KEY.to_string();
        let prefix_only = legacy_note_key_prefix("ws-1");
        let entries = [
            (a.as_str(), r#"{"editorFont":"mono"}"#),
            (b.as_str(), "junk"),
            (other.as_str(), "{}"),
            (settings.as_str(), "{}"),
            (prefix_only.as_str(), "{}"),
        ];
        let legacy = read_legacy_note_appearances("ws-1", entries);
        // Removing exactly `keys` leaves every other key untouched.
        assert_eq!(legacy.keys, vec![a, b]);
        assert_eq!(legacy.overrides.len(), 1);
    }

    #[test]
    fn legacy_key_scan_ignores_empty_ids_and_foreign_workspaces() {
        let empty = legacy_key("ws-1", "");
        let real = legacy_key("ws-1", "Note.md");
        let foreign = legacy_key("ws-2", "Note.md");
        let other_suffix = "gravity-notes:ws-1:note:Note.md:icon";
        let found = legacy_note_appearance_keys(
            "ws-1",
            [
                empty.as_str(),
                real.as_str(),
                foreign.as_str(),
                other_suffix,
            ],
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found.get("Note.md"), Some(&real));
    }
}

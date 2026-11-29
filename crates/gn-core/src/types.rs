//! Shared data types — the Rust mirror of `src/storage/types.ts`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Epoch milliseconds, as the original app records mtimes and stamps.
pub type Timestamp = i64;

/// A visible file that the app cannot edit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherFile {
    /// POSIX-relative path. Display-only: never passed to note editing or persistence.
    pub id: String,
    /// Full filename, including its extension (if any).
    pub name: String,
}

/// Lightweight descriptor for the notes list (no body loaded).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteMeta {
    /// Stable identifier: POSIX-relative path for a file-backed store (`Ideas.md`).
    pub id: String,
    /// Filename without `.md` for Markdown; full filename for plain text.
    pub title: String,
    /// Last-modified time in epoch milliseconds, when the backend can provide it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<Timestamp>,
    /// Short plain-text snippet of the body, for the list preview (Apple-Notes style).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

/// A full editable file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    #[serde(flatten)]
    pub meta: NoteMeta,
    pub content: String,
}

/// A trashed note for the trash view: the backend's trash-location meta (`list_trash()`) enriched
/// with the original folder + deletion time from the [`NotesMetadata::trashed`] registry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrashedNote {
    pub meta: NoteMeta,
    /// Original folder the note was deleted from (`""` = root).
    pub original_path: String,
    /// Deletion time (epoch ms).
    pub trashed_at: Timestamp,
}

/// Descriptor for one stored media attachment (for the management view).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachmentMeta {
    /// Stable `Attachments/<name>` reference — the string a note's Markdown carries as the img src.
    pub ref_: String,
    /// File name leaf (e.g. `photo.png`).
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// Last-modified epoch ms, when the backend can provide it.
    pub updated_at: Option<Timestamp>,
}

/// How the note list is ordered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortMode {
    #[default]
    Updated,
    Title,
    TitleDesc,
    Created,
}

impl SortMode {
    pub const ALL: [SortMode; 4] = [
        SortMode::Updated,
        SortMode::Title,
        SortMode::TitleDesc,
        SortMode::Created,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SortMode::Updated => "updated",
            SortMode::Title => "title",
            SortMode::TitleDesc => "title-desc",
            SortMode::Created => "created",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == s)
    }

    /// The label the sort control shows.
    pub fn label(self) -> &'static str {
        match self {
            SortMode::Updated => "Updated",
            SortMode::Title => "Title",
            SortMode::TitleDesc => "Title (Z–A)",
            SortMode::Created => "Created",
        }
    }
}

/// Per-note appearance override stored in the sidecar. Only overridden fields are present (an
/// absent field inherits the workspace/app value).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteAppearanceOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor_font: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_width: Option<String>,
}

impl NoteAppearanceOverride {
    pub fn is_empty(&self) -> bool {
        self.editor_font.is_none() && self.text_width.is_none()
    }
}

/// Registry entry for one trashed note: what the backend can't infer about a `.trash/` file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashEntry {
    /// Trash-location id (`.trash/<leaf>.md`) — the handle passed to `restore`/`purge`.
    pub id: String,
    /// Display title at deletion time (the original leaf, sans `.md`).
    #[serde(default)]
    pub title: String,
    /// Original folder the note was deleted from (`""` = root), where `restore` sends it back.
    #[serde(default)]
    pub original_path: String,
    /// Deletion time (epoch ms).
    #[serde(default)]
    pub trashed_at: Timestamp,
    /// The note's original creation stamp, preserved so a restore can reinstate it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Timestamp>,
    /// The note's icon (component name or emoji), preserved so a restore can reinstate it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The note's appearance override, preserved so a restore can reinstate it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<NoteAppearanceOverride>,
}

/// Per-folder notes metadata, persisted alongside the notes (not in any note body).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesMetadata {
    /// Schema version for forward-compatibility.
    pub version: u32,
    /// Active sort mode.
    pub sort: SortMode,
    /// Pinned note ids. Treated as a membership set; array order is not significant.
    pub pinned: Vec<String>,
    /// Note id → creation time (epoch ms), stamped on create.
    pub created: BTreeMap<String, Timestamp>,
    /// Note id → icon: a Gravity component name (e.g. `"Star"`) or a literal emoji character.
    pub icons: BTreeMap<String, String>,
    /// Note id → per-note appearance override. Absent id = fully inherited appearance.
    pub appearances: BTreeMap<String, NoteAppearanceOverride>,
    /// The single open / last-open note id, or `null` when none is open.
    pub active: Option<String>,
    /// Trashed-note registry: original folder + deletion time per trashed note.
    pub trashed: Vec<TrashEntry>,
}

impl Default for NotesMetadata {
    fn default() -> Self {
        Self {
            version: 1,
            sort: SortMode::Updated,
            pinned: Vec::new(),
            created: BTreeMap::new(),
            icons: BTreeMap::new(),
            appearances: BTreeMap::new(),
            active: None,
            trashed: Vec::new(),
        }
    }
}

/// The three list-shaped reads a workspace renders, collected in one backend pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoreSnapshot {
    pub notes: Vec<NoteMeta>,
    pub folders: Vec<String>,
    pub files: Vec<OtherFile>,
}

/// Options for creating a note.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoteCreateOptions {
    pub require_existing_folder: bool,
}

/// Binary bytes for an attachment being written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttachmentData {
    pub name: String,
    pub bytes: Vec<u8>,
}

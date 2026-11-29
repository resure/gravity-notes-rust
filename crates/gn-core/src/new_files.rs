//! Per-workspace "new note" defaults — the Rust port of `src/newFiles.ts`.
//!
//! `folder: null` means "current folder" (the list's selected folder / the open note's folder),
//! `folder: ''` means the workspace root, and any other value is an existing subfolder path. Only
//! folder paths that are already canonical AND visible to the note walk are accepted, so a stored
//! preference can never point new notes into `.trash/`, `Attachments/`, `node_modules/` or outside
//! the workspace.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::note_text::{ATTACHMENTS_DIR, SKIP_DIR_NAMES, sanitize_dir};

/// Where new notes go by default for one workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewFileSettings {
    /// `None` = current folder, `Some("")` = workspace root, `Some(path)` = an existing folder.
    pub folder: Option<String>,
}

/// Defaults to "current folder".
pub const DEFAULT_NEW_FILE_SETTINGS: NewFileSettings = NewFileSettings { folder: None };

/// Where a new note is created, resolved from the persisted preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewFileDestination<'a> {
    /// `folder: null` — the folder currently selected in the list / the open note's folder.
    CurrentFolder,
    /// `folder: ''` — the workspace root.
    WorkspaceRoot,
    /// An existing subfolder path (validated by [`is_valid_new_file_folder`]).
    Folder(&'a str),
}

impl NewFileSettings {
    /// The destination kind the UI renders ("Current folder" / "Workspace root" / a folder name).
    pub fn destination(&self) -> NewFileDestination<'_> {
        match self.folder.as_deref() {
            None => NewFileDestination::CurrentFolder,
            Some("") => NewFileDestination::WorkspaceRoot,
            Some(path) => NewFileDestination::Folder(path),
        }
    }
}

impl Default for NewFileSettings {
    fn default() -> Self {
        DEFAULT_NEW_FILE_SETTINGS
    }
}

/// Whether a folder path is a usable destination: already canonical (the sanitizers would not
/// rewrite it) and not a segment the note/folder walk hides.
pub fn is_valid_new_file_folder(folder: &str) -> bool {
    if sanitize_dir(folder) != folder {
        return false;
    }
    let segments: Vec<&str> = folder.split('/').collect();
    let first_is_attachments = segments[0].to_lowercase() == ATTACHMENTS_DIR.to_lowercase();
    !first_is_attachments
        && !segments.iter().any(|segment| {
            segment.starts_with('.') || SKIP_DIR_NAMES.contains(&segment.to_lowercase().as_str())
        })
}

/// Tolerant parse of an already-decoded JSON value (mirrors TS `parseNewFileSettings`).
/// Non-objects and invalid folders degrade to [`DEFAULT_NEW_FILE_SETTINGS`].
pub fn parse_new_file_settings(value: &Value) -> NewFileSettings {
    let Value::Object(object) = value else {
        return DEFAULT_NEW_FILE_SETTINGS;
    };
    let folder = object
        .get("folder")
        .and_then(Value::as_str)
        .filter(|folder| is_valid_new_file_folder(folder))
        .map(str::to_string);
    NewFileSettings { folder }
}

impl NewFileSettings {
    /// Tolerant parse of the raw stored text; absent / malformed JSON → [`DEFAULT_NEW_FILE_SETTINGS`].
    pub fn from_stored(stored: Option<&str>) -> Self {
        stored
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .map(|value| parse_new_file_settings(&value))
            .unwrap_or(DEFAULT_NEW_FILE_SETTINGS)
    }

    /// Serialise back to the storage shape: `{"folder": null}` or `{"folder": "Work/Ideas"}`.
    pub fn to_stored(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{\"folder\":null}".to_string())
    }

    /// Set the folder preference, tolerating removed legacy fields in the stored object.
    pub fn with_folder(self, folder: Option<String>) -> Self {
        Self { folder }
    }
}

impl<'de> Deserialize<'de> for NewFileSettings {
    /// Tolerant like the TS loader: anything that isn't `{folder?: string}` becomes the default.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        Ok(parse_new_file_settings(&value))
    }
}

/// The pure core of the new-file-settings setter: merge a change into the freshest stored object.
pub fn update_new_file_settings(
    stored: Option<&str>,
    update: impl FnOnce(&mut NewFileSettings),
) -> NewFileSettings {
    let mut settings = NewFileSettings::from_stored(stored);
    update(&mut settings);
    settings
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn uses_the_current_folder_by_default_and_tolerates_invalid_settings() {
        for raw in [Value::Null, json!([]), json!("text"), json!(42)] {
            assert_eq!(parse_new_file_settings(&raw), DEFAULT_NEW_FILE_SETTINGS);
        }
        assert_eq!(DEFAULT_NEW_FILE_SETTINGS.folder, None);
        assert_eq!(
            DEFAULT_NEW_FILE_SETTINGS.destination(),
            NewFileDestination::CurrentFolder
        );
    }

    #[test]
    fn preserves_configured_destinations_and_ignores_removed_filename_settings() {
        for folder in ["", "Work/Ideas"] {
            let parsed = parse_new_file_settings(&json!({
                "folder": folder,
                "extension": ".txt",
                "nameFormat": "date-name",
                "defaultName": "Idea",
            }));
            assert_eq!(
                parsed,
                NewFileSettings {
                    folder: Some(folder.to_string())
                }
            );
        }
        // Overrides round-trip through storage.
        for folder in [None, Some(String::new()), Some("Work/Ideas".to_string())] {
            let settings = NewFileSettings { folder };
            assert_eq!(
                NewFileSettings::from_stored(Some(&settings.to_stored())),
                settings
            );
        }
    }

    #[test]
    fn rejects_hidden_reserved_traversing_and_rewritten_folders() {
        for folder in [
            ".git",
            "Work/.hidden",
            "../Outside",
            "/Absolute",
            "Work/../Other",
            "Work//Ideas",
            " Work ",
            "Attachments",
            "attachments/Inbox",
            "ATTACHMENTS",
            "Work/node_modules",
            "Work/NODE_MODULES/Sub",
            "Q1?",
            "Work/Q1?",
            "Work\\Ideas",
        ] {
            assert_eq!(
                parse_new_file_settings(&json!({"folder": folder})).folder,
                None,
                "folder: {folder:?}"
            );
        }
    }

    #[test]
    fn preserves_an_existing_nested_media_named_folder_after_reopening() {
        for folder in ["Work/Attachments", "Work/attachments/Ideas"] {
            let loaded = parse_new_file_settings(&json!({"folder": folder}));
            assert_eq!(
                loaded,
                NewFileSettings {
                    folder: Some(folder.to_string())
                }
            );
            assert_eq!(
                parse_new_file_settings(&serde_json::from_str(&loaded.to_stored()).unwrap()),
                loaded
            );
        }
    }

    #[test]
    fn destinations_map_null_empty_and_paths_to_the_three_choices() {
        let current = NewFileSettings { folder: None };
        assert_eq!(current.destination(), NewFileDestination::CurrentFolder);
        let root = NewFileSettings {
            folder: Some(String::new()),
        };
        assert_eq!(root.destination(), NewFileDestination::WorkspaceRoot);
        let folder = NewFileSettings {
            folder: Some("Work/Ideas".to_string()),
        };
        assert_eq!(
            folder.destination(),
            NewFileDestination::Folder("Work/Ideas")
        );
    }

    #[test]
    fn stored_loader_tolerates_absent_corrupt_and_invalid_documents() {
        for stored in [
            None,
            Some(""),
            Some("{invalid"),
            Some("null"),
            Some("[]"),
            Some("42"),
        ] {
            assert_eq!(
                NewFileSettings::from_stored(stored),
                DEFAULT_NEW_FILE_SETTINGS,
                "stored: {stored:?}"
            );
        }
        // A JSON document with a non-string folder degrades to the default.
        assert_eq!(
            NewFileSettings::from_stored(Some(r#"{"folder":42}"#)),
            DEFAULT_NEW_FILE_SETTINGS
        );
        assert_eq!(
            NewFileSettings::from_stored(Some(r#"{"folder":".trash"}"#)),
            DEFAULT_NEW_FILE_SETTINGS
        );
        assert_eq!(
            NewFileSettings::from_stored(Some(r#"{"folder":"Inbox"}"#))
                .folder
                .as_deref(),
            Some("Inbox")
        );
    }

    #[test]
    fn update_merges_into_the_freshest_stored_object() {
        // Another window set a folder; this window only clears the (legacy) filename preference —
        // the merge must not clobber the folder back to the stale in-memory value.
        let stored = Some(r#"{"folder":"Work","defaultName":"Ignored"}"#);
        let merged = update_new_file_settings(stored, |settings| {
            settings.folder = Some("Inbox".to_string());
        });
        assert_eq!(merged.folder.as_deref(), Some("Inbox"));
        let persisted: Value = serde_json::from_str(&merged.to_stored()).unwrap();
        assert_eq!(persisted, json!({"folder": "Inbox"}));
    }

    #[test]
    fn stored_json_uses_the_ts_shape_including_null_for_current_folder() {
        let json: Value = serde_json::from_str(&DEFAULT_NEW_FILE_SETTINGS.to_stored()).unwrap();
        assert_eq!(json, json!({"folder": null}));
        let json: Value = serde_json::from_str(
            &NewFileSettings {
                folder: Some("Work".to_string()),
            }
            .to_stored(),
        )
        .unwrap();
        assert_eq!(json, json!({"folder": "Work"}));
        // Plain serde (not the loader) is tolerant too.
        let parsed: NewFileSettings = serde_json::from_str(r#"{"folder":".git"}"#).unwrap();
        assert_eq!(parsed, DEFAULT_NEW_FILE_SETTINGS);
    }
}

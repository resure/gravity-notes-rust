//! Workspace registry + the open-folder store handle.
//!
//! The original keeps its workspace registry in IndexedDB. Natively the registry is a small JSON
//! file in Application Support; a workspace's *id* is the folder path, so re-picking a folder
//! dedupes. Everything about a workspace's contents is behind `gn_core::storage::NoteStore`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use gn_core::storage::NoteStore;

pub type Store = Arc<dyn NoteStore + Send + Sync>;

/// One remembered workspace, most-recently-opened first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEntry {
    pub id: String,
    pub path: String,
    pub label: String,
    #[serde(default)]
    pub last_opened_at: i64,
}

impl WorkspaceEntry {
    pub fn from_path(path: &Path) -> Self {
        let path_string = path.to_string_lossy().into_owned();
        Self {
            id: workspace_id_for_path(&path_string),
            label: folder_name_from_path(&path_string),
            path: path_string,
            last_opened_at: now_ms(),
        }
    }
}

/// A folder path's stable workspace id (trailing separators stripped so re-picks dedupe).
pub fn workspace_id_for_path(path: &str) -> String {
    let normalized = path
        .trim_end_matches(['/', '\\'])
        .to_string();
    let normalized = if normalized.is_empty() {
        path.to_string()
    } else {
        normalized
    };
    format!("tauri:{normalized}")
}

/// Display label for a folder path: its last segment (`/Users/me/Notes` → `Notes`).
pub fn folder_name_from_path(path: &str) -> String {
    path.split(['/', '\\'])
        .filter(|segment| !segment.is_empty())
        .next_back()
        .unwrap_or(path)
        .to_string()
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn registry_path() -> PathBuf {
    crate::prefs::app_support_dir().join("workspaces.json")
}

/// Load the registry, newest first. Corrupt or missing files degrade to an empty registry.
pub fn load_workspaces() -> Vec<WorkspaceEntry> {
    let Ok(text) = std::fs::read_to_string(registry_path()) else {
        return Vec::new();
    };
    let mut entries: Vec<WorkspaceEntry> = serde_json::from_str(&text).unwrap_or_default();
    entries.sort_by(|a, b| b.last_opened_at.cmp(&a.last_opened_at));
    entries
}

pub fn save_workspaces(entries: &[WorkspaceEntry]) {
    let dir = crate::prefs::app_support_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Ok(text) = serde_json::to_string_pretty(entries) else {
        return;
    };
    let tmp = dir.join("workspaces.json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, dir.join("workspaces.json"));
    }
}

/// Upsert `entry` with a fresh `lastOpenedAt`; returns the new registry.
pub fn touch_workspace(entries: &mut Vec<WorkspaceEntry>, mut entry: WorkspaceEntry) {
    entry.last_opened_at = now_ms();
    entries.retain(|existing| existing.id != entry.id);
    entries.insert(0, entry);
    entries.sort_by(|a, b| b.last_opened_at.cmp(&a.last_opened_at));
    save_workspaces(entries);
}

pub fn remove_workspace(entries: &mut Vec<WorkspaceEntry>, id: &str) {
    entries.retain(|entry| entry.id != id);
    save_workspaces(entries);
}

/// Whether a path is a readable directory (the bootstrap probe).
pub fn probe_folder(path: &Path) -> bool {
    path.is_dir() && std::fs::read_dir(path).is_ok()
}

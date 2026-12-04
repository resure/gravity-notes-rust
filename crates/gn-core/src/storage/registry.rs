//! Native workspace registry — the desktop counterpart of the pure parts of
//! `src/storage/workspaceRegistry.ts`.
//!
//! The browser build keeps its registry (and the folder handles) in IndexedDB; the native app has
//! no handles to store, so the same information lives in one JSON file:
//!
//! ```text
//! ~/Library/Application Support/Gravity Notes/workspaces.json
//! ```
//!
//! The file holds every workspace folder the user has opened (with recency), plus the single
//! `lastActive` pointer the app restores on launch. Reads are deliberately tolerant — a missing,
//! corrupt or partially-hand-edited file degrades to an empty registry instead of failing or
//! panicking; the next write replaces it with a well-formed file.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{StoreError, StoreResult};
use crate::types::Timestamp;

/// Application-support subdirectory holding the registry, next to the app's other state.
pub const REGISTRY_DIR_NAME: &str = "Gravity Notes";
/// Registry file name inside that directory.
pub const REGISTRY_FILENAME: &str = "workspaces.json";

/// Which storage backend a workspace uses. The native app only ever creates `tauri-fs` entries;
/// the other variants are carried for compatibility with the browser app's registry vocabulary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StorageBackend {
    /// A folder picked with the browser File System Access API (web build only).
    Filesystem,
    /// A folder on disk driven by the native Rust commands — the desktop app.
    #[default]
    TauriFs,
    /// In-browser / in-app IndexedDB (web build only).
    Indexeddb,
}

impl StorageBackend {
    pub const ALL: [StorageBackend; 3] = [
        StorageBackend::Filesystem,
        StorageBackend::TauriFs,
        StorageBackend::Indexeddb,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            StorageBackend::Filesystem => "filesystem",
            StorageBackend::TauriFs => "tauri-fs",
            StorageBackend::Indexeddb => "indexeddb",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|backend| backend.as_str() == text)
    }
}

/// One known workspace. Mirrors `WorkspaceEntry` from the TS registry, minus the browser-only
/// `handle`/`bookmark` fields.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEntry {
    /// `tauri:<path>` for the native app (see [`workspace_id_for_path`]).
    pub id: String,
    /// Folder path. For the native app this is the absolute path string.
    #[serde(default)]
    pub path: String,
    /// Display label (the folder's leaf name unless the UI supplies its own).
    #[serde(default)]
    pub label: String,
    /// Which backend the workspace was opened through.
    #[serde(default)]
    pub backend: StorageBackend,
    /// Last-opened time (epoch ms); the registry is ordered by this, newest first.
    #[serde(default)]
    pub last_opened_at: Timestamp,
}

impl WorkspaceEntry {
    /// Build a native (`tauri-fs`) entry for a folder path, with the id/label helpers applied.
    /// The recency stamp is "now"; [`WorkspaceRegistry::touch_workspace`] refreshes it on open.
    pub fn from_path(path: impl Into<String>) -> Self {
        let path = path.into();
        Self {
            id: workspace_id_for_path(&path),
            label: folder_name_from_path(&path),
            backend: StorageBackend::TauriFs,
            last_opened_at: now_ms(),
            path,
        }
    }
}

/// A folder path's stable workspace id (trailing separators stripped so re-picks dedupe).
pub fn workspace_id_for_path(path: &str) -> String {
    let normalized = path.trim_end_matches(|character: char| character == '/' || character == '\\');
    // `/` alone normalizes to empty — fall back to the raw path, exactly like the TS `|| path`.
    let normalized = if normalized.is_empty() {
        path
    } else {
        normalized
    };
    format!("tauri:{normalized}")
}

/// Display label for a folder path: its last segment (e.g. `/Users/me/Notes` → `Notes`).
pub fn folder_name_from_path(path: &str) -> String {
    path.split(|character: char| character == '/' || character == '\\')
        .filter(|segment| !segment.is_empty())
        .next_back()
        .unwrap_or(path)
        .to_string()
}

/// Process-monotonic epoch-millisecond clock: wall time, but never moving backwards and never
/// repeating inside one process. Recency ordering therefore stays deterministic even when two
/// touches land in the same millisecond (and across a wall-clock adjustment).
fn now_ms() -> Timestamp {
    static LAST_STAMP: AtomicI64 = AtomicI64::new(0);
    let wall = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0);
    let mut previous = LAST_STAMP.load(Ordering::Relaxed);
    loop {
        let next = wall.max(previous.saturating_add(1));
        match LAST_STAMP.compare_exchange_weak(previous, next, Ordering::Relaxed, Ordering::Relaxed)
        {
            Ok(_) => return next,
            Err(actual) => previous = actual,
        }
    }
}

fn default_version() -> u32 {
    1
}

/// On-disk registry shape. `version` leaves room for a future migration.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistryFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_active: Option<String>,
    #[serde(default)]
    workspaces: Vec<WorkspaceEntry>,
}

impl Default for RegistryFile {
    fn default() -> Self {
        Self {
            version: default_version(),
            last_active: None,
            workspaces: Vec::new(),
        }
    }
}

/// Tolerant parse: unknown/junk entries are skipped; anything unparseable yields an empty registry.
/// A bare JSON array is accepted too (an early native build persisted just the entry list) — it is
/// read as the workspace list with no last-active pointer.
fn parse_registry(raw: &Value) -> RegistryFile {
    let (last_active, items) = match raw {
        Value::Array(items) => (None, Some(items)),
        Value::Object(object) => (
            object
                .get("lastActive")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(ToString::to_string),
            object.get("workspaces").and_then(Value::as_array),
        ),
        _ => return RegistryFile::default(),
    };
    let mut workspaces = Vec::new();
    if let Some(items) = items {
        for item in items {
            let Ok(entry) = serde_json::from_value::<WorkspaceEntry>(item.clone()) else {
                continue; // a hand-edited / partially-written entry is skipped, not fatal
            };
            if entry.id.is_empty() {
                continue;
            }
            workspaces.push(entry);
        }
    }
    RegistryFile {
        version: default_version(),
        last_active,
        workspaces,
    }
}

/// Newest first; duplicate ids collapse to the most recently opened one (a hand-edited file or a
/// pre-atomic-write crash could otherwise leave duplicates).
fn ordered(entries: Vec<WorkspaceEntry>) -> Vec<WorkspaceEntry> {
    let mut entries = entries;
    entries.sort_by(|a, b| b.last_opened_at.cmp(&a.last_opened_at));
    let mut seen = HashSet::new();
    entries.retain(|entry| seen.insert(entry.id.clone()));
    entries
}

/// The native workspace registry persisted as JSON. Construct with an explicit path for tests or
/// alternate profiles; [`WorkspaceRegistry::native`] uses the standard application-support path.
#[derive(Clone, Debug)]
pub struct WorkspaceRegistry {
    path: PathBuf,
}

impl WorkspaceRegistry {
    /// A registry stored at exactly `path` (the file need not exist yet).
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// The registry at `~/Library/Application Support/Gravity Notes/workspaces.json` (via
    /// `dirs::data_dir`, which resolves to Application Support on macOS).
    pub fn native() -> StoreResult<Self> {
        let path = default_registry_path().ok_or_else(|| {
            StoreError::Other("no application data directory is available".to_string())
        })?;
        Ok(Self::new(path))
    }

    /// Absolute path of the JSON file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Tolerant read: missing file, unreadable file, corrupt JSON or junk fields all degrade to an
    /// empty registry. Nothing here can panic.
    fn read_file(&self) -> RegistryFile {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(_) => return RegistryFile::default(),
        };
        let Ok(text) = String::from_utf8(bytes) else {
            return RegistryFile::default();
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(raw) => parse_registry(&raw),
            Err(_) => RegistryFile::default(),
        }
    }

    fn write_file(&self, file: &RegistryFile) -> StoreResult<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(file)?;
        // Atomic replace: write a sibling temp then rename over the target, so a crash mid-write
        // never truncates the registry.
        let mut temporary = self.path.clone().into_os_string();
        temporary.push(".tmp");
        let temporary = PathBuf::from(temporary);
        std::fs::write(&temporary, text.as_bytes())?;
        match std::fs::rename(&temporary, &self.path) {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = std::fs::remove_file(&temporary);
                Err(error.into())
            }
        }
    }

    /// Every known workspace, most recently opened first.
    pub fn load_workspaces(&self) -> StoreResult<Vec<WorkspaceEntry>> {
        Ok(ordered(self.read_file().workspaces))
    }

    /// Replace the workspace list (recency ordering is applied on read, not here).
    pub fn save_workspaces(&self, entries: &[WorkspaceEntry]) -> StoreResult<()> {
        let mut file = self.read_file();
        file.workspaces = entries.to_vec();
        self.write_file(&file)
    }

    /// Upsert a workspace with a fresh `last_opened_at` and point `lastActive` at it. Returns the
    /// entry as persisted (so the caller gets the server-side recency stamp).
    pub fn touch_workspace(&self, mut entry: WorkspaceEntry) -> StoreResult<WorkspaceEntry> {
        let mut file = self.read_file();
        entry.last_opened_at = now_ms();
        // Upsert by id: drop every stale copy (a hand-edited file could hold duplicates), then
        // append the fresh entry. Persisted order is irrelevant — `load_workspaces` sorts by recency.
        file.workspaces.retain(|existing| existing.id != entry.id);
        file.workspaces.push(entry.clone());
        file.last_active = Some(entry.id.clone());
        self.write_file(&file)?;
        Ok(entry)
    }

    /// Forget a workspace (its notes are untouched); clears `lastActive` if it pointed there.
    pub fn remove_workspace(&self, id: &str) -> StoreResult<()> {
        let mut file = self.read_file();
        file.workspaces.retain(|entry| entry.id != id);
        if file.last_active.as_deref() == Some(id) {
            file.last_active = None;
        }
        self.write_file(&file)
    }

    /// The workspace id the main window restores on launch, if any.
    pub fn load_last_active_id(&self) -> StoreResult<Option<String>> {
        Ok(self.read_file().last_active)
    }

    /// Point launch restore at `id` (the entry itself is not validated).
    pub fn save_last_active_id(&self, id: impl Into<String>) -> StoreResult<()> {
        let mut file = self.read_file();
        file.last_active = Some(id.into());
        self.write_file(&file)
    }

    /// Forget which workspace to restore (the registry itself is kept). Used when the remembered
    /// folder is effectively unusable, so the next launch lands on the choice screen.
    pub fn clear_last_active(&self) -> StoreResult<()> {
        let mut file = self.read_file();
        file.last_active = None;
        self.write_file(&file)
    }
}

/// Standard registry path: `<data dir>/Gravity Notes/workspaces.json`
/// (`~/Library/Application Support/...` on macOS).
pub fn default_registry_path() -> Option<PathBuf> {
    dirs::data_dir().map(|data| data.join(REGISTRY_DIR_NAME).join(REGISTRY_FILENAME))
}

// ── Convenience free functions over the native registry ─────────────────────────────────────────
// These mirror the original module's top-level API; they use [`WorkspaceRegistry::native`]'s path.

/// All known workspaces, most recently opened first.
pub fn load_workspaces() -> StoreResult<Vec<WorkspaceEntry>> {
    WorkspaceRegistry::native()?.load_workspaces()
}

/// Upsert a workspace with a fresh recency stamp and point `lastActive` at it.
pub fn touch_workspace(entry: WorkspaceEntry) -> StoreResult<WorkspaceEntry> {
    WorkspaceRegistry::native()?.touch_workspace(entry)
}

/// Forget a workspace; clears `lastActive` when it pointed there.
pub fn remove_workspace(id: &str) -> StoreResult<()> {
    WorkspaceRegistry::native()?.remove_workspace(id)
}

/// The workspace id to restore on launch.
pub fn load_last_active_id() -> StoreResult<Option<String>> {
    WorkspaceRegistry::native()?.load_last_active_id()
}

/// Remember the workspace to restore on launch.
pub fn save_last_active_id(id: impl Into<String>) -> StoreResult<()> {
    WorkspaceRegistry::native()?.save_last_active_id(id)
}

/// Forget the launch pointer but keep the registry.
pub fn clear_last_active() -> StoreResult<()> {
    WorkspaceRegistry::native()?.clear_last_active()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn registry() -> (TempDir, WorkspaceRegistry) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(REGISTRY_DIR_NAME).join(REGISTRY_FILENAME);
        (dir, WorkspaceRegistry::new(path))
    }

    fn entry(id: &str, path: &str) -> WorkspaceEntry {
        WorkspaceEntry {
            id: id.to_string(),
            path: path.to_string(),
            label: folder_name_from_path(path),
            backend: StorageBackend::TauriFs,
            last_opened_at: 0,
        }
    }

    #[test]
    fn workspace_ids_strip_trailing_separators() {
        assert_eq!(
            workspace_id_for_path("/Users/me/Notes"),
            "tauri:/Users/me/Notes"
        );
        assert_eq!(
            workspace_id_for_path("/Users/me/Notes/"),
            "tauri:/Users/me/Notes"
        );
        assert_eq!(
            workspace_id_for_path("/Users/me/Notes//"),
            "tauri:/Users/me/Notes"
        );
        assert_eq!(workspace_id_for_path("/"), "tauri:/");
    }

    #[test]
    fn folder_labels_are_the_leaf_segment() {
        assert_eq!(folder_name_from_path("/Users/me/Notes"), "Notes");
        assert_eq!(folder_name_from_path("/Users/me/Notes/"), "Notes");
        assert_eq!(folder_name_from_path("C:\\Notes\\Vault"), "Vault");
        assert_eq!(folder_name_from_path(""), "");
    }

    #[test]
    fn absent_registry_is_empty() {
        let (_dir, registry) = registry();
        assert_eq!(registry.load_workspaces().unwrap(), Vec::new());
        assert_eq!(registry.load_last_active_id().unwrap(), None);
    }

    #[test]
    fn corrupt_json_degrades_to_empty_and_never_panics() {
        let (_dir, registry) = registry();
        std::fs::create_dir_all(registry.path().parent().unwrap()).unwrap();
        for junk in [
            "{not json",
            "null",
            "[]",
            "42",
            "\"text\"",
            r#"{"workspaces": 42}"#,
            r#"{"workspaces": [null, {}, "x"]}"#,
            r#"{"lastActive": 7, "workspaces": []}"#,
        ] {
            std::fs::write(registry.path(), junk).unwrap();
            assert_eq!(registry.load_workspaces().unwrap(), Vec::new(), "{junk}");
            assert_eq!(registry.load_last_active_id().unwrap(), None, "{junk}");
        }
        // A write after corruption replaces it with a valid file.
        registry
            .touch_workspace(entry("tauri:/A", "/A"))
            .expect("touch over corrupt file");
        assert_eq!(registry.load_workspaces().unwrap().len(), 1);
    }

    #[test]
    fn json_reads_tolerate_partial_entries() {
        let (_dir, registry) = registry();
        std::fs::create_dir_all(registry.path().parent().unwrap()).unwrap();
        std::fs::write(
            registry.path(),
            r#"{
                "version": 1,
                "lastActive": "tauri:/B",
                "workspaces": [
                    {"id": "tauri:/A", "path": "/A", "label": "A", "backend": "tauri-fs",
                     "lastOpenedAt": 10},
                    {"path": "/NoId"},
                    {"id": "tauri:/Old", "lastOpenedAt": 5},
                    {"id": "", "path": "/empty"}
                ]
            }"#,
        )
        .unwrap();
        let loaded = registry.load_workspaces().unwrap();
        assert_eq!(
            loaded.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
            vec!["tauri:/A", "tauri:/Old"]
        );
        // A missing label/backend/path falls back to the struct defaults, not a parse failure.
        assert_eq!(loaded[1].label, "");
        assert_eq!(loaded[1].backend, StorageBackend::TauriFs);
        assert_eq!(
            registry.load_last_active_id().unwrap().as_deref(),
            Some("tauri:/B")
        );
    }

    #[test]
    fn bare_array_registry_is_read_as_the_workspace_list() {
        let (_dir, registry) = registry();
        std::fs::create_dir_all(registry.path().parent().unwrap()).unwrap();
        std::fs::write(
            registry.path(),
            r#"[
                {"id": "tauri:/A", "path": "/A", "label": "A", "lastOpenedAt": 10},
                {"id": "tauri:/B", "path": "/B", "label": "B", "lastOpenedAt": 20}
            ]"#,
        )
        .unwrap();
        assert_eq!(
            registry
                .load_workspaces()
                .unwrap()
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            vec!["tauri:/B", "tauri:/A"]
        );
        assert_eq!(registry.load_last_active_id().unwrap(), None);
    }

    #[test]
    fn touch_upserts_bumps_recency_and_orders_newest_first() {
        let (_dir, registry) = registry();
        registry.touch_workspace(entry("tauri:/A", "/A")).unwrap();
        registry.touch_workspace(entry("tauri:/B", "/B")).unwrap();
        assert_eq!(
            registry
                .load_workspaces()
                .unwrap()
                .iter()
                .map(|w| w.id.clone())
                .collect::<Vec<_>>(),
            vec!["tauri:/B", "tauri:/A"]
        );
        assert_eq!(
            registry.load_last_active_id().unwrap().as_deref(),
            Some("tauri:/B")
        );

        // Re-touching A is an upsert (no duplicate) and moves it back to the front.
        registry.touch_workspace(entry("tauri:/A", "/A")).unwrap();
        let workspaces = registry.load_workspaces().unwrap();
        assert_eq!(
            workspaces.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
            vec!["tauri:/A", "tauri:/B"]
        );
        assert_eq!(
            registry.load_last_active_id().unwrap().as_deref(),
            Some("tauri:/A")
        );
        assert!(workspaces[0].last_opened_at > workspaces[1].last_opened_at);
    }

    #[test]
    fn remove_drops_entry_and_clears_pointer_only_when_it_matched() {
        let (_dir, registry) = registry();
        registry.touch_workspace(entry("tauri:/A", "/A")).unwrap();
        registry.touch_workspace(entry("tauri:/B", "/B")).unwrap();

        // B is last-active; removing A keeps the pointer.
        registry.remove_workspace("tauri:/A").unwrap();
        assert_eq!(
            registry
                .load_workspaces()
                .unwrap()
                .iter()
                .map(|w| w.id.as_str())
                .collect::<Vec<_>>(),
            vec!["tauri:/B"]
        );
        assert_eq!(
            registry.load_last_active_id().unwrap().as_deref(),
            Some("tauri:/B")
        );

        // Removing the pointer target clears it.
        registry.remove_workspace("tauri:/B").unwrap();
        assert!(registry.load_workspaces().unwrap().is_empty());
        assert_eq!(registry.load_last_active_id().unwrap(), None);
    }

    #[test]
    fn clear_last_active_keeps_the_registry() {
        let (_dir, registry) = registry();
        registry.touch_workspace(entry("tauri:/A", "/A")).unwrap();
        registry.clear_last_active().unwrap();
        assert_eq!(registry.load_last_active_id().unwrap(), None);
        assert_eq!(registry.load_workspaces().unwrap().len(), 1);

        registry.save_last_active_id("tauri:/A").unwrap();
        assert_eq!(
            registry.load_last_active_id().unwrap().as_deref(),
            Some("tauri:/A")
        );
    }

    #[test]
    fn persisted_json_has_the_documented_shape() {
        let (_dir, registry) = registry();
        registry
            .touch_workspace(entry("tauri:/A", "/Users/me/Notes"))
            .unwrap();
        let raw: Value =
            serde_json::from_str(&std::fs::read_to_string(registry.path()).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        assert_eq!(raw["lastActive"], "tauri:/A");
        let workspace = &raw["workspaces"][0];
        assert_eq!(workspace["id"], "tauri:/A");
        assert_eq!(workspace["path"], "/Users/me/Notes");
        assert_eq!(workspace["label"], "Notes");
        assert_eq!(workspace["backend"], "tauri-fs");
        assert!(workspace["lastOpenedAt"].is_i64());
    }

    #[test]
    fn save_workspaces_round_trips_and_orders_on_read() {
        let (_dir, registry) = registry();
        registry
            .save_workspaces(&[
                entry("tauri:/Old", "/Old"),
                WorkspaceEntry {
                    last_opened_at: 99,
                    ..entry("tauri:/New", "/New")
                },
            ])
            .unwrap();
        let loaded = registry.load_workspaces().unwrap();
        assert_eq!(
            loaded.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
            vec!["tauri:/New", "tauri:/Old"]
        );
    }

    #[test]
    fn from_path_builds_a_native_entry() {
        let entry = WorkspaceEntry::from_path("/Users/me/Notes");
        assert_eq!(entry.id, "tauri:/Users/me/Notes");
        assert_eq!(entry.path, "/Users/me/Notes");
        assert_eq!(entry.label, "Notes");
        assert_eq!(entry.backend, StorageBackend::TauriFs);
        assert!(entry.last_opened_at > 0);
    }

    #[test]
    fn backend_serializes_as_the_ts_vocabulary() {
        for backend in StorageBackend::ALL {
            let json = serde_json::to_value(backend).unwrap();
            assert_eq!(json, backend.as_str());
            assert_eq!(StorageBackend::parse(backend.as_str()), Some(backend));
        }
        assert_eq!(StorageBackend::parse("nope"), None);
    }

    #[test]
    fn default_path_is_the_application_support_file() {
        let path = default_registry_path().expect("data dir");
        assert!(path.ends_with(Path::new(REGISTRY_DIR_NAME).join(REGISTRY_FILENAME)));
    }
}

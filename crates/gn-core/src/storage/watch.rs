//! Debounced folder watcher — the Rust port of the `notes_watch` machinery in
//! `src-tauri/src/lib.rs`: one `notify` recursive stream per folder, debounced through
//! `notify-debouncer-mini`, filtered by [`filter_watch_paths`] and delivered as workspace-relative
//! POSIX paths.
//!
//! The filter mirrors the original `watch_rel_path` rules exactly:
//!
//! * include visible Markdown notes, other regular files, real directories, and paths that no
//!   longer exist (they can't be classified — was it a note? a folder? — and a spurious refresh is
//!   cheaper than a missed deletion);
//! * drop dot-entries (the sidecar, `.trash/`, `.git/`, `.DS_Store`, `.gnkeep`), `node_modules` at
//!   any depth, the root `Attachments/` folder, and the stores' write/rename temps;
//! * an event on the watched root itself (FSEvents' queue-overflow signal), a watcher error or a
//!   debouncer `Rescan`, or more than [`WATCH_MAX_PATHS`] distinct paths in one batch all deliver
//!   an EMPTY path list, meaning "many/unknown changes — refresh everything".

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use notify_debouncer_mini::{DebounceEventResult, DebouncedEventBatch, Debouncer, new_debouncer};

use super::{StoreError, StoreResult};
use crate::note_text::{
    ATTACHMENTS_DIR, RENAME_TMP_SUFFIX, SKIP_DIR_NAMES, WRITE_TMP_SUFFIX, is_markdown_file,
};

/// Quiet period the debouncer waits before flushing a batch of fs events. Mirrors
/// `WATCH_DEBOUNCE_MS` in `src-tauri/src/lib.rs` (the original app adds its own trailing debounce
/// on top of this one at the UI layer).
pub const WATCH_DEBOUNCE_MS: u64 = 400;

/// Above this many distinct changed rel-paths in one batch the payload sends an EMPTY list instead
/// ("many changes — refresh everything") to bound the payload.
pub const WATCH_MAX_PATHS: usize = 64;

/// Whether a directory `name` should be skipped by the watcher filter (`is_skipped_dir` in the
/// Tauri source): dot-directories and the shared skip list, case-insensitive.
fn is_skipped_dir(name: &str) -> bool {
    name.starts_with('.') || SKIP_DIR_NAMES.contains(&name.to_lowercase().as_str())
}

/// Root-relative POSIX path of one fs event, if it is note-relevant; `None` to ignore.
///
/// `canon_root` must be the canonicalized watch root: FSEvents reports canonicalized absolute paths
/// (`/var` → `/private/var`), so a non-canonical prefix would miss every event. Directory events are
/// load-bearing — a Finder folder rename reports ONLY the directory paths, no per-child events — so
/// real directories are included.
pub fn watch_rel_path(canon_root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(canon_root).ok()?;
    let mut segments: Vec<&str> = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(segment) => segments.push(segment.to_str()?),
            _ => return None,
        }
    }
    let (leaf, dirs) = segments.split_last()?; // empty rel-path (the root itself) → None
    let leaf = *leaf;
    if dirs.iter().any(|segment| is_skipped_dir(segment)) {
        return None;
    }
    if is_skipped_dir(leaf) {
        return None;
    }
    if segments.first() == Some(&ATTACHMENTS_DIR) {
        return None;
    }
    if leaf.ends_with(WRITE_TMP_SUFFIX) || leaf.ends_with(RENAME_TMP_SUFFIX) {
        return None;
    }
    // A Markdown leaf is a note by definition — no filesystem probe needed.
    if is_markdown_file(leaf) {
        return Some(segments.join("/"));
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() || meta.is_file() => Some(segments.join("/")),
        Ok(_) => None, // symlinks and special files are not listed
        Err(_) => Some(segments.join("/")), // gone/unreadable — unclassifiable, include
    }
}

/// Fold one debounced batch of raw paths into the paths to deliver.
///
/// * `None` — nothing note-relevant (sidecar churn, `.DS_Store`, attachments…): don't deliver;
/// * `Some(paths)` — deliver; an EMPTY vec means "many/unknown changes — refresh everything".
pub fn filter_watch_paths(canon_root: &Path, paths: &[PathBuf]) -> Option<Vec<String>> {
    // An event on the WATCH ROOT itself is FSEvents' queue-overflow signal: events were missed,
    // refresh everything. A genuine root event (an attr change) is rare enough that over-refreshing
    // is cheap.
    if paths.iter().any(|path| path.as_path() == canon_root) {
        return Some(Vec::new());
    }
    // BTreeSet: dedup (one save fires several events per file) + stable order.
    let set: BTreeSet<String> = paths
        .iter()
        .filter_map(|path| watch_rel_path(canon_root, path))
        .collect();
    if set.is_empty() {
        return None;
    }
    if set.len() > WATCH_MAX_PATHS {
        return Some(Vec::new()); // "many changes" — the UI refreshes everything
    }
    Some(set.into_iter().collect())
}

/// Fold one debouncer callback result. A watcher error (e.g. an FSEvents/inotify overflow) and a
/// `Rescan` notification both mean "refresh everything".
fn fold_batch(canon_root: &Path, result: DebounceEventResult) -> Option<Vec<String>> {
    match result {
        Ok(DebouncedEventBatch::Events(events)) => {
            let paths: Vec<PathBuf> = events.into_iter().map(|event| event.path).collect();
            filter_watch_paths(canon_root, &paths)
        }
        Ok(DebouncedEventBatch::Rescan) => Some(Vec::new()),
        // `DebouncedEventBatch` is non-exhaustive; any future variant is "unknown changes".
        Ok(_) => Some(Vec::new()),
        Err(_) => Some(Vec::new()),
    }
}

/// A live debounced watcher for one folder. Dropping it (or calling [`FolderWatcher::stop`]) stops
/// the stream cleanly: the debouncer's own `Drop` signals its thread to shut down (it never joins
/// under a lock, so no deadlock is possible).
pub struct FolderWatcher {
    root: PathBuf,
    debouncer: Option<Debouncer<notify::RecommendedWatcher>>,
}

impl FolderWatcher {
    /// The canonicalized folder being watched.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Whether the watcher stream is still running.
    pub fn is_running(&self) -> bool {
        self.debouncer.is_some()
    }

    /// Stop watching. Idempotent; the caller doesn't need to consume the value (dropping also
    /// stops it).
    pub fn stop(&mut self) {
        // Take the debouncer out before dropping it so nothing can observe a half-stopped state,
        // and never drop it while holding a lock of this struct (there is none, by design).
        let debouncer = self.debouncer.take();
        drop(debouncer);
    }
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn watch_error(error: notify_debouncer_mini::notify::Error) -> StoreError {
    StoreError::Other(format!("watch: {error}"))
}

/// Watch `root` recursively, delivering note-relevant changed paths to `on_change` on the
/// debouncer's own thread. An empty `Vec` means "many/unknown changes — refresh everything".
///
/// The callback runs off the UI thread; the app should hand the returned [`FolderWatcher`] back to
/// the workspace that owns it (stop it in that workspace's teardown).
pub fn watch_folder(
    root: &Path,
    on_change: impl Fn(Vec<String>) + Send + 'static,
) -> StoreResult<FolderWatcher> {
    let canon_root = std::fs::canonicalize(root).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => {
            StoreError::MissingFolder(root.to_string_lossy().into_owned())
        }
        _ => StoreError::Io(error),
    })?;
    let event_root = canon_root.clone();
    let mut debouncer = new_debouncer(
        Duration::from_millis(WATCH_DEBOUNCE_MS),
        move |result: DebounceEventResult| {
            if let Some(paths) = fold_batch(&event_root, result) {
                on_change(paths);
            }
        },
    )
    .map_err(watch_error)?;
    debouncer
        .watcher()
        .watch(
            &canon_root,
            notify_debouncer_mini::notify::RecursiveMode::Recursive,
        )
        .map_err(watch_error)?;
    Ok(FolderWatcher {
        root: canon_root,
        debouncer: Some(debouncer),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify_debouncer_mini::{DebouncedEvent, DebouncedEventKind};

    struct Fixture {
        _dir: tempfile::TempDir,
        root: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let root = std::fs::canonicalize(dir.path()).expect("canonicalize");
            Self { _dir: dir, root }
        }

        fn file(&self, rel: &str, bytes: &[u8]) {
            let path = self.root.join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("parent");
            }
            std::fs::write(path, bytes).expect("write");
        }

        fn dir(&self, rel: &str) {
            std::fs::create_dir_all(self.root.join(rel)).expect("mkdir");
        }

        fn path(&self, rel: &str) -> PathBuf {
            self.root.join(rel)
        }
    }

    #[test]
    fn filters_notes_files_dirs_and_vanished_paths() {
        let fixture = Fixture::new();
        fixture.file("Note.md", b"x");
        fixture.file("data.csv", b"x");
        fixture.dir("Work/Sub");

        let filter = |rel: &str| watch_rel_path(&fixture.root, &fixture.path(rel));
        assert_eq!(filter("Note.md"), Some("Note.md".to_string()));
        assert_eq!(filter("data.csv"), Some("data.csv".to_string()));
        assert_eq!(filter("Work/Sub"), Some("Work/Sub".to_string()));
        // Vanished/unclassifiable paths are included (a missed deletion is a bug, a spurious
        // refresh is cheap).
        assert_eq!(filter("Gone.txt"), Some("Gone.txt".to_string()));
        assert_eq!(
            filter("Deleted/Note.md"),
            Some("Deleted/Note.md".to_string())
        );
        // The root itself is unclassifiable → None here; `filter_watch_paths` special-cases it.
        assert_eq!(watch_rel_path(&fixture.root, &fixture.root), None);
        // A path outside the tree is ignored.
        assert_eq!(
            watch_rel_path(&fixture.root, Path::new("/elsewhere/x.md")),
            None
        );
    }

    #[test]
    fn drops_dotfiles_dot_dirs_node_modules_and_root_attachments() {
        let fixture = Fixture::new();
        fixture.file(".hidden.md", b"x");
        fixture.file(".gravity-notes.json", b"{}");
        fixture.file(".gnkeep", b"");
        fixture.file(".git/config", b"x");
        fixture.file(".obsidian/Secret.md", b"x");
        fixture.file("node_modules/pkg/Index.md", b"x");
        fixture.file("Work/node_modules/Nested.md", b"x");
        fixture.file("Attachments/photo.png", b"x");
        fixture.file("Work/Attachments/photo.png", b"x");

        let filter = |rel: &str| watch_rel_path(&fixture.root, &fixture.path(rel));
        for ignored in [
            ".hidden.md",
            ".gravity-notes.json",
            ".gnkeep",
            ".git/config",
            ".obsidian/Secret.md",
            "node_modules/pkg/Index.md",
            "Work/node_modules/Nested.md",
            "Attachments/photo.png",
        ] {
            assert_eq!(filter(ignored), None, "{ignored} must be filtered");
        }
        // Only the ROOT Attachments/ is storage; a user folder with that name deeper down is not.
        assert_eq!(
            filter("Work/Attachments/photo.png"),
            Some("Work/Attachments/photo.png".to_string())
        );
    }

    #[test]
    fn drops_in_flight_write_and_rename_temps() {
        let fixture = Fixture::new();
        fixture.file("Note.md.gn-tmp", b"x");
        fixture.file("Note.md.rename-tmp", b"x");
        assert_eq!(
            watch_rel_path(&fixture.root, &fixture.path("Note.md.gn-tmp")),
            None
        );
        assert_eq!(
            watch_rel_path(&fixture.root, &fixture.path("Note.md.rename-tmp")),
            None
        );
    }

    #[test]
    fn includes_special_files_only_when_classified() {
        let fixture = Fixture::new();
        fixture.file("Real.md", b"x");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(fixture.path("Real.md"), fixture.path("link.png"))
                .expect("symlink");
            // A symlink under a non-Markdown name is not classified → ignored.
            assert_eq!(
                watch_rel_path(&fixture.root, &fixture.path("link.png")),
                None
            );
        }
    }

    #[test]
    fn dedups_and_sorts_paths() {
        let fixture = Fixture::new();
        fixture.file("B.md", b"x");
        fixture.file("A.md", b"x");
        let paths = vec![
            fixture.path("B.md"),
            fixture.path("A.md"),
            fixture.path("B.md"),
        ];
        assert_eq!(
            filter_watch_paths(&fixture.root, &paths),
            Some(vec!["A.md".to_string(), "B.md".to_string()])
        );
    }

    #[test]
    fn ignores_batches_with_nothing_relevant() {
        let fixture = Fixture::new();
        fixture.file(".gravity-notes.json", b"{}");
        let paths = vec![
            fixture.path(".gravity-notes.json"),
            fixture.path("Attachments/photo.png"),
        ];
        assert_eq!(filter_watch_paths(&fixture.root, &paths), None);
    }

    #[test]
    fn root_event_means_refresh_everything() {
        let fixture = Fixture::new();
        fixture.file("Note.md", b"x");
        let paths = vec![fixture.root.clone(), fixture.path("Note.md")];
        assert_eq!(filter_watch_paths(&fixture.root, &paths), Some(Vec::new()));
    }

    #[test]
    fn too_many_paths_means_refresh_everything() {
        let fixture = Fixture::new();
        let mut paths = Vec::new();
        for index in 0..WATCH_MAX_PATHS + 1 {
            let rel = format!("note-{index}.md");
            fixture.file(&rel, b"x");
            paths.push(fixture.path(&rel));
        }
        assert_eq!(
            filter_watch_paths(&fixture.root, &paths),
            Some(Vec::new()),
            "> {WATCH_MAX_PATHS} paths collapses to the refresh-everything signal"
        );

        // Exactly the limit still delivers the concrete list.
        paths.pop();
        let filtered = filter_watch_paths(&fixture.root, &paths).expect("relevant");
        assert_eq!(filtered.len(), WATCH_MAX_PATHS);
    }

    #[test]
    fn rescan_and_errors_mean_refresh_everything() {
        let fixture = Fixture::new();
        assert_eq!(
            fold_batch(&fixture.root, Ok(DebouncedEventBatch::Rescan)),
            Some(Vec::new())
        );
        let events = vec![
            DebouncedEvent::new(fixture.path("Note.md"), DebouncedEventKind::Any),
            DebouncedEvent::new(fixture.path(".hidden.md"), DebouncedEventKind::Any),
        ];
        assert_eq!(
            fold_batch(&fixture.root, Ok(DebouncedEventBatch::Events(events))),
            Some(vec!["Note.md".to_string()])
        );
    }

    #[test]
    fn watch_folder_rejects_a_missing_root() {
        let missing = std::env::temp_dir().join("gravity-notes-watch-missing-root");
        let _ = std::fs::remove_dir_all(&missing);
        assert!(watch_folder(&missing, |_| {}).is_err());
    }

    #[test]
    fn watch_folder_starts_and_stops_cleanly() {
        // The handle can move to the thread that owns the workspace lifecycle.
        fn assert_send<T: Send>() {}
        assert_send::<FolderWatcher>();

        let fixture = Fixture::new();
        let mut watcher = watch_folder(&fixture.root, |_paths| {}).expect("watch");
        assert!(watcher.is_running());
        assert_eq!(watcher.root(), fixture.root.as_path());
        watcher.stop();
        assert!(!watcher.is_running());
        watcher.stop(); // idempotent
        drop(watcher);
    }
}

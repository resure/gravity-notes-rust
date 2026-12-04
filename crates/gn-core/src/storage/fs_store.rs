//! Native filesystem note store — the Rust port of `src/storage/tauriStore.ts` +
//! `src/storage/fileSystemStore.ts`, backed by the primitives of `src-tauri/src/lib.rs`.
//!
//! The store owns one folder ("workspace") of plain files. Note ids are POSIX-relative paths
//! (`Work/Sub/Title.md`); everything the walk returns is relative to the picked root, and every
//! caller-supplied path is confined to it (lexical check + symlink-aware canonicalization), exactly
//! like the Tauri `resolve_within` guard.
//!
//! Semantics preserved from the TypeScript app, module by module:
//!
//! * the recursive walks skip dot-entries, `node_modules` (any depth), the root `Attachments/`
//!   folder, symlinks, and the stores' own write/rename temporaries;
//! * Markdown bodies are canonicalised (a single blank line at EOF) on write and stripped of
//!   trailing newlines on read; plain-text (`.txt` / extensionless) bodies are byte-literal;
//! * `save` is optimistic: the on-disk mtime must equal the caller's baseline or the save is
//!   rejected with [`StoreError::Conflict`];
//! * trashed notes move into `.trash/` (name-uniquified) and come back through `restore`, which
//!   re-creates the destination folder;
//! * deliberately empty folders are kept alive by a `.gnkeep` marker; other folders are pruned
//!   once they become empty, and `remove_folder` refuses to delete anything but housekeeping
//!   files (`.gnkeep` / `.DS_Store`);
//! * folder names that the walk hides (`Attachments`, dot-prefixed, `node_modules`) are rejected
//!   with [`StoreError::NameCollision`].

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::Value;

use crate::metadata::{METADATA_FILENAME, metadata_to_json, parse_metadata};
use crate::note_text::{
    ATTACHMENTS_DIR, FOLDER_MARKER, RENAME_TMP_SUFFIX, SKIP_DIR_NAMES, TRASH_DIR, WRITE_TMP_SUFFIX,
    basename, dirname, is_editable_file_name, is_markdown_file, is_reserved_segment, join_path,
    preview_for_file, read_note_content, renamed_file_name, sanitize_dir, sanitize_segment,
    sanitize_title, split_ext, title_from_file_name, unique_attachment_name, unique_name,
    write_note_content,
};
use crate::types::{
    AttachmentData, AttachmentMeta, Note, NoteCreateOptions, NoteMeta, NotesMetadata, OtherFile,
    StoreSnapshot, Timestamp, TrashedNote,
};

use super::{NoteStore, StoreError, StoreResult};

/// Bytes of each file scanned for the list-preview snippet (`PREVIEW_SCAN_BYTES` in noteText.ts).
const PREVIEW_SCAN_BYTES: u64 = 500;

/// Suffix the atomic writer stages through. Mirrors `WRITE_TMP_SUFFIX` in `src-tauri/src/lib.rs`.
const WRITE_TMP: &str = WRITE_TMP_SUFFIX;

/// A directory name the walks never descend (see `is_skipped_dir`).
pub(crate) fn is_skipped_dir(name: &str) -> bool {
    name.starts_with('.') || SKIP_DIR_NAMES.contains(&name.to_lowercase().as_str())
}

/// Epoch milliseconds of a file's mtime; `0` if the platform can't report it.
fn modified_ms(meta: &fs::Metadata) -> Timestamp {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Whether `bytes` carry bytes that cannot appear in an editable plain-text file.
fn has_binary_controls(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .any(|byte| (*byte < 0x20 && !matches!(byte, b'\t' | b'\n' | b'\r')) || *byte == 0x7f)
}

/// Strict-ish UTF-8 decode for plain-text files: binary controls reject the file outright; a head
/// slice (`truncated`) tolerates an incomplete final character exactly like the original.
fn decode_plain_text(bytes: &[u8], truncated: bool) -> Option<String> {
    if has_binary_controls(bytes) {
        return None;
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if truncated && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).unwrap_or("")
        }
        Err(_) => return None,
    };
    Some(text.to_string())
}

/// Read a note body through `reader`. `full=false` reads only the preview head.
fn read_plain_text(
    mut reader: impl Read,
    file_size: u64,
    full: bool,
) -> std::io::Result<Option<String>> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(PREVIEW_SCAN_BYTES)
        .read_to_end(&mut bytes)?;
    let Some(head) = decode_plain_text(&bytes, file_size > bytes.len() as u64) else {
        return Ok(None);
    };
    if !full {
        return Ok(Some(head));
    }
    reader.read_to_end(&mut bytes)?;
    Ok(decode_plain_text(&bytes, false))
}

/// Whether a file is an evicted iCloud/APFS "dataless" object: reading it would block until the
/// system downloads it, so the bulk walks skip the content (name/mtime are always local). An
/// explicit single-note open still reads it.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn is_dataless(meta: &fs::Metadata) -> bool {
    #[cfg(target_os = "ios")]
    use std::os::ios::fs::MetadataExt;
    #[cfg(target_os = "macos")]
    use std::os::macos::fs::MetadataExt;
    // SF_DATALESS from <sys/stat.h>. macOS/iOS only; a future SDK move only costs one blocking read.
    const SF_DATALESS: u32 = 0x4000_0000;
    meta.st_flags() & SF_DATALESS != 0
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn is_dataless(_meta: &fs::Metadata) -> bool {
    false
}

/// Read a note's body; `None` for a non-Markdown file whose bytes are not editable plain text.
fn read_note_body(
    path: &Path,
    name: &str,
    meta: &fs::Metadata,
    full: bool,
) -> std::io::Result<Option<String>> {
    if is_dataless(meta) {
        return Ok(Some(String::new()));
    }
    if !is_markdown_file(name) {
        return read_plain_text(fs::File::open(path)?, meta.len(), full);
    }
    let bytes = if full {
        fs::read(path)?
    } else {
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(PREVIEW_SCAN_BYTES)
            .read_to_end(&mut bytes)?;
        bytes
    };
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// POSIX-relative path of `path` under `root` (the id the TS stores use).
fn rel_posix(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The write temp next to `path`: `<name>.gn-tmp` (the suffix isn't `.md`, so listings ignore it
/// even while it transiently exists).
fn tmp_sibling(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(WRITE_TMP);
    match path.parent() {
        Some(parent) => parent.join(name),
        None => PathBuf::from(name),
    }
}

/// Write bytes durably: sibling temp then atomically rename over the target, so a crash mid-write
/// never truncates the original.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = tmp_sibling(path);
    fs::write(&tmp, bytes)?;
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&tmp);
            Err(error)
        }
    }
}

/// Move `from` to `to`, falling back to copy-then-delete when a plain rename fails (EXDEV across
/// mount points). The original rename error is surfaced if the fallback also fails.
fn rename_or_copy(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(rename_error) => {
            if fs::copy(from, to).is_ok() {
                let _ = fs::remove_file(from);
                Ok(())
            } else {
                Err(rename_error)
            }
        }
    }
}

/// Whether two paths resolve to the same real file (a case-only rename on a case-insensitive
/// filesystem resolves both sides to the same inode).
fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(canon_a), Ok(canon_b)) => canon_a == canon_b,
        _ => false,
    }
}

/// Whether a folder holds nothing worth keeping: no note, no `.gnkeep`, no subdir, no temp. The
/// metadata sidecar (root-only) is ignored; anything else keeps the folder alive.
fn is_prunable(dir: &Path) -> bool {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return false,
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => return false,
        };
        if entry.file_name().to_string_lossy() == METADATA_FILENAME {
            continue;
        }
        return false;
    }
    true
}

/// Remove now-empty folders from `start` up toward (never including) `root`.
fn prune_empty_ancestors(root: &Path, start: &Path) {
    let mut dir = start.to_path_buf();
    while dir != root && dir.starts_with(root) {
        if !is_prunable(&dir) || fs::remove_dir(&dir).is_err() {
            break;
        }
        match dir.parent() {
            Some(parent) => dir = parent.to_path_buf(),
            None => break,
        }
    }
}

/// One note found by the walk: id, mtime and (head or full) body.
struct Found {
    id: String,
    modified_ms: Timestamp,
    body: String,
}

/// Everything one traversal yields: notes, folder paths and display-only files.
#[derive(Default)]
struct Walk {
    notes: Vec<Found>,
    folders: Vec<String>,
    files: Vec<String>,
}

/// Collect notes, folders and non-editable files from `current` in one pass. Mirrors the Rust
/// `collect_snapshot`/`collect_notes` helpers: skip symlinks, dot-entries and `node_modules`; never
/// descend the root `Attachments/`; an editable file that cannot be read as text becomes a display
/// file instead of a note.
fn collect_walk(root: &Path, current: &Path, full: bool, out: &mut Walk) -> std::io::Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        if file_type.is_dir() {
            if is_skipped_dir(&name) {
                continue;
            }
            // The root Attachments/ folder holds media, not notes — don't descend it.
            if current == root && name == ATTACHMENTS_DIR {
                continue;
            }
            out.folders.push(rel_posix(root, &path));
            collect_walk(root, &path, full, out)?;
        } else if file_type.is_file() && !name.starts_with('.') {
            if is_editable_file_name(&name) {
                let meta = entry.metadata()?;
                match read_note_body(&path, &name, &meta, full)? {
                    Some(body) => out.notes.push(Found {
                        id: rel_posix(root, &path),
                        modified_ms: modified_ms(&meta),
                        body,
                    }),
                    None => out.files.push(rel_posix(root, &path)),
                }
            } else if !name.ends_with(WRITE_TMP_SUFFIX) && !name.ends_with(RENAME_TMP_SUFFIX) {
                out.files.push(rel_posix(root, &path));
            }
        }
    }
    Ok(())
}

/// Every folder path (recursively), skipping the same entries as the note walk.
fn collect_folders(root: &Path, current: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    for entry in fs::read_dir(current)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() || !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_skipped_dir(&name) {
            continue;
        }
        if current == root && name == ATTACHMENTS_DIR {
            continue;
        }
        let path = entry.path();
        out.push(rel_posix(root, &path));
        collect_folders(root, &path, out)?;
    }
    Ok(())
}

fn meta_from_found(found: &Found) -> NoteMeta {
    NoteMeta {
        id: found.id.clone(),
        title: title_from_file_name(&found.id),
        updated_at: Some(found.modified_ms),
        preview: Some(preview_for_file(&found.id, &found.body)),
    }
}

/// Folder-backed note store. Every method is synchronous; the UI runs them on a background
/// executor.
#[derive(Clone, Debug)]
pub struct FileSystemNoteStore {
    /// Canonicalized absolute root of the workspace.
    root: PathBuf,
}

impl FileSystemNoteStore {
    /// Open the folder at `root` as a note store. Fails if the path is not a readable directory.
    ///
    /// The root is canonicalized up front (so ids, symlink confinement and the watcher all agree on
    /// one absolute path). The store is `Send + Sync` — it holds nothing but a `PathBuf` — and can
    /// be shared as `Arc<dyn NoteStore + Send + Sync>`.
    pub fn new(root: impl Into<PathBuf>) -> StoreResult<Self> {
        let root: PathBuf = root.into();
        let root = fs::canonicalize(&root).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => {
                StoreError::MissingFolder(root.to_string_lossy().into_owned())
            }
            _ => StoreError::Io(error),
        })?;
        if !root.is_dir() {
            return Err(StoreError::MissingFolder(
                root.to_string_lossy().into_owned(),
            ));
        }
        Ok(Self { root })
    }

    /// The canonical absolute path of the workspace root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve a caller-supplied POSIX-relative path inside the workspace, refusing anything that
    /// escapes it. The lexical pass rejects `..`, absolute paths and Windows prefixes; the
    /// filesystem pass canonicalizes the deepest existing ancestor so a symlinked escape is
    /// refused too (a brand-new nested path still resolves through its real parent).
    fn resolve_within(&self, name: &str) -> StoreResult<PathBuf> {
        let rel = Path::new(name);
        if rel.is_absolute() {
            return Err(StoreError::Invalid(format!(
                "invalid note path: \"{name}\""
            )));
        }
        let mut out = self.root.clone();
        for component in rel.components() {
            match component {
                Component::Normal(segment) => out.push(segment),
                Component::CurDir => {}
                _ => {
                    return Err(StoreError::Invalid(format!(
                        "invalid note path: \"{name}\""
                    )));
                }
            }
        }
        if !out.starts_with(&self.root) {
            return Err(StoreError::Invalid(format!(
                "invalid note path: \"{name}\""
            )));
        }
        self.confine_to_root(&out, name)?;
        Ok(out)
    }

    /// Reject a resolved path whose deepest *existing* ancestor escapes the root via a symlink.
    fn confine_to_root(&self, out: &Path, name: &str) -> StoreResult<()> {
        let mut probe = out;
        loop {
            match fs::canonicalize(probe) {
                Ok(real) => {
                    return if real.starts_with(&self.root) {
                        Ok(())
                    } else {
                        Err(StoreError::Invalid(format!(
                            "invalid note path: \"{name}\""
                        )))
                    };
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    match probe.parent() {
                        Some(parent) => probe = parent,
                        None => return Ok(()),
                    }
                }
                Err(error) => return Err(StoreError::Io(error)),
            }
        }
    }

    /// Whether a file or folder exists at `dir/leaf` (`dir` must already be sanitized).
    fn exists_in(&self, dir: &str, leaf: &str) -> bool {
        self.root.join(dir).join(leaf).exists()
    }

    /// One walk of the whole tree.
    fn walk(&self, full: bool) -> StoreResult<Walk> {
        let mut walk = Walk::default();
        collect_walk(&self.root, &self.root, full, &mut walk)?;
        Ok(walk)
    }

    /// Remove a trashed note file (missing is a no-op) and prune an emptied `.trash/`.
    fn remove_from_trash(&self, trash_id: &str) -> StoreResult<()> {
        let path = self.resolve_within(trash_id)?;
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        prune_empty_ancestors(&self.root, &self.root.join(TRASH_DIR));
        Ok(())
    }
}

impl NoteStore for FileSystemNoteStore {
    fn list(&self) -> StoreResult<Vec<NoteMeta>> {
        let walk = self.walk(false)?;
        let mut notes: Vec<NoteMeta> = walk.notes.iter().map(meta_from_found).collect();
        notes.sort_by(|a, b| b.updated_at.unwrap_or(0).cmp(&a.updated_at.unwrap_or(0)));
        Ok(notes)
    }

    fn snapshot(&self) -> StoreResult<StoreSnapshot> {
        let walk = self.walk(false)?;
        let mut notes: Vec<NoteMeta> = walk.notes.iter().map(meta_from_found).collect();
        notes.sort_by(|a, b| b.updated_at.unwrap_or(0).cmp(&a.updated_at.unwrap_or(0)));
        let mut folders = walk.folders;
        folders.sort();
        let mut files: Vec<OtherFile> = walk
            .files
            .iter()
            .map(|id| OtherFile {
                id: id.clone(),
                name: basename(id).to_string(),
            })
            .collect();
        files.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(StoreSnapshot {
            notes,
            folders,
            files,
        })
    }

    fn heads(&self, ids: &[String]) -> StoreResult<Vec<Option<NoteMeta>>> {
        ids.iter()
            .map(|id| {
                if !is_editable_file_name(id) {
                    return Ok(None);
                }
                let path = self.resolve_within(id)?;
                let meta = match fs::symlink_metadata(&path) {
                    Ok(meta) => meta,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                    Err(error) => return Err(error.into()),
                };
                if meta.file_type().is_symlink() {
                    return Ok(None);
                }
                if !meta.is_file() {
                    return Err(StoreError::Invalid(format!("\"{id}\" is not a file")));
                }
                let Some(head) = read_note_body(&path, id, &meta, false)? else {
                    return Ok(None);
                };
                Ok(Some(NoteMeta {
                    id: id.clone(),
                    title: title_from_file_name(id),
                    updated_at: Some(modified_ms(&meta)),
                    preview: Some(preview_for_file(id, &head)),
                }))
            })
            .collect()
    }

    fn probe(&self) -> StoreResult<bool> {
        // O(1): open the folder and read one entry. An unreadable/removed folder is "not alive"
        // rather than an error — that's the one question this probe exists to answer.
        let mut entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(_) => return Ok(false),
        };
        Ok(!matches!(entries.next(), Some(Err(_))))
    }

    fn get_all(&self) -> StoreResult<Vec<Note>> {
        let walk = self.walk(true)?;
        walk.notes
            .into_iter()
            .map(|found| {
                let content =
                    read_note_content(&found.id, &found.body).map_err(StoreError::Invalid)?;
                Ok(Note {
                    meta: NoteMeta {
                        title: title_from_file_name(&found.id),
                        id: found.id,
                        updated_at: Some(found.modified_ms),
                        preview: None,
                    },
                    content,
                })
            })
            .collect()
    }

    fn get(&self, id: &str) -> StoreResult<Note> {
        let path = self.resolve_within(id)?;
        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(StoreError::NotFound { id: id.to_string() });
            }
            Err(error) => return Err(error.into()),
        };
        let bytes = fs::read(&path)?;
        if is_editable_file_name(id) && !is_markdown_file(id) && has_binary_controls(&bytes) {
            return Err(StoreError::Invalid(format!("\"{id}\" is not plain text")));
        }
        let content = String::from_utf8(bytes)
            .map_err(|_| StoreError::Invalid(format!("\"{id}\" is not valid UTF-8 text")))?;
        let body = read_note_content(id, &content).map_err(StoreError::Invalid)?;
        Ok(Note {
            meta: NoteMeta {
                id: id.to_string(),
                title: title_from_file_name(id),
                updated_at: Some(modified_ms(&meta)),
                preview: None,
            },
            content: body,
        })
    }

    fn create(
        &self,
        title: &str,
        parent_path: &str,
        extension: &str,
        options: &NoteCreateOptions,
    ) -> StoreResult<NoteMeta> {
        let folder = sanitize_dir(parent_path);
        let parent_abs = self.resolve_within(&folder)?;
        if options.require_existing_folder && !parent_abs.is_dir() {
            return Err(StoreError::MissingFolder(folder));
        }
        let leaf = unique_name(
            &sanitize_title(title),
            |name| self.exists_in(&folder, name),
            extension,
        )
        .map_err(StoreError::Invalid)?;
        let id = join_path(&folder, &leaf);
        let target = self.resolve_within(&id)?;
        // Re-check after the collision probe: the folder may have vanished in between (or be an
        // unreadable mount) — that's still the caller's "missing folder", not a raw IO error.
        if options.require_existing_folder {
            let parent_missing = match target.parent() {
                Some(parent) => !parent.is_dir(),
                None => true,
            };
            if parent_missing {
                return Err(StoreError::MissingFolder(folder));
            }
        }
        let body = write_note_content(&id, "").map_err(StoreError::Invalid)?;
        let write_result = if options.require_existing_folder {
            write_atomic(&target, body.as_bytes())
        } else {
            match target.parent() {
                Some(parent) => {
                    fs::create_dir_all(parent).and_then(|()| write_atomic(&target, body.as_bytes()))
                }
                None => write_atomic(&target, body.as_bytes()),
            }
        };
        write_result.map_err(|error| {
            if options.require_existing_folder && error.kind() == std::io::ErrorKind::NotFound {
                StoreError::MissingFolder(folder)
            } else {
                StoreError::Io(error)
            }
        })?;
        let meta = fs::metadata(&target)?;
        Ok(NoteMeta {
            id: id.clone(),
            title: title_from_file_name(&id),
            updated_at: Some(modified_ms(&meta)),
            preview: None,
        })
    }

    fn save(&self, id: &str, content: &str, base_updated_at: Timestamp) -> StoreResult<NoteMeta> {
        // A vanished file maps to a "deleted" conflict (matches the TS backends' NotFoundError).
        let current = match self.stat(id)? {
            Some(current) => current,
            None => return Err(StoreError::NotFound { id: id.to_string() }),
        };
        if current != base_updated_at {
            return Err(StoreError::Conflict {
                id: id.to_string(),
                disk_updated_at: current,
            });
        }
        let body = write_note_content(id, content).map_err(StoreError::Invalid)?;
        let path = self.resolve_within(id)?;
        write_atomic(&path, body.as_bytes())?;
        let meta = fs::metadata(&path)?;
        Ok(NoteMeta {
            id: id.to_string(),
            title: title_from_file_name(id),
            updated_at: Some(modified_ms(&meta)),
            preview: None,
        })
    }

    fn rename(&self, id: &str, next_title: &str) -> StoreResult<NoteMeta> {
        let next_leaf = renamed_file_name(id, next_title).map_err(StoreError::Invalid)?;
        // Rename is leaf-only: re-join the new leaf onto the note's own folder so it stays put.
        let next_name = join_path(dirname(id), &next_leaf);
        if next_name == id {
            return Ok(NoteMeta {
                id: id.to_string(),
                title: title_from_file_name(id),
                updated_at: self.stat(id)?,
                preview: None,
            });
        }
        let case_only = next_name.to_lowercase() == id.to_lowercase();
        let source = self.resolve_within(id)?;
        let target = self.resolve_within(&next_name)?;
        if case_only {
            // On a case-insensitive filesystem the target *is* the source; only a DIFFERENT file
            // occupying the name (possible on a case-sensitive volume) is a collision.
            if target.exists() && !same_file(&source, &target) {
                return Err(StoreError::NameCollision {
                    id: id.to_string(),
                    name: title_from_file_name(&next_leaf),
                });
            }
        } else if self.root.join(&next_name).exists() {
            return Err(StoreError::NameCollision {
                id: id.to_string(),
                name: title_from_file_name(&next_leaf),
            });
        }
        if !source.exists() {
            return Err(StoreError::NotFound { id: id.to_string() });
        }
        if case_only {
            // Stage through a distinct temp name so the case actually changes on a case-insensitive
            // filesystem (a direct rename there is a silent no-op). The temp doesn't end in `.md`,
            // so listings ignore it even transiently; `.rename-tmp` mirrors RENAME_TMP_SUFFIX in
            // src-tauri/src/lib.rs (the folder watcher filters it).
            let temp_name = format!("{next_name}{RENAME_TMP_SUFFIX}");
            let temp = self.resolve_within(&temp_name)?;
            if let Some(parent) = temp.parent() {
                fs::create_dir_all(parent)?;
            }
            rename_or_copy(&source, &temp)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            rename_or_copy(&temp, &target)?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            rename_or_copy(&source, &target)?;
        }
        let meta = fs::metadata(&target)?;
        Ok(NoteMeta {
            id: next_name.clone(),
            title: title_from_file_name(&next_name),
            updated_at: Some(modified_ms(&meta)),
            preview: None,
        })
    }

    fn move_note(&self, id: &str, dest_folder: &str) -> StoreResult<NoteMeta> {
        let folder = sanitize_dir(dest_folder);
        let new_id = join_path(&folder, basename(id));
        if new_id == id {
            // Already in that folder: a no-op; just report the current mtime.
            let updated_at = self.stat(id)?;
            if updated_at.is_none() {
                return Err(StoreError::NotFound { id: id.to_string() });
            }
            return Ok(NoteMeta {
                id: id.to_string(),
                title: title_from_file_name(id),
                updated_at,
                preview: None,
            });
        }
        // A vanished source maps to a "deleted" conflict, matching the TS backends.
        if self.stat(id)?.is_none() {
            return Err(StoreError::NotFound { id: id.to_string() });
        }
        if self.root.join(&new_id).exists() {
            return Err(StoreError::NameCollision {
                id: id.to_string(),
                name: title_from_file_name(id),
            });
        }
        let source = self.resolve_within(id)?;
        let target = self.resolve_within(&new_id)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        rename_or_copy(&source, &target)?;
        // Moving the last note out of a folder leaves it empty: prune its now-empty ancestors.
        if let Some(parent) = source.parent() {
            prune_empty_ancestors(&self.root, parent);
        }
        let meta = fs::metadata(&target)?;
        Ok(NoteMeta {
            id: new_id.clone(),
            title: title_from_file_name(&new_id),
            updated_at: Some(modified_ms(&meta)),
            preview: None,
        })
    }

    fn remove(&self, id: &str) -> StoreResult<()> {
        let path = self.resolve_within(id)?;
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(StoreError::NotFound { id: id.to_string() });
            }
            Err(error) => return Err(error.into()),
        }
        if let Some(parent) = path.parent() {
            prune_empty_ancestors(&self.root, parent);
        }
        Ok(())
    }

    fn trash(&self, id: &str) -> StoreResult<String> {
        let source = self.resolve_within(id)?;
        if !source.exists() {
            return Err(StoreError::NotFound { id: id.to_string() });
        }
        let trash_dir = self.root.join(TRASH_DIR);
        fs::create_dir_all(&trash_dir)?;
        // Uniquify within `.trash/` so two same-named notes from different folders can coexist.
        let (base, extension) = split_ext(basename(id));
        let leaf = unique_name(base, |name| trash_dir.join(name).exists(), extension)
            .map_err(StoreError::Invalid)?;
        let trash_id = join_path(TRASH_DIR, &leaf);
        let target = self.resolve_within(&trash_id)?;
        rename_or_copy(&source, &target)?;
        if let Some(parent) = source.parent() {
            prune_empty_ancestors(&self.root, parent);
        }
        Ok(trash_id)
    }

    fn list_trash(&self) -> StoreResult<Vec<NoteMeta>> {
        // The recursive note walk skips dot-directories, so `.trash/` needs its own lister.
        let trash_dir = self.root.join(TRASH_DIR);
        let entries = match fs::read_dir(&trash_dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() || !file_type.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_editable_file_name(&name) {
                continue;
            }
            let meta = entry.metadata()?;
            out.push(NoteMeta {
                id: format!("{TRASH_DIR}/{name}"),
                title: title_from_file_name(&name),
                updated_at: Some(modified_ms(&meta)),
                preview: None,
            });
        }
        out.sort_by(|a, b| b.updated_at.unwrap_or(0).cmp(&a.updated_at.unwrap_or(0)));
        Ok(out)
    }

    fn restore(&self, trash_id: &str, dest_folder: &str) -> StoreResult<NoteMeta> {
        if self.stat(trash_id)?.is_none() {
            return Err(StoreError::NotFound {
                id: trash_id.to_string(),
            });
        }
        let folder = sanitize_dir(dest_folder);
        let dest_dir = self.resolve_within(&folder)?;
        // Re-create the folder if it was pruned after the note was trashed.
        fs::create_dir_all(&dest_dir)?;
        // The original name may be taken now (another note, or a second restore) — uniquify it.
        let (base, extension) = split_ext(basename(trash_id));
        let leaf = unique_name(base, |name| dest_dir.join(name).exists(), extension)
            .map_err(StoreError::Invalid)?;
        let new_id = join_path(&folder, &leaf);
        let source = self.resolve_within(trash_id)?;
        let target = self.resolve_within(&new_id)?;
        rename_or_copy(&source, &target)?;
        prune_empty_ancestors(&self.root, &self.root.join(TRASH_DIR));
        let meta = fs::metadata(&target)?;
        Ok(NoteMeta {
            id: new_id.clone(),
            title: title_from_file_name(&new_id),
            updated_at: Some(modified_ms(&meta)),
            preview: None,
        })
    }

    fn purge(&self, trash_id: &str) -> StoreResult<()> {
        // A missing trashed note is a no-op (the management view may race a concurrent purge).
        self.remove_from_trash(trash_id)
    }

    fn empty_trash(&self) -> StoreResult<()> {
        // One recursive remove of `.trash/` — atomic and clears any non-note cruft too.
        match fs::remove_dir_all(self.root.join(TRASH_DIR)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn write_attachment(&self, file: AttachmentData) -> StoreResult<String> {
        let attachments = self.root.join(ATTACHMENTS_DIR);
        fs::create_dir_all(&attachments)?;
        let leaf = unique_attachment_name(&file.name, |name| attachments.join(name).exists())
            .map_err(StoreError::Invalid)?;
        let reference = join_path(ATTACHMENTS_DIR, &leaf);
        let target = self.resolve_within(&reference)?;
        write_atomic(&target, &file.bytes)?;
        Ok(reference)
    }

    fn write_attachment_at(&self, reference: &str, bytes: &[u8]) -> StoreResult<()> {
        let target = self.resolve_within(reference)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        write_atomic(&target, bytes)?;
        Ok(())
    }

    fn read_attachment(&self, reference: &str) -> StoreResult<Vec<u8>> {
        let target = self.resolve_within(reference)?;
        match fs::read(&target) {
            Ok(bytes) => Ok(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(StoreError::NotFound {
                    id: reference.to_string(),
                })
            }
            Err(error) => Err(error.into()),
        }
    }

    fn list_attachments(&self) -> StoreResult<Vec<AttachmentMeta>> {
        let folder = self.root.join(ATTACHMENTS_DIR);
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry?;
            let meta = entry.metadata()?;
            if !meta.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            // Skip dotfiles (markers/temps); only real files are attachments.
            if name.starts_with('.') {
                continue;
            }
            out.push(AttachmentMeta {
                ref_: join_path(ATTACHMENTS_DIR, &name),
                name,
                size: meta.len(),
                updated_at: Some(modified_ms(&meta)),
            });
        }
        out.sort_by(|a, b| a.ref_.cmp(&b.ref_));
        Ok(out)
    }

    fn remove_attachment(&self, reference: &str) -> StoreResult<()> {
        // Resolve the ref's own folder + leaf (like read/writeAttachmentAt) so a nested ref removes
        // the right file instead of a same-named one at the Attachments root.
        let target = self.resolve_within(reference)?;
        match fs::remove_file(&target) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn create_folder(&self, parent_path: &str, name: &str) -> StoreResult<String> {
        let segment = sanitize_segment(name);
        let path = join_path(&sanitize_dir(parent_path), &segment);
        // Refuse a name the walk hides (`Attachments`, any dot-name, node_modules): such a folder
        // would exist on disk yet vanish from the tree, silently swallowing the notes inside it.
        if is_reserved_segment(&segment) {
            return Err(StoreError::NameCollision {
                id: path,
                name: segment,
            });
        }
        let folder = self.resolve_within(&path)?;
        fs::create_dir_all(&folder)?;
        // A `.gnkeep` marker keeps the (otherwise empty) folder alive past the auto-prune.
        write_atomic(&folder.join(FOLDER_MARKER), b"")?;
        Ok(path)
    }

    fn remove_folder(&self, path: &str) -> StoreResult<()> {
        let sanitized = sanitize_dir(path);
        if sanitized.is_empty() {
            return Err(StoreError::Invalid(
                "Cannot delete the workspace folder.".to_string(),
            ));
        }
        let folder = self.resolve_within(&sanitized)?;
        match fs::symlink_metadata(&folder) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(StoreError::Invalid(
                    "Cannot delete a folder through a symbolic link or file.".to_string(),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        }
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let mut cleanup: Vec<std::ffi::OsString> = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let is_housekeeping =
                entry.file_type()?.is_file() && (name == FOLDER_MARKER || name == ".DS_Store");
            if is_housekeeping {
                cleanup.push(name);
            } else {
                return Err(StoreError::Invalid(format!(
                    "Cannot delete \u{201c}{path}\u{201d}: it contains \u{201c}{}\u{201d}. Use Reveal in Finder to inspect the folder.",
                    name.to_string_lossy()
                )));
            }
        }
        let result = (|| -> std::io::Result<()> {
            for name in &cleanup {
                match fs::remove_file(folder.join(name)) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            // Never recurse: an entry created after the preflight must prevent deletion.
            fs::remove_dir(&folder)
        })();
        if result.is_err() && cleanup.iter().any(|name| name == FOLDER_MARKER) {
            // Preserve the explicit folder marker if a concurrent write or permission error
            // prevents removal; never recreate a directory another process already removed.
            let _ = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(folder.join(FOLDER_MARKER));
        }
        result.map_err(StoreError::Io)
    }

    fn move_folder(&self, from_path: &str, to_path: &str) -> StoreResult<()> {
        let from = sanitize_dir(from_path);
        let to = sanitize_dir(to_path);
        if from.is_empty() || from == to {
            return Ok(());
        }
        if to == from || to.starts_with(&format!("{from}/")) {
            return Err(StoreError::Invalid(
                "Cannot move a folder into itself".to_string(),
            ));
        }
        // Refuse a destination leaf the walk hides (same reason create_folder rejects these).
        let dest_leaf = basename(&to);
        if is_reserved_segment(dest_leaf) {
            return Err(StoreError::NameCollision {
                id: from,
                name: dest_leaf.to_string(),
            });
        }
        let source = self.resolve_within(&from)?;
        if !source.exists() {
            return Err(StoreError::NotFound { id: from });
        }
        let target = self.resolve_within(&to)?;
        if fs::symlink_metadata(&target).is_ok() {
            return Err(StoreError::NameCollision {
                id: from,
                name: basename(&to).to_string(),
            });
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(&source, &target)?;
        if let Some(parent) = source.parent() {
            prune_empty_ancestors(&self.root, parent);
        }
        Ok(())
    }

    fn list_folders(&self) -> StoreResult<Vec<String>> {
        let mut out = Vec::new();
        collect_folders(&self.root, &self.root, &mut out)?;
        out.sort();
        Ok(out)
    }

    fn list_files(&self) -> StoreResult<Vec<OtherFile>> {
        let walk = self.walk(false)?;
        let mut files: Vec<OtherFile> = walk
            .files
            .iter()
            .map(|id| OtherFile {
                id: id.clone(),
                name: basename(id).to_string(),
            })
            .collect();
        files.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(files)
    }

    fn reveal(&self, rel_path: &str) -> StoreResult<()> {
        let path = self.resolve_within(rel_path)?;
        if !path.exists() {
            return Err(StoreError::NotFound {
                id: rel_path.to_string(),
            });
        }
        #[cfg(target_os = "macos")]
        {
            let status = std::process::Command::new("open")
                .arg("-R")
                .arg(&path)
                .status()?;
            if status.success() {
                Ok(())
            } else {
                Err(StoreError::Other(format!(
                    "Finder could not reveal \"{rel_path}\""
                )))
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Err(StoreError::Other(
                "reveal is only supported on macOS".to_string(),
            ))
        }
    }

    fn stat(&self, id: &str) -> StoreResult<Option<Timestamp>> {
        let path = self.resolve_within(id)?;
        match fs::metadata(&path) {
            Ok(meta) => Ok(Some(modified_ms(&meta))),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn read_metadata(&self) -> StoreResult<NotesMetadata> {
        let path = self.root.join(METADATA_FILENAME);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // No dotfile yet → fresh defaults.
                return Ok(parse_metadata(&Value::Null));
            }
            // A genuine read failure (permissions, I/O) must propagate: swallowing it into empty
            // defaults would let a subsequent write overwrite the real sidecar.
            Err(error) => return Err(error.into()),
        };
        // A present-but-non-UTF-8 sidecar is the desktop's "corrupt" case → fresh defaults. JSON
        // that parses to something unexpected degrades through `parse_metadata`.
        let Ok(text) = String::from_utf8(bytes) else {
            return Ok(parse_metadata(&Value::Null));
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(raw) => Ok(parse_metadata(&raw)),
            Err(_) => Ok(parse_metadata(&Value::Null)),
        }
    }

    fn write_metadata(&self, meta: &NotesMetadata) -> StoreResult<()> {
        let json = metadata_to_json(meta);
        let text = serde_json::to_string_pretty(&json)?;
        write_atomic(&self.root.join(METADATA_FILENAME), text.as_bytes())?;
        Ok(())
    }
}

impl FileSystemNoteStore {
    /// Trashed notes for the trash view: the backend `.trash/` entries enriched with the original
    /// folder + deletion time from the metadata trash registry (the trash view shows title + folder
    /// + age). An entry without a registry record falls back to the file mtime and an empty folder.
    pub fn list_trashed(&self) -> StoreResult<Vec<TrashedNote>> {
        // What the backend can't infer about a `.trash/` file lives in the sidecar registry.
        let mut records: BTreeMap<String, crate::types::TrashEntry> = self
            .read_metadata()?
            .trashed
            .into_iter()
            .map(|entry| (entry.id.clone(), entry))
            .collect();
        let mut out = Vec::new();
        for meta in self.list_trash()? {
            let record = records.remove(&meta.id);
            let original_path = record
                .as_ref()
                .map(|entry| entry.original_path.clone())
                .unwrap_or_default();
            let trashed_at = record
                .as_ref()
                .map(|entry| entry.trashed_at)
                .filter(|trashed_at| *trashed_at > 0)
                .or(meta.updated_at)
                .unwrap_or(0);
            out.push(TrashedNote {
                meta,
                original_path,
                trashed_at,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note_text::{MD_EXT, canonical_body};
    use crate::types::{NoteAppearanceOverride, SortMode, TrashEntry};
    use std::collections::BTreeMap;
    use std::time::Duration;
    use tempfile::TempDir;

    struct Fixture {
        /// Keeps the temporary directory alive for the test's duration.
        _dir: TempDir,
        root: PathBuf,
        store: FileSystemNoteStore,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let store = FileSystemNoteStore::new(dir.path()).expect("open store");
            let root = store.root().to_path_buf();
            Self {
                _dir: dir,
                root,
                store,
            }
        }

        fn path(&self, rel: &str) -> PathBuf {
            self.root.join(rel)
        }

        fn write(&self, rel: &str, content: &str) {
            self.write_bytes(rel, content.as_bytes());
        }

        fn write_bytes(&self, rel: &str, bytes: &[u8]) {
            let path = self.path(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create parent");
            }
            std::fs::write(path, bytes).expect("write file");
        }

        fn read_bytes(&self, rel: &str) -> Vec<u8> {
            std::fs::read(self.path(rel)).expect("read file")
        }

        fn read(&self, rel: &str) -> String {
            String::from_utf8(self.read_bytes(rel)).expect("utf8 file")
        }

        fn exists(&self, rel: &str) -> bool {
            self.path(rel).exists()
        }

        fn mtime(&self, rel: &str) -> Timestamp {
            modified_ms(&std::fs::metadata(self.path(rel)).expect("metadata"))
        }

        fn note_ids(&self) -> Vec<String> {
            let mut ids: Vec<String> = self
                .store
                .list()
                .expect("list")
                .into_iter()
                .map(|meta| meta.id)
                .collect();
            ids.sort();
            ids
        }

        fn folder_paths(&self) -> Vec<String> {
            self.store.list_folders().expect("list folders")
        }

        fn file_ids(&self) -> Vec<String> {
            self.store
                .list_files()
                .expect("list files")
                .into_iter()
                .map(|file| file.id)
                .collect()
        }
    }

    /// Let the filesystem clock advance past the millisecond truncation, so a follow-up write is
    /// guaranteed a distinct mtime.
    fn tick() {
        std::thread::sleep(Duration::from_millis(5));
    }

    fn create(store: &dyn NoteStore, title: &str) -> NoteMeta {
        store
            .create(title, "", MD_EXT, &NoteCreateOptions::default())
            .expect("create")
    }

    fn save(store: &dyn NoteStore, id: &str, body: &str) -> NoteMeta {
        let baseline = store.stat(id).expect("stat").expect("note exists");
        store.save(id, body, baseline).expect("save")
    }

    #[test]
    fn store_is_send_and_sync_and_constructs_from_paths() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<FileSystemNoteStore>();

        let fixture = Fixture::new();
        // `new` takes `impl Into<PathBuf>`: &Path, &PathBuf and PathBuf all work.
        assert!(FileSystemNoteStore::new(fixture.root.as_path()).is_ok());
        assert!(FileSystemNoteStore::new(fixture.root.clone()).is_ok());
        assert!(FileSystemNoteStore::new(&fixture.root).is_ok());
        // A missing folder is reported as such.
        assert!(matches!(
            FileSystemNoteStore::new(fixture.path("does-not-exist")),
            Err(StoreError::MissingFolder(_))
        ));
        assert!(fixture.store.lists_recursively());
    }

    #[test]
    fn recursive_walk_excludes_dotfiles_dot_dirs_node_modules_attachments_and_temps() {
        let fixture = Fixture::new();
        fixture.write("Real.md", "real");
        fixture.write("Work/B.md", "b");
        fixture.write("Work/data.csv", "x");
        fixture.write("Work/Sub/photo.png", "png");
        fixture.write("README", "readme");
        fixture.write("binary.txt", "\u{0}\u{1}\u{2}");
        fixture.write(".obsidian/Secret.md", "secret");
        fixture.write(".hidden.md", "hidden");
        fixture.write(".env", "env");
        fixture.write(".gravity-notes.json", "{}");
        fixture.write("node_modules/pkg/Index.md", "dep");
        fixture.write("Work/node_modules/Nested.md", "dep");
        fixture.write("Attachments/image.png", "img");
        fixture.write("Attachments/Stray.md", "stray");
        fixture.write("Work/Note.md.gn-tmp", "tmp");
        fixture.write("Work/Note.md.rename-tmp", "tmp");

        assert_eq!(fixture.note_ids(), vec!["README", "Real.md", "Work/B.md"]);
        assert_eq!(
            fixture.folder_paths(),
            vec!["Work".to_string(), "Work/Sub".to_string()]
        );
        assert_eq!(
            fixture.file_ids(),
            vec![
                "Work/Sub/photo.png".to_string(),
                "Work/data.csv".to_string(),
                "binary.txt".to_string(),
            ]
        );

        let notes = fixture.store.list().expect("list");
        let real = notes
            .iter()
            .find(|note| note.id == "Real.md")
            .expect("Real");
        assert_eq!(real.title, "Real");
        assert_eq!(real.updated_at, Some(fixture.mtime("Real.md")));
        assert_eq!(real.preview.as_deref(), Some("real"));

        // One snapshot traversal agrees with the three individual readers.
        let snapshot = fixture.store.snapshot().expect("snapshot");
        let mut snapshot_note_ids: Vec<String> =
            snapshot.notes.iter().map(|note| note.id.clone()).collect();
        snapshot_note_ids.sort();
        assert_eq!(snapshot_note_ids, fixture.note_ids());
        assert_eq!(snapshot.folders, fixture.folder_paths());
        assert_eq!(
            snapshot
                .files
                .iter()
                .map(|file| file.id.clone())
                .collect::<Vec<_>>(),
            fixture.file_ids()
        );
        assert_eq!(
            snapshot.files[0].name, "photo.png",
            "OtherFile carries the full filename"
        );
    }

    #[test]
    fn text_files_are_literal_and_markdown_is_canonicalised() {
        let fixture = Fixture::new();
        // Markdown: canonical "blank line at EOF" on disk, trailing newlines stripped on read.
        let meta = create(&fixture.store, "Hello");
        assert_eq!(meta.id, "Hello.md");
        assert_eq!(fixture.read_bytes("Hello.md"), b"\n\n");
        assert_eq!(fixture.store.get("Hello.md").expect("get").content, "");

        let saved = save(&fixture.store, "Hello.md", "body\n\n\n");
        assert_eq!(fixture.read("Hello.md"), canonical_body("body"));
        assert_eq!(fixture.store.get("Hello.md").expect("get").content, "body");
        assert_eq!(saved.updated_at, Some(fixture.mtime("Hello.md")));

        // Plain text: byte-literal, including a BOM and CRLF line endings.
        let content = "\u{feff}# literal *text*\r\n\r\n";
        let txt = fixture
            .store
            .create("note", "", ".txt", &NoteCreateOptions::default())
            .expect("create txt");
        assert_eq!(txt.id, "note.txt");
        assert_eq!(fixture.read_bytes("note.txt"), b"");
        save(&fixture.store, "note.txt", content);
        assert_eq!(fixture.read_bytes("note.txt"), content.as_bytes());
        assert_eq!(fixture.store.get("note.txt").expect("get").content, content);

        let extensionless = fixture
            .store
            .create("money", "", "", &NoteCreateOptions::default())
            .expect("create extensionless");
        save(&fixture.store, &extensionless.id, content);
        assert_eq!(fixture.read_bytes("money"), content.as_bytes());
        assert_eq!(
            fixture.store.get("money").expect("get").content,
            content,
            "an extensionless text file keeps its literal bytes"
        );
    }

    #[test]
    fn plain_text_binary_content_is_rejected_without_touching_the_file() {
        let fixture = Fixture::new();
        let meta = fixture
            .store
            .create("note", "", ".txt", &NoteCreateOptions::default())
            .expect("create");
        save(&fixture.store, "note.txt", "good");
        let baseline = fixture.store.stat("note.txt").unwrap().unwrap();
        let error = fixture.store.save("note.txt", "bad\u{0}", baseline);
        assert!(matches!(error, Err(StoreError::Invalid(_))));
        assert_eq!(fixture.read("note.txt"), "good");
        assert_eq!(meta.id, "note.txt");
    }

    #[test]
    fn save_detects_conflicts_and_missing_notes() {
        let fixture = Fixture::new();
        let meta = create(&fixture.store, "Doc");
        let baseline = meta.updated_at.expect("mtime");

        tick();
        fixture.write("Doc.md", "theirs\n\n");
        let disk = fixture.mtime("Doc.md");
        assert_ne!(disk, baseline);

        match fixture.store.save("Doc.md", "mine", baseline) {
            Err(StoreError::Conflict {
                id,
                disk_updated_at,
            }) => {
                assert_eq!(id, "Doc.md");
                assert_eq!(disk_updated_at, disk);
            }
            other => panic!("expected a conflict, got {other:?}"),
        }
        assert_eq!(
            fixture.store.get("Doc.md").expect("get").content,
            "theirs",
            "a rejected save must not have touched the file"
        );

        tick();
        let ok = fixture
            .store
            .save("Doc.md", "mine", disk)
            .expect("save against the current mtime");
        assert!(ok.updated_at.unwrap() > disk);
        assert_eq!(fixture.store.get("Doc.md").expect("get").content, "mine");

        assert!(matches!(
            fixture.store.save("Gone.md", "x", 0),
            Err(StoreError::NotFound { .. })
        ));
    }

    #[test]
    fn rename_handles_collisions_noops_text_extensions_and_case_only() {
        let fixture = Fixture::new();
        fixture
            .store
            .create("A", "", MD_EXT, &Default::default())
            .unwrap();
        fixture
            .store
            .create("B", "", MD_EXT, &Default::default())
            .unwrap();

        assert!(matches!(
            fixture.store.rename("A.md", "B"),
            Err(StoreError::NameCollision { .. })
        ));
        assert!(fixture.store.stat("A.md").unwrap().is_some());
        assert!(fixture.store.stat("B.md").unwrap().is_some());

        let renamed = fixture.store.rename("A.md", "A2").expect("rename");
        assert_eq!(renamed.id, "A2.md");
        assert_eq!(fixture.store.stat("A.md").unwrap(), None);
        assert!(fixture.store.stat("A2.md").unwrap().is_some());

        // Renaming to the same title is a no-op that still reports the current mtime.
        let same = fixture.store.rename("A2.md", "A2").expect("no-op rename");
        assert_eq!(same.id, "A2.md");
        assert_eq!(same.updated_at, Some(fixture.mtime("A2.md")));
        assert!(fixture.exists("A2.md"));

        // Plain-text renames preserve the extension and reject a format change.
        fixture
            .store
            .create("plain", "", ".txt", &Default::default())
            .unwrap();
        let text = fixture
            .store
            .rename("plain.txt", "renamed")
            .expect("rename txt");
        assert_eq!(text.id, "renamed.txt");
        assert!(matches!(
            fixture.store.rename("renamed.txt", "data.csv"),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            fixture.store.rename("Gone.md", "Whatever"),
            Err(StoreError::NotFound { .. })
        ));

        // Case-only rename goes through `.rename-tmp` so the display case actually changes on a
        // case-insensitive filesystem; no temp file may be left behind.
        fixture
            .store
            .create("note", "", MD_EXT, &Default::default())
            .unwrap();
        let case = fixture
            .store
            .rename("note.md", "Note")
            .expect("case rename");
        assert_eq!(case.id, "Note.md");
        let listed = fixture.note_ids();
        assert!(listed.contains(&"Note.md".to_string()), "{listed:?}");
        assert!(!listed.contains(&"note.md".to_string()), "{listed:?}");
        assert!(!fixture.exists("Note.md.rename-tmp"));
        let names: Vec<String> = std::fs::read_dir(&fixture.root)
            .expect("read root")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert!(names.contains(&"Note.md".to_string()), "{names:?}");
        assert!(
            !names.contains(&"note.md".to_string()),
            "the on-disk display case must actually change: {names:?}"
        );
    }

    #[test]
    fn list_trashed_enriches_from_the_metadata_registry() {
        let fixture = Fixture::new();
        fixture
            .store
            .create("Plan", "Work", MD_EXT, &Default::default())
            .unwrap();
        fixture
            .store
            .create("Other", "Elsewhere", MD_EXT, &Default::default())
            .unwrap();
        let plan = fixture.store.trash("Work/Plan.md").expect("trash");
        let other = fixture.store.trash("Elsewhere/Other.md").expect("trash");

        let mut meta = NotesMetadata::default();
        meta.trashed.push(TrashEntry {
            id: plan.clone(),
            title: "Plan".to_string(),
            original_path: "Work".to_string(),
            trashed_at: 42,
            created: None,
            icon: None,
            appearance: None,
        });
        fixture.store.write_metadata(&meta).expect("write metadata");

        let trashed = fixture.store.list_trashed().expect("list trashed");
        assert_eq!(trashed.len(), 2);
        let plan_row = trashed.iter().find(|row| row.meta.id == plan).unwrap();
        assert_eq!(plan_row.original_path, "Work");
        assert_eq!(plan_row.trashed_at, 42);
        let other_row = trashed.iter().find(|row| row.meta.id == other).unwrap();
        assert_eq!(
            other_row.original_path, "",
            "an unrecorded trash entry has no known original folder"
        );
        assert_eq!(other_row.trashed_at, other_row.meta.updated_at.unwrap_or(0));
    }

    #[test]
    fn move_note_between_folders_collision_and_prune() {
        let fixture = Fixture::new();
        fixture
            .store
            .create("Note", "Inbox", MD_EXT, &Default::default())
            .unwrap();
        fixture
            .store
            .create("Note", "Archive", MD_EXT, &Default::default())
            .unwrap();

        assert!(matches!(
            fixture.store.move_note("Inbox/Note.md", "Archive"),
            Err(StoreError::NameCollision { .. })
        ));
        assert!(fixture.store.stat("Inbox/Note.md").unwrap().is_some());

        save(&fixture.store, "Inbox/Note.md", "keep");
        let moved = fixture
            .store
            .move_note("Inbox/Note.md", "Work")
            .expect("move");
        assert_eq!(moved.id, "Work/Note.md");
        assert_eq!(fixture.store.get("Work/Note.md").unwrap().content, "keep");
        assert_eq!(fixture.store.stat("Inbox/Note.md").unwrap(), None);
        // The source folder was pruned once it became empty.
        assert!(!fixture.folder_paths().contains(&"Inbox".to_string()));

        // Moving into the folder it already lives in is a no-op that reports the mtime.
        let noop = fixture
            .store
            .move_note("Work/Note.md", "Work")
            .expect("no-op move");
        assert_eq!(noop.id, "Work/Note.md");
        assert_eq!(noop.updated_at, Some(fixture.mtime("Work/Note.md")));

        let back = fixture
            .store
            .move_note("Work/Note.md", "")
            .expect("move root");
        assert_eq!(back.id, "Note.md");
        assert!(!fixture.folder_paths().contains(&"Work".to_string()));
        assert!(matches!(
            fixture.store.move_note("Inbox/Ghost.md", "Archive"),
            Err(StoreError::NotFound { .. })
        ));
    }

    #[test]
    fn trash_restore_purge_and_empty_trash() {
        let fixture = Fixture::new();
        fixture
            .store
            .create("Plan", "Work", MD_EXT, &Default::default())
            .unwrap();
        save(&fixture.store, "Work/Plan.md", "body");

        let trash_id = fixture.store.trash("Work/Plan.md").expect("trash");
        assert_eq!(trash_id, ".trash/Plan.md");
        assert!(fixture.note_ids().is_empty());
        // Trashing the last note prunes the now-empty source folder.
        assert!(!fixture.folder_paths().contains(&"Work".to_string()));
        let trash = fixture.store.list_trash().expect("list trash");
        assert_eq!(trash[0].id, ".trash/Plan.md");
        assert_eq!(trash[0].title, "Plan");
        assert!(trash[0].updated_at.is_some());

        // Restore re-creates the original folder and brings the body back.
        let restored = fixture
            .store
            .restore(".trash/Plan.md", "Work")
            .expect("restore");
        assert_eq!(restored.id, "Work/Plan.md");
        assert_eq!(fixture.store.get("Work/Plan.md").unwrap().content, "body");
        assert!(fixture.folder_paths().contains(&"Work".to_string()));
        assert!(fixture.store.list_trash().unwrap().is_empty());
        assert!(!fixture.exists(".trash"));

        // Same-named notes from different folders uniquify inside `.trash/`.
        fixture
            .store
            .create("Note", "A", MD_EXT, &Default::default())
            .unwrap();
        fixture
            .store
            .create("Note", "B", MD_EXT, &Default::default())
            .unwrap();
        assert_eq!(fixture.store.trash("A/Note.md").unwrap(), ".trash/Note.md");
        assert_eq!(
            fixture.store.trash("B/Note.md").unwrap(),
            ".trash/Note 2.md"
        );

        // The original name is taken again at the root: restore resolves the collision.
        fixture
            .store
            .create("Note", "", MD_EXT, &Default::default())
            .unwrap();
        let restored = fixture
            .store
            .restore(".trash/Note.md", "")
            .expect("restore");
        assert_eq!(restored.id, "Note 2.md");

        // Purge one, empty the rest; both are tolerant of missing entries.
        let remaining: Vec<String> = fixture
            .store
            .list_trash()
            .unwrap()
            .into_iter()
            .map(|meta| meta.id)
            .collect();
        assert_eq!(remaining, vec![".trash/Note 2.md".to_string()]);
        fixture.store.purge(".trash/Note 2.md").expect("purge");
        assert!(fixture.store.list_trash().unwrap().is_empty());
        fixture
            .store
            .purge(".trash/Ghost.md")
            .expect("purge missing");
        assert!(fixture.store.empty_trash().is_ok());
        assert!(matches!(
            fixture.store.restore(".trash/Ghost.md", ""),
            Err(StoreError::NotFound { .. })
        ));
        assert!(matches!(
            fixture.store.trash("Gone.md"),
            Err(StoreError::NotFound { .. })
        ));

        // Empty a real trash directory in one go.
        fixture
            .store
            .create("Doomed", "", MD_EXT, &Default::default())
            .unwrap();
        fixture.store.trash("Doomed.md").unwrap();
        fixture.store.empty_trash().unwrap();
        assert!(fixture.store.list_trash().unwrap().is_empty());
        assert!(
            fixture.store.empty_trash().is_ok(),
            "missing trash is a no-op"
        );
    }

    #[test]
    fn folder_create_reserved_names_and_housekeeping_only_removal() {
        let fixture = Fixture::new();
        let archive = fixture
            .store
            .create_folder("", "Archive")
            .expect("create folder");
        assert_eq!(archive, "Archive");
        assert!(fixture.exists("Archive/.gnkeep"));
        assert_eq!(fixture.folder_paths(), vec!["Archive".to_string()]);

        let nested = fixture
            .store
            .create_folder("Archive", "2023")
            .expect("nested folder");
        assert_eq!(nested, "Archive/2023");
        assert!(fixture.exists("Archive/2023/.gnkeep"));
        // Idempotent.
        assert_eq!(
            fixture.store.create_folder("", "Archive").unwrap(),
            "Archive"
        );

        for (parent, name) in [
            ("Work", "Attachments"),
            ("", ".trash"),
            ("", "node_modules"),
            ("", ".hidden"),
        ] {
            assert!(
                matches!(
                    fixture.store.create_folder(parent, name),
                    Err(StoreError::NameCollision { .. })
                ),
                "create_folder({parent:?}, {name:?}) must reject a reserved segment"
            );
        }

        // Housekeeping files are cleaned up; a real file blocks deletion and is preserved.
        fixture.store.create_folder("", "Temp").unwrap();
        fixture.write("Temp/.DS_Store", "finder metadata");
        fixture
            .store
            .remove_folder("Temp")
            .expect("remove housekeeping");
        assert!(!fixture.folder_paths().contains(&"Temp".to_string()));

        fixture.store.create_folder("", "Keep").unwrap();
        fixture.write("Keep/README", "keep me");
        let error = fixture.store.remove_folder("Keep").unwrap_err();
        assert!(error.to_string().contains("Cannot delete"), "{error}");
        assert!(fixture.exists("Keep/.gnkeep"));
        assert!(fixture.exists("Keep/README"));

        assert!(matches!(
            fixture.store.remove_folder(""),
            Err(StoreError::Invalid(_))
        ));
        fixture
            .store
            .remove_folder("NeverExisted")
            .expect("missing is a no-op");
    }

    #[test]
    fn empty_and_implicit_folders_follow_gnkeep_and_prune_rules() {
        let fixture = Fixture::new();
        fixture
            .store
            .create("Deep", "Work/Sub", MD_EXT, &Default::default())
            .unwrap();
        assert_eq!(
            fixture.folder_paths(),
            vec!["Work".to_string(), "Work/Sub".to_string()]
        );
        // Removing the only note prunes the implicitly-created folders.
        fixture.store.remove("Work/Sub/Deep.md").expect("remove");
        assert!(fixture.folder_paths().is_empty());

        // A deliberately-created folder is kept alive by its marker.
        fixture.store.create_folder("", "Marked").unwrap();
        fixture
            .store
            .create("Inside", "Marked", MD_EXT, &Default::default())
            .unwrap();
        fixture.store.remove("Marked/Inside.md").expect("remove");
        assert_eq!(fixture.folder_paths(), vec!["Marked".to_string()]);

        // A marked folder survives a note moving out of it.
        fixture.store.create_folder("", "Moved").unwrap();
        fixture
            .store
            .create("Out", "Moved", MD_EXT, &Default::default())
            .unwrap();
        fixture.store.move_note("Moved/Out.md", "").expect("move");
        assert_eq!(
            fixture.folder_paths(),
            vec!["Marked".to_string(), "Moved".to_string()]
        );
    }

    #[test]
    fn move_folder_rehomes_notes_and_rejects_bad_targets() {
        let fixture = Fixture::new();
        fixture
            .store
            .create("A", "Work/Sub", MD_EXT, &Default::default())
            .unwrap();
        fixture
            .store
            .create("B", "Work", MD_EXT, &Default::default())
            .unwrap();
        fixture.store.create_folder("Work", "Empty").unwrap();

        fixture
            .store
            .move_folder("Work", "Archive")
            .expect("move folder");
        assert_eq!(fixture.note_ids(), vec!["Archive/B.md", "Archive/Sub/A.md"]);
        assert!(
            fixture
                .folder_paths()
                .contains(&"Archive/Empty".to_string())
        );
        assert!(!fixture.folder_paths().contains(&"Work".to_string()));

        fixture
            .store
            .move_folder("Archive", "Renamed")
            .expect("rename folder");
        assert!(fixture.note_ids().contains(&"Renamed/B.md".to_string()));

        // Collision onto an existing destination leaves the source intact.
        fixture
            .store
            .create("X", "Source", MD_EXT, &Default::default())
            .unwrap();
        fixture
            .store
            .create("Y", "Taken", MD_EXT, &Default::default())
            .unwrap();
        assert!(matches!(
            fixture.store.move_folder("Source", "Taken"),
            Err(StoreError::NameCollision { .. })
        ));
        assert!(fixture.store.stat("Source/X.md").unwrap().is_some());

        // Cannot nest a folder inside itself.
        let error = fixture
            .store
            .move_folder("Source", "Source/Nested")
            .unwrap_err();
        assert!(
            error.to_string().to_lowercase().contains("itself"),
            "{error}"
        );

        // A reserved destination leaf is rejected.
        assert!(matches!(
            fixture.store.move_folder("Source", "Attachments"),
            Err(StoreError::NameCollision { .. })
        ));
        assert!(fixture.store.stat("Source/X.md").unwrap().is_some());

        assert!(matches!(
            fixture.store.move_folder("Ghost", "Elsewhere"),
            Err(StoreError::NotFound { .. })
        ));
        // Moving a folder onto itself is a no-op.
        fixture
            .store
            .move_folder("Source", "Source")
            .expect("no-op");
    }

    #[test]
    fn unique_note_names_are_scoped_and_sanitized() {
        let fixture = Fixture::new();
        assert_eq!(create(&fixture.store, "Note").id, "Note.md");
        assert_eq!(create(&fixture.store, "Note").id, "Note 2.md");
        assert_eq!(create(&fixture.store, "Note").id, "Note 3.md");
        assert_eq!(fixture.read_bytes("Note.md"), b"\n\n");

        // Collision numbering is scoped to the target folder.
        let inbox = fixture
            .store
            .create("Note", "Inbox", MD_EXT, &Default::default())
            .unwrap();
        let archive = fixture
            .store
            .create("Note", "Archive", MD_EXT, &Default::default())
            .unwrap();
        let inbox2 = fixture
            .store
            .create("Note", "Inbox", MD_EXT, &Default::default())
            .unwrap();
        assert_eq!(
            [inbox.id, archive.id, inbox2.id],
            [
                "Inbox/Note.md".to_string(),
                "Archive/Note.md".to_string(),
                "Inbox/Note 2.md".to_string()
            ]
        );

        // Numbered plain-text copies.
        let first = fixture
            .store
            .create("note", "", ".txt", &Default::default())
            .unwrap();
        let second = fixture
            .store
            .create("note", "", ".txt", &Default::default())
            .unwrap();
        assert_eq!(
            [first.id, second.id],
            ["note.txt".to_string(), "note 2.txt".to_string()]
        );

        // Unsafe characters are sanitized into a file-name base; empty falls back to Untitled.
        assert_eq!(create(&fixture.store, "a/b:c?").id, "a b c.md");
        assert_eq!(create(&fixture.store, "").id, "Untitled.md");
        assert!(matches!(
            fixture.store.create("x", "", ".csv", &Default::default()),
            Err(StoreError::Invalid(_))
        ));
    }

    #[test]
    fn create_can_require_an_existing_parent_folder() {
        let fixture = Fixture::new();
        let error = fixture
            .store
            .create(
                "Roadmap",
                "Work",
                MD_EXT,
                &NoteCreateOptions {
                    require_existing_folder: true,
                },
            )
            .unwrap_err();
        assert!(matches!(error, StoreError::MissingFolder(folder) if folder == "Work"));
        assert!(!fixture.folder_paths().contains(&"Work".to_string()));

        // By default the parent is created.
        fixture
            .store
            .create("Roadmap", "Work", MD_EXT, &Default::default())
            .unwrap();
        assert!(fixture.exists("Work/Roadmap.md"));

        // An existing required parent works, with collision numbering.
        fixture.store.create_folder("", "Existing").unwrap();
        let meta = fixture
            .store
            .create("Note", "Existing", MD_EXT, &Default::default())
            .unwrap();
        let meta2 = fixture
            .store
            .create(
                "Note",
                "Existing",
                MD_EXT,
                &NoteCreateOptions {
                    require_existing_folder: true,
                },
            )
            .unwrap();
        assert_eq!(meta.id, "Existing/Note.md");
        assert_eq!(meta2.id, "Existing/Note 2.md");
    }

    #[test]
    fn metadata_sidecar_round_trips_and_degrades_on_corruption() {
        let fixture = Fixture::new();
        assert_eq!(
            fixture.store.read_metadata().expect("default metadata"),
            NotesMetadata::default()
        );

        let mut meta = NotesMetadata::default();
        meta.sort = SortMode::Title;
        meta.pinned = vec!["A.md".to_string()];
        meta.created.insert("A.md".to_string(), 5);
        meta.icons.insert("A.md".to_string(), "Star".to_string());
        meta.appearances.insert(
            "A.md".to_string(),
            NoteAppearanceOverride {
                editor_font: Some("serif".to_string()),
                text_width: None,
            },
        );
        meta.active = Some("A.md".to_string());
        meta.trashed.push(TrashEntry {
            id: ".trash/B.md".to_string(),
            title: "B".to_string(),
            original_path: "Work".to_string(),
            trashed_at: 7,
            created: Some(3),
            icon: Some("Star".to_string()),
            appearance: None,
        });
        fixture.store.write_metadata(&meta).expect("write metadata");
        assert_eq!(fixture.store.read_metadata().expect("read metadata"), meta);

        let raw = fixture.read(".gravity-notes.json");
        assert!(raw.contains("\"version\": 1"), "{raw}");
        assert!(raw.contains("\"sort\": \"title\""), "{raw}");
        assert!(
            raw.starts_with("{\n  \""),
            "written as pretty 2-space JSON: {raw}"
        );
        // The sidecar is a dotfile: never listed as a note or a display file.
        assert!(fixture.note_ids().is_empty());
        assert!(fixture.file_ids().is_empty());

        // Corrupt JSON, non-UTF-8 bytes and unexpected JSON all degrade to defaults.
        fixture.write(".gravity-notes.json", "{not json");
        assert_eq!(
            fixture.store.read_metadata().unwrap(),
            NotesMetadata::default()
        );
        fixture.write_bytes(".gravity-notes.json", &[0xff, 0xfe, 0x00]);
        assert_eq!(
            fixture.store.read_metadata().unwrap(),
            NotesMetadata::default()
        );
        fixture.write(".gravity-notes.json", "[]");
        assert_eq!(
            fixture.store.read_metadata().unwrap(),
            NotesMetadata::default()
        );

        // A genuine (non-corruption) read failure propagates instead of silently resetting.
        std::fs::remove_file(fixture.path(".gravity-notes.json")).unwrap();
        std::fs::create_dir(fixture.path(".gravity-notes.json")).unwrap();
        assert!(fixture.store.read_metadata().is_err());
    }

    #[test]
    fn get_all_heads_and_newest_first_ordering() {
        let fixture = Fixture::new();
        let first = create(&fixture.store, "First");
        save(&fixture.store, "First.md", "# First\n\nhello world");
        tick();
        let second = create(&fixture.store, "Second");
        save(&fixture.store, "Second.md", "second body");
        let _ = (first, second);

        let list = fixture.store.list().expect("list");
        assert_eq!(
            list.iter().map(|meta| meta.id.as_str()).collect::<Vec<_>>(),
            vec!["Second.md", "First.md"],
            "newest first"
        );
        assert_eq!(
            list.iter()
                .find(|meta| meta.id == "First.md")
                .and_then(|meta| meta.preview.clone()),
            Some("First hello world".to_string())
        );

        let all = fixture.store.get_all().expect("get all");
        let by_id: BTreeMap<String, String> = all
            .into_iter()
            .map(|note| (note.meta.id, note.content))
            .collect();
        assert_eq!(by_id["First.md"], "# First\n\nhello world");
        assert_eq!(by_id["Second.md"], "second body");

        let heads = fixture
            .store
            .heads(&[
                "First.md".to_string(),
                "Gone.md".to_string(),
                ".hidden.md".to_string(),
                "data.csv".to_string(),
            ])
            .expect("heads");
        assert_eq!(heads.len(), 4);
        assert_eq!(
            heads[0].as_ref().map(|meta| meta.id.as_str()),
            Some("First.md")
        );
        assert_eq!(
            heads[0].as_ref().and_then(|meta| meta.preview.clone()),
            Some("First hello world".to_string())
        );
        assert_eq!(heads[1], None);
        assert_eq!(heads[2], None);
        assert_eq!(heads[3], None, "non-editable files are not notes");

        assert_eq!(
            fixture.store.stat("First.md").unwrap(),
            Some(fixture.mtime("First.md"))
        );
        assert_eq!(fixture.store.stat("Gone.md").unwrap(), None);
        assert!(matches!(
            fixture.store.get("Nope.md"),
            Err(StoreError::NotFound { .. })
        ));
        assert!(fixture.store.probe().unwrap());
    }

    #[test]
    fn probe_reports_false_when_the_folder_disappears() {
        let fixture = Fixture::new();
        assert!(fixture.store.probe().unwrap());
        std::fs::remove_dir_all(&fixture.root).expect("remove root");
        assert!(!fixture.store.probe().unwrap());
    }

    #[test]
    fn get_rejects_binary_files_but_not_binary_display_files() {
        let fixture = Fixture::new();
        fixture.write_bytes("binary", &[0x00, 0x01]);
        let error = fixture.store.get("binary").unwrap_err();
        assert!(error.to_string().contains("binary"), "{error}");
        assert_eq!(
            fixture.store.heads(&["binary".to_string()]).unwrap(),
            vec![None]
        );

        fixture.write("data.csv", "not a note");
        // Display-only files are readable through `get` (the TS backends allow it too).
        assert_eq!(fixture.store.get("data.csv").unwrap().content, "not a note");
        assert!(fixture.file_ids().contains(&"data.csv".to_string()));
    }

    #[test]
    fn attachments_are_uniquely_named_hidden_and_removable_by_ref() {
        let fixture = Fixture::new();
        let first = fixture
            .store
            .write_attachment(AttachmentData {
                name: "cat.png".to_string(),
                bytes: b"a".to_vec(),
            })
            .expect("write attachment");
        let second = fixture
            .store
            .write_attachment(AttachmentData {
                name: "cat.png".to_string(),
                bytes: b"b".to_vec(),
            })
            .expect("write attachment");
        assert_eq!(first, "Attachments/cat.png");
        assert_eq!(second, "Attachments/cat-2.png");
        assert_eq!(
            fixture.store.read_attachment(&second).unwrap(),
            b"b".to_vec()
        );

        // URL-unsafe attachment names are sanitized.
        let cleaned = fixture
            .store
            .write_attachment(AttachmentData {
                name: "my photo (1).png".to_string(),
                bytes: b"c".to_vec(),
            })
            .expect("write attachment");
        assert_eq!(cleaned, "Attachments/my-photo-1.png");

        // Exact-ref writes overwrite (no unique-name resolution).
        fixture
            .store
            .write_attachment_at("Attachments/exact.png", b"v1")
            .expect("write exact");
        assert_eq!(
            fixture
                .store
                .read_attachment("Attachments/exact.png")
                .unwrap(),
            b"v1".to_vec()
        );
        fixture
            .store
            .write_attachment_at("Attachments/exact.png", b"v2")
            .expect("overwrite exact");
        assert_eq!(
            fixture
                .store
                .read_attachment("Attachments/exact.png")
                .unwrap(),
            b"v2".to_vec()
        );

        let listed = fixture.store.list_attachments().expect("list attachments");
        let refs: Vec<&str> = listed.iter().map(|meta| meta.ref_.as_str()).collect();
        assert!(refs.contains(&"Attachments/cat.png"));
        assert!(refs.contains(&"Attachments/cat-2.png"));
        assert!(refs.contains(&"Attachments/exact.png"));
        assert_eq!(
            listed
                .iter()
                .find(|meta| meta.name == "exact.png")
                .map(|meta| meta.size),
            Some(2)
        );

        // The Attachments folder is storage: neither its `.md` strays nor the folder itself show up.
        fixture.write("Attachments/Stray.md", "not a note");
        assert!(fixture.note_ids().is_empty());
        assert!(fixture.folder_paths().is_empty());

        // A nested ref removes exactly the file it names, not a same-named root file.
        fixture
            .store
            .write_attachment_at("Attachments/cat.png", b"root")
            .expect("root cat");
        fixture
            .store
            .write_attachment_at("Attachments/Sub/cat.png", b"nested")
            .expect("nested cat");
        fixture
            .store
            .remove_attachment("Attachments/Sub/cat.png")
            .expect("remove nested");
        assert!(
            fixture
                .store
                .read_attachment("Attachments/Sub/cat.png")
                .is_err()
        );
        assert_eq!(
            fixture
                .store
                .read_attachment("Attachments/cat.png")
                .unwrap(),
            b"root".to_vec()
        );
        // Removing a missing attachment is a no-op.
        fixture
            .store
            .remove_attachment("Attachments/gone.png")
            .expect("remove missing");
    }

    #[test]
    fn paths_are_confined_to_the_workspace() {
        let fixture = Fixture::new();
        for bad in ["../escape.md", "/etc/passwd", "Work/../../escape.md"] {
            assert!(
                matches!(fixture.store.get(bad), Err(StoreError::Invalid(_))),
                "get({bad}) must be refused"
            );
            assert!(matches!(
                fixture.store.write_attachment_at(bad, b"x"),
                Err(StoreError::Invalid(_))
            ));
        }
        assert!(matches!(
            fixture.store.reveal("Gone.md"),
            Err(StoreError::NotFound { .. })
        ));

        // A symlinked folder that escapes the workspace is refused by the filesystem pass.
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().expect("outside");
            std::fs::write(outside.path().join("secret.md"), "secret").unwrap();
            std::os::unix::fs::symlink(outside.path(), fixture.path("Esc")).expect("symlink");
            assert!(matches!(
                fixture.store.get("Esc/secret.md"),
                Err(StoreError::Invalid(_))
            ));
        }
    }

    #[test]
    fn remove_missing_note_is_not_found_and_remove_prunes() {
        let fixture = Fixture::new();
        assert!(matches!(
            fixture.store.remove("Gone.md"),
            Err(StoreError::NotFound { .. })
        ));
        fixture
            .store
            .create("Note", "A/B", MD_EXT, &Default::default())
            .unwrap();
        fixture.store.remove("A/B/Note.md").expect("remove");
        assert!(fixture.folder_paths().is_empty());
    }
}

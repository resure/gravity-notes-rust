//! The storage seam — the Rust face of `NoteStore` from `src/storage/types.ts`.
//!
//! The native app has exactly one backend (a folder of plain files on disk), so the trait is a
//! little leaner than the original's: no in-browser IndexedDB store, no File System Access API.
//! Keeping the seam, though, keeps every consumer backend-agnostic and lets tests run the whole
//! UI layer against an in-memory store.

use crate::types::{
    AttachmentData, AttachmentMeta, Note, NoteCreateOptions, NoteMeta, NotesMetadata, OtherFile,
    StoreSnapshot, Timestamp,
};

pub mod fs_store;
pub mod registry;
pub mod transfer;
pub mod watch;

pub use fs_store::FileSystemNoteStore;

/// Errors shared by every store. The variants mirror the original's `ConflictError`,
/// `NameCollisionError`, `MissingFolderError` and `DOMException` mapping.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The file changed on disk since the caller's baseline.
    #[error("\"{id}\" changed on disk")]
    Conflict {
        id: String,
        disk_updated_at: Timestamp,
    },
    /// The target name is already taken.
    #[error("A note named \"{name}\" already exists")]
    NameCollision { id: String, name: String },
    /// The note/file is gone.
    #[error("not found: {id}")]
    NotFound { id: String },
    /// The folder is unavailable.
    #[error("The folder \u{201c}{0}\u{201d} is unavailable.")]
    MissingFolder(String),
    /// The operation would rewrite a file to something the app cannot represent.
    #[error("{0}")]
    Invalid(String),
    /// Any filesystem failure.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// Anything else.
    #[error("{0}")]
    Other(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

impl StoreError {
    pub fn is_conflict(&self) -> bool {
        matches!(self, StoreError::Conflict { .. })
    }

    pub fn is_not_found(&self) -> bool {
        matches!(self, StoreError::NotFound { .. })
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        StoreError::Invalid(message.into())
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(error: serde_json::Error) -> Self {
        StoreError::Other(format!("json: {error}"))
    }
}

/// The folder-backed note store: every operation the original `NoteStore` exposes that the native
/// app needs. Methods are synchronous; the UI runs them on a background executor.
pub trait NoteStore {
    /// List all notes, typically sorted by most-recently-updated.
    fn list(&self) -> StoreResult<Vec<NoteMeta>>;

    /// Notes + folders + display-only files from a single traversal.
    fn snapshot(&self) -> StoreResult<StoreSnapshot> {
        Ok(StoreSnapshot {
            notes: self.list()?,
            folders: self.list_folders()?,
            files: self.list_files()?,
        })
    }

    /// List rows for just these note ids (`None` for one that is gone), head slice only.
    fn heads(&self, ids: &[String]) -> StoreResult<Vec<Option<NoteMeta>>> {
        ids.iter()
            .map(|id| match self.get(id) {
                Ok(note) => Ok(Some(NoteMeta {
                    preview: Some(crate::note_text::preview_for_file(
                        &note.meta.id,
                        &note.content,
                    )),
                    ..note.meta
                })),
                Err(StoreError::NotFound { .. }) => Ok(None),
                Err(error) => Err(error),
            })
            .collect()
    }

    /// Cheap liveness check: "is this store still readable?".
    fn probe(&self) -> StoreResult<bool> {
        Ok(true)
    }

    /// Load every note with its full content.
    fn get_all(&self) -> StoreResult<Vec<Note>>;

    /// Load a single note's full content.
    fn get(&self, id: &str) -> StoreResult<Note>;

    /// Create a new, empty note with a unique title and return its meta.
    fn create(
        &self,
        title: &str,
        parent_path: &str,
        extension: &str,
        options: &NoteCreateOptions,
    ) -> StoreResult<NoteMeta>;

    /// Persist the body of an existing note using optimistic concurrency.
    fn save(&self, id: &str, content: &str, base_updated_at: Timestamp) -> StoreResult<NoteMeta>;

    /// Rename a note. The id may change (file-backed stores derive it from the file name).
    fn rename(&self, id: &str, next_title: &str) -> StoreResult<NoteMeta>;

    /// Relocate a note into `dest_folder` (`""` = root), keeping its leaf title.
    fn move_note(&self, id: &str, dest_folder: &str) -> StoreResult<NoteMeta>;

    /// Permanently delete a note.
    fn remove(&self, id: &str) -> StoreResult<()>;

    /// Soft-delete a note into `.trash/`, returning its new trash-location id.
    fn trash(&self, id: &str) -> StoreResult<String>;

    /// List every trashed note.
    fn list_trash(&self) -> StoreResult<Vec<NoteMeta>>;

    /// Restore a trashed note into `dest_folder`, resolving name collisions.
    fn restore(&self, trash_id: &str, dest_folder: &str) -> StoreResult<NoteMeta>;

    /// Permanently delete one trashed note; a missing one is a no-op.
    fn purge(&self, trash_id: &str) -> StoreResult<()>;

    /// Permanently delete every trashed note.
    fn empty_trash(&self) -> StoreResult<()>;

    /// Store a binary attachment under `Attachments/`, resolving name collisions.
    fn write_attachment(&self, file: AttachmentData) -> StoreResult<String>;

    /// Write an attachment at an exact `Attachments/<name>` reference, overwriting.
    fn write_attachment_at(&self, reference: &str, bytes: &[u8]) -> StoreResult<()>;

    /// Read an attachment's bytes by its `Attachments/<name>` reference.
    fn read_attachment(&self, reference: &str) -> StoreResult<Vec<u8>>;

    /// List every stored attachment.
    fn list_attachments(&self) -> StoreResult<Vec<AttachmentMeta>>;

    /// Delete an attachment; a missing one is a no-op.
    fn remove_attachment(&self, reference: &str) -> StoreResult<()>;

    /// Create an (initially empty) folder and return its POSIX path.
    fn create_folder(&self, parent_path: &str, name: &str) -> StoreResult<String>;

    /// Remove a folder containing only housekeeping files.
    fn remove_folder(&self, path: &str) -> StoreResult<()>;

    /// Move (or rename) a folder.
    fn move_folder(&self, from_path: &str, to_path: &str) -> StoreResult<()>;

    /// Every folder path (POSIX), for rendering the tree.
    fn list_folders(&self) -> StoreResult<Vec<String>>;

    /// Non-editable files visible alongside notes.
    fn list_files(&self) -> StoreResult<Vec<OtherFile>> {
        Ok(Vec::new())
    }

    /// Reveal a note, folder, or attachment in the OS file manager.
    fn reveal(&self, _rel_path: &str) -> StoreResult<()> {
        Err(StoreError::Other("reveal is unavailable".into()))
    }

    /// Current mtime for a note, or `None` if it no longer exists.
    fn stat(&self, id: &str) -> StoreResult<Option<Timestamp>>;

    /// Read the folder's notes metadata.
    fn read_metadata(&self) -> StoreResult<NotesMetadata>;

    /// Persist the folder's notes metadata.
    fn write_metadata(&self, meta: &NotesMetadata) -> StoreResult<()>;

    /// Whether `list` enumerates notes in every subdirectory.
    fn lists_recursively(&self) -> bool {
        true
    }
}

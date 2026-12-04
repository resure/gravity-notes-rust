//! The workspace data the block editor needs beyond typography.
//!
//! The editor itself is a leaf view: it never reaches into the app's state. Everything it needs to
//! talk to the vault — the attachment store, the note list for `[[wiki links]]`, and the one host
//! callback that follows a link (the shell owns "open or create") — arrives through this struct via
//! [`super::BlockEditor::set_host`]. The app refreshes it from `ensure_block_editor` on every
//! render; `set_host` is a cheap no-op when nothing changed.
//!
//! Deliberately separate from [`super::BlockEditorOptions`]: options are typography/colour and are
//! rebuilt only on style changes, while the host changes whenever the workspace's note set does
//! (a create, a rename, a new attachment) without touching the theme.

use std::rc::Rc;

use gn_core::types::NoteMeta;
use gpui::App;

use crate::storage::Store;

/// Follow a `[[wiki link]]`: `target` is the text between the brackets (`Note`, `Folder/Note`,
/// `Note|display`, `Note#heading`); the shell resolves it to a note, creating one when it does not
/// exist yet.
pub type OpenWikiLinkFn = Rc<dyn Fn(&str, &mut App)>;

/// The workspace context handed to the editor.
#[derive(Clone, Default)]
pub struct BlockEditorHost {
    /// The open workspace's store, for attachment images (read) and inserted/pasted/dropped files
    /// (write). `None` in tests and in a store-less scratch build: images then keep their placeholder
    /// and insert-from-file is unavailable.
    pub store: Option<Store>,
    /// Every note in the workspace (`id` + `title` + `updated_at`): the resolver that decides whether
    /// a chip is broken, and the ranking source for the `[[` suggestion menu.
    pub notes: Vec<NoteMeta>,
    /// The open note's id, so a link never suggests/resolves to the note it is written in.
    pub note_id: String,
    /// Follow a wiki link (⌘-click, or a plain click on a chip): the shell opens the target, creating
    /// the note when missing. `None` disables following.
    pub on_open_wiki: Option<OpenWikiLinkFn>,
}

impl BlockEditorHost {
    /// A stable identity for the store handle (the same `Arc` across frames compares equal).
    pub fn store_id(&self) -> Option<usize> {
        self.store
            .as_ref()
            .map(|store| std::sync::Arc::as_ptr(store) as *const () as usize)
    }

    /// Whether two hosts describe the same workspace data (store + note set + open note). The
    /// callbacks are not compared — the shell builds them fresh each frame.
    pub fn same_data(&self, other: &Self) -> bool {
        self.store_id() == other.store_id()
            && self.note_id == other.note_id
            && self.notes == other.notes
    }
}

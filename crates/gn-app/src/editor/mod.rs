//! Text-editing surfaces for the note pane.
//!
//! `source_editor` is the plain multi-line editor used for the raw Markdown view (⌘⇧;) and for
//! plain-text notes. The block editor and the read-only preview (Milestone 5) live next to it when
//! they land; this module only re-exports so `main.rs` needs a single `mod editor;` line.
//!
//! The widget exposes a wider surface than the current call sites use (plain-text options,
//! syntax-highlighting spans, scroll/undo queries) so the next milestones do not have to touch its
//! internals; `dead_code` stays quiet until those call sites exist.
#![allow(dead_code)]

pub mod source_editor;

#[allow(unused_imports)]
pub use source_editor::{
    Continuation, Selection, SourceEditor, SourceEditorOptions, SourceEditorTheme, SourceSpan,
    TextBuffer, UndoStack,
};

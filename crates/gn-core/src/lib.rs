//! Gravity Notes — domain logic, free of any UI dependency.
//!
//! Everything here is a direct port of the original TypeScript application
//! (`../gravity-notes/src`), module by module. The public surface mirrors the
//! original so the UI layer can be a faithful translation as well.

pub mod block_model;
pub mod clipboard;
pub mod markdown;
pub mod metadata;
pub mod new_files;
pub mod note_text;
pub mod search;
pub mod settings;
pub mod shortcuts;
pub mod storage;
pub mod tree;
pub mod types;
pub mod wiki_links;

pub use types::*;

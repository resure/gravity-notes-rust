//! Zip export / import — the Rust port of `src/storage/transfer.ts`.
//!
//! The export is one `.zip` holding every note (canonical on-disk body shape), a `.gnkeep` marker
//! for each deliberately-empty folder branch, and every attachment at its exact
//! `Attachments/<name>` reference. Import restores that tree into any [`NoteStore`], resolving name
//! collisions the way `create`/`save` do, re-creating empty folders from their markers, writing
//! attachment bytes back under `Attachments/` (never overwriting one that already exists), and
//! sanitizing every path segment so a crafted archive cannot escape the store.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};
use std::path::PathBuf;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::{NoteStore, StoreError, StoreResult};
use crate::note_text::{
    assert_plain_text, basename, dirname, is_attachment_ref, is_editable_file_name,
    is_markdown_file, join_path, sanitize_import_dir, sanitize_segment, split_ext,
    write_note_content, ATTACHMENTS_DIR, FOLDER_MARKER,
};
use crate::types::NoteCreateOptions;

/// Suggested download name for [`export_notes_to_path`].
pub const DEFAULT_EXPORT_FILENAME: &str = "gravity-notes.zip";

/// One archive export: the zip bytes plus how many notes it contains.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExportZip {
    pub zip: Vec<u8>,
    pub count: usize,
}

/// One import source: a picked file's display name (basename) and its bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportSource {
    pub name: String,
    pub bytes: Vec<u8>,
}

fn zip_error(error: zip::result::ZipError) -> StoreError {
    StoreError::Other(format!("zip: {error}"))
}

/// Folders worth an empty-folder marker in an export: folders that hold no notes anywhere beneath
/// them, pruned to the deepest such folders (a kept folder's ancestors get rebuilt automatically
/// when its marker is imported, so one marker per empty branch suffices).
///
/// Pure, so it is unit-testable without a store.
pub fn empty_folder_markers(folders: &[String], note_ids: &[String]) -> Vec<String> {
    let has_notes = |folder: &str| note_ids.iter().any(|id| id.starts_with(&format!("{folder}/")));
    let empty: Vec<String> = folders
        .iter()
        .filter(|folder| !folder.is_empty() && !has_notes(folder))
        .cloned()
        .collect();
    empty
        .iter()
        .filter(|folder| {
            !empty
                .iter()
                .any(|other| other.starts_with(&format!("{folder}/")))
        })
        .cloned()
        .collect()
}

/// Build the export archive: every note body, empty-folder markers, then every attachment.
pub fn build_export_zip(store: &dyn NoteStore) -> StoreResult<ExportZip> {
    let metas = store.list()?;
    // BTreeMap keeps the archive entry order deterministic (notes, markers, attachments interleave
    // only by path; zip readers don't care about order, but reproducible output is nicer).
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut note_ids: Vec<String> = Vec::with_capacity(metas.len());
    for meta in &metas {
        let note = store.get(&meta.id)?;
        let body = write_note_content(&note.meta.id, &note.content).map_err(StoreError::Invalid)?;
        files.insert(note.meta.id.clone(), body.into_bytes());
        note_ids.push(note.meta.id.clone());
    }
    // Preserve deliberately-empty folders, so an export → import roundtrip rebuilds the same tree.
    let folders = store.list_folders()?;
    for folder in empty_folder_markers(&folders, &note_ids) {
        files.insert(format!("{folder}/{FOLDER_MARKER}"), Vec::new());
    }
    // Bundle media attachments at their exact refs, so images survive the roundtrip.
    for attachment in store.list_attachments()? {
        let bytes = store.read_attachment(&attachment.ref_)?;
        files.insert(attachment.ref_, bytes);
    }

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in &files {
        writer.start_file(name.as_str(), options).map_err(zip_error)?;
        writer.write_all(bytes)?;
    }
    let cursor = writer.finish().map_err(zip_error)?;
    Ok(ExportZip {
        zip: cursor.into_inner(),
        count: metas.len(),
    })
}

/// Build the export archive and write it to `path` (creating parent folders). Returns the note count.
pub fn export_notes_to_path(store: &dyn NoteStore, path: impl Into<PathBuf>) -> StoreResult<usize> {
    let export = build_export_zip(store)?;
    let path = path.into();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(&path, &export.zip)?;
    Ok(export.count)
}

/// Decode one imported file's bytes: Markdown tolerates invalid UTF-8 (lossy, like `strFromU8`),
/// plain text must be valid UTF-8 and free of binary control bytes.
fn decode_imported(path: &str, bytes: &[u8]) -> StoreResult<String> {
    if is_markdown_file(path) {
        return Ok(String::from_utf8_lossy(bytes).into_owned());
    }
    let text = String::from_utf8(bytes.to_vec())
        .map_err(|_| StoreError::Invalid(format!("\"{path}\" is not valid UTF-8 text")))?;
    assert_plain_text(&text).map_err(StoreError::Invalid)?;
    Ok(text)
}

/// Import one note: `create` sanitizes the title + folder path, creates the folder if needed and
/// resolves collisions; `save` writes the body. The zip carries no per-note `created` stamp, so
/// import doesn't preserve creation time — `create` stamps each note "now".
fn import_one(
    store: &dyn NoteStore,
    filename: &str,
    content: &str,
    parent_path: &str,
) -> StoreResult<()> {
    let leaf = basename(filename);
    let (title, extension) = split_ext(leaf);
    let meta = store.create(title, parent_path, extension, &NoteCreateOptions::default())?;
    store.save(&meta.id, content, meta.updated_at.unwrap_or(0))?;
    Ok(())
}

/// Import the entries of one zip archive. `existing_attachments` is shared across every archive in
/// one import operation (a ref present there is left as-is; the exact-case ref is the key).
fn import_zip_entries(
    store: &dyn NoteStore,
    bytes: &[u8],
    existing_attachments: &mut BTreeSet<String>,
) -> StoreResult<usize> {
    let mut archive = ZipArchive::new(Cursor::new(bytes.to_vec())).map_err(zip_error)?;
    let mut count = 0;
    for index in 0..archive.len() {
        let (path, is_dir, bytes) = {
            let mut entry = archive.by_index(index).map_err(zip_error)?;
            let path = entry.name().map_err(zip_error)?.into_owned();
            let is_dir = entry.is_dir() || path.ends_with('/');
            let mut bytes = Vec::new();
            if !is_dir {
                entry.read_to_end(&mut bytes)?;
            }
            (path, is_dir, bytes)
        };
        // Directory entries carry no data (the tree is implied by the files inside it).
        if is_dir {
            continue;
        }
        if basename(&path) == FOLDER_MARKER {
            // An empty-folder marker: recreate the folder so the tree survives the roundtrip. It's
            // not a note, so it doesn't count toward the total.
            let dir = sanitize_import_dir(dirname(&path));
            if !dir.is_empty() {
                store.create_folder(dirname(&dir), basename(&dir))?;
            }
            continue;
        }
        if is_attachment_ref(&path) {
            // `is_attachment_ref` only checks the `Attachments/` prefix, so rebuild the ref as a
            // flat, sanitized `Attachments/<name>` — a crafted `Attachments/../x` can't traverse.
            let reference = join_path(ATTACHMENTS_DIR, &sanitize_segment(basename(&path)));
            if !existing_attachments.contains(&reference) {
                store.write_attachment_at(&reference, &bytes)?;
                existing_attachments.insert(reference);
            }
            continue;
        }
        if !is_editable_file_name(&path) {
            continue;
        }
        // Preserve the entry's subfolder path (sanitized: drops `.`/`..`), so a zip exported with
        // nested folders re-imports into the same structure instead of flattening.
        let content = decode_imported(&path, &bytes)?;
        import_one(
            store,
            &path,
            &content,
            &sanitize_import_dir(dirname(&path)),
        )?;
        count += 1;
    }
    Ok(count)
}

/// Import one zip archive into `store`. Returns the number of notes created.
pub fn import_zip(store: &dyn NoteStore, bytes: &[u8]) -> StoreResult<usize> {
    let mut existing: BTreeSet<String> = store
        .list_attachments()?
        .into_iter()
        .map(|attachment| attachment.ref_)
        .collect();
    import_zip_entries(store, bytes, &mut existing)
}

/// Import picked files into `store`: `.zip` archives are expanded, loose editable files become
/// notes, anything else is ignored. Returns the number of notes created.
pub fn import_notes(store: &dyn NoteStore, sources: &[ImportSource]) -> StoreResult<usize> {
    // Don't clobber attachments already in the target: a ref present here is left as-is (an
    // imported note then resolves to the existing file). Comparison is by exact ref.
    let mut existing_attachments: BTreeSet<String> = store
        .list_attachments()?
        .into_iter()
        .map(|attachment| attachment.ref_)
        .collect();
    let mut count = 0;
    for source in sources {
        if source.name.to_lowercase().ends_with(".zip") {
            count += import_zip_entries(store, &source.bytes, &mut existing_attachments)?;
        } else if is_editable_file_name(&source.name) {
            let name = basename(&source.name);
            let content = decode_imported(name, &source.bytes)?;
            import_one(store, name, &content, "")?;
            count += 1;
        }
    }
    Ok(count)
}

/// Read and import picked file paths (the native file-picker flow). Returns the note count.
pub fn import_notes_from_paths(store: &dyn NoteStore, paths: &[PathBuf]) -> StoreResult<usize> {
    let mut sources = Vec::with_capacity(paths.len());
    for path in paths {
        let bytes = std::fs::read(path)?;
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        sources.push(ImportSource { name, bytes });
    }
    import_notes(store, &sources)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::fs_store::FileSystemNoteStore;
    use crate::storage::NoteStore;
    use tempfile::TempDir;

    type Store = FileSystemNoteStore;

    fn temp_store() -> (TempDir, Store) {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = Store::new(dir.path()).expect("open store");
        (dir, store)
    }

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, bytes) in entries {
            writer.start_file(*name, options).expect("start entry");
            writer.write_all(bytes).expect("write entry");
        }
        writer.finish().expect("finish zip").into_inner()
    }

    fn unzip(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
        let mut archive = ZipArchive::new(Cursor::new(bytes.to_vec())).expect("zip");
        let mut out = BTreeMap::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).expect("entry");
            let name = entry.name().expect("name").into_owned();
            let mut body = Vec::new();
            entry.read_to_end(&mut body).expect("read body");
            out.insert(name, body);
        }
        out
    }

    fn keys(map: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
        map.keys().cloned().collect()
    }

    fn save(store: &dyn NoteStore, title: &str, parent: &str, body: &str) -> String {
        let meta = store
            .create(title, parent, ".md", &NoteCreateOptions::default())
            .expect("create");
        let baseline = store.stat(&meta.id).expect("stat").unwrap_or(0);
        store.save(&meta.id, body, baseline).expect("save");
        meta.id
    }

    #[test]
    fn empty_folder_markers_keep_empty_drop_non_empty() {
        assert_eq!(
            empty_folder_markers(
                &["Work".to_string(), "Archive".to_string()],
                &["Work/Note.md".to_string()]
            ),
            vec!["Archive".to_string()]
        );
        assert_eq!(
            empty_folder_markers(
                &["Archive".to_string(), "Archive/2023".to_string()],
                &[]
            ),
            vec!["Archive/2023".to_string()]
        );
    }

    #[test]
    fn export_round_trips_plain_text_bytes() {
        let (_source_dir, source) = temp_store();
        let content = "\u{feff}# literal *text*\r\n\r\nlast\n";
        for extension in [".txt", ""] {
            let meta = source
                .create("plain", "Work", extension, &NoteCreateOptions::default())
                .unwrap();
            let baseline = source.stat(&meta.id).unwrap().unwrap();
            source.save(&meta.id, content, baseline).unwrap();
        }
        let export = build_export_zip(&source).unwrap();
        assert_eq!(export.count, 2);
        let entries = unzip(&export.zip);
        assert_eq!(keys(&entries), vec!["Work/plain", "Work/plain.txt"]);
        assert_eq!(entries["Work/plain.txt"], content.as_bytes().to_vec());

        let (_target_dir, target) = temp_store();
        let imported = import_notes(
            &target,
            &[ImportSource {
                name: "notes.zip".to_string(),
                bytes: export.zip,
            }],
        )
        .unwrap();
        assert_eq!(imported, 2);
        assert_eq!(
            target.get("Work/plain.txt").unwrap().content,
            content,
            "plain text must survive byte-for-byte"
        );
        assert_eq!(target.get("Work/plain").unwrap().content, content);
    }

    #[test]
    fn export_zips_every_note_with_canonical_body() {
        let (_dir, store) = temp_store();
        save(&store, "Alpha", "", "hello alpha");
        save(&store, "Beta", "", "hello beta");
        let export = build_export_zip(&store).unwrap();
        assert_eq!(export.count, 2);
        let entries = unzip(&export.zip);
        assert_eq!(keys(&entries), vec!["Alpha.md", "Beta.md"]);
        assert_eq!(entries["Alpha.md"], b"hello alpha\n\n".to_vec());
    }

    #[test]
    fn export_nests_notes_under_their_folder_paths() {
        let (_dir, store) = temp_store();
        save(&store, "Plan", "Work/Projects", "plan body");
        let entries = unzip(&build_export_zip(&store).unwrap().zip);
        assert_eq!(keys(&entries), vec!["Work/Projects/Plan.md"]);
    }

    #[test]
    fn export_emits_gnkeep_only_for_deepest_empty_folder() {
        let (_dir, store) = temp_store();
        save(&store, "Note", "Work", "work note");
        store.create_folder("", "Archive").unwrap();
        store.create_folder("Archive", "2023").unwrap();
        let entries = unzip(&build_export_zip(&store).unwrap().zip);
        assert_eq!(
            keys(&entries),
            vec!["Archive/2023/.gnkeep", "Work/Note.md"],
            "Work is implied by its note; only the deepest empty branch gets a marker"
        );
        assert!(entries["Archive/2023/.gnkeep"].is_empty());
    }

    #[test]
    fn imports_loose_markdown_files_as_notes() {
        let (_dir, store) = temp_store();
        let count = import_notes(
            &store,
            &[
                ImportSource {
                    name: "Groceries.md".to_string(),
                    bytes: b"# Groceries\n\nmilk".to_vec(),
                },
                ImportSource {
                    name: "Ideas.md".to_string(),
                    bytes: b"ideas here".to_vec(),
                },
            ],
        )
        .unwrap();
        assert_eq!(count, 2);
        let mut titles: Vec<String> = store.list().unwrap().into_iter().map(|m| m.title).collect();
        titles.sort();
        assert_eq!(titles, vec!["Groceries", "Ideas"]);
        assert_eq!(store.get("Groceries.md").unwrap().content, "# Groceries\n\nmilk");
    }

    #[test]
    fn imports_markdown_entries_out_of_a_zip() {
        let (_dir, store) = temp_store();
        let zip = make_zip(&[
            ("export/One.md", b"one body"),
            ("export/Two.md", b"two body"),
            ("export/", b""), // directory entry — must be ignored
        ]);
        let count = import_notes(
            &store,
            &[ImportSource {
                name: "gravity-notes.zip".to_string(),
                bytes: zip,
            }],
        )
        .unwrap();
        assert_eq!(count, 2);
        let mut titles: Vec<String> = store.list().unwrap().into_iter().map(|m| m.title).collect();
        titles.sort();
        assert_eq!(titles, vec!["One", "Two"]);
    }

    #[test]
    fn import_preserves_nested_zip_subfolders() {
        let (_dir, store) = temp_store();
        let zip = make_zip(&[
            ("Work/Projects/Plan.md", b"plan body"),
            ("Work/Note.md", b"work note"),
            ("Top.md", b"top body"),
        ]);
        let count = import_zip(&store, &zip).unwrap();
        assert_eq!(count, 3);
        let mut ids: Vec<String> = store.list().unwrap().into_iter().map(|m| m.id).collect();
        ids.sort();
        assert_eq!(
            ids,
            vec!["Top.md", "Work/Note.md", "Work/Projects/Plan.md"]
        );
        assert_eq!(
            store.get("Work/Projects/Plan.md").unwrap().content,
            "plan body"
        );
    }

    #[test]
    fn import_recreates_empty_folders_without_counting_markers() {
        let (_dir, store) = temp_store();
        let zip = make_zip(&[
            ("Top.md", b"top body"),
            ("Archive/2023/.gnkeep", b""),
        ]);
        let count = import_zip(&store, &zip).unwrap();
        assert_eq!(count, 1, "the marker is not a note");
        assert_eq!(
            store.list_folders().unwrap(),
            vec!["Archive".to_string(), "Archive/2023".to_string()]
        );
    }

    #[test]
    fn export_import_round_trips_content_and_empty_folder() {
        let (_source_dir, source) = temp_store();
        save(&source, "Kept", "", "note body");
        source.create_folder("", "EmptyOnPurpose").unwrap();
        let export = build_export_zip(&source).unwrap();

        let (_target_dir, target) = temp_store();
        import_notes(
            &target,
            &[ImportSource {
                name: "gravity-notes.zip".to_string(),
                bytes: export.zip,
            }],
        )
        .unwrap();
        assert_eq!(
            target.list_folders().unwrap(),
            vec!["EmptyOnPurpose".to_string()]
        );
        assert_eq!(target.get("Kept.md").unwrap().content, "note body");
    }

    #[test]
    fn export_bundles_attachments_at_exact_refs() {
        let (_dir, store) = temp_store();
        save(&store, "Note", "", "![c](Attachments/cat.png)");
        store
            .write_attachment_at("Attachments/cat.png", b"PNGBYTES")
            .unwrap();
        let entries = unzip(&build_export_zip(&store).unwrap().zip);
        assert!(entries.contains_key("Attachments/cat.png"));
        assert_eq!(entries["Attachments/cat.png"], b"PNGBYTES".to_vec());
    }

    #[test]
    fn import_restores_attachment_bytes_and_refs() {
        let (_source_dir, source) = temp_store();
        save(&source, "Note", "", "![c](Attachments/cat.png)");
        source
            .write_attachment_at("Attachments/cat.png", b"PNGBYTES")
            .unwrap();
        let export = build_export_zip(&source).unwrap();

        let (_target_dir, target) = temp_store();
        import_zip(&target, &export.zip).unwrap();
        let refs: Vec<String> = target
            .list_attachments()
            .unwrap()
            .into_iter()
            .map(|a| a.ref_)
            .collect();
        assert_eq!(refs, vec!["Attachments/cat.png".to_string()]);
        assert_eq!(
            target.read_attachment("Attachments/cat.png").unwrap(),
            b"PNGBYTES".to_vec()
        );
        assert!(
            target
                .get("Note.md")
                .unwrap()
                .content
                .contains("Attachments/cat.png")
        );
    }

    #[test]
    fn import_does_not_clobber_an_existing_attachment() {
        let (_dir, store) = temp_store();
        store
            .write_attachment_at("Attachments/cat.png", b"ORIGINAL")
            .unwrap();
        let zip = make_zip(&[("Attachments/cat.png", b"IMPORTED")]);
        import_zip(&store, &zip).unwrap();
        assert_eq!(
            store.read_attachment("Attachments/cat.png").unwrap(),
            b"ORIGINAL".to_vec()
        );
    }

    #[test]
    fn import_sanitizes_traversal_attachment_refs() {
        let (_dir, store) = temp_store();
        let zip = make_zip(&[("Attachments/../evil.png", b"PWNED")]);
        import_zip(&store, &zip).unwrap();
        let refs: Vec<String> = store
            .list_attachments()
            .unwrap()
            .into_iter()
            .map(|a| a.ref_)
            .collect();
        assert_eq!(refs, vec!["Attachments/evil.png".to_string()]);
        assert_eq!(
            store.read_attachment("Attachments/evil.png").unwrap(),
            b"PWNED".to_vec()
        );
        // The note walk never sees a note inside a sibling folder created by the traversal.
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn import_ignores_unsupported_loose_files() {
        let (_dir, store) = temp_store();
        let count = import_notes(
            &store,
            &[
                ImportSource {
                    name: "photo.png".to_string(),
                    bytes: b"PNG".to_vec(),
                },
                ImportSource {
                    name: "note.txt".to_string(),
                    bytes: b"hello".to_vec(),
                },
            ],
        )
        .unwrap();
        assert_eq!(count, 1);
        assert_eq!(store.get("note.txt").unwrap().content, "hello");
    }

    #[test]
    fn import_rejects_binary_plain_text_files() {
        let (_dir, store) = temp_store();
        let result = import_notes(
            &store,
            &[ImportSource {
                name: "bad.txt".to_string(),
                bytes: b"nul\0byte".to_vec(),
            }],
        );
        assert!(result.is_err());
    }

    #[test]
    fn export_notes_to_path_writes_the_archive() {
        let (_dir, store) = temp_store();
        save(&store, "Note", "", "body");
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("nested/export.zip");
        let count = export_notes_to_path(&store, &path).unwrap();
        assert_eq!(count, 1);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(keys(&unzip(&bytes)), vec!["Note.md"]);
    }

    #[test]
    fn import_from_paths_reads_zips_and_loose_files() {
        let (_source_dir, source) = temp_store();
        save(&source, "Inside", "", "inside body");
        let export = build_export_zip(&source).unwrap();
        let picked = tempfile::tempdir().unwrap();
        let zip_path = picked.path().join("gravity-notes.zip");
        std::fs::write(&zip_path, &export.zip).unwrap();
        let loose_path = picked.path().join("Loose.md");
        std::fs::write(&loose_path, b"loose body").unwrap();

        let (_target_dir, target) = temp_store();
        let count = import_notes_from_paths(&target, &[zip_path, loose_path]).unwrap();
        assert_eq!(count, 2);
        assert_eq!(target.get("Inside.md").unwrap().content, "inside body");
        assert_eq!(target.get("Loose.md").unwrap().content, "loose body");
    }
}

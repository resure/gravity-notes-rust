//! Pure folder-tree construction for the sidebar rail — the Rust port of `src/tree.ts`. No I/O, no
//! UI.
//!
//! The rail shows folders ONLY; a folder's notes live in the middle pane ([`notes_in_folder`]). A
//! folder is expandable when it has *subfolders* (notes never appear in the rail). Ordering rule per
//! level: pinned folders first, then unpinned, each sorted by name.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::note_text::{basename, dirname};
use crate::search::text::compare_locale_insensitive;
use crate::types::{NoteMeta, NotesMetadata, OtherFile};

/// One folder row in the rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderRow {
    /// Full POSIX folder path — the id used for pin / collapse / selection.
    pub path: String,
    /// Last path segment, for display.
    pub name: String,
    pub depth: usize,
    pub collapsed: bool,
    pub pinned: bool,
    /// Whether the folder has a *subfolder* (drives the disclosure caret; notes don't count).
    pub has_children: bool,
    /// Count of notes anywhere under this folder (recursive), for the row badge.
    pub note_count: usize,
    /// Non-Markdown files, counted separately from notes.
    pub file_count: usize,
}

/// How the `state` set passed to [`build_folder_tree`] is interpreted — naming which membership the
/// set encodes, so a caller can't pass the wrong polarity without saying so:
///  - [`FolderDisclosureMode::CollapsedSet`] (default, the move picker): expanded-by-default —
///    `state` lists the *collapsed* folders.
///  - [`FolderDisclosureMode::ExpandedSet`] (the rail): collapsed-by-default — `state` lists the
///    *expanded* folders, so any folder not in it (including ones that appear later) starts
///    collapsed. Lets the caller pass its persisted expanded set straight through, with no separate
///    inversion pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FolderDisclosureMode {
    /// `state` lists the collapsed folders (expanded by default).
    #[default]
    CollapsedSet,
    /// `state` lists the expanded folders (collapsed by default).
    ExpandedSet,
}

/// Add `path` and every ancestor it implies to `all` (`Work/Sub/N.md` → `Work/Sub`, `Work`).
fn add_with_ancestors(all: &mut BTreeSet<String>, path: &str) {
    let mut current = path;
    while !current.is_empty() {
        all.insert(current.to_string());
        current = dirname(current);
    }
}

/// Every folder path that should exist for a given set of folders + notes, including the ancestors
/// implied by a nested folder or note path (`Work/Sub/N.md` → `Work`, `Work/Sub`). The complete
/// universe of rail folders — used by [`build_folder_tree`] and by callers that need to invert a
/// collapse set (e.g. "collapsed unless explicitly expanded").
///
/// Returned as a sorted set: the original's insertion-ordered `Set` only affected stable-sort ties,
/// and sibling leaf names are unique, so the order is semantically irrelevant.
pub fn synthesize_folder_paths(folders: &[String], notes: &[NoteMeta]) -> BTreeSet<String> {
    synthesize_with_ids(
        folders,
        notes.iter().map(|note| note.id.as_str()),
        std::iter::empty(),
    )
}

/// [`synthesize_folder_paths`] including non-Markdown file paths (for `build_folder_tree`, which
/// passes `[...notes, ...files]` like the original).
fn synthesize_with_ids<'a>(
    folders: &[String],
    note_ids: impl Iterator<Item = &'a str>,
    file_ids: impl Iterator<Item = &'a str>,
) -> BTreeSet<String> {
    let mut all = BTreeSet::new();
    for folder in folders {
        add_with_ancestors(&mut all, folder);
    }
    for id in note_ids {
        add_with_ancestors(&mut all, dirname(id));
    }
    for id in file_ids {
        add_with_ancestors(&mut all, dirname(id));
    }
    all
}

/// The two tallies per folder: notes *directly* inside it, and notes anywhere beneath it
/// (recursive). Files are tallied separately so they can be displayed separately.
#[derive(Default)]
struct FolderCounts {
    direct_notes: BTreeMap<String, usize>,
    recursive_notes: BTreeMap<String, usize>,
    direct_files: BTreeMap<String, usize>,
    recursive_files: BTreeMap<String, usize>,
}

fn bump(counts: &mut BTreeMap<String, usize>, folder: &str) {
    *counts.entry(folder.to_string()).or_insert(0) += 1;
}

impl FolderCounts {
    fn tally(notes: &[NoteMeta], files: &[OtherFile]) -> Self {
        let mut counts = Self::default();
        for note in notes {
            let own = dirname(&note.id);
            if !own.is_empty() {
                bump(&mut counts.direct_notes, own);
            }
            let mut parent = own;
            while !parent.is_empty() {
                bump(&mut counts.recursive_notes, parent);
                parent = dirname(parent);
            }
        }
        for file in files {
            let own = dirname(&file.id);
            // `own` may be "" for a root-level file; that key is never read (no folder has path "").
            bump(&mut counts.direct_files, own);
            let mut parent = own;
            while !parent.is_empty() {
                bump(&mut counts.recursive_files, parent);
                parent = dirname(parent);
            }
        }
        counts
    }
}

/// Build the visible folder rows. `folders` need not be complete — every ancestor implied by a
/// folder or a note path is synthesized, so no folder is ever orphaned. `mode` names how `state` is
/// read (see [`FolderDisclosureMode`]); `files` are non-Markdown files counted separately.
pub fn build_folder_tree(
    folders: &[String],
    notes: &[NoteMeta],
    metadata: &NotesMetadata,
    state: &HashSet<String>,
    mode: FolderDisclosureMode,
    files: &[OtherFile],
) -> Vec<FolderRow> {
    let pinned: HashSet<&str> = metadata.pinned.iter().map(String::as_str).collect();

    // Every folder path that should exist, including synthesized ancestors.
    let all_folders = synthesize_with_ids(
        folders,
        notes.iter().map(|note| note.id.as_str()),
        files.iter().map(|file| file.id.as_str()),
    );

    // Child folders keyed by parent path ('' = root).
    let mut child_folders: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for folder in &all_folders {
        child_folders
            .entry(dirname(folder).to_string())
            .or_default()
            .push(folder.clone());
    }

    let counts = FolderCounts::tally(notes, files);

    let mut rows = Vec::new();
    emit_level(
        "",
        0,
        &child_folders,
        &pinned,
        mode,
        state,
        &counts,
        &mut rows,
    );
    rows
}

/// Emit one indentation level (pinned first, then by basename), recursing into expanded children.
#[allow(clippy::too_many_arguments)]
fn emit_level(
    parent_path: &str,
    depth: usize,
    child_folders: &BTreeMap<String, Vec<String>>,
    pinned: &HashSet<&str>,
    mode: FolderDisclosureMode,
    state: &HashSet<String>,
    counts: &FolderCounts,
    rows: &mut Vec<FolderRow>,
) {
    let Some(children) = child_folders.get(parent_path) else {
        return;
    };
    let mut level: Vec<&String> = children.iter().collect();
    // Mirrors `Number(pinned.has(b)) - Number(pinned.has(a)) || basename(a).localeCompare(...)`.
    level.sort_by(|a, b| {
        let a_pinned = pinned.contains(a.as_str());
        let b_pinned = pinned.contains(b.as_str());
        b_pinned
            .cmp(&a_pinned)
            .then_with(|| compare_locale_insensitive(basename(a), basename(b)))
    });
    for folder in level {
        let is_collapsed = match mode {
            FolderDisclosureMode::ExpandedSet => !state.contains(folder),
            FolderDisclosureMode::CollapsedSet => state.contains(folder),
        };
        rows.push(FolderRow {
            path: folder.clone(),
            name: basename(folder).to_string(),
            depth,
            collapsed: is_collapsed,
            pinned: pinned.contains(folder.as_str()),
            has_children: child_folders
                .get(folder)
                .map(|children| !children.is_empty())
                .unwrap_or(false),
            // Expanded → just this folder's own notes (its subfolders show their own counts below);
            // collapsed → the recursive rollup that summarizes the hidden subtree.
            note_count: if is_collapsed {
                counts.recursive_notes.get(folder)
            } else {
                counts.direct_notes.get(folder)
            }
            .copied()
            .unwrap_or(0),
            file_count: if is_collapsed {
                counts.recursive_files.get(folder)
            } else {
                counts.direct_files.get(folder)
            }
            .copied()
            .unwrap_or(0),
        });
        if !is_collapsed {
            emit_level(
                folder,
                depth + 1,
                child_folders,
                pinned,
                mode,
                state,
                counts,
                rows,
            );
        }
    }
}

/// The notes shown in the middle pane for a rail selection: `None` (All Notes) → every note;
/// a folder path → only the notes *directly* in it (subfolders are reached via the rail). Order is
/// preserved from the input, so callers pass an already-ordered list.
///
/// Deliberately direct-only, *not* recursive — even though a collapsed folder's rail badge shows the
/// recursive rollup count (see [`build_folder_tree`]'s `note_count`). The two are different by
/// design: the badge summarizes the hidden subtree, while the pane only ever lists a single folder's
/// own notes. Don't "reconcile" these into one recursive count.
pub fn notes_in_folder<'a>(notes: &'a [NoteMeta], folder: Option<&str>) -> Vec<&'a NoteMeta> {
    match folder {
        None => notes.iter().collect(),
        Some(folder) => notes
            .iter()
            .filter(|note| dirname(&note.id) == folder)
            .collect(),
    }
}

/// One destination row in the "Move to…" picker (the `''` root is rendered separately).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoveTargetRow {
    /// Full POSIX folder path.
    pub path: String,
    /// Last path segment, for display.
    pub name: String,
    pub depth: usize,
    /// Has a *subfolder* — drives the disclosure caret (only meaningful unfiltered).
    pub has_children: bool,
    pub collapsed: bool,
    /// The note's current folder: moving there is a no-op, so the row is shown disabled.
    pub disabled: bool,
    /// The folder name matches the active filter — for match highlight + default focus.
    pub matched: bool,
}

/// Folder rows for the "Move to…" picker. Reuses the rail's tree shape (synthesized ancestors,
/// pinned-first ordering), but:
///  - marks the note's `current_folder` `disabled` (moving there is a no-op),
///  - with an empty `query`, respects the picker's own `collapsed` set (a tidy, collapsible tree),
///  - with a `query`, ignores collapse and keeps only folders whose *name* matches (case-insensitive
///    substring) plus their ancestors, so the surviving rows stay a connected, indented tree.
pub fn build_move_targets(
    folders: &[String],
    notes: &[NoteMeta],
    metadata: &NotesMetadata,
    current_folder: &str,
    collapsed: &HashSet<String>,
    query: &str,
) -> Vec<MoveTargetRow> {
    let q = crate::search::text::js_trim(query).to_lowercase();
    let to_target = |row: &FolderRow, matched: bool| MoveTargetRow {
        path: row.path.clone(),
        name: row.name.clone(),
        depth: row.depth,
        // No carets while filtering — the matched subtree is force-shown.
        has_children: if q.is_empty() {
            row.has_children
        } else {
            false
        },
        collapsed: if q.is_empty() { row.collapsed } else { false },
        disabled: row.path == current_folder,
        matched,
    };

    if q.is_empty() {
        return build_folder_tree(
            folders,
            notes,
            metadata,
            collapsed,
            FolderDisclosureMode::CollapsedSet,
            &[],
        )
        .iter()
        .map(|row| to_target(row, false))
        .collect();
    }

    // Fully-expanded tree, then keep matches and their ancestors (for indentation context).
    let full = build_folder_tree(
        folders,
        notes,
        metadata,
        &HashSet::new(),
        FolderDisclosureMode::CollapsedSet,
        &[],
    );
    let matches = |path: &str| basename(path).to_lowercase().contains(q.as_str());
    let mut keep: HashSet<String> = HashSet::new();
    for row in &full {
        if matches(&row.path) {
            let mut parent = row.path.as_str();
            while !parent.is_empty() {
                keep.insert(parent.to_string());
                parent = dirname(parent);
            }
        }
    }
    full.iter()
        .filter(|row| keep.contains(&row.path))
        .map(|row| to_target(row, matches(&row.path)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::SortMode;

    fn note(id: &str) -> NoteMeta {
        NoteMeta {
            id: id.to_string(),
            title: crate::note_text::title_from_file_name(id),
            updated_at: Some(1),
            preview: None,
        }
    }

    fn notes(ids: &[&str]) -> Vec<NoteMeta> {
        ids.iter().map(|id| note(id)).collect()
    }

    fn folders(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn meta(pinned: &[&str]) -> NotesMetadata {
        NotesMetadata {
            sort: SortMode::Title,
            pinned: pinned.iter().map(|item| item.to_string()).collect(),
            ..NotesMetadata::default()
        }
    }

    /// Compact view of the folder rows for assertions: "<indent><name>/".
    fn shape(rows: &[FolderRow]) -> Vec<String> {
        rows.iter()
            .map(|row| format!("{}{}/", "  ".repeat(row.depth), row.name))
            .collect()
    }

    /// Compact view: "<indent><name>" with a "*" when matched and a "!" when disabled.
    fn shape_targets(rows: &[MoveTargetRow]) -> Vec<String> {
        rows.iter()
            .map(|row| {
                format!(
                    "{}{}{}{}",
                    "  ".repeat(row.depth),
                    row.name,
                    if row.matched { "*" } else { "" },
                    if row.disabled { "!" } else { "" }
                )
            })
            .collect()
    }

    // ── synthesizeFolderPaths ────────────────────────────────────────────────────────────────────

    #[test]
    fn synthesizes_every_folder_plus_ancestors_from_folders_and_note_paths() {
        let paths = synthesize_folder_paths(
            &folders(&["Work/Sub"]),
            &notes(&["Personal/Trips/Japan.md"]),
        );
        assert_eq!(
            paths.into_iter().collect::<Vec<_>>(),
            vec!["Personal", "Personal/Trips", "Work", "Work/Sub"]
        );
    }

    #[test]
    fn synthesizes_ancestors_from_a_note_path_alone() {
        let paths = synthesize_folder_paths(&[], &notes(&["A/B/C/Deep.md"]));
        assert_eq!(
            paths.into_iter().collect::<Vec<_>>(),
            vec!["A", "A/B", "A/B/C"]
        );
    }

    // ── buildFolderTree — 'expanded-set' mode (the rail) ─────────────────────────────────────────

    #[test]
    fn expanded_set_mode_treats_state_as_expansions() {
        let rows = build_folder_tree(
            &folders(&["Work", "Work/Sub", "Personal"]),
            &[],
            &meta(&[]),
            &set(&["Work"]),
            FolderDisclosureMode::ExpandedSet,
            &[],
        );
        // Only `Work` is expanded → its subfolder shows; `Personal` stays collapsed (closed caret).
        assert_eq!(shape(&rows), vec!["Personal/", "Work/", "  Sub/"]);
        assert_eq!(
            rows.iter()
                .find(|row| row.name == "Personal")
                .map(|row| row.collapsed),
            Some(true)
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.name == "Work")
                .map(|row| row.collapsed),
            Some(false)
        );
    }

    #[test]
    fn expanded_set_mode_collapses_everything_when_nothing_is_expanded() {
        let rows = build_folder_tree(
            &folders(&["A", "A/B", "C"]),
            &[],
            &meta(&[]),
            &set(&[]),
            FolderDisclosureMode::ExpandedSet,
            &[],
        );
        // Only the roots show; their subfolders stay hidden until expanded.
        assert_eq!(shape(&rows), vec!["A/", "C/"]);
        assert!(rows.iter().all(|row| row.collapsed));
    }

    // ── buildFolderTree ─────────────────────────────────────────────────────────────────────────

    #[test]
    fn counts_files_separately_and_rolls_up_collapsed_subfolders() {
        let files = vec![
            OtherFile {
                id: "Work/README".to_string(),
                name: "README".to_string(),
            },
            OtherFile {
                id: "Work/Sub/report.pdf".to_string(),
                name: "report.pdf".to_string(),
            },
        ];
        let collapsed = build_folder_tree(
            &[],
            &notes(&["Work/Plan.md"]),
            &meta(&[]),
            &set(&[]),
            FolderDisclosureMode::ExpandedSet,
            &files,
        );
        assert_eq!(collapsed[0].path, "Work");
        assert_eq!(collapsed[0].note_count, 1);
        assert_eq!(collapsed[0].file_count, 2);

        let expanded = build_folder_tree(
            &[],
            &notes(&["Work/Plan.md"]),
            &meta(&[]),
            &set(&["Work"]),
            FolderDisclosureMode::ExpandedSet,
            &files,
        );
        assert_eq!(expanded[0].path, "Work");
        assert_eq!(expanded[0].note_count, 1);
        assert_eq!(expanded[0].file_count, 1);
        assert_eq!(expanded[1].path, "Work/Sub");
        assert_eq!(expanded[1].note_count, 0);
        assert_eq!(expanded[1].file_count, 1);
    }

    #[test]
    fn is_empty_when_there_are_no_folders() {
        // Notes alone create no rail rows at the root.
        let rows = build_folder_tree(
            &[],
            &notes(&["A.md", "B.md"]),
            &meta(&[]),
            &set(&[]),
            FolderDisclosureMode::CollapsedSet,
            &[],
        );
        assert_eq!(rows, vec![]);
    }

    #[test]
    fn lists_folders_only_never_notes_and_nests_by_depth() {
        let rows = build_folder_tree(
            &folders(&["A", "A/B", "A/B/C"]),
            &notes(&["A/B/C/Deep.md"]),
            &meta(&[]),
            &set(&[]),
            FolderDisclosureMode::CollapsedSet,
            &[],
        );
        assert_eq!(shape(&rows), vec!["A/", "  B/", "    C/"]);
    }

    #[test]
    fn omits_a_collapsed_folders_subfolders_but_keeps_the_folder() {
        let rows = build_folder_tree(
            &folders(&["A", "A/B"]),
            &[],
            &meta(&[]),
            &set(&["A"]),
            FolderDisclosureMode::CollapsedSet,
            &[],
        );
        assert_eq!(shape(&rows), vec!["A/"]);
        assert!(rows[0].collapsed);
        assert!(rows[0].has_children);
    }

    #[test]
    fn has_children_reflects_subfolders_not_notes() {
        let rows = build_folder_tree(
            &folders(&["Work"]),
            &notes(&["Work/Plan.md"]),
            &meta(&[]),
            &set(&[]),
            FolderDisclosureMode::CollapsedSet,
            &[],
        );
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].has_children); // a note inside is not a rail child
    }

    #[test]
    fn shows_a_deliberately_empty_folder() {
        let rows = build_folder_tree(
            &folders(&["Projects"]),
            &[],
            &meta(&[]),
            &set(&[]),
            FolderDisclosureMode::CollapsedSet,
            &[],
        );
        assert_eq!(shape(&rows), vec!["Projects/"]);
        assert_eq!(rows[0].note_count, 0);
    }

    #[test]
    fn counts_only_direct_notes_when_expanded() {
        let notes = notes(&["A/x.md", "A/B/y.md", "A/B/z.md"]);
        let rows = build_folder_tree(
            &folders(&["A", "A/B"]),
            &notes,
            &meta(&[]),
            &set(&[]),
            FolderDisclosureMode::CollapsedSet,
            &[],
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.path == "A")
                .map(|row| row.note_count),
            Some(1) // just A/x.md
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.path == "A/B")
                .map(|row| row.note_count),
            Some(2)
        );
    }

    #[test]
    fn rolls_the_count_up_recursively_for_a_collapsed_folder() {
        let notes = notes(&["A/x.md", "A/B/y.md", "A/B/z.md"]);
        let rows = build_folder_tree(
            &folders(&["A", "A/B"]),
            &notes,
            &meta(&[]),
            &set(&["A"]),
            FolderDisclosureMode::CollapsedSet,
            &[],
        );
        // A is collapsed, so it summarizes its whole hidden subtree (1 direct + 2 under A/B).
        assert_eq!(
            rows.iter()
                .find(|row| row.path == "A")
                .map(|row| row.note_count),
            Some(3)
        );
    }

    #[test]
    fn orders_each_level_pinned_folders_first_then_by_name() {
        let rows = build_folder_tree(
            &folders(&["Beta", "Alpha", "Gamma"]),
            &[],
            &meta(&["Beta"]),
            &set(&[]),
            FolderDisclosureMode::CollapsedSet,
            &[],
        );
        assert_eq!(shape(&rows), vec!["Beta/", "Alpha/", "Gamma/"]);
    }

    #[test]
    fn synthesizes_missing_ancestor_folders_so_a_nested_folder_is_never_orphaned() {
        let rows = build_folder_tree(
            &[],
            &notes(&["A/B/Note.md"]),
            &meta(&[]),
            &set(&[]),
            FolderDisclosureMode::CollapsedSet,
            &[],
        );
        assert_eq!(shape(&rows), vec!["A/", "  B/"]);
    }

    // ── notesInFolder ───────────────────────────────────────────────────────────────────────────

    fn pane_notes() -> Vec<NoteMeta> {
        notes(&["Root.md", "Work/Plan.md", "Work/Sub/Deep.md"])
    }

    #[test]
    fn notes_in_folder_returns_every_note_for_all_notes() {
        let notes = pane_notes();
        let ids: Vec<String> = notes_in_folder(&notes, None)
            .into_iter()
            .map(|note| note.id.clone())
            .collect();
        assert_eq!(ids, vec!["Root.md", "Work/Plan.md", "Work/Sub/Deep.md"]);
    }

    #[test]
    fn notes_in_folder_returns_only_direct_children() {
        let notes = pane_notes();
        let ids: Vec<String> = notes_in_folder(&notes, Some("Work"))
            .into_iter()
            .map(|note| note.id.clone())
            .collect();
        assert_eq!(ids, vec!["Work/Plan.md"]);
    }

    #[test]
    fn notes_in_folder_returns_root_level_notes_for_the_empty_string_root() {
        let notes = pane_notes();
        let ids: Vec<String> = notes_in_folder(&notes, Some(""))
            .into_iter()
            .map(|note| note.id.clone())
            .collect();
        assert_eq!(ids, vec!["Root.md"]);
    }

    // ── buildMoveTargets ────────────────────────────────────────────────────────────────────────

    fn picker_folders() -> Vec<String> {
        folders(&["Work", "Work/Projects", "Work/Archive", "Personal"])
    }

    #[test]
    fn move_targets_return_the_whole_collapse_respecting_tree_without_a_filter() {
        let rows = build_move_targets(
            &picker_folders(),
            &[],
            &meta(&[]),
            "Personal",
            &set(&[]),
            "",
        );
        // Ordering mirrors the rail: by name per level (Personal < Work); current folder disabled.
        assert_eq!(
            shape_targets(&rows),
            vec!["Personal!", "Work", "  Archive", "  Projects"]
        );
    }

    #[test]
    fn move_targets_respect_the_pickers_own_collapse_set_when_unfiltered() {
        let rows = build_move_targets(&picker_folders(), &[], &meta(&[]), "", &set(&["Work"]), "");
        assert_eq!(shape_targets(&rows), vec!["Personal", "Work"]);
        let work = rows
            .iter()
            .find(|row| row.path == "Work")
            .expect("Work row");
        assert!(work.collapsed);
        assert!(work.has_children);
    }

    #[test]
    fn move_targets_filter_by_folder_name_and_keep_ancestors_for_context() {
        let rows = build_move_targets(&picker_folders(), &[], &meta(&[]), "", &set(&[]), "arch");
        // Work is kept only as the matched Archive's ancestor (not itself a match).
        assert_eq!(shape_targets(&rows), vec!["Work", "  Archive*"]);
    }

    #[test]
    fn move_targets_ignore_collapse_while_filtering() {
        let rows = build_move_targets(
            &picker_folders(),
            &[],
            &meta(&[]),
            "",
            &set(&["Work"]),
            "proj",
        );
        assert_eq!(shape_targets(&rows), vec!["Work", "  Projects*"]);
        // No carets while filtering — the subtree is always expanded.
        assert!(rows.iter().all(|row| !row.has_children));
    }

    #[test]
    fn move_targets_mark_the_current_folder_disabled_even_when_it_matches() {
        let rows = build_move_targets(
            &picker_folders(),
            &[],
            &meta(&[]),
            "Work/Projects",
            &set(&[]),
            "proj",
        );
        let projects = rows
            .iter()
            .find(|row| row.path == "Work/Projects")
            .expect("Projects row");
        assert!(projects.matched);
        assert!(projects.disabled);
    }

    #[test]
    fn move_targets_return_nothing_when_no_folder_name_matches() {
        let rows = build_move_targets(&picker_folders(), &[], &meta(&[]), "", &set(&[]), "zzz");
        assert_eq!(rows, vec![]);
    }
}

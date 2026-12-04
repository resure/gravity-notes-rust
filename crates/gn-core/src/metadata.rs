//! Notes metadata sidecar — the Rust port of `src/storage/metadata.ts`.
//!
//! The sidecar (`.gravity-notes.json`) holds everything about a folder that is not in a note body:
//! sort, pins, created stamps, icons, per-note appearance, the open note, and the trash registry.

use serde_json::{Map, Value};

use crate::types::{
    NoteAppearanceOverride, NoteMeta, NotesMetadata, SortMode, Timestamp, TrashEntry,
};

/// Sidecar file holding the folder's notes metadata.
pub const METADATA_FILENAME: &str = ".gravity-notes.json";

/// Coerce one raw appearance override to well-formed string fields; `None` when nothing survives.
pub fn parse_appearance_override(raw: &Value) -> Option<NoteAppearanceOverride> {
    let obj = raw.as_object()?;
    let mut entry = NoteAppearanceOverride::default();
    if let Some(font) = obj.get("editorFont").and_then(Value::as_str) {
        if !font.is_empty() {
            entry.editor_font = Some(font.to_string());
        }
    }
    if let Some(width) = obj.get("textWidth").and_then(Value::as_str) {
        if !width.is_empty() {
            entry.text_width = Some(width.to_string());
        }
    }
    if entry.is_empty() { None } else { Some(entry) }
}

fn parse_trash_entry(raw: &Value) -> Option<TrashEntry> {
    let obj = raw.as_object()?;
    let id = obj.get("id").and_then(Value::as_str)?;
    if id.is_empty() {
        return None;
    }
    Some(TrashEntry {
        id: id.to_string(),
        title: obj
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        original_path: obj
            .get("originalPath")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        trashed_at: obj.get("trashedAt").and_then(Value::as_i64).unwrap_or(0),
        created: obj.get("created").and_then(Value::as_i64),
        icon: obj
            .get("icon")
            .and_then(Value::as_str)
            .map(ToString::to_string),
        appearance: obj.get("appearance").and_then(parse_appearance_override),
    })
}

/// Tolerant parse: coerce anything unexpected to defaults; never fails.
pub fn parse_metadata(raw: &Value) -> NotesMetadata {
    let Some(obj) = raw.as_object() else {
        return NotesMetadata::default();
    };
    match obj.get("version").and_then(Value::as_i64) {
        Some(version) if version >= 1 => {}
        _ => return NotesMetadata::default(),
    }

    let sort = obj
        .get("sort")
        .and_then(Value::as_str)
        .and_then(SortMode::parse)
        .unwrap_or_default();
    let pinned = obj
        .get("pinned")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let created = parse_id_record(obj.get("created"), |value| value.as_i64());
    let icons = parse_id_record(obj.get("icons"), |value| {
        value.as_str().map(ToString::to_string)
    });
    let appearances = parse_id_record(obj.get("appearances"), parse_appearance_override);
    let active = obj
        .get("active")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let trashed = obj
        .get("trashed")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(parse_trash_entry).collect())
        .unwrap_or_default();
    NotesMetadata {
        version: 1,
        sort,
        pinned,
        created,
        icons,
        appearances,
        active,
        trashed,
    }
}

fn parse_id_record<T>(
    raw: Option<&Value>,
    parse: impl Fn(&Value) -> Option<T>,
) -> std::collections::BTreeMap<String, T> {
    let mut out = std::collections::BTreeMap::new();
    let Some(obj) = raw.and_then(Value::as_object) else {
        return out;
    };
    for (id, value) in obj {
        if let Some(parsed) = parse(value) {
            out.insert(id.clone(), parsed);
        }
    }
    out
}

/// Serialize the sidecar with the exact field order/spelling the TypeScript app writes.
pub fn metadata_to_json(meta: &NotesMetadata) -> Value {
    let mut obj = Map::new();
    obj.insert("version".into(), Value::from(meta.version));
    obj.insert("sort".into(), Value::from(meta.sort.as_str()));
    obj.insert(
        "pinned".into(),
        Value::Array(meta.pinned.iter().cloned().map(Value::String).collect()),
    );
    obj.insert(
        "created".into(),
        Value::Object(
            meta.created
                .iter()
                .map(|(id, time)| (id.clone(), Value::from(*time)))
                .collect(),
        ),
    );
    obj.insert(
        "icons".into(),
        Value::Object(
            meta.icons
                .iter()
                .map(|(id, icon)| (id.clone(), Value::String(icon.clone())))
                .collect(),
        ),
    );
    obj.insert(
        "appearances".into(),
        Value::Object(
            meta.appearances
                .iter()
                .map(|(id, entry)| {
                    (
                        id.clone(),
                        serde_json::to_value(entry).unwrap_or(Value::Null),
                    )
                })
                .collect(),
        ),
    );
    obj.insert(
        "active".into(),
        meta.active
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "trashed".into(),
        Value::Array(
            meta.trashed
                .iter()
                .map(|entry| serde_json::to_value(entry).unwrap_or(Value::Null))
                .collect(),
        ),
    );
    Value::Object(obj)
}

pub fn with_sort_mode(meta: &NotesMetadata, sort: SortMode) -> NotesMetadata {
    NotesMetadata {
        sort,
        ..meta.clone()
    }
}

pub fn with_pin_toggled(meta: &NotesMetadata, id: &str) -> NotesMetadata {
    let mut next = meta.clone();
    if let Some(pos) = next.pinned.iter().position(|p| p == id) {
        next.pinned.remove(pos);
    } else {
        next.pinned.push(id.to_string());
    }
    next
}

pub fn with_active(meta: &NotesMetadata, id: Option<&str>) -> NotesMetadata {
    NotesMetadata {
        active: id.map(ToString::to_string),
        ..meta.clone()
    }
}

pub fn with_created_stamp(meta: &NotesMetadata, id: &str, created: Timestamp) -> NotesMetadata {
    if meta.created.contains_key(id) {
        return meta.clone();
    }
    let mut next = meta.clone();
    next.created.insert(id.to_string(), created);
    next
}

pub fn with_icon(meta: &NotesMetadata, id: &str, icon: &str) -> NotesMetadata {
    let mut next = meta.clone();
    if icon.is_empty() {
        next.icons.remove(id);
        return next;
    }
    if next.icons.get(id).map(String::as_str) == Some(icon) {
        return next;
    }
    next.icons.insert(id.to_string(), icon.to_string());
    next
}

pub fn with_note_appearance(
    meta: &NotesMetadata,
    id: &str,
    appearance: &NoteAppearanceOverride,
) -> NotesMetadata {
    let entry = NoteAppearanceOverride {
        editor_font: appearance
            .editor_font
            .clone()
            .filter(|value| !value.is_empty()),
        text_width: appearance
            .text_width
            .clone()
            .filter(|value| !value.is_empty()),
    };
    let mut next = meta.clone();
    if entry.is_empty() {
        next.appearances.remove(id);
        return next;
    }
    next.appearances.insert(id.to_string(), entry);
    next
}

/// The live note id a trash entry restores to.
pub fn trash_entry_original_id(entry: &TrashEntry) -> String {
    let leaf = format!("{}.md", entry.title);
    if entry.original_path.is_empty() {
        leaf
    } else {
        format!("{}/{}", entry.original_path, leaf)
    }
}

pub fn with_trashed_appearance(
    meta: &NotesMetadata,
    original_id: &str,
    appearance: &NoteAppearanceOverride,
) -> NotesMetadata {
    let entry = NoteAppearanceOverride {
        editor_font: appearance
            .editor_font
            .clone()
            .filter(|value| !value.is_empty()),
        text_width: appearance
            .text_width
            .clone()
            .filter(|value| !value.is_empty()),
    };
    if entry.is_empty() {
        return meta.clone();
    }
    let mut changed = false;
    let mut next = meta.clone();
    for item in &mut next.trashed {
        if trash_entry_original_id(item) == original_id && item.appearance.is_none() {
            item.appearance = Some(entry.clone());
            changed = true;
        }
    }
    if changed { next } else { meta.clone() }
}

pub fn with_renamed(meta: &NotesMetadata, old_id: &str, new_id: &str) -> NotesMetadata {
    if old_id == new_id {
        return meta.clone();
    }
    let mut next = meta.clone();
    for pin in &mut next.pinned {
        if pin == old_id {
            *pin = new_id.to_string();
        }
    }
    move_key(&mut next.created, old_id, new_id);
    move_key(&mut next.icons, old_id, new_id);
    move_key(&mut next.appearances, old_id, new_id);
    if next.active.as_deref() == Some(old_id) {
        next.active = Some(new_id.to_string());
    }
    next
}

fn move_key<T: Clone>(map: &mut std::collections::BTreeMap<String, T>, old_id: &str, new_id: &str) {
    if let Some(value) = map.remove(old_id) {
        map.insert(new_id.to_string(), value);
    }
}

/// Re-prefix every id/path that is `from` or sits under `from/` so it lives under `to` instead.
pub fn with_reprefixed(meta: &NotesMetadata, from: &str, to: &str) -> NotesMetadata {
    if from == to || from.is_empty() {
        return meta.clone();
    }
    let prefix = format!("{from}/");
    let remap = |id: &str| -> String {
        if id == from || id.starts_with(&prefix) {
            format!("{to}{}", &id[from.len()..])
        } else {
            id.to_string()
        }
    };
    let mut next = meta.clone();
    next.pinned = next.pinned.iter().map(|id| remap(id)).collect();
    next.created = next
        .created
        .iter()
        .map(|(id, time)| (remap(id), *time))
        .collect();
    next.icons = next
        .icons
        .iter()
        .map(|(id, icon)| (remap(id), icon.clone()))
        .collect();
    next.appearances = next
        .appearances
        .iter()
        .map(|(id, entry)| (remap(id), entry.clone()))
        .collect();
    next.active = next.active.as_deref().map(remap);
    for entry in &mut next.trashed {
        entry.original_path = remap(&entry.original_path);
    }
    next
}

pub fn with_removed(meta: &NotesMetadata, id: &str) -> NotesMetadata {
    let mut next = meta.clone();
    next.pinned.retain(|pin| pin != id);
    next.created.remove(id);
    next.icons.remove(id);
    next.appearances.remove(id);
    if next.active.as_deref() == Some(id) {
        next.active = None;
    }
    next
}

pub fn with_trashed(meta: &NotesMetadata, original_id: &str, entry: TrashEntry) -> NotesMetadata {
    let mut next = with_removed(meta, original_id);
    next.trashed.retain(|item| item.id != entry.id);
    next.trashed.insert(0, entry);
    next
}

pub fn without_trash_entry(meta: &NotesMetadata, trash_id: &str) -> NotesMetadata {
    let mut next = meta.clone();
    next.trashed.retain(|item| item.id != trash_id);
    next
}

pub fn with_trash_emptied(meta: &NotesMetadata) -> NotesMetadata {
    let mut next = meta.clone();
    next.trashed.clear();
    next
}

/// Drop pinned/created entries whose id is no longer a live file; null a dead active.
pub fn reconcile(meta: &NotesMetadata, live_ids: &[String], recursive: bool) -> NotesMetadata {
    let live: std::collections::HashSet<&str> = live_ids.iter().map(String::as_str).collect();
    let keep = |id: &str| live.contains(id) || (!recursive && id.contains('/'));
    let mut next = meta.clone();
    next.pinned.retain(|id| keep(id));
    next.created.retain(|id, _| keep(id));
    next.icons.retain(|id, _| keep(id));
    next.appearances.retain(|id, _| keep(id));
    if let Some(active) = &next.active {
        if !keep(active) {
            next.active = None;
        }
    }
    next
}

/// Pure ordering: pinned notes first, each group sorted by the active sort.
pub fn order_notes(notes: Vec<NoteMeta>, meta: &NotesMetadata) -> Vec<NoteMeta> {
    let pinned: std::collections::HashSet<&str> = meta.pinned.iter().map(String::as_str).collect();
    let created = meta.created.clone();
    let sort = meta.sort;
    let by_sort = |a: &NoteMeta, b: &NoteMeta| -> std::cmp::Ordering {
        match sort {
            SortMode::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
            SortMode::TitleDesc => b.title.to_lowercase().cmp(&a.title.to_lowercase()),
            SortMode::Created => created_of(b, &created).cmp(&created_of(a, &created)),
            SortMode::Updated => (b.updated_at.unwrap_or(0)).cmp(&(a.updated_at.unwrap_or(0))),
        }
    };
    let (mut pins, mut rest): (Vec<_>, Vec<_>) = notes
        .into_iter()
        .partition(|note| pinned.contains(note.id.as_str()));
    pins.sort_by(by_sort);
    rest.sort_by(by_sort);
    pins.extend(rest);
    pins
}

fn created_of(
    note: &NoteMeta,
    created: &std::collections::BTreeMap<String, Timestamp>,
) -> Timestamp {
    created
        .get(&note.id)
        .copied()
        .or(note.updated_at)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tolerant_parse_of_junk() {
        for raw in [
            json!(null),
            json!(42),
            json!("x"),
            json!([]),
            json!({"version": 0}),
        ] {
            assert_eq!(parse_metadata(&raw), NotesMetadata::default());
        }
    }

    #[test]
    fn parse_keeps_future_fields_it_recognizes() {
        let raw = json!({
            "version": 2,
            "sort": "title",
            "pinned": ["A.md", 7],
            "created": {"A.md": 100, "bad": "x"},
            "icons": {"A.md": "Star"},
            "appearances": {"A.md": {"editorFont": "serif", "textWidth": ""}},
            "active": "A.md",
            "trashed": [
                {"id": ".trash/A.md", "title": "A", "originalPath": "Work",
                 "trashedAt": 5, "created": 9},
                {"id": ""}
            ]
        });
        let meta = parse_metadata(&raw);
        assert_eq!(meta.sort, SortMode::Title);
        assert_eq!(meta.pinned, vec!["A.md"]);
        assert_eq!(meta.created.get("A.md"), Some(&100));
        assert!(!meta.created.contains_key("bad"));
        assert_eq!(meta.icons.get("A.md").map(String::as_str), Some("Star"));
        assert_eq!(
            meta.appearances
                .get("A.md")
                .and_then(|a| a.editor_font.clone()),
            Some("serif".to_string())
        );
        assert_eq!(meta.active.as_deref(), Some("A.md"));
        assert_eq!(meta.trashed.len(), 1);
        assert_eq!(meta.trashed[0].original_path, "Work");
        assert_eq!(meta.trashed[0].created, Some(9));
    }

    #[test]
    fn round_trip_through_json() {
        let mut meta = NotesMetadata::default();
        meta.pinned = vec!["A.md".into()];
        meta.created.insert("A.md".into(), 1);
        meta.icons.insert("A.md".into(), "⭐".into());
        meta.appearances.insert(
            "A.md".into(),
            NoteAppearanceOverride {
                editor_font: Some("serif".into()),
                text_width: None,
            },
        );
        meta.active = Some("A.md".into());
        meta.trashed.push(TrashEntry {
            id: ".trash/A.md".into(),
            title: "A".into(),
            original_path: "Work".into(),
            trashed_at: 2,
            created: Some(1),
            icon: None,
            appearance: None,
        });
        let json = metadata_to_json(&meta);
        assert_eq!(parse_metadata(&json), meta);
        assert_eq!(json["active"], json!("A.md"));
        assert_eq!(json["appearances"]["A.md"]["editorFont"], json!("serif"));
    }

    #[test]
    fn rename_and_remove_and_reprefix() {
        let mut meta = NotesMetadata::default();
        meta.pinned = vec!["Work/A.md".into()];
        meta.created.insert("Work/A.md".into(), 1);
        meta.active = Some("Work/A.md".into());
        let renamed = with_renamed(&meta, "Work/A.md", "Work/B.md");
        assert_eq!(renamed.pinned, vec!["Work/B.md"]);
        assert_eq!(renamed.active.as_deref(), Some("Work/B.md"));
        let reprefixed = with_reprefixed(&renamed, "Work", "Archive");
        assert_eq!(reprefixed.pinned, vec!["Archive/B.md"]);
        assert!(reprefixed.created.contains_key("Archive/B.md"));
        let removed = with_removed(&reprefixed, "Archive/B.md");
        assert!(removed.pinned.is_empty());
        assert!(removed.active.is_none());
    }

    #[test]
    fn order_notes_pins_first() {
        let mut meta = NotesMetadata::default();
        meta.pinned = vec!["B.md".into()];
        let notes = vec![
            NoteMeta {
                id: "A.md".into(),
                title: "A".into(),
                updated_at: Some(3),
                preview: None,
            },
            NoteMeta {
                id: "B.md".into(),
                title: "B".into(),
                updated_at: Some(1),
                preview: None,
            },
            NoteMeta {
                id: "C.md".into(),
                title: "C".into(),
                updated_at: Some(5),
                preview: None,
            },
        ];
        let ordered = order_notes(notes, &meta);
        assert_eq!(ordered[0].id, "B.md");
        assert_eq!(ordered[1].id, "C.md");
        assert_eq!(ordered[2].id, "A.md");
    }

    #[test]
    fn reconcile_keeps_nested_ids_for_non_recursive_backends() {
        let mut meta = NotesMetadata::default();
        meta.pinned = vec!["Work/A.md".into(), "B.md".into()];
        let live = vec!["B.md".to_string()];
        let reconciled = reconcile(&meta, &live, false);
        assert_eq!(reconciled.pinned, vec!["Work/A.md", "B.md"]);
        let pruned = reconcile(&meta, &live, true);
        assert_eq!(pruned.pinned, vec!["B.md"]);
    }
}

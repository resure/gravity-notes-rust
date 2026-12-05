//! Callout kinds — Obsidian's `[!kind]` vocabulary and the picker's entries.
//!
//! Ported from `blockEditor/callouts.ts` and the `picker.kind === 'callout'` branch of
//! `Editor.tsx`. A callout's kind is written in the file (`> [!warning]`, or a YFM
//! `{% note warning %}` container), so the icon is not a property of the block: it is what the app
//! draws for the word the file already names. The picker therefore edits the kind, and an unknown
//! kind keeps its name and the default icon instead of being rewritten.
//!
//! Everything here is pure so the list/labels/aliases are unit tested without a window.

/// One entry of the callout-kind picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalloutKind {
    /// The word inside `[!…]` — what reaches disk.
    pub kind: &'static str,
    pub label: &'static str,
    /// The emoji the callout's icon column draws.
    pub icon: &'static str,
}

/// The kinds the picker offers — `CALLOUT_KINDS` in `callouts.ts`, entry for entry, in order.
pub const CALLOUT_KINDS: [CalloutKind; 11] = [
    CalloutKind {
        kind: "note",
        label: "Note",
        icon: "\u{1f4dd}",
    },
    CalloutKind {
        kind: "info",
        label: "Info",
        icon: "\u{2139}\u{fe0f}",
    },
    CalloutKind {
        kind: "tip",
        label: "Tip",
        icon: "\u{1f4a1}",
    },
    CalloutKind {
        kind: "success",
        label: "Success",
        icon: "\u{2705}",
    },
    CalloutKind {
        kind: "question",
        label: "Question",
        icon: "\u{2753}",
    },
    CalloutKind {
        kind: "warning",
        label: "Warning",
        icon: "\u{26a0}\u{fe0f}",
    },
    CalloutKind {
        kind: "failure",
        label: "Failure",
        icon: "\u{274c}",
    },
    CalloutKind {
        kind: "danger",
        label: "Danger",
        icon: "\u{1f6d1}",
    },
    CalloutKind {
        kind: "bug",
        label: "Bug",
        icon: "\u{1f41e}",
    },
    CalloutKind {
        kind: "example",
        label: "Example",
        icon: "\u{1f4cb}",
    },
    CalloutKind {
        kind: "quote",
        label: "Quote",
        icon: "\u{1f4ac}",
    },
];

/// The default icon for a kind this app does not list (`calloutIcon`'s fallback).
pub const DEFAULT_CALLOUT_ICON: &str = "\u{1f4a1}";

/// Obsidian's aliases, so a file written there draws the icon its author meant.
fn alias(name: &str) -> Option<&'static str> {
    Some(match name {
        "abstract" | "summary" | "tldr" => "note",
        "todo" => "info",
        "hint" | "important" => "tip",
        "check" | "done" => "success",
        "help" | "faq" => "question",
        "caution" | "attention" => "warning",
        "fail" | "missing" => "failure",
        "error" => "danger",
        "cite" => "quote",
        _ => return None,
    })
}

/// The listed kind a stored word resolves to (`resolve`): aliases folded, case-insensitively.
fn resolve(kind: Option<&str>) -> Option<&'static CalloutKind> {
    let name = kind.unwrap_or("note").to_ascii_lowercase();
    let resolved = alias(&name).unwrap_or(name.as_str());
    CALLOUT_KINDS.iter().find(|item| item.kind == resolved)
}

/// The emoji a callout kind draws (`calloutIcon`); an unknown kind keeps the default icon.
pub fn icon(kind: Option<&str>) -> &'static str {
    resolve(kind).map_or(DEFAULT_CALLOUT_ICON, |item| item.icon)
}

/// One row the picker draws: what applying it stores, and its label/icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickerItem {
    pub value: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
}

/// The extra row YFM-note callouts get: the containers' vocabulary includes `alert`, which the
/// Markdown callout list does not (`Editor.tsx`'s inline `{value: 'alert', label: 'Alert', …}`).
const ALERT_ITEM: PickerItem = PickerItem {
    value: "alert",
    label: "Alert",
    icon: "\u{26a0}\u{fe0f}",
};

/// The rows the callout-kind picker shows for a block.
///
/// A YFM `{% note … %}` container only understands `info`/`tip`/`warning`/`alert`, so its picker
/// offers exactly those (`Editor.tsx`'s subset); a Markdown `> [!kind]` callout offers the full
/// Obsidian list.
pub fn picker_items(yfm_note: bool) -> Vec<PickerItem> {
    if yfm_note {
        let mut items: Vec<PickerItem> = CALLOUT_KINDS
            .iter()
            .filter(|item| matches!(item.kind, "info" | "tip" | "warning"))
            .map(|item| PickerItem {
                value: item.kind,
                label: item.label,
                icon: item.icon,
            })
            .collect();
        items.push(ALERT_ITEM);
        items
    } else {
        CALLOUT_KINDS
            .iter()
            .map(|item| PickerItem {
                value: item.kind,
                label: item.label,
                icon: item.icon,
            })
            .collect()
    }
}

/// The picker's highlighted row for a current kind: an exact row (which covers the YFM-only
/// `alert`), else the listed entry the stored word's alias folds to, else the first row.
pub fn current_index(items: &[PickerItem], current: Option<&str>) -> usize {
    let Some(current) = current else {
        return 0;
    };
    let name = current.to_ascii_lowercase();
    let resolved = alias(&name).unwrap_or(name.as_str());
    items
        .iter()
        .position(|item| item.value.eq_ignore_ascii_case(resolved))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_listed_in_the_originals_order() {
        let values: Vec<&str> = CALLOUT_KINDS.iter().map(|item| item.kind).collect();
        assert_eq!(
            values,
            [
                "note", "info", "tip", "success", "question", "warning", "failure", "danger",
                "bug", "example", "quote"
            ]
        );
        let labels: Vec<&str> = CALLOUT_KINDS.iter().map(|item| item.label).collect();
        assert_eq!(labels[0], "Note");
        assert_eq!(labels[5], "Warning");
        assert_eq!(labels[10], "Quote");
    }

    #[test]
    fn icons_fold_the_obsidian_aliases() {
        assert_eq!(icon(None), "\u{1f4dd}");
        assert_eq!(icon(Some("warning")), "\u{26a0}\u{fe0f}");
        assert_eq!(icon(Some("Attention")), "\u{26a0}\u{fe0f}");
        assert_eq!(icon(Some("hint")), "\u{1f4a1}");
        assert_eq!(icon(Some("nonsense")), DEFAULT_CALLOUT_ICON);
        assert_eq!(icon(Some("ERROR")), "\u{1f6d1}");
    }

    #[test]
    fn the_picker_offers_the_markdown_list_or_the_yfm_subset() {
        let plain = picker_items(false);
        assert_eq!(plain.len(), CALLOUT_KINDS.len());
        assert_eq!(plain[0].value, "note");
        assert_eq!(plain[1].label, "Info");

        // A YFM container understands info/tip/warning plus `alert` (which its regex lists but the
        // callout table does not); the order is the original's filter-then-push.
        let yfm = picker_items(true);
        let values: Vec<&str> = yfm.iter().map(|item| item.value).collect();
        assert_eq!(values, ["info", "tip", "warning", "alert"]);
        assert_eq!(yfm[3].label, "Alert");

        // Editing an unknown kind on a YFM block still starts at the top rather than panicking.
        assert_eq!(current_index(&yfm, Some("alert")), 3);
        assert_eq!(current_index(&yfm, Some("note")), 0);
        assert_eq!(current_index(&yfm, None), 0);
        assert_eq!(current_index(&plain, Some("bug")), 8);
    }
}

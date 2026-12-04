//! The `[[` note picker and `[[wiki link]]` follow logic — pure, so the menu's ranking, the
//! trigger/query sync rules and the insertion range are testable without a window.
//!
//! Ported from `blockEditor/Editor.tsx` (openWikiMenu / syncWikiMenu / applyWikiItem / wikiLinkRangeAt)
//! and `WikiSuggestMenu.tsx`. The note list is `&[NoteMeta]` — the editor gets it from its host.

use std::ops::Range;

use gn_core::types::NoteMeta;
use gn_core::wiki_links::{
    SUGGEST_LIMIT, normalize_target, suggest_wiki_targets, wiki_link_target_for,
};

/// One row of the `[[` picker: a note, or the trailing "Create …" row.
#[derive(Clone, Debug, PartialEq)]
pub enum WikiSuggestItem {
    Note(Box<NoteMeta>),
    Create(String),
}

impl WikiSuggestItem {
    /// The text the row shows.
    pub fn label(&self) -> String {
        match self {
            WikiSuggestItem::Note(note) => note.title.clone(),
            WikiSuggestItem::Create(title) => format!("Create \u{201c}{title}\u{201d}"),
        }
    }

    /// The folder caption under a note row ("" for the create row / vault root).
    pub fn detail(&self) -> Option<String> {
        match self {
            WikiSuggestItem::Note(note) => {
                let folder = gn_core::note_text::dirname(&note.id);
                (!folder.is_empty()).then(|| folder.to_string())
            }
            WikiSuggestItem::Create(_) => None,
        }
    }
}

/// The picker's rows for a query: ranked note matches, then — unless the query already names an
/// existing note exactly — the trailing "Create" row (the original's `wikiItemsFor`).
pub fn suggest_items(query: &str, notes: &[NoteMeta], from_id: &str) -> Vec<WikiSuggestItem> {
    let trimmed = query.trim();
    let matches = suggest_wiki_targets(query, notes, from_id, SUGGEST_LIMIT);
    let mut items: Vec<WikiSuggestItem> = matches
        .iter()
        .cloned()
        .map(|note| WikiSuggestItem::Note(Box::new(note)))
        .collect();
    let exact = matches
        .iter()
        .any(|note| note.title.eq_ignore_ascii_case(trimmed));
    if !trimmed.is_empty() && !exact {
        items.push(WikiSuggestItem::Create(trimmed.to_string()));
    }
    items
}

/// What a picked row writes between the brackets: a note's unambiguous target, or the typed title
/// with the characters a link's inside cannot hold stripped out.
pub fn insert_target(item: &WikiSuggestItem, notes: &[NoteMeta]) -> String {
    match item {
        WikiSuggestItem::Note(note) => wiki_link_target_for(note, notes),
        WikiSuggestItem::Create(title) => {
            title.replace(['[', ']', '|', '\n'], "").trim().to_string()
        }
    }
}

/// The literal link text to insert: `[[target]]`.
pub fn link_text(target: &str) -> String {
    format!("[[{target}]]")
}

/// The byte range `[[query` occupies for on`anchor` (the index of the first `[`) and `query_len`.
/// `applyWikiItem` replaces exactly this range, so an arrow key between opening and committing can
/// never splice the link at the wrong offset.
#[allow(dead_code)]
pub fn replace_range(anchor: usize, query_len: usize) -> Range<usize> {
    anchor..anchor + 2 + query_len
}

/// Whether typing at `caret` just completed the `[[` trigger: the two bytes before the caret are
/// `[[`. Code blocks never trigger — there `[[` is code (`matrix[[1]]`), exactly like the original.
pub fn trigger_anchor(text: &str, caret: usize, is_code: bool) -> Option<usize> {
    if is_code || caret < 2 || caret > text.len() {
        return None;
    }
    (text[..caret].ends_with("[[")).then_some(caret - 2)
}

/// The picker's live query from its anchor to the caret, or `None` when it must close: the `[[` is
/// gone, the caret is back before the trigger, or the query holds a bracket/newline (the link is
/// finished or being edited).
pub fn live_query(text: &str, anchor: usize, caret: usize) -> Option<String> {
    if caret < anchor + 2 || caret > text.len() || text.get(anchor..anchor + 2) != Some("[[") {
        return None;
    }
    let query = &text[anchor + 2..caret];
    if query.contains(['[', ']', '\n']) {
        return None;
    }
    Some(query.to_string())
}

/// The `[[target]]` a caret/click byte offset sits inside, or directly against on either side
/// (inclusive at both ends, like the original `wikiLinkRangeAt`).
pub fn link_at(text: &str, offset: usize) -> Option<super::decorate::WikiLinkSpan> {
    super::decorate::wiki_spans(text)
        .into_iter()
        .find(|span| offset >= span.range.start && offset <= span.range.end)
}

/// The note reference a caret/click offset inside a link points at, normalized of alias/anchor.
pub fn link_target_at(text: &str, offset: usize) -> Option<String> {
    link_at(text, offset).map(|span| span.target)
}

/// Whether a target resolves to a note (for the broken-chip styling). An empty note list means the
/// corpus is still loading — every link renders unbroken, like the original's `EMPTY_NOTES` case.
#[allow(dead_code)]
pub fn is_broken(target: &str, notes: &[NoteMeta], from_id: &str) -> bool {
    if notes.is_empty() {
        return false;
    }
    normalize_target(target);
    gn_core::wiki_links::resolve_wiki_link(target, from_id, notes).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, title: &str, updated: i64) -> NoteMeta {
        NoteMeta {
            id: id.to_string(),
            title: title.to_string(),
            updated_at: Some(updated),
            preview: None,
        }
    }

    fn notes() -> Vec<NoteMeta> {
        vec![
            note("Welcome to Gravity Notes.md", "Welcome to Gravity Notes", 5),
            note("Work/Weekly Review.md", "Weekly Review", 4),
            note("Recipes/Weeknight Ramen.md", "Weeknight Ramen", 3),
            note("Inbox.md", "Inbox", 2),
            note(
                "Learning/SQL Performance Notes.md",
                "SQL Performance Notes",
                1,
            ),
        ]
    }

    #[test]
    fn trigger_needs_a_double_bracket_before_the_caret() {
        assert_eq!(trigger_anchor("hi [[", 5, false), Some(3));
        assert_eq!(trigger_anchor("[[", 2, false), Some(0));
        assert_eq!(trigger_anchor("hi [", 4, false), None);
        assert_eq!(trigger_anchor("[[", 2, true), None); // code: brackets are content
        assert_eq!(trigger_anchor("[[", 0, false), None);
    }

    #[test]
    fn live_query_closes_when_the_trigger_is_broken_or_finished() {
        assert_eq!(live_query("hi [[we", 3, 7), Some("we".to_string()));
        assert_eq!(live_query("hi [[", 3, 5), Some(String::new()));
        assert_eq!(live_query("hi [[we]]", 3, 9), None); // ] typed: the link is finished
        assert_eq!(live_query("hi [[we", 3, 4), None); // caret back before the query
        assert_eq!(live_query("hi we", 3, 5), None); // trigger gone
        assert_eq!(live_query("hi [[a\nb", 3, 8), None); // newline can never be in a link
        assert_eq!(live_query("hi [[a[b", 3, 8), None);
    }

    #[test]
    fn suggestions_rank_notes_and_append_create() {
        let items = suggest_items("week", &notes(), "Inbox.md");
        assert!(matches!(items[0], WikiSuggestItem::Note(_)));
        if let WikiSuggestItem::Note(note) = &items[0] {
            assert_eq!(note.title, "Weekly Review");
        }
        assert!(matches!(items.last(), Some(WikiSuggestItem::Create(_))));
        if let Some(item) = items.last() {
            if let WikiSuggestItem::Create(title) = item {
                assert_eq!(title, "week");
                assert_eq!(item.label(), "Create \u{201c}week\u{201d}");
            }
        }
    }

    #[test]
    fn an_exact_title_match_has_no_create_row() {
        let items = suggest_items("weekly review", &notes(), "Inbox.md");
        assert!(
            !items
                .iter()
                .any(|item| matches!(item, WikiSuggestItem::Create(_)))
        );
        // …and the exact match ranks first.
        if let WikiSuggestItem::Note(note) = &items[0] {
            assert_eq!(note.title, "Weekly Review");
        }
    }

    #[test]
    fn the_open_note_is_never_suggested() {
        let items = suggest_items("inbox", &notes(), "Inbox.md");
        assert!(!items.iter().any(|item| match item {
            WikiSuggestItem::Note(note) => note.id == "Inbox.md",
            WikiSuggestItem::Create(_) => false,
        }));
    }

    #[test]
    fn empty_note_list_still_offers_create() {
        let items = suggest_items("Brand New", &[], "Inbox.md");
        assert_eq!(items.len(), 1);
        if let WikiSuggestItem::Create(title) = &items[0] {
            assert_eq!(title, "Brand New");
        }
    }

    #[test]
    fn insert_target_uses_the_unambiguous_path_for_duplicate_titles() {
        let mut list = notes();
        list.push(note("Ideas/Weekly Review.md", "Weekly Review", 1));
        let item = suggest_items("weekly review", &list, "Inbox.md")
            .into_iter()
            .find(|item| matches!(item, WikiSuggestItem::Note(_)))
            .unwrap();
        let target = insert_target(&item, &list);
        assert!(
            target.contains('/'),
            "duplicate titles need a folder path: {target}"
        );
    }

    #[test]
    fn create_target_strips_characters_a_link_cannot_hold() {
        let target = insert_target(&WikiSuggestItem::Create("a[b]c|d\ne".to_string()), &[]);
        assert_eq!(target, "abcde");
        assert_eq!(link_text("Note"), "[[Note]]");
    }

    #[test]
    fn replace_range_covers_the_trigger_and_query() {
        assert_eq!(replace_range(3, 2), 3..7);
        assert_eq!(replace_range(0, 0), 0..2);
    }

    #[test]
    fn link_at_is_inclusive_at_the_edges() {
        let text = "a [[Note]] b";
        assert_eq!(link_target_at(text, 1), None);
        assert_eq!(link_target_at(text, 2).as_deref(), Some("Note"));
        assert_eq!(link_target_at(text, 10).as_deref(), Some("Note"));
        assert_eq!(link_target_at(text, 11), None);
        assert_eq!(link_target_at("[[A|alias]]", 0).as_deref(), Some("A"));
        assert_eq!(link_target_at("[[A#h]]", 3).as_deref(), Some("A"));
    }

    #[test]
    fn broken_state_uses_the_resolver_and_tolerates_an_empty_corpus() {
        assert!(!is_broken("Welcome to Gravity Notes", &notes(), "Inbox.md"));
        assert!(is_broken("No Such Note", &notes(), "Inbox.md"));
        // Case-insensitive title matching, like the resolver.
        assert!(!is_broken("welcome to gravity notes", &notes(), "Inbox.md"));
        assert!(!is_broken("No Such Note", &[], "Inbox.md"));
    }
}

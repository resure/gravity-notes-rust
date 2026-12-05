//! Heading anchors (`{#id}`) — the pure spelling rules the floating anchor editor uses.
//!
//! Ported from `blockEditor/AnchorEditor.tsx` (`anchorIds` / `anchorSuffix`) and the `.heading-anchor`
//! affordance in `Block.tsx`. A heading's anchor suffix is stored on the block verbatim (` {#intro}`,
//! leading space included) so a note's file is never rewritten just because the editor looked at it;
//! this module is the whole of the "what does the typed text become" decision, with no gpui.

/// The ids inside a heading's anchor suffix (`anchorIds`): every `{#id}` run, in source order.
///
/// The regex is `\{#([^\s{}]+)\}`: an id is at least one character, holds no whitespace and no
/// braces, and must be closed. A `{#` that cannot complete a run is skipped and the scan resumes
/// inside it, exactly like a global regex's next match attempt.
pub fn anchor_ids(suffix: Option<&str>) -> Vec<String> {
    let Some(suffix) = suffix else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    let mut rest = suffix;
    while let Some(start) = rest.find("{#") {
        let after = &rest[start + 2..];
        match after.find(|c: char| c.is_whitespace() || c == '{' || c == '}') {
            Some(end) if end > 0 && after.as_bytes()[end] == b'}' => {
                ids.push(after[..end].to_string());
                rest = &after[end + 1..];
            }
            // No match at this `{#` — resume the scan inside it, as the regex engine would.
            Some(_) => rest = after,
            None => break,
        }
    }
    ids
}

/// What typed text becomes as a heading's anchor suffix (`anchorSuffix`).
///
/// The field holds whitespace-separated ids, typed with or without a `#` and/or braces. An empty
/// result clears the suffix (`None`); an unchanged set returns the ORIGINAL spelling — spacing and
/// all — so opening the editor and pressing Enter never rewrites the line (` ids.join(' ') ==
/// anchorIds(original).join(' ')`). A changed set is written in the canonical ` {#id}` form.
pub fn anchor_suffix(typed: &str, original: Option<&str>) -> Option<String> {
    let ids: Vec<String> = typed
        .split_whitespace()
        .map(|id| {
            let id = id.strip_prefix('#').unwrap_or(id);
            id.chars()
                .filter(|ch| *ch != '{' && *ch != '}')
                .collect::<String>()
        })
        .filter(|id| !id.is_empty())
        .collect();
    if ids.is_empty() {
        return None;
    }
    if ids.join(" ") == anchor_ids(original).join(" ") {
        return original.map(str::to_string);
    }
    Some(ids.iter().map(|id| format!(" {{#{id}}}")).collect())
}

/// The text the editor's field opens with and the `.heading-anchor` control shows: the ids joined by
/// a space, each with a `#` (`#intro`, `#a #b`). A suffix the parser kept but that has no valid
/// `{#id}` run falls back to its trimmed spelling, so nothing the file holds becomes invisible.
pub fn display_label(suffix: Option<&str>) -> String {
    let ids = anchor_ids(suffix);
    if ids.is_empty() {
        return suffix.unwrap_or("").trim().to_string();
    }
    ids.iter()
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The field's seed: the ids only, whitespace-separated (`anchorIds(anchor).join(' ')`).
pub fn editor_seed(suffix: Option<&str>) -> String {
    anchor_ids(suffix).join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_read_from_the_suffix() {
        assert!(anchor_ids(None).is_empty());
        assert!(anchor_ids(Some("")).is_empty());
        assert_eq!(anchor_ids(Some(" {#intro}")), vec!["intro".to_string()]);
        assert_eq!(
            anchor_ids(Some(" {#a} {#b}")),
            vec!["a".to_string(), "b".to_string()]
        );
        // Leading/tab spelling and multiple blanks are the file's, not the parser's.
        assert_eq!(anchor_ids(Some("\t{#a}\t{#b}")), vec!["a", "b"]);
        // An id cannot contain braces or whitespace, so a run interrupted by `{` never matches.
        assert!(anchor_ids(Some(" {#a{b}}")).is_empty());
        // An invalid `{#` is skipped but a later valid one still matches.
        assert_eq!(anchor_ids(Some(" {# x {#y}")), vec!["y".to_string()]);
        assert!(anchor_ids(Some(" {#}")).is_empty());
        assert!(anchor_ids(Some(" {#unclosed")).is_empty());
    }

    #[test]
    fn typed_ids_are_normalised_like_the_original() {
        // Bare ids, `#`-prefixed ids and fully braced ids all land on the canonical spelling.
        assert_eq!(anchor_suffix("intro", None).as_deref(), Some(" {#intro}"));
        assert_eq!(anchor_suffix("#intro", None).as_deref(), Some(" {#intro}"));
        assert_eq!(
            anchor_suffix("{#intro}", None).as_deref(),
            Some(" {##intro}")
        );
        assert_eq!(
            anchor_suffix("  a   b  ", None).as_deref(),
            Some(" {#a} {#b}")
        );
        // An empty field clears the suffix.
        assert_eq!(anchor_suffix("", None), None);
        assert_eq!(anchor_suffix("   ", Some(" {#a}")), None);
        assert_eq!(anchor_suffix("{}", Some(" {#a}")), None);
        // `#` is stripped only as a PREFIX; a stray one is kept, exactly as the original typed it.
        assert_eq!(anchor_suffix("a#b", None).as_deref(), Some(" {#a#b}"));
    }

    #[test]
    fn an_unchanged_set_keeps_the_original_spelling() {
        // The point of the rule: a look never rewrites the line.
        let original = Some("  {#a}\t{#b}");
        assert_eq!(
            anchor_suffix("a b", original).as_deref(),
            Some("  {#a}\t{#b}")
        );
        assert_eq!(
            anchor_suffix("#a #b", original),
            original.map(str::to_string)
        );
        // Re-ordering IS a change (ids are ordered), so it normalises.
        assert_eq!(
            anchor_suffix("b a", original).as_deref(),
            Some(" {#b} {#a}")
        );
        // Adding an id changes the set.
        assert_eq!(
            anchor_suffix("a b c", original).as_deref(),
            Some(" {#a} {#b} {#c}")
        );
        // Clearing from a non-empty original still clears.
        assert_eq!(anchor_suffix("", original), None);
    }

    #[test]
    fn the_display_label_matches_the_heading_control() {
        assert_eq!(display_label(Some(" {#intro}")), "#intro");
        assert_eq!(display_label(Some(" {#a} {#b}")), "#a #b");
        assert_eq!(display_label(Some("")), "");
        // A suffix with no valid run falls back to its own trimmed spelling.
        assert_eq!(display_label(Some(" {#}")), "{#}");
        assert_eq!(editor_seed(Some(" {#a} {#b}")), "a b");
        assert_eq!(editor_seed(None), "");
    }

    #[test]
    fn the_suffix_round_trips_through_the_markdown_serializer() {
        // `anchor::anchor_suffix` writes exactly the spelling gn-core validates and writes back.
        let suffix = anchor_suffix("a b", None);
        assert!(gn_core::markdown::is_heading_anchor(
            suffix.as_deref().unwrap()
        ));
        assert!(!gn_core::markdown::is_heading_anchor("a b"));
        // The unchanged rule hands back the parsed spelling, which the parser guarantees.
        for original in [" {#a}", "  {#a}\t{#b}"] {
            let unchanged = anchor_suffix(&anchor_ids(Some(original)).join(" "), Some(original));
            assert_eq!(unchanged.as_deref(), Some(original));
            assert!(gn_core::markdown::is_heading_anchor(
                unchanged.as_deref().unwrap()
            ));
        }
    }
}

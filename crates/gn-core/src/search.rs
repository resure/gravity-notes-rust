//! Pure full-text search: tokenizing, ranked scoring, and snippet extraction — the Rust port of
//! `src/search.ts`. No I/O and no UI: the corpus is loaded above this module and passed in.
//!
//! Matching is multi-term AND: every term must appear somewhere (title or body). Ranking floats
//! title hits above body-only hits, and word-boundary / prefix / whole-phrase matches above bare
//! mid-word substrings — so "release" surfaces a note titled "Release notes" before one that merely
//! mentions the word in passing.
//!
//! Char offsets: every public index/length in this crate (snippets, [`crate::wiki_links::WikiLinkRef`])
//! is a **Unicode scalar (char) offset**, not the UTF-16 code-unit offset JavaScript uses. The window
//! arithmetic below is the same; only the unit changes.

use std::collections::HashMap;

use crate::note_text::de_markdown_inline;
use crate::types::{Note, NoteMeta};

pub(crate) mod text {
    //! Char-offset string arithmetic shared by the snippet builders in `search` and `wiki_links`
    //! (the TS modules index strings by UTF-16 code unit; this crate uses char offsets), plus the
    //! JS-compatible whitespace set and the documented `localeCompare` approximation.

    use std::cmp::Ordering;

    /// Number of Unicode scalar values (JS `String.length`-equivalent in char units).
    pub(crate) fn char_len(text: &str) -> usize {
        text.chars().count()
    }

    /// Byte offset of the `char_index`-th character (`text.len()` when past the end).
    pub(crate) fn char_index_to_byte(text: &str, char_index: usize) -> usize {
        if char_index == 0 {
            return 0;
        }
        match text.char_indices().nth(char_index) {
            Some((byte, _)) => byte,
            None => text.len(),
        }
    }

    /// JS `text.indexOf(needle, fromCharIndex)` in char-offset space.
    pub(crate) fn find_from(text: &str, needle: &str, from_char: usize) -> Option<usize> {
        if needle.is_empty() {
            return Some(from_char.min(char_len(text)));
        }
        let byte_from = char_index_to_byte(text, from_char);
        let found = text[byte_from..].find(needle)?;
        let prefix_chars = text[byte_from..byte_from + found].chars().count();
        Some(from_char + prefix_chars)
    }

    /// JS `text.lastIndexOf(ch, atCharIndex)` in char-offset space (inclusive).
    pub(crate) fn rfind_at_or_before(text: &str, needle: char, at_char: usize) -> Option<usize> {
        let mut found = None;
        for (char_index, ch) in text.chars().enumerate() {
            if char_index > at_char {
                break;
            }
            if ch == needle {
                found = Some(char_index);
            }
        }
        found
    }

    /// JS `text.slice(start, end)` in char-offset space.
    pub(crate) fn slice_chars(text: &str, start_char: usize, end_char: usize) -> &str {
        let start_char = start_char.min(char_len(text));
        let end_char = end_char.min(char_len(text));
        if start_char >= end_char {
            return "";
        }
        let start_byte = char_index_to_byte(text, start_char);
        let end_byte = char_index_to_byte(text, end_char);
        &text[start_byte..end_byte]
    }

    /// JS `/\s/` (ECMAScript WhiteSpace + LineTerminator): Unicode `White_Space` minus U+0085, plus
    /// U+FEFF. Rust's `char::is_whitespace` differs on exactly those two code points.
    pub(crate) fn is_js_whitespace(ch: char) -> bool {
        (ch.is_whitespace() && ch != '\u{0085}') || ch == '\u{feff}'
    }

    /// The JS `[\p{L}\p{N}]` word-character test (see [`super::is_word_start`] for the deviation
    /// note): Rust's `char::is_alphanumeric` is `Alphabetic || Numeric`.
    pub(crate) fn is_word_char(ch: char) -> bool {
        ch.is_alphanumeric()
    }

    /// JS `String.prototype.trim`.
    pub(crate) fn js_trim(text: &str) -> &str {
        text.trim_matches(is_js_whitespace)
    }

    /// Approximate JS `String.prototype.localeCompare`, for deterministic ordering.
    ///
    /// JS's default collation comes from ICU and is locale-dependent (roughly case- and
    /// accent-insensitive with script/language tailoring). Reproducing ICU ordering would need a
    /// collation dependency, so this compares lowercased strings by Unicode scalar order, then
    /// falls back to the raw byte order as a stable tiebreak. For the ASCII titles and paths the
    /// app orders this matches JS on every non-case-only tie; case-only ties sort with uppercase
    /// first here (JS's ICU default usually puts lowercase first) — deterministic either way.
    pub(crate) fn compare_locale_insensitive(a: &str, b: &str) -> Ordering {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    }
}

use text::{char_len, find_from, rfind_at_or_before, slice_chars};

/// Split a raw query into lowercased, whitespace-separated search terms.
pub fn tokenize_query(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split(text::is_js_whitespace)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// Escape a string for literal use inside a `RegExp` (terms can contain `.`, `*`, etc.).
///
/// The escape set is exactly JS's `[.*+?^${}()|[\]\\]`, so a UI that builds a highlight pattern by
/// joining escaped terms with `|` (see `NoteList.tsx`) produces the same regex in both languages.
pub fn escape_reg_exp(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(
            ch,
            '.' | '*' | '+' | '?' | '^' | '$' | '{' | '}' | '(' | ')' | '|' | '[' | ']' | '\\'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

// Field weights, tuned so any title hit outranks a body-only hit, and exact/prefix/word-start
// matches outrank bare mid-word substrings. Relative magnitudes matter, not the absolute numbers.
const TITLE_TERM: i64 = 40; // term appears anywhere in the title
const TITLE_WORD_START: i64 = 25; // …and at a word boundary
const TITLE_PREFIX: i64 = 15; // …and the title starts with it
const BODY_TERM: i64 = 8; // term appears anywhere in the body
const BODY_WORD_START: i64 = 6; // …and at a word boundary
const BODY_FREQ: i64 = 1; // per extra body occurrence,
const BODY_FREQ_CAP: usize = 5; // …capped, so a spammed word can't dominate
const PHRASE_TITLE: i64 = 30; // the whole multi-term query appears contiguously in the title
const PHRASE_TITLE_PREFIX: i64 = 15; // …at the very start

/// The score only consumes `min(count - 1, BODY_FREQ_CAP)`, so a count past `BODY_FREQ_CAP + 1` can
/// never change it — stop counting there (see [`scan_term`]).
const BODY_COUNT_FLOOR: usize = BODY_FREQ_CAP + 1;

/// True when `text[byte_index]` begins a word (string start, or preceded by a non-alphanumeric char).
///
/// JS tests the previous UTF-16 code unit against `[\p{L}\p{N}]`; this checks the previous Unicode
/// scalar against [`char::is_alphanumeric`] (`Alphabetic || Numeric`). They agree for every ordinary
/// letter/digit; they can differ only for rare `Other_Alphabetic` non-letters (e.g. some combining
/// marks), which are never part of a note title's word start in practice.
fn is_word_start(text: &str, byte_index: usize) -> bool {
    if byte_index == 0 {
        return true;
    }
    text[..byte_index]
        .chars()
        .next_back()
        .map(|ch| !text::is_word_char(ch))
        .unwrap_or(true)
}

/// One bounded walk of `text` for `term`, yielding everything the scorer needs in a single pass:
/// whether `term` occurs at all, whether any occurrence sits at a word boundary, and how many times
/// it occurs (capped at `floor`, since the scorer caps the frequency bonus).
///
/// The walk stops as soon as both saturable signals are known: the count reached `floor` AND a
/// word-boundary occurrence was seen. When `term` never appears at a word boundary the walk runs to
/// completion (still capped in count).
fn scan_term(text: &str, term: &str, floor: usize) -> TermScan {
    if term.is_empty() {
        // Callers pass non-empty terms; guard so an empty one can't hang the walk.
        return TermScan {
            exists: false,
            word_start: false,
            count: 0,
        };
    }
    let mut count = 0usize;
    let mut word_start = false;
    let mut from = 0usize;
    loop {
        let Some(relative) = text[from..].find(term) else {
            break;
        };
        let index = from + relative;
        count += 1;
        if !word_start && is_word_start(text, index) {
            word_start = true;
        }
        if count >= floor && word_start {
            break;
        }
        from = index + term.len();
    }
    TermScan {
        exists: count > 0,
        word_start,
        count,
    }
}

struct TermScan {
    exists: bool,
    /// Whether any occurrence begins a word (drives the WORD_START boost).
    word_start: bool,
    /// Occurrence count, capped at `floor` (the scorer uses `min(count - 1, BODY_FREQ_CAP)`).
    count: usize,
}

/// Outcome of scoring one note: its relevance score and whether any term hit the body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoteScore {
    pub score: f64,
    /// True when at least one term matched the body — gates whether a snippet is worth building.
    pub body_matched: bool,
}

/// Relevance score for one note's title and body — both already lowercased — against `terms`, or
/// `None` when any term is absent from both (AND semantics → the note doesn't match). `phrase` is
/// the terms rejoined with single spaces; pass `use_phrase` only when there's more than one term, so
/// the phrase bonus doesn't just double-count a single term's title hit.
pub fn score_note_text(
    lower_title: &str,
    lower_body: &str,
    terms: &[String],
    phrase: &str,
    use_phrase: bool,
) -> Option<NoteScore> {
    let mut score = 0i64;
    let mut body_matched = false;
    for term in terms {
        if term.is_empty() {
            continue; // callers pass non-empty terms; guard so an empty one can't hang loops
        }
        let mut matched = false;
        // One scan of the title (short — a single line) for existence + word-boundary, then the
        // cheap startsWith check for the prefix boost.
        let title = scan_term(lower_title, term, BODY_COUNT_FLOOR);
        if title.exists {
            matched = true;
            score += TITLE_TERM;
            if title.word_start {
                score += TITLE_WORD_START;
            }
            if lower_title.starts_with(term.as_str()) {
                score += TITLE_PREFIX;
            }
        }
        // One CAPPED scan of the body replaces the old .includes + wordStartIndex + countOccurrences
        // triple pass — the dominant per-keystroke cost on a large folder.
        let body = scan_term(lower_body, term, BODY_COUNT_FLOOR);
        if body.exists {
            matched = true;
            body_matched = true;
            score += BODY_TERM;
            if body.word_start {
                score += BODY_WORD_START;
            }
            score += body.count.saturating_sub(1).min(BODY_FREQ_CAP) as i64 * BODY_FREQ;
        }
        if !matched {
            return None;
        }
    }
    if use_phrase && lower_title.contains(phrase) {
        score += PHRASE_TITLE;
        if lower_title.starts_with(phrase) {
            score += PHRASE_TITLE_PREFIX;
        }
    }
    Some(NoteScore {
        score: score as f64,
        body_matched,
    })
}

// Chars of context kept BEFORE the match — deliberately small so the highlighted match stays within
// the visible part of the single-line, ellipsis-truncated list preview (a large lead would push the
// match off the right edge where the user can't see it). SNIPPET_MAX caps the snippet's length.
const SNIPPET_LEAD: usize = 12;
const SNIPPET_MAX: usize = 160;

/// A readable one-line snippet of the body around the earliest term match, Markdown lightly stripped
/// and whitespace collapsed, with leading/trailing `…` when the window is clipped.
///
/// `lower_body` must be `content.to_lowercase()` (the caller already has it). Returns `None` when no
/// term occurs in the body so the caller can fall back to the note's normal preview.
pub fn build_snippet(content: &str, lower_body: &str, terms: &[String]) -> Option<String> {
    if content.is_empty() || terms.is_empty() {
        return None;
    }
    let mut first_idx = None;
    let mut match_len = 0usize;
    for term in terms {
        if term.is_empty() {
            continue;
        }
        if let Some(index) = find_from(lower_body, term, 0) {
            if first_idx.map_or(true, |first: usize| index < first) {
                first_idx = Some(index);
                match_len = term.chars().count();
            }
        }
    }
    let first_idx = first_idx?;

    // All index math is in `lower_body`'s coordinate space (where the match was found). Snap to word
    // boundaries using the same string so the window can't drift off the match.
    let mut start = first_idx.saturating_sub(SNIPPET_LEAD);
    if start > 0 {
        if let Some(space) = find_from(lower_body, " ", start) {
            if space < first_idx {
                start = space + 1;
            }
        }
    }
    let body_len = char_len(lower_body);
    // Cap the length, but always extend past the match itself (so a long matched term isn't clipped).
    let mut end = body_len.min((start + SNIPPET_MAX).max(first_idx + match_len));
    if end < body_len {
        if let Some(space) = rfind_at_or_before(lower_body, ' ', end) {
            if space > first_idx + match_len {
                end = space;
            }
        }
    }

    // Slice the original `content` (preserving case) only when it's index-aligned with `lower_body`.
    // `toLowerCase` isn't always length-preserving (e.g. 'İ' → two units), which would shift indices
    // and drop the match; in that rare case fall back to the lowercased text.
    let source = if char_len(content) == body_len {
        content
    } else {
        lower_body
    };
    let cleaned = de_markdown_inline(slice_chars(source, start, end));
    if cleaned.is_empty() {
        return None;
    }
    Some(format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        cleaned,
        if end < body_len { "…" } else { "" }
    ))
}

/// One ranked search hit.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteSearchResult {
    pub note: NoteMeta,
    /// Relevance score (higher is better); 0 for an empty query.
    pub score: f64,
    /// Body snippet around the match, when the match is (also) in the body.
    pub snippet: Option<String>,
}

fn updated_at(note: &NoteMeta) -> i64 {
    note.updated_at.unwrap_or(0)
}

/// The `src/search.ts` result order: score desc, then most-recently-updated, then title, then full
/// path-id (so two same-leaf notes in different folders order deterministically across sessions).
/// `localeCompare` is approximated by [`text::compare_locale_insensitive`].
fn sort_results(results: &mut [NoteSearchResult]) {
    results.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| updated_at(&b.note).cmp(&updated_at(&a.note)))
            .then_with(|| text::compare_locale_insensitive(&a.note.title, &b.note.title))
            .then_with(|| text::compare_locale_insensitive(&a.note.id, &b.note.id))
    });
}

/// The shared body of every search entry point: walk `(meta, content)` pairs, score, snippet, sort.
fn search_entries<'a>(
    entries: impl Iterator<Item = (&'a NoteMeta, &'a str)>,
    query: &str,
    lower_by_id: Option<&HashMap<String, String>>,
) -> Vec<NoteSearchResult> {
    let terms = tokenize_query(query);
    if terms.is_empty() {
        return entries
            .map(|(meta, _)| NoteSearchResult {
                note: meta.clone(),
                score: 0.0,
                snippet: None,
            })
            .collect();
    }
    let phrase = terms.join(" ");
    let use_phrase = terms.len() > 1;

    let mut results = Vec::new();
    for (meta, content) in entries {
        // Prefer the precomputed lowercased body; fall back to lowercasing on the fly when no index
        // was supplied. Shared by scoring + snippet so it's only computed once either way.
        let lower_body_storage;
        let lower_body: &str = match lower_by_id.and_then(|index| index.get(&meta.id)) {
            Some(lower) => lower.as_str(),
            None => {
                lower_body_storage = content.to_lowercase();
                &lower_body_storage
            }
        };
        let lower_title = meta.title.to_lowercase();
        let Some(scored) = score_note_text(&lower_title, lower_body, &terms, &phrase, use_phrase)
        else {
            continue;
        };
        let snippet = if scored.body_matched {
            build_snippet(content, lower_body, &terms)
        } else {
            None
        };
        results.push(NoteSearchResult {
            note: meta.clone(),
            score: scored.score,
            snippet,
        });
    }
    sort_results(&mut results);
    results
}

/// Rank `notes` against `query`, using each note's `content` for the body text. Returns matches
/// only, ordered by score, then most-recently-updated, then title. An empty query returns every
/// note in its original order, unscored.
///
/// Notes whose body isn't loaded yet (empty `content`) match on title alone, exactly like the
/// original — so results show instantly, then refine once the corpus arrives.
pub fn search_notes(notes: &[Note], query: &str) -> Vec<NoteSearchResult> {
    search_entries(
        notes.iter().map(|note| (&note.meta, note.content.as_str())),
        query,
        None,
    )
}

/// [`search_notes`] with an optional precomputed `id → body.toLowerCase()` index.
///
/// When the caller keeps a warm search index (the original's `lowerById`), pass it so a big corpus
/// isn't re-lowercased on every keystroke. The index is authoritative for body scoring *and* snippet
/// windowing: a missing id falls back to lowercasing that note's content, but a present-yet-stale
/// entry is used as-is (so a stale/empty index masks a content-only match — matching the original).
pub fn search_notes_with_lower(
    notes: &[Note],
    query: &str,
    lower_by_id: Option<&HashMap<String, String>>,
) -> Vec<NoteSearchResult> {
    search_entries(
        notes.iter().map(|note| (&note.meta, note.content.as_str())),
        query,
        lower_by_id,
    )
}

/// The literal port of the original `searchNotes(notes, contentById, query, lowerById)`: rank a
/// snapshot's [`NoteMeta`] list against a separately loaded body corpus.
///
/// A note missing from `content_by_id` matches on title alone ("corpus not loaded yet"), so results
/// show instantly and refine once the corpus arrives. `lower_by_id` is the optional warm
/// `id → body.toLowerCase()` index described on [`search_notes_with_lower`].
pub fn search_notes_in_corpus(
    notes: &[NoteMeta],
    content_by_id: &HashMap<String, String>,
    query: &str,
    lower_by_id: Option<&HashMap<String, String>>,
) -> Vec<NoteSearchResult> {
    search_entries(
        notes.iter().map(|meta| {
            let content = content_by_id
                .get(&meta.id)
                .map(String::as_str)
                .unwrap_or("");
            (meta, content)
        }),
        query,
        lower_by_id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, title: &str, updated_at: i64, content: &str) -> Note {
        Note {
            meta: NoteMeta {
                id: id.to_string(),
                title: title.to_string(),
                updated_at: Some(updated_at),
                preview: None,
            },
            content: content.to_string(),
        }
    }

    fn ids(results: &[NoteSearchResult]) -> Vec<String> {
        results
            .iter()
            .map(|result| result.note.id.clone())
            .collect()
    }

    fn score(title: &str, body: &str, query: &str) -> Option<f64> {
        let terms = tokenize_query(query);
        score_note_text(
            &title.to_lowercase(),
            &body.to_lowercase(),
            &terms,
            &terms.join(" "),
            terms.len() > 1,
        )
        .map(|scored| scored.score)
    }

    fn snippet_of(content: &str, terms: &[&str]) -> Option<String> {
        let terms: Vec<String> = terms.iter().map(|term| term.to_string()).collect();
        build_snippet(content, &content.to_lowercase(), &terms)
    }

    // ── tokenizeQuery ────────────────────────────────────────────────────────────────────────────

    #[test]
    fn tokenize_lowercases_and_splits_on_whitespace_dropping_empties() {
        assert_eq!(
            tokenize_query("  Release   NOTES "),
            vec!["release", "notes"]
        );
    }

    #[test]
    fn tokenize_returns_empty_for_blank_query() {
        assert!(tokenize_query("   ").is_empty());
        assert!(tokenize_query("").is_empty());
        // JS `\s` includes the BOM and excludes U+0085; the shared whitespace predicate mirrors it.
        assert_eq!(
            tokenize_query("a\u{feff}b\u{0085}c"),
            vec!["a".to_string(), "b\u{0085}c".to_string()]
        );
    }

    // ── escapeRegExp ─────────────────────────────────────────────────────────────────────────────

    #[test]
    fn escape_reg_exp_escapes_metacharacters_so_terms_match_literally() {
        assert_eq!(escape_reg_exp("a.b*c"), "a\\.b\\*c");
        assert_eq!(
            escape_reg_exp(".*+?^${}()|[]\\"),
            "\\.\\*\\+\\?\\^\\$\\{\\}\\(\\)\\|\\[\\]\\\\"
        );
        assert_eq!(escape_reg_exp("plain"), "plain");
    }

    // ── scoreNoteText ────────────────────────────────────────────────────────────────────────────

    #[test]
    fn score_returns_none_when_any_term_is_absent_from_both() {
        assert_eq!(score("Alpha", "some body", "alpha missing"), None);
    }

    #[test]
    fn body_matched_only_when_a_term_hits_the_body() {
        let terms = tokenize_query("alpha");
        let title_only =
            score_note_text("alpha", "unrelated body", &terms, "alpha", false).expect("title hit");
        let body_hit = score_note_text("untitled", "about alpha here", &terms, "alpha", false)
            .expect("body hit");
        assert!(!title_only.body_matched);
        assert!(body_hit.body_matched);
    }

    #[test]
    fn ranks_a_title_hit_above_a_body_only_hit() {
        let title_hit = score("Release notes", "unrelated", "release").unwrap();
        let body_hit = score("Unrelated", "the release shipped", "release").unwrap();
        assert!(title_hit > body_hit);
    }

    #[test]
    fn rewards_a_title_prefix_over_a_mid_word_title_hit() {
        let prefix = score("Release notes", "", "release").unwrap();
        let mid_word = score("Pre-release", "", "release").unwrap();
        assert!(prefix > mid_word);
    }

    #[test]
    fn gives_a_contiguous_multi_term_phrase_a_title_bonus() {
        let phrase = score("Release notes draft", "", "release notes").unwrap();
        let split = score("Release the notes", "", "release notes").unwrap();
        assert!(phrase > split);
    }

    #[test]
    fn matches_a_term_that_lives_only_in_the_body() {
        assert!(score("Untitled", "mentions kubernetes once", "kubernetes").is_some());
    }

    #[test]
    fn caps_the_body_frequency_bonus() {
        // Count past BODY_FREQ_CAP+1 can't change the score (scan_term stops counting there).
        let six = score("Untitled", &"needle ".repeat(6), "needle").unwrap();
        let thousand = score("Untitled", &"needle ".repeat(1000), "needle").unwrap();
        assert_eq!(six, thousand);
        let two = score("Untitled", &"needle ".repeat(2), "needle").unwrap();
        assert_ne!(two, six);
    }

    #[test]
    fn word_start_boost_only_at_boundaries() {
        // "cat" mid-word in the title gets TITLE_TERM (+ prefix when at the very start? no) …
        let mid_word = score("Concatenate", "", "cat").unwrap();
        // … while a standalone word also gets the word-start boost.
        let word = score("My cat", "", "cat").unwrap();
        assert!(word > mid_word);
    }

    // ── buildSnippet ─────────────────────────────────────────────────────────────────────────────

    #[test]
    fn snippet_none_when_no_term_occurs_in_body() {
        assert_eq!(snippet_of("a plain body", &["missing"]), None);
        assert_eq!(snippet_of("", &["missing"]), None);
        assert_eq!(snippet_of("a plain body", &[]), None);
    }

    #[test]
    fn snippet_window_has_surrounding_ellipses() {
        let body = format!("{} needle {}", "x".repeat(200), "y".repeat(200));
        let snippet = snippet_of(&body, &["needle"]).expect("snippet");
        assert!(snippet.to_lowercase().contains("needle"));
        assert!(snippet.starts_with('…'));
        assert!(snippet.ends_with('…'));
        assert!(snippet.chars().count() < body.chars().count());
    }

    #[test]
    fn snippet_strips_markdown_markers_and_collapses_newlines() {
        let snippet = snippet_of("# Heading\n\nThe **needle** here", &["needle"]).expect("snippet");
        assert!(snippet.contains("needle"));
        assert!(!snippet.contains("**"));
        assert!(!snippet.contains('\n'));
    }

    #[test]
    fn snippet_omits_ellipsis_when_match_is_at_the_edge() {
        let snippet = snippet_of("needle at the very start", &["needle"]).expect("snippet");
        assert!(!snippet.starts_with('…'));
    }

    #[test]
    fn snippet_places_match_near_the_start_for_truncated_previews() {
        // Lots of leading text: the snippet must not bury the match deep behind context, or the
        // single-line, ellipsis-truncated list preview would clip the highlighted word off-screen.
        let body = format!(
            "{}fraction and some trailing context to fill the line",
            "word ".repeat(40)
        );
        let snippet = snippet_of(&body, &["fraction"]).expect("snippet");
        let snippet = snippet.to_lowercase();
        assert!(snippet.contains("fraction"));
        assert!(snippet.find("fraction").unwrap_or(usize::MAX) < 20);
    }

    #[test]
    fn snippet_keeps_match_when_length_changing_lowercase_chars_precede_it() {
        // 'İ'.toLowerCase() is two units, so content and its lowercase disagree in length; the
        // window must still land on the match rather than drifting off it.
        let body = format!("{} needle {}", "İ".repeat(60), "y".repeat(200));
        let snippet = snippet_of(&body, &["needle"]).expect("snippet");
        assert!(snippet.to_lowercase().contains("needle"));
    }

    // ── searchNotes ──────────────────────────────────────────────────────────────────────────────

    fn base_notes() -> Vec<Note> {
        vec![
            note("Alpha.md", "Alpha", 3, ""),
            note("Beta.md", "Beta", 2, ""),
            note("Gamma beta.md", "Gamma beta", 1, ""),
        ]
    }

    #[test]
    fn empty_query_returns_every_note_unscored_in_original_order() {
        let results = search_notes(&base_notes(), "   ");
        assert_eq!(ids(&results), vec!["Alpha.md", "Beta.md", "Gamma beta.md"]);
        assert!(results.iter().all(|result| result.score == 0.0));
        assert!(results.iter().all(|result| result.snippet.is_none()));
    }

    #[test]
    fn ranks_title_matches_preferring_the_prefix_word_start_hit() {
        let results = search_notes(&base_notes(), "beta");
        assert_eq!(ids(&results), vec!["Beta.md", "Gamma beta.md"]);
    }

    #[test]
    fn surfaces_a_body_only_match_and_attaches_a_snippet() {
        let mut notes = base_notes();
        notes[0].content = "this note talks about kubernetes a lot".to_string();
        let results = search_notes(&notes, "kubernetes");
        assert_eq!(ids(&results), vec!["Alpha.md"]);
        assert!(
            results[0]
                .snippet
                .as_deref()
                .unwrap_or("")
                .contains("kubernetes")
        );
    }

    #[test]
    fn floats_a_title_match_above_a_body_only_match_for_the_same_term() {
        let notes = vec![
            note("Mentions.md", "Mentions", 5, "we use docker in CI"),
            note("Docker.md", "Docker", 1, ""),
        ];
        let results = search_notes(&notes, "docker");
        assert_eq!(ids(&results), vec!["Docker.md", "Mentions.md"]);
    }

    #[test]
    fn requires_every_term_to_match_somewhere() {
        let mut notes = base_notes();
        notes[0].content = "alpha mentions widgets".to_string();
        assert_eq!(
            ids(&search_notes(&notes, "alpha widgets")),
            vec!["Alpha.md"]
        );
        assert!(search_notes(&notes, "alpha absent").is_empty());
    }

    #[test]
    fn orders_same_leaf_notes_deterministically_by_full_path_id() {
        // Same title, same updatedAt: every earlier sort key ties, so the final path-id tiebreak
        // decides — and must give the same result no matter how the store happened to list them.
        let inbox = note("Inbox/Notes.md", "Notes", 5, "");
        let archive = note("Archive/Notes.md", "Notes", 5, "");
        let expected = vec!["Archive/Notes.md".to_string(), "Inbox/Notes.md".to_string()];
        let forward = search_notes(&[inbox.clone(), archive.clone()], "notes");
        assert_eq!(ids(&forward), expected);
        let reverse = search_notes(&[archive, inbox], "notes");
        assert_eq!(ids(&reverse), expected);
    }

    // ── searchNotes — precomputed lowercase index ────────────────────────────────────────────────

    #[test]
    fn scores_and_snippets_against_the_supplied_lowercased_body() {
        // content carries the display (mixed-case) body; lower is the search index. A body hit is
        // found and the snippet preserves the original casing from content.
        let notes = vec![note("A.md", "A", 1, "About KUBERNETES clusters")];
        let lower = HashMap::from([("A.md".to_string(), "about kubernetes clusters".to_string())]);
        let results = search_notes_with_lower(&notes, "kubernetes", Some(&lower));
        assert_eq!(ids(&results), vec!["A.md"]);
        assert!(
            results[0]
                .snippet
                .as_deref()
                .unwrap_or("")
                .contains("KUBERNETES")
        );
    }

    #[test]
    fn rankings_are_identical_whether_or_not_the_index_is_supplied() {
        let corpus = vec![
            note("Alpha.md", "Alpha", 3, "docker compose notes"),
            note("Beta.md", "Beta", 2, "about DOCKER images"),
        ];
        let lower: HashMap<String, String> = corpus
            .iter()
            .map(|note| (note.meta.id.clone(), note.content.to_lowercase()))
            .collect();
        let indexed = search_notes_with_lower(&corpus, "docker", Some(&lower));
        let on_the_fly = search_notes(&corpus, "docker");
        assert_eq!(ids(&indexed), ids(&on_the_fly));
        assert_eq!(
            indexed
                .iter()
                .map(|r| r.snippet.clone())
                .collect::<Vec<_>>(),
            on_the_fly
                .iter()
                .map(|r| r.snippet.clone())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn supplied_index_is_authoritative_for_body_scoring() {
        // Proves the body text comes from lower_by_id, not content: the content mentions the term
        // but the index does not, so there is no body hit (and the title doesn't match either).
        let notes = vec![note("A.md", "A", 1, "mentions kubernetes")];
        let empty_index = HashMap::from([("A.md".to_string(), String::new())]);
        assert!(search_notes_with_lower(&notes, "kubernetes", Some(&empty_index)).is_empty());
    }

    #[test]
    fn corpus_variant_matches_title_only_until_the_body_is_loaded() {
        let notes: Vec<NoteMeta> = base_notes().into_iter().map(|note| note.meta).collect();
        // No bodies loaded yet: a body-only term matches nothing (title-only search).
        assert!(search_notes_in_corpus(&notes, &HashMap::new(), "kubernetes", None).is_empty());
        // Once Alpha's body lands, it appears with a snippet.
        let mut loaded = HashMap::new();
        loaded.insert(
            "Alpha.md".to_string(),
            "this note talks about kubernetes a lot".to_string(),
        );
        let results = search_notes_in_corpus(&notes, &loaded, "kubernetes", None);
        assert_eq!(ids(&results), vec!["Alpha.md"]);
        assert!(
            results[0]
                .snippet
                .as_deref()
                .unwrap_or("")
                .contains("kubernetes")
        );
        // A blank query still returns every note, unscored and in original order.
        assert_eq!(
            ids(&search_notes_in_corpus(&notes, &loaded, "   ", None)),
            vec!["Alpha.md", "Beta.md", "Gamma beta.md"]
        );
    }

    // ── Large-corpus stress (ported from search.stress.test.ts) ──────────────────────────────────
    //
    // The original runs 4000 notes × 220 words (≈6 MB) and compares wall-clock timings. This port
    // keeps the SEMANTIC guarantees (indexed == on-the-fly, capped count, every note matches) but
    // caps the corpus so the debug-mode test stays fast; absolute-time micro-benchmarks are not
    // asserted (they are flaky outside release builds and add no behavioural signal).

    const NOTE_COUNT: usize = 600;
    const WORDS_PER_NOTE: usize = 80;

    // A fixed vocabulary so the corpus is deterministic (no RNG) yet varied enough to rank.
    const VOCAB: [&str; 24] = [
        "alpha",
        "beta",
        "gamma",
        "kubernetes",
        "docker",
        "roadmap",
        "meeting",
        "invoice",
        "design",
        "retro",
        "budget",
        "release",
        "sprint",
        "backlog",
        "incident",
        "postmortem",
        "objective",
        "hiring",
        "latency",
        "cache",
        "pipeline",
        "storage",
        "search",
        "editor",
    ];

    fn make_corpus(count: usize, words_per_note: usize) -> (Vec<Note>, HashMap<String, String>) {
        let mut notes = Vec::with_capacity(count);
        let mut lower = HashMap::with_capacity(count);
        for i in 0..count {
            let id = format!("Folder{}/Note {}.md", i % 50, i);
            let words: Vec<&str> = (0..words_per_note)
                .map(|j| VOCAB[(i * 7 + j * 13) % VOCAB.len()])
                .collect();
            let body = words.join(" ");
            notes.push(note(
                &id,
                &format!("Note {} {}", i, VOCAB[i % VOCAB.len()]),
                (count - i) as i64,
                &body,
            ));
            lower.insert(id, body.to_lowercase());
        }
        (notes, lower)
    }

    #[test]
    fn stress_indexed_and_on_the_fly_paths_agree() {
        let (notes, lower) = make_corpus(NOTE_COUNT, WORDS_PER_NOTE);
        let indexed = search_notes_with_lower(&notes, "kubernetes docker", Some(&lower));
        let without = search_notes(&notes, "kubernetes docker");
        assert_eq!(ids(&indexed), ids(&without));
    }

    #[test]
    fn stress_keystroke_burst_stays_consistent_and_responsive() {
        let (notes, lower) = make_corpus(NOTE_COUNT, WORDS_PER_NOTE);
        // Type "kubernetes" one character at a time, the way the search box drives scoring.
        let keystrokes = ["k", "ku", "kub", "kube", "kuber", "kubernetes"];
        let started = std::time::Instant::now();
        let mut last_count = 0usize;
        for query in keystrokes {
            let indexed = search_notes_with_lower(&notes, query, Some(&lower));
            let on_the_fly = search_notes(&notes, query);
            assert_eq!(ids(&indexed), ids(&on_the_fly), "query {query:?}");
            last_count = indexed.len();
        }
        let elapsed = started.elapsed();
        assert!(
            last_count > 0,
            "a large slice of the corpus matches 'kubernetes'"
        );
        // Generous absolute budget (debug builds): guards against an accidental uncapped rescan.
        assert!(
            elapsed.as_millis() < 1500,
            "keystroke burst took {elapsed:?}"
        );
    }

    #[test]
    fn stress_caps_body_occurrence_count_for_a_repeated_term() {
        // The scorer only uses min(count-1, BODY_FREQ_CAP), so it must stop counting past the cap.
        // Focused corpus: each note repeats the term many times; an uncapped tally would walk every
        // occurrence. This is the regression guard — it fails loudly if the cap is removed.
        const TERM: &str = "kubernetes";
        const REPEATS: usize = 400;
        const N: usize = 200;
        let body = format!("{TERM} ").repeat(REPEATS);
        let dense: Vec<Note> = (0..N)
            .map(|i| {
                note(
                    &format!("D/Note {i}.md"),
                    &format!("Note {i}"),
                    (N - i) as i64,
                    &body,
                )
            })
            .collect();
        let dense_lower: HashMap<String, String> = dense
            .iter()
            .map(|note| (note.meta.id.clone(), note.content.clone()))
            .collect();

        // Ranking correctness is covered by search.test.ts — here we guard the cap keeps the pass
        // cheap despite N×REPEATS hits, and that every note matches (the term is throughout).
        let started = std::time::Instant::now();
        let results = search_notes_with_lower(&dense, TERM, Some(&dense_lower));
        let elapsed = started.elapsed();
        assert_eq!(results.len(), N);
        assert!(elapsed.as_millis() < 1500, "capped pass took {elapsed:?}");
        // A 400× repeated body must score exactly like a 6× repeated one (both saturate the cap).
        let terms = vec![TERM.to_string()];
        let saturated = score_note_text("note 0", &"kubernetes ".repeat(6), &terms, TERM, false)
            .expect("match")
            .score;
        let dense_score = results[0].score;
        assert_eq!(dense_score, saturated);
    }
}

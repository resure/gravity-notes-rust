//! Pure helpers for `[[wiki links]]`: finding them in a body, resolving a target to a note id, and
//! inverting the link graph into backlinks — the Rust port of `src/wikiLinks.ts`. No I/O, no UI: the
//! corpus is loaded above this module and passed in, like [`crate::search`].
//!
//! A link's target is matched to a note by *title* (the file-name leaf without `.md`),
//! case-insensitively. `Folder/Note` also tries an explicit path, while `/Note` resolves only from
//! the vault root. An `|alias` (Obsidian-style display text) and a `#heading` anchor are accepted and
//! ignored for resolution. On disk the note keeps the literal `[[target]]`, so it round-trips through
//! any Markdown tool.
//!
//! Char offsets: [`WikiLinkRef::index`]/[`WikiLinkRef::length`] are Unicode scalar (char) offsets,
//! not the UTF-16 code-unit offsets JavaScript uses; the window arithmetic is otherwise identical.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::note_text::{MD_EXT, de_markdown_inline, dirname, title_from_file_name};
use crate::search::text::{
    char_index_to_byte, char_len, compare_locale_insensitive, find_from, is_word_char, js_trim,
    rfind_at_or_before, slice_chars,
};
use crate::types::NoteMeta;

/// One `[[target]]` occurrence found in a note body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiLinkRef {
    /// Raw text between the brackets, trimmed (may still carry an `|alias` / `#heading`).
    pub target: String,
    /// Char offset of the opening `[[` in the source body (for snippet building).
    pub index: usize,
    /// Length of the whole `[[…]]` match, in chars.
    pub length: usize,
}

// A link is `[[` … `]]` with at least one inner char that isn't a bracket or newline — so it never
// spans lines and `[[a]b]]` / `[[]]` don't match. Global, since a body can hold many.
static WIKI_LINK_RE: LazyLock<Regex> =
    // Constant pattern: construction cannot fail, so this `expect` is unreachable on user data.
    LazyLock::new(|| Regex::new(r"\[\[([^\[\]\n]+)\]\]").expect("constant wiki-link pattern"));

/// Every `[[target]]` occurrence in `text` (empty/whitespace-only targets are skipped).
pub fn extract_wiki_links(text: &str) -> Vec<WikiLinkRef> {
    let mut out = Vec::new();
    let mut scanned_bytes = 0usize;
    let mut scanned_chars = 0usize;
    for caps in WIKI_LINK_RE.captures_iter(text) {
        let Some(whole) = caps.get(0) else {
            continue;
        };
        scanned_chars += text[scanned_bytes..whole.start()].chars().count();
        let length = whole.as_str().chars().count();
        let target = caps
            .get(1)
            .map(|inner| js_trim(inner.as_str()).to_string())
            .unwrap_or_default();
        scanned_bytes = whole.end();
        scanned_chars += length;
        if target.is_empty() {
            continue;
        }
        out.push(WikiLinkRef {
            target,
            index: scanned_chars - length,
            length,
        });
    }
    out
}

/// Strip an `|alias` and a `#heading` anchor off a target, leaving just the note reference.
pub fn normalize_target(target: &str) -> String {
    // JS `target.split('|', 1)[0]` = everything before the first `|` (or the whole string).
    let reference = target.split('|').next().unwrap_or("");
    let reference = match reference.find('#') {
        Some(hash) => &reference[..hash], // drop a #heading anchor
        None => reference,
    };
    js_trim(reference).to_string()
}

/// A link's inside split into the note it names and its display text (`Note|text`), if any.
///
/// Mirrors `splitWikiTarget`: `name` is the raw text before the first `|`, and `alias` is the raw
/// text after it (`None` when absent or whitespace-only).
pub fn split_wiki_target(inner: &str) -> (String, Option<String>) {
    match inner.find('|') {
        None => (inner.to_string(), None),
        Some(bar) => {
            let alias = &inner[bar + 1..];
            (
                inner[..bar].to_string(),
                if js_trim(alias).is_empty() {
                    None
                } else {
                    Some(alias.to_string())
                },
            )
        }
    }
}

/// `note.id.replace(/\.md$/i, '')` — strip one trailing Markdown extension.
fn strip_md_extension(id: &str) -> String {
    if id.to_lowercase().ends_with(MD_EXT) {
        id[..id.len() - MD_EXT.len()].to_string()
    } else {
        id.to_string()
    }
}

/// The `[[…]]` target that addresses `note` unambiguously: its plain title when no other note shares
/// that title (case-insensitively), otherwise an explicit `Folder/Title` path, prefixing `/` for
/// root-level notes so the target resolves from the vault root.
pub fn wiki_link_target_for(note: &NoteMeta, notes: &[NoteMeta]) -> String {
    let lower = note.title.to_lowercase();
    let shared = notes
        .iter()
        .filter(|other| other.title.to_lowercase() == lower)
        .count()
        > 1;
    if !shared {
        return note.title.clone();
    }
    let path = strip_md_extension(&note.id);
    if path.contains('/') {
        path
    } else {
        format!("/{path}")
    }
}

/// A `[[…]]` target that can be copied and *re-resolved from any note*, or `None` when the note's
/// name can't be represented in wiki-link syntax (`[`, `]`, `|`, newline, `#` in a folder segment
/// contributing an anchor …) or resolves ambiguously.
///
/// Mirrors `copyableWikiLinkTargetFor`: try [`wiki_link_target_for`], then the exact root-relative
/// `/path` spelling, and accept the first whose `[[target]]` extracts as a single whole-string link
/// that resolves back to exactly this note. The second candidate is what rescues titles such as
/// `Topic.md.md` (whose bare title looks like a `Topic.md` reference).
pub fn copyable_wiki_link_target_for(note: &NoteMeta, notes: &[NoteMeta]) -> Option<String> {
    let resolve = create_wiki_link_resolver(notes);
    for target in [wiki_link_target_for(note, notes), format!("/{}", note.id)] {
        let text = format!("[[{target}]]");
        let links = extract_wiki_links(&text);
        let resolves_back = links.len() == 1
            && links[0].index == 0
            && links[0].length == char_len(&text)
            && resolve(&links[0].target, "").as_deref() == Some(note.id.as_str());
        if resolves_back {
            return Some(target);
        }
    }
    None
}

/// Pre-indexed note list, so a batch of resolutions (e.g. [`build_backlinks`]) is O(1) per link
/// instead of re-scanning every note. `by_id` maps a lowercased id → its note; `by_title` maps a
/// lowercased title → every note carrying it (the same-folder/shallowest tiebreak runs over this).
struct ResolveIndex {
    by_id: HashMap<String, NoteMeta>,
    by_title: HashMap<String, Vec<NoteMeta>>,
}

/// Build the [`ResolveIndex`] for `notes` once, to be shared across many [`resolve_with`] calls.
fn build_resolve_index(notes: &[NoteMeta]) -> ResolveIndex {
    let mut by_id: HashMap<String, NoteMeta> = HashMap::new();
    let mut by_title: HashMap<String, Vec<NoteMeta>> = HashMap::new();
    for note in notes {
        // First-wins, matching the old `notes.find(...)`: if two ids lowercase to the same string
        // (case-only-duplicate ids, possible on a case-sensitive filesystem), the earlier note in
        // the list resolves an explicit-path link, not the later one.
        by_id
            .entry(note.id.to_lowercase())
            .or_insert_with(|| note.clone());
        by_title
            .entry(note.title.to_lowercase())
            .or_default()
            .push(note.clone());
    }
    ResolveIndex { by_id, by_title }
}

/// Map-based core of [`resolve_wiki_link`]: resolve a `[[target]]` against a prebuilt index. Same
/// rules — explicit path first, else by title with the same-folder/shallowest/lexicographic
/// tiebreak — but lookups are O(1), so a whole backlink scan avoids the O(N²) re-filter.
fn resolve_with(target: &str, from_id: &str, index: &ResolveIndex) -> Option<String> {
    let reference = normalize_target(target);
    if reference.is_empty() {
        return None;
    }

    if reference.contains('/') {
        let from_root = reference.starts_with('/');
        let path = if from_root {
            &reference[1..]
        } else {
            reference.as_str()
        };
        // `(path.toLowerCase().endsWith(MD_EXT) ? path : path + MD_EXT).toLowerCase()`
        let candidate = if path.to_lowercase().ends_with(MD_EXT) {
            path.to_string()
        } else {
            format!("{path}{MD_EXT}")
        };
        if let Some(exact) = index.by_id.get(&candidate.to_lowercase()) {
            return Some(exact.id.clone());
        }
        if from_root {
            // A leading slash resolves ONLY from the vault root — no same-title fallback.
            return None;
        }
    }

    let want_title = title_from_file_name(&reference).to_lowercase();
    let matches = index.by_title.get(&want_title)?;
    if matches.is_empty() {
        return None;
    }
    if matches.len() == 1 {
        return Some(matches[0].id.clone());
    }

    let from_dir = dirname(from_id);
    let mut candidates: Vec<&NoteMeta> = matches.iter().collect();
    candidates.sort_by(|a, b| {
        let a_same = if dirname(&a.id) == from_dir { 0u8 } else { 1 };
        let b_same = if dirname(&b.id) == from_dir { 0u8 } else { 1 };
        a_same
            .cmp(&b_same) // same folder as the linker wins
            .then_with(|| a.id.split('/').count().cmp(&b.id.split('/').count())) // then shallowest
            .then_with(|| compare_locale_insensitive(&a.id, &b.id)) // then a stable tiebreak
    });
    candidates.first().map(|note| note.id.clone())
}

/// Resolve a `[[target]]` to a note id, relative to the note it was written in (`from_id`). Returns
/// `None` when nothing matches. A leading slash resolves only from the vault root; other paths are
/// tried explicitly, then by title. When several notes share a title, prefer one in the same folder
/// as `from_id`, then the shallowest path, then the lexicographically-first id (so it's stable).
pub fn resolve_wiki_link(target: &str, from_id: &str, notes: &[NoteMeta]) -> Option<String> {
    resolve_with(target, from_id, &build_resolve_index(notes))
}

/// A reusable resolver over one snapshot of the notes list — the batch form of
/// [`resolve_wiki_link`], so a caller resolving MANY links (the editor decorating a whole document,
/// per keystroke) pays the O(N) index build once instead of per link.
///
/// The rules are literally the same function, which is the point: "is this link broken?" must never
/// drift from "where does this link go?".
pub fn create_wiki_link_resolver(notes: &[NoteMeta]) -> impl Fn(&str, &str) -> Option<String> {
    let index = build_resolve_index(notes);
    move |target: &str, from_id: &str| resolve_with(target, from_id, &index)
}

// Context window kept around a backlink occurrence, mirroring search's snippet sizing.
const CONTEXT_LEAD: usize = 30;
const CONTEXT_MAX: usize = 160;

/// A readable one-line snippet of `body` around `link`, lightly de-Markdowned, with `…` when clipped.
fn backlink_snippet(body: &str, link: &WikiLinkRef) -> String {
    let body_len = char_len(body);
    let mut start = link.index.saturating_sub(CONTEXT_LEAD);
    if start > 0 {
        if let Some(space) = find_from(body, " ", start) {
            if space < link.index {
                start = space + 1;
            }
        }
    }
    let match_end = link.index + link.length;
    let mut end = body_len.min((match_end + CONTEXT_LEAD).max(start + CONTEXT_MAX));
    if end < body_len {
        if let Some(space) = rfind_at_or_before(body, ' ', end) {
            if space > match_end {
                end = space;
            }
        }
    }
    let window = slice_chars(body, start, end);
    // Render a `[[x|y]]` as its target only (no brackets) before de-Markdowning.
    let replaced = WIKI_LINK_RE.replace_all(window, |caps: &regex::Captures<'_>| {
        normalize_target(caps.get(1).map(|inner| inner.as_str()).unwrap_or(""))
    });
    let cleaned = de_markdown_inline(&replaced);
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        cleaned,
        if end < body_len { "…" } else { "" }
    )
}

/// True when `query` sits at a word boundary inside `title` (so "notes" matches "Release notes").
fn title_word_starts_with(title: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let mut from = 0usize;
    loop {
        let Some(index) = find_from(title, query, from) else {
            return false;
        };
        let byte_index = char_index_to_byte(title, index);
        let previous = title[..byte_index].chars().next_back();
        if previous.map_or(true, |ch| !is_word_char(ch)) {
            return true;
        }
        // JS advances one code unit; char offsets are 1:1 with code units for BMP text.
        from = index + 1;
    }
}

/// Rank notes as `[[` autocomplete suggestions for `query`, best first (title match: exact ≫ prefix
/// ≫ word-start ≫ substring; a same-folder note as `from_id` gets a small nudge; the linking note
/// itself is never suggested). An empty `query` lists notes by most-recently-updated.
pub const SUGGEST_LIMIT: usize = 8;

/// Rank notes as `[[` autocomplete suggestions for `query`, best first. Pure, so it's shared by the
/// editor's suggest popup and unit tests. See [`SUGGEST_LIMIT`] for the original's default cap.
pub fn suggest_wiki_targets(
    query: &str,
    notes: &[NoteMeta],
    from_id: &str,
    limit: usize,
) -> Vec<NoteMeta> {
    let q = js_trim(query).to_lowercase();
    let from_dir = dirname(from_id);
    let mut scored: Vec<(u32, NoteMeta)> = Vec::new();
    for note in notes {
        if note.id == from_id {
            continue; // don't suggest linking a note to itself
        }
        let title = note.title.to_lowercase();
        let score = if q.is_empty() {
            0
        } else if title == q {
            100
        } else if title.starts_with(&q) {
            80
        } else if title_word_starts_with(&title, &q) {
            60
        } else if title.contains(&q) {
            40
        } else {
            continue;
        };
        let score = if dirname(&note.id) == from_dir {
            score + 5
        } else {
            score
        };
        scored.push((score, note.clone()));
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| updated_at(&b.1).cmp(&updated_at(&a.1)))
            .then_with(|| compare_locale_insensitive(&a.1.title, &b.1.title))
            .then_with(|| compare_locale_insensitive(&a.1.id, &b.1.id))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(_, note)| note)
        .collect()
}

fn updated_at(note: &NoteMeta) -> i64 {
    note.updated_at.unwrap_or(0)
}

/// One note that links to a given target, with the context around each of its links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BacklinkSource {
    /// The linking note.
    pub note: NoteMeta,
    /// A one-line context snippet for each `[[…]]` in this note that points at the target.
    pub contexts: Vec<String>,
}

/// One linking note in the (snippet-free) backlink inversion: the note plus the raw `[[…]]` refs in
/// it that resolve to the target. Holds link positions, not snippet strings — snippets are sliced
/// lazily in [`materialize_backlinks`] only for the target a view actually asks for, so a corpus
/// change never pays to snippet+sort every bucket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BacklinkBucketEntry {
    pub note: NoteMeta,
    /// The raw wiki-link refs in `note` that resolve to this bucket's target (positions preserved).
    pub links: Vec<WikiLinkRef>,
}

/// Sort backlink sources newest-updated first, then by title, then id (stable).
fn sort_backlink_sources(sources: &mut [BacklinkSource]) {
    sources.sort_by(|a, b| {
        updated_at(&b.note)
            .cmp(&updated_at(&a.note))
            .then_with(|| compare_locale_insensitive(&a.note.title, &b.note.title))
            .then_with(|| compare_locale_insensitive(&a.note.id, &b.note.id))
    });
}

/// Invert the link graph in one pass — WITHOUT building snippet strings or sorting. Returns
/// `targetId → the linking notes` (each carrying the raw `[[…]]` refs that point at it). This is the
/// cheap part (resolve + group); the expensive part (slicing a context snippet per link, per bucket)
/// is deferred to [`materialize_backlinks`], called only for the open note's bucket.
///
/// Build this ONCE per corpus change (it depends only on the notes + their links, not which note is
/// open); a note's backlinks are then an O(1) map get + a cheap snippet pass on open. `links_by_id`
/// is the precomputed `id → extract_wiki_links(body)` index; without it the inversion is empty (the
/// original's fallback comment is stale: it no longer takes the bodies, so callers must supply the
/// index — [`build_backlink_index`] extracts from the corpus for them).
pub fn build_backlink_inversion(
    notes: &[NoteMeta],
    links_by_id: Option<&HashMap<String, Vec<WikiLinkRef>>>,
) -> HashMap<String, Vec<BacklinkBucketEntry>> {
    // Build the resolution index once, not per link — keeps the whole pass O(N·L), not O(N²·L).
    let index = build_resolve_index(notes);
    let mut map: HashMap<String, Vec<BacklinkBucketEntry>> = HashMap::new();
    for note in notes {
        // Prefer the precomputed links; skip a note with none.
        let Some(links) = links_by_id.and_then(|index| index.get(&note.id)) else {
            continue;
        };
        if links.is_empty() {
            continue;
        }
        // Group this note's links by the target they resolve to, so a note linking to the same target
        // twice contributes one bucket entry carrying both raw refs.
        let mut per_target: Vec<(String, Vec<WikiLinkRef>)> = Vec::new();
        for link in links {
            let Some(target) = resolve_with(&link.target, &note.id, &index) else {
                continue;
            };
            if target == note.id {
                continue; // a note linking to itself isn't a backlink
            }
            match per_target
                .iter_mut()
                .find(|(existing, _)| *existing == target)
            {
                Some((_, refs)) => refs.push(link.clone()),
                None => per_target.push((target, vec![link.clone()])),
            }
        }
        for (target, refs) in per_target {
            map.entry(target).or_default().push(BacklinkBucketEntry {
                note: note.clone(),
                links: refs,
            });
        }
    }
    map
}

/// Slice a context snippet per link + sort, for ONE bucket — the snippet/sort work the old eager
/// build did for *every* bucket up front. Called only for the open note's bucket (usually a handful
/// of sources), so it's negligible even though it touches each linking note's body. Returns a fresh,
/// sorted [`BacklinkSource`] list; an empty bucket yields `[]`.
///
/// `notes_by_id` (optional) maps id → the CURRENT note meta. The inversion is cached across plain
/// edits, so the `note` it stored can carry a stale `updatedAt`/title after a prose-only save; pass
/// the live map so display + the newest-first sort use the current meta without rebuilding the whole
/// inversion.
pub fn materialize_backlinks(
    bucket: &[BacklinkBucketEntry],
    corpus: &HashMap<String, String>,
    notes_by_id: Option<&HashMap<String, NoteMeta>>,
) -> Vec<BacklinkSource> {
    if bucket.is_empty() {
        return Vec::new();
    }
    let mut sources: Vec<BacklinkSource> = bucket
        .iter()
        .map(|entry| {
            // live meta when available (else the cached ref)
            let fresh = notes_by_id
                .and_then(|map| map.get(&entry.note.id))
                .cloned()
                .unwrap_or_else(|| entry.note.clone());
            let body = corpus.get(&entry.note.id).map(String::as_str).unwrap_or("");
            BacklinkSource {
                note: fresh,
                contexts: entry
                    .links
                    .iter()
                    .map(|link| backlink_snippet(body, link))
                    .collect(),
            }
        })
        .collect();
    sort_backlink_sources(&mut sources);
    sources
}

/// Invert the whole link graph in one pass: `targetId → the notes that link to it` (each with the
/// context around every such link), buckets pre-sorted. The eager, snippet-building form kept for
/// direct/test callers; the hot path uses [`build_backlink_inversion`] + [`materialize_backlinks`] so
/// only the viewed bucket pays for snippets.
///
/// `links_by_id` is an optional precomputed index of `id → extract_wiki_links(body)`. When the
/// caller keeps a warm corpus, pass it so each note's links aren't re-extracted with the link regex.
/// Omit it and links are extracted from `corpus` here, so direct callers/tests still work.
pub fn build_backlink_index(
    notes: &[NoteMeta],
    corpus: &HashMap<String, String>,
    links_by_id: Option<&HashMap<String, Vec<WikiLinkRef>>>,
) -> HashMap<String, Vec<BacklinkSource>> {
    let extracted: HashMap<String, Vec<WikiLinkRef>>;
    let links: &HashMap<String, Vec<WikiLinkRef>> = match links_by_id {
        Some(links) => links,
        None => {
            extracted = corpus
                .iter()
                .map(|(id, body)| (id.clone(), extract_wiki_links(body)))
                .collect();
            &extracted
        }
    };
    build_backlink_inversion(notes, Some(links))
        .into_iter()
        .map(|(target, bucket)| (target, materialize_backlinks(&bucket, corpus, None)))
        .collect()
}

/// Every note (other than the target itself) whose body links to `target_id` via a `[[wiki link]]`,
/// with the context around each link. Ordered most-recently-updated first, then by title, then id.
/// A thin lookup over [`build_backlink_index`]; on the hot path (open after open) callers should keep
/// the index memoized across switches and look up directly, rather than rebuilding it here per
/// target.
pub fn build_backlinks(
    target_id: &str,
    notes: &[NoteMeta],
    corpus: &HashMap<String, String>,
    links_by_id: Option<&HashMap<String, Vec<WikiLinkRef>>>,
) -> Vec<BacklinkSource> {
    build_backlink_index(notes, corpus, links_by_id)
        .remove(target_id)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a note list from ids (title derived from the leaf), with descending `updatedAt`.
    fn notes_from(ids: &[&str]) -> Vec<NoteMeta> {
        ids.iter()
            .enumerate()
            .map(|(i, id)| NoteMeta {
                id: id.to_string(),
                title: title_from_file_name(id),
                updated_at: Some(1000 - i as i64),
                preview: None,
            })
            .collect()
    }

    fn corpus(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(id, body)| (id.to_string(), body.to_string()))
            .collect()
    }

    fn linked_corpus_index(corpus: &HashMap<String, String>) -> HashMap<String, Vec<WikiLinkRef>> {
        corpus
            .iter()
            .map(|(id, body)| (id.clone(), extract_wiki_links(body)))
            .collect()
    }

    fn source_ids(sources: &[BacklinkSource]) -> Vec<String> {
        sources
            .iter()
            .map(|source| source.note.id.clone())
            .collect()
    }

    fn source_titles(notes: &[NoteMeta]) -> Vec<String> {
        notes.iter().map(|note| note.title.clone()).collect()
    }

    // ── extractWikiLinks ────────────────────────────────────────────────────────────────────────

    #[test]
    fn extract_finds_each_link_with_its_position_and_trims_the_target() {
        let text = "see [[ Roadmap ]] and [[Ideas]].";
        let links = extract_wiki_links(text);
        assert_eq!(
            links
                .iter()
                .map(|link| link.target.clone())
                .collect::<Vec<_>>(),
            vec!["Roadmap", "Ideas"]
        );
        assert_eq!(links[0].index, 4);
        let matched: String = text
            .chars()
            .skip(links[0].index)
            .take(links[0].length)
            .collect();
        assert_eq!(matched, "[[ Roadmap ]]");
    }

    #[test]
    fn extract_skips_empty_targets_and_never_spans_a_newline() {
        assert!(extract_wiki_links("[[]] and [[   ]]").is_empty());
        assert!(extract_wiki_links("[[a\nb]]").is_empty());
    }

    #[test]
    fn extract_does_not_match_malformed_bracket_runs() {
        assert!(extract_wiki_links("[notes](x) and [[a]b]]").is_empty());
    }

    #[test]
    fn extract_finds_the_inner_link_when_brackets_are_left_malformed() {
        // The regex's leftmost-first scan starts one char later when the outer `[[[` fails.
        let links = extract_wiki_links("[[[a]]");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target, "a");
        assert_eq!(links[0].index, 1);
        assert_eq!(links[0].length, 5);
    }

    // ── normalizeTarget / splitWikiTarget ──────────────────────────────────────────────────────

    #[test]
    fn normalize_strips_alias_and_heading_then_trims() {
        assert_eq!(normalize_target("Roadmap"), "Roadmap");
        assert_eq!(normalize_target("Roadmap|the plan"), "Roadmap");
        assert_eq!(normalize_target("Roadmap#Q3"), "Roadmap");
        assert_eq!(normalize_target("Roadmap#Q3|later"), "Roadmap");
        assert_eq!(normalize_target("  Roadmap  "), "Roadmap");
        assert_eq!(normalize_target(""), "");
    }

    #[test]
    fn split_target_separates_name_and_alias() {
        assert_eq!(split_wiki_target("Note"), ("Note".to_string(), None));
        assert_eq!(
            split_wiki_target("Note|Display text"),
            ("Note".to_string(), Some("Display text".to_string()))
        );
        // The alias is returned raw (untrimmed) when non-blank, and dropped when blank.
        assert_eq!(
            split_wiki_target("Note|  spaced  "),
            ("Note".to_string(), Some("  spaced  ".to_string()))
        );
        assert_eq!(split_wiki_target("Note|   "), ("Note".to_string(), None));
        assert_eq!(split_wiki_target("Note|"), ("Note".to_string(), None));
    }

    // ── resolveWikiLink ────────────────────────────────────────────────────────────────────────

    #[test]
    fn resolve_matches_by_title_case_insensitively() {
        let notes = notes_from(&["Roadmap.md", "Ideas.md"]);
        assert_eq!(
            resolve_wiki_link("roadmap", "Ideas.md", &notes).as_deref(),
            Some("Roadmap.md")
        );
    }

    #[test]
    fn resolve_returns_none_when_nothing_matches() {
        assert_eq!(
            resolve_wiki_link("Missing", "Ideas.md", &notes_from(&["Ideas.md"])),
            None
        );
    }

    #[test]
    fn resolve_ignores_alias_and_heading_anchor() {
        let notes = notes_from(&["Roadmap.md"]);
        assert_eq!(
            resolve_wiki_link("Roadmap|the plan", "Ideas.md", &notes).as_deref(),
            Some("Roadmap.md")
        );
        assert_eq!(
            resolve_wiki_link("Roadmap#Q3", "Ideas.md", &notes).as_deref(),
            Some("Roadmap.md")
        );
        assert_eq!(
            resolve_wiki_link("Roadmap#Q3|later", "Ideas.md", &notes).as_deref(),
            Some("Roadmap.md")
        );
    }

    #[test]
    fn resolve_maps_an_explicit_folder_path_to_that_exact_note() {
        let notes = notes_from(&["Roadmap.md", "Work/Roadmap.md"]);
        assert_eq!(
            resolve_wiki_link("Work/Roadmap", "Ideas.md", &notes).as_deref(),
            Some("Work/Roadmap.md")
        );
        assert_eq!(
            resolve_wiki_link("Work/Roadmap.md", "Ideas.md", &notes).as_deref(),
            Some("Work/Roadmap.md")
        );
    }

    #[test]
    fn resolve_handles_explicit_vault_root_targets() {
        let notes = notes_from(&["Shared.md", "Work/Shared.md", "Work/Other.md"]);
        let resolver = create_wiki_link_resolver(&notes);
        let cases = [
            ("/Shared", "Shared.md"),
            ("/shared.MD", "Shared.md"),
            ("/Shared|root note", "Shared.md"),
            ("/SHARED#Heading|root note", "Shared.md"),
            ("/Work/Shared", "Work/Shared.md"),
            ("/work/shared.md#Heading|nested note", "Work/Shared.md"),
        ];
        for (target, expected) in cases {
            assert_eq!(
                resolve_wiki_link(target, "Work/Other.md", &notes).as_deref(),
                Some(expected),
                "resolveWikiLink({target:?})"
            );
            assert_eq!(
                resolver(target, "Work/Other.md").as_deref(),
                Some(expected),
                "createWikiLinkResolver({target:?})"
            );
        }
    }

    #[test]
    fn resolve_does_not_fall_back_to_same_title_for_a_missing_vault_root_target() {
        let notes = notes_from(&["Work/Shared.md", "Work/Other.md"]);
        let resolver = create_wiki_link_resolver(&notes);
        for target in [
            "/Shared",
            "/Missing/Shared",
            "/Missing/Shared.md#Heading|alias",
        ] {
            assert_eq!(
                resolve_wiki_link(target, "Work/Other.md", &notes),
                None,
                "resolveWikiLink({target:?})"
            );
            assert_eq!(
                resolver(target, "Work/Other.md"),
                None,
                "createWikiLinkResolver({target:?})"
            );
        }
    }

    #[test]
    fn resolve_keeps_title_fallback_for_an_unresolved_folder_path_without_leading_slash() {
        let notes = notes_from(&["Shared.md", "Work/Shared.md"]);
        assert_eq!(
            resolve_wiki_link("Missing/Shared", "Work/Other.md", &notes).as_deref(),
            Some("Work/Shared.md")
        );
    }

    #[test]
    fn resolve_prefers_a_same_folder_note_when_a_bare_title_is_ambiguous() {
        let notes = notes_from(&["Notes.md", "Work/Notes.md", "Archive/Notes.md"]);
        assert_eq!(
            resolve_wiki_link("Notes", "Work/Plan.md", &notes).as_deref(),
            Some("Work/Notes.md")
        );
        // From a root note, the shallowest (root) wins.
        assert_eq!(
            resolve_wiki_link("Notes", "Other.md", &notes).as_deref(),
            Some("Notes.md")
        );
    }

    #[test]
    fn resolve_breaks_remaining_ties_on_shallowest_then_lexicographically_first_id() {
        // Neither is in the linker's folder; the shallower (Alpha/Zeta, both depth 2) beat
        // Inbox/Sub, and between the two equally-deep candidates the lexicographic id wins.
        let notes = notes_from(&["Zeta/Notes.md", "Alpha/Notes.md", "Inbox/Sub/Notes.md"]);
        assert_eq!(
            resolve_wiki_link("Notes", "Elsewhere/Plan.md", &notes).as_deref(),
            Some("Alpha/Notes.md")
        );
    }

    // ── wikiLinkTargetFor ──────────────────────────────────────────────────────────────────────

    #[test]
    fn wiki_link_target_keeps_a_plain_title_when_unambiguous() {
        let notes = notes_from(&["Root.md", "Work/Nested.md"]);
        let targets: Vec<String> = notes
            .iter()
            .map(|note| wiki_link_target_for(note, &notes))
            .collect();
        assert_eq!(targets, vec!["Root", "Nested"]);
    }

    #[test]
    fn wiki_link_target_uses_an_explicit_path_for_case_insensitively_shared_titles() {
        let notes = notes_from(&["Shared.md", "Work/shared.md", "Archive/Shared.md"]);
        let targets: Vec<String> = notes
            .iter()
            .map(|note| wiki_link_target_for(note, &notes))
            .collect();
        assert_eq!(targets, vec!["/Shared", "Work/shared", "Archive/Shared"]);
        for from_id in ["Other.md", "Work/Other.md", "Archive/Other.md"] {
            let resolved: Vec<String> = targets
                .iter()
                .map(|target| resolve_wiki_link(target, from_id, &notes).expect("resolves"))
                .collect();
            assert_eq!(
                resolved,
                notes.iter().map(|note| note.id.clone()).collect::<Vec<_>>()
            );
        }
    }

    // ── copyableWikiLinkTargetFor ──────────────────────────────────────────────────────────────

    #[test]
    fn copyable_target_is_extractable_and_context_independent() {
        let cases = [
            ("Plan.md", "Other.md", "Plan"),
            ("Work/Plan.md", "Other.md", "Plan"),
            ("Shared.md", "Work/Shared.md", "/Shared"),
            ("Work/shared.md", "Shared.md", "Work/shared"),
            ("Topic.md.md", "Topic.md", "/Topic.md.md"),
            ("Work/Topic.md.md", "Work/Topic.md", "/Work/Topic.md.md"),
            ("Folder#section/Plan.md", "Other.md", "Plan"),
        ];
        for (id, other_id, expected) in cases {
            let notes = notes_from(&[id, other_id]);
            let target = copyable_wiki_link_target_for(&notes[0], &notes)
                .unwrap_or_else(|| panic!("expected a copyable target for {id}"));
            assert_eq!(target, expected, "copyable target for {id}");
            let text = format!("[[{target}]]");
            let links = extract_wiki_links(&text);
            assert_eq!(
                links,
                vec![WikiLinkRef {
                    target: expected.to_string(),
                    index: 0,
                    length: text.chars().count(),
                }],
                "extractable target for {id}"
            );
            for from in ["Other.md", "Work/Other.md", "Archive/Other.md"] {
                assert_eq!(
                    resolve_wiki_link(&links[0].target, from, &notes).as_deref(),
                    Some(id),
                    "resolve copied target {expected:?} for {id} from {from}"
                );
            }
        }
    }

    #[test]
    fn copyable_target_refuses_a_filename_wiki_syntax_cannot_represent() {
        for id in ["C#.md", "A[B].md", "A]B.md", "A|B.md", "A\nB.md"] {
            let notes = notes_from(&[id, "C.md", "A.md"]);
            assert_eq!(
                copyable_wiki_link_target_for(&notes[0], &notes),
                None,
                "expected refusal for {id:?}"
            );
        }
    }

    #[test]
    fn copyable_target_refuses_an_ambiguous_title_whose_path_cannot_be_represented() {
        let notes = notes_from(&["Folder#section/Plan.md", "Plan.md"]);
        assert_eq!(copyable_wiki_link_target_for(&notes[0], &notes), None);
    }

    #[test]
    fn copyable_target_refuses_a_case_only_duplicate_the_resolver_cannot_address() {
        let notes = notes_from(&["Work/Plan.md", "work/plan.md"]);
        assert_eq!(
            copyable_wiki_link_target_for(&notes[0], &notes).as_deref(),
            Some("Work/Plan")
        );
        assert_eq!(copyable_wiki_link_target_for(&notes[1], &notes), None);
    }

    #[test]
    fn copyable_target_refuses_a_target_absent_from_the_note_list() {
        let missing = notes_from(&["Plan.md"]);
        let notes = notes_from(&["Other.md"]);
        assert_eq!(copyable_wiki_link_target_for(&missing[0], &notes), None);
    }

    // ── buildBacklinks ────────────────────────────────────────────────────────────────────────

    fn backlink_fixture() -> (Vec<NoteMeta>, HashMap<String, String>) {
        let notes = notes_from(&["Roadmap.md", "Ideas.md", "Work/Plan.md", "Standalone.md"]);
        let corpus = corpus(&[
            (
                "Roadmap.md",
                "The roadmap. Links to itself [[Roadmap]] (ignored).",
            ),
            ("Ideas.md", "An idea that feeds the [[Roadmap]] nicely."),
            (
                "Work/Plan.md",
                "Plan references [[roadmap]] twice: [[Roadmap]].",
            ),
            ("Standalone.md", "No links here at all."),
        ]);
        (notes, corpus)
    }

    #[test]
    fn backlinks_collect_notes_that_link_to_the_target_ignoring_self_links() {
        let (notes, corpus) = backlink_fixture();
        let back = build_backlinks("Roadmap.md", &notes, &corpus, None);
        assert_eq!(source_ids(&back), vec!["Ideas.md", "Work/Plan.md"]);
        assert!(!back.iter().any(|source| source.note.id == "Roadmap.md"));
    }

    #[test]
    fn backlinks_capture_a_context_snippet_per_link_and_count_multiple_links() {
        let (notes, corpus) = backlink_fixture();
        let back = build_backlinks("Roadmap.md", &notes, &corpus, None);
        let plan = back
            .iter()
            .find(|source| source.note.id == "Work/Plan.md")
            .expect("Work/Plan source");
        assert_eq!(plan.contexts.len(), 2);
        // The [[…]] is rendered as its bare title in the snippet (no brackets).
        assert!(plan.contexts[0].contains("roadmap"));
        assert!(!plan.contexts[0].contains("[["));
    }

    #[test]
    fn backlinks_are_empty_when_nothing_links_to_the_target() {
        let (notes, corpus) = backlink_fixture();
        assert!(build_backlinks("Standalone.md", &notes, &corpus, None).is_empty());
    }

    #[test]
    fn backlinks_resolve_ambiguous_titles_per_the_same_folder_rule() {
        // Two notes share the title "Notes"; the linker sits in Work/, so its [[Notes]] must resolve
        // to Work/Notes.md (same folder), not the root one — exercising the precomputed title map.
        let notes = notes_from(&["Notes.md", "Work/Notes.md", "Work/Plan.md"]);
        let corpus = corpus(&[
            ("Notes.md", ""),
            ("Work/Notes.md", ""),
            ("Work/Plan.md", "Plan points at [[Notes]]."),
        ]);
        assert_eq!(
            source_ids(&build_backlinks("Work/Notes.md", &notes, &corpus, None)),
            vec!["Work/Plan.md"]
        );
        // The root Notes.md gets no backlink from Work/Plan.md (it lost the same-folder tiebreak).
        assert!(build_backlinks("Notes.md", &notes, &corpus, None).is_empty());
    }

    #[test]
    fn backlinks_index_explicit_vault_root_links_separately_from_same_folder_title_links() {
        let notes = notes_from(&["Shared.md", "Work/Shared.md", "Work/Plan.md"]);
        let corpus = corpus(&[(
            "Work/Plan.md",
            "[[/SHARED#Heading|root]] [[Shared]] [[/Missing/Shared]]",
        )]);
        let root_links = build_backlinks("Shared.md", &notes, &corpus, None);
        let nested_links = build_backlinks("Work/Shared.md", &notes, &corpus, None);
        assert_eq!(source_ids(&root_links), vec!["Work/Plan.md"]);
        assert_eq!(root_links[0].contexts.len(), 1);
        assert_eq!(source_ids(&nested_links), vec!["Work/Plan.md"]);
        assert_eq!(nested_links[0].contexts.len(), 1);
    }

    #[test]
    fn backlinks_use_the_precomputed_links_index_when_supplied() {
        let (notes, corpus) = backlink_fixture();
        let links_by_id = linked_corpus_index(&corpus);
        // A correct index yields the same result as on-the-fly extraction…
        assert_eq!(
            source_ids(&build_backlinks(
                "Roadmap.md",
                &notes,
                &corpus,
                Some(&links_by_id)
            )),
            vec!["Ideas.md", "Work/Plan.md"]
        );
        // …and an index that drops Ideas' links makes Ideas stop contributing a backlink — proving
        // the index, not the body, is what gets scanned (so the corpus never re-runs the link regex).
        let mut stale = links_by_id;
        stale.insert("Ideas.md".to_string(), Vec::new());
        assert_eq!(
            source_ids(&build_backlinks(
                "Roadmap.md",
                &notes,
                &corpus,
                Some(&stale)
            )),
            vec!["Work/Plan.md"]
        );
    }

    #[test]
    fn materialize_backlinks_uses_live_note_meta_when_supplied() {
        // The inversion caches `note` refs; a prose-only edit bumps a linker's updatedAt without
        // rebuilding it. Passing the current meta must re-sort by the live updatedAt so the
        // just-edited source floats up — rather than ordering by the frozen pre-edit value.
        let (notes, corpus) = backlink_fixture();
        let inversion = build_backlink_inversion(&notes, Some(&linked_corpus_index(&corpus)));
        let bucket = inversion.get("Roadmap.md").expect("Roadmap bucket");
        // Default (cached) order: Ideas (999) before Work/Plan (998).
        assert_eq!(
            source_ids(&materialize_backlinks(bucket, &corpus, None)),
            vec!["Ideas.md", "Work/Plan.md"]
        );
        // Live meta bumps Work/Plan above Ideas → the sort + displayed meta follow the fresh value.
        let fresh: HashMap<String, NoteMeta> = notes
            .iter()
            .map(|note| {
                let mut live = note.clone();
                if live.id == "Work/Plan.md" {
                    live.updated_at = Some(5000);
                }
                (live.id.clone(), live)
            })
            .collect();
        let sorted = materialize_backlinks(bucket, &corpus, Some(&fresh));
        assert_eq!(source_ids(&sorted), vec!["Work/Plan.md", "Ideas.md"]);
        assert_eq!(sorted[0].note.updated_at, Some(5000)); // shows live meta, not the cached ref
    }

    // ── suggestWikiTargets ────────────────────────────────────────────────────────────────────

    fn suggest_fixture() -> Vec<NoteMeta> {
        notes_from(&[
            "Release notes.md",
            "Releases.md",
            "Pre-release.md",
            "Ideas.md",
        ])
    }

    #[test]
    fn suggest_ranks_exact_then_prefix_then_word_start_then_substring() {
        let notes = suggest_fixture();
        let titles = source_titles(&suggest_wiki_targets("rele", &notes, "X.md", SUGGEST_LIMIT));
        // "Releases" (prefix) and "Release notes" (prefix) outrank "Pre-release" (word-start).
        let mut first_two = titles[..2].to_vec();
        first_two.sort();
        assert_eq!(first_two, vec!["Release notes", "Releases"]);
        assert!(titles.contains(&"Pre-release".to_string()));
        assert!(!titles.contains(&"Ideas".to_string()));
    }

    #[test]
    fn suggest_never_suggests_the_linking_note_itself() {
        let notes = suggest_fixture();
        let ids: Vec<String> = suggest_wiki_targets("rele", &notes, "Releases.md", SUGGEST_LIMIT)
            .into_iter()
            .map(|note| note.id)
            .collect();
        assert!(!ids.contains(&"Releases.md".to_string()));
    }

    #[test]
    fn suggest_lists_notes_most_recent_first_for_an_empty_query_and_respects_the_limit() {
        let notes = suggest_fixture();
        let all = suggest_wiki_targets("", &notes, "X.md", SUGGEST_LIMIT);
        assert_eq!(all.len(), 4);
        assert_eq!(
            all.iter().map(|note| note.id.clone()).collect::<Vec<_>>(),
            vec![
                "Release notes.md",
                "Releases.md",
                "Pre-release.md",
                "Ideas.md",
            ]
        );
        assert_eq!(
            suggest_wiki_targets("", &notes, "X.md", 2).len(),
            2,
            "explicit limit"
        );
    }

    #[test]
    fn suggest_nudges_a_same_folder_note_above_an_equally_ranked_one() {
        let notes = notes_from(&["Work/Release notes.md", "Release notes.md"]);
        // Both titles rank exactly; the same-folder nudge (from Work/) decides.
        let suggested =
            suggest_wiki_targets("release notes", &notes, "Work/Plan.md", SUGGEST_LIMIT);
        assert_eq!(suggested[0].id, "Work/Release notes.md");
    }
}

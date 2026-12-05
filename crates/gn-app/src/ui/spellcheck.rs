#![allow(unexpected_cfgs)] // objc 0.2's msg_send! macro carries a `cfg(feature = "cargo-clippy")`

//! Native spell checking — the service WebKit used to provide for free.
//!
//! The original block editor is a `contentEditable` inside a WKWebView, so red squiggles came from
//! the browser: `EditorPane.tsx` sets `spellCheck={settings.spellcheck}` on the editor body and
//! every editable block (plus the source textarea) inherits it — a code block opts out for itself
//! and the note title is always opted out. This module reproduces the spelling half of that for the
//! native port: the block editor asks it for the misspelled ranges of a prose block and paints them
//! with gpui's wavy underline (the paint path is `layout::inline_runs`).
//!
//! ## What the wrapper does
//!
//! * [`misspelled_ranges`] returns the misspelled **UTF-8 byte ranges** of a string. AppKit works in
//!   UTF-16 code units ([`RangeProvider`] returns those), so the wrapper converts through a
//!   boundary table — an emoji or CJK word before a typo must not shift the underline.
//! * Results are memoised in a small bounded cache keyed by `(text hash, text length, language tag)`
//!   so a layout pass only asks the system checker about blocks whose text changed. A note with
//!   fifty blocks re-uses fifty cache entries instead of running AppKit fifty times per frame.
//! * Text without a single letter (empty blocks, divider/gutter glyphs, a block of `***`) never
//!   reaches AppKit. Only the first [`MAX_CHECK_BYTES`] of an enormous block are checked (the rest
//!   of the block keeps the browser's behaviour only loosely; see the gaps in the port docs).
//!
//! ## Main thread only
//!
//! `NSSpellChecker` is AppKit state owned by the main run loop (the header calls it "interactive":
//! one mouse, one keyboard). Call this module from the gpui main thread — the editor's layout pass
//! ([`crate::ui::block_editor::layout`]) is the only caller — never from a background executor.
//! The cache is a `thread_local!` for exactly that reason: there is one spell checker per thread,
//! and in practice only the main thread ever sees one.
//!
//! ## Deliberate gaps (vs. WebKit)
//!
//! * **Ignored words / "Learn spelling"** are not ported: WebKit lets the reader add a word to the
//!   system dictionary from the context menu, and that dictionary is shared with `NSSpellChecker`,
//!   so learned words do apply, but the editor's contextual menu action itself does not exist yet.
//! * **Autocorrect / inline predictions** are not ported (the original never enabled them either:
//!   `spellCheck` only underlines).
//! * **Grammar checking** is not ported; WebKit did not enable it either.
//! * A language change while the app is running can leave stale cache entries until the block's
//!   text changes (the language tag is part of the cache key, but a text already checked in the old
//!   language is not re-checked without an edit).
//! * The source/plain-text editor is not checked (the original's CodeMirror pane had no spelling
//!   either): only the block editor asks this module. Table cells are checked — their
//!   `contenteditable` inherited the pane's `spellCheck` in the original too — through the same
//!   run builder, cache and preference gate as prose blocks.
//! * `NSSpellChecker` results depend on the user's dictionaries and "detect language
//!   automatically" preference; there is no per-note language override in the original either.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

/// The largest UTF-8 prefix of a block handed to the system checker.
///
/// WebKit spell-checked incrementally across the whole editable; a pathological 100 KB paragraph is
/// not worth a synchronous AppKit round-trip per layout pass. 8 KiB is roughly 1,400 words — bigger
/// than any block a reader is likely to proof-read in one go. The prefix backs off to the last
/// word boundary when there is one, so a word merely straddling the cap is not reported because it
/// was cut in half (a single unbroken 8 KiB token has no boundary to back off to).
pub const MAX_CHECK_BYTES: usize = 8192;

/// Cap on memoised blocks. A large note's visible blocks stay warm across frames; scrolling through
/// hundreds of notes evicts in insertion order rather than growing without bound.
const MAX_CACHE_ENTRIES: usize = 512;

/// One platform spelling operation.
///
/// AppKit implements this in the app ([`NsRangeProvider`]); the unit tests script it to exercise the
/// range loop and the cache without depending on a dictionary.
pub trait RangeProvider {
    /// The next misspelling at or after `starting_at_utf16`, as a UTF-16 code-unit range into `text`.
    ///
    /// Mirrors `-[NSSpellChecker checkSpellingOfString:startingAt:]`: returns `None` when the rest
    /// of the string is clean. AppKit's deprecated flavour wraps around to the first misspelling
    /// when it reaches the end, which the caller detects by comparing `start` with where it asked.
    fn next_misspelled(&mut self, text: &str, starting_at_utf16: usize) -> Option<(usize, usize)>;

    /// The spell checker's current language tag (`en_US`, `Multilingual`, …), part of the cache key.
    ///
    /// Languages are allowed to be identified per word, so this is a hint, not a per-range tag —
    /// that is also how the cache key uses it.
    fn language(&mut self) -> Option<String> {
        None
    }
}

/// The AppKit range provider: `NSSpellChecker`'s shared singleton.
#[cfg(target_os = "macos")]
#[derive(Default)]
struct NsRangeProvider;

#[cfg(target_os = "macos")]
impl RangeProvider for NsRangeProvider {
    fn next_misspelled(&mut self, text: &str, starting_at_utf16: usize) -> Option<(usize, usize)> {
        use cocoa::appkit::NSSpellChecker;
        use cocoa::base::{id, nil};
        use cocoa::foundation::{NSInteger, NSNotFound, NSRange, NSString};
        use objc::rc::StrongPtr;

        // SAFETY: both messages are pure lookups/checks on the shared, AppKit-owned spell checker.
        // `ns_text` is a +1 owned object (`alloc`/`init`); `StrongPtr` releases it on every return
        // path. The checker copies what it needs and the returned NSRange is only read here.
        unsafe {
            let checker: id = NSSpellChecker::sharedSpellChecker(nil);
            if checker.is_null() {
                return None;
            }
            let ns_text = StrongPtr::new(NSString::alloc(nil).init_str(text));
            if ns_text.is_null() {
                return None;
            }
            let range: NSRange =
                checker.checkSpellingOfString_startingAt(*ns_text, starting_at_utf16 as NSInteger);
            if range.location == NSNotFound as cocoa::foundation::NSUInteger {
                return None;
            }
            Some((range.location as usize, range.length as usize))
        }
    }

    fn language(&mut self) -> Option<String> {
        use cocoa::appkit::NSSpellChecker;
        use cocoa::base::{id, nil};
        use cocoa::foundation::NSString;
        use objc::{msg_send, sel, sel_impl};

        // SAFETY: `language` is a readonly property; the returned string is autoreleased and only
        // read while the message's return value is alive.
        unsafe {
            let checker: id = NSSpellChecker::sharedSpellChecker(nil);
            if checker.is_null() {
                return None;
            }
            let language: id = msg_send![checker, language];
            if language.is_null() {
                return None;
            }
            let utf8 = language.UTF8String();
            if utf8.is_null() {
                return None;
            }
            let language = std::ffi::CStr::from_ptr(utf8.cast())
                .to_string_lossy()
                .into_owned();
            (!language.is_empty()).then_some(language)
        }
    }
}

/// The no-op provider for platforms the app is not built for (the binary targets macOS, like the
/// original's WKWebView; the rest exists so the crate still `cargo check`s portably).
#[cfg(not(target_os = "macos"))]
#[derive(Default)]
struct NsRangeProvider;

#[cfg(not(target_os = "macos"))]
impl RangeProvider for NsRangeProvider {
    fn next_misspelled(
        &mut self,
        _text: &str,
        _starting_at_utf16: usize,
    ) -> Option<(usize, usize)> {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    text_hash: u64,
    text_len: usize,
    language: Option<String>,
}

/// A memoised spell checker. Use [`misspelled_ranges`] from the layout pass; instantiate the type
/// directly only when you need a non-AppKit [`RangeProvider`] (the unit tests) or a private cache.
pub struct SpellChecker {
    provider: Box<dyn RangeProvider>,
    cache: HashMap<CacheKey, Rc<Vec<Range<usize>>>>,
    /// Insertion order for FIFO eviction at [`MAX_CACHE_ENTRIES`].
    order: VecDeque<CacheKey>,
    empty: Rc<Vec<Range<usize>>>,
}

impl SpellChecker {
    /// The checker the app uses (`NSSpellChecker` on macOS, a no-op elsewhere).
    pub fn new() -> Self {
        Self::make(Box::new(NsRangeProvider::default()))
    }

    /// A checker over a scripted provider. Only the tests use this today.
    #[cfg(test)]
    pub fn with_provider(provider: Box<dyn RangeProvider>) -> Self {
        Self::make(provider)
    }

    fn make(provider: Box<dyn RangeProvider>) -> Self {
        Self {
            provider,
            cache: HashMap::new(),
            order: VecDeque::new(),
            empty: Rc::new(Vec::new()),
        }
    }

    /// The misspelled byte ranges of `text`, sorted and non-overlapping.
    ///
    /// Main thread only. The returned `Rc` is shared with the cache, so callers must not expect a
    /// fresh allocation; treat it as immutable.
    pub fn misspelled_ranges(&mut self, text: &str) -> Rc<Vec<Range<usize>>> {
        let prefix = checkable_prefix(text);
        if !has_letters(prefix) {
            return self.empty.clone();
        }
        let key = CacheKey {
            text_hash: hash_text(prefix),
            text_len: prefix.len(),
            language: self.provider.language(),
        };
        if let Some(ranges) = self.cache.get(&key) {
            return ranges.clone();
        }
        let ranges = Rc::new(collect_misspelled_ranges(self.provider.as_mut(), prefix));
        self.insert(key, ranges.clone());
        ranges
    }

    fn insert(&mut self, key: CacheKey, ranges: Rc<Vec<Range<usize>>>) {
        if self.cache.len() >= MAX_CACHE_ENTRIES
            && let Some(oldest) = self.order.pop_front()
        {
            self.cache.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.cache.insert(key, ranges);
    }
}

impl Default for SpellChecker {
    fn default() -> Self {
        Self::new()
    }
}

thread_local! {
    /// The per-thread singleton behind [`misspelled_ranges`]. See the module docs: main thread only.
    static CHECKER: RefCell<SpellChecker> = RefCell::new(SpellChecker::new());
}

/// The misspelled byte ranges of `text` (main thread only), memoised per thread.
///
/// This is the entry point the block editor's layout pass calls for every prose block while
/// Settings › Editor › "Check spelling" is on.
pub fn misspelled_ranges(text: &str) -> Rc<Vec<Range<usize>>> {
    CHECKER.with(|checker| checker.borrow_mut().misspelled_ranges(text))
}

/// Whether `text` contains a character a dictionary could judge (letters in any script; a plain
/// digit/space/punctuation block never reaches AppKit).
fn has_letters(text: &str) -> bool {
    text.chars().any(char::is_alphabetic)
}

fn hash_text(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// The prefix of `text` the checker is allowed to see: everything up to [`MAX_CHECK_BYTES`], backed
/// off to a char boundary and then to the end of the last word, so cutting the string cannot invent
/// a misspelled partial word.
fn checkable_prefix(text: &str) -> &str {
    if text.len() <= MAX_CHECK_BYTES {
        return text;
    }
    let mut end = MAX_CHECK_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    if end == 0 {
        return "";
    }
    if let Some(boundary) = text[..end]
        .char_indices()
        .rev()
        .find(|(_, ch)| ch.is_whitespace())
        .map(|(index, ch)| index + ch.len_utf8())
    {
        end = boundary;
    }
    &text[..end]
}

/// Run the platform provider to exhaustion: `startingAt` advances past every found misspelling.
///
/// AppKit's `checkSpellingOfString:startingAt:` wraps back to the start of the string once it has
/// checked everything after `startingOffset` (verified on macOS 27): the returned location then
/// points *before* where we asked, which is the signal that we have come full circle. A zero-length
/// or out-of-bounds range also ends the loop — both would otherwise be an infinite loop or an
/// invalid slice.
fn collect_misspelled_ranges(provider: &mut dyn RangeProvider, text: &str) -> Vec<Range<usize>> {
    let utf16_len: usize = text.encode_utf16().count();
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut start_utf16 = 0usize;
    while start_utf16 < utf16_len {
        let Some((location, length)) = provider.next_misspelled(text, start_utf16) else {
            break;
        };
        // Wrapped around to the beginning of the string: every misspelling after the last caret
        // position has already been collected.
        if location < start_utf16 {
            break;
        }
        let Some(end_utf16) = location.checked_add(length) else {
            break;
        };
        if length == 0 || end_utf16 > utf16_len {
            break;
        }
        if let Some(range) = utf16_range_to_byte_range(text, location, end_utf16) {
            // AppKit never returns overlapping ranges; a provider that does is ignored past the
            // first claim so the decoration stays non-overlapping.
            if ranges
                .last()
                .is_none_or(|previous: &Range<usize>| range.start >= previous.end)
            {
                ranges.push(range);
            }
        }
        start_utf16 = end_utf16;
    }
    ranges
}

/// Convert a UTF-16 code-unit range (`NSRange` from AppKit) into UTF-8 byte offsets.
///
/// `None` when either end is out of bounds or falls inside a surrogate pair — AppKit only ever
/// returns whole-character word ranges, so a miss here means a bogus provider and it is better to
/// drop the range than to slice a string at a non-boundary.
fn utf16_range_to_byte_range(
    text: &str,
    start_utf16: usize,
    end_utf16: usize,
) -> Option<Range<usize>> {
    if start_utf16 >= end_utf16 {
        return None;
    }
    let mut utf16 = 0usize;
    let mut byte = 0usize;
    let mut start = None;
    let mut end = None;
    for ch in text.chars() {
        if utf16 == start_utf16 {
            start = Some(byte);
        }
        if utf16 == end_utf16 {
            end = Some(byte);
            break;
        }
        utf16 += ch.len_utf16();
        byte += ch.len_utf8();
    }
    if utf16 == start_utf16 {
        start = Some(byte);
    }
    if utf16 == end_utf16 {
        end = Some(byte);
    }
    Some(start?..end?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// A scripted [`RangeProvider`]: returns the first canned UTF-16 range at or after the requested
    /// offset (optionally wrapping around, exactly like AppKit), and records what it was asked.
    #[derive(Clone, Default)]
    struct MockProvider {
        /// Canned misspellings as UTF-16 `(start, len)` pairs, in ascending order.
        ranges: Rc<RefCell<Vec<(usize, usize)>>>,
        calls: Rc<Cell<usize>>,
        /// The strings the checker was asked about, in call order.
        seen: Rc<RefCell<Vec<String>>>,
        language: Rc<RefCell<Option<String>>>,
        /// Whether to emulate AppKit's wrap-around behaviour.
        wrap: Rc<Cell<bool>>,
    }

    impl MockProvider {
        fn new(ranges: &[(usize, usize)]) -> Self {
            Self {
                ranges: Rc::new(RefCell::new(ranges.to_vec())),
                ..Self::default()
            }
        }

        fn calls(&self) -> usize {
            self.calls.get()
        }

        fn seen(&self) -> Vec<String> {
            self.seen.borrow().clone()
        }
    }

    impl RangeProvider for MockProvider {
        fn next_misspelled(
            &mut self,
            _text: &str,
            starting_at_utf16: usize,
        ) -> Option<(usize, usize)> {
            self.calls.set(self.calls.get() + 1);
            self.seen.borrow_mut().push(format!("{starting_at_utf16}"));
            let ranges = self.ranges.borrow();
            if let Some(range) = ranges.iter().find(|(start, _)| *start >= starting_at_utf16) {
                return Some(*range);
            }
            // AppKit wraps: no misspelling after `starting_at` means the first one is returned.
            if self.wrap.get() {
                return ranges.first().copied();
            }
            None
        }

        fn language(&mut self) -> Option<String> {
            self.language.borrow().clone()
        }
    }

    fn checker_with(mock: &MockProvider) -> SpellChecker {
        SpellChecker::with_provider(Box::new(mock.clone()))
    }

    #[test]
    fn ascii_ranges_become_byte_ranges() {
        let text = "teh quikc brownn foxx";
        let ranges: Vec<Range<usize>> = utf16_range_to_byte_range(text, 4, 9).into_iter().collect();
        assert_eq!(
            ranges.first().map(|range| &text[range.clone()]),
            Some("quikc")
        );
        assert_eq!(utf16_range_to_byte_range(text, 0, 3), Some(0..3));
        assert_eq!(utf16_range_to_byte_range(text, 5, 5), None);
    }

    #[test]
    fn multibyte_text_keeps_ranges_on_character_boundaries() {
        // é is 2 UTF-8 bytes / 1 UTF-16 unit; 日 is 3 bytes / 1 unit; 😀 is 4 bytes / 2 units.
        let text = "café 日本語 😀 teh";
        let utf16_len: usize = text.encode_utf16().count();
        assert_eq!(utf16_len, "café 日本語 😀 teh".encode_utf16().count());
        // "teh" — three astral/3-byte chars before it must not shift the byte offset.
        let start_utf16 = utf16_len - 3;
        let range = utf16_range_to_byte_range(text, start_utf16, utf16_len).expect("range");
        assert_eq!(&text[range.clone()], "teh");
        assert_eq!(range.start, text.len() - 3);
        // The emoji is 4 UTF-8 bytes but 2 UTF-16 units: a range starting at its second unit is not
        // a character boundary and must be rejected rather than slicing the emoji in half.
        let emoji_utf16 = text.encode_utf16().count();
        let emoji_start = emoji_utf16 - 6; // "😀 teh": emoji at 0, space 2, t 3, e 4, h 5
        assert_eq!(
            utf16_range_to_byte_range(text, emoji_start + 1, emoji_start + 3),
            None
        );
        assert_eq!(
            utf16_range_to_byte_range(text, 0, utf16_len),
            Some(0..text.len())
        );
    }

    #[test]
    fn out_of_bounds_ranges_are_dropped() {
        let text = "teh fox";
        assert_eq!(utf16_range_to_byte_range(text, 4, 99), None);
        assert_eq!(utf16_range_to_byte_range(text, 99, 100), None);
        assert_eq!(utf16_range_to_byte_range("", 0, 1), None);
    }

    #[test]
    fn mock_ranges_are_converted_and_walk_forward() {
        let mock = MockProvider::new(&[(4, 5), (10, 6)]);
        let text = "the quick brownn fox";
        let mut checker = checker_with(&mock);
        let ranges = checker.misspelled_ranges(text);
        let words: Vec<&str> = ranges.iter().map(|range| &text[range.clone()]).collect();
        assert_eq!(words, vec!["quick", "brownn"]);
        // Two "found" calls stop as soon as a call reports no more misspellings.
        assert_eq!(mock.calls(), 3);
    }

    #[test]
    fn appkit_wrap_around_terminates() {
        // AppKit returns the FIRST misspelling again when asked past the last one; the loop must
        // stop instead of collecting forever.
        let mock = MockProvider::new(&[(0, 3)]);
        mock.wrap.set(true);
        let mut checker = checker_with(&mock);
        let ranges = checker.misspelled_ranges("teh hello");
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0], 0..3);
        assert_eq!(mock.calls(), 2, "one hit, one wrapped answer");
    }

    #[test]
    fn zero_length_or_out_of_bounds_ranges_end_the_loop() {
        let mut checker = checker_with(&MockProvider::new(&[(0, 0)]));
        assert!(checker.misspelled_ranges("teh hello").is_empty());
        let mut checker = checker_with(&MockProvider::new(&[(0, 99)]));
        assert!(checker.misspelled_ranges("teh hello").is_empty());
    }

    #[test]
    fn text_without_letters_never_calls_the_checker() {
        let mock = MockProvider::new(&[(0, 3)]);
        let mut checker = checker_with(&mock);
        for text in ["", "   ", "123 456", "*** --- ***", "…!?"] {
            assert!(checker.misspelled_ranges(text).is_empty(), "{text:?}");
        }
        assert_eq!(mock.calls(), 0);
    }

    #[test]
    fn long_text_is_capped_at_a_word_boundary() {
        let mock = MockProvider::new(&[]);
        let mut checker = checker_with(&mock);
        let mut text = "word ".repeat(MAX_CHECK_BYTES / 4);
        text.push_str(" finalword");
        let ranges = checker.misspelled_ranges(&text);
        assert!(ranges.is_empty());
        let seen = mock.seen();
        assert!(!seen.is_empty());
        // The mock records the starting offsets it was asked for; the cap itself is what matters.
        let checked = checkable_prefix(&text);
        assert!(checked.len() <= MAX_CHECK_BYTES);
        assert!(
            checked.ends_with(' '),
            "the cap backs off to a word boundary"
        );
        assert!(text.starts_with(checked));
    }

    #[test]
    fn a_huge_word_without_whitespace_is_still_a_valid_prefix() {
        // No whitespace at all within the cap: the prefix must still be a char-boundary slice (the
        // checker sees a truncated word — there is no word boundary to back off to).
        let text = "a".repeat(MAX_CHECK_BYTES + 100);
        let prefix = checkable_prefix(&text);
        assert_eq!(prefix.len(), MAX_CHECK_BYTES);
        let unicode = "é".repeat(MAX_CHECK_BYTES);
        let prefix = checkable_prefix(&unicode);
        assert!(prefix.len() <= MAX_CHECK_BYTES);
        assert!(unicode.starts_with(prefix));
    }

    #[test]
    fn results_are_cached_per_text_and_language() {
        let mock = MockProvider::new(&[(4, 5)]);
        let mut checker = checker_with(&mock);
        let text = "the quick brown";
        assert_eq!(checker.misspelled_ranges(text).len(), 1);
        let calls = mock.calls();
        // Same text, same language: the cached ranges are reused without touching the provider.
        assert_eq!(checker.misspelled_ranges(text).len(), 1);
        assert_eq!(mock.calls(), calls);
        // Different text misses the cache.
        checker.misspelled_ranges("the quick brownn fox");
        assert!(mock.calls() > calls);

        // A language change re-keys the cache entry even though the text is identical.
        let mock = MockProvider::new(&[(0, 3)]);
        let mut checker = checker_with(&mock);
        checker.misspelled_ranges("teh brown");
        let calls = mock.calls();
        *mock.language.borrow_mut() = Some("fr_FR".to_string());
        checker.misspelled_ranges("teh brown");
        assert_eq!(
            mock.calls(),
            calls + 2,
            "re-check + no-more-misspelling call"
        );
    }

    #[test]
    fn the_cache_is_bounded() {
        let mock = MockProvider::new(&[]);
        let mut checker = checker_with(&mock);
        for index in 0..MAX_CACHE_ENTRIES + 8 {
            checker.misspelled_ranges(&format!("word{index}"));
        }
        assert_eq!(checker.cache.len(), MAX_CACHE_ENTRIES);
        assert_eq!(checker.order.len(), MAX_CACHE_ENTRIES);
    }

    // ---------------------------------------------------------------------------------------
    // The real system checker (our tests run on macOS, so this exercises AppKit for real)
    // ---------------------------------------------------------------------------------------

    #[cfg(target_os = "macos")]
    #[test]
    fn nsspell_checker_flags_obvious_misspellings() {
        let mut checker = SpellChecker::new();
        let text = "teh quikc brownn foxx jumps over the lazy dog";
        let ranges = checker.misspelled_ranges(text);
        let words: Vec<&str> = ranges.iter().map(|range| &text[range.clone()]).collect();
        assert!(
            words.contains(&"quikc"),
            "NSSpellChecker should flag 'quikc', got {words:?}"
        );
        assert!(words.contains(&"brownn"), "got {words:?}");
        assert!(words.contains(&"foxx"), "got {words:?}");
        // A correctly spelled sentence reports nothing (and the loop terminates via NSNotFound /
        // wrap detection rather than spinning).
        assert!(
            checker
                .misspelled_ranges("the quick brown fox jumps over the lazy dog")
                .is_empty()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn nsspell_checker_ranges_are_utf8_slices() {
        let mut checker = SpellChecker::new();
        let text = "😀 café 日本語 quikc";
        let ranges = checker.misspelled_ranges(text);
        assert!(!ranges.is_empty(), "NSSpellChecker should flag 'quikc'");
        for range in ranges.iter() {
            assert!(text.is_char_boundary(range.start), "{range:?}");
            assert!(text.is_char_boundary(range.end), "{range:?}");
        }
        assert!(
            ranges.iter().any(|range| &text[range.clone()] == "quikc"),
            "got {:?}",
            ranges
                .iter()
                .map(|range| &text[range.clone()])
                .collect::<Vec<_>>()
        );
    }
}

//! The read-only preview's inline rules — the port of `src/markdown/previewInline.ts`.
//!
//! The original registers a markdown-it inline rule (`gravity_yfm_marks`, placed before `emphasis`)
//! so the read-only preview renders the YFM colour extension's marks (`==mark==`, `++ins++`,
//! `##samp##`, `~sub~`, `^sup^`) as the tags the colour extension styles. There is no markdown-it in
//! this app: the preview renders inline content itself, so the same rule is exposed as a pure
//! function (and is already applied by [`super::inline::inline_markdown_to_html`], which the preview
//! shares with the block editor).
//!
//! A preview renderer that tokenises inline Markdown by hand should call
//! [`preview_yfm_mark`] at each position before trying the emphasis rule, mirroring the original's
//! `ruler.before('emphasis', …)`: emit the returned tag, recurse into `inner`, close the tag, and
//! continue at `end`.

pub use super::inline::YfmMark;

/// Match a preview YFM mark at `start`, or `None`.
///
/// This is the rule's callback: at each cursor position the renderer tries this before the emphasis
/// rule, and on a match emits `<tag>` + the parsed `inner` + `</tag>` and resumes at
/// [`YfmMark::end`].
pub fn preview_yfm_mark(text: &str, start: usize) -> Option<YfmMark<'_>> {
    super::inline::match_yfm_mark(text, start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_same_marks_the_editor_parser_does() {
        let mark = preview_yfm_mark("x ==marked== y", 2).expect("mark");
        assert_eq!(mark.tag, "mark");
        assert_eq!(mark.inner, "marked");
        assert_eq!(mark.end, "x ==marked==".len());
        assert!(preview_yfm_mark("no marks here", 0).is_none());
        assert!(preview_yfm_mark("a ~~literal~~ b", 2).is_none());
        assert_eq!(
            preview_yfm_mark("a ~sub~ b", 2).map(|mark| mark.tag),
            Some("sub")
        );
    }
}

//! A colour ⇄ the bytes that carry it — the port of `src/markdown/color.ts`.
//!
//! The file spells a colour the way the YFM colour extension does — `{red}(text)` for ink,
//! `{bg:red}(text)` for a background — because read-only preview renders that syntax and because
//! notes written by this app's previous editor already contain it. It is not portable: Obsidian and
//! GitHub show the braces as text, but this one at least reads back in one of the app's surfaces.
//!
//! A block colour is the same wrapper covering the block's whole content, LINE BY LINE — a paragraph
//! the file wraps across three lines carries three wrappers. The reader parses inline markup one line
//! at a time, so a wrapper spanning a newline would come back as literal braces; per line, a
//! hard-wrapped paragraph keeps its colour and the bytes still round-trip.

use crate::block_model::{BlockColor, BlockType};

/// The class the editor puts on a coloured span, and the only `class` a `<span>` in a block's html
/// may carry besides the `[[wiki link]]` wrapper's.
pub const COLOR_CLASS: &str = "gn-color";

const BACKGROUND: &str = "_background";
const BACKGROUND_TOKEN: &str = "bg:";

/// The two classes the editor puts on a coloured span.
pub fn color_class_for(color: BlockColor) -> String {
    format!("{COLOR_CLASS} {COLOR_CLASS}--{}", color.as_str())
}

/// The colour a span's `class` carries, or `None` for any other span (the wiki-link wrapper).
pub fn color_from_class(class_name: &str) -> Option<BlockColor> {
    // Every `[[wiki link]]` is a span too, and the serializer asks this of each one on every
    // keystroke — so answer the common "not a colour" case without splitting anything.
    if !class_name.contains(&format!("{COLOR_CLASS}--")) {
        return None;
    }
    for name in class_name.split_whitespace() {
        let Some(suffix) = name.strip_prefix(&format!("{COLOR_CLASS}--")) else {
            continue;
        };
        match BlockColor::parse(suffix) {
            Some(color) if color != BlockColor::Default => return Some(color),
            _ => {}
        }
    }
    None
}

/// How the file spells this colour, or `None` for one that carries nothing (`default`).
pub fn color_token(color: Option<BlockColor>) -> Option<String> {
    let color = color?;
    if color == BlockColor::Default {
        return None;
    }
    if color.is_background() {
        let name = color.as_str();
        Some(format!(
            "{BACKGROUND_TOKEN}{}",
            &name[..name.len() - BACKGROUND.len()]
        ))
    } else {
        Some(color.as_str().to_string())
    }
}

/// The colour a `{token}` names, or `None` when it names nothing this app knows.
///
/// Unknown tokens are deliberately left alone: the colour extension colours `{anything}(text)`, so
/// reading every one of them would claim `{n}(x)` out of somebody's maths or code prose — and the
/// app would then rewrite that note's braces as markup it had decided to own.
pub fn color_from_token(token: &str) -> Option<BlockColor> {
    let name = match token.strip_prefix(BACKGROUND_TOKEN) {
        Some(rest) => format!("{rest}{BACKGROUND}"),
        None => token.to_string(),
    };
    match BlockColor::parse(&name) {
        Some(color) if color != BlockColor::Default => Some(color),
        _ => None,
    }
}

/// Whether a block's colour survives a save. A colour is written as a wrapper around the block's own
/// inline text, so the types whose content isn't inline text have nowhere to put it: a fence's body
/// is literal, a table's text lives in its cells, and a divider or image has no text at all.
pub fn can_carry_color(block_type: BlockType) -> bool {
    !matches!(
        block_type,
        BlockType::Code | BlockType::Table | BlockType::Divider | BlockType::Image
    )
}

/// Wrap a block's serialized content in its colour, one wrapper per line.
pub fn wrap_block_color(markdown: &str, color: Option<BlockColor>) -> String {
    let Some(token) = color_token(color) else {
        return markdown.to_string();
    };
    markdown
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                line.to_string()
            } else {
                format!("{{{token}}}({line})")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The inverse of [`wrap_block_color`]: a block whose every line is wrapped in the SAME colour is a
/// coloured block, not a run of coloured spans that happens to cover it.
pub fn lift_block_color(html: &str) -> Option<(String, BlockColor)> {
    let lines = html.split("<br>");
    let mut color: Option<BlockColor> = None;
    let mut stripped: Vec<&str> = Vec::new();
    for line in lines {
        let span = whole_span(line)?;
        if let Some(previous) = color {
            if span.0 != previous {
                return None;
            }
        }
        color = Some(span.0);
        stripped.push(span.1);
    }
    color.map(|color| (stripped.join("<br>"), color))
}

/// The colour span covering ALL of `html`, or `None` — including for two spans laid end to end.
fn whole_span(html: &str) -> Option<(BlockColor, &str)> {
    let rest = html.strip_prefix("<span class=\"")?;
    let close_quote = rest.find('"')?;
    let class = &rest[..close_quote];
    let color = color_from_class(class)?;
    let open_len = "<span class=\"".len() + close_quote + "\">".len();
    if !html.ends_with("</span>") {
        return None;
    }
    // Walk the nesting: a span closed before the end (`<span red>a</span><span red>b</span>`) covers
    // half the line, and lifting it would move the other half's text inside the first one.
    let mut depth: i32 = 0;
    let mut at = 0;
    while let Some(offset) = find_span_tag(&html[at..]) {
        let start = at + offset;
        let end = html[start..].find('>').map(|gt| start + gt + 1)?;
        let tag = &html[start..end];
        let closing = tag.starts_with("</");
        if closing {
            depth -= 1;
        } else {
            depth += 1;
        }
        if depth == 0 && end < html.len() {
            return None;
        }
        at = end;
    }
    if depth != 0 {
        return None;
    }
    Some((color, &html[open_len..html.len() - "</span>".len()]))
}

/// Find the next `<span…>` or `</span…>` tag in `text`, returning its byte offset.
fn find_span_tag(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'<' {
            let rest = &text[index + 1..];
            let closing = rest.starts_with('/');
            let after = if closing { &rest[1..] } else { rest };
            if after.len() >= 4 && after[..4].eq_ignore_ascii_case("span") {
                let following = after.as_bytes().get(4).copied();
                if following.is_none_or(|byte| !byte.is_ascii_alphanumeric() && byte != b'-') {
                    return Some(index);
                }
            }
        }
        index += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_round_trips_every_colour() {
        for color in BlockColor::ALL {
            let class = color_class_for(color);
            if color == BlockColor::Default {
                assert_eq!(color_from_class(&class), None);
            } else {
                assert_eq!(color_from_class(&class), Some(color));
            }
        }
        assert_eq!(color_from_class("wiki-link"), None);
        assert_eq!(color_from_class("gn-color"), None);
        assert_eq!(color_from_class("gn-color gn-color--nope"), None);
        assert_eq!(
            color_from_class("other gn-color--red"),
            Some(BlockColor::Red)
        );
    }

    #[test]
    fn token_spellings() {
        assert_eq!(color_token(None), None);
        assert_eq!(color_token(Some(BlockColor::Default)), None);
        assert_eq!(color_token(Some(BlockColor::Red)).as_deref(), Some("red"));
        assert_eq!(
            color_token(Some(BlockColor::YellowBackground)).as_deref(),
            Some("bg:yellow")
        );
        assert_eq!(color_from_token("red"), Some(BlockColor::Red));
        assert_eq!(
            color_from_token("bg:yellow"),
            Some(BlockColor::YellowBackground)
        );
        assert_eq!(color_from_token("default"), None);
        assert_eq!(color_from_token("foo"), None);
        assert_eq!(color_from_token("bg:nope"), None);
    }

    #[test]
    fn only_text_carrying_blocks_keep_a_colour() {
        assert!(can_carry_color(BlockType::Text));
        assert!(can_carry_color(BlockType::Heading1));
        assert!(can_carry_color(BlockType::Callout));
        assert!(!can_carry_color(BlockType::Code));
        assert!(!can_carry_color(BlockType::Table));
        assert!(!can_carry_color(BlockType::Divider));
        assert!(!can_carry_color(BlockType::Image));
    }

    #[test]
    fn wraps_and_lifts_a_block_colour_line_by_line() {
        let wrapped = wrap_block_color("one\ntwo", Some(BlockColor::Red));
        assert_eq!(wrapped, "{red}(one)\n{red}(two)");
        let html = inline_markdown_to_html(&wrapped);
        assert_eq!(
            html,
            "<span class=\"gn-color gn-color--red\">one</span><br><span class=\"gn-color gn-color--red\">two</span>"
        );
        let lifted = lift_block_color(&html).expect("lifts");
        assert_eq!(lifted.0, "one<br>two");
        assert_eq!(lifted.1, BlockColor::Red);
        // A blank line is unwrapped by the writer, so every line is not a whole span: no lift, exactly
        // like the original. (The editor does not produce that shape; this is the belt to the braces.)
        let with_blank = wrap_block_color("one\n\ntwo", Some(BlockColor::Red));
        assert_eq!(
            lift_block_color(&inline_markdown_to_html(&with_blank)),
            None
        );
        assert_eq!(wrap_block_color("plain", None), "plain");
        assert_eq!(
            wrap_block_color("plain", Some(BlockColor::Default)),
            "plain"
        );
    }

    #[test]
    fn lift_refuses_partial_and_double_spans() {
        assert!(lift_block_color("no span").is_none());
        assert!(lift_block_color("").is_none());
        // Two same-colour spans laid end to end do not cover the line as ONE wrapper.
        assert!(lift_block_color(
            "<span class=\"gn-color gn-color--red\">a</span><span class=\"gn-color gn-color--red\">b</span>"
        )
        .is_none());
        // Mixed colours on different lines are not one block colour.
        assert!(lift_block_color(
            "<span class=\"gn-color gn-color--red\">a</span><br><span class=\"gn-color gn-color--green\">b</span>"
        )
        .is_none());
        assert!(lift_block_color("<span class=\"gn-color gn-color--red\">a</span>").is_some());
    }

    use crate::markdown::inline_markdown_to_html;
}

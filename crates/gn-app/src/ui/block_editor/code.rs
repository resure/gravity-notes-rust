//! The code block's hover toolbar — the language picker's list/labels and the Copy button's text
//! extraction. Ported from `blockEditor/languages.ts`, `Block.tsx` (`onPickLanguage` / `onCopyCode`)
//! and `PickerMenu.tsx`.
//!
//! The fenced block's info string (` ```rust `) is what reaches disk, so the picker's tokens are the
//! spellings other tools highlight by (`js`, `ts`, `rust`) and its labels are the pretty names
//! (`JavaScript`, `TypeScript`, `Rust`). The list is deliberately short — a picker, not a registry —
//! and a note that arrives with a token we don't list (`jsonc`, `nix`) keeps it and shows it
//! verbatim rather than being quietly reset to plain text (the original's `languageLabel`).
//!
//! Nothing here touches gpui: the list, the filter and the copy-text extraction are pure, so the
//! parity cases are unit tested without a window.

use gn_core::block_model::Block;

use super::menus::Viewport;

/// One entry of the language picker: the fence info string (empty = a plain fence) and its label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LanguageOption {
    /// The token written into the fence's info string. Empty means a plain fence with no language.
    pub token: &'static str,
    pub label: &'static str,
}

/// The languages the code-block picker offers — `languages.ts`, entry for entry, in the same order.
pub const LANGUAGES: [LanguageOption; 29] = [
    LanguageOption {
        token: "",
        label: "Plain text",
    },
    LanguageOption {
        token: "bash",
        label: "Bash",
    },
    LanguageOption {
        token: "c",
        label: "C",
    },
    LanguageOption {
        token: "cpp",
        label: "C++",
    },
    LanguageOption {
        token: "csharp",
        label: "C#",
    },
    LanguageOption {
        token: "css",
        label: "CSS",
    },
    LanguageOption {
        token: "diff",
        label: "Diff",
    },
    LanguageOption {
        token: "docker",
        label: "Dockerfile",
    },
    LanguageOption {
        token: "go",
        label: "Go",
    },
    LanguageOption {
        token: "graphql",
        label: "GraphQL",
    },
    LanguageOption {
        token: "html",
        label: "HTML",
    },
    LanguageOption {
        token: "java",
        label: "Java",
    },
    LanguageOption {
        token: "js",
        label: "JavaScript",
    },
    LanguageOption {
        token: "json",
        label: "JSON",
    },
    LanguageOption {
        token: "kotlin",
        label: "Kotlin",
    },
    LanguageOption {
        token: "lua",
        label: "Lua",
    },
    LanguageOption {
        token: "markdown",
        label: "Markdown",
    },
    LanguageOption {
        token: "php",
        label: "PHP",
    },
    LanguageOption {
        token: "python",
        label: "Python",
    },
    LanguageOption {
        token: "ruby",
        label: "Ruby",
    },
    LanguageOption {
        token: "rust",
        label: "Rust",
    },
    LanguageOption {
        token: "scss",
        label: "SCSS",
    },
    LanguageOption {
        token: "sql",
        label: "SQL",
    },
    LanguageOption {
        token: "swift",
        label: "Swift",
    },
    LanguageOption {
        token: "toml",
        label: "TOML",
    },
    LanguageOption {
        token: "ts",
        label: "TypeScript",
    },
    LanguageOption {
        token: "tsx",
        label: "TSX",
    },
    LanguageOption {
        token: "xml",
        label: "XML",
    },
    LanguageOption {
        token: "yaml",
        label: "YAML",
    },
];

/// What a code block's toolbar button shows (`languageLabel`): an empty/unset fence is "Plain text",
/// a listed token its pretty label, and an unlisted token its own spelling.
pub fn language_label(token: Option<&str>) -> String {
    let Some(token) = token.filter(|token| !token.is_empty()) else {
        return "Plain text".to_string();
    };
    LANGUAGES
        .iter()
        .find(|option| option.token == token)
        .map(|option| option.label.to_string())
        .unwrap_or_else(|| token.to_string())
}

/// The picker's filtered rows (`PickerMenu`'s `filterable` list): a case-insensitive substring
/// match on either the label or the token, in list order. An empty needle lists everything.
pub fn filter_languages(query: &str) -> Vec<&'static LanguageOption> {
    let needle = query.trim().to_lowercase();
    LANGUAGES
        .iter()
        .filter(|option| {
            needle.is_empty()
                || option.label.to_lowercase().contains(&needle)
                || option.token.to_lowercase().contains(&needle)
        })
        .collect()
}

/// The `block.language` value a picked row writes: `None` for the plain option (the fence's info
/// string is then empty), otherwise the token verbatim.
pub fn language_value(option: &LanguageOption) -> Option<String> {
    (!option.token.is_empty()).then(|| option.token.to_string())
}

/// The raw code a code block copies (`onCopyCode` → `inlineHtmlToCodeText(block.html)`): inline
/// markup flattened to text, `<br>`/wrapper ends as line breaks, entities decoded, one trailing
/// newline dropped. Shares gn-core's converter with the Markdown serializer, so a copied fence is
/// exactly the text that round-trips through the file.
pub fn copy_text(block: &Block) -> String {
    gn_core::markdown::inline_html_to_code_text(&block.html)
}

// ---------------------------------------------------------------------------------------------
// Toolbar / picker metrics (`.code-toolbar`, `.code-lang`, `.code-copy`, `.picker-menu`)
// ---------------------------------------------------------------------------------------------

/// `.code-toolbar { top: 6px; right: 6px }` — the pill's inset from the code box's corner.
pub const TOOLBAR_INSET: f32 = 6.0;
/// `.code-toolbar { gap: 2px; padding: 1px; border-radius: 4px }`.
pub const TOOLBAR_GAP: f32 = 2.0;
pub const TOOLBAR_PADDING: f32 = 1.0;
pub const TOOLBAR_RADIUS: f32 = 4.0;
/// `.code-lang, .code-copy { padding: 2px 6px; border-radius: 3px; font-size: 12px; line-height: 1.4 }`.
pub const TOOLBAR_BUTTON_PAD_X: f32 = 6.0;
pub const TOOLBAR_BUTTON_PAD_Y: f32 = 2.0;
pub const TOOLBAR_BUTTON_RADIUS: f32 = 3.0;
pub const TOOLBAR_FONT_SIZE: f32 = 12.0;
pub const TOOLBAR_LINE_HEIGHT: f32 = 16.8;

/// The Copy button's label (`.code-copy` is the literal word "Copy" in `Block.tsx`).
pub const COPY_LABEL: &str = "Copy";
/// The copied-feedback toast (`onCopyCode`'s success path; the failure path cannot happen with the
/// synchronous gpui clipboard).
pub const COPIED_MESSAGE: &str = "Copied";

/// `.picker-menu { width: 220px; padding: 6px }`.
pub const PICKER_WIDTH: f32 = 220.0;
pub const PICKER_PADDING: f32 = 6.0;
/// `.picker-filter { padding: 5px 8px; margin-bottom: 4px; font-size: 13px }` with a 1px border.
pub const PICKER_FILTER_HEIGHT: f32 = 30.0;
pub const PICKER_FILTER_GAP: f32 = 4.0;
/// `.menu-item { height: 32px }` (`PickerMenu`'s rows).
pub const PICKER_ROW_HEIGHT: f32 = 32.0;
/// `.picker-list { max-height: 260px }`.
pub const PICKER_LIST_MAX_HEIGHT: f32 = 260.0;
/// `.menu-section` — the "No match" row.
pub const PICKER_EMPTY_HEIGHT: f32 = 24.0;
/// The anchored menu's flip gap (`useAnchoredOverlay`'s default `flipGap = 24`).
pub const PICKER_FLIP_GAP: f32 = 24.0;
/// The window margin every overlay keeps (`Math.max(12, …)`).
pub const VIEWPORT_MARGIN: f32 = 12.0;

/// The picker card's height for a filtered row count, capped by the list's own max-height.
pub fn picker_height(row_count: usize) -> f32 {
    let rows = row_count as f32 * PICKER_ROW_HEIGHT;
    let list = rows.min(PICKER_LIST_MAX_HEIGHT);
    let list = if row_count == 0 {
        PICKER_EMPTY_HEIGHT
    } else {
        list
    };
    2.0 * PICKER_PADDING + PICKER_FILTER_HEIGHT + PICKER_FILTER_GAP + list
}

/// `useAnchoredOverlay`'s placement: hang the menu under the button that opened it, flip it above
/// when it would run off the bottom (leaving `flip_gap` above the anchor), and slide it in from the
/// viewport edges. Coordinates are the visible document rectangle's space.
pub fn place_picker(button: (f32, f32, f32), size: (f32, f32), viewport: Viewport) -> (f32, f32) {
    let (anchor_x, _anchor_top, anchor_bottom) = button;
    let (width, height) = size;
    let y = anchor_bottom + 6.0;
    let mut placed_top = y;
    if placed_top + height > viewport.bottom - VIEWPORT_MARGIN {
        placed_top = (y - height - PICKER_FLIP_GAP).max(viewport.top + VIEWPORT_MARGIN);
    }
    let placed_left = anchor_x
        .max(viewport.left + VIEWPORT_MARGIN)
        .min(viewport.right - width - VIEWPORT_MARGIN);
    (placed_left.max(viewport.left + VIEWPORT_MARGIN), placed_top)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gn_core::block_model::{BlockType, new_block};

    fn code_block(html: &str, language: Option<&str>) -> Block {
        let mut block = new_block(BlockType::Code, html);
        block.language = language.map(str::to_string);
        block
    }

    #[test]
    fn the_language_list_matches_the_original_entry_for_entry() {
        // languages.ts, verbatim: token + label, in order, plain text first.
        let expected: [(&str, &str); 29] = [
            ("", "Plain text"),
            ("bash", "Bash"),
            ("c", "C"),
            ("cpp", "C++"),
            ("csharp", "C#"),
            ("css", "CSS"),
            ("diff", "Diff"),
            ("docker", "Dockerfile"),
            ("go", "Go"),
            ("graphql", "GraphQL"),
            ("html", "HTML"),
            ("java", "Java"),
            ("js", "JavaScript"),
            ("json", "JSON"),
            ("kotlin", "Kotlin"),
            ("lua", "Lua"),
            ("markdown", "Markdown"),
            ("php", "PHP"),
            ("python", "Python"),
            ("ruby", "Ruby"),
            ("rust", "Rust"),
            ("scss", "SCSS"),
            ("sql", "SQL"),
            ("swift", "Swift"),
            ("toml", "TOML"),
            ("ts", "TypeScript"),
            ("tsx", "TSX"),
            ("xml", "XML"),
            ("yaml", "YAML"),
        ];
        assert_eq!(LANGUAGES.len(), expected.len());
        for (option, (token, label)) in LANGUAGES.iter().zip(expected) {
            assert_eq!(option.token, token);
            assert_eq!(option.label, label);
        }
        // The plain option is the one that clears the field, and it is offered first.
        assert!(language_value(&LANGUAGES[0]).is_none());
        assert_eq!(language_value(&LANGUAGES[20]).as_deref(), Some("rust"));
    }

    #[test]
    fn the_toolbar_button_reads_plain_text_for_an_empty_fence_and_keeps_unknown_tokens() {
        assert_eq!(language_label(None), "Plain text");
        assert_eq!(language_label(Some("")), "Plain text");
        assert_eq!(language_label(Some("rust")), "Rust");
        assert_eq!(language_label(Some("ts")), "TypeScript");
        // An unlisted token is its own label, never silently reset (languages.ts's contract).
        assert_eq!(language_label(Some("jsonc")), "jsonc");
        assert_eq!(language_label(Some("nix")), "nix");
        // The list matches exactly: a case variant is not a listed language.
        assert_eq!(language_label(Some("Rust")), "Rust");
        assert_eq!(language_label(Some("RUST")), "RUST");
    }

    #[test]
    fn the_filter_matches_label_or_token_case_insensitively() {
        let labels = |query: &str| {
            filter_languages(query)
                .into_iter()
                .map(|option| option.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(filter_languages("").len(), LANGUAGES.len());
        assert_eq!(labels("ru"), vec!["Ruby", "Rust"]);
        assert_eq!(labels("RU"), vec!["Ruby", "Rust"]);
        // A token match: "ts" finds TypeScript/TSX by token, TSX also by label prefix.
        assert_eq!(labels("ts"), vec!["TypeScript", "TSX"]);
        assert_eq!(labels("py"), vec!["Python"]);
        assert_eq!(labels("plain"), vec!["Plain text"]);
        assert_eq!(labels("c#"), vec!["C#"]);
        assert!(labels("zzz").is_empty());
        // Whitespace around the needle is trimmed, like the original's `query.trim()`.
        assert_eq!(labels("  go  "), vec!["Go"]);
    }

    #[test]
    fn copy_extracts_plain_code_text_from_the_stored_html() {
        let block = code_block("fn main() {\n    println!(\"hi\");\n}", Some("rust"));
        assert_eq!(copy_text(&block), "fn main() {\n    println!(\"hi\");\n}");
        // Entities are decoded and `<br>` is a line break — the same reading as the serializer.
        let html = "a &amp; b<br>c &lt;d&gt;";
        assert_eq!(copy_text(&code_block(html, None)), "a & b\nc <d>");
        // A wrapper boundary is a line break and one trailing newline is dropped.
        assert_eq!(
            copy_text(&code_block("<p>one</p><p>two</p>", None)),
            "one\ntwo"
        );
        // Nothing to copy is an empty string, not a panic.
        assert_eq!(copy_text(&code_block("", None)), "");
    }

    #[test]
    fn copy_reproduces_the_fence_body_of_a_parsed_note() {
        // End to end from Markdown: the parser stores the fence body as escaped inline html, and
        // Copy must return exactly the lines the file holds (no fence, no trailing newline).
        let blocks = gn_core::markdown::markdown_to_blocks(
            "intro\n\n```ts\nconst x: number = 1;\nconst y = x + 1;\n```\n",
        );
        let code = blocks
            .iter()
            .find(|block| block.block_type == BlockType::Code)
            .expect("fenced block");
        assert_eq!(code.language.as_deref(), Some("ts"));
        assert_eq!(copy_text(code), "const x: number = 1;\nconst y = x + 1;");
    }

    #[test]
    fn the_picker_height_follows_its_rows_and_caps_the_list() {
        // 12 padding + 30 filter + 4 gap + rows.
        assert_eq!(picker_height(0), 12.0 + 30.0 + 4.0 + PICKER_EMPTY_HEIGHT);
        assert_eq!(picker_height(1), 46.0 + 32.0);
        assert_eq!(picker_height(3), 46.0 + 96.0);
        // `.picker-list { max-height: 260px }`.
        assert_eq!(picker_height(20), 46.0 + PICKER_LIST_MAX_HEIGHT);
    }

    #[test]
    fn the_picker_hangs_under_its_button_and_flips_above_near_the_bottom() {
        let viewport = Viewport {
            left: 0.0,
            top: 0.0,
            right: 1100.0,
            bottom: 740.0,
        };
        // Plenty of room below: top = button.bottom + 6, left = button left.
        let (left, top) = place_picker((300.0, 100.0, 122.0), (220.0, 200.0), viewport);
        assert_eq!((left, top), (300.0, 128.0));
        // Near the bottom: flip above from y = button.bottom + 6, keeping the 24px flip gap.
        let (left, top) = place_picker((300.0, 620.0, 640.0), (220.0, 200.0), viewport);
        assert_eq!((left, top), (300.0, 646.0 - 200.0 - 24.0));
        // Right edge: slide left so the card stays inside the 12px window margin.
        let (left, _) = place_picker((1000.0, 100.0, 122.0), (220.0, 100.0), viewport);
        assert_eq!(left, 1100.0 - 220.0 - 12.0);
        // And it never leaves the left/top margins.
        let (left, top) = place_picker(
            (0.0, 0.0, 10.0),
            (220.0, 100.0),
            Viewport {
                left: 0.0,
                top: 0.0,
                right: 1100.0,
                bottom: 20.0,
            },
        );
        assert_eq!(left, 12.0);
        assert_eq!(top, 12.0);
    }

    #[test]
    fn a_picked_language_writes_the_token_and_plain_clears_it() {
        assert_eq!(language_value(&LANGUAGES[0]), None);
        for option in LANGUAGES.iter().skip(1) {
            assert_eq!(
                language_value(option).as_deref(),
                Some(option.token),
                "{} keeps its fence token",
                option.label
            );
        }
    }
}

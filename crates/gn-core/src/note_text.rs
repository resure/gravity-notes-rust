//! Pure text/id helpers shared by every note store — the Rust port of
//! `src/storage/noteText.ts`, semantics preserved case for case.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

pub const MD_EXT: &str = ".md";

/// Marker file that keeps a deliberately-empty folder alive.
pub const FOLDER_MARKER: &str = ".gnkeep";

/// The single root-level folder that holds media attachments.
pub const ATTACHMENTS_DIR: &str = "Attachments";

/// Directory names the note/folder walks never descend at any depth.
pub const SKIP_DIR_NAMES: &[&str] = &["node_modules"];

/// The root-level folder that holds trashed (soft-deleted) notes.
pub const TRASH_DIR: &str = ".trash";

/// Marker suffix the stores mint for their own write temporaries.
pub const WRITE_TMP_SUFFIX: &str = ".gn-tmp";
/// Marker suffix used by the file stores while renaming.
pub const RENAME_TMP_SUFFIX: &str = ".rename-tmp";

/// The leaf (last `/` segment) of a note id.
pub fn basename(id: &str) -> &str {
    match id.rfind('/') {
        Some(slash) => &id[slash + 1..],
        None => id,
    }
}

/// The POSIX folder path of a note id, without a trailing slash; `""` for a root-level note.
pub fn dirname(id: &str) -> &str {
    match id.rfind('/') {
        Some(slash) => &id[..slash],
        None => "",
    }
}

/// Join a POSIX folder path and a leaf into a note id. An empty `parent` means root.
pub fn join_path(parent: &str, leaf: &str) -> String {
    let dir = parent.trim_end_matches('/');
    if dir.is_empty() {
        leaf.to_string()
    } else {
        format!("{dir}/{leaf}")
    }
}

/// A folder path rendered as a readable crumb: `Work/Sub` → `Work / Sub`; `""` (root) stays `""`.
pub fn format_crumb(path: &str) -> String {
    if path.is_empty() {
        String::new()
    } else {
        path.split('/').collect::<Vec<_>>().join(" / ")
    }
}

/// Whether the id's leaf is a Markdown file (case-insensitive).
pub fn is_markdown_file(id: &str) -> bool {
    basename(id).to_lowercase().ends_with(MD_EXT)
}

/// Whether a leaf is an editable file: Markdown, `.txt`, or an extensionless name, never a dotfile.
pub fn is_editable_file_name(name: &str) -> bool {
    let leaf = basename(name);
    !leaf.is_empty()
        && !leaf.starts_with('.')
        && (is_markdown_file(leaf) || leaf.to_lowercase().ends_with(".txt") || !leaf.contains('.'))
}

/// Reject bytes that cannot be edited as text (C0 controls other than tab/newline, and DEL).
pub fn assert_plain_text(content: &str) -> Result<(), String> {
    if content.chars().any(|ch| {
        let code = ch as u32;
        matches!(code, 0x00..=0x08 | 0x0b | 0x0c | 0x0e..=0x1f | 0x7f)
    }) {
        return Err("This file contains binary data and cannot be edited as text".to_string());
    }
    Ok(())
}

/// The text an editor opens for this file: Markdown bodies are canonicalised, plain text is literal.
pub fn read_note_content(id: &str, content: &str) -> Result<String, String> {
    if is_markdown_file(id) {
        return Ok(strip_trailing_newlines(content).to_string());
    }
    assert_plain_text(content)?;
    Ok(content.to_string())
}

/// The bytes a store writes for this file: Markdown gets the canonical body, plain text is literal.
pub fn write_note_content(id: &str, content: &str) -> Result<String, String> {
    if is_markdown_file(id) {
        return Ok(canonical_body(content));
    }
    assert_plain_text(content)?;
    Ok(content.to_string())
}

/// List-preview snippet for a file, respecting its type.
pub fn preview_for_file(id: &str, content: &str) -> String {
    if is_markdown_file(id) {
        preview_from_content(content)
    } else {
        let collapsed = content.split_whitespace().collect::<Vec<_>>().join(" ");
        collapsed.chars().take(140).collect()
    }
}

/// Filename a rename produces, preserving the file's own type.
pub fn renamed_file_name(id: &str, next_title: &str) -> Result<String, String> {
    let base = sanitize_title(next_title);
    if is_markdown_file(id) {
        return Ok(format!("{base}{MD_EXT}"));
    }
    let (_, extension) = split_ext(basename(id));
    let next = if !extension.is_empty() && !base.contains('.') {
        format!("{base}{extension}")
    } else {
        base
    };
    if !is_editable_file_name(&next) || is_markdown_file(&next) {
        return Err("Keep the .txt extension or use a filename without an extension".to_string());
    }
    Ok(next)
}

/// Strip the `.md` extension off the *leaf* to get a display title (basename-first).
pub fn title_from_file_name(name: &str) -> String {
    let leaf = basename(name);
    if leaf.to_lowercase().ends_with(MD_EXT) {
        leaf[..leaf.len() - MD_EXT.len()].to_string()
    } else {
        leaf.to_string()
    }
}

/// Trailing newlines are insignificant in Markdown; drop them for a canonical body.
pub fn strip_trailing_newlines(text: &str) -> &str {
    text.trim_end_matches('\n')
}

/// Canonical on-disk body: the body followed by a single blank line at EOF.
pub fn canonical_body(content: &str) -> String {
    format!("{}\n\n", strip_trailing_newlines(content))
}

/// Whether a Markdown image `src` points at an in-vault attachment (vs. an external/data/blob URL).
pub fn is_attachment_ref(src: &str) -> bool {
    src.starts_with(&format!("{ATTACHMENTS_DIR}/"))
}

static MD_IMAGE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\[[^\]]*\]\(\s*(?:<([^>]*)>|([^)\s]+))").unwrap());
static MD_LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!?\[[^\]]*\]\(\s*(?:<([^>]*)>|([^)\s]+))").unwrap());

fn scan_attachment_refs(content: &str, pattern: &Regex) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for caps in pattern.captures_iter(content) {
        let dest = caps
            .get(1)
            .or_else(|| caps.get(2))
            .map(|m| m.as_str().trim())
            .unwrap_or("");
        if is_attachment_ref(dest) && seen.insert(dest.to_string()) {
            out.push(dest.to_string());
        }
    }
    out
}

/// Every distinct `Attachments/…` reference a note makes — images AND plain links.
pub fn attachment_refs_in(content: &str) -> Vec<String> {
    scan_attachment_refs(content, &MD_LINK_RE)
}

/// The attachment references used as an image `src`.
pub fn attachment_image_refs_in(content: &str) -> Vec<String> {
    scan_attachment_refs(content, &MD_IMAGE_RE)
}

/// Collapse a slice of note Markdown to a flat one-line string for previews/snippets.
pub fn de_markdown_inline(text: &str) -> String {
    static NBSP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new("&nbsp;").unwrap());
    static EMPH_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[*_`~]").unwrap());
    static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    let text = NBSP_RE.replace_all(text, " ");
    let text = EMPH_RE.replace_all(&text, "");
    WS_RE.replace_all(&text, " ").trim().to_string()
}

/// A single flowing snippet of the body for the list preview.
pub fn preview_from_content(text: &str) -> String {
    static IMG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[[^\]]*\]\([^)]*\)").unwrap());
    static LINK_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\([^)]*\)").unwrap());
    static WIKI_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[\[([^\[\]\n]+)\]\]").unwrap());
    static ANCHOR_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^(\s{0,3}#{1,6}\s.*?)(?:[ \t]+\{#[^\s{}]+\})+[ \t]*$").unwrap()
    });
    static BLOCK_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?m)^(?:\s{0,3}#{1,6}\s+|\s*>\s?|\s*[-*+]\s+|\s*\d+\.\s+|\[[ xX]\]\s+|\[![A-Za-z]+\][+-]?\s*)+",
        )
        .unwrap()
    });
    static ESC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\([^\sA-Za-z0-9])").unwrap());
    static HARDBREAK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)\\$").unwrap());

    let s = IMG_RE.replace_all(text, "");
    let s = LINK_RE.replace_all(&s, "$1");
    let s = WIKI_RE.replace_all(&s, "$1");
    let s = ANCHOR_RE.replace_all(&s, "$1");
    let s = BLOCK_RE.replace_all(&s, "");
    let s = ESC_RE.replace_all(&s, "$1");
    let s = HARDBREAK_RE.replace_all(&s, "");
    let flat = de_markdown_inline(&s);
    flat.chars().take(140).collect()
}

/// Turn a user-supplied title into a safe file-name *segment* (one leaf, no extension).
pub fn sanitize_segment(title: &str) -> String {
    static ILLEGAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[/\\:*?"<>|]"#).unwrap());
    static CONTROL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\x00-\x1f]").unwrap());
    static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    let cleaned = ILLEGAL_RE.replace_all(title, " ");
    let cleaned = CONTROL_RE.replace_all(&cleaned, " ");
    let cleaned = WS_RE.replace_all(&cleaned, " ");
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "Untitled".to_string()
    } else {
        cleaned.to_string()
    }
}

/// A note *title* is one visible leaf segment: sanitized, and never a hidden dotfile.
pub fn sanitize_title(title: &str) -> String {
    static LEADING_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[.\s]+").unwrap());
    let segmented = sanitize_segment(title);
    let stripped = LEADING_RE.replace(&segmented, "").to_string();
    if stripped.is_empty() {
        "Untitled".to_string()
    } else {
        stripped.to_string()
    }
}

/// Whether a folder-name segment collides with storage the backends own and hide from the tree.
pub fn is_reserved_segment(segment: &str) -> bool {
    let trimmed = segment.trim();
    let lower = trimmed.to_lowercase();
    trimmed.starts_with('.')
        || lower == ATTACHMENTS_DIR.to_lowercase()
        || SKIP_DIR_NAMES.contains(&lower.as_str())
}

fn dereserve_segment(segment: &str) -> String {
    let trimmed = segment.trim_start_matches('.').trim();
    let mut owned = if trimmed.is_empty() {
        "Untitled".to_string()
    } else {
        trimmed.to_string()
    };
    while is_reserved_segment(&owned) {
        owned.push('_');
    }
    owned
}

/// Clean a user-supplied POSIX-relative folder path (reserved segments are kept, so a caller can
/// reject them with [`is_reserved_segment`]).
pub fn sanitize_dir(rel_dir: &str) -> String {
    rel_dir
        .split('/')
        .map(str::trim)
        .filter(|segment| !segment.is_empty() && *segment != "." && *segment != "..")
        .map(sanitize_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// Like [`sanitize_dir`], but for an untrusted import path: de-reserve every segment.
pub fn sanitize_import_dir(rel_dir: &str) -> String {
    let clean = sanitize_dir(rel_dir);
    if clean.is_empty() {
        return clean;
    }
    clean
        .split('/')
        .map(dereserve_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// Find a free file name, appending a numeric suffix on collisions.
pub fn unique_name(
    base: &str,
    exists: impl Fn(&str) -> bool,
    extension: &str,
) -> Result<String, String> {
    if !extension.is_empty()
        && extension.to_lowercase() != ".md"
        && extension.to_lowercase() != ".txt"
    {
        return Err("Unsupported text file extension".to_string());
    }
    for i in 1..=100_000 {
        let candidate = if i == 1 {
            format!("{base}{extension}")
        } else {
            format!("{base} {i}{extension}")
        };
        if !is_editable_file_name(&candidate) {
            return Err("Unsupported text filename".to_string());
        }
        if !exists(&candidate) {
            return Ok(candidate);
        }
    }
    Err(format!("Could not find a free file name for \"{base}\""))
}

/// Split a file name into `(base, ext)` where `ext` includes the leading dot.
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    }
}

/// Resolve a free attachment file name, preserving the extension and appending `-2`, `-3`, …
pub fn unique_attachment_name(
    desired_name: &str,
    exists: impl Fn(&str) -> bool,
) -> Result<String, String> {
    static URL_UNSAFE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[()\[\]\s]+").unwrap());
    static DASHES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-+").unwrap());
    let (raw_base, ext) = split_ext(desired_name);
    let cleaned = sanitize_segment(raw_base);
    let cleaned = URL_UNSAFE_RE.replace_all(&cleaned, "-");
    let cleaned = DASHES_RE.replace_all(&cleaned, "-");
    let cleaned = cleaned.trim_matches('-');
    let base = if cleaned.is_empty() { "file" } else { cleaned };
    for i in 1..=100_000 {
        let candidate = if i == 1 {
            format!("{base}{ext}")
        } else {
            format!("{base}-{i}{ext}")
        };
        if !exists(&candidate) {
            return Ok(candidate);
        }
    }
    Err(format!(
        "Could not find a free file name for \"{desired_name}\""
    ))
}

/// Best-effort MIME type for a file name's extension.
pub fn mime_from_name(name: &str) -> &'static str {
    let (_, ext) = split_ext(name);
    match ext.to_lowercase().as_str() {
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".svg" => "image/svg+xml",
        ".avif" => "image/avif",
        ".bmp" => "image/bmp",
        _ => "",
    }
}

/// Whether an attachment name is an image, for the inline-image renderer.
pub fn is_image_name(name: &str) -> bool {
    matches!(
        mime_from_name(name),
        "image/png"
            | "image/jpeg"
            | "image/gif"
            | "image/webp"
            | "image/svg+xml"
            | "image/avif"
            | "image/bmp"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_file_formats() {
        for name in ["note.md", "Work/pass.junk.TXT", "money"] {
            assert!(is_editable_file_name(name), "{name}");
        }
        for name in [
            "",
            ".env",
            "Work/.hidden.txt",
            "data.csv",
            "note.md.gn-tmp",
            "note.rename-tmp",
        ] {
            assert!(!is_editable_file_name(name), "{name}");
        }
        assert!(is_markdown_file("Work/Note.MD"));
        assert!(!is_markdown_file("note.txt"));
    }

    #[test]
    fn plain_text_shape_is_preserved() {
        let content = "\u{feff}# literal\r\n\r\n";
        assert_eq!(read_note_content("note.txt", content).unwrap(), content);
        assert_eq!(write_note_content("money", content).unwrap(), content);
        assert_eq!(read_note_content("note.md", "body\n\n").unwrap(), "body");
        assert_eq!(write_note_content("note.md", "body").unwrap(), "body\n\n");
        assert!(read_note_content("binary", "\0").is_err());
    }

    #[test]
    fn rename_preserves_text_file_conventions() {
        assert_eq!(
            renamed_file_name("Work/note.txt", "renamed").unwrap(),
            "renamed.txt"
        );
        assert_eq!(
            renamed_file_name("Work/note.txt", "pass.junk.txt").unwrap(),
            "pass.junk.txt"
        );
        assert_eq!(renamed_file_name("Work/money", "budget").unwrap(), "budget");
        assert!(renamed_file_name("note.txt", "data.csv").is_err());
        assert!(renamed_file_name("money", "data.csv").is_err());
    }

    #[test]
    fn folder_marker_is_a_dotfile_that_is_not_a_note() {
        assert_eq!(FOLDER_MARKER, ".gnkeep");
        assert!(FOLDER_MARKER.starts_with('.'));
        assert!(!FOLDER_MARKER.ends_with(MD_EXT));
    }

    #[test]
    fn basename_and_dirname() {
        assert_eq!(basename("Ideas.md"), "Ideas.md");
        assert_eq!(basename("Work/Sub/Deep Note.md"), "Deep Note.md");
        assert_eq!(dirname("Ideas.md"), "");
        assert_eq!(dirname("Work/Sub/Deep Note.md"), "Work/Sub");
    }

    #[test]
    fn join_path_round_trips() {
        assert_eq!(join_path("", "Ideas.md"), "Ideas.md");
        assert_eq!(join_path("Work", "Roadmap.md"), "Work/Roadmap.md");
        assert_eq!(join_path("Work/", "Note.md"), "Work/Note.md");
        assert_eq!(join_path("Work/Sub//", "Note.md"), "Work/Sub/Note.md");
        let id = "Work/Sub/Note.md";
        assert_eq!(join_path(dirname(id), basename(id)), id);
    }

    #[test]
    fn titles_are_basename_first() {
        assert_eq!(title_from_file_name("Ideas.md"), "Ideas");
        assert_eq!(title_from_file_name("Work/Roadmap.md"), "Roadmap");
        assert_eq!(title_from_file_name("Work/ReadMe.MD"), "ReadMe");
        assert_eq!(title_from_file_name("Work/no-extension"), "no-extension");
    }

    #[test]
    fn sanitize_segment_rules() {
        assert_eq!(sanitize_segment("a/b\\c"), "a b c");
        assert_eq!(sanitize_segment("  Hello:  *World*?  "), "Hello World");
        assert_eq!(sanitize_segment("a<b>c|d"), "a b c d");
        assert_eq!(sanitize_segment(""), "Untitled");
        assert_eq!(sanitize_segment("///"), "Untitled");
    }

    #[test]
    fn sanitize_title_never_makes_a_dotfile() {
        assert_eq!(sanitize_title(".hidden"), "hidden");
        assert_eq!(sanitize_title("..."), "Untitled");
        assert_eq!(sanitize_title("Work/Plan"), "Work Plan");
        assert_eq!(sanitize_title("./.hidden"), "hidden");
        assert_eq!(sanitize_title(".. .idea"), "idea");
        assert_eq!(sanitize_title(". / ."), "Untitled");
        assert_eq!(sanitize_title(".. .release.v2"), "release.v2");
    }

    #[test]
    fn sanitize_dir_rules() {
        assert_eq!(sanitize_dir(""), "");
        assert_eq!(sanitize_dir("/"), "");
        assert_eq!(sanitize_dir("/Work//Sub/"), "Work/Sub");
        assert_eq!(sanitize_dir("Work/../Sub"), "Work/Sub");
        assert_eq!(sanitize_dir("../../etc"), "etc");
        assert_eq!(sanitize_dir("./Work/."), "Work");
        assert_eq!(sanitize_dir("..foo/.bar"), "..foo/.bar");
        assert_eq!(sanitize_dir("Work:1/Sub*2"), "Work 1/Sub 2");
        assert_eq!(sanitize_import_dir(".git/Notes"), "git/Notes");
        assert_eq!(
            sanitize_import_dir("node_modules/Note"),
            "node_modules_/Note"
        );
    }

    #[test]
    fn attachment_refs() {
        let content = "![pie](Attachments/pie.png) and [pdf](Attachments/report.pdf) \
                       and [web](https://example.com/x.png) ![](<Attachments/a b.png>)";
        let refs = attachment_refs_in(content);
        assert_eq!(
            refs,
            vec![
                "Attachments/pie.png",
                "Attachments/report.pdf",
                "Attachments/a b.png"
            ]
        );
        let images = attachment_image_refs_in(content);
        assert_eq!(images, vec!["Attachments/pie.png", "Attachments/a b.png"]);
    }

    #[test]
    fn preview_strips_markdown() {
        let content = "# Title {#id}\n\n![img](Attachments/x.png) A **bold** [link](https://x.y) \
                       [[Wiki]] and `code`\n- item one\n> quoted";
        let preview = preview_from_content(content);
        assert!(
            preview.starts_with("Title A bold link Wiki and code item one quoted"),
            "{preview}"
        );
        assert_eq!(preview.chars().count() <= 140, true);
    }

    #[test]
    fn unique_names() {
        let name = unique_name("Untitled", |candidate| candidate == "Untitled.md", MD_EXT).unwrap();
        assert_eq!(name, "Untitled 2.md");
        assert!(unique_name("x", |_| false, ".csv").is_err());
        let attachment = unique_attachment_name("my photo (1).png", |candidate| {
            candidate == "my-photo-1.png"
        })
        .unwrap();
        assert_eq!(attachment, "my-photo-1-2.png");
    }

    #[test]
    fn mime_types() {
        assert_eq!(mime_from_name("a.PNG"), "image/png");
        assert_eq!(mime_from_name("a.pdf"), "");
        assert!(is_image_name("Attachments/x.webp"));
        assert!(!is_image_name("Attachments/x.pdf"));
    }
}

//! PT Serif — the opt-in serif face for note content (`Settings › Editor font › Serif`).
//!
//! The web app self-hosted @fontsource's woff2 subsets (`../gravity-notes/src/fonts/pt-serif.css`,
//! latin + latin-ext × {400, 700} × {normal, italic}). The native app has no @font-face CSS, so it
//! embeds the four full faces instead — the same OFL-licensed build published in the Google Fonts
//! repository (`ofl/ptserif/PT_Serif-Web-{Regular,Italic,Bold,BoldItalic}.ttf`). Full fonts rather
//! than the web subsets: a notes folder can contain any script, and the editor fonts are chosen per
//! note, so there is no set of pages to pre-subset against.
//!
//! PT Serif is © 2010 ParaType Ltd, licensed under the SIL Open Font License 1.1 — the licence text
//! is embedded next to the fonts in `assets/fonts/OFL.txt`.
//!
//! ## Wiring
//!
//! [`load`] registers the faces with gpui's in-memory font source; call it once, before the first
//! window is opened (gpui keeps the bytes for the lifetime of the process, and the text system only
//! needs telling once). After that `theme::SERIF_FONT` ("PT Serif") resolves through
//! `font_family(...)` / `Font { family: "PT Serif", .. }` — nothing else is needed; gpui picks the
//! right face from the font's weight/style traits for `font_weight(BOLD)` and italic text.

use std::borrow::Cow;

use gpui::App;

/// `pt-serif-latin-400-normal` (weight 400, upright).
static REGULAR: &[u8] = include_bytes!("../../../assets/fonts/PT_Serif-Web-Regular.ttf");
/// `pt-serif-latin-400-italic` (weight 400, italic).
static ITALIC: &[u8] = include_bytes!("../../../assets/fonts/PT_Serif-Web-Italic.ttf");
/// `pt-serif-latin-700-normal` (weight 700, upright).
static BOLD: &[u8] = include_bytes!("../../../assets/fonts/PT_Serif-Web-Bold.ttf");
/// `pt-serif-latin-700-italic` (weight 700, italic — the editor's bold-italic runs).
static BOLD_ITALIC: &[u8] = include_bytes!("../../../assets/fonts/PT_Serif-Web-BoldItalic.ttf");

/// Every embedded face, in registration order.
static FACES: [&[u8]; 4] = [REGULAR, ITALIC, BOLD, BOLD_ITALIC];

/// Register the embedded PT Serif faces with gpui's text system.
///
/// Call once during app start-up, before the first window (so the first measured frame already has
/// the real metrics — registering later would re-layout text that is already on screen). The fonts
/// are kept as borrowed `'static` bytes: gpui's macOS back-end wraps them in a `CGFont` without
/// copying, so this adds no runtime allocation.
///
/// A registration failure is not fatal: the serif editor font then falls back down its stack
/// (`georgia`/`Times New Roman`) exactly like a browser whose font failed to load.
pub fn load(cx: &mut App) {
    let mut fonts: Vec<Cow<'static, [u8]>> =
        FACES.iter().map(|face| Cow::Borrowed(*face)).collect();
    // The UI monospace face is macOS's hidden system SF Mono family (`/System/Library/Fonts/
    // SFNSMono.ttf`). CoreText exposes it by name to an app, but gpui's font collection cannot
    // enumerate hidden system families, so load the faces into the in-memory source: then
    // `theme::MONO_FONT` (".SF NS Mono") resolves exactly like `ui-monospace` does in Chrome.
    // Missing files are not fatal — the family then falls back to the CSS stack's next entries.
    for path in [
        "/System/Library/Fonts/SFNSMono.ttf",
        "/System/Library/Fonts/SFNSMonoItalic.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.push(Cow::Owned(bytes));
        }
    }
    if let Err(error) = cx.text_system().add_fonts(fonts) {
        eprintln!("gravity-notes: could not register the bundled fonts: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_face_is_embedded_and_looks_like_a_font() {
        assert_eq!(FACES.len(), 4);
        for (index, face) in FACES.iter().enumerate() {
            assert!(face.len() > 1024, "face {index} is suspiciously small");
            // Both formats start with a 4-byte tag: TrueType is 0x00010000, CFF-flavoured OTTO.
            let magic = &face[..4];
            assert!(
                magic == [0x00, 0x01, 0x00, 0x00] || magic == *b"OTTO",
                "face {index} is not a font file (magic {magic:?})"
            );
        }
        // The four styles must be distinct files, not the same face repeated.
        for first in 0..FACES.len() {
            for second in first + 1..FACES.len() {
                assert_ne!(
                    FACES[first], FACES[second],
                    "faces {first} and {second} are identical"
                );
            }
        }
    }

    #[test]
    fn registered_family_matches_the_theme_constant() {
        // gpui picks the faces by family name; keep it in sync with the serif editor font.
        assert_eq!("PT Serif", crate::theme::SERIF_FONT);
    }
}

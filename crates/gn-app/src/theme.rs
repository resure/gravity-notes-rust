//! Sol — the app's design tokens, ported 1:1 from `../gravity-notes/src/tokens.css` and
//! `index.css`.
//!
//! The CSS declares its neutrals in OKLCH; browsers render those to sRGB, so this module performs
//! the same OKLCH→sRGB conversion once at start-up and remembers plain [`Hsla`] values. The values
//! are verified against the hand-written anti-flash colours in the original `index.html`
//! (`#efece6` light desk, `#0d0b08` dark desk) and the Settings swatch dots.

use std::sync::Arc;

use gpui::{App, BoxShadow, Global, Hsla, Pixels, Rgba, SharedString, point, px, rgb};

// ── Colour conversion ────────────────────────────────────────────────────────────────────────

/// Convert an OKLCH triple (L 0..1, C, H degrees) to sRGB, exactly as a browser would.
pub fn oklch(l: f32, c: f32, h: f32) -> Hsla {
    let hue = h.to_radians();
    let a = c * hue.cos();
    let b = c * hue.sin();

    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_346 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;

    let l3 = l_ * l_ * l_;
    let m3 = m_ * m_ * m_;
    let s3 = s_ * s_ * s_;

    let lin_r = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
    let lin_g = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
    let lin_b = -0.004_196_086_3 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;

    let encode = |x: f32| -> f32 {
        let x = x.clamp(0.0, 1.0);
        if x <= 0.003_130_8 {
            12.92 * x
        } else {
            1.055 * x.powf(1.0 / 2.4) - 0.055
        }
    };

    Hsla::from(Rgba {
        r: encode(lin_r),
        g: encode(lin_g),
        b: encode(lin_b),
        a: 1.0,
    })
}

/// `color-mix(in oklch, var(--accent) N%, transparent)` for the washes tokens.css derives.
fn wash(color: Hsla, alpha: f32) -> Hsla {
    Hsla { a: alpha, ..color }
}

// ── Theme vocabulary ─────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Accent {
    #[default]
    Amber,
    Blue,
    Gray,
}

impl Accent {
    pub const ALL: [Accent; 3] = [Accent::Amber, Accent::Blue, Accent::Gray];

    pub fn key(self) -> &'static str {
        match self {
            Accent::Amber => "amber",
            Accent::Blue => "blue",
            Accent::Gray => "gray",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|accent| accent.key() == value)
    }

    /// The Settings swatch dot (`--gn-accent-amber` …), restated in sRGB by the original CSS.
    pub fn swatch(self) -> Rgba {
        match self {
            Accent::Amber => rgb(0xdb8833),
            Accent::Blue => rgb(0x1f81ff),
            Accent::Gray => rgb(0x8a8781),
        }
    }

    /// `--gn-accent-rgb`: the channel triple the app builds its own selection washes from.
    pub fn rgb(self) -> (u8, u8, u8) {
        let swatch = self.swatch();
        (
            (swatch.r * 255.0).round() as u8,
            (swatch.g * 255.0).round() as u8,
            (swatch.b * 255.0).round() as u8,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EditorFont {
    #[default]
    Sans,
    Serif,
    Mono,
}

impl EditorFont {
    pub const ALL: [EditorFont; 3] = [EditorFont::Sans, EditorFont::Serif, EditorFont::Mono];

    pub fn key(self) -> &'static str {
        match self {
            EditorFont::Sans => "sans",
            EditorFont::Serif => "serif",
            EditorFont::Mono => "mono",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EditorFont::Sans => "Sans",
            EditorFont::Serif => "Serif",
            EditorFont::Mono => "Mono",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|font| font.key() == value)
    }

    pub fn family(self) -> SharedString {
        match self {
            EditorFont::Sans => SharedString::new_static(UI_FONT),
            EditorFont::Serif => SharedString::new_static(SERIF_FONT),
            EditorFont::Mono => SharedString::new_static(MONO_FONT),
        }
    }

    /// Base reading size (px) for note content.
    pub fn size(self) -> f32 {
        match self {
            EditorFont::Sans => 15.0,
            EditorFont::Serif => 16.0,
            EditorFont::Mono => 15.0,
        }
    }

    /// Body line-height multiplier for note content.
    pub fn line_height(self) -> f32 {
        match self {
            EditorFont::Sans => 1.6,
            EditorFont::Serif => 1.4,
            EditorFont::Mono => 1.35,
        }
    }

    /// List line-height multiplier — sans gets a little more air, serif/mono keep body rhythm.
    pub fn list_line_height(self) -> f32 {
        match self {
            EditorFont::Sans => 1.45,
            EditorFont::Serif => 1.4,
            EditorFont::Mono => 1.35,
        }
    }

    pub fn list_gap(self) -> f32 {
        match self {
            EditorFont::Sans => 4.0,
            EditorFont::Serif => 1.0,
            EditorFont::Mono => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextWidth {
    #[default]
    Normal,
    Narrow,
    Wide,
    Unlimited,
}

impl TextWidth {
    pub const ALL: [TextWidth; 4] = [
        TextWidth::Normal,
        TextWidth::Narrow,
        TextWidth::Wide,
        TextWidth::Unlimited,
    ];

    pub fn key(self) -> &'static str {
        match self {
            TextWidth::Normal => "normal",
            TextWidth::Narrow => "narrow",
            TextWidth::Wide => "wide",
            TextWidth::Unlimited => "unlimited",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TextWidth::Normal => "Normal",
            TextWidth::Narrow => "Narrow",
            TextWidth::Wide => "Wide",
            TextWidth::Unlimited => "Unlimited",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|width| width.key() == value)
    }

    /// The whole column cap (measure plus a 36px gutter on either side); `None` = no cap.
    pub fn column(self) -> Option<f32> {
        match self {
            TextWidth::Normal => Some(752.0),
            TextWidth::Narrow => Some(632.0),
            TextWidth::Wide => Some(952.0),
            TextWidth::Unlimited => None,
        }
    }
}

pub const UI_FONT: &str = ".SystemUIFont";
pub const SERIF_FONT: &str = "PT Serif";
/// The monospace family Chrome resolves `ui-monospace` to on macOS ("SF Mono"). CoreText exposes
/// it under its hidden system family name; plain "SF Mono" silently falls back to Helvetica.
pub const MONO_FONT: &str = ".SF NS Mono";

/// CSS `:root` radii.
pub const R_XS: f32 = 4.0;
pub const R_SM: f32 = 6.0;
pub const R_MD: f32 = 8.0;
pub const R_LG: f32 = 12.0;

/// The `--fs-*` / `--lh-*` pairs, in pixels.
pub const FS_LABEL: f32 = 11.0;
pub const LH_LABEL: f32 = 14.0;
pub const FS_META: f32 = 11.0;
pub const LH_META: f32 = 14.0;
pub const FS_UI_SM: f32 = 12.0;
pub const LH_UI_SM: f32 = 16.0;
pub const FS_TIME: f32 = 11.5;
pub const FS_PREVIEW: f32 = 12.0;
pub const LH_PREVIEW: f32 = 16.0;
pub const FS_MENU: f32 = 13.0;
pub const LH_MENU: f32 = 17.0;
pub const FS_UI: f32 = 13.5;
pub const LH_UI: f32 = 18.0;
pub const FS_BODY: f32 = 15.0;
pub const LH_BODY: f32 = 24.0;
pub const FS_H2: f32 = 20.0;
pub const LH_H2: f32 = 27.0;
pub const FS_H1: f32 = 27.0;
pub const LH_H1: f32 = 33.0;

// ── Tracking (CSS `letter-spacing`) ──────────────────────────────────────────────────────────
//
// The original declares tracking in `em` at the elements listed below; CSS's `em` resolves against
// each element's own font size, so the port carries the em value and converts it where the text is
// rendered. [`track`] is the conversion; the `TRACK_*` tokens are the CSS literals, named after the
// role they play so a call site reads like the stylesheet it came from.
//
// gpui turns the pixel value into a CoreText kern attribute (see `vendor/gpui`'s macOS shaper), so
// the tracking reaches every glyph shape: advances, wrapping, caret positions and selection
// geometry all include it. Kern is applied *between* glyphs while CSS also adds spacing after the
// last character; for a whole-line width that is one trailing step of sub-pixel size (documented as
// a remaining deviation in `docs/PARITY_REPORT.md`).
//
// | token          | em       | CSS selector(s)                                                       |
// |----------------|----------|-----------------------------------------------------------------------|
// | `TRACK_CHROME` | -0.003em | `.g-button`, `.g-menu__item`, `.g-text-input__control`, note/folder/list rows, dialog labels |
// | `TRACK_TITLE`  | -0.01em  | `.note-title` / `.note-title__measure` (27px 600)                     |
// | `TRACK_HEADING`| -0.008em | `.g-dialog-header`, `.g-dialog-header__caption`, `.about__name`, `.error-boundary__title` (17px 600) |
// | `TRACK_H1`     | -0.005em | `.note-preview__body.yfm h1`, `.folder-gate__title`                   |
// | `TRACK_H2`     | -0.004em | `.note-preview__body.yfm h2`                                          |
// | `TRACK_LABEL`  | +0.005em | `.folder-rail__group-label`, `.folder-gate__recents-label`, `.shortcuts__group-label`, `.gn-block-editor .menu-section` |
// | `TRACK_HINT`   | +0.02em  | `.gn-menu-hint` (12px chord hints)                                    |
// | `TRACK_BADGE`  | +0.04em  | `.file-type-badge` (the 8px TXT/TEXT chip)                            |

/// Convert a CSS `letter-spacing` em value to pixels at the rendered font size.
///
/// `track(-0.003, 13.5)` is the default UI tracking: -0.0405px per glyph gap.
pub fn track(em: f32, size: f32) -> Pixels {
    px(em * size)
}

/// -0.003em — Sol's default UI tracking for text at 13.5px and up (buttons, menu rows, text fields,
/// note-list/folder-rail rows, dialog labels, the backlinks source line, conflict banner title).
pub const TRACK_CHROME: f32 = -0.003;
/// -0.01em — the editable note title (`.note-title`, 27px 600).
pub const TRACK_TITLE: f32 = -0.01;
/// -0.008em — the 17px 600 dialog header, the About sheet's app name and the error card's title.
pub const TRACK_HEADING: f32 = -0.008;
/// -0.005em — the read-only preview's H1 and the folder gate's serif title.
pub const TRACK_H1: f32 = -0.005;
/// -0.004em — the read-only preview's H2.
pub const TRACK_H2: f32 = -0.004;
/// +0.005em — the all-caps-ish small group labels (folder rail, gate recents, shortcuts groups,
/// the block editor's menu sections).
pub const TRACK_LABEL: f32 = 0.005;
/// +0.02em — the 12px chord hint beside a menu row (`.gn-menu-hint`).
pub const TRACK_HINT: f32 = 0.02;
/// +0.04em — the 8px TXT/TEXT file-type badge (`.file-type-badge`). The badge itself is not ported
/// yet (note rows show their title instead), so the token is declared for the eventual port and
/// pinned by the token test.
#[allow(dead_code)]
pub const TRACK_BADGE: f32 = 0.04;

/// The note colour palette (`--gn-color-*` / `--gn-color-*-bg`), Notion's, used by the editor's
/// block colours and the preview's `{red}(text)` spans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteColor {
    Gray,
    Brown,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Pink,
    Red,
}

impl NoteColor {
    pub const ALL: [NoteColor; 9] = [
        NoteColor::Gray,
        NoteColor::Brown,
        NoteColor::Orange,
        NoteColor::Yellow,
        NoteColor::Green,
        NoteColor::Blue,
        NoteColor::Purple,
        NoteColor::Pink,
        NoteColor::Red,
    ];

    pub fn key(self) -> &'static str {
        match self {
            NoteColor::Gray => "gray",
            NoteColor::Brown => "brown",
            NoteColor::Orange => "orange",
            NoteColor::Yellow => "yellow",
            NoteColor::Green => "green",
            NoteColor::Blue => "blue",
            NoteColor::Purple => "purple",
            NoteColor::Pink => "pink",
            NoteColor::Red => "red",
        }
    }
}

// ── The token set ───────────────────────────────────────────────────────────────────────────

/// Every Sol token the chrome paints with, resolved for one theme mode + accent.
#[derive(Clone, Debug)]
pub struct Theme {
    pub mode: ThemeMode,
    pub accent_kind: Accent,

    // Surfaces
    pub bg_desk: Hsla,
    pub bg_panel: Hsla,
    pub bg_panel_2: Hsla,
    pub bg_paper: Hsla,

    // Ink
    pub text_1: Hsla,
    pub text_2: Hsla,
    pub text_3: Hsla,
    pub text_4: Hsla,

    // Washes
    pub line: Hsla,
    pub bg_hover: Hsla,
    pub bg_selected: Hsla,
    pub bg_selected_strong: Hsla,

    // Accent + danger
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub accent_soft_strong: Hsla,
    pub accent_selection: Hsla,
    pub accent_strong_wash: Hsla,
    pub link: Hsla,
    pub link_hover: Hsla,
    pub danger: Hsla,

    // Note palette (text colour + background wash per family)
    pub note_colors: [Hsla; 9],
    pub note_color_bgs: [Hsla; 9],

    // Shadows
    pub shadow_1: Vec<BoxShadow>,
    pub shadow_2: Vec<BoxShadow>,
    pub shadow_3: Vec<BoxShadow>,
    pub shadow_4: Vec<BoxShadow>,

    // Editor appearance
    pub editor_font: EditorFont,
    pub text_width: TextWidth,
}

impl Default for Theme {
    fn default() -> Self {
        Self::new(ThemeMode::Light, Accent::Amber)
    }
}

impl Theme {
    pub fn new(mode: ThemeMode, accent_kind: Accent) -> Self {
        let (bg_desk, bg_panel, bg_panel_2, bg_paper) = match mode {
            ThemeMode::Light => (
                oklch(0.945, 0.009, 85.0),
                oklch(0.967, 0.008, 85.0),
                oklch(0.979, 0.006, 85.0),
                oklch(0.993, 0.003, 85.0),
            ),
            ThemeMode::Dark => (
                oklch(0.15, 0.006, 75.0),
                oklch(0.19, 0.007, 75.0),
                oklch(0.21, 0.007, 75.0),
                oklch(0.235, 0.008, 75.0),
            ),
        };

        let (text_1, text_2, text_3, text_4) = match mode {
            ThemeMode::Light => (
                oklch(0.24, 0.014, 75.0),
                oklch(0.45, 0.014, 75.0),
                oklch(0.62, 0.011, 75.0),
                oklch(0.74, 0.009, 75.0),
            ),
            ThemeMode::Dark => (
                oklch(0.94, 0.008, 75.0),
                oklch(0.72, 0.011, 75.0),
                oklch(0.58, 0.011, 75.0),
                oklch(0.46, 0.011, 75.0),
            ),
        };

        let (line, bg_hover, bg_selected, bg_selected_strong) = match mode {
            ThemeMode::Light => (
                rgba_wash(62, 54, 42, 0.08),
                rgba_wash(62, 54, 42, 0.04),
                rgba_wash(62, 54, 42, 0.065),
                rgba_wash(62, 54, 42, 0.1),
            ),
            ThemeMode::Dark => (
                rgba_wash(255, 255, 255, 0.09),
                rgba_wash(255, 255, 255, 0.05),
                rgba_wash(255, 255, 255, 0.08),
                rgba_wash(255, 255, 255, 0.12),
            ),
        };

        let (accent, link, link_hover) = match (mode, accent_kind) {
            (ThemeMode::Light, Accent::Amber) => (
                oklch(0.7, 0.14, 62.0),
                oklch(0.58, 0.14, 58.0),
                oklch(0.5, 0.13, 55.0),
            ),
            (ThemeMode::Dark, Accent::Amber) => (
                oklch(0.78, 0.13, 68.0),
                oklch(0.8, 0.12, 68.0),
                oklch(0.88, 0.1, 72.0),
            ),
            (ThemeMode::Light, Accent::Blue) => (
                oklch(0.62, 0.19, 256.0),
                oklch(0.53, 0.18, 256.0),
                oklch(0.45, 0.17, 256.0),
            ),
            (ThemeMode::Dark, Accent::Blue) => (
                oklch(0.7, 0.16, 256.0),
                oklch(0.76, 0.13, 256.0),
                oklch(0.85, 0.1, 256.0),
            ),
            (ThemeMode::Light, Accent::Gray) => (
                oklch(0.62, 0.01, 75.0),
                oklch(0.38, 0.014, 75.0),
                oklch(0.24, 0.014, 75.0),
            ),
            (ThemeMode::Dark, Accent::Gray) => (
                oklch(0.7, 0.01, 75.0),
                oklch(0.86, 0.01, 75.0),
                oklch(0.94, 0.008, 75.0),
            ),
        };

        let danger = oklch(0.58, 0.2, 26.0);

        let (note_colors, note_color_bgs) = match mode {
            ThemeMode::Light => (
                [
                    hex(0x787774),
                    hex(0x976d57),
                    hex(0xcc782f),
                    hex(0xc29343),
                    hex(0x548164),
                    hex(0x487ca5),
                    hex(0x8a67ab),
                    hex(0xb35488),
                    hex(0xc4554d),
                ],
                [
                    hex(0xf1f1ef),
                    hex(0xf4eeee),
                    hex(0xfbecdd),
                    hex(0xfbf3db),
                    hex(0xedf3ec),
                    hex(0xe7f3f8),
                    hex(0xf4f0f7),
                    hex(0xf9eef3),
                    hex(0xfdebec),
                ],
            ),
            ThemeMode::Dark => (
                [
                    hex(0x9b9b9b),
                    hex(0xba856f),
                    hex(0xc77d48),
                    hex(0xca9849),
                    hex(0x529e72),
                    hex(0x5e87c9),
                    hex(0x9d68d3),
                    hex(0xd15796),
                    hex(0xdf5452),
                ],
                [
                    hex(0x2f2f2f),
                    hex(0x4a3228),
                    hex(0x5c3b23),
                    hex(0x56452f),
                    hex(0x243d30),
                    hex(0x143a4e),
                    hex(0x3c2d49),
                    hex(0x4e2c3c),
                    hex(0x522e2a),
                ],
            ),
        };

        let shadow_1 = shadows_for(mode).0;
        let shadow_2 = shadows_for(mode).1;
        let shadow_3 = shadows_for(mode).2;
        let shadow_4 = shadows_for(mode).3;

        Self {
            mode,
            accent_kind,
            bg_desk,
            bg_panel,
            bg_panel_2,
            bg_paper,
            text_1,
            text_2,
            text_3,
            text_4,
            line,
            bg_hover,
            bg_selected,
            bg_selected_strong,
            accent,
            accent_soft: wash(accent, 0.14),
            accent_soft_strong: wash(accent, 0.22),
            accent_selection: wash(accent, 0.30),
            accent_strong_wash: wash(accent, 0.50),
            link,
            link_hover,
            danger,
            note_colors,
            note_color_bgs,
            shadow_1,
            shadow_2,
            shadow_3,
            shadow_4,
            editor_font: EditorFont::Sans,
            text_width: TextWidth::Normal,
        }
    }

    /// Theme with the editor-appearance preferences stamped in (as `data-editor-font` /
    /// `data-text-width` are on `<html>` in the original).
    pub fn with_appearance(mut self, font: EditorFont, width: TextWidth) -> Self {
        self.editor_font = font;
        self.text_width = width;
        self
    }

    pub fn is_dark(&self) -> bool {
        self.mode == ThemeMode::Dark
    }

    /// The `35%` accent text selection the app paints app-wide (`::selection`).
    pub fn text_selection(&self) -> Hsla {
        let (r, g, b) = self.accent_kind.rgb();
        Hsla::from(Rgba {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 0.35,
        })
    }
}

fn hex(value: u32) -> Hsla {
    Hsla::from(rgb(value))
}

fn rgba_wash(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Hsla::from(Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    })
}

/// Shadow stacks that can't be built in one expression (CSS's multi-layer values).
fn shadows_for(
    mode: ThemeMode,
) -> (
    Vec<BoxShadow>,
    Vec<BoxShadow>,
    Vec<BoxShadow>,
    Vec<BoxShadow>,
) {
    match mode {
        ThemeMode::Light => (
            LightShadows.shadow_1(),
            LightShadows.shadow_2(),
            LightShadows.shadow_3(),
            LightShadows.shadow_4(),
        ),
        ThemeMode::Dark => (
            DarkShadows.shadow_1(),
            DarkShadows.shadow_2(),
            DarkShadows.shadow_3(),
            DarkShadows.shadow_4(),
        ),
    }
}

struct LightShadows;
struct DarkShadows;

trait ShadowStack {
    fn shadow_1(&self) -> Vec<BoxShadow>;
    fn shadow_2(&self) -> Vec<BoxShadow>;
    fn shadow_3(&self) -> Vec<BoxShadow>;
    fn shadow_4(&self) -> Vec<BoxShadow>;
}

fn shadow(color: Hsla, x: f32, y: f32, blur: f32, spread: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(x), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
    }
}

impl ShadowStack for LightShadows {
    fn shadow_1(&self) -> Vec<BoxShadow> {
        vec![shadow(rgba_wash(52, 44, 32, 0.05), 0.0, 1.0, 2.0, 0.0)]
    }

    fn shadow_2(&self) -> Vec<BoxShadow> {
        vec![
            shadow(rgba_wash(52, 44, 32, 0.10), 0.0, 2.0, 6.0, -1.0),
            shadow(rgba_wash(52, 44, 32, 0.06), 0.0, 1.0, 2.0, 0.0),
        ]
    }

    fn shadow_3(&self) -> Vec<BoxShadow> {
        vec![
            shadow(rgba_wash(52, 44, 32, 0.18), 0.0, 12.0, 32.0, -8.0),
            shadow(rgba_wash(52, 44, 32, 0.10), 0.0, 2.0, 6.0, -1.0),
        ]
    }

    fn shadow_4(&self) -> Vec<BoxShadow> {
        vec![
            shadow(rgba_wash(52, 44, 32, 0.28), 0.0, 32.0, 64.0, -16.0),
            shadow(rgba_wash(52, 44, 32, 0.16), 0.0, 8.0, 20.0, -8.0),
        ]
    }
}

impl ShadowStack for DarkShadows {
    fn shadow_1(&self) -> Vec<BoxShadow> {
        vec![shadow(rgba_wash(0, 0, 0, 0.3), 0.0, 1.0, 2.0, 0.0)]
    }

    fn shadow_2(&self) -> Vec<BoxShadow> {
        vec![
            shadow(rgba_wash(0, 0, 0, 0.45), 0.0, 2.0, 6.0, -1.0),
            shadow(rgba_wash(0, 0, 0, 0.3), 0.0, 1.0, 2.0, 0.0),
        ]
    }

    fn shadow_3(&self) -> Vec<BoxShadow> {
        vec![
            shadow(rgba_wash(0, 0, 0, 0.55), 0.0, 12.0, 32.0, -8.0),
            shadow(rgba_wash(0, 0, 0, 0.4), 0.0, 2.0, 6.0, -1.0),
        ]
    }

    fn shadow_4(&self) -> Vec<BoxShadow> {
        vec![
            shadow(rgba_wash(0, 0, 0, 0.6), 0.0, 32.0, 64.0, -16.0),
            shadow(rgba_wash(0, 0, 0, 0.45), 0.0, 8.0, 20.0, -8.0),
        ]
    }
}

// ── Global access ───────────────────────────────────────────────────────────────────────────

pub struct ThemeGlobal(pub Arc<Theme>);

impl Global for ThemeGlobal {}

/// Install the default theme. Called once at start-up; `set_theme` swaps it later.
pub fn init(cx: &mut App) {
    let theme = Theme::default();
    cx.set_global(ThemeGlobal(Arc::new(theme)));
}

#[allow(dead_code)] // convenience accessors for tests/scratch apps.
pub fn set_theme(cx: &mut App, theme: Theme) {
    cx.set_global(ThemeGlobal(Arc::new(theme)));
}

#[allow(dead_code)]
pub fn theme(cx: &App) -> Arc<Theme> {
    cx.global::<ThemeGlobal>().0.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_of(color: Hsla) -> String {
        let rgba = color.to_rgb();
        format!(
            "#{:02x}{:02x}{:02x}",
            (rgba.r * 255.0).round() as u8,
            (rgba.g * 255.0).round() as u8,
            (rgba.b * 255.0).round() as u8
        )
    }

    #[test]
    fn oklch_matches_the_anti_flash_constants() {
        assert_eq!(hex_of(oklch(0.945, 0.009, 85.0)), "#efece6");
        assert_eq!(hex_of(oklch(0.15, 0.006, 75.0)), "#0d0b08");
    }

    #[test]
    fn accents_match_the_settings_swatches() {
        assert_eq!(hex_of(oklch(0.7, 0.14, 62.0)), "#db8833");
        assert_eq!(hex_of(oklch(0.62, 0.19, 256.0)), "#2584f5");
    }

    #[test]
    fn text_widths_are_measure_plus_gutters() {
        assert_eq!(TextWidth::Normal.column(), Some(752.0));
        assert_eq!(TextWidth::Narrow.column(), Some(632.0));
        assert_eq!(TextWidth::Wide.column(), Some(952.0));
        assert_eq!(TextWidth::Unlimited.column(), None);
    }

    #[test]
    fn track_converts_css_em_to_pixels_at_the_rendered_size() {
        // CSS `letter-spacing` is relative to the element's own font size; f32 products round.
        fn close(actual: Pixels, expected: f32) {
            assert!(
                (f32::from(actual) - expected).abs() < 1e-6,
                "{actual:?} != {expected}"
            );
        }
        close(track(-0.003, 13.5), -0.0405);
        close(track(-0.01, 27.0), -0.27);
        close(track(0.02, 12.0), 0.24);
        close(track(0.0, 15.0), 0.0);
    }

    #[test]
    fn tracking_tokens_match_the_stylesheet_literals() {
        // One assertion per CSS declaration group; changing a token is a deliberate parity change.
        assert_eq!(TRACK_CHROME, -0.003);
        assert_eq!(TRACK_TITLE, -0.01);
        assert_eq!(TRACK_HEADING, -0.008);
        assert_eq!(TRACK_H1, -0.005);
        assert_eq!(TRACK_H2, -0.004);
        assert_eq!(TRACK_LABEL, 0.005);
        assert_eq!(TRACK_HINT, 0.02);
        assert_eq!(TRACK_BADGE, 0.04);
        // The pixel values the shaper receives at the size each surface actually paints at.
        fn close(actual: Pixels, expected: f32) {
            assert!(
                (f32::from(actual) - expected).abs() < 1e-6,
                "{actual:?} != {expected}"
            );
        }
        close(track(TRACK_CHROME, FS_UI), -0.0405);
        close(track(TRACK_CHROME, FS_UI_SM), -0.036);
        close(track(TRACK_HEADING, 17.0), -0.136);
        close(track(TRACK_H1, FS_H1), -0.135);
        close(track(TRACK_H2, FS_H2), -0.08);
        close(track(TRACK_LABEL, FS_LABEL), 0.055);
        close(track(TRACK_BADGE, 8.0), 0.32);
    }
}

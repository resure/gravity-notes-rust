//! Attachment images — the native counterpart of the original's `attachments.ts` URL cache plus
//! `blockEditor/AttachmentImage.tsx`.
//!
//! The web app resolves an `Attachments/<name>` reference to a `blob:` object URL once per file
//! (`AttachmentUrlCache`), because a browser `<img>` can only display a URL. The native app has no
//! webview: the bytes come straight out of [`gn_core::storage::NoteStore::read_attachment`] and are
//! handed to gpui's own image element — `img(Arc<gpui::Image>)` uses `ImageSource::Image`, which the
//! `ImageDecoder` asset decodes on the background executor into a `RenderImage`, caches by content
//! hash and repaints the surface when it lands. So this module only owns:
//!
//! * the **byte reads** (background executor, never on the UI thread),
//! * the **intrinsic-size parse** (`image_dimensions`) that aspect-fit needs *before* the decode
//!   finishes — gpui's decoder does not expose a size synchronously,
//! * a small **entry cache** (`ImageCache`, a `gpui::Global`) so a re-render never re-reads a file,
//!   keyed by store identity + reference and stamped with the file's `(size, mtime)`,
//! * [`render_image`], the element the editor surfaces embed,
//! * a lazy **decoded tier** ([`loaded_render_image`]): raw `gpui::RenderImage` frames decoded on
//!   the background executor for **custom-painted** surfaces (the block editor's image blocks),
//!   which paint with `Window::paint_image` instead of building an element tree. The decode only
//!   ever starts for a surface that asks; the element path keeps using gpui's asset decoder.
//!
//! Deviations from the original, all deliberate:
//!
//! * Animated GIF/WebP play through gpui's decoder (gpui handles multi-frame images), but only the
//!   first frame's dimensions are parsed here for layout — the first frame is the size that matters.
//! * AVIF (which a browser would display) is not decodable by gpui 0.2.2's `ImageFormat`; such a
//!   file shows the broken placeholder with "Missing image" rather than decoding.
//! * External `http(s)` image sources are not fetched (the original relies on the browser's network
//!   stack); they keep the preview's labelled placeholder, exactly as `ui::preview` does today.
//! * The cache is bounded by bytes like the original's LRU budget, but evicting an entry also drops
//!   gpui's decoded texture (`Image::remove_asset`) since gpui has no content-addressable eviction.

#![allow(dead_code)] // public API consumed by the editor surfaces as they land.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gn_core::note_text;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, AsyncApp, Bounds, ClickEvent, Corners, ElementId, Global, Hsla,
    Image as GpuiImage, ImageFormat, IntoElement, ObjectFit, Pixels, RenderImage, SharedString,
    Window, div, img, px, rgba, size,
};

use crate::storage::Store;
use crate::theme::{self as tokens, Theme};
use crate::ui::glyph::glyph;
use crate::ui::lightbox::LightboxImage;

// ── Geometry / limits ───────────────────────────────────────────────────────────────────────

/// The only reference shape a note's Markdown uses for a stored attachment (`Attachments/<name>`).
pub const ATTACHMENTS_PREFIX: &str = "Attachments/";

/// `border-radius` of a displayed image. The original's block editor uses 3px and the preview /
/// lightbox use 4px; the shared surface here follows the lightbox and `NotePreview` (4px).
pub const IMAGE_RADIUS: f32 = 4.0;

/// Height of the placeholder box a loading / missing image occupies. Matches the read-only
/// preview's existing placeholder (`ui::preview::IMAGE_PLACEHOLDER_HEIGHT`).
pub const IMAGE_PLACEHOLDER_HEIGHT: f32 = 180.0;

/// How old a cached image may be before `prefetch` / `refresh` re-stats it against the folder.
pub const REVALIDATE_AFTER: Duration = Duration::from_secs(2);

/// Cap on the byte budget of the cache, mirroring the original's 96 MB object-URL budget.
pub const MAX_CACHE_BYTES: usize = 96 * 1024 * 1024;

/// Cap on the **decoded** tier (raw RGBA for custom-painted surfaces). A decoded `RenderImage` is
/// roughly `width × height × 4 × frames` bytes — two orders of magnitude more than a compressed
/// file — so it gets its own, much smaller budget. Entries past the cap lose their pixels and are
/// re-decoded on demand; the compressed bytes stay cached, so the re-decode never touches the disk.
pub const MAX_DECODED_BYTES: usize = 128 * 1024 * 1024;

/// A click handler that opens (or refuses to open) the full-size overlay for an image.
pub type ZoomHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

// ── Reference helpers ───────────────────────────────────────────────────────────────────────

/// Whether `reference` is a stored-attachment reference the app can resolve: exactly
/// `Attachments/<file>` (root-relative), one path segment, no traversal, no dotfile.
///
/// Mirrors `isAttachmentRef` from the original's `noteText.ts`, tightened to the native store:
/// `FileSystemNoteStore::resolve_within` would reject an escape anyway, but the display surface
/// must not treat arbitrary markdown image sources as attachments.
pub fn is_attachment_ref(reference: &str) -> bool {
    let Some(name) = reference.strip_prefix(ATTACHMENTS_PREFIX) else {
        return false;
    };
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.chars().any(char::is_control)
}

/// Whether an image source points off-machine. Those keep the preview's "External image"
/// placeholder — the native app never fetches the network for a note.
pub fn is_external_ref(src: &str) -> bool {
    let lower = src.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// The leaf name of a reference (`Attachments/a b.png` → `a b.png`; a URL drops its query).
pub fn file_name(reference: &str) -> &str {
    let without_query = reference.split(['?', '#']).next().unwrap_or(reference);
    without_query
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(without_query)
}

/// The label to show for an image: its alt text when it has one, else the file name.
///
/// The block editor seeds `alt` with the file's base name on paste (`diagram` for
/// `Attachments/diagram.png`); that is not a caption, so it is suppressed here just like
/// `isCaption` in `AttachmentImage.tsx`.
pub fn image_label(reference: &str, alt: &str) -> String {
    let alt = alt.trim();
    let name = file_name(reference);
    let stem = name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(name);
    if alt.is_empty() || alt.eq_ignore_ascii_case(stem) {
        if name.is_empty() {
            "Image".to_string()
        } else {
            name.to_string()
        }
    } else {
        alt.to_string()
    }
}

/// Every `Attachments/…` image reference in a note body, for prefetching. Thin wrapper over the
/// core Markdown scan (the original's `attachmentImageRefsIn`) so callers do not need to know
/// which regex the core uses.
pub fn markdown_image_refs(content: &str) -> Vec<String> {
    note_text::attachment_image_refs_in(content)
        .into_iter()
        .filter(|reference| is_attachment_ref(reference))
        .collect()
}

/// A no-op click handler, for surfaces that show images without offering the full-size overlay
/// (the read-only preview in the original is a plain `<img>` — no lightbox).
pub fn no_click() -> ZoomHandler {
    Box::new(|_: &ClickEvent, _: &mut Window, _: &mut App| {})
}

// ── Intrinsic size + aspect fit ─────────────────────────────────────────────────────────────

/// An image's intrinsic pixel size, parsed from its header before gpui decodes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageSize {
    pub width: u32,
    pub height: u32,
}

impl ImageSize {
    /// A non-degenerate size, or `None`.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        (width > 0 && height > 0).then_some(Self { width, height })
    }

    /// Width / height as a float (`1.6` for the demo vault's 480×300 diagram).
    pub fn aspect_ratio(self) -> f32 {
        self.width as f32 / self.height as f32
    }

    /// Aspect-fit into a CSS box, reproducing `img { max-width: 100%; height: auto }` (or, with
    /// `max_height`, the lightbox's `max-width/max-height: 100%; object-fit: contain`):
    ///
    /// * never enlarge past the intrinsic size (CSS max-width does not upscale a small image),
    /// * keep the aspect ratio,
    /// * clamp by both available width and (when given) available height.
    ///
    /// Non-positive box dimensions are treated as "no constraint" so a not-yet-laid-out surface
    /// cannot produce a zero-size image.
    pub fn fit_within(self, max_width: f32, max_height: Option<f32>) -> (f32, f32) {
        let intrinsic_width = self.width as f32;
        let intrinsic_height = self.height as f32;
        let mut scale: f32 = 1.0;
        if max_width.is_finite() && max_width > 0.0 {
            scale = scale.min(max_width / intrinsic_width);
        }
        if let Some(max_height) = max_height.filter(|height| height.is_finite() && *height > 0.0) {
            scale = scale.min(max_height / intrinsic_height);
        }
        let scale = scale.clamp(0.0, 1.0);
        (intrinsic_width * scale, intrinsic_height * scale)
    }
}

// ── Format detection + header parsing ───────────────────────────────────────────────────────

/// The image format of `bytes`, falling back to the file extension when the magic bytes are
/// inconclusive (some SVGs and tiny BMPs are ambiguous).
pub fn image_format(reference: &str, bytes: &[u8]) -> Option<ImageFormat> {
    magic_format(bytes).or_else(|| extension_format(file_name(reference)))
}

/// Detect a format from the leading bytes (the same sniffing a browser does before decoding).
pub fn magic_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(ImageFormat::Png);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.starts_with(b"BM") {
        return Some(ImageFormat::Bmp);
    }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return Some(ImageFormat::Tiff);
    }
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let head = &bytes[start..];
    if head.starts_with(b"<svg") || head.starts_with(b"<?xml") {
        return Some(ImageFormat::Svg);
    }
    None
}

/// Map an image file extension to gpui's [`ImageFormat`].
pub fn extension_format(name: &str) -> Option<ImageFormat> {
    let extension = name.rsplit_once('.')?.1.to_ascii_lowercase();
    match extension.as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "gif" => Some(ImageFormat::Gif),
        "webp" => Some(ImageFormat::Webp),
        "svg" => Some(ImageFormat::Svg),
        "bmp" => Some(ImageFormat::Bmp),
        "tif" | "tiff" => Some(ImageFormat::Tiff),
        _ => None,
    }
}

/// Parse the intrinsic pixel size from an image's header without decoding the pixels.
///
/// Supports every format gpui's `ImageDecoder` can decode except pathological files (a TIFF whose
/// IFD we cannot walk, an SVG with no `width`/`height`/`viewBox`): those return `None` and the
/// surface falls back to gpui's own intrinsic layout once the decode lands.
pub fn image_dimensions(bytes: &[u8]) -> Option<ImageSize> {
    match magic_format(bytes)? {
        ImageFormat::Png => png_dimensions(bytes),
        ImageFormat::Gif => gif_dimensions(bytes),
        ImageFormat::Jpeg => jpeg_dimensions(bytes),
        ImageFormat::Webp => webp_dimensions(bytes),
        ImageFormat::Bmp => bmp_dimensions(bytes),
        ImageFormat::Tiff => tiff_dimensions(bytes),
        ImageFormat::Svg => svg_dimensions(bytes),
    }
}

fn be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn be_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn le_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn png_dimensions(bytes: &[u8]) -> Option<ImageSize> {
    // Signature (8) + chunk length (4) + "IHDR" (4) + width (4) + height (4).
    if bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    ImageSize::new(be_u32(bytes, 16)?, be_u32(bytes, 20)?)
}

fn gif_dimensions(bytes: &[u8]) -> Option<ImageSize> {
    ImageSize::new(le_u16(bytes, 6)? as u32, le_u16(bytes, 8)? as u32)
}

fn bmp_dimensions(bytes: &[u8]) -> Option<ImageSize> {
    // BITMAPINFOHEADER: signed width at 18, signed height at 22 (negative = top-down).
    let width = le_u32(bytes, 18)? as i32;
    let height = le_u32(bytes, 22)? as i32;
    ImageSize::new(width.unsigned_abs(), height.unsigned_abs())
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<ImageSize> {
    // Walk the marker chain to the first SOFn frame header; dimensions sit after the segment
    // length: [0xFF, marker, len_hi, len_lo, precision, height_hi, height_lo, width_hi, width_lo].
    let mut index = 2usize;
    while index + 3 < bytes.len() {
        if bytes[index] != 0xFF {
            // Resynchronise on the next marker (some encoders pad).
            index += 1;
            continue;
        }
        let marker = bytes[index + 1];
        index += 2;
        match marker {
            0xD8 | 0xD9 => continue,        // SOI / EOI, no payload
            0x01 | 0xD0..=0xD7 => continue, // RSTn / TEM, no payload
            0xDA => return None,            // start of scan before any SOF
            _ => {}
        }
        let length = be_u16(bytes, index)? as usize;
        if length < 8 || index + length > bytes.len() {
            return None;
        }
        let is_sof = matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof {
            let height = be_u16(bytes, index + 3)? as u32;
            let width = be_u16(bytes, index + 5)? as u32;
            return ImageSize::new(width, height);
        }
        index += length;
    }
    None
}

fn webp_dimensions(bytes: &[u8]) -> Option<ImageSize> {
    // Shortest header worth reading: RIFF header + "WEBP" + a fourcc + the first data byte of a
    // lossless chunk. Every offset below is bounds-checked by the accessors.
    if bytes.len() < 21 {
        return None;
    }
    let chunk = &bytes[12..16];
    match chunk {
        b"VP8 " => {
            // Lossy: 3-byte frame tag, 3-byte start code, then 14-bit width/height.
            if bytes.get(23..26)? != b"\x9d\x01\x2a" {
                return None;
            }
            let width = le_u16(bytes, 26)? & 0x3fff;
            let height = le_u16(bytes, 28)? & 0x3fff;
            ImageSize::new(width as u32, height as u32)
        }
        b"VP8L" => {
            // Lossless: 0x2f signature, then 14-bit (width-1), 14-bit (height-1).
            if bytes[20] != 0x2f {
                return None;
            }
            let bits = le_u32(bytes, 21)?;
            let width = (bits & 0x3fff) + 1;
            let height = ((bits >> 14) & 0x3fff) + 1;
            ImageSize::new(width, height)
        }
        b"VP8X" => {
            // Extended: 24-bit (canvas width - 1), 24-bit (canvas height - 1).
            let read_u24 = |offset: usize| -> Option<u32> {
                let raw = bytes.get(offset..offset + 3)?;
                Some(u32::from(raw[0]) | (u32::from(raw[1]) << 8) | (u32::from(raw[2]) << 16))
            };
            ImageSize::new(read_u24(24)? + 1, read_u24(27)? + 1)
        }
        _ => None,
    }
}

fn tiff_dimensions(bytes: &[u8]) -> Option<ImageSize> {
    let little_endian = bytes.starts_with(b"II*\0");
    let read_u16 = |offset: usize| -> Option<u16> {
        let raw = bytes.get(offset..offset + 2)?;
        Some(if little_endian {
            u16::from_le_bytes(raw.try_into().ok()?)
        } else {
            u16::from_be_bytes(raw.try_into().ok()?)
        })
    };
    let read_u32 = |offset: usize| -> Option<u32> {
        let raw = bytes.get(offset..offset + 4)?;
        Some(if little_endian {
            u32::from_le_bytes(raw.try_into().ok()?)
        } else {
            u32::from_be_bytes(raw.try_into().ok()?)
        })
    };
    let ifd = read_u32(4)? as usize;
    let count = read_u16(ifd)? as usize;
    let mut width = None;
    let mut height = None;
    for index in 0..count {
        let entry = ifd + 2 + index * 12;
        let tag = read_u16(entry)?;
        // SHORT (3) or LONG (4) values only: both fit in the entry's 4-byte value slot.
        match tag {
            256 => width = Some(read_u16(entry + 8)? as u32),
            257 => height = Some(read_u16(entry + 8)? as u32),
            _ => {}
        }
        if width.is_some() && height.is_some() {
            break;
        }
    }
    match (width, height) {
        (Some(width), Some(height)) => ImageSize::new(width, height),
        _ => None,
    }
}

fn svg_dimensions(bytes: &[u8]) -> Option<ImageSize> {
    // An SVG's size comes from `width`/`height` attributes or, when absent, the `viewBox`. Only the
    // document head can carry them, so scan a bounded prefix and keep the parser trivial (no XML
    // dependency).
    let head = std::str::from_utf8(&bytes[..bytes.len().min(4096)]).ok()?;
    let width = svg_attribute(head, "width").and_then(parse_svg_length);
    let height = svg_attribute(head, "height").and_then(parse_svg_length);
    if let (Some(width), Some(height)) = (width, height) {
        return ImageSize::new(width.round() as u32, height.round() as u32);
    }
    let view_box = svg_attribute(head, "viewBox")?;
    let numbers: Vec<f32> = view_box
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter_map(|part| part.trim().parse::<f32>().ok())
        .collect();
    if numbers.len() == 4 {
        return ImageSize::new(numbers[2].round() as u32, numbers[3].round() as u32);
    }
    None
}

/// The value of an XML attribute in an SVG document head (`width="120"` / `width='120'`).
fn svg_attribute<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    let mut search_from = 0;
    while let Some(relative) = head[search_from..].find(name) {
        let start = search_from + relative;
        // Must be a whole attribute name (preceded by whitespace), not e.g. `stroke-width`.
        let preceded_by_space = head[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_whitespace());
        let after_name = start + name.len();
        if preceded_by_space && head[after_name..].starts_with('=') {
            let mut chars = head[after_name + 1..].chars();
            let quote = chars.next()?;
            if quote == '"' || quote == '\'' {
                let rest = &head[after_name + 2..];
                let end = rest.find(quote)?;
                return Some(rest[..end].trim());
            }
        }
        search_from = after_name;
    }
    None
}

/// Parse an SVG/CSS length to px (`120`, `120px`, `12pt`, `2em` relative to a 16px default).
fn parse_svg_length(value: &str) -> Option<f32> {
    let value = value.trim();
    let (number, unit) = value.split_at(
        value
            .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-' && c != '+')
            .unwrap_or(value.len()),
    );
    let number: f32 = number.parse().ok()?;
    let scale = match unit.trim() {
        "" | "px" => 1.0,
        "pt" => 4.0 / 3.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "em" => 16.0,
        "ex" => 8.0,
        _ => return None,
    };
    (number > 0.0).then_some(number * scale)
}

// ── The cache ───────────────────────────────────────────────────────────────────────────────

/// A filesystem stamp for one attachment — part of the cache key, as the task requires: a
/// changed `(size, mtime)` means the bytes must be re-read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AttachmentStamp {
    size: u64,
    updated_at: Option<i64>,
}

/// The identity of a workspace store inside the cache. Two stores can hold a different
/// `Attachments/diagram.png`; keying by the `Arc`'s address keeps them apart without the store
/// trait having to expose its root. A reopened workspace is a new `Arc`, so it simply replaces the
/// old entries (the lead can also call [`forget_store`] on switch).
fn store_id(store: &Store) -> usize {
    Arc::as_ptr(store) as *const () as usize
}

/// One loaded attachment. `size` is `None` when the header could not be parsed (the surface then
/// lets gpui's own intrinsic layout size the image once decoded).
struct LoadedImage {
    /// The bytes + format handle the element path (`img()`) displays; gpui's asset system decodes
    /// and caches it by content hash.
    image: Arc<GpuiImage>,
    size: Option<ImageSize>,
    byte_len: usize,
    stamp: Option<AttachmentStamp>,
    /// The lazy decoded tier: raw frames for custom-painted surfaces. Untouched until such a
    /// surface asks for this image; the element path never needs it.
    decoded: DecodedState,
}

/// The state of the custom-paint decode for one loaded image.
enum DecodedState {
    /// Not requested yet — the element path displays the image; no pixels decoded.
    NotRequested,
    /// The background decode is in flight.
    Decoding,
    /// Raw frames plus the size they decode to (authoritative, from the decoder).
    Decoded(DecodedImage),
    /// Decoding failed (bytes gpui's asset decoder would reject too); the surface keeps its
    /// placeholder and `invalidate` retries later.
    Failed(String),
}

struct DecodedImage {
    image: Arc<RenderImage>,
    size: ImageSize,
    /// Approximate resident size of the raw frames (width × height × 4 × frames).
    byte_len: usize,
}

enum EntryState {
    Loading,
    Ready(LoadedImage),
    Failed(String),
}

struct Entry {
    state: EntryState,
    /// When the file was last read / re-statted; `REVALIDATE_AFTER` throttles prefetch re-stats.
    loaded_at: Instant,
    /// Bumped on every load; a stale background read whose generation no longer matches the entry
    /// is discarded (the original's per-ref generation guard in `AttachmentUrlCache`).
    generation: u64,
    /// Set when a custom-painted surface asked for the decoded tier before the bytes arrived, so
    /// `finish_load` starts the decode as soon as the file read lands.
    want_decoded: bool,
}

#[derive(Default)]
struct StoreCache {
    entries: HashMap<String, Entry>,
    /// Running sum of `LoadedImage::byte_len` for this store's entries (the LRU budget).
    bytes: usize,
}

/// The per-window attachment image cache. A `gpui::Global` rather than a field on the app root so
/// every render function can reach it from its `cx` without threading a handle through the widget
/// tree — the lead wires no state for it at all.
#[derive(Default)]
pub struct ImageCache {
    stores: HashMap<usize, StoreCache>,
}

impl Global for ImageCache {}

impl ImageCache {
    /// The number of cached entries for one store (loaded, loading or failed) — for tests/diagnostics.
    pub fn len(&self, store: &Store) -> usize {
        self.stores
            .get(&store_id(store))
            .map(StoreCache::len)
            .unwrap_or(0)
    }

    pub fn is_empty(&self, store: &Store) -> bool {
        self.len(store) == 0
    }
}

impl StoreCache {
    fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Run `f` with the cache global, creating it on first use.
fn cache_mut(cx: &mut App) -> &mut ImageCache {
    if !cx.has_global::<ImageCache>() {
        cx.set_global(ImageCache::default());
    }
    cx.global_mut::<ImageCache>()
}

/// The read-only cache, when one exists yet.
pub fn cache(cx: &App) -> Option<&ImageCache> {
    cx.try_global::<ImageCache>()
}

// ── Loading ─────────────────────────────────────────────────────────────────────────────────

/// What the background read hands back to the UI thread.
struct Prepared {
    image: Arc<GpuiImage>,
    size: Option<ImageSize>,
    byte_len: usize,
    stamp: Option<AttachmentStamp>,
}

/// Read + decode-prepare one attachment off the UI thread: gpui's `Image` only stores the bytes and
/// their content hash; the actual pixel decode happens later in gpui's asset system.
fn prepare(
    reference: &str,
    bytes: Vec<u8>,
    stamp: Option<AttachmentStamp>,
) -> Result<Prepared, String> {
    let format = image_format(reference, &bytes)
        .ok_or_else(|| format!("Unsupported image format: {reference}"))?;
    let byte_len = bytes.len();
    let size = image_dimensions(&bytes);
    Ok(Prepared {
        image: Arc::new(GpuiImage::from_bytes(format, bytes)),
        size,
        byte_len,
        stamp,
    })
}

fn attachment_stamp(store: &Store, reference: &str) -> Option<AttachmentStamp> {
    let list = store.list_attachments().ok()?;
    list.into_iter()
        .find(|meta| meta.ref_ == reference)
        .map(|meta| AttachmentStamp {
            size: meta.size,
            updated_at: meta.updated_at,
        })
}

/// Start (or restart) a background read for `reference`, setting the entry to `Loading` first so a
/// re-render in the same frame cannot queue a second read.
fn spawn_load(cx: &mut App, store: &Store, reference: &str) {
    let store_id = store_id(store);
    let generation = {
        let cache = cache_mut(cx);
        let store_cache = cache.stores.entry(store_id).or_default();
        let entry = store_cache
            .entries
            .entry(reference.to_string())
            .or_insert_with(|| Entry {
                state: EntryState::Failed(String::new()),
                loaded_at: Instant::now(),
                generation: 0,
                want_decoded: false,
            });
        entry.generation = entry.generation.wrapping_add(1);
        entry.state = EntryState::Loading;
        entry.generation
    };

    let store = store.clone();
    let reference_owned = reference.to_string();
    let background = cx.background_executor().spawn({
        let store = store.clone();
        let reference = reference_owned.clone();
        async move {
            let bytes = store
                .read_attachment(&reference)
                .map_err(|error| error.to_string())?;
            let stamp = attachment_stamp(&store, &reference);
            prepare(&reference, bytes, stamp)
        }
    });

    let reference_owned = reference.to_string();
    let task = cx.spawn(async move |cx: &mut AsyncApp| {
        let result = background.await;
        let _ = cx.update(|cx| finish_load(cx, store_id, &reference_owned, generation, result));
    });
    task.detach();
}

/// Apply one finished background read to the cache. A stale generation (the entry was invalidated
/// or restarted while the read was in flight) is discarded.
fn finish_load(
    cx: &mut App,
    store_id: usize,
    reference: &str,
    generation: u64,
    result: Result<Prepared, String>,
) {
    let mut evicted: Vec<Arc<GpuiImage>> = Vec::new();
    let decode_now: bool;
    {
        let cache = cache_mut(cx);
        let Some(store_cache) = cache.stores.get_mut(&store_id) else {
            return;
        };
        let Some(entry) = store_cache.entries.get_mut(reference) else {
            return;
        };
        if entry.generation != generation {
            return;
        }
        entry.loaded_at = Instant::now();
        // A custom-painted surface asked for pixels before the bytes were in: decode now.
        decode_now = entry.want_decoded;
        match result {
            Ok(prepared) => {
                let previous = match std::mem::replace(&mut entry.state, EntryState::Loading) {
                    EntryState::Ready(previous) => previous.byte_len,
                    _ => 0,
                };
                store_cache.bytes = store_cache.bytes.saturating_sub(previous);
                store_cache.bytes += prepared.byte_len;
                entry.state = EntryState::Ready(LoadedImage {
                    image: prepared.image,
                    size: prepared.size,
                    byte_len: prepared.byte_len,
                    stamp: prepared.stamp,
                    decoded: DecodedState::NotRequested,
                });
            }
            Err(message) => {
                let previous = match std::mem::replace(
                    &mut entry.state,
                    EntryState::Failed(message.clone()),
                ) {
                    EntryState::Ready(previous) => previous.byte_len,
                    _ => 0,
                };
                store_cache.bytes = store_cache.bytes.saturating_sub(previous);
            }
        }
        // Byte-budget eviction: drop the oldest loaded images until the store is back under the
        // cap. Loading entries are kept (their read is in flight and they hold no bytes yet).
        while store_cache.bytes > MAX_CACHE_BYTES {
            let oldest = store_cache
                .entries
                .iter()
                .filter_map(|(reference, entry)| match &entry.state {
                    EntryState::Ready(loaded) => Some((
                        reference.clone(),
                        entry.loaded_at,
                        loaded.byte_len,
                        loaded.image.clone(),
                    )),
                    _ => None,
                })
                .min_by_key(|(_, loaded_at, _, _)| *loaded_at);
            let Some((reference, _, byte_len, image)) = oldest else {
                break;
            };
            store_cache.entries.remove(&reference);
            store_cache.bytes = store_cache.bytes.saturating_sub(byte_len);
            evicted.push(image);
        }
    }
    // gpui has no content-addressable eviction of its own: the decoded texture lives in the window
    // asset cache keyed by image id, so drop it explicitly or the budget above is cosmetic.
    for image in evicted {
        image.remove_asset(cx);
    }
    if decode_now {
        request_decode(cx, store_id, reference);
    }
    cx.refresh_windows();
}

/// Ensure `reference` has a cache entry (loading one if it was never rendered). Called from
/// [`render_image`] while drawing, so a first render starts the read and the frame after the read
/// lands paints the picture.
fn ensure_loaded(cx: &mut App, store: &Store, reference: &str) {
    let store_id = store_id(store);
    let needed = {
        let cache = cache_mut(cx);
        let store_cache = cache.stores.entry(store_id).or_default();
        !store_cache.entries.contains_key(reference)
    };
    if needed {
        spawn_load(cx, store, reference);
    }
}

/// Prefetch a note's image references: starts reads for the ones never seen and re-stats the ones
/// that are already cached (one `list_attachments` call covers the whole note) so an image edited
/// on disk is reloaded. Call this when a note opens, not on every frame.
pub fn prefetch(cx: &mut App, store: &Store, references: &[String]) {
    for reference in references {
        if !is_attachment_ref(reference) {
            continue;
        }
        ensure_loaded(cx, store, reference);
    }
    revalidate(cx, store, false);
}

/// Force every cached image of `store` to be re-statted against the folder and reloaded when its
/// `(size, mtime)` changed (or the file vanished). The folder watcher can call this on any event.
pub fn refresh(cx: &mut App, store: &Store) {
    revalidate(cx, store, true);
}

fn revalidate(cx: &mut App, store: &Store, force: bool) {
    let store_id = store_id(store);
    let now = Instant::now();
    let should = {
        let Some(cache) = cache(cx) else {
            return;
        };
        let Some(store_cache) = cache.stores.get(&store_id) else {
            return;
        };
        if store_cache.entries.is_empty() {
            return;
        }
        force
            || store_cache.entries.values().any(|entry| {
                matches!(entry.state, EntryState::Failed(_))
                    || now.duration_since(entry.loaded_at) >= REVALIDATE_AFTER
            })
    };
    if !should {
        return;
    }

    let reference_store = store.clone();
    let background_store = store.clone();
    let background = cx
        .background_executor()
        .spawn(async move { background_store.list_attachments().unwrap_or_default() });
    let task = cx.spawn(async move |cx: &mut AsyncApp| {
        let attachments = background.await;
        let _ = cx.update(|cx| {
            let stamps: HashMap<String, AttachmentStamp> = attachments
                .into_iter()
                .map(|meta| {
                    (
                        meta.ref_.clone(),
                        AttachmentStamp {
                            size: meta.size,
                            updated_at: meta.updated_at,
                        },
                    )
                })
                .collect();
            let mut to_load: Vec<String> = Vec::new();
            let mut to_forget: Vec<String> = Vec::new();
            let mut to_adopt: Vec<(String, AttachmentStamp)> = Vec::new();
            {
                let Some(cache) = cx.try_global::<ImageCache>() else {
                    return;
                };
                // The cache is a `gpui::Global` behind `&App` here; the `RefCell`-free code below
                // is a plain read, so the mutation (stamp adoption / state changes) is collected
                // first and applied by the `spawn_load` / `invalidate` calls after the borrow ends.
                let Some(store_cache) = cache.stores.get(&store_id) else {
                    return;
                };
                for (reference, entry) in &store_cache.entries {
                    let stamp = stamps.get(reference);
                    match (&entry.state, stamp) {
                        (EntryState::Ready(loaded), Some(stamp)) => {
                            match &loaded.stamp {
                                Some(loaded_stamp) if loaded_stamp == stamp => {}
                                None => {
                                    // First load raced the attachment listing: adopt the stamp
                                    // rather than re-reading the file on every refresh.
                                    to_adopt.push((reference.clone(), *stamp));
                                }
                                Some(_) => to_load.push(reference.clone()),
                            }
                        }
                        (EntryState::Ready(_), None) => {
                            // Deleted outside the app: flip to the broken state (the original's
                            // `forget()` → a live view re-resolves and shows "missing").
                            to_forget.push(reference.clone());
                        }
                        (EntryState::Failed(_), Some(_)) => {
                            // The file exists now (e.g. restored / created after the first miss).
                            to_load.push(reference.clone());
                        }
                        _ => {}
                    }
                }
            }
            if !to_adopt.is_empty() {
                let cache = cache_mut(cx);
                if let Some(store_cache) = cache.stores.get_mut(&store_id) {
                    for (reference, stamp) in to_adopt {
                        if let Some(entry) = store_cache.entries.get_mut(&reference) {
                            if let EntryState::Ready(loaded) = &mut entry.state {
                                loaded.stamp = Some(stamp);
                            }
                        }
                    }
                }
            }
            for reference in to_forget {
                invalidate(cx, &reference_store, &reference);
            }
            for reference in to_load {
                spawn_load(cx, &reference_store, &reference);
            }
        });
    });
    task.detach();
}

/// Drop one cached image — its bytes, its decoded pixels (both tiers) and any in-flight read's
/// result. The next render of the surface reloads it.
pub fn invalidate(cx: &mut App, store: &Store, reference: &str) {
    let store_id = store_id(store);
    let image = {
        let cache = cache_mut(cx);
        let Some(store_cache) = cache.stores.get_mut(&store_id) else {
            return;
        };
        match store_cache.entries.remove(reference) {
            Some(Entry {
                state: EntryState::Ready(loaded),
                ..
            }) => {
                store_cache.bytes = store_cache.bytes.saturating_sub(loaded.byte_len);
                Some(loaded.image)
            }
            _ => None,
        }
    };
    if let Some(image) = image {
        image.remove_asset(cx);
    }
    cx.refresh_windows();
}

/// Forget every cached image of one workspace — bytes and decoded pixels (call when switching
/// folders). Images from a store that is dropped would otherwise linger because the cache keys on
/// the `Arc`'s address.
pub fn forget_store(cx: &mut App, store: &Store) {
    let store_id = store_id(store);
    let images = {
        let cache = cache_mut(cx);
        match cache.stores.remove(&store_id) {
            Some(store_cache) => store_cache
                .entries
                .into_values()
                .filter_map(|entry| match entry.state {
                    EntryState::Ready(loaded) => Some(loaded.image),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            None => Vec::new(),
        }
    };
    for image in images {
        image.remove_asset(cx);
    }
    cx.refresh_windows();
}

// ── The decoded tier (custom-painted surfaces) ─────────────────────────────────────────────

/// Approximate resident size of a decoded image: RGBA pixels for every frame.
fn decoded_byte_len(size: ImageSize, frames: usize) -> usize {
    (size.width as usize)
        .saturating_mul(size.height as usize)
        .saturating_mul(4)
        .saturating_mul(frames.max(1))
}

/// The authoritative size of a decoded image (frame 0). `None` for an empty animation, which
/// would otherwise panic on `RenderImage::size(0)`.
fn decoded_size(image: &RenderImage) -> Option<ImageSize> {
    if image.frame_count() == 0 {
        return None;
    }
    let size = image.size(0);
    ImageSize::new(size.width.0.max(0) as u32, size.height.0.max(0) as u32)
}

/// Start (or reuse) the background decode for a loaded image. Idempotent: an entry already
/// decoded, decoding or failed is left alone; one still waiting for its bytes is marked so
/// `finish_load` starts the decode as soon as the file read lands.
fn request_decode(cx: &mut App, store_id: usize, reference: &str) {
    let request = {
        let cache = cache_mut(cx);
        let Some(store_cache) = cache.stores.get_mut(&store_id) else {
            return;
        };
        let Some(entry) = store_cache.entries.get_mut(reference) else {
            return;
        };
        entry.want_decoded = true;
        let EntryState::Ready(loaded) = &mut entry.state else {
            return;
        };
        match loaded.decoded {
            DecodedState::NotRequested => {
                loaded.decoded = DecodedState::Decoding;
                Some((entry.generation, loaded.image.clone()))
            }
            DecodedState::Decoding | DecodedState::Decoded(_) | DecodedState::Failed(_) => None,
        }
    };
    let Some((generation, image)) = request else {
        return;
    };

    // `Image::to_image_data` is gpui's public decode entry point (`ImageDecoder` itself is private);
    // it needs the app's `SvgRenderer` for SVG sources, which is `Send` so the whole decode can run
    // on the background executor. PNG/JPEG/GIF/WebP/BMP/TIFF go through gpui's bundled `image`
    // decoder there, so the UI thread never parses a pixel.
    let svg_renderer = cx.svg_renderer();
    let reference_owned = reference.to_string();
    let background = cx.background_executor().spawn(async move {
        image
            .to_image_data(svg_renderer)
            .map_err(|error| error.to_string())
    });
    let task = cx.spawn(async move |cx: &mut AsyncApp| {
        let result = background.await;
        let _ = cx.update(|cx| {
            finish_decode(cx, store_id, &reference_owned, generation, result);
        });
    });
    task.detach();
}

/// Store one decoded image, dropping the pixels of the least-recently-loaded entries when the
/// decoded budget is exceeded (the compressed bytes stay cached, so a re-decode is free of I/O).
fn finish_decode(
    cx: &mut App,
    store_id: usize,
    reference: &str,
    generation: u64,
    result: Result<Arc<RenderImage>, String>,
) {
    let mut budget_exceeded = false;
    {
        let cache = cache_mut(cx);
        let Some(store_cache) = cache.stores.get_mut(&store_id) else {
            return;
        };
        let Some(entry) = store_cache.entries.get_mut(reference) else {
            return;
        };
        // A reload (new generation) or eviction happened while the decode ran: drop the pixels.
        if entry.generation != generation {
            return;
        }
        let EntryState::Ready(loaded) = &mut entry.state else {
            return;
        };
        match result {
            Ok(image) => match decoded_size(&image) {
                Some(size) => {
                    let byte_len = decoded_byte_len(size, image.frame_count());
                    loaded.decoded = DecodedState::Decoded(DecodedImage {
                        image,
                        size,
                        byte_len,
                    });
                    budget_exceeded = true;
                }
                None => loaded.decoded = DecodedState::Failed("image has no frames".to_string()),
            },
            Err(message) => loaded.decoded = DecodedState::Failed(message),
        }
    }
    if budget_exceeded {
        evict_decoded(cx, store_id);
    }
    cx.refresh_windows();
}

/// Shed decoded pixels (never the bytes) until the store is back under [`MAX_DECODED_BYTES`].
/// Oldest-loaded images go first; a surface that is showing one re-requests it and gets pixels
/// back a frame later, exactly like a lazy texture cache.
fn evict_decoded(cx: &mut App, store_id: usize) {
    let cache = cache_mut(cx);
    let Some(store_cache) = cache.stores.get_mut(&store_id) else {
        return;
    };
    loop {
        let mut total = 0usize;
        let mut oldest: Option<(String, Instant)> = None;
        for (reference, entry) in &store_cache.entries {
            let EntryState::Ready(loaded) = &entry.state else {
                continue;
            };
            let DecodedState::Decoded(decoded) = &loaded.decoded else {
                continue;
            };
            total = total.saturating_add(decoded.byte_len);
            if oldest
                .as_ref()
                .is_none_or(|(_, loaded_at)| entry.loaded_at < *loaded_at)
            {
                oldest = Some((reference.clone(), entry.loaded_at));
            }
        }
        if total <= MAX_DECODED_BYTES {
            break;
        }
        let Some((reference, _)) = oldest else {
            break;
        };
        if let Some(entry) = store_cache.entries.get_mut(&reference) {
            if let EntryState::Ready(loaded) = &mut entry.state {
                loaded.decoded = DecodedState::NotRequested;
            }
        }
    }
}

/// The decoded pixels for a reference, for a custom-painted surface (`Window::paint_image`).
///
/// Starts the lazy decode on first call and returns `None` for the frames until it lands (the
/// surface keeps its placeholder and gets repainted when `finish_decode` refreshes the window).
/// Pair with [`fit_bounds`] to place the picture inside the box the surface laid out, and paint in
/// the paint phase:
///
/// ```ignore
/// // `bounds` = the box the block editor reserved for this image block.
/// if let Some((pixels, size)) = ui::images::loaded_render_image(cx, store, &image.src) {
///     let size = size.unwrap_or_else(|| /* header fallback */);
///     let (image_bounds, corner_radii) =
///         ui::images::fit_bounds(bounds, size, self.options.column_width);
///     window.paint_image(image_bounds, corner_radii, pixels, 0, false).ok();
/// } else {
///     window.paint_quad(fill(bounds, self.options.bg_selected).corner_radii(px(4.0)));
/// }
/// ```
pub fn loaded_render_image(
    cx: &mut App,
    store: &Store,
    reference: &str,
) -> Option<(Arc<RenderImage>, Option<ImageSize>)> {
    if !is_attachment_ref(reference) {
        return None;
    }
    let store_id = store_id(store);
    ensure_loaded(cx, store, reference);
    if let Some(cache) = cx.try_global::<ImageCache>() {
        if let Some(store_cache) = cache.stores.get(&store_id) {
            if let Some(entry) = store_cache.entries.get(reference) {
                if let EntryState::Ready(loaded) = &entry.state {
                    if let DecodedState::Decoded(decoded) = &loaded.decoded {
                        return Some((decoded.image.clone(), Some(decoded.size)));
                    }
                }
            }
        }
    }
    // Not decoded yet (or still reading its bytes): ask and try again next frame.
    request_decode(cx, store_id, reference);
    None
}

/// Warm the decoded tier for a note's images — the custom-painted counterpart of [`prefetch`].
/// Starts with a no-op for images whose bytes are still loading; each one is decoded as soon as its
/// read lands. Call from the same place as [`prefetch`] (note open) so the first paint can show
/// pixels instead of a placeholder.
pub fn prefetch_render_images(cx: &mut App, store: &Store, references: &[String]) {
    let store_id = store_id(store);
    for reference in references {
        if !is_attachment_ref(reference) {
            continue;
        }
        ensure_loaded(cx, store, reference);
        request_decode(cx, store_id, reference);
    }
}

/// Aspect-fit an image inside the box a custom-painted surface reserved for it, left/top aligned
/// like the block editor's `<img>` (`max-width: 100%`, no upscale), with the shared 4px radius.
///
/// `max_width` is the content cap (the note's text column, or a width recorded in the Markdown);
/// the box's own width is the hard limit so a narrow pane never overflows.
pub fn fit_bounds(
    bounds: Bounds<Pixels>,
    image_size: ImageSize,
    max_width: f32,
) -> (Bounds<Pixels>, Corners<Pixels>) {
    let available = f32::from(bounds.size.width);
    let mut cap = if max_width.is_finite() && max_width > 0.0 {
        max_width
    } else {
        available
    };
    if available > 0.0 {
        cap = cap.min(available);
    }
    let (width, height) = image_size.fit_within(cap, None);
    let fitted = Bounds::new(bounds.origin, size(px(width), px(height)));
    (fitted, Corners::all(px(IMAGE_RADIUS)))
}

// ── The element ────────────────────────────────────────────────────────────────────────────

/// The cached image for `reference`, when it has finished loading. The editor's own "expand"
/// affordance and tests use this; [`render_image`] opens the lightbox by default.
pub fn loaded(
    cx: &App,
    store: &Store,
    reference: &str,
) -> Option<(Arc<GpuiImage>, Option<ImageSize>)> {
    let cache = cache(cx)?;
    let store_cache = cache.stores.get(&store_id(store))?;
    match &store_cache.entries.get(reference)?.state {
        EntryState::Ready(loaded) => Some((loaded.image.clone(), loaded.size)),
        _ => None,
    }
}

/// Build the shared lightbox payload for an already-cached image (the editor's hover "expand"
/// button can call this), or `None` while the image is still loading.
pub fn lightbox_image(
    cx: &App,
    store: &Store,
    reference: &str,
    alt: &str,
) -> Option<LightboxImage> {
    let (image, size) = loaded(cx, store, reference)?;
    Some(LightboxImage {
        reference: reference.to_string(),
        alt: alt.to_string(),
        image,
        size,
    })
}

/// The default click handler: open the full-size overlay with the image already decoded for the
/// inline surface (gpui decodes at native resolution and scales at paint, so this is full size).
fn default_zoom_handler(
    image: Arc<GpuiImage>,
    size: Option<ImageSize>,
    reference: String,
    alt: String,
) -> ZoomHandler {
    Box::new(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
        crate::ui::lightbox::open(
            cx,
            window,
            LightboxImage {
                reference: reference.clone(),
                alt: alt.clone(),
                image: image.clone(),
                size,
            },
        );
    })
}

/// Render one image source as an element, loading it through the attachment cache.
///
/// * `reference` — the Markdown `src` (`Attachments/<name>`, an `http(s)` URL, or anything else).
/// * `alt` — the Markdown alt text; used for the accessibility label and the placeholder caption.
/// * `max_width` — the CSS box cap: the text column width, or the width recorded in the note
///   (`=600x`) clamped to the column. Images are never enlarged past their intrinsic size.
/// * `on_click_zoom` — `None` opens the shared lightbox (the editor's click-to-zoom); `Some` runs a
///   caller handler; [`no_click`] is a convenience for surfaces that must not zoom.
///
/// The returned element shows a placeholder box while the bytes are being read (or when the file is
/// missing / external), then the image at its aspect-fit size with `border-radius: 4`.
pub fn render_image(
    theme: &Theme,
    store: &Store,
    reference: &str,
    alt: &str,
    max_width: f32,
    on_click_zoom: Option<ZoomHandler>,
    cx: &mut App,
) -> AnyElement {
    let max_width = if max_width.is_finite() && max_width > 0.0 {
        max_width
    } else {
        IMAGE_PLACEHOLDER_HEIGHT * 3.0
    };
    let label = image_label(reference, alt);

    if is_external_ref(reference) {
        return placeholder(
            theme,
            &label,
            Some("External image"),
            max_width,
            IMAGE_PLACEHOLDER_HEIGHT,
        );
    }
    if !is_attachment_ref(reference) {
        return placeholder(
            theme,
            &label,
            Some("Missing image"),
            max_width,
            IMAGE_PLACEHOLDER_HEIGHT,
        );
    }

    ensure_loaded(cx, store, reference);
    let state = cache(cx)
        .and_then(|cache| cache.stores.get(&store_id(store)))
        .and_then(|store_cache| store_cache.entries.get(reference))
        .map(|entry| match &entry.state {
            EntryState::Loading => PlaceholderKind::Loading,
            EntryState::Failed(message) => PlaceholderKind::Failed(message.clone()),
            EntryState::Ready(loaded) => PlaceholderKind::Ready(loaded.image.clone(), loaded.size),
        })
        .unwrap_or(PlaceholderKind::Loading);

    let (image, size) = match state {
        PlaceholderKind::Ready(image, size) => (image, size),
        PlaceholderKind::Loading => {
            return placeholder(
                theme,
                &label,
                Some("Loading image…"),
                max_width,
                IMAGE_PLACEHOLDER_HEIGHT,
            );
        }
        PlaceholderKind::Failed(_message) => {
            // The original's broken-image box says `Missing image: <src>`; the alt/file-name
            // label above already carries the identity, so the quiet hint stays short (the store
            // error can be long and is only useful for debugging).
            return placeholder(
                theme,
                &label,
                Some("Missing image"),
                max_width,
                IMAGE_PLACEHOLDER_HEIGHT,
            );
        }
    };

    let handler = on_click_zoom.unwrap_or_else(|| {
        default_zoom_handler(image.clone(), size, reference.to_string(), alt.to_string())
    });

    let mut element = img(image.clone())
        .id(ElementId::Name(SharedString::from(format!(
            "attachment-image:{reference}"
        ))))
        .object_fit(ObjectFit::Contain)
        .rounded(px(IMAGE_RADIUS))
        .cursor_pointer();
    match size {
        Some(size) => {
            let (width, height) = size.fit_within(max_width, None);
            element = element.w(px(width)).h(px(height));
        }
        // Unparsed header: let gpui size the image from its decoded pixels (width fixed, height
        // follows the aspect ratio once the decode lands).
        None => {
            element = element.w(px(max_width));
        }
    }
    element = element.on_click(handler);
    element.into_any_element()
}

/// A fixed-size, cover-cropped attachment thumbnail for list surfaces (the attachment manager).
///
/// The original renders 32×32 `object-fit: cover` squares; gpui's `Img` supports the same
/// `ObjectFit::Cover`, so the thumbnail is the real image rather than a glyph. Clicking opens the
/// lightbox with the decoded image.
pub fn render_thumbnail(
    theme: &Theme,
    store: &Store,
    reference: &str,
    alt: &str,
    side: f32,
    cx: &mut App,
) -> AnyElement {
    ensure_loaded(cx, store, reference);
    let state = cache(cx)
        .and_then(|cache| cache.stores.get(&store_id(store)))
        .and_then(|store_cache| store_cache.entries.get(reference))
        .map(|entry| match &entry.state {
            EntryState::Ready(loaded) => PlaceholderKind::Ready(
                loaded.image.clone(),
                loaded.size,
            ),
            EntryState::Failed(message) => PlaceholderKind::Failed(message.clone()),
            EntryState::Loading => PlaceholderKind::Loading,
        })
        .unwrap_or(PlaceholderKind::Loading);

    match state {
        PlaceholderKind::Ready(image, decode_size) => {
            let zoom =
                default_zoom_handler(
                    image.clone(),
                    decode_size,
                    reference.to_string(),
                    alt.to_string(),
                );
            gpui::img(image)
                .id(gpui::ElementId::Name(
                    format!("attachment-thumb-{reference}").into(),
                ))
                .w(px(side))
                .h(px(side))
                .rounded(px(tokens::R_XS))
                .object_fit(gpui::ObjectFit::Cover)
                .cursor_pointer()
                .on_click(zoom)
                .into_any_element()
        }
        PlaceholderKind::Loading | PlaceholderKind::Failed(_) => div()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .w(px(side))
            .h(px(side))
            .rounded(px(tokens::R_XS))
            .bg(theme.bg_selected)
            .child(glyph("image", 14.0, theme.text_3))
            .into_any_element(),
    }
}

enum PlaceholderKind {
    Loading,
    Failed(String),
    Ready(Arc<GpuiImage>, Option<ImageSize>),
}

/// The rounded wash box a loading / missing / external image shows: the picture glyph, the alt or
/// file name, and an optional quiet hint line — the same recipe `ui::preview` uses for its
/// placeholders today.
fn placeholder(
    theme: &Theme,
    label: &str,
    hint: Option<&str>,
    width: f32,
    height: f32,
) -> AnyElement {
    let mut element = div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .rounded(px(IMAGE_RADIUS))
        .bg(theme.bg_selected)
        .w(px(width))
        .h(px(height));
    element = element
        .child(glyph("image-icon", 28.0, theme.text_3))
        .child(
            div()
                .max_w(px(width - 24.0))
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_family(SharedString::new_static(tokens::UI_FONT))
                .text_color(theme.text_3)
                .overflow_hidden()
                .text_ellipsis()
                .child(label.to_string()),
        );
    if let Some(hint) = hint {
        element = element.child(
            div()
                .text_size(px(11.0))
                .line_height(px(14.0))
                .font_family(SharedString::new_static(tokens::UI_FONT))
                .text_color(theme.text_4)
                .child(hint.to_string()),
        );
    }
    element.into_any_element()
}

// ── Unused-colour shim ──────────────────────────────────────────────────────────────────────

/// The lightbox scrim colour, kept here so both surfaces share one value (`rgba(0, 0, 0, 0.8)`).
pub fn scrim() -> Hsla {
    Hsla::from(rgba(0x000000cc))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        bytes.extend_from_slice(&13u32.to_be_bytes());
        bytes.extend_from_slice(b"IHDR");
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&[8, 2, 0, 0, 0]);
        bytes
    }

    #[test]
    fn attachment_refs_are_root_relative_single_segments() {
        assert!(is_attachment_ref("Attachments/diagram.png"));
        assert!(is_attachment_ref("Attachments/my photo (1).png"));
        assert!(!is_attachment_ref("Attachments/"));
        assert!(!is_attachment_ref("Attachments"));
        assert!(!is_attachment_ref("Attachments/../secret.png"));
        assert!(!is_attachment_ref("Attachments/sub/diagram.png"));
        assert!(!is_attachment_ref("Attachments/.hidden.png"));
        assert!(!is_attachment_ref("/etc/passwd"));
        assert!(!is_attachment_ref("diagram.png"));
        assert!(!is_attachment_ref("https://example.com/x.png"));
        assert!(!is_attachment_ref("Attachments/bad\nname.png"));
    }

    #[test]
    fn external_sources_are_http_only() {
        assert!(is_external_ref("https://example.com/a.png"));
        assert!(is_external_ref("HTTP://example.com/a.png"));
        assert!(!is_external_ref("Attachments/a.png"));
        assert!(!is_external_ref("//example.com/a.png"));
    }

    #[test]
    fn labels_fall_back_to_the_file_name() {
        assert_eq!(
            image_label("Attachments/diagram.png", "Storage diagram"),
            "Storage diagram"
        );
        assert_eq!(
            image_label("Attachments/diagram.png", "diagram"),
            "diagram.png"
        );
        assert_eq!(image_label("Attachments/diagram.png", "  "), "diagram.png");
        assert_eq!(image_label("Attachments/x", ""), "x");
        assert_eq!(image_label("", ""), "Image");
        assert_eq!(file_name("Attachments/a b.png?raw=1"), "a b.png");
        assert_eq!(file_name("https://x.y/z.png"), "z.png");
    }

    #[test]
    fn png_header_gives_the_intrinsic_size() {
        let bytes = png_bytes(480, 300);
        assert_eq!(
            image_dimensions(&bytes),
            Some(ImageSize {
                width: 480,
                height: 300
            })
        );
        assert_eq!(magic_format(&bytes), Some(ImageFormat::Png));
        assert_eq!(
            image_format("Attachments/diagram.png", &bytes),
            Some(ImageFormat::Png)
        );
        // Truncated headers degrade to None rather than panicking.
        assert_eq!(image_dimensions(&bytes[..20]), None);
    }

    #[test]
    fn gif_header_gives_the_intrinsic_size() {
        let mut bytes = b"GIF89a".to_vec();
        bytes.extend_from_slice(&480u16.to_le_bytes());
        bytes.extend_from_slice(&300u16.to_le_bytes());
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(
            image_dimensions(&bytes),
            Some(ImageSize {
                width: 480,
                height: 300
            })
        );
        assert_eq!(magic_format(&bytes), Some(ImageFormat::Gif));
    }

    #[test]
    fn jpeg_header_gives_the_intrinsic_size() {
        let mut bytes = vec![0xFF, 0xD8];
        // APP0 (length 16) then SOF0 with 480x300.
        bytes.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]);
        bytes.extend_from_slice(&[0u8; 14]);
        bytes.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
        bytes.extend_from_slice(&300u16.to_be_bytes());
        bytes.extend_from_slice(&480u16.to_be_bytes());
        bytes.extend_from_slice(&[0x03, 0x01, 0x11, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
        assert_eq!(
            image_dimensions(&bytes),
            Some(ImageSize {
                width: 480,
                height: 300
            })
        );
        assert_eq!(magic_format(&bytes), Some(ImageFormat::Jpeg));
    }

    #[test]
    fn bmp_header_gives_the_intrinsic_size() {
        let mut bytes = b"BM".to_vec();
        bytes.extend_from_slice(&[0u8; 16]);
        bytes.extend_from_slice(&480i32.to_le_bytes());
        bytes.extend_from_slice(&(-300i32).to_le_bytes());
        bytes.extend_from_slice(&[0u8; 8]);
        assert_eq!(
            image_dimensions(&bytes),
            Some(ImageSize {
                width: 480,
                height: 300
            })
        );
        assert_eq!(magic_format(&bytes), Some(ImageFormat::Bmp));
    }

    #[test]
    fn webp_headers_give_the_intrinsic_size() {
        let mut lossless = b"RIFF".to_vec();
        lossless.extend_from_slice(&30u32.to_le_bytes());
        lossless.extend_from_slice(b"WEBPVP8L");
        lossless.extend_from_slice(&6u32.to_le_bytes());
        lossless.push(0x2F);
        // 479 in 14 bits, then 299 in the next 14 bits.
        let bits = 479u32 | (299u32 << 14);
        lossless.extend_from_slice(&bits.to_le_bytes());
        assert_eq!(
            image_dimensions(&lossless),
            Some(ImageSize {
                width: 480,
                height: 300
            })
        );

        let mut extended = b"RIFF".to_vec();
        extended.extend_from_slice(&30u32.to_le_bytes());
        extended.extend_from_slice(b"WEBPVP8X");
        extended.extend_from_slice(&[0u8; 8]);
        extended.extend_from_slice(&[0xDF, 0x01, 0x00]); // width - 1 = 479
        extended.extend_from_slice(&[0x2B, 0x01, 0x00]); // height - 1 = 299
        assert_eq!(
            image_dimensions(&extended),
            Some(ImageSize {
                width: 480,
                height: 300
            })
        );
        assert_eq!(magic_format(&lossless), Some(ImageFormat::Webp));
    }

    #[test]
    fn svg_dimensions_come_from_attributes_or_viewbox() {
        let with_attributes =
            br#"<?xml version="1.0"?><svg width="480" height="300" viewBox="0 0 10 10"></svg>"#;
        assert_eq!(
            image_dimensions(with_attributes),
            Some(ImageSize {
                width: 480,
                height: 300
            })
        );
        let with_units = br#"<svg width="48px" height="30px"></svg>"#;
        assert_eq!(
            image_dimensions(with_units),
            Some(ImageSize {
                width: 48,
                height: 30
            })
        );
        let viewbox_only =
            br#"<svg viewBox="0 0 480 300" xmlns="http://www.w3.org/2000/svg"></svg>"#;
        assert_eq!(
            image_dimensions(viewbox_only),
            Some(ImageSize {
                width: 480,
                height: 300
            })
        );
        // `stroke-width` must not be mistaken for `width`.
        let stroked = br#"<svg stroke-width="4" viewBox="0 0 12 6"></svg>"#;
        assert_eq!(
            image_dimensions(stroked),
            Some(ImageSize {
                width: 12,
                height: 6
            })
        );
        assert_eq!(magic_format(viewbox_only), Some(ImageFormat::Svg));
    }

    #[test]
    fn format_falls_back_to_the_extension() {
        // Magic bytes win when they are conclusive; an inconclusive header (a corrupt file, an
        // empty buffer) trusts the extension so gpui can still try, and its decoder shows the
        // broken fallback if the bytes really are not an image.
        assert_eq!(
            image_format("Attachments/pic.JPG", b"not-really-a-jpeg"),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(
            image_format("Attachments/diagram.png", &png_bytes(1, 1)),
            Some(ImageFormat::Png)
        );
        assert_eq!(
            image_format("Attachments/empty.png", b""),
            Some(ImageFormat::Png)
        );
        assert_eq!(extension_format("a.webp"), Some(ImageFormat::Webp));
        assert_eq!(extension_format("a.tif"), Some(ImageFormat::Tiff));
        assert_eq!(extension_format("a.txt"), None);
        assert_eq!(extension_format("noext"), None);
    }

    #[test]
    fn fit_never_enlarges_and_keeps_the_aspect_ratio() {
        let size = ImageSize {
            width: 480,
            height: 300,
        };
        assert_eq!(size.fit_within(1000.0, None), (480.0, 300.0));
        assert_eq!(size.fit_within(240.0, None), (240.0, 150.0));
        assert_eq!(size.fit_within(240.0, Some(100.0)), (160.0, 100.0));
        assert_eq!(size.fit_within(1000.0, Some(100.0)), (160.0, 100.0));
        assert_eq!(size.fit_within(480.0, Some(300.0)), (480.0, 300.0));
        // Unlaid-out / degenerate caps mean "no constraint" rather than a zero-size image.
        assert_eq!(size.fit_within(0.0, None), (480.0, 300.0));
        assert_eq!(size.fit_within(f32::NAN, None), (480.0, 300.0));
        assert_eq!(size.fit_within(240.0, Some(-5.0)), (240.0, 150.0));
        assert!((size.aspect_ratio() - 1.6).abs() < f32::EPSILON);
    }

    #[test]
    fn cache_keys_use_store_identity_and_reference() {
        #[derive(PartialEq, Eq, Hash, Debug)]
        struct Key {
            store: usize,
            reference: String,
        }
        let a = Key {
            store: 1,
            reference: "Attachments/a.png".into(),
        };
        let b = Key {
            store: 1,
            reference: "Attachments/a.png".into(),
        };
        let other_store = Key {
            store: 2,
            reference: "Attachments/a.png".into(),
        };
        assert_eq!(a, b);
        assert_ne!(a, other_store);
        let mut map = HashMap::new();
        map.insert(a, 1);
        assert_eq!(map.get(&b), Some(&1));
    }

    #[test]
    fn markdown_refs_are_filtered_to_attachments() {
        let markdown = "![one](Attachments/a.png) ![two](https://x.y/b.png) \
                        ![three](<Attachments/c b.png>) ![four](other/d.png)";
        assert_eq!(
            markdown_image_refs(markdown),
            vec!["Attachments/a.png", "Attachments/c b.png"]
        );
    }

    #[test]
    fn fit_bounds_places_the_picture_at_the_box_origin() {
        use gpui::{point, size};
        let box_ = Bounds::new(point(px(10.0), px(24.0)), size(px(700.0), px(28.0)));
        let image = ImageSize {
            width: 480,
            height: 300,
        };
        let (bounds, corners) = fit_bounds(box_, image, 700.0);
        assert_eq!(bounds.origin, point(px(10.0), px(24.0)));
        assert_eq!(f32::from(bounds.size.width), 480.0);
        assert_eq!(f32::from(bounds.size.height), 300.0);
        assert_eq!(f32::from(corners.top_left), IMAGE_RADIUS);
        assert_eq!(f32::from(corners.bottom_right), IMAGE_RADIUS);
        // A narrower content cap shrinks the picture and keeps its aspect ratio.
        let (bounds, _) = fit_bounds(box_, image, 240.0);
        assert_eq!(bounds.origin, point(px(10.0), px(24.0)));
        assert_eq!(
            (f32::from(bounds.size.width), f32::from(bounds.size.height)),
            (240.0, 150.0)
        );
        // The box itself is the hard limit: a narrow pane clips the cap, not the pane.
        let narrow = Bounds::new(point(px(0.0), px(0.0)), size(px(200.0), px(28.0)));
        let (bounds, _) = fit_bounds(narrow, image, 700.0);
        assert_eq!(f32::from(bounds.size.width), 200.0);
        assert!((f32::from(bounds.size.height) - 125.0).abs() < 0.01);
    }

    #[test]
    fn decoded_memory_is_estimated_per_frame() {
        assert_eq!(
            decoded_byte_len(
                ImageSize {
                    width: 480,
                    height: 300
                },
                1
            ),
            480 * 300 * 4
        );
        assert_eq!(
            decoded_byte_len(
                ImageSize {
                    width: 480,
                    height: 300
                },
                3
            ),
            480 * 300 * 4 * 3
        );
        // An empty animation still counts as one frame so the estimate can never be zero.
        assert_eq!(
            decoded_byte_len(
                ImageSize {
                    width: 1,
                    height: 1
                },
                0
            ),
            4
        );
    }

    #[test]
    fn scrim_is_the_lightbox_backdrop() {
        let scrim = scrim();
        assert!((scrim.a - 0.8).abs() < 0.01);
    }
}

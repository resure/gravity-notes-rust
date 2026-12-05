//! Image-block helpers shared by the editor: caption rules, inserted-file naming, and the block a
//! picked / pasted / dropped image becomes.
//!
//! Ported from `blockEditor/AttachmentImage.tsx` (`isCaption`) and `Editor.tsx`'s
//! `insertImageFiles` / `imageFilesFrom`. The pixels themselves live in `ui::images`; this module is
//! the pure part the editor tests can cover without a window.

use std::path::Path;

use gn_core::block_model::{Block, BlockType, ImageData, new_block};
use gn_core::note_text;

/// Whether `alt` is meaningful enough to surface as a caption. On insert/paste the editor seeds the
/// alt with the file's base name (`diagram`); that is not a caption. Any other non-empty alt is.
pub fn is_caption(alt: &str, src: &str) -> bool {
    if alt.is_empty() {
        return false;
    }
    let name = note_text::basename(src);
    let stem = name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(name);
    alt != name && alt != stem
}

/// The smallest width a resize drag allows (`AttachmentImage.tsx`'s `MIN_WIDTH`).
pub const MIN_WIDTH: f32 = 48.0;

/// The live width during a resize drag — `AttachmentImage.onResizeDown`'s `onMove`, verbatim:
/// travel below the shared [`gn_core::block_model::DRAG_SLOP`] is a click and returns `None`; past
/// it the width follows the pointer 1:1, clamped to `[MIN_WIDTH, column]` and only then rounded.
///
/// The final `Math.round` is applied last (as the original's is), so a drag left of the minimum
/// reports exactly the minimum rather than a rounded-then-clamped value.
pub fn resize_width(start_width: f32, delta_x: f32, column_width: f32) -> Option<f32> {
    if delta_x.abs() < gn_core::block_model::DRAG_SLOP {
        return None;
    }
    Some(resize_width_1to1(start_width, delta_x, column_width))
}

/// The width once the gesture is known to be a drag: 1:1 with the pointer, clamped to the column
/// (never below [`MIN_WIDTH`]) and rounded. Called for every subsequent move too, where the mouse
/// may pass back through the slop.
pub fn resize_width_1to1(start_width: f32, delta_x: f32, column_width: f32) -> f32 {
    let max = column_width.max(MIN_WIDTH);
    (start_width + delta_x).max(MIN_WIDTH).min(max).round()
}

/// The value a finished gesture writes into the block's `ImageData.width`: the committed pixel
/// width, rounded (`Math.round(getBoundingClientRect().width)`).
pub fn committed_width(width: f32) -> f64 {
    width.round().max(MIN_WIDTH) as f64
}

/// The caption a rendered image shows (the original's `isCaption(alt, src) ? alt : null`).
pub fn caption_for(image: &ImageData) -> Option<String> {
    let alt = image.alt.as_deref().unwrap_or("");
    is_caption(alt, &image.src).then(|| alt.to_string())
}

/// The alt text seeded for a file: its base name without the extension
/// (`file.name.replace(/\.[^.]+$/, '')`). Empty when the path has no file name.
pub fn alt_from_src(src: &str) -> String {
    let name = note_text::basename(src);
    name.rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(name)
        .to_string()
}

/// A new image block for `src` at `depth` (the editor's `insertImageFiles`).
pub fn image_block(src: &str, alt: Option<String>, depth: i32) -> Block {
    let mut block = new_block(BlockType::Image, "");
    block.depth = Some(depth);
    block.image = Some(ImageData {
        src: src.to_string(),
        alt: Some(alt.unwrap_or_else(|| alt_from_src(src))),
        width: None,
        height: None,
    });
    block
}

/// The block image data with a new source, keeping the alt (unless it was the old file's stem, which
/// the replace affordance should re-seed).
pub fn replaced_image(image: &ImageData, next_src: &str) -> ImageData {
    let reseed_alt = !is_caption(image.alt.as_deref().unwrap_or(""), &image.src);
    ImageData {
        src: next_src.to_string(),
        alt: Some(if reseed_alt {
            alt_from_src(next_src)
        } else {
            image.alt.clone().unwrap_or_default()
        }),
        ..image.clone()
    }
}

/// Whether a dropped/picked path is an image the editor accepts (the original's
/// `file.type.startsWith('image/')`).
pub fn is_image_path(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    note_text::is_image_name(name)
}

/// The attachment file name to store for a picked path (the leaf, or `image` when it has none).
pub fn attachment_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("image")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captions_exclude_seeded_file_names() {
        assert!(!is_caption("", "Attachments/x.png"));
        assert!(!is_caption("x", "Attachments/x.png"));
        assert!(!is_caption("x.png", "Attachments/x.png"));
        assert!(is_caption("Storage diagram", "Attachments/x.png"));
        assert!(is_caption("x", "Attachments/other.png"));
    }

    #[test]
    fn caption_for_reads_the_image_data() {
        let image = ImageData {
            src: "Attachments/x.png".into(),
            alt: Some("A caption".into()),
            width: None,
            height: None,
        };
        assert_eq!(caption_for(&image).as_deref(), Some("A caption"));
        let seeded = ImageData {
            alt: Some("x".into()),
            ..image
        };
        assert_eq!(caption_for(&seeded), None);
    }

    #[test]
    fn alt_is_the_file_stem() {
        assert_eq!(
            alt_from_src("Attachments/Storage diagram.png"),
            "Storage diagram"
        );
        assert_eq!(alt_from_src("Attachments/noext"), "noext");
        assert_eq!(alt_from_src(""), "");
    }

    #[test]
    fn inserting_an_image_block_sets_src_alt_and_depth() {
        let block = image_block("Attachments/cat.jpg", None, 2);
        assert_eq!(block.block_type, BlockType::Image);
        assert_eq!(block.depth, Some(2));
        let image = block.image.expect("image data");
        assert_eq!(image.src, "Attachments/cat.jpg");
        assert_eq!(image.alt.as_deref(), Some("cat"));
        assert_eq!(image.width, None);
    }

    #[test]
    fn replacing_reseeds_a_file_name_alt_but_keeps_a_real_caption() {
        let seeded = ImageData {
            src: "Attachments/old.png".into(),
            alt: Some("old".into()),
            width: Some(400.0),
            height: None,
        };
        let replaced = replaced_image(&seeded, "Attachments/new.png");
        assert_eq!(replaced.src, "Attachments/new.png");
        assert_eq!(replaced.alt.as_deref(), Some("new"));
        assert_eq!(replaced.width, Some(400.0));

        let captioned = ImageData {
            alt: Some("A real caption".into()),
            ..seeded
        };
        let replaced = replaced_image(&captioned, "Attachments/new.png");
        assert_eq!(replaced.alt.as_deref(), Some("A real caption"));
    }

    #[test]
    fn image_paths_are_recognised_by_extension() {
        assert!(is_image_path(Path::new("/tmp/cat.PNG")));
        assert!(is_image_path(Path::new("/tmp/cat.webp")));
        assert!(!is_image_path(Path::new("/tmp/notes.md")));
        assert!(!is_image_path(Path::new("/tmp/noext")));
        assert_eq!(
            attachment_name(Path::new("/tmp/My Photo.png")),
            "My Photo.png"
        );
        assert_eq!(attachment_name(Path::new("/")), "image");
    }

    // ----- drag-resize maths (`AttachmentImage.onResizeDown`) -------------------------------

    #[test]
    fn a_press_below_the_slop_is_a_click_not_a_resize() {
        // The original's DRAG_SLOP: travel under it must not write the image's width into the note.
        assert_eq!(resize_width(300.0, 0.0, 700.0), None);
        assert_eq!(resize_width(300.0, 3.9, 700.0), None);
        assert_eq!(resize_width(300.0, -3.9, 700.0), None);
        // At the slop the drag starts.
        assert_eq!(resize_width(300.0, 4.0, 700.0), Some(304.0));
        assert_eq!(resize_width(300.0, -4.0, 700.0), Some(296.0));
    }

    #[test]
    fn a_drag_follows_the_pointer_one_to_one() {
        assert_eq!(resize_width(300.0, 25.6, 700.0), Some(326.0));
        assert_eq!(resize_width(323.5, 9.0, 700.0), Some(333.0));
        // The block's column caps the width, and the minimum floors it.
        assert_eq!(resize_width(600.0, 500.0, 700.0), Some(700.0));
        assert_eq!(resize_width(100.0, -500.0, 700.0), Some(MIN_WIDTH));
        // A column narrower than the minimum still yields the minimum for a growing drag.
        assert_eq!(resize_width(48.0, 40.0, 30.0), Some(48.0));
    }

    #[test]
    fn the_committed_width_is_the_rendered_integer_width() {
        assert_eq!(committed_width(326.4), 326.0);
        assert_eq!(committed_width(326.5), 327.0);
        assert_eq!(committed_width(10.0), f64::from(MIN_WIDTH));
    }
}

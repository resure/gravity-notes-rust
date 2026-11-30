//! The full-size image overlay — the Rust port of `Lightbox.tsx` / `Lightbox.css`.
//!
//! Opened by clicking an attachment image (the editor's image block, the read-only preview, the
//! attachments manager). Chrome, from `Lightbox.css`:
//!
//! * a full-window `rgba(0, 0, 0, 0.8)` scrim with 32px padding and a zoom-out affordance,
//! * the image centred, contained in the padded area, `border-radius: 4px`,
//! * a 36px circular close button 16px from the top-right corner (`rgba(255,255,255,0.15)`,
//!   `rgba(255,255,255,0.3)` on hover, a 19px white `Xmark`),
//! * close on a scrim click and on Escape.
//!
//! Pass 1 does not implement zoom/pan (the original's wheel/pinch/double-click transforms): the
//! overlay is a plain full-size viewer. Escape is handled by the overlay itself rather than the
//! app's Escape ladder because the overlay takes keyboard focus on open (the original moves focus to
//! the close button for the same reason: Escape must not be typed into the note behind it, and the
//! caller's focus is restored on close).
//!
//! Two API layers, mirroring `ui::dialogs`:
//!
//! * [`render_lightbox`] — a pure renderer: `Option<LightboxImage>` + a close callback. The app may
//!   keep its own `Option<…>` state and drive it directly.
//! * [`LightboxSession`] — a `gpui::Global` + [`render_overlay`], so `app.rs` needs one line and the
//!   surfaces just call [`open`]. That is the wiring the native app uses.

#![allow(dead_code)] // public API consumed by the editor surfaces as they land.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, CursorStyle, ElementId, FocusHandle, Global, Image as GpuiImage,
    IntoElement, KeyDownEvent, ObjectFit, Pixels, Size, Window, div, img, px, rgba, white,
};

use crate::storage::Store;
use crate::theme::Theme;
use crate::ui::glyph::glyph;
use crate::ui::images::{self, IMAGE_RADIUS, ImageSize};

/// `Lightbox.css`: `.lightbox { padding: 32px }`.
const SCRIM_PADDING: f32 = 32.0;
/// `Lightbox.css`: `.lightbox__close { width/height: 36px; top/right: 16px }`.
const CLOSE_BUTTON_SIZE: f32 = 36.0;
const CLOSE_BUTTON_INSET: f32 = 16.0;
/// `Lightbox.css`: `.lightbox__close svg` — the `Xmark` at 19px.
const CLOSE_ICON_SIZE: f32 = 19.0;

/// Everything the overlay needs to draw one image at full size. Built from the image cache
/// (already-decoded bytes for the inline surface) — gpui decodes images at native resolution and
/// scales at paint time, so the same handle *is* the full-size image.
#[derive(Clone)]
pub struct LightboxImage {
    /// The `Attachments/<name>` reference; kept for diagnostics/accessibility.
    pub reference: String,
    pub alt: String,
    /// The image handle (shared with the inline surface; gpui's asset cache holds one decode).
    pub image: Arc<GpuiImage>,
    /// Intrinsic pixel size, when the header parse knew it (drives the contained fit).
    pub size: Option<ImageSize>,
}

impl LightboxImage {
    /// The label the original puts on the `<img alt>`.
    pub fn label(&self) -> String {
        images::image_label(&self.reference, &self.alt)
    }
}

/// The live overlay state. A `gpui::Global` like [`crate::ui::dialogs::DialogSession`] so the app
/// root does not need a new field: opening/closing updates the global and refreshes the window.
#[derive(Default)]
pub struct LightboxSession {
    image: Option<LightboxImage>,
    /// The overlay's own focus handle (it must own keyboard focus to catch Escape).
    focus: Option<FocusHandle>,
    /// The element focused before the overlay opened; restored on close (the original's caller
    /// restores focus — leaving focus on the overlay would silently drop it when it unmounts).
    previous_focus: Option<FocusHandle>,
}

impl Global for LightboxSession {}

fn session_mut(cx: &mut App) -> &mut LightboxSession {
    if !cx.has_global::<LightboxSession>() {
        cx.set_global(LightboxSession::default());
    }
    cx.global_mut::<LightboxSession>()
}

/// Whether the full-size overlay is currently open.
pub fn is_open(cx: &App) -> bool {
    cx.try_global::<LightboxSession>()
        .is_some_and(|session| session.image.is_some())
}

/// The image the overlay is showing, if any.
pub fn current(cx: &App) -> Option<&LightboxImage> {
    cx.try_global::<LightboxSession>()?.image.as_ref()
}

/// Open the overlay on `image` and give it keyboard focus. Opening while already open simply swaps
/// the picture (the focus restore point is kept from the first open).
pub fn open(cx: &mut App, window: &mut Window, image: LightboxImage) {
    if !cx.has_global::<LightboxSession>() {
        cx.set_global(LightboxSession::default());
    }
    let already_open = cx.global::<LightboxSession>().image.is_some();
    let focus = if already_open {
        cx.global::<LightboxSession>().focus.clone()
    } else {
        let previous_focus = window.focused(cx);
        let focus = cx.focus_handle();
        window.focus(&focus);
        let session = cx.global_mut::<LightboxSession>();
        session.previous_focus = previous_focus;
        session.focus = Some(focus.clone());
        Some(focus)
    };
    let session = cx.global_mut::<LightboxSession>();
    session.image = Some(image);
    session.focus = focus;
    cx.refresh_windows();
}

/// Resolve a cached attachment and open the overlay. Returns `false` while the image is still
/// loading (the caller can retry on the next click); [`images::render_image`]'s default click
/// handler already holds the decoded handle and calls [`open`] directly.
pub fn open_attachment(
    cx: &mut App,
    window: &mut Window,
    store: &Store,
    reference: &str,
    alt: &str,
) -> bool {
    match images::lightbox_image(cx, store, reference, alt) {
        Some(image) => {
            open(cx, window, image);
            true
        }
        None => false,
    }
}

/// Close the overlay and restore the focus it took on open.
pub fn close(cx: &mut App, window: &mut Window) {
    let Some(session) = cx.try_global::<LightboxSession>() else {
        return;
    };
    if session.image.is_none() {
        return;
    }
    let previous_focus = session.previous_focus.clone();
    {
        let session = session_mut(cx);
        session.image = None;
        session.focus = None;
        session.previous_focus = None;
    }
    match previous_focus {
        Some(previous_focus) => window.focus(&previous_focus),
        // Nothing owned focus when the overlay opened (e.g. it was opened from a bare debug
        // capture): clear focus instead of leaving it on a handle that no longer has an element.
        None => window.blur(),
    }
    cx.refresh_windows();
}

/// Render the open overlay, if any, as a deferred child of the window root. `app.rs` adds one line
/// next to the dialog overlay:
///
/// ```ignore
/// if let Some(lightbox) = ui::lightbox::render_overlay(&theme, viewport, cx) {
///     root = div().size_full().child(root).child(gpui::deferred(lightbox)).into_any_element();
/// }
/// ```
pub fn render_overlay(theme: &Theme, viewport: Size<Pixels>, cx: &mut App) -> Option<AnyElement> {
    let session = cx.try_global::<LightboxSession>()?;
    let image = session.image.clone()?;
    let focus = session.focus.clone();
    render_lightbox(
        theme,
        Some(&image),
        viewport,
        focus.as_ref(),
        move |window, cx| close(cx, window),
    )
}

/// The overlay renderer: chrome for `source` (or `None` for no overlay), with `on_close` invoked by
/// the scrim, the close button and Escape. `focus` is the overlay's own focus handle, so key events
/// reach it; pass `None` only when the overlay is rendered without keyboard handling.
pub fn render_lightbox(
    _theme: &Theme,
    source: Option<&LightboxImage>,
    viewport: Size<Pixels>,
    focus: Option<&FocusHandle>,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    let image = source?;
    let on_close: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(on_close);

    let available_width = (f32::from(viewport.width) - 2.0 * SCRIM_PADDING).max(1.0);
    let available_height = (f32::from(viewport.height) - 2.0 * SCRIM_PADDING).max(1.0);

    // The image itself: contained inside the padded scrim, radius 4 (`max-width/max-height: 100%;
    // object-fit: contain`). The intrinsic size gives the contained box before gpui has decoded;
    // without one the element falls back to gpui's own intrinsic layout, clamped to the viewport.
    let mut element = img(image.image.clone())
        .id(ElementId::Name("lightbox-image".into()))
        .object_fit(ObjectFit::Contain)
        .rounded(px(IMAGE_RADIUS));
    match image.size {
        Some(size) => {
            let (width, height) = size.fit_within(available_width, Some(available_height));
            element = element.w(px(width)).h(px(height));
        }
        None => {
            element = element
                .max_w(px(available_width))
                .max_h(px(available_height));
        }
    }
    // The gesture surface (`.lightbox__hit`): clicks on the picture do not close the overlay —
    // only the surrounding backdrop does, exactly like the original's `stopPropagation`.
    let hit = div()
        .id("lightbox-hit")
        .flex()
        .items_center()
        .justify_center()
        .line_height(gpui::px(0.0))
        .on_click(|_: &ClickEvent, _: &mut Window, cx: &mut App| cx.stop_propagation())
        .child(element);

    let frame = div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(hit);

    // `Xmark` in a 36px translucent circle. Pointer-only hover styling (the original guards its
    // `:hover` with `@media (hover: hover)` so a touch tap can't be swallowed by the hover state).
    let close_button = div()
        .id("lightbox-close")
        .absolute()
        .top(px(CLOSE_BUTTON_INSET))
        .right(px(CLOSE_BUTTON_INSET))
        .flex()
        .items_center()
        .justify_center()
        .w(px(CLOSE_BUTTON_SIZE))
        .h(px(CLOSE_BUTTON_SIZE))
        .rounded_full()
        .bg(rgba(0xffffff26))
        .cursor_pointer()
        .hover(|style| style.bg(rgba(0xffffff4d)))
        .child(glyph("xmark", CLOSE_ICON_SIZE, white()))
        .on_click({
            let on_close = on_close.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                (on_close)(window, cx);
            }
        });

    let mut scrim = div()
        .id("lightbox-scrim")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p(px(SCRIM_PADDING))
        .bg(images::scrim())
        .cursor(CursorStyle::Arrow)
        .on_click({
            let on_close = on_close.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                (on_close)(window, cx);
            }
        })
        .on_key_down({
            let on_close = on_close.clone();
            move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    (on_close)(window, cx);
                }
            }
        })
        .child(frame)
        .child(close_button);
    if let Some(focus) = focus {
        scrim = scrim.track_focus(focus);
    }
    Some(scrim.into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lightbox_image_label_prefers_a_real_caption() {
        let image = LightboxImage {
            reference: "Attachments/diagram.png".into(),
            alt: "Storage diagram".into(),
            // A 0-byte image handle is fine: the label never touches the bytes.
            image: Arc::new(GpuiImage::empty()),
            size: None,
        };
        assert_eq!(image.label(), "Storage diagram");
        let seeded_alt = LightboxImage {
            alt: "diagram".into(),
            ..image
        };
        assert_eq!(seeded_alt.label(), "diagram.png");
    }

    #[test]
    fn overlay_geometry_matches_the_stylesheet() {
        assert_eq!(SCRIM_PADDING, 32.0);
        assert_eq!(CLOSE_BUTTON_SIZE, 36.0);
        assert_eq!(CLOSE_BUTTON_INSET, 16.0);
        assert_eq!(CLOSE_ICON_SIZE, 19.0);
        // `Lightbox.css`: `.lightbox__img { border-radius: 4px }` — shared with the inline surface.
        assert_eq!(IMAGE_RADIUS, 4.0);
    }

    #[test]
    fn contained_fit_uses_the_padded_viewport() {
        let size = ImageSize {
            width: 480,
            height: 300,
        };
        let available_width = 1100.0 - 2.0 * SCRIM_PADDING;
        let available_height = 740.0 - 2.0 * SCRIM_PADDING;
        assert_eq!(
            size.fit_within(available_width, Some(available_height)),
            (480.0, 300.0),
            "a small image is shown at its intrinsic size, not blown up"
        );
        assert_eq!(
            size.fit_within(200.0, Some(available_height)),
            (200.0, 125.0)
        );
    }
}

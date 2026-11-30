//! Draggable pane dividers — the port of `PanelResizer.tsx` / `PanelResizer.css`.
//!
//! A divider consumes **zero layout width**: the 7px hit strip and the 2px grab line are painted out
//! of flow over the panel's own 1px border, so adding one can never shift the panes. Pointer-down
//! starts a capture drag, double-click resets to the stylesheet default, and the width is persisted
//! only on release (live widths are applied per move).
//!
//! Shared range for both panels (the rail and the list read as one family): 160–480px, plus a
//! gesture-time cap that keeps at least `EDITOR_MIN_WIDTH` for the editor.

use gpui::{
    AnyElement, Context, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    div, prelude::*, px,
};

use crate::app::GravityNotes;
use crate::theme::{self as tokens, Theme};

pub const PANEL_MIN_WIDTH: f32 = 160.0;
pub const PANEL_MAX_WIDTH: f32 = 480.0;
/// The editor keeps at least this much of the body row.
pub const EDITOR_MIN_WIDTH: f32 = 320.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelSide {
    Rail,
    List,
}

impl PanelSide {
    fn default_width(self) -> f32 {
        match self {
            PanelSide::Rail => crate::ui::folder_rail::RAIL_DEFAULT_WIDTH,
            PanelSide::List => crate::ui::note_list::SIDEBAR_DEFAULT_WIDTH,
        }
    }
}

/// Clamp a panel width into the shared range, tightened by a gesture-time cap.
pub fn clamp_panel_width(width: f32, max: f32) -> f32 {
    let max = max.min(PANEL_MAX_WIDTH).max(PANEL_MIN_WIDTH);
    width.clamp(PANEL_MIN_WIDTH, max).round()
}

/// The divider between two panes.
pub fn render(
    state: &GravityNotes,
    side: PanelSide,
    viewport_width: f32,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let theme = state.theme.clone();
    let dragging = state.resizing.map(|resizing| resizing.side) == Some(side);
    let mut el = div()
        .id(match side {
            PanelSide::Rail => "rail-resizer",
            PanelSide::List => "list-resizer",
        })
        .relative()
        .flex_none()
        .w(px(0.0))
        .h_full()
        .cursor_col_resize();
    // The 7px hit strip straddling the panel border: 4px over the panel, 3px over the neighbour.
    let strip = div()
        .absolute()
        .top(px(0.0))
        .left(px(-4.0))
        .w(px(7.0))
        .h_full()
        .cursor_col_resize()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, _window, cx| {
                if event.click_count >= 2 {
                    this.reset_panel_width(side, cx);
                } else {
                    this.start_panel_resize(side, event.position.x, viewport_width, cx);
                }
                cx.stop_propagation();
            }),
        );
    // The grab line: 2px over the panel's 1px border, invisible until hovered/dragged.
    let line = div()
        .absolute()
        .top(px(0.0))
        .left(px(-2.0))
        .w(px(2.0))
        .h_full()
        .bg(theme.text_4)
        .when(dragging, |this| this.opacity(1.0))
        .when(!dragging, |this| this.opacity(0.0))
        .hover(|this| this.opacity(1.0));
    el = el.child(strip).child(line);
    el.into_any_element()
}


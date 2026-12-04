//! Popup menus — the floating-material recipe from gravity.css: paper, one hairline, shadow-3,
//! 10px radius, 4px padding around 28px rows, 13/17 text, and NEUTRAL highlights (the accent marks
//! persistent state, not where the keyboard happens to be).

use gpui::{App, BoxShadow, Div, ElementId, Hsla, Stateful, Window, div, point, prelude::*, px};

use crate::theme::{self as tokens, Theme};

pub const MENU_ITEM_HEIGHT: f32 = 28.0;
pub const MENU_PADDING: f32 = 4.0;
pub const MENU_RADIUS: f32 = 10.0;
pub const MENU_MAX_HEIGHT: f32 = 560.0;

/// One row of a popup menu.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(dead_code)] // the full menu-entry vocabulary; rows and separators are built by ui::menus.
pub enum MenuEntry {
    Item(MenuItemData),
    Separator,
    Label(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItemData {
    pub label: String,
    /// Right-aligned chord, e.g. `⌘⇧P`.
    pub hint: Option<String>,
    /// Name of the stroke icon (resolved through the icon module).
    pub icon: Option<&'static str>,
    pub danger: bool,
    pub disabled: bool,
    pub checked: bool,
}

impl MenuItemData {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            hint: None,
            icon: None,
            danger: false,
            disabled: false,
            checked: false,
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

#[allow(dead_code)]
pub fn item(label: impl Into<String>) -> MenuEntry {
    MenuEntry::Item(MenuItemData::new(label))
}

#[allow(dead_code)]
pub fn separator() -> MenuEntry {
    MenuEntry::Separator
}

#[allow(dead_code)]
pub fn label(text: impl Into<String>) -> MenuEntry {
    MenuEntry::Label(text.into())
}

/// The floating card style shared by every gate/menu/dialog popup.
pub fn floating_shadow(theme: &Theme) -> Vec<BoxShadow> {
    let mut shadows = vec![BoxShadow {
        color: theme.line,
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(1.0),
    }];
    shadows.extend(theme.shadow_3.iter().cloned());
    shadows
}

/// The popup container: paper, hairline, shadow-3, 4px padding.
pub fn popup(theme: &Theme, width: Option<f32>) -> Stateful<Div> {
    let mut popup = div()
        .id("menu-popup")
        .flex()
        .flex_col()
        .p(px(MENU_PADDING))
        .rounded(px(MENU_RADIUS))
        .bg(theme.bg_paper)
        .shadow(floating_shadow(theme))
        .text_color(theme.text_1)
        .font_family(tokens::UI_FONT)
        .text_size(px(tokens::FS_MENU))
        .line_height(px(tokens::LH_MENU));
    if let Some(width) = width {
        popup = popup
            .w(px(width))
            .max_h(px(MENU_MAX_HEIGHT))
            .overflow_y_scroll();
    }
    popup
}

/// A single menu row. The caller adds the click handler (ids keep it addressable).
pub fn row(theme: &Theme, id: impl Into<ElementId>, data: &MenuItemData) -> Stateful<Div> {
    let t = theme.clone();
    let text_color = if data.danger { t.danger } else { t.text_1 };
    let hint_color = if data.danger {
        Hsla {
            a: 0.75,
            ..t.danger
        }
    } else {
        t.text_3
    };
    let disabled = data.disabled;
    let mut row = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_h(px(MENU_ITEM_HEIGHT))
        .px(px(12.0))
        .rounded(px(tokens::R_SM))
        .text_size(px(tokens::FS_MENU))
        .line_height(px(28.0))
        // `.g-root .g-menu__item { letter-spacing: -0.003em }`; rows are 13px so -0.039px.
        .letter_spacing(tokens::track(tokens::TRACK_CHROME, tokens::FS_MENU))
        .text_color(text_color);
    if disabled {
        row = row.opacity(0.5);
    } else {
        row = row.cursor_pointer().hover(move |this| this.bg(t.bg_hover));
    }
    let icon_color = if data.danger { text_color } else { t.text_3 };
    let leading: gpui::AnyElement = match data.icon {
        Some(icon) => crate::ui::glyph::glyph(icon, 16.0, icon_color).into_any_element(),
        None => {
            if data.checked {
                div().child("✓").into_any_element()
            } else {
                div().into_any_element()
            }
        }
    };
    row = row.child(
        div()
            .flex_none()
            .w(px(16.0))
            .h(px(16.0))
            .flex()
            .items_center()
            .justify_center()
            .text_color(icon_color)
            .child(leading),
    );
    row = row.child(
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(data.label.clone()),
    );
    if let Some(hint) = &data.hint {
        row = row.child(
            div()
                .flex_none()
                .text_size(px(12.0))
                // `.g-root .gn-menu-hint { font-size: 12px; letter-spacing: 0.02em }` — the hint
                // overrides the row's negative tracking.
                .letter_spacing(tokens::track(tokens::TRACK_HINT, 12.0))
                .text_color(hint_color)
                .child(hint.clone()),
        );
    }
    row
}

pub fn separator_row() -> Div {
    div().h(px(0.0)).mx(px(8.0)).my(px(4.0)).border_t_1()
}

pub fn group_label(theme: &Theme, text: impl Into<gpui::SharedString>) -> Div {
    div()
        .flex_none()
        .px(px(8.0))
        .pt(px(6.0))
        .pb(px(2.0))
        .text_size(px(tokens::FS_LABEL))
        .line_height(px(tokens::LH_LABEL))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.text_3)
        .child(text.into())
}

/// Render a menu list. `on_select(index, window, cx)` receives the index of the activated entry.
pub fn list(
    theme: &Theme,
    entries: &[MenuEntry],
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let on_select: std::rc::Rc<dyn Fn(usize, &mut Window, &mut App)> = std::rc::Rc::new(on_select);
    let mut container = div().flex().flex_col();
    for (index, entry) in entries.iter().enumerate() {
        match entry {
            MenuEntry::Item(data) => {
                let mut row = row(theme, ("menu-row", index), data);
                if !data.disabled {
                    let on_select = on_select.clone();
                    row = row.on_click(move |_, window, cx| on_select(index, window, cx));
                }
                container = container.child(row);
            }
            MenuEntry::Separator => container = container.child(separator_row()),
            MenuEntry::Label(text) => container = container.child(group_label(theme, text.clone())),
        }
    }
    container
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_rows_and_hints_carry_their_own_tracking() {
        let theme = Theme::default();
        let data = MenuItemData::new("Settings…").hint("⌘,");
        let mut row = row(&theme, "menu-row", &data);
        let row_spacing = gpui::Styled::text_style(&mut row)
            .as_ref()
            .and_then(|text| text.letter_spacing);
        assert_eq!(
            row_spacing,
            Some(tokens::track(tokens::TRACK_CHROME, tokens::FS_MENU)),
            "`.g-menu__item` must carry -0.003em at 13px"
        );
        // The hint is its own div, so it must state the overriding +0.02em itself.
        assert_eq!(tokens::track(tokens::TRACK_HINT, 12.0), gpui::px(0.24));
    }

    #[test]
    fn group_labels_keep_the_stylesheets_untracked_spelling() {
        // `.g-menu__group-label` declares no letter-spacing, so the port must not add one.
        let theme = Theme::default();
        let mut label = group_label(&theme, "Workspaces");
        assert!(
            gpui::Styled::text_style(&mut label)
                .as_ref()
                .and_then(|text| text.letter_spacing)
                .is_none()
        );
    }
}

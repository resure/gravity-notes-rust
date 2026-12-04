//! Sol buttons — the recipes from `../gravity-notes/src/gravity.css` (the `.g-button` overrides).
//!
//! The CSS keeps Gravity's three views and drops the rest of its chrome: `flat` is quiet,
//! `raised` is the one action a pane exists for, `action` is filled ink; `outlined` is the
//! hairline secondary a dialog footer uses. Sizes are Gravity's xs/s/m/l/xl with Sol heights.

use gpui::{Div, ElementId, FontWeight, Hsla, Stateful, div, prelude::*, px};

use crate::theme::{self as tokens, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // full widget API, only some variants are used so far.
pub enum ButtonVariant {
    Flat,
    Raised,
    Action,
    Outlined,
    FlatDanger,
    OutlinedDanger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // full widget API, only some sizes are used so far.
pub enum ButtonSize {
    Xs,
    S,
    M,
    L,
    Xl,
}

impl ButtonSize {
    pub fn height(self) -> f32 {
        match self {
            ButtonSize::Xs => 20.0,
            ButtonSize::S => 24.0,
            ButtonSize::M => 26.0,
            ButtonSize::L => 30.0,
            ButtonSize::Xl => 34.0,
        }
    }

    pub fn font_size(self) -> f32 {
        match self {
            ButtonSize::Xs | ButtonSize::S | ButtonSize::M => tokens::FS_UI_SM,
            ButtonSize::L | ButtonSize::Xl => tokens::FS_MENU,
        }
    }

    pub fn line_height(self) -> f32 {
        match self {
            ButtonSize::Xs | ButtonSize::S | ButtonSize::M => tokens::LH_UI_SM,
            ButtonSize::L | ButtonSize::Xl => tokens::LH_MENU,
        }
    }

    pub fn padding(self) -> f32 {
        match self {
            ButtonSize::Xs | ButtonSize::S => 6.0,
            ButtonSize::M => 8.0,
            ButtonSize::L => 14.0,
            ButtonSize::Xl => 16.0,
        }
    }

    pub fn radius(self) -> f32 {
        match self {
            ButtonSize::Xs | ButtonSize::S | ButtonSize::M => tokens::R_SM,
            ButtonSize::L | ButtonSize::Xl => tokens::R_MD,
        }
    }
}

struct Palette {
    bg: Hsla,
    bg_hover: Hsla,
    text: Hsla,
    text_hover: Hsla,
    border: Option<Hsla>,
    border_hover: Option<Hsla>,
    shadow: Vec<gpui::BoxShadow>,
    weight: FontWeight,
}

fn palette(theme: &Theme, variant: ButtonVariant) -> Palette {
    let mix = |base: Hsla, other: Hsla, amount: f32| -> Hsla { base.blend(other.opacity(amount)) };
    match variant {
        ButtonVariant::Flat => Palette {
            bg: Hsla {
                a: 0.0,
                ..theme.text_2
            },
            bg_hover: theme.bg_hover,
            text: theme.text_2,
            text_hover: theme.text_1,
            border: None,
            border_hover: None,
            shadow: Vec::new(),
            weight: FontWeight(510.0),
        },
        ButtonVariant::Raised => {
            let bg = if theme.is_dark() {
                mix(theme.bg_paper, gpui::white(), 0.04)
            } else {
                theme.bg_paper
            };
            let bg_hover = if theme.is_dark() {
                mix(theme.bg_paper, gpui::white(), 0.08)
            } else {
                mix(theme.bg_paper, theme.text_1, 0.04)
            };
            Palette {
                bg,
                bg_hover,
                text: theme.text_1,
                text_hover: theme.text_1,
                border: if theme.is_dark() {
                    None
                } else {
                    Some(theme.line)
                },
                border_hover: None,
                shadow: theme.shadow_1.clone(),
                weight: FontWeight(510.0),
            }
        }
        ButtonVariant::Action => Palette {
            bg: theme.text_1,
            bg_hover: mix(theme.text_1, theme.text_2, 0.35),
            text: theme.bg_paper,
            text_hover: theme.bg_paper,
            border: None,
            border_hover: None,
            shadow: Vec::new(),
            weight: FontWeight(550.0),
        },
        ButtonVariant::Outlined => Palette {
            bg: Hsla {
                a: 0.0,
                ..theme.text_1
            },
            bg_hover: theme.bg_hover,
            text: theme.text_1,
            text_hover: theme.text_1,
            border: Some(theme.text_1.opacity(0.16)),
            border_hover: Some(theme.text_1.opacity(0.24)),
            shadow: Vec::new(),
            weight: FontWeight(510.0),
        },
        ButtonVariant::FlatDanger => Palette {
            bg: Hsla {
                a: 0.0,
                ..theme.danger
            },
            bg_hover: theme.danger.opacity(0.10),
            text: theme.danger,
            text_hover: theme.danger,
            border: None,
            border_hover: None,
            shadow: Vec::new(),
            weight: FontWeight(510.0),
        },
        ButtonVariant::OutlinedDanger => Palette {
            bg: Hsla {
                a: 0.0,
                ..theme.danger
            },
            bg_hover: theme.danger.opacity(0.10),
            text: theme.danger,
            text_hover: theme.danger,
            border: Some(theme.danger.opacity(0.40)),
            border_hover: Some(theme.danger.opacity(0.40)),
            shadow: Vec::new(),
            weight: FontWeight(510.0),
        },
    }
}

/// The button shell: geometry, colours and hover/disabled states. The caller supplies the row's
/// content (icon, label, hint) with [`button_label`] / plain `.child(...)` calls.
pub fn button(
    theme: &Theme,
    id: impl Into<ElementId>,
    variant: ButtonVariant,
    size: ButtonSize,
    disabled: bool,
) -> Stateful<Div> {
    let p = palette(theme, variant);
    let mut base = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .h(px(size.height()))
        .px(px(size.padding()))
        .rounded(px(size.radius()))
        .text_size(px(size.font_size()))
        .line_height(px(size.line_height()))
        // `.g-root .g-button { letter-spacing: -0.003em }` — the em resolves at the size's own
        // font size, so each button size gets its own pixel value (12px → -0.036, 13px → -0.039).
        .letter_spacing(tokens::track(tokens::TRACK_CHROME, size.font_size()))
        .font_weight(p.weight)
        .bg(p.bg)
        .text_color(p.text)
        .shadow(p.shadow);
    if let Some(border) = p.border {
        base = base.border_1().border_color(border);
    }
    if disabled {
        base = base.opacity(0.45).cursor_default();
        return base;
    }
    let hover_bg = p.bg_hover;
    let hover_text = p.text_hover;
    let hover_border = p.border_hover;
    base.cursor_pointer().hover(move |this| {
        let mut this = this.bg(hover_bg).text_color(hover_text);
        if let Some(border) = hover_border {
            this = this.border_color(border);
        }
        this
    })
}

/// Just the label span, so every button's text is set the same way.
pub fn button_label(label: impl Into<gpui::SharedString>, size: ButtonSize) -> Div {
    div()
        .text_size(px(size.font_size()))
        .line_height(px(size.line_height()))
        // Stated here too so a label placed outside the shell still carries Sol's tracking.
        .letter_spacing(tokens::track(tokens::TRACK_CHROME, size.font_size()))
        .child(label.into())
}

/// A square icon-only button (24/26/30 target with the glyph centred).
#[allow(dead_code)]
pub fn icon_button(
    theme: &Theme,
    id: impl Into<ElementId>,
    target: f32,
    variant: ButtonVariant,
) -> Stateful<Div> {
    button(theme, id, variant, ButtonSize::S, false)
        .w(px(target))
        .h(px(target))
        .px(px(0.0))
        .justify_center()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_size_carries_sol_tracking() {
        // gravity.css `.g-root .g-button { letter-spacing: -0.003em }`, resolved at each size's
        // own font size (12px for xs–m, 13px for l/xl).
        let theme = Theme::default();
        for size in [
            ButtonSize::Xs,
            ButtonSize::S,
            ButtonSize::M,
            ButtonSize::L,
            ButtonSize::Xl,
        ] {
            let mut el = button(&theme, "t", ButtonVariant::Flat, size, false);
            let spacing = gpui::Styled::text_style(&mut el)
                .as_ref()
                .and_then(|text| text.letter_spacing);
            assert_eq!(
                spacing,
                Some(tokens::track(tokens::TRACK_CHROME, size.font_size())),
                "button size {size:?} lost its tracking"
            );
        }
    }

    #[test]
    fn button_labels_carry_the_same_tracking() {
        let label = button_label("Reload", ButtonSize::M);
        let mut label = label;
        let spacing = gpui::Styled::text_style(&mut label)
            .as_ref()
            .and_then(|text| text.letter_spacing);
        assert_eq!(
            spacing,
            Some(tokens::track(
                tokens::TRACK_CHROME,
                ButtonSize::M.font_size()
            ))
        );
    }
}

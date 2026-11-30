//! The open note's `⋯` menu — `TopBar.tsx`'s `NoteMenu`.
//!
//! Two per-note appearance strips (Font, Text width) sit above the note's own actions; both write
//! straight into the note's appearance override so the choice is live and per-note, with `Default`
//! inheriting the workspace/app value and a `Reset` link clearing the whole override.

use gpui::{Context, Div, IntoElement, SharedString, WeakEntity, div, prelude::*, px};

use crate::app::{DialogKind, EditorMode, GravityNotes};
use crate::prefs::TextFileModePref;
use crate::theme::{self as tokens, EditorFont, TextWidth, Theme};
use crate::widgets::menu::MenuItemData;

use super::{
    ANCHOR_GAP, BuiltMenu, Geometry, MenuAction, MenuItems, NOTE_MENU_WIDTH, ORB_BOTTOM, Segment,
    action, attach_action, card, group_list, hint, segmented,
};

pub fn build(state: &GravityNotes, layout: &Geometry, cx: &mut Context<GravityNotes>) -> BuiltMenu {
    let theme = state.theme.clone();
    let view = cx.entity().downgrade();
    let Some(session) = state.session.as_ref() else {
        return BuiltMenu::empty();
    };
    let id = session.meta.id.clone();
    let left = layout.width - 10.0 - NOTE_MENU_WIDTH;
    let top = ORB_BOTTOM + ANCHOR_GAP;
    let max_height = layout.max_card_height(top);

    let (font_override, width_override) = state.note_appearance();
    let font_current = font_override.as_deref().and_then(EditorFont::parse);
    let width_current = width_override.as_deref().and_then(TextWidth::parse);
    let reset = (font_override.is_some() || width_override.is_some())
        .then(|| action(|this, _window, cx| this.reset_note_appearance(cx)));

    let mut card_div = card(&theme, Some(NOTE_MENU_WIDTH), left, top, max_height)
        .child(panel(
            &theme,
            "Font",
            "seg-font",
            reset,
            font_segments(font_current),
            &view,
        ))
        .child(panel(
            &theme,
            "Text width",
            "seg-width",
            None,
            width_segments(width_current),
            &view,
        ))
        .child(div().h(px(1.0)).mx(px(8.0)).my(px(4.0)).bg(theme.line));

    // ── The note's own actions ─────────────────────────────────────────────────────────────
    let pinned = state
        .active
        .as_ref()
        .is_some_and(|active| active.metadata.pinned.iter().any(|pinned| pinned == &id));
    let preview_mode = session.mode == EditorMode::Preview;
    let source_mode = session.mode == EditorMode::Source;
    let markdown = gn_core::note_text::is_markdown_file(&id)
        || state.ui.text_file_mode == TextFileModePref::Markdown;

    let preview_icon = if preview_mode { "check" } else { "eye" };
    let mut items = MenuItems::new().item(
        MenuItemData::new("Read-only preview")
            .icon(preview_icon)
            .hint(hint("mod+shift+p")),
        action(|this, window, cx| this.on_toggle_preview(window, cx)),
    );
    if markdown {
        items = items.item(
            MenuItemData::new("Markup instead of blocks")
                .icon(if source_mode { "check" } else { "code" })
                .hint(hint("mod+shift+;")),
            action(|this, window, cx| this.on_toggle_source(window, cx)),
        );
    }
    let pin_target = id.clone();
    let move_target = id.clone();
    let reveal_target = id.clone();
    let link_target = id.clone();
    let mut groups = vec![items];
    groups.push(
        MenuItems::new()
            .item(
                MenuItemData::new(if pinned { "Unpin" } else { "Pin to top" }).icon(if pinned {
                    "pin-slash"
                } else {
                    "pin"
                }),
                action(move |this, _, cx| this.toggle_pinned(&pin_target, cx)),
            )
            .item(
                MenuItemData::new("Rename").icon("pencil").hint(hint("f2")),
                action(|this, window, cx| {
                    // Focus the title field, which commits the rename on blur/Enter.
                    this.on_rename_note(window, cx);
                }),
            )
            .item(
                MenuItemData::new("Move to…")
                    .icon("arrow-right")
                    .hint(hint("mod+shift+m")),
                action(move |this, _, cx| {
                    this.open_dialog(
                        DialogKind::MoveTo {
                            note_id: move_target.clone(),
                        },
                        cx,
                    )
                }),
            )
            .item(
                MenuItemData::new("Duplicate")
                    .icon("copy")
                    .hint(hint("mod+d")),
                action(|this, window, cx| this.on_duplicate_note(window, cx)),
            )
            .item(
                MenuItemData::new("Reveal in Finder").icon("folder-open"),
                action(move |this, _, cx| this.reveal_path(reveal_target.clone(), cx)),
            ),
    );
    groups.push(MenuItems::new().item(
        MenuItemData::new("Copy link to note").icon("link"),
        action(move |this, _, cx| {
            super::copy_note_link(&link_target, this, cx);
        }),
    ));
    groups.push(
        MenuItems::new().item(
            MenuItemData::new("Delete")
                .icon("trash")
                .hint(hint("mod+shift+backspace"))
                .danger(),
            action(|this, window, cx| this.on_trash_note(window, cx)),
        ),
    );
    // `.note-menu`'s 4px padding plus the popup menu's own 4px: rows sit 8px inside the card
    // (the panels above are only one padding step in, which is why they start 4px to their left).
    card_div = card_div.child(div().p(px(4.0)).child(group_list(&theme, &groups, &view)));

    BuiltMenu {
        cards: vec![card_div.into_any_element()],
    }
}

/// `--note-menu__panel`: 4px top / 10px sides+bottom, a small label row, then the strip.
fn panel(
    theme: &Theme,
    title: &'static str,
    segment_id: &'static str,
    reset: Option<MenuAction>,
    segments: Vec<Segment>,
    view: &WeakEntity<GravityNotes>,
) -> Div {
    let mut head = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .mb(px(6.0))
        .child(
            div()
                .text_size(px(tokens::FS_TIME))
                .line_height(px(tokens::LH_MENU))
                .text_color(theme.text_3)
                .child(title),
        );
    if let Some(reset) = reset {
        let link_color = theme.link;
        let link_hover = theme.link_hover;
        let link = div()
            .id(gpui::ElementId::Name(
                format!("note-menu-reset:{segment_id}").into(),
            ))
            .cursor_pointer()
            .text_size(px(tokens::FS_TIME))
            .line_height(px(tokens::LH_MENU))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(link_color)
            .hover(move |this| this.text_color(link_hover))
            .child("Reset");
        head = head.child(attach_action(link, view, reset, false));
    }
    div()
        .flex()
        .flex_col()
        .px(px(10.0))
        .pt(px(4.0))
        .pb(px(10.0))
        .child(head)
        .child(segmented(theme, segment_id, segments, view))
}

fn font_segments(current: Option<EditorFont>) -> Vec<Segment> {
    let mut segments = vec![Segment {
        label: SharedString::from("Default"),
        selected: current.is_none(),
        action: action(|this, _, cx| this.set_note_editor_font(None, cx)),
    }];
    for font in EditorFont::ALL {
        segments.push(Segment {
            label: SharedString::from(font.label()),
            selected: current == Some(font),
            action: action(move |this, _, cx| this.set_note_editor_font(Some(font), cx)),
        });
    }
    segments
}

fn width_segments(current: Option<TextWidth>) -> Vec<Segment> {
    // Display order is Default then the concrete widths, per the original's WIDTH_OPTIONS_WS.
    let values = [
        None,
        Some(TextWidth::Narrow),
        Some(TextWidth::Normal),
        Some(TextWidth::Wide),
        Some(TextWidth::Unlimited),
    ];
    values
        .into_iter()
        .map(|width| Segment {
            label: SharedString::from(match width {
                None => "Default",
                Some(TextWidth::Unlimited) => "No limit",
                Some(width) => width.label(),
            }),
            selected: current == width,
            action: action(move |this, _, cx| this.set_note_text_width(width, cx)),
        })
        .collect()
}

//! Icon picker — the note-icon palette from `IconPicker.tsx` / `IconPicker.css`, rendered as a
//! modal sheet (the original opens it as a popup anchored to the note's icon button).
//!
//! Two catalogs share one grid: a curated set of the ported Gravity glyphs (stored by component
//! name, e.g. `"Folder"`) and a curated emoji palette (stored by character). The stored value is
//! the note's icon in the metadata sidecar; picking writes `with_icon` and closes the sheet.

use std::sync::Arc;

use gpui::{AnyElement, App, AsyncApp, Context, WeakEntity, Window, div, prelude::*, px};

use crate::app::GravityNotes;
use crate::icons::{self, Icon};
use crate::theme as tokens;
use crate::widgets::button::ButtonVariant;

use super::chrome::{self, Segment};
use super::{session_mut, IconTab};

/// A curated slice of the ported glyph set — the symbols that read as "a note's icon".
const PICKABLE_ICONS: &[Icon] = &[
    Icon::FileText,
    Icon::GravityFileText,
    Icon::Folder,
    Icon::FolderOpen,
    Icon::Pin,
    Icon::Link,
    Icon::Paperclip,
    Icon::Gear,
    Icon::Keyboard,
    Icon::Database,
    Icon::Display,
    Icon::Layers,
    Icon::Sun,
    Icon::Moon,
    Icon::Refresh,
    Icon::Eye,
    Icon::Code,
    Icon::Import,
    Icon::Export,
    Icon::Check,
    Icon::Plus,
    Icon::House,
    Icon::CircleArrowUp,
    Icon::Search,
    Icon::Pencil,
    Icon::Copy,
    Icon::NewWindow,
    Icon::Trash,
    Icon::Contrast,
    Icon::GravityDisplay,
];

/// A curated emoji palette (the original loads the full Unicode catalog); `(char, search name)`.
const EMOJIS: &[(&str, &str)] = &[
    ("📝", "memo note write"),
    ("📌", "pushpin pin"),
    ("📎", "paperclip attachment"),
    ("📁", "folder"),
    ("📂", "open folder"),
    ("🗂️", "card index dividers"),
    ("📄", "page document"),
    ("📃", "page curl"),
    ("📋", "clipboard"),
    ("📓", "notebook"),
    ("📔", "notebook decorative"),
    ("📕", "book red"),
    ("📗", "book green"),
    ("📘", "book blue"),
    ("📙", "book orange"),
    ("📚", "books"),
    ("🗒️", "spiral notepad"),
    ("🗓️", "calendar"),
    ("📅", "calendar date"),
    ("⏰", "alarm clock"),
    ("⏳", "hourglass"),
    ("🕰️", "mantelpiece clock"),
    ("💡", "light bulb idea"),
    ("🔖", "bookmark"),
    ("⭐", "star"),
    ("🌟", "glowing star"),
    ("✨", "sparkles"),
    ("🔥", "fire"),
    ("⚡", "high voltage"),
    ("🌈", "rainbow"),
    ("☀️", "sun"),
    ("🌙", "moon"),
    ("☁️", "cloud"),
    ("🌱", "seedling"),
    ("🌿", "herb"),
    ("🍀", "four leaf clover"),
    ("🌸", "cherry blossom"),
    ("🌻", "sunflower"),
    ("🍎", "apple"),
    ("🍋", "lemon"),
    ("☕", "coffee"),
    ("🍵", "tea"),
    ("🧠", "brain"),
    ("💬", "speech balloon"),
    ("💭", "thought balloon"),
    ("🗨️", "speech bubble"),
    ("📢", "loudspeaker"),
    ("🔔", "bell"),
    ("🔕", "bell slash"),
    ("🎵", "musical note"),
    ("🎧", "headphone"),
    ("🎨", "artist palette"),
    ("🖌️", "paintbrush"),
    ("✏️", "pencil"),
    ("🖊️", "pen"),
    ("🖍️", "crayon"),
    ("🔍", "magnifying glass search"),
    ("🔎", "magnifying glass right"),
    ("🧭", "compass"),
    ("🗺️", "map"),
    ("🏠", "house home"),
    ("🏢", "office building"),
    ("🚀", "rocket"),
    ("✈️", "airplane"),
    ("🚗", "car"),
    ("⚙️", "gear settings"),
    ("🔧", "wrench"),
    ("🔨", "hammer"),
    ("🛠️", "tools"),
    ("🧰", "toolbox"),
    ("🔗", "link"),
    ("🖇️", "linked paperclips"),
    ("🔒", "lock"),
    ("🔓", "unlock"),
    ("🔑", "key"),
    ("🛡️", "shield"),
    ("⚖️", "balance scale"),
    ("🧪", "test tube"),
    ("🔬", "microscope"),
    ("💻", "laptop"),
    ("🖥️", "desktop computer"),
    ("📱", "mobile phone"),
    ("⌨️", "keyboard"),
    ("🖱️", "computer mouse"),
    ("💾", "floppy disk"),
    ("🗑️", "wastebasket trash"),
    ("📦", "package box"),
    ("🎁", "gift"),
    ("🏷️", "label tag"),
    ("✅", "check mark button"),
    ("❌", "cross mark"),
    ("⚠️", "warning"),
    ("❓", "question"),
    ("❗", "exclamation"),
    ("💯", "hundred points"),
    ("🎯", "direct hit target"),
    ("🏆", "trophy"),
    ("🥇", "gold medal"),
    ("👀", "eyes"),
    ("🙂", "slightly smiling face"),
    ("😀", "grinning face"),
    ("🤔", "thinking face"),
    ("👍", "thumbs up"),
    ("👎", "thumbs down"),
    ("🤝", "handshake"),
    ("🙌", "raised hands"),
    ("💪", "flexed biceps"),
    ("❤️", "red heart"),
    ("💡", "idea"),
    ("🌍", "earth globe"),
    ("🗿", "moai"),
];

pub fn render(
    state: &GravityNotes,
    note_id: String,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let theme = state.theme.clone();
    let app = cx.entity();
    let submit = {
        let app = app.clone();
        move |_window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |this, cx| {
                let note_id = current_note_id(this);
                pick_active(this, cx, note_id);
            });
        }
    };
    let input = chrome::ensure_filter(cx, &theme, "Search icons\u{2026}", submit);
    let query = chrome::query(cx).to_lowercase();
    let (tab, _active) = session_mut(cx, |session| {
        (session.icon_picker.tab, session.icon_picker.active)
    });
    let current = current_icon(state, &note_id);
    let app_entity = app.clone();

    let tab_select = {
        let app = app.clone();
        move |index: usize, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, move |_this, cx| {
                session_mut(cx, |session| {
                    session.icon_picker.tab = IconTab::from_index(index);
                    session.icon_picker.active = -1;
                });
                cx.notify();
            });
        }
    };

    // Build the filtered catalog into grid cells.
    let mut cells: Vec<gpui::AnyElement> = Vec::new();
    if tab != IconTab::Emoji {
        for icon in PICKABLE_ICONS {
            let name = icon.name();
            let haystack = format!(
                "{} {}",
                name.to_lowercase(),
                icon_search_terms(*icon)
            );
            if !query.is_empty() && !haystack.contains(&query) {
                continue;
            }
            let value = name.to_string();
            let selected = current.as_deref() == Some(name);
            let app = app_entity.clone();
            let note_id = note_id.clone();
            let t = theme.clone();
            cells.push(
                div()
                    .id(gpui::ElementId::Name(
                        format!("icon-cell-{name}").into(),
                    ))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(30.0))
                    .h(px(30.0))
                    .rounded(px(tokens::R_SM))
                    .when(selected, |this| this.bg(t.bg_selected))
                    .cursor_pointer()
                    .hover(move |this| this.bg(t.bg_hover))
                    .child(icons::icon(
                        *icon,
                        16.0,
                        if selected { t.text_1 } else { t.text_2 },
                    ))
                    .on_click(move |_event: &gpui::ClickEvent, _window, cx: &mut App| {
                        let app = app.clone();
                        let note_id = note_id.clone();
                        let value = value.clone();
                        let _ = app.update(cx, move |this, cx| {
                            pick(this, cx, note_id.clone(), value.clone());
                        });
                    })
                    .into_any_element(),
            );
        }
    }
    if tab != IconTab::Icons {
        for (index, (char_, name)) in EMOJIS.iter().enumerate() {
            if !query.is_empty() && !name.contains(&query) && *char_ != query.as_str() {
                continue;
            }
            let selected = current.as_deref() == Some(*char_);
            let app = app_entity.clone();
            let note_id = note_id.clone();
            let t = theme.clone();
            let value = char_.to_string();
            cells.push(
                div()
                    .id(("icon-cell-emoji", index))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(30.0))
                    .h(px(30.0))
                    .rounded(px(tokens::R_SM))
                    .when(selected, |this| this.bg(t.bg_selected))
                    .cursor_pointer()
                    .hover(move |this| this.bg(t.bg_hover))
                    .text_size(px(18.0))
                    .child(*char_)
                    .on_click(move |_event: &gpui::ClickEvent, _window, cx: &mut App| {
                        let app = app.clone();
                        let note_id = note_id.clone();
                        let value = value.clone();
                        let _ = app.update(cx, move |this, cx| {
                            pick(this, cx, note_id.clone(), value.clone());
                        });
                    })
                    .into_any_element(),
            );
        }
    }

    let mut grid = div()
        .id("icon-picker-grid")
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(2.0))
        .max_h(px(256.0))
        .overflow_y_scroll()
        .content_start();
    if cells.is_empty() {
        grid = grid.child(
            div()
                .w_full()
                .py(px(8.0))
                .text_size(px(tokens::FS_MENU))
                .line_height(px(18.0))
                .text_center()
                .text_color(theme.text_3)
                .child("No icons match."),
        );
    } else {
        grid = grid.children(cells);
    }

    let body = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(chrome::filter_field(&theme, &input))
        .child(chrome::segmented_fill(
            &theme,
            "seg-icon-tab",
            vec![Segment::new("All"), Segment::new("Icons"), Segment::new("Emoji")],
            tab.index(),
            tab_select,
        ))
        .child(grid);

    let close = {
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |this, cx| this.close_dialog(cx));
        }
    };
    let mut footer = Vec::new();
    if current.is_some() {
        let remove = {
            let app = app.clone();
            let note_id = note_id.clone();
            move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
                let app = app.clone();
                let note_id = note_id.clone();
                let _ = app.update(cx, move |this, cx| {
                    pick(this, cx, note_id.clone(), String::new());
                });
            }
        };
        let mut remove_button = chrome::footer_button(
            &theme,
            "icon-remove",
            "Remove icon",
            ButtonVariant::Flat,
        );
        remove_button = remove_button.on_click(remove);
        footer.push(remove_button);
    }
    let mut cancel =
        chrome::footer_button(&theme, "icon-cancel", "Cancel", ButtonVariant::Outlined);
    cancel = cancel.on_click(close);
    footer.push(cancel);

    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header("Note icon"))
        .child(chrome::body(&theme, body))
        .child(chrome::footer(footer));
    chrome::frame(&theme, chrome::W_ICON_PICKER, card, viewport, cx)
}

fn current_note_id(state: &GravityNotes) -> String {
    match &state.open_dialog {
        Some(crate::app::DialogKind::IconPicker { note_id }) => note_id.clone(),
        _ => String::new(),
    }
}

fn current_icon(state: &GravityNotes, note_id: &str) -> Option<String> {
    state
        .active
        .as_ref()
        .and_then(|active| active.metadata.icons.get(note_id).cloned())
}

/// Pick a value (or `""` = remove) and close the sheet.
pub fn pick(
    state: &mut GravityNotes,
    cx: &mut Context<GravityNotes>,
    note_id: String,
    value: String,
) {
    let Some(active) = &mut state.active else {
        return;
    };
    active.metadata = gn_core::metadata::with_icon(&active.metadata, &note_id, &value);
    let store = Arc::clone(&active.store);
    let metadata = active.metadata.clone();
    let this = cx.entity().downgrade();
    let task = cx
        .background_executor()
        .spawn(async move { store.write_metadata(&metadata) });
    let task = cx.spawn(async move |_weak: WeakEntity<GravityNotes>, cx: &mut AsyncApp| {
        if let Err(error) = task.await {
            let _ = this.update(cx, |this, cx| {
                this.toast(format!("Failed to save the note icon: {error}"), cx);
            });
        }
    });
    task.detach();
    state.close_dialog(cx);
}

/// Enter in the filter picks the first matching cell (or does nothing with an empty query).
fn pick_active(state: &mut GravityNotes, cx: &mut Context<GravityNotes>, note_id: String) {
    if chrome::query(cx).is_empty() || note_id.is_empty() {
        return;
    }
    let tab = session_mut(cx, |session| session.icon_picker.tab);
    let query = chrome::query(cx).to_lowercase();
    if tab != IconTab::Emoji {
        if let Some(icon) = PICKABLE_ICONS.iter().find(|icon| {
            let name = icon.name().to_lowercase();
            !query.is_empty() && name.contains(&query)
        }) {
            pick(state, cx, note_id, icon.name().to_string());
            return;
        }
    }
    if tab != IconTab::Icons {
        if let Some((char_, _)) = EMOJIS
            .iter()
            .find(|(char_, name)| name.contains(&query) || *char_ == query)
        {
            pick(state, cx, note_id, char_.to_string());
        }
    }
}

/// Searchable synonyms for the glyph names, so "gear"/"settings" both find the cog.
fn icon_search_terms(icon: Icon) -> &'static str {
    match icon {
        Icon::Gear => "settings preferences cog",
        Icon::Keyboard => "shortcuts keys",
        Icon::FileText | Icon::GravityFileText => "note document page",
        Icon::Folder | Icon::FolderOpen => "directory folder",
        Icon::Paperclip => "attachment file",
        Icon::Database => "storage data",
        Icon::Display => "screen appearance",
        Icon::Layers => "stack backlinks",
        Icon::Sun => "light theme",
        Icon::Moon => "dark theme",
        Icon::Eye => "preview read",
        Icon::Code => "source markdown",
        Icon::Refresh => "restore sync",
        Icon::Check => "done check",
        Icon::Pin => "pinned favourite favorite",
        Icon::Link => "wiki link",
        Icon::Trash => "delete remove",
        Icon::House => "root home",
        Icon::Search => "find",
        Icon::Pencil => "edit rename",
        Icon::Copy => "duplicate",
        Icon::NewWindow => "window",
        Icon::CircleArrowUp => "upload export",
        Icon::Import => "import",
        Icon::Export => "export",
        Icon::Plus => "add new",
        Icon::Contrast => "theme",
        Icon::GravityDisplay => "display",
        _ => "icon",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pickable_icon_resolves_back_by_its_stored_name() {
        for icon in PICKABLE_ICONS {
            assert_eq!(
                Icon::from_name(icon.name()),
                Some(*icon),
                "stored name {:?} must resolve back to the glyph",
                icon.name()
            );
        }
    }

    #[test]
    fn emoji_palette_has_searchable_names() {
        assert!(EMOJIS.len() > 60);
        assert!(EMOJIS
            .iter()
            .all(|(_, name)| !name.trim().is_empty() && name.is_ascii()));
    }
}

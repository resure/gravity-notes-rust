//! Settings sheet — `SettingsDialog.tsx` / `SettingsDialog.css` plus the shared appearance rows
//! from `appearanceControls.css`.
//!
//! App preferences and per-workspace overrides. There is no Save button: every control commits on
//! change, and the app repaints live behind the scrim. The app-wide accent/font/width setters live
//! on `GravityNotes`; the per-workspace ones are applied here (they are the `ui` layer of the same
//! appearance resolution) and persisted through `persist_ui`.

use gpui::{AnyElement, App, Context, IntoElement, Stateful, Window, div, prelude::*, px};

use crate::app::GravityNotes;
use crate::prefs::{FontPref, TextFileModePref, WidthPref, WorkspaceUiState};
use crate::theme::{self as tokens, Accent, EditorFont, TextWidth, Theme};
use crate::ui::glyph::glyph;
use crate::widgets::button::{ButtonSize, ButtonVariant, button};

use super::chrome::{self, Segment};

pub fn render(
    state: &GravityNotes,
    viewport: gpui::Size<gpui::Pixels>,
    cx: &mut Context<GravityNotes>,
) -> AnyElement {
    let theme = state.theme.clone();
    let prefs = state.prefs.clone();
    let active_label = state
        .active
        .as_ref()
        .map(|active| active.entry.label.clone())
        .unwrap_or_else(|| "this workspace".to_string());
    let app = cx.entity();
    let folder_picker_open = super::session_mut(cx, |session| session.settings.folder_picker_open);

    // ── Editor ──────────────────────────────────────────────────────────────────────────────
    let toggle_toolbar = {
        let app = app.clone();
        move |value: bool, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, move |this, cx| {
                this.prefs.show_toolbar = value;
                this.persist();
                cx.notify();
            });
        }
    };
    let toggle_note_icons = {
        let app = app.clone();
        move |value: bool, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, move |this, cx| {
                this.prefs.show_note_icons = value;
                this.persist();
                cx.notify();
            });
        }
    };
    let toggle_spelling = {
        let app = app.clone();
        move |value: bool, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, move |this, cx| {
                this.prefs.check_spelling = value;
                this.persist();
                cx.notify();
            });
        }
    };
    // Original `settings.textFileMode` is a concrete text|markdown value (default plain text);
    // the tolerant `Default` storage value is shown as plain text.
    let app_text_mode_index = match prefs.text_file_mode {
        TextFileModePref::Markdown => 1,
        _ => 0,
    };
    let text_mode_select = {
        let app = app.clone();
        move |index: usize, _window: &mut Window, cx: &mut App| {
            let pref = match index {
                1 => TextFileModePref::Markdown,
                _ => TextFileModePref::Text,
            };
            let _ = app.update(cx, move |this, cx| {
                this.prefs.text_file_mode = pref;
                this.persist();
                cx.notify();
            });
        }
    };
    let editor_section = chrome::section(
        &theme,
        true,
        "Editor",
        None,
        div()
            .flex()
            .flex_col()
            .child(chrome::setting_row(
                chrome::label_with_tag(&theme, "Show editor toolbar", None),
                chrome::switch(&theme, "switch-toolbar", prefs.show_toolbar, toggle_toolbar),
            ))
            .child(chrome::setting_row(
                chrome::label_with_tag(&theme, "Show note icons", Some("Experimental".into())),
                chrome::switch(
                    &theme,
                    "switch-note-icons",
                    prefs.show_note_icons,
                    toggle_note_icons,
                ),
            ))
            .child(chrome::setting_row(
                chrome::label_with_tag(&theme, "Check spelling", None),
                chrome::switch(
                    &theme,
                    "switch-spelling",
                    prefs.check_spelling,
                    toggle_spelling,
                ),
            ))
            .child(chrome::setting_row(
                chrome::label_with_tag(&theme, "Open text files as", None),
                chrome::segmented(
                    &theme,
                    "seg-app-text-mode",
                    vec![Segment::new("Plain text"), Segment::new("Markdown")],
                    app_text_mode_index,
                    text_mode_select,
                ),
            ))
            .child(chrome::hint(
                &theme,
                "Applies to .txt files and files without an extension.",
            )),
    );

    // ── New files ───────────────────────────────────────────────────────────────────────────
    let new_files_section = new_files_section(&theme, state, folder_picker_open, &app);

    // ── Appearance (app-wide) ───────────────────────────────────────────────────────────────
    let app_font = prefs.editor_font.value().unwrap_or(EditorFont::Sans);
    let app_font_index = EditorFont::ALL
        .iter()
        .position(|font| *font == app_font)
        .unwrap_or(0);
    let font_select = {
        let app = app.clone();
        move |index: usize, _window: &mut Window, cx: &mut App| {
            let font = EditorFont::ALL[index];
            let _ = app.update(cx, move |this, cx| this.set_editor_font(font, cx));
        }
    };
    let accent_index = Accent::ALL
        .iter()
        .position(|accent| *accent == prefs.accent.value())
        .unwrap_or(0);
    let accent_select = {
        let app = app.clone();
        move |index: usize, _window: &mut Window, cx: &mut App| {
            let accent = Accent::ALL[index];
            let _ = app.update(cx, move |this, cx| this.set_accent(accent, cx));
        }
    };
    let app_width = prefs.text_width.value().unwrap_or(TextWidth::Normal);
    let width_index = WIDTH_ORDER
        .iter()
        .position(|width| *width == app_width)
        .unwrap_or(1);
    let width_select = {
        let app = app.clone();
        move |index: usize, _window: &mut Window, cx: &mut App| {
            let width = WIDTH_ORDER[index];
            let _ = app.update(cx, move |this, cx| this.set_text_width(width, cx));
        }
    };
    let appearance_section = chrome::section(
        &theme,
        false,
        "Appearance",
        None,
        div()
            .flex()
            .flex_col()
            .child(chrome::setting_row(
                chrome::label_with_tag(&theme, "Editor font", None),
                chrome::segmented(
                    &theme,
                    "seg-app-font",
                    EditorFont::ALL
                        .iter()
                        .map(|font| Segment::new(font.label()))
                        .collect(),
                    app_font_index,
                    font_select,
                ),
            ))
            .child(chrome::setting_row(
                chrome::label_with_tag(&theme, "Accent color", None),
                chrome::segmented(
                    &theme,
                    "seg-app-accent",
                    Accent::ALL
                        .iter()
                        .map(|accent| {
                            Segment::dotted(
                                accent_label(*accent),
                                gpui::Hsla::from(accent.swatch()),
                            )
                        })
                        .collect(),
                    accent_index,
                    accent_select,
                ),
            ))
            .child(chrome::setting_row(
                chrome::label_with_tag(&theme, "Text width", None),
                chrome::segmented(
                    &theme,
                    "seg-app-width",
                    width_segments(),
                    width_index,
                    width_select,
                ),
            )),
    );

    // ── This workspace ──────────────────────────────────────────────────────────────────────
    let workspace_section = workspace_section(&theme, &state.ui, &active_label, &app);

    let body = div()
        .flex()
        .flex_col()
        .child(editor_section)
        .child(new_files_section)
        .child(appearance_section)
        .child(workspace_section);

    let card = div()
        .flex()
        .flex_col()
        .child(chrome::header("Settings"))
        .child(chrome::body(&theme, body));
    chrome::frame(&theme, chrome::W_SETTINGS, card, viewport, cx)
}

/// Default (inherit) + the three accent swatches, for the per-workspace override row.
fn accent_segments() -> Vec<Segment> {
    let mut segments = vec![Segment::new("Default")];
    segments.extend(
        Accent::ALL.iter().map(|accent| {
            Segment::dotted(accent_label(*accent), gpui::Hsla::from(accent.swatch()))
        }),
    );
    segments
}

/// The original's `ACCENT_LABELS`: capitalized swatch labels.
fn accent_label(accent: Accent) -> &'static str {
    match accent {
        Accent::Amber => "Amber",
        Accent::Blue => "Blue",
        Accent::Gray => "Gray",
    }
}

/// The original's `TEXT_WIDTHS` order (Narrow, Normal, Wide, No limit) — not the token enum's
/// declaration order.
const WIDTH_ORDER: [TextWidth; 4] = [
    TextWidth::Narrow,
    TextWidth::Normal,
    TextWidth::Wide,
    TextWidth::Unlimited,
];

fn width_segments() -> Vec<Segment> {
    WIDTH_ORDER
        .iter()
        .map(|width| {
            Segment::new(match width {
                TextWidth::Narrow => "Narrow",
                TextWidth::Normal => "Normal",
                TextWidth::Wide => "Wide",
                TextWidth::Unlimited => "No limit",
            })
        })
        .collect()
}

fn new_files_section(
    theme: &Theme,
    state: &GravityNotes,
    picker_open: bool,
    app: &gpui::Entity<GravityNotes>,
) -> impl IntoElement {
    let app = (*app).clone();
    let destination = new_file_destination_label(&state.ui.new_file_folder);
    let toggle = {
        let app = app.clone();
        move |_event: &gpui::ClickEvent, _window: &mut Window, cx: &mut App| {
            let _ = app.update(cx, |_this, cx| {
                super::session_mut(cx, |session| {
                    session.settings.folder_picker_open = !session.settings.folder_picker_open;
                });
                cx.notify();
            });
        }
    };
    let button = button(
        theme,
        "new-file-folder",
        ButtonVariant::Outlined,
        ButtonSize::S,
        false,
    )
    .w_full()
    .justify_start()
    .px(px(8.0))
    .gap(px(6.0))
    .child(div().flex_1().min_w_0().child(destination))
    .child(glyph("chevron-down", 12.0, theme.text_3))
    .on_click(toggle);

    let mut content = div().flex().flex_col().child(chrome::setting_row(
        chrome::label_with_tag(theme, "Folder", None),
        div().w(px(220.0)).child(button),
    ));
    if picker_open {
        content = content.child(folder_picker(theme, state, &app));
    }
    chrome::section(
        theme,
        false,
        "New files",
        Some("Defaults for this workspace.".into()),
        content,
    )
}

fn new_file_destination_label(folder: &str) -> gpui::SharedString {
    if folder.is_empty() {
        "Current folder".into()
    } else if folder == "/" {
        "Workspace root".into()
    } else {
        gn_core::note_text::format_crumb(folder).into()
    }
}

fn folder_picker(
    theme: &Theme,
    state: &GravityNotes,
    app: &gpui::Entity<GravityNotes>,
) -> Stateful<gpui::Div> {
    let app = (*app).clone();
    let current = state.ui.new_file_folder.clone();
    let mut options: Vec<(String, String, bool)> = vec![
        ("Current folder".to_string(), String::new(), false),
        ("Workspace root".to_string(), "/".to_string(), false),
    ];
    if let Some(active) = &state.active {
        for folder in &active.folders {
            if !gn_core::new_files::is_valid_new_file_folder(folder) {
                continue;
            }
            options.push((
                gn_core::note_text::format_crumb(folder),
                folder.clone(),
                false,
            ));
        }
    }
    if !current.is_empty()
        && current != "/"
        && !options.iter().any(|(_, value, _)| value == &current)
    {
        options.push((
            format!(
                "{} (unavailable)",
                gn_core::note_text::format_crumb(&current)
            ),
            current.clone(),
            true,
        ));
    }

    let mut panel = div()
        .id("new-file-folder-picker")
        .mt(px(4.0))
        .p(px(4.0))
        .border_1()
        .border_color(theme.line)
        .rounded(px(tokens::R_MD))
        .bg(theme.bg_panel_2)
        .flex()
        .flex_col();
    for (index, (label, value, unavailable)) in options.into_iter().enumerate() {
        let selected = value == current;
        let mut row = div()
            .id(("folder-option", index))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(30.0))
            .px(px(8.0))
            .rounded(px(tokens::R_SM))
            .text_size(px(tokens::FS_UI))
            .line_height(px(tokens::LH_UI))
            .text_color(if unavailable {
                theme.text_4
            } else {
                theme.text_1
            });
        if !unavailable {
            let hover_color = theme.text_1;
            let hover_bg = theme.bg_hover;
            row = row
                .cursor_pointer()
                .hover(move |this| this.bg(hover_bg).text_color(hover_color));
        }
        row = row.child(
            div()
                .flex_none()
                .w(px(14.0))
                .text_color(theme.text_3)
                .child(if selected { "✓" } else { "" }),
        );
        row = row.child(div().flex_1().min_w_0().child(label));
        if !unavailable {
            let app = app.clone();
            row = row.on_click(move |_event: &gpui::ClickEvent, _window, cx: &mut App| {
                let app = app.clone();
                let value = value.clone();
                let _ = app.update(cx, move |this, cx| {
                    this.ui.new_file_folder = value;
                    this.persist_ui();
                    super::session_mut(cx, |session| {
                        session.settings.folder_picker_open = false;
                    });
                    cx.notify();
                });
            });
        }
        panel = panel.child(row);
    }
    panel
}

fn workspace_section(
    theme: &Theme,
    ui: &WorkspaceUiState,
    active_label: &str,
    app: &gpui::Entity<GravityNotes>,
) -> impl IntoElement {
    let app = (*app).clone();
    let description: gpui::SharedString = format!(
        "Override the app settings for \u{201c}{active_label}\u{201d}. \u{201c}Default\u{201d} inherits it."
    )
    .into();

    let ws_font_index = match ui.editor_font {
        FontPref::Default => 0,
        FontPref::Sans => 1,
        FontPref::Serif => 2,
        FontPref::Mono => 3,
    };
    let font_select = {
        let app = app.clone();
        move |index: usize, _window: &mut Window, cx: &mut App| {
            let pref = match index {
                1 => FontPref::Sans,
                2 => FontPref::Serif,
                3 => FontPref::Mono,
                _ => FontPref::Default,
            };
            let _ = app.update(cx, move |this, cx| {
                this.ui.editor_font = pref;
                this.apply_theme(cx);
                this.persist_ui();
            });
        }
    };
    let ws_accent_index = match ui.accent {
        None => 0,
        Some(crate::prefs::AccentPref::Amber) => 1,
        Some(crate::prefs::AccentPref::Blue) => 2,
        Some(crate::prefs::AccentPref::Gray) => 3,
    };
    let accent_select = {
        let app = app.clone();
        move |index: usize, _window: &mut Window, cx: &mut App| {
            let accent = match index {
                1 => Some(Accent::Amber),
                2 => Some(Accent::Blue),
                3 => Some(Accent::Gray),
                _ => None,
            };
            let _ = app.update(cx, move |this, cx| this.set_workspace_accent(accent, cx));
        }
    };
    let ws_width_index = match ui.text_width {
        WidthPref::Default => 0,
        WidthPref::Narrow => 1,
        WidthPref::Normal => 2,
        WidthPref::Wide => 3,
        WidthPref::Unlimited => 4,
    };
    let width_select = {
        let app = app.clone();
        move |index: usize, _window: &mut Window, cx: &mut App| {
            let pref = match index {
                1 => WidthPref::Narrow,
                2 => WidthPref::Normal,
                3 => WidthPref::Wide,
                4 => WidthPref::Unlimited,
                _ => WidthPref::Default,
            };
            let _ = app.update(cx, move |this, cx| {
                this.ui.text_width = pref;
                this.apply_theme(cx);
                this.persist_ui();
            });
        }
    };
    let text_mode_index = match ui.text_file_mode {
        TextFileModePref::Default => 0,
        TextFileModePref::Text => 1,
        TextFileModePref::Markdown => 2,
    };
    let mode_select = {
        let app = app.clone();
        move |index: usize, _window: &mut Window, cx: &mut App| {
            let pref = match index {
                1 => TextFileModePref::Text,
                2 => TextFileModePref::Markdown,
                _ => TextFileModePref::Default,
            };
            let _ = app.update(cx, move |this, cx| {
                this.ui.text_file_mode = pref;
                this.persist_ui();
                cx.notify();
            });
        }
    };

    let mut font_segments = vec![Segment::new("Default")];
    font_segments.extend(
        EditorFont::ALL
            .iter()
            .map(|font| Segment::new(font.label())),
    );
    let mut width_options = vec![Segment::new("Default")];
    width_options.extend(width_segments());
    let mode_segments = vec![
        Segment::new("Default"),
        Segment::new("Plain text"),
        Segment::new("Markdown"),
    ];

    chrome::section(
        theme,
        false,
        "This workspace",
        Some(description),
        div()
            .flex()
            .flex_col()
            .child(chrome::setting_row(
                chrome::label_with_tag(theme, "Editor font", None),
                chrome::segmented(
                    theme,
                    "seg-ws-font",
                    font_segments,
                    ws_font_index,
                    font_select,
                ),
            ))
            .child(chrome::setting_row(
                chrome::label_with_tag(theme, "Accent color", None),
                chrome::segmented(
                    theme,
                    "seg-ws-accent",
                    accent_segments(),
                    ws_accent_index,
                    accent_select,
                ),
            ))
            .child(chrome::setting_row(
                chrome::label_with_tag(theme, "Text width", None),
                chrome::segmented(
                    theme,
                    "seg-ws-width",
                    width_options,
                    ws_width_index,
                    width_select,
                ),
            ))
            .child(chrome::hint(
                theme,
                "A single note can depart from these in its own \u{22ef} menu, where \u{201c}Default\u{201d} inherits what is set here.",
            ))
            .child(chrome::setting_row(
                chrome::label_with_tag(theme, "Open text files as", None),
                chrome::segmented(
                    theme,
                    "seg-ws-text-mode",
                    mode_segments,
                    text_mode_index,
                    mode_select,
                ),
            )),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_file_destination_labels_match_the_original_options() {
        assert_eq!(new_file_destination_label(""), "Current folder");
        assert_eq!(new_file_destination_label("/"), "Workspace root");
        assert_eq!(
            new_file_destination_label("Work/Projects"),
            "Work / Projects"
        );
    }

    #[test]
    fn width_options_use_the_original_order_and_labels() {
        let labels: Vec<String> = WIDTH_ORDER
            .iter()
            .map(|width| width_label(*width))
            .collect();
        assert_eq!(labels, vec!["Narrow", "Normal", "Wide", "No limit"]);
        assert_eq!(
            width_segments()
                .iter()
                .map(|segment| segment.label.to_string())
                .collect::<Vec<_>>(),
            labels
        );
    }

    /// The segment labels are derived from the same order the indices resolve through.
    fn width_label(width: TextWidth) -> String {
        match width {
            TextWidth::Narrow => "Narrow",
            TextWidth::Normal => "Normal",
            TextWidth::Wide => "Wide",
            TextWidth::Unlimited => "No limit",
        }
        .to_string()
    }
}

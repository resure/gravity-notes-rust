//! Gravity Notes — a native Rust/gpui rewrite of the local-first Markdown notes app.
//!
//! The original is a Tauri + React application (`../gravity-notes`); this binary replaces the
//! whole webview with gpui's GPU renderer, keeping the same folder format, metadata sidecar,
//! Markdown block model and pixel-for-pixel Sol design.

mod app;
mod assets;
mod fonts;
mod icons;
mod prefs;
mod storage;
mod theme;
mod ui;
mod widgets;

use gpui::{
    App, AppContext, Application, Bounds, KeyBinding, Menu, MenuItem, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, actions, px, size,
};

use crate::widgets::text_input;

use crate::app::GravityNotes;
use crate::assets::Assets;

actions!(gravity_notes, [Quit, About]);

fn main() {
    let application = Application::new().with_assets(Assets);
    application.run(|cx: &mut App| {
        fonts::load(cx);
        theme::init(cx);

        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("backspace", text_input::Backspace, Some("TextInput")),
            KeyBinding::new("delete", text_input::Delete, Some("TextInput")),
            KeyBinding::new("left", text_input::Left, Some("TextInput")),
            KeyBinding::new("right", text_input::Right, Some("TextInput")),
            KeyBinding::new("shift-left", text_input::SelectLeft, Some("TextInput")),
            KeyBinding::new("shift-right", text_input::SelectRight, Some("TextInput")),
            KeyBinding::new("cmd-a", text_input::SelectAll, Some("TextInput")),
            KeyBinding::new("cmd-v", text_input::Paste, Some("TextInput")),
            KeyBinding::new("cmd-c", text_input::Copy, Some("TextInput")),
            KeyBinding::new("cmd-x", text_input::Cut, Some("TextInput")),
            KeyBinding::new("home", text_input::Home, Some("TextInput")),
            KeyBinding::new("end", text_input::End, Some("TextInput")),
            KeyBinding::new("enter", text_input::Submit, Some("TextInput")),
            KeyBinding::new("escape", text_input::Escape, Some("TextInput")),
            KeyBinding::new("ctrl-cmd-space", text_input::ShowCharacterPalette, Some("TextInput")),
        ]);
        cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
        cx.on_action(|_: &About, cx: &mut App| cx.activate(true));
        cx.set_menus(vec![
            Menu {
                name: "Gravity Notes".into(),
                items: vec![
                    MenuItem::action("About Gravity Notes", About),
                    MenuItem::separator(),
                    MenuItem::action("Quit Gravity Notes", Quit),
                ],
            },
            Menu {
                name: "Window".into(),
                items: vec![MenuItem::action("Main Window", About)],
            },
        ]);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1100.0), px(740.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(300.0), px(380.0))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Gravity Notes".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_background: WindowBackgroundAppearance::Opaque,
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            window.set_window_title("Gravity Notes");
            window.set_background_appearance(WindowBackgroundAppearance::Opaque);
            cx.new(|cx| GravityNotes::new(window, cx))
        })
        .expect("failed to open the Gravity Notes window");
        cx.activate(true);
    });
}

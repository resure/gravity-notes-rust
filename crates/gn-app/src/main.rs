//! Gravity Notes — a native Rust/gpui rewrite of the local-first Markdown notes app.
//!
//! The original is a Tauri + React application (`../gravity-notes`); this binary replaces the
//! whole webview with gpui's GPU renderer, keeping the same folder format, metadata sidecar,
//! Markdown block model and pixel-for-pixel Sol design.

mod app;
mod assets;
mod theme;
mod ui;

use gpui::{
    App, AppContext, Application, Bounds, KeyBinding, Menu, MenuItem, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, actions, px, size,
};

use crate::app::GravityNotes;
use crate::assets::Assets;

actions!(gravity_notes, [Quit, About]);

fn main() {
    let application = Application::new().with_assets(Assets);
    application.run(|cx: &mut App| {
        theme::init(cx);

        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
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
            let theme = (*theme::theme(cx)).clone();
            cx.new(|cx| GravityNotes::new(theme, cx))
        })
        .expect("failed to open the Gravity Notes window");
        cx.activate(true);
    });
}

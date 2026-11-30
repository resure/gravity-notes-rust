//! Gravity Notes — a native Rust/gpui rewrite of the local-first Markdown notes app.
//!
//! The original is a Tauri + React application (`../gravity-notes`); this binary replaces the
//! whole webview with gpui's GPU renderer, keeping the same folder format, metadata sidecar,
//! Markdown block model and pixel-for-pixel Sol design.

mod actions;
mod editor;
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
            // App-level shortcuts (the original's global bindings; see gn_core::shortcuts).
            KeyBinding::new("cmd-l", actions::FocusSearch, None),
            KeyBinding::new("cmd-n", actions::NewNote, None),
            KeyBinding::new("cmd-\\", actions::ToggleSidebar, None),
            KeyBinding::new("cmd-shift-\\", actions::ToggleRail, None),
            KeyBinding::new("cmd-'", actions::PeekSidebar, None),
            KeyBinding::new("cmd-,", actions::OpenSettings, None),
            KeyBinding::new("cmd-/", actions::OpenShortcuts, None),
            KeyBinding::new("ctrl-r", actions::OpenWorkspaces, None),
            KeyBinding::new("cmd-shift-p", actions::TogglePreview, None),
            KeyBinding::new("cmd-shift-;", actions::ToggleSourceMode, None),
            KeyBinding::new("cmd-shift-i", actions::OpenNoteAppearance, None),
            KeyBinding::new("cmd-s", actions::SaveNote, None),
            KeyBinding::new("escape", actions::Escape, None),
            // List navigation is list-scoped: while the editor or a text field has focus arrows
            // and j/k belong to it (the block/source editors read them in their own key context).
            KeyBinding::new("down", actions::SelectNextNote, Some("NoteList")),
            KeyBinding::new("up", actions::SelectPrevNote, Some("NoteList")),
            KeyBinding::new("j", actions::SelectNextNote, Some("NoteList")),
            KeyBinding::new("k", actions::SelectPrevNote, Some("NoteList")),
            // Arrows in the search box preview notes, as in the original (the box keeps focus).
            KeyBinding::new("down", actions::SelectNextNote, Some("SearchBox")),
            KeyBinding::new("up", actions::SelectPrevNote, Some("SearchBox")),
            KeyBinding::new("cmd-shift-j", actions::SelectNextNote, None),
            KeyBinding::new("cmd-shift-k", actions::SelectPrevNote, None),
            KeyBinding::new("alt-cmd-[", actions::HistoryBack, None),
            KeyBinding::new("alt-cmd-]", actions::HistoryForward, None),
            KeyBinding::new("f2", actions::RenameNote, Some("NoteList")),
            KeyBinding::new("cmd-d", actions::DuplicateNote, None),
            KeyBinding::new("cmd-shift-backspace", actions::TrashNote, None),
            KeyBinding::new("cmd-shift-t", actions::ToggleTheme, None),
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

        // `GN_WINDOW_SIZE=560x700` opens at a specific size (screenshot verification of the
        // narrow single-pane layout without synthetic resize events).
        let mut window_width = 1100.0f32;
        let mut window_height = 740.0f32;
        if let Ok(spec) = std::env::var("GN_WINDOW_SIZE") {
            if let Some((width, height)) = spec.split_once('x') {
                window_width = width.trim().parse().unwrap_or(window_width);
                window_height = height.trim().parse().unwrap_or(window_height);
            }
        }
        let bounds = Bounds::centered(None, size(px(window_width), px(window_height)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(300.0), px(380.0))),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Gravity Notes".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            window.set_window_title("Gravity Notes");
            window.set_background_appearance(WindowBackgroundAppearance::Opaque);
            let view = cx.new(|cx| GravityNotes::new(window, cx));
            {
                let view = view.downgrade();
                let close_guard = view.clone();
                window.on_window_should_close(cx, move |_window, cx| {
                    close_guard
                        .update(cx, |this, cx| this.flush_before_close(cx))
                        .unwrap_or(true)
                });
                let quit_view = view.clone();
                window.on_action(
                    std::any::TypeId::of::<actions::Quit>(),
                    move |_, phase, _window, cx| {
                        if phase == gpui::DispatchPhase::Bubble {
                            return;
                        }
                        let flushes = quit_view
                            .update(cx, |this, cx| this.flush_before_close(cx))
                            .unwrap_or(true);
                        if flushes {
                            cx.quit();
                        }
                    },
                );
                let close_view = view.clone();
                window.on_action(
                    std::any::TypeId::of::<actions::CloseWindow>(),
                    move |_, phase, window, cx| {
                        if phase == gpui::DispatchPhase::Bubble {
                            return;
                        }
                        let flushes = close_view
                            .update(cx, |this, cx| this.flush_before_close(cx))
                            .unwrap_or(true);
                        if flushes {
                            window.remove_window();
                        }
                    },
                );
                window.on_action(
                    std::any::TypeId::of::<actions::MinimizeWindow>(),
                    move |_, phase, window, _cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            window.minimize_window();
                        }
                    },
                );
            }
            // Debug harness: `GN_DEBUG=cmd,cmd,…` drives the UI from the CLI so screenshots and
            // behaviour can be verified without synthetic input events (which macOS blocks for
            // unattended sessions). Compiled only in debug builds.
            #[cfg(debug_assertions)]
            if let Ok(script) = std::env::var("GN_DEBUG") {
                let this = view.downgrade();
                cx.spawn(async move |cx: &mut gpui::AsyncApp| {
                    let timer = cx
                        .background_executor()
                        .timer(std::time::Duration::from_millis(900));
                    timer.await;
                    for command in script.split(',') {
                        let command = command.trim().to_string();
                        if command.is_empty() {
                            continue;
                        }
                        let _ = this.update(cx, |this, cx| this.debug_apply(&command, cx));
                        let timer = cx
                            .background_executor()
                            .timer(std::time::Duration::from_millis(260));
                        timer.await;
                    }
                })
                .detach();
            }
            view
        })
        .expect("failed to open the Gravity Notes window");
        cx.activate(true);
    });
}

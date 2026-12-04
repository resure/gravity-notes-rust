//! Gravity Notes — a native Rust/gpui rewrite of the local-first Markdown notes app.
//!
//! The original is a Tauri + React application (`../gravity-notes`); this binary replaces the
//! whole webview with gpui's GPU renderer, keeping the same folder format, metadata sidecar,
//! Markdown block model and pixel-for-pixel Sol design.

mod actions;
mod app;
mod assets;
mod editor;
mod fonts;
mod icons;
mod prefs;
mod storage;
mod theme;
mod ui;
mod widgets;

use gpui::{
    App, AppContext, Application, Bounds, KeyBinding, Menu, MenuItem, WindowBackgroundAppearance,
    WindowBounds, WindowOptions, px, size,
};

use crate::widgets::text_input;

use crate::app::GravityNotes;
use crate::assets::Assets;

/// Whether this launch should stay out of the user's way: windows open without taking focus and
/// the app never activates itself.
///
/// Policy: **debug builds stay in the background by default** so `cargo run` during development
/// never steals focus; release builds launch in the foreground like a normal app. `GN_NO_FOCUS=1`
/// forces background, `GN_FOCUS=1` forces foreground (either one wins over the build default).
/// Every capture/dev script sets `GN_NO_FOCUS=1` explicitly.
fn should_launch_in_background() -> bool {
    let env_flag = |name: &str| {
        std::env::var(name)
            .map(|value| value != "0")
            .unwrap_or(false)
    };
    if env_flag("GN_FOCUS") {
        return false;
    }
    if env_flag("GN_NO_FOCUS") || std::env::var_os("GN_BACKGROUND").is_some() {
        return true;
    }
    cfg!(debug_assertions)
}

/// Whether this launch should stay out of the user's way (resolved policy, see
/// [`should_launch_in_background`]).
fn launches_in_background() -> bool {
    std::env::var("GN_NO_FOCUS")
        .map(|value| value != "0")
        .unwrap_or(false)
        || std::env::var_os("GN_BACKGROUND").is_some()
}

fn main() {
    if should_launch_in_background() {
        // Tell the platform layer (vendored gpui reads this to pick the app activation policy).
        // SAFETY: this runs first, single-threaded, before any other thread touches the env.
        unsafe {
            std::env::set_var("GN_BACKGROUND", "1");
        }
    }
    let application = Application::new().with_assets(Assets);
    application.run(|cx: &mut App| {
        fonts::load(cx);
        theme::init(cx);

        cx.bind_keys([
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
            KeyBinding::new(
                "ctrl-cmd-space",
                text_input::ShowCharacterPalette,
                Some("TextInput"),
            ),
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
            // Edit-menu chords. The editors keep their own internal undo/redo handlers out of the
            // binding path; these dispatch to the same command surface.
            KeyBinding::new("cmd-z", actions::EditUndo, None),
            KeyBinding::new("cmd-shift-z", actions::EditRedo, None),
            KeyBinding::new("ctrl-cmd-f", actions::EnterFullScreen, None),
            KeyBinding::new("cmd-m", actions::MoveSelected, Some("NoteList")),
        ]);
        cx.set_menus(vec![
            Menu {
                name: "Gravity Notes".into(),
                items: vec![
                    MenuItem::action("About Gravity Notes", actions::AboutApp),
                    MenuItem::separator(),
                    MenuItem::action("Settings\u{2026}", actions::OpenSettings),
                    MenuItem::separator(),
                    MenuItem::os_submenu("Services", gpui::SystemMenuType::Services),
                    MenuItem::separator(),
                    MenuItem::action("Quit Gravity Notes", actions::Quit),
                ],
            },
            Menu {
                name: "Edit".into(),
                items: vec![
                    MenuItem::action("Undo", actions::EditUndo),
                    MenuItem::action("Redo", actions::EditRedo),
                    MenuItem::separator(),
                    MenuItem::action("Cut", crate::widgets::text_input::Cut),
                    MenuItem::action("Copy", crate::widgets::text_input::Copy),
                    MenuItem::action("Paste", crate::widgets::text_input::Paste),
                    MenuItem::separator(),
                    MenuItem::action("Select All", crate::widgets::text_input::SelectAll),
                ],
            },
            Menu {
                name: "View".into(),
                items: vec![
                    MenuItem::action("Show / Hide Left Panel", actions::ToggleSidebar),
                    MenuItem::action("Show / Hide Folders", actions::ToggleRail),
                    MenuItem::separator(),
                    MenuItem::action("Preview", actions::TogglePreview),
                    MenuItem::action("Markup", actions::ToggleSourceMode),
                    MenuItem::separator(),
                    MenuItem::action("Enter Full Screen", actions::EnterFullScreen),
                ],
            },
            Menu {
                name: "Help".into(),
                items: vec![
                    MenuItem::action("Keyboard Shortcuts", actions::OpenShortcuts),
                    MenuItem::separator(),
                    MenuItem::action("About Gravity Notes", actions::AboutApp),
                ],
            },
            Menu {
                name: "Window".into(),
                items: vec![
                    MenuItem::action("Minimise", actions::MinimizeWindow),
                    MenuItem::action("Zoom", actions::ZoomWindow),
                    MenuItem::separator(),
                    MenuItem::action("Close Window", actions::CloseWindow),
                ],
            },
        ]);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        eprintln!("gn-main: opening window");
        let _handle = open_app_window(cx, crate::app::LaunchRequest::default(), true);
        eprintln!("gn-main: window open, activating");
        cx.activate(true);
        eprintln!("gn-main: activated, returning");
    });
}

/// Open one app window. `launch` selects the workspace (and optionally a note) the window restores;
/// the default request restores the last-used workspace. Every window owns a full `GravityNotes`
/// view, its own store handles, watcher and editors — the same model as the original's multi-window
/// support.
pub fn open_app_window(
    cx: &mut App,
    launch: crate::app::LaunchRequest,
    first_window: bool,
) -> gpui::WindowHandle<GravityNotes> {
    // `GN_WINDOW_SIZE=560x700` opens at a specific size (screenshot verification of the narrow
    // single-pane layout without synthetic resize events).
    let mut window_width = 1100.0f32;
    let mut window_height = 740.0f32;
    if let Ok(spec) = std::env::var("GN_WINDOW_SIZE") {
        if let Some((width, height)) = spec.split_once('x') {
            window_width = width.trim().parse().unwrap_or(window_width);
            window_height = height.trim().parse().unwrap_or(window_height);
        }
    }
    // Cascade extra windows so a new one never hides the window it came from.
    let cascade = if first_window {
        0.0
    } else {
        (cx.windows().len() as f32) * 26.0
    };
    let mut bounds = Bounds::centered(None, size(px(window_width), px(window_height)), cx);
    bounds.origin.x += px(cascade);
    bounds.origin.y += px(cascade);
    let background = launches_in_background();
    let options = WindowOptions {
        focus: !background,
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
    let handle = cx
        .open_window(options, move |window, cx| {
            window.set_window_title("Gravity Notes");
            window.set_background_appearance(WindowBackgroundAppearance::Opaque);
            if !background {
                window.activate_window();
            }
            let view = cx.new(|cx| GravityNotes::new_with(window, cx, launch));
            {
                let view = view.downgrade();
                let close_guard = view.clone();
                window.on_window_should_close(cx, move |_window, cx| {
                    close_guard
                        .update(cx, |this, cx| this.flush_before_close(cx))
                        .unwrap_or(true)
                });
            }
            {
                // Global (App-level) action listeners: dispatch runs inside a real frame, unlike
                // `window.on_action` during window construction.
                let quit_view = view.downgrade();
                cx.on_action(move |_: &actions::Quit, cx: &mut gpui::App| {
                    let flushes = quit_view
                        .update(cx, |this, cx| this.flush_before_close(cx))
                        .unwrap_or(true);
                    if flushes {
                        cx.quit();
                    }
                });
                let close_view = view.downgrade();
                cx.on_action(move |_: &actions::CloseWindow, cx: &mut gpui::App| {
                    let flushes = close_view
                        .update(cx, |this, cx| this.flush_before_close(cx))
                        .unwrap_or(true);
                    if flushes {
                        if let Some(handle) = cx.active_window() {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        }
                    }
                });
                cx.on_action(move |_: &actions::MinimizeWindow, cx: &mut gpui::App| {
                    if let Some(handle) = cx.active_window() {
                        let _ = handle.update(cx, |_, window, _| window.minimize_window());
                    }
                });
            }
            // Debug harness (only the first window replays the script): `GN_DEBUG=cmd,cmd,…` drives the UI from the CLI so screenshots and
            // behaviour can be verified without synthetic input events (which macOS blocks for
            // unattended sessions). Compiled only in debug builds.
            #[cfg(debug_assertions)]
            if first_window {
                if let Ok(script) = std::env::var("GN_DEBUG") {
                    let this = view.downgrade();
                    cx.spawn(async move |cx: &mut gpui::AsyncApp| {
                        // `GN_DEBUG_DELAY_MS` defers the script until the workspace snapshot has landed
                        // (overlays opened earlier are closed by the restored note's open path).
                        let delay_ms = std::env::var("GN_DEBUG_DELAY_MS")
                            .ok()
                            .and_then(|value| value.parse::<u64>().ok())
                            .unwrap_or(900);
                        let timer = cx
                            .background_executor()
                            .timer(std::time::Duration::from_millis(delay_ms));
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
            }
            view
        })
        .expect("failed to open the Gravity Notes window");
    handle
}

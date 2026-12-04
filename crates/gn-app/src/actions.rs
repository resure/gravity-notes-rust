//! App-level gpui actions and their key bindings.
//!
//! The shortcut table itself lives in `gn_core::shortcuts` (a faithful port of the original's
//! `SHORTCUTS`); this module declares the gpui actions the window binds and dispatches them to
//! [`crate::app::GravityNotes`]. Actions are handled on the root view, so they bubble up from
//! whichever control (search field, editor, list) holds focus.

use gpui::actions;

actions!(
    gn,
    [
        FocusSearch,
        NewNote,
        ToggleSidebar,
        ToggleRail,
        PeekSidebar,
        OpenSettings,
        OpenShortcuts,
        OpenWorkspaces,
        OpenNoteAppearance,
        TogglePreview,
        ToggleSourceMode,
        SaveNote,
        Escape,
        SelectNextNote,
        SelectPrevNote,
        HistoryBack,
        HistoryForward,
        RenameNote,
        DuplicateNote,
        TrashNote,
        ToggleTheme,
        MoveSelected,
        EditUndo,
        EditRedo,
        AboutApp,
        EnterFullScreen,
        ZoomWindow,
        Quit,
        CloseWindow,
        MinimizeWindow,
    ]
);

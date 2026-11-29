//! Keyboard shortcuts — the Rust port of `src/shortcuts.ts`.
//!
//! [`SHORTCUTS`] is the single source of truth for both the global key handler and the ⌘/ help
//! sheet, exactly like the original: table order is sheet order, and every row carries its
//! (optional) global binding plus the group the dialog headings use.
//!
//! A descriptor's `keys` keeps the original Gravity hotkey spelling (`mod+shift+j`, `esc esc`) —
//! that is the machine-readable chord list and what [`shortcut_matches`] parses. The UI renders the
//! macOS key caps via [`shortcut_chords`] / [`shortcut_hint`] (`⌘`, `⇧`, `J`).
//!
//! The global-binding matcher ([`shortcut_action_for_key`]) is the pure core of
//! `src/hooks/useShortcuts.ts`: the app layer feeds it one key press plus a small context and runs
//! the returned action.

use std::collections::HashSet;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------------------------
// Actions, triggers and groups
// ---------------------------------------------------------------------------------------------

/// The set of actions the global keyboard handler can invoke.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShortcutAction {
    CreateNote,
    FocusSearch,
    SelectNextNote,
    SelectPrevNote,
    HistoryBack,
    HistoryForward,
    ToggleSidebar,
    ToggleFolderRail,
    PeekSidebar,
    ToggleEditorMode,
    TogglePreview,
    OpenHelp,
    OpenSettings,
    OpenNoteAppearance,
    RenameSelected,
    MoveSelected,
    DuplicateSelected,
    DeleteSelected,
    OpenWorkspaces,
}

impl ShortcutAction {
    /// Every action, in the order the original union declares them.
    pub const ALL: &'static [Self] = &[
        Self::CreateNote,
        Self::FocusSearch,
        Self::SelectNextNote,
        Self::SelectPrevNote,
        Self::HistoryBack,
        Self::HistoryForward,
        Self::ToggleSidebar,
        Self::ToggleFolderRail,
        Self::PeekSidebar,
        Self::ToggleEditorMode,
        Self::TogglePreview,
        Self::OpenHelp,
        Self::OpenSettings,
        Self::OpenNoteAppearance,
        Self::RenameSelected,
        Self::MoveSelected,
        Self::DuplicateSelected,
        Self::DeleteSelected,
        Self::OpenWorkspaces,
    ];

    /// The action id (`createNote`, …) — the key the handler dispatches on and the TS union member.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CreateNote => "createNote",
            Self::FocusSearch => "focusSearch",
            Self::SelectNextNote => "selectNextNote",
            Self::SelectPrevNote => "selectPrevNote",
            Self::HistoryBack => "historyBack",
            Self::HistoryForward => "historyForward",
            Self::ToggleSidebar => "toggleSidebar",
            Self::ToggleFolderRail => "toggleFolderRail",
            Self::PeekSidebar => "peekSidebar",
            Self::ToggleEditorMode => "toggleEditorMode",
            Self::TogglePreview => "togglePreview",
            Self::OpenHelp => "openHelp",
            Self::OpenSettings => "openSettings",
            Self::OpenNoteAppearance => "openNoteAppearance",
            Self::RenameSelected => "renameSelected",
            Self::MoveSelected => "moveSelected",
            Self::DuplicateSelected => "duplicateSelected",
            Self::DeleteSelected => "deleteSelected",
            Self::OpenWorkspaces => "openWorkspaces",
        }
    }

    /// Parse an action id; unknown ids yield `None`.
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|action| action.as_str() == value)
    }
}

/// How a globally-handled shortcut maps to a key event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutTrigger {
    /// `mod` = ⌘/Ctrl combo.
    Mod,
    /// `ctrl` = the Control key specifically (⌘ absent — VS Code-style ⌃ chords, distinct from ⌘).
    Ctrl,
    /// `bare` = the key alone.
    Bare,
}

impl ShortcutTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Ctrl => "ctrl",
            Self::Bare => "bare",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "mod" => Some(Self::Mod),
            "ctrl" => Some(Self::Ctrl),
            "bare" => Some(Self::Bare),
            _ => None,
        }
    }
}

/// Help-dialog grouping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum ShortcutGroup {
    Navigation,
    Editing,
    General,
}

impl ShortcutGroup {
    /// The heading shown in the help sheet (`Navigation`, …).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Navigation => "Navigation",
            Self::Editing => "Editing",
            Self::General => "General",
        }
    }
}

/// Help-dialog group order.
pub const SHORTCUT_GROUPS: [ShortcutGroup; 3] = [
    ShortcutGroup::Navigation,
    ShortcutGroup::Editing,
    ShortcutGroup::General,
];

// ---------------------------------------------------------------------------------------------
// Bindings and descriptors
// ---------------------------------------------------------------------------------------------

/// How a globally-handled shortcut maps to a key event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlobalBinding {
    /// See [`ShortcutTrigger`].
    pub trigger: ShortcutTrigger,
    /// `event.key` to match. For the `Mod`/`Ctrl` triggers the comparison is case-insensitive.
    pub key: &'static str,
    /// Physical-key match (`event.code`), preferred over `key` when present. Required for
    /// punctuation chords with Shift, where the shifted `event.key` differs from the base char
    /// (e.g. ⌘⇧; reports `event.key == ":"`, not `";"`).
    pub code: Option<&'static str>,
    /// Which action to fire.
    pub action: ShortcutAction,
    /// For a `Mod`/`Ctrl` binding, also require Shift (default: Shift must be absent).
    pub shift: bool,
    /// Also require Option/Alt (default: it must be absent). On macOS ⌥ REWRITES the character —
    /// ⌥[ is “ — so any binding using this must also set [`GlobalBinding::code`].
    pub alt: bool,
    /// May fire while a typing surface is focused. Default: `Mod`/`Ctrl` → true, `Bare` → false.
    pub in_typing: Option<bool>,
    /// Handle in the capture phase and stop propagation, so the key never reaches the editor.
    /// No binding sets this today — kept for the next chord that has to win against a surface
    /// which handles keys itself.
    pub capture: bool,
}

impl GlobalBinding {
    /// A binding with no Shift/Alt, ignoring the typing state, in the bubble phase.
    pub const fn new(trigger: ShortcutTrigger, key: &'static str, action: ShortcutAction) -> Self {
        Self {
            trigger,
            key,
            code: None,
            action,
            shift: false,
            alt: false,
            in_typing: None,
            capture: false,
        }
    }

    /// Also match on the physical key (`event.code`).
    pub const fn code(mut self, code: &'static str) -> Self {
        self.code = Some(code);
        self
    }

    /// Also require Shift.
    pub const fn shift(mut self) -> Self {
        self.shift = true;
        self
    }

    /// Also require Option/Alt.
    pub const fn alt(mut self) -> Self {
        self.alt = true;
        self
    }

    /// Override whether the binding may fire while a typing surface is focused.
    pub const fn in_typing(mut self, allow: bool) -> Self {
        self.in_typing = Some(allow);
        self
    }

    /// Handle in the capture phase (preempt the editor).
    pub const fn capture(mut self) -> Self {
        self.capture = true;
        self
    }

    /// The binding's chord in [`normalize_chord`] form (`mod+shift+j`), sorted and de-aliased.
    pub fn chord(&self) -> String {
        let mut keys = vec![self.trigger.as_str(), self.key];
        if self.shift {
            keys.push("shift");
        }
        if self.alt {
            keys.push("alt");
        }
        normalize_chord(keys)
    }
}

/// One row of the keyboard-shortcut help sheet, and (optionally) its global binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutDescriptor {
    /// Gravity hotkey spelling, e.g. `mod+j` or `esc esc` — machine-readable chords, see the
    /// module docs. [`ShortcutDescriptor::chords`] renders it as key caps.
    pub keys: &'static str,
    /// Human description shown in the help dialog.
    pub description: &'static str,
    /// Help-dialog grouping.
    pub group: ShortcutGroup,
    /// Present when the global handler owns this key; absent for list/editor-scoped keys.
    pub global: Option<GlobalBinding>,
    /// Only meaningful in the desktop shell: hidden from the help dialog in the browser build, and
    /// a `global` binding (if any) is skipped there by the handler.
    pub desktop_only: bool,
}

impl ShortcutDescriptor {
    /// A descriptor row with no global binding and no desktop-only flag.
    pub const fn new(keys: &'static str, description: &'static str, group: ShortcutGroup) -> Self {
        Self {
            keys,
            description,
            group,
            global: None,
            desktop_only: false,
        }
    }

    /// Attach the global binding the handler fires for this row.
    pub const fn global(mut self, binding: GlobalBinding) -> Self {
        self.global = Some(binding);
        self
    }

    /// Mark the row as desktop-shell only.
    pub const fn desktop_only(mut self) -> Self {
        self.desktop_only = true;
        self
    }

    /// The row's keys split into the caps the help sheet renders: space separates CHORDS
    /// (`"esc esc"` = press it twice), `+` separates keys within one chord.
    pub fn chords(&self) -> Vec<Vec<String>> {
        shortcut_chords(self.keys)
    }

    /// The row's keys as one menu hint: `mod+shift+m` → `⌘⇧M` (`Ctrl+⇧+M` off a Mac).
    pub fn hint(&self) -> String {
        shortcut_hint(self.keys)
    }

    /// Whether the help-sheet filter keeps this row for `query`.
    pub fn matches(&self, query: &str) -> bool {
        shortcut_matches(self, query)
    }

    /// The row's keys as displayed in the UI (`⌘⇧N` on macOS, `Ctrl+⇧+N` elsewhere) — an alias of
    /// [`ShortcutDescriptor::hint`] for callers that think in terms of the descriptor.
    pub fn display_keys(&self) -> String {
        self.hint()
    }

    /// The action this row's global binding fires, if any. The machine-readable action id is
    /// `action().as_str()` (`createNote`, …).
    pub fn action(&self) -> Option<ShortcutAction> {
        self.global.map(|global| global.action)
    }
}

/// Single source of truth for both the global handler and the help dialog — table order is sheet
/// order and equals the original `SHORTCUTS` array (`src/shortcuts.ts`), row for row.
pub const SHORTCUTS: [ShortcutDescriptor; 47] = [
    ShortcutDescriptor::new(
        "up",
        "Preview previous note (or k)",
        ShortcutGroup::Navigation,
    ),
    ShortcutDescriptor::new(
        "down",
        "Preview next note (or j)",
        ShortcutGroup::Navigation,
    ),
    ShortcutDescriptor::new(
        "mod+shift+j",
        "Preview next note (works while editing)",
        ShortcutGroup::Navigation,
    )
    .global(GlobalBinding::new(ShortcutTrigger::Mod, "j", ShortcutAction::SelectNextNote).shift()),
    ShortcutDescriptor::new(
        "mod+shift+k",
        "Preview previous note (works while editing)",
        ShortcutGroup::Navigation,
    )
    .global(GlobalBinding::new(ShortcutTrigger::Mod, "k", ShortcutAction::SelectPrevNote).shift()),
    ShortcutDescriptor::new(
        "mod+alt+[",
        "Go back (previously viewed note)",
        ShortcutGroup::Navigation,
    )
    .global(
        GlobalBinding::new(ShortcutTrigger::Mod, "[", ShortcutAction::HistoryBack)
            .code("BracketLeft")
            .alt(),
    ),
    ShortcutDescriptor::new(
        "mod+alt+]",
        "Go forward (next viewed note)",
        ShortcutGroup::Navigation,
    )
    .global(
        GlobalBinding::new(ShortcutTrigger::Mod, "]", ShortcutAction::HistoryForward)
            .code("BracketRight")
            .alt(),
    ),
    ShortcutDescriptor::new(
        "enter",
        "Edit the selected note (in the title → jump to the body)",
        ShortcutGroup::Navigation,
    ),
    ShortcutDescriptor::new(
        "mod+enter",
        "Open the selected note in a new window (or ⌘-click it)",
        ShortcutGroup::Navigation,
    )
    .desktop_only(),
    ShortcutDescriptor::new(
        "mod+enter",
        "Follow the [[wiki link]] under the caret (⌘-click does the same); tick a to-do",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "mod+0",
        "Show this workspace’s main window",
        ShortcutGroup::Navigation,
    )
    .desktop_only(),
    ShortcutDescriptor::new(
        "esc",
        "Editor → list, then close (or clear search)",
        ShortcutGroup::Navigation,
    ),
    ShortcutDescriptor::new("esc esc", "Focus search", ShortcutGroup::Navigation),
    ShortcutDescriptor::new("mod+l", "Jump to the search box", ShortcutGroup::Navigation).global(
        GlobalBinding::new(ShortcutTrigger::Mod, "l", ShortcutAction::FocusSearch),
    ),
    ShortcutDescriptor::new(
        "mod+\\",
        "Show / hide the left panel (the notes list, and the folders when they are on)",
        ShortcutGroup::Navigation,
    )
    .global(GlobalBinding::new(
        ShortcutTrigger::Mod,
        "\\",
        ShortcutAction::ToggleSidebar,
    )),
    ShortcutDescriptor::new(
        "mod+shift+\\",
        "Show / hide the folders in the left panel",
        ShortcutGroup::Navigation,
    )
    .global(
        GlobalBinding::new(ShortcutTrigger::Mod, "\\", ShortcutAction::ToggleFolderRail)
            .code("Backslash")
            .shift(),
    ),
    ShortcutDescriptor::new(
        "mod+'",
        "Peek the sidebar / focus the list (again to close)",
        ShortcutGroup::Navigation,
    )
    .global(GlobalBinding::new(
        ShortcutTrigger::Mod,
        "'",
        ShortcutAction::PeekSidebar,
    )),
    ShortcutDescriptor::new(
        "ctrl+r",
        "Switch workspace (recent folders)",
        ShortcutGroup::Navigation,
    )
    .global(
        GlobalBinding::new(ShortcutTrigger::Ctrl, "r", ShortcutAction::OpenWorkspaces)
            .code("KeyR")
            .in_typing(true),
    ),
    ShortcutDescriptor::new("mod+shift+enter", "New note", ShortcutGroup::Editing).global(
        GlobalBinding::new(ShortcutTrigger::Mod, "Enter", ShortcutAction::CreateNote).shift(),
    ),
    ShortcutDescriptor::new("mod+n", "New note", ShortcutGroup::Editing).global(
        GlobalBinding::new(ShortcutTrigger::Mod, "n", ShortcutAction::CreateNote),
    ),
    ShortcutDescriptor::new(
        "mod+shift+;",
        "Toggle blocks / Markdown source",
        ShortcutGroup::Editing,
    )
    .global(
        GlobalBinding::new(ShortcutTrigger::Mod, ";", ShortcutAction::ToggleEditorMode)
            .code("Semicolon")
            .shift(),
    ),
    ShortcutDescriptor::new(
        "mod+f",
        "Find and replace in Markdown source",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "mod+shift+p",
        "Toggle read-only preview",
        ShortcutGroup::Editing,
    )
    .global(GlobalBinding::new(ShortcutTrigger::Mod, "p", ShortcutAction::TogglePreview).shift()),
    ShortcutDescriptor::new(
        "mod+shift+i",
        "This note’s menu (appearance, file actions)",
        ShortcutGroup::Editing,
    )
    .global(
        GlobalBinding::new(
            ShortcutTrigger::Mod,
            "i",
            ShortcutAction::OpenNoteAppearance,
        )
        .shift(),
    ),
    ShortcutDescriptor::new("f2", "Rename selected note", ShortcutGroup::Editing).global(
        GlobalBinding::new(ShortcutTrigger::Bare, "F2", ShortcutAction::RenameSelected)
            .in_typing(true),
    ),
    ShortcutDescriptor::new(
        "mod+shift+m",
        "Move selected note to a folder (from the list)",
        ShortcutGroup::Editing,
    )
    .global(
        GlobalBinding::new(ShortcutTrigger::Mod, "m", ShortcutAction::MoveSelected)
            .shift()
            .in_typing(false),
    ),
    ShortcutDescriptor::new(
        "mod+d",
        "Duplicate the selected note — in the body, duplicate the block",
        ShortcutGroup::Editing,
    )
    .global(GlobalBinding::new(
        ShortcutTrigger::Mod,
        "d",
        ShortcutAction::DuplicateSelected,
    )),
    ShortcutDescriptor::new(
        "mod+shift+backspace",
        "Delete selected note (asks to confirm)",
        ShortcutGroup::Editing,
    )
    .global(
        GlobalBinding::new(
            ShortcutTrigger::Mod,
            "Backspace",
            ShortcutAction::DeleteSelected,
        )
        .shift(),
    ),
    ShortcutDescriptor::new(
        "/",
        "Open the block menu (at the start of a block or after a space)",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "[[",
        "Open the wiki-link note picker (the last row creates a note that doesn’t exist)",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "==",
        "Type ==words== to highlight, ++words++ to underline, ~~words~~ to strike through",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new("mod+b", "Bold the selection", ShortcutGroup::Editing),
    ShortcutDescriptor::new("mod+i", "Italicise the selection", ShortcutGroup::Editing),
    ShortcutDescriptor::new("mod+u", "Underline the selection", ShortcutGroup::Editing),
    ShortcutDescriptor::new(
        "mod+shift+s",
        "Strike through the selection",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new("mod+e", "Inline code", ShortcutGroup::Editing),
    ShortcutDescriptor::new(
        "mod+k",
        "Link the selection, or edit the link under the caret",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "mod+alt+0",
        "Turn the block into text (⌘⌥1–3 headings, ⌘⌥4 to-do, ⌘⌥5 bullets, ⌘⌥6 numbers, ⌘⌥7 toggle, ⌘⌥8 code)",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "shift+enter",
        "Line break inside the block",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "mod+a",
        "Select the block, then every block in the note",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "mod+]",
        "Indent the block (⌘[ outdents)",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "mod+c",
        "Copy the selection as Markdown",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "mod+shift+c",
        "Copy the selection as plain text (Markdown stripped)",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "mod+shift+v",
        "Paste without formatting",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "mod+up",
        "Jump to the start of the note (⌘↓ to its end); with blocks selected, move them up (⌘↓ down)",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new(
        "tab",
        "Indent the block (⇧Tab outdents); in a table, move to the next cell; in code, indent the line",
        ShortcutGroup::Editing,
    ),
    ShortcutDescriptor::new("mod+/", "Show this help", ShortcutGroup::General).global(
        GlobalBinding::new(ShortcutTrigger::Mod, "/", ShortcutAction::OpenHelp),
    ),
    ShortcutDescriptor::new("mod+,", "Open settings", ShortcutGroup::General).global(
        GlobalBinding::new(ShortcutTrigger::Mod, ",", ShortcutAction::OpenSettings).code("Comma"),
    ),
];

// ---------------------------------------------------------------------------------------------
// Platform text: glyphs and hints
// ---------------------------------------------------------------------------------------------

/// Whether this build should render/accept the macOS chords. The desktop app is macOS-only; the
/// flag mirrors the browser build's `IS_MAC` detection for tests and any future non-Mac target.
pub fn is_mac() -> bool {
    cfg!(target_os = "macos")
}

/// The aliases the original accepts for typed chords and stored key lists.
fn canonical_key(key: &str) -> String {
    let lower = key.to_lowercase();
    match lower.as_str() {
        "cmd" | "command" | "meta" | "⌘" => "mod".to_string(),
        "control" | "⌃" => "ctrl".to_string(),
        "opt" | "option" | "⌥" => "alt".to_string(),
        "⇧" => "shift".to_string(),
        "return" | "↵" | "⏎" => "enter".to_string(),
        "escape" | "⎋" => "esc".to_string(),
        "delete" | "⌫" => "backspace".to_string(),
        "↑" | "arrowup" => "up".to_string(),
        "↓" | "arrowdown" => "down".to_string(),
        other => other.to_string(),
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// A typed chord's keys: `cmd+k`, `cmd-k`, `⌘K` and `Command K` all read as `mod`, `k`.
fn query_keys(query: &str) -> Vec<String> {
    // Put spaces around the symbolic keys so they split off without needing look-around (the
    // regex crate has no lookbehind, so the original's `(?<=\w)-(?=\S)` is done by hand below).
    let mut expanded = String::with_capacity(query.len() + 8);
    for ch in query.to_lowercase().chars() {
        if matches!(
            ch,
            '⌘' | '⌃' | '⌥' | '⇧' | '↵' | '⏎' | '⎋' | '⌫' | '↑' | '↓'
        ) {
            expanded.push(' ');
            expanded.push(ch);
            expanded.push(' ');
        } else {
            expanded.push(ch);
        }
    }
    let chars: Vec<char> = expanded.chars().collect();
    let mut keys: Vec<String> = Vec::new();
    let mut current = String::new();
    for (index, ch) in chars.iter().enumerate() {
        // A hyphen separates only when it sits between a word char and a non-space.
        let hyphen_break = *ch == '-'
            && index > 0
            && is_word_char(chars[index - 1])
            && chars
                .get(index + 1)
                .is_some_and(|next| !next.is_whitespace());
        if ch.is_whitespace() || *ch == '+' || hyphen_break {
            if !current.is_empty() {
                keys.push(canonical_key(&current));
                current.clear();
            }
        } else {
            current.push(*ch);
        }
    }
    if !current.is_empty() {
        keys.push(canonical_key(&current));
    }
    keys
}

/// A chord as one comparable string, however its keys are spelled or ordered.
pub fn normalize_chord<I, S>(keys: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut normalized: Vec<String> = keys
        .into_iter()
        .map(|key| canonical_key(key.as_ref()))
        .collect();
    normalized.sort();
    normalized.join("+")
}

/// The bare-letter guard: a single character can only be matched as a chord when it is a
/// modifier; otherwise `k` would list every chord ending in K.
fn is_bare_word(keys: &[String]) -> bool {
    match keys {
        [key] => {
            !matches!(key.as_str(), "mod" | "ctrl" | "alt" | "shift") && {
                let mut chars = key.chars();
                matches!((chars.next(), chars.next()), (Some(ch), None) if is_word_char(ch))
            }
        }
        _ => false,
    }
}

/// Whether the help sheet's filter keeps `shortcut`: every word of `query` in its description, or
/// `query` read as a chord that is part of the shortcut's own.
pub fn shortcut_matches(shortcut: &ShortcutDescriptor, query: &str) -> bool {
    shortcut_matches_with_platform(shortcut, query, is_mac())
}

/// [`shortcut_matches`] with the platform forced (the original's `IS_MAC` substitution), for tests
/// and for previewing the other platform's sheet.
pub fn shortcut_matches_with_platform(
    shortcut: &ShortcutDescriptor,
    query: &str,
    mac: bool,
) -> bool {
    let text = query.trim().to_lowercase();
    if text.is_empty() {
        return true;
    }
    let description = shortcut.description.to_lowercase();
    if text
        .split_whitespace()
        .all(|word| description.contains(word))
    {
        return true;
    }
    let typed = query_keys(&text);
    // A bare letter is a word, not a key.
    if is_bare_word(&typed) {
        return false;
    }
    shortcut.keys.split(' ').any(|combo| {
        let mut keys: Vec<String> = combo
            .to_lowercase()
            .split('+')
            .map(str::to_string)
            .collect();
        // Off macOS the sheet shows `mod` as Ctrl, so that is what gets typed.
        if !mac && keys.iter().any(|key| key == "mod") {
            keys.push("ctrl".to_string());
        }
        typed.iter().all(|key| keys.contains(key))
    })
}

/// The glyph for one key token, or `None` for a literal key (`b` → `B`).
fn key_glyph(part: &str, mac: bool) -> Option<&'static str> {
    match part {
        "mod" => Some(if mac { "⌘" } else { "Ctrl" }),
        "ctrl" => Some(if mac { "⌃" } else { "Ctrl" }),
        "shift" => Some("⇧"),
        "alt" => Some(if mac { "⌥" } else { "Alt" }),
        "enter" => Some("↵"),
        "backspace" => Some("⌫"),
        "esc" => Some("Esc"),
        "up" => Some("↑"),
        "down" => Some("↓"),
        "left" => Some("←"),
        "right" => Some("→"),
        "f2" => Some("F2"),
        _ => None,
    }
}

/// Split a descriptor's `keys` into the caps the help sheet renders: space separates CHORDS
/// (`'esc esc'` = press it twice), `+` separates keys within one chord. Unknown tokens render
/// as-is, upper-cased for single letters — so a new binding needs no table entry to look right.
pub fn shortcut_chords(keys: &str) -> Vec<Vec<String>> {
    shortcut_chords_with_platform(keys, is_mac())
}

/// [`shortcut_chords`] with the platform forced (see [`shortcut_matches_with_platform`]).
pub fn shortcut_chords_with_platform(keys: &str, mac: bool) -> Vec<Vec<String>> {
    keys.split(' ')
        .map(|chord| {
            chord
                .split('+')
                .map(|part| match key_glyph(part, mac) {
                    Some(glyph) => glyph.to_string(),
                    // The original's `part.length === 1` is a UTF-16 code-unit count.
                    None if part.encode_utf16().count() == 1 => part.to_uppercase(),
                    None => part.to_string(),
                })
                .collect()
        })
        .collect()
}

/// A descriptor's `keys` as one menu hint: `mod+shift+m` → `⌘⇧M` (`Ctrl+⇧+M` off a Mac).
pub fn shortcut_hint(keys: &str) -> String {
    shortcut_hint_with_platform(keys, is_mac())
}

/// [`shortcut_hint`] with the platform forced (see [`shortcut_matches_with_platform`]).
pub fn shortcut_hint_with_platform(keys: &str, mac: bool) -> String {
    shortcut_chords_with_platform(keys, mac)
        .iter()
        .map(|chord| chord.join(if mac { "" } else { "+" }))
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------------------------
// Global chords and the key-event matcher
// ---------------------------------------------------------------------------------------------

/// The chords the global handler acts on, which an embedded editor must leave alone.
pub static GLOBAL_CHORDS: LazyLock<HashSet<String>> = LazyLock::new(|| {
    SHORTCUTS
        .iter()
        .filter_map(|descriptor| {
            let global = descriptor.global?;
            // Bare keys are scoped by the typing check at dispatch, and `inTyping: false`
            // bindings are list-only — neither is a chord the editor must leave alone.
            if global.trigger == ShortcutTrigger::Bare || global.in_typing == Some(false) {
                return None;
            }
            Some(global.chord())
        })
        .collect()
});

/// Whether `keys` is a [`GLOBAL_CHORDS`] member (normalising the spelling for you).
pub fn is_global_chord<I, S>(keys: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    GLOBAL_CHORDS.contains(&normalize_chord(keys))
}

/// The "open in a new window" chord — ⌘ (macOS) or Ctrl (Windows/Linux), no other modifier — on ↵
/// and on click alike. Shared by the note-list rows (⌘↵ / ⌘-click), the orb menu's recents +
/// "Open Folder…" items, and the ⌃R switcher, so the convention stays identical across every
/// surface (and Ctrl works off macOS). Shift is excluded so ⌘⇧↵ (the global new-note chord) still
/// bubbles.
pub fn is_open_in_new_window_chord(meta: bool, ctrl: bool, shift: bool, alt: bool) -> bool {
    (meta || ctrl) && !shift && !alt
}

/// One key press, structurally typed on the four modifier flags like the original's handler
/// (the app layer fills it from its native key event).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyPress {
    /// `event.key`: the produced character (`"j"`, `":"`, `"Backspace"`).
    pub key: String,
    /// `event.code`: the physical key (`"Semicolon"`), when the host reports one.
    pub code: Option<String>,
    pub meta: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Auto-repeat from a held key — a held key must fire an action only once.
    pub repeat: bool,
    /// Set when an editing surface already acted on the chord.
    pub default_prevented: bool,
}

impl KeyPress {
    /// A plain key press with no modifiers.
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            ..Self::default()
        }
    }

    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    pub fn with_meta(mut self) -> Self {
        self.meta = true;
        self
    }

    pub fn with_ctrl(mut self) -> Self {
        self.ctrl = true;
        self
    }

    pub fn with_shift(mut self) -> Self {
        self.shift = true;
        self
    }

    pub fn with_alt(mut self) -> Self {
        self.alt = true;
        self
    }

    pub fn with_repeat(mut self) -> Self {
        self.repeat = true;
        self
    }

    pub fn with_default_prevented(mut self) -> Self {
        self.default_prevented = true;
        self
    }
}

/// The non-key state the global handler consults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyContext {
    /// True while a typing surface (input / textarea / contenteditable) is focused.
    pub typing: bool,
    /// True while a modal dialog is open: it owns the keyboard.
    pub modal_open: bool,
    /// True in the desktop shell; desktop-only rows are inert in the browser build.
    pub desktop: bool,
}

impl Default for KeyContext {
    fn default() -> Self {
        Self {
            typing: false,
            modal_open: false,
            desktop: true,
        }
    }
}

/// Whether a binding matches this key press — the port of `useShortcuts.matchesChord`. A `Bare`
/// binding is the original's separate handler branch: plain `event.key` equality, no modifier
/// checks.
pub fn binding_matches(event: &KeyPress, binding: &GlobalBinding) -> bool {
    if binding.trigger == ShortcutTrigger::Bare {
        return event.key == binding.key;
    }
    // `Mod` accepts either command modifier; `Ctrl` is the Control key alone (a ⌘-chord must NOT
    // satisfy it — ⌃R and ⌘R are distinct on macOS).
    let modifier_ok = if binding.trigger == ShortcutTrigger::Mod {
        event.meta || event.ctrl
    } else {
        event.ctrl && !event.meta
    };
    // Prefer a physical-key (`event.code`) match when the binding specifies one; otherwise compare
    // `event.key` case-insensitively.
    let key_matches = match binding.code {
        Some(code) => event.code.as_deref() == Some(code),
        None => event.key.to_lowercase() == binding.key.to_lowercase(),
    };
    let shift_ok = if binding.shift {
        event.shift
    } else {
        !event.shift
    };
    let alt_ok = if binding.alt { event.alt } else { !event.alt };
    modifier_ok && shift_ok && alt_ok && key_matches
}

/// Resolve one key press to the global action it fires — the pure core of
/// `useShortcuts.tryHandle`.
///
/// The original walks the table twice (capture-phase bindings first, then bubble-phase ones);
/// no binding sets `capture` today, so a single table-order walk is equivalent. A modal dialog
/// owns the keyboard, an auto-repeat is ignored, and a chord the editor already handled (its
/// `defaultPrevented` flag) must not fire a global twin.
pub fn shortcut_action_for_key(event: &KeyPress, context: &KeyContext) -> Option<ShortcutAction> {
    if event.repeat || context.modal_open || event.default_prevented {
        return None;
    }
    for descriptor in &SHORTCUTS {
        let Some(binding) = descriptor.global else {
            continue;
        };
        if descriptor.desktop_only && !context.desktop {
            continue;
        }
        let allow_in_typing = binding
            .in_typing
            .unwrap_or(binding.trigger != ShortcutTrigger::Bare);
        if context.typing && !allow_in_typing {
            continue;
        }
        if binding_matches(event, &binding) {
            return Some(binding.action);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys column of the original `SHORTCUTS` array, in order.
    const EXPECTED_KEYS: [&str; 47] = [
        "up",
        "down",
        "mod+shift+j",
        "mod+shift+k",
        "mod+alt+[",
        "mod+alt+]",
        "enter",
        "mod+enter",
        "mod+enter",
        "mod+0",
        "esc",
        "esc esc",
        "mod+l",
        "mod+\\",
        "mod+shift+\\",
        "mod+'",
        "ctrl+r",
        "mod+shift+enter",
        "mod+n",
        "mod+shift+;",
        "mod+f",
        "mod+shift+p",
        "mod+shift+i",
        "f2",
        "mod+shift+m",
        "mod+d",
        "mod+shift+backspace",
        "/",
        "[[",
        "==",
        "mod+b",
        "mod+i",
        "mod+u",
        "mod+shift+s",
        "mod+e",
        "mod+k",
        "mod+alt+0",
        "shift+enter",
        "mod+a",
        "mod+]",
        "mod+c",
        "mod+shift+c",
        "mod+shift+v",
        "mod+up",
        "tab",
        "mod+/",
        "mod+,",
    ];

    fn matching(query: &str) -> Vec<&'static str> {
        SHORTCUTS
            .iter()
            .filter(|shortcut| shortcut_matches(shortcut, query))
            .map(|shortcut| shortcut.keys)
            .collect()
    }

    fn key(key: &str) -> KeyPress {
        KeyPress::new(key)
    }

    // ---- the table -------------------------------------------------------------------------

    #[test]
    fn shortcuts_table_mirrors_the_original_row_for_row() {
        assert_eq!(SHORTCUTS.len(), 47);
        let keys: Vec<&str> = SHORTCUTS.iter().map(|shortcut| shortcut.keys).collect();
        assert_eq!(keys, EXPECTED_KEYS.to_vec());
        assert_eq!(SHORTCUT_GROUPS.len(), 3);
        assert_eq!(
            SHORTCUT_GROUPS,
            [
                ShortcutGroup::Navigation,
                ShortcutGroup::Editing,
                ShortcutGroup::General
            ]
        );
    }

    #[test]
    fn groups_partition_the_table_in_sheet_order() {
        let count = |group: ShortcutGroup| {
            SHORTCUTS
                .iter()
                .filter(|shortcut| shortcut.group == group)
                .count()
        };
        assert_eq!(count(ShortcutGroup::Navigation), 16);
        assert_eq!(count(ShortcutGroup::Editing), 29);
        assert_eq!(count(ShortcutGroup::General), 2);
        assert_eq!(
            count(ShortcutGroup::Navigation)
                + count(ShortcutGroup::Editing)
                + count(ShortcutGroup::General),
            SHORTCUTS.len()
        );
    }

    #[test]
    fn desktop_only_rows_match_the_original() {
        let desktop_only: Vec<&str> = SHORTCUTS
            .iter()
            .filter(|shortcut| shortcut.desktop_only)
            .map(|shortcut| shortcut.keys)
            .collect();
        assert_eq!(desktop_only, vec!["mod+enter", "mod+0"]);
    }

    #[test]
    fn every_action_appears_in_the_table_and_round_trips_its_id() {
        assert_eq!(ShortcutAction::ALL.len(), 19);
        for action in ShortcutAction::ALL {
            assert!(
                SHORTCUTS.iter().any(|shortcut| shortcut
                    .global
                    .is_some_and(|global| global.action == *action)),
                "action `{}` has no global binding",
                action.as_str()
            );
            assert_eq!(ShortcutAction::parse(action.as_str()), Some(*action));
            let json = serde_json::to_string(action).unwrap();
            assert_eq!(json, format!("\"{}\"", action.as_str()));
            assert_eq!(
                serde_json::from_str::<ShortcutAction>(&json).unwrap(),
                *action
            );
        }
        assert_eq!(ShortcutAction::parse("nope"), None);
    }

    #[test]
    fn representative_rows_carry_the_original_description_and_binding() {
        let row = |keys: &str, description: &str| {
            SHORTCUTS
                .iter()
                .find(|shortcut| shortcut.keys == keys && shortcut.description == description)
                .unwrap_or_else(|| panic!("missing row {keys} / {description}"))
        };
        let back = row("mod+alt+[", "Go back (previously viewed note)");
        let global = back.global.unwrap();
        assert_eq!(back.action(), Some(ShortcutAction::HistoryBack));
        assert_eq!(global.trigger, ShortcutTrigger::Mod);
        assert_eq!(global.key, "[");
        assert_eq!(global.code, Some("BracketLeft"));
        assert!(global.alt);
        assert!(!global.shift);

        let create = row("mod+shift+enter", "New note");
        assert_eq!(create.global.unwrap().action, ShortcutAction::CreateNote);

        let rename = row("f2", "Rename selected note");
        let global = rename.global.unwrap();
        assert_eq!(global.trigger, ShortcutTrigger::Bare);
        assert_eq!(global.key, "F2");
        assert_eq!(global.in_typing, Some(true));

        let move_selected = row(
            "mod+shift+m",
            "Move selected note to a folder (from the list)",
        );
        assert_eq!(move_selected.global.unwrap().in_typing, Some(false));
    }

    // ---- shortcutMatches (ported from shortcutMatches.test.ts) -----------------------------

    #[test]
    fn finds_a_shortcut_by_what_it_does() {
        assert_eq!(matching("go back"), vec!["mod+alt+["]);
        assert!(matching("PREVIEW").contains(&"mod+shift+p"));
    }

    #[test]
    fn reads_a_chord_however_it_is_spelled() {
        for query in ["cmd+k", "cmd-k", "CMD K", "⌘K", "⌘k", "command+k", "mod+k"] {
            assert!(
                matching(query).contains(&"mod+k"),
                "query {query:?} should match mod+k"
            );
            assert!(
                !matching(query).contains(&"mod+b"),
                "query {query:?} should not match mod+b"
            );
        }
        assert_eq!(matching("⌘⇧;"), vec!["mod+shift+;"]);
        assert_eq!(matching("opt+cmd+["), vec!["mod+alt+["]);
        assert!(matching("ctrl-r").contains(&"ctrl+r"));
    }

    #[test]
    fn treats_a_modifier_alone_as_a_key() {
        let with_option = matching("⌥");
        assert!(!with_option.is_empty());
        assert!(with_option.iter().all(|keys| keys.contains("alt")));
    }

    #[test]
    fn off_macos_the_mod_chord_is_typed_as_ctrl() {
        let row = SHORTCUTS
            .iter()
            .find(|shortcut| shortcut.keys == "mod+k")
            .unwrap();
        // On a Mac `ctrl+k` is a different chord (⌃K); elsewhere the sheet shows `Ctrl` for `mod`,
        // so that is what gets typed.
        assert!(!shortcut_matches_with_platform(row, "ctrl+k", true));
        assert!(shortcut_matches_with_platform(row, "ctrl+k", false));
    }

    #[test]
    fn keeps_everything_for_an_empty_query() {
        assert_eq!(matching("  ").len(), SHORTCUTS.len());
        assert_eq!(matching("").len(), SHORTCUTS.len());
    }

    #[test]
    fn filters_like_the_shortcuts_dialog() {
        // From ShortcutsDialog.test.tsx: `cmd-k` keeps the Link row and drops the preview toggle.
        assert!(matching("cmd-k").contains(&"mod+k"));
        assert!(!matching("cmd-k").contains(&"mod+shift+p"));
        assert_eq!(matching("go back"), vec!["mod+alt+["]);
        assert!(matching("nothing like this").is_empty());
    }

    #[test]
    fn a_bare_letter_is_a_word_not_a_key() {
        // A single letter would otherwise match every chord containing it; it only matches
        // descriptions (`j` still finds "Preview next note (or j)").
        let j = matching("j");
        assert!(j.contains(&"down"));
        assert!(
            !j.contains(&"mod+shift+j"),
            "bare `j` must not match the chord"
        );
        // Same for a digit: no description mentions `0`, so nothing matches (it would otherwise
        // list both ⌘0 and ⌘⌥0).
        assert!(matching("0").is_empty());
        // A word match still works: `bold` is a description word.
        assert_eq!(matching("bold"), vec!["mod+b"]);
    }

    #[test]
    fn matched_word_prefixes_need_not_cover_the_whole_description() {
        // `preview` matches every row whose description contains that word.
        assert!(matching("preview").contains(&"up"));
        assert!(matching("preview").contains(&"down"));
        assert!(matching("preview").contains(&"mod+shift+p"));
    }

    // ---- normalizeChord / GLOBAL_CHORDS ---------------------------------------------------

    #[test]
    fn normalize_chord_canonicalises_spelling_and_order() {
        assert_eq!(normalize_chord(["mod", "/"]), "/+mod");
        assert_eq!(normalize_chord(["Mod", "Shift", "\\"]), "\\+mod+shift");
        assert_eq!(normalize_chord(["⌘", "⇧", "\\"]), "\\+mod+shift");
        assert_eq!(normalize_chord(["cmd", "k"]), "k+mod");
        assert_eq!(normalize_chord(["⌥", "⌘", "["]), "[+alt+mod");
        assert_eq!(normalize_chord(["Meta", "Return"]), "enter+mod");
        assert_eq!(normalize_chord(Vec::<String>::new()), "");
    }

    #[test]
    fn global_chords_hold_the_chords_the_handler_fires_while_typing() {
        assert!(is_global_chord(["mod", "/"]));
        assert!(is_global_chord(["Mod", "Shift", "\\"]));
        assert!(!is_global_chord(["mod", "shift", "m"])); // inTyping: false
        assert!(!is_global_chord(["F2"])); // bare trigger
        assert!(GLOBAL_CHORDS.contains(&normalize_chord(["mod", "n"])));
    }

    // ---- shortcutChords / shortcutHint ----------------------------------------------------

    #[test]
    fn renders_chords_as_mac_caps() {
        assert_eq!(
            shortcut_chords_with_platform("mod+shift+]", true),
            vec![vec!["⌘".to_string(), "⇧".to_string(), "]".to_string()]]
        );
        assert_eq!(
            shortcut_chords_with_platform("esc esc", true),
            vec![vec!["Esc".to_string()], vec!["Esc".to_string()]]
        );
        assert_eq!(
            shortcut_chords_with_platform("ctrl+r", true),
            vec![vec!["⌃".to_string(), "R".to_string()]]
        );
        assert_eq!(
            shortcut_chords_with_platform("mod+alt+[", true),
            vec![vec!["⌘".to_string(), "⌥".to_string(), "[".to_string()]]
        );
        assert_eq!(
            shortcut_chords_with_platform("mod+backspace", true),
            vec![vec!["⌘".to_string(), "⌫".to_string()]]
        );
        assert_eq!(
            shortcut_chords_with_platform("shift+enter", true),
            vec![vec!["⇧".to_string(), "↵".to_string()]]
        );
        assert_eq!(
            shortcut_chords_with_platform("mod+up", true),
            vec![vec!["⌘".to_string(), "↑".to_string()]]
        );
        // Unknown tokens render as-is; single letters are upper-cased.
        assert_eq!(
            shortcut_chords_with_platform("mod+0", true),
            vec![vec!["⌘".to_string(), "0".to_string()]]
        );
        assert_eq!(
            shortcut_chords_with_platform("tab", true),
            vec![vec!["tab".to_string()]]
        );
    }

    #[test]
    fn renders_chords_as_ctrl_caps_off_macos() {
        assert_eq!(
            shortcut_chords_with_platform("mod+shift+m", false),
            vec![vec!["Ctrl".to_string(), "⇧".to_string(), "M".to_string()]]
        );
        assert_eq!(
            shortcut_chords_with_platform("ctrl+r", false),
            vec![vec!["Ctrl".to_string(), "R".to_string()]]
        );
        assert_eq!(
            shortcut_chords_with_platform("mod+alt+[", false),
            vec![vec!["Ctrl".to_string(), "Alt".to_string(), "[".to_string()]]
        );
    }

    #[test]
    fn hints_join_the_caps_the_way_the_menus_show_them() {
        assert_eq!(shortcut_hint_with_platform("mod+shift+m", true), "⌘⇧M");
        assert_eq!(
            shortcut_hint_with_platform("mod+shift+m", false),
            "Ctrl+⇧+M"
        );
        assert_eq!(shortcut_hint_with_platform("mod+\\", true), "⌘\\");
        assert_eq!(shortcut_hint_with_platform("mod+shift+\\", true), "⌘⇧\\");
        assert_eq!(shortcut_hint_with_platform("ctrl+r", true), "⌃R");
        assert_eq!(shortcut_hint_with_platform("esc esc", true), "Esc Esc");
        assert_eq!(shortcut_hint_with_platform("mod+alt+[", true), "⌘⌥[");
        assert_eq!(shortcut_hint_with_platform("mod+,", true), "⌘,");
        // The same helpers are reachable off a descriptor.
        let settings = SHORTCUTS
            .iter()
            .find(|shortcut| shortcut.keys == "mod+,")
            .unwrap();
        assert_eq!(settings.hint(), shortcut_hint("mod+,"));
        assert_eq!(settings.display_keys(), shortcut_hint("mod+,"));
        assert_eq!(settings.chords(), shortcut_chords("mod+,"));
        assert_eq!(settings.action(), Some(ShortcutAction::OpenSettings));
    }

    #[test]
    fn platform_helpers_agree_with_the_compiled_platform() {
        // The native app is macOS; the public helpers follow the build target.
        if is_mac() {
            assert_eq!(shortcut_hint("mod+shift+m"), "⌘⇧M");
        } else {
            assert_eq!(shortcut_hint("mod+shift+m"), "Ctrl+⇧+M");
        }
    }

    // ---- isOpenInNewWindowChord -----------------------------------------------------------

    #[test]
    fn open_in_new_window_chord_is_mod_enter_without_extra_modifiers() {
        assert!(is_open_in_new_window_chord(true, false, false, false));
        assert!(is_open_in_new_window_chord(false, true, false, false));
        assert!(is_open_in_new_window_chord(true, true, false, false));
        // Shift is excluded so ⌘⇧↵ (new note) still bubbles.
        assert!(!is_open_in_new_window_chord(true, false, true, false));
        assert!(!is_open_in_new_window_chord(true, false, false, true));
        assert!(!is_open_in_new_window_chord(false, false, false, false));
    }

    // ---- the global handler (ported from useShortcuts.test.tsx) ---------------------------

    /// Dispatch one event with default context.
    fn action(event: KeyPress) -> Option<ShortcutAction> {
        shortcut_action_for_key(&event, &KeyContext::default())
    }

    #[test]
    fn selects_the_next_note_on_ctrl_shift_j() {
        assert_eq!(
            action(key("j").with_ctrl().with_shift()),
            Some(ShortcutAction::SelectNextNote)
        );
    }

    #[test]
    fn does_not_fire_global_chords_while_a_modal_dialog_is_open() {
        let context = KeyContext {
            modal_open: true,
            ..KeyContext::default()
        };
        assert_eq!(
            shortcut_action_for_key(&key("n").with_ctrl(), &context),
            None
        );
        assert_eq!(
            shortcut_action_for_key(&key("Backspace").with_ctrl().with_shift(), &context),
            None
        );
    }

    #[test]
    fn selects_the_previous_note_on_ctrl_shift_k() {
        assert_eq!(
            action(key("k").with_ctrl().with_shift()),
            Some(ShortcutAction::SelectPrevNote)
        );
    }

    #[test]
    fn leaves_the_bare_mod_chords_to_the_body() {
        // ⌘K makes a link in the editor; ⌘J is the editor's chord too.
        assert_eq!(action(key("k").with_meta()), None);
        assert_eq!(action(key("j").with_meta()), None);
    }

    #[test]
    fn goes_back_and_forward_in_history_by_physical_key() {
        // ⌥ REWRITES the character on macOS — ⌥[ is “ and ⌥] is ‘ — so only the code matches.
        assert_eq!(
            action(key("“").with_code("BracketLeft").with_meta().with_alt()),
            Some(ShortcutAction::HistoryBack)
        );
        assert_eq!(
            action(key("‘").with_code("BracketRight").with_meta().with_alt()),
            Some(ShortcutAction::HistoryForward)
        );
    }

    #[test]
    fn leaves_plain_mod_bracket_chords_to_the_editor() {
        assert_eq!(action(key("[").with_code("BracketLeft").with_meta()), None);
        assert_eq!(action(key("]").with_code("BracketRight").with_meta()), None);
    }

    #[test]
    fn does_not_fire_a_non_alt_binding_when_option_is_held() {
        assert_eq!(action(key("j").with_meta().with_shift().with_alt()), None);
    }

    #[test]
    fn still_goes_back_while_typing_in_an_input() {
        let context = KeyContext {
            typing: true,
            ..KeyContext::default()
        };
        assert_eq!(
            shortcut_action_for_key(
                &key("“").with_code("BracketLeft").with_meta().with_alt(),
                &context
            ),
            Some(ShortcutAction::HistoryBack)
        );
    }

    #[test]
    fn creates_a_note_on_ctrl_shift_enter_and_ctrl_n_but_not_ctrl_enter() {
        assert_eq!(
            action(key("Enter").with_ctrl().with_shift()),
            Some(ShortcutAction::CreateNote)
        );
        assert_eq!(action(key("Enter").with_ctrl()), None);
        assert_eq!(
            action(key("n").with_ctrl()),
            Some(ShortcutAction::CreateNote)
        );
    }

    #[test]
    fn focuses_search_on_ctrl_l_even_while_typing() {
        assert_eq!(
            action(key("l").with_ctrl()),
            Some(ShortcutAction::FocusSearch)
        );
        let context = KeyContext {
            typing: true,
            ..KeyContext::default()
        };
        assert_eq!(
            shortcut_action_for_key(&key("l").with_ctrl(), &context),
            Some(ShortcutAction::FocusSearch)
        );
    }

    #[test]
    fn toggles_editor_mode_on_the_physical_semicolon_key() {
        // A real ⌘⇧; keydown reports key ':' but code 'Semicolon'.
        assert_eq!(
            action(key(":").with_code("Semicolon").with_meta().with_shift()),
            Some(ShortcutAction::ToggleEditorMode)
        );
    }

    #[test]
    fn mod_slash_opens_help_not_the_block_menu() {
        assert_eq!(action(key("/").with_meta()), Some(ShortcutAction::OpenHelp));
        // Even while typing in an input (chords act regardless of focus).
        let context = KeyContext {
            typing: true,
            ..KeyContext::default()
        };
        assert_eq!(
            shortcut_action_for_key(&key("/").with_meta(), &context),
            Some(ShortcutAction::OpenHelp)
        );
    }

    #[test]
    fn toggles_preview_on_mod_shift_p_only() {
        assert_eq!(
            action(key("p").with_meta().with_shift()),
            Some(ShortcutAction::TogglePreview)
        );
        assert_eq!(action(key("p").with_meta()), None);
    }

    #[test]
    fn moves_the_selected_note_on_mod_shift_m_but_not_while_typing() {
        assert_eq!(
            action(key("M").with_meta().with_shift()),
            Some(ShortcutAction::MoveSelected)
        );
        // inTyping:false scopes it to the list — the chord is a typing chord in the editor.
        let context = KeyContext {
            typing: true,
            ..KeyContext::default()
        };
        assert_eq!(
            shortcut_action_for_key(&key("M").with_meta().with_shift(), &context),
            None
        );
    }

    #[test]
    fn duplicates_the_selected_note_on_mod_d() {
        assert_eq!(
            action(key("d").with_meta()),
            Some(ShortcutAction::DuplicateSelected)
        );
    }

    #[test]
    fn deletes_the_selected_note_on_mod_shift_backspace_only() {
        assert_eq!(
            action(key("Backspace").with_meta().with_shift()),
            Some(ShortcutAction::DeleteSelected)
        );
        assert_eq!(action(key("Backspace").with_meta()), None);
    }

    #[test]
    fn ignores_auto_repeat_so_a_held_key_fires_once() {
        assert_eq!(
            action(key("j").with_ctrl().with_shift()),
            Some(ShortcutAction::SelectNextNote)
        );
        assert_eq!(
            action(key("j").with_ctrl().with_shift().with_repeat()),
            None
        );
    }

    #[test]
    fn ignores_a_chord_the_editor_already_handled() {
        assert_eq!(action(key("d").with_meta().with_default_prevented()), None);
    }

    #[test]
    fn renames_on_bare_f2_even_while_typing() {
        assert_eq!(action(key("F2")), Some(ShortcutAction::RenameSelected));
        let context = KeyContext {
            typing: true,
            ..KeyContext::default()
        };
        assert_eq!(
            shortcut_action_for_key(&key("F2"), &context),
            Some(ShortcutAction::RenameSelected)
        );
    }

    #[test]
    fn toggles_the_sidebar_on_ctrl_backslash_even_while_typing() {
        assert_eq!(
            action(key("\\").with_ctrl()),
            Some(ShortcutAction::ToggleSidebar)
        );
        let context = KeyContext {
            typing: true,
            ..KeyContext::default()
        };
        assert_eq!(
            shortcut_action_for_key(&key("\\").with_ctrl(), &context),
            Some(ShortcutAction::ToggleSidebar)
        );
    }

    #[test]
    fn toggles_the_folder_rail_on_mod_shift_backslash_by_physical_key() {
        // A real ⌘⇧\ keydown reports key '|' but code 'Backslash'; ⌘\ (the whole panel) must not fire.
        assert_eq!(
            action(key("|").with_code("Backslash").with_meta().with_shift()),
            Some(ShortcutAction::ToggleFolderRail)
        );
        // Without shift the plain toggle matches instead.
        assert_eq!(
            action(key("\\").with_code("Backslash").with_ctrl()),
            Some(ShortcutAction::ToggleSidebar)
        );
    }

    #[test]
    fn peeks_the_sidebar_on_ctrl_apostrophe() {
        assert_eq!(
            action(key("'").with_ctrl()),
            Some(ShortcutAction::PeekSidebar)
        );
    }

    #[test]
    fn opens_the_workspace_switcher_on_control_r_only() {
        assert_eq!(
            action(key("r").with_code("KeyR").with_ctrl()),
            Some(ShortcutAction::OpenWorkspaces)
        );
        // ⌘R and ⌘⌃R are different chords: the trigger means Control alone.
        assert_eq!(action(key("r").with_code("KeyR").with_meta()), None);
        assert_eq!(
            action(key("r").with_code("KeyR").with_meta().with_ctrl()),
            None
        );
        // Still works while typing (VS Code-style).
        let context = KeyContext {
            typing: true,
            ..KeyContext::default()
        };
        assert_eq!(
            shortcut_action_for_key(&key("r").with_code("KeyR").with_ctrl(), &context),
            Some(ShortcutAction::OpenWorkspaces)
        );
    }

    #[test]
    fn desktop_only_rows_are_inert_off_the_desktop_shell() {
        // No current global binding is desktop-only, but the loop must skip such rows.
        let context = KeyContext {
            desktop: false,
            ..KeyContext::default()
        };
        // Sanity: a normal binding still resolves.
        assert_eq!(
            shortcut_action_for_key(&key("/").with_meta(), &context),
            Some(ShortcutAction::OpenHelp)
        );
    }
}

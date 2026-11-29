//! Clipboard transport contract + the pure text helpers the clipboard paths use — a Rust
//! counterpart of `src/clipboard.ts`.
//!
//! The original module is deliberately small: [`read_clipboard_text`] / [`write_clipboard_text`]
//! select the Tauri plugin or the browser Clipboard API and turn every failure into a rejected
//! promise instead of a synchronous throw (the call sites are `read().then(…).catch(toast)`, so a
//! throw would escape before the catch was attached). A native app owns the platform clipboard
//! itself, so the transport lives in the app layer and this module keeps the same *contract* as the
//! [`Clipboard`] trait — always `Result`, never a panic — plus the clipboard-specific pure helpers:
//! paste normalisation and the `[[wiki link]]` copy text.

use thiserror::Error;

/// Why a clipboard read/write failed. The original rejected its promise; callers show a toast.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ClipboardError {
    /// No clipboard API at all — the original's "no secure context" case.
    #[error("clipboard unavailable: {0}")]
    Unavailable(String),
    /// The platform clipboard rejected the operation.
    #[error("clipboard operation failed: {0}")]
    Failed(String),
}

impl ClipboardError {
    /// There is no clipboard to talk to (the original's `navigator.clipboard` is undefined case).
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::Unavailable(message.into())
    }

    /// The clipboard exists but the read/write failed.
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed(message.into())
    }
}

/// Result of a clipboard operation; the error is always reportable to the user.
pub type ClipboardResult<T> = Result<T, ClipboardError>;

/// The platform clipboard, implemented by the app layer (native shell / OS clipboard APIs).
///
/// Both methods must return `Err` rather than panic for any failure: every caller is a chord
/// handler that reports the error as a toast, and a panic would take the window down instead.
pub trait Clipboard {
    /// Read the clipboard as text.
    fn read_text(&self) -> ClipboardResult<String>;

    /// Replace the clipboard with `text` (exactly as given — no formatting conversion).
    fn write_text(&self, text: &str) -> ClipboardResult<()>;
}

/// Read clipboard text through the platform backend (mirror of `readClipboardText`).
pub fn read_clipboard_text(clipboard: &dyn Clipboard) -> ClipboardResult<String> {
    clipboard.read_text()
}

/// Write clipboard text through the platform backend (mirror of `writeClipboardText`).
pub fn write_clipboard_text(clipboard: &dyn Clipboard, text: &str) -> ClipboardResult<()> {
    clipboard.write_text(text)
}

/// The text a note's "copy link" action puts on the clipboard: its `[[Title]]` wiki link.
///
/// This is the only clipboard text the app formats itself (`Workspace.tsx`'s
/// `writeClipboardText(\`[[${target}]]\`)`) — the *target* resolution stays in
/// [`crate::wiki_links`].
pub fn wiki_link_clipboard_text(target: &str) -> String {
    format!("[[{target}]]")
}

/// Normalise a pasted plain-text payload: CRLF and lone CR become LF, exactly like the editor's
/// paste path (`text.replace(/\r\n?/g, '\n')`). Markdown-looking text is not rewritten — the source
/// editor pastes it literally.
pub fn normalize_pasted_text(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// A request-recording stand-in for the platform clipboard.
    struct FakeClipboard {
        read: ClipboardResult<String>,
        write: ClipboardResult<()>,
        written: RefCell<Vec<String>>,
        reads: Cell<usize>,
        writes: Cell<usize>,
    }

    impl FakeClipboard {
        fn new(read: ClipboardResult<String>, write: ClipboardResult<()>) -> Self {
            Self {
                read,
                write,
                written: RefCell::new(Vec::new()),
                reads: Cell::new(0),
                writes: Cell::new(0),
            }
        }
    }

    impl Clipboard for FakeClipboard {
        fn read_text(&self) -> ClipboardResult<String> {
            self.reads.set(self.reads.get() + 1);
            self.read.clone()
        }

        fn write_text(&self, text: &str) -> ClipboardResult<()> {
            self.writes.set(self.writes.get() + 1);
            self.written.borrow_mut().push(text.to_string());
            self.write.clone()
        }
    }

    fn ok_native(text: &str) -> FakeClipboard {
        FakeClipboard::new(Ok(text.to_string()), Ok(()))
    }

    // ---- the transport contract (ported from clipboard.test.ts) ---------------------------

    #[test]
    fn uses_native_text_access_in_the_shell() {
        let clipboard = ok_native("**native**");
        assert_eq!(read_clipboard_text(&clipboard).as_deref(), Ok("**native**"));
        assert_eq!(write_clipboard_text(&clipboard, "plain"), Ok(()));
        // The exact text is written: the clipboard layer never rewrites the payload.
        assert_eq!(clipboard.written.borrow().as_slice(), ["plain".to_string()]);
    }

    #[test]
    fn calls_the_backend_immediately_within_the_caller() {
        // The browser read has to happen inside the user gesture; the wrapper must not defer it.
        let clipboard = ok_native("**web**");
        let result = read_clipboard_text(&clipboard);
        assert_eq!(clipboard.reads.get(), 1);
        assert_eq!(result.as_deref(), Ok("**web**"));

        let writing = write_clipboard_text(&clipboard, "plain");
        assert_eq!(clipboard.writes.get(), 1);
        assert_eq!(writing, Ok(()));
    }

    #[test]
    fn propagates_native_failures_for_the_editor_to_report() {
        let clipboard = FakeClipboard::new(Err(ClipboardError::failed("unavailable")), Ok(()));
        let error = read_clipboard_text(&clipboard).unwrap_err();
        assert_eq!(error, ClipboardError::failed("unavailable"));
        assert_eq!(error.to_string(), "clipboard operation failed: unavailable");
    }

    #[test]
    fn propagates_write_failures_too() {
        let clipboard = FakeClipboard::new(
            Ok("stale".to_string()),
            Err(ClipboardError::failed("denied")),
        );
        assert_eq!(
            write_clipboard_text(&clipboard, "plain"),
            Err(ClipboardError::failed("denied"))
        );
    }

    #[test]
    fn rejects_rather_than_throwing_when_there_is_no_clipboard_api() {
        // Outside a secure context there is no clipboard at all. In Rust that is an `Err`, so a
        // `?`/`match` in the chord handler reports a toast instead of unwinding the window.
        let clipboard = FakeClipboard::new(
            Err(ClipboardError::unavailable("no navigator.clipboard")),
            Err(ClipboardError::unavailable("no navigator.clipboard")),
        );
        assert!(read_clipboard_text(&clipboard).is_err());
        assert!(write_clipboard_text(&clipboard, "plain").is_err());
        assert_eq!(
            read_clipboard_text(&clipboard),
            Err(ClipboardError::unavailable("no navigator.clipboard"))
        );
    }

    #[test]
    fn error_messages_name_the_failure_kind() {
        assert_eq!(
            ClipboardError::unavailable("no API").to_string(),
            "clipboard unavailable: no API"
        );
        assert_eq!(
            ClipboardError::failed("denied").to_string(),
            "clipboard operation failed: denied"
        );
    }

    // ---- pure helpers ---------------------------------------------------------------------

    #[test]
    fn wiki_link_copy_text_wraps_the_target_in_brackets() {
        assert_eq!(wiki_link_clipboard_text("Plan"), "[[Plan]]");
        assert_eq!(wiki_link_clipboard_text("Work/Plan"), "[[Work/Plan]]");
        assert_eq!(
            wiki_link_clipboard_text("Meeting: notes"),
            "[[Meeting: notes]]"
        );
        assert_eq!(wiki_link_clipboard_text(""), "[[]]");
    }

    #[test]
    fn normalises_crlf_and_lone_cr_to_lf() {
        assert_eq!(normalize_pasted_text("a\r\nb"), "a\nb");
        assert_eq!(normalize_pasted_text("a\rb"), "a\nb");
        assert_eq!(normalize_pasted_text("a\r\nb\rc\nd"), "a\nb\nc\nd");
        assert_eq!(normalize_pasted_text("already\nlf\n"), "already\nlf\n");
        // Nothing else is rewritten: Markdown / rich text look-alikes paste literally.
        let markdown = "**bold** [link](https://example.com)\n\n- item\n";
        assert_eq!(normalize_pasted_text(markdown), markdown);
        assert_eq!(normalize_pasted_text(""), "");
    }
}

//! What the Vim engine asks of the editor tab that hosts it

#![forbid(unsafe_code)]

use std::ffi::c_int;

/// How the view scrolls around the cursor
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ScrollCursor {
    CursorCenter,
    CursorTop,
    CursorBottom,
    Lines,
}

/// The mode of the Vim engine
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VimMode {
    #[default]
    Normal,
    Insert,
    Replace,
    Visual,
    VisualLine,
    VisualBlock,
    Cmdline,
    OperatorPending,
}

/// What the engine asks of its host (the editor tab). Each method has a
/// default: the host does not do it. The engine calls them while it runs,
/// so a host may call back into the engine.
pub trait VimHost {
    /// A message in the command line area (error: the command failed)
    fn message(&self, _text: &[u8], _error: bool) {}
    /// Mode, pending keys or recording changed
    fn state_changed(&self) {}
    /// Open the host's command line with prompt (':' '/' '?') and text;
    /// false: the host has none (the engine reads the keys itself)
    fn cmdline_open(&self, _prompt: u32, _text: &[u8]) -> bool {
        false
    }
    /// The cursor of that command line goes back n characters
    fn cmdline_left(&self, _n: c_int) {}
    /// Keys that may start a mapping wait (or no longer): call
    /// vim_engine_map::map_timeout() after 'timeoutlen'
    fn map_wait(&self, _on: bool) {}
    /// An Ex command the engine does not know: None when the host has no
    /// commands, else Some((handled, error message if want_err; empty: the
    /// host showed it))
    fn ex_command(&self, _name: &[u8], _bang: bool, _args: &[u8], _want_err: bool) -> Option<(bool, Option<Vec<u8>>)> {
        None
    }
    /// Write the lines l1 to l2 (from 0), a part of the text, into the file
    /// name (empty: none given); the error message
    fn write_lines(&self, _l1: c_int, _l2: c_int, _name: &[u8], _bang: bool) -> Result<(), Vec<u8>> {
        Err(b"E492: Not an editor command".to_vec())
    }
    /// Scroll the view (VIM_SCROLL_*; lines for ScrollCursor::Lines)
    fn scroll(&self, _how: ScrollCursor, _lines: c_int) {}
    /// The first and last lines on screen (None: unknown)
    fn visible_lines(&self) -> Option<(c_int, c_int)> {
        None
    }
    /// Put text on the system clipboard
    fn clipboard_set(&self, _text: &[u8]) {}
    /// The file name ("%" register, Ctrl-G), None when there is none
    fn file_name(&self) -> Option<Vec<u8>> {
        None
    }
    /// Look up the definition (or declaration) of word; false: no lookup
    fn goto_definition(&self, _word: &[u8], _declaration: bool) -> bool {
        false
    }
    /// Go back (older) or forward in the history across files
    fn jump_history(&self, _older: bool) -> bool {
        false
    }
    /// Show help on word (K)
    fn keyword_help(&self, _word: &[u8]) -> bool {
        false
    }
    /// Show the references of the word under the cursor (gr)
    fn references(&self) -> bool {
        false
    }
    /// Go to the next (or previous) diagnostic (]d [d)
    fn diagnostic_step(&self, _next: bool) -> bool {
        false
    }
    /// Move it to the bracket matching the one at it (%)
    fn match_pair(&self, _it: &mut gtk4::TextIter) -> bool {
        false
    }
    /// Select the syntax node around the selection (grow) or back (an / in)
    fn select_node(&self, _grow: bool, _count: c_int) -> bool {
        false
    }
    /// Go to the implementations (or the type definition) (gi gy)
    fn goto_implementation(&self, _type_definition: bool) -> bool {
        false
    }
    /// Show a file at a line (byte index), for a mark set in it
    fn jump_file(&self, _path: &[u8], _line: c_int, _index: c_int) -> bool {
        false
    }
    /// Open the completion list of the language at the cursor (Ctrl+X Ctrl+O)
    fn complete(&self) -> bool {
        false
    }
    /// Open a file named in the text, from the folder of this one; at a line
    /// (from 1), else where its tab is. false: not found
    fn open_file(&self, _name: &[u8], _line: Option<c_int>) -> bool {
        false
    }
    /// Lines commented, or uncommented when all are (None: the comments of the
    /// file are not known)
    fn toggle_comment(&self, _text: &[u8]) -> Option<Vec<u8>> {
        None
    }
    /// The mark of a line comment in the file, empty when its language has
    /// none (None: prose, not code)
    fn comment_mark(&self) -> Option<Vec<u8>> {
        None
    }
    /// A fold command (z + command)
    fn fold(&self, _command: u32) -> bool {
        false
    }
}

/// The host of an engine that has none
pub struct NoHost;
impl VimHost for NoHost {}

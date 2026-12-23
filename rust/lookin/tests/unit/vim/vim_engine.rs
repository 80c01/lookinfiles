//! The Vim engine (vim_engine*.rs) on a headless GtkTextBuffer. Texts mark
//! the cursor with '|'. Keys use Vim notation (<Esc>, <CR>, <C-v>...) and
//! are typed "live": keys the engine leaves to the text view are inserted
//! the way GtkTextView would.

use crate::support::{cstr, owned, Suite};
use glib::ffi::g_test_fail;
use gtk4::ffi::{
    gtk_text_buffer_backspace, gtk_text_buffer_begin_user_action, gtk_text_buffer_delete_interactive, gtk_text_buffer_end_user_action,
    gtk_text_buffer_get_bounds, gtk_text_buffer_get_end_iter, gtk_text_buffer_get_insert, gtk_text_buffer_get_iter_at_line_offset,
    gtk_text_buffer_get_iter_at_mark, gtk_text_buffer_get_iter_at_offset, gtk_text_buffer_get_modified, gtk_text_buffer_get_text,
    gtk_text_buffer_insert, gtk_text_buffer_insert_interactive_at_cursor, gtk_text_buffer_new, gtk_text_buffer_place_cursor,
    gtk_text_buffer_select_range, gtk_text_buffer_set_enable_undo, gtk_text_buffer_set_modified, gtk_text_buffer_set_text,
    gtk_text_iter_forward_char, gtk_text_iter_get_line, gtk_text_iter_get_offset, GtkTextBuffer, GtkTextIter,
};
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use lookin::vim::vim_engine::{self as engine, VimEngine, VimHost, VimOptions};
use lookin::vim::vim_engine_ex::{cmdline_cancel, cmdline_history, cmdline_matches};
use lookin::vim::vim_engine_state::{clipboard_changed, register};
use lookin::vim::vim_engine_visual::{select as engine_select, selection};
use std::rc::Rc;
use lookin::vim::vim_keys::{ctrl, from_notation, KEY_BS as VIM_KEY_BS, KEY_DEL as VIM_KEY_DEL, KEY_TAB as VIM_KEY_TAB};
use std::cell::RefCell;
use std::ffi::{c_int, CStr};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "vim_engine",
    display: false,
    cases: &[
        ("motions", motions),
        ("delete_change", delete_change),
        ("insert", insert),
        ("dot_repeat", dot_repeat),
        ("yank_put", yank_put),
        ("registers_clipboard", registers_clipboard),
        ("visual", visual),
        ("case_indent_format", case_indent_format),
        ("undo", undo),
        ("undo_outside_changes", undo_outside_changes),
        ("undo_saved_state", undo_saved_state),
        ("marks_jumps", marks_jumps),
        ("host_navigation", host_navigation),
        ("search", search),
        ("macros", macros),
        ("ex", ex),
        ("substitute_confirm", substitute_confirm),
        ("ex_bar", ex_bar),
        ("write_range", write_range),
        ("ex_errors_and_host", ex_errors_and_host),
        ("cmdline_history_completion", cmdline_history_completion),
        ("modes_and_labels", modes_and_labels),
        ("scrolling_keys", scrolling_keys),
        ("fold_commands", fold_commands),
        ("select_node", select_node),
        ("goto_implementation", goto_implementation),
    ],
    ..Suite::BASE
};

// VimMode of vim/vim_engine.rs
use lookin::vim::vim_engine::{VIM_MODE_NORMAL, VIM_MODE_OPERATOR_PENDING};

/// VIM_KEY_IS_SPECIAL() of vim/vim_keys.rs
fn is_special(k: u32) -> bool {
    (0xE000..0xE200).contains(&k)
}

/// What the host callbacks record (RefCells: the engine calls back through
/// a pointer while the case holds the Host)
struct Host {
    messages: RefCell<String>,
    clipboard: RefCell<String>,
    ex: RefCell<String>,
    first: c_int,
    last: c_int, // visible lines
}

fn text_of(b: &[u8]) -> &str {
    std::str::from_utf8(b).unwrap_or("")
}

impl VimHost for Host {
    fn message(&self, text: &[u8], error: bool) {
        self.messages.borrow_mut().push_str(&format!("{}{}\n", if error { "E:" } else { "" }, text_of(text)));
    }
    fn ex_command(&self, name: &[u8], bang: bool, args: &[u8], _want_err: bool) -> Option<(bool, Option<Vec<u8>>)> {
        let (name, args) = (text_of(name), text_of(args));
        self.ex.borrow_mut().push_str(&format!("{}{} {};", name, if bang { "!" } else { "" }, args));
        Some((name != "set" || args == "number", None))
    }
    fn write_lines(&self, l1: c_int, l2: c_int, name: &[u8], bang: bool) -> Result<(), Vec<u8>> {
        self.ex.borrow_mut().push_str(&format!("write{} {l1}-{l2} {};", if bang { "!" } else { "" }, text_of(name)));
        if name.is_empty() { Err(b"E140".to_vec()) } else { Ok(()) }
    }
    fn visible_lines(&self) -> Option<(c_int, c_int)> {
        Some((self.first, self.last))
    }
    fn clipboard_set(&self, text: &[u8]) {
        *self.clipboard.borrow_mut() = text_of(text).to_string();
    }
    /// Every fold command is logged in ex; zk finds no fold
    fn fold(&self, command: u32) -> bool {
        self.ex.borrow_mut().push_str(&format!("fold:{};", char::from_u32(command & 0xFF).unwrap()));
        command != 'k' as u32
    }
    fn select_node(&self, grow: bool, count: c_int) -> bool {
        self.ex.borrow_mut().push_str(&format!("node:{}{};", if grow { 'a' } else { 'i' }, count));
        grow
    }
    fn goto_implementation(&self, type_definition: bool) -> bool {
        self.ex.borrow_mut().push_str(&format!("goto:{};", if type_definition { 'y' } else { 'i' }));
        type_definition // gi: not a code file
    }
    fn file_name(&self) -> Option<Vec<u8>> {
        Some(b"test.txt".to_vec())
    }
}

struct Fixture {
    buf: *mut GtkTextBuffer,
    e: Rc<VimEngine>,
    host: Rc<Host>,
}

fn new_iter() -> GtkTextIter {
    // SAFETY: a plain struct, set by GTK before use
    unsafe { std::mem::zeroed() }
}

/// The engine on a buffer of ours, asking host
fn engine_new(buf: *mut GtkTextBuffer, host: Rc<dyn VimHost>) -> Rc<VimEngine> {
    // SAFETY: a live buffer (a GObject: no floating reference)
    let b: gtk4::TextBuffer = unsafe { from_glib_none(buf) };
    VimEngine::new(&b, Some(host))
}

fn fx_new(text: &str) -> Fixture {
    let host = Rc::new(Host {
        messages: RefCell::new(String::new()),
        clipboard: RefCell::new(String::new()),
        ex: RefCell::new(String::new()),
        first: 0,
        last: 9,
    });
    // SAFETY: a new buffer, freed by fx_free()
    let buf = unsafe { gtk_text_buffer_new(null_mut()) };
    // SAFETY: the buffer of ours
    unsafe { gtk_text_buffer_set_enable_undo(buf, 1) };
    let cursor = text.find('|').map_or(0, |i| text[..i].chars().count());
    let s = cstr(&text.replacen('|', "", 1));
    let mut it = new_iter();
    // SAFETY: the buffer of ours; a C string; an iterator of ours
    unsafe {
        gtk_text_buffer_set_text(buf, s.as_ptr(), -1);
        gtk_text_buffer_get_iter_at_offset(buf, &mut it, cursor as c_int);
        gtk_text_buffer_place_cursor(buf, &it);
        // set_text must not be an undo step of the test
        gtk_text_buffer_set_enable_undo(buf, 0);
        gtk_text_buffer_set_enable_undo(buf, 1);
    }
    let e = engine_new(buf, host.clone());
    Fixture { buf, e, host }
}

fn fx_free(f: Fixture) {
    let Fixture { buf, e, host } = f;
    drop(e); // the engine goes first
    drop(host);
    // SAFETY: the fixture's buffer, freed once
    unsafe { glib::gobject_ffi::g_object_unref(buf.cast()) };
}

fn insert_at_cursor(buf: *mut GtkTextBuffer, text: &CStr) {
    // SAFETY: a live buffer; a C string
    unsafe { gtk_text_buffer_insert_interactive_at_cursor(buf, text.as_ptr(), -1, 1) };
}

/// Type keys like a user: what the engine declines, the text view does
fn fx_type(f: &Fixture, notation: &str) {
    let keys = String::from_utf8(from_notation(notation.as_bytes())).unwrap();
    for ch in keys.chars() {
        let k = ch as u32;
        if engine::feed(&f.e, k) {
            continue;
        }
        // SAFETY: the fixture's buffer; iterators of ours
        unsafe {
            if k == VIM_KEY_BS {
                let mut it = new_iter();
                gtk_text_buffer_get_iter_at_mark(f.buf, &mut it, gtk_text_buffer_get_insert(f.buf));
                gtk_text_buffer_backspace(f.buf, &mut it, 1, 1);
            } else if k == VIM_KEY_DEL {
                let mut s = new_iter();
                gtk_text_buffer_get_iter_at_mark(f.buf, &mut s, gtk_text_buffer_get_insert(f.buf));
                let mut t = s;
                gtk_text_iter_forward_char(&mut t);
                gtk_text_buffer_delete_interactive(f.buf, &mut s, &mut t, 1);
            } else if k == VIM_KEY_TAB {
                insert_at_cursor(f.buf, c"\t");
            } else if !is_special(k) {
                let c = cstr(&ch.to_string());
                gtk_text_buffer_begin_user_action(f.buf);
                insert_at_cursor(f.buf, &c);
                gtk_text_buffer_end_user_action(f.buf);
            }
        }
    }
}

fn cursor(e: &VimEngine) -> GtkTextIter {
    let c = engine::cursor(e).0;
    // SAFETY: an iterator, copied
    unsafe { *c.to_glib_none().0 }
}

fn fx_text(f: &Fixture, with_cursor: bool) -> String {
    let (mut s, mut t) = (new_iter(), new_iter());
    // SAFETY: the fixture's buffer; the text handed over
    let text = unsafe {
        gtk_text_buffer_get_bounds(f.buf, &mut s, &mut t);
        owned(gtk_text_buffer_get_text(f.buf, &s, &t, 1)).unwrap()
    };
    if !with_cursor {
        return text;
    }
    let c = cursor(&f.e);
    // SAFETY: an iterator of the buffer
    let at = unsafe { gtk_text_iter_get_offset(&c) } as usize;
    let byte = text.char_indices().nth(at).map_or(text.len(), |(i, _)| i);
    format!("{}|{}", &text[..byte], &text[byte..])
}

/// start text, keys, expected text with the cursor
fn check(start: &str, keys: &str, expected: &str) {
    let f = fx_new(start);
    fx_type(&f, keys);
    let got = fx_text(&f, expected.contains('|'));
    if got != expected {
        // Report and go on, so one run lists every failing case
        eprintln!(
            "\nstart:    \"{start}\"\nkeys:     {keys}\nexpected: \"{expected}\"\ngot:      \"{got}\"\nmessages: {}",
            f.host.messages.borrow()
        );
        // SAFETY: inside a GLib test
        unsafe { g_test_fail() };
    }
    fx_free(f);
}

fn messages(f: &Fixture) -> String {
    f.host.messages.borrow().clone()
}

fn ex_log(f: &Fixture) -> String {
    f.host.ex.borrow().clone()
}

fn options(f: &Fixture) -> VimOptions {
    f.e.opt.get()
}

fn mode_label(e: &VimEngine) -> Option<&'static str> {
    Some(engine::mode_label(e))
}

fn feed(e: &VimEngine, k: u32) -> bool {
    engine::feed(e, k)
}

fn feed_keys(e: &VimEngine, keys: &str) {
    engine::feed_internal(e, keys.as_bytes());
}

fn iter_at(buf: *mut GtkTextBuffer, offset: c_int) -> GtkTextIter {
    let mut it = new_iter();
    // SAFETY: a live buffer; an iterator of ours
    unsafe { gtk_text_buffer_get_iter_at_offset(buf, &mut it, offset) };
    it
}

// -------------------------------------------------------------------------

fn registers_clipboard() {
    let f = fx_new("|hello world");
    fx_type(&f, "yiw");
    assert_eq!(*f.host.clipboard.borrow(), "hello");
    assert_eq!(register(&f.e, '0' as u32).map(|r| r.0), Some(b"hello".to_vec()));
    fx_type(&f, "\"ayy");
    let (text, lw) = register(&f.e, 'a' as u32).unwrap();
    assert_eq!(text, b"hello world\n");
    assert!(lw);
    clipboard_changed(&f.e, b"pasted");
    fx_type(&f, "$p");
    assert_eq!(fx_text(&f, false), "hello worldpasted");
    fx_free(f);
}

fn undo_outside_changes() {
    let f = fx_new("|abc");
    // Two edits in one user action of the application (an Org command)
    let mut it = new_iter();
    // SAFETY: the fixture's buffer; an iterator of ours
    unsafe {
        gtk_text_buffer_begin_user_action(f.buf);
        gtk_text_buffer_get_end_iter(f.buf, &mut it);
        gtk_text_buffer_insert(f.buf, &mut it, c"1".as_ptr(), -1);
        gtk_text_buffer_get_end_iter(f.buf, &mut it);
        gtk_text_buffer_insert(f.buf, &mut it, c"2".as_ptr(), -1);
        gtk_text_buffer_end_user_action(f.buf);
    }
    fx_type(&f, "xu");
    assert_eq!(fx_text(&f, false), "abc12");
    fx_type(&f, "u");
    assert_eq!(fx_text(&f, false), "abc");
    fx_free(f);
}

fn modified(f: &Fixture) -> bool {
    // SAFETY: the fixture's buffer
    unsafe { gtk_text_buffer_get_modified(f.buf) != 0 }
}

/// A save marks an undo step as the saved one; a new change made after
/// undoing past it drops that step: undo and redo never come back to
/// "unmodified"
fn undo_saved_state() {
    let f = fx_new("|abcd");
    fx_type(&f, "xx");
    // SAFETY: the fixture's buffer
    unsafe { gtk_text_buffer_set_modified(f.buf, 0) };
    fx_type(&f, "u");
    assert!(modified(&f));
    fx_type(&f, "<C-r>");
    assert!(!modified(&f));
    fx_type(&f, "ux");
    fx_type(&f, "u<C-r>");
    assert!(modified(&f));
    fx_free(f);
}

/// Commands separated by "|" (the expected texts are those of Vim)
fn ex_bar() {
    check("|a|b\na", ":%s/a|b/X/ | 2d<CR>", "X");
    check("|a\na", ":s/a/b | 2d<CR>", "|b | 2d\na");
    check("|a\nb\nc", ":1d | 1d<CR>", "c");
    check("|a\nb\nc", ":s/zz/b/ | 2d<CR>", "a\nb\nc"); // stops at the failure
    check("|a\nb\nc", ":s/zz/b/e | 2d<CR>", "a\nc");
    check("|xa\nxb", ":g/x/s/a/Q/ | s/x/y/<CR>", "yQ\nyb");
    check("|a\nb", ":s/a/x/|s/x/y/|2s/b/z/<CR>", "y\nz");
    check("|a\na", ":s/a/x/ | 2s/a/y/<CR>u", "a\na"); // one undo step
    // after the answers of :s///c
    check("|aa\nb", ":s/a/x/gc | 2d<CR>yn", "xa");
    check("|aa\nb", ":s/a/x/gc | 2d<CR>yq", "xa");
    let f = fx_new("|abc");
    fx_type(&f, ":w | q<CR>");
    assert_eq!(ex_log(&f), "write ;quit ;");
    f.host.ex.borrow_mut().clear();
    // the next command would change this file, not the one opened
    fx_type(&f, ":e other.txt | d<CR>");
    assert_eq!(ex_log(&f), "edit other.txt;");
    assert!(messages(&f).ends_with("E:Not run after :edit: d\n"));
    assert_eq!(fx_text(&f, false), "abc");
    fx_free(f);
}

/// A range of :w reaches the host; the whole text is a plain :w
fn write_range() {
    let f = fx_new("|a\nb\nc");
    fx_type(&f, ":2,3w x.txt<CR>jV:w! y.txt<CR>:%w z.txt<CR>:1,$w<CR>");
    assert_eq!(ex_log(&f), "write 1-2 x.txt;write! 1-1 y.txt;write z.txt;write ;");
    f.host.ex.borrow_mut().clear();
    fx_type(&f, ":2w | q<CR>"); // refused: no :q
    assert_eq!(ex_log(&f), "write 1-1 ;");
    assert!(messages(&f).ends_with("E:E140\n"));
    f.host.ex.borrow_mut().clear();
    fx_type(&f, ":2wq<CR>:2x<CR>:2up<CR>");
    assert_eq!(ex_log(&f), "");
    assert!(messages(&f).contains("E481"));
    fx_free(f);
}

fn substitute_confirm() {
    check("|aaa\naaa", ":%s/a/bb/gc<CR>ynyyna", "bbabb\n|bbabb");
    check("|aaa", ":s/a/b/gc<CR>yq", "|baa");
    check("|aaa", ":s/a/b/gc<CR>y<Esc>x", "|aa");
    check("|aaa", ":s/a/b/gc<CR>nl", "|aba");
    check("|aaa", ":s/a/b/gc<CR>nnn", "aa|a");
    check("a\na\n|a", ":%s/a/b/c<CR>a", "b\nb\n|b");
    check("|éaé\nüa", ":%s/a/ö/c<CR>yy", "éöé\n|üö");
    check("|a,b,c", ":s/,/\\r/gc<CR>yy", "a\nb\nc");
    // one undo step, also after answers that left matches
    check("|aaa\naaa", ":%s/a/b/gc<CR>ynyqu", "|aaa\naaa");
    check("|aaa\naaa", ":%s/a/b/gc<CR>ynyqu<C-r>", "|bab\naaa");
    // the answers belong to a recorded macro
    check("|aa\naa", "qq:s/a/b/gc<CR>nyjq@q", "ab\nab");
    // & drops the flag, g& keeps it
    check("|aa\naa", ":s/a/b/c<CR>yj&", "ba\nba");
    check("|aa\naa", ":s/a/b/c<CR>yg&ny", "ba\nba");
    // the question, other keys ignored, then nothing left of it
    let f = fx_new("|aaaa");
    fx_type(&f, ":s/a/b/gc<CR>");
    assert!(messages(&f).ends_with("replace with b (y/n/a/q/l/^E/^Y)?\n"));
    assert!(engine::confirm_pending(&f.e));
    fx_type(&f, "zx<CR>");
    assert_eq!(fx_text(&f, false), "aaaa");
    assert!(!feed(&f.e, ctrl(b's'))); // the application's
    fx_type(&f, "a");
    assert!(!engine::confirm_pending(&f.e));
    assert!(messages(&f).ends_with("4 substitutions on 1 line\n"));
    // the text changed by someone else: the question is dropped
    fx_type(&f, ":s/b/c/gc<CR>y");
    insert_at_cursor(f.buf, c"zz");
    fx_type(&f, "0x");
    assert!(!engine::confirm_pending(&f.e));
    assert_eq!(fx_text(&f, false), "zzbbb");
    // a question left by reset()
    fx_type(&f, ":s/b/c/gc<CR>y");
    engine::reset(&f.e);
    assert_eq!(fx_text(&f, false), "zzcbb");
    fx_type(&f, "u");
    assert_eq!(fx_text(&f, false), "zzbbb");
    f.host.messages.borrow_mut().clear();
    fx_type(&f, ":g/b/s/b/c/c<CR>");
    assert!(messages(&f).contains("cannot be used in :global"));
    assert_eq!(fx_text(&f, false), "zzbbb");
    fx_free(f);
}

fn ex_errors_and_host() {
    let f = fx_new("|abc");
    fx_type(&f, ":foo<CR>");
    assert!(messages(&f).contains("E492"));
    fx_type(&f, ":s/zzz/y/<CR>");
    assert!(messages(&f).contains("E486"));
    fx_type(&f, ":r!<CR>");
    assert!(messages(&f).contains("E471"));
    #[cfg(unix)]
    {
        // :r !cmd: its output below the line; its error output, else its
        // exit status, on failure
        fx_type(&f, ":r !echo hi<CR>");
        assert_eq!(fx_text(&f, false), "abc\nhi");
        fx_type(&f, ":r !echo oops >&2; exit 3<CR>");
        assert!(messages(&f).contains("oops"));
        fx_type(&f, ":r !exit 4<CR>");
        assert!(messages(&f).contains("shell returned 4"));
        fx_type(&f, "u");
    }
    f.host.messages.borrow_mut().clear();
    fx_type(&f, ":w<CR>:q!<CR>:wq<CR>ZZ");
    assert_eq!(ex_log(&f), "write ;quit! ;wq ;xit ;");
    f.host.ex.borrow_mut().clear();
    fx_type(&f, ":set number<CR>");
    assert_eq!(ex_log(&f), "set number;");
    fx_type(&f, ":set bogus<CR>");
    assert!(messages(&f).contains("E518"));
    fx_type(&f, ":set sw=2 noic<CR>");
    assert_eq!(options(&f).shiftwidth, 2);
    assert!(options(&f).ignorecase == 0);
    fx_type(&f, ":set ic!<CR>");
    assert!(options(&f).ignorecase != 0);
    assert!(options(&f).autoread != 0);
    fx_type(&f, ":set noar<CR>");
    assert!(options(&f).autoread == 0);
    fx_type(&f, ":set autoread!<CR>");
    assert!(options(&f).autoread != 0);
    f.host.ex.borrow_mut().clear();
    fx_type(&f, ":checktime<CR>");
    assert_eq!(ex_log(&f), "checktime ;");
    f.host.messages.borrow_mut().clear();
    fx_type(&f, ":set sw?<CR>");
    assert!(messages(&f).contains("shiftwidth=2"));
    fx_type(&f, ">>");
    assert_eq!(fx_text(&f, false), "  abc");
    f.host.messages.borrow_mut().clear();
    fx_type(&f, "\"qyy:reg q<CR>");
    assert!(messages(&f).contains("abc^J"));
    fx_free(f);
}

fn history(e: &VimEngine, dir: c_int) -> Option<String> {
    cmdline_history(e, dir, b"").map(|h| String::from_utf8(h).unwrap())
}

/// cmdline_matches(): None when nothing completes, else the matches
fn matches(_e: &VimEngine, text: &str, at: &mut usize) -> Option<Vec<String>> {
    let (m, word) = cmdline_matches(text.as_bytes())?;
    *at = word;
    Some(m.into_iter().map(|w| String::from_utf8(w).unwrap()).collect())
}

fn cmdline_history_completion() {
    let f = fx_new("|abc");
    fx_type(&f, ":s/a/b/<CR>:s/b/c/<CR>");
    feed(&f.e, ':' as u32);
    assert_eq!(history(&f.e, -1).as_deref(), Some("s/b/c/"));
    assert_eq!(history(&f.e, -1).as_deref(), Some("s/a/b/"));
    assert!(history(&f.e, -1).is_none());
    assert_eq!(history(&f.e, 1).as_deref(), Some("s/b/c/"));
    let mut at: usize = 99;
    let c = matches(&f.e, "noh", &mut at).unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!(c[0], "nohlsearch");
    assert_eq!(at, 0);
    let c = matches(&f.e, "%sor", &mut at).unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!(c[0], "sort");
    assert_eq!(at, 1);
    // Every match, sorted
    let c = matches(&f.e, "w", &mut at).unwrap();
    assert_eq!(c.len(), 4);
    assert_eq!(c[0], "wall");
    assert_eq!(c[1], "wq");
    assert_eq!(c[3], "write");
    let c = matches(&f.e, "set hls", &mut at).unwrap();
    assert_eq!(c[0], "hlsearch");
    assert_eq!(at, 4);
    let c = matches(&f.e, "set noig", &mut at).unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!(c[0], "noignorecase");
    let c = matches(&f.e, "set no", &mut at).unwrap();
    assert!(c.iter().any(|m| m == "nonumber"));
    assert!(!c.iter().any(|m| m == "nononumber"));
    assert!(matches(&f.e, "zzz", &mut at).is_none());
    assert!(matches(&f.e, "e foo", &mut at).is_none());
    cmdline_cancel(&f.e);
    assert_eq!(engine::mode(&f.e), VIM_MODE_NORMAL);
    fx_free(f);
}

fn modes_and_labels() {
    let f = fx_new("|abc");
    assert_eq!(mode_label(&f.e), Some("NORMAL"));
    fx_type(&f, "i");
    assert_eq!(mode_label(&f.e), Some("-- INSERT --"));
    fx_type(&f, "<Esc>v");
    assert_eq!(mode_label(&f.e), Some("-- VISUAL --"));
    fx_type(&f, "V");
    assert_eq!(mode_label(&f.e), Some("-- VISUAL LINE --"));
    fx_type(&f, "<C-v>");
    assert_eq!(mode_label(&f.e), Some("-- VISUAL BLOCK --"));
    fx_type(&f, "<Esc>R");
    assert_eq!(mode_label(&f.e), Some("-- REPLACE --"));
    fx_type(&f, "<Esc>2d");
    assert_eq!(engine::mode(&f.e), VIM_MODE_OPERATOR_PENDING);
    assert_eq!(engine::pending_keys(&f.e), b"2d");
    fx_type(&f, "<Esc>qa");
    assert_eq!(f.e.shared.rec_reg.get(), 'a' as u32);
    fx_type(&f, "q");
    assert_eq!(f.e.shared.rec_reg.get(), 0);
    // A mouse selection starts Visual mode
    let s = iter_at(f.buf, 0);
    let t = iter_at(f.buf, 2);
    // SAFETY: iterators of the fixture's buffer
    unsafe { gtk_text_buffer_select_range(f.buf, &t, &s) };
    fx_type(&f, "d");
    assert_eq!(fx_text(&f, false), "c");
    // Unknown Ctrl keys go to the application
    assert!(!feed(&f.e, ctrl(b's')));
    fx_free(f);
}

fn scrolling_keys() {
    let f = fx_new("|0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n13\n14\n15\n16\n17\n18\n19\n20");
    fx_type(&f, "<C-d>");
    let c = cursor(&f.e);
    // SAFETY: an iterator of the buffer
    assert_eq!(unsafe { gtk_text_iter_get_line(&c) }, 5);
    fx_type(&f, "M");
    let c = cursor(&f.e);
    // SAFETY: as above
    assert_eq!(unsafe { gtk_text_iter_get_line(&c) }, 4);
    // 'scrolloff': lines kept around the cursor (0 to 9 are on screen)
    let on = |keys: &str, line: c_int| {
        fx_type(&f, keys);
        assert_eq!(engine::cursor_line(&f.e), line, "{keys}");
    };
    on(":set so=2<CR>L", 7);
    on("9L", 1);
    on("L4L", 6);
    on("H", 0); // the first line of the text
    on("<C-e>", 3);
    on(":set scrolloff=99<CR>L", 5); // half of the lines at most
    on("<C-y>", 5); // nothing above
    on(":set so=0<CR>L", 9);
    fx_free(f);
}

fn fold_commands() {
    let f = fx_new("|a\nb\n");
    fx_type(&f, "zazczozMzRzAzCzOzj");
    assert_eq!(ex_log(&f), "fold:a;fold:c;fold:o;fold:M;fold:R;fold:A;fold:C;fold:O;fold:j;");
    assert_eq!(messages(&f), "");
    fx_type(&f, "zk");
    assert!(messages(&f).contains("E:E490"));
    // zz still scrolls; Visual mode has no fold commands
    f.host.ex.borrow_mut().clear();
    fx_type(&f, "zzvza<Esc>");
    assert_eq!(ex_log(&f), "");
    fx_free(f);
}

fn visual_range(e: &VimEngine) -> Option<(c_int, c_int)> {
    selection(e).map(|(a, b)| (a.off(), b.off()))
}

fn select(f: &Fixture, from: c_int, to: c_int) {
    let (s, t) = (engine::iter_at(&f.e, from), engine::iter_at(&f.e, to));
    engine_select(&f.e, &s, &t);
}

fn select_node() {
    let f = fx_new("f(a|bc, d);\n");
    fx_type(&f, "van2in");
    assert_eq!(ex_log(&f), "node:a1;node:i2;");
    assert_eq!(messages(&f), "");
    // The host selects: charwise Visual, the end excluded
    select(&f, 2, 8);
    assert_eq!(visual_range(&f.e), Some((2, 8)));
    fx_type(&f, "d");
    assert_eq!(fx_text(&f, false), "f();\n");
    assert!(visual_range(&f.e).is_none());
    // From Normal mode, the host enters Visual mode
    select(&f, 0, 2);
    assert_eq!(mode_label(&f.e), Some("-- VISUAL --"));
    fx_free(f);
}

fn goto_implementation() {
    let f = fx_new("ab|c\n");
    fx_type(&f, "gy");
    assert_eq!(ex_log(&f), "goto:y;");
    // gi declined by the host: Insert where it stopped
    fx_type(&f, "giX<Esc>");
    assert_eq!(ex_log(&f), "goto:y;goto:i;");
    assert_eq!(mode_label(&f.e), Some("NORMAL"));
    assert!(fx_text(&f, false).contains('X'));
    fx_free(f);
}

/// Host definition lookup (gd, gD, Ctrl-]) and history across files
struct NavHost {
    log: RefCell<String>,
    code: std::cell::Cell<bool>, // the host handles lookups (a code file)
}

impl VimHost for NavHost {
    fn goto_definition(&self, word: &[u8], declaration: bool) -> bool {
        self.log.borrow_mut().push_str(&format!("def:{}{};", text_of(word), if declaration { "!" } else { "" }));
        self.code.get()
    }
    fn jump_history(&self, older: bool) -> bool {
        self.log.borrow_mut().push_str(if older { "back;" } else { "forward;" });
        true
    }
    fn diagnostic_step(&self, next: bool) -> bool {
        self.log.borrow_mut().push_str(if next { "diag:next;" } else { "diag:prev;" });
        true
    }
}

fn cursor_offset(e: &VimEngine) -> c_int {
    let it = cursor(e);
    // SAFETY: an iterator of the engine's buffer
    unsafe { gtk_text_iter_get_offset(&it) }
}

fn host_navigation() {
    // SAFETY: a buffer of ours, freed at the end; an iterator of ours
    let buf = unsafe {
        let buf = gtk_text_buffer_new(null_mut());
        gtk_text_buffer_set_text(buf, c"int foo;\nfoo = 1;\nbar(foo);\n".as_ptr(), -1);
        let mut it = new_iter();
        gtk_text_buffer_get_iter_at_line_offset(buf, &mut it, 2, 5);
        gtk_text_buffer_place_cursor(buf, &it);
        buf
    };
    let nav = Rc::new(NavHost { log: RefCell::new(String::new()), code: std::cell::Cell::new(true) });
    let eng = engine_new(buf, nav.clone());
    let e = &*eng;
    let start = cursor_offset(e);
    feed_keys(e, "gd");
    feed_keys(e, "gD");
    feed(e, ctrl(b']'));
    feed_keys(e, "]d");
    feed_keys(e, "[d");
    assert_eq!(*nav.log.borrow(), "def:foo;def:foo!;def:foo;diag:next;diag:prev;");
    assert_eq!(cursor_offset(e), start); // the host moves the cursor later
    // Not a code file: gd searches the buffer as in Vim
    nav.code.set(false);
    nav.log.borrow_mut().clear();
    feed_keys(e, "gd");
    assert_eq!(cursor_offset(e), 4);
    // Ctrl-O goes back in the buffer, then past its oldest jump to the host
    feed(e, ctrl(b'o'));
    assert_eq!(cursor_offset(e), start);
    nav.log.borrow_mut().clear();
    for _ in 0..4 {
        feed(e, ctrl(b'o'));
    }
    assert!(nav.log.borrow().contains("back;"));
    nav.log.borrow_mut().clear();
    for _ in 0..6 {
        feed(e, VIM_KEY_TAB);
    }
    assert!(nav.log.borrow().contains("forward;"));
    // Ctrl-] without a host lookup only beeps
    feed(e, ctrl(b']'));
    drop(eng);
    // SAFETY: the buffer of ours, freed once
    unsafe { glib::gobject_ffi::g_object_unref(buf.cast()) };
}

fn motions() {
    check("|foo.bar baz", "w", "foo|.bar baz");
    check("|foo.bar baz", "W", "foo.bar |baz");
    check("|foo.bar baz", "e", "fo|o.bar baz");
    check("|foo.bar baz", "E", "foo.ba|r baz");
    check("foo.bar |baz", "b", "foo.|bar baz");
    check("foo.bar |baz", "B", "|foo.bar baz");
    check("foo bar |baz", "ge", "foo ba|r baz");
    check("|foo\n\nbar", "w", "foo\n|\nbar");
    check("|foo\n\nbar", "ww", "foo\n\n|bar");
    check("foo\n\n|bar", "b", "foo\n|\nbar");
    check("  foo |bar", "0", "|  foo bar");
    check("  foo |bar", "^", "  |foo bar");
    check("|foo bar", "$", "foo ba|r");
    check("|a,b,c,d", "f,;", "a,b|,c,d");
    check("|a,b,c,d", "2f,", "a,b|,c,d");
    check("|a,b,c", "t,;", "a,|b,c");
    check("a,b,c|,d", "F,,", "a,b,c|,d");
    check("|(a [b] c)", "%", "(a [b] c|)");
    check("(a [b] |c)", "%", "|(a [b] c)");
    check("|x (a)", "%", "x (a|)");
    check("|a\nb\nc\nd", "G", "a\nb\nc\n|d");
    check("a\nb\nc\n|d", "gg", "|a\nb\nc\nd");
    check("|a\nb\nc\nd", "3G", "a\nb\n|c\nd");
    // A file ending with an empty line: the buffer's last line is that line
    check("|a\nb\n", "G", "a\nb\n|");
    check("a\n|b\n", "j", "a\nb\n|");
    check("a\nb\n|", "k", "a\n|b\n");
    check("a\nb\n|", "dd", "a\n|b");
    check("|a\nb\n\nc\nd", "}", "a\nb\n|\nc\nd");
    check("a\nb\n\nc\n|d", "{", "a\nb\n|\nc\nd");
    check("|abcdef\nab\nabcdef", "$jj", "abcdef\nab\nabcde|f");
    check("abc|def\nab\nabcdef", "jj", "abcdef\nab\nabc|def");
    check("|one\n  two", "+", "one\n  |two");
    check("|abcdef", "4|", "abc|def");
    check("|one\ntwo\nthree", "L", "one\ntwo\n|three");
    check("one\ntwo\n|three", "H", "|one\ntwo\nthree");
    check("|One. Two. Three.", ")", "One. |Two. Three.");
    check("One. Two. |Three.", "(", "One. |Two. Three.");
    check("|abc", "5l", "ab|c");
}

fn delete_change() {
    check("|hello world", "dw", "|world");
    check("hello |world", "daw", "hell|o");
    check("foo |bar baz", "daw", "foo |baz");
    check("foo |bar\nbaz", "dw", "foo| \nbaz");
    check("foo(a, |b)", "ci(x<Esc>", "foo(|x)");
    check("f(|abc)", "dt)", "f(|)");
    check("a |b c", "x", "a | c");
    check("ab|c", "x", "a|b");
    check("|abcdef", "3x", "|def");
    check("abc|def", "X", "ab|def");
    check("one\n|two\nthree", "dd", "one\n|three");
    check("one\n|two", "dd", "|one");
    check("|a\nb\nc\nd", "2dd", "|c\nd");
    check("|a\nb\nc\nd", "dj", "|c\nd");
    check("a\nb\n|c\nd", "dk", "a\n|d");
    check("a\n|b\nc", "dG", "|a");
    check("a\n|b\nc", "dgg", "|c");
    check("|a\nb\n\nc", "d}", "|\nc");
    check("|foo bar", "D", "");
    check("ab|cd", "D", "a|b");
    check("|foo bar", "cwx<Esc>", "|x bar");
    check("fo|o bar", "cwx<Esc>", "fo|x bar");
    check("|foo bar", "cWx<Esc>", "|x bar");
    check("  |foo", "ccbar<Esc>", "  ba|r");
    check("ab|cd", "Cx<Esc>", "ab|x");
    check("|abc", "sx<Esc>", "|xbc");
    check("  ab|c", "Sx<Esc>", "  |x");
    check("say \"he|llo\" now", "di\"", "say \"|\" now");
    check("x \"|a\" y", "da\"", "x |y");
    check("<a><b>|x</b></a>", "dit", "<a><b>|</b></a>");
    check("<a><b>|x</b></a>", "d2it", "<a>|</a>");
    check("<a><b>|x</b></a>", "dat", "<a>|</a>");
    check("|a\nb\n\nc", "dap", "|c");
    check("|a\nb\n\nc", "dip", "|\nc");
    check("f {\n  |x\n}", "di{", "f {\n|}");
    check("f {\n  |x\n}", "ci{y<Esc>", "f {\n  |y\n}");
    check("|abc foo", "d/foo<CR>", "|foo");
    check("a|bc", "d0", "|bc");
    check("|hello world", "d3l", "|lo world");
    check("|one two three", "d2w", "|three");
    check("|one two three", "2dw", "|three");
}

fn insert() {
    check("|", "ihello<Esc>", "hell|o");
    check("|", "3ix<Esc>", "xx|x");
    check("|ab", "Ac<Esc>", "ab|c");
    check("  |ab", "Ix<Esc>", "  |xab");
    check("|ab", "ax<Esc>", "a|xb");
    check("    |foo", "obar<Esc>", "    foo\n    ba|r");
    check("    |foo", "Obar<Esc>", "    ba|r\n    foo");
    check("|a", "2ob<Esc>", "a\nb\n|b");
    check("|", "ifoo bar<C-w><Esc>", "foo| ");
    check("|", "ifoo<CR>bar<Esc>", "foo\nba|r");
    check("  |", "ax<CR>y<Esc>", "  x\n  |y");
    check("|", "iabc<BS><Esc>", "a|b");
    check("|x", "yla<C-r>\"<Esc>", "x|x");
    check("|abc", "Rxy<Esc>", "x|yc");
    check("|abc", "Rxy<BS><Esc>", "|xbc");
    check("|a", "Rxyz<BS><BS><Esc>", "|x");
    check("|ab", "Rxyz<Esc>", "xy|z");
    check("|", "i<Tab>x<Esc>", "    |x");
    check("|foo", "A<C-t><Esc>", "    fo|o");
    check("|abcd\nxyz", "jA<C-y><Esc>", "abcd\nxyz|d");
    check("|", "ifoo foobar f<C-n><Esc>", "foo foobar fo|o");
    check("|", "ifoo foobar f<C-n><C-n><Esc>", "foo foobar fooba|r");
    check("|ab", "i<C-v><Tab><Esc>", "|\tab");
    // softtabstop: Tab to the next soft column, BS back over blanks
    check("|", ":set sts=2<CR>i<Tab><Tab>x<Esc>", "    |x");
    check("|", ":set sts=0<CR>i<Tab>x<Esc>", "        |x");
    check("|", "i<Tab><Tab><BS>x<Esc>", "    |x");
    check("|", "iab<Tab><BS>x<Esc>", "ab|x");
    check("|", "ia <BS>x<Esc>", "a|x");
    check("|", ":set sts=0<CR>i  <BS>x<Esc>", " |x");
    check("|", ":set noet sts=4<CR>i<Tab><Tab>x<Esc>", "\t|x");
    check("|", ":set noet sts=4<CR>i<Tab><Tab><Tab><BS>x<Esc>", "\t|x");
    check("|", ":set noet sts=4<CR>i<Tab><Tab><BS>x<Esc>", "    |x");
    check("|", ":set noet sts=0<CR>i<Tab>x<Esc>", "\t|x");
    check("|", ":set sts=3<CR>i<Tab>x<Esc>.", "      |xx");
    check("|abc", "ix<C-o>$y<Esc>", "xabc|y");
}

fn dot_repeat() {
    check("|foo bar baz", "dw..", "|");
    check("|foo foo", "ciwbar<Esc>w.", "bar ba|r");
    check("|a b c d", "dw2.", "|d");
    check("|x\nx\nx", "Ay<Esc>j.j.", "xy\nxy\nx|y");
    check("|a\nb", "ddp", "b\n|a");
    check("|aaaa\nbbbb", "vlldj.", "a\n|b");
    check("|ab\nab", "ix<Esc>j0.", "xab\n|xab");
    check("|one\ntwo", ">>j.", "    one\n    |two");
    check("|x1 x2 x3", "rzw.w.", "z1 z2 |z3");
    check("|ab", "3.", "|ab");
    check("|foo bar", "d/bar<CR>u.", "|bar");
}

fn yank_put() {
    check("|one\ntwo", "yyp", "one\n|one\ntwo");
    check("|one\ntwo", "yyP", "|one\none\ntwo");
    check("|abc", "ylp", "a|abc");
    check("|abc", "ylP", "|aabc");
    check("|ab", "xp", "b|a");
    check("|one\ntwo", "\"ayyj\"ap", "one\ntwo\n|one");
    check("|one\ntwo", "\"ayyj\"Ayy\"aP", "one\n|one\ntwo\ntwo");
    check("|foo bar", "yiwwviwp", "foo fo|o");
    check("|foo bar", "yiwwviwp0viwp", "ba|r foo");
    check("|a\nb", "yy3p", "a\n|a\na\na\nb");
    check("|abc", "yl3p", "aaa|abc");
    check("|one", "Yp", "one\n|one");
    check("|abc\nabc", "<C-v>jly$p", "abcab\nabcab");
    check("|one\ntwo\nthree", "dd\"1p", "two\n|one\nthree");
    check("|a b", "dwx\"-p", "|b");
    check("|ab", "yl\"_dd\"0p", "a");
}

fn visual() {
    check("hello |world", "viwd", "hello| ");
    check("|a\nb\nc", "Vjd", "|c");
    check("|abc\nabc\nabc", "<C-v>jjld", "|c\nc\nc");
    check("|abc\nabc", "<C-v>jIX<Esc>", "|Xabc\nXabc");
    check("|ab\nabcd", "<C-v>j$AZ<Esc>", "abZ\nabcdZ");
    check("|abc\nabc", "<C-v>jlcX<Esc>", "|Xc\nXc");
    check("|ab\nabcd", "<C-v>jlAZ<Esc>", "abZ\nabZcd");
    check("|abc\nabc", "<C-v>jrx", "|xbc\nxbc");
    check("|abc def", "vee~", "|ABC DEF");
    check("|abc def", "veU", "|ABC def");
    check("|ABC", "vlu", "|abC");
    check("|a\nb\nc", "VjJ", "a| b\nc");
    check("|a\nb", "Vj>", "    |a\n    b");
    check("|a\nb", "Vj2>", "        |a\n        b");
    check("|abcd", "lvlohd", "|d");
    check("|abc", "vly$p", "abca|b");
    check("a |foo b", "vawd", "a |b");
    check("f(a, |b)", "vi(d", "f(|)");
    check("f(a, |b)", "va(d", "|f");
    check("f((a|b))", "vi(i(d", "f(|)");
    check("|one two", "vee", "one two");
    check("|abc", "vlyvgvd", "|c");
    check("|x 1\nx 1\nx 1", "Vjj<C-a>", "|x 2\nx 2\nx 2");
    check("|1\n1\n1", "Vjjg<C-a>", "|2\n3\n4");
    check("|abc\nabc", "<C-v>jOd", "|bc\nbc");
    check("|aa bb", "vwy$p", "aa bbaa |b");
}

fn case_indent_format() {
    check("|abc", "~~", "AB|c");
    check("|foo bar", "gUiw", "|FOO bar");
    check("|foo bar", "gUU", "|FOO BAR");
    check("|Foo", "g~~", "|fOO");
    check("|abc", "g??", "|nop");
    check("|foo", ">>", "    |foo");
    check("    |foo", "<<", "|foo");
    check("|a\nb\nc", "2>>", "    |a\n    b\nc");
    check("|a\nb\nc", ">j", "    |a\n    b\nc");
    check("|{\nfoo\n}", "=G", "|{\n    foo\n}");
    check("|f(x)\n  y", "==", "|f(x)\n  y");
    check("|aaa bbb ccc ddd", ":set tw=10<CR>gqq", "aaa bbb\n|ccc ddd");
    check("|foo\n   bar", "J", "foo| bar");
    check("|foo\n   bar", "gJ", "foo|   bar");
    check("|a\nb\nc", "3J", "a b| c");
    check("|foo \nbar", "J", "foo |bar");
    check("|foo\n)", "J", "foo|)");
    check("|abc", "rx", "|xbc");
    check("|abc", "3rx", "xx|x");
    check("|abc", "4rx", "|abc");
    check("ab|cd", "r<CR>", "ab\n|d");
    check("x |9 y", "<C-a>", "x 1|0 y");
    check("|x -3", "5<C-a>", "x |2");
    check("|x 0x0f", "<C-a>", "x 0x1|0");
    check("|x 007", "<C-a>", "x 00|8");
    check("|x 5", "10<C-x>", "x -|5");
}

fn undo() {
    check("|abc", "xxu", "|bc");
    check("|abc", "xxuu", "|abc");
    check("|abc", "xxuu<C-r>", "|bc");
    check("|", "ihello<Esc>u", "|");
    check("|foo bar", "cwx<Esc>u", "|foo bar");
    check("|a\nb", "ddu", "|a\nb");
    check("|a", "ox<Esc>oy<Esc>u", "a\n|x");
    check("|a b c", "dwdw2u", "|a b c");
}

fn marks_jumps() {
    check("|a\nb\nc", "majd'a", "|c");
    check("ab|cd", "mx0d`x", "|cd");
    check("|a\nb\nc", "Gma``", "|a\nb\nc");
    check("|a\nb\nc", "G''", "|a\nb\nc");
    check("|a\nb\nc\nd", "3Gggj<C-o>", "a\nb\n|c\nd");
    check("|a\nb\nc\nd", "3Ggg<C-o>", "a\nb\n|c\nd");
    check("|a\nb\nc\nd", "3Ggg<C-o><Tab>", "|a\nb\nc\nd");
    check("|abc\nx", "ix<Esc>jgiy<Esc>", "x|yabc\nx");
}

fn search() {
    check("|foo bar foo", "/foo<CR>", "foo bar |foo");
    check("|foo bar foo", "/foo<CR>n", "|foo bar foo");
    check("|foo bar foo", "/foo<CR>N", "|foo bar foo");
    check("foo bar |foo", "?bar<CR>", "foo |bar foo");
    check("|foo bar foo", "*", "foo bar |foo");
    check("foo bar |foo", "#", "|foo bar foo");
    check("|foo foobar foo", "*", "foo foobar |foo");
    check("|foo foobar", "g*", "foo |foobar");
    check("|Foo foo", "/foo<CR>", "Foo |foo");
    check("|foo Foo", "/Foo<CR>", "foo |Foo");
    check("|a1 b22 c333", "/\\d\\{2}<CR>", "a1 b|22 c333");
    check("|ab abc", "/\\<abc\\><CR>", "ab |abc");
    check("|foo(bar)", "/(<CR>", "foo|(bar)");
    check("|foo bar", "/o\\zsb\\|ar<CR>", "foo b|ar");
    check("|x foo y", "/\\vf(o)+<CR>", "x |foo y");
    check("|xx\nfoo\nfoo", "/foo<CR>/<CR>", "xx\nfoo\n|foo");
    check("|a.c abc", "/a\\.c<CR>n", "|a.c abc");
    check("|abc", "/zzz<CR>", "|abc");
    check("x |foo\nfoo", "gd", "x foo\nfoo");
}

fn macros() {
    check("|1\n1\n1", "qa<C-a>jq2@a", "2\n2\n|2");
    check("|a\nb\nc", "qqA!<Esc>jq@q@@", "a!\nb!\nc|!");
    check("|x\nx\nx\nx", "qaI- <Esc>jq10@a", "- x\n- x\n- x\n-| x");
    check("|a b\nc d", "qa:s/ /_/<CR>jq@a", "a_b\n|c_d");
    check("|ab\nab", "qadwq\"ap", "d|w\nab");
    check("|1 2", "qwwq@w", "1 |2");
}

fn ex() {
    check("foo foo\n|foo", ":%s/foo/bar/g<CR>", "bar bar\nbar");
    check("|foo foo", ":s/foo/bar/<CR>", "bar foo");
    check("|a=b", ":s/\\(\\w\\)=\\(\\w\\)/\\2=\\1/<CR>", "b=a");
    check("|foo", ":s/o/\\U&/g<CR>", "fOO");
    check("|foo bar", ":s/\\w\\+/\\u&/g<CR>", "Foo Bar");
    check("|a,b", ":s/,/\\r/<CR>", "a\nb");
    check("|aaa", ":s/a/b/<CR>:s<CR>", "bba");
    check("|aaa\naaa", ":s/a/b/<CR>j:&&<CR>", "baa\nbaa");
    check("|aaa\naaa", ":s/a/b/g<CR>j&", "bbb\nbaa");
    check("|aaa\naaa", ":s/a/b/g<CR>jg&", "bbb\nbbb");
    check("|aaa", ":s/a/b/gg<CR>", "baa");
    check("x1\ny\nx2", ":g/x/d<CR>", "y");
    check("x1\ny\nx2", ":v/x/d<CR>", "x1\nx2");
    check("x1\ny\nx2", ":g!/x/d<CR>", "x1\nx2");
    check("a\nb\nc", ":g/^/m0<CR>", "c\nb\na");
    check("a\nb", ":g/./normal Ax<CR>", "ax\nbx");
    check("a\nb", ":%normal Ax<CR>", "ax\nbx");
    check("a\n|b", ":m0<CR>", "b\na");
    check("|a\nb\nc", ":m$<CR>", "b\nc\na");
    check("|a\nb\nc", ":1,2m$<CR>", "c\na\nb");
    check("|a", ":t.<CR>", "a\na");
    check("|a\nb", ":t$<CR>", "a\nb\na");
    check("|a\nb\nc\nd", ":2,3d<CR>", "a\nd");
    check("|a\nb\nc\nd", ":2d 2<CR>", "a\nd");
    check("|a\nb\nc", ":2<CR>", "a\n|b\nc");
    check("|a\nb\nc", ":$<CR>", "a\nb\n|c");
    check("|a\nb\nc", ":99<CR>", "a\nb\n|c");
    check("c\na\nb", ":sort<CR>", "a\nb\nc");
    check("c\na\nb", ":sort!<CR>", "c\nb\na");
    check("10\n9\nx", ":sort n<CR>", "x\n9\n10");
    check("b\na\nb\na", ":sort u<CR>", "a\nb");
    check("B\na\nC", ":sort i<CR>", "a\nB\nC");
    check("|a\nb\nc", ":%j<CR>", "a b c");
    check("|a\nb\nc", ":j<CR>", "a b\nc");
    check("|a\nb", ":j!<CR>", "ab");
    check("|a\nb", ":%><CR>", "    a\n    b");
    check("|a", ":>><CR>", "        a");
    check("|a\nb", ":yank<CR>:$put<CR>", "a\nb\na");
    check("|a\nb", ":2yank x<CR>:0put x<CR>", "b\na\nb");
    check("|a\nb", ":r! echo foo<CR>", "a\nfoo\nb");
    check("|a\nb", ":0r! echo foo<CR>", "foo\na\nb");
    check("|a\nb", ":$r! echo foo<CR>", "a\nb\nfoo");
    check("a\n|b", ":r! printf 'x\\ny\\n'<CR>", "a\nb\nx\ny");
    check("|a\nb", ":r !echo foo<CR>", "a\nfoo\nb");
    check("|a\nb", ":r! echo %<CR>", "a\ntest.txt\nb");
    check("|a\nb\nc", ":/c/d<CR>", "a\nb");
    check("|a\nb\nc\nd", ":/b/,/c/d<CR>", "a\nd");
    check("|a\nb\nc\nd", ":.,+1d<CR>", "c\nd");
    check("|a\nb\nc\nd", "jVj:d<CR>", "a\nd");
    check("|a\nb\nc\nd", "jVj:s/$/!/<CR>", "a\nb!\nc!\nd");
    check("|a\nb\nc", "2:d<CR>", "c");
    check("|abc", ":center 9<CR>", "   abc");
    check("|abc", ":right 6<CR>", "   abc");
    check("|   abc", ":left<CR>", "abc");
    check("|\tx", ":retab<CR>", "        x");
    check("|a", ":kx<CR>ix<Esc>'x", "|xa");
    check("|abc", "x:undo<CR>", "abc");
}

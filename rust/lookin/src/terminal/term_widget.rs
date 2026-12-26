//! Built-in terminal widget (terminal/term_widget.rs), for builds without
//! VTE (Windows): the part of the VTE API terminal uses, under VTE's names,
//! drawing a vt_screen fed by a vt_pty. Mouse: drag to select; wheel:
//! scrollback (arrow keys on the alternate screen); middle click pastes the
//! selection. Shift+PgUp / Shift+PgDn scroll a page.
//!
//! A gtk4-rs widget subclass (glib::subclass) registered as "VteTerminal",
//! CSS name "vte-terminal", with VTE's "child-exited" and
//! "termprop-changed" signals.

#![forbid(unsafe_code)]

use crate::terminal::vt_pty::{close_pid, GPid, Pty};
use crate::terminal::vt_screen::{VtCell as Cell, VtScreen};
use gtk4::glib::subclass::Signal;
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk, pango};
use std::cell::RefCell;
use std::ffi::CStr;
use std::sync::OnceLock;

const TERM_SCROLLBACK: i32 = 10000;
const WHEEL_LINES: f64 = 3.0;

// vt_screen.rs
use crate::terminal::vt_screen::{
    VtChanges, VtModes, VT_ATTR_BOLD, VT_ATTR_DIM, VT_ATTR_HIDDEN, VT_ATTR_INVERSE, VT_ATTR_ITALIC, VT_ATTR_STRIKE,
    VT_ATTR_UNDERLINE, VT_ATTR_WIDE_TAIL,
};

/// VTE_PROPERTY_ID_XTERM_TITLE
pub const VTE_PROPERTY_ID_XTERM_TITLE: i32 = 1;
const VTE_TERMPROP_XTERM_TITLE: &str = "xterm.title";

/// A colour, compared exactly as gdk_rgba_equal() does
#[derive(Clone, Copy, PartialEq)]
struct Rgba {
    red: f32,
    green: f32,
    blue: f32,
    alpha: f32,
}

impl Rgba {
    fn gdk(self) -> gdk::RGBA {
        gdk::RGBA::new(self.red, self.green, self.blue, self.alpha)
    }

    fn of(c: &gdk::RGBA) -> Rgba {
        Rgba { red: c.red(), green: c.green(), blue: c.blue(), alpha: c.alpha() }
    }
}

fn rgba(r: f64, g: f64, b: f64) -> Rgba {
    Rgba { red: r as f32, green: g as f32, blue: b as f32, alpha: 1.0 }
}

/// No process (a GPid of 0 / NULL)
fn no_pid() -> GPid {
    #[cfg(windows)]
    {
        std::ptr::null_mut()
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// The terminal's state
struct State {
    screen: VtScreen,
    pid: Option<glib::Pid>,
    child_watch: Option<glib::SourceId>,

    fg: Rgba,
    bg: Rgba,
    palette: [Rgba; 16],
    cursor: Rgba,
    highlight: Rgba,
    has_cursor_color: bool,
    has_highlight: bool,
    font: Option<pango::FontDescription>,
    cell_w: f64,
    cell_h: i32,

    scroll: i32, // lines scrolled back into the scrollback
    wheel: f64,  // partial lines of smooth scrolling
    focused: bool,
    im_focused: bool, // im told of the focus (once: see im_focus_in())

    // Selection from the anchor to the end, rows as VtScreen::line() rows
    // plus VtScreen::scrolled() (they stay on their line as output scrolls)
    has_selection: bool,
    sel_row0: i64,
    sel_row1: i64,
    sel_col0: i32,
    sel_col1: i32,
    drag_x: f64, // where the drag started, in pixels and as a cell
    drag_y: f64,
    drag_row: i64,
    drag_col: i32,
}

impl Default for State {
    fn default() -> Self {
        // Until set_colors(): light grey on black, xterm-like palette
        let palette = std::array::from_fn(|i| {
            let v = if i >= 8 { 1.0 } else { 0.8 };
            if i == 7 || i == 8 {
                let g = if i == 7 { 0.8 } else { 0.5 };
                rgba(g, g, g)
            } else {
                rgba(
                    if i & 1 != 0 { v } else { 0.0 },
                    if i & 2 != 0 { v } else { 0.0 },
                    if i & 4 != 0 { v } else { 0.0 },
                )
            }
        });
        let zero = Rgba { red: 0.0, green: 0.0, blue: 0.0, alpha: 0.0 };
        State {
            screen: VtScreen::new(80, 24, TERM_SCROLLBACK),
            pid: None,
            child_watch: None,
            fg: rgba(0.85, 0.85, 0.85),
            bg: rgba(0.0, 0.0, 0.0),
            palette,
            cursor: zero,
            highlight: zero,
            has_cursor_color: false,
            has_highlight: false,
            font: None,
            cell_w: 0.0,
            cell_h: 0,
            scroll: 0,
            wheel: 0.0,
            focused: false,
            im_focused: false,
            has_selection: false,
            sel_row0: 0,
            sel_row1: 0,
            sel_col0: 0,
            sel_col1: 0,
            drag_x: 0.0,
            drag_y: 0.0,
            drag_row: 0,
            drag_col: 0,
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Terminal {
        pub(super) st: RefCell<State>,
        /// The program's pty, None when none runs (apart from st: its
        /// output comes back into st)
        pub(super) pty: RefCell<Option<Pty>>,
        /// The input method (client widget set in realize)
        pub(super) im: RefCell<Option<gtk4::IMMulticontext>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Terminal {
        const NAME: &'static str = "VteTerminal";
        type Type = super::Terminal;
        type ParentType = gtk4::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("vte-terminal");
        }
    }

    impl ObjectImpl for Terminal {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("child-exited").param_types([i32::static_type()]).run_last().build(),
                    Signal::builder("termprop-changed")
                        .param_types([String::static_type()])
                        .run_last()
                        .detailed()
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            setup(&self.obj());
        }

        fn dispose(&self) {
            let (watch, pid) = {
                let mut st = self.st.borrow_mut();
                (st.child_watch.take(), st.pid.take())
            };
            if let Some(id) = watch {
                id.remove();
            }
            drop(self.pty.take()); // ends the shell
            if let Some(pid) = pid {
                #[cfg(windows)]
                close_pid(pid.0);
                #[cfg(not(windows))]
                {
                    // No zombie
                    let _ = glib::child_watch_add_local(pid, |pid, _| close_pid(pid.0));
                }
            }
            if let Some(im) = self.im.take() {
                im.set_client_widget(None::<&gtk4::Widget>);
            }
        }
    }

    impl WidgetImpl for Terminal {
        /// The IM context follows the native surface, as in GtkText: on
        /// Windows the IME context registers a display message filter on
        /// focus-in and can only remove it while it still knows the surface,
        /// so it must be focused out and detached before unrealize, or the
        /// filter outlives the context (crash).
        fn realize(&self) {
            self.parent_realize();
            let obj = self.obj();
            if let Some(im) = im(&obj) {
                im.set_client_widget(Some(&*obj));
            }
            if self.st.borrow().focused {
                im_focus_in(&obj);
            }
        }

        fn unrealize(&self) {
            let obj = self.obj();
            im_focus_out(&obj); // realize focuses it in again while focused
            if let Some(im) = im(&obj) {
                im.set_client_widget(None::<&gtk4::Widget>);
            }
            self.parent_unrealize();
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let area = {
                let st = self.st.borrow();
                let all = graphene::Rect::new(0.0, 0.0, obj.width() as f32, obj.height() as f32);
                snapshot.append_color(&st.bg.gdk(), &all);
                let layout = obj.create_pango_layout(None);
                if let Some(font) = &st.font {
                    layout.set_font_description(Some(font));
                }
                let scrolled = st.screen.scrolled();
                for r in 0..st.screen.rows() {
                    let line = r - st.scroll;
                    let Some(cells) = st.screen.line(line) else { continue };
                    let y = r as f64 * st.cell_h as f64;
                    st.draw_backgrounds(snapshot, cells, line as i64 + scrolled, y);
                    st.draw_line_text(snapshot, &layout, cells, line as i64 + scrolled, y);
                }
                st.draw_cursor(snapshot, &layout)
            };
            if let (Some(area), Some(im)) = (area, im(&obj)) {
                im.set_cursor_location(&area);
            }
        }

        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let st = self.st.borrow();
            if orientation == gtk4::Orientation::Horizontal {
                ((st.cell_w * 2.0 + 0.999) as i32, (st.cell_w * 80.0 + 0.999) as i32, -1, -1)
            } else {
                (st.cell_h, st.cell_h * 24, -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let resized = {
                let mut st = self.st.borrow_mut();
                let cols = ((width as f64 / st.cell_w) as i32).max(1);
                let rows = (height / st.cell_h).max(1);
                if cols != st.screen.cols() || rows != st.screen.rows() {
                    st.screen.resize(cols, rows);
                    st.scroll = st.scroll.min(st.screen.scrollback());
                    Some((cols, rows))
                } else {
                    None
                }
            };
            if let Some((cols, rows)) = resized {
                if let Some(pty) = &*self.pty.borrow() {
                    pty.resize(cols, rows);
                }
            }
        }
    }
}

glib::wrapper! {
    /// The built-in terminal as a gtk4-rs widget
    pub struct Terminal(ObjectSubclass<imp::Terminal>) @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

/// The input method of t (None once disposed)
fn im(t: &Terminal) -> Option<gtk4::IMMulticontext> {
    t.imp().im.borrow().clone()
}

// ---------------------------------------------------------------------------
// Colours and metrics
// ---------------------------------------------------------------------------

impl State {
    fn color(&self, c: u32, foreground: bool) -> Rgba {
        match c >> 24 {
            1 => {
                let mut idx = c & 0xff;
                if idx < 16 {
                    return self.palette[idx as usize];
                }
                if idx < 232 {
                    idx -= 16;
                    let lv = [idx / 36, (idx / 6) % 6, idx % 6];
                    let v = lv.map(|l| if l == 0 { 0.0 } else { (l * 40 + 55) as f64 / 255.0 });
                    return rgba(v[0], v[1], v[2]);
                }
                let gray = (8 + (idx - 232) * 10) as f64 / 255.0;
                rgba(gray, gray, gray)
            }
            2 => rgba(((c >> 16) & 0xff) as f64 / 255.0, ((c >> 8) & 0xff) as f64 / 255.0, (c & 0xff) as f64 / 255.0),
            _ => {
                if foreground {
                    self.fg
                } else {
                    self.bg
                }
            }
        }
    }

    /// The selection with its start first
    fn ordered_selection(&self) -> (i64, i32, i64, i32) {
        let (mut r0, mut r1, mut c0, mut c1) = (self.sel_row0, self.sel_row1, self.sel_col0, self.sel_col1);
        if r0 > r1 || (r0 == r1 && c0 > c1) {
            std::mem::swap(&mut r0, &mut r1);
            std::mem::swap(&mut c0, &mut c1);
        }
        (r0, c0, r1, c1)
    }

    fn is_selected(&self, row: i64, col: i32) -> bool {
        if !self.has_selection {
            return false;
        }
        let (r0, c0, r1, c1) = self.ordered_selection();
        (row > r0 || (row == r0 && col >= c0)) && (row < r1 || (row == r1 && col < c1))
    }

    fn cell_colors(&self, cell: &Cell, selected: bool) -> (Rgba, Rgba) {
        let mut fg = self.color(cell.fg, true);
        let mut bg = self.color(cell.bg, false);
        if cell.attrs & VT_ATTR_INVERSE != 0 {
            std::mem::swap(&mut fg, &mut bg);
        }
        if selected {
            if self.has_highlight {
                bg = self.highlight;
            } else {
                std::mem::swap(&mut fg, &mut bg);
            }
        }
        if cell.attrs & VT_ATTR_DIM != 0 {
            fg.alpha *= 0.5;
        }
        (fg, bg)
    }
}

fn update_metrics(t: &Terminal) {
    let font = t.imp().st.borrow().font.clone();
    let layout = t.create_pango_layout(Some("MMMMMMMMMM"));
    if let Some(font) = &font {
        layout.set_font_description(Some(font));
    }
    let (_, logical) = layout.extents();
    let mut st = t.imp().st.borrow_mut();
    st.cell_w = (logical.width() as f64 / 10.0 / pango::SCALE as f64).max(1.0);
    st.cell_h = ((logical.height() + 1023) >> 10).max(1); // PANGO_PIXELS_CEIL
}

// ---------------------------------------------------------------------------
// Output and input
// ---------------------------------------------------------------------------

/// Bytes to the program, if one runs
fn pty_write(t: &Terminal, data: &[u8]) {
    if let Some(pty) = &*t.imp().pty.borrow() {
        pty.write(data);
    }
}

/// Bytes to the program as typed: the view comes back to the bottom
fn send(t: &Terminal, data: &[u8]) {
    if t.imp().pty.borrow().is_none() {
        return;
    }
    pty_write(t, data);
    let scrolled = {
        let mut st = t.imp().st.borrow_mut();
        let was = st.scroll != 0;
        st.scroll = 0;
        was
    };
    if scrolled {
        t.queue_draw();
    }
}

fn on_output(t: &Terminal, bytes: &[u8]) {
    let (changes, reply) = {
        let mut st = t.imp().st.borrow_mut();
        let before = st.screen.scrolled();
        let changes = st.screen.feed(bytes);
        let reply = st.screen.take_reply();
        // A view scrolled back stays on the same lines
        if st.scroll > 0 {
            st.scroll = (st.scroll as i64 + (st.screen.scrolled() - before)).min(st.screen.scrollback() as i64) as i32;
        }
        (changes, reply)
    };
    if !reply.is_empty() {
        pty_write(t, &reply);
    }
    if changes.contains(VtChanges::TITLE) {
        t.emit_by_name_with_details::<()>(
            "termprop-changed",
            glib::Quark::from_str(VTE_TERMPROP_XTERM_TITLE),
            &[&VTE_TERMPROP_XTERM_TITLE],
        );
    }
    if changes.contains(VtChanges::BELL) {
        t.error_bell();
    }
    t.queue_draw();
}

fn modes(t: &Terminal) -> VtModes {
    t.imp().st.borrow().screen.modes()
}

/// Pasted text: line breaks as Enter, no other control characters (they
/// could end a bracketed paste)
fn paste_text(t: &Terminal, bytes: &[u8]) {
    // Up to a NUL
    let bytes = bytes.split(|&b| b == 0).next().unwrap_or_default();
    if bytes.is_empty() {
        return;
    }
    let bracketed = modes(t).contains(VtModes::BRACKETED_PASTE);
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len() + 12);
    if bracketed {
        out.extend_from_slice(b"\x1b[200~");
    }
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            continue;
        }
        if b == b'\n' || b == b'\r' {
            out.push(b'\r');
        } else if b >= 0x20 || b == b'\t' {
            out.push(b);
        }
    }
    if bracketed {
        out.extend_from_slice(b"\x1b[201~");
    }
    send(t, &out);
}

/// The text of clipboard to the program (t kept until it comes)
fn paste_from(t: &Terminal, clipboard: &gdk::Clipboard) {
    let t = t.clone();
    clipboard.read_text_async(None::<&gtk4::gio::Cancellable>, move |res| {
        if let Ok(Some(text)) = res {
            paste_text(&t, text.as_bytes());
        }
    });
}

/// Keys without text: xterm sequences (modifiers as ESC [1;<m>X)
fn special_key(app_cursor: bool, keyval: gdk::Key, mods: gdk::ModifierType, out: &mut Vec<u8>) -> bool {
    use gdk::Key;
    let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
    let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
    let alt = mods.contains(gdk::ModifierType::ALT_MASK);
    let m = 1 + shift as i32 + if alt { 2 } else { 0 } + if ctrl { 4 } else { 0 };
    let mut letter = 0u8;
    let mut function = false;
    let mut tilde = 0;
    match keyval {
        Key::Up | Key::KP_Up => letter = b'A',
        Key::Down | Key::KP_Down => letter = b'B',
        Key::Right | Key::KP_Right => letter = b'C',
        Key::Left | Key::KP_Left => letter = b'D',
        Key::Home | Key::KP_Home => letter = b'H',
        Key::End | Key::KP_End => letter = b'F',
        Key::F1 => (letter, function) = (b'P', true),
        Key::F2 => (letter, function) = (b'Q', true),
        Key::F3 => (letter, function) = (b'R', true),
        Key::F4 => (letter, function) = (b'S', true),
        Key::Insert | Key::KP_Insert => tilde = 2,
        Key::Delete | Key::KP_Delete => tilde = 3,
        Key::Page_Up | Key::KP_Page_Up => tilde = 5,
        Key::Page_Down | Key::KP_Page_Down => tilde = 6,
        Key::F5 => tilde = 15,
        Key::F6 => tilde = 17,
        Key::F7 => tilde = 18,
        Key::F8 => tilde = 19,
        Key::F9 => tilde = 20,
        Key::F10 => tilde = 21,
        Key::F11 => tilde = 23,
        Key::F12 => tilde = 24,
        Key::Return | Key::KP_Enter | Key::ISO_Enter => {
            out.extend_from_slice(if alt { b"\x1b\r" } else { b"\r" });
            return true;
        }
        Key::BackSpace => {
            if alt {
                out.push(0x1b);
            }
            out.push(if ctrl { 0x08 } else { 0x7f });
            return true;
        }
        Key::Tab | Key::KP_Tab => {
            out.extend_from_slice(if shift { b"\x1b[Z" } else { b"\t" });
            return true;
        }
        Key::ISO_Left_Tab => {
            out.extend_from_slice(b"\x1b[Z");
            return true;
        }
        Key::Escape => {
            out.push(0x1b);
            return true;
        }
        _ => return false,
    }
    let text = if letter != 0 && m > 1 {
        format!("\x1b[1;{}{}", m, letter as char)
    } else if letter != 0 {
        format!("{}{}", if function || app_cursor { "\x1bO" } else { "\x1b[" }, letter as char)
    } else if m > 1 {
        format!("\x1b[{};{}~", tilde, m)
    } else {
        format!("\x1b[{}~", tilde)
    };
    out.extend_from_slice(text.as_bytes());
    true
}

/// Ctrl+key as a control character, if any
fn control_char(keyval: gdk::Key) -> Option<u8> {
    let k = keyval.to_lower().into_glib();
    if (b'a' as u32..=b'z' as u32).contains(&k) {
        return Some((k - b'a' as u32 + 1) as u8);
    }
    Some(match char::from_u32(k).unwrap_or('\0') {
        '@' | ' ' | '2' => 0,
        '[' | '3' => 27,
        '\\' | '4' => 28,
        ']' | '5' => 29,
        '^' | '6' => 30,
        '_' | '-' | '7' | '/' => 31,
        '8' => 127,
        _ => return None,
    })
}

fn scroll_view(t: &Terminal, lines: i32) {
    let changed = {
        let mut st = t.imp().st.borrow_mut();
        let scroll = (st.scroll + lines).clamp(0, st.screen.scrollback().max(0));
        let changed = scroll != st.scroll;
        st.scroll = scroll;
        changed
    };
    if changed {
        t.queue_draw();
    }
}

fn on_key_pressed(
    t: &Terminal,
    ctrl: &gtk4::EventControllerKey,
    keyval: gdk::Key,
    state: gdk::ModifierType,
) -> glib::Propagation {
    use gdk::ModifierType as M;
    let mods = state & (M::SHIFT_MASK | M::CONTROL_MASK | M::ALT_MASK);
    if mods == M::SHIFT_MASK && (keyval == gdk::Key::Page_Up || keyval == gdk::Key::Page_Down) {
        let page = (t.imp().st.borrow().screen.rows() - 1).max(1);
        scroll_view(t, if keyval == gdk::Key::Page_Up { page } else { -page });
        return glib::Propagation::Stop;
    }
    if t.imp().pty.borrow().is_none() {
        return glib::Propagation::Proceed;
    }
    let mut out: Vec<u8> = Vec::new();
    let app_cursor = modes(t).contains(VtModes::APP_CURSOR);
    let mut handled = special_key(app_cursor, keyval, mods, &mut out);
    let control = mods.contains(M::CONTROL_MASK);
    let alt = mods.contains(M::ALT_MASK);
    if !handled && control && !alt {
        if let Some(c) = control_char(keyval) {
            out.push(c);
            handled = true;
        }
    }
    if !handled && !alt && !control {
        if let (Some(event), Some(im)) = (ctrl.current_event(), im(t)) {
            if im.filter_keypress(&event) {
                return glib::Propagation::Stop; // the text comes with "commit"
            }
        }
    }
    if !handled {
        if let Some(uc) = keyval.to_unicode().filter(|c| !c.is_control()) {
            // Alt+key: ESC then the key; Ctrl+Alt is AltGr on Windows
            if alt && !control {
                out.push(0x1b);
            }
            let mut buf = [0u8; 4];
            out.extend_from_slice(uc.encode_utf8(&mut buf).as_bytes());
            handled = true;
        }
    }
    if handled {
        send(t, &out);
        glib::Propagation::Stop
    } else {
        glib::Propagation::Proceed
    }
}

/// Balanced focus calls: the Windows IME adds a message filter per focus-in
/// and removes it on focus-out, only while it knows the surface
fn im_focus_in(t: &Terminal) {
    if !t.imp().st.borrow().im_focused && t.is_realized() {
        if let Some(im) = im(t) {
            im.focus_in();
        }
        t.imp().st.borrow_mut().im_focused = true;
    }
}

fn im_focus_out(t: &Terminal) {
    if t.imp().st.borrow().im_focused {
        if let Some(im) = im(t) {
            im.focus_out();
        }
        t.imp().st.borrow_mut().im_focused = false;
    }
}

fn on_focus_enter(t: &Terminal) {
    t.imp().st.borrow_mut().focused = true;
    im_focus_in(t);
    if modes(t).contains(VtModes::FOCUS_EVENTS) {
        pty_write(t, b"\x1b[I");
    }
    t.queue_draw();
}

fn on_focus_leave(t: &Terminal) {
    im_focus_out(t);
    t.imp().st.borrow_mut().focused = false;
    if modes(t).contains(VtModes::FOCUS_EVENTS) {
        pty_write(t, b"\x1b[O");
    }
    t.queue_draw();
}

// ---------------------------------------------------------------------------
// Mouse: selection, wheel, middle-click paste
// ---------------------------------------------------------------------------

impl State {
    /// Cell boundary nearest to (x, y): row as stored in the selection
    fn point_to_cell(&self, x: f64, y: f64) -> (i64, i32) {
        let mut view_row = (y / self.cell_h as f64) as i32;
        if y < 0.0 {
            view_row = -1;
        }
        view_row = view_row.clamp(-1, self.screen.rows().max(-1));
        let row = view_row as i64 - self.scroll as i64 + self.screen.scrolled();
        let col = ((x / self.cell_w + 0.5) as i32).clamp(0, self.screen.cols().max(0));
        (row, col)
    }

    fn selection_text(&self) -> Option<Vec<u8>> {
        if !self.has_selection {
            return None;
        }
        let (r0, c0, r1, c1) = self.ordered_selection();
        let base = self.screen.scrolled();
        let text = self.screen.text((r0 - base) as i32, c0, (r1 - base) as i32, c1);
        // Up to a NUL
        Some(text.split(|&b| b == 0).next().unwrap_or_default().to_vec())
    }
}

fn selection_to_primary(t: &Terminal) {
    let text = t.imp().st.borrow().selection_text();
    if let Some(text) = text.filter(|s| !s.is_empty()) {
        t.primary_clipboard().set_text(&String::from_utf8_lossy(&text));
    }
}

/// The selection changes only once the pointer moves to another cell (a
/// double click keeps its word)
fn on_drag_begin(t: &Terminal, x: f64, y: f64) {
    t.grab_focus();
    let mut st = t.imp().st.borrow_mut();
    st.drag_x = x;
    st.drag_y = y;
    (st.drag_row, st.drag_col) = st.point_to_cell(x, y);
}

fn on_drag_update(t: &Terminal, dx: f64, dy: f64) {
    {
        let mut st = t.imp().st.borrow_mut();
        let (row, col) = st.point_to_cell(st.drag_x + dx, st.drag_y + dy);
        let moved = row != st.drag_row || col != st.drag_col;
        if !moved
            || (st.has_selection
                && row == st.sel_row1
                && col == st.sel_col1
                && st.sel_row0 == st.drag_row
                && st.sel_col0 == st.drag_col)
        {
            return;
        }
        st.sel_row0 = st.drag_row;
        st.sel_col0 = st.drag_col;
        st.sel_row1 = row;
        st.sel_col1 = col;
        st.has_selection = true;
    }
    t.queue_draw();
}

/// A character of a word for a double click (only the
/// low byte of c counts, a low byte of 0 matches)
fn word_char(c: u32) -> bool {
    c != 0
        && (is_alnum(c) || {
            let low = (c & 0xff) as u8;
            low == 0 || b"-_./~:@%+#=?&".contains(&low)
        })
}

/// g_unichar_isalnum(): a letter or a number of Unicode
fn is_alnum(c: u32) -> bool {
    use glib::UnicodeType as U;
    char::from_u32(c).is_some_and(|ch| {
        matches!(
            glib::Unichar::unicode_type(ch),
            U::LowercaseLetter
                | U::UppercaseLetter
                | U::TitlecaseLetter
                | U::ModifierLetter
                | U::OtherLetter
                | U::DecimalNumber
                | U::LetterNumber
                | U::OtherNumber
        )
    })
}

/// Double click: the word under the pointer; triple click: the line
fn on_click(t: &Terminal, n_press: i32, x: f64, y: f64) {
    if n_press < 2 {
        let had = std::mem::replace(&mut t.imp().st.borrow_mut().has_selection, false);
        if had {
            t.queue_draw(); // a click drops the selection
        }
        return;
    }
    {
        let mut st = t.imp().st.borrow_mut();
        let view_row = ((y / st.cell_h as f64) as i32).clamp(0, (st.screen.rows() - 1).max(0));
        let line = view_row - st.scroll;
        let Some(cells) = st.screen.line(line) else { return };
        let len = cells.len() as i32;
        if cells.is_empty() {
            return;
        }
        let col = ((x / st.cell_w) as i32).clamp(0, len - 1);
        let (mut from, mut to) = (0, len);
        if n_press == 2 {
            if !word_char(cells[col as usize].ch) {
                return;
            }
            from = col;
            to = col + 1;
            while from > 0
                && (word_char(cells[from as usize - 1].ch) || cells[from as usize].attrs & VT_ATTR_WIDE_TAIL != 0)
            {
                from -= 1;
            }
            while to < len && (word_char(cells[to as usize].ch) || cells[to as usize].attrs & VT_ATTR_WIDE_TAIL != 0) {
                to += 1;
            }
        }
        let row = line as i64 + st.screen.scrolled();
        st.sel_row0 = row;
        st.sel_row1 = row;
        st.sel_col0 = from;
        st.sel_col1 = to;
        st.has_selection = true;
    }
    selection_to_primary(t);
    t.queue_draw();
}

fn on_middle_click(t: &Terminal) {
    t.grab_focus();
    paste_from(t, &t.primary_clipboard());
}

fn on_scroll(t: &Terminal, ctrl: &gtk4::EventControllerScroll, dy: f64) -> glib::Propagation {
    let pixels = ctrl.unit() == gdk::ScrollUnit::Surface;
    let lines = {
        let mut st = t.imp().st.borrow_mut();
        st.wheel += if pixels { dy / st.cell_h as f64 } else { dy * WHEEL_LINES };
        let lines = st.wheel as i32;
        st.wheel -= lines as f64;
        lines
    };
    if lines == 0 {
        return glib::Propagation::Stop;
    }
    let m = modes(t);
    if m.contains(VtModes::ALT_SCREEN) {
        // Full-screen programs (less, vim): the wheel moves their cursor
        let app = m.contains(VtModes::APP_CURSOR);
        let key: &[u8] = if lines < 0 {
            if app {
                b"\x1bOA"
            } else {
                b"\x1b[A"
            }
        } else if app {
            b"\x1bOB"
        } else {
            b"\x1b[B"
        };
        for _ in 0..lines.abs() {
            pty_write(t, key);
        }
        return glib::Propagation::Stop;
    }
    scroll_view(t, -lines);
    glib::Propagation::Stop
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

fn draw_text(snapshot: &gtk4::Snapshot, layout: &pango::Layout, text: &str, attrs: u16, color: Rgba, x: f64, y: f64) {
    layout.set_text(text);
    let list = pango::AttrList::new();
    if attrs & VT_ATTR_BOLD != 0 {
        list.insert(pango::AttrInt::new_weight(pango::Weight::Bold));
    }
    if attrs & VT_ATTR_ITALIC != 0 {
        list.insert(pango::AttrInt::new_style(pango::Style::Italic));
    }
    if attrs & VT_ATTR_UNDERLINE != 0 {
        list.insert(pango::AttrInt::new_underline(pango::Underline::Single));
    }
    if attrs & VT_ATTR_STRIKE != 0 {
        list.insert(pango::AttrInt::new_strikethrough(true));
    }
    layout.set_attributes(Some(&list));
    snapshot.save();
    snapshot.translate(&graphene::Point::new(x as f32, y as f32));
    snapshot.append_layout(layout, &color.gdk());
    snapshot.restore();
}

/// The UTF-8 of a cell's character
fn char_text(ch: u32, buf: &mut [u8; 4]) -> &str {
    char::from_u32(ch).unwrap_or(char::REPLACEMENT_CHARACTER).encode_utf8(buf)
}

impl State {
    /// Backgrounds of one line that differ from the terminal's
    fn draw_backgrounds(&self, snapshot: &gtk4::Snapshot, cells: &[Cell], row: i64, y: f64) {
        let len = cells.len() as i32;
        let mut start: i32 = -1;
        let mut run_bg = self.bg;
        for c in 0..=len {
            let mut bg = self.bg;
            let mut colored = false;
            if c < len {
                bg = self.cell_colors(&cells[c as usize], self.is_selected(row, c)).1;
                colored = bg != self.bg;
            }
            if start >= 0 && (!colored || bg != run_bg) {
                let r = graphene::Rect::new(
                    (start as f64 * self.cell_w) as f32,
                    y as f32,
                    ((c - start) as f64 * self.cell_w) as f32,
                    self.cell_h as f32,
                );
                snapshot.append_color(&run_bg.gdk(), &r);
                start = -1;
            }
            if colored && start < 0 {
                start = c;
                run_bg = bg;
            }
        }
    }

    /// Text of one line: runs of ASCII cells of one style, other characters one
    /// by one at their cell (fallback fonts may be wider)
    fn draw_line_text(&self, snapshot: &gtk4::Snapshot, layout: &pango::Layout, cells: &[Cell], row: i64, y: f64) {
        let len = cells.len() as i32;
        let mut run = String::new();
        let (mut run_start, mut run_end): (i32, i32) = (0, 0);
        let mut run_style: u16 = 0;
        let mut run_fg = self.fg;
        for c in 0..=len {
            let cell = if c < len { Some(&cells[c as usize]) } else { None };
            if cell.is_some_and(|cell| cell.attrs & VT_ATTR_WIDE_TAIL != 0) {
                continue;
            }
            let ch = match cell {
                Some(cell) if cell.ch != 0 => cell.ch,
                _ => b' ' as u32,
            };
            let style = cell
                .map_or(0, |cell| cell.attrs & (VT_ATTR_BOLD | VT_ATTR_ITALIC | VT_ATTR_UNDERLINE | VT_ATTR_STRIKE));
            let mut fg = self.fg;
            if let Some(cell) = cell {
                fg = self.cell_colors(cell, self.is_selected(row, c)).0;
            }
            let blank = match cell {
                None => true,
                Some(cell) => {
                    cell.attrs & VT_ATTR_HIDDEN != 0
                        || (ch == b' ' as u32 && style & (VT_ATTR_UNDERLINE | VT_ATTR_STRIKE) == 0)
                }
            };
            let ascii = ch < 0x80;
            if !run.is_empty() && (blank || !ascii || style != run_style || c != run_end || fg != run_fg) {
                draw_text(snapshot, layout, &run, run_style, run_fg, run_start as f64 * self.cell_w, y);
                run.clear();
            }
            if blank {
                continue;
            }
            if !ascii {
                let mut buf = [0u8; 4];
                draw_text(snapshot, layout, char_text(ch, &mut buf), style, fg, c as f64 * self.cell_w, y);
                continue;
            }
            if run.is_empty() {
                run_start = c;
                run_style = style;
                run_fg = fg;
            }
            run.push(ch as u8 as char);
            run_end = c + 1;
        }
    }

    /// The cursor; returns its area for the input method (None when not drawn)
    fn draw_cursor(&self, snapshot: &gtk4::Snapshot, layout: &pango::Layout) -> Option<gdk::Rectangle> {
        if self.screen.modes().contains(VtModes::CURSOR_HIDDEN) {
            return None;
        }
        let (cy, cx) = self.screen.cursor();
        let view_row = cy + self.scroll;
        if view_row >= self.screen.rows() {
            return None;
        }
        let cells = self.screen.line(cy)?;
        let len = cells.len() as i32;
        if cx >= len {
            return None;
        }
        let width = if cx + 1 < len && cells[cx as usize + 1].attrs & VT_ATTR_WIDE_TAIL != 0 { 2 } else { 1 };
        let r = graphene::Rect::new(
            (cx as f64 * self.cell_w) as f32,
            (view_row * self.cell_h) as f32,
            (width as f64 * self.cell_w) as f32,
            self.cell_h as f32,
        );
        let color = if self.has_cursor_color { self.cursor } else { self.fg };
        let area = gdk::Rectangle::new(r.x() as i32, r.y() as i32, r.width() as i32, r.height() as i32);
        if !self.focused {
            let rr = gsk::RoundedRect::from_rect(r, 0.0);
            snapshot.append_border(&rr, &[1.0; 4], &[color.gdk(), color.gdk(), color.gdk(), color.gdk()]);
            return Some(area);
        }
        snapshot.append_color(&color.gdk(), &r);
        let ch = cells[cx as usize].ch;
        if ch != 0 && ch != b' ' as u32 {
            let mut buf = [0u8; 4];
            draw_text(
                snapshot,
                layout,
                char_text(ch, &mut buf),
                cells[cx as usize].attrs,
                self.bg,
                r.x() as f64,
                r.y() as f64,
            );
        }
        Some(area)
    }
}

// ---------------------------------------------------------------------------
// Child process
// ---------------------------------------------------------------------------

/// "child-exited" when pid ends
fn watch_child(t: &Terminal, pid: glib::Pid) {
    let old = t.imp().st.borrow_mut().child_watch.take();
    if let Some(id) = old {
        id.remove();
    }
    let weak = t.downgrade();
    let id = glib::child_watch_add_local(pid, move |pid, status| {
        // Removed with the terminal (dispose): it is alive
        let Some(t) = weak.upgrade() else { return };
        {
            let mut st = t.imp().st.borrow_mut();
            drop(st.child_watch.take()); // the source ends after this call
            st.pid = None;
        }
        close_pid(pid.0);
        drop(t.imp().pty.take());
        t.emit_by_name::<()>("child-exited", &[&status]);
    });
    let mut st = t.imp().st.borrow_mut();
    st.pid = Some(pid);
    st.child_watch = Some(id);
}

/// Runs args now in t (env None: this process's environment): the
/// process, or the error (also shown on the screen)
fn spawn_now(
    t: &Terminal,
    cwd: Option<&CStr>,
    args: &[&CStr],
    env: Option<&[&CStr]>,
    search_path: bool,
) -> (GPid, Option<glib::Error>) {
    let mut error: Option<glib::Error> = None;
    let mut pid: GPid = no_pid();
    let mut spawned = false;
    if t.imp().pty.borrow().is_some() {
        error = Some(glib::Error::new(gtk4::gio::IOErrorEnum::Busy, "The terminal already runs a program"));
    } else {
        let (cols, rows) = {
            let st = t.imp().st.borrow();
            (st.screen.cols(), st.screen.rows())
        };
        let weak = t.downgrade();
        let output = Box::new(move |data: &[u8]| {
            if let Some(t) = weak.upgrade() {
                on_output(&t, data);
            }
        });
        match Pty::spawn(args, cwd, env, search_path, cols, rows, output) {
            Ok((pty, child)) => {
                t.imp().pty.replace(Some(pty));
                pid = child;
                spawned = true;
            }
            Err(e) => error = Some(e),
        }
    }
    let no_pty = t.imp().pty.borrow().is_none();
    if let (true, Some(e)) = (no_pty, &error) {
        t.imp().st.borrow_mut().screen.feed(format!("[ {} ]\r\n", e.message()).as_bytes());
        t.queue_draw();
    }
    // As VTE: the child is watched here, the error stays ours. Busy: the
    // running program stays watched
    if spawned {
        watch_child(t, glib::Pid(pid));
    }
    (pid, error)
}

/// What the widget does by itself, set up once built (constructed())
fn setup(t: &Terminal) {
    t.set_focusable(true);
    t.set_focus_on_click(true);
    t.set_overflow(gtk4::Overflow::Hidden);
    t.set_cursor_from_name(Some("text"));
    update_metrics(t);

    let context = gtk4::IMMulticontext::new(); // client widget set in realize
    context.set_use_preedit(false);
    context.connect_commit(glib::clone!(
        #[weak]
        t,
        move |_, text| send(&t, text.as_bytes())
    ));
    t.imp().im.replace(Some(context));

    let keys = gtk4::EventControllerKey::new();
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        t,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |ctrl, keyval, _, state| on_key_pressed(&t, ctrl, keyval, state)
    ));
    keys.connect_key_released(glib::clone!(
        #[weak]
        t,
        move |ctrl, _, _, _| {
            if let (Some(event), Some(im)) = (ctrl.current_event(), im(&t)) {
                im.filter_keypress(&event);
            }
        }
    ));
    t.add_controller(keys);

    let focus = gtk4::EventControllerFocus::new();
    focus.connect_enter(glib::clone!(
        #[weak]
        t,
        move |_| on_focus_enter(&t)
    ));
    focus.connect_leave(glib::clone!(
        #[weak]
        t,
        move |_| on_focus_leave(&t)
    ));
    t.add_controller(focus);

    let drag = gtk4::GestureDrag::new();
    drag.set_button(gdk::BUTTON_PRIMARY);
    drag.connect_drag_begin(glib::clone!(
        #[weak]
        t,
        move |_, x, y| on_drag_begin(&t, x, y)
    ));
    drag.connect_drag_update(glib::clone!(
        #[weak]
        t,
        move |_, dx, dy| on_drag_update(&t, dx, dy)
    ));
    drag.connect_drag_end(glib::clone!(
        #[weak]
        t,
        move |_, _, _| selection_to_primary(&t)
    ));
    t.add_controller(drag);

    let click = gtk4::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    click.connect_pressed(glib::clone!(
        #[weak]
        t,
        move |_, n, x, y| on_click(&t, n, x, y)
    ));
    t.add_controller(click);

    let middle = gtk4::GestureClick::new();
    middle.set_button(gdk::BUTTON_MIDDLE);
    middle.connect_pressed(glib::clone!(
        #[weak]
        t,
        move |_, _, _, _| on_middle_click(&t)
    ));
    t.add_controller(middle);

    let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
    wheel.connect_scroll(glib::clone!(
        #[weak]
        t,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |ctrl, _, dy| on_scroll(&t, ctrl, dy)
    ));
    t.add_controller(wheel);
}

// ---------------------------------------------------------------------------
// gtk4-rs API: the part of vte4's Terminal the terminal panel uses
// ---------------------------------------------------------------------------

/// VteFormat (vte4::Format): the copy is plain text
#[derive(Clone, Copy)]
pub enum Format {
    Text,
}

/// VtePtyFlags (vte4::PtyFlags): none is supported
#[derive(Clone, Copy)]
pub struct PtyFlags;

impl PtyFlags {
    pub const DEFAULT: PtyFlags = PtyFlags;
}

impl Default for Terminal {
    fn default() -> Self {
        Self::new()
    }
}

impl Terminal {
    pub fn new() -> Terminal {
        crate::gtk_glue::adopt();
        glib::Object::new()
    }

    /// Text displayed directly on the terminal screen
    pub fn feed(&self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        self.imp().st.borrow_mut().screen.feed(data);
        self.queue_draw();
    }

    /// Text written to the shell as if typed
    pub fn feed_child(&self, text: &[u8]) {
        send(self, text);
    }

    /// Text, background and palette (16 colours: the ANSI ones then the bright ones)
    pub fn set_colors(&self, foreground: Option<&gdk::RGBA>, background: Option<&gdk::RGBA>, palette: &[&gdk::RGBA]) {
        {
            let mut st = self.imp().st.borrow_mut();
            if let Some(c) = foreground {
                st.fg = Rgba::of(c);
            }
            if let Some(c) = background {
                st.bg = Rgba::of(c);
            }
            for (i, c) in palette.iter().take(16).enumerate() {
                st.palette[i] = Rgba::of(c);
            }
        }
        self.queue_draw();
    }

    pub fn set_color_cursor(&self, cursor_background: Option<&gdk::RGBA>) {
        {
            let mut st = self.imp().st.borrow_mut();
            st.has_cursor_color = cursor_background.is_some();
            if let Some(c) = cursor_background {
                st.cursor = Rgba::of(c);
            }
        }
        self.queue_draw();
    }

    pub fn set_color_highlight(&self, highlight_background: Option<&gdk::RGBA>) {
        {
            let mut st = self.imp().st.borrow_mut();
            st.has_highlight = highlight_background.is_some();
            if let Some(c) = highlight_background {
                st.highlight = Rgba::of(c);
            }
        }
        self.queue_draw();
    }

    pub fn set_font(&self, font_desc: Option<&pango::FontDescription>) {
        self.imp().st.borrow_mut().font = font_desc.cloned();
        update_metrics(self);
        self.queue_resize();
    }

    /// The selection to the clipboard
    pub fn copy_clipboard_format(&self, _format: Format) {
        let text = self.imp().st.borrow().selection_text().unwrap_or_default();
        if !text.is_empty() {
            self.clipboard().set_text(&String::from_utf8_lossy(&text));
        }
    }

    /// The clipboard to the shell
    pub fn paste_clipboard(&self) {
        paste_from(self, &self.clipboard());
    }

    /// A string property of the terminal (VTE_PROPERTY_ID_XTERM_TITLE: the
    /// title the shell set), if any
    pub fn termprop_string_by_id(&self, prop: i32) -> Option<Vec<u8>> {
        if prop != VTE_PROPERTY_ID_XTERM_TITLE {
            return None;
        }
        let st = self.imp().st.borrow();
        let title = st.screen.title().as_bytes();
        (!title.is_empty()).then(|| title.to_vec())
    }

    /// The title the shell set (VTE_PROPERTY_ID_XTERM_TITLE), if any
    pub fn xterm_title(&self) -> Option<Vec<u8>> {
        self.termprop_string_by_id(VTE_PROPERTY_ID_XTERM_TITLE)
    }

    /// Runs argv now (envv: variables added to this process's environment,
    /// as VTE does) and calls callback; child_setup, timeout and
    /// cancellable are not supported (ignored)
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_async<P: FnOnce(Result<glib::Pid, glib::Error>) + 'static, Q: Fn() + 'static>(
        &self,
        _pty_flags: PtyFlags,
        working_directory: Option<&str>,
        argv: &[&str],
        envv: &[&str],
        spawn_flags: glib::SpawnFlags,
        _child_setup: Q,
        _timeout: i32,
        _cancellable: Option<&impl IsA<gtk4::gio::Cancellable>>,
        callback: P,
    ) {
        let cs = |s: &str| std::ffi::CString::new(s).unwrap_or_default();
        let cwd = working_directory.map(cs);
        let args: Vec<std::ffi::CString> = argv.iter().map(|a| cs(a)).collect();
        let args: Vec<&std::ffi::CStr> = args.iter().map(|a| a.as_c_str()).collect();
        let env: Option<Vec<std::ffi::CString>> = (!envv.is_empty()).then(|| {
            let mut env: Vec<String> = glib::environ().iter().map(|v| v.to_string_lossy().into_owned()).collect();
            for v in envv {
                let prefix = format!("{}=", v.split('=').next().unwrap_or_default());
                match env.iter_mut().find(|e| e.starts_with(&prefix)) {
                    Some(e) => *e = v.to_string(),
                    None => env.push(v.to_string()),
                }
            }
            env.iter().map(|v| cs(v)).collect()
        });
        let env: Option<Vec<&std::ffi::CStr>> = env.as_ref().map(|e| e.iter().map(|v| v.as_c_str()).collect());
        let search_path = spawn_flags.contains(glib::SpawnFlags::SEARCH_PATH);
        let (pid, error) = spawn_now(self, cwd.as_deref(), &args, env.as_deref(), search_path);
        callback(match error {
            Some(e) => Err(e),
            None => Ok(glib::Pid(pid)),
        });
    }
}

//! Built-in terminal widget (terminal/term_widget.rs), for builds without
//! VTE (Windows): the part of the VTE API terminal uses, under VTE's names,
//! drawing a vt_screen fed by a vt_pty. Mouse: drag to select; wheel:
//! scrollback (arrow keys on the alternate screen); middle click pastes the
//! selection. Shift+PgUp / Shift+PgDn scroll a page.
//!
//! Written on the C API of GTK (a GtkWidget subclass registered by hand), as
//! the C was.

use crate::terminal::vt_pty::{GPid, Pty};
use gtk4::glib::translate::IntoGlibPtr;
use crate::terminal::vt_screen::{VtCell as Cell, VtScreen};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::graphene::ffi as graphene;
use gtk4::gsk::ffi as gsk;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::OnceLock;

/// VtePtyFlags
pub const VTE_PTY_DEFAULT: c_int = 0;

/// VteFormat
pub const VTE_FORMAT_TEXT: c_int = 1;

type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const TERM_SCROLLBACK: c_int = 10000;
const WHEEL_LINES: c_double = 3.0;

// vt_screen.rs
use crate::terminal::vt_screen::{VT_ATTR_BOLD, VT_ATTR_DIM, VT_ATTR_HIDDEN, VT_ATTR_INVERSE, VT_ATTR_ITALIC,
                                 VT_ATTR_STRIKE, VT_ATTR_UNDERLINE, VT_ATTR_WIDE_TAIL, VT_CHANGE_BELL,
                                 VT_CHANGE_TITLE, VT_MODE_ALT_SCREEN, VT_MODE_APP_CURSOR,
                                 VT_MODE_BRACKETED_PASTE, VT_MODE_CURSOR_HIDDEN, VT_MODE_FOCUS_EVENTS};

// term_widget.rs
const VTE_PROPERTY_ID_XTERM_TITLE: c_int = 1;
const VTE_TERMPROP_XTERM_TITLE: &CStr = c"xterm.title";

pub type VteTerminalSpawnAsyncCallback =
    Option<unsafe extern "C" fn(*mut VteTerminal, GPid, *mut gffi::GError, *mut c_void)>;

/// The widget (struct _VteTerminal)
#[repr(C)]
pub struct VteTerminal {
    parent_instance: gtk::GtkWidget,
    screen: *mut VtScreen,
    pty: Option<Pty>, // written None in init (the instance starts zeroed)
    pid: GPid,
    child_watch: c_uint,

    fg: gdk::GdkRGBA,
    bg: gdk::GdkRGBA,
    palette: [gdk::GdkRGBA; 16],
    cursor: gdk::GdkRGBA,
    highlight: gdk::GdkRGBA,
    has_cursor_color: bool,
    has_highlight: bool,
    font: *mut pango::PangoFontDescription,
    cell_w: c_double,
    cell_h: c_int,

    scroll: c_int,   // lines scrolled back into the scrollback
    wheel: c_double, // partial lines of smooth scrolling
    focused: bool,
    im: *mut gtk::GtkIMContext,
    im_focused: bool, // im told of the focus (once: see im_focus_in())

    // Selection from the anchor to the end, rows as VtScreen::line() rows
    // plus VtScreen::scrolled() (they stay on their line as output scrolls)
    has_selection: bool,
    sel_row0: i64,
    sel_row1: i64,
    sel_col0: c_int,
    sel_col1: c_int,
    drag_x: c_double, // where the drag started, in pixels and as a cell
    drag_y: c_double,
    drag_row: i64,
    drag_col: c_int,
}

#[repr(C)]
pub struct VteTerminalClass {
    parent_class: gtk::GtkWidgetClass,
}

static PARENT_CLASS: AtomicPtr<gtk::GtkWidgetClass> = AtomicPtr::new(null_mut());
static SIG_CHILD_EXITED: AtomicU32 = AtomicU32::new(0);
static SIG_TERMPROP_CHANGED: AtomicU32 = AtomicU32::new(0);

/// The type (G_DEFINE_FINAL_TYPE)
#[no_mangle]
pub extern "C" fn vte_terminal_get_type() -> gffi::GType {
    static TYPE: OnceLock<gffi::GType> = OnceLock::new();
    *TYPE.get_or_init(|| {
        // SAFETY: a type registered once, its class and instance structs above
        unsafe {
            gobject::g_type_register_static_simple(
                gtk::gtk_widget_get_type(),
                c"VteTerminal".as_ptr(),
                size_of::<VteTerminalClass>() as c_uint,
                Some(class_init),
                size_of::<VteTerminal>() as c_uint,
                Some(instance_init),
                gobject::G_TYPE_FLAG_FINAL,
            )
        }
    })
}

/// No process (a GPid of 0 / NULL)
fn no_pid() -> GPid {
    // SAFETY: an integer or a pointer, zero
    unsafe { std::mem::zeroed() }
}

unsafe fn widget(t: *mut VteTerminal) -> *mut gtk::GtkWidget {
    t.cast()
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

// ---------------------------------------------------------------------------
// Colours and metrics
// ---------------------------------------------------------------------------

fn rgba(r: c_double, g: c_double, b: c_double) -> gdk::GdkRGBA {
    gdk::GdkRGBA { red: r as f32, green: g as f32, blue: b as f32, alpha: 1.0 }
}

unsafe fn color_of(t: *const VteTerminal, c: u32, foreground: bool) -> gdk::GdkRGBA {
    match c >> 24 {
        1 => {
            let mut idx = c & 0xff;
            if idx < 16 {
                return (*t).palette[idx as usize];
            }
            if idx < 232 {
                idx -= 16;
                let lv = [idx / 36, (idx / 6) % 6, idx % 6];
                let v = lv.map(|l| if l == 0 { 0.0 } else { (l * 40 + 55) as c_double / 255.0 });
                return rgba(v[0], v[1], v[2]);
            }
            let gray = (8 + (idx - 232) * 10) as c_double / 255.0;
            rgba(gray, gray, gray)
        }
        2 => rgba(((c >> 16) & 0xff) as c_double / 255.0, ((c >> 8) & 0xff) as c_double / 255.0,
                  (c & 0xff) as c_double / 255.0),
        _ => {
            if foreground {
                (*t).fg
            } else {
                (*t).bg
            }
        }
    }
}

/// The selection with its start first
unsafe fn ordered_selection(t: *const VteTerminal) -> (i64, c_int, i64, c_int) {
    let (mut r0, mut r1, mut c0, mut c1) = ((*t).sel_row0, (*t).sel_row1, (*t).sel_col0, (*t).sel_col1);
    if r0 > r1 || (r0 == r1 && c0 > c1) {
        std::mem::swap(&mut r0, &mut r1);
        std::mem::swap(&mut c0, &mut c1);
    }
    (r0, c0, r1, c1)
}

unsafe fn is_selected(t: *const VteTerminal, row: i64, col: c_int) -> bool {
    if !(*t).has_selection {
        return false;
    }
    let (r0, c0, r1, c1) = ordered_selection(t);
    (row > r0 || (row == r0 && col >= c0)) && (row < r1 || (row == r1 && col < c1))
}

unsafe fn cell_colors(t: *const VteTerminal, cell: &Cell, selected: bool) -> (gdk::GdkRGBA, gdk::GdkRGBA) {
    let mut fg = color_of(t, cell.fg, true);
    let mut bg = color_of(t, cell.bg, false);
    if cell.attrs & VT_ATTR_INVERSE != 0 {
        std::mem::swap(&mut fg, &mut bg);
    }
    if selected {
        if (*t).has_highlight {
            bg = (*t).highlight;
        } else {
            std::mem::swap(&mut fg, &mut bg);
        }
    }
    if cell.attrs & VT_ATTR_DIM != 0 {
        fg.alpha *= 0.5;
    }
    (fg, bg)
}

unsafe fn rgba_equal(a: &gdk::GdkRGBA, b: &gdk::GdkRGBA) -> bool {
    gdk::gdk_rgba_equal((a as *const gdk::GdkRGBA).cast(), (b as *const gdk::GdkRGBA).cast()) != 0
}

unsafe fn update_metrics(t: *mut VteTerminal) {
    let layout = gtk::gtk_widget_create_pango_layout(widget(t), c"MMMMMMMMMM".as_ptr());
    if !(*t).font.is_null() {
        pango::pango_layout_set_font_description(layout, (*t).font);
    }
    let mut logical: pango::PangoRectangle = std::mem::zeroed();
    pango::pango_layout_get_extents(layout, null_mut(), &mut logical);
    (*t).cell_w = (logical.width as c_double / 10.0 / pango::PANGO_SCALE as c_double).max(1.0);
    (*t).cell_h = ((logical.height + 1023) >> 10).max(1); // PANGO_PIXELS_CEIL
    gobject::g_object_unref(layout.cast());
}

// ---------------------------------------------------------------------------
// Output and input
// ---------------------------------------------------------------------------

/// The strings of a NULL-terminated vector
unsafe fn strv_items<'a>(v: *mut *mut c_char) -> Vec<&'a CStr> {
    let mut out = Vec::new();
    let mut p = v;
    while !p.is_null() && !(*p).is_null() {
        out.push(CStr::from_ptr(*p));
        p = p.add(1);
    }
    out
}

/// Bytes to the program, if one runs
unsafe fn pty_write(t: *mut VteTerminal, data: &[u8]) {
    if let Some(pty) = &(*t).pty {
        pty.write(data);
    }
}

unsafe fn send(t: *mut VteTerminal, data: *const c_char, len: isize) {
    let Some(pty) = &(*t).pty else {
        return;
    };
    let len = if len < 0 { libc::strlen(data) } else { len as usize };
    pty.write(if len == 0 { &[] } else { std::slice::from_raw_parts(data.cast::<u8>(), len) });
    if (*t).scroll != 0 {
        (*t).scroll = 0;
        gtk::gtk_widget_queue_draw(widget(t));
    }
}

unsafe fn on_output(t: *mut VteTerminal, bytes: &[u8]) {
    let before = (*(*t).screen).scrolled();
    let changes = (*(*t).screen).feed(bytes);
    let reply = (*(*t).screen).take_reply();
    if !reply.is_empty() {
        pty_write(t, &reply);
    }
    // A view scrolled back stays on the same lines
    if (*t).scroll > 0 {
        (*t).scroll = ((*t).scroll as i64 + ((*(*t).screen).scrolled() - before))
            .min((*(*t).screen).scrollback() as i64) as c_int;
    }
    if changes & VT_CHANGE_TITLE != 0 {
        gobject::g_signal_emit(t.cast(), SIG_TERMPROP_CHANGED.load(Ordering::Relaxed),
                               gffi::g_quark_from_static_string(VTE_TERMPROP_XTERM_TITLE.as_ptr()),
                               VTE_TERMPROP_XTERM_TITLE.as_ptr());
    }
    if changes & VT_CHANGE_BELL != 0 {
        gtk::gtk_widget_error_bell(widget(t));
    }
    gtk::gtk_widget_queue_draw(widget(t));
}

/// Pasted text: line breaks as Enter, no other control characters (they
/// could end a bracketed paste)
unsafe fn paste_text(t: *mut VteTerminal, text: *const c_char) {
    if text.is_null() || *text == 0 {
        return;
    }
    let bracketed = (*(*t).screen).modes() & VT_MODE_BRACKETED_PASTE != 0;
    let bytes = CStr::from_ptr(text).to_bytes();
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
    send(t, out.as_ptr().cast(), out.len() as isize);
}

unsafe extern "C" fn on_paste_ready(source: *mut gobject::GObject, res: *mut gtk4::gio::ffi::GAsyncResult,
                                    data: *mut c_void) {
    let t = data as *mut VteTerminal;
    let text = gdk::gdk_clipboard_read_text_finish(source.cast(), res, null_mut());
    paste_text(t, text);
    gffi::g_free(text.cast());
    gobject::g_object_unref(t.cast());
}

unsafe fn paste_from(t: *mut VteTerminal, clipboard: *mut gdk::GdkClipboard) {
    gdk::gdk_clipboard_read_text_async(clipboard, null_mut(), Some(on_paste_ready),
                                       gobject::g_object_ref(t.cast()).cast());
}

unsafe extern "C" fn on_im_commit(_im: *mut gtk::GtkIMContext, text: *const c_char, data: *mut c_void) {
    send(data.cast(), text, -1);
}

/// Keys without text: xterm sequences (modifiers as ESC [1;<m>X)
#[allow(non_upper_case_globals)] // GDK_KEY_ names in the patterns
unsafe fn special_key(t: *mut VteTerminal, keyval: c_uint, mods: gdk::GdkModifierType, out: &mut Vec<u8>) -> bool {
    use gdk::*;
    let shift = mods & GDK_SHIFT_MASK != 0;
    let ctrl = mods & GDK_CONTROL_MASK != 0;
    let alt = mods & GDK_ALT_MASK != 0;
    let m = 1 + shift as c_int + if alt { 2 } else { 0 } + if ctrl { 4 } else { 0 };
    let app_cursor = (*(*t).screen).modes() & VT_MODE_APP_CURSOR != 0;
    let mut letter = 0u8;
    let mut function = false;
    let mut tilde = 0;
    let k = keyval as c_int;
    match k {
        GDK_KEY_Up | GDK_KEY_KP_Up => letter = b'A',
        GDK_KEY_Down | GDK_KEY_KP_Down => letter = b'B',
        GDK_KEY_Right | GDK_KEY_KP_Right => letter = b'C',
        GDK_KEY_Left | GDK_KEY_KP_Left => letter = b'D',
        GDK_KEY_Home | GDK_KEY_KP_Home => letter = b'H',
        GDK_KEY_End | GDK_KEY_KP_End => letter = b'F',
        GDK_KEY_F1 => (letter, function) = (b'P', true),
        GDK_KEY_F2 => (letter, function) = (b'Q', true),
        GDK_KEY_F3 => (letter, function) = (b'R', true),
        GDK_KEY_F4 => (letter, function) = (b'S', true),
        GDK_KEY_Insert | GDK_KEY_KP_Insert => tilde = 2,
        GDK_KEY_Delete | GDK_KEY_KP_Delete => tilde = 3,
        GDK_KEY_Page_Up | GDK_KEY_KP_Page_Up => tilde = 5,
        GDK_KEY_Page_Down | GDK_KEY_KP_Page_Down => tilde = 6,
        GDK_KEY_F5 => tilde = 15,
        GDK_KEY_F6 => tilde = 17,
        GDK_KEY_F7 => tilde = 18,
        GDK_KEY_F8 => tilde = 19,
        GDK_KEY_F9 => tilde = 20,
        GDK_KEY_F10 => tilde = 21,
        GDK_KEY_F11 => tilde = 23,
        GDK_KEY_F12 => tilde = 24,
        GDK_KEY_Return | GDK_KEY_KP_Enter | GDK_KEY_ISO_Enter => {
            out.extend_from_slice(if alt { b"\x1b\r" } else { b"\r" });
            return true;
        }
        GDK_KEY_BackSpace => {
            if alt {
                out.push(0x1b);
            }
            out.push(if ctrl { 0x08 } else { 0x7f });
            return true;
        }
        GDK_KEY_Tab | GDK_KEY_KP_Tab => {
            out.extend_from_slice(if shift { b"\x1b[Z" } else { b"\t" });
            return true;
        }
        GDK_KEY_ISO_Left_Tab => {
            out.extend_from_slice(b"\x1b[Z");
            return true;
        }
        GDK_KEY_Escape => {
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

/// Ctrl+key as a control character, -1 if none
unsafe fn control_char(keyval: c_uint) -> c_int {
    let k = gdk::gdk_keyval_to_lower(keyval);
    if (b'a' as c_uint..=b'z' as c_uint).contains(&k) {
        return (k - b'a' as c_uint + 1) as c_int;
    }
    match char::from_u32(k).unwrap_or('\0') {
        '@' | ' ' | '2' => 0,
        '[' | '3' => 27,
        '\\' | '4' => 28,
        ']' | '5' => 29,
        '^' | '6' => 30,
        '_' | '-' | '7' | '/' => 31,
        '8' => 127,
        _ => -1,
    }
}

unsafe fn scroll_view(t: *mut VteTerminal, lines: c_int) {
    let scroll = ((*t).scroll + lines).clamp(0, (*(*t).screen).scrollback().max(0));
    if scroll != (*t).scroll {
        (*t).scroll = scroll;
        gtk::gtk_widget_queue_draw(widget(t));
    }
}

unsafe extern "C" fn on_key_pressed(ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                    state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    use gdk::*;
    let t = data as *mut VteTerminal;
    let mods = state & (GDK_SHIFT_MASK | GDK_CONTROL_MASK | GDK_ALT_MASK);
    if mods == GDK_SHIFT_MASK && (keyval == GDK_KEY_Page_Up as c_uint || keyval == GDK_KEY_Page_Down as c_uint) {
        let page = ((*(*t).screen).rows() - 1).max(1);
        scroll_view(t, if keyval == GDK_KEY_Page_Up as c_uint { page } else { -page });
        return TRUE;
    }
    if (*t).pty.is_none() {
        return FALSE;
    }
    let mut out: Vec<u8> = Vec::new();
    let mut handled = special_key(t, keyval, mods, &mut out);
    let control = mods & GDK_CONTROL_MASK != 0;
    let alt = mods & GDK_ALT_MASK != 0;
    if !handled && control && !alt {
        let c = control_char(keyval);
        if c >= 0 {
            out.push(c as u8);
            handled = true;
        }
    }
    if !handled && !alt && !control {
        let event = gtk::gtk_event_controller_get_current_event(ctrl.cast());
        if !event.is_null() && gtk::gtk_im_context_filter_keypress((*t).im, event) != 0 {
            return TRUE; // the text comes with "commit"
        }
    }
    if !handled {
        let uc = gdk::gdk_keyval_to_unicode(keyval);
        if uc != 0 && gffi::g_unichar_iscntrl(uc) == 0 {
            // Alt+key: ESC then the key; Ctrl+Alt is AltGr on Windows
            if alt && !control {
                out.push(0x1b);
            }
            let mut buf = [0u8; 8];
            let n = gffi::g_unichar_to_utf8(uc, buf.as_mut_ptr().cast());
            out.extend_from_slice(&buf[..n as usize]);
            handled = true;
        }
    }
    if handled {
        send(t, out.as_ptr().cast(), out.len() as isize);
    }
    handled as Gboolean
}

unsafe extern "C" fn on_key_released(ctrl: *mut gtk::GtkEventControllerKey, _keyval: c_uint, _keycode: c_uint,
                                     _state: gdk::GdkModifierType, data: *mut c_void) {
    let t = data as *mut VteTerminal;
    let event = gtk::gtk_event_controller_get_current_event(ctrl.cast());
    if !event.is_null() {
        gtk::gtk_im_context_filter_keypress((*t).im, event);
    }
}

/// Balanced focus calls: the Windows IME adds a message filter per focus-in
/// and removes it on focus-out, only while it knows the surface
unsafe fn im_focus_in(t: *mut VteTerminal) {
    if !(*t).im_focused && gtk::gtk_widget_get_realized(widget(t)) != 0 {
        gtk::gtk_im_context_focus_in((*t).im);
        (*t).im_focused = true;
    }
}

unsafe fn im_focus_out(t: *mut VteTerminal) {
    if (*t).im_focused {
        gtk::gtk_im_context_focus_out((*t).im);
        (*t).im_focused = false;
    }
}

unsafe extern "C" fn on_focus_enter(_ctrl: *mut gtk::GtkEventControllerFocus, data: *mut c_void) {
    let t = data as *mut VteTerminal;
    (*t).focused = true;
    im_focus_in(t);
    if (*(*t).screen).modes() & VT_MODE_FOCUS_EVENTS != 0 {
        pty_write(t, b"\x1b[I");
    }
    gtk::gtk_widget_queue_draw(widget(t));
}

unsafe extern "C" fn on_focus_leave(_ctrl: *mut gtk::GtkEventControllerFocus, data: *mut c_void) {
    let t = data as *mut VteTerminal;
    im_focus_out(t);
    (*t).focused = false;
    if (*(*t).screen).modes() & VT_MODE_FOCUS_EVENTS != 0 {
        pty_write(t, b"\x1b[O");
    }
    gtk::gtk_widget_queue_draw(widget(t));
}

// ---------------------------------------------------------------------------
// Mouse: selection, wheel, middle-click paste
// ---------------------------------------------------------------------------

/// Cell boundary nearest to (x, y): row as stored in the selection
unsafe fn point_to_cell(t: *mut VteTerminal, x: c_double, y: c_double) -> (i64, c_int) {
    let mut view_row = (y / (*t).cell_h as c_double) as c_int;
    if y < 0.0 {
        view_row = -1;
    }
    view_row = view_row.clamp(-1, (*(*t).screen).rows().max(-1));
    let row = view_row as i64 - (*t).scroll as i64 + (*(*t).screen).scrolled();
    let col = ((x / (*t).cell_w + 0.5) as c_int).clamp(0, (*(*t).screen).cols().max(0));
    (row, col)
}

unsafe fn selection_text(t: *mut VteTerminal) -> *mut c_char {
    if !(*t).has_selection {
        return null_mut();
    }
    let (r0, c0, r1, c1) = ordered_selection(t);
    let base = (*(*t).screen).scrolled();
    crate::glib::strdup(&(*(*t).screen).text((r0 - base) as c_int, c0, (r1 - base) as c_int, c1))
}

unsafe fn selection_to_primary(t: *mut VteTerminal) {
    let text = selection_text(t);
    if !text.is_null() && *text != 0 {
        gdk::gdk_clipboard_set_text(gtk::gtk_widget_get_primary_clipboard(widget(t)), text);
    }
    gffi::g_free(text.cast());
}

/// The selection changes only once the pointer moves to another cell (a
/// double click keeps its word)
unsafe extern "C" fn on_drag_begin(_drag: *mut gtk::GtkGestureDrag, x: c_double, y: c_double, data: *mut c_void) {
    let t = data as *mut VteTerminal;
    gtk::gtk_widget_grab_focus(widget(t));
    (*t).drag_x = x;
    (*t).drag_y = y;
    ((*t).drag_row, (*t).drag_col) = point_to_cell(t, x, y);
}

unsafe extern "C" fn on_drag_update(_drag: *mut gtk::GtkGestureDrag, dx: c_double, dy: c_double, data: *mut c_void) {
    let t = data as *mut VteTerminal;
    let (row, col) = point_to_cell(t, (*t).drag_x + dx, (*t).drag_y + dy);
    let moved = row != (*t).drag_row || col != (*t).drag_col;
    if !moved
        || ((*t).has_selection
            && row == (*t).sel_row1
            && col == (*t).sel_col1
            && (*t).sel_row0 == (*t).drag_row
            && (*t).sel_col0 == (*t).drag_col)
    {
        return;
    }
    (*t).sel_row0 = (*t).drag_row;
    (*t).sel_col0 = (*t).drag_col;
    (*t).sel_row1 = row;
    (*t).sel_col1 = col;
    (*t).has_selection = true;
    gtk::gtk_widget_queue_draw(widget(t));
}

unsafe extern "C" fn on_drag_end(_drag: *mut gtk::GtkGestureDrag, _dx: c_double, _dy: c_double, data: *mut c_void) {
    selection_to_primary(data.cast());
}

/// A character of a word for a double click (as the C, which looked c up
/// with strchr(): only its low byte counts, a low byte of 0 matches)
fn word_char(c: u32) -> bool {
    // SAFETY: plain GLib character classes
    c != 0 && (unsafe { gffi::g_unichar_isalnum(c) } != 0 || {
        let low = (c & 0xff) as u8;
        low == 0 || b"-_./~:@%+#=?&".contains(&low)
    })
}

/// Double click: the word under the pointer; triple click: the line
unsafe extern "C" fn on_click(_click: *mut gtk::GtkGestureClick, n_press: c_int, x: c_double, y: c_double,
                              data: *mut c_void) {
    let t = data as *mut VteTerminal;
    if n_press < 2 {
        if (*t).has_selection {
            (*t).has_selection = false; // a click drops the selection
            gtk::gtk_widget_queue_draw(widget(t));
        }
        return;
    }
    let view_row = ((y / (*t).cell_h as c_double) as c_int).clamp(0, ((*(*t).screen).rows() - 1).max(0));
    let line = view_row - (*t).scroll;
    let Some(cells) = (*(*t).screen).line(line) else { return };
    let len = cells.len() as c_int;
    if cells.is_empty() {
        return;
    }
    let col = ((x / (*t).cell_w) as c_int).clamp(0, len - 1);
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
    let row = line as i64 + (*(*t).screen).scrolled();
    (*t).sel_row0 = row;
    (*t).sel_row1 = row;
    (*t).sel_col0 = from;
    (*t).sel_col1 = to;
    (*t).has_selection = true;
    selection_to_primary(t);
    gtk::gtk_widget_queue_draw(widget(t));
}

unsafe extern "C" fn on_middle_click(_click: *mut gtk::GtkGestureClick, _n_press: c_int, _x: c_double,
                                     _y: c_double, data: *mut c_void) {
    let t = data as *mut VteTerminal;
    gtk::gtk_widget_grab_focus(widget(t));
    paste_from(t, gtk::gtk_widget_get_primary_clipboard(widget(t)));
}

unsafe extern "C" fn on_scroll(ctrl: *mut gtk::GtkEventControllerScroll, _dx: c_double, dy: c_double,
                               data: *mut c_void) -> Gboolean {
    let t = data as *mut VteTerminal;
    let pixels = gtk::gtk_event_controller_scroll_get_unit(ctrl) == gdk::GDK_SCROLL_UNIT_SURFACE;
    (*t).wheel += if pixels { dy / (*t).cell_h as c_double } else { dy * WHEEL_LINES };
    let lines = (*t).wheel as c_int;
    (*t).wheel -= lines as c_double;
    if lines == 0 {
        return TRUE;
    }
    if (*(*t).screen).modes() & VT_MODE_ALT_SCREEN != 0 {
        // Full-screen programs (less, vim): the wheel moves their cursor
        let app = (*(*t).screen).modes() & VT_MODE_APP_CURSOR != 0;
        let key: &CStr = if lines < 0 {
            if app { c"\x1bOA" } else { c"\x1b[A" }
        } else if app {
            c"\x1bOB"
        } else {
            c"\x1b[B"
        };
        for _ in 0..lines.abs() {
            pty_write(t, &key.to_bytes()[..3]);
        }
        return TRUE;
    }
    scroll_view(t, -lines);
    TRUE
}

// ---------------------------------------------------------------------------
// Drawing and size
// ---------------------------------------------------------------------------

fn rect(x: f32, y: f32, w: f32, h: f32) -> graphene::graphene_rect_t {
    graphene::graphene_rect_t {
        origin: graphene::graphene_point_t { x, y },
        size: graphene::graphene_size_t { width: w, height: h },
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text(snapshot: *mut gtk::GtkSnapshot, layout: *mut pango::PangoLayout, text: *const c_char, len: c_int,
                    attrs: u16, color: &gdk::GdkRGBA, x: c_double, y: c_double) {
    pango::pango_layout_set_text(layout, text, len);
    let list = pango::pango_attr_list_new();
    if attrs & VT_ATTR_BOLD != 0 {
        pango::pango_attr_list_insert(list, pango::pango_attr_weight_new(pango::PANGO_WEIGHT_BOLD));
    }
    if attrs & VT_ATTR_ITALIC != 0 {
        pango::pango_attr_list_insert(list, pango::pango_attr_style_new(pango::PANGO_STYLE_ITALIC));
    }
    if attrs & VT_ATTR_UNDERLINE != 0 {
        pango::pango_attr_list_insert(list, pango::pango_attr_underline_new(pango::PANGO_UNDERLINE_SINGLE));
    }
    if attrs & VT_ATTR_STRIKE != 0 {
        pango::pango_attr_list_insert(list, pango::pango_attr_strikethrough_new(TRUE));
    }
    pango::pango_layout_set_attributes(layout, list);
    pango::pango_attr_list_unref(list);
    gtk::gtk_snapshot_save(snapshot);
    gtk::gtk_snapshot_translate(snapshot, &graphene::graphene_point_t { x: x as f32, y: y as f32 });
    gtk::gtk_snapshot_append_layout(snapshot, layout, color);
    gtk::gtk_snapshot_restore(snapshot);
}

/// Backgrounds of one line that differ from the terminal's
unsafe fn draw_backgrounds(t: *mut VteTerminal, snapshot: *mut gtk::GtkSnapshot, cells: &[Cell], row: i64, y: c_double) {
    let len = cells.len() as c_int;
    let mut start: c_int = -1;
    let mut run_bg = (*t).bg;
    for c in 0..=len {
        let mut bg = (*t).bg;
        let mut colored = false;
        if c < len {
            bg = cell_colors(t, &cells[c as usize], is_selected(t, row, c)).1;
            colored = !rgba_equal(&bg, &(*t).bg);
        }
        if start >= 0 && (!colored || !rgba_equal(&bg, &run_bg)) {
            let r = rect((start as c_double * (*t).cell_w) as f32, y as f32,
                         ((c - start) as c_double * (*t).cell_w) as f32, (*t).cell_h as f32);
            gtk::gtk_snapshot_append_color(snapshot, &run_bg, &r);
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
unsafe fn draw_line_text(t: *mut VteTerminal, snapshot: *mut gtk::GtkSnapshot, layout: *mut pango::PangoLayout,
                         cells: &[Cell], row: i64, y: c_double) {
    let len = cells.len() as c_int;
    let mut run: Vec<u8> = Vec::new();
    let (mut run_start, mut run_end): (c_int, c_int) = (0, 0);
    let mut run_style: u16 = 0;
    let mut run_fg = (*t).fg;
    for c in 0..=len {
        let cell = if c < len { Some(&cells[c as usize]) } else { None };
        if cell.is_some_and(|cell| cell.attrs & VT_ATTR_WIDE_TAIL != 0) {
            continue;
        }
        let ch = match cell {
            Some(cell) if cell.ch != 0 => cell.ch,
            _ => b' ' as u32,
        };
        let style = cell.map_or(0, |cell| cell.attrs & (VT_ATTR_BOLD | VT_ATTR_ITALIC | VT_ATTR_UNDERLINE | VT_ATTR_STRIKE));
        let mut fg = (*t).fg;
        if let Some(cell) = cell {
            fg = cell_colors(t, cell, is_selected(t, row, c)).0;
        }
        let blank = match cell {
            None => true,
            Some(cell) => {
                cell.attrs & VT_ATTR_HIDDEN != 0 || (ch == b' ' as u32 && style & (VT_ATTR_UNDERLINE | VT_ATTR_STRIKE) == 0)
            }
        };
        let ascii = ch < 0x80;
        if !run.is_empty() && (blank || !ascii || style != run_style || c != run_end || !rgba_equal(&fg, &run_fg)) {
            draw_text(snapshot, layout, run.as_ptr().cast(), run.len() as c_int, run_style, &run_fg,
                      run_start as c_double * (*t).cell_w, y);
            run.clear();
        }
        if blank {
            continue;
        }
        if !ascii {
            let mut buf = [0u8; 8];
            let n = gffi::g_unichar_to_utf8(ch, buf.as_mut_ptr().cast());
            draw_text(snapshot, layout, buf.as_ptr().cast(), n, style, &fg, c as c_double * (*t).cell_w, y);
            continue;
        }
        if run.is_empty() {
            run_start = c;
            run_style = style;
            run_fg = fg;
        }
        run.push(ch as u8);
        run_end = c + 1;
    }
}

unsafe fn draw_cursor(t: *mut VteTerminal, snapshot: *mut gtk::GtkSnapshot, layout: *mut pango::PangoLayout) {
    if (*(*t).screen).modes() & VT_MODE_CURSOR_HIDDEN != 0 {
        return;
    }
    let (cy, cx) = (*(*t).screen).cursor();
    let view_row = cy + (*t).scroll;
    if view_row >= (*(*t).screen).rows() {
        return;
    }
    let Some(cells) = (*(*t).screen).line(cy) else { return };
    let len = cells.len() as c_int;
    if cx >= len {
        return;
    }
    let width = if cx + 1 < len && cells[cx as usize + 1].attrs & VT_ATTR_WIDE_TAIL != 0 { 2 } else { 1 };
    let r = rect((cx as c_double * (*t).cell_w) as f32, (view_row * (*t).cell_h) as f32,
                 (width as c_double * (*t).cell_w) as f32, (*t).cell_h as f32);
    let color = if (*t).has_cursor_color { (*t).cursor } else { (*t).fg };
    let area = gdk::GdkRectangle {
        x: r.origin.x as c_int,
        y: r.origin.y as c_int,
        width: r.size.width as c_int,
        height: r.size.height as c_int,
    };
    gtk::gtk_im_context_set_cursor_location((*t).im, &area);
    if !(*t).focused {
        let mut rr: gsk::GskRoundedRect = std::mem::zeroed();
        gsk::gsk_rounded_rect_init_from_rect(&mut rr, &r, 0.0);
        let widths: [f32; 4] = [1.0; 4];
        let colors: [gdk::GdkRGBA; 4] = [color; 4];
        gtk::gtk_snapshot_append_border(snapshot, &rr, &widths, &colors);
        return;
    }
    gtk::gtk_snapshot_append_color(snapshot, &color, &r);
    let ch = cells[cx as usize].ch;
    if ch != 0 && ch != b' ' as u32 {
        let mut buf = [0u8; 8];
        let n = gffi::g_unichar_to_utf8(ch, buf.as_mut_ptr().cast());
        draw_text(snapshot, layout, buf.as_ptr().cast(), n, cells[cx as usize].attrs, &(*t).bg,
                  r.origin.x as c_double, r.origin.y as c_double);
    }
}

unsafe extern "C" fn vte_terminal_snapshot(w: *mut gtk::GtkWidget, snapshot: *mut gtk::GtkSnapshot) {
    let t = w as *mut VteTerminal;
    let all = rect(0.0, 0.0, gtk::gtk_widget_get_width(w) as f32, gtk::gtk_widget_get_height(w) as f32);
    gtk::gtk_snapshot_append_color(snapshot, &(*t).bg, &all);
    let layout = gtk::gtk_widget_create_pango_layout(w, null());
    if !(*t).font.is_null() {
        pango::pango_layout_set_font_description(layout, (*t).font);
    }
    let scrolled = (*(*t).screen).scrolled();
    for r in 0..(*(*t).screen).rows() {
        let line = r - (*t).scroll;
        let Some(cells) = (*(*t).screen).line(line) else { continue };
        let y = r as c_double * (*t).cell_h as c_double;
        draw_backgrounds(t, snapshot, cells, line as i64 + scrolled, y);
        draw_line_text(t, snapshot, layout, cells, line as i64 + scrolled, y);
    }
    draw_cursor(t, snapshot, layout);
    gobject::g_object_unref(layout.cast());
}

unsafe extern "C" fn vte_terminal_measure(w: *mut gtk::GtkWidget, orientation: gtk::GtkOrientation, _for_size: c_int,
                                          minimum: *mut c_int, natural: *mut c_int, minimum_baseline: *mut c_int,
                                          natural_baseline: *mut c_int) {
    let t = w as *mut VteTerminal;
    if orientation == gtk::GTK_ORIENTATION_HORIZONTAL {
        *minimum = ((*t).cell_w * 2.0 + 0.999) as c_int;
        *natural = ((*t).cell_w * 80.0 + 0.999) as c_int;
    } else {
        *minimum = (*t).cell_h;
        *natural = (*t).cell_h * 24;
    }
    *minimum_baseline = -1;
    *natural_baseline = -1;
}

unsafe extern "C" fn vte_terminal_size_allocate(w: *mut gtk::GtkWidget, width: c_int, height: c_int, _baseline: c_int) {
    let t = w as *mut VteTerminal;
    let cols = ((width as c_double / (*t).cell_w) as c_int).max(1);
    let rows = (height / (*t).cell_h).max(1);
    if cols != (*(*t).screen).cols() || rows != (*(*t).screen).rows() {
        (*(*t).screen).resize(cols, rows);
        if let Some(pty) = &(*t).pty {
            pty.resize(cols, rows);
        }
        (*t).scroll = (*t).scroll.min((*(*t).screen).scrollback());
    }
}

// ---------------------------------------------------------------------------
// Child process
// ---------------------------------------------------------------------------

unsafe extern "C" fn on_child_exit(pid: GPid, status: c_int, data: *mut c_void) {
    let t = data as *mut VteTerminal;
    (*t).child_watch = 0;
    (*t).pid = no_pid();
    gffi::g_spawn_close_pid(pid);
    (*t).pty = None;
    gobject::g_object_ref(t.cast());
    gobject::g_signal_emit(t.cast(), SIG_CHILD_EXITED.load(Ordering::Relaxed), 0, status);
    gobject::g_object_unref(t.cast());
}

#[cfg(not(windows))]
unsafe extern "C" fn reap_child(pid: GPid, _status: c_int, _data: *mut c_void) {
    gffi::g_spawn_close_pid(pid);
}

/// Runs args now in t (env None: this process's environment): the
/// process, or the error (also shown on the screen)
unsafe fn spawn_now(t: *mut VteTerminal, cwd: Option<&CStr>, args: &[&CStr], env: Option<&[&CStr]>, search_path: bool)
                    -> (GPid, Option<gtk4::glib::Error>) {
    let mut error: Option<gtk4::glib::Error> = None;
    let mut pid: GPid = no_pid();
    let mut spawned = false;
    if (*t).pty.is_some() {
        error = Some(gtk4::glib::Error::new(gtk4::gio::IOErrorEnum::Busy, "The terminal already runs a program"));
    } else {
        match Pty::spawn(args, cwd, env, search_path, (*(*t).screen).cols(), (*(*t).screen).rows(),
                         Box::new(move |data: &[u8]| on_output(t, data))) {
            Ok((pty, child)) => {
                (*t).pty = Some(pty);
                pid = child;
                spawned = true;
            }
            Err(e) => error = e,
        }
    }
    if let (true, Some(e)) = ((*t).pty.is_none(), &error) {
        (*(*t).screen).feed(format!("[ {} ]\r\n", e.message()).as_bytes());
        gtk::gtk_widget_queue_draw(widget(t));
    }
    // As VTE: the child is watched here, the error stays ours. Busy: the
    // running program stays watched (the C watched pid 0 in its place)
    if spawned {
        vte_terminal_watch_child(t, pid);
    }
    (pid, error)
}

/// Runs argv now and calls callback (which owns error). child_setup,
/// timeout and cancellable are not supported (ignored).
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn vte_terminal_spawn_async(t: *mut VteTerminal, _pty_flags: c_int,
                                                  working_directory: *const c_char, argv: *mut *mut c_char,
                                                  envv: *mut *mut c_char, spawn_flags: gffi::GSpawnFlags,
                                                  _child_setup: gffi::GSpawnChildSetupFunc,
                                                  child_setup_data: *mut c_void,
                                                  child_setup_data_destroy: gffi::GDestroyNotify, _timeout: c_int,
                                                  _cancellable: *mut c_void, callback: VteTerminalSpawnAsyncCallback,
                                                  user_data: *mut c_void) {
    if let Some(destroy) = child_setup_data_destroy {
        destroy(child_setup_data);
    }
    let args = strv_items(argv);
    let env = (!envv.is_null()).then(|| strv_items(envv));
    let cwd = (!working_directory.is_null()).then(|| CStr::from_ptr(working_directory));
    let (pid, error) = spawn_now(t, cwd, &args, env.as_deref(), spawn_flags & gffi::G_SPAWN_SEARCH_PATH != 0);
    let error: *mut gffi::GError = error.map_or(null_mut(), |e| e.into_glib_ptr());
    if let Some(callback) = callback {
        callback(t, pid, error, user_data);
    }
    if !error.is_null() {
        gffi::g_error_free(error);
    }
}

/// "child-exited" when pid ends
#[no_mangle]
pub unsafe extern "C" fn vte_terminal_watch_child(t: *mut VteTerminal, pid: GPid) {
    if (*t).child_watch != 0 {
        gffi::g_source_remove((*t).child_watch);
    }
    (*t).pid = pid;
    (*t).child_watch = gffi::g_child_watch_add(pid, Some(on_child_exit), t.cast());
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Text displayed directly on the terminal screen (len -1: up to the NUL)
#[no_mangle]
pub unsafe extern "C" fn vte_terminal_feed(t: *mut VteTerminal, data: *const c_char, length: isize) {
    if data.is_null() {
        return;
    }
    let len = if length < 0 { libc::strlen(data) } else { length as usize };
    if len == 0 {
        return;
    }
    (*(*t).screen).feed(std::slice::from_raw_parts(data.cast::<u8>(), len));
    gtk::gtk_widget_queue_draw(widget(t));
}

/// Text written to the shell as if typed (len -1: up to the NUL)
#[no_mangle]
pub unsafe extern "C" fn vte_terminal_feed_child(t: *mut VteTerminal, text: *const c_char, length: isize) {
    if !text.is_null() {
        send(t, text, length);
    }
}

/// VTE_PROPERTY_ID_XTERM_TITLE: the title the shell set, NULL if none
#[no_mangle]
pub unsafe extern "C" fn vte_terminal_get_termprop_string_by_id(t: *mut VteTerminal, prop: c_int,
                                                                size: *mut usize) -> *const c_char {
    let title = if prop == VTE_PROPERTY_ID_XTERM_TITLE { (*(*t).screen).title().as_ptr() } else { null() };
    if title.is_null() || *title == 0 {
        if !size.is_null() {
            *size = 0;
        }
        return null();
    }
    if !size.is_null() {
        *size = libc::strlen(title);
    }
    title
}

#[no_mangle]
pub unsafe extern "C" fn vte_terminal_new() -> *mut gtk::GtkWidget {
    gobject::g_object_new(vte_terminal_get_type(), null()).cast()
}

// ---------------------------------------------------------------------------
// GObject
// ---------------------------------------------------------------------------

fn parent_class() -> *mut gtk::GtkWidgetClass {
    PARENT_CLASS.load(Ordering::Relaxed)
}

/// The IM context follows the native surface, as in GtkText: on Windows the
/// IME context registers a display message filter on focus-in and can only
/// remove it while it still knows the surface, so it must be focused out and
/// detached before unrealize, or the filter outlives the context (crash).
unsafe extern "C" fn vte_terminal_realize(w: *mut gtk::GtkWidget) {
    if let Some(realize) = (*parent_class()).realize {
        realize(w);
    }
    let t = w as *mut VteTerminal;
    gtk::gtk_im_context_set_client_widget((*t).im, w);
    if (*t).focused {
        im_focus_in(t);
    }
}

unsafe extern "C" fn vte_terminal_unrealize(w: *mut gtk::GtkWidget) {
    let t = w as *mut VteTerminal;
    im_focus_out(t); // realize focuses it in again while t->focused
    gtk::gtk_im_context_set_client_widget((*t).im, null_mut());
    if let Some(unrealize) = (*parent_class()).unrealize {
        unrealize(w);
    }
}

unsafe extern "C" fn vte_terminal_dispose(object: *mut gobject::GObject) {
    let t = object as *mut VteTerminal;
    if (*t).child_watch != 0 {
        gffi::g_source_remove((*t).child_watch);
        (*t).child_watch = 0;
    }
    (*t).pty = None; // ends the shell
    if (*t).pid != no_pid() {
        #[cfg(windows)]
        gffi::g_spawn_close_pid((*t).pid);
        #[cfg(not(windows))]
        gffi::g_child_watch_add((*t).pid, Some(reap_child), null_mut()); // no zombie
        (*t).pid = no_pid();
    }
    if !(*t).im.is_null() {
        gtk::gtk_im_context_set_client_widget((*t).im, null_mut());
        gobject::g_object_unref((*t).im.cast());
        (*t).im = null_mut();
    }
    let object_class = parent_class() as *mut gobject::GObjectClass;
    if let Some(dispose) = (*object_class).dispose {
        dispose(object);
    }
}

unsafe extern "C" fn vte_terminal_finalize(object: *mut gobject::GObject) {
    let t = object as *mut VteTerminal;
    if !(*t).screen.is_null() {
        drop(Box::from_raw((*t).screen));
        (*t).screen = null_mut();
    }
    if !(*t).font.is_null() {
        pango::pango_font_description_free((*t).font);
        (*t).font = null_mut();
    }
    let object_class = parent_class() as *mut gobject::GObjectClass;
    if let Some(finalize) = (*object_class).finalize {
        finalize(object);
    }
}

unsafe extern "C" fn class_init(klass: *mut c_void, _data: *mut c_void) {
    PARENT_CLASS.store(gobject::g_type_class_peek_parent(klass).cast(), Ordering::Relaxed);
    let object_class = klass as *mut gobject::GObjectClass;
    let widget_class = klass as *mut gtk::GtkWidgetClass;
    (*object_class).dispose = Some(vte_terminal_dispose);
    (*object_class).finalize = Some(vte_terminal_finalize);
    (*widget_class).realize = Some(vte_terminal_realize);
    (*widget_class).unrealize = Some(vte_terminal_unrealize);
    (*widget_class).snapshot = Some(vte_terminal_snapshot);
    (*widget_class).measure = Some(vte_terminal_measure);
    (*widget_class).size_allocate = Some(vte_terminal_size_allocate);
    gtk::gtk_widget_class_set_css_name(widget_class, c"vte-terminal".as_ptr());

    let itype = (*(klass as *mut gobject::GTypeClass)).g_type;
    SIG_CHILD_EXITED.store(
        gobject::g_signal_new(c"child-exited".as_ptr(), itype, gobject::G_SIGNAL_RUN_LAST, 0, None, null_mut(), None,
                              gobject::G_TYPE_NONE, 1, gobject::G_TYPE_INT),
        Ordering::Relaxed,
    );
    SIG_TERMPROP_CHANGED.store(
        gobject::g_signal_new(c"termprop-changed".as_ptr(), itype,
                              gobject::G_SIGNAL_RUN_LAST | gobject::G_SIGNAL_DETAILED, 0, None, null_mut(), None,
                              gobject::G_TYPE_NONE, 1, gobject::G_TYPE_STRING),
        Ordering::Relaxed,
    );
}

unsafe extern "C" fn instance_init(instance: *mut gobject::GTypeInstance, _klass: *mut c_void) {
    let t = instance as *mut VteTerminal;
    let w = widget(t);
    gtk::gtk_widget_set_focusable(w, TRUE);
    gtk::gtk_widget_set_focus_on_click(w, TRUE);
    gtk::gtk_widget_set_overflow(w, gtk::GTK_OVERFLOW_HIDDEN);
    gtk::gtk_widget_set_cursor_from_name(w, c"text".as_ptr());

    // Until set_colors(): light grey on black, xterm-like palette
    (*t).fg = rgba(0.85, 0.85, 0.85);
    (*t).bg = rgba(0.0, 0.0, 0.0);
    for i in 0..16usize {
        let v = if i >= 8 { 1.0 } else { 0.8 };
        (*t).palette[i] = if i == 7 || i == 8 {
            let g = if i == 7 { 0.8 } else { 0.5 };
            rgba(g, g, g)
        } else {
            rgba(if i & 1 != 0 { v } else { 0.0 }, if i & 2 != 0 { v } else { 0.0 }, if i & 4 != 0 { v } else { 0.0 })
        };
    }
    std::ptr::addr_of_mut!((*t).pty).write(None);
    (*t).screen = Box::into_raw(Box::new(VtScreen::new(80, 24, TERM_SCROLLBACK)));
    update_metrics(t);

    (*t).im = gtk::gtk_im_multicontext_new(); // client widget set in realize
    gtk::gtk_im_context_set_use_preedit((*t).im, FALSE);
    connect((*t).im.cast(), c"commit", on_im_commit as *const (), t.cast());

    let keys = gtk::gtk_event_controller_key_new();
    connect(keys.cast(), c"key-pressed", on_key_pressed as *const (), t.cast());
    connect(keys.cast(), c"key-released", on_key_released as *const (), t.cast());
    gtk::gtk_widget_add_controller(w, keys);

    let focus = gtk::gtk_event_controller_focus_new();
    connect(focus.cast(), c"enter", on_focus_enter as *const (), t.cast());
    connect(focus.cast(), c"leave", on_focus_leave as *const (), t.cast());
    gtk::gtk_widget_add_controller(w, focus);

    let drag = gtk::gtk_gesture_drag_new();
    gtk::gtk_gesture_single_set_button(drag.cast(), gdk::GDK_BUTTON_PRIMARY as c_uint);
    connect(drag.cast(), c"drag-begin", on_drag_begin as *const (), t.cast());
    connect(drag.cast(), c"drag-update", on_drag_update as *const (), t.cast());
    connect(drag.cast(), c"drag-end", on_drag_end as *const (), t.cast());
    gtk::gtk_widget_add_controller(w, drag.cast());

    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gdk::GDK_BUTTON_PRIMARY as c_uint);
    connect(click.cast(), c"pressed", on_click as *const (), t.cast());
    gtk::gtk_widget_add_controller(w, click.cast());

    let middle = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(middle.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    connect(middle.cast(), c"pressed", on_middle_click as *const (), t.cast());
    gtk::gtk_widget_add_controller(w, middle.cast());

    let wheel = gtk::gtk_event_controller_scroll_new(gtk::GTK_EVENT_CONTROLLER_SCROLL_VERTICAL);
    connect(wheel.cast(), c"scroll", on_scroll as *const (), t.cast());
    gtk::gtk_widget_add_controller(w, wheel);
}

// ---------------------------------------------------------------------------
// gtk4-rs API: the part of vte4's Terminal the terminal panel uses
// ---------------------------------------------------------------------------

use gtk4::prelude::*;

gtk4::glib::wrapper! {
    /// The built-in terminal as a gtk4-rs widget
    pub struct Terminal(Object<VteTerminal, VteTerminalClass>) @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;

    match fn {
        type_ => || vte_terminal_get_type(),
    }
}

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
        // SAFETY: a new widget (floating), sunk by the value
        unsafe { gtk4::glib::translate::from_glib_none(vte_terminal_new().cast::<VteTerminal>()) }
    }

    fn raw(&self) -> *mut VteTerminal {
        gtk4::glib::translate::ToGlibPtr::to_glib_none(self).0
    }

    /// Text displayed directly on the terminal screen
    pub fn feed(&self, data: &[u8]) {
        // SAFETY: a live terminal; data holds data.len() bytes
        unsafe { vte_terminal_feed(self.raw(), data.as_ptr().cast(), data.len() as isize) }
    }

    /// Text written to the shell as if typed
    pub fn feed_child(&self, text: &[u8]) {
        // SAFETY: a live terminal; text holds text.len() bytes
        unsafe { vte_terminal_feed_child(self.raw(), text.as_ptr().cast(), text.len() as isize) }
    }

    /// Text, background and palette (16 colours: the ANSI ones then the bright ones)
    pub fn set_colors(&self, foreground: Option<&gtk4::gdk::RGBA>, background: Option<&gtk4::gdk::RGBA>,
                      palette: &[&gtk4::gdk::RGBA]) {
        let raw = |c: &gtk4::gdk::RGBA| gdk::GdkRGBA { red: c.red(), green: c.green(), blue: c.blue(), alpha: c.alpha() };
        let t = self.raw();
        // SAFETY: a live terminal
        unsafe {
            if let Some(c) = foreground {
                (*t).fg = raw(c);
            }
            if let Some(c) = background {
                (*t).bg = raw(c);
            }
            for (i, c) in palette.iter().take(16).enumerate() {
                (*t).palette[i] = raw(c);
            }
        }
        self.queue_draw();
    }

    pub fn set_color_cursor(&self, cursor_background: Option<&gtk4::gdk::RGBA>) {
        let t = self.raw();
        // SAFETY: a live terminal
        unsafe {
            (*t).has_cursor_color = cursor_background.is_some();
            if let Some(c) = cursor_background {
                (*t).cursor = gdk::GdkRGBA { red: c.red(), green: c.green(), blue: c.blue(), alpha: c.alpha() };
            }
        }
        self.queue_draw();
    }

    pub fn set_color_highlight(&self, highlight_background: Option<&gtk4::gdk::RGBA>) {
        let t = self.raw();
        // SAFETY: a live terminal
        unsafe {
            (*t).has_highlight = highlight_background.is_some();
            if let Some(c) = highlight_background {
                (*t).highlight = gdk::GdkRGBA { red: c.red(), green: c.green(), blue: c.blue(), alpha: c.alpha() };
            }
        }
        self.queue_draw();
    }

    pub fn set_font(&self, font_desc: Option<&gtk4::pango::FontDescription>) {
        let t = self.raw();
        // SAFETY: a live terminal; the description is copied, the old one freed
        unsafe {
            if !(*t).font.is_null() {
                pango::pango_font_description_free((*t).font);
            }
            (*t).font = font_desc.map_or(null_mut(), |f| pango::pango_font_description_copy(gtk4::glib::translate::ToGlibPtr::to_glib_none(f).0));
            update_metrics(t);
        }
        self.queue_resize();
    }

    /// The selection to the clipboard
    pub fn copy_clipboard_format(&self, _format: Format) {
        // SAFETY: a live terminal
        let text = unsafe { crate::glib::take(selection_text(self.raw())) }.unwrap_or_default();
        if !text.is_empty() {
            self.clipboard().set_text(&String::from_utf8_lossy(&text));
        }
    }

    /// The clipboard to the shell
    pub fn paste_clipboard(&self) {
        // SAFETY: a live terminal and its clipboard
        unsafe { paste_from(self.raw(), gtk4::glib::translate::ToGlibPtr::to_glib_none(&self.clipboard()).0) }
    }

    /// The title the shell set (VTE_PROPERTY_ID_XTERM_TITLE), None if none
    pub fn xterm_title(&self) -> Option<Vec<u8>> {
        // SAFETY: a live terminal; the title is copied at once
        unsafe {
            crate::glib::cstr(vte_terminal_get_termprop_string_by_id(self.raw(), VTE_PROPERTY_ID_XTERM_TITLE, null_mut()))
                .map(<[u8]>::to_vec)
        }
    }

    /// Runs argv now (envv: variables added to this process's environment,
    /// as VTE does) and calls callback; child_setup, timeout and
    /// cancellable are not supported (ignored)
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_async<P: FnOnce(Result<gtk4::glib::Pid, gtk4::glib::Error>) + 'static, Q: Fn() + 'static>(
        &self, _pty_flags: PtyFlags, working_directory: Option<&str>, argv: &[&str], envv: &[&str],
        spawn_flags: gtk4::glib::SpawnFlags, _child_setup: Q, _timeout: i32,
        _cancellable: Option<&impl gtk4::prelude::IsA<gtk4::gio::Cancellable>>, callback: P) {
        let cs = |s: &str| std::ffi::CString::new(s).unwrap_or_default();
        let cwd = working_directory.map(cs);
        let args: Vec<std::ffi::CString> = argv.iter().map(|a| cs(a)).collect();
        let args: Vec<&CStr> = args.iter().map(|a| a.as_c_str()).collect();
        let env: Option<Vec<std::ffi::CString>> = (!envv.is_empty()).then(|| {
            let mut env: Vec<String> = gtk4::glib::environ().iter().map(|v| v.to_string_lossy().into_owned()).collect();
            for v in envv {
                let prefix = format!("{}=", v.split('=').next().unwrap_or_default());
                match env.iter_mut().find(|e| e.starts_with(&prefix)) {
                    Some(e) => *e = v.to_string(),
                    None => env.push(v.to_string()),
                }
            }
            env.iter().map(|v| cs(v)).collect()
        });
        let env: Option<Vec<&CStr>> = env.as_ref().map(|e| e.iter().map(|v| v.as_c_str()).collect());
        let search_path = spawn_flags.contains(gtk4::glib::SpawnFlags::SEARCH_PATH);
        // SAFETY: a live terminal; the strings are kept while the call runs
        let (pid, error) = unsafe { spawn_now(self.raw(), cwd.as_deref(), &args, env.as_deref(), search_path) };
        callback(match error {
            Some(e) => Err(e),
            None => Ok(gtk4::glib::Pid(pid)),
        });
    }
}

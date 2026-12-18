//! term_widget (rust/lookin/src/terminal/term_widget.rs), the built-in
//! terminal of builds without VTE (make BUILTIN_TERM=yes; an empty suite in
//! the others): a program run on its pty (what it prints drawn, its title,
//! its exit status), a second spawn refused, a missing program shown, keys
//! turned into xterm sequences (arrows with modifiers, application cursor, F
//! keys, Ctrl+letters, Alt+letter, BackSpace, Shift+Tab), the paste (line
//! breaks, control characters dropped, bracketed), a word selected by a
//! double click and copied, the wheel and Shift+PgUp on the scrollback,
//! colours and font, the measures. Needs a display.

use crate::support::Suite;

#[cfg(have_builtin_term)]
pub const SUITE: Suite = Suite {
    name: "term_widget",
    display: true,
    init: Some(init),
    cases: &[
        ("program", t::program),
        ("keys", t::keys),
        ("selection_scroll", t::selection_scroll),
        ("drawing", t::drawing),
    ],
    ..Suite::BASE
};

/// The C test runs no case without HAVE_BUILTIN_TERM
#[cfg(not(have_builtin_term))]
pub const SUITE: Suite = Suite { name: "term_widget", display: true, init: Some(init), ..Suite::BASE };

fn init() {
    crate::support::setenv("LANGUAGE", "C");
}

#[cfg(have_builtin_term)]
mod t {
    use crate::support::display::{no_display, render, window};
    use crate::support::{cstr, owned, setenv, tmp_dir};
    use glib::ffi as gl;
    use glib::gobject_ffi as go;
    use gtk4::ffi as g;
    use gtk4::gdk::ffi as gd;
    use gtk4::pango::ffi as pa;
    use lookin::terminal::term_widget::*;
    use lookin::terminal::vt_pty::GPid;
    use std::cell::{Cell, RefCell};
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::path::PathBuf;
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};

    // src/terminal/term_widget.h
    use lookin::terminal::term_widget::{VTE_FORMAT_TEXT, VTE_PTY_DEFAULT};
    const VTE_PROPERTY_ID_XTERM_TITLE: c_int = 1;
    const VTE_TERMPROP_XTERM_TITLE: &str = "xterm.title";
    // GIOErrorEnum (gio/gioenums.h)
    use gtk4::gio::ffi::G_IO_ERROR_BUSY;

    thread_local! {
        static WIN: Cell<*mut g::GtkWidget> = const { Cell::new(null_mut()) };
        static TERM: Cell<*mut g::GtkWidget> = const { Cell::new(null_mut()) };
        static DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
        static IN_LOG: RefCell<PathBuf> = RefCell::new(PathBuf::new());
        static EXIT_STATUS: Cell<c_int> = const { Cell::new(0) };
        static TITLES: Cell<c_int> = const { Cell::new(0) };
        static SPAWN_ERROR: Cell<*mut gl::GError> = const { Cell::new(null_mut()) };
        static SPAWNED: Cell<bool> = const { Cell::new(false) };
    }

    fn term() -> *mut g::GtkWidget {
        TERM.get()
    }

    fn vt() -> *mut VteTerminal {
        term().cast()
    }

    fn dir() -> PathBuf {
        DIR.with_borrow(|d| d.clone())
    }

    fn in_log() -> PathBuf {
        IN_LOG.with_borrow(|d| d.clone())
    }

    /// The address on_spawned() gets as its data
    fn spawned_tag() -> *mut c_void {
        SPAWNED.with(|s| s as *const Cell<bool>).cast_mut().cast()
    }

    fn spin(ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            // SAFETY: the default context, main thread
            if unsafe { gl::g_main_context_iteration(null_mut(), 0) } == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// Until cond(), at most 10 s
    fn wait_for(mut cond: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while !cond() && Instant::now() < end {
            // SAFETY: as in spin()
            if unsafe { gl::g_main_context_iteration(null_mut(), 0) } == 0 {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        cond()
    }

    unsafe extern "C" fn on_exited(_t: *mut VteTerminal, status: c_int, _data: *mut c_void) {
        EXIT_STATUS.set(status);
    }

    unsafe extern "C" fn on_title(_t: *mut VteTerminal, name: *const c_char, _data: *mut c_void) {
        // SAFETY: the signal's detail, a C string
        assert_eq!(unsafe { CStr::from_ptr(name) }.to_str(), Ok(VTE_TERMPROP_XTERM_TITLE));
        TITLES.set(TITLES.get() + 1);
    }

    unsafe extern "C" fn on_spawned(t: *mut VteTerminal, pid: GPid, error: *mut gl::GError, data: *mut c_void) {
        assert!(t.cast() == term());
        assert!(data == spawned_tag());
        assert!(!error.is_null() || pid != 0);
        // SAFETY: NULL or the callback's error, copied
        unsafe {
            let old = SPAWN_ERROR.replace(null_mut());
            if !old.is_null() {
                gl::g_error_free(old);
            }
            SPAWN_ERROR.set(if error.is_null() { null_mut() } else { gl::g_error_copy(error) });
        }
        SPAWNED.set(true);
    }

    unsafe fn connect(instance: *mut g::GtkWidget, signal: &str, cb: *const c_void) {
        let s = cstr(signal);
        // SAFETY: cb is a C callback of the signal's signature
        unsafe {
            go::g_signal_connect_data(instance.cast(), s.as_ptr(), Some(std::mem::transmute::<*const c_void, unsafe extern "C" fn()>(cb)),
                                      null_mut(), None, 0)
        };
    }

    fn setup() {
        let d = tmp_dir("test-term-widget-XXXXXX");
        let log = d.join("in.log");
        setenv("IN_LOG", log.to_str().unwrap());
        let prog = d.join("prog");
        // Prints a title and a word, logs what it reads in hex, exits 3 on Ctrl+D
        std::fs::write(
            &prog,
            "#!/bin/sh\n\
             stty raw -echo 2>/dev/null\n\
             printf '\\033]0;the title\\007hello-world 42'\n\
             while :; do\n  \
             b=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \\n')\n  \
             [ -z \"$b\" ] && exit 0\n  \
             printf '%s ' \"$b\" >> \"$IN_LOG\"\n  \
             [ \"$b\" = 04 ] && exit 3\n\
             done\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        DIR.set(d);
        IN_LOG.set(log);
        // SAFETY: GTK initialized; the widget shown in its window
        unsafe {
            let t = vte_terminal_new();
            TERM.set(t);
            connect(t, "child-exited", on_exited as *const c_void);
            connect(t, &format!("termprop-changed::{VTE_TERMPROP_XTERM_TITLE}"), on_title as *const c_void);
            EXIT_STATUS.set(-100);
            TITLES.set(0);
            SPAWNED.set(false);
            let win = window(t);
            WIN.set(win);
            g::gtk_window_set_default_size(win.cast(), 500, 300);
        }
        spin(100);
    }

    fn teardown() {
        // SAFETY: the case's window
        unsafe { g::gtk_window_destroy(WIN.get().cast()) };
        spin(20);
        let e = SPAWN_ERROR.replace(null_mut());
        if !e.is_null() {
            // SAFETY: our copy
            unsafe { gl::g_error_free(e) };
        }
        let st = std::process::Command::new("rm").arg("-rf").arg(dir()).status().unwrap();
        assert!(st.success());
    }

    fn has_title() -> bool {
        // SAFETY: the case's terminal
        !unsafe { vte_terminal_get_termprop_string_by_id(vt(), VTE_PROPERTY_ID_XTERM_TITLE, null_mut()) }.is_null()
    }

    fn has_exited() -> bool {
        EXIT_STATUS.get() != -100
    }

    /// What the program read since the last check, as hex bytes
    fn check_read(want: &str) {
        let read = || std::fs::read_to_string(in_log()).ok();
        let ok = wait_for(|| read().as_deref() == Some(want));
        if !ok {
            assert_eq!(read().as_deref(), Some(want));
        }
        let _ = std::fs::remove_file(in_log());
    }

    /// argv as GLib wants it: the strings and the NULL-terminated array
    fn c_argv(args: &[&str]) -> (Vec<CString>, Vec<*mut c_char>) {
        let owned_args: Vec<CString> = args.iter().map(|a| cstr(a)).collect();
        let mut ptrs: Vec<*mut c_char> = owned_args.iter().map(|a| a.as_ptr().cast_mut()).collect();
        ptrs.push(null_mut());
        (owned_args, ptrs)
    }

    fn spawn(wd: Option<&PathBuf>, args: &[&str], flags: gl::GSpawnFlags) {
        let (_keep, mut argv) = c_argv(args);
        let wd = wd.map(|d| cstr(d.to_str().unwrap()));
        // SAFETY: the case's terminal; argv NULL-terminated; on_spawned's data the tag
        unsafe {
            vte_terminal_spawn_async(vt(), VTE_PTY_DEFAULT, wd.as_ref().map_or(null(), |d| d.as_ptr()), argv.as_mut_ptr(),
                                     null_mut(), flags, None, null_mut(), None, -1, null_mut(), Some(on_spawned),
                                     spawned_tag())
        };
    }

    fn run_prog() {
        let prog = dir().join("prog");
        spawn(Some(&dir()), &[prog.to_str().unwrap()], 0);
        assert!(SPAWNED.get());
        assert!(SPAWN_ERROR.get().is_null());
    }

    unsafe fn controllers() -> Vec<*mut go::GObject> {
        unsafe {
            let ctrls = g::gtk_widget_observe_controllers(term());
            let n = gtk4::gio::ffi::g_list_model_get_n_items(ctrls);
            let mut v = Vec::new();
            for i in 0..n {
                let c = gtk4::gio::ffi::g_list_model_get_item(ctrls, i) as *mut go::GObject;
                go::g_object_unref(c);
                v.push(c);
            }
            go::g_object_unref(ctrls.cast());
            v
        }
    }

    /// The GType a get_type function gives
    fn gtype(get_type: unsafe extern "C" fn() -> gl::GType) -> gl::GType {
        // SAFETY: a GTK get_type function, GTK initialized
        unsafe { get_type() }
    }

    fn is_a(o: *mut go::GObject, t: gl::GType) -> bool {
        // SAFETY: a live object
        unsafe { go::g_type_check_instance_is_a(o.cast(), t) != 0 }
    }

    fn press(keyval: c_int, mods: gd::GdkModifierType) {
        // SAFETY: the terminal's controllers, alive while it is
        unsafe {
            for c in controllers() {
                if is_a(c, g::gtk_event_controller_key_get_type()) {
                    let mut handled: gl::gboolean = 0;
                    go::g_signal_emit_by_name(c, c"key-pressed".as_ptr(), keyval as u32, 0u32, mods, &mut handled as *mut gl::gboolean);
                }
            }
        }
    }

    fn gesture(t: gl::GType, button: u32) -> *mut go::GObject {
        // SAFETY: as in press()
        unsafe {
            controllers()
                .into_iter()
                .find(|&c| is_a(c, t) && (button == 0 || g::gtk_gesture_single_get_button(c.cast()) == button))
                .unwrap_or(null_mut())
        }
    }

    fn feed(text: &str) {
        let c = cstr(text);
        // SAFETY: the case's terminal; a C string
        unsafe { vte_terminal_feed(vt(), c.as_ptr(), -1) };
    }

    fn feed_child(text: Option<&str>, len: isize) {
        let c = text.map(cstr);
        // SAFETY: as in feed()
        unsafe { vte_terminal_feed_child(vt(), c.as_ref().map_or(null(), |c| c.as_ptr()), len) };
    }

    fn rgba(red: f32, green: f32, blue: f32, alpha: f32) -> gd::GdkRGBA {
        gd::GdkRGBA { red, green, blue, alpha }
    }

    fn set_font(desc: &str) {
        let d = cstr(desc);
        // SAFETY: a description of ours, freed here
        unsafe {
            let font = pa::pango_font_description_from_string(d.as_ptr());
            vte_terminal_set_font(vt(), font);
            pa::pango_font_description_free(font);
        }
    }

    /// (min, nat) of the terminal in orientation
    fn measure(o: g::GtkOrientation) -> (c_int, c_int) {
        let (mut min, mut nat) = (0, 0);
        // SAFETY: the case's terminal
        unsafe { g::gtk_widget_measure(term(), o, -1, &mut min, &mut nat, null_mut(), null_mut()) };
        (min, nat)
    }

    fn clipboard() -> *mut gd::GdkClipboard {
        // SAFETY: the case's terminal
        unsafe { g::gtk_widget_get_clipboard(term()) }
    }

    fn set_clipboard(cb: *mut gd::GdkClipboard, text: &str) {
        let c = cstr(text);
        // SAFETY: a live clipboard; a C string
        unsafe { gd::gdk_clipboard_set_text(cb, c.as_ptr()) };
    }

    /// The copied text (the clipboard, or the primary selection)
    fn clipboard_text(cb: *mut gd::GdkClipboard) -> Option<String> {
        // SAFETY: a live clipboard; a GValue of ours, unset here
        unsafe {
            let content = gd::gdk_clipboard_get_content(cb);
            if content.is_null() {
                return None;
            }
            let mut value: go::GValue = std::mem::zeroed();
            go::g_value_init(&mut value, go::G_TYPE_STRING);
            let text = if gd::gdk_content_provider_get_value(content, &mut value, null_mut()) != 0 {
                owned(go::g_value_dup_string(&value))
            } else {
                None
            };
            go::g_value_unset(&mut value);
            text
        }
    }

    fn copy() {
        // SAFETY: the case's terminal
        unsafe { vte_terminal_copy_clipboard_format(vt(), VTE_FORMAT_TEXT) };
    }

    fn copied_now() -> Option<String> {
        let cb = clipboard();
        set_clipboard(cb, "kept");
        copy();
        clipboard_text(cb)
    }

    fn emit_pressed(click: *mut go::GObject, n: c_int, x: f64, y: f64) {
        // SAFETY: a live gesture; the signal's arguments
        unsafe { go::g_signal_emit_by_name(click, c"pressed".as_ptr(), n, x, y) };
    }

    fn scroll(wheel: *mut go::GObject, dy: f64) -> bool {
        let mut handled: gl::gboolean = 0;
        // SAFETY: a live controller; the signal's arguments and return slot
        unsafe { go::g_signal_emit_by_name(wheel, c"scroll".as_ptr(), 0.0f64, dy, &mut handled as *mut gl::gboolean) };
        handled != 0
    }

    fn drag(gst: *mut go::GObject, x0: f64, y0: f64, dx: f64, dy: f64) {
        // SAFETY: a live gesture; the signals' arguments
        unsafe {
            go::g_signal_emit_by_name(gst, c"drag-begin".as_ptr(), x0, y0);
            go::g_signal_emit_by_name(gst, c"drag-update".as_ptr(), dx, dy);
            go::g_signal_emit_by_name(gst, c"drag-end".as_ptr(), dx, dy);
        }
    }

    fn md5(data: &[u8]) -> String {
        // SAFETY: data's bytes; the checksum handed over
        unsafe { owned(gl::g_compute_checksum_for_data(gl::G_CHECKSUM_MD5, data.as_ptr(), data.len())) }.unwrap()
    }

    fn render_sum() -> String {
        // SAFETY: the case's terminal, mapped
        let mut s = unsafe { render(term()) };
        let data = s.data().unwrap();
        md5(&data)
    }

    /// What the terminal draws once the screen is cleared and text fed: the
    /// checksum of its pixels
    fn drawn(text: &[u8], len: isize) -> String {
        feed("\x1b[0m\x1b[2J\x1b[H");
        let c = CString::new(text).unwrap();
        // SAFETY: as in feed()
        unsafe { vte_terminal_feed(vt(), c.as_ptr(), len) };
        render_sum()
    }

    fn assert_drawn(a: &str, b: &str, same: bool) {
        let da = drawn(a.as_bytes(), -1);
        let db = drawn(b.as_bytes(), -1);
        if same {
            assert_eq!(da, db, "{a:?} {b:?}");
        } else {
            assert_ne!(da, db, "{a:?} {b:?}");
        }
    }

    /// Pixels close to red in a rectangle of what the terminal draws
    fn red_pixels(x0: c_int, y0: c_int, x1: c_int, y1: c_int) -> c_int {
        // SAFETY: as in render_sum()
        let mut s = unsafe { render(term()) };
        let (w, h, stride) = (s.width(), s.height(), s.stride() as usize);
        let data = s.data().unwrap();
        let mut n = 0;
        for y in y0..y1.min(h) {
            for x in x0..x1.min(w) {
                let o = y as usize * stride + x as usize * 4;
                let px = u32::from_ne_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
                n += (((px >> 16) & 0xff) > 200 && ((px >> 8) & 0xff) < 60 && (px & 0xff) < 60) as c_int;
            }
        }
        n
    }

    fn word_at(x: f64, y: f64) -> Option<String> {
        let click = gesture(gtype(g::gtk_gesture_click_get_type), gd::GDK_BUTTON_PRIMARY as u32);
        emit_pressed(click, 2, x, y);
        copied_now()
    }

    fn termprop_title(size: &mut usize) -> Option<String> {
        // SAFETY: the case's terminal; a string of the terminal's, copied
        unsafe {
            let p = vte_terminal_get_termprop_string_by_id(vt(), VTE_PROPERTY_ID_XTERM_TITLE, size);
            (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
        }
    }

    pub fn program() {
        if no_display() {
            return;
        }
        setup();
        run_prog();
        assert!(wait_for(has_title));
        assert_eq!(TITLES.get(), 1);
        let mut size: usize = 0;
        assert_eq!(termprop_title(&mut size).as_deref(), Some("the title"));
        assert_eq!(size, 9);
        // SAFETY: the case's terminal
        assert!(unsafe { vte_terminal_get_termprop_string_by_id(vt(), 0, &mut size) }.is_null());
        assert_eq!(size, 0);
        // A second program refused while one runs
        spawn(None, &["true"], gl::G_SPAWN_SEARCH_PATH);
        let e = SPAWN_ERROR.get();
        assert!(!e.is_null());
        // SAFETY: our copy of the error
        assert!(unsafe { gl::g_error_matches(e, gtk4::gio::ffi::g_io_error_quark(), G_IO_ERROR_BUSY) } != 0);
        // Text typed reaches it; Ctrl+D: it exits 3
        feed_child(Some("ab"), -1);
        feed_child(Some("xyz"), 1);
        feed_child(None, -1);
        check_read("61 62 78 ");
        feed_child(Some("\x04"), 1);
        assert!(wait_for(has_exited));
        assert!(libc::WIFEXITED(EXIT_STATUS.get()));
        assert_eq!(libc::WEXITSTATUS(EXIT_STATUS.get()), 3);
        // Nothing goes to a program gone
        feed_child(Some("q"), -1);
        teardown();

        // A missing program: the error shown, no pid
        setup();
        spawn(None, &["no-such-program-here"], gl::G_SPAWN_SEARCH_PATH);
        assert!(!SPAWN_ERROR.get().is_null());
        teardown();
    }

    pub fn keys() {
        if no_display() {
            return;
        }
        setup();
        run_prog();
        assert!(wait_for(has_title));
        press(gd::GDK_KEY_Up, 0);
        check_read("1b 5b 41 ");
        press(gd::GDK_KEY_Left, gd::GDK_CONTROL_MASK | gd::GDK_SHIFT_MASK);
        check_read("1b 5b 31 3b 36 44 ");
        press(gd::GDK_KEY_F1, 0);
        check_read("1b 4f 50 ");
        press(gd::GDK_KEY_F5, gd::GDK_ALT_MASK);
        check_read("1b 5b 31 35 3b 33 7e ");
        press(gd::GDK_KEY_Delete, 0);
        check_read("1b 5b 33 7e ");
        press(gd::GDK_KEY_c, gd::GDK_CONTROL_MASK);
        check_read("03 ");
        press(gd::GDK_KEY_bracketleft, gd::GDK_CONTROL_MASK);
        check_read("1b ");
        press(gd::GDK_KEY_x, gd::GDK_ALT_MASK);
        check_read("1b 78 ");
        press(gd::GDK_KEY_BackSpace, 0);
        check_read("7f ");
        press(gd::GDK_KEY_BackSpace, gd::GDK_CONTROL_MASK);
        check_read("08 ");
        press(gd::GDK_KEY_Tab, gd::GDK_SHIFT_MASK);
        check_read("1b 5b 5a ");
        press(gd::GDK_KEY_Return, gd::GDK_ALT_MASK);
        check_read("1b 0d ");
        press(gd::GDK_KEY_F3, 0);
        check_read("1b 4f 52 ");
        press(gd::GDK_KEY_F11, 0);
        check_read("1b 5b 32 33 7e ");
        press(gd::GDK_KEY_2, gd::GDK_CONTROL_MASK);
        check_read("00 ");
        press(gd::GDK_KEY_8, gd::GDK_CONTROL_MASK);
        check_read("7f ");
        press(gd::GDK_KEY_slash, gd::GDK_CONTROL_MASK);
        check_read("1f ");
        // Application cursor mode (set by the program; fed here)
        feed("\x1b[?1h");
        press(gd::GDK_KEY_Down, 0);
        check_read("1b 4f 42 ");
        // Paste: line breaks as Enter, control characters dropped; bracketed
        set_clipboard(clipboard(), "a\r\nb\nc\x01\td");
        // SAFETY: the case's terminal
        unsafe { vte_terminal_paste_clipboard(vt()) };
        check_read("61 0d 62 0d 63 09 64 ");
        feed("\x1b[?2004h");
        set_clipboard(clipboard(), "p");
        // SAFETY: as above
        unsafe { vte_terminal_paste_clipboard(vt()) };
        check_read("1b 5b 32 30 30 7e 70 1b 5b 32 30 31 7e ");
        // Focus events reported once asked
        feed("\x1b[?1004h");
        // SAFETY: the case's widgets; other held until the end
        unsafe {
            let other = g::gtk_button_new();
            g::gtk_widget_grab_focus(term());
            spin(30);
            let _ = std::fs::remove_file(in_log());
            go::g_object_ref_sink(other.cast());
            g::gtk_window_set_focus(WIN.get().cast(), null_mut());
            check_read("1b 5b 4f ");
            g::gtk_widget_grab_focus(term());
            check_read("1b 5b 49 ");
            go::g_object_unref(other.cast());
        }
        teardown();
    }

    pub fn selection_scroll() {
        if no_display() {
            return;
        }
        setup();
        set_font("Monospace 10");
        let (min, nat) = measure(g::GTK_ORIENTATION_VERTICAL);
        assert!(min > 0);
        assert_eq!(nat, min * 24);
        let cell_h = min;
        let (min, nat) = measure(g::GTK_ORIENTATION_HORIZONTAL);
        assert!(nat > min * 30);
        let cell_w = nat as f64 / 80.0;
        run_prog();
        assert!(wait_for(has_title));
        spin(50);
        // A double click on the word: selected (word characters: - too) and copied
        let click = gesture(gtype(g::gtk_gesture_click_get_type), gd::GDK_BUTTON_PRIMARY as u32);
        emit_pressed(click, 2, cell_w * 3.5, cell_h as f64 / 2.0);
        copy();
        let cb = clipboard();
        // SAFETY: a live clipboard
        assert!(!unsafe { gd::gdk_clipboard_get_content(cb) }.is_null());
        assert_eq!(clipboard_text(cb).as_deref(), Some("hello-world"));
        // A single click drops it: nothing more copied
        emit_pressed(click, 1, 1.0, 1.0);
        set_clipboard(cb, "kept");
        copy();
        assert_eq!(clipboard_text(cb).as_deref(), Some("kept"));
        // Lines into the scrollback; the wheel scrolls back, typing comes back
        // down; on the alternate screen the wheel sends arrows
        for _ in 0..60 {
            feed("line\r\n");
        }
        let wheel = gesture(gtype(g::gtk_event_controller_scroll_get_type), 0);
        assert!(scroll(wheel, -1.0));
        feed("\x1b[?1049h");
        let _ = std::fs::remove_file(in_log());
        scroll(wheel, 1.0);
        check_read("1b 5b 42 1b 5b 42 1b 5b 42 ");
        // Half notches: 1.5 lines each, the half kept for the next one
        scroll(wheel, 0.5);
        scroll(wheel, 0.5);
        check_read("1b 5b 42 1b 5b 42 1b 5b 42 ");
        // Colours: drawn without error
        let fg = rgba(1.0, 1.0, 0.0, 1.0);
        let bg = rgba(0.0, 0.0, 0.3, 1.0);
        // SAFETY: the case's terminal; colours of ours
        unsafe {
            vte_terminal_set_colors(vt(), &fg, &bg, null(), 0);
            vte_terminal_set_color_cursor(vt(), &fg);
            vte_terminal_set_color_highlight(vt(), null());
        }
        feed("\x1b[1;3;4;9;38;5;200;48;2;1;2;3mstyled \u{4e2d}\x1b[0m");
        spin(50);
        teardown();
    }

    fn lines80() -> String {
        (0..80).map(|i| format!("line {i}\r\n")).collect()
    }

    pub fn drawing() {
        if no_display() {
            return;
        }
        setup();
        set_font("Monospace 12");
        // The attributes: each drawn; hidden text as spaces; an underlined space
        assert_drawn("\x1b[1mX", "X", false);
        assert_drawn("\x1b[2mX", "X", false);
        assert_drawn("\x1b[7mX", "X", false);
        assert_drawn("\x1b[9mX", "X", false);
        assert_drawn("\x1b[8mX", " ", true);
        assert_drawn("\x1b[4m ", " ", false);
        // A colour change splits the runs of text and of background
        assert_drawn("\x1b[31mX\x1b[32mY", "\x1b[31mXY", false);
        assert_drawn("\x1b[41m \x1b[42m ", "\x1b[41m  ", false);
        // The default palette's bright black: 0.5 grey
        assert_drawn("\x1b[90mX", "\x1b[38;2;128;128;128mX", true);
        // A palette of 16 set: the bright colours from it
        let palette: Vec<gd::GdkRGBA> =
            (0..16).map(|i| rgba((i % 8) as f32 / 8.0, 0.5, 1.0 - (i % 8) as f32 / 8.0, 1.0)).collect();
        // SAFETY: the case's terminal; 16 colours
        unsafe { vte_terminal_set_colors(vt(), null(), null(), palette.as_ptr(), 16) };
        assert_drawn("\x1b[91mX", "\x1b[31mX", true);
        assert_drawn("\x1b[91mX", "\x1b[32mX", false);
        // A length given: only that much fed
        let a = drawn(b"XY", 1);
        let b = drawn(b"X", -1);
        assert_eq!(a, b);

        // Selections: a word with wide characters, a drag backwards on a row,
        // the drag of a double click not moving, the primary selection
        let (cell_h, _) = measure(g::GTK_ORIENTATION_VERTICAL);
        let (_, nat) = measure(g::GTK_ORIENTATION_HORIZONTAL);
        let cell_w = nat as f64 / 80.0;
        drawn("a\u{4e2d}b c abcdefghij".as_bytes(), -1);
        let click = gesture(gtype(g::gtk_gesture_click_get_type), gd::GDK_BUTTON_PRIMARY as u32);
        emit_pressed(click, 2, cell_w * 0.5, cell_h as f64 / 2.0);
        assert_eq!(copied_now().as_deref(), Some("a\u{4e2d}b"));
        // SAFETY: the case's terminal
        let primary = unsafe { g::gtk_widget_get_primary_clipboard(term()) };
        assert_eq!(clipboard_text(primary).as_deref(), Some("a\u{4e2d}b"));
        let drag_g = gesture(gtype(g::gtk_gesture_drag_get_type), 0);
        assert!(!drag_g.is_null());
        let y = cell_h as f64 / 2.0;
        drag(drag_g, cell_w * 9.5, y, cell_w * 4.0, 0.0);
        let forward = copied_now();
        drag(drag_g, cell_w * 13.5, y, -cell_w * 4.0, 0.0);
        let backward = copied_now();
        assert_ne!(forward.as_deref(), Some("kept"));
        assert_eq!(forward, backward);
        // The drag of a double click, not moving: its word kept
        emit_pressed(click, 2, cell_w * 0.5, y);
        drag(drag_g, cell_w * 0.5, y, 0.0, 0.0);
        assert_eq!(copied_now().as_deref(), Some("a\u{4e2d}b"));

        // The scrollback: the wheel goes back
        let bottom = drawn(lines80().as_bytes(), -1);
        let wheel = gesture(gtype(g::gtk_event_controller_scroll_get_type), 0);
        scroll(wheel, -1.0);
        let back = render_sum();
        assert_ne!(back, bottom);
        // Shift+PgUp: a page back (the rows but one): the top row then line
        // 82 - 2 * rows of the 81
        // SAFETY: the case's terminal
        let rows = unsafe { g::gtk_widget_get_height(term()) } / cell_h;
        assert!(rows > 2);
        assert!(rows < 41);
        press(gd::GDK_KEY_Page_Down, gd::GDK_SHIFT_MASK); // back at the bottom
        drawn(lines80().as_bytes(), -1);
        press(gd::GDK_KEY_Page_Up, gd::GDK_SHIFT_MASK);
        let text = word_at(cell_w * 5.5, cell_h as f64 / 2.0);
        assert_eq!(text, Some(format!("{}", 82 - 2 * rows)));
        // A selection of blanks copies nothing
        press(gd::GDK_KEY_Page_Down, gd::GDK_SHIFT_MASK);
        drawn(b"", -1);
        drag(drag_g, cell_w * 40.5, cell_h as f64 * 2.5, cell_w * 10.0, 0.0);
        assert_eq!(copied_now().as_deref(), Some("kept"));
        // The cursor on a wide character: as wide
        let red = rgba(1.0, 0.0, 0.0, 1.0);
        // SAFETY: the case's terminal; a colour of ours
        unsafe {
            vte_terminal_set_color_cursor(vt(), &red);
            g::gtk_widget_grab_focus(term());
        }
        drawn("\u{4e2d}\x1b[2D".as_bytes(), -1);
        assert!(red_pixels((cell_w * 1.2) as c_int, 0, (cell_w * 1.8) as c_int, cell_h) > 0);
        drawn(b"ab\x1b[2D", -1);
        assert_eq!(red_pixels((cell_w * 1.2) as c_int, 0, (cell_w * 1.8) as c_int, cell_h), 0);
        teardown();

        // A view scrolled back stays on its lines as the program prints
        setup();
        spawn(Some(&dir()), &["/bin/sh", "-c", "sleep 1.5; printf 'late\\n'; sleep 30"], 0);
        assert!(SPAWN_ERROR.get().is_null());
        feed(&lines80());
        let wheel = gesture(gtype(g::gtk_event_controller_scroll_get_type), 0);
        scroll(wheel, -2.0);
        let back = render_sum();
        spin(2500);
        let kept = render_sum();
        assert_eq!(kept, back);
        teardown();

        // A program by name without G_SPAWN_SEARCH_PATH: not looked up in PATH
        // (its exec fails: 127)
        setup();
        spawn(Some(&dir()), &["true"], 0);
        assert!(SPAWN_ERROR.get().is_null());
        assert!(wait_for(has_exited));
        assert!(libc::WIFEXITED(EXIT_STATUS.get()));
        assert_eq!(libc::WEXITSTATUS(EXIT_STATUS.get()), 127);
        teardown();

        // A missing program's error drawn
        setup();
        let blank = drawn(b"", -1);
        spawn(None, &["no-such-program-here"], gl::G_SPAWN_SEARCH_PATH);
        assert!(!SPAWN_ERROR.get().is_null());
        let err = render_sum();
        assert_ne!(err, blank);
        teardown();
    }
}

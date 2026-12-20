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
    use crate::support::display::{no_display, render};
    use crate::support::{setenv, tmp_dir};
    use glib::prelude::*;
    use gtk4::gdk::{Key, ModifierType as M};
    use gtk4::prelude::*;
    use gtk4::{gdk, gio, Orientation};
    use lookin::terminal::term_widget::*;
    use std::cell::{Cell, RefCell};
    use std::ffi::c_int;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    const VTE_TERMPROP_XTERM_TITLE: &str = "xterm.title";

    thread_local! {
        static WIN: RefCell<Option<gtk4::Window>> = const { RefCell::new(None) };
        static TERM: RefCell<Option<Terminal>> = const { RefCell::new(None) };
        static DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
        static IN_LOG: RefCell<PathBuf> = RefCell::new(PathBuf::new());
        static EXIT_STATUS: Cell<c_int> = const { Cell::new(0) };
        static TITLES: Cell<c_int> = const { Cell::new(0) };
        static SPAWN_ERROR: RefCell<Option<glib::Error>> = const { RefCell::new(None) };
        static SPAWNED: Cell<bool> = const { Cell::new(false) };
    }

    /// The case's terminal
    fn tw() -> Terminal {
        TERM.with_borrow(|t| t.clone()).expect("the case's terminal")
    }

    fn has_spawn_error() -> bool {
        SPAWN_ERROR.with_borrow(Option::is_some)
    }

    fn rs(c: &(f32, f32, f32, f32)) -> gdk::RGBA {
        gdk::RGBA::new(c.0, c.1, c.2, c.3)
    }

    fn dir() -> PathBuf {
        DIR.with_borrow(|d| d.clone())
    }

    fn in_log() -> PathBuf {
        IN_LOG.with_borrow(|d| d.clone())
    }

    fn spin(ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            if !glib::MainContext::default().iteration(false) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    /// Until cond(), at most 10 s
    fn wait_for(mut cond: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while !cond() && Instant::now() < end {
            if !glib::MainContext::default().iteration(false) {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        cond()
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
        let t = Terminal::new();
        t.connect_local("child-exited", false, |args| {
            EXIT_STATUS.set(args[1].get::<i32>().unwrap());
            None
        });
        t.connect_local(&format!("termprop-changed::{VTE_TERMPROP_XTERM_TITLE}"), false, |args| {
            assert_eq!(args[1].get::<String>().ok().as_deref(), Some(VTE_TERMPROP_XTERM_TITLE));
            TITLES.set(TITLES.get() + 1);
            None
        });
        EXIT_STATUS.set(-100);
        TITLES.set(0);
        SPAWNED.set(false);
        TERM.set(Some(t.clone()));
        let win = gtk4::Window::new();
        win.set_child(Some(&t));
        win.present();
        crate::support::wait_for(Duration::from_secs(2), || t.is_mapped());
        assert!(t.is_mapped());
        win.set_default_size(500, 300);
        WIN.set(Some(win));
        spin(100);
    }

    fn teardown() {
        if let Some(win) = WIN.take() {
            win.destroy();
        }
        TERM.set(None);
        spin(20);
        SPAWN_ERROR.set(None);
        let st = std::process::Command::new("rm").arg("-rf").arg(dir()).status().unwrap();
        assert!(st.success());
    }

    fn has_title() -> bool {
        tw().termprop_string_by_id(VTE_PROPERTY_ID_XTERM_TITLE).is_some()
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

    fn spawn(wd: Option<&PathBuf>, args: &[&str], flags: glib::SpawnFlags) {
        let t = tw();
        let weak = t.downgrade();
        t.spawn_async(PtyFlags::DEFAULT, wd.map(|d| d.to_str().unwrap()), args, &[], flags, || {}, -1,
                      None::<&gio::Cancellable>, move |result| {
                          assert!(weak.upgrade() == TERM.with_borrow(|t| t.clone()));
                          if let Ok(pid) = &result {
                              assert!(pid.0 != 0);
                          }
                          SPAWN_ERROR.set(result.err());
                          SPAWNED.set(true);
                      });
    }

    fn run_prog() {
        let prog = dir().join("prog");
        spawn(Some(&dir()), &[prog.to_str().unwrap()], glib::SpawnFlags::empty());
        assert!(SPAWNED.get());
        assert!(!has_spawn_error());
    }

    fn controllers() -> Vec<gtk4::EventController> {
        let ctrls = tw().observe_controllers();
        (0..ctrls.n_items()).filter_map(|i| ctrls.item(i).and_downcast::<gtk4::EventController>()).collect()
    }

    fn press(keyval: Key, mods: M) {
        for c in controllers() {
            if c.is::<gtk4::EventControllerKey>() {
                let _handled: bool = c.emit_by_name("key-pressed", &[&keyval, &0u32, &mods]);
            }
        }
    }

    /// A controller of type t (with that button, button 0: any)
    fn gesture(t: glib::Type, button: u32) -> Option<gtk4::EventController> {
        controllers().into_iter().find(|c| {
            c.type_().is_a(t)
                && (button == 0 || c.downcast_ref::<gtk4::GestureSingle>().is_some_and(|g| g.button() == button))
        })
    }

    fn feed(text: &str) {
        tw().feed(text.as_bytes());
    }

    /// Text to the program, len bytes of it (-1: all; None: nothing)
    fn feed_child(text: Option<&str>, len: isize) {
        let Some(text) = text else { return };
        let bytes = text.as_bytes();
        tw().feed_child(if len < 0 { bytes } else { &bytes[..len as usize] });
    }

    fn rgba(red: f32, green: f32, blue: f32, alpha: f32) -> (f32, f32, f32, f32) {
        (red, green, blue, alpha)
    }

    fn set_font(desc: &str) {
        tw().set_font(Some(&gtk4::pango::FontDescription::from_string(desc)));
    }

    /// (min, nat) of the terminal in orientation
    fn measure(o: Orientation) -> (c_int, c_int) {
        let (min, nat, _, _) = tw().measure(o, -1);
        (min, nat)
    }

    fn clipboard() -> gdk::Clipboard {
        tw().clipboard()
    }

    fn set_clipboard(cb: &gdk::Clipboard, text: &str) {
        cb.set_text(text);
    }

    /// The copied text (the clipboard, or the primary selection)
    fn clipboard_text(cb: &gdk::Clipboard) -> Option<String> {
        cb.content()?.value(glib::Type::STRING).ok()?.get::<String>().ok()
    }

    fn copy() {
        tw().copy_clipboard_format(Format::Text);
    }

    fn copied_now() -> Option<String> {
        let cb = clipboard();
        set_clipboard(&cb, "kept");
        copy();
        clipboard_text(&cb)
    }

    fn emit_pressed(click: &gtk4::EventController, n: c_int, x: f64, y: f64) {
        click.emit_by_name::<()>("pressed", &[&n, &x, &y]);
    }

    fn scroll(wheel: &gtk4::EventController, dy: f64) -> bool {
        wheel.emit_by_name::<bool>("scroll", &[&0.0f64, &dy])
    }

    fn drag(gst: &gtk4::EventController, x0: f64, y0: f64, dx: f64, dy: f64) {
        gst.emit_by_name::<()>("drag-begin", &[&x0, &y0]);
        gst.emit_by_name::<()>("drag-update", &[&dx, &dy]);
        gst.emit_by_name::<()>("drag-end", &[&dx, &dy]);
    }

    fn md5(data: &[u8]) -> String {
        glib::compute_checksum_for_data(glib::ChecksumType::Md5, data).unwrap().to_string()
    }

    /// What the terminal draws (mapped)
    fn rendered() -> gtk4::cairo::ImageSurface {
        let t = tw();
        // SAFETY: the case's terminal, mapped and held while it renders
        unsafe { render(t.upcast_ref::<gtk4::Widget>().as_ptr()) }
    }

    fn render_sum() -> String {
        let mut s = rendered();
        let data = s.data().unwrap();
        md5(&data)
    }

    /// What the terminal draws once the screen is cleared and text fed (len
    /// bytes of it, -1: all): the checksum of its pixels
    fn drawn(text: &[u8], len: isize) -> String {
        feed("\x1b[0m\x1b[2J\x1b[H");
        tw().feed(if len < 0 { text } else { &text[..len as usize] });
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
        let mut s = rendered();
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

    fn click_gesture() -> gtk4::EventController {
        gesture(gtk4::GestureClick::static_type(), gdk::BUTTON_PRIMARY).expect("the click gesture")
    }

    fn wheel_controller() -> gtk4::EventController {
        gesture(gtk4::EventControllerScroll::static_type(), 0).expect("the wheel controller")
    }

    fn word_at(x: f64, y: f64) -> Option<String> {
        emit_pressed(&click_gesture(), 2, x, y);
        copied_now()
    }

    /// The title property and its length (0 without one)
    fn termprop_title(id: c_int, size: &mut usize) -> Option<String> {
        let t = tw().termprop_string_by_id(id);
        *size = t.as_ref().map_or(0, Vec::len);
        t.map(|t| String::from_utf8_lossy(&t).into_owned())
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
        assert_eq!(termprop_title(VTE_PROPERTY_ID_XTERM_TITLE, &mut size).as_deref(), Some("the title"));
        assert_eq!(size, 9);
        assert!(termprop_title(0, &mut size).is_none());
        assert_eq!(size, 0);
        // A second program refused while one runs
        spawn(None, &["true"], glib::SpawnFlags::SEARCH_PATH);
        assert!(SPAWN_ERROR.with_borrow(|e| e.as_ref().is_some_and(|e| e.matches(gio::IOErrorEnum::Busy))));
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
        spawn(None, &["no-such-program-here"], glib::SpawnFlags::SEARCH_PATH);
        assert!(has_spawn_error());
        teardown();
    }

    pub fn keys() {
        if no_display() {
            return;
        }
        setup();
        run_prog();
        assert!(wait_for(has_title));
        press(Key::Up, M::empty());
        check_read("1b 5b 41 ");
        press(Key::Left, M::CONTROL_MASK | M::SHIFT_MASK);
        check_read("1b 5b 31 3b 36 44 ");
        press(Key::F1, M::empty());
        check_read("1b 4f 50 ");
        press(Key::F5, M::ALT_MASK);
        check_read("1b 5b 31 35 3b 33 7e ");
        press(Key::Delete, M::empty());
        check_read("1b 5b 33 7e ");
        press(Key::c, M::CONTROL_MASK);
        check_read("03 ");
        press(Key::bracketleft, M::CONTROL_MASK);
        check_read("1b ");
        press(Key::x, M::ALT_MASK);
        check_read("1b 78 ");
        press(Key::BackSpace, M::empty());
        check_read("7f ");
        press(Key::BackSpace, M::CONTROL_MASK);
        check_read("08 ");
        press(Key::Tab, M::SHIFT_MASK);
        check_read("1b 5b 5a ");
        press(Key::Return, M::ALT_MASK);
        check_read("1b 0d ");
        press(Key::F3, M::empty());
        check_read("1b 4f 52 ");
        press(Key::F11, M::empty());
        check_read("1b 5b 32 33 7e ");
        press(Key::_2, M::CONTROL_MASK);
        check_read("00 ");
        press(Key::_8, M::CONTROL_MASK);
        check_read("7f ");
        press(Key::slash, M::CONTROL_MASK);
        check_read("1f ");
        // Application cursor mode (set by the program; fed here)
        feed("\x1b[?1h");
        press(Key::Down, M::empty());
        check_read("1b 4f 42 ");
        // Paste: line breaks as Enter, control characters dropped; bracketed
        set_clipboard(&clipboard(), "a\r\nb\nc\x01\td");
        tw().paste_clipboard();
        check_read("61 0d 62 0d 63 09 64 ");
        feed("\x1b[?2004h");
        set_clipboard(&clipboard(), "p");
        tw().paste_clipboard();
        check_read("1b 5b 32 30 30 7e 70 1b 5b 32 30 31 7e ");
        // Focus events reported once asked
        feed("\x1b[?1004h");
        let win = WIN.with_borrow(|w| w.clone()).unwrap();
        tw().grab_focus();
        spin(30);
        let _ = std::fs::remove_file(in_log());
        gtk4::prelude::GtkWindowExt::set_focus(&win, None::<&gtk4::Widget>);
        check_read("1b 5b 4f ");
        tw().grab_focus();
        check_read("1b 5b 49 ");
        teardown();
    }

    pub fn selection_scroll() {
        if no_display() {
            return;
        }
        setup();
        set_font("Monospace 10");
        let (min, nat) = measure(Orientation::Vertical);
        assert!(min > 0);
        assert_eq!(nat, min * 24);
        let cell_h = min;
        let (min, nat) = measure(Orientation::Horizontal);
        assert!(nat > min * 30);
        let cell_w = nat as f64 / 80.0;
        run_prog();
        assert!(wait_for(has_title));
        spin(50);
        // A double click on the word: selected (word characters: - too) and copied
        let click = click_gesture();
        emit_pressed(&click, 2, cell_w * 3.5, cell_h as f64 / 2.0);
        copy();
        let cb = clipboard();
        assert!(cb.content().is_some());
        assert_eq!(clipboard_text(&cb).as_deref(), Some("hello-world"));
        // A single click drops it: nothing more copied
        emit_pressed(&click, 1, 1.0, 1.0);
        set_clipboard(&cb, "kept");
        copy();
        assert_eq!(clipboard_text(&cb).as_deref(), Some("kept"));
        // Lines into the scrollback; the wheel scrolls back, typing comes back
        // down; on the alternate screen the wheel sends arrows
        for _ in 0..60 {
            feed("line\r\n");
        }
        let wheel = wheel_controller();
        assert!(scroll(&wheel, -1.0));
        feed("\x1b[?1049h");
        let _ = std::fs::remove_file(in_log());
        scroll(&wheel, 1.0);
        check_read("1b 5b 42 1b 5b 42 1b 5b 42 ");
        // Half notches: 1.5 lines each, the half kept for the next one
        scroll(&wheel, 0.5);
        scroll(&wheel, 0.5);
        check_read("1b 5b 42 1b 5b 42 1b 5b 42 ");
        // Colours: drawn without error
        let fg = rgba(1.0, 1.0, 0.0, 1.0);
        let bg = rgba(0.0, 0.0, 0.3, 1.0);
        tw().set_colors(Some(&rs(&fg)), Some(&rs(&bg)), &[]);
        tw().set_color_cursor(Some(&rs(&fg)));
        tw().set_color_highlight(None);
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
        let palette: Vec<(f32, f32, f32, f32)> =
            (0..16).map(|i| rgba((i % 8) as f32 / 8.0, 0.5, 1.0 - (i % 8) as f32 / 8.0, 1.0)).collect();
        let palette: Vec<gdk::RGBA> = palette.iter().map(rs).collect();
        tw().set_colors(None, None, &palette.iter().collect::<Vec<_>>());
        assert_drawn("\x1b[91mX", "\x1b[31mX", true);
        assert_drawn("\x1b[91mX", "\x1b[32mX", false);
        // A length given: only that much fed
        let a = drawn(b"XY", 1);
        let b = drawn(b"X", -1);
        assert_eq!(a, b);

        // Selections: a word with wide characters, a drag backwards on a row,
        // the drag of a double click not moving, the primary selection
        let (cell_h, _) = measure(Orientation::Vertical);
        let (_, nat) = measure(Orientation::Horizontal);
        let cell_w = nat as f64 / 80.0;
        drawn("a\u{4e2d}b c abcdefghij".as_bytes(), -1);
        let click = click_gesture();
        emit_pressed(&click, 2, cell_w * 0.5, cell_h as f64 / 2.0);
        assert_eq!(copied_now().as_deref(), Some("a\u{4e2d}b"));
        let primary = tw().primary_clipboard();
        assert_eq!(clipboard_text(&primary).as_deref(), Some("a\u{4e2d}b"));
        let drag_g = gesture(gtk4::GestureDrag::static_type(), 0).expect("the drag gesture");
        let y = cell_h as f64 / 2.0;
        drag(&drag_g, cell_w * 9.5, y, cell_w * 4.0, 0.0);
        let forward = copied_now();
        drag(&drag_g, cell_w * 13.5, y, -cell_w * 4.0, 0.0);
        let backward = copied_now();
        assert_ne!(forward.as_deref(), Some("kept"));
        assert_eq!(forward, backward);
        // The drag of a double click, not moving: its word kept
        emit_pressed(&click, 2, cell_w * 0.5, y);
        drag(&drag_g, cell_w * 0.5, y, 0.0, 0.0);
        assert_eq!(copied_now().as_deref(), Some("a\u{4e2d}b"));

        // The scrollback: the wheel goes back
        let bottom = drawn(lines80().as_bytes(), -1);
        let wheel = wheel_controller();
        scroll(&wheel, -1.0);
        let back = render_sum();
        assert_ne!(back, bottom);
        // Shift+PgUp: a page back (the rows but one): the top row then line
        // 82 - 2 * rows of the 81
        let rows = tw().height() / cell_h;
        assert!(rows > 2);
        assert!(rows < 41);
        press(Key::Page_Down, M::SHIFT_MASK); // back at the bottom
        drawn(lines80().as_bytes(), -1);
        press(Key::Page_Up, M::SHIFT_MASK);
        let text = word_at(cell_w * 5.5, cell_h as f64 / 2.0);
        assert_eq!(text, Some(format!("{}", 82 - 2 * rows)));
        // A selection of blanks copies nothing
        press(Key::Page_Down, M::SHIFT_MASK);
        drawn(b"", -1);
        drag(&drag_g, cell_w * 40.5, cell_h as f64 * 2.5, cell_w * 10.0, 0.0);
        assert_eq!(copied_now().as_deref(), Some("kept"));
        // The cursor on a wide character: as wide
        let red = rgba(1.0, 0.0, 0.0, 1.0);
        tw().set_color_cursor(Some(&rs(&red)));
        tw().grab_focus();
        drawn("\u{4e2d}\x1b[2D".as_bytes(), -1);
        assert!(red_pixels((cell_w * 1.2) as c_int, 0, (cell_w * 1.8) as c_int, cell_h) > 0);
        drawn(b"ab\x1b[2D", -1);
        assert_eq!(red_pixels((cell_w * 1.2) as c_int, 0, (cell_w * 1.8) as c_int, cell_h), 0);
        teardown();

        // A view scrolled back stays on its lines as the program prints
        setup();
        spawn(Some(&dir()), &["/bin/sh", "-c", "sleep 1.5; printf 'late\\n'; sleep 30"], glib::SpawnFlags::empty());
        assert!(!has_spawn_error());
        feed(&lines80());
        let wheel = wheel_controller();
        scroll(&wheel, -2.0);
        let back = render_sum();
        spin(2500);
        let kept = render_sum();
        assert_eq!(kept, back);
        teardown();

        // A program by name without G_SPAWN_SEARCH_PATH: not looked up in PATH
        // (its exec fails: 127)
        setup();
        spawn(Some(&dir()), &["true"], glib::SpawnFlags::empty());
        assert!(!has_spawn_error());
        assert!(wait_for(has_exited));
        assert!(libc::WIFEXITED(EXIT_STATUS.get()));
        assert_eq!(libc::WEXITSTATUS(EXIT_STATUS.get()), 127);
        teardown();

        // A missing program's error drawn
        setup();
        let blank = drawn(b"", -1);
        spawn(None, &["no-such-program-here"], glib::SpawnFlags::SEARCH_PATH);
        assert!(has_spawn_error());
        let err = render_sum();
        assert_ne!(err, blank);
        teardown();
    }
}

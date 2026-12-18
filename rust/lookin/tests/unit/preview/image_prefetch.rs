//! Unit tests of image_prefetch (rust/lookin/src/preview/image_prefetch.rs):
//! the images next to the selection (the two below, the one above) decoded
//! ahead, not GIFs, other files, other types of rows, rows without a path,
//! nothing without a selection or a tree. What is decoded is seen on the
//! files opened: each row's path is a named pipe that this test serves
//! (opened for writing while a reader waits, closed at once: an empty
//! file). Waits poll. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::explorer::explorer_row::{explorer_row_append, ExplorerRow};
use lookin::explorer::explorer_tree::{explorer_tree_get_root, explorer_tree_new, explorer_tree_select, explorer_tree_visible_row};
use lookin::preview::image_prefetch::image_prefetch_neighbours;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "image_prefetch",
    display: true,
    cases: &[("neighbours", neighbours)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

type Row = *mut ExplorerRow;

thread_local! {
    static DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static PIPES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; // paths
    static OPENED: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) }; // basenames of the pipes opened
    static SERIAL: Cell<u32> = const { Cell::new(0) };
}

fn init() {
    DIR.with_borrow_mut(|d| *d = tmp_dir("image-prefetch-XXXXXX"));
}

fn fini() {
    PIPES.with_borrow(|p| {
        for path in p {
            let _ = std::fs::remove_file(path);
        }
    });
    let _ = std::fs::remove_dir(DIR.with_borrow(PathBuf::clone));
}

fn new_pipe(name: &str) -> String {
    let serial = SERIAL.get();
    SERIAL.set(serial + 1);
    let path = format!("{}/{}-{}", DIR.with_borrow(|d| d.to_str().unwrap().to_string()), serial, name);
    let c = cstr(&path);
    // SAFETY: a C string
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    PIPES.with_borrow_mut(|p| p.push(path.clone()));
    path
}

fn serve() -> bool {
    let mut any = false;
    let pipes = PIPES.with_borrow(Vec::clone);
    for path in pipes {
        let c = cstr(&path);
        // SAFETY: a C string; the descriptor is closed at once
        let fd = unsafe { libc::open(c.as_ptr(), libc::O_WRONLY | libc::O_NONBLOCK) };
        if fd < 0 {
            continue;
        }
        // SAFETY: the descriptor opened above
        unsafe { libc::close(fd) };
        any = true;
        let file = path.rsplit('/').next().unwrap();
        let base = &file[file.find('-').unwrap() + 1..];
        OPENED.with_borrow_mut(|o| o.insert(base.to_string()));
    }
    any
}

/// Serve the pipes until the names expected were opened and then none for
/// 300 ms (5 s at most). The decodings run on GLib's thread pool: under
/// load a worker may reach its open() more than 300 ms after the prefetch,
/// so the quiet time counts only once the expected ones came (the C waited
/// for 300 ms of quiet from the start and failed once that way)
fn serve_until_quiet(expected: &str) {
    let mut last = Instant::now();
    let cap = last + Duration::from_secs(5);
    let came = || {
        OPENED.with_borrow(|o| expected.split(' ').filter(|n| !n.is_empty()).all(|n| o.contains(n)))
    };
    while (!came() || last.elapsed() < Duration::from_millis(300)) && Instant::now() < cap {
        while iterate(false) {}
        if serve() {
            last = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The names opened since the last call, sorted, space-separated
fn take_opened() -> String {
    OPENED.with_borrow_mut(|o| {
        let s = o.iter().cloned().collect::<Vec<_>>().join(" ");
        o.clear();
        s
    })
}

fn add(parent: Row, ty: &str, name: &str, with_path: bool) -> Row {
    let path = if with_path { new_pipe(name) } else { String::new() };
    let (t, n, p) = (cstr(ty), cstr(name), cstr(&path));
    // SAFETY: a live row, C strings
    unsafe { explorer_row_append(parent, t.as_ptr(), n.as_ptr(), n.as_ptr(), p.as_ptr()) }
}

/// New pipes for the rows (never decoded yet)
fn renew(root: Row) {
    // SAFETY: root's children are ExplorerRows; a row's path is a g_malloc'd string
    unsafe {
        let children = (*root).children as *mut gtk4::gio::ffi::GListModel;
        for i in 0..gtk4::gio::ffi::g_list_model_get_n_items(children) {
            let r = gtk4::gio::ffi::g_list_model_get_item(children, i) as Row;
            if *(*r).path != 0 {
                let path = new_pipe(borrowed((*r).name).unwrap());
                glib::ffi::g_free((*r).path.cast());
                (*r).path = glib::ffi::g_strdup(cstr(&path).as_ptr());
            }
            gobject::g_object_unref(r.cast());
        }
    }
}

/// The names the prefetch opens; expected: those it should (waited for)
fn prefetch(app: *mut AppData, root: Row, expected: &str) -> String {
    renew(root);
    // SAFETY: the case's app
    unsafe { image_prefetch_neighbours(app) };
    serve_until_quiet(expected);
    take_opened()
}

fn select(tree: *mut std::ffi::c_void, row: Row) -> bool {
    // SAFETY: a live tree and one of its rows
    unsafe { explorer_tree_select(tree, row) != 0 }
}

fn neighbours() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started; the window is destroyed at the end; a zeroed
    // AppData is what g_new0() gave
    let (win, app) = unsafe {
        let win = g::gtk_window_new();
        let view = g::gtk_text_view_new();
        g::gtk_window_set_child(win.cast(), view);
        g::gtk_window_set_default_size(win.cast(), 400, 300);
        g::gtk_window_present(win.cast());
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        (*app).text_view = view;
        (win, app)
    };

    // No tree: nothing
    // SAFETY: the case's app
    unsafe { image_prefetch_neighbours(app) };

    // SAFETY: a new tree held by the case
    let tree = unsafe { explorer_tree_new() };
    // SAFETY: the case's app
    unsafe { (*app).tree = tree };
    // SAFETY: a live tree
    let root = unsafe { explorer_tree_get_root(tree) };
    add(root, "file", "x.txt", true); // 0
    let a = add(root, "file", "a.png", true); // 1
    add(root, "file", "b.gif", true); // 2
    let c = add(root, "file", "c.jpg", true); // 3
    add(root, "file", "d.PNG", true); // 4
    add(root, "dir", "e.png", true); // 5
    let f = add(root, "file", "f.png", true); // 6
    add(root, "file", "g.png", false); // 7: no path
    add(root, "arc_file", "h.png", true); // 8
    add(root, "file", "i.GIF", true); // 9
    let j = add(root, "file", "j.jpeg", true); // 10

    // No selection: nothing
    assert_eq!(prefetch(app, root, ""), "");
    // a.png: b.gif below (not), x.txt above (not), c.jpg two below
    assert!(select(tree, a));
    assert_eq!(prefetch(app, root, "c.jpg"), "c.jpg");
    // c.jpg: d.PNG below, b.gif above (not), e.png two below (a dir)
    assert!(select(tree, c));
    assert_eq!(prefetch(app, root, "d.PNG"), "d.PNG");
    // f.png: g.png (no path), e.png above (a dir), h.png (an archive entry)
    assert!(select(tree, f));
    assert_eq!(prefetch(app, root, ""), "");
    // The last row: i.GIF above (not); a.png at the top, f.png...
    assert!(select(tree, j));
    assert_eq!(prefetch(app, root, ""), "");
    // The first row: a.png below, b.gif two below; nothing above
    // SAFETY: a live tree
    assert!(select(tree, unsafe { explorer_tree_visible_row(tree, 0) }));
    assert_eq!(prefetch(app, root, "a.png"), "a.png");
    // d.PNG: e.png below (a dir), c.jpg above, f.png two below
    // SAFETY: a live tree
    assert!(select(tree, unsafe { explorer_tree_visible_row(tree, 4) }));
    assert_eq!(prefetch(app, root, "c.jpg f.png"), "c.jpg f.png");

    // SAFETY: the case's tree, app and window
    unsafe {
        gobject::g_object_unref(tree.cast());
        (*app).tree = std::ptr::null_mut();
        image_prefetch_neighbours(app);
    }
    serve_until_quiet("");
    // SAFETY: as above
    unsafe {
        drop(Box::from_raw(app));
        g::gtk_window_destroy(win.cast());
    }
}

//! Unit tests of archive_tree (rust/lookin/src/explorer/archive_tree.rs):
//! archive rows made like file_list makes them in an explorer tree of a
//! window, the tree's "row-toggled" handled by
//! archive_tree_handle_row_toggled(). Listing (folders first, names without
//! case, folders made from the files' paths, unsafe names cleaned or dropped,
//! empty folders, the entry paths as stored), an archive collapsed then
//! opened again, collapsed or removed while listing, unreadable, empty and too
//! large archives; resolving an entry (extracted in the background, the
//! selection signalled again, then the cached copy; an error in the buffer;
//! not for other rows). Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use crate::support::display::no_display;
use crate::support::text::{set_text, text};
use crate::support::zip_builder::ZipBuilder;
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::explorer::archive_tree::*;
use lookin::explorer::explorer_row::*;
use lookin::explorer::explorer_tree::*;
use std::cell::Cell;
use std::ffi::{c_int, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "archive_tree",
    display: true,
    cases: &[("kinds", kinds), ("listing", listing), ("errors", errors), ("resolve", resolve)],
    init: Some(init),
    fini: Some(fini),
};

type Row = *mut ExplorerRow;

static ROOT: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static TREE: Cell<Tree> = const { Cell::new(null_mut()) };
    static WIN: Cell<*mut g::GtkWidget> = const { Cell::new(null_mut()) };
    static SELECTIONS: Cell<i32> = const { Cell::new(0) };
}

fn init() {
    let root = tmp_dir("test-archive-tree-XXXXXX");
    setenv("XDG_CACHE_HOME", root.join("cache").to_str().unwrap());
    ROOT.set(root).unwrap();
}

fn fini() {
    if let Some(root) = ROOT.get() {
        if std::fs::remove_dir_all(root).is_err() {
            eprintln!("cannot remove {}", root.display());
        }
    }
}

fn root() -> &'static PathBuf {
    ROOT.get().unwrap()
}

fn app() -> *mut AppData {
    APP.get()
}

fn tree() -> Tree {
    TREE.get()
}

unsafe extern "C" fn on_toggled(_t: Tree, row: Row, expanded: c_int, _data: *mut c_void) {
    // SAFETY: row is a live row of its tree
    if let Some(row) = unsafe { RowObj::from_raw(row) } {
        archive_tree_handle_row_toggled(app_static(app()), &row, expanded != 0);
    }
}

unsafe extern "C" fn on_selection(_t: Tree, _data: *mut c_void) {
    SELECTIONS.set(SELECTIONS.get() + 1);
}

fn wait_ms(ms: u64) {
    crate::support::app::spin(ms);
}

/// Spin until cond holds, up to 5 s: the extraction runs late on a loaded
/// machine
fn wait_for(mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !cond() && Instant::now() < end {
        wait_ms(10);
    }
}

fn busy(row: Row) -> bool {
    // SAFETY: a live row
    archive_tree_is_listing(&unsafe { RowObj::from_raw(row) }.unwrap())
}

fn wait_listed(row: Row) {
    for _ in 0..500 {
        if !busy(row) {
            break;
        }
        wait_ms(10);
    }
    assert!(!busy(row));
    wait_ms(20);
}

fn at(name: &str) -> String {
    root().join(name).to_str().unwrap().to_string()
}

fn write_zip(name: &str, zb: ZipBuilder) {
    std::fs::write(at(name), zb.finish_vec()).unwrap();
}

fn connect(instance: Tree, signal: &std::ffi::CStr, handler: unsafe extern "C" fn()) {
    // SAFETY: a live GObject; the handler has the signal's signature
    unsafe { gobject::g_signal_connect_data(instance.cast(), signal.as_ptr(), Some(handler), null_mut(), None, 0) };
}

fn setup() {
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave;
    // handlers of the signals' signatures
    unsafe {
        let app = crate::support::app::app_new();
        let tree = explorer_tree_new();
        (*app).tree.set_ptr(tree.cast());
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 400, 600);
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), explorer_tree_get_widget(tree).cast());
        g::gtk_window_set_child(win.cast(), scroll);
        g::gtk_window_present(win.cast());
        let tog: unsafe extern "C" fn(Tree, Row, c_int, *mut c_void) = on_toggled;
        let sel: unsafe extern "C" fn(Tree, *mut c_void) = on_selection;
        connect(tree, c"row-toggled", std::mem::transmute::<_, unsafe extern "C" fn()>(tog));
        connect(tree, c"selection-changed", std::mem::transmute::<_, unsafe extern "C" fn()>(sel));
        APP.set(app);
        TREE.set(tree);
        WIN.set(win);
    }
    SELECTIONS.set(0);
}

fn teardown() {
    wait_ms(50);
    // SAFETY: the suite's window, tree and app
    unsafe {
        g::gtk_window_destroy(WIN.get().cast());
        gobject::g_object_unref(tree().cast());
        let app = app();
        if !(*app).buffer.ptr().is_null() {
            gobject::g_object_unref((*app).buffer.ptr().cast());
        }
    }
    APP.set(null_mut());
    TREE.set(null_mut());
}

fn append(parent: Row, ty: &str, name: &str, label: &str, path: &str, container: bool) -> Row {
    let (t, n, l, p) = (cstr(ty), cstr(name), cstr(label), cstr(path));
    // SAFETY: a live row, C strings
    unsafe {
        if container {
            explorer_row_append_container(parent, t.as_ptr(), n.as_ptr(), l.as_ptr(), p.as_ptr())
        } else {
            explorer_row_append(parent, t.as_ptr(), n.as_ptr(), l.as_ptr(), p.as_ptr())
        }
    }
}

fn top() -> Row {
    // SAFETY: the suite's tree
    unsafe { explorer_tree_get_root(tree()) }
}

/// As file_list makes it: a container "file" row, not loaded, "..."
fn add_archive(name: &str) -> Row {
    let row = append(top(), "file", name, name, &at(name), true);
    // SAFETY: a live row
    unsafe { explorer_row_set_loaded(row, 0) };
    append(row, "-", "", "...", "", false);
    row
}

fn n_children(row: Row) -> u32 {
    // SAFETY: a live row
    unsafe { explorer_row_n_children(row) }
}

fn child(row: Row, i: u32) -> Row {
    // SAFETY: a live row, i in range
    unsafe { explorer_row_child(row, i) }
}

fn s(p: *const std::ffi::c_char) -> &'static str {
    // SAFETY: NULL or a string of a live row
    unsafe { borrowed(p) }.unwrap_or("")
}

/// The rows under row: "type label [path after '!/'] *loaded ~glyph"
fn dump(out: &mut String, row: Row, depth: usize) {
    for i in 0..n_children(row) {
        let c = child(row, i);
        // SAFETY: a live row
        let (path, ty, label, glyph, loaded) = unsafe { (s((*c).path), s((*c).type_), s((*c).label), (*c).glyph, (*c).loaded) };
        out.push_str(&format!("{:w$}{} '{}'", "", ty, label, w = depth * 2));
        if let Some(bang) = path.find("!/") {
            out.push_str(&format!(" {}", &path[bang + 2..]));
        }
        // SAFETY: a live row
        if loaded != 0 && unsafe { explorer_row_is(c, c"arc_dir".as_ptr()) } != 0 {
            out.push_str(" *");
        }
        if !glyph.is_null() && !s(glyph).is_empty() {
            out.push_str(&format!(" ~{}", s(glyph)));
        }
        out.push('\n');
        dump(out, c, depth + 1);
    }
}

fn rows(row: Row) -> String {
    let mut out = String::new();
    dump(&mut out, row, 0);
    out
}

fn assert_rows(row: Row, want: &str) {
    assert_eq!(rows(row), want);
}

fn find(row: Row, name: &str) -> Row {
    for i in 0..n_children(row) {
        let c = child(row, i);
        // SAFETY: a live row
        if s(unsafe { (*c).name }) == name {
            return c;
        }
        let inn = find(c, name);
        if !inn.is_null() {
            return inn;
        }
    }
    null_mut()
}

const MAIN_ROWS: &str = "arc_dir 'Alpha' Alpha * ~folder\n\
    \x20 - '  (empty)'\n\
    arc_dir 'docs' docs * ~folder\n\
    \x20 arc_dir 'sub' docs/sub * ~folder\n\
    \x20   arc_file 'deep.c' docs/sub/deep.c\n\
    \x20 arc_file 'double.txt' docs//double.txt\n\
    \x20 arc_file 'readme.txt' docs/readme.txt\n\
    arc_dir 'dot' dot * ~folder\n\
    \x20 arc_file 'x' ./dot/x\n\
    arc_dir 'empty' empty * ~folder\n\
    \x20 - '  (empty)'\n\
    arc_dir 'zeta' zeta * ~folder\n\
    \x20 arc_file 'a' zeta/a\n\
    arc_file 'abs.txt' /abs.txt\n\
    arc_file 'alpha.txt' alpha.txt\n\
    arc_file 'b.txt' b.txt\n\
    arc_file 'B.txt' B.txt\n\
    arc_file 'top.md' top.md\n";

fn make_main(name: &str) {
    let mut zb = ZipBuilder::new(false);
    zb.add("docs/readme.txt", "hello archive\n", true);
    zb.add("docs/sub/deep.c", "int x;\n", false);
    zb.add("top.md", "# top\n", false);
    zb.add("b.txt", "lower\n", true);
    zb.add("B.txt", "upper\n", false);
    zb.add("empty/", "", false);
    zb.add("docs/", "", false);
    zb.add("../evil.txt", "evil\n", false);
    zb.add("./dot/x", "dot\n", false);
    zb.add("/abs.txt", "abs\n", false);
    zb.add("zeta/a", "za\n", false);
    zb.add("Alpha/", "", false);
    zb.add("alpha.txt", "al\n", false);
    zb.add("docs//double.txt", "dd\n", false);
    write_zip(name, zb);
}

fn is_archive(row: Row) -> bool {
    // SAFETY: NULL or a live row
    unsafe { RowObj::from_raw(row) }.is_some_and(|r| archive_tree_is_archive(&r))
}

fn is_entry(row: Row) -> bool {
    // SAFETY: NULL or a live row
    unsafe { RowObj::from_raw(row) }.is_some_and(|r| archive_tree_is_entry(&r))
}

fn toggled(row: Row, expanded: bool) -> bool {
    // SAFETY: row NULL or a live row
    unsafe { RowObj::from_raw(row) }.is_some_and(|row| archive_tree_handle_row_toggled(app_static(app()), &row, expanded))
}

fn expand(row: Row, expanded: bool) {
    // SAFETY: the suite's tree, a live row
    unsafe { explorer_tree_set_expanded(tree(), row, expanded as c_int) };
}

fn select(row: Row) -> bool {
    // SAFETY: the suite's tree, a live row
    unsafe { explorer_tree_select(tree(), row) != 0 }
}

fn loaded(row: Row) -> bool {
    // SAFETY: a live row
    unsafe { (*row).loaded != 0 }
}

fn kinds() {
    if no_display() {
        return;
    }
    setup();
    make_main("k.zip");
    let arc = add_archive("k.zip");
    let plain = append(top(), "file", "plain.zip", "plain.zip", "/x/plain.zip", false);
    let dir = append(top(), "dir", "d", "d", root().to_str().unwrap(), true);
    assert!(is_archive(arc));
    assert!(!is_archive(plain)); // no children
    assert!(!is_archive(dir));
    assert!(!is_archive(null_mut()));
    assert!(!is_entry(arc));
    assert!(!toggled(plain, true));
    assert!(!toggled(dir, true));
    expand(arc, true);
    wait_listed(arc);
    let docs = find(arc, "docs");
    let readme = find(arc, "readme.txt");
    {
        assert!(is_entry(docs));
        assert!(is_entry(readme));
        assert!(!is_archive(readme));
    }
    // An archive folder: handled, nothing to list
    assert!(toggled(docs, true));
    assert!(toggled(docs, false));
    assert_eq!(n_children(docs), 3);
    // An entry is no archive: not handled
    assert!(!toggled(readme, true));
    teardown();
}

fn listing() {
    if no_display() {
        return;
    }
    setup();
    make_main("m.zip");
    let arc = add_archive("m.zip");
    // Listed only while expanded: the placeholder reused
    assert!(toggled(arc, true));
    assert_rows(arc, "- '  (reading...)'\n");
    wait_listed(arc);
    assert_rows(arc, "- '  (reading...)'\n");
    assert!(!loaded(arc));
    expand(arc, true);
    wait_listed(arc);
    assert_rows(arc, MAIN_ROWS);
    assert!(loaded(arc));
    // SAFETY: the suite's tree, a live row
    assert!(unsafe { explorer_tree_is_expanded(tree(), arc) } != 0);
    // Loaded: expanding again lists nothing
    assert!(toggled(arc, true));
    assert!(!busy(arc));
    // Collapsed: the entries dropped, read again next time
    expand(arc, false);
    assert_rows(arc, "- '...'\n");
    assert!(!loaded(arc));
    let mut zb = ZipBuilder::new(false);
    zb.add("only.txt", "o\n", false);
    zb.add("e1/", "", false);
    zb.add("e2/sub/", "", false);
    write_zip("m.zip", zb);
    expand(arc, true);
    wait_listed(arc);
    assert_rows(
        arc,
        "arc_dir 'e1' e1 * ~folder\n\
         \x20 - '  (empty)'\n\
         arc_dir 'e2' e2 * ~folder\n\
         \x20 arc_dir 'sub' e2/sub * ~folder\n\
         \x20   - '  (empty)'\n\
         arc_file 'only.txt' only.txt\n",
    );
    // Collapsed while listing: kept as it is, then listed
    expand(arc, false);
    expand(arc, true);
    expand(arc, false);
    assert!(busy(arc));
    assert_rows(arc, "- '  (reading...)'\n");
    expand(arc, true);
    wait_listed(arc);
    assert_eq!(n_children(arc), 3);
    // Several rows at the start: one note left, the others removed
    expand(arc, false);
    // SAFETY: a live row
    unsafe { explorer_row_remove_children(arc) };
    append(arc, "x", "x", "x", "", false);
    append(arc, "y", "y", "y", "", false);
    // SAFETY: a live row
    unsafe { explorer_row_set_loaded(arc, 0) };
    toggled(arc, true);
    assert_rows(arc, "- '  (reading...)'\n");
    wait_listed(arc);
    teardown();
}

fn errors() {
    if no_display() {
        return;
    }
    setup();
    std::fs::write(at("bad.zip"), b"PK\x03\x04 not a zip at all").unwrap();
    write_zip("none.zip", ZipBuilder::new(false));
    let mut zb = ZipBuilder::new(false);
    for i in 0..20002u32 {
        zb.add(&format!("f{i:05}"), "", false);
    }
    write_zip("many.zip", zb);
    let b = add_archive("bad.zip");
    let missing = add_archive("missing.zip");
    let none = add_archive("none.zip");
    let many = add_archive("many.zip");
    expand(b, true);
    expand(missing, true);
    expand(none, true);
    expand(many, true);
    wait_listed(b);
    wait_listed(missing);
    wait_listed(none);
    wait_listed(many);
    let label = rows(b);
    assert!(label.starts_with("- '  (") && label.ends_with(")'\n"), "{label}");
    assert!(!label.contains("reading"));
    assert!(!loaded(b)); // read again next time
    // Read again while expanded: its note reused (the selection kept)
    let note = child(b, 0);
    assert!(select(note));
    assert!(toggled(b, true));
    // SAFETY: the suite's tree, a live row
    unsafe {
        assert!(explorer_tree_get_selected(tree()) == note);
        assert_eq!(s((*note).label), "  (reading...)");
    }
    wait_listed(b);
    let want = format!("- '  (Error opening file {}/missing.zip: No such file or directory)'\n", root().display());
    assert_rows(missing, &want);
    assert_rows(none, "- '  (empty)'\n");
    assert!(loaded(none));
    assert_eq!(n_children(many), 20001);
    let last = child(many, 20000);
    // SAFETY: live rows
    unsafe {
        assert_eq!(s((*last).label), "  (more entries not shown)");
        assert_eq!(s((*child(many, 19999)).name), "f19999");
    }
    // Removed while listing: nothing added
    let gone = add_archive("none.zip");
    // SAFETY: a live row, referenced while removed
    unsafe {
        gobject::g_object_ref(gone.cast());
        expand(gone, true);
        explorer_row_remove(gone);
        wait_listed(gone);
        assert_rows(gone, "- '  (reading...)'\n");
        gobject::g_object_unref(gone.cast());
    }
    teardown();
}

fn buffer() -> *mut g::GtkTextBuffer {
    // SAFETY: the suite's app
    unsafe { (*app()).buffer.ptr().cast() }
}

fn buffer_starts(prefix: &str) -> bool {
    text(buffer()).starts_with(prefix)
}

/// The path archive_tree_resolve() gives (None while in flight)
fn resolve_row(row: Row) -> Option<String> {
    // SAFETY: a live row
    unsafe { RowObj::from_raw(row) }
        .and_then(|row| archive_tree_resolve(app_static(app()), &row))
        .map(|p| String::from_utf8(p).unwrap())
}

/// Resolved once extracted (NULL while in flight)
fn resolved(row: Row) -> bool {
    resolve_row(row).is_some()
}

fn resolve() {
    if no_display() {
        return;
    }
    setup();
    // SAFETY: the suite's app
    unsafe { (*app()).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()).cast()) };
    make_main("r.zip");
    let arc = add_archive("r.zip");
    expand(arc, true);
    wait_listed(arc);
    let readme = find(arc, "readme.txt");
    let deep = find(arc, "deep.c");
    expand(find(arc, "docs"), true);
    expand(find(arc, "zeta"), true);
    wait_ms(30);
    // Selected: extracted, the selection signalled again
    assert!(select(readme));
    SELECTIONS.set(0);
    assert!(resolve_row(readme).is_none());
    // In flight: NULL, not extracted twice; on a loaded machine the thread
    // may already be done, then the cached path
    let again = resolve_row(readme);
    assert!(again.as_deref().is_none_or(|a| a.ends_with("/docs/readme.txt")));
    wait_for(|| SELECTIONS.get() == 1);
    wait_ms(50);
    assert_eq!(SELECTIONS.get(), 1);
    let cached = resolve_row(readme).expect("cached");
    assert!(cached.ends_with("/docs/readme.txt"));
    assert_eq!(std::fs::read_to_string(&cached).ok().as_deref(), Some("hello archive\n"));
    // Not selected: extracted, no signal
    SELECTIONS.set(0);
    assert!(resolve_row(deep).is_none());
    wait_for(|| resolved(deep));
    assert_eq!(SELECTIONS.get(), 0);
    let cached = resolve_row(deep);
    assert_eq!(cached.and_then(|c| std::fs::read_to_string(c).ok()).as_deref(), Some("int x;\n"));
    // Other rows: nothing, even selected
    set_text(buffer(), "kept");
    assert!(select(find(arc, "docs")));
    SELECTIONS.set(0);
    assert!(resolve_row(find(arc, "docs")).is_none());
    wait_ms(300);
    assert_eq!(SELECTIONS.get(), 0);
    assert_eq!(text(buffer()), "kept");
    assert!(resolve_row(arc).is_none());
    // The archive spoiled: the error in the buffer when selected
    let p = at("r.zip");
    std::fs::write(&p, "spoiled").unwrap();
    let topmd = find(arc, "top.md");
    assert!(select(topmd));
    SELECTIONS.set(0);
    assert!(resolve_row(topmd).is_none());
    wait_for(|| buffer_starts("top.md\n\nCannot show this entry: "));
    assert_eq!(SELECTIONS.get(), 0);
    assert!(text(buffer()).starts_with("top.md\n\nCannot show this entry: "));
    // Failed, so no longer in flight: tried (and failing) again
    make_main("r.zip");
    // SAFETY: a live row
    let ghost_path = format!("{}!/ghost.txt", s(unsafe { (*arc).path }));
    let ghost = append(arc, "arc_file", "ghost.txt", "ghost.txt", &ghost_path, false);
    assert!(select(ghost));
    for _ in 0..2 {
        set_text(buffer(), "kept");
        assert!(resolve_row(ghost).is_none());
        wait_for(|| buffer_starts("ghost.txt\n\nCannot show this entry: "));
        assert!(text(buffer()).starts_with("ghost.txt\n\nCannot show this entry: "));
    }
    std::fs::write(&p, "spoiled").unwrap();
    // Not selected, no buffer: nothing shown
    set_text(buffer(), "kept");
    assert!(resolve_row(find(arc, "x")).is_none());
    wait_ms(300);
    assert_eq!(text(buffer()), "kept");
    // SAFETY: the suite's app; its buffer dropped (g_clear_object)
    unsafe {
        gobject::g_object_unref((*app()).buffer.ptr().cast());
        (*app()).buffer.clear();
    }
    let za = find(arc, "a");
    assert!(select(za));
    assert!(resolve_row(za).is_none());
    wait_ms(300);
    teardown();
}

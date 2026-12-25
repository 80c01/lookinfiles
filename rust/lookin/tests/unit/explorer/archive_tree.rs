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

use crate::support::raw_slots::SetPtr;
use gtk4::prelude::ObjectType as _;
use lookin::core::app_types::App;
use crate::support::display::no_display;
use crate::support::text::{set_text, text};
use crate::support::zip_builder::ZipBuilder;
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::explorer::archive_tree::*;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use lookin::explorer::tree_nav::tree_nav_tree;
use std::cell::Cell;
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

static ROOT: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    static APP: Cell<Option<App>> = const { Cell::new(None) };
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

fn app() -> App {
    APP.get().expect("the application")
}

fn tree() -> ExplorerTreeObj {
    tree_nav_tree(app()).expect("a tree")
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

fn busy(row: &RowObj) -> bool {
    archive_tree_is_listing(row)
}

fn wait_listed(row: &RowObj) {
    for _ in 0..500 {
        if !busy(&row) {
            break;
        }
        wait_ms(10);
    }
    assert!(!busy(&row));
    wait_ms(20);
}

fn at(name: &str) -> String {
    root().join(name).to_str().unwrap().to_string()
}

fn write_zip(name: &str, zb: ZipBuilder) {
    std::fs::write(at(name), zb.finish_vec()).unwrap();
}

fn setup() {
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave;
    // handlers of the signals' signatures
    unsafe {
        let app = crate::support::app::app_new();
        let tree = crate::support::app::new_tree(app);
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 400, 600);
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), tree.widget().as_ptr());
        g::gtk_window_set_child(win.cast(), scroll);
        g::gtk_window_present(win.cast());
        tree.connect_row_toggled(|_, row, open| {
            archive_tree_handle_row_toggled(app, row, open);
        });
        tree.connect_selection_changed(|_| SELECTIONS.set(SELECTIONS.get() + 1));
        APP.set(Some(app));
        WIN.set(win);
    }
    SELECTIONS.set(0);
}

fn teardown() {
    wait_ms(50);
    // SAFETY: the suite's window, tree and app
    unsafe {
        g::gtk_window_destroy(WIN.get().cast());
        gobject::g_object_unref((*app()).tree.ptr().cast());
        let app = app();
        if (*app).buffer.is_set() {
            gobject::g_object_unref((*app).buffer.ptr().cast());
        }
    }
    APP.set(None);
}

fn append(parent: &RowObj, ty: &'static str, name: &str, label: &str, path: &str, container: bool) -> RowObj {
    if container {
        parent.append_container(ty, name, label, path).expect("a container")
    } else {
        parent.append(ty, name, label, path).expect("a container")
    }
}

fn top() -> RowObj {
    tree().root()
}

/// As file_list makes it: a container "file" row, not loaded, "..."
fn add_archive(name: &str) -> RowObj {
    let row = append(&top(), "file", name, name, &at(name), true);
    row.set_loaded(false);
    append(&row, "-", "", "...", "", false);
    row
}

fn n_children(row: &RowObj) -> u32 {
    row.n_children()
}

fn child(row: &RowObj, i: u32) -> RowObj {
    row.child(i).expect("a child")
}

/// The rows under row: "type label [path after '!/'] *loaded ~glyph"
fn dump(out: &mut String, row: &RowObj, depth: usize) {
    for i in 0..n_children(row) {
        let c = child(&row, i);
        let (path, ty, label, glyph, loaded) = (c.path(), c.type_name(), c.label(), c.glyph(), c.loaded());
        out.push_str(&format!("{:w$}{} '{}'", "", ty, label, w = depth * 2));
        if let Some(bang) = path.find("!/") {
            out.push_str(&format!(" {}", &path[bang + 2..]));
        }
        if loaded && c.is("arc_dir") {
            out.push_str(" *");
        }
        if !glyph.is_empty() {
            out.push_str(&format!(" ~{glyph}"));
        }
        out.push('\n');
        dump(out, &c, depth + 1);
    }
}

fn rows(row: &RowObj) -> String {
    let mut out = String::new();
    dump(&mut out, &row, 0);
    out
}

fn assert_rows(row: &RowObj, want: &str) {
    assert_eq!(rows(&row), want);
}

fn find(row: &RowObj, name: &str) -> RowObj {
    row.find(&mut |c| c.name() == name).expect("a row of that name")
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

fn is_archive(row: &RowObj) -> bool {
    archive_tree_is_archive(row)
}

fn is_entry(row: &RowObj) -> bool {
    archive_tree_is_entry(row)
}

fn toggled(row: &RowObj, expanded: bool) -> bool {
    archive_tree_handle_row_toggled(app(), row, expanded)
}

fn expand(row: &RowObj, expanded: bool) {
    tree().set_expanded(&row, expanded);
}

fn select(row: &RowObj) -> bool {
    tree().select(&row)
}

fn loaded(row: &RowObj) -> bool {
    row.loaded()
}

fn kinds() {
    if no_display() {
        return;
    }
    setup();
    make_main("k.zip");
    let arc = add_archive("k.zip");
    let plain = append(&top(), "file", "plain.zip", "plain.zip", "/x/plain.zip", false);
    let dir = append(&top(), "dir", "d", "d", root().to_str().unwrap(), true);
    assert!(is_archive(&arc));
    assert!(!is_archive(&plain)); // no children
    assert!(!is_archive(&dir));
    assert!(!is_entry(&arc));
    assert!(!toggled(&plain, true));
    assert!(!toggled(&dir, true));
    expand(&arc, true);
    wait_listed(&arc);
    let docs = find(&arc, "docs");
    let readme = find(&arc, "readme.txt");
    {
        assert!(is_entry(&docs));
        assert!(is_entry(&readme));
        assert!(!is_archive(&readme));
    }
    // An archive folder: handled, nothing to list
    assert!(toggled(&docs, true));
    assert!(toggled(&docs, false));
    assert_eq!(n_children(&docs), 3);
    // An entry is no archive: not handled
    assert!(!toggled(&readme, true));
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
    assert!(toggled(&arc, true));
    assert_rows(&arc, "- '  (reading...)'\n");
    wait_listed(&arc);
    assert_rows(&arc, "- '  (reading...)'\n");
    assert!(!loaded(&arc));
    expand(&arc, true);
    wait_listed(&arc);
    assert_rows(&arc, MAIN_ROWS);
    assert!(loaded(&arc));
    assert!(tree().is_expanded(&arc));
    // Loaded: expanding again lists nothing
    assert!(toggled(&arc, true));
    assert!(!busy(&arc));
    // Collapsed: the entries dropped, read again next time
    expand(&arc, false);
    assert_rows(&arc, "- '...'\n");
    assert!(!loaded(&arc));
    let mut zb = ZipBuilder::new(false);
    zb.add("only.txt", "o\n", false);
    zb.add("e1/", "", false);
    zb.add("e2/sub/", "", false);
    write_zip("m.zip", zb);
    expand(&arc, true);
    wait_listed(&arc);
    assert_rows(&arc, "arc_dir 'e1' e1 * ~folder\n\
         \x20 - '  (empty)'\n\
         arc_dir 'e2' e2 * ~folder\n\
         \x20 arc_dir 'sub' e2/sub * ~folder\n\
         \x20   - '  (empty)'\n\
         arc_file 'only.txt' only.txt\n");
    // Collapsed while listing: kept as it is, then listed
    expand(&arc, false);
    expand(&arc, true);
    expand(&arc, false);
    assert!(busy(&arc));
    assert_rows(&arc, "- '  (reading...)'\n");
    expand(&arc, true);
    wait_listed(&arc);
    assert_eq!(n_children(&arc), 3);
    // Several rows at the start: one note left, the others removed
    expand(&arc, false);
    arc.remove_children();
    append(&arc, "x", "x", "x", "", false);
    append(&arc, "y", "y", "y", "", false);
    arc.set_loaded(false);
    toggled(&arc, true);
    assert_rows(&arc, "- '  (reading...)'\n");
    wait_listed(&arc);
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
    expand(&b, true);
    expand(&missing, true);
    expand(&none, true);
    expand(&many, true);
    wait_listed(&b);
    wait_listed(&missing);
    wait_listed(&none);
    wait_listed(&many);
    let label = rows(&b);
    assert!(label.starts_with("- '  (") && label.ends_with(")'\n"), "{label}");
    assert!(!label.contains("reading"));
    assert!(!loaded(&b)); // read again next time
    // Read again while expanded: its note reused (the selection kept)
    let note = child(&b, 0);
    assert!(select(&note));
    assert!(toggled(&b, true));
    assert!(tree().selected() == Some(note.clone()));
    assert_eq!(note.label(), "  (reading...)");
    wait_listed(&b);
    let want = format!("- '  (Error opening file {}/missing.zip: No such file or directory)'\n", root().display());
    assert_rows(&missing, &want);
    assert_rows(&none, "- '  (empty)'\n");
    assert!(loaded(&none));
    assert_eq!(n_children(&many), 20001);
    let last = child(&many, 20000);
    assert_eq!(last.label(), "  (more entries not shown)");
    assert_eq!(child(&many, 19999).name(), "f19999");
    // Removed while listing: nothing added
    let gone = add_archive("none.zip");
    expand(&gone, true);
    gone.remove();
    wait_listed(&gone);
    assert_rows(&gone, "- '  (reading...)'\n");
    teardown();
}

fn buffer() -> *mut g::GtkTextBuffer {
    (*app()).buffer.ptr().cast()
}

fn buffer_starts(prefix: &str) -> bool {
    text(buffer()).starts_with(prefix)
}

/// The path archive_tree_resolve() gives (None while in flight)
fn resolve_row(row: &RowObj) -> Option<String> {
    archive_tree_resolve(app(), row)
        .map(|p| String::from_utf8(p).unwrap())
}

/// Resolved once extracted (NULL while in flight)
fn resolved(row: &RowObj) -> bool {
    resolve_row(&row).is_some()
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
    expand(&arc, true);
    wait_listed(&arc);
    let readme = find(&arc, "readme.txt");
    let deep = find(&arc, "deep.c");
    expand(&find(&arc, "docs"), true);
    expand(&find(&arc, "zeta"), true);
    wait_ms(30);
    // Selected: extracted, the selection signalled again
    assert!(select(&readme));
    SELECTIONS.set(0);
    assert!(resolve_row(&readme).is_none());
    // In flight: NULL, not extracted twice; on a loaded machine the thread
    // may already be done, then the cached path
    let again = resolve_row(&readme);
    assert!(again.as_deref().is_none_or(|a| a.ends_with("/docs/readme.txt")));
    wait_for(|| SELECTIONS.get() == 1);
    wait_ms(50);
    assert_eq!(SELECTIONS.get(), 1);
    let cached = resolve_row(&readme).expect("cached");
    assert!(cached.ends_with("/docs/readme.txt"));
    assert_eq!(std::fs::read_to_string(&cached).ok().as_deref(), Some("hello archive\n"));
    // Not selected: extracted, no signal
    SELECTIONS.set(0);
    assert!(resolve_row(&deep).is_none());
    wait_for(|| resolved(&deep));
    assert_eq!(SELECTIONS.get(), 0);
    let cached = resolve_row(&deep);
    assert_eq!(cached.and_then(|c| std::fs::read_to_string(c).ok()).as_deref(), Some("int x;\n"));
    // Other rows: nothing, even selected
    set_text(buffer(), "kept");
    assert!(select(&find(&arc, "docs")));
    SELECTIONS.set(0);
    assert!(resolve_row(&find(&arc, "docs")).is_none());
    wait_ms(300);
    assert_eq!(SELECTIONS.get(), 0);
    assert_eq!(text(buffer()), "kept");
    assert!(resolve_row(&arc).is_none());
    // The archive spoiled: the error in the buffer when selected
    let p = at("r.zip");
    std::fs::write(&p, "spoiled").unwrap();
    let topmd = find(&arc, "top.md");
    assert!(select(&topmd));
    SELECTIONS.set(0);
    assert!(resolve_row(&topmd).is_none());
    wait_for(|| buffer_starts("top.md\n\nCannot show this entry: "));
    assert_eq!(SELECTIONS.get(), 0);
    assert!(text(buffer()).starts_with("top.md\n\nCannot show this entry: "));
    // Failed, so no longer in flight: tried (and failing) again
    make_main("r.zip");
    let ghost_path = format!("{}!/ghost.txt", arc.path());
    let ghost = append(&arc, "arc_file", "ghost.txt", "ghost.txt", &ghost_path, false);
    assert!(select(&ghost));
    for _ in 0..2 {
        set_text(buffer(), "kept");
        assert!(resolve_row(&ghost).is_none());
        wait_for(|| buffer_starts("ghost.txt\n\nCannot show this entry: "));
        assert!(text(buffer()).starts_with("ghost.txt\n\nCannot show this entry: "));
    }
    std::fs::write(&p, "spoiled").unwrap();
    // Not selected, no buffer: nothing shown
    set_text(buffer(), "kept");
    assert!(resolve_row(&find(&arc, "x")).is_none());
    wait_ms(300);
    assert_eq!(text(buffer()), "kept");
    // SAFETY: the suite's app; its buffer dropped (g_clear_object)
    unsafe {
        gobject::g_object_unref((*app()).buffer.ptr().cast());
        (*app()).buffer.clear();
    }
    let za = find(&arc, "a");
    assert!(select(&za));
    assert!(resolve_row(&za).is_none());
    wait_ms(300);
    teardown();
}

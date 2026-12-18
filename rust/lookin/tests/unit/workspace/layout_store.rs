//! layout_store: the saved layouts file and the terminal pane trees.

use crate::support::garray::{ptr_item, ptr_len};
use crate::support::saved_layout::{fields, set_str, Layout};
use crate::support::{borrowed, cstr, owned, skip, tmp_dir, Suite};
use glib::ffi::{g_key_file_free, g_key_file_has_key, g_key_file_new, g_key_file_set_integer, g_key_file_set_string, g_ptr_array_new_with_free_func,
                g_ptr_array_unref, GKeyFile};
use lookin::glib::GPtrArray;
use lookin::widgets::split_ratio::SIDE_MAX_SHARE;
use lookin::workspace::layout_store::*;
use lookin::workspace::tab_tree::{tab_tree_notebook_count, tab_tree_parse, tab_tree_terminal_count};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::path::Path;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "layout_store",
    display: false,
    cases: &[
        ("term_tree", term_tree),
        ("save_load", save_load),
        ("default", default),
        ("summary", summary),
        ("editor_splits", editor_splits),
        ("tagbars", tagbars),
        ("tool_tabs", tool_tabs),
        ("presets", presets),
        ("grid", grid),
        ("grid_size", grid_size),
        ("grid_locale", grid_locale),
    ],
    ..Suite::BASE
};

use lookin::workspace::layout_store::LAYOUT_TOOL_PREVIEW;

/// TermLayoutNode as C sees it (layout_store.rs)
#[repr(C)]
struct Term {
    is_terminal: c_int,
    tabs: c_uint,
    vertical: c_int,
    frac: f64,
    first: *mut Term,
    second: *mut Term,
}

/// AutoRules as C sees it (layout_store.rs)
#[repr(C)]
#[derive(Clone, Copy)]
struct Rules {
    show_terminal: c_int,
    show_preview: c_int,
    terminal_below: c_int,
    explorer_frac: f64,
    show_tagbar: c_int,
}

fn rules(show_terminal: c_int, show_preview: c_int, terminal_below: c_int, explorer_frac: f64, show_tagbar: c_int) -> Rules {
    Rules { show_terminal, show_preview, terminal_below, explorer_frac, show_tagbar }
}

fn parse(text: Option<&str>) -> *mut Term {
    let c = text.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { term_layout_parse(c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())).cast() }
}

fn count(t: *mut Term) -> u32 {
    // SAFETY: NULL or a tree of term_layout_parse()
    unsafe { term_layout_count(t.cast()) }
}

fn free_term(t: *mut Term) {
    // SAFETY: a tree of term_layout_parse()
    unsafe { term_layout_free(t.cast()) };
}

fn term_tree() {
    // SAFETY: the trees parsed, read while live, then freed
    unsafe {
        let t = parse(Some("H:0.5(T,V:0.4(T,T))"));
        assert!(!t.is_null());
        assert_eq!(count(t), 3);
        assert!((*t).vertical == 0);
        assert!((*(*t).second).vertical != 0);
        assert_eq!(owned(term_layout_to_string(t.cast())).as_deref(), Some("H:0.500(T,V:0.400(T,T))"));
        free_term(t);

        let t = parse(Some("T"));
        assert_eq!(count(t), 1);
        free_term(t);

        // "T<n>": a pane with n terminal tabs
        let t = parse(Some("V:0.5(T3,T)"));
        assert!(!t.is_null());
        assert_eq!((*(*t).first).tabs, 3);
        assert_eq!(count(t), 4);
        assert_eq!(owned(term_layout_to_string(t.cast())).as_deref(), Some("V:0.500(T3,T)"));
        free_term(t);
        assert!(parse(Some("T0")).is_null());
        assert!(parse(Some("T99")).is_null());

        // Fractions are clamped; invalid or empty text gives NULL
        let t = parse(Some("V:2(T,T)"));
        assert_eq!((*t).frac, 0.95);
        free_term(t);
        assert!(parse(Some("")).is_null());
        assert!(parse(None).is_null());
        assert!(parse(Some("H:0.5(T)")).is_null());
        assert!(parse(Some("H:0.5(T,T)x")).is_null());
        assert!(parse(Some("X")).is_null());
        assert_eq!(count(null_mut()), 0);
    }
}

unsafe extern "C" fn free_layout(p: *mut c_void) {
    // SAFETY: a SavedLayout of the array
    unsafe { saved_layout_free(p) };
}

fn layouts_new() -> *mut GPtrArray {
    // SAFETY: a new array owning its layouts
    unsafe { g_ptr_array_new_with_free_func(Some(free_layout)).cast() }
}

fn new(name: &str) -> *mut SavedLayout {
    let n = cstr(name);
    // SAFETY: a C string (copied)
    unsafe { saved_layout_new(n.as_ptr()) }
}

fn f<'a>(l: *mut SavedLayout) -> &'a mut Layout {
    // SAFETY: a live layout of the case
    unsafe { fields(l) }
}

fn put(layouts: *mut GPtrArray, l: *mut SavedLayout) {
    // SAFETY: an array of layouts; l handed over
    unsafe { layout_store_put(layouts, l) };
}

fn find(layouts: *mut GPtrArray, name: &str) -> *mut SavedLayout {
    let n = cstr(name);
    // SAFETY: an array of layouts, a C string
    unsafe { layout_store_find(layouts, n.as_ptr()) }
}

fn item(layouts: *mut GPtrArray, i: usize) -> *mut SavedLayout {
    // SAFETY: an array of layouts
    unsafe { ptr_item::<SavedLayout>(layouts.cast(), i) as *const SavedLayout as *mut SavedLayout }
}

fn s<'a>(p: *const c_char) -> Option<&'a str> {
    // SAFETY: NULL or a string of a live layout
    unsafe { borrowed(p) }
}

fn save(path: &Path, layouts: *mut GPtrArray, default: *const SavedLayout) -> bool {
    let p = cstr(path.to_str().unwrap());
    // SAFETY: a C string, an array of layouts, NULL or a layout
    unsafe { layout_store_save(p.as_ptr(), layouts, default, null_mut()) != 0 }
}

fn load(path: &str) -> *mut GPtrArray {
    let p = cstr(path);
    // SAFETY: a C string; the array handed over
    unsafe { layout_store_load(p.as_ptr()) }
}

fn summary_of(l: *mut SavedLayout) -> String {
    // SAFETY: a live layout; the text handed over
    unsafe { owned(saved_layout_summary(l)).unwrap() }
}

fn customized(l: *const SavedLayout) -> bool {
    // SAFETY: a live layout
    unsafe { layout_store_is_customized(l) != 0 }
}

fn save_load() {
    let dir = tmp_dir("layouts-XXXXXX");
    let path = dir.join("sub").join("layouts.ini");

    let layouts = layouts_new();
    let a = new("Coding [main] = 1");
    f(a).term_vis = 1;
    f(a).stacked = 1;
    f(a).main_frac = 0.2;
    // SAFETY: a string field of a live layout
    unsafe { set_str(&mut f(a).terminals, "H:0.300(T,T)") };
    put(layouts, a);
    let b = new("Reading");
    f(b).files_vis = 0;
    f(b).editor_dedicated = 1;
    put(layouts, b);
    assert!(save(&path, layouts, std::ptr::null())); // creates the directory

    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("ExplorerWidth=0.200\n"));
    // "Reading" keeps the explorer's default width: no share written
    assert!(!text[text.find("Reading").unwrap()..].contains("ExplorerWidth"));

    let loaded = load(path.to_str().unwrap());
    // SAFETY: arrays and layouts of the case, live until freed
    unsafe {
        assert_eq!(ptr_len(loaded.cast()), 2);
        let la = item(loaded, 0); // file order kept
        assert_eq!(s(f(la).name), Some("Coding [main] = 1"));
        assert!(f(la).term_vis != 0 && f(la).stacked != 0 && f(la).files_vis != 0);
        assert!((f(la).main_frac - 0.2).abs() <= 1e-9);
        assert_eq!(s(f(la).terminals), Some("H:0.300(T,T)"));
        let lb = find(loaded, "Reading");
        assert!(f(lb).files_vis == 0);
        assert!(f(lb).editor_dedicated != 0);
        assert_eq!(s(f(lb).terminals), Some(""));
        assert_eq!(f(lb).main_frac, 0.0);

        // Same name replaces in place; remove
        let c = saved_layout_copy(lb);
        f(c).preview_vis = 0;
        put(loaded, c);
        assert_eq!(ptr_len(loaded.cast()), 2);
        assert!(f(item(loaded, 1)).preview_vis == 0);
        assert!(layout_store_remove(loaded, c"Reading".as_ptr()) != 0);
        assert!(layout_store_remove(loaded, c"Reading".as_ptr()) == 0);
        assert_eq!(ptr_len(loaded.cast()), 1);

        // Missing file: empty list
        let none = load("/nonexistent/layouts.ini");
        assert_eq!(ptr_len(none.cast()), 0);

        g_ptr_array_unref(none.cast());
        g_ptr_array_unref(loaded.cast());
        g_ptr_array_unref(layouts.cast());
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(path.parent().unwrap()).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn default() {
    let dir = tmp_dir("layouts-XXXXXX");
    let path = dir.join("layouts.ini");
    let p = cstr(path.to_str().unwrap());
    let named = layouts_new();
    put(named, new("Work"));

    // SAFETY: the layouts and arrays of the case, live until freed
    unsafe {
        // No file: built-in default; a built-in default is not written
        let d = layout_store_load_default(p.as_ptr());
        assert!(!customized(d));
        assert!(save(&path, named, d));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("[Default]"));

        // Customized default: saved apart, not listed among the named layouts
        f(d).term_vis = 1;
        set_str(&mut f(d).terminals, "V:0.500(T,T)");
        assert!(customized(d));
        assert!(save(&path, named, d));
        let back = layout_store_load_default(p.as_ptr());
        assert!(f(back).term_vis != 0);
        assert_eq!(s(f(back).terminals), Some("V:0.500(T,T)"));
        let loaded = load(path.to_str().unwrap());
        assert_eq!(ptr_len(loaded.cast()), 1);
        assert_eq!(s(f(item(loaded, 0)).name), Some("Work"));

        g_ptr_array_unref(loaded.cast());
        saved_layout_free(back.cast());
        saved_layout_free(d.cast());
        g_ptr_array_unref(named.cast());
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn summary() {
    let l = new("x");
    assert_eq!(summary_of(l), "Explorer · Preview");
    f(l).term_vis = 1;
    // SAFETY: string fields of a live layout
    unsafe { set_str(&mut f(l).terminals, "V:0.500(T,T)") };
    assert_eq!(summary_of(l), "Explorer · Preview · Terminal (2 terminals, beside)");
    f(l).editor_dedicated = 1;
    assert_eq!(summary_of(l), "Explorer · Preview · Editor Panel · Terminal (2 terminals, beside)");
    // SAFETY: as above
    unsafe { set_str(&mut f(l).editor_splits, "H:0.500([0],[t,t])") };
    assert_eq!(summary_of(l), "Explorer · Preview · Editor Panel (2 panes, 2 terminals) · Terminal (2 terminals, beside)");
    // SAFETY: a layout of the case
    unsafe { saved_layout_free(l.cast()) };
}

fn kf_new() -> *mut GKeyFile {
    // SAFETY: a new key file
    unsafe { g_key_file_new() }
}

fn write(kf: *mut GKeyFile, group: &CStr, l: *mut SavedLayout) {
    // SAFETY: a live key file and layout, a C string
    unsafe { saved_layout_write(kf.cast(), group.as_ptr(), l, 1) };
}

fn read(kf: *mut GKeyFile, group: &CStr, name: &CStr) -> *mut SavedLayout {
    // SAFETY: as write()
    unsafe { saved_layout_read(kf.cast(), group.as_ptr(), name.as_ptr()) }
}

fn has_key(kf: *mut GKeyFile, group: &CStr, key: &CStr) -> bool {
    // SAFETY: a live key file, C strings
    unsafe { g_key_file_has_key(kf, group.as_ptr(), key.as_ptr(), null_mut()) != 0 }
}

fn free(l: *mut SavedLayout) {
    // SAFETY: a layout handed over
    unsafe { saved_layout_free(l.cast()) };
}

fn tool_tabs_add(text: *const c_char, key: &str, place: c_int) -> *mut c_char {
    let k = cstr(key);
    // SAFETY: NULL or a C string, a C string; the text handed over
    unsafe { layout_store_tool_tabs_add(text, k.as_ptr(), place) }
}

fn normalize(text: Option<&str>) -> Option<String> {
    let c = text.map(cstr);
    // SAFETY: NULL or a C string; the text handed over
    unsafe { owned(layout_store_tool_tabs_normalize(c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()))) }
}

/// The places of the tool tabs: built, looked up, validated, saved
fn tool_tabs() {
    // SAFETY: the texts g_malloc'd, freed once read; the layouts and key
    // file of the case
    unsafe {
        let t = tool_tabs_add(std::ptr::null(), "problems", 1);
        let u = tool_tabs_add(t, "references", LAYOUT_TOOL_PREVIEW);
        assert_eq!(s(u), Some("problems=e1;references=p"));
        glib::ffi::g_free(t.cast());
        let t = tool_tabs_add(u, "problems", 0); // replaced, moved last
        assert_eq!(s(t), Some("references=p;problems=e0"));
        let mut place: c_int = 99;
        assert!(layout_store_tool_tab_place(t, c"problems".as_ptr(), &mut place) != 0);
        assert_eq!(place, 0);
        assert!(layout_store_tool_tab_place(t, c"references".as_ptr(), &mut place) != 0);
        assert_eq!(place, LAYOUT_TOOL_PREVIEW);
        assert!(layout_store_tool_tab_place(t, c"latex".as_ptr(), &mut place) == 0);
        assert!(layout_store_tool_tab_place(std::ptr::null(), c"latex".as_ptr(), &mut place) == 0);
        glib::ffi::g_free(u.cast());
        let u = tool_tabs_add(t, "Bad Key", 0); // invalid: unchanged
        assert_eq!(s(u), s(t));
        glib::ffi::g_free(u.cast());

        assert_eq!(normalize(Some("a=p;;b=x;c=e999;D=p;e=e2;a=e3;f")).as_deref(), Some("e=e2;a=e3"));
        assert_eq!(normalize(None).as_deref(), Some(""));

        // Saved, read back, copied; none: no key
        let kf = kf_new();
        let l = new("Tools");
        assert!(!customized(l));
        write(kf, c"N", l);
        assert!(!has_key(kf, c"N", c"ToolTabs"));
        set_str(&mut f(l).tool_tabs, s(t).unwrap());
        assert!(customized(l));
        write(kf, c"G", l);
        let back = read(kf, c"G", c"Tools");
        assert_eq!(s(f(back).tool_tabs), s(t));
        let copy = saved_layout_copy(back);
        assert_eq!(s(f(copy).tool_tabs), s(t));
        free(copy);
        free(back);
        g_key_file_set_string(kf, c"G".as_ptr(), c"ToolTabs".as_ptr(), c"zz".as_ptr());
        let back = read(kf, c"G", c"Tools");
        assert_eq!(s(f(back).tool_tabs), Some(""));
        free(back);
        free(l);
        g_key_file_free(kf);
        glib::ffi::g_free(t.cast());
    }
}

/// The splits of the editor panel are saved, read back and validated
fn editor_splits() {
    let kf = kf_new();
    let l = new("Split");
    f(l).editor_dedicated = 1;
    // SAFETY: string fields of live layouts; the key file of the case
    unsafe {
        set_str(&mut f(l).editor_splits, "V:0.300([0,t],[0])");
        assert!(customized(l));
        write(kf, c"G", l);
        let back = read(kf, c"G", c"Split");
        assert_eq!(s(f(back).editor_splits), Some("V:0.300([0,t],[0])"));
        let copy = saved_layout_copy(back);
        assert_eq!(s(f(copy).editor_splits), Some("V:0.300([0,t],[0])"));
        free(copy);
        free(back);

        // Invalid or missing: no splits (and no key written for none)
        g_key_file_set_string(kf, c"G".as_ptr(), c"EditorSplits".as_ptr(), c"H:([0]".as_ptr());
        let back = read(kf, c"G", c"Split");
        assert_eq!(s(f(back).editor_splits), Some(""));
        free(back);
        set_str(&mut f(l).editor_splits, "");
        write(kf, c"H", l);
        assert!(!has_key(kf, c"H", c"EditorSplits"));

        // The editor panel's side: right by default, left when swapped
        let back = read(kf, c"H", c"Split");
        assert!(f(back).editor_left == 0);
        free(back);
        f(l).editor_left = 1;
        write(kf, c"H", l);
        let back = read(kf, c"H", c"Split");
        assert!(f(back).editor_left != 0);
        free(back);
        let left = new("Left");
        f(left).editor_left = 1;
        assert!(customized(left));
        free(left);

        free(l);
        g_key_file_free(kf);
    }
}

/// The tagbars are saved with the layout; older layouts keep the current ones
fn tagbars() {
    let kf = kf_new();
    let l = new("Tags");
    write(kf, c"Old", l);
    let back = read(kf, c"Old", c"Tags");
    assert!(f(back).tagbars == 0);
    assert!(!has_key(kf, c"Old", c"EditorTagbar"));
    free(back);

    f(l).tagbars = 1;
    assert!(!customized(l)); // both hidden: as built in
    f(l).editor_tagbar = 1;
    f(l).tagbar_width = 310;
    assert!(customized(l));
    assert_eq!(summary_of(l), "Explorer · Preview · Tagbar (editor)");
    write(kf, c"New", l);
    let back = read(kf, c"New", c"Tags");
    assert!(f(back).tagbars != 0);
    assert!(f(back).editor_tagbar != 0);
    assert!(f(back).preview_tagbar == 0);
    assert_eq!(f(back).tagbar_width, 310);
    // SAFETY: a live layout
    let copy = unsafe { saved_layout_copy(back) };
    assert_eq!(f(copy).tagbar_width, 310);
    free(copy);
    free(back);

    f(l).preview_tagbar = 1;
    assert_eq!(summary_of(l), "Explorer · Preview · Tagbar");

    // Default width: no key; a bad width falls back to the default
    f(l).tagbar_width = 0;
    write(kf, c"Wide", l);
    assert!(!has_key(kf, c"Wide", c"TagbarWidth"));
    // SAFETY: a live key file, C strings
    unsafe { g_key_file_set_integer(kf, c"Wide".as_ptr(), c"TagbarWidth".as_ptr(), -5) };
    let back = read(kf, c"Wide", c"Tags");
    assert_eq!(f(back).tagbar_width, 0);
    assert!(f(back).preview_tagbar != 0);
    free(back);

    free(l);
    // SAFETY: the key file of the case
    unsafe { g_key_file_free(kf) };
}

fn auto(current: *mut SavedLayout, files: u32, r: Option<&Rules>, w: c_int, h: c_int) -> *mut SavedLayout {
    // SAFETY: a live layout; NULL or rules of the C layout
    unsafe { layout_store_auto(current, files, r.map_or(std::ptr::null(), |r| (r as *const Rules).cast::<AutoRules>()), w, h) }
}

fn grid() {
    let panes = [1u32, 1, 2, 3, 4, 4, 4];
    for (files, want) in panes.iter().enumerate() {
        // SAFETY: the text and tree made, freed once read
        unsafe {
            let text = layout_store_grid_splits(files as u32, 0, 0);
            let tree = tab_tree_parse(cstr_bytes(text));
            assert!(tree.is_some());
            assert_eq!(tab_tree_notebook_count(tree.as_ref()), *want);
            assert_eq!(tab_tree_terminal_count(tree.as_ref()), 0);
            glib::ffi::g_free(text.cast());
        }
    }

    // Auto keeps the panels and puts the files in the editor panel
    let current = new("Current");
    f(current).term_vis = 1;
    // SAFETY: a string field of a live layout
    unsafe { set_str(&mut f(current).terminals, "H:0.500(T,T)") };
    let l = auto(current, 3, None, 0, 0);
    assert_eq!(s(f(l).name), Some("Auto"));
    assert!(f(l).editor_dedicated != 0 && f(l).term_vis != 0 && f(l).files_vis == f(current).files_vis);
    assert_eq!(s(f(l).terminals), Some("H:0.500(T,T)"));
    assert_eq!(s(f(l).editor_splits), Some("H:0.500([0],V:0.500([0],[0]))"));
    free(l);
    free(current);
}

fn expect_grid(files: u32, w: c_int, h: c_int, want: &str) {
    // SAFETY: the text and tree made, freed once read
    unsafe {
        let text = layout_store_grid_splits(files, w, h);
        assert_eq!(s(text), Some(want));
        assert!(tab_tree_parse(cstr_bytes(text)).is_some());
        glib::ffi::g_free(text.cast());
    }
}

/// The splits keep a dot under a locale with a decimal comma (French)
fn grid_locale() {
    // SAFETY: the suite runs on one thread; the old locale restored
    unsafe {
        let old = CStr::from_ptr(libc::setlocale(libc::LC_NUMERIC, std::ptr::null())).to_owned();
        if libc::setlocale(libc::LC_NUMERIC, c"fr_FR.UTF-8".as_ptr()).is_null()
            && libc::setlocale(libc::LC_NUMERIC, c"fr_FR.utf8".as_ptr()).is_null()
        {
            skip("no French locale");
            return;
        }
        let text = owned(layout_store_grid_splits(4, 2600, 300));
        libc::setlocale(libc::LC_NUMERIC, old.as_ptr());
        assert_eq!(text.as_deref(), Some("H:0.250([0],H:0.333([0],H:0.500([0],[0])))"));
    }
}

fn grid_size() {
    // wide: side by side; tall: one above the other
    expect_grid(2, 1400, 800, "H:0.500([0],[0])");
    expect_grid(2, 1000, 800, "V:0.500([0],[0])"); // no room for two editors side by side
    expect_grid(2, 800, 1000, "V:0.500([0],[0])");
    // too narrow for two side by side, too short for two stacked
    expect_grid(2, 1300, 200, "H:0.500([0],[0])");
    expect_grid(2, 400, 1000, "V:0.500([0],[0])");
    expect_grid(3, 400, 200, "[0]");
    // three
    expect_grid(3, 1400, 800, "H:0.500([0],V:0.500([0],[0]))");
    expect_grid(3, 1400, 1500, "V:0.500([0],H:0.500([0],[0]))");
    expect_grid(3, 2000, 300, "H:0.333([0],H:0.500([0],[0]))");
    expect_grid(3, 400, 900, "V:0.333([0],V:0.500([0],[0]))");
    expect_grid(3, 1300, 200, "H:0.500([0],[0])");
    // four and more
    expect_grid(6, 1400, 800, "H:0.500(V:0.500([0],[0]),V:0.500([0],[0]))");
    expect_grid(4, 2600, 300, "H:0.250([0],H:0.333([0],H:0.500([0],[0])))");
    expect_grid(5, 400, 1000, "V:0.250([0],V:0.333([0],V:0.500([0],[0])))");

    // the editor panel's share of the window
    let l = new("Area");
    {
        let lf = f(l);
        lf.files_vis = 1;
        lf.main_frac = 0.25;
        lf.preview_vis = 1;
        lf.editor_frac = 0.50;
        lf.term_vis = 1;
        lf.stacked = 1;
        lf.right_frac = 0.60;
    }
    let mut w: c_int = 0;
    let mut h: c_int = 0;
    // SAFETY: a live layout, out-pointers
    unsafe { layout_store_editor_area(l, 1600, 1000, &mut w, &mut h) };
    assert_eq!(w, 600);
    assert_eq!(h, 600);
    f(l).stacked = 0;
    // SAFETY: as above
    unsafe { layout_store_editor_area(l, 1600, 1000, &mut w, &mut h) };
    assert_eq!(w, 360);
    assert_eq!(h, 1000);

    // a narrow editor panel stacks its two files
    f(l).editor_dedicated = 1;
    let a = auto(l, 2, None, 1600, 1000);
    assert_eq!(s(f(a).editor_splits), Some("V:0.500([0],[0])"));
    free(a);
    f(l).term_vis = 0;
    let a = auto(l, 2, None, 4000, 1000);
    assert_eq!(s(f(a).editor_splits), Some("H:0.500([0],[0])"));
    assert_eq!(f(a).editor_frac, 0.50);
    free(a);

    // the preview narrows for two editors side by side (1800 px shared: 42%)
    let a = auto(l, 2, None, 2400, 1000);
    assert_eq!(s(f(a).editor_splits), Some("H:0.500([0],[0])"));
    assert_eq!(f(a).editor_frac, 0.42);
    free(a);
    // a full HD window with the explorer (1440 px shared: 27%)
    let a = auto(l, 2, None, 1920, 1000);
    assert_eq!(s(f(a).editor_splits), Some("H:0.500([0],[0])"));
    assert_eq!(f(a).editor_frac, 0.27);
    free(a);
    // not below a quarter (1200 px shared)
    let a = auto(l, 2, None, 1600, 1000);
    assert_eq!(s(f(a).editor_splits), Some("V:0.500([0],[0])"));
    assert_eq!(f(a).editor_frac, 0.50);
    free(a);
    // one file: the preview keeps its room
    let a = auto(l, 1, None, 2400, 1000);
    assert_eq!(f(a).editor_frac, 0.50);
    free(a);
    // a terminal on the right of a 4K window
    f(l).term_vis = 1;
    f(l).stacked = 0;
    f(l).right_frac = 0.70;
    let a = auto(l, 2, None, 3840, 1100);
    assert_eq!(s(f(a).editor_splits), Some("H:0.500([0],[0])"));
    assert_eq!(f(a).editor_frac, 0.45);
    free(a);
    f(l).term_vis = 0;

    // the rules for the terminal and the preview
    let mut r = rules(1, 0, -1, 0.0, -1);
    let a = auto(l, 2, Some(&r), 1600, 1000);
    assert!(f(a).term_vis != 0 && f(a).preview_vis == 0);
    assert_eq!(s(f(a).editor_splits), Some("V:0.500([0],[0])")); // the terminal takes room beside
    free(a);
    f(l).term_vis = 1;
    r = rules(0, -1, -1, 0.0, -1);
    let a = auto(l, 2, Some(&r), 4000, 1000);
    assert!(f(a).term_vis == 0 && f(a).preview_vis != 0);
    free(a);

    // the explorer fitted to its content, at most SPLIT_SIDE_MAX_SHARE
    r = rules(-1, -1, -1, 0.10, -1);
    let a = auto(l, 2, Some(&r), 1600, 1000);
    assert_eq!(f(a).main_frac, 0.10);
    free(a);
    r.explorer_frac = 0.60;
    let a = auto(l, 2, Some(&r), 1600, 1000);
    assert_eq!(f(a).main_frac, SIDE_MAX_SHARE);
    free(a);
    r.explorer_frac = 0.0;
    let a = auto(l, 2, Some(&r), 1600, 1000);
    assert_eq!(f(a).main_frac, f(l).main_frac);
    free(a);

    // the tagbar of the editor tabs shown or hidden, else as it is
    f(l).tagbars = 1;
    f(l).editor_tagbar = 1;
    f(l).preview_tagbar = 1;
    f(l).editor_tagbar_as_is = 1; // the current layout: each tab as it is
    r = rules(-1, -1, -1, 0.0, 0);
    let a = auto(l, 2, Some(&r), 1600, 1000);
    assert!(f(a).tagbars != 0 && f(a).editor_tagbar == 0 && f(a).preview_tagbar != 0);
    assert!(f(a).editor_tagbar_as_is == 0);
    free(a);
    r.show_tagbar = -1;
    let a = auto(l, 2, Some(&r), 1600, 1000);
    assert!(f(a).editor_tagbar != 0 && f(a).editor_tagbar_as_is != 0);
    free(a);
    f(l).editor_tagbar_as_is = 0;
    f(l).editor_tagbar = 0;
    r.show_tagbar = 1;
    let a = auto(l, 2, Some(&r), 1600, 1000);
    assert!(f(a).editor_tagbar != 0);
    free(a);

    // the terminal below leaves the whole width to the editor panel
    f(l).preview_vis = 0;
    r = rules(1, -1, 1, 0.0, -1);
    let a = auto(l, 2, Some(&r), 1800, 1000);
    assert!(f(a).term_vis != 0 && f(a).stacked != 0);
    assert_eq!(s(f(a).editor_splits), Some("H:0.500([0],[0])")); // 1350 x 600
    free(a);
    r.terminal_below = 0;
    let a = auto(l, 2, Some(&r), 1800, 1000);
    assert!(f(a).stacked == 0);
    assert_eq!(s(f(a).editor_splits), Some("V:0.500([0],[0])")); // 810 x 1000
    free(a);
    free(l);
}

fn presets() {
    // SAFETY: the arrays of the case, live until freed
    unsafe {
        let presets = layout_store_presets(null_mut());
        assert_eq!(ptr_len(presets.cast()), 3);
        let code = find(presets, "Code");
        assert!(!code.is_null());
        assert!(f(code).editor_dedicated != 0 && f(code).term_vis != 0 && f(code).stacked != 0);
        let term = find(presets, "Terminal");
        assert!(!term.is_null());
        let tree = term_layout_parse(f(term).terminals).cast::<Term>();
        assert_eq!(count(tree), 2);
        free_term(tree);
        let focus = find(presets, "Focus");
        assert!(!focus.is_null());
        assert!(f(focus).preview_vis != 0 && f(focus).files_vis == 0 && f(focus).term_vis == 0);
        for i in 0..ptr_len(presets.cast()) {
            let l = item(presets, i);
            assert!(customized(l));
            assert!(f(l).tagbars == 0); // presets keep the current tagbars
        }
        g_ptr_array_unref(presets.cast());

        // A saved layout of the same name replaces the preset
        let saved = layouts_new();
        put(saved, new("Code"));
        let presets = layout_store_presets(saved);
        assert_eq!(ptr_len(presets.cast()), 2);
        assert!(find(presets, "Code").is_null());
        g_ptr_array_unref(presets.cast());

        // Presets are never written to the file
        let dir = tmp_dir("layouts-XXXXXX");
        let path = dir.join("layouts.ini");
        let empty = layouts_new();
        assert!(save(&path, empty, std::ptr::null()));
        let loaded = load(path.to_str().unwrap());
        assert_eq!(ptr_len(loaded.cast()), 0);
        g_ptr_array_unref(loaded.cast());
        g_ptr_array_unref(empty.cast());
        g_ptr_array_unref(saved.cast());
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}

/// The bytes of a C string of the module (NULL: none)
///
/// # Safety
/// `p` NULL or a C string alive while the bytes are read.
unsafe fn cstr_bytes<'a>(p: *const std::ffi::c_char) -> &'a [u8] {
    lookin::glib::cstr(p).unwrap_or_default()
}

//! layout_store: the saved layouts file and the terminal pane trees.

use crate::support::{skip, tmp_dir, Suite};
use lookin::glib::KeyFile;
use lookin::widgets::split_ratio::SIDE_MAX_SHARE;
use lookin::workspace::layout_store::*;
use lookin::workspace::tab_tree::{tab_tree_notebook_count, tab_tree_parse, tab_tree_terminal_count};
use std::ffi::{c_int, CStr, CString};
use std::path::Path;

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

fn rules(show_terminal: c_int, show_preview: c_int, terminal_below: c_int, explorer_frac: f64, show_tagbar: c_int) -> AutoRules {
    AutoRules { show_terminal, show_preview, terminal_below, explorer_frac, show_tagbar }
}

fn parse(text: &str) -> Option<Box<TermLayoutNode>> {
    term_layout_parse(text.as_bytes())
}

fn count(t: &Option<Box<TermLayoutNode>>) -> u32 {
    term_layout_count(t.as_deref())
}

fn c(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn s(c: &CStr) -> &str {
    c.to_str().unwrap()
}

fn text(v: Vec<u8>) -> String {
    String::from_utf8(v).unwrap()
}

fn term_tree() {
    let t = parse("H:0.5(T,V:0.4(T,T))");
    assert!(t.is_some());
    assert_eq!(count(&t), 3);
    let n = t.as_deref().unwrap();
    assert!(!n.vertical);
    assert!(n.second.as_ref().unwrap().vertical);
    assert_eq!(text(term_layout_to_string(t.as_deref())), "H:0.500(T,V:0.400(T,T))");

    let t = parse("T");
    assert_eq!(count(&t), 1);

    // "T<n>": a pane with n terminal tabs
    let t = parse("V:0.5(T3,T)");
    assert!(t.is_some());
    assert_eq!(t.as_ref().unwrap().first.as_ref().unwrap().tabs, 3);
    assert_eq!(count(&t), 4);
    assert_eq!(text(term_layout_to_string(t.as_deref())), "V:0.500(T3,T)");
    assert!(parse("T0").is_none());
    assert!(parse("T99").is_none());

    // Fractions are clamped; invalid or empty text gives none
    let t = parse("V:2(T,T)");
    assert_eq!(t.unwrap().frac, 0.95);
    assert!(parse("").is_none());
    assert!(parse("H:0.5(T)").is_none());
    assert!(parse("H:0.5(T,T)x").is_none());
    assert!(parse("X").is_none());
    assert_eq!(count(&None), 0);
}

fn new(name: &str) -> SavedLayout {
    SavedLayout::new(name.as_bytes())
}

fn find<'a>(layouts: &'a [SavedLayout], name: &str) -> Option<&'a SavedLayout> {
    layout_store_find(layouts, name.as_bytes()).map(|i| &layouts[i])
}

fn save(path: &Path, layouts: &[SavedLayout], default: Option<&SavedLayout>) -> bool {
    layout_store_save(&c(path.to_str().unwrap()), layouts, default).is_ok()
}

fn load(path: &str) -> Vec<SavedLayout> {
    layout_store_load(&c(path))
}

fn summary_of(l: &SavedLayout) -> String {
    text(l.summary())
}

fn save_load() {
    let dir = tmp_dir("layouts-XXXXXX");
    let path = dir.join("sub").join("layouts.ini");

    let mut layouts = Vec::new();
    let mut a = new("Coding [main] = 1");
    a.term_vis = 1;
    a.stacked = 1;
    a.main_frac = 0.2;
    a.terminals = c("H:0.300(T,T)");
    layout_store_put(&mut layouts, a);
    let mut b = new("Reading");
    b.files_vis = 0;
    b.editor_dedicated = 1;
    layout_store_put(&mut layouts, b);
    assert!(save(&path, &layouts, None)); // creates the directory

    let content = std::fs::read_to_string(&path).unwrap();
    assert!(content.contains("ExplorerWidth=0.200\n"));
    // "Reading" keeps the explorer's default width: no share written
    assert!(!content[content.find("Reading").unwrap()..].contains("ExplorerWidth"));

    let mut loaded = load(path.to_str().unwrap());
    assert_eq!(loaded.len(), 2);
    let la = &loaded[0]; // file order kept
    assert_eq!(s(&la.name), "Coding [main] = 1");
    assert!(la.term_vis != 0 && la.stacked != 0 && la.files_vis != 0);
    assert!((la.main_frac - 0.2).abs() <= 1e-9);
    assert_eq!(s(&la.terminals), "H:0.300(T,T)");
    let lb = find(&loaded, "Reading").unwrap();
    assert!(lb.files_vis == 0);
    assert!(lb.editor_dedicated != 0);
    assert_eq!(s(&lb.terminals), "");
    assert_eq!(lb.main_frac, 0.0);

    // Same name replaces in place; remove
    let mut copy = lb.clone();
    copy.preview_vis = 0;
    layout_store_put(&mut loaded, copy);
    assert_eq!(loaded.len(), 2);
    assert!(loaded[1].preview_vis == 0);
    assert!(layout_store_remove(&mut loaded, b"Reading"));
    assert!(!layout_store_remove(&mut loaded, b"Reading"));
    assert_eq!(loaded.len(), 1);

    // Missing file: empty list
    assert!(load("/nonexistent/layouts.ini").is_empty());
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(path.parent().unwrap()).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn default() {
    let dir = tmp_dir("layouts-XXXXXX");
    let path = dir.join("layouts.ini");
    let p = c(path.to_str().unwrap());
    let mut named = Vec::new();
    layout_store_put(&mut named, new("Work"));

    // No file: built-in default; a built-in default is not written
    let mut d = layout_store_load_default(&p);
    assert!(!d.is_customized());
    assert!(save(&path, &named, Some(&d)));
    let content = std::fs::read_to_string(&path).unwrap();
    assert!(!content.contains("[Default]"));

    // Customized default: saved apart, not listed among the named layouts
    d.term_vis = 1;
    d.terminals = c("V:0.500(T,T)");
    assert!(d.is_customized());
    assert!(save(&path, &named, Some(&d)));
    let back = layout_store_load_default(&p);
    assert!(back.term_vis != 0);
    assert_eq!(s(&back.terminals), "V:0.500(T,T)");
    let loaded = load(path.to_str().unwrap());
    assert_eq!(loaded.len(), 1);
    assert_eq!(s(&loaded[0].name), "Work");
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn summary() {
    let mut l = new("x");
    assert_eq!(summary_of(&l), "Explorer · Preview");
    l.term_vis = 1;
    l.terminals = c("V:0.500(T,T)");
    assert_eq!(summary_of(&l), "Explorer · Preview · Terminal (2 terminals, beside)");
    l.editor_dedicated = 1;
    assert_eq!(summary_of(&l), "Explorer · Preview · Editor Panel · Terminal (2 terminals, beside)");
    l.editor_splits = c("H:0.500([0],[t,t])");
    assert_eq!(summary_of(&l), "Explorer · Preview · Editor Panel (2 panes, 2 terminals) · Terminal (2 terminals, beside)");
}

fn write(kf: &KeyFile, group: &CStr, l: &SavedLayout) {
    l.write(kf, group, true);
}

fn read(kf: &KeyFile, group: &CStr, name: &CStr) -> SavedLayout {
    SavedLayout::read(kf, group, name.to_bytes())
}

fn tool_tabs_add(text: &[u8], key: &str, place: c_int) -> Vec<u8> {
    layout_store_tool_tabs_add(text, key.as_bytes(), place)
}

fn normalize(text: &str) -> String {
    String::from_utf8(layout_store_tool_tabs_normalize(text.as_bytes())).unwrap()
}

/// The places of the tool tabs: built, looked up, validated, saved
fn tool_tabs() {
    let t = tool_tabs_add(b"", "problems", 1);
    let u = tool_tabs_add(&t, "references", LAYOUT_TOOL_PREVIEW);
    assert_eq!(u, b"problems=e1;references=p");
    let t = tool_tabs_add(&u, "problems", 0); // replaced, moved last
    assert_eq!(t, b"references=p;problems=e0");
    assert_eq!(layout_store_tool_tab_place(&t, b"problems"), Some(0));
    assert_eq!(layout_store_tool_tab_place(&t, b"references"), Some(LAYOUT_TOOL_PREVIEW));
    assert_eq!(layout_store_tool_tab_place(&t, b"latex"), None);
    assert_eq!(layout_store_tool_tab_place(b"", b"latex"), None);
    let u = tool_tabs_add(&t, "Bad Key", 0); // invalid: unchanged
    assert_eq!(u, t);

    assert_eq!(normalize("a=p;;b=x;c=e999;D=p;e=e2;a=e3;f"), "e=e2;a=e3");
    assert_eq!(normalize(""), "");

    // Saved, read back, copied; none: no key
    let kf = KeyFile::new();
    let mut l = new("Tools");
    assert!(!l.is_customized());
    write(&kf, c"N", &l);
    assert!(!kf.has_key(c"N", c"ToolTabs"));
    l.tool_tabs = CString::new(t.clone()).unwrap();
    assert!(l.is_customized());
    write(&kf, c"G", &l);
    let back = read(&kf, c"G", c"Tools");
    assert_eq!(back.tool_tabs.to_bytes(), &t[..]);
    let copy = back.clone();
    assert_eq!(copy.tool_tabs.to_bytes(), &t[..]);
    kf.set_string(c"G", c"ToolTabs", c"zz");
    let back = read(&kf, c"G", c"Tools");
    assert_eq!(s(&back.tool_tabs), "");
}

/// The splits of the editor panel are saved, read back and validated
fn editor_splits() {
    let kf = KeyFile::new();
    let mut l = new("Split");
    l.editor_dedicated = 1;
    l.editor_splits = c("V:0.300([0,t],[0])");
    assert!(l.is_customized());
    write(&kf, c"G", &l);
    let back = read(&kf, c"G", c"Split");
    assert_eq!(s(&back.editor_splits), "V:0.300([0,t],[0])");
    let copy = back.clone();
    assert_eq!(s(&copy.editor_splits), "V:0.300([0,t],[0])");

    // Invalid or missing: no splits (and no key written for none)
    kf.set_string(c"G", c"EditorSplits", c"H:([0]");
    let back = read(&kf, c"G", c"Split");
    assert_eq!(s(&back.editor_splits), "");
    l.editor_splits = c("");
    write(&kf, c"H", &l);
    assert!(!kf.has_key(c"H", c"EditorSplits"));

    // The editor panel's side: right by default, left when swapped
    let back = read(&kf, c"H", c"Split");
    assert!(back.editor_left == 0);
    l.editor_left = 1;
    write(&kf, c"H", &l);
    let back = read(&kf, c"H", c"Split");
    assert!(back.editor_left != 0);
    let mut left = new("Left");
    left.editor_left = 1;
    assert!(left.is_customized());
}

/// The tagbars are saved with the layout; older layouts keep the current ones
fn tagbars() {
    let kf = KeyFile::new();
    let mut l = new("Tags");
    write(&kf, c"Old", &l);
    let back = read(&kf, c"Old", c"Tags");
    assert!(back.tagbars == 0);
    assert!(!kf.has_key(c"Old", c"EditorTagbar"));

    l.tagbars = 1;
    assert!(!l.is_customized()); // both hidden: as built in
    l.editor_tagbar = 1;
    l.tagbar_width = 310;
    assert!(l.is_customized());
    assert_eq!(summary_of(&l), "Explorer · Preview · Tagbar (editor)");
    write(&kf, c"New", &l);
    let back = read(&kf, c"New", c"Tags");
    assert!(back.tagbars != 0);
    assert!(back.editor_tagbar != 0);
    assert!(back.preview_tagbar == 0);
    assert_eq!(back.tagbar_width, 310);
    let copy = back.clone();
    assert_eq!(copy.tagbar_width, 310);

    l.preview_tagbar = 1;
    assert_eq!(summary_of(&l), "Explorer · Preview · Tagbar");

    // Default width: no key; a bad width falls back to the default
    l.tagbar_width = 0;
    write(&kf, c"Wide", &l);
    assert!(!kf.has_key(c"Wide", c"TagbarWidth"));
    kf.set_integer(c"Wide", c"TagbarWidth", -5);
    let back = read(&kf, c"Wide", c"Tags");
    assert_eq!(back.tagbar_width, 0);
    assert!(back.preview_tagbar != 0);
}

fn auto(current: &SavedLayout, files: u32, r: Option<&AutoRules>, w: c_int, h: c_int) -> SavedLayout {
    layout_store_auto(current, files, r, w, h)
}

fn grid() {
    let panes = [1u32, 1, 2, 3, 4, 4, 4];
    for (files, want) in panes.iter().enumerate() {
        let text = layout_store_grid_splits(files as u32, 0, 0);
        let tree = tab_tree_parse(&text);
        assert!(tree.is_some());
        assert_eq!(tab_tree_notebook_count(tree.as_ref()), *want);
        assert_eq!(tab_tree_terminal_count(tree.as_ref()), 0);
    }

    // Auto keeps the panels and puts the files in the editor panel
    let mut current = new("Current");
    current.term_vis = 1;
    current.terminals = c("H:0.500(T,T)");
    let l = auto(&current, 3, None, 0, 0);
    assert_eq!(s(&l.name), "Auto");
    assert!(l.editor_dedicated != 0 && l.term_vis != 0 && l.files_vis == current.files_vis);
    assert_eq!(s(&l.terminals), "H:0.500(T,T)");
    assert_eq!(s(&l.editor_splits), "H:0.500([0],V:0.500([0],[0]))");
}

fn expect_grid(files: u32, w: c_int, h: c_int, want: &str) {
    let text = layout_store_grid_splits(files, w, h);
    assert_eq!(String::from_utf8_lossy(&text), want);
    assert!(tab_tree_parse(&text).is_some());
}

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
        let text = layout_store_grid_splits(4, 2600, 300);
        libc::setlocale(libc::LC_NUMERIC, old.as_ptr());
        assert_eq!(text, b"H:0.250([0],H:0.333([0],H:0.500([0],[0])))");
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
    let mut l = new("Area");
    {
        let lf = &mut l;
        lf.files_vis = 1;
        lf.main_frac = 0.25;
        lf.preview_vis = 1;
        lf.editor_frac = 0.50;
        lf.term_vis = 1;
        lf.stacked = 1;
        lf.right_frac = 0.60;
    }
    let (w, h) = l.editor_area(1600, 1000);
    assert_eq!(w, 600);
    assert_eq!(h, 600);
    l.stacked = 0;
    let (w, h) = l.editor_area(1600, 1000);
    assert_eq!(w, 360);
    assert_eq!(h, 1000);

    // a narrow editor panel stacks its two files
    l.editor_dedicated = 1;
    let a = auto(&l, 2, None, 1600, 1000);
    assert_eq!(s(&a.editor_splits), "V:0.500([0],[0])");
    l.term_vis = 0;
    let a = auto(&l, 2, None, 4000, 1000);
    assert_eq!(s(&a.editor_splits), "H:0.500([0],[0])");
    assert_eq!(a.editor_frac, 0.50);

    // the preview narrows for two editors side by side (1800 px shared: 42%)
    let a = auto(&l, 2, None, 2400, 1000);
    assert_eq!(s(&a.editor_splits), "H:0.500([0],[0])");
    assert_eq!(a.editor_frac, 0.42);
    // a full HD window with the explorer (1440 px shared: 27%)
    let a = auto(&l, 2, None, 1920, 1000);
    assert_eq!(s(&a.editor_splits), "H:0.500([0],[0])");
    assert_eq!(a.editor_frac, 0.27);
    // not below a quarter (1200 px shared)
    let a = auto(&l, 2, None, 1600, 1000);
    assert_eq!(s(&a.editor_splits), "V:0.500([0],[0])");
    assert_eq!(a.editor_frac, 0.50);
    // one file: the preview keeps its room
    let a = auto(&l, 1, None, 2400, 1000);
    assert_eq!(a.editor_frac, 0.50);
    // a terminal on the right of a 4K window
    l.term_vis = 1;
    l.stacked = 0;
    l.right_frac = 0.70;
    let a = auto(&l, 2, None, 3840, 1100);
    assert_eq!(s(&a.editor_splits), "H:0.500([0],[0])");
    assert_eq!(a.editor_frac, 0.45);
    l.term_vis = 0;

    // the rules for the terminal and the preview
    let mut r = rules(1, 0, -1, 0.0, -1);
    let a = auto(&l, 2, Some(&r), 1600, 1000);
    assert!(a.term_vis != 0 && a.preview_vis == 0);
    assert_eq!(s(&a.editor_splits), "V:0.500([0],[0])"); // the terminal takes room beside
    l.term_vis = 1;
    r = rules(0, -1, -1, 0.0, -1);
    let a = auto(&l, 2, Some(&r), 4000, 1000);
    assert!(a.term_vis == 0 && a.preview_vis != 0);

    // the explorer fitted to its content, at most SPLIT_SIDE_MAX_SHARE
    r = rules(-1, -1, -1, 0.10, -1);
    let a = auto(&l, 2, Some(&r), 1600, 1000);
    assert_eq!(a.main_frac, 0.10);
    r.explorer_frac = 0.60;
    let a = auto(&l, 2, Some(&r), 1600, 1000);
    assert_eq!(a.main_frac, SIDE_MAX_SHARE);
    r.explorer_frac = 0.0;
    let a = auto(&l, 2, Some(&r), 1600, 1000);
    assert_eq!(a.main_frac, l.main_frac);

    // the tagbar of the editor tabs shown or hidden, else as it is
    l.tagbars = 1;
    l.editor_tagbar = 1;
    l.preview_tagbar = 1;
    l.editor_tagbar_as_is = 1; // the current layout: each tab as it is
    r = rules(-1, -1, -1, 0.0, 0);
    let a = auto(&l, 2, Some(&r), 1600, 1000);
    assert!(a.tagbars != 0 && a.editor_tagbar == 0 && a.preview_tagbar != 0);
    assert!(a.editor_tagbar_as_is == 0);
    r.show_tagbar = -1;
    let a = auto(&l, 2, Some(&r), 1600, 1000);
    assert!(a.editor_tagbar != 0 && a.editor_tagbar_as_is != 0);
    l.editor_tagbar_as_is = 0;
    l.editor_tagbar = 0;
    r.show_tagbar = 1;
    let a = auto(&l, 2, Some(&r), 1600, 1000);
    assert!(a.editor_tagbar != 0);

    // the terminal below leaves the whole width to the editor panel
    l.preview_vis = 0;
    r = rules(1, -1, 1, 0.0, -1);
    let a = auto(&l, 2, Some(&r), 1800, 1000);
    assert!(a.term_vis != 0 && a.stacked != 0);
    assert_eq!(s(&a.editor_splits), "H:0.500([0],[0])"); // 1350 x 600
    r.terminal_below = 0;
    let a = auto(&l, 2, Some(&r), 1800, 1000);
    assert!(a.stacked == 0);
    assert_eq!(s(&a.editor_splits), "V:0.500([0],[0])"); // 810 x 1000
}

fn presets() {
    let presets = layout_store_presets(None);
    assert_eq!(presets.len(), 3);
    let code = find(&presets, "Code").unwrap();
    assert!(code.editor_dedicated != 0 && code.term_vis != 0 && code.stacked != 0);
    let term = find(&presets, "Terminal").unwrap();
    assert_eq!(term_layout_count(term_layout_parse(term.terminals.to_bytes()).as_deref()), 2);
    let focus = find(&presets, "Focus").unwrap();
    assert!(focus.preview_vis != 0 && focus.files_vis == 0 && focus.term_vis == 0);
    for l in &presets {
        assert!(l.is_customized());
        assert!(l.tagbars == 0); // presets keep the current tagbars
    }

    // A saved layout of the same name replaces the preset
    let mut saved = Vec::new();
    layout_store_put(&mut saved, new("Code"));
    let presets = layout_store_presets(Some(&saved));
    assert_eq!(presets.len(), 2);
    assert!(find(&presets, "Code").is_none());

    // Presets are never written to the file
    let dir = tmp_dir("layouts-XXXXXX");
    let path = dir.join("layouts.ini");
    assert!(save(&path, &[], None));
    assert!(load(path.to_str().unwrap()).is_empty());
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

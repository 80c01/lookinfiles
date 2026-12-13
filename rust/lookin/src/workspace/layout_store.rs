//! Saved workspace layouts (src/workspace/layout_store.h): the SavedLayout
//! records of layouts.ini and session.ini, the presets, the Auto layout and
//! its editor grid, the tool tab places and the terminal pane tree.

use crate::core::app_paths::app_config_dir;
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstr, cstring, GPtrArray, Gboolean};
use crate::workspace::tab_tree::{tab_tree_free, tab_tree_notebook_count, tab_tree_parse, tab_tree_terminal_count, tab_tree_to_string};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

const GRID_MIN_W: c_int = 520; // LAYOUT_GRID_MIN_W
const GRID_MIN_H: c_int = 240; // LAYOUT_GRID_MIN_H
const PREVIEW_MIN_FRAC: f64 = 0.25; // LAYOUT_PREVIEW_MIN_FRAC
const TOOL_PREVIEW: c_int = -1; // LAYOUT_TOOL_PREVIEW
const TOOL_MAX_PANE: u64 = 63; // LAYOUT_TOOL_MAX_PANE
const TERM_MAX_TABS: u64 = 32; // TERM_LAYOUT_MAX_TABS
const SIDE_DEFAULT_SHARE: f64 = 0.25; // SPLIT_SIDE_DEFAULT_SHARE (split_ratio.h)
const SIDE_MAX_SHARE: f64 = 0.40; // SPLIT_SIDE_MAX_SHARE
const TAGBAR_MAX_WIDTH: c_int = 4000;
const DEFAULT_GROUP: &CStr = c"Default";

/// SavedLayout (layout_store.h)
#[repr(C)]
pub struct SavedLayout {
    pub(crate) name: *mut c_char,
    pub(crate) files_vis: Gboolean,
    pub(crate) preview_vis: Gboolean,
    pub(crate) term_vis: Gboolean,
    pub(crate) editor_dedicated: Gboolean,
    pub(crate) editor_left: Gboolean,
    pub(crate) stacked: Gboolean,
    pub(crate) main_frac: f64,
    pub(crate) right_frac: f64,
    pub(crate) editor_frac: f64,
    pub(crate) terminals: *mut c_char,
    pub(crate) editor_splits: *mut c_char,
    pub(crate) tool_tabs: *mut c_char,
    pub(crate) tagbars: Gboolean,
    pub(crate) editor_tagbar: Gboolean,
    pub(crate) preview_tagbar: Gboolean,
    pub(crate) tagbar_width: c_int,
    pub(crate) editor_tagbar_as_is: Gboolean,
}

/// AutoRules (layout_store.h)
#[repr(C)]
pub struct AutoRules {
    pub(crate) show_terminal: c_int,
    pub(crate) show_preview: c_int,
    pub(crate) terminal_below: c_int,
    pub(crate) explorer_frac: f64,
    pub(crate) show_tagbar: c_int,
}

/// TermLayoutNode (layout_store.h)
#[repr(C)]
pub struct TermLayoutNode {
    pub(crate) is_terminal: Gboolean,
    pub(crate) tabs: c_uint,
    pub(crate) vertical: Gboolean,
    pub(crate) frac: f64,
    pub(crate) first: *mut TermLayoutNode,
    pub(crate) second: *mut TermLayoutNode,
}

extern "C" {
    fn g_key_file_new() -> *mut c_void;
    fn g_key_file_free(kf: *mut c_void);
    fn g_key_file_load_from_file(kf: *mut c_void, file: *const c_char, flags: c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_get_groups(kf: *mut c_void, length: *mut usize) -> *mut *mut c_char;
    fn g_key_file_has_group(kf: *mut c_void, group: *const c_char) -> Gboolean;
    fn g_key_file_has_key(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_get_string(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> *mut c_char;
    fn g_key_file_get_boolean(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_get_integer(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> c_int;
    fn g_key_file_get_double(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> f64;
    fn g_key_file_set_string(kf: *mut c_void, group: *const c_char, key: *const c_char, string: *const c_char);
    fn g_key_file_set_value(kf: *mut c_void, group: *const c_char, key: *const c_char, value: *const c_char);
    fn g_key_file_set_boolean(kf: *mut c_void, group: *const c_char, key: *const c_char, value: Gboolean);
    fn g_key_file_set_integer(kf: *mut c_void, group: *const c_char, key: *const c_char, value: c_int);
    fn g_key_file_save_to_file(kf: *mut c_void, filename: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_error_free(error: *mut c_void);
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_path_get_dirname(file_name: *const c_char) -> *mut c_char;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
    fn g_ptr_array_remove(array: *mut GPtrArray, data: *mut c_void) -> Gboolean;
}

/// CLAMP() as the C macro compares (NaN stays NaN)
fn clamp(x: f64, low: f64, high: f64) -> f64 {
    if x > high {
        high
    } else if x < low {
        low
    } else {
        x
    }
}

unsafe fn new_layout(name: &[u8]) -> *mut SavedLayout {
    let l = glib::g_malloc0(std::mem::size_of::<SavedLayout>()).cast::<SavedLayout>();
    let r = &mut *l;
    r.name = glib::strdup(name);
    r.files_vis = 1;
    r.preview_vis = 1;
    r.main_frac = 0.0; // the explorer's default width
    r.right_frac = 0.70;
    r.editor_frac = 0.50;
    r.terminals = glib::strdup(b"");
    r.editor_splits = glib::strdup(b"");
    r.tool_tabs = glib::strdup(b"");
    l
}

/// # Safety
/// `name` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn saved_layout_new(name: *const c_char) -> *mut SavedLayout {
    new_layout(cstr(name).unwrap_or_default())
}

unsafe fn dup(s: *const c_char) -> *mut c_char {
    if s.is_null() {
        null_mut()
    } else {
        glib::g_strdup(s)
    }
}

/// # Safety
/// `layout` is a SavedLayout.
#[no_mangle]
pub unsafe extern "C" fn saved_layout_copy(layout: *const SavedLayout) -> *mut SavedLayout {
    let l = glib::g_malloc(std::mem::size_of::<SavedLayout>()).cast::<SavedLayout>();
    std::ptr::copy_nonoverlapping(layout, l, 1);
    let (r, src) = (&mut *l, &*layout);
    r.name = dup(src.name);
    r.terminals = dup(src.terminals);
    r.editor_splits = dup(src.editor_splits);
    r.tool_tabs = dup(src.tool_tabs);
    l
}

/// # Safety
/// `layout` is NULL or a SavedLayout.
#[no_mangle]
pub unsafe extern "C" fn saved_layout_free(layout: *mut c_void) {
    let l = layout.cast::<SavedLayout>();
    if l.is_null() {
        return;
    }
    for p in [(*l).name, (*l).terminals, (*l).editor_splits, (*l).tool_tabs] {
        glib::g_free(p.cast());
    }
    glib::g_free(layout);
}

/// g_strdup_printf() of a translated format taking strings
fn printf_ss(format: &CStr, a: &[u8], b: Option<&[u8]>) -> Vec<u8> {
    let a = cstring(a);
    let b = b.map(cstring);
    // SAFETY: a format taking one or two strings, given that many
    unsafe {
        let p = match &b {
            Some(b) => glib::g_strdup_printf(format.as_ptr(), a.as_ptr(), b.as_ptr()),
            None => glib::g_strdup_printf(format.as_ptr(), a.as_ptr()),
        };
        glib::take(p).unwrap_or_default()
    }
}

/// # Safety
/// `layout` is a SavedLayout.
#[no_mangle]
pub unsafe extern "C" fn saved_layout_summary(layout: *const SavedLayout) -> *mut c_char {
    let l = &*layout;
    let mut parts: Vec<Vec<u8>> = Vec::new();
    if l.files_vis != 0 {
        parts.push(tr("Explorer").into_bytes());
    }
    if l.preview_vis != 0 {
        parts.push(tr("Preview").into_bytes());
    }
    if l.editor_dedicated != 0 {
        let tree = tab_tree_parse(l.editor_splits);
        let panes = tab_tree_notebook_count(tree);
        let terms = tab_tree_terminal_count(tree);
        tab_tree_free(tree);
        let pane_text = (panes > 1).then(|| glib::printf_u(&ntr("%u pane", "%u panes", panes as u64), &[panes]));
        let term_text = (terms > 0).then(|| glib::printf_u(&ntr("%u terminal", "%u terminals", terms as u64), &[terms]));
        parts.push(match (pane_text, term_text) {
            // TRANSLATORS: e.g. "Editor Panel (2 panes, 1 terminal)"
            (Some(p), Some(t)) => printf_ss(&tr("Editor Panel (%1$s, %2$s)"), &p, Some(&t)),
            (Some(one), None) | (None, Some(one)) => printf_ss(&tr("Editor Panel (%s)"), &one, None),
            (None, None) => tr("Editor Panel").into_bytes(),
        });
    }
    if l.term_vis != 0 {
        let tree = term_layout_parse(l.terminals);
        let n = term_layout_count(tree).max(1);
        term_layout_free(tree);
        parts.push(if n > 1 {
            let format = if l.stacked != 0 {
                ntr("Terminal (%u terminal, below)", "Terminal (%u terminals, below)", n as u64)
            } else {
                ntr("Terminal (%u terminal, beside)", "Terminal (%u terminals, beside)", n as u64)
            };
            glib::printf_u(&format, &[n])
        } else if l.stacked != 0 {
            tr("Terminal (below)").into_bytes()
        } else {
            tr("Terminal (beside)").into_bytes()
        });
    }
    if parts.is_empty() {
        parts.push(tr("No panels").into_bytes());
    }
    if l.tagbars != 0 && (l.editor_tagbar != 0 || l.preview_tagbar != 0) {
        parts.push(
            if l.preview_tagbar == 0 {
                tr("Tagbar (editor)")
            } else if l.editor_tagbar == 0 {
                tr("Tagbar (preview)")
            } else {
                tr("Tagbar")
            }
            .into_bytes(),
        );
    }
    glib::strdup(&parts.join(" · ".as_bytes()))
}

unsafe fn config_file(name: &CStr) -> *mut c_char {
    let dir = app_config_dir();
    let path = g_build_filename(dir, name.as_ptr(), null::<c_char>());
    glib::g_free(dir.cast());
    path
}

#[no_mangle]
pub extern "C" fn layout_store_default_path() -> *mut c_char {
    // SAFETY: C strings
    unsafe { config_file(c"layouts.ini") }
}

unsafe fn read_frac(kf: *mut c_void, group: *const c_char, key: &CStr, fallback: f64) -> f64 {
    let mut err: *mut c_void = null_mut();
    let v = g_key_file_get_double(kf, group, key.as_ptr(), &mut err);
    if !err.is_null() {
        g_error_free(err);
        return fallback;
    }
    clamp(v, 0.05, 0.95)
}

unsafe fn read_bool(kf: *mut c_void, group: *const c_char, key: &CStr, fallback: bool) -> Gboolean {
    let mut err: *mut c_void = null_mut();
    let v = g_key_file_get_boolean(kf, group, key.as_ptr(), &mut err);
    if !err.is_null() {
        g_error_free(err);
        return fallback as Gboolean;
    }
    v
}

unsafe fn get_string(kf: *mut c_void, group: *const c_char, key: &CStr) -> *mut c_char {
    g_key_file_get_string(kf, group, key.as_ptr(), null_mut())
}

/// # Safety
/// `kf` is a GKeyFile; `group` a C string; `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn saved_layout_read(kf: *mut c_void, group: *const c_char, name: *const c_char) -> *mut SavedLayout {
    let lp = saved_layout_new(name);
    let l = &mut *lp;
    l.files_vis = read_bool(kf, group, c"Explorer", true);
    l.preview_vis = read_bool(kf, group, c"Preview", true);
    l.term_vis = read_bool(kf, group, c"Terminal", false);
    l.editor_dedicated = read_bool(kf, group, c"EditorPanel", false);
    l.editor_left = read_bool(kf, group, c"EditorLeft", false);
    l.stacked = read_bool(kf, group, c"TerminalBelow", false);
    l.main_frac = read_frac(kf, group, c"ExplorerWidth", l.main_frac);
    l.right_frac = read_frac(kf, group, c"PreviewShare", l.right_frac);
    l.editor_frac = read_frac(kf, group, c"EditorShare", l.editor_frac);
    let terms = get_string(kf, group, c"TerminalPanes");
    let tree = term_layout_parse(terms);
    glib::g_free(l.terminals.cast());
    l.terminals = if tree.is_null() { glib::strdup(b"") } else { term_layout_to_string(tree) };
    term_layout_free(tree);
    glib::g_free(terms.cast());
    let splits = get_string(kf, group, c"EditorSplits");
    let editor = tab_tree_parse(splits);
    glib::g_free(l.editor_splits.cast());
    l.editor_splits = if editor.is_null() { glib::strdup(b"") } else { tab_tree_to_string(editor) };
    tab_tree_free(editor);
    glib::g_free(splits.cast());
    let tools = get_string(kf, group, c"ToolTabs");
    glib::g_free(l.tool_tabs.cast());
    l.tool_tabs = layout_store_tool_tabs_normalize(tools);
    glib::g_free(tools.cast());
    l.tagbars = (g_key_file_has_key(kf, group, c"EditorTagbar".as_ptr(), null_mut()) != 0 || g_key_file_has_key(kf, group, c"PreviewTagbar".as_ptr(), null_mut()) != 0) as Gboolean;
    l.editor_tagbar = read_bool(kf, group, c"EditorTagbar", false);
    l.preview_tagbar = read_bool(kf, group, c"PreviewTagbar", false);
    let width = g_key_file_get_integer(kf, group, c"TagbarWidth".as_ptr(), null_mut()); // 0 if missing
    l.tagbar_width = width.clamp(0, TAGBAR_MAX_WIDTH);
    lp
}

unsafe fn open_store(path: *const c_char) -> *mut c_void {
    let kf = g_key_file_new();
    if path.is_null() || g_key_file_load_from_file(kf, path, 0, null_mut()) == 0 {
        g_key_file_free(kf);
        return null_mut();
    }
    kf
}

unsafe fn layouts_of<'a>(layouts: *mut GPtrArray) -> &'a [*mut SavedLayout] {
    glib::ptr_array_items::<SavedLayout>(layouts)
}

/// # Safety
/// `layouts` is an array of SavedLayouts; `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn layout_store_find(layouts: *mut GPtrArray, name: *const c_char) -> *mut SavedLayout {
    let name = cstr(name);
    layouts_of(layouts).iter().copied().find(|&l| cstr((*l).name) == name).unwrap_or(null_mut())
}

/// # Safety
/// `path` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn layout_store_load(path: *const c_char) -> *mut GPtrArray {
    let layouts = glib::g_ptr_array_new_with_free_func(Some(saved_layout_free));
    let kf = open_store(path);
    if kf.is_null() {
        return layouts;
    }
    let groups = g_key_file_get_groups(kf, null_mut());
    let mut g = groups;
    while !(*g).is_null() {
        if cstr(*g) != Some(DEFAULT_GROUP.to_bytes()) {
            let name = get_string(kf, *g, c"Name");
            if cstr(name).is_some_and(|n| !n.is_empty()) && layout_store_find(layouts, name).is_null() {
                glib::g_ptr_array_add(layouts, saved_layout_read(kf, *g, name).cast());
            }
            glib::g_free(name.cast());
        }
        g = g.add(1);
    }
    glib::g_strfreev_notify(groups.cast());
    g_key_file_free(kf);
    layouts
}

#[no_mangle]
pub extern "C" fn layout_store_builtin_default() -> *mut SavedLayout {
    // SAFETY: a new layout
    unsafe { new_layout(b"Default") }
}

struct Preset {
    files_vis: bool,
    preview_vis: bool,
    term_vis: bool,
    editor_dedicated: bool,
    stacked: bool,
    main_frac: f64,
    right_frac: f64,
    editor_frac: f64,
    terminals: &'static [u8],
}

#[rustfmt::skip]
const PRESETS: [Preset; 3] = [
    Preset { files_vis: true, preview_vis: true, term_vis: true, editor_dedicated: true, stacked: true, main_frac: 0.18, right_frac: 0.70, editor_frac: 0.40, terminals: b"T" },
    Preset { files_vis: true, preview_vis: true, term_vis: true, editor_dedicated: false, stacked: false, main_frac: 0.22, right_frac: 0.40, editor_frac: 0.50, terminals: b"H:0.500(T,T)" },
    Preset { files_vis: false, preview_vis: true, term_vis: false, editor_dedicated: false, stacked: false, main_frac: 0.25, right_frac: 0.70, editor_frac: 0.50, terminals: b"" },
];

/// # Safety
/// `saved` is NULL or an array of SavedLayouts.
#[no_mangle]
pub unsafe extern "C" fn layout_store_presets(saved: *mut GPtrArray) -> *mut GPtrArray {
    let presets = glib::g_ptr_array_new_with_free_func(Some(saved_layout_free));
    // Names in the order of PRESETS
    let names = [tr("Code"), tr("Terminal"), tr("Focus")];
    for (p, name) in PRESETS.iter().zip(names) {
        if !saved.is_null() && !layout_store_find(saved, name.as_ptr()).is_null() {
            continue;
        }
        let lp = new_layout(name.as_bytes());
        let l = &mut *lp;
        l.files_vis = p.files_vis as Gboolean;
        l.preview_vis = p.preview_vis as Gboolean;
        l.term_vis = p.term_vis as Gboolean;
        l.editor_dedicated = p.editor_dedicated as Gboolean;
        l.stacked = p.stacked as Gboolean;
        l.main_frac = p.main_frac;
        l.right_frac = p.right_frac;
        l.editor_frac = p.editor_frac;
        glib::g_free(l.terminals.cast());
        l.terminals = glib::strdup(p.terminals);
        glib::g_ptr_array_add(presets, lp.cast());
    }
    presets
}

/// n panes in a row (H) or a column (V), sharing the room evenly
fn grid_line(n: u32, dir: u8) -> Vec<u8> {
    if n <= 1 {
        return b"[0]".to_vec();
    }
    let frac = glib::ascii_formatd(c"%.3f", 1.0 / n as f64); // a dot whatever the locale
    [&[dir, b':'][..], frac.as_bytes(), b"([0],", &grid_line(n - 1, dir), b")"].concat()
}

fn grid_splits(files: u32, mut width: c_int, mut height: c_int) -> Vec<u8> {
    if width <= 0 || height <= 0 {
        // size unknown: a wide panel
        width = 2 * GRID_MIN_W;
        height = 2 * GRID_MIN_H;
    }
    let cols = (width / GRID_MIN_W).max(1) as u32;
    let rows = (height / GRID_MIN_H).max(1) as u32;
    let n = files.max(1).min(4).min(cols.wrapping_mul(rows));
    let wide = width >= height;
    let square = cols >= 2 && rows >= 2; // room for two by two
    match n {
        1 => b"[0]".to_vec(),
        // side by side when wide, else one above the other
        2 => grid_line(2, if cols >= 2 && (wide || rows < 2) { b'H' } else { b'V' }),
        3 if square => {
            if wide {
                b"H:0.500([0],V:0.500([0],[0]))".to_vec() // one left, two stacked right
            } else {
                b"V:0.500([0],H:0.500([0],[0]))".to_vec() // one on top, two below
            }
        }
        3 => grid_line(3, if cols >= 3 { b'H' } else { b'V' }),
        _ if square => b"H:0.500(V:0.500([0],[0]),V:0.500([0],[0]))".to_vec(),
        _ => grid_line(4, if cols >= 4 { b'H' } else { b'V' }),
    }
}

#[no_mangle]
pub extern "C" fn layout_store_grid_splits(files: c_uint, width: c_int, height: c_int) -> *mut c_char {
    glib::strdup(&grid_splits(files, width, height))
}

fn editor_area(l: &SavedLayout, width: c_int, height: c_int) -> (c_int, c_int) {
    let mut w = width as f64;
    let mut h = height as f64;
    if l.files_vis != 0 {
        w *= 1.0 - if l.main_frac > 0.0 { l.main_frac } else { SIDE_DEFAULT_SHARE };
    }
    if l.term_vis != 0 {
        if l.stacked != 0 {
            h *= l.right_frac;
        } else {
            w *= l.right_frac;
        }
    }
    if l.preview_vis != 0 {
        w *= 1.0 - l.editor_frac;
    }
    (glib::c_int_of(w + 0.5), glib::c_int_of(h + 0.5))
}

/// # Safety
/// `l` is a SavedLayout; `editor_w` and `editor_h` writable.
#[no_mangle]
pub unsafe extern "C" fn layout_store_editor_area(l: *const SavedLayout, width: c_int, height: c_int, editor_w: *mut c_int, editor_h: *mut c_int) {
    (*editor_w, *editor_h) = editor_area(&*l, width, height);
}

/// # Safety
/// `current` is a SavedLayout; `rules` NULL or AutoRules.
#[no_mangle]
pub unsafe extern "C" fn layout_store_auto(current: *const SavedLayout, files: c_uint, rules: *const AutoRules, width: c_int, height: c_int) -> *mut SavedLayout {
    let lp = saved_layout_copy(current);
    let l = &mut *lp;
    glib::g_free(l.name.cast());
    l.name = glib::strdup(tr("Auto").as_bytes());
    if (*current).editor_dedicated == 0 {
        l.editor_frac = 0.40; // the editor panel opens beside the preview: give it the room
    }
    l.editor_dedicated = 1;
    if let Some(rules) = rules.as_ref() {
        if rules.show_terminal >= 0 {
            l.term_vis = (rules.show_terminal > 0) as Gboolean;
        }
        if rules.show_preview >= 0 {
            l.preview_vis = (rules.show_preview > 0) as Gboolean;
        }
        if rules.terminal_below >= 0 {
            l.stacked = (rules.terminal_below > 0) as Gboolean;
        }
        if rules.show_tagbar >= 0 {
            l.tagbars = 1; // the preview tagbar and the width stay as they are
            l.editor_tagbar = (rules.show_tagbar > 0) as Gboolean;
            l.editor_tagbar_as_is = 0;
        }
        if rules.explorer_frac > 0.0 {
            l.main_frac = if rules.explorer_frac < SIDE_MAX_SHARE { rules.explorer_frac } else { SIDE_MAX_SHARE };
        }
    }
    let (mut ew, mut eh) = (0, 0);
    if width > 0 && height > 0 {
        (ew, eh) = editor_area(l, width, height);
    }
    // two editors go side by side in a panel that wide and wider than tall
    let side_by_side = (2 * GRID_MIN_W).max(eh);
    if files >= 2 && l.preview_vis != 0 && ew > 0 && ew < side_by_side {
        // the preview narrows (down to PREVIEW_MIN_FRAC) when that leaves
        // room for two editors side by side
        l.preview_vis = 0;
        let (shared, h) = editor_area(l, width, height);
        eh = h;
        l.preview_vis = 1;
        let frac = ((1.0 - side_by_side as f64 / shared as f64) * 100.0).floor() / 100.0;
        if frac >= PREVIEW_MIN_FRAC && frac < l.editor_frac {
            l.editor_frac = frac;
            (ew, eh) = editor_area(l, width, height);
        }
    }
    glib::g_free(l.editor_splits.cast());
    l.editor_splits = glib::strdup(&grid_splits(files, ew, eh));
    lp
}

// ---- Tool tabs ----

fn tool_key_valid(key: &[u8]) -> bool {
    !key.is_empty() && key.len() <= 32 && key.iter().all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// "p" or "e<n>"; None when invalid
fn tool_place_parse(text: &[u8]) -> Option<c_int> {
    if text == b"p" {
        return Some(TOOL_PREVIEW);
    }
    if text.first() != Some(&b'e') || !text.get(1).is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    let (v, read) = glib::ascii_strtoull(&text[1..], 10);
    (read == text.len() - 1 && v <= TOOL_MAX_PANE).then_some(v as c_int)
}

/// Each valid entry of text, in order (a later entry of a key replaces the
/// earlier one)
fn tool_entries(text: &[u8]) -> Vec<(Vec<u8>, c_int)> {
    let mut entries: Vec<(Vec<u8>, c_int)> = Vec::new();
    for part in text.split(|&c| c == b';') {
        let Some(eq) = part.iter().position(|&c| c == b'=') else {
            continue;
        };
        let key = &part[..eq];
        let Some(place) = tool_place_parse(&part[eq + 1..]).filter(|_| tool_key_valid(key)) else {
            continue;
        };
        entries.retain(|e| e.0 != key);
        entries.push((key.to_vec(), place));
    }
    entries
}

fn tool_entries_text(entries: &[(Vec<u8>, c_int)]) -> Vec<u8> {
    let mut s = Vec::new();
    for (key, place) in entries {
        if !s.is_empty() {
            s.push(b';');
        }
        s.extend_from_slice(key);
        s.push(b'=');
        if *place == TOOL_PREVIEW {
            s.push(b'p');
        } else {
            s.extend_from_slice(format!("e{place}").as_bytes());
        }
    }
    s
}

/// # Safety
/// `text` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn layout_store_tool_tabs_normalize(text: *const c_char) -> *mut c_char {
    glib::strdup(&tool_entries_text(&tool_entries(cstr(text).unwrap_or_default())))
}

/// # Safety
/// `text` and `key` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn layout_store_tool_tabs_add(text: *const c_char, key: *const c_char, place: c_int) -> *mut c_char {
    let mut entries = tool_entries(cstr(text).unwrap_or_default());
    if let Some(key) = cstr(key).filter(|k| tool_key_valid(k)) {
        if place == TOOL_PREVIEW || (0..=TOOL_MAX_PANE as c_int).contains(&place) {
            entries.retain(|e| e.0 != key);
            entries.push((key.to_vec(), place));
        }
    }
    glib::strdup(&tool_entries_text(&entries))
}

/// # Safety
/// `text` and `key` are NULL or C strings; `place` NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn layout_store_tool_tab_place(text: *const c_char, key: *const c_char, place: *mut c_int) -> Gboolean {
    let Some(key) = cstr(key) else {
        return 0;
    };
    match tool_entries(cstr(text).unwrap_or_default()).into_iter().find(|e| e.0 == key) {
        Some((_, p)) => {
            if !place.is_null() {
                *place = p;
            }
            1
        }
        None => 0,
    }
}

/// # Safety
/// `l` is a SavedLayout.
#[no_mangle]
pub unsafe extern "C" fn layout_store_is_customized(l: *const SavedLayout) -> Gboolean {
    let l = &*l;
    let dp = layout_store_builtin_default();
    let d = &*dp;
    let differs = l.files_vis != d.files_vis
        || l.preview_vis != d.preview_vis
        || l.term_vis != d.term_vis
        || l.editor_dedicated != d.editor_dedicated
        || l.editor_left != d.editor_left
        || l.stacked != d.stacked
        || (l.main_frac - d.main_frac).abs() > 0.0005
        || (l.right_frac - d.right_frac).abs() > 0.0005
        || (l.editor_frac - d.editor_frac).abs() > 0.0005
        || cstr(l.terminals) != cstr(d.terminals)
        || cstr(l.editor_splits) != cstr(d.editor_splits)
        || cstr(l.tool_tabs).is_some_and(|t| !t.is_empty())
        || (l.tagbars != 0 && (l.editor_tagbar != 0 || l.preview_tagbar != 0));
    saved_layout_free(dp.cast());
    differs as Gboolean
}

/// # Safety
/// `path` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn layout_store_load_default(path: *const c_char) -> *mut SavedLayout {
    let kf = open_store(path);
    let l = if !kf.is_null() && g_key_file_has_group(kf, DEFAULT_GROUP.as_ptr()) != 0 { saved_layout_read(kf, DEFAULT_GROUP.as_ptr(), c"Default".as_ptr()) } else { layout_store_builtin_default() };
    if !kf.is_null() {
        g_key_file_free(kf);
    }
    l
}

/// Fractions with 3 decimals ("0.700", not "0.69999999999999996")
unsafe fn set_frac(kf: *mut c_void, group: *const c_char, key: &CStr, value: f64) {
    let text = cstring(glib::ascii_formatd(c"%.3f", value).as_bytes());
    g_key_file_set_value(kf, group, key.as_ptr(), text.as_ptr());
}

unsafe fn set_bool(kf: *mut c_void, group: *const c_char, key: &CStr, value: Gboolean) {
    g_key_file_set_boolean(kf, group, key.as_ptr(), value);
}

/// # Safety
/// `kf` is a GKeyFile; `group` a C string; `l` a SavedLayout.
#[no_mangle]
pub unsafe extern "C" fn saved_layout_write(kf: *mut c_void, group: *const c_char, l: *const SavedLayout, named: Gboolean) {
    let l = &*l;
    if named != 0 {
        g_key_file_set_string(kf, group, c"Name".as_ptr(), l.name);
    }
    set_bool(kf, group, c"Explorer", l.files_vis);
    set_bool(kf, group, c"Preview", l.preview_vis);
    set_bool(kf, group, c"Terminal", l.term_vis);
    set_bool(kf, group, c"EditorPanel", l.editor_dedicated);
    set_bool(kf, group, c"EditorLeft", l.editor_left);
    set_bool(kf, group, c"TerminalBelow", l.stacked);
    if l.main_frac > 0.0 {
        set_frac(kf, group, c"ExplorerWidth", l.main_frac);
    }
    set_frac(kf, group, c"PreviewShare", l.right_frac);
    set_frac(kf, group, c"EditorShare", l.editor_frac);
    g_key_file_set_string(kf, group, c"TerminalPanes".as_ptr(), l.terminals);
    if cstr(l.editor_splits).is_some_and(|s| !s.is_empty()) {
        g_key_file_set_string(kf, group, c"EditorSplits".as_ptr(), l.editor_splits);
    }
    if cstr(l.tool_tabs).is_some_and(|s| !s.is_empty()) {
        g_key_file_set_string(kf, group, c"ToolTabs".as_ptr(), l.tool_tabs);
    }
    if l.tagbars != 0 {
        set_bool(kf, group, c"EditorTagbar", l.editor_tagbar);
        set_bool(kf, group, c"PreviewTagbar", l.preview_tagbar);
        if l.tagbar_width > 0 {
            g_key_file_set_integer(kf, group, c"TagbarWidth".as_ptr(), l.tagbar_width);
        }
    }
}

/// # Safety
/// `path` is a C string; `layouts` an array of SavedLayouts;
/// `default_layout` NULL or a SavedLayout; `error` NULL or a GError
/// location.
#[no_mangle]
pub unsafe extern "C" fn layout_store_save(path: *const c_char, layouts: *mut GPtrArray, default_layout: *const SavedLayout, error: *mut *mut c_void) -> Gboolean {
    let kf = g_key_file_new();
    if !default_layout.is_null() && layout_store_is_customized(default_layout) != 0 {
        saved_layout_write(kf, DEFAULT_GROUP.as_ptr(), default_layout, 0);
    }
    for (i, &l) in layouts_of(layouts).iter().enumerate() {
        let group = cstring(format!("Layout {}", i + 1).as_bytes());
        saved_layout_write(kf, group.as_ptr(), l, 1);
    }
    let dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0o700);
    glib::g_free(dir.cast());
    let ok = g_key_file_save_to_file(kf, path, error);
    g_key_file_free(kf);
    ok
}

/// # Safety
/// `layouts` is an array of SavedLayouts; `layout` a SavedLayout it takes.
#[no_mangle]
pub unsafe extern "C" fn layout_store_put(layouts: *mut GPtrArray, layout: *mut SavedLayout) {
    for i in 0..(*layouts).len as usize {
        let slot = (*layouts).pdata.add(i);
        if cstr((*(*slot).cast::<SavedLayout>()).name) == cstr((*layout).name) {
            saved_layout_free(*slot);
            *slot = layout.cast();
            return;
        }
    }
    glib::g_ptr_array_add(layouts, layout.cast());
}

/// # Safety
/// `layouts` is an array of SavedLayouts; `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn layout_store_remove(layouts: *mut GPtrArray, name: *const c_char) -> Gboolean {
    let l = layout_store_find(layouts, name);
    (!l.is_null() && g_ptr_array_remove(layouts, l.cast()) != 0) as Gboolean
}

// ---- Terminal pane tree ----

unsafe fn node_new() -> *mut TermLayoutNode {
    glib::g_malloc0(std::mem::size_of::<TermLayoutNode>()).cast()
}

unsafe fn parse_node(t: &[u8], p: &mut usize, depth: c_int) -> *mut TermLayoutNode {
    if depth > 16 {
        return null_mut();
    }
    let at = |i: usize| t.get(i).copied().unwrap_or(0);
    if at(*p) == b'T' {
        *p += 1;
        let mut tabs = 1;
        if at(*p).is_ascii_digit() {
            let (v, read) = glib::ascii_strtoull(&t[*p..], 10);
            if !(1..=TERM_MAX_TABS).contains(&v) {
                return null_mut();
            }
            tabs = v as c_uint;
            *p += read;
        }
        let n = node_new();
        (*n).is_terminal = 1;
        (*n).tabs = tabs;
        return n;
    }
    if !matches!(at(*p), b'H' | b'V') || at(*p + 1) != b':' {
        return null_mut();
    }
    let vertical = at(*p) == b'V';
    *p += 2;
    let (frac, read) = glib::ascii_strtod(&t[*p..]);
    if read == 0 || at(*p + read) != b'(' {
        return null_mut();
    }
    *p += read + 1;
    let first = parse_node(t, p, depth + 1);
    if first.is_null() || at(*p) != b',' {
        term_layout_free(first);
        return null_mut();
    }
    *p += 1;
    let second = parse_node(t, p, depth + 1);
    if second.is_null() || at(*p) != b')' {
        term_layout_free(first);
        term_layout_free(second);
        return null_mut();
    }
    *p += 1;
    let n = node_new();
    (*n).vertical = vertical as Gboolean;
    (*n).frac = clamp(frac, 0.05, 0.95);
    (*n).first = first;
    (*n).second = second;
    n
}

/// # Safety
/// `text` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn term_layout_parse(text: *const c_char) -> *mut TermLayoutNode {
    let Some(t) = cstr(text).filter(|t| !t.is_empty()) else {
        return null_mut();
    };
    let mut p = 0;
    let n = parse_node(t, &mut p, 0);
    if !n.is_null() && p != t.len() {
        term_layout_free(n);
        return null_mut();
    }
    n
}

unsafe fn append_node(s: &mut Vec<u8>, n: &TermLayoutNode) {
    if n.is_terminal != 0 {
        s.push(b'T');
        if n.tabs > 1 {
            s.extend_from_slice(n.tabs.to_string().as_bytes());
        }
        return;
    }
    s.extend_from_slice(&[if n.vertical != 0 { b'V' } else { b'H' }, b':']);
    s.extend_from_slice(glib::ascii_formatd(c"%.3f", n.frac).as_bytes());
    s.push(b'(');
    append_node(s, &*n.first);
    s.push(b',');
    append_node(s, &*n.second);
    s.push(b')');
}

/// # Safety
/// `node` is NULL or a TermLayoutNode tree.
#[no_mangle]
pub unsafe extern "C" fn term_layout_to_string(node: *const TermLayoutNode) -> *mut c_char {
    let mut s = Vec::new();
    if let Some(n) = node.as_ref() {
        append_node(&mut s, n);
    }
    glib::strdup(&s)
}

/// # Safety
/// `node` is NULL or a TermLayoutNode tree.
#[no_mangle]
pub unsafe extern "C" fn term_layout_count(node: *const TermLayoutNode) -> c_uint {
    match node.as_ref() {
        None => 0,
        Some(n) if n.is_terminal != 0 => n.tabs.max(1),
        Some(n) => term_layout_count(n.first).wrapping_add(term_layout_count(n.second)),
    }
}

/// # Safety
/// `node` is NULL or a TermLayoutNode tree it owns.
#[no_mangle]
pub unsafe extern "C" fn term_layout_free(node: *mut TermLayoutNode) {
    if !node.is_null() {
        term_layout_free((*node).first);
        term_layout_free((*node).second);
        glib::g_free(node.cast());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids() {
        assert_eq!(grid_splits(1, 0, 0), b"[0]");
        assert_eq!(grid_splits(2, 0, 0), b"H:0.500([0],[0])");
        assert_eq!(grid_splits(3, 600, 1000), b"V:0.333([0],V:0.500([0],[0]))");
        assert_eq!(grid_splits(9, 2000, 600), b"H:0.500(V:0.500([0],[0]),V:0.500([0],[0]))");
    }

    #[test]
    fn tool_tabs() {
        let e = tool_entries(b"problems=e1;references=p;bad=x;Up=p;problems=e2;x=e64;y=e01");
        assert_eq!(tool_entries_text(&e), b"references=p;problems=e2;y=e1");
    }
}

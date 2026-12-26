//! Saved workspace layouts (workspace/layout_store.rs): the SavedLayout
//! records of layouts.ini and session.ini, the presets, the Auto layout and
//! its editor grid, the tool tab places and the terminal pane tree.

#![forbid(unsafe_code)]

use crate::core::app_paths::app_config_path;
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstring, Gboolean, KeyFile};
use crate::workspace::tab_tree::{
    tab_tree_notebook_count, tab_tree_parse, tab_tree_terminal_count, tab_tree_to_string,
};
use std::ffi::{c_int, c_uint, CStr, CString};

/// In editor_splits, the tab entry that marks a pane holding files
pub const LAYOUT_EDITOR_FILES: c_uint = 0;
pub const LAYOUT_TOOL_PREVIEW: c_int = -1;
pub const TERM_LAYOUT_MAX_TABS: c_int = 32;

const GRID_MIN_W: c_int = 520; // LAYOUT_GRID_MIN_W
const GRID_MIN_H: c_int = 240; // LAYOUT_GRID_MIN_H
const PREVIEW_MIN_FRAC: f64 = 0.25; // LAYOUT_PREVIEW_MIN_FRAC
const TOOL_PREVIEW: c_int = -1; // LAYOUT_TOOL_PREVIEW
const TOOL_MAX_PANE: u64 = 63; // LAYOUT_TOOL_MAX_PANE
const TERM_MAX_TABS: u64 = 32; // TERM_LAYOUT_MAX_TABS
const SIDE_DEFAULT_SHARE: f64 = 0.25; // SPLIT_SIDE_DEFAULT_SHARE (split_ratio.rs)
const SIDE_MAX_SHARE: f64 = 0.40; // SPLIT_SIDE_MAX_SHARE
const TAGBAR_MAX_WIDTH: c_int = 4000;
const DEFAULT_GROUP: &CStr = c"Default";

/// A layout: the panels shown, their shares, the terminal and editor panes
/// and the tool tabs
#[derive(Clone, Debug, PartialEq)]
pub struct SavedLayout {
    pub name: CString,
    pub files_vis: Gboolean,
    pub preview_vis: Gboolean,
    pub term_vis: Gboolean,
    pub editor_dedicated: Gboolean,
    pub editor_left: Gboolean,
    pub stacked: Gboolean,
    pub main_frac: f64,
    pub right_frac: f64,
    pub editor_frac: f64,
    pub terminals: CString,
    pub editor_splits: CString,
    pub tool_tabs: CString,
    pub tagbars: Gboolean,
    pub editor_tagbar: Gboolean,
    pub preview_tagbar: Gboolean,
    pub tagbar_width: c_int,
    pub editor_tagbar_as_is: Gboolean,
}

/// The rules of Preferences for the Auto layout (-1: as it is)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoRules {
    pub show_terminal: c_int,
    pub show_preview: c_int,
    pub terminal_below: c_int,
    pub explorer_frac: f64,
    pub show_tagbar: c_int,
}

/// A node of the terminal pane tree: a terminal pane (with its tabs) or a
/// split of two
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TermLayoutNode {
    pub is_terminal: bool,
    pub tabs: c_uint,
    pub vertical: bool,
    pub frac: f64,
    pub first: Option<Box<TermLayoutNode>>,
    pub second: Option<Box<TermLayoutNode>>,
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

impl SavedLayout {
    /// The default panels, named name
    pub fn new(name: &[u8]) -> Self {
        SavedLayout {
            name: cstring(name),
            files_vis: 1,
            preview_vis: 1,
            term_vis: 0,
            editor_dedicated: 0,
            editor_left: 0,
            stacked: 0,
            main_frac: 0.0, // the explorer's default width
            right_frac: 0.70,
            editor_frac: 0.50,
            terminals: CString::default(),
            editor_splits: CString::default(),
            tool_tabs: CString::default(),
            tagbars: 0,
            editor_tagbar: 0,
            preview_tagbar: 0,
            tagbar_width: 0,
            editor_tagbar_as_is: 0,
        }
    }

    /// What the layout shows, for a list: "Explorer · Preview · Terminal
    /// (beside)"
    pub fn summary(&self) -> Vec<u8> {
        let l = self;
        let mut parts: Vec<Vec<u8>> = Vec::new();
        if l.files_vis != 0 {
            parts.push(tr("Explorer").into_bytes());
        }
        if l.preview_vis != 0 {
            parts.push(tr("Preview").into_bytes());
        }
        if l.editor_dedicated != 0 {
            let tree = tab_tree_parse(l.editor_splits.to_bytes());
            let panes = tab_tree_notebook_count(tree.as_ref());
            let terms = tab_tree_terminal_count(tree.as_ref());
            let pane_text = (panes > 1).then(|| glib::printf_u(&ntr("%u pane", "%u panes", panes as u64), &[panes]));
            let term_text =
                (terms > 0).then(|| glib::printf_u(&ntr("%u terminal", "%u terminals", terms as u64), &[terms]));
            parts.push(match (pane_text, term_text) {
                // TRANSLATORS: e.g. "Editor Panel (2 panes, 1 terminal)"
                (Some(p), Some(t)) => glib::printf_strs(&tr("Editor Panel (%1$s, %2$s)"), &[&p, &t]),
                (Some(one), None) | (None, Some(one)) => glib::printf_strs(&tr("Editor Panel (%s)"), &[&one]),
                (None, None) => tr("Editor Panel").into_bytes(),
            });
        }
        if l.term_vis != 0 {
            let n = term_layout_count(term_layout_parse(l.terminals.to_bytes()).as_deref()).max(1);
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
        parts.join(" · ".as_bytes())
    }

    /// The layout of a group of a key file, named name
    pub fn read(kf: &KeyFile, group: &CStr, name: &[u8]) -> Self {
        let mut l = SavedLayout::new(name);
        l.files_vis = read_bool(kf, group, c"Explorer", true);
        l.preview_vis = read_bool(kf, group, c"Preview", true);
        l.term_vis = read_bool(kf, group, c"Terminal", false);
        l.editor_dedicated = read_bool(kf, group, c"EditorPanel", false);
        l.editor_left = read_bool(kf, group, c"EditorLeft", false);
        l.stacked = read_bool(kf, group, c"TerminalBelow", false);
        l.main_frac = read_frac(kf, group, c"ExplorerWidth", l.main_frac);
        l.right_frac = read_frac(kf, group, c"PreviewShare", l.right_frac);
        l.editor_frac = read_frac(kf, group, c"EditorShare", l.editor_frac);
        let terms = kf.string(group, c"TerminalPanes").unwrap_or_default();
        l.terminals = cstring(&term_layout_to_string(term_layout_parse(&terms).as_deref()));
        let splits = kf.string(group, c"EditorSplits").unwrap_or_default();
        l.editor_splits = cstring(&tab_tree_to_string(tab_tree_parse(glib::until_nul(&splits)).as_ref()));
        let tools = kf.string(group, c"ToolTabs").unwrap_or_default();
        l.tool_tabs = cstring(&layout_store_tool_tabs_normalize(&tools));
        l.tagbars = (kf.has_key(group, c"EditorTagbar") || kf.has_key(group, c"PreviewTagbar")) as Gboolean;
        l.editor_tagbar = read_bool(kf, group, c"EditorTagbar", false);
        l.preview_tagbar = read_bool(kf, group, c"PreviewTagbar", false);
        let width = kf.integer(group, c"TagbarWidth").unwrap_or(0); // 0 if missing
        l.tagbar_width = width.clamp(0, TAGBAR_MAX_WIDTH);
        l
    }

    /// Write the layout to a group of a key file (named: with its name)
    pub fn write(&self, kf: &KeyFile, group: &CStr, named: bool) {
        let l = self;
        if named {
            kf.set_string(group, c"Name", &l.name);
        }
        kf.set_boolean(group, c"Explorer", l.files_vis != 0);
        kf.set_boolean(group, c"Preview", l.preview_vis != 0);
        kf.set_boolean(group, c"Terminal", l.term_vis != 0);
        kf.set_boolean(group, c"EditorPanel", l.editor_dedicated != 0);
        kf.set_boolean(group, c"EditorLeft", l.editor_left != 0);
        kf.set_boolean(group, c"TerminalBelow", l.stacked != 0);
        if l.main_frac > 0.0 {
            set_frac(kf, group, c"ExplorerWidth", l.main_frac);
        }
        set_frac(kf, group, c"PreviewShare", l.right_frac);
        set_frac(kf, group, c"EditorShare", l.editor_frac);
        kf.set_string(group, c"TerminalPanes", &l.terminals);
        if !l.editor_splits.is_empty() {
            kf.set_string(group, c"EditorSplits", &l.editor_splits);
        }
        if !l.tool_tabs.is_empty() {
            kf.set_string(group, c"ToolTabs", &l.tool_tabs);
        }
        if l.tagbars != 0 {
            kf.set_boolean(group, c"EditorTagbar", l.editor_tagbar != 0);
            kf.set_boolean(group, c"PreviewTagbar", l.preview_tagbar != 0);
            if l.tagbar_width > 0 {
                kf.set_integer(group, c"TagbarWidth", l.tagbar_width);
            }
        }
    }

    /// Not the built-in default: worth saving as the default
    pub fn is_customized(&self) -> bool {
        let (l, d) = (self, &layout_store_builtin_default());
        l.files_vis != d.files_vis
            || l.preview_vis != d.preview_vis
            || l.term_vis != d.term_vis
            || l.editor_dedicated != d.editor_dedicated
            || l.editor_left != d.editor_left
            || l.stacked != d.stacked
            || (l.main_frac - d.main_frac).abs() > 0.0005
            || (l.right_frac - d.right_frac).abs() > 0.0005
            || (l.editor_frac - d.editor_frac).abs() > 0.0005
            || l.terminals != d.terminals
            || l.editor_splits != d.editor_splits
            || !l.tool_tabs.is_empty()
            || (l.tagbars != 0 && (l.editor_tagbar != 0 || l.preview_tagbar != 0))
    }

    /// The size of the editor panel in a window area of width x height
    pub fn editor_area(&self, width: c_int, height: c_int) -> (c_int, c_int) {
        let l = self;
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
}

/// layouts.ini in the configuration folder
pub fn layout_store_default_path() -> CString {
    cstring(&glib::path_bytes(&app_config_path().join("layouts.ini")))
}

fn read_frac(kf: &KeyFile, group: &CStr, key: &CStr, fallback: f64) -> f64 {
    kf.double(group, key).map_or(fallback, |v| clamp(v, 0.05, 0.95))
}

fn read_bool(kf: &KeyFile, group: &CStr, key: &CStr, fallback: bool) -> Gboolean {
    kf.boolean(group, key).unwrap_or(fallback) as Gboolean
}

/// The key file at path, or None
fn open_store(path: &CStr) -> Option<KeyFile> {
    let kf = KeyFile::new();
    kf.load(path, 0).then_some(kf)
}

/// The index of the layout named name
pub fn layout_store_find(layouts: &[SavedLayout], name: &[u8]) -> Option<usize> {
    layouts.iter().position(|l| l.name.to_bytes() == name)
}

/// The named layouts of the file at path (none when it does not load)
pub fn layout_store_load(path: &CStr) -> Vec<SavedLayout> {
    let mut layouts = Vec::new();
    let Some(kf) = open_store(path) else { return layouts };
    for g in kf.groups() {
        if g == DEFAULT_GROUP.to_bytes() {
            continue;
        }
        let group = cstring(&g);
        let Some(name) = kf.string(&group, c"Name").map(|n| glib::until_nul(&n).to_vec()) else { continue };
        if !name.is_empty() && layout_store_find(&layouts, &name).is_none() {
            layouts.push(SavedLayout::read(&kf, &group, &name));
        }
    }
    layouts
}

pub fn layout_store_builtin_default() -> SavedLayout {
    SavedLayout::new(b"Default")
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

/// The built-in presets, but those a saved layout replaces
pub fn layout_store_presets(saved: Option<&[SavedLayout]>) -> Vec<SavedLayout> {
    let mut presets = Vec::new();
    // Names in the order of PRESETS
    let names = [tr("Code"), tr("Terminal"), tr("Focus")];
    for (p, name) in PRESETS.iter().zip(names) {
        if saved.is_some_and(|s| layout_store_find(s, name.as_bytes()).is_some()) {
            continue;
        }
        let mut l = SavedLayout::new(name.as_bytes());
        l.files_vis = p.files_vis as Gboolean;
        l.preview_vis = p.preview_vis as Gboolean;
        l.term_vis = p.term_vis as Gboolean;
        l.editor_dedicated = p.editor_dedicated as Gboolean;
        l.stacked = p.stacked as Gboolean;
        l.main_frac = p.main_frac;
        l.right_frac = p.right_frac;
        l.editor_frac = p.editor_frac;
        l.terminals = cstring(p.terminals);
        presets.push(l);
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

/// The editor splits of files in a panel of width x height (unknown when
/// 0): up to four panes
pub fn layout_store_grid_splits(files: c_uint, mut width: c_int, mut height: c_int) -> Vec<u8> {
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

/// The Auto layout of current for files open, in a window area of width x
/// height (unknown when 0)
pub fn layout_store_auto(
    current: &SavedLayout,
    files: c_uint,
    rules: Option<&AutoRules>,
    width: c_int,
    height: c_int,
) -> SavedLayout {
    let mut l = current.clone();
    l.name = cstring(tr("Auto").as_bytes());
    if current.editor_dedicated == 0 {
        l.editor_frac = 0.40; // the editor panel opens beside the preview: give it the room
    }
    l.editor_dedicated = 1;
    if let Some(rules) = rules {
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
        (ew, eh) = l.editor_area(width, height);
    }
    // two editors go side by side in a panel that wide and wider than tall
    let side_by_side = (2 * GRID_MIN_W).max(eh);
    if files >= 2 && l.preview_vis != 0 && ew > 0 && ew < side_by_side {
        // the preview narrows (down to PREVIEW_MIN_FRAC) when that leaves
        // room for two editors side by side
        l.preview_vis = 0;
        let (shared, h) = l.editor_area(width, height);
        eh = h;
        l.preview_vis = 1;
        let frac = ((1.0 - side_by_side as f64 / shared as f64) * 100.0).floor() / 100.0;
        if frac >= PREVIEW_MIN_FRAC && frac < l.editor_frac {
            l.editor_frac = frac;
            (ew, eh) = l.editor_area(width, height);
        }
    }
    l.editor_splits = cstring(&layout_store_grid_splits(files, ew, eh));
    l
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
    for part in glib::until_nul(text).split(|&c| c == b';') {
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

/// The valid entries of a ToolTabs text, each key once
pub fn layout_store_tool_tabs_normalize(text: &[u8]) -> Vec<u8> {
    tool_entries_text(&tool_entries(text))
}

/// text with key placed at place (the preview or an editor pane)
pub fn layout_store_tool_tabs_add(text: &[u8], key: &[u8], place: c_int) -> Vec<u8> {
    let mut entries = tool_entries(text);
    let key = glib::until_nul(key);
    if tool_key_valid(key) && (place == TOOL_PREVIEW || (0..=TOOL_MAX_PANE as c_int).contains(&place)) {
        entries.retain(|e| e.0 != key);
        entries.push((key.to_vec(), place));
    }
    tool_entries_text(&entries)
}

/// The place of key in a ToolTabs text, if any
pub fn layout_store_tool_tab_place(text: &[u8], key: &[u8]) -> Option<c_int> {
    let key = glib::until_nul(key);
    tool_entries(text).into_iter().find(|e| e.0 == key).map(|(_, p)| p)
}

/// The default layout of the file at path (built in when it has none)
pub fn layout_store_load_default(path: &CStr) -> SavedLayout {
    match open_store(path) {
        Some(kf) if kf.has_group(DEFAULT_GROUP) => SavedLayout::read(&kf, DEFAULT_GROUP, b"Default"),
        _ => layout_store_builtin_default(),
    }
}

/// Fractions with 3 decimals ("0.700", not "0.69999999999999996")
fn set_frac(kf: &KeyFile, group: &CStr, key: &CStr, value: f64) {
    kf.set_value(group, key, &cstring(glib::ascii_formatd(c"%.3f", value).as_bytes()));
}

/// Save the named layouts, and the default one when customized, to the
/// file at path (its folder made); the error of GLib when it fails
pub fn layout_store_save(
    path: &CStr,
    layouts: &[SavedLayout],
    default_layout: Option<&SavedLayout>,
) -> Result<(), Option<gtk4::glib::Error>> {
    let kf = KeyFile::new();
    if let Some(d) = default_layout.filter(|d| d.is_customized()) {
        d.write(&kf, DEFAULT_GROUP, false);
    }
    for (i, l) in layouts.iter().enumerate() {
        let group = cstring(format!("Layout {}", i + 1).as_bytes());
        l.write(&kf, &group, true);
    }
    kf.save_to(path).map_err(Some)
}

/// Add layout, or replace the one of its name
pub fn layout_store_put(layouts: &mut Vec<SavedLayout>, layout: SavedLayout) {
    match layout_store_find(layouts, layout.name.to_bytes()) {
        Some(i) => layouts[i] = layout,
        None => layouts.push(layout),
    }
}

/// Remove the layout named name; false when there is none
pub fn layout_store_remove(layouts: &mut Vec<SavedLayout>, name: &[u8]) -> bool {
    match layout_store_find(layouts, name) {
        Some(i) => {
            layouts.remove(i);
            true
        }
        None => false,
    }
}

// ---- Terminal pane tree ----

fn parse_node(t: &[u8], p: &mut usize, depth: c_int) -> Option<Box<TermLayoutNode>> {
    if depth > 16 {
        return None;
    }
    let at = |i: usize| t.get(i).copied().unwrap_or(0);
    if at(*p) == b'T' {
        *p += 1;
        let mut tabs = 1;
        if at(*p).is_ascii_digit() {
            let (v, read) = glib::ascii_strtoull(&t[*p..], 10);
            if !(1..=TERM_MAX_TABS).contains(&v) {
                return None;
            }
            tabs = v as c_uint;
            *p += read;
        }
        return Some(Box::new(TermLayoutNode { is_terminal: true, tabs, ..Default::default() }));
    }
    if !matches!(at(*p), b'H' | b'V') || at(*p + 1) != b':' {
        return None;
    }
    let vertical = at(*p) == b'V';
    *p += 2;
    let (frac, read) = glib::ascii_strtod(&t[*p..]);
    if read == 0 || at(*p + read) != b'(' {
        return None;
    }
    *p += read + 1;
    let first = parse_node(t, p, depth + 1)?;
    if at(*p) != b',' {
        return None;
    }
    *p += 1;
    let second = parse_node(t, p, depth + 1)?;
    if at(*p) != b')' {
        return None;
    }
    *p += 1;
    Some(Box::new(TermLayoutNode {
        vertical,
        frac: clamp(frac, 0.05, 0.95),
        first: Some(first),
        second: Some(second),
        ..Default::default()
    }))
}

/// The tree of a TerminalPanes text ("H:0.500(T,T2)"), or None (empty or
/// invalid)
pub fn term_layout_parse(text: &[u8]) -> Option<Box<TermLayoutNode>> {
    let t = glib::until_nul(text);
    if t.is_empty() {
        return None;
    }
    let mut p = 0;
    parse_node(t, &mut p, 0).filter(|_| p == t.len())
}

fn append_node(s: &mut Vec<u8>, n: &TermLayoutNode) {
    if n.is_terminal {
        s.push(b'T');
        if n.tabs > 1 {
            s.extend_from_slice(n.tabs.to_string().as_bytes());
        }
        return;
    }
    s.extend_from_slice(&[if n.vertical { b'V' } else { b'H' }, b':']);
    s.extend_from_slice(glib::ascii_formatd(c"%.3f", n.frac).as_bytes());
    s.push(b'(');
    if let Some(first) = &n.first {
        append_node(s, first);
    }
    s.push(b',');
    if let Some(second) = &n.second {
        append_node(s, second);
    }
    s.push(b')');
}

/// The text of a tree ("" for none)
pub fn term_layout_to_string(node: Option<&TermLayoutNode>) -> Vec<u8> {
    let mut s = Vec::new();
    if let Some(n) = node {
        append_node(&mut s, n);
    }
    s
}

/// The terminals of a tree (its tabs)
pub fn term_layout_count(node: Option<&TermLayoutNode>) -> c_uint {
    match node {
        None => 0,
        Some(n) if n.is_terminal => n.tabs.max(1),
        Some(n) => term_layout_count(n.first.as_deref()).wrapping_add(term_layout_count(n.second.as_deref())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids() {
        assert_eq!(layout_store_grid_splits(1, 0, 0), b"[0]");
        assert_eq!(layout_store_grid_splits(2, 0, 0), b"H:0.500([0],[0])");
        assert_eq!(layout_store_grid_splits(3, 600, 1000), b"V:0.333([0],V:0.500([0],[0]))");
        assert_eq!(layout_store_grid_splits(9, 2000, 600), b"H:0.500(V:0.500([0],[0]),V:0.500([0],[0]))");
    }

    #[test]
    fn tool_tabs() {
        let e = tool_entries(b"problems=e1;references=p;bad=x;Up=p;problems=e2;x=e64;y=e01");
        assert_eq!(tool_entries_text(&e), b"references=p;problems=e2;y=e1");
    }
}

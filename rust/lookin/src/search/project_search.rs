//! Search in files (search/project_search.rs), Ctrl+Shift+F: asks for a
//! text (the selection of the current editor tab, else the last search) and
//! the options of text_search, the files to include / exclude (path_globs)
//! or the ignored ones, all kept for the next search of the workspace, then
//! searches every file of the project (its git repository, else the
//! explorer's directory) in a worker thread. The results go to the Search
//! tab (code_refs.rs).

use crate::code::code_refs::{code_refs_attach_search, code_refs_detach_search, code_refs_set_search,
                             code_refs_show_search, code_refs_show_searching};
use crate::editor::editor::editor_current;
use crate::editor::editor_defs::{app_base_dir, app_mut, app_window, tab_buffer};
use crate::code::code_index::{code_index_project_root, code_index_some_files, CodeReference};
use crate::core::app_types::{AppData, SearchArea, VirtualLayout};
use crate::core::path_globs::PathGlobs;
use crate::core::vfs::vfs_is_remote;
use crate::core::xml_text::text_line;
use crate::gettext::{ntr, tr, tr_static_cstr};
use crate::glib::{cstring, printf_s, printf_u};
use crate::search::remote_search::remote_search_files;
use crate::search::text_search::{text_search_check, text_search_describe, text_search_files, TextMatch,
                                 TextSearchOptions, TextSearchStats};
use crate::widgets::dialog::{is_open, AppDialog};
use gtk4::glib::translate::{from_glib_full, IntoGlibPtr, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::ffi::{c_char, c_int, CStr, CString};
use std::ptr::null_mut;
use std::cell::RefCell;
use std::rc::{Rc, Weak};


const RESPONSE_SEARCH: c_int = 1;
// AppResponse of dialog.h
use crate::widgets::dialog::APP_RESPONSE_CANCEL;
// TextSearchStop
use crate::search::text_search::{TEXT_SEARCH_MAX_BYTES_HIT, TEXT_SEARCH_MAX_RESULTS_HIT};
// text_search.rs, code_index.rs
use crate::search::text_search::{TEXT_SEARCH_MAX_BYTES, TEXT_SEARCH_MAX_FILES, TEXT_SEARCH_MAX_FILE_BYTES,
                                 TEXT_SEARCH_MAX_RESULTS};



/// Which files are searched
#[derive(Default, Clone)]
struct Scope {
    include: Vec<u8>, // path_globs lists ("" for every file)
    exclude: Vec<u8>,
    ignored: bool, // also the files git ignores
}

/// A workspace's search (VirtualLayout.search_state), kept for its next
/// search: any case, every file by default
struct WsSearch {
    query: Option<Vec<u8>>,
    opts: TextSearchOptions,
    scope: Scope,
    running: Option<gio::Cancellable>, // the search in progress, if any
    page: Option<gtk4::Widget>,        // its Search page while the workspace is hidden
}

impl Default for WsSearch {
    fn default() -> Self {
        WsSearch { query: None, opts: TextSearchOptions::default(), scope: Scope::default(), running: None, page: None }
    }
}

/// The search of a workspace (VirtualLayout.search_state holds a boxed
/// handle to it); the workspaces stay raw until step 6
type WsSearchRef = Rc<RefCell<WsSearch>>;

/// The search kept by ws, if any (ws NULL or one of the workspaces)
fn ws_search_get(ws: *mut VirtualLayout) -> Option<WsSearchRef> {
    // SAFETY: NULL or a workspace of the application, on the GTK thread;
    // its search_state NULL or a Box<WsSearchRef> of ws_search()
    unsafe { ws.as_ref().and_then(|w| w.search_state.cast::<WsSearchRef>().as_ref()).cloned() }
}

/// The search of ws, made when it has none (ws one of the workspaces)
fn ws_search(ws: *mut VirtualLayout) -> Option<WsSearchRef> {
    if let Some(st) = ws_search_get(ws) {
        return Some(st);
    }
    let st: WsSearchRef = Rc::default();
    // SAFETY: as in ws_search_get(); search_state is NULL here
    let w = unsafe { ws.as_mut() }?;
    w.search_state = Box::into_raw(Box::new(st.clone())).cast();
    Some(st)
}

/// The search of ws taken out of it (its search_state NULL after)
fn ws_search_take(ws: *mut VirtualLayout) -> Option<WsSearchRef> {
    // SAFETY: as in ws_search_get(); the box is taken once
    unsafe {
        let w = ws.as_mut()?;
        let st = std::mem::replace(&mut w.search_state, null_mut()).cast::<WsSearchRef>();
        (!st.is_null()).then(|| *Box::from_raw(st))
    }
}

/// The workspace shown (NULL: none; app NULL or the application)
fn current_ws(app: *mut AppData) -> *mut VirtualLayout {
    let Some(a) = app_mut(app) else { return null_mut() };
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces {
        &mut a.workspaces[a.current_ws as usize]
    } else {
        null_mut()
    }
}

/// What the worker searches
struct Job {
    query: Vec<u8>,
    opts: TextSearchOptions,
    scope: Scope,
    root: Option<Vec<u8>>,
    xml_name: Option<Vec<u8>>, // the area's files shown without markup
}

/// What it found
#[derive(Default)]
struct Found {
    refs: Vec<CodeReference>,
    cut_files: bool,         // TEXT_SEARCH_MAX_FILES listed
    cut_remote: bool,        // a remote machine found more lines than read
    failed: Option<Vec<u8>>, // why a remote machine could not be searched
    stats: TextSearchStats,
}

struct Filter {
    include: Option<PathGlobs>,
    exclude: Option<PathGlobs>,
}

impl Filter {
    fn keep(&self, rel: &[u8]) -> bool {
        let rel = crate::glib::until_nul(rel);
        let hit = |g: &PathGlobs| g.matches_bytes(rel);
        self.include.as_ref().is_none_or(hit) && !self.exclude.as_ref().is_some_and(hit)
    }
}

/// In the files named xml_name, the occurrences in the text only, shown
/// without the markup
fn only_xml_text(refs: &mut Vec<CodeReference>, name: &[u8]) {
    refs.retain_mut(|r| {
        let path = r.path.as_bytes();
        let base = path.iter().rposition(|&c| c == b'/').map_or(path, |k| &path[k + 1..]);
        if base != name {
            return true;
        }
        match text_line(r.text.as_bytes(), r.column, r.length) {
            None => false, // keeps the order
            Some((text, column, length)) => {
                r.column = column;
                r.length = length;
                r.text = crate::glib::cstring(&text);
                true
            }
        }
    });
}

fn search_thread(j: &Job, cancel: &gio::Cancellable) -> Found {
    let mut found = Found::default();
    let f = Filter { include: globs(&j.scope.include), exclude: globs(&j.scope.exclude) };
    let root = j.root.as_deref();
    if vfs_is_remote(root.unwrap_or_default()) {
        // grep on the machine, the matches checked here
        let mut keep = |rel: &[u8]| f.keep(rel);
        let result = remote_search_files(root.unwrap_or_default(), &j.query, &j.opts, j.scope.ignored, Some(&mut keep),
                                         Some(cancel), &mut found.stats);
        match result {
            Ok((matches, cut)) => {
                found.refs = refs_array(matches);
                found.cut_remote = cut;
            }
            Err(error) => {
                found.failed = Some(error.map_or(Vec::new(), |e| e.message().as_bytes().to_vec()));
            }
        }
    } else {
        let keep = |rel: &[u8]| f.keep(rel);
        let (files, cut) = code_index_some_files(root, j.scope.ignored, Some(&keep), TEXT_SEARCH_MAX_FILES, Some(cancel));
        found.cut_files = cut;
        let paths: Vec<&[u8]> = files.iter().map(|p| crate::glib::until_nul(p)).collect();
        found.refs = refs_array(text_search_files(&j.query, &j.opts, &paths, Some(cancel), &mut found.stats));
    }
    if let Some(name) = &j.xml_name {
        only_xml_text(&mut found.refs, name);
    }
    found
}

/// The patterns of list (up to a NUL, as a C string)
fn globs(list: &[u8]) -> Option<PathGlobs> {
    PathGlobs::from_bytes(list.split(|&c| c == 0).next().unwrap_or_default())
}

/// The matches as references
fn refs_array(matches: Vec<TextMatch>) -> Vec<CodeReference> {
    use crate::glib::cstring;
    matches
        .into_iter()
        .map(|m| CodeReference { path: cstring(&m.path), line: m.line, column: m.column, length: m.length,
                                 text: cstring(&m.text) })
        .collect()
}

fn add_note(n: &mut Vec<u8>, note: &[u8]) {
    if !n.is_empty() {
        n.extend_from_slice(b", ");
    }
    n.extend_from_slice(note);
}

fn tr_cstr(msgid: &'static str) -> &'static CStr {
    tr_static_cstr(msgid)
}

/// Why the search stopped early and what it skipped, or None
fn stop_note(s: &Found) -> Option<Vec<u8>> {
    let mut n = Vec::new();
    if let Some(failed) = &s.failed {
        add_note(&mut n, &printf_s(tr_cstr("the remote machine could not be searched: %s"), failed));
    }
    if s.cut_remote {
        add_note(&mut n, tr_cstr("more lines found on the remote machine than read").to_bytes());
    }
    if s.cut_files {
        add_note(&mut n, &printf_u(tr_cstr("only the first %u files listed"), &[TEXT_SEARCH_MAX_FILES]));
    }
    if s.stats.stop == TEXT_SEARCH_MAX_RESULTS_HIT {
        add_note(&mut n, &printf_u(tr_cstr("stopped at %u results"), &[TEXT_SEARCH_MAX_RESULTS]));
    } else if s.stats.stop == TEXT_SEARCH_MAX_BYTES_HIT {
        let f = ntr("stopped after %1$u MB read, %2$u file searched", "stopped after %1$u MB read, %2$u files searched",
                    s.stats.searched as u64);
        add_note(&mut n, &printf_u(&f, &[(TEXT_SEARCH_MAX_BYTES / (1024 * 1024)) as u32, s.stats.searched]));
    }
    if s.stats.skipped_large > 0 {
        let f = ntr("%1$u file over %2$u MB skipped", "%1$u files over %2$u MB skipped", s.stats.skipped_large as u64);
        add_note(&mut n, &printf_u(&f, &[s.stats.skipped_large, (TEXT_SEARCH_MAX_FILE_BYTES / (1024 * 1024)) as u32]));
    }
    if s.stats.too_complex > 0 {
        let f = ntr("expression too complex in %u file, matches may be missing",
                    "expression too complex in %u files, matches may be missing", s.stats.too_complex as u64);
        add_note(&mut n, &printf_u(&f, &[s.stats.too_complex]));
    }
    (!n.is_empty()).then_some(n)
}

/// The options and the files searched, for the header of the Search tab
fn describe(opts: &TextSearchOptions, sc: &Scope) -> Vec<u8> {
    let mut s = text_search_describe(Some(opts));
    // TRANSLATORS: items of the search description list, after the options
    if !sc.include.is_empty() {
        s.extend_from_slice(b", ");
        s.extend_from_slice(&printf_s(tr_cstr("in %s"), &sc.include));
    }
    if !sc.exclude.is_empty() {
        s.extend_from_slice(b", ");
        s.extend_from_slice(&printf_s(tr_cstr("not in %s"), &sc.exclude));
    }
    if sc.ignored {
        s.extend_from_slice(b", ");
        s.extend_from_slice(tr_cstr("ignored files too").to_bytes());
    }
    s
}

/// The C string of an optional text (NULL for None)
fn c_ptr(c: &Option<CString>) -> *const c_char {
    c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())
}

/// The search's end: its results to the Search tab of its workspace
fn search_done(app: *mut AppData, st: &WsSearchRef, cancel: &gio::Cancellable, j: &Job, area: Option<SearchArea>,
               found: Found) {
    let page = {
        let mut st = st.borrow_mut();
        if st.running.as_ref() == Some(cancel) {
            st.running = None;
        }
        st.page.clone()
    };
    let how = cstring(&describe(&j.opts, &j.scope));
    let note = stop_note(&found).map(|n| cstring(&n));
    let query = cstring(&j.query);
    let root = j.root.as_deref().map(cstring);
    if ws_search_get(current_ws(app)).is_some_and(|cur| Rc::ptr_eq(&cur, st)) {
        // SAFETY: the application's data; C strings (root and note NULL or not)
        unsafe { code_refs_show_search(app, query.as_ptr(), &found.refs, c_ptr(&root), how.as_ptr(), c_ptr(&note), area) };
    } else if let Some(page) = &page {
        // seen on return
        // SAFETY: a Search page; C strings as above
        unsafe {
            code_refs_set_search(page.to_glib_none().0, query.as_ptr(), &found.refs, c_ptr(&root), how.as_ptr(),
                                 c_ptr(&note), area)
        };
    }
}

/// A search of the files under root; the scope is kept for the next project
/// search, not the fixed one of an area (the notes)
fn start_search(app: *mut AppData, root: Option<Vec<u8>>, query: &[u8], opts: &TextSearchOptions, scope: &Scope,
                area: Option<SearchArea>) {
    let Some(st) = ws_search(current_ws(app)) else { return };
    let running = st.borrow_mut().running.take();
    if let Some(running) = running {
        running.cancel();
    }
    let xml_name = area.as_ref().and_then(|a| a.xml_name).map(<[u8]>::to_vec);
    let j = Job { query: query.to_vec(), opts: *opts, scope: scope.clone(), root, xml_name };
    let cancel = gio::Cancellable::new();
    {
        let mut s = st.borrow_mut();
        s.query = Some(query.to_vec());
        s.opts = *opts;
        if area.is_none() {
            s.scope = scope.clone();
        }
        s.running = Some(cancel.clone());
    }
    let (q, r) = (cstring(&j.query), j.root.as_deref().map(cstring));
    // SAFETY: the application's data; C strings (root NULL or not)
    unsafe { code_refs_show_searching(app, q.as_ptr(), c_ptr(&r)) };
    let st = Rc::downgrade(&st);

    glib::MainContext::default().spawn_local(async move {
        let j = std::sync::Arc::new(j);
        let (worker_job, worker_cancel) = (j.clone(), cancel.clone());
        let found = gio::spawn_blocking(move || search_thread(&worker_job, &worker_cancel)).await;
        // Cancelled: a newer search replaced it, or its workspace was removed
        if cancel.is_cancelled() {
            return;
        }
        let (Ok(found), Some(st)) = (found, st.upgrade()) else { return };
        search_done(app, &st, &cancel, &j, area, found);
    });
}

/// The selection of the current editor tab when it is on one line
fn selected_text(app: *mut AppData) -> Option<Vec<u8>> {
    let buffer = tab_buffer(editor_current(app))?;
    let (a, b) = buffer.selection_bounds()?;
    let text = buffer.text(&a, &b, false).as_bytes().to_vec();
    if text.is_empty() || text.contains(&b'\n') {
        return None;
    }
    Some(text)
}

// The option toggle buttons, in this order, and their keys (with Alt)
const OPT_CASE: usize = 0;
const OPT_WORD: usize = 1;
const OPT_REGEX: usize = 2;
const OPT_FUZZY: usize = 3;
const OPT_COUNT: usize = 4;
const OPTION_KEYS: [gdk::Key; OPT_COUNT] = [gdk::Key::m, gdk::Key::w, gdk::Key::r, gdk::Key::l];

struct Prompt {
    app: *mut AppData,
    dialog: glib::WeakRef<AppDialog>, // owns the prompt (its response handler)
    entry: gtk4::Entry,
    options: Vec<gtk4::ToggleButton>,
    error: gtk4::Label, // why the regular expression is invalid
    include: gtk4::Entry,
    exclude: gtk4::Entry,
    ignored: gtk4::CheckButton,
    search: gtk4::Widget,
    root: Option<Vec<u8>>,   // the folder searched
    area: Option<SearchArea>, // the notes (fixed scope, no file filters)
}

fn is_on(p: &Prompt, opt: usize) -> c_int {
    p.options[opt].is_active() as c_int
}

fn prompt_options(p: &Prompt) -> TextSearchOptions {
    TextSearchOptions {
        match_case: is_on(p, OPT_CASE),
        whole_word: is_on(p, OPT_WORD),
        regex: is_on(p, OPT_REGEX),
        fuzzy: is_on(p, OPT_FUZZY),
    }
}

/// Why the text cannot be searched (an invalid regular expression), or None
fn prompt_error(p: &Prompt) -> Option<Vec<u8>> {
    text_search_check(p.entry.text().as_bytes(), &prompt_options(p))
}

fn update_prompt(p: &Prompt) {
    p.options[OPT_WORD].set_sensitive(is_on(p, OPT_FUZZY) == 0);
    let why = prompt_error(p);
    p.error.set_text(&String::from_utf8_lossy(why.as_deref().unwrap_or_default()));
    p.error.set_visible(why.is_some());
    if why.is_some() {
        p.entry.add_css_class("error");
    } else {
        p.entry.remove_css_class("error");
    }
    p.search.set_sensitive(why.is_none());
}

/// Regex and letters in order exclude each other
fn on_option_toggled(p: &Prompt, button: &gtk4::ToggleButton) {
    if button.is_active() {
        if button == &p.options[OPT_REGEX] {
            p.options[OPT_FUZZY].set_active(false);
        } else if button == &p.options[OPT_FUZZY] {
            p.options[OPT_REGEX].set_active(false);
        }
    }
    update_prompt(p);
}

/// Alt+M / W / R / L: the option buttons (they show no mnemonic)
fn on_key_pressed(p: &Prompt, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    let mods = gdk::ModifierType::ALT_MASK | gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK
               | gdk::ModifierType::SUPER_MASK;
    if state & mods != gdk::ModifierType::ALT_MASK {
        return glib::Propagation::Proceed;
    }
    let key = keyval.to_lower();
    for (i, &k) in OPTION_KEYS.iter().enumerate() {
        if key == k {
            if p.options[i].is_sensitive() {
                p.options[i].set_active(is_on(p, i) == 0);
            }
            return glib::Propagation::Stop;
        }
    }
    glib::Propagation::Proceed
}

fn on_response(p: &Prompt, response: c_int) {
    if response == RESPONSE_SEARCH && prompt_error(p).is_some() {
        return; // the error stays shown
    }
    let query = (response == RESPONSE_SEARCH).then(|| p.entry.text().as_bytes().to_vec());
    let opts = prompt_options(p);
    let area = p.area.clone();
    let scope = if let Some(area) = &area {
        // every file but the area's exclusions (the notes folder may sit in
        // a git repository of dotfiles: ignored files too)
        Scope { include: Vec::new(), exclude: area.exclude.to_vec(), ignored: true }
    } else {
        Scope {
            include: p.include.text().as_bytes().to_vec(),
            exclude: p.exclude.text().as_bytes().to_vec(),
            ignored: p.ignored.is_active(),
        }
    };
    let app = p.app;
    let root = p.root.clone();
    if let Some(d) = p.dialog.upgrade() {
        d.destroy(); // drops the prompt once its handlers return
    }
    if let Some(q) = query.filter(|q| !q.is_empty()) {
        start_search(app, root, &q, &opts, &scope, area);
    }
}

fn option_new(label: &str, tooltip: &CStr, active: bool) -> gtk4::ToggleButton {
    let b = gtk4::ToggleButton::with_label(label);
    b.set_tooltip_text(Some(&tooltip.to_string_lossy()));
    b.set_focus_on_click(false);
    b.set_active(active);
    b
}

/// "Files to include" / "exclude": a label with a mnemonic and its entry
fn filter_row(grid: &gtk4::Grid, row: c_int, label: &CStr, placeholder: &CStr, tooltip: &CStr, text: &[u8]) -> gtk4::Entry {
    let l = gtk4::Label::with_mnemonic(&label.to_string_lossy());
    l.set_xalign(0.0);
    let e = gtk4::Entry::new();
    e.set_hexpand(true);
    e.set_placeholder_text(Some(&placeholder.to_string_lossy()));
    e.set_activates_default(true);
    e.set_tooltip_text(Some(&tooltip.to_string_lossy()));
    e.set_text(&String::from_utf8_lossy(crate::glib::until_nul(text)));
    l.set_mnemonic_widget(Some(&e));
    grid.attach(&l, 0, row, 1, 1);
    grid.attach(&e, 1, row, 1, 1);
    e
}

fn globs_tooltip() -> &'static CStr {
    tr_cstr("Patterns separated by commas: *.c (a name at any depth), src/ui (from the project root), build/ (folders only)")
}

/// The prompt for a search of the files under root: the project's, or the
/// notes' (area)
fn show_prompt(app: *mut AppData, root: Option<Vec<u8>>, area: Option<SearchArea>) {
    let notes = area.is_some();
    let Some(last) = ws_search(current_ws(app)) else { return };
    let last = last.borrow();
    let window = app_window(app);
    let title = if notes { tr("Search in Notes") } else { tr("Search in Files") };
    let dialog = AppDialog::new(Some(&title.to_string_lossy()), window.as_ref());
    dialog.add_button(&tr("_Cancel").to_string_lossy(), APP_RESPONSE_CANCEL);
    let search: gtk4::Widget = dialog.add_button(&tr("_Search").to_string_lossy(), RESPONSE_SEARCH).upcast();
    search.add_css_class("suggested-action");
    dialog.set_default_response(RESPONSE_SEARCH);
    dialog.set_width(560);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dialog.content_area().append(&bx);

    // The text and the option buttons on its right
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let entry = gtk4::Entry::new();
    entry.set_hexpand(true);
    entry.set_placeholder_text(Some(&tr("Text to find").to_string_lossy()));
    entry.set_activates_default(true);
    let initial = selected_text(app).or_else(|| last.query.clone()).unwrap_or_default();
    entry.set_text(&String::from_utf8_lossy(crate::glib::until_nul(&initial)));
    row.append(&entry);
    let toggles = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    toggles.add_css_class("linked");
    let options = vec![
        option_new("Aa", tr_cstr("Match Case (Alt+M)"), last.opts.match_case != 0),
        option_new("ab", tr_cstr("Whole Word (Alt+W)"), last.opts.whole_word != 0),
        option_new(".*", tr_cstr("Regular Expression, PCRE Syntax (Alt+R)"), last.opts.regex != 0),
        option_new("a\u{2026}z", tr_cstr("Letters in Order, Not Next to Each Other: edvim Finds editor_vim (Alt+L)"),
                   last.opts.fuzzy != 0),
    ];
    for b in &options {
        toggles.append(b);
    }
    row.append(&toggles);
    bx.append(&row);

    let error = gtk4::Label::new(None);
    error.add_css_class("error");
    error.set_xalign(0.0);
    error.set_wrap(true);
    error.set_visible(false);
    bx.append(&error);

    // The files searched (the notes: all of them)
    let grid = gtk4::Grid::new();
    grid.set_row_spacing(6);
    grid.set_column_spacing(10);
    grid.set_margin_top(4);
    let include = filter_row(&grid, 0, tr_cstr("Files to i_nclude"), tr_cstr("*.c, src/ (empty: every file)"),
                             globs_tooltip(), &last.scope.include);
    let exclude = filter_row(&grid, 1, tr_cstr("Files to e_xclude"), tr_cstr("tests/, *.min.js"), globs_tooltip(),
                             &last.scope.exclude);
    bx.append(&grid);
    let ignored = gtk4::CheckButton::with_mnemonic(&tr("Include _ignored files").to_string_lossy());
    ignored.set_tooltip_text(Some(&tr("Also the files git ignores (.gitignore); outside git, hidden and build folders")
                                       .to_string_lossy()));
    ignored.set_active(last.scope.ignored);
    bx.append(&ignored);
    grid.set_visible(!notes);
    ignored.set_visible(!notes);

    let root_b = root.as_deref().unwrap_or_default();
    let where_ = if notes {
        printf_s(tr_cstr("In the notes (%s)"), root_b)
    } else {
        printf_s(tr_cstr("In the files of %s"), root_b)
    };
    let note = gtk4::Label::new(Some(&String::from_utf8_lossy(&where_)));
    note.add_css_class("dim-label");
    note.set_xalign(0.0);
    note.set_wrap(true);
    bx.append(&note);
    drop(last);

    let p = Rc::new(Prompt { app, dialog: dialog.downgrade(), entry: entry.clone(), options: options.clone(), error, include, exclude,
                             ignored, search, root, area });
    let weak: Weak<Prompt> = Rc::downgrade(&p);
    for b in &options {
        b.connect_toggled(glib::clone!(#[strong] weak, move |b| {
            if let Some(p) = weak.upgrade() {
                on_option_toggled(&p, b);
            }
        }));
    }
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(#[strong] weak, move |_, keyval, _, state| {
        weak.upgrade().map_or(glib::Propagation::Proceed, |p| on_key_pressed(&p, keyval, state))
    }));
    dialog.add_controller(keys);
    entry.connect_changed(glib::clone!(#[strong] weak, move |_| {
        if let Some(p) = weak.upgrade() {
            update_prompt(&p);
        }
    }));
    // The dialog owns the prompt: its handler goes with it
    let owner = p.clone();
    dialog.connect_response(move |_, response| on_response(&owner, response));
    update_prompt(&p);
    dialog.present();
    entry.grab_focus();
    entry.select_region(0, -1);
}

fn can_prompt(app: *mut AppData) -> bool {
    app_window(app).is_some_and(|w| !is_open(&w)) && !current_ws(app).is_null()
}

/// Ctrl+Shift+F: the prompt of a search in the project's files (app NULL or
/// the application's data, raw until step 6)
pub fn project_search_show(app: *mut AppData) {
    if !can_prompt(app) {
        return;
    }
    let Some(base) = app_base_dir(app) else { return };
    show_prompt(app, code_index_project_root(&base), None);
}

/// The prompt of a search in the notes under notes_root (None: nothing)
pub fn project_search_show_notes(app: *mut AppData, notes_root: Option<&[u8]>, area: SearchArea) {
    if !can_prompt(app) {
        return;
    }
    let Some(root) = notes_root else { return };
    show_prompt(app, Some(root.to_vec()), Some(area));
}

/// The Search page taken out of the notebook (an owned ref), if open
fn detach_search(app: *mut AppData) -> Option<gtk4::Widget> {
    // SAFETY: app is NULL or the application's data; the result NULL or a
    // widget whose reference is given
    unsafe {
        let page = code_refs_detach_search(app);
        (!page.is_null()).then(|| from_glib_full(page))
    }
}

/// Workspace switch: its Search page kept with its search (app and ws the
/// application's data and one of its workspaces)
pub fn project_search_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    let Some(page) = detach_search(app) else { return };
    if let Some(st) = ws_search(ws) {
        st.borrow_mut().page = Some(page);
    }
}

/// ... and put back (as project_search_workspace_hidden())
pub fn project_search_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    let Some(st) = ws_search_get(ws) else { return };
    let page = st.borrow_mut().page.take();
    if let Some(page) = page {
        // SAFETY: the application's data; a Search page, its ref given
        unsafe { code_refs_attach_search(app, page.into_glib_ptr()) };
    }
}

/// The workspace is removed: its search cancelled, its page dropped (as
/// project_search_workspace_hidden())
pub fn project_search_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if ws == current_ws(app) {
        drop(detach_search(app));
    }
    let Some(st) = ws_search_take(ws) else { return };
    let running = st.borrow_mut().running.take();
    if let Some(running) = running {
        running.cancel(); // its end finds it cancelled
    }
    drop(st); // with its page
}

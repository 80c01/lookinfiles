//! Search in files (search/project_search.rs), Ctrl+Shift+F: asks for a
//! text (the selection of the current editor tab, else the last search) and
//! the options of text_search, the files to include / exclude (path_globs)
//! or the ignored ones, all kept for the next search of the workspace, then
//! searches every file of the project (its git repository, else the
//! explorer's directory) in a worker thread. The results go to the Search
//! tab (code_refs.rs).
//!
//! Written on the C API of GTK, as the C was.

use crate::code::code_refs::{code_refs_attach_search, code_refs_detach_search, code_refs_set_search,
                             code_refs_show_search, code_refs_show_searching};
use crate::editor::editor::editor_current_tab;
use crate::code::code_index::{code_index_project_root, code_index_some_files, code_reference_free, CodeReference};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::path_globs::PathGlobs;
use crate::core::vfs::vfs_is_remote;
use crate::core::xml_text::text_line;
use crate::gettext::{ntr, tr_static};
use crate::glib::{cstr, printf_s, printf_u, strdup};
use crate::search::remote_search::remote_search_files;
use crate::search::text_search::{text_search_check, text_search_describe, text_search_files, TextMatch,
                                 TextSearchOptions, TextSearchStats};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_is_open, app_dialog_new_empty, app_dialog_present,
                             app_dialog_set_default_response, app_dialog_set_width};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const RESPONSE_SEARCH: c_int = 1;
// AppResponse of dialog.h
use crate::widgets::dialog::APP_RESPONSE_CANCEL;
// TextSearchStop
use crate::search::text_search::{TEXT_SEARCH_MAX_BYTES_HIT, TEXT_SEARCH_MAX_RESULTS_HIT};
// text_search.rs, code_index.rs
use crate::search::text_search::{TEXT_SEARCH_MAX_BYTES, TEXT_SEARCH_MAX_FILES, TEXT_SEARCH_MAX_FILE_BYTES,
                                 TEXT_SEARCH_MAX_RESULTS};


/// The fields of a CodeReference (code_index.rs) read here
#[repr(C)]
struct Ref {
    path: *mut c_char,
    line: c_int,
    column: c_int,
    length: c_int,
    text: *mut c_char,
}

/// SearchArea of app_types.rs: a folder searched in its own way (the notes)
#[repr(C)]
pub struct SearchArea {
    pub exclude: *const c_char,
    pub xml_name: *const c_char,
    pub describe: *const c_void,
    pub open: *const c_void,
}

/// Which files are searched
#[derive(Default)]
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
    running: *mut gio::GCancellable, // the search in progress, if any
    page: *mut Widget,               // its Search page while the workspace is hidden (owned ref)
}

impl Default for WsSearch {
    fn default() -> Self {
        WsSearch {
            query: None,
            opts: TextSearchOptions::default(),
            scope: Scope::default(),
            running: null_mut(),
            page: null_mut(),
        }
    }
}

unsafe fn ws_search(ws: *mut VirtualLayout) -> *mut WsSearch {
    if (*ws).search_state.is_null() {
        (*ws).search_state = Box::into_raw(Box::<WsSearch>::default()).cast();
    }
    (*ws).search_state.cast()
}

unsafe fn current_ws(app: *mut AppData) -> *mut VirtualLayout {
    let a = &mut *app;
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces {
        &mut a.workspaces[a.current_ws as usize]
    } else {
        null_mut()
    }
}

struct Search {
    app: *mut AppData,
    ws: *mut WsSearch, // the workspace that started it (valid while not cancelled)
    cancellable: *mut gio::GCancellable,
    query: *mut c_char,
    opts: TextSearchOptions,
    scope: Scope,
    root: *mut c_char,
    area: *const SearchArea, // the notes (NULL: the project)
    refs: *mut gffi::GPtrArray,
    cut_files: Gboolean,  // TEXT_SEARCH_MAX_FILES listed
    cut_remote: Gboolean, // a remote machine found more lines than read
    failed: Option<Vec<u8>>, // why a remote machine could not be searched
    stats: TextSearchStats,
}

unsafe extern "C" fn search_free(data: *mut c_void) {
    let s = Box::from_raw(data as *mut Search);
    gobject::g_object_unref(s.cancellable.cast());
    gffi::g_free(s.query.cast());
    gffi::g_free(s.root.cast());
    if !s.refs.is_null() {
        gffi::g_ptr_array_unref(s.refs);
    }
}

struct Filter {
    include: Option<PathGlobs>,
    exclude: Option<PathGlobs>,
}

unsafe extern "C" fn keep_file(rel: *const c_char, data: *mut c_void) -> Gboolean {
    let f = &*(data as *const Filter);
    let rel = cstr(rel);
    let hit = |g: &PathGlobs| rel.is_some_and(|r| g.matches_bytes(r));
    (f.include.as_ref().is_none_or(hit) && !f.exclude.as_ref().is_some_and(hit)) as Gboolean
}

/// In the files named xml_name, the occurrences in the text only, shown
/// without the markup
unsafe fn only_xml_text(refs: *mut gffi::GPtrArray, xml_name: *const c_char) {
    if refs.is_null() {
        return;
    }
    let name = cstr(xml_name).unwrap_or_default();
    let mut i = (*refs).len;
    while i > 0 {
        i -= 1;
        let r = *(*refs).pdata.add(i as usize) as *mut Ref;
        let path = cstr((*r).path).unwrap_or_default();
        let base = path.iter().rposition(|&c| c == b'/').map_or(path, |k| &path[k + 1..]);
        if base != name {
            continue;
        }
        match cstr((*r).text).and_then(|t| text_line(t, (*r).column, (*r).length)) {
            None => {
                gffi::g_ptr_array_remove_index(refs, i); // keeps the order
            }
            Some((text, column, length)) => {
                (*r).column = column;
                (*r).length = length;
                gffi::g_free((*r).text.cast());
                (*r).text = strdup(&text);
            }
        }
    }
}

/// The patterns of list (up to a NUL, as a C string)
fn globs(list: &[u8]) -> Option<PathGlobs> {
    PathGlobs::from_bytes(list.split(|&c| c == 0).next().unwrap_or_default())
}

unsafe extern "C" fn search_thread(_task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                   cancellable: *mut gio::GCancellable) {
    let s = &mut *(data as *mut Search);
    let mut f = Filter { include: globs(&s.scope.include), exclude: globs(&s.scope.exclude) };
    let fp: *mut Filter = &mut f;
    let xml_name = if s.area.is_null() { std::ptr::null() } else { (*s.area).xml_name };
    if vfs_is_remote(crate::glib::cstr(s.root).unwrap_or_default()) {
        // grep on the machine, the matches checked here
        let cancel: Option<gtk4::gio::Cancellable> = gtk4::glib::translate::from_glib_none(cancellable);
        let mut keep = |rel: &[u8]| {
            let rel = crate::glib::cstring(rel);
            keep_file(rel.as_ptr(), fp.cast()) != 0
        };
        let found = remote_search_files(cstr(s.root).unwrap_or_default(), cstr(s.query).unwrap_or_default(), &s.opts,
                                        s.scope.ignored, Some(&mut keep), cancel.as_ref(), &mut s.stats);
        match found {
            Ok((matches, cut)) => {
                s.refs = refs_array(matches);
                s.cut_remote = cut as Gboolean;
            }
            Err(error) => {
                s.cut_remote = 0;
                s.refs = refs_array(Vec::new());
                s.failed = Some(error.map_or(Vec::new(), |e| e.message().as_bytes().to_vec()));
            }
        }
        drop(f);
        if !xml_name.is_null() {
            only_xml_text(s.refs, xml_name);
        }
        return;
    }
    let files = code_index_some_files(s.root, s.scope.ignored as Gboolean, Some(keep_file), fp.cast(),
                                      TEXT_SEARCH_MAX_FILES, cancellable.cast(), &mut s.cut_files);
    drop(f);
    let paths: Vec<&[u8]> = crate::glib::ptr_array_items::<c_char>(files.cast())
        .iter()
        .map(|&p| cstr(p).unwrap_or_default())
        .collect();
    let cancel: Option<gtk4::gio::Cancellable> = gtk4::glib::translate::from_glib_none(cancellable);
    let matches = text_search_files(cstr(s.query).unwrap_or_default(), &s.opts, &paths, cancel.as_ref(), &mut s.stats);
    s.refs = refs_array(matches);
    gffi::g_ptr_array_unref(files.cast());
    if !xml_name.is_null() {
        only_xml_text(s.refs, xml_name);
    }
}

/// The matches as a GPtrArray of CodeReference (code_reference_free())
unsafe fn refs_array(matches: Vec<TextMatch>) -> *mut gffi::GPtrArray {
    let refs = gffi::g_ptr_array_new_with_free_func(Some(std::mem::transmute::<
        unsafe extern "C" fn(*mut CodeReference),
        unsafe extern "C" fn(gffi::gpointer),
    >(code_reference_free)));
    for m in matches {
        let r = gffi::g_malloc0(std::mem::size_of::<CodeReference>()) as *mut CodeReference;
        *r = CodeReference { path: strdup(&m.path), line: m.line, column: m.column, length: m.length, text: strdup(&m.text) };
        gffi::g_ptr_array_add(refs, r.cast());
    }
    refs
}

fn add_note(n: &mut Vec<u8>, note: &[u8]) {
    if !n.is_empty() {
        n.extend_from_slice(b", ");
    }
    n.extend_from_slice(note);
}

/// Why the search stopped early and what it skipped, or NULL
unsafe fn stop_note(s: &Search) -> *mut c_char {
    let mut n = Vec::new();
    if let Some(failed) = &s.failed {
        add_note(&mut n, &printf_s(CStr::from_ptr(tr_static("the remote machine could not be searched: %s")), failed));
    }
    if s.cut_remote != 0 {
        add_note(&mut n, cstr(tr_static("more lines found on the remote machine than read")).unwrap_or_default());
    }
    if s.cut_files != 0 {
        add_note(&mut n, &printf_u(CStr::from_ptr(tr_static("only the first %u files listed")), &[TEXT_SEARCH_MAX_FILES]));
    }
    if s.stats.stop == TEXT_SEARCH_MAX_RESULTS_HIT {
        add_note(&mut n, &printf_u(CStr::from_ptr(tr_static("stopped at %u results")), &[TEXT_SEARCH_MAX_RESULTS]));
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
    if n.is_empty() {
        null_mut()
    } else {
        strdup(&n)
    }
}

/// The options and the files searched, for the header of the Search tab
unsafe fn describe(opts: &TextSearchOptions, sc: &Scope) -> *mut c_char {
    let mut s = text_search_describe(Some(opts));
    // TRANSLATORS: items of the search description list, after the options
    if !sc.include.is_empty() {
        s.extend_from_slice(b", ");
        s.extend_from_slice(&printf_s(CStr::from_ptr(tr_static("in %s")), &sc.include));
    }
    if !sc.exclude.is_empty() {
        s.extend_from_slice(b", ");
        s.extend_from_slice(&printf_s(CStr::from_ptr(tr_static("not in %s")), &sc.exclude));
    }
    if sc.ignored {
        s.extend_from_slice(b", ");
        s.extend_from_slice(cstr(tr_static("ignored files too")).unwrap_or_default());
    }
    strdup(&s)
}

unsafe extern "C" fn search_done(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let s = &mut *(gio::g_task_get_task_data(res.cast()) as *mut Search);
    // Cancelled: a newer search replaced it, or its workspace was removed
    if gio::g_cancellable_is_cancelled(s.cancellable) != 0 {
        return;
    }
    let st = &mut *s.ws;
    if st.running == s.cancellable {
        gobject::g_object_unref(st.running.cast());
        st.running = null_mut();
    }
    let how = describe(&s.opts, &s.scope);
    let note = stop_note(s);
    let cur = current_ws(s.app);
    if !cur.is_null() && (*cur).search_state == (st as *mut WsSearch).cast() {
        code_refs_show_search(s.app, s.query, s.refs, s.root, how, note, s.area.cast());
    } else if !st.page.is_null() {
        code_refs_set_search(st.page, s.query, s.refs, s.root, how, note, s.area.cast()); // seen on return
    }
    gffi::g_free(note.cast());
    gffi::g_free(how.cast());
}

/// A search of the files under root; the scope is kept for the next project
/// search, not the fixed one of an area (the notes)
unsafe fn start_search(app: *mut AppData, root: *const c_char, query: &[u8], opts: &TextSearchOptions, scope: &Scope,
                       area: *const SearchArea) {
    let ws = current_ws(app);
    if ws.is_null() {
        return;
    }
    let st = &mut *ws_search(ws);
    if !st.running.is_null() {
        gio::g_cancellable_cancel(st.running);
        gobject::g_object_unref(st.running.cast());
        st.running = null_mut();
    }
    st.query = Some(query.to_vec());
    st.opts = *opts;
    if area.is_null() {
        st.scope = Scope { include: scope.include.clone(), exclude: scope.exclude.clone(), ignored: scope.ignored };
    }

    let s = Box::into_raw(Box::new(Search {
        app,
        ws: st,
        cancellable: gio::g_cancellable_new(),
        query: strdup(query),
        opts: *opts,
        scope: Scope { include: scope.include.clone(), exclude: scope.exclude.clone(), ignored: scope.ignored },
        root: gffi::g_strdup(root),
        area,
        refs: null_mut(),
        cut_files: FALSE,
        cut_remote: FALSE,
        failed: None,
        stats: TextSearchStats::default(),
    }));
    st.running = gobject::g_object_ref((*s).cancellable.cast()).cast();
    code_refs_show_searching(app, (*s).query, (*s).root);

    let task = gio::g_task_new(null_mut(), (*s).cancellable, Some(search_done), null_mut());
    gio::g_task_set_task_data(task, s.cast(), Some(search_free));
    gio::g_task_run_in_thread(task, Some(search_thread));
    gobject::g_object_unref(task.cast());
}

/// The selection of the current editor tab when it is on one line
unsafe fn selected_text(app: *mut AppData) -> Option<Vec<u8>> {
    let tab = editor_current_tab(app);
    if tab.is_null() || (*tab).buffer.is_null() {
        return None;
    }
    let mut a = std::mem::MaybeUninit::<gtk::GtkTextIter>::zeroed();
    let mut b = std::mem::MaybeUninit::<gtk::GtkTextIter>::zeroed();
    if gtk::gtk_text_buffer_get_selection_bounds((*tab).buffer.cast(), a.as_mut_ptr(), b.as_mut_ptr()) == 0 {
        return None;
    }
    let p = gtk::gtk_text_buffer_get_text((*tab).buffer.cast(), a.as_ptr(), b.as_ptr(), FALSE);
    let text = cstr(p).unwrap_or_default().to_vec();
    gffi::g_free(p.cast());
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
const OPTION_KEYS: [c_int; OPT_COUNT] = [gdk::GDK_KEY_m, gdk::GDK_KEY_w, gdk::GDK_KEY_r, gdk::GDK_KEY_l];

struct Prompt {
    app: *mut AppData,
    entry: *mut Widget,
    options: [*mut Widget; OPT_COUNT],
    error: *mut Widget, // why the regular expression is invalid
    include: *mut Widget,
    exclude: *mut Widget,
    ignored: *mut Widget,
    search: *mut Widget,
    root: *mut c_char,       // the folder searched
    area: *const SearchArea, // the notes (fixed scope, no file filters), else NULL
}

unsafe extern "C" fn prompt_free(data: *mut c_void) {
    let p = Box::from_raw(data as *mut Prompt);
    gffi::g_free(p.root.cast());
}

unsafe fn is_on(p: &Prompt, opt: usize) -> Gboolean {
    gtk::gtk_toggle_button_get_active(p.options[opt].cast())
}

unsafe fn prompt_options(p: &Prompt) -> TextSearchOptions {
    TextSearchOptions {
        match_case: is_on(p, OPT_CASE),
        whole_word: is_on(p, OPT_WORD),
        regex: is_on(p, OPT_REGEX),
        fuzzy: is_on(p, OPT_FUZZY),
    }
}

/// Why the text cannot be searched (an invalid regular expression), or NULL
unsafe fn prompt_error(p: &Prompt) -> *mut c_char {
    let o = prompt_options(p);
    let text = cstr(gtk::gtk_editable_get_text(p.entry.cast())).unwrap_or_default();
    text_search_check(text, &o).map_or(null_mut(), |why| strdup(&why))
}

unsafe fn update_prompt(p: &Prompt) {
    gtk::gtk_widget_set_sensitive(p.options[OPT_WORD], (is_on(p, OPT_FUZZY) == 0) as Gboolean);
    let why = prompt_error(p);
    gtk::gtk_label_set_text(p.error.cast(), if why.is_null() { c"".as_ptr() } else { why });
    gtk::gtk_widget_set_visible(p.error, (!why.is_null()) as Gboolean);
    if !why.is_null() {
        gtk::gtk_widget_add_css_class(p.entry, c"error".as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class(p.entry, c"error".as_ptr());
    }
    gtk::gtk_widget_set_sensitive(p.search, why.is_null() as Gboolean);
    gffi::g_free(why.cast());
}

unsafe extern "C" fn on_entry_changed(_editable: *mut gtk::GtkEditable, data: *mut c_void) {
    update_prompt(&*(data as *const Prompt));
}

/// Regex and letters in order exclude each other
unsafe extern "C" fn on_option_toggled(button: *mut gtk::GtkToggleButton, data: *mut c_void) {
    let p = &*(data as *const Prompt);
    if gtk::gtk_toggle_button_get_active(button) != 0 {
        if button.cast() == p.options[OPT_REGEX] {
            gtk::gtk_toggle_button_set_active(p.options[OPT_FUZZY].cast(), FALSE);
        } else if button.cast() == p.options[OPT_FUZZY] {
            gtk::gtk_toggle_button_set_active(p.options[OPT_REGEX].cast(), FALSE);
        }
    }
    update_prompt(p);
}

/// Alt+M / W / R / L: the option buttons (they show no mnemonic)
unsafe extern "C" fn on_key_pressed(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                    state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let p = &*(data as *const Prompt);
    if (state & (gdk::GDK_ALT_MASK | gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK | gdk::GDK_SUPER_MASK))
        != gdk::GDK_ALT_MASK
    {
        return FALSE;
    }
    let key = gdk::gdk_keyval_to_lower(keyval);
    for (i, &k) in OPTION_KEYS.iter().enumerate() {
        if key == k as c_uint {
            if gtk::gtk_widget_get_sensitive(p.options[i]) != 0 {
                gtk::gtk_toggle_button_set_active(p.options[i].cast(), (is_on(p, i) == 0) as Gboolean);
            }
            return TRUE;
        }
    }
    FALSE
}

unsafe extern "C" fn on_response(dialog: *mut c_void, response: c_int, data: *mut c_void) {
    let p = &*(data as *const Prompt);
    if response == RESPONSE_SEARCH {
        let why = prompt_error(p);
        gffi::g_free(why.cast());
        if !why.is_null() {
            return; // the error stays shown
        }
    }
    let query = if response == RESPONSE_SEARCH {
        Some(cstr(gtk::gtk_editable_get_text(p.entry.cast())).unwrap_or_default().to_vec())
    } else {
        None
    };
    let opts = prompt_options(p);
    let area = p.area;
    let scope = if !area.is_null() {
        // every file but the area's exclusions (the notes folder may sit in
        // a git repository of dotfiles: ignored files too)
        Scope { include: Vec::new(), exclude: cstr((*area).exclude).unwrap_or_default().to_vec(), ignored: true }
    } else {
        Scope {
            include: cstr(gtk::gtk_editable_get_text(p.include.cast())).unwrap_or_default().to_vec(),
            exclude: cstr(gtk::gtk_editable_get_text(p.exclude.cast())).unwrap_or_default().to_vec(),
            ignored: gtk::gtk_check_button_get_active(p.ignored.cast()) != 0,
        }
    };
    let app = p.app;
    let root = gffi::g_strdup(p.root);
    app_dialog_destroy(dialog); // frees p
    if let Some(q) = query.filter(|q| !q.is_empty()) {
        start_search(app, root, &q, &opts, &scope, area);
    }
    gffi::g_free(root.cast());
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

type ToggleHandler = unsafe extern "C" fn(*mut gtk::GtkToggleButton, *mut c_void);
type ChangedHandler = unsafe extern "C" fn(*mut gtk::GtkEditable, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType,
                                       *mut c_void) -> Gboolean;
type ResponseHandler = unsafe extern "C" fn(*mut c_void, c_int, *mut c_void);

unsafe fn option_new(p: *mut Prompt, opt: usize, label: &CStr, tooltip: *const c_char, active: Gboolean) -> *mut Widget {
    let b = gtk::gtk_toggle_button_new_with_label(label.as_ptr());
    gtk::gtk_widget_set_tooltip_text(b, tooltip);
    gtk::gtk_widget_set_focus_on_click(b, FALSE);
    gtk::gtk_toggle_button_set_active(b.cast(), active);
    connect(b.cast(), c"toggled", std::mem::transmute::<ToggleHandler, unsafe extern "C" fn()>(on_option_toggled),
            p.cast());
    (*p).options[opt] = b;
    b
}

/// "Files to include" / "exclude": a label with a mnemonic and its entry
unsafe fn filter_row(grid: *mut gtk::GtkGrid, row: c_int, label: *const c_char, placeholder: *const c_char,
                     tooltip: *const c_char, text: &[u8]) -> *mut Widget {
    let l = gtk::gtk_label_new_with_mnemonic(label);
    gtk::gtk_label_set_xalign(l.cast(), 0.0);
    let e = gtk::gtk_entry_new();
    gtk::gtk_widget_set_hexpand(e, TRUE);
    gtk::gtk_entry_set_placeholder_text(e.cast(), placeholder);
    gtk::gtk_entry_set_activates_default(e.cast(), TRUE);
    gtk::gtk_widget_set_tooltip_text(e, tooltip);
    let t = strdup(text);
    gtk::gtk_editable_set_text(e.cast(), t);
    gffi::g_free(t.cast());
    gtk::gtk_label_set_mnemonic_widget(l.cast(), e);
    gtk::gtk_grid_attach(grid, l, 0, row, 1, 1);
    gtk::gtk_grid_attach(grid, e, 1, row, 1, 1);
    e
}

fn globs_tooltip() -> *const c_char {
    tr_static("Patterns separated by commas: *.c (a name at any depth), src/ui (from the project root), build/ (folders \
               only)")
}

/// The prompt for a search of the files under root (owned): the project's,
/// or the notes' (area)
unsafe fn show_prompt(app: *mut AppData, root: *mut c_char, area: *const SearchArea) {
    let notes = !area.is_null();
    let last = &*ws_search(current_ws(app));
    let pp = Box::into_raw(Box::new(Prompt {
        app,
        entry: null_mut(),
        options: [null_mut(); OPT_COUNT],
        error: null_mut(),
        include: null_mut(),
        exclude: null_mut(),
        ignored: null_mut(),
        search: null_mut(),
        root,
        area,
    }));
    let p = &mut *pp;
    let dlg = app_dialog_new_empty(if notes { tr_static("Search in Notes") } else { tr_static("Search in Files") },
                                   (*app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    p.search = app_dialog_add_button(dlg.cast(), tr_static("_Search"), RESPONSE_SEARCH);
    gtk::gtk_widget_add_css_class(p.search, c"suggested-action".as_ptr());
    app_dialog_set_default_response(dlg.cast(), RESPONSE_SEARCH);
    app_dialog_set_width(dlg.cast(), 560);

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    gtk::gtk_widget_set_margin_top(bx, 14);
    gtk::gtk_widget_set_margin_bottom(bx, 14);
    gtk::gtk_widget_set_margin_start(bx, 16);
    gtk::gtk_widget_set_margin_end(bx, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), bx);

    // The text and the option buttons on its right
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    p.entry = gtk::gtk_entry_new();
    gtk::gtk_widget_set_hexpand(p.entry, TRUE);
    gtk::gtk_entry_set_placeholder_text(p.entry.cast(), tr_static("Text to find"));
    gtk::gtk_entry_set_activates_default(p.entry.cast(), TRUE);
    let initial = selected_text(app).or_else(|| last.query.clone()).unwrap_or_default();
    let t = strdup(&initial);
    gtk::gtk_editable_set_text(p.entry.cast(), t);
    gffi::g_free(t.cast());
    gtk::gtk_box_append(row.cast(), p.entry);
    let toggles = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(toggles, c"linked".as_ptr());
    gtk::gtk_box_append(toggles.cast(),
                        option_new(pp, OPT_CASE, c"Aa", tr_static("Match Case (Alt+M)"), last.opts.match_case));
    gtk::gtk_box_append(toggles.cast(),
                        option_new(pp, OPT_WORD, c"ab", tr_static("Whole Word (Alt+W)"), last.opts.whole_word));
    gtk::gtk_box_append(toggles.cast(),
                        option_new(pp, OPT_REGEX, c".*", tr_static("Regular Expression, PCRE Syntax (Alt+R)"),
                                   last.opts.regex));
    gtk::gtk_box_append(toggles.cast(),
                        option_new(pp, OPT_FUZZY, c"a\xe2\x80\xa6z",
                                   tr_static("Letters in Order, Not Next to Each Other: edvim Finds editor_vim (Alt+L)"),
                                   last.opts.fuzzy));
    gtk::gtk_box_append(row.cast(), toggles);
    gtk::gtk_box_append(bx.cast(), row);

    p.error = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_widget_add_css_class(p.error, c"error".as_ptr());
    gtk::gtk_label_set_xalign(p.error.cast(), 0.0);
    gtk::gtk_label_set_wrap(p.error.cast(), TRUE);
    gtk::gtk_widget_set_visible(p.error, FALSE);
    gtk::gtk_box_append(bx.cast(), p.error);

    // The files searched (the notes: all of them)
    let grid = gtk::gtk_grid_new();
    gtk::gtk_grid_set_row_spacing(grid.cast(), 6);
    gtk::gtk_grid_set_column_spacing(grid.cast(), 10);
    gtk::gtk_widget_set_margin_top(grid, 4);
    p.include = filter_row(grid.cast(), 0, tr_static("Files to i_nclude"), tr_static("*.c, src/ (empty: every file)"),
                           globs_tooltip(), &last.scope.include);
    p.exclude = filter_row(grid.cast(), 1, tr_static("Files to e_xclude"), tr_static("tests/, *.min.js"),
                           globs_tooltip(), &last.scope.exclude);
    gtk::gtk_box_append(bx.cast(), grid);
    p.ignored = gtk::gtk_check_button_new_with_mnemonic(tr_static("Include _ignored files"));
    gtk::gtk_widget_set_tooltip_text(p.ignored,
                                     tr_static("Also the files git ignores (.gitignore); outside git, hidden and build folders"));
    gtk::gtk_check_button_set_active(p.ignored.cast(), last.scope.ignored as Gboolean);
    gtk::gtk_box_append(bx.cast(), p.ignored);
    gtk::gtk_widget_set_visible(grid, (!notes) as Gboolean);
    gtk::gtk_widget_set_visible(p.ignored, (!notes) as Gboolean);

    let root_b = cstr(root).unwrap_or_default();
    let where_ = if notes {
        printf_s(CStr::from_ptr(tr_static("In the notes (%s)")), root_b)
    } else {
        printf_s(CStr::from_ptr(tr_static("In the files of %s")), root_b)
    };
    let w = strdup(&where_);
    let note = gtk::gtk_label_new(w);
    gffi::g_free(w.cast());
    gtk::gtk_widget_add_css_class(note, c"dim-label".as_ptr());
    gtk::gtk_label_set_xalign(note.cast(), 0.0);
    gtk::gtk_label_set_wrap(note.cast(), TRUE);
    gtk::gtk_box_append(bx.cast(), note);

    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_key_pressed),
            pp.cast());
    gtk::gtk_widget_add_controller(dlg, keys);

    connect(p.entry.cast(), c"changed",
            std::mem::transmute::<ChangedHandler, unsafe extern "C" fn()>(on_entry_changed), pp.cast());
    connect(dlg.cast(), c"response", std::mem::transmute::<ResponseHandler, unsafe extern "C" fn()>(on_response),
            pp.cast());
    gobject::g_object_set_data_full(dlg.cast(), c"prompt".as_ptr(), pp.cast(), Some(prompt_free));
    update_prompt(p);
    app_dialog_present(dlg.cast());
    gtk::gtk_widget_grab_focus(p.entry);
    gtk::gtk_editable_select_region(p.entry.cast(), 0, -1);
}

unsafe fn can_prompt(app: *mut AppData) -> bool {
    !app.is_null() && !(*app).window.is_null() && app_dialog_is_open((*app).window) == 0 && !current_ws(app).is_null()
}

pub unsafe extern "C" fn project_search_show(app: *mut AppData) {
    if !can_prompt(app) || (*app).base_dir.is_null() {
        return;
    }
    show_prompt(app, code_index_project_root((*app).base_dir), std::ptr::null());
}

pub unsafe extern "C" fn project_search_show_notes(app: *mut AppData, notes_root: *const c_char, area: *const SearchArea) {
    if !can_prompt(app) || notes_root.is_null() || area.is_null() {
        return;
    }
    show_prompt(app, gffi::g_strdup(notes_root), area);
}

pub unsafe extern "C" fn project_search_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    let page = code_refs_detach_search(app);
    if page.is_null() {
        return;
    }
    let st = &mut *ws_search(ws);
    if !st.page.is_null() {
        gobject::g_object_unref(st.page.cast());
    }
    st.page = page;
}

pub unsafe extern "C" fn project_search_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    let st = (*ws).search_state as *mut WsSearch;
    if st.is_null() || (*st).page.is_null() {
        return;
    }
    code_refs_attach_search(app, (*st).page);
    (*st).page = null_mut();
}

pub unsafe extern "C" fn project_search_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if ws == current_ws(app) {
        let page = code_refs_detach_search(app);
        if !page.is_null() {
            gobject::g_object_unref(page.cast());
        }
    }
    let st = (*ws).search_state as *mut WsSearch;
    if st.is_null() {
        return;
    }
    let st = Box::from_raw(st);
    if !st.running.is_null() {
        gio::g_cancellable_cancel(st.running); // its end finds it cancelled
        gobject::g_object_unref(st.running.cast());
    }
    if !st.page.is_null() {
        gobject::g_object_unref(st.page.cast());
    }
    (*ws).search_state = null_mut();
}

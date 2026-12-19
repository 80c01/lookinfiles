//! Language servers for code navigation (code/code_intel.rs,
//! docs/code-nav.md): one server per project and command (lsp.ini, read
//! once per session), started when a tab of its language needs it, sent
//! the open tabs before each request; the answers' columns converted to
//! byte indexes with the line's text (its open tab, else the file); the
//! diagnostics it publishes stored (code_diag), the edits it asks for
//! applied (code_edits); the built-in checker (code_lint) on files with no
//! server; the status bar's server label.

use crate::formats::json_view::JsonValue;
use crate::code::code_diag::{code_diag_apply_buffer, code_diag_count, code_diag_file, code_diag_forget, code_diag_known,
                             code_diag_store};
use crate::code::code_edits::code_edits_apply;
use crate::code::code_index::code_index_project_root;
use crate::code::code_lint::{code_lint_check, code_lint_source_name};
use crate::code::code_symbol::code_lang_from_name;
use crate::code::lsp_actions::{lsp_params_code_action, lsp_params_execute_command, lsp_params_formatting,
                               lsp_params_range_formatting, lsp_parse_apply_edit, lsp_parse_code_action,
                               lsp_parse_code_actions, lsp_parse_text_edits, LspCodeAction};
use crate::code::lsp_client::{
    lsp_client_cancel, lsp_client_close_document, lsp_client_free, lsp_client_get_capabilities, lsp_client_get_documents,
    lsp_client_get_name, lsp_client_get_state, lsp_client_new, lsp_client_new_mapped, lsp_client_request,
    lsp_client_set_notify_func, lsp_client_set_request_func, lsp_client_sync_document, LspClient,
};
use crate::code::lsp_config::{lsp_config_command, lsp_config_command_lines, lsp_config_launch_script};
use crate::code::lsp_protocol::{
    lsp_byte_to_column, lsp_column_to_byte, lsp_params_completion, lsp_params_document, lsp_params_position,
    lsp_params_rename, lsp_params_workspace_symbol, lsp_parse_completions, lsp_parse_diagnostics, lsp_parse_hover,
    lsp_parse_locations, lsp_parse_prepare_rename, lsp_parse_signature_help, lsp_parse_symbols, lsp_parse_workspace_edit,
    LspCapabilities, LspCompletionList, LspDiagnostic, LspLocation, LspMessage, LspSignature, LspSymbol, LspTextEdit,
    LspWorkspaceEdit,
};
use crate::core::app_events::{app_emit, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::{vfs_command_argv, vfs_is_remote, vfs_mount_of, vfs_remote_absolute};
use crate::core::ssh_session::ssh_session_quote;
use crate::editor::editor::editor_find_tab;
use crate::gettext::{tr, tr_static};
use crate::git::git_state::{git_state_covers, git_state_root, GitState};
use crate::glib::{canonicalize_filename, cstr, cstring, strdup, Gboolean, FALSE, TRUE};
use gtk4::glib::ffi as gffi;
use gtk4::glib::translate::{from_glib_full, from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::rc::{Rc, Weak};
use std::time::Duration;

/// CodeIntelWhen
pub const CODE_INTEL_START: c_int = 0;
pub const CODE_INTEL_RUNNING: c_int = 1;
pub const CODE_INTEL_READY: c_int = 2;
/// CodeIntelFeature
pub const CODE_INTEL_FORMAT: c_int = 0;
pub const CODE_INTEL_FORMAT_RANGE: c_int = 1;
pub const CODE_INTEL_CODE_ACTIONS: c_int = 2;

/// Called with the locations (None: no answer); dropped unanswered when the
/// tab closes or the request fails
pub type CodeIntelLocationsFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&[LspLocation]>)>;
/// Called with the hover text in Markdown (None: no answer or nothing);
/// dropped unanswered when the tab closes or the request fails
pub type CodeIntelTextFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&CStr>)>;
/// Called with the signature (None: no answer or none); dropped unanswered
pub type CodeIntelSignatureFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&LspSignature>)>;
/// Called with the symbols (None: no answer); dropped unanswered when the
/// tab closes or the server goes
pub type CodeIntelSymbolsFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&[LspSymbol]>)>;
/// Called with the completions (None: no answer); dropped unanswered
pub type CodeIntelCompletionFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&LspCompletionList>)>;
/// Called with whether the symbol can be renamed, its placeholder and its
/// range (byte columns; -1 when unknown); dropped unanswered when the tab
/// closes or the request fails
pub type CodeIntelPrepareRenameFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, PrepareRenameAnswer<'_>)>;
/// Called with the edit (None: no answer); dropped unanswered
pub type CodeIntelWorkspaceEditFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&LspWorkspaceEdit>)>;

/// The answer to textDocument/prepareRename
pub struct PrepareRenameAnswer<'a> {
    pub ok: bool,
    pub placeholder: Option<&'a CStr>,
    pub start_line: c_int,
    pub start_col: c_int,
    pub end_line: c_int,
    pub end_col: c_int,
}
/// Called with whether the server answered, its edits and whether it
/// counts bytes; dropped unanswered when the tab closes or the request
/// fails (the same for the two below)
pub type CodeIntelEditsFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, bool, Option<&[LspTextEdit]>, bool)>;
/// Called with the actions (None: no answer) and whether the server counts
/// bytes
pub type CodeIntelActionsFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&[LspCodeAction]>, bool)>;
/// Called with the resolved action (None: no answer) and whether the
/// server counts bytes
pub type CodeIntelActionFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&LspCodeAction>, bool)>;
/// Called with the raw result of code_intel_request_with() (None: no
/// answer or an error) and whether the server counts bytes; dropped
/// unanswered when the tab closes or the server goes
pub type CodeIntelResultFn = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&JsonValue>, bool)>;

const RESTART_DELAY_US: i64 = 60 * 1_000_000;
const SYNC_DELAY_MS: u64 = 600;
const SYNC_TIMER_KEY: &str = "code-intel-sync";
/// EDITOR_MODE_ORGMODE
const MODE_ORGMODE: c_int = 3;
/// CODE_LANG_NONE
const LANG_NONE: c_int = 0;
// LspClientState
const CLIENT_STARTING: c_int = 0;
const CLIENT_READY: c_int = 1;
const CLIENT_FAILED: c_int = 2;

/// Why a remote server does not start, in LOOKINFILES_SSH_LOG
#[cfg(have_libssh)]
fn remote_trace(text: impl FnOnce() -> String) {
    use crate::core::ssh_trace::{ssh_trace_enabled, ssh_trace_text};
    if ssh_trace_enabled() != 0 {
        let line = crate::glib::cstring(text().as_bytes());
        // SAFETY: a C string
        unsafe { ssh_trace_text(line.as_ptr()) };
    }
}

#[cfg(not(have_libssh))]
fn remote_trace(_text: impl FnOnce() -> String) {}

struct Server {
    client: *mut LspClient,
    name: Vec<u8>,  // program name, until the server says its own
    failed_at: i64, // monotonic time of the failure, 0 when running
}

impl Drop for Server {
    fn drop(&mut self) {
        // SAFETY: the server's own client (or NULL), freed once
        unsafe { lsp_client_free(self.client) };
    }
}

/// A command: its words (argv here, or the command lines tried on a remote
/// machine); None: none configured
type Command = Option<Vec<CString>>;

#[derive(Default)]
struct CodeIntel {
    servers: HashMap<Vec<u8>, Box<Server>>,     // "root\ncommand" -> Server (boxed: pointers to it stay valid)
    commands: HashMap<c_int, Command>,          // CodeLang -> argv
    remote_commands: HashMap<c_int, Command>,   // CodeLang -> command lines tried on a remote machine
    remote_roots: HashMap<Vec<u8>, CString>,    // a machine's folder seen here -> its absolute path there
}

enum Func {
    Locations(CodeIntelLocationsFunc),
    Hover(CodeIntelTextFunc),
    Signature(CodeIntelSignatureFunc),
    Symbols(CodeIntelSymbolsFunc),
    Completion(CodeIntelCompletionFunc),
    PrepareRename(CodeIntelPrepareRenameFunc),
    Rename(CodeIntelWorkspaceEditFunc),
    TextEdits(CodeIntelEditsFunc),
    CodeActions(CodeIntelActionsFunc),
    CodeAction(CodeIntelActionFunc),
    Result(CodeIntelResultFn), // code_intel_request_with(): the raw result
    None,
}

struct Request {
    app: *mut AppData,
    tab: *mut EditorTab,
    func: Func,
}

/// A NULL-terminated vector of words, borrowing them
fn argv_of(words: &[CString]) -> Vec<*mut c_char> {
    words.iter().map(|w| w.as_ptr().cast_mut()).chain(std::iter::once(null_mut())).collect()
}

unsafe fn intel_of<'a>(app: *mut AppData) -> &'a mut CodeIntel {
    if (*app).code_intel.is_null() {
        (*app).code_intel = Box::into_raw(Box::<CodeIntel>::default()).cast();
    }
    &mut *((*app).code_intel as *mut CodeIntel)
}

/// The path of a tab
unsafe fn tab_path<'a>(tab: *mut EditorTab) -> Option<&'a [u8]> {
    if tab.is_null() { None } else { cstr((*tab).path) }
}

/// The open tabs
unsafe fn editors(app: *mut AppData) -> Vec<*mut EditorTab> {
    let mut out = Vec::new();
    let mut l: *mut gffi::GList = (*app).editors.cast();
    while !l.is_null() {
        out.push((*l).data as *mut EditorTab);
        l = (*l).next;
    }
    out
}

unsafe fn tab_lang(tab: *mut EditorTab) -> c_int {
    match tab_path(tab) {
        Some(path) if (*tab).mode != MODE_ORGMODE => code_lang_from_name(path),
        _ => LANG_NONE,
    }
}

/// The path of lsp.ini (app_config_path()/lsp.ini)
fn lsp_ini() -> Vec<u8> {
    let mut path = crate::glib::path_bytes(&crate::core::app_paths::app_config_path()).into_owned();
    while path.len() > 1 && path.ends_with(b"/") {
        path.pop();
    }
    if !path.is_empty() && !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(b"lsp.ini");
    path
}

/// The value of lang in table (looked up once per session with read)
fn cached(table: &mut HashMap<c_int, Command>, lang: c_int, read: fn(c_int, Option<&[u8]>) -> Option<Vec<Vec<u8>>>)
          -> Command {
    table.entry(lang)
         .or_insert_with(|| read(lang, Some(&lsp_ini())).map(|a| a.iter().map(|w| cstring(w)).collect()))
         .clone()
}

/// The commands of tab's language: argv here, the command lines to try on
/// a remote machine
unsafe fn commands_for(ci: &mut CodeIntel, tab: *mut EditorTab) -> Command {
    let lang = tab_lang(tab);
    if lang == LANG_NONE {
        return None;
    }
    if vfs_is_remote(tab_path(tab).unwrap_or_default()) {
        cached(&mut ci.remote_commands, lang, lsp_config_command_lines)
    } else {
        cached(&mut ci.commands, lang, lsp_config_command)
    }
}

/// The project of a remote machine's file: the repository the explorer read
/// there (git status), else its folder
unsafe fn remote_project_root(tab: *mut EditorTab) -> Vec<u8> {
    let git: *const GitState = if (*tab).app.is_null() { null() } else { (*(*tab).app).git_state as *const GitState };
    if git_state_covers(git, (*tab).path) != 0 {
        return cstr(git_state_root(git)).unwrap_or(b"(null)").to_vec();
    }
    let path = tab_path(tab).unwrap_or_default();
    crate::glib::dirname(path)
}

unsafe fn tab_alive(app: *mut AppData, tab: *mut EditorTab) -> bool {
    !tab.is_null() && editors(app).contains(&tab)
}

unsafe extern "C" fn on_server_state(_client: *mut LspClient, _state: c_int, data: *mut c_void) {
    // The status bar shows the server and its state
    app_emit(data.cast(), APP_EVENT_STATUS_CHANGED);
}

/// The server of a tab: its key "root\ncommand", its command and its root
struct ServerKey {
    key: Vec<u8>,
    argv: Vec<CString>,
    root: Vec<u8>,
}

/// Server key of a tab, None without server
unsafe fn server_key(ci: &mut CodeIntel, tab: *mut EditorTab) -> Option<ServerKey> {
    let argv = commands_for(ci, tab)?;
    let path = tab_path(tab).unwrap_or_default();
    let root = if vfs_is_remote(path) { remote_project_root(tab) } else { code_index_project_root(path)? };
    let mut key = root.clone();
    key.push(b'\n');
    key.extend_from_slice(&argv.iter().map(|w| w.to_bytes()).collect::<Vec<_>>().join(&b' '));
    Some(ServerKey { key, argv, root })
}

/// The message of a GError taken (owned) or "-" without one
unsafe fn error_message(error: *mut c_void) -> Option<String> {
    (!error.is_null()).then(|| {
        let e: glib::Error = from_glib_full(error as *mut gffi::GError);
        e.message().to_string()
    })
}

/// A server on a remote machine for the project at root: the first of the
/// command lines installed there, run through ssh in a login shell (its
/// PATH: ~/.local/bin...), the paths of the messages mapped between the
/// machine's folder here and there. NULL when it cannot start.
unsafe fn start_remote(ci: &mut CodeIntel, lines: &[CString], root: &[u8], app: *mut AppData) -> *mut LspClient {
    let Some(mount) = vfs_mount_of(root) else {
        remote_trace(|| "lsp: the project is on no mounted machine".into());
        return null_mut();
    };
    let mount = cstring(&mount);
    if !ci.remote_roots.contains_key(mount.to_bytes()) {
        let mut error: *mut c_void = null_mut();
        let abs = vfs_remote_absolute(mount.as_ptr(), null_mut(), &mut error); // one round trip, once per machine
        let msg = error_message(error);
        if abs.is_null() {
            remote_trace(|| format!("lsp: the machine's folder is unknown: {}", msg.as_deref().unwrap_or("-")));
            return null_mut();
        }
        let abs = cstring(&crate::glib::take(abs).unwrap_or_default());
        ci.remote_roots.insert(mount.to_bytes().to_vec(), abs);
    }
    let there = &ci.remote_roots[mount.to_bytes()];
    let script = lsp_config_launch_script(&lines.iter().map(|l| l.to_bytes()).collect::<Vec<_>>());
    let mut command = b"exec \"${SHELL:-/bin/sh}\" -lc ".to_vec();
    command.extend_from_slice(&ssh_session_quote(&script));
    let command = cstring(&command);
    let root = cstring(root);
    let mut error: *mut c_void = null_mut();
    let argv = vfs_command_argv(root.as_ptr(), command.as_ptr(), &mut error);
    let msg = error_message(error);
    remote_trace(|| {
        let msg = msg.map_or_else(String::new, |m| format!(": {m}"));
        format!("lsp: starting a remote server ({} command lines){msg}", lines.len())
    });
    let mut client = null_mut();
    if !argv.is_null() {
        gffi::g_ptr_array_add(argv.cast(), null_mut());
        client = lsp_client_new_mapped((*argv).pdata.cast(), root.as_ptr(), mount.as_ptr(), there.as_ptr(),
                                       Some(on_server_state), app.cast(), null_mut());
        gffi::g_ptr_array_unref(argv.cast());
    }
    client
}

/// The server of a tab, started when needed (start); NULL when none runs
unsafe fn server_for(app: *mut AppData, tab: *mut EditorTab, start: bool) -> *mut Server {
    let ci = intel_of(app);
    let Some(ServerKey { key, argv, root }) = server_key(ci, tab) else {
        if start && vfs_is_remote(tab_path(tab).unwrap_or_default()) {
            let lang = tab_lang(tab);
            remote_trace(|| format!("lsp: no server for this remote file (language {lang})"));
        }
        return null_mut();
    };
    if let Some(s) = ci.servers.get_mut(&key) {
        if lsp_client_get_state(s.client) == CLIENT_FAILED {
            if s.failed_at == 0 {
                s.failed_at = glib::monotonic_time();
            }
            if !start || glib::monotonic_time() - s.failed_at < RESTART_DELAY_US {
                return null_mut();
            }
            // Try again after a while (the server may have been installed / fixed)
            ci.servers.remove(&key);
        }
    }
    if !ci.servers.contains_key(&key) && start {
        let remote_root = vfs_is_remote(&root);
        if vfs_is_remote(tab_path(tab).unwrap_or_default()) && !remote_root {
            remote_trace(|| "lsp: the project of a remote file is not on its machine".into());
        }
        let client = if remote_root {
            start_remote(ci, &argv, &root, app)
        } else {
            let root = cstring(&root);
            lsp_client_new(argv_of(&argv).as_mut_ptr(), root.as_ptr(), Some(on_server_state), app.cast(), null_mut())
        };
        lsp_client_set_notify_func(client, Some(on_server_notify), app.cast());
        lsp_client_set_request_func(client, Some(on_server_request), app.cast());
        // a remote command line: its program is its first word
        let first = argv.first().map_or(&b""[..], |w| w.to_bytes());
        let program = if remote_root { first.split(|&b| b == b' ').next().unwrap_or_default() } else { first };
        let name = crate::glib::basename(program).to_vec();
        let failed_at = if client.is_null() { glib::monotonic_time() } else { 0 };
        ci.servers.insert(key.clone(), Box::new(Server { client, name, failed_at }));
        app_emit(app, APP_EVENT_STATUS_CHANGED);
    }
    // app_emit may have shut the servers down: look again
    match intel_of(app).servers.get_mut(&key) {
        Some(s) if !s.client.is_null() => &mut **s,
        _ => null_mut(),
    }
}

/// The text buffer of a tab
unsafe fn tab_buffer(tab: *mut EditorTab) -> gtk4::TextBuffer {
    from_glib_none((*tab).buffer)
}

fn buffer_text(buffer: &gtk4::TextBuffer) -> Vec<u8> {
    let (s, e) = buffer.bounds();
    buffer.text(&s, &e, true).as_bytes().to_vec()
}

fn canonical(path: &[u8]) -> Vec<u8> {
    canonicalize_filename(path, None)
}

/// Send the open tabs served by this server; drop documents closed since
unsafe fn sync_documents(app: *mut AppData, s: *mut Server, origin: *mut EditorTab) {
    let ci = intel_of(app);
    let origin_key = server_key(ci, origin).map(|k| k.key);
    let mut open: HashSet<Vec<u8>> = HashSet::new();
    // origin may not be in the list yet (a tab being built)
    let mut tabs = editors(app);
    if !tabs.contains(&origin) {
        tabs.insert(0, origin);
    }
    for t in tabs {
        if t.is_null() || (*t).path.is_null() || (*t).buffer.is_null() {
            continue;
        }
        if t == origin || server_key(intel_of(app), t).map(|k| k.key) == origin_key {
            let path = cstring(&canonical(tab_path(t).unwrap_or_default()));
            let text = cstring(&buffer_text(&tab_buffer(t)));
            lsp_client_sync_document((*s).client, path.as_ptr(), text.as_ptr());
            open.insert(path.into_bytes());
        }
    }
    let docs = lsp_client_get_documents((*s).client) as *mut gffi::GList;
    let mut closed: Vec<CString> = Vec::new();
    let mut l = docs;
    while !l.is_null() {
        let doc = CStr::from_ptr((*l).data as *const c_char);
        if !open.contains(doc.to_bytes()) {
            closed.push(doc.to_owned());
        }
        l = (*l).next;
    }
    gffi::g_list_free(docs);
    for path in closed {
        lsp_client_close_document((*s).client, path.as_ptr());
    }
}

/// Text of a line of path: from its open tab, else from the file
unsafe fn line_text(app: *mut AppData, path: &[u8], line: c_int) -> Vec<u8> {
    let t = editor_find_tab(app, cstring(path).as_ptr());
    if !t.is_null() && !(*t).buffer.is_null() {
        let buffer = tab_buffer(t);
        if line < 0 || line >= buffer.line_count() {
            return Vec::new();
        }
        let Some(s) = buffer.iter_at_line(line) else { return Vec::new() };
        let mut e = s;
        if !e.ends_line() {
            e.forward_to_line_end();
        }
        return buffer.slice(&s, &e, true).as_bytes().to_vec();
    }
    let Ok(bytes) = std::fs::read(crate::glib::path_from_bytes(path)) else { return Vec::new() };
    let len = bytes.len();
    let mut p = 0;
    let mut i = 0;
    while i < line && p < len {
        p = match bytes[p..].iter().position(|&b| b == b'\n') {
            Some(n) => p + n + 1,
            None => len,
        };
        i += 1;
    }
    let end = bytes[p..].iter().position(|&b| b == b'\n').map_or(len, |n| p + n);
    bytes[p..end].to_vec()
}

/// A server column converted to a byte index of line in path
unsafe fn to_byte(app: *mut AppData, path: &[u8], line: c_int, column: c_int, utf8: bool) -> c_int {
    let bytes = line_text(app, path, line);
    let mut index = lsp_column_to_byte(&bytes, column, utf8);
    // A server counting bytes may give one inside a character: its start
    // (the C kept it; tags or a cursor put there are an assertion of GTK,
    // the program aborted: the diagnostics' tags)
    while index > 0 && (index as usize) < bytes.len() && (bytes[index as usize] & 0xC0) == 0x80 {
        index -= 1;
    }
    index
}

unsafe fn utf8_positions(client: *mut LspClient) -> bool {
    lsp_client_get_capabilities(client).is_some_and(|c| c.utf8_positions)
}

unsafe extern "C" fn on_answer(client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) {
    let r = &mut *(data as *mut Request);
    let app = r.app;
    if !tab_alive(app, r.tab) {
        return;
    }
    let utf8 = utf8_positions(client);
    let answered = !msg.is_null();
    let result = if answered { (*msg).result() } else { None };
    let tab_canon = || canonical(tab_path(r.tab).unwrap_or_default());
    match std::mem::replace(&mut r.func, Func::None) {
        Func::Locations(f) => {
            let mut locs = answered.then(|| lsp_parse_locations(result));
            for loc in locs.iter_mut().flatten() {
                loc.column = to_byte(app, loc.path.to_bytes(), loc.line, loc.column, utf8);
            }
            f(app, r.tab, locs.as_deref());
        }
        Func::Hover(f) => {
            let text = if answered { lsp_parse_hover(result) } else { None };
            f(app, r.tab, text.as_deref());
        }
        Func::Signature(f) => {
            let sig = if answered { lsp_parse_signature_help(result) } else { None };
            f(app, r.tab, sig.as_ref());
        }
        Func::Symbols(f) => {
            let mut syms = answered.then(|| lsp_parse_symbols(result));
            let path = tab_canon();
            for s in syms.iter_mut().flatten() {
                let p = s.path.as_ref().map_or(&path[..], |p| p.to_bytes());
                s.column = to_byte(app, p, s.line, s.column, utf8);
            }
            f(app, r.tab, syms.as_deref());
        }
        Func::Completion(f) => {
            let mut cl = answered.then(|| lsp_parse_completions(result));
            let path = tab_canon();
            for it in cl.iter_mut().flat_map(|cl| cl.items.iter_mut()) {
                if !it.has_edit {
                    continue;
                }
                it.edit_start_col = to_byte(app, &path, it.edit_start_line, it.edit_start_col, utf8);
                it.edit_end_col = to_byte(app, &path, it.edit_end_line, it.edit_end_col, utf8);
            }
            f(app, r.tab, cl.as_ref());
        }
        Func::PrepareRename(f) => {
            let p = answered.then(|| lsp_parse_prepare_rename(result)).unwrap_or_default();
            let ok = answered && p.ok;
            let (sl, mut sc, el, mut ec) =
                if answered { (p.start_line, p.start_col, p.end_line, p.end_col) } else { (-1, -1, -1, -1) };
            if ok && sl >= 0 {
                let path = tab_canon();
                sc = to_byte(app, &path, sl, sc, utf8);
                ec = to_byte(app, &path, el, ec, utf8);
            }
            f(app, r.tab, PrepareRenameAnswer { ok, placeholder: p.placeholder.as_deref(), start_line: sl, start_col: sc,
                                                end_line: el, end_col: ec });
        }
        Func::Rename(f) => {
            let edit = if answered { lsp_parse_workspace_edit(result) } else { None };
            f(app, r.tab, edit.as_ref());
        }
        Func::TextEdits(f) => {
            let edits = if answered { lsp_parse_text_edits(result) } else { None };
            f(app, r.tab, answered, edits.as_deref(), utf8);
        }
        Func::CodeActions(f) => {
            let actions = if answered { lsp_parse_code_actions(result) } else { None };
            f(app, r.tab, actions.as_deref(), utf8);
        }
        Func::CodeAction(f) => {
            let action = if answered { lsp_parse_code_action(result) } else { None };
            f(app, r.tab, action.as_ref(), utf8);
        }
        Func::Result(f) => f(app, r.tab, result, utf8),
        Func::None => {}
    }
}

/// The capabilities a request needs (unknown while the server starts: try)
#[derive(Clone, Copy)]
enum Capability {
    Definition,
    Declaration,
    References,
    Hover,
    Signature,
    Symbols,
    WorkspaceSymbols,
    Completion,
    Rename,
    PrepareRename,
    Formatting,
    RangeFormatting,
    CodeAction,
    CodeActionResolve,
    ExecuteCommand,
}

unsafe fn has_capability(s: *mut Server, cap: Capability) -> bool {
    if lsp_client_get_state((*s).client) == CLIENT_STARTING {
        return true;
    }
    let Some(c) = lsp_client_get_capabilities((*s).client) else { return false };
    match cap {
        Capability::Definition => c.definition,
        Capability::Declaration => c.declaration,
        Capability::References => c.references,
        Capability::Hover => c.hover,
        Capability::Signature => c.signature_help,
        Capability::Symbols => c.document_symbol,
        Capability::WorkspaceSymbols => c.workspace_symbol,
        Capability::Completion => c.completion,
        Capability::Rename => c.rename,
        Capability::PrepareRename => c.prepare_rename,
        Capability::Formatting => c.formatting,
        Capability::RangeFormatting => c.range_formatting,
        Capability::CodeAction => c.code_action,
        Capability::CodeActionResolve => c.code_action_resolve,
        Capability::ExecuteCommand => c.execute_command,
    }
}

/// The server of tab, started or not as when asks (NULL when none can take
/// the request now)
unsafe fn usable_server(app: *mut AppData, tab: *mut EditorTab, when: c_int) -> *mut Server {
    if app.is_null() || tab.is_null() || (*tab).path.is_null() || (*tab).buffer.is_null() {
        return null_mut();
    }
    let s = server_for(app, tab, when == CODE_INTEL_START);
    if !s.is_null() && when == CODE_INTEL_READY && lsp_client_get_state((*s).client) != CLIENT_READY {
        return null_mut();
    }
    s
}

/// A server of tab with cap, as when asks
unsafe fn server_with(app: *mut AppData, tab: *mut EditorTab, when: c_int, cap: Capability) -> *mut Server {
    let s = usable_server(app, tab, when);
    if !s.is_null() && has_capability(s, cap) {
        s
    } else {
        null_mut()
    }
}

unsafe extern "C" fn request_free(p: *mut c_void) {
    drop(Box::from_raw(p as *mut Request));
}

/// The one way requests go out: the open tabs first, then method with
/// params; the answer goes to on_answer. Returns the request id, 0 when it
/// could not be sent (func dropped).
unsafe fn send_to(app: *mut AppData, tab: *mut EditorTab, s: *mut Server, method: &CStr, params: &[u8], func: Func) -> i64 {
    sync_documents(app, s, tab);
    let r = Box::into_raw(Box::new(Request { app, tab, func }));
    let params = cstring(params);
    lsp_client_request((*s).client, method.as_ptr(), params.as_ptr(), Some(on_answer), r.cast(), Some(request_free))
}

/// The server column of a byte index in line of path
unsafe fn server_column(app: *mut AppData, s: *mut Server, path: &[u8], line: c_int, index: c_int) -> c_int {
    lsp_byte_to_column(&line_text(app, path, line), index, utf8_positions((*s).client))
}

/// A request on a position of tab (line, byte index)
#[allow(clippy::too_many_arguments)]
unsafe fn position_request(app: *mut AppData, tab: *mut EditorTab, when: c_int, cap: Capability, method: &CStr, line: c_int,
                           index: c_int, include_declaration: c_int, func: Func) -> Gboolean {
    let s = server_with(app, tab, when, cap);
    if s.is_null() {
        return FALSE;
    }
    let path = canonical(tab_path(tab).unwrap_or_default());
    let column = server_column(app, s, &path, line, index);
    let params = lsp_params_position(&path, line, column, include_declaration);
    (send_to(app, tab, s, method, &params, func) > 0) as Gboolean
}

/// # Safety
/// `app` NULL or the application; `tab` NULL or an open tab.
pub unsafe fn code_intel_definition(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                               declaration: Gboolean, func: CodeIntelLocationsFunc) -> Gboolean {
    let (cap, method) = if declaration != 0 {
        (Capability::Declaration, c"textDocument/declaration")
    } else {
        (Capability::Definition, c"textDocument/definition")
    };
    position_request(app, tab, CODE_INTEL_START, cap, method, line, index, -1, Func::Locations(func))
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_references(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                               func: CodeIntelLocationsFunc) -> Gboolean {
    position_request(app, tab, CODE_INTEL_START, Capability::References, c"textDocument/references", line, index, 1,
                     Func::Locations(func))
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_hover(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                               func: CodeIntelTextFunc) -> Gboolean {
    position_request(app, tab, CODE_INTEL_START, Capability::Hover, c"textDocument/hover", line, index, -1, Func::Hover(func))
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_signature(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                              func: CodeIntelSignatureFunc) -> Gboolean {
    position_request(app, tab, CODE_INTEL_START, Capability::Signature, c"textDocument/signatureHelp", line, index, -1,
                     Func::Signature(func))
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_document_symbols(app: *mut AppData, tab: *mut EditorTab, func: CodeIntelSymbolsFunc) -> Gboolean {
    let s = server_with(app, tab, CODE_INTEL_START, Capability::Symbols);
    if s.is_null() {
        return FALSE;
    }
    let params = lsp_params_document(&canonical(tab_path(tab).unwrap_or_default()));
    (send_to(app, tab, s, c"textDocument/documentSymbol", &params, Func::Symbols(func)) > 0) as Gboolean
}

/// # Safety
/// As code_intel_definition(); `query` NULL or a C string.
pub unsafe fn code_intel_workspace_symbols(app: *mut AppData, tab: *mut EditorTab, query: *const c_char,
                                           func: CodeIntelSymbolsFunc) -> i64 {
    let s = server_with(app, tab, CODE_INTEL_START, Capability::WorkspaceSymbols);
    if s.is_null() {
        return 0;
    }
    let params = lsp_params_workspace_symbol(cstr(query).unwrap_or_default());
    send_to(app, tab, s, c"workspace/symbol", &params, Func::Symbols(func))
}

/// # Safety
/// As code_intel_definition(); `trigger_char` NULL or a C string.
pub unsafe fn code_intel_completion(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                               trigger_char: Option<&CStr>, func: CodeIntelCompletionFunc) -> i64 {
    let s = server_with(app, tab, CODE_INTEL_RUNNING, Capability::Completion);
    if s.is_null() {
        return 0;
    }
    let path = canonical(tab_path(tab).unwrap_or_default());
    let column = server_column(app, s, &path, line, index);
    let params = lsp_params_completion(&path, line, column, trigger_char.map(CStr::to_bytes));
    send_to(app, tab, s, c"textDocument/completion", &params, Func::Completion(func))
}

/// # Safety
/// As code_intel_definition().
pub unsafe extern "C" fn code_intel_cancel(app: *mut AppData, tab: *mut EditorTab, req_id: i64) {
    if app.is_null() || tab.is_null() || req_id <= 0 {
        return;
    }
    let s = server_for(app, tab, false);
    if !s.is_null() {
        lsp_client_cancel((*s).client, req_id);
    }
}

/// # Safety
/// As code_intel_definition().
pub unsafe extern "C" fn code_intel_supports_rename(app: *mut AppData, tab: *mut EditorTab) -> Gboolean {
    (!server_with(app, tab, CODE_INTEL_READY, Capability::Rename).is_null()) as Gboolean
}

/// # Safety
/// As code_intel_definition().
pub unsafe extern "C" fn code_intel_utf8_positions(app: *mut AppData, tab: *mut EditorTab) -> Gboolean {
    if app.is_null() || tab.is_null() {
        return FALSE;
    }
    let s = server_for(app, tab, false);
    (!s.is_null() && utf8_positions((*s).client)) as Gboolean
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_prepare_rename(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                                   func: CodeIntelPrepareRenameFunc) -> Gboolean {
    position_request(app, tab, CODE_INTEL_READY, Capability::PrepareRename, c"textDocument/prepareRename", line, index, -1,
                     Func::PrepareRename(func))
}

/// # Safety
/// As code_intel_definition(); `new_name` NULL or a C string.
pub unsafe fn code_intel_rename(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                           new_name: *const c_char, func: CodeIntelWorkspaceEditFunc) -> Gboolean {
    let s = if new_name.is_null() { null_mut() } else { server_with(app, tab, CODE_INTEL_RUNNING, Capability::Rename) };
    if s.is_null() {
        return FALSE;
    }
    let path = canonical(tab_path(tab).unwrap_or_default());
    let column = server_column(app, s, &path, line, index);
    let params = lsp_params_rename(&path, line, column, cstr(new_name).unwrap_or_default());
    (send_to(app, tab, s, c"textDocument/rename", &params, Func::Rename(func)) > 0) as Gboolean
}

// --- Any request (the features added since: code_fold...) ---

/// # Safety
/// As code_intel_definition(); `provider` NULL or a C string.
pub unsafe extern "C" fn code_intel_provides(app: *mut AppData, tab: *mut EditorTab, when: c_int, provider: *const c_char)
                                             -> Gboolean {
    let s = usable_server(app, tab, when);
    if s.is_null() {
        return FALSE;
    }
    if lsp_client_get_state((*s).client) == CLIENT_STARTING {
        return TRUE; // unknown yet: try
    }
    (provider.is_null()
     || lsp_client_get_capabilities((*s).client).is_some_and(|c| c.provides(CStr::from_ptr(provider).to_bytes())))
        as Gboolean
}

/// Send method to the server of tab, as when asks, if it gives provider
/// (None: any server); params makes its parameters from the canonical
/// path of tab and whether the server counts bytes (None: not sent).
/// Returns the request id, 0 when nothing was sent (params and func
/// dropped).
///
/// # Safety
/// As code_intel_provides().
pub unsafe fn code_intel_request_with(app: *mut AppData, tab: *mut EditorTab, when: c_int, provider: Option<&CStr>,
                                      method: &CStr, params: impl FnOnce(&CStr, bool) -> Option<Vec<u8>>,
                                      func: CodeIntelResultFn) -> i64 {
    if code_intel_provides(app, tab, when, provider.map_or(null(), CStr::as_ptr)) == FALSE {
        return 0;
    }
    let s = usable_server(app, tab, when);
    let path = cstring(&canonical(tab_path(tab).unwrap_or_default()));
    let json = params(&path, utf8_positions((*s).client));
    let Some(json) = json else { return 0 };
    send_to(app, tab, s, method, &json, Func::Result(func))
}

/// # Safety
/// `app` NULL or the application; `path` a C string.
pub unsafe extern "C" fn code_intel_server_column(app: *mut AppData, path: *const c_char, line: c_int, index: c_int,
                                                  utf8: Gboolean) -> c_int {
    lsp_byte_to_column(&line_text(app, cstr(path).unwrap_or_default(), line), index, utf8 != 0)
}

/// # Safety
/// As code_intel_server_column().
pub unsafe extern "C" fn code_intel_byte_index(app: *mut AppData, path: *const c_char, line: c_int, column: c_int,
                                               utf8: Gboolean) -> c_int {
    to_byte(app, cstr(path).unwrap_or_default(), line, column, utf8 != 0)
}

// --- Formatting and code actions ---
// (only with a ready server: these are asked for by a key, an answer much
// later would surprise)

/// # Safety
/// As code_intel_definition().
pub unsafe extern "C" fn code_intel_supports(app: *mut AppData, tab: *mut EditorTab, feature: c_int) -> Gboolean {
    let cap = match feature {
        CODE_INTEL_FORMAT => Capability::Formatting,
        CODE_INTEL_FORMAT_RANGE => Capability::RangeFormatting,
        _ => Capability::CodeAction,
    };
    (!server_with(app, tab, CODE_INTEL_READY, cap).is_null()) as Gboolean
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_format(app: *mut AppData, tab: *mut EditorTab, start_line: c_int, start_index: c_int,
                                           end_line: c_int, end_index: c_int, tab_size: c_int, insert_spaces: Gboolean,
                                           func: CodeIntelEditsFunc) -> Gboolean {
    let range = start_line >= 0;
    let s = server_with(app, tab, CODE_INTEL_READY, if range { Capability::RangeFormatting } else { Capability::Formatting });
    if s.is_null() {
        return FALSE;
    }
    let path = canonical(tab_path(tab).unwrap_or_default());
    let params = if range {
        let sc = server_column(app, s, &path, start_line, start_index);
        let ec = server_column(app, s, &path, end_line, end_index);
        lsp_params_range_formatting(&path, start_line, sc, end_line, ec, tab_size, insert_spaces != 0)
    } else {
        lsp_params_formatting(&path, tab_size, insert_spaces != 0)
    };
    let method = if range { c"textDocument/rangeFormatting" } else { c"textDocument/formatting" };
    (send_to(app, tab, s, method, &params, Func::TextEdits(func)) > 0) as Gboolean
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_code_actions(app: *mut AppData, tab: *mut EditorTab, start_line: c_int,
                                                 start_index: c_int, end_line: c_int, end_index: c_int,
                                                 func: CodeIntelActionsFunc) -> Gboolean {
    let s = server_with(app, tab, CODE_INTEL_READY, Capability::CodeAction);
    if s.is_null() {
        return FALSE;
    }
    let path = canonical(tab_path(tab).unwrap_or_default());
    // The diagnostics the range touches, in the server's columns
    let mut diags = Vec::new();
    let known = code_diag_file(app, &path);
    for d in known {
        let before = d.end_line < start_line || (d.end_line == start_line && d.end_column < start_index);
        let after = d.line > end_line || (d.line == end_line && d.column > end_index);
        if before || after {
            continue;
        }
        diags.push(LspDiagnostic {
            line: d.line,
            column: server_column(app, s, &path, d.line, d.column),
            end_line: d.end_line,
            end_column: server_column(app, s, &path, d.end_line, d.end_column),
            severity: d.severity,
            message: d.message.clone(),
            source: d.source.clone(),
        });
    }
    let sc = server_column(app, s, &path, start_line, start_index);
    let ec = server_column(app, s, &path, end_line, end_index);
    let params = lsp_params_code_action(&path, start_line, sc, end_line, ec, &diags);
    (send_to(app, tab, s, c"textDocument/codeAction", &params, Func::CodeActions(func)) > 0) as Gboolean
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_resolve_action(app: *mut AppData, tab: *mut EditorTab, action: Option<&LspCodeAction>,
                                        func: CodeIntelActionFunc) -> Gboolean {
    let s = if action.is_some() { server_with(app, tab, CODE_INTEL_READY, Capability::CodeActionResolve) } else { null_mut() };
    let Some(action) = action.filter(|_| !s.is_null()) else { return FALSE };
    (send_to(app, tab, s, c"codeAction/resolve", action.json.to_bytes(), Func::CodeAction(func)) > 0) as Gboolean
}

/// # Safety
/// As code_intel_definition(); `command` and `arguments` NULL or C strings.
pub unsafe extern "C" fn code_intel_execute_command(app: *mut AppData, tab: *mut EditorTab, command: *const c_char,
                                                    arguments: *const c_char) -> Gboolean {
    let s = if command.is_null() { null_mut() } else { server_with(app, tab, CODE_INTEL_READY, Capability::ExecuteCommand) };
    if s.is_null() {
        return FALSE;
    }
    let params = lsp_params_execute_command(cstr(command).unwrap_or_default(), cstr(arguments));
    (send_to(app, tab, s, c"workspace/executeCommand", &params, Func::None) > 0) as Gboolean
}

/// workspace/applyEdit (after a command): applied to the tabs and files
unsafe extern "C" fn on_server_request(client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) -> *mut c_char {
    let app: *mut AppData = data.cast();
    if (*msg).method.as_deref() != Some(b"workspace/applyEdit") {
        return null_mut();
    }
    let Some(edit) = lsp_parse_apply_edit((*msg).params()) else { return strdup(b"{\"applied\":false}") };
    code_edits_apply(app, &edit, utf8_positions(client), None);
    strdup(b"{\"applied\":true}")
}

/// The capabilities of tab's server when it runs
unsafe fn caps_of<'a>(app: *mut AppData, tab: *mut EditorTab) -> Option<&'a LspCapabilities> {
    let s = if app.is_null() { null_mut() } else { server_for(app, tab, false) };
    if s.is_null() {
        None
    } else {
        lsp_client_get_capabilities((*s).client)
    }
}

/// # Safety
/// As code_intel_definition().
pub unsafe extern "C" fn code_intel_signature_triggers(app: *mut AppData, tab: *mut EditorTab) -> *const c_char {
    match caps_of(app, tab) {
        Some(c) if !c.signature_triggers.is_empty() => c.signature_triggers.as_ptr(),
        _ => c"(,".as_ptr(),
    }
}

/// # Safety
/// As code_intel_definition().
pub unsafe extern "C" fn code_intel_completion_triggers(app: *mut AppData, tab: *mut EditorTab) -> *const c_char {
    match caps_of(app, tab) {
        Some(c) if !c.completion_triggers.is_empty() => c.completion_triggers.as_ptr(),
        _ => null(),
    }
}

/// # Safety
/// As code_intel_definition(); `errors` and `warnings` NULL or counts to
/// set (NULL crashed the C).
pub unsafe extern "C" fn code_intel_server_status(app: *mut AppData, tab: *mut EditorTab, errors: *mut c_uint,
                                                  warnings: *mut c_uint) -> *mut c_char {
    let mut e: c_uint = 0;
    let mut w: c_uint = 0;
    let out = server_status(app, tab, &mut e, &mut w);
    if !errors.is_null() {
        *errors = e;
    }
    if !warnings.is_null() {
        *warnings = w;
    }
    out
}

unsafe fn server_status(app: *mut AppData, tab: *mut EditorTab, errors: &mut c_uint, warnings: &mut c_uint) -> *mut c_char {
    if app.is_null() || (*app).code_intel.is_null() {
        return null_mut();
    }
    let s = server_for(app, tab, false);
    if !s.is_null() {
        match lsp_client_get_state((*s).client) {
            CLIENT_READY => {
                (*errors, *warnings) = code_diag_count(app, tab);
                return gffi::g_strdup(lsp_client_get_name((*s).client));
            }
            CLIENT_STARTING => {
                let mut label = (*s).name.clone();
                label.extend_from_slice(b" (starting)");
                return strdup(&label);
            }
            _ => {}
        }
    }
    if tab_path(tab).is_some_and(|p| code_lint_source_name(p).is_some()) {
        (*errors, *warnings) = code_diag_count(app, tab);
        return gffi::g_strdup(tr_static("built-in"));
    }
    // A server that could not start or stopped: say so, not nothing
    let ci = intel_of(app);
    let key = if tab_path(tab).is_some() { server_key(ci, tab) } else { None };
    let Some(failed) = key.and_then(|k| ci.servers.get(&k.key)) else { return null_mut() };
    let format = tr("%s (not running)");
    let format = format.as_bytes();
    let mut label = Vec::new();
    match format.windows(2).position(|w| w == b"%s") {
        Some(at) => {
            label.extend_from_slice(&format[..at]);
            label.extend_from_slice(&failed.name);
            label.extend_from_slice(&format[at + 2..]);
        }
        None => label.extend_from_slice(format),
    }
    strdup(&label)
}

/// # Safety
/// As code_intel_definition().
pub unsafe extern "C" fn code_intel_server_label(app: *mut AppData, tab: *mut EditorTab) -> *mut c_char {
    let mut errors: c_uint = 0;
    let mut warnings: c_uint = 0;
    let name = server_status(app, tab, &mut errors, &mut warnings);
    if name.is_null() || (errors == 0 && warnings == 0) {
        return name;
    }
    let mut label = crate::glib::take(name).unwrap_or_default();
    label.push(b':');
    if errors > 0 {
        label.extend_from_slice(format!(" {errors} error{}", if errors > 1 { "s" } else { "" }).as_bytes());
    }
    if warnings > 0 {
        let comma = if errors > 0 { "," } else { "" };
        label.extend_from_slice(format!("{comma} {warnings} warning{}", if warnings > 1 { "s" } else { "" }).as_bytes());
    }
    strdup(&label)
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn code_intel_shutdown(app: *mut AppData) {
    if app.is_null() || (*app).code_intel.is_null() {
        return;
    }
    let ci = Box::from_raw((*app).code_intel as *mut CodeIntel);
    (*app).code_intel = null_mut();
    drop(ci);
}

// --- Diagnostics and document follow-up ---

unsafe extern "C" fn on_server_notify(client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) {
    let app: *mut AppData = data.cast();
    if (*msg).method.as_deref() != Some(b"textDocument/publishDiagnostics") {
        return;
    }
    let Some((path, mut diags)) = lsp_parse_diagnostics((*msg).params()) else { return };
    let canon = canonical(path.to_bytes());
    let canon_c = cstring(&canon);
    if editor_find_tab(app, canon_c.as_ptr()).is_null() {
        code_diag_forget(app, &canon);
        return;
    }
    let utf8 = utf8_positions(client);
    for d in &mut diags {
        d.column = to_byte(app, &canon, d.line, d.column, utf8);
        d.end_column = to_byte(app, &canon, d.end_line, d.end_column, utf8);
    }
    code_diag_store(app, &canon, None, diags);
}

/// Kept on the buffer, which the views of a split file share: the tab is
/// looked up, any view of the buffer will do
struct SyncState {
    app: *mut AppData,
    buffer: *mut gtk4::ffi::GtkTextBuffer, // compared with the tabs' buffers, never used
    timer: RefCell<Option<glib::SourceId>>,
    lint_canc: RefCell<Option<gio::Cancellable>>,
    lint_serial: Cell<c_uint>,
}

impl Drop for SyncState {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        if let Some(canc) = self.lint_canc.take() {
            canc.cancel();
        }
    }
}

/// The first open tab on buffer
unsafe fn tab_of_buffer(app: *mut AppData, buffer: *mut gtk4::ffi::GtkTextBuffer) -> *mut EditorTab {
    editors(app).into_iter().find(|&t| !t.is_null() && (*t).buffer == buffer).unwrap_or(null_mut())
}

/// The built-in checker of tab's text, on a thread; its diagnostics stored
/// when the buffer still has this check's state and no server started
unsafe fn start_builtin_lint(ss: &Rc<SyncState>, tab: *mut EditorTab) {
    if tab_path(tab).is_none() || (*tab).buffer.is_null() {
        return;
    }
    if let Some(canc) = ss.lint_canc.take() {
        canc.cancel();
    }
    ss.lint_serial.set(ss.lint_serial.get().wrapping_add(1));
    let canc = gio::Cancellable::new();
    ss.lint_canc.replace(Some(canc.clone()));
    let text = buffer_text(&tab_buffer(tab));
    let canon_path = canonical(tab_path(tab).unwrap_or_default());
    let (app, buffer, serial, weak) = (ss.app, ss.buffer, ss.lint_serial.get(), Rc::downgrade(ss));
    glib::MainContext::default().spawn_local(async move {
        let worker_canc = canc.clone();
        let worker_path = canon_path.clone();
        let diags = gio::spawn_blocking(move || {
            if worker_canc.is_cancelled() {
                return None;
            }
            let diags = code_lint_check(&worker_path, &text);
            (!worker_canc.is_cancelled()).then_some(diags)
        }).await;
        let Ok(Some(diags)) = diags else { return };
        // SAFETY: the application outlives the editors and their checks
        unsafe { lint_done(app, buffer, &weak, serial, &canon_path, diags) };
    });
}

unsafe fn lint_done(app: *mut AppData, buffer: *mut gtk4::ffi::GtkTextBuffer, ss: &Weak<SyncState>, serial: c_uint,
                    canon_path: &[u8], diags: Vec<LspDiagnostic>) {
    if app.is_null() || (*app).code_intel.is_null() {
        return;
    }
    // Find an open tab still using this buffer
    let tab = tab_of_buffer(app, buffer);
    if tab.is_null() {
        return;
    }
    if !ss.upgrade().is_some_and(|ss| ss.lint_serial.get() == serial) {
        return;
    }
    // LSP always wins if a server started in the meantime
    if !server_for(app, tab, false).is_null() {
        return;
    }
    let buffer: gtk4::TextBuffer = from_glib_none(buffer);
    code_diag_store(app, canon_path, Some(&buffer), diags);
}

unsafe fn on_sync_timer(ss: &Rc<SyncState>) {
    let tab = tab_of_buffer(ss.app, ss.buffer);
    if tab.is_null() {
        return;
    }
    let s = server_for(ss.app, tab, true);
    if !s.is_null() {
        sync_documents(ss.app, s, tab);
    } else if tab_path(tab).is_some_and(|p| code_lint_source_name(p).is_some()) {
        start_builtin_lint(ss, tab);
    }
}

fn schedule_sync(ss: &Rc<SyncState>, delay: u64) {
    if let Some(timer) = ss.timer.take() {
        timer.remove();
    }
    let weak = Rc::downgrade(ss);
    let id = glib::timeout_add_local_once(Duration::from_millis(delay), move || {
        let Some(ss) = weak.upgrade() else { return };
        ss.timer.take();
        // SAFETY: the application outlives the buffers of its tabs
        unsafe { on_sync_timer(&ss) };
    });
    ss.timer.replace(Some(id));
}

unsafe fn on_buffer_changed(ss: &Rc<SyncState>) {
    // Only once a server runs for the tab, or for built-in structured formats
    let tab = tab_of_buffer(ss.app, ss.buffer);
    if tab.is_null() {
        return;
    }
    if !server_for(ss.app, tab, false).is_null() || tab_path(tab).is_some_and(|p| code_lint_source_name(p).is_some()) {
        schedule_sync(ss, SYNC_DELAY_MS);
    }
}

/// # Safety
/// `app` NULL or the application; `tab` NULL or a tab.
pub unsafe extern "C" fn code_intel_attach(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*tab).path.is_null() {
        return;
    }
    let buffer = tab_buffer(tab);
    // SAFETY: only this module sets this key, always to an Rc<SyncState>
    if buffer.data::<Rc<SyncState>>(SYNC_TIMER_KEY).is_some() {
        return;
    }
    let ss = Rc::new(SyncState { app, buffer: buffer.to_glib_none().0, timer: RefCell::new(None),
                                 lint_canc: RefCell::new(None), lint_serial: Cell::new(0) });
    // SAFETY: as above; the buffer owns the state and drops it with itself
    buffer.set_data(SYNC_TIMER_KEY, ss.clone());
    let weak = Rc::downgrade(&ss);
    buffer.connect_changed(move |_| {
        if let Some(ss) = weak.upgrade() {
            // SAFETY: the application outlives the buffers of its tabs
            unsafe { on_buffer_changed(&ss) };
        }
    });
    // Re-apply any diagnostics already known for this file
    let canon = cstring(&canonical(tab_path(tab).unwrap_or_default()));
    if code_diag_known(app, canon.to_bytes()) {
        code_diag_apply_buffer(app, &buffer, canon.to_bytes());
    }
    // Start LSP server if configured, else run built-in JSON/TOML/YAML/XML checker
    if commands_for(intel_of(app), tab).is_some() || tab_path(tab).is_some_and(|p| code_lint_source_name(p).is_some()) {
        schedule_sync(&ss, 50);
    }
}

/// # Safety
/// As code_intel_attach().
pub unsafe extern "C" fn code_intel_detach(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() || (*app).code_intel.is_null() || tab.is_null() || (*tab).path.is_null() {
        return;
    }
    let canon = canonical(tab_path(tab).unwrap_or_default());
    let still_open = editors(app).into_iter().any(|t| {
        t != tab && tab_path(t).is_some_and(|p| canonical(p) == canon)
    });
    if !still_open {
        let canon = cstring(&canon);
        let s = server_for(app, tab, false);
        if !s.is_null() {
            lsp_client_close_document((*s).client, canon.as_ptr());
        }
        code_diag_forget(app, canon.to_bytes());
    }
}

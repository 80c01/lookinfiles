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
use crate::glib::{cstr, strdup, Gboolean, FALSE, TRUE};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::ffi::GDestroyNotify;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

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
pub type CodeIntelTextFunc =
    Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, markdown: *const c_char, data: *mut c_void)>;
pub type CodeIntelSignatureFunc =
    Option<unsafe fn(app: *mut AppData, tab: *mut EditorTab, sig: Option<&LspSignature>, data: *mut c_void)>;
/// Called with the symbols (None: no answer); dropped unanswered when the
/// tab closes or the server goes
pub type CodeIntelSymbolsFunc = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&[LspSymbol]>)>;
pub type CodeIntelCompletionFunc =
    Option<unsafe fn(app: *mut AppData, tab: *mut EditorTab, list: Option<&LspCompletionList>, data: *mut c_void)>;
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
pub type CodeIntelEditsFunc = Option<unsafe fn(app: *mut AppData, tab: *mut EditorTab, answered: Gboolean,
                                               edits: Option<&[LspTextEdit]>, utf8: Gboolean, data: *mut c_void)>;
pub type CodeIntelActionsFunc = Option<unsafe fn(app: *mut AppData, tab: *mut EditorTab, actions: Option<&[LspCodeAction]>,
                                                 utf8: Gboolean, data: *mut c_void)>;
pub type CodeIntelActionFunc = Option<unsafe fn(app: *mut AppData, tab: *mut EditorTab, action: Option<&LspCodeAction>,
                                                utf8: Gboolean, data: *mut c_void)>;
pub type CodeIntelParamsFunc = Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, path: *const c_char,
                                                           utf8: Gboolean, data: *mut c_void) -> *mut c_char>;
/// Called with the raw result of code_intel_request_with() (None: no
/// answer or an error) and whether the server counts bytes; dropped
/// unanswered when the tab closes or the server goes
pub type CodeIntelResultFn = Box<dyn FnOnce(*mut AppData, *mut EditorTab, Option<&JsonValue>, bool)>;
pub type CodeIntelResultFunc = Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, result: *const JsonValue,
                                                           utf8: Gboolean, data: *mut c_void)>;

const RESTART_DELAY_US: i64 = 60 * 1_000_000;
const SYNC_DELAY_MS: c_uint = 600;
const SYNC_TIMER_KEY: &CStr = c"code-intel-sync";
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
    name: *mut c_char, // program name, until the server says its own
    failed_at: i64,    // monotonic time of the failure, 0 when running
}

struct CodeIntel {
    servers: *mut gffi::GHashTable,         // "root\ncommand" -> Server
    commands: *mut gffi::GHashTable,        // CodeLang (as pointer) -> gchar** argv, or a NULL value: none
    remote_commands: *mut gffi::GHashTable, // CodeLang -> gchar** command lines tried on a remote machine, or NULL
    remote_roots: *mut gffi::GHashTable,    // a machine's folder seen here -> its absolute path there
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
    data: *mut c_void,
    destroy: GDestroyNotify, // of data, or NULL
}

/// The "%s" of g_strdup_printf()
unsafe fn s_of(p: *const c_char) -> Vec<u8> {
    cstr(p).map_or_else(|| b"(null)".to_vec(), |b| b.to_vec())
}

unsafe extern "C" fn server_free(p: *mut c_void) {
    let s = Box::from_raw(p as *mut Server);
    lsp_client_free(s.client);
    gffi::g_free(s.name.cast());
}

unsafe extern "C" fn strv_free(p: *mut c_void) {
    gffi::g_strfreev(p.cast());
}

unsafe fn intel_of(app: *mut AppData) -> *mut CodeIntel {
    if (*app).code_intel.is_null() {
        let ci = Box::new(CodeIntel {
            servers: gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free),
                                                 Some(server_free)),
            commands: gffi::g_hash_table_new_full(Some(gffi::g_direct_hash), Some(gffi::g_direct_equal), None,
                                                  Some(strv_free)),
            remote_commands: gffi::g_hash_table_new_full(Some(gffi::g_direct_hash), Some(gffi::g_direct_equal), None,
                                                         Some(strv_free)),
            remote_roots: gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free),
                                                      Some(gffi::g_free)),
        });
        (*app).code_intel = Box::into_raw(ci).cast();
    }
    (*app).code_intel.cast()
}

unsafe fn tab_lang(tab: *mut EditorTab) -> c_int {
    if tab.is_null() || (*tab).path.is_null() || (*tab).mode == MODE_ORGMODE {
        return LANG_NONE;
    }
    code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default())
}

/// The path of lsp.ini (app_config_path()/lsp.ini)
unsafe fn lsp_ini() -> *mut c_char {
    let dir = crate::glib::strdup(&crate::glib::path_bytes(&crate::core::app_paths::app_config_path()));
    let mut path = cstr(dir).unwrap_or_default().to_vec();
    while path.len() > 1 && path.ends_with(b"/") {
        path.pop();
    }
    if !path.is_empty() && !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(b"lsp.ini");
    gffi::g_free(dir.cast());
    strdup(&path)
}

/// The value of lang in table (looked up once per session with read)
unsafe fn cached(table: *mut gffi::GHashTable, lang: c_int, read: fn(c_int, Option<&[u8]>) -> Option<Vec<Vec<u8>>>)
                 -> *mut *mut c_char {
    let key = lang as isize as *mut c_void;
    let mut value: *mut c_void = null_mut();
    if gffi::g_hash_table_lookup_extended(table, key, null_mut(), &mut value) != 0 {
        return value.cast();
    }
    let ini = lsp_ini();
    let argv = read(lang, cstr(ini)).map_or(null_mut(), |a| crate::glib::strv(&a.iter().map(Vec::as_slice).collect::<Vec<_>>()));
    gffi::g_free(ini.cast());
    gffi::g_hash_table_insert(table, key, argv.cast());
    argv
}

/// The commands of tab's language: argv here, the command lines to try on
/// a remote machine
unsafe fn commands_for(ci: *mut CodeIntel, tab: *mut EditorTab) -> *mut *mut c_char {
    let lang = tab_lang(tab);
    if lang == LANG_NONE {
        return null_mut();
    }
    if vfs_is_remote(crate::glib::cstr((*tab).path).unwrap_or_default()) {
        cached((*ci).remote_commands, lang, lsp_config_command_lines)
    } else {
        cached((*ci).commands, lang, lsp_config_command)
    }
}

/// The project of a remote machine's file: the repository the explorer read
/// there (git status), else its folder
unsafe fn remote_project_root(tab: *mut EditorTab) -> *mut c_char {
    let git: *const GitState = if (*tab).app.is_null() { null() } else { (*(*tab).app).git_state as *const GitState };
    if git_state_covers(git, (*tab).path) != 0 {
        return gffi::g_strdup(git_state_root(git));
    }
    gffi::g_path_get_dirname((*tab).path)
}

unsafe fn tab_alive(app: *mut AppData, tab: *mut EditorTab) -> bool {
    !tab.is_null() && !gffi::g_list_find((*app).editors.cast(), tab.cast()).is_null()
}

unsafe extern "C" fn on_server_state(_client: *mut LspClient, _state: c_int, data: *mut c_void) {
    // The status bar shows the server and its state
    app_emit(data.cast(), APP_EVENT_STATUS_CHANGED);
}

/// Server key of a tab: "root\ncommand" (caller frees), NULL without server
unsafe fn server_key(ci: *mut CodeIntel, tab: *mut EditorTab, argv_out: Option<&mut *mut *mut c_char>,
                     root_out: Option<&mut *mut c_char>) -> *mut c_char {
    let argv = commands_for(ci, tab);
    if argv.is_null() {
        return null_mut();
    }
    let root = if vfs_is_remote(crate::glib::cstr((*tab).path).unwrap_or_default()) { remote_project_root(tab) } else { code_index_project_root(crate::glib::cstr((*tab).path).unwrap_or_default()).map_or(std::ptr::null_mut(), |r| crate::glib::strdup(&r)) };
    if root.is_null() {
        return null_mut();
    }
    let cmd = gffi::g_strjoinv(c" ".as_ptr(), argv);
    let mut key = s_of(root);
    key.push(b'\n');
    key.extend_from_slice(&s_of(cmd));
    gffi::g_free(cmd.cast());
    if let Some(a) = argv_out {
        *a = argv;
    }
    match root_out {
        Some(r) => *r = root,
        None => gffi::g_free(root.cast()),
    }
    strdup(&key)
}

/// A server on a remote machine for the project at root: the first of the
/// command lines installed there, run through ssh in a login shell (its
/// PATH: ~/.local/bin...), the paths of the messages mapped between the
/// machine's folder here and there. NULL when it cannot start.
unsafe fn start_remote(ci: *mut CodeIntel, lines: *mut *mut c_char, root: *const c_char, app: *mut AppData) -> *mut LspClient {
    let mount = vfs_mount_of(crate::glib::cstr(root).unwrap_or_default()).map_or(null_mut(), |m| strdup(&m));
    if mount.is_null() {
        remote_trace(|| "lsp: the project is on no mounted machine".into());
        return null_mut();
    }
    let mut there = gffi::g_hash_table_lookup((*ci).remote_roots, mount.cast()) as *const c_char;
    if there.is_null() {
        let mut error: *mut c_void = null_mut();
        let abs = vfs_remote_absolute(mount, null_mut(), &mut error); // one round trip, once per machine
        if abs.is_null() {
            remote_trace(|| {
                let msg = if error.is_null() { b"-".to_vec() } else { s_of((*(error as *mut gffi::GError)).message) };
                format!("lsp: the machine's folder is unknown: {}", String::from_utf8_lossy(&msg))
            });
            if !error.is_null() {
                gffi::g_error_free(error.cast());
            }
            gffi::g_free(mount.cast());
            return null_mut();
        }
        gffi::g_hash_table_insert((*ci).remote_roots, gffi::g_strdup(mount).cast(), abs.cast());
        there = abs;
    }
    let script = lsp_config_launch_script(&crate::glib::strv_items(lines));
    let q = ssh_session_quote(&script);
    let mut command = b"exec \"${SHELL:-/bin/sh}\" -lc ".to_vec();
    command.extend_from_slice(&q);
    let command = strdup(&command);
    let mut error: *mut c_void = null_mut();
    let argv = vfs_command_argv(root, command, &mut error);
    remote_trace(|| {
        let n = if lines.is_null() { 0 } else { gffi::g_strv_length(lines) };
        let msg = if error.is_null() {
            String::new()
        } else {
            format!(": {}", String::from_utf8_lossy(&s_of((*(error as *mut gffi::GError)).message)))
        };
        format!("lsp: starting a remote server ({n} command lines){msg}")
    });
    if !error.is_null() {
        gffi::g_error_free(error.cast());
    }
    let mut client = null_mut();
    if !argv.is_null() {
        gffi::g_ptr_array_add(argv.cast(), null_mut());
        client = lsp_client_new_mapped((*argv).pdata.cast(), root, mount, there, Some(on_server_state), app.cast(),
                                       null_mut());
        gffi::g_ptr_array_unref(argv.cast());
    }
    gffi::g_free(command.cast());
    gffi::g_free(mount.cast());
    client
}

/// The server of a tab, started when needed (start); NULL when none runs
unsafe fn server_for(app: *mut AppData, tab: *mut EditorTab, start: bool) -> *mut Server {
    let ci = intel_of(app);
    let mut argv: *mut *mut c_char = null_mut();
    let mut root: *mut c_char = null_mut();
    let key = server_key(ci, tab, Some(&mut argv), Some(&mut root));
    if key.is_null() {
        if start && !tab.is_null() && vfs_is_remote(crate::glib::cstr((*tab).path).unwrap_or_default()) {
            let lang = tab_lang(tab);
            remote_trace(|| format!("lsp: no server for this remote file (language {lang})"));
        }
        return null_mut();
    }
    let mut s = gffi::g_hash_table_lookup((*ci).servers, key.cast()) as *mut Server;
    if !s.is_null() && lsp_client_get_state((*s).client) == CLIENT_FAILED {
        if (*s).failed_at == 0 {
            (*s).failed_at = gffi::g_get_monotonic_time();
        }
        if !start || gffi::g_get_monotonic_time() - (*s).failed_at < RESTART_DELAY_US {
            gffi::g_free(key.cast());
            gffi::g_free(root.cast());
            return null_mut();
        }
        // Try again after a while (the server may have been installed / fixed)
        gffi::g_hash_table_remove((*ci).servers, key.cast());
        s = null_mut();
    }
    if s.is_null() && start {
        let remote_root = vfs_is_remote(crate::glib::cstr(root).unwrap_or_default());
        if vfs_is_remote(crate::glib::cstr((*tab).path).unwrap_or_default()) && !remote_root {
            remote_trace(|| "lsp: the project of a remote file is not on its machine".into());
        }
        let client = if remote_root {
            start_remote(ci, argv, root, app)
        } else {
            lsp_client_new(argv, root, Some(on_server_state), app.cast(), null_mut())
        };
        lsp_client_set_notify_func(client, Some(on_server_notify), app.cast());
        lsp_client_set_request_func(client, Some(on_server_request), app.cast());
        // a remote command line: its program is its first word
        let words = if remote_root { gffi::g_strsplit(*argv, c" ".as_ptr(), 2) } else { null_mut() };
        let name = gffi::g_path_get_basename(if words.is_null() { *argv } else { *words });
        gffi::g_strfreev(words);
        let server = Box::new(Server {
            client,
            name,
            failed_at: if client.is_null() { gffi::g_get_monotonic_time() } else { 0 },
        });
        s = Box::into_raw(server);
        gffi::g_hash_table_insert((*ci).servers, gffi::g_strdup(key).cast(), s.cast());
        app_emit(app, APP_EVENT_STATUS_CHANGED);
    }
    gffi::g_free(key.cast());
    gffi::g_free(root.cast());
    if !s.is_null() && !(*s).client.is_null() {
        s
    } else {
        null_mut()
    }
}

unsafe fn buffer_text(buffer: *mut gtk::GtkTextBuffer) -> *mut c_char {
    let mut s = std::mem::zeroed::<gtk::GtkTextIter>();
    let mut e = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_bounds(buffer, &mut s, &mut e);
    gtk::gtk_text_buffer_get_text(buffer, &s, &e, TRUE)
}

unsafe fn canonical(path: *const c_char) -> *mut c_char {
    gffi::g_canonicalize_filename(path, null())
}

/// Send the open tabs served by this server; drop documents closed since
unsafe fn sync_documents(app: *mut AppData, s: *mut Server, origin: *mut EditorTab) {
    let ci = intel_of(app);
    let origin_key = server_key(ci, origin, None, None);
    let open = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None);
    // origin may not be in the list yet (a tab being built)
    let editors: *mut gffi::GList = (*app).editors.cast();
    let tabs = if !gffi::g_list_find(editors, origin.cast()).is_null() {
        gffi::g_list_copy(editors)
    } else {
        gffi::g_list_prepend(gffi::g_list_copy(editors), origin.cast())
    };
    let mut l = tabs;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t.is_null() || (*t).path.is_null() || (*t).buffer.is_null() {
            continue;
        }
        let key = if t == origin { null_mut() } else { server_key(ci, t, None, None) };
        if t == origin || gffi::g_strcmp0(key, origin_key) == 0 {
            let path = canonical((*t).path);
            let text = buffer_text((*t).buffer);
            lsp_client_sync_document((*s).client, path, text);
            gffi::g_free(text.cast());
            gffi::g_hash_table_add(open, path.cast());
        }
        gffi::g_free(key.cast());
    }
    gffi::g_list_free(tabs);
    let docs = lsp_client_get_documents((*s).client) as *mut gffi::GList;
    let mut closed: Vec<*mut c_char> = Vec::new();
    let mut l = docs;
    while !l.is_null() {
        if gffi::g_hash_table_contains(open, (*l).data) == 0 {
            closed.push(gffi::g_strdup((*l).data as *const c_char));
        }
        l = (*l).next;
    }
    gffi::g_list_free(docs);
    for path in closed {
        lsp_client_close_document((*s).client, path);
        gffi::g_free(path.cast());
    }
    gffi::g_hash_table_destroy(open);
    gffi::g_free(origin_key.cast());
}

/// Text of a line of path: from its open tab, else from the file
unsafe fn line_text(app: *mut AppData, path: *const c_char, line: c_int) -> *mut c_char {
    let t = editor_find_tab(app, path);
    if !t.is_null() && !(*t).buffer.is_null() {
        if line < 0 || line >= gtk::gtk_text_buffer_get_line_count((*t).buffer) {
            return strdup(b"");
        }
        let mut s = std::mem::zeroed::<gtk::GtkTextIter>();
        gtk::gtk_text_buffer_get_iter_at_line((*t).buffer, &mut s, line);
        let mut e = s;
        if gtk::gtk_text_iter_ends_line(&e) == 0 {
            gtk::gtk_text_iter_forward_to_line_end(&mut e);
        }
        return gtk::gtk_text_iter_get_slice(&s, &e);
    }
    let mut data: *mut c_char = null_mut();
    let mut len: usize = 0;
    if gffi::g_file_get_contents(path, (&mut data as *mut *mut c_char).cast(), &mut len, null_mut()) == 0 {
        return strdup(b"");
    }
    let bytes = std::slice::from_raw_parts(data as *const u8, len);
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
    let out = strdup(&bytes[p..end]);
    gffi::g_free(data.cast());
    out
}

/// A server column converted to a byte index of line in path
unsafe fn to_byte(app: *mut AppData, path: *const c_char, line: c_int, column: c_int, utf8: Gboolean) -> c_int {
    let text = line_text(app, path, line);
    let mut index = lsp_column_to_byte(cstr(text).unwrap_or_default(), column, utf8 != 0);
    // A server counting bytes may give one inside a character: its start
    // (the C kept it; tags or a cursor put there are an assertion of GTK,
    // the program aborted: the diagnostics' tags)
    let bytes = CStr::from_ptr(text).to_bytes();
    while index > 0 && (index as usize) < bytes.len() && (bytes[index as usize] & 0xC0) == 0x80 {
        index -= 1;
    }
    gffi::g_free(text.cast());
    index
}

unsafe fn utf8_positions(client: *mut LspClient) -> Gboolean {
    lsp_client_get_capabilities(client).is_some_and(|c| c.utf8_positions) as Gboolean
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
    match std::mem::replace(&mut r.func, Func::None) {
        Func::Locations(f) => {
            let mut locs = answered.then(|| lsp_parse_locations(result));
            for loc in locs.iter_mut().flatten() {
                loc.column = to_byte(app, loc.path.as_ptr(), loc.line, loc.column, utf8);
            }
            f(app, r.tab, locs.as_deref());
        }
        Func::Hover(f) => {
            let text = if answered { lsp_parse_hover(result) } else { None };
            if let Some(f) = f {
                f(app, r.tab, text.as_ref().map_or(null(), |t| t.as_ptr()), r.data);
            }
        }
        Func::Signature(f) => {
            let sig = if answered { lsp_parse_signature_help(result) } else { None };
            if let Some(f) = f {
                f(app, r.tab, sig.as_ref(), r.data);
            }
        }
        Func::Symbols(f) => {
            let mut syms = answered.then(|| lsp_parse_symbols(result));
            let path = canonical((*r.tab).path);
            for s in syms.iter_mut().flatten() {
                let p = s.path.as_ref().map_or(path.cast_const(), |p| p.as_ptr());
                s.column = to_byte(app, p, s.line, s.column, utf8);
            }
            gffi::g_free(path.cast());
            f(app, r.tab, syms.as_deref());
        }
        Func::Completion(f) => {
            let mut cl = answered.then(|| lsp_parse_completions(result));
            let path = canonical((*r.tab).path);
            for it in cl.iter_mut().flat_map(|cl| cl.items.iter_mut()) {
                if !it.has_edit {
                    continue;
                }
                it.edit_start_col = to_byte(app, path, it.edit_start_line, it.edit_start_col, utf8);
                it.edit_end_col = to_byte(app, path, it.edit_end_line, it.edit_end_col, utf8);
            }
            gffi::g_free(path.cast());
            if let Some(f) = f {
                f(app, r.tab, cl.as_ref(), r.data);
            }
        }
        Func::PrepareRename(f) => {
            let p = answered.then(|| lsp_parse_prepare_rename(result)).unwrap_or_default();
            let ok = answered && p.ok;
            let (sl, mut sc, el, mut ec) =
                if answered { (p.start_line, p.start_col, p.end_line, p.end_col) } else { (-1, -1, -1, -1) };
            if ok && sl >= 0 {
                let path = canonical((*r.tab).path);
                sc = to_byte(app, path, sl, sc, utf8);
                ec = to_byte(app, path, el, ec, utf8);
                gffi::g_free(path.cast());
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
            if let Some(f) = f {
                f(app, r.tab, answered as Gboolean, edits.as_deref(), utf8, r.data);
            }
        }
        Func::CodeActions(f) => {
            let actions = if answered { lsp_parse_code_actions(result) } else { None };
            if let Some(f) = f {
                f(app, r.tab, actions.as_deref(), utf8, r.data);
            }
        }
        Func::CodeAction(f) => {
            let action = if answered { lsp_parse_code_action(result) } else { None };
            if let Some(f) = f {
                f(app, r.tab, action.as_ref(), utf8, r.data);
            }
        }
        Func::Result(f) => f(app, r.tab, result, utf8 != 0),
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
    let r = Box::from_raw(p as *mut Request);
    if let Some(destroy) = r.destroy {
        destroy(r.data);
    }
}

/// The one way requests go out: the open tabs first, then method with
/// params (taken); the answer goes to on_answer. Returns the request id, 0
/// when it could not be sent (destroy has then freed data).
unsafe fn send_to(app: *mut AppData, tab: *mut EditorTab, s: *mut Server, method: &CStr, params: *mut c_char, func: Func,
                  data: *mut c_void, destroy: GDestroyNotify) -> i64 {
    sync_documents(app, s, tab);
    let r = Box::into_raw(Box::new(Request { app, tab, func, data, destroy }));
    let id = lsp_client_request((*s).client, method.as_ptr(), params, Some(on_answer), r.cast(), Some(request_free));
    gffi::g_free(params.cast());
    id
}

/// The server column of a byte index in line of path
unsafe fn server_column(app: *mut AppData, s: *mut Server, path: *const c_char, line: c_int, index: c_int) -> c_int {
    let text = line_text(app, path, line);
    let column = lsp_byte_to_column(cstr(text).unwrap_or_default(), index, utf8_positions((*s).client) != 0);
    gffi::g_free(text.cast());
    column
}

/// A request on a position of tab (line, byte index)
#[allow(clippy::too_many_arguments)]
unsafe fn position_request(app: *mut AppData, tab: *mut EditorTab, when: c_int, cap: Capability, method: &CStr, line: c_int,
                           index: c_int, include_declaration: c_int, func: Func, data: *mut c_void) -> Gboolean {
    let s = server_with(app, tab, when, cap);
    if s.is_null() {
        return FALSE;
    }
    let path = canonical((*tab).path);
    let column = server_column(app, s, path, line, index);
    let params = strdup(&lsp_params_position(cstr(path).unwrap_or_default(), line, column, include_declaration));
    gffi::g_free(path.cast());
    (send_to(app, tab, s, method, params, func, data, None) > 0) as Gboolean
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
    position_request(app, tab, CODE_INTEL_START, cap, method, line, index, -1, Func::Locations(func), null_mut())
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_references(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                               func: CodeIntelLocationsFunc) -> Gboolean {
    position_request(app, tab, CODE_INTEL_START, Capability::References, c"textDocument/references", line, index, 1,
                     Func::Locations(func), null_mut())
}

/// # Safety
/// As code_intel_definition().
pub unsafe extern "C" fn code_intel_hover(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                          func: CodeIntelTextFunc, data: *mut c_void) -> Gboolean {
    position_request(app, tab, CODE_INTEL_START, Capability::Hover, c"textDocument/hover", line, index, -1, Func::Hover(func),
                     data)
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_signature(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                              func: CodeIntelSignatureFunc, data: *mut c_void) -> Gboolean {
    position_request(app, tab, CODE_INTEL_START, Capability::Signature, c"textDocument/signatureHelp", line, index, -1,
                     Func::Signature(func), data)
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_document_symbols(app: *mut AppData, tab: *mut EditorTab, func: CodeIntelSymbolsFunc) -> Gboolean {
    let s = server_with(app, tab, CODE_INTEL_START, Capability::Symbols);
    if s.is_null() {
        return FALSE;
    }
    let path = canonical((*tab).path);
    let params = strdup(&lsp_params_document(cstr(path).unwrap_or_default()));
    gffi::g_free(path.cast());
    (send_to(app, tab, s, c"textDocument/documentSymbol", params, Func::Symbols(func), null_mut(), None) > 0) as Gboolean
}

/// # Safety
/// As code_intel_definition(); `query` NULL or a C string.
pub unsafe fn code_intel_workspace_symbols(app: *mut AppData, tab: *mut EditorTab, query: *const c_char,
                                           func: CodeIntelSymbolsFunc) -> i64 {
    let s = server_with(app, tab, CODE_INTEL_START, Capability::WorkspaceSymbols);
    if s.is_null() {
        return 0;
    }
    let params = strdup(&lsp_params_workspace_symbol(cstr(query).unwrap_or_default()));
    send_to(app, tab, s, c"workspace/symbol", params, Func::Symbols(func), null_mut(), None)
}

/// # Safety
/// As code_intel_definition(); `trigger_char` NULL or a C string.
pub unsafe fn code_intel_completion(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                               trigger_char: *const c_char, func: CodeIntelCompletionFunc, data: *mut c_void)
                                               -> i64 {
    let s = server_with(app, tab, CODE_INTEL_RUNNING, Capability::Completion);
    if s.is_null() {
        return 0;
    }
    let path = canonical((*tab).path);
    let column = server_column(app, s, path, line, index);
    let params = strdup(&lsp_params_completion(cstr(path).unwrap_or_default(), line, column, cstr(trigger_char)));
    gffi::g_free(path.cast());
    send_to(app, tab, s, c"textDocument/completion", params, Func::Completion(func), data, None)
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
    (!s.is_null() && utf8_positions((*s).client) != 0) as Gboolean
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_prepare_rename(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                                   func: CodeIntelPrepareRenameFunc) -> Gboolean {
    position_request(app, tab, CODE_INTEL_READY, Capability::PrepareRename, c"textDocument/prepareRename", line, index, -1,
                     Func::PrepareRename(func), null_mut())
}

/// # Safety
/// As code_intel_definition(); `new_name` NULL or a C string.
pub unsafe fn code_intel_rename(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                           new_name: *const c_char, func: CodeIntelWorkspaceEditFunc) -> Gboolean {
    let s = if new_name.is_null() { null_mut() } else { server_with(app, tab, CODE_INTEL_RUNNING, Capability::Rename) };
    if s.is_null() {
        return FALSE;
    }
    let path = canonical((*tab).path);
    let column = server_column(app, s, path, line, index);
    let params = strdup(&lsp_params_rename(cstr(path).unwrap_or_default(), line, column, cstr(new_name).unwrap_or_default()));
    gffi::g_free(path.cast());
    (send_to(app, tab, s, c"textDocument/rename", params, Func::Rename(func), null_mut(), None) > 0) as Gboolean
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

/// # Safety
/// As code_intel_provides(); `method` NULL or a C string; `destroy` frees
/// `data` (when given).
pub unsafe extern "C" fn code_intel_request(app: *mut AppData, tab: *mut EditorTab, when: c_int, provider: *const c_char,
                                            method: *const c_char, params: CodeIntelParamsFunc, func: CodeIntelResultFunc,
                                            data: *mut c_void, destroy: GDestroyNotify) -> i64 {
    /// data, destroyed with the last closure holding it
    struct Data(*mut c_void, GDestroyNotify);
    impl Drop for Data {
        fn drop(&mut self) {
            if let Some(destroy) = self.1 {
                // SAFETY: the caller's data and its destroy function, called once
                unsafe { destroy(self.0) };
            }
        }
    }
    let data = std::rc::Rc::new(Data(data, destroy));
    let (Some(params), false) = (params, method.is_null()) else { return 0 };
    let for_params = data.clone();
    let provider = (!provider.is_null()).then(|| CStr::from_ptr(provider));
    code_intel_request_with(app, tab, when, provider, CStr::from_ptr(method),
                            |path, utf8| {
                                let json = params(app, tab, path.as_ptr(), utf8 as Gboolean, for_params.0);
                                let out = cstr(json).map(<[u8]>::to_vec);
                                gffi::g_free(json.cast());
                                out
                            },
                            Box::new(move |app, tab, result, utf8| {
                                if let Some(f) = func {
                                    f(app, tab, result.map_or(null(), |v| v as *const JsonValue), utf8 as Gboolean, data.0);
                                }
                            }))
}

/// Send method to the server of tab, as when asks, if it gives provider
/// (None: any server); params makes its parameters from the canonical
/// path of tab and whether the server counts bytes (None: not sent).
/// Returns the request id, 0 when nothing was sent (func dropped).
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
    let path = canonical((*tab).path);
    let json = params(CStr::from_ptr(path), utf8_positions((*s).client) != 0);
    gffi::g_free(path.cast());
    let Some(json) = json else { return 0 };
    send_to(app, tab, s, method, strdup(&json), Func::Result(func), null_mut(), None)
}

/// # Safety
/// `app` NULL or the application; `path` a C string.
pub unsafe extern "C" fn code_intel_server_column(app: *mut AppData, path: *const c_char, line: c_int, index: c_int,
                                                  utf8: Gboolean) -> c_int {
    let text = line_text(app, path, line);
    let column = lsp_byte_to_column(cstr(text).unwrap_or_default(), index, utf8 != 0);
    gffi::g_free(text.cast());
    column
}

/// # Safety
/// As code_intel_server_column().
pub unsafe extern "C" fn code_intel_byte_index(app: *mut AppData, path: *const c_char, line: c_int, column: c_int,
                                               utf8: Gboolean) -> c_int {
    to_byte(app, path, line, column, utf8)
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
                                           func: CodeIntelEditsFunc, data: *mut c_void) -> Gboolean {
    let range = start_line >= 0;
    let s = server_with(app, tab, CODE_INTEL_READY, if range { Capability::RangeFormatting } else { Capability::Formatting });
    if s.is_null() {
        return FALSE;
    }
    let path = canonical((*tab).path);
    let params = if range {
        let sc = server_column(app, s, path, start_line, start_index);
        let ec = server_column(app, s, path, end_line, end_index);
        strdup(&lsp_params_range_formatting(cstr(path).unwrap_or_default(), start_line, sc, end_line, ec, tab_size,
                                            insert_spaces != 0))
    } else {
        strdup(&lsp_params_formatting(cstr(path).unwrap_or_default(), tab_size, insert_spaces != 0))
    };
    gffi::g_free(path.cast());
    let method = if range { c"textDocument/rangeFormatting" } else { c"textDocument/formatting" };
    (send_to(app, tab, s, method, params, Func::TextEdits(func), data, None) > 0) as Gboolean
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_code_actions(app: *mut AppData, tab: *mut EditorTab, start_line: c_int,
                                                 start_index: c_int, end_line: c_int, end_index: c_int,
                                                 func: CodeIntelActionsFunc, data: *mut c_void) -> Gboolean {
    let s = server_with(app, tab, CODE_INTEL_READY, Capability::CodeAction);
    if s.is_null() {
        return FALSE;
    }
    let path = canonical((*tab).path);
    // The diagnostics the range touches, in the server's columns
    let mut diags = Vec::new();
    let known = code_diag_file(app, path);
    for d in known {
        let before = d.end_line < start_line || (d.end_line == start_line && d.end_column < start_index);
        let after = d.line > end_line || (d.line == end_line && d.column > end_index);
        if before || after {
            continue;
        }
        diags.push(LspDiagnostic {
            line: d.line,
            column: server_column(app, s, path, d.line, d.column),
            end_line: d.end_line,
            end_column: server_column(app, s, path, d.end_line, d.end_column),
            severity: d.severity,
            message: d.message.clone(),
            source: d.source.clone(),
        });
    }
    let sc = server_column(app, s, path, start_line, start_index);
    let ec = server_column(app, s, path, end_line, end_index);
    let params = strdup(&lsp_params_code_action(cstr(path).unwrap_or_default(), start_line, sc, end_line, ec, &diags));
    gffi::g_free(path.cast());
    (send_to(app, tab, s, c"textDocument/codeAction", params, Func::CodeActions(func), data, None) > 0) as Gboolean
}

/// # Safety
/// As code_intel_definition().
pub unsafe fn code_intel_resolve_action(app: *mut AppData, tab: *mut EditorTab, action: Option<&LspCodeAction>,
                                        func: CodeIntelActionFunc, data: *mut c_void) -> Gboolean {
    let s = if action.is_some() { server_with(app, tab, CODE_INTEL_READY, Capability::CodeActionResolve) } else { null_mut() };
    let Some(action) = action.filter(|_| !s.is_null()) else { return FALSE };
    let params = gffi::g_strdup(action.json.as_ptr());
    (send_to(app, tab, s, c"codeAction/resolve", params, Func::CodeAction(func), data, None) > 0) as Gboolean
}

/// # Safety
/// As code_intel_definition(); `command` and `arguments` NULL or C strings.
pub unsafe extern "C" fn code_intel_execute_command(app: *mut AppData, tab: *mut EditorTab, command: *const c_char,
                                                    arguments: *const c_char) -> Gboolean {
    let s = if command.is_null() { null_mut() } else { server_with(app, tab, CODE_INTEL_READY, Capability::ExecuteCommand) };
    if s.is_null() {
        return FALSE;
    }
    let params = strdup(&lsp_params_execute_command(cstr(command).unwrap_or_default(), cstr(arguments)));
    (send_to(app, tab, s, c"workspace/executeCommand", params, Func::None, null_mut(), None) > 0) as Gboolean
}

/// workspace/applyEdit (after a command): applied to the tabs and files
unsafe extern "C" fn on_server_request(client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) -> *mut c_char {
    let app: *mut AppData = data.cast();
    if (*msg).method.as_deref() != Some(b"workspace/applyEdit") {
        return null_mut();
    }
    let Some(edit) = lsp_parse_apply_edit((*msg).params()) else { return strdup(b"{\"applied\":false}") };
    code_edits_apply(app, &edit, utf8_positions(client) != 0, None);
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
                code_diag_count(app, tab, errors, warnings);
                return gffi::g_strdup(lsp_client_get_name((*s).client));
            }
            CLIENT_STARTING => {
                let mut label = s_of((*s).name);
                label.extend_from_slice(b" (starting)");
                return strdup(&label);
            }
            _ => {}
        }
    }
    if !tab.is_null() && !(*tab).path.is_null() && code_lint_source_name(crate::glib::cstr((*tab).path).unwrap_or_default()).is_some() {
        code_diag_count(app, tab, errors, warnings);
        return gffi::g_strdup(tr_static("built-in"));
    }
    // A server that could not start or stopped: say so, not nothing
    let key = if !tab.is_null() && !(*tab).path.is_null() { server_key(intel_of(app), tab, None, None) } else { null_mut() };
    let failed = if key.is_null() {
        null_mut()
    } else {
        gffi::g_hash_table_lookup((*intel_of(app)).servers, key.cast()) as *mut Server
    };
    gffi::g_free(key.cast());
    if failed.is_null() {
        return null_mut();
    }
    let format = tr("%s (not running)");
    let format = format.as_bytes();
    let name = s_of((*failed).name);
    let mut label = Vec::new();
    match format.windows(2).position(|w| w == b"%s") {
        Some(at) => {
            label.extend_from_slice(&format[..at]);
            label.extend_from_slice(&name);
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
    let mut label = s_of(name);
    gffi::g_free(name.cast());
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
    gffi::g_hash_table_destroy(ci.servers);
    gffi::g_hash_table_destroy(ci.commands);
    gffi::g_hash_table_destroy(ci.remote_commands);
    gffi::g_hash_table_destroy(ci.remote_roots);
    (*app).code_intel = null_mut();
}

// --- Diagnostics and document follow-up ---

unsafe extern "C" fn on_server_notify(client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) {
    let app: *mut AppData = data.cast();
    if (*msg).method.as_deref() != Some(b"textDocument/publishDiagnostics") {
        return;
    }
    let Some((path, mut diags)) = lsp_parse_diagnostics((*msg).params()) else { return };
    let canon = canonical(path.as_ptr());
    if editor_find_tab(app, canon).is_null() {
        code_diag_forget(app, canon);
        gffi::g_free(canon.cast());
        return;
    }
    let utf8 = utf8_positions(client);
    for d in &mut diags {
        d.column = to_byte(app, canon, d.line, d.column, utf8);
        d.end_column = to_byte(app, canon, d.end_line, d.end_column, utf8);
    }
    code_diag_store(app, canon, null_mut(), diags);
    gffi::g_free(canon.cast());
}

/// Kept on the buffer, which the views of a split file share: the tab is
/// looked up, any view of the buffer will do
struct SyncState {
    app: *mut AppData,
    buffer: *mut gtk::GtkTextBuffer,
    timer: c_uint,
    lint_canc: *mut gio::GCancellable,
    lint_serial: c_uint,
}

struct LintJob {
    app: *mut AppData,
    buffer: *mut gtk::GtkTextBuffer, // checked through the open tabs on completion
    canon_path: *mut c_char,
    text: *mut c_char,
    serial: c_uint,
    diags: Vec<LspDiagnostic>,
}

unsafe extern "C" fn lint_job_free(data: *mut c_void) {
    let j = Box::from_raw(data as *mut LintJob);
    gffi::g_free(j.canon_path.cast());
    gffi::g_free(j.text.cast());
}

/// The first open tab on buffer
unsafe fn tab_of_buffer(app: *mut AppData, buffer: *mut gtk::GtkTextBuffer) -> *mut EditorTab {
    let mut l: *mut gffi::GList = (*app).editors.cast();
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).buffer == buffer {
            return t;
        }
        l = (*l).next;
    }
    null_mut()
}

unsafe extern "C" fn lint_worker(task: *mut gio::GTask, _src: *mut gobject::GObject, task_data: *mut c_void,
                                 canc: *mut gio::GCancellable) {
    let j = task_data as *mut LintJob;
    if gio::g_cancellable_is_cancelled(canc) != 0 {
        gio::g_task_return_boolean(task, FALSE);
        return;
    }
    (*j).diags = code_lint_check(crate::glib::cstr((*j).canon_path).unwrap_or_default(),
                                  crate::glib::cstr((*j).text).unwrap_or_default());
    gio::g_task_return_boolean(task, (gio::g_cancellable_is_cancelled(canc) == 0) as Gboolean);
}

unsafe extern "C" fn on_lint_done(_src: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task = res as *mut gio::GTask;
    let j = gio::g_task_get_task_data(task) as *mut LintJob;
    if j.is_null() || (*j).app.is_null() || (*(*j).app).code_intel.is_null() {
        return;
    }
    if gio::g_task_propagate_boolean(task, null_mut()) == 0 {
        return;
    }
    // Find an open tab still using this buffer
    let tab = tab_of_buffer((*j).app, (*j).buffer);
    if tab.is_null() {
        return;
    }
    let ss = gobject::g_object_get_data((*j).buffer.cast(), SYNC_TIMER_KEY.as_ptr()) as *mut SyncState;
    if ss.is_null() || (*ss).lint_serial != (*j).serial {
        return;
    }
    // LSP always wins if a server started in the meantime
    if !server_for((*j).app, tab, false).is_null() {
        return;
    }
    let diags = std::mem::take(&mut (*j).diags);
    code_diag_store((*j).app, (*j).canon_path, (*j).buffer, diags);
}

unsafe fn start_builtin_lint(ss: *mut SyncState, tab: *mut EditorTab) {
    if tab.is_null() || (*tab).path.is_null() || (*tab).buffer.is_null() {
        return;
    }
    if !(*ss).lint_canc.is_null() {
        gio::g_cancellable_cancel((*ss).lint_canc);
        gobject::g_object_unref((*ss).lint_canc.cast());
        (*ss).lint_canc = null_mut();
    }
    (*ss).lint_serial = (*ss).lint_serial.wrapping_add(1);
    (*ss).lint_canc = gio::g_cancellable_new();
    let text = buffer_text((*tab).buffer);
    let j = Box::new(LintJob {
        app: (*ss).app,
        buffer: (*ss).buffer,
        canon_path: canonical((*tab).path),
        text,
        serial: (*ss).lint_serial,
        diags: Vec::new(),
    });
    let task = gio::g_task_new(null_mut(), (*ss).lint_canc, Some(on_lint_done), null_mut());
    gio::g_task_set_task_data(task, Box::into_raw(j).cast(), Some(lint_job_free));
    gio::g_task_run_in_thread(task, Some(lint_worker));
    gobject::g_object_unref(task.cast());
}

unsafe extern "C" fn on_sync_timer(data: *mut c_void) -> Gboolean {
    let ss = data as *mut SyncState;
    (*ss).timer = 0;
    let tab = tab_of_buffer((*ss).app, (*ss).buffer);
    if tab.is_null() {
        return FALSE;
    }
    let s = server_for((*ss).app, tab, true);
    if !s.is_null() {
        sync_documents((*ss).app, s, tab);
    } else if !(*tab).path.is_null() && code_lint_source_name(crate::glib::cstr((*tab).path).unwrap_or_default()).is_some() {
        start_builtin_lint(ss, tab);
    }
    FALSE
}

unsafe fn schedule_sync(ss: *mut SyncState, delay: c_uint) {
    if (*ss).timer != 0 {
        gffi::g_source_remove((*ss).timer);
    }
    (*ss).timer = gffi::g_timeout_add(delay, Some(on_sync_timer), ss.cast());
}

unsafe extern "C" fn on_buffer_changed(_buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    let ss = data as *mut SyncState;
    // Only once a server runs for the tab, or for built-in structured formats
    let tab = tab_of_buffer((*ss).app, (*ss).buffer);
    if tab.is_null() {
        return;
    }
    if !server_for((*ss).app, tab, false).is_null()
        || (!(*tab).path.is_null() && code_lint_source_name(crate::glib::cstr((*tab).path).unwrap_or_default()).is_some())
    {
        schedule_sync(ss, SYNC_DELAY_MS);
    }
}

unsafe extern "C" fn sync_state_free(p: *mut c_void) {
    let ss = Box::from_raw(p as *mut SyncState);
    if ss.timer != 0 {
        gffi::g_source_remove(ss.timer);
    }
    if !ss.lint_canc.is_null() {
        gio::g_cancellable_cancel(ss.lint_canc);
        gobject::g_object_unref(ss.lint_canc.cast());
    }
}

/// # Safety
/// `app` NULL or the application; `tab` NULL or a tab.
pub unsafe extern "C" fn code_intel_attach(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*tab).path.is_null() {
        return;
    }
    let buffer = (*tab).buffer;
    if !gobject::g_object_get_data(buffer.cast(), SYNC_TIMER_KEY.as_ptr()).is_null() {
        return;
    }
    let ss = Box::into_raw(Box::new(SyncState { app, buffer, timer: 0, lint_canc: null_mut(), lint_serial: 0 }));
    gobject::g_object_set_data_full(buffer.cast(), SYNC_TIMER_KEY.as_ptr(), ss.cast(), Some(sync_state_free));
    let handler: unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut c_void) = on_buffer_changed;
    gobject::g_signal_connect_data(buffer.cast(), c"changed".as_ptr(),
                                   Some(std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler as *const ())),
                                   ss.cast(), None, 0);
    // Re-apply any diagnostics already known for this file
    let canon = canonical((*tab).path);
    if code_diag_known(app, canon) != 0 {
        code_diag_apply_buffer(app, buffer, canon);
    }
    gffi::g_free(canon.cast());
    // Start LSP server if configured, else run built-in JSON/TOML/YAML/XML checker
    if !commands_for(intel_of(app), tab).is_null() || code_lint_source_name(crate::glib::cstr((*tab).path).unwrap_or_default()).is_some() {
        schedule_sync(ss, 50);
    }
}

/// # Safety
/// As code_intel_attach().
pub unsafe extern "C" fn code_intel_detach(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() || (*app).code_intel.is_null() || tab.is_null() || (*tab).path.is_null() {
        return;
    }
    let canon = canonical((*tab).path);
    let mut still_open = false;
    let mut l: *mut gffi::GList = (*app).editors.cast();
    while !l.is_null() && !still_open {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if t.is_null() || t == tab || (*t).path.is_null() {
            continue;
        }
        let have = canonical((*t).path);
        still_open = gffi::g_strcmp0(have, canon) == 0;
        gffi::g_free(have.cast());
    }
    if !still_open {
        let s = server_for(app, tab, false);
        if !s.is_null() {
            lsp_client_close_document((*s).client, canon);
        }
        code_diag_forget(app, canon);
    }
    gffi::g_free(canon.cast());
}

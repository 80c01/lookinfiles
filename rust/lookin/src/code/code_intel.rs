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
use crate::code::lsp_client::LspClient;
use crate::code::lsp_config::{lsp_config_command, lsp_config_command_lines, lsp_config_launch_script};
use crate::code::lsp_protocol::{
    lsp_byte_to_column, lsp_column_to_byte, lsp_params_completion, lsp_params_document, lsp_params_position,
    lsp_params_rename, lsp_params_workspace_symbol, lsp_parse_completions, lsp_parse_diagnostics, lsp_parse_hover,
    lsp_parse_locations, lsp_parse_prepare_rename, lsp_parse_signature_help, lsp_parse_symbols, lsp_parse_workspace_edit,
    LspCapabilities, LspCompletionList, LspDiagnostic, LspLocation, LspMessage, LspSignature, LspSymbol, LspTextEdit,
    LspWorkspaceEdit,
};
use crate::core::app_events::{emit, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{App, app_static, AppData, EditorTab};
use crate::core::vfs::{vfs_command_words, vfs_is_remote, vfs_mount_of, vfs_remote_dir};
use crate::core::ssh_session::ssh_session_quote;
use crate::editor::editor::editor_tab_of_path;
use crate::editor::editor_defs::{app_ref, app_tabs, tab_buffer, tab_path, tab_ref};
use crate::gettext::tr;
use crate::git::git_state::{git_state_covers, git_state_in, git_state_root};
use crate::glib::{canonicalize_filename, cstr, cstring};
use crate::gtk_glue::{rust_data, set_rust_data};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_int, c_uint, CStr};
use std::ptr::null_mut;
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
    use crate::core::ssh_trace::{ssh_trace_bytes, ssh_trace_enabled};
    if ssh_trace_enabled() != 0 {
        ssh_trace_bytes(text().as_bytes());
    }
}

#[cfg(not(have_libssh))]
fn remote_trace(_text: impl FnOnce() -> String) {}

struct Server {
    client: Option<LspClient>, // None: it could not start
    name: Vec<u8>,             // program name, until the server says its own
    failed_at: i64,            // monotonic time of the failure, 0 when running
}

/// A command: its words (argv here, or the command lines tried on a remote
/// machine); None: none configured
type Command = Option<Vec<Vec<u8>>>;

#[derive(Default)]
struct CodeIntel {
    servers: HashMap<Vec<u8>, Server>,         // "root\ncommand" -> Server
    commands: HashMap<c_int, Command>,         // CodeLang -> argv
    remote_commands: HashMap<c_int, Command>,  // CodeLang -> command lines tried on a remote machine
    remote_roots: HashMap<Vec<u8>, Vec<u8>>,   // a machine's folder seen here -> its absolute path there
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

/// The state of app (made on first use when create), None for a NULL app
/// or before any use. Never borrowed across a call out of the module.
fn intel(app: App, create: bool) -> Option<Rc<RefCell<CodeIntel>>> {
    if create {
        Some(app.ext.get_or_init())
    } else {
        app.ext.get()
    }
}

fn tab_lang(tab: *mut EditorTab) -> c_int {
    match tab_path(tab) {
        Some(path) if tab_ref(tab).is_some_and(|t| t.mode.get() != MODE_ORGMODE) => code_lang_from_name(&path),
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
    table.entry(lang).or_insert_with(|| read(lang, Some(&lsp_ini()))).clone()
}

/// The commands of tab's language: argv here, the command lines to try on
/// a remote machine
fn commands_for(ci: &RefCell<CodeIntel>, tab: *mut EditorTab) -> Command {
    let lang = tab_lang(tab);
    if lang == LANG_NONE {
        return None;
    }
    let mut ci = ci.borrow_mut();
    if vfs_is_remote(&tab_path(tab).unwrap_or_default()) {
        cached(&mut ci.remote_commands, lang, lsp_config_command_lines)
    } else {
        cached(&mut ci.commands, lang, lsp_config_command)
    }
}

/// The project of a remote machine's file: the repository the explorer read
/// there (git status), else its folder
fn remote_project_root(tab: *mut EditorTab) -> Vec<u8> {
    let path = tab_path(tab).unwrap_or_default();
    let git = tab_ref(tab).and_then(|t| app_ref(t.app)).map_or(std::ptr::null(), |a| git_state_in(&a.ext));
    let c_path = cstring(&path);
    // SAFETY: NULL or the explorer's git state; a C string; the root read
    // at once
    unsafe {
        if git_state_covers(git, c_path.as_ptr()) != 0 {
            return cstr(git_state_root(git)).unwrap_or(b"(null)").to_vec();
        }
    }
    crate::glib::dirname(&path)
}

fn tab_alive(app: App, tab: *mut EditorTab) -> bool {
    !tab.is_null() && app_tabs(app).contains(&tab)
}

/// The server of a tab: its key "root\ncommand", its command and its root
struct ServerKey {
    key: Vec<u8>,
    argv: Vec<Vec<u8>>,
    root: Vec<u8>,
}

/// Server key of a tab, None without server
fn server_key(ci: &RefCell<CodeIntel>, tab: *mut EditorTab) -> Option<ServerKey> {
    let argv = commands_for(ci, tab)?;
    let path = tab_path(tab).unwrap_or_default();
    let root = if vfs_is_remote(&path) { remote_project_root(tab) } else { code_index_project_root(&path)? };
    let mut key = root.clone();
    key.push(b'\n');
    key.extend_from_slice(&argv.join(&b' '));
    Some(ServerKey { key, argv, root })
}

/// The message of an error, "-" without one
fn error_text(e: Option<&glib::Error>) -> String {
    e.map_or_else(|| "-".into(), |e| e.message().to_string())
}

/// A server on a remote machine for the project at root: the first of the
/// command lines installed there, run through ssh in a login shell (its
/// PATH: ~/.local/bin...), the paths of the messages mapped between the
/// machine's folder here and there. None when it cannot start.
fn start_remote(ci: &RefCell<CodeIntel>, lines: &[Vec<u8>], root: &[u8], on_state: crate::code::lsp_client::LspStateFunc)
                -> Option<LspClient> {
    let Some(mount) = vfs_mount_of(root) else {
        remote_trace(|| "lsp: the project is on no mounted machine".into());
        return None;
    };
    let known = ci.borrow().remote_roots.get(&mount).cloned();
    let there = match known {
        Some(t) => t,
        None => match vfs_remote_dir(&mount) {
            // one round trip, once per machine
            Ok(abs) => {
                ci.borrow_mut().remote_roots.insert(mount.clone(), abs.clone());
                abs
            }
            Err(e) => {
                remote_trace(|| format!("lsp: the machine's folder is unknown: {}", error_text(e.as_ref())));
                return None;
            }
        },
    };
    let script = lsp_config_launch_script(&lines.iter().map(Vec::as_slice).collect::<Vec<_>>());
    let mut command = b"exec \"${SHELL:-/bin/sh}\" -lc ".to_vec();
    command.extend_from_slice(&ssh_session_quote(&script));
    let argv = vfs_command_words(root, &command);
    remote_trace(|| {
        let msg = match &argv {
            Err(e) => format!(": {}", error_text(e.as_ref())),
            Ok(_) => String::new(),
        };
        format!("lsp: starting a remote server ({} command lines){msg}", lines.len())
    });
    let argv = argv.ok()?;
    let words: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
    LspClient::new_mapped(&words, Some(root), Some((&mount, &there)), Some(on_state)).ok()
}

/// The server of a tab, started when needed (start); None when none runs
fn server_for(app: App, tab: *mut EditorTab, start: bool) -> Option<LspClient> {
    let ci = intel(app, true)?;
    let Some(ServerKey { key, argv, root }) = server_key(&ci, tab) else {
        if start && vfs_is_remote(&tab_path(tab).unwrap_or_default()) {
            let lang = tab_lang(tab);
            remote_trace(|| format!("lsp: no server for this remote file (language {lang})"));
        }
        return None;
    };
    let mut gone = None; // dropped once the state is no longer borrowed
    {
        let mut c = ci.borrow_mut();
        if let Some(s) = c.servers.get_mut(&key) {
            if s.client.as_ref().map_or(CLIENT_FAILED, LspClient::state) == CLIENT_FAILED {
                if s.failed_at == 0 {
                    s.failed_at = glib::monotonic_time();
                }
                if !start || glib::monotonic_time() - s.failed_at < RESTART_DELAY_US {
                    return None;
                }
                // Try again after a while (the server may have been installed / fixed)
                gone = c.servers.remove(&key);
            }
        }
    }
    drop(gone);
    let known = ci.borrow().servers.contains_key(&key);
    if !known && start {
        let remote_root = vfs_is_remote(&root);
        if vfs_is_remote(&tab_path(tab).unwrap_or_default()) && !remote_root {
            remote_trace(|| "lsp: the project of a remote file is not on its machine".into());
        }
        // The status bar shows the server and its state
        let on_state: crate::code::lsp_client::LspStateFunc = Box::new(move |_, _| emit(app.as_raw(), APP_EVENT_STATUS_CHANGED));
        let client = if remote_root {
            start_remote(&ci, &argv, &root, on_state)
        } else {
            let words: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
            LspClient::new(&words, Some(&root), Some(on_state)).ok()
        };
        if let Some(client) = &client {
            client.set_notify_func(Some(Rc::new(move |client, msg| on_server_notify(app, client, msg))));
            client.set_request_func(Some(Rc::new(move |client, msg| on_server_request(app, client, msg))));
        }
        // a remote command line: its program is its first word
        let first = argv.first().map_or(&b""[..], Vec::as_slice);
        let program = if remote_root { first.split(|&b| b == b' ').next().unwrap_or_default() } else { first };
        let name = crate::glib::basename(program).to_vec();
        let failed_at = if client.is_none() { glib::monotonic_time() } else { 0 };
        let old = ci.borrow_mut().servers.insert(key.clone(), Server { client, name, failed_at });
        drop(old);
        emit(app.as_raw(), APP_EVENT_STATUS_CHANGED);
    }
    // emit may have shut the servers down: look again
    intel(app, false)?.borrow().servers.get(&key).and_then(|s| s.client.clone())
}

fn buffer_text(buffer: &gtk4::TextBuffer) -> Vec<u8> {
    let (s, e) = buffer.bounds();
    buffer.text(&s, &e, true).as_bytes().to_vec()
}

fn canonical(path: &[u8]) -> Vec<u8> {
    canonicalize_filename(path, None)
}

/// Send the open tabs served by this server; drop documents closed since
fn sync_documents(app: App, client: &LspClient, origin: *mut EditorTab) {
    let Some(ci) = intel(app, true) else { return };
    let origin_key = server_key(&ci, origin).map(|k| k.key);
    let mut open: HashSet<Vec<u8>> = HashSet::new();
    // origin may not be in the list yet (a tab being built)
    let mut tabs = app_tabs(app);
    if !tabs.contains(&origin) {
        tabs.insert(0, origin);
    }
    for t in tabs {
        let (Some(path), Some(buffer)) = (tab_path(t), tab_buffer(t)) else { continue };
        if t == origin || server_key(&ci, t).map(|k| k.key) == origin_key {
            let path = canonical(&path);
            client.sync_document(&path, crate::glib::until_nul(&buffer_text(&buffer)));
            open.insert(path);
        }
    }
    for path in client.documents() {
        if !open.contains(&path) {
            client.close_document(&path);
        }
    }
}

/// Text of a line of path: from its open tab, else from the file
fn line_text(app: App, path: &[u8], line: c_int) -> Vec<u8> {
    if let Some(buffer) = tab_buffer(editor_tab_of_path(app.as_raw(), path)) {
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
fn to_byte(app: App, path: &[u8], line: c_int, column: c_int, utf8: bool) -> c_int {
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

fn utf8_positions(client: &LspClient) -> bool {
    client.capabilities().is_some_and(|c| c.utf8_positions)
}

fn on_answer(client: &LspClient, msg: Option<&LspMessage>, app: App, tab: *mut EditorTab, func: Func) {
    if !tab_alive(app, tab) {
        return;
    }
    let utf8 = utf8_positions(client);
    let answered = msg.is_some();
    let result = msg.and_then(LspMessage::result);
    let tab_canon = || canonical(&tab_path(tab).unwrap_or_default());
    match func {
        Func::Locations(f) => {
            let mut locs = answered.then(|| lsp_parse_locations(result));
            for loc in locs.iter_mut().flatten() {
                loc.column = to_byte(app, loc.path.to_bytes(), loc.line, loc.column, utf8);
            }
            f(app.as_raw(), tab, locs.as_deref());
        }
        Func::Hover(f) => {
            let text = if answered { lsp_parse_hover(result) } else { None };
            f(app.as_raw(), tab, text.as_deref());
        }
        Func::Signature(f) => {
            let sig = if answered { lsp_parse_signature_help(result) } else { None };
            f(app.as_raw(), tab, sig.as_ref());
        }
        Func::Symbols(f) => {
            let mut syms = answered.then(|| lsp_parse_symbols(result));
            let path = tab_canon();
            for s in syms.iter_mut().flatten() {
                let p = s.path.as_ref().map_or(&path[..], |p| p.to_bytes());
                s.column = to_byte(app, p, s.line, s.column, utf8);
            }
            f(app.as_raw(), tab, syms.as_deref());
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
            f(app.as_raw(), tab, cl.as_ref());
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
            f(app.as_raw(), tab, PrepareRenameAnswer { ok, placeholder: p.placeholder.as_deref(), start_line: sl, start_col: sc,
                                              end_line: el, end_col: ec });
        }
        Func::Rename(f) => {
            let edit = if answered { lsp_parse_workspace_edit(result) } else { None };
            f(app.as_raw(), tab, edit.as_ref());
        }
        Func::TextEdits(f) => {
            let edits = if answered { lsp_parse_text_edits(result) } else { None };
            f(app.as_raw(), tab, answered, edits.as_deref(), utf8);
        }
        Func::CodeActions(f) => {
            let actions = if answered { lsp_parse_code_actions(result) } else { None };
            f(app.as_raw(), tab, actions.as_deref(), utf8);
        }
        Func::CodeAction(f) => {
            let action = if answered { lsp_parse_code_action(result) } else { None };
            f(app.as_raw(), tab, action.as_ref(), utf8);
        }
        Func::Result(f) => f(app.as_raw(), tab, result, utf8),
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

fn has_capability(client: &LspClient, cap: Capability) -> bool {
    if client.state() == CLIENT_STARTING {
        return true;
    }
    let Some(c) = client.capabilities() else { return false };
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

/// The server of tab, started or not as when asks (None when none can take
/// the request now)
fn usable_server(app: *mut AppData, tab: *mut EditorTab, when: c_int) -> Option<LspClient> {
    if app.is_null() || tab_path(tab).is_none() || tab_ref(tab).is_none_or(|t| t.buffer.ptr().is_null()) {
        return None;
    }
    let s = server_for(app_static(app), tab, when == CODE_INTEL_START)?;
    if when == CODE_INTEL_READY && s.state() != CLIENT_READY {
        return None;
    }
    Some(s)
}

/// A server of tab with cap, as when asks
fn server_with(app: App, tab: *mut EditorTab, when: c_int, cap: Capability) -> Option<LspClient> {
    usable_server(app.as_raw(), tab, when).filter(|s| has_capability(s, cap))
}

/// The one way requests go out: the open tabs first, then method with
/// params; the answer goes to on_answer. Returns the request id, 0 when it
/// could not be sent (func dropped).
fn send_to(app: App, tab: *mut EditorTab, s: &LspClient, method: &str, params: &[u8], func: Func) -> i64 {
    sync_documents(app, s, tab);
    let answer = Box::new(move |client: &LspClient, msg: Option<&LspMessage>| on_answer(client, msg, app, tab, func));
    s.request(method, Some(crate::glib::until_nul(params)), Some(answer))
}

/// The server column of a byte index in line of path
fn server_column(app: App, s: &LspClient, path: &[u8], line: c_int, index: c_int) -> c_int {
    lsp_byte_to_column(&line_text(app, path, line), index, utf8_positions(s))
}

/// A request on a position of tab (line, byte index)
#[allow(clippy::too_many_arguments)]
fn position_request(app: App, tab: *mut EditorTab, when: c_int, cap: Capability, method: &str, line: c_int,
                    index: c_int, include_declaration: c_int, func: Func) -> bool {
    let Some(s) = server_with(app, tab, when, cap) else { return false };
    let path = canonical(&tab_path(tab).unwrap_or_default());
    let column = server_column(app, &s, &path, line, index);
    let params = lsp_params_position(&path, line, column, include_declaration);
    send_to(app, tab, &s, method, &params, func) > 0
}

/// The definition (declaration) of the symbol at line, byte index of tab
pub fn code_intel_definition(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int, declaration: bool,
                             func: CodeIntelLocationsFunc) -> bool {
    if app.is_null() {
        return false;
    }
    let (cap, method) = if declaration {
        (Capability::Declaration, "textDocument/declaration")
    } else {
        (Capability::Definition, "textDocument/definition")
    };
    position_request(app_static(app), tab, CODE_INTEL_START, cap, method, line, index, -1, Func::Locations(func))
}

/// The references of the symbol at line, byte index of tab
pub fn code_intel_references(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                             func: CodeIntelLocationsFunc) -> bool {
    if app.is_null() {
        return false;
    }
    position_request(app_static(app), tab, CODE_INTEL_START, Capability::References, "textDocument/references", line, index, 1,
                     Func::Locations(func))
}

/// The hover text of line, byte index of tab
pub fn code_intel_hover(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int, func: CodeIntelTextFunc)
                        -> bool {
    if app.is_null() {
        return false;
    }
    position_request(app_static(app), tab, CODE_INTEL_START, Capability::Hover, "textDocument/hover", line, index, -1, Func::Hover(func))
}

/// The signature at line, byte index of tab
pub fn code_intel_signature(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                            func: CodeIntelSignatureFunc) -> bool {
    if app.is_null() {
        return false;
    }
    position_request(app_static(app), tab, CODE_INTEL_START, Capability::Signature, "textDocument/signatureHelp", line, index, -1,
                     Func::Signature(func))
}

/// The symbols of tab's file
pub fn code_intel_document_symbols(app: *mut AppData, tab: *mut EditorTab, func: CodeIntelSymbolsFunc) -> bool {
    if app.is_null() {
        return false;
    }
    let Some(s) = server_with(app_static(app), tab, CODE_INTEL_START, Capability::Symbols) else { return false };
    let params = lsp_params_document(&canonical(&tab_path(tab).unwrap_or_default()));
    send_to(app_static(app), tab, &s, "textDocument/documentSymbol", &params, Func::Symbols(func)) > 0
}

/// The symbols of the project of tab matching query: the request id (0:
/// not sent)
pub fn code_intel_workspace_symbols(app: *mut AppData, tab: *mut EditorTab, query: &[u8], func: CodeIntelSymbolsFunc)
                                    -> i64 {
    if app.is_null() {
        return 0;
    }
    let Some(s) = server_with(app_static(app), tab, CODE_INTEL_START, Capability::WorkspaceSymbols) else { return 0 };
    let params = lsp_params_workspace_symbol(query);
    send_to(app_static(app), tab, &s, "workspace/symbol", &params, Func::Symbols(func))
}

/// The completions at line, byte index of tab: the request id (0: not sent)
pub fn code_intel_completion(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                             trigger_char: Option<&CStr>, func: CodeIntelCompletionFunc) -> i64 {
    if app.is_null() {
        return 0;
    }
    let Some(s) = server_with(app_static(app), tab, CODE_INTEL_RUNNING, Capability::Completion) else { return 0 };
    let path = canonical(&tab_path(tab).unwrap_or_default());
    let column = server_column(app_static(app), &s, &path, line, index);
    let params = lsp_params_completion(&path, line, column, trigger_char.map(CStr::to_bytes));
    send_to(app_static(app), tab, &s, "textDocument/completion", &params, Func::Completion(func))
}

/// Cancel the request req_id of tab's server (its function dropped)
pub fn code_intel_cancel(app: *mut AppData, tab: *mut EditorTab, req_id: i64) {
    if app.is_null() || tab.is_null() || req_id <= 0 {
        return;
    }
    if let Some(s) = server_for(app_static(app), tab, false) {
        s.cancel(req_id);
    }
}

/// Whether tab's server (ready) renames
pub fn code_intel_supports_rename(app: *mut AppData, tab: *mut EditorTab) -> bool {
    if app.is_null() {
        return false;
    }
    server_with(app_static(app), tab, CODE_INTEL_READY, Capability::Rename).is_some()
}

/// Whether tab's server counts bytes
pub fn code_intel_utf8_positions(app: *mut AppData, tab: *mut EditorTab) -> bool {
    if app.is_null() || tab.is_null() {
        return false;
    }
    server_for(app_static(app), tab, false).is_some_and(|s| utf8_positions(&s))
}

/// Whether the symbol at line, byte index of tab can be renamed
pub fn code_intel_prepare_rename(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                 func: CodeIntelPrepareRenameFunc) -> bool {
    if app.is_null() {
        return false;
    }
    position_request(app_static(app), tab, CODE_INTEL_READY, Capability::PrepareRename, "textDocument/prepareRename", line, index, -1,
                     Func::PrepareRename(func))
}

/// The edit renaming the symbol at line, byte index of tab to new_name
pub fn code_intel_rename(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int, new_name: &[u8],
                         func: CodeIntelWorkspaceEditFunc) -> bool {
    if app.is_null() {
        return false;
    }
    let Some(s) = server_with(app_static(app), tab, CODE_INTEL_RUNNING, Capability::Rename) else { return false };
    let path = canonical(&tab_path(tab).unwrap_or_default());
    let column = server_column(app_static(app), &s, &path, line, index);
    let params = lsp_params_rename(&path, line, column, new_name);
    send_to(app_static(app), tab, &s, "textDocument/rename", &params, Func::Rename(func)) > 0
}

// --- Any request (the features added since: code_fold...) ---

/// Whether tab's server, as when asks, gives provider (None: any server;
/// unknown while it starts: true)
pub fn code_intel_provides(app: *mut AppData, tab: *mut EditorTab, when: c_int, provider: Option<&CStr>) -> bool {
    let Some(s) = usable_server(app, tab, when) else { return false };
    if s.state() == CLIENT_STARTING {
        return true; // unknown yet: try
    }
    provider.is_none_or(|p| s.capabilities().is_some_and(|c| c.provides(p.to_bytes())))
}

/// Send method to the server of tab, as when asks, if it gives provider
/// (None: any server); params makes its parameters from the canonical
/// path of tab and whether the server counts bytes (None: not sent).
/// Returns the request id, 0 when nothing was sent (params and func
/// dropped).
pub fn code_intel_request_with(app: *mut AppData, tab: *mut EditorTab, when: c_int, provider: Option<&CStr>,
                               method: &CStr, params: impl FnOnce(&CStr, bool) -> Option<Vec<u8>>,
                               func: CodeIntelResultFn) -> i64 {
    if app.is_null() {
        return 0;
    }
    if !code_intel_provides(app, tab, when, provider) {
        return 0;
    }
    let Some(s) = usable_server(app, tab, when) else { return 0 };
    let path = cstring(&canonical(&tab_path(tab).unwrap_or_default()));
    let Some(json) = params(&path, utf8_positions(&s)) else { return 0 };
    send_to(app_static(app), tab, &s, &String::from_utf8_lossy(method.to_bytes()), &json, Func::Result(func))
}

/// The server column of a byte index in line of path
pub fn code_intel_server_column(app: *mut AppData, path: &[u8], line: c_int, index: c_int, utf8: bool) -> c_int {
    lsp_byte_to_column(&line_text(app_static(app), path, line), index, utf8)
}

/// The byte index of a server column in line of path
pub fn code_intel_byte_index(app: *mut AppData, path: &[u8], line: c_int, column: c_int, utf8: bool) -> c_int {
    to_byte(app_static(app), path, line, column, utf8)
}

// --- Formatting and code actions ---
// (only with a ready server: these are asked for by a key, an answer much
// later would surprise)

/// Whether tab's server (ready) gives feature (CODE_INTEL_FORMAT...)
pub fn code_intel_supports(app: *mut AppData, tab: *mut EditorTab, feature: c_int) -> bool {
    if app.is_null() {
        return false;
    }
    let cap = match feature {
        CODE_INTEL_FORMAT => Capability::Formatting,
        CODE_INTEL_FORMAT_RANGE => Capability::RangeFormatting,
        _ => Capability::CodeAction,
    };
    server_with(app_static(app), tab, CODE_INTEL_READY, cap).is_some()
}

/// The edits formatting tab (start_line < 0: the whole file), else the range
#[allow(clippy::too_many_arguments)]
pub fn code_intel_format(app: *mut AppData, tab: *mut EditorTab, start_line: c_int, start_index: c_int, end_line: c_int,
                         end_index: c_int, tab_size: c_int, insert_spaces: bool, func: CodeIntelEditsFunc) -> bool {
    if app.is_null() {
        return false;
    }
    let range = start_line >= 0;
    let cap = if range { Capability::RangeFormatting } else { Capability::Formatting };
    let Some(s) = server_with(app_static(app), tab, CODE_INTEL_READY, cap) else { return false };
    let path = canonical(&tab_path(tab).unwrap_or_default());
    let params = if range {
        let sc = server_column(app_static(app), &s, &path, start_line, start_index);
        let ec = server_column(app_static(app), &s, &path, end_line, end_index);
        lsp_params_range_formatting(&path, start_line, sc, end_line, ec, tab_size, insert_spaces)
    } else {
        lsp_params_formatting(&path, tab_size, insert_spaces)
    };
    let method = if range { "textDocument/rangeFormatting" } else { "textDocument/formatting" };
    send_to(app_static(app), tab, &s, method, &params, Func::TextEdits(func)) > 0
}

/// The code actions of a range of tab, sent with the diagnostics it touches
pub fn code_intel_code_actions(app: *mut AppData, tab: *mut EditorTab, start_line: c_int, start_index: c_int,
                               end_line: c_int, end_index: c_int, func: CodeIntelActionsFunc) -> bool {
    if app.is_null() {
        return false;
    }
    let Some(s) = server_with(app_static(app), tab, CODE_INTEL_READY, Capability::CodeAction) else { return false };
    let path = canonical(&tab_path(tab).unwrap_or_default());
    // The diagnostics the range touches, in the server's columns
    let mut diags = Vec::new();
    for d in code_diag_file(app, &path) {
        let before = d.end_line < start_line || (d.end_line == start_line && d.end_column < start_index);
        let after = d.line > end_line || (d.line == end_line && d.column > end_index);
        if before || after {
            continue;
        }
        diags.push(LspDiagnostic {
            line: d.line,
            column: server_column(app_static(app), &s, &path, d.line, d.column),
            end_line: d.end_line,
            end_column: server_column(app_static(app), &s, &path, d.end_line, d.end_column),
            severity: d.severity,
            message: d.message,
            source: d.source,
        });
    }
    let sc = server_column(app_static(app), &s, &path, start_line, start_index);
    let ec = server_column(app_static(app), &s, &path, end_line, end_index);
    let params = lsp_params_code_action(&path, start_line, sc, end_line, ec, &diags);
    send_to(app_static(app), tab, &s, "textDocument/codeAction", &params, Func::CodeActions(func)) > 0
}

/// The action resolved (its edit) by tab's server
pub fn code_intel_resolve_action(app: *mut AppData, tab: *mut EditorTab, action: Option<&LspCodeAction>,
                                 func: CodeIntelActionFunc) -> bool {
    if app.is_null() {
        return false;
    }
    let Some(action) = action else { return false };
    let Some(s) = server_with(app_static(app), tab, CODE_INTEL_READY, Capability::CodeActionResolve) else { return false };
    send_to(app_static(app), tab, &s, "codeAction/resolve", action.json.to_bytes(), Func::CodeAction(func)) > 0
}

/// Run a command of tab's server, with its arguments (JSON)
pub fn code_intel_execute_command(app: *mut AppData, tab: *mut EditorTab, command: &[u8], arguments: Option<&[u8]>)
                                  -> bool {
    if app.is_null() {
        return false;
    }
    let Some(s) = server_with(app_static(app), tab, CODE_INTEL_READY, Capability::ExecuteCommand) else { return false };
    let params = lsp_params_execute_command(command, arguments);
    send_to(app_static(app), tab, &s, "workspace/executeCommand", &params, Func::None) > 0
}

/// workspace/applyEdit (after a command): applied to the tabs and files
fn on_server_request(app: App, client: &LspClient, msg: &LspMessage) -> Option<Vec<u8>> {
    if msg.method.as_deref() != Some(b"workspace/applyEdit") {
        return None;
    }
    let Some(edit) = lsp_parse_apply_edit(msg.params()) else { return Some(b"{\"applied\":false}".to_vec()) };
    code_edits_apply(app.as_raw(), &edit, utf8_positions(client), None);
    Some(b"{\"applied\":true}".to_vec())
}

/// The capabilities of tab's server when it runs, read by f
fn with_caps<T>(app: *mut AppData, tab: *mut EditorTab, f: impl FnOnce(&LspCapabilities) -> T) -> Option<T> {
    let s = if app.is_null() { None } else { server_for(app_static(app), tab, false) }?;
    s.capabilities().map(f)
}

/// The characters starting a signature help
pub fn code_intel_signature_triggers(app: *mut AppData, tab: *mut EditorTab) -> Vec<u8> {
    with_caps(app, tab, |c| c.signature_triggers.to_bytes().to_vec()).filter(|t| !t.is_empty())
                                                                    .unwrap_or_else(|| b"(,".to_vec())
}

/// The characters starting a completion (None: none known)
pub fn code_intel_completion_triggers(app: *mut AppData, tab: *mut EditorTab) -> Option<Vec<u8>> {
    with_caps(app, tab, |c| c.completion_triggers.to_bytes().to_vec()).filter(|t| !t.is_empty())
}

/// The name of tab's server ("name (starting)", "name (not running)",
/// "built-in"; None: none) and the errors and warnings of its file
pub fn code_intel_server_status(app: *mut AppData, tab: *mut EditorTab) -> (Option<Vec<u8>>, c_uint, c_uint) {
    if app.is_null() {
        return (None, 0, 0);
    }
    let Some(ci) = intel(app_static(app), false) else { return (None, 0, 0) };
    if let Some(s) = server_for(app_static(app), tab, false) {
        match s.state() {
            CLIENT_READY => {
                let (e, w) = code_diag_count(app, tab);
                return (Some(s.name()), e, w);
            }
            CLIENT_STARTING => {
                let key = server_key(&ci, tab).map(|k| k.key).unwrap_or_default();
                let mut label = ci.borrow().servers.get(&key).map(|s| s.name.clone()).unwrap_or_default();
                label.extend_from_slice(b" (starting)");
                return (Some(label), 0, 0);
            }
            _ => {}
        }
    }
    if tab_path(tab).is_some_and(|p| code_lint_source_name(&p).is_some()) {
        let (e, w) = code_diag_count(app, tab);
        return (Some(tr("built-in").into_bytes()), e, w);
    }
    // A server that could not start or stopped: say so, not nothing
    let key = if tab_path(tab).is_some() { server_key(&ci, tab) } else { None };
    let Some(name) = key.and_then(|k| ci.borrow().servers.get(&k.key).map(|s| s.name.clone())) else {
        return (None, 0, 0);
    };
    let format = tr("%s (not running)");
    let format = format.as_bytes();
    let mut label = Vec::new();
    match format.windows(2).position(|w| w == b"%s") {
        Some(at) => {
            label.extend_from_slice(&format[..at]);
            label.extend_from_slice(&name);
            label.extend_from_slice(&format[at + 2..]);
        }
        None => label.extend_from_slice(format),
    }
    (Some(label), 0, 0)
}

/// The status bar's label of tab's server: its name and the errors and
/// warnings of the file (None: no server)
pub fn code_intel_server_label(app: *mut AppData, tab: *mut EditorTab) -> Option<String> {
    let (name, errors, warnings) = code_intel_server_status(app, tab);
    let mut label = String::from_utf8_lossy(&name?).into_owned();
    if errors == 0 && warnings == 0 {
        return Some(label);
    }
    label.push(':');
    if errors > 0 {
        label.push_str(&format!(" {errors} error{}", if errors > 1 { "s" } else { "" }));
    }
    if warnings > 0 {
        let comma = if errors > 0 { "," } else { "" };
        label.push_str(&format!("{comma} {warnings} warning{}", if warnings > 1 { "s" } else { "" }));
    }
    Some(label)
}

/// The servers shut down (application exit; a new one starts on demand)
pub fn code_intel_shutdown(app: *mut AppData) {
    if !app.is_null() {
        drop(app_static(app).ext.take::<RefCell<CodeIntel>>());
    }
}

// --- Diagnostics and document follow-up ---

fn on_server_notify(app: App, client: &LspClient, msg: &LspMessage) {
    if msg.method.as_deref() != Some(b"textDocument/publishDiagnostics") {
        return;
    }
    let Some((path, mut diags)) = lsp_parse_diagnostics(msg.params()) else { return };
    let canon = canonical(path.to_bytes());
    if editor_tab_of_path(app.as_raw(), &canon).is_null() {
        code_diag_forget(app.as_raw(), &canon);
        return;
    }
    let utf8 = utf8_positions(client);
    for d in &mut diags {
        d.column = to_byte(app, &canon, d.line, d.column, utf8);
        d.end_column = to_byte(app, &canon, d.end_line, d.end_column, utf8);
    }
    code_diag_store(app.as_raw(), &canon, None, diags);
}

/// Kept on the buffer, which the views of a split file share: the tab is
/// looked up, any view of the buffer will do
struct SyncState {
    app: *mut AppData,
    buffer: glib::WeakRef<gtk4::TextBuffer>, // compared with the tabs' buffers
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

/// The first open tab on buffer (NULL: none)
fn tab_of_buffer(app: App, buffer: *mut gtk4::ffi::GtkTextBuffer) -> *mut EditorTab {
    if buffer.is_null() {
        return null_mut();
    }
    app_tabs(app).into_iter().find(|&t| tab_ref(t).is_some_and(|t| t.buffer.ptr() == buffer)).unwrap_or(null_mut())
}

impl SyncState {
    /// The buffer's address, compared with the tabs' (NULL once it is gone)
    fn buffer_ptr(&self) -> *mut gtk4::ffi::GtkTextBuffer {
        self.buffer.upgrade().map_or(null_mut(), |b| b.as_ptr())
    }
}

/// The built-in checker of tab's text, on a thread; its diagnostics stored
/// when the buffer still has this check's state and no server started
fn start_builtin_lint(ss: &Rc<SyncState>, tab: *mut EditorTab) {
    let (Some(path), Some(buffer)) = (tab_path(tab), tab_buffer(tab)) else { return };
    if let Some(canc) = ss.lint_canc.take() {
        canc.cancel();
    }
    ss.lint_serial.set(ss.lint_serial.get().wrapping_add(1));
    let canc = gio::Cancellable::new();
    ss.lint_canc.replace(Some(canc.clone()));
    let text = buffer_text(&buffer);
    let canon_path = canonical(&path);
    let (app, serial, weak) = (ss.app, ss.lint_serial.get(), Rc::downgrade(ss));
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
        lint_done(app_static(app), &weak, serial, &canon_path, diags);
    });
}

fn lint_done(app: App, ss: &Weak<SyncState>, serial: c_uint, canon_path: &[u8], diags: Vec<LspDiagnostic>) {
    if intel(app, false).is_none() {
        return;
    }
    let Some(ss) = ss.upgrade() else { return };
    let Some(buffer) = ss.buffer.upgrade() else { return };
    // Find an open tab still using this buffer
    let tab = tab_of_buffer(app, buffer.as_ptr());
    if tab.is_null() || ss.lint_serial.get() != serial {
        return;
    }
    // LSP always wins if a server started in the meantime
    if server_for(app, tab, false).is_some() {
        return;
    }
    code_diag_store(app.as_raw(), canon_path, Some(&buffer), diags);
}

fn on_sync_timer(ss: &Rc<SyncState>) {
    let tab = tab_of_buffer(app_static(ss.app), ss.buffer_ptr());
    if tab.is_null() {
        return;
    }
    if let Some(s) = server_for(app_static(ss.app), tab, true) {
        sync_documents(app_static(ss.app), &s, tab);
    } else if tab_path(tab).is_some_and(|p| code_lint_source_name(&p).is_some()) {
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
        on_sync_timer(&ss);
    });
    ss.timer.replace(Some(id));
}

fn on_buffer_changed(ss: &Rc<SyncState>) {
    // Only once a server runs for the tab, or for built-in structured formats
    let tab = tab_of_buffer(app_static(ss.app), ss.buffer_ptr());
    if tab.is_null() {
        return;
    }
    if server_for(app_static(ss.app), tab, false).is_some() || tab_path(tab).is_some_and(|p| code_lint_source_name(&p).is_some()) {
        schedule_sync(ss, SYNC_DELAY_MS);
    }
}

/// Follow tab: its edits sent to its server (started), else checked by the
/// built-in checker; the diagnostics known for its file underlined
pub fn code_intel_attach(app: *mut AppData, tab: *mut EditorTab) {
    let (Some(path), Some(buffer)) = (tab_path(tab), tab_buffer(tab)) else { return };
    if app.is_null() {
        return;
    }
    let Some(ci) = intel(app_static(app), true) else { return };
    if rust_data::<_, SyncState>(&buffer, SYNC_TIMER_KEY).is_some() {
        return;
    }
    let ss = Rc::new(SyncState { app, buffer: buffer.downgrade(), timer: RefCell::new(None),
                                 lint_canc: RefCell::new(None), lint_serial: Cell::new(0) });
    // the buffer owns the state and drops it with itself
    set_rust_data(&buffer, SYNC_TIMER_KEY, ss.clone());
    let weak = Rc::downgrade(&ss);
    buffer.connect_changed(move |_| {
        if let Some(ss) = weak.upgrade() {
            on_buffer_changed(&ss);
        }
    });
    // Re-apply any diagnostics already known for this file
    let canon = canonical(&path);
    if code_diag_known(app, &canon) {
        code_diag_apply_buffer(app, &buffer, &canon);
    }
    // Start LSP server if configured, else run built-in JSON/TOML/YAML/XML checker
    if commands_for(&ci, tab).is_some() || code_lint_source_name(&path).is_some() {
        schedule_sync(&ss, 50);
    }
}

/// Stop following tab: its document closed on its server and its
/// diagnostics forgotten, unless another tab has its file
pub fn code_intel_detach(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() {
        return;
    }
    let Some(path) = tab_path(tab) else { return };
    if intel(app_static(app), false).is_none() {
        return;
    }
    let canon = canonical(&path);
    let still_open = app_tabs(app).into_iter().any(|t| t != tab && tab_path(t).is_some_and(|p| canonical(&p) == canon));
    if !still_open {
        if let Some(s) = server_for(app_static(app), tab, false) {
            s.close_document(&canon);
        }
        code_diag_forget(app, &canon);
    }
}

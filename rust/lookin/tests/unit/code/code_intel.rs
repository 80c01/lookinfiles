//! code_intel, with a fake language server (support::fake_lsp): no server
//! configured; a server started by a tab (its name while it starts, then
//! the one it gives), the open tab sent before a request, positions sent in
//! UTF-16 and the answer's columns turned into byte indexes with the line
//! of the open tab or of the file; a capability the server lacks refused
//! once it is ready (tried while it starts); an edit sent after the delay;
//! diagnostics stored with byte columns (and counted in the label), those
//! of a file not open forgotten; the server's workspace/applyEdit applied
//! to the tab (and a bad one refused); a cancelled completion;
//! code_intel_request (no params, a provider lacking, the tab closed before
//! the answer: data freed, no call); code actions sent with the diagnostics
//! they touch; detach closing the document; shutdown and a new server; a
//! program that cannot start (not running); the built-in checker of a JSON
//! tab; the columns of a closed file (a byte column inside a character
//! moved to its start).

use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::text::{set_text, text};
use crate::support::widget_tree::unref;
use crate::support::{borrowed, cstr, fake_lsp, owned, set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use lookin::code::code_diag::{code_diag_file, code_diag_known, code_diag_shutdown, code_diag_store};
use lookin::code::code_intel::{
    code_intel_attach, code_intel_byte_index, code_intel_cancel, code_intel_code_actions, code_intel_completion,
    code_intel_completion_triggers, code_intel_definition, code_intel_detach, code_intel_hover, code_intel_provides,
    code_intel_request, code_intel_server_column, code_intel_server_label, code_intel_shutdown,
    code_intel_signature_triggers, code_intel_utf8_positions, CodeIntelActionsFunc, CODE_INTEL_READY, CODE_INTEL_RUNNING, CODE_INTEL_START,
};
use lookin::code::lsp_actions::LspCodeAction;
use lookin::code::lsp_protocol::{LspCompletionList, LspLocation};
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_defs::EDITOR_MODE_ORGMODE;
use lookin::formats::json_view::JsonValue;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "code_intel",
    display: true,
    cases: &[
        ("none", none),
        ("server", server),
        ("not_running", not_running),
        ("builtin", builtin),
        ("columns", columns),
    ],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static PROJECT: RefCell<String> = const { RefCell::new(String::new()) };
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

const CAPS: &str = concat!(
    "{\"name\":\"Fake Server\",\"capabilities\":{\"definitionProvider\":true,\"completionProvider\":{},",
    "\"codeActionProvider\":true,\"foldingRangeProvider\":true}}"
);

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(Some("clangd"), Some("c"));
    PROJECT.set(tmp_dir("intel-test-XXXXXX").to_str().unwrap().to_string());
}

fn fini() {
    fake_lsp::cleanup();
    let _ = std::fs::remove_dir_all(project());
}

fn project() -> String {
    PROJECT.with_borrow(String::clone)
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn calls_clear() {
    CALLS.with_borrow_mut(String::clear);
}

fn calls_push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

fn in_project(name: &str) -> String {
    PathBuf::from(project()).join(name).to_str().unwrap().to_string()
}

fn write_project(name: &str, text: &str) {
    set_contents(in_project(name), text);
}

struct World {
    app: *mut AppData,
    tab: *mut EditorTab,
}

fn tab_new(app: *mut AppData, name: &str, content: &str) -> *mut EditorTab {
    // SAFETY: a zeroed EditorTab added to the app's tabs
    unsafe {
        let t = glib::ffi::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
        (*t).app = app;
        (*t).path = gstr(&in_project(name));
        (*t).buffer = g::gtk_text_buffer_new(null_mut());
        set_text((*t).buffer, content);
        (*app).editors = glib::ffi::g_list_append((*app).editors.cast(), t.cast()).cast();
        t
    }
}

fn tab_free(app: *mut AppData, t: *mut EditorTab) {
    // SAFETY: a tab of tab_new(), freed once
    unsafe {
        (*app).editors = glib::ffi::g_list_remove((*app).editors.cast(), t.cast()).cast();
        unref((*t).buffer);
        glib::ffi::g_free((*t).path.cast());
        glib::ffi::g_free(t.cast());
    }
}

fn world_new(name: &str, content: &str) -> World {
    fake_lsp::reset();
    let app = app_new();
    let tab = tab_new(app, name, content);
    calls_clear();
    World { app, tab }
}

fn world_free(w: World) {
    // SAFETY: the world's app and its tabs
    unsafe {
        code_intel_shutdown(w.app);
        while !(*w.app).editors.is_null() {
            tab_free(w.app, (*(*w.app).editors.cast::<glib::ffi::GList>()).data.cast());
        }
        code_diag_shutdown(w.app);
        glib::ffi::g_free(w.app.cast());
    }
}

fn label(w: &World) -> Option<String> {
    // SAFETY: the world's app and tab
    unsafe { owned(code_intel_server_label(w.app, w.tab)) }
}

unsafe fn on_locations(_app: *mut AppData, _tab: *mut EditorTab, locs: Option<&[LspLocation]>, data: *mut c_void) {
    calls_push(&format!("[locations {}", data as usize as i32));
    for l in locs.unwrap_or_default() {
        let path = l.path.to_str().unwrap();
        calls_push(&format!(" {}:{}:{}", &path[path.rfind('/').unwrap() + 1..], l.line, l.column));
    }
    calls_push("]");
}

unsafe fn on_completion(_app: *mut AppData, _tab: *mut EditorTab, _list: Option<&LspCompletionList>, data: *mut c_void) {
    calls_push(&format!("[completion {}]", data as usize as i32));
}

unsafe extern "C" fn on_result(_app: *mut AppData, _tab: *mut EditorTab, result: *const JsonValue, utf8: c_int,
                               data: *mut c_void) {
    let json = result.as_ref().map_or_else(|| "NULL".to_string(), |r| String::from_utf8(r.to_json()).unwrap());
    calls_push(&format!("[result {} u{utf8} {json}]", data as usize as i32));
}

unsafe extern "C" fn on_destroy(data: *mut c_void) {
    calls_push(&format!("[destroy {}]", data as usize as i32));
}

unsafe extern "C" fn params_doc(_app: *mut AppData, _tab: *mut EditorTab, path: *const c_char, _utf8: c_int,
                                data: *mut c_void) -> *mut c_char {
    if data.is_null() {
        return null_mut();
    }
    gstr(&format!("{{\"textDocument\":{{\"uri\":\"file://{}\"}}}}", borrowed(path).unwrap()))
}

/// An answer to code actions, logged with n
fn on_actions(n: i32) -> CodeIntelActionsFunc {
    Box::new(move |_app, _tab, actions: Option<&[LspCodeAction]>, _utf8| {
        calls_push(&format!("[actions {} {}]", n, actions.map_or(0, <[_]>::len)));
    })
}

/// Whether the server's log has the line
fn logged(line: &str) -> bool {
    fake_lsp::lines().iter().any(|l| l == line)
}

fn buffer_text(t: *mut EditorTab) -> String {
    // SAFETY: a tab
    text(unsafe { (*t).buffer })
}

fn data(n: usize) -> *mut c_void {
    n as *mut c_void
}

fn definition(w: &World, line: i32, index: i32, n: Option<usize>) -> bool {
    let d = data(n.unwrap_or(0)) as usize;
    // SAFETY: the world's app and tab
    // SAFETY: the answer's app and tab
    let answer = Box::new(move |a, t, l: Option<&[LspLocation]>| unsafe { on_locations(a, t, l, d as *mut c_void) });
    // SAFETY: the world's app and tab
    unsafe { code_intel_definition(w.app, w.tab, line, index, 0, answer) != 0 }
}

fn provides(w: &World, when: c_int, provider: Option<&str>) -> bool {
    let p = provider.map(cstr);
    // SAFETY: the world's app and tab; a C string or NULL
    unsafe { code_intel_provides(w.app, w.tab, when, p.as_ref().map_or(null(), |p| p.as_ptr())) != 0 }
}

fn request(app: *mut AppData, tab: *mut EditorTab, provider: Option<&str>, method: &str, n: usize) -> i64 {
    let p = provider.map(cstr);
    let m = cstr(method);
    // SAFETY: an app and tab; C strings; callbacks of the right types
    unsafe {
        code_intel_request(app, tab, CODE_INTEL_READY, p.as_ref().map_or(null(), |p| p.as_ptr()), m.as_ptr(),
                           Some(params_doc), Some(on_result), data(n), Some(on_destroy))
    }
}

fn none() {
    if no_display() {
        return;
    }
    fake_lsp::serve(None);
    let w = world_new("main.c", "int x;\n");
    assert_eq!(label(&w), None);
    assert!(!definition(&w, 0, 0, None));
    assert!(!provides(&w, CODE_INTEL_START, None));
    assert_eq!(label(&w), None);
    // SAFETY: the world's app and tab
    unsafe {
        assert_eq!(borrowed(code_intel_signature_triggers(w.app, w.tab)), Some("(,"));
        assert!(code_intel_completion_triggers(w.app, w.tab).is_null());
    }
    assert_eq!(fake_lsp::count("initialize"), 0);
    // Org-mode: no server even when one is configured
    fake_lsp::serve(Some("c"));
    // SAFETY: the world's app and tab
    unsafe {
        code_intel_shutdown(w.app);
        (*w.tab).mode = EDITOR_MODE_ORGMODE;
    }
    assert!(!provides(&w, CODE_INTEL_START, None));
    world_free(w);
}

fn server() {
    if no_display() {
        return;
    }
    fake_lsp::serve(Some("c"));
    fake_lsp::write("caps.json", CAPS);
    // The closed file of the answer, its text not the one of a tab
    write_project("other.c", "/* été */ int y;\n");
    write_project("main.c", "on disk\n");
    let w = world_new("main.c", "int été = 1;\nint main(void) { return été; }\n");
    // SAFETY: the world's app and tab
    unsafe { code_intel_attach(w.app, w.tab) };
    // Starting: the program's name; then the server's
    fake_lsp::spin_until(|| fake_lsp::count("initialize") == 1);
    let l = label(&w);
    assert!(l.as_deref() == Some("clangd (starting)") || l.as_deref() == Some("Fake Server"));
    // Unknown while it starts: tried
    if !provides(&w, CODE_INTEL_READY, None) {
        assert!(provides(&w, CODE_INTEL_RUNNING, Some("hoverProvider")));
    }
    fake_lsp::spin_until(|| provides(&w, CODE_INTEL_READY, None));
    assert_eq!(label(&w).as_deref(), Some("Fake Server"));
    assert!(provides(&w, CODE_INTEL_READY, Some("definitionProvider")));
    assert!(!provides(&w, CODE_INTEL_READY, Some("hoverProvider")));
    // SAFETY: the world's app and tab
    unsafe {
        assert_eq!(code_intel_hover(w.app, w.tab, 0, 0, Box::new(|_, _, _| {})), 0);
        assert_eq!(code_intel_utf8_positions(w.app, w.tab), 0);
    }
    let (_, params) = fake_lsp::wait("textDocument/didOpen", 0);
    assert!(params.contains("int main(void)"));
    let uri = format!("\"uri\":\"file://{}/main.c\"", project());
    assert!(params.contains(&uri));

    // A definition: the column in UTF-16 (two 2-byte characters before)
    assert!(definition(&w, 1, 27, Some(1)));
    let (id, params) = fake_lsp::wait("textDocument/definition", 0);
    let (line, character) = fake_lsp::position(&params);
    assert_eq!(line, 1);
    assert_eq!(character, 26);
    let p = project();
    let answer = format!(
        "[{{\"uri\":\"file://{p}/other.c\",\"range\":{{\"start\":{{\"line\":0,\"character\":7}},\
         \"end\":{{\"line\":0,\"character\":7}}}}}},{{\"uri\":\"file://{p}/main.c\",\"range\":\
         {{\"start\":{{\"line\":0,\"character\":6}},\"end\":{{\"line\":0,\"character\":6}}}}}}]"
    );
    fake_lsp::reply(id, Some(&answer));
    fake_lsp::spin_until(|| !calls().is_empty());
    assert_eq!(calls(), "[locations 1 other.c:0:9 main.c:0:7]");
    calls_clear();

    // An edit: sent after the delay
    // SAFETY: the world's tab
    unsafe {
        let b = (*w.tab).buffer;
        let mut end = crate::support::text::iter();
        g::gtk_text_buffer_get_end_iter(b, &mut end);
        g::gtk_text_buffer_insert(b, &mut end, c"// added\n".as_ptr(), -1);
    }
    let (_, params) = fake_lsp::wait("textDocument/didChange", 0);
    assert!(params.contains("// added"));

    // Diagnostics: byte columns, counted; those of a file not open forgotten
    fake_lsp::send(&format!(
        "{{\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"file://{p}/main.c\",\
         \"diagnostics\":[{{\"range\":{{\"start\":{{\"line\":0,\"character\":4}},\"end\":{{\"line\":0,\
         \"character\":6}}}},\"severity\":1,\"message\":\"bad\"}}]}}}}"
    ));
    fake_lsp::barrier();
    let canon = cstr(&in_project("main.c"));
    // SAFETY: the world's app; the diagnostics read before the tables change
    unsafe {
        let d = code_diag_file(w.app, canon.as_ptr());
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].column, 4);
        assert_eq!(d[0].end_column, 7);
    }
    assert_eq!(label(&w).as_deref(), Some("Fake Server: 1 error"));
    let other_s = in_project("other.c");
    let other = cstr(&other_s);
    // SAFETY: the world's app, a C string
    unsafe {
        code_diag_store(w.app, other.as_ptr(), null_mut(), Vec::new());
        assert_ne!(code_diag_known(w.app, other.as_ptr()), 0);
    }
    fake_lsp::send(&format!(
        "{{\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"file://{other_s}\",\"diagnostics\":[]}}}}"
    ));
    fake_lsp::barrier();
    // SAFETY: the world's app, a C string
    assert_eq!(unsafe { code_diag_known(w.app, other.as_ptr()) }, 0);

    // Code actions: the diagnostics they touch sent along
    // SAFETY: the world's app and tab
    assert_ne!(unsafe { code_intel_code_actions(w.app, w.tab, 0, 0, 0, 5, on_actions(2)) }, 0);
    let (id, params) = fake_lsp::wait("textDocument/codeAction", 0);
    assert!(params.contains("\"message\":\"bad\""));
    assert!(params.contains("\"character\":4"));
    fake_lsp::reply(id, Some("[{\"title\":\"Fix\"}]"));
    fake_lsp::spin_until(|| !calls().is_empty());
    assert_eq!(calls(), "[actions 2 1]");
    calls_clear();
    // SAFETY: the world's app and tab
    assert_ne!(unsafe { code_intel_code_actions(w.app, w.tab, 1, 0, 1, 3, on_actions(3)) }, 0);
    let (_, params) = fake_lsp::wait("textDocument/codeAction", 1);
    assert!(params.contains("\"diagnostics\":[]"));

    // The server's edit applied; a bad one refused
    fake_lsp::send(&format!(
        "{{\"id\":77,\"method\":\"workspace/applyEdit\",\"params\":{{\"edit\":{{\"changes\":{{\
         \"file://{p}/main.c\":[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\"end\":{{\
         \"line\":0,\"character\":3}}}},\"newText\":\"long\"}}]}}}}}}}}"
    ));
    fake_lsp::send("{\"id\":78,\"method\":\"workspace/applyEdit\",\"params\":{}}");
    fake_lsp::barrier();
    assert!(buffer_text(w.tab).starts_with("long été"));
    fake_lsp::spin_until(|| logged("response 77 {\"applied\":true}"));
    fake_lsp::spin_until(|| logged("response 78 {\"applied\":false}"));

    // A completion cancelled
    // SAFETY: the world's app and tab
    let id = unsafe { code_intel_completion(w.app, w.tab, 0, 0, null(), Some(on_completion), data(4)) };
    assert!(id > 0);
    fake_lsp::wait("textDocument/completion", 0);
    // SAFETY: the world's app and tab
    unsafe { code_intel_cancel(w.app, w.tab, id) };
    let (_, params) = fake_lsp::wait("$/cancelRequest", 0);
    assert_eq!(params, format!("{{\"id\":{id}}}"));

    // Any request: no params, a provider lacking (data freed); answered
    assert_eq!(request(w.app, w.tab, None, "x/y", 0), 0);
    assert_eq!(request(w.app, w.tab, Some("hoverProvider"), "x/y", 5), 0);
    assert_eq!(calls(), "[destroy 0][destroy 5]");
    calls_clear();
    assert!(request(w.app, w.tab, Some("foldingRangeProvider"), "x/fold", 6) > 0);
    let (id, params) = fake_lsp::wait("x/fold", 0);
    assert!(params.contains(&uri));
    fake_lsp::reply(id, Some("[1,2]"));
    fake_lsp::spin_until(|| calls().ends_with("[destroy 6]"));
    assert_eq!(calls(), "[result 6 u0 [1,2]][destroy 6]");
    calls_clear();

    // The tab gone before the answer: no call, data freed
    let second = tab_new(w.app, "util.c", "int u;\n");
    assert!(request(w.app, second, None, "x/gone", 7) > 0);
    let id = fake_lsp::wait("x/gone", 0).0;
    let (_, params) = fake_lsp::wait("textDocument/didOpen", 1);
    assert!(params.contains("util.c"));
    tab_free(w.app, second);
    fake_lsp::reply(id, Some("1"));
    fake_lsp::spin_until(|| !calls().is_empty());
    assert_eq!(calls(), "[destroy 7]");
    calls_clear();
    // util.c closed at the next request
    // SAFETY: the world's app and tab
    // SAFETY: the answer's app and tab
    let answer = Box::new(|a, t, l: Option<&[LspLocation]>| unsafe { on_locations(a, t, l, null_mut()) });
    // SAFETY: the world's app and tab
    unsafe { code_intel_definition(w.app, w.tab, 0, 0, 0, answer) };
    let (_, params) = fake_lsp::wait("textDocument/didClose", 0);
    assert!(params.contains("util.c"));

    // Detached: closed, its diagnostics forgotten
    // SAFETY: the world's app and tab
    unsafe { code_intel_detach(w.app, w.tab) };
    let (_, params) = fake_lsp::wait("textDocument/didClose", 1);
    assert!(params.contains(&uri));
    // SAFETY: the world's app, a C string
    assert_eq!(unsafe { code_diag_known(w.app, canon.as_ptr()) }, 0);

    // Shut down: a new server for the next request
    // SAFETY: the world's app
    unsafe { code_intel_shutdown(w.app) };
    fake_lsp::wait("exit", 0);
    assert!(definition(&w, 0, 0, None));
    fake_lsp::spin_until(|| fake_lsp::count("initialize") == 2);
    world_free(w);
}

fn not_running() {
    if no_display() {
        return;
    }
    // A program that ends at once
    let base = fake_lsp::dir().parent().unwrap().to_path_buf();
    let program = base.join("bin").join("broken-ls");
    set_contents(&program, "#!/bin/sh\nexit 1\n");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let ini = fake_lsp::config().join("lookinfiles").join("lsp.ini");
    set_contents(&ini, &format!("[servers]\nc={}\n", program.to_str().unwrap()));
    let w = world_new("main.c", "int x;\n");
    // Tried while it starts, then not running
    assert!(definition(&w, 0, 0, Some(8)));
    fake_lsp::spin_until(|| label(&w).as_deref() == Some("broken-ls (not running)"));
    // The request answered with nothing
    fake_lsp::spin_until(|| !calls().is_empty());
    assert_eq!(calls(), "[locations 8]");
    // Not started again at once
    assert!(!definition(&w, 0, 0, None));
    assert!(!provides(&w, CODE_INTEL_START, None));
    world_free(w);
    fake_lsp::serve(Some("c"));
}

fn builtin() {
    if no_display() {
        return;
    }
    fake_lsp::serve(None);
    let w = world_new("data.json", "{\"a\": [1, 2}\n");
    // SAFETY: the world's app and tab
    unsafe { code_intel_attach(w.app, w.tab) };
    let canon = cstr(&in_project("data.json"));
    // SAFETY: the world's app, a C string
    fake_lsp::spin_until(|| unsafe { code_diag_known(w.app, canon.as_ptr()) } != 0);
    assert!(label(&w).unwrap().starts_with("built-in: 1 error"));
    // Fixed: no diagnostic after the delay
    // SAFETY: the world's tab
    set_text(unsafe { (*w.tab).buffer }, "{\"a\": [1, 2]}\n");
    fake_lsp::spin_until(|| label(&w).as_deref() == Some("built-in"));
    world_free(w);
    fake_lsp::serve(Some("c"));
}

fn columns() {
    if no_display() {
        return;
    }
    write_project("cols.c", "a\né😀x\n");
    let path = cstr(&in_project("cols.c"));
    let app = app_new();
    let missing = cstr(&in_project("missing.c"));
    // SAFETY: an app, C strings
    unsafe {
        assert_eq!(code_intel_server_column(app, path.as_ptr(), 1, 6, 0), 3);
        assert_eq!(code_intel_server_column(app, path.as_ptr(), 1, 6, 1), 6);
        assert_eq!(code_intel_byte_index(app, path.as_ptr(), 1, 3, 0), 6);
        assert_eq!(code_intel_byte_index(app, path.as_ptr(), 1, 1, 0), 2);
        // A byte column inside a character: its start (tags there abort GTK)
        assert_eq!(code_intel_byte_index(app, path.as_ptr(), 1, 1, 1), 0);
        assert_eq!(code_intel_byte_index(app, path.as_ptr(), 1, 4, 1), 2);
        assert_eq!(code_intel_byte_index(app, path.as_ptr(), 1, 6, 1), 6);
        assert_eq!(code_intel_byte_index(app, path.as_ptr(), 1, 99, 1), 7);
        assert_eq!(code_intel_byte_index(app, path.as_ptr(), 9, 4, 0), 0);
        assert_eq!(code_intel_byte_index(app, missing.as_ptr(), 0, 4, 0), 0);
    }
    // An open tab's text, not the file's
    let t = tab_new(app, "cols.c", "a\nxyz\n");
    // SAFETY: an app, a C string
    assert_eq!(unsafe { code_intel_byte_index(app, path.as_ptr(), 1, 3, 0) }, 3);
    tab_free(app, t);
    // SAFETY: the app made above
    unsafe { glib::ffi::g_free(app.cast()) };
}

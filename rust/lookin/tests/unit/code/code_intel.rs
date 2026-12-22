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

use lookin::core::app_types::App;
use lookin::core::app_types::app_static;
use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::text::{set_text, text};
use crate::support::widget_tree::unref;
use crate::support::{cstr, fake_lsp, set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use lookin::code::code_diag::{code_diag_file, code_diag_known, code_diag_shutdown, code_diag_store};
use lookin::code::code_intel::{
    code_intel_attach, code_intel_byte_index, code_intel_cancel, code_intel_code_actions, code_intel_completion,
    code_intel_completion_triggers, code_intel_definition, code_intel_detach, code_intel_hover, code_intel_provides,
    code_intel_request_with, code_intel_server_column, code_intel_server_label, code_intel_shutdown,
    code_intel_signature_triggers, code_intel_utf8_positions, CodeIntelActionsFunc, CODE_INTEL_READY, CODE_INTEL_RUNNING, CODE_INTEL_START,
};
use lookin::code::lsp_actions::LspCodeAction;
use lookin::code::lsp_protocol::LspLocation;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_defs::EDITOR_MODE_ORGMODE;
use lookin::formats::json_view::JsonValue;
use std::cell::RefCell;
use std::ffi::{c_int, c_void, CStr};
use std::path::PathBuf;
use std::ptr::null_mut;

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
        let t = crate::support::editor::tab_new(app, Some(&in_project(name)));
        (*t).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        set_text((*t).buffer.ptr(), content);
        crate::support::editor::list_push(&(*app).editors, t);
        t
    }
}

fn tab_free(app: *mut AppData, t: *mut EditorTab) {
    // SAFETY: a tab of tab_new(), freed once
    unsafe {
        crate::support::editor::list_remove(&(*app).editors, t);
        unref((*t).buffer.ptr());
        (*t).path.clear();
        crate::support::editor::tab_free(t);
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
        code_intel_shutdown(app_static(w.app));
        while !(*w.app).editors.borrow().is_empty() {
            let t = crate::support::editor::list_ptrs(&(*w.app).editors)[0];
            tab_free(w.app, t);
        }
        code_diag_shutdown(app_static(w.app));
    }
}

fn label(w: &World) -> Option<String> {
    code_intel_server_label(app_static(w.app), &crate::support::editor::tab_rc(w.tab))
}

unsafe fn on_locations(_app: App, _tab: *mut EditorTab, locs: Option<&[LspLocation]>, data: *mut c_void) {
    calls_push(&format!("[locations {}", data as usize as i32));
    for l in locs.unwrap_or_default() {
        let path = l.path.to_str().unwrap();
        calls_push(&format!(" {}:{}:{}", &path[path.rfind('/').unwrap() + 1..], l.line, l.column));
    }
    calls_push("]");
}

/// Logs "[destroy n]" when the last closure of request n goes
struct Destroy(usize);

impl Drop for Destroy {
    fn drop(&mut self) {
        calls_push(&format!("[destroy {}]", self.0 as i32));
    }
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
    text(unsafe { (*t).buffer.ptr() })
}

fn data(n: usize) -> *mut c_void {
    n as *mut c_void
}

fn definition(w: &World, line: i32, index: i32, n: Option<usize>) -> bool {
    let d = data(n.unwrap_or(0)) as usize;
    // SAFETY: the world's app and tab
    // SAFETY: the answer's app and tab
    let answer = Box::new(move |a, t: &lookin::core::app_types::Tab, l: Option<&[LspLocation]>| unsafe {
        on_locations(a, crate::support::editor::raw(t), l, d as *mut c_void)
    });
    code_intel_definition(app_static(w.app), &crate::support::editor::tab_rc(w.tab), line, index, false, answer)
}

fn provides(w: &World, when: c_int, provider: Option<&str>) -> bool {
    let p = provider.map(cstr);
    code_intel_provides(app_static(w.app), &crate::support::editor::tab_rc(w.tab), when, p.as_deref())
}

fn request(app: *mut AppData, tab: *mut EditorTab, provider: Option<&str>, method: &str, n: usize) -> i64 {
    let p = provider.map(cstr);
    let m = cstr(method);
    let destroy = std::rc::Rc::new(Destroy(n));
    let for_params = destroy.clone();
    let params = move |path: &CStr, _utf8| {
        (for_params.0 != 0).then(|| format!("{{\"textDocument\":{{\"uri\":\"file://{}\"}}}}", path.to_str().unwrap())
                                    .into_bytes())
    };
    let answer = Box::new(move |_app, _tab: &lookin::core::app_types::Tab, result: Option<&JsonValue>, utf8: bool| {
        let json = result.map_or_else(|| "NULL".to_string(), |r| String::from_utf8(r.to_json()).unwrap());
        calls_push(&format!("[result {} u{} {json}]", destroy.0 as i32, utf8 as i32));
    });
    code_intel_request_with(app_static(app), &crate::support::editor::tab_rc(tab), CODE_INTEL_READY, p.as_deref(), &m, params, answer)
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
    assert_eq!(code_intel_signature_triggers(app_static(w.app), &crate::support::editor::tab_rc(w.tab)), b"(,");
    assert!(code_intel_completion_triggers(app_static(w.app), &crate::support::editor::tab_rc(w.tab)).is_none());
    assert_eq!(fake_lsp::count("initialize"), 0);
    // Org-mode: no server even when one is configured
    fake_lsp::serve(Some("c"));
    // SAFETY: the world's app and tab
    unsafe {
        code_intel_shutdown(app_static(w.app));
        (*w.tab).mode.set(EDITOR_MODE_ORGMODE);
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
    code_intel_attach(app_static(w.app), &crate::support::editor::tab_rc(w.tab));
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
    assert!(!code_intel_hover(app_static(w.app), &crate::support::editor::tab_rc(w.tab), 0, 0, Box::new(|_, _, _| {})));
    assert!(!code_intel_utf8_positions(app_static(w.app), &crate::support::editor::tab_rc(w.tab)));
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
        let b = (*w.tab).buffer.ptr();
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
    let d = code_diag_file(app_static(w.app), canon.as_bytes());
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].column, 4);
    assert_eq!(d[0].end_column, 7);
    assert_eq!(label(&w).as_deref(), Some("Fake Server: 1 error"));
    let other_s = in_project("other.c");
    let other = cstr(&other_s);
    code_diag_store(app_static(w.app), other.as_bytes(), None, Vec::new());
    assert!(code_diag_known(app_static(w.app), other.as_bytes()));
    fake_lsp::send(&format!(
        "{{\"method\":\"textDocument/publishDiagnostics\",\"params\":{{\"uri\":\"file://{other_s}\",\"diagnostics\":[]}}}}"
    ));
    fake_lsp::barrier();
    assert!(!code_diag_known(app_static(w.app), other.as_bytes()));

    // Code actions: the diagnostics they touch sent along
    // SAFETY: the world's app and tab
    assert!(code_intel_code_actions(app_static(w.app), &crate::support::editor::tab_rc(w.tab), 0, 0, 0, 5, on_actions(2)));
    let (id, params) = fake_lsp::wait("textDocument/codeAction", 0);
    assert!(params.contains("\"message\":\"bad\""));
    assert!(params.contains("\"character\":4"));
    fake_lsp::reply(id, Some("[{\"title\":\"Fix\"}]"));
    fake_lsp::spin_until(|| !calls().is_empty());
    assert_eq!(calls(), "[actions 2 1]");
    calls_clear();
    // SAFETY: the world's app and tab
    assert!(code_intel_code_actions(app_static(w.app), &crate::support::editor::tab_rc(w.tab), 1, 0, 1, 3, on_actions(3)));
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
    let id = code_intel_completion(app_static(w.app), &crate::support::editor::tab_rc(w.tab), 0, 0, None, Box::new(|_, _, _| calls_push("[completion 4]")));
    assert!(id > 0);
    fake_lsp::wait("textDocument/completion", 0);
    // SAFETY: the world's app and tab
    code_intel_cancel(app_static(w.app), &crate::support::editor::tab_rc(w.tab), id);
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
    let answer = Box::new(|a, t: &lookin::core::app_types::Tab, l: Option<&[LspLocation]>| unsafe {
        on_locations(a, crate::support::editor::raw(t), l, null_mut())
    });
    // SAFETY: the world's app and tab
    code_intel_definition(app_static(w.app), &crate::support::editor::tab_rc(w.tab), 0, 0, false, answer);
    let (_, params) = fake_lsp::wait("textDocument/didClose", 0);
    assert!(params.contains("util.c"));

    // Detached: closed, its diagnostics forgotten
    // SAFETY: the world's app and tab
    code_intel_detach(app_static(w.app), &crate::support::editor::tab_rc(w.tab));
    let (_, params) = fake_lsp::wait("textDocument/didClose", 1);
    assert!(params.contains(&uri));
    assert!(!code_diag_known(app_static(w.app), canon.as_bytes()));

    // Shut down: a new server for the next request
    // SAFETY: the world's app
    code_intel_shutdown(app_static(w.app));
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
    code_intel_attach(app_static(w.app), &crate::support::editor::tab_rc(w.tab));
    let canon = cstr(&in_project("data.json"));
    fake_lsp::spin_until(|| code_diag_known(app_static(w.app), canon.as_bytes()));
    assert!(label(&w).unwrap().starts_with("built-in: 1 error"));
    // Fixed: no diagnostic after the delay
    // SAFETY: the world's tab
    set_text(unsafe { (*w.tab).buffer.ptr() }, "{\"a\": [1, 2]}\n");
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
    assert_eq!(code_intel_server_column(app_static(app), path.as_bytes(), 1, 6, false), 3);
    assert_eq!(code_intel_server_column(app_static(app), path.as_bytes(), 1, 6, true), 6);
    assert_eq!(code_intel_byte_index(app_static(app), path.as_bytes(), 1, 3, false), 6);
    assert_eq!(code_intel_byte_index(app_static(app), path.as_bytes(), 1, 1, false), 2);
    // A byte column inside a character: its start (tags there abort GTK)
    assert_eq!(code_intel_byte_index(app_static(app), path.as_bytes(), 1, 1, true), 0);
    assert_eq!(code_intel_byte_index(app_static(app), path.as_bytes(), 1, 4, true), 2);
    assert_eq!(code_intel_byte_index(app_static(app), path.as_bytes(), 1, 6, true), 6);
    assert_eq!(code_intel_byte_index(app_static(app), path.as_bytes(), 1, 99, true), 7);
    assert_eq!(code_intel_byte_index(app_static(app), path.as_bytes(), 9, 4, false), 0);
    assert_eq!(code_intel_byte_index(app_static(app), missing.as_bytes(), 0, 4, false), 0);
    // An open tab's text, not the file's
    let t = tab_new(app, "cols.c", "a\nxyz\n");
    // SAFETY: an app, a C string
    assert_eq!(code_intel_byte_index(app_static(app), path.as_bytes(), 1, 3, false), 3);
    tab_free(app, t);
}

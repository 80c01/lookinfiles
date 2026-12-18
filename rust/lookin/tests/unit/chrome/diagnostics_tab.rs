//! diagnostics_tab, on the real checks (diagnostics.rs) with a PATH of fake
//! programs, the real remote store and a fake ssh: the tab goes after the
//! result pages, shows the viewer box, checks this computer in a thread
//! (header: the system, its package manager, the count of missing checks),
//! selects the check asked for (unfolding its section), folds the language
//! servers and compilers the folder does not use, copies an install
//! command; a remote machine not connected, connected (one ssh command,
//! its reply applied) or refusing; workspaces hidden, shown and removed;
//! close_shown. Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkNotebook, GtkWidget};
use gtk4::gio::ffi as gio;
use lookin::chrome::diagnostics_tab::*;
use lookin::core::app_events::{app_events_free, app_events_subscribe, app_notice_get, APP_EVENT_CHROME_CHANGED};
use lookin::core::app_types::{AppData, VirtualLayout};
use lookin::core::ssh_session::ssh_session_control_path;
use lookin::explorer::remote_store::{remote_free, remote_machine_add, remote_machine_target, RemoteMachine};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "diagnostics_tab",
    display: true,
    cases: &[("local", local), ("remote", remote), ("workspaces", workspaces)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

/// GTK_INVALID_LIST_POSITION (gtktypes.h)
const GTK_INVALID_LIST_POSITION: c_uint = u32::MAX;

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static OLD_PATH: RefCell<Option<String>> = const { RefCell::new(None) };
    static CHROME_EVENTS: Cell<u32> = const { Cell::new(0) };
}

unsafe extern "C" fn on_chrome(_app: *mut AppData) {
    CHROME_EVENTS.set(CHROME_EVENTS.get() + 1);
}

fn dir() -> PathBuf {
    DIR.with(|d| d.borrow().clone()).unwrap()
}

fn write_script(name: &str, text: &str) {
    let path = dir().join("bin").join(name);
    let _ = std::fs::write(&path, text);
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
}

/// setup_env() of the C test, before GLib reads the folders
fn init() {
    setenv("LANGUAGE", "C");
    let d = tmp_dir("test-diagnostics-tab-XXXXXX");
    let bin = d.join("bin");
    let _ = std::fs::create_dir_all(&bin);
    DIR.with(|x| *x.borrow_mut() = Some(d.clone()));
    write_script("ctags", "#!/bin/sh\necho 'Universal Ctags 6.0.0'\n");
    write_script("gcc", "#!/bin/sh\necho 'gcc (GCC) 14.1.1'\n");
    write_script(
        "ssh",
        "#!/bin/sh\n\
         case \"$*\" in\n\
         *hgood*) printf '@@os\\nID=fedora\\nPRETTY_NAME=\"Fedora Linux 40\"\\n@@versions\\n\
         gcc\\t/usr/bin/gcc\\tgcc 14\\n@@path\\ngit\\t/usr/bin/git\\n@@end\\n';;\n\
         *) echo ' Permission denied (publickey). ' >&2; exit 255;;\n\
         esac\n",
    );
    OLD_PATH.with(|p| *p.borrow_mut() = std::env::var("PATH").ok());
    setenv("PATH", bin.to_str().unwrap());
    let proj = d.join("proj");
    let _ = std::fs::create_dir_all(&proj);
    let _ = std::fs::write(proj.join("main.c"), "int main;\n");
    let run = d.join("run");
    let _ = std::fs::create_dir_all(&run);
    setenv("XDG_RUNTIME_DIR", run.to_str().unwrap());
    setenv("LOOKINFILES_SSH_LIBSSH", "0");
    setenv("XDG_CONFIG_HOME", d.join("config").to_str().unwrap()); // no lsp.ini of the user's
}

fn fini() {
    if let Some(d) = DIR.with(|x| x.borrow_mut().take()) {
        if let Some(p) = OLD_PATH.with(|p| p.borrow_mut().take()) {
            setenv("PATH", &p);
        }
        let ok = std::process::Command::new("/bin/sh").arg("-c").arg(format!("rm -rf '{}'", d.display())).status().is_ok_and(|s| s.success());
        if !ok {
            eprintln!("{} not removed", d.display());
        }
    }
}

fn find_type(root: *mut GtkWidget, t: glib::ffi::GType) -> *mut GtkWidget {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(root.cast(), t) != 0 {
            return root;
        }
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            let f = find_type(c, t);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// The header's text (the label after the title)
fn info_text(app: *mut AppData) -> String {
    // SAFETY: the page's header
    unsafe {
        let bar = g::gtk_widget_get_first_child((*app).diagnostics_page);
        borrowed(g::gtk_label_get_text(g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(bar)).cast())).unwrap().to_owned()
    }
}

fn header_button(app: *mut AppData, close: bool) -> *mut GtkWidget {
    // SAFETY: the page's header
    unsafe {
        let bar = g::gtk_widget_get_first_child((*app).diagnostics_page);
        let last = g::gtk_widget_get_last_child(bar);
        if close { last } else { g::gtk_widget_get_prev_sibling(last) }
    }
}

fn main_list(app: *mut AppData) -> *mut GtkWidget {
    // SAFETY: the page; GTK types
    unsafe { find_type(g::gtk_widget_get_last_child((*app).diagnostics_page), g::gtk_list_view_get_type()) }
}

fn iterate_for(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: GTK initialized
        unsafe { gffi::g_main_context_iteration(null_mut(), 0) };
    }
}

/// Until the checks are done (the header no longer "Checking…")
fn wait_checked(app: *mut AppData) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && info_text(app) == "Checking…" {
        // SAFETY: GTK initialized
        unsafe { gffi::g_main_context_iteration(null_mut(), 0) };
    }
    assert_ne!(info_text(app), "Checking…");
    iterate_for(100);
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

/// The shown labels and buttons of the list, '|' between them
fn texts(s: &mut String, w: *mut GtkWidget) {
    if !visible(w) {
        return;
    }
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), g::gtk_label_get_type()) != 0 {
            s.push_str(&format!("{}|", borrowed(g::gtk_label_get_text(w.cast())).unwrap()));
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            texts(s, c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

fn list_text(app: *mut AppData) -> String {
    let mut s = String::new();
    texts(&mut s, main_list(app));
    s
}

fn button_label(w: *mut GtkWidget) -> Option<String> {
    // SAFETY: a live button
    unsafe { borrowed(g::gtk_button_get_label(w.cast())) }.map(str::to_owned)
}

/// The shown button of the list whose label starts with prefix
fn list_button(w: *mut GtkWidget, prefix: &str) -> *mut GtkWidget {
    if !visible(w) {
        return null_mut();
    }
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), g::gtk_button_get_type()) != 0
            && button_label(w).is_some_and(|l| l.starts_with(prefix))
        {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = list_button(c, prefix);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
    #[allow(dead_code)]
    refs: *mut GtkWidget,
    #[allow(dead_code)]
    help: *mut GtkWidget,
}

fn world_new() -> World {
    let proj = cstr(dir().join("proj").to_str().unwrap());
    // SAFETY: a zeroed AppData (as g_new0), set up as the C test does
    unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        (*app).base_dir = gffi::g_strdup(proj.as_ptr());
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        (*app).notebook = g::gtk_notebook_new();
        let nb: *mut GtkNotebook = (*app).notebook.cast();
        g::gtk_notebook_append_page(nb, g::gtk_label_new(c"preview".as_ptr()), null_mut());
        (*app).help_page = g::gtk_label_new(c"help".as_ptr());
        let help = (*app).help_page;
        g::gtk_notebook_append_page(nb, (*app).help_page, null_mut());
        g::gtk_notebook_append_page(nb, g::gtk_label_new(c"other".as_ptr()), null_mut());
        (*app).refs_page = g::gtk_label_new(c"refs".as_ptr());
        let refs = (*app).refs_page;
        g::gtk_notebook_insert_page(nb, (*app).refs_page, null_mut(), 1);
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
        g::gtk_widget_set_visible((*app).viewer_box, 0);
        g::gtk_widget_set_size_request((*app).viewer_box, 900, 900);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), g::gtk_entry_new());
        g::gtk_box_append(bx.cast(), (*app).viewer_box);
        let win = display::window(bx);
        (*app).window = win.cast();
        (*app).num_workspaces = 2;
        World { app, win, refs, help }
    }
}

fn world_free(w: World) {
    let app = w.app;
    // SAFETY: the world's AppData and window, freed here
    unsafe {
        for k in 0..(*app).num_workspaces as usize {
            let ws = &mut (&mut (*app).workspaces)[k];
            if !ws.diagnostics_page.is_null() {
                gobject::g_object_unref(ws.diagnostics_page.cast());
                ws.diagnostics_page = null_mut();
            }
        }
        g::gtk_window_destroy(w.win.cast());
    }
    iterate_for(50);
    // SAFETY: as above
    unsafe {
        remote_free(app);
        app_events_free(app);
        gffi::g_free((*app).current_remote_id.cast());
        gffi::g_free((*app).base_dir.cast());
        gffi::g_free(app.cast());
    }
}

fn show(app: *mut AppData, id: Option<&str>) {
    let i = id.map(cstr);
    // SAFETY: NULL or the world's AppData, NULL or a C string
    unsafe { diagnostics_tab_show(app, i.as_ref().map_or(null(), |i| i.as_ptr())) };
}

fn is_open(app: *mut AppData) -> bool {
    // SAFETY: the world's AppData
    unsafe { diagnostics_tab_is_open(app) != 0 }
}

fn close_shown(app: *mut AppData) -> bool {
    // SAFETY: the world's AppData
    unsafe { diagnostics_tab_close_shown(app) != 0 }
}

fn clicked(w: *mut GtkWidget) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(w.cast(), c"clicked".as_ptr()) };
}

fn local() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY (the reads of the case): the world's AppData and widgets
    unsafe {
        let nb: *mut GtkNotebook = (*app).notebook.cast();
        assert!(!is_open(app));
        assert!(!close_shown(app));
        show(null_mut(), None);
        CHROME_EVENTS.set(0);
        show(app, Some("c"));
        assert!(is_open(app));
        assert!(!(*app).diagnostics_page.is_null());
        assert!(visible((*app).viewer_box));
        assert_eq!(CHROME_EVENTS.get(), 2); // inserted, then the viewer shown
        // After the References and Help pages
        assert_eq!(g::gtk_notebook_page_num(nb, (*app).diagnostics_page), 3);
        assert_eq!(g::gtk_notebook_get_current_page(nb), 3);
        assert_eq!(info_text(app), "Checking…");
        wait_checked(app);
        // gcc and ctags found, the rest missing; the C compiler asked for
        let info = info_text(app);
        assert!(info.ends_with(" missing") || info.contains("nothing missing"));
        assert!(info.contains(" · "));
        let t = list_text(app);
        assert!(t.contains("Programs|"));
        assert!(t.contains("Code outline and Go to Definition without a language server|"));
        assert!(t.contains("/bin/ctags|"));
        assert!(t.contains("Compilers and Build Tools|C and C++|"));
        assert!(t.contains("gcc 14.1.1"));
        assert!(t.contains("Language Servers|"));
        assert!(t.contains("Not found: gs"));
        let list = main_list(app);
        let sel = g::gtk_list_view_get_model(list.cast());
        let selected = g::gtk_single_selection_get_selected(sel.cast());
        assert_ne!(selected, GTK_INVALID_LIST_POSITION);

        // The language servers of other languages are folded; unfolded,
        // then folded again
        let more = list_button(list, "Show ");
        assert!(!more.is_null());
        let label = button_label(more).unwrap();
        assert!(label.ends_with(" other languages") || label.ends_with(" other tools"));
        let rows = gio::g_list_model_get_n_items(sel.cast());
        clicked(more);
        assert!(gio::g_list_model_get_n_items(sel.cast()) > rows);
        iterate_for(100);
        let hide = list_button(list, "Hide the other");
        assert!(!hide.is_null());
        clicked(hide);
        assert_eq!(gio::g_list_model_get_n_items(sel.cast()), rows);

        // Copy: the install command to the clipboard, a notice
        iterate_for(100);
        let copy = list_button(list, "Copy");
        assert!(!copy.is_null());
        clicked(copy);
        let notice = borrowed(app_notice_get(app, null_mut(), null_mut()));
        assert!(notice.is_some());
        assert!(notice.unwrap().starts_with("Copied: "));

        // A check asked for once open: selected (folded: unfolded)
        show(app, Some("lsp-haskell"));
        let sel2 = g::gtk_single_selection_get_selected(sel.cast());
        assert_ne!(sel2, GTK_INVALID_LIST_POSITION);
        let item = gio::g_list_model_get_item(sel.cast(), sel2);
        assert!(!item.is_null());
        gobject::g_object_unref(item.cast());
        assert!(!list_button(list, "Hide the other languages").is_null());

        // Check Again
        clicked(header_button(app, false));
        assert_eq!(info_text(app), "Checking…");
        wait_checked(app);

        // Ctrl+W: only when it is the current page
        g::gtk_notebook_set_current_page(nb, 0);
        assert!(!close_shown(app));
        g::gtk_notebook_set_current_page(nb, 3);
        iterate_for(100);
        assert!(close_shown(app));
        assert!((*app).diagnostics_page.is_null());
        assert!(!is_open(app));
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 4);
    }
    world_free(w);
}

fn dup(s: &str) -> *mut c_char {
    let c = cstr(s);
    // SAFETY: a C string
    unsafe { gffi::g_strdup(c.as_ptr()) }
}

fn machine(app: *mut AppData, id: &str, host: &str, connected: bool) -> *mut RemoteMachine {
    // SAFETY: a zeroed RemoteMachine (as g_new0) given to the store
    unsafe {
        let rm = gffi::g_malloc0(std::mem::size_of::<RemoteMachine>()) as *mut RemoteMachine;
        (*rm).id = dup(id);
        (*rm).name = dup("Box");
        (*rm).host = dup(host);
        (*rm).is_connected = connected as gffi::gboolean;
        remote_machine_add(app, rm);
        if connected {
            // its master connection: the control socket's path
            let t = remote_machine_target(rm);
            let path = owned(ssh_session_control_path(&t));
            assert!(path.is_some());
            let _ = std::fs::write(path.unwrap(), "");
        }
        rm
    }
}

fn set_remote(app: *mut AppData, id: &str) {
    // SAFETY: the world's AppData
    unsafe {
        gffi::g_free((*app).current_remote_id.cast());
        (*app).current_remote_id = dup(id);
    }
}

fn drop_down(app: *mut AppData) -> *mut GtkWidget {
    // SAFETY: the page's header; GTK types
    unsafe { find_type(g::gtk_widget_get_first_child((*app).diagnostics_page), g::gtk_drop_down_get_type()) }
}

fn remote() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    machine(app, "m1", "hgood", false);
    set_remote(app, "m1"); // the workspace's machine is checked first
    show(app, None);
    wait_checked(app);
    assert_eq!(info_text(app), "Box is not connected: connect to it in the remote view, then Check Again");
    assert_eq!(list_text(app), "Connection|SSH transport|OpenSSH (shared master connection)|");
    let dd = drop_down(app);
    // SAFETY: the drop down and its model
    unsafe {
        assert!(visible(dd));
        assert_eq!(g::gtk_drop_down_get_selected(dd.cast()), 1);
        let names = g::gtk_drop_down_get_model(dd.cast());
        assert_eq!(gio::g_list_model_get_n_items(names), 2);
        assert_eq!(borrowed(g::gtk_string_list_get_string(names.cast(), 0)), Some("This computer"));
    }
    close_shown(app);

    // Connected: the reply of its one command
    machine(app, "m2", "hgood", true);
    set_remote(app, "m2");
    show(app, None);
    wait_checked(app);
    assert_eq!(info_text(app), "Box · OpenSSH (shared) · Fedora Linux 40 · dnf · 4 missing");
    let t = list_text(app);
    assert!(t.contains("Git tab and Git badges|/usr/bin/git|"));
    assert!(t.contains("C and C++|"));
    // The terminals open on that machine: the command typed as it is
    let term = list_button(main_list(app), "Open in Terminal");
    if !term.is_null() {
        // SAFETY: a live button
        unsafe {
            assert!(g::gtk_widget_get_sensitive(term) != 0);
            assert_eq!(borrowed(g::gtk_widget_get_tooltip_text(term)), Some("Type the Install Command in a New Terminal (Not Run)"));
        }
    }
    close_shown(app);

    // Refused
    machine(app, "m3", "hbad", true);
    set_remote(app, "m3");
    show(app, None);
    wait_checked(app);
    assert_eq!(info_text(app), "Cannot check Box: Permission denied (publickey).");
    // Back to this computer from the dropdown
    let dd = drop_down(app);
    // SAFETY: the drop down
    unsafe { g::gtk_drop_down_set_selected(dd.cast(), 0) };
    assert_eq!(info_text(app), "Checking…");
    wait_checked(app);
    assert!(!info_text(app).contains("Box"));
    world_free(w);
}

fn ws(app: *mut AppData, i: usize) -> *mut VirtualLayout {
    // SAFETY: the world's AppData
    unsafe { &mut (&mut (*app).workspaces)[i] }
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        let nb: *mut GtkNotebook = (*app).notebook.cast();
        show(app, None);
        wait_checked(app);
        let page = (*app).diagnostics_page;
        (*app).current_ws = 0;
        diagnostics_tab_workspace_hidden(app, null_mut());
        assert!((*app).diagnostics_page == page);
        diagnostics_tab_workspace_hidden(app, ws(app, 0));
        assert!((*app).diagnostics_page.is_null());
        assert!((*ws(app, 0)).diagnostics_page == page);
        assert_eq!(g::gtk_notebook_page_num(nb, page), -1);
        assert!(!is_open(app));
        diagnostics_tab_workspace_shown(app, ws(app, 1)); // none there
        assert!((*app).diagnostics_page.is_null());
        diagnostics_tab_workspace_shown(app, ws(app, 0));
        assert!((*app).diagnostics_page == page);
        assert!((*ws(app, 0)).diagnostics_page.is_null());
        assert_eq!(g::gtk_notebook_page_num(nb, page), 3);
        // Another workspace removed: the tab stays; the shown one: it goes
        diagnostics_tab_workspace_removed(app, ws(app, 1));
        assert!((*app).diagnostics_page == page);
        diagnostics_tab_workspace_removed(app, ws(app, 0));
        assert!((*app).diagnostics_page.is_null());
        assert_eq!(g::gtk_notebook_get_n_pages(nb), 4);
        // The close button and the label's middle click
        show(app, None);
        wait_checked(app);
        clicked(header_button(app, true));
        assert!((*app).diagnostics_page.is_null());
        show(app, None);
        wait_checked(app);
        let label = g::gtk_notebook_get_tab_label(nb, (*app).diagnostics_page);
        let ctls = g::gtk_widget_observe_controllers(label);
        for k in 0..gio::g_list_model_get_n_items(ctls) {
            let c = gio::g_list_model_get_item(ctls, k);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                gobject::g_signal_emit_by_name(c.cast(), c"released".as_ptr(), 1 as c_int, 2.0f64, 2.0f64);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctls.cast());
        assert!((*app).diagnostics_page.is_null());
    }
    world_free(w);
}

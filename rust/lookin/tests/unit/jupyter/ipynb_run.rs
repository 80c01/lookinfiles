//! ipynb_run: cells run by a real kernel (ipynb_kernel) in a tab made by
//! hand (support/ipynb_test_tab.rs). The kernel's bridge is a shell script
//! written by the test as the Python of the notebook folder's virtual
//! environment (.venv/bin/python): each cell's code says what it does (an
//! output, an error, a line asked, running until interrupted). Outputs and
//! counts in the notebook, run states and their marks, the kernel's label
//! and buttons, the input row, the kernels listed in the menu, a kernel
//! that cannot start, run_stop. Needs a display.

use crate::support::display::no_display;
use crate::support::ipynb_test_tab::{gtk_str, spin, tab};
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use glib::ffi as gl;
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use lookin::jupyter::ipynb_doc::{ipynb_doc_cell_execution_count, ipynb_doc_kernel, ipynb_doc_kernel_name, ipynb_doc_set_source, ipynb_doc_to_json};
use lookin::jupyter::ipynb_kernel::IpynbKernel;
use lookin::jupyter::ipynb_run::{ipynb_run_bar, ipynb_run_cell, ipynb_run_from, ipynb_run_input_row_new, ipynb_run_state, ipynb_run_stop};
use lookin::jupyter::ipynb_tab_private::{IpynbRunState, IpynbTab, IPYNB_RUN_ERROR, IPYNB_RUN_NONE, IPYNB_RUN_OK, IPYNB_RUN_RUNNING, IPYNB_RUN_WAITING};
use std::cell::RefCell;
use std::ffi::{c_char, c_uint};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "ipynb_run",
    display: true,
    cases: &[("run", run), ("run_from", run_from), ("kernels", kernels)],
    ..Suite::BASE
};

// IPYNB_KERNEL_IDLE of jupyter/ipynb_kernel.rs
const IPYNB_KERNEL_IDLE: i32 = 2;

const BRIDGE: &str = r#"#!/bin/sh
emit() { printf '%s\n' "$1"; }
if [ "$3" = --list ]; then
  emit '{"ev": "kernels", "kernels": [{"name": "python3", "display_name": "Python 3", "language": "python"}, {"name": "ir", "display_name": "R", "language": "R"}]}'
  exit 0
fi
n=0; asked=
out() { emit "{\"ev\": \"output\", \"id\": $1, \"json\": \"{\\\"name\\\": \\\"stdout\\\", \\\"output_type\\\": \\\"stream\\\", \\\"text\\\": \\\"$2\\\"}\"}"; }
done_() { emit "{\"ev\": \"done\", \"id\": $1, \"status\": \"$2\"}"; emit '{"ev": "status", "state": "idle"}'; }
while IFS= read -r line; do
  case $line in
  *'"op": "start"'*)
    emit '{"ev": "status", "state": "starting"}'
    emit '{"ev": "started", "kernelspec": "{\"display_name\": \"Python 3\", \"language\": \"python\", \"name\": \"python3\"}", "language_info": "{\"name\": \"python\"}", "display": "Python 3", "python": "/x/.venv/bin/python", "env": "x/.venv"}'
    emit '{"ev": "status", "state": "idle"}' ;;
  *'"op": "execute"'*)
    id=$(printf '%s' "$line" | sed -n 's/.*"id": \([0-9]*\).*/\1/p')
    code=$(printf '%s' "$line" | sed -n 's/.*"code": "\([a-z]*\).*/\1/p')
    n=$((n + 1))
    emit '{"ev": "status", "state": "busy"}'
    emit "{\"ev\": \"execute_input\", \"id\": $id, \"count\": $n}"
    case $code in
    err) out "$id" "oops"; done_ "$id" error ;;
    ask) emit '{"ev": "input_request", "prompt": "Name: ", "password": false}'; asked=$id ;;
    slow) out "$id" "working"; asked=$id ;;
    *) out "$id" "out $n"; done_ "$id" ok ;;
    esac ;;
  *'"op": "input"'*) out "$asked" "got"; done_ "$asked" ok; asked= ;;
  *'"op": "interrupt"'*) [ -n "$asked" ] && done_ "$asked" error; asked= ;;
  esac
done
"#;

const DOC: &str = concat!(
    "{\"cells\": [{\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [],",
    " \"source\": \"hello\"}, {\"cell_type\": \"code\", \"execution_count\": 9, \"metadata\": {}, \"outputs\": [],",
    " \"source\": \"err\"}, {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": \"# T\"},",
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": \"ask\"}],",
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}"
);

thread_local! {
    static FOLDER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn folder() -> PathBuf {
    FOLDER.with_borrow(|f| f.clone().expect("folder"))
}

/// A folder with a virtual environment whose Python is the bridge above
fn make_folder() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tmp_dir("test-ipynb-run-XXXXXX");
    std::fs::create_dir_all(folder.join(".venv").join("lib").join("python3.12").join("site-packages").join("jupyter_client")).unwrap();
    let bin = folder.join(".venv").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(folder.join(".venv").join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
    let python = bin.join("python");
    std::fs::write(&python, BRIDGE).unwrap();
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
    FOLDER.set(Some(folder));
}

unsafe fn setup() -> (*mut IpynbTab, *mut g::GtkWidget, *mut g::GtkWidget) {
    setenv("LANGUAGE", "C");
    make_folder();
    unsafe {
        let (t, win) = tab(Some(DOC));
        gl::g_free((*t).dir.get().cast());
        let dir = cstr(folder().to_str().unwrap());
        (*t).dir.set(gl::g_strdup(dir.as_ptr()));
        let bar = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 4);
        g::gtk_box_prepend((*t).root.get().cast(), bar);
        let kernel_button = ipynb_run_bar(t, bar);
        g::gtk_box_append(bar.cast(), kernel_button);
        g::gtk_box_append((*t).root.get().cast(), ipynb_run_input_row_new(t));
        g::gtk_box_append((*t).root.get().cast(), (*t).kernel_state.get());
        spin(20);
        (t, win, kernel_button)
    }
}

unsafe fn teardown(t: *mut IpynbTab, win: *mut g::GtkWidget) {
    unsafe {
        ipynb_run_stop(t);
        assert!((*t).kernel.get().is_null());
        assert_eq!((*t).timing_source.get(), 0);
        assert_eq!(gl::g_hash_table_size((*t).running.get().cast()), 0);
        if (*t).save_source.get() != 0 {
            gl::g_source_remove((*t).save_source.replace(0));
        }
        (*t).save_source.set(0);
        g::gtk_window_destroy(win.cast());
    }
    spin(20);
    let _ = std::fs::remove_dir_all(folder());
    FOLDER.set(None);
}

fn iterate_blocking() {
    // SAFETY: the default main context, on the main thread
    unsafe { gl::g_main_context_iteration(null_mut(), 1) };
}

/// Spin until no cell runs (at most 10 s)
unsafe fn wait_idle(t: *mut IpynbTab) {
    let end = Instant::now() + Duration::from_secs(10);
    unsafe {
        while (gl::g_hash_table_size((*t).running.get().cast()) > 0 || (*t).kernel.get().is_null() || (*(*t).kernel.get().cast::<IpynbKernel>()).state() != IPYNB_KERNEL_IDLE)
            && Instant::now() < end
        {
            iterate_blocking();
        }
    }
    spin(30);
}

fn has(text: Option<&str>, part: &str) -> bool {
    text.is_some_and(|t| t.contains(part))
}

/// The state of the cell at index, its text checked to start with mark
unsafe fn state_of(t: *mut IpynbTab, index: c_uint, mark: Option<&str>) -> IpynbRunState {
    let mut text: *mut c_char = null_mut();
    unsafe {
        let s = ipynb_run_state(t, index, &mut text);
        let text = owned(text);
        match mark {
            None => assert!(text.is_none()),
            Some(m) => assert!(text.expect("a mark").starts_with(m)),
        }
        s
    }
}

fn label<'a>(w: *mut g::GtkWidget) -> Option<&'a str> {
    // SAFETY: a live label
    gtk_str(unsafe { g::gtk_label_get_text(w.cast()) })
}

fn sensitive(w: *mut g::GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn visible(w: *mut g::GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

unsafe fn json_of(t: *mut IpynbTab) -> Option<String> {
    unsafe { owned(ipynb_doc_to_json((*t).doc.get().cast())) }
}

fn run() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the tab of the case, live until its window goes
    unsafe {
        let (t, win, _kernel_button) = setup();
        assert_eq!(label((*t).kernel_state.get()), Some("No kernel"));
        assert!(!sensitive((*t).restart_button.get())); // nothing to restart
        assert!(!sensitive((*t).interrupt_button.get()));
        assert_eq!(state_of(t, 0, None), IPYNB_RUN_NONE);
        // Run: waiting at once, then the output and the count
        ipynb_run_cell(t, 0);
        assert!(!(*t).kernel.get().is_null());
        assert_eq!(state_of(t, 0, Some("waiting")), IPYNB_RUN_WAITING);
        assert!((*t).dirty.get() != 0);
        wait_idle(t);
        assert_eq!(state_of(t, 0, Some("✓")), IPYNB_RUN_OK);
        let json = json_of(t);
        assert!(has(json.as_deref(), "out 1"));
        assert!(has(json.as_deref(), "\"execution_count\": 1"));
        assert_eq!(label((*t).kernel_state.get()), Some("Kernel idle (x/.venv)"));
        assert_eq!(gtk_str(g::gtk_widget_get_tooltip_text((*t).kernel_state.get())), Some("/x/.venv/bin/python"));
        assert!(sensitive((*t).restart_button.get()));
        assert_eq!(borrowed(ipynb_doc_kernel((*t).doc.get().cast())), Some("Python 3"));

        // An error: its mark; the count of the cell given by the kernel
        ipynb_run_cell(t, 1);
        wait_idle(t);
        assert_eq!(state_of(t, 1, Some("✗")), IPYNB_RUN_ERROR);
        assert_eq!(ipynb_doc_cell_execution_count((*t).doc.get().cast(), 1), 2);
        // A Markdown cell is not sent; out of range: nothing
        ipynb_run_cell(t, 2);
        ipynb_run_cell(t, 9);
        assert_eq!(gl::g_hash_table_size((*t).running.get().cast()), 0);
        assert_eq!(state_of(t, 2, None), IPYNB_RUN_NONE);

        // A line asked: the input row, then Enter sends it
        ipynb_run_cell(t, 3);
        let end = Instant::now() + Duration::from_secs(10);
        while !visible((*t).input_row.get()) && Instant::now() < end {
            iterate_blocking();
        }
        assert!(visible((*t).input_row.get()));
        assert_eq!(label((*t).input_prompt.get()), Some("Name: "));
        assert!(visible((*t).input_entry.get()));
        assert!(!visible((*t).input_password.get()));
        assert_eq!(state_of(t, 3, Some("●")), IPYNB_RUN_RUNNING);
        g::gtk_editable_set_text((*t).input_entry.get().cast(), c"me".as_ptr());
        go::g_signal_emit_by_name((*t).input_entry.get().cast(), c"activate".as_ptr());
        assert!(!visible((*t).input_row.get()));
        wait_idle(t);
        assert_eq!(state_of(t, 3, Some("✓")), IPYNB_RUN_OK);
        assert!(has(json_of(t).as_deref(), "got"));
        teardown(t, win);
    }
}

fn run_from() {
    if no_display() {
        return;
    }
    // SAFETY: as in run()
    unsafe {
        let (t, win, kernel_button) = setup();
        ipynb_doc_set_source((*t).doc.get().cast(), 3, c"fine".as_ptr());
        // Run All: every code cell, in order
        go::g_signal_emit_by_name(g::gtk_widget_get_first_child(g::gtk_widget_get_parent(kernel_button)).cast(), c"clicked".as_ptr());
        wait_idle(t);
        assert_eq!(ipynb_doc_cell_execution_count((*t).doc.get().cast(), 0), 1);
        assert_eq!(ipynb_doc_cell_execution_count((*t).doc.get().cast(), 1), 2);
        assert_eq!(ipynb_doc_cell_execution_count((*t).doc.get().cast(), 3), 3);
        // From the second: its outputs cleared first, the first left
        ipynb_run_from(t, 3);
        wait_idle(t);
        assert_eq!(ipynb_doc_cell_execution_count((*t).doc.get().cast(), 0), 1);
        assert_eq!(ipynb_doc_cell_execution_count((*t).doc.get().cast(), 3), 4);
        let json = json_of(t);
        assert!(!has(json.as_deref(), "out 3"));
        assert!(has(json.as_deref(), "out 4"));
        // A cell running until interrupted, run_stop while it runs
        ipynb_doc_set_source((*t).doc.get().cast(), 0, c"slow".as_ptr());
        ipynb_run_cell(t, 0);
        spin(300);
        assert_eq!(gl::g_hash_table_size((*t).running.get().cast()), 1);
        assert_eq!(label((*t).kernel_state.get()), Some("Kernel busy (x/.venv)"));
        assert!(sensitive((*t).interrupt_button.get()));
        go::g_signal_emit_by_name((*t).interrupt_button.get().cast(), c"clicked".as_ptr());
        wait_idle(t);
        assert_eq!(state_of(t, 0, Some("✗")), IPYNB_RUN_ERROR);
        ipynb_run_cell(t, 0);
        spin(300);
        ipynb_run_stop(t);
        assert!((*t).kernel.get().is_null());
        assert_eq!(gl::g_hash_table_size((*t).running.get().cast()), 0);
        assert_eq!(state_of(t, 0, None), IPYNB_RUN_NONE);
        teardown(t, win);
    }
}

fn kernels() {
    if no_display() {
        return;
    }
    // SAFETY: as in run()
    unsafe {
        let (t, win, kernel_button) = setup();
        // The menu lists the kernels, then the Python entry
        g::gtk_menu_button_popup(kernel_button.cast());
        let end = Instant::now() + Duration::from_secs(10);
        while (*t).list_cancel.get().is_null() && Instant::now() < end {
            iterate_blocking();
        }
        while !(*t).list_cancel.get().is_null() && Instant::now() < end {
            iterate_blocking();
        }
        let mut items = String::new();
        let mut c = g::gtk_widget_get_first_child((*t).kernel_menu.get());
        while !c.is_null() {
            if go::g_type_check_instance_is_a(c.cast(), g::gtk_button_get_type()) != 0 {
                items.push_str(&format!("[{}]", gtk_str(g::gtk_button_get_label(c.cast())).unwrap_or("(null)")));
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
        assert_eq!(items, "[Python 3][R][Python Interpreter…]");
        // R chosen: the notebook's kernel, started at once
        let r = g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child((*t).kernel_menu.get()));
        go::g_signal_emit_by_name(r.cast(), c"clicked".as_ptr());
        assert_eq!(borrowed(ipynb_doc_kernel_name((*t).doc.get().cast())), Some("ir"));
        assert!((*t).dirty.get() != 0);
        assert!(!(*t).kernel.get().is_null());
        assert_eq!(label((*t).kernel_state.get()), Some("Kernel starting…"));
        assert!(!visible(g::gtk_widget_get_ancestor((*t).kernel_menu.get(), g::gtk_popover_get_type())));
        // The bridge says which kernel started
        wait_idle(t);
        assert_eq!(borrowed(ipynb_doc_kernel_name((*t).doc.get().cast())), Some("python3"));
        ipynb_run_stop(t);

        // No Python at all: the kernel cannot start, the label says why
        let venv = folder().join(".venv");
        let away = folder().join("moved");
        std::fs::rename(&venv, &away).unwrap();
        let path = std::env::var("PATH").unwrap_or_default();
        setenv("PATH", folder().to_str().unwrap());
        ipynb_run_cell(t, 0);
        setenv("PATH", &path);
        assert!((*t).kernel.get().is_null());
        assert_eq!(gl::g_hash_table_size((*t).running.get().cast()), 0);
        assert!(g::gtk_widget_has_css_class((*t).kernel_state.get(), c"ipynb-error".as_ptr()) != 0);
        assert_eq!(label((*t).kernel_state.get()), Some("Running cells needs Python 3"));
        assert!(!sensitive((*t).restart_button.get()));
        let _ = std::fs::rename(&away, &venv);
        teardown(t, win);
    }
}

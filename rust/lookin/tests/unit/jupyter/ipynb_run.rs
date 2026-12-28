//! ipynb_run: cells run by a real kernel (ipynb_kernel) in a tab made by
//! hand (support/ipynb_test_tab.rs). The kernel's bridge is a shell script
//! written by the test as the Python of the notebook folder's virtual
//! environment (.venv/bin/python): each cell's code says what it does (an
//! output, an error, a line asked, running until interrupted). Outputs and
//! counts in the notebook, run states and their marks, the kernel's label
//! and buttons, the input row, the kernels listed in the menu, a kernel
//! that cannot start, run_stop. Needs a display.

use crate::support::display::no_display;
use crate::support::gui::{
    ancestor, child, children, click, emit, first, has_class, label_text, parent, sensitive, tooltip, visible,
};
use crate::support::ipynb_test_tab::{root, spin, tab};
use crate::support::{setenv, tmp_dir, wait_for, Suite};
use gtk4::prelude::*;
use gtk4::{Button, MenuButton, Popover, Window};
use lookin::jupyter::ipynb_kernel::KernelState;
use lookin::jupyter::ipynb_tab_private::{IpynbRunState, IpynbTab};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "ipynb_run",
    display: true,
    cases: &[("run", run), ("run_from", run_from), ("kernels", kernels)],
    ..Suite::BASE
};

// IPYNB_KERNEL_IDLE of jupyter/ipynb_kernel.rs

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
    std::fs::create_dir_all(
        folder.join(".venv").join("lib").join("python3.12").join("site-packages").join("jupyter_client"),
    )
    .unwrap();
    let bin = folder.join(".venv").join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(folder.join(".venv").join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
    lookin::test_hooks::PROJECT_TRUSTED.set(Some(|_| true)); // the Python of the project may run
    let python = bin.join("python");
    std::fs::write(&python, BRIDGE).unwrap();
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
    FOLDER.set(Some(folder));
}

fn setup() -> (Rc<IpynbTab>, Window, MenuButton) {
    setenv("LANGUAGE", "C");
    make_folder();
    let (t, win) = tab(Some(DOC));
    t.dir.put(folder().to_str());
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    let root = root(&t);
    root.prepend(&bar);
    let kernel_button = t.run_bar(&bar);
    bar.append(&kernel_button);
    root.append(&t.input_row_new());
    root.append(&t.kernel_state.w());
    spin(20);
    (t, win, kernel_button)
}

fn teardown(t: &IpynbTab, win: &Window) {
    t.stop_kernel();
    assert!(t.kernel.borrow().is_none());
    assert_eq!(t.timing_source.get(), 0);
    assert_eq!(t.running.len(), 0);
    t.save_source.remove();
    win.destroy();
    spin(20);
    let _ = std::fs::remove_dir_all(folder());
    FOLDER.set(None);
}

/// Until cond(), at most 10 s
fn wait(cond: impl FnMut() -> bool) -> bool {
    wait_for(Duration::from_secs(10), cond)
}

/// Spin until no cell runs (at most 10 s)
fn wait_idle(t: &IpynbTab) {
    let idle = || t.kernel.borrow().as_ref().is_some_and(|k| k.state() == KernelState::Idle);
    wait(|| t.running.is_empty() && idle());
    spin(30);
}

fn has(text: Option<&str>, part: &str) -> bool {
    text.is_some_and(|t| t.contains(part))
}

/// The state of the cell at index, its text checked to start with mark
#[track_caller]
fn state_of(t: &IpynbTab, index: u32, mark: Option<&str>) -> IpynbRunState {
    let (s, text) = t.run_state(index);
    match mark {
        None => assert!(text.is_none()),
        Some(m) => assert!(text.expect("a mark").starts_with(m)),
    }
    s
}

fn json_of(t: &IpynbTab) -> Option<String> {
    Some(String::from_utf8(t.doc.borrow().to_json()).unwrap())
}

fn run() {
    if no_display() {
        return;
    }
    let (t, win, _kernel_button) = setup();
    assert_eq!(label_text(t.kernel_state.w()), "No kernel");
    assert!(!sensitive(t.restart_button.w())); // nothing to restart
    assert!(!sensitive(t.interrupt_button.w()));
    assert_eq!(state_of(&t, 0, None), IpynbRunState::None);
    // Run: waiting at once, then the output and the count
    t.run_cell(0);
    assert!(t.kernel.borrow().is_some());
    assert_eq!(state_of(&t, 0, Some("waiting")), IpynbRunState::Waiting);
    assert!(t.dirty.get());
    wait_idle(&t);
    assert_eq!(state_of(&t, 0, Some("✓")), IpynbRunState::Ok);
    let json = json_of(&t);
    assert!(has(json.as_deref(), "out 1"));
    assert!(has(json.as_deref(), "\"execution_count\": 1"));
    assert_eq!(label_text(t.kernel_state.w()), "Kernel idle (x/.venv)");
    assert_eq!(tooltip(t.kernel_state.w()).as_deref(), Some("/x/.venv/bin/python"));
    assert!(sensitive(t.restart_button.w()));
    assert_eq!(t.doc.borrow().kernel(), Some("Python 3"));

    // An error: its mark; the count of the cell given by the kernel
    t.run_cell(1);
    wait_idle(&t);
    assert_eq!(state_of(&t, 1, Some("✗")), IpynbRunState::Error);
    assert_eq!(t.doc.borrow().execution_count(1), Some(2));
    // A Markdown cell is not sent; out of range: nothing
    t.run_cell(2);
    t.run_cell(9);
    assert_eq!(t.running.len(), 0);
    assert_eq!(state_of(&t, 2, None), IpynbRunState::None);

    // A line asked: the input row, then Enter sends it
    t.run_cell(3);
    assert!(wait(|| visible(t.input_row.w())));
    assert_eq!(label_text(t.input_prompt.w()), "Name: ");
    assert!(visible(t.input_entry.w()));
    assert!(!visible(t.input_password.w()));
    assert_eq!(state_of(&t, 3, Some("●")), IpynbRunState::Running);
    t.input_entry.w().set_text("me");
    emit(&t.input_entry.w(), "activate");
    assert!(!visible(t.input_row.w()));
    wait_idle(&t);
    assert_eq!(state_of(&t, 3, Some("✓")), IpynbRunState::Ok);
    assert!(has(json_of(&t).as_deref(), "got"));
    teardown(&t, &win);
}

fn run_from() {
    if no_display() {
        return;
    }
    let (t, win, kernel_button) = setup();
    t.doc.borrow_mut().set_source(3, b"fine");
    // Run All: every code cell, in order
    click(first(parent(&kernel_button)));
    wait_idle(&t);
    assert_eq!(t.doc.borrow().execution_count(0), Some(1));
    assert_eq!(t.doc.borrow().execution_count(1), Some(2));
    assert_eq!(t.doc.borrow().execution_count(3), Some(3));
    // From the second: its outputs cleared first, the first left
    t.run_from(3);
    wait_idle(&t);
    assert_eq!(t.doc.borrow().execution_count(0), Some(1));
    assert_eq!(t.doc.borrow().execution_count(3), Some(4));
    let json = json_of(&t);
    assert!(!has(json.as_deref(), "out 3"));
    assert!(has(json.as_deref(), "out 4"));
    // A cell running until interrupted, run_stop while it runs
    t.doc.borrow_mut().set_source(0, b"slow");
    t.run_cell(0);
    spin(300);
    assert_eq!(t.running.len(), 1);
    assert_eq!(label_text(t.kernel_state.w()), "Kernel busy (x/.venv)");
    assert!(sensitive(t.interrupt_button.w()));
    click(t.interrupt_button.w());
    wait_idle(&t);
    assert_eq!(state_of(&t, 0, Some("✗")), IpynbRunState::Error);
    t.run_cell(0);
    spin(300);
    t.stop_kernel();
    assert!(t.kernel.borrow().is_none());
    assert_eq!(t.running.len(), 0);
    assert_eq!(state_of(&t, 0, None), IpynbRunState::None);
    teardown(&t, &win);
}

fn kernels() {
    if no_display() {
        return;
    }
    let (t, win, kernel_button) = setup();
    // The user trusts the Python of the project
    let venv = lookin::glib::path_bytes(&folder().join(".venv")).into_owned();
    let trust = lookin::widgets::trust_dialog::project_trust(t.app());
    trust.borrow_mut().set(&venv, lookin::core::project_trust::Trusted::Python, true).unwrap();
    // The menu lists the kernels, then the Python entry
    kernel_button.popup();
    wait(|| t.list_cancel.borrow().is_some());
    wait(|| t.list_cancel.borrow().is_none());
    let menu = t.kernel_menu.w();
    let buttons = children(&menu).into_iter().filter_map(|c| c.downcast::<Button>().ok());
    let items: String = buttons.map(|b| format!("[{}]", b.label().unwrap())).collect();
    assert_eq!(items, "[Python 3][R][Python Interpreter…]");
    // R chosen: the notebook's kernel, started at once
    click(child(&menu, 1));
    assert_eq!(t.doc.borrow().kernel_name().map(|k| std::str::from_utf8(k).unwrap()), Some("ir"));
    assert!(t.dirty.get());
    assert!(t.kernel.borrow().is_some());
    assert_eq!(label_text(t.kernel_state.w()), "Kernel starting…");
    assert!(!visible(ancestor::<Popover>(&menu).unwrap()));
    // The bridge says which kernel started
    wait_idle(&t);
    assert_eq!(t.doc.borrow().kernel_name().map(|k| std::str::from_utf8(k).unwrap()), Some("python3"));
    t.stop_kernel();

    // No Python at all: the kernel cannot start, the label says why
    let venv = folder().join(".venv");
    let away = folder().join("moved");
    std::fs::rename(&venv, &away).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    setenv("PATH", folder().to_str().unwrap());
    t.run_cell(0);
    setenv("PATH", &path);
    assert!(t.kernel.borrow().is_none());
    assert_eq!(t.running.len(), 0);
    assert!(has_class(t.kernel_state.w(), "ipynb-error"));
    assert_eq!(label_text(t.kernel_state.w()), "Running cells needs Python 3");
    assert!(!sensitive(t.restart_button.w()));
    let _ = std::fs::rename(&away, &venv);
    teardown(&t, &win);
}

//! ipynb_save: saving a notebook tab made by hand (support/ipynb_test_tab.rs;
//! another one open on Open.ipynb), the file of its page
//! (editor_page_file()) checked: saved now (only when changed; without a
//! file it only says so; a failure said and logged), saved after a pause
//! once changed, Save As with its dialog answered (the name typed, .ipynb
//! added, problems shown in the dialog asked again, a file that exists
//! replaced only once confirmed, its own file not taken for another tab's),
//! the question before closing a notebook never saved (Escape keeps it
//! open), confirm_quit(). Needs a display.

use crate::support::display::no_display;
use crate::support::gui::{all_of, find, has_class, is, parent, tooltip};
use crate::support::ipynb_test_tab::{root, set_watched, spin, tab, take_calls, IPYNB_TEST_DOC};
use crate::support::{assert_expected_messages, expect_message, poll, setenv, tmp_dir, Suite};
use glib::{ControlFlow, SourceId};
use gtk4::prelude::*;
use gtk4::{Button, Entry, Label, Window};
use lookin::editor::editor_notebooks::{page_file, page_set_file};
use lookin::jupyter::ipynb_doc::IpynbDoc;
use lookin::jupyter::ipynb_save::{
    ipynb_save_as, ipynb_save_may_close, ipynb_tab_confirm_quit, ipynb_tab_mark_changed, ipynb_tab_save_now,
};
use lookin::jupyter::ipynb_tab_private::{IpynbTab, IPYNB_TAB_MAX_CHARS};
use lookin::widgets::dialog::{dismiss_top, window_overlay_new, AppDialog};
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "ipynb_save",
    display: true,
    init: Some(init),
    cases: &[("save_now", save_now), ("save_as", save_as), ("may_close", may_close)],
    ..Suite::BASE
};

// AppResponse of src/widgets/dialog.h
use lookin::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_NO, APP_RESPONSE_OK};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static OTHER_WIN: RefCell<Option<Window>> = const { RefCell::new(None) };
    static DIALOG_WIN: RefCell<Option<Window>> = const { RefCell::new(None) };
    /// the answers left: (typed in the entry, or None; response, 0: dismissed)
    static ANSWERS: RefCell<Option<Vec<(Option<&'static str>, c_int)>>> = const { RefCell::new(None) };
    /// "[entry text|error label]" of each dialog
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) };
}

fn seen() -> String {
    SEEN.with_borrow(|s| s.clone())
}

/// The file name of t's page (page_file()), or "-"
#[track_caller]
fn assert_page_file(t: &IpynbTab, expected: &str) {
    let path = page_file(root(t).upcast_ref()).map(|p| PathBuf::from(String::from_utf8(p).unwrap()));
    assert_eq!(path.map_or("-".into(), |p| p.file_name().unwrap().to_str().unwrap().to_string()), expected);
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

// --- Dialogs answered from the loop AppDialog::run() runs ---

/// The labels of the dialog, its buttons' left out
fn labels(dialog: &AppDialog) -> String {
    let labels = all_of::<Label>(dialog).into_iter().filter(|l| !is::<Button>(parent(l)));
    labels.map(|l| format!("{}{};", if has_class(&l, "error") { "!" } else { "" }, l.text())).collect()
}

fn drive() {
    let win = DIALOG_WIN.with_borrow(Clone::clone).expect("the window");
    let Some(dialog) = find::<AppDialog>(&win) else { return };
    let (text, response) = ANSWERS.with_borrow_mut(|a| {
        let a = a.as_mut().expect("answers");
        assert!(!a.is_empty(), "a dialog not answered");
        a.remove(0)
    });
    let mut s = format!("[{}", labels(&dialog));
    if let Some(entry) = find::<Entry>(&dialog) {
        let typed = entry.text();
        let base = Path::new(&typed).file_name().map_or(typed.as_str(), |b| b.to_str().unwrap());
        // g_path_get_basename(): "." for "", the text itself for blanks
        s.push_str(&format!("entry {}", if typed.is_empty() { "." } else { base }));
        if let Some(text) = text {
            entry.set_text(text);
        }
    }
    s.push(']');
    SEEN.with_borrow_mut(|seen| seen.push_str(&s));
    if response == 0 {
        dismiss_top(&win);
    } else {
        dialog.response(response);
    }
}

fn drive_with(list: &[(Option<&'static str>, c_int)]) -> SourceId {
    ANSWERS.set(Some(list.to_vec()));
    SEEN.with_borrow_mut(String::clear);
    glib::timeout_add_local(Duration::from_millis(5), || {
        drive();
        ControlFlow::Continue
    })
}

fn drive_end(id: SourceId) {
    id.remove();
    ANSWERS.set(None);
}

/// A tab whose folder is a new temporary one (returned, caller removes)
fn save_tab() -> (Rc<IpynbTab>, Window, PathBuf) {
    let (t, win) = tab(Some(IPYNB_TEST_DOC));
    let dir = tmp_dir("test_ipynb_save-XXXXXX");
    t.dir.put(dir.to_str());
    let dialog_win = Window::new();
    dialog_win.set_child(Some(&window_overlay_new(Some(Label::new(Some("explorer")).upcast_ref()))));
    dialog_win.present();
    t.app.window.set(Some(&dialog_win));
    DIALOG_WIN.set(Some(dialog_win));
    // The tabs open: this one, another on Open.ipynb
    let (other, other_win) = tab(Some(IPYNB_TEST_DOC));
    OTHER_WIN.set(Some(other_win));
    other.path.put(dir.join("Open.ipynb").to_str());
    set_watched(&t);
    for tab in [&t, &other] {
        t.app.ipynb_pages.push_weak(&tab.root.widget().unwrap());
    }
    take_calls();
    (t, win, dir)
}

fn file_is_notebook(path: &Path) -> bool {
    let Ok(text) = std::fs::read(path) else { return false };
    IpynbDoc::parse(&text).is_ok_and(|doc| doc.n_cells() == 4)
}

fn close_all(win: &Window, dir: &Path) {
    DIALOG_WIN.take().expect("the window").destroy();
    OTHER_WIN.take().expect("the window").destroy();
    win.destroy();
    std::fs::remove_dir_all(dir).unwrap();
}

fn set_path(t: &IpynbTab, path: &Path) {
    t.path.put(path.to_str());
}

fn save_now() {
    if no_display() {
        return;
    }
    let (t, win, dir) = save_tab();
    // Not changed: nothing
    ipynb_tab_save_now(&t);
    assert_calls("");
    // No file yet: only said (not once closed)
    t.dirty.set(1);
    ipynb_tab_save_now(&t);
    assert_calls("status(Not saved yet (Ctrl+S to choose a file),0)");
    t.closed.set(1);
    ipynb_tab_save_now(&t);
    assert_calls("");
    t.closed.set(0);
    // Written
    set_path(&t, &dir.join("A.ipynb"));
    ipynb_tab_save_now(&t);
    assert_calls("status(Saved,0)");
    assert_eq!(t.dirty.get(), 0);
    assert!(file_is_notebook(&dir.join("A.ipynb")));
    // A failure: said and logged
    set_path(&t, &dir.join("missing").join("B.ipynb"));
    t.dirty.set(1);
    expect_message(None, glib::ffi::G_LOG_LEVEL_WARNING, "*missing/B.ipynb: Not saved: *");
    ipynb_tab_save_now(&t);
    assert_expected_messages();
    let calls = take_calls();
    assert!(calls.starts_with("status(Not saved: "), "{calls}");
    assert!(calls.ends_with(",1)"), "{calls}");
    assert!(t.dirty.get() != 0);
    // Changed: Modified, saved after a pause
    let c_path = dir.join("C.ipynb");
    set_path(&t, &c_path);
    ipynb_tab_mark_changed(&t);
    assert!(t.dirty.get() != 0);
    assert_ne!(t.save_source.get(), 0);
    assert_calls("status(Modified,0)");
    spin(300);
    assert!(!c_path.exists());
    assert!(poll(|| t.dirty.get() == 0));
    assert_eq!(t.save_source.get(), 0);
    assert!(file_is_notebook(&c_path));
    assert_calls("status(Saved,0)");
    // Saved now: the timer dropped
    ipynb_tab_mark_changed(&t);
    assert_calls("status(Modified,0)");
    ipynb_tab_save_now(&t);
    assert_eq!(t.save_source.get(), 0);
    assert_calls("status(Saved,0)");
    close_all(&win, &dir);
}

fn save_as() {
    if no_display() {
        return;
    }
    let (t, win, dir) = save_tab();
    let exists = dir.join("Exists.ipynb");
    std::fs::write(&exists, "{}").unwrap();
    let folder = dir.join("Dir.ipynb");
    std::fs::create_dir(&folder).unwrap();
    let (exists_s, folder_s, dir_s) = (exists.to_str().unwrap(), folder.to_str().unwrap(), dir.to_str().unwrap());
    // Cancelled
    let id = drive_with(&[(Some("Other"), APP_RESPONSE_CANCEL)]);
    assert!(!ipynb_save_as(&t));
    drive_end(id);
    assert_page_file(&t, "-");
    assert_eq!(seen(), "[Save Notebook;File name (from the notebook's folder):;entry Test.ipynb]");
    assert!(t.path.is_none());
    // Empty, a folder, open elsewhere, a file that exists (not replaced, then
    // replaced): asked again each time with the problem
    let id = drive_with(&[
        (Some("  "), APP_RESPONSE_OK),
        (Some("Dir"), APP_RESPONSE_OK),
        (Some("Open"), APP_RESPONSE_OK),
        (Some("Exists"), APP_RESPONSE_OK),
        (None, APP_RESPONSE_CANCEL),
        (None, APP_RESPONSE_OK),
        (None, APP_RESPONSE_OK),
    ]);
    assert!(ipynb_save_as(&t));
    drive_end(id);
    let want = format!(
        "[Save Notebook;File name (from the notebook's folder):;entry Test.ipynb]\
         [Save Notebook;File name (from the notebook's folder):;!Type a file name.;entry   ]\
         [Save Notebook;File name (from the notebook's folder):;!{folder_s} is a folder.;entry Dir]\
         [Save Notebook;File name (from the notebook's folder):;!{dir_s}/Open.ipynb is open in another tab.;entry Open]\
         [Replace File;{exists_s} already exists. Replace it?;]\
         [Save Notebook;File name (from the notebook's folder):;entry Exists]\
         [Replace File;{exists_s} already exists. Replace it?;]"
    );
    assert_eq!(seen(), want);
    assert_eq!(t.path.string().as_deref(), Some(exists_s));
    assert_eq!(t.name.string().as_deref(), Some("Exists.ipynb"));
    assert_eq!(t.dir.string().as_deref(), Some(dir_s));
    assert_eq!(t.dirty.get(), 0);
    assert!(file_is_notebook(&exists));
    assert_eq!(t.label_text.w().text(), "Exists.ipynb");
    assert_eq!(t.label_text.w().width_chars(), 12);
    assert_eq!(tooltip(t.tab_label.w()).as_deref(), Some(exists_s));
    assert_page_file(&t, "Exists.ipynb");
    assert_calls("status(Saved,0)");
    // Its own file: not open in another tab, replaced once confirmed (the
    // page's file cleared first, to see it set again)
    page_set_file(root(&t).upcast_ref(), None);
    let id = drive_with(&[(Some("Exists"), APP_RESPONSE_OK), (None, APP_RESPONSE_OK)]);
    assert!(ipynb_save_as(&t));
    drive_end(id);
    let want = format!(
        "[Save Notebook;File name (from the notebook's folder):;entry Exists.ipynb]\
         [Replace File;{exists_s} already exists. Replace it?;]"
    );
    assert_eq!(seen(), want);
    assert_page_file(&t, "Exists.ipynb");
    assert_calls("status(Saved,0)");
    // A long name, .IPYNB kept, the label's width capped
    let id = drive_with(&[(Some("A notebook with a long name.IPYNB"), APP_RESPONSE_OK)]);
    assert!(ipynb_save_as(&t));
    drive_end(id);
    assert_eq!(t.name.string().as_deref(), Some("A notebook with a long name.IPYNB"));
    assert_eq!(t.label_text.w().width_chars(), IPYNB_TAB_MAX_CHARS as c_int);
    assert_page_file(&t, "A notebook with a long name.IPYNB");
    assert_calls("status(Saved,0)");
    // Dismissed (Escape); a closed tab or none: nothing asked
    let id = drive_with(&[(Some("X"), 0)]);
    assert!(!ipynb_save_as(&t));
    drive_end(id);
    t.closed.set(1);
    assert!(!ipynb_save_as(&t));
    t.closed.set(0);
    assert_calls("");
    assert_page_file(&t, "A notebook with a long name.IPYNB");
    close_all(&win, &dir);
}

fn may_close() {
    if no_display() {
        return;
    }
    let (t, win, dir) = save_tab();
    // Not changed, or with a file: closes without asking
    assert!(ipynb_save_may_close(&t));
    t.dirty.set(1);
    set_path(&t, &dir.join("Test.ipynb"));
    assert!(ipynb_save_may_close(&t));
    t.path.put(None);
    // Cancel: stays open
    let id = drive_with(&[(None, APP_RESPONSE_CANCEL)]);
    assert!(!ipynb_save_may_close(&t));
    drive_end(id);
    assert_eq!(seen(), "[Unsaved Notebook;Test.ipynb has never been saved. Save it before closing?;]");
    assert!(t.dirty.get() != 0);
    // Dismissed (Escape): stays open
    let id = drive_with(&[(None, 0)]);
    assert!(!ipynb_save_may_close(&t));
    drive_end(id);
    assert!(t.dirty.get() != 0);
    // Save…: Save As, cancelled: stays open
    let id = drive_with(&[(None, APP_RESPONSE_OK), (None, APP_RESPONSE_CANCEL)]);
    assert!(!ipynb_save_may_close(&t));
    drive_end(id);
    // confirm_quit asks the same of every notebook page
    let id = drive_with(&[(None, APP_RESPONSE_CANCEL)]);
    assert_eq!(ipynb_tab_confirm_quit(t.app), 0);
    drive_end(id);
    assert_eq!(seen(), "[Unsaved Notebook;Test.ipynb has never been saved. Save it before closing?;]");
    // Close Without Saving: given up
    let id = drive_with(&[(None, APP_RESPONSE_NO)]);
    assert!(ipynb_tab_confirm_quit(t.app) != 0);
    drive_end(id);
    assert_eq!(t.dirty.get(), 0);
    // Save…: saved where typed
    t.dirty.set(1);
    let id = drive_with(&[(None, APP_RESPONSE_OK), (Some("Kept"), APP_RESPONSE_OK)]);
    assert!(ipynb_save_may_close(&t));
    drive_end(id);
    let kept = dir.join("Kept.ipynb");
    assert_eq!(t.path.string().as_deref(), kept.to_str());
    assert!(file_is_notebook(&kept));
    assert_page_file(&t, "Kept.ipynb");
    assert_calls("status(Saved,0)");
    close_all(&win, &dir);
}

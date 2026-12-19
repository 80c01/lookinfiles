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
use crate::support::ipynb_test_tab::{gtk_str, set_watched, spin, tab, take_calls, IPYNB_TEST_DOC};
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi as gl;
use glib::gobject_ffi as go;
use gtk4::ffi as g;
use lookin::editor::editor_notebooks::{editor_page_file, editor_page_set_file};
use lookin::jupyter::ipynb_doc::{ipynb_doc_free, ipynb_doc_n_cells, ipynb_doc_parse};
use lookin::jupyter::ipynb_save::{ipynb_save_as, ipynb_save_may_close, ipynb_tab_confirm_quit, ipynb_tab_mark_changed, ipynb_tab_save_now};
use lookin::jupyter::ipynb_tab_private::{IpynbTab, IPYNB_TAB_MAX_CHARS};
use lookin::widgets::dialog::{app_dialog_dismiss_top, app_dialog_get_type, app_dialog_response, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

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
    static OTHER_WIN: Cell<*mut g::GtkWidget> = const { Cell::new(null_mut()) };
    static DIALOG_WIN: Cell<*mut g::GtkWidget> = const { Cell::new(null_mut()) };
    /// the answers left: (typed in the entry, or None; response, 0: dismissed)
    static ANSWERS: RefCell<Option<Vec<(Option<&'static str>, c_int)>>> = const { RefCell::new(None) };
    /// "[entry text|error label]" of each dialog
    static SEEN: RefCell<String> = const { RefCell::new(String::new()) };
}

fn seen() -> String {
    SEEN.with_borrow(|s| s.clone())
}

/// The file name of t's page (editor_page_file()), or "-"
unsafe fn assert_page_file(t: *mut IpynbTab, expected: &str) {
    // SAFETY: the page of a live tab
    let path = unsafe { borrowed(editor_page_file((*t).root.get())) };
    let base = path.map_or("-".to_string(), |p| Path::new(p).file_name().unwrap().to_str().unwrap().to_string());
    assert_eq!(base, expected);
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

// --- Dialogs answered from the loop app_dialog_run() runs ---

fn is_a(w: *mut g::GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { go::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn find_type(w: *mut g::GtkWidget, t: glib::ffi::GType) -> *mut g::GtkWidget {
    if w.is_null() {
        return null_mut();
    }
    if is_a(w, t) {
        return w;
    }
    // SAFETY: live widgets
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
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

fn labels(w: *mut g::GtkWidget, s: &mut String) {
    // SAFETY: live widgets
    unsafe {
        if is_a(w, g::gtk_label_get_type()) && !is_a(g::gtk_widget_get_parent(w), g::gtk_button_get_type()) {
            let text = gtk_str(g::gtk_label_get_text(w.cast())).unwrap_or("(null)");
            if text != "explorer" {
                let error = if g::gtk_widget_has_css_class(w, c"error".as_ptr()) != 0 { "!" } else { "" };
                s.push_str(&format!("{error}{text};"));
            }
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            labels(c, s);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

unsafe extern "C" fn drive(_data: *mut c_void) -> gl::gboolean {
    // SAFETY: the dialog window of the case
    let dialog = unsafe { find_type(g::gtk_window_get_child(DIALOG_WIN.get().cast()), app_dialog_get_type()) };
    if dialog.is_null() {
        return gl::G_SOURCE_CONTINUE;
    }
    let (text, response) = ANSWERS.with_borrow_mut(|a| {
        let a = a.as_mut().expect("answers");
        assert!(!a.is_empty(), "a dialog not answered");
        a.remove(0)
    });
    let mut s = String::from("[");
    labels(dialog, &mut s);
    let entry = find_type(dialog, g::gtk_entry_get_type());
    if !entry.is_null() {
        // SAFETY: a live entry
        let typed = gtk_str(unsafe { g::gtk_editable_get_text(entry.cast()) }).unwrap_or("").to_string();
        let base = Path::new(&typed).file_name().map_or(typed.clone(), |b| b.to_str().unwrap().to_string());
        // g_path_get_basename(): "." for "", the text itself for blanks
        let base = if typed.is_empty() { ".".to_string() } else { base };
        s.push_str(&format!("entry {base}"));
        if let Some(text) = text {
            let c = cstr(text);
            // SAFETY: a live entry; a C string
            unsafe { g::gtk_editable_set_text(entry.cast(), c.as_ptr()) };
        }
    }
    s.push(']');
    SEEN.with_borrow_mut(|seen| seen.push_str(&s));
    // SAFETY: the dialog window and the dialog of the case
    unsafe {
        if response == 0 {
            app_dialog_dismiss_top(DIALOG_WIN.get().cast());
        } else {
            app_dialog_response(dialog.cast(), response);
        }
    }
    gl::G_SOURCE_CONTINUE
}

fn drive_with(list: &[(Option<&'static str>, c_int)]) -> u32 {
    ANSWERS.set(Some(list.to_vec()));
    SEEN.with_borrow_mut(String::clear);
    // SAFETY: a timer of the case, removed by drive_end()
    unsafe { gl::g_timeout_add(5, Some(drive), null_mut()) }
}

fn drive_end(id: u32) {
    // SAFETY: the timer of drive_with()
    unsafe { gl::g_source_remove(id) };
    ANSWERS.set(None);
}

/// A tab whose folder is a new temporary one (returned, caller removes)
unsafe fn save_tab() -> (*mut IpynbTab, *mut g::GtkWidget, PathBuf) {
    unsafe {
        let (t, win) = tab(Some(IPYNB_TEST_DOC));
        let dir = tmp_dir("test_ipynb_save-XXXXXX");
        gl::g_free((*t).dir.get().cast());
        let d = cstr(dir.to_str().unwrap());
        (*t).dir.set(gl::g_strdup(d.as_ptr()));
        let dialog_win = g::gtk_window_new();
        g::gtk_window_set_child(dialog_win.cast(), app_dialog_window_overlay_new(g::gtk_label_new(c"explorer".as_ptr())));
        g::gtk_window_present(dialog_win.cast());
        DIALOG_WIN.set(dialog_win);
        (*(*t).app.get()).window = dialog_win.cast();
        // The tabs open: this one, another on Open.ipynb
        let (other, other_win) = tab(Some(IPYNB_TEST_DOC));
        OTHER_WIN.set(other_win);
        let open = cstr(dir.join("Open.ipynb").to_str().unwrap());
        (*other).path.set(gl::g_strdup(open.as_ptr()));
        set_watched(t);
        (*(*t).app.get()).ipynb_pages = gl::g_ptr_array_new().cast();
        gl::g_ptr_array_add((*(*t).app.get()).ipynb_pages.cast(), (*t).root.get().cast());
        gl::g_ptr_array_add((*(*t).app.get()).ipynb_pages.cast(), (*other).root.get().cast());
        take_calls();
        (t, win, dir)
    }
}

fn file_is_notebook(path: &Path) -> bool {
    let Ok(text) = std::fs::read(path) else { return false };
    // SAFETY: the bytes and their length; the notebook freed
    unsafe {
        let doc = ipynb_doc_parse(text.as_ptr().cast(), text.len(), null_mut());
        let ok = !doc.is_null() && ipynb_doc_n_cells(doc) == 4;
        if !doc.is_null() {
            ipynb_doc_free(doc);
        }
        ok
    }
}

unsafe fn close_all(win: *mut g::GtkWidget, dir: &Path) {
    unsafe {
        g::gtk_window_destroy(DIALOG_WIN.get().cast());
        g::gtk_window_destroy(OTHER_WIN.get().cast());
        g::gtk_window_destroy(win.cast());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

unsafe fn set_path(t: *mut IpynbTab, path: &Path) {
    let c = cstr(path.to_str().unwrap());
    unsafe {
        gl::g_free((*t).path.get().cast());
        (*t).path.set(gl::g_strdup(c.as_ptr()));
    }
}

unsafe fn path_of(t: *mut IpynbTab) -> Option<String> {
    unsafe { borrowed((*t).path.get()).map(String::from) }
}

fn save_now() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the tabs of the case, live until their windows go
    unsafe {
        let (t, win, dir) = save_tab();
        // Not changed: nothing
        ipynb_tab_save_now(t);
        assert_calls("");
        // No file yet: only said (not once closed)
        (*t).dirty.set(1);
        ipynb_tab_save_now(t);
        assert_calls("status(Not saved yet (Ctrl+S to choose a file),0)");
        (*t).closed.set(1);
        ipynb_tab_save_now(t);
        assert_calls("");
        (*t).closed.set(0);
        // Written
        set_path(t, &dir.join("A.ipynb"));
        ipynb_tab_save_now(t);
        assert_calls("status(Saved,0)");
        assert_eq!((*t).dirty.get(), 0);
        assert!(file_is_notebook(&dir.join("A.ipynb")));
        // A failure: said and logged
        set_path(t, &dir.join("missing").join("B.ipynb"));
        (*t).dirty.set(1);
        gl::g_test_expect_message(std::ptr::null(), gl::G_LOG_LEVEL_WARNING, c"*missing/B.ipynb: Not saved: *".as_ptr());
        ipynb_tab_save_now(t);
        gl::g_test_assert_expected_messages_internal(c"lookin".as_ptr(), c"ipynb_save.rs".as_ptr(), line!() as c_int, c"".as_ptr());
        let calls = take_calls();
        assert!(calls.starts_with("status(Not saved: "), "{calls}");
        assert!(calls.ends_with(",1)"), "{calls}");
        assert!((*t).dirty.get() != 0);
        // Changed: Modified, saved after a pause
        let c_path = dir.join("C.ipynb");
        set_path(t, &c_path);
        ipynb_tab_mark_changed(t);
        assert!((*t).dirty.get() != 0);
        assert_ne!((*t).save_source.get(), 0);
        assert_calls("status(Modified,0)");
        spin(300);
        assert!(!c_path.exists());
        let mut i = 0;
        while i < 300 && (*t).dirty.get() != 0 {
            spin(10);
            i += 1;
        }
        assert_eq!((*t).dirty.get(), 0);
        assert_eq!((*t).save_source.get(), 0);
        assert!(file_is_notebook(&c_path));
        assert_calls("status(Saved,0)");
        // Saved now: the timer dropped
        ipynb_tab_mark_changed(t);
        assert_calls("status(Modified,0)");
        ipynb_tab_save_now(t);
        assert_eq!((*t).save_source.get(), 0);
        assert_calls("status(Saved,0)");
        close_all(win, &dir);
    }
}

fn save_as() {
    if no_display() {
        return;
    }
    // SAFETY: as in save_now()
    unsafe {
        let (t, win, dir) = save_tab();
        let exists = dir.join("Exists.ipynb");
        std::fs::write(&exists, "{}").unwrap();
        let folder = dir.join("Dir.ipynb");
        std::fs::create_dir(&folder).unwrap();
        let (exists_s, folder_s, dir_s) = (exists.to_str().unwrap(), folder.to_str().unwrap(), dir.to_str().unwrap());
        // Cancelled
        let id = drive_with(&[(Some("Other"), APP_RESPONSE_CANCEL)]);
        assert_eq!(ipynb_save_as(t), 0);
        drive_end(id);
        assert_page_file(t, "-");
        assert_eq!(seen(), "[Save Notebook;File name (from the notebook's folder):;entry Test.ipynb]");
        assert!((*t).path.get().is_null());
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
        assert!(ipynb_save_as(t) != 0);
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
        assert_eq!(path_of(t).as_deref(), Some(exists_s));
        assert_eq!(borrowed((*t).name.get()), Some("Exists.ipynb"));
        assert_eq!(borrowed((*t).dir.get()), Some(dir_s));
        assert_eq!((*t).dirty.get(), 0);
        assert!(file_is_notebook(&exists));
        assert_eq!(gtk_str(g::gtk_label_get_text((*t).label_text.get().cast())), Some("Exists.ipynb"));
        assert_eq!(g::gtk_label_get_width_chars((*t).label_text.get().cast()), 12);
        assert_eq!(gtk_str(g::gtk_widget_get_tooltip_text((*t).tab_label.get())), Some(exists_s));
        assert_page_file(t, "Exists.ipynb");
        assert_calls("status(Saved,0)");
        // Its own file: not open in another tab, replaced once confirmed (the
        // page's file cleared first, to see it set again)
        editor_page_set_file((*t).root.get(), null_mut());
        let id = drive_with(&[(Some("Exists"), APP_RESPONSE_OK), (None, APP_RESPONSE_OK)]);
        assert!(ipynb_save_as(t) != 0);
        drive_end(id);
        let want = format!(
            "[Save Notebook;File name (from the notebook's folder):;entry Exists.ipynb]\
             [Replace File;{exists_s} already exists. Replace it?;]"
        );
        assert_eq!(seen(), want);
        assert_page_file(t, "Exists.ipynb");
        assert_calls("status(Saved,0)");
        // A long name, .IPYNB kept, the label's width capped
        let id = drive_with(&[(Some("A notebook with a long name.IPYNB"), APP_RESPONSE_OK)]);
        assert!(ipynb_save_as(t) != 0);
        drive_end(id);
        assert_eq!(borrowed((*t).name.get()), Some("A notebook with a long name.IPYNB"));
        assert_eq!(g::gtk_label_get_width_chars((*t).label_text.get().cast()), IPYNB_TAB_MAX_CHARS as c_int);
        assert_page_file(t, "A notebook with a long name.IPYNB");
        assert_calls("status(Saved,0)");
        // Dismissed (Escape); a closed tab or none: nothing asked
        let id = drive_with(&[(Some("X"), 0)]);
        assert_eq!(ipynb_save_as(t), 0);
        drive_end(id);
        (*t).closed.set(1);
        assert_eq!(ipynb_save_as(t), 0);
        (*t).closed.set(0);
        assert_eq!(ipynb_save_as(null_mut()), 0);
        assert_calls("");
        assert_page_file(t, "A notebook with a long name.IPYNB");
        close_all(win, &dir);
    }
}

fn may_close() {
    if no_display() {
        return;
    }
    // SAFETY: as in save_now()
    unsafe {
        let (t, win, dir) = save_tab();
        // Not changed, or with a file: closes without asking
        assert!(ipynb_save_may_close(t) != 0);
        assert!(ipynb_save_may_close(null_mut()) != 0);
        (*t).dirty.set(1);
        set_path(t, &dir.join("Test.ipynb"));
        assert!(ipynb_save_may_close(t) != 0);
        gl::g_free((*t).path.get().cast());
        (*t).path.set(null_mut());
        // Cancel: stays open
        let id = drive_with(&[(None, APP_RESPONSE_CANCEL)]);
        assert_eq!(ipynb_save_may_close(t), 0);
        drive_end(id);
        assert_eq!(seen(), "[Unsaved Notebook;Test.ipynb has never been saved. Save it before closing?;]");
        assert!((*t).dirty.get() != 0);
        // Dismissed (Escape): stays open
        let id = drive_with(&[(None, 0)]);
        assert_eq!(ipynb_save_may_close(t), 0);
        drive_end(id);
        assert!((*t).dirty.get() != 0);
        // Save…: Save As, cancelled: stays open
        let id = drive_with(&[(None, APP_RESPONSE_OK), (None, APP_RESPONSE_CANCEL)]);
        assert_eq!(ipynb_save_may_close(t), 0);
        drive_end(id);
        // confirm_quit asks the same of every notebook page
        let id = drive_with(&[(None, APP_RESPONSE_CANCEL)]);
        assert_eq!(ipynb_tab_confirm_quit((*t).app.get()), 0);
        drive_end(id);
        assert_eq!(seen(), "[Unsaved Notebook;Test.ipynb has never been saved. Save it before closing?;]");
        // Close Without Saving: given up
        let id = drive_with(&[(None, APP_RESPONSE_NO)]);
        assert!(ipynb_tab_confirm_quit((*t).app.get()) != 0);
        drive_end(id);
        assert_eq!((*t).dirty.get(), 0);
        assert!(ipynb_tab_confirm_quit(null_mut()) != 0);
        // Save…: saved where typed
        (*t).dirty.set(1);
        let id = drive_with(&[(None, APP_RESPONSE_OK), (Some("Kept"), APP_RESPONSE_OK)]);
        assert!(ipynb_save_may_close(t) != 0);
        drive_end(id);
        let kept = dir.join("Kept.ipynb");
        assert_eq!(path_of(t).as_deref(), kept.to_str());
        assert!(file_is_notebook(&kept));
        assert_page_file(t, "Kept.ipynb");
        assert_calls("status(Saved,0)");
        close_all(win, &dir);
    }
}

//! Saving the Jupyter notebook tabs (see ipynb_tab.rs): written to their file
//! shortly after each change; a notebook made in memory (no file yet) is
//! written once a file name is chosen (Ctrl+S, or when it is closed)

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_slots::PageList;
use crate::core::app_types::App;
use crate::core::vfs::vfs_file_test;
use crate::editor::editor_notebooks::page_set_file;
use crate::editor::file_save::file_save_text;
use crate::gettext::tr;
use crate::gettext::tr_static;
use crate::jupyter::ipynb_tab_private::*;
use crate::widgets::dialog::AppDialog;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::rc::Rc;
use std::time::Duration;

const SAVE_DELAY_MS: u64 = 1000;

/// The translated format with its one %s replaced by s
fn printf_s(format: &str, s: &str) -> String {
    String::from_utf8_lossy(&crate::glib::printf_s(format, s.as_bytes())).into_owned()
}

impl IpynbTab {
    /// The notebook as JSON
    fn doc_json(&self) -> Vec<u8> {
        self.doc.borrow().to_json()
    }
}

/// A path as shown to the user (a remote one as "<machine>:<path>")
pub(crate) fn path_display(app: App, path: &str) -> String {
    String::from_utf8_lossy(&app.explorer.display_path(path.as_bytes())).into_owned()
}

impl IpynbTab {
    /// Write the changes now (a notebook without a file: only says so)
    pub fn save_now(&self) {
        self.save_source.remove();
        if !self.dirty.get() {
            return;
        }
        let Some(path) = self.path.string() else {
            if !self.closed.get() {
                self.set_status(&tr("Not saved yet (Ctrl+S to choose a file)"), false);
            }
            return;
        };
        match file_save_text(path.as_bytes(), &self.doc_json()) {
            Err(e) => {
                let msg = printf_s(tr_static("Not saved: %s"), e.message());
                if !self.closed.get() {
                    self.set_status(&msg, true);
                }
                glib::g_log!(glib::LogLevel::Warning, "{}: {}", path, msg);
            }
            Ok(()) => {
                self.dirty.set(false);
                if !self.closed.get() {
                    self.set_status(&tr("Saved"), false);
                }
            }
        }
    }

    /// The notebook changed: saved shortly
    pub fn mark_changed(&self) {
        self.dirty.set(true);
        self.set_status(&tr("Modified"), false);
        let weak = self.weak();
        self.save_source.set(glib::timeout_add_local_once(Duration::from_millis(SAVE_DELAY_MS), move || {
            if let Some(t) = weak.upgrade() {
                t.save_source.forget();
                t.save_now();
            }
        }));
        self.tagbar_changed();
    }
}

// --- A notebook without a file ---

/// A wrapped label added to bx
pub fn dialog_label(bx: &gtk4::Box, text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_wrap(true);
    label.set_max_width_chars(60);
    label.set_xalign(0.0);
    bx.append(&label);
    label
}

/// The margined box of an AppDialog's content area, for its widgets
pub fn dialog_body(dlg: &AppDialog) -> gtk4::Box {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dlg.content_area().append(&bx);
    bx
}

/// An AppDialog of the tab's window, with its buttons and the response to
/// Enter: shown by run(), destroyed when dropped
struct Dialog(AppDialog);

impl Dialog {
    fn new(t: &IpynbTab, title: &str, buttons: &[(&str, ResponseType)], default: ResponseType) -> Dialog {
        let window = t.app().frame.window.get();
        let dlg = AppDialog::new(Some(title), window.as_ref());
        for &(label, response) in buttons {
            dlg.add_button(label, response);
        }
        dlg.set_default_response(default);
        Dialog(dlg)
    }

    /// The box for its widgets
    fn body(&self) -> gtk4::Box {
        dialog_body(&self.0)
    }

    /// Shown until a response, focus (else the button of response) focused
    fn run(&self, focus: Option<&gtk4::Widget>, button: ResponseType) -> ResponseType {
        let focus = focus.cloned().or_else(|| self.0.widget_for_response(button));
        self.0.run(focus.as_ref())
    }
}

impl Drop for Dialog {
    fn drop(&mut self) {
        self.0.destroy();
    }
}

impl IpynbTab {
    /// The file typed for the notebook: ~ and a relative name from its
    /// directory, "<machine>:<path>" on a connected machine, .ipynb added when
    /// missing; None when empty, Err when out of a machine's mounted folder
    fn typed_path(&self, text: &str) -> Result<Option<String>, ()> {
        let name = text.trim_matches(|c: char| c.is_ascii_whitespace());
        if name.is_empty() {
            return Ok(None);
        }
        let remote = self
            .app()
            .explorer
            .parse_path(name.as_bytes())
            .map(|local| local.map(|l| String::from_utf8_lossy(&l).into_owned()));
        let mut full = if let Some(remote) = remote {
            remote.ok_or(())?
        } else if name == "~" || name.starts_with("~/") {
            let home = glib::home_dir();
            let rest = name[1..].trim_start_matches('/');
            if rest.is_empty() { home } else { home.join(rest) }.to_string_lossy().into_owned()
        } else if std::path::Path::new(name).is_absolute() {
            name.to_string()
        } else {
            std::path::Path::new(&self.dir.string().unwrap_or_default()).join(name).to_string_lossy().into_owned()
        };
        if !full.to_ascii_lowercase().ends_with(".ipynb") {
            full.push_str(".ipynb");
        }
        Ok(Some(full))
    }

    /// Replace the file at path? (Enter: no)
    fn confirm_replace(&self, path: &str) -> bool {
        let dlg = Dialog::new(
            self,
            &tr("Replace File"),
            &[(&tr("_Cancel"), ResponseType::Cancel), (&tr("_Replace"), ResponseType::Ok)],
            ResponseType::Cancel,
        );
        dialog_label(
            &dlg.body(),
            &printf_s(tr_static("%s already exists. Replace it?"), &path_display(self.app(), path)),
        );
        dlg.run(None, ResponseType::Cancel) == ResponseType::Ok
    }

    /// The tab edits the file at path from now on
    fn set_path(&self, path: &str) {
        let p = std::path::Path::new(path);
        // As g_path_get_basename() and g_path_get_dirname()
        let name = p.file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
        let dir = match p.parent() {
            Some(d) if !d.as_os_str().is_empty() => d.to_string_lossy().into_owned(),
            _ if path.starts_with('/') => "/".to_string(),
            _ => ".".to_string(),
        };
        self.name.put(Some(&name));
        self.dir.put(Some(&dir));
        self.path.put(Some(path));
        if let Some(label) = self.label_text.opt() {
            label.set_text(&name);
            label.set_width_chars(name.chars().count().min(IPYNB_TAB_MAX_CHARS as usize) as i32);
        }
        if let Some(tab_label) = self.tab_label.opt() {
            tab_label.set_tooltip_text(Some(&path_display(self.app(), path)));
        }
        if let Some(root) = self.root.widget() {
            page_set_file(&root, Some(path.as_bytes()));
        }
    }

    /// Ask for a file name and write the notebook there; the tab edits that file
    /// from then on. False when cancelled.
    pub fn save_as(&self) -> bool {
        if self.closed.get() {
            return false;
        }
        let local = std::path::Path::new(&self.dir.string().unwrap_or_default())
            .join(self.name.string().unwrap_or_default())
            .to_string_lossy()
            .into_owned();
        let mut text = path_display(self.app(), &local);
        let mut problem: Option<String> = None;
        loop {
            let dlg = Dialog::new(
                self,
                &tr("Save Notebook"),
                &[(&tr("_Cancel"), ResponseType::Cancel), (&tr("_Save"), ResponseType::Ok)],
                ResponseType::Ok,
            );
            let bx = dlg.body();
            dialog_label(&bx, &tr("File name (from the notebook's folder):"));
            let entry = gtk4::Entry::new();
            entry.set_text(&text);
            entry.set_activates_default(true);
            entry.set_size_request(360, -1);
            bx.append(&entry);
            if let Some(p) = problem.take() {
                dialog_label(&bx, &p).add_css_class("error");
            }
            let response = dlg.run(Some(entry.upcast_ref()), ResponseType::Ok);
            text = entry.text().to_string();
            drop(dlg);
            if response != ResponseType::Ok || self.closed.get() {
                return false;
            }

            let typed = self.typed_path(&text);
            let Ok(path) = typed else {
                problem = Some(tr("Only the folder opened on the remote machine can be used."));
                continue;
            };
            let Some(path) = path else {
                problem = Some(tr("Type a file name."));
                continue;
            };
            let shown = path_display(self.app(), &path);
            let open = ipynb_tab_find_path(self.app(), path.as_bytes());
            if open.is_some_and(|o| !std::ptr::eq(Rc::as_ptr(&o), self)) {
                problem = Some(printf_s(tr_static("%s is open in another tab."), &shown));
            } else if vfs_file_test(path.as_bytes(), glib::ffi::G_FILE_TEST_IS_DIR as i32) {
                problem = Some(printf_s(tr_static("%s is a folder."), &shown));
            } else if !vfs_file_test(path.as_bytes(), glib::ffi::G_FILE_TEST_EXISTS as i32)
                || self.confirm_replace(&path)
            {
                match file_save_text(path.as_bytes(), &self.doc_json()) {
                    Ok(()) => {
                        self.set_path(&path);
                        self.dirty.set(false);
                        self.set_status(&tr("Saved"), false);
                        app_emit(self.app(), AppEvent::FilesChanged);
                        return true;
                    }
                    Err(e) => problem = Some(printf_s(tr_static("Not saved: %s"), e.message())),
                }
            }
            // problem None: not replaced, asked again
        }
    }

    /// Before closing: a notebook without a file and with changes asks to save
    /// them (Save As), drop them, or stay open (false)
    pub fn may_close(&self) -> bool {
        if self.closed.get() || !self.path.is_none() || !self.dirty.get() {
            return true;
        }
        let dlg = Dialog::new(
            self,
            &tr("Unsaved Notebook"),
            &[
                (&tr("_Cancel"), ResponseType::Cancel),
                (&tr("Close _Without Saving"), ResponseType::No),
                (&tr("_Save…"), ResponseType::Ok),
            ],
            // Destructive choice: Enter keeps the notebook
            ResponseType::Cancel,
        );
        dialog_label(
            &dlg.body(),
            &printf_s(
                tr_static("%s has never been saved. Save it before closing?"),
                &self.name.string().unwrap_or_default(),
            ),
        );
        let response = dlg.run(None, ResponseType::Cancel);
        drop(dlg);
        if response == ResponseType::Ok {
            return self.save_as();
        }
        if response != ResponseType::No {
            return false;
        }
        self.dirty.set(false); // given up
        true
    }
}

/// Whether the app may quit: every notebook without a file asked first
pub fn ipynb_tab_confirm_quit(ipynb_pages: &PageList<gtk4::Widget>) -> bool {
    for page in ipynb_pages.snapshot() {
        if let Some(t) = tab_of_widget(&page) {
            if !t.may_close() {
                return false;
            }
        }
    }
    true
}

//! Folder suggestions under a folder field (explorer/folder_suggest.rs):
//! path_suggest's subfolders of the path typed, then the recent folders
//! that go on from it; for any other text, the recent folders matching it
//! as in Ctrl+P.

use crate::core::app_types::AppData;
use crate::core::folder_complete;
use crate::explorer::nav_history::nav_history_recent;
use crate::glib::{self as g, Gboolean};
use crate::search::fuzzy_match::fuzzy_match_score;
use crate::widgets::path_suggest::{path_suggest_attach, path_suggest_is_open, path_suggest_set_extra};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use std::ffi::{c_char, c_int, c_void, CStr};

use crate::widgets::path_suggest::{PATH_SUGGEST_FOLDERS, PATH_SUGGEST_MAX};

unsafe fn folders_of(app: *mut AppData) -> &'static [*mut c_char] {
    g::ptr_array_items((*nav_history_recent(app)).folders)
}

/// The recent folders going on from the path typed
unsafe fn add_recent_below(folders: &[*mut c_char], text: *const c_char, out: *mut gffi::GPtrArray) {
    let home = gffi::g_get_home_dir();
    let tilde = *text as u8 == b'~';
    let typed = if tilde { gffi::g_strconcat(home, text.add(1), std::ptr::null::<c_char>()) } else { gffi::g_strdup(text) };
    let t = CStr::from_ptr(typed).to_bytes();
    for &path in folders {
        if (*out).len >= PATH_SUGGEST_MAX {
            break;
        }
        let p = CStr::from_ptr(path).to_bytes();
        if !p.starts_with(t) || p == t {
            continue;
        }
        gffi::g_ptr_array_add(out, if tilde { g::strdup(&folder_complete::tilde(CStr::from_ptr(path).to_bytes(), g::cstr(home))) } else { gffi::g_strdup(path) }.cast());
    }
    gffi::g_free(typed.cast());
}

/// The recent folders matching text as in Ctrl+P (all of them, most recent
/// first, for no text)
unsafe fn add_recent_matching(folders: &[*mut c_char], text: *const c_char, out: *mut gffi::GPtrArray) {
    let home = gffi::g_get_home_dir();
    let empty = *text == 0;
    let mut shown: Vec<*mut c_char> = Vec::new();
    let mut scored: Vec<(c_int, *mut c_char)> = Vec::new();
    for (i, &folder) in folders.iter().enumerate() {
        let path = g::strdup(&folder_complete::tilde(CStr::from_ptr(folder).to_bytes(), g::cstr(home)));
        shown.push(path);
        let score = if empty { -(i as c_int) } else { fuzzy_match_score(CStr::from_ptr(text).to_bytes(), CStr::from_ptr(path).to_bytes()) };
        if !empty && score < 0 {
            continue;
        }
        scored.push((score, path));
    }
    scored.sort_by(|x, y| {
        if x.0 != y.0 {
            y.0.cmp(&x.0)
        } else {
            gffi::g_utf8_collate(x.1, y.1).cmp(&0)
        }
    });
    for &(_, path) in &scored {
        if (*out).len >= PATH_SUGGEST_MAX {
            break;
        }
        gffi::g_ptr_array_add(out, gffi::g_strdup(path).cast());
    }
    for p in shown {
        gffi::g_free(p.cast());
    }
}

unsafe extern "C" fn add_recent(text: *const c_char, is_path: c_int, out: *mut gffi::GPtrArray, data: *mut c_void) {
    let folders = folders_of(data.cast());
    if is_path != 0 {
        add_recent_below(folders, text, out);
    } else {
        add_recent_matching(folders, text, out);
    }
}

/// # Safety
/// `entry` a GtkEntry, `app` the application, alive as long as it.
pub unsafe extern "C" fn folder_suggest_attach(entry: *mut gtk::GtkWidget, app: *mut AppData) {
    path_suggest_attach(entry, PATH_SUGGEST_FOLDERS);
    path_suggest_set_extra(entry, Some(add_recent), app.cast());
}

/// TRUE while the suggestions of entry are on screen
///
/// # Safety
/// `entry` NULL or a widget.
pub unsafe extern "C" fn folder_suggest_is_open(entry: *mut gtk::GtkWidget) -> Gboolean {
    path_suggest_is_open(entry)
}

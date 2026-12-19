//! Folder suggestions under a folder field (explorer/folder_suggest.rs):
//! path_suggest's subfolders of the path typed, then the recent folders
//! that go on from it; for any other text, the recent folders matching it
//! as in Ctrl+P.

#![forbid(unsafe_code)]

use crate::core::app_types::AppData;
use crate::core::folder_complete;
use crate::explorer::nav_history::nav_history_recent;
use crate::glib as g;
use crate::search::fuzzy_match::fuzzy_match_score;
use crate::widgets::path_suggest::{path_suggest_attach_to, path_suggest_open, path_suggest_set_extra_fn};
use std::rc::Rc;

use crate::widgets::path_suggest::{PATH_SUGGEST_FOLDERS, PATH_SUGGEST_MAX};

fn home() -> Vec<u8> {
    g::path_bytes(&gtk4::glib::home_dir()).into_owned()
}

/// The recent folders going on from the path typed
fn add_recent_below(folders: &[&[u8]], text: &[u8], out: &mut Vec<Vec<u8>>) {
    let home = home();
    let tilde = text.first() == Some(&b'~');
    let typed: Vec<u8> = if tilde { [home.as_slice(), &text[1..]].concat() } else { text.to_vec() };
    for &p in folders {
        if out.len() >= PATH_SUGGEST_MAX as usize {
            break;
        }
        if !p.starts_with(&typed) || p == typed.as_slice() {
            continue;
        }
        out.push(if tilde { folder_complete::tilde(p, Some(&home)) } else { p.to_vec() });
    }
}

/// The recent folders matching text as in Ctrl+P (all of them, most recent
/// first, for no text)
fn add_recent_matching(folders: &[&[u8]], text: &[u8], out: &mut Vec<Vec<u8>>) {
    let home = home();
    let empty = text.is_empty();
    let mut scored: Vec<(i32, Vec<u8>)> = Vec::new();
    for (i, &folder) in folders.iter().enumerate() {
        let path = folder_complete::tilde(folder, Some(&home));
        let score = if empty { -(i as i32) } else { fuzzy_match_score(text, &path) };
        if !empty && score < 0 {
            continue;
        }
        scored.push((score, path));
    }
    scored.sort_by(|x, y| if x.0 != y.0 { y.0.cmp(&x.0) } else { g::utf8_collate(&x.1, &y.1).cmp(&0) });
    for (_, path) in scored {
        if out.len() >= PATH_SUGGEST_MAX as usize {
            break;
        }
        out.push(path);
    }
}

fn add_recent(app: *mut AppData, text: &[u8], is_path: bool) -> Vec<Vec<u8>> {
    let recent = nav_history_recent(app);
    let folders: Vec<&[u8]> = recent.folders.iter().map(|f| f.to_bytes()).collect();
    let mut out = Vec::new();
    if is_path {
        add_recent_below(&folders, text, &mut out);
    } else {
        add_recent_matching(&folders, text, &mut out);
    }
    out
}

/// Folder suggestions under `entry` (a GtkEntry); `app` the application,
/// alive as long as it
pub fn folder_suggest_attach(entry: &gtk4::Widget, app: *mut AppData) {
    path_suggest_attach_to(entry, PATH_SUGGEST_FOLDERS);
    path_suggest_set_extra_fn(entry, Rc::new(move |text, is_path| add_recent(app, text, is_path)));
}

/// The suggestions of entry are on screen
pub fn folder_suggest_is_open(entry: &gtk4::Widget) -> bool {
    path_suggest_open(entry)
}

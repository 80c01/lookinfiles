//! The rows of the Changes view of the Git tab (git/git_changes_rows.rs):
//! a group row (its title, how many files, folded or unfolded by a click)
//! or a file row (status letter, file name, its folder or old name, lines
//! added and removed), and the view's stylesheet. git_changes binds them.

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::git::git_worktree::ChangeGroup;
use crate::git::git_worktree::{git_change_group_title, GitChange};
use crate::glib::{printf, Arg};
use crate::theme::theme::theme_add_css_str;
use gtk4::prelude::*;
use gtk4::{gdk, gio, pango};
use std::cell::Cell;

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

/// The stylesheet of the view (once)
pub fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(c"#git-changes label.git-status { font-weight: bold; font-family: @font_code; }#git-changes label.git-st-modified { color: @git_modified; }#git-changes label.git-st-added { color: @git_added; }#git-changes label.git-st-deleted { color: @git_deleted; }#git-changes label.git-st-renamed { color: @git_renamed; }#git-changes label.git-st-conflict { color: @git_conflict; }#git-changes label.git-dir { color: @fg_subtle; }#git-changes label.git-group { color: @fg_strong; font-weight: 600; }#git-changes label.git-added { color: @git_added; font-feature-settings: \"tnum\"; }#git-changes label.git-removed { color: @git_deleted; font-feature-settings: \"tnum\"; }#git-changes > row { padding: 1px 10px 1px 4px; }#git-changes { background-color: @bg_view; color: @fg; }#git-changes > row:hover { background-color: @bg_hover; }#git-changes > row:selected { background-color: @bg_selected; color: @fg_bright; }#git-changes > row:selected:backdrop { background-color: @bg_selected_inactive; }#git-changes > row:selected label { color: @fg_bright; }");
}

/// Fold or unfold the group of row (Some(unfold); None: the other way)
pub fn fold(row: &gtk4::TreeListRow, unfold: Option<bool>) {
    if !row.is_expandable() {
        return;
    }
    row.set_expanded(unfold.unwrap_or(!row.is_expanded()));
}

fn row_label(bx: &gtk4::Box, css_class: Option<&str>) -> gtk4::Label {
    let label = gtk4::Label::new(None);
    label.set_xalign(0.0);
    if let Some(css_class) = css_class {
        label.add_css_class(css_class);
    }
    bx.append(&label);
    label
}

/// The widgets of the row of li; a right click on it calls on_menu
pub fn row_setup(li: &gtk4::ListItem, on_menu: impl Fn(&gtk4::GestureClick, &gtk4::ListItem, f64, f64) + 'static) {
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    bx.set_hexpand(true); // the whole row takes the click, even a group's (no folder label)
    let click = gtk4::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    // Before the row's own click, which would only select the group
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let li_weak = li.downgrade();
    // A click on a group row folds or unfolds it (the press is the row's: a
    // double click does not fold it back)
    click.connect_pressed(move |gesture, n_press, _, _| {
        let row = li_weak.upgrade().and_then(|li| li.item()).and_downcast::<gtk4::TreeListRow>();
        let Some(row) = row.filter(|r| r.is_expandable()) else { return }; // a file: the list selects it
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if n_press == 1 {
            fold(&row, None);
        }
    });
    bx.add_controller(click);
    let menu = gtk4::GestureClick::new();
    menu.set_button(gdk::BUTTON_SECONDARY);
    let li_weak = li.downgrade();
    menu.connect_pressed(move |gesture, _, x, y| {
        if let Some(li) = li_weak.upgrade() {
            on_menu(gesture, &li, x, y);
        }
    });
    bx.add_controller(menu);
    let status = row_label(&bx, Some("git-status"));
    status.set_width_chars(1);
    let name = row_label(&bx, None);
    name.set_ellipsize(pango::EllipsizeMode::End);
    let dir = row_label(&bx, Some("git-dir"));
    dir.set_ellipsize(pango::EllipsizeMode::Start);
    dir.set_hexpand(true);
    row_label(&bx, Some("git-added"));
    row_label(&bx, Some("git-removed"));
    let expander = gtk4::TreeExpander::new();
    expander.set_hexpand(true);
    expander.set_indent_for_icon(true);
    expander.set_child(Some(&bx));
    li.set_child(Some(&expander));
}

const STATUS_CLASSES: [&str; 5] =
    ["git-st-modified", "git-st-added", "git-st-deleted", "git-st-renamed", "git-st-conflict"];

fn status_class(status: u8) -> &'static str {
    match status {
        b'A' | b'U' => "git-st-added",
        b'D' => "git-st-deleted",
        b'R' => "git-st-renamed",
        b'!' => "git-st-conflict",
        _ => "git-st-modified",
    }
}

/// The child labels of a row: status, name, folder, added, removed
pub fn row_labels(expander: &gtk4::TreeExpander) -> Option<[gtk4::Label; 5]> {
    let status = expander.child()?.first_child()?;
    let name = status.next_sibling()?;
    let dir = name.next_sibling()?;
    let added = dir.next_sibling()?;
    let removed = added.next_sibling()?;
    Some([
        status.downcast().ok()?,
        name.downcast().ok()?,
        dir.downcast().ok()?,
        added.downcast().ok()?,
        removed.downcast().ok()?,
    ])
}

/// The status label loses the colour of the file shown before
pub fn clear_status(labels: &[gtk4::Label; 5]) {
    for class in STATUS_CLASSES {
        labels[0].remove_css_class(class);
    }
}

/// The title of a group row and how many files it holds
pub fn show_group_title(name: &gtk4::Label, group: ChangeGroup, files: &gio::ListStore) {
    let title = git_change_group_title(group).to_string_lossy();
    name.set_text(&format!("{} ({})", title, files.n_items()));
}

/// A group row: its title alone (shown by show_group_title())
pub fn show_group_row(labels: &[gtk4::Label; 5]) {
    let [status, name, dir, added, removed] = labels;
    for w in [status, added, removed, dir] {
        w.set_visible(false);
    }
    // A group: its title and how many files, folded or unfolded
    name.add_css_class("git-group");
    name.set_tooltip_text(Some(&tr_text("Click or Enter: fold or unfold")));
}

/// A file row: the status letter, name, folder and lines of ch
pub fn show_file_row(labels: &[gtk4::Label; 5], ch: &GitChange) {
    let [status, name, dir, added, removed] = labels;
    for w in [status, added, removed, dir] {
        w.set_visible(true);
    }
    name.remove_css_class("git-group");
    let path = ch.path.to_bytes();
    name.set_tooltip_text(Some(&lossy(path)));
    status.set_text(&char::from(ch.status).to_string());
    status.add_css_class(status_class(ch.status));
    name.set_text(&lossy(crate::glib::basename(path)));
    let folder = crate::glib::dirname(path);
    let where_ = match &ch.old_path {
        // TRANSLATORS: after the name of a renamed file in the Changes view
        Some(old) => lossy(&printf(&tr("renamed from %s"), &[Arg::S(old.to_bytes())])),
        None if folder == b"." => String::new(),
        None => lossy(&folder),
    };
    dir.set_text(&where_);
    if ch.added < 0 {
        added.set_text(&tr_text("binary"));
        removed.set_visible(false);
        return;
    }
    added.set_text(&format!("+{}", ch.added));
    removed.set_text(&format!("−{}", ch.removed));
}

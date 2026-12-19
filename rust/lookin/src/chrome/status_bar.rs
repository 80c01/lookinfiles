//! Panel status bars (chrome/status_bar.rs): the explorer bar (Git
//! branch, app_notice() messages, shown in the top bar while the explorer
//! is hidden, sort order) and the preview bar (name, size, modification
//! date, type and encoding of the previewed entry). Editor tabs have their
//! own bar (editor_modes).

use crate::core::app_events::{app_emit, app_notice_get, notice, APP_EVENT_STATUS_CHANGED};
use crate::core::app_events::{APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_QUIT};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::app_types::{SIDEBAR_VIEW_FILES, SORT_COUNT};
use crate::core::file_types::{file_extension, file_kind_from_name, file_kind_label};
use crate::core::remote_path::remote_path_display;
use crate::core::vfs::{vfs_is_remote, vfs_peek, VfsEntry};
use crate::explorer::file_list_nav::{cycle_sort_mode, reload_directory, undo_last_file_move};
use crate::explorer::tree_nav::tree_nav_selected_row;
use crate::gettext::{ctr, ntr, tr, tr_static_cstr};
use crate::git::git_remote::{git_remote_checkout, git_remote_list_branches};
use crate::git::git_state::{
    git_state_ahead, git_state_behind, git_state_branch, git_state_has_changes, git_state_has_upstream,
    git_state_root, GitState,
};
use crate::git::git_utils::{find_git_root, git_checkout_branch, git_list_branches, git_read_branch, GitBranchInfo};
use crate::glib::{printf_s, printf_strs, printf_u};
use crate::preview::dir_summary::dir_summary_format_age;
use crate::preview::preview_location::preview_location_current;
use crate::preview::preview_state::{
    preview_state_content_type, preview_state_encoding, preview_state_kind, preview_state_name, preview_state_path,
};
use gtk4 as gtk;
use gtk4::gio;
use gtk4::glib::{self, translate::from_glib_borrow};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

/// The widgets of the explorer bar, the top-bar notice and the preview
/// bar (None until their create_*() call)
#[derive(Clone, Default)]
struct Bars {
    branch: Option<gtk::Label>,         // explorer bar: Git branch of base_dir
    notice_label: Option<gtk::Label>,   // explorer bar: app_notice() message
    undo_btn: Option<gtk::Button>,      // explorer bar: Undo after the message
    sort: Option<gtk::Label>,           // explorer bar: sort order of the files view
    topbar_notice: Option<gtk::Box>,    // top bar: the message while the explorer is hidden
    topbar_notice_label: Option<gtk::Label>,
    topbar_undo_btn: Option<gtk::Button>,
    preview_bar: Option<gtk::Box>, // shown under the preview page
    selection: Option<gtk::Label>, // preview bar: previewed entry name
    size: Option<gtk::Label>,      // preview bar: file size
    mtime: Option<gtk::Label>,     // preview bar: modification age, full date in the tooltip
    type_: Option<gtk::Label>,     // preview bar: file type / language
    encoding: Option<gtk::Label>,  // preview bar: text encoding, hidden if not text
    location: Option<gtk::Label>,  // preview bar: path of the value at the cursor (JSON)
}

type BarsCell = RefCell<Bars>;

/// The bars of the application, None before the first create_*()
fn bars_cell(app: *mut AppData) -> Option<&'static BarsCell> {
    // SAFETY: app is NULL or the application; status_bars is NULL or the
    // box made by bars_edit(), freed only by status_bar_free()
    unsafe { app.as_ref().and_then(|a| (a.status_bars as *const BarsCell).as_ref()) }
}

/// A copy of the bars' widgets (no borrow held while they are changed)
fn bars_of(app: *mut AppData) -> Option<Bars> {
    bars_cell(app).map(|c| c.borrow().clone())
}

/// Change the bars, made on first use
fn bars_edit(app: *mut AppData, f: impl FnOnce(&mut Bars)) {
    if bars_cell(app).is_none() {
        let cell: Box<BarsCell> = Box::default();
        // SAFETY: the application; the box is kept there until status_bar_free()
        unsafe { (*app).status_bars = Box::into_raw(cell).cast::<c_void>() };
    }
    if let Some(c) = bars_cell(app) {
        f(&mut c.borrow_mut());
    }
}

/// Forget the bars' widgets (at exit); `app` is the application
pub fn status_bar_free(app: *mut AppData) {
    // SAFETY: the application; status_bars is NULL or the box of bars_edit()
    unsafe {
        let p = (*app).status_bars as *mut BarsCell;
        (*app).status_bars = null_mut();
        if !p.is_null() {
            drop(Box::from_raw(p));
        }
    }
}

/// How long an app_notice() message stays
const NOTICE_SECONDS: u32 = 8;

thread_local! {
    static NOTICE_TIMEOUT: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    static NOTICE_SHOWN_SERIAL: std::cell::Cell<c_uint> = const { std::cell::Cell::new(0) };
    static GIT_BRANCHES_POPOVER: RefCell<Option<gtk::Popover>> = const { RefCell::new(None) };
}

fn s(text: &'static CStr) -> &'static str {
    text.to_str().unwrap_or_default()
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The bytes of a borrowed C string (None for NULL)
fn bytes_of(p: *const c_char) -> Option<Vec<u8>> {
    // SAFETY: the callers pass NULL or a C string alive for the call
    unsafe { crate::glib::cstr(p) }.map(<[u8]>::to_vec)
}

fn base_dir(app: *mut AppData) -> Option<Vec<u8>> {
    // SAFETY: the application
    bytes_of(unsafe { (*app).base_dir })
}

fn emit(app: *mut AppData, event: c_int) {
    // SAFETY: NULL or the application
    unsafe { app_emit(app, event) };
}

fn set_notice(label: Option<&gtk::Label>, undo: Option<&gtk::Button>, text: Option<&str>, with_undo: bool) {
    let Some(label) = label else { return };
    label.set_text(text.unwrap_or(""));
    label.set_visible(text.is_some());
    if let Some(undo) = undo {
        undo.set_visible(text.is_some() && with_undo);
    }
}

/// The app_notice() message and its Undo button, in the explorer bar or,
/// while the explorer is hidden, in the top bar; a new message restarts the
/// timeout
fn update_notice(app: *mut AppData, b: &Bars) {
    let mut undo = 0;
    let mut serial: c_uint = 0;
    // SAFETY: the application; the message is copied at once
    let message = unsafe { bytes_of(app_notice_get(app, &mut undo, &mut serial)) }.map(|m| lossy(&m));
    let shown = message.is_some();
    // SAFETY: the application; left_vbox NULL or a widget
    let left = unsafe { (*app).left_vbox };
    let in_explorer = left.is_null() || {
        // SAFETY: a live widget (borrowed)
        unsafe { from_glib_borrow::<_, gtk::Widget>(left) }.is_visible()
    };
    let m = message.as_deref();
    set_notice(b.notice_label.as_ref(), b.undo_btn.as_ref(), if in_explorer { m } else { None }, undo != 0);
    set_notice(b.topbar_notice_label.as_ref(), b.topbar_undo_btn.as_ref(), if in_explorer { None } else { m }, undo != 0);
    if let Some(t) = &b.topbar_notice {
        t.set_visible(shown && !in_explorer);
    }
    if NOTICE_SHOWN_SERIAL.get() != serial {
        NOTICE_SHOWN_SERIAL.set(serial);
        if let Some(id) = NOTICE_TIMEOUT.take() {
            id.remove();
        }
        if shown {
            let id = glib::timeout_add_seconds_local_once(NOTICE_SECONDS, move || {
                // Fired: the source is gone
                drop(NOTICE_TIMEOUT.take());
                notice(app, None, false);
            });
            NOTICE_TIMEOUT.replace(Some(id));
        }
    }
}

fn undo_button_new(app: *mut AppData) -> gtk::Button {
    let undo = gtk::Button::with_mnemonic(s(tr_static_cstr("_Undo")));
    undo.set_has_frame(false);
    undo.set_focusable(false);
    undo.set_tooltip_text(Some(s(tr_static_cstr("Undo the Last Trash or Rename (u)"))));
    undo.set_visible(false);
    // SAFETY: the application, alive as long as its bars
    undo.connect_clicked(move |_| unsafe { undo_last_file_move(app) });
    undo
}

/// The checkout's end, on the main thread
fn on_branch_switched(app: *mut AppData, dir: &[u8], branch: &[u8], result: Result<(), Vec<u8>>) {
    match result {
        Ok(()) => {
            notice(app, Some(&printf_s(&tr("Switched to branch “%s”"), branch)), false);
            // The explorer may have moved elsewhere meanwhile: only reload the
            // listing that showed the repository
            if base_dir(app).as_deref() == Some(dir) {
                let d = crate::glib::cstring(dir);
                // SAFETY: the application, a C string
                unsafe { reload_directory(app, d.as_ptr()) };
            }
            emit(app, APP_EVENT_GIT_STATUS_CHANGED);
            emit(app, APP_EVENT_STATUS_CHANGED);
        }
        Err(err) => {
            let msg = printf_strs(&tr("Could not switch to branch “%s”: %s"), &[branch, &err]);
            notice(app, Some(&msg), false);
        }
    }
}

/// A branch checkout, run in a worker thread (libgit2 rewrites the work tree)
fn start_branch_switch(app: *mut AppData, dir: Vec<u8>, branch: Vec<u8>) {
    glib::spawn_future_local(async move {
        let (d, b) = (dir.clone(), branch.clone());
        let result = gio::spawn_blocking(move || {
            if vfs_is_remote(&d) {
                git_remote_checkout(&d, &b)
            } else {
                git_checkout_branch(&d, &b)
            }
        })
        .await
        .unwrap_or_else(|_| Err(b"unknown error".to_vec()));
        on_branch_switched(app, &dir, &branch, result);
    });
}

fn dim_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("dim-label");
    label
}

fn branch_button(app: *mut AppData, popover: &gtk::Popover, info: &GitBranchInfo) -> gtk::Button {
    let btn = gtk::Button::new();
    btn.set_has_frame(false);
    btn.add_css_class("flat");

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let mark = gtk::Label::new(Some("●"));
    mark.set_opacity(if info.is_head { 1.0 } else { 0.0 });
    row.append(&mark);

    let icon_label = gtk::Label::new(Some("⎇"));
    if info.is_remote {
        icon_label.add_css_class("dim-label");
    }
    row.append(&icon_label);

    let name = info.name.to_bytes().to_vec();
    let name_label = gtk::Label::new(Some(&lossy(&name)));
    name_label.set_xalign(0.0);
    name_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    name_label.set_hexpand(true);
    if info.is_remote {
        name_label.add_css_class("dim-label");
    }
    row.append(&name_label);

    if info.is_head {
        btn.add_css_class("menu-item-current");
        row.append(&dim_label(s(tr_static_cstr("(current)"))));
        btn.set_tooltip_text(Some(s(tr_static_cstr("Currently checked out branch"))));
    } else if info.is_remote {
        btn.set_tooltip_text(Some(&lossy(&printf_s(&tr("Switch to remote tracking branch %s"), &name))));
    } else {
        btn.set_tooltip_text(Some(&lossy(&printf_s(&tr("Switch to branch %s"), &name))));
    }
    btn.set_child(Some(&row));

    let is_head = info.is_head;
    btn.connect_clicked(glib::clone!(#[weak] popover, move |_| {
        popover.popdown();
        if is_head || app.is_null() {
            return;
        }
        if let Some(dir) = base_dir(app) {
            start_branch_switch(app, dir, name.clone());
        }
    }));
    btn
}

/// The branches popover, over the branch of the status bar
fn popup_branches(app: *mut AppData, branches: Vec<GitBranchInfo>) {
    let Some(anchor) = bars_of(app).and_then(|b| b.branch) else { return };
    let popover = gtk::Popover::new();
    GIT_BRANCHES_POPOVER.replace(Some(popover.clone()));
    popover.set_parent(&anchor);
    popover.set_has_arrow(false);
    popover.set_position(gtk::PositionType::Top);
    popover.set_halign(gtk::Align::Start);
    popover.set_size_request(260, -1);

    let key_ctrl = gtk::EventControllerKey::new();
    key_ctrl.connect_key_pressed(glib::clone!(#[weak] popover, #[upgrade_or] glib::Propagation::Proceed,
                                              move |_, keyval, _, state| {
        let mods = state & (gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::ALT_MASK
                            | gtk::gdk::ModifierType::SHIFT_MASK);
        if mods.contains(gtk::gdk::ModifierType::CONTROL_MASK)
           && (keyval == gtk::gdk::Key::q || keyval == gtk::gdk::Key::Q)
        {
            popover.popdown();
            if !app.is_null() {
                emit(app, APP_EVENT_QUIT);
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    }));
    popover.add_controller(key_ctrl);

    let bx = gtk::Box::new(gtk::Orientation::Vertical, 2);
    bx.set_margin_start(4);
    bx.set_margin_end(4);
    bx.set_margin_top(4);
    bx.set_margin_bottom(4);

    let title = dim_label(s(tr_static_cstr("Git Branches")));
    title.set_margin_start(6);
    title.set_margin_top(2);
    title.set_margin_bottom(4);
    title.set_xalign(0.0);
    bx.append(&title);

    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_max_content_height(280);
    scroll.set_propagate_natural_height(true);
    scroll.set_propagate_natural_width(true);

    let list_box = gtk::Box::new(gtk::Orientation::Vertical, 1);
    let mut has_remote_sep = false;
    for info in &branches {
        if info.is_remote && !has_remote_sep {
            has_remote_sep = true;
            let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
            sep.set_margin_top(4);
            sep.set_margin_bottom(4);
            list_box.append(&sep);

            let rem_title = dim_label(s(tr_static_cstr("Remote Branches")));
            rem_title.set_margin_start(6);
            rem_title.set_margin_bottom(2);
            rem_title.set_xalign(0.0);
            list_box.append(&rem_title);
        }
        list_box.append(&branch_button(app, &popover, info));
    }
    drop(branches);

    scroll.set_child(Some(&list_box));
    bx.append(&scroll);
    popover.set_child(Some(&bx));
    popover.connect_closed(|popover| {
        GIT_BRANCHES_POPOVER.replace(None);
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

fn show_git_branches_popover(app: *mut AppData) {
    let Some(dir) = (!app.is_null()).then(|| base_dir(app)).flatten() else { return };
    if bars_of(app).and_then(|b| b.branch).is_none() {
        return;
    }
    let shown = GIT_BRANCHES_POPOVER.with_borrow(Clone::clone);
    if let Some(shown) = shown {
        shown.popdown();
        return;
    }
    if vfs_is_remote(&dir) {
        // A remote machine's branches, listed there (git for-each-ref) off
        // the interface thread
        glib::spawn_future_local(async move {
            let d = dir.clone();
            let branches = gio::spawn_blocking(move || git_remote_list_branches(&d, None)).await.ok().flatten();
            // Still the folder shown, and no popover opened meanwhile
            let Some(branches) = branches else { return };
            if GIT_BRANCHES_POPOVER.with_borrow(Option::is_some) || base_dir(app).as_deref() != Some(&dir[..]) {
                return;
            }
            popup_branches(app, branches);
        });
        return;
    }
    if let Some(branches) = git_list_branches(&dir) {
        popup_branches(app, branches);
    }
}

fn status_item_new() -> gtk::Label {
    let label = gtk::Label::new(Some(""));
    label.add_css_class("status-item");
    label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    label.set_single_line_mode(true);
    label.set_visible(false);
    label
}

fn add_click(widget: &impl IsA<gtk::Widget>, handler: impl Fn() + 'static) {
    let click = gtk::GestureClick::new();
    click.connect_pressed(move |_, _, _, _| handler());
    widget.add_controller(click);
}

/// Bar at the bottom of the explorer panel: Git branch of the current
/// directory (files view) and the app_notice() message with its Undo
/// (`app` the application, alive as long as the bar)
pub fn create_explorer_bar(app: *mut AppData) -> gtk::Widget {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    bar.add_css_class("panel-statusbar");

    let status_branch = status_item_new();
    status_branch.add_css_class("status-branch");
    status_branch.set_tooltip_text(Some(s(tr_static_cstr("Git Branch of the Current Directory — Click to View Branches"))));
    status_branch.set_cursor_from_name(Some("pointer"));
    add_click(&status_branch, move || show_git_branches_popover(app));
    bar.append(&status_branch);

    let status_notice = status_item_new();
    status_notice.set_hexpand(true);
    status_notice.set_halign(gtk::Align::Start);
    bar.append(&status_notice);

    let status_undo = undo_button_new(app);
    status_undo.add_css_class("status-item");
    bar.append(&status_undo);

    // Sort order of the files view; the other views are ordered by hand
    let status_sort = status_item_new();
    status_sort.add_css_class("status-dim");
    status_sort.set_cursor_from_name(Some("pointer"));
    // SAFETY: the application, alive as long as the bar
    add_click(&status_sort, move || unsafe { cycle_sort_mode(app) });
    bar.append(&status_sort);

    bars_edit(app, |b| {
        b.branch = Some(status_branch);
        b.notice_label = Some(status_notice);
        b.undo_btn = Some(status_undo);
        b.sort = Some(status_sort);
    });
    bar.upcast()
}

/// Where the app_notice() message goes in the top bar while the explorer
/// panel is hidden (`app` the application, alive as long as the box)
pub fn create_topbar_notice(app: *mut AppData) -> gtk::Widget {
    let bx = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    bx.set_valign(gtk::Align::Center);
    bx.set_visible(false);

    let label = gtk::Label::new(Some(""));
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_single_line_mode(true);
    label.add_css_class("topbar-notice");
    bx.append(&label);

    let undo = undo_button_new(app);
    undo.add_css_class("status-pill");
    bx.append(&undo);

    let b2 = bx.clone();
    bars_edit(app, |b| {
        b.topbar_notice = Some(b2);
        b.topbar_notice_label = Some(label);
        b.topbar_undo_btn = Some(undo);
    });
    bx.upcast()
}

/// Preview bar: name of the previewed entry on the left; size,
/// modification date, type and encoding on the right (`app` the application)
pub fn create_preview_bar(app: *mut AppData) -> gtk::Widget {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    bar.add_css_class("panel-statusbar");

    let status_selection = status_item_new();
    status_selection.add_css_class("status-dim");
    bar.append(&status_selection);

    let status_location = status_item_new();
    status_location.set_tooltip_text(Some(s(tr_static_cstr("Path of the value at the cursor (y copies it)"))));
    bar.append(&status_location);

    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    bar.append(&spacer);

    let status_size = status_item_new();
    bar.append(&status_size);
    let status_mtime = status_item_new();
    bar.append(&status_mtime);
    let status_type = status_item_new();
    bar.append(&status_type);
    let status_encoding = status_item_new();
    bar.append(&status_encoding);

    let b2 = bar.clone();
    bars_edit(app, |b| {
        b.preview_bar = Some(b2);
        b.selection = Some(status_selection);
        b.size = Some(status_size);
        b.mtime = Some(status_mtime);
        b.type_ = Some(status_type);
        b.encoding = Some(status_encoding);
        b.location = Some(status_location);
    });
    bar.upcast()
}

fn show_location(app: *mut AppData, b: &Bars) {
    let Some(location) = &b.location else { return };
    // SAFETY: the application; the path is copied at once
    let path = unsafe { bytes_of(preview_location_current(app)) };
    location.set_text(&path.as_deref().map(lossy).unwrap_or_default());
    location.set_visible(path.is_some());
}

/// Preview bar: the path of the value at the preview cursor
/// (APP_EVENT_PREVIEW_LOCATION); the event handler's C signature, `app`
/// the application
pub extern "C" fn status_bar_show_location(app: *mut AppData) {
    if let Some(b) = bars_of(app) {
        show_location(app, &b);
    }
}

/// Human-readable type / language of an explorer entry, like VS Code's
/// language mode
fn status_type_label(name: &[u8], type_: &[u8], kind: c_int, content_type: Option<&str>) -> String {
    let fixed = match type_ {
        b"dir" => Some(tr_static_cstr("Folder")),
        b"bookmark" => Some(tr_static_cstr("Bookmark")),
        b"bm_folder" => Some(tr_static_cstr("Bookmark Folder")),
        b"notebook" => Some(tr_static_cstr("Notebook")),
        b"remote" => Some(tr_static_cstr("Remote Machine")),
        b"local_machine" => Some(tr_static_cstr("Local Machine")),
        b"machine_disks" | b"remote_disks" => Some(tr_static_cstr("Disks")),
        b"containers" => Some(tr_static_cstr("Containers")),
        b"container" => Some(tr_static_cstr("Container")),
        b"machine_wsl" => Some(c"WSL"),
        b"wsl_distro" => Some(tr_static_cstr("WSL Distribution")),
        b"disk" | b"remote_disk" => Some(tr_static_cstr("Disk")),
        b"remote_folder" => Some(tr_static_cstr("Remote Folder")),
        b"trash" => Some(tr_static_cstr("Trash")),
        b"trash_note" => Some(tr_static_cstr("Trashed Note")),
        b"note" | b"buffer" => Some(tr_static_cstr("Note")),
        _ => None,
    };
    if let Some(label) = fixed {
        return s(label).to_owned();
    }
    if let Some(label) = file_kind_label(kind) {
        return ctr("file kind", label.to_str().unwrap_or_default()).to_string_lossy().into_owned();
    }
    // The content type of the previewed text also finds scripts without extension (#!)
    #[cfg(have_gsv)]
    {
        let lm = sourceview5::LanguageManager::default();
        if let Some(lang) = lm.guess_language(Some(crate::glib::path_from_bytes(name)), content_type) {
            return lang.name().to_string();
        }
    }
    #[cfg(not(have_gsv))]
    let _ = content_type;
    let ext = file_extension(name);
    if !ext.is_empty() {
        return lossy(&ext.to_ascii_uppercase());
    }
    s(tr_static_cstr("Plain Text")).to_owned()
}

fn sort_label(mode: c_int) -> &'static str {
    match mode {
        1 => s(tr_static_cstr("⇅ Date")),
        2 => s(tr_static_cstr("⇅ Size")),
        3 => s(tr_static_cstr("⇅ Ext")),
        _ => s(tr_static_cstr("⇅ Name")),
    }
}

fn sort_tip(mode: c_int) -> &'static CStr {
    match mode {
        1 => tr_static_cstr("Sorted by Date (Newest First)"),
        2 => tr_static_cstr("Sorted by Size (Largest First)"),
        3 => tr_static_cstr("Sorted by Extension"),
        _ => tr_static_cstr("Sorted by Name"),
    }
}

/// The branch of the explorer bar (files view only, like the Git tab)
fn update_branch(app: *mut AppData, label: &gtk::Label, files_view: bool) {
    let dir = base_dir(app);
    let remote = files_view && dir.as_deref().is_some_and(vfs_is_remote);
    // SAFETY: the application
    let git = unsafe { (*app).git_state } as *const GitState;
    // A remote machine's branch comes with its scan (git ran there)
    let branch: Option<Vec<u8>> = if !files_view {
        None
    } else if remote {
        // SAFETY: NULL or the application's Git state
        unsafe { bytes_of(git_state_branch(git)) }
    } else {
        git_read_branch(dir.as_deref().unwrap_or_default())
    };
    if let Some(branch) = &branch {
        // SAFETY: NULL or the application's Git state (below too)
        let scanned_root = unsafe { bytes_of(git_state_root(git)) };
        let in_scanned_repo = remote || {
            let root = find_git_root(dir.as_deref().unwrap_or_default());
            root.is_some() && root == scanned_root
        };
        // SAFETY: as above
        let (has_changes, has_upstream, ahead, behind) = unsafe {
            (git_state_has_changes(git) != 0, git_state_has_upstream(git) != 0, git_state_ahead(git), git_state_behind(git))
        };
        let changes = in_scanned_repo && has_changes;
        let upstream = in_scanned_repo && has_upstream;
        let mut text = printf_s(c"⎇ %s", branch);
        if changes {
            text.extend_from_slice(b" *");
        }
        if upstream {
            if ahead > 0 {
                text.extend(printf_u(c" ↑%u", &[ahead]));
            }
            if behind > 0 {
                text.extend(printf_u(c" ↓%u", &[behind]));
            }
        }
        label.set_text(&lossy(&text));

        let mut tip = printf_s(&tr("Git Branch: %s"), branch);
        if changes {
            tip.extend_from_slice(tr(" (uncommitted modifications)").as_bytes());
        }
        if upstream {
            if ahead > 0 && behind > 0 {
                let ahead_s = printf_u(&ntr("%u commit ahead", "%u commits ahead", ahead as u64), &[ahead]);
                let behind_s = printf_u(&ntr("%u commit behind upstream", "%u commits behind upstream", behind as u64),
                                        &[behind]);
                tip.push(b'\n');
                // TRANSLATORS: "2 commits ahead, 1 commit behind upstream"
                tip.extend(printf_strs(&tr("%s, %s"), &[&ahead_s, &behind_s]));
            } else if ahead > 0 {
                tip.push(b'\n');
                tip.extend(printf_u(&ntr("%u commit ahead of upstream", "%u commits ahead of upstream", ahead as u64),
                                    &[ahead]));
            } else if behind > 0 {
                tip.push(b'\n');
                tip.extend(printf_u(&ntr("%u commit behind upstream", "%u commits behind upstream", behind as u64),
                                    &[behind]));
            } else {
                tip.push(b'\n');
                tip.extend_from_slice(tr("Up to date with upstream").as_bytes());
            }
        }
        tip.push(b'\n');
        tip.extend_from_slice(tr("Click to view branches").as_bytes());
        label.set_tooltip_text(Some(&lossy(&tip)));
    }
    label.set_visible(branch.is_some());
}

/// Size and modification time of a file on disk (following links), None
/// if it cannot be read
fn stat(path: &[u8]) -> Option<(i64, i64)> {
    let m = std::fs::metadata(crate::glib::path_from_bytes(path)).ok()?;
    let mtime = m.modified().ok().map_or(0, |t| match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    });
    Some((m.len() as i64, mtime))
}

/// Refresh the explorer and preview bars (APP_EVENT_STATUS_CHANGED); the
/// event handler's C signature, `app` NULL or the application
pub extern "C" fn update_status_bar(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let Some(b) = bars_of(app) else { return };
    let Some(selection) = &b.selection else { return };

    // The branch only makes sense for the files view (like the Git tab)
    // SAFETY: the application (read below too)
    let (sidebar_view, sort_mode) = unsafe { ((*app).sidebar_view, (*app).sort_mode) };
    let files_view = sidebar_view == SIDEBAR_VIEW_FILES;
    if let Some(branch) = &b.branch {
        update_branch(app, branch, files_view);
    }

    if let Some(sort) = &b.sort {
        let mode = sort_mode.clamp(0, SORT_COUNT - 1);
        sort.set_text(sort_label(mode));
        sort.set_tooltip_text(Some(&lossy(&printf_s(&tr("%s — Click to Change (o)"), sort_tip(mode).to_bytes()))));
        sort.set_visible(files_view);
    }

    let mut entry: Option<(Vec<u8>, Vec<u8>, Vec<u8>)> =
        tree_nav_selected_row(app).map(|row| (row.name_bytes(), row.type_name().into_bytes(), row.path_bytes()));
    // A file shown by the save of its editor tab, not selected in the
    // explorer: the bar is the file's
    // SAFETY: the application (the preview state's strings are copied at once)
    let shown = unsafe { bytes_of(preview_state_path(app)) };
    if let Some(shown) = &shown {
        if entry.as_ref().map(|e| &e.2) != Some(shown) {
            // SAFETY: the application's editor list holds EditorTabs, their
            // path and name NULL or C strings
            unsafe {
                let mut l = (*app).editors;
                while !l.is_null() {
                    let t = (*l).data as *mut EditorTab;
                    l = (*l).next;
                    if t.is_null() || bytes_of((*t).path).as_ref() != Some(shown) {
                        continue;
                    }
                    let name = bytes_of(preview_state_name(app)).or_else(|| bytes_of((*t).name)).unwrap_or_default();
                    entry = Some((name, b"file".to_vec(), shown.clone()));
                    break;
                }
            }
        }
    }

    let mut has_sel = false;
    let mut has_size = false;
    let mut has_mtime = false;
    let mut has_encoding = false;
    if let Some((name, type_, full)) = entry.filter(|e| e.1 != b"-") {
        has_sel = true;
        selection.set_text(&lossy(&name));
        let c_full = crate::glib::cstring(&full);
        // SAFETY: the application, a C string; the result is ours
        let tip = unsafe { crate::glib::take(remote_path_display(app, c_full.as_ptr())) }; // machine:path, not the mount
        selection.set_tooltip_text(tip.as_deref().map(lossy).as_deref());

        // The previewed file's kind comes from its content; others from their name
        let previewed = shown.as_ref() == Some(&full);
        // SAFETY: the application; strings copied at once
        let (kind, content_type, encoding) = unsafe {
            if previewed {
                (preview_state_kind(app), bytes_of(preview_state_content_type(app)), bytes_of(preview_state_encoding(app)))
            } else {
                (file_kind_from_name(&name), None, None)
            }
        };
        let content_type = content_type.map(|c| lossy(&c));
        if let Some(type_label) = &b.type_ {
            type_label.set_text(&status_type_label(&name, &type_, kind, content_type.as_deref()));
        }
        // Encoding of a previewed text file, as detected
        has_encoding = encoding.is_some();
        if let (Some(label), Some(enc)) = (&b.encoding, &encoding) {
            label.set_text(&lossy(enc));
        }

        // Virtual entries have no date or size of their own; folders have a date only
        let is_dir = type_ == b"dir";
        let on_disk = !matches!(&type_[..], b"bookmark" | b"bm_folder" | b"notebook" | b"trash" | b"remote_folder");
        let mut known = None;
        if on_disk && vfs_is_remote(&full) {
            // as last listed: never a wait for the network
            let mut e = VfsEntry { name: null_mut(), is_dir: 0, is_link: 0, mtime: 0, size: 0 };
            // SAFETY: a C string, an entry written
            if unsafe { vfs_peek(c_full.as_ptr(), &mut e) } != 0 {
                known = Some((e.size, e.mtime));
            }
        } else if on_disk {
            known = stat(&full);
        }
        if let Some((fsize, mtime)) = known {
            if !is_dir {
                if let Some(size) = &b.size {
                    size.set_text(&lossy(&crate::glib::format_size(fsize as u64)));
                }
                has_size = true;
            }
            let dt = glib::DateTime::from_unix_local(mtime).ok();
            if let (true, Some(dt), Some(label)) = (mtime > 0, dt, &b.mtime) {
                let age = dir_summary_format_age(mtime, glib::real_time() / 1_000_000);
                label.set_text(&lossy(&age));
                let date = dt.format("%Y-%m-%d %H:%M:%S").map(|d| d.to_string()).unwrap_or_default();
                label.set_tooltip_text(Some(&lossy(&printf_s(&tr("Modified %s"), date.as_bytes()))));
                has_mtime = true;
            }
        }
    }
    selection.set_visible(has_sel);
    for (label, shown) in [(&b.type_, has_sel), (&b.size, has_size), (&b.mtime, has_mtime), (&b.encoding, has_encoding)] {
        if let Some(label) = label {
            label.set_visible(shown);
        }
    }
    show_location(app, &b);
    // Only under the preview page: editor, Git and Help tabs have their own bars
    // SAFETY: the application; notebook NULL or a notebook (borrowed)
    let nb = unsafe { (*app).notebook };
    if let (Some(bar), false) = (&b.preview_bar, nb.is_null()) {
        // SAFETY: as above
        let nb = unsafe { from_glib_borrow::<_, gtk::Notebook>(nb.cast()) };
        bar.set_visible(nb.current_page() == Some(0));
    }

    update_notice(app, &b);
}

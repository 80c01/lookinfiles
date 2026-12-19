//! Top bar (chrome/topbar.rs): folder history arrows, clickable path
//! breadcrumbs, the app_notice() message, the clock and the timers, the CPU
//! chart (System Monitor tab), the global mode pill, the layout history
//! arrows and the panel / Help pills (Help: user guide on click, cheat sheet
//! on right click). update_path_label() is the single source of truth for
//! the directory, sort and hidden state shown.

use crate::chrome::help::toggle_help_panel;
use crate::chrome::help_guide::{help_guide_close_shown, help_guide_is_open, help_guide_show};
use crate::chrome::sidebar::sidebar_header_update;
use crate::chrome::status_bar::create_topbar_notice;
use crate::clock::clock_pill::{clock_pill_new, clock_pill_set_display, clock_pill_set_expiry, clock_pill_set_timer};
use crate::core::app_events::{
    app_emit, app_layout_begin, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT, APP_EVENT_STATUS_CHANGED,
};
use crate::core::app_types::AppData;
use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM, SIDEBAR_VIEW_BOOKMARKS,
                             SIDEBAR_VIEW_FILES, SORT_COUNT};
use crate::core::remote_path::{remote_path_display, remote_path_display_name, remote_path_display_parent};
use crate::core::settings_store::Settings;
use crate::core::vfs::vfs_is_remote;
use crate::core::wsl_distros;
use crate::editor::editor::{editor_current_tab, editor_toggle_dedicated};
use crate::editor::editor_notebooks::editor_has_dockable_tabs;
use crate::editor::editor_swap::editor_swap_toggle;
use crate::explorer::file_list_nav::{go_back_directory, go_forward_directory, go_history_directory, reload_directory};
use crate::explorer::nav_history::{nav_history_can_go, nav_history_folders};
use crate::explorer::nav_keys::NAV_PREFIX_NONE;
use crate::explorer::remote_store::{machine_ref, remote_get_active_machine, remote_machine_mount_nth};
use crate::explorer::tree_nav::explorer_set_view;
use crate::gettext::{tr, tr_static_cstr};
use crate::git::git_tab::git_tab_update;
use crate::glib::{printf_s, printf_strs};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::search::search::search_mode_changed;
use crate::sysmon::sysmon_indicator::{sysmon_indicator_new, sysmon_indicator_sync};
#[cfg(have_vte)]
use crate::terminal::terminal::{term_spawn_pane, term_visible_panes, terminal_last_focused};
use crate::theme::icons::{glyph_label, icon_button, icon_button_content};
use crate::widgets::minimap::minimap_update_visibility;
use crate::workspace::layout_history::{layout_history_back, layout_history_can_go, layout_history_forward};
use gtk4 as gtk;
use gtk4::glib::{self, translate::from_glib_borrow};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
#[cfg(windows)]
use std::ffi::CString;
use std::ptr::null_mut;
use std::rc::Rc;

const HISTORY_MENU_MAX: usize = 15;
/// Rust data of the breadcrumbs box: the folder they show
pub const TOPBAR_BUILT_DIR: &str = "built-dir";
/// Rust data of a breadcrumb: its folder
pub const TOPBAR_TARGET_PATH: &str = "target-path";

/// The top bar's widgets (None until topbar_new())
#[derive(Clone, Default)]
struct Bar {
    path_label: Option<gtk::Label>,       // hidden text of the state (directory, sort, hidden, view)
    breadcrumb_box: Option<gtk::Box>,     // folders of base_dir
    history_back_btn: Option<gtk::Button>, // folder history arrows
    history_fwd_btn: Option<gtk::Button>,
    layout_back_btn: Option<gtk::Button>, // layout history arrows around the layouts button
    layout_fwd_btn: Option<gtk::Button>,
    mode_btn: Option<gtk::Button>, // global mode pill
    mode_state: c_int,             // the mode its content shows, + 1
    files_btn: Option<gtk::Button>, // panel pills
    preview_btn: Option<gtk::Button>,
    term_btn: Option<gtk::Button>,
    help_btn: Option<gtk::Button>,
    sysmon_btn: Option<gtk::Widget>, // CPU chart: the System Monitor tab
    clock: Option<gtk::Widget>,      // clock and timers (clock_pill.rs)
    split_btn: Option<gtk::Button>,  // action button of the preview notebook: dedicated editor panel
    swap_btn: Option<gtk::Button>,   // next to it: swap the preview and the editor panel
}

type BarCell = RefCell<Bar>;

fn bar_cell(app: *mut AppData) -> Option<&'static BarCell> {
    // SAFETY: app is NULL or the application; topbar is NULL or the box
    // made by bar_edit(), freed only by topbar_free()
    unsafe { app.as_ref().and_then(|a| (a.topbar as *const BarCell).as_ref()) }
}

/// A copy of the bar's widgets (no borrow held while they are changed)
fn bar_of(app: *mut AppData) -> Bar {
    bar_cell(app).map(|c| c.borrow().clone()).unwrap_or_default()
}

/// Change the bar, made on first use
fn bar_edit(app: *mut AppData, f: impl FnOnce(&mut Bar)) {
    if bar_cell(app).is_none() {
        let cell: Box<BarCell> = Box::default();
        // SAFETY: the application; the box is kept there until topbar_free()
        unsafe { (*app).topbar = Box::into_raw(cell).cast::<c_void>() };
    }
    if let Some(c) = bar_cell(app) {
        f(&mut c.borrow_mut());
    }
}

fn s(text: &'static CStr) -> &'static str {
    text.to_str().unwrap_or_default()
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

// --- The application's raw fields (AppData stays raw until step 6) ---

/// A widget of AppData, or None
fn widget_of(w: *mut gtk::ffi::GtkWidget) -> Option<gtk::Widget> {
    // SAFETY: NULL or a live widget of the application (maybe floating:
    // borrowed, then referenced)
    (!w.is_null()).then(|| (*unsafe { from_glib_borrow::<_, gtk::Widget>(w) }).clone())
}

fn app_ref<'a>(app: *mut AppData) -> &'a AppData {
    // SAFETY: the callers pass the application, alive while the bar is
    unsafe { &*app }
}

fn base_dir(app: *mut AppData) -> Option<Vec<u8>> {
    // SAFETY: base_dir is NULL or a C string of the application
    unsafe { crate::glib::cstr(app_ref(app).base_dir) }.map(<[u8]>::to_vec)
}

fn emit(app: *mut AppData, event: c_int) {
    // SAFETY: the application
    unsafe { app_emit(app, event) };
}

fn layout_begin(app: *mut AppData) {
    // SAFETY: the application
    unsafe { app_layout_begin(app) };
}

fn visible(w: *mut gtk::ffi::GtkWidget) -> bool {
    widget_of(w).is_some_and(|w| w.is_visible())
}

/// Visible, or NULL
fn visible_or_none(w: *mut gtk::ffi::GtkWidget) -> bool {
    widget_of(w).is_none_or(|w| w.is_visible())
}

fn set_visible(w: *mut gtk::ffi::GtkWidget, on: bool) {
    if let Some(w) = widget_of(w) {
        w.set_visible(on);
    }
}

fn grab(w: *mut gtk::ffi::GtkWidget) {
    if let Some(w) = widget_of(w) {
        w.grab_focus();
    }
}

fn editor_shown(app: *mut AppData) -> bool {
    let a = app_ref(app);
    a.editor_dedicated != 0 && visible(a.editor_box)
}

fn has_dockable_tabs(app: *mut AppData) -> bool {
    // SAFETY: the application
    unsafe { editor_has_dockable_tabs(app) != 0 }
}

/// remote_path_display() of path (machine:path, not the mount)
fn path_display(app: *mut AppData, path: &[u8]) -> Option<String> {
    let c = crate::glib::cstring(path);
    // SAFETY: the application, a C string; the result is ours
    unsafe { crate::glib::take(remote_path_display(app, c.as_ptr())) }.map(|p| lossy(&p))
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        w.add_css_class(class);
    } else {
        w.remove_css_class(class);
    }
}

fn margins(w: &impl IsA<gtk::Widget>, m: i32) {
    w.set_margin_start(m);
    w.set_margin_end(m);
    w.set_margin_top(m);
    w.set_margin_bottom(m);
}

/// "/home/u" + "/home/u/x" -> 7: the length of home when path is under it
fn home_prefix(path: &[u8], home: &[u8]) -> usize {
    let n = home.len();
    if n > 1 && path.starts_with(home) && matches!(path.get(n), None | Some(b'/') | Some(b'\\')) {
        n
    } else {
        0
    }
}

fn home_dir() -> Vec<u8> {
    crate::glib::path_bytes(&glib::home_dir()).into_owned()
}

/// "C:", "C:\" or "C:/": the root of a drive
#[cfg(windows)]
fn is_drive_root(b: &[u8]) -> bool {
    b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || (b.len() == 3 && (b[2] == b'\\' || b[2] == b'/')))
}

fn on_breadcrumb_clicked(app: *mut AppData, btn: &gtk::Button, target: &[u8]) {
    let current = base_dir(app);
    #[cfg(windows)]
    if current.as_deref() == Some(target) && is_drive_root(target) {
        show_drive_switcher(btn.upcast_ref(), app);
        return;
    }
    #[cfg(not(windows))]
    let _ = btn;
    let bookmarks = app_ref(app).sidebar_view == SIDEBAR_VIEW_BOOKMARKS;
    if bookmarks || current.as_deref() != Some(target) {
        let t = crate::glib::cstring(target);
        // SAFETY: the application, a C string
        unsafe {
            if bookmarks {
                explorer_set_view(app, SIDEBAR_VIEW_FILES);
            }
            reload_directory(app, t.as_ptr());
        }
    }
}

/// The Explorer pill: show or hide the explorer panel (`app` the application)
pub fn toggle_files_pill(app: *mut AppData) {
    let a = app_ref(app);
    if a.left_vbox.is_null() {
        return;
    }
    let cur = visible(a.left_vbox);
    let preview_vis = visible(a.viewer_box);
    let term_vis = visible(a.term_scroll);
    let editor_vis = editor_shown(app);
    if cur && !preview_vis && !term_vis && !editor_vis {
        return; // keep at least one panel visible
    }
    layout_begin(app);
    set_visible(app_ref(app).left_vbox, !cur);
    update_path_label(app);
    emit(app, APP_EVENT_LAYOUT_REBUILT);
    let a = app_ref(app);
    if !cur {
        grab(a.tree_view.cast());
    } else if preview_vis {
        grab(a.text_view);
    } else if editor_vis {
        // SAFETY: the application; its current tab NULL or alive
        let view = unsafe { editor_current_tab(app).as_ref() }.map_or(null_mut(), |t| t.view);
        grab(view);
    }
}

/// The Preview pill: show or hide the preview panel (`app` the application)
pub fn toggle_preview_pill(app: *mut AppData) {
    let a = app_ref(app);
    if a.viewer_box.is_null() {
        return;
    }
    let cur = visible(a.viewer_box);
    let files_vis = visible(a.left_vbox);
    let editor_vis = editor_shown(app);
    let term_vis = visible(a.term_scroll);
    if cur && !files_vis && !term_vis && !editor_vis {
        return; // keep at least one panel visible
    }
    layout_begin(app);
    set_visible(app_ref(app).viewer_box, !cur);
    update_path_label(app);
    emit(app, APP_EVENT_LAYOUT_REBUILT);
    if !cur {
        // SAFETY: the application
        unsafe { minimap_update_visibility(app) };
        grab(app_ref(app).text_view);
    } else if files_vis {
        grab(app_ref(app).tree_view.cast());
    }
}

fn on_term_pill_clicked(app: *mut AppData) {
    let a = app_ref(app);
    if a.term_scroll.is_null() {
        return;
    }
    let cur = visible(a.term_scroll);
    let files_vis = visible(a.left_vbox);
    let preview_vis = visible(a.viewer_box);
    let editor_vis = editor_shown(app);
    if cur {
        if !files_vis && !preview_vis && !editor_vis {
            return; // keep at least one panel visible
        }
        layout_begin(app);
        set_visible(app_ref(app).term_scroll, false);
        update_path_label(app);
        emit(app, APP_EVENT_LAYOUT_REBUILT);
        if files_vis {
            grab(app_ref(app).tree_view.cast());
        } else if preview_vis {
            grab(app_ref(app).text_view);
        }
    } else {
        layout_begin(app);
        set_visible(app_ref(app).right_paned, true);
        set_visible(app_ref(app).term_scroll, true);
        #[cfg(have_vte)]
        {
            // SAFETY: the application
            let panes = unsafe { term_visible_panes(app) };
            if panes.is_empty() {
                // SAFETY: the application
                unsafe { term_spawn_pane(app, 0) };
            } else {
                // SAFETY: the application
                let last = unsafe { terminal_last_focused(app) };
                match widget_of(last.cast()) {
                    Some(w) => w.grab_focus(),
                    None => panes[0].grab_focus(),
                };
            }
        }
        update_path_label(app);
        emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
}

/// A popover under parent, no arrow, unparented once closed
fn popover_new(parent: &gtk::Widget) -> gtk::Popover {
    let popover = gtk::Popover::new();
    popover.set_parent(parent);
    popover.set_has_arrow(false);
    popover.set_position(gtk::PositionType::Bottom);
    popover
}

fn popover_show(popover: &gtk::Popover, child: &impl IsA<gtk::Widget>) {
    popover.set_child(Some(child));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

#[cfg(windows)]
extern "system" {
    fn GetLogicalDrives() -> u32;
}

#[cfg(windows)]
fn show_drive_switcher(parent: &gtk::Widget, app: *mut AppData) {
    // SAFETY: a Win32 call without arguments
    let drives = unsafe { GetLogicalDrives() };
    if drives == 0 {
        return;
    }
    let popover = popover_new(parent);
    let b = gtk::Box::new(gtk::Orientation::Vertical, 2);
    margins(&b, 6);
    for i in 0..26u8 {
        if drives & (1 << i) != 0 {
            let letter = b'A' + i;
            let path = CString::new([letter, b':', b'\\']).unwrap_or_default();
            let label = CString::new([letter, b':']).unwrap_or_default();
            let btn = gtk::Button::new();
            btn.set_child(Some(&glyph_label(Some(b"root"), Some(&label))));
            btn.set_has_frame(false);
            btn.connect_clicked(glib::clone!(#[weak] popover, move |_| {
                popover.popdown();
                if !app.is_null() {
                    // SAFETY: the application, a C string
                    unsafe { reload_directory(app, path.as_ptr()) };
                }
            }));
            b.append(&btn);
        }
    }
    popover_show(&popover, &b);
}

/// The folder as shown in the menu: its name, then where it is (~ for home)
fn history_item_new(app: *mut AppData, path: &[u8]) -> gtk::Button {
    let c = crate::glib::cstring(path);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    // SAFETY: the application, a C string; the result is ours
    let name = unsafe { crate::glib::take(remote_path_display_name(app, c.as_ptr())) }.unwrap_or_default();
    let label = gtk::Label::new(Some(&lossy(&name)));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    row.append(&label);

    let parent = crate::glib::dirname(path);
    let home_len = home_prefix(&parent, &home_dir());
    // SAFETY: as above
    let remote_where = unsafe { crate::glib::take(remote_path_display_parent(app, c.as_ptr())) }; // machine:folder
    let where_ = match remote_where {
        Some(w) => w,
        None if home_len > 0 => [&b"~"[..], &parent[home_len..]].concat(),
        None => parent,
    };
    let dir = gtk::Label::new(Some(&lossy(&where_)));
    dir.add_css_class("dim-label");
    dir.set_ellipsize(gtk::pango::EllipsizeMode::Start);
    dir.set_max_width_chars(48);
    row.append(&dir);

    let btn = gtk::Button::new();
    btn.set_has_frame(false);
    btn.set_child(Some(&row));
    btn.set_tooltip_text(path_display(app, path).as_deref());
    btn
}

fn on_history_right_clicked(app: *mut AppData, button: &gtk::Widget, back: bool) {
    let folders = nav_history_folders(app, back);
    if folders.is_empty() {
        return;
    }
    let popover = popover_new(button);
    popover.set_halign(gtk::Align::Start);
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    for (i, path) in folders.iter().enumerate().take(HISTORY_MENU_MAX) {
        let item = history_item_new(app, path);
        // A deleted folder is listed but cannot be picked (no wait per item)
        let ok = vfs_is_remote(path) || crate::glib::path_from_bytes(path).is_dir();
        item.set_sensitive(ok);
        let steps = (i + 1) as c_uint;
        item.connect_clicked(glib::clone!(#[weak] popover, move |_| {
            popover.popdown();
            // SAFETY: the application
            unsafe { go_history_directory(app, back as c_int, steps) };
        }));
        b.append(&item);
    }
    popover_show(&popover, &b);
}

fn history_button_new(app: *mut AppData, icon: &CStr, tooltip: &'static CStr, back: bool) -> gtk::Button {
    let btn = icon_button(icon, Some(tooltip));
    btn.add_css_class("breadcrumb-item");
    // SAFETY: the application
    btn.connect_clicked(move |_| unsafe {
        if back {
            go_back_directory(app);
        } else {
            go_forward_directory(app);
        }
    });
    let right = gtk::GestureClick::new();
    right.set_button(gtk::gdk::BUTTON_SECONDARY);
    right.connect_pressed(move |gesture, _, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        if let Some(button) = gesture.widget() {
            on_history_right_clicked(app, &button, back);
        }
    });
    btn.add_controller(right);
    btn
}

fn history_buttons_new(app: *mut AppData) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.set_valign(gtk::Align::Center);
    let back = history_button_new(app, c"go-previous", tr_static_cstr("Back (Shift+H) — Right-Click: Folders Before"), true);
    let fwd = history_button_new(app, c"go-next", tr_static_cstr("Forward (Shift+L) — Right-Click: Folders After"), false);
    b.append(&back);
    b.append(&fwd);
    bar_edit(app, |t| {
        t.history_back_btn = Some(back);
        t.history_fwd_btn = Some(fwd);
    });
    b
}

fn layout_history_button_new(icon: &CStr, tooltip: &'static CStr, app: *mut AppData, back: bool) -> gtk::Button {
    let btn = icon_button(icon, Some(tooltip));
    btn.add_css_class("status-pill");
    btn.add_css_class("layout-history-btn");
    btn.set_sensitive(false);
    // SAFETY: the application
    btn.connect_clicked(move |_| unsafe {
        if back {
            layout_history_back(app);
        } else {
            layout_history_forward(app);
        }
    });
    btn
}

fn layout_controls_new(app: *mut AppData, layouts_btn: &gtk::Widget) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.set_valign(gtk::Align::Center);
    b.add_css_class("layout-history-group");
    let back = layout_history_button_new(c"go-previous", tr_static_cstr("Previous Layout (Alt+Shift+Left)"), app, true);
    let fwd = layout_history_button_new(c"go-next", tr_static_cstr("Next Layout (Alt+Shift+Right)"), app, false);
    b.append(&back);
    b.append(layouts_btn);
    b.append(&fwd);
    bar_edit(app, |t| {
        t.layout_back_btn = Some(back);
        t.layout_fwd_btn = Some(fwd);
    });
    b
}

fn mode_name(mode: c_int) -> &'static CStr {
    match mode {
        EDITOR_MODE_VIM => c"Vim",
        EDITOR_MODE_EMACS => c"Emacs",
        _ => c"Notepad",
    }
}

/// The global mode only: an editor tab's own mode is set from its tab menu
fn set_global_mode(app: *mut AppData, mode: c_int) {
    if app.is_null() || mode == app_ref(app).default_editor_mode {
        return;
    }
    // SAFETY: the application (written)
    unsafe {
        (*app).default_editor_mode = mode;
        (*app).nav_prefix = NAV_PREFIX_NONE; // a prefix of the old mode (g, C-x)
        (*app).nav_recenter_step = 0;
        search_mode_changed(app);
    }
    update_path_label(app);
}

fn on_mode_pill_clicked(app: *mut AppData, btn: &gtk::Button) {
    let popover = popover_new(btn.upcast_ref());
    let b = gtk::Box::new(gtk::Orientation::Vertical, 2);
    margins(&b, 6);
    let title = gtk::Label::new(Some(s(tr_static_cstr("Global Mode"))));
    title.add_css_class("dim-label");
    title.set_margin_bottom(2);
    b.append(&title);
    for mode in [EDITOR_MODE_NOTEPAD, EDITOR_MODE_EMACS, EDITOR_MODE_VIM] {
        let item = gtk::Button::with_label(s(mode_name(mode)));
        item.set_has_frame(false);
        if mode == app_ref(app).default_editor_mode {
            item.add_css_class("menu-item-current");
        }
        item.connect_clicked(glib::clone!(#[weak] popover, move |_| {
            popover.popdown();
            set_global_mode(app, mode);
        }));
        b.append(&item);
    }
    popover_show(&popover, &b);
}

fn mode_button_new(app: *mut AppData) -> gtk::Button {
    let btn = gtk::Button::new();
    btn.set_has_frame(false);
    btn.set_focusable(false);
    btn.add_css_class("status-pill");
    btn.set_tooltip_text(Some(s(tr_static_cstr("Global Mode: Keys of the Explorer and Preview, Mode of New Editor Tabs"))));
    btn.connect_clicked(move |btn| on_mode_pill_clicked(app, btn));
    let mode = app_ref(app).default_editor_mode;
    icon_button_content(&btn, c"input-keyboard", Some(mode_name(mode)));
    let b2 = btn.clone();
    bar_edit(app, |t| {
        t.mode_btn = Some(b2);
        t.mode_state = mode + 1;
    });
    btn
}

/// A breadcrumb: its label, its folder, the icon before the label (icons.rs)
struct Seg {
    label: Vec<u8>,
    full_path: Vec<u8>,
    glyph: Option<&'static [u8]>,
}

/// A panel pill of the top bar: icon and label, no frame, never focused
fn pill_new(icon: &CStr, label: &CStr, tooltip: &str) -> gtk::Button {
    let btn = gtk::Button::new();
    icon_button_content(&btn, icon, Some(label));
    btn.set_has_frame(false);
    btn.set_focusable(false);
    btn.add_css_class("status-pill");
    btn.set_tooltip_text(Some(tooltip));
    btn
}

/// A short vertical rule between groups of pills
fn separator_new() -> gtk::Separator {
    let sep = gtk::Separator::new(gtk::Orientation::Vertical);
    sep.add_css_class("topbar-sep");
    sep.set_valign(gtk::Align::Center);
    sep
}

fn breadcrumb_sep(text: &str) -> gtk::Label {
    let sep = gtk::Label::new(Some(text));
    sep.add_css_class("breadcrumb-sep");
    sep
}

/// The mount of the active machine the folder base is in (its own folder,
/// index 0, or one of its disks): (mount, remote root, index, machine label)
fn active_mount(app: *mut AppData, base: &[u8]) -> Option<(Vec<u8>, Vec<u8>, c_uint, Vec<u8>)> {
    // SAFETY: the application
    let rm = unsafe { remote_get_active_machine(app) };
    let label = machine_ref(rm).map(|m| m.name_bytes().or_else(|| m.host_bytes()).unwrap_or_default())?;
    let mut i: c_uint = 0;
    loop {
        let mut mount: *const c_char = std::ptr::null();
        let mut root: *const c_char = std::ptr::null();
        // SAFETY: a machine of the store, used at once; its strings copied
        let (more, mount, root) = unsafe {
            let more = remote_machine_mount_nth(rm, i, &mut mount, &mut root) != 0;
            (more, crate::glib::cstr(mount).map(<[u8]>::to_vec), crate::glib::cstr(root).map(<[u8]>::to_vec))
        };
        if !more {
            return None;
        }
        let mount = mount.unwrap_or_default();
        let n = mount.len();
        if base.starts_with(&mount) && matches!(base.get(n), None | Some(b'/') | Some(b'\\')) {
            return Some((mount, root.unwrap_or_default(), i, label));
        }
        i += 1;
    }
}

/// g_build_filename() of a folder and a plain name: one separator between
/// them (on Windows the last one the folder uses), its leading ones kept
fn build_filename(dir: &[u8], part: &[u8]) -> Vec<u8> {
    let is_sep = |c: u8| c == b'/' || (cfg!(windows) && c == b'\\');
    let sep = if cfg!(windows) { dir.iter().rev().copied().find(|&c| is_sep(c)).unwrap_or(b'\\') } else { b'/' };
    let end = dir.iter().rposition(|&c| !is_sep(c)).map_or(0, |e| e + 1);
    let mut out = if end == 0 { dir.to_vec() } else { [&dir[..end], &[sep][..]].concat() };
    out.extend_from_slice(part);
    out
}

/// The segments of base_dir: its root (a machine's mount, a UNC share, ~,
/// a drive, /) then each folder
fn segments(app: *mut AppData, base: &[u8]) -> Vec<Seg> {
    let mut segs = Vec::new();
    let home = home_dir();
    let home_len = home_prefix(base, &home);
    let act = active_mount(app, base);

    // A UNC folder: "\\host\share" first, "WSL: Ubuntu" for a
    // distribution's files
    let unc_len = if act.is_some() { 0 } else { wsl_distros::unc_root(base).map_or(0, |root| root.0) };

    let accum: Vec<u8>;
    let rest: &[u8];
    if unc_len > 0 {
        let distro = wsl_distros::distro_of_path(base);
        let root_path = base[..unc_len].to_vec();
        let root_title = match distro {
            Some(d) => [&b"WSL: "[..], d].concat(),
            None => root_path.clone(),
        };
        let glyph: &'static [u8] = if distro.is_some() { b"computer" } else { b"folder-remote" };
        accum = root_path.clone();
        segs.push(Seg { label: root_title, full_path: root_path, glyph: Some(glyph) });
        rest = &base[unc_len..];
    } else if let Some((mount, root, index, label)) = act {
        let root_title = if index == 0 { label } else { [&label[..], b":", &root[..]].concat() };
        segs.push(Seg { label: root_title, full_path: mount.clone(), glyph: Some(b"remote-connected") });
        rest = &base[mount.len()..];
        accum = mount;
    } else if home_len > 0 {
        segs.push(Seg { label: b"~".to_vec(), full_path: home.clone(), glyph: Some(b"home") });
        accum = home.clone();
        rest = &base[home_len..];
    } else if base.first().is_some_and(u8::is_ascii_alphabetic) && base.get(1) == Some(&b':') {
        let letter = base[0].to_ascii_uppercase();
        let drive_root = vec![letter, b':', b'\\'];
        accum = drive_root.clone();
        segs.push(Seg { label: vec![letter, b':'], full_path: drive_root, glyph: Some(b"root") });
        rest = &base[if matches!(base.get(2), Some(b'\\') | Some(b'/')) { 3 } else { 2 }..];
    } else {
        segs.push(Seg { label: b"/".to_vec(), full_path: b"/".to_vec(), glyph: Some(b"root") });
        accum = b"/".to_vec();
        rest = base;
    }

    let mut accum = accum;
    let rest_norm: Vec<u8> = rest.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect();
    for part in rest_norm.split(|&c| c == b'/').filter(|p| !p.is_empty()) {
        accum = build_filename(&accum, part);
        segs.push(Seg { label: part.to_vec(), full_path: accum.clone(), glyph: None });
    }
    segs
}

fn build_breadcrumbs(app: *mut AppData, crumbs: &gtk::Box, base: &[u8]) {
    while let Some(child) = crumbs.first_child() {
        crumbs.remove(&child);
    }
    let segs = segments(app, base);
    let total = segs.len();
    let mut i = 0;
    while i < total {
        // Collapse middle segments if path is very deep (> 6 segments)
        if total > 6 && i == 1 {
            crumbs.append(&breadcrumb_sep("›"));
            crumbs.append(&breadcrumb_sep("…"));
            i = total - 4;
        }
        if i > 0 {
            crumbs.append(&breadcrumb_sep("›"));
        }
        let seg = &segs[i];
        let is_last = i == total - 1;
        let glyph = if is_last && i > 0 { Some(&b"folder"[..]) } else { seg.glyph };
        let btn = gtk::Button::new();
        match glyph {
            Some(g) => btn.set_child(Some(&glyph_label(Some(g), Some(&crate::glib::cstring(&seg.label))))),
            None => btn.set_label(&lossy(&seg.label)),
        }
        btn.set_has_frame(false);
        btn.set_focusable(false);
        btn.add_css_class(if is_last { "breadcrumb-current" } else { "breadcrumb-item" });
        btn.set_tooltip_text(path_display(app, &seg.full_path).as_deref());
        let target = Rc::new(seg.full_path.clone());
        set_rust_data(&btn, TOPBAR_TARGET_PATH, target.clone());
        btn.connect_clicked(move |btn| on_breadcrumb_clicked(app, btn, &target));
        crumbs.append(&btn);
        i += 1;
    }
    set_rust_data(crumbs, TOPBAR_BUILT_DIR, Rc::new(base.to_vec()));
}

/// The state shown again: the hidden state label, the breadcrumbs, the
/// arrows, the pills (APP_EVENT_CHROME_CHANGED); the event handler's C
/// signature, `app` the application
pub extern "C" fn update_path_label(app: *mut AppData) {
    const SORT_NAMES: [&str; SORT_COUNT as usize] = ["name", "date", "size", "ext"];
    let t = bar_of(app);
    let base = base_dir(app);
    let a = app_ref(app);

    if let Some(label) = &t.path_label {
        let text = format!("Directory: {}   [sort: {}] [hidden: {}] [view: {}]",
                           base.as_deref().map_or_else(|| "(null)".to_owned(), lossy),
                           SORT_NAMES.get(a.sort_mode as usize).copied().unwrap_or("name"),
                           if a.show_hidden != 0 { "on" } else { "off" },
                           if a.sidebar_view == SIDEBAR_VIEW_BOOKMARKS { "bookmarks" } else { "files" });
        label.set_text(&text);
    }

    if let (Some(crumbs), Some(base)) = (&t.breadcrumb_box, &base) {
        let built = rust_data::<_, Vec<u8>>(crumbs, TOPBAR_BUILT_DIR);
        if built.as_deref() != Some(base) {
            build_breadcrumbs(app, crumbs, base);
        }
    }

    if let (Some(back), Some(fwd)) = (&t.history_back_btn, &t.history_fwd_btn) {
        back.set_sensitive(nav_history_can_go(app, true));
        fwd.set_sensitive(nav_history_can_go(app, false));
    }
    if let (Some(back), Some(fwd)) = (&t.layout_back_btn, &t.layout_fwd_btn) {
        // SAFETY: the application
        unsafe {
            back.set_sensitive(layout_history_can_go(app, 1) != 0);
            fwd.set_sensitive(layout_history_can_go(app, 0) != 0);
        }
    }

    if let Some(mode_btn) = &t.mode_btn {
        // Rebuilt only when the mode changes (stored as mode + 1)
        let mode = app_ref(app).default_editor_mode;
        if t.mode_state != mode + 1 {
            icon_button_content(mode_btn, c"input-keyboard", Some(mode_name(mode)));
            bar_edit(app, |t| t.mode_state = mode + 1);
        }
    }

    let a = app_ref(app);
    let files_vis = visible_or_none(a.left_vbox);
    let preview_vis = visible_or_none(a.viewer_box);
    let editor_vis = editor_shown(app);
    let term_vis = visible(a.term_scroll);

    set_visible(a.editor_paned, preview_vis || editor_vis);
    set_visible(a.right_paned, preview_vis || editor_vis || term_vis);

    if let Some(b) = &t.files_btn {
        set_class(b, "pill-active", files_vis);
    }
    if let Some(b) = &t.preview_btn {
        // Editor tabs sharing the panel make it more than a preview
        if app_ref(app).editor_dedicated == 0 && has_dockable_tabs(app) {
            icon_button_content(b, c"document-print-preview", Some(tr_static_cstr("Main")));
            b.set_tooltip_text(Some(s(tr_static_cstr("Show / Hide Main Panel (Preview and Editor Tabs)"))));
        } else {
            icon_button_content(b, c"document-print-preview", Some(tr_static_cstr("Preview")));
            b.set_tooltip_text(Some(s(tr_static_cstr("Show / Hide Preview Panel"))));
        }
        set_class(b, "pill-active", preview_vis);
    }
    if let Some(b) = &t.split_btn {
        // Nothing to move or dock without a tab
        b.set_visible(has_dockable_tabs(app));
        if app_ref(app).editor_dedicated != 0 {
            b.add_css_class("tab-action-active");
            icon_button_content(b, c"view-paged", None);
            b.set_tooltip_text(Some(s(tr_static_cstr("Merge Tabs into Main Panel"))));
        } else {
            b.remove_css_class("tab-action-active");
            icon_button_content(b, c"view-dual", None);
            b.set_tooltip_text(Some(s(tr_static_cstr("Split Preview Tab from Main Panel"))));
        }
    }
    if let Some(b) = &t.swap_btn {
        // Only while the preview and the editor panel are side by side
        b.set_visible(preview_vis && editor_vis && has_dockable_tabs(app));
    }
    if let Some(b) = &t.term_btn {
        // SAFETY: the application
        let machine = machine_ref(unsafe { remote_get_active_machine(app) })
            .map(|m| (m.name_bytes().or_else(|| m.host_bytes()).unwrap_or_default(), m.host_bytes().unwrap_or_default()));
        if let Some((name, host)) = machine {
            let term_label = crate::glib::cstring(&printf_s(&tr("SSH: %s"), &name));
            icon_button_content(b, c"network-server", Some(&term_label));
            let tip = printf_strs(&tr("Connected to remote machine: %s (%s). Click to toggle SSH terminal (Ctrl+T)"),
                                  &[&name, &host]);
            b.set_tooltip_text(Some(&lossy(&tip)));
        } else {
            icon_button_content(b, c"utilities-terminal", Some(tr_static_cstr("Terminal")));
            b.set_tooltip_text(Some(s(tr_static_cstr("Show / Hide Terminal Panel (Ctrl+T)"))));
        }
        set_class(b, "pill-active", term_vis);
    }
    if let Some(b) = &t.help_btn {
        // Lit while the cheat sheet or the Help tab is open
        let help_vis = visible(app_ref(app).help_window) || help_guide_is_open(app);
        set_class(b, "pill-active", help_vis);
    }

    let sysmon = t.sysmon_btn.as_ref().map_or(null_mut(), |w| w.as_ptr());
    // SAFETY: NULL or the indicator, the application
    unsafe { sysmon_indicator_sync(sysmon, app) };

    // Explorer panel header (VS Code style): view title + current folder section
    // SAFETY: the application; base_dir NULL or a C string of it
    unsafe {
        if sidebar_header_update(app) != 0 {
            git_tab_update(app, (*app).base_dir);
        }
    }

    emit(app, APP_EVENT_STATUS_CHANGED);
    emit(app, APP_EVENT_LAYOUT_CHANGED);
}

/// The top bar's row (`app` the application); the three widgets are put in it
pub fn topbar_new(app: *mut AppData, ws_minimap: &gtk::Widget, layouts_btn: &gtk::Widget, prefs_btn: &gtk::Widget)
                  -> gtk::Widget {
    let path_label = gtk::Label::new(None);
    path_label.set_visible(false);

    let breadcrumb_box = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    breadcrumb_box.set_valign(gtk::Align::Center);

    let files_btn = pill_new(c"folder", tr_static_cstr("Explorer"), s(tr_static_cstr("Show / Hide Explorer Panel")));
    files_btn.connect_clicked(move |_| toggle_files_pill(app));
    let preview_btn = pill_new(c"document-print-preview", tr_static_cstr("Preview"),
                               s(tr_static_cstr("Show / Hide Preview Panel")));
    preview_btn.connect_clicked(move |_| toggle_preview_pill(app));
    let term_btn = pill_new(c"utilities-terminal", tr_static_cstr("Terminal"), s(tr_static_cstr("Show / Hide Terminal Panel")));
    term_btn.connect_clicked(move |_| on_term_pill_clicked(app));
    let help_btn = pill_new(c"dialog-question", tr_static_cstr("Help"),
                            s(tr_static_cstr("User Guide (F1) — Right-Click: Keyboard Shortcuts (?)")));
    help_btn.connect_clicked(move |_| {
        // Toggle: a click on the shown Help tab closes it
        if !help_guide_close_shown(app) {
            help_guide_show(app, None);
        }
    });
    let help_right = gtk::GestureClick::new();
    help_right.set_button(gtk::gdk::BUTTON_SECONDARY);
    help_right.connect_pressed(move |gesture, _, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        // SAFETY: the application
        unsafe { toggle_help_panel(app) };
    });
    help_btn.add_controller(help_right);

    // SAFETY: the application and its settings; new floating widgets
    let (sysmon_btn, clock) = unsafe {
        (widget_of(sysmon_indicator_new(app)), widget_of(clock_pill_new(&(*app).settings)))
    };

    // Pushes the rest of the row to the right
    let spacer = gtk::Label::new(Some(" "));
    spacer.set_halign(gtk::Align::Start);
    spacer.set_hexpand(true);

    bar_edit(app, |t| {
        t.path_label = Some(path_label.clone());
        t.breadcrumb_box = Some(breadcrumb_box.clone());
        t.files_btn = Some(files_btn.clone());
        t.preview_btn = Some(preview_btn.clone());
        t.term_btn = Some(term_btn.clone());
        t.help_btn = Some(help_btn.clone());
        t.sysmon_btn = sysmon_btn.clone();
        t.clock = clock.clone();
    });

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    row.set_widget_name("statusbar");
    let history = history_buttons_new(app);
    let notice = create_topbar_notice(app);
    let mode = mode_button_new(app);
    let layouts = layout_controls_new(app, layouts_btn);
    let mut widgets: Vec<gtk::Widget> = vec![path_label.upcast(), history.upcast(), breadcrumb_box.upcast(),
                                             spacer.upcast(), notice];
    widgets.extend(clock);
    widgets.extend(sysmon_btn);
    widgets.extend([mode.upcast(), ws_minimap.clone(), layouts.upcast(), prefs_btn.clone(), separator_new().upcast(),
                    files_btn.upcast(), preview_btn.upcast(), term_btn.upcast(), separator_new().upcast(),
                    help_btn.upcast()]);
    for w in &widgets {
        row.append(w);
    }
    row.upcast()
}

/// A flat button of the preview notebook's tab strip
fn tab_action_button_new(icon: &CStr, name: &str, tooltip: &'static CStr) -> gtk::Button {
    let btn = icon_button(icon, Some(tooltip));
    btn.set_widget_name(name);
    btn.set_has_frame(false);
    btn.set_focusable(false);
    btn.add_css_class("tab-action-btn");
    btn
}

/// The split and swap buttons of the preview notebook (`app` the application)
pub fn topbar_split_button_new(app: *mut AppData) -> gtk::Widget {
    let split_btn = tab_action_button_new(c"view-dual", "tab-split-btn", tr_static_cstr("Split Preview Tab from Main Panel"));
    // SAFETY: the application (both buttons)
    split_btn.connect_clicked(move |_| unsafe { editor_toggle_dedicated(app) });
    let swap_btn = tab_action_button_new(c"swap-horizontal", "tab-swap-btn", tr_static_cstr("Swap Preview and Editor Panels"));
    swap_btn.set_visible(false);
    // SAFETY: as above
    swap_btn.connect_clicked(move |_| unsafe { editor_swap_toggle(app) });
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.append(&split_btn);
    b.append(&swap_btn);
    bar_edit(app, |t| {
        t.split_btn = Some(split_btn);
        t.swap_btn = Some(swap_btn);
    });
    b.upcast()
}

fn clock_ptr(app: *mut AppData) -> *mut gtk::ffi::GtkWidget {
    bar_of(app).clock.as_ref().map_or(null_mut(), |w| w.as_ptr())
}

/// The timer of the clock (`app` the application)
pub fn topbar_set_timer(app: *mut AppData, minutes: c_int) {
    // SAFETY: NULL or the clock pill
    unsafe { clock_pill_set_timer(clock_ptr(app), minutes) };
}

/// What the timer does when it ends (`app` the application)
pub fn topbar_set_timer_expiry(app: *mut AppData, expiry: c_int) {
    // SAFETY: NULL or the clock pill
    unsafe { clock_pill_set_expiry(clock_ptr(app), expiry) };
}

/// The clock as the settings show it (`app` the application)
pub fn topbar_set_clock(app: *mut AppData, settings: &Settings) {
    // SAFETY: NULL or the clock pill, the settings
    unsafe { clock_pill_set_display(clock_ptr(app), settings) };
}

/// Forget the bar's widgets (at exit); `app` the application
pub fn topbar_free(app: *mut AppData) {
    // SAFETY: the application; topbar is NULL or the box of bar_edit()
    unsafe {
        let p = (*app).topbar as *mut BarCell;
        (*app).topbar = null_mut();
        if !p.is_null() {
            drop(Box::from_raw(p));
        }
    }
}

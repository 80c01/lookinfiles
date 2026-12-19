//! The Org renderer of the preview (org/orgmode.rs): its text tags, the
//! GtkSourceView language spec, an Org document (org_render) shown in a
//! text buffer (md_show), and clicks and keys on the preview (TODO cycle,
//! checkbox, folding, links) written back to the file on disk.

use crate::editor::editor::editor_open_file;
use crate::preview::preview_state::{preview_state_name, preview_state_path, preview_state_raw};
use crate::core::app_events::app_emit;
use crate::core::app_types::AppData;
use crate::core::file_types::is_org_file;
use crate::glib::{self as g, Gboolean, GDateTime};
use crate::markup::html_tags::{tag_make, TagVal, FONT_SCALE_SMALL, STYLE_ITALIC, WEIGHT_BOLD};
use gtk4::glib::translate::from_glib_none;
use crate::markup::md_out::MdOut;
use crate::markup::md_show::md_out_show;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::org::org_doc::{
    heading_level, org_heading_level, org_line, org_lines_edit, org_lines_join, org_lines_new, org_todo_config_free, org_todo_config_new,
    org_todo_cycle, OrgPos, OrgTodoConfig,
};
use crate::org::org_fold::{orgmode_cycle_global_fold, orgmode_toggle_heading_fold};
use crate::org::org_list::{org_toggle_checkbox, org_update_statistics};
use crate::org::org_render::{org_render_parse, OrgLineInfo};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, CStr};
use std::ptr::null_mut;
use std::rc::Rc;

use TagVal::{D, I, S};
use crate::core::app_events::APP_EVENT_PREVIEW_STALE;

use gtk4::pango::ffi::PANGO_UNDERLINE_SINGLE as UNDERLINE_SINGLE;

/// The GtkSourceView 5 language spec of Org (Dark+ styles)
const ORG_LANG_XML: &str = include_str!("org.lang");

/// Install the GtkSourceView 5 org.lang syntax spec (rewrite an older one)
pub fn orgmode_install_gtksourceview_spec() {
    let spec_dir = gtk4::glib::user_data_dir().join("gtksourceview-5").join("language-specs");
    gtk4::glib::mkdir_with_parents(&spec_dir, 0o755);
    let lang_file = spec_dir.join("org.lang");
    if std::fs::read(&lang_file).ok().as_deref() != Some(ORG_LANG_XML.as_bytes()) {
        let _ = gtk4::glib::file_set_contents(&lang_file, ORG_LANG_XML.as_bytes());
    }
}

/// Register tags for rich Orgmode rendering in GtkTextBuffer
pub fn ensure_orgmode_tags(buffer: &gtk4::TextBuffer) {
    // Colours and fonts as roles ("@accent"): they follow theme changes
    let create = |name: &CStr, props: &[(&CStr, TagVal)]| {
        tag_make(buffer, name, true, props);
    };
    let bold = (c"weight", I(WEIGHT_BOLD));
    let fg = |role: &'static CStr| (c"foreground", S(role));
    let bg = |role: &'static CStr| (c"background", S(role));
    let small = (c"scale", D(FONT_SCALE_SMALL));
    let code = (c"family", S(c"@font_code"));
    let above = |n: i32| (c"pixels-above-lines", I(n));
    let below = |n: i32| (c"pixels-below-lines", I(n));

    create(c"org_title", &[(c"scale", D(1.6)), bold, fg(c"@accent_fg"), above(12), below(6)]);
    create(c"org_meta", &[small, (c"style", I(STYLE_ITALIC)), fg(c"@fg_subtle"), below(4)]);
    create(c"org_banner", &[small, fg(c"@fg_subtle"), above(2), below(6)]);
    create(c"org_h1", &[(c"scale", D(1.35)), bold, fg(c"@syn_constant"), above(12), below(4)]);
    create(c"org_h2", &[(c"scale", D(1.25)), bold, fg(c"@syn_function"), above(10), below(3)]);
    create(c"org_h3", &[(c"scale", D(1.15)), bold, fg(c"@syn_type"), above(8), below(2)]);
    create(c"org_h4", &[(c"scale", D(1.05)), bold, fg(c"@syn_control"), above(6), below(2)]);
    create(c"org_h5", &[(c"scale", D(1.0)), bold, fg(c"@syn_string"), above(4), below(2)]);
    create(c"org_h6", &[(c"scale", D(0.95)), bold, fg(c"@syn_variable"), above(4), below(2)]);
    create(c"org_todo", &[bold, fg(c"@badge_fg"), bg(c"@badge_red")]);
    create(c"org_done", &[bold, fg(c"@badge_fg"), bg(c"@badge_green")]);
    create(c"org_next", &[bold, fg(c"@badge_fg"), bg(c"@badge_blue")]);
    create(c"org_running", &[bold, fg(c"@highlight_fg"), bg(c"@highlight")]);
    create(c"org_waiting", &[bold, fg(c"@badge_fg"), bg(c"@badge_orange")]);
    create(c"org_cancelled", &[bold, fg(c"@fg_subtle"), bg(c"@bg_code_inline"), (c"strikethrough", I(1))]);
    create(c"org_done_text", &[(c"strikethrough", I(1)), fg(c"@fg_faint")]);
    create(c"org_prio_a", &[bold, fg(c"@error")]);
    create(c"org_prio_b", &[bold, fg(c"@syn_escape")]);
    create(c"org_prio_c", &[bold, fg(c"@accent_fg")]);
    create(c"org_tag", &[small, fg(c"@syn_variable"), bg(c"@bg_code_inline")]);
    create(c"org_deadline_label", &[bold, fg(c"@error")]);
    create(c"org_scheduled_label", &[bold, fg(c"@syn_type")]);
    create(c"org_closed_label", &[fg(c"@fg_faint")]);
    create(c"org_timestamp", &[fg(c"@syn_escape"), (c"underline", I(UNDERLINE_SINGLE))]);
    create(c"org_inactive_ts", &[fg(c"@fg_faint")]);
    create(c"org_drawer", &[code, small, fg(c"@fg_faint"), bg(c"@bg_block")]);
    create(c"org_src_block", &[code, bg(c"@bg_block"), fg(c"@fg_text"), (c"left-margin", I(24)), (c"right-margin", I(24))]);
    create(c"org_src_header", &[code, small, fg(c"@fg_subtle"), bg(c"@bg_block"), (c"left-margin", I(24))]);
    create(c"org_quote", &[(c"style", I(STYLE_ITALIC)), fg(c"@fg_muted"), (c"left-margin", I(24))]);
    create(c"org_table", &[code, fg(c"@fg_text")]);
    create(c"org_table_hdr", &[code, bold, fg(c"@accent_fg")]);
    create(c"org_checkbox_checked", &[fg(c"@success"), bold]);
    create(c"org_checkbox_unchecked", &[fg(c"@fg_text"), bold]);
    create(c"org_checkbox_partial", &[fg(c"@warning"), bold]);
    create(c"org_cookie", &[fg(c"@accent_fg"), small, bold]);
    create(c"org_fold_cookie", &[fg(c"@fg_subtle"), bold]);
    create(c"org_bold", &[bold]);
    create(c"org_italic", &[(c"style", I(STYLE_ITALIC))]);
    create(c"org_underline", &[(c"underline", I(UNDERLINE_SINGLE))]);
    create(c"org_code", &[code, fg(c"@syn_string"), bg(c"@bg_code_inline")]);
    create(c"org_strike", &[(c"strikethrough", I(1)), fg(c"@fg_subtle")]);
    create(c"org_link", &[fg(c"@link"), (c"underline", I(UNDERLINE_SINGLE))]);
}

/// Heading level of an Org line ("** Title" -> 2), 0 if not a heading
pub fn orgmode_heading_level(line: &[u8]) -> c_int {
    heading_level(line)
}

/// The key of the line maps on the preview buffer
pub const LINE_MAPS_KEY: &str = "org_line_maps";

/// Show a parsed Org document in buffer; line_maps: its lines (a copy kept
/// by the buffer, for clicks and keys)
pub fn orgmode_show(buffer: &gtk4::TextBuffer, view: Option<&gtk4::TextView>, out: &MdOut, line_maps: &[OrgLineInfo]) {
    ensure_orgmode_tags(buffer);
    md_out_show(buffer, view, out);
    // Line of each heading, item and text line, for clicks and keys
    set_rust_data(buffer, LINE_MAPS_KEY, Rc::new(line_maps.to_vec()));
}

/// Render an Orgmode document to a GtkTextBuffer (view: where images fit
/// their width, None: natural size)
pub fn render_orgmode_to_buffer(
    buffer: &gtk4::TextBuffer,
    view: Option<&gtk4::TextView>,
    org_text: &[u8],
    doc_path: Option<&[u8]>,
    is_preview: bool,
    file_name: Option<&[u8]>,
    total_size: i64,
    folded_lines: Option<&std::collections::HashSet<c_int>>,
    global_fold: c_int,
) {
    let (out, line_maps) =
        org_render_parse(org_text, doc_path, is_preview, file_name, total_size, folded_lines, global_fold);
    orgmode_show(buffer, view, &out, &line_maps);
}

/// The line info of the preview line target_buf_line, None if none
fn find_line_info(buffer: &gtk4::TextBuffer, target_buf_line: c_int) -> Option<OrgLineInfo> {
    let line_maps = rust_data::<_, Vec<OrgLineInfo>>(buffer, LINE_MAPS_KEY)?;
    line_maps.iter().find(|info| info.buffer_line == target_buf_line).cloned()
}

/// An org_doc command on a line of the Org file
type FileLineOp = unsafe fn(*mut g::GPtrArray, *mut OrgPos, *mut OrgTodoConfig, *mut GDateTime) -> bool;

/// Run an org_doc command on line file_line of the Org file on disk and save it
unsafe fn edit_file_line(file_path: Option<&[u8]>, file_line: c_int, op: FileLineOp) -> bool {
    let Some(path) = file_path.map(|p| String::from_utf8_lossy(p).into_owned()) else { return false };
    let Ok(contents) = std::fs::read(&path) else { return false };
    // up to a NUL, as the C string it was
    let contents = g::cstring(g::until_nul(&contents));
    let lines = org_lines_new(contents.as_ptr());
    let mut ok = false;
    if file_line >= 0 && (file_line as c_uint) < (*lines).len {
        let cfg = org_todo_config_new(lines);
        let now = gffi::g_date_time_new_now_local();
        let mut pos = OrgPos { line: file_line, col: 0 };
        ok = op(lines, &mut pos, cfg, now.cast());
        if ok {
            let text = g::take(org_lines_join(lines)).unwrap_or_default();
            ok = gtk4::glib::file_set_contents(&path, &text).is_ok();
        }
        gffi::g_date_time_unref(now);
        org_todo_config_free(cfg);
    }
    g::g_ptr_array_unref(lines);
    ok
}

unsafe fn op_cycle_todo(lines: *mut g::GPtrArray, pos: *mut OrgPos, cfg: *mut OrgTodoConfig, now: *mut GDateTime) -> bool {
    if org_heading_level(org_line(lines, (*pos).line)) == 0 {
        return false;
    }
    org_todo_cycle(lines, pos, (*pos).line, cfg, 1, now, null_mut()) != 0
}

unsafe fn op_toggle_checkbox(lines: *mut g::GPtrArray, pos: *mut OrgPos, cfg: *mut OrgTodoConfig, _now: *mut GDateTime) -> bool {
    if !org_lines_edit(lines.cast(), |l| org_toggle_checkbox(l, &*pos, &mut None)) {
        return false;
    }
    org_lines_edit(lines.cast(), |l| org_update_statistics(l, cfg.as_ref()));
    true
}

/// Cycle the TODO keyword on file_line of an Org file on disk (same rules
/// as the editor: #+TODO keywords, cookies, logdone)
pub fn orgmode_cycle_todo_at_line(file_path: Option<&[u8]>, file_line: c_int) -> bool {
    // SAFETY: the lines, config and time edit_file_line() makes
    unsafe { edit_file_line(file_path, file_line, op_cycle_todo) }
}

/// Toggle the checkbox on file_line of an Org file on disk
pub fn orgmode_toggle_checkbox_at_line(file_path: Option<&[u8]>, file_line: c_int) -> bool {
    // SAFETY: the lines and config edit_file_line() makes
    unsafe { edit_file_line(file_path, file_line, op_toggle_checkbox) }
}

/// The preview shows an Org file, rendered (not raw)
unsafe fn org_preview(app: *mut AppData) -> bool {
    let name = preview_state_name(app);
    is_org_file(crate::glib::cstr(name).unwrap_or_default()) && preview_state_raw(app) == 0
}

/// The preview's text view and buffer, None if not built
unsafe fn preview_view(app: *mut AppData) -> Option<(gtk4::TextView, gtk4::TextBuffer)> {
    if (*app).text_view.is_null() {
        return None;
    }
    // SAFETY: the preview's live text view (AppData still raw: step 6)
    Some((from_glib_none((*app).text_view.cast::<gtk::GtkTextView>()), preview_buffer(app)?))
}

/// The preview's buffer, None if not built
unsafe fn preview_buffer(app: *mut AppData) -> Option<gtk4::TextBuffer> {
    // SAFETY: NULL or the preview's live buffer (AppData still raw: step 6)
    (!(*app).buffer.is_null()).then(|| from_glib_none((*app).buffer))
}

/// The path of the previewed file
unsafe fn preview_path(app: *mut AppData) -> Option<Vec<u8>> {
    crate::glib::cstr(preview_state_path(app)).map(<[u8]>::to_vec)
}

/// The line info of the cursor's line
fn cursor_line_info(buffer: &gtk4::TextBuffer) -> Option<OrgLineInfo> {
    let iter = buffer.iter_at_mark(&buffer.get_insert());
    find_line_info(buffer, iter.line())
}

/// Handle a click on an Org document in the preview (cycles TODOs,
/// folds/unfolds headings, toggles checkboxes, opens links)
///
/// # Safety
/// `app` is NULL or the AppData.
pub unsafe extern "C" fn orgmode_handle_click(app: *mut AppData, x: f64, y: f64) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let Some((view, buffer)) = preview_view(app) else { return 0 };
    if !org_preview(app) {
        return 0;
    }
    // Past the end of a line: its end (GTK fills the iter there too)
    let iter = view.iter_at_location(x as c_int, y as c_int).unwrap_or_else(|| {
        let (mut iter, _) = view.line_at_y(y as c_int);
        if !iter.ends_line() {
            iter.forward_to_line_end();
        }
        iter
    });
    let Some(info) = find_line_info(&buffer, iter.line()) else { return 0 };

    // 1. If clicked on link, open it
    if let Some(target) = &info.link_target {
        if target.contains("://") {
            let launcher = gtk4::UriLauncher::new(target);
            // SAFETY: the main window, NULL or live (AppData still raw: step 6)
            let window: Option<gtk4::Window> = (!(*app).window.is_null()).then(|| from_glib_none((*app).window));
            launcher.launch(window.as_ref(), gtk4::gio::Cancellable::NONE, |_| {});
            return 1;
        } else if std::path::Path::new(target).exists() {
            let t = crate::glib::cstring(target.as_bytes());
            editor_open_file(app, t.as_ptr(), t.as_ptr());
            return 1;
        }
    }

    // Check if click was on TODO tag
    let table = buffer.tag_table();
    let on_todo = ["org_todo", "org_done", "org_next", "org_running", "org_waiting"]
        .iter()
        .any(|name| table.lookup(name).is_some_and(|tag| iter.has_tag(&tag)));

    if on_todo {
        // Cycle TODO state
        orgmode_cycle_todo_at_line(preview_path(app).as_deref(), info.file_line);
        app_emit(app, APP_EVENT_PREVIEW_STALE);
        return 1;
    }
    if info.heading_level > 0 {
        // Toggle heading folding
        orgmode_toggle_heading_fold(app, info.file_line);
        return 1;
    }

    // 2. If line has checkbox, toggle it
    if info.is_checkbox {
        orgmode_toggle_checkbox_at_line(preview_path(app).as_deref(), info.file_line);
        app_emit(app, APP_EVENT_PREVIEW_STALE);
        return 1;
    }
    0
}

/// Org-mode keys in the viewer panel (Tab: fold heading, Shift+Tab: global
/// fold cycle, t: cycle TODO, Space: toggle checkbox)
///
/// # Safety
/// `app` is NULL or the AppData.
pub unsafe extern "C" fn orgmode_handle_viewer_key(app: *mut AppData, keyval: c_uint, state: gdk::GdkModifierType) -> Gboolean {
    if app.is_null() || !org_preview(app) {
        return 0;
    }
    let plain = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) == 0;
    let cursor_info = || preview_buffer(app).and_then(|buffer| cursor_line_info(&buffer));

    // Shift+Tab: Global Visibility Cycling
    if keyval == gdk::GDK_KEY_ISO_Left_Tab as c_uint || (keyval == gdk::GDK_KEY_Tab as c_uint && state & gdk::GDK_SHIFT_MASK != 0) {
        orgmode_cycle_global_fold(app);
        return 1;
    }

    // Tab: Fold / Unfold heading at the cursor
    if keyval == gdk::GDK_KEY_Tab as c_uint {
        if let Some(info) = cursor_info().filter(|i| i.heading_level > 0) {
            orgmode_toggle_heading_fold(app, info.file_line);
            return 1;
        }
        // Not on a heading: global cycle
        orgmode_cycle_global_fold(app);
        return 1;
    }

    // 't': Cycle TODO state of current heading
    if keyval == gdk::GDK_KEY_t as c_uint && plain {
        if let Some(info) = cursor_info().filter(|i| i.heading_level > 0) {
            orgmode_cycle_todo_at_line(preview_path(app).as_deref(), info.file_line);
            app_emit(app, APP_EVENT_PREVIEW_STALE);
            return 1;
        }
    }

    // Space or Return on checkbox: toggle
    if (keyval == gdk::GDK_KEY_space as c_uint || keyval == gdk::GDK_KEY_Return as c_uint) && plain {
        if let Some(info) = cursor_info().filter(|i| i.is_checkbox) {
            orgmode_toggle_checkbox_at_line(preview_path(app).as_deref(), info.file_line);
            app_emit(app, APP_EVENT_PREVIEW_STALE);
            return 1;
        }
    }
    0
}

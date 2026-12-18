//! The Org renderer of the preview (org/orgmode.rs): its text tags, the
//! GtkSourceView language spec, an Org document (org_render) shown in a
//! text buffer (md_show), and clicks and keys on the preview (TODO cycle,
//! checkbox, folding, links) written back to the file on disk.
//!
//! Written on the C API of GTK, as the C was.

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
use crate::org::org_doc::{
    org_heading_level, org_line, org_lines_edit, org_lines_join, org_lines_new, org_todo_config_free, org_todo_config_new,
    org_todo_cycle, OrgPos, OrgTodoConfig,
};
use crate::org::org_fold::{orgmode_cycle_global_fold, orgmode_toggle_heading_fold};
use crate::org::org_list::{org_toggle_checkbox, org_update_statistics};
use crate::org::org_render::{org_render_parse, OrgLineInfo};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::ptr::{null, null_mut};

use TagVal::{D, I, S};
use crate::core::app_events::APP_EVENT_PREVIEW_STALE;

use gtk4::pango::ffi::PANGO_UNDERLINE_SINGLE as UNDERLINE_SINGLE;

/// The GtkSourceView 5 language spec of Org (Dark+ styles)
const ORG_LANG_XML: &str = include_str!("org.lang");

/// Install the GtkSourceView 5 org.lang syntax spec (rewrite an older one)
pub extern "C" fn orgmode_install_gtksourceview_spec() {
    // SAFETY: GLib calls on C strings made here
    unsafe {
        let spec_dir = gffi::g_build_filename(
            gffi::g_get_user_data_dir(),
            c"gtksourceview-5".as_ptr(),
            c"language-specs".as_ptr(),
            null::<c_char>(),
        );
        gffi::g_mkdir_with_parents(spec_dir, 0o755);
        let lang_file = gffi::g_build_filename(spec_dir, c"org.lang".as_ptr(), null::<c_char>());
        let mut current: *mut c_char = null_mut();
        let same = gffi::g_file_get_contents(lang_file, (&mut current as *mut *mut c_char).cast(), null_mut(), null_mut()) != 0
            && g::cstr(current) == Some(ORG_LANG_XML.as_bytes());
        if !same {
            gffi::g_file_set_contents(lang_file, ORG_LANG_XML.as_ptr().cast(), ORG_LANG_XML.len() as isize, null_mut());
        }
        g::g_free(current.cast());
        g::g_free(lang_file.cast());
        g::g_free(spec_dir.cast());
    }
}

/// Register tags for rich Orgmode rendering in GtkTextBuffer
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe extern "C" fn ensure_orgmode_tags(buffer: *mut gtk::GtkTextBuffer) {
    // Colours and fonts as roles ("@accent"): they follow theme changes
    let create = |name: &CStr, props: &[(&CStr, TagVal)]| {
        tag_make(&from_glib_none(buffer), name, true, props);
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
///
/// # Safety
/// `line` is NULL or a C string.
pub unsafe extern "C" fn orgmode_heading_level(line: *const c_char) -> c_int {
    org_heading_level(line)
}

unsafe extern "C" fn ptr_array_unref(data: gffi::gpointer) {
    gffi::g_ptr_array_unref(data.cast());
}

/// Show a parsed Org document in buffer; line_maps: its lines (kept by the
/// buffer, for clicks and keys)
///
/// # Safety
/// `buffer` is a GtkTextBuffer, `view` NULL or a GtkTextView, `out` from
/// org_render_parse(), `line_maps` its GPtrArray of OrgLineInfo.
pub unsafe extern "C" fn orgmode_show(
    buffer: *mut gtk::GtkTextBuffer,
    view: *mut gtk::GtkTextView,
    out: &MdOut,
    line_maps: *mut gffi::GPtrArray,
) {
    ensure_orgmode_tags(buffer);
    md_out_show(&gtk4::glib::translate::from_glib_none(buffer),
                    Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>(view)), out);
    // Line of each heading, item and text line, for clicks and keys
    gobject::g_object_set_data_full(
        buffer.cast(),
        c"org_line_maps".as_ptr(),
        gffi::g_ptr_array_ref(line_maps).cast(),
        Some(ptr_array_unref),
    );
}

/// Render an Orgmode document to a GtkTextBuffer (view: where images fit
/// their width, NULL: natural size)
///
/// # Safety
/// `buffer` NULL or a GtkTextBuffer, `view` NULL or a GtkTextView; the
/// strings NULL or C strings, `folded_lines` NULL or a GHashTable.
pub unsafe extern "C" fn render_orgmode_to_buffer(
    buffer: *mut gtk::GtkTextBuffer,
    view: *mut gtk::GtkTextView,
    org_text: *const c_char,
    doc_path: *const c_char,
    is_preview: Gboolean,
    file_name: *const c_char,
    total_size: i64,
    folded_lines: *mut gffi::GHashTable,
    global_fold: c_int,
) {
    if buffer.is_null() || org_text.is_null() {
        return;
    }
    let mut line_maps: *mut gffi::GPtrArray = null_mut();
    let out =
        org_render_parse(org_text, doc_path, is_preview, file_name, total_size, folded_lines, global_fold, &mut line_maps);
    orgmode_show(buffer, view, &out, line_maps);
    gffi::g_ptr_array_unref(line_maps);
}

/// The line info of the preview line target_buf_line, NULL if none
unsafe fn find_line_info(buffer: *mut gtk::GtkTextBuffer, target_buf_line: c_int) -> *mut OrgLineInfo {
    if buffer.is_null() {
        return null_mut();
    }
    let line_maps = gobject::g_object_get_data(buffer.cast(), c"org_line_maps".as_ptr()) as *mut gffi::GPtrArray;
    if line_maps.is_null() {
        return null_mut();
    }
    g::ptr_array_items::<OrgLineInfo>(line_maps.cast())
        .iter()
        .copied()
        .find(|&info| !info.is_null() && (*info).buffer_line == target_buf_line)
        .unwrap_or(null_mut())
}

/// An org_doc command on a line of the Org file
type FileLineOp = unsafe fn(*mut g::GPtrArray, *mut OrgPos, *mut OrgTodoConfig, *mut GDateTime) -> bool;

/// Run an org_doc command on line file_line of the Org file on disk and save it
unsafe fn edit_file_line(file_path: *const c_char, file_line: c_int, op: FileLineOp) -> bool {
    let mut contents: *mut c_char = null_mut();
    if file_path.is_null() || gffi::g_file_get_contents(file_path, (&mut contents as *mut *mut c_char).cast(), null_mut(), null_mut()) == 0 {
        return false;
    }
    let lines = org_lines_new(contents);
    g::g_free(contents.cast());
    let mut ok = false;
    if file_line >= 0 && (file_line as c_uint) < (*lines).len {
        let cfg = org_todo_config_new(lines);
        let now = gffi::g_date_time_new_now_local();
        let mut pos = OrgPos { line: file_line, col: 0 };
        ok = op(lines, &mut pos, cfg, now.cast());
        if ok {
            let text = org_lines_join(lines);
            ok = gffi::g_file_set_contents(file_path, text.cast(), -1, null_mut()) != 0;
            g::g_free(text.cast());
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
///
/// # Safety
/// `file_path` is NULL or a C string.
pub unsafe extern "C" fn orgmode_cycle_todo_at_line(file_path: *const c_char, file_line: c_int) -> Gboolean {
    edit_file_line(file_path, file_line, op_cycle_todo) as Gboolean
}

/// Toggle the checkbox on file_line of an Org file on disk
///
/// # Safety
/// `file_path` is NULL or a C string.
pub unsafe extern "C" fn orgmode_toggle_checkbox_at_line(file_path: *const c_char, file_line: c_int) -> Gboolean {
    edit_file_line(file_path, file_line, op_toggle_checkbox) as Gboolean
}

/// The preview shows an Org file, rendered (not raw)
unsafe fn org_preview(app: *mut AppData) -> bool {
    let name = preview_state_name(app);
    is_org_file(crate::glib::cstr(name).unwrap_or_default()) && preview_state_raw(app) == 0
}

/// The line info of the cursor's line
unsafe fn cursor_line_info(app: *mut AppData) -> *mut OrgLineInfo {
    let buffer = (*app).buffer;
    let mut iter: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut iter, gtk::gtk_text_buffer_get_insert(buffer));
    find_line_info(buffer, gtk::gtk_text_iter_get_line(&iter))
}

/// Handle a click on an Org document in the preview (cycles TODOs,
/// folds/unfolds headings, toggles checkboxes, opens links)
///
/// # Safety
/// `app` is NULL or the AppData.
pub unsafe extern "C" fn orgmode_handle_click(app: *mut AppData, x: f64, y: f64) -> Gboolean {
    if app.is_null() || (*app).text_view.is_null() || (*app).buffer.is_null() {
        return 0;
    }
    if !org_preview(app) {
        return 0;
    }
    let buffer = (*app).buffer;
    let mut iter: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_view_get_iter_at_location((*app).text_view.cast(), &mut iter, x as c_int, y as c_int);
    let info = find_line_info(buffer, gtk::gtk_text_iter_get_line(&iter));
    if info.is_null() {
        return 0;
    }

    // 1. If clicked on link, open it
    let target = (*info).link_target;
    if let Some(t) = g::cstr(target) {
        if t.windows(3).any(|w| w == b"://") {
            let launcher = gtk::gtk_uri_launcher_new(target);
            gtk::gtk_uri_launcher_launch(launcher, (*app).window, null_mut(), None, null_mut());
            gobject::g_object_unref(launcher.cast());
            return 1;
        } else if gffi::g_file_test(target, gffi::G_FILE_TEST_EXISTS) != 0 {
            editor_open_file(app, target, target);
            return 1;
        }
    }

    // Check if click was on TODO tag
    let table = gtk::gtk_text_buffer_get_tag_table(buffer);
    let on_todo = [c"org_todo", c"org_done", c"org_next", c"org_running", c"org_waiting"]
        .iter()
        .any(|name| gtk::gtk_text_iter_has_tag(&iter, gtk::gtk_text_tag_table_lookup(table, name.as_ptr())) != 0);

    if on_todo {
        // Cycle TODO state
        orgmode_cycle_todo_at_line(preview_state_path(app), (*info).file_line);
        app_emit(app, APP_EVENT_PREVIEW_STALE);
        return 1;
    }
    if (*info).heading_level > 0 {
        // Toggle heading folding
        orgmode_toggle_heading_fold(app, (*info).file_line);
        return 1;
    }

    // 2. If line has checkbox, toggle it
    if (*info).is_checkbox != 0 {
        orgmode_toggle_checkbox_at_line(preview_state_path(app), (*info).file_line);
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

    // Shift+Tab: Global Visibility Cycling
    if keyval == gdk::GDK_KEY_ISO_Left_Tab as c_uint || (keyval == gdk::GDK_KEY_Tab as c_uint && state & gdk::GDK_SHIFT_MASK != 0) {
        orgmode_cycle_global_fold(app);
        return 1;
    }

    // Tab: Fold / Unfold heading at the cursor
    if keyval == gdk::GDK_KEY_Tab as c_uint {
        let info = cursor_line_info(app);
        if !info.is_null() && (*info).heading_level > 0 {
            orgmode_toggle_heading_fold(app, (*info).file_line);
            return 1;
        }
        // Not on a heading: global cycle
        orgmode_cycle_global_fold(app);
        return 1;
    }

    // 't': Cycle TODO state of current heading
    if keyval == gdk::GDK_KEY_t as c_uint && plain {
        let info = cursor_line_info(app);
        if !info.is_null() && (*info).heading_level > 0 {
            orgmode_cycle_todo_at_line(preview_state_path(app), (*info).file_line);
            app_emit(app, APP_EVENT_PREVIEW_STALE);
            return 1;
        }
    }

    // Space or Return on checkbox: toggle
    if (keyval == gdk::GDK_KEY_space as c_uint || keyval == gdk::GDK_KEY_Return as c_uint) && plain {
        let info = cursor_line_info(app);
        if !info.is_null() && (*info).is_checkbox != 0 {
            orgmode_toggle_checkbox_at_line(preview_state_path(app), (*info).file_line);
            app_emit(app, APP_EVENT_PREVIEW_STALE);
            return 1;
        }
    }
    0
}

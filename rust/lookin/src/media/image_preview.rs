//! Image preview: fitted / 1:1 / zoomed, EXIF orientation and photo details
//! (see image_preview.h); decoded by image_decode.

use crate::preview::preview_busy::preview_busy_stop;
use crate::preview::preview_doc_view::preview_doc_keep_top;
use crate::preview::preview_state::{preview_state_kind, preview_state_path, preview_state_raw, preview_state_set_zoom,
                                 preview_state_slides, preview_state_zoom};
use crate::search::search::search_forget_viewer_match;
use crate::core::app_events::{app_emit, app_notice};
use crate::core::app_types::AppData;
use crate::gettext::tr_static;
use crate::media::animation::lookin_animation_new;
use crate::media::image_decode::{image_decode_async, image_decode_prefetch, image_decode_whole, image_decoded_free,
                                 ImageDecodeSize, ImageDecoded};
use crate::theme::icons::text_insert_file_icon;
use crate::theme::text_style::{apply_viewer_language, set_view_monospace, set_view_text_padding};
use crate::theme::text_tags::text_tag_make;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

/// Most zoom in / out, relative to the fitted size (image_preview.h)
pub const PREVIEW_ZOOM_MIN: f64 = 0.1;
pub const PREVIEW_ZOOM_MAX: f64 = 8.0;
/// preview_doc.h
const PREVIEW_DOC_IMAGE_ZOOM_MAX: f64 = 3.0;
/// fonts.h
const FONT_SCALE_TITLE: f64 = 1.2;
const FONT_SCALE_SMALL: f64 = 0.85;
/// FileKind (file_types.h)
const FILE_KIND_IMAGE: c_int = 4;
const FILE_KIND_PDF: c_int = 5;

/// AppEvent (app_events.h)
const APP_EVENT_PREVIEW_STALE: c_int = 6;
/// PangoWeight
const PANGO_WEIGHT_BOLD: c_int = 700;

const FALSE: gl::gboolean = 0;
const TRUE: gl::gboolean = 1;

/// A preview waiting for its image
struct ImageRequest {
    app: *mut AppData,
    name: *mut c_char,
    cancellable: *mut gio::GCancellable, // the preview's
    size: ImageDecodeSize,
}

unsafe extern "C" fn image_request_free(data: *mut c_void) {
    let rq = Box::from_raw(data as *mut ImageRequest);
    gl::g_free(rq.name.cast());
    if !rq.cancellable.is_null() {
        gobject::g_object_unref(rq.cancellable.cast());
    }
}

/// How the preview shows an image now (zoom and box: those of the view)
unsafe fn preview_size(app: *mut AppData, render_raw: gl::gboolean, zoom: f64) -> ImageDecodeSize {
    ImageDecodeSize {
        render_raw,
        zoom: if zoom > 0.0 { zoom } else { 1.0 },
        box_w: gtk::gtk_widget_get_width((*app).text_view),
        box_h: gtk::gtk_widget_get_height((*app).text_view),
    }
}

/// A value of a tag property, set as the property's own type
enum Val {
    Int(c_int),
    Double(f64),
    Str(&'static CStr),
}

/// text_tag_create() of these properties (role values such as "@fg_strong"
/// resolved and followed by text_tags)
unsafe fn tag_create(buffer: *mut gtk::GtkTextBuffer, name: &CStr, props: &[(&'static CStr, Val)]) {
    let klass = gobject::g_type_class_ref(gtk::gtk_text_tag_get_type()) as *mut gobject::GObjectClass;
    let mut values: Vec<gobject::GValue> = Vec::with_capacity(props.len());
    let mut names: Vec<*const c_char> = Vec::with_capacity(props.len());
    for (property, val) in props {
        let pspec = gobject::g_object_class_find_property(klass, property.as_ptr());
        let ty = (*pspec).value_type;
        let mut v: gobject::GValue = std::mem::zeroed();
        gobject::g_value_init(&mut v, ty);
        match val {
            Val::Int(i) => {
                if gobject::g_type_check_value_holds(&v, gobject::G_TYPE_ENUM) != FALSE {
                    gobject::g_value_set_enum(&mut v, *i);
                } else {
                    gobject::g_value_set_int(&mut v, *i);
                }
            }
            Val::Double(d) => gobject::g_value_set_double(&mut v, *d),
            Val::Str(s) => gobject::g_value_set_static_string(&mut v, s.as_ptr()),
        }
        values.push(v);
        names.push(property.as_ptr());
    }
    text_tag_make(buffer, name.as_ptr(), FALSE, props.len() as u32, names.as_ptr(), values.as_ptr(), null(), null());
    for v in values.iter_mut() {
        gobject::g_value_unset(v);
    }
    gobject::g_type_class_unref(klass.cast());
}

unsafe fn has_tag(buffer: *mut gtk::GtkTextBuffer, name: &CStr) -> bool {
    !gtk::gtk_text_tag_table_lookup(gtk::gtk_text_buffer_get_tag_table(buffer), name.as_ptr()).is_null()
}

unsafe fn ensure_image_tags(buffer: *mut gtk::GtkTextBuffer) {
    let center = gtk::GTK_JUSTIFY_CENTER;
    if !has_tag(buffer, c"img_center") {
        tag_create(buffer, c"img_center", &[(c"justification", Val::Int(center))]);
    }
    if !has_tag(buffer, c"img_header") {
        tag_create(buffer, c"img_header", &[
            (c"justification", Val::Int(center)),
            (c"weight", Val::Int(PANGO_WEIGHT_BOLD)),
            (c"scale", Val::Double(FONT_SCALE_TITLE)),
            (c"foreground", Val::Str(c"@fg_strong")),
        ]);
    }
    if !has_tag(buffer, c"img_sub") {
        tag_create(buffer, c"img_sub", &[
            (c"justification", Val::Int(center)),
            (c"foreground", Val::Str(c"@fg_subtle")),
            (c"scale", Val::Double(FONT_SCALE_SMALL)),
        ]);
    }
    if !has_tag(buffer, c"img_details") {
        tag_create(buffer, c"img_details", &[
            (c"justification", Val::Int(center)),
            (c"foreground", Val::Str(c"@fg_muted")),
            (c"pixels-below-lines", Val::Int(2)),
        ]);
    }
}

unsafe fn insert_tagged(buffer: *mut gtk::GtkTextBuffer, iter: *mut gtk::GtkTextIter, text: *const c_char,
                        tag: &CStr) {
    gtk::gtk_text_buffer_insert_with_tags_by_name(buffer, iter, text, -1, tag.as_ptr(), null::<c_char>());
}

unsafe extern "C" fn on_image_preview_ready(d: *mut ImageDecoded, user_data: *mut c_void) {
    let rq = &*(user_data as *const ImageRequest);
    if rq.cancellable != (*rq.app).preview_cancellable {
        image_decoded_free(d);
        return;
    }
    let app = rq.app;
    preview_busy_stop(app); // the picture is ready

    apply_viewer_language(app, null(), null());
    set_view_monospace((*app).text_view, FALSE);
    gtk::gtk_text_view_set_wrap_mode((*app).text_view.cast(), gtk::GTK_WRAP_NONE);
    set_view_text_padding((*app).text_view);

    let hadj = gtk::gtk_scrollable_get_hadjustment((*app).text_view.cast());
    if !hadj.is_null() {
        gtk::gtk_adjustment_set_value(hadj, gtk::gtk_adjustment_get_lower(hadj));
    }
    let vadj = gtk::gtk_scrollable_get_vadjustment((*app).text_view.cast());
    if !vadj.is_null() {
        gtk::gtk_adjustment_set_value(vadj, gtk::gtk_adjustment_get_lower(vadj));
    }

    let buffer = (*app).buffer;
    gtk::gtk_text_buffer_set_text(buffer, c"".as_ptr(), -1);
    search_forget_viewer_match(app);

    if !(*d).error_msg.is_null() {
        gtk::gtk_text_buffer_set_text(buffer, (*d).error_msg, -1);
        image_decoded_free(d);
        return;
    }

    ensure_image_tags(buffer);
    let mut iter: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_end_iter(buffer, &mut iter);

    insert_tagged(buffer, &mut iter, c"\n".as_ptr(), c"img_center");

    text_insert_file_icon(buffer, &mut iter, rq.name, FALSE, c"img_header".as_ptr());
    let title = gl::g_strdup_printf(c"%s\n".as_ptr(), rq.name);
    insert_tagged(buffer, &mut iter, title, c"img_header");
    gl::g_free(title.cast());

    let resized = (*d).orig_w != (*d).target_w || (*d).orig_h != (*d).target_h;
    let animated = if !(*d).animation.is_null() { tr_static("  •  animated") } else { c"".as_ptr() };
    let mode_hint = if rq.size.zoom != 1.0 {
        gl::g_strdup_printf(tr_static("  [%.0f %%, press 0 to fit]"),
                            100.0 * (*d).target_w as f64 / (*d).orig_w as f64)
    } else if (*d).is_fitted != FALSE {
        gl::g_strdup(tr_static("  [fitted, press m for 1:1, + / - to zoom]"))
    } else {
        gl::g_strdup(if rq.size.render_raw != FALSE && resized {
            tr_static("  [1:1 scale, press m to fit]")
        } else {
            tr_static("  [1:1 scale]")
        })
    };
    let meta = gl::g_strdup_printf(c"%s  •  %d × %d px  •  %s%s%s\n\n".as_ptr(), (*d).fmt_upper, (*d).orig_w,
                                   (*d).orig_h, (*d).size_str, animated, mode_hint);
    insert_tagged(buffer, &mut iter, meta, c"img_sub");
    gl::g_free(meta.cast());
    gl::g_free(mode_hint.cast());

    let mut animation: *mut gdk::GdkPaintable = null_mut();
    if !(*d).animation.is_null() {
        animation = lookin_animation_new((*d).animation); // takes the frames
        (*d).animation = null_mut();
    }
    if !animation.is_null() || !(*d).texture.is_null() {
        let paintable = if !animation.is_null() { animation } else { (*d).texture.cast() };
        gtk::gtk_text_buffer_insert_paintable(buffer, &mut iter, paintable);
        if !animation.is_null() {
            gobject::g_object_unref(animation.cast());
        }
        let mut start_img = iter;
        gtk::gtk_text_iter_backward_char(&mut start_img);
        gtk::gtk_text_buffer_apply_tag_by_name(buffer, c"img_center".as_ptr(), &start_img, &iter);
    }

    insert_tagged(buffer, &mut iter, c"\n\n".as_ptr(), c"img_center");
    let mut i = 0;
    while !(*d).details.is_null() && !(*(*d).details.add(i)).is_null() {
        let line = gl::g_strdup_printf(c"%s\n".as_ptr(), *(*d).details.add(i));
        insert_tagged(buffer, &mut iter, line, c"img_details");
        gl::g_free(line.cast());
        i += 1;
    }
    image_decoded_free(d);
}

/// Render the image preview of a file (cancels the previous preview)
///
/// # Safety
/// `app` is the AppData with its text view; name and full are C strings.
#[no_mangle]
pub unsafe extern "C" fn render_image_preview(app: *mut AppData, name: *const c_char, full: *const c_char) {
    if !(*app).preview_cancellable.is_null() {
        gio::g_cancellable_cancel((*app).preview_cancellable);
        gobject::g_object_unref((*app).preview_cancellable.cast());
        (*app).preview_cancellable = null_mut();
    }
    (*app).preview_cancellable = gio::g_cancellable_new();

    let rq = Box::into_raw(Box::new(ImageRequest {
        app,
        name: gl::g_strdup(name),
        cancellable: gobject::g_object_ref((*app).preview_cancellable.cast()).cast(),
        size: preview_size(app, preview_state_raw(app), preview_state_zoom(app)),
    }));
    image_decode_async(full, name, &(*rq).size, (*rq).cancellable, on_image_preview_ready, rq.cast(),
                       Some(image_request_free));
}

/// Decode these images (NULL-terminated, may be NULL) ahead, at the size
/// another file is first shown
///
/// # Safety
/// `app` is the AppData; paths NULL or a NULL-terminated array of C strings.
#[no_mangle]
pub unsafe extern "C" fn image_preview_prefetch(app: *mut AppData, paths: *const *const c_char) {
    // Another file is shown fitted, at the zoom of 1 (show_selected_row())
    let size = preview_size(app, FALSE, 1.0);
    image_decode_prefetch(paths, &size);
}

// --- Zoom ---

unsafe fn zoomable(app: *mut AppData) -> bool {
    !preview_state_path(app).is_null()
        && (preview_state_kind(app) == FILE_KIND_IMAGE
            || preview_state_kind(app) == FILE_KIND_PDF
            || preview_state_slides(app) != FALSE)
}

unsafe fn set_zoom(app: *mut AppData, zoom: f64) {
    let max = if preview_state_slides(app) != FALSE { PREVIEW_DOC_IMAGE_ZOOM_MAX } else { PREVIEW_ZOOM_MAX };
    // CLAMP(): the low bound wins when they cross, as in C
    let mut zoom = if zoom > max { max } else if zoom < PREVIEW_ZOOM_MIN { PREVIEW_ZOOM_MIN } else { zoom };
    if (zoom - 1.0).abs() < 0.01 {
        zoom = 1.0;
    }
    if zoom == preview_state_zoom(app) {
        return;
    }
    if preview_state_slides(app) != FALSE && !(*app).text_view.is_null() {
        preview_doc_keep_top((*app).text_view.cast(), preview_state_path(app));
    }
    preview_state_set_zoom(app, zoom);
    app_emit(app, APP_EVENT_PREVIEW_STALE);
}

const KEY_PLUS: c_uint = 0x02b;
const KEY_EQUAL: c_uint = 0x03d;
const KEY_KP_ADD: c_uint = 0xffab;
const KEY_MINUS: c_uint = 0x02d;
const KEY_KP_SUBTRACT: c_uint = 0xffad;
const KEY_0: c_uint = 0x030;
const KEY_KP_0: c_uint = 0xffb0;

/// Zoom keys for images and PDFs: + / = zoom in, - zoom out, 0 back to the
/// fitted size. TRUE if the key was used.
///
/// # Safety
/// `app` is the AppData.
#[no_mangle]
pub unsafe extern "C" fn image_preview_zoom_key(app: *mut AppData, keyval: c_uint) -> gl::gboolean {
    if !zoomable(app) {
        return FALSE;
    }
    match keyval {
        KEY_PLUS | KEY_EQUAL | KEY_KP_ADD => set_zoom(app, preview_state_zoom(app) * 1.25),
        KEY_MINUS | KEY_KP_SUBTRACT => set_zoom(app, preview_state_zoom(app) / 1.25),
        KEY_0 | KEY_KP_0 => set_zoom(app, 1.0),
        _ => return FALSE,
    }
    TRUE
}

unsafe extern "C" fn on_preview_scroll(controller: *mut gtk::GtkEventControllerScroll, _dx: f64, dy: f64,
                                       data: *mut c_void) -> gl::gboolean {
    let app = data as *mut AppData;
    let state = gtk::gtk_event_controller_get_current_event_state(controller.cast());
    if state & gdk::GDK_CONTROL_MASK == 0 || !zoomable(app) || dy == 0.0 {
        return FALSE;
    }
    set_zoom(app, if dy < 0.0 { preview_state_zoom(app) * 1.25 } else { preview_state_zoom(app) / 1.25 });
    TRUE
}

// --- Copy Image (preview context menu) ---

unsafe extern "C" fn object_unref(object: *mut c_void) {
    gobject::g_object_unref(object.cast());
}

/// Worker: the whole image, upright, at its own size (capped)
unsafe extern "C" fn copy_image_thread_func(task: *mut gio::GTask, _source: *mut gobject::GObject,
                                            task_data: *mut c_void, _cancellable: *mut gio::GCancellable) {
    let texture = image_decode_whole(task_data as *const c_char);
    gio::g_task_return_pointer(task, texture.cast(), if texture.is_null() { None } else { Some(object_unref) });
}

unsafe extern "C" fn on_copy_image_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult,
                                         user_data: *mut c_void) {
    let app = user_data as *mut AppData;
    let texture = gio::g_task_propagate_pointer(res.cast(), null_mut()) as *mut gdk::GdkTexture;
    let name = gl::g_path_get_basename(gio::g_task_get_task_data(res.cast()) as *const c_char);
    let msg = if !texture.is_null() {
        gdk::gdk_clipboard_set_texture(gtk::gtk_widget_get_clipboard((*app).text_view), texture);
        gobject::g_object_unref(texture.cast());
        gl::g_strdup_printf(tr_static("Copied image “%s”"), name)
    } else {
        gl::g_strdup_printf(tr_static("Cannot copy image “%s”"), name)
    };
    app_notice(app, msg, FALSE);
    gl::g_free(msg.cast());
    gl::g_free(name.cast());
}

unsafe extern "C" fn on_copy_image(_action: *mut gio::GSimpleAction, _param: *mut gl::GVariant, data: *mut c_void) {
    let app = data as *mut AppData;
    let path = preview_state_path(app);
    if path.is_null() || preview_state_kind(app) != FILE_KIND_IMAGE {
        return;
    }
    let task = gio::g_task_new(null_mut(), null_mut(), Some(on_copy_image_ready), app.cast());
    gio::g_task_set_task_data(task, gl::g_strdup(path).cast(), Some(gl::g_free));
    gio::g_task_run_in_thread(task, Some(copy_image_thread_func));
    gobject::g_object_unref(task.cast());
}

/// Right click: the menu item shows only while an image is previewed
unsafe extern "C" fn on_preview_secondary_press(_gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: f64,
                                                _y: f64, data: *mut c_void) {
    let action = data as *mut gio::GSimpleAction;
    let app = gobject::g_object_get_data(action.cast(), c"app".as_ptr()) as *mut AppData;
    gio::g_simple_action_set_enabled(action, (!preview_state_path(app).is_null()
                                              && preview_state_kind(app) == FILE_KIND_IMAGE)
                                             as gl::gboolean);
}

unsafe fn connect(instance: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    gobject::g_signal_connect_data(instance.cast(), signal.as_ptr(),
                                   Some(std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler)), data,
                                   None, 0);
}

/// "Copy Image" in the preview context menu (shown while an image is
/// previewed): copies the whole image, upright, to the clipboard
///
/// # Safety
/// `app` is the AppData; text_view a GtkTextView.
#[no_mangle]
pub unsafe extern "C" fn image_preview_attach_menu(app: *mut AppData, text_view: *mut gtk::GtkWidget) {
    let group = gio::g_simple_action_group_new();
    let action = gio::g_simple_action_new(c"copy-image".as_ptr(), null());
    gobject::g_object_set_data(action.cast(), c"app".as_ptr(), app.cast());
    gio::g_simple_action_set_enabled(action, FALSE);
    connect(action.cast(), c"activate", on_copy_image as *const (), app.cast());
    gio::g_action_map_add_action(group.cast(), action.cast());
    gtk::gtk_widget_insert_action_group(text_view, c"image".as_ptr(), group.cast());
    gobject::g_object_unref(group.cast());

    let menu = gio::g_menu_new();
    let item = gio::g_menu_item_new(tr_static("Copy Image"), c"image.copy-image".as_ptr());
    gio::g_menu_item_set_attribute(item, c"hidden-when".as_ptr(), c"s".as_ptr(), c"action-disabled".as_ptr());
    gio::g_menu_append_item(menu, item);
    gobject::g_object_unref(item.cast());
    gtk::gtk_text_view_set_extra_menu(text_view.cast(), menu.cast());
    gobject::g_object_unref(menu.cast());

    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    gtk::gtk_event_controller_set_propagation_phase(click.cast(), gtk::GTK_PHASE_CAPTURE);
    connect(click.cast(), c"pressed", on_preview_secondary_press as *const (), action.cast());
    gtk::gtk_widget_add_controller(text_view, click.cast());
    gobject::g_object_unref(action.cast());
}

/// Ctrl+wheel over the preview zooms images and PDFs
///
/// # Safety
/// `app` is the AppData; text_view a widget.
#[no_mangle]
pub unsafe extern "C" fn image_preview_attach_zoom(app: *mut AppData, text_view: *mut gtk::GtkWidget) {
    let scroll = gtk::gtk_event_controller_scroll_new(gtk::GTK_EVENT_CONTROLLER_SCROLL_VERTICAL
                                                      | gtk::GTK_EVENT_CONTROLLER_SCROLL_DISCRETE);
    gtk::gtk_event_controller_set_propagation_phase(scroll, gtk::GTK_PHASE_CAPTURE);
    connect(scroll.cast(), c"scroll", on_preview_scroll as *const (), app.cast());
    gtk::gtk_widget_add_controller(text_view, scroll);
}

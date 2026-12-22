//! Image preview: fitted / 1:1 / zoomed, EXIF orientation and photo details
//! (see image_preview.rs); decoded by image_decode.

use crate::preview::preview_busy::preview_busy_stop;
use crate::preview::preview_doc_view::preview_doc_keep_top;
use crate::preview::preview_state::{preview_state_kind, preview_state_path, preview_state_raw, preview_state_set_zoom,
                                 preview_state_slides, preview_state_zoom};
use crate::search::search::search_forget_viewer_match;
use crate::core::app_events::{app_emit, notice};
use crate::core::app_types::{AppData, app_static, App};
use crate::gettext::tr;
use crate::glib::{printf, Arg};
use crate::media::animation::lookin_animation_new;
use crate::media::image_decode::{image_decode_async, image_decode_prefetch, image_decode_whole, ImageDecodeSize,
                                 ImageDecoded};
use crate::media::audio::new_preview_cancellable;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, ToGlibPtr};
use gtk4::prelude::*;
use crate::theme::icons::text_insert_file_icon_at;
use crate::theme::text_style::{apply_viewer_language, view_monospace, view_text_padding};
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use std::ffi::{c_int, c_uint, CStr};
use std::ptr::null;
use crate::core::app_events::APP_EVENT_PREVIEW_STALE;

/// Most zoom in / out, relative to the fitted size (image_preview.rs)
pub const PREVIEW_ZOOM_MIN: f64 = 0.1;
pub const PREVIEW_ZOOM_MAX: f64 = 8.0;
use crate::preview::preview_doc::PREVIEW_DOC_IMAGE_ZOOM_MAX;
use crate::theme::fonts::{FONT_SCALE_SMALL, FONT_SCALE_TITLE};
use crate::core::file_types::{FILE_KIND_IMAGE, FILE_KIND_PDF};

/// PangoWeight
use gtk4::pango::ffi::PANGO_WEIGHT_BOLD;

const FALSE: gl::gboolean = 0;

/// A preview waiting for its image
struct ImageRequest {
    app: App,
    name: Vec<u8>,
    cancellable: gtk4::gio::Cancellable, // the preview's
    size: ImageDecodeSize,
}

/// The preview's text view (borrowed: it may be floating in a test)
fn text_view(app: App) -> Borrowed<gtk4::TextView> {
    // SAFETY: app is the AppData with its text view (every caller's contract)
    unsafe { from_glib_borrow(app.text_view.ptr().cast::<gtk::GtkTextView>()) }
}

/// The preview's buffer
fn buffer_of(app: App) -> Borrowed<gtk4::TextBuffer> {
    // SAFETY: as text_view()
    unsafe { from_glib_borrow(app.buffer.ptr()) }
}

/// Whether c is the preview's current cancellable
fn is_current(app: App, c: &gtk4::gio::Cancellable) -> bool {
    crate::core::app_types::app_data(app).is_some_and(|a| a.preview_cancellable.ptr() == c.to_glib_none().0)
}

/// The preview's state (preview_state), read
struct State {
    path: Option<Vec<u8>>,
    kind: c_int,
    zoom: f64,
    slides: bool,
}

fn state(app: App) -> State {
    // SAFETY: as text_view(); the path a C string of the state or NULL
    unsafe {
        State { path: crate::glib::cstr(preview_state_path(app)).map(<[u8]>::to_vec), kind: preview_state_kind(app),
                zoom: preview_state_zoom(app), slides: preview_state_slides(app) != FALSE }
    }
}

fn state_zoom(app: App) -> f64 {
    state(app).zoom
}

/// How the preview shows an image now (zoom and box: those of the view)
fn preview_size(app: App, render_raw: bool, zoom: f64) -> ImageDecodeSize {
    ImageDecodeSize {
        render_raw,
        zoom: if zoom > 0.0 { zoom } else { 1.0 },
        box_w: text_view(app).width(),
        box_h: text_view(app).height(),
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
fn tag_create(buffer: &gtk4::TextBuffer, name: &CStr, props: &[(&'static CStr, Val)]) {
    let props: Vec<(&CStr, TagVal)> = props
        .iter()
        .map(|(n, v)| (*n, match v {
            Val::Int(i) => TagVal::I(*i),
            Val::Double(d) => TagVal::D(*d),
            Val::Str(s) => TagVal::S(s),
        }))
        .collect();
    text_tag_create(buffer, Some(name), false, &props);
}

fn has_tag(buffer: &gtk4::TextBuffer, name: &CStr) -> bool {
    buffer.tag_table().lookup(&name.to_string_lossy()).is_some()
}

fn ensure_image_tags(buffer: &gtk4::TextBuffer) {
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

fn on_image_preview_ready(rq: &ImageRequest, d: ImageDecoded) {
    let app = rq.app;
    if !is_current(app, &rq.cancellable) {
        return;
    }
    // SAFETY: the request's AppData
    unsafe {
        preview_busy_stop(app.as_raw()); // the picture is ready
        apply_viewer_language(app.as_raw(), null(), null());
    }
    let view = text_view(app);
    view_monospace(&*view, false);
    view.set_wrap_mode(gtk4::WrapMode::None);
    view_text_padding(&*view);
    if let Some(hadj) = view.hadjustment() {
        hadj.set_value(hadj.lower());
    }
    if let Some(vadj) = view.vadjustment() {
        vadj.set_value(vadj.lower());
    }

    let buffer = buffer_of(app);
    buffer.set_text("");
    search_forget_viewer_match(app.as_raw());

    if let Some(msg) = &d.error_msg {
        buffer.set_text(msg);
        return;
    }

    ensure_image_tags(&buffer);
    let mut iter = buffer.end_iter();
    buffer.insert_with_tags_by_name(&mut iter, "\n", &["img_center"]);

    text_insert_file_icon_at(&buffer, &mut iter, crate::glib::until_nul(&rq.name), false, Some("img_header"));
    let name = String::from_utf8_lossy(&rq.name);
    buffer.insert_with_tags_by_name(&mut iter, &format!("{name}\n"), &["img_header"]);

    let resized = d.orig_w != d.target_w || d.orig_h != d.target_h;
    let animated = if d.animation.is_some() { tr("  •  animated").to_string_lossy().into_owned() } else { String::new() };
    let mode_hint = if rq.size.zoom != 1.0 {
        String::from_utf8_lossy(&printf(&tr("  [%.0f %%, press 0 to fit]"),
                                        &[Arg::F(100.0 * d.target_w as f64 / d.orig_w as f64)]))
        .into_owned()
    } else if d.is_fitted {
        tr("  [fitted, press m for 1:1, + / - to zoom]").to_string_lossy().into_owned()
    } else if rq.size.render_raw && resized {
        tr("  [1:1 scale, press m to fit]").to_string_lossy().into_owned()
    } else {
        tr("  [1:1 scale]").to_string_lossy().into_owned()
    };
    let meta = format!("{}  •  {} × {} px  •  {}{}{}\n\n", d.fmt_upper.as_deref().unwrap_or("(null)"), d.orig_w,
                       d.orig_h, d.size_str.as_deref().unwrap_or("(null)"), animated, mode_hint);
    buffer.insert_with_tags_by_name(&mut iter, &meta, &["img_sub"]);

    let paintable: Option<gtk4::gdk::Paintable> = match d.animation {
        Some(frames) => Some(lookin_animation_new(frames)),
        None => d.texture.map(|t| t.upcast()),
    };
    if let Some(paintable) = paintable {
        buffer.insert_paintable(&mut iter, &paintable);
        let mut start_img = iter.clone();
        start_img.backward_char();
        buffer.apply_tag_by_name("img_center", &start_img, &iter);
    }

    buffer.insert_with_tags_by_name(&mut iter, "\n\n", &["img_center"]);
    for line in &d.details {
        buffer.insert_with_tags_by_name(&mut iter, &format!("{line}\n"), &["img_details"]);
    }
}

/// Render the image preview of a file (cancels the previous preview;
/// `app` the AppData with its text view)
pub fn render_image_preview(app: *mut AppData, name: &[u8], full: &[u8]) {
    let app = app_static(app);
    let cancellable = new_preview_cancellable(app.as_raw());

    // SAFETY: the AppData
    let raw = unsafe { preview_state_raw(app) } != FALSE;
    let rq = ImageRequest { app, name: name.to_vec(), cancellable: cancellable.clone(),
                            size: preview_size(app, raw, state_zoom(app)) };
    let size = rq.size;
    image_decode_async(full, name, &size, Some(&cancellable), move |d| on_image_preview_ready(&rq, d));
}

/// Decode these images ahead, at the size another file is first shown
/// (`app` the AppData)
pub fn image_preview_prefetch(app: *mut AppData, paths: &[&[u8]]) {
    let app = app_static(app);
    // Another file is shown fitted, at the zoom of 1 (show_selected_row())
    let size = preview_size(app, false, 1.0);
    image_decode_prefetch(paths, &size);
}

// --- Zoom ---

fn zoomable(app: App) -> bool {
    state(app).path.is_some()
        && (state(app).kind == FILE_KIND_IMAGE || state(app).kind == FILE_KIND_PDF || state(app).slides)
}

fn set_zoom(app: App, zoom: f64) {
    let max = if state(app).slides { PREVIEW_DOC_IMAGE_ZOOM_MAX } else { PREVIEW_ZOOM_MAX };
    // CLAMP(): the low bound wins when they cross, as in C
    let mut zoom = if zoom > max { max } else if zoom < PREVIEW_ZOOM_MIN { PREVIEW_ZOOM_MIN } else { zoom };
    if (zoom - 1.0).abs() < 0.01 {
        zoom = 1.0;
    }
    if zoom == state_zoom(app) {
        return;
    }
    if state(app).slides && crate::core::app_types::app_data(app).is_some_and(|a| !a.text_view.ptr().is_null()) {
        preview_doc_keep_top(&text_view(app), state(app).path.as_deref());
    }
    // SAFETY: the AppData
    unsafe {
        preview_state_set_zoom(app.as_raw(), zoom);
        app_emit(app.as_raw(), APP_EVENT_PREVIEW_STALE);
    }
}

/// Zoom keys for images and PDFs: + / = zoom in, - zoom out, 0 back to the
/// fitted size. True if the key was used (`app` the AppData).
pub fn image_preview_zoom_key(app: *mut AppData, keyval: c_uint) -> bool {
    let app = app_static(app);
    use gtk4::gdk::Key;
    if !zoomable(app) {
        return false;
    }
    use gtk4::glib::translate::IntoGlib;
    let is = |keys: &[Key]| keys.iter().any(|k| k.into_glib() == keyval);
    if is(&[Key::plus, Key::equal, Key::KP_Add]) {
        set_zoom(app, state_zoom(app) * 1.25);
    } else if is(&[Key::minus, Key::KP_Subtract]) {
        set_zoom(app, state_zoom(app) / 1.25);
    } else if is(&[Key::_0, Key::KP_0]) {
        set_zoom(app, 1.0);
    } else {
        return false;
    }
    true
}

fn on_preview_scroll(app: App, controller: &gtk4::EventControllerScroll, dy: f64)
                            -> gtk4::glib::Propagation {
    let state = controller.current_event_state();
    if !state.contains(gtk4::gdk::ModifierType::CONTROL_MASK) || !zoomable(app) || dy == 0.0 {
        return gtk4::glib::Propagation::Proceed;
    }
    set_zoom(app, if dy < 0.0 { state_zoom(app) * 1.25 } else { state_zoom(app) / 1.25 });
    gtk4::glib::Propagation::Stop
}

// --- Copy Image (preview context menu) ---

fn on_copy_image(app: App) {
    let Some(path) = state(app).path.filter(|_| state(app).kind == FILE_KIND_IMAGE) else { return };
    let name = crate::glib::basename(&path).to_vec();
    // Worker: the whole image, upright, at its own size (capped)
    let work = gtk4::gio::spawn_blocking(move || image_decode_whole(&path));
    gtk4::glib::MainContext::default().spawn_local(async move {
        let texture = work.await.ok().flatten();
        let msg = match texture {
            Some(texture) => {
                text_view(app).clipboard().set_texture(&texture);
                printf(&tr("Copied image “%s”"), &[Arg::S(&name)])
            }
            None => printf(&tr("Cannot copy image “%s”"), &[Arg::S(&name)]),
        };
        notice(app.as_raw(), Some(&msg), false);
    });
}

/// Whether an image is previewed (the menu item shows only then)
fn image_shown(app: App) -> bool {
    state(app).path.is_some() && state(app).kind == FILE_KIND_IMAGE
}

/// "Copy Image" in the preview context menu (shown while an image is
/// previewed): copies the whole image, upright, to the clipboard (`app`
/// the AppData)
pub fn image_preview_attach_menu(app: *mut AppData, view: &gtk4::TextView) {
    let app = app_static(app);
    let group = gtk4::gio::SimpleActionGroup::new();
    let action = gtk4::gio::SimpleAction::new("copy-image", None);
    action.set_enabled(false);
    action.connect_activate(move |_, _| on_copy_image(app));
    group.add_action(&action);
    view.insert_action_group("image", Some(&group));

    let menu = gtk4::gio::Menu::new();
    let item = gtk4::gio::MenuItem::new(Some(&tr("Copy Image").to_string_lossy()), Some("image.copy-image"));
    item.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
    menu.append_item(&item);
    view.set_extra_menu(Some(&menu));

    // Right click: the menu item shows only while an image is previewed
    let click = gtk4::GestureClick::new();
    click.set_button(gtk4::gdk::BUTTON_SECONDARY);
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    click.connect_pressed(gtk4::glib::clone!(#[weak] action, move |_, _, _, _| action.set_enabled(image_shown(app))));
    view.add_controller(click);
}

/// Ctrl+wheel over the preview zooms images and PDFs (`app` the AppData)
pub fn image_preview_attach_zoom(app: *mut AppData, view: &gtk4::Widget) {
    let app = app_static(app);
    let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL |
                                                  gtk4::EventControllerScrollFlags::DISCRETE);
    scroll.set_propagation_phase(gtk4::PropagationPhase::Capture);
    scroll.connect_scroll(move |controller, _dx, dy| on_preview_scroll(app, controller, dy));
    view.add_controller(scroll);
}

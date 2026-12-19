//! Icon buttons and labels from the GTK icon theme (theme/icons.rs).
//!
//! The icons are bundled in the binary (icons/, see icons/COPYING) so they
//! look the same, and render, on every system: some icon themes (e.g.
//! elementary-xfce) ship symbolic icons that GTK 4.22 draws invisible. If
//! SVG icons cannot be loaded at all (old GTK without librsvg), each name
//! falls back to the icon theme, then to an icon built into libgtk itself
//! (pre-rendered PNG).

use crate::glib::{cstr, cstring};
use crate::gtk_glue::adopt;
use crate::theme::file_type_icons::file_type_icon;
use crate::theme::palette::{palette_color, palette_lookup};
use gtk4::gdk;
use gtk4::glib;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::IntoGlibPtr;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdkffi;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;

extern "C" {
    fn g_log(domain: *const c_char, level: c_int, format: *const c_char, ...);
    fn gdk_pixbuf_get_formats() -> *mut gl::GSList;
    fn gdk_pixbuf_format_get_name(format: *mut c_void) -> *mut c_char;
}

const LOG_LEVEL_WARNING: c_int = gtk4::glib::ffi::G_LOG_LEVEL_WARNING as c_int;

/// Name used by callers, then the names tried in order (the last one is
/// built into GTK)
struct IconFallback {
    name: &'static str,
    fallbacks: &'static [&'static str],
}

const fn fb(name: &'static str, fallbacks: &'static [&'static str]) -> IconFallback {
    IconFallback { name, fallbacks }
}

/// Built into libgtk 4 (always available): folder, folder-new, bookmark-new,
/// edit-delete, user-trash, edit-clear-all, list-add, view-refresh,
/// view-reveal, pan-up, pan-down, network-server, network-workgroup,
/// window-close, go-next, document-open-recent, text-x-generic,
/// dialog-question, view-list, view-grid, system-run. Icons used directly
/// from that list need no entry here.
static FALLBACKS: &[IconFallback] = &[
    fb("user-bookmarks", &["bookmark-new"]),
    fb("document-new", &["text-x-generic"]),
    fb("document-edit", &["edit", "text-editor", "text-x-generic"]),
    fb("globe", &["web-browser", "network-workgroup"]),
    fb("network-transmit-receive", &["network-workgroup"]),
    fb("utilities-terminal", &["terminal", "system-run"]),
    fb("utilities-system-monitor", &["power-profile-performance", "system-run"]),
    fb("document-print-preview", &["text-x-generic"]),
    fb("view-dual", &["view-grid"]),
    fb("view-paged", &["view-list"]),
    fb("swap-horizontal", &["object-flip-horizontal", "view-dual"]),
    fb("edit-find", &["system-search"]),
    fb("applications-system", &["emblem-system", "system-run"]),
    fb("go-previous", &["pan-start", "pan-up"]),
    fb("go-home", &["user-home", "folder"]),
    fb("computer", &["network-server"]),
    fb("package-x-generic", &["folder"]),
    fb("drive-removable-media", &["drive-harddisk", "folder"]),
    fb("drive-optical", &["drive-harddisk", "folder"]),
    fb("folder-remote", &["network-server"]),
    fb("process-stop", &["window-close"]),
    fb("edit-undo", &["pan-start"]),
    fb("input-keyboard", &["preferences-desktop-keyboard", "text-x-generic"]),
    fb("alarm", &["preferences-system-time", "document-open-recent"]),
    // Canvas tools and text formatting
    fb("canvas-select", &["edit-select", "object-select"]),
    fb("canvas-rectangle", &["media-playback-stop"]),
    fb("canvas-diamond", &["media-playback-stop"]),
    fb("canvas-ellipse", &["media-record"]),
    fb("canvas-arrow", &["go-next"]),
    fb("canvas-line", &["list-remove"]),
    fb("canvas-table", &["view-grid"]),
    fb("canvas-align-left", &["view-grid"]),
    fb("canvas-align-center-h", &["view-grid"]),
    fb("canvas-align-right", &["view-grid"]),
    fb("canvas-align-top", &["view-grid"]),
    fb("canvas-align-middle-v", &["view-grid"]),
    fb("canvas-align-bottom", &["view-grid"]),
    fb("canvas-distribute-h", &["view-grid"]),
    fb("canvas-distribute-v", &["view-grid"]),
    fb("canvas-bring-front", &["pan-up"]),
    fb("canvas-bring-forward", &["pan-up"]),
    fb("canvas-send-backward", &["pan-down"]),
    fb("canvas-send-back", &["pan-down"]),
    fb("canvas-lock", &["view-grid"]),
    fb("canvas-unlock", &["view-grid"]),
    fb("canvas-group", &["view-grid"]),
    fb("canvas-ungroup", &["view-grid"]),
    fb("canvas-crop", &["view-grid"]),
    fb("cell-add-above", &["list-add"]),
    fb("cell-add-below", &["list-add"]),
    fb("cell-run-below", &["go-next"]),
    fb("cell-code", &["text-x-generic"]),
    fb("cell-markdown", &["text-x-generic"]),
    fb("canvas-row-add-above", &["list-add"]),
    fb("canvas-row-add-below", &["list-add"]),
    fb("canvas-row-delete", &["list-remove"]),
    fb("canvas-column-add-left", &["list-add"]),
    fb("canvas-column-add-right", &["list-add"]),
    fb("canvas-column-delete", &["list-remove"]),
    fb("insert-text", &["text-x-generic"]),
    fb("format-text-bold", &["text-x-generic"]),
    fb("format-text-italic", &["text-x-generic"]),
    fb("format-text-underline", &["text-x-generic"]),
    fb("format-text-strikethrough", &["text-x-generic"]),
    fb("format-text-rich", &["text-x-generic"]),
    fb("view-list-bullet", &["view-list"]),
    fb("view-list-ordered", &["view-list"]),
    fb("format-indent-less", &["go-previous"]),
    fb("format-indent-more", &["go-next"]),
    fb("format-justify-center", &["text-x-generic"]),
];

thread_local! {
    /// svg_supported(): -1 not known yet
    static SVG: Cell<i32> = const { Cell::new(-1) };
    /// The display the bundled icons were made visible to
    static REGISTERED: Cell<*mut gdkffi::GdkDisplay> = const { Cell::new(null_mut()) };
    /// The debug header printed
    static HEADER_DONE: Cell<bool> = const { Cell::new(false) };
    /// bundled_gicon() by bundled name
    static CACHE: RefCell<HashMap<Vec<u8>, glib::Object>> = RefCell::new(HashMap::new());
}

/// TRUE when gdk-pixbuf can load SVG (librsvg loader). Without it, the
/// bundled SVG icons are still "found" in the resource path but render as
/// missing images, so they must not be used.
fn svg_supported() -> bool {
    if SVG.get() < 0 {
        let mut found = 0;
        // SAFETY: a list of formats owned here, its names freed
        unsafe {
            let formats = gdk_pixbuf_get_formats();
            let mut l = formats;
            while !l.is_null() {
                let name = gdk_pixbuf_format_get_name((*l).data);
                if cstr(name) == Some(b"svg".as_slice()) {
                    found = 1;
                }
                gl::g_free(name.cast());
                l = (*l).next;
            }
            gl::g_slist_free(formats);
        }
        SVG.set(found);
    }
    SVG.get() == 1
}

fn theme_of(display: *mut gdkffi::GdkDisplay) -> *mut gtk::GtkIconTheme {
    // SAFETY: a live display
    unsafe { gtk::gtk_icon_theme_get_for_display(display) }
}

/// LOOKIN_DEBUG_ICONS=1: print how each icon is resolved (to diagnose
/// missing icons on a given system)
unsafe fn debug_print_icon(display: *mut gdkffi::GdkDisplay, requested: &[u8], icon: *mut gio::GIcon) {
    let theme = theme_of(display);
    if !HEADER_DONE.get() {
        HEADER_DONE.set(true);
        let svg = svg_supported();
        let theme_name = gtk::gtk_icon_theme_get_theme_name(theme);
        let name = cstr(theme_name).map_or(String::from("?"), |b| String::from_utf8_lossy(b).into_owned());
        eprint_glib(&format!(
            "[icons] GTK {}.{}.{}, icon theme \"{}\", SVG loader: {}\n",
            gtk::gtk_get_major_version(),
            gtk::gtk_get_minor_version(),
            gtk::gtk_get_micro_version(),
            name,
            if svg { "yes" } else { "NO" }
        ));
        gl::g_free(theme_name.cast());
    }
    let p = gtk::gtk_icon_theme_lookup_by_gicon(theme, icon, 16, 1, gtk::GTK_TEXT_DIR_LTR, 0);
    let file = if p.is_null() { null_mut() } else { gtk::gtk_icon_paintable_get_file(p) };
    let where_ = if file.is_null() {
        String::from("(none)")
    } else {
        let uri = gio::g_file_get_uri(file);
        let s = String::from_utf8_lossy(cstr(uri).unwrap_or_default()).into_owned();
        gl::g_free(uri.cast());
        s
    };
    eprint_glib(&format!("[icons] {:<26} -> {}\n", String::from_utf8_lossy(requested), where_));
    if !file.is_null() {
        gobject::g_object_unref(file.cast());
    }
    if !p.is_null() {
        gobject::g_object_unref(p.cast());
    }
}

/// g_printerr()
fn eprint_glib(text: &str) {
    let c = cstring(text.as_bytes());
    // SAFETY: a C string printed with "%s"
    unsafe { gl::g_printerr(c"%s".as_ptr(), c.as_ptr()) };
}

/// GThemedIcon for the bundled icon lookin-<name>-symbolic: the icon of
/// the icon set in use first (lookin-set-<name>-symbolic, drawn in the
/// text colour, or lookin-set-<name>, drawn as is, see icon_sets.rs), then
/// the bundled one. Names the set does not provide are skipped by GTK, so a
/// change of set only needs the icon theme to notify its images. The
/// symbolic name must come first: GTK prefers a later symbolic name to an
/// earlier plain one the theme lacks.
fn bundled_themed_icon(name: &[u8]) -> *mut gio::GIcon {
    let join = |a: &[u8], b: &[u8]| cstring(&[a, name, b].concat());
    let names = [join(b"lookin-set-", b"-symbolic"), join(b"lookin-set-", b""), join(b"lookin-", b"-symbolic")];
    let ptrs: Vec<*mut c_char> = names.iter().map(|n| n.as_ptr() as *mut c_char).collect();
    // SAFETY: three C strings, copied by GThemedIcon
    unsafe { gio::g_themed_icon_new_from_names(ptrs.as_ptr() as *mut *mut c_char, 3).cast() }
}

/// Make the icons bundled in the binary (icons/, prefix "lookin-") visible
/// to the icon theme of the display, once
fn register_bundled_icons(display: *mut gdkffi::GdkDisplay) {
    if !display.is_null() && display != REGISTERED.get() {
        // SAFETY: a live display
        unsafe { gtk::gtk_icon_theme_add_resource_path(theme_of(display), c"/org/lookin/icons".as_ptr()) };
        REGISTERED.set(display);
    }
}

fn has_icon(display: *mut gdkffi::GdkDisplay, name: &[u8]) -> bool {
    let c = cstring(name);
    // SAFETY: a live display, a C string
    unsafe { gtk::gtk_icon_theme_has_icon(theme_of(display), c.as_ptr()) != 0 }
}

/// New reference
fn themed_icon_with_fallbacks(icon_name: &[u8]) -> *mut gio::GIcon {
    // SAFETY: GDK calls on the main thread
    let display = unsafe { gdkffi::gdk_display_get_default() };
    register_bundled_icons(display);
    let debug = std::env::var_os("LOOKIN_DEBUG_ICONS").is_some();

    // 1. Bundled copy, requested alone: GTK searches every installed theme
    //    for all names of a GThemedIcon before the bundled resource path, so
    //    mixing it with theme names would let the theme win. Its unique
    //    "lookin-" name cannot match any theme. Only when SVG can be loaded.
    let bundled = [b"lookin-".as_slice(), icon_name, b"-symbolic"].concat();
    if !display.is_null() && svg_supported() && has_icon(display, &bundled) {
        let icon = bundled_themed_icon(icon_name);
        if debug {
            // SAFETY: a live display and icon
            unsafe { debug_print_icon(display, icon_name, icon) };
        }
        return icon;
    }

    // 2. Same name in the icon theme, then fallbacks ending with a GTK built-in
    let mut names = vec![cstring(&[icon_name, b"-symbolic"].concat())];
    if let Some(f) = FALLBACKS.iter().find(|f| f.name.as_bytes() == icon_name) {
        names.extend(f.fallbacks.iter().map(|n| cstring(&[n.as_bytes(), b"-symbolic"].concat())));
    }
    let ptrs: Vec<*mut c_char> = names.iter().map(|n| n.as_ptr() as *mut c_char).collect();
    // SAFETY: C strings copied by GThemedIcon
    let icon = unsafe { gio::g_themed_icon_new_from_names(ptrs.as_ptr() as *mut *mut c_char, ptrs.len() as c_int).cast::<gio::GIcon>() };

    // Report an icon that no name of the chain can provide (caught by make ui-test)
    // SAFETY: a live display and icon
    if !display.is_null() && unsafe { gtk::gtk_icon_theme_has_gicon(theme_of(display), icon) } == 0 {
        let m = cstring(
            format!("icons: no icon available for \"{}\" in the current icon theme", String::from_utf8_lossy(icon_name))
                .as_bytes(),
        );
        // SAFETY: a message printed with "%s"
        unsafe { g_log(null(), LOG_LEVEL_WARNING, c"%s".as_ptr(), m.as_ptr()) };
    }
    if !display.is_null() && debug {
        // SAFETY: a live display and icon
        unsafe { debug_print_icon(display, icon_name, icon) };
    }
    icon
}

/// The name a caller gave (NULL: empty)
unsafe fn name_of<'a>(p: *const c_char) -> &'a [u8] {
    cstr(p).unwrap_or_default()
}

/// A floating image of the icon
unsafe fn symbolic_image(icon_name: &[u8]) -> *mut gtk::GtkWidget {
    let icon = themed_icon_with_fallbacks(icon_name);
    let image = gtk::gtk_image_new_from_gicon(icon);
    gobject::g_object_unref(icon.cast());
    image
}

unsafe fn label_box(image: *mut gtk::GtkWidget, text: *const c_char, always: bool) -> *mut gtk::GtkWidget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_box_append(bx.cast(), image);
    if always || !text.is_null() {
        gtk::gtk_box_append(bx.cast(), gtk::gtk_label_new(text));
    }
    bx
}

/// Icon + text widget for notebook tab headers
///
/// # Safety
/// C strings (text may be NULL).
pub unsafe extern "C" fn icon_label_new(icon_name: *const c_char, text: *const c_char) -> *mut gtk::GtkWidget {
    adopt();
    label_box(symbolic_image(name_of(icon_name)), text, false)
}

/// Image of a theme icon
///
/// # Safety
/// A C string.
pub unsafe extern "C" fn icon_image_new(icon_name: *const c_char) -> *mut gtk::GtkWidget {
    adopt();
    symbolic_image(name_of(icon_name))
}

/// Image of a theme icon, as icon_image_new()
pub fn icon_image(icon_name: &std::ffi::CStr) -> gtk4::Widget {
    // SAFETY: a C string; the new image, floating, taken here
    unsafe { gtk4::glib::translate::from_glib_none(icon_image_new(icon_name.as_ptr())) }
}

/// Replace the content of a button with an icon followed by text (text may
/// be NULL). The content is updated in place when it has the same shape: a
/// new child under a still pointer would get the next click, which the
/// button would then miss.
///
/// # Safety
/// `button` is a GtkButton; C strings.
pub unsafe extern "C" fn icon_button_set_content(button: *mut gtk::GtkWidget, icon_name: *const c_char, text: *const c_char) {
    adopt();
    let is = |w: *mut gtk::GtkWidget, t: glib::ffi::GType| !w.is_null() && gobject::g_type_check_instance_is_a(w.cast(), t) != 0;
    let child = gtk::gtk_button_get_child(button.cast());
    let mut image = null_mut();
    let mut label = null_mut();
    if text.is_null() && is(child, gtk::gtk_image_get_type()) {
        image = child;
    } else if !text.is_null() && is(child, gtk::gtk_box_get_type()) {
        image = gtk::gtk_widget_get_first_child(child);
        label = gtk::gtk_widget_get_last_child(child);
        if !is(image, gtk::gtk_image_get_type()) || !is(label, gtk::gtk_label_get_type()) {
            image = null_mut();
        }
    }
    let name = name_of(icon_name);
    if image.is_null() {
        let content = if text.is_null() { symbolic_image(name) } else { label_box(symbolic_image(name), text, false) };
        gtk::gtk_button_set_child(button.cast(), content);
        return;
    }
    let icon = themed_icon_with_fallbacks(name);
    gtk::gtk_image_set_from_gicon(image.cast(), icon);
    gobject::g_object_unref(icon.cast());
    if !label.is_null() && cstr(gtk::gtk_label_get_text(label.cast())) != cstr(text) {
        gtk::gtk_label_set_text(label.cast(), text);
    }
}

/// Frameless, non-focusable icon-only button
///
/// # Safety
/// C strings (tooltip may be NULL).
pub unsafe extern "C" fn icon_button_new(icon_name: *const c_char, tooltip: *const c_char) -> *mut gtk::GtkWidget {
    adopt();
    let button = gtk::gtk_button_new();
    icon_button_set_content(button, icon_name, null());
    gtk::gtk_button_set_has_frame(button.cast(), 0);
    gtk::gtk_widget_set_focusable(button, 0);
    if !tooltip.is_null() {
        gtk::gtk_widget_set_tooltip_text(button, tooltip);
    }
    button
}

/// A frameless, non-focusable icon-only button, as icon_button_new()
pub fn icon_button(icon_name: &CStr, tooltip: Option<&CStr>) -> gtk4::Button {
    // SAFETY: C strings; the new button, floating, taken here
    unsafe {
        gtk4::glib::translate::from_glib_none(
            icon_button_new(icon_name.as_ptr(), tooltip.map_or(null(), CStr::as_ptr)).cast::<gtk::GtkButton>())
    }
}

/// The content of button: an icon and text, as icon_button_set_content()
pub fn icon_button_content(button: &gtk4::Button, icon_name: &CStr, text: Option<&CStr>) {
    use gtk4::glib::translate::ToGlibPtr;
    // SAFETY: a live button; C strings
    unsafe {
        icon_button_set_content(button.upcast_ref::<gtk4::Widget>().to_glib_none().0, icon_name.as_ptr(),
                                text.map_or(null(), CStr::as_ptr))
    }
}

/// Bundled icon lookin-<bundled>-symbolic, cached by name (borrowed).
/// Without SVG support, fallback-symbolic (an icon built into GTK).
fn bundled_gicon(bundled: &[u8], fallback: &[u8]) -> *mut gio::GIcon {
    if let Some(icon) = CACHE.with_borrow(|c| c.get(bundled).map(|o| o.as_ptr())) {
        return icon.cast();
    }
    // SAFETY: GDK calls on the main thread
    let display = unsafe { gdkffi::gdk_display_get_default() };
    register_bundled_icons(display);
    let name = [b"lookin-".as_slice(), bundled, b"-symbolic"].concat();
    let gicon = if !display.is_null() && svg_supported() && has_icon(display, &name) {
        bundled_themed_icon(bundled)
    } else {
        let f = cstring(&[fallback, b"-symbolic"].concat());
        // SAFETY: a C string
        unsafe { gio::g_themed_icon_new(f.as_ptr()).cast() }
    };
    // SAFETY: a new reference, kept by the cache
    let object: glib::Object = unsafe { glib::translate::from_glib_full(gicon as *mut gobject::GObject) };
    CACHE.with_borrow_mut(|c| c.insert(bundled.to_vec(), object));
    gicon
}

/// Glyph of a file-type icon (lookin-ft-<icon>)
fn file_type_gicon(icon: &[u8], is_dir: bool) -> *mut gio::GIcon {
    bundled_gicon(&[b"ft-".as_slice(), icon].concat(), if is_dir { b"folder" } else { b"text-x-generic" })
}

const FT_CLASS: &CStr = c"ft-class";

/// Show gicon in image, coloured by the CSS class ft-<color> (theme.c)
unsafe fn set_coloured_image(image: *mut gtk::GtkWidget, gicon: *mut gio::GIcon, color: &[u8]) {
    if gtk::gtk_image_get_gicon(image.cast()) != gicon {
        gtk::gtk_image_set_from_gicon(image.cast(), gicon);
    }
    let cls = [b"ft-".as_slice(), color].concat();
    let old = gobject::g_object_get_data(image.cast(), FT_CLASS.as_ptr()) as *const c_char;
    if cstr(old) == Some(cls.as_slice()) {
        return;
    }
    if !old.is_null() {
        gtk::gtk_widget_remove_css_class(image, old);
    }
    let c = cstring(&cls);
    gtk::gtk_widget_add_css_class(image, c.as_ptr());
    gobject::g_object_set_data_full(image.cast(), FT_CLASS.as_ptr(), gl::g_strdup(c.as_ptr()).cast(), Some(gl::g_free));
}

/// An image showing the glyph of a file or directory name in its colour
///
/// # Safety
/// None.
pub unsafe extern "C" fn file_type_image_new() -> *mut gtk::GtkWidget {
    adopt();
    let image = gtk::gtk_image_new();
    gtk::gtk_widget_add_css_class(image, c"file-type-icon".as_ptr());
    image
}

/// # Safety
/// `image` is a GtkImage; name a C string.
pub unsafe extern "C" fn file_type_image_set(image: *mut gtk::GtkWidget, name: *const c_char, is_dir: c_int) {
    adopt();
    let ft = file_type_icon(name_of(name), is_dir != 0);
    set_coloured_image(image, file_type_gicon(ft.icon.as_bytes(), is_dir != 0), ft.color.as_bytes());
}

/// An image showing the glyph of a file name, as file_type_image_new()
pub fn file_type_image() -> gtk4::Image {
    // SAFETY: the new image, floating, taken here
    unsafe { gtk4::glib::translate::from_glib_none(file_type_image_new().cast::<gtk::GtkImage>()) }
}

/// The glyph of name in image, as file_type_image_set()
pub fn file_type_image_update(image: &gtk4::Image, name: &std::ffi::CStr, is_dir: bool) {
    use gtk4::glib::translate::ToGlibPtr;
    // SAFETY: a live GtkImage; a C string
    unsafe {
        file_type_image_set(image.upcast_ref::<gtk4::Widget>().to_glib_none().0, name.as_ptr(), is_dir as c_int)
    }
}

/// Glyph, bundled icon (lookin-<bundled>-symbolic), file-type icon colour
/// (palette role icon_<color>), fallback built into GTK
struct RowGlyph {
    glyph: &'static str,
    bundled: &'static str,
    color: &'static str,
    fallback: &'static str,
}

const fn rg(glyph: &'static str, bundled: &'static str, color: &'static str, fallback: &'static str) -> RowGlyph {
    RowGlyph { glyph, bundled, color, fallback }
}

/// Seti glyphs where Seti has one, current Adwaita symbolic icons otherwise
static ROW_GLYPHS: &[RowGlyph] = &[
    rg("folder", "ft-folder", "grey_light", "folder"),
    rg("notebook", "ft-notebook", "grey_light", "folder"),
    rg("trash", "user-trash", "grey_light", "user-trash"),
    rg("remote", "network-server", "grey_light", "network-server"),
    rg("remote-connected", "network-server", "green", "network-server"),
    rg("computer", "computer", "grey_light", "network-server"),
    rg("computer-running", "computer", "green", "network-server"),
    rg("container", "package-x-generic", "grey_light", "folder"),
    rg("container-running", "package-x-generic", "green", "folder"),
    rg("drive-removable", "drive-removable-media", "grey_light", "folder"),
    rg("drive-optical", "drive-optical", "grey_light", "folder"),
    rg("folder-remote", "folder-remote", "grey_light", "network-server"),
    rg("link", "ft-html", "blue", "text-x-generic"),
    rg("missing", "dialog-warning", "yellow", "dialog-question"),
    rg("home", "go-home", "grey_light", "folder"),
    rg("root", "drive-harddisk", "grey_light", "folder"),
    rg("canvas", "applications-graphics", "purple", "text-x-generic"),
    rg("image", "ft-image", "purple", "text-x-generic"),
    rg("note", "dialog-information", "blue", "dialog-question"),
    rg("tip", "dialog-information", "green", "dialog-question"),
    rg("important", "starred", "purple", "dialog-question"),
    rg("warning", "dialog-warning", "yellow", "dialog-question"),
    rg("caution", "dialog-error", "red", "dialog-question"),
    rg("author", "avatar-default", "grey_light", "text-x-generic"),
    rg("description", "document-edit", "grey_light", "text-x-generic"),
    rg("attachment", "mail-attachment", "grey_light", "text-x-generic"),
    rg("unknown", "ft-default", "white", "text-x-generic"),
];

/// Bundled icon (borrowed) and colour of a glyph: one of ROW_GLYPHS, else a
/// bundled Adwaita icon by its name (notebook icons) in grey, else "unknown"
fn glyph_gicon(glyph: Option<&[u8]>) -> (*mut gio::GIcon, &'static str) {
    if let Some(g) = ROW_GLYPHS.iter().find(|g| Some(g.glyph.as_bytes()) == glyph) {
        return (bundled_gicon(g.bundled.as_bytes(), g.fallback.as_bytes()), g.color);
    }
    if let Some(glyph) = glyph.filter(|g| exists(Some(g))) {
        return (bundled_gicon(glyph, b"text-x-generic"), "grey_light");
    }
    let g = &ROW_GLYPHS[ROW_GLYPHS.len() - 1];
    (bundled_gicon(g.bundled.as_bytes(), g.fallback.as_bytes()), g.color)
}

fn exists(glyph: Option<&[u8]>) -> bool {
    if ROW_GLYPHS.iter().any(|g| Some(g.glyph.as_bytes()) == glyph) {
        return true;
    }
    let Some(glyph) = glyph.filter(|g| !g.is_empty() && !g.contains(&b'/')) else { return false };
    let path = cstring(&[b"/org/lookin/icons/scalable/actions/lookin-".as_slice(), glyph, b"-symbolic.svg"].concat());
    // SAFETY: a C string, NULL outputs
    unsafe { gio::g_resources_get_info(path.as_ptr(), 0, null_mut(), null_mut(), null_mut()) != 0 }
}

/// TRUE when glyph is a name glyph_image_set() knows
///
/// # Safety
/// NULL or a C string.
pub unsafe extern "C" fn glyph_exists(glyph: *const c_char) -> c_int {
    exists(cstr(glyph)) as c_int
}

/// # Safety
/// `image` is a GtkImage; glyph NULL or a C string.
pub unsafe extern "C" fn glyph_image_set(image: *mut gtk::GtkWidget, glyph: *const c_char) {
    adopt();
    let (gicon, color) = glyph_gicon(cstr(glyph));
    set_coloured_image(image, gicon, color.as_bytes());
}

/// # Safety
/// NULL or a C string.
pub unsafe extern "C" fn glyph_image_new(glyph: *const c_char) -> *mut gtk::GtkWidget {
    let image = file_type_image_new();
    glyph_image_set(image, glyph);
    image
}

/// Glyph + text widget (tab headers, titles)
///
/// # Safety
/// C strings (text may be NULL).
pub unsafe extern "C" fn glyph_label_new(glyph: *const c_char, text: *const c_char) -> *mut gtk::GtkWidget {
    label_box(glyph_image_new(glyph), text, false)
}

/// The file-type icon of name in an icon + text widget; the label is the
/// box's last child
///
/// # Safety
/// C strings.
pub unsafe extern "C" fn file_type_label_new(name: *const c_char, text: *const c_char) -> *mut gtk::GtkWidget {
    let image = file_type_image_new();
    file_type_image_set(image, name, 0);
    label_box(image, text, true)
}

// GtkIconPaintable drawn with one colour: a text view draws paintables
// without CSS, so the symbolic glyph gets its colour here

const FILE_TYPE_PAINTABLE_SIZE: i32 = 16;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct FileTypePaintable {
        pub icon: RefCell<Option<gtk4::IconPaintable>>,
        pub color: Cell<[f32; 4]>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FileTypePaintable {
        const NAME: &'static str = "FileTypePaintable";
        type Type = super::FileTypePaintable;
        type ParentType = glib::Object;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for FileTypePaintable {}

    impl PaintableImpl for FileTypePaintable {
        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let Some(icon) = self.icon.borrow().clone() else { return };
            let [red, green, blue, alpha] = self.color.get();
            let color = gdkffi::GdkRGBA { red, green, blue, alpha };
            // SAFETY: a live icon paintable and snapshot, one colour
            unsafe {
                gtk::gtk_symbolic_paintable_snapshot_symbolic(
                    icon.as_ptr().cast(),
                    snapshot.as_ptr().cast(),
                    width,
                    height,
                    &color,
                    1,
                );
            }
        }

        fn intrinsic_width(&self) -> i32 {
            FILE_TYPE_PAINTABLE_SIZE
        }

        fn intrinsic_height(&self) -> i32 {
            FILE_TYPE_PAINTABLE_SIZE
        }

        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::SIZE | gdk::PaintableFlags::CONTENTS
        }
    }
}

glib::wrapper! {
    pub struct FileTypePaintable(ObjectSubclass<imp::FileTypePaintable>) @implements gdk::Paintable;
}

/// gicon drawn in the palette's current icon_<color> (new reference)
fn coloured_paintable(gicon: *mut gio::GIcon, color: &[u8]) -> *mut gdkffi::GdkPaintable {
    let p: FileTypePaintable = glib::Object::new();
    // SAFETY: GDK calls on the main thread; a live icon
    unsafe {
        let display = gdkffi::gdk_display_get_default();
        if !display.is_null() {
            // Scale 2: sharp on HiDPI screens, scaled down elsewhere
            let icon = gtk::gtk_icon_theme_lookup_by_gicon(
                theme_of(display),
                gicon,
                FILE_TYPE_PAINTABLE_SIZE,
                2,
                gtk::GTK_TEXT_DIR_NONE,
                0,
            );
            *p.imp().icon.borrow_mut() = Some(glib::translate::from_glib_full(icon));
        }
        let role_name = [b"icon_".as_slice(), color].concat();
        let role = palette_lookup(&role_name).unwrap_or(crate::theme::palette::PAL_FG) as c_int;
        let mut rgba = gdkffi::GdkRGBA { red: 0.0, green: 0.0, blue: 0.0, alpha: 0.0 };
        if gdkffi::gdk_rgba_parse(&mut rgba, palette_color(role).as_ptr()) == 0 {
            rgba = gdkffi::GdkRGBA { red: 0.5, green: 0.5, blue: 0.5, alpha: 1.0 };
        }
        p.imp().color.set([rgba.red, rgba.green, rgba.blue, rgba.alpha]);
        p.upcast::<gdk::Paintable>().into_glib_ptr()
    }
}

/// The file-type icon of name as a 16 px paintable (new reference)
///
/// # Safety
/// A C string.
pub unsafe extern "C" fn file_type_paintable(name: *const c_char, is_dir: c_int) -> *mut gdkffi::GdkPaintable {
    adopt();
    let ft = file_type_icon(name_of(name), is_dir != 0);
    coloured_paintable(file_type_gicon(ft.icon.as_bytes(), is_dir != 0), ft.color.as_bytes())
}

/// # Safety
/// NULL or a C string.
pub unsafe extern "C" fn glyph_paintable(glyph: *const c_char) -> *mut gdkffi::GdkPaintable {
    adopt();
    let (gicon, color) = glyph_gicon(cstr(glyph));
    coloured_paintable(gicon, color.as_bytes())
}

/// glyph_paintable() for safe callers
pub fn glyph_paintable_new(glyph: Option<&[u8]>) -> gdk::Paintable {
    let c = glyph.map(cstring);
    // SAFETY: NULL or a C string; the paintable is a new reference
    unsafe { glib::translate::from_glib_full(glyph_paintable(c.as_ref().map_or(null(), |c| c.as_ptr()))) }
}

/// paintable at it, then a space, all with tag (NULL for none): a tag that
/// sets paragraph properties must cover the paragraph's first character
unsafe fn insert_paintable(
    buffer: *mut gtk::GtkTextBuffer,
    it: *mut gtk::GtkTextIter,
    paintable: *mut gdkffi::GdkPaintable,
    tag: *const c_char,
) {
    let start = gtk::gtk_text_buffer_create_mark(buffer, null(), it, 1);
    gtk::gtk_text_buffer_insert_paintable(buffer, it, paintable);
    gtk::gtk_text_buffer_insert(buffer, it, c" ".as_ptr(), -1);
    if !tag.is_null() {
        let mut from = std::mem::MaybeUninit::<gtk::GtkTextIter>::uninit();
        gtk::gtk_text_buffer_get_iter_at_mark(buffer, from.as_mut_ptr(), start);
        gtk::gtk_text_buffer_apply_tag_by_name(buffer, tag, from.as_ptr(), it);
    }
    gtk::gtk_text_buffer_delete_mark(buffer, start);
    gobject::g_object_unref(paintable.cast());
}

/// # Safety
/// A text buffer, an iter of it; C strings (tag may be NULL).
pub unsafe extern "C" fn text_insert_glyph(
    buffer: *mut gtk::GtkTextBuffer,
    it: *mut gtk::GtkTextIter,
    glyph: *const c_char,
    tag: *const c_char,
) {
    insert_paintable(buffer, it, glyph_paintable(glyph), tag);
}

/// # Safety
/// A text buffer, an iter of it; C strings (tag may be NULL).
pub unsafe extern "C" fn text_insert_file_icon(
    buffer: *mut gtk::GtkTextBuffer,
    it: *mut gtk::GtkTextIter,
    name: *const c_char,
    is_dir: c_int,
    tag: *const c_char,
) {
    insert_paintable(buffer, it, file_type_paintable(name, is_dir), tag);
}


/// insert_paintable() for safe callers
fn insert_paintable_at(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, paintable: &gdk::Paintable, tag: Option<&str>) {
    let start = buffer.create_mark(None, it, true);
    buffer.insert_paintable(it, paintable);
    buffer.insert(it, " ");
    if let Some(tag) = tag {
        buffer.apply_tag_by_name(tag, &buffer.iter_at_mark(&start), it);
    }
    buffer.delete_mark(&start);
}

/// text_insert_glyph() for safe callers: glyph at it, then a space, all
/// with tag
pub fn text_insert_glyph_at(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, glyph: &[u8], tag: Option<&str>) {
    insert_paintable_at(buffer, it, &glyph_paintable_new(Some(glyph)), tag);
}

/// text_insert_file_icon() for safe callers: the file-type icon of name at
/// it, then a space, all with tag
pub fn text_insert_file_icon_at(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, name: &[u8], is_dir: bool,
                                tag: Option<&str>) {
    let name = cstring(name);
    // SAFETY: a C string; the paintable is a new reference
    let paintable: gdk::Paintable = unsafe { glib::translate::from_glib_full(file_type_paintable(name.as_ptr(), is_dir as c_int)) };
    insert_paintable_at(buffer, it, &paintable, tag);
}

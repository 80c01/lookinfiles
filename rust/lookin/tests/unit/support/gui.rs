//! Walking, poking and drawing a widget tree with gtk4-rs objects, for the
//! suites of widget modules: the widgets of a type below another one, the
//! texts, a key or a click sent to a controller, a window to map a widget
//! in, what a widget drew. The widgets are taken by value or by reference;
//! what a function looks for must be there (the case fails), unless it
//! returns an Option.

use gtk4::glib::object::ObjectExt;
use gtk4::glib::value::ToValue;
use gtk4::prelude::*;
use gtk4::{gdk, EventController, EventControllerKey, GestureClick, Label, Widget, Window};
use std::time::Duration;

// --- The tree ---

/// w as a T
#[track_caller]
pub fn to<T: IsA<Widget>>(w: impl AsRef<Widget>) -> T {
    let w = w.as_ref();
    w.clone().downcast().unwrap_or_else(|w| panic!("a {} instead of a {}", w.type_(), T::static_type()))
}

/// w is a T
pub fn is<T: IsA<Widget>>(w: impl AsRef<Widget>) -> bool {
    w.as_ref().is::<T>()
}

/// The children of w, in order
pub fn children(w: impl AsRef<Widget>) -> Vec<Widget> {
    std::iter::successors(w.as_ref().first_child(), |c| c.next_sibling()).collect()
}

/// The child n of w
#[track_caller]
pub fn child(w: impl AsRef<Widget>, n: usize) -> Widget {
    children(w).into_iter().nth(n).expect("a child")
}

/// The first child of w
#[track_caller]
pub fn first(w: impl AsRef<Widget>) -> Widget {
    w.as_ref().first_child().expect("a child")
}

/// The last child of w
#[track_caller]
pub fn last(w: impl AsRef<Widget>) -> Widget {
    w.as_ref().last_child().expect("a child")
}

/// The sibling after w
#[track_caller]
pub fn next(w: impl AsRef<Widget>) -> Widget {
    w.as_ref().next_sibling().expect("a sibling")
}

/// The parent of w
#[track_caller]
pub fn parent(w: impl AsRef<Widget>) -> Widget {
    w.as_ref().parent().expect("a parent")
}

/// w, then every widget below it, depth first
pub fn all(w: impl AsRef<Widget>) -> Vec<Widget> {
    let mut out = vec![w.as_ref().clone()];
    for c in children(w) {
        out.extend(all(c));
    }
    out
}

/// The widgets of type T in w and below, depth first
pub fn all_of<T: IsA<Widget>>(w: impl AsRef<Widget>) -> Vec<T> {
    all(w).into_iter().filter_map(|w| w.downcast().ok()).collect()
}

/// The first T in w and below
pub fn find<T: IsA<Widget>>(w: impl AsRef<Widget>) -> Option<T> {
    all_of(w).into_iter().next()
}

/// The T number n in w and below
#[track_caller]
pub fn nth<T: IsA<Widget>>(w: impl AsRef<Widget>, n: usize) -> T {
    all_of(w).into_iter().nth(n).unwrap_or_else(|| panic!("{} number {n}", T::static_type()))
}

/// The widget named name in w and below
pub fn named(w: impl AsRef<Widget>, name: &str) -> Option<Widget> {
    all(w).into_iter().find(|w| w.widget_name() == name)
}

/// The label showing text in w and below
pub fn find_label(w: impl AsRef<Widget>, text: &str) -> Option<Widget> {
    all_of::<Label>(w).into_iter().find(|l| l.text() == text).map(|l| l.upcast())
}

/// The ancestor of w (or w) of type T
pub fn ancestor<T: IsA<Widget>>(w: impl AsRef<Widget>) -> Option<T> {
    w.as_ref().ancestor(T::static_type()).and_downcast()
}

/// a and b are the same object
pub fn same(a: &impl IsA<gtk4::glib::Object>, b: &impl IsA<gtk4::glib::Object>) -> bool {
    a.upcast_ref::<gtk4::glib::Object>() == b.upcast_ref::<gtk4::glib::Object>()
}

// --- What a widget shows ---

/// The text of a label
#[track_caller]
pub fn label_text(w: impl AsRef<Widget>) -> String {
    to::<Label>(w).text().into()
}

/// The tooltip of w
pub fn tooltip(w: impl AsRef<Widget>) -> Option<String> {
    w.as_ref().tooltip_text().map(Into::into)
}

/// w has the CSS class
pub fn has_class(w: impl AsRef<Widget>, class: &str) -> bool {
    w.as_ref().has_css_class(class)
}

/// The `visible` property of w (its ancestors may be hidden)
pub fn visible(w: impl AsRef<Widget>) -> bool {
    w.as_ref().get_visible()
}

/// The `sensitive` property of w (its ancestors may not be)
pub fn sensitive(w: impl AsRef<Widget>) -> bool {
    w.as_ref().get_sensitive()
}

/// query-tooltip at a point: the widget has something to show there
pub fn tooltip_at(w: impl AsRef<Widget>, x: i32, y: i32) -> bool {
    query_tooltip(w.as_ref(), x, y, false)
}

/// As tooltip_at(), asked from the keyboard
pub fn keyboard_tooltip_at(w: impl AsRef<Widget>, x: i32, y: i32) -> bool {
    query_tooltip(w.as_ref(), x, y, true)
}

fn query_tooltip(w: &Widget, x: i32, y: i32, keyboard: bool) -> bool {
    let tip = gtk4::glib::Object::with_type(gtk4::Tooltip::static_type());
    w.emit_by_name("query-tooltip", &[&x, &y, &keyboard, &tip])
}

// --- Events ---

/// Emit a signal without arguments nor return value ("clicked",
/// "activate"...)
pub fn emit(o: &impl IsA<gtk4::glib::Object>, signal: &str) {
    o.emit_by_name::<()>(signal, &[]);
}

/// Click a button
#[track_caller]
pub fn click(w: impl AsRef<Widget>) {
    to::<gtk4::Button>(w).emit_clicked();
}

/// The controllers of w of type T, the last added first
pub fn controllers<T: IsA<EventController> + IsA<gtk4::glib::Object>>(w: impl AsRef<Widget>) -> Vec<T> {
    let list = w.as_ref().observe_controllers();
    (0..list.n_items()).filter_map(|i| list.item(i).and_downcast()).collect()
}

/// The first controller of type T added to w
#[track_caller]
pub fn controller<T: IsA<EventController> + IsA<gtk4::glib::Object>>(w: impl AsRef<Widget>) -> T {
    controllers(w).pop().unwrap_or_else(|| panic!("no {}", T::static_type()))
}

/// The first click gesture of a mouse button (0: any) added to w
#[track_caller]
pub fn click_of(w: impl AsRef<Widget>, button: i32) -> GestureClick {
    controllers::<GestureClick>(w)
        .into_iter()
        .rfind(|c| button == 0 || c.button() == button as u32)
        .expect("a click gesture")
}

/// The key of a GDK_KEY_* number
pub fn key_of(keyval: i32) -> gdk::Key {
    // SAFETY: any number is a key value
    unsafe { gtk4::glib::translate::from_glib(keyval as u32) }
}

/// key-pressed on a key controller: the key was handled
pub fn key_to(keys: &EventControllerKey, keyval: i32, mods: u32) -> bool {
    let mods = gdk::ModifierType::from_bits_retain(mods);
    keys.emit_by_name("key-pressed", &[&(keyval as u32), &0u32, &mods])
}

/// A key through the key controllers of w, up to the one that handles it
pub fn key(w: impl AsRef<Widget>, keyval: i32, mods: u32) -> bool {
    controllers::<EventControllerKey>(w).iter().any(|k| key_to(k, keyval, mods))
}

/// key-pressed sent to the key controllers of w that run before its own
/// keys (the capture phase), as GTK does: until one takes it
pub fn capture_key(w: impl AsRef<Widget>, keyval: i32, mods: u32) -> bool {
    let keys = controllers::<EventControllerKey>(w);
    keys.iter().filter(|k| k.propagation_phase() == gtk4::PropagationPhase::Capture).any(|k| key_to(k, keyval, mods))
}

/// The widget of win with the focus
pub fn focus(win: &Window) -> Option<Widget> {
    gtk4::prelude::GtkWindowExt::focus(win)
}

/// The focus of win is on w or in it
pub fn focus_in(win: &Window, w: impl AsRef<Widget>) -> bool {
    let w = w.as_ref();
    focus(win).is_some_and(|f| f == *w || f.is_ancestor(w))
}

/// pressed on a click gesture
pub fn press(click: &GestureClick, n: i32, x: f64, y: f64) {
    click.emit_by_name::<()>("pressed", &[&n, &x, &y]);
}

/// released on a click gesture
pub fn release(click: &GestureClick, n: i32, x: f64, y: f64) {
    click.emit_by_name::<()>("released", &[&n, &x, &y]);
}

/// A property of an object
pub fn prop<V: for<'b> gtk4::glib::value::FromValue<'b> + 'static>(o: &impl IsA<gtk4::glib::Object>, name: &str) -> V {
    o.property(name)
}

/// Run f with the handlers of o for a signal and its detail ("notify",
/// "title"; "": none) blocked
pub fn blocked(o: &impl IsA<gtk4::glib::Object>, signal: &str, detail: &str, f: impl FnOnce()) {
    use gtk4::glib::gobject_ffi::{g_signal_handlers_block_matched, g_signal_handlers_unblock_matched};
    use gtk4::glib::gobject_ffi::{G_SIGNAL_MATCH_DETAIL, G_SIGNAL_MATCH_ID};
    use gtk4::glib::translate::IntoGlib;
    use std::ptr::null_mut;
    let id = gtk4::glib::subclass::signal::SignalId::lookup(signal, o.as_ref().type_()).expect("a signal").into_glib();
    let detail = if detail.is_empty() { 0 } else { gtk4::glib::Quark::from_str(detail).into_glib() };
    let (o, mask) = (o.as_ref().as_ptr(), G_SIGNAL_MATCH_ID | G_SIGNAL_MATCH_DETAIL);
    // SAFETY: a live object; its handlers blocked, then unblocked as many times
    unsafe { g_signal_handlers_block_matched(o, mask, id, detail, null_mut(), null_mut(), null_mut()) };
    f();
    // SAFETY: as above
    unsafe { g_signal_handlers_unblock_matched(o, mask, id, detail, null_mut(), null_mut(), null_mut()) };
}

/// The text w's clipboard holds, put there by this program
pub fn clipboard_text(w: &impl IsA<Widget>) -> Option<String> {
    let content = w.as_ref().clipboard().content()?;
    content.value(gtk4::glib::Type::STRING).ok()?.get().ok()
}

/// A list of files, as a drop gives it
pub fn file_list(paths: &[&std::path::Path]) -> gtk4::glib::Value {
    let files: Vec<_> = paths.iter().map(gtk4::gio::File::for_path).collect();
    gdk::FileList::from_array(&files).to_value()
}

// --- Windows, drawings ---

/// A window of the test holding w, presented and mapped (`win.destroy()` at
/// the end of the case)
#[track_caller]
pub fn window(w: impl AsRef<Widget>) -> Window {
    let (win, w) = (Window::new(), w.as_ref());
    win.set_child(Some(w));
    win.present();
    super::wait_for(Duration::from_secs(2), || w.is_mapped());
    assert!(w.is_mapped());
    win
}

/// Whether the window is on a monitor (popovers need one)
pub fn has_monitor(win: &Window) -> bool {
    win.surface().is_some_and(|s| WidgetExt::display(win).monitor_at_surface(&s).is_some())
}

/// Wait for the window's monitor, where a popover is placed: a fresh X server
/// (CI) may report it late, and GDK then fails a monitor assertion
pub fn wait_monitor(win: &Window) {
    super::wait_for(Duration::from_secs(3), || has_monitor(win));
}

/// What w (mapped) last drew, after two frames, as an image surface of its
/// size
pub fn render(w: impl AsRef<Widget>) -> gtk4::cairo::ImageSurface {
    let w = w.as_ref();
    let frames = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = frames.clone();
    let id = w.add_tick_callback(move |_, _| {
        count.set(count.get() + 1);
        gtk4::glib::ControlFlow::Continue
    });
    super::wait_for(Duration::from_secs(1), || frames.get() >= 2);
    id.remove();
    draw(w)
}

/// What w draws now, without waiting for a frame
pub fn draw(w: impl AsRef<Widget>) -> gtk4::cairo::ImageSurface {
    let w = w.as_ref();
    let (width, height) = (w.width().max(1), w.height().max(1));
    let snapshot = gtk4::Snapshot::new();
    gtk4::WidgetPaintable::new(Some(w)).snapshot(&snapshot, width as f64, height as f64);
    let surface = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, width, height).expect("surface");
    if let Some(node) = snapshot.to_node() {
        node.draw(&gtk4::cairo::Context::new(&surface).expect("cairo context"));
    }
    surface.flush();
    surface
}

/// The pixel (x, y) of an ARGB32 surface: 0xAARRGGBB (premultiplied)
pub fn surface_pixel(s: &gtk4::cairo::ImageSurface, x: i32, y: i32) -> u32 {
    let at = (y * s.stride() + 4 * x) as usize;
    let mut pixel = 0;
    s.with_data(|d| pixel = u32::from_ne_bytes(d[at..at + 4].try_into().unwrap())).expect("the pixels");
    pixel
}

/// A label with this text or markup in w and below
pub fn has_label(w: impl AsRef<Widget>, label: &str) -> bool {
    all_of::<Label>(w).iter().any(|l| l.label() == label)
}

/// The text of a buffer, its hidden characters included or not
pub fn buffer_text(b: &impl IsA<gtk4::TextBuffer>, hidden: bool) -> String {
    b.text(&b.start_iter(), &b.end_iter(), hidden).into()
}

/// The names of the tags at a character offset, by priority
pub fn tags_at(b: &impl IsA<gtk4::TextBuffer>, offset: i32) -> Vec<String> {
    b.iter_at_offset(offset).tags().iter().map(|t| t.name().map_or(String::new(), Into::into)).collect()
}

/// The strings of a GtkStringList (or of a model of GtkStringObjects)
pub fn strings(model: &impl IsA<gtk4::gio::ListModel>) -> Vec<String> {
    (0..model.n_items())
        .map(|i| model.item(i).and_downcast::<gtk4::StringObject>().expect("a string").string().into())
        .collect()
}

/// The texture p draws at w x h (scaled or not)
pub fn texture_drawn(p: &impl IsA<gdk::Paintable>, w: f64, h: f64) -> gdk::Texture {
    let snapshot = gtk4::Snapshot::new();
    p.snapshot(&snapshot, w, h);
    let node = snapshot.to_node().expect("something drawn");
    match node.downcast_ref::<gtk4::gsk::TextureScaleNode>() {
        Some(scaled) => scaled.texture(),
        None => node.downcast_ref::<gtk4::gsk::TextureNode>().expect("a texture").texture(),
    }
}

/// The pixel at x, y of a texture: blue, green, red, alpha
pub fn texture_pixel(t: &gdk::Texture, x: usize, y: usize) -> [u8; 4] {
    let stride = t.width() as usize * 4;
    let mut data = vec![0u8; stride * t.height() as usize];
    t.download(&mut data, stride);
    let at = y * stride + x * 4;
    [data[at], data[at + 1], data[at + 2], data[at + 3]]
}

/// A new pixbuf of one colour (0xRRGGBBAA)
pub fn pixbuf(w: i32, h: i32, alpha: bool, rgba: u32) -> gtk4::gdk_pixbuf::Pixbuf {
    use gtk4::gdk_pixbuf::{Colorspace, Pixbuf};
    let pix = Pixbuf::new(Colorspace::Rgb, alpha, 8, w, h).expect("a pixbuf");
    pix.fill(rgba);
    pix
}

/// The text of a Pango markup, its tags taken off
pub fn markup_text(markup: &str) -> String {
    gtk4::pango::parse_markup(markup, '\0').expect("valid markup").1.to_string()
}

/// A PDF file drawn in a cairo context, its pages w × h points
/// (cairo::PdfSurface is behind a feature of the crate left out here)
pub fn pdf_surface(path: impl AsRef<std::path::Path>, w: f64, h: f64) -> gtk4::cairo::Surface {
    use gtk4::cairo::{ffi::cairo_surface_t, Surface};
    extern "C" {
        fn cairo_pdf_surface_create(filename: *const std::ffi::c_char, w: f64, h: f64) -> *mut cairo_surface_t;
    }
    let path = super::cstr(path.as_ref().to_str().expect("UTF-8"));
    // SAFETY: a C string; cairo is linked; the new surface is handed over
    unsafe { Surface::from_raw_full(cairo_pdf_surface_create(path.as_ptr(), w, h)) }.expect("a surface")
}

//! Seams for the unit tests (rust/lookin/tests/unit): a library function a
//! test replaces, where the C tests linked a wrap (`-Wl,--wrap=`). The
//! unit tests are one binary, so a wrap would change the function for every
//! suite; a hook changes it for the suite that sets it, in its own process.
//!
//! A hook is unset in the program: the call goes to the library. The code
//! calls the function of this module instead of the library's, e.g.
//! `test_hooks::g_volume_monitor_get()`; a test sets the hook with
//! `test_hooks::VOLUME_MONITOR_GET.set(Some(fake))`.

use std::ffi::c_void;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicPtr, Ordering};

/// A function a test may put in place of a library one: F is a function
/// pointer type
pub struct Hook<F: Copy> {
    f: AtomicPtr<()>,
    _type: PhantomData<F>,
}

impl<F: Copy> Hook<F> {
    pub const fn new() -> Self {
        Hook { f: AtomicPtr::new(std::ptr::null_mut()), _type: PhantomData }
    }

    /// Put f in place (None: the library's again)
    pub fn set(&self, f: Option<F>) {
        assert_eq!(std::mem::size_of::<F>(), std::mem::size_of::<*mut ()>(), "a hook holds a function pointer");
        // SAFETY: F is a function pointer (checked size), stored as a pointer
        let p = f.map_or(std::ptr::null_mut(), |f| unsafe { std::mem::transmute_copy::<F, *mut ()>(&f) });
        self.f.store(p, Ordering::SeqCst);
    }

    /// The function put in place, if any
    pub fn get(&self) -> Option<F> {
        let p = self.f.load(Ordering::SeqCst);
        // SAFETY: p was stored by set() from an F
        (!p.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut (), F>(&p) })
    }
}

impl<F: Copy> Default for Hook<F> {
    fn default() -> Self {
        Self::new()
    }
}

extern "C" {
    #[link_name = "g_volume_monitor_get"]
    fn real_g_volume_monitor_get() -> *mut c_void;
}

/// The volume monitor (a new reference): local_machine and disk_volumes;
/// the tests give fake disks (tests/unit/support/fake_volumes.rs)
pub static VOLUME_MONITOR_GET: Hook<unsafe fn() -> *mut c_void> = Hook::new();

/// # Safety
/// As g_volume_monitor_get()
pub unsafe fn g_volume_monitor_get() -> *mut c_void {
    match VOLUME_MONITOR_GET.get() {
        Some(f) => unsafe { f() },
        None => unsafe { real_g_volume_monitor_get() },
    }
}

extern "C" {
    #[link_name = "gtk_gesture_set_state"]
    fn real_gtk_gesture_set_state(gesture: *mut c_void, state: i32) -> i32;
}

/// The state set on a gesture: canvas_menu claims its right click; the
/// test of canvas_menu records it (a press made by hand has no sequence)
pub static GESTURE_SET_STATE: Hook<unsafe fn(*mut c_void, i32) -> i32> = Hook::new();

/// # Safety
/// As gtk_gesture_set_state()
pub unsafe fn gtk_gesture_set_state(gesture: *mut c_void, state: i32) -> i32 {
    match GESTURE_SET_STATE.get() {
        Some(f) => unsafe { f(gesture, state) },
        None => unsafe { real_gtk_gesture_set_state(gesture, state) },
    }
}

/// gtk_gesture_set_state() of a gesture, through the hook
pub fn gesture_set_state(gesture: &impl gtk4::prelude::IsA<gtk4::Gesture>, state: gtk4::EventSequenceState) -> bool {
    use gtk4::glib::translate::{IntoGlib, ToGlibPtr};
    let g: &gtk4::Gesture = gesture.as_ref();
    let ptr: *mut gtk4::ffi::GtkGesture = g.to_glib_none().0;
    // SAFETY: a live gesture and a state of the enum
    unsafe { gtk_gesture_set_state(ptr.cast(), state.into_glib()) != 0 }
}

extern "C" {
    #[link_name = "g_app_info_launch_default_for_uri"]
    fn real_g_app_info_launch_default_for_uri(uri: *const std::ffi::c_char, context: *mut c_void,
                                              error: *mut *mut c_void) -> i32;
}

/// The default application opened on a URI: bookmarks_menu opens a link
/// with it; the test of bookmarks records the call
pub static APP_INFO_LAUNCH_DEFAULT_FOR_URI: Hook<
    unsafe fn(*const std::ffi::c_char, *mut c_void, *mut *mut c_void) -> i32,
> = Hook::new();

/// # Safety
/// As g_app_info_launch_default_for_uri()
pub unsafe fn g_app_info_launch_default_for_uri(uri: *const std::ffi::c_char, context: *mut c_void,
                                                error: *mut *mut c_void) -> i32 {
    match APP_INFO_LAUNCH_DEFAULT_FOR_URI.get() {
        Some(f) => unsafe { f(uri, context, error) },
        None => unsafe { real_g_app_info_launch_default_for_uri(uri, context, error) },
    }
}

extern "C" {
    #[link_name = "gtk_label_set_text"]
    fn real_gtk_label_set_text(label: *mut c_void, text: *const std::ffi::c_char);
}

/// The text of a message label of the editor modes (message_str(),
/// emacs_echo(), vim's echo): the tests log the messages
pub static LABEL_SET_TEXT: Hook<unsafe fn(*mut c_void, *const std::ffi::c_char)> = Hook::new();

/// # Safety
/// As gtk_label_set_text()
pub unsafe fn gtk_label_set_text(label: *mut c_void, text: *const std::ffi::c_char) {
    match LABEL_SET_TEXT.get() {
        Some(f) => unsafe { f(label, text) },
        None => unsafe { real_gtk_label_set_text(label, text) },
    }
}

/// gtk_label_set_text() through the LABEL_SET_TEXT hook, of a label
pub fn label_set_text(label: &gtk4::Label, text: &str) {
    let text = crate::glib::cstring(text.as_bytes());
    // SAFETY: a live label, a C string
    unsafe { gtk_label_set_text(gtk4::glib::object::ObjectType::as_ptr(label).cast(), text.as_ptr()) }
}

/// editor_fold's built-in scan in a worker thread: started (false), its
/// result handed over (true); the test of editor_fold counts them
pub static FOLD_SCAN: Hook<fn(bool)> = Hook::new();

/// Tell the FOLD_SCAN hook, if any
pub fn fold_scan_event(done: bool) {
    if let Some(f) = FOLD_SCAN.get() {
        f(done);
    }
}

extern "C" {
    #[link_name = "gtk_uri_launcher_launch"]
    fn real_gtk_uri_launcher_launch(launcher: *mut c_void, parent: *mut c_void, cancellable: *mut c_void,
                                    callback: *mut c_void, data: *mut c_void);
}

/// A URI launched (callback a GAsyncReadyCallback passed as a pointer):
/// editor_org's links and browser's addresses not for a tab; the tests
/// of editor_org and browser log them
pub static URI_LAUNCHER_LAUNCH: Hook<unsafe fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void, *mut c_void)> =
    Hook::new();

/// # Safety
/// As gtk_uri_launcher_launch(), callback NULL or a GAsyncReadyCallback
pub unsafe fn gtk_uri_launcher_launch(launcher: *mut c_void, parent: *mut c_void, cancellable: *mut c_void,
                                      callback: *mut c_void, data: *mut c_void) {
    match URI_LAUNCHER_LAUNCH.get() {
        Some(f) => unsafe { f(launcher, parent, cancellable, callback, data) },
        None => unsafe { real_gtk_uri_launcher_launch(launcher, parent, cancellable, callback, data) },
    }
}

/// Open uri with the default application (gtk_uri_launcher_launch(), no
/// answer asked), through the URI_LAUNCHER_LAUNCH hook
pub fn launch_uri(uri: &str, parent: Option<&gtk4::Window>) {
    use gtk4::glib::object::ObjectType;
    let launcher = gtk4::UriLauncher::new(uri);
    let parent = parent.map_or(std::ptr::null_mut(), |w| w.as_ptr().cast());
    // SAFETY: a live launcher, its parent NULL or a live window
    unsafe {
        gtk_uri_launcher_launch(launcher.as_ptr().cast(), parent, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
    }
}

extern "C" {
    #[link_name = "g_date_time_new_now_local"]
    fn real_g_date_time_new_now_local() -> *mut crate::glib::GDateTime;
}

/// The local time now (a new GDateTime): editor_org's dates and clocks;
/// the test of editor_org gives a fixed time
pub static DATE_TIME_NEW_NOW_LOCAL: Hook<unsafe fn() -> *mut c_void> = Hook::new();

/// # Safety
/// As g_date_time_new_now_local()
pub unsafe fn g_date_time_new_now_local() -> *mut c_void {
    match DATE_TIME_NEW_NOW_LOCAL.get() {
        Some(f) => unsafe { f() },
        None => unsafe { real_g_date_time_new_now_local().cast() },
    }
}

/// g_date_time_new_now_local() through its hook, as a DateTime
pub fn now_local() -> Option<gtk4::glib::DateTime> {
    // SAFETY: a new GDateTime or NULL, handed over
    unsafe { gtk4::glib::translate::from_glib_full(g_date_time_new_now_local().cast::<gtk4::glib::ffi::GDateTime>()) }
}

extern "C" {
    #[link_name = "gtk_event_controller_get_current_event_state"]
    fn real_gtk_event_controller_get_current_event_state(controller: *mut gtk4::ffi::GtkEventController) -> gtk4::gdk::ffi::GdkModifierType;
}

/// The modifiers of the event a controller handles: latex_sync's Ctrl+Click
/// on the preview; the test gives the keys held
pub static EVENT_CONTROLLER_STATE: Hook<unsafe fn(*mut gtk4::ffi::GtkEventController) -> gtk4::gdk::ffi::GdkModifierType> = Hook::new();

/// # Safety
/// As gtk_event_controller_get_current_event_state()
pub unsafe fn gtk_event_controller_get_current_event_state(
    controller: *mut gtk4::ffi::GtkEventController,
) -> gtk4::gdk::ffi::GdkModifierType {
    match EVENT_CONTROLLER_STATE.get() {
        Some(f) => unsafe { f(controller) },
        None => unsafe { real_gtk_event_controller_get_current_event_state(controller) },
    }
}

extern "C" {
    #[link_name = "gtk_window_fullscreen"]
    fn real_gtk_window_fullscreen(window: *mut c_void);
    #[link_name = "gtk_window_unfullscreen"]
    fn real_gtk_window_unfullscreen(window: *mut c_void);
    #[link_name = "gtk_window_is_fullscreen"]
    fn real_gtk_window_is_fullscreen(window: *mut c_void) -> i32;
}

/// A window made fullscreen, or not, and asked whether it is: the panels'
/// toggle_fullscreen (the f key); the test of explorer_keys keeps the
/// state itself (a window manager may not answer under Xvfb)
pub static WINDOW_FULLSCREEN: Hook<unsafe fn(*mut c_void)> = Hook::new();
pub static WINDOW_UNFULLSCREEN: Hook<unsafe fn(*mut c_void)> = Hook::new();
pub static WINDOW_IS_FULLSCREEN: Hook<unsafe fn(*mut c_void) -> i32> = Hook::new();

/// # Safety
/// As gtk_window_fullscreen()
pub unsafe fn gtk_window_fullscreen(window: *mut c_void) {
    match WINDOW_FULLSCREEN.get() {
        Some(f) => unsafe { f(window) },
        None => unsafe { real_gtk_window_fullscreen(window) },
    }
}

/// # Safety
/// As gtk_window_unfullscreen()
pub unsafe fn gtk_window_unfullscreen(window: *mut c_void) {
    match WINDOW_UNFULLSCREEN.get() {
        Some(f) => unsafe { f(window) },
        None => unsafe { real_gtk_window_unfullscreen(window) },
    }
}

/// # Safety
/// As gtk_window_is_fullscreen()
pub unsafe fn gtk_window_is_fullscreen(window: *mut c_void) -> i32 {
    match WINDOW_IS_FULLSCREEN.get() {
        Some(f) => unsafe { f(window) },
        None => unsafe { real_gtk_window_is_fullscreen(window) },
    }
}

extern "C" {
    #[link_name = "gtk_file_launcher_launch"]
    fn real_gtk_file_launcher_launch(launcher: *mut c_void, parent: *mut c_void, cancellable: *mut c_void,
                                     callback: gtk4::gio::ffi::GAsyncReadyCallback, data: *mut c_void);
    #[link_name = "gtk_file_launcher_launch_finish"]
    fn real_gtk_file_launcher_launch_finish(launcher: *mut c_void, result: *mut c_void,
                                            error: *mut *mut c_void) -> i32;
}

/// The default application opened on a file, and its answer: files_menu's
/// Open With Default App; the test of files_menu records the file and
/// answers itself (done, dismissed, no application)
pub static FILE_LAUNCHER_LAUNCH: Hook<
    unsafe fn(*mut c_void, *mut c_void, *mut c_void, gtk4::gio::ffi::GAsyncReadyCallback, *mut c_void),
> = Hook::new();
pub static FILE_LAUNCHER_LAUNCH_FINISH: Hook<unsafe fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32> =
    Hook::new();

/// # Safety
/// As gtk_file_launcher_launch()
pub unsafe fn gtk_file_launcher_launch(launcher: *mut c_void, parent: *mut c_void, cancellable: *mut c_void,
                                       callback: gtk4::gio::ffi::GAsyncReadyCallback, data: *mut c_void) {
    match FILE_LAUNCHER_LAUNCH.get() {
        Some(f) => unsafe { f(launcher, parent, cancellable, callback, data) },
        None => unsafe { real_gtk_file_launcher_launch(launcher, parent, cancellable, callback, data) },
    }
}

/// # Safety
/// As gtk_file_launcher_launch_finish()
pub unsafe fn gtk_file_launcher_launch_finish(launcher: *mut c_void, result: *mut c_void,
                                              error: *mut *mut c_void) -> i32 {
    match FILE_LAUNCHER_LAUNCH_FINISH.get() {
        Some(f) => unsafe { f(launcher, result, error) },
        None => unsafe { real_gtk_file_launcher_launch_finish(launcher, result, error) },
    }
}

extern "C" {
    #[link_name = "gtk_gesture_single_get_current_button"]
    fn real_gtk_gesture_single_get_current_button(gesture: *mut c_void) -> u32;
}

/// The button of a click gesture: the back / forward buttons of files_menu
/// and of browser tabs; the tests give the button pressed (a press emitted by hand has none)
pub static GESTURE_SINGLE_GET_CURRENT_BUTTON: Hook<unsafe fn(*mut c_void) -> u32> = Hook::new();

/// # Safety
/// As gtk_gesture_single_get_current_button()
pub unsafe fn gtk_gesture_single_get_current_button(gesture: *mut c_void) -> u32 {
    match GESTURE_SINGLE_GET_CURRENT_BUTTON.get() {
        Some(f) => unsafe { f(gesture) },
        None => unsafe { real_gtk_gesture_single_get_current_button(gesture) },
    }
}

/// The button of a click gesture, through its hook
pub fn click_button(gesture: &gtk4::GestureClick) -> u32 {
    use gtk4::glib::object::ObjectType;
    // SAFETY: a live gesture
    unsafe { gtk_gesture_single_get_current_button(gesture.as_ptr().cast()) }
}

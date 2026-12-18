//! Text view styling shared by the viewer, editor and preview renderers
//! (theme/text_style.rs): the Dark+ GtkSourceView scheme, the panel
//! background, monospace and the syntax language.

use crate::core::app_types::AppData;
use crate::core::file_types::file_extension;
use crate::glib::cstr;
use gtk4::ffi as gtk;
use std::cell::Cell;
#[cfg(have_gsv)]
use std::ffi::c_void;
use std::ffi::{c_char, c_int, CStr};
use crate::theme::theme::theme_add_css;

/// PREVIEW_TEXT_PADDING_X, _Y and TEXT_SCROLLBAR_CLEARANCE of app_types.rs
const PADDING_X: c_int = 10;
const PADDING_Y: c_int = 6;
const SCROLLBAR_CLEARANCE: c_int = 14;

thread_local! {
    /// The display the #viewer rule was added for
    static STYLED_DISPLAY: Cell<*mut gtk4::gdk::ffi::GdkDisplay> = const { Cell::new(std::ptr::null_mut()) };
}

/// Preview panel background (palette bg_view) and text padding
///
/// # Safety
/// `view` is a widget.
pub unsafe extern "C" fn apply_viewer_background(view: *mut gtk::GtkWidget) {
    gtk::gtk_widget_set_name(view, c"viewer".as_ptr());
    // The rule targets #viewer only: one provider for the display is enough
    let display = gtk::gtk_widget_get_display(view);
    if display != STYLED_DISPLAY.get() {
        theme_add_css(c"#viewer text { background-color: @bg_view; }".as_ptr());
        STYLED_DISPLAY.set(display);
    }
}

/// Monospace font toggle for a GtkTextView
///
/// # Safety
/// `view` is NULL or a GtkTextView.
pub unsafe extern "C" fn set_view_monospace(view: *mut gtk::GtkWidget, monospace: c_int) {
    if view.is_null() {
        return;
    }
    if monospace != 0 {
        gtk::gtk_widget_add_css_class(view, c"code-font".as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class(view, c"code-font".as_ptr());
    }
    gtk::gtk_text_view_set_monospace(view as *mut gtk::GtkTextView, monospace);
}

/// Standard text padding of the preview text view
///
/// # Safety
/// `view` is a GtkTextView.
pub unsafe extern "C" fn set_view_text_padding(view: *mut gtk::GtkWidget) {
    let v = view as *mut gtk::GtkTextView;
    gtk::gtk_text_view_set_left_margin(v, PADDING_X);
    gtk::gtk_text_view_set_right_margin(v, PADDING_X + SCROLLBAR_CLEARANCE);
    gtk::gtk_text_view_set_top_margin(v, PADDING_Y);
    gtk::gtk_text_view_set_bottom_margin(v, PADDING_Y + SCROLLBAR_CLEARANCE);
}

/// Extensions of source code
const CODE_EXTENSIONS: &[&str] = &[
    "c", "h", "cc", "cpp", "cxx", "hpp", "hh", "hxx", "py", "pyw", "pyx", "rs", "go", "java", "kt", "kts", "scala", "cs", "fs",
    "vb", "swift", "m", "mm", "js", "mjs", "cjs", "ts", "tsx", "jsx", "vue", "svelte", "css", "scss", "sass", "less", "html",
    "htm", "xml", "svg", "json", "yaml", "yml", "toml", "ini", "cfg", "conf", "sh", "bash", "zsh", "fish", "bat", "cmd", "ps1",
    "rb", "pl", "pm", "php", "lua", "r", "tcl", "awk", "sed", "sql", "s", "asm", "diff", "patch", "cmake", "mk", "log",
];

/// Names of source files without a code extension
const CODE_NAMES: &[&str] = &["Makefile", "makefile", "CMakeLists.txt", "meson.build", "Dockerfile", "dockerfile"];

/// TRUE if the name of a text file looks like source code (extension list,
/// then GtkSourceView guess)
///
/// # Safety
/// `name` is NULL or a C string.
pub unsafe extern "C" fn is_code_file(name: *const c_char) -> c_int {
    let Some(n) = cstr(name) else { return 0 };
    let ext = CStr::from_ptr(file_extension(name)).to_bytes();
    if !ext.is_empty() && CODE_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e.as_bytes())) {
        return 1;
    }
    if CODE_NAMES.iter().any(|e| n.eq_ignore_ascii_case(e.as_bytes())) {
        return 1;
    }
    #[cfg(have_gsv)]
    if !gsv::guess(name, std::ptr::null()).is_null() {
        return 1;
    }
    0
}

/// Set the syntax highlighting language of the right-pane buffer
/// (app->buffer) from a file name and, if known, its content type. NULL
/// name: no highlighting. Returns TRUE if a language was found.
///
/// # Safety
/// `app` is the AppData; name and content_type NULL or C strings.
pub unsafe extern "C" fn apply_viewer_language(app: *mut AppData, name: *const c_char, content_type: *const c_char) -> c_int {
    #[cfg(have_gsv)]
    {
        let lang = if name.is_null() { std::ptr::null_mut() } else { gsv::guess(name, content_type) };
        let buffer = (*app).buffer as *mut c_void;
        if gsv::is_source_buffer(buffer) {
            gsv::gtk_source_buffer_set_language(buffer, lang);
            gsv::gtk_source_buffer_set_highlight_syntax(buffer, !lang.is_null() as c_int);
        }
        !lang.is_null() as c_int
    }
    #[cfg(not(have_gsv))]
    {
        let _ = (app, name, content_type);
        0
    }
}

/// Set the highlighting language of an editor buffer: the Org-mode language
/// when org is TRUE, else the language guessed from the file name (never
/// the Org-mode one)
///
/// # Safety
/// `buffer` is NULL or a GtkTextBuffer; name NULL or a C string.
pub unsafe extern "C" fn apply_buffer_language(buffer: *mut gtk::GtkTextBuffer, name: *const c_char, org: c_int) {
    #[cfg(have_gsv)]
    {
        let buffer = buffer as *mut c_void;
        if !gsv::is_source_buffer(buffer) {
            return;
        }
        let mgr = gsv::gtk_source_language_manager_get_default();
        let mut lang = std::ptr::null_mut();
        if org != 0 {
            lang = gsv::gtk_source_language_manager_get_language(mgr, c"org".as_ptr());
        } else if !name.is_null() {
            lang = gsv::guess(name, std::ptr::null());
            if !lang.is_null() && cstr(gsv::gtk_source_language_get_id(lang)) == Some(b"org") {
                lang = std::ptr::null_mut();
            }
        }
        if gsv::gtk_source_buffer_get_language(buffer) != lang {
            gsv::gtk_source_buffer_set_language(buffer, lang);
        }
        gsv::gtk_source_buffer_set_highlight_syntax(buffer, !lang.is_null() as c_int);
    }
    #[cfg(not(have_gsv))]
    {
        let _ = (buffer, name, org);
    }
}

#[cfg(have_gsv)]
pub use gsv::{apply_vscode_scheme, highlighted_code_buffer, text_style_refresh_scheme};

#[cfg(have_gsv)]
mod gsv {
    use super::*;
    use gtk4::glib::gobject_ffi as gobject;
    use crate::glib::cstring;
    use crate::theme::palette;
    use std::cell::RefCell;
    use std::ptr::null_mut;

    extern "C" {
        pub fn gtk_source_buffer_get_type() -> gtk4::glib::ffi::GType;
        pub fn gtk_source_buffer_set_language(buffer: *mut c_void, language: *mut c_void);
        pub fn gtk_source_buffer_get_language(buffer: *mut c_void) -> *mut c_void;
        pub fn gtk_source_buffer_set_highlight_syntax(buffer: *mut c_void, highlight: c_int);
        pub fn gtk_source_buffer_set_style_scheme(buffer: *mut c_void, scheme: *mut c_void);
        pub fn gtk_source_language_manager_get_default() -> *mut c_void;
        pub fn gtk_source_language_manager_guess_language(mgr: *mut c_void, name: *const c_char, ctype: *const c_char) -> *mut c_void;
        pub fn gtk_source_language_manager_get_language(mgr: *mut c_void, id: *const c_char) -> *mut c_void;
        pub fn gtk_source_language_get_id(language: *mut c_void) -> *const c_char;
        fn gtk_source_style_scheme_manager_get_default() -> *mut c_void;
        fn gtk_source_style_scheme_manager_append_search_path(mgr: *mut c_void, path: *const c_char);
        fn gtk_source_style_scheme_manager_force_rescan(mgr: *mut c_void);
        fn gtk_source_style_scheme_manager_get_scheme(mgr: *mut c_void, id: *const c_char) -> *mut c_void;
        fn g_content_type_guess(name: *const c_char, data: *const u8, size: usize, uncertain: *mut c_int) -> *mut c_char;
        fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
        fn g_mkdir_with_parents(path: *const c_char, mode: c_int) -> c_int;
        fn g_printerr(format: *const c_char, ...);
        fn g_file_set_contents(name: *const c_char, contents: *const c_char, len: isize, error: *mut *mut c_void) -> c_int;
    }

    /// GTK_SOURCE_IS_BUFFER()
    pub unsafe fn is_source_buffer(buffer: *mut c_void) -> bool {
        !buffer.is_null() && gobject::g_type_check_instance_is_a(buffer as *mut gobject::GTypeInstance, gtk_source_buffer_get_type()) != 0
    }

    /// The language guessed from a name and a content type (guessed from
    /// the name when NULL)
    pub unsafe fn guess(name: *const c_char, content_type: *const c_char) -> *mut c_void {
        let mgr = gtk_source_language_manager_get_default();
        if !content_type.is_null() {
            return gtk_source_language_manager_guess_language(mgr, name, content_type);
        }
        let ctype = g_content_type_guess(name, std::ptr::null(), 0, null_mut());
        let lang = gtk_source_language_manager_guess_language(mgr, name, ctype);
        crate::glib::g_free(ctype.cast());
        lang
    }

    /// GtkSourceView style scheme; @role tokens are palette colours
    const VSCODE_SCHEME_XML: &str = include_str!("vscode_scheme.xml");

    struct State {
        /// The scheme, written from the palette to the cache folder; NULL
        /// until first used and after a theme change (owned by the manager)
        scheme: *mut c_void,
        dark: bool,
        search_path_added: bool,
        /// Buffers using it (weak references)
        buffers: Vec<*mut gobject::GObject>,
    }

    thread_local! {
        static STATE: RefCell<State> =
            const { RefCell::new(State { scheme: std::ptr::null_mut(), dark: true, search_path_added: false, buffers: Vec::new() }) };
    }

    unsafe fn load_scheme() -> *mut c_void {
        let cached = STATE.with(|s| s.borrow().scheme);
        if !cached.is_null() {
            return cached;
        }
        let mgr = gtk_source_style_scheme_manager_get_default();
        let cache = crate::glib::strdup(&crate::glib::path_bytes(&crate::core::app_paths::app_cache_path()));
        let dir = g_build_filename(cache, c"scheme".as_ptr(), std::ptr::null::<c_char>());
        crate::glib::g_free(cache.cast());
        if g_mkdir_with_parents(dir, 0o755) != 0 {
            crate::glib::g_free(dir.cast());
            return std::ptr::null_mut();
        }
        let path = g_build_filename(dir, c"vscode-dark.xml".as_ptr(), std::ptr::null::<c_char>());
        let mut xml = palette::expand(VSCODE_SCHEME_XML.as_bytes());
        if !STATE.with(|s| s.borrow().dark) {
            // Styles the scheme does not set come from GtkSourceView's light scheme
            xml = replace_first(&xml, b"parent-scheme=\"Adwaita-dark\"", b"parent-scheme=\"Adwaita\"");
        }
        let text = cstring(&xml);
        g_file_set_contents(path, text.as_ptr(), -1, null_mut());
        crate::glib::g_free(path.cast());
        if !STATE.with(|s| s.borrow().search_path_added) {
            gtk_source_style_scheme_manager_append_search_path(mgr, dir);
            STATE.with(|s| s.borrow_mut().search_path_added = true);
        }
        crate::glib::g_free(dir.cast());
        gtk_source_style_scheme_manager_force_rescan(mgr);
        let scheme = gtk_source_style_scheme_manager_get_scheme(mgr, c"vscode-dark".as_ptr());
        STATE.with(|s| s.borrow_mut().scheme = scheme);
        if scheme.is_null() {
            g_printerr(c"%s".as_ptr(), c"[ VS Code scheme unavailable: keeping default syntax colors ]\n".as_ptr());
        }
        scheme
    }

    /// text with the first match of from replaced (g_strsplit(…, 2) then join)
    fn replace_first(text: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
        match text.windows(from.len()).position(|w| w == from) {
            Some(i) => [&text[..i], to, &text[i + from.len()..]].concat(),
            None => text.to_vec(),
        }
    }

    unsafe extern "C" fn on_buffer_finalized(_data: *mut c_void, where_: *mut gobject::GObject) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            // g_ptr_array_remove_fast(): the last one takes its place
            if let Some(i) = s.buffers.iter().position(|&b| b == where_) {
                s.buffers.swap_remove(i);
            }
        });
    }

    /// Install the VS Code Dark+ style scheme on a source buffer
    ///
    /// # Safety
    /// `buffer` is a GtkSourceBuffer, `view` a widget.
    pub unsafe extern "C" fn apply_vscode_scheme(buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkWidget) {
        let s = load_scheme();
        if s.is_null() {
            return;
        }
        gtk_source_buffer_set_style_scheme(buffer.cast(), s);
        apply_viewer_background(view);
        let object = buffer as *mut gobject::GObject;
        let added = STATE.with(|st| {
            let mut st = st.borrow_mut();
            if st.buffers.contains(&object) {
                false
            } else {
                st.buffers.push(object);
                true
            }
        });
        if added {
            gobject::g_object_weak_ref(object, Some(on_buffer_finalized), null_mut());
        }
    }

    /// After a theme change: write the scheme from the palette again (on
    /// GtkSourceView's dark or light base) and set it on every buffer using it
    pub extern "C" fn text_style_refresh_scheme(dark: c_int) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.dark = dark != 0;
            s.scheme = std::ptr::null_mut();
        });
        // SAFETY: GtkSourceView calls on buffers kept alive (weak references)
        unsafe {
            let scheme = load_scheme();
            if scheme.is_null() {
                return;
            }
            let mut i = 0;
            while let Some(b) = STATE.with(|s| s.borrow().buffers.get(i).copied()) {
                gtk_source_buffer_set_style_scheme(b.cast(), scheme);
                i += 1;
            }
        }
    }

    /// A scratch GtkSourceBuffer holding code highlighted with the Dark+
    /// scheme in the language named id (as GtkSourceView names it, else
    /// guessed from "code.<id>"); None without the language or the scheme
    pub fn highlighted_code_buffer(id: &[u8], code: &[u8]) -> Option<gtk4::TextBuffer> {
        extern "C" {
            fn gtk_source_buffer_new_with_language(language: *mut c_void) -> *mut gtk4::ffi::GtkTextBuffer;
            fn gtk_source_buffer_ensure_highlight(buffer: *mut c_void, start: *const gtk::GtkTextIter,
                                                  end: *const gtk::GtkTextIter);
        }
        use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
        use gtk4::prelude::*;
        let cid = cstring(id);
        let mut file = b"code.".to_vec();
        file.extend_from_slice(id);
        let file = cstring(&file);
        // SAFETY: C strings; the managers, language and scheme are owned by
        // GtkSourceView; the new buffer is ours
        unsafe {
            let lm = gtk_source_language_manager_get_default();
            let mut lang = gtk_source_language_manager_get_language(lm, cid.as_ptr());
            if lang.is_null() {
                lang = gtk_source_language_manager_guess_language(lm, file.as_ptr(), std::ptr::null());
            }
            let scheme = gtk_source_style_scheme_manager_get_scheme(gtk_source_style_scheme_manager_get_default(),
                                                                    c"vscode-dark".as_ptr());
            if lang.is_null() || scheme.is_null() {
                return None;
            }
            let sb: gtk4::TextBuffer = from_glib_full(gtk_source_buffer_new_with_language(lang));
            let raw: *mut gtk::GtkTextBuffer = sb.to_glib_none().0;
            gtk_source_buffer_set_style_scheme(raw.cast(), scheme);
            gtk_source_buffer_set_highlight_syntax(raw.cast(), 1);
            sb.set_text(&String::from_utf8_lossy(crate::glib::until_nul(code)));
            let (start, end) = sb.bounds();
            gtk_source_buffer_ensure_highlight(raw.cast(), start.to_glib_none().0, end.to_glib_none().0);
            Some(sb)
        }
    }
}

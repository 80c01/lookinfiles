//! Text view styling shared by the viewer, editor and preview renderers
//! (theme/text_style.rs): the Dark+ GtkSourceView scheme, the panel
//! background, monospace and the syntax language.
//!
//! The Rust API takes gtk4-rs objects (`view_monospace`, `view_text_padding`,
//! `viewer_background`, `code_file`, `buffer_language`, `viewer_language`,
//! `vscode_scheme`); the functions of the C names are thin wrappers kept for
//! the callers that still hold raw pointers.

use crate::core::app_types::AppData;
use crate::core::file_types::file_extension;
use crate::theme::theme::theme_add_css_str;
use gtk4::glib::translate::{from_glib_borrow, Borrowed};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, CStr};

/// PREVIEW_TEXT_PADDING_X, _Y and TEXT_SCROLLBAR_CLEARANCE of app_types.rs
const PADDING_X: c_int = 10;
const PADDING_Y: c_int = 6;
const SCROLLBAR_CLEARANCE: c_int = 14;

thread_local! {
    /// The display the #viewer rule was added for
    static STYLED_DISPLAY: RefCell<gtk4::glib::WeakRef<gtk4::gdk::Display>> = RefCell::default();
}

/// Preview panel background (palette bg_view) and text padding
pub fn viewer_background(view: &impl IsA<gtk4::Widget>) {
    view.set_widget_name("viewer");
    // The rule targets #viewer only: one provider for the display is enough
    let display = view.display();
    let styled = STYLED_DISPLAY.with_borrow(|d| d.upgrade());
    if styled.as_ref() != Some(&display) {
        theme_add_css_str(c"#viewer text { background-color: @bg_view; }");
        STYLED_DISPLAY.with_borrow(|d| d.set(Some(&display)));
    }
}

/// Monospace font toggle for a GtkTextView
pub fn view_monospace(view: &impl IsA<gtk4::Widget>, monospace: bool) {
    if monospace {
        view.add_css_class("code-font");
    } else {
        view.remove_css_class("code-font");
    }
    if let Some(tv) = view.dynamic_cast_ref::<gtk4::TextView>() {
        tv.set_monospace(monospace);
    }
}

/// Standard text padding of the preview text view
pub fn view_text_padding(view: &impl IsA<gtk4::Widget>) {
    let Some(v) = view.dynamic_cast_ref::<gtk4::TextView>() else { return };
    v.set_left_margin(PADDING_X);
    v.set_right_margin(PADDING_X + SCROLLBAR_CLEARANCE);
    v.set_top_margin(PADDING_Y);
    v.set_bottom_margin(PADDING_Y + SCROLLBAR_CLEARANCE);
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

/// True if the name of a text file looks like source code (extension list,
/// then GtkSourceView guess)
pub fn code_file(name: &[u8]) -> bool {
    let ext = file_extension(name);
    if !ext.is_empty() && CODE_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e.as_bytes())) {
        return true;
    }
    if CODE_NAMES.iter().any(|e| name.eq_ignore_ascii_case(e.as_bytes())) {
        return true;
    }
    #[cfg(have_gsv)]
    if gsv::guess(name, None).is_some() {
        return true;
    }
    false
}

/// Set the syntax highlighting language of the right-pane buffer from a
/// file name and, if known, its content type. None name: no highlighting.
/// Returns true if a language was found (even when the buffer is not a
/// source buffer).
pub fn viewer_language(buffer: Option<&gtk4::TextBuffer>, name: Option<&[u8]>, content_type: Option<&str>) -> bool {
    #[cfg(have_gsv)]
    {
        use sourceview5::prelude::*;
        let lang = name.and_then(|n| gsv::guess(n, content_type));
        if let Some(b) = buffer.and_then(|b| b.downcast_ref::<sourceview5::Buffer>()) {
            b.set_language(lang.as_ref());
            b.set_highlight_syntax(lang.is_some());
        }
        lang.is_some()
    }
    #[cfg(not(have_gsv))]
    {
        let _ = (buffer, name, content_type);
        false
    }
}

/// Set the highlighting language of an editor buffer: the Org-mode language
/// when org is true, else the language guessed from the file name (never
/// the Org-mode one)
pub fn buffer_language(buffer: &gtk4::TextBuffer, name: Option<&[u8]>, org: bool) {
    #[cfg(have_gsv)]
    {
        use sourceview5::prelude::*;
        let Some(buffer) = buffer.downcast_ref::<sourceview5::Buffer>() else { return };
        let lang = if org {
            sourceview5::LanguageManager::default().language("org")
        } else {
            name.and_then(|n| gsv::guess(n, None)).filter(|l| l.id() != "org")
        };
        if buffer.language() != lang {
            buffer.set_language(lang.as_ref());
        }
        buffer.set_highlight_syntax(lang.is_some());
    }
    #[cfg(not(have_gsv))]
    {
        let _ = (buffer, name, org);
    }
}

// --- C-shaped wrappers, for the callers holding raw pointers ---------------

/// A widget of a caller, borrowed; None for NULL
unsafe fn widget_of(w: *mut gtk4::ffi::GtkWidget) -> Option<Borrowed<gtk4::Widget>> {
    (!w.is_null()).then(|| from_glib_borrow(w))
}

/// A buffer of a caller, borrowed; None for NULL
unsafe fn buffer_of(b: *mut gtk4::ffi::GtkTextBuffer) -> Option<Borrowed<gtk4::TextBuffer>> {
    (!b.is_null()).then(|| from_glib_borrow(b))
}

/// The bytes of a C string, None for NULL
unsafe fn bytes_of<'a>(s: *const c_char) -> Option<&'a [u8]> {
    (!s.is_null()).then(|| CStr::from_ptr(s).to_bytes())
}

/// viewer_background()
///
/// # Safety
/// `view` is NULL or a widget.
pub unsafe extern "C" fn apply_viewer_background(view: *mut gtk4::ffi::GtkWidget) {
    if let Some(v) = widget_of(view) {
        viewer_background(&*v);
    }
}

/// view_monospace()
///
/// # Safety
/// `view` is NULL or a GtkTextView.
pub unsafe extern "C" fn set_view_monospace(view: *mut gtk4::ffi::GtkWidget, monospace: c_int) {
    if let Some(v) = widget_of(view) {
        view_monospace(&*v, monospace != 0);
    }
}

/// view_text_padding()
///
/// # Safety
/// `view` is NULL or a GtkTextView.
pub unsafe extern "C" fn set_view_text_padding(view: *mut gtk4::ffi::GtkWidget) {
    if let Some(v) = widget_of(view) {
        view_text_padding(&*v);
    }
}

/// code_file(); FALSE for NULL
///
/// # Safety
/// `name` is NULL or a C string.
pub unsafe extern "C" fn is_code_file(name: *const c_char) -> c_int {
    bytes_of(name).is_some_and(code_file) as c_int
}

/// viewer_language() of app->buffer
///
/// # Safety
/// `app` is the AppData; name and content_type NULL or C strings.
pub unsafe extern "C" fn apply_viewer_language(app: *mut AppData, name: *const c_char, content_type: *const c_char) -> c_int {
    let buffer = buffer_of((*app).buffer);
    let ctype = bytes_of(content_type).map(String::from_utf8_lossy);
    viewer_language(buffer.as_deref(), bytes_of(name), ctype.as_deref()) as c_int
}

/// buffer_language()
///
/// # Safety
/// `buffer` is NULL or a GtkTextBuffer; name NULL or a C string.
pub unsafe extern "C" fn apply_buffer_language(buffer: *mut gtk4::ffi::GtkTextBuffer, name: *const c_char, org: c_int) {
    if let Some(b) = buffer_of(buffer) {
        buffer_language(&b, bytes_of(name), org != 0);
    }
}

/// vscode_scheme()
///
/// # Safety
/// `buffer` is a GtkSourceBuffer, `view` a widget.
#[cfg(have_gsv)]
pub unsafe extern "C" fn apply_vscode_scheme(buffer: *mut gtk4::ffi::GtkTextBuffer, view: *mut gtk4::ffi::GtkWidget) {
    if let (Some(b), Some(v)) = (buffer_of(buffer), widget_of(view)) {
        vscode_scheme(&b, &*v);
    }
}

#[cfg(have_gsv)]
pub use gsv::{highlighted_code_buffer, text_style_refresh_scheme, vscode_scheme};

#[cfg(have_gsv)]
mod gsv {
    use super::*;
    use crate::theme::palette;
    use sourceview5::prelude::*;

    /// The language guessed from a name and a content type (guessed from
    /// the name when None)
    pub fn guess(name: &[u8], content_type: Option<&str>) -> Option<sourceview5::Language> {
        let mgr = sourceview5::LanguageManager::default();
        let path = crate::glib::path_from_bytes(name);
        match content_type {
            Some(t) => mgr.guess_language(Some(&path), Some(t)),
            None => {
                let (ctype, _) = gtk4::gio::content_type_guess(Some(&path), None);
                mgr.guess_language(Some(&path), Some(ctype.as_str()))
            }
        }
    }

    /// GtkSourceView style scheme; @role tokens are palette colours
    const VSCODE_SCHEME_XML: &str = include_str!("vscode_scheme.xml");

    #[derive(Default)]
    struct State {
        /// The scheme, written from the palette to the cache folder; None
        /// until first used and after a theme change
        scheme: Option<sourceview5::StyleScheme>,
        light: bool,
        search_path_added: bool,
        /// Buffers using it
        buffers: Vec<gtk4::glib::WeakRef<sourceview5::Buffer>>,
    }

    thread_local! {
        static STATE: RefCell<State> = RefCell::default();
    }

    fn load_scheme() -> Option<sourceview5::StyleScheme> {
        if let Some(s) = STATE.with_borrow(|s| s.scheme.clone()) {
            return Some(s);
        }
        let mgr = sourceview5::StyleSchemeManager::default();
        let dir = crate::core::app_paths::app_cache_path().join("scheme");
        if gtk4::glib::mkdir_with_parents(&dir, 0o755) != 0 {
            return None;
        }
        let mut xml = palette::palette_expand(VSCODE_SCHEME_XML.as_bytes());
        if STATE.with_borrow(|s| s.light) {
            // Styles the scheme does not set come from GtkSourceView's light scheme
            xml = replace_first(&xml, b"parent-scheme=\"Adwaita-dark\"", b"parent-scheme=\"Adwaita\"");
        }
        let _ = gtk4::glib::file_set_contents(dir.join("vscode-dark.xml"), crate::glib::until_nul(&xml));
        if !STATE.with_borrow(|s| s.search_path_added) {
            mgr.append_search_path(&dir.to_string_lossy());
            STATE.with_borrow_mut(|s| s.search_path_added = true);
        }
        mgr.force_rescan();
        let scheme = mgr.scheme("vscode-dark");
        STATE.with_borrow_mut(|s| s.scheme = scheme.clone());
        if scheme.is_none() {
            gtk4::glib::g_printerr!("[ VS Code scheme unavailable: keeping default syntax colors ]\n");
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

    /// Install the VS Code Dark+ style scheme on a source buffer and the
    /// viewer background on its view
    pub fn vscode_scheme(buffer: &gtk4::TextBuffer, view: &impl IsA<gtk4::Widget>) {
        let Some(s) = load_scheme() else { return };
        let source = buffer.downcast_ref::<sourceview5::Buffer>();
        if let Some(b) = source {
            b.set_style_scheme(Some(&s));
        }
        viewer_background(view);
        let Some(source) = source else { return };
        STATE.with_borrow_mut(|st| {
            st.buffers.retain(|b| b.upgrade().is_some());
            if !st.buffers.iter().any(|b| b.upgrade().as_ref() == Some(source)) {
                st.buffers.push(source.downgrade());
            }
        });
    }

    /// After a theme change: write the scheme from the palette again (on
    /// GtkSourceView's dark or light base) and set it on every buffer using it
    pub fn text_style_refresh_scheme(dark: c_int) {
        STATE.with_borrow_mut(|s| {
            s.light = dark == 0;
            s.scheme = None;
        });
        let Some(scheme) = load_scheme() else { return };
        let buffers: Vec<sourceview5::Buffer> = STATE.with_borrow(|s| s.buffers.iter().filter_map(|b| b.upgrade()).collect());
        for b in buffers {
            b.set_style_scheme(Some(&scheme));
        }
    }

    /// A scratch GtkSourceBuffer holding code highlighted with the Dark+
    /// scheme in the language named id (as GtkSourceView names it, else
    /// guessed from "code.<id>"); None without the language or the scheme
    pub fn highlighted_code_buffer(id: &[u8], code: &[u8]) -> Option<gtk4::TextBuffer> {
        let lm = sourceview5::LanguageManager::default();
        let id = String::from_utf8_lossy(crate::glib::until_nul(id));
        let lang = lm.language(&id).or_else(|| lm.guess_language(Some(format!("code.{id}")), None))?;
        let scheme = sourceview5::StyleSchemeManager::default().scheme("vscode-dark")?;
        let sb = sourceview5::Buffer::with_language(&lang);
        sb.set_style_scheme(Some(&scheme));
        sb.set_highlight_syntax(true);
        sb.set_text(&String::from_utf8_lossy(crate::glib::until_nul(code)));
        let (start, end) = sb.bounds();
        sb.ensure_highlight(&start, &end);
        Some(sb.upcast())
    }
}

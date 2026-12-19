//! The worker side of the PDF preview (preview/pdf.rs, HAVE_POPPLER):
//! the document opened (PostScript and DVI through their PDF conversion),
//! pages rendered to textures, their text extracted and the bookmarks read,
//! in a GTask thread. The UI side is pdf.rs.

use crate::core::app_types::AppData;
use crate::core::file_types::{head_is_dvi, head_is_postscript, is_dvi_file, is_postscript_file};
use crate::gettext::tr;
use crate::glib::FALSE;
use crate::preview::ps_convert::ps_convert_to_pdf;
use gtk4::cairo::ffi as cairo;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::{from_glib_none, IntoGlibPtr};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::io::Read;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};

/// Pages rendered at most, unless the whole file is asked for (Load Whole File)
pub(crate) const MAX_RENDER_PAGES: c_int = 20;
/// Pixels per PDF point of a rendered page (gdouble*, on its texture)
pub(crate) const PAGE_SCALE_KEY: &CStr = c"pdf-page-scale";
/// Bookmarks read for the tagbar at most
const MAX_BOOKMARKS: usize = 2000;
pub(crate) use crate::core::app_types::PREVIEW_BYTES;
use crate::widgets::minimap::MINIMAP_TEXTURE_SOURCE;
const MINIMAP_SOURCE_WIDTH: c_int = 2 * crate::widgets::minimap_render::MINIMAP_WIDTH;
use crate::preview::ps_convert::{PS_SOURCE_DVI, PS_SOURCE_POSTSCRIPT};
/// PopplerActionType, PopplerDestType (poppler-action.h)
const POPPLER_ACTION_GOTO_DEST: c_int = 2;
const POPPLER_DEST_NAMED: c_int = 9;

#[repr(C)]
pub(crate) struct PopplerDocument {
    _private: [u8; 0],
}

#[repr(C)]
struct PopplerPage {
    _private: [u8; 0],
}

#[repr(C)]
struct PopplerIndexIter {
    _private: [u8; 0],
}

/// PopplerDest (poppler-action.h)
#[repr(C)]
struct PopplerDest {
    type_: c_int,
    page_num: c_int,
    left: f64,
    bottom: f64,
    right: f64,
    top: f64,
    zoom: f64,
    named_dest: *mut c_char,
    change: u32,
}

/// The start of the PopplerAction union: PopplerActionGotoDest (type, title,
/// dest), whose first two fields are PopplerActionAny's
#[repr(C)]
struct PopplerActionGotoDest {
    type_: c_int,
    title: *mut c_char,
    dest: *mut PopplerDest,
}

extern "C" {
    fn poppler_document_new_from_gfile(file: *mut gio::GFile, password: *const c_char,
                                       cancellable: *mut gio::GCancellable, error: *mut *mut glib::GError)
                                       -> *mut PopplerDocument;
    fn poppler_document_get_n_pages(doc: *mut PopplerDocument) -> c_int;
    fn poppler_document_get_page(doc: *mut PopplerDocument, index: c_int) -> *mut PopplerPage;
    fn poppler_document_get_title(doc: *mut PopplerDocument) -> *mut c_char;
    fn poppler_document_get_author(doc: *mut PopplerDocument) -> *mut c_char;
    fn poppler_document_get_pdf_version_string(doc: *mut PopplerDocument) -> *mut c_char;
    fn poppler_document_find_dest(doc: *mut PopplerDocument, name: *const c_char) -> *mut PopplerDest;
    fn poppler_dest_free(dest: *mut PopplerDest);
    fn poppler_page_get_size(page: *mut PopplerPage, width: *mut f64, height: *mut f64);
    fn poppler_page_render(page: *mut PopplerPage, cr: *mut cairo::cairo_t);
    fn poppler_page_get_text(page: *mut PopplerPage) -> *mut c_char;
    fn poppler_index_iter_new(doc: *mut PopplerDocument) -> *mut PopplerIndexIter;
    fn poppler_index_iter_get_child(iter: *mut PopplerIndexIter) -> *mut PopplerIndexIter;
    fn poppler_index_iter_next(iter: *mut PopplerIndexIter) -> glib::gboolean;
    fn poppler_index_iter_get_action(iter: *mut PopplerIndexIter) -> *mut PopplerActionGotoDest;
    fn poppler_index_iter_free(iter: *mut PopplerIndexIter);
    fn poppler_action_free(action: *mut PopplerActionGotoDest);
    fn g_format_size(size: u64) -> *mut c_char;
}

/// Poppler's cairo renderer shares state between documents (heap corruption
/// when two threads render, even from separate documents): one page at a time
/// in the whole process, a cancelled task may still be rendering its page
static RENDER_LOCK: Mutex<()> = Mutex::new(());

/// The document of a preview, opened by its first task and reused by the
/// tasks of the next pages (one task at a time)
pub(crate) struct Session {
    pub(crate) doc: *mut PopplerDocument,
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the session holds a reference on its document
        unsafe { gobject::g_object_unref(self.doc.cast()) };
    }
}

/// A bookmark of the document outline
pub(crate) struct Mark {
    pub(crate) title: *mut c_char, // valid UTF-8, g_free'd
    pub(crate) level: c_int,       // 1: top level
    pub(crate) page: c_int,        // 0-based, -1: none (a group of bookmarks)
}

impl Drop for Mark {
    fn drop(&mut self) {
        // SAFETY: from g_utf8_make_valid()
        unsafe { glib::g_free(self.title.cast()) };
    }
}

pub(crate) struct TaskData {
    pub(crate) app: *mut AppData,
    pub(crate) name: *mut c_char,
    pub(crate) full: *mut c_char,
    pub(crate) render_raw: bool,
    pub(crate) max_w: c_int,
    pub(crate) first_page: c_int, // first page rendered by this task
    pub(crate) page_count: c_int, // pages rendered by this task at most
    pub(crate) converted: bool,   // PostScript or DVI shown through a PDF conversion
    pub(crate) is_dvi: bool,
    pub(crate) session: Option<Arc<Session>>, // the open document (set by the first task)
    pub(crate) read_marks: bool,  // this task reads the bookmarks (after its pages)
    pub(crate) whole: bool,       // Load Whole File: every page, all the text

    // Results populated by worker thread
    pub(crate) error_msg: *mut c_char,
    pub(crate) size_str: *mut c_char,
    pub(crate) total_pages: c_int,
    pub(crate) doc_title: *mut c_char,
    pub(crate) doc_author: *mut c_char,
    pub(crate) doc_ver: *mut c_char,
    pub(crate) page_textures: Option<Vec<*mut gdk::GdkTexture>>,
    pub(crate) page_texts: Option<Vec<*mut c_char>>,
    pub(crate) text_cut: bool,             // page_texts stops before the end (PREVIEW_BYTES)
    pub(crate) marks: Option<Vec<Mark>>,   // first task only, or None
}

impl TaskData {
    pub(crate) fn new(app: *mut AppData) -> TaskData {
        TaskData {
            app,
            name: null_mut(),
            full: null_mut(),
            render_raw: false,
            max_w: 0,
            first_page: 0,
            page_count: 0,
            converted: false,
            is_dvi: false,
            session: None,
            read_marks: false,
            whole: false,
            error_msg: null_mut(),
            size_str: null_mut(),
            total_pages: 0,
            doc_title: null_mut(),
            doc_author: null_mut(),
            doc_ver: null_mut(),
            page_textures: None,
            page_texts: None,
            text_cut: false,
            marks: None,
        }
    }

    /// Pages rendered at most: all of a PDF read whole (a PostScript or DVI
    /// conversion has its first MAX_RENDER_PAGES only)
    pub(crate) fn page_limit(&self) -> c_int {
        if self.whole && !self.converted { self.total_pages } else { self.total_pages.min(MAX_RENDER_PAGES) }
    }
}

impl Drop for TaskData {
    fn drop(&mut self) {
        // SAFETY: the strings are g_malloc'd or NULL, the textures owned
        unsafe {
            for p in [self.name, self.full, self.error_msg, self.size_str, self.doc_title, self.doc_author,
                      self.doc_ver]
            {
                glib::g_free(p.cast());
            }
            for tex in self.page_textures.take().unwrap_or_default() {
                gobject::g_object_unref(tex.cast());
            }
            for text in self.page_texts.take().unwrap_or_default() {
                glib::g_free(text.cast());
            }
        }
    }
}

/// g_task_set_task_data()'s free function
pub(crate) unsafe extern "C" fn task_data_free(data: *mut c_void) {
    if !data.is_null() {
        drop(Box::from_raw(data.cast::<TaskData>()));
    }
}

/// CLAMP() of C (NaN goes through, no panic when low > high)
pub(crate) fn clamp(x: f64, low: f64, high: f64) -> f64 {
    if x > high {
        high
    } else if x < low {
        low
    } else {
        x
    }
}

/// The first bytes of a file (as many as it has, none when unreadable)
fn read_head(full: &CStr, max: usize) -> Option<Vec<u8>> {
    let path = crate::glib::path_from_bytes(full.to_bytes());
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::with_capacity(max.min(PREVIEW_BYTES));
    file.take(max as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// PostScript or DVI (from the content, then the name): None for a real PDF
unsafe fn sniff_ps_source(full: *const c_char, name: *const c_char) -> Option<c_int> {
    let head = read_head(CStr::from_ptr(full), 16).unwrap_or_default();
    let len = head.len();
    if len >= 5 && &head[..5] == b"%PDF-" {
        return None;
    }
    let name = crate::glib::cstr(name).unwrap_or_default();
    if head_is_dvi(name, &head) || (len == 0 && is_dvi_file(name)) {
        return Some(PS_SOURCE_DVI);
    }
    if head_is_postscript(&head) || (len == 0 && is_postscript_file(name)) {
        return Some(PS_SOURCE_POSTSCRIPT);
    }
    None
}

/// Text mode of a PostScript file: its source
unsafe fn read_source_head(full: *const c_char) -> *mut c_char {
    let Some(contents) = read_head(CStr::from_ptr(full), PREVIEW_BYTES) else {
        return null_mut();
    };
    let at = if contents.is_empty() { c"".as_ptr() } else { contents.as_ptr().cast() };
    glib::g_utf8_make_valid(at, contents.len() as isize)
}

/// 0-based page of a destination, -1 when unknown
unsafe fn dest_page(doc: *mut PopplerDocument, dest: *const PopplerDest) -> c_int {
    if (*dest).type_ == POPPLER_DEST_NAMED {
        let named =
            if !(*dest).named_dest.is_null() { poppler_document_find_dest(doc, (*dest).named_dest) } else { null_mut() };
        let page = if !named.is_null() { (*named).page_num - 1 } else { -1 };
        if !named.is_null() {
            poppler_dest_free(named);
        }
        return page;
    }
    (*dest).page_num - 1
}

/// The outline from iter on, depth first (worker thread)
unsafe fn read_outline(doc: *mut PopplerDocument, iter: *mut PopplerIndexIter, level: c_int, out: &mut Vec<Mark>) {
    loop {
        if out.len() >= MAX_BOOKMARKS {
            return;
        }
        let action = poppler_index_iter_get_action(iter);
        if !action.is_null() {
            let mut page = -1;
            if (*action).type_ == POPPLER_ACTION_GOTO_DEST && !(*action).dest.is_null() {
                page = dest_page(doc, (*action).dest);
            }
            if !(*action).title.is_null() && *(*action).title != 0 {
                out.push(Mark { title: glib::g_utf8_make_valid((*action).title, -1), level: level.min(9), page });
            }
            poppler_action_free(action);
        }
        let child = poppler_index_iter_get_child(iter);
        if !child.is_null() {
            read_outline(doc, child, level + 1, out);
            poppler_index_iter_free(child);
        }
        if poppler_index_iter_next(iter) == FALSE {
            break;
        }
    }
}

unsafe fn pdf_open(path: *const c_char, cancellable: *mut gio::GCancellable, err: *mut *mut glib::GError)
                   -> *mut PopplerDocument {
    let f = gio::g_file_new_for_path(path);
    let doc = poppler_document_new_from_gfile(f, std::ptr::null(), cancellable, err);
    gobject::g_object_unref(f.cast());
    doc
}

/// The message of an error, or `otherwise`
unsafe fn error_message(err: *mut glib::GError, otherwise: &CStr) -> *const c_char {
    if !err.is_null() { (*err).message } else { otherwise.as_ptr() }
}

/// Open the document (PostScript and DVI: their PDF conversion) into
/// td.session; false when the task got its result (error, cancelled, the
/// PostScript source in text mode)
unsafe fn open_document(task: *mut gio::GTask, td: &mut TaskData, cancellable: *mut gio::GCancellable) -> bool {
    let path = crate::glib::path_from_bytes(CStr::from_ptr(td.full).to_bytes());
    let fsize = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
    td.size_str = g_format_size(fsize as u64);

    let mut err: *mut glib::GError = null_mut();
    let open_path;
    if let Some(ps_source) = sniff_ps_source(td.full, td.name) {
        td.converted = true;
        td.is_dvi = ps_source == PS_SOURCE_DVI;
        if td.render_raw && ps_source == PS_SOURCE_POSTSCRIPT {
            // Text mode: the PostScript source itself
            let src = read_source_head(td.full);
            td.page_texts = Some(vec![if !src.is_null() { src } else { glib::g_strdup(c"".as_ptr()) }]);
            td.total_pages = 1;
            gio::g_task_return_boolean(task, glib::GTRUE);
            return false;
        }
        let cancel: Option<gtk4::gio::Cancellable> = (!cancellable.is_null()).then(|| from_glib_none(cancellable));
        open_path = match ps_convert_to_pdf(CStr::from_ptr(td.full).to_bytes(), ps_source, MAX_RENDER_PAGES, cancel.as_ref()) {
            Ok(pdf) => crate::glib::strdup(&pdf),
            Err(e) => {
                err = e.into_glib_ptr();
                null_mut()
            }
        };
        if open_path.is_null() {
            if gio::g_task_return_error_if_cancelled(task) != FALSE {
                glib::g_clear_error(&mut err);
                return false;
            }
            let failed = tr("conversion failed");
            td.error_msg = glib::g_strdup_printf(tr("[ Cannot preview %1$s: %2$s ]").as_ptr(), td.name,
                                                 error_message(err, &failed));
            glib::g_clear_error(&mut err);
            gio::g_task_return_boolean(task, glib::GTRUE);
            return false;
        }
    } else {
        open_path = glib::g_strdup(td.full);
    }
    let doc = pdf_open(open_path, cancellable, &mut err);

    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        if !doc.is_null() {
            gobject::g_object_unref(doc.cast());
        }
        glib::g_clear_error(&mut err);
        glib::g_free(open_path.cast());
        return false;
    }
    if doc.is_null() {
        let unknown = tr("unknown error");
        td.error_msg = glib::g_strdup_printf(tr("[ Cannot open PDF: %1$s (%2$s) ]").as_ptr(), td.name,
                                             error_message(err, &unknown));
        glib::g_clear_error(&mut err);
        glib::g_free(open_path.cast());
        gio::g_task_return_boolean(task, glib::GTRUE);
        return false;
    }
    td.session = Some(Arc::new(Session { doc }));
    glib::g_free(open_path.cast());
    true
}

/// The small copy of a page the minimap draws (made here, in the worker, so
/// that the UI thread never shrinks a whole page)
unsafe fn minimap_source_new(page: *mut cairo::cairo_surface_t, w: c_int, h: c_int) -> *mut cairo::cairo_surface_t {
    let sw = w.min(MINIMAP_SOURCE_WIDTH);
    let s = sw as f64 / w as f64;
    let sh = 1.max((h as f64 * s + 0.5) as c_int);
    let small = cairo::cairo_image_surface_create(cairo::FORMAT_A_RGB32, sw, sh);
    let cr = cairo::cairo_create(small);
    cairo::cairo_scale(cr, s, s);
    cairo::cairo_set_source_surface(cr, page, 0.0, 0.0);
    cairo::cairo_pattern_set_filter(cairo::cairo_get_source(cr), cairo::FILTER_GOOD);
    cairo::cairo_paint(cr);
    cairo::cairo_destroy(cr);
    cairo::cairo_surface_flush(small);
    small
}

unsafe extern "C" fn surface_destroy(data: *mut c_void) {
    cairo::cairo_surface_destroy(data.cast());
}

/// Page i rendered max_w pixels wide (within a sane scale), or NULL
unsafe fn render_page(doc: *mut PopplerDocument, i: c_int, max_w: c_int) -> *mut gdk::GdkTexture {
    let page = poppler_document_get_page(doc, i);
    if page.is_null() {
        return null_mut();
    }
    let (mut pw, mut ph) = (0.0f64, 0.0f64);
    poppler_page_get_size(page, &mut pw, &mut ph);

    let scale = if pw > 0.0 { max_w as f64 / pw } else { 1.0 };
    let scale = clamp(scale, 0.25, 2.5);
    let rw = 1.max((pw * scale) as c_int);
    let rh = 1.max((ph * scale) as c_int);

    let surface = cairo::cairo_image_surface_create(cairo::FORMAT_A_RGB32, rw, rh);
    let cr = cairo::cairo_create(surface);
    cairo::cairo_set_source_rgb(cr, 1.0, 1.0, 1.0);
    cairo::cairo_paint(cr);
    cairo::cairo_scale(cr, scale, scale);
    {
        let _lock = RENDER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        poppler_page_render(page, cr);
    }
    cairo::cairo_destroy(cr);
    gobject::g_object_unref(page.cast());

    cairo::cairo_surface_flush(surface);
    let thumb = minimap_source_new(surface, rw, rh);
    let stride = cairo::cairo_image_surface_get_stride(surface);
    // The texture keeps the surface's pixels (no copy)
    let bytes = glib::g_bytes_new_with_free_func(cairo::cairo_image_surface_get_data(surface) as *const c_void,
                                                 stride as usize * rh as usize, Some(surface_destroy), surface.cast());
    let tex = gdk::gdk_memory_texture_new(rw, rh, gdk::GDK_MEMORY_B8G8R8A8_PREMULTIPLIED, bytes, stride as usize)
        as *mut gdk::GdkTexture;
    glib::g_bytes_unref(bytes);
    if !tex.is_null() {
        let kept = glib::g_malloc(std::mem::size_of::<f64>()) as *mut f64;
        kept.write(scale);
        gobject::g_object_set_data_full(tex.cast(), PAGE_SCALE_KEY.as_ptr(), kept.cast(), Some(glib::g_free));
    }
    if !tex.is_null() && !thumb.is_null() {
        gobject::g_object_set_data_full(tex.cast(), MINIMAP_TEXTURE_SOURCE.as_ptr(), thumb.cast(),
                                        Some(surface_destroy));
    } else if !thumb.is_null() {
        cairo::cairo_surface_destroy(thumb);
    }
    tex
}

/// Pages first..end - 1 into td.page_textures
unsafe fn render_pages(td: &mut TaskData, doc: *mut PopplerDocument, first: c_int, end: c_int,
                       cancellable: *mut gio::GCancellable) {
    let mut textures = Vec::new();
    for i in first..end {
        if gio::g_cancellable_is_cancelled(cancellable) != FALSE {
            break;
        }
        let tex = render_page(doc, i, td.max_w);
        if !tex.is_null() {
            textures.push(tex);
        }
    }
    td.page_textures = Some(textures);
}

/// The text of the pages, PREVIEW_BYTES in all at most (all of it read whole)
unsafe fn extract_text(td: &mut TaskData, doc: *mut PopplerDocument, cancellable: *mut gio::GCancellable) {
    let mut texts: Vec<*mut c_char> = Vec::new();
    if td.whole {
        let mut i = 0;
        while i < td.total_pages && gio::g_cancellable_is_cancelled(cancellable) == FALSE {
            let page = poppler_document_get_page(doc, i);
            let text = if !page.is_null() { poppler_page_get_text(page) } else { null_mut() };
            if !page.is_null() {
                gobject::g_object_unref(page.cast());
            }
            let valid =
                if !text.is_null() { glib::g_utf8_make_valid(text, -1) } else { glib::g_strdup(c"".as_ptr()) };
            glib::g_free(text.cast());
            texts.push(valid);
            i += 1;
        }
        td.page_texts = Some(texts);
        return;
    }
    let mut text_bytes = 0usize;
    for i in 0..td.total_pages {
        if gio::g_cancellable_is_cancelled(cancellable) != FALSE {
            break;
        }
        if text_bytes >= PREVIEW_BYTES {
            td.text_cut = true;
            break;
        }
        let page = poppler_document_get_page(doc, i);
        if page.is_null() {
            texts.push(glib::g_strdup(c"".as_ptr()));
            continue;
        }
        let mut raw_text = poppler_page_get_text(page);
        gobject::g_object_unref(page.cast());

        if !raw_text.is_null() && glib::g_utf8_validate(raw_text.cast(), -1, null_mut()) == FALSE {
            let valid = glib::g_utf8_make_valid(raw_text, -1);
            glib::g_free(raw_text.cast());
            raw_text = valid;
        }
        if raw_text.is_null() {
            raw_text = glib::g_strdup(c"".as_ptr());
        }
        // At most PREVIEW_BYTES in all, cut at a character boundary
        let mut len = libc::strlen(raw_text);
        if text_bytes + len > PREVIEW_BYTES {
            let mut keep = PREVIEW_BYTES - text_bytes;
            while keep > 0 && (*raw_text.add(keep) as u8 & 0xC0) == 0x80 {
                keep -= 1;
            }
            *raw_text.add(keep) = 0;
            len = keep;
            td.text_cut = true;
        }
        text_bytes += len;
        texts.push(raw_text);
        if td.text_cut {
            break;
        }
    }
    td.page_texts = Some(texts);
}

/// GTask thread of a preview's task: open (the first), render or extract
pub(crate) unsafe extern "C" fn thread_func(task: *mut gio::GTask, _source: *mut gobject::GObject,
                                            task_data: *mut c_void, cancellable: *mut gio::GCancellable) {
    let td = &mut *task_data.cast::<TaskData>();

    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    // The first task opens the document, the next ones reuse it
    if td.session.is_none() && !open_document(task, td, cancellable) {
        return;
    }
    let Some(doc) = td.session.as_ref().map(|s| s.doc) else {
        return;
    };

    if td.first_page == 0 {
        td.total_pages = poppler_document_get_n_pages(doc);
        td.doc_title = poppler_document_get_title(doc);
        td.doc_author = poppler_document_get_author(doc);
        td.doc_ver = poppler_document_get_pdf_version_string(doc);
        // The bookmarks wait for the next task, unless there is none
        td.read_marks = td.render_raw || td.page_limit() <= td.page_count;
    }

    if !td.render_raw {
        let render_end = td.page_limit().min(td.first_page + td.page_count);
        render_pages(td, doc, td.first_page, render_end, cancellable);
    } else {
        extract_text(td, doc, cancellable);
    }

    if td.read_marks && gio::g_cancellable_is_cancelled(cancellable) == FALSE {
        let index = poppler_index_iter_new(doc);
        if !index.is_null() {
            let mut marks = Vec::new();
            read_outline(doc, index, 1, &mut marks);
            td.marks = Some(marks);
            poppler_index_iter_free(index);
        }
    }

    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    gio::g_task_return_boolean(task, glib::GTRUE);
}

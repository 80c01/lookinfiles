//! The worker side of the PDF preview (preview/pdf.rs, HAVE_POPPLER):
//! the document opened (PostScript and DVI through their PDF conversion),
//! pages rendered to textures, their text extracted and the bookmarks read,
//! in a worker thread (gio::spawn_blocking). The UI side is pdf.rs.
//!
//! Poppler has no crate here: its few calls stay behind the small safe
//! types `Session` (a document) and `Page`.

use crate::core::file_types::{
    head_is_djvu, head_is_dvi, head_is_postscript, is_djvu_file, is_dvi_file, is_postscript_file,
};
use crate::gettext::tr;
use crate::glib::{make_valid, printf_strs, take, FALSE};
use crate::gtk_glue::set_data_full;
use crate::preview::pdf_text::{PageText, Rect};
use crate::preview::ps_convert::PsSource;
use crate::preview::ps_convert::{djvu_page_texts, ps_convert_to_pdf};
use gtk4::cairo;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
use gtk4::prelude::*;
use std::ffi::{c_char, c_int, c_void};
use std::io::Read;
use std::ptr::{null, null_mut, NonNull};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Pages of a PostScript or DVI file converted at most
pub(crate) const MAX_RENDER_PAGES: i32 = 20;
/// Bookmarks read for the tagbar at most
const MAX_BOOKMARKS: usize = 2000;
/// The deepest bookmark read
const MAX_LEVEL: i32 = 64;
pub(crate) use crate::core::app_types::PREVIEW_BYTES;
use crate::widgets::minimap::MINIMAP_TEXTURE_SOURCE;
const MINIMAP_SOURCE_WIDTH: i32 = 2 * crate::widgets::minimap_render::MINIMAP_WIDTH;
/// PopplerActionType, PopplerDestType (poppler-action.h)
const POPPLER_ACTION_GOTO_DEST: i32 = 2;
const POPPLER_DEST_NAMED: i32 = 9;

#[repr(C)]
struct PopplerDocument {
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

/// PopplerRectangle (poppler-page.h)
#[repr(C)]
struct PopplerRectangle {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
}

/// PopplerDest (poppler-action.h)
#[repr(C)]
struct PopplerDest {
    type_: i32,
    page_num: i32,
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
    type_: i32,
    title: *mut c_char,
    dest: *mut PopplerDest,
}

extern "C" {
    fn poppler_document_new_from_gfile(
        file: *mut gio::ffi::GFile,
        password: *const c_char,
        cancellable: *mut gio::ffi::GCancellable,
        error: *mut *mut glib::ffi::GError,
    ) -> *mut PopplerDocument;
    fn poppler_document_get_n_pages(doc: *mut PopplerDocument) -> c_int;
    fn poppler_document_get_page(doc: *mut PopplerDocument, index: c_int) -> *mut PopplerPage;
    fn poppler_document_get_title(doc: *mut PopplerDocument) -> *mut c_char;
    fn poppler_document_get_author(doc: *mut PopplerDocument) -> *mut c_char;
    fn poppler_document_get_pdf_version_string(doc: *mut PopplerDocument) -> *mut c_char;
    fn poppler_document_find_dest(doc: *mut PopplerDocument, name: *const c_char) -> *mut PopplerDest;
    fn poppler_dest_free(dest: *mut PopplerDest);
    fn poppler_page_get_size(page: *mut PopplerPage, width: &mut f64, height: &mut f64);
    fn poppler_page_render(page: *mut PopplerPage, cr: *mut cairo::ffi::cairo_t);
    fn poppler_page_get_text(page: *mut PopplerPage) -> *mut c_char;
    fn poppler_page_get_text_layout(
        page: *mut PopplerPage,
        rectangles: &mut *mut PopplerRectangle,
        n_rectangles: &mut u32,
    ) -> glib::ffi::gboolean;
    fn poppler_index_iter_new(doc: *mut PopplerDocument) -> *mut PopplerIndexIter;
    fn poppler_index_iter_get_child(iter: *mut PopplerIndexIter) -> *mut PopplerIndexIter;
    fn poppler_index_iter_next(iter: *mut PopplerIndexIter) -> glib::ffi::gboolean;
    fn poppler_index_iter_get_action(iter: *mut PopplerIndexIter) -> *mut PopplerActionGotoDest;
    fn poppler_index_iter_free(iter: *mut PopplerIndexIter);
    fn poppler_action_free(action: *mut PopplerActionGotoDest);
}

/// Poppler's cairo renderer shares state between documents (heap corruption
/// when two threads render, even from separate documents): one page at a time
/// in the whole process, a cancelled task may still be rendering its page
static RENDER_LOCK: Mutex<()> = Mutex::new(());

/// The document of a preview, opened by its first task and reused by the
/// tasks of the next pages (one task at a time)
pub(crate) struct Session {
    doc: NonNull<PopplerDocument>,
}

// SAFETY: a GObject reference owned by one task at a time (pdf.rs moves it
// to the next task when the previous one is done), freed from any thread
unsafe impl Send for Session {}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the session holds a reference on its document
        unsafe { glib::gobject_ffi::g_object_unref(self.doc.as_ptr().cast()) };
    }
}

/// A page of a document (its reference)
struct Page(NonNull<PopplerPage>);

impl Drop for Page {
    fn drop(&mut self) {
        // SAFETY: the page holds a reference
        unsafe { glib::gobject_ffi::g_object_unref(self.0.as_ptr().cast()) };
    }
}

impl Page {
    /// Width and height in PDF points
    fn size(&self) -> (f64, f64) {
        let (mut w, mut h) = (0.0f64, 0.0f64);
        // SAFETY: a live page; two writable doubles
        unsafe { poppler_page_get_size(self.0.as_ptr(), &mut w, &mut h) };
        (w, h)
    }

    /// The page drawn on cr (under RENDER_LOCK)
    fn render(&self, cr: &cairo::Context) {
        let _lock = RENDER_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: a live page and a live cairo context
        unsafe { poppler_page_render(self.0.as_ptr(), cr.to_raw_none()) };
    }

    /// Its text (as poppler gives it, maybe not UTF-8), None when it has none
    fn text(&self) -> Option<Vec<u8>> {
        // SAFETY: a live page; poppler returns a new string or NULL
        unsafe { take(poppler_page_get_text(self.0.as_ptr())) }
    }

    /// Where each character of its text is, from the top left
    fn layout(&self) -> Vec<Rect> {
        let mut list = null_mut();
        let mut n = 0u32;
        // SAFETY: a live page and writable places; an array of n rectangles
        // of ours, or NULL
        unsafe {
            if poppler_page_get_text_layout(self.0.as_ptr(), &mut list, &mut n) == FALSE || list.is_null() {
                return Vec::new();
            }
            let rects = std::slice::from_raw_parts(list, n as usize)
                .iter()
                .map(|r| [r.x1 as f32, r.y1 as f32, r.x2 as f32, r.y2 as f32])
                .collect();
            glib::ffi::g_free(list.cast());
            rects
        }
    }

    /// Its text to search and select; the places of its characters too when
    /// placed
    fn page_text(&self, placed: bool) -> PageText {
        let text = self.text().map(|t| make_valid(&t)).unwrap_or_default();
        PageText::new(&String::from_utf8_lossy(&text), if placed { self.layout() } else { Vec::new() })
    }
}

impl Session {
    /// The PDF at path, or why not
    fn open(path: &[u8], cancel: &gio::Cancellable) -> Result<Session, glib::Error> {
        let file = gio::File::for_path(crate::glib::path_from_bytes(path));
        let mut err: *mut glib::ffi::GError = null_mut();
        // SAFETY: a live file and cancellable; err is writable
        let doc = unsafe {
            poppler_document_new_from_gfile(file.to_glib_none().0, null(), cancel.to_glib_none().0, &mut err)
        };
        // SAFETY: an error we own, or NULL
        let err: Option<glib::Error> = (!err.is_null()).then(|| unsafe { from_glib_full(err) });
        match (NonNull::new(doc), err) {
            (Some(doc), _) => Ok(Session { doc }),
            (None, Some(e)) => Err(e),
            (None, None) => Err(glib::Error::new(gio::IOErrorEnum::Failed, "")),
        }
    }

    fn ptr(&self) -> *mut PopplerDocument {
        self.doc.as_ptr()
    }

    fn n_pages(&self) -> i32 {
        // SAFETY: a live document
        unsafe { poppler_document_get_n_pages(self.ptr()) }
    }

    /// A string of the document: get is one of poppler's getters returning
    /// a new string or NULL (title, author, version)
    fn string(&self, get: unsafe extern "C" fn(*mut PopplerDocument) -> *mut c_char) -> Option<Vec<u8>> {
        // SAFETY: a live document; get returns a new string or NULL
        unsafe { take(get(self.ptr())) }
    }

    fn page(&self, i: i32) -> Option<Page> {
        // SAFETY: a live document; a new reference or NULL
        NonNull::new(unsafe { poppler_document_get_page(self.ptr(), i) }).map(Page)
    }

    /// The outline from iter on, depth first
    ///
    /// # Safety
    /// `iter` a live index iter of this document.
    unsafe fn read_outline(&self, iter: *mut PopplerIndexIter, level: i32, left: &mut usize, out: &mut Vec<Mark>) {
        loop {
            // The entries without a title count too: a loop of them never ends
            if *left == 0 {
                return;
            }
            *left -= 1;
            let action = poppler_index_iter_get_action(iter);
            if !action.is_null() {
                let mut page = -1;
                let dest = (*action).dest;
                if (*action).type_ == POPPLER_ACTION_GOTO_DEST && !dest.is_null() {
                    // 0-based page of the destination, -1 when unknown
                    page = (*dest).page_num - 1;
                    if (*dest).type_ == POPPLER_DEST_NAMED {
                        let named = if !(*dest).named_dest.is_null() {
                            poppler_document_find_dest(self.ptr(), (*dest).named_dest)
                        } else {
                            null_mut()
                        };
                        page = if named.is_null() { -1 } else { (*named).page_num - 1 };
                        if !named.is_null() {
                            poppler_dest_free(named);
                        }
                    }
                }
                if let Some(title) = crate::glib::cstr((*action).title).filter(|t| !t.is_empty()) {
                    out.push(Mark { title: make_valid(title), level: level.min(9), page });
                }
                poppler_action_free(action);
            }
            let child = if level < MAX_LEVEL { poppler_index_iter_get_child(iter) } else { null_mut() };
            if !child.is_null() {
                self.read_outline(child, level + 1, left, out);
                poppler_index_iter_free(child);
            }
            if poppler_index_iter_next(iter) == FALSE {
                break;
            }
        }
    }

    /// The bookmarks, None when the document has no outline
    fn outline(&self) -> Option<Vec<Mark>> {
        // SAFETY: a live document; the iter is ours until freed here
        unsafe {
            let index = poppler_index_iter_new(self.ptr());
            if index.is_null() {
                return None;
            }
            let mut marks = Vec::new();
            self.read_outline(index, 1, &mut { MAX_BOOKMARKS }, &mut marks);
            poppler_index_iter_free(index);
            Some(marks)
        }
    }
}

/// A bookmark of the document outline
pub(crate) struct Mark {
    pub(crate) title: Vec<u8>, // valid UTF-8
    pub(crate) level: i32,     // 1: top level
    pub(crate) page: i32,      // 0-based, -1: none (a group of bookmarks)
}

/// A task of a preview: what to do, then what the worker found
#[derive(Default)]
pub(crate) struct Task {
    pub(crate) name: Vec<u8>,
    pub(crate) full: Vec<u8>,
    pub(crate) render_raw: bool,
    pub(crate) max_w: i32,
    pub(crate) page_count: i32, // pages rendered by this task, from the first_page
    pub(crate) first_page: i32,
    pub(crate) converted: bool, // PostScript, DVI or DjVu shown through a PDF conversion
    pub(crate) ps_source: Option<PsSource>,
    pub(crate) session: Option<Session>, // the open document, for the jobs that follow
    pub(crate) whole: bool,              // Load Whole File: all the text (text mode)

    // Results of the worker thread
    pub(crate) error_msg: Option<Vec<u8>>,
    pub(crate) size_str: Vec<u8>,
    pub(crate) total_pages: i32,
    pub(crate) doc_title: Option<Vec<u8>>,
    pub(crate) doc_author: Option<Vec<u8>>,
    pub(crate) doc_ver: Option<Vec<u8>>,
    pub(crate) page_sizes: Vec<(f64, f64)>, // of every page, in PDF points (rendered pages)
    pub(crate) rendered: Vec<(i32, Rendered)>, // the pages of page_count
    pub(crate) page_texts: Option<Vec<Vec<u8>>>, // valid UTF-8 each
    pub(crate) text_cut: bool,              // page_texts stops before the end (PREVIEW_BYTES)
    pub(crate) marks: Option<Vec<Mark>>,    // text mode only (else Job::Marks)
}

impl Task {
    /// The task, in the worker thread: open, then size every page and render
    /// the first ones, or extract the text. Its results are not to be used
    /// once cancel is cancelled.
    pub(crate) fn run(&mut self, cancel: &gio::Cancellable) {
        if cancel.is_cancelled() || !self.open_document(cancel) {
            return;
        }
        let Some(doc) = self.session.take() else {
            return;
        };
        self.total_pages = doc.n_pages();
        self.doc_title = doc.string(poppler_document_get_title);
        self.doc_author = doc.string(poppler_document_get_author);
        self.doc_ver = doc.string(poppler_document_get_pdf_version_string);

        if self.render_raw {
            self.extract_text(&doc, cancel);
            if !cancel.is_cancelled() {
                self.marks = doc.outline();
            }
        } else {
            for i in 0..self.total_pages {
                if cancel.is_cancelled() {
                    return;
                }
                self.page_sizes.push(doc.page(i).map_or((595.0, 842.0), |p| p.size()));
            }
            let first = self.first_page.min(self.total_pages - self.page_count).max(0);
            for i in first..self.total_pages.min(first + self.page_count) {
                if cancel.is_cancelled() {
                    return;
                }
                self.rendered.push((i, doc.render_page(i, self.max_w)));
            }
        }
        self.session = Some(doc);
    }

    /// Open the document (PostScript, DVI and DjVu: their PDF conversion) into
    /// self.session; false when the task got its result (error, cancelled,
    /// the PostScript source in text mode)
    fn open_document(&mut self, cancel: &gio::Cancellable) -> bool {
        let fsize = std::fs::metadata(crate::glib::path_from_bytes(&self.full)).map(|m| m.len()).unwrap_or(0);
        self.size_str = crate::glib::format_size(fsize);

        let open_path = if let Some(ps_source) = sniff_ps_source(&self.full, &self.name) {
            self.converted = true;
            self.ps_source = Some(ps_source);
            if self.render_raw && ps_source == PsSource::Postscript {
                // Text mode: the PostScript source itself
                self.page_texts = Some(vec![read_source_head(&self.full).unwrap_or_default()]);
                self.total_pages = 1;
                return false;
            }
            if self.render_raw && ps_source == PsSource::Djvu {
                // The PDF has the pictures of the pages only
                if let Some(texts) = djvu_page_texts(&self.full, MAX_RENDER_PAGES, cancel) {
                    self.total_pages = texts.len() as i32;
                    self.page_texts = Some(texts);
                    return false;
                }
            }
            match ps_convert_to_pdf(&self.full, ps_source, MAX_RENDER_PAGES, Some(cancel)) {
                Ok(pdf) => pdf,
                Err(e) => {
                    if !cancel.is_cancelled() {
                        let why = error_text(&e, &tr("conversion failed"));
                        self.error_msg = Some(printf_strs(&tr("[ Cannot preview %1$s: %2$s ]"), &[&self.name, &why]));
                    }
                    return false;
                }
            }
        } else {
            self.full.clone()
        };
        let opened = Session::open(&open_path, cancel);
        if cancel.is_cancelled() {
            return false;
        }
        match opened {
            Ok(doc) => {
                self.session = Some(doc);
                true
            }
            Err(e) => {
                let why = error_text(&e, &tr("unknown error"));
                self.error_msg = Some(printf_strs(&tr("[ Cannot open PDF: %1$s (%2$s) ]"), &[&self.name, &why]));
                false
            }
        }
    }

    /// The text of the pages, PREVIEW_BYTES in all at most (all of it read whole)
    fn extract_text(&mut self, doc: &Session, cancel: &gio::Cancellable) {
        let mut texts: Vec<Vec<u8>> = Vec::new();
        let page_text = |i| doc.page(i).and_then(|p| p.text()).map(|t| make_valid(&t)).unwrap_or_default();
        if self.whole {
            let mut i = 0;
            while i < self.total_pages && !cancel.is_cancelled() {
                texts.push(page_text(i));
                i += 1;
            }
            self.page_texts = Some(texts);
            return;
        }
        let mut text_bytes = 0usize;
        for i in 0..self.total_pages {
            if cancel.is_cancelled() {
                break;
            }
            if text_bytes >= PREVIEW_BYTES {
                self.text_cut = true;
                break;
            }
            let mut text = page_text(i);
            // At most PREVIEW_BYTES in all, cut at a character boundary
            if text_bytes + text.len() > PREVIEW_BYTES {
                let mut keep = PREVIEW_BYTES - text_bytes;
                while keep > 0 && (text[keep] & 0xC0) == 0x80 {
                    keep -= 1;
                }
                text.truncate(keep);
                self.text_cut = true;
            }
            text_bytes += text.len();
            texts.push(text);
            if self.text_cut {
                break;
            }
        }
        self.page_texts = Some(texts);
    }
}

/// A page as shown: its picture (None: it cannot be drawn) and its text
#[derive(Default)]
pub(crate) struct Rendered {
    pub(crate) texture: Option<gdk::Texture>,
    pub(crate) text: PageText,
}

/// What a worker does next on the open document of a preview
pub(crate) enum Job {
    /// Render a page, that many pixels wide
    Page(i32, i32),
    /// The text of these pages, as many as JOB_TIME allows
    Texts(Vec<usize>),
    /// The bookmarks
    Marks,
}

pub(crate) enum Done {
    Page(i32, Rendered),
    Texts(Vec<(usize, PageText)>),
    Marks(Vec<Mark>),
}

/// Longest text job: the pages shown wait behind it
const JOB_TIME: Duration = Duration::from_millis(30);

impl Job {
    /// The job, in the worker thread
    pub(crate) fn run(self, doc: &Session, cancel: &gio::Cancellable) -> Done {
        match self {
            Job::Page(i, max_w) => Done::Page(i, doc.render_page(i, max_w)),
            Job::Texts(pages) => {
                let end = Instant::now() + JOB_TIME;
                let mut texts = Vec::new();
                for i in pages {
                    texts.push((i, doc.page(i as i32).map(|p| p.page_text(false)).unwrap_or_default()));
                    if cancel.is_cancelled() || Instant::now() >= end {
                        break;
                    }
                }
                Done::Texts(texts)
            }
            Job::Marks => Done::Marks(doc.outline().unwrap_or_default()),
        }
    }
}

/// The message of an error, or `otherwise` when it has none
fn error_text(e: &glib::Error, otherwise: &str) -> Vec<u8> {
    if e.message().is_empty() {
        otherwise.as_bytes().to_vec()
    } else {
        e.message().as_bytes().to_vec()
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
fn read_head(full: &[u8], max: usize) -> Option<Vec<u8>> {
    let file = std::fs::File::open(crate::glib::path_from_bytes(full)).ok()?;
    let mut buf = Vec::with_capacity(max.min(PREVIEW_BYTES));
    file.take(max as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// PostScript, DVI or DjVu (from the content, then the name): None for a real PDF
fn sniff_ps_source(full: &[u8], name: &[u8]) -> Option<PsSource> {
    let head = read_head(full, 16).unwrap_or_default();
    let len = head.len();
    if head.starts_with(b"%PDF-") {
        return None;
    }
    if head_is_dvi(name, &head) || (len == 0 && is_dvi_file(name)) {
        return Some(PsSource::Dvi);
    }
    if head_is_postscript(&head) || (len == 0 && is_postscript_file(name)) {
        return Some(PsSource::Postscript);
    }
    if head_is_djvu(&head) || (len == 0 && is_djvu_file(name)) {
        return Some(PsSource::Djvu);
    }
    None
}

/// Text mode of a PostScript file: its source (valid UTF-8)
fn read_source_head(full: &[u8]) -> Option<Vec<u8>> {
    read_head(full, PREVIEW_BYTES).map(|contents| make_valid(&contents))
}

/// The small copy of a page the minimap draws (made here, in the worker, so
/// that the UI thread never shrinks a whole page)
fn minimap_source_new(page: &cairo::ImageSurface, w: i32, h: i32) -> Option<cairo::ImageSurface> {
    let sw = w.min(MINIMAP_SOURCE_WIDTH);
    let s = sw as f64 / w as f64;
    let sh = 1.max((h as f64 * s + 0.5) as i32);
    let small = cairo::ImageSurface::create(cairo::Format::ARgb32, sw, sh).ok()?;
    {
        let cr = cairo::Context::new(&small).ok()?;
        cr.scale(s, s);
        cr.set_source_surface(page, 0.0, 0.0).ok()?;
        cr.source().set_filter(cairo::Filter::Good);
        cr.paint().ok()?;
    }
    small.flush();
    Some(small)
}

/// GDestroyNotify of a cairo surface
unsafe extern "C" fn surface_destroy(data: *mut c_void) {
    cairo::ffi::cairo_surface_destroy(data.cast());
}

/// Pixels per point of a page pw points wide shown max_w pixels wide
/// (within a sane scale)
pub(crate) fn page_scale(pw: f64, max_w: i32) -> f64 {
    clamp(if pw > 0.0 { max_w as f64 / pw } else { 1.0 }, 0.25, 2.5)
}

impl Session {
    /// Page i rendered max_w pixels wide, with its text
    fn render_page(&self, i: i32, max_w: i32) -> Rendered {
        let Some(page) = self.page(i) else { return Rendered::default() };
        Rendered { texture: page.render_texture(max_w), text: page.page_text(true) }
    }
}

impl Page {
    fn render_texture(&self, max_w: i32) -> Option<gdk::Texture> {
        let (pw, ph) = self.size();
        let scale = page_scale(pw, max_w);
        let rw = 1.max((pw * scale) as i32);
        let rh = 1.max((ph * scale) as i32);

        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, rw, rh).ok()?;
        {
            let cr = cairo::Context::new(&surface).ok()?;
            cr.set_source_rgb(1.0, 1.0, 1.0);
            let _ = cr.paint();
            cr.scale(scale, scale);
            self.render(&cr);
        }

        surface.flush();
        let thumb = minimap_source_new(&surface, rw, rh);
        let stride = surface.stride();
        // The texture keeps the surface's pixels (no copy)
        let bytes = glib::Bytes::from_owned(surface.take_data().ok()?);
        let tex = gdk::MemoryTexture::new(rw, rh, gdk::MemoryFormat::B8g8r8a8Premultiplied, &bytes, stride as usize);
        if let Some(thumb) = thumb {
            let raw = thumb.to_raw_none();
            // SAFETY: a live surface; the reference taken goes to the texture,
            // which drops it with surface_destroy (the minimap reads it raw)
            unsafe {
                cairo::ffi::cairo_surface_reference(raw);
                set_data_full(&tex, MINIMAP_TEXTURE_SOURCE, raw.cast(), Some(surface_destroy));
            }
        }
        Some(tex.upcast())
    }
}

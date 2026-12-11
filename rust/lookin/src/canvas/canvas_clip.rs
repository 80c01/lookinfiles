//! Copy, cut, paste and duplicate the selected blocks of the Canvas page
//! (src/canvas/canvas_clip.h). The clipboard holds the blocks (their
//! page.xml, with the note they come from, so pictures follow into another
//! note) and their text as Markdown for other applications; a picture in
//! the clipboard pastes as a picture block.
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_doc::{canvas_doc_free, canvas_doc_parse, canvas_doc_to_markdown, canvas_doc_to_xml,
                                CanvasBlock, CanvasDoc};
use crate::canvas::canvas_media::{canvas_media_clipboard_has_picture, canvas_media_clipboard_has_text,
                                  canvas_media_save_texture};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_page::{canvas_page_add_copies, canvas_page_new_picture, canvas_page_new_text_box,
                               canvas_page_remove_selected, canvas_page_selected_doc};
use crate::glib::Gboolean;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

const CLIP_MIME: &std::ffi::CStr = c"application/x-lookinfiles-canvas";
const COPY_OFFSET: c_int = 16; // a duplicate, or blocks pasted away from the pointer
const LOG_LEVEL_WARNING: c_int = 1 << 4;

extern "C" {
    fn g_log(domain: *const c_char, level: c_int, format: *const c_char, ...);
}

unsafe fn root_page(root: *mut gtk::GtkWidget) -> *mut CanvasPage {
    gobject::g_object_get_data(root.cast(), CANVAS_PAGE_KEY.as_ptr()) as *mut CanvasPage
}

/// Top-left corner of the blocks of doc
unsafe fn doc_origin(doc: *const CanvasDoc) -> (c_int, c_int) {
    let (mut x, mut y) = (c_int::MAX, c_int::MAX);
    for i in 0..(*(*doc).blocks).len {
        let b = ptr_index::<CanvasBlock>((*doc).blocks, i);
        x = x.min((*b).x);
        y = y.min((*b).y);
    }
    (x, y)
}

/// Ctrl+D: copies of the selected blocks, a little lower right, selected
///
/// # Safety
/// `p` the page.
#[no_mangle]
pub unsafe extern "C" fn canvas_clip_duplicate(p: *mut CanvasPage) {
    if (*p).dir.is_null() {
        return;
    }
    let doc = canvas_page_selected_doc(p);
    canvas_page_add_copies(p, doc, COPY_OFFSET, COPY_OFFSET, (*p).dir);
    canvas_doc_free(doc);
}

/// Ctrl+C / Ctrl+X: the selected blocks to the clipboard (cut: then
/// deleted); FALSE when nothing is selected
///
/// # Safety
/// `p` the page.
#[no_mangle]
pub unsafe extern "C" fn canvas_clip_copy(p: *mut CanvasPage, cut: Gboolean) -> Gboolean {
    if (*p).dir.is_null() {
        return FALSE;
    }
    let doc = canvas_page_selected_doc(p);
    if (*(*doc).blocks).len == 0 {
        canvas_doc_free(doc);
        return FALSE;
    }
    // The note directory on the first line, then the blocks
    let xml = canvas_doc_to_xml(doc);
    let data = gl::g_strconcat((*p).dir, c"\n".as_ptr(), xml, std::ptr::null::<c_char>());
    let bytes = gl::g_bytes_new_take(data.cast(), libc::strlen(data));
    let md = canvas_doc_to_markdown(doc, std::ptr::null());
    let mut providers = [gdk::gdk_content_provider_new_for_bytes(CLIP_MIME.as_ptr(), bytes),
                         gdk::gdk_content_provider_new_typed(gobject::G_TYPE_STRING, md)];
    let provider = gdk::gdk_content_provider_new_union(providers.as_mut_ptr(), providers.len());
    gdk::gdk_clipboard_set_content(gtk::gtk_widget_get_clipboard((*p).root), provider);
    gobject::g_object_unref(provider.cast());
    gl::g_bytes_unref(bytes);
    gl::g_free(md.cast());
    gl::g_free(xml.cast());
    canvas_doc_free(doc);
    if cut != 0 {
        canvas_page_remove_selected(p);
    }
    TRUE
}

/// Blocks being read from the clipboard; the page root is kept alive
/// meanwhile, and the blocks dropped if another note was opened
struct PasteJob {
    root: *mut gtk::GtkWidget,
    generation: c_uint,
    at: bool, // pasted at (x, y), not at the pointer
    x: c_int,
    y: c_int,
    out: *mut gio::GMemoryOutputStream,
}

unsafe fn paste_job_free(job: *mut PasteJob) {
    let job = Box::from_raw(job);
    gobject::g_object_unref(job.root.cast());
    if !job.out.is_null() {
        gobject::g_object_unref(job.out.cast());
    }
}

unsafe fn error_message(error: *mut gl::GError) -> *const c_char {
    if error.is_null() {
        c"".as_ptr()
    } else {
        (*error).message
    }
}

unsafe fn paste_data(p: *mut CanvasPage, job: *const PasteJob, data: *const c_char, len: usize) {
    let nl = libc::memchr(data.cast(), b'\n' as c_int, len) as *const c_char;
    if nl.is_null() {
        return;
    }
    let from_dir = gl::g_strndup(data, nl.offset_from(data) as usize);
    let mut error: *mut gl::GError = null_mut();
    let rest = len - (nl.add(1).offset_from(data) as usize);
    let doc = canvas_doc_parse(nl.add(1), rest as isize, std::ptr::addr_of_mut!(error).cast());
    if doc.is_null() {
        g_log(std::ptr::null(), LOG_LEVEL_WARNING, c"canvas: cannot paste the blocks: %s".as_ptr(),
              error_message(error));
        if !error.is_null() {
            gl::g_error_free(error);
        }
        gl::g_free(from_dir.cast());
        return;
    }
    if !error.is_null() {
        gl::g_error_free(error);
    }
    let (x0, y0) = doc_origin(doc);
    let (mut dx, mut dy) = (COPY_OFFSET, COPY_OFFSET);
    if (*job).at {
        dx = (*job).x.wrapping_sub(x0);
        dy = (*job).y.wrapping_sub(y0);
    } else if (*p).pointer_in != 0 {
        dx = ((*p).pointer_x as c_int).wrapping_sub(x0);
        dy = ((*p).pointer_y as c_int).wrapping_sub(y0);
    }
    canvas_page_add_copies(p, doc, dx, dy, from_dir);
    canvas_doc_free(doc);
    gl::g_free(from_dir.cast());
}

unsafe fn page_still(p: *mut CanvasPage, generation: c_uint) -> bool {
    !p.is_null() && (*p).closed == 0 && !(*p).dir.is_null() && (*p).generation == generation
}

unsafe extern "C" fn on_splice_done(source: *mut gobject::GObject, result: *mut gio::GAsyncResult, data: *mut c_void) {
    let job = data as *mut PasteJob;
    let mut error: *mut gl::GError = null_mut();
    if gio::g_output_stream_splice_finish(source.cast(), result, &mut error) < 0 {
        g_log(std::ptr::null(), LOG_LEVEL_WARNING, c"canvas: cannot read the clipboard: %s".as_ptr(),
              error_message(error));
        gl::g_error_free(error);
        paste_job_free(job);
        return;
    }
    let p = root_page((*job).root);
    if page_still(p, (*job).generation) {
        paste_data(p, job, gio::g_memory_output_stream_get_data((*job).out) as *const c_char,
                   gio::g_memory_output_stream_get_data_size((*job).out));
    }
    paste_job_free(job);
}

unsafe extern "C" fn on_clipboard_read(source: *mut gobject::GObject, result: *mut gio::GAsyncResult,
                                       data: *mut c_void) {
    let job = data as *mut PasteJob;
    let mut error: *mut gl::GError = null_mut();
    let input = gdk::gdk_clipboard_read_finish(source.cast(), result, null_mut(), &mut error);
    if input.is_null() {
        g_log(std::ptr::null(), LOG_LEVEL_WARNING, c"canvas: cannot read the clipboard: %s".as_ptr(),
              error_message(error));
        if !error.is_null() {
            gl::g_error_free(error);
        }
        paste_job_free(job);
        return;
    }
    (*job).out = gio::g_memory_output_stream_new_resizable().cast();
    gio::g_output_stream_splice_async((*job).out.cast(), input,
                                      gio::G_OUTPUT_STREAM_SPLICE_CLOSE_SOURCE
                                          | gio::G_OUTPUT_STREAM_SPLICE_CLOSE_TARGET,
                                      gl::G_PRIORITY_DEFAULT, null_mut(), Some(on_splice_done), job.cast());
    gobject::g_object_unref(input.cast());
}

unsafe fn paste_blocks(p: *mut CanvasPage, at: bool, x: c_int, y: c_int) -> bool {
    if (*p).dir.is_null() {
        return false;
    }
    let clip = gtk::gtk_widget_get_clipboard((*p).root);
    if gdk::gdk_content_formats_contain_mime_type(gdk::gdk_clipboard_get_formats(clip), CLIP_MIME.as_ptr()) == 0 {
        return false;
    }
    let job = Box::into_raw(Box::new(PasteJob { root: gobject::g_object_ref((*p).root.cast()).cast(),
                                                generation: (*p).generation,
                                                at,
                                                x,
                                                y,
                                                out: null_mut() }));
    let mimes = [CLIP_MIME.as_ptr(), std::ptr::null()];
    gdk::gdk_clipboard_read_async(clip, mimes.as_ptr() as *mut *const c_char, gl::G_PRIORITY_DEFAULT, null_mut(),
                                  Some(on_clipboard_read), job.cast());
    true
}

/// Ctrl+V: TRUE if the clipboard holds blocks; they are pasted at the
/// pointer (or a little lower right of where they were) once read
///
/// # Safety
/// `p` the page.
#[no_mangle]
pub unsafe extern "C" fn canvas_clip_paste(p: *mut CanvasPage) -> Gboolean {
    paste_blocks(p, false, 0, 0) as Gboolean
}

/// A picture or text being read from the clipboard; the page root is kept
/// alive meanwhile, and what is read dropped if another note was opened
struct ReadJob {
    root: *mut gtk::GtkWidget,
    generation: c_uint,
    x: c_int,
    y: c_int,
}

unsafe fn read_job_free(job: *mut ReadJob) {
    let job = Box::from_raw(job);
    gobject::g_object_unref(job.root.cast());
}

unsafe fn read_job(p: *mut CanvasPage, x: c_int, y: c_int) -> *mut ReadJob {
    Box::into_raw(Box::new(ReadJob { root: gobject::g_object_ref((*p).root.cast()).cast(),
                                     generation: (*p).generation,
                                     x,
                                     y }))
}

unsafe extern "C" fn on_picture_read(source: *mut gobject::GObject, result: *mut gio::GAsyncResult, data: *mut c_void) {
    let job = data as *mut ReadJob;
    let mut error: *mut gl::GError = null_mut();
    let texture = gdk::gdk_clipboard_read_texture_finish(source.cast(), result, &mut error);
    if !error.is_null() {
        gl::g_error_free(error);
    }
    let p = root_page((*job).root);
    if !texture.is_null() && page_still(p, (*job).generation) {
        let src = canvas_media_save_texture(texture, (*p).dir);
        if !src.is_null() {
            canvas_page_new_picture(p, src, (*job).x, (*job).y, gdk::gdk_texture_get_width(texture),
                                    gdk::gdk_texture_get_height(texture));
        } else {
            g_log(std::ptr::null(), LOG_LEVEL_WARNING, c"canvas: cannot save the pasted picture in %s".as_ptr(),
                  (*p).dir);
        }
        gl::g_free(src.cast());
    }
    if !texture.is_null() {
        gobject::g_object_unref(texture.cast());
    }
    read_job_free(job);
}

/// A picture in the clipboard becomes a new picture block with its
/// top-left corner at (x, y), once read; FALSE when the clipboard holds no
/// picture
///
/// # Safety
/// `p` the page.
#[no_mangle]
pub unsafe extern "C" fn canvas_clip_paste_picture(p: *mut CanvasPage, x: c_int, y: c_int) -> Gboolean {
    if (*p).dir.is_null() {
        return FALSE;
    }
    let clip = gtk::gtk_widget_get_clipboard((*p).root);
    if canvas_media_clipboard_has_picture(clip) == 0 {
        return FALSE;
    }
    let job = read_job(p, x, y);
    gdk::gdk_clipboard_read_texture_async(clip, null_mut(), Some(on_picture_read), job.cast());
    TRUE
}

/// Text being read from the clipboard, for a new text box at (x, y)
unsafe extern "C" fn on_text_read(source: *mut gobject::GObject, result: *mut gio::GAsyncResult, data: *mut c_void) {
    let job = data as *mut ReadJob;
    let mut error: *mut gl::GError = null_mut();
    let text = gdk::gdk_clipboard_read_text_finish(source.cast(), result, &mut error);
    if !error.is_null() {
        gl::g_error_free(error);
    }
    let p = root_page((*job).root);
    if !text.is_null() && *text != 0 && page_still(p, (*job).generation) {
        let valid = gl::g_utf8_make_valid(text, -1);
        canvas_page_new_text_box(p, (*job).x, (*job).y, valid);
        gl::g_free(valid.cast());
    }
    gl::g_free(text.cast());
    read_job_free(job);
}

unsafe fn paste_text(p: *mut CanvasPage, x: c_int, y: c_int) -> bool {
    if (*p).dir.is_null() {
        return false;
    }
    let clip = gtk::gtk_widget_get_clipboard((*p).root);
    if canvas_media_clipboard_has_text(clip) == 0 {
        return false;
    }
    let job = read_job(p, x, y);
    gdk::gdk_clipboard_read_text_async(clip, null_mut(), Some(on_text_read), job.cast());
    true
}

/// TRUE if canvas_clip_paste_at() has something to paste
///
/// # Safety
/// `p` the page.
#[no_mangle]
pub unsafe extern "C" fn canvas_clip_can_paste(p: *mut CanvasPage) -> Gboolean {
    if (*p).dir.is_null() {
        return FALSE;
    }
    let clip = gtk::gtk_widget_get_clipboard((*p).root);
    (gdk::gdk_content_formats_contain_mime_type(gdk::gdk_clipboard_get_formats(clip), CLIP_MIME.as_ptr()) != 0
        || canvas_media_clipboard_has_picture(clip) != 0
        || canvas_media_clipboard_has_text(clip) != 0) as Gboolean
}

/// Paste of the context menu, at (x, y): copied blocks, else a picture,
/// else text as a new text box; FALSE when the clipboard holds none
///
/// # Safety
/// `p` the page.
#[no_mangle]
pub unsafe extern "C" fn canvas_clip_paste_at(p: *mut CanvasPage, x: c_int, y: c_int) -> Gboolean {
    (paste_blocks(p, true, x, y) || canvas_clip_paste_picture(p, x, y) != 0 || paste_text(p, x, y)) as Gboolean
}

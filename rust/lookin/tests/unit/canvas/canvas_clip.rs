//! canvas_clip: the selected blocks copied (their note and page.xml, their
//! Markdown text), cut, duplicated a little lower right; blocks pasted at
//! the pointer, away from where they were, or at a place, pictures
//! following from another note; a picture or text pasted as a new block;
//! what can be pasted; a paste dropped when another note was opened
//! meanwhile (or the note gone); the Markdown text not the XML; blocks with
//! no note line or broken (a warning); blocks before a picture; no picture
//! pasted without a note.

use crate::support::canvas_page_test::{page_test_close, page_test_doc, page_test_items, page_test_open, page_test_png, page_test_run, PageTest};
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, setenv, Suite};
use gtk4::ffi as g;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use glib::ffi::{gpointer, GBytes};
use glib::gobject_ffi::{g_object_unref, GObject};
use lookin::canvas::canvas_clip::*;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_item::canvas_item_select;
use lookin::canvas::canvas_page::*;
use lookin::canvas::canvas_page_private::*;
use lookin::glib::ptr_array_items;
use std::ffi::{c_char, CStr};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "canvas_clip",
    display: true,
    cases: &[
        ("copy", copy),
        ("duplicate", duplicate),
        ("paste", paste),
        ("other_note", other_note),
        ("picture_text", picture_text),
        ("more", more),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// CLIP_MIME of canvas_clip.rs (private there)
const CLIP_MIME: &CStr = c"application/x-lookinfiles-canvas";

struct Read {
    done: bool,
    out: *mut gio::GOutputStream,
    bytes: *mut GBytes,
}

unsafe extern "C" fn on_splice_done(source: *mut GObject, result: *mut gio::GAsyncResult, data: gpointer) {
    let r = &mut *(data as *mut Read);
    if gio::g_output_stream_splice_finish(source.cast(), result, null_mut()) >= 0 {
        r.bytes = gio::g_memory_output_stream_steal_as_bytes(r.out.cast());
    }
    g_object_unref(r.out.cast());
    r.done = true;
}

unsafe extern "C" fn on_read_done(source: *mut GObject, result: *mut gio::GAsyncResult, data: gpointer) {
    let r = &mut *(data as *mut Read);
    let input = gdk::gdk_clipboard_read_finish(source.cast(), result, null_mut(), null_mut());
    assert!(!input.is_null());
    r.out = gio::g_memory_output_stream_new_resizable();
    gio::g_output_stream_splice_async(
        r.out,
        input,
        gio::G_OUTPUT_STREAM_SPLICE_CLOSE_SOURCE | gio::G_OUTPUT_STREAM_SPLICE_CLOSE_TARGET,
        glib::ffi::G_PRIORITY_DEFAULT,
        null_mut(),
        Some(on_splice_done),
        data,
    );
    g_object_unref(input.cast());
}

unsafe extern "C" fn on_text_done(source: *mut GObject, result: *mut gio::GAsyncResult, data: gpointer) {
    let r = &mut *(data as *mut Read);
    let text = gdk::gdk_clipboard_read_text_finish(source.cast(), result, null_mut());
    if !text.is_null() {
        r.bytes = glib::ffi::g_bytes_new_take(text.cast(), libc::strlen(text) + 1);
    }
    r.done = true;
}

/// r is written by the callbacks through its pointer while this waits:
/// read through it, never through a reference
fn wait_read(r: *mut Read) {
    // SAFETY: the default main context; r live, read volatile
    unsafe {
        let done = || std::ptr::read_volatile(&raw const (*r).done);
        let end = glib::ffi::g_get_monotonic_time() + 3 * glib::ffi::G_USEC_PER_SEC as i64;
        while !done() && glib::ffi::g_get_monotonic_time() < end {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
        }
        assert!(done());
    }
}

/// The bytes of b as a string
fn bytes_str(b: *mut GBytes) -> String {
    // SAFETY: live bytes
    unsafe {
        let mut n = 0usize;
        let d = glib::ffi::g_bytes_get_data(b, &mut n) as *const u8;
        String::from_utf8_lossy(std::slice::from_raw_parts(d, n)).into_owned()
    }
}

/// The blocks in the clipboard
fn clip_blocks(clip: *mut gdk::GdkClipboard) -> String {
    let mimes = [CLIP_MIME.as_ptr(), null()];
    let mut r = Read { done: false, out: null_mut(), bytes: null_mut() };
    // SAFETY: r outlives the read (waited for below)
    unsafe {
        gdk::gdk_clipboard_read_async(clip, mimes.as_ptr() as *mut *const c_char, glib::ffi::G_PRIORITY_DEFAULT, null_mut(), Some(on_read_done), (&mut r as *mut Read).cast());
    }
    wait_read(&mut r);
    assert!(!r.bytes.is_null());
    let s = bytes_str(r.bytes);
    // SAFETY: the bytes read, ours
    unsafe { glib::ffi::g_bytes_unref(r.bytes) };
    s
}

fn clip_text(clip: *mut gdk::GdkClipboard) -> Option<String> {
    let mut r = Read { done: false, out: null_mut(), bytes: null_mut() };
    // SAFETY: r outlives the read (waited for below)
    unsafe { gdk::gdk_clipboard_read_text_async(clip, null_mut(), Some(on_text_done), (&mut r as *mut Read).cast()) };
    wait_read(&mut r);
    if r.bytes.is_null() {
        return None;
    }
    // SAFETY: a NUL-ended string's bytes, ours
    unsafe {
        let s = borrowed(glib::ffi::g_bytes_get_data(r.bytes, null_mut()) as *const c_char).map(str::to_string);
        glib::ffi::g_bytes_unref(r.bytes);
        s
    }
}

/// Two shapes and a text box
fn open_page() -> PageTest {
    // SAFETY: a new document and its blocks
    unsafe {
        let doc = canvas_doc_new();
        canvas_doc_add_shape(doc, 100, 120, 80, 60, CANVAS_SHAPE_RECT);
        canvas_doc_add_shape(doc, 300, 200, 40, 40, CANVAS_SHAPE_ELLIPSE);
        canvas_doc_add_text(doc, 50, 400, 200, c"Hello".as_ptr());
        page_test_open(doc)
    }
}

fn block<'a>(doc: *mut CanvasDoc, i: usize) -> &'a CanvasBlock {
    // SAFETY: the document's blocks, alive until it is freed
    unsafe {
        let b = ptr_array_items::<CanvasBlock>((*doc).blocks);
        assert!(i < b.len());
        &*b[i]
    }
}

fn len(doc: *mut CanvasDoc) -> u32 {
    // SAFETY: a live document
    unsafe { (*(*doc).blocks).len }
}

fn free(doc: *mut CanvasDoc) {
    // SAFETY: a document freed once
    unsafe { canvas_doc_free(doc) };
}

fn n_blocks(t: &PageTest) -> u32 {
    let doc = page_test_doc(t);
    let n = len(doc);
    free(doc);
    n
}

fn clipboard(t: &PageTest) -> *mut gdk::GdkClipboard {
    // SAFETY: the test's page root
    unsafe { g::gtk_widget_get_clipboard((*t.page).root) }
}

fn dir_str(t: &PageTest) -> &str {
    t.dir.to_str().unwrap()
}

fn copy() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let clip = clipboard(&t);
    // SAFETY: the test's page and its items
    unsafe {
        gdk::gdk_clipboard_set_content(clip, null_mut());
        canvas_page_selection_clear(p);
        canvas_page_deselect(p);
        // Nothing selected: nothing copied
        assert_eq!(canvas_clip_copy(p, 0), 0);
        assert_eq!(canvas_clip_can_paste(p), 0);
        let items = page_test_items(&t);
        assert_eq!(items.len(), 3);
        canvas_item_select(items[2]);
        canvas_page_select_toggle(p, items[0]);
        assert_ne!(canvas_clip_copy(p, 0), 0);
        let f = gdk::gdk_clipboard_get_formats(clip);
        assert_ne!(gdk::gdk_content_formats_contain_mime_type(f, CLIP_MIME.as_ptr()), 0);
        assert_ne!(gdk::gdk_content_formats_contain_gtype(f, glib::gobject_ffi::G_TYPE_STRING), 0);
        assert_ne!(canvas_clip_can_paste(p), 0);
        // The note on the first line, then the blocks in page order
        let data = clip_blocks(clip);
        let head = format!("{}\n", dir_str(&t));
        assert!(data.starts_with(&head));
        let rest = cstr(&data[head.len()..]);
        let doc = canvas_doc_parse(rest.as_ptr(), -1, null_mut());
        assert!(!doc.is_null());
        assert_eq!(len(doc), 2);
        assert_eq!(block(doc, 0).kind, CANVAS_BLOCK_SHAPE);
        assert_eq!(block(doc, 0).x, 100);
        assert_eq!(block(doc, 1).kind, CANVAS_BLOCK_TEXT);
        free(doc);
        // Their text for other applications
        let text = clip_text(clip).unwrap();
        assert!(text.contains("Hello"));
        assert_eq!(n_blocks(&t), 3);
        // Cut: copied, then removed
        canvas_item_select(items[1]);
        assert_ne!(canvas_clip_copy(p, 1), 0);
        assert_eq!(n_blocks(&t), 2);
        let data = clip_blocks(clip);
        assert!(data.contains("ellipse"));
        // No note open: nothing
        let dir = (*p).dir;
        (*p).dir = null_mut();
        canvas_page_select_all(p);
        assert_eq!(canvas_clip_copy(p, 1), 0);
        assert_eq!(canvas_clip_can_paste(p), 0);
        assert_eq!(canvas_clip_paste(p), 0);
        assert_eq!(canvas_clip_paste_at(p, 1, 1), 0);
        canvas_clip_duplicate(p);
        (*p).dir = dir;
        assert_eq!(n_blocks(&t), 2);
    }
    page_test_close(t);
}

fn duplicate() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    // SAFETY: the test's page and its items
    unsafe {
        let items = page_test_items(&t);
        canvas_item_select(items[0]);
        canvas_page_select_toggle(p, items[1]);
        canvas_clip_duplicate(p);
        let doc = page_test_doc(&t);
        assert_eq!(len(doc), 5);
        assert_eq!(block(doc, 3).x, 116);
        assert_eq!(block(doc, 3).y, 136);
        assert_eq!(block(doc, 4).x, 316);
        assert_eq!(block(doc, 4).y, 216);
        free(doc);
        // The copies are selected
        let sel = canvas_page_selected(p);
        assert_eq!((*sel).len, 2);
        let items = page_test_items(&t);
        assert_ne!(canvas_page_is_selected(p, items[3]), 0);
        assert_ne!(canvas_page_is_selected(p, items[4]), 0);
        glib::ffi::g_ptr_array_unref(sel.cast());
        // Nothing selected: nothing
        canvas_page_selection_clear(p);
        canvas_page_deselect(p);
        canvas_clip_duplicate(p);
        assert_eq!(n_blocks(&t), 5);
    }
    page_test_close(t);
}

/// The clipboard set to these bytes as blocks
fn set_blocks(clip: *mut gdk::GdkClipboard, data: &[u8]) {
    // SAFETY: bytes copied; the provider handed to the clipboard
    unsafe {
        let bytes = glib::ffi::g_bytes_new(data.as_ptr().cast(), data.len());
        let pr = gdk::gdk_content_provider_new_for_bytes(CLIP_MIME.as_ptr(), bytes);
        gdk::gdk_clipboard_set_content(clip, pr);
        g_object_unref(pr.cast());
        glib::ffi::g_bytes_unref(bytes);
    }
}

fn paste() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    // SAFETY: the test's page and its items
    unsafe {
        let items = page_test_items(&t);
        canvas_item_select(items[0]);
        canvas_page_select_toggle(p, items[1]);
        assert_ne!(canvas_clip_copy(p, 0), 0);
        // Away from the pointer: a little lower right of where they were
        (*p).pointer_in = 0;
        assert_ne!(canvas_clip_paste(p), 0);
        assert_eq!(n_blocks(&t), 3); // read later
        page_test_run(200);
        let doc = page_test_doc(&t);
        assert_eq!(len(doc), 5);
        assert_eq!(block(doc, 3).x, 116);
        assert_eq!(block(doc, 4).y, 216);
        free(doc);
        // At the pointer: their top-left corner there
        (*p).pointer_in = 1;
        (*p).pointer_x = 500.7;
        (*p).pointer_y = 40.2;
        assert_ne!(canvas_clip_paste(p), 0);
        page_test_run(200);
        let doc = page_test_doc(&t);
        assert_eq!(len(doc), 7);
        assert_eq!(block(doc, 5).x, 500);
        assert_eq!(block(doc, 5).y, 40);
        assert_eq!(block(doc, 6).x, 700);
        assert_eq!(block(doc, 6).y, 120);
        free(doc);
        // At a place (the context menu), kept on the page
        assert_ne!(canvas_clip_paste_at(p, -150, 10), 0);
        page_test_run(200);
        let doc = page_test_doc(&t);
        assert_eq!(len(doc), 9);
        assert_eq!(block(doc, 7).x, 0);
        assert_eq!(block(doc, 7).y, 10);
        assert_eq!(block(doc, 8).x, 50);
        assert_eq!(block(doc, 8).y, 90);
        free(doc);
        // Another note opened while they are read: dropped
        assert_ne!(canvas_clip_paste_at(p, 10, 10), 0);
        let dir = glib::ffi::g_strdup((*p).dir);
        canvas_page_load(p, dir, c"Note".as_ptr());
        page_test_run(200);
        assert_eq!(n_blocks(&t), 9);
        // The page closed meanwhile: dropped too
        assert_ne!(canvas_clip_paste(p), 0);
        (*p).closed = 1;
        page_test_run(200);
        (*p).closed = 0;
        assert_eq!(n_blocks(&t), 9);
        glib::ffi::g_free(dir.cast());
        // Blocks of no note (no first line): nothing
        let clip = clipboard(&t);
        set_blocks(clip, b"<canvas/>");
        assert_ne!(canvas_clip_can_paste(p), 0);
        assert_ne!(canvas_clip_paste(p), 0);
        page_test_run(200);
        assert_eq!(n_blocks(&t), 9);
        // Nothing in the clipboard
        gdk::gdk_clipboard_set_content(clip, null_mut());
        assert_eq!(canvas_clip_paste(p), 0);
        assert_eq!(canvas_clip_paste_at(p, 0, 0), 0);
        assert_eq!(canvas_clip_paste_picture(p, 0, 0), 0);
    }
    page_test_close(t);
}

/// The XML of a document (freed)
fn to_xml(doc: *mut CanvasDoc) -> String {
    // SAFETY: a document handed over; the XML ours
    unsafe {
        let xml = crate::support::owned(canvas_doc_to_xml(doc)).unwrap();
        canvas_doc_free(doc);
        xml
    }
}

fn other_note() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    // Blocks of another note with a picture: the picture copied over
    let other = t.base.join("other");
    let png = other.join("media").join("0001.png");
    page_test_png(&png, 6, 4, 0xff0000ff);
    // SAFETY: the test's page; a new document
    unsafe {
        let doc = canvas_doc_new();
        canvas_doc_add_image(doc, 30, 40, 60, 40, c"media/0001.png".as_ptr());
        canvas_doc_add_shape(doc, 130, 40, 20, 20, CANVAS_SHAPE_DIAMOND);
        let xml = to_xml(doc);
        let data = format!("{}\n{}", other.to_str().unwrap(), xml);
        set_blocks(clipboard(&t), data.as_bytes());
        assert_ne!(canvas_clip_paste_at(p, 200, 300), 0);
        page_test_run(200);
        let doc = page_test_doc(&t);
        assert_eq!(len(doc), 5);
        let img = block(doc, 3);
        assert_eq!(img.kind, CANVAS_BLOCK_IMAGE);
        assert_eq!(img.x, 200);
        assert_eq!(img.y, 300);
        assert_eq!(borrowed(img.src), Some("media/0001.png"));
        assert_eq!(block(doc, 4).x, 300);
        let copied = t.dir.join(borrowed(img.src).unwrap());
        assert!(copied.is_file());
        free(doc);
    }
    page_test_close(t);
}

/// A 60 x 40 green texture (and its pixbuf, to unref)
fn green_texture() -> (*mut gdk::GdkTexture, *mut gtk4::gdk_pixbuf::ffi::GdkPixbuf) {
    use gtk4::gdk_pixbuf::ffi as px;
    // SAFETY: new objects handed to the caller
    unsafe {
        let pb = px::gdk_pixbuf_new(px::GDK_COLORSPACE_RGB, 0, 8, 60, 40);
        px::gdk_pixbuf_fill(pb, 0x00ff00ff);
        (gdk::gdk_texture_new_for_pixbuf(pb), pb)
    }
}

fn picture_text() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let clip = clipboard(&t);
    // SAFETY: the test's page; new objects freed here
    unsafe {
        // A picture: a new picture block at the place, its file in media/
        let (tex, pb) = green_texture();
        gdk::gdk_clipboard_set_texture(clip, tex);
        assert_ne!(canvas_clip_can_paste(p), 0);
        assert_eq!(canvas_clip_paste(p), 0);
        assert_ne!(canvas_clip_paste_picture(p, 70, 80), 0);
        page_test_run(300);
        let doc = page_test_doc(&t);
        assert_eq!(len(doc), 4);
        let img = block(doc, 3);
        assert_eq!(img.kind, CANVAS_BLOCK_IMAGE);
        assert_eq!(img.x, 70);
        assert_eq!(img.y, 80);
        assert_eq!(img.w, 60);
        assert_eq!(img.h, 40);
        assert!(t.dir.join(borrowed(img.src).unwrap()).is_file());
        free(doc);
        // paste_at: the picture too
        assert_ne!(canvas_clip_paste_at(p, 5, 6), 0);
        page_test_run(300);
        let doc = page_test_doc(&t);
        assert_eq!(len(doc), 5);
        assert_eq!(block(doc, 4).kind, CANVAS_BLOCK_IMAGE);
        assert_eq!(block(doc, 4).x, 5);
        free(doc);
        // Another note opened meanwhile: dropped
        assert_ne!(canvas_clip_paste_picture(p, 5, 6), 0);
        let dir = glib::ffi::g_strdup((*p).dir);
        canvas_page_load(p, dir, c"Note".as_ptr());
        page_test_run(300);
        assert_eq!(n_blocks(&t), 5);
        g_object_unref(tex.cast());
        g_object_unref(pb.cast());
        // Text: a new text box at the place, made valid UTF-8
        gdk::gdk_clipboard_set_text(clip, c"pasted \xff text".as_ptr());
        assert_ne!(canvas_clip_can_paste(p), 0);
        assert_eq!(canvas_clip_paste_picture(p, 0, 0), 0);
        assert_ne!(canvas_clip_paste_at(p, 90, 110), 0);
        page_test_run(300);
        let doc = page_test_doc(&t);
        assert_eq!(len(doc), 6);
        let b = block(doc, 5);
        assert_eq!(b.kind, CANVAS_BLOCK_TEXT);
        assert_eq!(b.x, 90);
        assert_eq!(b.y, 110);
        assert_ne!(glib::ffi::g_utf8_validate(b.text.cast(), -1, null_mut()), 0);
        let text = CStr::from_ptr(b.text).to_bytes();
        assert!(text.starts_with(b"pasted "));
        assert!(text.ends_with(b" text"));
        free(doc);
        // Text read while another note is opened: dropped
        assert_ne!(canvas_clip_paste_at(p, 90, 110), 0);
        canvas_page_load(p, dir, c"Note".as_ptr());
        page_test_run(300);
        assert_eq!(n_blocks(&t), 6);
        // Empty text: nothing
        gdk::gdk_clipboard_set_text(clip, c"".as_ptr());
        assert_ne!(canvas_clip_paste_at(p, 90, 110), 0);
        page_test_run(300);
        assert_eq!(n_blocks(&t), 6);
        glib::ffi::g_free(dir.cast());
    }
    page_test_close(t);
}

fn more() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p = t.page;
    let clip = clipboard(&t);
    // SAFETY: the test's page and its items; new objects freed here
    unsafe {
        let items = page_test_items(&t);
        assert_eq!(items.len(), 3);
        // The text for other applications is Markdown, not the page's XML
        canvas_item_select(items[2]);
        assert_ne!(canvas_clip_copy(p, 0), 0);
        let text = clip_text(clip).unwrap();
        assert!(text.contains("Hello"));
        assert!(!text.contains('<'));
        // Blocks with no note line at all: nothing pasted
        let doc = canvas_doc_new();
        canvas_doc_add_shape(doc, 10, 10, 30, 30, CANVAS_SHAPE_RECT);
        let xml = to_xml(doc).replace('\n', " ");
        set_blocks(clip, xml.as_bytes());
        assert_ne!(canvas_clip_paste(p), 0);
        page_test_run(200);
        assert_eq!(n_blocks(&t), 3);
        // Broken blocks: a warning, nothing pasted
        let broken = format!("{}\n<page><block kind=", dir_str(&t));
        set_blocks(clip, broken.as_bytes());
        glib::ffi::g_test_expect_message(null(), glib::ffi::G_LOG_LEVEL_WARNING, c"canvas: cannot paste the blocks: *".as_ptr());
        assert_ne!(canvas_clip_paste(p), 0);
        page_test_run(200);
        glib::ffi::g_test_assert_expected_messages_internal(null(), c"canvas_clip.rs".as_ptr(), line!() as i32, null());
        assert_eq!(n_blocks(&t), 3);
        // Blocks and a picture at once: the blocks are pasted
        let data = format!("{}\n{}", dir_str(&t), xml);
        let bytes = glib::ffi::g_bytes_new(data.as_ptr().cast(), data.len());
        let (tex, pb) = green_texture();
        let mut both = [
            gdk::gdk_content_provider_new_for_bytes(CLIP_MIME.as_ptr(), bytes),
            gdk::gdk_content_provider_new_typed(gdk::gdk_texture_get_type(), tex),
        ];
        let u = gdk::gdk_content_provider_new_union(both.as_mut_ptr(), 2);
        gdk::gdk_clipboard_set_content(clip, u);
        g_object_unref(u.cast());
        glib::ffi::g_bytes_unref(bytes);
        assert_ne!(canvas_clip_paste_at(p, 400, 300), 0);
        page_test_run(300);
        let doc = page_test_doc(&t);
        assert_eq!(len(doc), 4);
        assert_eq!(block(doc, 3).kind, CANVAS_BLOCK_SHAPE);
        assert_eq!(block(doc, 3).x, 400);
        free(doc);
        // A picture, the page without a note: nothing; the note gone while
        // it is read: dropped, no file written
        gdk::gdk_clipboard_set_texture(clip, tex);
        let dir = (*p).dir;
        (*p).dir = null_mut();
        assert_eq!(canvas_clip_paste_picture(p, 5, 6), 0);
        (*p).dir = dir;
        assert_ne!(canvas_clip_paste_picture(p, 5, 6), 0);
        (*p).dir = null_mut();
        page_test_run(300);
        (*p).dir = dir;
        assert_eq!(n_blocks(&t), 4);
        let media = t.dir.join("media");
        assert!(std::fs::read_dir(&media).map_or(true, |mut d| d.next().is_none()));
        g_object_unref(tex.cast());
        g_object_unref(pb.cast());
    }
    page_test_close(t);
}

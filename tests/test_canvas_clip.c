/* Unit tests of canvas_clip (rust/lookin/src/canvas/canvas_clip.rs): the
 * selected blocks copied (their note and page.xml, their Markdown text),
 * cut, duplicated a little lower right; blocks pasted at the pointer, away
 * from where they were, or at a place, pictures following from another
 * note; a picture or text pasted as a new block; what can be pasted; a
 * paste dropped when another note was opened meanwhile (or the note gone);
 * the Markdown text not the XML; blocks with no note line or broken (a
 * warning); blocks before a picture; no picture pasted without a note.
 * Needs a display: skipped without one. */
#include "display_test.h"

#include "canvas/canvas_clip.h"
#include "canvas_page_test.h"

#define CLIP_MIME "application/x-lookinfiles-canvas"

typedef struct {
    gboolean done;
    GOutputStream* out;
    GBytes* bytes;
} Read;

static void on_splice_done(GObject* source, GAsyncResult* result, gpointer data) {
    Read* r = data;
    if (g_output_stream_splice_finish(G_OUTPUT_STREAM(source), result, NULL) >= 0) {
        r->bytes = g_memory_output_stream_steal_as_bytes(G_MEMORY_OUTPUT_STREAM(r->out));
    }
    g_object_unref(r->out);
    r->done = TRUE;
}

static void on_read_done(GObject* source, GAsyncResult* result, gpointer data) {
    Read* r = data;
    GInputStream* in = gdk_clipboard_read_finish(GDK_CLIPBOARD(source), result, NULL, NULL);
    g_assert_nonnull(in);
    r->out = g_memory_output_stream_new_resizable();
    g_output_stream_splice_async(r->out, in, G_OUTPUT_STREAM_SPLICE_CLOSE_SOURCE | G_OUTPUT_STREAM_SPLICE_CLOSE_TARGET,
                                 G_PRIORITY_DEFAULT, NULL, on_splice_done, r);
    g_object_unref(in);
}

static void on_text_done(GObject* source, GAsyncResult* result, gpointer data) {
    Read* r = data;
    gchar* text = gdk_clipboard_read_text_finish(GDK_CLIPBOARD(source), result, NULL);
    if (text != NULL) r->bytes = g_bytes_new_take(text, strlen(text) + 1);
    r->done = TRUE;
}

static void wait_read(Read* r) {
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while (!r->done && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_true(r->done);
}

/* The blocks in the clipboard (free it) */
static gchar* clip_blocks(GdkClipboard* clip) {
    static const gchar* MIMES[] = {CLIP_MIME, NULL};
    Read r = {0};
    gdk_clipboard_read_async(clip, MIMES, G_PRIORITY_DEFAULT, NULL, on_read_done, &r);
    wait_read(&r);
    g_assert_nonnull(r.bytes);
    gchar* s = g_strndup(g_bytes_get_data(r.bytes, NULL), g_bytes_get_size(r.bytes));
    g_bytes_unref(r.bytes);
    return s;
}

static gchar* clip_text(GdkClipboard* clip) {
    Read r = {0};
    gdk_clipboard_read_text_async(clip, NULL, on_text_done, &r);
    wait_read(&r);
    gchar* s = r.bytes != NULL ? g_strdup(g_bytes_get_data(r.bytes, NULL)) : NULL;
    if (r.bytes != NULL) g_bytes_unref(r.bytes);
    return s;
}

/* Two shapes and a text box */
static void open_page(PageTest* t) {
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_shape(doc, 100, 120, 80, 60, CANVAS_SHAPE_RECT);
    canvas_doc_add_shape(doc, 300, 200, 40, 40, CANVAS_SHAPE_ELLIPSE);
    canvas_doc_add_text(doc, 50, 400, 200, "Hello");
    page_test_open(t, doc);
}

static CanvasBlock* block(CanvasDoc* doc, guint i) {
    g_assert_cmpuint(i, <, doc->blocks->len);
    return g_ptr_array_index(doc->blocks, i);
}

static guint n_blocks(PageTest* t) {
    CanvasDoc* doc = page_test_doc(t);
    guint n = doc->blocks->len;
    canvas_doc_free(doc);
    return n;
}

static void test_copy(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    GdkClipboard* clip = gtk_widget_get_clipboard(p->root);
    gdk_clipboard_set_content(clip, NULL);
    canvas_page_selection_clear(p);
    canvas_page_deselect(p);
    /* Nothing selected: nothing copied */
    g_assert_false(canvas_clip_copy(p, FALSE));
    g_assert_false(canvas_clip_can_paste(p));
    CanvasItem* items[8];
    g_assert_cmpuint(page_test_items(&t, items, 8), ==, 3);
    canvas_item_select(items[2]);
    canvas_page_select_toggle(p, items[0]);
    g_assert_true(canvas_clip_copy(p, FALSE));
    GdkContentFormats* f = gdk_clipboard_get_formats(clip);
    g_assert_true(gdk_content_formats_contain_mime_type(f, CLIP_MIME));
    g_assert_true(gdk_content_formats_contain_gtype(f, G_TYPE_STRING));
    g_assert_true(canvas_clip_can_paste(p));
    /* The note on the first line, then the blocks in page order */
    gchar* data = clip_blocks(clip);
    gchar* head = g_strconcat(t.dir, "\n", NULL);
    g_assert_true(g_str_has_prefix(data, head));
    CanvasDoc* doc = canvas_doc_parse(data + strlen(head), -1, NULL);
    g_assert_nonnull(doc);
    g_assert_cmpuint(doc->blocks->len, ==, 2);
    g_assert_cmpint(block(doc, 0)->kind, ==, CANVAS_BLOCK_SHAPE);
    g_assert_cmpint(block(doc, 0)->x, ==, 100);
    g_assert_cmpint(block(doc, 1)->kind, ==, CANVAS_BLOCK_TEXT);
    canvas_doc_free(doc);
    g_free(head);
    g_free(data);
    /* Their text for other applications */
    gchar* text = clip_text(clip);
    g_assert_nonnull(strstr(text, "Hello"));
    g_free(text);
    g_assert_cmpuint(n_blocks(&t), ==, 3);
    /* Cut: copied, then removed */
    canvas_item_select(items[1]);
    g_assert_true(canvas_clip_copy(p, TRUE));
    g_assert_cmpuint(n_blocks(&t), ==, 2);
    data = clip_blocks(clip);
    g_assert_nonnull(strstr(data, "ellipse"));
    g_free(data);
    /* No note open: nothing */
    gchar* dir = p->dir;
    p->dir = NULL;
    canvas_page_select_all(p);
    g_assert_false(canvas_clip_copy(p, TRUE));
    g_assert_false(canvas_clip_can_paste(p));
    g_assert_false(canvas_clip_paste(p));
    g_assert_false(canvas_clip_paste_at(p, 1, 1));
    canvas_clip_duplicate(p);
    p->dir = dir;
    g_assert_cmpuint(n_blocks(&t), ==, 2);
    page_test_close(&t);
}

static void test_duplicate(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    CanvasItem* items[8];
    page_test_items(&t, items, 8);
    canvas_item_select(items[0]);
    canvas_page_select_toggle(p, items[1]);
    canvas_clip_duplicate(p);
    CanvasDoc* doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 5);
    g_assert_cmpint(block(doc, 3)->x, ==, 116);
    g_assert_cmpint(block(doc, 3)->y, ==, 136);
    g_assert_cmpint(block(doc, 4)->x, ==, 316);
    g_assert_cmpint(block(doc, 4)->y, ==, 216);
    canvas_doc_free(doc);
    /* The copies are selected */
    GPtrArray* sel = canvas_page_selected(p);
    g_assert_cmpuint(sel->len, ==, 2);
    page_test_items(&t, items, 8);
    g_assert_true(canvas_page_is_selected(p, items[3]));
    g_assert_true(canvas_page_is_selected(p, items[4]));
    g_ptr_array_unref(sel);
    /* Nothing selected: nothing */
    canvas_page_selection_clear(p);
    canvas_page_deselect(p);
    canvas_clip_duplicate(p);
    g_assert_cmpuint(n_blocks(&t), ==, 5);
    page_test_close(&t);
}

static void test_paste(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    CanvasItem* items[16];
    page_test_items(&t, items, 16);
    canvas_item_select(items[0]);
    canvas_page_select_toggle(p, items[1]);
    g_assert_true(canvas_clip_copy(p, FALSE));
    /* Away from the pointer: a little lower right of where they were */
    p->pointer_in = FALSE;
    g_assert_true(canvas_clip_paste(p));
    g_assert_cmpuint(n_blocks(&t), ==, 3); /* read later */
    page_test_run(200);
    CanvasDoc* doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 5);
    g_assert_cmpint(block(doc, 3)->x, ==, 116);
    g_assert_cmpint(block(doc, 4)->y, ==, 216);
    canvas_doc_free(doc);
    /* At the pointer: their top-left corner there */
    p->pointer_in = TRUE;
    p->pointer_x = 500.7;
    p->pointer_y = 40.2;
    g_assert_true(canvas_clip_paste(p));
    page_test_run(200);
    doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 7);
    g_assert_cmpint(block(doc, 5)->x, ==, 500);
    g_assert_cmpint(block(doc, 5)->y, ==, 40);
    g_assert_cmpint(block(doc, 6)->x, ==, 700);
    g_assert_cmpint(block(doc, 6)->y, ==, 120);
    canvas_doc_free(doc);
    /* At a place (the context menu), kept on the page */
    g_assert_true(canvas_clip_paste_at(p, -150, 10));
    page_test_run(200);
    doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 9);
    g_assert_cmpint(block(doc, 7)->x, ==, 0);
    g_assert_cmpint(block(doc, 7)->y, ==, 10);
    g_assert_cmpint(block(doc, 8)->x, ==, 50);
    g_assert_cmpint(block(doc, 8)->y, ==, 90);
    canvas_doc_free(doc);
    /* Another note opened while they are read: dropped */
    g_assert_true(canvas_clip_paste_at(p, 10, 10));
    gchar* dir = g_strdup(p->dir);
    canvas_page_load(p, dir, "Note");
    page_test_run(200);
    g_assert_cmpuint(n_blocks(&t), ==, 9);
    /* The page closed meanwhile: dropped too */
    g_assert_true(canvas_clip_paste(p));
    p->closed = TRUE;
    page_test_run(200);
    p->closed = FALSE;
    g_assert_cmpuint(n_blocks(&t), ==, 9);
    g_free(dir);
    /* Blocks of no note (no first line): nothing */
    GdkClipboard* clip = gtk_widget_get_clipboard(p->root);
    GBytes* bytes = g_bytes_new_static("<canvas/>", 9);
    GdkContentProvider* pr = gdk_content_provider_new_for_bytes(CLIP_MIME, bytes);
    gdk_clipboard_set_content(clip, pr);
    g_object_unref(pr);
    g_bytes_unref(bytes);
    g_assert_true(canvas_clip_can_paste(p));
    g_assert_true(canvas_clip_paste(p));
    page_test_run(200);
    g_assert_cmpuint(n_blocks(&t), ==, 9);
    /* Nothing in the clipboard */
    gdk_clipboard_set_content(clip, NULL);
    g_assert_false(canvas_clip_paste(p));
    g_assert_false(canvas_clip_paste_at(p, 0, 0));
    g_assert_false(canvas_clip_paste_picture(p, 0, 0));
    page_test_close(&t);
}

static void test_other_note(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    /* Blocks of another note with a picture: the picture copied over */
    gchar* other = g_build_filename(t.base, "other", NULL);
    gchar* png = g_build_filename(other, "media", "0001.png", NULL);
    page_test_png(png, 6, 4, 0xff0000ff);
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_image(doc, 30, 40, 60, 40, "media/0001.png");
    canvas_doc_add_shape(doc, 130, 40, 20, 20, CANVAS_SHAPE_DIAMOND);
    gchar* xml = canvas_doc_to_xml(doc);
    canvas_doc_free(doc);
    gchar* data = g_strconcat(other, "\n", xml, NULL);
    GBytes* bytes = g_bytes_new_take(data, strlen(data));
    GdkContentProvider* pr = gdk_content_provider_new_for_bytes(CLIP_MIME, bytes);
    GdkClipboard* clip = gtk_widget_get_clipboard(p->root);
    gdk_clipboard_set_content(clip, pr);
    g_object_unref(pr);
    g_bytes_unref(bytes);
    g_free(xml);
    g_assert_true(canvas_clip_paste_at(p, 200, 300));
    page_test_run(200);
    doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 5);
    CanvasBlock* img = block(doc, 3);
    g_assert_cmpint(img->kind, ==, CANVAS_BLOCK_IMAGE);
    g_assert_cmpint(img->x, ==, 200);
    g_assert_cmpint(img->y, ==, 300);
    g_assert_cmpstr(img->src, ==, "media/0001.png");
    g_assert_cmpint(block(doc, 4)->x, ==, 300);
    gchar* copied = g_build_filename(t.dir, img->src, NULL);
    g_assert_true(g_file_test(copied, G_FILE_TEST_IS_REGULAR));
    g_free(copied);
    canvas_doc_free(doc);
    g_free(png);
    g_free(other);
    page_test_close(&t);
}

static void test_picture_text(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    GdkClipboard* clip = gtk_widget_get_clipboard(p->root);
    /* A picture: a new picture block at the place, its file in media/ */
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 60, 40);
    gdk_pixbuf_fill(pb, 0x00ff00ff);
    GdkTexture* tex = gdk_texture_new_for_pixbuf(pb);
    gdk_clipboard_set_texture(clip, tex);
    g_assert_true(canvas_clip_can_paste(p));
    g_assert_false(canvas_clip_paste(p));
    g_assert_true(canvas_clip_paste_picture(p, 70, 80));
    page_test_run(300);
    CanvasDoc* doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 4);
    CanvasBlock* img = block(doc, 3);
    g_assert_cmpint(img->kind, ==, CANVAS_BLOCK_IMAGE);
    g_assert_cmpint(img->x, ==, 70);
    g_assert_cmpint(img->y, ==, 80);
    g_assert_cmpint(img->w, ==, 60);
    g_assert_cmpint(img->h, ==, 40);
    gchar* file = g_build_filename(t.dir, img->src, NULL);
    g_assert_true(g_file_test(file, G_FILE_TEST_IS_REGULAR));
    g_free(file);
    canvas_doc_free(doc);
    /* paste_at: the picture too */
    g_assert_true(canvas_clip_paste_at(p, 5, 6));
    page_test_run(300);
    doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 5);
    g_assert_cmpint(block(doc, 4)->kind, ==, CANVAS_BLOCK_IMAGE);
    g_assert_cmpint(block(doc, 4)->x, ==, 5);
    canvas_doc_free(doc);
    /* Another note opened meanwhile: dropped */
    g_assert_true(canvas_clip_paste_picture(p, 5, 6));
    gchar* dir = g_strdup(p->dir);
    canvas_page_load(p, dir, "Note");
    page_test_run(300);
    g_assert_cmpuint(n_blocks(&t), ==, 5);
    g_object_unref(tex);
    g_object_unref(pb);
    /* Text: a new text box at the place, made valid UTF-8 */
    gdk_clipboard_set_text(clip, "pasted \xff text");
    g_assert_true(canvas_clip_can_paste(p));
    g_assert_false(canvas_clip_paste_picture(p, 0, 0));
    g_assert_true(canvas_clip_paste_at(p, 90, 110));
    page_test_run(300);
    doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 6);
    CanvasBlock* b = block(doc, 5);
    g_assert_cmpint(b->kind, ==, CANVAS_BLOCK_TEXT);
    g_assert_cmpint(b->x, ==, 90);
    g_assert_cmpint(b->y, ==, 110);
    g_assert_true(g_utf8_validate(b->text, -1, NULL));
    g_assert_true(g_str_has_prefix(b->text, "pasted "));
    g_assert_true(g_str_has_suffix(b->text, " text"));
    canvas_doc_free(doc);
    /* Text read while another note is opened: dropped */
    g_assert_true(canvas_clip_paste_at(p, 90, 110));
    canvas_page_load(p, dir, "Note");
    page_test_run(300);
    g_assert_cmpuint(n_blocks(&t), ==, 6);
    /* Empty text: nothing */
    gdk_clipboard_set_text(clip, "");
    g_assert_true(canvas_clip_paste_at(p, 90, 110));
    page_test_run(300);
    g_assert_cmpuint(n_blocks(&t), ==, 6);
    g_free(dir);
    page_test_close(&t);
}

/* The clipboard set to these bytes as blocks */
static void set_blocks(GdkClipboard* clip, const gchar* data) {
    GBytes* bytes = g_bytes_new(data, strlen(data));
    GdkContentProvider* pr = gdk_content_provider_new_for_bytes(CLIP_MIME, bytes);
    gdk_clipboard_set_content(clip, pr);
    g_object_unref(pr);
    g_bytes_unref(bytes);
}

static void test_more(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    GdkClipboard* clip = gtk_widget_get_clipboard(p->root);
    CanvasItem* items[8];
    g_assert_cmpuint(page_test_items(&t, items, 8), ==, 3);
    /* The text for other applications is Markdown, not the page's XML */
    canvas_item_select(items[2]);
    g_assert_true(canvas_clip_copy(p, FALSE));
    gchar* text = clip_text(clip);
    g_assert_nonnull(strstr(text, "Hello"));
    g_assert_null(strstr(text, "<"));
    g_free(text);
    /* Blocks with no note line at all: nothing pasted */
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_shape(doc, 10, 10, 30, 30, CANVAS_SHAPE_RECT);
    gchar* xml = canvas_doc_to_xml(doc);
    canvas_doc_free(doc);
    g_strdelimit(xml, "\n", ' ');
    set_blocks(clip, xml);
    g_assert_true(canvas_clip_paste(p));
    page_test_run(200);
    g_assert_cmpuint(n_blocks(&t), ==, 3);
    /* Broken blocks: a warning, nothing pasted */
    gchar* broken = g_strconcat(t.dir, "\n<page><block kind=", NULL);
    set_blocks(clip, broken);
    g_test_expect_message(NULL, G_LOG_LEVEL_WARNING, "canvas: cannot paste the blocks: *");
    g_assert_true(canvas_clip_paste(p));
    page_test_run(200);
    g_test_assert_expected_messages();
    g_assert_cmpuint(n_blocks(&t), ==, 3);
    /* Blocks and a picture at once: the blocks are pasted */
    gchar* data = g_strconcat(t.dir, "\n", xml, NULL);
    GBytes* bytes = g_bytes_new_take(data, strlen(data));
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 60, 40);
    gdk_pixbuf_fill(pb, 0x00ff00ff);
    GdkTexture* tex = gdk_texture_new_for_pixbuf(pb);
    GdkContentProvider* both[2] = {gdk_content_provider_new_for_bytes(CLIP_MIME, bytes),
                                   gdk_content_provider_new_typed(GDK_TYPE_TEXTURE, tex)};
    GdkContentProvider* u = gdk_content_provider_new_union(both, 2);
    gdk_clipboard_set_content(clip, u);
    g_object_unref(u);
    g_bytes_unref(bytes);
    g_assert_true(canvas_clip_paste_at(p, 400, 300));
    page_test_run(300);
    doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 4);
    g_assert_cmpint(block(doc, 3)->kind, ==, CANVAS_BLOCK_SHAPE);
    g_assert_cmpint(block(doc, 3)->x, ==, 400);
    canvas_doc_free(doc);
    /* A picture, the page without a note: nothing; the note gone while it
     * is read: dropped, no file written */
    gdk_clipboard_set_texture(clip, tex);
    gchar* dir = p->dir;
    p->dir = NULL;
    g_assert_false(canvas_clip_paste_picture(p, 5, 6));
    p->dir = dir;
    g_assert_true(canvas_clip_paste_picture(p, 5, 6));
    p->dir = NULL;
    page_test_run(300);
    p->dir = dir;
    g_assert_cmpuint(n_blocks(&t), ==, 4);
    gchar* media = g_build_filename(t.dir, "media", NULL);
    GDir* d = g_dir_open(media, 0, NULL);
    g_assert_true(d == NULL || g_dir_read_name(d) == NULL);
    if (d != NULL) g_dir_close(d);
    g_free(media);
    g_object_unref(tex);
    g_object_unref(pb);
    g_free(broken);
    g_free(xml);
    page_test_close(&t);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_clip/copy", test_copy);
    g_test_add_func("/canvas_clip/duplicate", test_duplicate);
    g_test_add_func("/canvas_clip/paste", test_paste);
    g_test_add_func("/canvas_clip/other_note", test_other_note);
    g_test_add_func("/canvas_clip/picture_text", test_picture_text);
    g_test_add_func("/canvas_clip/more", test_more);
    return g_test_run();
}

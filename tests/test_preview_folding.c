/* Unit tests of preview_folding (rust/lookin/src/preview/preview_folding.rs):
 * the block at the cursor and the cursor line marked, Tab folding the
 * block at the cursor (the state kept per file, the preview made stale,
 * the cursor back on the block after the rebuild), Shift+Tab cycling the
 * level, a click on a block's twisty, keys and clicks ignored when the
 * preview shows another file or no fold points. Needs a display: skipped
 * without one. */
#include "preview/preview_folding.h"
#include "preview/preview_state.h"
#include "core/app_events.h"
#include "theme/palette.h"
#include "display_test.h"

typedef struct {
    AppData* app;
    GtkWidget* win;
} Fixture;

static gint stale;

static void on_stale(AppData* app) {
    (void)app;
    stale++;
}

static void spin(void) {
    for (gint i = 0; i < 50; i++) g_main_context_iteration(NULL, FALSE);
}

static void setup(Fixture* f) {
    f->app = g_new0(AppData, 1);
    f->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(f->win), 500, 300);
    f->app->text_view = gtk_text_view_new();
    f->app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(f->app->text_view));
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), f->app->text_view);
    gtk_window_set_child(GTK_WINDOW(f->win), sw);
    gtk_window_present(GTK_WINDOW(f->win));
    app_events_subscribe(f->app, APP_EVENT_PREVIEW_STALE, on_stale);
    stale = 0;
    spin();
}

static void teardown(Fixture* f) {
    preview_folding_free(f->app);
    g_assert_null(f->app->preview_folding);
    /* The buffer's cursor no longer followed */
    g_assert_cmpuint(g_signal_handler_find(f->app->buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, f->app), ==, 0);
    gtk_window_destroy(GTK_WINDOW(f->win));
    spin();
}

/* header (line 0), block "o" lines 1-5 holding block "i" lines 3-4:
 * 0 "head\n" 5 "▾ o {\n" 11 "  a: 1,\n" 19 "  ▾ i {\n" 27 "    b\n" 33 "  }\n" 37 "}\n" */
static const gchar* const TEXT = "head\n" PREVIEW_FOLD_MARK_OPEN " o {\n  a: 1,\n  " PREVIEW_FOLD_MARK_OPEN
                                 " i {\n    b\n  }\n}\n";

static void show(Fixture* f, const gchar* path) {
    gtk_text_buffer_set_text(f->app->buffer, TEXT, -1);
    PreviewDoc* doc = preview_doc_new();
    preview_doc_add_fold(doc, 5, 38, "o", FALSE);
    preview_doc_add_fold(doc, 19, 36, "i", FALSE);
    preview_folding_shown(f->app, doc, path);
    preview_doc_free(doc);
}

static void cursor_to(Fixture* f, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(f->app->buffer, &it, offset);
    gtk_text_buffer_place_cursor(f->app->buffer, &it);
}

static gint cursor(Fixture* f) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(f->app->buffer, &it, gtk_text_buffer_get_insert(f->app->buffer));
    return gtk_text_iter_get_offset(&it);
}

static gboolean tagged(Fixture* f, const gchar* tag, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(f->app->buffer, &it, offset);
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(f->app->buffer), tag);
    return t != NULL && gtk_text_iter_has_tag(&it, t);
}

/* The paragraph background of a tag, "#rrggbb" */
static gchar* tag_background(Fixture* f, const gchar* tag) {
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(f->app->buffer), tag);
    GdkRGBA* rgba = NULL;
    g_object_get(t, "paragraph-background-rgba", &rgba, NULL);
    gchar* s = g_strdup_printf("#%02x%02x%02x", (guint)(rgba->red * 255 + 0.5), (guint)(rgba->green * 255 + 0.5),
                               (guint)(rgba->blue * 255 + 0.5));
    gdk_rgba_free(rgba);
    return s;
}

static void test_marks(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    /* Nothing with fold points shown yet: no tags made */
    gtk_text_buffer_set_text(f.app->buffer, TEXT, -1);
    preview_folding_shown(f.app, NULL, "/a.json");
    g_assert_null(gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(f.app->buffer), "fold_scope"));
    preview_state_set_file(f.app, "/a.json", "a.json");
    /* Marked as shown, the cursor not moved since */
    gtk_text_buffer_set_text(f.app->buffer, TEXT, -1);
    cursor_to(&f, 28);
    PreviewDoc* doc = preview_doc_new();
    preview_doc_add_fold(doc, 5, 38, "o", FALSE);
    preview_doc_add_fold(doc, 19, 36, "i", FALSE);
    preview_folding_shown(f.app, doc, "/a.json");
    preview_doc_free(doc);
    g_assert_true(tagged(&f, "fold_cursor_line", 27));
    g_assert_true(tagged(&f, "fold_scope", 19));
    cursor_to(&f, 28);  /* in "b": block i */
    show(&f, "/a.json");
    /* A tag of the preview made after the marks' */
    gtk_text_buffer_create_tag(f.app->buffer, "later", "weight", PANGO_WEIGHT_BOLD, NULL);
    cursor_to(&f, 28);
    g_assert_true(tagged(&f, "fold_scope", 19));
    g_assert_true(tagged(&f, "fold_scope", 35));
    g_assert_false(tagged(&f, "fold_scope", 11));
    g_assert_true(tagged(&f, "fold_cursor_line", 27));
    g_assert_false(tagged(&f, "fold_cursor_line", 19));
    /* The line without its break */
    g_assert_true(tagged(&f, "fold_cursor_line", 31));
    g_assert_false(tagged(&f, "fold_cursor_line", 32));
    /* Their colours: the block background, the hover one */
    gchar* bg = tag_background(&f, "fold_scope");
    g_assert_cmpstr(bg, ==, palette_color(PAL_BG_BLOCK));
    g_free(bg);
    bg = tag_background(&f, "fold_cursor_line");
    g_assert_cmpstr(bg, ==, palette_color(PAL_BG_HOVER));
    g_free(bg);
    /* The cursor line tag above all others */
    GtkTextTag* line = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(f.app->buffer), "fold_cursor_line");
    g_assert_cmpint(gtk_text_tag_get_priority(line), ==,
                    gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(f.app->buffer)) - 1);
    /* On a line of block o: o marked, i not */
    cursor_to(&f, 12);
    g_assert_true(tagged(&f, "fold_scope", 11));
    g_assert_false(tagged(&f, "fold_scope", 0));
    g_assert_true(tagged(&f, "fold_cursor_line", 11));
    g_assert_false(tagged(&f, "fold_cursor_line", 27));
    /* The header: no block, the line still marked */
    cursor_to(&f, 2);
    g_assert_false(tagged(&f, "fold_scope", 11));
    g_assert_true(tagged(&f, "fold_cursor_line", 0));
    /* Something without fold points: the marks gone */
    preview_folding_shown(f.app, NULL, "/a.json");
    g_assert_false(tagged(&f, "fold_cursor_line", 0));
    cursor_to(&f, 12);
    g_assert_false(tagged(&f, "fold_cursor_line", 11));
    /* A document without fold points, a NULL path: the same */
    show(&f, "/a.json");
    PreviewDoc* empty = preview_doc_new();
    preview_folding_shown(f.app, empty, "/a.json");
    preview_doc_free(empty);
    g_assert_false(tagged(&f, "fold_cursor_line", 11));
    cursor_to(&f, 28);
    g_assert_false(tagged(&f, "fold_cursor_line", 27));
    g_assert_false(preview_folding_key(f.app, GDK_KEY_Tab, 0));
    show(&f, NULL);
    g_assert_false(tagged(&f, "fold_cursor_line", 27));
    cursor_to(&f, 12);
    g_assert_false(tagged(&f, "fold_cursor_line", 11));
    teardown(&f);
}

static void test_keys(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    preview_state_set_file(f.app, "/a.json", "a.json");
    show(&f, "/a.json");
    g_assert_null(preview_folding_state(f.app, "/a.json"));
    /* Tab in block i: i toggled, stale, its focus kept */
    cursor_to(&f, 30);
    g_assert_true(preview_folding_key(f.app, GDK_KEY_Tab, 0));
    g_assert_cmpint(stale, ==, 1);
    PreviewFold* fold = preview_folding_state(f.app, "/a.json");
    g_assert_nonnull(fold);
    g_assert_cmpint(fold->level, ==, PREVIEW_FOLD_AUTO);
    g_assert_true(g_hash_table_contains(fold->toggled, "i"));
    g_assert_cmpuint(g_hash_table_size(fold->toggled), ==, 1);
    preview_fold_free(fold);
    g_assert_true(preview_folding_restoring(f.app, "/a.json"));
    g_assert_false(preview_folding_restoring(f.app, "/b.json"));
    /* Another file shown first: its cursor left where it is */
    cursor_to(&f, 2);
    show(&f, "/b.json");
    /* (where setting the text left it: at the end) */
    g_assert_cmpint(cursor(&f), ==, gtk_text_buffer_get_char_count(f.app->buffer));
    g_assert_true(preview_folding_key(f.app, GDK_KEY_KP_Tab, 0) == FALSE);
    preview_state_set_file(f.app, "/a.json", "a.json");
    show(&f, "/a.json");
    cursor_to(&f, 30);
    g_assert_true(preview_folding_key(f.app, GDK_KEY_Tab, 0));
    g_assert_true(preview_folding_key(f.app, GDK_KEY_Tab, 0));
    fold = preview_folding_state(f.app, "/a.json");
    g_assert_true(g_hash_table_contains(fold->toggled, "i"));
    preview_fold_free(fold);
    stale = 1;
    /* The rebuild shown: the cursor on block i's first line */
    cursor_to(&f, 0);
    show(&f, "/a.json");
    g_assert_cmpint(cursor(&f), ==, 19);
    g_assert_false(preview_folding_restoring(f.app, "/a.json"));
    /* KP_Tab toggles it back */
    g_assert_true(preview_folding_key(f.app, GDK_KEY_KP_Tab, 0));
    fold = preview_folding_state(f.app, "/a.json");
    g_assert_cmpuint(g_hash_table_size(fold->toggled), ==, 0);
    preview_fold_free(fold);
    /* A block gone after the rebuild: the enclosing one gets the cursor */
    cursor_to(&f, 28);
    g_assert_true(preview_folding_key(f.app, GDK_KEY_Tab, 0));
    gtk_text_buffer_set_text(f.app->buffer, TEXT, -1);
    PreviewDoc* doc = preview_doc_new();
    preview_doc_add_fold(doc, 5, 38, "o", FALSE);
    preview_folding_shown(f.app, doc, "/a.json");
    preview_doc_free(doc);
    g_assert_cmpint(cursor(&f), ==, 5);
    show(&f, "/a.json");
    /* Shift+Tab cycles the level, the hand toggles dropped */
    stale = 0;
    cursor_to(&f, 12);
    g_assert_true(preview_folding_key(f.app, GDK_KEY_Tab, GDK_SHIFT_MASK));
    fold = preview_folding_state(f.app, "/a.json");
    g_assert_cmpint(fold->level, ==, 1);
    g_assert_cmpuint(g_hash_table_size(fold->toggled), ==, 0);
    preview_fold_free(fold);
    g_assert_true(preview_folding_key(f.app, GDK_KEY_ISO_Left_Tab, 0));
    g_assert_true(preview_folding_key(f.app, GDK_KEY_KP_Tab, GDK_SHIFT_MASK));
    fold = preview_folding_state(f.app, "/a.json");
    g_assert_cmpint(fold->level, ==, PREVIEW_FOLD_OPEN);
    preview_fold_free(fold);
    g_assert_true(preview_folding_key(f.app, GDK_KEY_ISO_Left_Tab, 0));
    fold = preview_folding_state(f.app, "/a.json");
    g_assert_cmpint(fold->level, ==, 1);
    preview_fold_free(fold);
    g_assert_cmpint(stale, ==, 4);
    /* Header line: Tab taken, nothing done; Shift+Tab still cycles */
    stale = 0;
    cursor_to(&f, 1);
    g_assert_true(preview_folding_key(f.app, GDK_KEY_Tab, 0));
    g_assert_cmpint(stale, ==, 0);
    /* Not ours: other keys, Ctrl or Alt */
    g_assert_false(preview_folding_key(f.app, GDK_KEY_a, 0));
    cursor_to(&f, 12);
    g_assert_false(preview_folding_key(f.app, GDK_KEY_Tab, GDK_CONTROL_MASK));
    g_assert_false(preview_folding_key(f.app, GDK_KEY_Tab, GDK_ALT_MASK));
    g_assert_cmpint(stale, ==, 0);
    /* Another file shown: nothing */
    preview_state_set_file(f.app, "/b.json", "b.json");
    g_assert_false(preview_folding_key(f.app, GDK_KEY_Tab, 0));
    g_assert_null(preview_folding_state(f.app, "/b.json"));
    g_assert_null(preview_folding_state(f.app, NULL));
    g_assert_null(preview_folding_state(NULL, "/a.json"));
    teardown(&f);
}

/* Widget coordinates of the middle of the character at offset */
static void point_of(Fixture* f, gint offset, gdouble* x, gdouble* y) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(f->app->buffer, &it, offset);
    GdkRectangle r;
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(f->app->text_view), &it, &r);
    gint wx, wy;
    gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(f->app->text_view), GTK_TEXT_WINDOW_WIDGET,
                                          r.x + MAX(r.width / 2, 1), r.y + r.height / 2, &wx, &wy);
    *x = wx;
    *y = wy;
}

static void test_click(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    preview_state_set_file(f.app, "/a.json", "a.json");
    /* A gutter (the viewer's line numbers) and margins: widget and text
     * coordinates differ */
    GtkWidget* gutter = gtk_label_new("gutter");
    gtk_widget_set_size_request(gutter, 60, -1);
    gtk_text_view_set_gutter(GTK_TEXT_VIEW(f.app->text_view), GTK_TEXT_WINDOW_LEFT, gutter);
    gtk_text_view_set_left_margin(GTK_TEXT_VIEW(f.app->text_view), 40);
    gtk_text_view_set_top_margin(GTK_TEXT_VIEW(f.app->text_view), 30);
    show(&f, "/a.json");
    for (gint i = 0; i < 100; i++) g_main_context_iteration(NULL, FALSE);
    gdouble x, y;
    /* The twisty of block i (offset 21) */
    point_of(&f, 21, &x, &y);
    g_assert_true(preview_folding_click(f.app, x, y));
    g_assert_cmpint(stale, ==, 1);
    PreviewFold* fold = preview_folding_state(f.app, "/a.json");
    g_assert_true(g_hash_table_contains(fold->toggled, "i"));
    preview_fold_free(fold);
    /* Text past the twisty, the header: not handled */
    point_of(&f, 25, &x, &y);
    g_assert_false(preview_folding_click(f.app, x, y));
    point_of(&f, 1, &x, &y);
    g_assert_false(preview_folding_click(f.app, x, y));
    g_assert_cmpint(stale, ==, 1);
    /* A twisty that is not on its block's first line */
    gtk_text_buffer_set_text(f.app->buffer, TEXT, -1);
    PreviewDoc* doc = preview_doc_new();
    preview_doc_add_fold(doc, 11, 38, "late", FALSE);
    preview_folding_shown(f.app, doc, "/a.json");
    preview_doc_free(doc);
    for (gint i = 0; i < 100; i++) g_main_context_iteration(NULL, FALSE);
    point_of(&f, 21, &x, &y);
    g_assert_false(preview_folding_click(f.app, x, y));
    /* Another file: nothing */
    show(&f, "/a.json");
    preview_state_set_file(f.app, "/b.json", "b.json");
    point_of(&f, 21, &x, &y);
    g_assert_false(preview_folding_click(f.app, x, y));
    g_assert_cmpint(stale, ==, 1);
    teardown(&f);
}

static void test_nested_gone(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    preview_state_set_file(f.app, "/n.json", "n.json");
    /* a (lines 0-6) > b (1-5) > c (2-4) */
    const gchar* text = "a {\n b {\n  c {\n   x\n  }\n }\n}\n";
    gtk_text_buffer_set_text(f.app->buffer, text, -1);
    PreviewDoc* doc = preview_doc_new();
    preview_doc_add_fold(doc, 0, 28, "a", FALSE);
    preview_doc_add_fold(doc, 4, 26, "b", FALSE);
    preview_doc_add_fold(doc, 9, 23, "c", FALSE);
    preview_folding_shown(f.app, doc, "/n.json");
    preview_doc_free(doc);
    cursor_to(&f, 18); /* in x: block c */
    g_assert_true(preview_folding_key(f.app, GDK_KEY_Tab, 0));
    /* Rebuilt without c: the cursor goes to b, the nearest one around it */
    gtk_text_buffer_set_text(f.app->buffer, text, -1);
    doc = preview_doc_new();
    preview_doc_add_fold(doc, 0, 28, "a", FALSE);
    preview_doc_add_fold(doc, 4, 26, "b", FALSE);
    preview_folding_shown(f.app, doc, "/n.json");
    preview_doc_free(doc);
    g_assert_cmpint(cursor(&f), ==, 4);
    teardown(&f);
}

static void test_buffer_replaced(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    preview_state_set_file(f.app, "/a.json", "a.json");
    show(&f, "/a.json");
    /* A new buffer: its cursor followed, the old one's no more */
    GtkTextBuffer* old = g_object_ref(f.app->buffer);
    GtkTextBuffer* b = gtk_text_buffer_new(NULL);
    gtk_text_view_set_buffer(GTK_TEXT_VIEW(f.app->text_view), b);
    g_object_unref(b);
    f.app->buffer = b;
    show(&f, "/a.json");
    cursor_to(&f, 12);
    g_assert_true(tagged(&f, "fold_cursor_line", 11));
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(old, &it, 28);
    gtk_text_buffer_place_cursor(old, &it);
    g_assert_true(tagged(&f, "fold_cursor_line", 11));
    g_assert_cmpuint(g_signal_handler_find(old, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, f.app), ==, 0);
    g_object_unref(old);
    teardown(&f);
}

/* The cursor's line in the view: TRUE when shown */
static gboolean cursor_visible(Fixture* f) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(f->app->buffer, &it, gtk_text_buffer_get_insert(f->app->buffer));
    GdkRectangle visible, line;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(f->app->text_view), &visible);
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(f->app->text_view), &it, &line);
    return line.y >= visible.y && line.y + line.height <= visible.y + visible.height;
}

static void test_scroll_back(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    preview_state_set_file(f.app, "/long.json", "long.json");
    /* 200 lines before block "deep" */
    GString* text = g_string_new(NULL);
    for (gint i = 0; i < 200; i++) g_string_append_printf(text, "line %d\n", i);
    gint start = (gint)text->len;
    g_string_append(text, PREVIEW_FOLD_MARK_OPEN " deep {\n  a\n}\n");
    gint end = (gint)g_utf8_strlen(text->str, -1) - 1;
    g_string_append(text, "tail\n");
    PreviewDoc* doc = preview_doc_new();
    preview_doc_add_fold(doc, start, end, "deep", FALSE);
    gtk_text_buffer_set_text(f.app->buffer, text->str, -1);
    preview_folding_shown(f.app, doc, "/long.json");
    cursor_to(&f, start + 10);
    gtk_text_view_scroll_to_mark(GTK_TEXT_VIEW(f.app->text_view), gtk_text_buffer_get_insert(f.app->buffer), 0.0,
                                 TRUE, 0.0, 0.5);
    gint64 cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (!cursor_visible(&f) && g_get_monotonic_time() < cap) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    g_assert_true(cursor_visible(&f));
    g_assert_true(preview_folding_key(f.app, GDK_KEY_Tab, 0));
    /* The rebuild starts at the top: the cursor and the view come back */
    gtk_text_buffer_set_text(f.app->buffer, text->str, -1);
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(f.app->text_view));
    gtk_adjustment_set_value(v, 0);
    spin();
    g_assert_cmpfloat(gtk_adjustment_get_value(v), ==, 0);
    preview_folding_shown(f.app, doc, "/long.json");
    g_assert_cmpint(cursor(&f), ==, start);
    cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (!cursor_visible(&f) && g_get_monotonic_time() < cap) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    g_assert_true(cursor_visible(&f));
    /* At the height it had (the middle), not at the top */
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(f.app->buffer, &it, gtk_text_buffer_get_insert(f.app->buffer));
    GdkRectangle visible, line;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(f.app->text_view), &visible);
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(f.app->text_view), &it, &line);
    g_assert_cmpint(line.y - visible.y, >, visible.height / 4);
    preview_doc_free(doc);
    g_string_free(text, TRUE);
    teardown(&f);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preview_folding/marks", test_marks);
    g_test_add_func("/preview_folding/keys", test_keys);
    g_test_add_func("/preview_folding/click", test_click);
    g_test_add_func("/preview_folding/buffer_replaced", test_buffer_replaced);
    g_test_add_func("/preview_folding/scroll_back", test_scroll_back);
    g_test_add_func("/preview_folding/nested_gone", test_nested_gone);
    return g_test_run();
}

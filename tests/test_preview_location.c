/* Unit tests of preview_location (rust/lookin/src/preview/preview_location.rs):
 * the path at the cursor of a data preview followed as the cursor moves
 * (APP_EVENT_PREVIEW_LOCATION once per change), only for the file shown,
 * copied by y (not with a modifier) with a notice, the view's buffer
 * switched, freed. Needs a display: skipped without one. */
#include "preview/preview_location.h"
#include "preview/preview_state.h"
#include "core/app_events.h"
#include "display_test.h"

static gint events;

static void on_location(AppData* app) {
    (void)app;
    events++;
}

static void cursor_at(GtkTextBuffer* buffer, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(buffer, &it, offset);
    gtk_text_buffer_place_cursor(buffer, &it);
}

static gchar* clipboard_text(GtkWidget* w) {
    GdkContentProvider* p = gdk_clipboard_get_content(gtk_widget_get_clipboard(w));
    if (p == NULL) return NULL;
    GValue v = G_VALUE_INIT;
    g_value_init(&v, G_TYPE_STRING);
    gchar* out = gdk_content_provider_get_value(p, &v, NULL) ? g_strdup(g_value_get_string(&v)) : NULL;
    g_value_unset(&v);
    return out;
}

static void test_follow(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    app_events_subscribe(app, APP_EVENT_PREVIEW_LOCATION, on_location);
    events = 0;
    app->text_view = gtk_text_view_new();
    g_object_ref_sink(app->text_view);
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    gtk_text_buffer_set_text(app->buffer, "{\n  \"a\": 1,\n  \"b\": [2]\n}\n", -1);
    preview_state_set_file(app, "/x/data.json", "data.json");

    /* Nothing shown yet */
    g_assert_null(preview_location_current(app));
    g_assert_false(preview_location_copy(app));
    g_assert_false(preview_location_key(app, GDK_KEY_y, 0));

    PreviewDoc* doc = preview_doc_new();
    preview_doc_add_path(doc, 0, "$");
    preview_doc_add_path(doc, 4, "$.a");
    preview_doc_add_path(doc, 14, "$.b[0]");
    cursor_at(app->buffer, 5);
    preview_location_shown(app, doc, "/x/data.json");
    g_assert_cmpstr(preview_location_current(app), ==, "$.a");
    g_assert_cmpint(events, ==, 1);
    /* The cursor followed; the same path: no event */
    cursor_at(app->buffer, 6);
    g_assert_cmpint(events, ==, 1);
    cursor_at(app->buffer, 15);
    g_assert_cmpstr(preview_location_current(app), ==, "$.b[0]");
    g_assert_cmpint(events, ==, 2);
    cursor_at(app->buffer, 1);
    g_assert_cmpstr(preview_location_current(app), ==, "$");
    g_assert_cmpint(events, ==, 3);

    /* The doc was copied: freeing it changes nothing */
    preview_doc_free(doc);
    cursor_at(app->buffer, 5);
    g_assert_cmpstr(preview_location_current(app), ==, "$.a");

    /* Copied by y only, without modifiers */
    g_assert_false(preview_location_key(app, GDK_KEY_y, GDK_CONTROL_MASK));
    g_assert_false(preview_location_key(app, GDK_KEY_y, GDK_SHIFT_MASK));
    g_assert_false(preview_location_key(app, GDK_KEY_y, GDK_ALT_MASK));
    g_assert_false(preview_location_key(app, GDK_KEY_x, 0));
    g_assert_true(preview_location_key(app, GDK_KEY_y, 0));
    gchar* clip = clipboard_text(app->text_view);
    g_assert_cmpstr(clip, ==, "$.a");
    g_free(clip);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Copied $.a");

    /* Another file previewed: none */
    preview_state_set_file(app, "/x/other.json", "other.json");
    g_assert_null(preview_location_current(app));
    g_assert_false(preview_location_copy(app));
    preview_state_set_file(app, "/x/data.json", "data.json");
    g_assert_cmpstr(preview_location_current(app), ==, "$.a");

    /* A preview without paths: none, one event */
    PreviewDoc* empty = preview_doc_new();
    preview_location_shown(app, empty, "/x/data.json");
    g_assert_null(preview_location_current(app));
    g_assert_cmpint(events, ==, 5);
    preview_location_shown(app, NULL, "/x/data.json");
    g_assert_cmpint(events, ==, 5);
    preview_doc_free(empty);
    /* Not followed any more: the cursor moves, nothing */
    cursor_at(app->buffer, 15);
    g_assert_cmpint(events, ==, 5);

    /* Another buffer in the view: that one is followed, the old one not */
    GtkTextBuffer* old = app->buffer;
    g_object_ref(old);
    GtkTextBuffer* next = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(next, "[1, 2, 3]\n", -1);
    cursor_at(next, 0);
    gtk_text_view_set_buffer(GTK_TEXT_VIEW(app->text_view), next);
    g_object_unref(next);
    app->buffer = next;
    doc = preview_doc_new();
    preview_doc_add_path(doc, 0, "$");
    preview_doc_add_path(doc, 4, "$[1]");
    preview_location_shown(app, doc, "/x/data.json");
    preview_doc_free(doc);
    g_assert_cmpstr(preview_location_current(app), ==, "$");
    gint before = events;
    cursor_at(old, 2);
    g_assert_cmpint(events, ==, before);
    cursor_at(app->buffer, 5);
    g_assert_cmpstr(preview_location_current(app), ==, "$[1]");
    g_assert_cmpint(events, ==, before + 1);
    g_object_unref(old);

    /* A NULL path: none */
    doc = preview_doc_new();
    preview_doc_add_path(doc, 0, "$");
    preview_location_shown(app, doc, NULL);
    g_assert_null(preview_location_current(app));
    preview_doc_free(doc);

    preview_location_free(app);
    g_assert_null(app->preview_location);
    preview_location_free(app);
    g_assert_null(preview_location_current(NULL));
    preview_location_free(NULL);
    cursor_at(app->buffer, 0); /* disconnected: no call into freed state */
    g_object_unref(app->text_view);
    preview_state_free(app);
    app_events_free(app);
    g_free(app);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preview_location/follow", test_follow);
    return g_test_run();
}

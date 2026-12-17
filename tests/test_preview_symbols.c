/* Unit tests of preview_symbols (rust/lookin/src/preview/preview_symbols.rs):
 * the symbols of a source preview listed by the tag bar, at their lines
 * moved by the first line, sorted by line, the language of a script from
 * its first line; nothing for a format without
 * symbols, a NULL text, no preview cancellable; a scan whose preview was
 * replaced meanwhile is dropped. Waits poll. Needs a display:
 * skipped without one. */
#include "preview/preview_symbols.h"
#include "preview/preview_tagbar.h"
#include "display_test.h"

#include <string.h>

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* view;
    GtkTextBuffer* buffer;
    GtkAdjustment* vadj;
} Fixture;

static void setup(Fixture* f) {
    f->app = g_new0(AppData, 1);
    f->app->settings.preview_tagbar = TRUE;
    f->app->preview_cancellable = g_cancellable_new();
    f->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(f->win), 800, 400);
    f->view = gtk_text_view_new();
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), f->view);
    gtk_window_set_child(GTK_WINDOW(f->win), preview_tagbar_wrap(f->app, sw, f->view));
    f->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(f->view)));
    f->vadj = g_object_ref(gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(f->view)));
    GString* text = g_string_new(NULL);
    for (gint i = 0; i < 60; i++) g_string_append_printf(text, "line %d\n", i);
    gtk_text_buffer_set_text(f->buffer, text->str, -1);
    g_string_free(text, TRUE);
    gtk_window_present(GTK_WINDOW(f->win));
    preview_tagbar_set_shown(f->app, TRUE);
}

static void teardown(Fixture* f) {
    g_cancellable_cancel(f->app->preview_cancellable);
    gtk_window_destroy(GTK_WINDOW(f->win));
    g_object_unref(f->buffer);
    g_object_unref(f->vadj);
    g_clear_object(&f->app->preview_cancellable);
    /* app kept: a scan cancelled meanwhile still reads it when it returns */
}

static guint n_rows(Fixture* f) {
    GtkWidget* list = preview_tagbar_list(f->app);
    if (list == NULL) return 0;
    return g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
}

static gboolean spin_until_rows(Fixture* f, guint want) {
    gint64 cap = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (n_rows(f) != want && g_get_monotonic_time() < cap) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    return n_rows(f) == want;
}

/* Run the loop while a scan finishes: its task gone with its reference */
static void spin_task(GWeakRef* ref) {
    gint64 cap = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < cap) {
        GObject* o = g_weak_ref_get(ref);
        if (o == NULL) break;
        g_object_unref(o);
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
}

/* The cancellable's last reference held by the scan: gone once it ended */
static void wait_scan_end(GCancellable* owner) {
    GWeakRef ref;
    g_weak_ref_init(&ref, owner);
    g_object_unref(owner);
    spin_task(&ref);
    g_assert_null(g_weak_ref_get(&ref));
    g_weak_ref_clear(&ref);
}

/* The line row i moves the cursor to (row 0: the symbols' kind,
 * "Functions") */
static gint row_line(Fixture* f, guint i) {
    g_signal_emit_by_name(preview_tagbar_list(f->app), "activate", i);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(f->buffer, &it, gtk_text_buffer_get_insert(f->buffer));
    return gtk_text_iter_get_line(&it);
}

static const gchar* const C_TEXT = "static int helper(int a) {\n    return a;\n}\n\nint main(void) {\n    return 0;\n}\n";

static void test_symbols(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    /* C: helper at line 0, main at line 4; moved by the first line */
    preview_symbols_start(f.app, "a.c", C_TEXT, 10);
    g_assert_true(spin_until_rows(&f, 3));
    g_assert_cmpint(row_line(&f, 1), ==, 10);
    g_assert_cmpint(row_line(&f, 2), ==, 14);

    /* A new preview's scan replaces them: Python, from line 0 */
    g_cancellable_cancel(f.app->preview_cancellable);
    g_clear_object(&f.app->preview_cancellable);
    f.app->preview_cancellable = g_cancellable_new();
    preview_symbols_start(f.app, "b.py", "def one():\n    pass\n\n\ndef two():\n    pass\ndef three():\n    pass\n", 0);
    g_assert_true(spin_until_rows(&f, 4));
    g_assert_cmpint(row_line(&f, 1), ==, 0);
    g_assert_cmpint(row_line(&f, 2), ==, 4);
    g_assert_cmpint(row_line(&f, 3), ==, 6);

    teardown(&f);

    /* No extension: the language from the first line (a new tag bar: its
     * groups expanded) */
    setup(&f);
    preview_symbols_start(f.app, "script", "#!/usr/bin/env python3\n\ndef run():\n    pass\n", 0);
    g_assert_true(spin_until_rows(&f, 2));
    g_assert_cmpint(row_line(&f, 1), ==, 2);
    teardown(&f);

    /* A class and its method: a group of each kind */
    setup(&f);
    preview_symbols_start(f.app, "k.py", "class K:\n    def m(self):\n        pass\n", 0);
    g_assert_true(spin_until_rows(&f, 4));
    g_assert_cmpint(row_line(&f, 1), ==, 0);
    g_assert_cmpint(row_line(&f, 3), ==, 1);
    teardown(&f);
}

static void test_dropped(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    /* Not a scanned format, NULL text, NULL app: nothing started */
    preview_symbols_start(f.app, "e.md", "# Title\n", 0);
    preview_symbols_start(f.app, "a.c", NULL, 0);
    preview_symbols_start(NULL, "a.c", C_TEXT, 0);
    GCancellable* keep = f.app->preview_cancellable;
    f.app->preview_cancellable = NULL;
    preview_symbols_start(f.app, "a.c", C_TEXT, 0);
    f.app->preview_cancellable = keep;
    /* A scan holds a reference to its preview's cancellable: none */
    GWeakRef ref;
    g_weak_ref_init(&ref, keep);
    g_object_add_weak_pointer(G_OBJECT(keep), (gpointer*)&f.app->preview_cancellable);
    g_object_unref(keep);
    g_assert_null(g_weak_ref_get(&ref));
    g_weak_ref_clear(&ref);
    g_assert_null(f.app->preview_cancellable);
    f.app->preview_cancellable = g_cancellable_new();

    /* The preview replaced (not cancelled) while it scans: dropped */
    GCancellable* old = g_object_ref(f.app->preview_cancellable);
    preview_symbols_start(f.app, "a.c", C_TEXT, 0);
    g_clear_object(&f.app->preview_cancellable);
    f.app->preview_cancellable = g_cancellable_new();
    wait_scan_end(old);
    g_assert_cmpuint(n_rows(&f), ==, 0);

    /* A scan that ends while the preview is the same: listed */
    preview_symbols_start(f.app, "a.c", C_TEXT, 0);
    g_assert_true(spin_until_rows(&f, 3));
    teardown(&f);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preview_symbols/symbols", test_symbols);
    g_test_add_func("/preview_symbols/dropped", test_dropped);
    return g_test_run();
}

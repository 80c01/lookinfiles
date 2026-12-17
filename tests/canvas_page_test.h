/* For the unit tests of the Canvas page modules (canvas_clip, canvas_menu,
 * canvas_drag, canvas_keys, canvas_page, canvas_view): a note written in a
 * temporary folder, opened with canvas_view_open() (an AppData with a
 * notebook of the test, no editor panel: the page goes into the notebook
 * here), shown in a window. Include display_test.h first. */
#ifndef CANVAS_PAGE_TEST_H
#define CANVAS_PAGE_TEST_H

#include "canvas/canvas_doc.h"
#include "canvas/canvas_page_private.h"
#include "canvas/canvas_view.h"
#include "core/app_types.h"
#include "widgets/dialog.h"

#include <glib/gstdio.h>

typedef struct {
    AppData* app;
    GtkWidget* win;
    gchar* base; /* temporary folder */
    gchar* dir;  /* the note */
    CanvasPage* page;
} PageTest;

/* The main loop run for ms milliseconds */
static inline void page_test_run(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* A PNG of w x h pixels of one colour at path */
static inline void page_test_png(const gchar* path, gint w, gint h, guint32 rgba) {
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0755);
    g_free(parent);
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, TRUE, 8, w, h);
    gdk_pixbuf_fill(pb, rgba);
    g_assert_true(gdk_pixbuf_save(pb, path, "png", NULL, NULL));
    g_object_unref(pb);
}

/* The note of doc (freed) at t->dir, opened and shown */
/* Whether the window is on a monitor (popovers need one) */
static inline gboolean page_test_has_monitor(PageTest* t) {
    GdkSurface* s = gtk_native_get_surface(GTK_NATIVE(t->win));
    return s != NULL && gdk_display_get_monitor_at_surface(gtk_widget_get_display(t->win), s) != NULL;
}

static inline void page_test_open(PageTest* t, CanvasDoc* doc) {
    memset(t, 0, sizeof *t);
    t->base = g_dir_make_tmp("canvas-test-XXXXXX", NULL);
    g_assert_nonnull(t->base);
    t->dir = g_build_filename(t->base, "note", NULL);
    g_mkdir_with_parents(t->dir, 0755);
    g_assert_true(canvas_doc_save(doc, t->dir, NULL));
    canvas_doc_free(doc);
    t->app = g_new0(AppData, 1);
    t->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(t->win), 800, 600);
    t->app->window = GTK_WINDOW(t->win);
    t->app->notebook = gtk_notebook_new();
    /* (dialogs on the window's overlay, as in main.c) */
    gtk_window_set_child(GTK_WINDOW(t->win), app_dialog_window_overlay_new(t->app->notebook));
    gtk_window_present(GTK_WINDOW(t->win));
    GtkWidget* root = canvas_view_open(t->app, t->dir, "Note");
    g_assert_nonnull(root);
    t->page = g_object_get_data(G_OBJECT(root), CANVAS_PAGE_KEY);
    g_assert_nonnull(t->page);
    if (gtk_notebook_page_num(GTK_NOTEBOOK(t->app->notebook), root) < 0) {
        gtk_notebook_append_page(GTK_NOTEBOOK(t->app->notebook), root, t->page->tab_label);
    }
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while (!gtk_widget_get_mapped(t->page->surface) && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
    }
    g_assert_true(gtk_widget_get_mapped(t->page->surface));
    /* (the focus moves once the window is active) */
    while (!gtk_window_is_active(GTK_WINDOW(t->win)) && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
    }
    /* A popover is placed on the window's monitor, which a fresh X server
     * (CI) may report late: GDK then fails a monitor assertion */
    while (!page_test_has_monitor(t) && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
    }
    page_test_run(100);
}

static inline void page_test_remove_tree(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    for (const gchar* n; d != NULL && (n = g_dir_read_name(d)) != NULL;) {
        gchar* c = g_build_filename(path, n, NULL);
        if (g_file_test(c, G_FILE_TEST_IS_DIR) && !g_file_test(c, G_FILE_TEST_IS_SYMLINK)) {
            page_test_remove_tree(c);
        } else {
            g_unlink(c);
        }
        g_free(c);
    }
    if (d != NULL) g_dir_close(d);
    g_rmdir(path);
}

static inline void page_test_close(PageTest* t) {
    gtk_window_destroy(GTK_WINDOW(t->win));
    page_test_run(30);
    if (t->app->canvas_pages != NULL) g_ptr_array_unref(t->app->canvas_pages);
    g_free(t->app);
    page_test_remove_tree(t->base);
    g_free(t->base);
    g_free(t->dir);
}

/* The items of the page, in drawing order (at most max) */
static inline guint page_test_items(PageTest* t, CanvasItem** out, guint max) {
    guint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(t->page->surface); c != NULL && n < max;
         c = gtk_widget_get_next_sibling(c)) {
        CanvasItem* it = canvas_item_of(c);
        if (it != NULL) out[n++] = it;
    }
    return n;
}

/* The widgets of w with CSS class cls */
static inline guint page_test_count_class(GtkWidget* w, const gchar* cls) {
    guint n = gtk_widget_has_css_class(w, cls) ? 1 : 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        n += page_test_count_class(c, cls);
    }
    return n;
}

/* The button of w labelled label (mnemonic), or NULL */
static inline GtkWidget* page_test_button(GtkWidget* w, const gchar* label) {
    if (GTK_IS_BUTTON(w) && g_strcmp0(gtk_button_get_label(GTK_BUTTON(w)), label) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = page_test_button(c, label);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The page's blocks as a document (free it) */
static inline CanvasDoc* page_test_doc(PageTest* t) {
    return canvas_items_to_doc(t->page->surface);
}

#endif /* CANVAS_PAGE_TEST_H */

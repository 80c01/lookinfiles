/* A Jupyter notebook tab made by hand for the unit tests of the files of
 * the tab (tests/test_ipynb_*.c): an IpynbTab (ipynb_tab_private.h) over a
 * notebook parsed from text, each cell a box (.ipynb-cell) holding a head
 * box and its source view (t->views). The tests wrap the functions of the
 * other files (TEST_WRAP_test_ipynb_* in the Makefile) and log their calls
 * in ipynb_test_calls. */
#ifndef IPYNB_TEST_TAB_H
#define IPYNB_TEST_TAB_H

#include "core/app_types.h"
#include "jupyter/ipynb_doc.h"
#include "jupyter/ipynb_tab_private.h"

#include <string.h>

static GString* ipynb_test_calls;

static inline void ipynb_test_log(const gchar* format, ...) G_GNUC_PRINTF(1, 2);
static inline void ipynb_test_log(const gchar* format, ...) {
    if (ipynb_test_calls == NULL) ipynb_test_calls = g_string_new(NULL);
    va_list args;
    va_start(args, format);
    g_string_append_vprintf(ipynb_test_calls, format, args);
    va_end(args);
    g_string_append_c(ipynb_test_calls, ' ');
}

/* The calls logged since the last time (caller frees), the log emptied */
static inline gchar* ipynb_test_take_calls(void) {
    if (ipynb_test_calls == NULL) return g_strdup("");
    gchar* text = g_strdup(ipynb_test_calls->str);
    g_string_truncate(ipynb_test_calls, 0);
    return g_strchomp(text);
}

static inline void ipynb_test_build_cells(IpynbTab* t) {
    GtkWidget* c;
    while ((c = gtk_widget_get_first_child(t->cells_box)) != NULL) gtk_box_remove(GTK_BOX(t->cells_box), c);
    g_ptr_array_set_size(t->views, 0);
    for (guint i = 0; i < ipynb_doc_n_cells(t->doc); i++) {
        GtkWidget* cell = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_add_css_class(cell, "ipynb-cell");
        GtkWidget* head = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 4);
        gtk_box_append(GTK_BOX(cell), head);
        GtkWidget* view = gtk_text_view_new();
        gchar* source = ipynb_doc_cell_source(t->doc, i);
        gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)), source != NULL ? source : "", -1);
        g_free(source);
        gtk_box_append(GTK_BOX(cell), view);
        gtk_box_append(GTK_BOX(t->cells_box), cell);
        g_ptr_array_add(t->views, view);
    }
}

/* A tab over the notebook json (NULL: one empty code cell), its root in a
 * window (*win, destroyed by the caller) */
static inline IpynbTab* ipynb_test_tab(const gchar* json, GtkWidget** win) {
    IpynbTab* t = g_new0(IpynbTab, 1);
    t->app = g_new0(AppData, 1);
    *win = gtk_window_new();
    t->app->window = GTK_WINDOW(*win);
    t->app->editor_tagbar_width = 180;
    if (json != NULL) {
        t->doc = ipynb_doc_parse(json, strlen(json), NULL);
    } else {
        t->doc = ipynb_doc_new();
        ipynb_doc_insert_cell(t->doc, 0, IPYNB_CELL_CODE);
    }
    g_assert_nonnull(t->doc);
    t->root = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    t->tab_label = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0));
    t->label_text = gtk_label_new("Test.ipynb");
    gtk_box_append(GTK_BOX(t->tab_label), t->label_text);
    t->cells_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 6);
    t->scroll = gtk_scrolled_window_new();
    gtk_widget_set_vexpand(t->scroll, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(t->scroll), t->cells_box);
    gtk_box_append(GTK_BOX(t->root), t->scroll);
    t->info = gtk_label_new("");
    t->status = gtk_label_new("");
    gtk_box_append(GTK_BOX(t->root), t->status);
    t->undo_button = gtk_button_new_with_label("Undo");
    gtk_widget_set_visible(t->undo_button, FALSE);
    gtk_box_append(GTK_BOX(t->root), t->undo_button);
    t->views = g_ptr_array_new();
    t->running = g_hash_table_new(NULL, NULL);
    t->editing = g_hash_table_new(NULL, NULL);
    t->stale = g_hash_table_new(NULL, NULL);
    t->deleted = g_ptr_array_new();
    t->name = g_strdup("Test.ipynb");
    t->dir = g_strdup(g_get_tmp_dir());
    ipynb_test_build_cells(t);
    gtk_window_set_child(GTK_WINDOW(*win), t->root);
    gtk_window_present(GTK_WINDOW(*win));
    return t;
}

/* A notebook: a heading, a code cell with an output, a second heading, a
 * code cell without outputs */
static const gchar IPYNB_TEST_DOC[] =
    "{\"cells\": [{\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"# Title\\n\", \"text\"]},"
    " {\"cell_type\": \"code\", \"execution_count\": 3, \"metadata\": {}, \"outputs\": [{\"name\": \"stdout\","
    " \"output_type\": \"stream\", \"text\": [\"hello\\n\"]}], \"source\": [\"print('hello')\"]},"
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"## Part\"]},"
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": [\"x = 1\\n\", \"y = 2\"]}],"
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}";

static inline void ipynb_test_spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

#endif /* IPYNB_TEST_TAB_H */

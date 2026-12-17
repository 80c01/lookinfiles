/* A Jupyter notebook tab made by hand for the unit tests of the files of
 * the tab (tests/test_ipynb_*.c): an IpynbTab (ipynb_tab_private.h) over a
 * notebook parsed from text, each cell a box (.ipynb-cell) holding a head
 * box and its source view (t->views), found from its root as a real tab
 * is (ipynb_tab_of()), with a kernel button. The tests wrap the functions
 * still in C they call (TEST_WRAP_test_ipynb_* in the Makefile) and log
 * their calls in ipynb_test_calls. The functions of the tab are Rust and
 * run for real (a wrap misses a call from Rust to Rust): the log gets their
 * effects instead, as the calls they come from: focus(index,extending)
 * when a view gets the focus (the cell made current), status(text,error)
 * when the status changes (set again the same: not logged), and when the log is taken info for the cell
 * count set, rebuild(focus) for the cells built again (queued: done by
 * hand, the cells made again as here; done: made again as here). */
#ifndef IPYNB_TEST_TAB_H
#define IPYNB_TEST_TAB_H

#include "core/app_types.h"
#include "jupyter/ipynb_doc.h"
#include "jupyter/ipynb_tab_private.h"

#include <string.h>

static GString* ipynb_test_calls;
static IpynbTab* ipynb_test_watched; /* the tab whose effects are logged */
static gchar* ipynb_test_status;     /* the status set last, its error not logged yet */
static void (*ipynb_test_on_build)(IpynbTab* t); /* called once the cells are made here */
static gboolean ipynb_test_no_focus;              /* the focus not logged (a popover gives it back) */

/* The status set last, its error known by now (set after the text): logged */
static inline void ipynb_test_flush_status(void) {
    if (ipynb_test_status == NULL) return;
    if (ipynb_test_calls == NULL) ipynb_test_calls = g_string_new(NULL);
    g_string_append_printf(ipynb_test_calls, "%s,%d) ", ipynb_test_status,
                           gtk_widget_has_css_class(ipynb_test_watched->status, "ipynb-error"));
    g_clear_pointer(&ipynb_test_status, g_free);
}

static inline void ipynb_test_log(const gchar* format, ...) G_GNUC_PRINTF(1, 2);
static inline void ipynb_test_log(const gchar* format, ...) {
    ipynb_test_flush_status();
    if (ipynb_test_calls == NULL) ipynb_test_calls = g_string_new(NULL);
    va_list args;
    va_start(args, format);
    g_string_append_vprintf(ipynb_test_calls, format, args);
    va_end(args);
    g_string_append_c(ipynb_test_calls, ' ');
}

static inline void ipynb_test_build_cells(IpynbTab* t);
static inline void ipynb_test_spin(gint ms);

/* The effects of the tab's functions since the last time, logged */
static inline void ipynb_test_log_effects(void) {
    IpynbTab* t = ipynb_test_watched;
    if (t == NULL) return;
    ipynb_test_flush_status();
    g_signal_handlers_block_matched(t->status, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, t);
    gtk_label_set_text(GTK_LABEL(t->status), "");
    g_signal_handlers_unblock_matched(t->status, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, t);
    gboolean rebuilt = (t->views->len > 0 ? g_ptr_array_index(t->views, 0) : NULL) !=
                       g_object_get_data(G_OBJECT(t->cells_box), "ipynb-test-first-view");
    /* (built again for real: the count set with it, not logged) */
    if (gtk_label_get_text(GTK_LABEL(t->info))[0] != '\0' && !(rebuilt && t->rebuild_source == 0)) {
        ipynb_test_log("info");
    }
    gtk_label_set_text(GTK_LABEL(t->info), "");
    if (t->rebuild_source != 0 || rebuilt) {
        if (t->rebuild_source != 0) g_source_remove(t->rebuild_source);
        t->rebuild_source = 0;
        ipynb_test_log("rebuild(%u)", t->focus_after);
        t->current = t->focus_after;
        ipynb_test_build_cells(t);
    }
}

/* The calls logged since the last time (caller frees), the log emptied */
static inline gchar* ipynb_test_take_calls(void) {
    ipynb_test_log_effects();
    if (ipynb_test_calls == NULL) return g_strdup("");
    gchar* text = g_strdup(ipynb_test_calls->str);
    g_string_truncate(ipynb_test_calls, 0);
    return g_strchomp(text);
}

/* A status set: logged as it comes (its error once the next one comes, or
 * when the log is taken: set after the text) */
static void ipynb_test_on_status(GObject* label, GParamSpec* pspec, gpointer data) {
    (void)pspec;
    IpynbTab* t = data;
    if (t != ipynb_test_watched) return;
    ipynb_test_flush_status(); /* the one before */
    ipynb_test_status = g_strdup_printf("status(%s", gtk_label_get_text(GTK_LABEL(label)));
}

static void ipynb_test_on_focus(GtkEventControllerFocus* focus, gpointer data) {
    IpynbTab* t = data;
    if (t != ipynb_test_watched) return;
    GtkWidget* view = gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(focus));
    for (guint i = 0; i < t->views->len; i++) {
        if (g_ptr_array_index(t->views, i) != view) continue;
        if (!ipynb_test_no_focus) ipynb_test_log("focus(%u,%d)", i, t->extending);
        t->current = i;
    }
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
        GtkEventController* focus = gtk_event_controller_focus_new();
        g_signal_connect(focus, "enter", G_CALLBACK(ipynb_test_on_focus), t);
        gtk_widget_add_controller(view, focus);
        gtk_box_append(GTK_BOX(cell), view);
        gtk_box_append(GTK_BOX(t->cells_box), cell);
        g_ptr_array_add(t->views, view);
    }
    g_object_set_data(G_OBJECT(t->cells_box), "ipynb-test-first-view", t->views->len > 0 ? g_ptr_array_index(t->views, 0) : NULL);
    if (ipynb_test_on_build != NULL) ipynb_test_on_build(t);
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
    g_object_set_data(G_OBJECT(t->root), "lookin-ipynb-tab", t);
    t->kernel_button = g_object_ref_sink(gtk_menu_button_new());
    t->info = gtk_label_new("");
    t->status = gtk_label_new("");
    g_signal_connect(t->status, "notify::label", G_CALLBACK(ipynb_test_on_status), t);
    gtk_box_append(GTK_BOX(t->root), t->status);
    gtk_box_append(GTK_BOX(t->root), t->info);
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
    ipynb_test_watched = t;
    ipynb_test_build_cells(t);
    gtk_window_set_child(GTK_WINDOW(*win), t->root);
    gtk_window_present(GTK_WINDOW(*win));
    /* Shown, no cell with the focus, nothing logged */
    ipynb_test_spin(20);
    gtk_root_set_focus(GTK_ROOT(*win), NULL);
    g_free(ipynb_test_take_calls());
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

/* A Jupyter notebook tab made by hand for the differential tests of the
 * files of the tab (tools/rust_diff/diff_ipynb_*.c), on gtk_side.h: an
 * IpynbTab (ipynb_tab_private.h) over a notebook parsed from one of a few
 * texts, each cell a box (.ipynb-cell) holding a head box and its source
 * view (t->views), in a scrolled window in a window. The harness wraps the
 * functions of the other files of the tab (-Wl,--wrap=...) and logs their
 * calls with IPYNB_LOG(). */
#ifndef IPYNB_SIDE_H
#define IPYNB_SIDE_H

#include "jupyter/ipynb_doc.h"
#include "jupyter/ipynb_tab_private.h"
#include "gtk_side.h"

static GString* ipynb_calls;
#define IPYNB_LOG(...) g_string_append_printf(ipynb_calls, __VA_ARGS__)

/* Notebooks: headings at several levels, code with outputs (text, error,
 * execution counts), raw cells, an empty one */
static const gchar* const IPYNB_DOCS[] = {
    "{\"cells\": [{\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"# Title\\n\", \"text\"]},"
    " {\"cell_type\": \"code\", \"execution_count\": 3, \"metadata\": {}, \"outputs\": [{\"name\": \"stdout\","
    " \"output_type\": \"stream\", \"text\": [\"hello\\n\"]}], \"source\": [\"print('hello')\"]},"
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"## Part\"]},"
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": [\"\\n\", \"  \\n\", \"x = 1\\n\", \"y = 2\"]},"
    " {\"cell_type\": \"raw\", \"metadata\": {}, \"source\": [\"raw text\"]}],"
    " \"metadata\": {\"kernelspec\": {\"name\": \"python3\", \"language\": \"python\", \"display_name\": \"Python 3\"}},"
    " \"nbformat\": 4, \"nbformat_minor\": 5}",
    "{\"cells\": [{\"cell_type\": \"code\", \"execution_count\": 1, \"metadata\": {}, \"outputs\": [{\"ename\": \"E\","
    " \"evalue\": \"bad\", \"output_type\": \"error\", \"traceback\": [\"Traceback\", \"E: bad\"]}, {\"name\": \"stdout\","
    " \"output_type\": \"stream\", \"text\": \"a\\nb\\n\"}], \"source\": \"1/0\"}],"
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 4}",
    "{\"cells\": [{\"cell_type\": \"markdown\", \"metadata\": {\"jp-MarkdownHeadingCollapsed\": true}, \"source\": \"# One\"},"
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {\"jupyter\": {\"source_hidden\": true}}, \"outputs\": [], \"source\": \"a = 1\\nb = 2\\nc = 3\"},"
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": \"### Three\"},"
    " {\"cell_type\": \"code\", \"execution_count\": 7, \"metadata\": {\"jupyter\": {\"outputs_hidden\": true}}, \"outputs\":"
    " [{\"data\": {\"text/plain\": [\"42\"]}, \"execution_count\": 7, \"metadata\": {}, \"output_type\": \"execute_result\"}], \"source\": \"42\"},"
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": \"# Two\"},"
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": \"\"}],"
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}",
    "{\"cells\": [], \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}",
};

/* widget_dump() of w without the tooltip windows (shown or not as the
 * pointer of the X server happens to rest: not the module's) */
static gchar* ipynb_side_dump(GtkWidget* w) {
    gchar* dump = widget_dump(w);
    gchar** lines = g_strsplit(dump, "\n", -1);
    g_free(dump);
    GString* out = g_string_new(NULL);
    gint skip = -1; /* the indent of the tooltip window being skipped */
    for (gint i = 0; lines[i] != NULL; i++) {
        gint indent = 0;
        while (lines[i][indent] == ' ') indent++;
        if (skip >= 0 && indent > skip) continue;
        skip = -1;
        if (g_str_has_prefix(lines[i] + indent, "GtkTooltipWindow")) {
            skip = indent;
            continue;
        }
        if (lines[i][0] != '\0') g_string_append_printf(out, "%s\n", lines[i]);
    }
    g_strfreev(lines);
    return g_string_free(out, FALSE);
}

/* The cells of t built again from t->doc (as the tab does) */
static void ipynb_side_build_cells(IpynbTab* t) {
    GtkWidget* c;
    while ((c = gtk_widget_get_first_child(t->cells_box)) != NULL) gtk_box_remove(GTK_BOX(t->cells_box), c);
    g_ptr_array_set_size(t->views, 0);
    guint n = ipynb_doc_n_cells(t->doc);
    for (guint i = 0; i < n; i++) {
        GtkWidget* cell = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_add_css_class(cell, "ipynb-cell");
        GtkWidget* head = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 4);
        gtk_widget_add_css_class(head, "ipynb-cell-head");
        gtk_box_append(GTK_BOX(head), gtk_label_new(ipynb_doc_cell_type(t->doc, i) == IPYNB_CELL_CODE ? "Code" : "Text"));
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

/* A tab over IPYNB_DOCS[which] in a new window (*win) */
static IpynbTab* ipynb_side_tab(GtkWidget** win, guint which) {
    IpynbTab* t = g_new0(IpynbTab, 1);
    t->app = g_new0(AppData, 1);
    *win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(*win), 640, 480);
    t->app->window = GTK_WINDOW(*win);
    t->app->editor_tagbar_width = 180;
    const gchar* json = IPYNB_DOCS[which % G_N_ELEMENTS(IPYNB_DOCS)];
    t->doc = ipynb_doc_parse(json, strlen(json), NULL);
    if (t->doc == NULL) g_error("notebook %u not parsed", which);
    t->root = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_add_css_class(t->root, "ipynb-tab");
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
    gtk_box_append(GTK_BOX(t->root), t->info);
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
    t->dir = g_strdup(gtk_side_dir);
    ipynb_side_build_cells(t);
    gtk_window_set_child(GTK_WINDOW(*win), t->root);
    gtk_window_present(GTK_WINDOW(*win));
    return t;
}

/* The notebook and the fields of t the files change */
static void ipynb_side_tab_state(IpynbTab* t, GString* s) {
    gchar* json = ipynb_doc_to_json(t->doc);
    /* The ids of new cells are random (each side its own): masked */
    GRegex* id = g_regex_new("\"id\": \"[^\"]*\"", 0, 0, NULL);
    gchar* masked = g_regex_replace_literal(id, json, -1, 0, "\"id\": \"…\"", 0, NULL);
    g_regex_unref(id);
    g_string_append_printf(s, "doc %s\n", masked);
    g_free(masked);
    g_free(json);
    g_string_append_printf(s, "current %u anchor %d extending %d dirty %d deleted %u at %u merged %d undo %d path %s name %s dir-same %d\n",
                           t->current, t->anchor != 0 ? ipynb_doc_find_cell(t->doc, t->anchor) : -2, t->extending,
                           t->dirty, t->deleted->len, t->deleted_at,
                           t->deleted_merged != 0 ? ipynb_doc_find_cell(t->doc, t->deleted_merged) : -2,
                           gtk_widget_get_visible(t->undo_button), t->path != NULL ? t->path : "(null)", t->name,
                           g_strcmp0(t->dir, gtk_side_dir));
    GList* keys = g_hash_table_get_keys(t->editing);
    g_string_append(s, "editing");
    for (guint i = 0; i < ipynb_doc_n_cells(t->doc); i++) {
        if (g_hash_table_contains(t->editing, GUINT_TO_POINTER(ipynb_doc_cell_key(t->doc, i)))) g_string_append_printf(s, " %u", i);
    }
    g_list_free(keys);
    g_string_append_printf(s, " (%u keys)\n", g_hash_table_size(t->editing));
}

/* Free t (its window destroyed by the caller first) */
static void ipynb_side_tab_free(IpynbTab* t) {
    g_ptr_array_unref(t->views);
    g_hash_table_unref(t->running);
    g_hash_table_unref(t->editing);
    g_hash_table_unref(t->stale);
    for (guint i = 0; i < t->deleted->len; i++) ipynb_cell_free(g_ptr_array_index(t->deleted, i));
    g_ptr_array_unref(t->deleted);
    g_object_unref(t->tab_label);
    ipynb_doc_free(t->doc);
    g_free(t->path);
    g_free(t->name);
    g_free(t->dir);
    /* t->app kept: a timer may still hold it */
}

#endif /* IPYNB_SIDE_H */

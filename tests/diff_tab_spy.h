/* The real Diff tabs for the unit tests of modules that open them
 * (diff_tab.h is Rust: a test may not wrap it, see tools/check_rust_wraps.sh).
 * diff_tab_spy_take(window, out) finds the Diff tabs open in a window, waits
 * for each comparison to end (polled, up to 10 s), appends
 * "[diff <tab title>|<left header>|<right header>|<stats>|<left text>|<right text>]"
 * per tab to out, then closes them. The app needs a notebook and an editor
 * box (a hidden one: the tabs go to the preview notebook) for the tabs to
 * open. Include after the module's headers. */
#ifndef DIFF_TAB_SPY_H
#define DIFF_TAB_SPY_H

#include "preview/diff_tab.h"
#include <gtk/gtk.h>

static inline void diff_tab_spy_collect(GtkWidget* w, GPtrArray* out) {
    if (g_object_get_data(G_OBJECT(w), "diff-tab") != NULL) {
        g_ptr_array_add(out, w);
        return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        diff_tab_spy_collect(c, out);
    }
}

/* The first widget of type t in w (w included), or NULL */
static inline GtkWidget* diff_tab_spy_find(GtkWidget* w, GType t) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = diff_tab_spy_find(c, t);
        if (f != NULL) return f;
    }
    return NULL;
}

static inline gchar* diff_tab_spy_text(GtkWidget* view) {
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    GtkTextIter s, e;
    gtk_text_buffer_get_bounds(b, &s, &e);
    return gtk_text_buffer_get_text(b, &s, &e, TRUE);
}

/* The parts of a Diff tab (its root box): the stats label, the left and
 * right boxes of the split view (header, scrolled view) */
static inline GtkWidget* diff_tab_spy_stats(GtkWidget* page) {
    return gtk_widget_get_first_child(gtk_widget_get_first_child(page));
}

static inline GtkWidget* diff_tab_spy_side(GtkWidget* page, gboolean right) {
    GtkWidget* stack = gtk_widget_get_last_child(page);
    GtkWidget* paned = gtk_stack_get_child_by_name(GTK_STACK(stack), "split");
    return right ? gtk_paned_get_end_child(GTK_PANED(paned)) : gtk_paned_get_start_child(GTK_PANED(paned));
}

/* The comparison of page done (its stats no longer "Comparing…"), polled up to 10 s */
static inline gboolean diff_tab_spy_wait(GtkWidget* page) {
    GtkWidget* stats = diff_tab_spy_stats(page);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (g_strcmp0(gtk_label_get_text(GTK_LABEL(stats)), "Comparing…") == 0) {
        if (g_get_monotonic_time() > end) return FALSE;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    return TRUE;
}

static inline void diff_tab_spy_describe(GtkWidget* page, GString* out) {
    g_assert_true(diff_tab_spy_wait(page));
    GtkWidget* nb = gtk_widget_get_ancestor(page, GTK_TYPE_NOTEBOOK);
    GtkWidget* tab = nb != NULL ? gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), page) : NULL;
    const gchar* title = tab != NULL ? gtk_widget_get_tooltip_text(tab) : NULL;
    GtkWidget* l = diff_tab_spy_side(page, FALSE);
    GtkWidget* r = diff_tab_spy_side(page, TRUE);
    gchar* lt = diff_tab_spy_text(diff_tab_spy_find(l, GTK_TYPE_TEXT_VIEW));
    gchar* rt = diff_tab_spy_text(diff_tab_spy_find(r, GTK_TYPE_TEXT_VIEW));
    g_string_append_printf(out, "[diff %s|%s|%s|%s|%s|%s]", title != NULL ? title : "(no tab)",
                           gtk_label_get_text(GTK_LABEL(gtk_widget_get_first_child(l))),
                           gtk_label_get_text(GTK_LABEL(gtk_widget_get_first_child(r))),
                           gtk_label_get_text(GTK_LABEL(diff_tab_spy_stats(page))), lt, rt);
    g_free(lt);
    g_free(rt);
}

/* Describe then close the Diff tabs of window; FALSE when there is none */
static inline gboolean diff_tab_spy_take(GtkWidget* window, GString* out) {
    GPtrArray* pages = g_ptr_array_new();
    diff_tab_spy_collect(window, pages);
    for (guint i = 0; i < pages->len; i++) {
        GtkWidget* page = g_ptr_array_index(pages, i);
        diff_tab_spy_describe(page, out);
        GtkWidget* nb = gtk_widget_get_ancestor(page, GTK_TYPE_NOTEBOOK);
        if (nb != NULL) gtk_notebook_remove_page(GTK_NOTEBOOK(nb), gtk_notebook_page_num(GTK_NOTEBOOK(nb), page));
    }
    gboolean any = pages->len > 0;
    g_ptr_array_unref(pages);
    return any;
}

#endif /* DIFF_TAB_SPY_H */

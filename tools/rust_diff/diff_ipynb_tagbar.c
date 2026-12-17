/* Differential test of ipynb_tagbar (tools/rust_difftest.sh
 * src/jupyter/ipynb_tagbar.c, with EXTRA_CFLAGS of the renames below and
 * -Wl,--wrap=ipynb_tab_focus_cell), on the frame of gtk_side.h and
 * ipynb_side.h.
 *
 * ipynb_tab_focus_cell() is wrapped: it logs its index, makes the cell the
 * current one and focuses its view. Each round: a tab over one of the
 * notebooks of ipynb_side.h (cells added at times: a long notebook), its
 * scrolled cells put beside the tagbar by the side's ipynb_tagbar_wrap()
 * (the shared width 0 or 180); shown at once at times; animations off.
 * Random steps: toggle, set_shown (on or off), the notebook changed (a
 * heading inserted, a cell's source made a heading or text, a cell
 * removed) then changed() with a wait shorter or longer than the refresh
 * delay, the current cell changed then cursor_moved() with a wait longer
 * than its delay, hidden then the current cell moved then shown, a row of
 * the list activated (its cell focused and scrolled to the top), the list
 * focused, Escape or q typed in it, the tagbar released (every call then
 * does nothing), a wait. Compared after each step: the tab's widget tree
 * (the pane, its list rows and header), the vertical scroll position,
 * shown / has_focus / list, the calls logged, the notebook and the tab's
 * fields; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "ipynb_side.h"

GtkWidget* c_ipynb_tagbar_wrap(IpynbTab* t, GtkWidget* content);
void c_ipynb_tagbar_release(IpynbTab* t);
void c_ipynb_tagbar_changed(IpynbTab* t);
void c_ipynb_tagbar_cursor_moved(IpynbTab* t);
void c_ipynb_tagbar_toggle(IpynbTab* t);
void c_ipynb_tagbar_set_shown(IpynbTab* t, gboolean shown);
gboolean c_ipynb_tagbar_shown(IpynbTab* t);
GtkWidget* c_ipynb_tagbar_list(IpynbTab* t);
gboolean c_ipynb_tagbar_has_focus(IpynbTab* t);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

void __wrap_ipynb_tab_focus_cell(IpynbTab* t, guint index) {
    IPYNB_LOG("focus_cell(%u) ", index);
    if (index >= t->views->len) return;
    t->current = index;
    gtk_widget_grab_focus(g_ptr_array_index(t->views, index));
}

static const gchar* const SOURCES[] = {"# Top", "## Sub part", "### Deep", "plain text", "#### Four\nmore",
                                       "# Again", "", "# Élan"};

static void state(IpynbTab* t, GString* s) {
    gchar* dump = ipynb_side_dump(t->root);
    g_string_append(s, dump);
    g_free(dump);
    GtkAdjustment* adj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(t->scroll));
    g_string_append_printf(s, "scroll %.0f of %.0f\n", gtk_adjustment_get_value(adj), gtk_adjustment_get_upper(adj));
    GtkWidget* list = CALL(ipynb_tagbar_list)(t);
    g_string_append_printf(s, "tagbar %d shown %d has_focus %d list %d", t->tagbar != NULL,
                           CALL(ipynb_tagbar_shown)(t), CALL(ipynb_tagbar_has_focus)(t), list != NULL);
    if (list != NULL) {
        GtkSelectionModel* model = gtk_list_view_get_model(GTK_LIST_VIEW(list));
        g_string_append_printf(s, " rows %u", g_list_model_get_n_items(G_LIST_MODEL(model)));
        if (GTK_IS_SINGLE_SELECTION(model)) {
            g_string_append_printf(s, " selected %u", gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(model)));
        }
    }
    GtkWidget* focus = gtk_root_get_focus(gtk_widget_get_root(t->root));
    g_string_append_printf(s, " focus %s\n", focus != NULL ? G_OBJECT_TYPE_NAME(focus) : "-");
    g_string_append_printf(s, "calls: %s\n", ipynb_calls->str);
    g_string_truncate(ipynb_calls, 0);
    ipynb_side_tab_state(t, s);
}

static void key(GtkWidget* w, guint keyval) {
    GtkEventController* found = NULL;
    for (GtkWidget* x = w; x != NULL && found == NULL; x = gtk_widget_get_parent(x)) {
        GListModel* ctl = gtk_widget_observe_controllers(x);
        for (guint i = 0; i < g_list_model_get_n_items(ctl) && found == NULL; i++) {
            GtkEventController* c = g_list_model_get_item(ctl, i);
            if (GTK_IS_EVENT_CONTROLLER_KEY(c)) found = c;
            g_object_unref(c);
        }
        g_object_unref(ctl);
    }
    gboolean handled = FALSE;
    if (found != NULL) g_signal_emit_by_name(found, "key-pressed", keyval, 0, 0, &handled);
}

static void run(guint rounds) {
    ipynb_calls = g_string_new(NULL);
    /* The scroll to a focused cell, at once */
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, "gtk-cursor-blink", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win;
        IpynbTab* t = ipynb_side_tab(&win, (guint)gtk_side_pick(4));
        t->app->editor_tagbar_width = gtk_side_pick(2) ? 180 : 0;
        if (gtk_side_pick(3) != 0) {
            /* A long notebook: the view scrolls */
            for (gint k = 4 + gtk_side_pick(8); k > 0; k--) {
                guint n = ipynb_doc_n_cells(t->doc);
                guint at = (guint)gtk_side_pick((gint)n + 1);
                gboolean heading = gtk_side_pick(2);
                ipynb_doc_insert_cell(t->doc, at, heading ? IPYNB_CELL_MARKDOWN : IPYNB_CELL_CODE);
                ipynb_doc_set_source(t->doc, at, heading ? gtk_side_some(SOURCES, G_N_ELEMENTS(SOURCES))
                                                         : "a = 1\nb = 2\nc = 3\nd = 4\ne = 5\nf = 6");
            }
            ipynb_side_build_cells(t);
        }
        t->current = (guint)gtk_side_pick((gint)MAX(t->views->len, 1));
        g_object_ref(t->scroll);
        gtk_box_remove(GTK_BOX(t->root), t->scroll);
        GtkWidget* paned = CALL(ipynb_tagbar_wrap)(t, t->scroll);
        g_object_unref(t->scroll);
        gtk_widget_set_vexpand(paned, TRUE);
        gtk_box_prepend(GTK_BOX(t->root), paned);
        if (gtk_side_pick(2)) CALL(ipynb_tagbar_set_shown)(t, TRUE);
        gtk_side_wait(win, 60);
        GString* s = g_string_new("build\n");
        state(t, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(13);
            gint wait = 40;
            guint n = ipynb_doc_n_cells(t->doc);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
                g_string_append(s, "toggle");
                CALL(ipynb_tagbar_toggle)(t);
                break;
            case 1: {
                gboolean on = gtk_side_pick(2);
                g_string_append_printf(s, "set_shown %d", on);
                CALL(ipynb_tagbar_set_shown)(t, on);
                break;
            }
            case 2:
            case 3: { /* the notebook changed */
                gint how = gtk_side_pick(3);
                guint k = (guint)gtk_side_pick((gint)n + 1);
                const gchar* src = gtk_side_some(SOURCES, G_N_ELEMENTS(SOURCES));
                if (how == 0 || n == 0) {
                    ipynb_doc_insert_cell(t->doc, MIN(k, n), IPYNB_CELL_MARKDOWN);
                    ipynb_doc_set_source(t->doc, MIN(k, n), src);
                } else if (how == 1) {
                    k = MIN(k, n - 1);
                    if (ipynb_doc_cell_type(t->doc, k) != IPYNB_CELL_MARKDOWN) ipynb_doc_set_type(t->doc, k, IPYNB_CELL_MARKDOWN);
                    ipynb_doc_set_source(t->doc, k, src);
                } else {
                    ipynb_doc_remove_cell(t->doc, MIN(k, n - 1));
                }
                ipynb_side_build_cells(t);
                if (t->current >= t->views->len) t->current = t->views->len > 0 ? t->views->len - 1 : 0;
                wait = gtk_side_pick(2) ? 100 : 900;
                g_string_append_printf(s, "changed %d at %u wait %d", how, k, wait);
                CALL(ipynb_tagbar_changed)(t);
                break;
            }
            case 4:
            case 5: { /* the current cell moved */
                t->current = (guint)gtk_side_pick((gint)MAX(n, 1));
                g_string_append_printf(s, "cursor %u", t->current);
                CALL(ipynb_tagbar_cursor_moved)(t);
                if (gtk_side_pick(2)) CALL(ipynb_tagbar_cursor_moved)(t); /* already pending */
                wait = 300;
                break;
            }
            case 6:
            case 7: { /* a row activated */
                GtkWidget* list = CALL(ipynb_tagbar_list)(t);
                guint rows = list != NULL ? g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)))) : 0;
                guint r = (guint)gtk_side_pick((gint)MAX(rows, 1));
                g_string_append_printf(s, "activate %u of %u", r, rows);
                if (r < rows) g_signal_emit_by_name(list, "activate", r);
                wait = 200;
                break;
            }
            case 8: { /* the list focused, a key typed */
                GtkWidget* list = CALL(ipynb_tagbar_list)(t);
                guint keys[] = {GDK_KEY_Escape, GDK_KEY_q, GDK_KEY_Down, GDK_KEY_Return};
                guint kv = keys[gtk_side_pick(4)];
                g_string_append_printf(s, "key %s in list %d", gdk_keyval_name(kv), list != NULL);
                if (list != NULL) {
                    gtk_widget_grab_focus(list);
                    gtk_side_wait(win, 20);
                    GtkWidget* focus = gtk_root_get_focus(gtk_widget_get_root(list));
                    key(focus != NULL ? focus : list, kv);
                }
                wait = 200;
                break;
            }
            case 9:
                if (gtk_side_pick(4) == 0) {
                    g_string_append(s, "release");
                    CALL(ipynb_tagbar_release)(t);
                } else {
                    g_string_append(s, "focus view");
                    if (t->views->len > 0) gtk_widget_grab_focus(g_ptr_array_index(t->views, 0));
                }
                break;
            case 10: { /* hidden, the current cell moved, shown again */
                CALL(ipynb_tagbar_set_shown)(t, FALSE);
                t->current = (guint)gtk_side_pick((gint)MAX(n, 1));
                CALL(ipynb_tagbar_cursor_moved)(t);
                CALL(ipynb_tagbar_set_shown)(t, TRUE);
                g_string_append_printf(s, "hidden, cursor %u, shown", t->current);
                break;
            }
            default:
                wait = gtk_side_pick(2) ? 100 : 800;
                g_string_append_printf(s, "wait %d", wait);
                break;
            }
            gtk_side_wait(win, wait);
            g_string_append_c(s, '\n');
            state(t, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        CALL(ipynb_tagbar_release)(t);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
        ipynb_side_tab_free(t);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "ipynb_tagbar", run);
}

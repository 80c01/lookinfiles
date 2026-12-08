/* Differential test of ipynb_select (tools/rust_difftest.sh
 * src/jupyter/ipynb_select.c, with EXTRA_CFLAGS of the renames below and the
 * --wrap= of EXTRA_LDFLAGS), on the frame of gtk_side.h and ipynb_side.h.
 *
 * The functions of ipynb_tab.c it calls are wrapped: they log their
 * arguments (ipynb_tab_focus_cell() makes the cell the current one,
 * ipynb_tab_queue_rebuild() has the cells built again after the step);
 * marking the notebook changed and folding run for real (the save timer
 * dropped after each step). Each round: a tab over one of the notebooks of
 * ipynb_side.h, the side's ipynb_select_add_head() on each cell's head.
 * Random steps: the current cell or the anchor changed (a cell's key, a
 * key gone, none), a click on a head with or without Shift (the gesture's
 * "pressed"), extend / extend_to, clear, show, count / count_at / range,
 * move up or down, delete, undo, set_type, copy, cut, paste (the clipboard
 * shared by the rounds), merge, the keys (Escape, Ctrl+Shift+Up / Down /
 * C / X / V / M, others, other modifiers), a run selected then deleted or
 * merged then undone, a cell hidden (as a folded section hides it), a
 * wait; the index acted on often the current cell's (in the run). Compared
 * after each step: the results, the cells' classes (selected), the calls
 * logged, the notebook and the tab's fields (deleted cells, Undo shown);
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "ipynb_side.h"

void c_ipynb_select_range(IpynbTab* t, guint index, guint* first, guint* last);
guint c_ipynb_select_count(IpynbTab* t);
guint c_ipynb_select_count_at(IpynbTab* t, guint index);
void c_ipynb_select_show(IpynbTab* t);
void c_ipynb_select_clear(IpynbTab* t);
void c_ipynb_select_extend(IpynbTab* t, gint step);
void c_ipynb_select_extend_to(IpynbTab* t, guint index);
void c_ipynb_select_add_head(IpynbTab* t, guint index, GtkWidget* head);
void c_ipynb_select_move(IpynbTab* t, guint index, gint by);
void c_ipynb_select_delete(IpynbTab* t, guint index);
void c_ipynb_select_undo_delete(IpynbTab* t);
void c_ipynb_select_drop_deleted(IpynbTab* t);
void c_ipynb_select_set_type(IpynbTab* t, guint index, IpynbCellType type);
void c_ipynb_select_copy(IpynbTab* t, guint index);
void c_ipynb_select_cut(IpynbTab* t, guint index);
void c_ipynb_select_paste(IpynbTab* t, guint index);
void c_ipynb_select_merge(IpynbTab* t, guint index);
gboolean c_ipynb_select_key(IpynbTab* t, guint keyval, GdkModifierType mods);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gboolean rebuild_asked;

void __wrap_ipynb_tab_update_info(IpynbTab* t) {
    (void)t;
    IPYNB_LOG("update_info ");
}

void __wrap_ipynb_tab_focus_cell(IpynbTab* t, guint index) {
    IPYNB_LOG("focus_cell(%u extending %d) ", index, t->extending);
    if (index < t->views->len) t->current = index;
}

void __wrap_ipynb_tab_queue_rebuild(IpynbTab* t, guint focus) {
    IPYNB_LOG("queue_rebuild(%u) ", focus);
    t->current = focus;
    rebuild_asked = TRUE;
}

void __wrap_ipynb_tab_set_status(IpynbTab* t, const gchar* text, gboolean error) {
    (void)t;
    IPYNB_LOG("status(%s, %d) ", text, error);
}

static void attach_all(IpynbTab* t) {
    for (guint i = 0; i < t->views->len; i++) {
        GtkWidget* head = gtk_widget_get_first_child(gtk_widget_get_parent(g_ptr_array_index(t->views, i)));
        CALL(ipynb_select_add_head)(t, i, head);
    }
}

static void state(IpynbTab* t, GString* s) {
    g_string_append(s, "cells");
    for (guint i = 0; i < t->views->len; i++) {
        GtkWidget* cell = gtk_widget_get_parent(g_ptr_array_index(t->views, i));
        g_string_append_printf(s, " %u:%s%s", i, gtk_widget_has_css_class(cell, "ipynb-selected") ? "sel" : "-",
                               gtk_widget_get_visible(cell) ? "" : "(hidden)");
    }
    g_string_append_printf(s, "\ncalls: %s\n", ipynb_calls->str);
    g_string_truncate(ipynb_calls, 0);
    ipynb_side_tab_state(t, s);
    /* The save after a change: not this test's (and not timed by steps) */
    g_string_append_printf(s, "save pending %d\n", t->save_source != 0);
    if (t->save_source != 0) g_source_remove(t->save_source);
    t->save_source = 0;
}

static GtkGesture* click_gesture(GtkWidget* w) {
    GListModel* ctl = gtk_widget_observe_controllers(w);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c)) found = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(ctl);
    return found;
}

static void run(guint rounds) {
    ipynb_calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win;
        IpynbTab* t = ipynb_side_tab(&win, (guint)gtk_side_pick(4));
        if (ipynb_doc_n_cells(t->doc) == 0 || gtk_side_pick(3) == 0) {
            /* More cells to select */
            for (gint k = 3 + gtk_side_pick(4); k > 0; k--) {
                guint n = ipynb_doc_n_cells(t->doc);
                guint at = (guint)gtk_side_pick((gint)n + 1);
                ipynb_doc_insert_cell(t->doc, at, (IpynbCellType)gtk_side_pick(3));
                gchar* src = g_strdup_printf("cell %d", k);
                ipynb_doc_set_source(t->doc, at, src);
                g_free(src);
            }
            ipynb_side_build_cells(t);
        }
        attach_all(t);
        t->current = (guint)gtk_side_pick((gint)t->views->len);
        gtk_side_wait(win, 40);
        GString* s = g_string_new(NULL);
        gint steps = 5 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(25);
            guint n = ipynb_doc_n_cells(t->doc);
            guint k = (guint)gtk_side_pick((gint)n + 2);
            if (gtk_side_pick(10) == 0) k = G_MAXUINT;
            if (gtk_side_pick(3) == 0) k = t->current; /* in the selected run, if any */
            g_string_append_printf(s, "step %d on %u: ", what, k);
            switch (what) {
            case 0:
                t->current = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                g_string_append_printf(s, "current %u", t->current);
                break;
            case 1: {
                gint how = gtk_side_pick(4);
                t->anchor = how == 0 ? 0 : how == 1 ? 987654 : n > 0 ? ipynb_doc_cell_key(t->doc, (guint)gtk_side_pick((gint)n)) : 0;
                g_string_append_printf(s, "anchor %d", how);
                break;
            }
            case 2: { /* a click on a head */
                gboolean shift = gtk_side_pick(2);
                g_string_append_printf(s, "click shift %d", shift);
                if (k < t->views->len) {
                    GtkWidget* head = gtk_widget_get_first_child(gtk_widget_get_parent(g_ptr_array_index(t->views, k)));
                    GtkGesture* g = click_gesture(head);
                    /* The modifiers come from the current event: none outside one; Shift as extend_to */
                    if (g != NULL && !shift) g_signal_emit_by_name(g, "pressed", 1, 5.0, 5.0);
                    if (shift) CALL(ipynb_select_extend_to)(t, k);
                }
                break;
            }
            case 3: {
                gint step = gtk_side_pick(2) ? 1 : -1;
                g_string_append_printf(s, "extend %d", step);
                CALL(ipynb_select_extend)(t, step);
                break;
            }
            case 4:
                g_string_append(s, "extend_to");
                CALL(ipynb_select_extend_to)(t, k);
                break;
            case 5:
                g_string_append(s, "clear");
                CALL(ipynb_select_clear)(t);
                break;
            case 6:
                g_string_append(s, "show");
                CALL(ipynb_select_show)(t);
                break;
            case 7: {
                guint first = 77, last = 77;
                guint c = CALL(ipynb_select_count)(t);
                guint ca = CALL(ipynb_select_count_at)(t, k);
                CALL(ipynb_select_range)(t, k, &first, &last);
                g_string_append_printf(s, "count %u at %u range %u..%u", c, ca, first, last);
                break;
            }
            case 8:
            case 9: {
                gint by = gtk_side_pick(2) ? 1 : -1;
                g_string_append_printf(s, "move %d", by);
                CALL(ipynb_select_move)(t, k, by);
                break;
            }
            case 10:
                g_string_append(s, "delete");
                CALL(ipynb_select_delete)(t, k);
                break;
            case 11:
                g_string_append(s, "undo");
                CALL(ipynb_select_undo_delete)(t);
                break;
            case 12: {
                IpynbCellType type = (IpynbCellType)gtk_side_pick(3);
                g_string_append_printf(s, "set_type %d", type);
                CALL(ipynb_select_set_type)(t, k, type);
                break;
            }
            case 13:
                g_string_append(s, "copy");
                CALL(ipynb_select_copy)(t, k);
                break;
            case 14:
                g_string_append(s, "cut");
                CALL(ipynb_select_cut)(t, k);
                break;
            case 15:
                g_string_append(s, "paste");
                CALL(ipynb_select_paste)(t, k);
                break;
            case 16:
                g_string_append(s, "merge");
                CALL(ipynb_select_merge)(t, k);
                break;
            case 17:
            case 18:
            case 19: { /* a key */
                static const guint KEYS[] = {GDK_KEY_Escape, GDK_KEY_Up, GDK_KEY_Down, GDK_KEY_c, GDK_KEY_C, GDK_KEY_x,
                                             GDK_KEY_v, GDK_KEY_m, GDK_KEY_M, GDK_KEY_a, GDK_KEY_Left};
                static const GdkModifierType MODS[] = {0, GDK_CONTROL_MASK | GDK_SHIFT_MASK, GDK_CONTROL_MASK,
                                                       GDK_SHIFT_MASK, GDK_CONTROL_MASK | GDK_SHIFT_MASK | GDK_ALT_MASK};
                guint kv = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                gboolean r = CALL(ipynb_select_key)(t, kv, mods);
                g_string_append_printf(s, "key %s mods %d -> %d", gdk_keyval_name(kv), mods, r);
                break;
            }
            case 21: { /* a run selected, then deleted or merged, then undone */
                if (n > 1) {
                    t->anchor = ipynb_doc_cell_key(t->doc, (guint)gtk_side_pick((gint)n));
                    t->current = (guint)gtk_side_pick((gint)n);
                }
                gboolean merge = gtk_side_pick(2);
                g_string_append_printf(s, "run %s then undo", merge ? "merged" : "deleted");
                if (merge) {
                    CALL(ipynb_select_merge)(t, t->current);
                } else {
                    CALL(ipynb_select_delete)(t, t->current);
                }
                g_string_append_printf(s, " anchor %d", t->anchor != 0 ? ipynb_doc_find_cell(t->doc, t->anchor) : -2);
                CALL(ipynb_select_undo_delete)(t);
                break;
            }
            case 20:
                if (k < t->views->len) {
                    GtkWidget* cell = gtk_widget_get_parent(g_ptr_array_index(t->views, k));
                    gtk_widget_set_visible(cell, !gtk_widget_get_visible(cell));
                }
                g_string_append(s, "hide / show a cell");
                break;
            default:
                g_string_append(s, "wait");
                break;
            }
            if (rebuild_asked) {
                rebuild_asked = FALSE;
                ipynb_side_build_cells(t);
                attach_all(t);
                CALL(ipynb_select_show)(t);
            }
            gtk_side_wait(win, 30);
            g_string_append_c(s, '\n');
            state(t, s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        if (t->save_source != 0) g_source_remove(t->save_source);
        t->save_source = 0;
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
        ipynb_side_tab_free(t);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "ipynb_select", run);
}

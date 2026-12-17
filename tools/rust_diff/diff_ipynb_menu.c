/* Differential test of ipynb_menu (tools/rust_difftest.sh
 * src/jupyter/ipynb_menu.c, with EXTRA_CFLAGS of the renames below and the
 * --wrap= of EXTRA_LDFLAGS), on the frame of gtk_side.h and ipynb_side.h.
 *
 * The functions of the other files the menus call are wrapped: they log
 * their arguments (ipynb_select_count_at() answers what the harness drew;
 * ipynb_tab_queue_rebuild() has the cells built again after the step, with
 * the side's menus). Each round: a tab over one of the notebooks of
 * ipynb_side.h, the side's ipynb_menu_attach() on each cell's head and its
 * ipynb_menu_add_text() on each source view. Random steps: a right click
 * (the gesture's "pressed" at a random point of a head; the tab closed at
 * times), an item of the menu clicked (the menu opened first when none
 * shows), the menu closed, Split Cell activated in a view (the cursor or a selection anywhere in its text, an
 * empty text too), the count of selected cells drawn again, a wait.
 * Compared after each step: the tab's widget tree (the popover hung on its
 * root, its items, badges and separators), each view's extra menu (labels
 * and actions), the calls logged, the notebook and the tab's fields; every
 * message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "ipynb_side.h"

void c_ipynb_menu_attach(IpynbTab* t, guint index, GtkWidget* widget);
void c_ipynb_menu_add_text(IpynbTab* t, guint index, GtkWidget* view);

#define C (gtk_side_me == 0)

static guint count_at = 1;
static gboolean rebuild_asked;

guint __wrap_ipynb_select_count_at(IpynbTab* t, guint index) {
    (void)t;
    IPYNB_LOG("count_at(%u) ", index);
    return count_at;
}

#define LOG_INDEX(name)                                                                                                \
    void __wrap_##name(IpynbTab* t, guint index) {                                                                     \
        (void)t;                                                                                                       \
        IPYNB_LOG(#name "(%u) ", index);                                                                               \
    }
LOG_INDEX(ipynb_run_range)
LOG_INDEX(ipynb_run_from)
LOG_INDEX(ipynb_select_copy)
LOG_INDEX(ipynb_select_cut)
LOG_INDEX(ipynb_select_paste)
LOG_INDEX(ipynb_select_merge)
LOG_INDEX(ipynb_select_delete)

void __wrap_ipynb_select_clear(IpynbTab* t) {
    (void)t;
    IPYNB_LOG("select_clear ");
}

void __wrap_ipynb_tab_insert_cell(IpynbTab* t, guint at, IpynbCellType type) {
    (void)t;
    IPYNB_LOG("insert_cell(%u, %d) ", at, type);
}

void __wrap_ipynb_select_move(IpynbTab* t, guint index, gint by) {
    (void)t;
    IPYNB_LOG("move(%u, %d) ", index, by);
}

void __wrap_ipynb_tab_set_status(IpynbTab* t, const gchar* text, gboolean error) {
    (void)t;
    IPYNB_LOG("status(%s, %d) ", text, error);
}

void __wrap_ipynb_tab_mark_changed(IpynbTab* t) {
    t->dirty = TRUE;
    IPYNB_LOG("mark_changed ");
}

void __wrap_ipynb_tab_queue_rebuild(IpynbTab* t, guint focus) {
    (void)t;
    IPYNB_LOG("queue_rebuild(%u) ", focus);
    rebuild_asked = TRUE;
}

static GtkWidget* head_of(IpynbTab* t, guint i) {
    return gtk_widget_get_first_child(gtk_widget_get_parent(g_ptr_array_index(t->views, i)));
}

static void attach_all(IpynbTab* t) {
    for (guint i = 0; i < t->views->len; i++) {
        GtkWidget* view = g_ptr_array_index(t->views, i);
        if (C) {
            c_ipynb_menu_attach(t, i, head_of(t, i));
            c_ipynb_menu_add_text(t, i, view);
        } else {
            ipynb_menu_attach(t, i, head_of(t, i));
            ipynb_menu_add_text(t, i, view);
        }
    }
}

/* The popover of the menu, the last one hung on the root, or NULL */
static GtkWidget* menu_popover(IpynbTab* t) {
    GtkWidget* found = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(t->root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) found = c;
    }
    return found;
}

static void dump_menu_model(GString* s, GMenuModel* model, gint depth) {
    if (model == NULL) {
        g_string_append(s, "(none)");
        return;
    }
    gint n = g_menu_model_get_n_items(model);
    for (gint i = 0; i < n; i++) {
        gchar *label = NULL, *action = NULL;
        g_menu_model_get_item_attribute(model, i, G_MENU_ATTRIBUTE_LABEL, "s", &label);
        g_menu_model_get_item_attribute(model, i, G_MENU_ATTRIBUTE_ACTION, "s", &action);
        g_string_append_printf(s, "[%d %s %s", depth, label != NULL ? label : "-", action != NULL ? action : "-");
        GMenuModel* section = g_menu_model_get_item_link(model, i, G_MENU_LINK_SECTION);
        if (section != NULL) {
            dump_menu_model(s, section, depth + 1);
            g_object_unref(section);
        }
        g_string_append(s, "]");
        g_free(label);
        g_free(action);
    }
}

static void state(IpynbTab* t, GString* s) {
    gchar* dump = ipynb_side_dump(t->root);
    g_string_append(s, dump);
    g_free(dump);
    GtkWidget* popover = menu_popover(t);
    g_string_append_printf(s, "popover %d visible %d\n", popover != NULL,
                           popover != NULL && gtk_widget_get_visible(popover));
    for (guint i = 0; i < t->views->len; i++) {
        g_string_append_printf(s, "menu %u: ", i);
        dump_menu_model(s, gtk_text_view_get_extra_menu(GTK_TEXT_VIEW(g_ptr_array_index(t->views, i))), 0);
        g_string_append_c(s, '\n');
    }
    g_string_append_printf(s, "calls: %s\n", ipynb_calls->str);
    g_string_truncate(ipynb_calls, 0);
    ipynb_side_tab_state(t, s);
}

static void popdown_all(IpynbTab* t) {
    for (GtkWidget* c = gtk_widget_get_first_child(t->root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) gtk_popover_popdown(GTK_POPOVER(c));
    }
    gtk_side_wait(NULL, 20);
    GtkWidget* p;
    while ((p = menu_popover(t)) != NULL) gtk_widget_unparent(p);
}

static GtkGesture* click_gesture(GtkWidget* w) {
    GListModel* ctl = gtk_widget_observe_controllers(w);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY) {
            found = GTK_GESTURE(c);
        }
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
        count_at = 1 + (guint)gtk_side_pick(2) * (guint)gtk_side_pick(4);
        attach_all(t);
        gtk_side_wait(win, 60);
        GString* s = g_string_new("build\n");
        state(t, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(12);
            guint n = t->views->len;
            guint k = (guint)gtk_side_pick((gint)MAX(n, 1));
            g_string_append_printf(s, "step %d on %u: ", what, k);
            switch (what) {
            case 0:
            case 1:
            case 2: { /* a right click */
                t->closed = gtk_side_pick(8) == 0;
                gdouble x = gtk_side_pick(300), y = gtk_side_pick(20);
                g_string_append_printf(s, "right click at %.0f,%.0f closed %d", x, y, t->closed);
                if (k < n) {
                    GtkGesture* g = click_gesture(head_of(t, k));
                    if (g != NULL) g_signal_emit_by_name(g, "pressed", 1, x, y);
                }
                break;
            }
            case 3:
            case 4:
            case 5: { /* an item clicked (the menu opened first when none shows) */
                GtkWidget* p = menu_popover(t);
                if ((p == NULL || !gtk_widget_get_visible(p)) && k < n) {
                    GtkGesture* g = click_gesture(head_of(t, k));
                    if (g != NULL) g_signal_emit_by_name(g, "pressed", 1, 10.0, 10.0);
                    gtk_side_wait(win, 20);
                    p = menu_popover(t);
                }
                gint m = p != NULL ? widget_dump_count(p, GTK_TYPE_BUTTON) : 0;
                gint j = gtk_side_pick(MAX(m, 1));
                t->closed = gtk_side_pick(8) == 0;
                g_string_append_printf(s, "item %d of %d closed %d", j, m, t->closed);
                if (m > 0) g_signal_emit_by_name(widget_dump_nth(p, GTK_TYPE_BUTTON, j), "clicked");
                break;
            }
            case 6: { /* the menu closed */
                GtkWidget* p = menu_popover(t);
                g_string_append_printf(s, "popdown %d", p != NULL);
                if (p != NULL) gtk_popover_popdown(GTK_POPOVER(p));
                break;
            }
            case 7:
            case 8: { /* Split Cell */
                t->closed = gtk_side_pick(8) == 0;
                if (k >= n) {
                    g_string_append(s, "no cell");
                    break;
                }
                GtkWidget* view = g_ptr_array_index(t->views, k);
                GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
                if (gtk_side_pick(6) == 0) gtk_text_buffer_set_text(buffer, gtk_side_pick(2) ? "" : "a\n\nb\nc", -1);
                gint chars = gtk_text_buffer_get_char_count(buffer);
                gint a = gtk_side_pick(chars + 1), b = gtk_side_pick(3) == 0 ? gtk_side_pick(chars + 1) : a;
                GtkTextIter ia, ib;
                gtk_text_buffer_get_iter_at_offset(buffer, &ia, a);
                gtk_text_buffer_get_iter_at_offset(buffer, &ib, b);
                gtk_text_buffer_select_range(buffer, &ia, &ib);
                if (gtk_side_pick(4) == 0) {
                    g_hash_table_add(t->editing, GUINT_TO_POINTER(ipynb_doc_cell_key(t->doc, k)));
                }
                g_string_append_printf(s, "split %d..%d of %d closed %d", a, b, chars, t->closed);
                gtk_widget_activate_action(view, "cell.split", NULL);
                break;
            }
            case 9:
                count_at = 1 + (guint)gtk_side_pick(2) * (guint)gtk_side_pick(4);
                g_string_append_printf(s, "count %u", count_at);
                break;
            default:
                g_string_append(s, "wait");
                break;
            }
            t->closed = FALSE;
            if (rebuild_asked) {
                rebuild_asked = FALSE;
                ipynb_side_build_cells(t);
                attach_all(t);
            }
            gtk_side_wait(win, 40);
            g_string_append_c(s, '\n');
            state(t, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        popdown_all(t);
        gtk_side_wait(win, 30);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "ipynb_menu", run);
}

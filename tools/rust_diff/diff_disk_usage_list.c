/* Differential test of disk_usage_list (tools/rust_difftest.sh
 * src/diskuse/disk_usage_list.c, EXTRA_LDFLAGS="-Wl,--wrap=gtk_tooltip_set_text
 * -Wl,--wrap=gdk_clipboard_set_text"), on
 * the frame of gtk_side.h and disk_usage_side.h.
 *
 * Each round: a random tree of DiskNode (disk_usage_side.h), the list made
 * with handlers (all, some or none) in a window of random size, the
 * editor mode (the navigation keys) drawn. Random steps: a folder shown
 * (or NULL) with a row to select (or none); the progress of a scan shown
 * (folders of the root so far, its files, the same again at times); the
 * list cleared; a row selected by name (of the folder or of the progress
 * shown); a row activated (or every row); a key on the row selected or
 * on a row of any kind (Backspace, Alt+Up, the arrows, h / l,
 * C-f / C-b, Enter, others); a column sorted;
 * a right click on a cell, then an item of its menu clicked (or the menu
 * closed); the window resized; calls on NULL and on a widget that is not
 * the list. Compared after each step: the widget tree (the rows shown, the
 * popover), the level bars' values, the rows of the model in order with
 * the one selected, selected_name(), the handlers' calls, the text
 * path_copy() puts on the clipboard;
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "diskuse/disk_usage_list.h"
#include "core/path_copy.h"
#include "disk_usage_side.h"

GtkWidget* c_disk_usage_list_new(AppData* app, const DiskUsageListHandlers* handlers);
GtkWidget* c_disk_usage_list_view(GtkWidget* list);
void c_disk_usage_list_show_node(GtkWidget* list, DiskNode* node, const gchar* select);
void c_disk_usage_list_show_progress(GtkWidget* list, const gchar* root, const DiskScanSnapshot* snap);
void c_disk_usage_list_clear(GtkWidget* list);
gchar* c_disk_usage_list_selected_name(GtkWidget* list);
void c_disk_usage_list_select(GtkWidget* list, const gchar* name);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

/* path_copy() is Rust, the real one (never wrapped): the text it puts on
 * the clipboard is recorded (gdk_clipboard_set_text(), C, wrapped) */
void __real_gdk_clipboard_set_text(GdkClipboard* clipboard, const char* text);
void __wrap_gdk_clipboard_set_text(GdkClipboard* clipboard, const char* text);
void __wrap_gdk_clipboard_set_text(GdkClipboard* clipboard, const char* text) {
    g_string_append_printf(calls, "[copy %s]", text);
    __real_gdk_clipboard_set_text(clipboard, text);
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* list;
    DuTree* tree;
    DiskNode* shown;
    DiskScanSnapshot snap;
} World;

static void on_activate(gpointer data, DiskNode* folder, const gchar* path) {
    (void)data;
    gchar* p = folder != NULL ? disk_node_path(folder) : g_strdup("-");
    g_string_append_printf(calls, "[activate %s %s]", p, path);
    g_free(p);
}

static void on_up(gpointer data) {
    (void)data;
    g_string_append(calls, "[up]");
}

static void on_reveal(gpointer data, const gchar* path) {
    (void)data;
    g_string_append_printf(calls, "[reveal %s]", path);
}

static void on_exclude(gpointer data, const gchar* path) {
    (void)data;
    g_string_append_printf(calls, "[exclude %s]", path);
}

static void on_selected(gpointer data, const gchar* name) {
    (void)data;
    g_string_append_printf(calls, "[selected %s]", name != NULL ? name : "(null)");
}

static GtkWidget* view_of(World* w) {
    return gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(w->list));
}

/* The rows of the model in order: the cells' texts come from the widget
 * tree; here the order, the count and the one selected */
static gchar* state(gpointer data) {
    World* w = data;
    GtkWidget* view = view_of(w);
    GtkSelectionModel* model = gtk_column_view_get_model(GTK_COLUMN_VIEW(view));
    guint n = g_list_model_get_n_items(G_LIST_MODEL(model));
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%u rows, selected %u\n", n,
                           gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(model)));
    gchar* name = CALL(disk_usage_list_selected_name)(w->list);
    g_string_append_printf(s, "selected name %s\n", name != NULL ? name : "(null)");
    g_free(name);
    GtkSorter* sorter = gtk_column_view_get_sorter(GTK_COLUMN_VIEW(view));
    GtkColumnViewColumn* col = gtk_column_view_sorter_get_primary_sort_column(GTK_COLUMN_VIEW_SORTER(sorter));
    g_string_append_printf(s, "sorted by %s %d\n", col != NULL ? gtk_column_view_column_get_title(col) : "-",
                           gtk_column_view_sorter_get_primary_sort_order(GTK_COLUMN_VIEW_SORTER(sorter)));
    return g_string_free(s, FALSE);
}

static void record(World* w, const gchar* label, GString* s) {
    gchar* st = state(w);
    g_string_append(s, st);
    g_free(st);
    gchar* dump = widget_dump(w->list);
    g_string_append(s, dump);
    g_free(dump);
    gint n = widget_dump_count(w->list, GTK_TYPE_LEVEL_BAR);
    g_string_append(s, "bars");
    for (gint i = 0; i < n; i++) {
        GtkLevelBar* bar = GTK_LEVEL_BAR(widget_dump_nth(w->list, GTK_TYPE_LEVEL_BAR, i));
        gdouble v = 0;
        g_string_append_printf(s, " %.6f/%d%d%d", gtk_level_bar_get_value(bar),
                               gtk_level_bar_get_offset_value(bar, GTK_LEVEL_BAR_OFFSET_LOW, &v),
                               gtk_level_bar_get_offset_value(bar, GTK_LEVEL_BAR_OFFSET_HIGH, &v),
                               gtk_level_bar_get_offset_value(bar, GTK_LEVEL_BAR_OFFSET_FULL, &v));
    }
    g_string_append_c(s, '\n');
    g_string_append_printf(s, "calls %s\n", calls->str);
    g_string_truncate(calls, 0);
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

/* Widgets of the tree under w with a right-click gesture (the cells) */
static void cells_of(GtkWidget* w, GPtrArray* out) {
    if (!gtk_widget_get_mapped(w)) return;
    if (du_controller(w, GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_SECONDARY) != NULL &&
        GTK_IS_GESTURE_SINGLE(du_controller(w, GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_SECONDARY)) &&
        gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(du_controller(w, GTK_TYPE_GESTURE_CLICK,
                                                                        GDK_BUTTON_SECONDARY))) == GDK_BUTTON_SECONDARY) {
        g_ptr_array_add(out, w);
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (!GTK_IS_POPOVER(c)) cells_of(c, out);
    }
}

static GtkWidget* popover_of(GtkWidget* view) {
    for (GtkWidget* c = gtk_widget_get_first_child(view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) return c;
    }
    return NULL;
}

/* A key through the view's key controllers in order, as the capture phase
 * goes (the focus route's first, then the list's) */
static gboolean key(GtkWidget* view, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(view);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

static void snapshot(World* w) {
    DiskScanSnapshot* p = &w->snap;
    if (p->top == NULL || gtk_side_pick(3) == 0) {
        if (p->top != NULL) g_ptr_array_unref(p->top);
        p->top = g_ptr_array_new();
    }
    /* More folders, or the same */
    for (gint i = gtk_side_pick(3) == 0 ? 0 : gtk_side_pick(5); i > 0; i--) {
        g_ptr_array_add(p->top, g_ptr_array_index(w->tree->nodes, gtk_side_pick((gint)w->tree->nodes->len)));
    }
    if (gtk_side_pick(3) == 0) p->top_total = (guint)gtk_side_pick(3);
    if (gtk_side_pick(3) == 0) {
        p->root_files_count = gtk_side_pick(2) == 0 ? 0 : (guint64)gtk_side_pick(3000);
        p->root_files_size = du_amount();
    }
    if (gtk_side_pick(2) == 0) p->size = du_amount() * (guint64)gtk_side_pick(4);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    static const guint KEYS[] = {GDK_KEY_BackSpace, GDK_KEY_Up, GDK_KEY_KP_Up, GDK_KEY_Down, GDK_KEY_Left,
                                 GDK_KEY_Right, GDK_KEY_h, GDK_KEY_l, GDK_KEY_f, GDK_KEY_b, GDK_KEY_Return,
                                 GDK_KEY_space, GDK_KEY_j, GDK_KEY_Home, GDK_KEY_x};
    static const GdkModifierType MODS[] = {0, 0, 0, GDK_ALT_MASK, GDK_CONTROL_MASK, GDK_SHIFT_MASK,
                                           GDK_ALT_MASK | GDK_SHIFT_MASK};
    for (guint round = 0; round < rounds; round++) {
        World* w = g_new0(World, 1);
        w->tree = du_tree_new();
        w->app = g_malloc0(sizeof(AppData));
        w->app->default_editor_mode = gtk_side_pick(4) - 1;
        DiskUsageListHandlers h = {on_activate, on_up, on_reveal, on_exclude, on_selected, w};
        switch (gtk_side_pick(7)) {
        case 0: h.activate = NULL; break;
        case 1: h.up = NULL; h.reveal = NULL; break;
        case 2: h.exclude = NULL; break;
        case 3: h.selected = NULL; break;
        default: break;
        }
        w->list = CALL(disk_usage_list_new)(w->app, gtk_side_pick(8) == 0 ? NULL : &h);
        w->win = gtk_window_new();
        w->app->window = GTK_WINDOW(w->win);
        gtk_window_set_default_size(GTK_WINDOW(w->win), 300 + gtk_side_pick(800), 150 + gtk_side_pick(600));
        gtk_window_set_child(GTK_WINDOW(w->win), w->list);
        gtk_window_present(GTK_WINDOW(w->win));
        if (gtk_side_pick(4) != 0) {
            w->shown = du_pick_node(w->tree, FALSE);
            CALL(disk_usage_list_show_node)(w->list, w->shown, du_pick_name(w->shown));
        }
        gtk_side_set_state(state, w);
        gtk_side_wait(w->win, 100);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(w, label, s);
        g_free(label);
        gint steps = 5 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(15);
            g_string_append_printf(s, "step %d: ", what);
            GtkWidget* view = view_of(w);
            switch (what) {
            case 0:
            case 1: {
                w->shown = du_pick_node(w->tree, TRUE);
                const gchar* name = du_pick_name(w->shown);
                g_string_append_printf(s, "show %s select %s", w->shown != NULL ? w->shown->name : "NULL",
                                       name != NULL ? name : "NULL");
                CALL(disk_usage_list_show_node)(w->list, w->shown, name);
                break;
            }
            case 2: {
                snapshot(w);
                gboolean none = gtk_side_pick(10) == 0;
                g_string_append_printf(s, "progress %u top %u files %" G_GUINT64_FORMAT " %s", w->snap.top->len,
                                       w->snap.top_total, w->snap.root_files_count, none ? "no top" : "");
                if (none) {
                    DiskScanSnapshot empty = w->snap;
                    empty.top = NULL;
                    CALL(disk_usage_list_show_progress)(w->list, w->tree->root->name, &empty);
                    CALL(disk_usage_list_show_progress)(w->list, w->tree->root->name, NULL);
                } else {
                    CALL(disk_usage_list_show_progress)(w->list, w->tree->root->name, &w->snap);
                }
                break;
            }
            case 3:
                g_string_append(s, "clear");
                CALL(disk_usage_list_clear)(w->list);
                break;
            case 4: {
                /* A row of the folder shown, or of the progress shown */
                const gchar* name = du_pick_name(w->shown);
                if (w->snap.top != NULL && w->snap.top->len > 0 && gtk_side_pick(2) == 0) {
                    DiskNode* top = g_ptr_array_index(w->snap.top, gtk_side_pick((gint)w->snap.top->len));
                    name = top->name;
                }
                g_string_append_printf(s, "select %s", name != NULL ? name : "NULL");
                CALL(disk_usage_list_select)(w->list, name);
                break;
            }
            case 5:
            case 13: {
                GtkSelectionModel* model = gtk_column_view_get_model(GTK_COLUMN_VIEW(view));
                guint n = g_list_model_get_n_items(G_LIST_MODEL(model));
                if (what == 13 || gtk_side_pick(3) == 0) {
                    /* Every row (the other files' among them) */
                    g_string_append_printf(s, "activate all %u", n);
                    for (guint i = 0; i < n; i++) g_signal_emit_by_name(view, "activate", i);
                    break;
                }
                guint pos = (guint)gtk_side_pick((gint)n + 1);
                g_string_append_printf(s, "activate %u", pos);
                g_signal_emit_by_name(view, "activate", pos);
                break;
            }
            case 6:
            case 7: {
                guint k = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType m = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                if (gtk_side_pick(5) == 0) w->app->default_editor_mode = gtk_side_pick(4) - 1;
                GtkSelectionModel* model = gtk_column_view_get_model(GTK_COLUMN_VIEW(view));
                guint n = g_list_model_get_n_items(G_LIST_MODEL(model));
                if (n > 0 && gtk_side_pick(2) == 0) { /* on a row of any kind, forward mostly */
                    guint pos = (guint)gtk_side_pick((gint)n);
                    g_string_append_printf(s, "on row %u, ", pos);
                    gtk_selection_model_select_item(model, pos, TRUE);
                    static const guint FORWARD[] = {GDK_KEY_Right, GDK_KEY_l, GDK_KEY_f};
                    if (gtk_side_pick(3) != 0) {
                        k = FORWARD[gtk_side_pick(G_N_ELEMENTS(FORWARD))];
                        m = gtk_side_pick(3) == 0 ? GDK_CONTROL_MASK : 0;
                    }
                }
                gboolean handled = key(view, k, m);
                g_string_append_printf(s, "key %s %d mode %d: %d", gdk_keyval_name(k), m,
                                       w->app->default_editor_mode, handled);
                break;
            }
            case 8: {
                GListModel* cols = gtk_column_view_get_columns(GTK_COLUMN_VIEW(view));
                guint k = (guint)gtk_side_pick((gint)g_list_model_get_n_items(cols));
                GtkColumnViewColumn* c = g_list_model_get_item(cols, k);
                GtkSortType dir = gtk_side_pick(2) ? GTK_SORT_ASCENDING : GTK_SORT_DESCENDING;
                g_string_append_printf(s, "sort %u %d", k, dir);
                gtk_column_view_sort_by_column(GTK_COLUMN_VIEW(view), gtk_side_pick(10) == 0 ? NULL : c, dir);
                g_object_unref(c);
                break;
            }
            case 9:
            case 10: {
                GPtrArray* cells = g_ptr_array_new();
                cells_of(view, cells);
                if (cells->len == 0) {
                    g_string_append(s, "no cell");
                    g_ptr_array_unref(cells);
                    break;
                }
                gint k = gtk_side_pick((gint)cells->len);
                g_string_append_printf(s, "menu on cell %d of %u", k, cells->len);
                du_press(g_ptr_array_index(cells, k), GDK_BUTTON_SECONDARY, 1, gtk_side_pick(30), gtk_side_pick(10));
                g_ptr_array_unref(cells);
                gtk_side_settle(w->win);
                GtkWidget* pop = popover_of(view);
                if (pop == NULL) break;
                gtk_side_watch_popover(pop);
                gchar* d = widget_dump(pop);
                g_string_append_printf(s, "\nmenu:\n%s", d);
                g_free(d);
                gint nb = widget_dump_count(pop, GTK_TYPE_BUTTON);
                if (gtk_side_pick(5) == 0 || nb == 0) {
                    g_string_append(s, "closed");
                    gtk_popover_popdown(GTK_POPOVER(pop));
                } else {
                    gint b = gtk_side_pick(nb);
                    g_string_append_printf(s, "item %d", b);
                    g_signal_emit_by_name(widget_dump_nth(pop, GTK_TYPE_BUTTON, b), "clicked");
                }
                break;
            }
            case 11: {
                gint ww = 200 + gtk_side_pick(900), hh = 100 + gtk_side_pick(700);
                g_string_append_printf(s, "resize %dx%d", ww, hh);
                gtk_window_set_default_size(GTK_WINDOW(w->win), ww, hh);
                gtk_side_wait(w->win, 80);
                break;
            }
            case 12: {
                g_string_append(s, "on NULL and a label");
                GtkWidget* other = gtk_label_new("x");
                g_object_ref_sink(other);
                GtkWidget* ws[] = {NULL, other};
                for (gint k = 0; k < 2; k++) {
                    CALL(disk_usage_list_show_node)(ws[k], w->tree->root, "x");
                    CALL(disk_usage_list_show_progress)(ws[k], "/", &w->snap);
                    CALL(disk_usage_list_clear)(ws[k]);
                    CALL(disk_usage_list_select)(ws[k], "x");
                    gchar* n = CALL(disk_usage_list_selected_name)(ws[k]);
                    g_string_append_printf(s, " %s %d", n != NULL ? n : "NULL",
                                           CALL(disk_usage_list_view)(ws[k]) != NULL);
                    g_free(n);
                }
                g_object_unref(other);
                g_string_append_printf(s, " view %d", CALL(disk_usage_list_view)(w->list) == view);
                break;
            }
            default:
                g_string_append(s, "nothing");
                break;
            }
            gtk_side_settle(w->win);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(w, label, s);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w->win));
        gtk_side_wait(NULL, 30);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "disk_usage_list", run);
}

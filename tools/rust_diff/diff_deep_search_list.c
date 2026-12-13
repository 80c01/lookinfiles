/* Differential test of deep_search_list (tools/rust_difftest.sh
 * src/search/deep_search_list.c), on the frame of gtk_side.h, linked with
 * -Wl,--wrap=gdk_clipboard_set_text (the text path_copy() copies recorded).
 *
 * Each round: a window holding the list (handlers set, some of them, or
 * none). Random steps: reset (a root, "/r", "/r/", "", NULL; with or
 * without the content columns), hits added (paths below the root, at its
 * top, outside it, with a trailing slash, no slash, accents; files and
 * folders, sizes, times of last change, matches with "more", first lines
 * with indentation, lines and columns; sizes and times from small sets half
 * the time; NULL), a range set (sizes and days, ending on those half the time,
 * either end open; NULL), a column sorted (each, either way, or none), a
 * row selected, Ctrl+Enter on a row, keys on the view (Ctrl+Enter, Space, Enter, with other
 * modifiers), a row activated, a right click on a cell then a menu item
 * clicked (Show in Explorer, Open in Editor, Copy Path) or the menu closed,
 * deep_search_list_preview_selected(), calls with NULL. Compared after each
 * step: the handlers' calls (path, line, column, asked), the text copied,
 * count, shown, the view returned, the rows in the view's order with their
 * cell texts and tooltips (the column view's tree), the row selected, the
 * menu's tree when open; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "search/deep_search_list.h"
#include "core/path_copy.h"
#include "gtk_side.h"

GtkWidget* c_deep_search_list_new(AppData* app, const DeepSearchListHandlers* handlers);
GtkWidget* c_deep_search_list_view(GtkWidget* list);
void c_deep_search_list_preview_selected(GtkWidget* list);
void c_deep_search_list_reset(GtkWidget* list, const gchar* root, gboolean content);
void c_deep_search_list_add(GtkWidget* list, GPtrArray* hits);
guint c_deep_search_list_count(GtkWidget* list);
void c_deep_search_list_set_range(GtkWidget* list, const DeepSearchRange* range);
guint c_deep_search_list_shown(GtkWidget* list);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;

/* path_copy() is Rust, the real one (never wrapped): the text it puts on
 * the clipboard is recorded (gdk_clipboard_set_text(), C, wrapped) */
void __real_gdk_clipboard_set_text(GdkClipboard* clipboard, const char* text);
void __wrap_gdk_clipboard_set_text(GdkClipboard* clipboard, const char* text);
void __wrap_gdk_clipboard_set_text(GdkClipboard* clipboard, const char* text) {
    g_string_append_printf(events, "[copy %s]", text);
    __real_gdk_clipboard_set_text(clipboard, text);
}

static void on_reveal(gpointer data, const gchar* path) {
    (void)data;
    g_string_append_printf(events, "[reveal %s]", path);
}
static void on_open(gpointer data, const gchar* path, gint line, gint column) {
    (void)data;
    g_string_append_printf(events, "[open %s %d %d]", path, line, column);
}
static void on_preview(gpointer data, const gchar* path, gint line, gboolean asked) {
    (void)data;
    g_string_append_printf(events, "[preview %s %d %d]", path, line, asked);
}

typedef struct {
    GtkWidget* win;
    GtkWidget* list;
    GtkWidget* view;
    AppData* app;
} World;

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (root == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* open_popover(World* w) {
    for (GtkWidget* c = gtk_widget_get_first_child(w->view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkSelectionModel* m = gtk_column_view_get_model(GTK_COLUMN_VIEW(w->view));
    g_string_append_printf(s, "events %s\ncount %u shown %u view %d selected %u items %u\n", events->str,
                           CALL(deep_search_list_count)(w->list), CALL(deep_search_list_shown)(w->list),
                           CALL(deep_search_list_view)(w->list) == w->view,
                           gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(m)),
                           g_list_model_get_n_items(G_LIST_MODEL(m)));
    gchar* dump = widget_dump(w->view);
    g_string_append(s, dump);
    g_free(dump);
    GtkWidget* pop = open_popover(w);
    if (pop != NULL) {
        gchar* pd = widget_dump(pop);
        g_string_append_printf(s, "menu %d\n%s", gtk_widget_get_visible(pop), pd);
        g_free(pd);
    }
    return g_string_free(s, FALSE);
}

static const gchar* const ROOTS[] = {"/r", "/r/", "", "/r/sub", NULL};
static const gchar* const PATHS[] = {"/r/a.txt",         "/r/sub/b.c",   "/r/sub/deep/c.md", "/r",      "/other/x",
                                     "/r/sub/",          "rel",          "/r/été/ç.txt",     "/r//d/e", "/rx/y",
                                     "/r/sub/deep/A.txt", "/r/z z/Q.png", "/"};
static const gchar* const LINES[] = {"int main(void) {", "    indented", "\tTab", "", "    ", "x", NULL, NULL};

/* Sizes and times of the hits, from small sets half the time: a range
 * may end on them exactly */
static const guint64 SIZES[] = {0, 10, 1000, 2000, 4099, 8198, 40990};
static gint64 times[16];

static gint64 random_time(void) {
    gint k = gtk_side_pick(16);
    if (times[k] == 0) times[k] = 1600000000 + (gint64)gtk_side_pick(200) * 86400 + gtk_side_pick(86400);
    return gtk_side_pick(2) == 0 ? times[k] : 1600000000 + (gint64)gtk_side_pick(200) * 86400 + gtk_side_pick(86400);
}

/* The local day (YYYYMMDD) of one of the times */
static gint random_day(void) {
    gint64 t = times[gtk_side_pick(16)];
    if (t == 0) return 20201001 + gtk_side_pick(200);
    GDateTime* dt = g_date_time_new_from_unix_local(t);
    gint day = g_date_time_get_year(dt) * 10000 + g_date_time_get_month(dt) * 100 + g_date_time_get_day_of_month(dt);
    g_date_time_unref(dt);
    return day;
}

static DeepHit* random_hit(void) {
    DeepHit* h = g_new0(DeepHit, 1);
    h->path = g_strdup(GTK_SIDE_SOME(PATHS));
    h->is_dir = gtk_side_pick(5) == 0;
    gint k = gtk_side_pick(4);
    h->size = gtk_side_pick(2) == 0 ? SIZES[gtk_side_pick(G_N_ELEMENTS(SIZES))]
              : k == 0                ? 0
              : k == 1                ? (guint64)gtk_side_pick(2000)
                                      : (guint64)gtk_side_pick(1000000) * 4099;
    h->mtime = gtk_side_pick(8) == 0 ? 0 : random_time();
    h->matches = gtk_side_pick(3) == 0 ? 0 : (guint)gtk_side_pick(1500);
    h->more = gtk_side_pick(4) == 0;
    const gchar* t = GTK_SIDE_SOME(LINES);
    h->text = g_strdup(t);
    h->line = gtk_side_pick(500);
    h->column = gtk_side_pick(40);
    h->length = gtk_side_pick(10);
    return h;
}

static GtkEventController* controller_of(GtkWidget* w, GType type, gint phase) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type) && (phase < 0 || (gint)gtk_event_controller_get_propagation_phase(c) == phase)) {
            found = c;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* A key to the capture-phase key controllers of w, in order, until one
 * handles it (the view has several: focus_route's, the list's) */
static gboolean key(GtkWidget* w, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(w);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

/* The cells of the view (the children with a right-click gesture) */
static void cells(GtkWidget* w, GPtrArray* out) {
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) continue;
        if (g_object_get_data(G_OBJECT(c), "lookin-deep-search-item") != NULL) g_ptr_array_add(out, c);
        else cells(c, out);
    }
}

static const guint KEYS[] = {GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_space, GDK_KEY_KP_Space, GDK_KEY_a};
static const GdkModifierType MODS[] = {0, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK,
                                       GDK_CONTROL_MASK | GDK_SHIFT_MASK, 0, GDK_CONTROL_MASK};

static void run(guint rounds) {
    events = g_string_new(NULL);
    GtkSettings* gs = gtk_settings_get_default();
    g_object_set(gs, "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.app = g_new0(AppData, 1);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1000, 500);
        w.app->window = GTK_WINDOW(w.win);
        gint hk = gtk_side_pick(4);
        DeepSearchListHandlers handlers = {hk != 1 ? on_reveal : NULL, hk != 2 ? on_open : NULL,
                                           hk != 3 ? on_preview : NULL, NULL};
        w.list = CALL(deep_search_list_new)(w.app, gtk_side_pick(6) == 0 ? NULL : &handlers);
        w.view = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(w.list));
        if (GTK_IS_VIEWPORT(w.view)) w.view = gtk_viewport_get_child(GTK_VIEWPORT(w.view));
        gtk_window_set_child(GTK_WINDOW(w.win), w.list);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        g_string_truncate(events, 0);
        gint steps = 6 + gtk_side_pick(18);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            gint what = gtk_side_pick(15);
            GtkSelectionModel* m = gtk_column_view_get_model(GTK_COLUMN_VIEW(w.view));
            guint n = g_list_model_get_n_items(G_LIST_MODEL(m));
            switch (what) {
            case 0: {
                const gchar* root = GTK_SIDE_SOME(ROOTS);
                gboolean content = gtk_side_pick(2);
                g_string_append_printf(s, "reset %s %d", root ? root : "NULL", content);
                CALL(deep_search_list_reset)(w.list, root, content);
                CALL(deep_search_list_reset)(NULL, root, content);
                break;
            }
            case 1:
            case 2:
            case 3: {
                gint k = gtk_side_pick(12);
                GPtrArray* hits = g_ptr_array_new_with_free_func(deep_hit_free);
                for (gint j = 0; j < k; j++) g_ptr_array_add(hits, random_hit());
                g_string_append_printf(s, "add %d", k);
                CALL(deep_search_list_add)(w.list, hits);
                CALL(deep_search_list_add)(NULL, NULL);
                GPtrArray* lost = g_ptr_array_new_with_free_func(deep_hit_free);
                g_ptr_array_add(lost, random_hit());
                CALL(deep_search_list_add)(NULL, lost); /* freed */
                break;
            }
            case 4: {
                if (gtk_side_pick(3) == 0) {
                    g_string_append(s, "range NULL");
                    CALL(deep_search_list_set_range)(w.list, NULL);
                } else {
                    DeepSearchRange r = {gtk_side_pick(3) == 0   ? -1
                                         : gtk_side_pick(2) == 0 ? (gint64)SIZES[gtk_side_pick(G_N_ELEMENTS(SIZES))]
                                                                 : gtk_side_pick(3000),
                                         gtk_side_pick(3) == 0   ? -1
                                         : gtk_side_pick(2) == 0 ? (gint64)SIZES[gtk_side_pick(G_N_ELEMENTS(SIZES))]
                                                                 : gtk_side_pick(4000000000),
                                         gtk_side_pick(3) == 0   ? 0
                                         : gtk_side_pick(2) == 0 ? random_day()
                                                                 : 20200913 + gtk_side_pick(200),
                                         gtk_side_pick(3) == 0   ? 0
                                         : gtk_side_pick(2) == 0 ? random_day()
                                                                 : 20201001 + gtk_side_pick(200)};
                    g_string_append_printf(s, "range %" G_GINT64_FORMAT " %" G_GINT64_FORMAT " %d %d", r.min_size,
                                           r.max_size, r.first_day, r.last_day);
                    CALL(deep_search_list_set_range)(w.list, &r);
                }
                CALL(deep_search_list_set_range)(NULL, NULL);
                break;
            }
            case 5: {
                GListModel* cols = gtk_column_view_get_columns(GTK_COLUMN_VIEW(w.view));
                gint c = gtk_side_pick(7);
                gint dir = gtk_side_pick(2);
                g_string_append_printf(s, "sort %d %d", c, dir);
                GtkColumnViewColumn* col = c < 6 ? g_list_model_get_item(cols, (guint)c) : NULL;
                gtk_column_view_sort_by_column(GTK_COLUMN_VIEW(w.view), col, dir);
                if (col != NULL) g_object_unref(col);
                break;
            }
            case 6: {
                guint at = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                g_string_append_printf(s, "select %u of %u", at, n);
                if (n > 0) gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(m), at);
                break;
            }
            case 7:
            case 8: {
                guint k = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                gboolean handled = key(w.view, k, mods);
                g_string_append_printf(s, "key %s %u: %d", gdk_keyval_name(k), mods, handled);
                break;
            }
            case 9: {
                guint at = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                g_string_append_printf(s, "activate %u of %u", at, n);
                if (n > 0) g_signal_emit_by_name(w.view, "activate", at);
                break;
            }
            case 10: { /* a right click, then the menu */
                GPtrArray* cs = g_ptr_array_new();
                cells(w.view, cs);
                g_string_append_printf(s, "right click (%u cells)", cs->len);
                if (cs->len > 0) {
                    GtkWidget* cell = cs->pdata[gtk_side_pick((gint)cs->len)];
                    GtkEventController* g = controller_of(cell, GTK_TYPE_GESTURE_CLICK, -1);
                    if (g != NULL) g_signal_emit_by_name(g, "pressed", 1, 3.0, 4.0);
                    gtk_side_settle(w.win);
                    GtkWidget* pop = open_popover(&w);
                    gint item = gtk_side_pick(4);
                    g_string_append_printf(s, " menu %d item %d", pop != NULL, item);
                    if (pop != NULL) {
                        GtkWidget* box = gtk_popover_get_child(GTK_POPOVER(pop));
                        GtkWidget* b = gtk_widget_get_first_child(box);
                        for (gint j = 0; j < item && b != NULL; j++) b = gtk_widget_get_next_sibling(b);
                        if (b != NULL) g_signal_emit_by_name(b, "clicked");
                        else gtk_popover_popdown(GTK_POPOVER(pop));
                    }
                }
                g_ptr_array_free(cs, TRUE);
                break;
            }
            case 11:
                g_string_append(s, "preview selected");
                CALL(deep_search_list_preview_selected)(w.list);
                CALL(deep_search_list_preview_selected)(NULL);
                break;
            case 14: { /* Ctrl+Enter on a row */
                guint at = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                if (n > 0) gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(m), at);
                gtk_side_settle(w.win);
                g_string_append_printf(s, "Ctrl+Enter on %u of %u: %d", at, n, key(w.view, GDK_KEY_Return, GDK_CONTROL_MASK));
                break;
            }
            case 12:
                g_string_append_printf(s, "nulls %u %u %d", CALL(deep_search_list_count)(NULL),
                                       CALL(deep_search_list_shown)(NULL), CALL(deep_search_list_view)(NULL) == NULL);
                break;
            default:
                g_string_append(s, "wait");
                gtk_side_wait(w.win, 40);
                break;
            }
            gtk_side_settle(w.win);
            gtk_side_wait(w.win, 0);
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        GtkWidget* pop = open_popover(&w);
        if (pop != NULL) gtk_popover_popdown(GTK_POPOVER(pop));
        gtk_side_wait(w.win, 30);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
        g_free(w.app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "deep_search_list", run);
}

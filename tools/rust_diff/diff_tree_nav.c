/* Differential test of tree_nav (tools/rust_difftest.sh
 * src/explorer/tree_nav.c), on the frame of gtk_side.h. The tree
 * (explorer_tree) and its rows are Rust on both sides. Bookmarks are put
 * anywhere at the top level (often first), some with a path no other row has.
 *
 * Each round: an AppData whose tree sits in a scrolled window of a random
 * height, random rows (dirs, files, bookmarks whose path is another row's;
 * three levels; names repeated across levels), the selection handler
 * connected as main.c does (or not). In some rounds, expanding a folder
 * rebuilds its children (as the bookmarks and notes views do: the rows
 * found before are dropped). Random steps: select_row (a row, a hidden or
 * removed one, NULL), first / last / next / previous row, page down / up,
 * center / top / bottom, select_by_name and select_by_path (names and
 * paths of rows, of bookmarks, unknown, NULL), reveal_row and
 * reveal_row_quietly, the handler blocked and unblocked,
 * explorer_set_view (NULL app too), a folder collapsed. Compared after
 * each step: the return values, the selected row (tree_nav_selected), the
 * handler's calls, the rows toggled, the visible rows, the adjustment,
 * sidebar_view; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "explorer/tree_nav.h"
#include "explorer/explorer_tree.h"
#include "gtk_side.h"

ExplorerRow* c_tree_nav_selected(AppData* app);
void c_select_row(AppData* app, ExplorerRow* row);
gboolean c_reveal_row(AppData* app, ExplorerRow* row);
gboolean c_reveal_row_quietly(AppData* app, ExplorerRow* row);
void c_select_first_row(AppData* app);
void c_select_last_row(AppData* app);
void c_select_next_row(AppData* app);
void c_select_prev_row(AppData* app);
void c_page_down_rows(AppData* app);
void c_page_up_rows(AppData* app);
void c_center_selected_row(AppData* app);
void c_top_selected_row(AppData* app);
void c_bottom_selected_row(AppData* app);
gboolean c_select_by_name(AppData* app, const gchar* name);
gboolean c_select_by_path(AppData* app, const gchar* full_path);
gboolean c_explorer_set_view(AppData* app, gint view);
void c_tree_nav_block_selection_handler(AppData* app);
void c_tree_nav_unblock_selection_handler(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static guint serial;
static gboolean rebuild_on_expand;

typedef struct {
    GtkWidget* win;
    AppData* app;
    ExplorerRow* stale;
} World;

static const gchar* name_of(ExplorerRow* row) {
    return row == NULL ? "(null)" : row->name;
}

static void on_selection(ExplorerTree* tree, gpointer data) {
    (void)data;
    g_string_append_printf(events, "[handler %s]", name_of(explorer_tree_get_selected(tree)));
}

static const gchar* const NAMES[] = {"a", "b", "c", "src", "x.c"};

static ExplorerRow* add_row(ExplorerRow* parent, gboolean container, const gchar* path_of) {
    gchar* name = g_strdup_printf("%s", GTK_SIDE_SOME(NAMES));
    gchar* path = path_of != NULL ? g_strdup(path_of) : g_strdup_printf("/p/%u", serial);
    gchar* label = g_strdup_printf("%s %u", name, serial++);
    const gchar* type = path_of != NULL ? "bookmark" : container ? "dir" : "file";
    ExplorerRow* row = container ? explorer_row_append_container(parent, type, name, label, path)
                                 : explorer_row_append(parent, type, name, label, path);
    g_free(name);
    g_free(path);
    g_free(label);
    return row;
}

static void fill(ExplorerRow* parent, gint depth) {
    gint n = 1 + gtk_side_pick(depth == 0 ? 7 : 4);
    for (gint i = 0; i < n; i++) {
        gboolean container = depth < 2 && gtk_side_pick(2) == 0;
        ExplorerRow* row = add_row(parent, container, NULL);
        if (container) fill(row, depth + 1);
    }
}

static void all_rows(ExplorerRow* row, GPtrArray* out) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        g_ptr_array_add(out, c);
        all_rows(c, out);
    }
}

/* Bookmarks at the top level (anywhere: often before the rows) pointing
 * to rows' paths, or to a path only the bookmark has */
static void add_bookmarks(ExplorerRow* root) {
    GPtrArray* rows = g_ptr_array_new();
    all_rows(root, rows);
    gint n = gtk_side_pick(4);
    for (gint i = 0; i < n && rows->len > 0; i++) {
        ExplorerRow* r = g_ptr_array_index(rows, gtk_side_pick((gint)rows->len));
        gchar* path = gtk_side_pick(3) == 0 ? g_strdup_printf("/q/%d", gtk_side_pick(3)) : g_strdup(r->path);
        gchar* label = g_strdup_printf("mark %u", serial++);
        guint at = gtk_side_pick(2) == 0 ? 0 : (guint)gtk_side_pick((gint)explorer_row_n_children(root) + 1);
        explorer_row_insert(root, at, FALSE, "bookmark", GTK_SIDE_SOME(NAMES), label, path);
        g_free(label);
        g_free(path);
    }
    g_ptr_array_free(rows, TRUE);
}

/* As the bookmarks view: a folder expanded gets new children (same names
 * and paths: the rows found before it are gone) */
static void on_toggled(ExplorerTree* tree, ExplorerRow* row, gboolean expanded, gpointer data) {
    (void)tree;
    (void)data;
    g_string_append_printf(events, "[toggled %s %d]", row->label, expanded);
    if (!expanded || !rebuild_on_expand) return;
    GPtrArray* kids = g_ptr_array_new_with_free_func(g_object_unref);
    for (guint i = 0; i < explorer_row_n_children(row); i++) g_ptr_array_add(kids, g_object_ref(explorer_row_child(row, i)));
    explorer_row_remove_children(row);
    for (guint i = 0; i < kids->len; i++) {
        ExplorerRow* k = g_ptr_array_index(kids, i);
        ExplorerRow* copy = k->children != NULL ? explorer_row_append_container(row, k->type, k->name, k->label, k->path)
                                                : explorer_row_append(row, k->type, k->name, k->label, k->path);
        /* grandchildren kept as they were (copied too) */
        for (guint j = 0; j < explorer_row_n_children(k); j++) {
            ExplorerRow* g = explorer_row_child(k, j);
            explorer_row_append(copy, g->type, g->name, g->label, g->path);
        }
    }
    g_ptr_array_free(kids, TRUE);
}

static ExplorerRow* some_row(World* w) {
    gint k = gtk_side_pick(20);
    if (k == 0) return NULL;
    if (k == 1 && w->stale != NULL) return w->stale;
    GPtrArray* rows = g_ptr_array_new();
    all_rows(explorer_tree_get_root(w->app->tree), rows);
    ExplorerRow* row = rows->len > 0 ? g_ptr_array_index(rows, gtk_side_pick((gint)rows->len)) : NULL;
    g_ptr_array_free(rows, TRUE);
    return row;
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    ExplorerTree* tree = w->app->tree;
    ExplorerRow* sel = CALL(tree_nav_selected)(w->app);
    g_string_append_printf(s, "events %s\nselected %s view %d\nvisible", events->str, sel != NULL ? sel->label : "(null)",
                           w->app->sidebar_view);
    guint n = explorer_tree_n_visible(tree);
    for (guint i = 0; i < n; i++) g_string_append_printf(s, " %s", explorer_tree_visible_row(tree, i)->label);
    GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(explorer_tree_get_widget(tree)));
    g_string_append_printf(s, "\nadj %.1f %.1f %.1f\n", gtk_adjustment_get_value(vadj), gtk_adjustment_get_upper(vadj),
                           gtk_adjustment_get_page_size(vadj));
    return g_string_free(s, FALSE);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        serial = 0;
        rebuild_on_expand = gtk_side_pick(3) == 0;
        w.app = g_new0(AppData, 1);
        w.app->tree = explorer_tree_new();
        ExplorerRow* root = explorer_tree_get_root(w.app->tree);
        fill(root, 0);
        add_bookmarks(root);
        if (gtk_side_pick(4) != 0) {
            w.app->selection_changed_id = g_signal_connect(w.app->tree, "selection-changed", G_CALLBACK(on_selection), NULL);
        }
        g_signal_connect(w.app->tree, "row-toggled", G_CALLBACK(on_toggled), NULL);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 300, 60 + gtk_side_pick(300));
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(w.app->tree));
        gtk_window_set_child(GTK_WINDOW(w.win), scroll);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_wait(w.win, 100);
        gchar* st = state_of(&w);
        gchar* label = g_strdup_printf("round %u build (rebuild %d)", round, rebuild_on_expand);
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        g_string_truncate(events, 0);
        gint steps = 5 + gtk_side_pick(25);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(22);
            GString* r = g_string_new(NULL);
            ExplorerRow* row = some_row(&w);
            g_string_append_printf(r, "step %d: row %s ", what, row != NULL ? row->label : "(null)");
            switch (what) {
            case 0:
            case 1:
                CALL(select_row)(w.app, row);
                g_string_append(r, "select");
                break;
            case 2: CALL(select_first_row)(w.app); g_string_append(r, "first"); break;
            case 3: CALL(select_last_row)(w.app); g_string_append(r, "last"); break;
            case 4: CALL(select_next_row)(w.app); g_string_append(r, "next"); break;
            case 5: CALL(select_prev_row)(w.app); g_string_append(r, "prev"); break;
            case 6: CALL(page_down_rows)(w.app); g_string_append(r, "page down"); break;
            case 7: CALL(page_up_rows)(w.app); g_string_append(r, "page up"); break;
            case 8: CALL(center_selected_row)(w.app); g_string_append(r, "center"); break;
            case 9: CALL(top_selected_row)(w.app); g_string_append(r, "top"); break;
            case 10: CALL(bottom_selected_row)(w.app); g_string_append(r, "bottom"); break;
            case 11: {
                const gchar* name = gtk_side_pick(6) == 0 ? (gtk_side_pick(2) ? "zz" : NULL) : GTK_SIDE_SOME(NAMES);
                g_string_append_printf(r, "by name %s: %d", name != NULL ? name : "(null)", CALL(select_by_name)(w.app, name));
                break;
            }
            case 12:
            case 13: {
                const gchar* path = row != NULL && gtk_side_pick(6) != 0 ? row->path
                                    : gtk_side_pick(3) == 0 ? "/q/1" : gtk_side_pick(2) ? "/p/none" : NULL;
                gchar* p = g_strdup(path);
                g_string_append_printf(r, "by path %s: %d", p != NULL ? p : "(null)", CALL(select_by_path)(w.app, p));
                g_free(p);
                break;
            }
            case 14:
            case 15:
                g_string_append_printf(r, "reveal %d", CALL(reveal_row)(w.app, row));
                break;
            case 16:
                g_string_append_printf(r, "reveal quietly %d", CALL(reveal_row_quietly)(w.app, row));
                break;
            case 17:
                CALL(tree_nav_block_selection_handler)(w.app);
                explorer_tree_select(w.app->tree, row);
                CALL(tree_nav_unblock_selection_handler)(w.app);
                g_string_append(r, "blocked select");
                break;
            case 18: {
                gint v = gtk_side_pick(4);
                gboolean none = gtk_side_pick(8) == 0;
                g_string_append_printf(r, "view %d none %d: %d", v, none, CALL(explorer_set_view)(none ? NULL : w.app, v));
                break;
            }
            case 19:
                if (row != NULL && row != w.stale && row->parent != NULL) {
                    g_clear_object(&w.stale);
                    w.stale = g_object_ref(row);
                    explorer_row_remove(row);
                    g_string_append(r, "removed");
                }
                break;
            case 20:
                explorer_tree_collapse_all(w.app->tree);
                g_string_append(r, "collapse all");
                break;
            default:
                if (row != NULL && row->children != NULL && row != w.stale) {
                    explorer_tree_set_expanded(w.app->tree, row, FALSE);
                    g_string_append(r, "collapse");
                }
                break;
            }
            gtk_side_settle(w.win);
            g_string_append_c(r, '\n');
            st = state_of(&w);
            g_string_append(r, st);
            g_free(st);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, r->str);
            g_free(label);
            g_string_free(r, TRUE);
            g_string_truncate(events, 0);
        }
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        g_clear_object(&w.stale);
        g_object_unref(w.app->tree);
        g_free(w.app);
        g_string_truncate(events, 0);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "tree_nav", run);
}

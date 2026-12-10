/* Differential test of explorer_tree (tools/rust_difftest.sh
 * src/explorer/explorer_tree.c, EXTRA_CFLAGS=-Dexplorer_tree_get_type=c_explorer_tree_get_type:
 * the type of G_DECLARE_FINAL_TYPE), on the frame of gtk_side.h. The rows
 * are ExplorerRow (Rust) on both sides.
 *
 * Each round: a tree in a scrolled window of a random height, random rows
 * (types among dir, file, bookmark, remote, disk, container, note...;
 * containers or leaves, three levels; labels with markup characters,
 * badges: git status markup, counts, targets; file icons or glyphs).
 * Random steps: a row selected (visible, hidden, removed, NULL, the
 * selected one again), unselect,
 * expanded / collapsed / toggled through the API, expanded or collapsed as
 * a click on the expander does (the GtkTreeListRow), expand_to, collapse
 * all, cleared and refilled, rows added or removed, a row's label / badge /
 * icon changed, the state swapped (new, or a saved one back) or freed,
 * scroll_to at an align, a row activated (the view's "activate"), row_at
 * at random points and at the edges of row widgets, the list scrolled,
 * the folder above the selected row collapsed, calls with NULL. Compared after each step: the
 * signals received (selection-changed, row-toggled with the row and
 * expanded, row-activated), the return values, the visible rows (name,
 * position, expanded), the selected row, page_rows, the adjustment, the
 * list view's widget tree (labels, classes, visibility); every message
 * logged (the old C's c_ names made plain).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "explorer/explorer_tree.h"
#include "gtk_side.h"

GType c_explorer_tree_get_type(void);
ExplorerTree* c_explorer_tree_new(void);
GtkWidget* c_explorer_tree_get_widget(ExplorerTree* tree);
ExplorerTreeState* c_explorer_tree_swap_state(ExplorerTree* tree, ExplorerTreeState* state);
void c_explorer_tree_state_free(ExplorerTreeState* state);
ExplorerRow* c_explorer_tree_get_root(ExplorerTree* tree);
void c_explorer_tree_clear(ExplorerTree* tree);
ExplorerRow* c_explorer_tree_get_selected(ExplorerTree* tree);
gboolean c_explorer_tree_select(ExplorerTree* tree, ExplorerRow* row);
void c_explorer_tree_unselect_all(ExplorerTree* tree);
gboolean c_explorer_tree_is_expanded(ExplorerTree* tree, ExplorerRow* row);
void c_explorer_tree_set_expanded(ExplorerTree* tree, ExplorerRow* row, gboolean expanded);
void c_explorer_tree_toggle_expanded(ExplorerTree* tree, ExplorerRow* row);
gboolean c_explorer_tree_contains(ExplorerTree* tree, ExplorerRow* row);
void c_explorer_tree_expand_to(ExplorerTree* tree, ExplorerRow* row);
void c_explorer_tree_collapse_all(ExplorerTree* tree);
guint c_explorer_tree_n_visible(ExplorerTree* tree);
ExplorerRow* c_explorer_tree_visible_row(ExplorerTree* tree, guint position);
gint c_explorer_tree_position(ExplorerTree* tree, ExplorerRow* row);
void c_explorer_tree_scroll_to(ExplorerTree* tree, ExplorerRow* row, gdouble align);
gint c_explorer_tree_page_rows(ExplorerTree* tree);
ExplorerRow* c_explorer_tree_row_at(ExplorerTree* tree, gdouble x, gdouble y);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static guint serial;

typedef struct {
    GtkWidget* win;
    GtkWidget* scroll;
    ExplorerTree* tree;
    ExplorerTreeState* saved;
    ExplorerRow* stale; /* a removed row, referenced */
} World;

static const gchar* name_of(ExplorerRow* row) {
    return row == NULL ? "(null)" : row->is_root ? "(root)" : row->name;
}

static void on_selection(ExplorerTree* tree, gpointer data) {
    (void)data;
    g_string_append_printf(events, "[sel %s]", name_of(CALL(explorer_tree_get_selected)(tree)));
}

static void on_toggled(ExplorerTree* tree, ExplorerRow* row, gboolean expanded, gpointer data) {
    (void)tree;
    (void)data;
    g_string_append_printf(events, "[toggled %s %d]", name_of(row), expanded);
}

static void on_activated(ExplorerTree* tree, ExplorerRow* row, gpointer data) {
    (void)tree;
    (void)data;
    g_string_append_printf(events, "[activated %s]", name_of(row));
}

static const gchar* const TYPES[] = {"dir", "file", "file", "bookmark", "bm_folder", "remote", "local_machine",
                                     "disk", "remote_disk", "wsl_distro", "container", "note", "notebook", "trash"};
static const gchar* const LABELS[] = {"a", "Été <b>", "x & y", "long name of a row that goes on and on and on", "", "z\"q'"};
static const gchar* const BADGES[] = {"", "", "", "<span foreground=\"red\" weight=\"bold\">M</span>",
                                      "<span weight=\"bold\">U</span>", "<b>A</b>", "<b>D</b>", "<b>!</b>",
                                      "<b>R</b>", "<b>?</b>", "12", "<small>user@host:/x</small>", "→ /home/u"};
static const gchar* const ICONS[] = {"", "", "a.c", "README.md", "x.png", "Makefile"};
static const gchar* const GLYPHS[] = {"", "", "folder", "trash", "server", "nosuchglyph"};

static void dress(ExplorerRow* row) {
    explorer_row_set_badge(row, GTK_SIDE_SOME(BADGES));
    if (gtk_side_pick(2) == 0) explorer_row_set_icon_name(row, GTK_SIDE_SOME(ICONS));
    else explorer_row_set_glyph(row, GTK_SIDE_SOME(GLYPHS));
}

static ExplorerRow* add_row(ExplorerRow* parent, gboolean container) {
    gchar* name = g_strdup_printf("r%u", serial++);
    gchar* label = g_strdup_printf("%s %s", name, GTK_SIDE_SOME(LABELS));
    gchar* path = g_strdup_printf("/p/%s", name);
    const gchar* type = GTK_SIDE_SOME(TYPES);
    ExplorerRow* row = container ? explorer_row_append_container(parent, type, name, label, path)
                                 : explorer_row_append(parent, type, name, label, path);
    dress(row);
    g_free(name);
    g_free(label);
    g_free(path);
    return row;
}

static void fill(ExplorerRow* parent, gint depth) {
    gint n = gtk_side_pick(depth == 0 ? (gtk_side_pick(2) ? 40 : 8) : 5);
    for (gint i = 0; i < n; i++) {
        gboolean container = depth < 2 && gtk_side_pick(2) == 0;
        ExplorerRow* row = add_row(parent, container);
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

/* A visible row half of the time, else any row of the tree, now and then
 * a removed one or NULL */
static ExplorerRow* some_row(World* w) {
    gint k = gtk_side_pick(20);
    if (k == 0) return NULL;
    if (k == 1 && w->stale != NULL) return w->stale;
    guint n = CALL(explorer_tree_n_visible)(w->tree);
    if (k < 11 && n > 0) return CALL(explorer_tree_visible_row)(w->tree, (guint)gtk_side_pick((gint)n));
    GPtrArray* rows = g_ptr_array_new();
    all_rows(CALL(explorer_tree_get_root)(w->tree), rows);
    ExplorerRow* row = rows->len > 0 ? g_ptr_array_index(rows, gtk_side_pick((gint)rows->len)) : NULL;
    g_ptr_array_free(rows, TRUE);
    return row;
}

static GtkTreeListModel* model_of(World* w) {
    GtkWidget* view = CALL(explorer_tree_get_widget)(w->tree);
    GtkSelectionModel* sel = gtk_list_view_get_model(GTK_LIST_VIEW(view));
    return GTK_TREE_LIST_MODEL(gtk_single_selection_get_model(GTK_SINGLE_SELECTION(sel)));
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "events %s\n", events->str);
    guint n = CALL(explorer_tree_n_visible)(w->tree);
    g_string_append_printf(s, "visible %u selected %s\n", n, name_of(CALL(explorer_tree_get_selected)(w->tree)));
    for (guint i = 0; i < n + 1; i++) {
        ExplorerRow* row = CALL(explorer_tree_visible_row)(w->tree, i);
        g_string_append_printf(s, " %s@%d/%d", name_of(row), CALL(explorer_tree_position)(w->tree, row),
                               CALL(explorer_tree_is_expanded)(w->tree, row));
    }
    GPtrArray* rows = g_ptr_array_new();
    all_rows(CALL(explorer_tree_get_root)(w->tree), rows);
    g_string_append(s, "\nall");
    for (guint i = 0; i < rows->len; i++) {
        ExplorerRow* row = g_ptr_array_index(rows, i);
        g_string_append_printf(s, " %s:%d:%d:%d", name_of(row), CALL(explorer_tree_position)(w->tree, row),
                               CALL(explorer_tree_is_expanded)(w->tree, row), CALL(explorer_tree_contains)(w->tree, row));
    }
    g_ptr_array_free(rows, TRUE);
    GtkWidget* view = CALL(explorer_tree_get_widget)(w->tree);
    GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(view));
    g_string_append_printf(s, "\npage rows %d adj %.1f %.1f %.1f\n", CALL(explorer_tree_page_rows)(w->tree),
                           gtk_adjustment_get_value(vadj), gtk_adjustment_get_upper(vadj),
                           gtk_adjustment_get_page_size(vadj));
    gchar* dump = widget_dump(view);
    g_string_append(s, dump);
    g_free(dump);
    return g_string_free(s, FALSE);
}

/* The old C's function names in its messages made plain */
static void plain_log(void) {
    g_string_replace(gtk_side_log, "c_explorer_tree_", "explorer_tree_", 0);
}

static void connect_tree(ExplorerTree* tree) {
    g_signal_connect(tree, "selection-changed", G_CALLBACK(on_selection), NULL);
    g_signal_connect(tree, "row-toggled", G_CALLBACK(on_toggled), NULL);
    g_signal_connect(tree, "row-activated", G_CALLBACK(on_activated), NULL);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        serial = 0;
        w.tree = CALL(explorer_tree_new)();
        connect_tree(w.tree);
        fill(CALL(explorer_tree_get_root)(w.tree), 0);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 300, 60 + gtk_side_pick(300));
        w.scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.scroll), CALL(explorer_tree_get_widget)(w.tree));
        gtk_window_set_child(GTK_WINDOW(w.win), w.scroll);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_wait(w.win, 100);
        gchar* st = state_of(&w);
        gchar* label = g_strdup_printf("round %u build", round);
        plain_log();
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        g_string_truncate(events, 0);
        gint steps = 5 + gtk_side_pick(25);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(26);
            GString* r = g_string_new(NULL);
            g_string_append_printf(r, "step %d: ", what);
            ExplorerRow* row = some_row(&w);
            g_string_append_printf(r, "row %s ", name_of(row));
            switch (what) {
            case 0:
            case 1:
                g_string_append_printf(r, "select %d", CALL(explorer_tree_select)(w.tree, row));
                break;
            case 2: /* the selected row again */
                g_string_append_printf(r, "select again %d",
                                       CALL(explorer_tree_select)(w.tree, CALL(explorer_tree_get_selected)(w.tree)));
                break;
            case 3:
                CALL(explorer_tree_unselect_all)(w.tree);
                g_string_append(r, "unselect");
                break;
            case 4:
            case 5: {
                gboolean e = gtk_side_pick(2);
                CALL(explorer_tree_set_expanded)(w.tree, row, e);
                g_string_append_printf(r, "set expanded %d", e);
                break;
            }
            case 6:
                CALL(explorer_tree_toggle_expanded)(w.tree, row);
                g_string_append(r, "toggle");
                break;
            case 7: { /* a click on the expander */
                GtkTreeListModel* m = model_of(&w);
                guint n = g_list_model_get_n_items(G_LIST_MODEL(m));
                if (n > 0) {
                    guint p = (guint)gtk_side_pick((gint)n);
                    GtkTreeListRow* lr = gtk_tree_list_model_get_row(m, p);
                    gboolean e = !gtk_tree_list_row_get_expanded(lr);
                    gtk_tree_list_row_set_expanded(lr, e);
                    g_string_append_printf(r, "expander %u %d", p, e);
                    g_object_unref(lr);
                }
                break;
            }
            case 8:
                CALL(explorer_tree_expand_to)(w.tree, row);
                g_string_append(r, "expand to");
                break;
            case 9:
                CALL(explorer_tree_collapse_all)(w.tree);
                g_string_append(r, "collapse all");
                break;
            case 10:
                CALL(explorer_tree_clear)(w.tree);
                if (gtk_side_pick(2) == 0) fill(CALL(explorer_tree_get_root)(w.tree), 0);
                g_string_append(r, "clear");
                break;
            case 11: { /* rows added */
                ExplorerRow* parent = row != NULL && row->children != NULL && row != w.stale ? row
                                      : CALL(explorer_tree_get_root)(w.tree);
                gint k = 1 + gtk_side_pick(3);
                for (gint j = 0; j < k; j++) add_row(parent, gtk_side_pick(2) == 0);
                g_string_append_printf(r, "added %d under %s", k, name_of(parent));
                break;
            }
            case 12: /* a row removed */
                if (row != NULL && row != w.stale && row->parent != NULL) {
                    g_clear_object(&w.stale);
                    w.stale = g_object_ref(row);
                    explorer_row_remove(row);
                    g_string_append(r, "removed");
                }
                break;
            case 13:
                if (row != NULL && row != w.stale) {
                    if (gtk_side_pick(2) == 0) explorer_row_set_label(row, GTK_SIDE_SOME(LABELS));
                    else dress(row);
                    g_string_append(r, "changed");
                }
                break;
            case 14: { /* swapped */
                gboolean back = w.saved != NULL && gtk_side_pick(3) != 0;
                if (gtk_side_pick(2)) { /* scrolled first: the position kept with the state */
                    GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(CALL(explorer_tree_get_widget)(w.tree)));
                    gtk_adjustment_set_value(vadj, gtk_side_pick(1000));
                    gtk_side_settle(w.win);
                }
                ExplorerTreeState* out = CALL(explorer_tree_swap_state)(w.tree, back ? w.saved : NULL);
                w.saved = out;
                if (!back) fill(CALL(explorer_tree_get_root)(w.tree), 0);
                g_string_append_printf(r, "swap %d", back);
                break;
            }
            case 15:
                CALL(explorer_tree_state_free)(w.saved);
                w.saved = NULL;
                g_string_append(r, "state freed");
                break;
            case 16:
            case 17: {
                static const gdouble ALIGNS[] = {0.0, 0.5, 1.0, 0.25};
                gdouble a = ALIGNS[gtk_side_pick(4)];
                CALL(explorer_tree_scroll_to)(w.tree, row, a);
                g_string_append_printf(r, "scroll to %.2f", a);
                break;
            }
            case 18: { /* activated */
                guint n = CALL(explorer_tree_n_visible)(w.tree);
                guint p = (guint)gtk_side_pick((gint)n + 1);
                g_signal_emit_by_name(CALL(explorer_tree_get_widget)(w.tree), "activate", p);
                g_string_append_printf(r, "activate %u", p);
                break;
            }
            case 19: { /* at an edge or the middle of a row widget */
                GtkWidget* view = CALL(explorer_tree_get_widget)(w.tree);
                gint n = 0;
                for (GtkWidget* c = gtk_widget_get_first_child(view); c != NULL; c = gtk_widget_get_next_sibling(c)) n++;
                gint k = n > 0 ? gtk_side_pick(n) : 0;
                GtkWidget* c = gtk_widget_get_first_child(view);
                for (gint j = 0; j < k && c != NULL; j++) c = gtk_widget_get_next_sibling(c);
                if (c != NULL) {
                    gint cw = gtk_widget_get_width(c), ch = gtk_widget_get_height(c);
                    gdouble xs[] = {0, 1, cw / 2.0, cw - 1}, ys[] = {0, 1, ch / 2.0, ch - 1};
                    graphene_point_t in = GRAPHENE_POINT_INIT((float)xs[gtk_side_pick(4)], (float)ys[gtk_side_pick(4)]), at;
                    if (gtk_widget_compute_point(c, view, &in, &at)) {
                        g_string_append_printf(r, "row at %.0f %.0f: %s", at.x, at.y,
                                               name_of(CALL(explorer_tree_row_at)(w.tree, at.x, at.y)));
                    }
                }
                break;
            }
            case 20: {
                gdouble x = gtk_side_pick(320), y = gtk_side_pick(400);
                g_string_append_printf(r, "row at %.0f %.0f: %s", x, y,
                                       name_of(CALL(explorer_tree_row_at)(w.tree, x, y)));
                break;
            }
            case 21: /* NULL */
                g_string_append_printf(r, "null %p %p %d %u", (void*)CALL(explorer_tree_get_selected)(NULL),
                                       (void*)CALL(explorer_tree_get_root)(NULL), CALL(explorer_tree_page_rows)(NULL),
                                       CALL(explorer_tree_n_visible)(NULL));
                CALL(explorer_tree_clear)(NULL);
                CALL(explorer_tree_expand_to)(NULL, row);
                break;
            case 22:
                g_string_append_printf(r, "contains %d position %d", CALL(explorer_tree_contains)(w.tree, row),
                                       CALL(explorer_tree_position)(w.tree, row));
                break;
            case 23: { /* the list scrolled */
                GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(CALL(explorer_tree_get_widget)(w.tree)));
                gdouble v = gtk_side_pick(1000);
                gtk_adjustment_set_value(vadj, v);
                g_string_append_printf(r, "scrolled %.0f", v);
                break;
            }
            case 24: { /* a nested row revealed and selected, then a folder above it collapsed */
                GPtrArray* rows = g_ptr_array_new();
                all_rows(CALL(explorer_tree_get_root)(w.tree), rows);
                ExplorerRow* nested = NULL;
                for (guint j = 0, start = rows->len > 0 ? (guint)gtk_side_pick((gint)rows->len) : 0; j < rows->len; j++) {
                    ExplorerRow* c = g_ptr_array_index(rows, (start + j) % rows->len);
                    if (explorer_row_get_parent(c) != NULL) {
                        nested = c;
                        break;
                    }
                }
                g_ptr_array_free(rows, TRUE);
                if (nested != NULL) {
                    CALL(explorer_tree_expand_to)(w.tree, nested);
                    CALL(explorer_tree_select)(w.tree, nested);
                    ExplorerRow* up = explorer_row_get_parent(nested);
                    if (gtk_side_pick(2) && explorer_row_get_parent(up) != NULL) up = explorer_row_get_parent(up);
                    if (gtk_side_pick(4) == 0) CALL(explorer_tree_unselect_all)(w.tree);
                    if (gtk_side_pick(2)) CALL(explorer_tree_set_expanded)(w.tree, up, FALSE);
                    else CALL(explorer_tree_toggle_expanded)(w.tree, up);
                    g_string_append_printf(r, "%s selected, %s collapsed", name_of(nested), name_of(up));
                }
                break;
            }
            default:
                g_string_append(r, "wait");
                gtk_side_wait(w.win, 50);
                break;
            }
            gtk_side_settle(w.win);
            g_string_append_c(r, '\n');
            st = state_of(&w);
            g_string_append(r, st);
            g_free(st);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            plain_log();
            gtk_side_record(label, r->str);
            g_free(label);
            g_string_free(r, TRUE);
            g_string_truncate(events, 0);
        }
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        CALL(explorer_tree_state_free)(w.saved);
        g_clear_object(&w.stale);
        g_object_unref(w.tree);
        g_string_truncate(events, 0);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "explorer_tree", run);
}

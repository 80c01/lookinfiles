/* Differential test of workspace (tools/rust_difftest.sh
 * src/workspace/workspace.c), on the frame of gtk_side.h: the whole
 * application in each side (lookin_main() on a folder of the side's own
 * HOME, each side its own configuration; terminals' "shell" a fake that
 * waits). The application's own calls (main.c, the top bar, the keys, the
 * session...) reach the Rust workspace in both sides; the harness's calls
 * reach the old C in side 0 and the Rust in side 1 (struct WorkspaceView
 * has the same layout in both, so either may run on the other's state).
 * A minimap of the side's own (create_workspace_minimap()) replaces the
 * top bar's in its place.
 *
 * Before the launch, layouts.ini holds a default layout or none (the
 * built-in one): explorer, preview and terminals beside or below, with 1
 * to 3 terminal panes, or the editor panel. Each round, random steps:
 * workspace_switch() (an index out of range too); workspace_add() (all 8
 * in use too); workspace_remove() (the current one, another, out of range,
 * the last one); workspace_restore_state() (a folder, a missing one, NULL,
 * expanded folders under it or not, a selection, hidden files, a sort and
 * a view out of range too); a file opened in an editor tab; the current
 * workspace's panels changed (explorer, preview, terminal, editor panel,
 * orientation, shares) then workspace_show_panels(), or the panels' widgets
 * shown or hidden then workspace_save_current(); workspace_apply_positions();
 * layouts.ini rewritten then workspace_apply_default_layout();
 * workspace_set_preview_tagbar() / _minimap(); workspace_minimap_redraw();
 * on the minimap: the pointer moved over a cell or the '+', left, a scroll
 * (up, down, sideways), a click (left on a cell or the '+', middle, right:
 * the menu then closed) through XTest. After each step the main loop runs
 * until the state is still. Compared: every workspace (panels, shares,
 * folder, expanded folders, selection, hidden, view, sort, notebook page,
 * editors, raw, tagbar, minimap, remote, explorer rows and git state kept
 * aside), the current one and how many, the application's folder, view,
 * sort, hidden, expanded folders, the panels' widgets (shown, orientation,
 * split positions), the notebooks' pages, the explorer rows shown and the
 * selection, the focus, the minimap's size, hover and drawing, the layout
 * hold, the events emitted, the messages logged; HOME masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "workspace/workspace.h"
#include "core/app_events.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "workspace/layout_store.h"
#include "widgets/dialog.h"
#include "gtk_side.h"
#include <glib/gstdio.h>
#include <utime.h>

int lookin_main(int argc, char** argv);

void c_workspaces_init(AppData* app);
void c_workspace_save_current(AppData* app);
void c_workspace_apply_positions(AppData* app);
void c_workspace_switch(AppData* app, gint idx);
void c_workspace_show_panels(AppData* app);
void c_workspace_add(AppData* app);
void c_workspace_apply_default_layout(AppData* app);
void c_workspace_remove(AppData* app, gint idx);
void c_workspace_restore_state(AppData* app, gint idx, const gchar* dir, const gchar* const* expanded,
                               const gchar* selected, gboolean show_hidden, gint sort_mode, gint view);
GtkWidget* c_create_workspace_minimap(AppData* app);
void c_workspace_set_preview_tagbar(AppData* app, gboolean shown);
void c_workspace_set_preview_minimap(AppData* app, gboolean enabled);
void c_workspace_minimap_redraw(AppData* app);
void c_workspace_view_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* struct WorkspaceView of workspace.c */
typedef struct {
    GtkWidget* minimap;
    gint hover;
    guint tick_id;
    gint apply_frames;
    gint retry_count;
} View;

static AppData* app;
static GtkWidget* win;
static GtkWidget* mini;
static gchar* home;
static gchar* proj;
static guint rounds_wanted;
static gint counts[APP_EVENT_COUNT];

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(NULL);
    gsize n = strlen(home);
    for (const gchar* p = text; *p != '\0';) {
        if (strncmp(p, home, n) == 0) {
            g_string_append(s, "<home>");
            p += n;
        } else {
            g_string_append_c(s, *p++);
        }
    }
    static GRegex* side;
    if (side == NULL) side = g_regex_new("-side[01]", 0, 0, NULL);
    gchar* out = g_regex_replace_literal(side, s->str, -1, 0, "-side?", 0, NULL);
    g_string_free(s, TRUE);
    return out;
}

static void append_masked(GString* s, const gchar* what, const gchar* value) {
    gchar* m = masked(value);
    g_string_append_printf(s, " %s '%s'", what, m);
    g_free(m);
}

/* Counters of the events (a handler per event) */
#define COUNTER(n) \
    static void count_##n(AppData* a) { (void)a; counts[n]++; }
COUNTER(0) COUNTER(1) COUNTER(2) COUNTER(3) COUNTER(4) COUNTER(5) COUNTER(6) COUNTER(7)
static const AppEventHandler COUNTERS[] = {count_0, count_1, count_2, count_3, count_4, count_5, count_6, count_7};

static gint cmp_str(gconstpointer a, gconstpointer b) {
    return g_strcmp0(*(const gchar* const*)a, *(const gchar* const*)b);
}

static void append_set(GString* s, const gchar* what, GHashTable* set) {
    if (set == NULL) {
        g_string_append_printf(s, " %s NULL", what);
        return;
    }
    GPtrArray* keys = g_ptr_array_new();
    GHashTableIter it;
    gpointer key;
    g_hash_table_iter_init(&it, set);
    while (g_hash_table_iter_next(&it, &key, NULL)) g_ptr_array_add(keys, key);
    g_ptr_array_sort(keys, cmp_str);
    g_string_append_printf(s, " %s {", what);
    for (guint i = 0; i < keys->len; i++) {
        gchar* m = masked(keys->pdata[i]);
        g_string_append_printf(s, "%s%s", i ? "," : "", m);
        g_free(m);
    }
    g_string_append(s, "}");
    g_ptr_array_unref(keys);
}

static void append_ws(GString* s, gint i) {
    VirtualLayout* w = &app->workspaces[i];
    g_string_append_printf(s, "\nws %d: files %d preview %d term %d editor %d first %d orient %d main %.3f right %.3f "
                              "editor %.3f hidden %d view %d sort %d page %d editors %u panel %d raw %d tagbar %d "
                              "minimap %d rows %d git %d games %d",
                           i, w->files_vis, w->preview_vis, w->term_vis, w->editor_dedicated, w->editor_first,
                           w->right_orient, w->main_frac, w->right_frac, w->editor_frac, w->show_hidden,
                           w->sidebar_view, w->sort_mode, w->notebook_page, g_list_length(w->editors),
                           w->editor_panel != NULL, w->render_raw, w->preview_tagbar, w->preview_minimap,
                           w->tree_state != NULL, w->git_state != NULL, w->games_unlocked);
    append_masked(s, "dir", w->base_dir);
    append_masked(s, "selected", w->selected_path);
    append_masked(s, "remote", w->remote_id);
    append_set(s, "expanded", w->expanded_paths);
}

static const gchar* vis(GtkWidget* w) {
    if (w == NULL) return "-";
    return gtk_widget_get_visible(w) ? "1" : "0";
}

static gint paned_pos(GtkWidget* p) {
    return p != NULL && gtk_widget_get_visible(p) ? gtk_paned_get_position(GTK_PANED(p)) : -1;
}

static void append_focus(GString* s) {
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(win));
    const gchar* where = "other";
    if (f == NULL) where = "none";
    else if (app->tree_view != NULL && (f == app->tree_view || gtk_widget_is_ancestor(f, app->tree_view))) where = "tree";
    else if (app->text_view != NULL && f == app->text_view) where = "preview";
    else if (app->editor_box != NULL && gtk_widget_is_ancestor(f, app->editor_box)) where = "editor panel";
    else if (app->notebook != NULL && gtk_widget_is_ancestor(f, app->notebook)) where = "notebook";
    else if (app->term_scroll != NULL && gtk_widget_is_ancestor(f, app->term_scroll)) where = "terminal";
    g_string_append_printf(s, "\nfocus %s %s", where, f != NULL ? G_OBJECT_TYPE_NAME(f) : "");
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "workspaces %d current %d switching %d held %d hidden %d view %d sort %d editor %d "
                              "scan %d",
                           app->num_workspaces, app->current_ws, app->switching_ws, app_layout_held(app),
                           app->show_hidden, app->sidebar_view, app->sort_mode, app->editor_dedicated,
                           app->dir_scan_pending);
    append_masked(s, "dir", app->base_dir);
    append_masked(s, "remote", app->current_remote_id);
    append_set(s, "expanded", app->expanded_paths);
    for (gint i = 0; i < MAX_VIRTUAL_LAYOUTS; i++) {
        if (i < app->num_workspaces || app->workspaces[i].base_dir != NULL) append_ws(s, i);
    }
    g_string_append_printf(s, "\nshown left %s viewer %s editor %s right %s term %s orient %d",
                           vis(app->left_vbox), vis(app->viewer_box), vis(app->editor_box), vis(app->right_paned),
                           vis(app->term_scroll),
                           app->right_paned ? (gint)gtk_orientable_get_orientation(GTK_ORIENTABLE(app->right_paned)) : -1);
    g_string_append_printf(s, "\npositions main %d right %d editor %d", paned_pos(app->main_paned),
                           paned_pos(app->right_paned), paned_pos(app->editor_paned));
    g_string_append(s, "\nnotebooks");
    GtkWidget* nbs[] = {app->notebook, app->editor_notebook};
    for (guint i = 0; i < G_N_ELEMENTS(nbs); i++) {
        if (GTK_IS_NOTEBOOK(nbs[i])) {
            g_string_append_printf(s, " %d/%d", gtk_notebook_get_current_page(GTK_NOTEBOOK(nbs[i])),
                                   gtk_notebook_get_n_pages(GTK_NOTEBOOK(nbs[i])));
        } else {
            g_string_append(s, " none");
        }
    }
    ExplorerTree* tree = EXPLORER_TREE(app->tree);
    ExplorerRow* sel = explorer_tree_get_selected(tree);
    guint n = explorer_tree_n_visible(tree);
    g_string_append_printf(s, "\nrows %u:", n);
    for (guint i = 0; i < n && i < 40; i++) {
        ExplorerRow* r = explorer_tree_visible_row(tree, i);
        g_string_append_printf(s, " %s%s%s", r == sel ? "*" : "", r->name ? r->name : "?",
                               explorer_tree_is_expanded(tree, r) ? "+" : "");
    }
    append_masked(s, "selected", sel != NULL ? sel->path : NULL);
    append_focus(s);
    View* v = (View*)app->workspace_view;
    g_string_append_printf(s, "\nminimap ours %d hover %d ticking %d size %dx%d", v != NULL && v->minimap == mini,
                           v ? v->hover : -9, v ? v->tick_id != 0 : -1,
                           gtk_drawing_area_get_content_width(GTK_DRAWING_AREA(mini)),
                           gtk_drawing_area_get_content_height(GTK_DRAWING_AREA(mini)));
    return g_string_free(s, FALSE);
}

static GtkWidget* find_app_view(GtkWidget* w) {
    if (w == NULL) return NULL;
    if (GTK_IS_TEXT_VIEW(w) && g_object_get_data(G_OBJECT(w), "app") != NULL) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_app_view(c);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* find_by_draw(GtkWidget* w, GtkWidget* skip, gint depth) {
    /* The top bar's minimap: the drawing area with the minimap's tooltip */
    if (w == NULL || depth > 30) return NULL;
    if (w != skip && GTK_IS_DRAWING_AREA(w) && gtk_widget_get_tooltip_text(w) != NULL &&
        g_str_has_prefix(gtk_widget_get_tooltip_text(w), "Workspaces:")) {
        return w;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_by_draw(c, skip, depth + 1);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The state still, then the split positions applied (the tick callback
 * of workspace_apply_positions() gone: its frames are not in the state) */
static void settle(void) {
    gtk_side_settle_for(win, 1500);
    View* v = (View*)app->workspace_view;
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    if (v != NULL && v->tick_id != 0) {
        while (v->tick_id != 0 && g_get_monotonic_time() < end) widget_dump_frames(win, 1);
        gtk_side_settle_for(win, 1500);
    }
}

/* GTK's debug messages (level 128: "snapshot symbolic icon using mask")
 * come with the frames drawn, a timing matter: dropped */
static void drop_debug_logs(void) {
    static GRegex* debug;
    if (debug == NULL) debug = g_regex_new("\\[log 128 [^\\]]*\\]", 0, 0, NULL);
    gchar* kept = g_regex_replace_literal(debug, gtk_side_log->str, -1, 0, "", 0, NULL);
    g_string_assign(gtk_side_log, kept);
    g_free(kept);
}

/* Folders of the side's HOME, the same names in both */
static const gchar* const DIRS[] = {"proj", "proj/src", "proj/src/deep", "proj/docs", "proj/.hidden", "other",
                                    "other/a", "été", "empty"};
static const gchar* const FILES[] = {"proj/readme.md", "proj/src/main.c", "proj/src/deep/x.txt", "proj/docs/b.txt",
                                     "proj/.hidden/h.txt", "proj/zeta.txt", "other/a/f.txt", "other/one.py",
                                     "été/note.txt"};

static gchar* home_path(const gchar* rel) {
    return g_build_filename(home, rel, NULL);
}

static void write_layouts(void) {
    gchar* path = layout_store_default_path();
    gint k = gtk_side_pick(6);
    if (k == 0) {
        g_unlink(path);
    } else {
        SavedLayout* l = layout_store_builtin_default();
        g_free(l->name);
        l->name = g_strdup("Default");
        static const gchar* const TERMS[] = {"T", "H:0.500(T,T)", "V:0.400(T2,H:0.300(T,T))", ""};
        l->files_vis = gtk_side_pick(4) != 0;
        l->preview_vis = gtk_side_pick(3) != 0;
        l->term_vis = gtk_side_pick(3) == 0;
        if (gtk_side_pick(4) == 0) l->files_vis = l->preview_vis = l->term_vis = FALSE; /* nothing shown */
        l->stacked = gtk_side_pick(2);
        l->editor_left = gtk_side_pick(2);
        l->main_frac = gtk_side_pick(3) == 0 ? 0.0 : 0.1 + 0.1 * gtk_side_pick(5);
        l->right_frac = 0.3 + 0.1 * gtk_side_pick(5);
        l->editor_frac = 0.3 + 0.1 * gtk_side_pick(5);
        g_free(l->terminals);
        l->terminals = g_strdup(l->term_vis ? GTK_SIDE_SOME(TERMS) : "");
        GPtrArray* none = g_ptr_array_new();
        layout_store_save(path, none, l, NULL);
        g_ptr_array_unref(none);
        saved_layout_free(l);
    }
    g_free(path);
}

static gchar* some_dir(void) {
    switch (gtk_side_pick(8)) {
    case 0: return NULL;
    case 1: return home_path("missing");
    case 2: return home_path("other");
    case 3: return home_path("été");
    case 4: return home_path("proj/src");
    case 5: return home_path("empty");
    default: return home_path("proj");
    }
}

static void step_restore(GString* r) {
    gint idx = gtk_side_pick(app->num_workspaces + 2) - 1;
    gchar* dir = some_dir();
    gchar* exp[5];
    gint ne = gtk_side_pick(4);
    static const gchar* const EXP[] = {"proj/src", "proj/docs", "other/a", "proj/src/deep", "x"};
    for (gint i = 0; i < ne; i++) exp[i] = home_path(GTK_SIDE_SOME(EXP));
    exp[ne] = NULL;
    gchar* sel = gtk_side_pick(3) == 0 ? NULL : home_path(GTK_SIDE_SOME(FILES));
    gboolean hidden = gtk_side_pick(2);
    gint sort = gtk_side_pick(7) - 1;
    gint view = gtk_side_pick(7) - 1;
    gchar* md = masked(dir);
    gchar* ms = masked(sel);
    g_string_append_printf(r, " restore %d '%s' %d expanded sel '%s' hidden %d sort %d view %d", idx, md, ne, ms, hidden,
                           sort, view);
    g_free(md);
    g_free(ms);
    CALL(workspace_restore_state)(app, idx, dir, gtk_side_pick(5) == 0 ? NULL : (const gchar* const*)exp, sel, hidden,
                                  sort, view);
    for (gint i = 0; i < ne; i++) g_free(exp[i]);
    g_free(sel);
    g_free(dir);
}

/* The current workspace restored as it is, but for its sort (a session
 * that only sorts differently) */
static void step_resort(GString* r) {
    gint sort = gtk_side_pick(SORT_COUNT);
    GPtrArray* exp = g_ptr_array_new_with_free_func(g_free);
    GHashTableIter it;
    gpointer key;
    g_hash_table_iter_init(&it, app->expanded_paths);
    while (g_hash_table_iter_next(&it, &key, NULL)) g_ptr_array_add(exp, g_strdup(key));
    g_ptr_array_sort(exp, cmp_str);
    g_ptr_array_add(exp, NULL);
    gchar* dir = g_strdup(app->base_dir);
    g_string_append_printf(r, " resort %d", sort);
    CALL(workspace_restore_state)(app, app->current_ws, dir, (const gchar* const*)exp->pdata, NULL, app->show_hidden,
                                  sort, app->sidebar_view);
    g_free(dir);
    g_ptr_array_unref(exp);
}

static void step_panels(GString* r) {
    VirtualLayout* w = &app->workspaces[app->current_ws];
    if (gtk_side_pick(2) == 0) {
        w->files_vis = gtk_side_pick(4) != 0;
        w->preview_vis = gtk_side_pick(3) != 0;
        w->term_vis = gtk_side_pick(4) == 0;
        w->editor_dedicated = gtk_side_pick(2) == 0;
        if (gtk_side_pick(5) == 0) w->preview_vis = w->term_vis = FALSE; /* the editor alone */
        w->editor_first = gtk_side_pick(2);
        w->right_orient = gtk_side_pick(2) ? GTK_ORIENTATION_VERTICAL : GTK_ORIENTATION_HORIZONTAL;
        w->main_frac = gtk_side_pick(3) == 0 ? 0.0 : 0.1 + 0.1 * gtk_side_pick(6);
        w->right_frac = 0.2 + 0.1 * gtk_side_pick(7);
        w->editor_frac = 0.2 + 0.1 * gtk_side_pick(7);
        g_string_append_printf(r, " panels %d %d %d %d %d %d %.1f %.1f %.1f, show", w->files_vis, w->preview_vis,
                               w->term_vis, w->editor_dedicated, w->editor_first, w->right_orient, w->main_frac,
                               w->right_frac, w->editor_frac);
        CALL(workspace_show_panels)(app);
    } else {
        gboolean l = gtk_side_pick(4) != 0, v = gtk_side_pick(3) != 0;
        g_string_append_printf(r, " widgets left %d viewer %d, save", l, v);
        gtk_widget_set_visible(app->left_vbox, l);
        gtk_widget_set_visible(app->viewer_box, v);
        if (gtk_side_pick(3) == 0) gtk_orientable_set_orientation(GTK_ORIENTABLE(app->right_paned), gtk_side_pick(2));
        CALL(workspace_save_current)(app);
    }
}

/* XTest on the minimap: cell k (num_workspaces: the '+') or beside */
static void mini_point(gint k, gint* wx, gint* wy) {
    gdouble x = k < 0 ? 300.0 : 2 + k * 37 + gtk_side_pick(37); /* the gap too */
    gdouble y = gtk_widget_get_height(mini) * 0.5;
    if (!gtk_side_window_point(mini, x, y, wx, wy)) *wx = *wy = 0;
}

static void xdo_move(gint wx, gint wy) {
    gchar* sx = g_strdup_printf("%d", MAX(wx, 0));
    gchar* sy = g_strdup_printf("%d", MAX(wy, 0));
    const gchar* args[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    gtk_side_xdotool(win, args);
    g_free(sx);
    g_free(sy);
    gtk_side_wait(win, 30);
}

/* The pointer off the minimap (its size changes move the cells under a
 * still pointer: GTK's synthetic motion then comes at its own time) */
static gboolean pointer_kept;

static void pointer_away(void) {
    gint wx, wy;
    if (!gtk_side_window_point(win, gtk_widget_get_width(win) - 8, gtk_widget_get_height(win) - 8, &wx, &wy)) return;
    xdo_move(wx, wy);
}

static void close_popovers(GtkWidget* w) {
    if (w == NULL) return;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) gtk_popover_popdown(GTK_POPOVER(c));
        close_popovers(c);
    }
}

static void step_minimap(GString* r) {
    gint k = gtk_side_pick(app->num_workspaces + 2) - 1; /* -1: off the cells */
    gint wx, wy;
    mini_point(k, &wx, &wy);
    switch (gtk_side_pick(6)) {
    case 0:
    case 1: {
        g_string_append_printf(r, " move to %d", k);
        xdo_move(wx, wy);
        pointer_kept = TRUE;
        break;
    }
    case 2:
    case 3: {
        GtkEventController* motion = NULL;
        GListModel* list = gtk_widget_observe_controllers(mini);
        for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
            GtkEventController* c = g_list_model_get_item(list, i);
            if (GTK_IS_EVENT_CONTROLLER_SCROLL(c)) {
                gdouble dx = 0, dy = 0;
                switch (gtk_side_pick(5)) {
                case 0: dy = 1; break;
                case 1: dy = -1; break;
                case 2: dx = 1; break;
                case 3: dx = -1; break;
                default: break;
                }
                gboolean handled = FALSE;
                g_signal_emit_by_name(c, "scroll", dx, dy, &handled);
                g_string_append_printf(r, " scroll %.0f,%.0f -> %d", dx, dy, handled);
            }
            if (GTK_IS_EVENT_CONTROLLER_MOTION(c)) motion = c;
            g_object_unref(c);
        }
        g_object_unref(list);
        if (motion != NULL && gtk_side_pick(2) == 0) {
            g_string_append(r, " leave");
            g_signal_emit_by_name(motion, "leave");
        }
        break;
    }
    default: {
        static const gchar* const BUTTONS[] = {"1", "1", "2", "3"};
        const gchar* b = GTK_SIDE_SOME(BUTTONS);
        g_string_append_printf(r, " click %s on %d", b, k);
        xdo_move(wx, wy);
        const gchar* args[] = {"click", b, NULL};
        gtk_side_xdotool(win, args);
        gtk_side_wait(win, 60);
        settle();
        /* The workspace menu: its items dumped, then closed */
        for (GtkWidget* c = gtk_widget_get_first_child(mini); c != NULL; c = gtk_widget_get_next_sibling(c)) {
            /* (a tooltip window comes at its own time) */
            if (GTK_IS_POPOVER(c) && g_strcmp0(G_OBJECT_TYPE_NAME(c), "GtkTooltipWindow") != 0) {
                gchar* d = widget_dump(c);
                g_string_append_printf(r, "\nmenu %d\n%s", gtk_widget_get_visible(c), d);
                g_free(d);
                gtk_popover_popdown(GTK_POPOVER(c));
            }
        }
        break;
    }
    }
}

static gboolean drive(gpointer data) {
    (void)data;
    for (GList* l = gtk_window_list_toplevels(); l != NULL; l = l->next) {
        GtkWidget* tv = find_app_view(l->data);
        if (tv != NULL) {
            win = l->data;
            app = g_object_get_data(G_OBJECT(tv), "app");
        }
    }
    if (app == NULL) return G_SOURCE_CONTINUE;
    for (gint i = 0; i < (gint)G_N_ELEMENTS(COUNTERS); i++) app_events_subscribe(app, i, COUNTERS[i]);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);

    /* The side's minimap in place of the top bar's */
    GtkWidget* old = find_by_draw(win, NULL, 0);
    mini = CALL(create_workspace_minimap)(app);
    if (old != NULL) {
        gtk_widget_insert_after(mini, gtk_widget_get_parent(old), old);
        gtk_widget_set_visible(old, FALSE);
    }
    gtk_side_set_state(state, NULL);
    settle();
    drop_debug_logs();
    gtk_side_record("start", state(NULL));

    for (guint round = 0; round < rounds_wanted; round++) {
        gint steps = 4 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            GString* r = g_string_new(NULL);
            static const gint WHAT[] = {0, 0, 1, 2, 3, 3, 4, 5, 5, 5, 6, 7, 7, 8, 8, 9, 10, 10, 11, 11, 12, 13, 14, 14, 15, 15, 16, 16};
            gint what = WHAT[gtk_side_pick(G_N_ELEMENTS(WHAT))];
            g_string_append_printf(r, "round %u step %d:", round, what);
            memset(counts, 0, sizeof counts);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                gint idx = gtk_side_pick(app->num_workspaces + 2) - 1;
                g_string_append_printf(r, " switch %d", idx);
                CALL(workspace_switch)(app, idx);
                break;
            }
            case 3:
                g_string_append(r, " add");
                CALL(workspace_add)(app);
                break;
            case 4: {
                gint idx = gtk_side_pick(app->num_workspaces + 2) - 1;
                g_string_append_printf(r, " remove %d", idx);
                CALL(workspace_remove)(app, idx);
                break;
            }
            case 5:
                step_restore(r);
                break;
            case 6: {
                gchar* f = home_path(GTK_SIDE_SOME(FILES));
                gchar* m = masked(f);
                g_string_append_printf(r, " edit '%s'", m);
                g_free(m);
                g_free(app->edit_request_path);
                app->edit_request_path = f;
                app_emit(app, APP_EVENT_EDIT_PATH);
                break;
            }
            case 7:
            case 8:
                step_panels(r);
                break;
            case 9:
                g_string_append(r, " apply positions");
                CALL(workspace_apply_positions)(app);
                break;
            case 10:
                g_string_append(r, " default layout");
                write_layouts();
                CALL(workspace_apply_default_layout)(app);
                break;
            case 11: {
                gboolean on = gtk_side_pick(2);
                g_string_append_printf(r, " tagbar %d", on);
                CALL(workspace_set_preview_tagbar)(app, on);
                break;
            }
            case 12: {
                gboolean on = gtk_side_pick(2);
                g_string_append_printf(r, " preview minimap %d", on);
                CALL(workspace_set_preview_minimap)(app, on);
                break;
            }
            case 16:
                step_resort(r);
                break;
            case 13:
                g_string_append(r, " redraw");
                CALL(workspace_minimap_redraw)(app);
                break;
            default:
                step_minimap(r);
                break;
            }
            /* The events the call emitted (later ones come from the
             * terminals, the listing...: timing) */
            g_string_append(r, "\nevents");
            for (gint k = 0; k < (gint)G_N_ELEMENTS(COUNTERS); k++) g_string_append_printf(r, " %d", counts[k]);
            if (!pointer_kept) pointer_away();
            pointer_kept = FALSE;
            settle();
            gchar* st = state(NULL);
            gchar* render = widget_dump_render(mini);
            g_string_append_printf(r, "\n%s\n%s", st, render);
            g_free(render);
            g_free(st);
            drop_debug_logs();
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
    }
    close_popovers(win);
    gtk_side_wait(win, 20);
    g_main_loop_quit(app->main_loop);
    return G_SOURCE_REMOVE;
}

static void run(guint rounds) {
    rounds_wanted = rounds;
    home = g_strdup(g_get_home_dir());
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* d = home_path(DIRS[i]);
        g_mkdir_with_parents(d, 0700);
        g_free(d);
    }
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        gchar* f = home_path(FILES[i]);
        /* Sizes growing and dates going back along the list: sorting by
         * date or size is not by name */
        gchar* pad = g_strnfill(40 * i, 'x');
        gchar* text = g_strdup_printf("%s\nline two\n%s\n", FILES[i], pad);
        g_file_set_contents(f, text, -1, NULL);
        struct utimbuf times = {.actime = 1700000000 - 3600 * (time_t)i, .modtime = 1700000000 - 3600 * (time_t)i};
        g_utime(f, &times);
        g_free(text);
        g_free(pad);
        g_free(f);
    }
    gchar* fake = home_path("shell");
    g_file_set_contents(fake, "#!/bin/sh\nexec sleep 600\n", -1, NULL);
    g_chmod(fake, 0755);
    g_setenv("SHELL", fake, TRUE);
    g_free(fake);
    gchar* cfg = g_build_filename(g_get_user_config_dir(), "lookinfiles", NULL);
    g_mkdir_with_parents(cfg, 0700); /* not a first launch: no welcome tab */
    g_free(cfg);
    write_layouts();
    proj = home_path("proj");
    g_idle_add(drive, NULL);
    gchar* argv[] = {"lookinfiles", proj, NULL};
    lookin_main(2, argv);
}

int main(int argc, char** argv) {
    /* Each side its own HOME, data and configuration (both sides run at
     * once), emptied at its start */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME",
                                        "XDG_RUNTIME_DIR"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "workspace", run);
}

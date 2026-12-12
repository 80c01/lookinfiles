/* Differential test of editor_notebooks (tools/rust_difftest.sh
 * src/editor/editor_notebooks.c), on the frame of gtk_side.h (each side in
 * a process and an X server of its own; tab drags through XTest with
 * xdotool, GTK's own drag and drop).
 *
 * Each round: a window with an overlay over the explorer box, the preview
 * box (the preview notebook: a fixed first page, the real Git tab at
 * times, given the tab drop) and the editor panel in a GtkPaned, and a
 * terminal box; a fresh AppData with one or two workspaces, the editor
 * panel first (swapped) or not. Editor tabs (a box with a text view and a
 * tab label) in the preview notebook or in editor notebooks made by
 * editor_notebook_new(), split at times; movable pages (terminal-like
 * labels) and fixed ones. The notebook hook names the notebooks made and
 * keeps them (a tab's notebook pointer never left to a freed one).
 *
 * Random steps: every function of the module (moves of tabs and pages to a
 * notebook, to the dedicated panel, in a direction; splits; cleanups; the
 * panel's visibility with the other panels shown or hidden and the
 * workspace switching; pages added, removed, moved; the queries; the page
 * data; editor_after_current_removed; pages reordered (the page-reordered
 * handler); the hook set or not; NULL arguments), the shown panels, the
 * tabs list, last focused tab and panel notebook changed; a tab dragged
 * with the mouse to a point of a notebook (its tab bar, its page, an edge),
 * Shift held or not, dropped or cancelled: the module's drop, accept, swap
 * and drag-done functions and its idle cleanup. editor.c's
 * editor_current_tab (the tab the harness chooses) and the switch-page
 * handler on_editor_switch_page_changed (logged) are wrapped. Compared
 * after each step: the tree of the window's panes (notebooks by name, their
 * pages, current page, tab labels, reorderable and detachable; paneds'
 * orientation and resize / shrink), the panels' visibility, the AppData
 * fields the module writes, each tab's notebook, the focus, the events
 * emitted and the layout hold, the functions' results, every message
 * logged.
 *
 * Build: EXTRA_CFLAGS: -D<f>=c_<f> for each function of editor_notebooks.c
 *   (see the log's replay command); EXTRA_LDFLAGS="-Wl,--wrap=editor_current_tab
 *   -Wl,--wrap=on_editor_switch_page_changed"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor.h"
#include "editor/editor_private.h"
#include "core/app_events.h"
#include "git/git_tab.h"
#include "gtk_side.h"
#include <string.h>

GPtrArray* c_editor_get_all_notebooks(AppData* app);
void c_editor_page_set_draggable(GtkNotebook* nb, GtkWidget* child);
void c_editor_page_set_movable(GtkWidget* page);
void c_editor_page_set_file(GtkWidget* page, const gchar* path);
void c_editor_page_set_layout_key(GtkWidget* page, const gchar* key);
const gchar* c_editor_page_layout_key(GtkWidget* page);
const gchar* c_editor_page_file(GtkWidget* page);
gboolean c_editor_page_is_movable(GtkWidget* page);
void c_editor_notebook_enable_tab_drop(AppData* app, GtkWidget* nb);
void c_editor_set_notebook_hook(EditorNotebookHook hook);
GtkWidget* c_editor_notebook_new(AppData* app);
GtkNotebook* c_editor_target_notebook(AppData* app);
GtkNotebook* c_editor_tab_notebook(AppData* app, EditorTab* tab);
void c_editor_cleanup_notebook(AppData* app, GtkWidget* nb_widget);
void c_editor_update_panel_visibilities(AppData* app);
void c_on_notebook_page_reordered(GtkNotebook* notebook, GtkWidget* child, guint page_num, gpointer data);
void c_editor_after_current_removed(AppData* app, GtkNotebook* nb, gboolean was_current);
void c_editor_move_tab_to(AppData* app, EditorTab* tab, GtkNotebook* new_nb, gint target_pos, gboolean cleanup);
void c_editor_move_tab_dedicated(AppData* app, EditorTab* tab);
GtkWidget* c_editor_split_notebook(AppData* app, GtkNotebook* nb, PaneZone side);
GtkWidget* c_editor_notebook_split(AppData* app, GtkNotebook* nb, gboolean vertical);
void c_editor_remove_empty_notebooks(AppData* app);
void c_editor_move_tab_direction(AppData* app, EditorTab* tab, EditorMoveDirection dir);
GtkWidget* c_editor_neighbor_notebook(AppData* app, GtkNotebook* cur_nb, EditorMoveDirection dir);
GtkNotebook* c_editor_notebook_of_page(GtkWidget* child);
void c_editor_move_page_to(AppData* app, GtkWidget* child, GtkNotebook* to, gint index);
void c_editor_add_page_to(AppData* app, GtkNotebook* nb, GtkWidget* child, GtkWidget* label);
void c_editor_add_page(AppData* app, GtkWidget* child, GtkWidget* label);
void c_editor_add_page_like_file(AppData* app, GtkWidget* child, GtkWidget* label);
void c_editor_move_other_pages(AppData* app, gboolean dedicated);
gboolean c_editor_has_dockable_tabs(AppData* app);
gboolean c_editor_move_page_direction(AppData* app, GtkWidget* child, EditorMoveDirection dir);
void c_editor_remove_page(AppData* app, GtkWidget* child);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define MAX_TABS 6
#define ID_KEY "diff-id"

static GString* events;
static AppData* app;
static GtkWidget* win;
static GtkWidget* overlay;
static EditorTab* tabs[MAX_TABS];
static gint n_tabs;
static EditorTab* current; /* editor_current_tab() */
static GPtrArray* pages;   /* other pages made (a ref each) */
static gint made_nb, made_page, lazy;

/* A widget's name in the records: its ID_KEY, given at first sight */
static const gchar* id_of(GtkWidget* w) {
    if (w == NULL) return "null";
    const gchar* id = g_object_get_data(G_OBJECT(w), ID_KEY);
    if (id == NULL) {
        gchar* n = g_strdup_printf("%s%d", GTK_IS_NOTEBOOK(w) ? "unb" : GTK_IS_PANED(w) ? "upaned" : "u", ++lazy);
        g_object_set_data_full(G_OBJECT(w), ID_KEY, n, g_free);
        id = n;
    }
    return id;
}

static void set_id(GtkWidget* w, const gchar* prefix, gint n) {
    g_object_set_data_full(G_OBJECT(w), ID_KEY, g_strdup_printf("%s%d", prefix, n), g_free);
}

static const gchar* tab_id(EditorTab* t) {
    for (gint i = 0; i < n_tabs; i++) {
        if (tabs[i] == t) return id_of(t->container);
    }
    return t == NULL ? "null" : "?";
}

EditorTab* __wrap_editor_current_tab(AppData* a);
EditorTab* __wrap_editor_current_tab(AppData* a) {
    (void)a;
    g_string_append_printf(events, "[current %s]", tab_id(current));
    return current;
}

void __wrap_on_editor_switch_page_changed(GtkNotebook* nb, GtkWidget* page, guint num, gpointer data);
void __wrap_on_editor_switch_page_changed(GtkNotebook* nb, GtkWidget* page, guint num, gpointer data) {
    g_string_append_printf(events, "[switch %s %s %u %d]", id_of(GTK_WIDGET(nb)), id_of(page), num, data == app);
}

static void on_event(AppData* a, gint e) {
    g_string_append_printf(events, "[event %d %d]", e, a == app);
}
static void on_chrome(AppData* a) {
    on_event(a, APP_EVENT_CHROME_CHANGED);
}
static void on_layout(AppData* a) {
    on_event(a, APP_EVENT_LAYOUT_CHANGED);
}
static void on_rebuilt(AppData* a) {
    on_event(a, APP_EVENT_LAYOUT_REBUILT);
}

static GPtrArray* held; /* a ref on each notebook made: a tab's notebook never freed */

static void hook(AppData* a, GtkNotebook* nb) {
    g_ptr_array_add(held, g_object_ref(nb));
    set_id(GTK_WIDGET(nb), "nb", ++made_nb);
    g_string_append_printf(events, "[hook %s %d]", id_of(GTK_WIDGET(nb)), a == app);
}

/* ------------------------------------------------------------------------- */

static void collect_notebooks(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_NOTEBOOK(w)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (!GTK_IS_NOTEBOOK(w) || GTK_IS_STACK(c)) collect_notebooks(c, out);
        else if (GTK_IS_NOTEBOOK(w)) collect_notebooks(c, out);
    }
}

/* Every notebook of the window (the preview's, the editor panel's, pages'),
 * then at times NULL */
static GtkNotebook* some_notebook(gboolean allow_null) {
    GPtrArray* all = g_ptr_array_new();
    collect_notebooks(overlay, all);
    gint n = (gint)all->len + (allow_null ? 1 : 0);
    gint k = n > 0 ? gtk_side_pick(n) : 0;
    GtkNotebook* nb = k < (gint)all->len ? g_ptr_array_index(all, k) : NULL;
    g_ptr_array_unref(all);
    return nb;
}

static EditorTab* some_tab(gboolean allow_null) {
    gint k = gtk_side_pick(n_tabs + (allow_null ? 1 : 0));
    return k < n_tabs ? tabs[k] : NULL;
}

/* A page: an editor tab's, another one made, at times NULL */
static GtkWidget* some_page(gboolean allow_null) {
    gint n = n_tabs + (gint)pages->len + (allow_null ? 1 : 0);
    gint k = gtk_side_pick(n);
    if (k < n_tabs) return tabs[k]->container;
    k -= n_tabs;
    return k < (gint)pages->len ? g_ptr_array_index(pages, k) : NULL;
}

static GtkWidget* page_new(gboolean movable) {
    GtkWidget* p = gtk_label_new("page");
    set_id(p, movable ? "mp" : "fp", ++made_page);
    gtk_label_set_text(GTK_LABEL(p), id_of(p));
    if (movable) editor_page_set_movable(p); /* the same key both sides */
    g_ptr_array_add(pages, g_object_ref_sink(p));
    return p;
}

static GtkWidget* label_new(GtkWidget* page) {
    gchar* t = g_strdup_printf("L%s", id_of(page));
    GtkWidget* l = gtk_label_new(t);
    g_object_set_data_full(G_OBJECT(l), ID_KEY, t, g_free);
    return l;
}

static EditorTab* tab_new(GtkNotebook* nb) {
    if (n_tabs >= MAX_TABS) return NULL;
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->container = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    set_id(t->container, "tab", ++made_page);
    t->buffer = gtk_text_buffer_new(NULL);
    t->view = gtk_text_view_new_with_buffer(t->buffer);
    gtk_box_append(GTK_BOX(t->container), t->view);
    g_object_ref_sink(t->container);
    t->tab_label = g_object_ref_sink(label_new(t->container));
    if (nb != NULL) {
        gint p = gtk_notebook_append_page(nb, t->container, t->tab_label);
        if (gtk_side_pick(5)) CALL(editor_page_set_draggable)(nb, t->container);
        gtk_notebook_set_current_page(nb, p);
        t->nb = GTK_WIDGET(nb);
    }
    tabs[n_tabs++] = t;
    if (gtk_side_pick(5)) app->editors = g_list_append(app->editors, t);
    return t;
}

/* ------------------------------------------------------------------------- */

static void dump_tree(GString* s, GtkWidget* w, gint depth) {
    for (gint i = 0; i < depth; i++) g_string_append(s, "  ");
    if (GTK_IS_NOTEBOOK(w)) {
        GtkNotebook* nb = GTK_NOTEBOOK(w);
        g_string_append_printf(s, "notebook %s name %s group %s vis %d cur %d scroll %d expand %d/%d:", id_of(w),
                               gtk_widget_get_name(w), gtk_notebook_get_group_name(nb) ? gtk_notebook_get_group_name(nb) : "-",
                               gtk_widget_get_visible(w), gtk_notebook_get_current_page(nb),
                               gtk_notebook_get_scrollable(nb), gtk_widget_get_hexpand(w), gtk_widget_get_vexpand(w));
        for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
            GtkWidget* p = gtk_notebook_get_nth_page(nb, i);
            GtkWidget* l = gtk_notebook_get_tab_label(nb, p);
            g_string_append_printf(s, " %s(%s r%d d%d)", id_of(p), l != NULL ? id_of(l) : "-",
                                   gtk_notebook_get_tab_reorderable(nb, p), gtk_notebook_get_tab_detachable(nb, p));
        }
        g_string_append_c(s, '\n');
        return;
    }
    if (GTK_IS_PANED(w)) {
        GtkPaned* p = GTK_PANED(w);
        g_string_append_printf(s, "paned %s %s vis %d rs %d%d sh %d%d expand %d/%d\n", id_of(w),
                               gtk_orientable_get_orientation(GTK_ORIENTABLE(w)) == GTK_ORIENTATION_HORIZONTAL ? "H" : "V",
                               gtk_widget_get_visible(w), gtk_paned_get_resize_start_child(p),
                               gtk_paned_get_resize_end_child(p), gtk_paned_get_shrink_start_child(p),
                               gtk_paned_get_shrink_end_child(p), gtk_widget_get_hexpand(w), gtk_widget_get_vexpand(w));
        GtkWidget* a = gtk_paned_get_start_child(p);
        GtkWidget* b = gtk_paned_get_end_child(p);
        if (a != NULL) dump_tree(s, a, depth + 1);
        else g_string_append(s, "  (no start)\n");
        if (b != NULL) dump_tree(s, b, depth + 1);
        else g_string_append(s, "  (no end)\n");
        return;
    }
    if (GTK_IS_BOX(w)) {
        g_string_append_printf(s, "box %s vis %d\n", id_of(w), gtk_widget_get_visible(w));
        for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
            dump_tree(s, c, depth + 1);
        }
        return;
    }
    g_string_append_printf(s, "%s %s vis %d\n", G_OBJECT_TYPE_NAME(w), id_of(w), gtk_widget_get_visible(w));
}

/* The named widget at or above w */
static const gchar* named(GtkWidget* w) {
    for (; w != NULL; w = gtk_widget_get_parent(w)) {
        const gchar* id = g_object_get_data(G_OBJECT(w), ID_KEY);
        if (id != NULL) return id;
        for (gint i = 0; i < n_tabs; i++) {
            if (tabs[i]->view == w) return "view";
        }
    }
    return "none";
}

static void state_dump(GString* s) {
    g_string_append_c(s, '\n');
    dump_tree(s, gtk_widget_get_first_child(overlay) != NULL ? gtk_overlay_get_child(GTK_OVERLAY(overlay)) : overlay, 0);
    g_string_append_printf(s, "app: editor_notebook %s last %s dedicated %d", id_of(app->editor_notebook),
                           tab_id(app->last_focused_editor), app->editor_dedicated);
    for (gint i = 0; i < app->num_workspaces; i++) {
        g_string_append_printf(s, " ws%d %d %d", i, app->workspaces[i].editor_dedicated, app->workspaces[i].files_vis);
    }
    g_string_append_printf(s, " held %d\n", app_layout_held(app));
    app_layout_release(app);
    for (gint i = 0; i < n_tabs; i++) {
        EditorTab* t = tabs[i];
        GtkWidget* parent = gtk_widget_get_parent(t->container);
        GtkWidget* holder = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK) : NULL;
        g_string_append_printf(s, "%s nb %s in %s listed %d\n", tab_id(t), id_of(t->nb), id_of(holder),
                               g_list_find(app->editors, t) != NULL);
    }
    for (guint i = 0; i < pages->len; i++) {
        GtkWidget* p = g_ptr_array_index(pages, i);
        GtkWidget* parent = gtk_widget_get_parent(p);
        g_string_append_printf(s, "%s parent %s;", id_of(p), parent != NULL ? named(parent) : "null");
    }
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
    gchar* f = NULL;
    if (focus != NULL) {
        for (gint i = 0; i < n_tabs && f == NULL; i++) {
            if (tabs[i]->view == focus) f = g_strdup_printf("view of %s", tab_id(tabs[i]));
        }
    }
    g_string_append_printf(s, "\nfocus %s events %s", f != NULL ? f : focus != NULL ? named(focus) : "null", events->str);
    g_free(f);
    g_string_truncate(events, 0);
}

static gchar* watch_state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    GString* saved = g_string_new(events->str);
    state_dump(s);
    g_string_assign(events, saved->str);
    g_string_free(saved, TRUE);
    return g_string_free(s, FALSE);
}

/* ------------------------------------------------------------------------- */
/* Tab drags                                                                 */
/* ------------------------------------------------------------------------- */

static void xdo(const gchar* const* args) {
    gtk_side_xdotool(win, args);
}

static void pointer_at(GtkWidget* widget, gdouble x, gdouble y) {
    gint wx = 0, wy = 0;
    if (!gtk_side_window_point(widget, x, y, &wx, &wy)) return;
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    const gchar* move[] = {"mousemove", "--window", "%w", "--", sx, sy, NULL};
    xdo(move);
    g_free(sx);
    g_free(sy);
}

/* A tab of a notebook pressed, dragged to a point of a notebook, Shift held
 * or not, dropped or cancelled */
static void drag_tab(GString* s) {
    GtkNotebook* src = some_notebook(FALSE);
    GtkNotebook* tgt = gtk_side_pick(4) == 0 ? src : some_notebook(FALSE);
    gint which = gtk_side_pick(100), kind = gtk_side_pick(5), a = gtk_side_pick(1000), b = gtk_side_pick(1000);
    gint end = gtk_side_pick(6); /* 0: Escape, 1: Shift held at the drop */
    if (src == NULL || tgt == NULL) return;
    if (src != tgt && gtk_side_pick(2)) end = 1; /* Shift more often between notebooks: the swap */
    g_string_append_printf(s, " drag %s (%d) to %s kind %d at %d,%d end %d", id_of(GTK_WIDGET(src)), which,
                           id_of(GTK_WIDGET(tgt)), kind, a, b, end);
    gint n = gtk_notebook_get_n_pages(src);
    if (n == 0) return;
    GtkWidget* page = gtk_notebook_get_nth_page(src, which % n);
    GtkWidget* tab = gtk_notebook_get_tab_label(src, page);
    if (tab == NULL || !gtk_widget_get_mapped(tab) || !gtk_widget_get_mapped(GTK_WIDGET(tgt))) return;
    g_string_append_printf(s, " tab %s", id_of(page));
    pointer_at(tab, gtk_widget_get_width(tab) / 2.0, gtk_widget_get_height(tab) / 2.0);
    gtk_side_wait(win, 40);
    const gchar* down[] = {"mousedown", "1", NULL};
    xdo(down);
    gtk_side_wait(win, 40);
    const gchar* away[] = {"mousemove_relative", "--", "0", "40", NULL};
    xdo(away);
    gtk_side_wait(win, 60);
    xdo(away);
    gtk_side_wait(win, 60);
    gdouble w = gtk_widget_get_width(GTK_WIDGET(tgt)), h = gtk_widget_get_height(GTK_WIDGET(tgt)), x, y;
    switch (kind) {
    case 0: x = a * w / 1000.0; y = 6 + b % 14; break;
    case 1: x = w * (0.3 + a * 0.4 / 1000.0); y = h * (0.35 + b * 0.4 / 1000.0); break;
    case 2: x = a % 2 ? w - 4 - b % 20 : 4 + b % 20; y = h / 2.0; break;
    case 3: x = w / 2.0; y = a % 2 ? h - 4 - b % 20 : 40 + b % 20; break;
    default: x = a * w / 1000.0; y = b * h / 1000.0; break;
    }
    pointer_at(GTK_WIDGET(tgt), x, y);
    gtk_side_wait(win, 80);
    const gchar* nudge[] = {"mousemove_relative", "--", "1", "1", NULL};
    xdo(nudge);
    gtk_side_wait(win, 100);
    if (end == 0) {
        const gchar* esc[] = {"key", "Escape", NULL};
        xdo(esc);
        gtk_side_wait(win, 100);
        const gchar* up[] = {"mouseup", "1", NULL};
        xdo(up);
    } else {
        if (end == 1) {
            const gchar* shift[] = {"keydown", "shift", NULL};
            xdo(shift);
            gtk_side_wait(win, 120);
        }
        const gchar* up[] = {"mouseup", "1", NULL};
        xdo(up);
        gtk_side_wait(win, 100);
        if (end == 1) {
            const gchar* unshift[] = {"keyup", "shift", NULL};
            xdo(unshift);
        }
    }
    gtk_side_wait(win, 200);
    const gchar* corner[] = {"mousemove", "--window", "%w", "1", "1", NULL};
    xdo(corner);
    gtk_side_wait(win, 40);
}

/* ------------------------------------------------------------------------- */

static void world_new(void) {
    app = g_new0(AppData, 1);
    app->num_workspaces = 1 + gtk_side_pick(2);
    app->current_ws = gtk_side_pick(4) == 0 ? -1 : gtk_side_pick(app->num_workspaces);
    for (gint i = 0; i < app->num_workspaces; i++) app->workspaces[i].editor_first = gtk_side_pick(3) == 0;
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 500 + gtk_side_pick(400), 300 + gtk_side_pick(300));
    app->window = GTK_WINDOW(win);
    overlay = gtk_overlay_new();
    GtkWidget* root = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    set_id(root, "root", 0);
    gtk_overlay_set_child(GTK_OVERLAY(overlay), root);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    set_id(app->left_vbox, "left", 0);
    gtk_box_append(GTK_BOX(app->left_vbox), gtk_label_new("files"));
    app->tree_view = gtk_button_new_with_label("tree");
    set_id(app->tree_view, "tree", 0);
    gtk_box_append(GTK_BOX(app->left_vbox), app->tree_view);
    gtk_box_append(GTK_BOX(root), app->left_vbox);
    app->editor_paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    set_id(app->editor_paned, "edpaned", 0);
    gtk_widget_set_hexpand(app->editor_paned, TRUE);
    gtk_box_append(GTK_BOX(root), app->editor_paned);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    set_id(app->viewer_box, "viewer", 0);
    app->notebook = gtk_notebook_new();
    set_id(app->notebook, "preview", 0);
    gtk_widget_set_vexpand(app->notebook, TRUE);
    gtk_notebook_set_group_name(GTK_NOTEBOOK(app->notebook), gtk_side_pick(3) ? "editor-tabs" : "other");
    GtkWidget* first = gtk_label_new("preview page");
    set_id(first, "pv", 0);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), first, NULL);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    set_id(app->editor_box, "edbox", 0);
    gtk_widget_set_hexpand(app->editor_box, TRUE);
    gboolean swapped = app->current_ws >= 0 && app->workspaces[app->current_ws].editor_first;
    gtk_paned_set_start_child(GTK_PANED(app->editor_paned), swapped ? app->editor_box : app->viewer_box);
    gtk_paned_set_end_child(GTK_PANED(app->editor_paned), swapped ? app->viewer_box : app->editor_box);
    app->term_scroll = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    set_id(app->term_scroll, "terms", 0);
    GtkWidget* term_nb = gtk_notebook_new();
    set_id(term_nb, "termnb", 0);
    gtk_notebook_set_group_name(GTK_NOTEBOOK(term_nb), "editor-tabs");
    gtk_box_append(GTK_BOX(app->term_scroll), term_nb);
    gtk_box_append(GTK_BOX(root), app->term_scroll);
    gtk_window_set_child(GTK_WINDOW(win), overlay);
    if (gtk_side_pick(3) == 0) {
        git_tab_init(app);
        GtkWidget* g = git_tab_page(app);
        if (g != NULL) set_id(g, "git", 0);
    }
    held = g_ptr_array_new_with_free_func(g_object_unref);
    g_ptr_array_add(held, g_object_ref(term_nb)); /* kept too when cleaned up */
    CALL(editor_set_notebook_hook)(hook);
    CALL(editor_notebook_enable_tab_drop)(app, app->notebook);
    pages = g_ptr_array_new_with_free_func(g_object_unref);
    n_tabs = 0;
    made_nb = made_page = lazy = 0;
    current = NULL;
    /* Tabs and pages: in the preview, in editor notebooks */
    gint n_ed = gtk_side_pick(3);
    GtkWidget* nbs[3] = {NULL, NULL, NULL};
    for (gint i = 0; i < n_ed; i++) {
        if (i == 0) {
            nbs[0] = CALL(editor_notebook_new)(app);
            gtk_box_append(GTK_BOX(app->editor_box), nbs[0]);
            if (gtk_side_pick(2)) app->editor_notebook = nbs[0];
        } else {
            nbs[i] = CALL(editor_split_notebook)(app, GTK_NOTEBOOK(nbs[gtk_side_pick(i)]), 1 + gtk_side_pick(4));
        }
    }
    gint n = 1 + gtk_side_pick(4);
    for (gint i = 0; i < n; i++) {
        gint where = gtk_side_pick(n_ed + 1);
        tab_new(GTK_NOTEBOOK(where == n_ed ? app->notebook : nbs[where]));
    }
    gint m = gtk_side_pick(4);
    for (gint i = 0; i < m; i++) {
        gint where = gtk_side_pick(n_ed + 2);
        GtkWidget* p = page_new(gtk_side_pick(4) != 0);
        GtkWidget* nb = where == n_ed ? app->notebook : where == n_ed + 1 ? term_nb : nbs[where];
        gtk_notebook_append_page(GTK_NOTEBOOK(nb), p, label_new(p));
        if (gtk_side_pick(4)) CALL(editor_page_set_draggable)(GTK_NOTEBOOK(nb), p);
    }
    if (gtk_side_pick(3) == 0) gtk_widget_set_visible(app->left_vbox, FALSE);
    if (gtk_side_pick(3) == 0) gtk_widget_set_visible(app->term_scroll, FALSE);
    CALL(editor_update_panel_visibilities)(app);
    gtk_window_present(GTK_WINDOW(win));
    gtk_side_wait(win, 150);
    const gchar* focus[] = {"windowfocus", "--sync", "%w", NULL};
    gtk_side_xdotool(win, focus);
    gtk_side_wait(win, 30);
    gtk_side_set_state(watch_state, NULL);
}

static void world_free(void) {
    gtk_side_set_state(NULL, NULL);
    g_clear_pointer(&app->editors, g_list_free);
    app->last_focused_editor = NULL;
    gtk_window_destroy(GTK_WINDOW(win));
    gtk_side_wait(NULL, 30);
    for (gint i = 0; i < n_tabs; i++) {
        g_object_unref(tabs[i]->container);
        g_object_unref(tabs[i]->tab_label);
        /* the tab leaks: an idle may still hold the notebook */
    }
    n_tabs = 0;
    g_ptr_array_unref(pages);
    g_ptr_array_unref(held);
    /* app leaks: handlers may still point at it */
}

static const gchar* const DIRS[] = {"right", "left", "up", "down"};

static void step(GString* s) {
    gint what = gtk_side_pick(30);
    g_string_append_printf(s, "op %d", what);
    if (what == 0 || what == 1) {
        EditorTab* t = some_tab(TRUE);
        GtkNotebook* nb = some_notebook(TRUE);
        gint pos = gtk_side_pick(5) - 1;
        gboolean cleanup = gtk_side_pick(2);
        CALL(editor_move_tab_to)(gtk_side_pick(20) ? app : NULL, t, nb, pos, cleanup);
        g_string_append_printf(s, " move_tab_to %s %s %d %d", tab_id(t), id_of(GTK_WIDGET(nb)), pos, cleanup);
    } else if (what == 2) {
        current = some_tab(TRUE);
        EditorTab* t = some_tab(TRUE);
        CALL(editor_move_tab_dedicated)(gtk_side_pick(20) ? app : NULL, t);
        g_string_append_printf(s, " dedicated %s", tab_id(t));
    } else if (what == 3 || what == 4) {
        current = some_tab(TRUE);
        EditorTab* t = some_tab(TRUE);
        gint d = gtk_side_pick(4);
        CALL(editor_move_tab_direction)(gtk_side_pick(20) ? app : NULL, t, d);
        g_string_append_printf(s, " direction %s %s", tab_id(t), DIRS[d]);
    } else if (what == 5) {
        GtkNotebook* nb = some_notebook(FALSE);
        if (nb == NULL || nb == GTK_NOTEBOOK(app->notebook)) return;
        gint side = gtk_side_pick(5);
        GtkWidget* r = gtk_side_pick(2) ? CALL(editor_split_notebook)(app, nb, side)
                                        : CALL(editor_notebook_split)(app, nb, side % 2);
        g_string_append_printf(s, " split %s %d -> %s", id_of(GTK_WIDGET(nb)), side, id_of(r));
    } else if (what == 6) {
        CALL(editor_remove_empty_notebooks)(app);
        g_string_append(s, " remove_empty");
    } else if (what == 7) {
        GtkNotebook* nb = some_notebook(TRUE);
        g_string_append_printf(s, " cleanup %s", id_of(GTK_WIDGET(nb))); /* named before: it may go */
        CALL(editor_cleanup_notebook)(gtk_side_pick(20) ? app : NULL, GTK_WIDGET(nb));
    } else if (what == 8) {
        /* the other panels and the workspace switch */
        gint k = gtk_side_pick(6);
        if (k == 0) gtk_widget_set_visible(app->left_vbox, !gtk_widget_get_visible(app->left_vbox));
        if (k == 1) gtk_widget_set_visible(app->viewer_box, !gtk_widget_get_visible(app->viewer_box));
        if (k == 2) gtk_widget_set_visible(app->term_scroll, !gtk_widget_get_visible(app->term_scroll));
        if (k == 3) app->switching_ws = !app->switching_ws;
        if (k == 4) app->current_ws = gtk_side_pick(app->num_workspaces + 1) - (gtk_side_pick(2) ? 1 : 0);
        CALL(editor_update_panel_visibilities)(gtk_side_pick(20) ? app : NULL);
        g_string_append_printf(s, " panels %d", k);
    } else if (what == 9) {
        GtkWidget* p = some_page(TRUE);
        GtkNotebook* nb = some_notebook(TRUE);
        gint index = gtk_side_pick(5) - 1;
        CALL(editor_move_page_to)(gtk_side_pick(20) ? app : NULL, p, nb, index);
        g_string_append_printf(s, " move_page_to %s %s %d", id_of(p), id_of(GTK_WIDGET(nb)), index);
    } else if (what == 10) {
        gint k = gtk_side_pick(3);
        GtkWidget* p = gtk_side_pick(10) ? page_new(gtk_side_pick(2)) : NULL;
        GtkWidget* l = p != NULL && gtk_side_pick(8) ? label_new(p) : NULL;
        AppData* a = gtk_side_pick(20) ? app : NULL;
        if (k == 0) {
            GtkNotebook* nb = some_notebook(TRUE);
            CALL(editor_add_page_to)(a, nb, p, l);
            g_string_append_printf(s, " add_page_to %s", id_of(GTK_WIDGET(nb)));
        } else if (k == 1) {
            CALL(editor_add_page)(a, p, l);
            g_string_append(s, " add_page");
        } else {
            CALL(editor_add_page_like_file)(a, p, l);
            g_string_append(s, " add_page_like_file");
        }
        g_string_append_printf(s, " %s", id_of(p));
    } else if (what == 11) {
        gboolean d = gtk_side_pick(2);
        CALL(editor_move_other_pages)(gtk_side_pick(20) ? app : NULL, d);
        g_string_append_printf(s, " other_pages %d", d);
    } else if (what == 12) {
        gboolean r = CALL(editor_has_dockable_tabs)(gtk_side_pick(20) ? app : NULL);
        g_string_append_printf(s, " dockable -> %d", r);
    } else if (what == 13 || what == 14) {
        GtkWidget* p = some_page(TRUE);
        gint d = gtk_side_pick(4);
        gboolean r = CALL(editor_move_page_direction)(gtk_side_pick(20) ? app : NULL, p, d);
        g_string_append_printf(s, " page_direction %s %s -> %d", id_of(p), DIRS[d], r);
    } else if (what == 15) {
        GtkWidget* p = some_page(TRUE);
        CALL(editor_remove_page)(gtk_side_pick(20) ? app : NULL, p);
        g_string_append_printf(s, " remove_page %s", id_of(p));
    } else if (what == 16) {
        /* the queries */
        EditorTab* t = some_tab(TRUE);
        GtkNotebook* nb = some_notebook(FALSE);
        GtkWidget* p = some_page(FALSE);
        gint d = gtk_side_pick(4);
        g_string_append_printf(s, " target %s", id_of(GTK_WIDGET(CALL(editor_target_notebook)(gtk_side_pick(20) ? app : NULL))));
        g_string_append_printf(s, " tab_nb %s %s", tab_id(t), id_of(GTK_WIDGET(CALL(editor_tab_notebook)(app, t))));
        if (nb != NULL) {
            g_string_append_printf(s, " neighbor %s %s %s", id_of(GTK_WIDGET(nb)), DIRS[d],
                                   id_of(CALL(editor_neighbor_notebook)(app, nb, d)));
        }
        if (p != NULL) g_string_append_printf(s, " of_page %s %s", id_of(p), id_of(GTK_WIDGET(CALL(editor_notebook_of_page)(p))));
        GPtrArray* all = CALL(editor_get_all_notebooks)(gtk_side_pick(20) ? app : NULL);
        g_string_append(s, " all");
        for (guint i = 0; i < all->len; i++) g_string_append_printf(s, " %s", id_of(g_ptr_array_index(all, i)));
        g_ptr_array_unref(all);
    } else if (what == 17) {
        /* the page data */
        GtkWidget* p = some_page(FALSE);
        if (p == NULL) return;
        static const gchar* const FILES[] = {"/a/b.c", "", "x y", NULL};
        static const gchar* const KEYS[] = {"problems", "references", NULL};
        gint k = gtk_side_pick(4);
        if (k == 0) CALL(editor_page_set_movable)(p);
        if (k == 1) CALL(editor_page_set_file)(p, FILES[gtk_side_pick(4)]);
        if (k == 2) CALL(editor_page_set_layout_key)(p, KEYS[gtk_side_pick(3)]);
        const gchar* file = CALL(editor_page_file)(gtk_side_pick(10) ? p : NULL);
        const gchar* key = CALL(editor_page_layout_key)(gtk_side_pick(10) ? p : NULL);
        g_string_append_printf(s, " data %s %d file %s key %s movable %d %d", id_of(p), k, file ? file : "(null)",
                               key ? key : "(null)", CALL(editor_page_is_movable)(p), CALL(editor_page_is_movable)(NULL));
    } else if (what == 18) {
        GtkNotebook* nb = some_notebook(FALSE);
        gboolean was = gtk_side_pick(2);
        if (nb == NULL) return;
        if (gtk_side_pick(2) && gtk_notebook_get_n_pages(nb) > 0) {
            gtk_notebook_set_current_page(nb, gtk_side_pick(gtk_notebook_get_n_pages(nb)));
        }
        CALL(editor_after_current_removed)(app, nb, was);
        g_string_append_printf(s, " after_removed %s %d", id_of(GTK_WIDGET(nb)), was);
    } else if (what == 19) {
        /* a page reordered (the page-reordered handler), at times a tab's
         * notebook wrong before */
        GtkNotebook* nb = some_notebook(FALSE);
        if (nb == NULL || gtk_notebook_get_n_pages(nb) == 0) return;
        if (gtk_side_pick(2)) {
            EditorTab* t = some_tab(FALSE);
            if (t != NULL) t->nb = gtk_side_pick(2) ? NULL : app->notebook;
        }
        gint n = gtk_notebook_get_n_pages(nb);
        GtkWidget* p = gtk_notebook_get_nth_page(nb, gtk_side_pick(n));
        gint to = gtk_side_pick(n + 1) - 1;
        if (gtk_side_pick(3)) {
            gtk_notebook_reorder_child(nb, p, to);
        } else {
            CALL(on_notebook_page_reordered)(nb, p, (guint)MAX(to, 0), gtk_side_pick(10) ? app : NULL);
        }
        g_string_append_printf(s, " reorder %s %s %d", id_of(GTK_WIDGET(nb)), id_of(p), to);
    } else if (what == 20) {
        /* the state the module reads */
        gint k = gtk_side_pick(5);
        if (k == 0) app->last_focused_editor = some_tab(TRUE);
        if (k == 1) app->editor_notebook = GTK_WIDGET(some_notebook(TRUE));
        if (k == 2) {
            EditorTab* t = some_tab(FALSE);
            if (t != NULL && g_list_find(app->editors, t) != NULL) app->editors = g_list_remove(app->editors, t);
            else if (t != NULL) app->editors = g_list_append(app->editors, t);
        }
        if (k == 3) tab_new(some_notebook(TRUE));
        if (k == 4) {
            gint ws = app->current_ws;
            if (ws >= 0 && ws < app->num_workspaces) app->workspaces[ws].editor_first = !app->workspaces[ws].editor_first;
        }
        g_string_append_printf(s, " app state %d", k);
    } else if (what == 21) {
        /* without the hook, then with it again; the notebook made kept
         * (held) unless put in the panel */
        gboolean on = gtk_side_pick(3) != 0;
        CALL(editor_set_notebook_hook)(on ? hook : NULL);
        GtkWidget* nb = CALL(editor_notebook_new)(app);
        g_object_ref_sink(nb);
        CALL(editor_set_notebook_hook)(hook);
        g_string_append_printf(s, " notebook_new hook %d -> %s", on, id_of(nb));
        if (!on) g_ptr_array_add(held, g_object_ref(nb));
        if (gtk_side_pick(2)) {
            gtk_box_append(GTK_BOX(app->editor_box), nb);
        }
        g_object_unref(nb);
        /* NULL arguments */
        CALL(editor_notebook_enable_tab_drop)(NULL, nb);
        CALL(editor_notebook_enable_tab_drop)(app, NULL);
    } else if (what == 22) {
        /* the drag of a page ended: through the drag-done function only
         * by a cancelled drag; a drop meanwhile */
        GtkNotebook* nb = some_notebook(FALSE);
        GtkWidget* p = some_page(FALSE);
        if (nb == NULL || p == NULL) return;
        GtkNotebook* from = CALL(editor_notebook_of_page)(p);
        if (from == NULL) return;
        g_object_ref(p);
        GtkWidget* l = gtk_notebook_get_tab_label(from, p);
        if (l != NULL) g_object_ref(l);
        gtk_notebook_remove_page(from, gtk_notebook_page_num(from, p));
        gtk_notebook_append_page(nb, p, l);
        if (l != NULL) g_object_unref(l);
        g_object_unref(p);
        g_string_append_printf(s, " raw move %s %s", id_of(p), id_of(GTK_WIDGET(nb)));
    } else {
        drag_tab(s);
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        world_new();
        GString* s = g_string_new(NULL);
        g_string_append(s, "start");
        state_dump(s);
        gchar* label = g_strdup_printf("round %u start", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 6 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            step(s);
            gtk_side_settle(win);
            state_dump(s);
            label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        world_free();
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_notebooks", run);
}

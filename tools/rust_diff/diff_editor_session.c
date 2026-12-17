/* Differential test of editor_session (tools/rust_difftest.sh
 * src/editor/editor_session.c), on the frame of gtk_side.h.
 *
 * The editor and page modules it calls are wrapped (still C) by fakes over
 * a small world of widgets: a page's file, browser address and Canvas
 * folder are object data; editor_open_file() opens an editor tab (a box
 * page) in the preview notebook and brings it to the front, except for a
 * .bin file (not editable) or a .ipynb file (a file page, as Jupyter);
 * editor_find_tab(),
 * editor_move_tab_to(), editor_add_view() (a second view, at times none),
 * editor_notebook_split() (a GtkPaned, at times refused),
 * editor_notebook_new(), editor_get_all_notebooks(),
 * editor_move_page_to(), browser_open_in() (an address with "fail":
 * none), browser_available() (yes or no for the round),
 * canvas_view_open(), terminal_add_tab() (a real VteTerminal),
 * terminal_workspace_preview_tab_count(), editor_view_watch_scroll() and
 * editor_remove_empty_notebooks() log their calls. A page hook takes .mp4
 * files (or none is set).
 *
 * Each round: files on disk (C, Markdown, text, a .bin, a .ipynb, an
 * .mp4, a Canvas folder; one path missing). A world in a window: the
 * preview notebook (the preview page, editor tabs, browser, Canvas,
 * Jupyter and video pages, terminals, a page of nothing), the dedicated
 * panel (none, empty, a notebook or splits of notebooks, their positions
 * set), the last focused tab; at times a second workspace set aside (its
 * editors, some in the preview notebook, an empty slot in their list, the
 * focus left on one of them, its set-aside pages, terminals and panel; or
 * nothing saved in its preview). editor_session_capture() of a random workspace (-1, the
 * current one, the other, one past the end, NULL app), the texts at times
 * damaged (a tab index past the files, a tool tab, the trees dropped or
 * made garbage), then editor_session_restore() in a new world (with or
 * without a panel box, NULL app or files), then a capture of it. Compared:
 * the files, the trees, the restored world (pages of every notebook, their
 * current page, splits and their saved share, the editors' notebooks, the
 * last focused tab), the calls; every message logged.
 *
 * Build: EXTRA_LDFLAGS with -Wl,--wrap= of each function above
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_session.h"
#include "canvas/canvas_view.h"
#include "editor/editor.h"
#include "editor/editor_view.h"
#include "preview/browser.h"
#include "terminal/terminal.h"
#include "gtk_side.h"

void c_editor_session_capture(AppData* app, gint ws, GPtrArray* files, gchar** preview_tabs, gchar** editor_tabs);
void c_editor_session_restore(AppData* app, const gchar* const* files, const gchar* preview_tabs,
                              const gchar* editor_tabs);
void c_editor_session_set_page_hook(EditorSessionPageHook hook);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;
static gchar* root; /* the round's folder, "$D" in the records */
static gboolean web_ok;
static GPtrArray* tabs; /* EditorTab* made by the round (freed after it) */

/* path with the round's folder as "$D" */
static gchar* rel(const gchar* path) {
    if (path == NULL) return g_strdup("(null)");
    if (root != NULL && g_str_has_prefix(path, root)) return g_strconcat("$D", path + strlen(root), NULL);
    return g_strdup(path);
}

static void log_path(const gchar* what, const gchar* path) {
    gchar* r = rel(path);
    g_string_append_printf(calls, "[%s %s]", what, r);
    g_free(r);
}

/* ------------------------------------------------------------------------- */
/* Pages                                                                     */
/* ------------------------------------------------------------------------- */

static GtkWidget* page_new(const gchar* key, const gchar* value) {
    GtkWidget* page = gtk_label_new(value);
    if (key != NULL) g_object_set_data_full(G_OBJECT(page), key, g_strdup(value), g_free);
    return page;
}

static void append(GtkNotebook* nb, GtkWidget* page) {
    gtk_notebook_append_page(nb, page, NULL);
}

static EditorTab* tab_new(AppData* app, const gchar* path, GtkNotebook* nb) {
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->path = g_strdup(path);
    t->name = path != NULL ? g_path_get_basename(path) : g_strdup("*scratch*");
    t->container = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(t->container), gtk_label_new(t->name));
    t->nb = GTK_WIDGET(nb);
    if (nb != NULL) append(nb, t->container);
    g_ptr_array_add(tabs, t);
    return t;
}

const gchar* __wrap_editor_page_file(GtkWidget* page);
const gchar* __wrap_editor_page_file(GtkWidget* page) {
    return g_object_get_data(G_OBJECT(page), "file");
}

const gchar* __wrap_browser_page_uri(GtkWidget* page);
const gchar* __wrap_browser_page_uri(GtkWidget* page) {
    return g_object_get_data(G_OBJECT(page), "uri");
}

const gchar* __wrap_canvas_view_page_dir(GtkWidget* page);
const gchar* __wrap_canvas_view_page_dir(GtkWidget* page) {
    return g_object_get_data(G_OBJECT(page), "dir");
}

static guint ws_terms[MAX_VIRTUAL_LAYOUTS];
static AppData* world_app;

guint __wrap_terminal_workspace_preview_tab_count(const VirtualLayout* ws);
guint __wrap_terminal_workspace_preview_tab_count(const VirtualLayout* ws) {
    gint i = (gint)(ws - world_app->workspaces);
    g_string_append_printf(calls, "[terms of %d]", i);
    return ws_terms[i];
}

EditorTab* __wrap_editor_find_tab(AppData* app, const gchar* path);
EditorTab* __wrap_editor_find_tab(AppData* app, const gchar* path) {
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (g_strcmp0(t->path, path) == 0) return t;
    }
    return NULL;
}

void __wrap_editor_open_file(AppData* app, const gchar* name, const gchar* full);
void __wrap_editor_open_file(AppData* app, const gchar* name, const gchar* full) {
    log_path("open", full);
    g_string_append_printf(calls, "[name %s]", name);
    if (g_str_has_suffix(full, ".bin")) return;
    if (g_str_has_suffix(full, ".ipynb")) {
        append(GTK_NOTEBOOK(app->notebook), page_new("file", full));
        return;
    }
    EditorTab* t = tab_new(app, full, GTK_NOTEBOOK(app->notebook));
    app->editors = g_list_append(app->editors, t);
    /* As the editor does: the new tab comes to the front */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook),
                                  gtk_notebook_page_num(GTK_NOTEBOOK(app->notebook), t->container));
}

void __wrap_editor_move_tab_to(AppData* app, EditorTab* tab, GtkNotebook* new_nb, gint target_pos, gboolean focus);
void __wrap_editor_move_tab_to(AppData* app, EditorTab* tab, GtkNotebook* new_nb, gint target_pos, gboolean focus) {
    (void)app;
    log_path("move_tab", tab->path);
    g_string_append_printf(calls, "[pos %d focus %d]", target_pos, focus);
    g_object_ref(tab->container);
    GtkNotebook* old = GTK_NOTEBOOK(tab->nb);
    gtk_notebook_remove_page(old, gtk_notebook_page_num(old, tab->container));
    gtk_notebook_insert_page(new_nb, tab->container, NULL, target_pos);
    g_object_unref(tab->container);
    tab->nb = GTK_WIDGET(new_nb);
}

void __wrap_editor_view_watch_scroll(EditorTab* tab, gboolean follow_cursor);
void __wrap_editor_view_watch_scroll(EditorTab* tab, gboolean follow_cursor) {
    log_path("watch_scroll", tab->path);
    g_string_append_printf(calls, "[follow %d]", follow_cursor);
}

EditorTab* __wrap_editor_add_view(AppData* app, EditorTab* tab, GtkNotebook* nb);
EditorTab* __wrap_editor_add_view(AppData* app, EditorTab* tab, GtkNotebook* nb) {
    log_path("add_view", tab->path);
    if (g_str_has_suffix(tab->path, ".txt")) return NULL; /* at times none */
    EditorTab* t = tab_new(app, tab->path, nb);
    app->editors = g_list_append(app->editors, t);
    return t;
}

static gint notebooks_made;

GtkWidget* __wrap_editor_notebook_new(AppData* app);
GtkWidget* __wrap_editor_notebook_new(AppData* app) {
    (void)app;
    g_string_append(calls, "[notebook_new]");
    GtkWidget* nb = gtk_notebook_new();
    g_object_set_data(G_OBJECT(nb), "nb-id", GINT_TO_POINTER(++notebooks_made));
    return nb;
}

static gboolean split_ok;

GtkWidget* __wrap_editor_notebook_split(AppData* app, GtkNotebook* nb, gboolean vertical);
GtkWidget* __wrap_editor_notebook_split(AppData* app, GtkNotebook* nb, gboolean vertical) {
    g_string_append_printf(calls, "[split %d]", vertical);
    if (!split_ok) return NULL;
    GtkWidget* parent = gtk_widget_get_parent(GTK_WIDGET(nb));
    GtkWidget* paned = gtk_paned_new(vertical ? GTK_ORIENTATION_VERTICAL : GTK_ORIENTATION_HORIZONTAL);
    GtkWidget* second = __wrap_editor_notebook_new(app);
    g_object_ref(nb);
    if (GTK_IS_PANED(parent)) {
        gboolean start = gtk_paned_get_start_child(GTK_PANED(parent)) == GTK_WIDGET(nb);
        if (start) gtk_paned_set_start_child(GTK_PANED(parent), paned);
        else gtk_paned_set_end_child(GTK_PANED(parent), paned);
    } else {
        gtk_box_remove(GTK_BOX(parent), GTK_WIDGET(nb));
        gtk_box_append(GTK_BOX(parent), paned);
    }
    gtk_paned_set_start_child(GTK_PANED(paned), GTK_WIDGET(nb));
    gtk_paned_set_end_child(GTK_PANED(paned), second);
    g_object_unref(nb);
    return second;
}

static void collect_notebooks(GtkWidget* w, GPtrArray* out) {
    if (w == NULL) return;
    if (GTK_IS_NOTEBOOK(w)) {
        g_ptr_array_add(out, w);
        return;
    }
    if (GTK_IS_PANED(w)) {
        collect_notebooks(gtk_paned_get_start_child(GTK_PANED(w)), out);
        collect_notebooks(gtk_paned_get_end_child(GTK_PANED(w)), out);
    }
}

GPtrArray* __wrap_editor_get_all_notebooks(AppData* app);
GPtrArray* __wrap_editor_get_all_notebooks(AppData* app) {
    GPtrArray* out = g_ptr_array_new();
    if (app->editor_box != NULL) collect_notebooks(gtk_widget_get_first_child(app->editor_box), out);
    return out;
}

void __wrap_editor_remove_empty_notebooks(AppData* app);
void __wrap_editor_remove_empty_notebooks(AppData* app) {
    (void)app;
    g_string_append(calls, "[remove_empty]");
}

void __wrap_editor_move_page_to(AppData* app, GtkWidget* child, GtkNotebook* to, gint index);
void __wrap_editor_move_page_to(AppData* app, GtkWidget* child, GtkNotebook* to, gint index) {
    (void)app;
    g_string_append_printf(calls, "[move_page %s %d]", gtk_label_get_text(GTK_LABEL(child)), index);
    GtkNotebook* from = GTK_NOTEBOOK(gtk_widget_get_ancestor(gtk_widget_get_parent(child), GTK_TYPE_NOTEBOOK));
    g_object_ref(child);
    gtk_notebook_remove_page(from, gtk_notebook_page_num(from, child));
    gtk_notebook_insert_page(to, child, NULL, index);
    g_object_unref(child);
}

gboolean __wrap_browser_available(void);
gboolean __wrap_browser_available(void) {
    return web_ok;
}

GtkWidget* __wrap_browser_open_in(AppData* app, const gchar* uri, GtkNotebook* nb);
GtkWidget* __wrap_browser_open_in(AppData* app, const gchar* uri, GtkNotebook* nb) {
    (void)app;
    g_string_append_printf(calls, "[browser %s]", uri);
    if (strstr(uri, "fail") != NULL) return NULL;
    GtkWidget* page = page_new("uri", uri);
    append(nb, page);
    return page;
}

GtkWidget* __wrap_canvas_view_open(AppData* app, const gchar* dir, const gchar* title);
GtkWidget* __wrap_canvas_view_open(AppData* app, const gchar* dir, const gchar* title) {
    log_path("canvas", dir);
    g_string_append_printf(calls, "[title %s]", title);
    GtkWidget* page = page_new("dir", dir);
    append(GTK_NOTEBOOK(app->notebook), page);
    return page;
}

GtkWidget* __wrap_terminal_add_tab(AppData* app, GtkNotebook* nb);
GtkWidget* __wrap_terminal_add_tab(AppData* app, GtkNotebook* nb) {
    (void)app;
    g_string_append(calls, "[terminal]");
#ifdef HAVE_VTE
    GtkWidget* vte = vte_terminal_new();
#else
    GtkWidget* vte = gtk_label_new("term");
#endif
    append(nb, vte);
    return vte;
}

static GtkWidget* video_hook(AppData* app, const gchar* path, GtkNotebook* nb) {
    (void)app;
    log_path("hook", path);
    if (!g_str_has_suffix(path, ".mp4")) return NULL;
    GtkWidget* page = page_new("file", path);
    append(nb, page);
    return page;
}

/* ------------------------------------------------------------------------- */
/* Worlds                                                                    */
/* ------------------------------------------------------------------------- */

static const gchar* const NAMES[] = {"a.c", "b.md", "c.txt", "d.bin", "e.ipynb", "f.mp4", "g.canvas", "missing.c"};
static const gchar* const URIS[] = {"https://example.org/x", "http://fail.example/y", "file:///tmp/z"};

static gchar* file_of(gint i) {
    return g_build_filename(root, NAMES[i], NULL);
}

/* A random page for nb: an editor tab (added to *editors), a browser, Canvas,
 * Jupyter or video page, a terminal, a page of nothing */
static void random_page(AppData* app, GtkNotebook* nb, GList** editors) {
    gint what = gtk_side_pick(10);
    if (what < 5) {
        gchar* path = gtk_side_pick(8) == 0 ? NULL : gtk_side_pick(10) == 0 ? g_strdup("relative.c") : file_of(gtk_side_pick(4));
        EditorTab* t = tab_new(app, path, nb);
        *editors = g_list_append(*editors, t);
        g_free(path);
    } else if (what == 5) {
        append(nb, page_new("uri", GTK_SIDE_SOME(URIS)));
    } else if (what == 6) {
        gchar* d = file_of(6);
        append(nb, page_new("dir", d));
        g_free(d);
    } else if (what == 7) {
        gchar* f = file_of(gtk_side_pick(2) ? 4 : 5);
        append(nb, page_new("file", f));
        g_free(f);
#ifdef HAVE_VTE
    } else if (what == 8) {
        append(nb, vte_terminal_new());
#endif
    } else {
        append(nb, page_new(NULL, "nothing"));
    }
}

static GtkWidget* random_notebook(AppData* app, GList** editors) {
    GtkWidget* nb = gtk_notebook_new();
    gint n = gtk_side_pick(4);
    for (gint i = 0; i < n; i++) random_page(app, GTK_NOTEBOOK(nb), editors);
    if (n > 0) gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), gtk_side_pick(n));
    return nb;
}

/* A notebook or a split of two trees */
static GtkWidget* random_tree(AppData* app, GList** editors, gint depth) {
    if (depth >= 2 || gtk_side_pick(3) > 0) return random_notebook(app, editors);
    GtkWidget* paned = gtk_paned_new(gtk_side_pick(2) ? GTK_ORIENTATION_VERTICAL : GTK_ORIENTATION_HORIZONTAL);
    gtk_paned_set_start_child(GTK_PANED(paned), random_tree(app, editors, depth + 1));
    gtk_paned_set_end_child(GTK_PANED(paned), random_tree(app, editors, depth + 1));
    gtk_paned_set_position(GTK_PANED(paned), 40 + gtk_side_pick(200));
    if (gtk_side_pick(3) == 0) {
        gdouble* frac = g_new(gdouble, 1);
        *frac = 0.25 * (1 + gtk_side_pick(3));
        g_object_set_data_full(G_OBJECT(paned), "term-paned-frac", frac, g_free);
    }
    return paned;
}

static AppData* world_new(GtkWidget** win, gboolean full) {
    AppData* app = g_new0(AppData, 1);
    world_app = app;
    app->num_workspaces = 1;
    app->notebook = gtk_notebook_new();
    append(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"));
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_hexpand(app->notebook, TRUE);
    gtk_box_append(GTK_BOX(box), app->notebook);
    if (gtk_side_pick(5) > 0) {
        app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->editor_box, TRUE);
        gtk_widget_set_size_request(app->editor_box, 400, 300);
        gtk_box_append(GTK_BOX(box), app->editor_box);
    }
    *win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(*win), 900, 500);
    gtk_window_set_child(GTK_WINDOW(*win), box);
    if (!full) return app;
    gint n = gtk_side_pick(5);
    for (gint i = 0; i < n; i++) random_page(app, GTK_NOTEBOOK(app->notebook), &app->editors);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), gtk_side_pick(n + 1));
    if (app->editor_box != NULL && gtk_side_pick(5) > 0) {
        gtk_box_append(GTK_BOX(app->editor_box), random_tree(app, &app->editors, 0));
    }
    gint ne = (gint)g_list_length(app->editors);
    if (ne > 0 && gtk_side_pick(3) > 0) app->last_focused_editor = g_list_nth_data(app->editors, gtk_side_pick(ne));
    if (gtk_side_pick(2)) {
        /* A second workspace, set aside */
        app->num_workspaces = 2;
        VirtualLayout* ws = &app->workspaces[1];
        GtkWidget* hidden = gtk_notebook_new(); /* its preview tabs, out of the preview notebook */
        g_object_ref_sink(hidden);
        /* At times an empty one (nothing saved in its preview) */
        gboolean empty = gtk_side_pick(4) == 0;
        gint k = empty ? 0 : gtk_side_pick(4);
        for (gint i = 0; i < k; i++) {
            gchar* path = gtk_side_pick(6) == 0 ? NULL : file_of(gtk_side_pick(4));
            EditorTab* t = tab_new(app, path, gtk_side_pick(2) ? GTK_NOTEBOOK(app->notebook) : GTK_NOTEBOOK(hidden));
            ws->editors = g_list_append(ws->editors, t);
            /* The focus left on a tab set aside, at times */
            if (gtk_side_pick(4) == 0) app->last_focused_editor = t;
            g_free(path);
        }
        /* An empty slot in its list, at times */
        if (gtk_side_pick(4) == 0) ws->editors = g_list_prepend(ws->editors, NULL);
        if (!empty && gtk_side_pick(2)) {
            ws->canvas_pages = g_ptr_array_new();
            gchar* d = file_of(6);
            g_ptr_array_add(ws->canvas_pages, page_new("dir", d));
            g_free(d);
        }
        if (!empty && gtk_side_pick(2)) {
            ws->browser_pages = g_ptr_array_new();
            g_ptr_array_add(ws->browser_pages, page_new("uri", GTK_SIDE_SOME(URIS)));
        }
        if (!empty && gtk_side_pick(2)) {
            ws->video_pages = g_ptr_array_new();
            gchar* f = file_of(5);
            g_ptr_array_add(ws->video_pages, page_new("file", f));
            g_free(f);
        }
        if (!empty && gtk_side_pick(2)) {
            ws->ipynb_pages = g_ptr_array_new();
            gchar* f = file_of(4);
            g_ptr_array_add(ws->ipynb_pages, page_new("file", f));
            g_free(f);
        }
        ws_terms[1] = empty ? 0 : (guint)gtk_side_pick(3);
        if (gtk_side_pick(3) > 0) {
            ws->editor_panel = random_tree(app, &ws->editors, 0);
            g_object_ref_sink(ws->editor_panel);
        }
        g_object_set_data_full(G_OBJECT(app->notebook), "hidden", hidden, g_object_unref);
    }
    return app;
}

static void describe_notebook(GString* s, GtkNotebook* nb, AppData* app) {
    g_string_append_printf(s, "nb%d[", GPOINTER_TO_INT(g_object_get_data(G_OBJECT(nb), "nb-id")));
    for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
        GtkWidget* p = gtk_notebook_get_nth_page(nb, i);
        if (i > 0) g_string_append_c(s, ',');
        const gchar* v;
        gchar* r = NULL;
#ifdef HAVE_VTE
        if (VTE_IS_TERMINAL(p)) {
            g_string_append(s, "term");
            continue;
        }
#endif
        if ((v = g_object_get_data(G_OBJECT(p), "uri")) != NULL) {
            g_string_append_printf(s, "web:%s", v);
        } else if ((v = g_object_get_data(G_OBJECT(p), "dir")) != NULL) {
            r = rel(v);
            g_string_append_printf(s, "canvas:%s", r);
        } else if ((v = g_object_get_data(G_OBJECT(p), "file")) != NULL) {
            r = rel(v);
            g_string_append_printf(s, "file:%s", r);
        } else {
            gboolean found = FALSE;
            for (GList* l = app->editors; l != NULL && !found; l = l->next) {
                EditorTab* t = l->data;
                if (t->container == p) {
                    r = rel(t->path);
                    g_string_append_printf(s, "tab:%s%s%s", r, t->nb == GTK_WIDGET(nb) ? "" : "(other nb)",
                                           t == app->last_focused_editor ? "!" : "");
                    found = TRUE;
                }
            }
            if (!found) g_string_append_printf(s, "page:%s", GTK_IS_LABEL(p) ? gtk_label_get_text(GTK_LABEL(p)) : "?");
        }
        g_free(r);
    }
    g_string_append_printf(s, "] current %d", gtk_notebook_get_current_page(nb));
}

static void describe_tree(GString* s, GtkWidget* w, AppData* app) {
    if (w == NULL) {
        g_string_append(s, "-");
    } else if (GTK_IS_NOTEBOOK(w)) {
        describe_notebook(s, GTK_NOTEBOOK(w), app);
    } else if (GTK_IS_PANED(w)) {
        gdouble* frac = g_object_get_data(G_OBJECT(w), "term-paned-frac");
        g_string_append_printf(s, "%s(frac %s ", gtk_orientable_get_orientation(GTK_ORIENTABLE(w)) ? "V" : "H",
                               frac != NULL ? "set" : "-");
        if (frac != NULL) g_string_append_printf(s, "%.3f ", *frac);
        describe_tree(s, gtk_paned_get_start_child(GTK_PANED(w)), app);
        g_string_append_c(s, ',');
        describe_tree(s, gtk_paned_get_end_child(GTK_PANED(w)), app);
        g_string_append_c(s, ')');
    } else {
        g_string_append(s, G_OBJECT_TYPE_NAME(w));
    }
}

static void describe_world(GString* s, AppData* app) {
    g_string_append(s, "preview ");
    describe_notebook(s, GTK_NOTEBOOK(app->notebook), app);
    g_string_append(s, "\npanel ");
    if (app->editor_box == NULL) g_string_append(s, "none");
    else describe_tree(s, gtk_widget_get_first_child(app->editor_box), app);
    g_string_append_printf(s, "\neditor_notebook %d\neditors:",
                           app->editor_notebook != NULL
                               ? GPOINTER_TO_INT(g_object_get_data(G_OBJECT(app->editor_notebook), "nb-id"))
                               : -1);
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        gchar* r = rel(t->path);
        g_string_append_printf(s, " %s", r);
        g_free(r);
    }
    gchar* f = app->last_focused_editor != NULL ? rel(app->last_focused_editor->path) : g_strdup("-");
    g_string_append_printf(s, "\nlast focused %s\n", f);
    g_free(f);
}

static void world_free(AppData* app, GtkWidget* win) {
    gtk_window_destroy(GTK_WINDOW(win));
    for (gint i = 1; i < app->num_workspaces; i++) {
        VirtualLayout* ws = &app->workspaces[i];
        g_list_free(ws->editors);
        if (ws->editor_panel != NULL) g_object_unref(ws->editor_panel);
        GPtrArray* arrays[] = {ws->canvas_pages, ws->browser_pages, ws->video_pages, ws->ipynb_pages};
        for (gsize k = 0; k < G_N_ELEMENTS(arrays); k++) {
            if (arrays[k] == NULL) continue;
            for (guint j = 0; j < arrays[k]->len; j++) g_object_ref_sink(g_ptr_array_index(arrays[k], j)), g_object_unref(g_ptr_array_index(arrays[k], j));
            g_ptr_array_unref(arrays[k]);
        }
    }
    g_list_free(app->editors);
    g_free(app);
}

static void capture_record(AppData* app, gint ws, GString* s) {
    GPtrArray* files = g_ptr_array_new_with_free_func(g_free);
    gchar* preview = (gchar*)"unset";
    gchar* editor = (gchar*)"unset";
    CALL(editor_session_capture)(app, ws, files, &preview, &editor);
    g_string_append_printf(s, "capture ws %d: files", ws);
    for (guint i = 0; i < files->len; i++) {
        gchar* r = rel(g_ptr_array_index(files, i));
        g_string_append_printf(s, " %s", r);
        g_free(r);
    }
    g_string_append_printf(s, "\npreview_tabs %s\neditor_tabs %s\n", preview ? preview : "(null)", editor ? editor : "(null)");
    g_free(preview);
    g_free(editor);
    g_ptr_array_unref(files);
}

static void make_files(void) {
    for (gsize i = 0; i < G_N_ELEMENTS(NAMES); i++) {
        gchar* f = file_of((gint)i);
        if (g_str_has_suffix(f, ".canvas")) g_mkdir_with_parents(f, 0700);
        else if (!g_str_has_prefix(NAMES[i], "missing")) g_file_set_contents(f, "x\n", -1, NULL);
        g_free(f);
    }
}

/* The texts damaged at times */
static gchar* damage(const gchar* text) {
    if (text == NULL || gtk_side_pick(4) > 0) return g_strdup(text);
    switch (gtk_side_pick(4)) {
    case 0:
        return NULL;
    case 1:
        return g_strdup("garbage((");
    case 2: {
        /* A tab index past the files and a tool tab */
        GString* g = g_string_new(text);
        gchar* at = strchr(g->str, '[');
        if (at != NULL) g_string_insert(g, at - g->str + 1, "40,o,");
        return g_string_free(g, FALSE);
    }
    default:
        return g_strdup("[0*,1!,2,3,4,5,6,7]");
    }
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    root = g_build_filename(gtk_side_dir, "files", NULL);
    g_mkdir_with_parents(root, 0700);
    make_files();
    for (guint round = 0; round < rounds; round++) {
        tabs = g_ptr_array_new();
        notebooks_made = 0;
        memset(ws_terms, 0, sizeof ws_terms);
        web_ok = gtk_side_pick(3) > 0;
        split_ok = gtk_side_pick(5) > 0;
        CALL(editor_session_set_page_hook)(gtk_side_pick(4) > 0 ? video_hook : NULL);
        GtkWidget* win;
        AppData* app = world_new(&win, TRUE);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 80);
        GString* s = g_string_new(NULL);
        describe_world(s, app);
        static const gint WS[] = {-1, 0, 0, 0, 1, 1, 2};
        gint ws = WS[gtk_side_pick(G_N_ELEMENTS(WS))];
        GPtrArray* files = g_ptr_array_new_with_free_func(g_free);
        gchar* preview = NULL;
        gchar* editor = NULL;
        CALL(editor_session_capture)(gtk_side_pick(20) == 0 ? NULL : app, ws, files, &preview, &editor);
        g_string_append_printf(s, "capture ws %d: files", ws);
        for (guint i = 0; i < files->len; i++) {
            gchar* r = rel(g_ptr_array_index(files, i));
            g_string_append_printf(s, " %s", r);
            g_free(r);
        }
        g_string_append_printf(s, "\npreview_tabs %s\neditor_tabs %s\ncalls %s\n", preview ? preview : "(null)",
                               editor ? editor : "(null)", calls->str);
        g_string_truncate(calls, 0);
        gchar* l = g_strdup_printf("round %u capture", round);
        gtk_side_record(l, s->str);
        g_free(l);
        g_string_truncate(s, 0);
        world_free(app, win);

        /* Restored in a new world */
        if (gtk_side_pick(6) == 0) {
            /* Files of an older session, or another list */
            g_ptr_array_set_size(files, 0);
            for (gint i = 0; i < 4; i++) g_ptr_array_add(files, file_of(gtk_side_pick(G_N_ELEMENTS(NAMES))));
            if (gtk_side_pick(2)) g_ptr_array_add(files, g_strdup(GTK_SIDE_SOME(URIS)));
        }
        g_ptr_array_add(files, NULL);
        gchar* p2 = damage(preview);
        gchar* e2 = damage(editor);
        app = world_new(&win, FALSE);
        gtk_window_present(GTK_WINDOW(win));
        gint null = gtk_side_pick(20);
        CALL(editor_session_restore)(null == 0 ? NULL : app, null == 1 ? NULL : (const gchar* const*)files->pdata, p2, e2);
        gtk_side_wait(win, 80);
        g_string_append_printf(s, "restore null %d preview %s editor %s\ncalls %s\n", null, p2 ? p2 : "(null)",
                               e2 ? e2 : "(null)", calls->str);
        g_string_truncate(calls, 0);
        describe_world(s, app);
        capture_record(app, 0, s);
        g_string_append_printf(s, "calls %s\n", calls->str);
        g_string_truncate(calls, 0);
        l = g_strdup_printf("round %u restore", round);
        gtk_side_record(l, s->str);
        g_free(l);
        g_string_free(s, TRUE);
        world_free(app, win);
        g_free(p2);
        g_free(e2);
        g_free(preview);
        g_free(editor);
        g_ptr_array_unref(files);
        gtk_side_wait(NULL, 20);
        for (guint i = 0; i < tabs->len; i++) {
            EditorTab* t = g_ptr_array_index(tabs, i);
            g_free(t->path);
            g_free(t->name);
            g_free(t);
        }
        g_ptr_array_unref(tabs);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_session", run);
}

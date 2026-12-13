/* Unit tests of editor_session (rust/lookin/src/editor/editor_session.rs):
 * the capture of the shown workspace (the preview notebook's editor tabs,
 * browser, Canvas, Jupyter and terminal pages, unsaved buffers left out,
 * each file once, the current page and the view last focused; the
 * dedicated panel's splits and their share from the allocation) and of a
 * workspace set aside (its tabs of the preview notebook, its set-aside
 * pages and terminals, its panel with the share kept on the GtkPaned or
 * one half); NULL for nothing or a bad workspace; the restore of both
 * trees (files missing or not editable skipped, browser tabs only with
 * WebKit: built with it, the engine is the stand-in module of
 * test_web_engine, tests/fake-webkit/ok; Canvas notes, the page hook, a second view in another notebook,
 * a Jupyter page moved, the panel's first notebook made,
 * current pages of each kind, the view last focused) and of older
 * sessions (the files only), the views restored watched. The editor
 * functions it calls (still C) are wrapped by fakes over plain
 * widgets; the terminals are real (VTE, $SHELL a quiet program: terminals
 * set aside with a workspace, terminals restored); the editor notebooks, editor_view_watch_scroll()
 * and canvas_view (Rust) are the real ones (a Canvas page captured is a label carrying a
 * CanvasPage of its folder; a restored one is a real page).
 * Needs a display (GTK): skipped without one. */
#include "editor/editor_session.h"
#include "canvas/canvas_page_private.h"
#include "canvas/canvas_view.h"
#include "editor/editor.h"
#include "editor/editor_view.h"
#include "preview/browser.h"
#include "core/app_events.h"
#include "terminal/terminal.h"
#include "display_test.h"
#include <string.h>

/* Browser tabs (built with WebKit): the parts of the expected texts that
 * name them */
#ifdef HAVE_WEBKIT
#define WEB(x) x
#else
#define WEB(x) ""
#endif
#ifdef HAVE_VTE
#define T ",t"
#else
#define T ""
#endif
#ifdef HAVE_GSV
#include <gtksourceview/gtksource.h>
#endif

static GString* calls;
static gchar* root;
static GPtrArray* tabs; /* EditorTab* made by a test */

static gchar* rel(const gchar* path) {
    if (path == NULL) return g_strdup("(null)");
    if (g_str_has_prefix(path, root)) return g_strconcat("$D", path + strlen(root), NULL);
    return g_strdup(path);
}

static void log_path(const gchar* what, const gchar* path) {
    gchar* r = rel(path);
    g_string_append_printf(calls, "[%s %s]", what, r);
    g_free(r);
}

static gchar* file_of(const gchar* name) {
    return g_build_filename(root, name, NULL);
}

static void page_free(gpointer data) {
    CanvasPage* p = data;
    g_free(p->dir);
    g_free(p);
}

/* A page with key set to value; "dir": a Canvas page of that note for
 * canvas_view_page_dir() (only its folder set) */
static GtkWidget* page_new(const gchar* key, const gchar* value) {
    GtkWidget* page = gtk_label_new(value);
    if (g_strcmp0(key, "dir") == 0) {
        CanvasPage* p = g_new0(CanvasPage, 1);
        p->dir = g_strdup(value);
        g_object_set_data_full(G_OBJECT(page), CANVAS_PAGE_KEY, p, page_free);
    } else if (g_strcmp0(key, "file") == 0) {
        editor_page_set_file(page, value);
    } else if (key != NULL) {
        g_object_set_data_full(G_OBJECT(page), key, g_strdup(value), g_free);
    }
    return page;
}

static EditorTab* tab_new(AppData* app, const gchar* path, GtkWidget* nb) {
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->path = g_strdup(path);
    t->name = path != NULL ? g_path_get_basename(path) : g_strdup("*scratch*");
    t->container = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
#ifdef HAVE_GSV
    t->buffer = GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL)); /* a second view shares it */
#else
    t->buffer = gtk_text_buffer_new(NULL);
#endif
    t->view = gtk_text_view_new_with_buffer(t->buffer);
    gtk_box_append(GTK_BOX(t->container), t->view);
    t->tab_label = gtk_label_new(t->name);
    t->nb = nb;
    if (nb != NULL) gtk_notebook_append_page(GTK_NOTEBOOK(nb), t->container, t->tab_label);
    g_ptr_array_add(tabs, t);
    return t;
}

/* A tab of file name (in the test folder) in nb, in app->editors */
static EditorTab* open_tab(AppData* app, const gchar* name, GtkWidget* nb) {
    gchar* f = name[0] == '/' || strchr(name, '/') == NULL ? file_of(name) : g_strdup(name);
    EditorTab* t = tab_new(app, f, nb);
    g_free(f);
    app->editors = g_list_append(app->editors, t);
    return t;
}

/* ------------------------------------------------------------------------- */
/* Fakes                                                                     */
/* ------------------------------------------------------------------------- */


/* The editor's open hook (the real editor_open_file() of a file without a
 * tab): a tab made by hand; a .bin file is not editable, a .ipynb file
 * opens as a page of its own */
static gboolean on_open(AppData* app, const gchar* name, const gchar* full, gboolean dedicated) {
    g_assert_false(dedicated);
    log_path("open", full);
    g_string_append_printf(calls, "[name %s]", name);
    if (g_str_has_suffix(full, ".bin")) return TRUE;
    if (g_str_has_suffix(full, ".ipynb")) {
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), page_new("file", full), gtk_label_new("tab"));
        return TRUE;
    }
    app->editors = g_list_append(app->editors, tab_new(app, full, app->notebook));
    return TRUE;
}

/* The tabs whose view editor_view_watch_scroll() watches (editor_view.rs:
 * its ScrollWatch on the view), with follow_cursor, in the order made */
typedef struct {
    guint frames;
    gboolean follow_cursor;
} ScrollWatch;

static gchar* watched(void) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < tabs->len; i++) {
        EditorTab* t = g_ptr_array_index(tabs, i);
        ScrollWatch* w = t->view != NULL ? g_object_get_data(G_OBJECT(t->view), "editor-scroll-watch") : NULL;
        if (w != NULL) g_string_append_printf(s, "%s%s:%d", s->len > 0 ? " " : "", t->name, w->follow_cursor);
    }
    return g_string_free(s, FALSE);
}

static void assert_watched(const gchar* expected) {
    gchar* got = watched();
    g_assert_cmpstr(got, ==, expected);
    g_free(got);
}

/* A browser tab on uri out of any notebook (a ref), NULL without WebKit */
static GtkWidget* web_page(AppData* app, const gchar* uri) {
    GtkWidget* nb = g_object_ref_sink(gtk_notebook_new());
    GtkWidget* page = browser_open_in(app, uri, GTK_NOTEBOOK(nb));
    if (page != NULL) {
        g_object_ref(page);
        gtk_notebook_remove_page(GTK_NOTEBOOK(nb), 0);
    }
    g_object_unref(nb);
    return page;
}

/* Takes .mp4 files */
static GtkWidget* video_hook(AppData* app, const gchar* path, GtkNotebook* nb) {
    (void)app;
    log_path("hook", path);
    if (!g_str_has_suffix(path, ".mp4")) return NULL;
    GtkWidget* page = page_new("file", path);
    gtk_notebook_append_page(nb, page, gtk_label_new("tab"));
    return page;
}

/* ------------------------------------------------------------------------- */
/* Worlds                                                                    */
/* ------------------------------------------------------------------------- */

typedef struct {
    AppData* app;
    GtkWidget* win;
} World;

static World world_new(gboolean panel) {
    World w = {g_new0(AppData, 1), NULL};
    w.app->num_workspaces = 1;
    w.app->notebook = gtk_notebook_new();
    gtk_widget_set_hexpand(w.app->notebook, TRUE);
    gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), gtk_label_new("preview"), NULL);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), w.app->notebook);
    if (panel) {
        w.app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(w.app->editor_box, TRUE);
        gtk_widget_set_size_request(w.app->editor_box, 400, 300);
        gtk_box_append(GTK_BOX(box), w.app->editor_box);
    }
    w.win = display_test_window(box);
    tabs = g_ptr_array_new();
    g_string_truncate(calls, 0);
    return w;
}

static void world_clear(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    for (gint i = 1; i < w->app->num_workspaces; i++) {
        VirtualLayout* ws = &w->app->workspaces[i];
        g_list_free(ws->editors);
        g_clear_object(&ws->editor_panel);
        GPtrArray* arrays[] = {ws->canvas_pages, ws->browser_pages, ws->video_pages, ws->ipynb_pages};
        for (gsize k = 0; k < G_N_ELEMENTS(arrays); k++) {
            if (arrays[k] != NULL) g_ptr_array_unref(arrays[k]);
        }
    }
    g_list_free(w->app->editors);
    app_events_free(w->app);
    g_free(w->app);
    for (guint i = 0; i < tabs->len; i++) {
        EditorTab* t = g_ptr_array_index(tabs, i);
        g_free(t->path);
        g_free(t->name);
        g_free(t);
    }
    g_ptr_array_unref(tabs);
}

static void wait_ms(guint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

/* The pages of nb: "tab:<file>" (an editor tab of app, "!" when last
 * focused), "web:", "canvas:", "file:", "term", or the label; "*" marks the
 * current page */
static gboolean is_terminal(GtkWidget* p) {
#ifdef HAVE_VTE
    return VTE_IS_TERMINAL(p);
#else
    (void)p;
    return FALSE;
#endif
}

static gchar* pages(AppData* app, GtkWidget* nb) {
    GString* s = g_string_new("[");
    for (gint i = 0; i < gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb)); i++) {
        GtkWidget* p = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), i);
        if (i > 0) g_string_append_c(s, ',');
        const gchar* v = NULL;
        gchar* r = NULL;
        if (is_terminal(p)) {
            g_string_append(s, "term");
        } else if ((v = browser_page_uri(p)) != NULL) {
            g_string_append_printf(s, "web:%s", v);
        } else if ((v = canvas_view_page_dir(p)) != NULL) {
            g_string_append_printf(s, "canvas:%s", r = rel(v));
        } else if ((v = editor_page_file(p)) != NULL) {
            g_string_append_printf(s, "file:%s", r = rel(v));
        } else {
            gboolean found = FALSE;
            for (GList* l = app->editors; l != NULL && !found; l = l->next) {
                EditorTab* t = l->data;
                if (t->container != p) continue;
                g_assert_true(t->nb == nb);
                g_string_append_printf(s, "tab:%s%s", r = rel(t->path), t == app->last_focused_editor ? "!" : "");
                found = TRUE;
            }
            if (!found) g_string_append(s, gtk_label_get_text(GTK_LABEL(p)));
        }
        g_free(r);
        if (i == gtk_notebook_get_current_page(GTK_NOTEBOOK(nb))) g_string_append_c(s, '*');
    }
    g_string_append_c(s, ']');
    return g_string_free(s, FALSE);
}

static void assert_pages(AppData* app, GtkWidget* nb, const gchar* expected) {
    gchar* got = pages(app, nb);
    g_assert_cmpstr(got, ==, expected);
    g_free(got);
}

/* The notebooks of the editor panel */
static guint n_notebooks(AppData* app) {
    GPtrArray* nbs = editor_get_all_notebooks(app);
    guint n = nbs->len;
    for (guint i = 0; i < n; i++) {
        g_assert_cmpstr(gtk_widget_get_name(g_ptr_array_index(nbs, i)), ==, "editor-notebook");
    }
    g_ptr_array_unref(nbs);
    return n;
}

static gchar* files_text(GPtrArray* files) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < files->len; i++) {
        gchar* r = rel(g_ptr_array_index(files, i));
        g_string_append_printf(s, "%s%s", i > 0 ? " " : "", r);
        g_free(r);
    }
    return g_string_free(s, FALSE);
}

static void capture(AppData* app, gint ws, const gchar* files, const gchar* preview, const gchar* editor) {
    GPtrArray* list = g_ptr_array_new_with_free_func(g_free);
    gchar* p = (gchar*)"unset";
    gchar* e = (gchar*)"unset";
    editor_session_capture(app, ws, list, &p, &e);
    gchar* got = files_text(list);
    g_assert_cmpstr(got, ==, files);
    g_assert_cmpstr(p, ==, preview);
    g_assert_cmpstr(e, ==, editor);
    g_free(got);
    g_free(p);
    g_free(e);
    g_ptr_array_unref(list);
}

static gchar* frac_text(gdouble frac) {
    gchar buf[G_ASCII_DTOSTR_BUF_SIZE];
    return g_strdup(g_ascii_formatd(buf, sizeof buf, "%.3f", frac));
}

/* ------------------------------------------------------------------------- */
/* Capture                                                                   */
/* ------------------------------------------------------------------------- */

static void test_capture_shown(void) {
    if (no_display()) return;
    World w = world_new(TRUE);
    AppData* app = w.app;
    GtkWidget* pnb = app->notebook;
    open_tab(app, "a.c", pnb);
    GtkWidget* web = web_page(app, "https://example.org/x");
    if (web != NULL) {
        gtk_notebook_append_page(GTK_NOTEBOOK(pnb), web, NULL);
        g_object_unref(web);
    }
    gchar* canvas = file_of("g.canvas");
    gchar* ipynb = file_of("e.ipynb");
    gtk_notebook_append_page(GTK_NOTEBOOK(pnb), page_new("dir", canvas), NULL);
    gtk_notebook_append_page(GTK_NOTEBOOK(pnb), page_new("file", ipynb), NULL);
#ifdef HAVE_VTE
    gtk_notebook_append_page(GTK_NOTEBOOK(pnb), vte_terminal_new(), NULL);
#else
    gtk_notebook_append_page(GTK_NOTEBOOK(pnb), gtk_label_new("no terminal"), NULL);
#endif
    EditorTab* relative = open_tab(app, "x", pnb); /* not saved: a relative path */
    g_free(relative->path);
    relative->path = g_strdup("relative.c");
    EditorTab* scratch = open_tab(app, "x", pnb);
    g_clear_pointer(&scratch->path, g_free); /* an in-memory buffer */
    open_tab(app, "b.md", pnb);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(pnb), 8);

    /* The panel: a.c again and c.txt beside c.txt */
    GtkWidget* paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    GtkWidget* nb1 = gtk_notebook_new();
    GtkWidget* nb2 = gtk_notebook_new();
    gtk_paned_set_start_child(GTK_PANED(paned), nb1);
    gtk_paned_set_end_child(GTK_PANED(paned), nb2);
    gtk_box_append(GTK_BOX(app->editor_box), paned);
    open_tab(app, "a.c", nb1);
    open_tab(app, "c.txt", nb1);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(nb1), 0);
    app->last_focused_editor = open_tab(app, "c.txt", nb2);
    gtk_paned_set_position(GTK_PANED(paned), 150);
    wait_ms(100);
    g_assert_cmpint(gtk_widget_get_width(paned), >, 40);
    gchar* frac = frac_text(150.0 / gtk_widget_get_width(paned));
#ifdef HAVE_VTE
    const gchar* preview = "[0,1,2,3,t,4*]";
#else
    const gchar* preview = "[0,1,2,3,4*]";
#endif
    gchar* editor = g_strdup_printf("H:%s([0*,5],[5*!])", frac);
    capture(app, 0, "$D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/b.md $D/c.txt", preview, editor);
    g_free(editor);
    g_free(frac);

    /* The preview page current: no current tab; files already there kept */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(pnb), 0);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(nb1), 1);
    GPtrArray* list = g_ptr_array_new_with_free_func(g_free);
    g_ptr_array_add(list, file_of("b.md"));
    gchar *p, *e;
    editor_session_capture(app, 0, list, &p, &e);
    gchar* got = files_text(list);
    g_assert_cmpstr(got, ==, "$D/b.md $D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/c.txt");
#ifdef HAVE_VTE
    g_assert_cmpstr(p, ==, "[1,2,3,4,t,0]");
#else
    g_assert_cmpstr(p, ==, "[1,2,3,4,0]");
#endif
    g_assert_true(g_str_has_suffix(e, "([1,5*],[5*!])"));
    g_free(got);
    g_free(p);
    g_free(e);
    g_ptr_array_unref(list);

    /* A small split: its saved share, or one half */
    gtk_widget_set_size_request(app->editor_box, -1, -1);
    gtk_widget_set_visible(app->editor_box, FALSE);
    wait_ms(50);
    GtkWidget* vpaned = gtk_paned_new(GTK_ORIENTATION_VERTICAL);
    g_object_ref(paned);
    gtk_box_remove(GTK_BOX(app->editor_box), paned);
    gtk_paned_set_start_child(GTK_PANED(vpaned), paned);
    g_object_unref(paned);
    GtkWidget* nb3 = gtk_notebook_new();
    gtk_paned_set_end_child(GTK_PANED(vpaned), nb3);
    open_tab(app, "b.md", nb3);
    gtk_box_append(GTK_BOX(app->editor_box), vpaned);
    gdouble* saved = g_new(gdouble, 1);
    *saved = 0.25;
    g_object_set_data_full(G_OBJECT(vpaned), "term-paned-frac", saved, g_free);
    list = g_ptr_array_new_with_free_func(g_free);
    editor_session_capture(app, 0, list, &p, &e);
    g_assert_cmpstr(e, ==, "V:0.250(H:0.500([0,5*],[5*!]),[4*])");
    g_free(p);
    g_free(e);
    g_ptr_array_unref(list);

    /* No panel box: no panel tree */
    GtkWidget* box = app->editor_box;
    app->editor_box = NULL;
#ifdef HAVE_WEBKIT
    capture(app, 0, "$D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/b.md", "[0,1,2,3" T ",4]", NULL);
    /* A browser tab current */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(pnb), 2);
    capture(app, 0, "$D/a.c https://example.org/x $D/g.canvas $D/e.ipynb $D/b.md", "[0,1*,2,3" T ",4]", NULL);
#else
    capture(app, 0, "$D/a.c $D/g.canvas $D/e.ipynb $D/b.md", "[0,1,2" T ",3]", NULL);
    /* A Canvas page current */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(pnb), 2);
    capture(app, 0, "$D/a.c $D/g.canvas $D/e.ipynb $D/b.md", "[0,1*,2" T ",3]", NULL);
#endif
    app->editor_box = box;
    g_free(canvas);
    g_free(ipynb);
    world_clear(&w);
}

static void test_capture_hidden(void) {
    if (no_display()) return;
    World w = world_new(TRUE);
    AppData* app = w.app;
    open_tab(app, "a.c", app->notebook); /* of the shown workspace */
    app->num_workspaces = 3;
    app->current_ws = 0;
    VirtualLayout* ws = &app->workspaces[1];
    EditorTab* x = tab_new(app, NULL, app->notebook);
    g_free(x->path);
    x->path = file_of("x.c");
    ws->editors = g_list_append(ws->editors, x);
    ws->editors = g_list_append(ws->editors, tab_new(app, NULL, app->notebook)); /* in memory */
    ws->editors = g_list_append(ws->editors, NULL);
    gchar* canvas = file_of("g.canvas");
    gchar* mp4 = file_of("f.mp4");
    gchar* ipynb = file_of("e.ipynb");
    ws->canvas_pages = g_ptr_array_new_with_free_func(g_object_unref);
    g_ptr_array_add(ws->canvas_pages, g_object_ref_sink(page_new("dir", canvas)));
    ws->browser_pages = g_ptr_array_new_with_free_func(g_object_unref);
    GtkWidget* web = web_page(app, "https://example.org/y");
    if (web != NULL) g_ptr_array_add(ws->browser_pages, web);
    ws->video_pages = g_ptr_array_new_with_free_func(g_object_unref);
    g_ptr_array_add(ws->video_pages, g_object_ref_sink(page_new("file", mp4)));
    ws->ipynb_pages = g_ptr_array_new_with_free_func(g_object_unref);
    g_ptr_array_add(ws->ipynb_pages, g_object_ref_sink(page_new("file", ipynb)));
#ifdef HAVE_VTE
    /* Two terminal tabs set aside with it (the real terminal_workspace_hidden()) */
    terminal_workspace_init(app, ws);
    for (gint i = 0; i < 2; i++) {
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), vte_terminal_new(), gtk_label_new("t"));
    }
    terminal_workspace_hidden(app, ws);
#endif
    /* Its panel, set aside (not allocated): the share kept, or one half */
    GtkWidget* v = gtk_paned_new(GTK_ORIENTATION_VERTICAL);
    GtkWidget* h = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    GtkWidget* nb1 = gtk_notebook_new();
    GtkWidget* nb2 = gtk_notebook_new();
    GtkWidget* nb3 = gtk_notebook_new();
    gtk_paned_set_start_child(GTK_PANED(v), nb1);
    gtk_paned_set_end_child(GTK_PANED(v), h);
    gtk_paned_set_start_child(GTK_PANED(h), nb2);
    gtk_paned_set_end_child(GTK_PANED(h), nb3);
    gdouble* saved = g_new(gdouble, 1);
    *saved = 0.25;
    g_object_set_data_full(G_OBJECT(v), "term-paned-frac", saved, g_free);
    ws->editor_panel = g_object_ref_sink(v);
    EditorTab* y = tab_new(app, NULL, nb1);
    y->path = file_of("y.c");
    ws->editors = g_list_append(ws->editors, y);
    EditorTab* z = tab_new(app, NULL, nb2);
    z->path = file_of("z.md");
    ws->editors = g_list_append(ws->editors, z);
    gtk_notebook_append_page(GTK_NOTEBOOK(nb3), page_new("file", ipynb), NULL);
    app->last_focused_editor = y; /* of the shown workspace: not marked */
#ifdef HAVE_WEBKIT
    capture(app, 1, "$D/x.c $D/g.canvas https://example.org/y $D/f.mp4 $D/e.ipynb $D/y.c $D/z.md", "[0,1,2,3,4" T T "]",
            "V:0.250([5*],H:0.500([6*],[4*]))");
#else
    capture(app, 1, "$D/x.c $D/g.canvas $D/f.mp4 $D/e.ipynb $D/y.c $D/z.md", "[0,1,2,3" T T "]",
            "V:0.250([4*],H:0.500([5*],[3*]))");
#endif

    /* A workspace with nothing */
    capture(app, 2, "", NULL, NULL);
    /* Outside the workspaces, or no app */
    capture(app, -1, "", NULL, NULL);
    capture(app, 3, "", NULL, NULL);
    app->num_workspaces = 1; /* the one set aside now past the end */
    capture(app, 1, "", NULL, NULL);
    app->num_workspaces = 3;
    capture(NULL, 0, "", NULL, NULL);
    /* The shown one with nothing but the preview, no preview notebook */
    GList* editors = app->editors;
    app->editors = NULL;
    gtk_notebook_remove_page(GTK_NOTEBOOK(app->notebook), 1);
    capture(app, 0, "", NULL, NULL);
    GtkWidget* nb = app->notebook;
    app->notebook = NULL;
    capture(app, 0, "", NULL, NULL);
    app->notebook = nb;
    app->editors = editors;
    g_free(canvas);
    g_free(mp4);
    g_free(ipynb);
    world_clear(&w);
}

/* ------------------------------------------------------------------------- */
/* Restore                                                                   */
/* ------------------------------------------------------------------------- */

static GPtrArray* session_files(void) {
    GPtrArray* f = g_ptr_array_new_with_free_func(g_free);
    const gchar* names[] = {"a.c", "b.md", "c.txt", "missing.c", NULL, NULL, "g.canvas", "f.mp4", "e.ipynb", "d.bin"};
    for (gsize i = 0; i < G_N_ELEMENTS(names); i++) g_ptr_array_add(f, names[i] != NULL ? file_of(names[i]) : NULL);
    g_ptr_array_index(f, 4) = g_strdup("https://example.org/ok");
    g_ptr_array_index(f, 5) = g_strdup("https://example.org/fail");
    g_ptr_array_add(f, NULL);
    return f;
}

static void test_restore_preview(void) {
    if (no_display()) return;
    World w = world_new(TRUE);
    AppData* app = w.app;
    gtk_widget_set_visible(app->editor_box, FALSE); /* the editor panel, empty */
    GPtrArray* files = session_files();
    /* No panel box: its tree is left */
    GtkWidget* box = app->editor_box;
    app->editor_box = NULL;
    editor_session_restore(app, (const gchar* const*)files->pdata, NULL, "[2]");
    g_assert_cmpstr(calls->str, ==, "");
    app->editor_box = box;
    editor_session_set_page_hook(video_hook);
    editor_session_restore(app, (const gchar* const*)files->pdata, "[0,4,5,6,7,8,9,3,t,40,o,1*!]", NULL);
    wait_ms(30);
    /* a.c and b.md opened in place; the panel stays hidden */
    assert_pages(app, app->notebook,
                 "[preview,tab:$D/a.c," WEB("web:https://example.org/ok,web:https://example.org/fail,")
                 "canvas:$D/g.canvas,file:$D/f.mp4,file:$D/e.ipynb,term,tab:$D/b.md!*]");
    g_assert_cmpstr(app->last_focused_editor->name, ==, "b.md");
    g_assert_false(gtk_widget_get_visible(app->editor_box));
    g_assert_null(gtk_widget_get_first_child(app->editor_box));
    /* The Canvas page is the real one, titled from its folder (the editor
     * panel hidden: editor_add_page_like_file() puts it in the preview) */
#ifdef HAVE_WEBKIT
    gint canvas_at = 4;
#else
    gint canvas_at = 2;
#endif
    CanvasPage* cp = g_object_get_data(G_OBJECT(gtk_notebook_get_nth_page(GTK_NOTEBOOK(app->notebook), canvas_at)),
                                       CANVAS_PAGE_KEY);
    g_assert_nonnull(cp);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(cp->title)), ==, "g");
    g_assert_cmpstr(calls->str, ==,
                    "[hook $D/a.c][open $D/a.c][name a.c]"
                    "[hook $D/f.mp4]"
                    "[hook $D/e.ipynb][open $D/e.ipynb][name e.ipynb]"
                    "[hook $D/d.bin][open $D/d.bin][name d.bin]"
                    "[hook $D/b.md][open $D/b.md][name b.md]");
    /* The views restored put back on their cursor */
    assert_watched("a.c:1 b.md:1");
    g_string_truncate(calls, 0);

    /* Again: the files already open are found, not opened twice (a web
     * page is: a tab more); no current page: the preview in front */
    editor_session_set_page_hook(NULL);
    editor_session_restore(app, (const gchar* const*)files->pdata, "[1,0,4]", NULL);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 0);
    g_assert_cmpstr(calls->str, ==, "");
#ifdef HAVE_WEBKIT
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 10);
#else
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 7);
#endif

    /* No app or no files: nothing */
    editor_session_restore(NULL, (const gchar* const*)files->pdata, "[0]", NULL);
    editor_session_restore(app, NULL, "[0]", NULL);
    g_assert_cmpstr(calls->str, ==, "");
    g_ptr_array_unref(files);
    world_clear(&w);
}

static void test_restore_panel(void) {
    if (no_display()) return;
    World w = world_new(TRUE);
    AppData* app = w.app;
    GPtrArray* files = session_files();
    editor_session_set_page_hook(video_hook);
    editor_session_restore(app, (const gchar* const*)files->pdata, "[8,2*]",
                           "H:0.300([0!,2*,6],V:0.700([1,2,8,7*],[4,0]))");
    wait_ms(30);
    /* The panel's first notebook made, split twice */
    g_assert_cmpint(n_notebooks(app), ==, 3);
    GtkWidget* h = gtk_widget_get_first_child(app->editor_box);
    g_assert_true(GTK_IS_PANED(h));
    g_assert_true(app->editor_notebook == gtk_paned_get_start_child(GTK_PANED(h)));
    gdouble* frac = g_object_get_data(G_OBJECT(h), "term-paned-frac");
    g_assert_nonnull(frac);
    g_assert_cmpfloat(*frac, ==, 0.3);
    GtkWidget* v = gtk_paned_get_end_child(GTK_PANED(h));
    g_assert_true(gtk_orientable_get_orientation(GTK_ORIENTABLE(v)) == GTK_ORIENTATION_VERTICAL);
    frac = g_object_get_data(G_OBJECT(v), "term-paned-frac");
    g_assert_cmpfloat(*frac, ==, 0.7);
    /* a.c last focused; c.txt and a.c get second views (the real
     * editor_add_view(): the same buffer, their page made current); the
     * Jupyter page opened in the preview and moved to the panel, opened
     * again for the preview's own entry; the real Canvas page goes into the
     * panel's notebook, the target of editor_add_page_like_file() */
    assert_pages(app, app->editor_notebook, "[tab:$D/a.c!,tab:$D/c.txt*,canvas:$D/g.canvas]");
    assert_pages(app, gtk_paned_get_start_child(GTK_PANED(v)), "[tab:$D/b.md,tab:$D/c.txt,file:$D/e.ipynb,file:$D/f.mp4*]");
#ifdef HAVE_WEBKIT
    assert_pages(app, gtk_paned_get_end_child(GTK_PANED(v)), "[web:https://example.org/ok,tab:$D/a.c*]");
#else
    assert_pages(app, gtk_paned_get_end_child(GTK_PANED(v)), "[tab:$D/a.c*]");
#endif
    assert_pages(app, app->notebook, "[preview*,file:$D/e.ipynb]");
    g_assert_true(app->last_focused_editor == g_list_first(app->editors)->data);
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        EditorTab* first = editor_find_tab(app, t->path);
        g_assert_nonnull(first);
        g_assert_true(t->buffer == first->buffer);
    }
    g_assert_cmpstr(calls->str, ==,
                    "[hook $D/a.c][open $D/a.c][name a.c]"
                    "[hook $D/c.txt][open $D/c.txt][name c.txt]"
                    "[hook $D/b.md][open $D/b.md][name b.md]"
                    "[hook $D/c.txt]"
                    "[hook $D/e.ipynb][open $D/e.ipynb][name e.ipynb]"
                    "[hook $D/f.mp4]"
                    "[hook $D/a.c]"
                    "[hook $D/e.ipynb][open $D/e.ipynb][name e.ipynb]"
                    "[hook $D/c.txt]");
    /* The views moved to the panel; not the second views */
    assert_watched("a.c:1 c.txt:1 b.md:1");
    g_string_truncate(calls, 0);
    g_ptr_array_unref(files);
    world_clear(&w);

    /* A panel there: its first notebook used, a.c moved into it (the tab
     * moved last is the one last focused: the tree marks none) */
    w = world_new(TRUE);
    app = w.app;
    files = session_files();
    editor_session_restore(app, (const gchar* const*)files->pdata, NULL, "[1]");
    assert_pages(app, app->editor_notebook, "[tab:$D/b.md!*]");
    g_string_truncate(calls, 0);
    editor_session_restore(app, (const gchar* const*)files->pdata, NULL, "[9,0]");
    g_assert_cmpint(n_notebooks(app), ==, 1);
    g_assert_cmpstr(calls->str, ==, "[hook $D/d.bin][open $D/d.bin][name d.bin][hook $D/a.c][open $D/a.c][name a.c]");
    assert_pages(app, app->editor_notebook, "[tab:$D/b.md,tab:$D/a.c!*]");
    g_assert_true(gtk_widget_get_visible(app->editor_box));
    editor_session_set_page_hook(NULL);
    g_ptr_array_unref(files);
    world_clear(&w);
}

/* The current page of the preview notebook: each kind of page */
static void restore_current(const gchar* preview, const gchar* expected) {
    World w = world_new(FALSE);
    AppData* app = w.app;
    GPtrArray* files = session_files();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("other"), NULL);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
    editor_session_restore(app, (const gchar* const*)files->pdata, preview, NULL);
    assert_pages(app, app->notebook, expected);
    g_string_truncate(calls, 0);
    g_ptr_array_unref(files);
    world_clear(&w);
}

static void test_restore_currents(void) {
    if (no_display()) return;
    /* A Jupyter page (opened, then found as a page of its own) */
    restore_current("[8*,0]", "[preview,other,file:$D/e.ipynb*,tab:$D/a.c]");
    /* A browser tab */
#ifdef HAVE_WEBKIT
    restore_current("[0,4*]", "[preview,other,tab:$D/a.c,web:https://example.org/ok*]");
#else
    restore_current("[0,4*]", "[preview,other*,tab:$D/a.c]"); /* no browser tabs: the page in front kept */
#endif
#ifdef HAVE_VTE
    /* A terminal */
    restore_current("[0,t*]", "[preview,other,tab:$D/a.c,term*]");
#endif
    /* The current page not restored (not editable): the page in front kept */
    restore_current("[9*,0]", "[preview,other*,tab:$D/a.c]");
}

static void test_restore_old(void) {
    if (no_display()) return;
    World w = world_new(TRUE);
    AppData* app = w.app;
    GPtrArray* files = session_files();
    /* No trees (older session files, or text not understood): the
     * editable files opened in order, no panel */
    editor_session_restore(app, (const gchar* const*)files->pdata, "garbage((", "");
    g_assert_cmpstr(calls->str, ==,
                    "[open $D/a.c][name a.c][open $D/b.md][name b.md][open $D/c.txt][name c.txt]"
                    "[open $D/f.mp4][name f.mp4][open $D/e.ipynb][name e.ipynb][open $D/d.bin][name d.bin]");
    g_assert_null(gtk_widget_get_first_child(app->editor_box));
    g_assert_null(app->last_focused_editor);
    g_ptr_array_unref(files);
    world_clear(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_setenv("SHELL", "/bin/cat", TRUE); /* the terminals restored: a quiet program, not a login shell */
#ifdef HAVE_WEBKIT
    gchar* tests_dir = g_path_get_dirname(argv[0]);
    gchar* fake = g_build_filename(tests_dir, "fake-webkit", "ok", NULL);
    g_setenv("LOOKINFILES_MODULEDIR", fake, TRUE);
    g_free(fake);
    g_free(tests_dir);
#endif
    g_test_init(&argc, &argv, NULL);
    calls = g_string_new(NULL);
    editor_set_open_hook(on_open);
    gchar* tmp = g_dir_make_tmp("editor_session-XXXXXX", NULL);
    root = g_build_filename(tmp, "files", NULL);
    g_mkdir_with_parents(root, 0700);
    const gchar* names[] = {"a.c", "b.md", "c.txt", "d.bin", "e.ipynb", "f.mp4"};
    for (gsize i = 0; i < G_N_ELEMENTS(names); i++) {
        gchar* f = file_of(names[i]);
        g_file_set_contents(f, "x\n", -1, NULL);
        g_free(f);
    }
    gchar* canvas = file_of("g.canvas");
    g_mkdir_with_parents(canvas, 0700);
    g_test_add_func("/editor_session/capture_shown", test_capture_shown);
    g_test_add_func("/editor_session/capture_hidden", test_capture_hidden);
    g_test_add_func("/editor_session/restore_preview", test_restore_preview);
    g_test_add_func("/editor_session/restore_panel", test_restore_panel);
    g_test_add_func("/editor_session/restore_currents", test_restore_currents);
    g_test_add_func("/editor_session/restore_old", test_restore_old);
    gint rc = g_test_run();
    const gchar* names2[] = {"a.c", "b.md", "c.txt", "d.bin", "e.ipynb", "f.mp4"};
    for (gsize i = 0; i < G_N_ELEMENTS(names2); i++) {
        gchar* f = file_of(names2[i]);
        g_remove(f);
        g_free(f);
    }
    /* (what the real Canvas page saved) */
    gchar* xml = g_build_filename(canvas, "page.xml", NULL);
    g_remove(xml);
    g_free(xml);
    g_rmdir(canvas);
    g_rmdir(root);
    g_rmdir(tmp);
    g_free(canvas);
    g_free(root);
    g_free(tmp);
    return rc;
}

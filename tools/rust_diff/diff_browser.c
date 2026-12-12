/* Differential test of browser (tools/rust_difftest.sh
 * src/preview/browser.c), on the frame of gtk_side.h, built with
 * HAVE_WEBKIT; linked with -Wl,--wrap=gtk_uri_launcher_launch (the
 * default application: recorded, not started). The engine is the
 * stand-in module of test_web_engine (tests/web_engine_fake.c, built
 * under build/tests/fake-webkit: FAKE_WEBKIT_DIR): its views are labels
 * that record their calls and call the tab's callbacks as WebKit would
 * (changed after a load or a move; a new window, ready to show, close, an
 * address or a file for the default application on fake: addresses).
 * Seeds with (seed - 1) % 4 == 3 run without a module (no engine).
 *
 * Each round: a window with the preview panel (viewer_box, app->notebook
 * with a fixed page) beside an editor notebook and an entry, two
 * workspaces. Steps: browser_open() (an address or none),
 * browser_new_tab_in() (the preview notebook, the editor one, NULL),
 * browser_open_in(), browser_close_shown(), a page's own requests (a load
 * through the engine: an address, fake:create, fake:ready, fake:close,
 * fake:external, fake:file), an address typed in a tab's bar and Enter,
 * its back / forward / reload buttons, keys through XTest (Ctrl+L, F5,
 * Escape, Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+Page Down / Up, F6, Shift+F6, a
 * letter), the focus moved (a bar, a page, the entry outside), a middle
 * click on a tab, the tab's menu (Add Bookmark…, Close Tab, or dismissed),
 * the mouse's back / forward buttons on a page, the preview panel hidden,
 * another page shown, the workspace hidden, shown again or removed.
 * Compared after each step: both notebooks' pages (a browser tab: its
 * bar's text and progress, the buttons' state and the reload button's
 * tooltip, its tab's title and tooltip, reorderable and detachable,
 * browser_page_uri(), the calls its view got), the current pages, the
 * focus, the preview panel's visibility, the pages each workspace keeps,
 * the events (chrome, layout, add bookmark with its address and name,
 * focus next / previous panel), the notices, the addresses launched,
 * browser_available(), messages.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/browser.h"
#include "preview/web_engine.h"
#include "core/app_events.h"
#include "gtk_side.h"

gboolean c_browser_available(void);
void c_browser_open(AppData* app, const gchar* uri);
void c_browser_new_tab_in(AppData* app, GtkNotebook* nb);
const gchar* c_browser_page_uri(GtkWidget* page);
GtkWidget* c_browser_open_in(AppData* app, const gchar* uri, GtkNotebook* nb);
gboolean c_browser_close_shown(AppData* app);
void c_browser_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_browser_workspace_shown(AppData* app, VirtualLayout* ws);
void c_browser_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;

void __wrap_gtk_uri_launcher_launch(GtkUriLauncher* self, GtkWindow* parent, GCancellable* cancellable,
                                    GAsyncReadyCallback callback, gpointer data);
void __wrap_gtk_uri_launcher_launch(GtkUriLauncher* self, GtkWindow* parent, GCancellable* cancellable,
                                    GAsyncReadyCallback callback, gpointer data) {
    (void)cancellable;
    (void)callback;
    (void)data;
    g_string_append_printf(events, "launch %s%s\n", gtk_uri_launcher_get_uri(self), parent != NULL ? "" : " (no window)");
}

static void on_chrome(AppData* app) { (void)app; g_string_append(events, "chrome\n"); }
static void on_layout(AppData* app) { (void)app; g_string_append(events, "layout\n"); }
static void on_rebuilt(AppData* app) { (void)app; g_string_append(events, "rebuilt\n"); }
static void on_next(AppData* app) { (void)app; g_string_append(events, "next panel\n"); }
static void on_prev(AppData* app) { (void)app; g_string_append(events, "previous panel\n"); }
static void on_status(AppData* app) {
    const gchar* n = app_notice_get(app, NULL, NULL);
    g_string_append_printf(events, "notice %s\n", n != NULL ? n : "NULL");
}
static void on_bookmark(AppData* app) {
    g_string_append_printf(events, "add bookmark %s named %s\n", app->bookmark_add_target != NULL ? app->bookmark_add_target : "NULL",
                           app->bookmark_add_name != NULL ? app->bookmark_add_name : "NULL");
    g_clear_pointer(&app->bookmark_add_target, g_free);
    g_clear_pointer(&app->bookmark_add_name, g_free);
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* nb2;   /* an editor notebook */
    GtkWidget* other; /* an entry outside the tabs */
} World;

static gboolean is_browser(GtkWidget* page) {
    return page != NULL && g_object_get_data(G_OBJECT(page), "lookin-browser") != NULL;
}

/* A browser page's parts: its bar's children, its view */
static GtkWidget* bar_child(GtkWidget* page, gint n) {
    GtkWidget* c = gtk_widget_get_first_child(gtk_widget_get_first_child(page));
    for (gint i = 0; i < n && c != NULL; i++) c = gtk_widget_get_next_sibling(c);
    return c;
}
static GtkWidget* view_of(GtkWidget* page) {
    return gtk_widget_get_last_child(page);
}

/* The browser pages of both notebooks */
static GPtrArray* browser_pages(World* w) {
    GPtrArray* a = g_ptr_array_new();
    GtkWidget* nbs[] = { w->app->notebook, w->nb2 };
    for (gint k = 0; k < 2; k++) {
        gint n = gtk_notebook_get_n_pages(GTK_NOTEBOOK(nbs[k]));
        for (gint i = 0; i < n; i++) {
            GtkWidget* p = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nbs[k]), i);
            if (is_browser(p)) g_ptr_array_add(a, p);
        }
    }
    return a;
}

static const gchar* label_of(GtkWidget* w) {
    if (w == NULL) return "NULL";
    if (GTK_IS_LABEL(w)) return gtk_label_get_text(GTK_LABEL(w));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        const gchar* t = label_of(c);
        if (t != NULL && strcmp(t, "NULL") != 0) return t;
    }
    return "NULL";
}

static void page_state(GString* s, World* w, GtkNotebook* nb, gint i) {
    GtkWidget* p = gtk_notebook_get_nth_page(nb, i);
    if (!is_browser(p)) {
        g_string_append_printf(s, "  page %s\n", gtk_widget_get_name(p));
        return;
    }
    GtkWidget* entry = bar_child(p, 3);
    GtkWidget* tab = gtk_notebook_get_tab_label(nb, p);
    GtkWidget* title = tab != NULL ? gtk_widget_get_last_child(tab) : NULL;
    const gchar* tip = tab != NULL ? gtk_widget_get_tooltip_text(tab) : NULL;
    const gchar* rtip = gtk_widget_get_tooltip_text(bar_child(p, 2));
    GString* calls = g_object_get_data(G_OBJECT(view_of(p)), "calls");
    const gchar* uri = CALL(browser_page_uri)(p);
    g_string_append_printf(s, "  browser \"%s\" tip %s | bar \"%s\" %.2f | back %d forward %d reload %s | reorder %d detach %d | uri %s\n    view %s %s\n",
                           title != NULL && GTK_IS_LABEL(title) ? gtk_label_get_text(GTK_LABEL(title)) : "?",
                           tip != NULL ? tip : "NULL", gtk_editable_get_text(GTK_EDITABLE(entry)),
                           gtk_entry_get_progress_fraction(GTK_ENTRY(entry)), gtk_widget_get_sensitive(bar_child(p, 0)),
                           gtk_widget_get_sensitive(bar_child(p, 1)), rtip != NULL ? rtip : "NULL",
                           gtk_notebook_get_tab_reorderable(nb, p), gtk_notebook_get_tab_detachable(nb, p),
                           uri != NULL ? uri : "NULL", G_OBJECT_TYPE_NAME(view_of(p)),
                           calls != NULL ? calls->str : label_of(view_of(p)));
    (void)w;
}

static gchar* focus_desc(World* w) {
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(w->win));
    if (f == NULL) return g_strdup("none");
    if (f == w->other || gtk_widget_is_ancestor(f, w->other)) return g_strdup("other entry");
    GPtrArray* pages = browser_pages(w);
    gchar* d = NULL;
    for (guint i = 0; i < pages->len && d == NULL; i++) {
        GtkWidget* p = g_ptr_array_index(pages, i);
        if (f == view_of(p) || gtk_widget_is_ancestor(f, view_of(p))) d = g_strdup_printf("view of browser %u", i);
        else if (gtk_widget_is_ancestor(f, p)) d = g_strdup_printf("%s in browser %u", G_OBJECT_TYPE_NAME(f), i);
    }
    g_ptr_array_unref(pages);
    return d != NULL ? d : g_strdup(G_OBJECT_TYPE_NAME(f));
}

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkWidget* nbs[] = { w->app->notebook, w->nb2 };
    for (gint k = 0; k < 2; k++) {
        GtkNotebook* nb = GTK_NOTEBOOK(nbs[k]);
        g_string_append_printf(s, "%s current %d\n", k == 0 ? "preview" : "editor", gtk_notebook_get_current_page(nb));
        for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) page_state(s, w, nb, i);
    }
    gchar* f = focus_desc(w);
    g_string_append_printf(s, "focus %s panel %d kept %d %d available %d\n", f, gtk_widget_get_visible(w->app->viewer_box),
                           w->app->workspaces[0].browser_pages != NULL ? (gint)w->app->workspaces[0].browser_pages->len : -1,
                           w->app->workspaces[1].browser_pages != NULL ? (gint)w->app->workspaces[1].browser_pages->len : -1,
                           CALL(browser_available)());
    g_free(f);
    return g_string_free(s, FALSE);
}

static GtkWidget* find_popover(GtkWidget* root) {
    if (root == NULL) return NULL;
    if (GTK_IS_POPOVER(root) && gtk_widget_get_visible(root)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_popover(c);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* find_button(GtkWidget* root, const gchar* text) {
    if (root == NULL) return NULL;
    if (GTK_IS_BUTTON(root) && strcmp(label_of(root), text) == 0) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_button(c, text);
        if (f != NULL) return f;
    }
    return NULL;
}

/* Click button (1, 2, 3, 8, 9) at the middle of widget */
static void click(World* w, GtkWidget* widget, const gchar* button) {
    graphene_rect_t r;
    if (!gtk_widget_get_mapped(widget) || !gtk_widget_compute_bounds(widget, w->win, &r)) return;
    gchar* x = g_strdup_printf("%d", (gint)(r.origin.x + r.size.width / 2));
    gchar* y = g_strdup_printf("%d", (gint)(r.origin.y + r.size.height / 2));
    const gchar* move[] = { "mousemove", "--window", "%w", x, y, NULL };
    gtk_side_xdotool(w->win, move);
    const gchar* args[] = { "click", button, NULL };
    gtk_side_xdotool(w->win, args);
    g_free(x);
    g_free(y);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    static const gchar* const URIS[] = { "https://example.org/a", "file:///tmp/page.html", "about:blank", "" };
    static const gchar* const LOADS[] = { "https://example.org/b", "about:blank", "fake:create", "fake:ready",
                                          "fake:close", "fake:external", "fake:file", "file:///tmp/x.pdf" };
    static const gchar* const TYPED[] = { "example.org", "/tmp/notes.txt", "some words", "", "https://example.org/c" };
    static const gchar* const KEYS[] = { "ctrl+l", "F5", "Escape", "ctrl+Tab", "ctrl+shift+Tab", "ctrl+Next",
                                         "ctrl+Prior", "F6", "shift+F6", "a", "ctrl+shift+l" };
    for (guint r = 0; r < rounds; r++) {
        World w = { 0 };
        w.app = g_new0(AppData, 1);
        w.app->num_workspaces = 2;
        w.app->current_ws = 0;
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 500);
        w.app->window = GTK_WINDOW(w.win);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        w.app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(w.app->viewer_box, TRUE);
        w.app->notebook = gtk_notebook_new();
        gtk_widget_set_vexpand(w.app->notebook, TRUE);
        GtkWidget* fixed = gtk_label_new("preview");
        gtk_widget_set_name(fixed, "Preview");
        gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), fixed, gtk_label_new("Preview"));
        gtk_box_append(GTK_BOX(w.app->viewer_box), w.app->notebook);
        gtk_box_append(GTK_BOX(box), w.app->viewer_box);
        w.nb2 = gtk_notebook_new();
        gtk_widget_set_hexpand(w.nb2, TRUE);
        GtkWidget* ed = gtk_label_new("editor");
        gtk_widget_set_name(ed, "Editor");
        gtk_notebook_append_page(GTK_NOTEBOOK(w.nb2), ed, gtk_label_new("Editor"));
        gtk_box_append(GTK_BOX(box), w.nb2);
        w.other = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), w.other);
        app_events_subscribe(w.app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(w.app, APP_EVENT_LAYOUT_CHANGED, on_layout);
        app_events_subscribe(w.app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
        app_events_subscribe(w.app, APP_EVENT_FOCUS_NEXT_PANEL, on_next);
        app_events_subscribe(w.app, APP_EVENT_FOCUS_PREV_PANEL, on_prev);
        app_events_subscribe(w.app, APP_EVENT_STATUS_CHANGED, on_status);
        app_events_subscribe(w.app, APP_EVENT_ADD_BOOKMARK, on_bookmark);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state, &w);
        gtk_side_settle(w.win);
        gboolean hidden = FALSE; /* workspace 0's tabs put aside */
        guint steps = 4 + gtk_side_pick(14);
        for (guint s = 0; s < steps; s++) {
            GPtrArray* pages = browser_pages(&w);
            GtkWidget* page = pages->len > 0 ? g_ptr_array_index(pages, gtk_side_pick(pages->len)) : NULL;
            gint op = gtk_side_pick(26);
            gchar* what = NULL;
            if (page == NULL && op >= 6 && op != 19 && op != 20 && op != 21 && op != 22 && op != 23) op = 0;
            if (op < 3) {
                const gchar* uri = gtk_side_pick(3) == 0 ? NULL : GTK_SIDE_SOME(URIS);
                CALL(browser_open)(gtk_side_pick(20) ? w.app : NULL, uri);
                what = g_strdup_printf("open %s", uri != NULL ? uri : "NULL");
            } else if (op < 5) {
                gint k = gtk_side_pick(3);
                CALL(browser_new_tab_in)(w.app, k == 0 ? NULL : GTK_NOTEBOOK(k == 1 ? w.app->notebook : w.nb2));
                what = g_strdup_printf("new tab in %d", k);
            } else if (op == 5) {
                gint k = gtk_side_pick(3);
                const gchar* uri = gtk_side_pick(4) == 0 ? NULL : GTK_SIDE_SOME(URIS);
                GtkWidget* made = CALL(browser_open_in)(w.app, uri, k == 0 ? NULL : GTK_NOTEBOOK(k == 1 ? w.app->notebook : w.nb2));
                what = g_strdup_printf("open %s in %d: %s", uri != NULL ? uri : "NULL", k, made != NULL ? "a page" : "NULL");
            } else if (op == 6) {
                gboolean closed = CALL(browser_close_shown)(gtk_side_pick(20) ? w.app : NULL);
                what = g_strdup_printf("close shown: %d", closed);
            } else if (op < 9) {
                const gchar* uri = GTK_SIDE_SOME(LOADS);
                web_engine_load(view_of(page), uri);
                what = g_strdup_printf("page loads %s", uri);
            } else if (op == 9) {
                const gchar* t = GTK_SIDE_SOME(TYPED);
                gtk_editable_set_text(GTK_EDITABLE(bar_child(page, 3)), t);
                g_signal_emit_by_name(bar_child(page, 3), "activate");
                what = g_strdup_printf("typed %s", t);
            } else if (op == 10) {
                gint b = gtk_side_pick(3);
                g_signal_emit_by_name(bar_child(page, b), "clicked");
                what = g_strdup_printf("button %d", b);
            } else if (op < 14) {
                const gchar* key = GTK_SIDE_SOME(KEYS);
                const gchar* args[] = { "key", "--clearmodifiers", key, NULL };
                gtk_side_xdotool(w.win, args);
                what = g_strdup_printf("key %s", key);
            } else if (op < 16) {
                gint k = gtk_side_pick(3);
                gtk_widget_grab_focus(k == 0 ? bar_child(page, 3) : k == 1 ? view_of(page) : w.other);
                what = g_strdup_printf("focus %d", k);
            } else if (op == 16) {
                GtkNotebook* nb = GTK_NOTEBOOK(gtk_widget_get_ancestor(gtk_widget_get_parent(page), GTK_TYPE_NOTEBOOK));
                click(&w, gtk_notebook_get_tab_label(nb, page), "2");
                what = g_strdup("middle click on a tab");
            } else if (op == 17) {
                GtkNotebook* nb = GTK_NOTEBOOK(gtk_widget_get_ancestor(gtk_widget_get_parent(page), GTK_TYPE_NOTEBOOK));
                GtkWidget* tab = gtk_notebook_get_tab_label(nb, page);
                click(&w, tab, "3");
                gtk_side_settle(w.win);
                GtkWidget* pop = find_popover(tab);
                gint k = gtk_side_pick(3);
                GtkWidget* b = pop != NULL ? find_button(pop, k == 0 ? "Add Bookmark…" : "Close Tab") : NULL;
                if (b != NULL && k < 2) {
                    g_signal_emit_by_name(b, "clicked");
                } else if (pop != NULL) {
                    gtk_popover_popdown(GTK_POPOVER(pop));
                }
                what = g_strdup_printf("tab menu %s, %d", pop != NULL ? "shown" : "not shown", k);
            } else if (op == 18) {
                const gchar* b = gtk_side_pick(2) ? "8" : "9";
                click(&w, view_of(page), b);
                what = g_strdup_printf("mouse button %s on a page", b);
            } else if (op == 19) {
                gtk_widget_set_visible(w.app->viewer_box, FALSE);
                what = g_strdup("panel hidden");
            } else if (op == 20) {
                GtkNotebook* nb = GTK_NOTEBOOK(gtk_side_pick(2) ? w.app->notebook : w.nb2);
                gtk_notebook_set_current_page(nb, gtk_side_pick(gtk_notebook_get_n_pages(nb)));
                what = g_strdup("another page shown");
            } else if (op < 23) {
                if (!hidden) {
                    CALL(browser_workspace_hidden)(gtk_side_pick(20) ? w.app : NULL, &w.app->workspaces[0]);
                    hidden = TRUE;
                    what = g_strdup("workspace hidden");
                } else {
                    CALL(browser_workspace_shown)(w.app, gtk_side_pick(20) ? &w.app->workspaces[0] : NULL);
                    hidden = FALSE;
                    what = g_strdup("workspace shown");
                }
            } else if (op == 23) {
                gint k = gtk_side_pick(2);
                CALL(browser_workspace_removed)(w.app, &w.app->workspaces[k]);
                if (k == 0) hidden = FALSE;
                what = g_strdup_printf("workspace %d removed", k);
            } else {
                gint k = gtk_side_pick(3);
                web_engine_load(view_of(page), k == 0 ? "fake:create" : k == 1 ? "fake:close" : "https://example.org/d");
                gtk_side_settle(w.win);
                if (k == 0) web_engine_load(view_of(page), "fake:ready");
                what = g_strdup_printf("page %d then more", k);
            }
            g_ptr_array_unref(pages);
            gtk_side_settle(w.win);
            /* GTK's debug note on each frame drawn: as many as frames */
            g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
            gchar* label = g_strdup_printf("round %u step %u: %s", r, s, what);
            gchar* st = state(&w);
            gchar* full = g_strdup_printf("%s%s%s", st, events->str, gtk_side_logged());
            gtk_side_record(label, full);
            g_string_truncate(events, 0);
            g_free(full);
            g_free(st);
            g_free(label);
            g_free(what);
        }
        gtk_side_set_state(NULL, NULL);
        for (gint k = 0; k < 2; k++) g_clear_pointer(&w.app->workspaces[k].browser_pages, g_ptr_array_unref);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
        app_events_free(w.app);
        g_free(w.app->bookmark_add_target);
        g_free(w.app->bookmark_add_name);
        g_free(w.app);
        g_string_truncate(events, 0);
    }
}

int main(int argc, char** argv) {
    gint mode = argc >= 3 ? (atoi(argv[2]) - 1) % 4 : 0;
    const gchar* fakes = g_getenv("FAKE_WEBKIT_DIR");
    if (fakes == NULL) {
        g_printerr("FAKE_WEBKIT_DIR: build/tests/fake-webkit (make builds it with test_web_engine)\n");
        return 2;
    }
    gchar* dir = g_build_filename(fakes, mode == 3 ? "not-there" : "ok", NULL);
    g_setenv("LOOKINFILES_MODULEDIR", dir, TRUE);
    g_free(dir);
    return gtk_side_main(argc, argv, "browser", run);
}

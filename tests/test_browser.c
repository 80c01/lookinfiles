/* Unit tests of browser (rust/lookin/src/preview/browser.rs). Built with
 * WebKit, the engine is the stand-in module of test_web_engine
 * (tests/web_engine_fake.c, under tests/fake-webkit/ok): its views are
 * labels that record their calls and call the tab's callbacks as WebKit
 * would. A tab opened on an address or empty (the panel shown, the page
 * current, the focus in the page or the bar), in another notebook, not
 * shown; the bar, the title and the buttons following the page; an
 * address typed; the buttons; the keys (Ctrl+L, F5, Escape, Ctrl+Tab,
 * Ctrl+Page Down, F6); a middle click and the mouse's back button; the
 * tab menu's Add Bookmark…; a new window, ready to show, window.close(),
 * addresses for the default application; Ctrl+W; the workspaces. Without
 * an engine (no module, in a subprocess; or built without WebKit): the
 * default application, a notice for an empty tab. The default
 * application (gtk_uri_launcher_launch) and the gesture's button are
 * wrapped. Needs a display: skipped without one. */
#include "preview/browser.h"
#include "preview/web_engine.h"
#include "core/app_events.h"
#include "display_test.h"

#include <string.h>

static GString* calls; /* events, notices, launches */
static guint button = 1;

void __wrap_gtk_uri_launcher_launch(GtkUriLauncher* self, GtkWindow* parent, GCancellable* cancellable,
                                    GAsyncReadyCallback callback, gpointer data);
void __wrap_gtk_uri_launcher_launch(GtkUriLauncher* self, GtkWindow* parent, GCancellable* cancellable,
                                    GAsyncReadyCallback callback, gpointer data) {
    (void)parent;
    (void)cancellable;
    (void)callback;
    (void)data;
    g_string_append_printf(calls, "[launch %s]", gtk_uri_launcher_get_uri(self));
}

guint __wrap_gtk_gesture_single_get_current_button(GtkGestureSingle* gesture);
guint __wrap_gtk_gesture_single_get_current_button(GtkGestureSingle* gesture) {
    (void)gesture;
    return button;
}

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(calls, "[chrome]");
}
static void on_layout(AppData* app) {
    (void)app;
    g_string_append(calls, "[layout]");
}
static void on_rebuilt(AppData* app) {
    (void)app;
    g_string_append(calls, "[rebuilt]");
}
static void on_next(AppData* app) {
    (void)app;
    g_string_append(calls, "[next panel]");
}
static void on_prev(AppData* app) {
    (void)app;
    g_string_append(calls, "[previous panel]");
}
static void on_status(AppData* app) {
    const gchar* n = app_notice_get(app, NULL, NULL);
    g_string_append_printf(calls, "[notice %s]", n != NULL ? n : "NULL");
}
static void on_bookmark(AppData* app) {
    g_string_append_printf(calls, "[bookmark %s %s]", app->bookmark_add_target, app->bookmark_add_name);
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* nb2;
    GtkWidget* other;
} Fixture;

static void setup(Fixture* f) {
    calls = g_string_new(NULL);
    f->app = g_new0(AppData, 1);
    f->app->num_workspaces = 2;
    f->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(f->win), 800, 400);
    f->app->window = GTK_WINDOW(f->win);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_window_set_child(GTK_WINDOW(f->win), box);
    f->app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(f->app->viewer_box, TRUE);
    f->app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(f->app->notebook, TRUE);
    gtk_notebook_append_page(GTK_NOTEBOOK(f->app->notebook), gtk_label_new("preview"), NULL);
    gtk_box_append(GTK_BOX(f->app->viewer_box), f->app->notebook);
    gtk_box_append(GTK_BOX(box), f->app->viewer_box);
    f->nb2 = gtk_notebook_new();
    gtk_widget_set_hexpand(f->nb2, TRUE);
    gtk_notebook_append_page(GTK_NOTEBOOK(f->nb2), gtk_label_new("editor"), NULL);
    gtk_box_append(GTK_BOX(box), f->nb2);
    f->other = gtk_entry_new();
    gtk_box_append(GTK_BOX(box), f->other);
    app_events_subscribe(f->app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(f->app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(f->app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    app_events_subscribe(f->app, APP_EVENT_FOCUS_NEXT_PANEL, on_next);
    app_events_subscribe(f->app, APP_EVENT_FOCUS_PREV_PANEL, on_prev);
    app_events_subscribe(f->app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(f->app, APP_EVENT_ADD_BOOKMARK, on_bookmark);
    gtk_window_present(GTK_WINDOW(f->win));
    while (!gtk_widget_get_mapped(f->other)) g_main_context_iteration(NULL, TRUE);
}

static void spin(void) {
    while (g_main_context_iteration(NULL, FALSE)) {
    }
}

static void teardown(Fixture* f) {
    for (gint i = 0; i < 2; i++) g_clear_pointer(&f->app->workspaces[i].browser_pages, g_ptr_array_unref);
    gtk_window_destroy(GTK_WINDOW(f->win));
    spin();
    app_events_free(f->app);
    g_free(f->app->bookmark_add_target);
    g_free(f->app->bookmark_add_name);
    g_free(f->app);
    g_string_free(calls, TRUE);
}

static void expect(const gchar* want) {
    g_assert_cmpstr(calls->str, ==, want);
    g_string_truncate(calls, 0);
}

static GtkWidget* nth(GtkWidget* nb, gint i) {
    return gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), i);
}

static gint n_pages(GtkWidget* nb) {
    return gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb));
}

static gint current(GtkWidget* nb) {
    return gtk_notebook_get_current_page(GTK_NOTEBOOK(nb));
}

#ifdef HAVE_WEBKIT
static gchar* fakes; /* tests/fake-webkit next to this test */

/* A browser page's parts: the bar's children (back, forward, reload, the
 * address), the view, the tab's title */
static GtkWidget* bar_child(GtkWidget* page, gint n) {
    GtkWidget* c = gtk_widget_get_first_child(gtk_widget_get_first_child(page));
    for (gint i = 0; i < n && c != NULL; i++) c = gtk_widget_get_next_sibling(c);
    return c;
}
static GtkWidget* view_of(GtkWidget* page) {
    return gtk_widget_get_last_child(page);
}
static GtkWidget* tab_of(GtkWidget* nb, GtkWidget* page) {
    return gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), page);
}
static const gchar* title_of(GtkWidget* nb, GtkWidget* page) {
    return gtk_label_get_text(GTK_LABEL(gtk_widget_get_last_child(tab_of(nb, page))));
}
static const gchar* address(GtkWidget* page) {
    return gtk_editable_get_text(GTK_EDITABLE(bar_child(page, 3)));
}
static const gchar* view_calls(GtkWidget* page) {
    GString* s = g_object_get_data(G_OBJECT(view_of(page)), "calls");
    return s->str;
}
static void clear_calls(GtkWidget* page) {
    g_string_truncate(g_object_get_data(G_OBJECT(view_of(page)), "calls"), 0);
}

static gboolean focus_in(Fixture* f, GtkWidget* w) {
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(f->win));
    return focus != NULL && (focus == w || gtk_widget_is_ancestor(focus, w));
}

/* The page's key handler (the capture phase, before the page) */
static gboolean key(GtkWidget* page, guint keyval, GdkModifierType state) {
    gboolean done = FALSE;
    GListModel* list = gtk_widget_observe_controllers(page);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, state, &done);
        g_object_unref(c);
    }
    g_object_unref(list);
    return done;
}

/* Emit signal on the click gesture of w for button b */
static void gesture(GtkWidget* w, guint b, const gchar* signal) {
    GListModel* list = gtk_widget_observe_controllers(w);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        /* Not GTK's own gestures (the label's selection: bubble phase) */
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == b &&
            (b != 0 || gtk_event_controller_get_propagation_phase(GTK_EVENT_CONTROLLER(c)) == GTK_PHASE_CAPTURE)) {
            g_signal_emit_by_name(c, signal, 1, 1.0, 1.0);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
}

static GtkWidget* find_button(GtkWidget* root, const gchar* text) {
    if (GTK_IS_LABEL(root) && strcmp(gtk_label_get_text(GTK_LABEL(root)), text) == 0) {
        return gtk_widget_get_ancestor(root, GTK_TYPE_BUTTON);
    }
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* b = find_button(c, text);
        if (b != NULL) return b;
    }
    return NULL;
}

static GtkWidget* find_popover(GtkWidget* root) {
    if (GTK_IS_POPOVER(root) && gtk_widget_get_visible(root)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* p = find_popover(c);
        if (p != NULL) return p;
    }
    return NULL;
}

/* Until the condition, 5 s at most */
#define WAIT_FOR(cond)                                                              \
    do {                                                                            \
        gint64 end_ = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;                  \
        while (!(cond) && g_get_monotonic_time() < end_) g_main_context_iteration(NULL, FALSE); \
        g_assert_true(cond);                                                        \
    } while (0)

static void use_fake(void) {
    gchar* dir = g_build_filename(fakes, "ok", NULL);
    g_setenv("LOOKINFILES_MODULEDIR", dir, TRUE);
    g_free(dir);
}

static void test_open(void) {
    if (no_display()) return;
    use_fake();
    Fixture f;
    setup(&f);
    g_assert_true(browser_available());
    /* An address: the panel shown, the page current with the focus */
    gtk_widget_set_visible(f.app->viewer_box, FALSE);
    browser_open(f.app, "https://example.org/a");
    expect("[notice fake view 1][chrome][layout][chrome][rebuilt]");
    g_assert_true(gtk_widget_get_visible(f.app->viewer_box));
    g_assert_cmpint(n_pages(f.app->notebook), ==, 2);
    GtkWidget* a = nth(f.app->notebook, 1);
    g_assert_cmpint(current(f.app->notebook), ==, 1);
    spin();
    g_assert_true(focus_in(&f, view_of(a)));
    g_assert_cmpstr(view_calls(a), ==, "new related NULL;load https://example.org/a;");
    g_assert_cmpstr(browser_page_uri(a), ==, "https://example.org/a");
    g_assert_cmpstr(address(a), ==, "https://example.org/a");
    g_assert_cmpstr(title_of(f.app->notebook, a), ==, "fake view 1");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(tab_of(f.app->notebook, a)), ==, "fake view 1");
    g_assert_true(gtk_notebook_get_tab_reorderable(GTK_NOTEBOOK(f.app->notebook), a));
    g_assert_true(gtk_notebook_get_tab_detachable(GTK_NOTEBOOK(f.app->notebook), a));
    /* One load: loading (Stop), forward only */
    g_assert_false(gtk_widget_get_sensitive(bar_child(a, 0)));
    g_assert_true(gtk_widget_get_sensitive(bar_child(a, 1)));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(bar_child(a, 2)), ==, "Stop (Escape)");
    g_assert_cmpfloat(gtk_entry_get_progress_fraction(GTK_ENTRY(bar_child(a, 3))), ==, 0.25);
    /* Empty: the focus in the bar, "New Tab", no address */
    browser_open(f.app, NULL);
    expect("[notice fake view 2][chrome]");
    GtkWidget* b = nth(f.app->notebook, 2);
    spin();
    g_assert_true(focus_in(&f, bar_child(b, 3)));
    g_assert_cmpstr(title_of(f.app->notebook, b), ==, "New Tab");
    g_assert_null(browser_page_uri(b));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(bar_child(b, 2)), ==, "Reload (F5)");
    /* about:blank: no address either */
    web_engine_load(view_of(b), "about:blank");
    g_assert_null(browser_page_uri(b));
    g_assert_cmpstr(address(b), ==, "");
    /* In another notebook, shown; NULL: the preview notebook */
    browser_new_tab_in(f.app, GTK_NOTEBOOK(f.nb2));
    g_assert_cmpint(n_pages(f.nb2), ==, 2);
    g_assert_cmpint(current(f.nb2), ==, 1);
    browser_new_tab_in(f.app, NULL);
    g_assert_cmpint(n_pages(f.app->notebook), ==, 4);
    g_assert_cmpint(current(f.app->notebook), ==, 3);
    expect("[notice fake view 3][chrome][notice fake view 4][chrome]");
    /* Not shown; nothing without a notebook or an address */
    GtkWidget* c = browser_open_in(f.app, "https://example.org/c", GTK_NOTEBOOK(f.nb2));
    g_assert_true(c == nth(f.nb2, 2));
    g_assert_cmpint(current(f.nb2), ==, 1);
    g_assert_cmpstr(address(c), ==, "https://example.org/c");
    g_assert_null(browser_open_in(f.app, "https://example.org/c", NULL));
    g_assert_null(browser_open_in(f.app, NULL, GTK_NOTEBOOK(f.nb2)));
    g_assert_null(browser_open_in(NULL, "x", GTK_NOTEBOOK(f.nb2)));
    browser_open(NULL, "x");
    browser_new_tab_in(NULL, NULL);
    g_assert_null(browser_page_uri(f.other));
    g_assert_null(browser_page_uri(NULL));
    expect("[notice fake view 5][chrome]");
    teardown(&f);
}

static void test_page(void) {
    if (no_display()) return;
    use_fake();
    Fixture f;
    setup(&f);
    browser_open(f.app, "https://example.org/a");
    GtkWidget* a = nth(f.app->notebook, 1);
    spin();
    g_string_truncate(calls, 0);
    clear_calls(a);
    /* A second load: back only, done */
    web_engine_load(view_of(a), "https://example.org/b");
    g_assert_cmpstr(address(a), ==, "https://example.org/b");
    g_assert_true(gtk_widget_get_sensitive(bar_child(a, 0)));
    g_assert_false(gtk_widget_get_sensitive(bar_child(a, 1)));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(bar_child(a, 2)), ==, "Reload (F5)");
    g_assert_cmpfloat(gtk_entry_get_progress_fraction(GTK_ENTRY(bar_child(a, 3))), ==, 0.0);
    /* The address being edited is left alone */
    gtk_widget_grab_focus(bar_child(a, 3));
    gtk_editable_set_text(GTK_EDITABLE(bar_child(a, 3)), "typing");
    web_engine_load(view_of(a), "https://example.org/x");
    g_assert_cmpstr(address(a), ==, "typing");
    /* Escape in the bar: the address back, the focus in the page */
    g_assert_true(key(a, GDK_KEY_Escape, 0));
    g_assert_cmpstr(address(a), ==, "https://example.org/x");
    g_assert_true(focus_in(&f, view_of(a)));
    /* Typed and Enter: the address made a URI, loaded, the page focused */
    gtk_widget_grab_focus(bar_child(a, 3));
    gtk_editable_set_text(GTK_EDITABLE(bar_child(a, 3)), "example.org/typed");
    g_signal_emit_by_name(bar_child(a, 3), "activate");
    g_assert_true(focus_in(&f, view_of(a)));
    gtk_editable_set_text(GTK_EDITABLE(bar_child(a, 3)), "");
    g_signal_emit_by_name(bar_child(a, 3), "activate"); /* nothing */
    g_assert_cmpstr(view_calls(a), ==, "load https://example.org/b;load https://example.org/x;load https://example.org/typed;");
    clear_calls(a);
    /* The buttons: loads 4, loading: Stop */
    g_signal_emit_by_name(bar_child(a, 0), "clicked");
    g_signal_emit_by_name(bar_child(a, 1), "clicked");
    g_signal_emit_by_name(bar_child(a, 2), "clicked");
    web_engine_load(view_of(a), "https://example.org/d"); /* not loading */
    g_signal_emit_by_name(bar_child(a, 2), "clicked");
    g_assert_cmpstr(view_calls(a), ==, "back;forward;stop;load https://example.org/d;reload;");
    clear_calls(a);
    /* Keys: Ctrl+L to the bar, F5, Escape stops when loading, else passes */
    g_assert_true(key(a, GDK_KEY_l, GDK_CONTROL_MASK));
    g_assert_true(focus_in(&f, bar_child(a, 3)));
    gint from = -1, to = -1; /* the address selected */
    g_assert_true(gtk_editable_get_selection_bounds(GTK_EDITABLE(bar_child(a, 3)), &from, &to));
    g_assert_cmpint(from, ==, 0);
    g_assert_cmpint(to, ==, (gint)g_utf8_strlen(address(a), -1));
    gtk_widget_grab_focus(view_of(a));
    g_assert_true(key(a, GDK_KEY_L, GDK_CONTROL_MASK));
    g_assert_true(focus_in(&f, bar_child(a, 3)));
    gtk_widget_grab_focus(view_of(a));
    g_assert_false(key(a, GDK_KEY_l, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_true(key(a, GDK_KEY_F5, 0));
    g_assert_false(key(a, GDK_KEY_F5, GDK_CONTROL_MASK));
    g_assert_false(key(a, GDK_KEY_Escape, 0)); /* loads 5: not loading */
    web_engine_load(view_of(a), "https://example.org/e");
    web_engine_load(view_of(a), "https://example.org/f"); /* loads 7: loading */
    g_assert_true(key(a, GDK_KEY_Escape, 0));
    g_assert_false(key(a, GDK_KEY_a, 0));
    g_assert_cmpstr(view_calls(a), ==, "reload;load https://example.org/e;load https://example.org/f;stop;");
    clear_calls(a);
    /* F6, Shift+F6: the panels */
    g_assert_true(key(a, GDK_KEY_F6, 0));
    g_assert_true(key(a, GDK_KEY_F6, GDK_SHIFT_MASK));
    g_assert_false(key(a, GDK_KEY_F6, GDK_CONTROL_MASK));
    expect("[next panel][previous panel]");
    /* Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+Page Down / Up: the tabs (three) */
    gtk_notebook_append_page(GTK_NOTEBOOK(f.app->notebook), gtk_label_new("third"), NULL);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(f.app->notebook), 1);
    g_assert_true(key(a, GDK_KEY_Tab, GDK_CONTROL_MASK));
    g_assert_cmpint(current(f.app->notebook), ==, 2);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(f.app->notebook), 1);
    g_assert_true(key(a, GDK_KEY_ISO_Left_Tab, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_cmpint(current(f.app->notebook), ==, 0);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(f.app->notebook), 1);
    g_assert_true(key(a, GDK_KEY_Tab, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_cmpint(current(f.app->notebook), ==, 0);
    gtk_notebook_remove_page(GTK_NOTEBOOK(f.app->notebook), 2);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(f.app->notebook), 1);
    g_assert_true(key(a, GDK_KEY_Page_Up, GDK_CONTROL_MASK));
    g_assert_cmpint(current(f.app->notebook), ==, 0);
    g_assert_true(key(a, GDK_KEY_Page_Down, GDK_CONTROL_MASK));
    g_assert_cmpint(current(f.app->notebook), ==, 1);
    g_assert_false(key(a, GDK_KEY_Page_Down, 0));
    g_assert_false(key(a, GDK_KEY_Tab, 0));
    /* The mouse's back / forward buttons; another button left */
    button = 8;
    gesture(view_of(a), 0, "pressed");
    button = 9;
    gesture(view_of(a), 0, "pressed");
    button = 1;
    gesture(view_of(a), 0, "pressed");
    g_assert_cmpstr(view_calls(a), ==, "back;forward;");
    clear_calls(a);
    /* The title: the page's, else its address */
    g_assert_cmpstr(title_of(f.app->notebook, a), ==, gtk_label_get_text(GTK_LABEL(view_of(a))));
    web_engine_load(view_of(a), "file:///tmp/untitled.html");
    g_assert_cmpstr(title_of(f.app->notebook, a), ==, "file:///tmp/untitled.html");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(tab_of(f.app->notebook, a)), ==, "file:///tmp/untitled.html");
    teardown(&f);
}

static void test_windows(void) {
    if (no_display()) return;
    use_fake();
    Fixture f;
    setup(&f);
    browser_open(f.app, "https://example.org/a");
    browser_open(f.app, "https://example.org/z");
    GtkWidget* a = nth(f.app->notebook, 1);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(f.app->notebook), 0);
    spin();
    g_string_truncate(calls, 0);
    /* A new window: a tab after this one, its view related; shown when
     * ready */
    web_engine_load(view_of(a), "fake:create");
    g_assert_cmpint(n_pages(f.app->notebook), ==, 4);
    GtkWidget* n = nth(f.app->notebook, 2);
    const gchar* an = gtk_label_get_text(GTK_LABEL(view_of(a)));
    const gchar* nn = gtk_label_get_text(GTK_LABEL(view_of(n)));
    gchar* want = g_strdup_printf("new related %s;", an);
    g_assert_cmpstr(view_calls(n), ==, want);
    g_free(want);
    want = g_strdup_printf("load fake:create;created %s;", nn);
    g_assert_true(g_str_has_suffix(view_calls(a), want));
    g_free(want);
    g_assert_cmpint(current(f.app->notebook), ==, 0);
    web_engine_load(view_of(n), "fake:ready");
    g_assert_cmpint(current(f.app->notebook), ==, 2);
    spin();
    g_assert_true(focus_in(&f, view_of(n)));
    want = g_strdup_printf("[notice %s][chrome]", nn);
    expect(want);
    g_free(want);
    /* window.close(): closed once its call is over (the panels updated) */
    web_engine_load(view_of(n), "fake:close");
    g_assert_cmpint(n_pages(f.app->notebook), ==, 4);
    WAIT_FOR(n_pages(f.app->notebook) == 3);
    /* An address for the default application; a file not shown */
    web_engine_load(view_of(a), "fake:external");
    web_engine_load(view_of(a), "fake:file");
    expect("[chrome][rebuilt][launch fake:external][notice Not shown in the tab, opened with the default application: "
           "fake:file][launch fake:file]");
    teardown(&f);
}

static void test_close(void) {
    if (no_display()) return;
    use_fake();
    Fixture f;
    setup(&f);
    browser_open(f.app, "https://example.org/a");
    browser_open(f.app, "https://example.org/b");
    browser_new_tab_in(f.app, GTK_NOTEBOOK(f.nb2));
    spin();
    g_string_truncate(calls, 0);
    /* Ctrl+W: the tab with the focus (in the editor notebook) */
    g_assert_true(browser_close_shown(f.app));
    g_assert_cmpint(n_pages(f.nb2), ==, 1);
    /* Else the current page of the preview notebook, when mapped */
    gtk_widget_grab_focus(f.other);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(f.app->notebook), 1);
    g_assert_true(browser_close_shown(f.app));
    g_assert_cmpint(n_pages(f.app->notebook), ==, 2);
    gtk_widget_grab_focus(f.other);
    gtk_widget_set_visible(f.app->viewer_box, FALSE);
    g_assert_false(browser_close_shown(f.app));
    gtk_widget_set_visible(f.app->viewer_box, TRUE);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(f.app->notebook), 0);
    g_assert_false(browser_close_shown(f.app));
    g_assert_false(browser_close_shown(NULL));
    /* A middle click on the tab */
    GtkWidget* b = nth(f.app->notebook, 1);
    gesture(tab_of(f.app->notebook, b), GDK_BUTTON_MIDDLE, "released");
    g_assert_cmpint(n_pages(f.app->notebook), ==, 1);
    expect("[chrome][rebuilt][chrome][rebuilt][chrome][rebuilt]"); /* the panels updated after each */
    /* The tab menu: Add Bookmark… (after the menu), Close. GTK 4.14 under
     * Xvfb (GitHub CI) lays a popover out on no monitor and fails a GDK
     * assertion (see rust/lookin/tests/unit/canvas/canvas_menu.rs) */
    if (gtk_get_minor_version() < 18) {
        teardown(&f);
        return;
    }
    browser_open(f.app, "https://example.org/m");
    b = nth(f.app->notebook, 1);
    g_string_truncate(calls, 0);
    gesture(tab_of(f.app->notebook, b), GDK_BUTTON_SECONDARY, "pressed");
    GtkWidget* pop = find_popover(tab_of(f.app->notebook, b));
    g_assert_nonnull(pop);
    g_signal_emit_by_name(find_button(pop, "Add Bookmark…"), "clicked");
    WAIT_FOR(calls->len > 0);
    gchar* want = g_strdup_printf("[bookmark https://example.org/m %s]", gtk_label_get_text(GTK_LABEL(view_of(b))));
    expect(want);
    g_free(want);
    gesture(tab_of(f.app->notebook, b), GDK_BUTTON_SECONDARY, "pressed");
    pop = find_popover(tab_of(f.app->notebook, b));
    g_signal_emit_by_name(find_button(pop, "Close Tab"), "clicked");
    WAIT_FOR(n_pages(f.app->notebook) == 1);
    /* No page: nothing to bookmark */
    browser_open(f.app, NULL);
    b = nth(f.app->notebook, 1);
    g_string_truncate(calls, 0);
    gesture(tab_of(f.app->notebook, b), GDK_BUTTON_SECONDARY, "pressed");
    pop = find_popover(tab_of(f.app->notebook, b));
    g_signal_emit_by_name(find_button(pop, "Add Bookmark…"), "clicked");
    WAIT_FOR(calls->len > 0);
    expect("[notice This tab has no page to bookmark]");
    teardown(&f);
}

static void test_workspaces(void) {
    if (no_display()) return;
    use_fake();
    Fixture f;
    setup(&f);
    browser_open(f.app, "https://example.org/a");
    browser_open(f.app, "https://example.org/b");
    browser_new_tab_in(f.app, GTK_NOTEBOOK(f.nb2));
    GtkWidget* a = nth(f.app->notebook, 1);
    VirtualLayout* ws = &f.app->workspaces[0];
    /* Hidden: the preview notebook's tabs put aside, the others stay */
    browser_workspace_hidden(f.app, ws);
    g_assert_cmpint(n_pages(f.app->notebook), ==, 1);
    g_assert_cmpint(n_pages(f.nb2), ==, 2);
    g_assert_cmpuint(ws->browser_pages->len, ==, 2);
    g_assert_true(g_ptr_array_index(ws->browser_pages, 0) == a);
    /* Closed while aside (window.close()) */
    web_engine_load(view_of(a), "fake:close");
    WAIT_FOR(ws->browser_pages->len == 1);
    browser_workspace_hidden(f.app, &f.app->workspaces[1]); /* none: no array */
    g_assert_null(f.app->workspaces[1].browser_pages);
    /* Shown: back, last */
    g_string_truncate(calls, 0);
    browser_workspace_shown(f.app, ws);
    g_assert_null(ws->browser_pages);
    g_assert_cmpint(n_pages(f.app->notebook), ==, 2);
    g_assert_cmpstr(browser_page_uri(nth(f.app->notebook, 1)), ==, "https://example.org/b");
    expect("[chrome]");
    browser_workspace_shown(f.app, ws);
    browser_workspace_shown(NULL, ws);
    browser_workspace_hidden(f.app, NULL);
    /* Removed, the current one: its tabs go; another: its kept tabs go */
    f.app->current_ws = 0;
    browser_workspace_removed(f.app, ws);
    g_assert_cmpint(n_pages(f.app->notebook), ==, 1);
    browser_open(f.app, "https://example.org/c");
    browser_workspace_hidden(f.app, ws);
    browser_workspace_removed(f.app, &f.app->workspaces[1]);
    g_assert_nonnull(ws->browser_pages);
    f.app->current_ws = 1;
    browser_workspace_removed(f.app, ws);
    g_assert_null(ws->browser_pages);
    browser_workspace_removed(NULL, ws);
    teardown(&f);
}
#endif

/* No engine: an address to the default application, an empty tab a notice */
static void no_engine_body(void) {
    Fixture f;
    setup(&f);
    g_assert_false(browser_available());
    browser_open(f.app, "https://example.org/a");
    browser_open(f.app, NULL);
    browser_new_tab_in(f.app, GTK_NOTEBOOK(f.nb2));
    g_assert_null(browser_open_in(f.app, "https://example.org/a", GTK_NOTEBOOK(f.nb2)));
    g_assert_false(browser_close_shown(f.app));
#ifdef G_OS_WIN32
#define WHY "Browser tabs need the Microsoft Edge WebView2 Runtime and WebView2Loader.dll next to the program"
#else
#define WHY "Browser tabs need WebKitGTK 6.0 (install libwebkitgtk-6.0-dev and rebuild)"
#endif
    expect("[launch https://example.org/a][notice " WHY "][notice " WHY "]");
    g_assert_cmpint(n_pages(f.app->notebook), ==, 1);
    g_assert_cmpint(n_pages(f.nb2), ==, 1);
    teardown(&f);
}

static void test_no_engine(void) {
    if (no_display()) return;
#ifdef HAVE_WEBKIT
    if (g_test_subprocess()) {
        no_engine_body();
        return;
    }
    /* The module is opened once per process: a subprocess without it */
    gchar* dir = g_build_filename(fakes, "not-there", NULL);
    g_setenv("LOOKINFILES_MODULEDIR", dir, TRUE);
    g_free(dir);
    g_test_trap_subprocess(NULL, 0, G_TEST_SUBPROCESS_INHERIT_STDERR);
    g_test_trap_assert_passed();
#else
    no_engine_body();
#endif
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
#ifdef HAVE_WEBKIT
    gchar* tests_dir = g_path_get_dirname(argv[0]);
    fakes = g_build_filename(tests_dir, "fake-webkit", NULL);
    g_free(tests_dir);
    g_test_add_func("/browser/open", test_open);
    g_test_add_func("/browser/page", test_page);
    g_test_add_func("/browser/windows", test_windows);
    g_test_add_func("/browser/close", test_close);
    g_test_add_func("/browser/workspaces", test_workspaces);
#endif
    g_test_add_func("/browser/no_engine", test_no_engine);
    return g_test_run();
}

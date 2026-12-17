/* Unit tests of topbar (rust/lookin/src/chrome/topbar.rs): the hidden state
 * label and the breadcrumbs of update_path_label() (home, root, a deep
 * folder collapsed, rebuilt only when the folder changes), a breadcrumb
 * clicked (the files view back from bookmarks), the panel pills (shown /
 * hidden, at least one panel kept, their pill-active class), the global
 * mode pill and its menu, the folder history arrows and their menu, the
 * split and swap buttons, the timer and clock setters, topbar_free(). The
 * explorer and the clock are the real ones. Needs a display: skipped
 * without one. */
#include "chrome/topbar.h"
#include "core/app_events.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/nav_history.h"
#include "explorer/tree_nav.h"
#include "search/search.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* root;
static gchar* home;
static AppData* app;
static GtkWidget* win;
static GtkWidget* bar;
static GtkWidget* split;
static GString* events;

static GtkWidget* find_nth(GtkWidget* w, GType t, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_nth(c, t, n);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* nth(GtkWidget* w, GType t, gint n) {
    return find_nth(w, t, &n);
}

static GtkWidget* by_tip(GtkWidget* w, const gchar* tip) {
    if (g_strcmp0(gtk_widget_get_tooltip_text(w), tip) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = by_tip(c, tip);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The text of the labels of w, joined by spaces */
static gchar* texts(GtkWidget* w) {
    GString* s = g_string_new(NULL);
    for (gint i = 0;; i++) {
        GtkWidget* l = nth(w, GTK_TYPE_LABEL, i);
        if (l == NULL) break;
        if (s->len > 0) g_string_append_c(s, ' ');
        g_string_append(s, gtk_label_get_text(GTK_LABEL(l)));
    }
    return g_string_free(s, FALSE);
}

static void on_status(AppData* a) {
    (void)a;
    g_string_append(events, "[status]");
}
static void on_layout(AppData* a) {
    (void)a;
    g_string_append(events, "[layout]");
}
static void on_rebuilt(AppData* a) {
    (void)a;
    g_string_append(events, "[rebuilt]");
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* path_label(void) { return gtk_widget_get_first_child(bar); }
static GtkWidget* crumbs(void) { return gtk_widget_get_next_sibling(gtk_widget_get_next_sibling(path_label())); }

/* dir listed, the top bar updated for it once its scan is done (main.c
 * subscribes update_path_label() to APP_EVENT_CHROME_CHANGED) */
static void go(const gchar* dir) {
    reload_directory(app, dir);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (g_strcmp0(g_object_get_data(G_OBJECT(crumbs()), "built-dir"), dir) != 0 &&
           g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void setup(void) {
    if (app != NULL) return;
    events = g_string_new(NULL);
    app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->num_workspaces = 1;
    search_init(app);
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_tree_row_toggled), app);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->text_view);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_widget_set_size_request(scroll, 200, 200);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
    gtk_box_append(GTK_BOX(app->left_vbox), scroll);
    app->term_scroll = gtk_label_new("terminal");
    gtk_widget_set_visible(app->term_scroll, FALSE);
    GtkWidget* panels = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(panels), app->left_vbox);
    gtk_box_append(GTK_BOX(panels), app->viewer_box);
    gtk_box_append(GTK_BOX(panels), app->term_scroll);
    bar = topbar_new(app, gtk_label_new("ws"), gtk_button_new_with_label("layouts"), gtk_button_new_with_label("prefs"));
    split = topbar_split_button_new(app);
    GtkWidget* outer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(outer), bar);
    gtk_box_append(GTK_BOX(outer), split);
    gtk_box_append(GTK_BOX(outer), panels);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 1200, 400);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(outer));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, update_path_label);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    go(home);
    spin(50);
}

static void test_label(void) {
    if (no_display()) return;
    setup();
    go(home);
    app->sort_mode = 2;
    app->show_hidden = TRUE;
    g_string_truncate(events, 0);
    update_path_label(app);
    gchar* want = g_strdup_printf("Directory: %s   [sort: size] [hidden: on] [view: files]", home);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(path_label())), ==, want);
    g_free(want);
    g_assert_false(gtk_widget_get_visible(path_label()));
    g_assert_cmpstr(events->str, ==, "[status][layout]");
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    app->sort_mode = 0;
    app->show_hidden = FALSE;
    update_path_label(app);
    g_assert_true(g_str_has_suffix(gtk_label_get_text(GTK_LABEL(path_label())),
                                   "[sort: name] [hidden: off] [view: bookmarks]"));
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    update_path_label(app);
}

static void test_breadcrumbs(void) {
    if (no_display()) return;
    setup();
    gchar* deep = g_build_filename(home, "a", "b", NULL);
    go(deep);
    gchar* t = texts(crumbs());
    g_assert_cmpstr(t, ==, "~ › a › b");
    g_free(t);
    GtkWidget* last = gtk_widget_get_last_child(crumbs());
    g_assert_true(gtk_widget_has_css_class(last, "breadcrumb-current"));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(last), ==, deep);
    g_assert_cmpstr(g_object_get_data(G_OBJECT(last), "target-path"), ==, deep);
    /* Same folder: not rebuilt */
    update_path_label(app);
    g_assert_true(gtk_widget_get_last_child(crumbs()) == last);
    /* The ~ crumb: home */
    GtkWidget* first = gtk_widget_get_first_child(crumbs());
    g_assert_true(gtk_widget_has_css_class(first, "breadcrumb-item"));
    g_signal_emit_by_name(first, "clicked");
    g_assert_cmpstr(app->base_dir, ==, home);
    /* From bookmarks: back to the files view, even on the same folder */
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    g_signal_emit_by_name(gtk_widget_get_last_child(crumbs()), "clicked");
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_FILES);
    /* Outside home: from /, a deep one collapsed */
    gchar* outside = g_build_filename(root, "o1", "o2", "o3", "o4", "o5", "o6", NULL);
    go(outside);
    t = texts(crumbs());
    g_assert_true(g_str_has_prefix(t, "/ › … › "));
    g_assert_true(g_str_has_suffix(t, "o4 › o5 › o6"));
    g_free(t);
    go(home);
    g_free(outside);
    g_free(deep);
}

static void test_pills(void) {
    if (no_display()) return;
    setup();
    GtkWidget* files = by_tip(bar, "Show / Hide Explorer Panel");
    GtkWidget* preview = by_tip(bar, "Show / Hide Preview Panel");
    GtkWidget* term = by_tip(bar, "Show / Hide Terminal Panel (Ctrl+T)");
    g_assert_nonnull(files);
    g_assert_nonnull(preview);
    g_assert_nonnull(term);
    update_path_label(app);
    g_assert_true(gtk_widget_has_css_class(files, "pill-active"));
    g_assert_true(gtk_widget_has_css_class(preview, "pill-active"));
    g_assert_false(gtk_widget_has_css_class(term, "pill-active"));
    /* Explorer hidden, the preview focused */
    g_string_truncate(events, 0);
    g_signal_emit_by_name(files, "clicked");
    g_assert_false(gtk_widget_get_visible(app->left_vbox));
    g_assert_false(gtk_widget_has_css_class(files, "pill-active"));
    g_assert_true(gtk_widget_has_focus(app->text_view));
    g_assert_nonnull(strstr(events->str, "[rebuilt]"));
    /* The preview is the last panel: kept */
    g_signal_emit_by_name(preview, "clicked");
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    /* Explorer back, focused; then the preview hidden */
    g_signal_emit_by_name(files, "clicked");
    g_assert_true(gtk_widget_get_visible(app->left_vbox));
    g_assert_true(gtk_widget_has_focus(app->tree_view) || gtk_widget_is_ancestor(gtk_root_get_focus(GTK_ROOT(win)),
                                                                                  app->tree_view));
    g_signal_emit_by_name(preview, "clicked");
    g_assert_false(gtk_widget_get_visible(app->viewer_box));
    g_assert_false(gtk_widget_has_css_class(preview, "pill-active"));
    /* The explorer is the last panel: kept */
    g_signal_emit_by_name(files, "clicked");
    g_assert_true(gtk_widget_get_visible(app->left_vbox));
    g_signal_emit_by_name(preview, "clicked");
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    /* Split and swap: no tab, hidden */
    update_path_label(app);
    g_assert_false(gtk_widget_get_visible(gtk_widget_get_first_child(split)));
    g_assert_false(gtk_widget_get_visible(gtk_widget_get_last_child(split)));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(gtk_widget_get_first_child(split)), ==,
                    "Split Preview Tab from Main Panel");
}

static GtkWidget* popover_of(GtkWidget* w) {
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
}

static void test_mode(void) {
    if (no_display()) return;
    setup();
    GtkWidget* mode = by_tip(bar, "Global Mode: Keys of the Explorer and Preview, Mode of New Editor Tabs");
    g_assert_nonnull(mode);
    gchar* t = texts(mode);
    g_assert_cmpstr(t, ==, "Notepad");
    g_free(t);
    g_signal_emit_by_name(mode, "clicked");
    GtkWidget* pop = popover_of(mode);
    g_assert_nonnull(pop);
    t = texts(pop);
    g_assert_cmpstr(t, ==, "Global Mode Notepad Emacs Vim");
    g_free(t);
    g_assert_true(gtk_widget_has_css_class(nth(pop, GTK_TYPE_BUTTON, 0), "menu-item-current"));
    app->nav_prefix = 3;
    g_signal_emit_by_name(nth(pop, GTK_TYPE_BUTTON, 2), "clicked");
    g_assert_cmpint(app->default_editor_mode, ==, EDITOR_MODE_VIM);
    g_assert_cmpint(app->nav_prefix, ==, 0);
    spin(100); /* unparented at idle once closed */
    g_assert_null(popover_of(mode));
    t = texts(mode);
    g_assert_cmpstr(t, ==, "Vim");
    g_free(t);
    /* Changed elsewhere: the pill follows */
    app->default_editor_mode = EDITOR_MODE_EMACS;
    update_path_label(app);
    t = texts(mode);
    g_assert_cmpstr(t, ==, "Emacs");
    g_free(t);
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    update_path_label(app);
}

static void press_right(GtkWidget* w) {
    GListModel* ctl = gtk_widget_observe_controllers(w);
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY) {
            g_signal_emit_by_name(c, "pressed", 1, 1.0, 1.0);
        }
        g_object_unref(c);
    }
    g_object_unref(ctl);
}

static void test_history(void) {
    if (no_display()) return;
    setup();
    GtkWidget* back = by_tip(bar, "Back (Shift+H) — Right-Click: Folders Before");
    GtkWidget* fwd = by_tip(bar, "Forward (Shift+L) — Right-Click: Folders After");
    gchar* a = g_build_filename(home, "a", NULL);
    gchar* b = g_build_filename(home, "a", "b", NULL);
    go(home);
    go(a);
    go(b);
    g_assert_true(gtk_widget_get_sensitive(back));
    g_assert_false(gtk_widget_get_sensitive(fwd));
    /* Its menu: the folders before, a deleted one not pickable */
    press_right(back);
    GtkWidget* pop = popover_of(back);
    g_assert_nonnull(pop);
    GtkWidget* first = nth(pop, GTK_TYPE_BUTTON, 0);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(first), ==, a);
    gchar* t = texts(first);
    g_assert_cmpstr(t, ==, "a ~");
    g_free(t);
    g_signal_emit_by_name(nth(pop, GTK_TYPE_BUTTON, 1), "clicked");
    g_assert_cmpstr(app->base_dir, ==, home);
    g_assert_true(gtk_widget_get_sensitive(fwd));
    spin(100);
    g_assert_null(popover_of(back));
    /* Forward by the arrow */
    g_signal_emit_by_name(fwd, "clicked");
    g_assert_cmpstr(app->base_dir, ==, a);
    g_signal_emit_by_name(back, "clicked");
    g_assert_cmpstr(app->base_dir, ==, home);
    /* No folder after the last: no menu */
    g_signal_emit_by_name(fwd, "clicked");
    g_signal_emit_by_name(fwd, "clicked");
    press_right(fwd);
    g_assert_null(popover_of(fwd));
    g_free(a);
    g_free(b);
    go(home);
}

static void test_free(void) {
    if (no_display()) return;
    setup();
    topbar_set_timer(app, 5);
    topbar_set_timer_expiry(app, SETTINGS_EXPIRY_STOP);
    topbar_set_clock(app, &app->settings);
    g_assert_nonnull(app->topbar);
    topbar_free(app);
    g_assert_null(app->topbar);
    /* A new bar state: nothing to update but the events */
    g_string_truncate(events, 0);
    update_path_label(app);
    g_assert_cmpstr(events->str, ==, "[status][layout]");
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    root = g_dir_make_tmp("topbar-XXXXXX", NULL);
    home = g_build_filename(root, "home", NULL);
    g_setenv("HOME", home, TRUE);
    gchar* data = g_build_filename(root, ".data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_setenv("XDG_CONFIG_HOME", data, TRUE);
    gchar* b = g_build_filename(home, "a", "b", NULL);
    g_mkdir_with_parents(b, 0700);
    gchar* o = g_build_filename(root, "o1", "o2", "o3", "o4", "o5", "o6", NULL);
    g_mkdir_with_parents(o, 0700);
    g_free(o);
    g_free(b);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/topbar/label", test_label);
    g_test_add_func("/topbar/breadcrumbs", test_breadcrumbs);
    g_test_add_func("/topbar/pills", test_pills);
    g_test_add_func("/topbar/mode", test_mode);
    g_test_add_func("/topbar/history", test_history);
    g_test_add_func("/topbar/free", test_free);
    int status = g_test_run();
    const gchar* rm_argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(data);
    return status;
}

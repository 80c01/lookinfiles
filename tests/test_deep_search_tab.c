/* Unit tests of deep_search_tab (rust/lookin/src/search/deep_search_tab.rs
 * and deep_search_tab_form.rs): the tab shown on a folder (put after the
 * tool pages, made current, the name field focused), a search run by Enter
 * in a field and its summary, the form's errors (no folder, a missing one,
 * a size, a date, the depth, a regular expression, the sizes in the wrong
 * order), the criteria read back and a saved search run, the options that
 * exclude each other and their Alt keys, the category emptying the
 * extensions and typing in them setting it back, Reset, the folder buttons
 * (parent, the explorer's folder shown only when it differs), closing it
 * (Ctrl+W when shown, the close button, a middle click on its tab) and the
 * workspaces (put aside, back, removed); a search stopped by Escape right
 * after its start. Needs a display: skipped without one. */
#include "search/deep_search_tab.h"
#include "core/app_events.h"
#include "core/file_types.h"
#include "search/deep_query.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    gchar* dir;
} World;

static void write_file(const gchar* dir, const gchar* rel, const gchar* text) {
    gchar* p = g_build_filename(dir, rel, NULL);
    gchar* d = g_path_get_dirname(p);
    g_mkdir_with_parents(d, 0700);
    g_assert_true(g_file_set_contents(p, text, -1, NULL));
    g_free(d);
    g_free(p);
}

static World world_new(void) {
    g_setenv("LANGUAGE", "C", TRUE);
    World w;
    AppData* app = w.app = g_new0(AppData, 1);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(app->notebook, TRUE);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    app->help_page = gtk_label_new("help");
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->help_page, gtk_label_new("Help"));
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("other"), gtk_label_new("Other"));
    app->num_workspaces = 2;
    w.win = display_test_window(app->viewer_box);
    gtk_window_set_default_size(GTK_WINDOW(w.win), 1000, 700);
    app->window = GTK_WINDOW(w.win);
    w.dir = g_dir_make_tmp("dstab-XXXXXX", NULL);
    write_file(w.dir, "a.txt", "hello\n");
    write_file(w.dir, "b.c", "int x;\n");
    write_file(w.dir, "sub/c.txt", "hello world\n");
    write_file(w.dir, ".hidden.txt", "hello\n");
    app->base_dir = g_strdup(w.dir);
    return w;
}

static void world_free(World* w) {
    deep_search_tab_close(w->app);
    spin(100);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", w->dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(w->dir);
    g_free(w->app->base_dir);
    g_free(w->app);
}

/* The n-th widget of type t in w, depth first */
static GtkWidget* nth_of(GtkWidget* w, GType t, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = nth_of(c, t, n);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* nth(GtkWidget* w, GType t, gint n) {
    return nth_of(w, t, &n);
}

/* The fields in order: folder, name, extensions, content, sizes, dates,
 * exclude, depth */
enum { F_FOLDER, F_NAME, F_EXT, F_CONTENT, F_MIN, F_MAX, F_AFTER, F_BEFORE, F_EXCLUDE, F_DEPTH };

static GtkWidget* field(World* w, gint f) {
    return nth(w->app->deep_search_page, GTK_TYPE_ENTRY, f);
}

static void set_field(World* w, gint f, const gchar* text) {
    gtk_editable_set_text(GTK_EDITABLE(field(w, f)), text);
}

/* The widget whose tooltip is tip */
static GtkWidget* by_tip(GtkWidget* w, const gchar* tip) {
    if (g_strcmp0(gtk_widget_get_tooltip_text(w), tip) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = by_tip(c, tip);
        if (f != NULL) return f;
    }
    return NULL;
}

static void click(World* w, const gchar* tip) {
    GtkWidget* b = by_tip(w->app->deep_search_page, tip);
    g_assert_nonnull(b);
    g_signal_emit_by_name(b, "clicked");
}

/* The label with the CSS class css */
static GtkWidget* by_class(GtkWidget* w, const gchar* css) {
    if (GTK_IS_LABEL(w) && gtk_widget_has_css_class(w, css)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = by_class(c, css);
        if (f != NULL) return f;
    }
    return NULL;
}

static const gchar* status(World* w) {
    return gtk_label_get_text(GTK_LABEL(by_class(w->app->deep_search_page, "ds-status")));
}

/* The error under the form, NULL when hidden */
static const gchar* error_text(World* w) {
    GtkWidget* e = by_class(w->app->deep_search_page, "ds-error");
    return gtk_widget_get_visible(e) ? gtk_label_get_text(GTK_LABEL(e)) : NULL;
}

static GtkWidget* stop_button(World* w) {
    return by_tip(w->app->deep_search_page, "Stop the Search (Escape)");
}

/* The search's end (up to 10 s) */
static void wait_end(World* w) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (gtk_widget_get_visible(stop_button(w)) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_false(gtk_widget_get_visible(stop_button(w)));
    spin(20);
}

/* Enter in the name field, then the search's end */
static void search_and_wait(World* w) {
    g_signal_emit_by_name(field(w, F_NAME), "activate");
    wait_end(w);
}

static gboolean page_key(World* w, guint keyval, GdkModifierType state) {
    GListModel* ctl = gtk_widget_observe_controllers(w->app->deep_search_page);
    GtkEventController* keys = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) keys = c;
        g_object_unref(c);
    }
    g_object_unref(ctl);
    g_assert_nonnull(keys);
    gboolean handled = FALSE;
    g_signal_emit_by_name(keys, "key-pressed", keyval, 0, state, &handled);
    return handled;
}

static GtkToggleButton* option(World* w, const gchar* tip) {
    return GTK_TOGGLE_BUTTON(by_tip(w->app->deep_search_page, tip));
}

static gboolean has_focus(World* w, GtkWidget* target) {
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(w->win));
    return f != NULL && (f == target || gtk_widget_is_ancestor(f, target));
}

static void test_show_and_search(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    gtk_widget_set_visible(app->viewer_box, FALSE);
    deep_search_tab_show(NULL, w.dir);
    deep_search_tab_show(app, NULL);
    g_assert_null(app->deep_search_page);
    deep_search_tab_show(app, w.dir);
    spin(50);
    g_assert_nonnull(app->deep_search_page);
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_assert_cmpint(gtk_notebook_page_num(nb, app->deep_search_page), ==, 2); /* after the help page */
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 2);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_FOLDER))), ==, w.dir);
    g_assert_true(has_focus(&w, field(&w, F_NAME)));
    g_assert_cmpstr(status(&w), ==, "Fill in the criteria, then press Enter");
    g_assert_true(gtk_check_button_get_active(GTK_CHECK_BUTTON(nth(app->deep_search_page, GTK_TYPE_CHECK_BUTTON, 1))));
    g_assert_false(page_key(&w, GDK_KEY_F5, GDK_CONTROL_MASK)); /* with Ctrl: not ours */
    g_assert_cmpstr(status(&w), ==, "Fill in the criteria, then press Enter");
    /* The folder is the explorer's: no button to put it back */
    g_assert_false(gtk_widget_get_visible(by_tip(app->deep_search_page, "Use the Explorer's Folder")));
    /* Names with "txt" (not the hidden one) */
    set_field(&w, F_NAME, "txt");
    search_and_wait(&w);
    g_assert_true(g_str_has_prefix(status(&w), "2 found · 4 entries in 2 folders · "));
    g_assert_true(g_regex_match_simple(" · [0-9]+\\.[0-9] s$", status(&w), 0, 0)); /* under a minute */
    g_assert_true(gtk_widget_get_visible(by_tip(app->deep_search_page, "Search (Enter / F5)")));
    /* Hidden ones too, with a content: "read" counted */
    gtk_check_button_set_active(GTK_CHECK_BUTTON(nth(app->deep_search_page, GTK_TYPE_CHECK_BUTTON, 0)), TRUE);
    set_field(&w, F_CONTENT, "hello");
    search_and_wait(&w);
    g_assert_true(g_str_has_prefix(status(&w), "3 found · 5 entries in 2 folders · 24 bytes read · "));
    /* F5 searches again; files only, depth 1 */
    gtk_drop_down_set_selected(GTK_DROP_DOWN(nth(app->deep_search_page, GTK_TYPE_DROP_DOWN, 1)), 1);
    set_field(&w, F_DEPTH, "1");
    set_field(&w, F_CONTENT, "");
    g_assert_true(page_key(&w, GDK_KEY_F5, 0));
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (gtk_widget_get_visible(stop_button(&w)) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_true(g_str_has_prefix(status(&w), "2 found · "));
    g_assert_false(page_key(&w, GDK_KEY_Escape, 0)); /* nothing running */
    /* Showing it on another folder keeps the criteria */
    gchar* sub = g_build_filename(w.dir, "sub", NULL);
    deep_search_tab_show(app, sub);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_FOLDER))), ==, sub);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_NAME))), ==, "txt");
    /* Not the explorer's folder any more: the button shows, and puts it back */
    g_assert_true(gtk_widget_get_visible(by_tip(app->deep_search_page, "Use the Explorer's Folder")));
    click(&w, "Use the Explorer's Folder");
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_FOLDER))), ==, w.dir);
    g_assert_false(gtk_widget_get_visible(by_tip(app->deep_search_page, "Use the Explorer's Folder")));
    set_field(&w, F_FOLDER, sub);
    click(&w, "Parent Folder");
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_FOLDER))), ==, w.dir);
    /* The explorer moved: the button shows after the sync */
    g_free(app->base_dir);
    app->base_dir = g_strdup(sub);
    deep_search_tab_sync_folder(app);
    g_assert_true(gtk_widget_get_visible(by_tip(app->deep_search_page, "Use the Explorer's Folder")));
    /* No explorer folder: no button */
    g_free(app->base_dir);
    app->base_dir = g_strdup("");
    deep_search_tab_sync_folder(app);
    g_assert_false(gtk_widget_get_visible(by_tip(app->deep_search_page, "Use the Explorer's Folder")));
    g_free(app->base_dir);
    app->base_dir = g_strdup(sub);
    /* Opened again: the folder typed kept */
    g_assert_true(deep_search_tab_open(app) == app->deep_search_page);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_FOLDER))), ==, w.dir);
    g_free(sub);
    /* Reset: the criteria back, the folder kept */
    gtk_widget_grab_focus(field(&w, F_DEPTH));
    click(&w, "Reset the Criteria and the Results");
    g_assert_true(has_focus(&w, field(&w, F_NAME)));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_NAME))), ==, "");
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_DEPTH))), ==, "");
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_FOLDER))), ==, w.dir);
    g_assert_cmpstr(status(&w), ==, "Fill in the criteria, then press Enter");
    g_assert_false(gtk_check_button_get_active(GTK_CHECK_BUTTON(nth(app->deep_search_page, GTK_TYPE_CHECK_BUTTON, 0))));
    g_assert_true(gtk_check_button_get_active(GTK_CHECK_BUTTON(nth(app->deep_search_page, GTK_TYPE_CHECK_BUTTON, 1))));
    world_free(&w);
}

static void assert_error(World* w, gint f, const gchar* prefix) {
    search_and_wait(w);
    g_assert_nonnull(error_text(w));
    g_assert_true(g_str_has_prefix(error_text(w), prefix));
    if (f >= 0) {
        g_assert_true(gtk_widget_has_css_class(field(w, f), "error"));
        g_assert_true(has_focus(w, field(w, f))); /* the field to fix */
    }
}

static void test_errors(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    g_assert_nonnull(deep_search_tab_open(app));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_FOLDER))), ==, w.dir);
    set_field(&w, F_FOLDER, "  ");
    assert_error(&w, F_FOLDER, "Type the folder to search");
    set_field(&w, F_FOLDER, "/no/such/folder");
    assert_error(&w, F_FOLDER, "No such folder: /no/such/folder");
    set_field(&w, F_FOLDER, w.dir);
    set_field(&w, F_MIN, "abc");
    assert_error(&w, F_MIN, "Not a size: abc (sizes look like");
    g_assert_false(gtk_widget_has_css_class(field(&w, F_FOLDER), "error")); /* cleared */
    set_field(&w, F_MIN, "10M");
    set_field(&w, F_MAX, "1k");
    assert_error(&w, -1, "The minimum size is over the maximum");
    set_field(&w, F_MAX, "");
    set_field(&w, F_BEFORE, "soon");
    assert_error(&w, F_BEFORE, "Not a date: soon (dates look like");
    set_field(&w, F_BEFORE, "");
    set_field(&w, F_MIN, "");
    set_field(&w, F_DEPTH, "0");
    assert_error(&w, F_DEPTH, "The depth is a number of levels");
    set_field(&w, F_DEPTH, " 2x");
    assert_error(&w, F_DEPTH, "The depth is a number of levels");
    set_field(&w, F_DEPTH, "10001");
    assert_error(&w, F_DEPTH, "The depth is a number of levels");
    set_field(&w, F_DEPTH, "10000");
    search_and_wait(&w);
    g_assert_null(error_text(&w));
    g_assert_false(gtk_widget_has_css_class(field(&w, F_DEPTH), "error")); /* cleared */
    set_field(&w, F_DEPTH, " 3 ");
    gtk_toggle_button_set_active(option(&w, "Regular Expression, PCRE Syntax (Alt+R)"), TRUE);
    set_field(&w, F_CONTENT, "(");
    assert_error(&w, F_CONTENT, "Invalid regular expression: ");
    SavedDeepSearch s;
    g_assert_false(deep_search_tab_read_saved(app, &s)); /* the error shown */
    set_field(&w, F_CONTENT, "hel+o");
    search_and_wait(&w);
    g_assert_null(error_text(&w));
    g_assert_true(g_str_has_prefix(status(&w), "2 found · "));
    world_free(&w);
}

static void test_saved(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    SavedDeepSearch s;
    g_assert_false(deep_search_tab_read_saved(app, &s)); /* no tab */
    saved_deep_search_init(&s);
    s.use_current_folder = TRUE;
    s.name = g_strdup("c");
    s.family = FILE_FAMILY_CODE;
    s.extensions = g_strdup("txt"); /* a category wins */
    s.content_opts.regex = TRUE;
    s.content_opts.fuzzy = TRUE; /* not with a regex */
    s.kind = DEEP_KIND_FILES;
    s.depth = g_strdup("4");
    s.exclude = g_strdup("sub");
    s.one_filesystem = FALSE;
    deep_search_tab_run_saved(app, &s);
    saved_deep_search_clear(&s);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (gtk_widget_get_visible(stop_button(&w)) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_FOLDER))), ==, w.dir);
    g_assert_true(g_str_has_prefix(status(&w), "1 found · ")); /* b.c */
    g_assert_true(gtk_widget_has_css_class(field(&w, F_EXT), "ds-off"));
    SavedDeepSearch back;
    g_assert_true(deep_search_tab_read_saved(app, &back));
    g_assert_cmpstr(back.folder, ==, w.dir);
    g_assert_false(back.use_current_folder);
    g_assert_cmpstr(back.name, ==, "c");
    g_assert_cmpint(back.family, ==, FILE_FAMILY_CODE);
    g_assert_null(back.extensions);
    g_assert_true(back.content_opts.regex);
    g_assert_false(back.content_opts.fuzzy);
    g_assert_cmpint(back.kind, ==, DEEP_KIND_FILES);
    g_assert_cmpstr(back.depth, ==, "4");
    g_assert_cmpstr(back.exclude, ==, "sub");
    g_assert_null(back.content);
    g_assert_false(back.one_filesystem);
    saved_deep_search_clear(&back);
    /* Typing extensions sets "Any category" back; spaces stripped */
    set_field(&w, F_EXT, " txt ");
    g_assert_false(gtk_widget_has_css_class(field(&w, F_EXT), "ds-off"));
    set_field(&w, F_FOLDER, "");
    g_assert_true(deep_search_tab_read_saved(app, &back));
    g_assert_cmpint(back.family, ==, -1);
    g_assert_cmpstr(back.extensions, ==, "txt");
    g_assert_null(back.folder);
    g_assert_true(back.use_current_folder);
    saved_deep_search_clear(&back);
    /* The explorer's folder asked: the folder saved left aside */
    saved_deep_search_init(&s);
    s.use_current_folder = TRUE;
    s.folder = g_build_filename(w.dir, "sub", NULL);
    deep_search_tab_run_saved(app, &s);
    saved_deep_search_clear(&s);
    wait_end(&w);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_FOLDER))), ==, w.dir);
    /* The category again empties them */
    gtk_drop_down_set_selected(GTK_DROP_DOWN(nth(app->deep_search_page, GTK_TYPE_DROP_DOWN, 0)), 2);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_EXT))), ==, "");
    world_free(&w);
}

static void test_options(void) {
    if (no_display()) return;
    World w = world_new();
    deep_search_tab_show(w.app, w.dir);
    GtkToggleButton* regex = option(&w, "Regular Expression, PCRE Syntax (Alt+R)");
    GtkToggleButton* fuzzy = option(&w, "Letters in Order, Not Next to Each Other: edvim Finds editor_vim (Alt+L)");
    GtkToggleButton* word = option(&w, "Whole Word (Alt+W)");
    GtkToggleButton* match = option(&w, "Match Case (Alt+M)");
    g_assert_true(page_key(&w, GDK_KEY_r, GDK_ALT_MASK));
    g_assert_true(gtk_toggle_button_get_active(regex));
    g_assert_true(page_key(&w, GDK_KEY_L, GDK_ALT_MASK)); /* any case */
    g_assert_true(gtk_toggle_button_get_active(fuzzy));
    g_assert_false(gtk_toggle_button_get_active(regex));
    g_assert_false(gtk_widget_get_sensitive(GTK_WIDGET(word)));
    g_assert_true(page_key(&w, GDK_KEY_w, GDK_ALT_MASK)); /* taken, nothing done */
    g_assert_false(gtk_toggle_button_get_active(word));
    g_assert_true(page_key(&w, GDK_KEY_m, GDK_ALT_MASK));
    g_assert_true(gtk_toggle_button_get_active(match));
    g_assert_false(page_key(&w, GDK_KEY_x, GDK_ALT_MASK));
    g_assert_false(page_key(&w, GDK_KEY_m, GDK_ALT_MASK | GDK_CONTROL_MASK));
    gtk_toggle_button_set_active(regex, TRUE);
    g_assert_false(gtk_toggle_button_get_active(fuzzy));
    g_assert_true(gtk_widget_get_sensitive(GTK_WIDGET(word)));
    world_free(&w);
}

/* Stopped right after the start (thousands of entries to go): the
 * buttons while it runs, then the status says so */
static void test_stop(void) {
    if (no_display()) return;
    World w = world_new();
    for (gint i = 0; i < 4000; i++) {
        gchar* rel = g_strdup_printf("many/d%02d/f%04d", i / 100, i);
        write_file(w.dir, rel, "");
        g_free(rel);
    }
    deep_search_tab_show(w.app, w.dir);
    set_field(&w, F_NAME, "zzz");
    g_signal_emit_by_name(field(&w, F_NAME), "activate");
    g_assert_true(gtk_widget_get_visible(stop_button(&w)));
    g_assert_false(gtk_widget_get_visible(by_tip(w.app->deep_search_page, "Search (Enter / F5)")));
    g_assert_cmpstr(status(&w), ==, "Searching…");
    g_assert_true(gtk_widget_get_visible(by_class(w.app->deep_search_page, "ds-current")));
    g_assert_true(page_key(&w, GDK_KEY_Escape, 0)); /* running: stopped */
    wait_end(&w);
    g_assert_true(g_str_has_suffix(status(&w), " · stopped before the end"));
    g_assert_false(gtk_widget_get_visible(by_class(w.app->deep_search_page, "ds-current")));
    world_free(&w);
}

static gint chrome;
static void on_chrome(AppData* app) {
    (void)app;
    chrome++;
}

static void test_close_and_workspaces(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    deep_search_tab_show(app, w.dir);
    spin(30);
    /* Ctrl+W: closed when shown */
    gtk_notebook_set_current_page(nb, 0);
    gtk_window_set_focus(GTK_WINDOW(w.win), NULL);
    g_assert_false(deep_search_tab_close_shown(app));
    g_assert_nonnull(app->deep_search_page);
    gtk_notebook_set_current_page(nb, gtk_notebook_page_num(nb, app->deep_search_page));
    gtk_widget_set_visible(app->viewer_box, FALSE); /* current but not shown */
    spin(30);
    g_assert_false(deep_search_tab_close_shown(app));
    gtk_widget_set_visible(app->viewer_box, TRUE);
    spin(30);
    chrome = 0;
    g_assert_true(deep_search_tab_close_shown(app));
    g_assert_null(app->deep_search_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    g_assert_cmpint(chrome, ==, 1);
    g_assert_false(deep_search_tab_close_shown(app));
    /* The close button */
    deep_search_tab_show(app, w.dir);
    spin(30);
    click(&w, "Close Deep Search");
    g_assert_null(app->deep_search_page);
    /* A middle click on its tab */
    deep_search_tab_show(app, w.dir);
    spin(30);
    GtkWidget* label = gtk_notebook_get_tab_label(nb, app->deep_search_page);
    GListModel* ctl = gtk_widget_observe_controllers(label);
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_MIDDLE) {
            g_signal_emit_by_name(c, "released", 1, 1.0, 1.0);
        }
        g_object_unref(c);
    }
    g_object_unref(ctl);
    g_assert_null(app->deep_search_page);
    /* Workspaces: aside and back, the criteria kept */
    deep_search_tab_show(app, w.dir);
    set_field(&w, F_NAME, "kept");
    GtkWidget* page = app->deep_search_page;
    deep_search_tab_workspace_hidden(app, &app->workspaces[0]);
    g_assert_null(app->deep_search_page);
    g_assert_true(app->workspaces[0].deep_search_page == page);
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, -1);
    deep_search_tab_workspace_shown(app, &app->workspaces[0]);
    g_assert_true(app->deep_search_page == page);
    g_assert_null(app->workspaces[0].deep_search_page);
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, 2);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(field(&w, F_NAME))), ==, "kept");
    /* Removed: the one shown goes, the one aside too */
    app->current_ws = 1;
    deep_search_tab_workspace_removed(app, &app->workspaces[0]); /* not the one shown */
    g_assert_true(app->deep_search_page == page);
    deep_search_tab_workspace_removed(app, &app->workspaces[1]);
    g_assert_null(app->deep_search_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    g_assert_nonnull(deep_search_tab_open(app));
    deep_search_tab_workspace_hidden(app, &app->workspaces[0]);
    deep_search_tab_workspace_removed(app, &app->workspaces[0]);
    g_assert_null(app->workspaces[0].deep_search_page);
    deep_search_tab_workspace_hidden(NULL, NULL);
    deep_search_tab_workspace_shown(app, &app->workspaces[0]); /* nothing aside */
    g_assert_null(app->deep_search_page);
    g_assert_null(deep_search_tab_open(NULL));
    app_events_free(app);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/deep_search_tab/show_and_search", test_show_and_search);
    g_test_add_func("/deep_search_tab/errors", test_errors);
    g_test_add_func("/deep_search_tab/saved", test_saved);
    g_test_add_func("/deep_search_tab/options", test_options);
    g_test_add_func("/deep_search_tab/stop", test_stop);
    g_test_add_func("/deep_search_tab/close_and_workspaces", test_close_and_workspaces);
    return g_test_run();
}

/* Unit tests of status_bar (rust/lookin/src/chrome/status_bar.rs): the
 * explorer bar, the top-bar notice and the preview bar over a real
 * explorer of a Git repository of the test (git_utils, git_state,
 * preview_state, preview_location are the real ones). The branch with its
 * changes and upstream counts, and its tooltip; the sort label (clamped)
 * and its click; the notice in the explorer bar or in the top bar, with or
 * without Undo; the preview bar of a selected file, folder and bookmark
 * (size, type, encoding, date), of an editor tab's file, and only under
 * the preview page; the location at the cursor; the branches popover
 * (rows, Ctrl+Q, a checkout); status_bar_free(). Needs a display:
 * skipped without one. */
#include "chrome/status_bar.h"
#include "core/app_events.h"
#include "core/file_types.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/file_moves.h"
#include "explorer/tree_nav.h"
#include "git/git_state.h"
#include "preview/preview_doc.h"
#include "preview/preview_location.h"
#include "preview/preview_state.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>
#include <utime.h>

static gchar* root;
static AppData* app;
static GtkWidget* win;
static GtkWidget* explorer_bar;
static GtkWidget* notice_box;
static GtkWidget* preview_bar;
static GString* events;
static gboolean have_git;

static void on_status(AppData* a) {
    g_string_append(events, "[status]");
    update_status_bar(a);
}
static void on_quit(AppData* a) {
    (void)a;
    g_string_append(events, "[quit]");
}
static void on_git(AppData* a) {
    (void)a;
    g_string_append(events, "[git]");
}
static void on_location(AppData* a) {
    status_bar_show_location(a);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static ExplorerRow* row_named(const gchar* name);

/* The folder listed again, its scan waited for */
static void reload(void) {
    reload_directory(app, root);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (row_named("big.bin") == NULL && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    spin(50);
}

static void write_file(const gchar* rel, const gchar* text, gssize len) {
    gchar* p = g_build_filename(root, rel, NULL);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(p, text, len, NULL);
    struct utimbuf t = {1000000000, 1000000000};
    utime(p, &t);
    g_free(dir);
    g_free(p);
}

static gboolean git(const gchar* args) {
    gchar* cmd = g_strdup_printf("git -C '%s' -c user.name=t -c user.email=t@t -c init.defaultBranch=main %s", root,
                                 args);
    gint status = 0;
    gboolean ok = g_spawn_command_line_sync(cmd, NULL, NULL, &status, NULL) && status == 0;
    g_free(cmd);
    return ok;
}

/* The n-th child of w */
static GtkWidget* child(GtkWidget* w, gint n) {
    GtkWidget* c = gtk_widget_get_first_child(w);
    for (gint i = 0; i < n && c != NULL; i++) c = gtk_widget_get_next_sibling(c);
    return c;
}

static GtkWidget* branch(void) { return child(explorer_bar, 0); }
static GtkWidget* notice(void) { return child(explorer_bar, 1); }
static GtkWidget* undo(void) { return child(explorer_bar, 2); }
static GtkWidget* sort(void) { return child(explorer_bar, 3); }
/* Preview bar: selection, location, spacer, size, mtime, type, encoding */
static GtkWidget* pv(gint n) { return child(preview_bar, n); }

static const gchar* text(GtkWidget* label) {
    return gtk_label_get_text(GTK_LABEL(label));
}

static void setup(void) {
    if (app != NULL) return;
    events = g_string_new(NULL);
    app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->num_workspaces = 1;
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_tree_row_toggled), app);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->text_view, gtk_label_new("Preview"));
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("2"), gtk_label_new("Two"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    preview_bar = create_preview_bar(app);
    gtk_box_append(GTK_BOX(app->viewer_box), preview_bar);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_widget_set_size_request(scroll, 300, 300);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
    gtk_box_append(GTK_BOX(app->left_vbox), scroll);
    explorer_bar = create_explorer_bar(app);
    gtk_box_append(GTK_BOX(app->left_vbox), explorer_bar);
    notice_box = create_topbar_notice(app);
    GtkWidget* outer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(outer), notice_box);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->left_vbox);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    gtk_box_append(GTK_BOX(outer), box);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 800, 500);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(outer));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(app, APP_EVENT_QUIT, on_quit);
    app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, on_git);
    app_events_subscribe(app, APP_EVENT_PREVIEW_LOCATION, on_location);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    app->base_dir = g_strdup(root);
    reload();
}

static ExplorerRow* row_named(const gchar* name) {
    ExplorerRow* r = explorer_tree_get_root(app->tree);
    for (guint i = 0; i < explorer_row_n_children(r); i++) {
        ExplorerRow* c = explorer_row_child(r, i);
        if (g_strcmp0(c->name, name) == 0) return c;
    }
    return NULL;
}

static void set_git(gboolean changes, gboolean upstream, guint ahead, guint behind) {
    git_state_free(app->git_state);
    GHashTable* statuses = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
    if (changes) g_hash_table_insert(statuses, g_build_filename(root, "a.txt", NULL), g_strdup("M"));
    app->git_state = git_state_new(statuses, root, upstream, ahead, behind);
}

static void test_branch(void) {
    if (no_display()) return;
    setup();
    if (!have_git) {
        g_test_skip("no git");
        return;
    }
    set_git(FALSE, FALSE, 0, 0);
    update_status_bar(app);
    g_assert_true(gtk_widget_get_visible(branch()));
    g_assert_cmpstr(text(branch()), ==, "⎇ main");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(branch()), ==, "Git Branch: main\nClick to view branches");
    set_git(TRUE, TRUE, 2, 1);
    update_status_bar(app);
    g_assert_cmpstr(text(branch()), ==, "⎇ main * ↑2 ↓1");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(branch()), ==,
                    "Git Branch: main (uncommitted modifications)\n2 commits ahead, 1 commit behind upstream\n"
                    "Click to view branches");
    set_git(FALSE, TRUE, 1, 0);
    update_status_bar(app);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(branch()), ==,
                    "Git Branch: main\n1 commit ahead of upstream\nClick to view branches");
    set_git(FALSE, TRUE, 0, 3);
    update_status_bar(app);
    g_assert_cmpstr(text(branch()), ==, "⎇ main ↓3");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(branch()), ==,
                    "Git Branch: main\n3 commits behind upstream\nClick to view branches");
    set_git(FALSE, TRUE, 0, 0);
    update_status_bar(app);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(branch()), ==,
                    "Git Branch: main\nUp to date with upstream\nClick to view branches");
    /* Another view: no branch, no sort */
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    update_status_bar(app);
    g_assert_false(gtk_widget_get_visible(branch()));
    g_assert_false(gtk_widget_get_visible(sort()));
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    update_status_bar(app);
}

static void test_sort(void) {
    if (no_display()) return;
    setup();
    static const struct {
        gint mode;
        const gchar* label;
        const gchar* tip;
    } SORTS[] = {
        {0, "⇅ Name", "Sorted by Name — Click to Change (o)"},
        {1, "⇅ Date", "Sorted by Date (Newest First) — Click to Change (o)"},
        {2, "⇅ Size", "Sorted by Size (Largest First) — Click to Change (o)"},
        {3, "⇅ Ext", "Sorted by Extension — Click to Change (o)"},
        {9, "⇅ Ext", "Sorted by Extension — Click to Change (o)"},
        {-2, "⇅ Name", "Sorted by Name — Click to Change (o)"},
    };
    for (guint i = 0; i < G_N_ELEMENTS(SORTS); i++) {
        app->sort_mode = SORTS[i].mode;
        update_status_bar(app);
        g_assert_true(gtk_widget_get_visible(sort()));
        g_assert_cmpstr(text(sort()), ==, SORTS[i].label);
        g_assert_cmpstr(gtk_widget_get_tooltip_text(sort()), ==, SORTS[i].tip);
    }
    /* Its click: the next mode */
    app->sort_mode = 1;
    GListModel* ctl = gtk_widget_observe_controllers(sort());
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "pressed", 1, 1.0, 1.0);
        g_object_unref(c);
    }
    g_object_unref(ctl);
    g_assert_cmpint(app->sort_mode, ==, 2);
    app->sort_mode = 0;
    reload();
}

static void test_notice(void) {
    if (no_display()) return;
    setup();
    app_notice(app, "Moved to the trash", TRUE);
    g_assert_true(gtk_widget_get_visible(notice()));
    g_assert_cmpstr(text(notice()), ==, "Moved to the trash");
    g_assert_true(gtk_widget_get_visible(undo()));
    g_assert_false(gtk_widget_get_visible(notice_box));
    app_notice(app, "Done", FALSE);
    g_assert_false(gtk_widget_get_visible(undo()));
    /* The explorer hidden: in the top bar */
    gtk_widget_set_visible(app->left_vbox, FALSE);
    app_notice(app, "Renamed", TRUE);
    g_assert_true(gtk_widget_get_visible(notice_box));
    g_assert_cmpstr(text(gtk_widget_get_first_child(notice_box)), ==, "Renamed");
    g_assert_true(gtk_widget_get_visible(gtk_widget_get_last_child(notice_box)));
    g_assert_false(gtk_widget_get_visible(notice()));
    gtk_widget_set_visible(app->left_vbox, TRUE);
    app_notice(app, NULL, FALSE);
    g_assert_false(gtk_widget_get_visible(notice()));
    g_assert_false(gtk_widget_get_visible(notice_box));
    /* Undo clicked: the rename undone */
    gchar* from = g_build_filename(root, "m1.txt", NULL);
    gchar* to = g_build_filename(root, "m2.txt", NULL);
    g_file_set_contents(from, "m", -1, NULL);
    g_assert_true(file_moves_rename(app, from, to, NULL));
    app_notice(app, "Renamed", TRUE);
    g_signal_emit_by_name(undo(), "clicked");
    g_assert_true(g_file_test(from, G_FILE_TEST_EXISTS));
    g_unlink(from);
    g_free(from);
    g_free(to);
    reload();
}

static void test_preview_bar(void) {
    if (no_display()) return;
    setup();
    /* Nothing selected: only the bar */
    explorer_tree_unselect_all(app->tree);
    update_status_bar(app);
    g_assert_false(gtk_widget_get_visible(pv(0)));
    g_assert_false(gtk_widget_get_visible(pv(3)));
    /* A file */
    select_row(app, row_named("big.bin"));
    update_status_bar(app);
    g_assert_true(gtk_widget_get_visible(pv(0)));
    g_assert_cmpstr(text(pv(0)), ==, "big.bin");
    gchar* full = g_build_filename(root, "big.bin", NULL);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(pv(0)), ==, full);
    g_assert_cmpstr(text(pv(3)), ==, "3.0\u00a0kB");
    g_assert_true(gtk_widget_get_visible(pv(4)));
    GDateTime* dt = g_date_time_new_from_unix_local(1000000000);
    gchar* date = g_date_time_format(dt, "Modified %Y-%m-%d %H:%M:%S");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(pv(4)), ==, date);
    g_free(date);
    g_date_time_unref(dt);
    g_assert_cmpstr(text(pv(5)), ==, "BIN");
    g_assert_false(gtk_widget_get_visible(pv(6)));
    /* Previewed: its detected kind and encoding */
    preview_state_set_file(app, full, "big.bin");
    preview_state_set_detected(app, FILE_KIND_TEXT, "UTF-8", "text/plain");
    update_status_bar(app);
    g_assert_true(gtk_widget_get_visible(pv(6)));
    g_assert_cmpstr(text(pv(6)), ==, "UTF-8");
    /* A folder: a date, no size */
    select_row(app, row_named("sub"));
    update_status_bar(app);
    g_assert_cmpstr(text(pv(5)), ==, "Folder");
    g_assert_false(gtk_widget_get_visible(pv(3)));
    g_assert_true(gtk_widget_get_visible(pv(4)));
    /* An editor tab's file shown, not selected: the bar is the file's */
    explorer_tree_unselect_all(app->tree);
    EditorTab tab = {0};
    tab.path = full;
    tab.name = "tab-name";
    app->editors = g_list_append(NULL, &tab);
    preview_state_set_file(app, full, NULL);
    update_status_bar(app);
    g_assert_cmpstr(text(pv(0)), ==, "tab-name");
    preview_state_set_file(app, full, "shown");
    update_status_bar(app);
    g_assert_cmpstr(text(pv(0)), ==, "shown");
    g_list_free(app->editors);
    app->editors = NULL;
    /* The location at the cursor */
    PreviewDoc* doc = preview_doc_new();
    preview_doc_add_path(doc, 0, "$.a");
    gtk_text_buffer_set_text(app->buffer, "{\"a\": 1}\n", -1);
    preview_location_shown(app, doc, full);
    preview_doc_free(doc);
    g_assert_true(gtk_widget_get_visible(pv(1)));
    g_assert_cmpstr(text(pv(1)), ==, "$.a");
    preview_location_shown(app, NULL, full);
    g_assert_false(gtk_widget_get_visible(pv(1)));
    preview_state_set_file(app, NULL, NULL);
    /* Another page: the bar hidden */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
    update_status_bar(app);
    g_assert_false(gtk_widget_get_visible(preview_bar));
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    update_status_bar(app);
    g_assert_true(gtk_widget_get_visible(preview_bar));
    g_free(full);
}

static GtkWidget* popover(void) {
    for (GtkWidget* c = gtk_widget_get_first_child(branch()); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) return c;
    }
    return NULL;
}

/* The button of w with tooltip tip (depth first) */
static GtkWidget* find_button(GtkWidget* w, const gchar* tip) {
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_BUTTON(c) && g_strcmp0(gtk_widget_get_tooltip_text(c), tip) == 0) return c;
        GtkWidget* f = find_button(c, tip);
        if (f != NULL) return f;
    }
    return NULL;
}

static gint count_buttons(GtkWidget* w) {
    gint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        n += GTK_IS_BUTTON(c) ? 1 : count_buttons(c);
    }
    return n;
}

static void press_branch(void) {
    GListModel* ctl = gtk_widget_observe_controllers(branch());
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "pressed", 1, 1.0, 1.0);
        g_object_unref(c);
    }
    g_object_unref(ctl);
}

static gchar* head(void) {
    gchar* p = g_build_filename(root, ".git", "HEAD", NULL);
    gchar* t = NULL;
    g_file_get_contents(p, &t, NULL, NULL);
    g_free(p);
    return t;
}

static void test_branches(void) {
    if (no_display()) return;
    setup();
    if (!have_git) {
        g_test_skip("no git");
        return;
    }
    set_git(FALSE, FALSE, 0, 0);
    update_status_bar(app);
    press_branch();
    GtkWidget* p = popover();
    g_assert_nonnull(p);
    /* main (current), feature; a separator, then origin/dev */
    gint n = count_buttons(p);
    GtkWidget* feature = find_button(p, "Switch to branch feature");
    GtkWidget* current = find_button(p, "Currently checked out branch");
    g_assert_nonnull(find_button(p, "Switch to remote tracking branch origin/dev"));
    g_assert_cmpint(n, ==, 3);
    g_assert_nonnull(feature);
    g_assert_nonnull(current);
    g_assert_true(gtk_widget_has_css_class(current, "menu-item-current"));
    /* Ctrl+Q: closed, quit asked */
    g_string_truncate(events, 0);
    gboolean any = FALSE;
    GListModel* ctl = gtk_widget_observe_controllers(p);
    for (guint i = 0; i < g_list_model_get_n_items(ctl) && !any; i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) {
            gboolean taken = FALSE;
            g_signal_emit_by_name(c, "key-pressed", GDK_KEY_a, 0, GDK_CONTROL_MASK, &taken);
            g_assert_false(taken);
            g_signal_emit_by_name(c, "key-pressed", GDK_KEY_q, 0, GDK_CONTROL_MASK, &taken);
            any = taken;
        }
        g_object_unref(c);
    }
    g_object_unref(ctl);
    g_assert_true(any);
    g_assert_cmpstr(events->str, ==, "[quit]");
    spin(50);
    g_assert_null(popover());
    /* Again; feature clicked: checked out in a thread */
    press_branch();
    g_assert_nonnull(popover());
    feature = find_button(popover(), "Switch to branch feature");
    g_assert_nonnull(feature);
    g_string_truncate(events, 0);
    g_signal_emit_by_name(feature, "clicked");
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (strstr(events->str, "[git]") == NULL && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    gchar* h = head();
    g_assert_cmpstr(h, ==, "ref: refs/heads/feature\n");
    g_free(h);
    g_assert_cmpstr(text(notice()), ==, "Switched to branch “feature”");
    g_assert_cmpstr(text(branch()), ==, "⎇ feature");
    spin(50);
    g_assert_null(popover());
    /* Pressed twice: shown, then closed */
    press_branch();
    g_assert_nonnull(popover());
    press_branch();
    spin(50);
    g_assert_null(popover());
}

static void test_free(void) {
    if (no_display()) return;
    setup();
    status_bar_free(app);
    g_assert_null(app->status_bars);
    update_status_bar(app);
    status_bar_show_location(app);
    update_status_bar(NULL);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_setenv("TZ", "UTC", TRUE);
    root = g_dir_make_tmp("status_bar-XXXXXX", NULL);
    gchar* home = g_build_filename(root, ".home", NULL);
    g_setenv("HOME", home, TRUE);
    gchar* data = g_build_filename(home, ".data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_setenv("XDG_CONFIG_HOME", data, TRUE);
    g_setenv("PATH", "/usr/bin:/bin", TRUE);
    write_file("a.txt", "text\n", -1);
    gchar* big = g_malloc0(3000);
    write_file("big.bin", big, 3000);
    g_free(big);
    write_file("sub/s.txt", "s\n", -1);
    write_file(".gitignore", ".home/\nm1.txt\nm2.txt\n", -1);
    have_git = git("init -q") && git("add -A") && git("commit -q -m one") && git("branch feature") &&
               git("update-ref refs/remotes/origin/dev HEAD");
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/status_bar/branch", test_branch);
    g_test_add_func("/status_bar/sort", test_sort);
    g_test_add_func("/status_bar/notice", test_notice);
    g_test_add_func("/status_bar/preview_bar", test_preview_bar);
    g_test_add_func("/status_bar/branches", test_branches);
    g_test_add_func("/status_bar/free", test_free);
    int status = g_test_run();
    const gchar* rm_argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(data);
    g_free(home);
    return status;
}

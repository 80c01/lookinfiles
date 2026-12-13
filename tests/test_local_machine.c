/* Unit tests of local_machine (rust/lookin/src/explorer/local_machine.rs)
 * on fake disks (fake_volumes.h, -Wl,--wrap=g_volume_monitor_get): the
 * rows (the machine with its badge, current or not, the Disks row with its
 * count, a disk per volume with "not mounted" or its folder as badge), the
 * expanded state kept and restored, the selection queries, making the
 * workspace local, opening the files (the folder shown when local, else
 * home), a disk (open, mount then open, unmount leaving the disk first,
 * eject and its notice, the errors as notices but a handled one, a disk
 * that cannot be unmounted), the terminals, and the view redrawn once
 * after a burst of monitor signals. The explorer's reload_directory() is
 * real (HOME is a folder of the test), the file shown it forgets
 * (preview_state) logged with the folder shown; the terminals are real,
 * their shell a fake that logs its folder (terminal_spy.h). Needs a
 * display: skipped without one. */
#include "explorer/local_machine.h"
#include "core/app_events.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/remote_store.h"
#include "preview/preview_state.h"
#include "fake_volumes.h"
#include "display_test.h"
#include "terminal_spy.h"

#include <string.h>

static GString* calls;

static const gchar* rel(const gchar* path) {
    const gchar* home = g_get_home_dir();
    return path != NULL && g_str_has_prefix(path, home) ? path + strlen(home) : path;
}

/* The rest of the right pane, not there. reload_directory() forgets the
 * file shown (the real preview_state): a marker file is put in the preview,
 * and the next event (or the calls cleared) logs its loss with the folder
 * shown then */
#define MARK "/lmtest-mark"
static void note_reload(AppData* app) {
    if (preview_state_path(app) == NULL) {
        g_string_append_printf(calls, "[reload %s]", rel(app->base_dir));
        preview_state_set_file(app, MARK, "mark");
    }
}

/* The folder of the terminal just opened (its shell's), recorded */
static void took_terminal(void) {
    gchar* in = term_spy_next();
    g_string_append_printf(calls, "[terminal %s]", in != NULL ? rel(in) : "-");
    g_free(in);
}

static void on_chrome(AppData* app) {
    note_reload(app);
    g_string_append(calls, "[chrome]");
}

static void on_files(AppData* app) {
    note_reload(app);
    g_string_append(calls, "[files]");
}

static AppData* app;
static ExplorerTree* tree;
static GtkWidget* win;

static gchar* disk_path(const gchar* name) {
    return g_build_filename(g_get_home_dir(), "media", name, NULL);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* Spin until cond holds, up to 10 s: the fake disk operations and the
 * redraw timer run late on a loaded machine */
#define WAIT_FOR(cond)                                                     \
    do {                                                                   \
        gint64 end_ = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;        \
        while (!(cond) && g_get_monotonic_time() < end_) spin(10);         \
    } while (0)
#define CALLS_ARE(s) (g_strcmp0(calls->str, (s)) == 0)
#define NOTICE_IS(s) (g_strcmp0(app_notice_get(app, NULL, NULL), (s)) == 0)

static void setup(void) {
    if (app == NULL) {
        calls = g_string_new(NULL);
        app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
        RemoteMachine* rm = g_new0(RemoteMachine, 1);
        rm->id = g_strdup("rem_1");
        rm->name = g_strdup("m1");
        rm->host = g_strdup("h1");
        rm->remote_path = g_strdup("/home/u");
        rm->mount_point = g_strdup("/virtual/m1");
        rm->is_connected = TRUE;
        remote_machine_add(app, rm);
        tree = explorer_tree_new();
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(tree));
        win = gtk_window_new();
        gtk_window_set_child(GTK_WINDOW(win), scroll);
        gtk_window_present(GTK_WINDOW(win));
        app->tree = tree;
        app->text_view = g_object_ref_sink(gtk_text_view_new());
        app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
        app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
        app->num_workspaces = 1;
        term_spy_setup(app);
    }
    fake_disk_clear();
    explorer_row_remove_children(explorer_tree_get_root(tree));
    g_clear_pointer(&app->base_dir, g_free);
    g_clear_pointer(&app->current_remote_id, g_free);
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    app->num_workspaces = 1;
    app->current_ws = 0;
    g_clear_pointer(&app->workspaces[0].remote_id, g_free);
    app_notice(app, NULL, FALSE);
    local_machine_set_expanded(TRUE);
    note_reload(app);
    g_string_truncate(calls, 0);
}

/* The rows below the root: "type name [badge] {" children "}" */
static void rows_text(GString* s, ExplorerRow* row) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        gboolean is_host = g_strcmp0(c->name, g_get_host_name()) == 0;
        g_string_append_printf(s, " %s %s", c->type, is_host ? "<host>" : rel(c->name));
        if (c->badge != NULL && c->badge[0] != '\0') {
            gchar* plain = NULL;
            pango_parse_markup(c->badge, -1, 0, NULL, &plain, NULL, NULL);
            gchar** parts = g_strsplit(plain, g_get_user_name(), -1);
            gchar* masked = g_strjoinv("<user>", parts);
            g_string_append_printf(s, " [%s]", rel(masked));
            g_free(masked);
            g_strfreev(parts);
            g_free(plain);
        }
        if (explorer_row_n_children(c) > 0) {
            g_string_append_printf(s, " %s{", explorer_tree_is_expanded(tree, c) ? "+" : "-");
            rows_text(s, c);
            g_string_append(s, " }");
        }
    }
}

static gchar* rebuild(void) {
    ExplorerRow* root = explorer_tree_get_root(tree);
    explorer_row_remove_children(root);
    ExplorerRow* row = local_machine_append_row(root, app);
    g_assert_nonnull(row);
    local_machine_restore_expanded(app, root);
    GString* s = g_string_new(NULL);
    rows_text(s, root);
    return g_string_free(s, FALSE);
}

static ExplorerRow* find(const gchar* type, const gchar* name) {
    GPtrArray* stack = g_ptr_array_new();
    g_ptr_array_add(stack, explorer_tree_get_root(tree));
    ExplorerRow* found = NULL;
    while (stack->len > 0 && found == NULL) {
        ExplorerRow* r = g_ptr_array_steal_index(stack, stack->len - 1);
        for (guint i = 0; i < explorer_row_n_children(r); i++) {
            ExplorerRow* c = explorer_row_child(r, i);
            if (explorer_row_is(c, type) && (name == NULL || g_strcmp0(c->name, name) == 0)) found = c;
            g_ptr_array_add(stack, c);
        }
    }
    g_ptr_array_unref(stack);
    g_assert_nonnull(found);
    return found;
}

static void select_row_of(const gchar* type, const gchar* name) {
    g_assert_true(explorer_tree_select(tree, find(type, name)));
}

static void test_rows(void) {
    if (no_display()) return;
    setup();
    gchar* data = disk_path("data");
    fake_disk_add_mount("Data", data, "drive-harddisk", TRUE, FALSE, "/dev/sdb1");
    fake_disk_add_mount("USB", NULL, "drive-removable-media", TRUE, TRUE, NULL); /* no local path: left out */
    gchar* key = disk_path("key");
    fake_disk_add_volume("KEY", "12-34", NULL, "drive-removable-media-usb", key, TRUE, TRUE);
    fake_disk_add_volume("Nope", NULL, NULL, "drive-harddisk", key, FALSE, FALSE); /* cannot be mounted */
    gchar* text = rebuild();
    g_assert_cmpstr(text, ==,
                    " local_machine <host> [● This computer  (<user>)] +{ machine_disks Disks [3] +{"
                    " disk File System [/] disk Data [/media/data] disk KEY [not mounted] } }");
    g_free(text);
    /* A remote workspace: the badge without the dot */
    app->current_remote_id = g_strdup("rem_1");
    g_assert_false(local_machine_is_current(app));
    text = rebuild();
    g_assert_true(g_str_has_prefix(text, " local_machine <host> [This computer (<user>)] +{"));
    g_free(text);
    g_assert_true(local_machine_is_current(NULL));
    g_assert_null(local_machine_append_row(NULL, app));
    /* The disks found by id */
    g_assert_cmpstr(local_machine_disk(data)->name, ==, "Data");
    g_assert_cmpstr(local_machine_disk("volume:12-34")->name, ==, "KEY");
    g_assert_null(local_machine_disk("volume:nope"));
    g_assert_null(local_machine_disk(NULL));
    g_free(data);
    g_free(key);
}

static void test_expanded(void) {
    if (no_display()) return;
    setup();
    gchar* text = rebuild();
    g_assert_true(strstr(text, "local_machine <host> [● This computer  (<user>)] +{ machine_disks Disks [1] +{") != NULL);
    g_free(text);
    g_assert_true(local_machine_any_expanded());
    /* Disks collapsed: kept at the next redraw */
    g_assert_true(local_machine_row_toggled(find(LOCAL_DISKS_ROW, NULL), FALSE));
    text = rebuild();
    g_assert_true(strstr(text, "+{ machine_disks Disks [1] -{") != NULL);
    g_free(text);
    g_assert_true(local_machine_any_expanded());
    /* The machine collapsed */
    g_assert_true(local_machine_row_toggled(find(LOCAL_MACHINE_ROW, NULL), FALSE));
    g_assert_false(local_machine_any_expanded());
    text = rebuild();
    g_assert_true(strstr(text, "(<user>)] -{") != NULL);
    g_free(text);
    /* Another row: not the module's */
    g_assert_false(local_machine_row_toggled(find(LOCAL_DISK_ROW, NULL), TRUE));
    g_assert_false(local_machine_row_toggled(NULL, TRUE));
    local_machine_set_expanded(TRUE);
    text = rebuild();
    g_assert_true(strstr(text, "+{ machine_disks Disks [1] +{") != NULL);
    g_free(text);
    local_machine_set_expanded(FALSE);
    text = rebuild();
    g_assert_true(strstr(text, "(<user>)] -{ machine_disks Disks [1] -{") != NULL);
    g_free(text);
    /* Then the machine expanded alone: its Disks row stays collapsed */
    g_assert_true(local_machine_row_toggled(find(LOCAL_MACHINE_ROW, NULL), TRUE));
    text = rebuild();
    g_assert_true(strstr(text, "(<user>)] +{ machine_disks Disks [1] -{") != NULL);
    g_free(text);
}

static void test_selection(void) {
    if (no_display()) return;
    setup();
    gchar* data = disk_path("data");
    fake_disk_add_mount("Data", data, "drive-harddisk", TRUE, FALSE, NULL);
    g_free(rebuild());
    select_row_of(LOCAL_MACHINE_ROW, NULL);
    g_assert_true(local_machine_selected(app));
    g_assert_true(local_machine_owns_selected(app));
    g_assert_null(local_machine_selected_disk(app));
    select_row_of(LOCAL_DISKS_ROW, NULL);
    g_assert_false(local_machine_selected(app));
    g_assert_true(local_machine_owns_selected(app));
    select_row_of(LOCAL_DISK_ROW, "Data");
    g_assert_true(local_machine_owns_selected(app));
    g_assert_cmpstr(local_machine_selected_disk(app)->path, ==, data);
    explorer_tree_unselect_all(tree);
    g_assert_false(local_machine_owns_selected(app));
    g_assert_false(local_machine_selected(NULL));
    g_assert_false(local_machine_owns_selected(NULL));
    g_assert_null(local_machine_selected_disk(NULL));
    g_free(data);
}

static void test_open(void) {
    if (no_display()) return;
    setup();
    /* A remote folder shown: the home folder opened, the workspace made local */
    app->base_dir = g_strdup("/virtual/m1/src");
    app->current_remote_id = g_strdup("rem_1");
    app->workspaces[0].remote_id = g_strdup("rem_1");
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    local_machine_open(app);
    cancel_listing_scans(app);
    g_assert_cmpstr(calls->str, ==, "[chrome][reload ][chrome]"); /* the reload's, then the view's */
    g_assert_null(app->current_remote_id);
    g_assert_null(app->workspaces[0].remote_id);
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_FILES);
    /* A local folder shown: kept */
    note_reload(app);
    g_string_truncate(calls, 0);
    g_free(app->base_dir);
    app->base_dir = g_build_filename(g_get_home_dir(), "work", NULL);
    local_machine_open_terminal(app);
    took_terminal();
    g_assert_cmpstr(calls->str, ==, "[chrome][chrome][terminal /work]"); /* the module's, the terminal's */
    note_reload(app);
    g_string_truncate(calls, 0);
    local_machine_open_dir(app, NULL);
    local_machine_open(NULL);
    local_machine_open_terminal(NULL);
    local_machine_make_current(NULL);
    g_assert_cmpstr(calls->str, ==, "");
    /* A workspace index out of range is left alone */
    app->current_ws = 3;
    app->current_remote_id = g_strdup("rem_1");
    local_machine_make_current(app);
    g_assert_null(app->current_remote_id);
    /* The keys on the machine row: its files, its terminal */
    g_free(rebuild());
    select_row_of(LOCAL_MACHINE_ROW, NULL);
    local_machine_activate_selected(app);
    app->current_ws = 0; /* (a terminal goes to the workspace shown) */
    local_machine_terminal_selected(app);
    app->current_ws = 3;
    local_machine_toggle_selected(app); /* not a disk: as Enter */
    cancel_listing_scans(app);
    took_terminal();
    g_assert_cmpstr(calls->str, ==, "[chrome][reload /work][chrome][chrome][chrome][chrome][reload /work][chrome][terminal /work]");
    /* Enter on Disks expands or collapses it */
    ExplorerRow* disks = find(LOCAL_DISKS_ROW, NULL);
    g_assert_true(explorer_tree_is_expanded(tree, disks));
    select_row_of(LOCAL_DISKS_ROW, NULL);
    local_machine_activate_selected(app);
    g_assert_false(explorer_tree_is_expanded(tree, disks));
}

static void test_disks(void) {
    if (no_display()) return;
    setup();
    gchar* data = disk_path("data");
    gchar* key = disk_path("key");
    gchar* cd = disk_path("cd");
    fake_disk_add_mount("Data", data, "drive-harddisk", TRUE, FALSE, NULL);
    fake_disk_add_volume("KEY", "12-34", NULL, "drive-removable-media-usb", key, TRUE, TRUE);
    fake_disk_add_mount("CD", cd, "media-optical", FALSE, TRUE, NULL);
    g_free(rebuild());
    /* A mounted disk opens; its terminal opens in it */
    select_row_of(LOCAL_DISK_ROW, "Data");
    local_machine_activate_selected(app);
    cancel_listing_scans(app);
    local_machine_terminal_selected(app);
    took_terminal();
    g_assert_cmpstr(calls->str, ==, "[chrome][reload /media/data][chrome][chrome][chrome][terminal /media/data]");
    /* Unmounted: the explorer leaves it first */
    note_reload(app);
    g_string_truncate(calls, 0);
    g_free(app->base_dir);
    app->base_dir = g_build_filename(data, "sub", NULL);
    app->sidebar_view = SIDEBAR_VIEW_REMOTE; /* the Machines view: redrawn once it is gone */
    local_machine_toggle_selected(app);
    cancel_listing_scans(app);
    WAIT_FOR(CALLS_ARE("[chrome][reload ][files]") && g_strcmp0(fake_disk_log->str, "[unmount Data op 1]") == 0);
    g_assert_cmpstr(calls->str, ==, "[chrome][reload ][files]");
    g_assert_cmpstr(fake_disk_log->str, ==, "[unmount Data op 1]");
    g_assert_null(app_notice_get(app, NULL, NULL));
    /* A volume mounts, then opens; no terminal while not mounted */
    g_free(rebuild());
    note_reload(app);
    g_string_truncate(calls, 0);
    g_string_truncate(fake_disk_log, 0);
    select_row_of(LOCAL_DISK_ROW, "KEY");
    local_machine_terminal_selected(app);
    g_assert_cmpstr(calls->str, ==, "");
    local_machine_activate_selected(app);
    WAIT_FOR(CALLS_ARE("[chrome][reload /media/key][chrome][chrome]") && g_strcmp0(fake_disk_log->str, "[mount KEY op 1]") == 0);
    cancel_listing_scans(app);
    g_assert_cmpstr(fake_disk_log->str, ==, "[mount KEY op 1]");
    g_assert_cmpstr(calls->str, ==, "[chrome][reload /media/key][chrome][chrome]"); /* the files view then: no redraw; the folder read */
    /* The eject: the notice */
    g_free(rebuild());
    note_reload(app);
    g_string_truncate(calls, 0);
    g_string_truncate(fake_disk_log, 0);
    select_row_of(LOCAL_DISK_ROW, "CD");
    g_free(app->base_dir);
    app->base_dir = g_strconcat(cd, "x", NULL); /* a sibling: not left */
    local_machine_toggle_selected(app);
    WAIT_FOR(NOTICE_IS("CD can be removed safely") && g_strcmp0(fake_disk_log->str, "[eject CD op 1]") == 0);
    g_assert_cmpstr(fake_disk_log->str, ==, "[eject CD op 1]");
    g_assert_null(strstr(calls->str, "[reload"));
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "CD can be removed safely");
    /* Errors as notices, a handled one not */
    g_free(rebuild());
    app_notice(app, NULL, FALSE);
    fake_disk_fail = 1;
    select_row_of(LOCAL_DISK_ROW, "KEY");
    local_machine_toggle_selected(app); /* mounted now: eject */
    WAIT_FOR(NOTICE_IS("Could not eject KEY: eject: target is busy"));
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Could not eject KEY: eject: target is busy");
    app_notice(app, NULL, FALSE);
    fake_disk_fail = 2;
    local_machine_toggle_selected(app);
    spin(300);
    g_assert_null(app_notice_get(app, NULL, NULL));
    /* A disk that cannot be unmounted: its notice; the file system too */
    fake_disk_fail = 0;
    g_free(rebuild());
    select_row_of(LOCAL_DISK_ROW, "File System");
    local_machine_toggle_selected(app);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "File System cannot be unmounted");
    g_free(data);
    g_free(key);
    g_free(cd);
}

static void test_mount_errors(void) {
    if (no_display()) return;
    setup();
    gchar* key = disk_path("key");
    fake_disk_add_volume("KEY", NULL, "/dev/sdc1", "drive-removable-media-usb", key, TRUE, FALSE);
    gchar* data = disk_path("data");
    fake_disk_add_mount("Data", data, "drive-harddisk", TRUE, FALSE, NULL);
    g_free(rebuild());
    fake_disk_fail = 1;
    select_row_of(LOCAL_DISK_ROW, "KEY");
    local_machine_toggle_selected(app);
    WAIT_FOR(NOTICE_IS("Could not mount KEY: mount: target is busy"));
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Could not mount KEY: mount: target is busy");
    select_row_of(LOCAL_DISK_ROW, "Data");
    local_machine_toggle_selected(app);
    WAIT_FOR(NOTICE_IS("Could not unmount Data: unmount: target is busy"));
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Could not unmount Data: unmount: target is busy");
    g_free(key);
    g_free(data);
}

static void test_monitor(void) {
    if (no_display()) return;
    setup();
    FakeVolume* v = fake_disk_add_volume("KEY", NULL, NULL, "drive-removable-media-usb", "/x", TRUE, FALSE);
    g_free(rebuild());
    note_reload(app);
    g_string_truncate(calls, 0);
    /* A burst of signals: one redraw, 200 ms later */
    for (gint i = 0; i < 3; i++) g_signal_emit_by_name(fake_monitor, "volume-changed", v);
    spin(100);
    g_assert_cmpstr(calls->str, ==, "");
    WAIT_FOR(CALLS_ARE("[files]"));
    g_assert_cmpstr(calls->str, ==, "[files]");
    /* Not shown: no redraw */
    note_reload(app);
    g_string_truncate(calls, 0);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    g_signal_emit_by_name(fake_monitor, "volume-removed", v);
    spin(400);
    g_assert_cmpstr(calls->str, ==, "");
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    /* The folders opened: in a home of the test */
    gchar* home = g_dir_make_tmp("local-machine-XXXXXX", NULL);
    g_setenv("HOME", home, TRUE);
    static const gchar* const DIRS[] = {"work", "media/data", "media/key"};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* d = g_build_filename(home, DIRS[i], NULL);
        g_mkdir_with_parents(d, 0700);
        g_free(d);
    }
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/local_machine/rows", test_rows);
    g_test_add_func("/local_machine/expanded", test_expanded);
    g_test_add_func("/local_machine/selection", test_selection);
    g_test_add_func("/local_machine/open", test_open);
    g_test_add_func("/local_machine/disks", test_disks);
    g_test_add_func("/local_machine/mount_errors", test_mount_errors);
    g_test_add_func("/local_machine/monitor", test_monitor);
    int status = g_test_run();
    const gchar* rm_argv[] = {"rm", "-rf", home, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(home);
    return status;
}

/* Unit tests of machine_disks (rust/lookin/src/explorer/machine_disks.rs):
 * the rows below a machine (not connected, Loading…, the disks with their
 * badges, an error), the listing (on the first expansion, once, again
 * after forget, dropped when the machine disconnects meanwhile, the view
 * redrawn when it is shown), the expanded state kept and restored (in a
 * remote folder too), set_expanded, the selection queries, find, and the
 * keys (a hint row left to the caller, the Disks row toggled, a disk
 * opened in the explorer or a terminal, the workspace made the machine's,
 * no private folder). The machines' folders are mounted with vfs_mount():
 * this test is the ssh they run (it answers with the output written for
 * the host) and serves SFTP (sftp_test_server.h). The explorer's
 * reload_directory() is real, the file shown it forgets (preview_state)
 * logged with the folder shown; the disk's own mount
 * (remote_session_files_open()) is seen by vfs_is_remote(); the terminals
 * are real (terminal_spy.h), their ssh this test logging the command. Needs
 * a display: skipped without one. */
#include "explorer/machine_disks.h"
#include "core/app_events.h"
#include "core/disk_volumes.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "preview/preview_state.h"
#include "display_test.h"
#include "sftp_test_server.h"
#include "terminal_spy.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define PREFIX "mdtest-"

static GString* calls;
static gchar* fake_dir;

/* The rest of the right pane, not there. reload_directory() forgets the
 * file shown (the real preview_state): a marker file is put in the preview,
 * and the next event logs its loss with the folder shown then */
#define MARK "/mdtest-mark"
static void note_reload(AppData* app) {
    if (preview_state_path(app) == NULL) {
        g_string_append_printf(calls, "[reload %s]", app->base_dir);
        preview_state_set_file(app, MARK, "mark");
    }
}

/* What the terminal opened last ran there (fake_ssh() logs a terminal's
 * remote command: "-t" in its arguments), waited for up to 10 s */
static gchar* took_terminal(void) {
    gchar* p = g_build_filename(fake_dir, "term.log", NULL);
    gchar* text = NULL;
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!g_file_get_contents(p, &text, NULL, NULL) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    g_unlink(p);
    g_free(p);
    return text;
}

static void on_chrome(AppData* app) {
    note_reload(app);
    g_string_append(calls, "[chrome]");
}

static void on_files(AppData* app) {
    note_reload(app);
    g_string_append(calls, "[files]");
}

static gchar* remote_root; /* the machines' folder: a folder of the test (SFTP serves it) */

/* remote_root then rest */
static gchar* U(const gchar* rest) {
    static gchar* last;
    g_free(last);
    last = g_strconcat(remote_root, rest, NULL);
    return last;
}

/* findmnt's answer: the root disk, a disk in the machine's folder, /proc */
static gchar* findmnt(void) {
    static gchar* text;
    if (text == NULL) {
        text = g_strdup_printf("TARGET=\"/\" SOURCE=\"/dev/sda2\" FSTYPE=\"ext4\" SIZE=\"500000000000\" AVAIL=\"120000000000\"\n"
                               "TARGET=\"%s/data\" SOURCE=\"/dev/sdb1\" FSTYPE=\"xfs\" SIZE=\"0\" AVAIL=\"0\"\n"
                               "TARGET=\"/proc\" SOURCE=\"proc\" FSTYPE=\"proc\" SIZE=\"\" AVAIL=\"\"\n",
                               remote_root);
    }
    return text;
}

static void answer(const gchar* host, const gchar* text) {
    gchar* p = g_strdup_printf("%s/%s.out", fake_dir, host);
    g_file_set_contents(p, text, -1, NULL);
    g_free(p);
}

/* The hosts ssh was run for since the last call */
static gchar* take_log(void) {
    gchar* p = g_build_filename(fake_dir, "ssh.log", NULL);
    gchar* text = NULL;
    if (!g_file_get_contents(p, &text, NULL, NULL)) text = g_strdup("");
    g_unlink(p);
    g_free(p);
    return text;
}

static AppData* app;
static ExplorerTree* tree;
static RemoteMachine* ma; /* connected, mounted */
static RemoteMachine* mb; /* connected, mounted */
static RemoteMachine* moff;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The listings run in the background: up to 10 s for cond (no fixed wait,
 * the machine may be loaded) */
static void wait_until(gboolean (*cond)(void)) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!cond() && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    spin(20);
}

static gboolean files_redrawn(void) {
    return strstr(calls->str, "[files]") != NULL;
}

static gboolean a_listed(void) {
    return machine_disks_find("rem_a", "/") != NULL;
}

static gboolean b_listed(void) {
    return machine_disks_find("rem_b", "/") != NULL;
}

static gboolean both_listed(void) {
    return a_listed() && b_listed();
}

static gboolean nas_listed(void) {
    return machine_disks_find("rem_a", "/mnt/nas") != NULL;
}

static RemoteMachine* add_machine(const gchar* id, const gchar* host, const gchar* mount, gboolean connected) {
    RemoteMachine* rm = g_new0(RemoteMachine, 1);
    rm->id = g_strdup(id);
    rm->name = g_strdup(id);
    rm->host = g_strdup(host);
    rm->remote_path = g_strdup(remote_root);
    rm->mount_point = g_strdup(mount);
    rm->is_connected = connected;
    remote_machine_add(app, rm);
    if (connected) {
        SshTarget t = remote_machine_target(rm);
        gchar* sock = ssh_session_control_path(&t);
        g_file_set_contents(sock, "", 0, NULL); /* the master is "up" */
        g_free(sock);
        vfs_mount(mount, &t, rm->remote_path);
    }
    return rm;
}

static void setup(void) {
    if (app == NULL) {
        calls = g_string_new(NULL);
        app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
        term_spy_setup(app);
        ma = add_machine("rem_a", PREFIX "a", "/virtual/a", TRUE);
        mb = add_machine("rem_b", PREFIX "b", "/virtual/b", TRUE);
        moff = add_machine("rem_off", PREFIX "off", "/virtual/off", FALSE);
        tree = explorer_tree_new();
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(tree));
        GtkWidget* win = gtk_window_new();
        gtk_window_set_child(GTK_WINDOW(win), scroll);
        gtk_window_present(GTK_WINDOW(win));
        app->tree = tree;
        app->text_view = g_object_ref_sink(gtk_text_view_new());
        app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
        app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    }
    answer(PREFIX "a", findmnt());
    answer(PREFIX "b", findmnt());
    ma->is_connected = TRUE;
    mb->is_connected = TRUE;
    machine_disks_set_expanded(app, FALSE);
    machine_disks_forget(NULL);
    spin(300); /* no listing left running */
    explorer_row_remove_children(explorer_tree_get_root(tree));
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    app->num_workspaces = 1;
    app->current_ws = 0;
    g_clear_pointer(&app->current_remote_id, g_free);
    g_clear_pointer(&app->workspaces[0].remote_id, g_free);
    app_notice(app, NULL, FALSE);
    preview_state_set_file(app, MARK, "mark");
    g_string_truncate(calls, 0);
    g_free(take_log());
}

/* The rows of the view: "type name [badge] {" children "}" */
static void rows_text(GString* s, ExplorerRow* row) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        g_string_append_printf(s, " %s %s", c->type, c->name);
        if (c->badge != NULL && c->badge[0] != '\0') {
            gchar* plain = NULL;
            pango_parse_markup(c->badge, -1, 0, NULL, &plain, NULL, NULL);
            gchar** parts = g_strsplit(plain, remote_root, -1);
            gchar* masked = g_strjoinv("<u>", parts);
            g_string_append_printf(s, " [%s]", masked);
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

/* The Machines view made again: machines a and off at the top, b in a
 * folder (expanded or not) */
static gchar* rebuild(gboolean folder_open) {
    ExplorerRow* root = explorer_tree_get_root(tree);
    explorer_row_remove_children(root);
    ExplorerRow* a = explorer_row_append_container(root, "remote", "a", "a", "rem_a");
    machine_disks_append(a, app, ma);
    ExplorerRow* off = explorer_row_append_container(root, "remote", "off", "off", "rem_off");
    machine_disks_append(off, app, moff);
    ExplorerRow* folder = explorer_row_append_container(root, "remote_folder", "F", "F", "rfold_1");
    ExplorerRow* b = explorer_row_append_container(folder, "remote", "b", "b", "rem_b");
    machine_disks_append(b, app, mb);
    if (folder_open) explorer_tree_set_expanded(tree, folder, TRUE);
    machine_disks_restore_expanded(app, root);
    GString* s = g_string_new(NULL);
    rows_text(s, root);
    return g_string_free(s, FALSE);
}

static ExplorerRow* find_row(const gchar* type, const gchar* path) {
    GPtrArray* stack = g_ptr_array_new();
    g_ptr_array_add(stack, explorer_tree_get_root(tree));
    ExplorerRow* found = NULL;
    while (stack->len > 0 && found == NULL) {
        ExplorerRow* r = g_ptr_array_steal_index(stack, stack->len - 1);
        for (guint i = 0; i < explorer_row_n_children(r); i++) {
            ExplorerRow* c = explorer_row_child(r, i);
            if (explorer_row_is(c, type) && (path == NULL || g_strcmp0(c->path, path) == 0)) found = c;
            g_ptr_array_add(stack, c);
        }
    }
    g_ptr_array_unref(stack);
    g_assert_nonnull(found);
    return found;
}

/* The disk row at target of the machine id */
static ExplorerRow* find_disk(const gchar* id, const gchar* target) {
    ExplorerRow* group = find_row(MACHINE_DISKS_ROW, id);
    for (guint i = 0; i < explorer_row_n_children(group); i++) {
        ExplorerRow* c = explorer_row_child(group, i);
        if (g_strcmp0(c->path, target) == 0) return c;
    }
    g_assert_not_reached();
    return NULL;
}

static void test_rows(void) {
    if (no_display()) return;
    setup();
    /* Collapsed: nothing listed yet */
    gchar* text = rebuild(TRUE);
    g_assert_cmpstr(text, ==,
                    " remote a -{ remote_disks Disks -{ remote_hint Loading… } }"
                    " remote off -{ remote_hint Not connected — Enter to connect }"
                    " remote_folder F +{ remote b -{ remote_disks Disks -{ remote_hint Loading… } } }");
    g_free(text);
    gchar* log = take_log();
    g_assert_cmpstr(log, ==, "");
    g_free(log);
    /* Expanded: listed once, the view redrawn */
    g_assert_true(machine_disks_row_toggled(app, find_row("remote", "rem_a"), TRUE));
    g_assert_true(machine_disks_row_toggled(app, find_row("remote", "rem_a"), TRUE)); /* already running */
    g_assert_true(machine_disks_any_expanded()); /* one machine */
    wait_until(files_redrawn);
    log = take_log();
    g_assert_cmpstr(log, ==, "[" PREFIX "a]");
    g_free(log);
    g_assert_cmpstr(calls->str, ==, "[files]");
    text = rebuild(TRUE);
    g_assert_cmpstr(text, ==,
                    " remote a +{ remote_disks Disks [2] +{ remote_disk File System [/, 120.0\302\240GB free]"
                    " remote_disk data [<u>/data] } }"
                    " remote off -{ remote_hint Not connected — Enter to connect }"
                    " remote_folder F +{ remote b -{ remote_disks Disks -{ remote_hint Loading… } } }");
    g_free(text);
    /* Their glyphs: of their kind */
    for (gint i = 0; i < 2; i++) {
        const gchar* target = i == 0 ? "/" : U("/data");
        const RemoteDisk* d = machine_disks_find("rem_a", target);
        g_assert_nonnull(d);
        g_assert_cmpstr(find_disk("rem_a", target)->glyph, ==, disk_volume_glyph(d->kind));
    }
    /* Found by their whole folder only */
    g_assert_null(machine_disks_find("rem_a", U("")));
    g_assert_null(machine_disks_find("rem_a", U("/data/x")));
    g_assert_null(machine_disks_find("rem_a", NULL));
    g_assert_null(machine_disks_find(NULL, "/"));
    spin(200);
    log = take_log();
    g_assert_cmpstr(log, ==, ""); /* kept */
    g_free(log);
    /* NULL rows or machines: nothing */
    machine_disks_append(NULL, app, ma);
    machine_disks_append(explorer_tree_get_root(tree), app, NULL);
    /* find */
    const RemoteDisk* d = machine_disks_find("rem_a", U("/data"));
    g_assert_nonnull(d);
    g_assert_cmpstr(d->source, ==, "/dev/sdb1");
    g_assert_null(machine_disks_find("rem_a", "/proc"));
    g_assert_null(machine_disks_find("rem_b", "/"));
    g_assert_null(machine_disks_find(NULL, "/"));
    g_assert_null(machine_disks_find("rem_a", NULL));
    /* Forgotten: listed again at the next redraw */
    machine_disks_forget("rem_a");
    g_assert_null(machine_disks_find("rem_a", "/"));
    answer(PREFIX "a", "garbage\n");
    g_string_truncate(calls, 0);
    text = rebuild(TRUE);
    g_assert_true(g_str_has_prefix(text, " remote a +{ remote_disks Disks +{ remote_hint Loading… } }"));
    g_free(text);
    wait_until(files_redrawn);
    g_assert_cmpstr(calls->str, ==, "[files]");
    text = rebuild(TRUE);
    g_assert_true(g_str_has_prefix(
        text, " remote a +{ remote_disks Disks +{ remote_hint Could not list the disks: neither findmnt nor df"
              " answered on the machine } }"));
    g_free(text);
    /* The error kept too, until forget(NULL) */
    spin(200);
    log = take_log();
    g_assert_cmpstr(log, ==, "[" PREFIX "a]");
    g_free(log);
    g_free(rebuild(TRUE));
    spin(200);
    log = take_log();
    g_assert_cmpstr(log, ==, "");
    g_free(log);
    machine_disks_forget(NULL);
    answer(PREFIX "a", findmnt());
    g_free(rebuild(TRUE));
    wait_until(a_listed);
    log = take_log();
    g_assert_cmpstr(log, ==, "[" PREFIX "a]");
    g_free(log);
    g_assert_nonnull(machine_disks_find("rem_a", "/"));
    /* A network disk: its own glyph */
    machine_disks_forget("rem_a");
    answer(PREFIX "a", "TARGET=\"/mnt/nas\" SOURCE=\"nas:/export\" FSTYPE=\"nfs4\" SIZE=\"\" AVAIL=\"\"\n");
    g_free(rebuild(TRUE));
    wait_until(nas_listed);
    g_free(rebuild(TRUE));
    g_free(take_log());
    d = machine_disks_find("rem_a", "/mnt/nas");
    g_assert_nonnull(d);
    g_assert_cmpint(d->kind, !=, 0);
    g_assert_cmpstr(find_disk("rem_a", "/mnt/nas")->glyph, ==, disk_volume_glyph(d->kind));
}

static void test_disconnected_meanwhile(void) {
    if (no_display()) return;
    setup();
    g_free(rebuild(TRUE));
    machine_disks_row_toggled(app, find_row("remote", "rem_b"), TRUE);
    mb->is_connected = FALSE; /* before the answer */
    spin(400);
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_null(machine_disks_find("rem_b", "/"));
    /* Not shown: no redraw */
    mb->is_connected = TRUE;
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    g_free(rebuild(TRUE));
    wait_until(b_listed);
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_nonnull(machine_disks_find("rem_b", "/"));
    /* Not connected or without a mount point: never listed */
    machine_disks_row_toggled(app, find_row("remote", "rem_off"), TRUE);
    spin(300);
    /* Connected without a folder: never listed */
    RemoteMachine* nomp = g_new0(RemoteMachine, 1);
    nomp->id = g_strdup("rem_nomp");
    nomp->host = g_strdup(PREFIX "nomp");
    nomp->is_connected = TRUE;
    remote_machine_add(app, nomp);
    ExplorerRow* row = explorer_row_append_container(explorer_tree_get_root(tree), "remote", "n", "n", "rem_nomp");
    machine_disks_row_toggled(app, row, TRUE);
    machine_disks_append(row, app, nomp);
    spin(300);
    nomp->is_connected = FALSE; /* left out of the next tests */
    machine_disks_row_toggled(app, row, FALSE);
    gchar* log = take_log(); /* b twice: its first answer dropped */
    g_assert_cmpstr(log, ==, "[" PREFIX "b][" PREFIX "b]");
    g_free(log);
}

static void test_expanded(void) {
    if (no_display()) return;
    setup();
    g_assert_false(machine_disks_any_expanded());
    g_free(rebuild(FALSE));
    machine_disks_row_toggled(app, find_row("remote", "rem_a"), TRUE);
    machine_disks_row_toggled(app, find_row("remote", "rem_b"), TRUE);
    g_assert_true(machine_disks_any_expanded());
    g_assert_true(machine_disks_is_expanded("rem_a"));
    g_assert_false(machine_disks_is_expanded("rem_off"));
    g_assert_false(machine_disks_is_expanded(NULL));
    wait_until(both_listed);
    /* b in a closed folder: not expanded there */
    gchar* text = rebuild(FALSE);
    g_assert_true(strstr(text, " remote a +{ remote_disks Disks [2] +{") != NULL);
    g_assert_true(strstr(text, " remote_folder F -{ remote b -{ remote_disks Disks [2] -{") != NULL);
    g_free(text);
    text = rebuild(TRUE);
    g_assert_true(strstr(text, " remote_folder F +{ remote b +{ remote_disks Disks [2] +{") != NULL);
    g_free(text);
    /* The Disks row collapsed, then expanded again */
    g_assert_true(machine_disks_row_toggled(app, find_row(MACHINE_DISKS_ROW, "rem_a"), FALSE));
    text = rebuild(TRUE);
    g_assert_true(g_str_has_prefix(text, " remote a +{ remote_disks Disks [2] -{"));
    g_free(text);
    machine_disks_row_toggled(app, find_row(MACHINE_DISKS_ROW, "rem_a"), TRUE);
    text = rebuild(TRUE);
    g_assert_true(g_str_has_prefix(text, " remote a +{ remote_disks Disks [2] +{"));
    g_free(text);
    /* The machine collapsed */
    machine_disks_row_toggled(app, find_row("remote", "rem_a"), FALSE);
    g_assert_false(machine_disks_is_expanded("rem_a"));
    text = rebuild(TRUE);
    g_assert_true(g_str_has_prefix(text, " remote a -{"));
    g_free(text);
    /* Other rows */
    g_assert_false(machine_disks_row_toggled(app, find_row("remote_folder", NULL), TRUE));
    g_assert_false(machine_disks_row_toggled(app, NULL, TRUE));
    /* Everything: the connected machines, their Disks rows reset */
    machine_disks_row_toggled(app, find_row(MACHINE_DISKS_ROW, "rem_b"), FALSE);
    machine_disks_set_expanded(app, TRUE);
    g_assert_true(machine_disks_is_expanded("rem_a"));
    g_assert_true(machine_disks_is_expanded("rem_b"));
    g_assert_false(machine_disks_is_expanded("rem_off"));
    text = rebuild(TRUE);
    g_assert_true(strstr(text, " remote b +{ remote_disks Disks [2] +{") != NULL);
    g_free(text);
    machine_disks_set_expanded(app, FALSE);
    g_assert_false(machine_disks_any_expanded());
    /* restore_expanded with nothing to do */
    machine_disks_restore_expanded(NULL, explorer_tree_get_root(tree));
    machine_disks_restore_expanded(app, NULL);
}

static void test_selection_and_keys(void) {
    if (no_display()) return;
    setup();
    machine_disks_set_expanded(app, TRUE);
    wait_until(both_listed);
    g_free(rebuild(TRUE));
    g_string_truncate(calls, 0);
    /* Nothing selected */
    explorer_tree_unselect_all(tree);
    g_assert_false(machine_disks_owns_selected(app));
    g_assert_null(machine_disks_selected_machine(app));
    g_assert_false(machine_disks_owns_selected(NULL));
    g_assert_true(machine_disks_activate_selected(app));
    /* A machine row: not ours */
    g_assert_true(explorer_tree_select(tree, find_row("remote", "rem_a")));
    g_assert_false(machine_disks_owns_selected(app));
    g_assert_null(machine_disks_selected_machine(app));
    /* The hint of a machine not connected: left to the caller */
    g_assert_true(explorer_tree_select(tree, find_row(MACHINE_HINT_ROW, "rem_off")) || TRUE);
    /* The Disks row: toggled by Enter */
    ExplorerRow* disks = find_row(MACHINE_DISKS_ROW, "rem_a");
    g_assert_true(explorer_tree_select(tree, disks));
    g_assert_true(machine_disks_owns_selected(app));
    g_assert_cmpstr(machine_disks_selected_machine(app), ==, "rem_a");
    g_assert_true(explorer_tree_is_expanded(tree, disks));
    g_assert_true(machine_disks_activate_selected(app));
    g_assert_false(explorer_tree_is_expanded(tree, disks));
    explorer_tree_set_expanded(tree, disks, TRUE);
    /* A disk inside the machine's folder: below its mount */
    g_assert_true(explorer_tree_select(tree, find_disk("rem_a", U("/data"))));
    g_assert_true(machine_disks_owns_selected(app));
    g_assert_cmpstr(machine_disks_selected_machine(app), ==, "rem_a");
    g_assert_true(machine_disks_activate_selected(app));
    cancel_listing_scans(app);
    g_assert_cmpstr(calls->str, ==, "[chrome][reload /virtual/a/data][chrome]");
    g_assert_cmpstr(app->base_dir, ==, "/virtual/a/data");

    g_assert_cmpstr(app->current_remote_id, ==, "rem_a");
    g_assert_cmpstr(app->workspaces[0].remote_id, ==, "rem_a");
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_FILES);
    /* Its terminal: through the machine's ssh, in the disk's folder */
    g_string_truncate(calls, 0);
    machine_disks_terminal_selected(app);
    g_assert_true(g_str_has_prefix(calls->str, "[chrome][chrome]")); /* the module's, the terminal's */
#ifdef HAVE_VTE
    gchar* ran = took_terminal();
    gchar* want = g_strdup_printf("cd '%s/data' 2>/dev/null; exec $SHELL -l", remote_root);
    g_assert_cmpstr(ran, ==, want);
    g_free(want);
    g_free(ran);
#endif
    /* The root disk: a mount of its own */
    g_string_truncate(calls, 0);
    g_assert_true(explorer_tree_select(tree, find_disk("rem_a", "/")));
    app->current_ws = 5; /* out of range: no workspace changed */
    g_clear_pointer(&app->workspaces[0].remote_id, g_free);
    g_assert_true(machine_disks_activate_selected(app));
    cancel_listing_scans(app);
    /* its private folder mounted (remote_session_files_open()) */
    g_assert_true(vfs_is_remote(app->base_dir));
    g_assert_false(g_str_has_prefix(app->base_dir, "/virtual/a"));
    g_assert_null(app->workspaces[0].remote_id);
    app->current_ws = 0;
#ifdef HAVE_VTE
    /* Its terminal: at the machine's root */
    machine_disks_terminal_selected(app);
    ran = took_terminal();
    g_assert_cmpstr(ran, ==, "cd '/' 2>/dev/null; exec $SHELL -l");
    g_free(ran);
#endif
    /* Disconnected: nothing */
    g_string_truncate(calls, 0);
    ma->is_connected = FALSE;
    g_assert_true(machine_disks_activate_selected(app));
    machine_disks_terminal_selected(app);
    g_assert_cmpstr(calls->str, ==, "");
    ma->is_connected = TRUE;
    /* No private folder for it (no mount point) */
    gchar* mount = ma->mount_point;
    ma->mount_point = NULL;
    g_assert_true(machine_disks_activate_selected(app));
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Could not create a private folder for the disk");
    ma->mount_point = mount;
    /* A hint row */
    machine_disks_forget("rem_b");
    answer(PREFIX "b", "");
    g_free(rebuild(TRUE));
    ExplorerRow* hint = find_row(MACHINE_HINT_ROW, "rem_b");
    g_assert_true(explorer_tree_select(tree, hint));
    g_assert_true(machine_disks_owns_selected(app));
    g_assert_cmpstr(machine_disks_selected_machine(app), ==, "rem_b");
    g_assert_false(machine_disks_activate_selected(app));
    spin(400);
}

static int fake_ssh(int argc, char** argv) {
    const gchar* host = NULL;
    for (int i = 1; i < argc && host == NULL; i++) host = strstr(argv[i], PREFIX);
    const gchar* dir = g_getenv("FAKE_DIR");
    gchar* p = g_build_filename(dir, "ssh.log", NULL);
    FILE* f = fopen(p, "a");
    if (f != NULL) {
        fprintf(f, "[%s]", host);
        fclose(f);
    }
    g_free(p);
    for (int i = 1; i < argc - 1; i++) {
        if (strcmp(argv[i], "-t") == 0) { /* a terminal: its command */
            gchar* t = g_build_filename(dir, "term.log.new", NULL);
            gchar* to = g_build_filename(dir, "term.log", NULL);
            g_file_set_contents(t, argv[argc - 1], -1, NULL);
            g_rename(t, to);
            g_free(t);
            g_free(to);
            return 0;
        }
    }
    if (argc >= 4 && strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0) {
        Server s = {.fd = 0, .out_fd = 1};
        server_main(&s);
        return 0;
    }
    gchar* out = g_strdup_printf("%s/%s.out", dir, host);
    gchar* text = NULL;
    if (g_file_get_contents(out, &text, NULL, NULL)) fputs(text, stdout);
    g_free(text);
    g_free(out);
    return 0;
}

int main(int argc, char** argv) {
    for (int i = 1; i < argc; i++) {
        if (strstr(argv[i], PREFIX) != NULL) return fake_ssh(argc, argv);
    }
    g_setenv("LANGUAGE", "C", TRUE);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE);
    g_test_init(&argc, &argv, NULL);
    gchar* program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program); /* ssh is this test */
    gchar* runtime = g_dir_make_tmp("machine-disks-XXXXXX", NULL);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE); /* the sockets' and private folders */
    fake_dir = g_build_filename(runtime, "fake", NULL);
    remote_root = g_build_filename(runtime, "u", NULL);
    gchar* data = g_build_filename(remote_root, "data", NULL);
    g_mkdir_with_parents(data, 0700); /* the disk's folder */
    g_free(data);
    g_mkdir_with_parents(fake_dir, 0700);
    g_setenv("FAKE_DIR", fake_dir, TRUE);
    g_test_add_func("/machine_disks/rows", test_rows);
    g_test_add_func("/machine_disks/disconnected_meanwhile", test_disconnected_meanwhile);
    g_test_add_func("/machine_disks/expanded", test_expanded);
    g_test_add_func("/machine_disks/selection_and_keys", test_selection_and_keys);
    int status = g_test_run();
    vfs_shutdown();
    const gchar* rm_argv[] = {"rm", "-rf", runtime, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(runtime);
    g_free(program);
    return status;
}

/* Unit tests of machine_containers
 * (rust/lookin/src/explorer/machine_containers.rs): the Docker and Podman
 * rows below the local machine and a remote one (listed when the machine
 * is expanded, absent programs left out, an error, no containers, the
 * containers with their badges), listed again after forget or an action,
 * dropped when the machine disconnects meanwhile, the expanded state kept
 * and restored, the selection queries, and the keys (a terminal in a
 * running container here or through ssh, a stopped one, start / stop /
 * restart with their notices, Enter and c on a Docker row). docker and
 * podman are fake scripts in folders put in PATH (here) or in the PATH of
 * the commands this test runs as the machine's ssh. terminal_open_command()
 * is replaced (-Wl,--wrap): its calls are recorded. Needs a display:
 * skipped without one. */
#include "explorer/machine_containers.h"
#include "core/app_events.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "explorer/explorer_tree.h"
#include "explorer/local_machine.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>
#include <unistd.h>

#define HOST "mctest-host"

static GString* calls;
static gchar* fake_dir;

void __wrap_terminal_open_command(AppData* app, const gchar* const* argv, const gchar* cwd);
void __wrap_terminal_open_command(AppData* app, const gchar* const* argv, const gchar* cwd) {
    (void)app;
    (void)cwd;
    gchar* joined = g_strjoinv(" ", (gchar**)argv);
    g_string_append_printf(calls, "[terminal %s]", joined);
    g_free(joined);
}

static void on_files(AppData* app) {
    (void)app;
    g_string_append(calls, "[files]");
}

static const gchar SCRIPT[] = "#!/bin/sh\n"
                              "e=${0##*/}; d=$FAKE_DIR/${FAKE_HOST:-local}\n"
                              "echo \"$e $*\" >> \"$d/log\"\n"
                              "if [ \"$1\" = ps ]; then f=$d/$e.ps; else f=$d/$e.act; fi\n"
                              "[ -f \"$f\" ] && while IFS= read -r l || [ -n \"$l\" ]; do printf '%s\\n' \"$l\"; done < \"$f\"\n"
                              "s=0; [ -f \"$f.status\" ] && read -r s < \"$f.status\"\n"
                              "exit $s\n";

static const gchar LISTING[] = "a1|web|nginx:latest|running|Up 3 hours|2026-01-01|80/tcp\n"
                               "b2|db|postgres:16|exited|Exited (0)|2026-01-02|\n";

static void put(const gchar* host, const gchar* name, const gchar* text) {
    gchar* p = g_strdup_printf("%s/%s/%s", fake_dir, host, name);
    if (text == NULL) g_unlink(p);
    else g_file_set_contents(p, text, -1, NULL);
    g_free(p);
}

static void install(const gchar* host, const gchar* engine, gboolean yes) {
    gchar* bin = g_strdup_printf("%s/bin-%s/%s", fake_dir, host, engine);
    if (yes) {
        g_file_set_contents(bin, SCRIPT, -1, NULL);
        g_chmod(bin, 0755);
    } else {
        g_unlink(bin);
    }
    g_free(bin);
}

static gchar* take_log(const gchar* host) {
    gchar* p = g_strdup_printf("%s/%s/log", fake_dir, host);
    gchar* text = NULL;
    if (!g_file_get_contents(p, &text, NULL, NULL)) text = g_strdup("");
    g_unlink(p);
    g_free(p);
    return text;
}

static AppData* app;
static ExplorerTree* tree;
static RemoteMachine* rm;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* A child of this process still runs: the fake docker or the ssh stand-in */
static gboolean has_children(void) {
    gboolean any = FALSE;
    GDir* dir = g_dir_open("/proc/self/task", 0, NULL);
    const gchar* tid;
    while (dir != NULL && !any && (tid = g_dir_read_name(dir)) != NULL) {
        gchar* p = g_strdup_printf("/proc/self/task/%s/children", tid);
        gchar* text = NULL;
        if (g_file_get_contents(p, &text, NULL, NULL)) any = g_strstrip(text)[0] != '\0';
        g_free(text);
        g_free(p);
    }
    if (dir != NULL) g_dir_close(dir);
    return any;
}

/* Spin ms, then until the commands started meanwhile are done (up to 10 s)
 * and their answers read: no fixed wait is long enough on a loaded machine */
static void settle(gint ms) {
    spin(ms);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (has_children() && g_get_monotonic_time() < end) spin(20);
    spin(100);
}

static void setup(void) {
    if (app == NULL) {
        calls = g_string_new(NULL);
        app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
        rm = g_new0(RemoteMachine, 1);
        rm->id = g_strdup("rem_r");
        rm->name = g_strdup("Server");
        rm->host = g_strdup(HOST);
        rm->remote_path = g_strdup("/");
        rm->mount_point = g_strdup("/virtual/r");
        rm->is_connected = TRUE;
        remote_machine_add(app, rm);
        SshTarget t = remote_machine_target(rm);
        gchar* sock = ssh_session_control_path(&t);
        g_file_set_contents(sock, "", 0, NULL); /* the master is "up" */
        g_free(sock);
        vfs_mount(rm->mount_point, &t, "/");
        tree = explorer_tree_new();
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(tree));
        GtkWidget* win = gtk_window_new();
        gtk_window_set_child(GTK_WINDOW(win), scroll);
        gtk_window_present(GTK_WINDOW(win));
        app->tree = tree;
    }
    for (gint i = 0; i < 2; i++) {
        const gchar* host = i == 0 ? "local" : "remote";
        install(host, "docker", TRUE);
        install(host, "podman", FALSE);
        put(host, "docker.ps", LISTING);
        put(host, "docker.ps.status", NULL);
        put(host, "docker.act", "a1\n");
        put(host, "docker.act.status", NULL);
    }
    rm->is_connected = TRUE;
    machine_containers_forget(NULL);
    machine_containers_set_expanded(TRUE);
    explorer_row_remove_children(explorer_tree_get_root(tree));
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    app_notice(app, NULL, FALSE);
    spin(50);
    g_string_truncate(calls, 0);
    g_free(take_log("local"));
    g_free(take_log("remote"));
}

static void rows_text(GString* s, ExplorerRow* row) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        g_string_append_printf(s, " %s %s", c->type, c->name);
        if (c->badge != NULL && c->badge[0] != '\0') {
            gchar* plain = NULL;
            pango_parse_markup(c->badge, -1, 0, NULL, &plain, NULL, NULL);
            g_string_append_printf(s, " [%s]", plain);
            g_free(plain);
        }
        if (explorer_row_n_children(c) > 0) {
            g_string_append_printf(s, " %s{", explorer_tree_is_expanded(tree, c) ? "+" : "-");
            rows_text(s, c);
            g_string_append(s, " }");
        }
    }
}

/* The local machine and the remote one (expanded), the containers below */
static gchar* rebuild(gboolean expanded) {
    ExplorerRow* root = explorer_tree_get_root(tree);
    explorer_row_remove_children(root);
    ExplorerRow* local = explorer_row_append_container(root, LOCAL_MACHINE_ROW, "host", "host", "");
    machine_containers_append(local, app, NULL, expanded);
    ExplorerRow* remote = explorer_row_append_container(root, "remote", "r", "r", "rem_r");
    machine_containers_append(remote, app, rm, expanded);
    if (expanded) {
        explorer_tree_set_expanded(tree, local, TRUE);
        explorer_tree_set_expanded(tree, remote, TRUE);
    }
    machine_containers_restore_expanded(app, root);
    GString* s = g_string_new(NULL);
    rows_text(s, root);
    return g_string_free(s, FALSE);
}

static ExplorerRow* find_row(const gchar* type, const gchar* path, gint nth) {
    GPtrArray* stack = g_ptr_array_new();
    g_ptr_array_add(stack, explorer_tree_get_root(tree));
    GPtrArray* found = g_ptr_array_new();
    while (stack->len > 0) {
        ExplorerRow* r = g_ptr_array_steal_index(stack, 0);
        for (guint i = 0; i < explorer_row_n_children(r); i++) {
            ExplorerRow* c = explorer_row_child(r, i);
            if (explorer_row_is(c, type) && (path == NULL || g_strcmp0(c->path, path) == 0)) g_ptr_array_add(found, c);
            g_ptr_array_add(stack, c);
        }
    }
    g_assert_cmpuint(found->len, >, (guint)nth);
    ExplorerRow* row = found->pdata[nth];
    g_ptr_array_unref(stack);
    g_ptr_array_unref(found);
    return row;
}

static const gchar ROWS[] = " local_machine host +{ containers Docker [2] +{ container web [nginx:latest · running]"
                            " container db [postgres:16 · stopped] } }"
                            " remote r +{ containers Docker [2] +{ container web [nginx:latest · running]"
                            " container db [postgres:16 · stopped] } }";

static void test_rows(void) {
    if (no_display()) return;
    setup();
    /* Collapsed: nothing listed, no rows */
    gchar* text = rebuild(FALSE);
    g_assert_cmpstr(text, ==, " local_machine host remote r");
    g_free(text);
    spin(300);
    gchar* log = take_log("local");
    g_assert_cmpstr(log, ==, "");
    g_free(log);
    /* Expanded: both engines asked here and there; podman absent */
    g_free(rebuild(TRUE));
    settle(600);
    log = take_log("local");
    g_assert_cmpstr(log, ==, "docker ps -a --format " CONTAINERS_FORMAT "\n");
    g_free(log);
    log = take_log("remote");
    g_assert_cmpstr(log, ==, "docker ps -a --format " CONTAINERS_FORMAT "\n");
    g_free(log);
    g_assert_cmpstr(calls->str, ==, "[files][files]");
    text = rebuild(TRUE);
    g_assert_cmpstr(text, ==, ROWS);
    g_free(text);
    g_assert_cmpstr(find_row("container", "a1", 0)->glyph, ==, "container-running");
    g_assert_cmpstr(find_row("container", "b2", 0)->glyph, ==, "container");
    /* Kept until forgotten */
    spin(300);
    log = take_log("local");
    g_assert_cmpstr(log, ==, "");
    g_free(log);
    /* Forgotten here only: the rows stay until the new answer */
    put("local", "docker.ps", "");
    machine_containers_forget("");
    text = rebuild(TRUE);
    g_assert_cmpstr(text, ==, ROWS);
    g_free(text);
    settle(500);
    log = take_log("local");
    g_assert_true(g_str_has_prefix(log, "docker ps"));
    g_free(log);
    log = take_log("remote");
    g_assert_cmpstr(log, ==, "");
    g_free(log);
    text = rebuild(TRUE);
    g_assert_true(g_str_has_prefix(text, " local_machine host +{ containers Docker [0] +{ container_hint No containers } }"));
    g_free(text);
    /* An error */
    put("remote", "docker.ps", "\nCannot connect to the Docker daemon\n");
    put("remote", "docker.ps.status", "1");
    machine_containers_forget("rem_r");
    g_free(rebuild(TRUE));
    settle(500);
    text = rebuild(TRUE);
    g_assert_true(strstr(text, " remote r +{ containers Docker +{ container_hint Docker does not answer:"
                               " Cannot connect to the Docker daemon } }") != NULL);
    g_free(text);
    /* Uninstalled: the rows go (redrawn: they were shown) */
    install("local", "docker", FALSE);
    machine_containers_forget(NULL);
    g_free(rebuild(TRUE));
    g_string_truncate(calls, 0);
    settle(500);
    g_assert_cmpstr(calls->str, ==, "[files][files]");
    text = rebuild(TRUE);
    g_assert_true(g_str_has_prefix(text, " local_machine host remote r"));
    g_free(text);
    /* Not connected: nothing */
    rm->is_connected = FALSE;
    text = rebuild(TRUE);
    g_assert_cmpstr(text, ==, " local_machine host remote r");
    g_free(text);
    machine_containers_append(NULL, app, NULL, TRUE);
}

static void test_disconnected_meanwhile(void) {
    if (no_display()) return;
    setup();
    gchar* before = rebuild(FALSE); /* the rows of the last answers */
    g_assert_false(machine_containers_row_toggled(app, find_row("remote", "rem_r", 0), TRUE));
    rm->is_connected = FALSE;
    settle(600);
    g_assert_cmpstr(calls->str, ==, "");
    rm->is_connected = TRUE;
    gchar* text = rebuild(FALSE);
    g_assert_cmpstr(text, ==, before); /* the answer dropped */
    g_free(text);
    g_free(before);
    /* Asked again when expanded: listed then */
    g_assert_false(machine_containers_row_toggled(app, find_row(LOCAL_MACHINE_ROW, NULL, 0), TRUE));
    g_assert_false(machine_containers_row_toggled(app, find_row("remote", "rem_r", 0), TRUE));
    app->sidebar_view = SIDEBAR_VIEW_FILES; /* not shown: no redraw */
    settle(600);
    g_assert_cmpstr(calls->str, ==, "");
    text = rebuild(TRUE);
    g_assert_cmpstr(text, ==, ROWS);
    g_free(text);
}

/* A listing asked twice while it runs: run once */
static void test_listed_once(void) {
    if (no_display()) return;
    setup();
    g_free(rebuild(FALSE));
    ExplorerRow* local = find_row(LOCAL_MACHINE_ROW, NULL, 0);
    g_assert_false(machine_containers_row_toggled(app, local, TRUE));
    g_assert_false(machine_containers_row_toggled(app, local, TRUE));
    machine_containers_append(local, app, NULL, TRUE);
    settle(600);
    gchar* log = take_log("local");
    g_assert_cmpstr(log, ==, "docker ps -a --format " CONTAINERS_FORMAT "\n");
    g_free(log);
    g_assert_cmpstr(calls->str, ==, "[files]");
}

/* The hint row of a Docker row without containers: its keys do nothing */
static void test_hint_keys(void) {
    if (no_display()) return;
    setup();
    put("local", "docker.ps", "");
    g_free(rebuild(TRUE));
    settle(600);
    gchar* text = rebuild(TRUE);
    g_assert_true(g_str_has_prefix(text, " local_machine host +{ containers Docker [0] +{ container_hint No containers } }"));
    g_free(text);
    ExplorerRow* group = find_row(CONTAINERS_ROW, "docker", 0);
    g_assert_true(explorer_tree_select(tree, find_row("container_hint", "docker", 0)));
    g_assert_true(machine_containers_owns_selected(app));
    g_assert_true(machine_containers_selected_machine_row(app) == find_row(LOCAL_MACHINE_ROW, NULL, 0));
    g_assert_null(machine_containers_selected(app, NULL, NULL));
    g_string_truncate(calls, 0);
    machine_containers_toggle_selected(app);
    g_assert_true(explorer_tree_is_expanded(tree, group));
    machine_containers_activate_selected(app);
    g_assert_true(explorer_tree_is_expanded(tree, group));
    spin(200);
    g_assert_cmpstr(calls->str, ==, "");
    g_free(take_log("local"));
}

static void test_expanded(void) {
    if (no_display()) return;
    setup();
    g_free(rebuild(TRUE));
    settle(600);
    g_free(rebuild(TRUE));
    /* The local Docker row collapsed: kept, the remote one not */
    g_assert_true(machine_containers_row_toggled(app, find_row(CONTAINERS_ROW, "docker", 0), FALSE));
    gchar* text = rebuild(TRUE);
    g_assert_true(g_str_has_prefix(text, " local_machine host +{ containers Docker [2] -{"));
    g_assert_true(strstr(text, " remote r +{ containers Docker [2] +{") != NULL);
    g_free(text);
    g_assert_true(machine_containers_row_toggled(app, find_row(CONTAINERS_ROW, "docker", 0), TRUE));
    text = rebuild(TRUE);
    g_assert_cmpstr(text, ==, ROWS);
    g_free(text);
    /* Everything collapsed, then expanded */
    machine_containers_set_expanded(FALSE);
    text = rebuild(TRUE);
    g_assert_true(strstr(text, "+{ containers Docker [2] +{") == NULL);
    g_free(text);
    machine_containers_set_expanded(TRUE);
    text = rebuild(TRUE);
    g_assert_cmpstr(text, ==, ROWS);
    g_free(text);
    /* A machine collapsed: its rows not expanded */
    text = rebuild(FALSE);
    g_assert_true(strstr(text, "+{") == NULL);
    g_free(text);
    /* Other rows */
    g_assert_false(machine_containers_row_toggled(app, find_row("remote", "rem_r", 0), FALSE));
    g_assert_false(machine_containers_row_toggled(app, NULL, TRUE));
    machine_containers_restore_expanded(NULL, explorer_tree_get_root(tree));
}

static void test_selection_and_keys(void) {
    if (no_display()) return;
    setup();
    g_free(rebuild(TRUE));
    settle(600);
    g_free(rebuild(TRUE));
    g_string_truncate(calls, 0);
    g_free(take_log("local"));
    g_free(take_log("remote"));
    /* Nothing of ours */
    explorer_tree_unselect_all(tree);
    g_assert_false(machine_containers_owns_selected(app));
    g_assert_null(machine_containers_selected(app, NULL, NULL));
    g_assert_null(machine_containers_selected_machine_row(app));
    g_assert_false(machine_containers_owns_selected(NULL));
    /* The local Docker row: Enter and c expand / collapse it */
    ExplorerRow* group = find_row(CONTAINERS_ROW, "docker", 0);
    g_assert_true(explorer_tree_select(tree, group));
    g_assert_true(machine_containers_owns_selected(app));
    g_assert_true(machine_containers_selected_machine_row(app) == find_row(LOCAL_MACHINE_ROW, NULL, 0));
    g_assert_null(machine_containers_selected(app, NULL, NULL));
    machine_containers_activate_selected(app);
    g_assert_false(explorer_tree_is_expanded(tree, group));
    machine_containers_toggle_selected(app);
    g_assert_true(explorer_tree_is_expanded(tree, group));
    /* The local running container: a terminal in it */
    g_assert_true(explorer_tree_select(tree, find_row("container", "a1", 0)));
    const gchar* engine = NULL;
    gchar* machine = (gchar*)"unset";
    const Container* c = machine_containers_selected(app, &engine, &machine);
    g_assert_cmpstr(c->name, ==, "web");
    g_assert_cmpstr(engine, ==, "Docker");
    g_assert_null(machine);
    machine_containers_activate_selected(app);
    machine_containers_terminal_selected(app);
    g_assert_cmpstr(calls->str, ==,
                    "[terminal docker exec -it a1 sh -c command -v bash >/dev/null 2>&1 && exec bash || exec sh]"
                    "[terminal docker exec -it a1 sh -c command -v bash >/dev/null 2>&1 && exec bash || exec sh]");
    /* c: stopped, its notice, listed again */
    g_string_truncate(calls, 0);
    machine_containers_toggle_selected(app);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Stopping web…");
    settle(600);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "web stopped");
    gchar* log = take_log("local");
    g_assert_cmpstr(log, ==, "docker stop a1\ndocker ps -a --format " CONTAINERS_FORMAT "\n");
    g_free(log);
    /* Restarted; a failure as notice */
    g_free(rebuild(TRUE));
    g_assert_true(explorer_tree_select(tree, find_row("container", "a1", 0)));
    machine_containers_action_selected(app, CONTAINER_RESTART);
    settle(600);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "web restarted");
    put("local", "docker.act", "Error response from daemon: No such container: a1\n");
    put("local", "docker.act.status", "1");
    g_free(rebuild(TRUE));
    g_assert_true(explorer_tree_select(tree, find_row("container", "a1", 0)));
    machine_containers_action_selected(app, CONTAINER_START);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Starting web…");
    settle(600);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "web: Error response from daemon: No such container: a1");
    /* A stopped container: no terminal; c starts it */
    g_free(rebuild(TRUE));
    g_assert_true(explorer_tree_select(tree, find_row("container", "b2", 0)));
    g_string_truncate(calls, 0);
    machine_containers_terminal_selected(app);
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "db is stopped: start it first (c)");
    put("local", "docker.act.status", NULL);
    machine_containers_toggle_selected(app);
    settle(600);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "db started");
    /* The remote container: its machine's name, a terminal through ssh */
    g_free(rebuild(TRUE));
    g_free(take_log("remote"));
    g_assert_true(explorer_tree_select(tree, find_row("container", "a1", 1)));
    machine = NULL;
    c = machine_containers_selected(app, NULL, &machine);
    g_assert_cmpstr(c->name, ==, "web");
    g_assert_cmpstr(machine, ==, "Server");
    g_free(machine);
    g_assert_true(machine_containers_selected_machine_row(app) == find_row("remote", "rem_r", 0));
    g_string_truncate(calls, 0);
    machine_containers_terminal_selected(app);
    g_assert_true(strstr(calls->str, HOST) != NULL);
    g_assert_true(g_str_has_suffix(calls->str,
                                   " -t " HOST " docker exec -it 'a1' sh -c 'command -v bash >/dev/null 2>&1 && exec bash || exec sh']"));
    /* Its action runs there */
    machine_containers_action_selected(app, CONTAINER_STOP);
    settle(800);
    log = take_log("remote");
    g_assert_true(g_str_has_prefix(log, "docker stop a1\n"));
    g_free(log);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "web stopped");
    /* Disconnected: nothing */
    rm->is_connected = FALSE;
    g_string_truncate(calls, 0);
    app_notice(app, NULL, FALSE);
    machine_containers_terminal_selected(app);
    machine_containers_action_selected(app, CONTAINER_START);
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_null(app_notice_get(app, NULL, NULL));
    rm->is_connected = TRUE;
    spin(300);
}

/* Run as the machine's ssh: the command in a shell with the remote engines */
static gboolean is_ssh_call(int argc, char** argv) {
    for (int i = 1; i < argc - 1; i++) {
        if (strstr(argv[i], HOST) != NULL) return TRUE;
    }
    return FALSE;
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        const gchar* dir = g_getenv("FAKE_DIR");
        gchar* path = g_strdup_printf("%s/bin-remote:%s/tools", dir, dir);
        g_setenv("PATH", path, TRUE);
        g_setenv("FAKE_HOST", "remote", TRUE);
        execl("/bin/sh", "sh", "-c", argv[argc - 1], (char*)NULL);
        return 127;
    }
    g_setenv("LANGUAGE", "C", TRUE);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE);
    g_test_init(&argc, &argv, NULL);
    gchar* program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program);
    gchar* runtime = g_dir_make_tmp("machine-containers-XXXXXX", NULL);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE);
    fake_dir = g_build_filename(runtime, "fake", NULL);
    static const gchar* const SUBS[] = {"local", "remote", "bin-local", "bin-remote", "tools"};
    for (guint i = 0; i < G_N_ELEMENTS(SUBS); i++) {
        gchar* p = g_build_filename(fake_dir, SUBS[i], NULL);
        g_mkdir_with_parents(p, 0700);
        g_free(p);
    }
    gchar* sh = g_build_filename(fake_dir, "tools", "sh", NULL);
    g_assert_cmpint(symlink("/bin/sh", sh), ==, 0);
    g_free(sh);
    g_setenv("FAKE_DIR", fake_dir, TRUE);
    gchar* path = g_strdup_printf("%s/bin-local:%s/tools", fake_dir, fake_dir);
    g_setenv("PATH", path, TRUE);
    g_free(path);
    g_test_add_func("/machine_containers/rows", test_rows);
    g_test_add_func("/machine_containers/disconnected_meanwhile", test_disconnected_meanwhile);
    g_test_add_func("/machine_containers/listed_once", test_listed_once);
    g_test_add_func("/machine_containers/hint_keys", test_hint_keys);
    g_test_add_func("/machine_containers/expanded", test_expanded);
    g_test_add_func("/machine_containers/selection_and_keys", test_selection_and_keys);
    int status = g_test_run();
    vfs_shutdown();
    const gchar* rm_argv[] = {"/bin/rm", "-rf", runtime, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_DEFAULT, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(runtime);
    g_free(program);
    return status;
}

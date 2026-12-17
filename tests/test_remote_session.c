/* Unit tests of remote_session (rust/lookin/src/explorer/remote_session.rs):
 * connecting a machine through its master connection (ssh multiplexing),
 * refused, a password asked in a dialog (typed, wrong, cancelled), a host
 * key question (yes, no), a notice of ssh, the waiting connect asked again
 * or its machine deleted, a machine without an id, the master opened in
 * the background (its failure noticed) or for a command that found none,
 * no shared connection (the files' session is the connection), the files
 * and disks mounted, closing. This program is the ssh it runs (and, through
 * SSH_ASKPASS, its askpass helper): by the machine's host it opens the
 * master (its control socket made, then up until stopped), refuses, asks a
 * password ("secret" logs in), asks yes / no, sends a notice; without
 * multiplexing it serves SFTP from a folder (sftp_test_server.h). libssh
 * is off (LOOKINFILES_SSH_LIBSSH=0). Needs a display: skipped without one. */
#include "explorer/remote_session.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "core/ssh_askpass.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "widgets/dialog.h"
#include "display_test.h"
#include "sftp_test_server.h"

#include <glib/gstdio.h>
#include <string.h>
#include <unistd.h>

#define PREFIX "rstest-"

static gchar* program;
static gchar* home;
static gchar* blocker; /* the runtime folder's "ssh" made a file: no multiplexing */
static AppData* app;
static GtkWidget* win;

/* How the next dialog is answered */
static gint answer;            /* 0 OK / Yes, 1 Cancel / No, 2 dismissed */
static const gchar* password;  /* typed in a password dialog */
static GString* seen;          /* the dialogs seen: title, buttons, entry after */
static gint again;             /* 1: connect again while waiting, 2: the machine deleted */
static RemoteMachine* waiting;

/* The runtime folder's "ssh" made a file (no multiplexing) or not: the
 * folder of the sockets emptied first */
static void set_mux(gboolean mux) {
    GDir* d = g_dir_open(blocker, 0, NULL);
    if (d != NULL) {
        const gchar* name;
        while ((name = g_dir_read_name(d)) != NULL) {
            gchar* p = g_build_filename(blocker, name, NULL);
            g_unlink(p);
            g_free(p);
        }
        g_dir_close(d);
        g_rmdir(blocker);
    }
    g_unlink(blocker);
    if (!mux) g_assert_true(g_file_set_contents(blocker, "", 0, NULL));
}
static gboolean again_result;
static gchar* again_error;
static GString* notices; /* every app_notice() since setup() */

static void on_status(AppData* a) {
    const gchar* n = app_notice_get(a, NULL, NULL);
    g_string_append_printf(notices, "[%s]", n != NULL ? n : "-");
}

static gchar* log_path(void) {
    return g_build_filename(home, "ssh.log", NULL);
}

static gchar* take_log(void) {
    gchar* p = log_path();
    gchar* text = NULL;
    if (!g_file_get_contents(p, &text, NULL, NULL)) text = g_strdup("");
    g_unlink(p);
    g_free(p);
    return text;
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* find_dialog(void) {
    GtkWidget* stack[64];
    gint n = 0;
    stack[n++] = gtk_window_get_child(GTK_WINDOW(win));
    GtkWidget* found = NULL;
    while (n > 0) {
        GtkWidget* w = stack[--n];
        if (w == NULL) continue;
        if (APP_IS_DIALOG(w)) found = w;
        for (GtkWidget* c = gtk_widget_get_last_child(w); c != NULL && n < 64; c = gtk_widget_get_prev_sibling(c)) {
            stack[n++] = c;
        }
    }
    return found;
}

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The labels of the buttons and texts below w, in order */
static void texts(GtkWidget* w, GString* out) {
    if (GTK_IS_BUTTON(w) && gtk_button_get_label(GTK_BUTTON(w)) != NULL) {
        g_string_append_printf(out, "[%s]", gtk_button_get_label(GTK_BUTTON(w)));
        return;
    }
    if (GTK_IS_LABEL(w)) g_string_append_printf(out, "'%s'", gtk_label_get_text(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) texts(c, out);
}

/* Answers the dialogs; the connect asked again or the machine deleted */
static gboolean drive(gpointer data) {
    (void)data;
    if (again != 0 && waiting != NULL) {
        if (again == 1) {
            again_result = remote_session_connect(app, waiting, "/virtual/again", &again_error);
        } else {
            remote_machine_delete(app, waiting);
        }
        again = 0;
        waiting = NULL;
    }
    GtkWidget* dialog = find_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    texts(dialog, seen);
    GtkWidget* entry = find_type(dialog, GTK_TYPE_PASSWORD_ENTRY);
    if (entry != NULL) {
        g_object_ref(entry); /* read after the dialog is gone */
        gtk_editable_set_text(GTK_EDITABLE(entry), password);
    }
    if (answer == 0) {
        app_dialog_response(APP_DIALOG(dialog), entry != NULL ? APP_RESPONSE_OK : APP_RESPONSE_YES);
    } else if (answer == 1) {
        app_dialog_response(APP_DIALOG(dialog), entry != NULL ? APP_RESPONSE_CANCEL : APP_RESPONSE_NO);
    } else {
        app_dialog_dismiss_top(GTK_WINDOW(win));
    }
    if (entry != NULL) {
        g_string_append_printf(seen, " entry '%s'", gtk_editable_get_text(GTK_EDITABLE(entry)));
        g_object_unref(entry);
    }
    g_string_append(seen, "\n");
    return G_SOURCE_CONTINUE;
}

static RemoteMachine* machine(const gchar* id, const gchar* what, const gchar* name) {
    RemoteMachine* rm = g_new0(RemoteMachine, 1);
    rm->id = g_strdup(id);
    rm->name = g_strdup(name);
    rm->host = g_strconcat(PREFIX, what, NULL);
    rm->remote_path = g_build_filename(home, "rmt", NULL);
    rm->identity_file = g_strdup("");
    rm->mount_point = g_strdup_printf("/virtual/%s", id);
    rm->is_connected = TRUE;
    remote_machine_add(app, rm);
    return rm;
}

static void setup(gboolean mux) {
    if (app == NULL) {
        seen = g_string_new(NULL);
        notices = g_string_new(NULL);
        app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 600, 500);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(gtk_label_new("x")));
        gtk_window_present(GTK_WINDOW(win));
        app->window = GTK_WINDOW(win);
        remote_session_init(app, program);
        g_assert_nonnull(ssh_askpass_address());
    }
    while (remote_machine_list(app) != NULL) {
        RemoteMachine* rm = remote_machine_list(app)->data;
        remote_session_close(rm);
        remote_machine_delete(app, rm);
    }
    set_mux(mux);
    app->window = GTK_WINDOW(win);
    app_notice(app, NULL, FALSE);
    answer = 0;
    password = "secret";
    g_string_truncate(seen, 0);
    spin(50);
    g_free(take_log());
    g_string_truncate(notices, 0);
}

/* remote_session_connect() with the dialogs answered meanwhile */
static gboolean connect_rm(RemoteMachine* rm, gchar** error) {
    guint t = g_timeout_add(10, drive, NULL);
    gchar* mount = g_strdup(rm != NULL ? rm->mount_point : "/virtual/none");
    *error = (gchar*)"unset";
    gboolean ok = remote_session_connect(app, rm, mount, error);
    g_free(mount);
    g_source_remove(t);
    return ok;
}

static void wait_driven(gint ms) {
    guint t = g_timeout_add(10, drive, NULL);
    spin(ms);
    g_source_remove(t);
}

static void test_connect(void) {
    if (no_display()) return;
    setup(TRUE);
    RemoteMachine* rm = machine("rem_ok", "ok", "Server");
    gchar* error = NULL;
    g_assert_true(connect_rm(rm, &error));
    g_assert_null(error);
    g_assert_null(app_notice_get(app, NULL, NULL)); /* "Connecting to Server…" cleared */
    g_assert_cmpstr(notices->str, ==, "[Connecting to Server…][-]");
    gchar* log = take_log();
    g_assert_cmpstr(log, ==, "master " PREFIX "ok\n");
    g_free(log);
    /* Up: not opened again */
    g_assert_true(connect_rm(rm, &error));
    remote_session_open_master(rm);
    spin(200);
    log = take_log();
    g_assert_cmpstr(log, ==, "");
    g_free(log);
    /* The files and a disk of its own mounted, then closed */
    gchar* disk = remote_machine_disk_local(rm, "/srv");
    g_assert_nonnull(disk);
    remote_session_files_open(rm);
    g_assert_true(vfs_is_remote(rm->mount_point));
    g_assert_true(vfs_is_remote(disk));
    remote_session_close(rm);
    g_assert_false(vfs_is_remote(rm->mount_point));
    g_assert_false(vfs_is_remote(disk));
    g_free(disk);
    /* Closed: its master opened again */
    remote_session_open_master(rm);
    spin(300);
    log = take_log();
    g_assert_cmpstr(log, ==, "master " PREFIX "ok\n");
    g_free(log);
    /* NULL machine, no id, NULL mount: nothing */
    remote_session_files_open(NULL);
    remote_session_open_master(NULL);
    remote_session_close(NULL);
    g_assert_false(connect_rm(NULL, &error));
    g_assert_null(error);
    gchar* id = rm->id;
    rm->id = NULL;
    g_assert_false(connect_rm(rm, &error));
    g_assert_null(error);
    remote_session_open_master(rm);
    rm->id = id;
    spin(100);
    log = take_log();
    g_assert_cmpstr(log, ==, "");
    g_free(log);
    g_assert_cmpstr(seen->str, ==, "");
}

static void test_refused(void) {
    if (no_display()) return;
    setup(TRUE);
    RemoteMachine* rm = machine("rem_bad", "bad", "");
    gchar* error = NULL;
    g_assert_false(connect_rm(rm, &error));
    g_assert_nonnull(error);
    g_assert_nonnull(strstr(error, "Connection refused"));
    g_free(error);
    g_free(take_log());
    /* The failure is the connect's: not noticed; the machine named by its host */
    g_assert_cmpstr(notices->str, ==, "[Connecting to " PREFIX "bad…][-]");
    /* Failed: a command finding no master does not open it again */
    SshTarget t = remote_machine_target(rm);
    g_ptr_array_unref(ssh_session_argv(&t, 0));
    spin(300);
    gchar* log = take_log();
    g_assert_cmpstr(log, ==, "");
    g_free(log);
    /* Opened in the background (asked): its failure noticed, by the host
     * (the machine has no name) */
    remote_session_open_master(rm);
    spin(400);
    log = take_log();
    g_assert_cmpstr(log, ==, "master " PREFIX "bad\n");
    g_free(log);
    const gchar* notice = app_notice_get(app, NULL, NULL);
    g_assert_nonnull(notice);
    g_assert_true(g_str_has_prefix(notice, "Cannot open the SSH connection to " PREFIX "bad: "));
    g_assert_nonnull(strstr(notice, "Connection refused"));
}

static void test_master_missing(void) {
    if (no_display()) return;
    setup(TRUE);
    RemoteMachine* off = machine("rem_off", "ok", "Off");
    off->is_connected = FALSE;
    off->port = 2222;
    machine("rem_other", "ok-x", "Other");
    RemoteMachine* rm = machine("rem_ok2", "ok", "Server");
    /* A command for a machine not connected: nothing */
    SshTarget t = remote_machine_target(off);
    g_ptr_array_unref(ssh_session_argv(&t, 0));
    spin(300);
    gchar* log = take_log();
    g_assert_cmpstr(log, ==, "");
    g_free(log);
    /* For a connected one: its master opened */
    t = remote_machine_target(rm);
    g_ptr_array_unref(ssh_session_argv(&t, 0));
    spin(300);
    log = take_log();
    g_assert_cmpstr(log, ==, "master " PREFIX "ok\n");
    g_free(log);
    remote_session_close(rm);
}

static void test_password(void) {
    if (no_display()) return;
    setup(TRUE);
    RemoteMachine* rm = machine("rem_ask", "ask", "Asking");
    gchar* error = NULL;
    /* Typed: logged in, the secret not kept in the dialog */
    g_assert_true(connect_rm(rm, &error));
    g_assert_cmpstr(seen->str, ==, "'SSH Authentication''Password:'[_Cancel][_OK] entry ''\n");
    gchar* log = take_log();
    g_assert_cmpstr(log, ==, "master " PREFIX "ask\nanswered\n");
    g_free(log);
    remote_session_close(rm);
    /* Wrong */
    g_string_truncate(seen, 0);
    password = "wrong";
    g_assert_false(connect_rm(rm, &error));
    g_assert_nonnull(strstr(error, "Permission denied"));
    g_free(error);
    remote_session_close(rm);
    /* Cancelled, dismissed: no answer */
    for (gint a = 1; a <= 2; a++) {
        g_string_truncate(seen, 0);
        g_free(take_log());
        password = "secret";
        answer = a;
        g_assert_false(connect_rm(rm, &error));
        g_free(error);
        log = take_log();
        g_assert_cmpstr(log, ==, "master " PREFIX "ask\nno answer\n");
        g_free(log);
        remote_session_close(rm);
    }
    /* No window: refused without a dialog */
    g_string_truncate(seen, 0);
    app->window = NULL;
    answer = 0;
    g_assert_false(connect_rm(rm, &error));
    g_free(error);
    g_assert_cmpstr(seen->str, ==, "");
    app->window = GTK_WINDOW(win);
    remote_session_close(rm);
}

static void test_confirm(void) {
    if (no_display()) return;
    setup(TRUE);
    RemoteMachine* rm = machine("rem_confirm", "confirm", "Host");
    gchar* error = NULL;
    g_assert_true(connect_rm(rm, &error));
    g_assert_true(g_str_has_prefix(seen->str, "'SSH Confirmation''The authenticity of host can't be established."));
    g_assert_true(g_str_has_suffix(seen->str, "(yes/no)?'[_No][_Yes]\n"));
    remote_session_close(rm);
    for (answer = 1; answer <= 2; answer++) { /* No, dismissed */
        g_assert_false(connect_rm(rm, &error));
        g_assert_nonnull(strstr(error, "Host key verification failed"));
        g_free(error);
        remote_session_close(rm);
    }
}

static void test_notice(void) {
    if (no_display()) return;
    setup(TRUE);
    RemoteMachine* rm = machine("rem_notice", "notice", "N");
    /* In the background: ssh's notice shown, trimmed and made valid UTF-8 */
    remote_session_open_master(rm);
    wait_driven(400);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==,
                    "Warning: Permanently added the host key \357\277\275 to the list of known hosts.");
    g_assert_cmpstr(seen->str, ==, "");
    remote_session_close(rm);
}

static void test_again_and_deleted(void) {
    if (no_display()) return;
    setup(TRUE);
    RemoteMachine* rm = machine("rem_slow", "slow", "Slow");
    gchar* error = NULL;
    /* Asked again while it waits: refused at once, without an error */
    again = 1;
    waiting = rm;
    again_error = (gchar*)"unset";
    g_assert_true(connect_rm(rm, &error));
    g_assert_false(again_result);
    g_assert_null(again_error);
    remote_session_close(rm);
    /* Deleted while it waits: not connected */
    again = 2;
    waiting = rm;
    g_assert_false(connect_rm(rm, &error));
    g_free(error);
}

static void test_no_mux(void) {
    if (no_display()) return;
    setup(FALSE);
    RemoteMachine* rm = machine("rem_files", "ok", "Files");
    gchar* error = NULL;
    /* No master to open: the files' session is the connection */
    remote_session_open_master(rm);
    spin(200);
    gchar* log = take_log();
    g_assert_cmpstr(log, ==, "");
    g_free(log);
    g_assert_true(connect_rm(rm, &error));
    g_assert_null(error);
    g_assert_true(vfs_is_remote(rm->mount_point));
    log = take_log();
    g_assert_cmpstr(log, ==, "sftp " PREFIX "ok\n");
    g_free(log);
    remote_session_close(rm);
    g_assert_false(vfs_is_remote(rm->mount_point));
    /* Refused: unmounted, the error kept */
    RemoteMachine* bad = machine("rem_files_bad", "bad", "Bad");
    g_assert_false(connect_rm(bad, &error));
    g_assert_nonnull(error);
    g_free(error);
    g_assert_false(vfs_is_remote(bad->mount_point));
    /* Its folder missing still says it is connected */
    RemoteMachine* gone = machine("rem_files_gone", "ok", "Gone");
    g_free(gone->remote_path);
    gone->remote_path = g_build_filename(home, "rmt", "missing", NULL);
    g_assert_true(connect_rm(gone, &error));
    g_assert_null(error);
    remote_session_close(gone);
    set_mux(TRUE);
}

/* ---- the fake ssh -------------------------------------------------------- */

static const gchar* ssh_host(int argc, char** argv) {
    for (int i = 1; i < argc; i++) {
        const gchar* h = strstr(argv[i], PREFIX);
        if (h != NULL) return h;
    }
    return NULL;
}

static void ssh_log(const gchar* line) {
    gchar* p = log_path();
    FILE* f = fopen(p, "a");
    if (f != NULL) {
        fprintf(f, "%s\n", line);
        fclose(f);
    }
    g_free(p);
}

/* The askpass program asked as ssh does: its answer, NULL when refused */
static gchar* ask(const gchar* kind, const gchar* prompt) {
    const gchar* askpass = g_getenv("SSH_ASKPASS");
    if (askpass == NULL) return NULL;
    if (kind != NULL) g_setenv("SSH_ASKPASS_PROMPT", kind, TRUE);
    else g_unsetenv("SSH_ASKPASS_PROMPT");
    /* A question nobody answers (no window to ask in) is given up */
    gchar* argv[] = {(gchar*)"timeout", (gchar*)"5", (gchar*)askpass, (gchar*)prompt, NULL};
    gchar* out = NULL;
    gint status = 0;
    if (!g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, &out, NULL, &status, NULL) ||
        !g_spawn_check_wait_status(status, NULL)) {
        g_free(out);
        return NULL;
    }
    return out;
}

static int fake_ssh(int argc, char** argv) {
    const gchar* host = ssh_host(argc, argv);
    gboolean master = FALSE;
    const gchar* control = NULL;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "ControlMaster=yes") == 0) master = TRUE;
        if (g_str_has_prefix(argv[i], "ControlPath=")) control = argv[i] + strlen("ControlPath=");
    }
    gboolean sftp = argc >= 4 && strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0;
    gchar* line = g_strdup_printf("%s %s", master ? "master" : sftp ? "sftp" : "command", host);
    ssh_log(line);
    g_free(line);
    if (!master && !sftp) {
        execl("/bin/sh", "sh", "-c", argv[argc - 1], (char*)NULL);
        return 127;
    }
    const gchar* what = host + strlen(PREFIX);
    if (g_str_has_prefix(what, "bad")) {
        fprintf(stderr, "ssh: connect to host %s port 22: Connection refused\r\n", host);
        return 255;
    }
    if (g_str_has_prefix(what, "slow")) g_usleep(300000);
    if (g_str_has_prefix(what, "ask")) {
        gchar* pw = ask(NULL, "Password:");
        gboolean ok = pw != NULL && strcmp(pw, "secret\n") == 0;
        ssh_log(pw != NULL ? "answered" : "no answer");
        g_free(pw);
        if (!ok) {
            fprintf(stderr, "Permission denied, please try again.\r\nPermission denied (publickey,password).\r\n");
            return 255;
        }
    } else if (g_str_has_prefix(what, "confirm")) {
        gchar* yes = ask("confirm", "The authenticity of host can't be established.\n"
                                    "Are you sure you want to continue connecting (yes/no)? ");
        gboolean ok = yes != NULL && strcmp(yes, "yes\n") == 0;
        g_free(yes);
        if (!ok) {
            fprintf(stderr, "Host key verification failed.\r\n");
            return 255;
        }
    } else if (g_str_has_prefix(what, "notice")) {
        g_free(ask("none", "  Warning: Permanently added the host key \xff to the list of known hosts.  \n"));
    }
    if (sftp) {
        Server s = {.fd = 0, .out_fd = 1};
        server_main(&s);
        return 0;
    }
    if (control != NULL) g_file_set_contents(control, "", 0, NULL);
    /* As ssh -N: up until stopped (SIGTERM), or until the test is gone */
    pid_t parent = getppid();
    while (getppid() == parent) g_usleep(50000);
    if (control != NULL) g_unlink(control);
    return 0;
}

int main(int argc, char** argv) {
    if (ssh_askpass_is_helper(argc, argv)) return ssh_askpass_helper_main(argc, argv);
    if (ssh_host(argc, argv) != NULL) {
        home = g_strdup(g_get_home_dir()); /* the test's, for the log */
        return fake_ssh(argc, argv);
    }
    g_setenv("LANGUAGE", "C", TRUE);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE);
    g_test_init(&argc, &argv, NULL);
    program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program);
    gchar* runtime = g_dir_make_tmp("remote-session-run-XXXXXX", NULL);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE);
    home = g_dir_make_tmp("remote-session-XXXXXX", NULL);
    g_setenv("HOME", home, TRUE); /* the ssh log, the machines' folders */
    gchar* rmt = g_build_filename(home, "rmt", "sub", NULL);
    g_mkdir_with_parents(rmt, 0700);
    g_free(rmt);
    gchar* rdir = app_runtime_dir();
    blocker = g_build_filename(rdir, "ssh", NULL);
    g_free(rdir);
    g_test_add_func("/remote_session/connect", test_connect);
    g_test_add_func("/remote_session/refused", test_refused);
    g_test_add_func("/remote_session/master_missing", test_master_missing);
    g_test_add_func("/remote_session/password", test_password);
    g_test_add_func("/remote_session/confirm", test_confirm);
    g_test_add_func("/remote_session/notice", test_notice);
    g_test_add_func("/remote_session/again_and_deleted", test_again_and_deleted);
    g_test_add_func("/remote_session/no_mux", test_no_mux);
    int status = g_test_run();
    if (app != NULL) {
        remote_session_shutdown();
        g_assert_null(ssh_askpass_address());
    }
    const gchar* rm_argv[] = {"rm", "-rf", home, runtime, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(blocker);
    g_free(home);
    g_free(runtime);
    g_free(program);
    return status;
}

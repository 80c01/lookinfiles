/* Differential test of remote_session (tools/rust_difftest.sh
 * src/explorer/remote_session.c), on the frame of gtk_side.h. ssh_session,
 * ssh_askpass, vfs, remote_store and the dialogs are Rust on both sides;
 * libssh is off (LOOKINFILES_SSH_LIBSSH=0): the OpenSSH program runs.
 *
 * This program is that ssh (and, through SSH_ASKPASS, its askpass helper):
 * by the machine's host it opens the master (the control socket made, then
 * it waits for its input to close), refuses ("Connection refused"), asks a
 * password first through SSH_ASKPASS ("secret" logs in, anything else is
 * refused), a yes / no question, sends a notice, or is slow; without
 * multiplexing it serves SFTP from the side's folder (tests/
 * sftp_test_server.h) or refuses the same way; its calls are logged.
 * remote_session_init() at the start of the run, remote_session_shutdown()
 * at its end. Each round: machines added again (names or none), connected
 * or not; multiplexing on or off (the runtime folder's "ssh" made a file:
 * no control socket, the files' session is the connection). Random steps:
 * remote_session_connect() (NULL machine, no id, a mount folder), a timeout
 * answering the prompt dialogs (a password typed, OK, Cancel, dismissed),
 * calling connect again meanwhile (refused at once) or deleting the
 * machine while it waits; remote_session_open_master() then waiting;
 * remote_session_files_open() and remote_session_close() (the mounts seen
 * by vfs_is_remote()); a command finding no master (ssh_session_argv()
 * without the socket: the module opens it for the connected machine); the
 * master opened twice at once, or in the background then a connect finding
 * it starting; a connect (refused maybe) then a command finding no master;
 * no window at times (no dialog); a machine's folder missing. Names none, empty or set. Compared after
 * each step: the returns and error texts, the dialogs seen (texts and
 * buttons), every notice, the fake ssh's log, the mounts; HOME masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "explorer/remote_session.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "core/ssh_askpass.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "widgets/dialog.h"
#include "../../tests/sftp_test_server.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <unistd.h>

void c_remote_session_init(AppData* app, const gchar* argv0);
void c_remote_session_shutdown(void);
gboolean c_remote_session_connect(AppData* app, RemoteMachine* rm, const gchar* mount_dir, gchar** error_text);
void c_remote_session_open_master(RemoteMachine* rm);
void c_remote_session_files_open(RemoteMachine* rm);
void c_remote_session_close(RemoteMachine* rm);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define PREFIX "rsdiff-"

static gchar* home;
static gchar* argv0;
static GString* events;
static GtkWidget* win;
static AppData* app;
static gint answer;     /* 0 OK, 1 Cancel, 2 dismissed */
static gint again;      /* 1: connect again while waiting, 2: delete the machine */
static RemoteMachine* waiting;
static GString* notices; /* every app_notice() of the step */

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(text, home, -1);
    gchar* m = g_strjoinv("<home>", parts);
    g_strfreev(parts);
    return m;
}

static const gchar* const HOSTS[] = {PREFIX "ok",     PREFIX "bad",  PREFIX "ask",   PREFIX "confirm",
                                     PREFIX "notice", PREFIX "slow", PREFIX "ask-b", PREFIX "ok-b"};

static gchar* log_path(void) {
    return g_build_filename(g_get_home_dir(), "ssh.log", NULL);
}

static gchar* take_log(void) {
    gchar* p = log_path();
    gchar* text = NULL;
    if (!g_file_get_contents(p, &text, NULL, NULL)) text = g_strdup("");
    g_unlink(p);
    g_free(p);
    gchar* m = masked(text);
    g_free(text);
    return m;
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

static void note_notice(void) {
    const gchar* n = app_notice_get(app, NULL, NULL);
    gchar* m = masked(n);
    g_string_append_printf(events, "\nnotice %s", m);
    g_free(m);
}

static void on_status(AppData* a) {
    const gchar* n = app_notice_get(a, NULL, NULL);
    gchar* m = masked(n);
    g_string_append_printf(notices, "\n  notice %s", m);
    g_free(m);
}

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog();
    if (again != 0 && waiting != NULL) {
        note_notice();
        if (again == 1) {
            gchar* err = (gchar*)"unset";
            gboolean ok = CALL(remote_session_connect)(app, waiting, "/virtual/x", &err);
            g_string_append_printf(events, "\nagain -> %d %s", ok, err != NULL ? err : "(null)");
        } else {
            g_string_append_printf(events, "\ndeleted %s", waiting->id);
            remote_machine_delete(app, waiting);
        }
        again = 0;
        waiting = NULL;
    }
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gint64 end = g_get_monotonic_time() + 30000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    gchar* dump = widget_dump(dialog);
    gchar* m = masked(dump);
    g_string_append_printf(events, "\n[dialog\n%s]", m);
    g_free(m);
    g_free(dump);
    GtkWidget* entry = widget_dump_nth(dialog, GTK_TYPE_PASSWORD_ENTRY, 0);
    if (entry != NULL) {
        const gchar* pw = gtk_side_pick(3) != 0 ? "secret" : "wrong";
        g_string_append_printf(events, "\ntyped %s", pw);
        gtk_editable_set_text(GTK_EDITABLE(entry), pw);
    }
    g_string_append_printf(events, "\nanswer %d", answer);
    if (answer == 0) {
        app_dialog_response(APP_DIALOG(dialog), entry != NULL ? APP_RESPONSE_OK : APP_RESPONSE_YES);
    } else if (answer == 1) {
        app_dialog_response(APP_DIALOG(dialog), entry != NULL ? APP_RESPONSE_CANCEL : APP_RESPONSE_NO);
    } else {
        app_dialog_dismiss_top(GTK_WINDOW(win));
    }
    if (entry != NULL) g_string_append_printf(events, "\nentry after '%s'", gtk_editable_get_text(GTK_EDITABLE(entry)));
    return G_SOURCE_CONTINUE;
}

static void add_machines(void) {
    while (remote_machine_list(app) != NULL) remote_machine_delete(app, remote_machine_list(app)->data);
    for (guint i = 0; i < G_N_ELEMENTS(HOSTS); i++) {
        if (gtk_side_pick(5) == 0) continue;
        RemoteMachine* rm = g_new0(RemoteMachine, 1);
        rm->id = g_strdup_printf("rem_%u", i);
        gint named = gtk_side_pick(4);
        rm->name = named == 0 ? NULL : named == 1 ? g_strdup("") : g_strdup_printf("Machine %u", i);
        rm->host = g_strdup(HOSTS[i]);
        rm->user = gtk_side_pick(2) ? g_strdup("u") : NULL;
        rm->port = gtk_side_pick(4) == 0 ? 2222 : 22;
        rm->remote_path = g_build_filename(home, gtk_side_pick(3) == 0 ? "missing" : "rmt", NULL);
        rm->identity_file = g_strdup("");
        rm->mount_point = g_strdup_printf("/virtual/m%u", i);
        rm->is_connected = gtk_side_pick(2);
        remote_machine_add(app, rm);
        if (gtk_side_pick(4) == 0) {
            gchar* local = remote_machine_disk_local(rm, "/srv");
            g_free(local);
        }
    }
}

static RemoteMachine* some_machine(void) {
    GList* list = remote_machine_list(app);
    if (list == NULL || gtk_side_pick(12) == 0) return NULL;
    return g_list_nth_data(list, gtk_side_pick((gint)g_list_length(list)));
}

static void mounts(GString* r) {
    g_string_append(r, "\nmounts:");
    for (guint i = 0; i < G_N_ELEMENTS(HOSTS); i++) {
        gchar* p = g_strdup_printf("/virtual/m%u", i);
        g_string_append_printf(r, " %d", vfs_is_remote(p));
        g_free(p);
    }
    for (GList* l = remote_machine_list(app); l != NULL; l = l->next) {
        RemoteMachine* rm = l->data;
        const gchar* local = NULL;
        for (guint i = 1; remote_machine_mount_nth(rm, i, &local, NULL); i++) {
            g_string_append_printf(r, " %s:%d", rm->id, vfs_is_remote(local));
        }
    }
}

static gchar* blocker;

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

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    events = g_string_new(NULL);
    gchar* rmt = g_build_filename(home, "rmt", "sub", NULL);
    g_mkdir_with_parents(rmt, 0700);
    g_free(rmt);
    gchar* runtime = app_runtime_dir();
    blocker = g_build_filename(runtime, "ssh", NULL);
    g_free(runtime);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    app = g_new0(AppData, 1);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 600, 500);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(gtk_label_new("x")));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    notices = g_string_new(NULL);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    GString* r = g_string_new("init");
    CALL(remote_session_init)(app, argv0);
    g_string_append_printf(r, " askpass %d", ssh_askpass_address() != NULL);
    gtk_side_record("init", r->str);
    g_string_free(r, TRUE);
    gtk_side_set_state(NULL, NULL);
    for (guint round = 0; round < rounds; round++) {
        add_machines();
        gboolean mux = gtk_side_pick(2) != 0;
        set_mux(mux);
        gint steps = 2 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            r = g_string_new(NULL);
            gint what = gtk_side_pick(13);
            gboolean nowin = gtk_side_pick(5) == 0;
            app->window = nowin ? NULL : GTK_WINDOW(win);
            RemoteMachine* rm = some_machine();
            g_string_append_printf(r, "round %u mux %d step %d nowin %d machine %s %s %s:", round, mux, what, nowin,
                                   rm != NULL ? rm->id : "-", rm != NULL ? rm->host : "-",
                                   rm != NULL && g_str_has_suffix(rm->remote_path, "missing") ? "missing" : "-");
            g_string_truncate(events, 0);
            g_string_truncate(notices, 0);
            answer = gtk_side_pick(3);
            switch (what) {
            case 0:
            case 1:
            case 2:
            case 3: {
                again = gtk_side_pick(3) == 0 ? 1 + gtk_side_pick(2) : 0;
                waiting = again != 0 ? rm : NULL;
                gchar* id = NULL;
                if (rm != NULL && gtk_side_pick(5) == 0) { /* a machine without an id */
                    id = rm->id;
                    rm->id = NULL;
                    g_string_append(r, " no id");
                }
                gchar* err = (gchar*)"unset";
                guint t = g_timeout_add(10, drive, NULL);
                gchar* mount = g_strdup(rm != NULL ? rm->mount_point : "/virtual/x"); /* rm may be deleted meanwhile */
                gboolean ok = CALL(remote_session_connect)(app, rm, mount, &err);
                g_free(mount);
                g_source_remove(t);
                if (id != NULL) rm->id = id;
                again = 0;
                waiting = NULL;
                gchar* m = masked(err);
                g_string_append_printf(r, " connect -> %d '%s'%s", ok, m, events->str);
                g_free(m);
                if (err != NULL && g_strcmp0(err, "unset") != 0) g_free(err);
                break;
            }
            case 4:
            case 5: {
                guint t = g_timeout_add(10, drive, NULL);
                CALL(remote_session_open_master)(rm);
                gtk_side_wait(win, 400); /* the master opens (or not) in the background */
                g_source_remove(t);
                g_string_append(r, events->str);
                break;
            }
            case 6: CALL(remote_session_files_open)(rm); break;
            case 7: CALL(remote_session_close)(rm); break;
            case 10:
            case 11: {
                /* Opened twice at once (the second finds it starting), or
                 * connected (refused, maybe) then a command finds no master */
                guint t = g_timeout_add(10, drive, NULL);
                if (what == 10) {
                    CALL(remote_session_open_master)(rm);
                    CALL(remote_session_open_master)(rm);
                } else if (rm != NULL) {
                    gchar* err = NULL;
                    gboolean ok = CALL(remote_session_connect)(app, rm, rm->mount_point, &err);
                    gchar* m = masked(err);
                    g_string_append_printf(r, " connect -> %d '%s'", ok, m);
                    g_free(m);
                    g_free(err);
                    SshTarget st = remote_machine_target(rm);
                    g_ptr_array_unref(ssh_session_argv(&st, 0));
                }
                gtk_side_wait(win, 400);
                g_source_remove(t);
                g_string_append(r, events->str);
                break;
            }
            case 12: {
                /* Opened in the background, then a connect finds it starting */
                guint t = g_timeout_add(10, drive, NULL);
                CALL(remote_session_open_master)(rm);
                gchar* err = NULL;
                gchar* mount = g_strdup(rm != NULL ? rm->mount_point : "/virtual/x");
                gboolean ok = CALL(remote_session_connect)(app, rm, mount, &err);
                g_free(mount);
                gtk_side_wait(win, 100);
                g_source_remove(t);
                gchar* m = masked(err);
                g_string_append_printf(r, " connect -> %d '%s'%s", ok, m, events->str);
                g_free(m);
                g_free(err);
                break;
            }
            case 8: {
                /* A command finds no master: the module opens it for a connected machine */
                if (rm != NULL) {
                    SshTarget t = remote_machine_target(rm);
                    GPtrArray* argv = ssh_session_argv(&t, 0);
                    g_ptr_array_unref(argv);
                }
                guint t = g_timeout_add(10, drive, NULL);
                gtk_side_wait(win, 400);
                g_source_remove(t);
                g_string_append(r, events->str);
                break;
            }
            default: {
                /* An entry made, then a connect: the machine's master as it is */
                guint t = g_timeout_add(10, drive, NULL);
                gtk_side_wait(win, 150);
                g_source_remove(t);
                g_string_append(r, events->str);
                break;
            }
            }
            gtk_side_wait(win, 20);
            const gchar* notice = app_notice_get(app, NULL, NULL);
            gchar* mn = masked(notice);
            gchar* log = take_log();
            g_string_append_printf(r, "\nnotice %s\nssh %s", mn, log);
            g_free(mn);
            g_free(log);
            mounts(r);
            g_string_append(r, notices->str);
            app->window = GTK_WINDOW(win);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
    }
    CALL(remote_session_shutdown)();
    gtk_side_wait(win, 50);
    r = g_string_new("shutdown");
    g_string_append_printf(r, " askpass %d", ssh_askpass_address() != NULL);
    mounts(r);
    gtk_side_record("shutdown", r->str);
    g_string_free(r, TRUE);
    gtk_window_destroy(GTK_WINDOW(win));
    gtk_side_wait(NULL, 0);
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
    const gchar* program = g_getenv("SSH_ASKPASS");
    if (program == NULL) return NULL;
    if (kind != NULL) g_setenv("SSH_ASKPASS_PROMPT", kind, TRUE);
    else g_unsetenv("SSH_ASKPASS_PROMPT");
    /* A question nobody answers (no window to ask in) is given up */
    gchar* argv[] = {(gchar*)"timeout", (gchar*)"5", (gchar*)program, (gchar*)prompt, NULL};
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
    gchar* line = g_strdup_printf("%s %s%s", master ? "master" : sftp ? "sftp" : "command", host,
                                  control != NULL && !master ? " (mux)" : "");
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
        gchar* yes = ask("confirm", "The authenticity of host can't be established.\nAre you sure you want to continue connecting (yes/no)? ");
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
    /* As ssh -N: up until stopped (SIGTERM), or until the side is gone */
    pid_t parent = getppid();
    while (getppid() == parent) g_usleep(50000);
    if (control != NULL) g_unlink(control);
    return 0;
}

int main(int argc, char** argv) {
    if (ssh_askpass_is_helper(argc, argv)) return ssh_askpass_helper_main(argc, argv);
    if (ssh_host(argc, argv) != NULL) return fake_ssh(argc, argv);
    argv0 = argv[0];
    /* Each side its own HOME and runtime folder (both sides run at once) */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_RUNTIME_DIR"};
    for (guint i = 0; side != NULL && i < G_N_ELEMENTS(VARS); i++) {
        const gchar* dir = g_getenv(VARS[i]) != NULL ? g_getenv(VARS[i]) : g_getenv("HOME");
        gchar* own = g_strdup_printf("%s/%s-side%s", dir, VARS[i], side);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE);
    /* ssh is this program */
    gchar* self = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(self);
    g_free(self);
    return gtk_side_main(argc, argv, "remote_session", run);
}

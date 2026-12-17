/* Differential test of machine_containers (tools/rust_difftest.sh
 * src/explorer/machine_containers.c), on the frame of gtk_side.h.
 * explorer_row, explorer_tree, tree_nav, containers, remote_store, vfs and
 * ssh_session are Rust on both sides.
 *
 * docker and podman are fake scripts in a folder of the side, alone in
 * PATH with sh: what they print and their exit status come from files the
 * harness writes (a listing in the CONTAINERS_FORMAT of containers.h, an
 * error, a message for an action), their calls are logged. A remote
 * machine is connected (mounted with vfs_mount() at /virtual/r; this
 * program is the ssh it runs: the command runs here with the remote
 * folder of fake engines in PATH), another is known but not connected, a
 * third gone (an id no machine has). Each round: the engines' answers
 * drawn (installed or not, listing, empty, an error status, garbage) for
 * here and the remote machine; rows as remote.c makes them (the local
 * machine, the remote machines, a remote folder holding one; expanded or
 * not). Random steps: machine_containers_append() on a machine row (the
 * local one, a remote one connected or not, NULL), restore_expanded, a row
 * toggled (a machine: the listing starts; a Docker / Podman row),
 * set_expanded, forget (one machine, every machine, an id unknown), a row
 * selected (or none) and the queries (owns_selected, selected with its
 * engine and machine name, selected_machine_row), the keys (activate,
 * toggle, terminal, start / stop / restart), the answers waited for (by
 * condition: the jobs done) and the engines' answers changed now and then.
 * Compared after each step: the rows (type, name, path, glyph, badge,
 * expanded), the returns, the engines' log, terminal_open_command() calls
 * (C, replaced with -Wl,--wrap), the events, the notice; the side's
 * folder masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h), with
 * EXTRA_LDFLAGS="-Wl,--wrap=terminal_open_command" */
#include "explorer/machine_containers.h"
#include "core/app_events.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/local_machine.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <unistd.h>

void c_machine_containers_append(ExplorerRow* machine_row, AppData* app, RemoteMachine* rm, gboolean expanded);
void c_machine_containers_restore_expanded(AppData* app, ExplorerRow* root);
gboolean c_machine_containers_row_toggled(AppData* app, ExplorerRow* row, gboolean expanded);
void c_machine_containers_set_expanded(gboolean expanded);
void c_machine_containers_forget(const gchar* id);
gboolean c_machine_containers_owns_selected(AppData* app);
const Container* c_machine_containers_selected(AppData* app, const gchar** engine, gchar** machine);
ExplorerRow* c_machine_containers_selected_machine_row(AppData* app);
void c_machine_containers_activate_selected(AppData* app);
void c_machine_containers_toggle_selected(AppData* app);
void c_machine_containers_terminal_selected(AppData* app);
void c_machine_containers_action_selected(AppData* app, ContainerAction action);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define HOST "containers-diff-host"
#define REMOTE "/virtual/r"

static gchar* fake_dir;
static GString* calls;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(text, fake_dir, -1);
    gchar* m = g_strjoinv("<dir>", parts);
    g_strfreev(parts);
    return m;
}

void __wrap_terminal_open_command(AppData* app, const gchar* const* argv, const gchar* cwd);
void __wrap_terminal_open_command(AppData* app, const gchar* const* argv, const gchar* cwd) {
    gchar* joined = argv != NULL ? g_strjoinv(" ", (gchar**)argv) : g_strdup("(null)");
    gchar* m = masked(joined);
    g_string_append_printf(calls, "[terminal %d %s %s]", app != NULL, m, cwd ? cwd : "(null)");
    g_free(m);
    g_free(joined);
}

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(calls, "[chrome]");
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

static const gchar* const ENGINES[] = {"docker", "podman"};
static const gchar* const LISTINGS[] = {
    "a1b2c3|web|nginx:latest|running|Up 3 hours|2026-01-01 10:00:00 +0000 UTC|0.0.0.0:8080->80/tcp\n"
    "d4e5f6|db|postgres:16|exited|Exited (0) 2 days ago|2026-01-02|\n",
    "",
    "x9|été <b>&|img|paused|Paused|now|\n",
    "zz|only|alpine|running|Up|t|\n0123|two|busybox|created|Created|t|\n4567|three|busybox|exited|Exited|t|\n",
    "garbage line without bars\n",
};
static const gchar* const ERRORS[] = {"Cannot connect to the Docker daemon at unix:///var/run/docker.sock.\n",
                                      "\n  \npermission denied\n", ""};

static void write_file(const gchar* host, const gchar* name, const gchar* text) {
    gchar* p = g_strdup_printf("%s/%s/%s", fake_dir, host, name);
    if (text == NULL) g_unlink(p);
    else g_file_set_contents(p, text, -1, NULL);
    g_free(p);
}

/* What the engines of host answer, and whether they are installed */
static void draw_engines(const gchar* host) {
    for (guint e = 0; e < G_N_ELEMENTS(ENGINES); e++) {
        gchar* bin = g_strdup_printf("%s/bin-%s/%s", fake_dir, host, ENGINES[e]);
        if (gtk_side_pick(4) == 0) {
            g_unlink(bin);
        } else {
            g_file_set_contents(bin, SCRIPT, -1, NULL);
            g_chmod(bin, 0755);
        }
        g_free(bin);
        gchar* ps = g_strdup_printf("%s.ps", ENGINES[e]);
        gchar* st = g_strdup_printf("%s.ps.status", ENGINES[e]);
        gchar* act = g_strdup_printf("%s.act", ENGINES[e]);
        gchar* ast = g_strdup_printf("%s.act.status", ENGINES[e]);
        if (gtk_side_pick(5) == 0) {
            write_file(host, ps, GTK_SIDE_SOME(ERRORS));
            write_file(host, st, gtk_side_pick(2) ? "1" : "125");
        } else {
            write_file(host, ps, GTK_SIDE_SOME(LISTINGS));
            write_file(host, st, NULL);
        }
        if (gtk_side_pick(3) == 0) {
            write_file(host, act, "Error response from daemon: No such container\n");
            write_file(host, ast, "1");
        } else {
            write_file(host, act, "a1b2c3\n");
            write_file(host, ast, NULL);
        }
        g_free(ps);
        g_free(st);
        g_free(act);
        g_free(ast);
    }
}

static int compare_lines(const void* a, const void* b) {
    return strcmp(*(gchar* const*)a, *(gchar* const*)b);
}

static gchar* read_log(const gchar* host) {
    gchar* p = g_strdup_printf("%s/%s/log", fake_dir, host);
    gchar* text = NULL;
    if (!g_file_get_contents(p, &text, NULL, NULL)) text = g_strdup("");
    g_unlink(p);
    g_free(p);
    /* Docker and Podman answer from two threads: their lines sorted */
    gchar** lines = g_strsplit(text, "\n", -1);
    g_free(text);
    qsort(lines, g_strv_length(lines), sizeof(gchar*), compare_lines);
    text = g_strjoinv("|", lines);
    g_strfreev(lines);
    return text;
}

/* After an action, the containers are listed again from the answer's
 * callback: that listing waited for (a loaded machine can be slower than
 * the settle) until each log with an action has a listing after it */
static gboolean relisted(const gchar* host) {
    gchar* p = g_strdup_printf("%s/%s/log", fake_dir, host);
    gchar* text = NULL;
    gboolean ok = TRUE;
    if (g_file_get_contents(p, &text, NULL, NULL)) {
        gchar** lines = g_strsplit(text, "\n", -1);
        gint last_act = -1, last_ps = -1;
        for (gint i = 0; lines[i] != NULL; i++) {
            if (lines[i][0] == '\0') continue;
            if (strstr(lines[i], " ps ") != NULL) last_ps = i;
            else last_act = i;
        }
        ok = last_act < 0 || last_ps > last_act;
        g_strfreev(lines);
        g_free(text);
    }
    g_free(p);
    return ok;
}

static void wait_relisted(void) {
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while ((!relisted("local") || !relisted("remote")) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
}

static void dump_rows(GString* r, ExplorerTree* tree, ExplorerRow* row, gint depth) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        g_string_append_printf(r, "\n%*s%s '%s' '%s' glyph %s badge %s expanded %d", depth * 2, "", c->type, c->name,
                               c->path, c->glyph, c->badge, explorer_tree_contains(tree, c) && explorer_tree_is_expanded(tree, c));
        dump_rows(r, tree, c, depth + 1);
    }
}

static void all_rows(ExplorerRow* row, GPtrArray* out) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        g_ptr_array_add(out, c);
        all_rows(c, out);
    }
}

static ExplorerRow* some_row(ExplorerRow* root, const gchar* type) {
    GPtrArray* rows = g_ptr_array_new();
    all_rows(root, rows);
    if (type != NULL) {
        /* "remote/container": a container of a remote machine */
        gboolean remote = g_str_has_prefix(type, "remote/");
        const gchar* t = remote ? type + 7 : type;
        for (guint i = rows->len; i > 0; i--) {
            ExplorerRow* c = rows->pdata[i - 1];
            gboolean ok = explorer_row_is(c, t);
            if (ok && remote) {
                ExplorerRow* group = explorer_row_get_parent(c);
                ok = group != NULL && explorer_row_is(explorer_row_get_parent(group), "remote");
            }
            if (!ok) g_ptr_array_remove_index(rows, i - 1);
        }
    }
    ExplorerRow* row = rows->len > 0 && gtk_side_pick(10) != 0 ? rows->pdata[gtk_side_pick((gint)rows->len)] : NULL;
    g_ptr_array_unref(rows);
    return row;
}

typedef struct {
    AppData* app;
    ExplorerTree* tree;
    ExplorerRow* root;
    GtkWidget* win;
} World;

/* Machine rows as remote.c makes them, the containers' rows appended */
static void make_rows(World* w) {
    explorer_row_remove_children(w->root);
    gint n = 1 + gtk_side_pick(3);
    for (gint i = 0; i < n; i++) {
        ExplorerRow* row = NULL;
        RemoteMachine* rm = NULL;
        switch (gtk_side_pick(5)) {
        case 0:
        case 1: row = explorer_row_append_container(w->root, LOCAL_MACHINE_ROW, "host", "host", ""); break;
        case 2: {
            ExplorerRow* folder = explorer_row_append_container(w->root, "remote_folder", "F", "F", "rfold_1");
            row = explorer_row_append_container(folder, "remote", "r", "r", "rem_r");
            rm = remote_find_by_id(w->app, "rem_r");
            if (gtk_side_pick(2)) explorer_tree_set_expanded(w->tree, folder, TRUE);
            break;
        }
        case 3:
            row = explorer_row_append_container(w->root, "remote", "off", "off", gtk_side_pick(2) ? "rem_off" : "rem_gone");
            rm = remote_find_by_id(w->app, row->path);
            break;
        default:
            row = explorer_row_append_container(w->root, "remote", "r", "r", "rem_r");
            rm = remote_find_by_id(w->app, "rem_r");
            break;
        }
        gboolean expanded = gtk_side_pick(3) != 0;
        /* listed at the append mostly, else when the row is toggled */
        if (gtk_side_pick(10) != 0) CALL(machine_containers_append)(row, w->app, rm, expanded && gtk_side_pick(3) != 0);
        if (expanded) explorer_tree_set_expanded(w->tree, row, TRUE);
    }
}

/* What the harness compares: the rows and the calls (the jobs answer from
 * other threads) */
static gchar* world_state(gpointer data) {
    World* w = data;
    GString* r = g_string_new(calls->str);
    /* the commands run so far: a listing again after an action comes late */
    for (gint h = 0; h < 2; h++) {
        gchar* p = g_strdup_printf("%s/%s/log", fake_dir, h ? "remote" : "local");
        gchar* text = NULL;
        if (g_file_get_contents(p, &text, NULL, NULL)) g_string_append(r, text);
        g_free(text);
        g_free(p);
    }
    dump_rows(r, w->tree, w->root, 0);
    return g_string_free(r, FALSE);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    World w = {0};
    w.app = g_new0(AppData, 1);
    app_events_subscribe(w.app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(w.app, APP_EVENT_FILES_CHANGED, on_files);
    RemoteMachine* rm = g_new0(RemoteMachine, 1);
    rm->id = g_strdup("rem_r");
    rm->name = g_strdup("Server");
    rm->host = g_strdup(HOST);
    rm->remote_path = g_strdup("/");
    rm->mount_point = g_strdup(REMOTE);
    rm->is_connected = TRUE;
    remote_machine_add(w.app, rm);
    RemoteMachine* off = g_new0(RemoteMachine, 1);
    off->id = g_strdup("rem_off");
    off->host = g_strdup("off-host");
    off->mount_point = g_strdup("/virtual/off");
    remote_machine_add(w.app, off);
    w.tree = explorer_tree_new();
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 500, 700);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(w.tree));
    gtk_window_set_child(GTK_WINDOW(w.win), scroll);
    gtk_window_present(GTK_WINDOW(w.win));
    w.app->tree = w.tree;
    w.root = explorer_tree_get_root(w.tree);
    gtk_side_set_state(world_state, &w);
    for (guint round = 0; round < rounds; round++) {
        draw_engines("local");
        draw_engines("remote");
        w.app->sidebar_view = gtk_side_pick(4) != 0 ? SIDEBAR_VIEW_REMOTE : SIDEBAR_VIEW_FILES;
        off->name = NULL;
        rm->is_connected = gtk_side_pick(8) != 0;
        make_rows(&w);
        gtk_side_settle(w.win);
        gint steps = 6 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            GString* r = g_string_new(NULL);
            gint what = gtk_side_pick(30);
            if (what >= 18) { /* forget, disconnect, the selection, keys and actions more often */
                static const gint MORE[] = {6, 6, 7, 7, 10, 10, 11, 13, 13, 15, 16, 16};
                what = MORE[what - 18];
            }
            g_string_append_printf(r, "round %u step %d:", round, what);
            if (gtk_side_pick(6) == 0) {
                draw_engines(gtk_side_pick(2) ? "local" : "remote");
                g_string_append(r, " (engines drawn again)");
            }
            if (what >= 10) {
                static const gchar* const TYPES[] = {NULL, "container", "container", "remote/container",
                                                     "remote/container", "containers", "container_hint"};
                ExplorerRow* sel = some_row(w.root, GTK_SIDE_SOME(TYPES));
                if (sel == NULL && gtk_side_pick(3) != 0) sel = some_row(w.root, "container"); /* none of the type */
                if (sel != NULL && gtk_side_pick(4) != 0) { /* shown */
                    for (gint k = 0; k < 3; k++) {
                        for (ExplorerRow* p = sel->parent; p != NULL && p != w.root; p = p->parent) {
                            explorer_tree_set_expanded(w.tree, p, TRUE);
                        }
                    }
                }
                if (sel != NULL && explorer_tree_contains(w.tree, sel)) explorer_tree_select(w.tree, sel);
                else explorer_tree_unselect_all(w.tree);
                ExplorerRow* s = explorer_tree_get_selected(w.tree);
                g_string_append_printf(r, " selected %s %s", s != NULL ? s->type : "-", s != NULL ? s->path : "-");
            }
            AppData* a = gtk_side_pick(25) == 0 ? NULL : w.app;
            switch (what) {
            case 0:
            case 1: make_rows(&w); break;
            case 2: CALL(machine_containers_restore_expanded)(a, gtk_side_pick(10) == 0 ? NULL : w.root); break;
            case 3:
            case 4: {
                static const gchar* const TYPES[] = {NULL, "containers", "remote", LOCAL_MACHINE_ROW};
                ExplorerRow* row = some_row(w.root, GTK_SIDE_SOME(TYPES));
                gboolean e = gtk_side_pick(3) != 0;
                if (row != NULL && explorer_tree_contains(w.tree, row)) explorer_tree_set_expanded(w.tree, row, e);
                g_string_append_printf(r, " toggled %s %s %d -> %d", row != NULL ? row->type : "-",
                                       row != NULL ? row->path : "-", e,
                                       CALL(machine_containers_row_toggled)(w.app, row, e));
                break;
            }
            case 5:
                CALL(machine_containers_set_expanded)(gtk_side_pick(2));
                if (gtk_side_pick(2)) { /* the view made again */
                    make_rows(&w);
                    CALL(machine_containers_restore_expanded)(w.app, w.root);
                }
                break;
            case 6: {
                static const gchar* const IDS[] = {"", "rem_r", "rem_off", "rem", NULL};
                const gchar* id = IDS[gtk_side_pick(5)];
                g_string_append_printf(r, " forget %s", id ? id : "(null)");
                CALL(machine_containers_forget)(id);
                if (gtk_side_pick(2)) { /* listed again at once */
                    ExplorerRow* row = some_row(w.root, gtk_side_pick(2) ? "remote" : LOCAL_MACHINE_ROW);
                    if (row != NULL) CALL(machine_containers_row_toggled)(w.app, row, TRUE);
                    g_string_append_printf(r, " listing %s", row != NULL ? row->path : "-");
                }
                break;
            }
            case 7:
                if (rm->is_connected && gtk_side_pick(2)) {
                    /* disconnected while its containers are listed */
                    ExplorerRow* row = some_row(w.root, "remote");
                    CALL(machine_containers_forget)("rem_r");
                    if (row != NULL) CALL(machine_containers_row_toggled)(w.app, row, TRUE);
                    g_string_append_printf(r, " listing %s", row != NULL ? row->path : "-");
                }
                rm->is_connected = !rm->is_connected;
                g_string_append_printf(r, " connected %d", rm->is_connected);
                break;
            case 8:
            case 9: {
                /* The view made again as remote.c does on FILES_CHANGED */
                make_rows(&w);
                CALL(machine_containers_restore_expanded)(w.app, w.root);
                if (gtk_side_pick(3) == 0) { /* the folders and machines opened after */
                    gboolean folders = gtk_side_pick(2), machines = gtk_side_pick(2);
                    for (guint k = 0; k < explorer_row_n_children(w.root); k++) {
                        ExplorerRow* f = explorer_row_child(w.root, k);
                        if (folders && explorer_row_is(f, "remote_folder")) explorer_tree_set_expanded(w.tree, f, TRUE);
                        if (machines && !explorer_row_is(f, "remote_folder")) explorer_tree_set_expanded(w.tree, f, TRUE);
                    }
                }
                break;
            }
            case 10: {
                const gchar* engine = "unset";
                gchar* machine = (gchar*)"unset";
                gboolean with = gtk_side_pick(3) != 0;
                const Container* c = CALL(machine_containers_selected)(a, with ? &engine : NULL, with ? &machine : NULL);
                ExplorerRow* mrow = CALL(machine_containers_selected_machine_row)(a);
                g_string_append_printf(r, " owns %d selected %s engine %s machine %s machine_row %s %s",
                                       CALL(machine_containers_owns_selected)(a), c != NULL ? c->id : "(null)", engine,
                                       machine != NULL ? machine : "(null)", mrow != NULL ? mrow->type : "-",
                                       mrow != NULL ? mrow->path : "-");
                if (with && machine != NULL && g_strcmp0(machine, "unset") != 0) g_free(machine);
                break;
            }
            case 11:
            case 12: CALL(machine_containers_activate_selected)(a); break;
            case 13:
            case 14: CALL(machine_containers_toggle_selected)(a); break;
            case 15: CALL(machine_containers_terminal_selected)(a); break;
            default: {
                ContainerAction action = (ContainerAction)gtk_side_pick(3);
                if (gtk_side_pick(3) == 0) {
                    rm->is_connected = !rm->is_connected; /* its rows still shown */
                    g_string_append_printf(r, " connected %d", rm->is_connected);
                }
                g_string_append_printf(r, " action %d", action);
                CALL(machine_containers_action_selected)(a, action);
                break;
            }
            }
            gtk_side_settle_for(w.win, 1500); /* the jobs answer */
            wait_relisted();
            gtk_side_settle_for(w.win, 1500);
            gchar* local_log = read_log("local");
            gchar* remote_log = read_log("remote");
            const gchar* notice = app_notice_get(w.app, NULL, NULL);
            gchar* mc = masked(calls->str);
            g_string_append_printf(r, "\ncalls %s\nnotice %s\nlocal log %s\nremote log %s", mc,
                                   notice ? notice : "(null)", local_log, remote_log);
            g_free(mc);
            g_free(local_log);
            g_free(remote_log);
            g_string_truncate(calls, 0);
            dump_rows(r, w.tree, w.root, 0);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
    }
    gtk_side_set_state(NULL, NULL);
    gtk_window_destroy(GTK_WINDOW(w.win));
    gtk_side_wait(NULL, 0);
}

/* Called as ssh: the host is in its arguments */
static gboolean is_ssh_call(int argc, char** argv) {
    for (int i = 1; i < argc - 1; i++) {
        if (strstr(argv[i], HOST) != NULL) return TRUE;
    }
    return FALSE;
}

static gchar* self;

static void start(guint rounds) {
    ssh_session_set_program(self);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE); /* the ssh program */
    g_setenv("GTK_SIDE_STABLE", "5", FALSE); /* a job starts after another answers */
    const SshTarget target = {.host = HOST};
    gchar* sock = ssh_session_control_path(&target);
    g_file_set_contents(sock, "", 0, NULL); /* the master is "up" */
    g_free(sock);
    vfs_mount(REMOTE, &target, "/");
    fake_dir = g_build_filename(g_get_home_dir(), "fake", NULL);
    static const gchar* const SUBS[] = {"local", "remote", "bin-local", "bin-remote", "tools"};
    for (guint i = 0; i < G_N_ELEMENTS(SUBS); i++) {
        gchar* p = g_build_filename(fake_dir, SUBS[i], NULL);
        g_mkdir_with_parents(p, 0700);
        g_free(p);
    }
    gchar* sh = g_build_filename(fake_dir, "tools", "sh", NULL);
    if (symlink("/bin/sh", sh) != 0) g_printerr("no sh link\n");
    g_free(sh);
    g_setenv("FAKE_DIR", fake_dir, TRUE);
    gchar* path = g_strdup_printf("%s/bin-local:%s/tools", fake_dir, fake_dir);
    g_setenv("PATH", path, TRUE);
    g_free(path);
    run(rounds);
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        /* The remote machine: its own engines */
        const gchar* dir = g_getenv("FAKE_DIR");
        gchar* path = g_strdup_printf("%s/bin-remote:%s/tools", dir, dir);
        g_setenv("PATH", path, TRUE);
        g_setenv("FAKE_HOST", "remote", TRUE);
        execl("/bin/sh", "sh", "-c", argv[argc - 1], (char*)NULL);
        return 127;
    }
    self = g_canonicalize_filename(argv[0], NULL);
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
    return gtk_side_main(argc, argv, "machine_containers", start);
}

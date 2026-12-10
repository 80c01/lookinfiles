/* Differential test of machine_disks (tools/rust_difftest.sh
 * src/explorer/machine_disks.c), on the frame of gtk_side.h. explorer_row,
 * explorer_tree, tree_nav, remote_disks, remote_store, vfs and ssh_session
 * are Rust on both sides; libssh is off (LOOKINFILES_SSH_LIBSSH=0).
 *
 * Two machines are mounted with vfs_mount() (at /virtual/a and /virtual/b)
 * on fake hosts: this program is the ssh vfs_exec() runs, and it answers
 * REMOTE_DISKS_COMMAND with what the harness wrote for the host (findmnt
 * pairs, df lines, nothing, garbage), after a delay or not; its calls are
 * logged. A third machine is connected but its folder not mounted (the
 * command fails), a fourth is not connected, a fifth has no mount point.
 * Rows as remote.c makes them (machine rows at the top or in a remote
 * folder, expanded or not) with machine_disks_append() below each (NULL
 * row or machine at times). Random steps: the rows made again (then
 * restore_expanded), a row toggled (a machine, a Disks row, another),
 * set_expanded, forget (an id, NULL), the answers changed, a machine
 * connected or disconnected, a row selected (or none) and the queries
 * (owns_selected, selected_machine, find, is_expanded, any_expanded), the
 * keys (activate, terminal) with the workspaces drawn, and the listings
 * waited for. reload_directory(), terminal_open() and
 * remote_session_files_open() (C) are replaced (-Wl,--wrap) and their
 * calls recorded. Compared after each step: the rows (type, name, path,
 * glyph, badge, expanded), the returns, the calls and events, the notice,
 * the application's fields, the fake ssh's log; the side's folders
 * masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h), with EXTRA_LDFLAGS="-Wl,--wrap=reload_directory
 * -Wl,--wrap=terminal_open -Wl,--wrap=remote_session_files_open" */
#include "explorer/machine_disks.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <unistd.h>

void c_machine_disks_append(ExplorerRow* machine_row, AppData* app, RemoteMachine* rm);
void c_machine_disks_restore_expanded(AppData* app, ExplorerRow* root);
gboolean c_machine_disks_row_toggled(AppData* app, ExplorerRow* row, gboolean expanded);
gboolean c_machine_disks_any_expanded(void);
void c_machine_disks_set_expanded(AppData* app, gboolean expanded);
gboolean c_machine_disks_is_expanded(const gchar* id);
void c_machine_disks_forget(const gchar* id);
gboolean c_machine_disks_owns_selected(AppData* app);
const gchar* c_machine_disks_selected_machine(AppData* app);
const RemoteDisk* c_machine_disks_find(const gchar* id, const gchar* target);
gboolean c_machine_disks_activate_selected(AppData* app);
void c_machine_disks_terminal_selected(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define PREFIX "mdisks-"

static gchar* fake_dir;
static gchar* runtime;
static GString* calls;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar* a = g_strdup(text);
    const gchar* const what[][2] = {{runtime, "<runtime>"}, {fake_dir, "<dir>"}};
    for (guint i = 0; i < G_N_ELEMENTS(what); i++) {
        if (what[i][0] == NULL) continue;
        gchar** parts = g_strsplit(a, what[i][0], -1);
        g_free(a);
        a = g_strjoinv(what[i][1], parts);
        g_strfreev(parts);
    }
    return a;
}

void __wrap_reload_directory(AppData* app, const gchar* dir);
void __wrap_reload_directory(AppData* app, const gchar* dir) {
    gchar* m = masked(dir);
    g_string_append_printf(calls, "[reload %s]", m);
    g_free(m);
    g_free(app->base_dir);
    app->base_dir = g_strdup(dir);
}

void __wrap_terminal_open(AppData* app, gboolean new_row, const gchar* cwd);
void __wrap_terminal_open(AppData* app, gboolean new_row, const gchar* cwd) {
    gchar* m = masked(cwd);
    g_string_append_printf(calls, "[terminal %d %d %s]", app != NULL, new_row, m);
    g_free(m);
}

void __wrap_remote_session_files_open(RemoteMachine* rm);
void __wrap_remote_session_files_open(RemoteMachine* rm) {
    g_string_append_printf(calls, "[files_open %s]", rm != NULL ? rm->id : "(null)");
}

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(calls, "[chrome]");
}

static void on_files(AppData* app) {
    (void)app;
    g_string_append(calls, "[files]");
}

static const gchar* const ANSWERS[] = {
    "TARGET=\"/\" SOURCE=\"/dev/sda2\" FSTYPE=\"ext4\" SIZE=\"500000000000\" AVAIL=\"120000000000\"\n"
    "TARGET=\"/home/u/data\" SOURCE=\"/dev/sdb1\" FSTYPE=\"xfs\" SIZE=\"2000000\" AVAIL=\"1000\"\n"
    "TARGET=\"/mnt/nas\" SOURCE=\"nas:/export\" FSTYPE=\"nfs4\" SIZE=\"\" AVAIL=\"\"\n"
    "TARGET=\"/proc\" SOURCE=\"proc\" FSTYPE=\"proc\" SIZE=\"\" AVAIL=\"\"\n",
    "Filesystem     1024-blocks      Used Available Capacity  Mounted on\n"
    "/dev/disk1s1    488245288 150000000 300000000    34%    /\n"
    "/dev/disk2s1      1000000    500000    500000    50%    /Volumes/USB <b>\n",
    "",
    "garbage\nmore garbage\n",
    "TARGET=\"/media/u/CD été\" SOURCE=\"/dev/sr0\" FSTYPE=\"iso9660\" SIZE=\"700000000\" AVAIL=\"0\"\n"
    "TARGET=\"/home/u\" SOURCE=\"/dev/sda3\" FSTYPE=\"ext4\" SIZE=\"0\" AVAIL=\"0\"\n",
};

static void draw_answer(const gchar* host) {
    gchar* out = g_strdup_printf("%s/%s.out", fake_dir, host);
    gchar* status = g_strdup_printf("%s/%s.status", fake_dir, host);
    gchar* slow = g_strdup_printf("%s/%s.slow", fake_dir, host);
    g_file_set_contents(out, GTK_SIDE_SOME(ANSWERS), -1, NULL);
    g_file_set_contents(status, gtk_side_pick(5) == 0 ? "1" : "0", -1, NULL);
    if (gtk_side_pick(4) == 0) g_file_set_contents(slow, "", 0, NULL);
    else g_unlink(slow);
    g_free(out);
    g_free(status);
    g_free(slow);
}

static int compare_parts(const void* a, const void* b) {
    return strcmp(*(gchar* const*)a, *(gchar* const*)b);
}

static gchar* take_log(void) {
    gchar* p = g_build_filename(fake_dir, "ssh.log", NULL);
    gchar* text = NULL;
    if (!g_file_get_contents(p, &text, NULL, NULL)) text = g_strdup("");
    g_unlink(p);
    g_free(p);
    /* Machines listed at once answer from their threads: sorted */
    gchar** parts = g_strsplit(text, "]", -1);
    g_free(text);
    qsort(parts, g_strv_length(parts), sizeof(gchar*), compare_parts);
    text = g_strjoinv("]", parts);
    g_strfreev(parts);
    return text;
}

static goffset file_size(const gchar* name) {
    gchar* p = g_build_filename(fake_dir, name, NULL);
    GStatBuf st;
    goffset n = g_stat(p, &st) == 0 ? st.st_size : 0;
    g_free(p);
    return n;
}

/* Wait until the ssh runs started have answered (at most 3 s), then for
 * their answers to be handled */
static void wait_jobs(GtkWidget* win) {
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while (file_size("ssh.done") < file_size("ssh.started") && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    gtk_side_wait(win, 40);
}

static void dump_rows(GString* r, AppData* app, ExplorerRow* row, gint depth) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        g_string_append_printf(r, "\n%*s%s '%s' '%s' '%s' glyph %s badge %s expanded %d", depth * 2, "", c->type,
                               c->name, c->label, c->path, c->glyph, c->badge,
                               explorer_tree_contains(app->tree, c) && explorer_tree_is_expanded(app->tree, c));
        dump_rows(r, app, c, depth + 1);
    }
}

static void all_rows(ExplorerRow* row, GPtrArray* out) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        g_ptr_array_add(out, c);
        all_rows(c, out);
    }
}

/* A row of type (any when NULL), NULL at times */
static ExplorerRow* some_row(ExplorerRow* root, const gchar* type) {
    GPtrArray* rows = g_ptr_array_new();
    all_rows(root, rows);
    for (guint i = rows->len; type != NULL && i > 0; i--) {
        if (!explorer_row_is(rows->pdata[i - 1], type)) g_ptr_array_remove_index(rows, i - 1);
    }
    ExplorerRow* row = rows->len > 0 && gtk_side_pick(10) != 0 ? rows->pdata[gtk_side_pick((gint)rows->len)] : NULL;
    g_ptr_array_unref(rows);
    return row;
}

static const gchar* const IDS[] = {"rem_a", "rem_b", "rem_nomount", "rem_off", "rem_nomp"};

typedef struct {
    AppData* app;
    ExplorerTree* tree;
    ExplorerRow* root;
    GtkWidget* win;
} World;

/* Machine rows as remote.c makes them, the disks appended */
static void make_rows(World* w, GString* r) {
    explorer_row_remove_children(w->root);
    ExplorerRow* folder = NULL;
    for (guint i = 0; i < G_N_ELEMENTS(IDS); i++) {
        if (gtk_side_pick(5) == 0) continue;
        ExplorerRow* parent = w->root;
        if (gtk_side_pick(4) == 0) {
            if (folder == NULL) folder = explorer_row_append_container(w->root, "remote_folder", "F", "F", "rfold_1");
            parent = folder;
        }
        ExplorerRow* row = explorer_row_append_container(parent, "remote", IDS[i], IDS[i], IDS[i]);
        RemoteMachine* rm = remote_find_by_id(w->app, IDS[i]);
        if (gtk_side_pick(15) == 0) rm = NULL;
        CALL(machine_disks_append)(gtk_side_pick(20) == 0 ? NULL : row, w->app, rm);
    }
    if (folder != NULL && gtk_side_pick(3) != 0) explorer_tree_set_expanded(w->tree, folder, TRUE);
    if (gtk_side_pick(5) != 0) {
        CALL(machine_disks_restore_expanded)(gtk_side_pick(15) == 0 ? NULL : w->app, w->root);
        g_string_append(r, " (restored)");
    }
}

static gboolean jobs_done(gpointer data) {
    (void)data;
    return FALSE; /* the listings answer by themselves: wait the time given */
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    runtime = app_runtime_dir();
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    World w = {0};
    w.app = g_new0(AppData, 1);
    app_events_subscribe(w.app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(w.app, APP_EVENT_FILES_CHANGED, on_files);
    static const gchar* const MOUNTS[] = {"/virtual/a", "/virtual/b", "/virtual/n", "/virtual/off", NULL};
    for (guint i = 0; i < G_N_ELEMENTS(IDS); i++) {
        RemoteMachine* rm = g_new0(RemoteMachine, 1);
        rm->id = g_strdup(IDS[i]);
        rm->name = g_strdup_printf("Machine %u", i);
        rm->host = g_strdup_printf(PREFIX "%u", i);
        rm->remote_path = g_strdup("/home/u");
        rm->mount_point = g_strdup(MOUNTS[i]);
        rm->is_connected = i != 3;
        remote_machine_add(w.app, rm);
        if (i < 2) {
            SshTarget t = remote_machine_target(rm);
            gchar* sock = ssh_session_control_path(&t);
            g_file_set_contents(sock, "", 0, NULL); /* the master is "up" */
            g_free(sock);
            vfs_mount(rm->mount_point, &t, rm->remote_path);
        }
    }
    w.tree = explorer_tree_new();
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 500, 700);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(w.tree));
    gtk_window_set_child(GTK_WINDOW(w.win), scroll);
    gtk_window_present(GTK_WINDOW(w.win));
    w.app->tree = w.tree;
    w.root = explorer_tree_get_root(w.tree);
    for (guint round = 0; round < rounds; round++) {
        for (guint i = 0; i < 2; i++) {
            gchar* host = g_strdup_printf(PREFIX "%u", i);
            draw_answer(host);
            g_free(host);
        }
        /* Connected again each round, the machine "off" mostly not */
        for (guint i = 0; i < G_N_ELEMENTS(IDS); i++) {
            remote_find_by_id(w.app, IDS[i])->is_connected = i == 3 ? gtk_side_pick(6) == 0 : gtk_side_pick(8) != 0;
        }
        if (gtk_side_pick(3) == 0) CALL(machine_disks_set_expanded)(w.app, gtk_side_pick(3) != 0);
        w.app->sidebar_view = gtk_side_pick(4) != 0 ? SIDEBAR_VIEW_REMOTE : SIDEBAR_VIEW_FILES;
        w.app->num_workspaces = 1 + gtk_side_pick(3);
        w.app->current_ws = gtk_side_pick(5) - 1;
        GString* r = g_string_new(NULL);
        g_string_append_printf(r, "round %u start", round);
        make_rows(&w, r);
        wait_jobs(w.win);
        dump_rows(r, w.app, w.root, 0);
        gtk_side_record("start", r->str);
        g_string_free(r, TRUE);
        gint steps = 5 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            r = g_string_new(NULL);
            gint what = gtk_side_pick(26);
            if (what >= 16) { /* find, the selection, toggles and Enter more often */
                static const gint MORE[] = {8, 8, 9, 2, 2, 3, 10, 10, 12, 4};
                what = MORE[what - 16];
            }
            g_string_append_printf(r, "round %u step %d:", round, what);
            if (what >= 9 && what <= 12) {
                static const gchar* const TYPES[] = {NULL, MACHINE_DISK_ROW, MACHINE_DISK_ROW, MACHINE_HINT_ROW,
                                                     MACHINE_DISKS_ROW};
                ExplorerRow* sel = some_row(w.root, GTK_SIDE_SOME(TYPES));
                if (sel != NULL && gtk_side_pick(3) != 0) {
                    for (gint k = 0; k < 2; k++) {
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
            case 1: make_rows(&w, r); break;
            case 2:
            case 3: {
                static const gchar* const TOGGLED[] = {NULL, "remote", "remote", "remote", MACHINE_DISKS_ROW,
                                                       MACHINE_DISKS_ROW};
                ExplorerRow* row = some_row(w.root, GTK_SIDE_SOME(TOGGLED));
                gboolean e = gtk_side_pick(3) != 0;
                if (row != NULL && explorer_row_is(row, "remote") && gtk_side_pick(2)) {
                    CALL(machine_disks_forget)(row->path); /* listed again when expanded */
                    g_string_append(r, " (forgotten)");
                }
                if (row != NULL && explorer_tree_contains(w.tree, row)) explorer_tree_set_expanded(w.tree, row, e);
                g_string_append_printf(r, " toggled %s %s %d", row != NULL ? row->type : "-", row != NULL ? row->path : "-", e);
                g_string_append_printf(r, " -> %d", CALL(machine_disks_row_toggled)(w.app, row, e));
                if (row != NULL && e && explorer_row_is(row, "remote") && gtk_side_pick(4) == 0) {
                    RemoteMachine* rm = remote_find_by_id(w.app, row->path);
                    if (rm != NULL) rm->is_connected = FALSE; /* before the answer */
                    g_string_append(r, " (disconnected)");
                }
                if (gtk_side_pick(3) == 0) make_rows(&w, r); /* the view redrawn */
                break;
            }
            case 4: {
                gboolean e = gtk_side_pick(2);
                g_string_append_printf(r, " set_expanded %d", e);
                CALL(machine_disks_set_expanded)(w.app, e);
                if (gtk_side_pick(2)) make_rows(&w, r);
                break;
            }
            case 5: {
                const gchar* id = gtk_side_pick(4) == 0 ? NULL : IDS[gtk_side_pick(G_N_ELEMENTS(IDS))];
                g_string_append_printf(r, " forget %s", id ? id : "(null)");
                CALL(machine_disks_forget)(id);
                if (gtk_side_pick(2)) make_rows(&w, r);
                break;
            }
            case 6: {
                guint k = gtk_side_pick(2);
                gchar* host = g_strdup_printf(PREFIX "%u", k);
                draw_answer(host);
                g_free(host);
                RemoteMachine* rm = remote_find_by_id(w.app, IDS[gtk_side_pick(G_N_ELEMENTS(IDS))]);
                if (gtk_side_pick(2)) {
                    rm->is_connected = !rm->is_connected;
                    g_string_append_printf(r, " %s connected %d", rm->id, rm->is_connected);
                }
                break;
            }
            case 7:
                /* The listings answer */
                gtk_side_wait(w.win, 400);
                make_rows(&w, r);
                break;
            case 8: {
                const gchar* id = gtk_side_pick(8) == 0 ? NULL
                                  : gtk_side_pick(2)    ? IDS[gtk_side_pick(2)]
                                                        : IDS[gtk_side_pick(G_N_ELEMENTS(IDS))];
                static const gchar* const TARGETS[] = {"/", "/home/u/data", "/mnt/nas", "/proc", "/Volumes/USB <b>",
                                                      "/media/u/CD été", "/home/u", "/home", "/mnt", "/media", NULL};
                const gchar* target = TARGETS[gtk_side_pick(G_N_ELEMENTS(TARGETS))];
                gchar* parent = NULL;
                ExplorerRow* disk = gtk_side_pick(2) ? some_row(w.root, MACHINE_DISK_ROW) : NULL;
                if (disk != NULL && disk->parent != NULL) { /* a folder above a disk listed */
                    id = disk->parent->path;
                    parent = g_path_get_dirname(disk->path);
                    target = parent;
                }
                const RemoteDisk* d = CALL(machine_disks_find)(id, target);
                g_string_append_printf(r, " find %s %s -> %s %s %s %s %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT " %d",
                                       id ? id : "(null)", target ? target : "(null)", d ? d->target : "(none)",
                                       d ? d->name : "", d ? d->source : "", d ? d->fstype : "", d ? d->size : 0,
                                       d ? d->avail : 0, d ? (gint)d->kind : -1);
                g_string_append_printf(r, " is_expanded %d any %d", CALL(machine_disks_is_expanded)(id),
                                       CALL(machine_disks_any_expanded)());
                g_free(parent);
                break;
            }
            case 9: {
                const gchar* m = CALL(machine_disks_selected_machine)(a);
                g_string_append_printf(r, " owns %d machine %s", CALL(machine_disks_owns_selected)(a), m ? m : "(null)");
                break;
            }
            case 10:
            case 11: {
                const gchar* m = CALL(machine_disks_selected_machine)(w.app);
                RemoteMachine* rm = m != NULL ? remote_find_by_id(w.app, m) : NULL;
                if (rm != NULL && gtk_side_pick(4) == 0) {
                    rm->is_connected = !rm->is_connected; /* its rows still shown */
                    g_string_append_printf(r, " %s connected %d", rm->id, rm->is_connected);
                }
                if (gtk_side_pick(3) == 0) {
                    w.app->current_ws = gtk_side_pick(w.app->num_workspaces + 1);
                    g_string_append_printf(r, " ws %d", w.app->current_ws);
                }
                for (gint k = 0; k < 4; k++) g_clear_pointer(&w.app->workspaces[k].remote_id, g_free); /* seen set */
                g_string_append_printf(r, " activate -> %d", CALL(machine_disks_activate_selected)(a));
                break;
            }
            case 12: CALL(machine_disks_terminal_selected)(a); break;
            default: gtk_side_wait(w.win, gtk_side_pick(2) ? 50 : 250); break;
            }
            wait_jobs(w.win);
            const gchar* notice = app_notice_get(w.app, NULL, NULL);
            gchar* mc = masked(calls->str);
            gchar* base = masked(w.app->base_dir);
            gchar* log = take_log();
            g_string_append_printf(r, "\ncalls %s\nnotice %s\nbase %s view %d remote %s ws %d/%d", mc,
                                   notice ? notice : "(null)", base, w.app->sidebar_view,
                                   w.app->current_remote_id ? w.app->current_remote_id : "(null)",
                                   w.app->current_ws, w.app->num_workspaces);
            for (gint k = 0; k < 4; k++) {
                g_string_append_printf(r, " %s", w.app->workspaces[k].remote_id ? w.app->workspaces[k].remote_id : "-");
            }
            g_string_append_printf(r, "\nssh %s", log);
            g_free(mc);
            g_free(base);
            g_free(log);
            g_string_truncate(calls, 0);
            if (gtk_side_pick(2) == 0 || what <= 7) dump_rows(r, w.app, w.root, 0);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
        /* The listings left are done before the next round */
        gtk_side_wait(w.win, 300);
        g_string_truncate(calls, 0);
        gchar* log = take_log();
        g_free(log);
    }
    (void)jobs_done;
    gtk_window_destroy(GTK_WINDOW(w.win));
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

/* One more ssh run started or done (a byte added to the file) */
static void count(const gchar* dir, const gchar* name) {
    gchar* p = g_build_filename(dir, name, NULL);
    FILE* f = fopen(p, "a");
    if (f != NULL) {
        fputc('x', f);
        fclose(f);
    }
    g_free(p);
}

static int fake_ssh(int argc, char** argv) {
    const gchar* host = ssh_host(argc, argv);
    const gchar* dir = g_getenv("FAKE_DIR");
    count(dir, "ssh.started");
    gchar* p = g_build_filename(dir, "ssh.log", NULL);
    FILE* f = fopen(p, "a");
    if (f != NULL) {
        fprintf(f, "[%s %s]", host, strstr(argv[argc - 1], "findmnt") != NULL ? "disks" : "other");
        fclose(f);
    }
    g_free(p);
    gchar* slow = g_strdup_printf("%s/%s.slow", dir, host);
    if (g_file_test(slow, G_FILE_TEST_EXISTS)) g_usleep(150000);
    g_free(slow);
    gchar* out = g_strdup_printf("%s/%s.out", dir, host);
    gchar* text = NULL;
    if (g_file_get_contents(out, &text, NULL, NULL)) fputs(text, stdout);
    g_free(text);
    g_free(out);
    gchar* status = g_strdup_printf("%s/%s.status", dir, host);
    gchar* s = NULL;
    gint code = g_file_get_contents(status, &s, NULL, NULL) ? atoi(s) : 0;
    g_free(s);
    g_free(status);
    fflush(stdout);
    count(dir, "ssh.done");
    return code;
}

int main(int argc, char** argv) {
    if (ssh_host(argc, argv) != NULL) return fake_ssh(argc, argv);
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
    fake_dir = g_build_filename(g_get_home_dir(), "fake", NULL);
    g_mkdir_with_parents(fake_dir, 0700);
    g_setenv("FAKE_DIR", fake_dir, TRUE);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE);
    gchar* self = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(self); /* ssh is this program */
    g_free(self);
    return gtk_side_main(argc, argv, "machine_disks", run);
}

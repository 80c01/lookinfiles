/* Differential test of vfs_watch (tools/rust_difftest.sh src/core/vfs_watch.c):
 * the old C (c_vfs_watch_*) and the Rust (vfs_watch_*), each with its own
 * table of readings, one after the other in each round with the same random
 * choices, each side on its own copy of the files. The "ssh" run is this
 * program again, serving SFTP on its standard input and output
 * (tests/sftp_test_server.h) over a temporary folder, its master socket a
 * plain file (as tests/test_vfs.c). Paths: remote files, a missing one,
 * and a path of a machine without a master connection (the session cannot
 * tell: no stamp). 1 to 25
 * operations: stamps (with NULL outputs too), forget (NULL too), files
 * written, grown, removed, made again, watches made (up to 3, a NULL
 * function too), polled (twice in a row: the second is skipped while the
 * first reads), freed (while reading too, a change of its file read), forget
 * followed by a stamp, then the main loop run until
 * the readings are done (and before a file changes, so that no reading
 * sees it half-way by the threads' timing). Files get 0 to 3 bytes and one of three dates
 * (utime()), so that both sides see the same stamps. The results, the
 * stamps and the change calls of each watch, in order, must be the same.
 *
 * usage: run <rounds> <seed> */
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "core/vfs_watch.h"

#include "../../tests/sftp_test_server.h"

#include <glib/gstdio.h>
#include <string.h>
#include <unistd.h>
#include <utime.h>

VfsWatch* c_vfs_watch_new(const gchar* path, VfsWatchFunc changed, gpointer data);
void c_vfs_watch_free(VfsWatch* watch);
void c_vfs_watch_poll(VfsWatch* watch);
gboolean c_vfs_watch_stamp(const gchar* path, gboolean* exists, gint64* size, gint64* mtime);
void c_vfs_watch_forget(const gchar* path);

typedef struct {
    VfsWatch* (*new_)(const gchar*, VfsWatchFunc, gpointer);
    void (*free_)(VfsWatch*);
    void (*poll)(VfsWatch*);
    gboolean (*stamp)(const gchar*, gboolean*, gint64*, gint64*);
    void (*forget)(const gchar*);
} Api;

static const Api apis[2] = {
    { c_vfs_watch_new, c_vfs_watch_free, c_vfs_watch_poll, c_vfs_watch_stamp, c_vfs_watch_forget },
    { vfs_watch_new, vfs_watch_free, vfs_watch_poll, vfs_watch_stamp, vfs_watch_forget },
};

static GRand* rnd;
static gchar* tmp;
static GString* events; /* the change calls of the side running */

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

/* Contents and a date of the random choices: the same on both sides */
static void write_file(const gchar* path, gsize len) {
    gchar* body = g_strnfill(len, 'x');
    g_file_set_contents(path, body, (gssize)len, NULL);
    g_free(body);
    struct utimbuf t = { .actime = 1700000000, .modtime = 1700000000 + pick(3) };
    utime(path, &t);
}

static void on_changed(gpointer data) {
    g_string_append_printf(events, " cb%d", GPOINTER_TO_INT(data));
}

/* Run the main loop until nothing happened for 40 ms */
static void settle(void) {
    gint64 quiet_since = g_get_monotonic_time();
    while (g_get_monotonic_time() - quiet_since < 40000) {
        if (g_main_context_iteration(NULL, FALSE)) quiet_since = g_get_monotonic_time();
        else g_usleep(1000);
    }
}

#define N_PATHS 6

/* The file's own path, and its path through the mount */
static gchar* side_path(int side, guint round, gint i) {
    if (i == 5) return g_strdup("/nonexistent/f");
    return g_strdup_printf("%s/%d/%u/f%d", tmp, side, round, i);
}

static gchar* virtual_path(int side, guint round, gint i) {
    if (i == 5) return g_strdup("/virtual/dead/f");
    return g_strdup_printf("/virtual/w/%d/%u/f%d", side, round, i);
}

static void run_side(int side, guint round, guint32 seed, GString* res) {
    const Api* a = &apis[side];
    rnd = g_rand_new_with_seed(seed);
    events = res;
    gchar* dir = g_strdup_printf("%s/%d/%u", tmp, side, round);
    g_mkdir_with_parents(dir, 0700);
    gchar* paths[N_PATHS];
    gchar* vpaths[N_PATHS];
    for (gint i = 0; i < N_PATHS; i++) {
        paths[i] = side_path(side, round, i);
        vpaths[i] = virtual_path(side, round, i);
    }
    for (gint i = 0; i < 4; i++)
        if (pick(3) > 0) write_file(paths[i], (gsize)pick(4));
    VfsWatch* watches[3] = { NULL, NULL, NULL };
    gint watched[3] = { 0, 0, 0 }; /* the path index of each watch */
    for (gint ops = pick(25) + 1; ops > 0; ops--) {
        gint op = pick(11);
        gint i = pick(N_PATHS);
        gint wi = pick(3);
        switch (op) {
        case 0:
        case 1: {
            gboolean exists = 7;
            gint64 size = 7, mtime = 7;
            gboolean ok = a->stamp(vpaths[i], pick(4) ? &exists : NULL, pick(4) ? &size : NULL, pick(4) ? &mtime : NULL);
            g_string_append_printf(res, " stamp%d=%d,%d,%" G_GINT64_FORMAT ",%" G_GINT64_FORMAT, i, ok, exists, size, mtime);
            break;
        }
        case 2: {
            a->forget(pick(8) == 0 ? NULL : vpaths[i]);
            g_string_append_printf(res, " forget%d", i);
            if (pick(2) == 0) break;
            /* Read again now */
            gboolean exists = 7;
            gint64 size = 7;
            gboolean ok = a->stamp(vpaths[i], &exists, &size, NULL);
            g_string_append_printf(res, "=%d,%d,%" G_GINT64_FORMAT, ok, exists, size);
            break;
        }
        case 3:
        case 4:
            if (i < 4) {
                /* No reading in flight while a file changes: it would see
                 * either state, by the threads' timing */
                settle();
                gint k = pick(4);
                if (k == 0) g_unlink(paths[i]);
                else write_file(paths[i], (gsize)pick(4));
                g_string_append_printf(res, " file%d", i);
            }
            break;
        case 5:
            if (watches[wi] == NULL) {
                watches[wi] = a->new_(vpaths[i], pick(6) == 0 ? NULL : on_changed, GINT_TO_POINTER(wi));
                watched[wi] = i;
                g_string_append_printf(res, " new%d:%d", wi, i);
                if (pick(2)) settle();
            }
            break;
        case 6:
        case 7:
            for (gint k = 0; k < 3 && watches[wi] == NULL && pick(5) > 0; k++) wi = (wi + 1) % 3;
            if (watches[wi] != NULL || pick(4) == 0) {
                a->poll(watches[wi]);
                if (pick(3) == 0) a->poll(watches[wi]); /* skipped while reading */
                g_string_append_printf(res, " poll%d", wi);
                if (pick(4) > 0) settle();
            }
            break;
        case 8:
            a->free_(watches[wi]);
            watches[wi] = NULL;
            g_string_append_printf(res, " free%d", wi);
            if (pick(2)) settle();
            break;
        case 9:
            /* A change, read by a poll, the watch freed while it reads:
             * no call */
            if (watches[wi] != NULL && watched[wi] < 4) {
                settle();
                write_file(paths[watched[wi]], (gsize)pick(4) + 4);
                a->poll(watches[wi]);
                a->free_(watches[wi]);
                watches[wi] = NULL;
                g_string_append_printf(res, " changed-freed%d", wi);
                settle();
            }
            break;
        default:
            settle();
            g_string_append(res, " settle");
            break;
        }
    }
    settle();
    for (gint wi = 0; wi < 3; wi++) a->free_(watches[wi]);
    settle();
    for (gint i = 0; i < N_PATHS; i++) a->forget(vpaths[i]);
    for (gint i = 0; i < N_PATHS; i++) {
        g_free(paths[i]);
        g_free(vpaths[i]);
    }
    g_free(dir);
    g_rand_free(rnd);
}

/* Called as ssh: "... -s <destination> sftp" */
static gboolean is_ssh_call(int argc, char** argv) {
    return argc >= 3 && strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0;
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        Server srv = { .fd = 0, .out_fd = 1 };
        server_main(&srv);
        return 0;
    }
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    GRand* r = g_rand_new_with_seed((guint32)atoi(argv[2]));
    tmp = g_dir_make_tmp("diff-vfs-watch-XXXXXX", NULL);
    gchar* runtime = g_dir_make_tmp("diff-vfs-watch-run-XXXXXX", NULL);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE);
    g_setenv("XDG_CACHE_HOME", runtime, TRUE);
    gchar* program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program);
    SshTarget host = { .host = "vfs-watch-host" };
    gchar* sock = ssh_session_control_path(&host);
    if (sock == NULL || !g_file_set_contents(sock, "", 0, NULL)) g_error("no master socket");
    vfs_mount("/virtual/w", &host, tmp);
    /* A machine without a master connection: the session cannot tell */
    SshTarget dead = { .host = "dead-host" };
    vfs_mount("/virtual/dead", &dead, "/srv");
    guint differences = 0;
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    for (guint round = 0; round < rounds; round++) {
        guint32 seed = g_rand_int(r);
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            run_side(side, round, seed, res[side]);
        }
        if (verbose) g_print("%u:%s\n", round, res[0]->str);
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, res[0]->str, res[1]->str);
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
    }
    vfs_unmount("/virtual/dead");
    vfs_unmount("/virtual/w");
    const gchar* rm_argv[] = { "rm", "-rf", tmp, runtime, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(sock);
    g_free(program);
    g_free(runtime);
    g_print("%u rounds, %u comparisons, %u differences\n", rounds, rounds, differences);
    g_rand_free(r);
    return differences == 0 ? 0 : 1;
}

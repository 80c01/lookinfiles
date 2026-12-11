/* Differential test of preview_source (tools/rust_difftest.sh
 * src/preview/preview_source.c): the old C (c_preview_source_*) and the
 * Rust, one after the other in each round with the same random choices,
 * each side on its own copy of the files. The "ssh" run is this program
 * again, serving SFTP on its standard input and output
 * (tests/sftp_test_server.h) over a temporary folder, its master socket a
 * plain file (as tests/test_vfs.c). Paths: local files (0 to 200 KB of
 * random bytes, around PREVIEW_BYTES), a folder, large sparse remote files
 * around the copy limits (16 MB + 0/1, 64 MB + 1, 512 MB + 1), a missing file, the same
 * files through the mount, a path of a machine without a master
 * connection, NULL. 1 to 12 operations: stamp, open (head or not) then
 * reads of random sizes (0 too) to the end, image_file (on the main thread,
 * owning the main context or not, and on a worker thread), local (player or not, a cancelled cancellable
 * too, error or NULL). Compared: the return values, the stamps (size,
 * mtime, inode: 0 for a remote one, the real one for a local one), every
 * byte read, the contents of the copies made (their paths are each side's
 * own: their folder, not their name, is compared), the domain, code and
 * message of each GError.
 *
 * usage: run <rounds> <seed> */
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "preview/preview_source.h"

#include "../../tests/sftp_test_server.h"

#include <glib/gstdio.h>
#include <string.h>
#include <unistd.h>
#include <utime.h>

gboolean c_preview_source_stamp(const gchar* path, FileStamp* stamp);
PreviewSource* c_preview_source_open(const gchar* path, gboolean head, GCancellable* cancel);
gsize c_preview_source_read(PreviewSource* src, void* buf, gsize n);
void c_preview_source_close(PreviewSource* src);
gchar* c_preview_source_local(const gchar* path, gboolean player, GCancellable* cancel, GError** error);
gchar* c_preview_source_image_file(const gchar* path);

typedef struct {
    gboolean (*stamp)(const gchar*, FileStamp*);
    PreviewSource* (*open)(const gchar*, gboolean, GCancellable*);
    gsize (*read)(PreviewSource*, void*, gsize);
    void (*close)(PreviewSource*);
    gchar* (*local)(const gchar*, gboolean, GCancellable*, GError**);
    gchar* (*image_file)(const gchar*);
} Api;

static const Api apis[2] = {
    { c_preview_source_stamp, c_preview_source_open, c_preview_source_read, c_preview_source_close,
      c_preview_source_local, c_preview_source_image_file },
    { preview_source_stamp, preview_source_open, preview_source_read, preview_source_close, preview_source_local,
      preview_source_image_file },
};

static GRand* rnd;
static gchar* tmp;
static gchar* cache_dir;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

/* Shared remote files (sparse) around the copy limits: 16 MB for a
 * picture, 64 MB, 512 MB for a player */
static const gint64 big_sizes[] = { 16 << 20, (16 << 20) + 1, (64 << 20) + 1, (512LL << 20) + 1 };

static const gsize sizes[] = { 0, 1, 100, 4096, 65535, 65536, 65537, 140000, 200000 };

static void write_file(const gchar* path, gsize len) {
    guint8* body = g_malloc(len + 1);
    for (gsize i = 0; i < len; i++) body[i] = (guint8)g_rand_int(rnd);
    g_file_set_contents(path, (const gchar*)body, (gssize)len, NULL);
    g_free(body);
    struct utimbuf t = { .actime = 1700000000, .modtime = 1700000000 + pick(3) };
    utime(path, &t);
}

#define N_PATHS 6

static gchar* local_path(int side, guint round, gint i) {
    if (i == 5) return g_strdup("/nonexistent/f");
    if (i == 4) return g_strdup_printf("%s/%d/%u", tmp, side, round); /* the folder */
    return g_strdup_printf("%s/%d/%u/f%d", tmp, side, round, i);
}

static gchar* virtual_path(int side, guint round, gint i) {
    if (i == 5) return g_strdup("/virtual/dead/f");
    if (i == 4) return g_strdup_printf("/virtual/w/%d/%u", side, round);
    return g_strdup_printf("/virtual/w/%d/%u/f%d", side, round, i);
}

static void error_text(GString* res, GError* error) {
    if (error == NULL) {
        g_string_append(res, " err=none");
        return;
    }
    g_string_append_printf(res, " err=%s/%d/%s", g_quark_to_string(error->domain), error->code, error->message);
}

/* A copy: its contents (a hash) and whether it is in the cache folder */
static void copy_text(GString* res, const gchar* copy, const gchar* original_local) {
    if (copy == NULL) {
        g_string_append(res, " copy=NULL");
        return;
    }
    gchar* data = NULL;
    gsize len = 0;
    gboolean ok = g_file_get_contents(copy, &data, &len, NULL);
    gchar* sum = ok ? g_compute_checksum_for_data(G_CHECKSUM_SHA1, (const guchar*)data, len) : g_strdup("-");
    gboolean same = original_local != NULL && g_strcmp0(copy, original_local) == 0;
    g_string_append_printf(res, " copy=%s,%zu,%s,%d", same ? "self" : (g_str_has_prefix(copy, cache_dir) ? "cache" : "other"),
                           len, sum, ok);
    g_free(sum);
    g_free(data);
}

typedef struct {
    const Api* a;
    const gchar* path;
    gchar* out;
} ThreadJob;

static gpointer image_thread(gpointer data) {
    ThreadJob* j = data;
    j->out = j->a->image_file(j->path);
    return NULL;
}

static void run_side(int side, guint round, guint32 seed, GString* res) {
    const Api* a = &apis[side];
    rnd = g_rand_new_with_seed(seed);
    gchar* dir = g_strdup_printf("%s/%d/%u", tmp, side, round);
    g_mkdir_with_parents(dir, 0700);
    gchar* paths[N_PATHS * 2];
    for (gint i = 0; i < N_PATHS; i++) {
        paths[i] = local_path(side, round, i);
        paths[N_PATHS + i] = virtual_path(side, round, i);
    }
    for (gint i = 0; i < 4; i++)
        if (pick(4) > 0) write_file(paths[i], sizes[pick(G_N_ELEMENTS(sizes))]);
    struct utimbuf t = { .actime = 1700000000, .modtime = 1700000000 }; /* the folder's date: not the clock's */
    utime(dir, &t);
    for (gint ops = pick(12) + 1; ops > 0; ops--) {
        gint op = pick(6);
        gint k = pick(N_PATHS * 2 + 1);
        if (pick(8) == 0) k = N_PATHS * 2 + 1 + pick(G_N_ELEMENTS(big_sizes)); /* a large file */
        gchar* big = k > N_PATHS * 2 ? g_strdup_printf("/virtual/w/big%d", k - N_PATHS * 2 - 1) : NULL;
        const gchar* path = k < N_PATHS * 2 ? paths[k] : big;
        const gchar* local = k < N_PATHS * 2 ? paths[k % N_PATHS] : NULL;
        if (k > N_PATHS * 2 && op >= 1 && op <= 2) op = 4; /* not read whole */
        g_string_append_printf(res, " [op%d p%d]", op, k);
        switch (op) {
        case 0: {
            FileStamp st = { 7, 7, 7 };
            gboolean ok = a->stamp(path, &st);
            gboolean local_file = k < N_PATHS;
            /* A local stamp's inode is each side's own file's */
            g_string_append_printf(res, " stamp=%d,%" G_GINT64_FORMAT ",%" G_GINT64_FORMAT ",%s", ok, st.size, st.mtime_ns,
                                   local_file ? (st.inode == 7 ? "7" : (st.inode == 0 ? "0" : "ino")) :
                                                (st.inode == 0 ? "0" : (st.inode == 7 ? "7" : "ino")));
            break;
        }
        case 1:
        case 2: {
            gboolean head = pick(2);
            PreviewSource* src = a->open(path, head, NULL);
            g_string_append_printf(res, " open%d=%d", head, src != NULL);
            if (src == NULL) break;
            GChecksum* sum = g_checksum_new(G_CHECKSUM_SHA1);
            gsize total = 0;
            guint8* buf = g_malloc(70000);
            for (gint reads = 0; reads < 200; reads++) {
                gsize want = (gsize)(pick(5) == 0 ? 0 : (pick(2) ? pick(70000) : pick(300)));
                gsize n = a->read(src, buf, want);
                g_checksum_update(sum, buf, n);
                total += n;
                if (want > 0 && n == 0) break;
            }
            /* Read past the end again */
            gsize after = a->read(src, buf, 10);
            g_string_append_printf(res, " read=%zu,%s,%zu", total, g_checksum_get_string(sum), after);
            g_checksum_free(sum);
            g_free(buf);
            a->close(src);
            break;
        }
        case 3: {
            /* The main thread owns the default context while its loop runs */
            gboolean own = pick(3) > 0 && g_main_context_acquire(NULL);
            gchar* out = a->image_file(path);
            if (own) g_main_context_release(NULL);
            g_string_append_printf(res, " image%d", own);
            copy_text(res, out, local);
            g_free(out);
            break;
        }
        case 4: {
            ThreadJob j = { a, path, NULL };
            GThread* t = g_thread_new("image", image_thread, &j);
            g_thread_join(t);
            g_string_append(res, " image-thread");
            copy_text(res, j.out, local);
            g_free(j.out);
            break;
        }
        default: {
            gboolean player = pick(2);
            GCancellable* cancel = pick(4) == 0 ? g_cancellable_new() : NULL;
            if (cancel != NULL && pick(2)) g_cancellable_cancel(cancel);
            GError* error = NULL;
            gboolean want_error = pick(3) > 0;
            gchar* out = a->local(path, player, cancel, want_error ? &error : NULL);
            g_string_append_printf(res, " local%d", player);
            copy_text(res, out, local);
            error_text(res, error);
            g_clear_error(&error);
            g_free(out);
            if (cancel != NULL) g_object_unref(cancel);
            break;
        }
        }
        g_free(big);
    }
    for (gint i = 0; i < N_PATHS * 2; i++) g_free(paths[i]);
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
    tmp = g_dir_make_tmp("diff-preview-source-XXXXXX", NULL);
    gchar* runtime = g_dir_make_tmp("diff-preview-source-run-XXXXXX", NULL);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE);
    g_setenv("XDG_CACHE_HOME", runtime, TRUE);
    cache_dir = g_strdup(runtime);
    gchar* program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program);
    SshTarget host = { .host = "preview-source-host" };
    gchar* sock = ssh_session_control_path(&host);
    if (sock == NULL || !g_file_set_contents(sock, "", 0, NULL)) g_error("no master socket");
    vfs_mount("/virtual/w", &host, tmp);
    for (guint i = 0; i < G_N_ELEMENTS(big_sizes); i++) {
        gchar* p = g_strdup_printf("%s/big%u", tmp, i);
        FILE* f = fopen(p, "wb");
        if (f == NULL || ftruncate(fileno(f), big_sizes[i]) != 0) g_error("no large file");
        fclose(f);
        struct utimbuf t = { .actime = 1700000000, .modtime = 1700000000 };
        utime(p, &t);
        g_free(p);
    }
    /* A machine without a master connection */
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
    vfs_shutdown();
    const gchar* rm_argv[] = { "rm", "-rf", tmp, runtime, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(sock);
    g_free(program);
    g_free(runtime);
    g_print("%u rounds, %u comparisons, %u differences\n", rounds, rounds, differences);
    g_rand_free(r);
    return differences == 0 ? 0 : 1;
}

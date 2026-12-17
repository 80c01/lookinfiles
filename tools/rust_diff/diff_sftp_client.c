/* Differential test of sftp_client (tools/rust_difftest.sh src/core/sftp_client.c):
 * the old C client (c_sftp_client_*) and the Rust one (sftp_client_*), one
 * after the other in each round with the same random choices. Each side
 * talks to its own SFTP test server (tests/sftp_test_server.h: short reads,
 * posix-rename or not, hanging up after some packets) on its own copy of a
 * random tree (files of 0 to 600 000 bytes, folders, links, a read-only
 * folder, a dangling link), or to a fake server that answers wrong (an old
 * version, empty or huge packets, a truncated handle, OK for a handle, no
 * id, unknown ids, too much data, a truncated folder listing), or is made
 * by sftp_client_spawn() (no master connection, ssh failing with a message
 * or none). A round runs several operations at once (realpath, stat, list,
 * read, read a range, write, mkdir, remove, rmdir, rename with or without
 * replacing; cancelled before or while they run; the client freed in the
 * middle), then compares their results, the order they came in, the
 * client's state and the tree left, up to the side's folder.
 *
 * usage: run <rounds> <seed> */
#include "core/sftp_client.h"

#include "../../tests/sftp_test_server.h"

#include <glib/gstdio.h>
#include <signal.h>
#include <sys/socket.h>

void c_sftp_entry_free(gpointer entry);
SftpClient* c_sftp_client_new(GInputStream* in, GOutputStream* out);
SftpClient* c_sftp_client_spawn(const SshTarget* target, GError** error);
void c_sftp_client_free(SftpClient* client);
gboolean c_sftp_client_is_open(const SftpClient* client);
gboolean c_sftp_client_is_ready(const SftpClient* client);
const GError* c_sftp_client_error(const SftpClient* client);
gboolean c_sftp_client_has_extension(const SftpClient* client, const gchar* name);
gboolean c_sftp_client_finish(GAsyncResult* result, GError** error);
void c_sftp_client_realpath_async(SftpClient* c, const gchar* path, GCancellable* cancel, GAsyncReadyCallback done,
                                  gpointer data);
gchar* c_sftp_client_realpath_finish(GAsyncResult* result, GError** error);
void c_sftp_client_stat_async(SftpClient* c, const gchar* path, gboolean follow, GCancellable* cancel,
                              GAsyncReadyCallback done, gpointer data);
gboolean c_sftp_client_stat_finish(GAsyncResult* result, SftpAttrs* attrs, GError** error);
void c_sftp_client_list_async(SftpClient* c, const gchar* path, GCancellable* cancel, GAsyncReadyCallback done,
                              gpointer data);
GPtrArray* c_sftp_client_list_finish(GAsyncResult* result, GError** error);
void c_sftp_client_read_async(SftpClient* c, const gchar* path, guint64 max_bytes, GCancellable* cancel,
                              GAsyncReadyCallback done, gpointer data);
void c_sftp_client_read_range_async(SftpClient* c, const gchar* path, guint64 offset, guint64 max_bytes,
                                    GCancellable* cancel, GAsyncReadyCallback done, gpointer data);
GBytes* c_sftp_client_read_finish(GAsyncResult* result, guint64* size, GError** error);
void c_sftp_client_write_async(SftpClient* c, const gchar* path, GBytes* contents, guint32 mode,
                               GCancellable* cancel, GAsyncReadyCallback done, gpointer data);
void c_sftp_client_mkdir_async(SftpClient* c, const gchar* path, guint32 mode, GCancellable* cancel,
                               GAsyncReadyCallback done, gpointer data);
void c_sftp_client_remove_async(SftpClient* c, const gchar* path, GCancellable* cancel, GAsyncReadyCallback done,
                                gpointer data);
void c_sftp_client_rmdir_async(SftpClient* c, const gchar* path, GCancellable* cancel, GAsyncReadyCallback done,
                               gpointer data);
void c_sftp_client_rename_async(SftpClient* c, const gchar* from, const gchar* to, gboolean replace,
                                GCancellable* cancel, GAsyncReadyCallback done, gpointer data);

typedef struct {
    void (*entry_free)(gpointer);
    SftpClient* (*new_)(GInputStream*, GOutputStream*);
    SftpClient* (*spawn)(const SshTarget*, GError**);
    void (*free_)(SftpClient*);
    gboolean (*is_open)(const SftpClient*);
    gboolean (*is_ready)(const SftpClient*);
    const GError* (*error)(const SftpClient*);
    gboolean (*has_ext)(const SftpClient*, const gchar*);
    gboolean (*finish)(GAsyncResult*, GError**);
    void (*realpath)(SftpClient*, const gchar*, GCancellable*, GAsyncReadyCallback, gpointer);
    gchar* (*realpath_finish)(GAsyncResult*, GError**);
    void (*stat)(SftpClient*, const gchar*, gboolean, GCancellable*, GAsyncReadyCallback, gpointer);
    gboolean (*stat_finish)(GAsyncResult*, SftpAttrs*, GError**);
    void (*list)(SftpClient*, const gchar*, GCancellable*, GAsyncReadyCallback, gpointer);
    GPtrArray* (*list_finish)(GAsyncResult*, GError**);
    void (*read)(SftpClient*, const gchar*, guint64, GCancellable*, GAsyncReadyCallback, gpointer);
    void (*read_range)(SftpClient*, const gchar*, guint64, guint64, GCancellable*, GAsyncReadyCallback, gpointer);
    GBytes* (*read_finish)(GAsyncResult*, guint64*, GError**);
    void (*write)(SftpClient*, const gchar*, GBytes*, guint32, GCancellable*, GAsyncReadyCallback, gpointer);
    void (*mkdir)(SftpClient*, const gchar*, guint32, GCancellable*, GAsyncReadyCallback, gpointer);
    void (*remove)(SftpClient*, const gchar*, GCancellable*, GAsyncReadyCallback, gpointer);
    void (*rmdir)(SftpClient*, const gchar*, GCancellable*, GAsyncReadyCallback, gpointer);
    void (*rename)(SftpClient*, const gchar*, const gchar*, gboolean, GCancellable*, GAsyncReadyCallback, gpointer);
} Api;

static const Api apis[2] = {
    { c_sftp_entry_free, c_sftp_client_new, c_sftp_client_spawn, c_sftp_client_free, c_sftp_client_is_open,
      c_sftp_client_is_ready, c_sftp_client_error, c_sftp_client_has_extension, c_sftp_client_finish,
      c_sftp_client_realpath_async, c_sftp_client_realpath_finish, c_sftp_client_stat_async,
      c_sftp_client_stat_finish, c_sftp_client_list_async, c_sftp_client_list_finish, c_sftp_client_read_async,
      c_sftp_client_read_range_async, c_sftp_client_read_finish, c_sftp_client_write_async,
      c_sftp_client_mkdir_async, c_sftp_client_remove_async, c_sftp_client_rmdir_async,
      c_sftp_client_rename_async },
    { sftp_entry_free, sftp_client_new, sftp_client_spawn, sftp_client_free, sftp_client_is_open,
      sftp_client_is_ready, sftp_client_error, sftp_client_has_extension, sftp_client_finish,
      sftp_client_realpath_async, sftp_client_realpath_finish, sftp_client_stat_async, sftp_client_stat_finish,
      sftp_client_list_async, sftp_client_list_finish, sftp_client_read_async, sftp_client_read_range_async,
      sftp_client_read_finish, sftp_client_write_async, sftp_client_mkdir_async, sftp_client_remove_async,
      sftp_client_rmdir_async, sftp_client_rename_async },
};

static gchar* tmp;
static gchar* roots[2];
static guint64 comparisons;
static guint64 differences;

/* ------------------------------------------------------------------------- */
/* Logging                                                                   */
/* ------------------------------------------------------------------------- */

static guint32 fnv(const guint8* p, gsize n) {
    guint32 h = 2166136261u;
    for (gsize i = 0; i < n; i++) h = (h ^ p[i]) * 16777619u;
    return h;
}

static void log_str(GString* res, const gchar* name, const gchar* s) {
    if (s == NULL) {
        g_string_append_printf(res, " %s=NULL", name);
        return;
    }
    gchar* e = g_strescape(s, NULL);
    g_string_append_printf(res, " %s=\"%s\"", name, e);
    g_free(e);
}

static void log_error(GString* res, const GError* e) {
    if (e == NULL) return;
    g_string_append_printf(res, " error=%s/%d", g_quark_to_string(e->domain), e->code);
    log_str(res, "msg", e->message);
}

static void log_attrs(GString* res, const SftpAttrs* a) {
    g_string_append_printf(res, " attrs=%x", a->flags);
    if (a->flags & SFTP_ATTR_SIZE) g_string_append_printf(res, ",size%" G_GUINT64_FORMAT, a->size);
    if (a->flags & SFTP_ATTR_PERMISSIONS) g_string_append_printf(res, ",perm%o", a->permissions);
    if (a->flags & SFTP_ATTR_UIDGID) g_string_append(res, ",ids");
    if (a->flags & SFTP_ATTR_ACMODTIME) g_string_append(res, ",times");
}

/* The tree under dir: names, kinds, modes, sizes, contents, link targets */
static void log_tree(GString* res, const gchar* dir, const gchar* rel) {
    GDir* d = g_dir_open(dir, 0, NULL);
    if (d == NULL) return;
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    const gchar* n;
    while ((n = g_dir_read_name(d)) != NULL) g_ptr_array_add(names, g_strdup(n));
    g_dir_close(d);
    g_ptr_array_sort(names, (GCompareFunc)g_strcmp0);
    g_ptr_array_sort_values(names, (GCompareFunc)g_strcmp0);
    for (guint i = 0; i < names->len; i++) {
        const gchar* name = names->pdata[i];
        gchar* path = g_build_filename(dir, name, NULL);
        gchar* r = g_strconcat(rel, "/", name, NULL);
        struct stat st;
        if (lstat(path, &st) == 0) {
            if (S_ISLNK(st.st_mode)) {
                gchar* to = g_file_read_link(path, NULL);
                g_string_append_printf(res, " %s->%s", r, to);
                g_free(to);
            } else if (S_ISDIR(st.st_mode)) {
                g_string_append_printf(res, " %s/(%o)", r, (guint)(st.st_mode & 07777));
                log_tree(res, path, r);
            } else {
                gchar* data = NULL;
                gsize len = 0;
                g_file_get_contents(path, &data, &len, NULL);
                g_string_append_printf(res, " %s(%o,%" G_GSIZE_FORMAT ",%08x)", r, (guint)(st.st_mode & 07777), len,
                                       fnv((const guint8*)data, len));
                g_free(data);
            }
        }
        g_free(r);
        g_free(path);
    }
    g_ptr_array_unref(names);
}

/* Replace every occurrence of from in s by to */
static void replace_all(GString* s, const gchar* from, const gchar* to) {
    gsize fl = strlen(from);
    gchar* p;
    gsize start = 0;
    while ((p = strstr(s->str + start, from)) != NULL) {
        gsize pos = (gsize)(p - s->str);
        g_string_erase(s, (gssize)pos, (gssize)fl);
        g_string_insert(s, (gssize)pos, to);
        start = pos + strlen(to);
    }
}

/* ------------------------------------------------------------------------- */
/* The trees                                                                 */
/* ------------------------------------------------------------------------- */

static void rm_rf(const gchar* path) {
    const gchar* argv[] = { "chmod", "-R", "u+rwx", path, NULL };
    g_spawn_sync(NULL, (gchar**)argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL,
                 NULL, NULL);
    const gchar* rm[] = { "rm", "-rf", path, NULL };
    g_spawn_sync(NULL, (gchar**)rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
}

static const gsize SIZES[] = { 0, 1, 1000, 32767, 32768, 32769, 100000, 524288, 600000 };
static const gchar* const FILES[] = { "a.txt", "b.bin", "d/c.txt", "d/e/f", "ro/g", "h 1" };
#define N_FILES G_N_ELEMENTS(FILES)

static void make_tree(const gchar* root, guint32 seed) {
    rm_rf(root);
    GRand* g = g_rand_new_with_seed(seed);
    gchar* p = g_build_filename(root, "d", "e", NULL);
    g_mkdir_with_parents(p, 0755);
    g_free(p);
    p = g_build_filename(root, "ro", NULL);
    g_mkdir_with_parents(p, 0755);
    g_free(p);
    p = g_build_filename(root, "empty", NULL);
    g_mkdir_with_parents(p, 0755);
    g_free(p);
    for (gsize i = 0; i < N_FILES; i++) {
        if (g_rand_int_range(g, 0, 100) < 15) continue;
        gsize size = SIZES[g_rand_int_range(g, 0, G_N_ELEMENTS(SIZES))];
        guint8* data = g_malloc(size + 1);
        for (gsize k = 0; k < size; k++) data[k] = (guint8)g_rand_int(g);
        gchar* path = g_build_filename(root, FILES[i], NULL);
        g_file_set_contents(path, (const gchar*)data, (gssize)size, NULL);
        static const guint modes[] = { 0644, 0600, 0755, 0444 };
        g_chmod(path, modes[g_rand_int_range(g, 0, 4)]);
        g_free(path);
        g_free(data);
    }
    gchar* l = g_build_filename(root, "link", NULL);
    if (symlink("a.txt", l) != 0) g_error("symlink");
    g_free(l);
    l = g_build_filename(root, "dangling", NULL);
    if (symlink("nowhere", l) != 0) g_error("symlink");
    g_free(l);
    p = g_build_filename(root, "ro", NULL);
    g_chmod(p, 0555);
    g_free(p);
    g_rand_free(g);
}

/* ------------------------------------------------------------------------- */
/* A fake server that answers wrong                                          */
/* ------------------------------------------------------------------------- */

typedef struct {
    int fd;
    guint mode;
    guint reads;
    GThread* thread;
} Fake;

static void put_be32(guint8* p, guint32 v) {
    p[0] = (guint8)(v >> 24);
    p[1] = (guint8)(v >> 16);
    p[2] = (guint8)(v >> 8);
    p[3] = (guint8)v;
}

static void send_packet(int fd, const void* body, guint32 len, guint32 claimed) {
    guint8 h[4];
    put_be32(h, claimed);
    if (write(fd, h, 4) != 4) return;
    if (len > 0 && write(fd, body, len) != (ssize_t)len) return;
}

/* body: type, then id when id >= 0, then extra */
static void send_reply(int fd, guint8 type, gint64 id, const void* extra, guint32 n) {
    GByteArray* b = g_byte_array_new();
    g_byte_array_append(b, &type, 1);
    if (id >= 0) {
        guint8 x[4];
        put_be32(x, (guint32)id);
        g_byte_array_append(b, x, 4);
    }
    if (n > 0) g_byte_array_append(b, extra, n);
    send_packet(fd, b->data, b->len, b->len);
    g_byte_array_unref(b);
}

static gpointer fake_main(gpointer data) {
    Fake* f = data;
    for (;;) {
        guint8 head[4];
        if (!read_full(f->fd, head, 4)) break;
        guint32 len = ((guint32)head[0] << 24) | ((guint32)head[1] << 16) | ((guint32)head[2] << 8) | head[3];
        guint8* body = g_malloc(len + 1);
        if (!read_full(f->fd, body, len)) {
            g_free(body);
            break;
        }
        guint8 type = body[0];
        guint32 id = len >= 5 ? ((guint32)body[1] << 24) | ((guint32)body[2] << 16) | ((guint32)body[3] << 8) | body[4] : 0;
        g_free(body);
        if (type == SFTP_INIT) {
            guint8 v[64];
            if (f->mode == 0) {
                put_be32(v, 2); /* an older version */
                send_reply(f->fd, SFTP_VERSION, -1, v, 4);
            } else if (f->mode == 9) {
                send_reply(f->fd, SFTP_VERSION, -1, NULL, 0); /* no version at all */
            } else {
                put_be32(v, 3);
                /* extensions, the last one cut */
                const gchar* ext = "\0\0\0\x03" "abc" "\0\0\0\x01" "1" "\0\0\0\x05" "xy";
                memcpy(v + 4, ext, 4 + 3 + 4 + 1 + 4 + 2);
                send_reply(f->fd, SFTP_VERSION, -1, v, f->mode == 10 ? 4 + 18 : 4 + 12);
            }
            continue;
        }
        guint8 x[64];
        memset(x, 0, sizeof x);
        switch (f->mode) {
        case 1:
            send_packet(f->fd, NULL, 0, 0); /* an empty packet */
            break;
        case 2:
            send_packet(f->fd, NULL, 0, 5u << 20); /* a huge one */
            break;
        case 3:
            put_be32(x, 10); /* a handle of 10 bytes, 2 given */
            send_reply(f->fd, SFTP_HANDLE, id, x, 6);
            break;
        case 4:
            put_be32(x, SFTP_OK); /* OK where something else was due */
            send_reply(f->fd, SFTP_STATUS, id, x, 4);
            break;
        case 5:
            send_reply(f->fd, SFTP_STATUS, -1, NULL, 0); /* no id */
            break;
        case 6: {
            put_be32(x, SFTP_FAILURE); /* an unknown id first, then the reply */
            send_reply(f->fd, SFTP_STATUS, id + 1000, x, 4);
            put_be32(x, SFTP_NO_SUCH_FILE);
            put_be32(x + 4, 4);
            memcpy(x + 8, "gone", 4);
            send_reply(f->fd, SFTP_STATUS, id, x, 12);
            break;
        }
        case 7:
            if (type == SFTP_OPEN || type == SFTP_OPENDIR) {
                put_be32(x, 2);
                memcpy(x + 4, "hh", 2);
                send_reply(f->fd, SFTP_HANDLE, id, x, 6);
            } else if (type == SFTP_FSTAT) {
                put_be32(x, SFTP_ATTR_SIZE);
                put_be32(x + 4, 0);
                put_be32(x + 8, 100);
                send_reply(f->fd, SFTP_ATTRS, id, x, 12);
            } else if (type == SFTP_READ) {
                put_be32(x, 40); /* more data than asked (32768 max, or what is left) */
                send_reply(f->fd, SFTP_DATA, id, x, 44);
            } else if (type == SFTP_READDIR) {
                put_be32(x, 3); /* 3 names, 1 given */
                put_be32(x + 4, 1);
                x[8] = 'n';
                put_be32(x + 9, 1);
                x[13] = 'l';
                put_be32(x + 14, 0);
                send_reply(f->fd, SFTP_NAME, id, x, 18);
            } else {
                put_be32(x, SFTP_OK);
                send_reply(f->fd, SFTP_STATUS, id, x, 4);
            }
            break;
        case 8:
            if (type == SFTP_OPEN) {
                put_be32(x, SFTP_PERMISSION_DENIED);
                put_be32(x + 4, 0);
                send_reply(f->fd, SFTP_STATUS, id, x, 8);
            } else if (type == SFTP_LSTAT || type == SFTP_STAT) {
                put_be32(x, SFTP_ATTR_PERMISSIONS); /* an existing file */
                put_be32(x + 4, 0100640);
                send_reply(f->fd, SFTP_ATTRS, id, x, 8);
            } else {
                put_be32(x, 99); /* an unknown status, with a message */
                put_be32(x + 4, 3);
                memcpy(x + 8, "odd", 3);
                send_reply(f->fd, SFTP_STATUS, id, x, 11);
            }
            break;
        case 11:
        case 12:
            if (type == SFTP_OPEN || type == SFTP_OPENDIR) {
                put_be32(x, 2);
                memcpy(x + 4, "hh", 2);
                send_reply(f->fd, SFTP_HANDLE, id, x, 6);
            } else if (type == SFTP_FSTAT && f->mode == 11) {
                put_be32(x, 0); /* no size */
                send_reply(f->fd, SFTP_ATTRS, id, x, 4);
            } else if (type == SFTP_FSTAT) {
                put_be32(x, SFTP_ATTR_SIZE); /* 5 GiB */
                put_be32(x + 4, 1);
                put_be32(x + 8, 0x40000000u);
                send_reply(f->fd, SFTP_ATTRS, id, x, 12);
            } else if (type == SFTP_READ && f->reads++ < 3) {
                put_be32(x, 10);
                memcpy(x + 4, "0123456789", 10);
                send_reply(f->fd, SFTP_DATA, id, x, 14);
            } else {
                put_be32(x, type == SFTP_READ ? SFTP_EOF : SFTP_OK);
                send_reply(f->fd, SFTP_STATUS, id, x, 4);
            }
            break;
        default:
            put_be32(x, 7); /* SFTP_CONNECTION_LOST */
            send_reply(f->fd, SFTP_STATUS, id, x, 4);
            break;
        }
    }
    close(f->fd);
    return NULL;
}

/* ------------------------------------------------------------------------- */
/* A relay that hangs up after some packets                                  */
/* ------------------------------------------------------------------------- */

/* Between the client and the test server: one request, then its one reply;
 * past die_after requests, end the client's input cleanly (no reset, so
 * both sides see the same end) and read what it still sends until it goes */
typedef struct {
    int client_fd;
    int server_fd;
    gint die_after;
    GThread* thread;
} Relay;

static gboolean relay_packet(int from, int to) {
    guint8 head[4];
    if (!read_full(from, head, 4)) return FALSE;
    guint32 len = ((guint32)head[0] << 24) | ((guint32)head[1] << 16) | ((guint32)head[2] << 8) | head[3];
    guint8* body = g_malloc(len + 1);
    gboolean ok = read_full(from, body, len) && write(to, head, 4) == 4 &&
                  (len == 0 || write(to, body, len) == (ssize_t)len);
    g_free(body);
    return ok;
}

static gpointer relay_main(gpointer data) {
    Relay* y = data;
    gint count = 0;
    for (;;) {
        if (y->die_after > 0 && count >= y->die_after) {
            shutdown(y->client_fd, SHUT_WR);
            guint8 sink[4096];
            while (read(y->client_fd, sink, sizeof sink) > 0) {}
            break;
        }
        if (!relay_packet(y->client_fd, y->server_fd)) break;
        count++;
        if (!relay_packet(y->server_fd, y->client_fd)) break;
    }
    close(y->server_fd); /* the server ends on its input closing */
    close(y->client_fd);
    return NULL;
}

/* ------------------------------------------------------------------------- */
/* Choices                                                                   */
/* ------------------------------------------------------------------------- */

#define MAX_OPS 6

typedef struct {
    guint kind;     /* 0 test server, 1 fake, 2 spawn */
    gboolean short_reads;
    gboolean posix_rename;
    gint die_after;
    guint fake;
    guint spawn;    /* 0 no master, 1 ssh fails with a message, 2 without */
    guint32 tree_seed;
    guint32 rand_seed;
    guint nops;
    guint op[MAX_OPS];
    guint path[MAX_OPS];
    guint path2[MAX_OPS];
    guint64 off[MAX_OPS];
    guint64 max[MAX_OPS];
    gboolean flag[MAX_OPS];
    guint size[MAX_OPS];
    guint mode[MAX_OPS];
    guint cancel[MAX_OPS]; /* 0 none, 1 before, 2 at the previous result (else right after the call) */
    gboolean wait_each;
    gint free_after;       /* free the client after that many results (-1: at the end), with wait_each */
    gboolean free_at_once; /* right after starting everything */
} Choice;

enum { OP_REALPATH, OP_STAT, OP_LIST, OP_READ, OP_READ_RANGE, OP_WRITE, OP_MKDIR, OP_REMOVE, OP_RMDIR, OP_RENAME,
       N_OPS_KINDS };

static const gchar* const PATHS[] = { ".", "", "a.txt", "b.bin", "d", "d/c.txt", "d/e", "d/e/f", "ro", "ro/g",
                                      "ro/new", "link", "dangling", "missing", "missing/x", "new.txt", "d/new",
                                      "empty", "h 1", "d/../a.txt", "/" };
#define N_PATHS G_N_ELEMENTS(PATHS)
static const guint64 OFFS[] = { 0, 1, 1000, 32768, 99999, 600000, 700000, G_MAXUINT64 - 5 };
static const guint64 MAXES[] = { 0, 1, 10, 32768, 40000, 524288, 524289, G_MAXUINT64 };
static const guint MODES[] = { 0644, 0600, 0755, 0, 07777, 0100640 };

static void pick(GRand* r, Choice* c) {
    memset(c, 0, sizeof *c);
    guint k = (guint)g_rand_int_range(r, 0, 100);
    c->kind = k < 80 ? 0 : k < 94 ? 1 : 2;
    c->short_reads = g_rand_int_range(r, 0, 100) < 25;
    c->posix_rename = g_rand_boolean(r);
    c->die_after = g_rand_int_range(r, 0, 100) < 12 ? g_rand_int_range(r, 1, 40) : 0;
    c->fake = (guint)g_rand_int_range(r, 0, 14);
    c->spawn = (guint)g_rand_int_range(r, 0, 3);
    c->tree_seed = g_rand_int(r);
    c->rand_seed = g_rand_int(r);
    c->nops = (guint)g_rand_int_range(r, 1, MAX_OPS + 1);
    for (guint i = 0; i < c->nops; i++) {
        c->op[i] = (guint)g_rand_int_range(r, 0, N_OPS_KINDS);
        c->path[i] = (guint)g_rand_int_range(r, 0, N_PATHS);
        if ((c->op[i] == OP_READ || c->op[i] == OP_READ_RANGE) && g_rand_int_range(r, 0, 100) < 70) {
            static const guint files[] = { 2, 3, 5, 7, 9, 11, 18, 19 }; /* files, a link to one */
            c->path[i] = files[g_rand_int_range(r, 0, G_N_ELEMENTS(files))];
        }
        c->path2[i] = (guint)g_rand_int_range(r, 0, N_PATHS);
        c->off[i] = OFFS[g_rand_int_range(r, 0, G_N_ELEMENTS(OFFS))];
        c->max[i] = MAXES[g_rand_int_range(r, 0, G_N_ELEMENTS(MAXES))];
        c->flag[i] = g_rand_boolean(r);
        c->size[i] = (guint)g_rand_int_range(r, 0, G_N_ELEMENTS(SIZES));
        c->mode[i] = MODES[g_rand_int_range(r, 0, G_N_ELEMENTS(MODES))];
        guint x = (guint)g_rand_int_range(r, 0, 100);
        c->cancel[i] = x < 92 ? 0 : x < 96 ? 1 : 2;
    }
    c->wait_each = g_rand_int_range(r, 0, 100) < 40;
    guint f = (guint)g_rand_int_range(r, 0, 100);
    if (f >= 75) c->wait_each = TRUE; /* freeing after some results: only when they come one by one */
    c->free_after = f < 75 ? -1 : g_rand_int_range(r, 0, (gint32)c->nops);
    c->free_at_once = g_rand_int_range(r, 0, 100) < 4;
}

/* ------------------------------------------------------------------------- */
/* One side                                                                  */
/* ------------------------------------------------------------------------- */

typedef struct {
    const Api* api;
    guint index;
    guint op;
    GString* out;
    gboolean done;
    guint* order;
    guint* n_done;
    GCancellable* cancel_next; /* cancelled when this result comes */
} OpRun;

static void on_op(GObject* src, GAsyncResult* res, gpointer data) {
    (void)src;
    OpRun* o = data;
    const Api* api = o->api;
    GError* e = NULL;
    GString* s = o->out;
    switch (o->op) {
    case OP_REALPATH: {
        gchar* p = api->realpath_finish(res, &e);
        log_str(s, "real", p);
        g_free(p);
        break;
    }
    case OP_STAT: {
        SftpAttrs a;
        memset(&a, 0, sizeof a);
        gboolean ok = api->stat_finish(res, &a, &e);
        g_string_append_printf(s, " ok=%d", ok);
        if (ok) log_attrs(s, &a);
        break;
    }
    case OP_LIST: {
        GPtrArray* l = api->list_finish(res, &e);
        if (l != NULL) {
            GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
            for (guint i = 0; i < l->len; i++) {
                SftpEntry* en = l->pdata[i];
                GString* one = g_string_new(en->name);
                log_attrs(one, &en->attrs);
                g_ptr_array_add(names, g_string_free(one, FALSE));
            }
            g_ptr_array_sort_values(names, (GCompareFunc)g_strcmp0);
            g_string_append_printf(s, " list=%u:", l->len);
            for (guint i = 0; i < names->len; i++) g_string_append_printf(s, "[%s]", (const gchar*)names->pdata[i]);
            g_ptr_array_unref(names);
            g_ptr_array_unref(l);
        } else {
            g_string_append(s, " list=NULL");
        }
        break;
    }
    case OP_READ:
    case OP_READ_RANGE: {
        guint64 size = 12345;
        GBytes* b = api->read_finish(res, &size, &e);
        if (b != NULL) {
            gsize n = 0;
            const guint8* d = g_bytes_get_data(b, &n);
            g_string_append_printf(s, " read=%" G_GSIZE_FORMAT ":%08x size=%" G_GUINT64_FORMAT, n, fnv(d, n), size);
            g_bytes_unref(b);
        } else {
            g_string_append_printf(s, " read=NULL size=%" G_GUINT64_FORMAT, size);
        }
        break;
    }
    default: {
        gboolean ok = api->finish(res, &e);
        g_string_append_printf(s, " ok=%d", ok);
        break;
    }
    }
    log_error(s, e);
    g_clear_error(&e);
    o->done = TRUE;
    o->order[(*o->n_done)++] = o->index;
    if (o->cancel_next != NULL) g_cancellable_cancel(o->cancel_next);
}

static void start_op(const Api* api, SftpClient* cl, const Choice* c, guint i, const gchar* root, OpRun* o,
                     GCancellable* cancel) {
    gchar* path = PATHS[c->path[i]][0] == '/' ? g_strdup(root)
                : PATHS[c->path[i]][0] == '\0' ? g_strdup("")
                : g_build_filename(root, PATHS[c->path[i]], NULL);
    if (c->path[i] == 0) {
        g_free(path);
        path = g_strdup(".");
    }
    gchar* path2 = g_build_filename(root, PATHS[c->path2[i]], NULL);
    switch (c->op[i]) {
    case OP_REALPATH:
        api->realpath(cl, path, cancel, on_op, o);
        break;
    case OP_STAT:
        api->stat(cl, path, c->flag[i], cancel, on_op, o);
        break;
    case OP_LIST:
        api->list(cl, path, cancel, on_op, o);
        break;
    case OP_READ:
        api->read(cl, path, c->max[i], cancel, on_op, o);
        break;
    case OP_READ_RANGE:
        api->read_range(cl, path, c->off[i], c->max[i], cancel, on_op, o);
        break;
    case OP_WRITE: {
        gsize size = SIZES[c->size[i]];
        guint8* data = g_malloc(size + 1);
        for (gsize k = 0; k < size; k++) data[k] = (guint8)(k * 7 + i);
        GBytes* b = c->flag[i] || size > 0 ? g_bytes_new_take(data, size) : NULL;
        if (b == NULL) g_free(data);
        api->write(cl, path, b, c->mode[i], cancel, on_op, o);
        if (b != NULL) g_bytes_unref(b);
        break;
    }
    case OP_MKDIR:
        api->mkdir(cl, path, c->mode[i], cancel, on_op, o);
        break;
    case OP_REMOVE:
        api->remove(cl, path, cancel, on_op, o);
        break;
    case OP_RMDIR:
        api->rmdir(cl, path, cancel, on_op, o);
        break;
    default:
        api->rename(cl, path, path2, c->flag[i], cancel, on_op, o);
        break;
    }
    g_free(path);
    g_free(path2);
}

static void wait_done(gboolean* flag) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!*flag && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
}

static void run_side(int side, const Choice* c, GString* res) {
    const Api* api = &apis[side];
    const gchar* root = roots[side];
    make_tree(root, c->tree_seed);
    if (g_chdir(root) != 0) g_error("chdir"); /* "." and "" are the side's folder */
    g_random_set_seed(c->rand_seed); /* the temporary names of the writes */

    Server server = { 0 };
    Fake fake = { 0 };
    Relay relay = { 0 };
    GSocketConnection* conn = NULL;
    SftpClient* cl = NULL;
    if (c->kind == 2) {
        gchar* bin = g_build_filename(tmp, c->spawn == 1 ? "fake-ssh-says" : "fake-ssh-quiet", NULL);
        ssh_session_set_program(bin);
        g_setenv("XDG_RUNTIME_DIR", c->spawn == 0 ? g_getenv("RUN_MUX") : g_getenv("RUN_NOMUX"), TRUE);
        SshTarget t = { "sftp-host", "me", 0, NULL };
        GError* e = NULL;
        cl = api->spawn(&t, &e);
        g_string_append_printf(res, " spawn=%s", cl != NULL ? "client" : "NULL");
        log_error(res, e);
        g_clear_error(&e);
        g_free(bin);
    } else {
        int fds[2];
        if (socketpair(AF_UNIX, SOCK_STREAM, 0, fds) != 0) g_error("socketpair");
        if (c->kind == 0) {
            int sfds[2];
            if (socketpair(AF_UNIX, SOCK_STREAM, 0, sfds) != 0) g_error("socketpair");
            server.fd = sfds[1];
            server.out_fd = sfds[1];
            server.short_reads = c->short_reads;
            server.posix_rename = c->posix_rename;
            server.thread = g_thread_new("sftp-server", server_main, &server);
            relay.client_fd = fds[1];
            relay.server_fd = sfds[0];
            relay.die_after = c->die_after;
            relay.thread = g_thread_new("sftp-relay", relay_main, &relay);
        } else {
            fake.fd = fds[1];
            fake.mode = c->fake;
            fake.thread = g_thread_new("sftp-fake", fake_main, &fake);
        }
        GSocket* sock = g_socket_new_from_fd(fds[0], NULL);
        conn = g_socket_connection_factory_create_connection(sock);
        g_object_unref(sock);
        cl = api->new_(g_io_stream_get_input_stream(G_IO_STREAM(conn)),
                       g_io_stream_get_output_stream(G_IO_STREAM(conn)));
    }
    if (cl != NULL) {
        g_string_append_printf(res, " open=%d ready=%d", api->is_open(cl), api->is_ready(cl));
        OpRun runs[MAX_OPS];
        memset(runs, 0, sizeof runs);
        GCancellable* cancels[MAX_OPS] = { 0 };
        guint order[MAX_OPS];
        guint n_done = 0;
        gboolean freed = FALSE;
        for (guint i = 0; i < c->nops; i++) {
            runs[i] = (OpRun){ api, i, c->op[i], g_string_new(NULL), FALSE, order, &n_done };
            if (c->cancel[i] != 0) cancels[i] = g_cancellable_new();
            if (c->cancel[i] == 1) g_cancellable_cancel(cancels[i]);
            start_op(api, cl, c, i, root, &runs[i], cancels[i]);
            if (c->cancel[i] == 2) { /* when the previous result comes, else at once */
                if (i > 0 && !runs[i - 1].done) {
                    runs[i - 1].cancel_next = cancels[i];
                } else {
                    g_cancellable_cancel(cancels[i]);
                }
            }
            if (c->wait_each) wait_done(&runs[i].done);
            if (!freed && c->free_after >= 0 && n_done >= (guint)c->free_after && c->wait_each) {
                api->free_(cl);
                freed = TRUE;
                g_string_append(res, " freed");
                break;
            }
        }
        if (!freed && c->free_at_once) {
            api->free_(cl);
            freed = TRUE;
            g_string_append(res, " freed-at-once");
        }
        for (guint i = 0; i < c->nops; i++) {
            if (runs[i].out == NULL) break;
            wait_done(&runs[i].done);
        }
        g_string_append(res, " order:");
        for (guint i = 0; i < n_done; i++) g_string_append_printf(res, "%u", order[i]);
        for (guint i = 0; i < c->nops; i++) {
            if (runs[i].out == NULL) continue;
            g_string_append_printf(res, " {%u:op%u done=%d%s}", i, c->op[i], runs[i].done, runs[i].out->str);
            g_string_free(runs[i].out, TRUE);
            if (cancels[i] != NULL) g_object_unref(cancels[i]);
        }
        if (!freed) {
            /* the requests whose reply nobody waits for (a temporary file removed) */
            gint64 end = g_get_monotonic_time() + 20000;
            while (g_get_monotonic_time() < end) {
                if (!g_main_context_iteration(NULL, FALSE)) g_usleep(500);
            }
            g_string_append_printf(res, " state: open=%d ready=%d abc=%d xy=%d posix=%d", api->is_open(cl),
                                   api->is_ready(cl), api->has_ext(cl, "abc"), api->has_ext(cl, "xy"),
                                   api->has_ext(cl, "posix-rename@openssh.com"));
            log_error(res, api->error(cl));
            api->free_(cl);
        }
        for (int k = 0; k < 20; k++) g_main_context_iteration(NULL, FALSE);
    }
    if (conn != NULL) {
        g_io_stream_close(G_IO_STREAM(conn), NULL, NULL);
        g_object_unref(conn);
    }
    if (relay.thread != NULL) g_thread_join(relay.thread);
    if (server.thread != NULL) g_thread_join(server.thread);
    if (fake.thread != NULL) g_thread_join(fake.thread);
    while (g_main_context_iteration(NULL, FALSE)) {}
    if (g_chdir(tmp) != 0) g_error("chdir");
    g_string_append(res, " | tree:");
    log_tree(res, root, "");
    /* the temporary names of the writes, the same random draws on both sides */
    replace_all(res, root, "ROOT");
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    signal(SIGPIPE, SIG_IGN);
    umask(077); /* a replaced file keeps its mode only through FSETSTAT */
    guint rounds = (guint)atoi(argv[1]);
    GRand* r = g_rand_new_with_seed((guint32)atoi(argv[2]));
    tmp = g_dir_make_tmp("diff-sftp-client-XXXXXX", NULL);
    for (int side = 0; side < 2; side++) roots[side] = g_build_filename(tmp, side == 0 ? "c" : "rust", NULL);
    /* sftp_client_spawn(): a fake ssh that fails, saying why or not */
    gchar* says = g_build_filename(tmp, "fake-ssh-says", NULL);
    g_file_set_contents(says, "#!/bin/sh\nprintf '\\v  ssh: connect to host sftp-host: refused \\f\\v\\n' >&2\nsleep 0.3\nexit 255\n", -1, NULL);
    g_chmod(says, 0700);
    gchar* quiet = g_build_filename(tmp, "fake-ssh-quiet", NULL);
    g_file_set_contents(quiet, "#!/bin/sh\nexit 255\n", -1, NULL);
    g_chmod(quiet, 0700);
    gchar* mux = g_build_filename(tmp, "run-mux", NULL);
    g_mkdir_with_parents(mux, 0700);
    gchar* nomux = g_build_filename(tmp, "run-nomux", NULL);
    gchar* open_dir = g_build_filename(nomux, "lookinfiles", NULL);
    g_mkdir_with_parents(open_dir, 0700);
    g_chmod(open_dir, 0755);
    g_setenv("RUN_MUX", mux, TRUE);
    g_setenv("RUN_NOMUX", nomux, TRUE);

    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    for (guint round = 0; round < rounds; round++) {
        Choice c;
        pick(r, &c);
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            gint64 t0 = g_get_monotonic_time();
            run_side(side, &c, res[side]);
            if (g_getenv("DIFF_TIME") != NULL)
                g_printerr("round %u side %d: %" G_GINT64_FORMAT " ms\n", round, side,
                           (g_get_monotonic_time() - t0) / 1000);
        }
        comparisons++;
        if (verbose) g_print("%u:%s\n", round, res[0]->str);
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, res[0]->str, res[1]->str);
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
    }
    rm_rf(tmp);
    g_print("%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds,
            comparisons, differences);
    g_rand_free(r);
    return differences == 0 ? 0 : 1;
}

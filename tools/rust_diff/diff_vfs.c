/* Differential test of vfs (tools/rust_difftest.sh): the old C (c_vfs_*)
 * and the Rust (vfs_*) each get their own copy of a random tree (RA_root,
 * RB_root), mounted at the same local paths, and the same random calls;
 * results, errors, the cache (vfs_peek) and the whole trees after each
 * call must be the same, the root's name made "R_root". This program is
 * also the "ssh" both run: SFTP on its standard input and output
 * (tests/sftp_test_server.h) or the command line through sh; the master's
 * socket is a plain file. Both run in the same folder (the "home").
 *
 * usage: run <rounds> <seed> <empty dir> */
#include "core/vfs.h"
#include "core/ssh_process.h"
#include "../../tests/sftp_test_server.h"

#include <glib/gstdio.h>
#include <sys/time.h>

#define HOST "vfs-diff-host"

void c_vfs_mount(const gchar* local, const SshTarget* target, const gchar* remote_root);
void c_vfs_unmount(const gchar* local);
gboolean c_vfs_is_remote(const gchar* path);
void c_vfs_shutdown(void);
gchar* c_vfs_remote_path(const gchar* remote_root, const gchar* rel);
void c_vfs_entry_free(gpointer entry);
GPtrArray* c_vfs_list(const gchar* path, GCancellable* cancel, GError** error);
gboolean c_vfs_stat(const gchar* path, VfsEntry* e, GCancellable* cancel, GError** error);
gboolean c_vfs_exec(const gchar* path, const gchar* command, GBytes* input, GCancellable* cancel, gint* status,
                    GBytes** out, GError** error);
gchar* c_vfs_mount_of(const gchar* path);
gchar* c_vfs_remote_absolute(const gchar* path, GCancellable* cancel, GError** error);
GPtrArray* c_vfs_command_argv(const gchar* path, const gchar* command, GError** error);
SshProcess* c_vfs_spawn(const gchar* path, const gchar* command, GError** error);
gboolean c_vfs_peek(const gchar* path, VfsEntry* e);
GBytes* c_vfs_read(const gchar* path, guint64 max, guint64* size, GCancellable* cancel, GError** error);
gboolean c_vfs_file_get_contents(const gchar* path, guint64 max, gchar** contents, gsize* len, GError** error);
gboolean c_vfs_write(const gchar* path, GBytes* contents, guint32 mode, GError** error);
gboolean c_vfs_mkdir(const gchar* path, guint32 mode, GError** error);
gboolean c_vfs_mkdir_with_parents(const gchar* path, guint32 mode, GError** error);
gboolean c_vfs_remove(const gchar* path, GError** error);
gboolean c_vfs_delete_tree(const gchar* path, GError** error);
gboolean c_vfs_rename(const gchar* from, const gchar* to, gboolean replace, GError** error);
gboolean c_vfs_file_test(const gchar* path, GFileTest test);
GBytes* c_vfs_read_range(const gchar* path, guint64 offset, guint64 max, guint64* size, GCancellable* cancel,
                         GError** error);
gboolean c_vfs_error_is_connection(const GError* error);

typedef struct {
    const gchar* token; /* the root's name */
    void (*mount)(const gchar*, const SshTarget*, const gchar*);
    void (*unmount)(const gchar*);
    gboolean (*is_remote)(const gchar*);
    gchar* (*remote_path)(const gchar*, const gchar*);
    void (*entry_free)(gpointer);
    GPtrArray* (*list)(const gchar*, GCancellable*, GError**);
    gboolean (*stat)(const gchar*, VfsEntry*, GCancellable*, GError**);
    gboolean (*exec)(const gchar*, const gchar*, GBytes*, GCancellable*, gint*, GBytes**, GError**);
    gchar* (*mount_of)(const gchar*);
    gchar* (*remote_absolute)(const gchar*, GCancellable*, GError**);
    GPtrArray* (*command_argv)(const gchar*, const gchar*, GError**);
    SshProcess* (*spawn)(const gchar*, const gchar*, GError**);
    gboolean (*peek)(const gchar*, VfsEntry*);
    GBytes* (*read)(const gchar*, guint64, guint64*, GCancellable*, GError**);
    gboolean (*get_contents)(const gchar*, guint64, gchar**, gsize*, GError**);
    gboolean (*write)(const gchar*, GBytes*, guint32, GError**);
    gboolean (*mkdir)(const gchar*, guint32, GError**);
    gboolean (*mkdir_parents)(const gchar*, guint32, GError**);
    gboolean (*remove)(const gchar*, GError**);
    gboolean (*delete_tree)(const gchar*, GError**);
    gboolean (*rename)(const gchar*, const gchar*, gboolean, GError**);
    gboolean (*file_test)(const gchar*, GFileTest);
    GBytes* (*read_range)(const gchar*, guint64, guint64, guint64*, GCancellable*, GError**);
    gboolean (*error_is_connection)(const GError*);
} Impl;

static const Impl SIDES[2] = {
    { "RA_root", c_vfs_mount, c_vfs_unmount, c_vfs_is_remote, c_vfs_remote_path, c_vfs_entry_free, c_vfs_list,
      c_vfs_stat, c_vfs_exec, c_vfs_mount_of, c_vfs_remote_absolute, c_vfs_command_argv, c_vfs_spawn, c_vfs_peek,
      c_vfs_read, c_vfs_file_get_contents, c_vfs_write, c_vfs_mkdir, c_vfs_mkdir_with_parents, c_vfs_remove,
      c_vfs_delete_tree, c_vfs_rename, c_vfs_file_test, c_vfs_read_range, c_vfs_error_is_connection },
    { "RB_root", vfs_mount, vfs_unmount, vfs_is_remote, vfs_remote_path, vfs_entry_free, vfs_list, vfs_stat,
      vfs_exec, vfs_mount_of, vfs_remote_absolute, vfs_command_argv, vfs_spawn, vfs_peek, vfs_read,
      vfs_file_get_contents, vfs_write, vfs_mkdir, vfs_mkdir_with_parents, vfs_remove, vfs_delete_tree,
      vfs_rename, vfs_file_test, vfs_read_range, vfs_error_is_connection },
};

static gchar* base; /* the home folder, links resolved */
static guint64 comparisons, differences, calls[32];

/* ------------------------------------------------------------------------- */
/* Text of results, the root's name made R_root                              */
/* ------------------------------------------------------------------------- */

static void norm(GString* s, const gchar* token) {
    g_string_replace(s, token, "R_root", 0);
}

static void put_error(GString* s, GError* e) {
    if (e == NULL) {
        g_string_append(s, " noerror");
        return;
    }
    g_string_append_printf(s, " ERR %s %d [%s]", g_quark_to_string(e->domain), e->code, e->message);
    g_error_free(e);
}

static void put_bytes(GString* s, const void* data, gsize n) {
    g_string_append_printf(s, " %zu:", n);
    const guint8* d = data;
    for (gsize i = 0; i < n; i++) {
        if (d[i] >= 0x20 && d[i] < 0x7f && d[i] != '\\') {
            g_string_append_c(s, (gchar)d[i]);
        } else {
            g_string_append_printf(s, "\\%02x", d[i]);
        }
    }
}

static void put_gbytes(GString* s, GBytes* b) {
    if (b == NULL) {
        g_string_append(s, " nobytes");
        return;
    }
    gsize n = 0;
    const void* d = g_bytes_get_data(b, &n);
    put_bytes(s, d, n);
    g_bytes_unref(b);
}

static void put_entry(GString* s, const VfsEntry* e) {
    g_string_append_printf(s, " {%s d%d l%d m%" G_GINT64_FORMAT " s%" G_GINT64_FORMAT "}",
                           e->name != NULL ? e->name : "-", e->is_dir, e->is_link, e->mtime, e->size);
}

static gint by_name(gconstpointer a, gconstpointer b) {
    return strcmp((*(VfsEntry* const*)a)->name, (*(VfsEntry* const*)b)->name);
}

/* ------------------------------------------------------------------------- */
/* The trees                                                                 */
/* ------------------------------------------------------------------------- */

static gchar* side_root(int side) {
    return g_build_filename(base, SIDES[side].token, NULL);
}

/* Fixed times on everything below dir (writes come a few ms apart) */
static void fix_times(const gchar* dir) {
    GDir* d = g_dir_open(dir, 0, NULL);
    if (d == NULL) return;
    const gchar* name;
    while ((name = g_dir_read_name(d)) != NULL) {
        gchar* p = g_build_filename(dir, name, NULL);
        struct stat st;
        if (lstat(p, &st) == 0 && S_ISDIR(st.st_mode)) fix_times(p);
        struct timeval tv[2] = { { 1500000000 + (long)strlen(name) * 7919, 0 }, { 1600000000 + (long)strlen(name) * 104729, 0 } };
        lutimes(p, tv);
        g_free(p);
    }
    g_dir_close(d);
    struct timeval tv[2] = { { 1500000000, 0 }, { 1600000000, 0 } };
    lutimes(dir, tv);
}

static gint by_str(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

static void describe(GString* s, const gchar* dir, const gchar* rel) {
    GDir* d = g_dir_open(dir, 0, NULL);
    if (d == NULL) return;
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    const gchar* name;
    while ((name = g_dir_read_name(d)) != NULL) g_ptr_array_add(names, g_strdup(name));
    g_dir_close(d);
    g_ptr_array_sort(names, by_str);
    for (guint i = 0; i < names->len; i++) {
        const gchar* n = names->pdata[i];
        gchar* p = g_build_filename(dir, n, NULL);
        gchar* r = g_strconcat(rel, "/", n, NULL);
        struct stat st;
        if (lstat(p, &st) != 0) {
            g_string_append_printf(s, "%s gone\n", r);
        } else if (S_ISLNK(st.st_mode)) {
            gchar* t = g_file_read_link(p, NULL);
            g_string_append_printf(s, "%s -> %s\n", r, t);
            g_free(t);
        } else if (S_ISDIR(st.st_mode)) {
            g_string_append_printf(s, "%s/ %o\n", r, st.st_mode & 07777);
            describe(s, p, r);
        } else {
            gchar* c = NULL;
            gsize len = 0;
            g_file_get_contents(p, &c, &len, NULL);
            g_string_append_printf(s, "%s %o", r, st.st_mode & 07777);
            put_bytes(s, c, len);
            g_string_append_c(s, '\n');
            g_free(c);
        }
        g_free(p);
        g_free(r);
    }
    g_ptr_array_unref(names);
}

static const gchar* NAMES[] = { "a", "b.txt", "sub", "deep", "x y", "n\xc3\xa9", ".hid", "f1", "made", "zz" };

/* The same random tree in both roots */
static void build_tree(GRand* r) {
    for (int side = 0; side < 2; side++) {
        gchar* root = side_root(side);
        gchar* chmod_argv[] = { "chmod", "-R", "u+rwx", root, NULL };
        g_spawn_sync(NULL, chmod_argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL, NULL, NULL);
        gchar* argv[] = { "rm", "-rf", root, NULL };
        g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
        g_mkdir(root, 0755);
        gchar* sub = g_build_filename(root, "sub", NULL);
        gchar* deep = g_build_filename(root, "deep", NULL);
        g_mkdir(sub, 0755);
        g_mkdir(deep, 0755);
        g_free(sub);
        g_free(deep);
        g_free(root);
    }
    static const gchar* DIRS[] = { "", "", "sub", "deep", "deep/sub2" };
    gint n = g_rand_int_range(r, 0, 22);
    for (gint i = 0; i < n; i++) {
        const gchar* name = NAMES[g_rand_int_range(r, 0, G_N_ELEMENTS(NAMES))];
        const gchar* in = DIRS[g_rand_int_range(r, 0, G_N_ELEMENTS(DIRS))];
        gint kind = g_rand_int_range(r, 0, 6);
        gint len = g_rand_int_range(r, 0, 4000);
        gint mode = g_rand_boolean(r) ? 0644 : 0600;
        gchar* data = g_malloc(len + 1);
        for (gint k = 0; k < len; k++) data[k] = (gchar)g_rand_int_range(r, 0, 256);
        for (int side = 0; side < 2; side++) {
            gchar* root = side_root(side);
            gchar* p = g_build_filename(root, in, name, NULL);
            if (kind <= 1) {
                g_file_set_contents(p, data, len, NULL);
                g_chmod(p, mode);
            } else if (kind == 2) {
                g_mkdir(p, 0755);
            } else if (kind == 3) {
                symlink("sub", p); /* a folder when there is one */
            } else if (kind == 4) {
                symlink("/no/such/target", p);
            } else {
                symlink("b.txt", p);
            }
            g_free(p);
            g_free(root);
        }
        g_free(data);
    }
}

/* ------------------------------------------------------------------------- */
/* Calls                                                                     */
/* ------------------------------------------------------------------------- */

typedef struct {
    gint op;
    gchar* path;
    gchar* path2;
    gchar* text;
    guint64 n1, n2;
    guint32 mode;
    gint flag;
    gchar* data;
    gsize len;
    gboolean root_abs;
    gchar* host;
    gchar* user;
} Call;

static GPtrArray* existing; /* paths of RA_root, relative */

static void collect(const gchar* dir, const gchar* rel) {
    GDir* d = g_dir_open(dir, 0, NULL);
    if (d == NULL) return;
    const gchar* name;
    while ((name = g_dir_read_name(d)) != NULL) {
        gchar* p = g_build_filename(dir, name, NULL);
        gchar* r = rel[0] != '\0' ? g_strconcat(rel, "/", name, NULL) : g_strdup(name);
        if (g_file_test(p, G_FILE_TEST_IS_DIR) && !g_file_test(p, G_FILE_TEST_IS_SYMLINK)) collect(p, r);
        g_ptr_array_add(existing, r);
        g_free(p);
    }
    g_dir_close(d);
}

static gchar* random_path(GRand* r) {
    if (existing->len > 0 && g_rand_int_range(r, 0, 10) < 6) {
        const gchar* e = existing->pdata[g_rand_int_range(r, 0, existing->len)];
        if (g_rand_int_range(r, 0, 8) == 0) return g_strdup_printf("/virtual/m/%s/", e);
        if (g_rand_int_range(r, 0, 8) == 0) return g_strdup_printf("/virtual/m/%s/%s", e, NAMES[g_rand_int_range(r, 0, G_N_ELEMENTS(NAMES))]);
        return g_strdup_printf("/virtual/m/%s", e);
    }
    switch (g_rand_int_range(r, 0, 14)) {
    case 0: return g_strdup("/virtual/m");
    case 1: return g_strdup("/virtual/m/");
    case 2: return g_strdup("/virtual/mx");
    case 3: return g_strdup("/virtual");
    case 4: return g_strdup("/virtual/n/a");
    case 5: return g_strdup("/virtual/m/nest");
    case 6: return g_strdup(g_rand_boolean(r) ? NULL : "");
    default: break;
    }
    const gchar* a = NAMES[g_rand_int_range(r, 0, G_N_ELEMENTS(NAMES))];
    const gchar* b = NAMES[g_rand_int_range(r, 0, G_N_ELEMENTS(NAMES))];
    gint shape = g_rand_int_range(r, 0, 5);
    if (shape == 0) return g_strdup_printf("/virtual/m/%s/%s", a, b);
    if (shape == 1) return g_strdup_printf("/virtual/m//%s/", a);
    if (shape == 2) return g_strdup_printf("/virtual/m/nest/%s", a);
    return g_strdup_printf("/virtual/m/%s", a);
}

static const gchar* COMMANDS[] = { "ls -a | sort", "cat b.txt", "exit 3", "pwd -P", "printf 'a\\0b'", "cat",
                                   "mkdir -p made && echo x > made/f", "echo $((1+2)) >&2; echo out", "false",
                                   "cat no-such 2>&1" };

static const gchar* LOCAL_FILE = "local.txt";

static void run_call(int side, const Call* c, GString* s) {
    const Impl* v = &SIDES[side];
    GError* e = NULL;
    gchar* root = side_root(side);
    switch (c->op) {
    case 0: { /* list */
        GPtrArray* l = v->list(c->path, NULL, &e);
        if (l != NULL) {
            g_ptr_array_sort(l, by_name);
            for (guint i = 0; i < l->len; i++) put_entry(s, l->pdata[i]);
            g_ptr_array_unref(l);
        }
        put_error(s, e);
        break;
    }
    case 1: { /* stat */
        VfsEntry en = { .name = (gchar*)"x" };
        gboolean ok = v->stat(c->path, c->flag ? &en : NULL, NULL, &e);
        g_string_append_printf(s, " ok%d", ok);
        if (ok && c->flag) put_entry(s, &en);
        put_error(s, e);
        break;
    }
    case 2: { /* peek */
        VfsEntry en = { 0 };
        gboolean ok = v->peek(c->path, &en);
        g_string_append_printf(s, " ok%d", ok);
        if (ok) put_entry(s, &en);
        break;
    }
    case 3: { /* read_range */
        guint64 size = 77;
        GBytes* b = c->flag ? v->read(c->path, c->n2, &size, NULL, &e)
                            : v->read_range(c->path, c->n1, c->n2, c->n1 & 1 ? NULL : &size, NULL, &e);
        put_gbytes(s, b);
        g_string_append_printf(s, " size%" G_GUINT64_FORMAT, size);
        put_error(s, e);
        break;
    }
    case 4: { /* get_contents, local or remote */
        gchar* data = NULL;
        gsize len = 99;
        gboolean ok = v->get_contents(c->flag == 3 ? LOCAL_FILE : c->path, c->n2, &data, c->n1 & 1 ? NULL : &len, &e);
        g_string_append_printf(s, " ok%d len%zu", ok, len);
        if (ok) put_bytes(s, data, c->n1 & 1 ? strlen(data) : len);
        g_free(data);
        put_error(s, e);
        break;
    }
    case 5: { /* write */
        GBytes* b = c->flag ? NULL : g_bytes_new(c->data, c->len);
        gboolean ok = v->write(c->path, b, c->mode, &e);
        if (b != NULL) g_bytes_unref(b);
        g_string_append_printf(s, " ok%d", ok);
        put_error(s, e);
        break;
    }
    case 6:
        g_string_append_printf(s, " ok%d", v->mkdir(c->path, c->mode, &e));
        put_error(s, e);
        break;
    case 7:
        g_string_append_printf(s, " ok%d", v->mkdir_parents(c->path, c->mode, &e));
        put_error(s, e);
        break;
    case 8:
        g_string_append_printf(s, " ok%d", v->remove(c->path, &e));
        put_error(s, e);
        break;
    case 9:
        g_string_append_printf(s, " ok%d", v->delete_tree(c->path, &e));
        put_error(s, e);
        break;
    case 10:
        g_string_append_printf(s, " ok%d", v->rename(c->path, c->path2, c->flag, &e));
        put_error(s, e);
        break;
    case 11:
        g_string_append_printf(s, " %d", v->file_test(c->flag == 3 ? LOCAL_FILE : c->path, (GFileTest)c->n1));
        break;
    case 12: { /* exec */
        gint status = -7;
        GBytes* out = (GBytes*)1;
        GBytes* in = c->flag ? g_bytes_new(c->data, c->len) : NULL;
        gboolean ok = v->exec(c->path, c->text, in, NULL, &status, &out, &e);
        if (in != NULL) g_bytes_unref(in);
        g_string_append_printf(s, " ok%d st%d", ok, status);
        put_gbytes(s, out);
        put_error(s, e);
        break;
    }
    case 13: { /* remote_absolute */
        gchar* a = v->remote_absolute(c->path, NULL, &e);
        g_string_append_printf(s, " [%s]", a != NULL ? a : "null");
        g_free(a);
        put_error(s, e);
        break;
    }
    case 14: { /* command_argv */
        GPtrArray* a = v->command_argv(c->path, c->text, &e);
        for (guint i = 0; a != NULL && i < a->len; i++) g_string_append_printf(s, " |%s", (gchar*)a->pdata[i]);
        if (a != NULL) g_ptr_array_unref(a);
        put_error(s, e);
        break;
    }
    case 15: { /* spawn */
        SshProcess* p = v->spawn(c->path, c->text, &e);
        if (p != NULL) {
            g_output_stream_close(ssh_process_get_stdin(p), NULL, NULL);
            GOutputStream* mem = g_memory_output_stream_new_resizable();
            g_output_stream_splice(mem, ssh_process_get_stdout(p), G_OUTPUT_STREAM_SPLICE_CLOSE_TARGET, NULL, NULL);
            GBytes* b = g_memory_output_stream_steal_as_bytes(G_MEMORY_OUTPUT_STREAM(mem));
            g_object_unref(mem);
            g_string_append_printf(s, " st%d", ssh_process_wait(p));
            put_gbytes(s, b);
            ssh_process_free(p);
        }
        put_error(s, e);
        break;
    }
    case 16: { /* mount_of, is_remote */
        gchar* m = v->mount_of(c->path);
        g_string_append_printf(s, " [%s] %d", m != NULL ? m : "null", v->is_remote(c->path));
        g_free(m);
        break;
    }
    case 17: { /* remote_path */
        gchar* p = v->remote_path(c->path, c->path2);
        g_string_append_printf(s, " [%s]", p);
        g_free(p);
        break;
    }
    case 18: { /* error_is_connection */
        GError* err = c->flag ? g_error_new_literal(c->n1 & 1 ? G_IO_ERROR : G_FILE_ERROR, (gint)c->n2, "x") : NULL;
        g_string_append_printf(s, " %d", v->error_is_connection(err));
        if (err != NULL) g_error_free(err);
        break;
    }
    default: { /* (re)mount, unmount */
        if (c->flag == 0) {
            v->unmount(c->path);
            g_string_append(s, " unmounted");
            break;
        }
        gchar* rr = c->root_abs ? g_strconcat(root, c->text, NULL) : g_strconcat("~/", v->token, c->text, NULL);
        if (c->flag == 2) { /* relative without "~/" */
            g_free(rr);
            rr = g_strconcat(v->token, c->text, NULL);
        }
        SshTarget t = { .host = c->host, .user = c->user, .port = (gint)(c->n1 % 3 == 2 ? 2222 : 0) };
        v->mount(c->path, c->host == NULL ? NULL : &t, rr);
        g_string_append(s, " mounted");
        g_free(rr);
        break;
    }
    }
    g_free(root);
    norm(s, v->token);
}

static void call_free(Call* c) {
    g_free(c->path);
    g_free(c->path2);
    g_free(c->text);
    g_free(c->data);
    g_free(c->host);
    g_free(c->user);
}

static void random_call(GRand* r, Call* c) {
    memset(c, 0, sizeof *c);
    c->op = g_rand_int_range(r, 0, 21);
    c->path = random_path(r);
    c->path2 = random_path(r);
    c->flag = g_rand_int_range(r, 0, 4);
    c->n1 = g_rand_int_range(r, 0, 5000);
    static const guint64 MAXES[] = { 0, 1, 10, 100, 4096, 5000, G_MAXUINT64, G_MAXUINT64 - 1 };
    c->n2 = MAXES[g_rand_int_range(r, 0, G_N_ELEMENTS(MAXES))];
    static const guint32 MODES[] = { 0644, 0600, 0755, 0700 };
    c->mode = MODES[g_rand_int_range(r, 0, G_N_ELEMENTS(MODES))];
    c->len = g_rand_int_range(r, 0, 3000);
    c->data = g_malloc(c->len + 1);
    for (gsize k = 0; k < c->len; k++) c->data[k] = (gchar)g_rand_int_range(r, 0, 256);
    c->text = g_strdup(COMMANDS[g_rand_int_range(r, 0, G_N_ELEMENTS(COMMANDS))]);
    if ((c->op == 12 || c->op == 13 || c->op == 15) && g_rand_boolean(r)) {
        static const gchar* D[] = { "/virtual/m", "/virtual/m/sub", "/virtual/m/deep/", "/virtual/m/nest" };
        g_free(c->path);
        c->path = g_strdup(D[g_rand_int_range(r, 0, G_N_ELEMENTS(D))]);
    }
    if (c->op == 11) c->n1 = g_rand_int_range(r, 0, 32); /* GFileTest bits */
    if (c->op == 18) c->n2 = g_rand_int_range(r, 0, 50); /* error codes */
    if (c->op == 17) { /* random roots and paths */
        static const gchar* P[] = { "~", "~/", "~/proj", "~/proj/", "/", "/srv/", "/srv", "", "a/b", "//x", "~x", NULL };
        g_free(c->path);
        g_free(c->path2);
        c->path = g_strdup(P[g_rand_int_range(r, 0, G_N_ELEMENTS(P))]);
        c->path2 = g_strdup(P[g_rand_int_range(r, 0, G_N_ELEMENTS(P))]);
    }
    if (c->op >= 19) { /* mounts */
        static const gchar* L[] = { "/virtual/m", "/virtual/m/", "/virtual/m//", "/virtual/m/nest", "/virtual/n",
                                    NULL };
        static const gchar* SUB[] = { "", "/", "/sub", "/deep", "//" };
        g_free(c->path);
        c->path = g_strdup(L[g_rand_int_range(r, 0, G_N_ELEMENTS(L))]);
        c->flag = g_rand_int_range(r, 0, 3);
        g_free(c->text);
        c->text = g_strdup(SUB[g_rand_int_range(r, 0, G_N_ELEMENTS(SUB))]);
        c->root_abs = g_rand_boolean(r);
        gint h = g_rand_int_range(r, 0, 8);
        c->host = h == 0 ? NULL : g_strdup(h == 1 ? "vfs-no-master" : HOST);
        c->user = g_rand_int_range(r, 0, 6) == 0 ? g_strdup("someone") : NULL;
    }
}

static const gchar* OP_NAMES[] = { "list", "stat", "peek", "read", "get_contents", "write", "mkdir",
                                   "mkdir_parents", "remove", "delete_tree", "rename", "file_test", "exec",
                                   "remote_absolute", "command_argv", "spawn", "mount_of", "remote_path",
                                   "error_is_connection", "mount", "mount" };

static void compare(const gchar* what, guint round, GString* a, GString* b) {
    comparisons++;
    if (g_getenv("DIFF_VERBOSE") != NULL && strncmp(what, "tree", 4) != 0) g_print("%s =>%.300s\n", what, a->str);
    if (strcmp(a->str, b->str) == 0) return;
    differences++;
    g_print("DIFF round %u %s\n  C:    %.3000s\n  Rust: %.3000s\n", round, what, a->str, b->str);
}

static void one_round(GRand* r, guint round) {
    build_tree(r);
    for (int side = 0; side < 2; side++) {
        gchar* root = side_root(side);
        fix_times(root);
        g_free(root);
    }
    /* The usual mount, sometimes a nested one */
    for (int side = 0; side < 2; side++) {
        const SshTarget t = { .host = HOST };
        gchar* rr = g_strconcat("~/", SIDES[side].token, NULL);
        SIDES[side].mount("/virtual/m", &t, rr);
        g_free(rr);
        const SshTarget n = { .host = "vfs-no-master" };
        SIDES[side].mount("/virtual/n", &n, "~");
    }
    if (g_rand_int_range(r, 0, 3) == 0) {
        for (int side = 0; side < 2; side++) {
            const SshTarget t = { .host = HOST };
            gchar* rr = g_strconcat("~/", SIDES[side].token, "/deep", NULL);
            SIDES[side].mount("/virtual/m/nest", &t, rr);
            g_free(rr);
        }
    } else {
        for (int side = 0; side < 2; side++) SIDES[side].unmount("/virtual/m/nest");
    }
    gint ncalls = g_rand_int_range(r, 4, 16);
    for (gint i = 0; i < ncalls; i++) {
        if (existing != NULL) g_ptr_array_unref(existing);
        existing = g_ptr_array_new_with_free_func(g_free);
        gchar* ra = side_root(0);
        collect(ra, "");
        g_free(ra);
        Call c;
        random_call(r, &c);
        calls[c.op]++;
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            run_call(side, &c, res[side]);
        }
        gchar* what = g_strdup_printf("%s(%s, %s)", OP_NAMES[c.op], c.path ? c.path : "NULL",
                                      c.path2 ? c.path2 : "NULL");
        compare(what, round, res[0], res[1]);
        for (int side = 0; side < 2; side++) {
            gchar* root = side_root(side);
            fix_times(root);
            g_string_truncate(res[side], 0);
            describe(res[side], root, "");
            g_free(root);
        }
        gchar* tw = g_strconcat("tree after ", what, NULL);
        compare(tw, round, res[0], res[1]);
        g_free(tw);
        g_free(what);
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
        call_free(&c);
    }
}

/* Called as ssh: the host is in its arguments */
static gboolean is_ssh_call(int argc, char** argv) {
    for (int i = 1; i < argc - 1; i++) {
        if (strstr(argv[i], HOST) != NULL || strstr(argv[i], "vfs-no-master") != NULL) return TRUE;
    }
    return FALSE;
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        if (strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0) {
            Server s = { .fd = 0, .out_fd = 1 };
            server_main(&s);
            return 0;
        }
        execl("/bin/sh", "sh", "-c", argv[argc - 1], (char*)NULL);
        return 127;
    }
    if (argc < 4) {
        g_printerr("usage: run <rounds> <seed> <empty dir>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    GRand* r = g_rand_new_with_seed((guint32)atoi(argv[2]));
    g_mkdir_with_parents(argv[3], 0755);
    gchar* resolved = realpath(argv[3], NULL);
    base = g_strdup(resolved);
    free(resolved);
    gchar* program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE); /* the ssh program */
    gchar* runtime = g_build_filename(base, "run", NULL);
    g_mkdir(runtime, 0700);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE);
    g_setenv("XDG_CACHE_HOME", runtime, TRUE);
    gchar* home = g_build_filename(base, "home", NULL);
    g_mkdir(home, 0755);
    g_setenv("HOME", home, TRUE);
    g_assert(g_chdir(home) == 0);
    g_free(base);
    base = home;
    const SshTarget t = { .host = HOST };
    gchar* sock = ssh_session_control_path(&t);
    g_assert(sock != NULL && g_file_set_contents(sock, "", 0, NULL));
    g_file_set_contents(LOCAL_FILE, "local\0file", 10, NULL);
    for (guint round = 0; round < rounds; round++) one_round(r, round);
    c_vfs_shutdown();
    vfs_shutdown();
    g_print("calls:");
    for (guint i = 0; i < G_N_ELEMENTS(OP_NAMES) - 1; i++) g_print(" %s %" G_GUINT64_FORMAT, OP_NAMES[i], calls[i]);
    g_print("\n%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds,
            comparisons, differences);
    g_free(sock);
    g_free(program);
    g_free(runtime);
    g_rand_free(r);
    return differences == 0 ? 0 : 1;
}

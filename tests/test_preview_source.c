/* Unit tests for preview_source (src/preview/preview_source.h): local files,
 * and remote ones through a mount whose "ssh" run is this test program
 * again, serving SFTP over a temporary folder (tests/sftp_test_server.h, as
 * test_vfs.c). */
#include "core/app_types.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "preview/preview_source.h"
#include "sftp_test_server.h"

#include <glib/gstdio.h>
#include <string.h>
#include <unistd.h>
#include <utime.h>

static gchar* root;
static gchar* runtime;

static const SshTarget TARGET = { .host = "preview-source-host" };

/* Called as ssh: "... -s <destination> sftp" */
static gboolean is_ssh_call(int argc, char** argv) {
    return argc >= 3 && strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0;
}

/* The master connection taken as open: its socket path exists */
static gchar* fake_master(void) {
    gchar* sock = ssh_session_control_path(&TARGET);
    if (sock != NULL) g_assert_true(g_file_set_contents(sock, "", 0, NULL));
    return sock;
}

static gchar* make_file(const gchar* name, gsize len, gint64 mtime) {
    gchar* path = g_build_filename(root, name, NULL);
    gchar* body = g_malloc(len + 1);
    for (gsize i = 0; i < len; i++) body[i] = (gchar)('a' + i % 26);
    g_assert_true(g_file_set_contents(path, body, (gssize)len, NULL));
    g_free(body);
    struct utimbuf t = { .actime = (time_t)mtime, .modtime = (time_t)mtime };
    g_assert_cmpint(utime(path, &t), ==, 0);
    return path;
}

/* All the bytes of src, read n at a time */
static GByteArray* read_all(PreviewSource* src, gsize n) {
    GByteArray* out = g_byte_array_new();
    guint8* buf = g_malloc(n + 1);
    gsize got;
    while ((got = preview_source_read(src, buf, n)) > 0) g_byte_array_append(out, buf, (guint)got);
    g_assert_cmpuint(preview_source_read(src, buf, n), ==, 0); /* still the end */
    g_free(buf);
    return out;
}

static void test_local(void) {
    gchar* path = make_file("local.txt", 100000, 1700000000);
    FileStamp st = { 0 };
    g_assert_true(preview_source_stamp(path, &st));
    g_assert_cmpint(st.size, ==, 100000);
    g_assert_cmpint(st.mtime_ns, ==, G_GINT64_CONSTANT(1700000000) * 1000000000);
    g_assert_cmpuint(st.inode, !=, 0);
    /* A local file is read to its end, head or not */
    for (gint head = 0; head < 2; head++) {
        PreviewSource* src = preview_source_open(path, head, NULL);
        g_assert_nonnull(src);
        GByteArray* all = read_all(src, 7000);
        g_assert_cmpuint(all->len, ==, 100000);
        g_assert_cmpint(all->data[99999], ==, 'a' + 99999 % 26);
        g_byte_array_unref(all);
        preview_source_close(src);
    }
    /* Not a file to copy or to open as a picture */
    g_assert_null(preview_source_local(path, FALSE, NULL, NULL));
    gchar* same = preview_source_image_file(path);
    g_assert_cmpstr(same, ==, path);
    g_free(same);
    g_assert_null(preview_source_image_file(root)); /* a folder */
    gchar* missing = g_build_filename(root, "missing", NULL);
    g_assert_false(preview_source_stamp(missing, &st));
    g_assert_null(preview_source_open(missing, TRUE, NULL));
    g_assert_null(preview_source_image_file(missing));
    g_free(missing);
    /* NULL */
    g_assert_null(preview_source_open(NULL, TRUE, NULL));
    g_assert_null(preview_source_image_file(NULL));
    g_assert_null(preview_source_local(NULL, TRUE, NULL, NULL));
    preview_source_close(NULL);
    g_free(path);
}

static void test_remote(void) {
    gchar* sock = fake_master();
    if (sock == NULL) {
        g_test_skip("no multiplexing here");
        return;
    }
    gchar* path = make_file("remote.bin", 100000, 1700000005);
    vfs_mount("/virtual/ps", &TARGET, root);
    const gchar* rpath = "/virtual/ps/remote.bin";

    FileStamp st = { 7, 7, 7 };
    g_assert_true(preview_source_stamp(rpath, &st));
    g_assert_cmpint(st.size, ==, 100000);
    g_assert_cmpint(st.mtime_ns, ==, G_GINT64_CONSTANT(1700000005) * 1000000000);
    g_assert_cmpuint(st.inode, ==, 0);

    /* head: its first PREVIEW_BYTES only; else all of it */
    PreviewSource* src = preview_source_open(rpath, TRUE, NULL);
    g_assert_nonnull(src);
    GByteArray* part = read_all(src, 3000);
    g_assert_cmpuint(part->len, ==, PREVIEW_BYTES);
    g_byte_array_unref(part);
    preview_source_close(src);
    src = preview_source_open(rpath, FALSE, NULL);
    /* Read at once: a read gets all it asks for while there is enough */
    guint8* first = g_malloc(70000);
    g_assert_cmpuint(preview_source_read(src, first, 70000), ==, 70000);
    g_assert_cmpint(first[69999], ==, 'a' + 69999 % 26);
    g_free(first);
    GByteArray* all = read_all(src, 65537);
    g_assert_cmpuint(all->len, ==, 30000);
    g_assert_cmpint(all->data[0], ==, 'a' + 70000 % 26);
    g_byte_array_unref(all);
    /* A read of 0 bytes reads nothing */
    g_assert_cmpuint(preview_source_read(src, NULL, 0), ==, 0);
    preview_source_close(src);

    /* A copy in the cache, with the same bytes */
    GError* error = NULL;
    gchar* copy = preview_source_local(rpath, FALSE, NULL, &error);
    g_assert_no_error(error);
    g_assert_nonnull(copy);
    g_assert_true(g_str_has_prefix(copy, runtime));
    gchar* data = NULL;
    gsize len = 0;
    g_assert_true(g_file_get_contents(copy, &data, &len, NULL));
    g_assert_cmpuint(len, ==, 100000);
    g_free(data);
    g_free(copy);

    /* A picture: none on the thread owning the main context (no wait for
     * the network there), a copy elsewhere */
    g_assert_true(g_main_context_acquire(NULL));
    g_assert_null(preview_source_image_file(rpath));
    g_main_context_release(NULL);
    copy = preview_source_image_file(rpath);
    g_assert_nonnull(copy);
    g_assert_true(g_str_has_prefix(copy, runtime));
    g_free(copy);

    /* A folder, a missing file: no copy, an error saying why */
    copy = preview_source_local("/virtual/ps", TRUE, NULL, &error);
    g_assert_null(copy);
    g_assert_error(error, G_IO_ERROR, G_IO_ERROR_IS_DIRECTORY);
    g_clear_error(&error);
    copy = preview_source_local("/virtual/ps/missing", FALSE, NULL, &error);
    g_assert_null(copy);
    g_assert_nonnull(error);
    g_clear_error(&error);
    g_assert_false(preview_source_stamp("/virtual/ps/missing", &st));
    g_assert_null(preview_source_open("/virtual/ps/missing", FALSE, NULL));

    /* The copy limits: 16 MB for a picture, 64 MB, 512 MB for a player */
    gchar* big = g_build_filename(root, "big.bin", NULL);
    FILE* f = fopen(big, "wb");
    g_assert_nonnull(f);
    g_assert_cmpint(ftruncate(fileno(f), (64 << 20) + 1), ==, 0);
    fclose(f);
    g_assert_null(preview_source_image_file("/virtual/ps/big.bin"));
    copy = preview_source_local("/virtual/ps/big.bin", FALSE, NULL, &error);
    g_assert_null(copy);
    g_assert_error(error, G_IO_ERROR, G_IO_ERROR_NO_SPACE);
    g_clear_error(&error);
    copy = preview_source_local("/virtual/ps/big.bin", TRUE, NULL, &error);
    g_assert_no_error(error);
    g_assert_nonnull(copy);
    g_free(copy);
    g_assert_cmpint(truncate(big, (512 << 20) + 1), ==, 0);
    copy = preview_source_local("/virtual/ps/big.bin", TRUE, NULL, &error);
    g_assert_null(copy);
    g_assert_error(error, G_IO_ERROR, G_IO_ERROR_NO_SPACE);
    g_clear_error(&error);
    g_unlink(big);
    g_free(big);

    /* No session: nothing, never the local file */
    g_unlink(sock);
    vfs_unmount("/virtual/ps");
    vfs_mount("/virtual/ps", &TARGET, root);
    g_assert_false(preview_source_stamp(rpath, &st));
    g_assert_null(preview_source_open(rpath, TRUE, NULL));
    vfs_unmount("/virtual/ps");
    g_free(path);
    g_free(sock);
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        Server s = { .fd = 0, .out_fd = 1 };
        server_main(&s);
        return 0;
    }
    g_test_init(&argc, &argv, NULL);
    gchar* program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program);
    runtime = g_dir_make_tmp("preview-source-run-XXXXXX", NULL);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE); /* the sockets' folder */
    g_setenv("XDG_CACHE_HOME", runtime, TRUE);   /* the copies' */
    root = g_dir_make_tmp("preview-source-XXXXXX", NULL);
    g_test_add_func("/preview_source/local", test_local);
    g_test_add_func("/preview_source/remote", test_remote);
    int status = g_test_run();
    vfs_shutdown();
    const gchar* rm_argv[] = { "rm", "-rf", root, runtime, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(root);
    g_free(runtime);
    g_free(program);
    return status;
}

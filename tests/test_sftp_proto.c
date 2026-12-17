/* Unit tests for src/core/sftp_proto.c: packets written as SFTP v3 bytes,
 * read back, reads past the end, attributes with extended pairs, the
 * errors of status replies. */
#include "core/sftp_proto.h"

#include <string.h>

static void test_write(void) {
    GByteArray* b = sftp_packet_begin(SFTP_OPEN);
    sftp_put_u32(b, 0x01020304);
    sftp_put_u64(b, G_GUINT64_CONSTANT(0x0a0b0c0d0e0f1011));
    sftp_put_str(b, "ab");
    sftp_put_str(b, NULL);
    SftpAttrs a = { SFTP_ATTR_PERMISSIONS | SFTP_ATTR_EXTENDED, 0, 0, 0, 0644, 0, 0 };
    sftp_put_attrs(b, &a);
    sftp_put_attrs(b, NULL);
    GBytes* bytes = sftp_packet_finish(b);
    static const guint8 want[] = { 0, 0, 0, 35, SFTP_OPEN, 1, 2, 3, 4, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x11,
                                   0, 0, 0, 2, 'a', 'b', 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0x01, 0xa4, 0, 0, 0, 0 };
    gsize n = 0;
    const guint8* p = g_bytes_get_data(bytes, &n);
    g_assert_cmpmem(p, n, want, sizeof want);
    g_bytes_unref(bytes);
}

static void test_read(void) {
    static const guint8 data[] = { 7, 0, 0, 0, 3, 'h', 0xff, 'i', 0, 0, 0, 1, 0, 0, 0, 2 };
    SftpReader r;
    sftp_reader_init(&r, data, sizeof data);
    guint8 u8 = 0;
    g_assert_true(sftp_get_u8(&r, &u8));
    g_assert_cmpuint(u8, ==, 7);
    gchar* s = sftp_get_str(&r);
    g_assert_cmpstr(s, ==, "h\357\277\275i"); /* the invalid byte replaced */
    g_free(s);
    guint64 v = 0;
    g_assert_true(sftp_get_u64(&r, &v));
    g_assert_cmpuint(v, ==, G_GUINT64_CONSTANT(0x100000002));
    guint32 x = 0;
    g_assert_false(sftp_get_u32(&r, &x)); /* past the end */
    g_assert_false(r.ok);
    sftp_reader_init(&r, data, sizeof data);
    const guint8* d = NULL;
    guint32 len = 0;
    g_assert_false(sftp_get_data(&r, &d, &len)); /* 0x07000000 bytes */
    g_assert_false(sftp_get_u8(&r, &u8));        /* later reads fail too */
    sftp_reader_init(&r, NULL, 10);
    g_assert_cmpuint(r.left, ==, 0);
}

static void test_attrs(void) {
    GByteArray* b = g_byte_array_new();
    sftp_put_u32(b, SFTP_ATTR_SIZE | SFTP_ATTR_PERMISSIONS | SFTP_ATTR_EXTENDED);
    sftp_put_u64(b, 42);
    sftp_put_u32(b, SFTP_S_IFDIR | 0755);
    sftp_put_u32(b, 2); /* two extended pairs */
    for (gint i = 0; i < 4; i++) sftp_put_str(b, "x");
    sftp_put_u32(b, 99);
    SftpReader r;
    sftp_reader_init(&r, b->data, b->len);
    SftpAttrs a;
    g_assert_true(sftp_get_attrs(&r, &a));
    g_assert_cmpuint(a.flags, ==, SFTP_ATTR_SIZE | SFTP_ATTR_PERMISSIONS);
    g_assert_cmpuint(a.size, ==, 42);
    g_assert_true(sftp_attrs_is_dir(&a));
    g_assert_false(sftp_attrs_is_reg(&a));
    guint32 next = 0;
    g_assert_true(sftp_get_u32(&r, &next));
    g_assert_cmpuint(next, ==, 99);
    a.flags = 0;
    g_assert_false(sftp_attrs_is_dir(&a)); /* no permissions */
    g_byte_array_unref(b);
}

static void test_status(void) {
    GError* e = sftp_status_error(SFTP_NO_SUCH_FILE, "gone");
    g_assert_error(e, G_IO_ERROR, G_IO_ERROR_NOT_FOUND);
    g_assert_cmpstr(e->message, ==, "no such file or folder");
    g_error_free(e);
    e = sftp_status_error(SFTP_FAILURE, "disk full");
    g_assert_error(e, G_IO_ERROR, G_IO_ERROR_FAILED);
    g_assert_cmpstr(e->message, ==, "disk full");
    g_error_free(e);
    e = sftp_status_error(SFTP_EOF, "eof");
    g_assert_cmpstr(e->message, ==, "end of file");
    g_error_free(e);
    e = sftp_status_error(SFTP_CONNECTION_LOST, NULL);
    g_assert_error(e, G_IO_ERROR, G_IO_ERROR_CONNECTION_CLOSED);
    g_error_free(e);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/sftp_proto/write", test_write);
    g_test_add_func("/sftp_proto/read", test_read);
    g_test_add_func("/sftp_proto/attrs", test_attrs);
    g_test_add_func("/sftp_proto/status", test_status);
    return g_test_run();
}

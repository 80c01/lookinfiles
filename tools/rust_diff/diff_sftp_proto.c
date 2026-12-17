/* Differential test of sftp_proto (tools/rust_difftest.sh src/core/sftp_proto.c):
 * the old C (c_sftp_*) and the Rust (sftp_*) on the same random inputs:
 * attributes of every flag combination (the extended bit too) and type
 * bits; packets of every type with random sequences of u32, u64, data
 * (empty, NULL with 0 length, binary), strings (NULL, "", UTF-8) and
 * attributes (NULL too), finished into bytes; readers over random bytes
 * and over well-formed packets, cut short, NULL data, with random sequences
 * of gets (u8, u32, u64, data, str of invalid UTF-8, attrs with extended
 * pairs, counts past the end) after which the state (offset, left, ok)
 * and every value must match; status errors of every code and out of
 * range, with NULL, empty and real messages (domain, code, text).
 *
 * usage: run <rounds> <seed> */
#include "core/sftp_proto.h"

#include <string.h>

gboolean c_sftp_attrs_is_dir(const SftpAttrs* a);
gboolean c_sftp_attrs_is_reg(const SftpAttrs* a);
gboolean c_sftp_attrs_is_link(const SftpAttrs* a);
GByteArray* c_sftp_packet_begin(guint8 type);
void c_sftp_put_u32(GByteArray* b, guint32 v);
void c_sftp_put_u64(GByteArray* b, guint64 v);
void c_sftp_put_data(GByteArray* b, const void* data, gsize len);
void c_sftp_put_str(GByteArray* b, const gchar* s);
void c_sftp_put_attrs(GByteArray* b, const SftpAttrs* a);
GBytes* c_sftp_packet_finish(GByteArray* b);
void c_sftp_reader_init(SftpReader* r, const void* data, gsize len);
gboolean c_sftp_get_u8(SftpReader* r, guint8* v);
gboolean c_sftp_get_u32(SftpReader* r, guint32* v);
gboolean c_sftp_get_u64(SftpReader* r, guint64* v);
gboolean c_sftp_get_data(SftpReader* r, const guint8** data, guint32* len);
gchar* c_sftp_get_str(SftpReader* r);
gboolean c_sftp_get_attrs(SftpReader* r, SftpAttrs* a);
GError* c_sftp_status_error(guint32 code, const gchar* message);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 20) g_print("DIFF %s round %u\n  C:    %s\n  Rust: %s\n", what, round, c, r);
    }
}

static void same_free(const gchar* what, guint round, gchar* c, gchar* r) {
    same(what, round, c, r);
    g_free(c);
    g_free(r);
}

static gchar* hex(const guint8* p, gsize n) {
    GString* s = g_string_new(NULL);
    for (gsize i = 0; i < n; i++) g_string_append_printf(s, "%02x", p[i]);
    return g_string_free(s, FALSE);
}

static guint32 random_u32(void) {
    switch (pick(5)) {
    case 0: return 0;
    case 1: return (guint32)pick(300);
    case 2: return G_MAXUINT32 - (guint32)pick(3);
    default: return g_rand_int(rnd);
    }
}

static guint64 random_u64(void) {
    return pick(4) == 0 ? G_MAXUINT64 - (guint64)pick(3) : ((guint64)random_u32() << 32) | random_u32();
}

static SftpAttrs random_attrs(void) {
    static const guint32 types[] = { SFTP_S_IFDIR, SFTP_S_IFREG, SFTP_S_IFLNK, 0010000u, 0060000u, 0 };
    SftpAttrs a;
    a.flags = (guint32)pick(16) | (pick(3) == 0 ? SFTP_ATTR_EXTENDED : 0) | (pick(8) == 0 ? (guint32)pick(256) << 4 : 0);
    a.size = random_u64();
    a.uid = random_u32();
    a.gid = random_u32();
    a.permissions = pick(5) == 0 ? random_u32() : types[pick(G_N_ELEMENTS(types))] | (guint32)pick(07777);
    a.atime = random_u32();
    a.mtime = random_u32();
    return a;
}

static gchar* attrs_text(const SftpAttrs* a) {
    return g_strdup_printf("%x %" G_GUINT64_FORMAT " %u %u %o %u %u", a->flags, a->size, a->uid, a->gid, a->permissions, a->atime, a->mtime);
}

static const gchar* strs[] = { NULL, "", "a", "/home/user/file.txt", "été ☃", "Success", "x\ty" };

/* Writes the same random packet with both, returns the C one */
static GBytes* random_packet(guint round) {
    guint8 type = pick(4) == 0 ? (guint8)g_rand_int(rnd) : (guint8)(pick(2) == 0 ? pick(21) : 101 + pick(5));
    GByteArray* a = c_sftp_packet_begin(type);
    GByteArray* b = sftp_packet_begin(type);
    for (gint i = pick(12); i > 0; i--) {
        switch (pick(5)) {
        case 0: {
            guint32 v = random_u32();
            c_sftp_put_u32(a, v);
            sftp_put_u32(b, v);
            break;
        }
        case 1: {
            guint64 v = random_u64();
            c_sftp_put_u64(a, v);
            sftp_put_u64(b, v);
            break;
        }
        case 2: {
            guint8 buf[300];
            gsize n = (gsize)pick(300);
            for (gsize k = 0; k < n; k++) buf[k] = (guint8)g_rand_int(rnd);
            const void* d = n == 0 && pick(2) == 0 ? NULL : buf;
            c_sftp_put_data(a, d, n);
            sftp_put_data(b, d, n);
            break;
        }
        case 3: {
            const gchar* s = strs[pick(G_N_ELEMENTS(strs))];
            c_sftp_put_str(a, s);
            sftp_put_str(b, s);
            break;
        }
        default: {
            SftpAttrs at = random_attrs();
            const SftpAttrs* p = pick(6) == 0 ? NULL : &at;
            c_sftp_put_attrs(a, p);
            sftp_put_attrs(b, p);
            break;
        }
        }
    }
    same_free("packet_open", round, hex(a->data, a->len), hex(b->data, b->len));
    GBytes* ca = c_sftp_packet_finish(a);
    GBytes* cb = sftp_packet_finish(b);
    gsize na = 0, nb = 0;
    const guint8* pa = g_bytes_get_data(ca, &na);
    const guint8* pb = g_bytes_get_data(cb, &nb);
    same_free("packet", round, hex(pa, na), hex(pb, nb));
    g_bytes_unref(cb);
    return ca;
}

static void read_both(guint round, const guint8* data, gsize len) {
    SftpReader ra, rb;
    memset(&ra, 0x5a, sizeof ra);
    memset(&rb, 0x5a, sizeof rb);
    c_sftp_reader_init(&ra, data, len);
    sftp_reader_init(&rb, data, len);
    GString* sa = g_string_new(NULL);
    GString* sb = g_string_new(NULL);
    for (gint i = pick(16); i >= 0; i--) {
        gint op = pick(7);
        gboolean oka = FALSE, okb = FALSE;
        switch (op) {
        case 0: {
            guint8 x = 7, y = 7;
            oka = c_sftp_get_u8(&ra, &x);
            okb = sftp_get_u8(&rb, &y);
            g_string_append_printf(sa, " u8:%u", x);
            g_string_append_printf(sb, " u8:%u", y);
            break;
        }
        case 1: {
            guint32 x = 7, y = 7;
            oka = c_sftp_get_u32(&ra, &x);
            okb = sftp_get_u32(&rb, &y);
            g_string_append_printf(sa, " u32:%u", x);
            g_string_append_printf(sb, " u32:%u", y);
            break;
        }
        case 2: {
            guint64 x = 7, y = 7;
            oka = c_sftp_get_u64(&ra, &x);
            okb = sftp_get_u64(&rb, &y);
            g_string_append_printf(sa, " u64:%" G_GUINT64_FORMAT, x);
            g_string_append_printf(sb, " u64:%" G_GUINT64_FORMAT, y);
            break;
        }
        case 3: {
            const guint8 *x = (const guint8*)"?", *y = (const guint8*)"?";
            guint32 nx = 7, ny = 7;
            oka = c_sftp_get_data(&ra, &x, &nx);
            okb = sftp_get_data(&rb, &y, &ny);
            g_string_append_printf(sa, " data:%td/%u", x == (const guint8*)"?" ? -1 : x - data, nx);
            g_string_append_printf(sb, " data:%td/%u", y == (const guint8*)"?" ? -1 : y - data, ny);
            break;
        }
        case 4: {
            gchar* x = c_sftp_get_str(&ra);
            gchar* y = sftp_get_str(&rb);
            oka = x != NULL, okb = y != NULL;
            g_string_append_printf(sa, " str:%s", x != NULL ? x : "NULL");
            g_string_append_printf(sb, " str:%s", y != NULL ? y : "NULL");
            g_free(x);
            g_free(y);
            break;
        }
        default: {
            SftpAttrs x, y;
            memset(&x, 0x33, sizeof x);
            memset(&y, 0x33, sizeof y);
            oka = c_sftp_get_attrs(&ra, &x);
            okb = sftp_get_attrs(&rb, &y);
            gchar* tx = attrs_text(&x);
            gchar* ty = attrs_text(&y);
            g_string_append_printf(sa, " attrs:%s", tx);
            g_string_append_printf(sb, " attrs:%s", ty);
            g_free(tx);
            g_free(ty);
            break;
        }
        }
        g_string_append_printf(sa, "=%d [%td %zu %d]", oka, ra.p - (const guint8*)data, ra.left, ra.ok);
        g_string_append_printf(sb, "=%d [%td %zu %d]", okb, rb.p - (const guint8*)data, rb.left, rb.ok);
    }
    same("reader", round, sa->str, sb->str);
    g_string_free(sa, TRUE);
    g_string_free(sb, TRUE);
}

/* Bytes of fields a reader can parse: attrs with extended pairs, strings */
static GByteArray* readable(void) {
    GByteArray* b = g_byte_array_new();
    for (gint i = pick(10); i > 0; i--) {
        if (pick(2) == 0) {
            SftpAttrs a = random_attrs();
            c_sftp_put_attrs(b, &a);
            if (pick(2) == 0 && b->len >= 4) { /* set the extended bit with pairs after */
                b->data[b->len - 4 - (a.flags & SFTP_ATTR_SIZE ? 8 : 0) - (a.flags & SFTP_ATTR_UIDGID ? 8 : 0) -
                        (a.flags & SFTP_ATTR_PERMISSIONS ? 4 : 0) - (a.flags & SFTP_ATTR_ACMODTIME ? 8 : 0)] |= 0x80;
                guint32 n = (guint32)pick(4);
                c_sftp_put_u32(b, pick(8) == 0 ? random_u32() : n);
                for (guint32 k = 0; k < n * 2; k++) c_sftp_put_str(b, strs[1 + pick(G_N_ELEMENTS(strs) - 1)]);
            }
        } else if (pick(2) == 0) {
            static const guint8 bad[] = { 'a', 0xff, 0xc3, 0x28, 0, 'z', 0xe2, 0x82 };
            c_sftp_put_data(b, bad, (gsize)pick(sizeof bad + 1));
        } else {
            c_sftp_put_u32(b, random_u32());
        }
    }
    return b;
}

static void test_one(guint round) {
    SftpAttrs a = random_attrs();
    same_free("is_types", round,
              g_strdup_printf("%d%d%d", c_sftp_attrs_is_dir(&a), c_sftp_attrs_is_reg(&a), c_sftp_attrs_is_link(&a)),
              g_strdup_printf("%d%d%d", sftp_attrs_is_dir(&a), sftp_attrs_is_reg(&a), sftp_attrs_is_link(&a)));

    GBytes* packet = random_packet(round);
    gsize n = 0;
    const guint8* p = g_bytes_get_data(packet, &n);
    if (n >= 4 && pick(2) == 0) read_both(round, p + 4, n - 4 - (pick(3) == 0 ? (gsize)pick((gint)(n - 4) + 1) : 0));
    g_bytes_unref(packet);

    GByteArray* r = readable();
    gsize len = pick(4) == 0 ? (gsize)pick((gint)r->len + 1) : r->len;
    read_both(round, pick(20) == 0 ? NULL : r->data, len);
    g_byte_array_unref(r);
    guint8 junk[64];
    for (gsize k = 0; k < sizeof junk; k++) junk[k] = pick(3) == 0 ? 0 : (guint8)g_rand_int(rnd);
    read_both(round, junk, (gsize)pick(sizeof junk + 1));

    static const gchar* messages[] = { NULL, "", "No such file", "Permission denied", "Failure", "été" };
    guint32 code = pick(5) == 0 ? random_u32() : (guint32)pick(10);
    const gchar* msg = messages[pick(G_N_ELEMENTS(messages))];
    GError* ea = c_sftp_status_error(code, msg);
    GError* eb = sftp_status_error(code, msg);
    same_free("status_error", round, g_strdup_printf("%s %d %s", g_quark_to_string(ea->domain), ea->code, ea->message),
              g_strdup_printf("%s %d %s", g_quark_to_string(eb->domain), eb->code, eb->message));
    g_error_free(ea);
    g_error_free(eb);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    for (guint round = 0; round < rounds; round++) test_one(round);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

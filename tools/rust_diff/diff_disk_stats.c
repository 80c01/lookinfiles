/* Differential test of disk_stats (tools/rust_difftest.sh src/core/disk_stats.c):
 * the old C (c_disk_*) and the Rust (disk_*) on the same random inputs:
 * extensions (known ones of every family, unknown, "", NULL, upper case,
 * long, UTF-8), DiskStats with 0 to 60 extensions of random tallies (equal
 * sizes for the ties, sums past 2^64) or none, n from 0 to 70, every age
 * and size group and out-of-range ones, percentages of random and extreme
 * parts and wholes, file counts (0, 1, 2, huge), group tooltips (a NULL
 * name too) and tallies. Every result must be the same (pointers of
 * static strings compared by content, borrowed extensions by address).
 *
 * usage: run <rounds> <seed> */
#include "core/disk_stats.h"

#include <string.h>

DiskKind c_disk_kind_of_extension(const gchar* ext);
const gchar* c_disk_kind_name(DiskKind kind);
void c_disk_stats_kinds(const DiskStats* stats, DiskTally out[DISK_KIND_COUNT]);
GArray* c_disk_stats_top_extensions(const DiskStats* stats, guint n);
const gchar* c_disk_age_name(DiskAge age);
const gchar* c_disk_age_label(DiskAge age);
const gchar* c_disk_size_name(DiskSize size);
const gchar* c_disk_size_label(DiskSize size);
void c_disk_size_criteria(DiskSize group, gchar** min, gchar** max);
void c_disk_age_criteria(DiskAge age, gchar** after, gchar** before);
gdouble c_disk_percent(guint64 part, guint64 whole);
gchar* c_disk_format_percent(guint64 part, guint64 whole);
gchar* c_disk_format_files(guint64 n);
gchar* c_disk_format_group(const gchar* name, const DiskTally* t, guint64 all_count, guint64 all_size);
gchar* c_disk_format_tally(const DiskTally* t);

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

static const gchar* exts[] = { "pdf", "docx", "txt", "md", "c", "rs", "py", "json", "png", "jpg", "svg", "mp4",
                               "mkv", "mp3", "flac", "zip", "tar", "gz", "exe", "so", "dll", "class", "o", "",
                               "unknownext", "PDF", "Jpg", "tar.gz", "été", "x", "a.b.c", "verylongextensionname" };

static guint64 random_u64(void) {
    switch (pick(5)) {
    case 0: return 0;
    case 1: return (guint64)pick(10);
    case 2: return G_MAXUINT64 - (guint64)pick(3);
    case 3: return ((guint64)g_rand_int(rnd) << 32) | g_rand_int(rnd);
    default: return (guint64)g_rand_int(rnd);
    }
}

static gint random_group(gint count) {
    switch (pick(6)) {
    case 0: return -1 - pick(3);
    case 1: return count + pick(3);
    case 2: return G_MAXINT;
    default: return pick(count);
    }
}

static void test_one(guint round) {
    /* Extensions */
    const gchar* ext = pick(10) == 0 ? NULL : exts[pick(G_N_ELEMENTS(exts))];
    same_free("kind_of_extension", round, g_strdup_printf("%d", c_disk_kind_of_extension(ext)),
              g_strdup_printf("%d", disk_kind_of_extension(ext)));
    DiskKind kind = (DiskKind)random_group(DISK_KIND_COUNT);
    same("kind_name", round, c_disk_kind_name(kind), disk_kind_name(kind));

    /* Stats */
    DiskStats st;
    memset(&st, 0, sizeof st);
    if (pick(8) > 0) {
        st.extensions = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
        guint64 shared = random_u64();
        for (gint i = pick(61); i > 0; i--) {
            DiskTally* t = g_new0(DiskTally, 1);
            t->size = pick(3) == 0 ? shared : random_u64();
            t->count = random_u64();
            gchar* key = pick(4) == 0 ? g_strdup_printf("e%d", pick(1000)) : g_strdup(exts[pick(G_N_ELEMENTS(exts))]);
            g_hash_table_replace(st.extensions, key, t);
        }
    }
    const DiskStats* sp = pick(10) == 0 ? NULL : &st;
    DiskTally ka[DISK_KIND_COUNT], kb[DISK_KIND_COUNT];
    memset(ka, 0x55, sizeof ka);
    memset(kb, 0x55, sizeof kb);
    c_disk_stats_kinds(sp, ka);
    disk_stats_kinds(sp, kb);
    GString* sa = g_string_new(NULL);
    GString* sb = g_string_new(NULL);
    for (gint k = 0; k < DISK_KIND_COUNT; k++) {
        g_string_append_printf(sa, " %" G_GUINT64_FORMAT "/%" G_GUINT64_FORMAT, ka[k].size, ka[k].count);
        g_string_append_printf(sb, " %" G_GUINT64_FORMAT "/%" G_GUINT64_FORMAT, kb[k].size, kb[k].count);
    }
    same("stats_kinds", round, sa->str, sb->str);
    g_string_truncate(sa, 0);
    g_string_truncate(sb, 0);
    guint n = (guint)(pick(5) == 0 ? G_MAXUINT : pick(71));
    GArray* ta = c_disk_stats_top_extensions(sp, n);
    GArray* tb = disk_stats_top_extensions(sp, n);
    for (guint i = 0; i < ta->len; i++) {
        DiskExtension* e = &g_array_index(ta, DiskExtension, i);
        g_string_append_printf(sa, " %p:%s=%" G_GUINT64_FORMAT "/%" G_GUINT64_FORMAT, (void*)e->ext, e->ext, e->tally.size, e->tally.count);
    }
    for (guint i = 0; i < tb->len; i++) {
        DiskExtension* e = &g_array_index(tb, DiskExtension, i);
        g_string_append_printf(sb, " %p:%s=%" G_GUINT64_FORMAT "/%" G_GUINT64_FORMAT, (void*)e->ext, e->ext, e->tally.size, e->tally.count);
    }
    g_string_append_printf(sa, " elt=%u", g_array_get_element_size(ta));
    g_string_append_printf(sb, " elt=%u", g_array_get_element_size(tb));
    same("top_extensions", round, sa->str, sb->str);
    g_array_unref(ta);
    g_array_unref(tb);
    g_string_free(sa, TRUE);
    g_string_free(sb, TRUE);
    if (st.extensions != NULL) g_hash_table_unref(st.extensions);

    /* Groups */
    DiskAge age = (DiskAge)random_group(DISK_AGE_COUNT);
    DiskSize size = (DiskSize)random_group(DISK_SIZE_COUNT);
    same("age_name", round, c_disk_age_name(age), disk_age_name(age));
    same("age_label", round, c_disk_age_label(age), disk_age_label(age));
    same("size_name", round, c_disk_size_name(size), disk_size_name(size));
    same("size_label", round, c_disk_size_label(size), disk_size_label(size));
    gchar *a1 = NULL, *a2 = NULL, *b1 = NULL, *b2 = NULL;
    c_disk_size_criteria(size, &a1, &a2);
    disk_size_criteria(size, &b1, &b2);
    same_free("size_criteria", round, g_strdup_printf("%s %s", a1, a2 != NULL ? a2 : "NULL"),
              g_strdup_printf("%s %s", b1, b2 != NULL ? b2 : "NULL"));
    g_free(a1), g_free(a2), g_free(b1), g_free(b2);
    a1 = a2 = b1 = b2 = NULL;
    c_disk_age_criteria(age, &a1, &a2);
    disk_age_criteria(age, &b1, &b2);
    same_free("age_criteria", round, g_strdup_printf("%s %s", a1 != NULL ? a1 : "NULL", a2 != NULL ? a2 : "NULL"),
              g_strdup_printf("%s %s", b1 != NULL ? b1 : "NULL", b2 != NULL ? b2 : "NULL"));
    g_free(a1), g_free(a2), g_free(b1), g_free(b2);

    /* Numbers */
    guint64 part = random_u64(), whole = pick(3) == 0 ? part + (guint64)pick(2000) : random_u64();
    if (pick(4) == 0) { /* near the 0.1% edge and the rounding of .x5 */
        whole = 1000 + (guint64)pick(100000);
        part = whole / 1000 + (guint64)pick(3) - 1;
    } else if (pick(8) == 0) { /* exactly 0.1% */
        part = (guint64)pick(50) + 1;
        whole = part * 1000;
    }
    gdouble pa = c_disk_percent(part, whole), pb = disk_percent(part, whole);
    same_free("percent", round, g_strdup_printf("%a", pa), g_strdup_printf("%a", pb));
    same_free("format_percent", round, c_disk_format_percent(part, whole), disk_format_percent(part, whole));
    guint64 files = random_u64();
    same_free("format_files", round, c_disk_format_files(files), disk_format_files(files));
    DiskTally t = { random_u64(), random_u64() };
    static const gchar* names[] = { NULL, "", "1k to 10k", "été\nx" };
    const gchar* name = names[pick(G_N_ELEMENTS(names))];
    guint64 all_count = random_u64(), all_size = random_u64();
    same_free("format_group", round, c_disk_format_group(name, &t, all_count, all_size),
              disk_format_group(name, &t, all_count, all_size));
    same_free("format_tally", round, c_disk_format_tally(&t), disk_format_tally(&t));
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

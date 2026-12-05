/* Differential test of file_type_icons (tools/rust_difftest.sh src/theme/file_type_icons.c):
 * the old C (c_file_type_icon, with its generated file_type_icons_table.h)
 * and the Rust (file_type_icon, with file_type_icons_table.rs) on the same
 * names: every key of the table as a file name and as an extension, in
 * random case, with prefixes and further extensions, dots doubled, leading
 * or trailing, non-ASCII letters, random bytes, "", NULL, folders; and the
 * colour list.
 *
 * The old C includes theme/file_type_icons_table.h, gone from src/: give
 * the folder holding theme/file_type_icons_table.h of <old> with -I, and
 * the header itself as the third argument (its keys are the test's words):
 *   mkdir -p T/theme && git show <old>:src/theme/file_type_icons_table.h > T/theme/file_type_icons_table.h
 *   EXTRA_CFLAGS="-IT -DFILE_TYPE_ICON_COLORS=c_FILE_TYPE_ICON_COLORS" tools/rust_difftest.sh src/theme/file_type_icons.c <old> \
 *     tools/rust_diff/diff_file_type_icons.c <rounds> <seed> T/theme/file_type_icons_table.h */
#include "theme/file_type_icons.h"

#include <stdlib.h>
#include <string.h>

FileTypeIcon c_file_type_icon(const gchar* name, gboolean is_dir);
extern const gchar* const c_FILE_TYPE_ICON_COLORS[];

static GRand* rnd;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static GPtrArray* keys;

static const gchar* random_key(void) {
    return keys->pdata[pick((gint)keys->len)];
}

static void random_case(GString* s) {
    for (gsize i = 0; i < s->len; i++) {
        if (pick(3) == 0) s->str[i] = g_ascii_toupper(s->str[i]);
    }
}

static gchar* make_name(void) {
    static const gchar* const PARTS[] = { "a", "x", "README", "été", "ÉTÉ", "spec", "d.ts", "test", "~", " ", "",
                                          "\xff", "\xc3", "-", "_" };
    GString* s = g_string_new(NULL);
    switch (pick(6)) {
    case 0: g_string_append(s, random_key()); break; /* a file name */
    case 1: g_string_append_printf(s, "%s.%s", PARTS[pick(G_N_ELEMENTS(PARTS))], random_key()); break;
    case 2: g_string_append_printf(s, ".%s", random_key()); break;
    case 3: /* several parts */
        for (gint n = 1 + pick(4); n > 0; n--) {
            g_string_append(s, pick(2) ? random_key() : PARTS[pick(G_N_ELEMENTS(PARTS))]);
            if (n > 1) g_string_append(s, pick(4) ? "." : "..");
        }
        break;
    case 4: g_string_append_printf(s, "%s.", random_key()); break;
    default:
        for (gint n = pick(12); n > 0; n--) g_string_append_c(s, (gchar)(1 + pick(255)));
        break;
    }
    if (pick(3) == 0) random_case(s);
    return g_string_free(s, FALSE);
}

static void load_keys(const gchar* path) {
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) {
        g_printerr("cannot read %s\n", path);
        exit(2);
    }
    keys = g_ptr_array_new_with_free_func(g_free);
    for (gchar* p = text; (p = strstr(p, "    {\"")) != NULL;) {
        p += 6;
        gchar* end = strchr(p, '"');
        g_ptr_array_add(keys, g_strndup(p, (gsize)(end - p)));
        p = end;
    }
    g_free(text);
}

int main(int argc, char** argv) {
    if (argc < 4) {
        g_printerr("usage: run <rounds> <seed> <old file_type_icons_table.h>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    load_keys(argv[3]);
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    guint64 differences = 0, comparisons = 0;
    /* The colours */
    for (gsize i = 0;; i++) {
        comparisons++;
        if (g_strcmp0(c_FILE_TYPE_ICON_COLORS[i], FILE_TYPE_ICON_COLORS[i]) != 0) {
            differences++;
            g_print("DIFF colour %zu: C %s, Rust %s\n", i, c_FILE_TYPE_ICON_COLORS[i], FILE_TYPE_ICON_COLORS[i]);
        }
        if (c_FILE_TYPE_ICON_COLORS[i] == NULL || FILE_TYPE_ICON_COLORS[i] == NULL) break;
    }
    /* Every key, as it is */
    for (guint i = 0; i < keys->len + rounds; i++) {
        gchar* name = i < keys->len ? g_strdup(keys->pdata[i]) : pick(50) == 0 ? NULL : make_name();
        gboolean is_dir = i >= keys->len && pick(20) == 0;
        FileTypeIcon a = c_file_type_icon(name, is_dir);
        FileTypeIcon b = file_type_icon(name, is_dir);
        comparisons++;
        if (verbose) g_print("%s -> %s %s\n", name != NULL ? name : "(NULL)", a.icon, a.color);
        if (strcmp(a.icon, b.icon) != 0 || strcmp(a.color, b.color) != 0) {
            differences++;
            gchar* e = name != NULL ? g_strescape(name, NULL) : g_strdup("(NULL)");
            g_print("DIFF \"%s\" dir=%d\n  C:    %s %s\n  Rust: %s %s\n", e, is_dir, a.icon, a.color, b.icon, b.color);
            g_free(e);
        }
        g_free(name);
    }
    g_print("%u keys + %u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", keys->len,
            rounds, comparisons, differences);
    g_ptr_array_unref(keys);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

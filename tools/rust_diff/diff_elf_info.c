/* Differential test: old C elf_info (c_*) vs the Rust port */
#include "formats/elf_info.h"

#include <stdio.h>
#include <string.h>

ElfInfo* c_elf_info_read_file(const gchar* path, gchar** error);
ElfInfo* c_elf_info_read_data(const guchar* data, gsize len, gchar** error);
void c_elf_info_free(ElfInfo* info);
gchar* c_elf_info_machine_name(guint16 machine);
const gchar* c_elf_info_type_name(const ElfInfo* info);
gchar* c_elf_info_format(const ElfInfo* info);
gboolean c_elf_info_is_elf(const guchar* head, gsize len);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  input: %s\n  C:    %.2000s\n  Rust: %.2000s\n", what, input, c, r);
    g_free(c);
    g_free(r);
}

#define S(x) ((x) ? (x) : "NULL")

static gchar* dump(ElfInfo* i, gchar* err, gboolean c) {
    if (i == NULL) {
        gchar* s = g_strdup_printf("NULL %s", S(err));
        g_free(err);
        return s;
    }
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%d %d %u %u %u %" G_GUINT64_FORMAT " %u %s %d %s %s %s %d %d %s %u | %s |", i->is_64,
                           i->big_endian, i->type, i->machine, i->osabi, i->entry, i->n_sections, S(i->interpreter),
                           i->has_dynamic, S(i->soname), S(i->rpath), S(i->runpath), i->has_symtab, i->has_debug,
                           S(i->build_id), i->n_exported, c ? c_elf_info_type_name(i) : elf_info_type_name(i));
    for (guint k = 0; k < i->needed->len; k++) g_string_append_printf(s, " N(%s)", (gchar*)i->needed->pdata[k]);
    for (guint k = 0; k < i->exported->len; k++) g_string_append_printf(s, " E(%s)", (gchar*)i->exported->pdata[k]);
    gchar* f = c ? c_elf_info_format(i) : elf_info_format(i);
    g_string_append_printf(s, "\n%s", f);
    g_free(f);
    if (c) c_elf_info_free(i);
    else elf_info_free(i);
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    gint ok = 0, files = 0;
    for (gint m = 0; m < 300; m++) same("machine", "", c_elf_info_machine_name((guint16)m), elf_info_machine_name((guint16)m));
    same("machine", "", c_elf_info_machine_name(65535), elf_info_machine_name(65535));
    for (gint a = 3; a < argc; a++) {
        const gchar* path = argv[a];
        files++;
        gchar *ec = NULL, *er = NULL;
        ElfInfo* ic = c_elf_info_read_file(path, &ec);
        ElfInfo* ir = elf_info_read_file(path, &er);
        ok += ic != NULL;
        same("file", path, dump(ic, ec, TRUE), dump(ir, er, FALSE));
        gchar* data = NULL;
        gsize len = 0;
        if (!g_file_get_contents(path, &data, &len, NULL)) continue;
        same("is_elf", path, g_strdup_printf("%d", c_elf_info_is_elf((guchar*)data, len)), g_strdup_printf("%d", elf_info_is_elf((guchar*)data, len)));
        for (gint it = 0; it < iters; it++) {
            guchar* copy = g_memdup2(data, len);
            gsize n = len;
            gint muts = it == 0 ? 0 : R(40);
            for (gint k = 0; k < muts && n > 0; k++) {
                gsize at = R(3) == 0 ? (gsize)R((gint)MIN(n, 4096)) : (gsize)g_rand_int_range(rnd, 0, (gint32)MIN(n, G_MAXINT32));
                copy[at] = R(4) == 0 ? 0xff : R(3) == 0 ? 0 : (guchar)R(256);
            }
            if (n > 6 && it % 5 == 1) copy[4] = 1;
            if (n > 6 && it % 5 == 2) copy[5] = 2;
            if (n > 6 && it % 5 == 3) { copy[4] = 1; copy[5] = 2; }
            if (it > 0 && R(6) == 0) n = (gsize)g_rand_int_range(rnd, 0, (gint32)MIN(n + 1, G_MAXINT32));
            ec = er = NULL;
            ic = c_elf_info_read_data(copy, n, &ec);
            ir = elf_info_read_data(copy, n, &er);
            ok += ic != NULL;
            gchar* label = g_strdup_printf("%s #%d", path, it);
            same("data", label, dump(ic, ec, TRUE), dump(ir, er, FALSE));
            g_free(label);
            g_free(copy);
        }
        g_free(data);
    }
    gchar *ec = NULL, *er = NULL;
    same("missing", "", dump(c_elf_info_read_file("/nonexistent/x", &ec), ec, TRUE), dump(elf_info_read_file("/nonexistent/x", &er), er, FALSE));
    ec = er = NULL;
    same("null", "", dump(c_elf_info_read_data(NULL, 0, &ec), ec, TRUE), dump(elf_info_read_data(NULL, 0, &er), er, FALSE));
    printf("%d files, %d differences (%d parsed)\n", files, failures, ok);
    return failures != 0;
}

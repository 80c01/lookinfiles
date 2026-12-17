/* Differential test: old C spreadsheet (c_*, git show <port>~1) vs the Rust
 * port. usage: run <dir> <seed>: every workbook of dir
 * (tools/rust_diff/gen_sheets.py makes random ones) read by both with random
 * sheet and row limits: format, every sheet (name, rows, columns,
 * truncated, loaded, cells) or the errors; the previews of the sheets; then
 * the number formatter on random values, builtin ids and codes, and the
 * column names and indexes. */
#include "office/spreadsheet.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

Workbook* c_spreadsheet_read(const gchar* path, guint max_sheets, guint max_rows, GError** error);
void c_workbook_free(Workbook* book);
void c_spreadsheet_append_sheets(PreviewDoc* doc, const Workbook* book, guint shown, guint max_rows);
gchar* c_spreadsheet_column_name(guint index);
gint c_spreadsheet_column_index(const gchar* ref);
gchar* c_spreadsheet_format_number(gdouble value, guint builtin_id, const gchar* format_code);

static gint failures;
static glong compared, sheets, cells;

static void same(const gchar* what, const gchar* file, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 200 ? i - 200 : 0;
        printf("DIFF %s %s at %zu\n  C:    %.600s\n  Rust: %.600s\n", what, file, i, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* book_dump(Workbook* book, GError** error) {
    if (book == NULL) {
        gchar* s = g_strdup_printf("NULL %s", *error ? (*error)->message : "-");
        g_clear_error(error);
        return s;
    }
    GString* s = g_string_new(book->format);
    for (guint i = 0; i < book->sheets->len; i++) {
        const Sheet* sh = g_ptr_array_index(book->sheets, i);
        sheets++;
        g_string_append_printf(s, "\nsheet %s rows%u cols%u t%d l%d", sh->name, sh->rows->len, sh->n_cols, sh->truncated,
                               sh->loaded);
        for (guint r = 0; r < sh->rows->len; r++) {
            gchar** row = g_ptr_array_index(sh->rows, r);
            g_string_append(s, "\n ");
            for (guint c = 0; row[c] != NULL; c++) {
                cells++;
                g_string_append_printf(s, "|%s", row[c]);
            }
        }
    }
    return g_string_free(s, FALSE);
}

static gchar* doc_dump(PreviewDoc* doc) {
    GString* s = g_string_new(doc->text->str);
    g_string_append_printf(s, "\n#%d", doc->n_chars);
    for (guint i = 0; i < doc->spans->len; i++) {
        const PreviewSpan* sp = &g_array_index(doc->spans, PreviewSpan, i);
        g_string_append_printf(s, "\n[%d,%d) %d %s", sp->start, sp->end, sp->style, sp->arg ? sp->arg : "-");
    }
    preview_doc_free(doc);
    return g_string_free(s, FALSE);
}

/* g_ptr_array_sort() passes pointers to the elements */
static gint by_name(gconstpointer a, gconstpointer b) { return strcmp(*(gchar* const*)a, *(gchar* const*)b); }

static const gchar* const CODES[] = {
    NULL, "0", "0.00", "#,##0", "#,##0.00", "0%", "0.0%", "0.00E+00", "yyyy-mm-dd", "d/m/yy h:mm", "h:mm:ss", "[h]:mm", "mm:ss",
    "General", "general", "@", "\"Total\" 0.0", "[Red]0.00;[Blue]-0.00", "$#,##0.00", "#,##0 €", "£0", "0.0\\m",
    "[$-409]mmmm d, yyyy", "mm", "0.###", "#,##0.0#", "\"unterminated", "[broken", "", "x;y", "##0.0E+0", "?/?", "\\",
    "[]0", "[h", "0.000000000000000000000000000000000000", "#,#", "0,0", "€#,##0", "0 $", "yy", "ss.0", "e0", "[s]",
};

static gdouble random_value(GRand* rnd) {
    switch (g_rand_int_range(rnd, 0, 10)) {
    case 0: return NAN;
    case 1: return g_rand_boolean(rnd) ? INFINITY : -INFINITY;
    case 2: return g_rand_double_range(rnd, -1e300, 1e300);
    case 3: return (gdouble)g_rand_int_range(rnd, -100000, 100000);
    case 4: return g_rand_double_range(rnd, 0, 80000);
    case 5: return g_rand_double_range(rnd, -1, 1);
    case 6: return g_rand_int_range(rnd, 0, 60000) + g_rand_int_range(rnd, 0, 86400) / 86400.0;
    case 7: return ldexp(g_rand_double(rnd), g_rand_int_range(rnd, -1074, 1024));
    case 8: return -0.0;
    default: return g_rand_double_range(rnd, -1e16, 1e16);
    }
}

int main(int argc, char** argv) {
    if (argc < 3) return 2;
    GRand* rnd = g_rand_new_with_seed(atoi(argv[2]));
    GDir* dir = g_dir_open(argv[1], 0, NULL);
    if (dir == NULL) return 2;
    GPtrArray* files = g_ptr_array_new_with_free_func(g_free);
    for (const gchar* n; (n = g_dir_read_name(dir)) != NULL;) g_ptr_array_add(files, g_build_filename(argv[1], n, NULL));
    g_dir_close(dir);
    g_ptr_array_sort(files, by_name);
    for (guint i = 0; i < files->len; i++) {
        const gchar* path = g_ptr_array_index(files, i);
        static const guint SHEETS[] = { 0, 1, 2, 3, 10 };
        static const guint ROWS[] = { 0, 1, 3, 10, 200 };
        guint max_sheets = SHEETS[g_rand_int_range(rnd, 0, G_N_ELEMENTS(SHEETS))];
        guint max_rows = ROWS[g_rand_int_range(rnd, 0, G_N_ELEMENTS(ROWS))];
        guint shown = SHEETS[g_rand_int_range(rnd, 0, G_N_ELEMENTS(SHEETS))];
        GError *ec = NULL, *er = NULL;
        Workbook* bc = c_spreadsheet_read(path, max_sheets, max_rows, &ec);
        Workbook* br = spreadsheet_read(path, max_sheets, max_rows, &er);
        same("book", path, book_dump(bc, &ec), book_dump(br, &er));
        if (bc != NULL && br != NULL) {
            PreviewDoc* dc = preview_doc_new();
            PreviewDoc* dr = preview_doc_new();
            c_spreadsheet_append_sheets(dc, bc, shown, max_rows);
            spreadsheet_append_sheets(dr, br, shown, max_rows);
            same("preview", path, doc_dump(dc), doc_dump(dr));
            /* Each side shows the other's workbook (xls_reader builds them for both) */
            c_spreadsheet_append_sheets((dc = preview_doc_new()), br, shown, max_rows);
            spreadsheet_append_sheets((dr = preview_doc_new()), bc, shown, max_rows);
            same("preview-cross", path, doc_dump(dc), doc_dump(dr));
        }
        if (bc != NULL) c_workbook_free(bc);
        if (br != NULL) workbook_free(br);
    }
    /* A workbook built as xls_reader does */
    Workbook* b = spreadsheet_workbook_new("Excel 97");
    spreadsheet_sheet_add(b, NULL);
    Sheet* s = spreadsheet_sheet_add(b, "named");
    s->loaded = TRUE;
    g_ptr_array_add(s->rows, g_strsplit("a,b,,", ",", -1));
    s->n_cols = 4;
    PreviewDoc *dc = preview_doc_new(), *dr = preview_doc_new();
    c_spreadsheet_append_sheets(dc, b, 1, 5);
    spreadsheet_append_sheets(dr, b, 1, 5);
    same("built", "-", doc_dump(dc), doc_dump(dr));
    workbook_free(b);

    for (gint k = 0; k < 400000; k++) {
        gdouble v = random_value(rnd);
        guint id = g_rand_int_range(rnd, 0, 4) == 0 ? g_rand_int_range(rnd, 0, 200) : g_rand_int_range(rnd, 0, 60);
        const gchar* code = CODES[g_rand_int_range(rnd, 0, G_N_ELEMENTS(CODES))];
        gchar random_code[12];
        if (g_rand_int_range(rnd, 0, 4) == 0) {
            static const gchar ALPHABET[] = "0#.,%Ee+-;\"\\[]hHmMsSdDyY$@ G";
            gint n = g_rand_int_range(rnd, 0, sizeof random_code);
            for (gint j = 0; j < n; j++) random_code[j] = ALPHABET[g_rand_int_range(rnd, 0, sizeof ALPHABET - 1)];
            random_code[n] = '\0';
            code = random_code;
        }
        gchar* what = g_strdup_printf("format %a %u %s", v, id, code ? code : "(null)");
        same("format", what, c_spreadsheet_format_number(v, id, code), spreadsheet_format_number(v, id, code));
        g_free(what);
    }
    for (guint k = 0; k < 20000; k++) {
        guint index = k < 10000 ? k : g_rand_int(rnd);
        same("column", "-", c_spreadsheet_column_name(index), spreadsheet_column_name(index));
        gchar* name = c_spreadsheet_column_name(index);
        gchar* ref = g_strdup_printf("%s%s%d", g_rand_boolean(rnd) ? name : g_ascii_strdown(name, -1), "", k);
        same("index", ref, g_strdup_printf("%d", c_spreadsheet_column_index(ref)), g_strdup_printf("%d", spreadsheet_column_index(ref)));
        g_free(ref);
        g_free(name);
    }
    static const gchar* const REFS[] = { "", "1", "A", "a", "XFD1", "XFE1", "ZZZZ", "$A$1", NULL };
    for (guint k = 0; k < G_N_ELEMENTS(REFS); k++)
        same("index", REFS[k] ? REFS[k] : "(null)", g_strdup_printf("%d", c_spreadsheet_column_index(REFS[k])),
             g_strdup_printf("%d", spreadsheet_column_index(REFS[k])));
    printf("%u files, %ld sheets, %ld cells, %ld comparisons, %d differences\n", files->len, sheets, cells, compared, failures);
    return failures != 0;
}

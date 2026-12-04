/* Differential test: old C docx (c_*, git show <port>~1) vs the Rust port.
 * usage: run <dir> <seed>: every .docx of dir (tools/rust_diff/gen_docx.py
 * makes random ones) previewed by both with random text limits, names,
 * sizes and page / text views; the documents (text, spans, images with a
 * hash of their bytes) or the errors compared, and docx_is_document(). */
#include "office/docx.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_docx_is_document(ZipReader* zip);
PreviewDoc* c_docx_to_preview(ZipReader* zip, const gchar* name, const gchar* size_text, gsize max_text,
                              gboolean pages, gdouble zoom, GError** error);
PreviewDoc* c_docx_file_preview(const gchar* path, const gchar* name, const gchar* size_text, gsize max_text,
                                gboolean pages, gdouble zoom, GError** error);

static gint failures;
static glong compared, pages_drawn, images, truncated;

static void same(const gchar* what, const gchar* file, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 200 ? i - 200 : 0;
        printf("DIFF %s %s at %zu\n  C:    %.700s\n  Rust: %.700s\n", what, file, i, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* dump(PreviewDoc* doc, GError* error) {
    if (doc == NULL) {
        gchar* s = g_strdup_printf("NULL %s", error ? error->message : "-");
        g_clear_error(&error);
        return s;
    }
    GString* s = g_string_new(doc->text->str);
    if (strstr(doc->text->str, "truncated") != NULL) truncated++;
    g_string_append_printf(s, "\n#%d mono%d wrap%d paged%d pages%u zoom%g", doc->n_chars, doc->monospace, doc->wrap,
                           doc->paged, doc->pages, doc->image_zoom);
    for (guint i = 0; i < doc->spans->len; i++) {
        const PreviewSpan* sp = &g_array_index(doc->spans, PreviewSpan, i);
        g_string_append_printf(s, "\n[%d,%d) %d %s", sp->start, sp->end, sp->style, sp->arg ? sp->arg : "-");
    }
    for (guint i = 0; i < doc->images->len; i++) {
        const PreviewImage* im = &g_array_index(doc->images, PreviewImage, i);
        images++;
        g_string_append_printf(s, "\nimg %d %d %dx%d/%d %zu %u", im->offset, im->max_width, im->width, im->height,
                               im->stride, im->data ? g_bytes_get_size(im->data) : (gsize)0,
                               im->data ? g_bytes_hash(im->data) : 0u);
    }
    if (doc->paged) pages_drawn++;
    preview_doc_free(doc);
    g_clear_error(&error);
    return g_string_free(s, FALSE);
}

/* g_ptr_array_sort() passes pointers to the elements */
static gint by_name(gconstpointer a, gconstpointer b) { return strcmp(*(gchar* const*)a, *(gchar* const*)b); }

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
        static const gsize LIMITS[] = { 0, 1, 20, 300, 5000, 1000000 };
        gsize max_text = LIMITS[g_rand_int_range(rnd, 0, G_N_ELEMENTS(LIMITS))];
        gboolean pages = g_rand_int_range(rnd, 0, 4) == 0;
        gdouble zoom = g_rand_boolean(rnd) ? 1.0 : 0.5;
        const gchar* name = g_rand_boolean(rnd) ? "file.docx" : NULL;
        const gchar* size_text = g_rand_boolean(rnd) ? "12 kB" : NULL;
        GError *ec = NULL, *er = NULL;
        PreviewDoc* dc = c_docx_file_preview(path, name, size_text, max_text, pages, zoom, &ec);
        PreviewDoc* dr = docx_file_preview(path, name, size_text, max_text, pages, zoom, &er);
        same("preview", path, dump(dc, ec), dump(dr, er));
        ZipReader* zip = zip_reader_open(path, NULL);
        if (zip != NULL) {
            same("is document", path, g_strdup_printf("%d", c_docx_is_document(zip)), g_strdup_printf("%d", docx_is_document(zip)));
            same("to preview", path, dump(c_docx_to_preview(zip, NULL, NULL, 50, FALSE, 1, NULL), NULL),
                 dump(docx_to_preview(zip, NULL, NULL, 50, FALSE, 1, NULL), NULL));
            zip_reader_free(zip);
        }
    }
    GError *ec = NULL, *er = NULL;
    same("missing file", "-", dump(c_docx_file_preview("/nonexistent.docx", NULL, NULL, 10, FALSE, 1, &ec), ec),
         dump(docx_file_preview("/nonexistent.docx", NULL, NULL, 10, FALSE, 1, &er), er));
    printf("%u files, %ld page views, %ld images, %ld truncated, %ld comparisons, %d differences\n", files->len,
           pages_drawn, images, truncated, compared, failures);
    return failures != 0;
}

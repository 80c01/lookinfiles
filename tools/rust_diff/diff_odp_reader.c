/* Differential test: old C odp_reader (c_*, git show <port>~1) vs the Rust
 * port. usage: run <dir> <seed>: every .odp of dir (tools/rust_diff/gen_odp.py
 * makes random ones) read by both: the whole slide model (deck, slides,
 * shapes with every field, paths, paragraphs and runs, tables, pictures by
 * a hash of their bytes) or the errors compared; and the previews with
 * random names, sizes, zooms and numbers of slides drawn. */
#include "office/odp_reader.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

SlideDeck* c_odp_read_deck(const gchar* path, GError** error);
PreviewDoc* c_odp_file_preview(const gchar* path, const gchar* name, const gchar* size_text, guint* n_slides,
                               gdouble zoom, guint max_drawn, GError** error);

static gint failures;
static glong compared, slides, shapes, paths, pictures;

/* The sign of a NaN (which operand an operation passes on) is the
 * compiler's choice and changes nothing drawn: every NaN prints as nan */
static gchar* nan_unsigned(gchar* s) {
    if (s == NULL) return NULL;
    GString* out = g_string_new(NULL);
    for (const gchar* p = s; *p != '\0'; p++) {
        if (g_str_has_prefix(p, "-nan")) p++;
        g_string_append_c(out, *p);
    }
    g_free(s);
    return g_string_free(out, FALSE);
}

static void same(const gchar* what, const gchar* file, gchar* c, gchar* r) {
    c = nan_unsigned(c);
    r = nan_unsigned(r);
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        printf("DIFF %s %s at %zu\n  C:    %.800s\n  Rust: %.800s\n", what, file, i, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static void bytes(GString* s, GBytes* b) {
    if (b != NULL) pictures++;
    g_string_append_printf(s, " pic%zu/%u", b ? g_bytes_get_size(b) : (gsize)0, b ? g_bytes_hash(b) : 0u);
}

static void paragraphs(GString* s, GPtrArray* paras) {
    for (guint i = 0; paras != NULL && i < paras->len; i++) {
        const SlideParagraph* p = g_ptr_array_index(paras, i);
        g_string_append_printf(s, "\n   P %d %g %g %g %g %g %s %x %g %s %g", p->align, p->left, p->indent, p->space_before,
                               p->space_after, p->line_spacing, p->bullet ? p->bullet : "-", p->bullet_color,
                               p->bullet_scale, p->bullet_font ? p->bullet_font : "-", p->size);
        for (guint k = 0; k < p->runs->len; k++) {
            const SlideRun* r = g_ptr_array_index(p->runs, k);
            g_string_append_printf(s, "\n    R %s|%s %g %d%d%d%d %d %x", r->text, r->font ? r->font : "-", r->size, r->bold,
                                   r->italic, r->underline, r->strike, r->baseline, r->color);
        }
    }
}

static gchar* deck_dump(SlideDeck* deck, GError* error) {
    if (deck == NULL) {
        gchar* s = g_strdup_printf("NULL %s", error ? error->message : "-");
        g_clear_error(&error);
        return s;
    }
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "deck %g %g %s %u", deck->width, deck->height, deck->font ? deck->font : "-", deck->slides->len);
    for (guint i = 0; i < deck->slides->len; i++) {
        const Slide* sl = g_ptr_array_index(deck->slides, i);
        slides++;
        g_string_append_printf(s, "\nslide %s|%s %x %x %g %g", sl->title ? sl->title : "-", sl->notes ? sl->notes : "-",
                               sl->background, sl->background_end, sl->background_tile_w, sl->background_tile_h);
        bytes(s, sl->background_picture);
        for (guint k = 0; k < sl->shapes->len; k++) {
            const SlideShape* sh = g_ptr_array_index(sl->shapes, k);
            shapes++;
            g_string_append_printf(s, "\n  shape %.6g %.6g %.6g %.6g r%.6g f%d%d g%d %g %g fill %x %x %g line %x %g %g %g %d "
                                      "shadow %x %g %g %g tile %g %g a%d in %g %g %g %g nw%d fs%g stf%d",
                                   sh->x, sh->y, sh->w, sh->h, sh->rotation, sh->flip_h, sh->flip_v, sh->geometry, sh->path_w,
                                   sh->path_h, sh->fill, sh->fill_end, sh->gradient_angle, sh->line, sh->line_width,
                                   sh->fill_opacity, sh->line_opacity, sh->line_dashed, sh->shadow, sh->shadow_dx,
                                   sh->shadow_dy, sh->shadow_opacity, sh->picture_tile_w, sh->picture_tile_h, sh->anchor,
                                   sh->inset_left, sh->inset_top, sh->inset_right, sh->inset_bottom, sh->no_wrap,
                                   sh->font_scale, sh->shrink_to_fit);
            bytes(s, sh->picture);
            if (sh->path != NULL) {
                paths++;
                for (guint p = 0; p < sh->path->len; p++) {
                    const SlidePathStep* st = &g_array_index(sh->path, SlidePathStep, p);
                    g_string_append_printf(s, " [%d %g,%g %g,%g %g,%g]", st->op, st->x[0], st->y[0], st->x[1], st->y[1],
                                           st->x[2], st->y[2]);
                }
            }
            paragraphs(s, sh->paragraphs);
            if (sh->table != NULL) {
                const SlideTable* t = sh->table;
                g_string_append_printf(s, "\n   table %u %u %x", t->rows, t->cols, t->border);
                for (guint c = 0; c < t->rows * t->cols; c++) {
                    const SlideCell* cell = &t->cells[c];
                    g_string_append_printf(s, "\n   cell %x %u %u %d %d", cell->fill, cell->col_span, cell->row_span,
                                           cell->merged, cell->anchor);
                    paragraphs(s, cell->paragraphs);
                }
                for (guint c = 0; c < t->cols; c++) g_string_append_printf(s, " w%g", t->col_widths[c]);
                for (guint c = 0; c < t->rows; c++) g_string_append_printf(s, " h%g", t->row_heights[c]);
            }
        }
    }
    slide_deck_free(deck);
    return g_string_free(s, FALSE);
}

static gchar* doc_dump(PreviewDoc* doc, GError* error, guint n) {
    if (doc == NULL) {
        gchar* s = g_strdup_printf("NULL %s", error ? error->message : "-");
        g_clear_error(&error);
        return s;
    }
    GString* s = g_string_new(doc->text->str);
    g_string_append_printf(s, "\n#%d n%u drawn%u parts%u zoom%g", doc->n_chars, n, doc->parts_drawn, doc->parts,
                           doc->image_zoom);
    for (guint i = 0; i < doc->spans->len; i++) {
        const PreviewSpan* sp = &g_array_index(doc->spans, PreviewSpan, i);
        g_string_append_printf(s, "\n[%d,%d) %d %s", sp->start, sp->end, sp->style, sp->arg ? sp->arg : "-");
    }
    for (guint i = 0; i < doc->images->len; i++) {
        const PreviewImage* im = &g_array_index(doc->images, PreviewImage, i);
        g_string_append_printf(s, "\nimg %d %d %dx%d %u", im->offset, im->max_width, im->width, im->height,
                               im->data ? g_bytes_hash(im->data) : 0u);
    }
    preview_doc_free(doc);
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
        GError *ec = NULL, *er = NULL;
        SlideDeck* dc = c_odp_read_deck(path, &ec);
        SlideDeck* dr = odp_read_deck(path, &er);
        same("deck", path, deck_dump(dc, ec), deck_dump(dr, er));
        if (g_rand_int_range(rnd, 0, 4) == 0) {
            static const guint DRAWN[] = { 0, 1, 2, ODP_MAX_DRAWN };
            guint max_drawn = DRAWN[g_rand_int_range(rnd, 0, G_N_ELEMENTS(DRAWN))];
            gdouble zoom = g_rand_boolean(rnd) ? 1.0 : 0.25;
            const gchar* name = g_rand_boolean(rnd) ? "deck.odp" : NULL;
            const gchar* size_text = g_rand_boolean(rnd) ? "40 kB" : NULL;
            guint nc = 77, nr = 77;
            ec = er = NULL;
            PreviewDoc* pc = c_odp_file_preview(path, name, size_text, &nc, zoom, max_drawn, &ec);
            PreviewDoc* pr = odp_file_preview(path, name, size_text, &nr, zoom, max_drawn, &er);
            same("preview", path, doc_dump(pc, ec, nc), doc_dump(pr, er, nr));
        }
    }
    GError *ec = NULL, *er = NULL;
    same("missing", "-", deck_dump(c_odp_read_deck("/nonexistent.odp", &ec), ec), deck_dump(odp_read_deck("/nonexistent.odp", &er), er));
    printf("%u files, %ld slides, %ld shapes, %ld paths, %ld pictures, %ld comparisons, %d differences\n", files->len,
           slides, shapes, paths, pictures, compared, failures);
    return failures != 0;
}

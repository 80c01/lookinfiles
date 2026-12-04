/* Differential test: old C canvas_doc (c_*, git show <port>~1) vs the Rust
 * port. usage: run <dir> <seed> (dir: an empty scratch directory). Random
 * page.xml texts parsed by both (every field of every block, or the error),
 * written back as XML and as Markdown; random edits (blocks added, table
 * cells, rows, columns and widths, runs, removal, raising) made to twin
 * documents; angles; notes created, saved, loaded, exported, pruned and
 * deleted in twin directories. */
#include "canvas/canvas_doc.h"

#include <glib/gstdio.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

CanvasDoc* c_canvas_doc_new(void);
void c_canvas_doc_free(CanvasDoc* doc);
CanvasDoc* c_canvas_doc_parse(const gchar* xml, gssize length, GError** error);
gchar* c_canvas_doc_to_xml(const CanvasDoc* doc);
CanvasDoc* c_canvas_doc_load(const gchar* dir, GError** error);
gboolean c_canvas_doc_save(const CanvasDoc* doc, const gchar* dir, GError** error);
gboolean c_canvas_doc_create(const gchar* dir, const gchar* title, GError** error);
gboolean c_canvas_doc_delete(const gchar* dir);
guint c_canvas_doc_prune_media(const CanvasDoc* doc, const gchar* dir);
gchar* c_canvas_doc_new_media_path(const gchar* dir, const gchar* ext);
CanvasBlock* c_canvas_doc_add_text(CanvasDoc* doc, gint x, gint y, gint w, const gchar* text);
CanvasBlock* c_canvas_doc_add_image(CanvasDoc* doc, gint x, gint y, gint w, gint h, const gchar* src);
CanvasBlock* c_canvas_doc_add_shape(CanvasDoc* doc, gint x, gint y, gint w, gint h, CanvasShapeType shape_type);
CanvasBlock* c_canvas_doc_add_table(CanvasDoc* doc, gint x, gint y, gint rows, gint cols);
const gchar* c_canvas_table_get_cell(const CanvasBlock* b, gint row, gint col);
void c_canvas_table_set_cell(CanvasBlock* b, gint row, gint col, const gchar* text);
gint c_canvas_table_get_col_width(const CanvasBlock* b, gint col);
void c_canvas_table_set_col_width(CanvasBlock* b, gint col, gint width);
void c_canvas_table_insert_row(CanvasBlock* b, gint at_row);
void c_canvas_table_insert_col(CanvasBlock* b, gint at_col);
void c_canvas_table_delete_row(CanvasBlock* b, gint row);
void c_canvas_table_delete_col(CanvasBlock* b, gint col);
gboolean c_canvas_doc_remove(CanvasDoc* doc, CanvasBlock* block);
void c_canvas_doc_raise(CanvasDoc* doc, CanvasBlock* block);
gdouble c_canvas_doc_angle(gdouble a);
void c_canvas_block_add_run(CanvasBlock* block, gint start, gint end, guint styles);
gchar* c_canvas_doc_to_markdown(const CanvasDoc* doc, const gchar* media_prefix);
gchar* c_canvas_doc_export_path(const gchar* dir, const gchar* out_dir, const gchar* ext);
gchar* c_canvas_doc_export_markdown(const gchar* dir, GError** error);

static gint failures;
static glong compared, blocks_seen, parsed_ok;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 200 ? i - 200 : 0;
        printf("DIFF %s at %zu\n  input: %.500s\n  C:    %.600s\n  Rust: %.600s\n", what, i, ctx, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* error_text(GError** error) {
    gchar* s = *error ? g_strdup_printf("ERR %s %d %s", g_quark_to_string((*error)->domain), (*error)->code, (*error)->message)
                      : g_strdup("no error");
    g_clear_error(error);
    return s;
}

static gchar* doc_dump(const CanvasDoc* doc) {
    if (doc == NULL) return g_strdup("NULL");
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < doc->blocks->len; i++) {
        const CanvasBlock* b = g_ptr_array_index(doc->blocks, i);
        blocks_seen++;
        g_string_append_printf(s, "\nk%d id%d l%d g%d %d,%d %dx%d a%.17g c%d text<%s> src<%s> crop %.17g %.17g %.17g %.17g st%d "
                                  "stroke<%s> f%d sw%d r%d ends %d %d tbl %dx%d",
                               b->kind, b->id, b->locked, b->group, b->x, b->y, b->w, b->h, b->angle, b->centered,
                               b->text ? b->text : "(null)", b->src ? b->src : "(null)", b->crop_x, b->crop_y, b->crop_w,
                               b->crop_h, b->shape_type, b->stroke_color ? b->stroke_color : "(null)", b->fill_style,
                               b->stroke_width, b->rough, b->start_id, b->end_id, b->table_rows, b->table_cols);
        for (guint k = 0; b->runs && k < b->runs->len; k++) {
            const CanvasRun* r = &g_array_index(b->runs, CanvasRun, k);
            g_string_append_printf(s, " run%d-%d:%x", r->start, r->end, r->styles);
        }
        for (guint k = 0; b->points && k < b->points->len; k++) {
            const CanvasPoint* p = &g_array_index(b->points, CanvasPoint, k);
            g_string_append_printf(s, " pt%.17g,%.17g", p->x, p->y);
        }
        for (guint k = 0; b->cells && k < b->cells->len; k++)
            g_string_append_printf(s, " cell<%s>", (gchar*)g_ptr_array_index(b->cells, k));
        for (guint k = 0; b->col_widths && k < b->col_widths->len; k++)
            g_string_append_printf(s, " cw%d", g_array_index(b->col_widths, gint, k));
    }
    return g_string_free(s, FALSE);
}

static const gchar* pick(GRand* rnd, const gchar* const* items, gint n) { return items[g_rand_int_range(rnd, 0, n)]; }
#define PICK(rnd, a) pick(rnd, a, G_N_ELEMENTS(a))

static const gchar* const NUMS[] = { "0", "10", "-5", "320", "99999999999", " 7", "12abc", "", "x", "2147483648", "-1", "3" };

static void common_attrs(GRand* rnd, GString* s) {
    static const gchar* const KEYS[] = { "x", "y", "w", "h", "id", "locked", "group", "start", "end", "angle" };
    gint n = g_rand_int_range(rnd, 0, 8);
    for (gint i = 0; i < n; i++) {
        const gchar* key = PICK(rnd, KEYS);
        if (strstr(s->str + MAX((gint)s->len - 200, 0), key) != NULL && g_rand_boolean(rnd)) continue;
        if (strcmp(key, "angle") == 0)
            g_string_append_printf(s, " angle=\"%s\"", PICK(rnd, ((const gchar* const[]){ "30", "-30", "359.97", "720.5", "nan", "inf", "x", "0.02" })));
        else if (strcmp(key, "id") == 0) g_string_append_printf(s, " id=\"%d\"", g_rand_int_range(rnd, -1, 6));
        else g_string_append_printf(s, " %s=\"%s\"", key, PICK(rnd, NUMS));
    }
}

static void random_text_content(GRand* rnd, GString* s, gint depth) {
    static const gchar* const TEXTS[] = { "Agenda", "été ", "a &amp; b", "&lt;x&gt;", "line\nbreak", " ", "漢字", "&#10;", "tab\there", "" };
    static const gchar* const STYLES[] = { "b", "i u", "code", "h", "h2 mark", "b,i", "unknown", "", "c-danger c-warning", "sm lg mono serif" };
    gint n = g_rand_int_range(rnd, 0, 5);
    for (gint i = 0; i < n; i++) {
        if (depth < 3 && g_rand_int_range(rnd, 0, 3) == 0) {
            g_string_append(s, g_rand_int_range(rnd, 0, 10) == 0 ? "<span>" : "<span s=\"");
            if (s->str[s->len - 1] == '"') g_string_append_printf(s, "%s\">", PICK(rnd, STYLES));
            random_text_content(rnd, s, depth + 1);
            g_string_append(s, "</span>");
        } else if (g_rand_int_range(rnd, 0, 20) == 0) {
            g_string_append(s, "<other/>");
        } else {
            g_string_append(s, PICK(rnd, TEXTS));
        }
    }
}

static gchar* random_xml(GRand* rnd) {
    GString* s = g_string_new(g_rand_boolean(rnd) ? "<?xml version=\"1.0\"?>\n" : "");
    if (g_rand_int_range(rnd, 0, 30) == 0) {
        g_string_append(s, PICK(rnd, ((const gchar* const[]){ "<page/>", "", "  ", "<canvas", "text only", "<canvas version=\"1\"/>" })));
        return g_string_free(s, FALSE);
    }
    g_string_append(s, "<canvas version=\"1\">\n");
    gint n = g_rand_int_range(rnd, 0, 9);
    for (gint i = 0; i < n; i++) {
        switch (g_rand_int_range(rnd, 0, 6)) {
        case 0:
        case 1:
            g_string_append(s, "  <text");
            common_attrs(rnd, s);
            if (g_rand_int_range(rnd, 0, 4) == 0) g_string_append_printf(s, " align=\"%s\"", g_rand_boolean(rnd) ? "center" : "left");
            g_string_append_c(s, '>');
            random_text_content(rnd, s, 0);
            g_string_append(s, "</text>\n");
            break;
        case 2: {
            static const gchar* const SRC[] = { "media/0001.png", "", "media/a b.png", "x&amp;y.png", "media/0002.jpg" };
            static const gchar* const CROP[] = { "0.1,0.2,0.5,0.5", "0,1,0,0,0,5,0,5", "1,2,3", "", "0,0,1,1", "x,y,z,w", "0.0001,0,1,1" };
            g_string_append(s, "  <image");
            common_attrs(rnd, s);
            if (g_rand_int_range(rnd, 0, 8) != 0) g_string_append_printf(s, " src=\"%s\"", PICK(rnd, SRC));
            if (g_rand_boolean(rnd)) g_string_append_printf(s, " crop=\"%s\"", PICK(rnd, CROP));
            g_string_append(s, "/>\n");
            break;
        }
        case 3: {
            static const gchar* const TYPES[] = { "rect", "round_rect", "ellipse", "diamond", "line", "arrow", "freehand", "blob", "" };
            static const gchar* const FILLS[] = { "none", "solid", "sketch", "bad" };
            static const gchar* const PTS[] = { "1,2 3,4", "1,5,2,5 3,0,4,0", "", " 1,2", "1,2,3", "a,b 1.25,7", "1,2  3,4" };
            static const gchar* const LABELS[] = { "Box", "", "two\nlines", "a&amp;b", "&#10;x" };
            g_string_append(s, "  <shape");
            common_attrs(rnd, s);
            if (g_rand_int_range(rnd, 0, 6) != 0) g_string_append_printf(s, " type=\"%s\"", PICK(rnd, TYPES));
            if (g_rand_boolean(rnd)) g_string_append_printf(s, " stroke=\"%s\"", PICK(rnd, ((const gchar* const[]){ "accent", "", "#fff", "a&amp;b" })));
            if (g_rand_boolean(rnd)) g_string_append_printf(s, " fill=\"%s\"", PICK(rnd, FILLS));
            if (g_rand_boolean(rnd)) g_string_append_printf(s, " stroke_width=\"%s\"", PICK(rnd, NUMS));
            if (g_rand_boolean(rnd)) g_string_append_printf(s, " rough=\"%s\"", PICK(rnd, NUMS));
            if (g_rand_boolean(rnd)) g_string_append_printf(s, " points=\"%s\"", PICK(rnd, PTS));
            if (g_rand_boolean(rnd)) g_string_append_printf(s, " label=\"%s\"", PICK(rnd, LABELS));
            g_string_append(s, "/>\n");
            break;
        }
        case 4: {
            static const gchar* const CW[] = { "100,200", "50", "", "0,-5,300", "a,80", "60,60,60,60,60,60,60,60,60,60,60,60,60,60,60,60,60,60,60,60,60,60" };
            g_string_append(s, "  <table");
            common_attrs(rnd, s);
            g_string_append_printf(s, " rows=\"%s\" cols=\"%s\"", PICK(rnd, NUMS), PICK(rnd, NUMS));
            if (g_rand_boolean(rnd)) g_string_append_printf(s, " col_widths=\"%s\"", PICK(rnd, CW));
            g_string_append(s, ">");
            gint cells = g_rand_int_range(rnd, 0, 8);
            for (gint c = 0; c < cells; c++) {
                g_string_append_printf(s, "<cell row=\"%d\" col=\"%d\">", g_rand_int_range(rnd, -1, 5), g_rand_int_range(rnd, -1, 5));
                random_text_content(rnd, s, 2);
                g_string_append(s, "</cell>");
                if (g_rand_int_range(rnd, 0, 10) == 0) g_string_append(s, "<text>in table</text>");
            }
            g_string_append(s, "</table>\n");
            break;
        }
        default:
            g_string_append(s, PICK(rnd, ((const gchar* const[]){ "<unknown x=\"1\"/>", "stray text", "<!-- c -->", "<span>x</span>" })));
        }
    }
    if (g_rand_int_range(rnd, 0, 20) != 0) g_string_append(s, "</canvas>\n");
    if (g_rand_int_range(rnd, 0, 25) == 0) g_string_truncate(s, g_rand_int_range(rnd, 0, s->len + 1));
    return g_string_free(s, FALSE);
}

/* The same edit on both documents (blocks chosen by index) */
static void random_edit(GRand* rnd, CanvasDoc* dc, CanvasDoc* dr) {
    static const gchar* const TEXTS[] = { "hello", "", "été\nx", "\xff\xfe bad", "a<b>&", NULL };
    gint x = g_rand_int_range(rnd, -50, 1000), y = g_rand_int_range(rnd, -50, 1000);
    gint w = g_rand_int_range(rnd, -20, 600), h = g_rand_int_range(rnd, -20, 400);
    guint n = dc->blocks->len;
    CanvasBlock* bc = n ? g_ptr_array_index(dc->blocks, g_rand_int_range(rnd, 0, n)) : NULL;
    CanvasBlock* br = bc ? g_ptr_array_index(dr->blocks, g_ptr_array_find(dc->blocks, bc, NULL) ? 0 : 0) : NULL;
    if (bc != NULL) {
        guint at = 0;
        g_ptr_array_find(dc->blocks, bc, &at);
        br = g_ptr_array_index(dr->blocks, at);
    }
    gint a = g_rand_int_range(rnd, -2, 8), b = g_rand_int_range(rnd, -2, 8);
    switch (g_rand_int_range(rnd, 0, 16)) {
    case 0: {
        const gchar* t = PICK(rnd, TEXTS);
        c_canvas_doc_add_text(dc, x, y, w, t);
        canvas_doc_add_text(dr, x, y, w, t);
        break;
    }
    case 1: {
        const gchar* src = PICK(rnd, ((const gchar* const[]){ "media/0001.png", "a b.png", NULL, "x&y" }));
        c_canvas_doc_add_image(dc, x, y, w, h, src);
        canvas_doc_add_image(dr, x, y, w, h, src);
        break;
    }
    case 2: {
        CanvasShapeType t = g_rand_int_range(rnd, 0, 7);
        c_canvas_doc_add_shape(dc, x, y, w, h, t);
        canvas_doc_add_shape(dr, x, y, w, h, t);
        break;
    }
    case 3:
        c_canvas_doc_add_table(dc, x, y, a * 4 - 3, b * 4 - 3);
        canvas_doc_add_table(dr, x, y, a * 4 - 3, b * 4 - 3);
        break;
    case 4: {
        const gchar* t = PICK(rnd, TEXTS);
        c_canvas_table_set_cell(bc, a, b, t);
        canvas_table_set_cell(br, a, b, t);
        break;
    }
    case 5:
        c_canvas_table_set_col_width(bc, a, w);
        canvas_table_set_col_width(br, a, w);
        break;
    case 6:
        c_canvas_table_insert_row(bc, a);
        canvas_table_insert_row(br, a);
        break;
    case 7:
        c_canvas_table_insert_col(bc, a);
        canvas_table_insert_col(br, a);
        break;
    case 8:
        c_canvas_table_delete_row(bc, a);
        canvas_table_delete_row(br, a);
        break;
    case 9:
        c_canvas_table_delete_col(bc, a);
        canvas_table_delete_col(br, a);
        break;
    case 10: {
        gint s = g_rand_int_range(rnd, -3, 12), e = g_rand_int_range(rnd, -3, 14);
        guint styles = g_rand_int_range(rnd, 0, 4) == 0 ? 0 : (guint)g_rand_int_range(rnd, 1, 1 << 17);
        c_canvas_block_add_run(bc, s, e, styles);
        canvas_block_add_run(br, s, e, styles);
        break;
    }
    case 11:
        if (bc) same("remove", "-", g_strdup_printf("%d", c_canvas_doc_remove(dc, bc)), g_strdup_printf("%d", canvas_doc_remove(dr, br)));
        break;
    case 12:
        if (bc) {
            c_canvas_doc_raise(dc, bc);
            canvas_doc_raise(dr, br);
        }
        break;
    case 13:
        if (bc) {
            same("get_cell", "-", g_strdup(c_canvas_table_get_cell(bc, a, b)), g_strdup(canvas_table_get_cell(br, a, b)));
            same("col_width", "-", g_strdup_printf("%d", c_canvas_table_get_col_width(bc, a)),
                 g_strdup_printf("%d", canvas_table_get_col_width(br, a)));
        }
        break;
    case 14:
        if (bc) { /* fields the views set directly */
            bc->angle = br->angle = g_rand_double_range(rnd, -720, 720);
            bc->locked = br->locked = g_rand_boolean(rnd);
            bc->group = br->group = g_rand_int_range(rnd, -1, 3);
            bc->start_id = br->start_id = g_rand_int_range(rnd, -1, 4);
            bc->end_id = br->end_id = g_rand_int_range(rnd, -1, 4);
            bc->centered = br->centered = g_rand_boolean(rnd);
            if (bc->kind == CANVAS_BLOCK_IMAGE) {
                bc->crop_x = br->crop_x = g_rand_double(rnd) * 0.2;
                bc->crop_w = br->crop_w = g_rand_double_range(rnd, -0.1, 1.2);
                bc->crop_h = br->crop_h = g_rand_double_range(rnd, 0.5, 1.0);
            }
            if (bc->kind == CANVAS_BLOCK_SHAPE) {
                bc->fill_style = br->fill_style = g_rand_int_range(rnd, 0, 3);
                CanvasPoint p = { g_rand_double_range(rnd, -100, 100), g_rand_double_range(rnd, -100, 100) };
                g_array_append_val(bc->points, p);
                g_array_append_val(br->points, p);
                if (g_rand_boolean(rnd)) {
                    const gchar* label = PICK(rnd, ((const gchar* const[]){ "Label", "two\nlines", "<&>", "" }));
                    g_free(bc->text);
                    g_free(br->text);
                    bc->text = g_strdup(label);
                    br->text = g_strdup(label);
                }
            }
        }
        break;
    default:
        if (bc) { /* raise a block that is not in the document: nothing */
            CanvasDoc* other = canvas_doc_new();
            CanvasBlock* stranger = canvas_doc_add_text(other, 0, 0, 0, "x");
            same("remove_stranger", "-", g_strdup_printf("%d", c_canvas_doc_remove(dc, stranger)), g_strdup_printf("%d", canvas_doc_remove(dr, stranger)));
            c_canvas_doc_raise(dc, stranger);
            canvas_doc_raise(dr, stranger);
            canvas_doc_free(other);
        }
    }
}

/* Each side's directory as the same text */
static gchar* unroot(gchar* s, const gchar* root) {
    if (s == NULL) return NULL;
    gchar** parts = g_strsplit(s, root, -1);
    gchar* out = g_strjoinv("<root>", parts);
    g_strfreev(parts);
    g_free(s);
    return out;
}

static gchar* file_text(const gchar* path) {
    gchar* t = NULL;
    return g_file_get_contents(path, &t, NULL, NULL) ? t : g_strdup("(missing)");
}

static gint by_name(gconstpointer a, gconstpointer b) { return strcmp(*(gchar* const*)a, *(gchar* const*)b); }

static gchar* listing(const gchar* dir) {
    GString* s = g_string_new(NULL);
    GDir* d = g_dir_open(dir, 0, NULL);
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    for (const gchar* n; d && (n = g_dir_read_name(d)) != NULL;) g_ptr_array_add(names, g_strdup(n));
    if (d) g_dir_close(d);
    g_ptr_array_sort(names, by_name);
    for (guint i = 0; i < names->len; i++) g_string_append_printf(s, "%s ", (gchar*)g_ptr_array_index(names, i));
    g_ptr_array_free(names, TRUE);
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    if (argc < 3) return 2;
    GRand* rnd = g_rand_new_with_seed(atoi(argv[2]));
    const gchar* root = argv[1];

    for (gint k = 0; k < 40000; k++) {
        gchar* xml = random_xml(rnd);
        gssize len = g_rand_int_range(rnd, 0, 10) == 0 ? (gssize)g_rand_int_range(rnd, 0, strlen(xml) + 1) : -1;
        GError *ec = NULL, *er = NULL;
        CanvasDoc* dc = c_canvas_doc_parse(xml, len, &ec);
        CanvasDoc* dr = canvas_doc_parse(xml, len, &er);
        if (dc) parsed_ok++;
        same("parse", xml, g_strdup_printf("%s %s", doc_dump(dc), error_text(&ec)), g_strdup_printf("%s %s", doc_dump(dr), error_text(&er)));
        if (dc && dr) {
            for (gint e = g_rand_int_range(rnd, 0, 4) == 0 ? 0 : g_rand_int_range(rnd, 0, 12); e > 0; e--) random_edit(rnd, dc, dr);
            same("edited", xml, doc_dump(dc), doc_dump(dr));
            same("xml", xml, c_canvas_doc_to_xml(dc), canvas_doc_to_xml(dr));
            const gchar* prefix = PICK(rnd, ((const gchar* const[]){ NULL, "", "My Note.canvas/" }));
            same("md", xml, c_canvas_doc_to_markdown(dc, prefix), canvas_doc_to_markdown(dr, prefix));
            /* The written XML read back by both */
            gchar* back = canvas_doc_to_xml(dr);
            CanvasDoc* ac = c_canvas_doc_parse(back, -1, NULL);
            CanvasDoc* ar = canvas_doc_parse(back, -1, NULL);
            same("round_trip", back, doc_dump(ac), doc_dump(ar));
            c_canvas_doc_free(ac);
            canvas_doc_free(ar);
            g_free(back);
        }
        c_canvas_doc_free(dc);
        canvas_doc_free(dr);
        g_free(xml);
    }
    GError *ec = NULL, *er = NULL;
    same("parse_null", "-", g_strdup_printf("%p %s", (void*)c_canvas_doc_parse(NULL, -1, &ec), error_text(&ec)),
         g_strdup_printf("%p %s", (void*)canvas_doc_parse(NULL, -1, &er), error_text(&er)));
    same("xml_null", "-", c_canvas_doc_to_xml(NULL), canvas_doc_to_xml(NULL));

    /* Edits on empty documents */
    for (gint k = 0; k < 20000; k++) {
        CanvasDoc* dc = c_canvas_doc_new();
        CanvasDoc* dr = canvas_doc_new();
        for (gint e = g_rand_int_range(rnd, 0, 25); e > 0; e--) random_edit(rnd, dc, dr);
        same("built", "-", doc_dump(dc), doc_dump(dr));
        same("built_xml", "-", c_canvas_doc_to_xml(dc), canvas_doc_to_xml(dr));
        same("built_md", "-", c_canvas_doc_to_markdown(dc, "p/"), canvas_doc_to_markdown(dr, "p/"));
        c_canvas_doc_free(dc);
        canvas_doc_free(dr);
    }

    for (gint k = 0; k < 200000; k++) {
        gdouble a = g_rand_int_range(rnd, 0, 10) == 0 ? (g_rand_boolean(rnd) ? NAN : -INFINITY)
                    : g_rand_int_range(rnd, 0, 3) == 0 ? g_rand_int_range(rnd, -1080, 1080) + g_rand_int_range(rnd, -12, 13) * 0.01
                                                       : g_rand_double_range(rnd, -1e6, 1e6);
        same("angle", "-", g_strdup_printf("%.17g", c_canvas_doc_angle(a)), g_strdup_printf("%.17g", canvas_doc_angle(a)));
    }

    /* Notes on disk, in twin directories */
    for (gint k = 0; k < 1500; k++) {
        gchar* rc = g_strdup_printf("%s/c%d", root, k);
        gchar* rr = g_strdup_printf("%s/r%d", root, k);
        static const gchar* const NOTES[] = { "Note.canvas", "My Note.canvas", "plain", "a.canvas.canvas" };
        const gchar* note = PICK(rnd, NOTES);
        gchar* nc = g_build_filename(rc, note, NULL);
        gchar* nr = g_build_filename(rr, note, NULL);
        GError *gc = NULL, *gr = NULL;
        const gchar* title = PICK(rnd, ((const gchar* const[]){ "Title", "", NULL, "été \xff", "a<b>" }));
        gboolean make = g_rand_int_range(rnd, 0, 8) != 0;
        if (make) {
            gboolean okc = c_canvas_doc_create(nc, title, &gc);
            gboolean okr = canvas_doc_create(nr, title, &gr);
            same("create", note, unroot(g_strdup_printf("%d %s %s", okc, error_text(&gc), listing(nc)), rc),
                 unroot(g_strdup_printf("%d %s %s", okr, error_text(&gr), listing(nr)), rr));
        }
        /* Media files, some used */
        gint n_media = g_rand_int_range(rnd, 0, 5);
        for (gint i = 0; i < n_media; i++) {
            static const gchar* const MEDIA[] = { "0001.png", "0007.jpg", "-3.png", "abc.png", "99999999999999999999.png", "0002.png", "sub" };
            const gchar* m = PICK(rnd, MEDIA);
            for (gint side = 0; side < 2; side++) {
                gchar* dir = g_build_filename(side ? nr : nc, "media", NULL);
                g_mkdir_with_parents(dir, 0755);
                gchar* f = g_build_filename(dir, m, NULL);
                if (strcmp(m, "sub") == 0) g_mkdir_with_parents(f, 0755);
                else g_file_set_contents(f, "x", 1, NULL);
                g_free(f);
                g_free(dir);
            }
        }
        const gchar* ext = PICK(rnd, ((const gchar* const[]){ "png", ".jpg", "", NULL, "." }));
        same("media_path", note, c_canvas_doc_new_media_path(nc, ext), canvas_doc_new_media_path(nr, ext));
        /* Save a random page, load it back */
        if (make && g_rand_boolean(rnd)) {
            gchar* xml = random_xml(rnd);
            CanvasDoc* d = canvas_doc_parse(xml, -1, NULL);
            if (d != NULL) {
                if (g_rand_boolean(rnd)) canvas_doc_add_image(d, 1, 2, 3, 4, "media/0001.png");
                gboolean okc = c_canvas_doc_save(d, nc, &gc);
                gboolean okr = canvas_doc_save(d, nr, &gr);
                gchar* pc = g_build_filename(nc, "page.xml", NULL);
                gchar* pr = g_build_filename(nr, "page.xml", NULL);
                same("save", xml, g_strdup_printf("%d %s %s", okc, error_text(&gc), file_text(pc)),
                     g_strdup_printf("%d %s %s", okr, error_text(&gr), file_text(pr)));
                g_free(pc);
                g_free(pr);
                canvas_doc_free(d);
            }
            g_free(xml);
        }
        if (g_rand_int_range(rnd, 0, 10) == 0) { /* a broken page */
            gchar* pc = g_build_filename(nc, "page.xml", NULL);
            gchar* pr = g_build_filename(nr, "page.xml", NULL);
            g_file_set_contents(pc, "<page>", -1, NULL);
            g_file_set_contents(pr, "<page>", -1, NULL);
            g_free(pc);
            g_free(pr);
        }
        CanvasDoc* lc = c_canvas_doc_load(nc, &gc);
        CanvasDoc* lr = canvas_doc_load(nr, &gr);
        same("load", note, unroot(g_strdup_printf("%s %s", doc_dump(lc), error_text(&gc)), rc),
             unroot(g_strdup_printf("%s %s", doc_dump(lr), error_text(&gr)), rr));
        /* Exports, twice: the second takes "(2)" */
        for (gint e = 0; e < 2; e++) {
            gchar* xc = c_canvas_doc_export_markdown(nc, &gc);
            gchar* xr = canvas_doc_export_markdown(nr, &gr);
            same("export", note, unroot(g_strdup_printf("%s %s %s", xc ? xc : "-", error_text(&gc), xc ? file_text(xc) : ""), rc),
                 unroot(g_strdup_printf("%s %s %s", xr ? xr : "-", error_text(&gr), xr ? file_text(xr) : ""), rr));
            g_free(xc);
            g_free(xr);
        }
        const gchar* out_dir = g_rand_boolean(rnd) ? NULL : root;
        same("export_path", note, unroot(c_canvas_doc_export_path(nc, out_dir ? rc : NULL, "png"), rc),
             unroot(canvas_doc_export_path(nr, out_dir ? rr : NULL, "png"), rr));
        if (lc && lr) {
            same("prune", note, g_strdup_printf("%u %s", c_canvas_doc_prune_media(lc, nc), listing(g_build_filename(nc, "media", NULL))),
                 g_strdup_printf("%u %s", canvas_doc_prune_media(lr, nr), listing(g_build_filename(nr, "media", NULL))));
        }
        c_canvas_doc_free(lc);
        canvas_doc_free(lr);
        if (g_rand_int_range(rnd, 0, 4) == 0) { /* a file of the user's: the directory stays */
            gchar* fc = g_build_filename(nc, "notes.txt", NULL);
            gchar* fr = g_build_filename(nr, "notes.txt", NULL);
            g_file_set_contents(fc, "x", 1, NULL);
            g_file_set_contents(fr, "x", 1, NULL);
            g_free(fc);
            g_free(fr);
        }
        same("delete", note, g_strdup_printf("%d %s", c_canvas_doc_delete(nc), listing(rc)),
             g_strdup_printf("%d %s", canvas_doc_delete(nr), listing(rr)));
        g_free(nc);
        g_free(nr);
        g_free(rc);
        g_free(rr);
    }
    printf("%ld pages parsed, %ld blocks, %ld comparisons, %d differences\n", parsed_ok, blocks_seen, compared, failures);
    return failures != 0;
}

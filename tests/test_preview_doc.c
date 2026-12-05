/* Unit tests for src/preview/preview_doc.c (styled preview documents, tables). */
#include "preview/preview_doc.h"

#include <string.h>

/* Text of the characters [start, end) of the document */
static gchar* span_text(const PreviewDoc* doc, gint start, gint end) {
    const gchar* a = g_utf8_offset_to_pointer(doc->text->str, start);
    const gchar* b = g_utf8_offset_to_pointer(doc->text->str, end);
    return g_strndup(a, (gsize)(b - a));
}

/* Text of the first span with this style, NULL if none */
static gchar* styled(const PreviewDoc* doc, PreviewStyle style) {
    for (guint i = 0; i < doc->spans->len; i++) {
        const PreviewSpan* s = &g_array_index(doc->spans, PreviewSpan, i);
        if (s->style == style) {
            return span_text(doc, s->start, s->end);
        }
    }
    return NULL;
}

static void test_append_offsets(void) {
    g_autoptr(PreviewDoc) doc = preview_doc_new();
    preview_doc_append(doc, PREVIEW_STYLE_PLAIN, "héllo ");
    g_assert_cmpint(preview_doc_offset(doc), ==, 6);
    preview_doc_append(doc, PREVIEW_STYLE_BOLD, "wörld");
    g_assert_cmpint(preview_doc_offset(doc), ==, 11);
    g_assert_cmpuint(doc->spans->len, ==, 1); /* PLAIN is not stored */
    g_autofree gchar* bold = styled(doc, PREVIEW_STYLE_BOLD);
    g_assert_cmpstr(bold, ==, "wörld");
    /* Invalid UTF-8 is repaired, offsets stay in characters */
    preview_doc_append_len(doc, "a\xFF" "b", 3);
    g_assert_true(g_utf8_validate(doc->text->str, -1, NULL));
    g_assert_cmpint(preview_doc_offset(doc), ==, (gint)g_utf8_strlen(doc->text->str, -1));
    preview_doc_appendf(doc, PREVIEW_STYLE_NUMBER, "%d", 42);
    g_autofree gchar* num = styled(doc, PREVIEW_STYLE_NUMBER);
    g_assert_cmpstr(num, ==, "42");
    /* Empty spans are ignored */
    preview_doc_add_span(doc, 3, 3, PREVIEW_STYLE_DIM);
    g_assert_null(styled(doc, PREVIEW_STYLE_DIM));
}

static void test_card(void) {
    g_autoptr(PreviewDoc) doc = preview_doc_new();
    doc->label_width = 8;
    preview_doc_title(doc, "cert.pem", "Certificate · 1.2 kB");
    preview_doc_field(doc, "Subject", "CN=example");
    preview_doc_field(doc, "Empty", NULL);
    preview_doc_field(doc, "Names", "a.example\nb.example");
    preview_doc_section(doc, "Chain");
    preview_doc_item(doc, "root");
    preview_doc_note(doc, "1 more");
    g_assert_cmpstr(doc->text->str, ==,
                    "cert.pem\n"
                    "Certificate · 1.2 kB\n"
                    "\n"
                    "Subject  CN=example\n"
                    "Names    a.example\n"
                    "         b.example\n"
                    "\n"
                    "Chain\n"
                    "  root\n"
                    "1 more\n");
    g_autofree gchar* title = styled(doc, PREVIEW_STYLE_TITLE);
    g_assert_cmpstr(title, ==, "cert.pem");
    g_autofree gchar* section = styled(doc, PREVIEW_STYLE_SECTION);
    g_assert_cmpstr(section, ==, "Chain");
}

static void test_image_placeholder(void) {
    g_autoptr(PreviewDoc) doc = preview_doc_new();
    preview_doc_append(doc, PREVIEW_STYLE_PLAIN, "ab");
    GBytes* data = g_bytes_new_static("PNG", 3);
    preview_doc_add_image(doc, data, 100);
    g_bytes_unref(data);
    g_assert_cmpuint(doc->images->len, ==, 1);
    const PreviewImage* image = &g_array_index(doc->images, PreviewImage, 0);
    g_assert_cmpint(image->offset, ==, 2);
    g_assert_cmpint(image->max_width, ==, 100);
    g_assert_cmpint(preview_doc_offset(doc), ==, 3);
    g_assert_cmpstr(doc->text->str, ==, "ab" PREVIEW_DOC_IMAGE_CHAR);
}

static void test_pixels(void) {
    g_autoptr(PreviewDoc) doc = preview_doc_new();
    guint32 px[2 * 3] = {0};
    GBytes* data = g_bytes_new(px, sizeof(px));
    preview_doc_add_pixels(doc, data, 2, 3, 8, 50);
    preview_doc_add_pixels(doc, data, 2, 4, 8, 50); /* more rows than the bytes: dropped */
    preview_doc_add_pixels(doc, data, 3, 3, 8, 50); /* stride below the width: dropped */
    g_bytes_unref(data);
    g_assert_cmpuint(doc->images->len, ==, 1);
    const PreviewImage* image = &g_array_index(doc->images, PreviewImage, 0);
    g_assert_cmpint(image->width, ==, 2);
    g_assert_cmpint(image->height, ==, 3);
    g_assert_cmpint(image->stride, ==, 8);
    g_assert_cmpint(image->max_width, ==, 50);
    g_assert_cmpstr(doc->text->str, ==, PREVIEW_DOC_IMAGE_CHAR);
    /* Encoded images keep width 0 */
    GBytes* png = g_bytes_new_static("PNG", 3);
    preview_doc_add_image(doc, png, 10);
    g_bytes_unref(png);
    g_assert_cmpint(g_array_index(doc->images, PreviewImage, 1).width, ==, 0);
}

static void test_font_span(void) {
    g_autoptr(PreviewDoc) doc = preview_doc_new();
    preview_doc_append(doc, PREVIEW_STYLE_PLAIN, "Sample");
    preview_doc_add_font_span(doc, 0, 6, "DejaVu Sans, Bold 24");
    preview_doc_add_font_file(doc, "/tmp/font.ttf");
    const PreviewSpan* s = &g_array_index(doc->spans, PreviewSpan, 0);
    g_assert_cmpint(s->style, ==, PREVIEW_STYLE_FONT);
    g_assert_cmpstr(s->arg, ==, "DejaVu Sans, Bold 24");
    g_assert_cmpuint(doc->font_files->len, ==, 1);
}

static void test_text_width(void) {
    g_assert_cmpuint(preview_text_width("abc"), ==, 3);
    g_assert_cmpuint(preview_text_width("日本"), ==, 4);
    g_assert_cmpuint(preview_text_width("e\xCC\x81"), ==, 1); /* e + combining acute */
    g_assert_cmpuint(preview_text_width(""), ==, 0);
    /* Invalid UTF-8: one column per byte, never past the end */
    g_assert_cmpuint(preview_text_width("m\xE2x"), ==, 3);
    g_assert_cmpuint(preview_text_width("ab\xF0"), ==, 3);
    g_assert_cmpuint(preview_text_width("\xE2\x82"), ==, 2);
    g_assert_cmpuint(preview_text_width("\xFF\xE2\x82\xAC"), ==, 2); /* bad byte + € */
}

static void test_numbers(void) {
    g_assert_true(preview_cell_is_number("12"));
    g_assert_true(preview_cell_is_number("-3.5"));
    g_assert_true(preview_cell_is_number("1,234"));
    g_assert_true(preview_cell_is_number("45%"));
    g_assert_true(preview_cell_is_number("1e9"));
    g_assert_true(preview_cell_is_number(".5"));
    g_assert_true(preview_cell_is_number("$10"));
    g_assert_true(preview_cell_is_number("€10"));
    g_assert_true(preview_cell_is_number("£5")); /* £ is two bytes, € three */
    g_assert_false(preview_cell_is_number("£"));
    g_assert_false(preview_cell_is_number(""));
    g_assert_false(preview_cell_is_number("abc"));
    g_assert_false(preview_cell_is_number("2026-01-01"));
    g_assert_false(preview_cell_is_number("1e"));
    g_assert_false(preview_cell_is_number("-"));
}

static void test_table(void) {
    g_autoptr(PreviewTable) t = preview_table_new(3);
    const gchar* header[] = { "name", "qty", "note" };
    preview_table_set_header(t, header);
    const gchar* r1[] = { "apple", "12", "red\nfruit" };
    const gchar* r2[] = { "kiwi", "3" };
    preview_table_add_row(t, r1, 3);
    preview_table_add_row(t, r2, 2);
    g_assert_cmpuint(preview_table_get_n_rows(t), ==, 2);
    g_autoptr(PreviewDoc) doc = preview_doc_new();
    preview_doc_add_table(doc, t);
    g_assert_true(doc->monospace);
    g_assert_false(doc->wrap);
    g_assert_cmpstr(doc->text->str, ==,
                    "name  │ qty │ note\n"
                    "──────┼─────┼──────────\n"
                    "apple │  12 │ red fruit\n"
                    "kiwi  │   3 │ \n");
    g_autofree gchar* header_text = styled(doc, PREVIEW_STYLE_HEADER);
    g_assert_cmpstr(header_text, ==, "name");
    g_autofree gchar* number = styled(doc, PREVIEW_STYLE_NUMBER);
    g_assert_cmpstr(number, ==, "12");
    g_autofree gchar* zebra = styled(doc, PREVIEW_STYLE_ROW_ALT);
    g_assert_cmpstr(zebra, ==, "kiwi  │   3 │ \n");
}

static void test_table_row_numbers_and_cut(void) {
    g_autoptr(PreviewTable) t = preview_table_new(1);
    preview_table_set_row_numbers(t, TRUE);
    preview_table_set_max_cell_width(t, 5);
    for (gint i = 0; i < 10; i++) {
        const gchar* cell[] = { i == 0 ? "abcdefgh" : "x" };
        preview_table_add_row(t, cell, 1);
    }
    g_autoptr(PreviewDoc) doc = preview_doc_new();
    preview_doc_add_table(doc, t);
    gchar** lines = g_strsplit(doc->text->str, "\n", -1);
    g_assert_cmpstr(lines[0], ==, " 1 │ abcd…");
    g_assert_cmpstr(lines[9], ==, "10 │ x");
    g_strfreev(lines);
}

static void test_source_doc(void) {
    g_autoptr(PreviewDoc) doc = preview_doc_new_source(PREVIEW_DOC_HTML, g_strdup("<p>é</p>"));
    g_assert_cmpint(doc->format, ==, PREVIEW_DOC_HTML);
    g_assert_cmpstr(doc->text->str, ==, "<p>é</p>");
    g_assert_cmpint(doc->n_chars, ==, 8);
}

static void test_paragraph_span(void) {
    g_autoptr(PreviewDoc) doc = preview_doc_new();
    preview_doc_append(doc, PREVIEW_STYLE_PLAIN, "Centred\n");
    PreviewParagraph p = { PREVIEW_ALIGN_CENTER, 24, 0, -12, 6, 8 };
    preview_doc_add_paragraph_span(doc, 0, 8, &p);
    const PreviewSpan* span = &g_array_index(doc->spans, PreviewSpan, 0);
    g_assert_cmpint(span->style, ==, PREVIEW_STYLE_PARAGRAPH);
    PreviewParagraph back;
    g_assert_true(preview_paragraph_parse(span->arg, &back));
    g_assert_cmpint(back.align, ==, PREVIEW_ALIGN_CENTER);
    g_assert_cmpint(back.left, ==, 24);
    g_assert_cmpint(back.indent, ==, -12);
    g_assert_cmpint(back.below, ==, 8);
    g_assert_false(preview_paragraph_parse("1 2 3", &back));
    g_assert_false(preview_paragraph_parse("9 0 0 0 0 0", &back));
    g_assert_false(preview_paragraph_parse(NULL, &back));
}

static void test_append_doc(void) {
    g_autoptr(PreviewDoc) a = preview_doc_new();
    preview_doc_append(a, PREVIEW_STYLE_BOLD, "héad ");
    g_autoptr(PreviewDoc) b = preview_doc_new();
    preview_doc_append(b, PREVIEW_STYLE_ITALIC, "bödy");
    preview_doc_add_arg_span(b, 0, 4, PREVIEW_STYLE_COLOR, "#c00000");
    GBytes* png = g_bytes_new_static("png", 3);
    preview_doc_add_image(b, png, 100);
    g_bytes_unref(png);
    preview_doc_append_doc(a, b);
    g_assert_cmpstr(a->text->str, ==, "héad bödy" PREVIEW_DOC_IMAGE_CHAR);
    g_assert_cmpint(preview_doc_offset(a), ==, 10);
    g_autofree gchar* italic = styled(a, PREVIEW_STYLE_ITALIC);
    g_assert_cmpstr(italic, ==, "bödy");
    const PreviewSpan* color = &g_array_index(a->spans, PreviewSpan, 2);
    g_assert_cmpint(color->style, ==, PREVIEW_STYLE_COLOR);
    g_assert_cmpstr(color->arg, ==, "#c00000");
    g_assert_cmpint(color->start, ==, 5);
    g_assert_cmpint(g_array_index(a->images, PreviewImage, 0).offset, ==, 9);
}

static void test_colors(void) {
    guint32 rgb = 0;
    g_assert_true(preview_color_parse("#1F3864", &rgb));
    g_assert_cmphex(rgb, ==, 0x1F3864);
    g_assert_true(preview_color_parse("c00000", &rgb));
    g_assert_cmphex(rgb, ==, 0xC00000);
    g_assert_false(preview_color_parse("#12345", &rgb));
    g_assert_false(preview_color_parse("#1234567", &rgb));
    g_assert_false(preview_color_parse("auto", &rgb));
    g_autofree gchar* text = preview_color_format(0x0a0B0c);
    g_assert_cmpstr(text, ==, "#0a0b0c");
    g_assert_cmpfloat_with_epsilon(preview_color_contrast(0x000000, 0xFFFFFF), 21.0, 0.01);
    g_assert_cmpfloat_with_epsilon(preview_color_contrast(0x777777, 0x777777), 1.0, 0.01);

    const guint32 dark_bg = 0x121314, dark_fg = 0xD4D4D4, light_bg = 0xFFFFFF, light_fg = 0x1E1E1E;
    /* Readable colours are kept */
    g_assert_cmphex(preview_color_readable(0xFFC000, dark_bg, dark_fg), ==, 0xFFC000);
    g_assert_cmphex(preview_color_readable(0x1F3864, light_bg, light_fg), ==, 0x1F3864);
    /* Black text on a dark theme is the theme's text */
    g_assert_cmphex(preview_color_readable(0x000000, dark_bg, dark_fg), ==, dark_fg);
    g_assert_cmphex(preview_color_readable(0xFFFFFF, light_bg, light_fg), ==, light_fg);
    /* A dark blue heading is lightened, and stays blue */
    guint32 blue = preview_color_readable(0x1F3864, dark_bg, dark_fg);
    g_assert_cmpfloat(preview_color_contrast(blue, dark_bg), >=, 4.5);
    g_assert_cmpuint(blue & 0xFF, >, (blue >> 16) & 0xFF);
    /* A yellow on white is darkened */
    guint32 yellow = preview_color_readable(0xFFFF00, light_bg, light_fg);
    g_assert_cmpfloat(preview_color_contrast(yellow, light_bg), >=, 4.5);
}

static void test_symbol_text(void) {
    gchar* t = preview_symbol_text("\xEF\x82\xA7", NULL); /* U+F0A7: Wingdings square */
    g_assert_cmpstr(t, ==, "▪");
    g_free(t);
    t = preview_symbol_text("\xC2\xB7", "Symbol");
    g_assert_cmpstr(t, ==, "•");
    g_free(t);
    t = preview_symbol_text("o", "Courier New");
    g_assert_cmpstr(t, ==, "◦");
    g_free(t);
    t = preview_symbol_text("–", "Calibri");
    g_assert_cmpstr(t, ==, "–");
    g_free(t);
    t = preview_symbol_text(NULL, NULL);
    g_assert_cmpstr(t, ==, "•");
    g_free(t);
}

static void test_folds(void) {
    g_autoptr(PreviewFold) fold = preview_fold_new(2);
    g_assert_false(preview_fold_is_folded(fold, "$", 0, 2));
    g_assert_false(preview_fold_is_folded(fold, "$.a", 1, 2));
    g_assert_true(preview_fold_is_folded(fold, "$.a.b", 2, 2));
    g_assert_false(preview_fold_is_folded(NULL, "$.a.b", 2, PREVIEW_FOLD_OPEN));
    preview_fold_toggle(fold, "$.a.b");
    g_assert_false(preview_fold_is_folded(fold, "$.a.b", 2, 2));

    g_autofree gchar* sig = preview_fold_signature(fold);
    g_autoptr(PreviewFold) copy = preview_fold_copy(fold);
    g_autofree gchar* copy_sig = preview_fold_signature(copy);
    g_assert_cmpstr(sig, ==, copy_sig);
    preview_fold_toggle(copy, "$.a.b");
    g_autofree gchar* other = preview_fold_signature(copy);
    g_assert_cmpstr(sig, !=, other);
    g_autoptr(PreviewFold) plain = preview_fold_new(PREVIEW_FOLD_AUTO);
    g_autofree gchar* empty = preview_fold_signature(plain);
    g_assert_cmpstr(empty, ==, "");

    /* Innermost block at an offset; offsets move with preview_doc_append_doc() */
    g_autoptr(PreviewDoc) body = preview_doc_new();
    preview_doc_append_len(body, "{\n  a: {\n  }\n}", -1);
    preview_doc_add_fold(body, 2, 11, "$.a", FALSE);
    preview_doc_add_fold(body, 0, 13, "$", FALSE);
    g_assert_cmpstr(preview_doc_fold_at(body, 4)->id, ==, "$.a");
    g_assert_cmpstr(preview_doc_fold_at(body, 12)->id, ==, "$");
    g_assert_null(preview_doc_fold_at(body, 20));
    g_autoptr(PreviewDoc) doc = preview_doc_new();
    preview_doc_append_len(doc, "héader\n", -1);
    preview_doc_append_doc(doc, body);
    g_assert_cmpint(preview_doc_fold_find(doc, "$.a")->start, ==, 9);
    g_assert_null(preview_doc_fold_find(doc, "$.b"));
    g_assert_cmpuint(preview_doc_size(doc), >, doc->text->len);
}

static void test_paths(void) {
    g_autoptr(PreviewDoc) body = preview_doc_new();
    g_assert_null(preview_doc_path_at(body, 0));
    preview_doc_append_len(body, "{\n  a: 1,\n  b: 2\n}", -1);
    preview_doc_add_path(body, 0, "$");
    preview_doc_add_path(body, 2, "$.a");
    preview_doc_add_path(body, 10, "$.b");
    preview_doc_add_path(body, 17, "$");
    g_assert_cmpstr(preview_doc_path_at(body, 0), ==, "$");
    g_assert_cmpstr(preview_doc_path_at(body, 2), ==, "$.a");
    g_assert_cmpstr(preview_doc_path_at(body, 9), ==, "$.a");
    g_assert_cmpstr(preview_doc_path_at(body, 12), ==, "$.b");
    g_assert_cmpstr(preview_doc_path_at(body, 99), ==, "$");
    g_autoptr(PreviewDoc) doc = preview_doc_new();
    preview_doc_append_len(doc, "héader\n", -1);
    preview_doc_append_doc(doc, body);
    g_assert_null(preview_doc_path_at(doc, 3));
    g_assert_cmpstr(preview_doc_path_at(doc, 9), ==, "$.a");
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preview_doc/append_offsets", test_append_offsets);
    g_test_add_func("/preview_doc/card", test_card);
    g_test_add_func("/preview_doc/image_placeholder", test_image_placeholder);
    g_test_add_func("/preview_doc/pixels", test_pixels);
    g_test_add_func("/preview_doc/font_span", test_font_span);
    g_test_add_func("/preview_doc/text_width", test_text_width);
    g_test_add_func("/preview_doc/numbers", test_numbers);
    g_test_add_func("/preview_doc/table", test_table);
    g_test_add_func("/preview_doc/table_row_numbers_and_cut", test_table_row_numbers_and_cut);
    g_test_add_func("/preview_doc/source_doc", test_source_doc);
    g_test_add_func("/preview_doc/paragraph_span", test_paragraph_span);
    g_test_add_func("/preview_doc/append_doc", test_append_doc);
    g_test_add_func("/preview_doc/folds", test_folds);
    g_test_add_func("/preview_doc/paths", test_paths);
    g_test_add_func("/preview_doc/colors", test_colors);
    g_test_add_func("/preview_doc/symbol_text", test_symbol_text);
    return g_test_run();
}

/* Unit tests for src/office/odp_reader.c, odp_styles.c, odp_geometry.c and
 * odp_text.c: OpenDocument presentations as slides. */
#include "office/odp_reader.h"
#include "office/odp_geometry.h"
#include "office/odp_styles.h"

#include <glib/gstdio.h>
#include <math.h>
#include <string.h>

#include "zip_builder.h"

#define NS "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" " \
           "xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" " \
           "xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" " \
           "xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" " \
           "xmlns:draw=\"urn:oasis:names:tc:opendocument:xmlns:drawing:1.0\" " \
           "xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" " \
           "xmlns:xlink=\"http://www.w3.org/1999/xlink\" " \
           "xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" " \
           "xmlns:presentation=\"urn:oasis:names:tc:opendocument:xmlns:presentation:1.0\""

/* A 1x1 PNG */
static const guint8 PNG[] = {
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
};

static const gchar STYLES[] =
    "<office:document-styles " NS ">"
    "<office:font-face-decls><style:font-face style:name=\"Body1\" svg:font-family=\"'DejaVu Sans', Arial\"/>"
    "</office:font-face-decls>"
    "<office:styles>"
    "<style:default-style style:family=\"graphic\"><style:graphic-properties draw:fill-color=\"#729fcf\"/>"
    "<style:text-properties style:font-name=\"Body1\" fo:font-size=\"24pt\" style:use-window-font-color=\"true\"/>"
    "</style:default-style>"
    "<style:style style:name=\"standard\" style:family=\"graphic\"><style:graphic-properties draw:stroke=\"solid\" "
    "svg:stroke-color=\"#3465a4\" draw:fill=\"solid\" draw:fill-color=\"#729fcf\"/></style:style>"
    "<draw:fill-image draw:name=\"Dots\" xlink:href=\"Pictures/dot.png\"/>"
    "<table:table-template table:name=\"blue\"><table:first-row table:style-name=\"head\"/>"
    "<table:body table:style-name=\"cell\"/></table:table-template>"
    "<style:style style:name=\"head\" style:family=\"table-cell\"><style:graphic-properties draw:fill=\"solid\" "
    "draw:fill-color=\"#5983b0\"/><style:paragraph-properties fo:border=\"0.03cm solid #ffffff\"/>"
    "<style:text-properties fo:color=\"#ffffff\"/></style:style>"
    "<style:style style:name=\"cell\" style:family=\"table-cell\"><style:graphic-properties draw:fill=\"solid\" "
    "draw:fill-color=\"#dee6ef\"/></style:style>"
    "</office:styles>"
    "<office:automatic-styles>"
    "<style:page-layout style:name=\"PM1\"><style:page-layout-properties fo:page-width=\"25.4cm\" "
    "fo:page-height=\"19.05cm\"/></style:page-layout>"
    "<style:style style:name=\"Mdp1\" style:family=\"drawing-page\"><style:drawing-page-properties draw:fill=\"solid\" "
    "draw:fill-color=\"#102030\" presentation:display-footer=\"true\" presentation:display-page-number=\"true\"/>"
    "</style:style>"
    "<style:style style:name=\"Mgr1\" style:family=\"graphic\" style:parent-style-name=\"standard\">"
    "<style:graphic-properties draw:stroke=\"none\" draw:fill-color=\"#ff0000\" draw:opacity=\"20%\"/></style:style>"
    "<style:style style:name=\"Mgr2\" style:family=\"graphic\" style:parent-style-name=\"standard\">"
    "<style:graphic-properties draw:stroke=\"none\" draw:fill=\"bitmap\" draw:fill-image-name=\"Dots\" "
    "style:repeat=\"repeat\" draw:fill-image-width=\"0.254cm\" draw:fill-image-height=\"0.254cm\" "
    "draw:shadow=\"visible\" draw:shadow-opacity=\"50%\"/></style:style>"
    "</office:automatic-styles>"
    "<office:master-styles><style:master-page style:name=\"Deep\" style:page-layout-name=\"PM1\" "
    "draw:style-name=\"Mdp1\">"
    "<draw:rect draw:style-name=\"Mgr1\" svg:x=\"0cm\" svg:y=\"0cm\" svg:width=\"2.54cm\" svg:height=\"2.54cm\"/>"
    "<draw:custom-shape draw:style-name=\"Mgr2\" svg:x=\"2.54cm\" svg:y=\"0cm\" svg:width=\"2.54cm\" "
    "svg:height=\"2.54cm\"><draw:enhanced-geometry svg:viewBox=\"0 0 21600 21600\" draw:type=\"ellipse\" "
    "draw:enhanced-path=\"U 10800 10800 10800 10800 0 360 Z N\"/></draw:custom-shape>"
    "<draw:frame presentation:style-name=\"Deep-title\" svg:x=\"1cm\" svg:y=\"1cm\" svg:width=\"20cm\" "
    "svg:height=\"3cm\" presentation:class=\"title\" presentation:placeholder=\"true\"><draw:text-box/></draw:frame>"
    "<draw:frame presentation:style-name=\"Deep-outline1\" svg:x=\"2cm\" svg:y=\"5cm\" svg:width=\"21cm\" "
    "svg:height=\"12cm\" presentation:class=\"outline\" presentation:placeholder=\"true\"><draw:text-box/>"
    "</draw:frame>"
    "<draw:frame presentation:style-name=\"Deep-title\" svg:x=\"1cm\" svg:y=\"18cm\" svg:width=\"10cm\" "
    "svg:height=\"1cm\" presentation:class=\"footer\"><draw:text-box><text:p><presentation:footer/></text:p>"
    "</draw:text-box></draw:frame>"
    "<draw:frame presentation:style-name=\"Deep-title\" svg:x=\"20cm\" svg:y=\"18cm\" svg:width=\"4cm\" "
    "svg:height=\"1cm\" presentation:class=\"page-number\"><draw:text-box><text:p><text:page-number>&lt;number&gt;"
    "</text:page-number></text:p></draw:text-box></draw:frame>"
    "</style:master-page></office:master-styles>"
    "</office:document-styles>";

static const gchar CONTENT[] =
    "<office:document-content " NS ">"
    "<office:automatic-styles>"
    "<style:style style:name=\"Deep-title\" style:family=\"presentation\"><style:graphic-properties "
    "draw:stroke=\"none\" draw:fill=\"none\" draw:textarea-vertical-align=\"middle\" style:shrink-to-fit=\"true\"/>"
    "<style:paragraph-properties fo:text-align=\"center\"/><style:text-properties fo:font-size=\"40pt\" "
    "fo:font-weight=\"bold\"/></style:style>"
    "<style:style style:name=\"Deep-outline1\" style:family=\"presentation\"><style:graphic-properties "
    "draw:stroke=\"none\" draw:fill=\"none\"><text:list-style style:name=\"Deep-outline1\">"
    "<text:list-level-style-bullet text:level=\"1\" text:bullet-char=\"●\"><style:list-level-properties "
    "text:space-before=\"0.3cm\" text:min-label-width=\"0.9cm\"/><style:text-properties fo:font-size=\"45%\"/>"
    "</text:list-level-style-bullet><text:list-level-style-bullet text:level=\"2\" text:bullet-char=\"–\">"
    "<style:list-level-properties text:space-before=\"1.5cm\" text:min-label-width=\"0.9cm\"/>"
    "</text:list-level-style-bullet></text:list-style></style:graphic-properties>"
    "<style:paragraph-properties fo:margin-top=\"0.5cm\"/><style:text-properties fo:font-size=\"32pt\" "
    "fo:color=\"#eeeeee\"/></style:style>"
    "<style:style style:name=\"Deep-outline2\" style:family=\"presentation\" style:parent-style-name=\"Deep-outline1\">"
    "<style:text-properties fo:font-size=\"80%\"/></style:style>"
    "<style:style style:name=\"pr1\" style:family=\"presentation\" style:parent-style-name=\"Deep-title\"/>"
    "<style:style style:name=\"pr2\" style:family=\"presentation\" style:parent-style-name=\"Deep-outline1\"/>"
    "<style:style style:name=\"T1\" style:family=\"text\"><style:text-properties fo:font-style=\"italic\" "
    "fo:color=\"#ffcc00\" style:text-position=\"super 58%\"/></style:style>"
    "<style:style style:name=\"gr1\" style:family=\"graphic\" style:parent-style-name=\"standard\">"
    "<style:graphic-properties draw:fill-color=\"#000080\" draw:stroke=\"dash\" svg:stroke-width=\"0.1cm\"/>"
    "</style:style>"
    "<style:style style:name=\"gr2\" style:family=\"graphic\" style:parent-style-name=\"standard\"/>"
    "<style:style style:name=\"gr3\" style:family=\"graphic\"><style:graphic-properties draw:stroke=\"none\" "
    "draw:fill=\"none\"/></style:style>"
    "<text:list-style style:name=\"N1\"><text:list-level-style-number text:level=\"1\" style:num-format=\"i\" "
    "style:num-suffix=\".\" text:start-value=\"3\"><style:list-level-properties text:min-label-width=\"1cm\"/>"
    "</text:list-level-style-number></text:list-style>"
    "</office:automatic-styles>"
    "<office:body><office:presentation>"
    "<presentation:footer-decl presentation:name=\"ftr1\">Lookin talks</presentation:footer-decl>"
    "<draw:page draw:name=\"one\" draw:master-page-name=\"Deep\" presentation:use-footer-name=\"ftr1\">"
    "<draw:frame presentation:style-name=\"pr1\" svg:x=\"1cm\" svg:y=\"1cm\" svg:width=\"20cm\" svg:height=\"3cm\" "
    "presentation:class=\"title\"><draw:text-box><text:p>Deep <text:span text:style-name=\"T1\">dive</text:span>"
    "</text:p></draw:text-box></draw:frame>"
    "<draw:frame presentation:style-name=\"pr2\" svg:x=\"2cm\" svg:y=\"5cm\" svg:width=\"21cm\" svg:height=\"12cm\" "
    "presentation:class=\"outline\"><draw:text-box><text:list><text:list-item><text:p>First   point</text:p>"
    "<text:list><text:list-item><text:p>Detail<text:s text:c=\"2\"/>here</text:p></text:list-item></text:list>"
    "</text:list-item></text:list><text:list text:style-name=\"N1\"><text:list-item><text:p>Third</text:p>"
    "</text:list-item><text:list-item><text:p>Fourth</text:p></text:list-item></text:list>"
    "<text:list text:style-name=\"N1\" text:continue-numbering=\"true\"><text:list-item><text:p>Fifth</text:p>"
    "</text:list-item></text:list><text:list text:style-name=\"N1\"><text:list-item><text:p>Again</text:p>"
    "</text:list-item></text:list></draw:text-box>"
    "</draw:frame>"
    "<draw:custom-shape draw:style-name=\"gr1\" svg:width=\"4cm\" svg:height=\"2cm\" "
    "draw:transform=\"rotate (-1.5707963267949) translate (10cm 2cm)\"><text:p>Turned</text:p>"
    "<draw:enhanced-geometry svg:viewBox=\"0 0 21600 21600\" draw:type=\"isosceles-triangle\" "
    "draw:modifiers=\"5400\" draw:enhanced-path=\"M ?f0 0 L 21600 21600 0 21600 Z N\">"
    "<draw:equation draw:name=\"f0\" draw:formula=\"$0 \"/></draw:enhanced-geometry></draw:custom-shape>"
    "<draw:path draw:style-name=\"gr2\" svg:x=\"1cm\" svg:y=\"15cm\" svg:width=\"3cm\" svg:height=\"1cm\" "
    "svg:viewBox=\"0 0 3000 1000\" svg:d=\"M0 1000c1000-1000 2000-1000 3000 0\"/>"
    "<draw:line draw:style-name=\"gr2\" svg:x1=\"5cm\" svg:y1=\"16cm\" svg:x2=\"3cm\" svg:y2=\"15cm\"/>"
    "<draw:frame draw:style-name=\"gr2\" svg:x=\"12cm\" svg:y=\"10cm\" svg:width=\"8cm\" svg:height=\"2cm\">"
    "<table:table table:template-name=\"blue\" table:use-first-row-styles=\"true\">"
    "<table:table-column table:number-columns-repeated=\"2\"/>"
    "<table:table-row><table:table-cell table:number-columns-spanned=\"2\"><text:p>Head</text:p></table:table-cell>"
    "<table:covered-table-cell/></table:table-row>"
    "<table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p>"
    "</table:table-cell></table:table-row></table:table></draw:frame>"
    "<draw:frame draw:style-name=\"gr3\" svg:x=\"20cm\" svg:y=\"14cm\" svg:width=\"2cm\" svg:height=\"2cm\">"
    "<draw:image xlink:href=\"Pictures/chart.svm\"/><draw:image xlink:href=\"Pictures/dot.png\"/></draw:frame>"
    "<presentation:notes><draw:page-thumbnail/><draw:frame presentation:class=\"notes\"><draw:text-box>"
    "<text:p>Say hello</text:p></draw:text-box></draw:frame></presentation:notes>"
    "</draw:page>"
    "</office:presentation></office:body></office:document-content>";

static gchar* write_odp(const gchar* content, const gchar* styles) {
    ZipBuilder* zb = zip_builder_new(FALSE);
    zip_builder_add(zb, "mimetype", "application/vnd.oasis.opendocument.presentation", FALSE);
    zip_builder_add(zb, "content.xml", content, TRUE);
    if (styles != NULL) {
        zip_builder_add(zb, "styles.xml", styles, TRUE);
    }
    zip_builder_add_full(zb, "Pictures/dot.png", PNG, sizeof PNG, FALSE, 0);
    GBytes* bytes = zip_builder_finish(zb);
    gchar* path = NULL;
    gint fd = g_file_open_tmp("odp-XXXXXX.odp", &path, NULL);
    g_assert_cmpint(fd, >=, 0);
    close(fd);
    g_assert_true(g_file_set_contents(path, g_bytes_get_data(bytes, NULL), (gssize)g_bytes_get_size(bytes), NULL));
    g_bytes_unref(bytes);
    return path;
}

static const SlideShape* shape_with_text(const Slide* slide, const gchar* prefix) {
    for (guint i = 0; i < slide->shapes->len; i++) {
        const SlideShape* s = g_ptr_array_index(slide->shapes, i);
        gchar* text = slide_shape_text(s);
        gboolean match = g_str_has_prefix(text, prefix);
        g_free(text);
        if (match) {
            return s;
        }
    }
    return NULL;
}

static const SlideParagraph* para(const SlideShape* s, guint i) {
    return g_ptr_array_index(s->paragraphs, i);
}

static const SlideRun* run(const SlideShape* s, guint p, guint r) {
    return g_ptr_array_index(para(s, p)->runs, r);
}

/* ---- Values and styles ---- */

static void test_values(void) {
    g_assert_cmpfloat_with_epsilon(odp_length("2.54cm", 0), 72, 1e-9);
    g_assert_cmpfloat_with_epsilon(odp_length("25.4mm", 0), 72, 1e-9);
    g_assert_cmpfloat_with_epsilon(odp_length("1in", 0), 72, 1e-9);
    g_assert_cmpfloat(odp_length("12pt", 0), ==, 12);
    g_assert_cmpfloat(odp_length("wide", 5), ==, 5);
    g_assert_cmpfloat(odp_length(NULL, 7), ==, 7);
    g_assert_cmphex(odp_color("#1a2B3c", 0), ==, 0x1A2B3C);
    g_assert_cmphex(odp_color("red", 9), ==, 9);
    g_assert_cmpfloat(odp_percent("45%"), ==, 0.45);
    g_assert_cmpfloat(odp_percent("12pt"), ==, -1);
    gchar* family = odp_first_family("'Noto Sans', Arial");
    g_assert_cmpstr(family, ==, "Noto Sans");
    g_free(family);
}

static void test_styles(void) {
    GError* error = NULL;
    g_autoptr(OdpNode) root = odp_node_parse_text(STYLES, -1, &error);
    g_assert_no_error(error);
    g_autoptr(OdpNode) content = odp_node_parse_text(CONTENT, -1, &error);
    g_assert_no_error(error);
    g_autoptr(OdpStyles) styles = odp_styles_new();
    odp_styles_add(styles, root);
    odp_styles_add(styles, content);
    gdouble w = 0, h = 0;
    g_assert_true(odp_styles_page_size(styles, "Deep", &w, &h));
    g_assert_cmpfloat_with_epsilon(w, 720, 1e-9);
    g_assert_cmpfloat_with_epsilon(h, 540, 1e-9);
    g_assert_cmpstr(odp_styles_font(styles, "Body1"), ==, "DejaVu Sans");
    g_assert_cmpstr(styles->first_master, ==, "Deep");
    g_assert_cmpstr(odp_styles_template_part(styles, "blue", "first-row"), ==, "head");

    /* Parents, then the defaults; relative sizes */
    OdpCascade c = { { 0 }, 0 };
    odp_cascade_add(&c, styles, "presentation", "Deep-outline2");
    odp_cascade_add_default(&c, styles, "graphic");
    g_assert_cmpfloat_with_epsilon(odp_cascade_font_size(&c, 18), 25.6, 1e-9);
    g_assert_cmpstr(odp_cascade_get(&c, "fo:color"), ==, "#eeeeee");
    g_assert_cmpstr(odp_cascade_get(&c, "style:font-name"), ==, "Body1");
    g_assert_null(odp_cascade_get_explicit(&c, "style:font-name"));
    const OdpList* list = odp_styles_style_list(styles, "presentation", "Deep-outline2");
    g_assert_nonnull(list);
    g_assert_cmpstr(list->levels[1].bullet, ==, "–");
    g_assert_cmpfloat(list->levels[0].size_percent, ==, 0.45);

    gchar* text = odp_node_text(odp_node_find(content, "presentation:notes"));
    g_assert_cmpstr(text, ==, "Say hello");
    g_free(text);
}

static void test_tree_edges(void) {
    GError* error = NULL;
    /* Blank runs are kept inside text:* only; adjacent runs join */
    g_autoptr(OdpNode) root = odp_node_parse_text("<a> <text:p>x<text:s/>y<text:tab/>z<text:line-break/>w &amp; v</text:p>"
                                                  "<text:p> </text:p><text:h>T</text:h><b k=\"1\" j=\"2\"> </b></a>",
                                                  -1, &error);
    g_assert_no_error(error);
    g_assert_cmpuint(root->children->len, ==, 4);
    OdpNode* p = g_ptr_array_index(root->children, 0);
    OdpNode* last = g_ptr_array_index(p->children, p->children->len - 1);
    g_assert_null(last->name);
    g_assert_cmpstr(last->text, ==, "w & v");
    gchar* text = odp_node_text(root);
    g_assert_cmpstr(text, ==, "x y\tz\nw & v\n \nT");
    g_free(text);
    OdpNode* b = odp_node_child(root, "b");
    g_assert_cmpuint(b->children->len, ==, 0);
    g_assert_cmpstr(odp_node_attr(b, "j"), ==, "2");
    g_assert_null(odp_node_attr(b, "x"));
    g_assert_null(odp_node_attr(NULL, "x"));
    g_assert_true(odp_node_is(b, "b"));
    g_assert_false(odp_node_is(last, "b"));
    g_assert_true(odp_node_find(root, "text:s") != NULL);
    g_assert_null(odp_node_child(root, "text:s"));
    text = odp_node_text(NULL);
    g_assert_cmpstr(text, ==, "");
    g_free(text);

    /* 256 levels at most; empty and broken documents fail */
    GString* deep = g_string_new(NULL);
    for (gint i = 0; i < 256; i++) g_string_append(deep, "<d>");
    for (gint i = 0; i < 256; i++) g_string_append(deep, "</d>");
    OdpNode* ok = odp_node_parse_text(deep->str, -1, &error);
    g_assert_no_error(error);
    odp_node_free(ok);
    g_string_prepend(deep, "<d>");
    g_string_append(deep, "</d>");
    g_assert_null(odp_node_parse_text(deep->str, -1, &error));
    g_assert_error(error, G_MARKUP_ERROR, G_MARKUP_ERROR_INVALID_CONTENT);
    g_clear_error(&error);
    g_string_free(deep, TRUE);
    g_assert_null(odp_node_parse_text("  ", -1, &error));
    g_assert_error(error, G_MARKUP_ERROR, G_MARKUP_ERROR_EMPTY);
    g_clear_error(&error);
    g_assert_null(odp_node_parse_text("<a><b></a>", -1, &error));
    g_assert_nonnull(error);
    g_clear_error(&error);
}

static void test_values_edges(void) {
    g_assert_cmpfloat(odp_length(" 4 pt", 0), ==, 4);
    g_assert_cmpfloat(odp_length("2pc", 0), ==, 24);
    g_assert_cmpfloat(odp_length("16px", 0), ==, 12);
    g_assert_cmpfloat(odp_length("3", 0), ==, 3);
    g_assert_cmpfloat(odp_length("5em", -2), ==, -2);
    g_assert_cmpfloat(odp_length("1e400cm", -2), ==, -2);
    g_assert_cmpfloat(odp_length("", -2), ==, -2);
    g_assert_cmphex(odp_color("#12345", 9), ==, 9);
    g_assert_cmphex(odp_color("#1234567", 9), ==, 9);
    g_assert_cmphex(odp_color("#gggggg", 9), ==, 9);
    g_assert_cmpfloat(odp_percent("%"), ==, -1);
    g_assert_cmpfloat(odp_percent("-20%"), ==, -0.2);
    g_assert_null(odp_first_family(" , y"));
    g_assert_null(odp_first_family("\"\""));
    g_assert_null(odp_first_family(NULL));
    gchar* f = odp_first_family("'");
    g_assert_cmpstr(f, ==, "'");
    g_free(f);
    f = odp_first_family(" \"Q\" ");
    g_assert_cmpstr(f, ==, "Q");
    g_free(f);

    /* Labels: letters past z, roman numerals clamped to 1..3999 */
    OdpListLevel l = { 0 };
    static const struct {
        const gchar* format;
        gint n;
        const gchar* label;
    } CASES[] = {
        { "a", 26, "z" },   { "a", 27, "aa" },   { "A", 52, "AZ" }, { "a", 703, "aaa" }, { "a", 0, "" },
        { "i", 4, "iv" },   { "I", 1994, "MCMXCIV" }, { "i", 0, "i" }, { "I", 5000, "MMMCMXCIX" },
        { "", 3, "" },      { NULL, 12, "12" },  { "x", -3, "-3" },
    };
    for (gsize i = 0; i < G_N_ELEMENTS(CASES); i++) {
        l.num_format = (gchar*)CASES[i].format;
        gchar* label = odp_list_label(&l, CASES[i].n);
        g_assert_cmpstr(label, ==, CASES[i].label);
        g_free(label);
    }
    l.num_format = "1";
    l.num_prefix = "(";
    l.num_suffix = ")";
    gchar* label = odp_list_label(&l, 7);
    g_assert_cmpstr(label, ==, "(7)");
    g_free(label);
}

static void test_styles_edges(void) {
    GString* x = g_string_new("<office:document-styles " NS "><office:font-face-decls>"
                              "<style:font-face style:name=\"F0\" svg:font-family=\"'Open Sans', Arial\"/>"
                              "<style:font-face style:name=\"F1\" svg:font-family=\"\"/></office:font-face-decls>"
                              "<office:styles>"
                              "<text:list-style style:name=\"L\">"
                              "<text:list-level-style-number text:level=\"2\" style:num-format=\"A\" text:start-value=\"3\""
                              " style:num-suffix=\".\"><style:list-level-properties text:space-before=\"1in\""
                              " text:list-level-position-and-space-mode=\"label-alignment\">"
                              "<style:list-level-label-alignment fo:margin-left=\"2pt\" fo:text-indent=\"-1pt\"/>"
                              "</style:list-level-properties><style:text-properties style:font-name=\"F0\""
                              " fo:font-size=\"50%\" fo:color=\"#102030\"/></text:list-level-style-number>"
                              "<text:list-level-style-image text:level=\"3\"><style:text-properties"
                              " style:use-window-font-color=\"true\" fo:color=\"#102030\"/></text:list-level-style-image>"
                              "<text:list-level-style-bullet text:level=\"11\" text:bullet-char=\"-\"/>"
                              "<text:list-level-style-bullet text:level=\"10\" text:bullet-char=\"\"/>"
                              "</text:list-style>"
                              "<draw:gradient draw:name=\"g1\" draw:angle=\"450\" draw:style=\"axial\"/>"
                              "<draw:gradient draw:name=\"g2\" draw:angle=\"50grad\" draw:style=\"ellipsoid\""
                              " draw:start-color=\"#ff0000\" draw:end-color=\"bad\"/>"
                              "<draw:gradient draw:name=\"g3\" draw:angle=\"30deg\" draw:style=\"linear\"/>"
                              "<style:default-style style:family=\"text\"><style:text-properties fo:color=\"#000000\""
                              " fo:font-size=\"10pt\"/></style:default-style>"
                              "<style:style style:family=\"text\" style:name=\"A\" style:parent-style-name=\"A\">"
                              "<style:text-properties fo:font-size=\"200%\"/><style:paragraph-properties>"
                              "<text:list-style style:name=\"In\"><text:list-level-style-bullet text:bullet-char=\"*\"/>"
                              "</text:list-style></style:paragraph-properties></style:style>");
    /* A chain of 20 parents: only 16 are followed */
    for (gint i = 0; i < 20; i++) {
        g_string_append_printf(x, "<style:style style:family=\"text\" style:name=\"S%d\" style:parent-style-name=\"S%d\">"
                               "<style:text-properties fo:font-size=\"%s\" fo:margin-left=\"%d\"/></style:style>",
                               i, i + 1, i == 16 ? "20pt" : "100%", i);
    }
    g_string_append(x, "</office:styles><office:automatic-styles><style:page-layout style:name=\"P\">"
                       "<style:page-layout-properties fo:page-width=\"10in\" fo:page-height=\"5in\""
                       " fo:margin-top=\"1cm\"/></style:page-layout>"
                       "<style:page-layout style:name=\"Bad\"><style:page-layout-properties fo:page-width=\"0\""
                       " fo:page-height=\"5in\"/></style:page-layout></office:automatic-styles>"
                       "<office:master-styles><style:master-page style:name=\"M\" style:page-layout-name=\"P\"/>"
                       "<style:master-page style:name=\"N\" style:page-layout-name=\"Bad\"/>"
                       "</office:master-styles></office:document-styles>");
    GError* error = NULL;
    g_autoptr(OdpNode) root = odp_node_parse_text(x->str, -1, &error);
    g_assert_no_error(error);
    g_string_free(x, TRUE);
    g_autoptr(OdpStyles) st = odp_styles_new();
    odp_styles_add(st, root);
    g_assert_cmpstr(odp_styles_font(st, "F0"), ==, "Open Sans");
    g_assert_null(odp_styles_font(st, "F1"));
    g_assert_null(odp_styles_font(st, NULL));

    const OdpList* l = odp_styles_list(st, "L");
    g_assert_nonnull(l);
    const OdpListLevel* v = &l->levels[1];
    g_assert_true(v->set && v->numbered);
    g_assert_cmpint(v->start, ==, 3);
    g_assert_cmpfloat(v->space_before, ==, 72);
    g_assert_true(v->label_alignment);
    g_assert_cmpfloat(v->margin_left, ==, 2);
    g_assert_cmpfloat(v->text_indent, ==, -1);
    g_assert_cmpstr(v->font, ==, "Open Sans");
    g_assert_cmpfloat(v->size_percent, ==, 0.5);
    g_assert_cmphex(v->color, ==, 0x102030);
    gchar* label = odp_list_label(v, 28);
    g_assert_cmpstr(label, ==, "AB.");
    g_free(label);
    g_assert_cmpstr(l->levels[2].bullet, ==, "•");
    g_assert_cmphex(l->levels[2].color, ==, 0xFFFFFFFFu);
    g_assert_true(l->levels[9].set);
    g_assert_null(l->levels[9].bullet);
    g_assert_false(l->levels[0].set);
    /* A list inside properties, found through the style (even a cycle) */
    const OdpList* in = odp_styles_style_list(st, "text", "A");
    g_assert_true(in == odp_styles_list(st, "In"));
    g_assert_cmpstr(in->levels[0].bullet, ==, "*");
    g_assert_null(odp_styles_style_list(st, "text", "S0"));
    g_assert_null(odp_styles_style_list(st, "paragraph", "A"));

    const OdpGradient* g1 = g_hash_table_lookup(st->gradients, "g1");
    const OdpGradient* g2 = g_hash_table_lookup(st->gradients, "g2");
    const OdpGradient* g3 = g_hash_table_lookup(st->gradients, "g3");
    g_assert_cmpfloat(g1->angle, ==, 45);
    g_assert_true(g1->axial && !g1->radial);
    g_assert_cmpfloat(g2->angle, ==, 45);
    g_assert_true(!g2->axial && g2->radial);
    g_assert_cmphex(g2->start, ==, 0xFF0000);
    g_assert_cmphex(g2->end, ==, 0xFFFFFF);
    g_assert_cmpfloat(g3->angle, ==, 30);
    g_assert_false(g3->radial);

    gdouble w = 0, h = 0, m[4] = { 0 };
    g_assert_true(odp_styles_page_size(st, "M", &w, &h));
    g_assert_cmpfloat(w, ==, 720);
    g_assert_cmpfloat(h, ==, 360);
    g_assert_true(odp_styles_page_margins(st, "M", m));
    g_assert_cmpfloat_with_epsilon(m[0], 72 / 2.54, 1e-9);
    g_assert_cmpfloat(m[1], ==, 56.7);
    g_assert_false(odp_styles_page_size(st, "N", &w, &h));
    g_assert_false(odp_styles_page_margins(st, NULL, m));
    g_assert_cmpstr(st->first_master, ==, "M");

    /* Parents: 16 at most, so S16's 20pt is out of reach */
    OdpCascade c = { { 0 }, 0 };
    odp_cascade_add(&c, st, "text", "S0");
    g_assert_cmpuint(c.n, ==, 16);
    g_assert_cmpfloat(odp_cascade_font_size(&c, 12), ==, 12);
    odp_cascade_add_default(&c, st, "text");
    g_assert_cmpfloat(odp_cascade_font_size(&c, 12), ==, 10);
    g_assert_cmpstr(odp_cascade_get(&c, "fo:color"), ==, "#000000");
    g_assert_null(odp_cascade_get_explicit(&c, "fo:color"));
    gboolean second = TRUE;
    g_assert_cmpstr(odp_cascade_get_either(&c, "fo:color", "fo:margin-left", &second), ==, "0");
    g_assert_true(second);
    g_assert_cmpstr(odp_cascade_get_either(&c, "fo:margin-left", "fo:color", &second), ==, "0");
    g_assert_false(second);
    g_assert_null(odp_cascade_get_either(&c, "none", "nada", &second));
    g_assert_false(second);
    /* Relative sizes multiply; a cycle stops at 16 */
    OdpCascade a = { { 0 }, 0 };
    odp_cascade_add(&a, st, "text", "A");
    g_assert_cmpuint(a.n, ==, 16);
    odp_cascade_add_default(&a, st, "text");
    g_assert_cmpfloat(odp_cascade_font_size(&a, 1), ==, 10 * 65536.0);
    /* 48 entries at most */
    odp_cascade_append(&c, &a);
    odp_cascade_append(&c, &a);
    g_assert_cmpuint(c.n, ==, ODP_CASCADE_MAX);
}

/* ---- Geometry ---- */

static void test_svg_path(void) {
    GArray* steps = odp_geometry_svg_path("M10 20 h30 v10 l-5 5 c1 1 2 2 3 3 z", 10, 20);
    g_assert_nonnull(steps);
    g_assert_cmpuint(steps->len, ==, 6);
    const SlidePathStep* s = &g_array_index(steps, SlidePathStep, 2);
    g_assert_cmpint(s->op, ==, SLIDE_PATH_LINE);
    g_assert_cmpfloat(s->x[0], ==, 30);
    g_assert_cmpfloat(s->y[0], ==, 10);
    s = &g_array_index(steps, SlidePathStep, 4);
    g_assert_cmpint(s->op, ==, SLIDE_PATH_CURVE);
    g_assert_cmpfloat(s->x[2], ==, 28);
    g_assert_cmpint(g_array_index(steps, SlidePathStep, 5).op, ==, SLIDE_PATH_CLOSE);
    g_array_free(steps, TRUE);

    /* An arc ends where it says, numbers without separators */
    steps = odp_geometry_svg_path("M0 0A50 50 0 0 1 100 0", 0, 0);
    const SlidePathStep* last = &g_array_index(steps, SlidePathStep, steps->len - 1);
    g_assert_cmpfloat_with_epsilon(last->x[2], 100, 1e-6);
    g_assert_cmpfloat_with_epsilon(last->y[2], 0, 1e-6);
    g_array_free(steps, TRUE);
    steps = odp_geometry_svg_path("M0 2094c2342 0 2287-2094 2287-2094", 0, 0);
    g_assert_cmpfloat(g_array_index(steps, SlidePathStep, 1).y[1], ==, -2094 + 2094);
    g_array_free(steps, TRUE);
    g_assert_null(odp_geometry_svg_path("M5 5", 0, 0));

    steps = odp_geometry_points("0,5726 5646,0 11373,5648", 0, 0, TRUE);
    g_assert_cmpuint(steps->len, ==, 4);
    g_array_free(steps, TRUE);
    g_assert_null(odp_geometry_points("1,1", 0, 0, TRUE));

    gdouble box[4];
    g_assert_true(odp_geometry_viewbox("0 0 21600 21600", box));
    g_assert_false(odp_geometry_viewbox("0 0 0 10", box));
}

static const SlidePathStep* step(GArray* steps, guint i) {
    g_assert_cmpuint(i, <, steps->len);
    return &g_array_index(steps, SlidePathStep, i);
}

static void test_svg_path_edges(void) {
    /* Relative move: the pairs after it are relative lines */
    GArray* steps = odp_geometry_svg_path("m10 10 20 0 0 20z", 0, 0);
    g_assert_cmpuint(steps->len, ==, 4);
    g_assert_cmpint(step(steps, 2)->op, ==, SLIDE_PATH_LINE);
    g_assert_cmpfloat(step(steps, 2)->x[0], ==, 30);
    g_assert_cmpfloat(step(steps, 2)->y[0], ==, 30);
    g_array_free(steps, TRUE);
    /* S reflects the last control point only after C or S */
    steps = odp_geometry_svg_path("M0 0 C10 0 20 10 30 10 S50 20 60 20", 0, 0);
    g_assert_cmpfloat(step(steps, 2)->x[0], ==, 40);
    g_assert_cmpfloat(step(steps, 2)->y[0], ==, 10);
    g_array_free(steps, TRUE);
    steps = odp_geometry_svg_path("M0 0 L30 10 S50 20 60 20", 0, 0);
    g_assert_cmpfloat(step(steps, 2)->x[0], ==, 30);
    g_array_free(steps, TRUE);
    /* Q becomes a cubic curve; T reflects its control point */
    steps = odp_geometry_svg_path("M0 0 Q30 30 60 0 T120 0", 0, 0);
    g_assert_cmpfloat_with_epsilon(step(steps, 1)->x[0], 20, 1e-9);
    g_assert_cmpfloat_with_epsilon(step(steps, 1)->x[1], 40, 1e-9);
    g_assert_cmpfloat_with_epsilon(step(steps, 1)->y[1], 20, 1e-9);
    g_assert_cmpfloat_with_epsilon(step(steps, 2)->x[0], 80, 1e-9);
    g_assert_cmpfloat_with_epsilon(step(steps, 2)->y[0], -20, 1e-9);
    g_array_free(steps, TRUE);
    /* A zero radius arc is a line; glued arc flags ("11") */
    steps = odp_geometry_svg_path("M0 0 A0 5 0 0 1 10 0", 0, 0);
    g_assert_cmpuint(steps->len, ==, 2);
    g_assert_cmpint(step(steps, 1)->op, ==, SLIDE_PATH_LINE);
    g_array_free(steps, TRUE);
    steps = odp_geometry_svg_path("M0 0a5 5 0 1110 0", 0, 0);
    g_assert_cmpuint(steps->len, ==, 3);
    g_assert_cmpfloat_with_epsilon(step(steps, 2)->x[2], 10, 1e-9);
    g_assert_cmpfloat_with_epsilon(step(steps, 2)->y[2], 0, 1e-9);
    g_array_free(steps, TRUE);
    /* Junk ends the path; the origin is moved */
    steps = odp_geometry_svg_path("M5 5 L15 5 # L20 20", 5, 5);
    g_assert_cmpuint(steps->len, ==, 2);
    g_assert_cmpfloat(step(steps, 1)->x[0], ==, 10);
    g_assert_cmpfloat(step(steps, 1)->y[0], ==, 0);
    g_array_free(steps, TRUE);
    /* An open point list */
    steps = odp_geometry_points("1,2 3,4 5,6 x", 1, 2, FALSE);
    g_assert_cmpuint(steps->len, ==, 3);
    g_assert_cmpfloat(step(steps, 2)->x[0], ==, 4);
    g_array_free(steps, TRUE);
    gdouble box[4];
    g_assert_true(odp_geometry_viewbox("0,0, 100 , 50", box));
    g_assert_cmpfloat(box[2], ==, 100);
    g_assert_cmpfloat(box[3], ==, 50);
    g_assert_false(odp_geometry_viewbox("10 20 abc", box));
    g_assert_cmpfloat(box[0], ==, 10);
    g_assert_false(odp_geometry_viewbox(NULL, box));
}

static void test_enhanced_edges(void) {
    OdpEnhanced g = { NULL, "1 2", NULL, NULL, 0, { 10, 20, 100, 50 }, 72, 72 };
    /* Out of range modifiers, divisions by zero, unknown functions: 0 */
    g_assert_cmpfloat(odp_geometry_formula(&g, "$9"), ==, 0);
    g_assert_cmpfloat(odp_geometry_formula(&g, "$1"), ==, 2);
    g_assert_cmpfloat(odp_geometry_formula(&g, "1/0"), ==, 0);
    g_assert_cmpfloat(odp_geometry_formula(&g, "foo(1)"), ==, 0);
    g_assert_cmpfloat(odp_geometry_formula(&g, "right+bottom"), ==, 180);
    g_assert_cmpfloat(odp_geometry_formula(&g, "hasfill*3 + if(0, 1, 2) + min(2, 1)"), ==, 6);
    g_assert_cmpfloat(odp_geometry_formula(&g, "--3 + - -2*3"), ==, 9);
    g_assert_cmpfloat_with_epsilon(odp_geometry_formula(&g, "atan2(1, 1)*4"), G_PI, 1e-12);
    g_assert_cmpfloat(odp_geometry_formula(&g, NULL), ==, 0);
    /* Nesting past the depth limit counts as 0 */
    GString* f = g_string_new(NULL);
    for (gint depth = 20; depth <= 40; depth += 20) {
        g_string_truncate(f, 0);
        for (gint i = 0; i < depth; i++) g_string_append_c(f, '(');
        g_string_append_c(f, '1');
        for (gint i = 0; i < depth; i++) g_string_append_c(f, ')');
        g_assert_cmpfloat(odp_geometry_formula(&g, f->str), ==, depth == 20 ? 1 : 0);
    }
    g_string_free(f, TRUE);

    /* G: radii, start and sweep from the current point */
    OdpEnhanced e = { "M 10 0 G 10 10 0 90", NULL, NULL, NULL, 0, { 0, 0, 20, 20 }, 1, 1 };
    GArray* steps = odp_geometry_enhanced(&e);
    g_assert_cmpuint(steps->len, ==, 3);
    g_assert_cmpfloat_with_epsilon(step(steps, 2)->x[2], 0, 1e-9);
    g_assert_cmpfloat_with_epsilon(step(steps, 2)->y[2], 10, 1e-9);
    g_array_free(steps, TRUE);
    /* A counter-clockwise from its start ray; B moves there first */
    e.path = "A 0 0 20 20 20 10 10 0";
    steps = odp_geometry_enhanced(&e);
    g_assert_cmpuint(steps->len, ==, 2);
    g_assert_cmpfloat_with_epsilon(step(steps, 0)->x[0], 20, 1e-9);
    g_assert_cmpfloat_with_epsilon(step(steps, 1)->x[2], 10, 1e-9);
    g_assert_cmpfloat_with_epsilon(step(steps, 1)->y[2], 0, 1e-9);
    g_array_free(steps, TRUE);
    e.path = "M 0 0 B 0 0 20 20 20 10 10 0";
    steps = odp_geometry_enhanced(&e);
    g_assert_cmpuint(steps->len, ==, 3);
    g_assert_cmpint(step(steps, 1)->op, ==, SLIDE_PATH_MOVE);
    g_array_free(steps, TRUE);
    /* N starts a new subpath; F and S are ignored; an unknown command ends */
    e.path = "M 0 0 L 5 5 N F L 9 9 1 1 S";
    steps = odp_geometry_enhanced(&e);
    g_assert_cmpuint(steps->len, ==, 4);
    g_assert_cmpint(step(steps, 2)->op, ==, SLIDE_PATH_MOVE);
    g_assert_cmpfloat(step(steps, 3)->x[0], ==, 1);
    g_array_free(steps, TRUE);
    e.path = "M 0 0 L 1 1 K 5 5 L 2 2";
    steps = odp_geometry_enhanced(&e);
    g_assert_cmpuint(steps->len, ==, 2);
    g_array_free(steps, TRUE);
    e.path = "M 3 3 N";
    g_assert_null(odp_geometry_enhanced(&e));
}

static void test_enhanced(void) {
    static const gchar* const names[] = { "f0", "f1", "f2" };
    static const gchar* const formulas[] = { "$0 *2", "?f0 +if(-1, 1, 10)", "max(abs(-3), sqrt(16))+?f2" };
    OdpEnhanced g = { "M ?f1 0 L 21600 21600 0 21600 Z N", "100 7", names, formulas, 3,
                      { 0, 0, 21600, 21600 }, 72, 36 };
    g_assert_cmpfloat(odp_geometry_formula(&g, "?f1"), ==, 210);
    g_assert_cmpfloat(odp_geometry_formula(&g, "$1 *(2+3)-right/21600"), ==, 34);
    g_assert_cmpfloat(odp_geometry_formula(&g, "?f2"), ==, 4);   /* a cycle counts as 0 */
    g_assert_cmpfloat_with_epsilon(odp_geometry_formula(&g, "logwidth"), 2540, 1e-9);
    GArray* steps = odp_geometry_enhanced(&g);
    g_assert_cmpuint(steps->len, ==, 4);
    g_assert_cmpfloat(g_array_index(steps, SlidePathStep, 0).x[0], ==, 210);
    g_array_free(steps, TRUE);

    /* A full ellipse: four quarter curves back to the start */
    OdpEnhanced e = { "U 10800 10800 10800 10800 0 360 Z N", NULL, NULL, NULL, 0, { 0, 0, 21600, 21600 }, 72, 72 };
    steps = odp_geometry_enhanced(&e);
    g_assert_cmpuint(steps->len, ==, 6);
    g_assert_cmpfloat_with_epsilon(g_array_index(steps, SlidePathStep, 0).x[0], 21600, 1e-6);
    g_assert_cmpfloat_with_epsilon(g_array_index(steps, SlidePathStep, 4).x[2], 21600, 1e-6);
    g_assert_cmpfloat_with_epsilon(g_array_index(steps, SlidePathStep, 1).y[2], 0, 1e-6);  /* counter-clockwise */
    g_array_free(steps, TRUE);

    /* Arcs and quadrants */
    OdpEnhanced a = { "M 0 10 X 10 0 Y 20 10 W 0 0 20 20 20 10 0 10", NULL, NULL, NULL, 0, { 0, 0, 20, 20 }, 1, 1 };
    steps = odp_geometry_enhanced(&a);
    /* X leaves horizontally and arrives vertically */
    g_assert_cmpfloat(g_array_index(steps, SlidePathStep, 1).y[0], ==, 10);
    g_assert_cmpfloat(g_array_index(steps, SlidePathStep, 1).x[1], ==, 10);
    const SlidePathStep* end = &g_array_index(steps, SlidePathStep, steps->len - 1);
    g_assert_cmpfloat_with_epsilon(end->x[2], 0, 1e-6);
    g_assert_cmpfloat_with_epsilon(end->y[2], 10, 1e-6);
    g_array_free(steps, TRUE);
}

/* ---- Decks ---- */

static void test_fixture(void) {
    /* No styles, no positions: Impress' layout and sizes */
    GError* error = NULL;
    g_autoptr(SlideDeck) deck = odp_read_deck("tests/fixtures/preview/roadmap.odp", &error);
    g_assert_no_error(error);
    g_assert_cmpuint(deck->slides->len, ==, 2);
    const Slide* s1 = g_ptr_array_index(deck->slides, 0);
    g_assert_cmpstr(s1->title, ==, "Lookin roadmap");
    const SlideShape* title = shape_with_text(s1, "Lookin roadmap");
    g_assert_cmpfloat(run(title, 0, 0)->size, ==, 44);
    g_assert_cmpfloat(title->w, >, deck->width / 2);
    const Slide* s2 = g_ptr_array_index(deck->slides, 1);
    g_assert_cmpstr(s2->notes, ==, "Speaker notes are hidden");
    const SlideShape* body = shape_with_text(s2, "Archives");
    g_assert_cmpuint(body->paragraphs->len, ==, 2);
    g_assert_cmpstr(para(body, 0)->bullet, ==, "•");
    g_assert_cmpfloat(body->y, >, title->y);
}

static void test_deck(void) {
    gchar* path = write_odp(CONTENT, STYLES);
    GError* error = NULL;
    g_autoptr(SlideDeck) deck = odp_read_deck(path, &error);
    g_assert_no_error(error);
    g_assert_cmpfloat_with_epsilon(deck->width, 720, 1e-9);
    g_assert_cmpfloat_with_epsilon(deck->height, 540, 1e-9);
    g_assert_cmpstr(deck->font, ==, "DejaVu Sans");
    const Slide* s = g_ptr_array_index(deck->slides, 0);
    g_assert_cmpstr(s->title, ==, "Deep dive");
    g_assert_cmpstr(s->notes, ==, "Say hello");
    g_assert_cmphex(s->background, ==, 0x102030);   /* the master's */

    /* The master's shapes first, without its placeholders */
    const SlideShape* square = g_ptr_array_index(s->shapes, 0);
    g_assert_cmphex(square->fill, ==, 0xFF0000);
    g_assert_cmpfloat(square->fill_opacity, ==, 0.2);
    g_assert_cmphex(square->line, ==, SLIDE_NO_COLOR);
    g_assert_cmpfloat_with_epsilon(square->w, 72, 1e-9);
    const SlideShape* dots = g_ptr_array_index(s->shapes, 1);
    g_assert_cmpint(dots->geometry, ==, SLIDE_GEOM_ELLIPSE);
    g_assert_nonnull(dots->picture);
    g_assert_cmpfloat_with_epsilon(dots->picture_tile_w, 7.2, 1e-9);
    g_assert_cmphex(dots->shadow, ==, 0x808080);
    g_assert_cmpfloat(dots->shadow_opacity, ==, 0.5);
    /* Fields: the footer text and the page number */
    g_assert_nonnull(shape_with_text(s, "Lookin talks"));
    g_assert_nonnull(shape_with_text(s, "1"));

    /* Title: presentation style, span, automatic colour on the dark page */
    const SlideShape* title = shape_with_text(s, "Deep");
    g_assert_cmpint(title->anchor, ==, SLIDE_ANCHOR_MIDDLE);
    g_assert_true(title->shrink_to_fit);
    g_assert_cmpint(para(title, 0)->align, ==, SLIDE_ALIGN_CENTER);
    g_assert_cmpstr(run(title, 0, 0)->text, ==, "Deep ");
    g_assert_cmpfloat(run(title, 0, 0)->size, ==, 40);
    g_assert_true(run(title, 0, 0)->bold);
    g_assert_cmpstr(run(title, 0, 0)->font, ==, "DejaVu Sans");
    g_assert_cmphex(run(title, 0, 0)->color, ==, 0xFFFFFF);
    g_assert_true(run(title, 0, 1)->italic);
    g_assert_cmphex(run(title, 0, 1)->color, ==, 0xFFCC00);
    g_assert_cmpint(run(title, 0, 1)->baseline, ==, 1);

    /* Outline: list levels from the presentation styles, numbers */
    const SlideShape* body = shape_with_text(s, "First");
    g_assert_cmpuint(body->paragraphs->len, ==, 6);
    g_assert_cmpstr(run(body, 0, 0)->text, ==, "First point");
    g_assert_cmpstr(para(body, 0)->bullet, ==, "●");
    g_assert_cmpfloat(para(body, 0)->bullet_scale, ==, 0.45);
    g_assert_cmpfloat_with_epsilon(para(body, 0)->left, 1.2 * 72 / 2.54, 1e-9);
    g_assert_cmpfloat_with_epsilon(para(body, 0)->indent, -0.9 * 72 / 2.54, 1e-9);
    g_assert_cmpfloat(run(body, 0, 0)->size, ==, 32);
    g_assert_cmphex(run(body, 0, 0)->color, ==, 0xEEEEEE);
    g_assert_cmpstr(para(body, 1)->bullet, ==, "–");
    g_assert_cmpfloat_with_epsilon(run(body, 1, 0)->size, 25.6, 1e-9);
    g_assert_cmpstr(run(body, 1, 1)->text, ==, "  ");
    g_assert_cmpstr(para(body, 2)->bullet, ==, "iii.");
    g_assert_cmpstr(para(body, 3)->bullet, ==, "iv.");
    g_assert_cmpstr(para(body, 4)->bullet, ==, "v.");     /* continued */
    g_assert_cmpstr(para(body, 5)->bullet, ==, "iii.");   /* restarted */

    /* A custom shape turned a quarter clockwise, its path evaluated */
    const SlideShape* turned = shape_with_text(s, "Turned");
    g_assert_cmpfloat_with_epsilon(turned->rotation, 90, 1e-6);
    g_assert_cmpfloat_with_epsilon(turned->x + turned->w / 2, 9 * 72 / 2.54, 1e-6);
    g_assert_cmpint(turned->geometry, ==, SLIDE_GEOM_PATH);
    g_assert_cmpfloat(g_array_index(turned->path, SlidePathStep, 0).x[0], ==, 5400);
    g_assert_cmphex(turned->fill, ==, 0x000080);
    g_assert_true(turned->line_dashed);
    g_assert_cmpfloat_with_epsilon(turned->line_width, 0.1 * 72 / 2.54, 1e-9);

    /* Open path and line: not filled; the line keeps its direction */
    const SlideShape* curve = g_ptr_array_index(s->shapes, 7);
    g_assert_cmpint(curve->geometry, ==, SLIDE_GEOM_PATH);
    g_assert_cmphex(curve->fill, ==, SLIDE_NO_COLOR);
    g_assert_cmphex(curve->line, ==, 0x3465A4);
    const SlideShape* line = g_ptr_array_index(s->shapes, 8);
    g_assert_cmpint(line->geometry, ==, SLIDE_GEOM_LINE);
    g_assert_true(line->flip_h && line->flip_v);
    g_assert_cmphex(line->fill, ==, SLIDE_NO_COLOR);

    /* Table: the template's styles, spans, no frame fill */
    const SlideShape* table = shape_with_text(s, "Head");
    g_assert_nonnull(table->table);
    g_assert_cmphex(table->fill, ==, SLIDE_NO_COLOR);
    g_assert_cmpuint(table->table->rows, ==, 2);
    g_assert_cmpuint(table->table->cols, ==, 2);
    const SlideCell* head = slide_table_cell(table->table, 0, 0);
    g_assert_cmpuint(head->col_span, ==, 2);
    g_assert_true(slide_table_cell(table->table, 0, 1)->merged);
    g_assert_cmphex(head->fill, ==, 0x5983B0);
    g_assert_cmphex(table->table->border, ==, 0xFFFFFF);
    const SlideParagraph* hp = g_ptr_array_index(head->paragraphs, 0);
    g_assert_cmphex(((SlideRun*)g_ptr_array_index(hp->runs, 0))->color, ==, 0xFFFFFF);
    const SlideCell* body_cell = slide_table_cell(table->table, 1, 0);
    g_assert_cmphex(body_cell->fill, ==, 0xDEE6EF);
    hp = g_ptr_array_index(body_cell->paragraphs, 0);
    g_assert_cmphex(((SlideRun*)g_ptr_array_index(hp->runs, 0))->color, ==, 0x000000);
    g_assert_cmpfloat_with_epsilon(table->table->col_widths[0], 4 * 72 / 2.54, 1e-9);

    /* Picture: the PNG, not the metafile */
    const SlideShape* pic = g_ptr_array_index(s->shapes, s->shapes->len - 1);
    g_assert_nonnull(pic->picture);
    g_assert_cmpuint(g_bytes_get_size(pic->picture), ==, sizeof PNG);

    /* Every slide can be drawn */
    GBytes* png = slide_render_png(deck, s, 320);
    g_assert_nonnull(png);
    g_bytes_unref(png);
    g_unlink(path);
    g_free(path);
}

static void test_preview(void) {
    guint n = 0;
    GError* error = NULL;
    g_autoptr(PreviewDoc) doc = odp_file_preview("tests/fixtures/preview/roadmap.odp", "roadmap.odp", "3 kB", &n,
                                                 1.0, ODP_MAX_DRAWN, &error);
    g_assert_no_error(error);
    g_assert_cmpuint(n, ==, 2);
    g_assert_true(g_str_has_prefix(doc->text->str, "roadmap.odp\nOpenDocument presentation · 2 slides · 3 kB"));
    g_assert_cmpuint(doc->images->len, ==, 2);
    g_assert_nonnull(strstr(doc->text->str, "Slide 2 · Previews"));
}

static void test_errors(void) {
    GError* error = NULL;
    g_assert_null(odp_read_deck("tests/fixtures/preview/sample.zip", &error));
    g_assert_nonnull(error);
    g_clear_error(&error);
    gchar* path = write_odp("<office:document-content " NS "><office:body><office:text/></office:body>"
                            "</office:document-content>", NULL);
    g_assert_null(odp_read_deck(path, &error));
    g_assert_nonnull(error);
    g_clear_error(&error);
    g_unlink(path);
    g_free(path);
    path = write_odp("<office:document-content", NULL);
    g_assert_null(odp_read_deck(path, &error));
    g_assert_nonnull(error);
    g_clear_error(&error);
    g_unlink(path);
    g_free(path);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/odp/values", test_values);
    g_test_add_func("/odp/styles", test_styles);
    g_test_add_func("/odp/tree_edges", test_tree_edges);
    g_test_add_func("/odp/values_edges", test_values_edges);
    g_test_add_func("/odp/styles_edges", test_styles_edges);
    g_test_add_func("/odp/svg_path", test_svg_path);
    g_test_add_func("/odp/enhanced", test_enhanced);
    g_test_add_func("/odp/svg_path_edges", test_svg_path_edges);
    g_test_add_func("/odp/enhanced_edges", test_enhanced_edges);
    g_test_add_func("/odp/fixture", test_fixture);
    g_test_add_func("/odp/deck", test_deck);
    g_test_add_func("/odp/preview", test_preview);
    g_test_add_func("/odp/errors", test_errors);
    return g_test_run();
}

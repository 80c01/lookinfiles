/* Differential test of diff_tab_render (tools/rust_difftest.sh
 * src/preview/diff_tab_render.c), on the frame of gtk_side.h.
 *
 * Each round: two text views in scrolled windows side by side in a window
 * (shown or not), a third buffer for the unified view, a SideDiffDoc of
 * two random texts (lines from a small set, Unicode, empty texts, changes
 * close together or far apart, files without a last newline), at times
 * its word spans replaced by random ones (empty, reversed, past the line,
 * inside a UTF-8 character), at times its hunks by random row indexes
 * (past the rows too). The gutters made on the two views (or not, a
 * quarter of the rounds: the renders get NULL gutters). Random steps:
 * render split, render unified (the arrays filled with stale values
 * first), a new doc, the doc pointer set to NULL, a gutter refreshed (NULL
 * too), the views scrolled, the font of a view changed (the gutter width
 * follows the digit's width, at least 6 pixels: a 3 px font too), the buffers' text replaced (tags kept: the
 * next render reuses them). Compared after each step: the three buffers
 * (text in runs of tags, the tag table with every property), the unified
 * arrays, each gutter's width, content width and size request, and what
 * each gutter draws (its render node serialized, hashed); every message
 * logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/diff_tab_render.h"
#include "gtk_side.h"
#include "text_dump.h"

void c_diff_gutter_pane_init(DiffGutterPane* gp, SideDiffDoc* const* doc_ptr, GtkWidget* view, GtkTextBuffer* buf,
                             GtkWidget* scroll, gboolean is_right);
void c_diff_gutter_pane_refresh(DiffGutterPane* gp);
void c_diff_render_split(SideDiffDoc* doc, GtkTextBuffer* left_buf, GtkTextBuffer* right_buf,
                         DiffGutterPane* left_gutter, DiffGutterPane* right_gutter);
void c_diff_render_unified(SideDiffDoc* doc, GtkTextBuffer* unified_buf, GArray* unified_hunks,
                           GArray* unified_src_lines, GArray* unified_src_right);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const LINES[] = {
    "int main(void) {", "    return 0;", "}", "", "Ünïcödé ✓ line", "日本語の行", "\ttabbed", "a", "b", "c",
    "a much longer line of text that goes on and on past the width of the view, with words",
};

static gchar* random_text(void) {
    GString* s = g_string_new(NULL);
    gint n = gtk_side_pick(5) == 0 ? gtk_side_pick(3) : 1 + gtk_side_pick(gtk_side_pick(3) == 0 ? 140 : 30);
    for (gint i = 0; i < n; i++) {
        g_string_append(s, GTK_SIDE_SOME(LINES));
        if (i + 1 < n || gtk_side_pick(3) > 0) g_string_append_c(s, '\n');
    }
    return g_string_free(s, FALSE);
}

/* right: left with a few lines changed, added or removed */
static gchar* edit_text(const gchar* left) {
    gchar** lines = g_strsplit(left, "\n", -1);
    GString* s = g_string_new(NULL);
    gint far = gtk_side_pick(2) ? 12 : 4;
    for (gint i = 0; lines[i] != NULL; i++) {
        gint what = gtk_side_pick(far);
        if (what == 0) continue; /* removed */
        if (what == 1) {
            g_string_append(s, GTK_SIDE_SOME(LINES)); /* changed */
        } else {
            g_string_append(s, lines[i]);
        }
        if (what == 2) { /* added after */
            g_string_append_c(s, '\n');
            g_string_append(s, GTK_SIDE_SOME(LINES));
        }
        if (lines[i + 1] != NULL) g_string_append_c(s, '\n');
    }
    g_strfreev(lines);
    return g_string_free(s, FALSE);
}

static GArray* random_spans(void) {
    GArray* a = g_array_new(FALSE, FALSE, sizeof(SideDiffSpan));
    gint n = gtk_side_pick(4);
    for (gint i = 0; i < n; i++) {
        SideDiffSpan sp = { (guint)gtk_side_pick(30), (guint)gtk_side_pick(40) };
        g_array_append_val(a, sp);
    }
    return a;
}

static SideDiffDoc* random_doc(void) {
    gchar* left = gtk_side_pick(6) == 0 ? random_text() : NULL;
    if (left == NULL) left = random_text();
    gchar* right = gtk_side_pick(8) == 0 ? random_text() : edit_text(left);
    SideDiffDoc* doc = side_diff_compute(left, strlen(left), right, strlen(right));
    g_free(left);
    g_free(right);
    if (gtk_side_pick(4) == 0) {
        for (guint i = 0; i < doc->rows->len; i++) {
            SideDiffRow* r = g_ptr_array_index(doc->rows, i);
            if (r->kind != SIDE_DIFF_MODIFIED) continue;
            if (r->left_spans != NULL) g_array_unref(r->left_spans);
            if (r->right_spans != NULL) g_array_unref(r->right_spans);
            r->left_spans = random_spans();
            r->right_spans = gtk_side_pick(4) == 0 ? NULL : random_spans();
        }
    }
    if (gtk_side_pick(6) == 0) {
        g_array_set_size(doc->hunks, 0);
        gint n = gtk_side_pick(5);
        guint at = 0;
        for (gint i = 0; i < n && doc->rows->len > 0; i++) {
            at += (guint)gtk_side_pick(10);
            guint v = MIN(at, doc->rows->len - 1);
            g_array_append_val(doc->hunks, v);
        }
    }
    return doc;
}

typedef struct {
    GtkWidget* win;
    GtkWidget* views[2];
    GtkWidget* scrolls[2];
    GtkTextBuffer* bufs[2];
    GtkTextBuffer* unified;
    DiffGutterPane gutters[2];
    gboolean has_gutters;
    SideDiffDoc* doc;
    SideDiffDoc* shown; /* what the gutters read through doc_ptr */
    GArray* hunks;
    GArray* src_lines;
    GArray* src_right;
} World;

static void buffer_state(GString* s, const gchar* what, GtkTextBuffer* b) {
    g_string_append_printf(s, "== %s\n", what);
    text_dump_text(s, b);
    text_dump_tags(s, b);
}

static gchar* draw_hash(GtkWidget* area) {
    gint w = gtk_widget_get_width(area), h = gtk_widget_get_height(area);
    if (w <= 0 || h <= 0) return g_strdup("unallocated");
    GdkPaintable* p = gtk_widget_paintable_new(area);
    GtkSnapshot* snap = gtk_snapshot_new();
    gdk_paintable_snapshot(p, snap, w, h);
    GskRenderNode* node = gtk_snapshot_free_to_node(snap);
    gchar* sum = NULL;
    if (node != NULL) {
        GBytes* bytes = gsk_render_node_serialize(node);
        sum = g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, bytes);
        g_bytes_unref(bytes);
        gsk_render_node_unref(node);
    }
    g_object_unref(p);
    gchar* out = g_strdup_printf("%dx%d %s", w, h, sum != NULL ? sum : "-");
    g_free(sum);
    return out;
}

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    buffer_state(s, "left", w->bufs[0]);
    buffer_state(s, "right", w->bufs[1]);
    buffer_state(s, "unified", w->unified);
    g_string_append(s, "hunks");
    for (guint i = 0; i < w->hunks->len; i++) g_string_append_printf(s, " %u", g_array_index(w->hunks, guint, i));
    g_string_append(s, "\nsrc");
    for (guint i = 0; i < w->src_lines->len; i++)
        g_string_append_printf(s, " %d%s", g_array_index(w->src_lines, gint, i),
                               g_array_index(w->src_right, gboolean, i) ? "r" : "l");
    g_string_append_c(s, '\n');
    if (w->has_gutters) {
        for (gint i = 0; i < 2; i++) {
            DiffGutterPane* gp = &w->gutters[i];
            gint rw = 0, rh = 0;
            gtk_widget_get_size_request(gp->area, &rw, &rh);
            gchar* drawn = draw_hash(gp->area);
            g_string_append_printf(s, "gutter %d: width %d content %d request %dx%d right %d drawn %s\n", i, gp->width,
                                   gtk_drawing_area_get_content_width(GTK_DRAWING_AREA(gp->area)), rw, rh, gp->is_right,
                                   drawn);
            g_free(drawn);
        }
    }
    return g_string_free(s, FALSE);
}

static void fill_stale(GArray* a, gint n) {
    g_array_set_size(a, 0);
    for (gint i = 0; i < n; i++) {
        gint v = 99 + i;
        g_array_append_val(a, v);
    }
}

static void run(guint rounds) {
    GtkCssProvider* css = gtk_css_provider_new();
    gtk_css_provider_load_from_string(css, ".big { font-size: 20px; } .mono { font-family: monospace; } .tiny { font-size: 3px; }");
    gtk_style_context_add_provider_for_display(gdk_display_get_default(), GTK_STYLE_PROVIDER(css),
                                               GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    for (guint round = 0; round < rounds; round++) {
        World w = { 0 };
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 700, 400);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        for (gint i = 0; i < 2; i++) {
            w.views[i] = gtk_text_view_new();
            w.bufs[i] = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.views[i]));
            w.scrolls[i] = gtk_scrolled_window_new();
            gtk_widget_set_hexpand(w.scrolls[i], TRUE);
            gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.scrolls[i]), w.views[i]);
            gtk_box_append(GTK_BOX(box), w.scrolls[i]);
        }
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        w.unified = gtk_text_buffer_new(NULL);
        w.hunks = g_array_new(FALSE, FALSE, sizeof(guint));
        w.src_lines = g_array_new(FALSE, FALSE, sizeof(gint));
        w.src_right = g_array_new(FALSE, FALSE, sizeof(gboolean));
        w.doc = random_doc();
        w.shown = gtk_side_pick(5) == 0 ? NULL : w.doc;
        w.has_gutters = gtk_side_pick(4) > 0;
        if (gtk_side_pick(3) == 0) {
            for (gint i = 0; i < 2; i++) gtk_widget_add_css_class(w.views[i], gtk_side_pick(3) == 0 ? "tiny" : gtk_side_pick(2) ? "big" : "mono");
        }
        if (w.has_gutters) {
            for (gint i = 0; i < 2; i++)
                CALL(diff_gutter_pane_init)(&w.gutters[i], &w.shown, w.views[i], w.bufs[i], w.scrolls[i], i == 1);
        }
        if (gtk_side_pick(5) > 0) gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state, &w);
        gtk_side_wait(w.win, 60);
        gchar* st = state(&w);
        gchar* label = g_strdup_printf("round %u init (gutters %d)", round, w.has_gutters);
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        gint steps = 3 + gtk_side_pick(10);
        GString* s = g_string_new(NULL);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            gint what = gtk_side_pick(10);
            g_string_append_printf(s, "step %d: ", what);
            DiffGutterPane* lg = w.has_gutters ? &w.gutters[0] : NULL;
            DiffGutterPane* rg = w.has_gutters ? &w.gutters[1] : NULL;
            switch (what) {
            case 0:
            case 1:
                g_string_append(s, "split");
                CALL(diff_render_split)(w.doc, w.bufs[0], w.bufs[1], lg, rg);
                break;
            case 2:
            case 3:
                g_string_append(s, "unified");
                fill_stale(w.hunks, gtk_side_pick(4));
                fill_stale(w.src_lines, gtk_side_pick(4));
                fill_stale(w.src_right, w.src_lines->len);
                CALL(diff_render_unified)(w.doc, w.unified, w.hunks, w.src_lines, w.src_right);
                break;
            case 4: {
                SideDiffDoc* old = w.doc;
                w.doc = random_doc();
                if (w.shown == old) w.shown = w.doc;
                side_diff_free(old);
                g_string_append_printf(s, "new doc %u rows %u hunks", w.doc->rows->len, w.doc->hunks->len);
                break;
            }
            case 5:
                w.shown = w.shown == NULL ? w.doc : NULL;
                g_string_append_printf(s, "doc pointer %s", w.shown != NULL ? "set" : "NULL");
                if (w.has_gutters) CALL(diff_gutter_pane_refresh)(&w.gutters[gtk_side_pick(2)]);
                break;
            case 6:
                g_string_append(s, "refresh");
                CALL(diff_gutter_pane_refresh)(w.has_gutters && gtk_side_pick(3) > 0 ? &w.gutters[gtk_side_pick(2)] : NULL);
                break;
            case 7: {
                gint i2 = gtk_side_pick(2);
                GtkAdjustment* vadj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w.scrolls[i2]));
                gdouble v = gtk_side_pick(5) * 150.0;
                gtk_adjustment_set_value(vadj, v);
                g_string_append_printf(s, "scroll %d %.0f", i2, v);
                break;
            }
            case 8: {
                gint i2 = gtk_side_pick(2);
                static const gchar* const classes[] = { "big", "mono", "tiny" };
                const gchar* c = GTK_SIDE_SOME(classes);
                if (gtk_widget_has_css_class(w.views[i2], c)) gtk_widget_remove_css_class(w.views[i2], c);
                else gtk_widget_add_css_class(w.views[i2], c);
                g_string_append_printf(s, "font %d %s", i2, c);
                if (w.has_gutters) CALL(diff_gutter_pane_refresh)(&w.gutters[i2]);
                break;
            }
            default: {
                GtkTextBuffer* b = gtk_side_pick(3) == 0 ? w.unified : w.bufs[gtk_side_pick(2)];
                gtk_text_buffer_set_text(b, "replaced\ntext", -1);
                g_string_append(s, "text replaced");
                break;
            }
            }
            gtk_side_wait(w.win, 30);
            g_string_append_c(s, '\n');
            st = state(&w);
            g_string_append(s, st);
            g_free(st);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
        side_diff_free(w.doc);
        g_object_unref(w.unified);
        g_array_unref(w.hunks);
        g_array_unref(w.src_lines);
        g_array_unref(w.src_right);
        /* the gutters' vadj handlers die with the views */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "diff_tab_render", run);
}

/* Differential test of pdf (tools/rust_difftest.sh src/preview/pdf.c), on
 * the frame of gtk_side.h.
 *
 * Each side makes the same files in a folder of its own at its start: PDFs
 * drawn with cairo (a few A4 pages of text with a title, an author and a
 * nested outline: page links, a named destination, a missing one; 26 pages
 * of long text: more than the 20 rendered and more than the 64 KB of text
 * shown; pages of odd sizes, tiny to huge (the scale bounds); a blank page
 * of PDF 1.4 without metadata; 3 pages with bookmarks: all of them in the
 * first task; 4 pages: the next task renders one), damaged and cut copies, an empty file, a
 * folder, a missing file, a text file named .pdf, PostScript files drawn
 * with cairo (3 pages, 25 pages: the conversion keeps 20), a broken one and
 * one named .pdf, a DVI made by latex and a broken one.
 *
 * One window for the run (the viewport is watched once per process): the
 * preview's text view in a scrolled window, the tagbar beside it (shown),
 * the minimap of the preview (at times disabled), the "Load Whole File"
 * bar above. Rounds of random steps: render_pdf_preview() of a file (the
 * preview state set to it, raw or not, zoom 0.5 to 3), at times twice in a
 * row (the second cancels the first), at times the preview's cancellable
 * replaced right after (another preview); the bar's button clicked and the
 * file rendered whole; pdf_preview_jump() up and down; show_point() and
 * point_align() of random pages and heights (out of range too);
 * page_at() at points on the pictures, near their edges and anywhere;
 * pdf_preview_refit() and the window resized (the watch's timer: a stale
 * preview asked or not); the preview kind or raw state changed under the
 * shown pages. Every GTask started is counted (-Wl,--wrap=g_task_run_in_thread)
 * and a render waits until all have completed, then until the state is
 * still. Compared after each step: the buffer's text in runs of tags, its
 * pictures (size, the page scale they carry, the size of their minimap
 * copy, a hash of their pixels), the tags, the "minimap_paged" mark, the
 * view's wrap mode and margins, both scroll positions, the tagbar's rows
 * and the line each moves to, the window's widget dump (bar, minimap), the
 * return values, the stale previews asked, the preview cancellable's
 * references (the outline holds one) and the messages logged.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=g_task_run_in_thread"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/pdf.h"
#include "preview/preview_state.h"
#include "preview/preview_full.h"
#include "preview/preview_tagbar.h"
#include "core/app_events.h"
#include "widgets/minimap.h"
#include "gtk_side.h"
#include "text_dump.h"

#include <cairo-pdf.h>
#include <cairo-ps.h>

void c_render_pdf_preview(AppData* app, const gchar* name, const gchar* full);
gboolean c_pdf_preview_jump(AppData* app, gint direction);
gboolean c_pdf_preview_show_point(AppData* app, gint page, gdouble y, gdouble align);
gdouble c_pdf_preview_point_align(AppData* app, gint page, gdouble y);
gboolean c_pdf_preview_page_at(AppData* app, gint x, gint y, gint* page, gdouble* px, gdouble* py);
void c_pdf_preview_refit(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* ---- The GTasks under way ---- */

static gint pending;

static void on_task_completed(GObject* task, GParamSpec* pspec, gpointer data) {
    (void)pspec;
    (void)data;
    pending--;
    g_signal_handlers_disconnect_by_func(task, on_task_completed, NULL);
}

void __real_g_task_run_in_thread(GTask* task, GTaskThreadFunc func);
void __wrap_g_task_run_in_thread(GTask* task, GTaskThreadFunc func);
void __wrap_g_task_run_in_thread(GTask* task, GTaskThreadFunc func) {
    pending++;
    g_signal_connect(task, "notify::completed", G_CALLBACK(on_task_completed), NULL);
    __real_g_task_run_in_thread(task, func);
}

/* ---- The files ---- */

static gchar* root;

static gchar* in_root(const gchar* name) {
    return g_build_filename(root, name, NULL);
}

static const gchar* const WORDS[] = {"lorem", "ipsum", "dolor", "sit", "amet", "élan", "naïve", "façade", "über",
                                     "consectetur", "adipiscing", "elit", "sed", "do", "eiusmod", "tempor"};

/* Lines of text on the page (n words in all) */
static void draw_text(cairo_t* cr, gdouble w, gdouble h, gint page, gint words) {
    cairo_select_font_face(cr, "sans", CAIRO_FONT_SLANT_NORMAL, CAIRO_FONT_WEIGHT_NORMAL);
    gdouble size = MAX(2.0, MIN(12.0, w / 40));
    cairo_set_font_size(cr, size);
    cairo_set_source_rgb(cr, 0, 0, 0);
    gdouble x = size, y = size * 2;
    GString* line = g_string_new(NULL);
    g_string_append_printf(line, "Page %d.", page + 1);
    for (gint i = 0; i < words; i++) {
        g_string_append_printf(line, " %s", WORDS[(i * 7 + page * 3) % G_N_ELEMENTS(WORDS)]);
        if (line->len > 70 || i == words - 1) {
            cairo_move_to(cr, x, y);
            cairo_show_text(cr, line->str);
            g_string_truncate(line, 0);
            y += size * 1.3;
            if (y > h - size) {
                y = size * 2;
                x += 1; /* overprinted: the text is still there */
            }
        }
    }
    g_string_free(line, TRUE);
    cairo_rectangle(cr, w * 0.1, h * 0.7, w * 0.3, h * 0.2);
    cairo_set_source_rgb(cr, 0.2 + 0.1 * (page % 5), 0.4, 0.6);
    cairo_fill(cr);
}

typedef struct {
    gdouble w, h;
} Size;

/* A PDF of n pages (sizes cycled), words per page; title / author NULL:
 * none; outline: 0 none, 1 nested with a named destination and a missing
 * one, 2 one per three pages */
static void make_pdf(const gchar* name, gint n, const Size* sizes, gint n_sizes, gint words, const gchar* title,
                     const gchar* author, gint outline, gboolean v14) {
    gchar* path = in_root(name);
    cairo_surface_t* s = cairo_pdf_surface_create(path, sizes[0].w, sizes[0].h);
    if (v14) cairo_pdf_surface_restrict_to_version(s, CAIRO_PDF_VERSION_1_4);
    if (title != NULL) cairo_pdf_surface_set_metadata(s, CAIRO_PDF_METADATA_TITLE, title);
    if (author != NULL) cairo_pdf_surface_set_metadata(s, CAIRO_PDF_METADATA_AUTHOR, author);
    cairo_pdf_surface_set_metadata(s, CAIRO_PDF_METADATA_CREATE_DATE, "2020-01-01T00:00:00");
    cairo_t* cr = cairo_create(s);
    for (gint p = 0; p < n; p++) {
        const Size* sz = &sizes[p % n_sizes];
        cairo_pdf_surface_set_size(s, sz->w, sz->h);
        if (outline == 1 && p == n - 1) {
            cairo_tag_begin(cr, CAIRO_TAG_DEST, "name='last'");
            cairo_tag_end(cr, CAIRO_TAG_DEST);
        }
        draw_text(cr, sz->w, sz->h, p, words);
        cairo_show_page(cr);
    }
    if (outline == 1) {
        gint top = cairo_pdf_surface_add_outline(s, CAIRO_PDF_OUTLINE_ROOT, "Introduction", "page=1 pos=[0 0]", 0);
        cairo_pdf_surface_add_outline(s, top, "Background", "page=2 pos=[10 100]", 0);
        gint grp = cairo_pdf_surface_add_outline(s, top, "Group ünïcode", "uri='https://example.org/'", 0);
        cairo_pdf_surface_add_outline(s, grp, "Deep one", "page=3 pos=[0 50]", 0);
        cairo_pdf_surface_add_outline(s, grp, "Deep two", "page=3 pos=[0 400]", 0);
        cairo_pdf_surface_add_outline(s, CAIRO_PDF_OUTLINE_ROOT, "Last page", "dest='last'", 0);
        cairo_pdf_surface_add_outline(s, CAIRO_PDF_OUTLINE_ROOT, "Lost", "uri='https://example.org/lost'", 0);
    } else if (outline == 2) {
        for (gint p = 0; p < n; p += 3) {
            gchar* t = g_strdup_printf("Chapter %d", p / 3 + 1);
            gchar* link = g_strdup_printf("page=%d pos=[0 0]", p + 1);
            gint id = cairo_pdf_surface_add_outline(s, CAIRO_PDF_OUTLINE_ROOT, t, link, 0);
            if (p % 6 == 0) cairo_pdf_surface_add_outline(s, id, "Section", link, 0);
            g_free(t);
            g_free(link);
        }
    }
    cairo_destroy(cr);
    cairo_surface_finish(s);
    cairo_surface_destroy(s);
    g_free(path);
}

static void make_ps(const gchar* name, gint n) {
    gchar* path = in_root(name);
    cairo_surface_t* s = cairo_ps_surface_create(path, 300, 400);
    cairo_ps_surface_dsc_comment(s, "%%Title: Drawn");
    cairo_t* cr = cairo_create(s);
    for (gint p = 0; p < n; p++) {
        draw_text(cr, 300, 400, p, 20);
        cairo_show_page(cr);
    }
    cairo_destroy(cr);
    cairo_surface_finish(s);
    cairo_surface_destroy(s);
    /* The same file on both sides: the date fixed (the text mode shows it) */
    gchar* data = NULL;
    if (g_file_get_contents(path, &data, NULL, NULL)) {
        GRegex* date = g_regex_new("%%CreationDate: [^\n]*", 0, 0, NULL);
        gchar* fixed = g_regex_replace_literal(date, data, -1, 0, "%%CreationDate: Wed Jan  1 00:00:00 2020", 0, NULL);
        g_file_set_contents(path, fixed, -1, NULL);
        g_free(fixed);
        g_regex_unref(date);
        g_free(data);
    }
    g_free(path);
}

static void write_bytes(const gchar* name, const gchar* data, gssize len) {
    gchar* path = in_root(name);
    g_file_set_contents(path, data, len, NULL);
    g_free(path);
}

/* A copy of from: cut to a fraction, or with bytes replaced (fixed pattern) */
static void damaged_copy(const gchar* from, const gchar* to, gdouble keep, gboolean replace) {
    gchar* path = in_root(from);
    gchar* data = NULL;
    gsize len = 0;
    if (g_file_get_contents(path, &data, &len, NULL)) {
        gsize n = (gsize)(len * keep);
        if (replace) {
            for (gsize i = len / 3; i < len; i += 97) data[i] = (gchar)(i * 31);
        }
        write_bytes(to, data, (gssize)n);
    }
    g_free(data);
    g_free(path);
}

static void make_dvi(void) {
    gchar* tex = in_root("x.tex");
    g_file_set_contents(tex,
                        "\\documentclass{article}\\begin{document}\\section{One}First page.\\newpage"
                        "\\section{Two}Second page.\\end{document}\n",
                        -1, NULL);
    gchar* argv[] = {"latex", "-interaction=batchmode", "x.tex", NULL};
    g_spawn_sync(root, argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL,
                 NULL, NULL, NULL, NULL, NULL);
    g_free(tex);
}

static const gchar* const FILES[] = {
    "doc.pdf", "long.pdf", "mixed.pdf", "plain.pdf", "two.pdf", "damaged.pdf", "cut.pdf", "empty.pdf",
    "missing.pdf", "folder.pdf", "notpdf.pdf", "pic.ps", "bad.ps", "big.ps", "x.dvi", "bad.dvi", "noext",
    "header.pdf", "doc.pdf", "long.pdf", "doc.pdf", "mixed.pdf", "long.pdf", "two.pdf", "doc.pdf", "long.pdf",
    "mixed.pdf", "cut.pdf", "three.pdf", "four.pdf",
};

/* The files that show pages */
static const gchar* const GOOD[] = {"doc.pdf", "long.pdf", "mixed.pdf", "two.pdf", "plain.pdf", "noext", "pic.ps",
                                    "x.dvi", "long.pdf", "doc.pdf", "big.ps", "three.pdf", "four.pdf"};

static void make_files(void) {
    root = g_strdup_printf("%s/pdf%d", gtk_side_dir, gtk_side_me);
    g_mkdir_with_parents(root, 0755);
    static const Size A4[] = {{595, 842}};
    static const Size MIXED[] = {{50, 50}, {842, 595}, {3000, 200}, {200, 3000}, {612, 792}};
    make_pdf("doc.pdf", 5, A4, 1, 120, "A Title", "Ann Author", 1, FALSE);
    make_pdf("long.pdf", 26, A4, 1, 600, "Long one", NULL, 2, FALSE);
    make_pdf("mixed.pdf", 5, MIXED, G_N_ELEMENTS(MIXED), 30, "", "", 0, FALSE);
    make_pdf("plain.pdf", 1, A4, 1, 0, NULL, NULL, 0, TRUE);
    make_pdf("two.pdf", 2, MIXED + 4, 1, 50, NULL, "Only Author", 0, FALSE);
    make_pdf("noext", 2, A4, 1, 40, "No extension", NULL, 0, FALSE);
    /* As many pages as the first task renders (the bookmarks read with it),
     * one more (the next task renders a single page) */
    make_pdf("three.pdf", 3, A4, 1, 60, "Three", NULL, 2, FALSE);
    make_pdf("four.pdf", 4, MIXED, G_N_ELEMENTS(MIXED), 60, NULL, NULL, 0, FALSE);
    damaged_copy("doc.pdf", "damaged.pdf", 1.0, TRUE);
    damaged_copy("long.pdf", "cut.pdf", 0.4, FALSE);
    write_bytes("empty.pdf", "", 0);
    gchar* folder = in_root("folder.pdf");
    g_mkdir(folder, 0755);
    g_free(folder);
    write_bytes("notpdf.pdf", "just some text\nnot a PDF at all\n", -1);
    make_ps("pic.ps", 3);
    make_ps("big.ps", 25);
    write_bytes("bad.ps", "%!PS-Adobe-3.0\n%%Pages: 1\n{ { { garbage ) showpage\n", -1);
    damaged_copy("pic.ps", "header.pdf", 1.0, FALSE);
    make_dvi();
    write_bytes("bad.dvi", "\367\002\001\203\222\300\034;\000\000\000\000garbage", 24);
}

/* ---- The world ---- */

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* view;
    GtkWidget* sw;
    GtkWidget* minimap;
    GtkWidget* top; /* the bar's box */
    gint stale;     /* APP_EVENT_PREVIEW_STALE emitted */
} World;

static World w;

static void on_stale(AppData* app) {
    (void)app;
    w.stale++;
}

static const gchar* rel(const gchar* text) {
    return text;
}

/* text with the side's folder as ROOT, without GTK's debug messages and without the phase of the
 * scrolled window's pan gesture (GTK changes it as it likes) */
static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(text, root, -1);
    gchar* out = g_strjoinv("ROOT", parts);
    g_strfreev(parts);
    parts = g_strsplit(out, "ctl:GtkGesturePan/0", -1);
    g_free(out);
    out = g_strjoinv("ctl:GtkGesturePan/1", parts);
    g_strfreev(parts);
    /* GTK's debug messages (one per frame drawn: "snapshot symbolic icon") */
    static GRegex* debug;
    if (debug == NULL) debug = g_regex_new("\\[log 128 [^]]*\\]", 0, 0, NULL);
    gchar* kept = g_regex_replace_literal(debug, out, -1, 0, "", 0, NULL);
    g_free(out);
    return kept;
}

/* Every picture of the buffer: size, page scale, minimap copy, pixels */
static void pictures(GString* s, GtkTextBuffer* buffer) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buffer, &it);
    do {
        GdkPaintable* p = gtk_text_iter_get_paintable(&it);
        if (p == NULL || !GDK_IS_TEXTURE(p)) continue;
        const gdouble* scale = g_object_get_data(G_OBJECT(p), "pdf-page-scale");
        cairo_surface_t* small = g_object_get_data(G_OBJECT(p), MINIMAP_TEXTURE_SOURCE);
        g_string_append_printf(s, "pic @%d %dx%d", gtk_text_iter_get_offset(&it), gdk_paintable_get_intrinsic_width(p),
                               gdk_paintable_get_intrinsic_height(p));
        if (scale != NULL) g_string_append_printf(s, " scale %.6f", *scale);
        if (small != NULL) {
            gint sw = cairo_image_surface_get_width(small), sh = cairo_image_surface_get_height(small);
            cairo_surface_flush(small);
            gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(small),
                                                     (gsize)cairo_image_surface_get_stride(small) * (gsize)sh);
            g_string_append_printf(s, " mini %dx%d %s", sw, sh, sum);
            g_free(sum);
        }
        GdkTexture* tex = GDK_TEXTURE(p);
        gint tw = gdk_texture_get_width(tex), th = gdk_texture_get_height(tex);
        guchar* px = g_malloc((gsize)tw * 4 * (gsize)th);
        gdk_texture_download(tex, px, (gsize)tw * 4);
        gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, px, (gsize)tw * 4 * (gsize)th);
        g_string_append_printf(s, " fmt %d %s\n", gdk_memory_texture_get_type() == G_OBJECT_TYPE(tex), sum);
        g_free(sum);
        g_free(px);
    } while (gtk_text_iter_forward_char(&it));
}

static gchar* tagbar_rows(void) {
    GString* s = g_string_new(NULL);
    GtkWidget* list = preview_tagbar_list(w.app);
    if (list == NULL) {
        g_string_append(s, "no list\n");
        return g_string_free(s, FALSE);
    }
    GtkSelectionModel* model = gtk_list_view_get_model(GTK_LIST_VIEW(list));
    g_string_append_printf(s, "rows %u available %d\n", g_list_model_get_n_items(G_LIST_MODEL(model)),
                           preview_tagbar_available(w.app));
    return g_string_free(s, FALSE);
}

static gdouble vvalue(void) {
    return gtk_adjustment_get_value(gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w.view)));
}

/* What settles: the buffer's size, the rows, the scroll range */
static gchar* quick_state(gpointer data) {
    (void)data;
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w.view));
    gchar* rows = tagbar_rows();
    gchar* raw_dump = widget_dump(w.top);
    gchar* dump = masked(raw_dump);
    g_free(raw_dump);
    gchar* s = g_strdup_printf("chars %d pending %d upper %.0f page %.0f value %.0f minimap %d %s%s",
                               gtk_text_buffer_get_char_count(w.app->buffer), pending, gtk_adjustment_get_upper(v),
                               gtk_adjustment_get_page_size(v), gtk_adjustment_get_value(v),
                               w.minimap != NULL && gtk_widget_get_visible(w.minimap), rows, dump);
    g_free(rows);
    g_free(dump);
    return s;
}

/* Until every task completed (10 s at most), then still */
static void wait_tasks(void) {
    gint64 cap = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (pending > 0 && g_get_monotonic_time() < cap) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    gtk_side_settle_for(w.win, 400);
}

static void full_state(GString* s) {
    GtkTextBuffer* b = w.app->buffer;
    gchar* text = NULL;
    {
        GString* t = g_string_new(NULL);
        text_dump_text(t, b);
        pictures(t, b);
        text_dump_tags(t, b);
        text = masked(t->str);
        g_string_free(t, TRUE);
    }
    g_string_append(s, text);
    g_free(text);
    g_string_append_printf(s, "paged %p wrap %d margins %d %d %d %d mono %d\n",
                           g_object_get_data(G_OBJECT(b), "minimap_paged"),
                           gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w.view)),
                           gtk_text_view_get_left_margin(GTK_TEXT_VIEW(w.view)),
                           gtk_text_view_get_right_margin(GTK_TEXT_VIEW(w.view)),
                           gtk_text_view_get_top_margin(GTK_TEXT_VIEW(w.view)),
                           gtk_text_view_get_bottom_margin(GTK_TEXT_VIEW(w.view)),
                           gtk_text_view_get_monospace(GTK_TEXT_VIEW(w.view)));
    GtkAdjustment* h = gtk_scrollable_get_hadjustment(GTK_SCROLLABLE(w.view));
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w.view));
    g_string_append_printf(s, "scroll h %.0f v %.0f of %.0f page %.0f\n", gtk_adjustment_get_value(h),
                           gtk_adjustment_get_value(v), gtk_adjustment_get_upper(v), gtk_adjustment_get_page_size(v));
    /* The tagbar's rows and the line each moves to */
    gchar* rows = tagbar_rows();
    g_string_append(s, rows);
    g_free(rows);
    GtkWidget* list = preview_tagbar_list(w.app);
    if (list != NULL) {
        GListModel* model = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
        GtkTextIter keep;
        gtk_text_buffer_get_iter_at_mark(b, &keep, gtk_text_buffer_get_insert(b));
        g_string_append(s, "lines");
        for (guint i = 0; i < g_list_model_get_n_items(model); i++) {
            g_signal_emit_by_name(list, "activate", i);
            GtkTextIter it;
            gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_insert(b));
            g_string_append_printf(s, " %d", gtk_text_iter_get_line(&it));
        }
        g_string_append_c(s, '\n');
        gtk_text_buffer_place_cursor(b, &keep);
        gtk_adjustment_set_value(v, gtk_adjustment_get_value(v));
    }
    gchar* dump = widget_dump(w.top);
    gchar* m = masked(dump);
    g_string_append(s, m);
    g_free(m);
    g_free(dump);
    g_string_append_printf(s, "stale %d refs %d pending %d\n", w.stale,
                           w.app->preview_cancellable != NULL ? (gint)G_OBJECT(w.app->preview_cancellable)->ref_count
                                                              : -1,
                           pending);
}

/* ---- Steps ---- */

static const gchar* shown_path; /* in root, or NULL */

static void set_file(const gchar* name, gchar* path) {
    preview_full_reset(w.app, path);
    preview_state_set_file(w.app, path, name);
    /* The kind the viewer detected: mostly a PDF */
    preview_state_set_detected(w.app, gtk_side_pick(6) == 0 ? FILE_KIND_TEXT : FILE_KIND_PDF, NULL, NULL);
}

static void step_render(GString* s) {
    gint times = gtk_side_pick(5) == 0 ? 2 : 1;
    for (gint k = 0; k < times; k++) {
        const gchar* name = gtk_side_pick(3) > 0 ? GTK_SIDE_SOME(GOOD) : GTK_SIDE_SOME(FILES);
        gchar* path = in_root(name);
        gboolean raw = gtk_side_pick(5) == 0;
        static const gdouble ZOOMS[] = {1.0, 1.0, 1.0, 0.5, 2.0, 3.0, 0.0};
        gdouble zoom = ZOOMS[gtk_side_pick(G_N_ELEMENTS(ZOOMS))];
        g_string_append_printf(s, "render %s raw %d zoom %.1f\n", name, raw, zoom);
        set_file(name, path);
        preview_state_set_raw(w.app, raw);
        preview_state_set_zoom(w.app, zoom);
        CALL(render_pdf_preview)(w.app, name, path);
        g_free(path);
    }
    gint after = gtk_side_pick(10);
    if (after == 0) {
        g_string_append(s, "another preview\n");
        g_cancellable_cancel(w.app->preview_cancellable);
        g_clear_object(&w.app->preview_cancellable);
        w.app->preview_cancellable = g_cancellable_new();
    } else if (after == 1) {
        g_string_append(s, "replaced\n");
        g_clear_object(&w.app->preview_cancellable);
        w.app->preview_cancellable = g_cancellable_new();
    }
    wait_tasks();
}

/* The bar's "Load Whole File" button */
static GtkWidget* load_button(void) {
    for (gint i = 0;; i++) {
        GtkWidget* b = widget_dump_nth(w.top, GTK_TYPE_BUTTON, i);
        if (b == NULL || g_strcmp0(gtk_button_get_label(GTK_BUTTON(b)), "Load Whole File") == 0) return b;
    }
}

/* The bar's button clicked (when shown), then the file rendered again */
static void step_whole(GString* s) {
    GtkWidget* button = load_button();
    gboolean shown = button != NULL && gtk_widget_is_visible(button) && gtk_widget_is_sensitive(button);
    g_string_append_printf(s, "whole: button %d\n", shown);
    if (!shown || preview_state_path(w.app) == NULL) return;
    g_signal_emit_by_name(button, "clicked");
    gchar* path = g_strdup(preview_state_path(w.app));
    gchar* name = g_strdup(preview_state_name(w.app));
    CALL(render_pdf_preview)(w.app, name, path);
    g_free(path);
    g_free(name);
    wait_tasks();
}

static void step_jump(GString* s) {
    gint n = 1 + gtk_side_pick(4);
    for (gint i = 0; i < n; i++) {
        gint d = gtk_side_pick(5) - 2;
        gboolean r = CALL(pdf_preview_jump)(w.app, d);
        g_string_append_printf(s, "jump %d -> %d at %.0f\n", d, r, vvalue());
    }
}

/* The page badges in the buffer */
static gint count_badges(void) {
    GtkTextIter from, a, b;
    gtk_text_buffer_get_start_iter(w.app->buffer, &from);
    gint n = 0;
    while (gtk_text_iter_forward_search(&from, "─── ", GTK_TEXT_SEARCH_TEXT_ONLY, &a, &b, NULL)) {
        n++;
        from = b;
    }
    return n;
}

static void step_point(GString* s) {
    static const gdouble ALIGNS[] = {0.0, 0.25, 0.5, 1.0, -0.5, 1.5};
    gint n = 1 + gtk_side_pick(4);
    gint badges = count_badges();
    for (gint i = 0; i < n; i++) {
        gint page = gtk_side_pick(10) == 0   ? -1 - gtk_side_pick(2)
                    : gtk_side_pick(5) == 0 ? gtk_side_pick(30)
                                            : gtk_side_pick(badges + 1);
        gdouble y = gtk_side_pick(10) == 0 ? -20.0 : gtk_side_pick(900) + 0.25;
        gdouble align = ALIGNS[gtk_side_pick(G_N_ELEMENTS(ALIGNS))];
        if (gtk_side_pick(2) == 0) {
            gdouble a = CALL(pdf_preview_point_align)(w.app, page, y);
            g_string_append_printf(s, "align %d %.2f -> %.4f\n", page, y, a);
        } else {
            gboolean r = CALL(pdf_preview_show_point)(w.app, page, y, align);
            g_string_append_printf(s, "show %d %.2f %.2f -> %d at %.0f\n", page, y, align, r, vvalue());
            gdouble a = CALL(pdf_preview_point_align)(w.app, page, y);
            g_string_append_printf(s, "  align -> %.4f\n", a);
        }
    }
}

/* Points on the pictures (inside, at their edges, just out) and anywhere */
static void step_page_at(GString* s) {
    GArray* rects = g_array_new(FALSE, FALSE, sizeof(GdkRectangle));
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(w.app->buffer, &it);
    do {
        GdkPaintable* p = gtk_text_iter_get_paintable(&it);
        if (p == NULL || g_object_get_data(G_OBJECT(p), "pdf-page-scale") == NULL) continue;
        GdkRectangle r;
        gtk_text_view_get_iter_location(GTK_TEXT_VIEW(w.view), &it, &r);
        gint ph = gdk_paintable_get_intrinsic_height(p);
        GdkRectangle pic = {r.x, r.y + r.height - ph, gdk_paintable_get_intrinsic_width(p), ph};
        g_array_append_val(rects, pic);
    } while (gtk_text_iter_forward_char(&it));
    gint n = 2 + gtk_side_pick(6);
    for (gint i = 0; i < n; i++) {
        gint x, y;
        if (rects->len > 0 && gtk_side_pick(4) > 0) {
            GdkRectangle r = g_array_index(rects, GdkRectangle, gtk_side_pick((gint)rects->len));
            switch (gtk_side_pick(6)) {
            case 0: x = r.x; y = r.y; break;
            case 1: x = r.x + r.width; y = r.y + r.height; break;
            case 2: x = r.x - 1; y = r.y + r.height / 2; break;
            case 3: x = r.x + r.width / 2; y = r.y - 1; break;
            default: x = r.x + gtk_side_pick(MAX(1, r.width)); y = r.y + gtk_side_pick(MAX(1, r.height)); break;
            }
        } else {
            x = gtk_side_pick(1200) - 50;
            y = gtk_side_pick(20000) - 50;
        }
        gint page = -7;
        gdouble px = -7, py = -7;
        gboolean r = CALL(pdf_preview_page_at)(w.app, x, y, &page, &px, &py);
        g_string_append_printf(s, "page_at %d %d -> %d %d %.3f %.3f\n", x, y, r, page, px, py);
    }
    g_array_unref(rects);
}

static void step_resize(GString* s) {
    static const gint WIDTHS[] = {300, 640, 800, 900, 1000, 150};
    gint width = WIDTHS[gtk_side_pick(G_N_ELEMENTS(WIDTHS))];
    gint height = 300 + gtk_side_pick(400);
    g_string_append_printf(s, "resize %d %d\n", width, height);
    gtk_window_set_default_size(GTK_WINDOW(w.win), width, height);
    gtk_side_wait(w.win, 260); /* the watch's 150 ms timer */
    if (gtk_side_pick(2) == 0) {
        CALL(pdf_preview_refit)(w.app);
        g_string_append(s, "refit\n");
    }
}

static void step_state(GString* s) {
    switch (gtk_side_pick(4)) {
    case 0:
        preview_state_set_raw(w.app, !preview_state_raw(w.app));
        g_string_append_printf(s, "raw now %d\n", preview_state_raw(w.app));
        break;
    case 1:
        preview_state_set_detected(w.app, gtk_side_pick(2) ? FILE_KIND_PDF : FILE_KIND_TEXT, NULL, NULL);
        g_string_append_printf(s, "kind now %d\n", preview_state_kind(w.app));
        break;
    case 2:
        if (w.minimap != NULL) {
            minimap_viewer_set_enabled(w.app, !minimap_viewer_enabled(w.app));
            g_string_append_printf(s, "minimap enabled %d\n", minimap_viewer_enabled(w.app));
        }
        break;
    default: {
        gboolean saved = preview_state_raw(w.app);
        preview_state_set_raw(w.app, FALSE);
        CALL(pdf_preview_refit)(w.app);
        preview_state_set_raw(w.app, saved);
        g_string_append(s, "refit\n");
        break;
    }
    }
    gint page = 0;
    gdouble px = 0, py = 0;
    g_string_append_printf(s, "jump %d show %d align %.4f page_at %d\n", CALL(pdf_preview_jump)(w.app, 1),
                           CALL(pdf_preview_show_point)(w.app, 1, 10, 0.5), CALL(pdf_preview_point_align)(w.app, 0, 5),
                           CALL(pdf_preview_page_at)(w.app, 100, 200, &page, &px, &py));
}

static void make_world(void) {
    w.app = g_new0(AppData, 1);
    w.app->settings.preview_tagbar = TRUE;
    w.app->editor_tagbar_width = 200;
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 500);
    w.view = gtk_text_view_new();
    w.app->text_view = w.view;
    w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
    w.sw = gtk_scrolled_window_new();
    gtk_widget_set_hexpand(w.sw, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.sw), w.view);
    GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(row), w.sw);
    if (gtk_side_pick(4) > 0) {
        w.minimap = minimap_viewer_new(w.app);
        gtk_box_append(GTK_BOX(row), w.minimap);
    }
    GtkWidget* paned = preview_tagbar_wrap(w.app, row, w.view);
    w.top = preview_full_wrap(w.app, paned);
    gtk_window_set_child(GTK_WINDOW(w.win), w.top);
    app_events_subscribe(w.app, APP_EVENT_PREVIEW_STALE, on_stale);
    gtk_window_present(GTK_WINDOW(w.win));
    preview_tagbar_set_shown(w.app, TRUE);
    gtk_side_set_state(quick_state, NULL);
    gtk_side_wait(w.win, 100);
}

static void run(guint rounds) {
    (void)rel;
    (void)shown_path;
    make_files();
    make_world();
    for (guint round = 0; round < rounds; round++) {
        gint steps = 2 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint what = i == 0 ? 0 : gtk_side_pick(13);
            switch (what) {
            case 0: case 1: case 2: step_render(s); break;
            case 3: step_whole(s); break;
            case 4: case 5: step_jump(s); break;
            case 6: case 7: case 11: step_point(s); break;
            case 8: case 12: step_page_at(s); break;
            case 9: step_resize(s); wait_tasks(); break;
            default: step_state(s); break;
            }
            gtk_side_wait(w.win, 140); /* the tagbar's refresh (120 ms) */
            gtk_side_settle(w.win);
            full_state(s);
            gchar* m = masked(gtk_side_logged());
            g_string_assign(gtk_side_log, m);
            g_free(m);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
    }
    gtk_side_set_state(NULL, NULL);
    if (w.app->preview_cancellable != NULL) g_cancellable_cancel(w.app->preview_cancellable);
    wait_tasks();
    gtk_window_destroy(GTK_WINDOW(w.win));
    gtk_side_wait(NULL, 50);
    gtk_side_remove_tree(root);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "pdf", run);
}

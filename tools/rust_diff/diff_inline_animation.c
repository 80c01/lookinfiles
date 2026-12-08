/* Differential test of inline_animation (tools/rust_difftest.sh
 * src/media/inline_animation.c), on the frame of gtk_side.h.
 *
 * Each round: random GIFs (tools/rust_diff/gif_writer.h: 1 to 30 pixels a
 * side, 1 to 4 frames, played once to 3 times or forever, cut copies), a
 * PNG, a text view in a window. Random steps: a picture read with
 * pixbuf_from_file() (animated or not) made a paintable by
 * inline_image_new() for the view or none, at times released at once (its
 * decoding cancelled); a wait of 1.5 s (the frames decoded, the finite
 * animations ended); the paintables drawn; one released. Compared after
 * each step: the paintables' intrinsic size and flags, and after a wait
 * their render node (its type, bounds, the texture's size and a hash of its
 * pixels) for those not playing forever; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "media/inline_animation.h"
#include "media/image_utils.h"
#include "gif_writer.h"
#include "gtk_side.h"

GdkPaintable* c_inline_image_new(GdkPixbuf* pix, GtkTextView* view);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GdkPaintable* paintable;
    gboolean forever;
} Shown;

typedef struct {
    gchar* path;
    gboolean forever;
} File;

typedef struct {
    gchar* dir;
    GPtrArray* files; /* File* */
    GPtrArray* shown; /* Shown* */
    GtkWidget* win;
    GtkWidget* view;
} World;

static guint32 hash_bytes(const guchar* data, gsize len) {
    guint32 h = 2166136261u;
    for (gsize i = 0; i < len; i++) h = (h ^ data[i]) * 16777619u;
    return h;
}

static void add_file(World* w, const guint8* data, gsize len, gboolean forever, const gchar* ext) {
    File* f = g_new0(File, 1);
    f->path = g_strdup_printf("%s/f%u.%s", w->dir, w->files->len, ext);
    f->forever = forever;
    g_file_set_contents(f->path, (const gchar*)data, (gssize)len, NULL);
    g_ptr_array_add(w->files, f);
}

static void add_gif(World* w) {
    guint width = 1 + gtk_side_pick(30);
    guint height = 1 + gtk_side_pick(30);
    gint loops = gtk_side_pick(3) == 0 ? -1 : gtk_side_pick(3);
    GByteArray* a = gif_begin(width, height, loops);
    guint frames = 1 + gtk_side_pick(4);
    for (guint k = 0; k < frames; k++) {
        guint8* idx = g_malloc((gsize)width * height);
        for (guint i = 0; i < width * height; i++) idx[i] = (guint8)gtk_side_pick(4);
        gif_frame(a, 0, 0, width, height, idx, 0, -1, 2 + gtk_side_pick(3));
        g_free(idx);
    }
    GBytes* bytes = gif_finish(a);
    gsize len = 0;
    const guint8* data = g_bytes_get_data(bytes, &len);
    add_file(w, data, len, loops == 0, "gif");
    if (gtk_side_pick(4) == 0) add_file(w, data, 13 + gtk_side_pick((gint)len - 13), loops == 0, "gif");
    g_bytes_unref(bytes);
}

static void describe(GString* s, Shown* sh, gboolean render) {
    GdkPaintable* p = sh->paintable;
    g_string_append_printf(s, " [%s w %d h %d flags %d", G_OBJECT_TYPE_NAME(p), gdk_paintable_get_intrinsic_width(p),
                           gdk_paintable_get_intrinsic_height(p), gdk_paintable_get_flags(p));
    if (render && !sh->forever) {
        GtkSnapshot* snap = gtk_snapshot_new();
        gdk_paintable_snapshot(p, snap, 1 + gtk_side_pick(40), 1 + gtk_side_pick(40));
        GskRenderNode* node = gtk_snapshot_free_to_node(snap);
        if (node == NULL) {
            g_string_append(s, " render none");
        } else {
            GskRenderNodeType type = gsk_render_node_get_node_type(node);
            graphene_rect_t r;
            gsk_render_node_get_bounds(node, &r);
            g_string_append_printf(s, " render %d %.0fx%.0f", type, r.size.width, r.size.height);
            GdkTexture* t = type == GSK_TEXTURE_NODE         ? gsk_texture_node_get_texture(node)
                            : type == GSK_TEXTURE_SCALE_NODE ? gsk_texture_scale_node_get_texture(node)
                                                             : NULL;
            if (t != NULL) {
                gint tw = gdk_texture_get_width(t);
                gint th = gdk_texture_get_height(t);
                guchar* data = g_malloc((gsize)tw * th * 4);
                gdk_texture_download(t, data, (gsize)tw * 4);
                g_string_append_printf(s, " texture %dx%d hash %08x", tw, th, hash_bytes(data, (gsize)tw * th * 4));
                g_free(data);
            }
            gsk_render_node_unref(node);
        }
    }
    g_string_append(s, "]");
}

static void shown_free(gpointer data) {
    Shown* sh = data;
    g_object_unref(sh->paintable);
    g_free(sh);
}

static void step(World* w, guint round, guint k) {
    GString* s = g_string_new(NULL);
    switch (gtk_side_pick(6)) {
    case 0:
    case 1:
    case 2: { /* a picture made a paintable */
        File* f = w->files->pdata[gtk_side_pick((gint)w->files->len)];
        GdkPixbuf* pix = pixbuf_from_file(f->path, gtk_side_pick(2) ? 0 : 10);
        if (pix == NULL) {
            g_string_append_printf(s, "%s: no picture", f->path);
            break;
        }
        gboolean with_view = gtk_side_pick(3) != 0;
        Shown* sh = g_new0(Shown, 1);
        sh->paintable = CALL(inline_image_new)(pix, with_view ? GTK_TEXT_VIEW(w->view) : NULL);
        sh->forever = f->forever;
        g_object_unref(pix);
        g_string_append_printf(s, "%s view %d:", f->path, with_view);
        describe(s, sh, FALSE);
        if (gtk_side_pick(4) == 0) {
            g_string_append(s, " released at once");
            shown_free(sh);
        } else {
            g_ptr_array_add(w->shown, sh);
        }
        break;
    }
    case 3: /* a wait */
        gtk_side_wait(w->win, 1500);
        g_string_append(s, "waited:");
        for (guint i = 0; i < w->shown->len; i++) describe(s, w->shown->pdata[i], TRUE);
        break;
    case 4:
        g_string_append(s, "sizes:");
        for (guint i = 0; i < w->shown->len; i++) describe(s, w->shown->pdata[i], FALSE);
        break;
    default:
        if (w->shown->len > 0) g_ptr_array_remove_index(w->shown, gtk_side_pick((gint)w->shown->len));
        g_string_append_printf(s, "released, %u left", w->shown->len);
        break;
    }
    gchar** parts = g_strsplit(s->str, w->dir, -1);
    gchar* text = g_strjoinv("DIR", parts);
    g_strfreev(parts);
    g_string_replace(gtk_side_log, " c_", " ", 0);
    gchar* label = g_strdup_printf("round %u step %u", round, k);
    gtk_side_record(label, text);
    g_free(label);
    g_free(text);
    g_string_free(s, TRUE);
}

static void file_free(gpointer data) {
    File* f = data;
    g_free(f->path);
    g_free(f);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.dir = g_dir_make_tmp("inline-animation-XXXXXX", NULL);
        w.files = g_ptr_array_new_with_free_func(file_free);
        w.shown = g_ptr_array_new_with_free_func(shown_free);
        gint gifs = 1 + gtk_side_pick(3);
        for (gint i = 0; i < gifs; i++) add_gif(&w);
        GdkPixbuf* png = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 1 + gtk_side_pick(30), 1 + gtk_side_pick(30));
        gdk_pixbuf_fill(png, (guint32)gtk_side_pick(1 << 30) << 2);
        gchar* buf = NULL;
        gsize len = 0;
        gdk_pixbuf_save_to_buffer(png, &buf, &len, "png", NULL, NULL);
        add_file(&w, (const guint8*)buf, len, FALSE, "png");
        g_free(buf);
        g_object_unref(png);
        w.win = gtk_window_new();
        w.view = gtk_text_view_new();
        gtk_widget_set_size_request(w.view, 5 + gtk_side_pick(40), 30);
        gtk_window_set_child(GTK_WINDOW(w.win), w.view);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 50);
        guint steps = 4 + gtk_side_pick(12);
        for (guint k = 0; k < steps; k++) step(&w, round, k);
        g_ptr_array_unref(w.shown);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50); /* a decoding cancelled ends */
        g_ptr_array_unref(w.files);
        gtk_side_remove_tree(w.dir);
        g_free(w.dir);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "inline_animation", run);
}

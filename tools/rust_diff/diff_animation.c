/* Differential test of animation (tools/rust_difftest.sh
 * src/media/animation.c), on the frame of gtk_side.h.
 *
 * Each round: random GIF files (1 to 40 pixels a side, 1 to 6 frames of
 * random pixels, delays of 0 to 4 hundredths, played forever or 1 to 3
 * times; cut copies), the WebP of tests/test_webp_decoder.c (whole or cut),
 * a file that is no picture, a missing path. Random steps:
 * animation_frames_load() at a random size (0 to 6000 pixels a side: the
 * memory budget scales the frames down, or refuses them; several kept
 * loaded at once), with a cancelled cancellable at times; a paintable made
 * of loaded frames (lookin_animation_new()), NULL too; frames freed; a
 * paintable drawn; a wait long enough for the animations played a finite
 * number of times to end on their last frame; a paintable released.
 * Compared after each step: what loaded (NULL or not), the paintables'
 * intrinsic size and flags, the render nodes (bounds, the texture's size
 * and a hash of its pixels) of those whose frame is known (just made, or
 * ended), the number of contents invalidations of those ended, and for
 * those played forever whether more than 30 came in the wait; every
 * message logged. Loads at times 60000 pixels a side (refused: the budget
 * given back) or 8000 to 12000 (scaled down: about 256 MB allocated).
 *
 * Build: EXTRA_CFLAGS=-Dlookin_animation_get_type=c_lookin_animation_get_type
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "media/animation.h"
#include "gif_writer.h"
#include "gtk_side.h"

AnimationFrames* c_animation_frames_load(const gchar* path, gint width, gint height, GCancellable* cancellable);
void c_animation_frames_free(AnimationFrames* frames);
GdkPaintable* c_lookin_animation_new(AnimationFrames* frames);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* Two 2x2 lossless frames, 80 and 120 ms, played 3 times */
static const guint8 WEBP[] = {
    0x52, 0x49, 0x46, 0x46, 0x84, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x58, 0x0a, 0x00,
    0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x41, 0x4e, 0x49, 0x4d, 0x06, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x41, 0x4e, 0x4d, 0x46, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x50, 0x00, 0x00, 0x02, 0x56, 0x50, 0x38, 0x4c,
    0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x40, 0x00, 0x00, 0x07, 0x10, 0xfd, 0x8f, 0xfe, 0x07, 0x22, 0xa2, 0xff,
    0x01, 0x00, 0x41, 0x4e, 0x4d, 0x46, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
    0x00, 0x01, 0x00, 0x00, 0x78, 0x00, 0x00, 0x00, 0x56, 0x50, 0x38, 0x4c, 0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01,
    0x40, 0x00, 0x00, 0x07, 0x10, 0xd1, 0xff, 0xfe, 0x07, 0x22, 0xa2, 0xff, 0x01, 0x00,
};

typedef struct {
    gchar* path;
    gboolean finite; /* played a known number of times */
} File;

typedef struct {
    GdkPaintable* paintable;
    gboolean finite;
    gboolean fresh; /* on its first frame */
    gint invalidations;
} Anim;

typedef struct {
    gchar* dir;
    GPtrArray* files;  /* File* */
    GPtrArray* loaded; /* AnimationFrames*, with loaded_finite */
    GArray* loaded_finite;
    GPtrArray* anims; /* Anim* */
} World;

static guint32 hash_bytes(const guchar* data, gsize len) {
    guint32 h = 2166136261u;
    for (gsize i = 0; i < len; i++) h = (h ^ data[i]) * 16777619u;
    return h;
}

static void add_file(World* w, const guint8* data, gsize len, gboolean finite) {
    File* f = g_new0(File, 1);
    f->path = g_strdup_printf("%s/f%u", w->dir, w->files->len);
    f->finite = finite;
    g_file_set_contents(f->path, (const gchar*)data, (gssize)len, NULL);
    g_ptr_array_add(w->files, f);
}

static void add_gif(World* w, gboolean forever) {
    guint width = 1 + gtk_side_pick(40);
    guint height = 1 + gtk_side_pick(40);
    gint loops = gtk_side_pick(3) == 0 ? -1 : gtk_side_pick(4); /* -1: no loop extension (once), 0: forever */
    if (forever) loops = 0;
    GByteArray* a = gif_begin(width, height, loops);
    guint frames = forever ? 2 + gtk_side_pick(4) : 1 + gtk_side_pick(6);
    for (guint k = 0; k < frames; k++) {
        guint fw = 1 + gtk_side_pick((gint)width);
        guint fh = 1 + gtk_side_pick((gint)height);
        guint x = gtk_side_pick((gint)(width - fw + 1));
        guint y = gtk_side_pick((gint)(height - fh + 1));
        guint8* idx = g_malloc((gsize)fw * fh);
        for (guint i = 0; i < fw * fh; i++) idx[i] = (guint8)gtk_side_pick(4);
        gif_frame(a, x, y, fw, fh, idx, gtk_side_pick(4), gtk_side_pick(3) == 0 ? gtk_side_pick(4) : -1,
                  gtk_side_pick(5));
        g_free(idx);
    }
    GBytes* bytes = gif_finish(a);
    gsize len = 0;
    const guint8* data = g_bytes_get_data(bytes, &len);
    add_file(w, data, len, loops != 0);
    if (!forever && gtk_side_pick(4) == 0) add_file(w, data, 13 + gtk_side_pick((gint)len - 13), loops != 0);
    g_bytes_unref(bytes);
}

/* A paintable in words; its render when its frame is known */
static void describe(GString* s, Anim* a, gboolean render) {
    GdkPaintable* p = a->paintable;
    g_string_append_printf(s, " [%s w %d h %d flags %d", G_OBJECT_TYPE_NAME(p), gdk_paintable_get_intrinsic_width(p),
                           gdk_paintable_get_intrinsic_height(p), gdk_paintable_get_flags(p));
    if (render) {
        gdouble width = 1 + gtk_side_pick(60);
        gdouble height = 1 + gtk_side_pick(60);
        GtkSnapshot* snap = gtk_snapshot_new();
        gdk_paintable_snapshot(p, snap, width, height);
        GskRenderNode* node = gtk_snapshot_free_to_node(snap);
        if (node != NULL && gsk_render_node_get_node_type(node) == GSK_TEXTURE_NODE) {
            GdkTexture* t = gsk_texture_node_get_texture(node);
            gint tw = gdk_texture_get_width(t);
            gint th = gdk_texture_get_height(t);
            guchar* data = g_malloc((gsize)tw * th * 4);
            gdk_texture_download(t, data, (gsize)tw * 4);
            graphene_rect_t r;
            gsk_render_node_get_bounds(node, &r);
            g_string_append_printf(s, " render %.0fx%.0f texture %dx%d hash %08x", r.size.width, r.size.height, tw,
                                   th, hash_bytes(data, (gsize)tw * th * 4));
            g_free(data);
        } else {
            g_string_append_printf(s, " render %d", node != NULL ? (gint)gsk_render_node_get_node_type(node) : -1);
        }
        if (node != NULL) gsk_render_node_unref(node);
    }
    g_string_append(s, "]");
}

static void on_invalidate(GdkPaintable* p, gpointer data) {
    (void)p;
    ((Anim*)data)->invalidations++;
}

static void anim_free(gpointer data) {
    Anim* a = data;
    g_signal_handlers_disconnect_by_data(a->paintable, a);
    g_object_unref(a->paintable);
    g_free(a);
}

static void step(World* w, guint round, guint k) {
    GString* s = g_string_new(NULL);
    gint what = gtk_side_pick(9);
    if (what <= 2 && w->loaded->len > 0 && gtk_side_pick(2)) what = 3; /* frames loaded: played soon */
    switch (what >= 7 ? 4 : what) {
    case 0:
    case 1:
    case 2: { /* load */
        File* f = w->files->pdata[gtk_side_pick((gint)w->files->len)];
        static const gint SIDES[] = {0, 1, 7, 30, 100, 600, 3000, 6000};
        gint width = SIDES[gtk_side_pick(G_N_ELEMENTS(SIDES))] + gtk_side_pick(5);
        gint height = SIDES[gtk_side_pick(G_N_ELEMENTS(SIDES))] + gtk_side_pick(5);
        switch (gtk_side_pick(12)) {
        case 0: /* refused by the budget (nothing allocated): its part given back */
            width = height = 60000;
            break;
        case 1: /* over the budget of one animation: scaled down (about 256 MB) */
        case 2:
            width = 8000 + gtk_side_pick(4000);
            height = 4000 + gtk_side_pick(8000);
            break;
        default:
            break;
        }
        gboolean cancel = gtk_side_pick(6) == 0;
        GCancellable* cancellable = cancel ? g_cancellable_new() : NULL;
        if (cancel) g_cancellable_cancel(cancellable);
        AnimationFrames* frames = CALL(animation_frames_load)(f->path, width, height, cancellable);
        g_string_append_printf(s, "load %s %dx%d cancelled %d: %s", f->path, width, height, cancel,
                               frames != NULL ? "frames" : "(null)");
        if (frames != NULL) {
            g_ptr_array_add(w->loaded, frames);
            g_array_append_val(w->loaded_finite, f->finite);
        }
        g_clear_object(&cancellable);
        break;
    }
    case 3: { /* a paintable, or frames freed */
        if (w->loaded->len == 0) {
            GdkPaintable* p = CALL(lookin_animation_new)(NULL);
            g_string_append_printf(s, "new NULL: %p", (void*)p);
            break;
        }
        guint i = gtk_side_pick((gint)w->loaded->len);
        AnimationFrames* frames = g_ptr_array_steal_index(w->loaded, i);
        gboolean finite = g_array_index(w->loaded_finite, gboolean, i);
        g_array_remove_index(w->loaded_finite, i);
        if (gtk_side_pick(4) == 0) {
            CALL(animation_frames_free)(frames);
            g_string_append(s, "frames freed");
            break;
        }
        Anim* a = g_new0(Anim, 1);
        a->paintable = CALL(lookin_animation_new)(frames);
        a->finite = finite;
        a->fresh = TRUE;
        g_signal_connect(a->paintable, "invalidate-contents", G_CALLBACK(on_invalidate), a);
        g_ptr_array_add(w->anims, a);
        g_string_append(s, "new");
        describe(s, a, TRUE);
        break;
    }
    case 4: { /* wait past the finite ones: at most 6 frames x 40 ms x 3 plays */
        gtk_side_wait(NULL, 2000);
        for (guint i = 0; i < w->anims->len; i++) ((Anim*)w->anims->pdata[i])->fresh = FALSE;
        g_string_append(s, "waited:");
        for (guint i = 0; i < w->anims->len; i++) {
            Anim* a = w->anims->pdata[i];
            describe(s, a, a->finite);
            if (a->finite) {
                g_string_append_printf(s, " invalidations %d", a->invalidations);
            } else {
                /* Forever, a frame every 20 to 40 ms: still going, at that pace */
                g_string_append_printf(s, " going %d", a->invalidations > 30);
            }
            a->invalidations = 0;
        }
        break;
    }
    case 5: { /* drawn */
        g_string_append(s, "drawn:");
        for (guint i = 0; i < w->anims->len; i++) {
            Anim* a = w->anims->pdata[i];
            describe(s, a, a->fresh);
        }
        break;
    }
    default: /* released */
        if (w->anims->len > 0) g_ptr_array_remove_index(w->anims, gtk_side_pick((gint)w->anims->len));
        g_string_append_printf(s, "released, %u left", w->anims->len);
        break;
    }
    gchar** parts = g_strsplit(s->str, w->dir, -1);
    gchar* text = g_strjoinv("DIR", parts);
    g_strfreev(parts);
    /* The old C's functions are renamed c_<name> */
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
        w.dir = g_dir_make_tmp("animation-XXXXXX", NULL);
        w.files = g_ptr_array_new_with_free_func(file_free);
        w.loaded = g_ptr_array_new();
        w.loaded_finite = g_array_new(FALSE, FALSE, sizeof(gboolean));
        w.anims = g_ptr_array_new_with_free_func(anim_free);
        gint gifs = 1 + gtk_side_pick(3);
        for (gint i = 0; i < gifs; i++) add_gif(&w, FALSE);
        add_gif(&w, TRUE);
        add_file(&w, WEBP, sizeof(WEBP), TRUE);
        if (gtk_side_pick(2)) add_file(&w, WEBP, 20 + gtk_side_pick(sizeof(WEBP) - 20), TRUE);
        add_file(&w, (const guint8*)"no picture here", 15, TRUE);
        File* missing = g_new0(File, 1);
        missing->path = g_strdup_printf("%s/missing.gif", w.dir);
        g_ptr_array_add(w.files, missing);
        guint steps = 4 + gtk_side_pick(16);
        for (guint k = 0; k < steps; k++) step(&w, round, k);
        g_ptr_array_unref(w.anims);
        for (guint i = 0; i < w.loaded->len; i++) CALL(animation_frames_free)(w.loaded->pdata[i]);
        g_ptr_array_unref(w.loaded);
        g_array_unref(w.loaded_finite);
        g_ptr_array_unref(w.files);
        gtk_side_remove_tree(w.dir);
        g_free(w.dir);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "animation", run);
}

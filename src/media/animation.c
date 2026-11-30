/* Animated image paintable (see animation.h). */
#include "media/animation.h"

#include "media/gif_decoder.h"
#include "media/image_utils.h"
#include "media/webp_decoder.h"

#include <math.h>

/* Largest file read, memory budget of the frames of an animation and of all */
#define MAX_FILE_BYTES (64u * 1024 * 1024)
#define MAX_FRAMES_BYTES ((gint64)256 * 1024 * 1024)
#define MAX_TOTAL_BYTES ((gint64)512 * 1024 * 1024)
/* Frames are not decoded smaller than this part of the size shown */
#define MIN_FRAME_SCALE 0.25

struct _AnimationFrames {
    GPtrArray* textures;   /* GdkTexture*, all of the same size */
    GArray* delays;        /* guint milliseconds, one per texture */
    guint play_count;      /* 0: forever */
    gint width;            /* size shown (the textures may be smaller) */
    gint height;
    gint64 reserved;       /* its part of MAX_TOTAL_BYTES */
};

static GMutex budget_lock;
static gint64 budget_used;

/* Take up to want bytes of the budget: what was given */
static gint64 budget_take(gint64 want) {
    g_mutex_lock(&budget_lock);
    gint64 given = CLAMP(MAX_TOTAL_BYTES - budget_used, 0, MIN(want, MAX_FRAMES_BYTES));
    budget_used += given;
    g_mutex_unlock(&budget_lock);
    return given;
}

static void budget_release(gint64 bytes) {
    g_mutex_lock(&budget_lock);
    budget_used -= bytes;
    g_mutex_unlock(&budget_lock);
}

void animation_frames_free(AnimationFrames* frames) {
    if (frames == NULL) {
        return;
    }
    g_ptr_array_unref(frames->textures);
    g_array_unref(frames->delays);
    budget_release(frames->reserved);
    g_free(frames);
}

/* A GIF or a WebP decoder: one of them is set */
typedef struct {
    GifDecoder* gif;
    WebpDecoder* webp;
} Source;

static gboolean source_open(Source* src, const gchar* path) {
    GMappedFile* mapped = g_mapped_file_new(path, FALSE, NULL);
    if (mapped == NULL) {
        return FALSE;
    }
    if (g_mapped_file_get_length(mapped) > MAX_FILE_BYTES) {
        g_mapped_file_unref(mapped);
        return FALSE;
    }
    GBytes* bytes = g_mapped_file_get_bytes(mapped);
    g_mapped_file_unref(mapped);
    src->webp = webp_decoder_new(bytes);
    src->gif = src->webp == NULL ? gif_decoder_new(bytes, NULL) : NULL;
    g_bytes_unref(bytes);
    return src->webp != NULL || src->gif != NULL;
}

static void source_close(Source* src) {
    webp_decoder_free(src->webp);
    gif_decoder_free(src->gif);
}

static guint source_frame_count(Source* src) {
    return src->webp != NULL ? webp_decoder_get_frame_count(src->webp) : gif_decoder_get_frame_count(src->gif);
}

static guint source_play_count(Source* src) {
    return src->webp != NULL ? webp_decoder_get_play_count(src->webp) : gif_decoder_get_play_count(src->gif);
}

static gboolean source_next_frame(Source* src, guint* delay) {
    return src->webp != NULL ? webp_decoder_next_frame(src->webp, delay) : gif_decoder_next_frame(src->gif, delay);
}

/* Texture of the decoder's canvas scaled to width x height */
static GdkTexture* canvas_texture(Source* src, gint width, gint height) {
    gint w = src->webp != NULL ? webp_decoder_get_width(src->webp) : gif_decoder_get_width(src->gif);
    gint h = src->webp != NULL ? webp_decoder_get_height(src->webp) : gif_decoder_get_height(src->gif);
    const guint8* pixels = src->webp != NULL ? webp_decoder_get_canvas(src->webp) : gif_decoder_get_canvas(src->gif);
    GdkPixbuf* canvas = gdk_pixbuf_new_from_data(pixels, GDK_COLORSPACE_RGB, TRUE, 8, w, h, w * 4, NULL, NULL);
    /* Both calls copy the pixels: the canvas changes with the next frame */
    GdkPixbuf* frame = (w == width && h == height)
                           ? gdk_pixbuf_copy(canvas)
                           : gdk_pixbuf_scale_simple(canvas, width, height, GDK_INTERP_BILINEAR);
    g_object_unref(canvas);
    if (frame == NULL) {
        return NULL;
    }
    GdkTexture* texture = texture_new_for_pixbuf(frame);
    g_object_unref(frame);
    return texture;
}

AnimationFrames* animation_frames_load(const gchar* path, gint width, gint height, GCancellable* cancellable) {
    Source src = { NULL, NULL };
    if (!source_open(&src, path)) {
        return NULL;
    }
    guint count = source_frame_count(&src);
    if (count < 2) {
        source_close(&src);
        return NULL;
    }

    width = MAX(width, 1);
    height = MAX(height, 1);
    gdouble need = (gdouble)width * height * 4 * count;
    gint64 given = budget_take((gint64)MIN(need, (gdouble)MAX_FRAMES_BYTES));
    gdouble scale = MIN(1.0, sqrt((gdouble)given / need));
    if (scale < MIN_FRAME_SCALE) {
        budget_release(given);
        source_close(&src);
        return NULL;
    }
    gint frame_w = MAX(1, (gint)(width * scale));
    gint frame_h = MAX(1, (gint)(height * scale));

    AnimationFrames* frames = g_new0(AnimationFrames, 1);
    frames->textures = g_ptr_array_new_with_free_func(g_object_unref);
    frames->delays = g_array_new(FALSE, FALSE, sizeof(guint));
    frames->play_count = source_play_count(&src);
    frames->width = width;
    frames->height = height;
    frames->reserved = given;
    guint delay = 0;
    while (frames->textures->len < count && !g_cancellable_is_cancelled(cancellable) &&
           source_next_frame(&src, &delay)) {
        GdkTexture* texture = canvas_texture(&src, frame_w, frame_h);
        if (texture == NULL) {
            break;
        }
        g_ptr_array_add(frames->textures, texture);
        g_array_append_val(frames->delays, delay);
    }
    source_close(&src);
    if (frames->textures->len < 2 || g_cancellable_is_cancelled(cancellable)) {
        animation_frames_free(frames);
        return NULL;
    }
    return frames;
}

struct _LookinAnimation {
    GObject parent;
    AnimationFrames* frames;
    guint current;
    guint plays_done;
    guint timer;
};

static void lookin_animation_paintable_init(GdkPaintableInterface* iface);

G_DEFINE_FINAL_TYPE_WITH_CODE(LookinAnimation, lookin_animation, G_TYPE_OBJECT,
                              G_IMPLEMENT_INTERFACE(GDK_TYPE_PAINTABLE, lookin_animation_paintable_init))

static gboolean on_tick(gpointer data);

static void schedule(LookinAnimation* self) {
    guint delay = g_array_index(self->frames->delays, guint, self->current);
    self->timer = g_timeout_add(MAX(delay, 20), on_tick, self);
}

static gboolean on_tick(gpointer data) {
    LookinAnimation* self = data;
    self->timer = 0;
    guint next = self->current + 1;
    if (next >= self->frames->textures->len) {
        self->plays_done++;
        if (self->frames->play_count != 0 && self->plays_done >= self->frames->play_count) {
            return G_SOURCE_REMOVE; /* stays on the last frame */
        }
        next = 0;
    }
    self->current = next;
    gdk_paintable_invalidate_contents(GDK_PAINTABLE(self));
    schedule(self);
    return G_SOURCE_REMOVE;
}

static void lookin_animation_snapshot(GdkPaintable* paintable, GdkSnapshot* snapshot, double width, double height) {
    LookinAnimation* self = LOOKIN_ANIMATION(paintable);
    GdkPaintable* frame = g_ptr_array_index(self->frames->textures, self->current);
    gdk_paintable_snapshot(frame, snapshot, width, height);
}

static int lookin_animation_get_intrinsic_width(GdkPaintable* paintable) {
    return LOOKIN_ANIMATION(paintable)->frames->width;
}

static int lookin_animation_get_intrinsic_height(GdkPaintable* paintable) {
    return LOOKIN_ANIMATION(paintable)->frames->height;
}

static void lookin_animation_paintable_init(GdkPaintableInterface* iface) {
    iface->snapshot = lookin_animation_snapshot;
    iface->get_intrinsic_width = lookin_animation_get_intrinsic_width;
    iface->get_intrinsic_height = lookin_animation_get_intrinsic_height;
}

static void lookin_animation_finalize(GObject* object) {
    LookinAnimation* self = LOOKIN_ANIMATION(object);
    if (self->timer != 0) {
        g_source_remove(self->timer);
    }
    animation_frames_free(self->frames);
    G_OBJECT_CLASS(lookin_animation_parent_class)->finalize(object);
}

static void lookin_animation_class_init(LookinAnimationClass* klass) {
    G_OBJECT_CLASS(klass)->finalize = lookin_animation_finalize;
}

static void lookin_animation_init(LookinAnimation* self) {
    (void)self;
}

GdkPaintable* lookin_animation_new(AnimationFrames* frames) {
    g_return_val_if_fail(frames != NULL && frames->textures->len > 0, NULL);
    LookinAnimation* self = g_object_new(LOOKIN_TYPE_ANIMATION, NULL);
    self->frames = frames;
    schedule(self);
    return GDK_PAINTABLE(self);
}

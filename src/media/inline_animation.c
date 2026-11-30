/* Animated pictures in rendered documents (see inline_animation.h). */
#include "media/inline_animation.h"

#include "media/animation.h"
#include "media/image_utils.h"

typedef struct {
    gchar* path;
    gint width;
    gint height;
} Request;

static void request_free(gpointer data) {
    Request* rq = data;
    g_free(rq->path);
    g_free(rq);
}

static void load_thread(GTask* task, gpointer source, gpointer data, GCancellable* cancellable) {
    (void)source;
    const Request* rq = data;
    AnimationFrames* frames = animation_frames_load(rq->path, rq->width, rq->height, cancellable);
    g_task_return_pointer(task, frames, (GDestroyNotify)animation_frames_free);
}

static void on_loaded(GObject* source, GAsyncResult* result, gpointer data) {
    (void)source;
    GWeakRef* ref = data;
    LookinFitImage* fit = g_weak_ref_get(ref);
    AnimationFrames* frames = g_task_propagate_pointer(G_TASK(result), NULL);
    if (frames != NULL && fit != NULL) {
        GdkPaintable* animation = lookin_animation_new(frames); /* takes the frames */
        fit_image_set_animation(fit, animation);
        g_object_unref(animation);
    } else {
        animation_frames_free(frames);
    }
    g_clear_object(&fit);
    g_weak_ref_clear(ref);
    g_free(ref);
}

static void cancel_and_unref(gpointer cancellable) {
    g_cancellable_cancel(cancellable);
    g_object_unref(cancellable);
}

GdkPaintable* inline_image_new(GdkPixbuf* pix, GtkTextView* view) {
    GdkTexture* texture = texture_new_for_pixbuf(pix);
    GdkPaintable* paintable = fit_image_new(texture, view);
    g_object_unref(texture);
    const gchar* path = pixbuf_animated_file(pix);
    if (path == NULL) return paintable;

    LookinFitImage* fit = LOOKIN_FIT_IMAGE(paintable);
    fit_image_expect_animation(fit);
    Request* rq = g_new0(Request, 1);
    rq->path = g_strdup(path);
    rq->width = gdk_pixbuf_get_width(pix);
    rq->height = gdk_pixbuf_get_height(pix);
    GCancellable* cancellable = g_cancellable_new();
    g_object_set_data_full(G_OBJECT(fit), "lookin-animation-load", cancellable, cancel_and_unref);
    GWeakRef* ref = g_new0(GWeakRef, 1);
    g_weak_ref_init(ref, fit);
    GTask* task = g_task_new(NULL, cancellable, on_loaded, ref);
    /* A result that is ready when cancelled is freed by on_loaded() */
    g_task_set_check_cancellable(task, FALSE);
    g_task_set_task_data(task, rq, request_free);
    g_task_run_in_thread(task, load_thread);
    g_object_unref(task);
    return paintable;
}

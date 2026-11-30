#ifndef IMAGE_UTILS_H
#define IMAGE_UTILS_H

/* Image helpers shared by the previews and rich renderers. No AppData. */
#include <gtk/gtk.h>

/* Texture with the pixels of a pixbuf (replaces gdk_texture_new_for_pixbuf(),
 * deprecated in GTK 4.20). Safe to call from a worker thread. */
GdkTexture* texture_new_for_pixbuf(GdkPixbuf* pixbuf);

/* Decode an encoded image (PNG, JPEG...) scaled down to max_width pixels
 * (0: full size); NULL if it cannot be decoded */
GdkPixbuf* pixbuf_from_bytes(const guchar* data, gsize len, gint max_width);

/* Image of a "data:image/...;base64," URI (pixbuf_from_bytes()); NULL if the
 * URI is not a base64 image */
GdkPixbuf* pixbuf_from_data_uri(const gchar* uri, gint max_width);

/* The local file to decode for the picture file a document names at path,
 * NULL when there is none: path itself when it is a regular file, unless
 * a function was set (image_file_set_func(): a copy of a remote machine's
 * file). Caller frees. */
gchar* image_file_local(const gchar* path);
/* What image_file_local() asks (NULL: the plain test); set once at start */
typedef gchar* (*ImageFileFunc)(const gchar* path);
void image_file_set_func(ImageFileFunc func);

/* Image file scaled down to max_width pixels (0: full size), never scaled
 * up; NULL if it cannot be read */
GdkPixbuf* pixbuf_from_file(const gchar* path, gint max_width);
/* The file a pixbuf of pixbuf_from_file() comes from when its format may be
 * animated (GIF, WebP), else NULL */
const gchar* pixbuf_animated_file(GdkPixbuf* pixbuf);
/* TRUE when a file starting with head is of such a format */
gboolean file_may_be_animated(const guint8* head, gsize len);

/* Paintable for a text view: the texture at its natural size, scaled down
 * to fit the width of view (NULL view: natural size), following resizes
 * like CSS "max-width: 100%". Main thread. */
/* Images shown with fit_image_new() are decoded at most this wide (memory
 * bound), then drawn at the width of the view */
#define FIT_IMAGE_MAX_WIDTH 2560

#define LOOKIN_TYPE_FIT_IMAGE (lookin_fit_image_get_type())
G_DECLARE_FINAL_TYPE(LookinFitImage, lookin_fit_image, LOOKIN, FIT_IMAGE, GObject)
GdkPaintable* fit_image_new(GdkTexture* texture, GtkTextView* view);
/* An animation will come (called before the image is put in a text: GTK then
 * follows its changes), and here it is: drawn in place of the texture */
void fit_image_expect_animation(LookinFitImage* fit);
void fit_image_set_animation(LookinFitImage* fit, GdkPaintable* animation);

#endif /* IMAGE_UTILS_H */

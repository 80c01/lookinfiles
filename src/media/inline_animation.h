#ifndef INLINE_ANIMATION_H
#define INLINE_ANIMATION_H

/* The pictures of a rendered document (Markdown, HTML, Org...): animated
 * GIF and WebP files play in place. */
#include <gtk/gtk.h>

/* Paintable for pix fitted to the width of view (fit_image_new()). A pixbuf
 * of pixbuf_from_file() from an animated file shows its first frame while a
 * worker thread decodes the others, then plays; the work stops when the
 * paintable is released. Main thread. */
GdkPaintable* inline_image_new(GdkPixbuf* pix, GtkTextView* view);

#endif /* INLINE_ANIMATION_H */

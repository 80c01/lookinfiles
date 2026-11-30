#ifndef WEBP_DECODER_H
#define WEBP_DECODER_H

/* WebP decoder: frames composed one at a time on an RGBA canvas by
 * libwebpdemux (optional, HAVE_WEBP: without it webp_decoder_new() returns
 * NULL). The counterpart of gif_decoder.h, usable from a worker thread. */
#include <glib.h>

/* Largest canvas accepted, in pixels */
#define WEBP_MAX_PIXELS (64u * 1024 * 1024)

typedef struct _WebpDecoder WebpDecoder;

/* TRUE when the first len bytes of a file are those of a WebP file */
gboolean webp_is_webp(const guint8* head, gsize len);

/* Decoder over a WebP file in memory (keeps a reference to data), still
 * images too (one frame). NULL if it is not one or cannot be decoded. */
WebpDecoder* webp_decoder_new(GBytes* data);
void webp_decoder_free(WebpDecoder* webp);

gint webp_decoder_get_width(WebpDecoder* webp);
gint webp_decoder_get_height(WebpDecoder* webp);
guint webp_decoder_get_frame_count(WebpDecoder* webp);
/* How many times the animation is played: 0 = forever */
guint webp_decoder_get_play_count(WebpDecoder* webp);

/* Compose the next frame. delay_ms (may be NULL) receives how long it is
 * shown (browser rule: 10 ms or less is shown 100 ms). FALSE when there is
 * no other frame. */
gboolean webp_decoder_next_frame(WebpDecoder* webp, guint* delay_ms);

/* Canvas after the last webp_decoder_next_frame(): R, G, B, A bytes (not
 * premultiplied), rows of width * 4 bytes. Owned by the decoder, changed by
 * the next call; NULL before the first frame. */
const guint8* webp_decoder_get_canvas(WebpDecoder* webp);

#endif /* WEBP_DECODER_H */

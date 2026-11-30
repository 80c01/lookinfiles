/* WebP frames through libwebpdemux (see webp_decoder.h). */
#include "media/webp_decoder.h"

#include <string.h>

#ifdef HAVE_WEBP
#include <webp/decode.h>
#include <webp/demux.h>
#endif

gboolean webp_is_webp(const guint8* head, gsize len) {
    return len >= 12 && memcmp(head, "RIFF", 4) == 0 && memcmp(head + 8, "WEBP", 4) == 0;
}

#ifdef HAVE_WEBP

struct _WebpDecoder {
    GBytes* data;
    WebPAnimDecoder* anim;
    WebPAnimInfo info;
    guint8* canvas; /* owned by anim */
    int shown_until; /* end of the last frame, ms */
};

WebpDecoder* webp_decoder_new(GBytes* data) {
    gsize len = 0;
    const guint8* bytes = g_bytes_get_data(data, &len);
    int w = 0, h = 0;
    if (bytes == NULL || !webp_is_webp(bytes, len) || !WebPGetInfo(bytes, len, &w, &h) || w <= 0 || h <= 0 ||
        (guint64)w * (guint64)h > WEBP_MAX_PIXELS) {
        return NULL;
    }
    WebPData input = { bytes, len };
    WebPAnimDecoder* anim = WebPAnimDecoderNew(&input, NULL);
    if (anim == NULL) return NULL;
    WebpDecoder* webp = g_new0(WebpDecoder, 1);
    webp->anim = anim;
    webp->data = g_bytes_ref(data);
    if (!WebPAnimDecoderGetInfo(anim, &webp->info) || webp->info.canvas_width == 0 || webp->info.canvas_height == 0) {
        webp_decoder_free(webp);
        return NULL;
    }
    return webp;
}

void webp_decoder_free(WebpDecoder* webp) {
    if (webp == NULL) return;
    WebPAnimDecoderDelete(webp->anim);
    g_bytes_unref(webp->data);
    g_free(webp);
}

gint webp_decoder_get_width(WebpDecoder* webp) {
    return (gint)webp->info.canvas_width;
}

gint webp_decoder_get_height(WebpDecoder* webp) {
    return (gint)webp->info.canvas_height;
}

guint webp_decoder_get_frame_count(WebpDecoder* webp) {
    return webp->info.frame_count;
}

guint webp_decoder_get_play_count(WebpDecoder* webp) {
    return webp->info.loop_count;
}

gboolean webp_decoder_next_frame(WebpDecoder* webp, guint* delay_ms) {
    uint8_t* canvas = NULL;
    int until = 0;
    if (!WebPAnimDecoderHasMoreFrames(webp->anim) || !WebPAnimDecoderGetNext(webp->anim, &canvas, &until)) {
        return FALSE;
    }
    webp->canvas = canvas;
    int delay = until - webp->shown_until;
    webp->shown_until = until;
    if (delay_ms != NULL) *delay_ms = delay <= 10 ? 100 : (guint)delay;
    return TRUE;
}

const guint8* webp_decoder_get_canvas(WebpDecoder* webp) {
    return webp->canvas;
}

#else /* !HAVE_WEBP */

WebpDecoder* webp_decoder_new(GBytes* data) {
    (void)data;
    return NULL;
}

void webp_decoder_free(WebpDecoder* webp) {
    (void)webp;
}

gint webp_decoder_get_width(WebpDecoder* webp) {
    (void)webp;
    return 0;
}

gint webp_decoder_get_height(WebpDecoder* webp) {
    (void)webp;
    return 0;
}

guint webp_decoder_get_frame_count(WebpDecoder* webp) {
    (void)webp;
    return 0;
}

guint webp_decoder_get_play_count(WebpDecoder* webp) {
    (void)webp;
    return 0;
}

gboolean webp_decoder_next_frame(WebpDecoder* webp, guint* delay_ms) {
    (void)webp;
    (void)delay_ms;
    return FALSE;
}

const guint8* webp_decoder_get_canvas(WebpDecoder* webp) {
    (void)webp;
    return NULL;
}

#endif

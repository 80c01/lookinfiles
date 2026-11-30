/* Unit tests for src/media/webp_decoder.c: detection, frames, bad data. */
#include "media/webp_decoder.h"

/* Two 2x2 lossless frames, red then blue, 80 and 120 ms, played 3 times */
static const guint8 WEBP[] = {
    0x52, 0x49, 0x46, 0x46, 0x84, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x58,
    0x0a, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x41, 0x4e,
    0x49, 0x4d, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x41, 0x4e, 0x4d, 0x46,
    0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x50, 0x00, 0x00, 0x02, 0x56, 0x50, 0x38, 0x4c, 0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x40, 0x00,
    0x00, 0x07, 0x10, 0xfd, 0x8f, 0xfe, 0x07, 0x22, 0xa2, 0xff, 0x01, 0x00, 0x41, 0x4e, 0x4d, 0x46,
    0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x78, 0x00, 0x00, 0x00, 0x56, 0x50, 0x38, 0x4c, 0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x40, 0x00,
    0x00, 0x07, 0x10, 0xd1, 0xff, 0xfe, 0x07, 0x22, 0xa2, 0xff, 0x01, 0x00,
};

static void test_detection(void) {
    g_assert_true(webp_is_webp(WEBP, sizeof(WEBP)));
    g_assert_false(webp_is_webp(WEBP, 11));
    g_assert_false(webp_is_webp((const guint8*)"RIFF....WAVE", 12));
}

#ifdef HAVE_WEBP
static void test_frames(void) {
    GBytes* bytes = g_bytes_new_static(WEBP, sizeof(WEBP));
    WebpDecoder* webp = webp_decoder_new(bytes);
    g_bytes_unref(bytes);
    g_assert_nonnull(webp);
    g_assert_cmpint(webp_decoder_get_width(webp), ==, 2);
    g_assert_cmpint(webp_decoder_get_height(webp), ==, 2);
    g_assert_cmpuint(webp_decoder_get_frame_count(webp), ==, 2);
    g_assert_cmpuint(webp_decoder_get_play_count(webp), ==, 3);
    guint delay = 0;
    g_assert_true(webp_decoder_next_frame(webp, &delay));
    g_assert_cmpuint(delay, ==, 80);
    g_assert_cmpuint(webp_decoder_get_canvas(webp)[0], ==, 255);
    g_assert_cmpuint(webp_decoder_get_canvas(webp)[2], ==, 0);
    g_assert_true(webp_decoder_next_frame(webp, &delay));
    g_assert_cmpuint(delay, ==, 120);
    g_assert_cmpuint(webp_decoder_get_canvas(webp)[0], ==, 0);
    g_assert_cmpuint(webp_decoder_get_canvas(webp)[2], ==, 255);
    g_assert_false(webp_decoder_next_frame(webp, &delay));
    webp_decoder_free(webp);
}
#endif

static void test_bad_data(void) {
    for (gsize len = 0; len < sizeof(WEBP); len++) { /* truncated: no crash */
        GBytes* bytes = g_bytes_new(WEBP, len);
        WebpDecoder* webp = webp_decoder_new(bytes);
        g_bytes_unref(bytes);
        while (webp != NULL && webp_decoder_next_frame(webp, NULL)) {
        }
        webp_decoder_free(webp);
    }
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/webp_decoder/detection", test_detection);
#ifdef HAVE_WEBP
    g_test_add_func("/webp_decoder/frames", test_frames);
#endif
    g_test_add_func("/webp_decoder/bad_data", test_bad_data);
    return g_test_run();
}

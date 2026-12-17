/* Unit tests of track_menu (rust/lookin/src/media/track_menu.rs) on a model
 * of the stream (the media_player functions wrapped: TEST_WRAP_test_track_menu
 * in the Makefile): the buttons shown only when there is a choice, their
 * labels ("Audio: English", "Subtitles: Off", "-"), the tooltips with and
 * without the keys, the popovers' items (Off first for subtitles, the
 * current one marked), an item clicked setting the track and closing the
 * popover, a change of tracks followed. Needs a display: skipped without
 * one. */
/* Unit tests of track_menu (rust/lookin/src/media/track_menu.rs) on real
 * media_player streams: the buttons shown only when there is a choice, the
 * tooltips with and without the keys; with GStreamer, on files made by the
 * test (media_test_files.h, silent): their labels ("Audio: English - Main",
 * "Subtitles: movie.srt", "Subtitles: Off"), the popovers' items (Off
 * first for subtitles, the current one marked), an item clicked setting
 * the track and closing the popover, a change of tracks followed. Needs a
 * display: skipped without one; the GStreamer part skipped without
 * GStreamer or its plugins. */
#include "media/track_menu.h"
#include "media/media_player.h"
#include "display_test.h"
#include "media_test_files.h"

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* Spin until the button's label is text (at most 10 s) */
static void poll_label(GtkWidget* button, const gchar* text) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (g_strcmp0(gtk_menu_button_get_label(GTK_MENU_BUTTON(button)), text) != 0 &&
           g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_cmpstr(gtk_menu_button_get_label(GTK_MENU_BUTTON(button)), ==, text);
}

static gboolean visible_soon(GtkWidget* w) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!gtk_widget_get_visible(w) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    return gtk_widget_get_visible(w);
}

/* The items of a button's popover */
static GPtrArray* items_of(GtkWidget* button) {
    GPtrArray* items = g_ptr_array_new();
    GtkWidget* scroll = gtk_popover_get_child(gtk_menu_button_get_popover(GTK_MENU_BUTTON(button)));
    if (scroll == NULL) return items;
    GtkWidget* box = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(scroll));
    if (GTK_IS_VIEWPORT(box)) box = gtk_viewport_get_child(GTK_VIEWPORT(box));
    for (GtkWidget* i = gtk_widget_get_first_child(box); i != NULL; i = gtk_widget_get_next_sibling(i)) {
        g_ptr_array_add(items, i);
    }
    return items;
}

static void test_buttons(void) {
    if (no_display()) return;
    /* No file (or no GStreamer): nothing to choose */
    GtkMediaStream* stream = media_player_new();
    GtkWidget* menu = track_menu_new(stream, TRUE);
    GtkWidget* win = display_test_window(menu);
    g_assert_true(gtk_widget_has_css_class(menu, "track-menu"));
    GtkWidget* audio = gtk_widget_get_first_child(menu);
    GtkWidget* subs = gtk_widget_get_last_child(menu);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(audio), ==, "Audio Track (a)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(subs), ==, "Subtitles (s)");
    g_assert_false(gtk_widget_get_visible(audio));
    g_assert_false(gtk_widget_get_visible(subs));
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
    /* Without the keys, on what is not a player */
    GtkMediaStream* plain = gtk_media_file_new();
    GtkWidget* keyless = g_object_ref_sink(track_menu_new(plain, FALSE));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(gtk_widget_get_first_child(keyless)), ==, "Audio Track");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(gtk_widget_get_last_child(keyless)), ==, "Subtitles");
    g_assert_false(gtk_widget_get_visible(gtk_widget_get_first_child(keyless)));
    g_object_unref(keyless);
    g_object_unref(plain);
    g_object_unref(stream);
}

static void test_movie(void) {
    if (no_display()) return;
    if (!media_test_init()) {
        g_test_skip("no GStreamer or no plugins to make the media files");
        return;
    }
    gchar* dir = g_dir_make_tmp("test-track-menu-XXXXXX", NULL);
    gchar* movie = media_test_make(dir, MEDIA_TEST_MOVIE);
    gchar* tone = media_test_make(dir, MEDIA_TEST_TONE);
    if (movie == NULL || tone == NULL) {
        g_test_skip("the media files could not be made");
        return;
    }
    GtkMediaStream* stream = media_player_new();
    gtk_media_stream_set_muted(stream, TRUE);
    GtkWidget* menu = track_menu_new(stream, TRUE);
    GtkWidget* win = display_test_window(menu);
    GtkWidget* audio = gtk_widget_get_first_child(menu);
    GtkWidget* subs = gtk_widget_get_last_child(menu);
    /* Two audio tracks; one embedded subtitle track and two files beside,
     * the first file shown */
    gtk_media_file_set_filename(GTK_MEDIA_FILE(stream), movie);
    g_assert_true(visible_soon(audio));
    g_assert_true(gtk_widget_get_visible(subs));
    poll_label(audio, "Audio: English - Main");
    poll_label(subs, "Subtitles: movie.srt");
    GPtrArray* items = items_of(subs);
    g_assert_cmpuint(items->len, ==, 4);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(items->pdata[0])), ==, "Off");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(items->pdata[1])), ==, "German");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(items->pdata[2])), ==, "movie.srt");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(items->pdata[3])), ==, "movie.fr.srt");
    g_assert_false(gtk_widget_has_css_class(items->pdata[0], "menu-item-current"));
    g_assert_true(gtk_widget_has_css_class(items->pdata[2], "menu-item-current"));
    GtkWidget* text = gtk_button_get_child(GTK_BUTTON(items->pdata[1]));
    g_assert_cmpfloat(gtk_label_get_xalign(GTK_LABEL(text)), ==, 0.0);
    /* Off chosen: set on the stream, the popover closed */
    gtk_menu_button_popup(GTK_MENU_BUTTON(subs));
    spin(50);
    g_signal_emit_by_name(items->pdata[0], "clicked");
    spin(50);
    g_assert_cmpint(media_player_get_track(stream, MEDIA_TRACK_SUBTITLE), ==, -1);
    poll_label(subs, "Subtitles: Off");
    g_assert_false(gtk_widget_get_visible(GTK_WIDGET(gtk_menu_button_get_popover(GTK_MENU_BUTTON(subs)))));
    g_ptr_array_unref(items);
    items = items_of(subs);
    g_assert_true(gtk_widget_has_css_class(items->pdata[0], "menu-item-current"));
    g_ptr_array_unref(items);
    /* The audio items: no Off, the current one marked */
    items = items_of(audio);
    g_assert_cmpuint(items->len, ==, 2);
    g_assert_true(gtk_widget_has_css_class(items->pdata[0], "menu-item-current"));
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(items->pdata[1])), ==, "French - Commentary");
    g_signal_emit_by_name(items->pdata[1], "clicked");
    g_assert_cmpint(media_player_get_track(stream, MEDIA_TRACK_AUDIO), ==, 1);
    poll_label(audio, "Audio: French - Commentary");
    g_ptr_array_unref(items);
    /* A change made elsewhere followed */
    gtk_media_stream_play(stream);
    media_player_set_track(stream, MEDIA_TRACK_AUDIO, 0);
    poll_label(audio, "Audio: English - Main");
    gtk_media_stream_pause(stream);
    /* One audio track, no subtitles: nothing to choose */
    gtk_media_file_set_filename(GTK_MEDIA_FILE(stream), tone);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!gtk_media_stream_is_prepared(stream) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    spin(100);
    g_assert_false(gtk_widget_get_visible(audio));
    g_assert_false(gtk_widget_get_visible(subs));
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
    g_object_unref(stream);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    if (system(cmd) != 0) g_printerr("%s not removed\n", dir);
    g_free(cmd);
    g_free(movie);
    g_free(tone);
    g_free(dir);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/track_menu/buttons", test_buttons);
    g_test_add_func("/track_menu/movie", test_movie);
    return g_test_run();
}

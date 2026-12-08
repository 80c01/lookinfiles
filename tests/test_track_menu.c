/* Unit tests of track_menu (rust/lookin/src/media/track_menu.rs) on a model
 * of the stream (the media_player functions wrapped: TEST_WRAP_test_track_menu
 * in the Makefile): the buttons shown only when there is a choice, their
 * labels ("Audio: English", "Subtitles: Off", "-"), the tooltips with and
 * without the keys, the popovers' items (Off first for subtitles, the
 * current one marked), an item clicked setting the track and closing the
 * popover, a change of tracks followed. Needs a display: skipped without
 * one. */
#include "media/track_menu.h"
#include "media/media_player.h"
#include "display_test.h"

static gchar** labels[2];
static gint current[2];
static gint set_kind = -9;
static gint set_index = -9;
static GCallback changed;
static gpointer changed_object;

gchar** __wrap_media_player_track_labels(GtkMediaStream* stream, MediaTrackKind kind);
gint __wrap_media_player_get_track(GtkMediaStream* stream, MediaTrackKind kind);
void __wrap_media_player_set_track(GtkMediaStream* stream, MediaTrackKind kind, gint index);
void __wrap_media_player_connect_tracks_changed(GtkMediaStream* stream, GCallback callback, gpointer object);

gchar** __wrap_media_player_track_labels(GtkMediaStream* stream, MediaTrackKind kind) {
    (void)stream;
    return g_strdupv(labels[kind]);
}

gint __wrap_media_player_get_track(GtkMediaStream* stream, MediaTrackKind kind) {
    (void)stream;
    return current[kind];
}

void __wrap_media_player_set_track(GtkMediaStream* stream, MediaTrackKind kind, gint index) {
    (void)stream;
    set_kind = kind;
    set_index = index;
}

void __wrap_media_player_connect_tracks_changed(GtkMediaStream* stream, GCallback callback, gpointer object) {
    (void)stream;
    changed = callback;
    changed_object = object;
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void set_labels(MediaTrackKind kind, const gchar* const* v, gint cur) {
    g_strfreev(labels[kind]);
    labels[kind] = g_strdupv((gchar**)v);
    current[kind] = cur;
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
    static const gchar* const ONE[] = {"English", NULL};
    static const gchar* const TWO[] = {"English", "French - Commentary", NULL};
    set_labels(MEDIA_TRACK_AUDIO, ONE, 0);
    set_labels(MEDIA_TRACK_SUBTITLE, NULL, -1);
    GtkMediaStream* stream = GTK_MEDIA_STREAM(gtk_media_file_new());
    GtkWidget* menu = track_menu_new(stream, TRUE);
    GtkWidget* win = display_test_window(menu);
    g_assert_true(gtk_widget_has_css_class(menu, "track-menu"));
    GtkWidget* audio = gtk_widget_get_first_child(menu);
    GtkWidget* subs = gtk_widget_get_last_child(menu);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(audio), ==, "Audio Track (a)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(subs), ==, "Subtitles (s)");
    /* One audio track, no subtitles: nothing to choose */
    g_assert_false(gtk_widget_get_visible(audio));
    g_assert_false(gtk_widget_get_visible(subs));
    /* Two audio tracks, one subtitle file, subtitles off */
    static const gchar* const SRT[] = {"Movie.fr.srt", NULL};
    set_labels(MEDIA_TRACK_AUDIO, TWO, 1);
    set_labels(MEDIA_TRACK_SUBTITLE, SRT, -1);
    ((void (*)(GtkMediaStream*, gpointer))changed)(stream, changed_object);
    g_assert_true(gtk_widget_get_visible(audio));
    g_assert_true(gtk_widget_get_visible(subs));
    g_assert_cmpstr(gtk_menu_button_get_label(GTK_MENU_BUTTON(audio)), ==, "Audio: French - Commentary");
    g_assert_cmpstr(gtk_menu_button_get_label(GTK_MENU_BUTTON(subs)), ==, "Subtitles: Off");
    GPtrArray* items = items_of(subs);
    g_assert_cmpuint(items->len, ==, 2);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(items->pdata[0])), ==, "Off");
    g_assert_true(gtk_widget_has_css_class(items->pdata[0], "menu-item-current"));
    g_assert_false(gtk_widget_has_css_class(items->pdata[1], "menu-item-current"));
    GtkWidget* text = gtk_button_get_child(GTK_BUTTON(items->pdata[1]));
    g_assert_cmpfloat(gtk_label_get_xalign(GTK_LABEL(text)), ==, 0.0);
    /* The subtitle file chosen */
    gtk_menu_button_popup(GTK_MENU_BUTTON(subs));
    spin(50);
    g_signal_emit_by_name(items->pdata[1], "clicked");
    spin(50);
    g_assert_cmpint(set_kind, ==, MEDIA_TRACK_SUBTITLE);
    g_assert_cmpint(set_index, ==, 0);
    g_assert_false(gtk_widget_get_visible(GTK_WIDGET(gtk_menu_button_get_popover(GTK_MENU_BUTTON(subs)))));
    g_ptr_array_unref(items);
    /* The audio items: no Off, the current one marked */
    items = items_of(audio);
    g_assert_cmpuint(items->len, ==, 2);
    g_assert_true(gtk_widget_has_css_class(items->pdata[1], "menu-item-current"));
    g_signal_emit_by_name(items->pdata[0], "clicked");
    g_assert_cmpint(set_kind, ==, MEDIA_TRACK_AUDIO);
    g_assert_cmpint(set_index, ==, 0);
    g_ptr_array_unref(items);
    /* The first audio track */
    set_labels(MEDIA_TRACK_AUDIO, TWO, 0);
    ((void (*)(GtkMediaStream*, gpointer))changed)(stream, changed_object);
    g_assert_cmpstr(gtk_menu_button_get_label(GTK_MENU_BUTTON(audio)), ==, "Audio: English");
    /* A current audio track out of range: "-" */
    set_labels(MEDIA_TRACK_AUDIO, TWO, 5);
    ((void (*)(GtkMediaStream*, gpointer))changed)(stream, changed_object);
    g_assert_cmpstr(gtk_menu_button_get_label(GTK_MENU_BUTTON(audio)), ==, "Audio: -");
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
    /* Without the keys */
    GtkWidget* plain = g_object_ref_sink(track_menu_new(stream, FALSE));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(gtk_widget_get_first_child(plain)), ==, "Audio Track");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(gtk_widget_get_last_child(plain)), ==, "Subtitles");
    g_object_unref(plain);
    g_object_unref(stream);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/track_menu/buttons", test_buttons);
    return g_test_run();
}

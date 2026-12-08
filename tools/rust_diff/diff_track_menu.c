/* Differential test of track_menu (tools/rust_difftest.sh
 * src/media/track_menu.c), on the frame of gtk_side.h.
 *
 * The stream is the harness's: the media_player functions are wrapped
 * (EXTRA_LDFLAGS below) by a model with lists of audio and subtitle
 * tracks, the current ones and the callbacks connected. Each round: one
 * or two menus (key hints or not) on a stream, in a window. Random steps:
 * the tracks changed (0 to 5 of each kind, NULL: no choice), the current
 * ones changed (out of range too), the callbacks run; an item of a popover
 * clicked (the stream's track set, the popover closed); a popover opened;
 * a menu destroyed. Compared after each step: the menus' widget trees
 * (buttons, labels, visibility, tooltips) and their popovers' items
 * (labels, classes), the tracks set; every message logged.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=media_player_track_labels
 *   -Wl,--wrap=media_player_get_track -Wl,--wrap=media_player_set_track
 *   -Wl,--wrap=media_player_connect_tracks_changed"
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "media/track_menu.h"
#include "media/media_player.h"
#include "gtk_side.h"

GtkWidget* c_track_menu_new(GtkMediaStream* stream, gboolean key_hints);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* The model of the stream */
static gchar** model_labels[2]; /* NULL: no choice of tracks */
static gint model_current[2];
static GString* model_log;
typedef struct {
    GCallback callback;
    GWeakRef object;
} Watch;
static GPtrArray* watches;

gchar** __wrap_media_player_track_labels(GtkMediaStream* stream, MediaTrackKind kind) {
    (void)stream;
    return g_strdupv(model_labels[kind]);
}

gint __wrap_media_player_get_track(GtkMediaStream* stream, MediaTrackKind kind) {
    (void)stream;
    return model_current[kind];
}

void __wrap_media_player_set_track(GtkMediaStream* stream, MediaTrackKind kind, gint index) {
    (void)stream;
    g_string_append_printf(model_log, " set %d %d", kind, index);
}

void __wrap_media_player_connect_tracks_changed(GtkMediaStream* stream, GCallback callback, gpointer object) {
    (void)stream;
    Watch* watch = g_new0(Watch, 1);
    watch->callback = callback;
    g_weak_ref_init(&watch->object, object);
    g_ptr_array_add(watches, watch);
}

static void watch_free(gpointer data) {
    Watch* watch = data;
    g_weak_ref_clear(&watch->object);
    g_free(watch);
}

static void tracks_changed(GtkMediaStream* stream) {
    for (guint i = 0; i < watches->len; i++) {
        Watch* watch = watches->pdata[i];
        GObject* object = g_weak_ref_get(&watch->object);
        if (object == NULL) continue;
        ((void (*)(GtkMediaStream*, gpointer))watch->callback)(stream, object);
        g_object_unref(object);
    }
}

static const gchar* const LABELS[] = {"English", "French - Commentary", "Movie.fr.srt", "Deutsch", "日本語", "x"};

static gchar** random_labels(void) {
    if (gtk_side_pick(6) == 0) return NULL;
    gint n = gtk_side_pick(6);
    gchar** v = g_new0(gchar*, n + 1);
    for (gint i = 0; i < n; i++) v[i] = g_strdup(GTK_SIDE_SOME(LABELS));
    return v;
}

typedef struct {
    GtkWidget* win;
    GtkWidget* box;
    GtkWidget* menus[2];
    GtkMediaStream* stream;
} World;

static void dump_items(GString* s, GtkWidget* w) {
    if (GTK_IS_BUTTON(w) && !GTK_IS_MENU_BUTTON(w)) {
        const gchar* label = gtk_button_get_label(GTK_BUTTON(w));
        g_string_append_printf(s, " item[%s%s]", label != NULL ? label : "(null)",
                               gtk_widget_has_css_class(w, "menu-item-current") ? " current" : "");
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) dump_items(s, c);
}

static gchar* state_of(World* w) {
    GString* s = g_string_new(NULL);
    for (gint m = 0; m < 2; m++) {
        if (w->menus[m] == NULL) continue;
        gchar* dump = widget_dump(w->menus[m]);
        g_string_append_printf(s, "menu %d\n%s", m, dump);
        g_free(dump);
        for (GtkWidget* b = gtk_widget_get_first_child(w->menus[m]); b != NULL; b = gtk_widget_get_next_sibling(b)) {
            GtkPopover* popover = gtk_menu_button_get_popover(GTK_MENU_BUTTON(b));
            g_string_append_printf(s, "popover visible %d:", gtk_widget_get_visible(GTK_WIDGET(popover)));
            dump_items(s, GTK_WIDGET(popover));
            g_string_append_c(s, '\n');
        }
    }
    g_string_append_printf(s, "player%s\n", model_log->str);
    g_string_truncate(model_log, 0);
    return g_string_free(s, FALSE);
}

static GtkWidget* random_item(World* w) {
    GPtrArray* items = g_ptr_array_new();
    for (gint m = 0; m < 2; m++) {
        if (w->menus[m] == NULL) continue;
        for (GtkWidget* b = gtk_widget_get_first_child(w->menus[m]); b != NULL; b = gtk_widget_get_next_sibling(b)) {
            GtkWidget* pop = GTK_WIDGET(gtk_menu_button_get_popover(GTK_MENU_BUTTON(b)));
            GtkWidget* scroll = gtk_popover_get_child(GTK_POPOVER(pop));
            if (scroll == NULL) continue;
            GtkWidget* box = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(scroll));
            if (GTK_IS_VIEWPORT(box)) box = gtk_viewport_get_child(GTK_VIEWPORT(box));
            for (GtkWidget* i = gtk_widget_get_first_child(box); i != NULL; i = gtk_widget_get_next_sibling(i)) {
                g_ptr_array_add(items, i);
            }
        }
    }
    GtkWidget* item = items->len > 0 ? items->pdata[gtk_side_pick((gint)items->len)] : NULL;
    g_ptr_array_unref(items);
    return item;
}

static void step(World* w, guint round, guint k) {
    gchar* what = NULL;
    switch (gtk_side_pick(6)) {
    case 0: /* new tracks */
        for (gint kind = 0; kind < 2; kind++) {
            g_strfreev(model_labels[kind]);
            model_labels[kind] = random_labels();
            model_current[kind] = gtk_side_pick(7) - 1;
        }
        tracks_changed(w->stream);
        what = g_strdup("tracks changed");
        break;
    case 1: /* the current ones */
        for (gint kind = 0; kind < 2; kind++) model_current[kind] = gtk_side_pick(7) - 1;
        tracks_changed(w->stream);
        what = g_strdup("current changed");
        break;
    case 2:
    case 3: { /* an item clicked */
        GtkWidget* item = random_item(w);
        if (item != NULL) g_signal_emit_by_name(item, "clicked");
        what = g_strdup_printf("item clicked %d", item != NULL);
        break;
    }
    case 4: { /* a popover opened */
        gint m = gtk_side_pick(2);
        if (w->menus[m] != NULL) {
            GtkWidget* b = gtk_side_pick(2) ? gtk_widget_get_first_child(w->menus[m])
                                            : gtk_widget_get_last_child(w->menus[m]);
            if (gtk_widget_get_visible(b)) gtk_menu_button_popup(GTK_MENU_BUTTON(b));
        }
        what = g_strdup_printf("popup %d", m);
        break;
    }
    default: { /* a menu destroyed */
        gint m = gtk_side_pick(2);
        if (w->menus[m] != NULL) {
            for (GtkWidget* b = gtk_widget_get_first_child(w->menus[m]); b != NULL;
                 b = gtk_widget_get_next_sibling(b)) {
                gtk_menu_button_popdown(GTK_MENU_BUTTON(b));
            }
            gtk_side_wait(w->win, 20);
            gtk_box_remove(GTK_BOX(w->box), w->menus[m]);
            w->menus[m] = NULL;
        }
        what = g_strdup_printf("destroyed %d", m);
        break;
    }
    }
    gtk_side_wait(w->win, 20);
    gchar* state = state_of(w);
    gchar* label = g_strdup_printf("round %u step %u %s", round, k, what);
    gtk_side_record(label, state);
    g_free(label);
    g_free(state);
    g_free(what);
}

static void run(guint rounds) {
    model_log = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        watches = g_ptr_array_new_with_free_func(watch_free);
        for (gint kind = 0; kind < 2; kind++) {
            g_strfreev(model_labels[kind]);
            model_labels[kind] = random_labels();
            model_current[kind] = gtk_side_pick(7) - 1;
        }
        w.stream = GTK_MEDIA_STREAM(gtk_media_file_new());
        w.win = gtk_window_new();
        w.box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_window_set_child(GTK_WINDOW(w.win), w.box);
        gint n = 1 + gtk_side_pick(2);
        for (gint m = 0; m < n; m++) {
            w.menus[m] = CALL(track_menu_new)(w.stream, gtk_side_pick(2));
            gtk_box_append(GTK_BOX(w.box), w.menus[m]);
        }
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 30);
        gchar* state = state_of(&w);
        gchar* label = g_strdup_printf("round %u built", round);
        gtk_side_record(label, state);
        g_free(label);
        g_free(state);
        guint steps = 3 + gtk_side_pick(12);
        for (guint k = 0; k < steps; k++) step(&w, round, k);
        for (gint m = 0; m < 2; m++) {
            if (w.menus[m] == NULL) continue;
            for (GtkWidget* b = gtk_widget_get_first_child(w.menus[m]); b != NULL; b = gtk_widget_get_next_sibling(b)) {
                gtk_menu_button_popdown(GTK_MENU_BUTTON(b));
            }
        }
        gtk_side_wait(w.win, 20);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
        g_object_unref(w.stream);
        g_ptr_array_unref(watches);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "track_menu", run);
}

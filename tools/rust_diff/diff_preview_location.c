/* Differential test of preview_location (tools/rust_difftest.sh
 * src/preview/preview_location.c), on the frame of gtk_side.h.
 *
 * Each round: an AppData with a text view and its buffer in a window (a
 * second buffer to switch to), APP_EVENT_PREVIEW_LOCATION counted. 3 to
 * 16 random steps: the text replaced, a document with 0 to 6 path points
 * at random offsets shown (NULL doc, NULL path, a path other than the
 * file shown too), the cursor moved (by the buffer, an offset), the view's
 * buffer switched (to the other or a new one: the old one tracked no
 * more, a dropped one finalized with its weak pointer), the file shown
 * (preview_state_set_file(), NULL too), current, copy, key (y with
 * modifiers, other keys), free (the location made again by the next
 * call). Compared after each step: the result of the call, current, the
 * events counted, the notice and the clipboard's text.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/preview_location.h"
#include "preview/preview_state.h"
#include "core/app_events.h"
#include "gtk_side.h"

void c_preview_location_shown(AppData* app, const PreviewDoc* doc, const gchar* path);
const gchar* c_preview_location_current(AppData* app);
gboolean c_preview_location_copy(AppData* app);
gboolean c_preview_location_key(AppData* app, guint keyval, GdkModifierType state);
void c_preview_location_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gint events;

static void on_location(AppData* app) {
    (void)app;
    events++;
}

static const gchar* const files[] = { "/tmp/a.json", "/tmp/b.yaml", NULL };
static const gchar* const points[] = { "$", "$.a", "$.servers[2].host", "$.ü", "$.a", "" };

static gchar* clipboard_text(GtkWidget* w) {
    GdkContentProvider* p = gdk_clipboard_get_content(gtk_widget_get_clipboard(w));
    if (p == NULL) return g_strdup("(none)");
    GValue v = G_VALUE_INIT;
    g_value_init(&v, G_TYPE_STRING);
    gchar* out = gdk_content_provider_get_value(p, &v, NULL) ? g_strdup(g_value_get_string(&v)) : g_strdup("(?)");
    g_value_unset(&v);
    return out;
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_PREVIEW_LOCATION, on_location);
        events = 0;
        GtkWidget* win = gtk_window_new();
        app->text_view = gtk_text_view_new();
        gtk_window_set_child(GTK_WINDOW(win), app->text_view);
        app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
        /* The view's first buffer kept alive (half the rounds): switched
         * away from, it is not finalized, so the location must move off it */
        GtkTextBuffer* first = gtk_side_pick(2) ? g_object_ref(app->buffer) : NULL;
        GtkTextBuffer* other = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_text(app->buffer, "line one\nline two\n{ \"a\": 1 }\n", -1);
        gtk_text_buffer_set_text(other, "other buffer text, longer than the first one\n", -1);
        gtk_window_present(GTK_WINDOW(win));
        preview_state_set_file(app, files[0], "a.json");
        gtk_side_wait(win, 20);
        gint steps = 3 + gtk_side_pick(14);
        GString* s = g_string_new(NULL);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            gint what = gtk_side_pick(14);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                PreviewDoc* doc = gtk_side_pick(6) == 0 ? NULL : preview_doc_new();
                gint n = gtk_side_pick(7);
                gint start = 0;
                for (gint k = 0; doc != NULL && k < n; k++) {
                    start += gtk_side_pick(12);
                    const gchar* p = GTK_SIDE_SOME(points);
                    preview_doc_add_path(doc, start, p);
                    g_string_append_printf(s, "%d=%s ", start, p);
                }
                const gchar* path = gtk_side_pick(4) > 0 ? files[0] : GTK_SIDE_SOME(files);
                g_string_append_printf(s, "shown %s doc %d", path != NULL ? path : "(null)", doc != NULL);
                CALL(preview_location_shown)(app, doc, path);
                preview_doc_free(doc);
                break;
            }
            case 3:
            case 4: {
                gint offset = gtk_side_pick(gtk_text_buffer_get_char_count(app->buffer) + 1);
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(app->buffer, &it, offset);
                gtk_text_buffer_place_cursor(app->buffer, &it);
                g_string_append_printf(s, "cursor %d", offset);
                break;
            }
            case 5: {
                const gchar* f = gtk_side_pick(2) ? files[0] : GTK_SIDE_SOME(files);
                preview_state_set_file(app, f, "name");
                g_string_append_printf(s, "file %s", f != NULL ? f : "(null)");
                break;
            }
            case 6:
                g_string_append_printf(s, "copy %d", CALL(preview_location_copy)(app));
                break;
            case 7: {
                static const guint keys[] = { GDK_KEY_y, GDK_KEY_y, GDK_KEY_y, GDK_KEY_Y, GDK_KEY_x };
                static const GdkModifierType mods[] = { 0, 0, GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_SHIFT_MASK, GDK_SHIFT_MASK, GDK_SUPER_MASK };
                guint key = keys[gtk_side_pick(G_N_ELEMENTS(keys))];
                GdkModifierType mod = mods[gtk_side_pick(G_N_ELEMENTS(mods))];
                g_string_append_printf(s, "key %x %x %d", key, mod, CALL(preview_location_key)(app, key, mod));
                break;
            }
            case 8:
                g_string_append(s, "free");
                CALL(preview_location_free)(app);
                break;
            case 9:
            case 11: {
                /* The view's buffer switched: the other one, or a new one (the
                 * old one dropped when the view held the last reference) */
                if (gtk_side_pick(2)) {
                    GtkTextBuffer* b = gtk_text_buffer_new(NULL);
                    gtk_text_buffer_set_text(b, "a new buffer\n", -1);
                    gtk_text_view_set_buffer(GTK_TEXT_VIEW(app->text_view), b);
                    g_object_unref(b);
                    g_string_append(s, "buffer new");
                } else {
                    gtk_text_view_set_buffer(GTK_TEXT_VIEW(app->text_view), other);
                    g_string_append(s, "buffer other");
                }
                app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
                break;
            }
            case 10:
                gtk_text_buffer_set_text(app->buffer, gtk_side_pick(2) ? "short\n" : "a much longer text\nover lines\nand more\n", -1);
                g_string_append(s, "text");
                break;
            case 12: {
                /* The view's buffer switched, a preview shown in it, its
                 * cursor moved: the location follows the new buffer */
                PreviewDoc* before = preview_doc_new();
                preview_doc_add_path(before, 0, "$.before");
                CALL(preview_location_shown)(app, before, preview_state_path(app)); /* the buffer followed */
                preview_doc_free(before);
                GtkTextBuffer* b = gtk_side_pick(2) ? other : gtk_text_buffer_new(NULL);
                if (b != other) gtk_text_buffer_set_text(b, "a buffer of its own, long enough\n", -1);
                gtk_text_view_set_buffer(GTK_TEXT_VIEW(app->text_view), b);
                if (b != other) g_object_unref(b);
                app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
                PreviewDoc* doc = preview_doc_new();
                preview_doc_add_path(doc, 0, "$");
                preview_doc_add_path(doc, 5, "$.a");
                preview_doc_add_path(doc, 10, "$.b");
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(app->buffer, &it, gtk_side_pick(4));
                gtk_text_buffer_place_cursor(app->buffer, &it);
                CALL(preview_location_shown)(app, doc, preview_state_path(app));
                preview_doc_free(doc);
                gint offset = gtk_side_pick(14);
                gtk_text_buffer_get_iter_at_offset(app->buffer, &it, offset);
                gtk_text_buffer_place_cursor(app->buffer, &it);
                g_string_append_printf(s, "switch, shown, cursor %d", offset);
                break;
            }
            default:
                g_string_append(s, "nothing");
                break;
            }
            gtk_side_wait(NULL, 0);
            const gchar* cur = CALL(preview_location_current)(app);
            gboolean undo = FALSE;
            const gchar* notice = app_notice_get(app, &undo, NULL);
            gchar* clip = clipboard_text(app->text_view);
            g_string_append_printf(s, "\ncurrent %s events %d notice %s clip %s\n", cur != NULL ? cur : "(null)", events,
                                   notice != NULL ? notice : "(null)", clip);
            g_free(clip);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        CALL(preview_location_free)(app);
        gtk_window_destroy(GTK_WINDOW(win));
        g_object_unref(other);
        if (first != NULL) g_object_unref(first);
        gtk_side_wait(NULL, 10);
        preview_state_free(app);
        app_events_free(app);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "preview_location", run);
}

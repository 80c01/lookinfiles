/* Differential test of preview_tagbar (tools/rust_difftest.sh
 * src/preview/preview_tagbar.c), on the frame of gtk_side.h.
 *
 * Each round: an AppData (the preference on or off, the shared width 0,
 * 160 or 220, a preview cancellable), a text view in a scrolled window put
 * beside the tagbar by preview_tagbar_wrap() in a window; at times an
 * AppData without a tagbar (every call does nothing but wanted, which
 * reads the preference). Its buffer holds tags named as heading tags
 * (md_h1..3, html_h2, pd_outline_h4, org_h1) and others (bold, md_hx).
 * Random steps: the text replaced (headings tagged over one or several
 * lines, at the start, empty ranges), a wait shorter or longer than the
 * refresh delay, set_outline (headings and symbols, an empty name, a NULL
 * owner or entries, a cancelled owner, the preview's cancellable replaced
 * and cancelled), keys (o, O, Ctrl+K then Ctrl+O, Shift alone in the
 * chord, other keys, a nav prefix set), toggle, set_shown, set_wanted,
 * place, a row of the list activated (go_to: the cursor, the scroll, the
 * focus), the view scrolled (the list follows after a pause), Escape in
 * the list, the list or the view focused. Compared after each step: the
 * paned's widget tree (the list rows), available / shown / wanted / list,
 * the list's rows and selection, the cursor, the scroll position, the
 * focus, the preference, settings.ini, APP_EVENT_LAYOUT_CHANGED counted;
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/preview_tagbar.h"
#include "code/code_outline_tree.h"
#include "core/app_events.h"
#include "core/settings_store.h"
#include "gtk_side.h"

GtkWidget* c_preview_tagbar_wrap(AppData* app, GtkWidget* content, GtkWidget* text_view);
gboolean c_preview_tagbar_key(AppData* app, guint keyval, GdkModifierType state);
void c_preview_tagbar_set_outline(AppData* app, GCancellable* owner, GPtrArray* entries);
void c_preview_tagbar_toggle(AppData* app);
gboolean c_preview_tagbar_available(AppData* app);
gboolean c_preview_tagbar_shown(AppData* app);
void c_preview_tagbar_set_shown(AppData* app, gboolean shown);
void c_preview_tagbar_set_wanted(AppData* app, gboolean shown);
gboolean c_preview_tagbar_wanted(AppData* app);
void c_preview_tagbar_place(AppData* app);
GtkWidget* c_preview_tagbar_list(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gint layouts;

static void on_layout(AppData* app) {
    (void)app;
    layouts++;
}

static const gchar* const TAGS[] = { "md_h1", "md_h2", "md_h3", "html_h2", "pd_outline_h4", "org_h1", "bold", "md_hx" };
static const gchar* const WORDS[] = { "Intro", "Part two", "ünïcödé", "x", "A rather long heading line", "", "  spaced  " };

typedef struct {
    GtkWidget* win;
    GtkWidget* view;
    GtkWidget* sw;
    GtkWidget* paned;
    AppData* app;
    gboolean has;
} World;

static void fill(World* w) {
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    gtk_text_buffer_set_text(b, "", 0);
    gint lines = gtk_side_pick(4) == 0 ? 0 : 5 + gtk_side_pick(80);
    for (gint i = 0; i < lines; i++) {
        GtkTextIter end;
        gtk_text_buffer_get_end_iter(b, &end);
        gint what = gtk_side_pick(6);
        if (what == 0) {
            const gchar* tag = GTK_SIDE_SOME(TAGS);
            gchar* text = g_strdup_printf("%s%s\n", GTK_SIDE_SOME(WORDS), gtk_side_pick(4) == 0 ? "\nsecond line" : "");
            gtk_text_buffer_insert_with_tags_by_name(b, &end, text, -1, tag, NULL);
            g_free(text);
        } else if (what == 1) {
            gtk_text_buffer_insert_with_tags_by_name(b, &end, "", 0, GTK_SIDE_SOME(TAGS), NULL);
            gtk_text_buffer_insert(b, &end, "after empty\n", -1);
        } else {
            gtk_text_buffer_insert(b, &end, "body text of the preview, long enough\n", -1);
        }
    }
}

static GPtrArray* random_outline(void) {
    GPtrArray* e = code_outline_entries_new();
    gint n = gtk_side_pick(6);
    for (gint i = 0; i < n; i++) {
        gint level = gtk_side_pick(4);
        gint line = gtk_side_pick(90);
        CodeOutlineEntry* x;
        if (level > 0) {
            x = code_outline_heading_new(GTK_SIDE_SOME(WORDS), level, line);
            if (x == NULL) continue;
            x->column = gtk_side_pick(5);
        } else {
            x = code_outline_entry_new(GTK_SIDE_SOME(WORDS), gtk_side_pick(2) ? "(int a)" : NULL,
                                       gtk_side_pick(2) ? "Box" : NULL, gtk_side_pick(10), line, gtk_side_pick(5));
            x->declaration = gtk_side_pick(2);
        }
        g_ptr_array_add(e, x);
    }
    return e;
}

static gchar* settings_file(void) {
    gchar* path = settings_store_path();
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) text = g_strdup("(none)");
    g_free(path);
    return text;
}

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    gchar* dump = widget_dump(w->paned);
    g_string_append(s, dump);
    g_free(dump);
    GtkWidget* list = CALL(preview_tagbar_list)(w->app);
    g_string_append_printf(s, "available %d shown %d wanted %d list %d", CALL(preview_tagbar_available)(w->app),
                           CALL(preview_tagbar_shown)(w->app), CALL(preview_tagbar_wanted)(w->app), list != NULL);
    if (list != NULL) {
        GtkSelectionModel* model = gtk_list_view_get_model(GTK_LIST_VIEW(list));
        g_string_append_printf(s, " rows %u", g_list_model_get_n_items(G_LIST_MODEL(model)));
        if (GTK_IS_SINGLE_SELECTION(model))
            g_string_append_printf(s, " selected %u", gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(model)));
    }
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_insert(b));
    GtkAdjustment* vadj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w->sw));
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(w->win));
    g_string_append_printf(s, " cursor %d scroll %.0f focus %s%s pref %d layouts %d\n", gtk_text_iter_get_offset(&it),
                           gtk_adjustment_get_value(vadj), focus != NULL ? G_OBJECT_TYPE_NAME(focus) : "-",
                           focus == w->view ? " (view)" : "", w->app->settings.preview_tagbar, layouts);
    gchar* file = settings_file();
    g_string_append_printf(s, "settings: %s\n", file);
    g_free(file);
    return g_string_free(s, FALSE);
}

static void list_key(GtkWidget* list, guint keyval) {
    GtkEventController* found = NULL;
    for (GtkWidget* x = list; x != NULL && found == NULL; x = gtk_widget_get_parent(x)) {
        GListModel* ctl = gtk_widget_observe_controllers(x);
        for (guint i = 0; i < g_list_model_get_n_items(ctl) && found == NULL; i++) {
            GtkEventController* c = g_list_model_get_item(ctl, i);
            if (GTK_IS_EVENT_CONTROLLER_KEY(c)) found = c;
            g_object_unref(c);
        }
        g_object_unref(ctl);
    }
    gboolean handled = FALSE;
    if (found != NULL) g_signal_emit_by_name(found, "key-pressed", keyval, 0, 0, &handled);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        gchar* path = settings_store_path();
        g_unlink(path);
        g_free(path);
        World w = { 0 };
        layouts = 0;
        w.app = g_new0(AppData, 1);
        app_events_subscribe(w.app, APP_EVENT_LAYOUT_CHANGED, on_layout);
        w.app->settings.preview_tagbar = gtk_side_pick(2);
        static const gint widths[] = { 0, 160, 220 };
        w.app->editor_tagbar_width = widths[gtk_side_pick(3)];
        w.app->preview_cancellable = g_cancellable_new();
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 800, 400);
        w.view = gtk_text_view_new();
        w.sw = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.sw), w.view);
        w.has = gtk_side_pick(6) > 0;
        if (w.has) {
            w.paned = CALL(preview_tagbar_wrap)(w.app, w.sw, w.view);
        } else {
            w.paned = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
            gtk_box_append(GTK_BOX(w.paned), w.sw);
        }
        gtk_window_set_child(GTK_WINDOW(w.win), w.paned);
        GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
        for (guint t = 0; t < G_N_ELEMENTS(TAGS); t++) gtk_text_buffer_create_tag(buffer, TAGS[t], NULL);
        /* Kept past the window: the C's tagbar_free() reads them (freed
         * otherwise, the Rust follows them with weak pointers) */
        g_object_ref(buffer);
        GtkAdjustment* vadj = g_object_ref(gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w.view)));
        fill(&w);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_widget_grab_focus(w.view);
        gtk_side_set_state(state, &w);
        gtk_side_wait(w.win, 200);
        gchar* st = state(&w);
        gchar* label = g_strdup_printf("round %u build (%d)", round, w.has);
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        gint steps = 4 + gtk_side_pick(14);
        GString* s = g_string_new(NULL);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            gint what = gtk_side_pick(16);
            g_string_append_printf(s, "step %d: ", what);
            gint wait = 40;
            switch (what) {
            case 0:
                fill(&w);
                wait = gtk_side_pick(2) ? 40 : 250;
                g_string_append_printf(s, "text, wait %d", wait);
                break;
            case 1:
                wait = 250;
                g_string_append(s, "wait");
                break;
            case 2:
            case 3: {
                GPtrArray* e = gtk_side_pick(6) == 0 ? NULL : random_outline();
                gint o = gtk_side_pick(5);
                GCancellable* owner = o == 0 ? NULL : w.app->preview_cancellable;
                if (o == 1) {
                    owner = g_cancellable_new();
                    g_cancellable_cancel(owner);
                }
                CALL(preview_tagbar_set_outline)(w.app, owner, e);
                if (o == 1) g_object_unref(owner);
                g_string_append_printf(s, "outline %u owner %d", e != NULL ? e->len : 0, o);
                if (e != NULL) g_ptr_array_unref(e);
                wait = gtk_side_pick(3) ? 250 : 40;
                break;
            }
            case 4: {
                /* A new preview: its cancellable replaces the old, cancelled */
                g_cancellable_cancel(w.app->preview_cancellable);
                g_object_unref(w.app->preview_cancellable);
                w.app->preview_cancellable = g_cancellable_new();
                g_string_append(s, "new preview");
                break;
            }
            case 5:
            case 6: {
                static const guint keys[] = { GDK_KEY_o, GDK_KEY_O, GDK_KEY_k, GDK_KEY_K, GDK_KEY_Shift_L, GDK_KEY_Control_L, GDK_KEY_x, GDK_KEY_o };
                static const GdkModifierType mods[] = { 0, 0, GDK_CONTROL_MASK, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK, GDK_CONTROL_MASK | GDK_SHIFT_MASK, GDK_SUPER_MASK };
                guint key = keys[gtk_side_pick(G_N_ELEMENTS(keys))];
                GdkModifierType mod = mods[gtk_side_pick(G_N_ELEMENTS(mods))];
                w.app->nav_prefix = gtk_side_pick(6) == 0 ? 1 : 0;
                g_string_append_printf(s, "key %x %x prefix %d: %d", key, mod, w.app->nav_prefix,
                                       CALL(preview_tagbar_key)(w.app, key, mod));
                wait = 130;
                break;
            }
            case 7:
                g_string_append(s, "toggle");
                CALL(preview_tagbar_toggle)(w.app);
                wait = 130;
                break;
            case 8: {
                gboolean on = gtk_side_pick(2);
                g_string_append_printf(s, "set_shown %d", on);
                CALL(preview_tagbar_set_shown)(w.app, on);
                wait = 130;
                break;
            }
            case 9: {
                gboolean on = gtk_side_pick(2);
                g_string_append_printf(s, "set_wanted %d", on);
                CALL(preview_tagbar_set_wanted)(w.app, on);
                wait = 130;
                break;
            }
            case 10:
                g_string_append(s, "place");
                w.app->editor_tagbar_width = widths[gtk_side_pick(3)];
                CALL(preview_tagbar_place)(w.app);
                break;
            case 11: {
                GtkWidget* list = CALL(preview_tagbar_list)(w.app);
                if (list != NULL) {
                    GListModel* m = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
                    guint n = g_list_model_get_n_items(m);
                    if (n > 0) {
                        guint pos = (guint)gtk_side_pick((gint)n);
                        g_signal_emit_by_name(list, "activate", pos);
                        g_string_append_printf(s, "activate %u", pos);
                    }
                }
                wait = 200;
                break;
            }
            case 12: {
                GtkAdjustment* vadj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w.sw));
                gdouble v = gtk_side_pick(4) * 200.0;
                gtk_adjustment_set_value(vadj, v);
                g_string_append_printf(s, "scroll %.0f", v);
                wait = gtk_side_pick(2) ? 40 : 250;
                break;
            }
            case 13: {
                GtkWidget* list = CALL(preview_tagbar_list)(w.app);
                if (list != NULL) {
                    gtk_widget_grab_focus(list);
                    if (gtk_side_pick(2)) list_key(list, GDK_KEY_Escape);
                    g_string_append(s, "list focus/escape");
                }
                wait = 130;
                break;
            }
            case 14:
                gtk_widget_grab_focus(w.view);
                g_string_append(s, "view focus");
                break;
            default:
                g_string_append(s, "nothing");
                break;
            }
            /* A wait shorter than the delays (120 ms, 80 ms) is a fixed
             * one, and the timers then run before the next step: never one
             * firing on one side only */
            if (wait < 120) gtk_side_wait(w.win, wait);
            else gtk_side_settle_for(w.win, wait);
            g_string_append_c(s, '\n');
            st = state(&w);
            g_string_append(s, st);
            g_free(st);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            if (wait < 120) gtk_side_wait(w.win, 250);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
        g_object_unref(buffer);
        g_object_unref(vadj);
        g_object_unref(w.app->preview_cancellable);
        /* w.app kept: freed GTK objects may still be finalized later */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "preview_tagbar", run);
}

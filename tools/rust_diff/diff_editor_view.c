/* Differential test of editor_view (tools/rust_difftest.sh
 * src/editor/editor_view.c), on the frame of gtk_side.h.
 *
 * Each round: one buffer (random lines, some long, wide characters) and
 * one to three views of it built by editor_view_build() (a split file:
 * the views share the buffer), side by side in a window, with random
 * preferences (line numbers, wrapping, colour column), names (C, Org,
 * text) and modes. editor_modes_handle_key / _init_tab / _update_status
 * and editor_fold_attach / _release are wrapped (still C), logged, the
 * key handler claiming the key at times. Random steps on a view: focused
 * (the cursor given to it), editor_view_activate() (NULL at times), the
 * cursor or a selection placed (start, middle, end of a long line, the
 * last line), text typed or deleted, a key pressed through the view's key
 * controller (with a button held or not), the pointer-down mark set or
 * cleared, editor_view_watch_scroll() (following the cursor or not),
 * editor_view_queue_revalidate() twice, the view scrolled away,
 * editor_view_release() then the tab dropped (the twin taking the cursor
 * back), editor_view_active() / _twin() of every tab and NULL, a wait.
 * Compared after each step: each tab's widget tree (container, status
 * line), the passive flags, its own cursor marks, the buffer's cursor and
 * selection, both adjustments of each view, the active view and the twin
 * of each tab, the last focused tab, the calls logged; every message
 * logged.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=editor_modes_handle_key
 *   -Wl,--wrap=editor_modes_init_tab -Wl,--wrap=editor_modes_update_status
 *   -Wl,--wrap=editor_fold_attach -Wl,--wrap=editor_fold_release"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_view.h"
#include "editor/editor_fold.h"
#include "editor/editor_modes.h"
#include "gtk_side.h"
#include "widget_dump.h"
#ifdef HAVE_GSV
#include <gtksourceview/gtksource.h>
#endif

void c_editor_view_build(AppData* app, EditorTab* tab, GtkTextBuffer* buffer);
void c_editor_view_watch_scroll(EditorTab* tab, gboolean follow_cursor);
void c_editor_view_release(EditorTab* tab);
void c_editor_view_activate(EditorTab* tab);
void c_editor_view_queue_revalidate(GtkWidget* view);
EditorTab* c_editor_view_active(EditorTab* tab);
EditorTab* c_editor_view_twin(AppData* app, EditorTab* tab);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define MAX_TABS 3

static GString* calls;
static gboolean claim_keys;

typedef struct {
    EditorTab* tab;
    gint id;
} Slot;

static Slot slots[MAX_TABS];
static gint n_slots;

static gint id_of(EditorTab* t) {
    for (gint i = 0; i < n_slots; i++) {
        if (slots[i].tab == t) return slots[i].id;
    }
    return t == NULL ? -1 : -2;
}

gboolean __wrap_editor_modes_handle_key(AppData* app, EditorTab* tab, guint keyval, guint keycode,
                                        GdkModifierType state);
gboolean __wrap_editor_modes_handle_key(AppData* app, EditorTab* tab, guint keyval, guint keycode,
                                        GdkModifierType state) {
    (void)app;
    (void)keycode;
    g_string_append_printf(calls, "[key %d %s %u]", id_of(tab), gdk_keyval_name(keyval), (guint)state);
    return claim_keys;
}

void __wrap_editor_modes_init_tab(AppData* app, EditorTab* tab);
void __wrap_editor_modes_init_tab(AppData* app, EditorTab* tab) {
    (void)app;
    g_string_append_printf(calls, "[init %s container %d]", tab->name, tab->container != NULL);
}

void __wrap_editor_modes_update_status(EditorTab* tab);
void __wrap_editor_modes_update_status(EditorTab* tab) {
    g_string_append_printf(calls, "[status %d]", id_of(tab));
}

void __wrap_editor_fold_attach(AppData* app, EditorTab* tab);
void __wrap_editor_fold_attach(AppData* app, EditorTab* tab) {
    (void)app;
    g_string_append_printf(calls, "[fold attach %s]", tab->name);
}

void __wrap_editor_fold_release(EditorTab* tab);
void __wrap_editor_fold_release(EditorTab* tab) {
    g_string_append_printf(calls, "[fold release %d]", id_of(tab));
}

static const gchar* const LINES[] = {"", "short", "int main(void) { return 0; }",
                                     "a very long line of text that goes on and on well past the right edge of the "
                                     "view so that it has to scroll sideways to show its end, and further still",
                                     "wide ＷＩＤＥ chars", "\tindented", "* Org heading"};
static const gchar* const NAMES[] = {"a.c", "notes.org", "plain.txt", "b.c"};

static gint offset_of(GtkTextBuffer* b, GtkTextMark* m) {
    if (m == NULL) return -1;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(b, &it, m);
    return gtk_text_iter_get_offset(&it);
}

static void adj_text(GString* s, GtkAdjustment* a) {
    if (a == NULL) {
        g_string_append(s, "-");
        return;
    }
    g_string_append_printf(s, "%.0f/%.0f/%.0f", gtk_adjustment_get_value(a), gtk_adjustment_get_upper(a),
                           gtk_adjustment_get_page_size(a));
}

static void state(AppData* app, GtkTextBuffer* b, GString* s) {
    g_string_append_printf(s, "cursor %d bound %d\n", offset_of(b, gtk_text_buffer_get_insert(b)),
                           offset_of(b, gtk_text_buffer_get_selection_bound(b)));
    for (gint i = 0; i < n_slots; i++) {
        EditorTab* t = slots[i].tab;
        gchar* dump = widget_dump(t->container);
        g_string_append(s, dump);
        g_free(dump);
        g_string_append_printf(s, "tab %d (%s): passive %d marks %d %d view_insert set %d scroll %d minimap %d "
                                  "wrap %d margins %d %d %d %d h ",
                               slots[i].id, t->name, t->view_passive, offset_of(b, t->view_insert),
                               offset_of(b, t->view_bound), t->view_insert != NULL, t->scroll != NULL,
                               t->minimap != NULL, gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(t->view)),
                               gtk_text_view_get_left_margin(GTK_TEXT_VIEW(t->view)),
                               gtk_text_view_get_right_margin(GTK_TEXT_VIEW(t->view)),
                               gtk_text_view_get_top_margin(GTK_TEXT_VIEW(t->view)),
                               gtk_text_view_get_bottom_margin(GTK_TEXT_VIEW(t->view)));
        adj_text(s, gtk_scrollable_get_hadjustment(GTK_SCROLLABLE(t->view)));
        g_string_append(s, " v ");
        adj_text(s, gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(t->view)));
        g_string_append_printf(s, " active %d twin %d pointer %d\n", id_of(CALL(editor_view_active)(t)),
                               id_of(CALL(editor_view_twin)(app, t)),
                               g_object_get_data(G_OBJECT(t->view), "editor-pointer-down") != NULL);
    }
    g_string_append_printf(s, "active NULL %d twin NULL %d %d last focused %d\ncalls %s\n",
                           id_of(CALL(editor_view_active)(NULL)),
                           id_of(CALL(editor_view_twin)(NULL, n_slots > 0 ? slots[0].tab : NULL)),
                           id_of(CALL(editor_view_twin)(app, NULL)), id_of(app->last_focused_editor), calls->str);
    g_string_truncate(calls, 0);
}

/* The view's key controller (capture phase) */
static GtkEventController* key_controller(GtkWidget* view) {
    GListModel* ctl = gtk_widget_observe_controllers(view);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctl) && found == NULL; i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) &&
            gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE)
            found = c;
        g_object_unref(c);
    }
    g_object_unref(ctl);
    return found;
}

static void place(GtkTextBuffer* b, gboolean select) {
    GtkTextIter a, e;
    gint lines = gtk_text_buffer_get_line_count(b);
    gint line = gtk_side_pick(lines);
    gtk_text_buffer_get_iter_at_line(b, &a, line);
    switch (gtk_side_pick(4)) {
    case 0:
        break;
    case 1:
        if (!gtk_text_iter_ends_line(&a)) gtk_text_iter_forward_to_line_end(&a);
        break;
    case 2:
        gtk_text_iter_forward_chars(&a, gtk_side_pick(60));
        break;
    default:
        gtk_text_buffer_get_end_iter(b, &a);
        break;
    }
    e = a;
    if (select) gtk_text_iter_backward_chars(&e, gtk_side_pick(40));
    gtk_text_buffer_select_range(b, &a, &e);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        app->settings.line_numbers = gtk_side_pick(2);
        app->settings.wrap = gtk_side_pick(3) == 0;
        app->settings.color_column = gtk_side_pick(2) ? 0 : 80;
        claim_keys = FALSE;
#ifdef HAVE_GSV
        GtkTextBuffer* b = GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL));
#else
        GtkTextBuffer* b = gtk_text_buffer_new(NULL);
#endif
        GString* text = g_string_new(NULL);
        gint nl = 1 + gtk_side_pick(60);
        for (gint i = 0; i < nl; i++) {
            if (i > 0) g_string_append_c(text, '\n');
            g_string_append(text, GTK_SIDE_SOME(LINES));
        }
        gtk_text_buffer_set_text(b, text->str, -1);
        g_string_free(text, TRUE);
        GtkTextIter start;
        gtk_text_buffer_get_start_iter(b, &start);
        gtk_text_buffer_place_cursor(b, &start);

        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 640 + 40 * gtk_side_pick(4), 300 + 40 * gtk_side_pick(3));
        gtk_window_set_child(GTK_WINDOW(win), box);
        const gchar* name = GTK_SIDE_SOME(NAMES);
        static const EditorMode MODES[] = {EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM, EDITOR_MODE_EMACS,
                                           EDITOR_MODE_ORGMODE};
        EditorMode mode = MODES[gtk_side_pick(4)];
        n_slots = 1 + gtk_side_pick(MAX_TABS);
        gint next_id = 0;
        for (gint i = 0; i < n_slots; i++) {
            EditorTab* t = g_new0(EditorTab, 1);
            t->app = app;
            t->name = g_strdup(name);
            t->mode = mode;
            slots[i].tab = t;
            slots[i].id = next_id++;
            CALL(editor_view_build)(app, t, b);
            app->editors = g_list_append(app->editors, t);
            gtk_box_append(GTK_BOX(box), t->container);
        }
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 120);
        GString* s = g_string_new(NULL);
        state(app, b, s);
        gchar* label = g_strdup_printf("round %u built %d %s mode %d", round, n_slots, name, mode);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 6 + gtk_side_pick(14);
        for (gint step = 0; step < steps && n_slots > 0; step++) {
            gint k = gtk_side_pick(n_slots);
            EditorTab* t = slots[k].tab;
            gint wait = 60;
            gint what = gtk_side_pick(14);
            g_string_append_printf(s, "step %d on %d: ", what, slots[k].id);
            switch (what) {
            case 0:
            case 1:
                g_string_append(s, "focus");
                gtk_widget_grab_focus(t->view);
                break;
            case 2: {
                gboolean null = gtk_side_pick(8) == 0;
                g_string_append_printf(s, "activate null %d", null);
                CALL(editor_view_activate)(null ? NULL : t);
                break;
            }
            case 3:
            case 4: {
                gboolean sel = gtk_side_pick(3) == 0;
                g_string_append_printf(s, "place select %d", sel);
                place(b, sel);
                wait = 200;
                break;
            }
            case 5: {
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_insert(b));
                if (gtk_side_pick(3) == 0) {
                    GtkTextIter e = it;
                    gtk_text_iter_backward_chars(&e, 1 + gtk_side_pick(5));
                    gtk_text_buffer_delete(b, &e, &it);
                    g_string_append(s, "delete");
                } else {
                    const gchar* add = gtk_side_pick(2) ? "typed text that is fairly long, long enough to scroll"
                                                        : "\nnew line\n";
                    gtk_text_buffer_insert(b, &it, add, -1);
                    g_string_append(s, "type");
                }
                wait = 200;
                break;
            }
            case 6: {
                GtkEventController* kc = key_controller(t->view);
                claim_keys = gtk_side_pick(2);
                static const guint KEYS[] = {GDK_KEY_a, GDK_KEY_Down, GDK_KEY_Escape, GDK_KEY_Right};
                guint kv = KEYS[gtk_side_pick(4)];
                GdkModifierType st = gtk_side_pick(4) == 0 ? GDK_BUTTON1_MASK : gtk_side_pick(2) ? GDK_CONTROL_MASK : 0;
                gboolean handled = FALSE;
                if (kc != NULL) g_signal_emit_by_name(kc, "key-pressed", kv, 0, st, &handled);
                g_string_append_printf(s, "key %s state %u claim %d handled %d", gdk_keyval_name(kv), (guint)st,
                                       claim_keys, handled);
                break;
            }
            case 7: {
                gboolean down = gtk_side_pick(2);
                g_object_set_data(G_OBJECT(t->view), "editor-pointer-down", down ? GINT_TO_POINTER(1) : NULL);
                g_string_append_printf(s, "pointer down %d", down);
                break;
            }
            case 8: {
                gboolean follow = gtk_side_pick(2);
                gboolean null = gtk_side_pick(10) == 0;
                g_string_append_printf(s, "watch_scroll follow %d null %d", follow, null);
                CALL(editor_view_watch_scroll)(null ? NULL : t, follow);
                wait = 300;
                break;
            }
            case 9:
                g_string_append(s, "revalidate twice");
                CALL(editor_view_queue_revalidate)(t->view);
                CALL(editor_view_queue_revalidate)(t->view);
                break;
            case 10: {
                GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(t->view));
                GtkAdjustment* h = gtk_scrollable_get_hadjustment(GTK_SCROLLABLE(t->view));
                gtk_adjustment_set_value(v, gtk_adjustment_get_upper(v) * gtk_side_pick(4) / 4);
                gtk_adjustment_set_value(h, gtk_adjustment_get_upper(h) * gtk_side_pick(3) / 3);
                g_string_append(s, "scrolled away");
                break;
            }
            case 11:
                if (gtk_side_pick(3) == 0) {
                    g_string_append(s, "release");
                    CALL(editor_view_release)(t);
                    CALL(editor_view_release)(t); /* twice: nothing more */
                    app->editors = g_list_remove(app->editors, t);
                    if (app->last_focused_editor == t) app->last_focused_editor = NULL;
                    gtk_box_remove(GTK_BOX(box), t->container);
                    g_free(t->name);
                    g_free(t);
                    slots[k] = slots[n_slots - 1];
                    n_slots--;
                } else {
                    g_string_append(s, "release none");
                    EditorTab none = {0};
                    CALL(editor_view_release)(&none);
                    CALL(editor_view_release)(NULL);
                }
                break;
            case 12:
                g_string_append(s, "watch then type");
                CALL(editor_view_watch_scroll)(t, TRUE);
                place(b, FALSE);
                wait = 400;
                break;
            default:
                g_string_append(s, "wait");
                wait = 500;
                break;
            }
            g_string_append_c(s, '\n');
            gtk_side_wait(win, wait);
            state(app, b, s);
            label = g_strdup_printf("round %u step %d", round, step);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        /* As editor_free_tabs() after editor_detach_tabs(): no list left */
        g_list_free(app->editors);
        app->editors = NULL;
        for (gint i = 0; i < n_slots; i++) {
            CALL(editor_view_release)(slots[i].tab);
        }
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
        for (gint i = 0; i < n_slots; i++) {
            g_free(slots[i].tab->name);
            g_free(slots[i].tab);
        }
        n_slots = 0;
        g_free(app);
        g_object_unref(b);
        g_string_free(s, TRUE);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_view", run);
}

/* Differential test of editor_notepad (tools/rust_difftest.sh
 * src/editor/editor_notepad.c), on the frame of gtk_side.h.
 *
 * Each round: one editor tab (a text view in a window, under it the
 * Notepad bars built by notepad_build_ui()) named like a file or not, with
 * a path or not, random text (words, mixed case, accents, wide characters,
 * repeats, empty lines). The tree of the bars is dumped at the start.
 *
 * Random steps:
 * - notepad_handle_key() with the Notepad keys and their modifiers (Ctrl+F,
 *   Ctrl+H, F3, Ctrl+S, Ctrl+G, undo / redo, the alignments, Ctrl+K then a
 *   second key, the code navigation and whole-line keys, F6, Escape, others,
 *   modifiers alone);
 * - notepad_show_find() / _hide_find() / _show_save_as() / _hide_save_as() /
 *   notepad_reset() (NULL tabs, tabs without mode state too);
 * - text typed in the find, replace, go to and save entries; the key
 *   controllers of the entries fed (Enter, Shift+Enter, keypad Enter, F3,
 *   Escape, with Ctrl / Alt, others); "activate" on the go to and save
 *   entries; a button of the bars clicked; the info label released;
 * - the cursor moved, a selection (on one line, across lines, long), text
 *   typed or deleted in the view.
 * The C of editor_modes.c and editor.c it calls is wrapped (calls logged):
 * editor_mode_message, editor_save_current, editor_save_tab_as,
 * editor_mode_align_text, editor_mode_goto_line. The Rust it calls (code
 * navigation, whole lines, the tagbar) runs for real on a tab without a
 * language server, help card or tagbar.
 * The buffer is taken out of the X PRIMARY selection (an entry claiming it
 * would clear the view's selection at a time of the X server's choosing).
 * Compared after each step: the return values, the text, cursor and
 * selection, undo / redo, the match tags (ranges), the state fields
 * (np_ms, np_me, np_origin, np_chord_k...), the bars' visibility, the
 * entries' text and selection, the status label, the focus, the fakes'
 * calls.
 *
 * Build: EXTRA_CFLAGS="-Dnotepad_show_find=c_notepad_show_find
 *   -Dnotepad_hide_find=c_notepad_hide_find
 *   -Dnotepad_show_save_as=c_notepad_show_save_as
 *   -Dnotepad_hide_save_as=c_notepad_hide_save_as
 *   -Dnotepad_reset=c_notepad_reset -Dnotepad_build_ui=c_notepad_build_ui
 *   -Dnotepad_handle_key=c_notepad_handle_key"
 *   EXTRA_LDFLAGS="-Wl,--wrap=editor_mode_message
 *   -Wl,--wrap=editor_save_current -Wl,--wrap=editor_save_tab_as
 *   -Wl,--wrap=editor_mode_align_text -Wl,--wrap=editor_mode_goto_line"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "gtk_side.h"
#include <string.h>

void c_notepad_show_find(EditorTab* tab, gboolean is_replace);
void c_notepad_hide_find(EditorTab* tab);
void c_notepad_show_save_as(EditorTab* tab);
void c_notepad_hide_save_as(EditorTab* tab);
void c_notepad_reset(EditorTab* tab);
void c_notepad_build_ui(EditorTab* tab, EditorModeState* st);
gboolean c_notepad_handle_key(EditorTab* tab, EditorModeState* st, guint keyval, GdkModifierType state);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;

void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg);
void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg) {
    (void)tab;
    g_string_append_printf(events, "[message '%s']", msg != NULL ? msg : "(null)");
}

gboolean __wrap_editor_save_current(AppData* app);
gboolean __wrap_editor_save_current(AppData* app) {
    (void)app;
    g_string_append(events, "[save]");
    return gtk_side_pick(2);
}

gboolean __wrap_editor_save_tab_as(AppData* app, EditorTab* tab, const gchar* path);
gboolean __wrap_editor_save_tab_as(AppData* app, EditorTab* tab, const gchar* path) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[save as '%s']", path);
    return gtk_side_pick(2);
}

void __wrap_editor_mode_align_text(EditorTab* tab, GtkJustification just, gint width);
void __wrap_editor_mode_align_text(EditorTab* tab, GtkJustification just, gint width) {
    (void)tab;
    g_string_append_printf(events, "[align %d %d]", just, width);
}

void __wrap_editor_mode_goto_line(EditorTab* tab, gint line);
void __wrap_editor_mode_goto_line(EditorTab* tab, gint line) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(tab->buffer, &it, line - 1);
    gtk_text_buffer_place_cursor(tab->buffer, &it);
    g_string_append_printf(events, "[goto %d]", line);
}

static const gchar* const NAMES[] = {"notes.txt", "main.c", "script.py", "README", NULL};
static const gchar* const WORDS[] = {"foo", "Foo", "FOO", "bar", "foobar", "é", "É", "ＷＩＤＥ", "a", "aa", "aaa",
                                     " ", "  ", "\n", "\n\n", "\t", "x.y", "f(o)", "// c", "#x", "café", "CAFÉ"};
static const gchar* const QUERIES[] = {"foo", "FOO", "o", "a", "aa", "é", "É", "café", "zzz", "", "bar\n",
                                       "x.y", " ", "ＷＩＤＥ", "oo", "foobar"};
static const gchar* const REPLACEMENTS[] = {"", "X", "foo", "FOOfoo", "é", "longer text", "\n"};
static const gchar* const GOTOS[] = {"1", "2", "3", " 4 ", "0", "-1", "999", "abc", "", "2x", "+2", "07", "1e3",
                                     "99999999999999999999"};
static const gchar* const SAVES[] = {"", "out.txt", "/tmp/x", "a b"};

typedef struct {
    guint keyval;
    GdkModifierType mods;
} Combo;
#define A GDK_ALT_MASK
#define S GDK_SHIFT_MASK
#define K GDK_CONTROL_MASK
static const Combo COMBOS[] = {
    {GDK_KEY_f, K}, {GDK_KEY_F, K}, {GDK_KEY_f, K | S}, {GDK_KEY_h, K}, {GDK_KEY_H, K}, {GDK_KEY_F3, 0},
    {GDK_KEY_F3, S}, {GDK_KEY_F3, K}, {GDK_KEY_s, K}, {GDK_KEY_S, K | S}, {GDK_KEY_g, K}, {GDK_KEY_G, K},
    {GDK_KEY_z, K}, {GDK_KEY_Z, K | S}, {GDK_KEY_y, K}, {GDK_KEY_Y, K}, {GDK_KEY_l, K}, {GDK_KEY_e, K},
    {GDK_KEY_r, K}, {GDK_KEY_j, K}, {GDK_KEY_L, K}, {GDK_KEY_E, K}, {GDK_KEY_R, K}, {GDK_KEY_J, K},
    {GDK_KEY_l, K | S}, {GDK_KEY_k, K}, {GDK_KEY_K, K}, {GDK_KEY_k, K | A}, {GDK_KEY_i, K}, {GDK_KEY_I, K},
    {GDK_KEY_o, K}, {GDK_KEY_O, K | S}, {GDK_KEY_o, K | A}, {GDK_KEY_m, K | S}, {GDK_KEY_M, K | S},
    {GDK_KEY_F8, 0}, {GDK_KEY_F8, S}, {GDK_KEY_F8, K}, {GDK_KEY_F2, S}, {GDK_KEY_F2, 0}, {GDK_KEY_f, S | A},
    {GDK_KEY_F, S | A}, {GDK_KEY_period, K}, {GDK_KEY_slash, K}, {GDK_KEY_KP_Divide, K}, {GDK_KEY_slash, K | A},
    {GDK_KEY_Up, A}, {GDK_KEY_Down, A}, {GDK_KEY_KP_Up, A}, {GDK_KEY_KP_Down, A}, {GDK_KEY_Up, A | S},
    {GDK_KEY_Down, A | S}, {GDK_KEY_Up, A | K}, {GDK_KEY_K, K | S}, {GDK_KEY_space, K | S}, {GDK_KEY_space, K},
    {GDK_KEY_F12, S}, {GDK_KEY_F12, 0}, {GDK_KEY_F12, K}, {GDK_KEY_F12, K | S}, {GDK_KEY_minus, K | A},
    {GDK_KEY_KP_Subtract, K | A}, {GDK_KEY_underscore, K | S}, {GDK_KEY_minus, K | S}, {GDK_KEY_Escape, 0},
    {GDK_KEY_F6, 0}, {GDK_KEY_F6, S}, {GDK_KEY_F6, K}, {GDK_KEY_a, 0}, {GDK_KEY_Control_L, K},
    {GDK_KEY_Shift_R, S}, {GDK_KEY_ISO_Level3_Shift, 0}, {GDK_KEY_Super_L, 0}, {GDK_KEY_Alt_L, A},
    {GDK_KEY_x, K}, {GDK_KEY_q, K}, {GDK_KEY_Return, 0}};
#undef A
#undef S
#undef K
static const guint ENTRY_KEYS[] = {GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_ISO_Enter, GDK_KEY_F3, GDK_KEY_Escape,
                                   GDK_KEY_a, GDK_KEY_Tab, GDK_KEY_Return};

static AppData* app;
static EditorTab tab;
static EditorModeState st;
static GtkWidget* win;

static void tag_ranges(GString* s, const gchar* name) {
    GtkTextBuffer* b = tab.buffer;
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), name);
    g_string_append_printf(s, "\n%s", name);
    if (t == NULL) {
        g_string_append(s, " (no tag)");
        return;
    }
    g_string_append_printf(s, " prio %d", gtk_text_tag_get_priority(t) == gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(b)) - 1);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(b, &it);
    do {
        if (gtk_text_iter_starts_tag(&it, t)) g_string_append_printf(s, " [%d", gtk_text_iter_get_offset(&it));
        if (gtk_text_iter_ends_tag(&it, t)) g_string_append_printf(s, " %d]", gtk_text_iter_get_offset(&it));
    } while (gtk_text_iter_forward_to_tag_toggle(&it, t));
}

/* The entry's text; its selection is taken right after the step (sel_of()):
 * when the window gets the focus later, GtkText's focus-in changes it */
static void entry_dump(GString* s, const gchar* what, GtkWidget* e) {
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
    g_string_append_printf(s, "\n%s '%s' focus %d", what, gtk_editable_get_text(GTK_EDITABLE(e)),
                           focus != NULL && (focus == e || gtk_widget_is_ancestor(focus, e)));
}

static void sel_of(GString* s) {
    GtkWidget* entries[] = {st.np_find_entry, st.np_replace_entry, st.np_goto_entry, st.np_save_entry};
    g_string_append(s, "\nentry sel");
    for (guint i = 0; i < G_N_ELEMENTS(entries); i++) {
        gint a = 0, b = 0;
        gboolean sel = gtk_editable_get_selection_bounds(GTK_EDITABLE(entries[i]), &a, &b);
        g_string_append_printf(s, " %d:%d-%d", sel, a, b);
    }
}

static void state_dump(GString* s) {
    GtkTextBuffer* b = tab.buffer;
    GtkTextIter a, e, c, sb;
    gtk_text_buffer_get_bounds(b, &a, &e);
    gchar* text = gtk_text_buffer_get_slice(b, &a, &e, TRUE);
    gtk_text_buffer_get_iter_at_mark(b, &c, gtk_text_buffer_get_insert(b));
    gtk_text_buffer_get_iter_at_mark(b, &sb, gtk_text_buffer_get_selection_bound(b));
    g_string_append_printf(s, "\ntext <%s>\ncursor %d sel %d undo %d redo %d", text, gtk_text_iter_get_offset(&c),
                           gtk_text_iter_get_offset(&sb), gtk_text_buffer_get_can_undo(b),
                           gtk_text_buffer_get_can_redo(b));
    g_free(text);
    tag_ranges(s, "np-search-match");
    tag_ranges(s, "np-search-current");
    g_string_append_printf(s, "\nms %d me %d origin %d chord %d setting %d replacing %d diag %d", st.np_ms, st.np_me,
                           st.np_origin, st.np_chord_k, st.np_setting, st.np_replacing, st.diag_shown);
    g_string_append_printf(s, "\nfind %d replace %d goto %d save %d view focus %d",
                           gtk_widget_get_visible(st.np_find_bar), gtk_widget_get_visible(st.np_replace_box),
                           gtk_widget_get_visible(st.np_goto_bar), gtk_widget_get_visible(st.np_save_bar),
                           gtk_root_get_focus(GTK_ROOT(win)) == tab.view);
    entry_dump(s, "find", st.np_find_entry);
    entry_dump(s, "replace", st.np_replace_entry);
    entry_dump(s, "goto", st.np_goto_entry);
    entry_dump(s, "save", st.np_save_entry);
    g_string_append_printf(s, "\nstatus '%s' classes", gtk_label_get_label(GTK_LABEL(st.np_status_label)));
    gchar** classes = gtk_widget_get_css_classes(st.np_status_label);
    for (gchar** p = classes; *p != NULL; p++) g_string_append_printf(s, " %s", *p);
    g_strfreev(classes);
    g_string_append_printf(s, "\n%s", events->str);
    g_string_truncate(events, 0);
}

static void move_cursor(void) {
    GtkTextIter it, other;
    gint n = gtk_text_buffer_get_char_count(tab.buffer);
    gtk_text_buffer_get_iter_at_offset(tab.buffer, &it, gtk_side_pick(n + 1));
    gint k = gtk_side_pick(4);
    if (k == 0) {
        /* a selection on the line */
        other = it;
        gtk_text_iter_forward_chars(&other, 1 + gtk_side_pick(5));
        if (gtk_side_pick(2)) gtk_text_buffer_select_range(tab.buffer, &other, &it);
        else gtk_text_buffer_select_range(tab.buffer, &it, &other);
    } else if (k == 1) {
        gtk_text_buffer_get_iter_at_offset(tab.buffer, &other, gtk_side_pick(n + 1));
        gtk_text_buffer_select_range(tab.buffer, &it, &other);
    } else {
        gtk_text_buffer_place_cursor(tab.buffer, &it);
    }
}

/* The n-th button of the bars (in tree order), or NULL */
static void buttons_of(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_BUTTON(w)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        buttons_of(c, out);
    }
}

/* Feed the key controller of an entry */
static gboolean entry_key(GtkWidget* entry, guint keyval, GdkModifierType mods) {
    GListModel* ctrls = gtk_widget_observe_controllers(entry);
    gboolean r = FALSE;
    gboolean fed = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls) && !fed; i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) &&
            gtk_event_controller_get_propagation_phase(GTK_EVENT_CONTROLLER(c)) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &r);
            fed = TRUE;
        }
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return r;
}

static GtkWidget* random_entry(void) {
    GtkWidget* entries[] = {st.np_find_entry, st.np_replace_entry, st.np_goto_entry, st.np_save_entry};
    return entries[gtk_side_pick(4)];
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    app = g_new0(AppData, 1);
    for (guint round = 0; round < rounds; round++) {
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 500, 300);
        app->window = GTK_WINDOW(win);
        memset(&tab, 0, sizeof tab);
        memset(&st, 0, sizeof st);
        tab.app = app;
        const gchar* name = NAMES[gtk_side_pick(G_N_ELEMENTS(NAMES))];
        tab.name = g_strdup(name);
        gint pk = gtk_side_pick(3);
        tab.path = pk == 0 ? NULL : pk == 1 ? g_strdup("") : g_build_filename(gtk_side_dir, "f.txt", NULL);
        tab.mode = EDITOR_MODE_NOTEPAD;
        tab.mode_state = &st;
        st.tab = &tab;
        st.app = app;
        tab.buffer = gtk_text_buffer_new(NULL);
        GString* text = g_string_new(NULL);
        gint n = gtk_side_pick(30);
        for (gint i = 0; i < n; i++) g_string_append(text, WORDS[gtk_side_pick(G_N_ELEMENTS(WORDS))]);
        gtk_text_buffer_set_text(tab.buffer, text->str, -1);
        g_string_free(text, TRUE);
        tab.view = gtk_text_view_new_with_buffer(tab.buffer);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(box), tab.view);
        CALL(notepad_build_ui)(&tab, &st);
        g_object_ref_sink(st.np_box);
        gtk_box_append(GTK_BOX(box), st.np_box);
        gtk_window_set_child(GTK_WINDOW(win), box);
        gtk_window_present(GTK_WINDOW(win));
        /* the window active: focus changes are synchronous */
        for (gint i = 0; i < 400 && !gtk_window_is_active(GTK_WINDOW(win)); i++) gtk_side_wait(win, 5);
        gtk_side_wait(win, 20);
        /* The view's selection out of the X PRIMARY selection: an entry
         * taking PRIMARY would clear it, at a time the X server decides */
        gtk_text_buffer_remove_selection_clipboard(tab.buffer, gtk_widget_get_primary_clipboard(tab.view));
        move_cursor();
        GString* s = g_string_new(NULL);
        gchar* tree = widget_dump(st.np_box);
        g_string_append_printf(s, "round %u name %s path %d\n%s", round, name != NULL ? name : "-", pk, tree);
        g_free(tree);
        state_dump(s);
        gtk_side_record("start", s->str);
        g_string_truncate(s, 0);
        gint steps = 5 + gtk_side_pick(25);
        for (gint step = 0; step < steps; step++) {
            gint what = gtk_side_pick(24);
            g_string_append_printf(s, "step %d:", what);
            if (what <= 5) {
                Combo c = COMBOS[gtk_side_pick(G_N_ELEMENTS(COMBOS))];
                if (gtk_side_pick(3) == 0) move_cursor();
                gboolean r = CALL(notepad_handle_key)(&tab, &st, c.keyval, c.mods);
                g_string_append_printf(s, " key %s %d -> %d", gdk_keyval_name(c.keyval), c.mods, r);
            } else if (what == 6) {
                gint f = gtk_side_pick(7);
                gint odd = gtk_side_pick(8);
                EditorTab* t = odd == 0 ? NULL : &tab;
                if (odd == 1) tab.mode_state = NULL;
                if (f == 0) CALL(notepad_show_find)(t, FALSE);
                if (f == 1) CALL(notepad_show_find)(t, TRUE);
                if (f == 2) CALL(notepad_hide_find)(t);
                if (f == 3) CALL(notepad_show_save_as)(t);
                if (f == 4) CALL(notepad_hide_save_as)(t);
                if (f == 5) CALL(notepad_reset)(t);
                if (f == 6) {
                    /* a name that changes */
                    g_free(tab.name);
                    const gchar* nm = NAMES[gtk_side_pick(G_N_ELEMENTS(NAMES))];
                    tab.name = g_strdup(nm);
                    CALL(notepad_show_save_as)(t);
                }
                tab.mode_state = &st;
                g_string_append_printf(s, " call %d odd %d", f, odd);
            } else if (what <= 9) {
                /* text typed in an entry */
                GtkWidget* e = random_entry();
                const gchar* t;
                if (e == st.np_find_entry) t = QUERIES[gtk_side_pick(G_N_ELEMENTS(QUERIES))];
                else if (e == st.np_replace_entry) t = REPLACEMENTS[gtk_side_pick(G_N_ELEMENTS(REPLACEMENTS))];
                else if (e == st.np_goto_entry) t = GOTOS[gtk_side_pick(G_N_ELEMENTS(GOTOS))];
                else t = SAVES[gtk_side_pick(G_N_ELEMENTS(SAVES))];
                if (gtk_side_pick(4) == 0 && t[0] != '\0') {
                    /* typed one more character */
                    gint pos = -1;
                    gtk_editable_insert_text(GTK_EDITABLE(e), t, 1, &pos);
                } else {
                    gtk_editable_set_text(GTK_EDITABLE(e), t);
                }
                g_string_append_printf(s, " typed '%s'", t);
            } else if (what <= 11) {
                GtkWidget* e = random_entry();
                guint k = ENTRY_KEYS[gtk_side_pick(G_N_ELEMENTS(ENTRY_KEYS))];
                GdkModifierType mods = 0;
                gint m = gtk_side_pick(6);
                if (m == 0) mods = GDK_SHIFT_MASK;
                if (m == 1) mods = GDK_CONTROL_MASK;
                if (m == 2) mods = GDK_ALT_MASK;
                gboolean r = entry_key(e, k, mods);
                g_string_append_printf(s, " entry key %s %d -> %d", gdk_keyval_name(k), mods, r);
            } else if (what == 12) {
                GtkWidget* e = gtk_side_pick(2) ? st.np_goto_entry : st.np_save_entry;
                g_signal_emit_by_name(e, "activate");
                g_string_append(s, " activate");
            } else if (what <= 14) {
                GPtrArray* buttons = g_ptr_array_new();
                buttons_of(st.np_box, buttons);
                guint i = gtk_side_pick(buttons->len);
                g_signal_emit_by_name(g_ptr_array_index(buttons, i), "clicked");
                g_string_append_printf(s, " button %u of %u", i, buttons->len);
                g_ptr_array_unref(buttons);
            } else if (what == 15) {
                GListModel* ctrls = gtk_widget_observe_controllers(st.np_info_label);
                for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
                    GObject* c = g_list_model_get_item(ctrls, i);
                    if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "released", 1, 1.0, 1.0);
                    g_object_unref(c);
                }
                g_object_unref(ctrls);
                g_string_append(s, " info released");
            } else if (what <= 17) {
                move_cursor();
                g_string_append(s, " moved");
            } else if (what >= 20) {
                /* a find: the bar opened at times (from a selection), a
                 * query, then Find Next / Prev, Replace, Replace All, F3 */
                if (gtk_side_pick(3) == 0) move_cursor();
                if (gtk_side_pick(2)) CALL(notepad_show_find)(&tab, gtk_side_pick(2));
                if (gtk_side_pick(3)) {
                    gtk_editable_set_text(GTK_EDITABLE(st.np_find_entry), QUERIES[gtk_side_pick(G_N_ELEMENTS(QUERIES))]);
                }
                if (gtk_side_pick(2)) {
                    gtk_editable_set_text(GTK_EDITABLE(st.np_replace_entry),
                                          REPLACEMENTS[gtk_side_pick(G_N_ELEMENTS(REPLACEMENTS))]);
                }
                GPtrArray* buttons = g_ptr_array_new();
                buttons_of(st.np_find_bar, buttons);
                gint times = 1 + gtk_side_pick(3);
                for (gint i = 0; i < times; i++) {
                    gint k = gtk_side_pick(6);
                    if (k <= 3) {
                        /* Find Next, Find Prev, (close), Replace, Replace All */
                        static const guint WHICH[] = {0, 1, 3, 4};
                        g_signal_emit_by_name(g_ptr_array_index(buttons, WHICH[k]), "clicked");
                    } else if (k == 4) {
                        CALL(notepad_handle_key)(&tab, &st, GDK_KEY_F3, gtk_side_pick(2) ? GDK_SHIFT_MASK : 0);
                    } else {
                        CALL(notepad_hide_find)(&tab);
                    }
                    g_string_append_printf(s, " find %d", k);
                }
                g_ptr_array_unref(buttons);
            } else {
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_mark(tab.buffer, &it, gtk_text_buffer_get_insert(tab.buffer));
                if (gtk_side_pick(3) == 0) {
                    GtkTextIter e = it;
                    gtk_text_iter_forward_chars(&e, 1 + gtk_side_pick(4));
                    gtk_text_buffer_delete(tab.buffer, &it, &e);
                    g_string_append(s, " deleted");
                } else {
                    const gchar* w = WORDS[gtk_side_pick(G_N_ELEMENTS(WORDS))];
                    gtk_text_buffer_insert(tab.buffer, &it, w, -1);
                    g_string_append_printf(s, " typed in view '%s'", w);
                }
            }
            if (what <= 6 || (what >= 10 && what <= 14)) sel_of(s);
            gtk_side_wait(win, 1);
            state_dump(s);
            gchar* label = g_strdup_printf("round %u step %d", round, step);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        g_signal_handlers_disconnect_matched(tab.buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &tab);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 2);
        g_object_unref(st.np_box);
        g_object_unref(tab.buffer);
        g_free(tab.name);
        g_free(tab.path);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_notepad", run);
}

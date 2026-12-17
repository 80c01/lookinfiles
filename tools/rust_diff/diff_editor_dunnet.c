/* Differential test of editor_dunnet (tools/rust_difftest.sh
 * src/games/editor_dunnet.c, with EXTRA_LDFLAGS="-Wl,--wrap=editor_open_buffer
 * -Wl,--wrap=editor_set_tab_mode -Wl,--wrap=editor_modes_update_status
 * -Wl,--wrap=editor_mode_message"), on the frame of gtk_side.h.
 *
 * The editor is the harness's: editor_open_buffer() gives the *dungeon*
 * tab of the round (a text view in a scrolled window, its buffer; the same
 * tab each time, as the editor finds it by name), or NULL, or a tab with
 * no buffer or no view at times; the other three record their calls. Each
 * round: a window, the tab's mode at random. Random steps: open (again:
 * focused, or restarted once the game is over), a key with random
 * modifiers (Return, Home, Up/Down, M-p/M-n, C-a, Backspace, Delete, C-d,
 * C-k, C-w, M-d, C-y, letters, space, function keys; a key not consumed
 * then does what the text view would: a letter typed at the cursor, a
 * character deleted), a command typed at the cursor (words of the game,
 * the walkthrough's start, quit), the cursor moved or a range selected
 * anywhere, editor_dunnet_is_dungeon() (NULL, another tab). Compared after
 * each step: the return value, the editor calls, the buffer's text, cursor,
 * selection, the prompt mark, modified flag, the view's widget dump (wrap,
 * line numbers, colour column) and its scroll position.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "games/editor_dunnet.h"
#include "gtk_side.h"

EditorTab* c_editor_dunnet_open(AppData* app);
gboolean c_editor_dunnet_is_dungeon(const EditorTab* tab);
gboolean c_editor_dunnet_handle_key(EditorTab* tab, guint keyval, GdkModifierType state);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

typedef struct {
    GtkWidget* win;
    GtkWidget* scroll;
    EditorTab tab;
    EditorTab other;
    AppData* app;
    gint open_kind; /* 0 the tab, 1 NULL, 2 no buffer, 3 no view */
} World;

static World* world;

EditorTab* __wrap_editor_open_buffer(AppData* app, const gchar* name, EditorMode mode);
EditorTab* __wrap_editor_open_buffer(AppData* app, const gchar* name, EditorMode mode) {
    g_string_append_printf(calls, "open_buffer(%d, %s, %d) ", app == world->app, name, mode);
    switch (world->open_kind) {
    case 1:
        return NULL;
    case 2:
        world->other.buffer = NULL;
        return &world->other;
    case 3:
        world->other.buffer = world->tab.buffer;
        world->other.view = NULL;
        world->other.mode = world->tab.mode;
        return &world->other;
    default:
        return &world->tab;
    }
}

void __wrap_editor_set_tab_mode(AppData* app, EditorTab* tab, EditorMode mode);
void __wrap_editor_set_tab_mode(AppData* app, EditorTab* tab, EditorMode mode) {
    g_string_append_printf(calls, "set_mode(%d, %d, %d) ", app == world->app, tab == &world->tab, mode);
    tab->mode = mode;
}

void __wrap_editor_modes_update_status(EditorTab* tab);
void __wrap_editor_modes_update_status(EditorTab* tab) {
    g_string_append_printf(calls, "update_status(%d) ", tab == &world->tab);
}

void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg);
void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg) {
    g_string_append_printf(calls, "message(%d, %s) ", tab == &world->tab, msg);
}

static gint iter_off(GtkTextBuffer* buf, GtkTextMark* mark) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(buf, &it, mark);
    return gtk_text_iter_get_offset(&it);
}

static void state(World* w, GString* s) {
    GtkTextBuffer* buf = w->tab.buffer;
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    gchar* text = gtk_text_buffer_get_text(buf, &a, &b, TRUE);
    g_string_append_printf(s, "text[%s]\n", text);
    g_free(text);
    GtkTextIter ss, se;
    gboolean sel = gtk_text_buffer_get_selection_bounds(buf, &ss, &se);
    GtkTextMark* prompt = gtk_text_buffer_get_mark(buf, "dunnet_prompt");
    g_string_append_printf(s, "cursor %d sel %d %d-%d prompt %d gravity %d modified %d mode %d\n",
                           iter_off(buf, gtk_text_buffer_get_insert(buf)), sel, gtk_text_iter_get_offset(&ss),
                           gtk_text_iter_get_offset(&se), prompt != NULL ? iter_off(buf, prompt) : -1,
                           prompt != NULL ? gtk_text_mark_get_left_gravity(prompt) : -1,
                           gtk_text_buffer_get_modified(buf), w->tab.mode);
    gchar* dump = widget_dump(w->scroll);
    g_string_append(s, dump);
    g_free(dump);
    GtkAdjustment* adj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w->tab.view));
    g_string_append_printf(s, "scroll %.0f of %.0f page %.0f\n", gtk_adjustment_get_value(adj),
                           gtk_adjustment_get_upper(adj), gtk_adjustment_get_page_size(adj));
    g_string_append_printf(s, "calls %s\n", calls->str);
    g_string_truncate(calls, 0);
}

static gchar* settle_state(gpointer data) {
    GString* s = g_string_new(NULL);
    GString* saved = calls;
    calls = g_string_new(NULL);
    state(data, s);
    g_string_free(calls, TRUE);
    calls = saved;
    return g_string_free(s, FALSE);
}

static const guint KEYS[] = {
    GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_ISO_Enter, GDK_KEY_Home, GDK_KEY_Up, GDK_KEY_Down, GDK_KEY_BackSpace,
    GDK_KEY_Delete, GDK_KEY_a, GDK_KEY_A, GDK_KEY_p, GDK_KEY_P, GDK_KEY_n, GDK_KEY_d, GDK_KEY_k, GDK_KEY_w, GDK_KEY_y,
    GDK_KEY_e, GDK_KEY_l, GDK_KEY_s, GDK_KEY_space, GDK_KEY_3, GDK_KEY_F1, GDK_KEY_Left, GDK_KEY_Escape, GDK_KEY_Tab,
    GDK_KEY_eacute, 0x7f, GDK_KEY_KP_Home, GDK_KEY_End,
};

static const gchar* const COMMANDS[] = {
    "help", "look", "get shovel", "dig", "get card", "e", "n", "s", "w", "ne", "sw", "inventory", "score",
    "quit", "examine shovel", "drop card", "xyzzy", "", "  ", "get food", "save", "die", "restart", "yes",
    "type", "toukmond", "robert", "ls", "Get Shovel", "é", "put cpu in vax",
};

static void typed_default(GtkTextBuffer* buf, guint keyval) {
    /* What the text view does with a key not consumed (the part the steps need) */
    gunichar ch = gdk_keyval_to_unicode(keyval);
    if (ch >= 0x20 && ch != 0x7f) {
        gchar u[8] = {0};
        g_unichar_to_utf8(ch, u);
        gtk_text_buffer_delete_selection(buf, TRUE, TRUE);
        gtk_text_buffer_insert_at_cursor(buf, u, -1);
    }
}

static void backspace(GtkTextBuffer* buf) {
    if (gtk_text_buffer_delete_selection(buf, TRUE, TRUE)) return;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(buf, &it, gtk_text_buffer_get_insert(buf));
    gtk_text_buffer_backspace(buf, &it, TRUE, TRUE);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, "gtk-cursor-blink", FALSE, NULL);
    static const GdkModifierType MODS[] = {0, 0, 0, GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_CONTROL_MASK | GDK_ALT_MASK,
                                           GDK_SHIFT_MASK};
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        world = &w;
        w.app = g_new0(AppData, 1);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 300 + gtk_side_pick(400), 150 + gtk_side_pick(300));
        w.scroll = gtk_scrolled_window_new();
        w.tab.view = gtk_text_view_new();
        w.tab.buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.tab.view));
        w.tab.is_buffer = TRUE;
        w.tab.name = "*dungeon*";
        w.tab.mode = gtk_side_pick(4);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.scroll), w.tab.view);
        gtk_window_set_child(GTK_WINDOW(w.win), w.scroll);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(settle_state, &w);
        gtk_side_wait(w.win, 80);
        GString* s = g_string_new(NULL);
        gint steps = 10 + gtk_side_pick(40);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(21);
            g_string_append_printf(s, "step %d: ", what);
            GtkTextBuffer* buf = w.tab.buffer;
            if (i == 0) what = 0;
            switch (what) {
            case 0:
            case 1: { /* open */
                gint kind = gtk_side_pick(10);
                w.open_kind = kind < 7 ? 0 : kind - 6;
                EditorTab* t = CALL(editor_dunnet_open)(gtk_side_pick(15) == 0 ? NULL : w.app);
                g_string_append_printf(s, "open kind %d -> %s", w.open_kind,
                                       t == NULL ? "NULL" : t == &w.tab ? "tab" : "other");
                break;
            }
            case 2:
            case 3:
            case 4:
            case 5:
            case 6:
            case 7:
            case 8: { /* a key */
                guint keyval = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                gboolean done = CALL(editor_dunnet_handle_key)(gtk_side_pick(20) == 0 ? &w.other : &w.tab, keyval, mods);
                g_string_append_printf(s, "key %x mods %x -> %d", keyval, mods, done);
                if (!done && (mods & (GDK_CONTROL_MASK | GDK_ALT_MASK)) == 0) {
                    if (keyval == GDK_KEY_BackSpace) backspace(buf);
                    else typed_default(buf, keyval);
                }
                break;
            }
            case 9:
            case 10:
            case 11:
            case 12: { /* a command typed, then Return */
                const gchar* cmd = GTK_SIDE_SOME(COMMANDS);
                g_string_append_printf(s, "command %s:", cmd);
                for (const gchar* p = cmd; *p; p = g_utf8_next_char(p)) {
                    guint keyval = gdk_unicode_to_keyval(g_utf8_get_char(p));
                    gboolean done = CALL(editor_dunnet_handle_key)(&w.tab, keyval, 0);
                    g_string_append_printf(s, " %d", done);
                    if (!done) typed_default(buf, keyval);
                }
                if (gtk_side_pick(5) != 0) {
                    gboolean done = CALL(editor_dunnet_handle_key)(&w.tab, GDK_KEY_Return, 0);
                    g_string_append_printf(s, " return %d", done);
                }
                break;
            }
            case 13:
            case 14: { /* the cursor moved, or a range selected */
                gint n = gtk_text_buffer_get_char_count(buf);
                GtkTextIter a, b;
                gint pick = gtk_side_pick(4);
                gint at = pick == 0 ? n : gtk_side_pick(n + 1);
                gtk_text_buffer_get_iter_at_offset(buf, &a, at);
                gtk_text_buffer_get_iter_at_offset(buf, &b, pick == 1 ? gtk_side_pick(n + 1) : at);
                gtk_text_buffer_select_range(buf, &a, &b);
                g_string_append_printf(s, "select %d-%d", gtk_text_iter_get_offset(&a), gtk_text_iter_get_offset(&b));
                break;
            }
            case 15: { /* is it the dungeon? */
                gint which = gtk_side_pick(3);
                EditorTab* t = which == 0 ? &w.tab : which == 1 ? &w.other : NULL;
                w.other.buffer = gtk_side_pick(2) ? NULL : gtk_text_buffer_new(NULL);
                g_string_append_printf(s, "is_dungeon %d -> %d", which, CALL(editor_dunnet_is_dungeon)(t));
                g_clear_object(&w.other.buffer);
                break;
            }
            case 16: /* the text edited by hand (not through keys) */
                gtk_text_buffer_insert_at_cursor(buf, "zz", -1);
                g_string_append(s, "insert zz");
                break;
            case 17: { /* the walkthrough's start: up to the VAX's login and password prompts */
                static const gchar* const WALK[] = {
                    "get shovel", "dig", "get card", "e", "e", "ne", "get food", "sw", "se", "feed bear", "get key",
                    "se", "get bracelet", "nw", "nw", "ne", "ne", "ne", "get lamp", "e", "examine bins", "w", "w",
                    "put cpu in vax", "type", "toukmond", "robert", "ls"};
                gint upto = 3 + gtk_side_pick(G_N_ELEMENTS(WALK) - 2);
                g_string_append_printf(s, "walk %d:", upto);
                for (gint k = 0; k < upto; k++) {
                    gtk_text_buffer_insert_at_cursor(buf, WALK[k], -1);
                    g_string_append_printf(s, " %d", CALL(editor_dunnet_handle_key)(&w.tab, GDK_KEY_Return, 0));
                }
                break;
            }
            case 18: { /* the same command again and again */
                const gchar* cmd = GTK_SIDE_SOME(COMMANDS);
                g_string_append_printf(s, "repeat %s:", cmd);
                for (gint k = 0, n = 2 + gtk_side_pick(2); k < n; k++) {
                    gtk_text_buffer_insert_at_cursor(buf, cmd, -1);
                    g_string_append_printf(s, " %d", CALL(editor_dunnet_handle_key)(&w.tab, GDK_KEY_Return, 0));
                }
                break;
            }
            default: { /* history keys in a row */
                gboolean alt = gtk_side_pick(2);
                for (gint k = 0, n = 1 + gtk_side_pick(4); k < n; k++) {
                    gboolean up = gtk_side_pick(3) != 0;
                    guint keyval = alt ? (up ? GDK_KEY_p : GDK_KEY_n) : (up ? GDK_KEY_Up : GDK_KEY_Down);
                    g_string_append_printf(s, " %d", CALL(editor_dunnet_handle_key)(&w.tab, keyval, alt ? GDK_ALT_MASK : 0));
                }
                break;
            }
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            state(&w, s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        g_free(w.app);
        world = NULL;
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_dunnet", run);
}

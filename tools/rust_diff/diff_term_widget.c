/* Differential test of term_widget (tools/rust_difftest.sh
 * src/terminal/term_widget.c), on the frame of gtk_side.h, in a build with
 * the built-in terminal (make BUILTIN_TERM=yes).
 *
 * Each round: a window with a terminal (vte_terminal_new()) above an entry,
 * sized at random; the terminal runs a fake program (raw tty) that logs
 * every byte it reads as hex, prints the side's "say" file on a BEL, exits
 * 3 on Ctrl+D. Only the module's functions are called (by their address:
 * the type of either side is registered under the same name), the widget's
 * own controllers reached through their signals or XTest.
 * Random steps: text fed to the screen (vte_terminal_feed(): words, wide
 * and combining characters, SGR colours indexed / RGB / default and
 * attributes, line feeds to fill the scrollback, cursor moves, erase, the
 * modes: application cursor, bracketed paste, alternate screen, hidden
 * cursor, focus events); output of the program (a "say" with a title, a
 * bell, a reply asked: ESC [6n); text typed (feed_child(), NULL, -1 or a
 * length); keys through XTest on the focused terminal (arrows, Home / End,
 * F1-F12, Insert / Delete, PgUp / PgDn with modifiers, Shift+PgUp /
 * Shift+PgDn scrolling back, Return, Alt+Return, BackSpace, Ctrl+BackSpace,
 * Tab, Shift+Tab, Escape, Ctrl+letters / digits / punctuation, Alt+letter,
 * letters, é); a selection dragged (the drag gesture's signals, inside or
 * past the edges), clicks (1, 2 or 3 presses: none, a word, a line), the
 * middle click pasting the primary selection, the wheel (lines or pixels:
 * scrollback, arrows on the alternate screen); copy to the clipboard,
 * paste of the clipboard (line breaks, control characters, tabs, bracketed
 * or not); colours set (or NULL), cursor and highlight colours (or NULL),
 * the font (monospace of a size, NULL); the focus moved to the entry and
 * back; the window resized; a second program spawned while one runs (busy),
 * a missing program in a new terminal, Ctrl+D (the program exits 3),
 * watch_child() of another process, the terminal destroyed while its
 * program runs.
 * Compared after each step: what the terminal draws (checksum of its
 * pixels, its size), its measures, the title (and another property), the
 * signals (child-exited with its status, termprop-changed with its detail),
 * the spawn callbacks (error, pid given), the clipboard and the primary
 * selection, whether it has the focus; at the end of the round, the bytes
 * the programs read, in order (a byte read late is no difference).
 *
 * Build: EXTRA_CFLAGS=-Dvte_terminal_get_type=c_vte_terminal_get_type
 * (G_DECLARE_FINAL_TYPE hides it from the header renames)
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "terminal/term_widget.h"
#include "gtk_side.h"
#include <glib/gstdio.h>
#include <string.h>

GType c_vte_terminal_get_type(void);
GtkWidget* c_vte_terminal_new(void);
void c_vte_terminal_spawn_async(VteTerminal* terminal, VtePtyFlags pty_flags, const char* working_directory,
                                char** argv, char** envv, GSpawnFlags spawn_flags, GSpawnChildSetupFunc child_setup,
                                gpointer child_setup_data, GDestroyNotify child_setup_data_destroy, int timeout,
                                GCancellable* cancellable, VteTerminalSpawnAsyncCallback callback, gpointer user_data);
void c_vte_terminal_watch_child(VteTerminal* terminal, GPid pid);
void c_vte_terminal_set_colors(VteTerminal* terminal, const GdkRGBA* foreground, const GdkRGBA* background,
                               const GdkRGBA* palette, gsize palette_size);
void c_vte_terminal_set_color_cursor(VteTerminal* terminal, const GdkRGBA* cursor_background);
void c_vte_terminal_set_color_highlight(VteTerminal* terminal, const GdkRGBA* highlight_background);
void c_vte_terminal_set_font(VteTerminal* terminal, const PangoFontDescription* font_desc);
void c_vte_terminal_copy_clipboard_format(VteTerminal* terminal, VteFormat format);
void c_vte_terminal_paste_clipboard(VteTerminal* terminal);
void c_vte_terminal_feed(VteTerminal* terminal, const char* data, gssize length);
void c_vte_terminal_feed_child(VteTerminal* terminal, const char* text, gssize length);
const char* c_vte_terminal_get_termprop_string_by_id(VteTerminal* terminal, int prop, gsize* size);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define TERM(w) ((VteTerminal*)(w))

static GtkWidget* win;
static GtkWidget* term;
static GtkWidget* entry;
static GString* events;
static gchar* work;
static gchar* in_log;
static gchar* say_file;
static gint says;      /* titles asked, "said N" */
static gboolean gone;  /* the program ended: run again at the next step (or not) */

/* ---- Events ------------------------------------------------------------- */

static void on_exited(GtkWidget* t, gint status, gpointer data) {
    (void)t;
    (void)data;
    g_string_append_printf(events, "[exited %d]", status);
    gone = TRUE;
}

static void on_termprop(GtkWidget* t, const char* name, gpointer data) {
    (void)t;
    (void)data;
    g_string_append_printf(events, "[termprop %s]", name);
}

static void on_spawned(VteTerminal* t, GPid pid, GError* error, gpointer data) {
    g_string_append_printf(events, "[spawned %s %s %s]", (GtkWidget*)t == term ? "this" : "other",
                           pid != 0 ? "pid" : "nopid", error != NULL ? error->message : "ok");
    if (error == NULL) gone = FALSE;
    g_assert_true(GPOINTER_TO_INT(data) == 7);
}

static void on_setup_destroy(gpointer data) {
    g_string_append_printf(events, "[setup data freed %d]", GPOINTER_TO_INT(data));
}

/* ---- Clipboards --------------------------------------------------------- */

static gchar* read_result;
static gboolean read_done;

static void on_read(GObject* source, GAsyncResult* res, gpointer data) {
    (void)data;
    read_result = gdk_clipboard_read_text_finish(GDK_CLIPBOARD(source), res, NULL);
    read_done = TRUE;
}

static gchar* clipboard_text(GdkClipboard* cb) {
    read_done = FALSE;
    read_result = NULL;
    gdk_clipboard_read_text_async(cb, NULL, on_read, NULL);
    gint64 cap = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (!read_done && g_get_monotonic_time() < cap) g_main_context_iteration(NULL, FALSE);
    gchar* text = read_result != NULL ? g_strescape(read_result, NULL) : g_strdup("(none)");
    g_free(read_result);
    return text;
}

/* ---- State -------------------------------------------------------------- */

static gchar* file_text(const gchar* path) {
    gchar* text = NULL;
    g_file_get_contents(path, &text, NULL, NULL);
    if (text == NULL) return g_strdup("");
    g_strdelimit(text, "\n", ' ');
    return text;
}

static void state(GString* s) {
    if (term != NULL) {
        gchar* render = widget_dump_render(term);
        g_string_append(s, render);
        g_free(render);
        gint min = 0, nat = 0, minh = 0, nath = 0;
        gtk_widget_measure(term, GTK_ORIENTATION_HORIZONTAL, -1, &min, &nat, NULL, NULL);
        gtk_widget_measure(term, GTK_ORIENTATION_VERTICAL, -1, &minh, &nath, NULL, NULL);
        gsize size = 99;
        const char* title = CALL(vte_terminal_get_termprop_string_by_id)(TERM(term), VTE_PROPERTY_ID_XTERM_TITLE, &size);
        gsize other_size = 99;
        const char* other = CALL(vte_terminal_get_termprop_string_by_id)(TERM(term), 0, &other_size);
        g_string_append_printf(s, "\nmeasure %d %d %d %d title '%s' %" G_GSIZE_FORMAT " other %s %" G_GSIZE_FORMAT
                               " focus %d",
                               min, nat, minh, nath, title != NULL ? title : "(null)", size,
                               other != NULL ? other : "(null)", other_size, gtk_widget_has_focus(term));
    } else {
        g_string_append(s, "no terminal");
    }
    gchar* cb = clipboard_text(gtk_widget_get_clipboard(win));
    gchar* prim = clipboard_text(gtk_widget_get_primary_clipboard(win));
    g_string_append_printf(s, "\nclipboard '%s' primary '%s'\n%s", cb, prim, events->str);
    g_free(cb);
    g_free(prim);
    g_string_truncate(events, 0);
}

static gchar* settle_state(gpointer data) {
    (void)data;
    if (term == NULL) return g_strdup("-");
    gchar* render = widget_dump_render(term);
    gchar* in = file_text(in_log);
    gchar* out = g_strdup_printf("%s %s %p", render, in, (void*)gtk_window_get_focus(GTK_WINDOW(win)));
    g_free(render);
    g_free(in);
    return out;
}

/* Until the program has read n more bytes (want), its say shown (the title
 * "said N"), the program gone (exits); at most 5 s; then still */
static gint want_bytes, read_base;
static gboolean want_exit;

static gint bytes_read(void) {
    gchar* text = NULL;
    g_file_get_contents(in_log, &text, NULL, NULL);
    gint n = 0;
    for (const gchar* c = text; c != NULL && *c != '\0'; c++) n += *c == '\n';
    g_free(text);
    return n;
}

static gboolean exited_seen(void) {
    return strstr(events->str, "[exited") != NULL;
}

static void wait_ready(void) {
    gint64 cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    gchar* said = g_strdup_printf("said %d", says);
    while (g_get_monotonic_time() < cap) {
        gboolean ready = bytes_read() >= read_base + want_bytes && (!want_exit || exited_seen());
        if (ready && says > 0 && term != NULL) {
            const char* t = CALL(vte_terminal_get_termprop_string_by_id)(TERM(term), VTE_PROPERTY_ID_XTERM_TITLE, NULL);
            ready = g_strcmp0(t, said) == 0;
        }
        if (ready) break;
        gtk_side_wait(NULL, 10);
    }
    g_free(said);
    gtk_side_settle_for(win, 300);
    want_bytes = 0;
    want_exit = FALSE;
}

/* ---- The terminal ------------------------------------------------------- */

static void spawn(GtkWidget* t, const gchar* program) {
    gchar* prog = g_strconcat(work, program, NULL);
    gchar* argv[] = {prog, NULL};
    static const gchar* const CWDS[] = {NULL, "sub", "missing"};
    const gchar* rel = GTK_SIDE_SOME(CWDS);
    gchar* cwd = rel != NULL ? g_strconcat(work, rel, NULL) : NULL;
    gboolean destroy = gtk_side_pick(2);
    CALL(vte_terminal_spawn_async)(TERM(t), VTE_PTY_DEFAULT, cwd, argv, NULL, gtk_side_pick(2) ? G_SPAWN_SEARCH_PATH : 0,
                                   NULL, GINT_TO_POINTER(5), destroy ? on_setup_destroy : NULL, -1, NULL, on_spawned,
                                   GINT_TO_POINTER(7));
    g_free(cwd);
    g_free(prog);
}

static void new_terminal(gboolean run) {
    term = CALL(vte_terminal_new)();
    g_signal_connect(term, "child-exited", G_CALLBACK(on_exited), NULL);
    g_signal_connect(term, "termprop-changed::" VTE_TERMPROP_XTERM_TITLE, G_CALLBACK(on_termprop), NULL);
    gtk_widget_set_vexpand(term, TRUE);
    gtk_box_prepend(GTK_BOX(gtk_window_get_child(GTK_WINDOW(win))), term);
    says = 0;
    gone = FALSE;
    if (run) spawn(term, "bin/prog");
}

static GtkEventController* controller(GType type, guint button) {
    GListModel* ctrls = gtk_widget_observe_controllers(term);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls) && found == NULL; i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type) &&
            (button == 0 || gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button)) {
            found = GTK_EVENT_CONTROLLER(c);
        }
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return found;
}

static void key(const gchar* combo) {
    const gchar* args[] = {"key", "--clearmodifiers", combo, NULL};
    gtk_side_xdotool(NULL, args);
    gtk_side_wait(win, 60);
}

/* ---- Text --------------------------------------------------------------- */

static void append_some_text(GString* out) {
    switch (gtk_side_pick(14)) {
    case 0: g_string_append(out, "hello world "); break;
    case 1: g_string_append(out, "path/to-file_1.txt "); break;
    case 2: g_string_append(out, "\xe4\xb8\xad\xe6\x96\x87"); break;            /* wide */
    case 3: g_string_append(out, "e\xcc\x81 caf\xc3\xa9 \xc4\xad"); break;       /* combining, é, U+012D */
    case 4: g_string_append_printf(out, "\033[%dm", (gint)(gtk_side_pick(10))); break; /* attrs 0-9 */
    case 5: g_string_append_printf(out, "\033[38;5;%dm", (gint)gtk_side_pick(256)); break;
    case 6: g_string_append_printf(out, "\033[48;5;%dm", (gint)gtk_side_pick(256)); break;
    case 7: g_string_append_printf(out, "\033[38;2;%d;%d;%dm", (gint)gtk_side_pick(256), (gint)gtk_side_pick(256), 7); break;
    case 8: g_string_append_printf(out, "\033[4%dm\033[3%dm", (gint)gtk_side_pick(8), (gint)gtk_side_pick(10)); break;
    case 9: for (gint i = 0, n = 1 + gtk_side_pick(40); i < n; i++) g_string_append(out, "line\r\n"); break;
    case 10: g_string_append_printf(out, "\033[%d;%dH", 1 + (gint)gtk_side_pick(30), 1 + (gint)gtk_side_pick(90)); break;
    case 11: g_string_append(out, gtk_side_pick(2) ? "\033[2J" : "\033[K"); break;
    case 12: {
        static const gint MODES[] = {1, 2004, 1049, 25, 1004};
        g_string_append_printf(out, "\033[?%d%c", MODES[gtk_side_pick(5)], gtk_side_pick(2) ? 'h' : 'l');
        break;
    }
    default: g_string_append(out, "\t\x7fx\r\n"); break;
    }
}

/* ---- Steps -------------------------------------------------------------- */

static void step(GString* s) {
    read_base = bytes_read();
    if (term != NULL && gone && gtk_side_pick(3) != 0) {
        g_string_append(s, "run again; ");
        spawn(term, "bin/prog");
        wait_ready();
    }
    switch (gtk_side_pick(24)) {
    case 0:
    case 1: {
        if (term == NULL) break;
        GString* text = g_string_new(NULL);
        for (gint i = 0, n = 1 + gtk_side_pick(5); i < n; i++) append_some_text(text);
        gchar* shown = g_strescape(text->str, NULL);
        g_string_append_printf(s, "feed '%s'", shown);
        g_free(shown);
        CALL(vte_terminal_feed)(TERM(term), text->str, gtk_side_pick(4) == 0 ? (gssize)text->len : -1);
        g_string_free(text, TRUE);
        break;
    }
    case 2: {
        if (term == NULL) break;
        /* The program prints the say file on a BEL (then logs the BEL) */
        GString* say = g_string_new(NULL);
        for (gint i = 0, n = gtk_side_pick(4); i < n; i++) append_some_text(say);
        if (gtk_side_pick(4) == 0) g_string_append(say, "\a");
        if (gtk_side_pick(4) == 0) g_string_append(say, "\033[6n");
        /* (a title waited for only from a program running) */
        g_string_append_printf(say, "\033]0;said %d\a", gone ? says : ++says);
        g_file_set_contents(say_file, say->str, -1, NULL);
        gchar* shown = g_strescape(say->str, NULL);
        g_string_append_printf(s, "say '%s'", shown);
        g_free(shown);
        g_string_free(say, TRUE);
        CALL(vte_terminal_feed_child)(TERM(term), "\a", 1);
        want_bytes = gone ? 0 : 1;
        break;
    }
    case 3: {
        if (term == NULL) break;
        static const gchar* const TEXTS[] = {"abc", "x\r\ny", "\033[A", NULL, ""};
        const gchar* text = GTK_SIDE_SOME(TEXTS);
        gssize len = text != NULL && gtk_side_pick(2) ? (gssize)strlen(text) : -1;
        if (text != NULL && len > 1 && gtk_side_pick(2)) len--;
        g_string_append_printf(s, "feed_child %d %" G_GSSIZE_FORMAT, text != NULL ? (gint)strlen(text) : -1, len);
        CALL(vte_terminal_feed_child)(TERM(term), text, len);
        want_bytes = text != NULL && !gone ? (gint)(len < 0 ? strlen(text) : (gsize)len) : 0;
        break;
    }
    case 4:
    case 5:
    case 6: {
        if (term == NULL) break;
        static const gchar* const KEYS[] = {
            "Up", "shift+Down", "ctrl+Right", "alt+Left", "Home", "ctrl+shift+End", "F1", "shift+F3", "F5", "ctrl+F12",
            "Insert", "Delete", "Prior", "ctrl+Next", "shift+Prior", "shift+Next", "Return", "alt+Return",
            "BackSpace", "ctrl+BackSpace", "alt+BackSpace", "Tab", "shift+Tab", "Escape", "ctrl+a", "ctrl+z",
            "ctrl+2", "ctrl+3", "ctrl+8", "ctrl+bracketleft", "ctrl+slash", "ctrl+minus", "alt+x", "a", "Z",
            "eacute", "KP_Enter", "KP_Up", "F9", "alt+F11", "ctrl+alt+a"};
        const gchar* k = GTK_SIDE_SOME(KEYS);
        gtk_widget_grab_focus(term);
        gtk_side_wait(win, 20);
        g_string_append_printf(s, "key %s", k);
        key(k);
        break;
    }
    case 7: {
        if (term == NULL) break;
        GtkEventController* drag = controller(GTK_TYPE_GESTURE_DRAG, 0);
        gdouble w = gtk_widget_get_width(term), h = gtk_widget_get_height(term);
        gdouble x0 = gtk_side_pick(101) * w / 100, y0 = gtk_side_pick(101) * h / 100;
        gdouble dx = ((gint)gtk_side_pick(121) - 60) * w / 100, dy = ((gint)gtk_side_pick(121) - 60) * h / 100;
        g_string_append_printf(s, "drag %.0f,%.0f by %.0f,%.0f", x0, y0, dx, dy);
        g_signal_emit_by_name(drag, "drag-begin", x0, y0);
        if (gtk_side_pick(3)) g_signal_emit_by_name(drag, "drag-update", dx / 3, dy / 3);
        g_signal_emit_by_name(drag, "drag-update", dx, dy);
        if (gtk_side_pick(4) == 0) g_signal_emit_by_name(drag, "drag-update", dx, dy);
        g_signal_emit_by_name(drag, "drag-end", dx, dy);
        break;
    }
    case 8: {
        if (term == NULL) break;
        GtkEventController* click = controller(GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_PRIMARY);
        gint n = 1 + gtk_side_pick(3);
        gdouble x = gtk_side_pick(101) * gtk_widget_get_width(term) / 100.0;
        gdouble y = gtk_side_pick(101) * gtk_widget_get_height(term) / 100.0;
        g_string_append_printf(s, "click %d at %.0f,%.0f", n, x, y);
        g_signal_emit_by_name(click, "pressed", n, x, y);
        break;
    }
    case 9: {
        if (term == NULL) break;
        GtkEventController* middle = controller(GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_MIDDLE);
        if (gtk_side_pick(2)) gdk_clipboard_set_text(gtk_widget_get_primary_clipboard(win), "prim\r\nary");
        g_string_append(s, "middle click");
        g_signal_emit_by_name(middle, "pressed", 1, 5.0, 5.0);
        break;
    }
    case 10: {
        if (term == NULL) break;
        GtkEventController* wheel = controller(GTK_TYPE_EVENT_CONTROLLER_SCROLL, 0);
        static const gdouble DY[] = {-1, 1, -3, 2.5, 0.4, -0.4, -10, 10};
        gdouble dy = DY[gtk_side_pick(G_N_ELEMENTS(DY))];
        gboolean handled = FALSE;
        g_signal_emit_by_name(wheel, "scroll", 0.0, dy, &handled);
        g_string_append_printf(s, "wheel %.1f -> %d", dy, handled);
        break;
    }
    case 11:
        if (term == NULL) break;
        g_string_append(s, "copy");
        CALL(vte_terminal_copy_clipboard_format)(TERM(term), VTE_FORMAT_TEXT);
        break;
    case 12: {
        if (term == NULL) break;
        static const gchar* const PASTES[] = {"pasted", "a\r\nb\nc\rd", "x\033[201~y\tz\001", ""};
        const gchar* text = GTK_SIDE_SOME(PASTES);
        gdk_clipboard_set_text(gtk_widget_get_clipboard(win), text);
        g_string_append_printf(s, "paste %d", (gint)strlen(text));
        CALL(vte_terminal_paste_clipboard)(TERM(term));
        break;
    }
    case 13: {
        if (term == NULL) break;
        GdkRGBA fg = {0.9f, 0.8f, 0.1f, 1}, bg = {0.1f, 0.2f, 0.3f, 1}, pal[16];
        for (gint i = 0; i < 16; i++) pal[i] = (GdkRGBA){i / 16.0f, 1 - i / 16.0f, 0.5f, 1};
        gint which = gtk_side_pick(4);
        gsize n = gtk_side_pick(2) ? 16 : 8;
        g_string_append_printf(s, "colors %d %" G_GSIZE_FORMAT, which, n);
        CALL(vte_terminal_set_colors)(TERM(term), which & 1 ? &fg : NULL, which & 2 ? &bg : NULL,
                                      gtk_side_pick(3) ? pal : NULL, n);
        break;
    }
    case 14: {
        if (term == NULL) break;
        GdkRGBA c = {0.2f, 0.9f, 0.4f, 1}, h = {0.5f, 0.3f, 0.9f, 1};
        gboolean cur = gtk_side_pick(2), hl = gtk_side_pick(2);
        g_string_append_printf(s, "cursor %d highlight %d", cur, hl);
        CALL(vte_terminal_set_color_cursor)(TERM(term), cur ? &c : NULL);
        CALL(vte_terminal_set_color_highlight)(TERM(term), hl ? &h : NULL);
        break;
    }
    case 15: {
        if (term == NULL) break;
        gint size = 6 + gtk_side_pick(14);
        gboolean none = gtk_side_pick(5) == 0;
        g_string_append_printf(s, "font %d", none ? 0 : size);
        PangoFontDescription* font = pango_font_description_from_string("Monospace");
        pango_font_description_set_absolute_size(font, size * PANGO_SCALE);
        CALL(vte_terminal_set_font)(TERM(term), none ? NULL : font);
        pango_font_description_free(font);
        break;
    }
    case 16:
        if (term == NULL) break;
        if (gtk_widget_has_focus(term)) {
            g_string_append(s, "focus entry");
            gtk_widget_grab_focus(entry);
        } else {
            g_string_append(s, "focus terminal");
            gtk_widget_grab_focus(term);
        }
        break;
    case 17: {
        gint wd = 200 + gtk_side_pick(700), ht = gtk_side_pick(4) == 0 ? 60 : 150 + gtk_side_pick(500);
        g_string_append_printf(s, "size %dx%d", wd, ht);
        gtk_window_set_default_size(GTK_WINDOW(win), wd, ht);
        break;
    }
    case 18:
        if (term == NULL) break;
        g_string_append(s, "spawn again");
        spawn(term, gtk_side_pick(2) ? "bin/prog" : "no-such-program");
        break;
    case 19:
        if (term == NULL) break;
        g_string_append(s, "ctrl+d");
        CALL(vte_terminal_feed_child)(TERM(term), "\004", 1);
        want_exit = !gone;
        break;
    case 20: {
        if (term == NULL) break;
        /* Another process watched: child-exited with its status */
        gchar* argv[] = {"sh", "-c", gtk_side_pick(2) ? "exit 5" : "kill -9 $$", NULL};
        GPid pid = 0;
        if (g_spawn_async(NULL, argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_DO_NOT_REAP_CHILD, NULL, NULL, &pid, NULL)) {
            g_string_append(s, "watch");
            CALL(vte_terminal_watch_child)(TERM(term), pid);
            want_exit = TRUE;
        }
        break;
    }
    case 21: {
        /* A new terminal: the old one destroyed while its program runs */
        g_string_append(s, "new terminal");
        if (term != NULL) gtk_box_remove(GTK_BOX(gtk_window_get_child(GTK_WINDOW(win))), term);
        gint how = gtk_side_pick(4);
        new_terminal(how != 0);
        if (how == 1) {
            g_string_append(s, " (missing program)");
            spawn(term, "missing-program");
        }
        break;
    }
    default:
        /* Focus on the terminal (keys go there) */
        if (term == NULL) break;
        g_string_append(s, "focus");
        gtk_widget_grab_focus(term);
        break;
    }
    wait_ready();
}

static void write_script(const gchar* name, const gchar* text) {
    gchar* path = g_strconcat(work, name, NULL);
    g_file_set_contents(path, text, -1, NULL);
    g_chmod(path, 0755);
    g_free(path);
}

static void run(guint rounds) {
    /* (gtk_side_dir/side<n> is the side's output file) */
    gchar* mine = g_strdup_printf("work%d", gtk_side_me);
    gchar* tmp = g_build_filename(gtk_side_dir, mine, NULL);
    work = g_strconcat(tmp, "/", NULL);
    g_free(tmp);
    g_free(mine);
    gchar* bin = g_strconcat(work, "bin", NULL);
    g_mkdir_with_parents(bin, 0700);
    g_free(bin);
    gchar* sub = g_strconcat(work, "sub", NULL);
    g_mkdir_with_parents(sub, 0700);
    g_free(sub);
    in_log = g_strconcat(work, "in.log", NULL);
    say_file = g_strconcat(work, "say", NULL);
    setenv("IN_LOG", in_log, 1);
    setenv("SAY", say_file, 1);
    write_script("bin/prog", "#!/bin/sh\n"
                             "stty raw -echo 2>/dev/null\n"
                             "while :; do\n"
                             "  b=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \\n')\n"
                             "  [ -z \"$b\" ] && exit 0\n"
                             "  [ \"$b\" = 07 ] && cat \"$SAY\"\n"
                             "  echo \"$b\" >> \"$IN_LOG\"\n"
                             "  [ \"$b\" = 04 ] && exit 3\n"
                             "done\n");
    events = g_string_new(NULL);
    for (guint r = 0; r < rounds; r++) {
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 300 + gtk_side_pick(500), 150 + gtk_side_pick(400));
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        entry = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), entry);
        gtk_window_set_child(GTK_WINDOW(win), box);
        new_terminal(TRUE);
        gtk_window_present(GTK_WINDOW(win));
        gtk_widget_grab_focus(term);
        gtk_side_set_state(settle_state, NULL);
        gtk_side_wait(win, 50);
        wait_ready();
        GString* s = g_string_new(NULL);
        state(s);
        gchar* label = g_strdup_printf("round %u start", r);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 10 + gtk_side_pick(25);
        for (gint k = 0; k < steps; k++) {
            g_string_truncate(s, 0);
            step(s);
            g_string_append_c(s, '\n');
            state(s);
            label = g_strdup_printf("round %u step %d", r, k);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        /* What the programs read in the round, in order (a byte comes
         * when it comes: compared once all came, after a marker byte, ^\) */
        if (term != NULL && !gone) {
            CALL(vte_terminal_feed_child)(TERM(term), "\034", 1);
            gint64 cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
            gchar* got = NULL;
            while (g_get_monotonic_time() < cap) {
                g_free(got);
                got = NULL;
                g_file_get_contents(in_log, &got, NULL, NULL);
                if (got != NULL && g_str_has_suffix(got, "1c\n")) break;
                gtk_side_wait(NULL, 10);
            }
            g_free(got);
        } else {
            gtk_side_wait(NULL, 100);
        }
        gchar* in = file_text(in_log);
        g_string_printf(s, "read '%s'", in);
        g_free(in);
        label = g_strdup_printf("round %u read", r);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        term = NULL;
        gtk_side_wait(NULL, 30);
        g_string_truncate(events, 0);
        g_unlink(in_log);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "term_widget", run);
}

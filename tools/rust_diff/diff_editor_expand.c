/* Differential test of editor_expand (tools/rust_difftest.sh
 * src/editor/editor_expand.c), on the frame of gtk_side.h.
 *
 * Each round: an editor tab (a view on a buffer, in a window) with an
 * EditorModeState, on a C, Python or text file or without a path, in
 * Notepad, Vim (a real Vim engine), Emacs or Org-mode; random nested code
 * (brackets, strings, wide characters). Random steps: a cursor or a
 * selection placed (in Vim: Visual mode at times, Esc at times);
 * editor_expand_run() growing or shrinking count times; the keys of
 * editor_expand_claims_key() / editor_expand_handle_key() (Alt+Shift+arrows,
 * Ctrl+= / Ctrl+-, near misses, NULL tab or state); text typed; a pending
 * server answer delivered (random nested ranges, at times past the text or
 * a line's end, garbage, null, none) or dropped; the mode changed (a Vim
 * engine kept); the view destroyed (a new view after). code_intel_provides() (answering yes
 * or no at random), code_intel_request() (keeping the callback to answer
 * later, or refusing), code_intel_server_column(), code_intel_byte_index()
 * and editor_mode_message() are fakes (wrapped, still C) recording their
 * calls. Compared after each step: return values, the selection (offsets),
 * the Vim mode and visual range, the fakes' calls, the request params;
 * every message logged.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_provides -Wl,--wrap=code_intel_request
 *   -Wl,--wrap=code_intel_server_column -Wl,--wrap=code_intel_byte_index -Wl,--wrap=editor_mode_message"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_expand.h"
#include "code/code_intel.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "formats/json_view.h"
#include "vim/vim_engine.h"
#include "vim/vim_keys.h"
#include "gtk_side.h"

gboolean c_editor_expand_run(EditorTab* tab, gboolean grow, gint count);
gboolean c_editor_expand_claims_key(EditorTab* tab, guint keyval, GdkModifierType state);
gboolean c_editor_expand_handle_key(EditorTab* tab, guint keyval, GdkModifierType state);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gboolean provides;
static gboolean accept;

typedef struct {
    AppData* app;
    EditorTab* tab;
    CodeIntelResultFunc func;
    gpointer data;
    GDestroyNotify destroy;
} Pending;
/* The requests not answered yet: a later answer may come after a newer
 * request (the latest in pending, an older one in older) */
static Pending pending, older;

static void pending_drop(void) {
    if (older.destroy != NULL) older.destroy(older.data);
    memset(&older, 0, sizeof older);
    if (pending.destroy != NULL) pending.destroy(pending.data);
    memset(&pending, 0, sizeof pending);
}

gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider);
gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[provides %d %s -> %d]", when, provider, provides);
    return provides;
}

gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy);
gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy) {
    g_string_append_printf(events, "[request %d %s %s", when, provider, method);
    if (!accept) {
        g_string_append(events, " refused]");
        if (destroy != NULL) destroy(data);
        return 0;
    }
    gboolean utf8 = gtk_side_pick(2);
    gchar* p = params(app, tab, "/canon/file.c", utf8, data);
    g_string_append_printf(events, " utf8 %d params %s]", utf8, p ? p : "(null)");
    g_free(p);
    if (older.destroy != NULL) older.destroy(older.data);
    older = pending;
    pending = (Pending){app, tab, func, data, destroy};
    return 7;
}

gint __wrap_code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8);
gint __wrap_code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8) {
    (void)app;
    g_string_append_printf(events, "[column %s %d %d %d]", path, line, index, utf8);
    return index + (utf8 ? 0 : 1);
}

gint __wrap_code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8);
gint __wrap_code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8) {
    (void)app;
    g_string_append_printf(events, "[index %s %d %d %d]", path ? path : "(null)", line, column, utf8);
    return column - (utf8 ? 0 : 1);
}

void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg);
void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg) {
    (void)tab;
    g_string_append_printf(events, "[message %s]", msg);
}

static const gchar* const PATHS[] = {"/p/main.c", "/p/tool.py", "/p/notes.txt", NULL};
static const gchar* const LINES[] = {"int f(int a, int b) {", "    return g(a, (b + 1) * 2);", "}", "x = [1, (2, 3), \"s t\"]",
                                     "call(\"wide ＷＩＤＥ\", {k: v})", "", "  if (x) { y(); }", "plain words here"};

static gboolean no_host(gpointer data) {
    (void)data;
    return FALSE;
}

static void place_random(EditorTab* t, GString* s) {
    gint n = gtk_text_buffer_get_char_count(t->buffer);
    gint a = gtk_side_pick(n + 1), b = gtk_side_pick(4) == 0 ? gtk_side_pick(n + 1) : a;
    GtkTextIter ia, ib;
    gtk_text_buffer_get_iter_at_offset(t->buffer, &ia, a);
    gtk_text_buffer_get_iter_at_offset(t->buffer, &ib, b);
    EditorModeState* st = t->mode_state;
    if (t->mode == EDITOR_MODE_VIM && st->vim != NULL) {
        vim_engine_feed(st->vim, VIM_KEY_ESC);
        gtk_text_buffer_place_cursor(t->buffer, &ia);
        if (a != b) {
            vim_engine_select(st->vim, &ia, &ib);
        }
    } else {
        gtk_text_buffer_select_range(t->buffer, &ia, &ib);
    }
    g_string_append_printf(s, " place %d %d", a, b);
}

static void tab_state(EditorTab* t, GString* s) {
    GtkTextIter a, b;
    gtk_text_buffer_get_selection_bounds(t->buffer, &a, &b);
    GtkTextIter ins;
    gtk_text_buffer_get_iter_at_mark(t->buffer, &ins, gtk_text_buffer_get_insert(t->buffer));
    g_string_append_printf(s, " sel %d-%d ins %d", gtk_text_iter_get_offset(&a), gtk_text_iter_get_offset(&b),
                           gtk_text_iter_get_offset(&ins));
    EditorModeState* st = t->mode_state;
    if (st != NULL && st->vim != NULL) {
        GtkTextIter vs, ve;
        gboolean vis = vim_engine_visual_range(st->vim, &vs, &ve);
        g_string_append_printf(s, " vim mode %d visual %d", vim_engine_mode(st->vim), vis);
        if (vis) g_string_append_printf(s, " %d-%d", gtk_text_iter_get_offset(&vs), gtk_text_iter_get_offset(&ve));
    }
}

static const gchar* const ANSWERS[] = {
    "[{\"range\":{\"start\":{\"line\":0,\"character\":3},\"end\":{\"line\":0,\"character\":3}}}]",
    "null",
    "[]",
    "{\"x\":1}",
};

/* A server position: mostly in the text, at times past a line's end, before
 * its start or past the last line */
static void position(GString* a, EditorTab* t) {
    gint lines = gtk_text_buffer_get_line_count(t->buffer);
    gint line = gtk_side_pick(8) == 0 ? lines + gtk_side_pick(3) : gtk_side_pick(lines);
    gint ch = gtk_side_pick(8) == 0 ? gtk_side_pick(60) - 5 : gtk_side_pick(30);
    g_string_append_printf(a, "{\"line\":%d,\"character\":%d}", line, ch);
}

/* A random answer: nested ranges (a chain of parents), or a fixed one */
static gchar* answer_new(EditorTab* t) {
    if (gtk_side_pick(5) == 0) return g_strdup(GTK_SIDE_SOME(ANSWERS));
    GString* a = g_string_new("[");
    gint chain = 1 + gtk_side_pick(4);
    for (gint i = 0; i < chain; i++) {
        if (i > 0) g_string_append(a, ",\"parent\":");
        g_string_append(a, "{\"range\":{\"start\":");
        position(a, t);
        g_string_append(a, ",\"end\":");
        position(a, t);
        g_string_append(a, "}");
    }
    for (gint i = 0; i < chain; i++) g_string_append(a, "}");
    g_string_append(a, "]");
    return g_string_free(a, FALSE);
}

/* A view on the tab's buffer, in a window */
static GtkWidget* view_new(EditorTab* t) {
    t->view = gtk_text_view_new_with_buffer(t->buffer);
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), t->view);
    gtk_widget_set_size_request(sw, 400, 200);
    GtkWidget* win = gtk_window_new();
    gtk_window_set_child(GTK_WINDOW(win), sw);
    gtk_window_present(GTK_WINDOW(win));
    return win;
}

static GdkModifierType pick_mod(void) {
    static const GdkModifierType M[] = {GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_SHIFT_MASK};
    return M[gtk_side_pick(3)];
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    static const VimHost host = {0};
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        EditorTab* t = g_new0(EditorTab, 1);
        EditorModeState* st = g_new0(EditorModeState, 1);
        t->app = app;
        t->path = g_strdup(GTK_SIDE_SOME(PATHS));
        t->name = g_strdup(t->path ? strrchr(t->path, '/') + 1 : "*scratch*");
        t->buffer = gtk_text_buffer_new(NULL);
        GString* text = g_string_new(NULL);
        gint lines = 1 + gtk_side_pick(6);
        for (gint i = 0; i < lines; i++) {
            g_string_append(text, GTK_SIDE_SOME(LINES));
            if (i + 1 < lines || gtk_side_pick(2)) g_string_append_c(text, '\n');
        }
        gtk_text_buffer_set_text(t->buffer, text->str, -1);
        g_string_free(text, TRUE);
        GtkWidget* win = view_new(t);
        t->mode = gtk_side_pick(4);
        t->mode_state = st;
        st->tab = t;
        if (t->mode == EDITOR_MODE_VIM) st->vim = vim_engine_new(t->buffer, &host, t);
        provides = gtk_side_pick(4) > 0;
        accept = gtk_side_pick(4) > 0;
        (void)no_host;
        gint steps = 6 + gtk_side_pick(20);
        GString* s = g_string_new(NULL);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(14);
            if (what == 13) what = 2;
            if (pending.func != NULL) {
                /* Answers often; at times an edit or another place first
                 * (the answer stale), then a newer request */
                static const gint NEXT[] = {7, 7, 6, 0, 2, -1, -1, -1};
                gint next = NEXT[gtk_side_pick(G_N_ELEMENTS(NEXT))];
                if (next >= 0) what = next;
            }
            if (pending.func == NULL && what >= 7 && what <= 10 && gtk_side_pick(4) > 0) what = 2 + gtk_side_pick(3);
            g_string_append_printf(s, "mode %d step %d:", t->mode, what);
            switch (what) {
            case 0:
            case 1:
                place_random(t, s);
                break;
            case 2:
            case 3:
            case 4: {
                if (gtk_side_pick(6) == 0) provides = !provides;
                if (gtk_side_pick(6) == 0) accept = !accept;
                gboolean grow = gtk_side_pick(3) > 0;
                gint count = gtk_side_pick(4) - 1;
                gboolean r = CALL(editor_expand_run)(gtk_side_pick(15) == 0 ? NULL : t, grow, count);
                g_string_append_printf(s, " run grow %d count %d -> %d", grow, count, r);
                break;
            }
            case 5: {
                static const guint KEYS[] = {GDK_KEY_Left, GDK_KEY_Right, GDK_KEY_equal, GDK_KEY_minus, GDK_KEY_Up, GDK_KEY_a};
                static const GdkModifierType MODS[] = {GDK_ALT_MASK | GDK_SHIFT_MASK, GDK_CONTROL_MASK,
                                                       GDK_CONTROL_MASK | GDK_SHIFT_MASK, GDK_ALT_MASK, 0,
                                                       GDK_CONTROL_MASK | GDK_ALT_MASK | GDK_SHIFT_MASK};
                guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                if (gtk_side_pick(3) > 0) {
                    /* Mostly the keys of a mode */
                    gboolean emacs = gtk_side_pick(2);
                    key = emacs ? (gtk_side_pick(2) ? GDK_KEY_equal : GDK_KEY_minus)
                                : (gtk_side_pick(2) ? GDK_KEY_Right : GDK_KEY_Left);
                    mods = emacs ? GDK_CONTROL_MASK : GDK_ALT_MASK | GDK_SHIFT_MASK;
                    if (gtk_side_pick(4) == 0) mods |= pick_mod();
                }
                gint null = gtk_side_pick(8);
                gpointer keep = t->mode_state;
                if (null == 1) t->mode_state = NULL;
                gboolean claims = CALL(editor_expand_claims_key)(null == 0 ? NULL : t, key, mods);
                gboolean handled = CALL(editor_expand_handle_key)(null == 0 ? NULL : t, key, mods);
                t->mode_state = keep;
                g_string_append_printf(s, " key %x %x null %d claims %d handled %d", key, mods, null, claims, handled);
                break;
            }
            case 6: {
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(t->buffer, &it, gtk_side_pick(gtk_text_buffer_get_char_count(t->buffer) + 1));
                gtk_text_buffer_insert(t->buffer, &it, gtk_side_pick(2) ? "z" : "(q)", -1);
                g_string_append(s, " typed");
                break;
            }
            case 7:
            case 8:
            case 9:
            case 10:
                if (pending.func != NULL) {
                    gchar* answer = gtk_side_pick(8) == 0 ? NULL : answer_new(t);
                    JsonValue* v = answer ? json_value_parse(answer, strlen(answer), NULL) : NULL;
                    Pending p = pending;
                    if (older.func != NULL && gtk_side_pick(2)) {
                        /* The older one answers (after the newer request) */
                        p = older;
                        memset(&older, 0, sizeof older);
                        g_string_append(s, " older");
                    } else {
                        pending = older;
                        memset(&older, 0, sizeof older);
                    }
                    p.func(p.app, p.tab, v, gtk_side_pick(2), p.data);
                    if (p.destroy) p.destroy(p.data);
                    if (v) json_value_free(v);
                    g_string_append_printf(s, " answered %s", answer ? answer : "(none)");
                    g_free(answer);
                } else {
                    g_string_append(s, " nothing pending");
                }
                break;
            case 11:
                if (gtk_side_pick(2)) {
                    /* Another mode (a Vim engine kept) */
                    t->mode = gtk_side_pick(4);
                    if (t->mode == EDITOR_MODE_VIM && st->vim == NULL) st->vim = vim_engine_new(t->buffer, &host, t);
                    g_string_append(s, " mode changed");
                    break;
                }
                pending_drop();
                g_string_append(s, " dropped");
                break;
            default:
                /* The view destroyed (its expand state with it), a new one */
                gtk_window_destroy(GTK_WINDOW(win));
                while (g_main_context_iteration(NULL, FALSE)) {
                }
                win = view_new(t);
                g_string_append(s, " new view");
                break;
            }
            tab_state(t, s);
            g_string_append_printf(s, " %s", events->str);
            g_string_truncate(events, 0);
            gchar* l = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(l, s->str);
            g_free(l);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        pending_drop();
        if (st->vim != NULL) vim_engine_free(st->vim);
        gtk_window_destroy(GTK_WINDOW(win));
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        g_object_unref(t->buffer);
        g_free(t->path);
        g_free(t->name);
        g_free(t);
        g_free(st);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_expand", run);
}

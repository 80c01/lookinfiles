/* Differential test of code_highlight: the C of HEAD (c_ prefix) and the
 * Rust port, side by side on the same random sequences.
 *
 * A tab (text view) of a C, Python or text file with random text where
 * words repeat (whole and inside others, accents); attached or not. The
 * language server is a fake: code_intel_provides() (on, off),
 * code_intel_request() (the parameters built and recorded; refused, or
 * kept and answered at a later step with a failure, null, [] or ranges,
 * some out of the buffer or empty; an older one sometimes answered after
 * a newer one), code_intel_cancel() (the answer kept or not),
 * code_intel_byte_index() (columns moved, snapped to a character's start
 * as the real one gives) and code_intel_server_column() wrapped. Steps
 * (mostly an answer or a new lookup):
 * the cursor moved (in a word, between words, a selection; the 250 ms
 * timer waited out or not), text inserted or deleted, an answer, the
 * server switched, the view of another split moving the cursor
 * (view_passive), attach again, detach, the view destroyed. Compared
 * after each step: the ranges of the occurrence tag, the calls of the
 * fakes.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_provides -Wl,--wrap=code_intel_request
 *   -Wl,--wrap=code_intel_cancel -Wl,--wrap=code_intel_byte_index
 *   -Wl,--wrap=code_intel_server_column"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_highlight.h"
#include "code/code_intel.h"
#include "formats/json_view.h"
#include "gtk_side.h"

void c_code_highlight_attach(AppData* app, EditorTab* tab);
void c_code_highlight_detach(EditorTab* tab);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gboolean provides_on, request_on;
static CodeIntelResultFunc pending_func;
static gpointer pending_data;
static GDestroyNotify pending_destroy;
static EditorTab* pending_tab;
static gint64 next_id;
static gint byte_shift;

gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider);
gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[provides %d %s: %d]", when, provider, provides_on);
    return provides_on;
}

/* An older request still answered after a newer one (a server slow on it) */
static CodeIntelResultFunc stale_func;
static gpointer stale_data;
static GDestroyNotify stale_destroy;

static void drop_stale(void) {
    if (stale_func != NULL && stale_destroy != NULL) stale_destroy(stale_data);
    stale_func = NULL;
}

static void drop_pending(void) {
    if (pending_func != NULL && pending_destroy != NULL) pending_destroy(pending_data);
    pending_func = NULL;
}

gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy);
gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy) {
    gboolean utf8 = gtk_side_pick(2);
    gchar* json = params(app, tab, tab->path, utf8, data);
    g_string_append_printf(events, "[request %d %s %s utf8 %d: %s; on %d]", when, provider, method, utf8,
                           json != NULL ? json : "(null)", request_on);
    if (json == NULL || !request_on) {
        g_free(json);
        if (destroy != NULL) destroy(data);
        return 0;
    }
    g_free(json);
    if (pending_func != NULL && gtk_side_pick(4) != 0) { /* kept, answered later */
        drop_stale();
        stale_func = pending_func;
        stale_data = pending_data;
        stale_destroy = pending_destroy;
        pending_func = NULL;
    }
    drop_pending(); /* else answered no more */
    pending_func = func;
    pending_data = data;
    pending_destroy = destroy;
    pending_tab = tab;
    return ++next_id;
}

void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id);
void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[cancel %s]", req_id == next_id ? "last" : "older");
    if (req_id == next_id && gtk_side_pick(3) == 0) drop_pending(); /* else it answers all the same */
}

gint __wrap_code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8);
static GtkTextBuffer* the_buffer;

/* The column moved by byte_shift, snapped back to a character's start on
 * the line (code_intel_byte_index() gives one; a byte inside a character
 * aborts GTK) */
gint __wrap_code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8) {
    (void)app;
    (void)path;
    (void)utf8;
    gint b = column + byte_shift;
    if (the_buffer == NULL || line < 0 || line >= gtk_text_buffer_get_line_count(the_buffer) || b <= 0) return b;
    GtkTextIter s, e;
    gtk_text_buffer_get_iter_at_line(the_buffer, &s, line);
    e = s;
    if (!gtk_text_iter_ends_line(&e)) gtk_text_iter_forward_to_line_end(&e);
    gchar* text = gtk_text_iter_get_slice(&s, &e);
    gint len = (gint)strlen(text);
    while (b > 0 && b < len && ((guchar)text[b] & 0xC0) == 0x80) b--;
    g_free(text);
    return b;
}

gint __wrap_code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8);
gint __wrap_code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8) {
    (void)app;
    (void)path;
    return index * 3 + line + (utf8 ? 100 : 0);
}

typedef struct {
    GtkWidget* win;
    AppData* app;
    EditorTab* tab;
} World;

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new("occurrences:");
    GtkTextBuffer* buf = w->tab->buffer;
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), "code-occurrence");
    if (tag != NULL) {
        GtkTextIter it;
        gtk_text_buffer_get_start_iter(buf, &it);
        if (gtk_text_iter_starts_tag(&it, tag)) g_string_append_printf(s, " [%d", gtk_text_iter_get_offset(&it));
        while (gtk_text_iter_forward_to_tag_toggle(&it, tag)) {
            if (gtk_text_iter_starts_tag(&it, tag)) g_string_append_printf(s, " [%d", gtk_text_iter_get_offset(&it));
            else g_string_append_printf(s, " %d]", gtk_text_iter_get_offset(&it));
        }
    } else {
        g_string_append(s, " no tag");
    }
    g_string_append_printf(s, " pending %d\n", pending_func != NULL);
    return g_string_free(s, FALSE);
}

static const gchar* const TEXTS[] = {
    "int count = 0;\ncount++;\nint counter = count + recount;\n/* count */ count_x count\n",
    "def run(x):\n    return run(x) + x\nrunner = run\n",
    "é é_é éé\né\n",
    "a a a\n\na\n",
    "",
    "int count = 0;\ncount++;\nint counter = count + recount;\n/* count */ count_x count\n",
    "def run(x):\n    return run(x) + x\nrunner = run\n",
    "x count\ncount", /* no newline at the end */
};
static const gchar* const INSERTS[] = {"count", " ", "x", "\n", "é", "count count"};
static const gchar* const NAMES[] = {"main.c", "main.c", "tool.py", "notes.txt", "main.c", "tool.py", "main.c", "lib.h"};

static gboolean is_word_char(gunichar c, gpointer data) {
    (void)data;
    return g_unichar_isalnum(c) || c == '_';
}

static void move_cursor(EditorTab* tab, GString* s) {
    GtkTextIter it, other;
    gint lines = gtk_text_buffer_get_line_count(tab->buffer);
    gtk_text_buffer_get_iter_at_line(tab->buffer, &it, gtk_side_pick(lines));
    gint chars = gtk_text_iter_get_chars_in_line(&it);
    gtk_text_iter_set_line_offset(&it, chars > 0 ? gtk_side_pick(chars) : 0);
    if (gtk_side_pick(6) != 0 && !is_word_char(gtk_text_iter_get_char(&it), NULL)) {
        if (!gtk_text_iter_forward_find_char(&it, is_word_char, NULL, NULL)) gtk_text_buffer_get_start_iter(tab->buffer, &it);
    }
    other = it;
    if (gtk_side_pick(6) == 0) gtk_text_iter_forward_chars(&other, 1 + gtk_side_pick(4));
    gtk_text_buffer_select_range(tab->buffer, &it, &other);
    g_string_append_printf(s, "cursor %d-%d", gtk_text_iter_get_offset(&it), gtk_text_iter_get_offset(&other));
}

static gchar* answer_json(void) {
    gint what = gtk_side_pick(7);
    if (what == 0) return g_strdup("{\"bad\":1}"); /* a failure: neither array nor null */
    if (what == 1) return g_strdup("null");
    if (what == 2) return g_strdup("[]");
    GString* j = g_string_new("[");
    gint n = 1 + gtk_side_pick(4);
    for (gint i = 0; i < n; i++) {
        if (i > 0) g_string_append_c(j, ',');
        gint l = gtk_side_pick(6) - (gtk_side_pick(12) == 0 ? 1 : 0), c = gtk_side_pick(12);
        gint el = gtk_side_pick(4) == 0 ? l + 1 : l, ec = gtk_side_pick(3) == 0 ? c : c + gtk_side_pick(8) - 2;
        g_string_append_printf(j, "{\"range\":{\"start\":{\"line\":%d,\"character\":%d},\"end\":{\"line\":%d,"
                                  "\"character\":%d}},\"kind\":%d}",
                               l, c, el, ec, 1 + gtk_side_pick(3));
    }
    g_string_append_c(j, ']');
    return g_string_free(j, FALSE);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        EditorTab* tab = w.tab = g_new0(EditorTab, 1);
        const gchar* name = GTK_SIDE_SOME(NAMES);
        tab->name = g_strdup(name);
        tab->path = g_strdup_printf("/p/%s", name);
        tab->buffer = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_text(tab->buffer, GTK_SIDE_SOME(TEXTS), -1);
        the_buffer = tab->buffer;
        tab->view = gtk_text_view_new_with_buffer(tab->buffer);
        g_object_ref_sink(tab->view);
        app->editors = g_list_append(NULL, tab);
        w.win = gtk_window_new();
        gtk_window_set_child(GTK_WINDOW(w.win), tab->view);
        gtk_window_present(GTK_WINDOW(w.win));
        provides_on = gtk_side_pick(8) != 0;
        request_on = gtk_side_pick(8) != 0;
        pending_func = NULL;
        gboolean view_gone = FALSE;
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "%s, %d chars: ", name, gtk_text_buffer_get_char_count(tab->buffer));
        g_string_truncate(events, 0);
        if (gtk_side_pick(8) != 0) {
            CALL(code_highlight_attach)(gtk_side_pick(10) == 0 ? NULL : app, tab);
            g_string_append(s, "attached; ");
        }
        gint steps = 3 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = view_gone ? 9 : gtk_side_pick(11);
            gint bias = gtk_side_pick(3);
            if ((pending_func != NULL || stale_func != NULL) && bias == 0) what = 4; /* answered */
            else if (!view_gone && bias == 1) what = 0; /* a new lookup, maybe before the answer */
            if (what == 4 && pending_func == NULL && stale_func == NULL) what = 0;
            switch (what) {
            case 0: case 1: case 2:
                move_cursor(tab, s);
                if (gtk_side_pick(4) != 0) {
                    gtk_side_wait(w.win, 330); /* the timer */
                    g_string_append(s, " waited");
                }
                break;
            case 3: {
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(tab->buffer, &it, gtk_side_pick(gtk_text_buffer_get_char_count(tab->buffer) + 1));
                if (gtk_side_pick(2)) {
                    const gchar* t = GTK_SIDE_SOME(INSERTS);
                    gtk_text_buffer_insert(tab->buffer, &it, t, -1);
                    g_string_append_printf(s, "insert '%s'", t);
                } else {
                    GtkTextIter e = it;
                    gtk_text_iter_forward_chars(&e, 1 + gtk_side_pick(3));
                    gtk_text_buffer_delete(tab->buffer, &it, &e);
                    g_string_append(s, "delete");
                }
                if (gtk_side_pick(2)) gtk_side_wait(w.win, 330);
                break;
            }
            case 4: {
                if (stale_func != NULL && gtk_side_pick(2) == 0) { /* the older one: its view's latest is not it */
                    CodeIntelResultFunc f = stale_func;
                    stale_func = NULL;
                    JsonValue* v = json_value_parse("[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":2}}}]", strlen("[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":2}}}]"), NULL);
                    g_string_append(s, "stale answer");
                    if (g_list_find(app->editors, pending_tab) != NULL) f(app, pending_tab, v, TRUE, stale_data);
                    if (stale_destroy != NULL) stale_destroy(stale_data);
                    json_value_free(v);
                    break;
                }
                CodeIntelResultFunc f = pending_func;
                pending_func = NULL;
                if (f == NULL) {
                    g_string_append(s, "nothing to answer");
                    break;
                }
                byte_shift = gtk_side_pick(4) == 0 ? gtk_side_pick(3) - 1 : 0;
                gchar* json = answer_json();
                JsonValue* v = json_value_parse(json, strlen(json), NULL);
                gboolean utf8 = gtk_side_pick(2);
                g_string_append_printf(s, "answer %s shift %d utf8 %d", json, byte_shift, utf8);
                /* code_intel answers only an open tab */
                if (g_list_find(app->editors, pending_tab) != NULL) f(app, pending_tab, v, utf8, pending_data);
                if (pending_destroy != NULL) pending_destroy(pending_data);
                json_value_free(v);
                g_free(json);
                break;
            }
            case 5:
                provides_on = gtk_side_pick(4) != 0;
                request_on = gtk_side_pick(4) != 0;
                g_string_append_printf(s, "server %d %d", provides_on, request_on);
                break;
            case 6: {
                tab->view_passive = TRUE;
                move_cursor(tab, s);
                tab->view_passive = FALSE;
                g_string_append(s, " (passive)");
                gtk_side_wait(w.win, 330);
                break;
            }
            case 7:
                if (gtk_side_pick(2)) {
                    CALL(code_highlight_attach)(app, tab);
                    g_string_append(s, "attach");
                } else {
                    CALL(code_highlight_detach)(gtk_side_pick(10) == 0 ? NULL : tab);
                    g_string_append(s, "detach");
                }
                break;
            case 8:
                if (gtk_side_pick(3) == 0) {
                    g_string_append(s, "view destroyed");
                    gtk_window_set_child(GTK_WINDOW(w.win), NULL);
                    gtk_widget_unparent(tab->view);
                    g_object_run_dispose(G_OBJECT(tab->view));
                    view_gone = TRUE;
                } else {
                    g_string_append(s, "idle");
                    gtk_side_wait(w.win, 330);
                }
                break;
            default:
                g_string_append(s, "idle");
                gtk_side_wait(w.win, 50);
                break;
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_append_printf(s, "events %s\n", events->str);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        if (!view_gone) CALL(code_highlight_detach)(tab);
        drop_pending();
        drop_stale();
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        g_list_free(app->editors);
        g_object_unref(tab->view);
        g_object_unref(tab->buffer);
        the_buffer = NULL;
        g_free(tab->path);
        g_free(tab->name);
        g_free(tab);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_highlight", run);
}

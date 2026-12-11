/* Differential test of editor_fold (tools/rust_difftest.sh
 * src/editor/editor_fold.c), on the frame of gtk_side.h (clicks through
 * XTest with xdotool).
 *
 * Each round: one editor tab, at times a second view of the same buffer
 * (a split), each a text view with a live gutter (the real diff_gutter)
 * and an EditorModeState, in Notepad, Vim, Emacs or Org-mode, on a C,
 * Python, LaTeX, BibTeX (.bib, .BIB) or text file; random nested code
 * (braces, indentation, blank lines), or well nested code; a tab of
 * another buffer first in app->editors. editor_fold_attach() then the
 * main loop until the ranges are read.
 *
 * Random steps:
 * - editor_fold_run() of every action, one to three in a row (NULL tab
 *   too, the cursor at times moved first);
 * - the keys of editor_fold_claims_key() / editor_fold_handle_key():
 *   single keys (Ctrl+Shift+[ ], Ctrl+K chords, C-c @ sequences with C-g
 *   and misses, modifiers alone, Ctrl+Q; NULL state) and whole sequences
 *   (C-c or the LaTeX prefix, @, a hideshow key; Ctrl+K then a key;
 *   Notepad keys), mostly those of the tab's mode; one to ten in a row;
 * - editor_fold_emacs_prefix();
 * - the cursor moved: line by line across a fold, walks of a few lines,
 *   or anywhere;
 * - text typed or deleted: inside a fold too, with line breaks, often at
 *   a fold's edges, deletions up to an edge, lines joined; at times a command at once
 *   (on the ranges as the edit moved them); one to three in a row (the
 *   cursor and the hidden runs logged after each), then at times the
 *   ranges read again;
 * - a click in the fold column of a line;
 * - the server: code_intel_provides() answering yes or no,
 *   code_intel_request() keeping the callback or refusing; the callback
 *   answered later with ranges, garbage, null, overlapping ranges or
 *   nothing, at times for the text before an edit, as the built-in scan
 *   starts (g_task_run_in_thread() wrapped) or just before the wait for
 *   the server ends; code_intel_cancel() recorded (fakes, wrapped, still
 *   C; they log the path of the tab they get);
 * - editor_fold_release() of the split view;
 * - editor_mode_message() a fake recording.
 * Compared after each step: the return values, the ranges of every
 * invisible tag, the cursor, the gutter rendered, the prefix and chord
 * state, the fakes' calls; every message logged.
 *
 * Build: EXTRA_CFLAGS="-Deditor_fold_claims_key=c_editor_fold_claims_key
 *   -Deditor_fold_handle_key=c_editor_fold_handle_key" (declared in
 *   editor_modes_private.h) EXTRA_LDFLAGS="-Wl,--wrap=code_intel_provides
 *   -Wl,--wrap=code_intel_request -Wl,--wrap=code_intel_cancel
 *   -Wl,--wrap=editor_mode_message -Wl,--wrap=g_task_run_in_thread"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_fold.h"
#include "code/code_intel.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "formats/json_view.h"
#include "widgets/diff_gutter.h"
#include "gtk_side.h"
#include "widget_dump.h"

void c_editor_fold_attach(AppData* app, EditorTab* tab);
void c_editor_fold_release(EditorTab* tab);
gboolean c_editor_fold_run(EditorTab* tab, EditorFoldAction action);
void c_editor_fold_emacs_prefix(EditorTab* tab);
gboolean c_editor_fold_claims_key(EditorTab* tab, guint keyval, GdkModifierType state);
gboolean c_editor_fold_handle_key(EditorTab* tab, guint keyval, GdkModifierType state);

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
static Pending pending;
static gint64 pending_at;     /* when the request was made */
static gboolean requested;    /* a request kept */
static gboolean scan_started; /* g_task_run_in_thread() called */

void __real_g_task_run_in_thread(GTask* task, GTaskThreadFunc func);
void __wrap_g_task_run_in_thread(GTask* task, GTaskThreadFunc func);
void __wrap_g_task_run_in_thread(GTask* task, GTaskThreadFunc func) {
    scan_started = TRUE;
    __real_g_task_run_in_thread(task, func);
}

static void pending_drop(void) {
    if (pending.destroy != NULL) pending.destroy(pending.data);
    memset(&pending, 0, sizeof pending);
}

gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider);
gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider) {
    (void)app;
    g_string_append_printf(events, "[provides %s %d %s -> %d]", tab ? tab->path : "(null)", when, provider, provides);
    return provides;
}

gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy);
gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy) {
    g_string_append_printf(events, "[request %s %d %s %s", tab ? tab->path : "(null)", when, provider, method);
    if (!accept) {
        g_string_append(events, " refused]");
        if (destroy != NULL) destroy(data);
        return 0;
    }
    gchar* p = params(app, tab, "/canon/file.c", TRUE, data);
    g_string_append_printf(events, " params %s]", p ? p : "(null)");
    g_free(p);
    pending_drop();
    pending = (Pending){app, tab, func, data, destroy};
    pending_at = g_get_monotonic_time();
    requested = TRUE;
    return 9;
}

void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 id);
void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 id) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[cancel %" G_GINT64_FORMAT "]", id);
}

void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg);
void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg) {
    (void)tab;
    g_string_append_printf(events, "[message %s]", msg);
}

static const gchar* const PATHS[] = {"/p/main.c",    "/p/tool.py", "/p/doc.tex", "/p/refs.bib",
                                     "/p/notes.txt", "/p/a.TEX",   "/p/REFS.BIB"};
static const gchar* const LINES[] = {"int f(void) {", "    if (x) {", "        y();", "    }", "}", "", "def g():",
                                     "    return 1", "\\begin{itemize}", "\\end{itemize}", "  ＷＩＤＥ", "x = [", "]"};

/* Well nested code: ranges inside ranges, a last one up to the end */
static const gchar* const TEMPLATES[] = {
    "int f(void) {\n    if (x) {\n        y();\n        y();\n    }\n    z();\n}\nint g(void) {\n    if (x) {\n"
    "        y();\n    }\n}\nw();",
    "def g():\n    if x:\n        y()\n        y()\n    z()\n\ndef h():\n    if x:\n        y()\n    z()",
    "\\begin{itemize}\n\\begin{itemize}\n  ＷＩＤＥ\n\\end{itemize}\n  x\n\\end{itemize}\nx = [\n  1,\n  2\n]",
};

typedef struct {
    EditorTab tab;
    EditorModeState st;
    GtkWidget* win;
} View;

static AppData* app;
static View views[2];
static gint n_views;
static EditorTab decoy; /* another buffer, first in app->editors */

/* The offsets where an invisible run starts or ends */
static GArray* hidden_edges(GtkTextBuffer* b) {
    GArray* out = g_array_new(FALSE, FALSE, sizeof(gint));
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(b, &it);
    gboolean in = FALSE;
    do {
        gboolean inv = FALSE;
        GSList* tags = gtk_text_iter_get_tags(&it);
        for (GSList* l = tags; l != NULL; l = l->next) {
            gboolean v = FALSE, set = FALSE;
            g_object_get(l->data, "invisible", &v, "invisible-set", &set, NULL);
            if (v && set) inv = TRUE;
        }
        g_slist_free(tags);
        if (inv != in) {
            gint o = gtk_text_iter_get_offset(&it);
            g_array_append_val(out, o);
            in = inv;
        }
    } while (gtk_text_iter_forward_char(&it));
    return out;
}

static void wait_reads(void) {
    gtk_side_wait(views[0].win, 900);
}

static GtkWidget* gutter_of(View* v) {
    GtkWidget* child = gtk_text_view_get_gutter(GTK_TEXT_VIEW(v->tab.view), GTK_TEXT_WINDOW_LEFT);
    for (GtkWidget* c = child != NULL ? gtk_widget_get_first_child(child) : NULL; c != NULL;
         c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_DRAWING_AREA(c)) return c;
    }
    return NULL;
}

/* The pending request answered (answer NULL: no result) */
static void answer_pending(const gchar* answer, GString* s) {
    JsonValue* jv = answer ? json_value_parse(answer, strlen(answer), NULL) : NULL;
    Pending p = pending;
    memset(&pending, 0, sizeof pending);
    p.func(p.app, p.tab, jv, TRUE, p.data);
    if (p.destroy) p.destroy(p.data);
    if (jv) json_value_free(jv);
    g_string_append_printf(s, " answered %s", answer ? answer : "(none)");
}

/* The main loop run until cond or the time (monotonic) */
static void loop_until(gboolean* cond, gint64 until) {
    while ((cond == NULL || !*cond) && g_get_monotonic_time() < until) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void view_new(View* v, GtkTextBuffer* buffer, const gchar* path, gint mode) {
    memset(v, 0, sizeof *v);
    v->tab.app = app;
    v->tab.path = g_strdup(path);
    v->tab.name = g_path_get_basename(path);
    v->tab.buffer = g_object_ref(buffer);
    v->tab.mode = mode;
    v->tab.mode_state = &v->st;
    v->st.tab = &v->tab;
    v->tab.view = gtk_text_view_new_with_buffer(buffer);
    diff_gutter_attach(v->tab.view, TRUE);
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), v->tab.view);
    v->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(v->win), 360, 420);
    gtk_window_set_child(GTK_WINDOW(v->win), sw);
    gtk_window_present(GTK_WINDOW(v->win));
    app->editors = g_list_append(app->editors, &v->tab);
}

static void state(GString* s) {
    GtkTextBuffer* b = views[0].tab.buffer;
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(b);
    GtkTextIter c;
    gtk_text_buffer_get_iter_at_mark(b, &c, gtk_text_buffer_get_insert(b));
    g_string_append_printf(s, "\ncursor %d:%d tags %d hidden:", gtk_text_iter_get_line(&c),
                           gtk_text_iter_get_line_offset(&c), gtk_text_tag_table_get_size(table));
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(b, &it);
    gboolean in = FALSE;
    do {
        gboolean inv = FALSE;
        GSList* tags = gtk_text_iter_get_tags(&it);
        for (GSList* l = tags; l != NULL; l = l->next) {
            gboolean v = FALSE, set = FALSE;
            g_object_get(l->data, "invisible", &v, "invisible-set", &set, NULL);
            if (v && set) inv = TRUE;
        }
        g_slist_free(tags);
        if (inv != in) {
            g_string_append_printf(s, " %c%d", inv ? '[' : ']', gtk_text_iter_get_offset(&it));
            in = inv;
        }
    } while (gtk_text_iter_forward_char(&it));
    for (gint i = 0; i < n_views; i++) {
        g_string_append_printf(s, "\nview %d chord %d prefix %d", i, views[i].st.np_chord_k,
                               GPOINTER_TO_INT(g_object_get_data(G_OBJECT(views[i].tab.view), "editor-fold-prefix")));
        GtkWidget* g = gutter_of(&views[i]);
        if (g != NULL) {
            gchar* render = widget_dump_render(g);
            g_string_append_printf(s, "\n%s", render);
            g_free(render);
        }
    }
    g_string_append_printf(s, "\n%s%s", events->str, gtk_side_logged());
    g_string_truncate(events, 0);
}

static void click_line(View* v, gint line, GString* s) {
    GtkWidget* g = gutter_of(v);
    if (g == NULL || !gtk_widget_get_mapped(g)) {
        g_string_append(s, " no gutter");
        return;
    }
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(v->tab.buffer, &it, line);
    gint y = 0, h = 0, wy = 0;
    gtk_text_view_get_line_yrange(GTK_TEXT_VIEW(v->tab.view), &it, &y, &h);
    gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(v->tab.view), GTK_TEXT_WINDOW_LEFT, 0, y + h / 2, NULL, &wy);
    gint width = gtk_widget_get_width(g);
    gint px, py;
    if (!gtk_side_window_point(g, width - 4 - 7, wy, &px, &py)) return;
    gchar* sx = g_strdup_printf("%d", px);
    gchar* sy = g_strdup_printf("%d", py);
    const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    gtk_side_xdotool(v->win, move);
    gtk_side_settle(v->win);
    const gchar* click[] = {"click", "1", NULL};
    gtk_side_xdotool(v->win, click);
    gtk_side_settle(v->win);
    const gchar* away[] = {"mousemove", "--window", "%w", "300", "1", NULL};
    gtk_side_xdotool(v->win, away);
    gtk_side_wait(v->win, 20);
    g_free(sx);
    g_free(sy);
    g_string_append_printf(s, " clicked line %d", line);
}

static const gchar* const ANSWERS[] = {
    "[{\"startLine\":0,\"endLine\":3},{\"startLine\":1,\"endLine\":2}]",
    "[{\"startLine\":2,\"endLine\":6,\"kind\":\"region\"}]",
    "null",
    "[]",
    "{\"x\":1}",
    "[{\"startLine\":5,\"endLine\":1}]",
    "[{\"startLine\":0,\"endLine\":2},{\"startLine\":1,\"endLine\":5},{\"startLine\":3,\"endLine\":40}]",
    "[{\"startLine\":1,\"endLine\":3},{\"startLine\":2,\"endLine\":40}]",
};

typedef struct {
    guint key;
    GdkModifierType mods;
} Key;

static const Key KEYS[] = {
    {GDK_KEY_braceleft, GDK_CONTROL_MASK | GDK_SHIFT_MASK},   {GDK_KEY_braceright, GDK_CONTROL_MASK | GDK_SHIFT_MASK},
    {GDK_KEY_bracketleft, GDK_CONTROL_MASK | GDK_SHIFT_MASK}, {GDK_KEY_bracketright, GDK_CONTROL_MASK | GDK_SHIFT_MASK},
    {GDK_KEY_bracketleft, GDK_CONTROL_MASK},                  {GDK_KEY_bracketright, GDK_CONTROL_MASK},
    {GDK_KEY_l, GDK_CONTROL_MASK},                            {GDK_KEY_L, GDK_CONTROL_MASK},
    {GDK_KEY_0, GDK_CONTROL_MASK},                            {GDK_KEY_agrave, GDK_CONTROL_MASK},
    {GDK_KEY_j, GDK_CONTROL_MASK},                            {GDK_KEY_c, GDK_CONTROL_MASK},
    {GDK_KEY_at, 0},                                          {GDK_KEY_h, GDK_CONTROL_MASK | GDK_ALT_MASK},
    {GDK_KEY_s, GDK_CONTROL_MASK | GDK_ALT_MASK},             {GDK_KEY_e, GDK_CONTROL_MASK},
    {GDK_KEY_h, GDK_CONTROL_MASK},                            {GDK_KEY_d, GDK_CONTROL_MASK},
    {GDK_KEY_s, GDK_CONTROL_MASK},                            {GDK_KEY_t, GDK_CONTROL_MASK},
    {GDK_KEY_a, GDK_CONTROL_MASK},                            {GDK_KEY_g, GDK_CONTROL_MASK},
    {GDK_KEY_x, 0},                                           {GDK_KEY_q, GDK_CONTROL_MASK},
    {GDK_KEY_Shift_L, GDK_SHIFT_MASK},                        {GDK_KEY_Control_R, GDK_CONTROL_MASK},
    {GDK_KEY_ISO_Level3_Shift, 0},                            {GDK_KEY_c, GDK_CONTROL_MASK | GDK_ALT_MASK},
    {GDK_KEY_at, GDK_CONTROL_MASK},                           {GDK_KEY_k, GDK_CONTROL_MASK},
};

static const Key AT_KEYS[] = {
    {GDK_KEY_at, 0}, {GDK_KEY_at, 0}, {GDK_KEY_at, 0}, {GDK_KEY_at, GDK_CONTROL_MASK}, {GDK_KEY_at, GDK_ALT_MASK},
    {GDK_KEY_g, GDK_CONTROL_MASK}, {GDK_KEY_x, 0},
};

static const Key EMACS_KEYS[] = {
    {GDK_KEY_c, GDK_CONTROL_MASK}, {GDK_KEY_e, GDK_CONTROL_MASK}, {GDK_KEY_E, GDK_CONTROL_MASK},
    {GDK_KEY_h, GDK_CONTROL_MASK}, {GDK_KEY_d, GDK_CONTROL_MASK}, {GDK_KEY_s, GDK_CONTROL_MASK},
    {GDK_KEY_t, GDK_CONTROL_MASK}, {GDK_KEY_a, GDK_CONTROL_MASK}, {GDK_KEY_g, GDK_CONTROL_MASK},
    {GDK_KEY_h, GDK_CONTROL_MASK | GDK_ALT_MASK}, {GDK_KEY_s, GDK_CONTROL_MASK | GDK_ALT_MASK},
    {GDK_KEY_h, GDK_ALT_MASK}, {GDK_KEY_s, GDK_ALT_MASK}, {GDK_KEY_c, 0}, {GDK_KEY_x, 0},
    {GDK_KEY_q, GDK_CONTROL_MASK}, {GDK_KEY_at, 0}, {GDK_KEY_at, GDK_CONTROL_MASK},
    {GDK_KEY_Shift_L, GDK_SHIFT_MASK}, {GDK_KEY_ISO_Level3_Shift, 0}, {GDK_KEY_Control_R, GDK_CONTROL_MASK},
};

static const Key CHORD_KEYS[] = {
    {GDK_KEY_l, GDK_CONTROL_MASK}, {GDK_KEY_L, GDK_CONTROL_MASK}, {GDK_KEY_bracketleft, GDK_CONTROL_MASK},
    {GDK_KEY_bracketright, GDK_CONTROL_MASK}, {GDK_KEY_0, GDK_CONTROL_MASK}, {GDK_KEY_agrave, GDK_CONTROL_MASK},
    {GDK_KEY_j, GDK_CONTROL_MASK}, {GDK_KEY_J, GDK_CONTROL_MASK}, {GDK_KEY_l, GDK_CONTROL_MASK | GDK_ALT_MASK},
    {GDK_KEY_0, GDK_CONTROL_MASK | GDK_ALT_MASK}, {GDK_KEY_l, 0}, {GDK_KEY_k, GDK_CONTROL_MASK},
    {GDK_KEY_q, GDK_CONTROL_MASK}, {GDK_KEY_ISO_Level3_Shift, 0},
};

static const Key NOTEPAD_KEYS[] = {
    {GDK_KEY_braceleft, GDK_CONTROL_MASK | GDK_SHIFT_MASK},
    {GDK_KEY_braceright, GDK_CONTROL_MASK | GDK_SHIFT_MASK},
    {GDK_KEY_bracketleft, GDK_CONTROL_MASK | GDK_SHIFT_MASK},
    {GDK_KEY_bracketright, GDK_CONTROL_MASK | GDK_SHIFT_MASK},
    {GDK_KEY_bracketleft, GDK_CONTROL_MASK},
    {GDK_KEY_bracketright, GDK_CONTROL_MASK},
    {GDK_KEY_braceleft, GDK_CONTROL_MASK | GDK_SHIFT_MASK | GDK_ALT_MASK},
    {GDK_KEY_bracketright, GDK_CONTROL_MASK | GDK_SHIFT_MASK | GDK_ALT_MASK},
    {GDK_KEY_braceleft, GDK_SHIFT_MASK},
};

/* One key or key sequence */
static void key_step(View* v, gint mode, GString* s) {
    if (gtk_side_pick(3)) {
        /* A sequence: C-c (or the LaTeX prefix), mostly @, then a
         * hideshow key; or the Ctrl+K chord then a key; or a
         * Notepad key */
        gint n = 0;
        Key seq[3];
        gint kind = gtk_side_pick(3);
        if (mode == EDITOR_MODE_EMACS && gtk_side_pick(3)) kind = 0;
        if (mode == EDITOR_MODE_NOTEPAD && gtk_side_pick(3)) kind = 1 + gtk_side_pick(2);
        if (kind == 0) {
            if (gtk_side_pick(3)) {
                seq[n++] = (Key){GDK_KEY_c, GDK_CONTROL_MASK};
                if (gtk_side_pick(4)) seq[n++] = AT_KEYS[gtk_side_pick(G_N_ELEMENTS(AT_KEYS))];
            } else {
                CALL(editor_fold_emacs_prefix)(&v->tab);
                g_string_append(s, " prefix");
            }
            seq[n++] = EMACS_KEYS[gtk_side_pick(G_N_ELEMENTS(EMACS_KEYS))];
        } else if (kind == 1) {
            v->st.np_chord_k = TRUE;
            seq[n++] = CHORD_KEYS[gtk_side_pick(G_N_ELEMENTS(CHORD_KEYS))];
        } else {
            seq[n++] = NOTEPAD_KEYS[gtk_side_pick(G_N_ELEMENTS(NOTEPAD_KEYS))];
        }
        if (gtk_side_pick(6) == 0) v->st.emacs_prefix = 1;
        if (gtk_side_pick(6) == 0) v->st.emacs_mini_mode = 1;
        for (gint j = 0; j < n; j++) {
            gboolean claims = CALL(editor_fold_claims_key)(&v->tab, seq[j].key, seq[j].mods);
            gboolean handled = CALL(editor_fold_handle_key)(&v->tab, seq[j].key, seq[j].mods);
            g_string_append_printf(s, " key %x %x claims %d handled %d", seq[j].key, seq[j].mods, claims,
                                   handled);
            v->st.emacs_prefix = 0;
            v->st.emacs_mini_mode = 0;
        }
        return;
    }
    const Key* k = &KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
    if (gtk_side_pick(4) == 0) v->st.np_chord_k = TRUE;
    if (gtk_side_pick(8) == 0) v->st.emacs_prefix = 1;
    if (gtk_side_pick(8) == 0) v->st.emacs_mini_mode = 1;
    gboolean null = gtk_side_pick(15) == 0;
    if (null) v->tab.mode_state = NULL;
    gboolean claims = CALL(editor_fold_claims_key)(&v->tab, k->key, k->mods);
    gboolean handled = CALL(editor_fold_handle_key)(&v->tab, k->key, k->mods);
    v->tab.mode_state = &v->st;
    v->st.emacs_prefix = 0;
    v->st.emacs_mini_mode = 0;
    g_string_append_printf(s, " key %x %x null %d claims %d handled %d", k->key, k->mods, null, claims,
                           handled);
}

/* Text typed or deleted, then at times a stale answer or a command */
static void edit_step(View* v, GtkTextBuffer* buffer, GString* s) {
    gint n = gtk_text_buffer_get_char_count(buffer);
    GtkTextIter a, b;
    GArray* edges = hidden_edges(buffer);
    gint at = gtk_side_pick(n + 1);
    gint edge = -1;
    if (edges->len > 0 && gtk_side_pick(3)) {
        edge = g_array_index(edges, gint, gtk_side_pick(edges->len));
        at = CLAMP(edge + gtk_side_pick(5) - 2, 0, n);
    }
    g_array_unref(edges);
    gtk_text_buffer_get_iter_at_offset(buffer, &a, at);
    static const gchar* const TYPED[] = {"q\n  {\n", "z", "\n", "}\n"};
    if (gtk_side_pick(2)) {
        gtk_text_buffer_insert(buffer, &a, GTK_SIDE_SOME(TYPED), -1);
        g_string_append_printf(s, " typed at %d", at);
    } else if (gtk_side_pick(4) == 0 && gtk_text_buffer_get_line_count(buffer) > 1) {
        /* Lines joined: from the end of a line into the next one(s) */
        gint line = 1 + gtk_side_pick(gtk_text_buffer_get_line_count(buffer) - 1);
        gtk_text_buffer_get_iter_at_line(buffer, &b, line);
        a = b;
        gtk_text_iter_backward_chars(&a, 1 + gtk_side_pick(3));
        gtk_text_iter_forward_chars(&b, gtk_side_pick(4));
        if (gtk_side_pick(3) == 0) gtk_text_iter_forward_lines(&b, 1);
        g_string_append_printf(s, " joined %d-%d", gtk_text_iter_get_offset(&a), gtk_text_iter_get_offset(&b));
        gtk_text_buffer_delete(buffer, &a, &b);
    } else if (edge > 0 && gtk_side_pick(2)) {
        /* Up to the edge exactly */
        gtk_text_buffer_get_iter_at_offset(buffer, &a, MAX(0, edge - 1 - gtk_side_pick(3)));
        gtk_text_buffer_get_iter_at_offset(buffer, &b, edge);
        g_string_append_printf(s, " deleted %d-%d", gtk_text_iter_get_offset(&a), edge);
        gtk_text_buffer_delete(buffer, &a, &b);
    } else {
        b = a;
        gtk_text_iter_forward_chars(&b, gtk_side_pick(3) ? gtk_side_pick(12) : gtk_side_pick(40));
        gtk_text_buffer_delete(buffer, &a, &b);
        g_string_append(s, " deleted");
    }
    if (pending.func != NULL && gtk_side_pick(3) == 0) {
        /* An answer for the text before the edit */
        answer_pending(GTK_SIDE_SOME(ANSWERS), s);
    }
    if (gtk_side_pick(2)) {
        /* A command on the ranges as the edit moved them */
        EditorFoldAction action = gtk_side_pick(3) ? EDITOR_FOLD_CLOSE_EVERYTHING : gtk_side_pick(10);
        gboolean r = CALL(editor_fold_run)(&v->tab, action);
        g_string_append_printf(s, " run %d -> %d", action, r);
    }
    GArray* after = hidden_edges(buffer);
    GtkTextIter c;
    gtk_text_buffer_get_iter_at_mark(buffer, &c, gtk_text_buffer_get_insert(buffer));
    g_string_append_printf(s, " (cursor %d hidden", gtk_text_iter_get_offset(&c));
    for (guint i = 0; i < after->len; i++) g_string_append_printf(s, " %d", g_array_index(after, gint, i));
    g_string_append(s, ")");
    g_array_unref(after);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        app = g_new0(AppData, 1);
        const gchar* path = GTK_SIDE_SOME(PATHS);
        GtkTextBuffer* buffer = gtk_text_buffer_new(NULL);
        GString* text = g_string_new(NULL);
        if (gtk_side_pick(3) == 0) {
            g_string_append(text, GTK_SIDE_SOME(TEMPLATES));
            if (gtk_side_pick(2)) g_string_append_c(text, '\n');
        } else {
            gint lines = 3 + gtk_side_pick(14);
            for (gint i = 0; i < lines; i++) {
                g_string_append(text, GTK_SIDE_SOME(LINES));
                if (i + 1 < lines || gtk_side_pick(2)) g_string_append_c(text, '\n');
            }
        }
        gtk_text_buffer_set_text(buffer, text->str, -1);
        g_string_free(text, TRUE);
        GtkTextIter start;
        gtk_text_buffer_get_iter_at_line(buffer, &start, gtk_side_pick(gtk_text_buffer_get_line_count(buffer)));
        gtk_text_buffer_place_cursor(buffer, &start);
        gint mode = gtk_side_pick(4);
        n_views = gtk_side_pick(3) == 0 ? 2 : 1;
        provides = gtk_side_pick(3) == 0;
        accept = gtk_side_pick(2);
        GtkTextBuffer* other = gtk_text_buffer_new(NULL);
        memset(&decoy, 0, sizeof decoy);
        decoy.path = (gchar*)"/p/decoy.py";
        decoy.buffer = other;
        decoy.mode = mode;
        app->editors = g_list_append(app->editors, &decoy);
        for (gint i = 0; i < n_views; i++) {
            view_new(&views[i], buffer, path, mode);
            CALL(editor_fold_attach)(app, &views[i].tab);
        }
        CALL(editor_fold_attach)(NULL, &views[0].tab);
        wait_reads();
        GString* s = g_string_new("attached");
        state(s);
        gchar* l = g_strdup_printf("round %u attach", round);
        gtk_side_record(l, s->str);
        g_free(l);
        gint steps = 8 + gtk_side_pick(24);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            View* v = &views[gtk_side_pick(n_views)];
            gint what = gtk_side_pick(13);
            g_string_append_printf(s, "mode %d step %d:", mode, what);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                for (gint burst = 1 + gtk_side_pick(3); burst > 0; burst--) {
                    if (gtk_side_pick(2)) {
                        GtkTextIter it;
                        gint to = gtk_side_pick(gtk_text_buffer_get_line_count(buffer));
                        gtk_text_buffer_get_iter_at_line(buffer, &it, to);
                        gtk_text_buffer_place_cursor(buffer, &it);
                        g_string_append_printf(s, " at %d", to);
                    }
                    EditorFoldAction action = gtk_side_pick(10);
                    gboolean r = CALL(editor_fold_run)(gtk_side_pick(20) == 0 ? NULL : &v->tab, action);
                    GtkTextIter c;
                    gtk_text_buffer_get_iter_at_mark(buffer, &c, gtk_text_buffer_get_insert(buffer));
                    g_string_append_printf(s, " run %d -> %d (%d)", action, r, gtk_text_iter_get_line(&c));
                }
                break;
            }
            case 3:
            case 4:
                for (gint burst = 1 + gtk_side_pick(10); burst > 0; burst--) key_step(v, mode, s);
                break;
            case 5:
                CALL(editor_fold_emacs_prefix)(gtk_side_pick(10) == 0 ? NULL : &v->tab);
                g_string_append(s, " emacs prefix");
                break;
            case 6: { /* cursor */
                GtkTextIter c;
                gtk_text_buffer_get_iter_at_mark(buffer, &c, gtk_text_buffer_get_insert(buffer));
                gint line = gtk_text_iter_get_line(&c);
                gint n = gtk_text_buffer_get_line_count(buffer);
                if (gtk_side_pick(2)) {
                    /* A walk, line by line from where the cursor lands each time */
                    gint dir = gtk_side_pick(2) ? 1 : -1;
                    for (gint w = 1 + gtk_side_pick(5); w > 0; w--) {
                        gtk_text_buffer_get_iter_at_mark(buffer, &c, gtk_text_buffer_get_insert(buffer));
                        gint to = CLAMP(gtk_text_iter_get_line(&c) + dir, 0, n - 1);
                        GtkTextIter it;
                        gtk_text_buffer_get_iter_at_line(buffer, &it, to);
                        gtk_text_buffer_place_cursor(buffer, &it);
                        gtk_text_buffer_get_iter_at_mark(buffer, &c, gtk_text_buffer_get_insert(buffer));
                        g_string_append_printf(s, " walk %d -> %d", to, gtk_text_iter_get_line(&c));
                    }
                    break;
                }
                gint to = gtk_side_pick(3) ? CLAMP(line + (gtk_side_pick(2) ? 1 : -1), 0, n - 1) : gtk_side_pick(n);
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_line_offset(buffer, &it, to, 0);
                gtk_text_iter_forward_chars(&it, gtk_side_pick(4));
                gtk_text_buffer_place_cursor(buffer, &it);
                g_string_append_printf(s, " cursor to %d", to);
                break;
            }
            case 7: { /* edits */
                for (gint burst = 1 + gtk_side_pick(3); burst > 0; burst--) edit_step(v, buffer, s);
                provides = gtk_side_pick(3) == 0;
                accept = gtk_side_pick(2);
                if (gtk_side_pick(2)) wait_reads();
                break;
            }
            case 8:
                /* A click takes real time: a fold timer armed by an edit would
                 * fire inside this step or the next by the clock alone */
                wait_reads();
                click_line(v, gtk_side_pick(gtk_text_buffer_get_line_count(buffer)), s);
                break;
            case 9:
                if (pending.func != NULL) {
                    answer_pending(gtk_side_pick(6) == 0 ? NULL : GTK_SIDE_SOME(ANSWERS), s);
                } else {
                    g_string_append(s, " nothing pending");
                }
                break;
            case 12: /* the server late */
                if (pending.func == NULL) {
                    /* A request first: an edit, the server there */
                    provides = TRUE;
                    accept = TRUE;
                    requested = FALSE;
                    GtkTextIter it;
                    gtk_text_buffer_get_end_iter(buffer, &it);
                    gtk_text_buffer_insert(buffer, &it, " ", -1);
                    loop_until(&requested, g_get_monotonic_time() + 1500 * 1000);
                    g_string_append_printf(s, " requested %d", requested);
                    if (pending.func == NULL) break;
                }
                if (gtk_side_pick(2)) {
                    /* Past the wait the built-in scan starts: the answer comes
                     * before its result */
                    scan_started = FALSE;
                    loop_until(&scan_started, pending_at + 3000 * 1000);
                    g_string_append_printf(s, " scan %d", scan_started);
                    if (pending.func != NULL) answer_pending(ANSWERS[gtk_side_pick(2) ? 0 : 6], s);
                } else {
                    /* An answer just before the wait ends, then an edit */
                    loop_until(NULL, pending_at + 2100 * 1000);
                    if (pending.func != NULL) answer_pending(ANSWERS[gtk_side_pick(2) ? 1 : 7], s);
                    GtkTextIter it;
                    gtk_text_buffer_get_start_iter(buffer, &it);
                    gtk_text_buffer_insert(buffer, &it, "z", -1);
                    provides = TRUE;
                    accept = TRUE;
                }
                wait_reads();
                break;
            case 10:
                wait_reads();
                g_string_append(s, " waited");
                break;
            default:
                if (n_views == 2 && gtk_side_pick(3) == 0) {
                    CALL(editor_fold_release)(&views[1].tab);
                    g_string_append(s, " released split");
                } else {
                    CALL(editor_fold_release)(NULL);
                    g_string_append(s, " release null");
                }
                break;
            }
            state(s);
            l = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(l, s->str);
            g_free(l);
        }
        g_string_free(s, TRUE);
        pending_drop();
        for (gint i = 0; i < n_views; i++) {
            CALL(editor_fold_release)(&views[i].tab);
            gtk_window_destroy(GTK_WINDOW(views[i].win));
        }
        g_list_free(app->editors);
        app->editors = NULL;
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        g_object_set_data(G_OBJECT(buffer), "editor-fold", NULL);
        for (gint i = 0; i < n_views; i++) {
            g_object_unref(views[i].tab.buffer);
            g_free(views[i].tab.path);
            g_free(views[i].tab.name);
        }
        g_object_unref(buffer);
        g_object_unref(other);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_fold", run);
}

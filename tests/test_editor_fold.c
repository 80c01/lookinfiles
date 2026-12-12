/* Unit tests of editor_fold (rust/lookin/src/editor/editor_fold.rs): the
 * ranges of the built-in scan read after attaching and again after an
 * edit, each command of editor_fold_run() (toggle, close, open, all
 * levels, everything, next and previous; FALSE where there is nothing),
 * the hidden lines, the cursor (stepping over a fold line by line, a jump
 * into one opening it, a hidden cursor moved to its fold's line), edits
 * in a fold opening it and line breaks moving the ranges, a click in the
 * gutter's fold column, the language server (ranges taken, a failed
 * answer, a refused request, a late answer, the request cancelled by the
 * next reading), the Notepad keys (Ctrl+Shift+[ ], Ctrl+K chords) and the
 * Emacs ones (C-c @ sequences, C-g, LaTeX keeping C-c, a .bib file not,
 * editor_fold_emacs_prefix()), keys claimed, Ctrl+Q never, Org-mode and
 * NULL tabs left alone, two views sharing the folds; the ranges moved by
 * edits at their edges, a closed fold drawn, the reading's tab and delay,
 * a server answer as the built-in scan starts or just before the wait
 * ends. code_intel_provides, _request and _cancel (still C) are wrapped,
 * and g_task_run_in_thread (to see the scan start); the messages are the
 * texts the real editor_mode_message() puts in the mode's message label
 * (gtk_label_set_text wrapped to log them). Needs a display (GTK):
 * skipped without one. */
#include "editor/editor_fold.h"
#include "code/code_intel.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "formats/json_view.h"
#include "widgets/diff_gutter.h"
#include "display_test.h"
#include <string.h>

static GString* events;
static gboolean provides;
static gboolean accept;
static EditorTab* provides_tab; /* the tab of the last reading */
static gint64 pending_at;       /* when the pending request was made */
static gboolean scan_started;   /* g_task_run_in_thread() called */
static gint readings;           /* code_intel_provides() calls: readings started */
static gint scans_started;      /* threads started (the built-in scans) */
static gint scans_done;         /* their results handed over */

static void on_scan_done(GObject* task, GParamSpec* pspec, gpointer data) {
    (void)task;
    (void)pspec;
    (void)data;
    scans_done++;
}

void __real_g_task_run_in_thread(GTask* task, GTaskThreadFunc func);
void __wrap_g_task_run_in_thread(GTask* task, GTaskThreadFunc func);
void __wrap_g_task_run_in_thread(GTask* task, GTaskThreadFunc func) {
    scan_started = TRUE;
    scans_started++;
    /* "completed" is notified once the callback has run */
    g_signal_connect(task, "notify::completed", G_CALLBACK(on_scan_done), NULL);
    __real_g_task_run_in_thread(task, func);
}

typedef struct {
    AppData* app;
    EditorTab* tab;
    CodeIntelResultFunc func;
    gpointer data;
    GDestroyNotify destroy;
    gchar* params;
} Pending;
static Pending pending;

static void pending_drop(void) {
    if (pending.destroy != NULL) pending.destroy(pending.data);
    g_free(pending.params);
    memset(&pending, 0, sizeof pending);
}

gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider);
gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider) {
    (void)app;
    provides_tab = tab;
    readings++;
    g_string_append_printf(events, "[provides %d %s]", when, provider);
    return provides;
}

gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy);
gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy) {
    g_string_append_printf(events, "[request %d %s %s]", when, provider, method);
    if (!accept) {
        if (destroy != NULL) destroy(data);
        return 0;
    }
    pending_drop();
    pending = (Pending){app, tab, func, data, destroy, params(app, tab, "/canon/main.c", TRUE, data)};
    pending_at = g_get_monotonic_time();
    return 7;
}

void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 id);
void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 id) {
    (void)app;
    (void)tab;
    g_string_append_printf(events, "[cancel %" G_GINT64_FORMAT "]", id);
}

/* The message label of the tabs' modes (Notepad's status, Emacs' echo,
 * Vim's command line): each text put there logged */
static GtkWidget* msg_label;
void __real_gtk_label_set_text(GtkLabel* label, const gchar* text);
void __wrap_gtk_label_set_text(GtkLabel* label, const gchar* text);
void __wrap_gtk_label_set_text(GtkLabel* label, const gchar* text) {
    __real_gtk_label_set_text(label, text);
    if (msg_label != NULL && GTK_WIDGET(label) == msg_label) g_string_append_printf(events, "[%s]", text);
}

/* The server answers the pending request (NULL text: a null result) */
static void answer(const gchar* json) {
    g_assert_nonnull(pending.func);
    JsonValue* jv = json != NULL ? json_value_parse(json, strlen(json), NULL) : NULL;
    pending.func(pending.app, pending.tab, jv, TRUE, pending.data);
    json_value_free(jv);
    pending_drop();
}

/* ------------------------------------------------------------------------- */

static const gchar* const CODE = "int f(void) {\n"  /* 0 */
                                 "    if (x) {\n"   /* 1 */
                                 "        a();\n"   /* 2 */
                                 "    }\n"          /* 3 */
                                 "    return 0;\n"  /* 4 */
                                 "}\n"              /* 5 */
                                 "\n"               /* 6 */
                                 "int g(void) {\n"  /* 7 */
                                 "    b();\n"       /* 8 */
                                 "}\n";             /* 9 */

typedef struct {
    AppData* app;
    GtkTextBuffer* buffer;
    EditorTab tab;
    EditorModeState st;
    GtkWidget* win;
} World;

static void wait_ms(guint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

/* Under load the timers fire late: what a test waits for is polled, up to
 * WAIT_CAP_US. Fixed waits remain only where nothing must happen. */
#define WAIT_CAP_US (5 * G_USEC_PER_SEC)

static void wait_until(gboolean (*cond)(gint from), gint from) {
    gint64 end = g_get_monotonic_time() + WAIT_CAP_US;
    while (!cond(from) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    for (gint i = 0; i < 20 && g_main_context_iteration(NULL, FALSE); i++) {
    }
}

static gboolean read_since(gint from) {
    return readings > from && scans_done == scans_started;
}

static gboolean scanned_since(gint from) {
    return scans_started > from && scans_done == scans_started;
}

/* The next reading made: asked to the server, or scanned with its result */
static void wait_reading(void) {
    wait_until(read_since, readings);
}

/* The next built-in scan run, its result taken */
static void wait_scan(void) {
    wait_until(scanned_since, scans_started);
}

/* The scans running done */
static void wait_scans(void) {
    wait_until(scanned_since, scans_started - 1);
}

static void view_init(World* w, EditorTab* t, EditorModeState* st, const gchar* path, EditorMode mode) {
    memset(t, 0, sizeof *t);
    memset(st, 0, sizeof *st);
    t->app = w->app;
    t->path = g_strdup(path);
    t->name = g_path_get_basename(path);
    t->buffer = w->buffer;
    t->mode = mode;
    t->mode_state = st;
    st->tab = t;
    if (msg_label == NULL) msg_label = g_object_ref_sink(gtk_label_new(NULL));
    st->np_status_label = st->emacs_mb_echo = st->vim_cl_echo = msg_label;
    t->view = gtk_text_view_new_with_buffer(w->buffer);
    diff_gutter_attach(t->view, TRUE);
    w->app->editors = g_list_append(w->app->editors, t);
}

static World* world_new(const gchar* text, const gchar* path, EditorMode mode) {
    World* w = g_new0(World, 1);
    w->app = g_new0(AppData, 1);
    w->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w->buffer, text, -1);
    GtkTextIter start;
    gtk_text_buffer_get_start_iter(w->buffer, &start);
    gtk_text_buffer_place_cursor(w->buffer, &start);
    view_init(w, &w->tab, &w->st, path, mode);
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), w->tab.view);
    gtk_widget_set_size_request(sw, 360, 400);
    w->win = display_test_window(sw);
    g_string_truncate(events, 0);
    editor_fold_attach(w->app, &w->tab);
    wait_reading(); /* the first reading, the scan */
    return w;
}

static void world_free(World* w) {
    editor_fold_release(&w->tab);
    gtk_window_destroy(GTK_WINDOW(w->win));
    g_list_free(w->app->editors);
    g_free(w->tab.path);
    g_free(w->tab.name);
    g_object_unref(w->buffer);
    g_free(w->app);
    g_free(w);
    pending_drop();
    wait_ms(20);
}

/* The hidden lines, as "a-b" spans of line numbers */
static gchar* hidden(GtkTextBuffer* b) {
    GString* s = g_string_new(NULL);
    gint n = gtk_text_buffer_get_line_count(b);
    gint from = -1;
    for (gint line = 0; line <= n; line++) {
        gboolean inv = FALSE;
        if (line < n) {
            GtkTextIter it;
            gtk_text_buffer_get_iter_at_line(b, &it, line);
            GSList* tags = gtk_text_iter_get_tags(&it);
            for (GSList* l = tags; l != NULL; l = l->next) {
                gboolean v = FALSE;
                g_object_get(l->data, "invisible", &v, NULL);
                inv = inv || v;
            }
            g_slist_free(tags);
        }
        if (inv && from < 0) from = line;
        if (!inv && from >= 0) {
            g_string_append_printf(s, "%s%d-%d", s->len > 0 ? " " : "", from, line - 1);
            from = -1;
        }
    }
    return g_string_free(s, FALSE);
}

static void assert_hidden(World* w, const gchar* expected) {
    gchar* got = hidden(w->buffer);
    g_assert_cmpstr(got, ==, expected);
    g_free(got);
}

static gint cursor_line(World* w) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(w->buffer, &it, gtk_text_buffer_get_insert(w->buffer));
    return gtk_text_iter_get_line(&it);
}

static gint cursor_offset(World* w) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(w->buffer, &it, gtk_text_buffer_get_insert(w->buffer));
    return gtk_text_iter_get_line_offset(&it);
}

static void put(World* w, gint line, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(w->buffer, &it, line, offset);
    gtk_text_buffer_place_cursor(w->buffer, &it);
}

static gboolean run_at(World* w, gint line, EditorFoldAction a) {
    put(w, line, 0);
    return editor_fold_run(&w->tab, a);
}

static void assert_events(const gchar* expected) {
    g_assert_cmpstr(events->str, ==, expected);
    g_string_truncate(events, 0);
}

/* ------------------------------------------------------------------------- */

static void test_commands(void) {
    if (no_display()) return;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    /* No server: the built-in scan after the first delay */
    assert_events("[provides 1 foldingRangeProvider]");
    assert_hidden(w, "");
    /* Toggle: closed then opened */
    g_assert_true(run_at(w, 0, EDITOR_FOLD_TOGGLE));
    assert_hidden(w, "1-4");
    g_assert_true(run_at(w, 0, EDITOR_FOLD_TOGGLE));
    assert_hidden(w, "");
    /* Close inside: the innermost range open, then the next one out; the
     * cursor hidden goes to its fold's line (offset kept where it can) */
    put(w, 2, 6);
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "2-2");
    g_assert_cmpint(cursor_line(w), ==, 1);
    g_assert_cmpint(cursor_offset(w), ==, 6);
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-4");
    g_assert_cmpint(cursor_line(w), ==, 0);
    g_assert_false(editor_fold_run(&w->tab, EDITOR_FOLD_CLOSE)); /* all closed */
    /* Open: the outer one; the inner stays closed */
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_OPEN));
    assert_hidden(w, "2-2");
    g_assert_false(run_at(w, 0, EDITOR_FOLD_OPEN)); /* not folded */
    g_assert_true(run_at(w, 1, EDITOR_FOLD_OPEN));
    assert_hidden(w, "");
    /* A line outside any range */
    g_assert_false(run_at(w, 6, EDITOR_FOLD_CLOSE));
    g_assert_false(run_at(w, 6, EDITOR_FOLD_TOGGLE));
    g_assert_false(run_at(w, 6, EDITOR_FOLD_CLOSE_ALL_LEVELS));
    g_assert_false(run_at(w, 6, EDITOR_FOLD_TOGGLE_ALL_LEVELS));
    /* All levels: every range holding the line, opened together */
    g_assert_true(run_at(w, 2, EDITOR_FOLD_CLOSE_ALL_LEVELS));
    assert_hidden(w, "1-4");
    g_assert_cmpint(cursor_line(w), ==, 0);
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_OPEN_ALL_LEVELS));
    assert_hidden(w, "");
    g_assert_false(editor_fold_run(&w->tab, EDITOR_FOLD_OPEN_ALL_LEVELS));
    g_assert_true(run_at(w, 2, EDITOR_FOLD_TOGGLE_ALL_LEVELS));
    assert_hidden(w, "1-4");
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_TOGGLE_ALL_LEVELS));
    assert_hidden(w, "");
    /* Toggle on a line inside a range closes it */
    g_assert_true(run_at(w, 4, EDITOR_FOLD_TOGGLE));
    assert_hidden(w, "1-4");
    /* Everything */
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_CLOSE_EVERYTHING));
    assert_hidden(w, "1-4 8-8");
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_OPEN_EVERYTHING));
    assert_hidden(w, "");
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_OPEN_EVERYTHING)); /* ranges there */
    /* Next and previous: range starts and ends, over closed folds */
    put(w, 0, 3);
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_NEXT));
    g_assert_cmpint(cursor_line(w), ==, 1);
    g_assert_cmpint(cursor_offset(w), ==, 0);
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_NEXT));
    g_assert_cmpint(cursor_line(w), ==, 7);
    g_assert_false(editor_fold_run(&w->tab, EDITOR_FOLD_NEXT));
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_PREVIOUS));
    g_assert_cmpint(cursor_line(w), ==, 4);
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_PREVIOUS));
    g_assert_cmpint(cursor_line(w), ==, 2);
    g_assert_false(editor_fold_run(&w->tab, EDITOR_FOLD_PREVIOUS));
    run_at(w, 1, EDITOR_FOLD_CLOSE);
    put(w, 0, 0);
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_NEXT));
    g_assert_cmpint(cursor_line(w), ==, 1);
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    put(w, 0, 0);
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_NEXT)); /* the inner one is hidden */
    g_assert_cmpint(cursor_line(w), ==, 7);
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_PREVIOUS)); /* an end hidden: its fold's line */
    g_assert_cmpint(cursor_line(w), ==, 0);
    /* NULL tab, Org-mode tab: nothing */
    g_assert_false(editor_fold_run(NULL, EDITOR_FOLD_TOGGLE));
    w->tab.mode = EDITOR_MODE_ORGMODE;
    g_assert_false(editor_fold_run(&w->tab, EDITOR_FOLD_OPEN_EVERYTHING));
    w->tab.mode = EDITOR_MODE_NOTEPAD;
    assert_events("");
    world_free(w);

    /* No range at all */
    w = world_new("plain\ntext\n", "/p/notes.txt", EDITOR_MODE_NOTEPAD);
    g_assert_false(editor_fold_run(&w->tab, EDITOR_FOLD_CLOSE_EVERYTHING));
    g_assert_false(editor_fold_run(&w->tab, EDITOR_FOLD_OPEN_EVERYTHING));
    g_assert_false(editor_fold_run(&w->tab, EDITOR_FOLD_NEXT));
    g_assert_false(editor_fold_run(&w->tab, EDITOR_FOLD_PREVIOUS));
    world_free(w);
}

static void test_cursor(void) {
    if (no_display()) return;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    assert_hidden(w, "1-4");
    /* Down from the fold's line: over it; up from below it: back to it */
    put(w, 0, 3);
    put(w, 1, 3);
    g_assert_cmpint(cursor_line(w), ==, 5);
    g_assert_cmpint(cursor_offset(w), ==, 1); /* the line's end */
    put(w, 6, 0);
    put(w, 5, 1);
    put(w, 4, 1);
    g_assert_cmpint(cursor_line(w), ==, 0);
    g_assert_cmpint(cursor_offset(w), ==, 1);
    assert_hidden(w, "1-4");
    /* A jump into it opens it */
    put(w, 8, 0);
    put(w, 3, 2);
    g_assert_cmpint(cursor_line(w), ==, 3);
    assert_hidden(w, "");
    /* Nested folds: a jump opens every fold around */
    run_at(w, 2, EDITOR_FOLD_CLOSE_ALL_LEVELS);
    put(w, 8, 0);
    put(w, 2, 0);
    assert_hidden(w, "");
    world_free(w);
    /* A fold to the end: down from its line stays there */
    w = world_new("def g():\n    return 1\n    pass", "/p/tool.py", EDITOR_MODE_NOTEPAD);
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    assert_hidden(w, "1-2");
    put(w, 0, 2);
    put(w, 1, 2);
    g_assert_cmpint(cursor_line(w), ==, 0);
    g_assert_cmpint(cursor_offset(w), ==, 2);
    assert_hidden(w, "1-2");
    world_free(w);
}

static void test_edits(void) {
    if (no_display()) return;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    /* Text typed in the hidden lines opens the fold */
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(w->buffer, &it, 4, 2);
    gtk_text_buffer_insert(w->buffer, &it, "z", -1);
    assert_hidden(w, "");
    /* On its shown line: it stays */
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    gtk_text_buffer_get_iter_at_line_offset(w->buffer, &it, 0, 3);
    gtk_text_buffer_insert(w->buffer, &it, "y", -1);
    assert_hidden(w, "1-4");
    /* Deleting its line break opens it */
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_line(w->buffer, &b, 1);
    a = b;
    gtk_text_iter_backward_char(&a);
    gtk_text_buffer_delete(w->buffer, &a, &b);
    assert_hidden(w, "");
    gtk_text_buffer_insert(w->buffer, &a, "\n", -1);
    wait_reading(); /* read again */
    /* Line breaks above move the ranges before they are read again (not
     * one typed at the start of a range's own line) */
    gtk_text_buffer_get_iter_at_line(w->buffer, &it, 6);
    gtk_text_buffer_insert(w->buffer, &it, "\n\n", -1);
    g_assert_false(run_at(w, 7, EDITOR_FOLD_CLOSE));
    g_assert_true(run_at(w, 9, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "10-10");
    run_at(w, 9, EDITOR_FOLD_OPEN);
    /* Lines removed above too */
    gtk_text_buffer_get_iter_at_line(w->buffer, &a, 6);
    gtk_text_buffer_get_iter_at_line(w->buffer, &b, 8);
    gtk_text_buffer_delete(w->buffer, &a, &b);
    g_assert_true(run_at(w, 7, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "8-8");
    run_at(w, 7, EDITOR_FOLD_OPEN);
    /* A range whose line went is gone */
    gtk_text_buffer_get_iter_at_line(w->buffer, &a, 6);
    gtk_text_buffer_get_iter_at_line(w->buffer, &b, 8);
    gtk_text_buffer_delete(w->buffer, &a, &b); /* the blank line and "int g" */
    g_assert_false(run_at(w, 6, EDITOR_FOLD_CLOSE));
    g_assert_true(run_at(w, 0, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-4");
    /* Read again after the pause: the new text's ranges, a fold kept while
     * its range still starts there */
    gtk_text_buffer_set_text(w->buffer, CODE, -1);
    wait_reading();
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    run_at(w, 7, EDITOR_FOLD_CLOSE);
    gtk_text_buffer_get_iter_at_line(w->buffer, &it, 7);
    gtk_text_buffer_insert(w->buffer, &it, "x;\n", -1); /* g moves down a line */
    gtk_text_buffer_get_iter_at_line(w->buffer, &it, 9);
    gtk_text_buffer_insert(w->buffer, &it, "    c();\n", -1); /* in g: opens it */
    wait_reading();
    assert_hidden(w, "1-4");
    g_assert_true(run_at(w, 8, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-4 9-10");
    world_free(w);
}

static GtkWidget* gutter_of(EditorTab* t) {
    GtkWidget* child = gtk_text_view_get_gutter(GTK_TEXT_VIEW(t->view), GTK_TEXT_WINDOW_LEFT);
    for (GtkWidget* c = child != NULL ? gtk_widget_get_first_child(child) : NULL; c != NULL;
         c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_DRAWING_AREA(c)) return c;
    }
    return NULL;
}

/* A press in the fold column at line */
static void click_fold(World* w, gint line) {
    GtkWidget* g = gutter_of(&w->tab);
    g_assert_nonnull(g);
    GtkGesture* click = NULL;
    GListModel* ctl = gtk_widget_observe_controllers(g);
    for (guint i = 0; i < g_list_model_get_n_items(ctl) && click == NULL; i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c)) click = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(ctl);
    g_assert_nonnull(click);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(w->buffer, &it, line);
    gint y = 0, h = 0, wy = 0;
    gtk_text_view_get_line_yrange(GTK_TEXT_VIEW(w->tab.view), &it, &y, &h);
    gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(w->tab.view), GTK_TEXT_WINDOW_LEFT, 0, y + h / 2, NULL, &wy);
    g_signal_emit_by_name(click, "pressed", 1, (gdouble)(gtk_widget_get_width(g) - DIFF_GUTTER_WIDTH - 2),
                          (gdouble)wy);
}

static void test_gutter(void) {
    if (no_display()) return;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    put(w, 9, 0);
    click_fold(w, 0); /* a range start: folded */
    assert_hidden(w, "1-4");
    g_assert_cmpint(cursor_line(w), ==, 9);
    click_fold(w, 0); /* folded: opened */
    assert_hidden(w, "");
    click_fold(w, 1);
    assert_hidden(w, "2-2");
    click_fold(w, 1);
    /* No range there: the cursor goes to the line */
    click_fold(w, 4);
    assert_hidden(w, "");
    g_assert_cmpint(cursor_line(w), ==, 4);
    /* Released: no fold column any more */
    editor_fold_release(&w->tab);
    put(w, 9, 0);
    click_fold(w, 0);
    assert_hidden(w, "");
    g_assert_cmpint(cursor_line(w), ==, 0);
    editor_fold_release(NULL);
    /* Attached again: the folds kept */
    editor_fold_attach(w->app, &w->tab);
    click_fold(w, 7);
    assert_hidden(w, "8-8");
    world_free(w);
}

static void test_server(void) {
    if (no_display()) return;
    provides = TRUE;
    accept = TRUE;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    assert_events("[provides 1 foldingRangeProvider][request 1 foldingRangeProvider textDocument/foldingRange]");
    g_assert_nonnull(strstr(pending.params, "/canon/main.c"));
    /* Nothing until it answers: its ranges taken */
    g_assert_false(run_at(w, 0, EDITOR_FOLD_CLOSE));
    answer("[{\"startLine\":2,\"endLine\":4}]");
    g_assert_false(run_at(w, 0, EDITOR_FOLD_CLOSE));
    g_assert_true(run_at(w, 2, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "3-4");
    /* Not replaced by a late scan */
    wait_ms(2800);
    g_assert_false(run_at(w, 0, EDITOR_FOLD_CLOSE));
    /* An edit: the pending reading cancelled by the next one */
    gtk_text_buffer_insert_at_cursor(w->buffer, " ", -1);
    wait_reading();
    assert_events("[provides 1 foldingRangeProvider][request 1 foldingRangeProvider textDocument/foldingRange]");
    gtk_text_buffer_insert_at_cursor(w->buffer, " ", -1);
    wait_reading();
    assert_events("[cancel 7][provides 1 foldingRangeProvider][request 1 foldingRangeProvider textDocument/foldingRange]");
    /* A failed answer: the built-in scan at once */
    answer("{\"bad\":1}");
    wait_scans();
    g_assert_true(run_at(w, 0, EDITOR_FOLD_CLOSE));
    run_at(w, 0, EDITOR_FOLD_OPEN);
    /* An answer for older text: dropped */
    gtk_text_buffer_insert_at_cursor(w->buffer, " ", -1);
    wait_reading();
    g_string_truncate(events, 0);
    gtk_text_buffer_insert_at_cursor(w->buffer, " ", -1);
    answer("[{\"startLine\":7,\"endLine\":9}]");
    g_assert_true(run_at(w, 0, EDITOR_FOLD_CLOSE)); /* the scan's ranges kept */
    run_at(w, 0, EDITOR_FOLD_OPEN);
    wait_reading();
    /* No answer: the scan after a while */
    gtk_text_buffer_set_text(w->buffer, "int h(void) {\n    q();\n}\n", -1);
    wait_reading();
    g_assert_false(run_at(w, 0, EDITOR_FOLD_CLOSE));
    wait_scan();
    g_assert_true(run_at(w, 0, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-1");
    pending_drop();
    world_free(w);

    /* Refused: the scan at once */
    accept = FALSE;
    w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    assert_events("[provides 1 foldingRangeProvider][request 1 foldingRangeProvider textDocument/foldingRange]");
    g_assert_true(run_at(w, 0, EDITOR_FOLD_CLOSE));
    world_free(w);
    provides = FALSE;
}

static gboolean key(World* w, guint keyval, GdkModifierType state) {
    return editor_fold_handle_key(&w->tab, keyval, state);
}

static void test_notepad_keys(void) {
    if (no_display()) return;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    g_string_truncate(events, 0);
    const GdkModifierType cs = GDK_CONTROL_MASK | GDK_SHIFT_MASK;
    put(w, 2, 0);
    g_assert_true(key(w, GDK_KEY_braceleft, cs));
    assert_hidden(w, "2-2");
    g_assert_true(key(w, GDK_KEY_bracketleft, cs));
    assert_hidden(w, "1-4");
    g_assert_true(key(w, GDK_KEY_braceright, cs));
    assert_hidden(w, "2-2");
    assert_events("");
    g_assert_true(key(w, GDK_KEY_bracketright, cs)); /* nothing to open on line 0 */
    assert_events("[No fold here]");
    put(w, 1, 0);
    g_assert_true(key(w, GDK_KEY_bracketright, cs));
    assert_hidden(w, "");
    assert_events("");
    /* Not without Ctrl, nor with Alt */
    g_assert_false(key(w, GDK_KEY_braceleft, GDK_SHIFT_MASK));
    g_assert_false(key(w, GDK_KEY_braceleft, cs | GDK_ALT_MASK));
    g_assert_false(key(w, GDK_KEY_bracketleft, GDK_CONTROL_MASK));
    /* The Ctrl+K chords */
    static const struct {
        guint keyval;
        const gchar* hidden;
    } CHORDS[] = {{GDK_KEY_l, "1-4"}, {GDK_KEY_L, ""}, {GDK_KEY_bracketleft, "1-4"}, {GDK_KEY_bracketright, ""},
                  {GDK_KEY_0, "1-4 8-8"}, {GDK_KEY_j, ""}, {GDK_KEY_agrave, "1-4 8-8"}, {GDK_KEY_J, ""}};
    for (gsize i = 0; i < G_N_ELEMENTS(CHORDS); i++) {
        put(w, 0, 0);
        w->st.np_chord_k = TRUE;
        g_assert_true(editor_fold_claims_key(&w->tab, CHORDS[i].keyval, GDK_CONTROL_MASK));
        g_assert_true(key(w, CHORDS[i].keyval, GDK_CONTROL_MASK));
        g_assert_false(w->st.np_chord_k);
        assert_hidden(w, CHORDS[i].hidden);
        assert_events("[]");
    }
    /* Another key ends nothing here; Ctrl+Q is never claimed */
    w->st.np_chord_k = TRUE;
    g_assert_false(editor_fold_claims_key(&w->tab, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_false(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_true(w->st.np_chord_k);
    g_assert_false(editor_fold_claims_key(&w->tab, GDK_KEY_l, 0));
    g_assert_false(editor_fold_claims_key(&w->tab, GDK_KEY_q, GDK_CONTROL_MASK));
    g_assert_false(editor_fold_claims_key(&w->tab, GDK_KEY_Q, GDK_CONTROL_MASK));
    /* A chord with nothing to do */
    put(w, 6, 0);
    g_assert_true(key(w, GDK_KEY_l, GDK_CONTROL_MASK));
    assert_events("[][No fold here]");
    w->st.np_chord_k = FALSE;
    g_assert_false(editor_fold_claims_key(&w->tab, GDK_KEY_l, GDK_CONTROL_MASK));
    /* Modifiers alone, other modes, no state, Org-mode */
    g_assert_false(key(w, GDK_KEY_Control_L, GDK_CONTROL_MASK));
    g_assert_false(key(w, GDK_KEY_ISO_Level3_Shift, 0));
    w->tab.mode = EDITOR_MODE_VIM;
    g_assert_false(key(w, GDK_KEY_braceleft, cs));
    w->st.np_chord_k = TRUE;
    g_assert_false(editor_fold_claims_key(&w->tab, GDK_KEY_l, GDK_CONTROL_MASK));
    w->st.np_chord_k = FALSE;
    w->tab.mode = EDITOR_MODE_ORGMODE;
    g_assert_false(key(w, GDK_KEY_braceleft, cs));
    w->st.np_chord_k = TRUE;
    g_assert_false(editor_fold_claims_key(&w->tab, GDK_KEY_l, GDK_CONTROL_MASK));
    w->tab.mode = EDITOR_MODE_NOTEPAD;
    w->tab.mode_state = NULL;
    g_assert_false(key(w, GDK_KEY_braceleft, cs));
    g_assert_false(editor_fold_claims_key(&w->tab, GDK_KEY_l, GDK_CONTROL_MASK));
    w->tab.mode_state = &w->st;
    g_assert_false(editor_fold_handle_key(NULL, GDK_KEY_braceleft, cs));
    g_assert_false(editor_fold_claims_key(NULL, GDK_KEY_l, GDK_CONTROL_MASK));
    assert_hidden(w, "");
    world_free(w);
}

static gint prefix(World* w) {
    return GPOINTER_TO_INT(g_object_get_data(G_OBJECT(w->tab.view), "editor-fold-prefix"));
}

static void test_emacs_keys(void) {
    if (no_display()) return;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_EMACS);
    g_string_truncate(events, 0);
    const GdkModifierType c = GDK_CONTROL_MASK;
    const GdkModifierType cm = GDK_CONTROL_MASK | GDK_ALT_MASK;
    /* C-c @ C-c: toggle */
    put(w, 0, 0);
    g_assert_false(editor_fold_claims_key(&w->tab, GDK_KEY_c, c));
    g_assert_true(key(w, GDK_KEY_c, c));
    g_assert_true(editor_fold_claims_key(&w->tab, GDK_KEY_at, 0));
    g_assert_true(key(w, GDK_KEY_at, 0));
    g_assert_true(key(w, GDK_KEY_c, c));
    assert_events("[C-c-][C-c @-][]");
    assert_hidden(w, "1-4");
    g_assert_cmpint(prefix(w), ==, 0);
    g_assert_false(editor_fold_claims_key(&w->tab, GDK_KEY_c, c));
    /* Each command after C-c @ */
    static const struct {
        guint keyval;
        GdkModifierType state;
        const gchar* hidden;
        const gchar* events;
    } CMDS[] = {
        {GDK_KEY_e, GDK_CONTROL_MASK, "", "[]"},
        {GDK_KEY_h, GDK_CONTROL_MASK, "1-4", "[]"},
        {GDK_KEY_s, GDK_CONTROL_MASK, "", "[]"},
        {GDK_KEY_d, GDK_CONTROL_MASK, "1-4", "[]"},
        {GDK_KEY_a, GDK_CONTROL_MASK, "", "[]"},
        {GDK_KEY_t, GDK_CONTROL_MASK, "1-4 8-8", "[]"},
        {GDK_KEY_S, GDK_CONTROL_MASK | GDK_ALT_MASK, "", "[]"},
        {GDK_KEY_H, GDK_CONTROL_MASK | GDK_ALT_MASK, "1-4 8-8", "[]"},
        {GDK_KEY_s, GDK_CONTROL_MASK | GDK_ALT_MASK, "", "[]"},
        {GDK_KEY_g, GDK_CONTROL_MASK, "", "[][Quit]"},
        {GDK_KEY_x, 0, "", "[][C-c @: C-c, C-h, C-s, C-M-h or C-M-s]"},
        {GDK_KEY_h, 0, "", "[][C-c @: C-c, C-h, C-s, C-M-h or C-M-s]"},
        {GDK_KEY_h, GDK_ALT_MASK, "", "[][C-c @: C-c, C-h, C-s, C-M-h or C-M-s]"},
    };
    for (gsize i = 0; i < G_N_ELEMENTS(CMDS); i++) {
        put(w, 0, 0);
        editor_fold_emacs_prefix(&w->tab);
        assert_events("[C-c @-]");
        g_assert_true(key(w, CMDS[i].keyval, CMDS[i].state));
        assert_hidden(w, CMDS[i].hidden);
        assert_events(CMDS[i].events);
    }
    (void)cm;
    /* Nothing to do there */
    put(w, 6, 0);
    editor_fold_emacs_prefix(&w->tab);
    g_assert_true(key(w, GDK_KEY_h, c));
    assert_events("[C-c @-][][No fold here]");
    /* C-c then something else, or C-g */
    g_assert_true(key(w, GDK_KEY_c, c));
    g_assert_true(key(w, GDK_KEY_x, 0));
    g_assert_true(key(w, GDK_KEY_c, c));
    g_assert_true(key(w, GDK_KEY_g, c));
    g_assert_true(key(w, GDK_KEY_c, c));
    g_assert_true(key(w, GDK_KEY_at, c));
    assert_events("[C-c-][C-c: C-c @ for folds][C-c-][Quit][C-c-][C-c: C-c @ for folds]");
    g_assert_cmpint(prefix(w), ==, 0);
    /* Not while another prefix or the minibuffer is active, nor with Alt */
    w->st.emacs_prefix = EMACS_PREFIX_NONE + 1;
    g_assert_false(key(w, GDK_KEY_c, c));
    w->st.emacs_prefix = EMACS_PREFIX_NONE;
    w->st.emacs_mini_mode = EMACS_MINI_NONE + 1;
    g_assert_false(key(w, GDK_KEY_c, c));
    w->st.emacs_mini_mode = EMACS_MINI_NONE;
    g_assert_false(key(w, GDK_KEY_c, cm));
    g_assert_false(key(w, GDK_KEY_c, 0));
    /* Modifiers alone keep the prefix */
    g_assert_true(key(w, GDK_KEY_c, c));
    g_assert_false(key(w, GDK_KEY_Shift_L, 0));
    g_assert_false(key(w, GDK_KEY_Hyper_R, 0));
    g_assert_false(key(w, GDK_KEY_ISO_Level3_Shift, 0));
    g_assert_cmpint(prefix(w), !=, 0);
    g_assert_false(editor_fold_claims_key(&w->tab, GDK_KEY_q, c));
    g_assert_true(key(w, GDK_KEY_g, c));
    assert_events("[C-c-][Quit]");
    editor_fold_emacs_prefix(NULL);
    world_free(w);

    /* LaTeX keeps C-c (its own prefix hands C-c @ over); a .bib file not */
    w = world_new("\\begin{x}\n a\n\\end{x}\n", "/p/doc.tex", EDITOR_MODE_EMACS);
    g_assert_false(key(w, GDK_KEY_c, c));
    world_free(w);
    w = world_new("x", "/p/doc.TEX", EDITOR_MODE_EMACS);
    g_assert_false(key(w, GDK_KEY_c, c));
    world_free(w);
    w = world_new("@book{a,\n t = 1\n}\n", "/p/refs.bib", EDITOR_MODE_EMACS);
    g_assert_true(key(w, GDK_KEY_c, c));
    world_free(w);
    w = world_new("x", "/p/REFS.BIB", EDITOR_MODE_EMACS);
    g_assert_true(key(w, GDK_KEY_c, c));
    world_free(w);
    w = world_new("x", "/p/noext", EDITOR_MODE_EMACS);
    g_assert_true(key(w, GDK_KEY_c, c));
    world_free(w);
}

static void test_split(void) {
    if (no_display()) return;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    EditorTab t2;
    EditorModeState st2;
    view_init(w, &t2, &st2, "/p/main.c", EDITOR_MODE_NOTEPAD);
    g_object_ref_sink(t2.view);
    editor_fold_attach(w->app, &t2);
    /* The folds are the buffer's: one per buffer, shared */
    gint tags = gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(w->buffer));
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    assert_hidden(w, "1-4");
    g_assert_true(editor_fold_run(&t2, EDITOR_FOLD_OPEN));
    assert_hidden(w, "");
    g_assert_cmpint(gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(w->buffer)), ==, tags);
    /* The first view gone: the other keeps reading the ranges */
    editor_fold_release(&w->tab);
    w->app->editors = g_list_remove(w->app->editors, &w->tab);
    gtk_text_buffer_set_text(w->buffer, "int h(void) {\n    q();\n}\n", -1);
    wait_reading();
    put(w, 0, 0);
    g_assert_true(editor_fold_run(&t2, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-1");
    /* No tab left: the readings stop */
    w->app->editors = g_list_remove(w->app->editors, &t2);
    gtk_text_buffer_set_text(w->buffer, CODE, -1);
    wait_ms(900);
    g_assert_false(run_at(w, 7, EDITOR_FOLD_CLOSE));
    editor_fold_release(&t2);
    g_object_unref(t2.view);
    g_free(t2.path);
    g_free(t2.name);
    /* No app, no buffer, no view: nothing attached */
    EditorTab none = {0};
    editor_fold_attach(w->app, &none);
    editor_fold_attach(NULL, &w->tab);
    editor_fold_attach(w->app, NULL);
    editor_fold_release(&none);
    world_free(w);
}

/* A reading pending when a view goes: kept while another view shows the
 * buffer; stopped with the last one (its timer read the app, which can be
 * freed before the buffer goes), made again once the buffer is shown */
static void test_last_view(void) {
    if (no_display()) return;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    EditorTab t2;
    EditorModeState st2;
    view_init(w, &t2, &st2, "/p/main.c", EDITOR_MODE_NOTEPAD);
    g_object_ref_sink(t2.view);
    editor_fold_attach(w->app, &t2);
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(w->buffer, &end);
    gtk_text_buffer_insert(w->buffer, &end, " ", -1);
    gint r0 = readings;
    editor_fold_release(&t2);
    w->app->editors = g_list_remove(w->app->editors, &t2);
    wait_reading();
    g_assert_cmpint(readings, >, r0);
    gtk_text_buffer_get_end_iter(w->buffer, &end);
    gtk_text_buffer_insert(w->buffer, &end, " ", -1);
    r0 = readings;
    editor_fold_release(&w->tab);
    wait_ms(900);
    g_assert_cmpint(readings, ==, r0);
    editor_fold_attach(w->app, &w->tab);
    wait_reading();
    g_assert_cmpint(readings, >, r0);
    g_object_unref(t2.view);
    g_free(t2.path);
    g_free(t2.name);
    world_free(w);
}

/* The main loop run until cond is set or the monotonic time until */
static void loop_until(const gboolean* cond, gint64 until) {
    while ((cond == NULL || !*cond) && g_get_monotonic_time() < until) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void reset(World* w) {
    editor_fold_run(&w->tab, EDITOR_FOLD_OPEN_EVERYTHING);
    gtk_text_buffer_set_text(w->buffer, CODE, -1);
    wait_reading();
}

static void insert_at(World* w, gint line, gint offset, const gchar* text) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(w->buffer, &it, line, offset);
    gtk_text_buffer_insert(w->buffer, &it, text, -1);
}

static void delete_lines(World* w, gint from, gint from_offset, gint to, gint to_offset) {
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_line_offset(w->buffer, &a, from, from_offset);
    gtk_text_buffer_get_iter_at_line_offset(w->buffer, &b, to, to_offset);
    gtk_text_buffer_delete(w->buffer, &a, &b);
}

static void test_ranges_moved(void) {
    if (no_display()) return;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    /* A line break typed inside a range's first line: its start stays */
    insert_at(w, 7, 4, "\n");
    g_assert_true(run_at(w, 7, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "8-9");
    reset(w);
    /* In its last line: its end moves down */
    insert_at(w, 4, 4, "\n");
    g_assert_true(run_at(w, 0, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-5");
    reset(w);
    /* Lines removed up to a range's line: the range goes with them */
    delete_lines(w, 5, 0, 7, 0);
    g_assert_false(run_at(w, 5, EDITOR_FOLD_CLOSE));
    reset(w);
    /* A range's end removed: it ends where the removal starts */
    delete_lines(w, 3, 0, 7, 0);
    g_assert_true(run_at(w, 0, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-3");
    reset(w);
    /* Text typed just after a fold's hidden lines: it stays */
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    insert_at(w, 5, 0, " ");
    assert_hidden(w, "1-4");
    /* A line break on a fold's line: the hidden text moves with it until
     * the next reading, which counts the fold's lines again */
    insert_at(w, 0, 13, "\n");
    assert_hidden(w, "2-5");
    click_fold(w, 7); /* no fold there: the cursor moved, nothing redone */
    assert_hidden(w, "2-5");
    wait_reading();
    assert_hidden(w, "1-5");
    world_free(w);

    /* A line joined into a range's first line: the range is gone */
    w = world_new("x = 1\ndef g():\n    a\n    b\n    c\n", "/p/tool.py", EDITOR_MODE_NOTEPAD);
    delete_lines(w, 0, 4, 1, 3);
    g_assert_false(run_at(w, 0, EDITOR_FOLD_CLOSE));
    world_free(w);
}

static void test_folds_more(void) {
    if (no_display()) return;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    /* Over a fold and back up from below it */
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    put(w, 0, 0);
    put(w, 1, 0);
    g_assert_cmpint(cursor_line(w), ==, 5);
    put(w, 4, 0);
    g_assert_cmpint(cursor_line(w), ==, 0);
    assert_hidden(w, "1-4");
    /* Into its first or last hidden line from elsewhere: opened */
    put(w, 8, 0);
    put(w, 1, 0);
    assert_hidden(w, "");
    g_assert_cmpint(cursor_line(w), ==, 1);
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    put(w, 8, 0);
    put(w, 4, 0);
    assert_hidden(w, "");
    g_assert_cmpint(cursor_line(w), ==, 4);
    /* A hidden cursor goes to the outermost fold's line */
    put(w, 2, 0);
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_CLOSE_EVERYTHING));
    g_assert_cmpint(cursor_line(w), ==, 0);
    /* Closed twice: one fold, opened once */
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_CLOSE_EVERYTHING));
    g_assert_true(run_at(w, 0, EDITOR_FOLD_OPEN));
    assert_hidden(w, "2-2 8-8");
    /* All levels opened: only the folds inside */
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_CLOSE_EVERYTHING));
    g_assert_true(run_at(w, 0, EDITOR_FOLD_OPEN_ALL_LEVELS));
    assert_hidden(w, "8-8");
    editor_fold_run(&w->tab, EDITOR_FOLD_OPEN_EVERYTHING);
    world_free(w);
}

/* The fold column of the gutter at line, drawn: its pixels (RGBA) */
static GBytes* fold_cell(World* w, gint line) {
    GtkWidget* g = gutter_of(&w->tab);
    GdkPaintable* p = gtk_widget_paintable_new(g);
    GtkSnapshot* snap = gtk_snapshot_new();
    gint width = gtk_widget_get_width(g), height = gtk_widget_get_height(g);
    gdk_paintable_snapshot(p, snap, width, height);
    GskRenderNode* node = gtk_snapshot_free_to_node(snap);
    g_assert_nonnull(node);
    GskRenderer* r = gtk_native_get_renderer(gtk_widget_get_native(g));
    GdkTexture* tex = gsk_renderer_render_texture(r, node, &GRAPHENE_RECT_INIT(0, 0, width, height));
    gint tw = gdk_texture_get_width(tex), th = gdk_texture_get_height(tex);
    guchar* px = g_malloc((gsize)tw * th * 4);
    gdk_texture_download(tex, px, (gsize)tw * 4);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(w->buffer, &it, line);
    gint y = 0, h = 0, wy = 0;
    gtk_text_view_get_line_yrange(GTK_TEXT_VIEW(w->tab.view), &it, &y, &h);
    gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(w->tab.view), GTK_TEXT_WINDOW_LEFT, 0, y, NULL, &wy);
    GByteArray* out = g_byte_array_new();
    gint x0 = MAX(0, tw - DIFF_GUTTER_WIDTH - 10), x1 = MAX(0, tw - DIFF_GUTTER_WIDTH);
    for (gint row = MAX(0, wy); row < MIN(th, wy + h); row++) {
        g_byte_array_append(out, px + ((gsize)row * tw + x0) * 4, (guint)(x1 - x0) * 4);
    }
    g_free(px);
    g_object_unref(tex);
    gsk_render_node_unref(node);
    g_object_unref(p);
    return g_byte_array_free_to_bytes(out);
}

static void test_reading_more(void) {
    if (no_display()) return;
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    /* A closed fold drawn otherwise than an open one */
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    put(w, 9, 0);
    wait_ms(100);
    GBytes* closed = fold_cell(w, 0);
    GBytes* open = fold_cell(w, 7);
    g_assert_cmpuint(g_bytes_get_size(closed), >, 0);
    g_assert_cmpuint(g_bytes_get_size(closed), ==, g_bytes_get_size(open));
    g_assert_false(g_bytes_equal(open, closed));
    g_bytes_unref(open);
    g_bytes_unref(closed);
    editor_fold_run(&w->tab, EDITOR_FOLD_OPEN_EVERYTHING);
    /* Read again only after the pause */
    g_string_truncate(events, 0);
    gtk_text_buffer_insert_at_cursor(w->buffer, " ", -1);
    wait_ms(100); /* the pause is 600 ms */
    assert_events("");
    wait_reading();
    assert_events("[provides 1 foldingRangeProvider]");
    /* The reading is the buffer's tab's, not the first tab's */
    GtkTextBuffer* other = gtk_text_buffer_new(NULL);
    EditorTab decoy = {0};
    decoy.path = (gchar*)"/p/notes.md";
    decoy.buffer = other;
    w->app->editors = g_list_prepend(w->app->editors, &decoy);
    gtk_text_buffer_insert_at_cursor(w->buffer, " ", -1);
    wait_reading();
    g_assert_true(provides_tab == &w->tab);
    g_assert_true(run_at(w, 0, EDITOR_FOLD_CLOSE));
    w->app->editors = g_list_remove(w->app->editors, &decoy);
    g_object_unref(other);
    world_free(w);
}

static void test_server_late(void) {
    if (no_display()) return;
    provides = TRUE;
    accept = TRUE;
    /* The built-in scan started past the wait, the answer before its
     * result: the answer kept */
    World* w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    g_assert_nonnull(pending.func);
    scan_started = FALSE;
    loop_until(&scan_started, pending_at + 2500 * 1000 + WAIT_CAP_US);
    g_assert_true(scan_started);
    answer("[{\"startLine\":7,\"endLine\":9}]");
    wait_scans(); /* the scan's result comes after the answer */
    g_assert_false(run_at(w, 0, EDITOR_FOLD_CLOSE));
    g_assert_true(run_at(w, 7, EDITOR_FOLD_CLOSE));
    world_free(w);
    /* Answered before the wait ends, then an edit: no scan at the end of
     * the wait */
    w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    g_assert_nonnull(pending.func);
    scan_started = FALSE;
    loop_until(NULL, pending_at + 2200 * 1000);
    /* Under load the answer may come past the wait (2.5 s): then the scan
     * has run, and this case cannot be told */
    gboolean in_time = !scan_started && g_get_monotonic_time() < pending_at + 2400 * 1000;
    answer("[{\"startLine\":7,\"endLine\":9}]");
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(w->buffer, &end);
    gtk_text_buffer_insert(w->buffer, &end, " ", -1);
    loop_until(NULL, pending_at + 2750 * 1000);
    if (in_time) g_assert_false(run_at(w, 0, EDITOR_FOLD_CLOSE));
    else g_test_message("answered past the wait: not checked");
    world_free(w);
    /* Overlapping ranges: a hidden cursor goes to its fold's line, even
     * one another fold hides */
    w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    answer("[{\"startLine\":0,\"endLine\":2},{\"startLine\":1,\"endLine\":5}]");
    put(w, 4, 0);
    g_assert_true(editor_fold_run(&w->tab, EDITOR_FOLD_CLOSE_EVERYTHING));
    assert_hidden(w, "1-5");
    g_assert_cmpint(cursor_line(w), ==, 1);
    world_free(w);
    provides = FALSE;
    accept = FALSE;
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    events = g_string_new(NULL);
    g_test_add_func("/editor_fold/commands", test_commands);
    g_test_add_func("/editor_fold/cursor", test_cursor);
    g_test_add_func("/editor_fold/edits", test_edits);
    g_test_add_func("/editor_fold/gutter", test_gutter);
    g_test_add_func("/editor_fold/server", test_server);
    g_test_add_func("/editor_fold/notepad_keys", test_notepad_keys);
    g_test_add_func("/editor_fold/emacs_keys", test_emacs_keys);
    g_test_add_func("/editor_fold/split", test_split);
    g_test_add_func("/editor_fold/last_view", test_last_view);
    g_test_add_func("/editor_fold/ranges_moved", test_ranges_moved);
    g_test_add_func("/editor_fold/folds_more", test_folds_more);
    g_test_add_func("/editor_fold/reading_more", test_reading_more);
    g_test_add_func("/editor_fold/server_late", test_server_late);
    return g_test_run();
}

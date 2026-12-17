/* Differential test of preview_symbols (tools/rust_difftest.sh
 * src/preview/preview_symbols.c), on the frame of gtk_side.h.
 *
 * What a scan finds is seen in the tag bar (preview_tagbar, the same Rust
 * on both sides) it hands its symbols to: each round a text view of 120
 * lines in a window with the tag bar beside it (shown), the preview's
 * cancellable set (or NULL a tenth of the rounds). Random steps: one to
 * three scans started (names of C, Python, Rust, JavaScript, Markdown,
 * a Makefile, a script without extension (its language from its first
 * line), none; texts with functions, classes, structs, prototypes,
 * nothing, NULL; first lines 0, 3, 40, -1), at times the preview's
 * cancellable cancelled, or replaced by another, right after (always
 * replaced before another scan of the same preview: the two would end in
 * either order); a NULL
 * AppData. The loop then runs until the tag bar's rows stay the same for
 * 300 ms. Compared after each step: the tag bar's widget tree, its rows'
 * count, the line and column each row moves the cursor to when activated,
 * messages.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/preview_symbols.h"
#include "preview/preview_tagbar.h"
#include "gtk_side.h"

void c_preview_symbols_start(AppData* app, const gchar* name, const gchar* text, gint first_line);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const NAMES[] = { "a.c", "b.py", "c.rs", "d.js", "e.md", "Makefile", "f.h", "script", NULL };
static const gchar* const TEXTS[] = {
    "int main(void) {\n    return 0;\n}\n\nstatic int helper(int a, char* b) {\n    return a;\n}\nint proto(void);\n",
    "struct point { int x; int y; };\ntypedef struct point Point;\nenum color { RED, GREEN };\n#define MAX 3\n",
    "class Shape:\n    def area(self):\n        return 0\n\ndef main():\n    pass\n\nasync def fetch(url):\n    pass\n",
    "fn main() {\n}\n\npub struct Thing {\n    a: i32,\n}\n\nimpl Thing {\n    pub fn new() -> Self { Thing { a: 1 } }\n}\n",
    "function f(a, b) {\n  return a + b;\n}\nclass K {\n  m() {}\n}\nconst g = () => 1;\n",
    "# Title\n\nSome text\n\n## Section\n",
    "all: build\n\nbuild:\n\tcc -o x x.c\n",
    "",
    "no symbols here\njust words\n",
    "#!/usr/bin/env python3\ndef run():\n    pass\n",
    NULL,
};
static const gint FIRST[] = { 0, 3, 40, -1 };

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* view;
    GtkWidget* paned;
} World;

static gchar* rows(World* w) {
    GString* s = g_string_new(NULL);
    GtkWidget* list = preview_tagbar_list(w->app);
    if (list == NULL) {
        g_string_append(s, "no list\n");
        return g_string_free(s, FALSE);
    }
    GtkSelectionModel* model = gtk_list_view_get_model(GTK_LIST_VIEW(list));
    g_string_append_printf(s, "rows %u available %d\n", g_list_model_get_n_items(G_LIST_MODEL(model)),
                           preview_tagbar_available(w->app));
    return g_string_free(s, FALSE);
}

/* Run the loop until the rows stay the same for 300 ms (5 s at most) */
static void wait_rows(World* w) {
    gchar* last = rows(w);
    gint64 since = g_get_monotonic_time();
    gint64 cap = since + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() - since < 300 * 1000 && g_get_monotonic_time() < cap) {
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        g_usleep(2000);
        gchar* now = rows(w);
        if (strcmp(now, last) != 0) since = g_get_monotonic_time();
        g_free(last);
        last = now;
    }
    g_free(last);
    gtk_side_wait(w->win, 20);
}

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    gchar* dump = widget_dump(w->paned);
    g_string_append(s, dump);
    g_free(dump);
    gchar* r = rows(w);
    g_string_append(s, r);
    g_free(r);
    return g_string_free(s, FALSE);
}

/* The line each row moves the cursor to */
static void activate_all(World* w, GString* s) {
    GtkWidget* list = preview_tagbar_list(w->app);
    if (list == NULL) return;
    GListModel* model = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    g_string_append(s, "lines");
    for (guint i = 0; i < g_list_model_get_n_items(model); i++) {
        g_signal_emit_by_name(list, "activate", i);
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_insert(b));
        g_string_append_printf(s, " %d:%d", gtk_text_iter_get_line(&it), gtk_text_iter_get_line_offset(&it));
    }
    g_string_append_c(s, '\n');
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = { 0 };
        w.app = g_new0(AppData, 1);
        w.app->settings.preview_tagbar = TRUE;
        w.app->editor_tagbar_width = 260; /* rows laid out: their texts compared */
        if (gtk_side_pick(10) > 0) w.app->preview_cancellable = g_cancellable_new();
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 800, 400);
        w.view = gtk_text_view_new();
        GtkWidget* sw = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), w.view);
        w.paned = preview_tagbar_wrap(w.app, sw, w.view);
        gtk_window_set_child(GTK_WINDOW(w.win), w.paned);
        GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
        GString* text = g_string_new(NULL);
        for (gint i = 0; i < 120; i++) g_string_append_printf(text, "line %d\n", i);
        gtk_text_buffer_set_text(buffer, text->str, -1);
        g_string_free(text, TRUE);
        g_object_ref(buffer);
        GtkAdjustment* vadj = g_object_ref(gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w.view)));
        gtk_window_present(GTK_WINDOW(w.win));
        preview_tagbar_set_shown(w.app, TRUE);
        gtk_side_set_state(state, &w);
        gtk_side_wait(w.win, 100);
        gint steps = 2 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint starts = 1 + gtk_side_pick(3);
            gboolean shared = FALSE; /* a scan running with the preview's cancellable */
            for (gint k = 0; k < starts; k++) {
                /* Two scans of the same preview end in either order: the
                 * preview replaced in between (the first one dropped) */
                if (shared && w.app->preview_cancellable != NULL) {
                    g_string_append(s, "replaced before\n");
                    g_clear_object(&w.app->preview_cancellable);
                    w.app->preview_cancellable = g_cancellable_new();
                }
                /* Half the time a name and a text of the same language */
                static const gchar* const PAIRED[] = { "a.c", "f.h", "b.py", "c.rs", "d.js", "script" };
                static const gint PAIRED_TEXT[] = { 0, 1, 2, 3, 4, 9 };
                gboolean paired = gtk_side_pick(2) == 0;
                gint pi = gtk_side_pick(G_N_ELEMENTS(PAIRED));
                const gchar* name = paired ? PAIRED[pi] : GTK_SIDE_SOME(NAMES);
                gint t = paired ? PAIRED_TEXT[pi] : gtk_side_pick(G_N_ELEMENTS(TEXTS));
                gint first = FIRST[gtk_side_pick(G_N_ELEMENTS(FIRST))];
                gboolean null_app = gtk_side_pick(15) == 0;
                g_string_append_printf(s, "start %s text %d first %d%s\n", name ? name : "NULL", t, first,
                                       null_app ? " (no app)" : "");
                CALL(preview_symbols_start)(null_app ? NULL : w.app, name, TEXTS[t], first);
                shared = !null_app;
                gint after = gtk_side_pick(6);
                if (after == 0 && w.app->preview_cancellable != NULL) {
                    g_string_append(s, "cancelled\n");
                    g_cancellable_cancel(w.app->preview_cancellable);
                    g_clear_object(&w.app->preview_cancellable);
                    w.app->preview_cancellable = g_cancellable_new();
                    shared = FALSE;
                } else if (after == 1 && w.app->preview_cancellable != NULL) {
                    g_string_append(s, "replaced\n");
                    g_clear_object(&w.app->preview_cancellable);
                    w.app->preview_cancellable = g_cancellable_new();
                    shared = FALSE;
                }
            }
            wait_rows(&w);
            activate_all(&w, s);
            gtk_side_wait(w.win, 100);
            gchar* st = state(&w);
            g_string_append(s, st);
            g_free(st);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        gtk_side_set_state(NULL, NULL);
        if (w.app->preview_cancellable != NULL) g_cancellable_cancel(w.app->preview_cancellable);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
        g_object_unref(buffer);
        g_object_unref(vadj);
        g_clear_object(&w.app->preview_cancellable);
        /* app kept: a scan still running reads it */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "preview_symbols", run);
}

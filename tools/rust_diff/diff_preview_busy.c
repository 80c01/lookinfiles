/* Differential test of preview_busy (tools/rust_difftest.sh
 * src/preview/preview_busy.c), on the frame of gtk_side.h.
 *
 * Each round: a label (the preview) wrapped by preview_busy_wrap() in a
 * window shown or not, attached to an AppData (or an AppData without a
 * notice, a third of the rounds: every call is a no-op there), three
 * cancellables. 4 to 14 random steps: start (a name, NULL too; a
 * cancellable, NULL or a cancelled one too), stop, a cancellable
 * cancelled (and replaced by a new one), a wait shorter than the 150 ms
 * delay (40 ms) or past it (300 ms), show_then (its function records
 * its call and returns FALSE, its destroy records its call; data NULL
 * sometimes, destroy NULL sometimes), learn (each kind, 1 KB to 4 MB, on
 * the shown or hidden window), expect_slow, the window shown or hidden.
 * Compared after each step: the wrap's widget tree (the notice's
 * visibility, the label's text), the preview's opacity, whether the
 * spinner spins, the calls of the then functions and their destroys,
 * expect_slow of every kind for sizes from 0 to 1 TB (once a display was
 * measured, the learnt cost is this machine's timing: only 0 bytes and
 * 1 TB are compared then).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/preview_busy.h"
#include "gtk_side.h"

GtkWidget* c_preview_busy_wrap(GtkWidget* content);
void c_preview_busy_attach(AppData* app, GtkWidget* wrap);
void c_preview_busy_start(AppData* app, const gchar* name, GCancellable* cancellable);
void c_preview_busy_stop(AppData* app);
gboolean c_preview_busy_expect_slow(PreviewDisplay kind, gsize bytes);
void c_preview_busy_learn(AppData* app, PreviewDisplay kind, gsize bytes, gint64 start_us);
void c_preview_busy_show_then(AppData* app, const gchar* name, GCancellable* cancellable, GSourceFunc then,
                              gpointer data, GDestroyNotify destroy);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gint next_then;

static gboolean on_then(gpointer data) {
    g_string_append_printf(events, " then%d", data != NULL ? *(gint*)data : -1);
    return FALSE;
}

static void on_destroy(gpointer data) {
    g_string_append_printf(events, " destroy%d", *(gint*)data);
    g_free(data);
}

static const gchar* const names[] = { "a.txt", "big file.md", "ünïcödé.pdf", "", "very long name of a file that is being rendered right now.html" };
static const gsize sizes[] = { 0, 1024, 4095, 4096, 100000, 1 << 20, 4 << 20, 100 << 20, G_GUINT64_CONSTANT(1) << 40 };

typedef struct {
    GtkWidget* win;
    GtkWidget* content;
    GtkWidget* wrap;
    AppData* app;
    gboolean learned;
} World;

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    gchar* dump = widget_dump(w->wrap);
    g_string_append(s, dump);
    g_free(dump);
    GtkWidget* spinner = widget_dump_nth(w->wrap, GTK_TYPE_SPINNER, 0);
    g_string_append_printf(s, "opacity %.2f spinning %d mapped %d\n", gtk_widget_get_opacity(w->content),
                           spinner != NULL ? gtk_spinner_get_spinning(GTK_SPINNER(spinner)) : -1,
                           gtk_widget_get_mapped(w->content));
    g_string_append_printf(s, "events%s\n", events->str);
    return g_string_free(s, FALSE);
}

static void slow_state(World* w, GString* s) {
    g_string_append(s, "slow");
    for (gint kind = 0; kind <= PREVIEW_DISPLAY_RENDERED; kind++) {
        for (guint i = 0; i < G_N_ELEMENTS(sizes); i++) {
            if (w->learned && sizes[i] != 0 && sizes[i] != (G_GUINT64_CONSTANT(1) << 40)) continue;
            g_string_append_printf(s, " %d", CALL(preview_busy_expect_slow)((PreviewDisplay)kind, sizes[i]));
        }
    }
    g_string_append_c(s, '\n');
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = { 0 };
        w.app = g_new0(AppData, 1);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 500, 300);
        w.content = gtk_label_new("the previous preview");
        w.wrap = CALL(preview_busy_wrap)(w.content);
        gtk_window_set_child(GTK_WINDOW(w.win), w.wrap);
        if (gtk_side_pick(3) > 0) CALL(preview_busy_attach)(w.app, w.wrap);
        gboolean shown = gtk_side_pick(4) > 0;
        if (shown) gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state, &w);
        gtk_side_wait(w.win, 60);
        GCancellable* cancel[3];
        for (gint i = 0; i < 3; i++) cancel[i] = g_cancellable_new();
        g_string_truncate(events, 0);
        GString* s = g_string_new(NULL);
        slow_state(&w, s);
        gchar* st = state(&w);
        g_string_append(s, st);
        g_free(st);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 4 + gtk_side_pick(11);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            g_string_truncate(events, 0);
            gint what = gtk_side_pick(12);
            gint k = gtk_side_pick(3);
            GCancellable* c = gtk_side_pick(8) == 0 ? NULL : cancel[k];
            g_string_append_printf(s, "step %d on %d%s: ", what, k, c == NULL ? " (NULL)" : "");
            gint wait = 40;
            switch (what) {
            case 0:
            case 1: {
                const gchar* name = gtk_side_pick(10) == 0 ? NULL : GTK_SIDE_SOME(names);
                g_string_append_printf(s, "start %s", name != NULL ? name : "(null)");
                CALL(preview_busy_start)(w.app, name, c);
                break;
            }
            case 2:
                g_string_append(s, "stop");
                CALL(preview_busy_stop)(w.app);
                break;
            case 3:
                g_string_append(s, "cancel");
                g_cancellable_cancel(cancel[k]);
                g_object_unref(cancel[k]);
                cancel[k] = g_cancellable_new();
                break;
            case 4:
                g_string_append(s, "cancel, kept");
                g_cancellable_cancel(cancel[k]);
                break;
            case 5:
            case 6:
                g_string_append(s, "wait 300");
                wait = 300;
                break;
            case 7:
            case 8: {
                const gchar* name = GTK_SIDE_SOME(names);
                gint* n = g_new(gint, 1);
                *n = next_then++;
                gboolean with_data = gtk_side_pick(6) > 0, with_destroy = gtk_side_pick(6) > 0;
                g_string_append_printf(s, "show_then %s %d data %d destroy %d", name, *n, with_data, with_destroy);
                if (!with_data || !with_destroy) {
                    gint keep = *n;
                    g_free(n);
                    n = with_data ? g_new(gint, 1) : NULL;
                    if (n != NULL) *n = keep;
                }
                /* data without destroy: kept for ever (a small leak of the harness) */
                CALL(preview_busy_show_then)(w.app, name, c, on_then, n, with_destroy && n != NULL ? on_destroy : NULL);
                wait = gtk_side_pick(2) ? 40 : 200;
                break;
            }
            case 9: {
                PreviewDisplay kind = (PreviewDisplay)gtk_side_pick(3);
                gsize bytes = sizes[1 + gtk_side_pick(6)];
                g_string_append_printf(s, "learn %d %zu", kind, bytes);
                CALL(preview_busy_learn)(w.app, kind, bytes, g_get_monotonic_time() - 1000 * gtk_side_pick(50));
                if (bytes >= 4096 && w.app->preview_busy != NULL && gtk_widget_get_mapped(w.content)) w.learned = TRUE;
                wait = 100;
                break;
            }
            case 10:
                shown = !shown;
                g_string_append_printf(s, "window %s", shown ? "shown" : "hidden");
                gtk_widget_set_visible(w.win, shown);
                wait = 100;
                break;
            default:
                g_string_append(s, "nothing");
                break;
            }
            gtk_side_wait(w.win, wait);
            g_string_append_c(s, '\n');
            slow_state(&w, s);
            st = state(&w);
            g_string_append(s, st);
            g_free(st);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        CALL(preview_busy_stop)(w.app);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
        for (gint i = 0; i < 3; i++) g_object_unref(cancel[i]);
        /* w.app kept: a pending source of a destroyed notice is gone with it */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "preview_busy", run);
}

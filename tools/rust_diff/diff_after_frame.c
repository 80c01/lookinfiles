/* Differential test of after_frame (tools/rust_difftest.sh
 * src/widgets/after_frame.c), run under xvfb-run: the old C
 * (c_after_frame_*) and the Rust, each with a window of its own (its own
 * frame clock: a redraw one side forgets is not asked by the other),
 * shown, or shown then hidden (no frames: the wait runs out), plus a widget
 * of no window and NULL. Each round 1 to 4 requests on both sides with
 * the same random arguments: the widget, the wait (0 ms, or 1 to 20 ms
 * where no frame comes; 0 ms or long where frames come), the function's
 * return value, data NULL or not, destroy NULL or not; cancelled at once,
 * at the next frame of its window (after the handlers of the frame: its
 * run is then waiting in an idle), or never; then the main loop runs until
 * every request is over. Compared, request by request
 * (the order between requests on different windows depends on time: a
 * short wait against a frame): the handle returned NULL or not, its run,
 * destroy and cancel in order, each with the number of frames its window
 * had painted by then; the runs of requests without data, by side.
 *
 * usage: run <rounds> <seed> (SHOW=1: print the Rust log of each round) */
#include "widgets/after_frame.h"
#include "widget_dump.h"

AfterFrame* c_after_frame_new(GtkWidget* widget, guint max_wait_ms, GSourceFunc fn, gpointer data,
                              GDestroyNotify destroy);
void c_after_frame_cancel(AfterFrame* af);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) g_print("DIFF %s round %u\n  C:    %.1500s\n  Rust: %.1500s\n", what, round, c, r);
    }
}

/* A side: its windows, its frames and its log */
typedef struct {
    GtkWidget* shown;  /* a label in a presented window */
    GtkWidget* hidden; /* a label in a window shown then hidden */
    GtkWidget* loose;  /* a label of no window */
    gint frames[2]; /* painted by the shown window, the hidden one */
    GString* log;
    gint null_open; /* requests without data not run yet */
    GString* null_log;
} Side;

static Side sides[2];

enum { PENDING, RAN, CANCELLED };

typedef struct {
    gint side, id;
    gboolean ret;
    gint state;
    gint* frames; /* of its window */
    gint base;    /* its frames when made: logged relative to it */
    gboolean cancel_on_paint;
    AfterFrame* handle;
    GString* log;
} Req;

/* The requests to cancel at the next frame of their window */
static GPtrArray* on_paint_cancels;

static void on_paint(GdkFrameClock* clock, gpointer data) {
    (void)clock;
    (*(gint*)data)++;
}

static gboolean on_run(gpointer data) {
    Req* r = data;
    g_string_append_printf(r->log, " run@%d", *r->frames - r->base);
    r->state = RAN;
    return r->ret;
}

/* Without data: which request is not known, the side is */
static gboolean run_null(gint k) {
    g_string_append_printf(sides[k].null_log, " run-null");
    sides[k].null_open--;
    return k == 0;
}

static gboolean on_run_null_c(gpointer data) {
    g_assert_null(data);
    return run_null(0);
}

static gboolean on_run_null_rust(gpointer data) {
    g_assert_null(data);
    return run_null(1);
}

static void on_destroy(gpointer data) {
    Req* r = data;
    g_string_append_printf(r->log, " destroy@%d", *r->frames - r->base);
}

/* After the handlers of the frame (the request's own among them: its run
 * is then waiting in an idle) */
static void cancel_painted(GdkFrameClock* clock, gpointer data) {
    (void)clock;
    gint* frames = data;
    for (guint i = 0; i < on_paint_cancels->len; i++) {
        Req* r = g_ptr_array_index(on_paint_cancels, i);
        if (r->frames != frames) continue;
        g_ptr_array_remove_index(on_paint_cancels, i--);
        if (r->state != PENDING) continue;
        g_string_append_printf(r->log, " cancel-on-paint@%d", *r->frames - r->base);
        (r->side == 0 ? c_after_frame_cancel : after_frame_cancel)(r->handle);
        r->state = CANCELLED;
    }
}

static void make_side(Side* s) {
    s->log = g_string_new(NULL);
    s->null_log = g_string_new(NULL);
    s->shown = gtk_label_new("shown");
    GtkWidget* win = widget_dump_window(s->shown);
    g_signal_connect(gtk_widget_get_frame_clock(win), "after-paint", G_CALLBACK(on_paint), &s->frames[0]);
    g_signal_connect_after(gtk_widget_get_frame_clock(win), "after-paint", G_CALLBACK(cancel_painted), &s->frames[0]);
    /* Shown then hidden: realized, a frame clock, no frames */
    s->hidden = gtk_label_new("hidden");
    GtkWidget* hid = widget_dump_window(s->hidden);
    gtk_widget_set_visible(hid, FALSE);
    widget_dump_settle();
    g_assert_nonnull(gtk_widget_get_frame_clock(s->hidden));
    g_signal_connect(gtk_widget_get_frame_clock(hid), "after-paint", G_CALLBACK(on_paint), &s->frames[1]);
    g_signal_connect_after(gtk_widget_get_frame_clock(hid), "after-paint", G_CALLBACK(cancel_painted), &s->frames[1]);
    s->loose = g_object_ref_sink(gtk_label_new("loose"));
}

static gboolean any_open(Req* reqs[2][4], AfterFrame* handles[2][4], gint n) {
    (void)handles;
    for (gint k = 0; k < 2; k++) {
        if (sides[k].null_open > 0) return TRUE;
        for (gint i = 0; i < n; i++) {
            if (reqs[k][i]->handle != NULL && reqs[k][i]->state == PENDING) return TRUE;
        }
    }
    return FALSE;
}

static void test_one(guint round) {
    gint n = 1 + pick(4);
    Req* reqs[2][4];
    AfterFrame* handles[2][4];
    for (gint k = 0; k < 2; k++) {
        g_string_truncate(sides[k].log, 0);
        g_string_truncate(sides[k].null_log, 0);
    }
    for (gint i = 0; i < n; i++) {
        gint where = pick(8);
        guint wait = 0;
        if (where >= 2 && where < 5) wait = pick(3) == 0 ? 0 : 1000;
        else if (where >= 5) wait = pick(3) == 0 ? 0 : 1 + pick(20);
        gboolean ret = pick(2), with_data = pick(5) > 0, with_destroy = pick(4) > 0;
        /* At once, at the next frame of its window, or never. Without data
         * a request cannot be told run or not: at once or never */
        gint cancel = pick(4);
        if (cancel == 1 && !with_data) cancel = 2;
        for (gint k = 0; k < 2; k++) {
            Side* s = &sides[k];
            GtkWidget* w = where == 0 ? NULL : where == 1 ? s->loose : where < 5 ? s->shown : s->hidden;
            Req* r = g_new0(Req, 1);
            r->side = k;
            r->id = i;
            r->ret = ret;
            r->frames = &s->frames[where >= 5 ? 1 : 0];
            r->base = *r->frames;
            r->log = g_string_new(NULL);
            reqs[k][i] = r;
            GSourceFunc fn = with_data ? on_run : k == 0 ? on_run_null_c : on_run_null_rust;
            if (k == 0) handles[k][i] = c_after_frame_new(w, wait, fn, with_data ? r : NULL, with_destroy ? on_destroy : NULL);
            else handles[k][i] = after_frame_new(w, wait, fn, with_data ? r : NULL, with_destroy ? on_destroy : NULL);
            static const gchar* const WHERE[] = {"null", "loose", "shown", "shown", "shown", "hidden", "hidden", "hidden"};
            r->handle = handles[k][i];
            g_string_append_printf(r->log, "new(%s,%u,%s%s):%s", WHERE[where], wait, with_data ? "data" : "-",
                                   with_destroy ? ",destroy" : "", handles[k][i] != NULL ? "handle" : "NULL");
            if (handles[k][i] == NULL) continue;
            if (cancel == 0) {
                g_string_append_printf(r->log, " cancel@%d", *r->frames - r->base);
                (k == 0 ? c_after_frame_cancel : after_frame_cancel)(handles[k][i]);
                r->state = CANCELLED;
            } else if (!with_data) {
                s->null_open++;
                r->state = RAN;
            } else if (cancel == 1) {
                g_ptr_array_add(on_paint_cancels, r);
            }
        }
    }
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (any_open(reqs, handles, n)) {
        if (g_get_monotonic_time() > end) {
            g_string_append(sides[0].log, " TIMEOUT");
            break;
        }
        g_main_context_iteration(NULL, FALSE);
    }
    g_ptr_array_set_size(on_paint_cancels, 0);
    widget_dump_settle();
    /* Each request on its own (the order between requests on different
     * windows depends on time: a short wait against a frame) */
    for (gint k = 0; k < 2; k++) {
        for (gint i = 0; i < n; i++) {
            g_string_append_printf(sides[k].log, " %d:%s;", i, reqs[k][i]->log->str);
            g_string_free(reqs[k][i]->log, TRUE);
            g_free(reqs[k][i]);
        }
        g_string_append(sides[k].log, sides[k].null_log->str);
    }
    if (g_getenv("SHOW") != NULL) g_print("round %u:%s\n", round, sides[1].log->str);
    same("log", round, sides[0].log->str, sides[1].log->str);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    if (rounds == 0) return 0;
    if (!widget_dump_init()) {
        g_printerr("no display: run under xvfb-run\n");
        return 2;
    }
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    on_paint_cancels = g_ptr_array_new();
    make_side(&sides[0]);
    make_side(&sides[1]);
    widget_dump_settle();
    for (gint k = 0; k < 2; k++) sides[k].frames[0] = sides[k].frames[1] = 0;
    for (guint round = 0; round < rounds; round++) test_one(round);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

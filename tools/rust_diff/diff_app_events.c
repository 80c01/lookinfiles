/* Differential test of app_events (tools/rust_difftest.sh
 * src/core/app_events.c): the old C (c_app_*) and the Rust (app_*), each on
 * an AppData of its own, through the same random calls: subscriptions
 * (events -2 to 25, 7 handlers, NULL handler, NULL app, past the 4 handlers
 * of an event), emits (out of range, NULL app, before any subscription),
 * notices (NULL, empty, text; undo or not; then read with undo and serial
 * NULL or not), layout begin, hold, release and held, frees (then going
 * on). The handlers log their calls, and some post a notice, emit another
 * event (2 deep at most) or subscribe during an emit.
 * Compared: the log of each step (handlers run, results, criticals of
 * g_return_if_fail with their messages, the old C's "c_" taken off).
 *
 * usage: run <rounds> <seed> */
#include "core/app_events.h"

void c_app_events_subscribe(AppData* app, AppEvent event, AppEventHandler handler);
void c_app_emit(AppData* app, AppEvent event);
void c_app_notice(AppData* app, const gchar* text, gboolean undo);
const gchar* c_app_notice_get(AppData* app, gboolean* undo, guint* serial);
void c_app_layout_begin(AppData* app);
void c_app_layout_hold(AppData* app);
void c_app_layout_release(AppData* app);
gboolean c_app_layout_held(AppData* app);
void c_app_events_free(AppData* app);

static GRand* rnd;
static guint64 checks, differences;
static gboolean rust;  /* the side running */
static GString* out;   /* its log */
static gint depth;     /* handlers inside handlers */
static guint32 plan;   /* what the handlers do, drawn once per step */

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void subscribe(AppData* app, AppEvent e, AppEventHandler h) {
    rust ? app_events_subscribe(app, e, h) : c_app_events_subscribe(app, e, h);
}

static void emit(AppData* app, AppEvent e) {
    rust ? app_emit(app, e) : c_app_emit(app, e);
}

static void notice(AppData* app, const gchar* t, gboolean u) {
    rust ? app_notice(app, t, u) : c_app_notice(app, t, u);
}

static void handler(gint k, AppData* app) {
    g_string_append_printf(out, " h%d", k);
    guint32 what = (plan >> (k * 3)) & 7;
    if (depth >= 2) return;
    depth++;
    switch (what) {
    case 1: notice(app, "from a handler", k & 1); break;
    case 2: emit(app, (AppEvent)((k * 5) % APP_EVENT_COUNT)); break;
    default: break;
    }
    depth--;
}

static void h0(AppData* a) { handler(0, a); }
static void h1(AppData* a) { handler(1, a); }
static void h2(AppData* a) { handler(2, a); }
static void h3(AppData* a) { handler(3, a); }
static void h4(AppData* a) { handler(4, a); }
static void h5(AppData* a) { handler(5, a); }
/* Subscribes h0 to event 7 while it runs */
static void h6(AppData* a) {
    g_string_append(out, " h6");
    subscribe(a, (AppEvent)7, h0);
}

static AppEventHandler handlers[] = { h0, h1, h2, h3, h4, h5, h6, NULL };

/* Criticals of g_return_if_fail, into the log */
static GLogWriterOutput writer(GLogLevelFlags level, const GLogField* fields, gsize n, gpointer data) {
    (void)data;
    for (gsize i = 0; i < n; i++) {
        if (g_strcmp0(fields[i].key, "MESSAGE") == 0) {
            /* The old C runs renamed c_app_...: its name as in the program */
            const gchar* m = fields[i].value;
            if (g_str_has_prefix(m, "c_app_")) m += 2;
            g_string_append_printf(out, " [log %d: %s]", level & G_LOG_LEVEL_MASK, m);
        }
    }
    return G_LOG_WRITER_HANDLED;
}

static void step(AppData* app, gint op, gint a, gint b, gint c) {
    AppData* target = c == 0 ? NULL : app;
    switch (op) {
    case 0:
    case 1:
        subscribe(target, (AppEvent)a, handlers[b % G_N_ELEMENTS(handlers)]);
        break;
    case 2:
    case 3:
    case 4:
        emit(target, (AppEvent)a);
        break;
    case 5: {
        static const gchar* texts[] = { NULL, "", "Moved 3 files", "Trash: x.txt" };
        notice(target, texts[b % 4], a & 1);
        break;
    }
    case 6: {
        gboolean undo = 7;
        guint serial = 99;
        const gchar* t = rust ? app_notice_get(target, b & 1 ? &undo : NULL, b & 2 ? &serial : NULL)
                              : c_app_notice_get(target, b & 1 ? &undo : NULL, b & 2 ? &serial : NULL);
        g_string_append_printf(out, " get[%s] %d %u", t != NULL ? t : "(null)", undo, serial);
        break;
    }
    case 7: rust ? app_layout_begin(target) : c_app_layout_begin(target); break;
    case 8: rust ? app_layout_hold(target) : c_app_layout_hold(target); break;
    case 9: rust ? app_layout_release(target) : c_app_layout_release(target); break;
    case 10:
        g_string_append_printf(out, " held %d", rust ? app_layout_held(target) : c_app_layout_held(target));
        break;
    default: rust ? app_events_free(target) : c_app_events_free(target); break;
    }
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    g_log_set_writer_func(writer, NULL, NULL);
    g_assert_cmpint(app_events_rust_count(), ==, APP_EVENT_COUNT);
    GString* logs[2] = { g_string_new(NULL), g_string_new(NULL) };
    for (guint round = 0; round < rounds; round++) {
        AppData* apps[2] = { g_new0(AppData, 1), g_new0(AppData, 1) };
        for (gint n = pick(60); n > 0; n--) {
            gint op = pick(12);
            gint a = pick(4) == 0 ? pick(28) - 2 : pick(6), b = pick(8), c = pick(10);
            plan = g_rand_int(rnd);
            for (gint side = 0; side < 2; side++) {
                rust = side;
                out = logs[side];
                g_string_truncate(out, 0);
                step(apps[side], op, a, b, c);
            }
            checks++;
            if (strcmp(logs[0]->str, logs[1]->str) != 0) {
                differences++;
                if (differences < 6) {
                    g_print("DIFF round %u op %d (%d %d %d)\n  C:    %s\n  Rust: %s\n", round, op, a, b, c, logs[0]->str,
                            logs[1]->str);
                }
            }
        }
        rust = FALSE;
        c_app_events_free(apps[0]);
        rust = TRUE;
        app_events_free(apps[1]);
        g_free(apps[0]);
        g_free(apps[1]);
    }
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_string_free(logs[0], TRUE);
    g_string_free(logs[1], TRUE);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

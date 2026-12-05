/* Differential test: old C dap_client (c_*, git show <port>~1) vs the Rust
 * port. usage: run <rounds> <seed> <work dir>: each round runs one session
 * with the C client and one with the Rust client against
 * tools/rust_diff/fake_dap_random.py with the same seed (so the same
 * answers): random requests (commands with quotes and non-ASCII, arguments
 * NULL, objects, 200 kB ones that the pipe writes in parts), with and
 * without a response function and a destroy function; more requests sent
 * from the callbacks; "zz_sync" requests until nothing more was sent, then
 * the client freed (pending answers dropped) or the adapter going away
 * first (pending answers called with NULL, requests refused). Compared:
 * every callback in order (seq, type, command, success, message, body),
 * the destroy calls, the return values, what the adapter received (its
 * log, up to its closing stdout when it goes first), its standard error as
 * one text (read up to a marker before each free; not compared when the
 * adapter goes first: what it wrote last may be read or not). Also: no command, a missing
 * program, a missing and a real working directory, NULL clients. */
#include "debug/dap_client.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

DapClient* c_dap_client_new(gchar** argv, const gchar* cwd, DapEventFunc on_event, DapErrorTextFunc on_error_text,
                            DapGoneFunc on_gone, gpointer data, GError** error);
gint64 c_dap_client_request(DapClient* client, const gchar* command, const gchar* arguments, DapResponseFunc func,
                            gpointer data, GDestroyNotify destroy);
gboolean c_dap_client_alive(DapClient* client);
void c_dap_client_free(DapClient* client);

typedef struct {
    gboolean rust;
    DapClient* client;
    GString* log;
    GString* errors;
    GRand* rnd;          /* the same seed for both sessions of a round */
    gint next_id;
    gboolean sent;       /* a request since the last zz_sync */
    gboolean gone, done;
    gchar* marker;       /* stderr text awaited before the client is freed */
    glong answers;
} Session;

static gint failures;
static glong compared, callbacks, sessions_gone, timeouts;
static const gchar* script;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        printf("DIFF %s %s at %zu\n  C:    %.900s\n  Rust: %.900s\n", what, ctx ? ctx : "-", i,
               c ? c + from : "(null)", r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

typedef struct {
    Session* s;
    gint id;
} Data;

static void on_destroy(gpointer p) {
    Data* d = p;
    g_string_append_printf(d->s->log, "destroy %d\n", d->id);
    g_free(d);
}

static void msg_dump(GString* log, const DapMessage* msg) {
    if (msg == NULL) {
        g_string_append(log, "NULL\n");
        return;
    }
    g_string_append_printf(log, "type %d seq %" G_GINT64_FORMAT " rseq %" G_GINT64_FORMAT " ok %d cmd %s ev %s msg %s text %.300s\n",
                           msg->type, msg->seq, msg->request_seq, msg->success, msg->command ? msg->command : "-",
                           msg->event ? msg->event : "-", msg->message ? msg->message : "-", msg->text ? msg->text : "-");
}

static void send_random(Session* s);

static void on_answer(DapClient* c, const DapMessage* msg, gpointer data) {
    Data* d = data;
    Session* s = d->s;
    callbacks++;
    s->answers++;
    g_string_append_printf(s->log, "answer %d alive %d: ", d->id, s->rust ? dap_client_alive(c) : c_dap_client_alive(c));
    msg_dump(s->log, msg);
    if (g_rand_int_range(s->rnd, 0, 4) == 0) send_random(s);
}

static gboolean free_later(gpointer data) {
    Session* s = data;
    if (s->rust) dap_client_free(s->client);
    else c_dap_client_free(s->client);
    g_string_append(s->log, "freed\n");
    s->client = NULL;
    s->done = TRUE;
    return G_SOURCE_REMOVE;
}

static void request(Session* s, const gchar* command, const gchar* args, gboolean with_func, gboolean with_destroy);

static void on_sync(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Data* d = data;
    Session* s = d->s;
    g_string_append_printf(s->log, "sync %d: ", d->id);
    msg_dump(s->log, msg);
    if (msg == NULL) return;
    if (s->sent) {
        s->sent = FALSE;
        request(s, "zz_sync", NULL, TRUE, g_rand_boolean(s->rnd));
    } else {
        s->marker = g_strdup_printf("@@sync %" G_GINT64_FORMAT "\n", msg->request_seq);
    }
}

static void request(Session* s, const gchar* command, const gchar* args, gboolean with_func, gboolean with_destroy) {
    Data* d = g_new0(Data, 1);
    d->s = s;
    d->id = s->next_id++;
    gboolean sync = strcmp(command, "zz_sync") == 0;
    DapResponseFunc func = sync ? on_sync : with_func ? on_answer : NULL;
    if (!sync) s->sent = TRUE;
    gint id = d->id;
    gint64 seq = s->rust ? dap_client_request(s->client, command, args, func, d, with_destroy ? on_destroy : NULL)
                         : c_dap_client_request(s->client, command, args, func, d, with_destroy ? on_destroy : NULL);
    g_string_append_printf(s->log, "request %d %s -> %" G_GINT64_FORMAT "\n", id, command, seq);
    if (!with_destroy && (seq == 0 || func == NULL)) g_free(d); /* nothing uses it */
}

static void send_random(Session* s) {
    static const gchar* const COMMANDS[] = {"initialize", "launch", "threads", "stackTrace", "evaluate", "next",
                                            "with \"quote\"", "caf\xc3\xa9", "", "disconnect"};
    static const gchar* const ARGS[] = {NULL, "{}", "{\"threadId\":1}", "{\"expression\":\"a\\\"b\",\"n\":[1,2]}",
                                        "{\"text\":\"\xe2\x98\x83\"}"};
    const gchar* args = ARGS[g_rand_int_range(s->rnd, 0, G_N_ELEMENTS(ARGS))];
    gchar* big = NULL;
    if (g_rand_int_range(s->rnd, 0, 15) == 0) {
        gchar* x = g_strnfill(g_rand_boolean(s->rnd) ? 70000 : 200000, 'y');
        big = g_strdup_printf("{\"big\":\"%s\"}", x);
        g_free(x);
        args = big;
    }
    request(s, COMMANDS[g_rand_int_range(s->rnd, 0, G_N_ELEMENTS(COMMANDS))], args, g_rand_int_range(s->rnd, 0, 5) != 0,
            g_rand_boolean(s->rnd));
    g_free(big);
}

static void on_event(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Session* s = data;
    callbacks++;
    g_string_append(s->log, "event: ");
    msg_dump(s->log, msg);
    if (g_rand_int_range(s->rnd, 0, 5) == 0) send_random(s);
}

static void on_error_text(DapClient* c, const gchar* text, gpointer data) {
    (void)c;
    g_string_append(((Session*)data)->errors, text);
}

static void on_gone(DapClient* c, gpointer data) {
    Session* s = data;
    g_string_append_printf(s->log, "gone alive %d\n", s->rust ? dap_client_alive(c) : c_dap_client_alive(c));
    s->gone = TRUE;
    sessions_gone++;
    /* requests are refused now: the destroy function is called at once */
    request(s, "after", NULL, TRUE, TRUE);
    g_idle_add_full(G_PRIORITY_HIGH, free_later, s, NULL);
}

static gboolean on_timeout(gpointer data) {
    *(gboolean*)data = TRUE;
    return G_SOURCE_REMOVE;
}

static gchar* run_session(gboolean rust, guint32 seed, const gchar* work, gint round, gchar** adapter_log,
                          gchar** errors) {
    gchar* logpath = g_strdup_printf("%s/adapter-%d-%s.log", work, round, rust ? "rust" : "c");
    g_remove(logpath);
    gchar* seed_s = g_strdup_printf("%u", seed);
    gchar* argv[] = {(gchar*)"python3", (gchar*)script, seed_s, logpath, NULL};
    Session s = {0};
    s.rust = rust;
    s.log = g_string_new(NULL);
    s.errors = g_string_new(NULL);
    s.rnd = g_rand_new_with_seed(seed);
    GError* error = NULL;
    const gchar* cwd = g_rand_boolean(s.rnd) ? work : NULL;
    s.client = rust ? dap_client_new(argv, cwd, on_event, on_error_text, on_gone, &s, &error)
                    : c_dap_client_new(argv, cwd, on_event, on_error_text, on_gone, &s, &error);
    g_assert_no_error(error);
    gint n = g_rand_int_range(s.rnd, 0, 12);
    for (gint i = 0; i < n; i++) send_random(&s);
    s.sent = FALSE;
    request(&s, "zz_sync", NULL, TRUE, TRUE);
    gint64 t0 = g_get_monotonic_time();
    gboolean timed_out = FALSE;
    guint t = g_timeout_add(3000, on_timeout, &timed_out); /* a session takes some 20 ms */
    while (!s.done && !timed_out) {
        g_main_context_iteration(NULL, TRUE);
        if (!s.done && s.marker != NULL && strstr(s.errors->str, s.marker) != NULL) free_later(&s);
    }
    g_free(s.marker);
    if (s.gone) g_string_assign(s.errors, "(not compared: the adapter went first)");
    if (timed_out) g_string_append(s.log, "TIMEOUT\n");
    else g_source_remove(t);
    if (g_getenv("DAP_DIFF_SHOW")) fprintf(stderr, "session %d %s: %.2f s\n", round, rust ? "rust" : "c", (g_get_monotonic_time() - t0) / 1e6);
    *adapter_log = NULL;
    *errors = g_string_free(s.errors, FALSE);
    g_rand_free(s.rnd);
    g_free(seed_s);
    g_free(logpath);
    return g_string_free(s.log, FALSE);
}

static void spin(guint ms) {
    gboolean timed_out = FALSE;
    g_timeout_add(ms, on_timeout, &timed_out);
    while (!timed_out) g_main_context_iteration(NULL, TRUE);
}

static gchar* new_error(gboolean rust, gchar** argv, const gchar* cwd) {
    GError* error = NULL;
    DapClient* c = rust ? dap_client_new(argv, cwd, NULL, NULL, NULL, NULL, &error)
                        : c_dap_client_new(argv, cwd, NULL, NULL, NULL, NULL, &error);
    gchar* s = g_strdup_printf("%p %s %d %s", (void*)(c != NULL), error ? g_quark_to_string(error->domain) : "-",
                               error ? error->code : -1, error ? error->message : "-");
    g_clear_error(&error);
    if (c != NULL) {
        if (rust) dap_client_free(c);
        else c_dap_client_free(c);
    }
    return s;
}

static gint destroyed;
static void count_destroy(gpointer p) {
    (void)p;
    destroyed++;
}

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rounds> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    guint32 seed = (guint32)atoi(argv[2]);
    const gchar* work = argv[3];
    g_mkdir_with_parents(work, 0755);
    gchar* dir = g_path_get_dirname(__FILE__);
    script = g_build_filename(dir, "fake_dap_random.py", NULL);
    g_free(dir);

    gchar* none[] = {NULL};
    gchar* missing[] = {(gchar*)"no-such-adapter-xyz", NULL};
    gchar* sh[] = {(gchar*)"sh", (gchar*)"-c", (gchar*)"pwd >&2", NULL};
    same("new NULL", NULL, new_error(FALSE, NULL, NULL), new_error(TRUE, NULL, NULL));
    same("new empty", NULL, new_error(FALSE, none, NULL), new_error(TRUE, none, NULL));
    same("new missing", NULL, new_error(FALSE, missing, NULL), new_error(TRUE, missing, NULL));
    same("new bad cwd", NULL, new_error(FALSE, sh, "/no/such/dir"), new_error(TRUE, sh, "/no/such/dir"));
    same("new cwd", NULL, new_error(FALSE, sh, work), new_error(TRUE, sh, work));
    destroyed = 0;
    gint64 a = c_dap_client_request(NULL, "x", NULL, NULL, NULL, count_destroy);
    gint64 b = dap_client_request(NULL, "x", NULL, NULL, NULL, count_destroy);
    same("request NULL", NULL, g_strdup_printf("%" G_GINT64_FORMAT " %d", a, destroyed == 2),
         g_strdup_printf("%" G_GINT64_FORMAT " %d", b, destroyed == 2));
    same("alive NULL", NULL, g_strdup_printf("%d", c_dap_client_alive(NULL)), g_strdup_printf("%d", dap_client_alive(NULL)));
    c_dap_client_free(NULL);
    dap_client_free(NULL);

    for (gint round = 0; round < rounds; round++) {
        guint32 s = seed * 100003u + (guint32)round;
        gchar *alog_c, *alog_r, *err_c, *err_r;
        gchar* log_c = run_session(FALSE, s, work, round, &alog_c, &err_c);
        gchar* log_r = run_session(TRUE, s, work, round, &alog_r, &err_r);
        gchar* ctx = g_strdup_printf("round %d", round);
        if (strstr(log_c, "TIMEOUT") || strstr(log_r, "TIMEOUT")) timeouts++;
        if (g_getenv("DAP_DIFF_SHOW")) printf("%s\n--- C:\n%s\n--- stderr:\n%s\n", ctx, log_c, err_c);
        same("callbacks", ctx, log_c, log_r);
        same("errors", ctx, err_c, err_r);
        /* the adapter may still be writing its log: wait until both have
         * exited (stdin closed by the free) and compare then */
        spin(30);
        g_free(alog_c);
        g_free(alog_r);
        gchar* pc = g_strdup_printf("%s/adapter-%d-c.log", work, round);
        gchar* pr = g_strdup_printf("%s/adapter-%d-rust.log", work, round);
        g_file_get_contents(pc, &alog_c, NULL, NULL);
        g_file_get_contents(pr, &alog_r, NULL, NULL);
        /* after "closing" the client's last writes may or may not arrive */
        for (gchar** l = (gchar*[]){alog_c, alog_r, NULL}; *l != NULL; l++) {
            gchar* cut = *l != NULL ? strstr(*l, "\nclosing\n") : NULL;
            if (cut != NULL) cut[1] = '\0';
        }
        same("adapter", ctx, alog_c, alog_r);
        if (!g_getenv("DAP_DIFF_SHOW")) {
            g_remove(pc);
            g_remove(pr);
        }
        g_free(pc);
        g_free(pr);
        g_free(ctx);
    }
    spin(2200); /* the adapters that were freed exit, or are killed */
    printf("%d rounds, %ld callbacks, %ld adapters gone first, %ld timeouts, %ld comparisons, %d differences\n", rounds,
           callbacks, sessions_gone, timeouts, compared, failures + (gint)timeouts);
    return failures != 0 || timeouts != 0;
}

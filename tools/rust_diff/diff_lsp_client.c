/* Differential test: old C lsp_client (c_*, git show <port>~1) vs the Rust
 * port. usage: run <rounds> <seed> <work dir>: each round runs one session
 * with the C client and one with the Rust client against
 * tools/rust_diff/fake_lsp_random.py with the same seed (so the same
 * answers), half of them mapped (map_local /home/u/proj, map_remote
 * /srv/p): requests sent before and after initialize (queued), with and
 * without a response function and a destroy function, some cancelled;
 * notifications; documents synchronized (opened, changed, unchanged,
 * closed, closed twice); more requests from the callbacks; a request
 * function answering the server's requests or not; "zz_sync" requests until
 * nothing more was sent, then the client freed (shutdown and exit when
 * ready) or the server failing first (initialize refused, stdout closed).
 * Compared: every callback in order (states, answers with their text,
 * notifications, server requests), destroy calls, ids, name, root,
 * capabilities, the documents, and what the server received (its log, up
 * to its closing stdout when it goes first, to the end of its stdin else).
 * Also: no command, a missing program, NULL clients. */
#include "code/lsp_client.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

LspClient* c_lsp_client_new(gchar** argv, const gchar* root, LspStateFunc on_state, gpointer data, GError** error);
LspClient* c_lsp_client_new_mapped(gchar** argv, const gchar* root, const gchar* map_local, const gchar* map_remote,
                                   LspStateFunc on_state, gpointer data, GError** error);
void c_lsp_client_free(LspClient* client);
void c_lsp_client_set_notify_func(LspClient* client, LspNotifyFunc func, gpointer data);
void c_lsp_client_set_request_func(LspClient* client, LspRequestFunc func, gpointer data);
LspClientState c_lsp_client_get_state(LspClient* client);
const LspCapabilities* c_lsp_client_get_capabilities(LspClient* client);
const gchar* c_lsp_client_get_root(LspClient* client);
const gchar* c_lsp_client_get_name(LspClient* client);
gint64 c_lsp_client_request(LspClient* client, const gchar* method, const gchar* params, LspResponseFunc func,
                            gpointer data, GDestroyNotify destroy);
void c_lsp_client_cancel(LspClient* client, gint64 id);
void c_lsp_client_notify(LspClient* client, const gchar* method, const gchar* params);
void c_lsp_client_sync_document(LspClient* client, const gchar* path, const gchar* text);
void c_lsp_client_close_document(LspClient* client, const gchar* path);
GList* c_lsp_client_get_documents(LspClient* client);

typedef struct {
    gboolean rust;
    LspClient* client;
    GString* log;
    GRand* rnd;
    gint next_id;
    gboolean sent;
    gboolean failed, done;
    gint64 last_id;
    const gchar* local; /* the project folder as seen here */
} Session;

static gint failures;
static glong compared, callbacks, sessions_failed, timeouts;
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

/* The client functions of the side under test */
#define CALL(s, f, ...) ((s)->rust ? f(__VA_ARGS__) : c_##f(__VA_ARGS__))

typedef struct {
    Session* s;
    gint id;
} Data;

static void on_destroy(gpointer p) {
    Data* d = p;
    g_string_append_printf(d->s->log, "destroy %d\n", d->id);
    g_free(d);
}

static void msg_dump(GString* log, const LspMessage* msg) {
    if (msg == NULL) {
        g_string_append(log, "NULL\n");
        return;
    }
    g_string_append_printf(log, "method %s id %" G_GINT64_FORMAT " id_json %s body %.400s\n",
                           msg->method ? msg->method : "-", msg->id, msg->id_json ? msg->id_json : "-", msg->body);
}

static void state_dump(Session* s) {
    LspClient* c = s->client;
    const LspCapabilities* caps = CALL(s, lsp_client_get_capabilities, c);
    g_string_append_printf(s->log, "  state %d name %s root %s caps %s", CALL(s, lsp_client_get_state, c),
                           CALL(s, lsp_client_get_name, c), CALL(s, lsp_client_get_root, c) ? CALL(s, lsp_client_get_root, c) : "-",
                           caps ? "yes" : "no");
    if (caps) g_string_append_printf(s->log, " %d%d%d sig=%s", caps->utf8_positions, caps->definition, caps->hover, caps->signature_triggers);
    GList* docs = CALL(s, lsp_client_get_documents, c);
    g_string_append(s->log, " docs");
    for (GList* l = docs; l; l = l->next) g_string_append_printf(s->log, " %s", (gchar*)l->data);
    g_list_free(docs);
    g_string_append_c(s->log, '\n');
}

static void send_random(Session* s);

static void on_answer(LspClient* c, const LspMessage* msg, gpointer data) {
    (void)c;
    Data* d = data;
    Session* s = d->s;
    callbacks++;
    g_string_append_printf(s->log, "answer %d: ", d->id);
    msg_dump(s->log, msg);
    if (g_rand_int_range(s->rnd, 0, 4) == 0) send_random(s);
}

static gboolean free_later(gpointer data) {
    Session* s = data;
    state_dump(s);
    if (s->rust) lsp_client_free(s->client);
    else c_lsp_client_free(s->client);
    g_string_append(s->log, "freed\n");
    s->client = NULL;
    s->done = TRUE;
    return G_SOURCE_REMOVE;
}

static void request(Session* s, const gchar* method, const gchar* params, gboolean with_func, gboolean with_destroy);

static void on_sync(LspClient* c, const LspMessage* msg, gpointer data) {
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
        /* not at once: the answers to the server's requests may still be
         * written, and a free during a write writes neither shutdown nor
         * exit and leaves stdin open (the C did so too: the server is then
         * killed after 2 s) */
        g_timeout_add(20, free_later, s);
    }
}

static void request(Session* s, const gchar* method, const gchar* params, gboolean with_func, gboolean with_destroy) {
    Data* d = g_new0(Data, 1);
    d->s = s;
    d->id = s->next_id++;
    gint id = d->id;
    gboolean sync = strcmp(method, "zz_sync") == 0;
    LspResponseFunc func = sync ? on_sync : with_func ? on_answer : NULL;
    if (!sync) s->sent = TRUE;
    gint64 rid = CALL(s, lsp_client_request, s->client, method, params, func, d, with_destroy ? on_destroy : NULL);
    g_string_append_printf(s->log, "request %d %s -> %" G_GINT64_FORMAT "\n", id, method, rid);
    if (rid != 0 && !sync) s->last_id = rid; /* never cancel a zz_sync */
    if (!with_destroy && (rid == 0 || func == NULL)) g_free(d);
}

static void send_random(Session* s) {
    static const gchar* const METHODS[] = {"textDocument/hover", "textDocument/definition", "workspace/symbol",
                                           "with \"quote\"", "caf\xc3\xa9", ""};
    static const gchar* const DOCS[] = {"/home/u/proj/a.c", "/home/u/proj/sub/b.py", "/home/u/projX/c.rs",
                                        "/elsewhere/d.ts", "/home/u/proj/caf\xc3\xa9 e.go"};
    static const gchar* const TEXTS[] = {"int x;\n", "", "caf\xc3\xa9 \"q\" \\ \t\n", "int x;\n", "path /home/u/proj/a.c"};
    gchar* params = g_strdup_printf("{\"textDocument\":{\"uri\":\"file://%s\"},\"rootPath\":\"%s\"}",
                                    DOCS[g_rand_int_range(s->rnd, 0, G_N_ELEMENTS(DOCS))], s->local);
    switch (g_rand_int_range(s->rnd, 0, 8)) {
    case 0:
        CALL(s, lsp_client_notify, s->client, "workspace/didChangeWatchedFiles", g_rand_boolean(s->rnd) ? params : NULL);
        g_string_append(s->log, "notify\n");
        s->sent = TRUE;
        break;
    case 1:
    case 2: {
        const gchar* doc = DOCS[g_rand_int_range(s->rnd, 0, G_N_ELEMENTS(DOCS))];
        const gchar* text = g_rand_int_range(s->rnd, 0, 12) ? TEXTS[g_rand_int_range(s->rnd, 0, G_N_ELEMENTS(TEXTS))] : NULL;
        CALL(s, lsp_client_sync_document, s->client, g_rand_int_range(s->rnd, 0, 15) ? doc : NULL, text);
        g_string_append_printf(s->log, "sync %s\n", doc);
        if (g_rand_boolean(s->rnd)) CALL(s, lsp_client_sync_document, s->client, doc, text); /* unchanged: nothing sent */
        s->sent = TRUE;
        break;
    }
    case 3: {
        const gchar* doc = DOCS[g_rand_int_range(s->rnd, 0, G_N_ELEMENTS(DOCS))];
        CALL(s, lsp_client_close_document, s->client, doc);
        g_string_append_printf(s->log, "close %s\n", doc);
        s->sent = TRUE;
        break;
    }
    case 4: {
        gint64 id = g_rand_int_range(s->rnd, 0, 3) ? s->last_id : -g_rand_int_range(s->rnd, 0, 3); /* not a zz_sync */
        CALL(s, lsp_client_cancel, s->client, id);
        g_string_append_printf(s->log, "cancel %" G_GINT64_FORMAT "\n", id);
        s->sent = TRUE;
        break;
    }
    default:
        request(s, METHODS[g_rand_int_range(s->rnd, 0, G_N_ELEMENTS(METHODS))], g_rand_int_range(s->rnd, 0, 6) ? params : NULL,
                g_rand_int_range(s->rnd, 0, 5) != 0, g_rand_boolean(s->rnd));
    }
    g_free(params);
}

static void on_state(LspClient* c, LspClientState state, gpointer data) {
    (void)c;
    Session* s = data;
    callbacks++;
    g_string_append_printf(s->log, "state %d\n", state);
    state_dump(s);
    if (state == LSP_CLIENT_FAILED) {
        s->failed = TRUE;
        sessions_failed++;
        request(s, "after", NULL, TRUE, TRUE); /* refused: destroy called at once */
        g_idle_add_full(G_PRIORITY_HIGH, free_later, s, NULL);
    } else if (g_rand_int_range(s->rnd, 0, 3) == 0) {
        send_random(s);
    }
}

static void on_notify(LspClient* c, const LspMessage* msg, gpointer data) {
    (void)c;
    Session* s = data;
    callbacks++;
    g_string_append(s->log, "notify: ");
    msg_dump(s->log, msg);
    if (g_rand_int_range(s->rnd, 0, 6) == 0) send_random(s);
}

static gchar* on_request(LspClient* c, const LspMessage* msg, gpointer data) {
    (void)c;
    Session* s = data;
    callbacks++;
    g_string_append(s->log, "server request: ");
    msg_dump(s->log, msg);
    switch (g_rand_int_range(s->rnd, 0, 3)) {
    case 0: return NULL;
    case 1: return g_strdup("{\"applied\":true}");
    default: return g_strdup_printf("{\"path\":\"%s/x\"}", s->local);
    }
}

static gboolean on_timeout(gpointer data) {
    *(gboolean*)data = TRUE;
    return G_SOURCE_REMOVE;
}

static gchar* run_session(gboolean rust, guint32 seed, const gchar* work, gint round) {
    gchar* logpath = g_strdup_printf("%s/server-%d-%s.log", work, round, rust ? "rust" : "c");
    g_remove(logpath);
    gchar* seed_s = g_strdup_printf("%u", seed);
    gchar* argv[] = {(gchar*)"python3", (gchar*)script, seed_s, logpath, NULL};
    Session s = {0};
    s.rust = rust;
    s.log = g_string_new(NULL);
    s.rnd = g_rand_new_with_seed(seed);
    GError* error = NULL;
    gboolean mapped = g_rand_boolean(s.rnd);
    s.local = "/home/u/proj";
    const gchar* root = g_rand_int_range(s.rnd, 0, 8) ? (mapped ? s.local : work) : NULL;
    if (mapped) s.client = CALL(&s, lsp_client_new_mapped, argv, root, s.local, "/srv/p", on_state, &s, &error);
    else s.client = CALL(&s, lsp_client_new, argv, root, on_state, &s, &error);
    g_assert_no_error(error);
    if (g_rand_int_range(s.rnd, 0, 4)) CALL(&s, lsp_client_set_notify_func, s.client, on_notify, &s);
    if (g_rand_int_range(s.rnd, 0, 4)) CALL(&s, lsp_client_set_request_func, s.client, on_request, &s);
    state_dump(&s);
    gint n = g_rand_int_range(s.rnd, 0, 10);
    for (gint i = 0; i < n; i++) send_random(&s); /* queued until initialized */
    s.sent = FALSE;
    request(&s, "zz_sync", NULL, TRUE, TRUE);
    gboolean timed_out = FALSE;
    guint t = g_timeout_add(3000, on_timeout, &timed_out); /* a session takes some 30 ms */
    while (!s.done && !timed_out) g_main_context_iteration(NULL, TRUE);
    if (timed_out) {
        g_string_append(s.log, "TIMEOUT\n");
        free_later(&s);
    } else {
        g_source_remove(t);
    }
    /* the server's log is complete at the end of its stdin (closed by the free) */
    timed_out = FALSE;
    t = g_timeout_add(3000, on_timeout, &timed_out);
    gchar* text = NULL;
    while (!timed_out) {
        g_free(text);
        text = NULL;
        g_file_get_contents(logpath, &text, NULL, NULL);
        if (text != NULL && strstr(text, "\neof\n") != NULL) break;
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    if (!timed_out) g_source_remove(t);
    gchar* cut = text != NULL ? strstr(text, "\nclosing\n") : NULL;
    if (cut != NULL) cut[1] = '\0'; /* after "closing" the client's last writes may or may not arrive */
    g_string_append_printf(s.log, "--- server received:\n%s", text ? text : "(no log)\n");
    g_free(text);
    if (!g_getenv("LSP_DIFF_KEEP")) g_remove(logpath);
    g_rand_free(s.rnd);
    g_free(seed_s);
    g_free(logpath);
    return g_string_free(s.log, FALSE);
}

static gchar* new_error(gboolean rust, gchar** argv) {
    GError* error = NULL;
    LspClient* c = rust ? lsp_client_new(argv, NULL, NULL, NULL, &error) : c_lsp_client_new(argv, NULL, NULL, NULL, &error);
    gchar* s = g_strdup_printf("%d %s %d %s", c != NULL, error ? g_quark_to_string(error->domain) : "-",
                               error ? error->code : -1, error ? error->message : "-");
    g_clear_error(&error);
    if (c != NULL) {
        if (rust) lsp_client_free(c);
        else c_lsp_client_free(c);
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
    script = g_build_filename(dir, "fake_lsp_random.py", NULL);
    g_free(dir);

    gchar* none[] = {NULL};
    gchar* missing[] = {(gchar*)"no-such-server-xyz", NULL};
    same("new NULL", NULL, new_error(FALSE, NULL), new_error(TRUE, NULL));
    same("new empty", NULL, new_error(FALSE, none), new_error(TRUE, none));
    same("new missing", NULL, new_error(FALSE, missing), new_error(TRUE, missing));
    destroyed = 0;
    gint64 a = c_lsp_client_request(NULL, "x", NULL, NULL, NULL, count_destroy);
    gint da = destroyed;
    gint64 b = lsp_client_request(NULL, "x", NULL, NULL, NULL, count_destroy);
    same("request NULL", NULL, g_strdup_printf("%" G_GINT64_FORMAT " %d", a, da), g_strdup_printf("%" G_GINT64_FORMAT " %d", b, destroyed - da));
    same("NULL getters", NULL,
         g_strdup_printf("%d %p %p %p %p", c_lsp_client_get_state(NULL), (void*)c_lsp_client_get_capabilities(NULL),
                         (void*)c_lsp_client_get_root(NULL), (void*)c_lsp_client_get_name(NULL), (void*)c_lsp_client_get_documents(NULL)),
         g_strdup_printf("%d %p %p %p %p", lsp_client_get_state(NULL), (void*)lsp_client_get_capabilities(NULL),
                         (void*)lsp_client_get_root(NULL), (void*)lsp_client_get_name(NULL), (void*)lsp_client_get_documents(NULL)));
    c_lsp_client_free(NULL);
    lsp_client_free(NULL);
    c_lsp_client_cancel(NULL, 3);
    lsp_client_cancel(NULL, 3);
    c_lsp_client_notify(NULL, "x", NULL);
    lsp_client_notify(NULL, "x", NULL);
    c_lsp_client_sync_document(NULL, "/a", "b");
    lsp_client_sync_document(NULL, "/a", "b");
    c_lsp_client_close_document(NULL, "/a");
    lsp_client_close_document(NULL, "/a");
    c_lsp_client_set_notify_func(NULL, NULL, NULL);
    lsp_client_set_notify_func(NULL, NULL, NULL);
    c_lsp_client_set_request_func(NULL, NULL, NULL);
    lsp_client_set_request_func(NULL, NULL, NULL);

    for (gint round = 0; round < rounds; round++) {
        guint32 s = seed * 100003u + (guint32)round;
        gchar* log_c = run_session(FALSE, s, work, round);
        gchar* log_r = run_session(TRUE, s, work, round);
        if (strstr(log_c, "TIMEOUT") || strstr(log_r, "TIMEOUT")) timeouts++;
        if (g_getenv("LSP_DIFF_SHOW")) printf("round %d\n%s\n", round, log_c);
        gchar* ctx = g_strdup_printf("round %d", round);
        same("session", ctx, log_c, log_r);
        g_free(ctx);
    }
    printf("%d rounds, %ld callbacks, %ld clients failed, %ld timeouts, %ld comparisons, %d differences\n", rounds,
           callbacks, sessions_failed, timeouts, compared, failures + (gint)timeouts);
    return failures != 0 || timeouts != 0;
}

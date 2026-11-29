/* Unit tests for src/debug/dap_client.c against tests/fixtures/fake_dap.py
 * (a minimal debug adapter in Python; skipped without python3) */
#include "debug/dap_client.h"

#include <string.h>

typedef struct {
    GString* events;   /* "initialized stopped output exited terminated " */
    GString* errors;   /* the adapter's standard error */
    GString* output;   /* output events */
    gint answers;
    gint failures;
    gboolean gone;
    gchar* last;
    gint exit_code;
} Ctx;

static gboolean on_timeout(gpointer data) {
    *(gboolean*)data = TRUE;
    return G_SOURCE_REMOVE;
}

#define WAIT_FOR(cond)                                                       \
    do {                                                                     \
        gboolean timed_out_ = FALSE;                                         \
        guint t_ = g_timeout_add(10000, on_timeout, &timed_out_);            \
        while (!(cond) && !timed_out_) g_main_context_iteration(NULL, TRUE); \
        g_assert_false(timed_out_);                                          \
        g_source_remove(t_);                                                 \
    } while (0)

static void on_event(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Ctx* ctx = data;
    g_string_append_printf(ctx->events, "%s ", msg->event);
    if (g_strcmp0(msg->event, "output") == 0) {
        gchar* text = dap_parse_output(msg->body, NULL);
        g_string_append(ctx->output, text);
        g_free(text);
    } else if (g_strcmp0(msg->event, "exited") == 0) {
        ctx->exit_code = dap_parse_exited(msg->body);
    }
}

static void on_error_text(DapClient* c, const gchar* text, gpointer data) {
    (void)c;
    g_string_append(((Ctx*)data)->errors, text);
}

static void on_gone(DapClient* c, gpointer data) {
    (void)c;
    ((Ctx*)data)->gone = TRUE;
}

static void on_answer(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Ctx* ctx = data;
    if (msg == NULL) {
        ctx->failures++;
        return;
    }
    g_free(ctx->last);
    ctx->last = g_strdup_printf("%s:%s", msg->command, msg->success ? "ok" : msg->message);
    ctx->answers++;
}

static void on_frames(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Ctx* ctx = data;
    GPtrArray* frames = dap_parse_stack(msg->body);
    DapFrame* f = g_ptr_array_index(frames, 0);
    g_free(ctx->last);
    ctx->last = g_strdup_printf("%s %s:%d", f->name, f->path, f->line);
    g_ptr_array_unref(frames);
    ctx->answers++;
}

static void on_evaluated(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Ctx* ctx = data;
    g_free(ctx->last);
    ctx->last = dap_parse_evaluate(msg->body, NULL);
    ctx->answers++;
}

static void test_session(void) {
    gchar* python = g_find_program_in_path("python3");
    if (python == NULL) {
        g_test_skip("python3 is not installed");
        return;
    }
    gchar* cwd = g_get_current_dir();
    gchar* script = g_build_filename(cwd, "tests", "fixtures", "fake_dap.py", NULL);
    gchar* argv[] = { python, script, NULL };
    Ctx ctx = { g_string_new(NULL), g_string_new(NULL), g_string_new(NULL), 0, 0, FALSE, NULL, -1 };
    GError* err = NULL;
    DapClient* c = dap_client_new(argv, NULL, on_event, on_error_text, on_gone, &ctx, &err);
    g_assert_no_error(err);
    g_assert_true(dap_client_alive(c));

    gchar* init = dap_args_initialize("fake");
    g_assert_cmpint(dap_client_request(c, "initialize", init, on_answer, &ctx, NULL), >, 0);
    g_free(init);
    WAIT_FOR(ctx.answers == 1);
    g_assert_cmpstr(ctx.last, ==, "initialize:ok");
    dap_client_request(c, "launch", "{\"program\":\"/p/a.out\"}", on_answer, &ctx, NULL);
    WAIT_FOR(strstr(ctx.events->str, "initialized") != NULL);
    /* The reverse request was refused */
    WAIT_FOR(strstr(ctx.output->str, "reverse request refused") != NULL);

    gint lines[] = { 7 };
    gchar* bp = dap_args_set_breakpoints("/p/main.c", lines, NULL, 1);
    dap_client_request(c, "setBreakpoints", bp, on_answer, &ctx, NULL);
    g_free(bp);
    dap_client_request(c, "configurationDone", NULL, on_answer, &ctx, NULL);
    WAIT_FOR(strstr(ctx.events->str, "stopped") != NULL);

    gchar* st = dap_args_stack_trace(1, 20);
    gint before = ctx.answers;
    dap_client_request(c, "stackTrace", st, on_frames, &ctx, NULL);
    g_free(st);
    WAIT_FOR(ctx.answers == before + 1);
    g_assert_cmpstr(ctx.last, ==, "main /p/main.c:7");

    gchar* ev = dap_args_evaluate("abc", 100, "repl");
    before = ctx.answers;
    dap_client_request(c, "evaluate", ev, on_evaluated, &ctx, NULL);
    g_free(ev);
    WAIT_FOR(ctx.answers == before + 1);
    g_assert_cmpstr(ctx.last, ==, "cba");

    before = ctx.answers;
    dap_client_request(c, "frobnicate", NULL, on_answer, &ctx, NULL);
    WAIT_FOR(ctx.answers == before + 1);
    g_assert_cmpstr(ctx.last, ==, "frobnicate:unknown command frobnicate");

    gchar* th = dap_args_thread(1);
    dap_client_request(c, "continue", th, on_answer, &ctx, NULL);
    g_free(th);
    WAIT_FOR(strstr(ctx.events->str, "terminated") != NULL);
    g_assert_cmpint(ctx.exit_code, ==, 3);
    g_assert_nonnull(strstr(ctx.output->str, "hello\n"));
    WAIT_FOR(strstr(ctx.errors->str, "fake-dap ready") != NULL);

    /* Disconnect: the adapter exits, the client says it is gone; a later
     * request is refused and its data destroyed */
    gchar* dc = dap_args_disconnect(TRUE);
    dap_client_request(c, "disconnect", dc, on_answer, &ctx, NULL);
    g_free(dc);
    WAIT_FOR(ctx.gone);
    g_assert_false(dap_client_alive(c));
    g_assert_cmpint(dap_client_request(c, "threads", NULL, on_answer, &ctx, NULL), ==, 0);
    dap_client_free(c);
    for (gint i = 0; i < 50; i++) g_main_context_iteration(NULL, FALSE);
    g_string_free(ctx.events, TRUE);
    g_string_free(ctx.errors, TRUE);
    g_string_free(ctx.output, TRUE);
    g_free(ctx.last);
    g_free(script);
    g_free(cwd);
    g_free(python);
}

static void test_missing_program(void) {
    gchar* argv[] = { (gchar*)"/nonexistent/lookin-dap-adapter", NULL };
    GError* err = NULL;
    g_assert_null(dap_client_new(argv, NULL, NULL, NULL, NULL, NULL, &err));
    g_assert_nonnull(err);
    g_error_free(err);
    gchar* none[] = { NULL };
    g_assert_null(dap_client_new(none, NULL, NULL, NULL, NULL, NULL, NULL));
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/dap_client/session", test_session);
    g_test_add_func("/dap_client/missing_program", test_missing_program);
    return g_test_run();
}

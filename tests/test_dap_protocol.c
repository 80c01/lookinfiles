/* Unit tests for src/debug/dap_protocol.c */
#include "debug/dap_protocol.h"

#include <string.h>

static DapMessage* parse(const gchar* json) {
    return dap_message_parse(g_strdup(json), strlen(json));
}

static void test_outgoing(void) {
    gchar* s = dap_request(3, "next", "{\"threadId\":1}");
    g_assert_cmpstr(s, ==, "{\"seq\":3,\"type\":\"request\",\"command\":\"next\",\"arguments\":{\"threadId\":1}}");
    g_free(s);
    s = dap_request(4, "threads", NULL);
    g_assert_cmpstr(s, ==, "{\"seq\":4,\"type\":\"request\",\"command\":\"threads\"}");
    g_free(s);
    s = dap_response_error(9, 2, "runInTerminal", "no");
    g_assert_cmpstr(s, ==, "{\"seq\":9,\"type\":\"response\",\"request_seq\":2,\"success\":false,"
                           "\"command\":\"runInTerminal\",\"message\":\"no\"}");
    g_free(s);
    s = dap_args_initialize("gdb");
    g_assert_nonnull(strstr(s, "\"adapterID\":\"gdb\""));
    g_assert_nonnull(strstr(s, "\"linesStartAt1\":true"));
    g_free(s);
    gint lines[] = { 3, 10 };
    const gchar* conds[] = { NULL, "i > 2" };
    s = dap_args_set_breakpoints("/p/a b.c", lines, conds, 2);
    g_assert_cmpstr(s, ==, "{\"source\":{\"path\":\"/p/a b.c\",\"name\":\"a b.c\"},\"breakpoints\":[{\"line\":3},"
                           "{\"line\":10,\"condition\":\"i > 2\"}],\"sourceModified\":false}");
    g_free(s);
    s = dap_args_set_breakpoints("/p/x.c", NULL, NULL, 0);
    g_assert_nonnull(strstr(s, "\"breakpoints\":[]"));
    g_free(s);
    s = dap_args_stack_trace(1, 0);
    g_assert_cmpstr(s, ==, "{\"threadId\":1,\"startFrame\":0,\"levels\":64}");
    g_free(s);
    s = dap_args_evaluate("a\"b", 7, "repl");
    g_assert_cmpstr(s, ==, "{\"expression\":\"a\\\"b\",\"frameId\":7,\"context\":\"repl\"}");
    g_free(s);
    s = dap_args_evaluate("x", -1, NULL);
    g_assert_cmpstr(s, ==, "{\"expression\":\"x\",\"context\":\"repl\"}");
    g_free(s);
    s = dap_args_evaluate("x", 0, "watch"); /* gdb's first frame is 0 */
    g_assert_cmpstr(s, ==, "{\"expression\":\"x\",\"frameId\":0,\"context\":\"watch\"}");
    g_free(s);
    s = dap_args_disconnect(TRUE);
    g_assert_cmpstr(s, ==, "{\"restart\":false,\"terminateDebuggee\":true}");
    g_free(s);
}

static void test_messages(void) {
    DapMessage* m = parse("{\"seq\":5,\"type\":\"response\",\"request_seq\":2,\"success\":true,\"command\":"
                          "\"initialize\",\"body\":{\"supportsConfigurationDoneRequest\":true,"
                          "\"supportsTerminateRequest\":false}}");
    g_assert_nonnull(m);
    g_assert_cmpint(m->type, ==, DAP_MSG_RESPONSE);
    g_assert_cmpint(m->request_seq, ==, 2);
    g_assert_true(m->success);
    g_assert_cmpstr(m->command, ==, "initialize");
    DapCapabilities caps;
    dap_parse_capabilities(m->body, &caps);
    g_assert_true(caps.configuration_done);
    g_assert_false(caps.terminate);
    g_assert_false(caps.conditional_breakpoints);
    dap_message_free(m);

    m = parse("{\"seq\":6,\"type\":\"response\",\"request_seq\":3,\"success\":false,\"command\":\"launch\","
              "\"message\":\"failed\",\"body\":{\"error\":{\"id\":1,\"format\":\"No such program: a.out\"}}}");
    g_assert_false(m->success);
    g_assert_cmpstr(m->message, ==, "No such program: a.out");
    dap_message_free(m);

    m = parse("{\"seq\":7,\"type\":\"event\",\"event\":\"stopped\",\"body\":{\"reason\":\"breakpoint\","
              "\"threadId\":2,\"allThreadsStopped\":true,\"description\":\"Breakpoint 1\"}}");
    g_assert_cmpint(m->type, ==, DAP_MSG_EVENT);
    g_assert_cmpstr(m->event, ==, "stopped");
    DapStopped st;
    g_assert_true(dap_parse_stopped(m->body, &st));
    g_assert_cmpstr(st.reason, ==, "breakpoint");
    g_assert_cmpstr(st.text, ==, "Breakpoint 1");
    g_assert_cmpint(st.thread_id, ==, 2);
    g_assert_true(st.all_threads);
    dap_stopped_clear(&st);
    dap_message_free(m);

    m = parse("{\"seq\":8,\"type\":\"event\",\"event\":\"output\",\"body\":{\"category\":\"stdout\",\"output\":\"hi\\n\"}}");
    gchar* cat = NULL;
    gchar* out = dap_parse_output(m->body, &cat);
    g_assert_cmpstr(out, ==, "hi\n");
    g_assert_cmpstr(cat, ==, "stdout");
    g_free(out);
    g_free(cat);
    dap_message_free(m);

    m = parse("{\"seq\":9,\"type\":\"event\",\"event\":\"exited\",\"body\":{\"exitCode\":3}}");
    g_assert_cmpint(dap_parse_exited(m->body), ==, 3);
    dap_message_free(m);

    m = parse("{\"seq\":11,\"type\":\"event\",\"event\":\"breakpoint\",\"body\":{\"reason\":\"changed\","
              "\"breakpoint\":{\"id\":1,\"verified\":true,\"line\":3,\"source\":{\"path\":\"/p/a.c\"}}}}");
    gboolean verified = FALSE;
    gint bline = 0;
    gchar* bpath = NULL;
    g_assert_true(dap_parse_breakpoint_event(m->body, &verified, &bline, &bpath));
    g_assert_true(verified);
    g_assert_cmpint(bline, ==, 3);
    g_assert_cmpstr(bpath, ==, "/p/a.c");
    g_free(bpath);
    dap_message_free(m);
    m = parse("{\"seq\":12,\"type\":\"event\",\"event\":\"breakpoint\",\"body\":{}}");
    g_assert_false(dap_parse_breakpoint_event(m->body, &verified, &bline, &bpath));
    dap_message_free(m);

    m = parse("{\"seq\":10,\"type\":\"request\",\"command\":\"runInTerminal\",\"arguments\":{\"args\":[]}}");
    g_assert_cmpint(m->type, ==, DAP_MSG_REQUEST);
    g_assert_cmpstr(m->command, ==, "runInTerminal");
    g_assert_nonnull(m->arguments);
    dap_message_free(m);

    g_assert_null(parse("[1]"));
    g_assert_null(parse("{\"type\":\"other\"}"));
    g_assert_null(parse("nope"));
}

static void test_bodies(void) {
    DapMessage* m = parse("{\"type\":\"response\",\"request_seq\":1,\"success\":true,\"command\":\"x\",\"body\":{"
                          "\"threads\":[{\"id\":1,\"name\":\"main\"},{\"id\":2}],"
                          "\"stackFrames\":[{\"id\":100,\"name\":\"f\",\"line\":7,\"column\":3,\"source\":{\"path\":\"/p/a.c\"}},"
                          "{\"id\":101,\"name\":\"_start\",\"line\":0,\"column\":0}],"
                          "\"scopes\":[{\"name\":\"Locals\",\"variablesReference\":10,\"expensive\":false},"
                          "{\"name\":\"Registers\",\"variablesReference\":11,\"expensive\":true}],"
                          "\"variables\":[{\"name\":\"x\",\"value\":\"42\",\"type\":\"int\",\"variablesReference\":0},"
                          "{\"name\":\"n\",\"value\":7,\"variablesReference\":12}],"
                          "\"breakpoints\":[{\"verified\":true,\"line\":4},{\"verified\":false}],"
                          "\"result\":\"0x10\"}}");
    GPtrArray* threads = dap_parse_threads(m->body);
    g_assert_cmpuint(threads->len, ==, 2);
    DapThread* t = g_ptr_array_index(threads, 1);
    g_assert_cmpint(t->id, ==, 2);
    g_assert_cmpstr(t->name, ==, "2");
    g_ptr_array_unref(threads);

    GPtrArray* frames = dap_parse_stack(m->body);
    g_assert_cmpuint(frames->len, ==, 2);
    DapFrame* f = g_ptr_array_index(frames, 0);
    g_assert_cmpstr(f->name, ==, "f");
    g_assert_cmpstr(f->path, ==, "/p/a.c");
    g_assert_cmpint(f->line, ==, 7);
    f = g_ptr_array_index(frames, 1);
    g_assert_null(f->path);
    g_ptr_array_unref(frames);

    GPtrArray* scopes = dap_parse_scopes(m->body);
    g_assert_cmpuint(scopes->len, ==, 2);
    DapScope* sc = g_ptr_array_index(scopes, 1);
    g_assert_true(sc->expensive);
    g_assert_cmpint(sc->reference, ==, 11);
    g_ptr_array_unref(scopes);

    GPtrArray* vars = dap_parse_variables(m->body);
    DapVariable* v = g_ptr_array_index(vars, 0);
    g_assert_cmpstr(v->type, ==, "int");
    v = g_ptr_array_index(vars, 1);
    g_assert_cmpstr(v->value, ==, "7");
    g_assert_null(v->type);
    g_assert_cmpint(v->reference, ==, 12);
    g_ptr_array_unref(vars);

    GArray* lines = NULL;
    GArray* verified = dap_parse_breakpoints(m->body, &lines);
    g_assert_cmpuint(verified->len, ==, 2);
    g_assert_true(g_array_index(verified, gboolean, 0));
    g_assert_false(g_array_index(verified, gboolean, 1));
    g_assert_cmpint(g_array_index(lines, gint, 0), ==, 4);
    g_assert_cmpint(g_array_index(lines, gint, 1), ==, 0);
    g_array_unref(verified);
    g_array_unref(lines);

    gint64 ref = -1;
    gchar* res = dap_parse_evaluate(m->body, &ref);
    g_assert_cmpstr(res, ==, "0x10");
    g_assert_cmpint(ref, ==, 0);
    g_free(res);
    dap_message_free(m);
    g_assert_null(dap_parse_threads(NULL));
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/dap_protocol/outgoing", test_outgoing);
    g_test_add_func("/dap_protocol/messages", test_messages);
    g_test_add_func("/dap_protocol/bodies", test_bodies);
    return g_test_run();
}

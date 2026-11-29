/* One debug adapter process (see dap_client.h) */
#include "debug/dap_client.h"
#include "code/lsp_protocol.h"

#include <string.h>

#define READ_CHUNK 65536
#define EXIT_DELAY_MS 2000

typedef struct {
    DapResponseFunc func;
    gpointer data;
    GDestroyNotify destroy;
} Pending;

struct DapClient {
    GSubprocess* proc;
    GOutputStream* in;     /* adapter stdin */
    GInputStream* out;     /* adapter stdout */
    GInputStream* err;     /* adapter stderr */
    GCancellable* cancellable;
    LspReader* reader;     /* the framing is the LSP's */
    gboolean gone;
    gint64 next_seq;
    GHashTable* pending;   /* seq (gint64*) -> Pending* */
    GQueue* writes;        /* framed messages to write (GBytes*) */
    gboolean writing;
    DapEventFunc on_event;
    DapErrorTextFunc on_error_text;
    DapGoneFunc on_gone;
    gpointer data;
};

static void pending_free(gpointer p) {
    Pending* pd = p;
    if (pd->destroy != NULL) pd->destroy(pd->data);
    g_free(pd);
}

static void write_next(DapClient* c);

static void go(DapClient* c) {
    if (c->gone) return;
    c->gone = TRUE;
    g_cancellable_cancel(c->cancellable);
    GHashTable* pending = c->pending;
    c->pending = g_hash_table_new_full(g_int64_hash, g_int64_equal, g_free, pending_free);
    GHashTableIter it;
    gpointer key, value;
    g_hash_table_iter_init(&it, pending);
    while (g_hash_table_iter_next(&it, &key, &value)) {
        Pending* pd = value;
        if (pd->func != NULL) pd->func(c, NULL, pd->data);
    }
    g_hash_table_destroy(pending);
    if (c->on_gone != NULL) c->on_gone(c, c->data);
}

static void on_written(GObject* source, GAsyncResult* res, gpointer data) {
    GError* err = NULL;
    gssize n = g_output_stream_write_bytes_finish(G_OUTPUT_STREAM(source), res, &err);
    if (err != NULL && g_error_matches(err, G_IO_ERROR, G_IO_ERROR_CANCELLED)) {
        g_error_free(err);
        return; /* the client is gone */
    }
    DapClient* c = data;
    c->writing = FALSE;
    if (n < 0) {
        g_clear_error(&err);
        go(c);
        return;
    }
    GBytes* head = g_queue_pop_head(c->writes);
    if (head != NULL && (gsize)n < g_bytes_get_size(head)) {
        GBytes* rest = g_bytes_new_from_bytes(head, (gsize)n, g_bytes_get_size(head) - (gsize)n);
        g_queue_push_head(c->writes, rest);
    }
    if (head != NULL) g_bytes_unref(head);
    write_next(c);
}

static void write_next(DapClient* c) {
    if (c->writing || c->gone || g_queue_is_empty(c->writes)) return;
    c->writing = TRUE;
    g_output_stream_write_bytes_async(c->in, g_queue_peek_head(c->writes), G_PRIORITY_DEFAULT, c->cancellable,
                                      on_written, c);
}

/* Frame and write a message (taken) */
static void send(DapClient* c, gchar* body) {
    if (c->gone) {
        g_free(body);
        return;
    }
    gsize len = 0;
    gchar* framed = lsp_frame(body, &len);
    g_free(body);
    g_queue_push_tail(c->writes, g_bytes_new_take(framed, len));
    write_next(c);
}

static void handle(DapClient* c, DapMessage* msg) {
    switch (msg->type) {
    case DAP_MSG_RESPONSE: {
        Pending* pd = NULL;
        gpointer key = NULL;
        if (!g_hash_table_steal_extended(c->pending, &msg->request_seq, &key, (gpointer*)&pd)) return;
        g_free(key);
        if (pd->func != NULL) pd->func(c, msg, pd->data);
        pending_free(pd);
        break;
    }
    case DAP_MSG_EVENT:
        if (c->on_event != NULL) c->on_event(c, msg, c->data);
        break;
    case DAP_MSG_REQUEST: /* runInTerminal, startDebugging: not done here */
        send(c, dap_response_error(c->next_seq++, msg->seq, msg->command, "not supported by LookinFiles"));
        break;
    }
}

static void read_next(DapClient* c);

static void on_read(GObject* source, GAsyncResult* res, gpointer data) {
    GError* err = NULL;
    GBytes* bytes = g_input_stream_read_bytes_finish(G_INPUT_STREAM(source), res, &err);
    if (err != NULL && g_error_matches(err, G_IO_ERROR, G_IO_ERROR_CANCELLED)) {
        g_error_free(err);
        if (bytes != NULL) g_bytes_unref(bytes);
        return;
    }
    DapClient* c = data;
    if (bytes == NULL || g_bytes_get_size(bytes) == 0) {
        g_clear_error(&err);
        if (bytes != NULL) g_bytes_unref(bytes);
        go(c);
        return;
    }
    gsize len = 0;
    const gchar* chunk = g_bytes_get_data(bytes, &len);
    lsp_reader_feed(c->reader, chunk, len);
    g_bytes_unref(bytes);
    gchar* body;
    gsize body_len = 0;
    while (!c->gone && (body = lsp_reader_next(c->reader, &body_len)) != NULL) {
        DapMessage* msg = dap_message_parse(body, body_len);
        if (msg != NULL) {
            handle(c, msg);
            dap_message_free(msg);
        }
    }
    if (!c->gone) read_next(c);
}

static void read_next(DapClient* c) {
    g_input_stream_read_bytes_async(c->out, READ_CHUNK, G_PRIORITY_DEFAULT, c->cancellable, on_read, c);
}

static void read_err_next(DapClient* c);

static void on_err_read(GObject* source, GAsyncResult* res, gpointer data) {
    GError* err = NULL;
    GBytes* bytes = g_input_stream_read_bytes_finish(G_INPUT_STREAM(source), res, &err);
    if (err != NULL && g_error_matches(err, G_IO_ERROR, G_IO_ERROR_CANCELLED)) {
        g_error_free(err);
        if (bytes != NULL) g_bytes_unref(bytes);
        return;
    }
    g_clear_error(&err);
    DapClient* c = data;
    if (bytes == NULL || g_bytes_get_size(bytes) == 0) {
        if (bytes != NULL) g_bytes_unref(bytes);
        return; /* stdout's end says when the adapter is gone */
    }
    gsize len = 0;
    const gchar* chunk = g_bytes_get_data(bytes, &len);
    gchar* text = g_utf8_make_valid(chunk, (gssize)len);
    g_bytes_unref(bytes);
    if (c->on_error_text != NULL) c->on_error_text(c, text, c->data);
    g_free(text);
    read_err_next(c);
}

static void read_err_next(DapClient* c) {
    g_input_stream_read_bytes_async(c->err, READ_CHUNK, G_PRIORITY_DEFAULT, c->cancellable, on_err_read, c);
}

DapClient* dap_client_new(gchar** argv, const gchar* cwd, DapEventFunc on_event, DapErrorTextFunc on_error_text,
                          DapGoneFunc on_gone, gpointer data, GError** error) {
    if (argv == NULL || argv[0] == NULL) {
        g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT, "No debug adapter command");
        return NULL;
    }
    GSubprocessLauncher* launcher = g_subprocess_launcher_new(
        G_SUBPROCESS_FLAGS_STDIN_PIPE | G_SUBPROCESS_FLAGS_STDOUT_PIPE | G_SUBPROCESS_FLAGS_STDERR_PIPE);
    if (cwd != NULL) g_subprocess_launcher_set_cwd(launcher, cwd);
    GSubprocess* proc = g_subprocess_launcher_spawnv(launcher, (const gchar* const*)argv, error);
    g_object_unref(launcher);
    if (proc == NULL) return NULL;
    DapClient* c = g_new0(DapClient, 1);
    c->proc = proc;
    c->in = g_subprocess_get_stdin_pipe(proc);
    c->out = g_subprocess_get_stdout_pipe(proc);
    c->err = g_subprocess_get_stderr_pipe(proc);
    c->cancellable = g_cancellable_new();
    c->reader = lsp_reader_new();
    c->next_seq = 1;
    c->pending = g_hash_table_new_full(g_int64_hash, g_int64_equal, g_free, pending_free);
    c->writes = g_queue_new();
    c->on_event = on_event;
    c->on_error_text = on_error_text;
    c->on_gone = on_gone;
    c->data = data;
    read_next(c);
    read_err_next(c);
    return c;
}

gint64 dap_client_request(DapClient* client, const gchar* command, const gchar* arguments, DapResponseFunc func,
                          gpointer data, GDestroyNotify destroy) {
    if (client == NULL || client->gone) {
        if (destroy != NULL) destroy(data);
        return 0;
    }
    gint64 seq = client->next_seq++;
    Pending* pd = g_new0(Pending, 1);
    pd->func = func;
    pd->data = data;
    pd->destroy = destroy;
    g_hash_table_insert(client->pending, g_memdup2(&seq, sizeof seq), pd);
    send(client, dap_request(seq, command, arguments));
    return seq;
}

gboolean dap_client_alive(DapClient* client) {
    return client != NULL && !client->gone;
}

static gboolean force_exit(gpointer data) {
    g_object_set_data(G_OBJECT(data), "dap-exit-timeout", NULL); /* fired: nothing to remove */
    g_subprocess_force_exit(G_SUBPROCESS(data));
    return G_SOURCE_REMOVE;
}

static void on_exited(GObject* source, GAsyncResult* res, gpointer data) {
    (void)data;
    g_subprocess_wait_finish(G_SUBPROCESS(source), res, NULL);
    guint timeout = GPOINTER_TO_UINT(g_object_get_data(source, "dap-exit-timeout"));
    if (timeout != 0) g_source_remove(timeout);
    g_object_unref(source);
}

void dap_client_free(DapClient* client) {
    if (client == NULL) return;
    DapClient* c = client;
    g_cancellable_cancel(c->cancellable);
    g_output_stream_close(c->in, NULL, NULL);
    guint timeout = g_timeout_add(EXIT_DELAY_MS, force_exit, c->proc);
    g_object_set_data(G_OBJECT(c->proc), "dap-exit-timeout", GUINT_TO_POINTER(timeout));
    g_subprocess_wait_async(c->proc, NULL, on_exited, NULL);
    c->proc = NULL; /* owned by the wait */
    g_hash_table_destroy(c->pending);
    g_queue_free_full(c->writes, (GDestroyNotify)g_bytes_unref);
    lsp_reader_free(c->reader);
    g_object_unref(c->cancellable);
    g_free(c);
}

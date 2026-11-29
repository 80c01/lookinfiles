#ifndef DAP_CLIENT_H
#define DAP_CLIENT_H

/* One debug adapter process (docs/debugger.md): started with GSubprocess,
 * spoken to over stdin / stdout with dap_protocol messages, asynchronously
 * on the thread-default main context (the UI thread). Its standard error
 * comes as text (gdb's own messages). Reverse requests (runInTerminal...)
 * are answered as failed. No widgets, unit-tested with a fake adapter.
 *
 * Never free a client from one of its own callbacks: defer it to an idle
 * callback. */
#include <gio/gio.h>

#include "debug/dap_protocol.h"

typedef struct DapClient DapClient;

/* A response: msg NULL when the adapter went away before it answered */
typedef void (*DapResponseFunc)(DapClient* client, const DapMessage* msg, gpointer data);
/* An event (stopped, output, terminated...) */
typedef void (*DapEventFunc)(DapClient* client, const DapMessage* msg, gpointer data);
/* Text the adapter wrote on its standard error */
typedef void (*DapErrorTextFunc)(DapClient* client, const gchar* text, gpointer data);
/* The adapter ended (or its pipes closed): no more callbacks after it */
typedef void (*DapGoneFunc)(DapClient* client, gpointer data);

/* Start argv (argv[0] looked up in PATH) in cwd (NULL: ours); NULL with
 * error when it cannot start */
DapClient* dap_client_new(gchar** argv, const gchar* cwd, DapEventFunc on_event, DapErrorTextFunc on_error_text,
                          DapGoneFunc on_gone, gpointer data, GError** error);

/* Send a request (arguments: a JSON object or NULL); func gets the answer
 * (destroy frees data afterwards). Its seq, 0 when the adapter is gone
 * (func is not called). */
gint64 dap_client_request(DapClient* client, const gchar* command, const gchar* arguments, DapResponseFunc func,
                          gpointer data, GDestroyNotify destroy);

/* Whether the adapter still runs */
gboolean dap_client_alive(DapClient* client);

/* Close the adapter's input and free the client (killed after a delay if it
 * does not exit); pending answers are dropped without calling their
 * functions */
void dap_client_free(DapClient* client);

#endif /* DAP_CLIENT_H */

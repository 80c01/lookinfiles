#ifndef DAP_PROTOCOL_H
#define DAP_PROTOCOL_H

/* The Debug Adapter Protocol (docs/debugger.md): the messages a debugger
 * front end exchanges with an adapter (gdb -i dap, lldb-dap, debugpy), with
 * the Content-Length framing of the LSP (lsp_protocol). Lines and columns
 * start at 1, paths are file paths. Pure GLib (layer 1), unit-tested. */
#include <glib.h>

#include "formats/json_view.h"

/* --- Outgoing --- */

/* A request: {"seq", "type":"request", "command", "arguments"} (arguments:
 * a JSON object, or NULL) */
gchar* dap_request(gint64 seq, const gchar* command, const gchar* arguments);
/* The answer to an adapter's request (runInTerminal...): failed, with message */
gchar* dap_response_error(gint64 seq, gint64 request_seq, const gchar* command, const gchar* message);

gchar* dap_args_initialize(const gchar* adapter_id);
/* setBreakpoints of path: lines (1-based), conditions (NULL, or one per line:
 * NULL or "" for none) */
gchar* dap_args_set_breakpoints(const gchar* path, const gint* lines, const gchar* const* conditions, guint n);
/* continue, next, stepIn, stepOut, pause */
gchar* dap_args_thread(gint64 thread_id);
gchar* dap_args_stack_trace(gint64 thread_id, gint levels);
gchar* dap_args_scopes(gint64 frame_id);
gchar* dap_args_variables(gint64 reference);
/* evaluate expression in frame_id (< 0: none; gdb numbers frames from 0);
 * context "repl" (gdb: a gdb command), "watch", "hover" */
gchar* dap_args_evaluate(const gchar* expression, gint64 frame_id, const gchar* context);
gchar* dap_args_disconnect(gboolean terminate);

/* --- Incoming --- */

typedef enum {
    DAP_MSG_RESPONSE,
    DAP_MSG_EVENT,
    DAP_MSG_REQUEST /* a reverse request of the adapter */
} DapMessageType;

typedef struct {
    gchar* text;              /* owns the text the JSON tree points into */
    JsonValue* root;
    DapMessageType type;
    gint64 seq;
    gint64 request_seq;       /* responses */
    gboolean success;         /* responses */
    gchar* command;           /* responses and requests */
    gchar* event;             /* events */
    gchar* message;           /* a failed response's message, or NULL */
    const JsonValue* body;    /* responses and events, or NULL */
    const JsonValue* arguments; /* requests */
} DapMessage;

/* Parse a message body (taken); NULL when it is not a DAP message */
DapMessage* dap_message_parse(gchar* body, gsize len);
void dap_message_free(DapMessage* msg);

typedef struct {
    gboolean configuration_done;   /* supportsConfigurationDoneRequest */
    gboolean conditional_breakpoints;
    gboolean terminate;            /* supportsTerminateRequest */
    gboolean evaluate_for_hovers;
} DapCapabilities;

/* The capabilities of an initialize response's body */
void dap_parse_capabilities(const JsonValue* body, DapCapabilities* out);

typedef struct {
    gint64 id;
    gchar* name;
} DapThread;

typedef struct {
    gint64 id;
    gchar* name;     /* the function */
    gchar* path;     /* its source file, or NULL (no source) */
    gint line;       /* 1-based, 0 when unknown */
    gint column;
} DapFrame;

typedef struct {
    gchar* name;
    gint64 reference; /* variablesReference */
    gboolean expensive;
} DapScope;

typedef struct {
    gchar* name;
    gchar* value;
    gchar* type;      /* or NULL */
    gint64 reference; /* > 0: it has children */
} DapVariable;

typedef struct {
    gchar* reason;    /* "breakpoint", "step", "exception", "pause", "entry"... */
    gchar* text;      /* description or text, or NULL */
    gint64 thread_id; /* 0 when none */
    gboolean all_threads;
} DapStopped;

void dap_thread_free(DapThread* t);
void dap_frame_free(DapFrame* f);
void dap_scope_free(DapScope* s);
void dap_variable_free(DapVariable* v);
void dap_stopped_clear(DapStopped* s);

/* The lists of the responses' bodies (NULL: none) */
GPtrArray* dap_parse_threads(const JsonValue* body);
GPtrArray* dap_parse_stack(const JsonValue* body);
GPtrArray* dap_parse_scopes(const JsonValue* body);
GPtrArray* dap_parse_variables(const JsonValue* body);
/* setBreakpoints: verified per breakpoint, in the order sent (gboolean in a
 * GArray), and the line the adapter moved each to (0: as sent) */
GArray* dap_parse_breakpoints(const JsonValue* body, GArray** lines);
/* evaluate: the result (NULL when none), *reference its children */
gchar* dap_parse_evaluate(const JsonValue* body, gint64* reference);

/* The events' bodies */
gboolean dap_parse_stopped(const JsonValue* body, DapStopped* out);
/* output: its category ("console", "stdout", "stderr"...; NULL) and text */
gchar* dap_parse_output(const JsonValue* body, gchar** category);
/* exited: the exit code (-1 when none) */
gint dap_parse_exited(const JsonValue* body);
/* breakpoint (an adapter's change): whether it is verified, its line and
 * file (NULL when not said; caller frees); FALSE without a breakpoint */
gboolean dap_parse_breakpoint_event(const JsonValue* body, gboolean* verified, gint* line, gchar** path);

#endif /* DAP_PROTOCOL_H */

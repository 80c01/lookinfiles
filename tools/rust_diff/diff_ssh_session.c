/* Differential test of ssh_session (tools/rust_difftest.sh src/core/ssh_session.c):
 * the old C (c_ssh_*) and the Rust (ssh_*), one after the other in each
 * round with the same random choices, each side with its own runtime
 * folder. A round picks the ssh program (default, a fake ssh script, empty,
 * missing), the variables set for the programs, the "master missing"
 * callback, multiplexing (on, or off: a runtime folder that is not
 * private), the transport (the ssh program, or libssh with a link up to a
 * libssh test server and the relay serving) and a target (host, user,
 * port, identity file in every form, the linked machine), then runs a few
 * operations: command lines and options for every flag, destination,
 * control path, transport, quoting, a master connection (connected,
 * refused, ssh missing, checked without multiplexing) and the commands
 * through it, ssh_exec_async(), ssh_exec_sync() and ssh_spawn() (on the
 * link's exec channels with libssh, from a worker thread or the main one),
 * the cleanup of stale sockets and a launcher's variables and session.
 * Everything each side returns or calls back must be the same, up to the
 * relay ticket's id and the side's runtime folder.
 *
 * usage: run <rounds> <seed> */
#include "core/ssh_link.h"
#include "core/ssh_process.h"
#include "core/ssh_relay.h"
#include "core/ssh_session.h"

#include "../../tests/ssh_test_server.h"

#include <glib/gstdio.h>
#include <signal.h>
#include <string.h>
#include <sys/wait.h>

void c_ssh_session_set_program(const gchar* program);
void c_ssh_session_set_env(const gchar* name, const gchar* value);
void c_ssh_session_on_master_missing(SshMasterMissingFunc func, gpointer data);
gchar* c_ssh_session_destination(const SshTarget* target);
GPtrArray* c_ssh_session_options(const SshTarget* target, SshArgvFlags flags);
GPtrArray* c_ssh_session_argv(const SshTarget* target, SshArgvFlags flags);
GSubprocessLauncher* c_ssh_session_launcher(GSubprocessFlags flags);
gboolean c_ssh_session_can_multiplex(void);
gboolean c_ssh_session_shares_connection(void);
gboolean c_ssh_session_has_libssh(void);
void c_ssh_session_choose_libssh(gint choice);
SshTransport c_ssh_session_transport(const SshTarget* target);
gchar* c_ssh_session_control_path(const SshTarget* target);
guint c_ssh_session_cleanup_stale(void);
SshMaster* c_ssh_master_start(const SshTarget* target, SshMasterFunc ready, gpointer data);
void c_ssh_master_stop(SshMaster* master);
gboolean c_ssh_master_is_up(const SshMaster* master);
void c_ssh_exec_async(const SshTarget* target, const gchar* command, const gchar* input, GCancellable* cancel,
                      SshExecFunc done, gpointer data);
gboolean c_ssh_exec_sync(const SshTarget* target, const gchar* command, GBytes* input, GCancellable* cancel,
                         gint* status, GBytes** out, GError** error);
SshProcess* c_ssh_spawn(const SshTarget* target, const gchar* command, GError** error);
gchar* c_ssh_session_quote(const gchar* arg);

typedef struct {
    void (*set_program)(const gchar*);
    void (*set_env)(const gchar*, const gchar*);
    void (*on_missing)(SshMasterMissingFunc, gpointer);
    gchar* (*destination)(const SshTarget*);
    GPtrArray* (*options)(const SshTarget*, SshArgvFlags);
    GPtrArray* (*argv)(const SshTarget*, SshArgvFlags);
    GSubprocessLauncher* (*launcher)(GSubprocessFlags);
    gboolean (*can_multiplex)(void);
    gboolean (*shares)(void);
    gboolean (*has_libssh)(void);
    void (*choose)(gint);
    SshTransport (*transport)(const SshTarget*);
    gchar* (*control_path)(const SshTarget*);
    guint (*cleanup)(void);
    SshMaster* (*m_start)(const SshTarget*, SshMasterFunc, gpointer);
    void (*m_stop)(SshMaster*);
    gboolean (*m_up)(const SshMaster*);
    void (*exec_async)(const SshTarget*, const gchar*, const gchar*, GCancellable*, SshExecFunc, gpointer);
    gboolean (*exec_sync)(const SshTarget*, const gchar*, GBytes*, GCancellable*, gint*, GBytes**, GError**);
    SshProcess* (*spawn)(const SshTarget*, const gchar*, GError**);
    gchar* (*quote)(const gchar*);
} Api;

static const Api apis[2] = {
    { c_ssh_session_set_program, c_ssh_session_set_env, c_ssh_session_on_master_missing, c_ssh_session_destination,
      c_ssh_session_options, c_ssh_session_argv, c_ssh_session_launcher, c_ssh_session_can_multiplex,
      c_ssh_session_shares_connection, c_ssh_session_has_libssh, c_ssh_session_choose_libssh,
      c_ssh_session_transport, c_ssh_session_control_path, c_ssh_session_cleanup_stale, c_ssh_master_start,
      c_ssh_master_stop, c_ssh_master_is_up, c_ssh_exec_async, c_ssh_exec_sync, c_ssh_spawn, c_ssh_session_quote },
    { ssh_session_set_program, ssh_session_set_env, ssh_session_on_master_missing, ssh_session_destination,
      ssh_session_options, ssh_session_argv, ssh_session_launcher, ssh_session_can_multiplex,
      ssh_session_shares_connection, ssh_session_has_libssh, ssh_session_choose_libssh, ssh_session_transport,
      ssh_session_control_path, ssh_session_cleanup_stale, ssh_master_start, ssh_master_stop, ssh_master_is_up,
      ssh_exec_async, ssh_exec_sync, ssh_spawn, ssh_session_quote },
};

/* The fake ssh of tests/test_ssh_session.c, with the exit status of a
 * command "exit<n>" or "exit <n>" (the master's check without
 * multiplexing) and stderr */
static const gchar* FAKE_SSH =
    "#!/bin/sh\n"
    "sock=''; master=0; dest=''; cmd=''; opts=''\n"
    "while [ $# -gt 0 ]; do\n"
    "  case \"$1\" in\n"
    "    -o) case \"$2\" in ControlPath=*) sock=\"${2#ControlPath=}\";; esac; opts=\"$opts,$2\"; shift 2; continue;;\n"
    "    -N) master=1;;\n"
    "    -t) ;;\n"
    "    *) if [ -z \"$dest\" ]; then dest=\"$1\"; else cmd=\"$1\"; fi;;\n"
    "  esac\n"
    "  shift\n"
    "done\n"
    "case \"$dest\" in *fail) printf '\\v  Permission denied (publickey).\\f \\v\\n' >&2; exit 255;; esac\n"
    "case \"$dest\" in *quiet) exit 255;; esac\n"
    "if [ $master = 1 ]; then\n"
    "  trap 'rm -f \"$sock\"; exit 0' TERM\n"
    "  : > \"$sock\"\n"
    "  sleep 30 & wait\n"
    "  exit 0\n"
    "fi\n"
    "printf '%s|%s|%s|' \"$dest\" \"$cmd\" \"$FOO\"\n"
    "case \"$cmd\" in exit[0-9]*|'exit '[0-9]*) echo \"err of $cmd\" >&2; cat; exit ${cmd#exit};; esac\n"
    "cat\n";

static gchar* tmp;
static gchar* fake;
static gchar* run_dir[2];   /* multiplexing */
static gchar* nomux_dir[2]; /* its lookinfiles folder not private */
static SshTestServer* server;
static SshTarget link_target;
static SshLink* link_up;
static guint64 comparisons;
static guint64 differences;
static GString* missing_log;

/* ------------------------------------------------------------------------- */
/* Helpers                                                                   */
/* ------------------------------------------------------------------------- */

static void drain(void) {
    while (g_main_context_iteration(NULL, FALSE)) {}
}

static void wait_flag(gboolean* flag, gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (!*flag && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
}

static void log_str(GString* res, const gchar* name, const gchar* s) {
    if (s == NULL) {
        g_string_append_printf(res, " %s=NULL", name);
        return;
    }
    gchar* e = g_strescape(s, NULL);
    g_string_append_printf(res, " %s=\"%s\"", name, e);
    g_free(e);
}

static void log_bytes(GString* res, const gchar* name, GBytes* b) {
    if (b == NULL) {
        g_string_append_printf(res, " %s=NULL", name);
        return;
    }
    gsize n = 0;
    const gchar* d = g_bytes_get_data(b, &n);
    gchar* s = g_strndup(d != NULL ? d : "", n);
    gchar* e = g_strescape(s, NULL);
    g_string_append_printf(res, " %s=%" G_GSIZE_FORMAT ":\"%s\"", name, n, e);
    g_free(e);
    g_free(s);
}

static void log_error(GString* res, const GError* e) {
    if (e == NULL) return;
    g_string_append_printf(res, " error=%s/%d", g_quark_to_string(e->domain), e->code);
    log_str(res, "msg", e->message);
}

static void log_array(GString* res, const gchar* name, GPtrArray* a) {
    if (a == NULL) {
        g_string_append_printf(res, " %s=NULL", name);
        return;
    }
    g_string_append_printf(res, " %s=[", name);
    for (guint i = 0; i < a->len; i++) {
        gchar* e = g_strescape(a->pdata[i] != NULL ? (const gchar*)a->pdata[i] : "(null)", NULL);
        g_string_append_printf(res, "%s%s", i ? "|" : "", e);
        g_free(e);
    }
    g_string_append(res, "]");
}

static void on_missing(const SshTarget* t, gpointer data) {
    g_string_append_printf(missing_log, " missing(%s,%s,%d,%s,%s)", t->host != NULL ? t->host : "NULL",
                           t->user != NULL ? t->user : "NULL", t->port,
                           t->identity_file != NULL ? t->identity_file : "NULL", (const gchar*)data);
}

/* Replace every occurrence of from in s by to */
static void replace_all(GString* s, const gchar* from, const gchar* to) {
    if (from == NULL || from[0] == '\0') return;
    gsize fl = strlen(from);
    gchar* p;
    gsize start = 0;
    while ((p = strstr(s->str + start, from)) != NULL) {
        gsize pos = (gsize)(p - s->str);
        g_string_erase(s, (gssize)pos, (gssize)fl);
        g_string_insert(s, (gssize)pos, to);
        start = pos + strlen(to);
    }
}

/* The relay ticket ids ("--ssh-channel|<port>|<pid>-<n>") */
static void normalize_ids(GString* s) {
    const gchar* key = "--ssh-channel|";
    gchar* p;
    gsize start = 0;
    while ((p = strstr(s->str + start, key)) != NULL) {
        gsize pos = (gsize)(p - s->str) + strlen(key);
        gsize port_end = pos;
        while (g_ascii_isdigit(s->str[port_end])) port_end++;
        if (s->str[port_end] == '|') {
            gsize id_start = port_end + 1;
            gsize id_end = id_start;
            while (g_ascii_isdigit(s->str[id_end]) || s->str[id_end] == '-') id_end++;
            g_string_erase(s, (gssize)id_start, (gssize)(id_end - id_start));
            g_string_insert(s, (gssize)id_start, "ID");
        }
        start = pos;
    }
}

/* ------------------------------------------------------------------------- */
/* Choices                                                                   */
/* ------------------------------------------------------------------------- */

#define N_OPS 4

typedef struct {
    guint program;  /* 0 fake, 1 default, 2 empty, 3 missing */
    gboolean nomux;
    gint libssh;    /* 0 the ssh program, 1 libssh */
    gboolean missing_cb;
    guint foo;      /* 0 unset, 1 a value, 2 a value with spaces, then 3: set and removed */
    gboolean bar;
    guint host;     /* 0 h<round>, 1 fail, 2 quiet, 3 NULL, 4 the linked machine, 5 "" */
    guint user;     /* 0 NULL, 1 "", 2 me, 3 "a b" */
    guint port;     /* 0 0, 1 22, 2 2222, 3 -5, 4 65535 */
    guint ident;    /* 0 NULL, 1 "", 2 /k/id, 3 "/k/id rsa", 4 "/k/a\tb" */
    guint nops;
    guint op[N_OPS];
    guint flags[N_OPS];
    guint cmd[N_OPS];
    guint input[N_OPS];
    gboolean thread[N_OPS];
    gboolean with_cancel[N_OPS];
    guint quote[N_OPS];
} Choice;

enum { OP_ARGV, OP_OPTIONS, OP_INFO, OP_QUOTE, OP_MASTER, OP_EXEC_ASYNC, OP_EXEC_SYNC, OP_SPAWN, OP_CLEANUP,
       OP_LAUNCHER, N_OP_KINDS };

static const gchar* const COMMANDS[] = { "hello", "exit42", "echo-cmd:a b", "nosuch", "echo", NULL, "exit3",
                                         "exit0", "exit255" };
#define N_CMDS G_N_ELEMENTS(COMMANDS)
static const gchar* const INPUTS[] = { NULL, "", "some input\n", "x\ty\nz" };
static const gchar* const QUOTES[] = { "", "plain", "a b", "it's", "$HOME;rm", "\"q\"", "tab\there", "new\nline",
                                       NULL, "é", "\\" };

static void pick(GRand* r, Choice* c) {
    memset(c, 0, sizeof *c);
    guint p = (guint)g_rand_int_range(r, 0, 100);
    c->program = p < 85 ? 0 : p < 92 ? 1 : p < 96 ? 2 : 3;
    c->nomux = g_rand_int_range(r, 0, 100) < 20;
    c->libssh = g_rand_int_range(r, 0, 100) < 35 ? 1 : 0;
    c->missing_cb = g_rand_int_range(r, 0, 100) < 70;
    c->foo = (guint)g_rand_int_range(r, 0, 4);
    c->bar = g_rand_boolean(r);
    guint h = (guint)g_rand_int_range(r, 0, 100);
    c->host = h < 46 ? 0 : h < 56 ? 1 : h < 64 ? 2 : h < 67 ? 3 : h < 95 ? 4 : 5;
    if (c->libssh && g_rand_int_range(r, 0, 100) < 50) c->host = 4; /* the linked machine */
    c->user = (guint)g_rand_int_range(r, 0, 4);
    c->port = (guint)g_rand_int_range(r, 0, 5);
    c->ident = (guint)g_rand_int_range(r, 0, 5);
    c->nops = (guint)g_rand_int_range(r, 1, N_OPS + 1);
    for (guint i = 0; i < c->nops; i++) {
        c->op[i] = (guint)g_rand_int_range(r, 0, N_OP_KINDS);
        c->flags[i] = (guint)g_rand_int_range(r, 0, 8);
        c->cmd[i] = (guint)g_rand_int_range(r, 0, (gint32)N_CMDS);
        c->input[i] = (guint)g_rand_int_range(r, 0, (gint32)G_N_ELEMENTS(INPUTS));
        c->thread[i] = g_rand_int_range(r, 0, 100) < 70;
        c->with_cancel[i] = g_rand_int_range(r, 0, 100) < 10;
        c->quote[i] = (guint)g_rand_int_range(r, 0, (gint32)G_N_ELEMENTS(QUOTES));
    }
}

/* ------------------------------------------------------------------------- */
/* Operations                                                                */
/* ------------------------------------------------------------------------- */

typedef struct {
    gboolean done;
    gint status;
    gchar* out;
    gchar* err;
    GError* error;
} ExecResult;

static void on_exec(gint status, const gchar* out, const gchar* err, const GError* error, gpointer data) {
    ExecResult* r = data;
    r->done = TRUE;
    r->status = status;
    r->out = g_strdup(out);
    r->err = g_strdup(err);
    r->error = error != NULL ? g_error_copy(error) : NULL;
}

typedef struct {
    gboolean done;
    gint calls;
    gboolean ok;
    gchar* text;
} MasterResult;

static void on_master(SshMaster* m, gboolean ok, const gchar* text, gpointer data) {
    (void)m;
    MasterResult* r = data;
    r->done = TRUE;
    r->calls++;
    r->ok = ok;
    g_free(r->text);
    r->text = g_strdup(text);
}

typedef struct {
    const Api* api;
    const SshTarget* t;
    const gchar* cmd;
    const gchar* input;
    gboolean spawn;
    GCancellable* cancel;
    GString* res;
    gboolean done;
} Work;

static void do_sync(Work* w) {
    GError* error = NULL;
    if (w->spawn) {
        SshProcess* p = w->api->spawn(w->t, w->cmd, &error);
        g_string_append_printf(w->res, " spawn=%s", p != NULL ? "ok" : "NULL");
        log_error(w->res, error);
        if (p != NULL) {
            GOutputStream* in = ssh_process_get_stdin(p);
            if (w->input != NULL && in != NULL) g_output_stream_write_all(in, w->input, strlen(w->input), NULL, NULL, NULL);
            if (in != NULL) g_output_stream_close(in, NULL, NULL);
            GInputStream* out = ssh_process_get_stdout(p);
            GByteArray* all = g_byte_array_new();
            guint8 buf[4096];
            gssize n;
            while (out != NULL && (n = g_input_stream_read(out, buf, sizeof buf, NULL, NULL)) > 0) {
                g_byte_array_append(all, buf, (guint)n);
            }
            GBytes* b = g_byte_array_free_to_bytes(all);
            log_bytes(w->res, "out", b);
            g_bytes_unref(b);
            g_string_append_printf(w->res, " wait=%d", ssh_process_wait(p));
            ssh_process_free(p);
        }
    } else {
        gint status = -77;
        GBytes* out = NULL;
        GBytes* input = w->input != NULL ? g_bytes_new(w->input, strlen(w->input)) : NULL;
        gboolean ok = w->api->exec_sync(w->t, w->cmd, input, w->cancel, &status, &out, &error);
        g_string_append_printf(w->res, " sync=%d status=%d", ok, ok ? status : -77);
        log_bytes(w->res, "out", out);
        log_error(w->res, error);
        if (out != NULL) g_bytes_unref(out);
        if (input != NULL) g_bytes_unref(input);
    }
    g_clear_error(&error);
}

static gpointer work_thread(gpointer data) {
    Work* w = data;
    do_sync(w);
    g_atomic_int_set(&w->done, TRUE);
    return NULL;
}

static void run_work(Work* w, gboolean thread) {
    if (!thread) {
        /* the main thread as in the application: its context acquired */
        gboolean acquired = w->spawn && g_main_context_acquire(NULL);
        do_sync(w);
        if (acquired) g_main_context_release(NULL);
        return;
    }
    GThread* th = g_thread_new("work", work_thread, w);
    while (!g_atomic_int_get(&w->done)) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_thread_join(th);
}

static void op_master(const Api* api, const SshTarget* t, const Choice* c, guint i, GString* res) {
    MasterResult r = { 0 };
    SshMaster* m = api->m_start(t, on_master, &r);
    wait_flag(&r.done, 5000);
    g_string_append_printf(res, " master: calls=%d ok=%d up=%d", r.calls, r.ok, api->m_up(m));
    log_str(res, "text", r.text);
    if (r.ok && c->cmd[i] != 5) {
        /* a command through it */
        ExecResult x = { 0 };
        api->exec_async(t, COMMANDS[c->cmd[i]], INPUTS[c->input[i]], NULL, on_exec, &x);
        wait_flag(&x.done, 5000);
        g_string_append_printf(res, " via-master: status=%d", x.status);
        log_str(res, "out", x.out);
        log_str(res, "err", x.err);
        log_error(res, x.error);
        g_free(x.out);
        g_free(x.err);
        g_clear_error(&x.error);
        /* and a waiting one, or a process */
        Work w = { api, t, COMMANDS[c->cmd[i]], INPUTS[c->input[i]], c->flags[i] & 1, NULL, res, FALSE };
        run_work(&w, TRUE);
    }
    gchar* sock = api->control_path(t);
    api->m_stop(m);
    g_string_append_printf(res, " after-stop: sock=%s calls=%d", sock == NULL ? "none" : g_file_test(sock, G_FILE_TEST_EXISTS) ? "left" : "gone", r.calls);
    g_free(sock);
    /* the wait ends after the stop: never a call */
    for (int k = 0; k < 20; k++) {
        drain();
        g_usleep(2000);
    }
    g_string_append_printf(res, " later-calls=%d", r.calls);
    g_free(r.text);
}

static void op_cleanup(const Api* api, GString* res) {
    gchar* rt = g_strdup(g_getenv("XDG_RUNTIME_DIR"));
    gchar* dir = g_build_filename(rt, "lookinfiles", "ssh", NULL);
    g_mkdir_with_parents(dir, 0700);
    pid_t dead = fork();
    if (dead == 0) _exit(0);
    waitpid(dead, NULL, 0);
    gchar* names[] = { g_strdup_printf("%ld-dead", (long)dead), g_strdup_printf("%ld-me", (long)getpid()),
                       g_strdup("1-init"), g_strdup("x-word"), g_strdup("0-zero"), g_strdup("-5-neg"),
                       g_strdup_printf("%ld", (long)dead), g_strdup_printf("%ldx-y", (long)dead) };
    for (gsize k = 0; k < G_N_ELEMENTS(names); k++) {
        gchar* p = g_build_filename(dir, names[k], NULL);
        g_file_set_contents(p, "", 0, NULL);
        g_free(p);
    }
    guint removed = api->cleanup();
    g_string_append_printf(res, " cleanup=%u left:", removed);
    for (gsize k = 0; k < G_N_ELEMENTS(names); k++) {
        gchar* p = g_build_filename(dir, names[k], NULL);
        g_string_append_printf(res, "%d", g_file_test(p, G_FILE_TEST_EXISTS) ? 1 : 0);
        g_remove(p);
        g_free(p);
        g_free(names[k]);
    }
    g_free(dir);
    g_free(rt);
}

static void op_launcher(const Api* api, GString* res) {
    GSubprocessLauncher* l = api->launcher(G_SUBPROCESS_FLAGS_STDOUT_PIPE);
    const gchar* argv[] = { "/bin/sh", "-c",
                            "printf '%s|%s|' \"$FOO\" \"${BAR-unset}\"; awk '{print ($6==$1)}' /proc/$$/stat", NULL };
    GError* e = NULL;
    GSubprocess* p = g_subprocess_launcher_spawnv(l, argv, &e);
    g_object_unref(l);
    if (p == NULL) {
        log_error(res, e);
        g_clear_error(&e);
        return;
    }
    gchar* out = NULL;
    g_subprocess_communicate_utf8(p, NULL, NULL, &out, NULL, NULL);
    log_str(res, "launcher", out);
    g_free(out);
    g_object_unref(p);
}

static void run_op(int side, const Choice* c, guint i, const SshTarget* t, GString* res) {
    const Api* api = &apis[side];
    guint op = c->op[i];
    g_string_append_printf(res, " {op%u", op);
    switch (op) {
    case OP_ARGV: {
        GPtrArray* a = api->argv(t, (SshArgvFlags)c->flags[i]);
        log_array(res, "argv", a);
        if (a != NULL) g_ptr_array_unref(a);
        break;
    }
    case OP_OPTIONS: {
        GPtrArray* a = api->options(t, (SshArgvFlags)c->flags[i]);
        log_array(res, "opts", a);
        g_ptr_array_unref(a);
        gchar* d = api->destination(t);
        log_str(res, "dest", d);
        g_free(d);
        d = api->destination(NULL);
        log_str(res, "dest-null", d);
        g_free(d);
        break;
    }
    case OP_INFO: {
        gchar* cp = api->control_path(t);
        log_str(res, "cpath", cp);
        g_free(cp);
        g_string_append_printf(res, " mux=%d shares=%d libssh=%d transport=%d/%d", api->can_multiplex(),
                               api->shares(), api->has_libssh(), api->transport(t), api->transport(NULL));
        break;
    }
    case OP_QUOTE: {
        gchar* q = api->quote(QUOTES[c->quote[i]]);
        log_str(res, "quote", q);
        g_free(q);
        break;
    }
    case OP_MASTER:
        op_master(api, t, c, i, res);
        break;
    case OP_EXEC_ASYNC: {
        ExecResult x = { 0 };
        GCancellable* cancel = c->with_cancel[i] ? g_cancellable_new() : NULL;
        if (cancel != NULL) g_cancellable_cancel(cancel);
        api->exec_async(t, COMMANDS[c->cmd[i]], INPUTS[c->input[i]], cancel, on_exec, &x);
        wait_flag(&x.done, 8000);
        g_string_append_printf(res, " async: done=%d status=%d", x.done, x.status);
        log_str(res, "out", x.out);
        log_str(res, "err", x.err);
        log_error(res, x.error);
        g_free(x.out);
        g_free(x.err);
        g_clear_error(&x.error);
        if (cancel != NULL) g_object_unref(cancel);
        break;
    }
    case OP_EXEC_SYNC:
    case OP_SPAWN: {
        GCancellable* cancel = c->with_cancel[i] && op == OP_EXEC_SYNC ? g_cancellable_new() : NULL;
        if (cancel != NULL) g_cancellable_cancel(cancel);
        /* a hanging echo without input would wait for an end that never comes */
        const gchar* cmd = COMMANDS[c->cmd[i]];
        Work w = { api, t, cmd, INPUTS[c->input[i]], op == OP_SPAWN, cancel, res, FALSE };
        run_work(&w, c->thread[i]);
        if (cancel != NULL) g_object_unref(cancel);
        break;
    }
    case OP_CLEANUP:
        op_cleanup(api, res);
        break;
    default:
        op_launcher(api, res);
        break;
    }
    drain();
    g_string_append(res, "}");
}

static void run_side(int side, const Choice* c, guint round, GString* res) {
    const Api* api = &apis[side];
    g_setenv("XDG_RUNTIME_DIR", c->nomux ? nomux_dir[side] : run_dir[side], TRUE);
    missing_log = g_string_new(NULL);
    static const gchar* const progs[] = { NULL, NULL, "", "/nonexistent/ssh" };
    api->set_program(c->program == 0 ? fake : progs[c->program]);
    api->on_missing(c->missing_cb ? on_missing : NULL, c->missing_cb ? (gpointer) "cb" : NULL);
    if (c->foo == 1) api->set_env("FOO", "foo-value");
    if (c->foo == 2) api->set_env("FOO", "two words");
    if (c->foo == 3) {
        api->set_env("FOO", "gone");
        api->set_env("FOO", NULL);
    }
    if (c->bar) api->set_env("BAR", "bar");
    api->set_env(NULL, "ignored");
    api->choose(c->libssh);

    gchar* host = g_strdup_printf("h%u", round);
    SshTarget t = { 0 };
    static const gchar* const users[] = { NULL, "", "me", "a b" };
    static const gint ports[] = { 0, 22, 2222, -5, 65535 };
    static const gchar* const idents[] = { NULL, "", "/k/id", "/k/id rsa", "/k/a\tb" };
    if (c->host == 4) {
        t = link_target;
    } else {
        static const gchar* const hosts[] = { NULL, "fail", "quiet", NULL, NULL, "" };
        t.host = c->host == 0 ? host : hosts[c->host];
        t.user = users[c->user];
        t.port = ports[c->port];
        t.identity_file = idents[c->ident];
    }
    for (guint i = 0; i < c->nops; i++) run_op(side, c, i, &t, res);
    drain();
    g_string_append_printf(res, " |%s", missing_log->str);
    g_string_free(missing_log, TRUE);
    missing_log = NULL;

    /* back to the defaults */
    api->choose(0);
    api->set_env("FOO", NULL);
    api->set_env("BAR", NULL);
    api->on_missing(NULL, NULL);
    api->set_program(fake);
    g_free(host);

    replace_all(res, run_dir[side], "RUN");
    replace_all(res, nomux_dir[side], "NOMUX");
    normalize_ids(res);
}

/* ------------------------------------------------------------------------- */
/* Setup                                                                     */
/* ------------------------------------------------------------------------- */

static void on_ask(SshLinkAsk* ask, SshLinkAskKind kind, const gchar* prompt, gpointer data) {
    (void)prompt;
    (void)data;
    if (kind == SSH_LINK_ASK_NOTICE) return;
    ssh_link_reply(ask, kind == SSH_LINK_ASK_CONFIRM ? "yes" : "sess-pw");
}

static void on_ready(SshLink* link, gboolean ok, const gchar* error_text, gpointer data) {
    (void)link;
    (void)error_text;
    gint* w = data;
    *w = ok ? 1 : 2;
}

static void quiet(const gchar* domain, GLogLevelFlags level, const gchar* message, gpointer data) {
    (void)domain;
    (void)level;
    (void)message;
    (void)data;
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    signal(SIGPIPE, SIG_IGN);
    guint rounds = (guint)atoi(argv[1]);
    GRand* r = g_rand_new_with_seed((guint32)atoi(argv[2]));
    tmp = g_dir_make_tmp("diff-ssh-session-XXXXXX", NULL);
    gchar* home = g_build_filename(tmp, "home", NULL);
    g_mkdir_with_parents(home, 0700);
    g_setenv("HOME", home, TRUE);
    g_free(home);
    g_unsetenv("SSH_AUTH_SOCK");
    g_unsetenv("LOOKINFILES_SSH_LIBSSH");
    g_unsetenv("FOO");
    g_unsetenv("BAR");
    g_log_set_handler(NULL, G_LOG_LEVEL_CRITICAL | G_LOG_LEVEL_WARNING, quiet, NULL);
    fake = g_build_filename(tmp, "fake-ssh", NULL);
    g_file_set_contents(fake, FAKE_SSH, -1, NULL);
    g_chmod(fake, 0700);
    /* the default program "ssh" is the fake too */
    gchar* bin = g_build_filename(tmp, "bin", NULL);
    g_mkdir_with_parents(bin, 0700);
    gchar* fake_ssh = g_build_filename(bin, "ssh", NULL);
    g_file_set_contents(fake_ssh, FAKE_SSH, -1, NULL);
    g_chmod(fake_ssh, 0700);
    gchar* path = g_strconcat(bin, ":", g_getenv("PATH"), NULL);
    g_setenv("PATH", path, TRUE);
    g_free(path);
    g_free(fake_ssh);
    g_free(bin);
    for (int side = 0; side < 2; side++) {
        run_dir[side] = g_build_filename(tmp, side == 0 ? "run-c" : "run-rust", NULL);
        g_mkdir_with_parents(run_dir[side], 0700);
        nomux_dir[side] = g_build_filename(tmp, side == 0 ? "nomux-c" : "nomux-rust", NULL);
        gchar* open_dir = g_build_filename(nomux_dir[side], "lookinfiles", NULL);
        g_mkdir_with_parents(open_dir, 0700);
        g_chmod(open_dir, 0755);
        g_free(open_dir);
        apis[side].set_program(fake);
    }

    /* The libssh side: a link up and the relay serving */
    g_setenv("XDG_RUNTIME_DIR", run_dir[1], TRUE);
    gchar* kh = g_build_filename(tmp, "known_hosts", NULL);
    ssh_link_set_test_options("", kh, FALSE, FALSE);
    ssh_link_set_keepalive_ms(0);
    server = ssh_test_server_start("tester", "sess-pw");
    link_target.host = "127.0.0.1";
    link_target.user = "tester";
    link_target.port = server->port;
    gint w = 0;
    link_up = ssh_link_connect(&link_target, on_ask, NULL, on_ready, &w);
    while (w == 0) g_main_context_iteration(NULL, TRUE);
    if (w != 1) g_error("the link did not connect");
    ssh_relay_set_program("/opt/lookin/lookinfiles");
    if (!ssh_relay_serve(NULL)) g_error("the relay did not start");

    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    for (guint round = 0; round < rounds; round++) {
        Choice c;
        pick(r, &c);
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            gint64 t0 = g_get_monotonic_time();
            run_side(side, &c, round, res[side]);
            if (g_getenv("DIFF_TIME") != NULL)
                g_printerr("round %u side %d: %" G_GINT64_FORMAT " ms\n", round, side,
                           (g_get_monotonic_time() - t0) / 1000);
        }
        comparisons++;
        if (verbose) g_print("%u:%s\n", round, res[0]->str);
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, res[0]->str, res[1]->str);
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
    }
    ssh_relay_stop();
    ssh_link_close(link_up);
    ssh_link_unref(link_up);
    ssh_test_server_stop(server);
    const gchar* rm_argv[] = { "rm", "-rf", tmp, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_print("%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds,
            comparisons, differences);
    g_rand_free(r);
    g_free(kh);
    return differences == 0 ? 0 : 1;
}

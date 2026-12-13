/* Differential test of ssh_askpass (tools/rust_difftest.sh): the old C
 * (c_ssh_askpass_*) and the Rust (ssh_askpass_*).
 * - The instance: both serve; random raw messages (right, wrong, cut
 *   tokens, kinds, escaped prompts, bytes not UTF-8, lines missing) are sent
 *   to each; the answers read back, what their ask functions saw and the
 *   variables they gave ssh must be the same (the token and port aside):
 *   ssh_session_set_env() is Rust, the real one (never wrapped), so the
 *   variables are read back from a launcher of ssh_session_launcher().
 * - The helper's request against a fake instance of the test answering at
 *   random (OK, NO, garbage, nothing): the bytes sent, results, errors.
 * - The helper program (this program again: "helper-c" / "helper-rust"):
 *   exit status, stdout, stderr.
 *
 * usage: run <rounds> <seed> */
#include "core/ssh_askpass.h"
#include "core/ssh_session.h"

#include <gio/gio.h>
#include <string.h>

gboolean c_ssh_askpass_serve(const gchar* program, SshAskpassFunc ask, gpointer data, GError** error);
const gchar* c_ssh_askpass_address(void);
void c_ssh_askpass_stop(void);
void c_ssh_askpass_reply(SshAskpassRequest* request, const gchar* answer);
gboolean c_ssh_askpass_is_helper(int argc, char** argv);
int c_ssh_askpass_helper_main(int argc, char** argv);
gboolean c_ssh_askpass_request(const gchar* address, SshAskpassKind kind, const gchar* prompt, gchar** answer,
                               GError** error);

typedef struct {
    gboolean (*serve)(const gchar*, SshAskpassFunc, gpointer, GError**);
    const gchar* (*address)(void);
    void (*stop)(void);
    void (*reply)(SshAskpassRequest*, const gchar*);
    gboolean (*is_helper)(int, char**);
    gboolean (*request)(const gchar*, SshAskpassKind, const gchar*, gchar**, GError**);
    const gchar* helper_arg;
} Impl;

static const Impl SIDES[2] = {
    { c_ssh_askpass_serve, c_ssh_askpass_address, c_ssh_askpass_stop, c_ssh_askpass_reply, c_ssh_askpass_is_helper,
      c_ssh_askpass_request, "helper-c" },
    { ssh_askpass_serve, ssh_askpass_address, ssh_askpass_stop, ssh_askpass_reply, ssh_askpass_is_helper,
      ssh_askpass_request, "helper-rust" },
};

static guint64 comparisons, differences, counts[4];
static gchar* self;

/* ------------------------------------------------------------------------- */
/* The variables set for ssh (ssh_session_set_env()), read back            */
/* ------------------------------------------------------------------------- */

static gchar* env_now(void) {
    static const gchar* const NAMES[] = {SSH_ASKPASS_ENV, "SSH_ASKPASS", "SSH_ASKPASS_REQUIRE", "DISPLAY"};
    GSubprocessLauncher* l = ssh_session_launcher(G_SUBPROCESS_FLAGS_NONE);
    GString* s = g_string_new(NULL);
    for (gsize i = 0; i < G_N_ELEMENTS(NAMES); i++) {
        const gchar* value = g_subprocess_launcher_getenv(l, NAMES[i]);
        gchar* v = g_strdup(value != NULL ? value : "(null)");
        if (i == 0 && value != NULL) {
            const gchar* colon = strchr(value, ':');
            g_free(v);
            v = g_strdup_printf("PORT:%s(%zu hex)", colon != NULL && strspn(colon + 1, "0123456789abcdef") == 32 ? "TOKEN" : colon,
                                colon != NULL ? strlen(colon + 1) : 0);
        }
        g_string_append_printf(s, " %s=%s", NAMES[i], v);
        g_free(v);
    }
    g_object_unref(l);
    return g_string_free(s, FALSE);
}

/* ------------------------------------------------------------------------- */
/* Text                                                                      */
/* ------------------------------------------------------------------------- */

static void put_bytes(GString* s, const void* data, gsize n) {
    g_string_append_printf(s, " %zu:", n);
    const guint8* d = data;
    for (gsize i = 0; d != NULL && i < n; i++) {
        if (d[i] >= 0x20 && d[i] < 0x7f && d[i] != '\\') {
            g_string_append_c(s, (gchar)d[i]);
        } else {
            g_string_append_printf(s, "\\%02x", d[i]);
        }
    }
}

static void put_str(GString* s, const gchar* t) {
    if (t == NULL) {
        g_string_append(s, " NULL");
    } else {
        put_bytes(s, t, strlen(t));
    }
}

static void put_error(GString* s, GError* e) {
    if (e == NULL) {
        g_string_append(s, " noerror");
        return;
    }
    g_string_append_printf(s, " ERR %s %d [%s]", g_quark_to_string(e->domain), e->code, e->message);
    g_error_free(e);
}

static void compare(const gchar* what, guint round, GString* a, GString* b) {
    comparisons++;
    if (g_getenv("DIFF_VERBOSE") != NULL) g_print("%s =>%.400s\n", what, a->str);
    if (strcmp(a->str, b->str) == 0) return;
    differences++;
    g_print("DIFF round %u %s\n  C:    %.2000s\n  Rust: %.2000s\n", round, what, a->str, b->str);
}

static gchar* random_text(GRand* r, gboolean any_bytes) {
    static const gchar* PIECES[] = { "Password: ", "pass", "phrase", "é", "\\n", "\\", "\\303\\251", "\"", " ",
                                     "yes/no", "\t", "\\t", "\\0", "\\101", "ok", "\r", "\\q" };
    GString* s = g_string_new(NULL);
    gint n = g_rand_int_range(r, 0, 6);
    for (gint i = 0; i < n; i++) {
        if (any_bytes && g_rand_int_range(r, 0, 6) == 0) {
            g_string_append_c(s, (gchar)g_rand_int_range(r, 1, 256));
        } else {
            g_string_append(s, PIECES[g_rand_int_range(r, 0, G_N_ELEMENTS(PIECES))]);
        }
    }
    return g_string_free(s, FALSE);
}

/* ------------------------------------------------------------------------- */
/* The instance                                                              */
/* ------------------------------------------------------------------------- */

typedef struct {
    int side;
    GString* seen;          /* what the ask function got */
    gint how;               /* 0 answer now, 1 cancel now, 2 answer later */
    gchar* answer;
    SshAskpassRequest* later;
} AskState;

static void on_ask(SshAskpassRequest* req, SshAskpassKind kind, const gchar* prompt, gpointer data) {
    AskState* a = data;
    g_string_append_printf(a->seen, " ask(req%s kind%d", req == NULL ? "NULL" : "", kind);
    put_str(a->seen, prompt);
    g_string_append(a->seen, ")");
    if (req == NULL) return;
    if (a->how == 0) {
        SIDES[a->side].reply(req, a->answer);
    } else if (a->how == 1) {
        SIDES[a->side].reply(req, NULL);
    } else {
        a->later = req;
    }
}

typedef struct {
    guint16 port;
    GBytes* msg;
    gboolean close_early; /* close without reading the answer */
    GString* got;
    gboolean done;
} Client;

static gpointer client_thread(gpointer data) {
    Client* c = data;
    GSocketClient* sc = g_socket_client_new();
    g_socket_client_set_enable_proxy(sc, FALSE);
    g_socket_client_set_timeout(sc, 3);
    GSocketConnection* conn = g_socket_client_connect_to_host(sc, "127.0.0.1", c->port, NULL, NULL);
    g_object_unref(sc);
    if (conn != NULL) {
        gsize n = 0;
        const void* d = g_bytes_get_data(c->msg, &n);
        g_socket_set_timeout(g_socket_connection_get_socket(conn), 3);
        g_output_stream_write_all(g_io_stream_get_output_stream(G_IO_STREAM(conn)), d, n, NULL, NULL, NULL);
        /* the end of the message: an instance waiting for a line gets none */
        g_socket_shutdown(g_socket_connection_get_socket(conn), FALSE, TRUE, NULL);
        GInputStream* in = g_io_stream_get_input_stream(G_IO_STREAM(conn));
        gchar buf[4096];
        gssize r;
        GString* got = g_string_new(NULL);
        while (!c->close_early && (r = g_input_stream_read(in, buf, sizeof buf, NULL, NULL)) > 0) {
            g_string_append_len(got, buf, r); /* close_early: closed without reading the answer */
        }
        if (!c->close_early) put_bytes(c->got, got->str, got->len);
        g_string_free(got, TRUE);
        g_io_stream_close(G_IO_STREAM(conn), NULL, NULL);
        g_object_unref(conn);
    } else {
        g_string_append(c->got, " noconnect");
    }
    g_atomic_int_set(&c->done, TRUE);
    g_main_context_wakeup(NULL);
    return NULL;
}

static guint16 port_of(const gchar* address) {
    return address != NULL ? (guint16)atoi(address) : 0;
}

static gchar* token_of(const gchar* address) {
    const gchar* colon = address != NULL ? strchr(address, ':') : NULL;
    return g_strdup(colon != NULL ? colon + 1 : "");
}

/* A raw message from the shape chosen */
static GBytes* make_message(gint shape, const gchar* token, const gchar* kind, const gchar* prompt) {
    GString* m = g_string_new(NULL);
    switch (shape) {
    case 0: g_string_append_printf(m, "%s\n%s\n%s\n", token, kind, prompt); break;
    case 1: g_string_append_printf(m, "%sx\n%s\n%s\n", token, kind, prompt); break; /* longer */
    case 2: g_string_append_printf(m, "%.31s\n%s\n%s\n", token, kind, prompt); break; /* shorter */
    case 3: g_string_append_printf(m, "%s\n%s\n", token, kind); break;                /* no prompt */
    case 4: g_string_append_printf(m, "%s\n%s\n%s", token, kind, prompt); break;      /* no last newline */
    case 5: g_string_append_printf(m, "%s\r\n%s\n%s\n", token, kind, prompt); break;  /* CR */
    case 6: g_string_append(m, ""); break;
    case 7: {
        gchar* t = g_strdup(token);
        if (t[0] != '\0') t[5] = t[5] == 'a' ? 'b' : 'a'; /* one wrong digit */
        g_string_append_printf(m, "%s\n%s\n%s\n", t, kind, prompt);
        g_free(t);
        break;
    }
    default: g_string_append_printf(m, "%s\n%s\n%s\nextra\n", token, kind, prompt); break;
    }
    gsize len = m->len;
    return g_bytes_new_take(g_string_free(m, FALSE), len);
}

static void serve_round(GRand* r, guint round) {
    GString* res[2];
    AskState as[2];
    gint with_ask = g_rand_int_range(r, 0, 5) != 0;
    gboolean display = g_rand_boolean(r);
    if (display) {
        g_setenv("DISPLAY", ":7", TRUE);
    } else {
        g_unsetenv("DISPLAY");
    }
    gint shape = g_rand_int_range(r, 0, 9);
    static const gchar* KINDS[] = { "0", "1", "2", "3", "", "1x", " 1", "2\r" };
    const gchar* kind = KINDS[g_rand_int_range(r, 0, G_N_ELEMENTS(KINDS))];
    gchar* prompt = random_text(r, TRUE);
    gint how = g_rand_int_range(r, 0, 3);
    gchar* answer = g_rand_int_range(r, 0, 5) == 0 ? NULL : random_text(r, FALSE);
    gboolean close_early = g_rand_int_range(r, 0, 8) == 0;
    gboolean stop_first = g_rand_int_range(r, 0, 10) == 0; /* no longer serving when it comes */
    for (int side = 0; side < 2; side++) {
        res[side] = g_string_new(NULL);
        as[side] = (AskState){ .side = side, .seen = g_string_new(NULL), .how = how, .answer = answer };
        GError* e = NULL;
        gboolean ok = SIDES[side].serve("/path/of/prog", with_ask ? on_ask : NULL, &as[side], &e);
        g_string_append_printf(res[side], "serve%d", ok);
        put_error(res[side], e);
        gchar* env = env_now();
        g_string_append_printf(res[side], " env[%s]", env);
        g_free(env);
        const gchar* addr = SIDES[side].address();
        gchar* token = token_of(addr);
        g_string_append_printf(res[side], " address %s", addr != NULL && port_of(addr) > 0 ? "set" : "unset");
        GBytes* msg = make_message(shape, token, kind, prompt);
        Client c = { .port = port_of(addr), .msg = msg, .close_early = close_early, .got = g_string_new(NULL) };
        if (stop_first) {
            SIDES[side].stop();
            gchar* env = env_now();
            g_string_append_printf(res[side], " stopped env[%s] address %s", env,
                                   SIDES[side].address() == NULL ? "NULL" : "set");
            g_free(env);
        }
        GThread* th = g_thread_new("client", client_thread, &c);
        gint64 deadline = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
        while (!g_atomic_int_get(&c.done) && g_get_monotonic_time() < deadline) {
            g_main_context_iteration(NULL, FALSE);
            if (as[side].later != NULL) { /* answered from the main loop, later */
                SshAskpassRequest* req = as[side].later;
                as[side].later = NULL;
                SIDES[side].reply(req, answer);
            }
            g_usleep(200);
        }
        if (!g_atomic_int_get(&c.done)) g_string_append(res[side], " TIMEOUT");
        g_thread_join(th);
        for (int k = 0; k < 20; k++) g_main_context_iteration(NULL, FALSE);
        g_string_append_printf(res[side], " got%s seen%s", c.got->str, as[side].seen->str);
        g_string_free(c.got, TRUE);
        g_bytes_unref(msg);
        g_free(token);
        SIDES[side].stop();
        env = env_now();
        g_string_append_printf(res[side], " stop env[%s] address %s", env,
                               SIDES[side].address() == NULL ? "NULL" : "set");
        g_free(env);
        g_string_free(as[side].seen, TRUE);
    }
    gchar* what = g_strdup_printf("serve(shape %d, kind \"%s\", how %d)", shape, kind, how);
    compare(what, round, res[0], res[1]);
    counts[0]++;
    g_free(what);
    g_free(prompt);
    g_free(answer);
    g_string_free(res[0], TRUE);
    g_string_free(res[1], TRUE);
}

/* ------------------------------------------------------------------------- */
/* The helper's request against a fake instance                              */
/* ------------------------------------------------------------------------- */

typedef struct {
    GSocketListener* listener;
    gchar* reply;      /* NULL: close without a word */
    gsize reply_len;
    GString* received;
} Fake;

static gpointer fake_thread(gpointer data) {
    Fake* f = data;
    GSocketConnection* conn = g_socket_listener_accept(f->listener, NULL, NULL, NULL);
    if (conn == NULL) return NULL;
    GInputStream* in = g_io_stream_get_input_stream(G_IO_STREAM(conn));
    gint newlines = 0;
    gchar ch;
    g_socket_set_timeout(g_socket_connection_get_socket(conn), 3);
    while (newlines < 3 && g_input_stream_read(in, &ch, 1, NULL, NULL) == 1) {
        g_string_append_c(f->received, ch);
        if (ch == '\n') newlines++;
    }
    if (f->reply != NULL) {
        g_output_stream_write_all(g_io_stream_get_output_stream(G_IO_STREAM(conn)), f->reply, f->reply_len, NULL,
                                  NULL, NULL);
    }
    g_io_stream_close(G_IO_STREAM(conn), NULL, NULL);
    g_object_unref(conn);
    return NULL;
}

static guint16 fake_listen(GSocketListener** out) {
    GSocketListener* l = g_socket_listener_new();
    guint16 port = g_socket_listener_add_any_inet_port(l, NULL, NULL);
    *out = l;
    return port;
}

static void request_round(GRand* r, guint round) {
    static const gchar* REPLIES[] = { "OK %s\n", "OK %s", "NO\n", "OK\n", "ok %s\n", "OK  %s\n", "garbage\n", NULL,
                                      "OK %s\r\n", "" };
    gint which = g_rand_int_range(r, 0, G_N_ELEMENTS(REPLIES));
    gchar* ans = random_text(r, TRUE);
    gchar* reply = REPLIES[which] != NULL ? g_strdup_printf(REPLIES[which], ans) : NULL;
    gint addr_shape = g_rand_int_range(r, 0, 10);
    SshAskpassKind kind = (SshAskpassKind)g_rand_int_range(r, 0, 3);
    gchar* prompt = g_rand_int_range(r, 0, 8) == 0 ? NULL : random_text(r, TRUE);
    GString* res[2];
    for (int side = 0; side < 2; side++) {
        res[side] = g_string_new(NULL);
        Fake f = { .reply = reply, .reply_len = reply != NULL ? strlen(reply) : 0, .received = g_string_new(NULL) };
        guint16 port = fake_listen(&f.listener);
        gchar* addr;
        gboolean live = TRUE;
        switch (addr_shape) {
        case 0: addr = NULL, live = FALSE; break;
        case 1: addr = g_strdup_printf("%u", port), live = FALSE; break; /* no colon */
        case 2: addr = g_strdup("0:tok"), live = FALSE; break;
        case 3: addr = g_strdup("70000:tok"), live = FALSE; break;
        case 4: addr = g_strdup("x1:tok"), live = FALSE; break;
        case 5: addr = g_strdup_printf(" %u:tok:with:colons", port); break;
        case 6: addr = g_strdup_printf("+%u:", port); break;
        case 7: addr = g_strdup_printf("%u:tok", port); g_socket_listener_close(f.listener), live = FALSE; break;
        default: addr = g_strdup_printf("%u:0123abcd", port); break;
        }
        GThread* th = live ? g_thread_new("fake", fake_thread, &f) : NULL;
        gchar* answer = (gchar*)"untouched";
        GError* e = NULL;
        gboolean ok = SIDES[side].request(addr, kind, prompt, &answer, &e);
        if (th != NULL) g_thread_join(th);
        g_string_append_printf(res[side], "ok%d", ok);
        put_str(res[side], answer);
        if (e != NULL && e->domain == G_IO_ERROR && e->code != G_IO_ERROR_CANCELLED && e->code != G_IO_ERROR_CLOSED &&
            e->code != G_IO_ERROR_INVALID_ARGUMENT) {
            /* connection errors name the port */
            g_string_append_printf(res[side], " ERR io %d", e->code);
            g_clear_error(&e);
        }
        put_error(res[side], e);
        g_string_append(res[side], " sent");
        put_bytes(res[side], f.received->str, f.received->len);
        if (answer != NULL && strcmp(answer, "untouched") != 0) g_free(answer);
        g_free(addr);
        g_string_free(f.received, TRUE);
        g_socket_listener_close(f.listener);
        g_object_unref(f.listener);
    }
    gchar* what = g_strdup_printf("request(addr %d, reply %d)", addr_shape, which);
    compare(what, round, res[0], res[1]);
    counts[1]++;
    g_free(what);
    g_free(reply);
    g_free(ans);
    g_free(prompt);
    g_string_free(res[0], TRUE);
    g_string_free(res[1], TRUE);
}

/* ------------------------------------------------------------------------- */
/* The helper program                                                        */
/* ------------------------------------------------------------------------- */

static void helper_round(GRand* r, guint round) {
    static const gchar* MODES[] = { NULL, "confirm", "none", "other", "" };
    const gchar* mode = MODES[g_rand_int_range(r, 0, G_N_ELEMENTS(MODES))];
    static const gchar* REPLIES[] = { "OK secret\\twith tab\n", "NO\n", "OK \n", "OK a\\000b\n", NULL, "bad\n" };
    gint which = g_rand_int_range(r, 0, G_N_ELEMENTS(REPLIES));
    gint env_shape = g_rand_int_range(r, 0, 5);
    gint nargs = g_rand_int_range(r, 0, 3);
    gchar* prompt = random_text(r, FALSE);
    GString* res[2];
    for (int side = 0; side < 2; side++) {
        res[side] = g_string_new(NULL);
        Fake f = { .reply = (gchar*)REPLIES[which], .reply_len = REPLIES[which] ? strlen(REPLIES[which]) : 0,
                   .received = g_string_new(NULL) };
        guint16 port = fake_listen(&f.listener);
        gchar** env = g_get_environ();
        gchar* where = env_shape == 0 ? NULL : env_shape == 1 ? g_strdup("") : env_shape == 2 ? g_strdup("bad")
                                                                                             : g_strdup_printf("%u:tok", port);
        env = where != NULL ? g_environ_setenv(env, SSH_ASKPASS_ENV, where, TRUE) : g_environ_unsetenv(env, SSH_ASKPASS_ENV);
        env = mode != NULL ? g_environ_setenv(env, "SSH_ASKPASS_PROMPT", mode, TRUE)
                           : g_environ_unsetenv(env, "SSH_ASKPASS_PROMPT");
        /* is_helper here, with the same variables */
        if (where != NULL) {
            g_setenv(SSH_ASKPASS_ENV, where, TRUE);
        } else {
            g_unsetenv(SSH_ASKPASS_ENV);
        }
        gchar* fake_argv[] = { "prog", prompt, "x", NULL };
        g_string_append_printf(res[side], "is_helper%d,%d,%d", SIDES[side].is_helper(nargs + 1, fake_argv),
                               SIDES[side].is_helper(2, fake_argv), SIDES[side].is_helper(1, fake_argv));
        g_unsetenv(SSH_ASKPASS_ENV);
        gchar* argv[] = { self, (gchar*)SIDES[side].helper_arg, nargs > 0 ? prompt : NULL, nargs > 1 ? "x" : NULL, NULL };
        gboolean live = env_shape >= 3;
        GThread* th = live ? g_thread_new("fake", fake_thread, &f) : NULL;
        gchar *out = NULL, *err = NULL;
        gint status = -1;
        g_spawn_sync(NULL, argv, env, 0, NULL, NULL, &out, &err, &status, NULL);
        if (th != NULL) g_thread_join(th);
        g_string_append_printf(res[side], " st%d out", status);
        put_str(res[side], out);
        g_string_append(res[side], " err");
        if (err != NULL && strstr(err, "Could not connect") != NULL) {
            g_string_append(res[side], " noconnect");
        } else {
            put_str(res[side], err);
        }
        g_string_append(res[side], " sent");
        put_bytes(res[side], f.received->str, f.received->len);
        g_free(out);
        g_free(err);
        g_free(where);
        g_strfreev(env);
        g_string_free(f.received, TRUE);
        g_socket_listener_close(f.listener);
        g_object_unref(f.listener);
    }
    gchar* what = g_strdup_printf("helper(mode %s, reply %d, env %d, args %d)", mode ? mode : "NULL", which,
                                  env_shape, nargs);
    compare(what, round, res[0], res[1]);
    counts[2]++;
    g_free(what);
    g_free(prompt);
    g_string_free(res[0], TRUE);
    g_string_free(res[1], TRUE);
}

int main(int argc, char** argv) {
    if (argc >= 2 && strcmp(argv[1], "helper-c") == 0) return c_ssh_askpass_helper_main(argc - 1, argv + 1);
    if (argc >= 2 && strcmp(argv[1], "helper-rust") == 0) return ssh_askpass_helper_main(argc - 1, argv + 1);
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    GRand* r = g_rand_new_with_seed((guint32)atoi(argv[2]));
    self = g_canonicalize_filename(argv[0], NULL);
    for (guint round = 0; round < rounds; round++) {
        serve_round(r, round);
        request_round(r, round);
        if (round % 3 == 0) helper_round(r, round);
    }
    g_print("%" G_GUINT64_FORMAT " serves, %" G_GUINT64_FORMAT " requests, %" G_GUINT64_FORMAT " helpers\n", counts[0],
            counts[1], counts[2]);
    g_print("%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds, comparisons,
            differences);
    g_free(self);
    g_rand_free(r);
    return differences == 0 ? 0 : 1;
}

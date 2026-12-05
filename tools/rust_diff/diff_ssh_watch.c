/* Differential test of ssh_watch (tools/rust_difftest.sh src/core/ssh_watch.c),
 * the Unix side: the old C (c_ssh_watch_*) and the Rust (ssh_watch_*) each
 * get a socket pair and a main context of their own, and the same random
 * operations drawn before the round: watches made on the socket (G_IO_IN,
 * G_IO_OUT, both, none, other bits, a bad fd), with a callback that
 * continues or removes or with none, attached or not, conditions changed
 * (before and after attaching, NULL source), fd 0 (valid), bytes written by the peer,
 * read by us, the peer shut for writing or closed, our side shut, the
 * context run once without blocking, watches destroyed. After each step:
 * every watch's callback count, ssh_watch_state(), whether it is destroyed.
 *
 * usage: tools/rust_difftest.sh src/core/ssh_watch.c <old> tools/rust_diff/diff_ssh_watch.c <rounds> <seed> */
#include "core/ssh_watch.h"

#include <errno.h>
#include <signal.h>
#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

GSource* c_ssh_watch_new(gint64 fd, GIOCondition cond);
void c_ssh_watch_set_condition(GSource* source, GIOCondition cond);
GIOCondition c_ssh_watch_state(GSource* source);

typedef struct {
    GSource* (*make)(gint64, GIOCondition);
    void (*set)(GSource*, GIOCondition);
    GIOCondition (*state)(GSource*);
} Api;

static const Api apis[2] = {
    { c_ssh_watch_new, c_ssh_watch_set_condition, c_ssh_watch_state },
    { ssh_watch_new, ssh_watch_set_condition, ssh_watch_state },
};

enum { OP_NEW, OP_SET, OP_SET_NULL, OP_ATTACH, OP_WRITE, OP_READ, OP_PEER_SHUT, OP_PEER_CLOSE, OP_SHUT, OP_RUN, OP_DESTROY,
       OP_STATE_NULL, N_OPS };

typedef struct {
    int op;
    guint cond;  /* OP_NEW, OP_SET */
    int which;   /* the watch */
    int arg;     /* bytes; callback kind; fd kind */
} Op;

#define MAX_WATCHES 4

typedef struct {
    GSource* src[MAX_WATCHES];
    guint calls[MAX_WATCHES];
    int kind[MAX_WATCHES]; /* 0 continue, 1 remove, 2 no callback */
    int n;
    int fds[2]; /* ours, the peer's (-1 when closed) */
    GMainContext* ctx;
} Side;

typedef struct {
    Side* side;
    int i;
} Cb;

static gboolean on_ready(gpointer data) {
    Cb* cb = data;
    cb->side->calls[cb->i]++;
    return cb->side->kind[cb->i] == 1 ? G_SOURCE_REMOVE : G_SOURCE_CONTINUE;
}

static GRand* rnd;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static guint random_cond(void) {
    static const guint C[] = { G_IO_IN, G_IO_OUT, G_IO_IN | G_IO_OUT, 0, G_IO_PRI, G_IO_HUP, G_IO_IN | G_IO_ERR | G_IO_NVAL,
                               0xffffffffu };
    return C[pick(G_N_ELEMENTS(C))];
}

static void run_op(const Api* api, Side* s, const Op* o, GString* log) {
    switch (o->op) {
    case OP_NEW: {
        if (s->n >= MAX_WATCHES) break;
        gint64 fd = o->arg == 0 ? -1 : o->arg == 1 ? G_MININT64 : o->arg == 3 ? 0 /* stdin: valid */ : s->fds[0];
        GSource* src = fd >= 0 || o->arg < 2 ? api->make(fd, o->cond) : NULL;
        g_string_append_printf(log, " new=%s", src != NULL ? "ok" : "NULL");
        if (src == NULL) break;
        int i = s->n++;
        s->src[i] = src;
        s->kind[i] = o->which % 3;
        if (s->kind[i] != 2) {
            Cb* cb = g_new(Cb, 1);
            cb->side = s;
            cb->i = i;
            g_source_set_callback(src, on_ready, cb, g_free);
        }
        g_string_append_printf(log, " name=%s", g_source_get_name(src));
        break;
    }
    case OP_SET:
        if (s->n > 0) api->set(s->src[o->which % s->n], o->cond);
        break;
    case OP_SET_NULL: api->set(NULL, o->cond); break;
    case OP_STATE_NULL: g_string_append_printf(log, " nullstate=%u", api->state(NULL)); break;
    case OP_ATTACH:
        if (s->n > 0) {
            GSource* src = s->src[o->which % s->n];
            if (g_source_get_context(src) == NULL && !g_source_is_destroyed(src)) g_source_attach(src, s->ctx);
        }
        break;
    case OP_WRITE:
        if (s->fds[1] >= 0) {
            gchar buf[4096];
            memset(buf, 'x', sizeof buf);
            ssize_t w = write(s->fds[1], buf, (size_t)o->arg);
            g_string_append_printf(log, " w=%zd", w < 0 ? (ssize_t)-errno : w);
        }
        break;
    case OP_READ: {
        gchar buf[4096];
        ssize_t r = recv(s->fds[0], buf, (size_t)o->arg, MSG_DONTWAIT);
        g_string_append_printf(log, " r=%zd", r < 0 && errno == EAGAIN ? -2 : r);
        break;
    }
    case OP_PEER_SHUT:
        if (s->fds[1] >= 0) shutdown(s->fds[1], SHUT_WR);
        break;
    case OP_PEER_CLOSE:
        if (s->fds[1] >= 0) close(s->fds[1]);
        s->fds[1] = -1;
        break;
    case OP_SHUT: shutdown(s->fds[0], o->arg % 2 ? SHUT_WR : SHUT_RD); break;
    case OP_RUN:
        for (int k = 0; k <= o->arg % 3; k++) g_main_context_iteration(s->ctx, FALSE);
        break;
    case OP_DESTROY:
        if (s->n > 0) g_source_destroy(s->src[o->which % s->n]);
        break;
    }
    for (int i = 0; i < s->n; i++)
        g_string_append_printf(log, " [%d %u %u %d]", i, s->calls[i], api->state(s->src[i]),
                               g_source_is_destroyed(s->src[i]));
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    signal(SIGPIPE, SIG_IGN); /* writes to a closed pair: EPIPE, logged */
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    guint64 differences = 0, comparisons = 0;
    for (guint round = 0; round < rounds; round++) {
        gint n = 1 + pick(30);
        Op* ops = g_new0(Op, n);
        for (gint i = 0; i < n; i++) {
            ops[i].op = i == 0 ? OP_NEW : pick(10) < 3 ? OP_RUN : pick(N_OPS);
            ops[i].cond = random_cond();
            ops[i].which = pick(6);
            static const int BYTES[] = { 1, 5, 100, 4096 };
            ops[i].arg = ops[i].op == OP_NEW ? (pick(8) == 0 ? pick(2) : pick(10) == 0 ? 3 : 2) : BYTES[pick(4)];
            if (ops[i].op == OP_RUN) ops[i].arg = pick(3);
        }
        int sock_type = pick(4) ? SOCK_STREAM : SOCK_DGRAM;
        GString* res[2];
        Side sides[2];
        for (int side = 0; side < 2; side++) {
            Side* s = &sides[side];
            memset(s, 0, sizeof *s);
            if (socketpair(AF_UNIX, sock_type, 0, s->fds) != 0) return 3;
            s->ctx = g_main_context_new();
            res[side] = g_string_new(NULL);
            for (gint i = 0; i < n; i++) {
                g_string_append_printf(res[side], "\n%d op%d:", i, ops[i].op);
                run_op(&apis[side], s, &ops[i], res[side]);
            }
        }
        for (int side = 0; side < 2; side++) {
            Side* s = &sides[side];
            for (int i = 0; i < s->n; i++) {
                g_source_destroy(s->src[i]);
                g_source_unref(s->src[i]);
            }
            g_main_context_unref(s->ctx);
            close(s->fds[0]);
            if (s->fds[1] >= 0) close(s->fds[1]);
        }
        comparisons++;
        if (verbose) g_print("%u:%s\n", round, res[0]->str);
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, res[0]->str, res[1]->str);
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
        g_free(ops);
    }
    g_print("%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds, comparisons,
            differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

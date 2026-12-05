/* Differential test of ssh_channel (run by tools/rust_diff/diff_ssh_channel.sh):
 * the old C channel (c_ssh_channel_*, driven by a renamed copy of the old
 * ssh_link, c_ssh_link_*) and the Rust one (driven by the program's
 * ssh_link), each on a link to its own libssh test server
 * (tests/ssh_test_server.h). Each round runs one random scenario on both
 * sides with the same random choices; what each step gives (bytes read,
 * written, exit statuses, errors) must be the same.
 *
 * usage: run <rounds> <seed> */
#include "core/ssh_channel.h"
#include "core/ssh_link.h"

#include "../../tests/ssh_test_server.h"

#include <glib/gstdio.h>
#include <string.h>

void c_ssh_link_reply(SshLinkAsk* ask, const gchar* answer);
SshLink* c_ssh_link_connect(const SshTarget* target, SshLinkAskFunc ask, gpointer ask_data, SshLinkReadyFunc ready,
                            gpointer ready_data);
void c_ssh_link_unref(SshLink* link);
void c_ssh_link_close(SshLink* link);
void c_ssh_link_open_channel_async(SshLink* link, SshChannelKind kind, const gchar* arg, gint cols, gint rows,
                                   GCancellable* cancel, GAsyncReadyCallback done, gpointer data);
SshChannel* c_ssh_link_open_channel_finish(SshLink* link, GAsyncResult* result, GError** error);
void c_ssh_link_set_test_options(const gchar* config_file, const gchar* known_hosts, gboolean try_agent,
                                 gboolean try_default_keys);
void c_ssh_link_set_keepalive_ms(guint interval_ms);
GInputStream* c_ssh_channel_get_stderr(SshChannel* ch);
void c_ssh_channel_resize_pty(SshChannel* ch, gint cols, gint rows);
void c_ssh_channel_force_close(SshChannel* ch);
gboolean c_ssh_channel_exit_status(SshChannel* ch, gint* status);
void c_ssh_channel_wait_exit_async(SshChannel* ch, GCancellable* cancel, GAsyncReadyCallback done, gpointer data);
gint c_ssh_channel_wait_exit_finish(SshChannel* ch, GAsyncResult* result, GError** error);
gboolean c_ssh_channel_wait_exit_sync(SshChannel* ch, GCancellable* cancel, gint* status, GError** error);

typedef struct {
    void (*reply)(SshLinkAsk*, const gchar*);
    SshLink* (*connect)(const SshTarget*, SshLinkAskFunc, gpointer, SshLinkReadyFunc, gpointer);
    void (*unref)(SshLink*);
    void (*close)(SshLink*);
    void (*open_async)(SshLink*, SshChannelKind, const gchar*, gint, gint, GCancellable*, GAsyncReadyCallback,
                       gpointer);
    SshChannel* (*open_finish)(SshLink*, GAsyncResult*, GError**);
    void (*test_options)(const gchar*, const gchar*, gboolean, gboolean);
    void (*keepalive)(guint);
    GInputStream* (*get_stderr)(SshChannel*);
    void (*resize)(SshChannel*, gint, gint);
    void (*force_close)(SshChannel*);
    gboolean (*exit_status)(SshChannel*, gint*);
    void (*wait_async)(SshChannel*, GCancellable*, GAsyncReadyCallback, gpointer);
    gint (*wait_finish)(SshChannel*, GAsyncResult*, GError**);
    gboolean (*wait_sync)(SshChannel*, GCancellable*, gint*, GError**);
} Impl;

static const Impl SIDES[2] = {
    { c_ssh_link_reply, c_ssh_link_connect, c_ssh_link_unref, c_ssh_link_close, c_ssh_link_open_channel_async,
      c_ssh_link_open_channel_finish, c_ssh_link_set_test_options, c_ssh_link_set_keepalive_ms,
      c_ssh_channel_get_stderr, c_ssh_channel_resize_pty, c_ssh_channel_force_close, c_ssh_channel_exit_status,
      c_ssh_channel_wait_exit_async, c_ssh_channel_wait_exit_finish, c_ssh_channel_wait_exit_sync },
    { ssh_link_reply, ssh_link_connect, ssh_link_unref, ssh_link_close, ssh_link_open_channel_async,
      ssh_link_open_channel_finish, ssh_link_set_test_options, ssh_link_set_keepalive_ms, ssh_channel_get_stderr,
      ssh_channel_resize_pty, ssh_channel_force_close, ssh_channel_exit_status, ssh_channel_wait_exit_async,
      ssh_channel_wait_exit_finish, ssh_channel_wait_exit_sync },
};

/* The type names of the old channel (diff_ssh_channel.sh): "C" + name */
const gchar* diff_c_intern(const gchar* name);
const gchar* diff_c_intern(const gchar* name) {
    gchar* c = g_strconcat("C", name, NULL);
    const gchar* interned = g_intern_string(c);
    g_free(c);
    return interned;
}

static SshTestServer* servers[2];
static SshLink* links[2];
static guint64 comparisons, differences, scenarios[8];

/* ------------------------------------------------------------------------- */
/* Waiting, text                                                             */
/* ------------------------------------------------------------------------- */

static void on_done(GObject* src, GAsyncResult* res, gpointer data) {
    (void)src;
    *(GAsyncResult**)data = g_object_ref(res);
}

/* The result, NULL after 10 s */
static GAsyncResult* wait_res(GAsyncResult** slot) {
    gint64 deadline = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (*slot == NULL && g_get_monotonic_time() < deadline) g_main_context_iteration(NULL, FALSE), g_usleep(100);
    GAsyncResult* r = *slot;
    *slot = NULL;
    return r;
}

static void put_error(GString* s, GError* e) {
    if (e == NULL) {
        g_string_append(s, " noerror");
        return;
    }
    g_string_append_printf(s, " ERR %s %d [%s]", g_quark_to_string(e->domain), e->code, e->message);
    g_error_free(e);
}

static void put_data(GString* s, const GString* d) {
    if (d->len > 200) {
        gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, (const guchar*)d->str, d->len);
        g_string_append_printf(s, " %zu bytes md5 %s", d->len, sum);
        g_free(sum);
        return;
    }
    g_string_append_printf(s, " %zu:", d->len);
    for (gsize i = 0; i < d->len; i++) {
        guint8 c = (guint8)d->str[i];
        if (c >= 0x20 && c < 0x7f && c != '\\') {
            g_string_append_c(s, (gchar)c);
        } else {
            g_string_append_printf(s, "\\%02x", c);
        }
    }
}

/* ------------------------------------------------------------------------- */
/* Steps                                                                     */
/* ------------------------------------------------------------------------- */

static SshChannel* open_channel(int side, SshChannelKind kind, const gchar* arg, gint cols, gint rows,
                                GCancellable* cancel, GString* s) {
    GAsyncResult* slot = NULL;
    SIDES[side].open_async(links[side], kind, arg, cols, rows, cancel, on_done, &slot);
    GAsyncResult* r = wait_res(&slot);
    if (r == NULL) {
        g_string_append(s, " open TIMEOUT");
        return NULL;
    }
    GError* e = NULL;
    SshChannel* ch = SIDES[side].open_finish(links[side], r, &e);
    g_object_unref(r);
    g_string_append_printf(s, " open%s", ch != NULL ? "ed" : "-failed");
    if (ch == NULL) put_error(s, e);
    return ch;
}

static const gsize BUFS[] = { 1, 7, 100, 4096, 32768, 65536 };

typedef struct {
    GInputStream* in;
    GString* data;
    GError* error;
    gssize last;
    gsize until;  /* stop once that many bytes are in (0: at EOF) */
    gchar until_c; /* or once that byte came (0: no) */
    guint32 seed;
    gboolean done;
} Reader;

static gboolean reader_over(Reader* r) {
    if (r->last <= 0) return TRUE;
    if (r->until > 0 && r->data->len >= r->until) return TRUE;
    return r->until_c != 0 && memchr(r->data->str, r->until_c, r->data->len) != NULL;
}

static gpointer reader_thread(gpointer data) {
    Reader* r = data;
    GRand* g = g_rand_new_with_seed(r->seed);
    guint8* buf = g_malloc(65536);
    do {
        gsize n = BUFS[g_rand_int_range(g, 0, G_N_ELEMENTS(BUFS))];
        r->last = g_input_stream_read(r->in, buf, n, NULL, &r->error);
        if (r->last > 0) g_string_append_len(r->data, (gchar*)buf, r->last);
    } while (!reader_over(r));
    g_free(buf);
    g_rand_free(g);
    g_atomic_int_set(&r->done, TRUE);
    g_main_context_wakeup(NULL);
    return NULL;
}

/* Read until EOF, an error, or the stop asked: from a worker thread (sync)
 * or with async reads */
static void read_some(GInputStream* in, gboolean sync, guint32 seed, gsize until, gchar until_c, GString* s,
                      const gchar* label) {
    Reader r = { .in = in, .data = g_string_new(NULL), .last = 1, .until = until, .until_c = until_c, .seed = seed };
    if (sync) {
        GThread* th = g_thread_new("reader", reader_thread, &r);
        gint64 deadline = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
        while (!g_atomic_int_get(&r.done) && g_get_monotonic_time() < deadline) {
            g_main_context_iteration(NULL, FALSE);
            g_usleep(100);
        }
        if (!g_atomic_int_get(&r.done)) {
            g_string_append_printf(s, " %s TIMEOUT", label);
            return; /* the thread is left behind */
        }
        g_thread_join(th);
    } else {
        GRand* g = g_rand_new_with_seed(seed);
        guint8* buf = g_malloc(65536);
        do {
            gsize n = BUFS[g_rand_int_range(g, 0, G_N_ELEMENTS(BUFS))];
            GAsyncResult* slot = NULL;
            g_input_stream_read_async(in, buf, n, G_PRIORITY_DEFAULT, NULL, on_done, &slot);
            GAsyncResult* res = wait_res(&slot);
            if (res == NULL) {
                g_string_append_printf(s, " %s TIMEOUT", label);
                break;
            }
            r.last = g_input_stream_read_finish(in, res, &r.error);
            g_object_unref(res);
            if (r.last > 0) g_string_append_len(r.data, (gchar*)buf, r.last);
        } while (!reader_over(&r));
        g_free(buf);
        g_rand_free(g);
    }
    g_string_append_printf(s, " %s(%s)", label, r.last == 0 ? "eof" : r.last < 0 ? "error" : "stop");
    put_data(s, r.data);
    if (r.error != NULL) put_error(s, r.error);
    g_string_free(r.data, TRUE);
}

typedef struct {
    GOutputStream* out;
    const gchar* data;
    gsize len;
    gboolean close;
    gboolean ok;
    gsize written;
    GError* error;
    gboolean done;
} Writer;

static gpointer writer_thread(gpointer data) {
    Writer* w = data;
    w->ok = w->close ? g_output_stream_close(w->out, NULL, &w->error)
                     : g_output_stream_write_all(w->out, w->data, w->len, &w->written, NULL, &w->error);
    g_atomic_int_set(&w->done, TRUE);
    g_main_context_wakeup(NULL);
    return NULL;
}

/* Write it all, or close (close: TRUE), sync from a thread or async */
static void write_or_close(GOutputStream* out, const gchar* data, gsize len, gboolean close, gboolean sync, GString* s) {
    Writer w = { .out = out, .data = data, .len = len, .close = close };
    if (sync) {
        GThread* th = g_thread_new("writer", writer_thread, &w);
        gint64 deadline = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
        while (!g_atomic_int_get(&w.done) && g_get_monotonic_time() < deadline) {
            g_main_context_iteration(NULL, FALSE);
            g_usleep(100);
        }
        if (!g_atomic_int_get(&w.done)) {
            g_string_append(s, close ? " close TIMEOUT" : " write TIMEOUT");
            return;
        }
        g_thread_join(th);
    } else {
        GAsyncResult* slot = NULL;
        if (close) {
            g_output_stream_close_async(out, G_PRIORITY_DEFAULT, NULL, on_done, &slot);
        } else {
            g_output_stream_write_all_async(out, data, len, G_PRIORITY_DEFAULT, NULL, on_done, &slot);
        }
        GAsyncResult* res = wait_res(&slot);
        if (res == NULL) {
            g_string_append(s, close ? " close TIMEOUT" : " write TIMEOUT");
            return;
        }
        w.ok = close ? g_output_stream_close_finish(out, res, &w.error)
                     : g_output_stream_write_all_finish(out, res, &w.written, &w.error);
        g_object_unref(res);
    }
    if (close) {
        g_string_append_printf(s, " close%d", w.ok);
    } else {
        g_string_append_printf(s, " write%d %zu/%zu", w.ok, w.written, len);
    }
    put_error(s, w.error);
}

typedef struct {
    int side;
    SshChannel* ch;
    gboolean ok;
    gint status;
    GError* error;
    gboolean done;
} ExitWait;

static gpointer exit_thread(gpointer data) {
    ExitWait* x = data;
    x->ok = SIDES[x->side].wait_sync(x->ch, NULL, &x->status, &x->error);
    g_atomic_int_set(&x->done, TRUE);
    g_main_context_wakeup(NULL);
    return NULL;
}

static void wait_exit(int side, SshChannel* ch, gboolean sync, GString* s) {
    ExitWait x = { .side = side, .ch = ch, .status = -77 };
    if (sync) {
        GThread* th = g_thread_new("exit", exit_thread, &x);
        gint64 deadline = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
        while (!g_atomic_int_get(&x.done) && g_get_monotonic_time() < deadline) {
            g_main_context_iteration(NULL, FALSE);
            g_usleep(100);
        }
        if (!g_atomic_int_get(&x.done)) {
            g_string_append(s, " wait TIMEOUT");
            return;
        }
        g_thread_join(th);
        g_string_append_printf(s, " wait_sync%d %d", x.ok, x.status);
    } else {
        GAsyncResult* slot = NULL;
        SIDES[side].wait_async(ch, NULL, on_done, &slot);
        GAsyncResult* res = wait_res(&slot);
        if (res == NULL) {
            g_string_append(s, " wait TIMEOUT");
            return;
        }
        x.status = SIDES[side].wait_finish(ch, res, &x.error);
        g_object_unref(res);
        g_string_append_printf(s, " wait %d", x.status);
    }
    put_error(s, x.error);
    gint st = -88;
    gboolean has = SIDES[side].exit_status(ch, &st);
    g_string_append_printf(s, " exit_status%d %d", has, st);
}

static GInputStream* out_of(SshChannel* ch) {
    return g_io_stream_get_input_stream(G_IO_STREAM(ch));
}

static GOutputStream* in_of(SshChannel* ch) {
    return g_io_stream_get_output_stream(G_IO_STREAM(ch));
}

/* ------------------------------------------------------------------------- */
/* Scenarios                                                                 */
/* ------------------------------------------------------------------------- */

static void scenario(int side, gint which, GRand* r, GString* s) {
    const Impl* v = &SIDES[side];
    switch (which) {
    case 0: { /* commands with a fixed output */
        static const gchar* CMDS[] = { "hello", "exit42", "echo-cmd:", "pty-cmd:", "nosuch" };
        gint k = g_rand_int_range(r, 0, G_N_ELEMENTS(CMDS));
        gchar* cmd = k == 2 || k == 3 ? g_strdup_printf("%s%u words", CMDS[k], g_rand_int(r)) : g_strdup(CMDS[k]);
        gint cols = g_rand_boolean(r) ? 0 : g_rand_int_range(r, 1, 300);
        gint rows = g_rand_boolean(r) ? 0 : g_rand_int_range(r, 1, 100);
        SshChannel* ch = open_channel(side, SSH_CHANNEL_KIND_EXEC, cmd, cols, rows, NULL, s);
        g_free(cmd);
        if (ch == NULL) break;
        gboolean err_first = g_rand_boolean(r);
        guint32 seed = g_rand_int(r);
        gboolean sync_out = g_rand_boolean(r), sync_err = g_rand_boolean(r), sync_wait = g_rand_boolean(r);
        if (err_first) read_some(v->get_stderr(ch), sync_err, seed, 0, 0, s, "stderr");
        read_some(out_of(ch), sync_out, seed, 0, 0, s, "stdout");
        if (!err_first) read_some(v->get_stderr(ch), sync_err, seed, 0, 0, s, "stderr");
        wait_exit(side, ch, sync_wait, s);
        read_some(out_of(ch), FALSE, seed, 0, 0, s, "again");
        if (g_rand_boolean(r)) g_io_stream_close(G_IO_STREAM(ch), NULL, NULL);
        g_object_unref(ch);
        break;
    }
    case 1: { /* echo: what is written comes back */
        SshChannel* ch = open_channel(side, SSH_CHANNEL_KIND_EXEC, "echo", 0, 0, NULL, s);
        if (ch == NULL) break;
        static const gsize LENS[] = { 0, 1, 1000, 32768, 32769, 100000, 300000 };
        gsize len = LENS[g_rand_int_range(r, 0, G_N_ELEMENTS(LENS))];
        gchar* data = g_malloc(len + 1);
        for (gsize i = 0; i < len; i++) data[i] = (gchar)g_rand_int_range(r, 0, 256);
        gboolean sync_w = g_rand_boolean(r), sync_c = g_rand_boolean(r), sync_r = g_rand_boolean(r);
        guint32 seed = g_rand_int(r);
        write_or_close(in_of(ch), data, len, FALSE, sync_w, s);
        write_or_close(in_of(ch), NULL, 0, TRUE, sync_c, s);
        write_or_close(in_of(ch), "late", 4, FALSE, FALSE, s); /* after the close */
        read_some(out_of(ch), sync_r, seed, 0, 0, s, "stdout");
        wait_exit(side, ch, g_rand_boolean(r), s);
        g_free(data);
        g_object_unref(ch);
        break;
    }
    case 2: { /* flood: 2 MiB read in pieces */
        SshChannel* ch = open_channel(side, SSH_CHANNEL_KIND_EXEC, "flood", 0, 0, NULL, s);
        if (ch == NULL) break;
        read_some(out_of(ch), g_rand_boolean(r), g_rand_int(r), 0, 0, s, "stdout");
        wait_exit(side, ch, g_rand_boolean(r), s);
        g_object_unref(ch);
        break;
    }
    case 3: { /* hang: reads that wait, cancelled, then the channel closed */
        SshChannel* ch = open_channel(side, SSH_CHANNEL_KIND_EXEC, "hang", 0, 0, NULL, s);
        if (ch == NULL) break;
        guint8 a[16], b[16];
        GCancellable* ca = g_cancellable_new();
        GAsyncResult *slot_a = NULL, *slot_b = NULL;
        g_input_stream_read_async(out_of(ch), a, sizeof a, G_PRIORITY_DEFAULT, ca, on_done, &slot_a);
        /* the same stream twice is refused by GIO itself: a second one via
         * the channel needs another GInputStream of it, the stderr one is
         * separate; so the pending check is made with the other stream's
         * slot below */
        g_input_stream_read_async(v->get_stderr(ch), b, sizeof b, G_PRIORITY_DEFAULT, NULL, on_done, &slot_b);
        for (int k = 0; k < 50; k++) g_main_context_iteration(NULL, FALSE), g_usleep(200);
        g_string_append_printf(s, " pending a%d b%d", slot_a != NULL, slot_b != NULL);
        if (g_rand_boolean(r)) {
            write_or_close(in_of(ch), "abc", 3, FALSE, g_rand_boolean(r), s);
        }
        g_cancellable_cancel(ca);
        GAsyncResult* ra = wait_res(&slot_a);
        GError* e = NULL;
        if (ra != NULL) {
            gssize n = g_input_stream_read_finish(out_of(ch), ra, &e);
            g_string_append_printf(s, " a=%zd", n);
            put_error(s, e);
            e = NULL;
            g_object_unref(ra);
        }
        /* an already cancelled read */
        GCancellable* pre = g_cancellable_new();
        g_cancellable_cancel(pre);
        GAsyncResult* slot_c = NULL;
        g_input_stream_read_async(out_of(ch), a, sizeof a, G_PRIORITY_DEFAULT, pre, on_done, &slot_c);
        GAsyncResult* rc = wait_res(&slot_c);
        if (rc != NULL) {
            gssize n = g_input_stream_read_finish(out_of(ch), rc, &e);
            g_string_append_printf(s, " pre=%zd", n);
            put_error(s, e);
            e = NULL;
            g_object_unref(rc);
        }
        gint how = g_rand_int_range(r, 0, 3);
        if (how == 0) {
            v->force_close(ch);
        } else if (how == 1) {
            g_string_append_printf(s, " io_close%d", g_io_stream_close(G_IO_STREAM(ch), NULL, NULL));
        } else {
            v->force_close(ch);
            v->force_close(ch); /* twice */
        }
        GAsyncResult* rb = wait_res(&slot_b);
        if (rb != NULL) {
            gssize n = g_input_stream_read_finish(v->get_stderr(ch), rb, &e);
            g_string_append_printf(s, " b=%zd", n);
            put_error(s, e);
            e = NULL;
            g_object_unref(rb);
        }
        if (how != 1) { /* a closed GIOStream's streams refuse at GIO's level */
            read_some(out_of(ch), g_rand_boolean(r), 1, 0, 0, s, "after");
            write_or_close(in_of(ch), "x", 1, FALSE, g_rand_boolean(r), s);
        }
        wait_exit(side, ch, g_rand_boolean(r), s);
        v->resize(ch, 80, 24);
        g_object_unref(ca);
        g_object_unref(pre);
        g_object_unref(ch);
        break;
    }
    case 4: { /* a shell with a terminal, resized */
        static const gchar* TERMS[] = { "xterm-256color", "vt100", "", NULL };
        const gchar* term = TERMS[g_rand_int_range(r, 0, G_N_ELEMENTS(TERMS))];
        gint cols = g_rand_int_range(r, 0, 4) == 0 ? 0 : g_rand_int_range(r, 1, 300);
        gint rows = cols == 0 ? 0 : g_rand_int_range(r, 1, 100);
        SshChannel* ch = open_channel(side, SSH_CHANNEL_KIND_SHELL, term, cols, rows, NULL, s);
        if (ch == NULL) break;
        guint32 seed = g_rand_int(r);
        read_some(out_of(ch), g_rand_boolean(r), seed, 0, '\n', s, "banner");
        gint nc = g_rand_int_range(r, -1, 200), nr = g_rand_int_range(r, -1, 60);
        v->resize(ch, nc, nr);
        if (cols > 0 && nc > 0 && nr > 0) read_some(out_of(ch), FALSE, seed, 0, '\n', s, "resized");
        write_or_close(in_of(ch), "typed\n", 6, FALSE, g_rand_boolean(r), s);
        read_some(out_of(ch), g_rand_boolean(r), seed, 6, 0, s, "echoed");
        write_or_close(in_of(ch), "\x04", 1, FALSE, g_rand_boolean(r), s);
        read_some(out_of(ch), g_rand_boolean(r), seed, 0, 0, s, "rest");
        wait_exit(side, ch, g_rand_boolean(r), s);
        g_object_unref(ch);
        break;
    }
    case 5: { /* opens that fail */
        gint k = g_rand_int_range(r, 0, 3);
        g_string_append_printf(s, " k%d", k);
        if (g_getenv("DIFF_VERBOSE") != NULL) g_printerr("  k=%d\n", k);
        GCancellable* c = NULL;
        if (k == 0) {
            c = g_cancellable_new();
            g_cancellable_cancel(c);
        }
        SshChannel* ch = k == 0   ? open_channel(side, SSH_CHANNEL_KIND_EXEC, "hello", 0, 0, c, s)
                         : k == 1 ? open_channel(side, SSH_CHANNEL_KIND_SUBSYSTEM, g_rand_boolean(r) ? "sftp" : NULL, 0, 0, NULL, s)
                                  : open_channel(side, SSH_CHANNEL_KIND_EXEC, NULL, 0, 0, NULL, s);
        if (ch != NULL) g_object_unref(ch);
        if (c != NULL) g_object_unref(c);
        break;
    }
    case 6: { /* a channel dropped while running, then the link still works */
        SshChannel* ch = open_channel(side, g_rand_boolean(r) ? SSH_CHANNEL_KIND_EXEC : SSH_CHANNEL_KIND_SHELL,
                                      g_rand_boolean(r) ? "hang" : "flood", 0, 0, NULL, s);
        if (ch != NULL) {
            if (g_rand_boolean(r)) { /* keep a stream: the channel stays open with it */
                GInputStream* err = g_object_ref(v->get_stderr(ch));
                g_object_unref(ch);
                for (int k = 0; k < 20; k++) g_main_context_iteration(NULL, FALSE), g_usleep(200);
                g_object_unref(err);
            } else {
                g_object_unref(ch);
            }
        }
        for (int k = 0; k < 20; k++) g_main_context_iteration(NULL, FALSE), g_usleep(200);
        SshChannel* again = open_channel(side, SSH_CHANNEL_KIND_EXEC, "exit42", 0, 0, NULL, s);
        if (again != NULL) {
            read_some(out_of(again), FALSE, 3, 0, 0, s, "stdout");
            wait_exit(side, again, FALSE, s);
            g_object_unref(again);
        }
        break;
    }
    default: { /* sync calls on the main thread are refused */
        SshChannel* ch = open_channel(side, SSH_CHANNEL_KIND_EXEC, "hello", 0, 0, NULL, s);
        if (ch == NULL) break;
        g_main_context_acquire(NULL);
        guint8 buf[8];
        gint st = -5;
        g_string_append_printf(s, " main_read %zd", g_input_stream_read(out_of(ch), buf, sizeof buf, NULL, NULL));
        g_string_append_printf(s, " main_write %zd", g_output_stream_write(in_of(ch), "x", 1, NULL, NULL));
        g_string_append_printf(s, " main_wait %d %d", v->wait_sync(ch, NULL, &st, NULL), st);
        g_main_context_release(NULL);
        read_some(out_of(ch), FALSE, 5, 0, 0, s, "stdout");
        wait_exit(side, ch, FALSE, s);
        g_object_unref(ch);
        break;
    }
    }
}

/* ------------------------------------------------------------------------- */
/* Setup                                                                     */
/* ------------------------------------------------------------------------- */

static void on_ask(SshLinkAsk* ask, SshLinkAskKind kind, const gchar* prompt, gpointer data) {
    (void)prompt;
    if (kind == SSH_LINK_ASK_NOTICE) return;
    SIDES[GPOINTER_TO_INT(data)].reply(ask, kind == SSH_LINK_ASK_CONFIRM ? "yes" : "chan-pw");
}

typedef struct {
    gboolean done, ok;
} Ready;

static void on_ready(SshLink* link, gboolean ok, const gchar* err, gpointer data) {
    (void)link;
    (void)err;
    Ready* w = data;
    w->ok = ok;
    w->done = TRUE;
}

static void connect_side(int side, const gchar* tmp) {
    gchar* kh = g_strdup_printf("%s/known_hosts_%d", tmp, side);
    SIDES[side].test_options("", kh, FALSE, FALSE);
    SIDES[side].keepalive(0);
    servers[side] = ssh_test_server_start("tester", "chan-pw");
    SshTarget t = { .host = "127.0.0.1", .user = "tester", .port = servers[side]->port };
    Ready w = { 0 };
    links[side] = SIDES[side].connect(&t, on_ask, GINT_TO_POINTER(side), on_ready, &w);
    while (!w.done) g_main_context_iteration(NULL, TRUE);
    g_assert_true(w.ok);
    g_free(kh);
}

static void quiet_criticals(const gchar* domain, GLogLevelFlags level, const gchar* message, gpointer data) {
    (void)domain, (void)level, (void)message, (void)data; /* the main-thread refusals: both say it */
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    GRand* r = g_rand_new_with_seed((guint32)atoi(argv[2]));
    g_log_set_handler(NULL, G_LOG_LEVEL_CRITICAL, quiet_criticals, NULL);
    gchar* tmp = g_dir_make_tmp("diff-ssh-chan-XXXXXX", NULL);
    connect_side(0, tmp);
    connect_side(1, tmp);
    for (guint round = 0; round < rounds; round++) {
        gint which = g_rand_int_range(r, 0, 8);
        if (g_getenv("DIFF_SCENARIO") != NULL) which = atoi(g_getenv("DIFF_SCENARIO")); /* debugging */
        guint32 seed = g_rand_int(r);
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            GRand* g = g_rand_new_with_seed(seed);
            res[side] = g_string_new(NULL);
            if (g_getenv("DIFF_VERBOSE") != NULL) g_printerr("round %u side %d scenario %d\n", round, side, which);
            const gchar* only = g_getenv("DIFF_ONLY"); /* debugging: one side */
            if (only == NULL || atoi(only) == side) scenario(side, which, g, res[side]);
            for (int k = 0; k < 30; k++) g_main_context_iteration(NULL, FALSE);
            g_rand_free(g);
        }
        scenarios[which]++;
        comparisons++;
        if (g_getenv("DIFF_VERBOSE") != NULL) g_print("%u scenario %d =>%.400s\n", round, which, res[0]->str);
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            g_print("DIFF round %u scenario %d\n  C:    %.3000s\n  Rust: %.3000s\n", round, which, res[0]->str,
                    res[1]->str);
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
    }
    for (int side = 0; side < 2; side++) {
        SIDES[side].close(links[side]);
        SIDES[side].unref(links[side]);
        ssh_test_server_stop(servers[side]);
    }
    const gchar* rm_argv[] = { "rm", "-rf", tmp, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(tmp);
    g_print("scenarios:");
    for (int i = 0; i < 8; i++) g_print(" %" G_GUINT64_FORMAT, scenarios[i]);
    g_print("\n%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds,
            comparisons, differences);
    g_rand_free(r);
    return differences == 0 ? 0 : 1;
}

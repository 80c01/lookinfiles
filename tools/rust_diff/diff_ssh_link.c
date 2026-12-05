/* Differential test of ssh_link (tools/rust_difftest.sh src/core/ssh_link.c):
 * the old C link (c_ssh_link_*) and the Rust one (ssh_link_*), each against
 * its own libssh test server (tests/ssh_test_server.h). Each round runs one
 * random connection on both sides with the same random choices: the host
 * key unknown, known or changed; what the server accepts (password, a
 * public key, keyboard-interactive); the target (user or none, identity
 * file, ~/ paths); the options (agent, default keys of a fake HOME, its
 * ~/.ssh/config); the answers to the prompts (right, wrong, cancelled, no
 * prompt function); a close while connecting; then, once up, the registry,
 * channels (async, plain and sync opens, a command's output), a dropped
 * connection and the close. What each side reports (prompts, notices, the
 * ready call, states, errors, outputs) must be the same, up to the server's
 * port, temporary folder and host key fingerprint.
 *
 * usage: run <rounds> <seed> */
#include "core/ssh_link.h"

#include "../../tests/ssh_test_server.h"

#include <glib/gstdio.h>
#include <string.h>

void c_ssh_link_reply(SshLinkAsk* ask, const gchar* answer);
gboolean c_ssh_link_enabled(void);
void c_ssh_link_set_enabled(gint choice);
SshLink* c_ssh_link_connect(const SshTarget* target, SshLinkAskFunc ask, gpointer ask_data, SshLinkReadyFunc ready,
                            gpointer ready_data);
SshLink* c_ssh_link_ref(SshLink* link);
void c_ssh_link_unref(SshLink* link);
void c_ssh_link_close(SshLink* link);
gboolean c_ssh_link_is_up(const SshLink* link);
SshLink* c_ssh_link_lookup(const SshTarget* target);
SshChannel* c_ssh_link_open_channel(SshLink* link, SshChannelKind kind, const gchar* arg, gint cols, gint rows,
                                    GError** error);
void c_ssh_link_open_channel_async(SshLink* link, SshChannelKind kind, const gchar* arg, gint cols, gint rows,
                                   GCancellable* cancel, GAsyncReadyCallback done, gpointer data);
SshChannel* c_ssh_link_open_channel_finish(SshLink* link, GAsyncResult* result, GError** error);
SshChannel* c_ssh_link_open_channel_sync(SshLink* link, SshChannelKind kind, const gchar* arg, gint cols, gint rows,
                                         GCancellable* cancel, GError** error);
void c_ssh_link_set_test_options(const gchar* config_file, const gchar* known_hosts, gboolean try_agent,
                                 gboolean try_default_keys);
void c_ssh_link_set_keepalive_ms(guint interval_ms);

typedef struct {
    void (*reply)(SshLinkAsk*, const gchar*);
    gboolean (*enabled)(void);
    void (*set_enabled)(gint);
    SshLink* (*connect)(const SshTarget*, SshLinkAskFunc, gpointer, SshLinkReadyFunc, gpointer);
    SshLink* (*ref)(SshLink*);
    void (*unref)(SshLink*);
    void (*close)(SshLink*);
    gboolean (*is_up)(const SshLink*);
    SshLink* (*lookup)(const SshTarget*);
    SshChannel* (*open)(SshLink*, SshChannelKind, const gchar*, gint, gint, GError**);
    void (*open_async)(SshLink*, SshChannelKind, const gchar*, gint, gint, GCancellable*, GAsyncReadyCallback,
                       gpointer);
    SshChannel* (*open_finish)(SshLink*, GAsyncResult*, GError**);
    SshChannel* (*open_sync)(SshLink*, SshChannelKind, const gchar*, gint, gint, GCancellable*, GError**);
    void (*test_options)(const gchar*, const gchar*, gboolean, gboolean);
    void (*keepalive)(guint);
} Impl;

static const Impl SIDES[2] = {
    { c_ssh_link_reply, c_ssh_link_enabled, c_ssh_link_set_enabled, c_ssh_link_connect, c_ssh_link_ref,
      c_ssh_link_unref, c_ssh_link_close, c_ssh_link_is_up, c_ssh_link_lookup, c_ssh_link_open_channel,
      c_ssh_link_open_channel_async, c_ssh_link_open_channel_finish, c_ssh_link_open_channel_sync,
      c_ssh_link_set_test_options, c_ssh_link_set_keepalive_ms },
    { ssh_link_reply, ssh_link_enabled, ssh_link_set_enabled, ssh_link_connect, ssh_link_ref, ssh_link_unref,
      ssh_link_close, ssh_link_is_up, ssh_link_lookup, ssh_link_open_channel, ssh_link_open_channel_async,
      ssh_link_open_channel_finish, ssh_link_open_channel_sync, ssh_link_set_test_options,
      ssh_link_set_keepalive_ms },
};

static SshTestServer* servers[2];
static gchar* tmp;           /* shared: keys, fake HOME */
static gchar* side_dir[2];   /* known_hosts of each side */
static ssh_key keys[3];      /* A: plain with .pub, B: passphrase without .pub, C: plain without .pub */
static gchar* key_path[3];
static guint64 comparisons, differences;

/* ------------------------------------------------------------------------- */
/* One side's run                                                            */
/* ------------------------------------------------------------------------- */

typedef struct {
    int side;
    GString* log;
    /* the answers, in order, for secrets; confirm answers */
    const gchar* const* secrets;
    guint n_secrets, next_secret;
    gboolean confirm_yes;
    gboolean close_on_ask; /* close the link from the first prompt */
    SshLink* link;
    gboolean ready_done, ready_ok;
    gboolean waited; /* ready came, or the link was closed from a prompt */
    guint asks;
} Run;

/* text with the side's port, folder and fingerprints made the same */
static gchar* normalize(int side, const gchar* text) {
    GString* s = g_string_new(text != NULL ? text : "(null)");
    gchar* port = g_strdup_printf("%d", servers[side]->port);
    gchar* port1 = g_strdup_printf("%d", servers[side]->port + 1);
    for (gchar* p; (p = strstr(s->str, port1)) != NULL;) {
        gsize at = (gsize)(p - s->str);
        g_string_erase(s, (gssize)at, (gssize)strlen(port1));
        g_string_insert(s, (gssize)at, "PORT1");
    }
    g_free(port1);
    for (gchar* p; (p = strstr(s->str, side_dir[side])) != NULL;) {
        gsize at = (gsize)(p - s->str);
        g_string_erase(s, (gssize)at, (gssize)strlen(side_dir[side]));
        g_string_insert(s, (gssize)at, "SIDEDIR");
    }
    for (gchar* p; (p = strstr(s->str, port)) != NULL;) {
        gsize at = (gsize)(p - s->str);
        g_string_erase(s, (gssize)at, (gssize)strlen(port));
        g_string_insert(s, (gssize)at, "PORT");
    }
    gchar* fp = strstr(s->str, "SHA256:");
    if (fp != NULL) {
        gsize at = (gsize)(fp - s->str) + 7, end = at;
        while (end < s->len && s->str[end] != '.' && s->str[end] != '\n') end++;
        g_string_erase(s, (gssize)at, (gssize)(end - at));
        g_string_insert(s, (gssize)at, "FP");
    }
    g_free(port);
    return g_string_free(s, FALSE);
}

static void on_ask(SshLinkAsk* ask, SshLinkAskKind kind, const gchar* prompt, gpointer data) {
    Run* r = data;
    gchar* p = normalize(r->side, prompt);
    g_string_append_printf(r->log, "\n  ask%d [%s]", kind, p);
    g_free(p);
    if (kind == SSH_LINK_ASK_NOTICE) return;
    r->asks++;
    if (r->close_on_ask) {
        g_string_append(r->log, " -> close");
        SIDES[r->side].close(r->link);
        SIDES[r->side].reply(ask, NULL);
        r->waited = TRUE;
        return;
    }
    const gchar* answer = NULL;
    if (kind == SSH_LINK_ASK_CONFIRM) {
        answer = r->confirm_yes ? "yes" : NULL;
    } else if (r->next_secret < r->n_secrets) {
        answer = r->secrets[r->next_secret++];
    }
    g_string_append_printf(r->log, " -> %s", answer != NULL ? answer : "NULL");
    SIDES[r->side].reply(ask, answer);
}

static void on_ready(SshLink* link, gboolean ok, const gchar* err, gpointer data) {
    Run* r = data;
    gchar* e = normalize(r->side, err);
    g_string_append_printf(r->log, "\n  ready ok=%d same=%d err=[%s]", ok, link == r->link, e);
    g_free(e);
    r->ready_done = TRUE;
    r->ready_ok = ok;
    r->waited = TRUE;
}

static void iterate_until(gboolean* flag, guint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while ((flag == NULL || !*flag) && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(200);
    }
}

static void on_done(GObject* src, GAsyncResult* res, gpointer data) {
    (void)src;
    *(GAsyncResult**)data = g_object_ref(res);
}

static GAsyncResult* wait_res(GAsyncResult** slot) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (*slot == NULL && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(100);
    }
    GAsyncResult* r = *slot;
    *slot = NULL;
    return r;
}

static void put_error(int side, GString* s, GError* e) {
    if (e == NULL) {
        g_string_append(s, " noerror");
        return;
    }
    gchar* m = normalize(side, e->message);
    g_string_append_printf(s, " ERR %s %d [%s]", g_quark_to_string(e->domain), e->code, m);
    g_free(m);
    g_error_free(e);
}

/* The output of a channel, read with async reads, then its exit status */
static void read_channel(SshChannel* ch, GString* s) {
    GInputStream* in = g_io_stream_get_input_stream(G_IO_STREAM(ch));
    GString* out = g_string_new(NULL);
    gchar buf[256];
    for (;;) {
        GAsyncResult* slot = NULL;
        g_input_stream_read_async(in, buf, sizeof buf, G_PRIORITY_DEFAULT, NULL, on_done, &slot);
        GAsyncResult* res = wait_res(&slot);
        if (res == NULL) {
            g_string_append(s, " read TIMEOUT");
            break;
        }
        GError* e = NULL;
        gssize n = g_input_stream_read_finish(in, res, &e);
        g_object_unref(res);
        if (n <= 0) {
            if (n < 0) put_error(0, s, e);
            break;
        }
        g_string_append_len(out, buf, n);
    }
    g_string_append_printf(s, " out[%s]", out->str);
    g_string_free(out, TRUE);
}

typedef struct {
    int side;
    SshLink* link;
    SshChannel* ch;
    GError* err;
    gboolean done;
} SyncCall;

static gpointer sync_open_thread(gpointer data) {
    SyncCall* c = data;
    c->ch = SIDES[c->side].open_sync(c->link, SSH_CHANNEL_KIND_EXEC, "hello", 0, 0, NULL, &c->err);
    g_atomic_int_set(&c->done, TRUE);
    g_main_context_wakeup(NULL);
    return NULL;
}

static void open_and_read(int side, SshLink* link, gint how, GString* s) {
    const Impl* v = &SIDES[side];
    SshChannel* ch = NULL;
    GError* e = NULL;
    if (how == 0) {
        GAsyncResult* slot = NULL;
        v->open_async(link, SSH_CHANNEL_KIND_EXEC, "hello", 0, 0, NULL, on_done, &slot);
        GAsyncResult* res = wait_res(&slot);
        if (res == NULL) {
            g_string_append(s, " open TIMEOUT");
            return;
        }
        ch = v->open_finish(link, res, &e);
        g_object_unref(res);
    } else if (how == 1) {
        ch = v->open(link, SSH_CHANNEL_KIND_EXEC, "hello", 0, 0, &e);
    } else {
        SyncCall c = { .side = side, .link = link };
        GThread* th = g_thread_new("open", sync_open_thread, &c);
        iterate_until(&c.done, 10000);
        if (!g_atomic_int_get(&c.done)) {
            g_string_append(s, " open_sync TIMEOUT");
            return;
        }
        g_thread_join(th);
        ch = c.ch;
        e = c.err;
    }
    g_string_append_printf(s, " open%d=%s", how, ch != NULL ? "ch" : "NULL");
    if (ch == NULL) {
        put_error(side, s, e);
        return;
    }
    read_channel(ch, s);
    g_object_unref(ch);
}

/* The choices of a round (the same for both sides) */
typedef struct {
    gboolean fresh_known_hosts, rotate;
    gint server_auth; /* 0 password, 1 a public key (and password), 2 keyboard-interactive */
    gint allowed_key; /* 0..2 or -1 */
    gint user;        /* 0 "tester", 1 NULL (the config's), 2 "nobody" */
    gint identity;    /* -1 none, 0..2 a key, 3 a missing file, 4 "~/" path of key C */
    gboolean try_agent, try_default_keys, config_null, no_ask_func, close_on_ask, close_early;
    gboolean bad_port; /* nothing listens there: libssh's error */
    const gchar* secrets[4];
    guint n_secrets;
    gboolean confirm_yes;
    gint after; /* once up: 0 channels, 1 drop the connection, 2 nothing */
    gint open_how[2];
} Choice;

static void run_side(int side, const Choice* c, GString* log) {
    const Impl* v = &SIDES[side];
    SshTestServer* srv = servers[side];
    gchar* kh = g_build_filename(side_dir[side], "known_hosts", NULL);
    if (c->fresh_known_hosts) g_unlink(kh);
    if (c->rotate) ssh_test_server_rotate_host_key(srv);
    ssh_test_server_set_pubkey(srv, c->allowed_key >= 0 ? keys[c->allowed_key] : NULL);
    if (c->server_auth == 2) {
        ssh_test_server_set_kbdint(srv, "k1", "k2");
    } else {
        ssh_test_server_set_kbdint(srv, NULL, NULL);
    }
    guint auth_before = srv->auth_success_count;
    v->test_options(c->config_null ? NULL : "", kh, c->try_agent, c->try_default_keys);
    v->keepalive(0);

    gchar* home_key = g_strdup("~/keys/c");
    const gchar* id = c->identity < 0    ? NULL
                      : c->identity < 3  ? key_path[c->identity]
                      : c->identity == 3 ? "/nonexistent/key"
                                         : home_key;
    static const gchar* USERS[] = { "tester", NULL, "nobody" };
    SshTarget t = { .host = "127.0.0.1", .user = USERS[c->user], .port = c->bad_port ? srv->port + 1 : srv->port,
                    .identity_file = id };
    Run r = { .side = side, .log = log, .secrets = c->secrets, .n_secrets = c->n_secrets,
              .confirm_yes = c->confirm_yes, .close_on_ask = c->close_on_ask };
    r.link = v->connect(&t, c->no_ask_func ? NULL : on_ask, &r, on_ready, &r);
    g_string_append_printf(log, "connect=%s", r.link != NULL ? "link" : "NULL");
    if (c->close_early) {
        v->close(r.link);
        g_string_append(log, " closed-early");
        iterate_until(NULL, 30);
    } else {
        iterate_until(&r.waited, 10000);
        iterate_until(NULL, 5); /* late prompts or notices */
    }
    g_string_append_printf(log, "\n  done=%d up=%d", r.ready_done, v->is_up(r.link));
    SshLink* found = v->lookup(&t);
    g_string_append_printf(log, " lookup=%s", found == NULL ? "NULL" : found == r.link ? "same" : "other");
    if (found != NULL) v->unref(found);
    SshTarget other = t;
    other.port = c->bad_port ? srv->port : srv->port + 1;
    found = v->lookup(&other);
    g_string_append_printf(log, " lookup_other=%s", found == NULL ? "NULL" : "found");
    if (found != NULL) v->unref(found);

    if (v->is_up(r.link)) {
        if (c->after == 0) {
            open_and_read(side, r.link, c->open_how[0], log);
            open_and_read(side, r.link, c->open_how[1], log);
        } else if (c->after == 1) {
            ssh_test_server_drop_connection(srv);
            gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
            while (v->is_up(r.link) && g_get_monotonic_time() < end) {
                g_main_context_iteration(NULL, FALSE);
                g_usleep(500);
            }
            g_string_append_printf(log, "\n  dropped up=%d", v->is_up(r.link));
            found = v->lookup(&t);
            g_string_append_printf(log, " lookup=%s", found == NULL ? "NULL" : "found");
            if (found != NULL) v->unref(found);
            open_and_read(side, r.link, c->open_how[0], log);
        }
    }
    v->close(r.link);
    g_string_append_printf(log, "\n  closed up=%d", v->is_up(r.link));
    open_and_read(side, r.link, c->open_how[1], log);
    iterate_until(NULL, 5);
    v->unref(r.link);
    g_string_append_printf(log, "\n  server auth +%u", srv->auth_success_count - auth_before);
    g_free(home_key);
    g_free(kh);
}

static void pick(GRand* g, Choice* c) {
    memset(c, 0, sizeof *c);
    c->fresh_known_hosts = g_rand_int_range(g, 0, 4) == 0;
    c->rotate = g_rand_int_range(g, 0, 10) == 0;
    c->server_auth = g_rand_int_range(g, 0, 3);
    c->allowed_key = c->server_auth == 1 ? g_rand_int_range(g, 0, 3) : -1;
    c->user = g_rand_int_range(g, 0, 6) == 0 ? g_rand_int_range(g, 1, 3) : 0;
    c->identity = g_rand_int_range(g, -1, 5);
    c->try_agent = g_rand_boolean(g);
    c->try_default_keys = g_rand_boolean(g);
    c->config_null = g_rand_boolean(g);
    c->no_ask_func = g_rand_int_range(g, 0, 8) == 0;
    c->close_on_ask = g_rand_int_range(g, 0, 12) == 0;
    c->close_early = g_rand_int_range(g, 0, 15) == 0;
    c->bad_port = g_rand_int_range(g, 0, 15) == 0;
    c->confirm_yes = g_rand_int_range(g, 0, 6) != 0;
    static const gchar* POOL[] = { "chan-pw", "wrong", NULL, "kp", "k1", "k2", "" };
    c->n_secrets = (guint)g_rand_int_range(g, 0, 5);
    for (guint i = 0; i < c->n_secrets; i++) {
        /* mostly the right answer for what the server asks */
        gint k = g_rand_int_range(g, 0, 10);
        c->secrets[i] = k < 4 ? (c->server_auth == 2 ? (i % 2 == 0 ? "k1" : "k2") : "chan-pw")
                        : k < 6 ? "kp"
                                : POOL[g_rand_int_range(g, 0, G_N_ELEMENTS(POOL))];
    }
    c->after = g_rand_int_range(g, 0, 3);
    c->open_how[0] = g_rand_int_range(g, 0, 3);
    c->open_how[1] = g_rand_int_range(g, 0, 3);
}

static void enabled_checks(GString* s, int side, GRand* g) {
    const Impl* v = &SIDES[side];
    static const gchar* ENV[] = { NULL, "", "0", "1", "yes" };
    gint e = g_rand_int_range(g, 0, G_N_ELEMENTS(ENV));
    gint choice = g_rand_int_range(g, -2, 3);
    if (ENV[e] == NULL) g_unsetenv("LOOKINFILES_SSH_LIBSSH");
    else g_setenv("LOOKINFILES_SSH_LIBSSH", ENV[e], TRUE);
    v->set_enabled(choice);
    g_string_append_printf(s, " env=%s choice=%d enabled=%d", ENV[e] != NULL ? ENV[e] : "unset", choice, v->enabled());
    g_unsetenv("LOOKINFILES_SSH_LIBSSH");
}

/* ------------------------------------------------------------------------- */
/* Setup                                                                     */
/* ------------------------------------------------------------------------- */

static void make_keys(void) {
    gchar* dir = g_build_filename(tmp, "home", "keys", NULL);
    g_mkdir_with_parents(dir, 0700);
    static const gchar* NAMES[] = { "a", "b", "c" };
    for (int i = 0; i < 3; i++) {
        g_assert_cmpint(ssh_pki_generate(SSH_KEYTYPE_ED25519, 0, &keys[i]), ==, SSH_OK);
        key_path[i] = g_build_filename(dir, NAMES[i], NULL);
        g_assert_cmpint(ssh_pki_export_privkey_file(keys[i], i == 1 ? "kp" : NULL, NULL, NULL, key_path[i]), ==, SSH_OK);
        if (i == 0) {
            gchar* pub = g_strconcat(key_path[i], ".pub", NULL);
            g_assert_cmpint(ssh_pki_export_pubkey_file(keys[i], pub), ==, SSH_OK);
            g_free(pub);
        }
    }
    /* the default key of the fake HOME is key C; its config names the user */
    gchar* ssh_dir = g_build_filename(tmp, "home", ".ssh", NULL);
    g_mkdir_with_parents(ssh_dir, 0700);
    gchar* def = g_build_filename(ssh_dir, "id_ed25519", NULL);
    g_assert_cmpint(ssh_pki_export_privkey_file(keys[2], NULL, NULL, NULL, def), ==, SSH_OK);
    gchar* cfg = g_build_filename(ssh_dir, "config", NULL);
    g_file_set_contents(cfg, "Host 127.0.0.1\n  User tester\n", -1, NULL);
    g_free(cfg);
    g_free(def);
    g_free(ssh_dir);
    g_free(dir);
}

static void quiet(const gchar* domain, GLogLevelFlags level, const gchar* message, gpointer data) {
    (void)domain, (void)level, (void)message, (void)data;
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    GRand* r = g_rand_new_with_seed((guint32)atoi(argv[2]));
    tmp = g_dir_make_tmp("diff-ssh-link-XXXXXX", NULL);
    gchar* home = g_build_filename(tmp, "home", NULL);
    g_setenv("HOME", home, TRUE); /* before anything reads it */
    g_unsetenv("SSH_AUTH_SOCK");
    g_free(home);
    g_log_set_handler(NULL, G_LOG_LEVEL_CRITICAL | G_LOG_LEVEL_WARNING, quiet, NULL);
    make_keys();
    for (int side = 0; side < 2; side++) {
        side_dir[side] = g_build_filename(tmp, side == 0 ? "side-c" : "side-rust", NULL);
        g_mkdir_with_parents(side_dir[side], 0700);
        servers[side] = ssh_test_server_start("tester", "chan-pw");
    }
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    for (guint round = 0; round < rounds; round++) {
        Choice c;
        pick(r, &c);
        guint32 seed = g_rand_int(r);
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            gint64 t0 = g_get_monotonic_time();
            run_side(side, &c, res[side]);
            if (g_getenv("DIFF_TIME") != NULL)
                g_printerr("round %u side %d: %" G_GINT64_FORMAT " ms\n", round, side, (g_get_monotonic_time() - t0) / 1000);
            GRand* g = g_rand_new_with_seed(seed);
            enabled_checks(res[side], side, g);
            g_rand_free(g);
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
    for (int side = 0; side < 2; side++) ssh_test_server_stop(servers[side]);
    const gchar* rm_argv[] = { "rm", "-rf", tmp, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_print("%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds,
            comparisons, differences);
    g_rand_free(r);
    return differences == 0 ? 0 : 1;
}

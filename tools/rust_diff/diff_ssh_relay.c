/* Differential test of ssh_relay (tools/rust_difftest.sh src/core/ssh_relay.c):
 * the old C relay server (c_ssh_relay_*) and the Rust one (ssh_relay_*), each
 * with its own libssh test server (tests/ssh_test_server.h), its own link and
 * its own runtime folder. Each round runs the same random scenario on both
 * sides, as a raw client of the relay protocol: the command line and its
 * ticket file (the link missing or down, no program, the server stopped, an
 * expired ticket), the four handshake lines (the protocol, the ticket right,
 * wrong, empty, reused or too long, the window size in every form, the
 * command: a shell, fixed outputs, an exit status, an echo, a flood, an
 * escaped multi-line command, a PTY command, an unknown one, a hang, the
 * client gone after any line), then the frames (stdin in one or several
 * frames, window sizes, end of stdin once or twice, a bad frame, the client
 * closing early), a dropped link or a relay stopped mid-command, a second
 * connection at the same time, and the ticket files left after a stop. What
 * the client receives (the answer line, stdout, stderr, exit status, the
 * end), the ticket files and the relay's trace lines must be the same.
 *
 * usage: run <rounds> <seed> */
#include "core/app_paths.h"
#include "core/ssh_link.h"
#include "core/ssh_relay.h"
#include "core/ssh_trace.h"

#include "../../tests/ssh_test_server.h"

#include <glib/gstdio.h>
#include <signal.h>
#include <string.h>
#include <sys/stat.h>

void c_ssh_relay_set_program(const gchar* program);
gboolean c_ssh_relay_serve(GError** error);
guint16 c_ssh_relay_port(void);
void c_ssh_relay_stop(void);
GPtrArray* c_ssh_relay_argv(SshLink* link, gboolean tty);
void c_ssh_relay_set_ticket_ttl_ms(guint ttl_ms);

typedef struct {
    void (*set_program)(const gchar*);
    gboolean (*serve)(GError**);
    guint16 (*port)(void);
    void (*stop)(void);
    GPtrArray* (*argv)(SshLink*, gboolean);
    void (*set_ttl)(guint);
} Api;

static const Api apis[2] = {
    { c_ssh_relay_set_program, c_ssh_relay_serve, c_ssh_relay_port, c_ssh_relay_stop, c_ssh_relay_argv,
      c_ssh_relay_set_ticket_ttl_ms },
    { ssh_relay_set_program, ssh_relay_serve, ssh_relay_port, ssh_relay_stop, ssh_relay_argv,
      ssh_relay_set_ticket_ttl_ms },
};

#define PROGRAM "/opt/lookin/lookinfiles"

static gchar* tmp;
static gchar* trace_path;
static gchar* runtime_root[2];
static SshTestServer* servers[2];
static SshTarget targets[2];
static SshLink* links[2];
static guint64 comparisons;
static guint64 differences;

/* ------------------------------------------------------------------------- */
/* The link of a side                                                        */
/* ------------------------------------------------------------------------- */

static void on_ask(SshLinkAsk* ask, SshLinkAskKind kind, const gchar* prompt, gpointer data) {
    (void)prompt;
    (void)data;
    if (kind == SSH_LINK_ASK_NOTICE) return;
    ssh_link_reply(ask, kind == SSH_LINK_ASK_CONFIRM ? "yes" : "relay-pw");
}

typedef struct {
    gboolean done;
    gboolean ok;
} ConnectWait;

static void on_ready(SshLink* link, gboolean ok, const gchar* error_text, gpointer data) {
    (void)link;
    (void)error_text;
    ConnectWait* w = data;
    w->done = TRUE;
    w->ok = ok;
}

static void connect_side(int side) {
    if (links[side] != NULL) {
        ssh_link_close(links[side]);
        ssh_link_unref(links[side]);
    }
    ConnectWait w = { 0 };
    links[side] = ssh_link_connect(&targets[side], on_ask, NULL, on_ready, &w);
    while (!w.done) g_main_context_iteration(NULL, TRUE);
    if (!w.ok) g_error("side %d: link did not connect", side);
}

/* Drop the side's connection and wait for its link to see it */
static void drop_link(int side) {
    ssh_test_server_drop_connection(servers[side]);
    for (int i = 0; i < 500 && ssh_link_is_up(links[side]); i++) {
        while (g_main_context_iteration(NULL, FALSE)) {}
        g_usleep(10000);
    }
}

/* ------------------------------------------------------------------------- */
/* Choices                                                                   */
/* ------------------------------------------------------------------------- */

static const gchar* const PROTO_LINES[] = { "LOOKIN-RELAY 1", "LOOKIN-RELAY 2", "LOOKIN-RELAY 1\r", NULL /* long */,
                                            "" };
static const gchar* const SIZE_LINES[] = { "24 80", "0 0", "30 100", "", "x", "10", "10 x", "70000 10", "10 70000",
                                           "10 20 ", "+1 2", "1  2", "65535 65535", "-1 2", "007 9", "5 0" };
#define N_SIZE (G_N_ELEMENTS(SIZE_LINES))
static const gchar* const COMMANDS[] = { "", "hello", "exit42", "echo", "flood", "echo-cmd:a\nb\\c\t\"q\"",
                                         "pty-cmd:x y", "nosuch", "hang", "echo-cmd:" };
#define N_CMD (G_N_ELEMENTS(COMMANDS))

typedef struct {
    guint argv_case; /* 0 normal, 1 no link, 2 no program, 3 empty program, 4 not serving, 5 link down */
    gboolean tty;
    gboolean expired;
    gboolean delay; /* 150 ms before the handshake */
    guint proto;     /* PROTO_LINES index */
    guint ticket;    /* 0 right, 1 wrong, 2 empty, 3 reused, 4 too long, 5 close after line 1, 6 link down after,
                        7 its first half, 8 one more digit */
    guint size;      /* SIZE_LINES index, N_SIZE: close after line 2, N_SIZE + 1: too long */
    guint cmd;       /* COMMANDS index, N_CMD: close after line 3 */
    /* echo */
    guint input;     /* 0 none, 1 small, 2 40000 bytes, 3 several small frames */
    guint resizes;   /* W frames before the input */
    guint echo_end;  /* 0 E, 1 E twice, 2 client closes, 3 bad frame, 4 empty I then E */
    guint bad;       /* bad frame kind */
    /* hang */
    guint hang_end;  /* 0 client closes, 1 link dropped, 2 relay stopped */
    /* flood */
    gboolean slow;
    gboolean flood_close;
    /* shell */
    gboolean shell_e;
    gboolean second;     /* a second echo connection at the same time */
    gboolean stop_after; /* stop with an unused ticket, count files, serve again */
    guint32 data_seed;
} Choice;

static void pick(GRand* r, Choice* c) {
    memset(c, 0, sizeof *c);
    guint a = (guint)g_rand_int_range(r, 0, 100);
    c->argv_case = a < 82 ? 0 : a < 86 ? 1 : a < 90 ? 2 : a < 93 ? 3 : a < 96 ? 4 : 5;
    c->tty = g_rand_boolean(r);
    c->expired = g_rand_int_range(r, 0, 100) < 5;
    guint p = (guint)g_rand_int_range(r, 0, 100);
    c->proto = p < 88 ? 0 : p < 91 ? 1 : p < 94 ? 2 : p < 97 ? 3 : 4;
    guint t = (guint)g_rand_int_range(r, 0, 100);
    c->ticket = t < 76 ? 0 : t < 80 ? 1 : t < 83 ? 2 : t < 87 ? 3 : t < 89 ? 4 : t < 92 ? 5 : t < 94 ? 6 : t < 97 ? 7 : 8;
    c->delay = g_rand_int_range(r, 0, 100) < 8;
    guint s = (guint)g_rand_int_range(r, 0, 100);
    c->size = s < 55 ? (guint)g_rand_int_range(r, 0, 3)
            : s < 94 ? (guint)g_rand_int_range(r, 3, (gint32)N_SIZE)
            : s < 97 ? N_SIZE : N_SIZE + 1;
    guint m = (guint)g_rand_int_range(r, 0, 100);
    c->cmd = m < 96 ? (guint)g_rand_int_range(r, 0, (gint32)N_CMD) : N_CMD;
    guint more = (guint)g_rand_int_range(r, 0, 100);
    if (more < 25) c->cmd = 3; /* more echo */
    else if (more < 35) c->cmd = 0; /* more shells */
    c->input = (guint)g_rand_int_range(r, 0, 4);
    c->resizes = (guint)g_rand_int_range(r, 0, 3);
    guint e = (guint)g_rand_int_range(r, 0, 100);
    c->echo_end = e < 50 ? 0 : e < 60 ? 1 : e < 70 ? 2 : e < 90 ? 3 : 4;
    c->bad = (guint)g_rand_int_range(r, 0, 6);
    c->hang_end = (guint)g_rand_int_range(r, 0, 3);
    c->slow = g_rand_boolean(r);
    c->flood_close = g_rand_int_range(r, 0, 100) < 20;
    c->shell_e = g_rand_boolean(r);
    c->second = g_rand_int_range(r, 0, 100) < 12;
    c->stop_after = g_rand_int_range(r, 0, 100) < 10;
    c->data_seed = g_rand_int(r);
}

/* ------------------------------------------------------------------------- */
/* The raw client                                                            */
/* ------------------------------------------------------------------------- */

static int cl_connect(guint16 port) {
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in a;
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    a.sin_port = htons(port);
    if (connect(fd, (struct sockaddr*)&a, sizeof a) != 0) {
        close(fd);
        return -1;
    }
    struct timeval tv = { .tv_sec = 8 };
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof tv);
    return fd;
}

static void cl_send(int fd, const void* data, gsize len) {
    const guint8* p = data;
    while (len > 0) {
        ssize_t w = send(fd, p, len, MSG_NOSIGNAL);
        if (w < 0 && errno == EINTR) continue;
        if (w <= 0) return;
        p += w;
        len -= (gsize)w;
    }
}

static void cl_line(int fd, const gchar* line) {
    cl_send(fd, line, strlen(line));
    cl_send(fd, "\n", 1);
}

static void cl_frame(int fd, guint8 type, const void* payload, guint32 len, guint32 header_len) {
    guint8 h[5] = { type, (guint8)(header_len >> 24), (guint8)(header_len >> 16), (guint8)(header_len >> 8),
                    (guint8)header_len };
    cl_send(fd, h, 5);
    if (len > 0) cl_send(fd, payload, len);
}

static void cl_resize(int fd, guint16 rows, guint16 cols) {
    guint8 p[4] = { (guint8)(rows >> 8), (guint8)rows, (guint8)(cols >> 8), (guint8)cols };
    cl_frame(fd, 'W', p, 4, 4);
}

/* The first line of the answer (without its newline) */
static gchar* cl_read_line(int fd, gboolean* timed_out) {
    GString* s = g_string_new(NULL);
    for (;;) {
        char ch;
        ssize_t n = recv(fd, &ch, 1, 0);
        if (n < 0 && errno == EINTR) continue;
        if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) *timed_out = TRUE;
        if (n <= 0) {
            g_string_append(s, "<end>");
            break;
        }
        if (ch == '\n') break;
        g_string_append_c(s, ch);
    }
    return g_string_free(s, FALSE);
}

/* Everything up to the end */
static GByteArray* cl_read_all(int fd, gboolean slow, gboolean* timed_out) {
    GByteArray* b = g_byte_array_new();
    guint8 buf[65536];
    for (;;) {
        if (slow) g_usleep(2000);
        ssize_t n = recv(fd, buf, slow ? 4096 : sizeof buf, 0);
        if (n < 0 && errno == EINTR) continue;
        if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) *timed_out = TRUE;
        if (n <= 0) break;
        g_byte_array_append(b, buf, (guint)n);
    }
    return b;
}

static guint32 fnv(const guint8* p, gsize n) {
    guint32 h = 2166136261u;
    for (gsize i = 0; i < n; i++) h = (h ^ p[i]) * 16777619u;
    return h;
}

static void log_bytes(GString* res, const gchar* name, const guint8* p, gsize n) {
    if (n <= 200) {
        gchar* raw = n > 0 ? g_strndup((const gchar*)p, n) : g_strdup("");
        gchar* e = g_strescape(raw, NULL);
        g_string_append_printf(res, " %s=\"%s\"%s", name, e, strlen(raw) != n ? "+nul" : "");
        g_free(e);
        g_free(raw);
    } else {
        g_string_append_printf(res, " %s=%" G_GSIZE_FORMAT ":%08x", name, n, fnv(p, n));
    }
}

/* Parse the frames after the answer line: stdout, stderr, exit status */
static void log_frames(GString* res, GByteArray* b, gboolean contents) {
    GByteArray* out = g_byte_array_new();
    GByteArray* err = g_byte_array_new();
    gsize i = 0;
    gboolean have_x = FALSE;
    gint32 status = 0;
    gboolean junk = FALSE;
    while (i < b->len) {
        if (b->len - i < 5) {
            junk = TRUE;
            break;
        }
        guint8 t = b->data[i];
        guint32 len = ((guint32)b->data[i + 1] << 24) | ((guint32)b->data[i + 2] << 16) |
                      ((guint32)b->data[i + 3] << 8) | b->data[i + 4];
        if (b->len - i - 5 < len) {
            junk = TRUE;
            break;
        }
        const guint8* p = b->data + i + 5;
        if (t == 'O') g_byte_array_append(out, p, len);
        else if (t == 'R') g_byte_array_append(err, p, len);
        else if (t == 'X' && len == 4) {
            have_x = TRUE;
            status = (gint32)(((guint32)p[0] << 24) | ((guint32)p[1] << 16) | ((guint32)p[2] << 8) | p[3]);
        } else junk = TRUE;
        i += 5 + len;
    }
    if (contents) {
        log_bytes(res, "out", out->data, out->len);
        log_bytes(res, "err", err->data, err->len);
        if (junk) g_string_append(res, " junk");
    }
    if (have_x) g_string_append_printf(res, " X=%d", status);
    else g_string_append(res, " noX");
    g_byte_array_unref(out);
    g_byte_array_unref(err);
}

typedef struct {
    int fd;
    const Choice* c;
    gboolean tty;
} Writer;

static void echo_input(int fd, const Choice* c) {
    GRand* g = g_rand_new_with_seed(c->data_seed);
    for (guint i = 0; i < c->resizes; i++) {
        cl_resize(fd, (guint16)g_rand_int_range(g, 0, 3) * 20, (guint16)g_rand_int_range(g, 0, 3) * 50);
    }
    if (c->input == 1) {
        cl_frame(fd, 'I', "abc\n", 4, 4);
    } else if (c->input == 2) {
        guint8* data = g_malloc(40000);
        for (guint i = 0; i < 40000; i++) data[i] = (guint8)g_rand_int(g);
        cl_frame(fd, 'I', data, 32768, 32768);
        cl_frame(fd, 'I', data + 32768, 40000 - 32768, 40000 - 32768);
        g_free(data);
    } else if (c->input == 3) {
        for (int i = 0; i < 5; i++) {
            gchar* s = g_strdup_printf("part %d;", i);
            cl_frame(fd, 'I', s, (guint32)strlen(s), (guint32)strlen(s));
            g_free(s);
        }
    }
    g_rand_free(g);
    switch (c->echo_end) {
    case 0:
        cl_frame(fd, 'E', NULL, 0, 0);
        break;
    case 1:
        cl_frame(fd, 'E', NULL, 0, 0);
        cl_frame(fd, 'E', NULL, 0, 0);
        break;
    case 2:
        shutdown(fd, SHUT_WR);
        break;
    case 3: {
        static const guint8 types[] = { 'Z', 'I', 'E', 'W', 'W', 'O' };
        static const guint32 lens[] = { 0, 32769, 1, 3, 5, 0 };
        guint8 junk[8] = { 0 };
        cl_frame(fd, types[c->bad], junk, MIN(lens[c->bad], 8u), lens[c->bad]);
        break;
    }
    default:
        cl_frame(fd, 'I', NULL, 0, 0);
        cl_frame(fd, 'E', NULL, 0, 0);
        break;
    }
}

static gpointer writer_main(gpointer data) {
    Writer* w = data;
    echo_input(w->fd, w->c);
    return NULL;
}

/* ------------------------------------------------------------------------- */
/* Ticket files and the trace                                                */
/* ------------------------------------------------------------------------- */

static gchar* relay_dir_now(void) {
    gchar* rt = app_runtime_dir();
    gchar* d = rt != NULL ? g_build_filename(rt, "relay", NULL) : NULL;
    g_free(rt);
    return d;
}

static void log_ticket_file(GString* res, const gchar* id) {
    gchar* d = relay_dir_now();
    gchar* path = g_build_filename(d, id, NULL);
    struct stat st;
    if (g_lstat(path, &st) != 0) {
        g_string_append(res, " file=gone");
    } else {
        gchar* text = NULL;
        gsize len = 0;
        g_file_get_contents(path, &text, &len, NULL);
        gboolean hex = len == 33 && text[32] == '\n';
        for (gsize i = 0; hex && i < 32; i++) hex = g_ascii_isxdigit(text[i]) && !g_ascii_isupper(text[i]);
        g_string_append_printf(res, " file=mode%o,len%" G_GSIZE_FORMAT ",hex%d", (guint)(st.st_mode & 0777), len,
                               hex ? 1 : 0);
        g_free(text);
    }
    g_free(path);
    g_free(d);
}

static guint count_ticket_files(void) {
    gchar* d = relay_dir_now();
    GDir* dir = g_dir_open(d, 0, NULL);
    guint n = 0;
    if (dir != NULL) {
        while (g_dir_read_name(dir) != NULL) n++;
        g_dir_close(dir);
    }
    g_free(d);
    return n;
}

static gchar* read_ticket(const gchar* id) {
    gchar* d = relay_dir_now();
    gchar* path = g_build_filename(d, id, NULL);
    gchar* text = NULL;
    g_file_get_contents(path, &text, NULL, NULL);
    g_free(path);
    g_free(d);
    if (text != NULL) g_strchomp(text);
    return text;
}

static long trace_offset(void) {
    struct stat st;
    return g_stat(trace_path, &st) == 0 ? (long)st.st_size : 0;
}

static gint cmp_str(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

/* The relay's trace lines written since off, sorted, normalized */
static void log_trace(GString* res, long off) {
    static const gchar* const keep[] = { "relay: issued ticket", "relay: ticket rejected",
                                         "relay: channel open", "relay: channel exit", "relay: bad frame",
                                         "relay: listening", "relay: stopped", "relay: console helper", NULL };
    gchar* text = NULL;
    gsize len = 0;
    g_file_get_contents(trace_path, &text, &len, NULL);
    GPtrArray* lines = g_ptr_array_new_with_free_func(g_free);
    gchar** all = g_strsplit(text != NULL && (gsize)off <= len ? text + off : "", "\n", -1);
    for (gchar** l = all; *l != NULL; l++) {
        const gchar* m = strstr(*l, "] relay: ");
        if (m == NULL) continue;
        m += 2;
        gboolean ok = FALSE;
        for (gsize k = 0; keep[k] != NULL && !ok; k++) ok = g_str_has_prefix(m, keep[k]);
        if (!ok) continue;
        gchar* line = g_strdup(m);
        if (g_str_has_prefix(line, "relay: listening")) {
            g_free(line);
            line = g_strdup("relay: listening");
        } else if (g_str_has_suffix(line, " expired=1")) {
            /* left out with "ticket expired": the sweep every 5 s may take
             * an expired ticket first, at any time */
            g_free(line);
            continue;
        } else if (g_str_has_prefix(line, "relay: issued ticket")) {
            gchar* p = strstr(line, " port=");
            if (p != NULL) {
                gchar* q = strchr(p + 1, ' ');
                gchar* n = g_strdup_printf("%.*s port=P%s", (int)(p - line), line, q != NULL ? q : "");
                g_free(line);
                line = n;
            }
        }
        g_ptr_array_add(lines, line);
    }
    g_strfreev(all);
    g_free(text);
    g_ptr_array_sort(lines, cmp_str);
    g_string_append(res, " | trace:");
    for (guint i = 0; i < lines->len; i++) g_string_append_printf(res, " [%s]", (const gchar*)lines->pdata[i]);
    g_ptr_array_unref(lines);
}

/* ------------------------------------------------------------------------- */
/* One side of a round                                                       */
/* ------------------------------------------------------------------------- */

static void serve_side(int side, GString* res) {
    GError* err = NULL;
    gboolean ok = apis[side].serve(&err);
    if (!ok) g_string_append_printf(res, " serve-failed:%s", err != NULL ? err->message : "?");
    g_clear_error(&err);
}

/* A relay command line: the id of its ticket, or NULL */
static gchar* issue(int side, SshLink* link, gboolean tty, GString* res) {
    GPtrArray* argv = apis[side].argv(link, tty);
    if (argv == NULL) {
        g_string_append(res, " argv=NULL");
        return NULL;
    }
    guint16 port = apis[side].port();
    g_string_append(res, " argv=");
    for (guint i = 0; i < argv->len; i++) {
        gchar* want = g_strdup_printf("%u", (guint)port);
        g_string_append_printf(res, "%s%s", i ? "|" : "", i == 2 && strcmp(argv->pdata[i], want) == 0 ? "PORT" : (const gchar*)argv->pdata[i]);
        g_free(want);
    }
    gchar* id = argv->len >= 4 ? g_strdup(argv->pdata[3]) : NULL;
    g_ptr_array_unref(argv);
    if (id != NULL) log_ticket_file(res, id);
    return id;
}

static void end_hang(int side, const Choice* c, int fd) {
    if (c->hang_end == 0) {
        shutdown(fd, SHUT_WR);
    } else if (c->hang_end == 1) {
        drop_link(side);
    } else {
        apis[side].stop();
    }
}

static void after_hang(int side, const Choice* c, GString* res) {
    if (c->hang_end == 1) {
        connect_side(side);
    } else if (c->hang_end == 2) {
        g_string_append_printf(res, " files-after-stop=%u", count_ticket_files());
        serve_side(side, res);
    }
}

/* A second echo connection with its own ticket */
static int open_second(int side, GString* res) {
    gchar* id = issue(side, links[side], FALSE, res);
    if (id == NULL) return -1;
    gchar* secret = read_ticket(id);
    int fd = cl_connect(apis[side].port());
    cl_line(fd, "LOOKIN-RELAY 1");
    cl_line(fd, secret != NULL ? secret : "");
    cl_line(fd, "0 0");
    cl_line(fd, "echo");
    /* its answer before going on: a relay stopped later finds it open */
    gboolean to = FALSE;
    gchar* first = cl_read_line(fd, &to);
    g_string_append_printf(res, " second:%s", first);
    g_free(first);
    g_free(secret);
    g_free(id);
    return fd;
}

static void finish_second(int fd, GString* res) {
    if (fd < 0) return;
    cl_frame(fd, 'I', "second", 6, 6);
    cl_frame(fd, 'E', NULL, 0, 0);
    gboolean to = FALSE;
    GByteArray* b = cl_read_all(fd, FALSE, &to);
    g_string_append(res, " second-end:");
    log_frames(res, b, TRUE);
    if (to) g_string_append(res, " TIMEOUT");
    g_byte_array_unref(b);
    close(fd);
}

static void run_side(int side, const Choice* c, GString* res) {
    const Api* api = &apis[side];
    g_setenv("XDG_RUNTIME_DIR", runtime_root[side], TRUE);
    long off = trace_offset();
    gboolean need_reconnect = FALSE;

    /* The command line */
    SshLink* link = links[side];
    if (c->argv_case == 1) link = NULL;
    if (c->argv_case == 2) api->set_program(NULL);
    if (c->argv_case == 3) api->set_program("");
    if (c->argv_case == 4) api->stop();
    if (c->argv_case == 5) {
        drop_link(side);
        need_reconnect = TRUE;
    }
    if (c->expired) api->set_ttl(30);
    gchar* id = issue(side, link, c->tty, res);
    api->set_ttl(0);
    if (c->argv_case == 2 || c->argv_case == 3) api->set_program(PROGRAM);
    if (c->argv_case == 4) serve_side(side, res);
    if (need_reconnect) connect_side(side);
    need_reconnect = FALSE;

    /* A ticket used once already */
    gchar* secret = id != NULL ? read_ticket(id) : NULL;
    if (c->ticket == 3 && secret != NULL) {
        int fd = cl_connect(api->port());
        cl_line(fd, "LOOKIN-RELAY 1");
        cl_line(fd, secret);
        cl_line(fd, "0 0");
        cl_line(fd, "hello");
        gboolean to = FALSE;
        gchar* first = cl_read_line(fd, &to);
        GByteArray* b = cl_read_all(fd, FALSE, &to);
        g_string_append_printf(res, " first-use:%s", first);
        log_frames(res, b, TRUE);
        g_byte_array_unref(b);
        g_free(first);
        close(fd);
    }
    if (c->ticket == 6 && secret != NULL) {
        drop_link(side);
        need_reconnect = TRUE;
    }
    if (c->expired) g_usleep(100000);
    if (c->delay) g_usleep(150000);

    int second = c->second ? open_second(side, res) : -1;

    /* The handshake */
    int fd = cl_connect(api->port());
    if (fd < 0) {
        g_string_append(res, " connect-failed");
    } else {
        gboolean closed_early = FALSE;
        if (c->proto == 3) {
            gchar* l = g_strnfill(300000, 'a');
            cl_line(fd, l);
            g_free(l);
        } else if (c->proto == 4) {
            shutdown(fd, SHUT_WR);
            closed_early = TRUE;
        } else {
            cl_line(fd, PROTO_LINES[c->proto]);
        }
        if (!closed_early) {
            if (c->ticket == 5) {
                shutdown(fd, SHUT_WR);
                closed_early = TRUE;
            } else if (c->ticket == 1) {
                cl_line(fd, "0123456789abcdef0123456789abcdef");
            } else if (c->ticket == 2) {
                cl_line(fd, "");
            } else if (c->ticket == 4) {
                gchar* l = g_strnfill(300000, 'b');
                cl_line(fd, l);
                g_free(l);
            } else if (c->ticket == 7 && secret != NULL) {
                gchar* half = g_strndup(secret, 16);
                cl_line(fd, half);
                g_free(half);
            } else if (c->ticket == 8 && secret != NULL) {
                gchar* more = g_strconcat(secret, "0", NULL);
                cl_line(fd, more);
                g_free(more);
            } else {
                cl_line(fd, secret != NULL ? secret : "none");
            }
        }
        if (!closed_early) {
            if (c->size == N_SIZE) {
                shutdown(fd, SHUT_WR);
                closed_early = TRUE;
            } else if (c->size == N_SIZE + 1) {
                gchar* l = g_strnfill(300000, '1');
                cl_line(fd, l);
                g_free(l);
            } else {
                cl_line(fd, SIZE_LINES[c->size]);
            }
        }
        if (!closed_early) {
            if (c->cmd == N_CMD) {
                shutdown(fd, SHUT_WR);
                closed_early = TRUE;
            } else {
                gchar* esc = g_strescape(COMMANDS[c->cmd], NULL);
                cl_line(fd, esc);
                g_free(esc);
            }
        }
        gboolean to = FALSE;
        gchar* first = cl_read_line(fd, &to);
        g_string_append_printf(res, " answer:%s", first);
        gboolean ok = g_str_has_prefix(first, "OK");
        if (id != NULL) log_ticket_file(res, id);
        const gchar* cmd = c->cmd < N_CMD ? COMMANDS[c->cmd] : "";
        GByteArray* b = NULL;
        if (ok && strcmp(cmd, "echo") == 0) {
            Writer w = { fd, c, c->tty };
            GThread* th = g_thread_new("writer", writer_main, &w);
            b = cl_read_all(fd, FALSE, &to);
            g_thread_join(th);
            gboolean aborted = c->echo_end == 2 || c->echo_end == 3;
            log_frames(res, b, !aborted);
        } else if (ok && strcmp(cmd, "hang") == 0) {
            end_hang(side, c, fd);
            b = cl_read_all(fd, FALSE, &to);
            log_frames(res, b, FALSE);
            after_hang(side, c, res);
        } else if (ok && strcmp(cmd, "flood") == 0) {
            if (c->flood_close) {
                guint8 buf[1000];
                (void)recv(fd, buf, sizeof buf, 0);
                shutdown(fd, SHUT_WR);
                b = cl_read_all(fd, FALSE, &to);
                log_frames(res, b, FALSE);
            } else {
                b = cl_read_all(fd, c->slow, &to);
                log_frames(res, b, TRUE);
            }
        } else if (ok && cmd[0] == '\0') {
            if (c->tty) cl_resize(fd, 33, 111);
            cl_frame(fd, 'I', "ls\r", 3, 3);
            cl_resize(fd, 0, 5);
            cl_frame(fd, 'I', "\x04", 1, 1);
            if (c->shell_e) cl_frame(fd, 'E', NULL, 0, 0);
            b = cl_read_all(fd, FALSE, &to);
            log_frames(res, b, TRUE);
        } else {
            b = cl_read_all(fd, FALSE, &to);
            if (ok) log_frames(res, b, TRUE);
            else log_bytes(res, "rest", b->data, b->len);
        }
        if (to) g_string_append(res, " TIMEOUT");
        g_byte_array_unref(b);
        g_free(first);
        close(fd);
    }
    finish_second(second, res);
    if (need_reconnect) connect_side(side);

    if (c->stop_after) {
        gchar* unused = issue(side, links[side], FALSE, res);
        g_free(unused);
        api->stop();
        g_string_append_printf(res, " stopped: port=%u files=%u", (guint)api->port(), count_ticket_files());
        GPtrArray* none = api->argv(links[side], FALSE);
        g_string_append_printf(res, " argv-stopped=%s", none == NULL ? "NULL" : "set");
        if (none != NULL) g_ptr_array_unref(none);
        serve_side(side, res);
    }
    g_free(secret);
    g_free(id);
    log_trace(res, off);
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
    tmp = g_dir_make_tmp("diff-ssh-relay-XXXXXX", NULL);
    gchar* home = g_build_filename(tmp, "home", NULL);
    g_mkdir_with_parents(home, 0700);
    g_setenv("HOME", home, TRUE);
    g_unsetenv("SSH_AUTH_SOCK");
    g_free(home);
    trace_path = g_build_filename(tmp, "trace.log", NULL);
    g_setenv("LOOKINFILES_SSH_LOG", trace_path, TRUE);
    ssh_trace_setup();
    g_log_set_handler(NULL, G_LOG_LEVEL_CRITICAL | G_LOG_LEVEL_WARNING, quiet, NULL);
    gchar* kh = g_build_filename(tmp, "known_hosts", NULL);
    ssh_link_set_test_options("", kh, FALSE, FALSE);
    ssh_link_set_keepalive_ms(0);
    for (int side = 0; side < 2; side++) {
        runtime_root[side] = g_build_filename(tmp, side == 0 ? "run-c" : "run-rust", NULL);
        g_mkdir_with_parents(runtime_root[side], 0700);
        servers[side] = ssh_test_server_start("tester", "relay-pw");
        targets[side].host = "127.0.0.1";
        targets[side].user = "tester";
        targets[side].port = servers[side]->port;
        connect_side(side);
        apis[side].set_program(PROGRAM);
        GString* s = g_string_new(NULL);
        g_setenv("XDG_RUNTIME_DIR", runtime_root[side], TRUE);
        serve_side(side, s);
        g_string_free(s, TRUE);
    }
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    for (guint round = 0; round < rounds; round++) {
        Choice c;
        pick(r, &c);
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            gint64 t0 = g_get_monotonic_time();
            run_side(side, &c, res[side]);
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
    for (int side = 0; side < 2; side++) {
        g_setenv("XDG_RUNTIME_DIR", runtime_root[side], TRUE);
        apis[side].stop();
        ssh_link_close(links[side]);
        ssh_link_unref(links[side]);
        ssh_test_server_stop(servers[side]);
    }
    const gchar* rm_argv[] = { "rm", "-rf", tmp, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_print("%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds,
            comparisons, differences);
    g_rand_free(r);
    g_free(kh);
    return differences == 0 ? 0 : 1;
}

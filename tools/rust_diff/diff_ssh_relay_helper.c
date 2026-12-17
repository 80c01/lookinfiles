/* Differential test of ssh_relay_helper (tools/rust_difftest.sh
 * src/core/ssh_relay_helper.c), the Unix side. Its functions are declared
 * in ssh_relay.h, so the renames go in EXTRA_CFLAGS:
 *   EXTRA_CFLAGS="-Dssh_relay_is_helper=c_ssh_relay_is_helper -Dssh_relay_helper_main=c_ssh_relay_helper_main"
 * ssh_relay_is_helper() of both on random argument vectors (argc 0 to 6,
 * NULL ones). Then each round runs the same random scenario with the old
 * C helper (c_ssh_relay_helper_main) and the Rust one, each in a process
 * of this binary (LOOKIN_SIDE=c / rust) against a fake instance played by
 * this process: arguments (bad flag, too few, ports valid with blanks,
 * sign, leading zero, or bad: 0, 65536, trailing text, empty, negative,
 * huge; a port nobody listens on; ids valid or not; 0 to 4 command words
 * with blanks, quotes, backslashes, controls, UTF-8 and invalid bytes),
 * the ticket file (text with blanks, CR, NUL, empty, blank, missing, an
 * empty folder, unreadable), stdin (a pipe of 0 to 100,000 random bytes, a
 * folder: read fails, or a pty as controlling terminal, size 0x0 to
 * 300x300, resized after connect), stdout (a pipe, a read-only fd: writes
 * fail, or the pty), the ssh log on or off; the instance reads the
 * handshake, then closes, or replies (OK, OK tty, ERR text, other, a NUL
 * inside, CRLF, no newline then close), waits for all of the input (E, or
 * the pty bytes in raw mode, the W of a resize), then sends 0 to 6 frames
 * (O and R of 0 to 40,000 bytes, unknown types) and an end: X with status
 * 0, 1, 255, 256, -1, 2^31-1, X of a wrong length, an oversized frame, a
 * header or body cut short, or a close. Compared: exit status, stdout,
 * stderr, pty output, terminal modes after, the handshake, the helper's
 * frames (input bytes, E, W sizes without repeats), the ticket file left
 * or not, the log lines of the helper (resize lines aside: their number
 * depends on timing).
 *
 * usage: run <rounds> <seed> (SHOW=1: print each round's result) */
#define _GNU_SOURCE
#include "core/app_paths.h"
#include "core/ssh_relay.h"

#include <errno.h>
#include <fcntl.h>
#include <glib/gstdio.h>
#include <netinet/in.h>
#include <poll.h>
#include <signal.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <termios.h>
#include <unistd.h>

gboolean c_ssh_relay_is_helper(int argc, char** argv);
int c_ssh_relay_helper_main(int argc, char** argv);

static GRand* rnd;
static guint64 checks, differences;
static gchar* self_exe;
static gchar* tmp_root;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) g_print("DIFF %s round %u\n  C:    %.3000s\n  Rust: %.3000s\n", what, round, c, r);
    }
}

/* ---- is_helper ---- */

static void check_is_helper(guint round) {
    static const gchar* words[] = { "--ssh-channel", "--ssh-chanel", "", "1", "x", "--SSH-CHANNEL", "--ssh-channel " };
    gchar* v[8];
    gint argc = pick(7);
    for (gint i = 0; i < 7; i++) v[i] = pick(8) == 0 ? NULL : (gchar*)words[pick(G_N_ELEMENTS(words))];
    v[7] = NULL;
    gchar** argv = pick(10) == 0 ? NULL : v;
    gchar* a = g_strdup_printf("%d", c_ssh_relay_is_helper(argc, argv));
    gchar* b = g_strdup_printf("%d", ssh_relay_is_helper(argc, argv));
    same("is_helper", round, a, b);
    g_free(a);
    g_free(b);
}

/* ---- Scenario ---- */

typedef struct {
    GPtrArray* args;     /* after argv[0]; "%P" is the port */
    gboolean listen;     /* FALSE: a port nobody listens on */
    gchar* id;
    gint ticket;         /* 0 text, 1 missing, 2 empty folder, 3 unreadable */
    GByteArray* ticket_text;
    gint stdin_kind;     /* 0 pipe, 1 folder, 2 pty */
    GByteArray* input;
    gboolean stdout_bad; /* a read-only fd */
    gboolean log;
    gint rows, cols, new_rows, new_cols; /* pty sizes (new 0: no resize) */
    gboolean close_at_once; /* after the handshake, no reply */
    GByteArray* reply;
    gboolean reply_close;   /* close after the reply */
    GByteArray* frames;     /* sent once the input is in */
    gboolean close_after;   /* close after the frames */
} Scenario;

static void add_bytes(GByteArray* a, const gchar* s) {
    g_byte_array_append(a, (const guint8*)s, (guint)strlen(s));
}

static void add_random(GByteArray* a, gint n) {
    for (gint i = 0; i < n; i++) {
        guint8 b = (guint8)g_rand_int_range(rnd, 0, 256);
        g_byte_array_append(a, &b, 1);
    }
}

static void add_frame(GByteArray* a, guint8 type, guint32 len, gint body) {
    guint8 hdr[5] = { type, (guint8)(len >> 24), (guint8)(len >> 16), (guint8)(len >> 8), (guint8)len };
    g_byte_array_append(a, hdr, 5);
    add_random(a, body);
}

static gchar* random_word(void) {
    static const gchar* words[] = { "ls", "-la", "a b", "\"q\"", "back\\slash", "tab\there", "\x01\x1f", "é",
                                    "\xff\xfe", "", "'s'", "$HOME", "x=1;y" };
    return g_strdup(words[pick(G_N_ELEMENTS(words))]);
}

static Scenario* scenario_new(void) {
    Scenario* s = g_new0(Scenario, 1);
    s->args = g_ptr_array_new_with_free_func(g_free);
    s->listen = pick(12) != 0;
    static const gchar* ids[] = { "12-3", "7", "1-1-1", "-", "ab", "1/2", "", "../x", "1 2" };
    s->id = g_strdup(pick(8) == 0 ? ids[pick(G_N_ELEMENTS(ids))] : "42-7");
    static const gchar* ports[] = { "%P", "%P", "%P", "%P", " %P", "+%P", "0%P", "%P ", "%Px", "", "0", "65536",
                                    "-%P", "99999999999999999999", "0x10" };
    gint shape = pick(20);
    g_ptr_array_add(s->args, g_strdup(shape == 0 ? "--ssh-chanel" : "--ssh-channel"));
    g_ptr_array_add(s->args, g_strdup(pick(6) == 0 ? ports[pick(G_N_ELEMENTS(ports))] : "%P"));
    if (shape != 1) g_ptr_array_add(s->args, g_strdup(s->id));
    for (gint i = pick(5); i > 0; i--) g_ptr_array_add(s->args, random_word());

    s->ticket = pick(16) == 0 ? 1 + pick(3) : 0;
    s->ticket_text = g_byte_array_new();
    static const gchar* tickets[] = { "secret", "  padded\n", "\r\nx\r\n", "", " \t\n", "nul\0after", "a b c" };
    gint t = pick(3) == 0 ? pick(G_N_ELEMENTS(tickets)) : 0;
    g_byte_array_append(s->ticket_text, (const guint8*)tickets[t], t == 5 ? 9 : (guint)strlen(tickets[t]));
    if (pick(3) == 0) add_bytes(s->ticket_text, "-0123456789abcdef");

    s->stdin_kind = pick(10) < 6 ? 0 : pick(4) == 0 ? 1 : 2;
    s->input = g_byte_array_new();
    gint n = pick(4) == 0 ? 0 : pick(8) == 0 ? pick(100000) : pick(300);
    add_random(s->input, n);
    s->stdout_bad = s->stdin_kind != 2 && pick(10) == 0;
    s->log = pick(2) == 0;
    s->rows = pick(6) == 0 ? 0 : 1 + pick(300);
    s->cols = pick(6) == 0 ? 0 : 1 + pick(300);
    if (pick(2) == 0) {
        s->new_rows = 1 + pick(300);
        s->new_cols = 1 + pick(300);
        if (s->new_rows == s->rows && s->new_cols == s->cols) s->new_rows = s->new_cols = 0;
    }

    s->close_at_once = pick(15) == 0;
    s->reply = g_byte_array_new();
    static const gchar* replies[] = { "OK\n", "OK\n", "OK tty\n", "OK tty\n", "ERR denied\n", "ERR \n", "nope\n",
                                      "OK tty\r\n", "ERR é\n", "OK", "OK\0junk\n", "ERR" };
    gint r = pick(3) == 0 ? pick(G_N_ELEMENTS(replies)) : s->stdin_kind == 2 || pick(2) == 0 ? 2 : 0;
    g_byte_array_append(s->reply, (const guint8*)replies[r], r == 10 ? 8 : (guint)strlen(replies[r]));
    s->reply_close = r == 9 || r == 11 || pick(20) == 0;

    s->frames = g_byte_array_new();
    for (gint i = pick(7); i > 0; i--) {
        gint kind = pick(10);
        gint len = pick(5) == 0 ? 0 : pick(8) == 0 ? pick(40000) : pick(500);
        if (kind < 5) add_frame(s->frames, 'O', (guint32)len, len);
        else if (kind < 9) add_frame(s->frames, 'R', (guint32)len, len);
        else add_frame(s->frames, "IWE\0Z"[pick(5)], 2, 2);
    }
    s->close_after = TRUE;
    switch (pick(7) < 4 ? 0 : pick(9)) {
    case 0: case 1: case 2: case 3: {
        static const gint32 st[] = { 0, 1, 255, 256, -1, 0x7fffffff, 42 };
        gint32 v = st[pick(G_N_ELEMENTS(st))];
        guint8 hdr[9] = { 'X', 0, 0, 0, 4, (guint8)((guint32)v >> 24), (guint8)((guint32)v >> 16),
                          (guint8)((guint32)v >> 8), (guint8)v };
        g_byte_array_append(s->frames, hdr, 9);
        s->close_after = FALSE;
        break;
    }
    case 4: add_frame(s->frames, 'X', 3, 3); break;
    case 5: add_frame(s->frames, 'O', 32769, 32769); break;
    case 6: g_byte_array_append(s->frames, (const guint8*)"O\0\0", 3); break;
    case 7: add_frame(s->frames, 'R', 100, 20); break;
    default: break;
    }
    return s;
}

static void scenario_free(Scenario* s) {
    g_ptr_array_unref(s->args);
    g_free(s->id);
    g_byte_array_unref(s->ticket_text);
    g_byte_array_unref(s->input);
    g_byte_array_unref(s->reply);
    g_byte_array_unref(s->frames);
    g_free(s);
}

/* ---- One run ---- */

typedef struct {
    int out_fd, err_fd, master, sock, in_fd;
    GByteArray *out, *err, *pty_out, *sock_in, *to_sock, *to_in;
    gsize to_sock_off, to_in_off;
    pid_t pid;
    gboolean exited;
    int status;
} Run;

static void close_fd(int* fd) {
    if (*fd >= 0) close(*fd);
    *fd = -1;
}

static void read_into(int* fd, GByteArray* a) {
    guint8 buf[65536];
    ssize_t n = read(*fd, buf, sizeof buf);
    if (n > 0) g_byte_array_append(a, buf, (guint)n);
    else if (n == 0 || (errno != EAGAIN && errno != EINTR)) close_fd(fd);
}

static void write_from(int* fd, GByteArray* a, gsize* off, gboolean close_when_done) {
    if (*off < a->len) {
        ssize_t w = write(*fd, a->data + *off, MIN(a->len - *off, 65536));
        if (w > 0) *off += (gsize)w;
        else if (w < 0 && errno != EAGAIN && errno != EINTR) {
            close_fd(fd);
            return;
        }
    }
    if (*off >= a->len && close_when_done) close_fd(fd);
}

/* One poll over every open fd, up to ms */
static void service(Run* r, int ms) {
    struct pollfd p[6];
    int* fds[6] = { &r->out_fd, &r->err_fd, &r->master, &r->sock, &r->in_fd, NULL };
    nfds_t n = 0;
    int which[6];
    for (int i = 0; i < 5; i++) {
        if (*fds[i] < 0) continue;
        short ev = POLLIN;
        if (i == 3 && r->to_sock_off < r->to_sock->len) ev |= POLLOUT;
        if (i == 4) ev = POLLOUT;
        p[n].fd = *fds[i];
        p[n].events = ev;
        p[n].revents = 0;
        which[n++] = i;
    }
    if (!r->exited && waitpid(r->pid, &r->status, WNOHANG) == r->pid) r->exited = TRUE;
    if (n == 0) {
        g_usleep((gulong)ms * 1000);
        return;
    }
    if (poll(p, n, ms) <= 0) return;
    for (nfds_t k = 0; k < n; k++) {
        if (p[k].revents == 0) continue;
        switch (which[k]) {
        case 0: read_into(&r->out_fd, r->out); break;
        case 1: read_into(&r->err_fd, r->err); break;
        case 2: read_into(&r->master, r->pty_out); break;
        case 3:
            if (p[k].revents & (POLLIN | POLLHUP | POLLERR)) read_into(&r->sock, r->sock_in);
            if (r->sock >= 0 && (p[k].revents & POLLOUT)) write_from(&r->sock, r->to_sock, &r->to_sock_off, FALSE);
            break;
        case 4: write_from(&r->in_fd, r->to_in, &r->to_in_off, TRUE); break;
        }
    }
}

typedef gboolean (*Cond)(Run* r, gpointer data);

/* Service until cond holds, the child is gone with its fds, or ms pass */
static gboolean wait_for(Run* r, Cond cond, gpointer data, int ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (cond != NULL && cond(r, data)) return TRUE;
        if (r->exited && r->out_fd < 0 && r->err_fd < 0 && r->sock < 0) {
            return cond != NULL && cond(r, data);
        }
        service(r, 10);
    }
    return cond != NULL && cond(r, data);
}

/* The helper's frames in sock_in: input bytes, E count, W sizes without
 * repeats; *rest the bytes of an incomplete frame */
static gchar* frames_text(GByteArray* a, gsize* in_len, gint* e_count, gchar** w_last) {
    GString* in = g_string_new(NULL);
    GString* w = g_string_new(NULL);
    gchar last[32] = "";
    gint e = 0;
    gsize i = 0;
    GString* other = g_string_new(NULL);
    while (i + 5 <= a->len) {
        guint32 len = ((guint32)a->data[i + 1] << 24) | ((guint32)a->data[i + 2] << 16) | ((guint32)a->data[i + 3] << 8) |
                      a->data[i + 4];
        if (i + 5 + len > a->len) break;
        const guint8* d = a->data + i + 5;
        switch (a->data[i]) {
        case 'I': g_string_append_len(in, (const gchar*)d, len); break;
        case 'E': e++; break;
        case 'W': {
            gchar now[32];
            g_snprintf(now, sizeof now, "%ux%u", len == 4 ? (d[0] << 8 | d[1]) : 0, len == 4 ? (d[2] << 8 | d[3]) : 0);
            if (strcmp(now, last) != 0) g_string_append_printf(w, "%s ", now);
            g_strlcpy(last, now, sizeof last);
            break;
        }
        default: g_string_append_printf(other, "%c%u ", a->data[i], len); break;
        }
        i += 5 + len;
    }
    if (in_len != NULL) *in_len = in->len;
    if (e_count != NULL) *e_count = e;
    if (w_last != NULL) *w_last = g_strdup(last);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, (const guchar*)in->str, in->len);
    gchar* t = g_strdup_printf("in %zu %s E %d W [%s] other [%s] rest %zu", in->len, sum, e, w->str, other->str, a->len - i);
    g_free(sum);
    g_string_free(in, TRUE);
    g_string_free(w, TRUE);
    g_string_free(other, TRUE);
    return t;
}

static gboolean has_lines(Run* r, gpointer data) {
    gint want = GPOINTER_TO_INT(data), n = 0;
    for (guint i = 0; i < r->sock_in->len; i++) n += r->sock_in->data[i] == '\n';
    return n >= want || r->sock < 0;
}

static gboolean got_e(Run* r, gpointer data) {
    (void)data;
    gint e = 0;
    g_free(frames_text(r->sock_in, NULL, &e, NULL));
    return e > 0 || r->sock < 0;
}

static gboolean got_input(Run* r, gpointer data) {
    gsize n = 0;
    g_free(frames_text(r->sock_in, &n, NULL, NULL));
    return n >= GPOINTER_TO_SIZE(data) || r->sock < 0;
}

static gboolean got_size(Run* r, gpointer data) {
    gchar* last = NULL;
    g_free(frames_text(r->sock_in, NULL, NULL, &last));
    gboolean ok = g_strcmp0(last, data) == 0;
    g_free(last);
    return ok || r->sock < 0;
}

static gboolean raw_mode(Run* r, gpointer data) {
    (void)data;
    struct termios t;
    return r->master < 0 || r->exited || (tcgetattr(r->master, &t) == 0 && !(t.c_lflag & ICANON));
}

static gboolean sent_all(Run* r, gpointer data) {
    (void)data;
    return r->to_sock_off >= r->to_sock->len || r->sock < 0;
}

static gboolean child_gone(Run* r, gpointer data) {
    (void)data;
    return r->exited && r->out_fd < 0 && r->err_fd < 0;
}

static gchar* escaped(GByteArray* a) {
    if (a->len > 2000) {
        gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, a->data, a->len);
        gchar* t = g_strdup_printf("%u bytes %s", a->len, sum);
        g_free(sum);
        return t;
    }
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < a->len; i++) {
        guint8 c = a->data[i];
        if (c >= 32 && c < 127 && c != '\\') g_string_append_c(s, (gchar)c);
        else g_string_append_printf(s, "\\%02x", c);
    }
    return g_string_free(s, FALSE);
}

/* The helper's log lines, the stamp and thread cut, resizes aside */
static gchar* log_text(const gchar* path) {
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) return g_strdup("(no log)");
    GString* s = g_string_new(NULL);
    gchar** lines = g_strsplit(text, "\n", -1);
    for (gchar** l = lines; *l != NULL; l++) {
        const gchar* h = strstr(*l, "relay helper: ");
        if (h == NULL || strstr(h, "relay helper: resize ") == h) continue;
        g_string_append_printf(s, "%s|", h);
    }
    g_strfreev(lines);
    g_free(text);
    return g_string_free(s, FALSE);
}

static int listen_socket(guint16* port, gboolean keep) {
    int fd = socket(AF_INET, SOCK_STREAM | SOCK_CLOEXEC, 0);
    struct sockaddr_in a;
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    socklen_t al = sizeof a;
    if (bind(fd, (struct sockaddr*)&a, sizeof a) != 0 || getsockname(fd, (struct sockaddr*)&a, &al) != 0) abort();
    *port = ntohs(a.sin_port);
    if (!keep) {
        close(fd);
        return -1;
    }
    listen(fd, 4);
    return fd;
}

static gchar* run_side(const Scenario* s, const gchar* side, guint round) {
    gint64 started = g_get_monotonic_time();
    gchar* runtime = app_runtime_dir();
    gchar* relay_dir = g_build_filename(runtime, "relay", NULL);
    g_mkdir_with_parents(relay_dir, 0700);
    gchar* ticket_path = g_build_filename(relay_dir, s->id, NULL);
    gboolean id_is_name = s->id[0] != '\0' && strchr(s->id, '/') == NULL && strcmp(s->id, "-") != 0;
    if (id_is_name) {
        if (s->ticket == 0) g_file_set_contents(ticket_path, (const gchar*)s->ticket_text->data, s->ticket_text->len, NULL);
        else if (s->ticket == 2) g_mkdir(ticket_path, 0700);
        else if (s->ticket == 3) {
            g_file_set_contents(ticket_path, "secret", -1, NULL);
            g_chmod(ticket_path, 0);
        }
    }
    gchar* log_path = g_build_filename(tmp_root, "ssh.log", NULL);
    g_remove(log_path);

    guint16 port = 0;
    int lfd = listen_socket(&port, s->listen);
    GPtrArray* argv = g_ptr_array_new_with_free_func(g_free);
    g_ptr_array_add(argv, g_strdup(self_exe));
    gchar* port_text = g_strdup_printf("%u", port);
    for (guint i = 0; i < s->args->len; i++) {
        gchar** parts = g_strsplit(s->args->pdata[i], "%P", -1);
        g_ptr_array_add(argv, g_strjoinv(port_text, parts));
        g_strfreev(parts);
    }
    g_ptr_array_add(argv, NULL);

    Run r = { -1, -1, -1, -1, -1, NULL, NULL, NULL, NULL, NULL, NULL, 0, 0, 0, FALSE, 0 };
    r.out = g_byte_array_new();
    r.err = g_byte_array_new();
    r.pty_out = g_byte_array_new();
    r.sock_in = g_byte_array_new();
    r.to_sock = g_byte_array_new();
    r.to_in = g_byte_array_new();

    int in_pipe[2] = { -1, -1 }, out_pipe[2] = { -1, -1 }, err_pipe[2];
    gchar* slave = NULL;
    int slave_keep = -1;
    if (s->stdin_kind == 0) g_assert(pipe2(in_pipe, O_CLOEXEC) == 0);
    if (s->stdin_kind == 2) {
        r.master = posix_openpt(O_RDWR | O_NOCTTY | O_CLOEXEC);
        grantpt(r.master);
        unlockpt(r.master);
        slave = g_strdup(ptsname(r.master));
        struct winsize ws = { (unsigned short)s->rows, (unsigned short)s->cols, 0, 0 };
        ioctl(r.master, TIOCSWINSZ, &ws);
        slave_keep = open(slave, O_RDWR | O_NOCTTY | O_CLOEXEC); /* keeps the pty after the child */
    } else if (!s->stdout_bad) {
        g_assert(pipe2(out_pipe, O_CLOEXEC) == 0);
    }
    g_assert(pipe2(err_pipe, O_CLOEXEC) == 0);

    r.pid = fork();
    if (r.pid == 0) {
        g_setenv("LOOKIN_SIDE", side, TRUE);
        if (s->log) g_setenv("LOOKINFILES_SSH_LOG", log_path, TRUE);
        else g_unsetenv("LOOKINFILES_SSH_LOG");
        if (s->stdin_kind == 2) {
            setsid();
            int fd = open(slave, O_RDWR);
            ioctl(fd, TIOCSCTTY, 0);
            dup2(fd, 0);
            dup2(fd, 1);
            close(fd);
        } else {
            int in = s->stdin_kind == 0 ? in_pipe[0] : open(tmp_root, O_RDONLY | O_DIRECTORY);
            dup2(in, 0);
            int out = s->stdout_bad ? open("/dev/null", O_RDONLY) : out_pipe[1];
            dup2(out, 1);
        }
        dup2(err_pipe[1], 2);
        execv(self_exe, (char* const*)argv->pdata);
        _exit(127);
    }
    g_free(slave);
    close_fd(&in_pipe[0]);
    close_fd(&out_pipe[1]);
    close(err_pipe[1]);
    r.in_fd = in_pipe[1];
    r.out_fd = out_pipe[0];
    r.err_fd = err_pipe[0];
    if (r.in_fd >= 0) {
        g_byte_array_append(r.to_in, s->input->data, s->input->len);
        fcntl(r.in_fd, F_SETFL, O_NONBLOCK);
    }
    int* nonblock[] = { &r.out_fd, &r.err_fd, &r.master };
    for (gsize k = 0; k < G_N_ELEMENTS(nonblock); k++) {
        if (*nonblock[k] >= 0) fcntl(*nonblock[k], F_SETFL, O_NONBLOCK);
    }

    GString* res = g_string_new(NULL);
    gchar* frames_before = g_strdup("-");
    if (lfd >= 0) {
        /* Wait for the connection (or the child's end) */
        gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
        while (r.sock < 0 && g_get_monotonic_time() < end && !r.exited) {
            struct pollfd p = { lfd, POLLIN, 0 };
            if (poll(&p, 1, 10) > 0) r.sock = accept4(lfd, NULL, NULL, SOCK_CLOEXEC | SOCK_NONBLOCK);
            else service(&r, 0);
        }
        if (r.sock >= 0) {
            /* The ticket line may hold newlines: the ticket as the helper reads it */
            gchar* ticket = g_strstrip(g_strndup((const gchar*)s->ticket_text->data, s->ticket_text->len));
            gint lines = 4;
            for (const gchar* c = ticket; *c != '\0'; c++) lines += *c == '\n';
            g_free(ticket);
            wait_for(&r, has_lines, GINT_TO_POINTER(lines), 5000);
            guint cut = 0;
            for (gint nl = 0; cut < r.sock_in->len && nl < lines;) nl += r.sock_in->data[cut++] == '\n';
            GByteArray* hs = g_byte_array_new();
            g_byte_array_append(hs, r.sock_in->data, cut);
            g_byte_array_remove_range(r.sock_in, 0, cut);
            gchar* t = escaped(hs);
            g_string_append_printf(res, "handshake %s\n", t);
            g_free(t);
            g_byte_array_unref(hs);
            if (s->close_at_once) {
                close_fd(&r.sock);
            } else {
                g_byte_array_append(r.to_sock, s->reply->data, s->reply->len);
                wait_for(&r, sent_all, NULL, 3000);
                /* What the helper makes of the reply */
                const gchar* rep = (const gchar*)s->reply->data;
                gsize line = 0;
                while (line < s->reply->len && rep[line] != '\n' && rep[line] != '\0') line++;
                gboolean ok = (line == 2 && strncmp(rep, "OK", 2) == 0) || (line == 6 && strncmp(rep, "OK tty", 6) == 0);
                gboolean tty = line == 6;
                if (s->reply_close || !ok) {
                    if (s->reply_close) close_fd(&r.sock);
                } else {
                    if (s->stdin_kind == 2 && tty) {
                        wait_for(&r, raw_mode, NULL, 3000);
                        gsize off = 0;
                        while (off < s->input->len && r.master >= 0 && !r.exited) {
                            ssize_t w = write(r.master, s->input->data + off, MIN(s->input->len - off, 512));
                            if (w > 0) off += (gsize)w;
                            service(&r, 1);
                        }
                        wait_for(&r, got_input, GSIZE_TO_POINTER(s->input->len), 5000);
                        if (s->new_rows > 0) {
                            struct winsize ws = { (unsigned short)s->new_rows, (unsigned short)s->new_cols, 0, 0 };
                            ioctl(r.master, TIOCSWINSZ, &ws);
                            gchar* want = g_strdup_printf("%dx%d", s->new_rows, s->new_cols);
                            wait_for(&r, got_size, want, 3000);
                            g_free(want);
                        }
                    } else if (s->stdin_kind != 2) {
                        wait_for(&r, got_e, NULL, 5000);
                    }
                    g_free(frames_before);
                    frames_before = frames_text(r.sock_in, NULL, NULL, NULL);
                    g_byte_array_append(r.to_sock, s->frames->data, s->frames->len);
                    wait_for(&r, sent_all, NULL, 5000);
                    if (s->close_after) close_fd(&r.sock);
                }
            }
        }
    }
    g_string_append_printf(res, "frames %s\n", frames_before);
    g_free(frames_before);

    if (!wait_for(&r, child_gone, NULL, 10000)) {
        kill(r.pid, SIGKILL);
        waitpid(r.pid, &r.status, 0);
        r.exited = TRUE;
        g_string_append(res, "TIMEOUT\n");
        g_print("TIMEOUT %s round %u\n", side, round);
    }
    /* The pty: what is left */
    for (int k = 0; k < 20 && r.master >= 0; k++) service(&r, 5);
    if (s->stdin_kind == 2 && slave_keep >= 0) {
        struct termios t;
        tcgetattr(slave_keep, &t);
        g_string_append_printf(res, "modes %x %x %x %d\n", (guint)(t.c_lflag & (ICANON | ECHO | ISIG | IEXTEN)),
                               (guint)(t.c_iflag & (ICRNL | IXON | BRKINT)), (guint)(t.c_oflag & OPOST), t.c_cc[VMIN]);
    }
    gchar *o = escaped(r.out), *e = escaped(r.err), *p = escaped(r.pty_out);
    g_string_append_printf(res, "status %d/%d\nstdout %s\nstderr %s\npty %s\n", WIFEXITED(r.status) ? WEXITSTATUS(r.status) : -1,
                           WIFSIGNALED(r.status) ? WTERMSIG(r.status) : 0, o, e, p);
    g_free(o);
    g_free(e);
    g_free(p);
    g_string_append_printf(res, "ticket left %d\n", g_file_test(ticket_path, G_FILE_TEST_EXISTS));
    gchar* lt = s->log ? log_text(log_path) : g_strdup("(off)");
    g_string_append_printf(res, "log %s\n", lt);
    g_free(lt);

    /* Each side listens on a port of its own */
    gchar* port_eq = g_strdup_printf("port=%s:", port_text);
    gchar** parts = g_strsplit(res->str, port_eq, -1);
    gchar* text = g_strjoinv("port=PORT:", parts);
    g_strfreev(parts);
    g_free(port_eq);
    g_string_assign(res, text);
    g_free(text);

    close_fd(&r.sock);
    close_fd(&r.in_fd);
    close_fd(&r.out_fd);
    close_fd(&r.err_fd);
    close_fd(&r.master);
    close_fd(&slave_keep);
    if (lfd >= 0) close(lfd);
    g_chmod(ticket_path, 0600);
    g_remove(ticket_path);
    g_byte_array_unref(r.out);
    g_byte_array_unref(r.err);
    g_byte_array_unref(r.pty_out);
    g_byte_array_unref(r.sock_in);
    g_byte_array_unref(r.to_sock);
    g_byte_array_unref(r.to_in);
    g_ptr_array_unref(argv);
    g_free(port_text);
    g_free(log_path);
    g_free(ticket_path);
    g_free(relay_dir);
    g_free(runtime);
    if (g_getenv("SHOW") != NULL) {
        g_print("time %s %" G_GINT64_FORMAT " ms\n", side, (g_get_monotonic_time() - started) / 1000);
    }
    return g_string_free(res, FALSE);
}

int main(int argc, char** argv) {
    const gchar* side = g_getenv("LOOKIN_SIDE");
    if (side != NULL) return strcmp(side, "c") == 0 ? c_ssh_relay_helper_main(argc, argv) : ssh_relay_helper_main(argc, argv);
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    signal(SIGPIPE, SIG_IGN);
    self_exe = g_file_read_link("/proc/self/exe", NULL);
    tmp_root = g_dir_make_tmp("relay-helper-XXXXXX", NULL);
    gchar* xdg = g_build_filename(tmp_root, "run", NULL);
    g_mkdir(xdg, 0700);
    g_setenv("XDG_RUNTIME_DIR", xdg, TRUE);
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    for (guint round = 0; round < rounds; round++) {
        for (gint k = 0; k < 20; k++) check_is_helper(round);
        Scenario* s = scenario_new();
        gchar* a = run_side(s, "c", round);
        gchar* b = run_side(s, "rust", round);
        if (g_getenv("SHOW") != NULL) g_print("---- round %u\n%s", round, b);
        same("helper", round, a, b);
        g_free(a);
        g_free(b);
        scenario_free(s);
    }
    gchar* rm[] = { (gchar*)"rm", (gchar*)"-rf", tmp_root, NULL };
    g_spawn_sync(NULL, rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

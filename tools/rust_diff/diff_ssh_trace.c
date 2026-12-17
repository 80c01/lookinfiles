/* Differential test of ssh_trace (tools/rust_difftest.sh src/core/ssh_trace.c):
 * the old C (c_ssh_trace_*, built with its own ssh_trace.h where ssh_trace()
 * was a variadic function) and the Rust (ssh_trace_*, ssh_trace() now a
 * static inline wrapper of ssh_trace_text()). The log is set up once per
 * process, so each side of a round runs in a child process with the same
 * random choices: LOOKINFILES_SSH_LOG unset, empty, a new file, a file
 * with lines already, a path that cannot be opened; then 0 to 30
 * operations: set-up (again), enabled, lines (formats, UTF-8, empty, long),
 * ssh_trace_thread() then libssh messages sent to the callback it installs
 * (NULL function or text, repeats from 1 to 5 times, from a second thread
 * too), the session line (host, user, port, proxy set or not), samples
 * (counters at 0, 298, 999, 1099, 1999, G_MAXUINT). The results and the log, its
 * times replaced and its thread addresses by "main" or "other", must be
 * the same.
 *
 * usage (O: a folder holding core/ssh_trace.h of <old>):
 *   EXTRA_CFLAGS="-iquote O" tools/rust_difftest.sh src/core/ssh_trace.c <old> \
 *       tools/rust_diff/diff_ssh_trace.c <rounds> <seed> */
#include "core/ssh_trace.h"

#include <libssh/callbacks.h>
#include <stdarg.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

void c_ssh_trace_setup(void);
void c_ssh_trace_thread(void);
void c_ssh_trace_session(ssh_session session);
gboolean c_ssh_trace_sample(guint* counter);
gboolean c_ssh_trace_enabled(void);
void c_ssh_trace(const gchar* format, ...) G_GNUC_PRINTF(1, 2);

/* The script renames every call of the new header's inline body for the
 * old C: these are the real ones */
void c_g_free(gpointer p);
void c_g_free(gpointer p) {
    g_free(p);
}
gchar* c_g_strdup_vprintf(const gchar* format, va_list args);
gchar* c_g_strdup_vprintf(const gchar* format, va_list args) {
    return g_strdup_vprintf(format, args);
}

static GRand* rnd;
static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static const gchar* texts[] = { "", "plain", "été ☃", "a%sb", "line\nbreak", "x" };

static void line(int side, GString* res) {
    gint k = pick(5);
    const gchar* t = texts[pick(G_N_ELEMENTS(texts))];
    gint n = pick(1000) - 500;
    if (k == 4) {
        GString* big = g_string_new(NULL);
        for (gint i = pick(3000); i > 0; i--) g_string_append_c(big, (gchar)('a' + i % 26));
        if (side == 0) c_ssh_trace("%s", big->str);
        else ssh_trace("%s", big->str);
        g_string_free(big, TRUE);
    } else if (k == 3) {
        if (side == 0) c_ssh_trace("n=%d u=%u x=%lx", n, (guint)n, (gulong)(guint)n);
        else ssh_trace("n=%d u=%u x=%lx", n, (guint)n, (gulong)(guint)n);
    } else {
        if (side == 0) c_ssh_trace("step %s [%d]", t, n);
        else ssh_trace("step %s [%d]", t, n);
    }
    g_string_append(res, " line");
}

static const gchar* functions[] = { NULL, "ssh_connect", "", "ssh_socket_pollcallback" };
static const gchar* messages[] = { NULL, "Socket connecting", "", "packet: read type 94 [len=60,padding=10]", "é" };

typedef struct {
    gint priority, f, m, times;
} Msg;

/* libssh messages through the callback installed for this thread */
static void send_msgs(const Msg* msgs, gint n) {
    ssh_logging_callback cb = ssh_get_log_callback();
    for (gint i = 0; i < n; i++)
        for (gint t = 0; t < msgs[i].times; t++)
            if (cb != NULL) cb(msgs[i].priority, functions[msgs[i].f], messages[msgs[i].m], NULL);
}

typedef struct {
    int side;
    Msg msgs[8];
    gint n;
} ThreadJob;

static gpointer thread_main(gpointer data) {
    ThreadJob* j = data;
    if (j->side == 0) c_ssh_trace_thread();
    else ssh_trace_thread();
    send_msgs(j->msgs, j->n);
    return NULL;
}

static gint pick_msgs(Msg* msgs) {
    gint n = pick(8) + 1;
    for (gint i = 0; i < n; i++) {
        msgs[i] = (Msg){ pick(5), pick(G_N_ELEMENTS(functions)), pick(G_N_ELEMENTS(messages)), pick(5) + 1 };
        if (i > 0 && pick(3) == 0) msgs[i] = msgs[i - 1]; /* the same message again, later */
    }
    return n;
}

static void session(int side, GString* res) {
    ssh_session s = ssh_new();
    if (pick(3) > 0) ssh_options_set(s, SSH_OPTIONS_HOST, pick(2) ? "example.org" : "127.0.0.1");
    if (pick(2)) ssh_options_set(s, SSH_OPTIONS_USER, pick(2) ? "alice" : "bob smith");
    if (pick(2)) {
        unsigned int port = (unsigned int)(pick(2) ? 22 : 2222);
        ssh_options_set(s, SSH_OPTIONS_PORT, &port);
    }
    if (pick(3) == 0) ssh_options_set(s, SSH_OPTIONS_PROXYCOMMAND, "ssh -W %h:%p jump");
    if (side == 0) c_ssh_trace_session(pick(6) == 0 ? NULL : s);
    else ssh_trace_session(pick(6) == 0 ? NULL : s);
    ssh_free(s);
    g_string_append(res, " session");
}

static void run_side(int side, guint32 seed, const gchar* dir, GString* res) {
    rnd = g_rand_new_with_seed(seed);
    gchar* main_thread = g_strdup_printf("%p", (void*)g_thread_self());
    gchar* path = g_build_filename(dir, side == 0 ? "c.log" : "rust.log", NULL);
    gint env = pick(6);
    if (env == 0) g_unsetenv("LOOKINFILES_SSH_LOG");
    else if (env == 1) g_setenv("LOOKINFILES_SSH_LOG", "", TRUE);
    else if (env == 2) g_setenv("LOOKINFILES_SSH_LOG", "/nonexistent-dir/x.log", TRUE);
    else g_setenv("LOOKINFILES_SSH_LOG", path, TRUE);
    if (env == 4) g_file_set_contents(path, "older line\n", -1, NULL);
    gint ops = pick(31);
    gboolean set = FALSE;
    for (gint i = 0; i < ops; i++) {
        gint op = set ? pick(9) : (pick(3) == 0 ? pick(9) : 0);
        switch (op) {
        case 0:
            if (side == 0) c_ssh_trace_setup();
            else ssh_trace_setup();
            set = TRUE;
            if (pick(4) == 0) g_setenv("LOOKINFILES_SSH_LOG", path, TRUE); /* read once only */
            g_string_append(res, " setup");
            break;
        case 1:
            g_string_append_printf(res, " on=%d", side == 0 ? c_ssh_trace_enabled() : ssh_trace_enabled());
            break;
        case 2:
        case 3:
            line(side, res);
            break;
        case 4: {
            Msg msgs[8];
            gint n = pick_msgs(msgs);
            if (side == 0) c_ssh_trace_thread();
            else ssh_trace_thread();
            send_msgs(msgs, n);
            g_string_append(res, " msgs");
            break;
        }
        case 5: {
            ThreadJob j = { .side = side };
            j.n = pick_msgs(j.msgs);
            g_thread_join(g_thread_new("other", thread_main, &j));
            g_string_append(res, " thread");
            break;
        }
        case 6:
            session(side, res);
            break;
        default: {
            static const guint starts[] = { 0, 298, 999, 1099, 1999, G_MAXUINT };
            guint counter = starts[pick(G_N_ELEMENTS(starts))];
            g_string_append(res, " sample=");
            for (gint k = pick(4) + 1; k > 0; k--)
                g_string_append_printf(res, "%d", side == 0 ? c_ssh_trace_sample(&counter) : ssh_trace_sample(&counter));
            g_string_append_printf(res, ",%u", counter);
            break;
        }
        }
    }
    /* The log, times and thread addresses replaced */
    gchar* log = NULL;
    if (g_file_get_contents(path, &log, NULL, NULL)) {
        GRegex* re = g_regex_new("^[0-9]{2}:[0-9]{2}:[0-9]{2}\\.[0-9]{6} \\[(0x[0-9a-f]+)\\] ", G_REGEX_MULTILINE, 0, NULL);
        GMatchInfo* m = NULL;
        GString* out = g_string_new(NULL);
        gint last = 0;
        g_regex_match(re, log, 0, &m);
        while (g_match_info_matches(m)) {
            gint s, e, ts, te;
            g_match_info_fetch_pos(m, 0, &s, &e);
            g_match_info_fetch_pos(m, 1, &ts, &te);
            g_string_append_len(out, log + last, s - last);
            gchar* t = g_strndup(log + ts, (gsize)(te - ts));
            /* Freed GThreads are reused by the allocator: only the main
             * thread is told apart */
            g_string_append(out, strcmp(t, main_thread) == 0 ? "T M " : "T O ");
            g_free(t);
            last = e;
            g_match_info_next(m, NULL);
        }
        g_string_append(out, log + last);
        g_string_append_printf(res, "\nLOG:\n%s", out->str);
        g_string_free(out, TRUE);
        g_match_info_free(m);
        g_regex_unref(re);
        g_free(log);
    } else {
        g_string_append(res, "\nno log");
    }
    g_free(path);
    g_free(main_thread);
    g_rand_free(rnd);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    GRand* r = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gchar* tmp = g_dir_make_tmp("diff-ssh-trace-XXXXXX", NULL);
    guint differences = 0;
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    for (guint round = 0; round < rounds; round++) {
        guint32 seed = g_rand_int(r);
        gchar* dir = g_strdup_printf("%s/%u", tmp, round);
        g_mkdir_with_parents(dir, 0700);
        gchar* res[2];
        for (int side = 0; side < 2; side++) {
            gchar* out = g_strdup_printf("%s/side%d.txt", dir, side);
            pid_t pid = fork();
            if (pid == 0) {
                GString* res1 = g_string_new(NULL);
                run_side(side, seed, dir, res1);
                g_file_set_contents(out, res1->str, -1, NULL);
                _exit(0);
            }
            int status = 0;
            waitpid(pid, &status, 0);
            if (!g_file_get_contents(out, &res[side], NULL, NULL))
                res[side] = g_strdup_printf("child failed (status %d)", status);
            g_free(out);
        }
        if (verbose) g_print("%u:%s\n", round, res[0]);
        if (strcmp(res[0], res[1]) != 0) {
            differences++;
            g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, res[0], res[1]);
        }
        g_free(res[0]);
        g_free(res[1]);
        g_free(dir);
    }
    const gchar* rm_argv[] = { "rm", "-rf", tmp, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_print("%u rounds, %u comparisons, %u differences\n", rounds, rounds, differences);
    g_free(tmp);
    g_rand_free(r);
    return differences == 0 ? 0 : 1;
}

/* Differential test of profile (tools/rust_difftest.sh src/core/profile.c):
 * the old C (c_profile_*, built with its own profile.h, where profile_done()
 * and profile_log() were variadic functions) and the Rust (profile_*, its
 * variadic two now static inline in profile.h) run the same random
 * operations, each side in a child process of its own (the probe is set up
 * once per process) with stderr sent to a file.
 *
 * The clock, the CPU time, /proc/self/status, /proc/self/task and its stat
 * files, sysconf(_SC_CLK_TCK), getpid(), mallinfo2() and
 * g_timeout_add_seconds() are replaced (-Wl,--wrap) by made-up ones drawn
 * for the round, the same for both sides: the lines written (file or
 * stderr) and every result are compared.
 *
 * Operations: the set-up (NULL, "", "1", "-", a file, a file that cannot
 * be made, LOOKIN_PROFILE set or not; a second set-up ignored), marks (NULL
 * label too), the end of the start-up (twice), timed operations and
 * free-form lines with printf formats, frames (negative, slow, huge,
 * painted or not, phases NULL, negative or huge), sample and report lines,
 * enabled(), start(), memory(), cpu_us(), parse_status() on made-up texts,
 * thread_group() with small buffers, profile_ms() of edge values with 0 to
 * 5 decimals, frame_stats_add() on a local counter.
 *
 * usage (O: a folder holding core/profile.h of <old>):
 *   EXTRA_CFLAGS="-iquote O" EXTRA_LDFLAGS="-Wl,--wrap=g_get_monotonic_time,--wrap=getrusage,--wrap=g_file_get_contents,--wrap=g_dir_open,--wrap=g_dir_read_name,--wrap=g_dir_close,--wrap=sysconf,--wrap=getpid,--wrap=mallinfo2,--wrap=g_timeout_add_seconds" \
 *   tools/rust_difftest.sh src/core/profile.c <old> tools/rust_diff/diff_profile.c <rounds> <seed> */
#include "core/profile.h"

#include <fcntl.h>
#include <glib/gstdio.h>
#include <malloc.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>

void c_profile_init(void);
void c_profile_init_file(const gchar* dest);
gboolean c_profile_enabled(void);
void c_profile_mark(const gchar* label);
void c_profile_startup_done(void);
gint64 c_profile_start(void);
void c_profile_done(gint64 start_us, const gchar* format, ...) G_GNUC_PRINTF(2, 3);
void c_profile_log(const gchar* format, ...) G_GNUC_PRINTF(1, 2);
void c_profile_frame(gint64 duration_us, gboolean painted, const ProfileFramePhases* phases);
void c_profile_sample(void);
gchar* c_profile_thread_group(const gchar* comm, gboolean is_main, gchar* out, gsize size);
gchar* c_profile_ms(gchar* buf, gint64 us, guint decimals);
void c_profile_report(void);
void c_profile_frame_stats_add(ProfileFrameStats* stats, gint64 duration_us, gboolean painted);
gboolean c_profile_parse_status(const gchar* text, gint64* rss_kb, gint64* peak_kb);
gboolean c_profile_memory(gint64* rss_kb, gint64* peak_kb);
gint64 c_profile_cpu_us(void);

/* ------------------------------------------------------------------------- */
/* The made-up world of the round                                           */
/* ------------------------------------------------------------------------- */

static guint64 clock_calls, cpu_calls;
static gchar* status_text;   /* NULL: cannot be read */
static gboolean task_dir_ok;
static GPtrArray* task_ids;  /* gchar* */
static GPtrArray* task_stats; /* gchar*, NULL: cannot be read */
static glong clk_tck;
static gint fake_pid;
static struct mallinfo2 fake_malloc;
static GString* calls;       /* the calls of the world, compared too */

gint64 __wrap_g_get_monotonic_time(void);
gint64 __wrap_g_get_monotonic_time(void) {
    clock_calls++;
    return 5000000 + (gint64)clock_calls * 16700 + (gint64)((clock_calls * clock_calls * 37) % 99991);
}

int __wrap_getrusage(int who, struct rusage* ru);
int __wrap_getrusage(int who, struct rusage* ru) {
    (void)who;
    cpu_calls++;
    memset(ru, 0, sizeof *ru);
    if (cpu_calls % 7 == 6) return -1;
    ru->ru_utime.tv_sec = (time_t)(cpu_calls * 3);
    ru->ru_utime.tv_usec = (suseconds_t)((cpu_calls * 123457) % 1000000);
    ru->ru_stime.tv_sec = (time_t)cpu_calls;
    ru->ru_stime.tv_usec = (suseconds_t)((cpu_calls * 98765) % 1000000);
    return 0;
}

gboolean __real_g_file_get_contents(const gchar* filename, gchar** contents, gsize* length, GError** error);
gboolean __wrap_g_file_get_contents(const gchar* filename, gchar** contents, gsize* length, GError** error);
gboolean __wrap_g_file_get_contents(const gchar* filename, gchar** contents, gsize* length, GError** error) {
    const gchar* text = NULL;
    gboolean ours = FALSE;
    if (strcmp(filename, "/proc/self/status") == 0) {
        ours = TRUE;
        text = status_text;
    } else if (g_str_has_prefix(filename, "/proc/self/task/")) {
        ours = TRUE;
        for (guint i = 0; i < task_ids->len; i++) {
            gchar* p = g_strdup_printf("/proc/self/task/%s/stat", (gchar*)task_ids->pdata[i]);
            if (strcmp(p, filename) == 0) text = task_stats->pdata[i];
            g_free(p);
        }
    }
    if (!ours) return __real_g_file_get_contents(filename, contents, length, error);
    g_string_append_printf(calls, " read(%s)", filename);
    if (text == NULL) {
        g_set_error_literal(error, G_FILE_ERROR, G_FILE_ERROR_NOENT, "missing");
        return FALSE;
    }
    *contents = g_strdup(text);
    if (length != NULL) *length = strlen(text);
    return TRUE;
}

static guint dir_at;
static gint dir_token;

GDir* __real_g_dir_open(const gchar* path, guint flags, GError** error);
GDir* __wrap_g_dir_open(const gchar* path, guint flags, GError** error);
GDir* __wrap_g_dir_open(const gchar* path, guint flags, GError** error) {
    if (strcmp(path, "/proc/self/task") != 0) return __real_g_dir_open(path, flags, error);
    g_string_append(calls, " opendir");
    if (!task_dir_ok) return NULL;
    dir_at = 0;
    return (GDir*)&dir_token;
}

const gchar* __real_g_dir_read_name(GDir* dir);
const gchar* __wrap_g_dir_read_name(GDir* dir);
const gchar* __wrap_g_dir_read_name(GDir* dir) {
    if (dir != (GDir*)&dir_token) return __real_g_dir_read_name(dir);
    return dir_at < task_ids->len ? task_ids->pdata[dir_at++] : NULL;
}

void __real_g_dir_close(GDir* dir);
void __wrap_g_dir_close(GDir* dir);
void __wrap_g_dir_close(GDir* dir) {
    if (dir != (GDir*)&dir_token) __real_g_dir_close(dir);
    else g_string_append(calls, " closedir");
}

long __real_sysconf(int name);
long __wrap_sysconf(int name);
long __wrap_sysconf(int name) {
    return name == _SC_CLK_TCK ? clk_tck : __real_sysconf(name);
}

pid_t __wrap_getpid(void);
pid_t __wrap_getpid(void) {
    return fake_pid;
}

struct mallinfo2 __wrap_mallinfo2(void);
struct mallinfo2 __wrap_mallinfo2(void) {
    return fake_malloc;
}

guint __wrap_g_timeout_add_seconds(guint interval, GSourceFunc function, gpointer data);
guint __wrap_g_timeout_add_seconds(guint interval, GSourceFunc function, gpointer data) {
    (void)function;
    g_string_append_printf(calls, " timeout(%u,%p)", interval, data);
    return 1;
}

/* ------------------------------------------------------------------------- */
/* The round                                                                 */
/* ------------------------------------------------------------------------- */

static GRand* rnd;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static const gchar* const COMMS[] = { "lookinfiles", "pool-12", "pool-3", "gmain", "llvmpipe-0", "llvmpipe-15", "a b (c)",
                                      "123", "x)y", "", "gdbus", "été-9", "dconf worker",
                                      "gst-1", "pw-data-loop", "threaded-ml", "VizCompositorTh", "z9a" };

static void make_world(void) {
    static const gchar* const STATUS[] = {
        "Name:\tx\nVmHWM:\t  2048 kB\nVmRSS:\t  1024 kB\nThreads:\t7\n",
        "VmRSS: 5000 kB\n",
        "VmHWM:\t99 kB\nThreads:\t-3\n",
        "VmRSSx: 1\nVmRSS:\n",
        "",
        "Threads:\t12\nVmRSS:\t18446744073709551615 kB\nVmHWM:\tx\n",
        "xVmRSS: 3\nVmRSS 4\n VmRSS: 5\nVmRSS:\t6",
    };
    status_text = pick(8) == 0 ? NULL : g_strdup(STATUS[pick(G_N_ELEMENTS(STATUS))]);
    task_dir_ok = pick(8) != 0;
    task_ids = g_ptr_array_new_with_free_func(g_free);
    task_stats = g_ptr_array_new_with_free_func(g_free);
    fake_pid = 4242;
    for (gint n = pick(4) == 0 ? 10 + pick(25) : pick(12); n > 0; n--) {
        g_ptr_array_add(task_ids, g_strdup_printf("%d", pick(3) == 0 ? fake_pid : 4243 + pick(30)));
        if (pick(10) == 0) {
            g_ptr_array_add(task_stats, NULL);
            continue;
        }
        GString* s = g_string_new(NULL);
        if (pick(15) == 0) {
            g_string_append(s, pick(2) ? "4242 no parens" : ")(");
        } else {
            g_string_append_printf(s, "4243 (%s) S", COMMS[pick(G_N_ELEMENTS(COMMS))]);
            gint fields = pick(10) == 0 ? pick(14) : 40;
            for (gint k = 1; k < fields; k++) {
                if (k == 12 || k == 13) {
                    g_string_append_printf(s, " %d", pick(6) == 0 ? -pick(100) : pick(100000));
                } else {
                    g_string_append_printf(s, "%s%d", pick(30) == 0 ? "  " : " ", pick(1000));
                }
            }
        }
        if (pick(2)) g_string_append_c(s, '\n');
        g_ptr_array_add(task_stats, g_string_free(s, FALSE));
    }
    static const glong TICKS[] = { 100, 100, 1000, 0, -1, 1 };
    clk_tck = TICKS[pick(G_N_ELEMENTS(TICKS))];
    fake_malloc.uordblks = (size_t)pick(1 << 30) * (size_t)pick(64);
    fake_malloc.hblkhd = (size_t)pick(1 << 30);
    fake_malloc.fordblks = (size_t)pick(1 << 20) << pick(12);
}

typedef struct {
    int op;
    gint64 a;
    gint64 b;
    gint c;
    gint64 phases[3];
    int has_phases;
    int k; /* a choice */
} Op;

enum { OP_MARK, OP_STARTUP, OP_DONE, OP_LOG, OP_FRAME, OP_SAMPLE, OP_REPORT, OP_ENABLED, OP_START, OP_MEMORY,
       OP_CPU, OP_PARSE, OP_GROUP, OP_MS, OP_STATS, N_OPS };

static gint64 random_us(void) {
    static const gint64 EDGE[] = { 0, 1, -1, 499, 500, 501, 16667, 16668, 999999, -16668, G_MAXINT64, G_MININT64,
                                   G_MININT64 + 1, 12345678901234, -4999 };
    if (pick(3) == 0) return EDGE[pick(G_N_ELEMENTS(EDGE))];
    return (gint64)g_rand_int_range(rnd, -100000, 2000000);
}

static Op* make_ops(gint n) {
    Op* ops = g_new0(Op, n);
    for (gint i = 0; i < n; i++) {
        Op* o = &ops[i];
        o->op = pick(N_OPS);
        o->a = random_us();
        o->b = random_us();
        o->c = pick(7);
        o->k = pick(1000);
        o->has_phases = pick(3);
        for (int p = 0; p < 3; p++) o->phases[p] = pick(4) == 0 ? -1 : random_us();
    }
    return ops;
}

static void run_side(int side, int how, int second, const Op* ops, gint n, const gchar* file, GString* res) {
    static const gchar* const LABELS[] = { "window shown", "", "été ☃", "a %s b", NULL };
    static const gchar* const STATUSES[] = { "VmRSS:\t10 kB\nVmHWM:\t20 kB\n", "VmHWM: 7\n", "", NULL, "VmRSS:-4\n",
                                             "VmRSS:  +12 kB" };
    void (*init_file)(const gchar*) = side == 0 ? c_profile_init_file : profile_init_file;
    void (*init)(void) = side == 0 ? c_profile_init : profile_init;
    switch (how) {
    case 0: init_file(NULL); break;
    case 1: init_file(""); break;
    case 2: init_file("1"); break;
    case 3: init_file("-"); break;
    case 4: init_file(file); break;
    case 5: init_file("/nonexistent-diff-profile/x"); break;
    case 6: g_setenv("LOOKIN_PROFILE", file, TRUE); init(); break;
    default: g_unsetenv("LOOKIN_PROFILE"); init(); break;
    }
    if (second) init_file("1"); /* ignored */
    for (gint i = 0; i < n; i++) {
        const Op* o = &ops[i];
        g_string_append_printf(res, "\n%d:", o->op);
        switch (o->op) {
        case OP_MARK: (side ? profile_mark : c_profile_mark)(LABELS[o->k % G_N_ELEMENTS(LABELS)]); break;
        case OP_STARTUP: (side ? profile_startup_done : c_profile_startup_done)(); break;
        case OP_DONE: {
            gint64 start = o->k % 3 == 0 ? 0 : (side ? profile_start : c_profile_start)();
            if (o->k % 2)
                side ? profile_done(start, "op %s %d %%", "x", o->c) : c_profile_done(start, "op %s %d %%", "x", o->c);
            else
                side ? profile_done(start, "%s", "plain") : c_profile_done(start, "%s", "plain");
            break;
        }
        case OP_LOG:
            side ? profile_log("free %d line %s", o->c, "été") : c_profile_log("free %d line %s", o->c, "été");
            break;
        case OP_FRAME: {
            ProfileFramePhases ph = { o->phases[0], o->phases[1], o->phases[2] };
            (side ? profile_frame : c_profile_frame)(o->a, o->k % 4 != 0, o->has_phases ? &ph : NULL);
            break;
        }
        case OP_SAMPLE: (side ? profile_sample : c_profile_sample)(); break;
        case OP_REPORT: (side ? profile_report : c_profile_report)(); break;
        case OP_ENABLED: g_string_append_printf(res, " %d", (side ? profile_enabled : c_profile_enabled)()); break;
        case OP_START: g_string_append_printf(res, " %d", (side ? profile_start : c_profile_start)() != 0); break;
        case OP_MEMORY: {
            gint64 rss = 77, peak = 77;
            gboolean ok = (side ? profile_memory : c_profile_memory)(&rss, &peak);
            g_string_append_printf(res, " %d %" G_GINT64_FORMAT " %" G_GINT64_FORMAT, ok, rss, peak);
            break;
        }
        case OP_CPU: g_string_append_printf(res, " %" G_GINT64_FORMAT, (side ? profile_cpu_us : c_profile_cpu_us)()); break;
        case OP_PARSE: {
            gint64 rss = 77, peak = 77;
            gboolean ok = (side ? profile_parse_status : c_profile_parse_status)(STATUSES[o->k % G_N_ELEMENTS(STATUSES)],
                                                                                  &rss, &peak);
            g_string_append_printf(res, " %d %" G_GINT64_FORMAT " %" G_GINT64_FORMAT, ok, rss, peak);
            break;
        }
        case OP_GROUP: {
            gchar buf[80];
            memset(buf, 'Z', sizeof buf);
            gsize size = (gsize)(1 + o->k % 70);
            const gchar* comm = o->k % 17 == 0 ? NULL : COMMS[o->k % G_N_ELEMENTS(COMMS)];
            gchar* r = (side ? profile_thread_group : c_profile_thread_group)(comm, o->k % 5 == 0, buf, size);
            g_string_append_printf(res, " %d %.80s", r == buf, buf);
            break;
        }
        case OP_MS: {
            gchar buf[PROFILE_MS_LEN];
            gchar* r = (side ? profile_ms : c_profile_ms)(buf, o->a, (guint)o->c);
            g_string_append_printf(res, " %d %s", r == buf, buf);
            break;
        }
        case OP_STATS: {
            ProfileFrameStats st = { (guint)o->k, (guint)o->c, 3, o->b, o->k % 2 ? o->b : G_MININT64 };
            (side ? profile_frame_stats_add : c_profile_frame_stats_add)(&st, o->a, o->k % 3 != 0);
            g_string_append_printf(res, " %u %u %u %" G_GINT64_FORMAT " %" G_GINT64_FORMAT, st.count, st.unpainted,
                                   st.slow, st.total_us, st.worst_us);
            break;
        }
        }
    }
    g_string_append_printf(res, "\nclock=%" G_GUINT64_FORMAT " cpu=%" G_GUINT64_FORMAT " calls=%s", clock_calls,
                           cpu_calls, calls->str);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    guint seed = (guint)atoi(argv[2]);
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    gchar* dir = g_dir_make_tmp("diff_profile_XXXXXX", NULL);
    guint differences = 0;
    for (guint round = 0; round < rounds; round++) {
        gchar* outs[2];
        for (int side = 0; side < 2; side++) {
            gchar* res_path = g_strdup_printf("%s/res%d", dir, side);
            gchar* file = g_strdup_printf("%s/out%d", dir, side);
            gchar* err = g_strdup_printf("%s/err%d", dir, side);
            g_unlink(file);
            fflush(stdout);
            pid_t pid = fork();
            if (pid == 0) {
                rnd = g_rand_new_with_seed(seed * 7919u + round); /* the same draws on both sides */
                calls = g_string_new(NULL);
                make_world();
                int how = pick(8), second = pick(4) == 0;
                gint n = pick(25);
                Op* ops = make_ops(n);
                int fd = open(err, O_WRONLY | O_CREAT | O_TRUNC, 0600);
                dup2(fd, 2);
                close(fd);
                GString* res = g_string_new(NULL);
                g_string_append_printf(res, "how=%d second=%d", how, second);
                run_side(side, how, second, ops, n, file, res);
                g_file_set_contents(res_path, res->str, -1, NULL);
                _exit(0);
            }
            int status = 0;
            waitpid(pid, &status, 0);
            GString* all = g_string_new(NULL);
            if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) g_string_append_printf(all, "child died %d\n", status);
            const gchar* parts[] = { res_path, file, err };
            for (int k = 0; k < 3; k++) {
                gchar* text = NULL;
                if (!g_file_get_contents(parts[k], &text, NULL, NULL)) text = g_strdup("(none)");
                g_string_append_printf(all, "\n--- %s\n%s", k == 0 ? "results" : k == 1 ? "file" : "stderr", text);
                g_free(text);
            }
            outs[side] = g_string_free(all, FALSE);
            g_unlink(res_path);
            g_unlink(file);
            g_unlink(err);
            g_free(res_path);
            g_free(file);
            g_free(err);
        }
        /* the file names differ: out0 / out1 */
        gchar* norm = g_strdup(outs[1]);
        for (gchar* p = norm; (p = strstr(p, "/out1")) != NULL; p += 5) p[4] = '0';
        if (verbose) g_print("%u:%s\n", round, outs[0]);
        if (strcmp(outs[0], norm) != 0) {
            differences++;
            g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, outs[0], norm);
        }
        g_free(norm);
        g_free(outs[0]);
        g_free(outs[1]);
    }
    g_rmdir(dir);
    g_free(dir);
    g_print("%u rounds, %u comparisons, %u differences\n", rounds, rounds, differences);
    return differences == 0 ? 0 : 1;
}

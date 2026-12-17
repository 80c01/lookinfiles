/* Differential test of sysstat_host (tools/rust_difftest.sh src/core/sysstat_host.c),
 * the Linux side: the old C (c_sysstat_host_*) and the Rust
 * (sysstat_host_*) read the same made-up /proc files. The test replaces
 * g_file_get_contents() for /proc/stat, meminfo, loadavg, uptime, net/dev,
 * diskstats and sys/kernel/osrelease (missing, empty, the right shapes,
 * damaged) and g_get_os_info() (a name or NULL) for both sides, then
 * compares every function's results.
 *
 * usage: EXTRA_LDFLAGS="-Wl,--wrap=g_file_get_contents,--wrap=g_get_os_info"
 *        tools/rust_difftest.sh src/core/sysstat_host.c <old> tools/rust_diff/diff_sysstat_host.c <rounds> <seed> */
#include "core/sysstat_host.h"

#include <string.h>

gboolean c_sysstat_host_available(void);
gboolean c_sysstat_host_has_load(void);
gboolean c_sysstat_host_has_proc_state(void);
SysSample* c_sysstat_host_sample(SysSampleFlags flags);
gboolean c_sysstat_host_cpu(SysCpuTimes* all, guint* ncpu);
gboolean c_sysstat_host_mem(SysMemInfo* mem);
gboolean c_sysstat_host_load(gdouble load[3]);
gchar* c_sysstat_host_os(void);

typedef struct {
    gboolean (*available)(void);
    gboolean (*has_load)(void);
    gboolean (*has_proc_state)(void);
    SysSample* (*sample)(SysSampleFlags);
    gboolean (*cpu)(SysCpuTimes*, guint*);
    gboolean (*mem)(SysMemInfo*);
    gboolean (*load)(gdouble[3]);
    gchar* (*os)(void);
} Api;

static const Api apis[2] = {
    { c_sysstat_host_available, c_sysstat_host_has_load, c_sysstat_host_has_proc_state, c_sysstat_host_sample,
      c_sysstat_host_cpu, c_sysstat_host_mem, c_sysstat_host_load, c_sysstat_host_os },
    { sysstat_host_available, sysstat_host_has_load, sysstat_host_has_proc_state, sysstat_host_sample,
      sysstat_host_cpu, sysstat_host_mem, sysstat_host_load, sysstat_host_os },
};

/* ------------------------------------------------------------------------- */
/* The made-up files                                                         */
/* ------------------------------------------------------------------------- */

static const gchar* const NAMES[] = { "stat", "meminfo", "loadavg", "uptime", "net/dev", "diskstats",
                                      "sys/kernel/osrelease" };
#define N_FILES G_N_ELEMENTS(NAMES)
static gchar* files[N_FILES]; /* NULL: missing */
static gchar* os_name;        /* g_get_os_info(): NULL or a name */
static guint reads;           /* made-up files given */

gboolean __real_g_file_get_contents(const gchar* filename, gchar** contents, gsize* length, GError** error);
gboolean __wrap_g_file_get_contents(const gchar* filename, gchar** contents, gsize* length, GError** error);
gboolean __wrap_g_file_get_contents(const gchar* filename, gchar** contents, gsize* length, GError** error) {
    if (g_str_has_prefix(filename, "/proc/")) {
        for (guint i = 0; i < N_FILES; i++) {
            if (strcmp(filename + 6, NAMES[i]) != 0) continue;
            reads++;
            if (files[i] == NULL) {
                g_set_error_literal(error, G_FILE_ERROR, G_FILE_ERROR_NOENT, "missing");
                return FALSE;
            }
            *contents = g_strdup(files[i]);
            if (length != NULL) *length = strlen(files[i]);
            return TRUE;
        }
    }
    return __real_g_file_get_contents(filename, contents, length, error);
}

gchar* __wrap_g_get_os_info(const gchar* key);
gchar* __wrap_g_get_os_info(const gchar* key) {
    return g_strcmp0(key, G_OS_INFO_KEY_NAME) == 0 && os_name != NULL ? g_strdup(os_name) : NULL;
}

static GRand* rnd;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static const gchar* const NUMS[] = { "0", "7", "123", "4096", "99999999", "18446744073709551615", "-3", "", "x" };

static gchar* number_text(gint n) {
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < n; i++) {
        if (pick(4)) {
            g_string_append_printf(s, " %u", (guint)pick(2000000000));
        } else {
            g_string_append_printf(s, " %s", NUMS[pick(G_N_ELEMENTS(NUMS))]);
        }
    }
    return g_string_free(s, FALSE);
}

static gchar* make_file(guint i) {
    if (pick(100) < 8) return NULL;
    if (pick(100) < 5) return g_strdup("");
    GString* s = g_string_new(NULL);
    switch (i) {
    case 0: { /* stat */
        if (pick(10)) {
            gchar* n = number_text(pick(10) ? 10 : pick(12));
            g_string_append_printf(s, "cpu %s\n", n);
            g_free(n);
        }
        for (gint c = pick(6); c > 0; c--) {
            gchar* n = number_text(10);
            g_string_append_printf(s, "cpu%d%s\n", pick(8), n);
            g_free(n);
        }
        g_string_append(s, "intr 5 6\nctxt 9\n");
        break;
    }
    case 1: { /* meminfo */
        static const gchar* const K[] = { "MemTotal", "MemFree", "MemAvailable", "Buffers", "Cached", "SReclaimable",
                                          "SwapTotal", "SwapFree", "Shmem" };
        for (gint k = pick(10); k > 0; k--)
            g_string_append_printf(s, "%s:%*s%s kB\n", K[pick(G_N_ELEMENTS(K))], pick(9), "",
                                   pick(3) ? "123456" : NUMS[pick(G_N_ELEMENTS(NUMS))]);
        break;
    }
    case 2: { /* loadavg */
        static const gchar* const L[] = { "0.52", "1.00", "12.25", "x", "", "-1", "inf", "1e2" };
        for (int k = 0; k < 3; k++) g_string_append_printf(s, "%s%s", k ? " " : "", pick(3) ? "0.52" : L[pick(8)]);
        g_string_append_printf(s, " %d/%d 4242\n", pick(9), pick(900));
        break;
    }
    case 3:
        g_string_append(s, pick(2) ? "1234.56 999.00\n" : "x");
        break;
    case 4: { /* net/dev */
        g_string_append(s, "Inter-|   Receive\n face |bytes\n");
        for (gint k = pick(3); k > 0; k--) {
            gchar* n = number_text(16);
            g_string_append_printf(s, "  %s:%s\n", pick(4) ? "eth0" : "lo", n);
            g_free(n);
        }
        break;
    }
    case 5: { /* diskstats */
        for (gint k = pick(3); k > 0; k--) {
            gchar* n = number_text(17);
            g_string_append_printf(s, "   8   0 %s%s\n", pick(3) ? "sda" : "loop0", n);
            g_free(n);
        }
        break;
    }
    default: { /* osrelease */
        static const gchar* const R[] = { "6.8.0-45-generic\n", "  5.15.0  \n", "\v6.1\v", "\n", " \t", "x\ny\n",
                                          "6.9\f", "\r6.10\r\n" };
        g_string_append(s, R[pick(G_N_ELEMENTS(R))]);
        break;
    }
    }
    return g_string_free(s, FALSE);
}

/* ------------------------------------------------------------------------- */
/* A round                                                                   */
/* ------------------------------------------------------------------------- */

static void log_double(GString* s, gdouble d) {
    g_string_append_printf(s, " %.17g", d);
}

static void run_side(const Api* api, GString* s) {
    reads = 0;
    g_string_append_printf(s, " avail=%d load?=%d state?=%d", api->available(), api->has_load(),
                           api->has_proc_state());
    SysCpuTimes all;
    memset(&all, 0x77, sizeof all);
    guint ncpu = 777;
    gboolean cpu_ok = api->cpu(&all, &ncpu); /* before the reading of all and ncpu */
    g_string_append_printf(s, " cpu=%d %u [%" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT
                              " %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT
                              " %" G_GUINT64_FORMAT "]",
                           cpu_ok, ncpu, all.user, all.nice, all.system, all.idle, all.iowait, all.irq,
                           all.softirq, all.steal);
    SysMemInfo m;
    memset(&m, 0x77, sizeof m);
    gboolean mem_ok = api->mem(&m);
    g_string_append_printf(s, " mem=%d %" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT
                              ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT,
                           mem_ok, m.total, m.available, m.free, m.buffers, m.cached, m.swap_total, m.swap_free);
    gdouble load[3] = { -9, -9, -9 };
    g_string_append_printf(s, " load=%d", api->load(load));
    for (int i = 0; i < 3; i++) log_double(s, load[i]);
    gchar* os = api->os();
    gchar* e = os != NULL ? g_strescape(os, NULL) : NULL;
    g_string_append_printf(s, " os=%s", e != NULL ? e : "NULL");
    g_free(e);
    g_free(os);
    /* The snapshot (sysstat_sample(), the same code on both sides now):
     * without processes or mounts, which are the real ones */
    SysSample* x = api->sample(0);
    g_string_append_printf(s, " sample cpus=%u mem=%" G_GUINT64_FORMAT " tasks=%u/%u", x->cpu->len, x->mem.total,
                           x->tasks_running, x->tasks_total);
    log_double(s, x->uptime);
    log_double(s, x->load[0]);
    g_string_append_printf(s, " net=%u procs=%p mounts=%p", x->net->len, (void*)x->procs, (void*)x->mounts);
    sysstat_sample_free(x);
    g_string_append_printf(s, " reads=%u", reads);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    guint64 differences = 0;
    for (guint round = 0; round < rounds; round++) {
        for (guint i = 0; i < N_FILES; i++) {
            g_free(files[i]);
            files[i] = make_file(i);
        }
        g_free(os_name);
        static const gchar* const OS[] = { "Ubuntu", "", "Debian GNU/Linux", "Arch\nLinux" };
        os_name = pick(4) ? g_strdup(OS[pick(G_N_ELEMENTS(OS))]) : NULL;
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            run_side(&apis[side], res[side]);
        }
        if (verbose) g_print("%u:%s\n", round, res[0]->str);
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, res[0]->str, res[1]->str);
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
    }
    g_print("%u rounds, %u comparisons, %" G_GUINT64_FORMAT " differences\n", rounds, rounds, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

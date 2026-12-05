/* Differential test of sysstat (tools/rust_difftest.sh src/core/sysstat.c):
 * the old C (c_sysstat_*) and the Rust (sysstat_*) on the same inputs.
 * Each round makes random /proc texts (the right shapes, then numbers
 * huge, negative, signed, empty, fields missing or extra, blanks and tabs,
 * bytes inserted or cut, lines shuffled, escapes in mounts, parentheses
 * and spaces in process names) and compares every parser's results; makes
 * a fake /proc root (files missing, empty, a folder for a file, process
 * folders with good and bad stat files, names not all digits) and compares
 * sysstat_available(), sysstat_read_procs() and sysstat_sample() with each
 * flag set; then the rates between two samples of it (times and counters
 * going up, down, equal; CPUs, interfaces, disks and processes appearing or
 * leaving; a NULL previous sample). Once per run: the real /proc (process
 * owners and names of the processes both saw, the whole disks of
 * /sys/block, the mounts and their total sizes) and the page size.
 *
 * usage: run <rounds> <seed> */
#include "core/sysstat.h"

#include <glib/gstdio.h>
#include <string.h>
#include <unistd.h>

gboolean c_sysstat_parse_cpu(const gchar*, GArray*);
gdouble c_sysstat_cpu_percent(const SysCpuTimes*, const SysCpuTimes*);
guint64 c_sysstat_cpu_elapsed(const SysCpuTimes*, const SysCpuTimes*);
gboolean c_sysstat_parse_meminfo(const gchar*, SysMemInfo*);
guint64 c_sysstat_mem_used(const SysMemInfo*);
gboolean c_sysstat_parse_loadavg(const gchar*, gdouble[3], guint*, guint*);
GPtrArray* c_sysstat_parse_netdev(const gchar*);
GPtrArray* c_sysstat_parse_diskstats(const gchar*, gboolean (*)(const gchar*, gpointer), gpointer);
GPtrArray* c_sysstat_parse_mounts(const gchar*);
gboolean c_sysstat_mount_fill(SysMount*);
gboolean c_sysstat_parse_pid_stat(const gchar*, SysProc*);
GPtrArray* c_sysstat_read_procs(const gchar*);
void c_sysstat_proc_free(gpointer);
void c_sysstat_mount_free(gpointer);
gboolean c_sysstat_available(const gchar*);
SysSample* c_sysstat_sample(const gchar*, SysSampleFlags);
void c_sysstat_sample_rates(SysSample*, const SysSample*);
void c_sysstat_sample_free(SysSample*);
guint64 c_sysstat_page_size(void);

typedef struct {
    gboolean (*parse_cpu)(const gchar*, GArray*);
    gdouble (*cpu_percent)(const SysCpuTimes*, const SysCpuTimes*);
    guint64 (*cpu_elapsed)(const SysCpuTimes*, const SysCpuTimes*);
    gboolean (*parse_meminfo)(const gchar*, SysMemInfo*);
    guint64 (*mem_used)(const SysMemInfo*);
    gboolean (*parse_loadavg)(const gchar*, gdouble[3], guint*, guint*);
    GPtrArray* (*parse_netdev)(const gchar*);
    GPtrArray* (*parse_diskstats)(const gchar*, gboolean (*)(const gchar*, gpointer), gpointer);
    GPtrArray* (*parse_mounts)(const gchar*);
    gboolean (*mount_fill)(SysMount*);
    gboolean (*parse_pid_stat)(const gchar*, SysProc*);
    GPtrArray* (*read_procs)(const gchar*);
    void (*proc_free)(gpointer);
    void (*mount_free)(gpointer);
    gboolean (*available)(const gchar*);
    SysSample* (*sample)(const gchar*, SysSampleFlags);
    void (*sample_rates)(SysSample*, const SysSample*);
    void (*sample_free)(SysSample*);
    guint64 (*page_size)(void);
} Api;

static const Api apis[2] = {
    { c_sysstat_parse_cpu, c_sysstat_cpu_percent, c_sysstat_cpu_elapsed, c_sysstat_parse_meminfo,
      c_sysstat_mem_used, c_sysstat_parse_loadavg, c_sysstat_parse_netdev, c_sysstat_parse_diskstats,
      c_sysstat_parse_mounts, c_sysstat_mount_fill, c_sysstat_parse_pid_stat, c_sysstat_read_procs,
      c_sysstat_proc_free, c_sysstat_mount_free, c_sysstat_available, c_sysstat_sample, c_sysstat_sample_rates,
      c_sysstat_sample_free, c_sysstat_page_size },
    { sysstat_parse_cpu, sysstat_cpu_percent, sysstat_cpu_elapsed, sysstat_parse_meminfo, sysstat_mem_used,
      sysstat_parse_loadavg, sysstat_parse_netdev, sysstat_parse_diskstats, sysstat_parse_mounts,
      sysstat_mount_fill, sysstat_parse_pid_stat, sysstat_read_procs, sysstat_proc_free, sysstat_mount_free,
      sysstat_available, sysstat_sample, sysstat_sample_rates, sysstat_sample_free, sysstat_page_size },
};

static guint64 comparisons, differences;
static gboolean verbose;

static void compare(const gchar* what, GString* res[2]) {
    comparisons++;
    if (verbose) g_print("%s:%s\n", what, res[0]->str);
    if (strcmp(res[0]->str, res[1]->str) != 0) {
        differences++;
        g_print("DIFF %s\n  C:    %s\n  Rust: %s\n", what, res[0]->str, res[1]->str);
    }
    for (int i = 0; i < 2; i++) g_string_truncate(res[i], 0);
}

static void log_str(GString* s, const gchar* v) {
    if (v == NULL) {
        g_string_append(s, " NULL");
        return;
    }
    gchar* e = g_strescape(v, NULL);
    g_string_append_printf(s, " \"%s\"", e);
    g_free(e);
}

static void log_double(GString* s, gdouble d) {
    g_string_append_printf(s, " %.17g", d);
}

/* ------------------------------------------------------------------------- */
/* Random texts                                                              */
/* ------------------------------------------------------------------------- */

static GRand* rnd;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static const gchar* const NUMBERS[] = { "0", "1", "42", "4096", "123456789", "18446744073709551615",
                                        "18446744073709551616", "99999999999999999999999", "-1", "-42", "+7",
                                        "007", "0x10", "1.5", "", "abc", "9223372036854775807",
                                        "-9223372036854775808", "4294967296", "2147483648" };

static void add_number(GString* s) {
    if (pick(100) < 70) {
        g_string_append_printf(s, "%u", (guint)pick(pick(2) ? 1000 : 2000000000));
    } else {
        g_string_append(s, NUMBERS[pick(G_N_ELEMENTS(NUMBERS))]);
    }
}

static void add_blank(GString* s) {
    static const gchar* const B[] = { " ", " ", " ", "  ", "\t", " \t", "", "\r ", "\v" };
    g_string_append(s, B[pick(pick(100) < 85 ? 3 : G_N_ELEMENTS(B))]);
}

static void add_numbers(GString* s, gint n) {
    gint count = pick(100) < 80 ? n : pick(n + 4);
    for (gint i = 0; i < count; i++) {
        add_blank(s);
        add_number(s);
    }
}

/* A byte or two inserted, cut or changed here and there */
static void damage(GString* s) {
    static const gchar CH[] = " \t:()/\\|-+.0123456789aZ\r\n\xff\xc3\v\f";
    gint n = pick(100) < 70 ? 0 : pick(5);
    for (gint i = 0; i < n && s->len > 0; i++) {
        gsize at = (gsize)pick((gint)s->len);
        switch (pick(3)) {
        case 0:
            g_string_insert_c(s, (gssize)at, CH[pick(sizeof CH - 1)]);
            break;
        case 1:
            g_string_erase(s, (gssize)at, 1);
            break;
        default:
            s->str[at] = CH[pick(sizeof CH - 1)];
            break;
        }
    }
}

/* Lines shuffled sometimes */
static void shuffle_lines(GString* s) {
    if (pick(100) >= 15) return;
    gchar** l = g_strsplit(s->str, "\n", -1);
    guint n = g_strv_length(l);
    for (guint i = n; i > 1; i--) {
        guint j = (guint)pick((gint)i);
        gchar* t = l[i - 1];
        l[i - 1] = l[j];
        l[j] = t;
    }
    gchar* j = g_strjoinv("\n", l);
    g_string_assign(s, j);
    g_free(j);
    g_strfreev(l);
}

static gchar* make_stat(void) {
    GString* s = g_string_new(NULL);
    gint ncpu = pick(5);
    if (pick(100) < 90) {
        g_string_append(s, "cpu ");
        add_numbers(s, 10);
        g_string_append_c(s, '\n');
    }
    for (gint i = 0; i < ncpu; i++) {
        g_string_append_printf(s, "cpu%d", pick(100) < 90 ? i : pick(100));
        add_numbers(s, 10);
        g_string_append_c(s, '\n');
    }
    static const gchar* const OTHER[] = { "intr 1 2 3\n", "ctxt 99\n", "cpux 1 2\n", "cpu\n", "cpu  \n",
                                          "procs_running 2\n", "cpu 5 5 5 5\n", "xcpu 1\n" };
    for (gint i = pick(4); i > 0; i--) g_string_append(s, OTHER[pick(G_N_ELEMENTS(OTHER))]);
    shuffle_lines(s);
    damage(s);
    return g_string_free(s, FALSE);
}

static gchar* make_meminfo(void) {
    static const gchar* const KEYS[] = { "MemTotal", "MemFree", "MemAvailable", "Buffers", "Cached", "SReclaimable",
                                         "SwapTotal", "SwapFree", "Shmem", "MemTotalX", "Cache", "Active(file)" };
    GString* s = g_string_new(NULL);
    for (gint i = pick(14); i > 0; i--) {
        g_string_append(s, KEYS[pick(G_N_ELEMENTS(KEYS))]);
        g_string_append_c(s, pick(100) < 95 ? ':' : ' ');
        add_blank(s);
        add_number(s);
        if (pick(2)) g_string_append(s, " kB");
        g_string_append_c(s, '\n');
    }
    damage(s);
    return g_string_free(s, FALSE);
}

static gchar* make_loadavg(void) {
    static const gchar* const L[] = { "0.00", "1.25", "12.5", "-1", "1e3", "inf", "nan", "0x1p3", "", "x", "3,5" };
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < 3; i++) {
        if (i > 0 || pick(4) == 0) add_blank(s);
        g_string_append(s, pick(100) < 70 ? "0.52" : L[pick(G_N_ELEMENTS(L))]);
    }
    add_blank(s);
    add_number(s);
    if (pick(100) < 85) g_string_append_c(s, '/');
    add_number(s);
    g_string_append(s, " 12345\n");
    damage(s);
    return g_string_free(s, FALSE);
}

static const gchar* const IFACES[] = { "lo", "\veth2\v", "\feth3", "eth0", "wlan0", "docker0", "a|b", "", "  eth1", "veth 2", "en:p" };

static gchar* make_netdev(void) {
    GString* s = g_string_new("Inter-|   Receive                |  Transmit\n face |bytes    packets errs drop|bytes\n");
    for (gint i = pick(5); i > 0; i--) {
        g_string_append_printf(s, "%*s%s:", pick(4), "", IFACES[pick(G_N_ELEMENTS(IFACES))]);
        add_numbers(s, 16);
        g_string_append_c(s, '\n');
    }
    shuffle_lines(s);
    damage(s);
    return g_string_free(s, FALSE);
}

static const gchar* const DISKS[] = { "sda", "sda1", "nvme0n1", "loop0", "ram1", "dm-0", "md0", "vdb", "sr0" };

static gchar* make_diskstats(void) {
    GString* s = g_string_new(NULL);
    for (gint i = pick(6); i > 0; i--) {
        add_blank(s);
        add_number(s);
        add_blank(s);
        add_number(s);
        add_blank(s);
        if (pick(100) < 95) g_string_append(s, DISKS[pick(G_N_ELEMENTS(DISKS))]);
        add_numbers(s, 17);
        g_string_append_c(s, '\n');
    }
    damage(s);
    return g_string_free(s, FALSE);
}

static gchar* make_mounts(void) {
    static const gchar* const DEV[] = { "/dev/sda1", "/dev/sda1", "/dev/nvme0n1p2", "tmpfs", "proc", "/dev/loop3",
                                        "/dev/my\\040disk", "/dev/x\\000y", "/dev/x\\000z", "/dev/x", "/dev/\\477", "/dev/\\777", "/dev/bad\\08", "/dev/z\\377", "",
                                        "//server/share" };
    static const gchar* const DIR[] = { "/", "/home", "/boot/efi", "/snap/core/1", "/mnt/a\\040b", "/mnt/\\134x",
                                        "/home", "/mnt/\\0", "/tmp", "/mnt/q\\000a", "/mnt/q\\000b", "/mnt/\\500" };
    static const gchar* const FS[] = { "ext4", "squashfs", "vfat", "tmpfs", "btrfs", "fuse.sshfs", "" };
    GString* s = g_string_new(NULL);
    for (gint i = pick(8); i > 0; i--) {
        g_string_append(s, DEV[pick(G_N_ELEMENTS(DEV))]);
        g_string_append_c(s, pick(10) ? ' ' : '\t');
        g_string_append(s, DIR[pick(G_N_ELEMENTS(DIR))]);
        if (pick(20)) {
            g_string_append_c(s, pick(10) ? ' ' : '\t');
            g_string_append(s, FS[pick(G_N_ELEMENTS(FS))]);
        }
        if (pick(4)) g_string_append(s, " rw,relatime 0 0");
        g_string_append_c(s, '\n');
    }
    damage(s);
    return g_string_free(s, FALSE);
}

static gchar* make_pid_stat(void) {
    static const gchar* const NAMES[] = { "bash", "a b", "(sd-pam)", "x) y (z", "", "very long name over 15",
                                          "\xff\xfe", "tab\there", "))" };
    GString* s = g_string_new(NULL);
    add_number(s);
    if (pick(100) < 92) g_string_append_printf(s, " (%s)", NAMES[pick(G_N_ELEMENTS(NAMES))]);
    add_blank(s);
    static const gchar* const ST[] = { "R", "S", "D", "Z", "", "?" };
    g_string_append(s, ST[pick(G_N_ELEMENTS(ST))]);
    add_numbers(s, 49);
    if (pick(2)) g_string_append_c(s, '\n');
    damage(s);
    return g_string_free(s, FALSE);
}

/* ------------------------------------------------------------------------- */
/* Logging results                                                           */
/* ------------------------------------------------------------------------- */

static void log_cpu(GString* s, GArray* a) {
    g_string_append_printf(s, " cpus=%u", a->len);
    for (guint i = 0; i < a->len; i++) {
        SysCpuTimes* t = &g_array_index(a, SysCpuTimes, i);
        g_string_append_printf(s, " [%" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT
                                  " %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT
                                  " %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT "]",
                               t->user, t->nice, t->system, t->idle, t->iowait, t->irq, t->softirq, t->steal);
    }
}

static void log_mem(GString* s, const SysMemInfo* m) {
    g_string_append_printf(s, " mem=%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT
                              ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT,
                           m->total, m->available, m->free, m->buffers, m->cached, m->swap_total, m->swap_free);
}

static void log_net(GString* s, GPtrArray* a) {
    if (a == NULL) {
        g_string_append(s, " net=NULL");
        return;
    }
    g_string_append_printf(s, " net=%u", a->len);
    for (guint i = 0; i < a->len; i++) {
        SysNetDev* d = a->pdata[i];
        log_str(s, d->name);
        g_string_append_printf(s, ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT, d->rx_bytes, d->tx_bytes);
    }
}

static void log_disks(GString* s, GPtrArray* a) {
    if (a == NULL) {
        g_string_append(s, " disks=NULL");
        return;
    }
    g_string_append_printf(s, " disks=%u", a->len);
    for (guint i = 0; i < a->len; i++) {
        SysDiskDev* d = a->pdata[i];
        log_str(s, d->name);
        g_string_append_printf(s, ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT,
                               d->read_sectors, d->write_sectors, d->io_ms);
    }
}

static void log_mounts(GString* s, GPtrArray* a, gboolean sizes) {
    if (a == NULL) {
        g_string_append(s, " mounts=NULL");
        return;
    }
    g_string_append_printf(s, " mounts=%u", a->len);
    for (guint i = 0; i < a->len; i++) {
        SysMount* m = a->pdata[i];
        log_str(s, m->device);
        log_str(s, m->mount_point);
        log_str(s, m->fs_type);
        if (sizes)
            g_string_append_printf(s, ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT, m->total,
                                   m->used, m->avail);
    }
}

static void log_proc(GString* s, const SysProc* p) {
    g_string_append_printf(s, " [%d", p->pid);
    log_str(s, p->name);
    g_string_append_printf(s, " %d %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT " %u %u", p->state, p->cpu_ticks,
                           p->rss_pages, p->threads, p->uid);
    log_str(s, p->user);
    log_double(s, p->cpu_percent);
    g_string_append_c(s, ']');
}

static void log_procs(GString* s, GPtrArray* a) {
    if (a == NULL) {
        g_string_append(s, " procs=NULL");
        return;
    }
    /* in the order of the folder, the same on both sides */
    g_string_append_printf(s, " procs=%u", a->len);
    for (guint i = 0; i < a->len; i++) log_proc(s, a->pdata[i]);
}

static void log_sample(GString* s, SysSample* x, gboolean rates) {
    log_cpu(s, x->cpu);
    log_mem(s, &x->mem);
    g_string_append(s, " load");
    for (int i = 0; i < 3; i++) log_double(s, x->load[i]);
    g_string_append_printf(s, " tasks=%u/%u", x->tasks_running, x->tasks_total);
    log_double(s, x->uptime);
    log_net(s, x->net);
    log_disks(s, x->disks);
    log_mounts(s, x->mounts, TRUE);
    log_procs(s, x->procs);
    if (rates) {
        g_string_append(s, " rates");
        log_double(s, x->cpu_percent);
        g_string_append_printf(s, " cores=%u", x->core_percent->len);
        for (guint i = 0; i < x->core_percent->len; i++) log_double(s, g_array_index(x->core_percent, gdouble, i));
        log_double(s, x->net_rx_rate);
        log_double(s, x->net_tx_rate);
        log_double(s, x->disk_read_rate);
        log_double(s, x->disk_write_rate);
        log_double(s, x->disk_busy);
    }
}

/* ------------------------------------------------------------------------- */
/* The parsers                                                               */
/* ------------------------------------------------------------------------- */

static gboolean keep_odd(const gchar* name, gpointer data) {
    (*(guint*)data)++;
    return strlen(name) % 2 == 1;
}

static void round_parsers(GString* res[2]) {
    gchar* stat = make_stat();
    gchar* stat2 = make_stat();
    gchar* mem = make_meminfo();
    gchar* load = make_loadavg();
    gchar* net = make_netdev();
    gchar* disks = make_diskstats();
    gchar* mounts = make_mounts();
    gchar* pid = make_pid_stat();
    gboolean null_text = pick(100) < 3;
    gboolean out_b = pick(50) != 0;
    gint which = pick(3);
    gboolean default_keep = pick(3) != 0;
    for (int side = 0; side < 2; side++) {
        const Api* api = &apis[side];
        GString* s = res[side];
        GArray* a = g_array_new(FALSE, TRUE, sizeof(SysCpuTimes));
        GArray* b = g_array_new(FALSE, TRUE, sizeof(SysCpuTimes));
        g_string_append_printf(s, " cpu=%d", api->parse_cpu(null_text ? NULL : stat, a));
        g_string_append_printf(s, " cpu2=%d", api->parse_cpu(stat2, out_b ? b : NULL));
        log_cpu(s, a);
        log_cpu(s, b);
        for (guint i = 0; i < MIN(a->len, b->len); i++) {
            SysCpuTimes* x = &g_array_index(a, SysCpuTimes, i);
            SysCpuTimes* y = &g_array_index(b, SysCpuTimes, i);
            log_double(s, api->cpu_percent(x, y));
            log_double(s, api->cpu_percent(y, x));
            g_string_append_printf(s, " e%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT, api->cpu_elapsed(x, y),
                                   api->cpu_elapsed(x, NULL));
        }
        g_string_append_printf(s, " pnull=%g", api->cpu_percent(NULL, NULL));
        g_array_unref(a);
        g_array_unref(b);
    }
    compare("cpu", res);
    for (int side = 0; side < 2; side++) {
        const Api* api = &apis[side];
        GString* s = res[side];
        SysMemInfo m;
        memset(&m, 0x5a, sizeof m);
        g_string_append_printf(s, " mem=%d", api->parse_meminfo(null_text ? NULL : mem, &m));
        if (!null_text) log_mem(s, &m);
        g_string_append_printf(s, " used=%" G_GUINT64_FORMAT ",%" G_GUINT64_FORMAT, null_text ? 0 : api->mem_used(&m),
                               api->mem_used(NULL));
        gdouble l[3] = { -7, -7, -7 };
        guint r = 77, t = 77;
        g_string_append_printf(s, " load=%d", api->parse_loadavg(null_text ? NULL : load, which ? l : NULL,
                                                                  which != 1 ? &r : NULL, which != 2 ? &t : NULL));
        for (int i = 0; i < 3; i++) log_double(s, l[i]);
        g_string_append_printf(s, " %u/%u", r, t);
        GPtrArray* n = api->parse_netdev(null_text ? NULL : net);
        log_net(s, n);
        g_ptr_array_unref(n);
        guint calls = 0;
        GPtrArray* d = default_keep ? api->parse_diskstats(null_text ? NULL : disks, NULL, NULL)
                               : api->parse_diskstats(disks, keep_odd, &calls);
        log_disks(s, d);
        g_string_append_printf(s, " calls=%u", calls);
        g_ptr_array_unref(d);
        GPtrArray* mo = api->parse_mounts(null_text ? NULL : mounts);
        log_mounts(s, mo, FALSE);
        g_ptr_array_unref(mo);
        SysProc* p = g_new0(SysProc, 1);
        p->pid = 99;
        p->name = g_strdup("old");
        p->uid = 5;
        p->cpu_percent = 3.5;
        g_string_append_printf(s, " pid=%d", api->parse_pid_stat(null_text ? NULL : pid, p));
        log_proc(s, p);
        g_string_append_printf(s, " pidnull=%d", api->parse_pid_stat(pid, NULL));
        api->proc_free(p);
        api->proc_free(NULL);
        api->mount_free(NULL);
    }
    compare("parsers", res);
    g_free(stat);
    g_free(stat2);
    g_free(mem);
    g_free(load);
    g_free(net);
    g_free(disks);
    g_free(mounts);
    g_free(pid);
}

/* ------------------------------------------------------------------------- */
/* A fake /proc                                                              */
/* ------------------------------------------------------------------------- */

static gchar* tmp;

static void put(const gchar* root, const gchar* name, gchar* text) {
    gchar* path = g_build_filename(root, name, NULL);
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0755);
    gint how = pick(100);
    if (how < 4) {
        /* missing */
    } else if (how < 6) {
        g_mkdir_with_parents(path, 0755); /* a folder for a file */
    } else {
        g_file_set_contents(path, how < 9 ? "" : text, -1, NULL);
    }
    g_free(dir);
    g_free(path);
    g_free(text);
}

static void rm_rf(const gchar* path) {
    const gchar* rm[] = { "rm", "-rf", path, NULL };
    g_spawn_sync(NULL, (gchar**)rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
}

static void make_root(const gchar* root) {
    rm_rf(root);
    g_mkdir_with_parents(root, 0755);
    put(root, "stat", make_stat());
    put(root, "meminfo", make_meminfo());
    put(root, "loadavg", make_loadavg());
    static const gchar* const UP[] = { "1234.56 999.0\n", "abc", "1e9", "-5", "  7.5" };
    put(root, "uptime", g_strdup(UP[pick(G_N_ELEMENTS(UP))]));
    put(root, "net/dev", make_netdev());
    put(root, "diskstats", make_diskstats());
    put(root, "self/mounts", make_mounts());
    for (gint i = pick(7); i > 0; i--) {
        static const gchar* const PIDS[] = { "1", "42", "300", "7x", "self", "0", "0042", "99999" };
        gchar* name = g_build_filename(PIDS[pick(G_N_ELEMENTS(PIDS))], "stat", NULL);
        put(root, name, make_pid_stat());
        g_free(name);
    }
    if (pick(10) == 0) {
        gchar* f = g_build_filename(root, "77", NULL); /* a file, not a folder */
        g_file_set_contents(f, "x", -1, NULL);
        g_free(f);
    }
}

/* Processes 10 to 12, well formed, their CPU ticks from base */
static void good_procs(const gchar* root, guint base) {
    for (guint i = 0; i < 3; i++) {
        gchar* dir = g_strdup_printf("%s/%u", root, 10 + i);
        g_mkdir_with_parents(dir, 0755);
        gchar* path = g_build_filename(dir, "stat", NULL);
        gchar* text = g_strdup_printf("%u (p%u) S 1 1 1 0 -1 0 0 0 0 0 %u %u 0 0 20 0 %u 0 100 4096 %u\n", 10 + i, i,
                                      base * (i + 1), base, i + 1, 50 + i);
        g_file_set_contents(path, text, -1, NULL);
        g_free(text);
        g_free(path);
        g_free(dir);
    }
}

static void round_roots(GString* res[2]) {
    gchar* root = g_build_filename(tmp, "proc", NULL);
    make_root(root);
    SysSampleFlags flags = (SysSampleFlags)pick(4);
    SysSample* first[2];
    gboolean real_root = pick(20) != 0;
    good_procs(root, (guint)pick(50));
    for (int side = 0; side < 2; side++) {
        const Api* api = &apis[side];
        GString* s = res[side];
        g_string_append_printf(s, " available=%d,%d", api->available(root), api->available(tmp));
        GPtrArray* p = api->read_procs(real_root ? root : "/nonexistent-proc");
        log_procs(s, p);
        g_ptr_array_unref(p);
        first[side] = api->sample(root, flags);
        log_sample(s, first[side], FALSE);
    }
    compare("root", res);
    /* A second reading, then the rates between them */
    if (pick(3)) make_root(root);
    gboolean good = pick(2) == 0;
    if (good) good_procs(root, (guint)pick(100));
    gint64 t0 = (gint64)pick(1000000), dt = pick(10) ? pick(3000000) : -pick(1000);
    gboolean null_prev = pick(100) < 5;
    for (int side = 0; side < 2; side++) {
        const Api* api = &apis[side];
        GString* s = res[side];
        SysSample* cur = api->sample(root, flags);
        first[side]->time_us = t0;
        cur->time_us = t0 + dt;
        api->sample_rates(cur, null_prev ? NULL : first[side]);
        log_sample(s, cur, TRUE);
        api->sample_rates(first[side], cur); /* backwards */
        log_sample(s, first[side], TRUE);
        api->sample_rates(NULL, cur);
        api->sample_free(cur);
        api->sample_free(first[side]);
        api->sample_free(NULL);
    }
    compare("rates", res);
    g_free(root);
}

/* ------------------------------------------------------------------------- */
/* The real /proc, once                                                      */
/* ------------------------------------------------------------------------- */

static void real_proc(GString* res[2]) {
    GPtrArray* p[2];
    for (int side = 0; side < 2; side++) p[side] = apis[side].read_procs(pick(2) ? NULL : "/proc");
    /* the processes both saw: their owner and name */
    for (int side = 0; side < 2; side++) {
        guint both = 0;
        for (guint i = 0; i < p[side]->len; i++) {
            SysProc* a = p[side]->pdata[i];
            for (guint j = 0; j < p[1 - side]->len; j++) {
                SysProc* b = p[1 - side]->pdata[j];
                if (a->pid != b->pid) continue;
                both++;
                g_string_append_printf(res[side], " [%d %u", a->pid, a->uid);
                log_str(res[side], a->user);
                log_str(res[side], a->name);
                g_string_append_c(res[side], ']');
                break;
            }
        }
        g_string_append_printf(res[side], " both=%u", both);
    }
    compare("real procs", res);
    for (int side = 0; side < 2; side++) g_ptr_array_unref(p[side]);

    for (int side = 0; side < 2; side++) {
        const Api* api = &apis[side];
        SysSample* x = api->sample(NULL, SYSSTAT_MOUNTS);
        g_string_append_printf(res[side], " available=%d cpus=%u", api->available(NULL), x->cpu->len);
        g_string_append_printf(res[side], " disks=%u", x->disks->len);
        for (guint i = 0; i < x->disks->len; i++) log_str(res[side], ((SysDiskDev*)x->disks->pdata[i])->name);
        g_string_append_printf(res[side], " mounts=%u", x->mounts->len);
        for (guint i = 0; i < x->mounts->len; i++) {
            SysMount* m = x->mounts->pdata[i];
            log_str(res[side], m->mount_point);
            g_string_append_printf(res[side], ",%" G_GUINT64_FORMAT, m->total);
        }
        SysMount fake = { NULL, NULL, NULL, 1, 2, 3 };
        g_string_append_printf(res[side], " fill_null=%d,%d", api->mount_fill(NULL), api->mount_fill(&fake));
        fake.mount_point = (gchar*)"/nonexistent-mount";
        g_string_append_printf(res[side], " fill_missing=%d %" G_GUINT64_FORMAT, api->mount_fill(&fake), fake.total);
        fake.mount_point = tmp;
        g_string_append_printf(res[side], " fill_tmp=%d %d", api->mount_fill(&fake), fake.total > 0);
        g_string_append_printf(res[side], " page=%" G_GUINT64_FORMAT, api->page_size());
        api->sample_free(x);
    }
    compare("real", res);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    verbose = g_getenv("DIFF_VERBOSE") != NULL;
    tmp = g_dir_make_tmp("diff-sysstat-XXXXXX", NULL);
    GString* res[2] = { g_string_new(NULL), g_string_new(NULL) };
    real_proc(res);
    for (guint round = 0; round < rounds; round++) {
        round_parsers(res);
        round_roots(res);
    }
    rm_rf(tmp);
    g_print("%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds, comparisons,
            differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

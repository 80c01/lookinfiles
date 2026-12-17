/* Differential test of disk_usage_stats (tools/rust_difftest.sh
 * src/diskuse/disk_usage_stats.c, EXTRA_LDFLAGS=-Wl,--wrap=gtk_tooltip_set_text),
 * on the frame of gtk_side.h and disk_usage_side.h.
 *
 * Each side writes the same random folders under its own run folder
 * (DIFF_DIR/files<k>; the folder is "@" in what is compared): files of
 * random sizes (sparse), random kinds and ages (mtimes days apart, far from
 * the age limits), at times a single file, empty files and folders,
 * symbolic links, hard links, a pipe, an unreadable folder, deep folders;
 * scanned with disk_scan_run() (some entries excluded). A GitSpace is made
 * by hand at times (tallies, a count without size among them,
 * the largest ignored entries and tracked files, inside or not, its top
 * shown or not). Each round: the statistics made with handlers (all, some
 * or none) in a window of random size. Random steps: a scan shown with
 * its GitSpace or none and a git filter mode, or no scan; a button of the
 * statistics clicked (a largest file, a mode, an age, an extension); a
 * group of the size histogram clicked; the window resized; calls on NULL
 * and on a widget that is not the statistics. Compared after each step:
 * the widget tree (labels, tooltips, buttons, level bars' sections, the
 * grids' cells), what the size histogram draws, the handlers' calls;
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "diskuse/disk_usage_stats.h"
#include "disk_usage_side.h"

#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>
#include <utime.h>

GtkWidget* c_disk_usage_stats_new(void (*reveal)(gpointer data, const gchar* path),
                                  void (*filter)(gpointer data, GitFilterMode mode), DiskUsageSearch search,
                                  gpointer data);
void c_disk_usage_stats_show(GtkWidget* stats, const DiskScan* scan, const GitSpace* git, GitFilterMode mode);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;
static gchar* side_dir; /* DIFF_DIR/files<k>: "@" in what is compared */

/* text with side_dir as "@" */
static gchar* masked(const gchar* text) {
    gchar** parts = g_strsplit(text != NULL ? text : "(null)", side_dir, -1);
    gchar* out = g_strjoinv("@", parts);
    g_strfreev(parts);
    return out;
}

static void on_reveal(gpointer data, const gchar* path) {
    (void)data;
    g_string_append_printf(calls, "[reveal %s]", path);
}

static void on_filter(gpointer data, GitFilterMode mode) {
    (void)data;
    g_string_append_printf(calls, "[filter %d]", mode);
}

static void on_search(gpointer data, DeepSearchRequest* r) {
    (void)data;
    g_string_append_printf(calls, "[search folder %s ext %s min %s max %s after %s before %s exclude %s]", r->folder,
                           r->extensions ? r->extensions : "-", r->min_size ? r->min_size : "-",
                           r->max_size ? r->max_size : "-", r->after ? r->after : "-", r->before ? r->before : "-",
                           r->exclude ? r->exclude : "-");
}

/* The folders to scan */

static gint64 base_time;

static const gchar* const FILE_NAMES[] = {"a.c", "b.h", "photo.JPG", "movie.mp4", "song.flac", "pkg.tar.gz", "app.exe",
                                          "notes.odt", "README", ".hidden", "x.verylongextension", "data.json",
                                          "日本語.txt", "trailing.", "lib.so.1", "Makefile", "c.C", "d.py"};
static const gchar* const DIR_NAMES[] = {"src", "build", "docs", "日本", "deep", ".cache", "a b"};

static void write_file(const gchar* path, gint64 size, gint days) {
    gint fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) return;
    if (size > 0 && size < 2000) {
        gchar* buf = g_malloc0((gsize)size);
        if (write(fd, buf, (gsize)size) < 0) g_printerr("not written\n");
        g_free(buf);
    } else if (size > 0 && ftruncate(fd, size) != 0) {
        g_printerr("not sized\n");
    }
    close(fd);
    struct utimbuf t = {base_time - (gint64)days * 86400, base_time - (gint64)days * 86400};
    utime(path, &t);
}

static void fill_dir(const gchar* dir, gint depth, GPtrArray* all) {
    static const gint64 SIZES[] = {0, 1, 100, 1500, 20000, 300000, 5000000, 70000000, 2000000000LL, 12000000000LL};
    static const gint DAYS[] = {0, 3, 15, 100, 700, 2000};
    gint nf = gtk_side_pick(depth == 0 ? 14 : 6);
    for (gint i = 0; i < nf; i++) {
        gchar* name = gtk_side_pick(3) == 0 ? g_strdup_printf("f%d%s", i, strrchr(GTK_SIDE_SOME(FILE_NAMES), '.') ?: "")
                                            : g_strdup_printf("%d%s", i, GTK_SIDE_SOME(FILE_NAMES));
        gchar* path = g_build_filename(dir, name, NULL);
        write_file(path, SIZES[gtk_side_pick(G_N_ELEMENTS(SIZES))] + gtk_side_pick(50),
                   DAYS[gtk_side_pick(G_N_ELEMENTS(DAYS))]);
        g_ptr_array_add(all, path);
        g_free(name);
    }
    if (depth == 0 || gtk_side_pick(4) == 0) {
        /* Links and the like */
        if (gtk_side_pick(2) == 0 && all->len > 0) {
            gchar* hard = g_build_filename(dir, "hard", NULL);
            if (link(g_ptr_array_index(all, gtk_side_pick((gint)all->len)), hard) != 0) g_printerr("no hard link\n");
            g_free(hard);
        }
        if (gtk_side_pick(2) == 0) {
            gchar* link = g_build_filename(dir, "sym", NULL);
            if (symlink("nowhere", link) != 0) g_printerr("no link\n");
            g_free(link);
        }
        if (gtk_side_pick(3) == 0) {
            gchar* fifo = g_build_filename(dir, "pipe", NULL);
            mkfifo(fifo, 0644);
            g_free(fifo);
        }
    }
    gint nd = depth >= 3 ? 0 : gtk_side_pick(depth == 0 ? 5 : 3);
    if (depth >= 3 && gtk_side_pick(3) == 0) nd = 1; /* deeper at times */
    for (gint i = 0; i < nd && depth < 7; i++) {
        gchar* name = g_strdup_printf("%s%d", GTK_SIDE_SOME(DIR_NAMES), i);
        gchar* sub = g_build_filename(dir, name, NULL);
        g_mkdir(sub, 0755);
        g_ptr_array_add(all, g_strdup(sub));
        fill_dir(sub, depth + 1, all);
        if (gtk_side_pick(12) == 0) g_chmod(sub, 0); /* unreadable */
        g_free(sub);
        g_free(name);
    }
}

typedef struct {
    DiskScan* scan;
    GitSpace* git;
} Scanned;

static GitSpaceEntry entry_of(GPtrArray* all, const gchar* root) {
    GitSpaceEntry e = {0};
    e.path = all->len > 0 && gtk_side_pick(5) != 0 ? g_strdup(g_ptr_array_index(all, gtk_side_pick((gint)all->len)))
                                                   : g_build_filename(root, "gone", NULL);
    if (gtk_side_pick(8) == 0) {
        g_free(e.path);
        e.path = g_strdup("/elsewhere/x.c");
    }
    e.size = du_amount();
    e.count = 1 + gtk_side_pick(30);
    e.dir = gtk_side_pick(3) == 0;
    return e;
}

static GitSpace* git_new(GPtrArray* all, const gchar* root) {
    GitSpace* g = g_new0(GitSpace, 1);
    g->top = gtk_side_pick(2) == 0 ? g_strdup(root) : g_strdup("/repo/top");
    if (gtk_side_pick(2) == 0) g->top_shown = g_strdup("machine:/repo/top");
    g->inside = gtk_side_pick(2);
    DiskTally* t[] = {&g->tracked, &g->untracked, &g->ignored, &g->history, &g->nested};
    for (guint i = 0; i < G_N_ELEMENTS(t); i++) {
        if (gtk_side_pick(4) == 0) continue;
        t[i]->size = gtk_side_pick(5) == 0 ? 0 : du_amount(); /* a count without size at times */
        t[i]->count = (guint64)gtk_side_pick(300);
    }
    g->ignored_top = g_array_new(FALSE, TRUE, sizeof(GitSpaceEntry));
    g->tracked_top = g_array_new(FALSE, TRUE, sizeof(GitSpaceEntry));
    for (gint i = gtk_side_pick(6); i > 0; i--) {
        GitSpaceEntry e = entry_of(all, root);
        g_array_append_val(g->ignored_top, e);
    }
    for (gint i = gtk_side_pick(6); i > 0; i--) {
        GitSpaceEntry e = entry_of(all, root);
        g_array_append_val(g->tracked_top, e);
    }
    return g;
}

static Scanned* scan_new(guint round, gint n) {
    gchar* root = g_strdup_printf("%s/r%u-%d", side_dir, round, n);
    g_mkdir_with_parents(root, 0755);
    GPtrArray* all = g_ptr_array_new_with_free_func(g_free);
    if (gtk_side_pick(8) == 0) {
        /* A single file */
        gchar* path = g_build_filename(root, "only.c", NULL);
        write_file(path, 100 + gtk_side_pick(5000), 3);
        g_ptr_array_add(all, path);
    } else {
        fill_dir(root, 0, all);
    }
    Scanned* s = g_new0(Scanned, 1);
    s->scan = disk_scan_new(gtk_side_pick(4) == 0 ? root : g_strconcat(root, "/", NULL), TRUE);
    for (gint i = gtk_side_pick(3); i > 0 && all->len > 0; i--) {
        disk_scan_exclude(s->scan, g_ptr_array_index(all, gtk_side_pick((gint)all->len)));
    }
    disk_scan_run(s->scan, NULL);
    if (gtk_side_pick(2) == 0) s->git = git_new(all, root);
    g_ptr_array_unref(all);
    g_free(root);
    return s;
}

typedef struct {
    GtkWidget* win;
    GtkWidget* stats;
    Scanned* scans[3];
} World;

static gchar* state(gpointer data) {
    World* w = data;
    gchar* dump = widget_dump(w->stats);
    GString* all = g_string_new(dump);
    g_free(dump);
    /* The level bars' values (widget_dump() has none) */
    gint n = widget_dump_count(w->stats, GTK_TYPE_LEVEL_BAR);
    g_string_append(all, "bars");
    for (gint i = 0; i < n; i++) {
        GtkLevelBar* bar = GTK_LEVEL_BAR(widget_dump_nth(w->stats, GTK_TYPE_LEVEL_BAR, i));
        gdouble low = -1;
        gboolean has_low = gtk_level_bar_get_offset_value(bar, GTK_LEVEL_BAR_OFFSET_LOW, &low);
        g_string_append_printf(all, " %.6f/%g-%g/%d", gtk_level_bar_get_value(bar), gtk_level_bar_get_min_value(bar),
                               gtk_level_bar_get_max_value(bar), has_low);
    }
    g_string_append_c(all, '\n');
    gchar* out = masked(all->str);
    g_string_free(all, TRUE);
    return out;
}

static void record(World* w, const gchar* label, GString* s) {
    gchar* st = state(w);
    g_string_append(s, st);
    g_free(st);
    GtkWidget* h = widget_dump_nth(w->stats, GTK_TYPE_DRAWING_AREA, 0);
    if (h != NULL) {
        gchar* r = widget_dump_render(h);
        g_string_append_printf(s, "histogram: %s\n", r);
        g_free(r);
    }
    gchar* c = masked(calls->str);
    g_string_append_printf(s, "calls %s\n", c);
    g_free(c);
    g_string_truncate(calls, 0);
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    side_dir = g_strdup_printf("%s/files%d", gtk_side_dir, gtk_side_me);
    base_time = (g_get_real_time() / G_USEC_PER_SEC / 86400) * 86400 - 43200;
    for (guint round = 0; round < rounds; round++) {
        World* w = g_new0(World, 1);
        gint n_scans = 1 + gtk_side_pick(3);
        for (gint i = 0; i < n_scans; i++) w->scans[i] = scan_new(round, i);
        gboolean all = gtk_side_pick(5) != 0;
        w->stats = CALL(disk_usage_stats_new)(all || gtk_side_pick(2) ? on_reveal : NULL,
                                              all || gtk_side_pick(2) ? on_filter : NULL,
                                              all || gtk_side_pick(2) ? on_search : NULL, w);
        w->win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w->win), 200 + gtk_side_pick(600), 300 + gtk_side_pick(500));
        GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_can_target(holder, FALSE); /* the X pointer lights nothing */
        gtk_box_append(GTK_BOX(holder), w->stats);
        gtk_window_set_child(GTK_WINDOW(w->win), holder);
        gtk_window_present(GTK_WINDOW(w->win));
        if (gtk_side_pick(6) != 0) {
            Scanned* sc = w->scans[gtk_side_pick(n_scans)];
            CALL(disk_usage_stats_show)(w->stats, sc->scan, gtk_side_pick(2) ? sc->git : NULL, GIT_FILTER_NONE);
        }
        gtk_side_set_state(state, w);
        gtk_side_wait(w->win, 100);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(w, label, s);
        g_free(label);
        gint steps = 3 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(10);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                Scanned* sc = gtk_side_pick(8) == 0 ? NULL : w->scans[gtk_side_pick(n_scans)];
                GitFilterMode mode = gtk_side_pick(3) == 0 ? (GitFilterMode)gtk_side_pick(3) : GIT_FILTER_NONE;
                gboolean with_git = sc != NULL && sc->git != NULL && gtk_side_pick(4) != 0;
                g_string_append_printf(s, "show %d git %d mode %d", sc != NULL, with_git, mode);
                CALL(disk_usage_stats_show)(w->stats, sc != NULL ? sc->scan : NULL, with_git ? sc->git : NULL, mode);
                break;
            }
            case 3:
            case 4:
            case 5: {
                gint n = widget_dump_count(w->stats, GTK_TYPE_BUTTON);
                if (n == 0) {
                    g_string_append(s, "no button");
                    break;
                }
                gint k = gtk_side_pick(n);
                g_string_append_printf(s, "button %d of %d", k, n);
                g_signal_emit_by_name(widget_dump_nth(w->stats, GTK_TYPE_BUTTON, k), "clicked");
                break;
            }
            case 6: {
                GtkWidget* h = widget_dump_nth(w->stats, GTK_TYPE_DRAWING_AREA, 0);
                gint bin = gtk_side_pick(DISK_SIZE_COUNT);
                g_string_append_printf(s, "bin %d", bin);
                if (h != NULL) {
                    du_press(h, GDK_BUTTON_PRIMARY, 1, (bin + 0.5) * gtk_widget_get_width(h) / DISK_SIZE_COUNT, 60);
                }
                break;
            }
            case 7: {
                gint ww = 150 + gtk_side_pick(800), hh = 200 + gtk_side_pick(600);
                g_string_append_printf(s, "resize %dx%d", ww, hh);
                gtk_window_set_default_size(GTK_WINDOW(w->win), ww, hh);
                gtk_side_wait(w->win, 80);
                break;
            }
            case 8: {
                g_string_append(s, "on NULL and a label");
                CALL(disk_usage_stats_show)(NULL, w->scans[0]->scan, NULL, GIT_FILTER_NONE);
                GtkWidget* other = gtk_label_new("x");
                g_object_ref_sink(other);
                CALL(disk_usage_stats_show)(other, w->scans[0]->scan, NULL, GIT_FILTER_NONE);
                g_object_unref(other);
                break;
            }
            default:
                g_string_append(s, "nothing");
                break;
            }
            gtk_side_settle(w->win);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(w, label, s);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w->win));
        gtk_side_wait(NULL, 30);
        /* The scans kept: the process ends soon */
    }
    /* The unreadable folders back to readable, for the removal */
    gchar* cmd = g_strdup_printf("chmod -R u+rwx '%s'", side_dir);
    if (system(cmd) != 0) g_printerr("not made readable\n");
    g_free(cmd);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "disk_usage_stats", run);
}

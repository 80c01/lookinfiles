/* Differential test of icon_sets (tools/rust_difftest.sh
 * src/theme/icon_sets.c, with EXTRA_OBJS=<build>/icon_resources.o: the
 * built-in sets), run under xvfb-run. The state is the process's and the
 * display's icon theme, so each round runs each side in a child process
 * of its own, the old C (c_icon_sets_*) then the Rust, with the same seed:
 * XDG_CONFIG_HOME pointed at a folder of the test, rebuilt the same for
 * both, holding user sets (with lookin-set-*.svg files, with other files
 * only, empty, a file instead of a folder, a name of a built-in set, names
 * a theme refuses); then 1 to 20 steps, the first ones perhaps before GTK
 * is set up (no display): icon_sets_use() (NULL, "default", built-in, user,
 * unknown, invalid names, the same twice), icon_sets_current(),
 * icon_sets_list(), icon_sets_user_dir(), the user folder changed (a set
 * made, emptied, removed, turned into a file). Compared: everything the
 * child logs: the results, the icon theme's search and resource paths
 * after each step and every message logged.
 *
 * usage: run <rounds> <seed> (DIFF_SHOW set: each round's log printed) */
#include "theme/icon_sets.h"

#include <gtk/gtk.h>
#include <glib/gstdio.h>
#include <sys/wait.h>
#include <unistd.h>

void c_icon_sets_use(const gchar* id);
const gchar* c_icon_sets_current(void);
gchar** c_icon_sets_list(void);
gchar* c_icon_sets_user_dir(void);

static GRand* rnd;
static GString* out;
static gchar* root;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static const gchar* const NAMES[] = {"mine", "desktop", "phosphor", "other", "empty", "plain", "bad name", "Mine2"};

static GLogWriterOutput on_log(GLogLevelFlags level, const GLogField* fields, gsize n, gpointer data) {
    (void)data;
    const gchar *domain = "-", *message = "";
    for (gsize i = 0; i < n; i++) {
        if (g_strcmp0(fields[i].key, "GLIB_DOMAIN") == 0) domain = fields[i].value;
        if (g_strcmp0(fields[i].key, "MESSAGE") == 0) message = fields[i].value;
    }
    /* The a11y bus and the like: not the module's */
    if (g_strcmp0(domain, "Gtk") == 0 || g_strcmp0(domain, "GLib-GIO") == 0 || g_strcmp0(domain, "Gdk") == 0) {
        return G_LOG_WRITER_HANDLED;
    }
    g_string_append_printf(out, "  log [%s %d %s]\n", domain, level & G_LOG_LEVEL_MASK, message);
    return G_LOG_WRITER_HANDLED;
}

static void write_file(const gchar* dir, const gchar* name) {
    gchar* p = g_build_filename(dir, name, NULL);
    g_file_set_contents(p, "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\"/>", -1, NULL);
    g_free(p);
}

static void remove_tree(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    if (d == NULL) {
        g_remove(path);
        return;
    }
    const gchar* e;
    while ((e = g_dir_read_name(d)) != NULL) {
        gchar* p = g_build_filename(path, e, NULL);
        remove_tree(p);
        g_free(p);
    }
    g_dir_close(d);
    g_rmdir(path);
}

/* A user set named name made one way or another */
static void make_set(const gchar* icons, const gchar* name) {
    gchar* dir = g_build_filename(icons, name, NULL);
    remove_tree(dir);
    switch (pick(5)) {
    case 0: g_file_set_contents(dir, "not a folder", -1, NULL); break;
    case 1: g_mkdir_with_parents(dir, 0755); break;
    case 2:
        g_mkdir_with_parents(dir, 0755);
        write_file(dir, "folder.svg");
        write_file(dir, "lookin-set-folder.png");
        break;
    default:
        g_mkdir_with_parents(dir, 0755);
        write_file(dir, "lookin-set-folder-symbolic.svg");
        if (pick(2)) write_file(dir, "lookin-set-edit-delete.svg");
        break;
    }
    g_free(dir);
}

static void dump_strv(const gchar* what, gchar** v) {
    g_string_append_printf(out, "  %s:", what);
    for (gsize i = 0; v != NULL && v[i] != NULL; i++) g_string_append_printf(out, " [%s]", v[i]);
    g_string_append_c(out, '\n');
}

static void dump_theme(void) {
    GdkDisplay* display = gdk_display_get_default();
    if (display == NULL) {
        g_string_append(out, "  no display\n");
        return;
    }
    GtkIconTheme* theme = gtk_icon_theme_get_for_display(display);
    gchar** search = gtk_icon_theme_get_search_path(theme);
    gchar** resources = gtk_icon_theme_get_resource_path(theme);
    dump_strv("search", search);
    dump_strv("resources", resources);
    g_strfreev(search);
    g_strfreev(resources);
}

/* One side of a round, in a child process: its log written to file */
static void side(gint k, guint32 seed, const gchar* file) {
    rnd = g_rand_new_with_seed(seed);
    out = g_string_new(NULL);
    g_log_set_writer_func(on_log, NULL, NULL);
    gchar* config = g_build_filename(root, "config", NULL);
    remove_tree(config);
    g_setenv("XDG_CONFIG_HOME", config, TRUE);
    g_setenv("GTK_A11Y", "none", TRUE);
    gchar* icons = g_build_filename(config, "lookinfiles", "icons", NULL);
    if (pick(6) != 0) {
        g_mkdir_with_parents(icons, 0755);
        for (gint n = pick(5); n > 0; n--) make_set(icons, NAMES[pick(G_N_ELEMENTS(NAMES))]);
    }
    gint before_init = pick(3) == 0 ? pick(3) : 0;
    gint steps = 1 + pick(20);
    for (gint step = 0; step < steps; step++) {
        if (step == before_init) gtk_init();
        gint what = pick(10);
        static const gchar* const IDS[] = {NULL,     "default", "desktop", "phosphor", "textmode", "mine",
                                           "other",  "empty",   "plain",   "bad name", "a/b",      "",
                                           "nope",   "Desktop", "Mine2",   "-x"};
        /* Half the time a name the user folder may hold */
        const gchar* id = pick(2) ? IDS[pick(G_N_ELEMENTS(IDS))] : NAMES[pick(G_N_ELEMENTS(NAMES))];
        const gchar* name = NAMES[pick(G_N_ELEMENTS(NAMES))];
        g_string_append_printf(out, "step %d what %d\n", step, what);
        if (what < 5) {
            (k == 0 ? c_icon_sets_use : icon_sets_use)(id);
        } else if (what == 5) {
            gchar** list = (k == 0 ? c_icon_sets_list : icon_sets_list)();
            dump_strv("list", list);
            g_strfreev(list);
        } else if (what == 6) {
            gchar* d = (k == 0 ? c_icon_sets_user_dir : icon_sets_user_dir)();
            g_string_append_printf(out, "  user dir %s\n", d);
            g_free(d);
        } else if (what < 9) {
            g_mkdir_with_parents(icons, 0755);
            make_set(icons, name);
        } else {
            gchar* dir = g_build_filename(icons, name, NULL);
            remove_tree(dir);
            g_free(dir);
        }
        const gchar* cur = (k == 0 ? c_icon_sets_current : icon_sets_current)();
        g_string_append_printf(out, "  current %s\n", cur != NULL ? cur : "(none)");
        dump_theme();
    }
    g_file_set_contents(file, out->str, (gssize)out->len, NULL);
    remove_tree(config);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    if (rounds == 0) return 0;
    if (g_getenv("DISPLAY") == NULL && g_getenv("WAYLAND_DISPLAY") == NULL) {
        g_printerr("no display: run under xvfb-run\n");
        return 2;
    }
    root = g_dir_make_tmp("icon-sets-XXXXXX", NULL);
    GRand* seeds = g_rand_new_with_seed((guint32)atoi(argv[2]));
    g_rand_int(seeds); /* the first draw of nearby seeds is alike */
    guint64 checks = 0, differences = 0;
    for (guint round = 0; round < rounds; round++) {
        guint32 seed = g_rand_int(seeds);
        gchar* logs[2];
        for (gint k = 0; k < 2; k++) {
            gchar* file = g_strdup_printf("%s/side%d", root, k);
            g_remove(file);
            pid_t pid = fork();
            if (pid == 0) {
                side(k, seed, file);
                exit(0);
            }
            gint status = 0;
            waitpid(pid, &status, 0);
            gchar* text = NULL;
            if (!g_file_get_contents(file, &text, NULL, NULL)) text = g_strdup("(no log)");
            logs[k] = g_strdup_printf("%s(exit %d)", text, status);
            g_free(text);
            g_free(file);
        }
        checks++;
        if (g_getenv("DIFF_SHOW") != NULL) g_print("round %u:\n%s\n", round, logs[1]);
        if (g_strcmp0(logs[0], logs[1]) != 0) {
            differences++;
            if (differences < 4) g_print("DIFF round %u\n  C:\n%.4000s\n  Rust:\n%.4000s\n", round, logs[0], logs[1]);
        }
        g_free(logs[0]);
        g_free(logs[1]);
    }
    remove_tree(root);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    return differences == 0 ? 0 : 1;
}

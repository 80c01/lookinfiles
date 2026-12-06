/* Differential test of frame_watch (tools/rust_difftest.sh
 * src/widgets/frame_watch.c), run under xvfb-run. The profile's start-up
 * ends once a process: each round runs the same random scenario twice, in
 * a child process with LOOKIN_PROFILE set to a file of its own, once with
 * the old C (c_frame_watch_attach) and once with the Rust, then compares
 * the two profile logs. The scenario: a window holding a drawing area,
 * watched before it is shown (or after it is realized: nothing then), then
 * steps: a redraw; a slow paint, update or layout (40 ms of work in the
 * draw function, a tick callback, a resize of the area); an update with
 * nothing to paint (an unpainted frame); hiding and showing the window;
 * waiting for the main loop to rest. The logs are normalized to what the
 * watch decides, not the times: each frame painted or not and, when one of
 * its phases took over 25 ms, which phases did (update, layout, paint); the
 * marks (first frame, startup done). Before the window rests (start-up)
 * only the first frame and the marks: fonts and caches make those frames
 * slow or not, and the start-up idle comes before or after a frame.
 *
 * usage: run <rounds> <seed> (SHOW=1: print the Rust log of each round) */
#include "widgets/frame_watch.h"
#include "core/profile.h"
#include "widget_dump.h"
#include <glib/gstdio.h>
#include <sys/wait.h>
#include <unistd.h>

void c_frame_watch_attach(GtkWidget* window);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) g_print("DIFF %s round %u\n  C:    %.2500s\n  Rust: %.2500s\n", what, round, c, r);
    }
}

static void busy(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
    }
}

static gboolean slow_draw, slow_tick, slow_layout;

static void on_draw(GtkDrawingArea* area, cairo_t* cr, int w, int h, gpointer data) {
    (void)area;
    (void)data;
    cairo_rectangle(cr, 0, 0, w, h);
    cairo_fill(cr);
    if (slow_draw) {
        slow_draw = FALSE;
        busy(40);
    }
}

static void on_resize(GtkDrawingArea* area, int w, int h, gpointer data) {
    (void)area;
    (void)w;
    (void)h;
    (void)data;
    if (slow_layout) {
        slow_layout = FALSE;
        busy(40);
    }
}

/* One frame of update: slow or not, then removed */
static gboolean on_tick(GtkWidget* w, GdkFrameClock* clock, gpointer data) {
    (void)w;
    (void)clock;
    (void)data;
    if (slow_tick) {
        slow_tick = FALSE;
        busy(40);
    }
    return G_SOURCE_REMOVE;
}

/* The main loop at rest: 150 ms without a frame (3 s at most) */
static gint frames;

static void on_frame(GdkFrameClock* clock, gpointer data) {
    (void)clock;
    (void)data;
    frames++;
}

static void rest(void) {
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    gint64 quiet = g_get_monotonic_time();
    gint seen = frames;
    while (g_get_monotonic_time() - quiet < 150 * 1000 && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        if (frames != seen) {
            seen = frames;
            quiet = g_get_monotonic_time();
        }
    }
}

/* The scenario of a round, in the child: the steps from seed */
static void scenario(guint32 seed, gboolean rust) {
    rnd = g_rand_new_with_seed(seed);
    g_rand_int(rnd); /* the first draw of close seeds is alike */
    g_setenv("GTK_A11Y", "none", TRUE);
    if (!gtk_init_check()) _exit(3);
    profile_init();
    GtkWidget* win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 200, 150);
    GtkWidget* area = gtk_drawing_area_new();
    gtk_drawing_area_set_draw_func(GTK_DRAWING_AREA(area), on_draw, NULL, NULL);
    g_signal_connect(area, "resize", G_CALLBACK(on_resize), NULL);
    gtk_window_set_child(GTK_WINDOW(win), area);
    gboolean late = pick(6) == 0;
    if (late) gtk_widget_realize(win);
    if (rust) frame_watch_attach(win);
    else c_frame_watch_attach(win);
    gtk_window_present(GTK_WINDOW(win));
    g_signal_connect(gtk_widget_get_frame_clock(win), "after-paint", G_CALLBACK(on_frame), NULL);
    rest();
    profile_log_text("-- shown");
    for (gint steps = pick(8); steps > 0; steps--) {
        switch (pick(7)) {
        case 0:
            profile_log_text("-- redraw");
            gtk_widget_queue_draw(area);
            break;
        case 1:
            profile_log_text("-- slow paint");
            slow_draw = TRUE;
            gtk_widget_queue_draw(area);
            break;
        case 2:
            profile_log_text("-- slow update");
            slow_tick = TRUE;
            gtk_widget_add_tick_callback(area, on_tick, NULL, NULL);
            break;
        case 3:
            profile_log_text("-- slow layout");
            slow_layout = TRUE;
            gtk_window_set_default_size(GTK_WINDOW(win), 200 + pick(100), 150 + pick(100));
            gtk_widget_queue_resize(area);
            break;
        case 4:
            profile_log_text("-- update only");
            gtk_widget_add_tick_callback(area, on_tick, NULL, NULL);
            break;
        case 5:
            profile_log_text("-- hide, show");
            gtk_widget_set_visible(win, FALSE);
            rest();
            gtk_widget_set_visible(win, TRUE);
            break;
        default:
            profile_log_text("-- rest");
            break;
        }
        rest();
    }
    gchar* end = g_strdup_printf("-- end (%s, %s frames)", late ? "attached late" : "attached", frames > 0 ? "some" : "no");
    profile_log_text(end);
    g_free(end);
    exit(0); /* not _exit(): the profile file is flushed at exit */
}

/* A phase "a.b ms" over 25 ms */
static gboolean big(const gchar* text, const gchar* name) {
    const gchar* at = strstr(text, name);
    return at != NULL && g_ascii_strtod(at + strlen(name) + 1, NULL) > 25.0;
}

/* The profile log reduced to the watch's decisions */
static gchar* normalized(const gchar* path) {
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) return g_strdup("(no log)");
    GString* out = g_string_new(NULL);
    gchar** lines = g_strsplit(text, "\n", -1);
    /* Before the window is at rest (start-up): fonts and caches make the
     * first frames slow or not, and the start-up idle runs before or after
     * an unpainted frame; only the first frame and the marks count */
    gboolean startup = TRUE, first = TRUE;
    for (gchar** line = lines; *line != NULL; line++) {
        gchar* l[1] = {*line};
        if (g_str_has_prefix(*l, "profile: ")) *l += strlen("profile: ");
        if (g_str_has_prefix(*l, "-- ")) startup = FALSE;
        if (startup && g_str_has_prefix(*l, "frame ")) {
            if (first) g_string_append(out, "frame\n");
            first = FALSE;
            continue;
        }
        if (g_str_has_prefix(*l, "-- ")) {
            g_string_append_printf(out, "%s\n", *l);
        } else if (g_str_has_prefix(*l, "mark ")) {
            const gchar* label = strchr(strchr(*l + 5, '+'), ' ');
            g_string_append_printf(out, "mark%s\n", label != NULL ? label : "?");
        } else if (g_str_has_prefix(*l, "frame ")) {
            g_string_append(out, "frame");
            if (strstr(*l, " unpainted") != NULL) g_string_append(out, " unpainted");
            const gchar* detail = strstr(*l, " (update ");
            if (detail != NULL) {
                if (big(detail, "update")) g_string_append(out, " slow-update");
                if (big(detail, "layout")) g_string_append(out, " slow-layout");
                if (big(detail, "paint")) g_string_append(out, " slow-paint");
            }
            g_string_append_c(out, '\n');
        }
    }
    g_strfreev(lines);
    g_free(text);
    return g_string_free(out, FALSE);
}

static gchar* run_side(guint32 seed, gboolean rust, const gchar* dir) {
    gchar* path = g_strdup_printf("%s/%s.log", dir, rust ? "rust" : "c");
    pid_t pid = fork();
    if (pid == 0) {
        g_setenv("LOOKIN_PROFILE", path, TRUE);
        scenario(seed, rust);
    }
    int status = 0;
    waitpid(pid, &status, 0);
    gchar* log = normalized(path);
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) {
        gchar* s = g_strdup_printf("status %d\n%s", status, log);
        g_free(log);
        log = s;
    }
    g_unlink(path);
    g_free(path);
    return log;
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    if (rounds == 0) return 0;
    GRand* seeds = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gchar* dir = g_dir_make_tmp("diff_frame_watch_XXXXXX", NULL);
    for (guint round = 0; round < rounds; round++) {
        guint32 seed = g_rand_int(seeds);
        gchar* c = run_side(seed, FALSE, dir);
        gchar* r = run_side(seed, TRUE, dir);
        if (g_getenv("SHOW") != NULL) g_print("round %u:\n%s", round, r);
        same("log", round, c, r);
        g_free(c);
        g_free(r);
    }
    g_rmdir(dir);
    g_free(dir);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(seeds);
    return differences == 0 ? 0 : 1;
}

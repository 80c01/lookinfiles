/* Differential test of latex_build (tools/rust_difftest.sh
 * src/latex/latex_build.c), on the frame of gtk_side.h.
 *
 * Each side: a folder of LaTeX sources: main documents (\documentclass,
 * with their PDF built or not), chapters (a magic "% !TEX root" comment,
 * a document of their folder or of the one above including them, none),
 * a subfolder, a .txt and a .TEX file; an AppData with editor tabs on some
 * of them (a text view each, the cursor on a random line), latex_sync
 * initialised at times: its after-build call then asks a fake "synctex"
 * first in PATH (it logs its folder and arguments, answers nothing) when
 * the PDF shown has SyncTeX data (every built PDF but stray.pdf has).
 * load_file_content() is a fake recording its calls (-Wl,--wrap).
 *
 * Random steps: latex_build_saved() of a path (.tex, .TEX, .txt, NULL;
 * NULL app) with compiling on save on or off (latex_saved_path set
 * before or not); latex_build_show_built() of a PDF (the one shown or
 * another, NULL), the preview state set before (raw, zoom, another file);
 * latex_build_show_pdf() of a tab's path (or another, .txt, NULL), once
 * or twice at once (the first cancelled), the last focused tab changed
 * before or after it ends, a PDF built or removed meanwhile;
 * latex_build_free() (with a search under way too) and again.
 * Compared after each step: latex_saved_path, the events emitted
 * (LATEX_SAVED, PREVIEW_STALE, STATUS_CHANGED), the fake's calls, the
 * preview state (path, name, raw, zoom, from editor), file_dirty, whether
 * the module's state exists, the synctex runs (waited for).
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=load_file_content"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "latex/latex_build.h"
#include "core/app_events.h"
#include "explorer/fs_watch.h"
#include "latex/latex_sync.h"
#include "preview/preview_state.h"
#include "gtk_side.h"

void c_latex_build_saved(AppData* app, const gchar* path);
void c_latex_build_show_pdf(AppData* app, const gchar* path);
void c_latex_build_show_built(AppData* app, const gchar* pdf);
void c_latex_build_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gchar* work;
static AppData* app;
static GtkWidget* win;
static gchar* synctex_log;

static const gchar* FAKE = "#!/bin/sh\necho \"$PWD/ $*\" >> \"$SYNCTEX_LOG\"\necho end >> \"$SYNCTEX_LOG\"\n";

#define N_TABS 4
static EditorTab tabs[N_TABS];

static const gchar* rel(const gchar* path) {
    if (path == NULL) return "(null)";
    gsize n = strlen(work);
    return strncmp(path, work, n) == 0 ? path + n : path;
}

void __wrap_load_file_content(AppData* a, const gchar* name, const gchar* full);
void __wrap_load_file_content(AppData* a, const gchar* name, const gchar* full) {
    (void)a;
    g_string_append_printf(events, "[load %s %s]", name, rel(full));
}

static void on_saved(AppData* a) {
    g_string_append_printf(events, "[LATEX_SAVED %s]", rel(a->latex_saved_path));
}
static void on_stale(AppData* a) {
    (void)a;
    g_string_append(events, "[PREVIEW_STALE]");
}
static void on_status(AppData* a) {
    (void)a;
    g_string_append(events, "[STATUS]");
}

static void write_file(const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(work, name, NULL);
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(path, text, -1, NULL);
    g_free(dir);
    g_free(path);
}

static const gchar* const SOURCES[][2] = {
    {"main.tex", "\\documentclass{article}\n\\begin{document}\n\\input{intro}\n\\end{document}\n"},
    {"intro.tex", "\\section{Intro}\nText.\n"},
    {"magic.tex", "% !TEX root = main.tex\n\\section{Magic}\n"},
    {"magic_missing.tex", "% !TEX root = nowhere\n\\section{M}\n"},
    {"other.tex", "\\documentclass{book}\n\\begin{document}\nx\n\\end{document}\n"},
    {"lonely.tex", "Just text.\n"},
    {"sub/chap.tex", "\\chapter{C}\n"},
    {"sub/doc.tex", "\\documentclass{report}\n\\begin{document}\n\\include{chap}\n\\end{document}\n"},
    {"up/inner/part.tex", "\\section{P}\n"},
    {"up/book.tex", "\\documentclass{book}\n\\begin{document}\n\\input{inner/part}\n\\end{document}\n"},
    {"notes.txt", "x"},
    {"UPPER.TEX", "\\documentclass{article}\n"},
};
static const gchar* const PDFS[] = {"main.pdf", "other.pdf", "sub/doc.pdf", "up/book.pdf", "stray.pdf"};

static void setup_files(void) {
    gchar* mine = g_strdup_printf("work%d/", gtk_side_me);
    work = g_build_filename(gtk_side_dir, mine, NULL);
    g_free(mine);
    for (guint i = 0; i < G_N_ELEMENTS(SOURCES); i++) write_file(SOURCES[i][0], SOURCES[i][1]);
    write_file("bin/synctex", FAKE);
    gchar* bin = g_build_filename(work, "bin", NULL);
    gchar* fake = g_build_filename(bin, "synctex", NULL);
    g_chmod(fake, 0755);
    g_free(fake);
    gchar* path = g_strdup_printf("%s:%s", bin, g_getenv("PATH"));
    g_setenv("PATH", path, TRUE);
    g_free(path);
    g_free(bin);
    synctex_log = g_build_filename(work, "synctex.log", NULL);
    g_setenv("SYNCTEX_LOG", synctex_log, TRUE);
}

/* The synctex runs started and ended */
static void run_counts(gint* started, gint* ended) {
    *started = *ended = 0;
    gchar* log = NULL;
    if (!g_file_get_contents(synctex_log, &log, NULL, NULL)) return;
    gchar** lines = g_strsplit(log, "\n", -1);
    for (gint k = 0; lines[k] != NULL; k++) {
        if (strcmp(lines[k], "end") == 0) {
            (*ended)++;
        } else if (lines[k][0] != '\0') {
            (*started)++;
        }
    }
    g_strfreev(lines);
    g_free(log);
}

/* The head of latex_sync's state (rust/lookin/src/latex/latex_sync.rs,
 * the same on both sides): whether a run is under way */
typedef struct {
    AppData* app;
    GtkWindow* window;
    gulong focus_handler;
    GtkTextBuffer* tracked;
    guint delay_id;
    GCancellable* running;
} SyncHead;

/* Only a shown PDF runs synctex (latex_sync_after_build) */
static gboolean may_sync;

/* Until every synctex run ended, latex_sync saw it end (a run asked while
 * one is under way waits for it, then is not made when its line was the
 * last one's), and nothing new started for 600 ms (a run's shell may be
 * slow to start under load), at most 5 s */
static void wait_quiet(void) {
    if (app->latex_sync == NULL) return;
    gint64 cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    gint last_started = -1, quiet = 0;
    while (g_get_monotonic_time() < cap) {
        gtk_side_wait(NULL, may_sync ? 150 : 20);
        gint started, ended;
        run_counts(&started, &ended);
        gboolean idle = ((SyncHead*)app->latex_sync)->running == NULL;
        quiet = idle && started == ended && started == last_started ? quiet + 1 : 0;
        last_started = started;
        if (quiet >= 4) return;
    }
}

/* The runs logged, the work folder as W/ (then forgotten) */
static void runs(GString* s) {
    gchar* log = NULL;
    g_file_get_contents(synctex_log, &log, NULL, NULL);
    gchar** lines = g_strsplit(log != NULL ? log : "", "\n", -1);
    GString* got = g_string_new(NULL);
    for (gint k = 0; lines[k] != NULL; k++) {
        if (lines[k][0] != '\0' && strcmp(lines[k], "end") != 0) g_string_append_printf(got, "%s|", lines[k]);
    }
    g_strfreev(lines);
    gchar** parts = g_strsplit(got->str, work, -1);
    g_string_free(got, TRUE);
    gchar* plain = g_strjoinv("W/", parts);
    g_strfreev(parts);
    g_string_append_printf(s, " synctex '%s'", plain);
    g_free(plain);
    g_free(log);
    g_unlink(synctex_log);
}

/* A PDF built, with its SyncTeX data (none for stray.pdf) */
static void build_pdf(const gchar* name) {
    write_file(name, "%PDF-1.5");
    if (strcmp(name, "stray.pdf") == 0) return;
    gchar* data = g_strdup(name);
    strcpy(data + strlen(data) - 4, ".syn");
    gchar* gz = g_strconcat(data, "ctex.gz", NULL);
    write_file(gz, "x");
    g_free(gz);
    g_free(data);
}

static gchar* path_of(const gchar* name) {
    return name != NULL ? g_build_filename(work, name, NULL) : NULL;
}

static const gchar* some_source(void) {
    gint i = gtk_side_pick(G_N_ELEMENTS(SOURCES) + 1);
    return i < (gint)G_N_ELEMENTS(SOURCES) ? SOURCES[i][0] : NULL;
}

static void toggle_pdf(GString* s) {
    const gchar* name = GTK_SIDE_SOME(PDFS);
    gchar* path = path_of(name);
    if (g_file_test(path, G_FILE_TEST_EXISTS)) {
        g_unlink(path);
        g_string_append_printf(s, " removed %s", name);
    } else {
        build_pdf(name);
        g_string_append_printf(s, " built %s", name);
    }
    g_free(path);
}

static void state(GString* s) {
    g_string_append_printf(s, " saved_path %s state %d dirty %d preview %s name %s raw %d zoom %.2f from_editor %d %s",
                           rel(app->latex_saved_path), app->latex_build != NULL, app->file_dirty,
                           rel(preview_state_path(app)), preview_state_name(app) != NULL ? preview_state_name(app) : "(null)",
                           preview_state_raw(app), preview_state_zoom(app), preview_state_from_editor(app), events->str);
    g_string_truncate(events, 0);
    runs(s);
}

/* The module's state, as both sides hold it (its search first) */
typedef struct {
    GCancellable* finding;
} BuildState;

/* Until the search ended (a worker reads the sources), at most 5 s */
static void wait_search(void) {
    gint64 cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (app->latex_build != NULL && ((BuildState*)app->latex_build)->finding != NULL &&
           g_get_monotonic_time() < cap) {
        gtk_side_wait(NULL, 2);
    }
    gtk_side_wait(NULL, 5);
}

static void step(GString* s) {
    may_sync = FALSE;
    switch (gtk_side_pick(10)) {
    case 0:
    case 1: {
        const gchar* name = some_source();
        gchar* path = path_of(name);
        app->settings.latex_on_save = gtk_side_pick(4) != 0;
        if (gtk_side_pick(4) == 0) {
            g_free(app->latex_saved_path);
            app->latex_saved_path = g_strdup("/before.tex");
        }
        g_string_append_printf(s, "saved %s on %d", name != NULL ? name : "(null)", app->settings.latex_on_save);
        CALL(latex_build_saved)(gtk_side_pick(10) == 0 ? NULL : app, path);
        g_free(path);
        break;
    }
    case 2:
    case 3: {
        gint k = gtk_side_pick(4);
        gchar* pdf = k == 0 ? g_strdup(preview_state_path(app)) : k == 3 ? NULL : path_of(GTK_SIDE_SOME(PDFS));
        if (gtk_side_pick(3) == 0) {
            preview_state_set_raw(app, TRUE);
            preview_state_set_zoom(app, 2.5);
            app->file_dirty = TRUE;
            g_string_append(s, "raw zoomed dirty ");
        }
        g_string_append_printf(s, "show_built %s", rel(pdf));
        may_sync = TRUE;
        CALL(latex_build_show_built)(gtk_side_pick(10) == 0 ? NULL : app, pdf);
        g_free(pdf);
        break;
    }
    case 4:
    case 5:
    case 6: {
        gint t = gtk_side_pick(N_TABS + 1);
        gchar* path = t < N_TABS ? g_strdup(tabs[t].path) : path_of(some_source());
        gint last = gtk_side_pick(N_TABS + 1);
        app->last_focused_editor = gtk_side_pick(4) != 0 ? (t < N_TABS ? &tabs[t] : NULL)
                                                         : (last < N_TABS ? &tabs[last] : NULL);
        g_string_append_printf(s, "show_pdf %s last %s", rel(path),
                               app->last_focused_editor != NULL ? rel(app->last_focused_editor->path) : "none");
        CALL(latex_build_show_pdf)(gtk_side_pick(10) == 0 ? NULL : app, path);
        may_sync = TRUE;
        if (gtk_side_pick(4) == 0) {
            /* Another at once: the first one's answer is dropped (not for
             * a file that is no LaTeX source) */
            gint u = gtk_side_pick(N_TABS + 2);
            gchar* then = u < N_TABS ? g_strdup(tabs[u].path) : path_of(u == N_TABS ? "notes.txt" : "UPPER.TEX");
            g_string_append_printf(s, " then %s", rel(then));
            CALL(latex_build_show_pdf)(app, then);
            g_free(then);
        }
        g_free(path);
        if (gtk_side_pick(5) == 0) {
            /* Freed while searching */
            CALL(latex_build_free)(app);
            g_string_append(s, " freed");
        }
        wait_search();
        break;
    }
    case 7:
        toggle_pdf(s);
        break;
    case 8: {
        static const gchar* const SHOWN[] = {"main.pdf", "other.pdf", "notes.txt", NULL};
        const gchar* name = GTK_SIDE_SOME(SHOWN);
        gchar* path = path_of(name);
        preview_state_set_file(app, path, name);
        preview_state_set_raw(app, gtk_side_pick(3) == 0);
        g_string_append_printf(s, "preview %s", name != NULL ? name : "(null)");
        g_free(path);
        break;
    }
    default:
        CALL(latex_build_free)(app);
        if (gtk_side_pick(2)) CALL(latex_build_free)(app);
        g_string_append(s, "free");
        break;
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    setup_files();
    static const gchar* const TAB_FILES[N_TABS] = {"main.tex", "magic.tex", "sub/chap.tex", "up/inner/part.tex"};
    for (guint r = 0; r < rounds; r++) {
        app = g_new0(AppData, 1);
        win = gtk_window_new();
        gtk_window_present(GTK_WINDOW(win));
        app->window = GTK_WINDOW(win);
        app->settings.latex_on_save = TRUE;
        app_events_subscribe(app, APP_EVENT_LATEX_SAVED, on_saved);
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        for (gint i = 0; i < N_TABS; i++) {
            memset(&tabs[i], 0, sizeof tabs[i]);
            tabs[i].path = path_of(gtk_side_pick(6) == 0 ? GTK_SIDE_SOME(TAB_FILES) : TAB_FILES[i]);
            tabs[i].buffer = gtk_text_buffer_new(NULL);
            gtk_text_buffer_set_text(tabs[i].buffer, "a\nb\nc\nd\ne\nf\ng\nh\n", -1);
            GtkTextIter at;
            gtk_text_buffer_get_iter_at_line(tabs[i].buffer, &at, gtk_side_pick(8));
            gtk_text_buffer_place_cursor(tabs[i].buffer, &at);
            tabs[i].view = g_object_ref_sink(gtk_text_view_new_with_buffer(tabs[i].buffer));
            app->editors = g_list_append(app->editors, &tabs[i]);
        }
        for (guint i = 0; i < G_N_ELEMENTS(PDFS); i++) {
            gchar* path = path_of(PDFS[i]);
            if (gtk_side_pick(2)) {
                build_pdf(PDFS[i]);
            } else {
                g_unlink(path);
            }
            g_free(path);
        }
        if (gtk_side_pick(4) != 0) latex_sync_init(app);
        GString* s = g_string_new(NULL);
        state(s);
        gchar* label = g_strdup_printf("round %u start", r);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 8 + gtk_side_pick(16);
        for (gint k = 0; k < steps; k++) {
            g_string_truncate(s, 0);
            step(s);
            monitor_file(app, NULL); /* its changes would come at their own time */
            wait_quiet(); /* when latex_sync is on */
            state(s);
            label = g_strdup_printf("round %u step %d", r, k);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        CALL(latex_build_free)(app);
        gtk_side_wait(NULL, 30); /* a cancelled search ends */
        latex_sync_free(app);
        monitor_file(app, NULL);
        preview_state_set_file(app, NULL, NULL);
        for (gint i = 0; i < N_TABS; i++) {
            g_free(tabs[i].path);
            g_object_unref(tabs[i].view);
            g_object_unref(tabs[i].buffer);
        }
        g_unlink(synctex_log);
        g_list_free(app->editors);
        app_events_free(app);
        gtk_window_destroy(GTK_WINDOW(win));
        g_free(app->preview_state);
        g_free(app);
        g_string_truncate(events, 0);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "latex_build", run);
}

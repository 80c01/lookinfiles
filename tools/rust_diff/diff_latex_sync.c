/* Differential test of latex_sync (tools/rust_difftest.sh
 * src/latex/latex_sync.c), on the frame of gtk_side.h (clicks through
 * XTest with xdotool).
 *
 * Each side: a window with three editor tabs (text views of LaTeX lines in
 * scrolled windows: doc.tex, ch.tex, at times a second view of doc.tex's
 * buffer marked passive, notes.txt) and the preview (a text view, its
 * buffer app->buffer) showing the real PDF preview (pdf.h, Rust on both
 * sides) of a PDF of six pages drawn with cairo. A fake "synctex" first
 * in PATH logs its folder and arguments, answers "view" with a page and height from the line asked
 * (nothing for some lines, slowly for others) and "edit" with an input
 * file (doc.tex, ch.tex, a missing file, none) and a line from the page.
 * editor_open_at is a fake recording its calls (-Wl,--wrap).
 *
 * Random steps: the focus put into a tab's view, the explorer or nowhere;
 * the cursor moved (at times twice, the second while "synctex view" runs);
 * the preview set to doc.pdf (SyncTeX data), nosync.pdf, a .tex, nothing,
 * raw or not; latex_sync_after_build() (last_focused_editor set at random);
 * the preview buffer changed; clicks on the preview with Ctrl, Ctrl+Shift,
 * Ctrl+Alt or none, at times twice quickly (the newer click wins);
 * a tab's view made passive or not, a tab dropped from app->editors;
 * latex_sync_free() then init again (with a new preview view: the old
 * gesture would point at the freed state), init twice, attach with a NULL
 * app or text view.
 * Compared after each step: the fake's calls, the preview's scroll position
 * (the places shown), the synctex runs (folder, arguments: the page and
 * point clicked), the focus and the messages logged.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=editor_open_at"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "latex/latex_sync.h"
#include "preview/pdf.h"
#include "preview/preview_state.h"
#include "gtk_side.h"

#include <cairo-pdf.h>

void c_latex_sync_init(AppData* app);
void c_latex_sync_attach_preview(AppData* app);
void c_latex_sync_after_build(AppData* app);
void c_latex_sync_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gchar* last_event;
static gint last_count;

/* The run of the same event written: "xN" when repeated, "+" when a
 * different place's show cut it (how many times the settling shows a
 * place before the next answer comes depends on its time) */
static void event_flush(const gchar* next) {
    if (last_event == NULL) return;
    g_string_append(events, last_event);
    if (last_count > 1) {
        gboolean cut = next != NULL && g_str_has_prefix(next, "[show") && g_str_has_prefix(last_event, "[show");
        if (cut) {
            g_string_append_c(events, '+');
        } else {
            g_string_append_printf(events, "x%d", last_count);
        }
    }
    g_clear_pointer(&last_event, g_free);
    last_count = 0;
}

static void event_add(gchar* text) {
    if (g_strcmp0(text, last_event) == 0) {
        last_count++;
        g_free(text);
        return;
    }
    event_flush(text);
    last_event = text;
    last_count = 1;
}

static void events_clear(void) {
    g_string_truncate(events, 0);
    g_clear_pointer(&last_event, g_free);
    last_count = 0;
}
static gchar* work;
static gchar* synctex_log;

#define N_TABS 4

typedef struct {
    EditorTab tab;
    GtkWidget* sw;
} View;

static AppData* app;
static GtkWidget* box;
static GtkWidget* explorer;
static GtkWidget* preview_sw;
static View views[N_TABS];
static gint64 built_at;
static gboolean listed[N_TABS];

/* The path relative to the work folder */
static const gchar* rel(const gchar* path) {
    if (path == NULL) return "(null)";
    gsize n = strlen(work);
    return strncmp(path, work, n) == 0 ? path + n : path;
}

EditorTab* __wrap_editor_open_at(AppData* a, const gchar* path, gint line, gint index);
EditorTab* __wrap_editor_open_at(AppData* a, const gchar* path, gint line, gint index) {
    (void)a;
    EditorTab* found = NULL;
    for (gint i = 0; i < N_TABS && found == NULL; i++) {
        if (views[i].tab.view != NULL && g_strcmp0(views[i].tab.path, path) == 0) found = &views[i].tab;
    }
    event_add(g_strdup_printf("[open %s %d %d -> %s]", rel(path), line, index,
                              found != NULL ? rel(found->path) : "none"));
    return found;
}

static const gchar* const LINES[] = {"\\section{One}", "Some text here.", "  \\begin{itemize}", "  \\item a",
                                     "  \\end{itemize}", "", "More text ＷＩＤＥ.", "\\end{document}"};

static void write_file(const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(work, name, NULL);
    g_file_set_contents(path, text, -1, NULL);
    g_free(path);
}

/* The synctex runs started and ended (the log is kept) */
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

static GtkWidget* win;

/* Until nothing is under way: every synctex run ended and nothing new
 * started for 1 s (the pause before asking and the settling shows of a
 * place are shorter, a run can take its time to start on a loaded
 * machine); at most 10 s */
static void wait_quiet(void) {
    gint64 cap = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    gint last_started = -1, quiet = 0;
    while (g_get_monotonic_time() < cap) {
        gtk_side_wait(win, 250);
        gint started, ended;
        run_counts(&started, &ended);
        quiet = started == ended && started == last_started ? quiet + 1 : 0;
        last_started = started;
        if (quiet >= 4) return;
    }
}

/* Until a new synctex run started (TRUE), at most ms */
static gboolean wait_started(gint before, gint ms) {
    gint64 cap = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < cap) {
        gtk_side_wait(NULL, 5);
        gint started, ended;
        run_counts(&started, &ended);
        if (started > before) return TRUE;
    }
    return FALSE;
}

static const gchar* FAKE =
    "#!/bin/sh\n"
    "echo \"$PWD/ $*\" >> \"$SYNCTEX_LOG\"\n"
    "if [ \"$1\" = view ]; then\n"
    "  line=${3%%%%:*}\n"
    "  case $((line %% 5)) in 0) echo end >> \"$SYNCTEX_LOG\"; exit 0;; 1) sleep 0.3;; esac\n"
    "  echo 'This is SyncTeX command line utility'\n"
    "  echo 'SyncTeX result begin'\n"
    "  echo \"Output:$5\"\n"
    "  echo \"Page:$((line %% 3 + 1))\"\n"
    "  echo 'x:72.0'\n"
    "  echo \"y:$((line * 13)).5\"\n"
    "  echo 'SyncTeX result end'\n"
    "else\n"
    "  sleep 1\n"
    "  page=${3%%%%:*}\n"
    "  case $((page %% 4)) in 0) f=doc.tex;; 1) f=ch.tex;; 2) f=missing.tex;; 3) echo end >> \"$SYNCTEX_LOG\"; exit 0;; esac\n"
    "  echo 'SyncTeX result begin'\n"
    "  echo 'Output:x.pdf'\n"
    "  echo \"Input:%s/$f\"\n"
    "  echo \"Line:$((page * 3 + 1))\"\n"
    "  echo 'Column:-1'\n"
    "  echo 'SyncTeX result end'\n"
    "fi\n"
    "echo end >> \"$SYNCTEX_LOG\"\n";

static void setup_files(void) {
    gchar* mine = g_strdup_printf("work%d/", gtk_side_me); /* the sides share gtk_side_dir */
    work = g_build_filename(gtk_side_dir, mine, NULL);
    g_free(mine);
    gchar* bin = g_build_filename(work, "bin", NULL);
    g_mkdir_with_parents(bin, 0700);
    /* Input relative to the PDF's folder (canonicalized there) */
    gchar* fake = g_build_filename(bin, "synctex", NULL);
    gchar* text = g_strdup_printf(FAKE, ".");
    g_file_set_contents(fake, text, -1, NULL);
    g_chmod(fake, 0755);
    g_free(text);
    g_free(fake);
    gchar* path = g_strdup_printf("%s:%s", bin, g_getenv("PATH"));
    g_setenv("PATH", path, TRUE);
    g_free(path);
    g_free(bin);
    synctex_log = g_build_filename(work, "synctex.log", NULL);
    g_setenv("SYNCTEX_LOG", synctex_log, TRUE);
    write_file("doc.tex", "x");
    write_file("ch.tex", "x");
    write_file("notes.txt", "x");
    /* doc.pdf: six A4 pages */
    gchar* pdf = g_build_filename(work, "doc.pdf", NULL);
    cairo_surface_t* surface = cairo_pdf_surface_create(pdf, 595, 842);
    cairo_pdf_surface_set_metadata(surface, CAIRO_PDF_METADATA_CREATE_DATE, "2020-01-01T00:00:00");
    cairo_t* cr = cairo_create(surface);
    for (gint p = 0; p < 6; p++) {
        cairo_rectangle(cr, 50, 50 + p * 100, 300, 60);
        cairo_fill(cr);
        cairo_show_page(cr);
    }
    cairo_destroy(cr);
    cairo_surface_finish(surface);
    cairo_surface_destroy(surface);
    g_free(pdf);
    write_file("doc.synctex.gz", "x");
    write_file("nosync.pdf", "%PDF");
}

static void view_new(gint i, GtkTextBuffer* shared) {
    static const gchar* const NAMES[N_TABS] = {"doc.tex", "ch.tex", "doc.tex", "notes.txt"};
    View* v = &views[i];
    memset(v, 0, sizeof *v);
    v->tab.app = app;
    v->tab.path = g_build_filename(work, NAMES[i], NULL);
    if (shared != NULL) {
        v->tab.buffer = g_object_ref(shared);
        v->tab.view_passive = TRUE;
    } else {
        v->tab.buffer = gtk_text_buffer_new(NULL);
        GString* s = g_string_new(NULL);
        gint n = 10 + gtk_side_pick(40);
        for (gint k = 0; k < n; k++) g_string_append_printf(s, "%s%s", k > 0 ? "\n" : "", GTK_SIDE_SOME(LINES));
        gtk_text_buffer_set_text(v->tab.buffer, s->str, -1);
        g_string_free(s, TRUE);
    }
    v->tab.view = gtk_text_view_new_with_buffer(v->tab.buffer);
    v->sw = gtk_scrolled_window_new();
    gtk_widget_set_size_request(v->sw, 150, 200);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(v->sw), v->tab.view);
    gtk_box_append(GTK_BOX(box), v->sw);
    listed[i] = TRUE;
    app->editors = g_list_append(app->editors, &v->tab);
}

static void view_free(gint i) {
    View* v = &views[i];
    if (v->tab.view == NULL) return;
    app->editors = g_list_remove(app->editors, &v->tab);
    if (app->last_focused_editor == &v->tab) app->last_focused_editor = NULL;
    gtk_box_remove(GTK_BOX(box), v->sw);
    v->tab.view = NULL;
    g_clear_object(&v->tab.buffer);
    g_free(v->tab.path);
    v->tab.path = NULL;
    listed[i] = FALSE;
}

/* The preview's text */
static gchar* preview_text(void) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(app->buffer, &a, &b);
    return gtk_text_buffer_get_text(app->buffer, &a, &b, FALSE);
}

/* A new preview view showing doc.pdf, its six pages rendered (10 s at most) */
static void preview_new(void) {
    if (preview_sw != NULL) gtk_box_remove(GTK_BOX(box), preview_sw);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    preview_sw = gtk_scrolled_window_new();
    gtk_widget_set_size_request(preview_sw, 200, 300);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(preview_sw), app->text_view);
    gtk_box_append(GTK_BOX(box), preview_sw);
    gchar* pdf = g_build_filename(work, "doc.pdf", NULL);
    render_pdf_preview(app, "doc.pdf", pdf);
    g_free(pdf);
    gint64 cap = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    gchar* text = preview_text();
    while (strstr(text, "Page 6 of 6") == NULL && g_get_monotonic_time() < cap) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
        g_free(text);
        text = preview_text();
    }
    g_free(text);
    if (win != NULL) gtk_side_wait(win, 50);
}

static void state(GString* s) {
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(win));
    const gchar* where = "none";
    for (gint i = 0; i < N_TABS; i++) {
        if (views[i].tab.view != NULL && focus == views[i].tab.view) where = views[i].tab.path;
    }
    if (focus == explorer) where = "explorer";
    if (focus != NULL && focus == app->text_view) where = "preview";
    g_string_append_printf(s, " focus %s", rel(where));
    gchar* log = NULL;
    g_file_get_contents(synctex_log, &log, NULL, NULL);
    gchar** lines = g_strsplit(log != NULL ? log : "", "\n", -1);
    GString* runs = g_string_new(NULL);
    for (gint k = 0; lines[k] != NULL; k++) {
        if (lines[k][0] != '\0' && strcmp(lines[k], "end") != 0) g_string_append_printf(runs, "%s\n", lines[k]);
    }
    g_strfreev(lines);
    gchar** parts = g_strsplit(runs->str, work, -1);
    g_string_free(runs, TRUE);
    gchar* plain = g_strjoinv("W/", parts);
    g_strfreev(parts);
    g_strdelimit(plain, "\n", '|');
    g_string_append_printf(s, " synctex '%s'", plain);
    g_free(plain);
    g_free(log);
    g_unlink(synctex_log);
    event_flush(NULL);
    g_string_append_printf(s, " %s", events->str);
    events_clear();
    GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(app->text_view));
    g_string_append_printf(s, " scroll %.0f of %.0f", gtk_adjustment_get_value(vadj), gtk_adjustment_get_upper(vadj));
}

static void click_preview(GString* s) {
    static const gchar* const MODS[] = {"ctrl", "ctrl", "ctrl", "ctrl+shift", "ctrl+alt", ""};
    const gchar* mods = GTK_SIDE_SOME(MODS);
    gint x = 5 + gtk_side_pick(150), y = gtk_side_pick(280);
    gint wx, wy;
    if (!gtk_widget_get_mapped(app->text_view) || !gtk_side_window_point(app->text_view, x, y, &wx, &wy)) {
        g_string_append(s, " not mapped");
        return;
    }
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    gtk_side_xdotool(win, move);
    gtk_side_wait(win, 20);
    if (*mods != '\0') {
        const gchar* down[] = {"keydown", mods, NULL};
        gtk_side_xdotool(win, down);
    }
    gint times = gtk_side_pick(4) == 0 ? 2 : 1;
    for (gint t = 0; t < times; t++) {
        gint started, ended;
        run_counts(&started, &ended);
        const gchar* click[] = {"click", "1", NULL};
        gtk_side_xdotool(win, click);
        if (times == 2 && t == 0) {
            /* The second while the first one's run (1 s) is under way, past
             * the double click time */
            wait_started(started, 1000);
            gtk_side_wait(win, 450);
        } else {
            gtk_side_wait(win, 30);
        }
    }
    if (*mods != '\0') {
        const gchar* up[] = {"keyup", mods, NULL};
        gtk_side_xdotool(win, up);
    }
    g_string_append_printf(s, " click '%s' %d,%d x%d", mods, x, y, times);
    g_free(sx);
    g_free(sy);
}

static gint move_cursor(gint i, GString* s) {
    View* v = &views[i];
    GtkTextIter it;
    gint line = gtk_side_pick(gtk_text_buffer_get_line_count(v->tab.buffer));
    gtk_text_buffer_get_iter_at_line(v->tab.buffer, &it, line);
    gtk_text_buffer_place_cursor(v->tab.buffer, &it);
    g_string_append_printf(s, " cursor %d line %d", i, line);
    return line;
}

static void step(GString* s) {
    gint what = gtk_side_pick(16);
    switch (what) {
    case 0:
    case 1: {
        gint i = gtk_side_pick(N_TABS);
        if (views[i].tab.view != NULL) {
            gtk_widget_grab_focus(views[i].tab.view);
            g_string_append_printf(s, "focus %d", i);
        } else {
            g_string_append(s, "focus none");
        }
        break;
    }
    case 2:
        gtk_widget_grab_focus(gtk_side_pick(2) ? explorer : app->text_view);
        g_string_append(s, "focus away");
        break;
    case 3:
    case 4:
    case 5: {
        gint i = gtk_side_pick(N_TABS);
        GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(win));
        for (gint k = 0; k < N_TABS && gtk_side_pick(4) != 0; k++) {
            if (views[k].tab.view != NULL && views[k].tab.view == focus) i = k; /* mostly the focused tab */
        }
        if (gtk_side_pick(3) == 0 && views[i].tab.view != NULL) {
            gtk_widget_grab_focus(views[i].tab.view);
            g_string_append_printf(s, "focus %d", i);
        }
        if (views[i].tab.view == NULL) {
            g_string_append(s, "cursor none");
            break;
        }
        gint started, ended;
        run_counts(&started, &ended);
        gint line = move_cursor(i, s);
        if (gtk_side_pick(3) == 0) {
            /* Again while a slow run (its line + 1 is 1 modulo 5) is under
             * way, else once all is quiet */
            if (!wait_started(started, 600) || line % 5 != 0) wait_quiet();
            move_cursor(i, s);
            if (gtk_side_pick(2)) {
                gtk_side_wait(win, 20);
                move_cursor(i, s);
            }
        }
        wait_quiet();
        break;
    }
    case 6:
    case 7: {
        static const gchar* const PDFS[] = {"doc.pdf", "doc.pdf", "doc.pdf", "nosync.pdf", "doc.tex", NULL};
        const gchar* name = PDFS[gtk_side_pick(G_N_ELEMENTS(PDFS))];
        gchar* path = name != NULL ? g_build_filename(work, name, NULL) : NULL;
        preview_state_set_file(app, path, name);
        gboolean raw = gtk_side_pick(5) == 0;
        preview_state_set_raw(app, raw);
        g_string_append_printf(s, "preview %s raw %d", name != NULL ? name : "(none)", raw);
        g_free(path);
        break;
    }
    case 8: {
        gint i = gtk_side_pick(N_TABS + 1);
        app->last_focused_editor = i < N_TABS && views[i].tab.view != NULL ? &views[i].tab : NULL;
        g_string_append_printf(s, "after_build last %d", i);
        CALL(latex_sync_after_build)(app);
        built_at = g_get_monotonic_time();
        wait_quiet();
        break;
    }
    case 9: {
        /* Not about when the pages stop being followed (4 s after a
         * compilation): the steps take their own time */
        gint64 since = g_get_monotonic_time() - built_at;
        if (since > 3 * G_USEC_PER_SEC && since < 5500000) gtk_side_wait(win, (gint)((5500000 - since) / 1000));
        GtkTextIter end;
        gtk_text_buffer_get_end_iter(app->buffer, &end);
        gtk_text_buffer_insert(app->buffer, &end, "more\n", -1);
        g_string_append(s, "preview changed");
        wait_quiet();
        break;
    }
    case 10:
    case 11:
        g_string_append(s, "click");
        click_preview(s);
        wait_quiet();
        break;
    case 12: {
        gint i = gtk_side_pick(N_TABS);
        if (views[i].tab.view != NULL) {
            if (gtk_side_pick(3) == 0) {
                /* Hidden: its view has no height (the cursor's height then a default) */
                gboolean shown = !gtk_widget_get_visible(views[i].sw);
                gtk_widget_set_visible(views[i].sw, shown);
                g_string_append_printf(s, "shown %d %d", i, shown);
            } else {
                views[i].tab.view_passive = !views[i].tab.view_passive;
                g_string_append_printf(s, "passive %d %d", i, views[i].tab.view_passive);
            }
        }
        break;
    }
    case 13: {
        gint i = gtk_side_pick(N_TABS);
        if (views[i].tab.view != NULL && gtk_side_pick(2)) {
            if (listed[i]) {
                app->editors = g_list_remove(app->editors, &views[i].tab);
            } else {
                app->editors = g_list_append(app->editors, &views[i].tab);
            }
            listed[i] = !listed[i];
            g_string_append_printf(s, "listed %d %d", i, listed[i]);
        } else if (views[i].tab.view != NULL) {
            if (!listed[i]) app->editors = g_list_append(app->editors, &views[i].tab);
            view_free(i);
            g_string_append_printf(s, "closed %d", i);
        } else {
            view_new(i, i == 2 && views[0].tab.view != NULL ? views[0].tab.buffer : NULL);
            g_string_append_printf(s, "opened %d", i);
        }
        break;
    }
    case 14: {
        gint how = gtk_side_pick(4);
        if (how == 0) {
            CALL(latex_sync_free)(app);
            preview_new();
            CALL(latex_sync_init)(app);
            CALL(latex_sync_attach_preview)(app);
            g_string_append(s, "reinit");
        } else if (how == 1) {
            CALL(latex_sync_init)(app);
            g_string_append(s, "init again");
        } else if (how == 2) {
            CALL(latex_sync_attach_preview)(NULL);
            CALL(latex_sync_free)(NULL);
            g_string_append(s, "NULL app");
        } else {
            CALL(latex_sync_free)(app);
            GtkWidget* tv = app->text_view;
            app->text_view = NULL;
            CALL(latex_sync_init)(app);
            CALL(latex_sync_attach_preview)(app);
            app->text_view = tv;
            preview_new();
            CALL(latex_sync_attach_preview)(app);
            g_string_append(s, "reinit no view");
        }
        wait_quiet();
        break;
    }
    default: {
        /* Typing in the focused tab (the cursor moves with the text) */
        GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(win));
        if (GTK_IS_TEXT_VIEW(focus) && focus != app->text_view) {
            gtk_text_buffer_insert_at_cursor(gtk_text_view_get_buffer(GTK_TEXT_VIEW(focus)), "x\n", -1);
            g_string_append(s, "typed");
            wait_quiet();
        } else {
            g_string_append(s, "typed nowhere");
        }
        break;
    }
    }
    gtk_side_wait(win, 30);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    setup_files();
    for (guint r = 0; r < rounds; r++) {
        built_at = 0;
        app = g_new0(AppData, 1);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 900, 400);
        box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        explorer = gtk_button_new_with_label("files");
        gtk_box_append(GTK_BOX(box), explorer);
        gtk_window_set_child(GTK_WINDOW(win), box);
        preview_sw = NULL;
        preview_state_set_detected(app, FILE_KIND_PDF, NULL, NULL);
        for (gint i = 0; i < N_TABS; i++) {
            views[i].tab.view = NULL;
            if (i == 2 && gtk_side_pick(2)) continue;
            view_new(i, i == 2 ? views[0].tab.buffer : NULL);
        }
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 100);
        preview_new();
        GString* s = g_string_new(NULL);
        if (gtk_side_pick(6) == 0) {
            CALL(latex_sync_init)(app); /* no window yet: nothing */
            g_string_append_printf(s, "init without window %d", app->latex_sync != NULL);
        }
        app->window = GTK_WINDOW(win);
        CALL(latex_sync_init)(app);
        CALL(latex_sync_attach_preview)(app);
        g_string_append_printf(s, " init %d", app->latex_sync != NULL);
        if (gtk_side_pick(4) != 0) {
            gchar* pdf = g_build_filename(work, "doc.pdf", NULL);
            preview_state_set_file(app, pdf, "doc.pdf");
            g_free(pdf);
        }
        state(s);
        gchar* label = g_strdup_printf("round %u start", r);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 6 + gtk_side_pick(10);
        for (gint k = 0; k < steps; k++) {
            g_string_truncate(s, 0);
            step(s);
            state(s);
            label = g_strdup_printf("round %u step %d", r, k);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        CALL(latex_sync_free)(app);
        wait_quiet(); /* cancelled runs end */
        for (gint i = 0; i < N_TABS; i++) {
            if (views[i].tab.view != NULL && !listed[i]) app->editors = g_list_append(app->editors, &views[i].tab);
            view_free(i);
        }
        if (app->preview_cancellable != NULL) g_cancellable_cancel(app->preview_cancellable);
        gtk_side_wait(win, 50);
        gtk_window_destroy(GTK_WINDOW(win));
        win = NULL;
        g_clear_object(&app->preview_cancellable);
        preview_state_set_file(app, NULL, NULL);
        g_list_free(app->editors);
        g_free(app->preview_state);
        g_free(app);
        app = NULL;
        gtk_side_wait(NULL, 20);
        events_clear();
        g_unlink(synctex_log);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "latex_sync", run);
}

/* Differential test of task_run (tools/rust_difftest.sh src/tasks/task_run.c,
 * EXTRA_LDFLAGS="-Wl,--wrap=code_diag_set_task -Wl,--wrap=latex_build_show_built
 * -Wl,--wrap=editor_watch_before_save -Wl,--wrap=editor_tab_write
 * -Wl,--wrap=editor_tab_label_update -Wl,--wrap=g_get_user_config_dir
 * -Wl,--wrap=git_tab_page -Wl,--wrap=editor_open_at"), on the frame of
 * gtk_side.h.
 *
 * Each side writes the same projects under its own folder (DIFF_DIR/files<k>,
 * "@" in what is compared) and keeps its tasks.ini in a folder of its own
 * (g_get_user_config_dir() wrapped). Each round: a project with a tasks
 * file (.lookinfiles/tasks.toml: commands through the shell printing lines
 * a built-in pattern or the task's matcher reads, exit statuses, a long
 * line, a line without newline, a long sleep, a program not found, an
 * environment variable, a folder of its own, one of them the default), or
 * a Makefile, or a broken tasks file, or no build file; a LaTeX document
 * whose "latexmk" is a script of the side (its .log written with errors,
 * warnings and bad boxes, its PDF or none); edited tabs of files of the
 * project or of a sibling folder sharing its name's start (saved first or
 * not). Random steps: F7 (task_run_again, from the
 * Build page at times), Shift+F7 (task_run_choose; the list filtered and a
 * task run, or Escape), task_run_build_then() (with the Build page focused
 * at times), Ctrl+F7 (a task running or none: the long one started then
 * stopped, stopped twice), a LaTeX document saved (task_run_latex_saved),
 * the explorer's folder changed, the Build page's Run Again and Stop, F8,
 * task_run_free(); a list left open is dismissed. After each step the
 * side waits until nothing runs nor is searched. Compared after each step: the notices given, the Build
 * page (header with its times masked, output, rows), the dialog shown, the
 * diagnostics published, the PDF shown, the saves, the waits told, the
 * tasks.ini of the side (its sections sorted); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "tasks/task_run.h"
#include "tasks/task_page.h"
#include "code/code_diag.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "editor/editor_modes.h"
#include "editor/editor_watch.h"
#include "latex/latex_build.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <sys/stat.h>

void c_task_run_again(AppData* app);
void c_task_run_build_then(AppData* app, TaskRunDoneFunc done, gpointer data);
void c_task_run_choose(AppData* app);
gboolean c_task_run_stop(AppData* app);
void c_task_run_latex_saved(AppData* app);
void c_task_run_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;
static gchar* side_dir;    /* DIFF_DIR/files<k>: "@" in what is compared */
static gchar* config_dir;  /* DIFF_DIR/config<k> */
static gboolean save_ok, write_ok;

const gchar* __wrap_g_get_user_config_dir(void);
const gchar* __wrap_g_get_user_config_dir(void) {
    return config_dir;
}

/* text with side_dir as "@" and the times as "T" */
static gchar* masked(const gchar* text) {
    gchar** parts = g_strsplit(text != NULL ? text : "(null)", side_dir, -1);
    gchar* joined = g_strjoinv("@", parts);
    g_strfreev(parts);
    static GRegex* re;
    if (re == NULL) re = g_regex_new("[0-9]+(\\.[0-9]+)? ?(ms|s)\\b|[0-9]+m [0-9]+s|[0-9]+h [0-9]+m", 0, 0, NULL);
    gchar* out = g_regex_replace_literal(re, joined, -1, 0, "T", 0, NULL);
    g_free(joined);
    return out;
}

void __wrap_code_diag_set_task(AppData* app, const GPtrArray* entries);
void __wrap_code_diag_set_task(AppData* app, const GPtrArray* entries) {
    g_string_append_printf(calls, "[diag %d", app != NULL);
    if (entries == NULL) g_string_append(calls, " NULL");
    for (guint i = 0; entries != NULL && i < entries->len; i++) {
        const CodeDiagEntry* e = g_ptr_array_index(entries, i);
        g_string_append_printf(calls, " (%s %d:%d-%d:%d %d %s %s)", e->path, e->diag.line, e->diag.column,
                               e->diag.end_line, e->diag.end_column, e->diag.severity, e->diag.message,
                               e->diag.source);
    }
    g_string_append_c(calls, ']');
}

void __wrap_latex_build_show_built(AppData* app, const gchar* pdf);
void __wrap_latex_build_show_built(AppData* app, const gchar* pdf) {
    g_string_append_printf(calls, "[pdf %d %s]", app != NULL, pdf);
}

EditorWatchSaveAction __wrap_editor_watch_before_save(AppData* app, EditorTab* tab);
EditorWatchSaveAction __wrap_editor_watch_before_save(AppData* app, EditorTab* tab) {
    g_string_append_printf(calls, "[before save %d %s]", app != NULL, tab->name);
    return save_ok ? EDITOR_WATCH_SAVE_OK : EDITOR_WATCH_SAVE_OK + 1;
}

gboolean __wrap_editor_tab_write(EditorTab* tab, const gchar* path, GError** error);
gboolean __wrap_editor_tab_write(EditorTab* tab, const gchar* path, GError** error) {
    g_string_append_printf(calls, "[write %s %s]", tab->name, path);
    if (!write_ok) g_set_error(error, G_FILE_ERROR, G_FILE_ERROR_ACCES, "denied");
    return write_ok;
}

void __wrap_editor_tab_label_update(EditorTab* tab);
void __wrap_editor_tab_label_update(EditorTab* tab) {
    g_string_append_printf(calls, "[label %s]", tab->name);
}

GtkWidget* __wrap_git_tab_page(AppData* app);
GtkWidget* __wrap_git_tab_page(AppData* app) {
    (void)app;
    return NULL;
}

EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index);
EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index) {
    g_string_append_printf(calls, "[open %d %s %d %d]", app != NULL, path, line, index);
    return NULL;
}

static void on_status(AppData* app) {
    guint serial = 0;
    const gchar* text = app_notice_get(app, NULL, &serial);
    g_string_append_printf(calls, "[notice %s]", text != NULL ? text : "NULL");
}

static void on_files(AppData* app) {
    (void)app;
    g_string_append(calls, "[files changed]");
}

static void on_done(AppData* app, TaskRunResult result, gpointer data) {
    g_string_append_printf(calls, "[done %d %d %s]", app != NULL, result, (const gchar*)data);
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    gchar* project;
    GtkWidget* other; /* a focusable widget out of the Build page */
} World;

static GtkWidget* dialog_of(World* w) {
    gint n = widget_dump_count(w->win, APP_TYPE_DIALOG);
    return n > 0 ? widget_dump_nth(w->win, APP_TYPE_DIALOG, n - 1) : NULL;
}

static gboolean running(World* w) {
    GtkWidget* page = w->app->build_page;
    if (page == NULL || !gtk_widget_has_css_class(page, "task-build")) return FALSE;
    return gtk_widget_get_sensitive(widget_dump_nth(page, GTK_TYPE_BUTTON, 1));
}

/* Until nothing runs nor is searched: a notice given since start (or the
 * list shown, or none expected), the Build page idle, nothing new a while */
static void wait_done(World* w, guint start, gboolean expect) {
    gint64 end = g_get_monotonic_time() + 20 * G_USEC_PER_SEC;
    gint64 quiet_since = g_get_monotonic_time();
    guint last = start;
    while (g_get_monotonic_time() < end) {
        while (g_main_context_iteration(NULL, FALSE)) {}
        guint serial = 0;
        const gchar* text = app_notice_get(w->app, NULL, &serial);
        if (serial != last) {
            last = serial;
            quiet_since = g_get_monotonic_time();
        }
        gboolean told = !expect || serial != start || dialog_of(w) != NULL;
        gboolean busy = running(w) || (text != NULL && g_str_has_prefix(text, "Running "));
        if (told && !busy && g_get_monotonic_time() - quiet_since > 250000) break;
        g_usleep(5000);
    }
    gtk_side_wait(w->win, 50);
}

static gint cmp_str(const void* a, const void* b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkWidget* page = w->app->build_page;
    g_string_append_printf(s, "build page %d running %d\n", page != NULL, running(w));
    if (page != NULL && gtk_widget_has_css_class(page, "task-build")) {
        GtkWidget* header = widget_dump_nth(page, GTK_TYPE_LABEL, 0);
        g_string_append_printf(s, "header %s\n", gtk_label_get_label(GTK_LABEL(header)));
        GtkWidget* tv = widget_dump_nth(page, GTK_TYPE_TEXT_VIEW, 0);
        GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(tv));
        GtkTextIter a, b;
        gtk_text_buffer_get_bounds(buf, &a, &b);
        gchar* text = gtk_text_buffer_get_text(buf, &a, &b, TRUE);
        gsize len = strlen(text);
        g_string_append_printf(s, "output %d lines %" G_GSIZE_FORMAT " bytes: %.2000s\n",
                               gtk_text_buffer_get_line_count(buf), len, text);
        g_free(text);
        GtkWidget* list = widget_dump_nth(page, GTK_TYPE_LIST_VIEW, 0);
        GtkSelectionModel* m = gtk_list_view_get_model(GTK_LIST_VIEW(list));
        g_string_append_printf(s, "%u rows, selected %u\n", g_list_model_get_n_items(G_LIST_MODEL(m)),
                               gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(m)));
        /* The rows' texts (the list shows only some) */
        gint n = widget_dump_count(list, GTK_TYPE_LABEL);
        for (gint i = 0; i < n; i++) {
            GtkWidget* l = widget_dump_nth(list, GTK_TYPE_LABEL, i);
            g_string_append_printf(s, "row %s\n", gtk_label_get_label(GTK_LABEL(l)));
        }
    }
    GtkWidget* d = dialog_of(w);
    if (d != NULL) {
        gchar* dump = widget_dump(d);
        g_string_append(s, dump);
        g_free(dump);
    }
    return g_string_free(s, FALSE);
}

static void record(World* w, const gchar* label, GString* s) {
    gchar* st = state(w);
    g_string_append(s, st);
    g_free(st);
    gchar* path = g_build_filename(config_dir, "lookinfiles", "tasks.ini", NULL);
    gchar* ini = NULL;
    g_file_get_contents(path, &ini, NULL, NULL);
    if (ini != NULL) {
        /* Its sections sorted: written in the order of a hash table of the
         * side's paths */
        gchar** parts = g_strsplit(ini, "\n[", -1);
        guint n = g_strv_length(parts);
        for (guint i = 1; i < n; i++) {
            gchar* p = g_strconcat("[", parts[i], NULL);
            g_free(parts[i]);
            parts[i] = p;
        }
        if (n > 0 && !g_str_has_suffix(parts[n - 1], "\n")) {
            gchar* p = g_strconcat(parts[n - 1], "\n", NULL);
            g_free(parts[n - 1]);
            parts[n - 1] = p;
        }
        qsort(parts, n, sizeof(gchar*), cmp_str);
        gchar* sorted = g_strjoinv("\n", parts);
        g_strfreev(parts);
        g_free(ini);
        ini = sorted;
    }
    g_string_append_printf(s, "tasks.ini %s\n", ini != NULL ? ini : "(none)");
    g_free(ini);
    g_free(path);
    g_string_append_printf(s, "calls %s\n", calls->str);
    g_string_truncate(calls, 0);
    /* Out of the messages: GTK's debug ones (one per frame drawn: the
     * machine's timing, on both sides) */
    static GRegex* noise;
    if (noise == NULL) noise = g_regex_new("\\[log 128 [^\\]]*\\]", 0, 0, NULL);
    gchar* kept = g_regex_replace_literal(noise, gtk_side_log->str, -1, 0, "", 0, NULL);
    g_string_assign(gtk_side_log, kept);
    g_free(kept);
    gchar* all = masked(s->str);
    gtk_side_record(label, all);
    g_free(all);
    g_string_truncate(s, 0);
}

static void write_text(const gchar* dir, const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(dir, name, NULL);
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0755);
    if (!g_file_set_contents(path, text, -1, NULL)) g_printerr("not written: %s\n", name);
    g_free(parent);
    g_free(path);
}

static const gchar* const LINES[] = {
    "echo building",
    "echo 'src/a.c:3:4: error: bad thing'",
    "echo 'src/b.c:5: warning: meh'",
    "echo 'src/c.c:7:1: note: here'",
    "echo \"$PWD/src/d.c:9:2: error: absolute\"",
    "echo '/elsewhere/e.c:1:1: warning: outside'",
    "printf 'no newline'",
    "echo 'ERR at lib/x.py line 12: custom'",
    "echo '   '",
    "echo 'thread main panicked at src/main.rs:4:5:'",
    "echo 'oops'",
    "echo \"é ü <b>&\"",
    "echo $FOO",
    /* Past the longest line: cut once it is read past it, the newline
     * later (the reads' cuts are the machine's: the same lines on both
     * sides) */
    "head -c 70000 /dev/zero | tr '\\\\0' x; sleep 0.3; echo",
    "echo error: plain",
};

/* A task of the tasks file: a few lines of output, then an exit status */
static void task_text(GString* t, gint i) {
    g_string_append_printf(t, "[[task]]\nname = \"t%d", i);
    if (gtk_side_pick(3) == 0) g_string_append(t, " <b>&");
    g_string_append(t, "\"\n");
    switch (gtk_side_pick(10)) {
    case 0:
        g_string_append(t, "command = \"echo start; sleep 4; echo never\"\n");
        return;
    case 1:
        g_string_append(t, "args = [\"no-such-program-xyz\", \"a\"]\n");
        return;
    case 2:
        g_string_append(t, "args = [\"printf\", \"a\\\\nsrc/a.c:1:2: error: x\\\\nlast\"]\n");
        return;
    default: break;
    }
    GString* cmd = g_string_new(NULL);
    for (gint n = gtk_side_pick(6); n > 0; n--) {
        g_string_append(cmd, GTK_SIDE_SOME(LINES));
        g_string_append(cmd, "; ");
    }
    g_string_append_printf(cmd, "exit %d", gtk_side_pick(3) == 0 ? gtk_side_pick(3) : 0);
    gchar* esc = g_strescape(cmd->str, NULL);
    g_string_append_printf(t, "command = \"%s\"\n", esc);
    g_free(esc);
    g_string_free(cmd, TRUE);
    if (gtk_side_pick(4) == 0) g_string_append(t, "cwd = \"sub\"\n");
    if (gtk_side_pick(4) == 0) g_string_append(t, "env = { FOO = \"bar baz\" }\n");
    if (gtk_side_pick(4) == 0) {
        g_string_append(t, "matcher = '^ERR at (?<file>[^ ]+) line (?<line>\\d+): (?<message>.*)$'\n");
    }
    if (gtk_side_pick(6) == 0) g_string_append(t, "default = true\n");
}

/* The LaTeX of the side: its log and PDF as the document asks
 * (% log: lines, % pdf: yes) */
static void write_latexmk(const gchar* bin) {
    write_text(bin, "latexmk",
          "#!/bin/sh\n"
          "for a; do f=$a; done\n"
          "case \"$1\" in -C) echo cleaned; exit 0;; esac\n"
          "stem=${f%.tex}\n"
          "echo \"Latexmk: compiling $f\"\n"
          "sed -n 's/^% log: //p' \"$f\" > \"$stem.log\"\n"
          "grep -q '^% pdf: yes' \"$f\" && echo pdf > \"$stem.pdf\"\n"
          "grep -q '^% fail' \"$f\" && exit 12\n"
          "exit 0\n");
    gchar* path = g_build_filename(bin, "latexmk", NULL);
    g_chmod(path, 0755);
    g_free(path);
}

static const gchar* const LOG_LINES[] = {
    "./doc.tex:12: Undefined control sequence.",
    "LaTeX Warning: Reference `x' on page 1 undefined on input line 7.",
    "Overfull \\hbox (12.0pt too wide) in paragraph at lines 3--4",
    "! LaTeX Error: File `missing.sty' not found.",
    "(./chap.tex",
    "./chap.tex:3: Missing $ inserted.",
    ")",
    "Underfull \\vbox (badness 10000) has occurred while \\output is active",
    "Package hyperref Warning: Token not allowed on input line 9.",
};

static void write_project(World* w, guint round) {
    w->project = g_strdup_printf("%s/r%u/proj", side_dir, round);
    g_mkdir_with_parents(w->project, 0755);
    gchar* sub = g_build_filename(w->project, "sub", NULL);
    g_mkdir_with_parents(sub, 0755);
    g_free(sub);
    switch (gtk_side_pick(8)) {
    case 0:
        write_text(w->project, "Makefile", ".PHONY: all test\nall:\n\t@echo 'src/a.c:3:4: error: from make'; exit 2\n"
                                      "test:\n\t@echo testing\n");
        break;
    case 1:
        write_text(w->project, ".lookinfiles/tasks.toml", "[[task]]\nname = broken\n");
        break;
    case 2:
        break; /* no build file */
    default: {
        GString* t = g_string_new(NULL);
        for (gint i = 0, n = 1 + gtk_side_pick(6); i < n; i++) task_text(t, i);
        write_text(w->project, ".lookinfiles/tasks.toml", t->str);
        g_string_free(t, TRUE);
        break;
    }
    }
    /* A LaTeX document */
    GString* tex = g_string_new("\\documentclass{article}\n");
    for (gint n = gtk_side_pick(5); n > 0; n--) g_string_append_printf(tex, "%% log: %s\n", GTK_SIDE_SOME(LOG_LINES));
    if (gtk_side_pick(3) != 0) g_string_append(tex, "% pdf: yes\n");
    if (gtk_side_pick(4) == 0) g_string_append(tex, "% fail\n");
    g_string_append(tex, "\\begin{document}x\\end{document}\n");
    write_text(w->project, "doc.tex", tex->str);
    g_string_free(tex, TRUE);
    write_text(w->project, "notes/loose.tex", "just text\n");
}

static void add_tab(World* w, const gchar* rel, gboolean modified, gboolean is_buffer) {
    EditorTab* tab = g_new0(EditorTab, 1);
    /* "+x": the project's path followed by x (a sibling folder sharing its prefix) */
    tab->path = rel[0] == '+' ? g_strconcat(w->project, rel + 1, NULL) : g_build_filename(w->project, rel, NULL);
    tab->name = g_path_get_basename(tab->path);
    tab->is_buffer = is_buffer;
    tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_modified(tab->buffer, modified);
    w->app->editors = g_list_append(w->app->editors, tab);
}

static void free_tabs(World* w) {
    for (GList* l = w->app->editors; l != NULL; l = l->next) {
        EditorTab* tab = l->data;
        g_free(tab->path);
        g_free(tab->name);
        g_object_unref(tab->buffer);
        g_free(tab);
    }
    g_list_free(w->app->editors);
    w->app->editors = NULL;
}

static guint serial_of(World* w) {
    guint serial = 0;
    app_notice_get(w->app, NULL, &serial);
    return serial;
}

/* Focus in the Build page (its list), or out of it */
static void focus_page(World* w, gboolean in) {
    GtkWidget* page = w->app->build_page;
    if (in && page != NULL && gtk_widget_get_root(page) != NULL) {
        gtk_widget_grab_focus(widget_dump_nth(page, GTK_TYPE_LIST_VIEW, 0));
    } else {
        gtk_widget_grab_focus(w->other);
    }
}

static gboolean key(GtkWidget* wd, guint keyval) {
    GListModel* list = gtk_widget_observe_controllers(wd);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, 0, &handled);
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

/* The list of Shift+F7: filtered, then a task run or Escape */
static void answer_list(World* w, GString* s) {
    GtkWidget* d = dialog_of(w);
    if (d == NULL) return;
    GtkWidget* entry = widget_dump_nth(d, GTK_TYPE_SEARCH_ENTRY, 0);
    static const gchar* const FILTERS[] = {"", "t1", "t2", "<b>", "make", "latexmk", "zz", "t0"};
    const gchar* f = GTK_SIDE_SOME(FILTERS);
    gtk_editable_set_text(GTK_EDITABLE(entry), f);
    gtk_side_wait(w->win, 300);
    for (gint n = gtk_side_pick(3); n > 0; n--) key(entry, GDK_KEY_Down);
    gboolean escape = gtk_side_pick(5) == 0;
    g_string_append_printf(s, " filter %s %s", f, escape ? "escape" : "enter");
    if (escape) key(entry, GDK_KEY_Escape);
    else g_signal_emit_by_name(entry, "activate");
    /* Nothing matched: the list stays, closed here */
    if (dialog_of(w) != NULL) {
        g_string_append(s, " (closed)");
        app_dialog_dismiss_top(GTK_WINDOW(w->win));
    }
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    side_dir = g_strdup_printf("%s/files%d", gtk_side_dir, gtk_side_me);
    config_dir = g_strdup_printf("%s/config%d", gtk_side_dir, gtk_side_me);
    g_mkdir_with_parents(config_dir, 0755);
    gchar* bin = g_strdup_printf("%s/bin", side_dir);
    g_mkdir_with_parents(bin, 0755);
    write_latexmk(bin);
    gchar* path = g_strdup_printf("%s:%s", bin, g_getenv("PATH"));
    g_setenv("PATH", path, TRUE);
    g_free(path);
    g_unsetenv("FOO");
    for (guint round = 0; round < rounds; round++) {
        World* w = g_new0(World, 1);
        w->app = g_malloc0(sizeof(AppData));
        AppData* app = w->app;
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
        write_project(w, round);
        app->settings.task_save_first = gtk_side_pick(3) != 0;
        save_ok = gtk_side_pick(4) != 0;
        write_ok = gtk_side_pick(4) != 0;
        w->win = gtk_window_new();
        app->window = GTK_WINDOW(w->win);
        gtk_window_set_default_size(GTK_WINDOW(w->win), 900, 600);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        w->other = gtk_button_new_with_label("other");
        gtk_box_append(GTK_BOX(box), w->other);
        app->notebook = gtk_notebook_new();
        gtk_widget_set_vexpand(app->notebook, TRUE);
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("page"), gtk_label_new("tab"));
        gtk_box_append(GTK_BOX(box), app->notebook);
        gtk_window_set_child(GTK_WINDOW(w->win), app_dialog_window_overlay_new(box));
        gtk_window_present(GTK_WINDOW(w->win));
        static const gchar* const BASES[] = {"", "sub", "notes", "../.."};
        app->base_dir = g_build_filename(w->project, GTK_SIDE_SOME(BASES), NULL);
        for (gint n = gtk_side_pick(4); n > 0; n--) {
            static const gchar* const TABS[] = {"src/a.c", "sub/b.c", "../out.c", "doc.tex", "src/c.c", "+2/d.c"};
            add_tab(w, GTK_SIDE_SOME(TABS), gtk_side_pick(3) != 0, gtk_side_pick(6) == 0);
        }
        gtk_side_wait(w->win, 100);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(w, label, s);
        g_free(label);
        gint steps = 3 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(13);
            g_string_append_printf(s, "step %d: ", what);
            if (dialog_of(w) != NULL) {
                /* The list left open (no task matched): closed */
                g_string_append(s, "(list dismissed) ");
                app_dialog_dismiss_top(GTK_WINDOW(w->win));
                gtk_side_wait(w->win, 30);
            }
            guint start = serial_of(w);
            gboolean expect = TRUE;
            switch (what) {
            case 0:
            case 1:
            case 2: {
                gboolean in = gtk_side_pick(4) == 0;
                focus_page(w, in);
                g_string_append_printf(s, "F7 (in the page %d)", in);
                CALL(task_run_again)(gtk_side_pick(20) == 0 ? NULL : app);
                break;
            }
            case 3:
            case 4:
                g_string_append(s, "Shift+F7");
                focus_page(w, FALSE);
                CALL(task_run_choose)(app);
                wait_done(w, start, TRUE);
                answer_list(w, s);
                start = serial_of(w);
                break;
            case 5: {
                gboolean in = gtk_side_pick(3) == 0;
                focus_page(w, in);
                const gchar* name = gtk_side_pick(2) ? "a" : "b";
                g_string_append_printf(s, "build then %s (in the page %d)", name, in);
                CALL(task_run_build_then)(app, on_done, (gpointer)name);
                if (gtk_side_pick(4) == 0) {
                    g_string_append(s, " and again");
                    CALL(task_run_build_then)(app, on_done, "again");
                }
                break;
            }
            case 6: {
                /* The long task when there is one (only it: a short one
                 * would end before the stop or not, by the machine's
                 * timing), then stopped */
                g_string_append(s, "long then stop");
                focus_page(w, FALSE);
                CALL(task_run_choose)(app);
                wait_done(w, start, TRUE);
                GtkWidget* d = dialog_of(w);
                if (d != NULL) {
                    GtkWidget* entry = widget_dump_nth(d, GTK_TYPE_SEARCH_ENTRY, 0);
                    gtk_editable_set_text(GTK_EDITABLE(entry), "sleep 4");
                    gtk_side_wait(w->win, 300);
                    g_signal_emit_by_name(entry, "activate");
                    if (dialog_of(w) != NULL) app_dialog_dismiss_top(GTK_WINDOW(w->win));
                }
                gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
                while (!running(w) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
                gtk_side_wait(w->win, 100 + gtk_side_pick(200));
                gint n = 1 + gtk_side_pick(2);
                for (gint k = 0; k < n; k++) {
                    gboolean r = CALL(task_run_stop)(app);
                    g_string_append_printf(s, " stop %d", r);
                }
                start = serial_of(w);
                expect = FALSE;
                break;
            }
            case 7: {
                gboolean r = CALL(task_run_stop)(gtk_side_pick(10) == 0 ? NULL : app);
                g_string_append_printf(s, "stop: %d", r);
                expect = FALSE;
                break;
            }
            case 8: {
                static const gchar* const DOCS[] = {"doc.tex", "notes/loose.tex", "missing.tex", NULL};
                const gchar* doc = GTK_SIDE_SOME(DOCS);
                g_string_append_printf(s, "latex saved %s", doc != NULL ? doc : "NULL");
                g_free(app->latex_saved_path);
                app->latex_saved_path = doc != NULL ? g_build_filename(w->project, doc, NULL) : NULL;
                CALL(task_run_latex_saved)(app);
                expect = doc != NULL;
                break;
            }
            case 9: {
                static const gchar* const BASES2[] = {"", "sub", "notes", "../..", "src"};
                g_free(app->base_dir);
                app->base_dir = g_build_filename(w->project, GTK_SIDE_SOME(BASES2), NULL);
                g_string_append_printf(s, "base %s", app->base_dir);
                expect = FALSE;
                break;
            }
            case 10: {
                GtkWidget* page = app->build_page;
                if (page == NULL || !gtk_widget_has_css_class(page, "task-build")) {
                    g_string_append(s, "no page");
                    expect = FALSE;
                    break;
                }
                gint k = gtk_side_pick(2);
                GtkWidget* b = widget_dump_nth(page, GTK_TYPE_BUTTON, k);
                g_string_append_printf(s, "page button %d sensitive %d", k, gtk_widget_get_sensitive(b));
                g_signal_emit_by_name(b, "clicked");
                expect = k == 0;
                break;
            }
            case 11: {
                gboolean fwd = gtk_side_pick(2);
                gboolean r = task_page_step(app, fwd);
                g_string_append_printf(s, "F8 %d: %d", fwd, r);
                expect = FALSE;
                break;
            }
            default:
                g_string_append(s, "free");
                CALL(task_run_free)(gtk_side_pick(10) == 0 ? NULL : app);
                expect = FALSE;
                break;
            }
            wait_done(w, start, expect);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(w, label, s);
            g_free(label);
        }
        CALL(task_run_free)(app);
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(w->win));
        gtk_side_wait(NULL, 30);
        free_tabs(w);
        g_free(app->base_dir);
        g_free(app->latex_saved_path);
        g_free(w->project);
        g_free(w);
        /* app stays: a page or a run may still point at it */
    }
    g_free(bin);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "task_run", run);
}

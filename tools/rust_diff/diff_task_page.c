/* Differential test of task_page (tools/rust_difftest.sh
 * src/tasks/task_page.c, EXTRA_LDFLAGS="-Wl,--wrap=editor_open_at
 * -Wl,--wrap=editor_remove_page -Wl,--wrap=editor_page_show_context_menu
 * -Wl,--wrap=git_tab_page"), on the frame of gtk_side.h.
 *
 * Each round: a window with the preview notebook (pages before it: a Git
 * page, the references, the search results, drawn) and an editor notebook
 * beside it, two workspaces, the header's actions set (or not). Random
 * steps: a task begun (label, folder under the home folder or not, in
 * front or not), output appended (lines, a partial one, at times past the
 * limit of lines), messages added (one or a few: kind, file under the
 * folder or not or none, line, column, output line, at times about the
 * last line shown), the run finished (success, status, stopped, time,
 * counts), output then finished at once, F8 / Shift+F8 (one to three in a
 * row, at times after a few messages), the page presented, a workspace hidden / shown / removed, the page
 * opened, closed, closed when shown (the focus in it, or another page
 * current), a header button clicked, a middle or right click on its tab
 * (the menu's Close called at times), a row activated, the page moved to
 * the editor notebook and back, another page made current, a run's
 * reference dropped. Compared after each step (the output shown first):
 * the widget tree of the window's content, the pages of both notebooks,
 * the page of the app and of each workspace, the output's text, the
 * list's selection, the calls (actions, editor_open_at,
 * editor_remove_page, the tab menu); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "tasks/task_page.h"
#include "editor/editor.h"
#include "gtk_side.h"

void c_task_page_set_actions(TaskPageAction run_again, TaskPageAction stop);
GtkWidget* c_task_page_begin(AppData* app, const gchar* label, const gchar* dir, gboolean front);
void c_task_page_present(GtkWidget* page);
void c_task_page_append_output(GtkWidget* page, const gchar* text);
void c_task_page_add_message(GtkWidget* page, const TaskMessage* msg);
void c_task_page_finish(GtkWidget* page, gboolean success, gint status, gboolean stopped, gint64 usec,
                        guint errors, guint warnings);
gboolean c_task_page_step(AppData* app, gboolean forward);
void c_task_page_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_task_page_workspace_shown(AppData* app, VirtualLayout* ws);
void c_task_page_workspace_removed(AppData* app, VirtualLayout* ws);
GtkWidget* c_task_page_open(AppData* app);
void c_task_page_close(AppData* app);
gboolean c_task_page_close_shown(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;
static GtkWidget* git_page;
static gboolean menu_closes;

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* editor_nb;
    GtkWidget* preview; /* app->notebook, or another one when it is NULL */
    GPtrArray* runs; /* the pages task_page_begin() returned (owned refs) */
    gchar* dir;
} World;

EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index);
EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index) {
    g_string_append_printf(calls, "[open %d %s %d %d]", app != NULL, path, line, index);
    return NULL;
}

void __wrap_editor_remove_page(AppData* app, GtkWidget* child);
void __wrap_editor_remove_page(AppData* app, GtkWidget* child) {
    (void)app;
    GtkWidget* nb = gtk_widget_get_ancestor(gtk_widget_get_parent(child), GTK_TYPE_NOTEBOOK);
    g_string_append_printf(calls, "[remove page %d]", nb != NULL);
    if (nb != NULL) gtk_notebook_remove_page(GTK_NOTEBOOK(nb), gtk_notebook_page_num(GTK_NOTEBOOK(nb), child));
}

void __wrap_editor_page_show_context_menu(AppData* app, GtkWidget* child, GtkWidget* target,
                                          EditorPageCloseFunc on_close, gpointer data);
void __wrap_editor_page_show_context_menu(AppData* app, GtkWidget* child, GtkWidget* target,
                                          EditorPageCloseFunc on_close, gpointer data) {
    g_string_append_printf(calls, "[menu %d %d %d %d]", app != NULL, child == app->build_page,
                           GTK_IS_WIDGET(target), on_close != NULL);
    if (menu_closes && on_close != NULL) on_close(child, data);
}

GtkWidget* __wrap_git_tab_page(AppData* app);
GtkWidget* __wrap_git_tab_page(AppData* app) {
    (void)app;
    return git_page;
}

static void act_again(AppData* app) {
    g_string_append_printf(calls, "[run again %d]", app != NULL);
}

static void act_stop(AppData* app) {
    g_string_append_printf(calls, "[stop %d]", app != NULL);
}

static void dump_notebook(GString* s, const gchar* name, GtkWidget* nb, World* w) {
    g_string_append_printf(s, "%s:", name);
    for (gint i = 0; i < gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb)); i++) {
        GtkWidget* p = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), i);
        gint run = -1;
        for (guint k = 0; k < w->runs->len; k++) {
            if (g_ptr_array_index(w->runs, k) == p) run = (gint)k;
        }
        g_string_append_printf(s, " %s%s%s(run %d reorder %d detach %d)",
                               p == w->app->build_page ? "BUILD" : G_OBJECT_TYPE_NAME(p),
                               i == gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)) ? "*" : "",
                               gtk_widget_has_css_class(p, "task-build") ? "+" : "", run,
                               gtk_notebook_get_tab_reorderable(GTK_NOTEBOOK(nb), p),
                               gtk_notebook_get_tab_detachable(GTK_NOTEBOOK(nb), p));
    }
    g_string_append_c(s, '\n');
}

/* The Build page as the app sees it, else the last one begun */
static GtkWidget* some_page(World* w) {
    if (w->app->build_page != NULL) return w->app->build_page;
    return w->runs->len > 0 ? g_ptr_array_index(w->runs, w->runs->len - 1) : NULL;
}

static void dump_page(GString* s, GtkWidget* page) {
    if (page == NULL || !gtk_widget_has_css_class(page, "task-build")) return;
    GtkWidget* tv = widget_dump_nth(page, GTK_TYPE_TEXT_VIEW, 0);
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(tv));
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    gchar* text = gtk_text_buffer_get_text(buf, &a, &b, TRUE);
    gsize len = strlen(text);
    g_string_append_printf(s, "output %d lines %" G_GSIZE_FORMAT " bytes: %.300s ... %s\n",
                           gtk_text_buffer_get_line_count(buf), len, text, len > 200 ? text + len - 200 : "");
    g_free(text);
    gtk_text_buffer_get_iter_at_mark(buf, &a, gtk_text_buffer_get_insert(buf));
    g_string_append_printf(s, "cursor line %d\n", gtk_text_iter_get_line(&a));
    GtkWidget* list = widget_dump_nth(page, GTK_TYPE_LIST_VIEW, 0);
    GtkSelectionModel* m = gtk_list_view_get_model(GTK_LIST_VIEW(list));
    g_string_append_printf(s, "%u rows, selected %u autoselect %d\n", g_list_model_get_n_items(G_LIST_MODEL(m)),
                           gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(m)),
                           gtk_single_selection_get_autoselect(GTK_SINGLE_SELECTION(m)));
    GtkWidget* header = widget_dump_nth(page, GTK_TYPE_LABEL, 0);
    g_string_append_printf(s, "header %s\n", gtk_label_get_label(GTK_LABEL(header)));
}

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    dump_notebook(s, "preview", w->preview, w);
    dump_notebook(s, "editor", w->editor_nb, w);
    g_string_append_printf(s, "build page %d ws %d %d\n", w->app->build_page != NULL,
                           w->app->workspaces[0].build_page != NULL, w->app->workspaces[1].build_page != NULL);
    dump_page(s, some_page(w));
    for (gint k = 0; k < 2; k++) {
        if (w->app->workspaces[k].build_page != NULL) dump_page(s, w->app->workspaces[k].build_page);
    }
    return g_string_free(s, FALSE);
}

static void record(World* w, const gchar* label, GString* s) {
    gtk_side_wait(w->win, 150); /* the output's batch shown */
    gchar* st = state(w);
    g_string_append(s, st);
    g_free(st);
    /* (not the window: its tooltip comes and goes with the X pointer) */
    gchar* dump = widget_dump(gtk_window_get_child(GTK_WINDOW(w->win)));
    g_string_append(s, dump);
    g_free(dump);
    g_string_append_printf(s, "calls %s\n", calls->str);
    g_string_truncate(calls, 0);
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

static const gchar* const LABELS[] = {"make", "make -j8 test", "cargo build", "<b>npm</b> run & x", "tests"};
static const gchar* const LINES[] = {"cc -c a.c", "a.c:3:4: error: bad", "", "   warning: x  ", "é ü",
                                     "ok", "<tag> & stuff", "\tindented"};

static gchar* some_dir(World* w) {
    switch (gtk_side_pick(4)) {
    case 0: return g_strdup(g_get_home_dir());
    case 1: return g_build_filename(g_get_home_dir(), "proj", NULL);
    case 2: return g_strconcat(g_get_home_dir(), "x", NULL); /* not under it */
    default: return g_strdup(w->dir);
    }
}

static gchar* some_output(void) {
    GString* t = g_string_new(NULL);
    if (gtk_side_pick(15) == 0) {
        for (gint i = 0; i < 6700; i++) g_string_append(t, "line a\nline b\nline c\n");
        return g_string_free(t, FALSE);
    }
    for (gint n = gtk_side_pick(6); n > 0; n--) {
        g_string_append(t, GTK_SIDE_SOME(LINES));
        g_string_append_c(t, '\n');
    }
    if (gtk_side_pick(4) == 0) g_string_append(t, "partial");
    return g_string_free(t, FALSE);
}

static void add_message(World* w, GtkWidget* page, GString* s) {
    TaskMessage m = {0};
    m.kind = (TaskMsgKind)gtk_side_pick(3);
    gchar* file = NULL;
    switch (gtk_side_pick(5)) {
    case 0: break;
    case 1: file = g_build_filename(w->dir, "src", "a.c", NULL); break;
    case 2: file = g_strconcat(w->dir, "x/b.c", NULL); break;
    case 3: file = g_strdup("/elsewhere/c.c"); break;
    default: file = g_build_filename(w->dir, "<m&>.c", NULL); break;
    }
    m.file = file;
    m.line = gtk_side_pick(3) == 0 ? 0 : 1 + gtk_side_pick(300);
    m.column = gtk_side_pick(2) == 0 ? 0 : gtk_side_pick(80);
    m.text = (gchar*)GTK_SIDE_SOME(LINES);
    m.output_line = (guint)gtk_side_pick(40);
    gboolean near_end = gtk_side_pick(3) == 0;
    gint off = gtk_side_pick(3);
    if (near_end && page != NULL && gtk_widget_has_css_class(page, "task-build")) {
        /* at times about the last line of the output shown */
        GtkWidget* tv = widget_dump_nth(page, GTK_TYPE_TEXT_VIEW, 0);
        gint n = gtk_text_buffer_get_line_count(gtk_text_view_get_buffer(GTK_TEXT_VIEW(tv)));
        m.output_line = (guint)MAX(0, n - 2 + off);
    }
    g_string_append_printf(s, "message %d %s %d %d %u", m.kind, file != NULL ? file : "NULL", m.line, m.column,
                           m.output_line);
    CALL(task_page_add_message)(gtk_side_pick(10) == 0 ? NULL : page, gtk_side_pick(20) == 0 ? NULL : &m);
    g_free(file);
}

static void finish(GtkWidget* page, GString* s) {
    gboolean success = gtk_side_pick(2), stopped = gtk_side_pick(4) == 0;
    gint status = gtk_side_pick(4) - 1;
    gint64 usec = (gint64)gtk_side_pick(100000) * (gtk_side_pick(2) ? 1000 : 1);
    guint errors = gtk_side_pick(3) == 0 ? (guint)gtk_side_pick(4) : 0;
    guint warnings = gtk_side_pick(3) == 0 ? (guint)gtk_side_pick(4) : 0;
    g_string_append_printf(s, "finish %d %d %d %" G_GINT64_FORMAT " %u %u", success, status, stopped, usec, errors,
                           warnings);
    CALL(task_page_finish)(page, success, status, stopped, usec, errors, warnings);
}

/* A click handler of the tab label (button) */
static void tab_click(GtkWidget* label, guint button, GString* s) {
    GListModel* list = gtk_widget_observe_controllers(label);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button) {
            g_string_append_printf(s, " button %u", button);
            g_signal_emit_by_name(c, button == GDK_BUTTON_MIDDLE ? "released" : "pressed", 1, 3.0, 3.0);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World* w = g_new0(World, 1);
        w->app = g_malloc0(sizeof(AppData));
        w->runs = g_ptr_array_new_with_free_func(g_object_unref);
        w->dir = g_build_filename(g_get_home_dir(), "proj", NULL);
        AppData* app = w->app;
        app->num_workspaces = 2;
        app->current_ws = gtk_side_pick(2);
        w->win = gtk_window_new();
        app->window = GTK_WINDOW(w->win);
        gtk_window_set_default_size(GTK_WINDOW(w->win), 600 + gtk_side_pick(500), 400 + gtk_side_pick(400));
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        app->notebook = gtk_side_pick(15) == 0 ? NULL : gtk_notebook_new();
        GtkWidget* preview = app->notebook != NULL ? app->notebook : gtk_notebook_new();
        w->preview = preview;
        gtk_widget_set_hexpand(preview, TRUE);
        gtk_box_append(GTK_BOX(box), preview);
        w->editor_nb = gtk_notebook_new();
        gtk_widget_set_hexpand(w->editor_nb, TRUE);
        gtk_box_append(GTK_BOX(box), w->editor_nb);
        gtk_window_set_child(GTK_WINDOW(w->win), box);
        GtkNotebook* nb = GTK_NOTEBOOK(preview);
        for (gint i = 0, n = 1 + gtk_side_pick(4); i < n; i++) {
            gtk_notebook_append_page(nb, gtk_label_new("page"), gtk_label_new("tab"));
        }
        gtk_notebook_append_page(GTK_NOTEBOOK(w->editor_nb), gtk_label_new("editor"), gtk_label_new("e"));
        git_page = NULL;
        GtkWidget** extra[] = {&git_page, &app->refs_page, &app->search_page};
        for (gint k = 0; k < 3; k++) {
            if (gtk_side_pick(2) == 0) continue;
            GtkWidget* p = gtk_label_new("extra");
            gtk_notebook_insert_page(nb, p, gtk_label_new("x"), gtk_side_pick(gtk_notebook_get_n_pages(nb) + 1));
            *extra[k] = p;
        }
        switch (gtk_side_pick(4)) {
        case 0: CALL(task_page_set_actions)(NULL, NULL); break;
        case 1: CALL(task_page_set_actions)(act_again, NULL); break;
        default: CALL(task_page_set_actions)(act_again, act_stop); break;
        }
        gtk_window_present(GTK_WINDOW(w->win));
        gtk_side_set_state(state, w);
        gtk_side_wait(w->win, 100);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(w, label, s);
        g_free(label);
        gint steps = 6 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            GtkWidget* page = some_page(w);
            gint what = gtk_side_pick(22);
            if (page == NULL && gtk_side_pick(2) == 0) what = 0; /* a page more often */
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1: {
                const gchar* l = gtk_side_pick(8) == 0 ? NULL : GTK_SIDE_SOME(LABELS);
                gchar* d = gtk_side_pick(8) == 0 ? NULL : some_dir(w);
                gboolean front = gtk_side_pick(2);
                g_string_append_printf(s, "begin %s %s %d", l != NULL ? l : "NULL", d != NULL ? d : "NULL", front);
                GtkWidget* p = CALL(task_page_begin)(app, l, d, front);
                g_string_append_printf(s, " -> %d", p != NULL);
                if (p != NULL) g_ptr_array_add(w->runs, p);
                g_free(d);
                break;
            }
            case 2:
            case 3: {
                gchar* t = some_output();
                g_string_append_printf(s, "output %" G_GSIZE_FORMAT " bytes", strlen(t));
                CALL(task_page_append_output)(gtk_side_pick(10) == 0 ? NULL : page, gtk_side_pick(15) == 0 ? NULL : t);
                g_free(t);
                break;
            }
            case 4:
            case 5: {
                /* at times several: F8 / Shift+F8 then step over a few */
                gint many = gtk_side_pick(2) == 0 ? 2 + gtk_side_pick(5) : 1;
                for (gint j = 0; j < many; j++) {
                    if (j > 0) g_string_append(s, "; ");
                    add_message(w, page, s);
                }
                break;
            }
            case 6:
                finish(page, s);
                break;
            case 7: {
                gchar* t = some_output();
                g_string_append(s, "output then ");
                CALL(task_page_append_output)(page, t);
                g_free(t);
                finish(page, s);
                break;
            }
            case 8:
            case 9: {
                /* at times a few messages first (pages are often new and empty) */
                if (page != NULL && gtk_side_pick(2) == 0) {
                    for (gint j = 3 + gtk_side_pick(4); j > 0; j--) {
                        add_message(w, page, s);
                        g_string_append(s, "; ");
                    }
                }
                /* one to three steps, each way at random */
                for (gint j = 1 + gtk_side_pick(3); j > 0; j--) {
                    gboolean fwd = gtk_side_pick(2);
                    gboolean r = CALL(task_page_step)(app, fwd);
                    g_string_append_printf(s, "step %d: %d; ", fwd, r);
                }
                break;
            }
            case 10:
                g_string_append(s, "present");
                CALL(task_page_present)(gtk_side_pick(6) == 0 ? NULL : page);
                break;
            case 11: {
                gint k = gtk_side_pick(2), how = gtk_side_pick(3);
                VirtualLayout* ws = gtk_side_pick(15) == 0 ? NULL : &app->workspaces[k];
                if (gtk_side_pick(4) == 0) app->current_ws = gtk_side_pick(2);
                g_string_append_printf(s, "workspace %d %s (current %d)", k,
                                       how == 0 ? "hidden" : how == 1 ? "shown" : "removed", app->current_ws);
                if (how == 0) CALL(task_page_workspace_hidden)(app, ws);
                else if (how == 1) CALL(task_page_workspace_shown)(app, ws);
                else CALL(task_page_workspace_removed)(app, ws);
                break;
            }
            case 12: {
                GtkWidget* p = CALL(task_page_open)(gtk_side_pick(15) == 0 ? NULL : app);
                g_string_append_printf(s, "open: %d", p != NULL && p == app->build_page);
                break;
            }
            case 13:
                g_string_append(s, "close");
                CALL(task_page_close)(gtk_side_pick(15) == 0 ? NULL : app);
                break;
            case 14: {
                if (gtk_side_pick(2) == 0 && page != NULL && gtk_widget_get_root(page) != NULL) {
                    GtkWidget* list = widget_dump_nth(page, GTK_TYPE_LIST_VIEW, 0);
                    gtk_widget_grab_focus(list);
                    g_string_append(s, "focus in it, ");
                } else {
                    gtk_window_set_focus(GTK_WINDOW(w->win), NULL);
                }
                gboolean r = CALL(task_page_close_shown)(gtk_side_pick(15) == 0 ? NULL : app);
                g_string_append_printf(s, "close shown: %d", r);
                break;
            }
            case 15: {
                if (page == NULL) {
                    g_string_append(s, "no page");
                    break;
                }
                gint k = gtk_side_pick(3);
                GtkWidget* b = widget_dump_nth(page, GTK_TYPE_BUTTON, k);
                g_string_append_printf(s, "button %d sensitive %d", k, gtk_widget_get_sensitive(b));
                g_signal_emit_by_name(b, "clicked");
                break;
            }
            case 16: {
                GtkWidget* p = app->build_page;
                GtkWidget* nbw = p != NULL ? gtk_widget_get_ancestor(gtk_widget_get_parent(p), GTK_TYPE_NOTEBOOK) : NULL;
                if (nbw == NULL) {
                    g_string_append(s, "no tab");
                    break;
                }
                menu_closes = gtk_side_pick(2);
                g_string_append_printf(s, "tab click closes %d", menu_closes);
                tab_click(gtk_notebook_get_tab_label(GTK_NOTEBOOK(nbw), p),
                          gtk_side_pick(2) ? GDK_BUTTON_MIDDLE : GDK_BUTTON_SECONDARY, s);
                break;
            }
            case 17: {
                if (page == NULL) {
                    g_string_append(s, "no page");
                    break;
                }
                GtkWidget* list = widget_dump_nth(page, GTK_TYPE_LIST_VIEW, 0);
                guint n = g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
                guint pos = (guint)gtk_side_pick((gint)n + 1);
                g_string_append_printf(s, "activate %u of %u", pos, n);
                g_signal_emit_by_name(list, "activate", pos);
                break;
            }
            case 18: {
                GtkWidget* p = app->build_page;
                if (p == NULL || app->notebook == NULL) {
                    g_string_append(s, "nothing to move");
                    break;
                }
                GtkWidget* from = gtk_widget_get_ancestor(gtk_widget_get_parent(p), GTK_TYPE_NOTEBOOK);
                GtkWidget* to = from == w->editor_nb ? app->notebook : w->editor_nb;
                g_string_append_printf(s, "move to %s", to == app->notebook ? "preview" : "editor");
                GtkWidget* tab = g_object_ref(gtk_notebook_get_tab_label(GTK_NOTEBOOK(from), p));
                g_object_ref(p);
                gtk_notebook_remove_page(GTK_NOTEBOOK(from), gtk_notebook_page_num(GTK_NOTEBOOK(from), p));
                gtk_notebook_append_page(GTK_NOTEBOOK(to), p, tab);
                g_object_unref(p);
                g_object_unref(tab);
                break;
            }
            case 19: {
                GtkNotebook* which = GTK_NOTEBOOK(gtk_side_pick(3) == 0 ? w->editor_nb : preview);
                gint k = gtk_side_pick(gtk_notebook_get_n_pages(which));
                g_string_append_printf(s, "current %d", k);
                gtk_notebook_set_current_page(which, k);
                break;
            }
            case 20:
                if (w->runs->len == 0) {
                    g_string_append(s, "no run");
                    break;
                }
                g_string_append(s, "run dropped");
                g_ptr_array_remove_index(w->runs, (guint)gtk_side_pick((gint)w->runs->len));
                break;
            default: {
                gint ww = 300 + gtk_side_pick(900), hh = 200 + gtk_side_pick(700);
                g_string_append_printf(s, "resize %dx%d", ww, hh);
                gtk_window_set_default_size(GTK_WINDOW(w->win), ww, hh);
                break;
            }
            }
            gtk_side_settle(w->win);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(w, label, s);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        for (gint k = 0; k < 2; k++) g_clear_object(&app->workspaces[k].build_page);
        gtk_window_destroy(GTK_WINDOW(w->win));
        gtk_side_wait(NULL, 30);
        g_ptr_array_unref(w->runs);
        g_free(w->dir);
        g_free(app);
        g_free(w);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "task_page", run);
}

/* Differential test of debug_config_view (tools/rust_difftest.sh
 * src/debug/debug_config_view.c, old C: tools/rust_diff/debug_config_view_old.c,
 * the Python scripts sorted by name), on the frame of gtk_side.h.
 *
 * Each side has a folder of its own (its path is "W" in what is compared):
 * a git project p1 (C and Python files, programs, hidden and plain files)
 * and a folder p2 without git (its files' folders are their projects).
 * Each round: an AppData whose editor tabs are made up (a path each, or
 * none), the current one chosen at random; a store of configurations
 * (debug.ini of the side's folder) set; one to three sections in a window,
 * folded or not. Random steps: another current tab (its section refreshed,
 * every one, NULL or none); a section unfolded or folded; a text set in a
 * field (an open quote, pairs, paths, empty), the field focused or not
 * (then the path suggestions show, the section's own among them); a check
 * button toggled; a wait past the 600 ms of the save; another store set
 * (a new file, one that cannot be written, NULL, the same); a section
 * hidden and shown (mapped again), removed, added; a configuration changed
 * behind the section, then refreshed. Compared after each step: the
 * sections' widget trees (labels, texts, placeholders, tooltips, error
 * classes, sensitivity, visibility), whether each is unfolded, the
 * suggestions shown, the configurations of the store; after a wait past
 * the save, every debug.ini written and the window's notice; every
 * message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "debug/debug_config_view.h"
#include "debug/debug_config.h"
#include "core/app_events.h"
#include "gtk_side.h"

#include <utime.h>

void c_debug_config_view_set_store(DebugConfigStore* store);
GtkWidget* c_debug_config_view_new(AppData* app);
void c_debug_config_view_refresh(GtkWidget* view);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define MAX_VIEWS 4
#define N_TABS 8

static gchar* work; /* the side's folder */

static const gchar* const TAB_PATHS[N_TABS] = {
    "p1/main.c", "p1/sub/util.c", "p1/app.py", "p2/x.c", "p2/run.py", "p1/readme.txt", NULL, "p2/sub/deep.py",
};

static const gchar* const TEXTS[] = {
    "", "prog", "build/demo", "'open quote", "a b \"c d\"", "X=1 Y=\"a b\"", "BAD", "~/x", "app", "A", "py",
    "pdb", "-v --level=3", "Z", "p1", "W/p1/", "W/p2/", "/usr/bin/", "tool.py", "data", "build/", "é",
};

typedef struct {
    GtkWidget* win;
    GtkWidget* box;
    GtkWidget* views[MAX_VIEWS];
    gint n;
    AppData* app;
    EditorTab tabs[N_TABS];
    GPtrArray* stores; /* every store of the round */
    GPtrArray* files;  /* their files */
} World;

/* A file; exec: a program (an ELF header) modified at that time */
static void put(const gchar* rel, const gchar* text, gint exec) {
    gchar* path = g_build_filename(work, rel, NULL);
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0755);
    g_file_set_contents(path, exec ? "\177ELF program\n" : text, -1, NULL);
    if (exec) {
        g_chmod(path, 0755);
        struct utimbuf times = {exec, exec};
        utime(path, &times);
    }
    g_free(dir);
    g_free(path);
}

static void make_tree(void) {
    work = g_strdup_printf("%s/w%d", gtk_side_dir, gtk_side_me);
    gtk_side_remove_tree(work);
    put("p1/.git/HEAD", "ref: refs/heads/main\n", FALSE);
    put("p1/main.c", "int main(void) { return 0; }\n", FALSE);
    put("p1/sub/util.c", "int util;\n", FALSE);
    put("p1/app.py", "print(1)\n", FALSE);
    put("p1/tool.py", "", FALSE);
    put("p1/b.py", "", FALSE);
    put("p1/.hidden.py", "", FALSE);
    put("p1/Zeta.py", "", FALSE);
    put("p1/readme.txt", "", FALSE);
    put("p1/prog", NULL, 1000000);
    put("p1/build/demo", NULL, 3000000);
    put("p1/build/script", "#!/bin/sh\n", FALSE);
    put("p1/data/keep", "", FALSE);
    put("p2/x.c", "", FALSE);
    put("p2/run.py", "", FALSE);
    put("p2/a.py", "", FALSE);
    put("p2/bin", NULL, 2000000);
    put("p2/sub/deep.py", "", FALSE);
    put("file", "", FALSE);
}

/* text with the side's folder as W, the random end of a temporary file
 * (g_file_set_contents()) as XXXXXX */
static gchar* masked(const gchar* text) {
    static GRegex* temp;
    if (temp == NULL) temp = g_regex_new("\\.ini\\.[A-Za-z0-9]{6}", 0, 0, NULL);
    if (text == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(text, work, -1);
    gchar* joined = g_strjoinv("W", parts);
    g_strfreev(parts);
    gchar* out = g_regex_replace_literal(temp, joined, -1, 0, ".ini.XXXXXX", 0, NULL);
    g_free(joined);
    return out;
}

static gchar* in_work(const gchar* text) {
    gchar** parts = g_strsplit(text, "W/", -1);
    gchar* with = g_strconcat(work, "/", NULL);
    gchar* out = g_strjoinv(with, parts);
    g_free(with);
    g_strfreev(parts);
    return out;
}

static GtkWidget* popover_of(GtkWidget* entry) {
    for (GtkWidget* c = gtk_widget_get_first_child(entry); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
}

/* The suggestions shown under entry, as text */
static void suggestions(GtkWidget* entry, GString* s) {
    GtkWidget* pop = popover_of(entry);
    if (pop == NULL || !gtk_widget_get_visible(pop)) return;
    GtkWidget* list = widget_dump_nth(pop, GTK_TYPE_LIST_VIEW, 0);
    if (list == NULL) return;
    GListModel* sel = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
    g_string_append(s, "  suggested:");
    for (guint i = 0; i < g_list_model_get_n_items(sel); i++) {
        GtkStringObject* o = g_list_model_get_item(sel, i);
        gchar* m = masked(gtk_string_object_get_string(o));
        g_string_append_printf(s, " [%s]", m);
        g_free(m);
        g_object_unref(o);
    }
    g_string_append_c(s, '\n');
}

static void dump_config(World* w, GString* s, DebugConfigStore* store, const gchar* rel) {
    gchar* root = g_build_filename(work, rel, NULL);
    if (debug_config_store_has(store, root)) {
        DebugConfig* c = debug_config_store_get(store, root);
        gchar* line = g_strdup_printf("  %s: program[%s] module[%s] args[%s] cwd[%s] env[%s] python[%s] %d%d%d\n", rel,
                                      c->program, c->module, c->args, c->cwd, c->env, c->python, c->stop_on_entry,
                                      c->build_first, c->just_my_code);
        gchar* m = masked(line);
        g_string_append(s, m);
        g_free(m);
        g_free(line);
    }
    (void)w;
    g_free(root);
}

static gchar* state_of(World* w, gboolean saved) {
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < w->n; i++) {
        if (w->views[i] == NULL) {
            g_string_append_printf(s, "view %d: gone\n", i);
            continue;
        }
        gchar* dump = widget_dump(w->views[i]);
        gchar* m = masked(dump);
        g_string_append_printf(s, "view %d expanded %d:\n%s", i, gtk_expander_get_expanded(GTK_EXPANDER(w->views[i])),
                               m);
        g_free(m);
        g_free(dump);
        for (gint f = 0; f < 6; f++) {
            GtkWidget* e = widget_dump_nth(w->views[i], GTK_TYPE_ENTRY, f);
            if (e != NULL) suggestions(e, s);
        }
    }
    for (guint k = 0; k < w->stores->len; k++) {
        g_string_append_printf(s, "store %u:\n", k);
        DebugConfigStore* store = g_ptr_array_index(w->stores, k);
        dump_config(w, s, store, "p1");
        dump_config(w, s, store, "p2");
        dump_config(w, s, store, "p2/sub");
        if (saved) {
            gchar* text = NULL;
            g_file_get_contents(g_ptr_array_index(w->files, k), &text, NULL, NULL);
            gchar* m = masked(text);
            g_string_append_printf(s, "file:\n%s\n", m);
            g_free(m);
            g_free(text);
        }
    }
    if (saved) {
        gchar* m = masked(app_notice_get(w->app, NULL, NULL));
        g_string_append_printf(s, "notice %s\n", m);
        g_free(m);
    }
    return g_string_free(s, FALSE);
}

static gchar* settle_state(gpointer data) {
    return state_of(data, FALSE);
}

static GtkWidget* add_view(World* w) {
    if (w->n >= MAX_VIEWS) return NULL;
    GtkWidget* v = CALL(debug_config_view_new)(w->app);
    w->views[w->n] = v;
    g_object_add_weak_pointer(G_OBJECT(v), (gpointer*)&w->views[w->n]);
    w->n++;
    if (gtk_side_pick(2) == 0) gtk_expander_set_expanded(GTK_EXPANDER(v), TRUE);
    gtk_box_append(GTK_BOX(w->box), v);
    for (gint f = 0; f < 6; f++) {
        GtkWidget* e = widget_dump_nth(v, GTK_TYPE_ENTRY, f);
        GtkWidget* pop = e != NULL ? popover_of(e) : NULL;
        if (pop != NULL) gtk_side_watch_popover(pop);
    }
    return v;
}

static DebugConfigStore* new_store(World* w, gboolean failing) {
    gchar* file = failing ? g_strdup_printf("%s/file/debug%u.ini", work, w->stores->len)
                          : g_strdup_printf("%s/debug%u.ini", work, w->stores->len);
    DebugConfigStore* store = debug_config_store_new(file);
    g_ptr_array_add(w->stores, store);
    g_ptr_array_add(w->files, file);
    return store;
}

static void choose_tab(World* w) {
    g_list_free(w->app->editors);
    w->app->editors = NULL;
    gint n = gtk_side_pick(4);
    for (gint i = 0; i < n; i++) w->app->editors = g_list_append(w->app->editors, &w->tabs[gtk_side_pick(N_TABS)]);
    w->app->last_focused_editor = n > 0 && gtk_side_pick(3) != 0 ? &w->tabs[gtk_side_pick(N_TABS)] : NULL;
}

static gint pick_view(World* w) {
    return w->n > 0 ? gtk_side_pick(w->n) : -1;
}

static void popdown_all(GtkWidget* root) {
    gint n = widget_dump_count(root, GTK_TYPE_POPOVER);
    for (gint i = 0; i < n; i++) gtk_popover_popdown(GTK_POPOVER(widget_dump_nth(root, GTK_TYPE_POPOVER, i)));
}

static void run(guint rounds) {
    make_tree();
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.app = g_new0(AppData, 1);
        for (gint i = 0; i < N_TABS; i++) {
            w.tabs[i].path = TAB_PATHS[i] != NULL ? g_build_filename(work, TAB_PATHS[i], NULL) : NULL;
        }
        choose_tab(&w);
        w.stores = g_ptr_array_new();
        w.files = g_ptr_array_new_with_free_func(g_free);
        for (gint i = 0; i < 4; i++) {
            gchar* f = g_strdup_printf("%s/debug%d.ini", work, i);
            g_unlink(f);
            g_free(f);
        }
        DebugConfigStore* first = new_store(&w, gtk_side_pick(4) == 0);
        if (gtk_side_pick(5) != 0) CALL(debug_config_view_set_store)(first);
        else CALL(debug_config_view_set_store)(NULL);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 800, 600);
        w.box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), w.box);
        gtk_window_set_child(GTK_WINDOW(w.win), scroll);
        gint n = 1 + gtk_side_pick(3);
        for (gint i = 0; i < n; i++) add_view(&w);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(settle_state, &w);
        gtk_side_settle(w.win);
        gchar* st = state_of(&w, FALSE);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        gint steps = 6 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(16);
            if (what >= 15) what = 13; /* suggestions more often */
            gint k = pick_view(&w);
            GtkWidget* v = k >= 0 ? w.views[k] : NULL;
            gboolean saved = FALSE;
            GString* s = g_string_new(NULL);
            g_string_append_printf(s, "step %d on %d: ", what, k);
            switch (what) {
            case 0:
            case 1: { /* another current tab */
                choose_tab(&w);
                gint how = gtk_side_pick(4);
                g_string_append_printf(s, "tab, refresh %d", how);
                if (how == 0 && v != NULL) CALL(debug_config_view_refresh)(v);
                if (how == 1) {
                    for (gint j = 0; j < w.n; j++) {
                        if (w.views[j] != NULL) CALL(debug_config_view_refresh)(w.views[j]);
                    }
                }
                if (how == 2) CALL(debug_config_view_refresh)(NULL);
                break;
            }
            case 2: /* (un)folded */
                g_string_append(s, "fold");
                if (v != NULL) gtk_expander_set_expanded(GTK_EXPANDER(v), !gtk_expander_get_expanded(GTK_EXPANDER(v)));
                break;
            case 3:
            case 4:
            case 5: { /* a field's text */
                gint f = gtk_side_pick(6);
                gchar* text = in_work(GTK_SIDE_SOME(TEXTS));
                gboolean focus = gtk_side_pick(2) == 0;
                gchar* m = masked(text);
                g_string_append_printf(s, "field %d focus %d [%s]", f, focus, m);
                g_free(m);
                GtkWidget* e = v != NULL ? widget_dump_nth(v, GTK_TYPE_ENTRY, f) : NULL;
                if (e != NULL) {
                    if (focus && gtk_widget_get_mapped(e)) gtk_widget_grab_focus(e);
                    gtk_editable_set_text(GTK_EDITABLE(e), text);
                }
                g_free(text);
                break;
            }
            case 6: { /* a check button */
                gint c = gtk_side_pick(3);
                g_string_append_printf(s, "check %d", c);
                GtkWidget* b = v != NULL ? widget_dump_nth(v, GTK_TYPE_CHECK_BUTTON, c) : NULL;
                if (b != NULL) gtk_check_button_set_active(GTK_CHECK_BUTTON(b), !gtk_check_button_get_active(GTK_CHECK_BUTTON(b)));
                break;
            }
            case 7: /* the save */
                g_string_append(s, "wait 700 ms");
                gtk_side_wait(w.win, 700);
                saved = TRUE;
                break;
            case 8: { /* another store */
                gint how = gtk_side_pick(4);
                g_string_append_printf(s, "store %d", how);
                if (how == 0 && w.stores->len < 4) CALL(debug_config_view_set_store)(new_store(&w, FALSE));
                else if (how == 1 && w.stores->len < 4) CALL(debug_config_view_set_store)(new_store(&w, TRUE));
                else if (how == 2) CALL(debug_config_view_set_store)(NULL);
                else CALL(debug_config_view_set_store)(g_ptr_array_index(w.stores, gtk_side_pick(w.stores->len)));
                break;
            }
            case 9: /* hidden, shown */
                g_string_append(s, "hide show");
                if (v != NULL) {
                    gtk_widget_set_visible(v, FALSE);
                    gtk_side_settle(w.win);
                    gtk_widget_set_visible(v, TRUE);
                }
                break;
            case 10: /* removed */
                g_string_append(s, "remove");
                if (v != NULL) {
                    popdown_all(v);
                    gtk_side_wait(NULL, 10);
                    gtk_box_remove(GTK_BOX(w.box), v);
                }
                break;
            case 11: /* added */
                g_string_append(s, "add");
                add_view(&w);
                break;
            case 12: { /* changed behind the section */
                DebugConfigStore* store = g_ptr_array_index(w.stores, gtk_side_pick(w.stores->len));
                const gchar* rel = gtk_side_pick(2) == 0 ? "p1" : "p2";
                gchar* root = g_build_filename(work, rel, NULL);
                DebugConfig* c = debug_config_store_get(store, root);
                g_free(c->module);
                c->module = g_strdup(gtk_side_pick(2) == 0 ? "" : "pkg.mod");
                g_free(c->program);
                c->program = g_strdup(gtk_side_pick(2) == 0 ? "" : "prog");
                c->stop_on_entry = gtk_side_pick(2);
                c->build_first = gtk_side_pick(2);
                c->just_my_code = gtk_side_pick(2);
                g_free(root);
                g_string_append_printf(s, "changed %s", rel);
                if (v != NULL) CALL(debug_config_view_refresh)(v);
                break;
            }
            case 13: { /* suggestions of the program or Python field */
                static const gchar* const SUGGEST[] = {"", "P", "pY", "B", "W/p1/", "W/p1/b", "W/p2/", "E", "zeta", "A", "DEMO"};
                gint f = gtk_side_pick(2) == 0 ? 0 : 5;
                gchar* text = in_work(GTK_SIDE_SOME(SUGGEST));
                gchar* m = masked(text);
                g_string_append_printf(s, "suggest %d [%s]", f, m);
                g_free(m);
                if (gtk_side_pick(2) == 0) { /* a tab of a project in front */
                    static const gint DEBUGGABLE[] = {0, 2, 3, 4, 7};
                    gint t = DEBUGGABLE[gtk_side_pick(5)];
                    g_list_free(w.app->editors);
                    w.app->editors = g_list_append(NULL, &w.tabs[t]);
                    w.app->last_focused_editor = &w.tabs[t];
                    g_string_append_printf(s, " tab %d", t);
                    if (v != NULL) CALL(debug_config_view_refresh)(v);
                }
                if (v != NULL && !gtk_expander_get_expanded(GTK_EXPANDER(v))) {
                    gtk_expander_set_expanded(GTK_EXPANDER(v), TRUE); /* refreshed */
                    gtk_side_settle(w.win);
                }
                GtkWidget* e = v != NULL ? widget_dump_nth(v, GTK_TYPE_ENTRY, f) : NULL;
                if (e != NULL && gtk_widget_get_mapped(e)) {
                    gtk_widget_grab_focus(e);
                    gtk_editable_set_text(GTK_EDITABLE(e), "x");
                    gtk_editable_set_text(GTK_EDITABLE(e), text);
                }
                g_free(text);
                break;
            }
            default:
                g_string_append(s, "nothing");
                break;
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            gchar* now = state_of(&w, saved);
            g_string_append(s, now);
            g_free(now);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        gtk_side_set_state(NULL, NULL);
        popdown_all(w.win);
        gtk_side_wait(NULL, 20);
        for (gint i = 0; i < w.n; i++) {
            if (w.views[i] != NULL) g_object_remove_weak_pointer(G_OBJECT(w.views[i]), (gpointer*)&w.views[i]);
        }
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        CALL(debug_config_view_set_store)(NULL);
        for (guint k = 0; k < w.stores->len; k++) debug_config_store_free(g_ptr_array_index(w.stores, k));
        g_ptr_array_unref(w.stores);
        g_ptr_array_unref(w.files);
        g_list_free(w.app->editors);
        for (gint i = 0; i < N_TABS; i++) g_free(w.tabs[i].path);
        /* w.app kept: its notice was set */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "debug_config_view", run);
}

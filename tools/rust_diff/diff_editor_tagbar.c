/* Differential test of editor_tagbar (tools/rust_difftest.sh
 * src/editor/editor_tagbar.c), on the frame of gtk_side.h.
 *
 * editor_open_at() (the code navigation's jump), editor_center_cursor() and
 * code_intel_document_symbols() (no server: the built-in scan) are wrapped
 * (still C) and log their calls; editor_open_at() places the cursor of the
 * tab of that path and returns it (NULL for another path).
 * APP_EVENT_LAYOUT_CHANGED is logged. Each round: an AppData (the
 * preference on or off, the shared width 0, 160 or 220), one to three
 * editor tabs (a C file, a Markdown file, a text file or a scratch buffer
 * named like a file), each a view put beside its tagbar by
 * editor_tagbar_wrap(), with a Vim status line and a command line (in a box,
 * the search host); at times another workspace holding one of the tabs.
 * Random steps on a tab: toggle (a message function or none; twice at
 * times), set_shown, set_width (the handle dragged first at times), set_vim
 * (the tagbar focused and the search bar shown first at times; on or off;
 * the search bar then shown or hidden), an edit with a wait shorter or
 * longer than the refresh delay, a cursor move, the file renamed (another
 * type, an empty path) then an edit, the states (kept from the start at
 * times) taken, changed, compared (the preference alone flipped at times)
 * and restored, a row of the list activated (the list left in the pane once
 * released too), the list focused and a key typed in it (Escape, q, Return,
 * Down), the view made passive or not (its own insert mark at times) then a
 * cursor move, the sort button clicked, the tagbar released (in Vim, focused
 * and the search bar shown first at times; every call then does nothing),
 * the list (the status line's class flipped elsewhere at times; then at
 * times its search entry) or the view focused, another mark moved, a wait.
 * Compared after each step: each tab's widget tree (the pane, its list rows,
 * the status line), the pane's position, the focus, available / shown /
 * list, the cursor, the handlers on the buffer and the search bar, the Vim
 * status line's classes and the command line's visibility, the preference
 * and the width, the calls logged; every message logged.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=editor_open_at -Wl,--wrap=editor_center_cursor
 *   -Wl,--wrap=code_intel_document_symbols"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_tagbar.h"
#include "code/code_intel.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "gtk_side.h"

GtkWidget* c_editor_tagbar_wrap(AppData* app, EditorTab* tab, GtkWidget* content);
void c_editor_tagbar_release(EditorTab* tab);
void c_editor_tagbar_set_shown(AppData* app, gboolean shown);
void c_editor_tagbar_set_width(AppData* app, gint width);
void c_editor_tagbar_toggle(AppData* app, EditorTab* tab, CodeNavMessageFunc message);
void c_editor_tagbar_set_vim(EditorTab* tab, GtkWidget* statusline, GtkWidget* commandline);
gboolean c_editor_tagbar_available(EditorTab* tab);
gboolean c_editor_tagbar_shown(EditorTab* tab);
GtkWidget* c_editor_tagbar_list(EditorTab* tab);
EditorTagbarStates* c_editor_tagbar_states_take(AppData* app);
void c_editor_tagbar_states_restore(AppData* app, const EditorTagbarStates* states);
gboolean c_editor_tagbar_states_same(const EditorTagbarStates* a, const EditorTagbarStates* b);
void c_editor_tagbar_states_free(EditorTagbarStates* states);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

#define MAX_TABS 3

typedef struct {
    EditorTab tab;
    GtkWidget* paned;
    GtkWidget* statusline;
    GtkWidget* commandline;
    gboolean released;
} Side;

static Side sides[MAX_TABS];
static gint n_sides;

EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index);
EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index) {
    (void)app;
    g_string_append_printf(calls, "[open_at %s %d %d]", path, line, index);
    for (gint i = 0; i < n_sides; i++) {
        EditorTab* t = &sides[i].tab;
        if (t->path == NULL) continue;
        gchar* canon = g_canonicalize_filename(t->path, NULL);
        gboolean same = g_strcmp0(canon, path) == 0 || g_strcmp0(t->path, path) == 0;
        g_free(canon);
        if (same) {
            GtkTextIter it;
            gtk_text_buffer_get_iter_at_line_index(t->buffer, &it, line, index);
            gtk_text_buffer_place_cursor(t->buffer, &it);
            return t;
        }
    }
    return NULL;
}

void __wrap_editor_center_cursor(EditorTab* tab);
void __wrap_editor_center_cursor(EditorTab* tab) {
    g_string_append_printf(calls, "[center %s]", tab->name);
}

gboolean __wrap_code_intel_document_symbols(AppData* app, EditorTab* tab, CodeIntelSymbolsFunc func, gpointer data);
gboolean __wrap_code_intel_document_symbols(AppData* app, EditorTab* tab, CodeIntelSymbolsFunc func, gpointer data) {
    (void)app;
    (void)func;
    (void)data;
    g_string_append_printf(calls, "[symbols %s]", tab->name);
    return FALSE;
}

static void message(EditorTab* tab, const gchar* text) {
    g_string_append_printf(calls, "[message %s: %s]", tab->name, text);
}

static void on_layout(AppData* app) {
    (void)app;
    g_string_append(calls, "[layout]");
}

static const gchar* const PATHS[] = {"/p/main.c", "/p/notes.md", "/p/plain.txt", NULL, "/p/main.c", "/p/notes.md"};
static const gchar* const C_TEXT = "int alpha(void) {\n    return 1;\n}\n\nstruct beta {\n    int x;\n};\n\nstatic int "
                                   "gamma_value = 2;\n\nvoid delta(int a) {\n    alpha();\n}\n";
static const gchar* const MD_TEXT = "# Title\n\ntext\n\n## Sub part\n\nmore\n\n### Deep\n\nend\n";
static const gchar* const TXT_TEXT = "just words\nand more words\n";

/* Handlers of signal connected on obj (blocked then unblocked to count them) */
static guint handlers(gpointer obj, const gchar* signal) {
    if (obj == NULL) return 0;
    guint id = g_signal_lookup(signal, G_OBJECT_TYPE(obj));
    guint n = g_signal_handlers_block_matched(obj, G_SIGNAL_MATCH_ID, id, 0, NULL, NULL, NULL);
    g_signal_handlers_unblock_matched(obj, G_SIGNAL_MATCH_ID, id, 0, NULL, NULL, NULL);
    return n;
}

/* The tagbar's list: its own, or the one left in the pane once released
 * (still visible) */
static GtkWidget* any_list(Side* sd) {
    GtkWidget* list = CALL(editor_tagbar_list)(&sd->tab);
    if (list == NULL && sd->released) {
        list = widget_dump_nth(sd->paned, GTK_TYPE_LIST_VIEW, 0);
        if (list != NULL && !gtk_widget_is_visible(list)) list = NULL;
    }
    return list;
}

static void tab_state(Side* sd, GString* s) {
    EditorTab* t = &sd->tab;
    gchar* dump = widget_dump(sd->paned);
    g_string_append(s, dump);
    g_free(dump);
    GtkWidget* list = CALL(editor_tagbar_list)(t);
    g_string_append_printf(s, "%s: tagbar %d available %d shown %d list %d", t->name, t->tagbar != NULL,
                           CALL(editor_tagbar_available)(t), CALL(editor_tagbar_shown)(t), list != NULL);
    if (list != NULL) {
        GtkSelectionModel* model = gtk_list_view_get_model(GTK_LIST_VIEW(list));
        g_string_append_printf(s, " rows %u", g_list_model_get_n_items(G_LIST_MODEL(model)));
        if (GTK_IS_SINGLE_SELECTION(model)) {
            g_string_append_printf(s, " selected %u", gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(model)));
        }
    }
    if (GTK_IS_PANED(sd->paned)) g_string_append_printf(s, " position %d", gtk_paned_get_position(GTK_PANED(sd->paned)));
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(t->buffer, &it, gtk_text_buffer_get_insert(t->buffer));
    g_string_append_printf(s, " cursor %d", gtk_text_iter_get_offset(&it));
    GtkWidget* bar = widget_dump_nth(sd->paned, GTK_TYPE_SEARCH_BAR, 0);
    if (bar == NULL) bar = widget_dump_nth(gtk_widget_get_parent(sd->commandline), GTK_TYPE_SEARCH_BAR, 0);
    g_string_append_printf(s, " handlers changed %u mark-set %u bar notify %u", handlers(t->buffer, "changed"),
                           handlers(t->buffer, "mark-set"), handlers(bar, "notify"));
    g_string_append_printf(s, " vim inactive %d commandline %d\n",
                           gtk_widget_has_css_class(sd->statusline, "vim-statusline-inactive"),
                           gtk_widget_get_visible(sd->commandline));
}

static void state(AppData* app, GtkWidget* win, GString* s) {
    for (gint i = 0; i < n_sides; i++) tab_state(&sides[i], s);
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
    const gchar* where = "-";
    for (gint i = 0; i < n_sides && focus != NULL; i++) {
        if (focus == sides[i].tab.view) where = sides[i].tab.name;
    }
    g_string_append_printf(s, "focus %s %s\n", focus != NULL ? G_OBJECT_TYPE_NAME(focus) : "-", where);
    g_string_append_printf(s, "pref %d width %d\ncalls: %s\n", app->settings.tagbar, app->editor_tagbar_width, calls->str);
    g_string_truncate(calls, 0);
}

static void key(GtkWidget* w, guint keyval) {
    GtkEventController* found = NULL;
    for (GtkWidget* x = w; x != NULL && found == NULL; x = gtk_widget_get_parent(x)) {
        GListModel* ctl = gtk_widget_observe_controllers(x);
        for (guint i = 0; i < g_list_model_get_n_items(ctl) && found == NULL; i++) {
            GtkEventController* c = g_list_model_get_item(ctl, i);
            if (GTK_IS_EVENT_CONTROLLER_KEY(c)) found = c;
            g_object_unref(c);
        }
        g_object_unref(ctl);
    }
    gboolean handled = FALSE;
    if (found != NULL) g_signal_emit_by_name(found, "key-pressed", keyval, 0, 0, &handled);
    g_string_append_printf(calls, "[key handled %d]", handled);
}

static void set_text_for(EditorTab* t) {
    const gchar* p = t->path != NULL ? t->path : t->name;
    const gchar* text = g_str_has_suffix(p, ".c") ? C_TEXT : g_str_has_suffix(p, ".md") ? MD_TEXT : TXT_TEXT;
    gtk_text_buffer_set_text(t->buffer, text, -1);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, "gtk-cursor-blink", FALSE, NULL);
    static const gint WIDTHS[] = {0, 120, 160, 300};
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
        app->settings.tagbar = gtk_side_pick(3) > 0;
        app->editor_tagbar_width = WIDTHS[gtk_side_pick(4)];
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 700, 500);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_window_set_child(GTK_WINDOW(win), box);
        n_sides = 1 + gtk_side_pick(MAX_TABS);
        gboolean other_ws = n_sides > 1 && gtk_side_pick(2) == 0;
        if (other_ws) {
            app->num_workspaces = 2;
            app->current_ws = 0;
        }
        for (gint i = 0; i < n_sides; i++) {
            Side* sd = &sides[i];
            memset(sd, 0, sizeof *sd);
            EditorTab* t = &sd->tab;
            t->app = app;
            const gchar* path = GTK_SIDE_SOME(PATHS);
            t->path = g_strdup(path);
            t->name = path != NULL ? g_path_get_basename(path) : g_strdup(gtk_side_pick(3) > 0 ? "scratch.md" : "*scratch*");
            if (path != NULL && i > 0) {
                /* Names of their own (the tabs are told apart by name) */
                g_free(t->name);
                t->name = g_strdup_printf("%d-%s", i, strrchr(path, '/') + 1);
            }
            t->buffer = gtk_text_buffer_new(NULL);
            set_text_for(t);
            t->view = gtk_text_view_new_with_buffer(t->buffer);
            GtkWidget* sw = gtk_scrolled_window_new();
            gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), t->view);
            gtk_widget_set_vexpand(sw, TRUE);
            gtk_widget_set_hexpand(sw, TRUE);
            sd->paned = CALL(editor_tagbar_wrap)(app, t, sw);
            gtk_widget_set_vexpand(sd->paned, TRUE);
            gtk_box_append(GTK_BOX(box), sd->paned);
            sd->statusline = gtk_label_new("status");
            gtk_box_append(GTK_BOX(box), sd->statusline);
            GtkWidget* host = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
            sd->commandline = gtk_label_new("command");
            gtk_box_append(GTK_BOX(host), sd->commandline);
            gtk_box_append(GTK_BOX(box), host);
            if (other_ws && i == n_sides - 1) {
                app->workspaces[1].editors = g_list_append(app->workspaces[1].editors, t);
            } else {
                app->editors = g_list_append(app->editors, t);
            }
        }
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 300);
        GString* s = g_string_new("build\n");
        state(app, win, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        EditorTagbarStates* kept = gtk_side_pick(2) ? CALL(editor_tagbar_states_take)(app) : NULL;
        gint steps = 8 + gtk_side_pick(22);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(16);
            gint wait = 60;
            Side* sd = &sides[gtk_side_pick(n_sides)];
            if (what == 14) what = 11; /* keys more often */
            if (what >= 9 && what <= 11) {
                /* Mostly a tab whose tagbar is shown */
                for (gint k = 0; k < n_sides; k++) {
                    if (CALL(editor_tagbar_list)(&sides[k].tab) != NULL && gtk_side_pick(4) > 0) sd = &sides[k];
                }
            }
            EditorTab* t = &sd->tab;
            g_string_append_printf(s, "step %d on %s: ", what, t->name);
            switch (what) {
            case 0:
            case 1: {
                gboolean with = gtk_side_pick(3) > 0;
                gint null = gtk_side_pick(16);
                g_string_append_printf(s, "toggle message %d null %d", with, null);
                CALL(editor_tagbar_toggle)(null == 0 ? NULL : app, null == 1 ? NULL : t, with ? message : NULL);
                if (gtk_side_pick(3) == 0) {
                    gtk_side_wait(win, 100);
                    CALL(editor_tagbar_toggle)(app, t, with ? message : NULL);
                    g_string_append(s, " twice");
                }
                wait = 300;
                break;
            }
            case 2: {
                gboolean on = gtk_side_pick(2);
                g_string_append_printf(s, "set_shown %d", on);
                CALL(editor_tagbar_set_shown)(gtk_side_pick(12) == 0 ? NULL : app, on);
                wait = 300;
                break;
            }
            case 3: {
                if (GTK_IS_PANED(sd->paned) && gtk_side_pick(2)) {
                    /* The handle dragged first (the shared width follows, the other tabs stay) */
                    gint pos = gtk_widget_get_width(sd->paned) - 140 - 20 * gtk_side_pick(6);
                    gtk_paned_set_position(GTK_PANED(sd->paned), MAX(pos, 0));
                    g_string_append_printf(s, "dragged to %d, ", MAX(pos, 0));
                    gtk_side_wait(win, 60);
                }
                gint w = gtk_side_pick(3) == 0 ? app->editor_tagbar_width : WIDTHS[gtk_side_pick(4)];
                g_string_append_printf(s, "set_width %d", w);
                CALL(editor_tagbar_set_width)(gtk_side_pick(12) == 0 ? NULL : app, w);
                break;
            }
            case 4: {
                gboolean on = gtk_side_pick(3) > 0;
                if (gtk_side_pick(2)) {
                    /* The tagbar focused and the search bar shown first */
                    GtkWidget* list = CALL(editor_tagbar_list)(t);
                    if (list != NULL) gtk_widget_grab_focus(list);
                    GtkWidget* bar = gtk_widget_get_last_child(gtk_widget_get_parent(sd->commandline));
                    if (bar != sd->commandline) gtk_widget_set_visible(bar, TRUE);
                    g_string_append_printf(s, "focused %d bar %d, ", list != NULL, bar != sd->commandline);
                    gtk_side_wait(win, 60);
                }
                g_string_append_printf(s, "set_vim %d", on);
                CALL(editor_tagbar_set_vim)(gtk_side_pick(12) == 0 ? NULL : t, on ? sd->statusline : NULL,
                                            on ? sd->commandline : NULL);
                GtkWidget* bar = gtk_widget_get_last_child(gtk_widget_get_parent(sd->commandline));
                if (bar != sd->commandline && gtk_side_pick(2)) {
                    /* The search bar (in the command line area) shown or hidden */
                    gboolean vis = gtk_side_pick(2);
                    gtk_widget_set_visible(bar, vis);
                    g_string_append_printf(s, " search bar %d", vis);
                }
                break;
            }
            case 5: { /* an edit */
                GtkTextIter it;
                gtk_text_buffer_get_end_iter(t->buffer, &it);
                const gchar* add = gtk_side_pick(2) ? "\nint added_fn(void) { return 0; }\n" : "\n## Added heading\n";
                gtk_text_buffer_insert(t->buffer, &it, add, -1);
                wait = gtk_side_pick(2) ? 100 : 900;
                g_string_append_printf(s, "edit wait %d", wait);
                break;
            }
            case 6: { /* a cursor move */
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_line(t->buffer, &it, gtk_side_pick(gtk_text_buffer_get_line_count(t->buffer)));
                gtk_text_buffer_place_cursor(t->buffer, &it);
                wait = 300;
                g_string_append_printf(s, "cursor line %d", gtk_text_iter_get_line(&it));
                break;
            }
            case 7: { /* renamed, then an edit */
                const gchar* path = gtk_side_pick(6) == 0 ? "" : GTK_SIDE_SOME(PATHS);
                g_free(t->path);
                t->path = g_strdup(path);
                GtkTextIter it;
                gtk_text_buffer_get_start_iter(t->buffer, &it);
                gtk_text_buffer_insert(t->buffer, &it, "x", -1);
                wait = 900;
                g_string_append_printf(s, "renamed %s", path != NULL ? path : "(none)");
                break;
            }
            case 8: { /* the states */
                EditorTagbarStates* now = CALL(editor_tagbar_states_take)(app);
                gboolean same_kept = CALL(editor_tagbar_states_same)(kept, now);
                gboolean same_self = CALL(editor_tagbar_states_same)(now, now);
                gboolean null_one = CALL(editor_tagbar_states_same)(now, NULL);
                g_string_append_printf(s, "states same kept %d self %d null %d", same_kept, same_self, null_one);
                if (gtk_side_pick(3) == 0) {
                    /* Only the preference differs */
                    app->settings.tagbar = !app->settings.tagbar;
                    EditorTagbarStates* flipped = CALL(editor_tagbar_states_take)(app);
                    g_string_append_printf(s, " pref flipped same %d", CALL(editor_tagbar_states_same)(now, flipped));
                    CALL(editor_tagbar_states_free)(flipped);
                    app->settings.tagbar = !app->settings.tagbar;
                }
                if (kept != NULL && gtk_side_pick(2)) {
                    CALL(editor_tagbar_states_restore)(app, kept);
                    g_string_append(s, " restored");
                    EditorTagbarStates* after = CALL(editor_tagbar_states_take)(app);
                    g_string_append_printf(s, " same after %d", CALL(editor_tagbar_states_same)(kept, after));
                    CALL(editor_tagbar_states_free)(after);
                }
                if (kept == NULL || gtk_side_pick(2)) {
                    CALL(editor_tagbar_states_free)(kept);
                    kept = now;
                } else {
                    CALL(editor_tagbar_states_free)(now);
                }
                CALL(editor_tagbar_states_restore)(NULL, kept);
                CALL(editor_tagbar_states_restore)(app, NULL);
                wait = 300;
                break;
            }
            case 9:
            case 10: { /* a row activated */
                GtkWidget* list = any_list(sd);
                guint rows = list != NULL ? g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)))) : 0;
                guint r = (guint)gtk_side_pick((gint)MAX(rows, 1));
                g_string_append_printf(s, "activate %u of %u", r, rows);
                if (r < rows) g_signal_emit_by_name(list, "activate", r);
                wait = 200;
                break;
            }
            case 11: { /* the list focused, a key typed */
                GtkWidget* list = any_list(sd);
                guint keys[] = {GDK_KEY_Escape, GDK_KEY_q, GDK_KEY_Down, GDK_KEY_Return};
                guint kv = keys[gtk_side_pick(4)];
                g_string_append_printf(s, "key %s in list %d", gdk_keyval_name(kv), list != NULL);
                if (list != NULL) {
                    gtk_widget_grab_focus(list);
                    gtk_side_wait(win, 30);
                    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
                    key(focus != NULL ? focus : list, kv);
                }
                wait = 300;
                break;
            }
            case 13:
                if (gtk_side_pick(2)) {
                    /* A passive view (a split): its own insert mark */
                    t->view_passive = !t->view_passive;
                    GtkTextMark* mark = gtk_text_buffer_get_mark(t->buffer, "passive-insert");
                    GtkTextIter it;
                    gtk_text_buffer_get_iter_at_line(t->buffer, &it, gtk_side_pick(gtk_text_buffer_get_line_count(t->buffer)));
                    if (mark == NULL) mark = gtk_text_buffer_create_mark(t->buffer, "passive-insert", &it, TRUE);
                    else gtk_text_buffer_move_mark(t->buffer, mark, &it);
                    t->view_insert = gtk_side_pick(4) > 0 ? mark : NULL;
                    /* A cursor move to follow */
                    gtk_text_buffer_get_iter_at_line(t->buffer, &it, gtk_side_pick(gtk_text_buffer_get_line_count(t->buffer)));
                    gtk_text_buffer_place_cursor(t->buffer, &it);
                    g_string_append_printf(s, "passive %d insert %d", t->view_passive, t->view_insert != NULL);
                    wait = 300;
                } else {
                    /* The sort button of the tagbar's header */
                    GtkWidget* button = widget_dump_nth(sd->paned, GTK_TYPE_BUTTON, 0);
                    g_string_append_printf(s, "sort clicked %d", button != NULL);
                    if (button != NULL) g_signal_emit_by_name(button, "clicked");
                }
                break;
            case 12:
                if (gtk_side_pick(3) == 0 && !sd->released) {
                    if (gtk_side_pick(2)) {
                        /* In Vim, the tagbar focused and the search bar shown first */
                        CALL(editor_tagbar_set_vim)(t, sd->statusline, sd->commandline);
                        gtk_side_wait(win, 30);
                        GtkWidget* list = CALL(editor_tagbar_list)(t);
                        if (list != NULL) gtk_widget_grab_focus(list);
                        GtkWidget* bar = gtk_widget_get_last_child(gtk_widget_get_parent(sd->commandline));
                        if (bar != sd->commandline) gtk_widget_set_visible(bar, TRUE);
                        g_string_append_printf(s, "focused %d bar %d, ", list != NULL, bar != sd->commandline);
                        gtk_side_wait(win, 60);
                    }
                    g_string_append(s, "release");
                    CALL(editor_tagbar_release)(t);
                    sd->released = TRUE;
                } else if (gtk_side_pick(2)) {
                    GtkWidget* list = CALL(editor_tagbar_list)(t);
                    if (gtk_side_pick(2)) {
                        /* The status line's class changed elsewhere */
                        if (gtk_widget_has_css_class(sd->statusline, "vim-statusline-inactive"))
                            gtk_widget_remove_css_class(sd->statusline, "vim-statusline-inactive");
                        else gtk_widget_add_css_class(sd->statusline, "vim-statusline-inactive");
                        g_string_append(s, "class flipped, ");
                    }
                    g_string_append_printf(s, "focus list %d", list != NULL);
                    if (list != NULL) gtk_widget_grab_focus(list);
                    GtkWidget* bar = widget_dump_nth(sd->paned, GTK_TYPE_SEARCH_BAR, 0);
                    if (bar == NULL) bar = widget_dump_nth(gtk_widget_get_parent(sd->commandline), GTK_TYPE_SEARCH_BAR, 0);
                    if (list != NULL && bar != NULL && gtk_side_pick(2)) {
                        /* Then the focus moved within the tagbar: its search entry */
                        gtk_side_wait(win, 30);
                        gtk_widget_set_visible(bar, TRUE);
                        gtk_search_bar_set_search_mode(GTK_SEARCH_BAR(bar), TRUE);
                        GtkWidget* entry = widget_dump_nth(bar, GTK_TYPE_TEXT, 0);
                        if (gtk_side_pick(2)) {
                            /* The status line's class changed elsewhere meanwhile */
                            if (gtk_widget_has_css_class(sd->statusline, "vim-statusline-inactive"))
                                gtk_widget_remove_css_class(sd->statusline, "vim-statusline-inactive");
                            else gtk_widget_add_css_class(sd->statusline, "vim-statusline-inactive");
                            g_string_append(s, ", class flipped");
                        }
                        g_string_append_printf(s, ", search entry %d", entry != NULL);
                        if (entry != NULL) gtk_widget_grab_focus(entry);
                    }
                } else if (gtk_side_pick(2)) {
                    /* Another mark moved */
                    GtkTextIter it;
                    gtk_text_buffer_get_iter_at_line(t->buffer, &it, gtk_side_pick(gtk_text_buffer_get_line_count(t->buffer)));
                    GtkTextMark* mark = gtk_text_buffer_get_mark(t->buffer, "other");
                    if (mark == NULL) gtk_text_buffer_create_mark(t->buffer, "other", &it, TRUE);
                    else gtk_text_buffer_move_mark(t->buffer, mark, &it);
                    g_string_append(s, "other mark moved");
                    wait = 300;
                } else {
                    g_string_append(s, "focus view");
                    gtk_widget_grab_focus(t->view);
                }
                break;
            default:
                wait = gtk_side_pick(2) ? 100 : 900;
                g_string_append_printf(s, "wait %d", wait);
                break;
            }
            gtk_side_wait(win, wait);
            g_string_append_c(s, '\n');
            state(app, win, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        CALL(editor_tagbar_states_free)(kept);
        for (gint i = 0; i < n_sides; i++) {
            if (!sides[i].released) CALL(editor_tagbar_release)(&sides[i].tab);
        }
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
        for (gint i = 0; i < n_sides; i++) {
            g_object_unref(sides[i].tab.buffer);
            g_free(sides[i].tab.path);
            g_free(sides[i].tab.name);
        }
        g_list_free(app->editors);
        g_list_free(app->workspaces[1].editors);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_tagbar", run);
}

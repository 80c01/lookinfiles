/* Differential test of code_problems: the C of HEAD (c_ prefix) and the
 * Rust port, side by side on the same random sequences.
 *
 * A window with the preview notebook (a Git page, a References page, a
 * Search page or none of them before it), the viewer box (sometimes
 * hidden), an entry, and an editor tab with a view on a random file. The
 * diagnostics are the real code_diag's (stored for files under the
 * workspace folder, open in a tab, or elsewhere; a task's too). Fakes
 * (wrapped, still C): editor_open_at(), editor_remove_page(),
 * editor_page_set_movable(), editor_page_set_layout_key(),
 * editor_page_show_context_menu(); the Git page is the real Git tab's
 * (Rust: git_tab_page() is not wrapped). Steps: show, open,
 * refresh, folder changed (base_dir set, changed, relative, NULL), close,
 * close the shown page (focus in it, in the entry, another page current),
 * the page dragged to an editor notebook (focus in it or not; then
 * closed if shown) and back,
 * the filter buttons toggled, a filter typed, a row activated, the label
 * middle-clicked or right-clicked (its menu's close run), the workspaces
 * hidden / shown / removed, step forward or back in the tab (with or
 * without a message callback). Compared after each step: the notebook's
 * pages (and the editor notebook's), the Problems page (widget dump:
 * summary, filter, rows; the selected row), the focus, the tab's cursor,
 * and the calls of the fakes.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=editor_open_at -Wl,--wrap=editor_remove_page
 *   -Wl,--wrap=editor_page_set_movable -Wl,--wrap=editor_page_set_layout_key
 *   -Wl,--wrap=editor_page_show_context_menu"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_problems.h"
#include "code/code_diag.h"
#include "editor/editor.h"
#include "git/git_tab.h"
#include "gtk_side.h"

void c_code_problems_show(AppData* app, EditorTab* tab);
GtkWidget* c_code_problems_open(AppData* app);
void c_code_problems_close(AppData* app);
void c_code_problems_refresh(AppData* app);
void c_code_problems_folder_changed(AppData* app);
void c_code_problems_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_code_problems_workspace_shown(AppData* app, VirtualLayout* ws);
void c_code_problems_workspace_removed(AppData* app, VirtualLayout* ws);
gboolean c_code_problems_close_shown(AppData* app);
gboolean c_code_problems_step(AppData* app, EditorTab* tab, gboolean forward, CodeNavMessageFunc message);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
typedef EditorPageCloseFunc MenuCloseFunc;
static MenuCloseFunc menu_close;
static gpointer menu_data;
static GtkWidget* menu_child;

EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint column);
EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint column) {
    (void)app;
    g_string_append_printf(events, "[open %s %d:%d]", path, line, column);
    return NULL;
}

void __wrap_editor_remove_page(AppData* app, GtkWidget* page);
void __wrap_editor_remove_page(AppData* app, GtkWidget* page) {
    (void)app;
    g_string_append(events, "[editor remove]");
    GtkWidget* nb = gtk_widget_get_ancestor(gtk_widget_get_parent(page), GTK_TYPE_NOTEBOOK);
    if (nb != NULL) gtk_notebook_remove_page(GTK_NOTEBOOK(nb), gtk_notebook_page_num(GTK_NOTEBOOK(nb), page));
}

void __wrap_editor_page_set_movable(GtkWidget* page);
void __wrap_editor_page_set_movable(GtkWidget* page) {
    (void)page;
    g_string_append(events, "[movable]");
}

void __wrap_editor_page_set_layout_key(GtkWidget* page, const gchar* key);
void __wrap_editor_page_set_layout_key(GtkWidget* page, const gchar* key) {
    (void)page;
    g_string_append_printf(events, "[layout key %s]", key);
}

void __wrap_editor_page_show_context_menu(AppData* app, GtkWidget* page, GtkWidget* label, MenuCloseFunc close,
                                          gpointer data);
void __wrap_editor_page_show_context_menu(AppData* app, GtkWidget* page, GtkWidget* label, MenuCloseFunc close,
                                          gpointer data) {
    (void)app;
    (void)label;
    g_string_append(events, "[menu]");
    menu_close = close;
    menu_data = data;
    menu_child = page;
}

static void on_message(EditorTab* tab, const gchar* message) {
    (void)tab;
    g_string_append_printf(events, "[message %s]", message);
}

typedef struct {
    AppData* app;
    EditorTab* tab;
    GtkWidget* entry;
    GtkWidget* editor_nb; /* an editor notebook the page can be dragged to */
} World;

/* The first widget of type t in w's tree (w itself included) */
static GtkWidget* find_type(GtkWidget* w, GType t) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, t);
        if (f != NULL) return f;
    }
    return NULL;
}

static gchar* state_of(gpointer data) {
    World* w = data;
    AppData* app = w->app;
    GString* s = g_string_new(NULL);
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_string_append_printf(s, "pages %d current %d:", gtk_notebook_get_n_pages(nb), gtk_notebook_get_current_page(nb));
    for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
        GtkWidget* p = gtk_notebook_get_nth_page(nb, i);
        const gchar* name = gtk_widget_get_name(p);
        g_string_append_printf(s, " %s%s", p == app->problems_page ? "PROBLEMS:" : "", name);
        if (p == app->problems_page) {
            g_string_append_printf(s, "(reorder %d detach %d)", gtk_notebook_get_tab_reorderable(nb, p),
                                   gtk_notebook_get_tab_detachable(nb, p));
        }
    }
    GtkNotebook* enb = GTK_NOTEBOOK(w->editor_nb);
    g_string_append_printf(s, "\neditor pages %d current %d", gtk_notebook_get_n_pages(enb),
                           gtk_notebook_get_current_page(enb));
    if (app->problems_page != NULL) {
        GtkWidget* lv = find_type(app->problems_page, GTK_TYPE_LIST_VIEW);
        GtkSelectionModel* m = lv != NULL ? gtk_list_view_get_model(GTK_LIST_VIEW(lv)) : NULL;
        g_string_append_printf(s, " selected %u",
                               m != NULL ? gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(m)) : 999u);
    }
    g_string_append_printf(s, "\nproblems page %s viewer %d", app->problems_page == NULL ? "none" : "set",
                           gtk_widget_get_visible(app->viewer_box));
    for (gint i = 0; i < app->num_workspaces; i++) {
        g_string_append_printf(s, " ws%d %d", i, app->workspaces[i].problems_page != NULL);
    }
    GtkWidget* focus = gtk_window_get_focus(app->window);
    g_string_append_printf(s, " focus %s", focus == NULL ? "none" : G_OBJECT_TYPE_NAME(focus));
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(w->tab->buffer, &it, gtk_text_buffer_get_insert(w->tab->buffer));
    g_string_append_printf(s, " cursor %d:%d\n", gtk_text_iter_get_line(&it), gtk_text_iter_get_line_index(&it));
    if (app->problems_page != NULL) {
        gchar* dump = widget_dump(app->problems_page);
        g_string_append(s, dump);
        g_free(dump);
    }
    return g_string_free(s, FALSE);
}

static const gchar* const PATHS[] = {"/p/a.c", "/p/sub/b.py", "/q/c.c", "/p/a.c", "/elsewhere/d.h"};
static const gchar* const BASES[] = {"/p", "/p/", "/q", "/", "rel", NULL, "/p/sub", "/p/a.c"};
static const gchar* const MESSAGES[] = {"expected ';'", "unused <x> & y", "two\nlines\r\n\tthree", "Café", ""};
static const gchar* const SOURCES[] = {NULL, "clang", "", "pyflakes"};
static const gchar* const NEEDLES[] = {"", "unused", "B.PY", "clang", "zz", "a.c", "café"};
static const gchar* const TEXTS[] = {"int x = y\nfoo bar\n\nend\n", "é\nline two here\n", ""};

static GPtrArray* some_diags(void) {
    GPtrArray* d = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_diagnostic_free);
    gint n = gtk_side_pick(5);
    for (gint i = 0; i < n; i++) {
        LspDiagnostic* x = g_new0(LspDiagnostic, 1);
        x->line = gtk_side_pick(5);
        x->column = gtk_side_pick(10);
        x->end_line = x->line;
        x->end_column = x->column + gtk_side_pick(4);
        /* GTK aborts on a column inside a character (in C as in Rust): the
         * only one is byte 1 of "é" (TEXTS[1], line 0) */
        if (x->line == 0 && x->column == 1) x->column = 0;
        if (x->end_line == 0 && x->end_column == 1) x->end_column = 2;
        x->severity = 1 + gtk_side_pick(4);
        x->message = g_strdup(GTK_SIDE_SOME(MESSAGES));
        x->source = g_strdup(GTK_SIDE_SOME(SOURCES));
        g_ptr_array_add(d, x);
    }
    return d;
}

static GtkWidget* named_page(const gchar* name) {
    GtkWidget* p = gtk_label_new(name);
    gtk_widget_set_name(p, name);
    return p;
}

/* The real Git tab (Rust: never wrapped), its page named "git": built in
 * the Bookmarks view so that it reads no repository, then shown */
static void real_git_page(AppData* app) {
    gint view = app->sidebar_view;
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    git_tab_init(app);
    app->sidebar_view = view;
    GtkWidget* p = git_tab_page(app);
    gtk_widget_set_name(p, "git");
    gtk_widget_set_visible(p, TRUE);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        app->base_dir = g_strdup(GTK_SIDE_SOME(BASES));
        EditorTab* tab = w.tab = g_new0(EditorTab, 1);
        tab->path = g_strdup(gtk_side_pick(4) == 0 ? "/elsewhere/d.h" : "/p/a.c");
        tab->buffer = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_text(tab->buffer, GTK_SIDE_SOME(TEXTS), -1);
        tab->view = gtk_text_view_new_with_buffer(tab->buffer);
        app->editors = g_list_append(NULL, tab);
        app->notebook = gtk_notebook_new();
        gtk_widget_set_vexpand(app->notebook, TRUE);
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("preview"), NULL);
        if (gtk_side_pick(2)) real_git_page(app);
        if (gtk_side_pick(2)) {
            app->refs_page = named_page("refs");
            gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->refs_page, NULL);
        }
        if (gtk_side_pick(2)) {
            app->search_page = named_page("search");
            gtk_notebook_insert_page(GTK_NOTEBOOK(app->notebook), app->search_page, NULL, gtk_side_pick(2));
        }
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("last"), NULL);
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        gtk_widget_set_visible(app->viewer_box, gtk_side_pick(3) != 0);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        w.entry = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), w.entry);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_widget_set_size_request(scroll, 200, -1);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), tab->view);
        gtk_box_append(GTK_BOX(box), scroll);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        w.editor_nb = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(w.editor_nb), named_page("editor"), NULL);
        gtk_box_append(GTK_BOX(box), w.editor_nb);
        app->window = GTK_WINDOW(gtk_window_new());
        gtk_window_set_default_size(app->window, 900, 500);
        gtk_window_set_child(app->window, box);
        gtk_window_present(app->window);
        app->num_workspaces = 1 + gtk_side_pick(3);
        app->current_ws = gtk_side_pick(app->num_workspaces + 1) - (gtk_side_pick(8) == 0 ? 1 : 0);
        menu_close = NULL;
        for (gint k = 0; k < 2 + gtk_side_pick(3); k++) {
            const gchar* path = GTK_SIDE_SOME(PATHS);
            code_diag_store(app, path, NULL, some_diags());
        }
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(GTK_WIDGET(app->window));
        GString* s = g_string_new(NULL);
        g_string_truncate(events, 0);
        gint steps = 5 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(21);
            if (app->problems_page == NULL && gtk_side_pick(3) == 0) what = gtk_side_pick(2) ? 0 : 1; /* mostly open */
            switch (what) {
            case 0: case 1:
                g_string_append(s, "show");
                CALL(code_problems_show)(gtk_side_pick(20) == 0 ? NULL : app, tab);
                break;
            case 2: {
                GtkWidget* p = CALL(code_problems_open)(gtk_side_pick(20) == 0 ? NULL : app);
                g_string_append_printf(s, "open: %d", p != NULL && p == app->problems_page);
                break;
            }
            case 3:
                g_string_append(s, "refresh");
                CALL(code_problems_refresh)(gtk_side_pick(20) == 0 ? NULL : app);
                break;
            case 4: {
                if (gtk_side_pick(2)) {
                    g_free(app->base_dir);
                    app->base_dir = g_strdup(GTK_SIDE_SOME(BASES));
                }
                g_string_append_printf(s, "folder %s", app->base_dir != NULL ? app->base_dir : "(null)");
                CALL(code_problems_folder_changed)(app);
                break;
            }
            case 5: {
                gint k = gtk_side_pick(4);
                if (k == 0) {
                    g_string_append(s, "store");
                    code_diag_store(app, GTK_SIDE_SOME(PATHS), NULL, some_diags());
                } else if (k == 1) {
                    g_string_append(s, "forget");
                    code_diag_forget(app, GTK_SIDE_SOME(PATHS));
                } else {
                    GPtrArray* entries = g_ptr_array_new_with_free_func((GDestroyNotify)code_diag_entry_free);
                    GPtrArray* d = some_diags();
                    for (guint j = 0; j < d->len; j++) {
                        CodeDiagEntry* e = g_new0(CodeDiagEntry, 1);
                        e->path = g_strdup(GTK_SIDE_SOME(PATHS));
                        LspDiagnostic* x = g_ptr_array_index(d, j);
                        e->diag = *x;
                        e->diag.message = g_strdup(x->message);
                        e->diag.source = g_strdup(x->source);
                        g_ptr_array_add(entries, e);
                    }
                    g_ptr_array_unref(d);
                    g_string_append_printf(s, "task %u", entries->len);
                    code_diag_set_task(app, entries);
                    g_ptr_array_unref(entries);
                }
                if (gtk_side_pick(2)) {
                    g_string_append(s, " refresh");
                    CALL(code_problems_refresh)(app);
                }
                break;
            }
            case 6:
                g_string_append(s, "close");
                CALL(code_problems_close)(gtk_side_pick(20) == 0 ? NULL : app);
                break;
            case 7: {
                gint k = gtk_side_pick(4);
                if (k == 0) gtk_widget_grab_focus(w.entry);
                else if (k == 1) gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
                else if (k == 3 && app->problems_page != NULL) { /* the focus in the page */
                    GtkWidget* lv = find_type(app->problems_page, GTK_TYPE_LIST_VIEW);
                    if (lv != NULL) gtk_widget_grab_focus(lv);
                    gtk_side_settle(GTK_WIDGET(app->window));
                }
                gboolean closed = CALL(code_problems_close_shown)(gtk_side_pick(20) == 0 ? NULL : app);
                g_string_append_printf(s, "close shown (%d): %d", k, closed);
                break;
            }
            case 8: case 9: {
                if (app->problems_page == NULL) {
                    g_string_append(s, "no page to filter");
                    break;
                }
                gint n = widget_dump_count(app->problems_page, GTK_TYPE_TOGGLE_BUTTON);
                if (n > 0 && gtk_side_pick(2)) {
                    GtkWidget* b = widget_dump_nth(app->problems_page, GTK_TYPE_TOGGLE_BUTTON, gtk_side_pick(n));
                    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(b), !gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(b)));
                    g_string_append(s, "toggle");
                } else {
                    GtkWidget* e = widget_dump_nth(app->problems_page, GTK_TYPE_SEARCH_ENTRY, 0);
                    const gchar* t = GTK_SIDE_SOME(NEEDLES);
                    if (e != NULL) {
                        gtk_editable_set_text(GTK_EDITABLE(e), t);
                        g_signal_emit_by_name(e, "search-changed");
                    }
                    g_string_append_printf(s, "filter '%s'", t);
                }
                break;
            }
            case 10: {
                GtkWidget* list = app->problems_page != NULL ? widget_dump_nth(app->problems_page, GTK_TYPE_LIST_VIEW, 0) : NULL;
                if (list == NULL) {
                    g_string_append(s, "no list");
                    break;
                }
                GListModel* m = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
                guint n = g_list_model_get_n_items(m);
                guint pos = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                g_string_append_printf(s, "activate %u of %u", pos, n);
                if (n > 0) g_signal_emit_by_name(list, "activate", pos);
                break;
            }
            case 11: {
                GtkWidget* page = app->problems_page;
                if (page == NULL) {
                    g_string_append(s, "no label");
                    break;
                }
                GtkWidget* label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(app->notebook), page);
                if (label == NULL) {
                    g_string_append(s, "label out of the notebook");
                    break;
                }
                GListModel* ctls = gtk_widget_observe_controllers(label);
                gboolean middle = gtk_side_pick(2);
                for (guint k = 0; k < g_list_model_get_n_items(ctls); k++) {
                    GtkEventController* c = g_list_model_get_item(ctls, k);
                    if (GTK_IS_GESTURE_CLICK(c)) {
                        guint b = gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c));
                        if (middle && b == GDK_BUTTON_MIDDLE) g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
                        if (!middle && b == GDK_BUTTON_SECONDARY) g_signal_emit_by_name(c, "pressed", 1, 2.0, 2.0);
                    }
                    g_object_unref(c);
                }
                g_object_unref(ctls);
                g_string_append_printf(s, "label %s", middle ? "middle" : "right");
                if (!middle && menu_close != NULL && gtk_side_pick(2)) {
                    g_string_append(s, " menu close");
                    MenuCloseFunc f = menu_close;
                    menu_close = NULL;
                    f(menu_child, menu_data);
                }
                break;
            }
            case 12: case 13: {
                gint k = gtk_side_pick(app->num_workspaces);
                VirtualLayout* ws = &app->workspaces[k];
                gint op = gtk_side_pick(3);
                if (op == 0) {
                    g_string_append_printf(s, "ws %d hidden", k);
                    CALL(code_problems_workspace_hidden)(app, gtk_side_pick(20) == 0 ? NULL : ws);
                } else if (op == 1) {
                    g_string_append_printf(s, "ws %d shown", k);
                    CALL(code_problems_workspace_shown)(app, ws);
                } else {
                    g_string_append_printf(s, "ws %d removed", k);
                    CALL(code_problems_workspace_removed)(app, ws);
                }
                break;
            }
            case 14: case 15: {
                gboolean fw = gtk_side_pick(2);
                gboolean ok = CALL(code_problems_step)(gtk_side_pick(20) == 0 ? NULL : app, tab, fw,
                                                       gtk_side_pick(4) == 0 ? NULL : on_message);
                g_string_append_printf(s, "step %d: %d", fw, ok);
                break;
            }
            case 16: {
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(tab->buffer, &it,
                                                   gtk_side_pick(gtk_text_buffer_get_char_count(tab->buffer) + 1));
                gtk_text_buffer_place_cursor(tab->buffer, &it);
                g_string_append_printf(s, "cursor %d", gtk_text_iter_get_offset(&it));
                break;
            }
            case 18: { /* the page dragged to the editor notebook or back */
                GtkWidget* page = app->problems_page;
                GtkWidget* nb = page != NULL ? gtk_widget_get_ancestor(gtk_widget_get_parent(page), GTK_TYPE_NOTEBOOK) : NULL;
                if (nb == NULL) {
                    g_string_append(s, "drag: no page");
                    break;
                }
                GtkWidget* to = nb == app->notebook ? w.editor_nb : app->notebook;
                GtkWidget* label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), page);
                g_object_ref(page);
                if (label != NULL) g_object_ref(label);
                gtk_notebook_remove_page(GTK_NOTEBOOK(nb), gtk_notebook_page_num(GTK_NOTEBOOK(nb), page));
                gint at = gtk_notebook_append_page(GTK_NOTEBOOK(to), page, label);
                gtk_notebook_set_current_page(GTK_NOTEBOOK(to), at);
                if (gtk_side_pick(2)) gtk_widget_grab_focus(find_type(page, GTK_TYPE_LIST_VIEW));
                g_object_unref(page);
                if (label != NULL) g_object_unref(label);
                g_string_append_printf(s, "drag to %s", to == app->notebook ? "preview" : "editor");
                if (gtk_side_pick(2)) { /* then Ctrl+W */
                    gtk_side_settle(GTK_WIDGET(app->window));
                    g_string_append_printf(s, "; close shown: %d", CALL(code_problems_close_shown)(app));
                }
                break;
            }
            case 17:
                gtk_widget_grab_focus(gtk_side_pick(2) ? w.entry : tab->view);
                g_string_append(s, "focus");
                break;
            default:
                g_string_append(s, "idle");
                break;
            }
            gtk_side_settle(GTK_WIDGET(app->window));
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_append_printf(s, "events %s\n", events->str);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        for (gint k = 0; k < app->num_workspaces; k++) g_clear_object(&app->workspaces[k].problems_page);
        CALL(code_problems_close)(app);
        git_tab_cleanup(app);
        gtk_window_destroy(app->window);
        gtk_side_wait(NULL, 30);
        code_diag_shutdown(app);
        g_list_free(app->editors);
        /* tab and app leak: list rows may still be bound */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_problems", run);
}

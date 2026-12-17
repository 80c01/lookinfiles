/* Differential test of ipynb_tab (tools/rust_difftest.sh
 * src/jupyter/ipynb_tab.c, with EXTRA_CFLAGS the renames of the functions
 * of ipynb_tab_private.h and the --wrap= of EXTRA_LDFLAGS), on the frame of
 * gtk_side.h. The tabs are the module's own, in a window made by hand: an
 * AppData with the preview notebook (app->notebook) and a second notebook,
 * two workspaces, the side's folder (base_dir) holding notebooks (those of
 * ipynb_side.h, an empty one, one not JSON, one of nbformat 3, a folder, a
 * text file); no Python in PATH, so a run says why it cannot start. The C
 * functions the module calls that need the whole application are wrapped:
 * editor_add_page*() append to the notebook asked (logged),
 * editor_remove_page() takes the page out, editor_page_show_context_menu()
 * logs and closes the tab (its Close) or not, remote_path_display() and
 * remote_path_locate() answer for a local folder. The dialogs of saving are
 * answered (a button at random). The other files of the tab are the Rust:
 * both sides call them (and they call the Rust tab: what each side checks
 * is its own building of the cells, its keys and its tabs).
 * Each round: a few notebooks opened, then random steps: open a file (named
 * or not, dedicated or not), a new notebook, text typed in a cell, a key to
 * the tab (the tab's own keys and the others), a key to a rendered Markdown
 * cell, a cell's action button or type item clicked, a cell focused,
 * focus_cell / render_cell / refresh_cell / refresh_time / insert_cell /
 * queue_rebuild / rebuild_cells called, save_focused, save_all,
 * close_shown, the tab label's middle and right clicks, a workspace hidden
 * and the other shown, a workspace removed, the tagbars shown or hidden,
 * tagbar_list, find, a notebook page shown, a wait; then the saves
 * pending noted and done (their timer would race the step). Compared after each
 * step (once still): the calls logged, the pages of the notebooks, each
 * tab's fields (not whether the scroll is still kept: a matter of frames),
 * notebook, labels and widget tree, the workspaces' kept
 * pages, the widget with the focus, the files of the folder (ids masked),
 * the dialogs shown, every message logged; the side's folder masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "ipynb_side.h"
#include "core/remote_path.h"
#include "editor/editor.h"
#include "jupyter/ipynb_tab.h"
#include "widgets/dialog.h"

#include <errno.h>
#include <unistd.h>

gboolean c_ipynb_tab_open(AppData* app, const gchar* name, const gchar* full, gboolean dedicated);
void c_ipynb_tab_new_untitled(AppData* app, GtkNotebook* nb);
gboolean c_ipynb_tab_save_focused(AppData* app);
void c_ipynb_tab_save_all(AppData* app);
gboolean c_ipynb_tab_close_shown(AppData* app);
void c_ipynb_tab_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_ipynb_tab_workspace_shown(AppData* app, VirtualLayout* ws);
void c_ipynb_tab_workspace_removed(AppData* app, VirtualLayout* ws);
void c_ipynb_tab_set_tagbar_shown(AppData* app, gboolean shown);
GtkWidget* c_ipynb_tab_tagbar_list(GtkWidget* page);
IpynbTab* c_ipynb_tab_of(GtkWidget* root);
IpynbTab* c_ipynb_tab_find(AppData* app, const gchar* path);
void c_ipynb_tab_focus_cell(IpynbTab* t, guint index);
void c_ipynb_tab_insert_cell(IpynbTab* t, guint at, IpynbCellType type);
void c_ipynb_tab_refresh_cell(IpynbTab* t, guint index);
void c_ipynb_tab_refresh_time(IpynbTab* t, guint index);
void c_ipynb_tab_render_cell(IpynbTab* t, guint index);
void c_ipynb_tab_rebuild_cells(IpynbTab* t);
void c_ipynb_tab_queue_rebuild(IpynbTab* t, guint focus);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* side_dir;
static AppData* app;
static GtkWidget* win;
static GtkWidget* nb2; /* a notebook of the editor panel */
static GString* events;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** a = g_strsplit(text, side_dir, -1);
    gchar* b = g_strjoinv("$DIR", a);
    g_strfreev(a);
    GRegex* id = g_regex_new("\"id\": \"[^\"]*\"", 0, 0, NULL);
    gchar* c = g_regex_replace_literal(id, b, -1, 0, "\"id\": \"…\"", 0, NULL);
    g_regex_unref(id);
    g_free(b);
    /* g_file_set_contents()'s temporary file has a random suffix */
    GRegex* tmp = g_regex_new("\\.ipynb\\.[A-Za-z0-9]{6}\\b", 0, 0, NULL);
    gchar* d = g_regex_replace_literal(tmp, c, -1, 0, ".ipynb.XXXXXX", 0, NULL);
    g_regex_unref(tmp);
    g_free(c);
    return d;
}

static void log_page(const gchar* what, GtkWidget* child) {
    IpynbTab* t = ipynb_tab_of(child);
    IPYNB_LOG("%s(%s) ", what, t != NULL ? t->name : "?");
}

static void append_to(GtkNotebook* nb, GtkWidget* child, GtkWidget* label) {
    gint page = gtk_notebook_append_page(nb, child, label);
    gtk_notebook_set_tab_reorderable(nb, child, TRUE);
    gtk_notebook_set_tab_detachable(nb, child, TRUE);
    gtk_notebook_set_current_page(nb, page);
}

void __wrap_editor_add_page(AppData* a, GtkWidget* child, GtkWidget* label) {
    log_page("add_page", child);
    append_to(GTK_NOTEBOOK(nb2), child, label);
    (void)a;
}

void __wrap_editor_add_page_like_file(AppData* a, GtkWidget* child, GtkWidget* label) {
    log_page("add_page_like_file", child);
    append_to(GTK_NOTEBOOK(a->notebook), child, label);
}

void __wrap_editor_add_page_to(AppData* a, GtkNotebook* nb, GtkWidget* child, GtkWidget* label) {
    log_page(GTK_WIDGET(nb) == a->notebook ? "add_page_to(preview)" : "add_page_to(panel)", child);
    append_to(nb, child, label);
}

void __wrap_editor_remove_page(AppData* a, GtkWidget* child) {
    (void)a;
    log_page("remove_page", child);
    GtkWidget* nb = gtk_widget_get_ancestor(gtk_widget_get_parent(child), GTK_TYPE_NOTEBOOK);
    if (nb != NULL) gtk_notebook_remove_page(GTK_NOTEBOOK(nb), gtk_notebook_page_num(GTK_NOTEBOOK(nb), child));
}

void __wrap_editor_page_show_context_menu(AppData* a, GtkWidget* child, GtkWidget* target, EditorPageCloseFunc on_close,
                                          gpointer data) {
    (void)a;
    log_page("context_menu", child);
    IPYNB_LOG("target-is-label %d ", ipynb_tab_of(child) != NULL && target == ipynb_tab_of(child)->tab_label);
    if (on_close != NULL && gtk_side_pick(2) == 0) {
        IPYNB_LOG("close ");
        on_close(child, data);
    }
}

gchar* __wrap_remote_path_display(AppData* a, const gchar* path) {
    (void)a;
    return g_strdup(path);
}

gboolean __wrap_remote_path_locate(AppData* a, const gchar* path, SshTarget* target, gchar** remote, gchar** machine) {
    (void)a;
    (void)path;
    (void)target;
    (void)remote;
    (void)machine;
    return FALSE;
}

/* --- The dialogs of saving --- */

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* top_dialog(void) {
    GtkWidget* found = NULL;
    GtkWidget* overlay = gtk_window_get_child(GTK_WINDOW(win));
    for (GtkWidget* c = gtk_widget_get_first_child(overlay); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* d = find_type(c, APP_TYPE_DIALOG);
        if (d != NULL) found = d;
    }
    return found;
}

static gint dialogs_left;

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = top_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gchar* dump = ipynb_side_dump(dialog);
    gchar* m = masked(dump);
    g_string_append_printf(events, "[dialog\n%s", m);
    g_free(m);
    g_free(dump);
    GtkWidget* entry = find_type(dialog, GTK_TYPE_ENTRY);
    if (entry != NULL && gtk_side_pick(3) == 0) {
        static const gchar* const NAMES[] = {"Saved.ipynb", "sub/none.ipynb", "Other"};
        gchar* typed = g_build_filename(side_dir, GTK_SIDE_SOME(NAMES), NULL);
        gtk_editable_set_text(GTK_EDITABLE(entry), typed);
        g_free(typed);
    }
    gint answer = --dialogs_left <= 0 ? 1 : gtk_side_pick(5);
    g_string_append_printf(events, " answer %d]", answer);
    switch (answer) {
    case 0:
    case 4:
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
        break;
    case 1:
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
        break;
    case 2:
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_NO);
        break;
    default:
        app_dialog_dismiss_top(GTK_WINDOW(win));
        break;
    }
    return G_SOURCE_CONTINUE;
}

/* --- State --- */

static gint tab_index(IpynbTab* t) {
    for (guint i = 0; app->ipynb_pages != NULL && i < app->ipynb_pages->len; i++) {
        if (ipynb_tab_of(g_ptr_array_index(app->ipynb_pages, i)) == t) return (gint)i;
    }
    return -1;
}

static void notebook_state(GString* s, const gchar* name, GtkNotebook* nb) {
    gint n = gtk_notebook_get_n_pages(nb);
    g_string_append_printf(s, "%s %d pages, current %d:", name, n, gtk_notebook_get_current_page(nb));
    for (gint i = 0; i < n; i++) {
        GtkWidget* page = gtk_notebook_get_nth_page(nb, i);
        IpynbTab* t = ipynb_tab_of(page);
        g_string_append_printf(s, " [%d %s label-ok %d]", tab_index(t), t != NULL ? t->name : "?",
                               t != NULL && gtk_notebook_get_tab_label(nb, page) == t->tab_label);
    }
    g_string_append_c(s, '\n');
}

/* Where the focus is: a tab's widget (its cell view, rendered view...) */
static void focus_state(GString* s) {
    GtkWidget* f = gtk_root_get_focus(GTK_ROOT(win));
    g_string_append_printf(s, "focus %s", f != NULL ? G_OBJECT_TYPE_NAME(f) : "none");
    for (guint i = 0; f != NULL && app->ipynb_pages != NULL && i < app->ipynb_pages->len; i++) {
        IpynbTab* t = ipynb_tab_of(g_ptr_array_index(app->ipynb_pages, i));
        if (t == NULL || !gtk_widget_is_ancestor(f, t->root)) continue;
        g_string_append_printf(s, " in tab %u", i);
        for (guint k = 0; k < t->views->len; k++) {
            GtkWidget* v = g_ptr_array_index(t->views, k);
            GtkWidget* rendered = g_object_get_data(G_OBJECT(v), "lookin-ipynb-rendered");
            if (f == v || gtk_widget_is_ancestor(f, v)) g_string_append_printf(s, " view %u", k);
            if (rendered != NULL && (f == rendered || gtk_widget_is_ancestor(f, rendered))) {
                g_string_append_printf(s, " rendered %u", k);
            }
        }
    }
    g_string_append_c(s, '\n');
}

static gint compare_names(gconstpointer a, gconstpointer b) {
    return g_strcmp0(*(const gchar* const*)a, *(const gchar* const*)b);
}

static void files_state(GString* s) {
    GDir* d = g_dir_open(side_dir, 0, NULL);
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    const gchar* name;
    while (d != NULL && (name = g_dir_read_name(d)) != NULL) g_ptr_array_add(names, g_strdup(name));
    if (d != NULL) g_dir_close(d);
    g_ptr_array_sort(names, compare_names);
    GPtrArray* sorted = names;
    for (guint i = 0; i < sorted->len; i++) {
        const gchar* n = g_ptr_array_index(sorted, i);
        gchar* path = g_build_filename(side_dir, n, NULL);
        gchar* text = NULL;
        if (g_file_test(path, G_FILE_TEST_IS_REGULAR) && g_file_get_contents(path, &text, NULL, NULL)) {
            gchar* m = masked(text);
            g_string_append_printf(s, "file %s: %s\n", n, m);
            g_free(m);
            g_free(text);
        } else {
            g_string_append_printf(s, "file %s (not a file)\n", n);
        }
        g_free(path);
    }
    g_ptr_array_unref(names);
}

static void tab_state(GString* s, IpynbTab* t, guint i) {
    gchar* json = ipynb_doc_to_json(t->doc);
    gchar* path = masked(t->path);
    gchar* dir = masked(t->dir);
    gchar* doc = masked(json);
    g_string_append_printf(s,
                           "tab %u %s path %s dir %s closed %d dirty %d current %u anchor %d extending %d focus_after %u "
                           "rebuild %d chord %d views %u building %d save %d width %d\ndoc %s\n",
                           i, t->name, path, dir, t->closed, t->dirty, t->current,
                           t->anchor != 0 ? ipynb_doc_find_cell(t->doc, t->anchor) : -2, t->extending, t->focus_after,
                           t->rebuild_source != 0, t->chord_k, t->views->len, t->building,
                           t->save_source != 0,
                           t->label_text != NULL ? gtk_label_get_width_chars(GTK_LABEL(t->label_text)) : -2, doc);
    g_free(doc);
    g_free(dir);
    g_free(path);
    g_free(json);
    g_string_append(s, "editing");
    for (guint k = 0; k < ipynb_doc_n_cells(t->doc); k++) {
        if (g_hash_table_contains(t->editing, GUINT_TO_POINTER(ipynb_doc_cell_key(t->doc, k)))) {
            g_string_append_printf(s, " %u", k);
        }
    }
    gchar* tip = masked(gtk_widget_get_tooltip_text(t->tab_label));
    g_string_append_printf(s, "\nstatus [%s] error %d info [%s] label [%s] tip [%s] mapped %d\n",
                           gtk_label_get_text(GTK_LABEL(t->status)), gtk_widget_has_css_class(t->status, "ipynb-error"),
                           gtk_label_get_text(GTK_LABEL(t->info)), gtk_label_get_text(GTK_LABEL(t->label_text)), tip,
                           gtk_widget_get_mapped(t->root));
    g_free(tip);
    gchar* dump = ipynb_side_dump(t->root);
    gchar* m = masked(dump);
    g_string_append(s, m);
    g_free(m);
    g_free(dump);
    dump = ipynb_side_dump(t->tab_label);
    m = masked(dump);
    g_string_append(s, m);
    g_free(m);
    g_free(dump);
}

/* The status labels of the tabs seen, held: a tab destroyed with its
 * window or workspace while changed and without a file sets its status
 * then in C, its label gone (ipynb_tab.c's on_root_destroy(), fixed in the
 * Rust: the tab closed first) */
static GHashTable* held;

static void hold_status(IpynbTab* t) {
    if (t != NULL && !g_hash_table_contains(held, t->status)) {
        g_hash_table_add(held, g_object_ref(t->status));
    }
}

static void hold_all(void) {
    for (guint i = 0; app->ipynb_pages != NULL && i < app->ipynb_pages->len; i++) {
        hold_status(ipynb_tab_of(g_ptr_array_index(app->ipynb_pages, i)));
    }
    for (gint w = 0; w < app->num_workspaces; w++) {
        GPtrArray* kept = app->workspaces[w].ipynb_pages;
        for (guint i = 0; kept != NULL && i < kept->len; i++) hold_status(ipynb_tab_of(g_ptr_array_index(kept, i)));
    }
}

/* GTK's debug message of each frame drawn with a symbolic icon: their
 * count is the frames' */
static void drop_frame_messages(void) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at;
    while ((at = strstr(gtk_side_log->str, NOISE)) != NULL) {
        g_string_erase(gtk_side_log, at - gtk_side_log->str, sizeof NOISE - 1);
    }
}

static gchar* state_text(gpointer data) {
    (void)data;
    hold_all();
    GString* s = g_string_new(NULL);
    notebook_state(s, "preview", GTK_NOTEBOOK(app->notebook));
    notebook_state(s, "panel", GTK_NOTEBOOK(nb2));
    for (gint w = 0; w < app->num_workspaces; w++) {
        GPtrArray* kept = app->workspaces[w].ipynb_pages;
        g_string_append_printf(s, "workspace %d%s kept", w, w == app->current_ws ? " (current)" : "");
        for (guint i = 0; kept != NULL && i < kept->len; i++) {
            IpynbTab* t = ipynb_tab_of(g_ptr_array_index(kept, i));
            g_string_append_printf(s, " [%d %s]", tab_index(t), t != NULL ? t->name : "?");
        }
        g_string_append_printf(s, "%s\n", kept == NULL ? " none" : "");
    }
    for (guint i = 0; app->ipynb_pages != NULL && i < app->ipynb_pages->len; i++) {
        IpynbTab* t = ipynb_tab_of(g_ptr_array_index(app->ipynb_pages, i));
        if (t != NULL) tab_state(s, t, i);
    }
    focus_state(s);
    files_state(s);
    return g_string_free(s, FALSE);
}

static void record(GString* s, const gchar* label) {
    gchar* text = state_text(NULL);
    g_string_append(s, text);
    g_free(text);
    gchar* m = masked(ipynb_calls->str);
    g_string_append_printf(s, "calls: %s\n", m);
    g_free(m);
    g_string_truncate(ipynb_calls, 0);
    m = masked(events->str);
    g_string_append_printf(s, "events %s\n", m);
    g_free(m);
    g_string_truncate(events, 0);
    drop_frame_messages();
    m = masked(gtk_side_log->str);
    g_string_assign(gtk_side_log, m);
    g_free(m);
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

/* The saves pending (ipynb_save.rs's timer of a second, which a slow step
 * on a busy machine outlasts or not): noted, then done now */
static void flush_save(GString* s, IpynbTab* t) {
    if (t == NULL || t->save_source == 0) return;
    g_string_append_printf(s, " [save pending %s]", t->name);
    ipynb_tab_save_now(t);
}

/* The tagbars' pending timers (the headings read again 600 ms after a
 * change, the cursor followed, the scroll): run until they are done, so a
 * slower side is not caught before its refresh */
static gboolean tagbar_pending(IpynbTab* t) {
    return t != NULL && t->tagbar != NULL && g_main_context_find_source_by_user_data(NULL, t->tagbar) != NULL;
}

static gboolean any_tagbar_pending(void) {
    for (guint i = 0; app->ipynb_pages != NULL && i < app->ipynb_pages->len; i++) {
        if (tagbar_pending(ipynb_tab_of(g_ptr_array_index(app->ipynb_pages, i)))) return TRUE;
    }
    for (gint w = 0; w < app->num_workspaces; w++) {
        GPtrArray* kept = app->workspaces[w].ipynb_pages;
        for (guint i = 0; kept != NULL && i < kept->len; i++) {
            if (tagbar_pending(ipynb_tab_of(g_ptr_array_index(kept, i)))) return TRUE;
        }
    }
    return FALSE;
}

static void flush_tagbars(void) {
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (any_tagbar_pending() && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
}

static void flush_saves(GString* s) {
    for (guint i = 0; app->ipynb_pages != NULL && i < app->ipynb_pages->len; i++) {
        flush_save(s, ipynb_tab_of(g_ptr_array_index(app->ipynb_pages, i)));
    }
    for (gint w = 0; w < app->num_workspaces; w++) {
        GPtrArray* kept = app->workspaces[w].ipynb_pages;
        for (guint i = 0; kept != NULL && i < kept->len; i++) flush_save(s, ipynb_tab_of(g_ptr_array_index(kept, i)));
    }
}

/* --- Steps --- */

static const gchar* const FILES[] = {"a.ipynb", "b.ipynb", "c.ipynb", "d.ipynb", "Empty.ipynb", "Blank.ipynb",
                                     "bad.ipynb", "old.ipynb", "Folder.ipynb", "text.txt", "Missing.ipynb",
                                     "UP.IPYNB", "Untitled.ipynb", "Saved.ipynb"};

static void make_files(void) {
    gtk_side_remove_tree(side_dir);
    g_mkdir_with_parents(side_dir, 0700);
    for (guint i = 0; i < 4; i++) {
        gchar* path = g_build_filename(side_dir, FILES[i], NULL);
        g_file_set_contents(path, IPYNB_DOCS[i], -1, NULL);
        g_free(path);
    }
    static const gchar* const OTHERS[][2] = {
        {"Empty.ipynb", ""},
        {"Blank.ipynb", " \n\t\n"},
        {"bad.ipynb", "{not json"},
        {"old.ipynb", "{\"worksheets\": [{\"cells\": []}], \"metadata\": {}, \"nbformat\": 3, \"nbformat_minor\": 0}"},
        {"text.txt", "text"},
        {"UP.IPYNB", "{\"cells\": [{\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [],"
                     " \"source\": \"x\"}], \"metadata\": {\"language_info\": {\"name\": \"julia\"}}, \"nbformat\": 4,"
                     " \"nbformat_minor\": 5}"},
    };
    for (guint i = 0; i < G_N_ELEMENTS(OTHERS); i++) {
        gchar* path = g_build_filename(side_dir, OTHERS[i][0], NULL);
        g_file_set_contents(path, OTHERS[i][1], -1, NULL);
        g_free(path);
    }
    gchar* folder = g_build_filename(side_dir, "Folder.ipynb", NULL);
    g_mkdir(folder, 0700);
    g_free(folder);
}

/* A tab at random (NULL: none) */
static IpynbTab* some_tab(void) {
    guint n = app->ipynb_pages != NULL ? app->ipynb_pages->len : 0;
    if (n == 0) return NULL;
    return ipynb_tab_of(g_ptr_array_index(app->ipynb_pages, (guint)gtk_side_pick((gint)n)));
}

static GtkEventController* key_controller(GtkWidget* w, gboolean capture) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; found == NULL && i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) &&
            (gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) == capture) {
            found = c;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static GtkGesture* click_gesture(GtkWidget* w, guint button) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkGesture* found = NULL;
    for (guint i = 0; found == NULL && i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button) {
            found = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static void send_key(GString* s, GtkEventController* ctrl, guint kv, GdkModifierType mods) {
    gboolean taken = FALSE;
    if (ctrl == NULL) {
        g_string_append(s, " no controller");
        return;
    }
    g_signal_emit_by_name(ctrl, "key-pressed", kv, 0, mods, &taken);
    g_string_append_printf(s, " key %s %d -> %d", gdk_keyval_name(kv), mods, taken);
}

static void collect_buttons(GtkWidget* w, GPtrArray* out) {
    /* (not a menu button's own toggle: its menu is step 11's) */
    if (GTK_IS_BUTTON(w) && gtk_widget_get_ancestor(w, GTK_TYPE_MENU_BUTTON) == NULL &&
        gtk_widget_get_ancestor(w, GTK_TYPE_POPOVER) == NULL) {
        g_ptr_array_add(out, w);
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect_buttons(c, out);
    }
}

static void collect_menu_buttons(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_MENU_BUTTON(w)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect_menu_buttons(c, out);
    }
}

static void type_text(IpynbTab* t, GString* s) {
    if (t->views->len == 0) return;
    guint k = (guint)gtk_side_pick((gint)t->views->len);
    static const gchar* const TEXTS[] = {"x", "\n# New", "# Head\n", "", " ", "\tz = 2", "é"};
    GtkTextBuffer* b = gtk_text_view_get_buffer(g_ptr_array_index(t->views, k));
    GtkTextIter at;
    if (gtk_side_pick(2)) {
        gtk_text_buffer_get_end_iter(b, &at);
    } else {
        gtk_text_buffer_get_start_iter(b, &at);
    }
    const gchar* text = GTK_SIDE_SOME(TEXTS);
    if (text[0] == '\0') {
        gtk_text_buffer_set_text(b, "", -1);
    } else {
        gtk_text_buffer_insert(b, &at, text, -1);
    }
    g_string_append_printf(s, "typed in %u", k);
}

static const guint TAB_KEYS[][2] = {
    {GDK_KEY_k, GDK_CONTROL_MASK},
    {GDK_KEY_o, GDK_CONTROL_MASK},
    {GDK_KEY_O, GDK_CONTROL_MASK},
    {GDK_KEY_K, GDK_CONTROL_MASK},
    {GDK_KEY_Up, GDK_CONTROL_MASK},
    {GDK_KEY_Down, GDK_CONTROL_MASK},
    {GDK_KEY_Up, GDK_ALT_MASK},
    {GDK_KEY_Down, GDK_ALT_MASK},
    {GDK_KEY_Return, GDK_ALT_MASK},
    {GDK_KEY_KP_Enter, GDK_ALT_MASK},
    {GDK_KEY_Delete, GDK_ALT_MASK},
    {GDK_KEY_KP_Delete, GDK_ALT_MASK},
    {GDK_KEY_Return, GDK_SHIFT_MASK},
    {GDK_KEY_KP_Enter, GDK_CONTROL_MASK},
    {GDK_KEY_Return, GDK_ALT_MASK | GDK_SHIFT_MASK},
    {GDK_KEY_Return, 0},
    {GDK_KEY_Tab, 0},
    {GDK_KEY_space, GDK_CONTROL_MASK},
    {GDK_KEY_Up, GDK_CONTROL_MASK | GDK_SHIFT_MASK},
    {GDK_KEY_a, GDK_ALT_MASK},
    {GDK_KEY_Left, GDK_ALT_MASK},
    {GDK_KEY_x, 0},
    {GDK_KEY_Shift_L, GDK_CONTROL_MASK},
    {GDK_KEY_Down, GDK_CONTROL_MASK | GDK_SUPER_MASK},
};

static const guint RENDERED_KEYS[][2] = {
    {GDK_KEY_Return, 0}, {GDK_KEY_KP_Enter, 0}, {GDK_KEY_Return, GDK_SHIFT_MASK}, {GDK_KEY_Tab, 0},
    {GDK_KEY_Tab, GDK_SHIFT_MASK}, {GDK_KEY_ISO_Left_Tab, GDK_SHIFT_MASK}, {GDK_KEY_a, 0}, {GDK_KEY_Tab, GDK_CONTROL_MASK},
};

/* A notebook kept by the other workspace (its tab moves to this one), or NULL */
static IpynbTab* kept_elsewhere(void) {
    if (app->num_workspaces < 2) return NULL;
    GPtrArray* kept = app->workspaces[1 - app->current_ws].ipynb_pages;
    if (kept == NULL || kept->len == 0) return NULL;
    IpynbTab* t = ipynb_tab_of(g_ptr_array_index(kept, (guint)gtk_side_pick((gint)kept->len)));
    return t != NULL && t->path != NULL ? t : NULL;
}

static void open_file(GString* s) {
    IpynbTab* kept = gtk_side_pick(3) == 0 ? kept_elsewhere() : NULL;
    gchar* base = kept != NULL ? g_path_get_basename(kept->path) : NULL;
    const gchar* file = base != NULL ? base : GTK_SIDE_SOME(FILES);
    gchar* full = g_build_filename(side_dir, file, NULL);
    gint named = gtk_side_pick(6);
    const gchar* name = named == 0 ? "Given name.ipynb" : named == 1 ? "A notebook with a rather long name.ipynb" : NULL;
    gboolean dedicated = gtk_side_pick(3) == 0;
    gboolean done = CALL(ipynb_tab_open)(app, name, full, dedicated);
    hold_all();
    g_string_append_printf(s, "open %s%s name %s dedicated %d -> %d", kept != NULL ? "(kept) " : "", file,
                           name != NULL ? name : "(null)", dedicated, done);
    g_free(full);
    g_free(base);
}

/* Mostly a code cell (k itself when there is none) */
static guint some_code_cell(IpynbTab* t, guint k) {
    guint n = ipynb_doc_n_cells(t->doc);
    if (n == 0 || gtk_side_pick(4) == 0) return k;
    guint start = (guint)gtk_side_pick((gint)n);
    for (guint i = 0; i < n; i++) {
        guint c = (start + i) % n;
        if (ipynb_doc_cell_type(t->doc, c) == IPYNB_CELL_CODE) return c;
    }
    return k;
}

/* As a run does: outputs, a count, the cell running (or no longer) */
static void mark_run(IpynbTab* t, guint k) {
    if (k >= ipynb_doc_n_cells(t->doc) || ipynb_doc_cell_type(t->doc, k) != IPYNB_CELL_CODE || !gtk_side_pick(4)) return;
    ipynb_doc_set_execution_count(t->doc, k, gtk_side_pick(20));
    if (gtk_side_pick(2)) {
        g_hash_table_add(t->running, GUINT_TO_POINTER(ipynb_doc_cell_key(t->doc, k)));
    } else {
        g_hash_table_remove(t->running, GUINT_TO_POINTER(ipynb_doc_cell_key(t->doc, k)));
    }
    if (gtk_side_pick(2)) ipynb_doc_clear_outputs(t->doc, k);
}

static void step(GString* s, gint what) {
    IpynbTab* t = some_tab();
    guint n = t != NULL ? t->views->len : 0;
    guint k = (guint)gtk_side_pick((gint)n + 2);
    switch (what) {
    case 0:
    case 1:
        open_file(s);
        break;
    case 2: {
        gboolean panel = gtk_side_pick(3) == 0;
        CALL(ipynb_tab_new_untitled)(app, GTK_NOTEBOOK(panel ? nb2 : app->notebook));
        hold_all();
        g_string_append_printf(s, "new untitled in %s", panel ? "panel" : "preview");
        break;
    }
    case 3:
    case 4:
        if (t != NULL) type_text(t, s);
        break;
    case 5:
    case 6:
    case 7: {
        if (t == NULL) break;
        gint pick = gtk_side_pick(G_N_ELEMENTS(TAB_KEYS));
        g_string_append_printf(s, "tab key %d", pick);
        send_key(s, key_controller(t->root, TRUE), TAB_KEYS[pick][0], TAB_KEYS[pick][1]);
        gboolean chord = TAB_KEYS[pick][0] == GDK_KEY_k || TAB_KEYS[pick][0] == GDK_KEY_K;
        if ((chord || gtk_side_pick(2) == 0) && tab_index(t) >= 0 && !t->closed) { /* a chord's second key */
            pick = gtk_side_pick(G_N_ELEMENTS(TAB_KEYS));
            g_string_append_printf(s, ", then %d", pick);
            send_key(s, key_controller(t->root, TRUE), TAB_KEYS[pick][0], TAB_KEYS[pick][1]);
        }
        break;
    }
    case 8: {
        if (t == NULL || n == 0) break;
        guint c = (guint)gtk_side_pick((gint)n);
        GtkWidget* rendered = g_object_get_data(G_OBJECT(g_ptr_array_index(t->views, c)), "lookin-ipynb-rendered");
        if (rendered == NULL) break;
        gint pick = gtk_side_pick(G_N_ELEMENTS(RENDERED_KEYS));
        g_string_append_printf(s, "rendered %u key %d", c, pick);
        send_key(s, key_controller(rendered, FALSE), RENDERED_KEYS[pick][0], RENDERED_KEYS[pick][1]);
        break;
    }
    case 9:
    case 10: { /* a button of a cell */
        if (t == NULL) break;
        GPtrArray* buttons = g_ptr_array_new();
        collect_buttons(t->cells_box, buttons);
        if (buttons->len > 0) {
            guint b = (guint)gtk_side_pick((gint)buttons->len);
            GtkWidget* button = g_ptr_array_index(buttons, b);
            g_string_append_printf(s, "button %u of %u [%s] sensitive %d", b, buttons->len,
                                   gtk_widget_get_tooltip_text(button) != NULL ? gtk_widget_get_tooltip_text(button) : "",
                                   gtk_widget_is_sensitive(button));
            if (gtk_widget_is_sensitive(button)) g_signal_emit_by_name(button, "clicked");
        }
        g_ptr_array_unref(buttons);
        break;
    }
    case 11: { /* a cell's type item */
        if (t == NULL) break;
        GPtrArray* menus = g_ptr_array_new();
        collect_menu_buttons(t->cells_box, menus);
        if (menus->len > 0) {
            guint m = (guint)gtk_side_pick((gint)menus->len);
            GtkWidget* popover = GTK_WIDGET(gtk_menu_button_get_popover(g_ptr_array_index(menus, m)));
            GPtrArray* items = g_ptr_array_new();
            GtkWidget* box = popover != NULL ? gtk_popover_get_child(GTK_POPOVER(popover)) : NULL;
            for (GtkWidget* c = box != NULL ? gtk_widget_get_first_child(box) : NULL; c != NULL;
                 c = gtk_widget_get_next_sibling(c)) {
                if (GTK_IS_BUTTON(c)) g_ptr_array_add(items, c);
            }
            if (items->len > 0) {
                guint i = (guint)gtk_side_pick((gint)items->len);
                g_string_append_printf(s, "menu %u of %u item %u [%s]", m, menus->len, i,
                                       gtk_button_get_label(g_ptr_array_index(items, i)));
                g_signal_emit_by_name(g_ptr_array_index(items, i), "clicked");
            }
            g_ptr_array_unref(items);
        }
        g_ptr_array_unref(menus);
        break;
    }
    case 12:
        if (t == NULL || n == 0) break;
        k = (guint)gtk_side_pick((gint)n);
        gtk_widget_grab_focus(g_ptr_array_index(t->views, k));
        g_string_append_printf(s, "view %u focused", k);
        break;
    case 13:
        if (t == NULL) break;
        g_string_append_printf(s, "focus_cell %u", k);
        CALL(ipynb_tab_focus_cell)(t, k);
        break;
    case 14:
        if (t == NULL) break;
        k = some_code_cell(t, k);
        mark_run(t, k);
        g_string_append_printf(s, "render_cell %u", k);
        CALL(ipynb_tab_render_cell)(t, k);
        break;
    case 15:
        if (t == NULL) break;
        k = some_code_cell(t, k);
        mark_run(t, k);
        g_string_append_printf(s, "refresh_cell %u", k);
        CALL(ipynb_tab_refresh_cell)(t, k);
        break;
    case 16:
        if (t == NULL) break;
        g_string_append_printf(s, "refresh_time %u", k);
        CALL(ipynb_tab_refresh_time)(t, k);
        break;
    case 17: {
        if (t == NULL) break;
        IpynbCellType type = (IpynbCellType)gtk_side_pick(3);
        g_string_append_printf(s, "insert_cell %u type %d", k, type);
        CALL(ipynb_tab_insert_cell)(t, k, type);
        break;
    }
    case 18:
        if (t == NULL) break;
        if (gtk_side_pick(2)) {
            g_string_append_printf(s, "queue_rebuild %u", k);
            CALL(ipynb_tab_queue_rebuild)(t, k);
        } else {
            g_string_append(s, "rebuild_cells");
            CALL(ipynb_tab_rebuild_cells)(t);
        }
        break;
    case 19: {
        dialogs_left = 1 + gtk_side_pick(3);
        guint id = g_timeout_add(5, drive, NULL);
        if (t != NULL && gtk_side_pick(3) != 0 && n > 0) gtk_widget_grab_focus(g_ptr_array_index(t->views, 0));
        gboolean done = CALL(ipynb_tab_save_focused)(app);
        g_source_remove(id);
        g_string_append_printf(s, "save_focused -> %d", done);
        break;
    }
    case 20:
        CALL(ipynb_tab_save_all)(app);
        g_string_append(s, "save_all");
        break;
    case 21:
    case 22: {
        dialogs_left = 1 + gtk_side_pick(3);
        guint id = g_timeout_add(5, drive, NULL);
        if (t != NULL && gtk_side_pick(3) == 0 && n > 0) gtk_widget_grab_focus(g_ptr_array_index(t->views, 0));
        gboolean done = FALSE;
        if (what == 21) {
            done = CALL(ipynb_tab_close_shown)(app);
            g_string_append_printf(s, "close_shown -> %d", done);
        } else if (t != NULL) {
            gboolean middle = gtk_side_pick(2);
            GtkGesture* g = click_gesture(t->tab_label, middle ? GDK_BUTTON_MIDDLE : GDK_BUTTON_SECONDARY);
            g_string_append_printf(s, "%s click of tab %d", middle ? "middle" : "right", tab_index(t));
            if (g != NULL) g_signal_emit_by_name(g, middle ? "released" : "pressed", 1, 2.0, 2.0);
        }
        g_source_remove(id);
        break;
    }
    case 23: { /* the other workspace */
        gint from = app->current_ws, to = 1 - from;
        CALL(ipynb_tab_workspace_hidden)(app, &app->workspaces[from]);
        app->current_ws = to;
        CALL(ipynb_tab_workspace_shown)(app, &app->workspaces[to]);
        g_string_append_printf(s, "workspace %d -> %d", from, to);
        break;
    }
    case 24: {
        gint w = gtk_side_pick(2);
        CALL(ipynb_tab_workspace_removed)(app, &app->workspaces[w]);
        g_string_append_printf(s, "workspace %d removed", w);
        break;
    }
    case 25: {
        gboolean shown = gtk_side_pick(2);
        CALL(ipynb_tab_set_tagbar_shown)(app, shown);
        GtkWidget* list = t != NULL ? CALL(ipynb_tab_tagbar_list)(t->root) : NULL;
        GtkWidget* none = CALL(ipynb_tab_tagbar_list)(app->notebook);
        g_string_append_printf(s, "tagbars %d list %s none %d", shown, list != NULL ? G_OBJECT_TYPE_NAME(list) : "NULL",
                               none != NULL);
        break;
    }
    case 26: {
        const gchar* file = GTK_SIDE_SOME(FILES);
        gchar* full = g_build_filename(side_dir, file, NULL);
        IpynbTab* found = CALL(ipynb_tab_find)(app, full);
        g_string_append_printf(s, "find %s -> %d", file, found != NULL ? tab_index(found) : -1);
        g_free(full);
        break;
    }
    case 27: {
        GtkNotebook* nb = GTK_NOTEBOOK(gtk_side_pick(2) ? app->notebook : nb2);
        gint pages = gtk_notebook_get_n_pages(nb);
        if (pages > 0) gtk_notebook_set_current_page(nb, gtk_side_pick(pages));
        g_string_append(s, "page shown");
        break;
    }
    case 28:
        if (t != NULL && n > 0) {
            /* The notebook changed under the tab, then built again */
            k = (guint)gtk_side_pick((gint)n);
            ipynb_doc_set_source(t->doc, k, gtk_side_pick(2) ? "# Changed\ntext" : "");
            g_string_append_printf(s, "source of %u changed", k);
        }
        break;
    default:
        g_string_append(s, "wait");
        gtk_side_wait(win, 60);
        break;
    }
}

static void run(guint rounds) {
    ipynb_calls = g_string_new(NULL);
    events = g_string_new(NULL);
    held = g_hash_table_new_full(NULL, NULL, g_object_unref, NULL);
    side_dir = g_strdup_printf("%s/tab%d", gtk_side_dir, gtk_side_me);
    gchar* nobin = g_strdup_printf("%s/nobin", gtk_side_dir);
    g_mkdir_with_parents(nobin, 0700);
    gchar* rm = g_build_filename(nobin, "rm", NULL);
    if (symlink("/bin/rm", rm) != 0 && errno != EEXIST) g_printerr("no rm in %s\n", nobin);
    g_free(rm);
    g_setenv("PATH", nobin, TRUE); /* no Python (only rm): a run says why */
    for (guint round = 0; round < rounds; round++) {
        make_files();
        app = g_new0(AppData, 1);
        app->base_dir = g_strdup(side_dir);
        app->editor_tagbar_width = 180;
        app->settings.tagbar = gtk_side_pick(3) == 0;
        app->num_workspaces = 2;
        app->current_ws = 0;
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 900, 640);
        app->window = GTK_WINDOW(win);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        app->notebook = gtk_notebook_new();
        gtk_widget_set_hexpand(app->notebook, TRUE);
        nb2 = gtk_notebook_new();
        gtk_widget_set_hexpand(nb2, TRUE);
        gtk_box_append(GTK_BOX(box), app->notebook);
        gtk_box_append(GTK_BOX(box), nb2);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_set_state(state_text, NULL);
        GString* s = g_string_new(NULL);
        for (gint k = 1 + gtk_side_pick(3); k > 0; k--) {
            open_file(s);
            g_string_append_c(s, '\n');
        }
        gtk_side_settle_for(win, 400);
        flush_tagbars();
        record(s, "opened");
        gint steps = 8 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(32);
            g_string_append_printf(s, "step %d: ", what);
            step(s, what);
            flush_saves(s);
            g_string_append_c(s, '\n');
            gtk_side_settle_for(win, 400);
            flush_tagbars();
            gtk_side_settle_for(win, 50);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(s, label);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        /* Every tab goes: the kept ones, then the window */
        for (gint w = 0; w < app->num_workspaces; w++) {
            if (w != app->current_ws) CALL(ipynb_tab_workspace_removed)(app, &app->workspaces[w]);
        }
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
        g_hash_table_remove_all(held);
        g_string_truncate(ipynb_calls, 0);
        /* (the C's critical then: its frame clock's handler gone with the
         * window, ipynb_tab.c's stop_keeping_scroll(), fixed in the Rust) */
        g_string_truncate(gtk_side_log, 0);
        g_string_truncate(events, 0);
        /* app kept: a timer may still hold it */
    }
    g_free(nobin);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "ipynb_tab", run);
}

/* Differential test of the notes family (notes.c, notes_actions.c and
 * notes_dialogs.c, sharing notes_private.h): the old C of the three, one
 * file (c_notes_*), and the Rust, each in a process of its own
 * (gtk_side.h). Built and run by tools/rust_diff/diff_notes.sh <old> 0 1
 * (the old C in one file, the functions below wrapped).
 *
 * Each round: a configuration folder of its own (XDG_CONFIG_HOME, per
 * side), at random a notes folder made beforehand (notebooks with notes of
 * each type, a Canvas, files the manifest does not list, a legacy
 * "buffers" folder to migrate), notes_init(); a window with the explorer
 * tree (the Notes view, at times another view), 1 or 2 workspaces with
 * editor tabs on notes, a notebook's folder or elsewhere; the events
 * CHROME_CHANGED and PREVIEW_STALE logged; the tree's "row-toggled" handed
 * to notes_handle_row_toggled(). time() is wrapped (a clock that moves one
 * second a step: the trash names are the same on both sides), so are the
 * editor, Canvas view, viewer and preview state functions the module calls
 * (they log; the preview shown or not at random).
 *
 * Random steps: keys (a, A, r, R, F2, m, d, D, Delete, J, K, others, with
 * Ctrl, Alt or Shift at times), a row selected or none, a row folded or
 * unfolded, a notebook selected then a note made in it or the notebook
 * edited, the context menu at a row (its items dumped, one clicked or
 * the menu closed), each action of notes.h called, notes_find_or_create()
 * on names (with a notebook, an extension, invalid; at times with every
 * notebook folded first), the files changed
 * under the module (a name taken, a note removed, a notebook made), the
 * notes saved, freed and read again. Every dialog shown is dumped and
 * answered (a title among valid, empty, with '/', '.', taken ones; a
 * format; a notebook; an icon; OK, Cancel or Escape).
 *
 * Compared after each step: the explorer rows (type, name, label, path,
 * icon, glyph, badge, expanded) and the selected one, the manager (sort
 * mode, next id, trash unfolded, each notebook's name, icon, unfolded flag
 * and notes), notes.xml, the files under the notes
 * folder with their contents (dates masked), the editor tabs, the dialogs
 * and menus shown, the wrapped calls, the events, results and messages.
 *
 * usage: run <rounds> <seed> */
#include "notes/notes.h"
#include "notes/notes_store.h"
#include "notes/note_types.h"
#include "canvas/canvas_doc.h"
#include "canvas/canvas_view.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/tree_nav.h"
#include "preview/preview_state.h"
#include "preview/viewer.h"
#include "widgets/dialog.h"
#include "gtk_side.h"
#include "widget_dump.h"

#include <glib/gstdio.h>
#include <string.h>
#include <time.h>
#include <stdlib.h>
#include <unistd.h>

void c_notes_init(AppData* app);
void c_notes_free(AppData* app);
void c_notes_save(AppData* app);
void c_notes_append_rows(ExplorerRow* root, AppData* app);
void c_notes_reexpand(AppData* app);
void c_notes_refresh(AppData* app);
gboolean c_notes_handle_row_toggled(AppData* app, ExplorerRow* row, gboolean expanded);
gboolean c_notes_handle_key(AppData* app, guint keyval, GdkModifierType state);
void c_notes_attach_context_menu(AppData* app);
void c_notes_new_note(AppData* app);
void c_notes_new_notebook(AppData* app);
GtkWidget* c_notes_new_canvas(AppData* app);
void c_notes_edit_selected(AppData* app);
void c_notes_convert_selected_type(AppData* app, NoteType target_type);
void c_notes_export_selected_markdown(AppData* app);
void c_notes_move_selected(AppData* app);
void c_notes_delete_selected(AppData* app);
void c_notes_restore_selected(AppData* app);
void c_notes_empty_trash(AppData* app);
void c_notes_move_reorder(AppData* app, gint delta);
void c_notes_toggle_sort(AppData* app);
gboolean c_notes_any_expanded(AppData* app);
void c_notes_toggle_collapse_expand(AppData* app);
void c_notes_activate_selected(AppData* app);
gchar* c_notes_find_or_create(AppData* app, const gchar* spec);
gchar* c_notes_get_root_dir(void);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* cfg;  /* the side's configuration folder */
static gchar* root; /* its notes folder */
static GString* calls;
static gint64 clock_now = 1765000000; /* time() */
static gboolean preview_shown;        /* preview_state_path() not NULL */

#define N_TABS 5

typedef struct {
    GtkWidget* win;
    AppData* app;
    EditorTab tabs[N_TABS];
    GString* dialogs;
    /* The answer of the next dialog: 0-2 OK, 3 Cancel, 4 Escape */
    gint answer, title, type, nb, icon;
} World;

static World* world;

/* --- Text with the side's folder and dates masked --- */

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** a = g_strsplit(text, cfg, -1);
    gchar* t = g_strjoinv("CFG", a);
    g_strfreev(a);
    GRegex* date = g_regex_new("[0-9]{4}-[0-9]{2}-[0-9]{2}", 0, 0, NULL);
    gchar* m = g_regex_replace_literal(date, t, -1, 0, "DATE", 0, NULL);
    g_regex_unref(date);
    g_free(t);
    return m;
}

static void log_call(const gchar* fmt, ...) G_GNUC_PRINTF(1, 2);
static void log_call(const gchar* fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    gchar* text = g_strdup_vprintf(fmt, ap);
    va_end(ap);
    gchar* m = masked(text);
    g_string_append_printf(calls, "[%s]", m);
    g_free(m);
    g_free(text);
}

/* --- The wrapped functions --- */

time_t __real_time(time_t* t);
time_t __wrap_time(time_t* t) {
    if (t != NULL) *t = (time_t)clock_now;
    return (time_t)clock_now;
}

void __real_editor_open_file(AppData* app, const gchar* name, const gchar* full);
void __wrap_editor_open_file(AppData* app, const gchar* name, const gchar* full) {
    (void)app;
    log_call("open %s %s", name, full);
}

void __real_editor_tab_label_update(EditorTab* tab);
void __wrap_editor_tab_label_update(EditorTab* tab) {
    log_call("label %d", world != NULL ? (gint)(tab - world->tabs) : -1);
}

void __real_editor_apply_language(GtkTextBuffer* buffer, const gchar* name);
void __wrap_editor_apply_language(GtkTextBuffer* buffer, const gchar* name) {
    gint i = -1;
    for (gint k = 0; world != NULL && k < N_TABS; k++) {
        if (world->tabs[k].buffer == buffer) i = k;
    }
    log_call("language %d %s", i, name);
}

GtkWidget* __real_canvas_view_open(AppData* app, const gchar* dir, const gchar* title);
GtkWidget* __wrap_canvas_view_open(AppData* app, const gchar* dir, const gchar* title) {
    (void)app;
    log_call("canvas %s %s", dir, title);
    return NULL;
}

void __real_canvas_view_save(AppData* app);
void __wrap_canvas_view_save(AppData* app) {
    (void)app;
    log_call("canvas save");
}

gboolean __real_canvas_view_close_path(AppData* app, const gchar* path);
gboolean __wrap_canvas_view_close_path(AppData* app, const gchar* path) {
    (void)app;
    log_call("canvas close %s", path);
    return FALSE;
}

void __real_canvas_view_path_moved(AppData* app, const gchar* old_path, const gchar* new_path, const gchar* title);
void __wrap_canvas_view_path_moved(AppData* app, const gchar* old_path, const gchar* new_path, const gchar* title) {
    (void)app;
    log_call("canvas moved %s %s %s", old_path, new_path, title);
}

const gchar* __real_preview_state_path(const AppData* app);
const gchar* __wrap_preview_state_path(const AppData* app) {
    (void)app;
    return preview_shown ? "/shown" : NULL;
}

void __real_load_file_content(AppData* app, const gchar* name, const gchar* full);
void __wrap_load_file_content(AppData* app, const gchar* name, const gchar* full) {
    (void)app;
    log_call("preview %s %s", name, full);
}

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(calls, "[chrome]");
}

static void on_stale(AppData* app) {
    (void)app;
    g_string_append(calls, "[stale]");
}

static void on_row_toggled(ExplorerTree* tree, ExplorerRow* row, gboolean expanded, gpointer data) {
    (void)tree;
    World* w = data;
    gboolean r = CALL(notes_handle_row_toggled)(w->app, row, expanded);
    log_call("toggled %s %d -> %d", row->name, expanded, r);
}

/* --- Dialogs --- */

static GtkWidget* find_dialog(GtkWidget* w) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, APP_TYPE_DIALOG) && gtk_widget_get_visible(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* d = find_dialog(c);
        if (d != NULL) return d;
    }
    return NULL;
}

static const gchar* const TITLES[] = {"Plan", "Untitled-1", "  Ideas é  ", "", "a/b", "a\\b", ".", "..", "x <b> & y",
                                      "General", "Work", "Plan", "Board", "Plan", "Tasks", "Plan"};

/* Answer the dialog shown (polled while a step runs) */
static gboolean answer_dialog(gpointer data) {
    World* w = data;
    if (w->win == NULL) return G_SOURCE_REMOVE;
    GtkWidget* d = find_dialog(w->win);
    if (d == NULL) return G_SOURCE_CONTINUE;
    widget_dump_frames(w->win, 2); /* laid out (a drop-down sizes its popover then) */
    gint answer = w->answer;
    w->answer = 3; /* then Cancel when one comes after it */
    gchar* dump = widget_dump(d);
    gchar* m = masked(dump);
    g_string_append_printf(w->dialogs, "dialog (answer %d %d %d %d %d):\n%s", answer, w->title, w->type, w->nb, w->icon, m);
    g_free(m);
    g_free(dump);
    if (answer == 4) {
        app_dialog_response(APP_DIALOG(d), APP_RESPONSE_DELETE_EVENT);
        return G_SOURCE_CONTINUE;
    }
    if (answer == 3) {
        gboolean close = widget_dump_nth(d, GTK_TYPE_ENTRY, 0) == NULL && widget_dump_count(d, GTK_TYPE_BUTTON) == 1;
        app_dialog_response(APP_DIALOG(d), close ? APP_RESPONSE_CLOSE : APP_RESPONSE_CANCEL);
        return G_SOURCE_CONTINUE;
    }
    GtkWidget* entry = widget_dump_nth(d, GTK_TYPE_ENTRY, 0);
    if (entry != NULL && w->title < (gint)G_N_ELEMENTS(TITLES)) {
        gtk_editable_set_text(GTK_EDITABLE(entry), TITLES[w->title]);
    }
    /* The format: a radio button (only a sensitive one takes it) */
    GtkWidget* rb = widget_dump_nth(d, GTK_TYPE_CHECK_BUTTON, w->type);
    if (rb != NULL && gtk_widget_is_sensitive(rb)) gtk_check_button_set_active(GTK_CHECK_BUTTON(rb), TRUE);
    GtkWidget* dd = widget_dump_nth(d, GTK_TYPE_DROP_DOWN, 0);
    if (dd != NULL && gtk_widget_is_sensitive(dd)) {
        guint n = g_list_model_get_n_items(gtk_drop_down_get_model(GTK_DROP_DOWN(dd)));
        if ((guint)w->nb < n) gtk_drop_down_set_selected(GTK_DROP_DOWN(dd), (guint)w->nb);
    }
    GtkWidget* icon = widget_dump_nth(d, GTK_TYPE_TOGGLE_BUTTON, w->icon);
    if (icon != NULL && !GTK_IS_CHECK_BUTTON(icon)) gtk_widget_activate(icon);
    if (entry != NULL || rb != NULL || icon != NULL) {
        widget_dump_frames(w->win, 2);
        gchar* after = widget_dump(d);
        gchar* ma = masked(after);
        g_string_append_printf(w->dialogs, "filled:\n%s", ma);
        g_free(ma);
        g_free(after);
    }
    app_dialog_response(APP_DIALOG(d), APP_RESPONSE_OK);
    return G_SOURCE_CONTINUE;
}

/* --- Files --- */

static void put(const gchar* rel, const gchar* text) {
    gchar* path = g_build_filename(root, rel, NULL);
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0755);
    g_file_set_contents(path, text, -1, NULL);
    g_free(dir);
    g_free(path);
}

static void remove_tree(const gchar* path) {
    const gchar* argv[] = {"/bin/rm", "-rf", path, NULL};
    gint status = 0;
    g_spawn_sync(NULL, (gchar**)argv, NULL, G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL, &status, NULL);
}

/* The files under dir, sorted, with their contents (small text) */
static void dump_files(GString* s, const gchar* dir, const gchar* rel) {
    GDir* d = g_dir_open(dir, 0, NULL);
    if (d == NULL) return;
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    const gchar* name;
    while ((name = g_dir_read_name(d)) != NULL) g_ptr_array_add(names, g_strdup(name));
    g_dir_close(d);
    g_ptr_array_sort_values(names, (GCompareFunc)strcmp);
    for (guint i = 0; i < names->len; i++) {
        const gchar* n = g_ptr_array_index(names, i);
        gchar* path = g_build_filename(dir, n, NULL);
        gchar* r = rel[0] != '\0' ? g_strdup_printf("%s/%s", rel, n) : g_strdup(n);
        if (g_file_test(path, G_FILE_TEST_IS_DIR)) {
            g_string_append_printf(s, "  %s/\n", r);
            dump_files(s, path, r);
        } else {
            gchar* text = NULL;
            gsize len = 0;
            g_file_get_contents(path, &text, &len, NULL);
            gchar* m = masked(text != NULL && len < 4000 ? text : "(big)");
            g_string_append_printf(s, "  %s: %s\n", r, m);
            g_free(m);
            g_free(text);
        }
        g_free(r);
        g_free(path);
    }
    g_ptr_array_unref(names);
}

/* --- The state --- */

static void dump_rows(GString* s, World* w, ExplorerRow* row, gint depth) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        gchar* path = masked(c->path);
        g_string_append_printf(s, "%*s%s [%s] [%s] %s icon %s glyph %s badge [%s] exp %d\n", depth * 2, "", c->type,
                               c->name, c->label, path, c->icon_name, c->glyph, c->badge,
                               explorer_tree_is_expanded(w->app->tree, c));
        g_free(path);
        dump_rows(s, w, c, depth + 1);
    }
}

/* GTK's debug message of each frame drawn: their count is the frames' */
static void drop_frame_messages(void) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at;
    while ((at = strstr(gtk_side_log->str, NOISE)) != NULL) {
        g_string_erase(gtk_side_log, at - gtk_side_log->str, sizeof NOISE - 1);
    }
}

static gchar* state_of(World* w) {
    drop_frame_messages();
    GString* s = g_string_new(NULL);
    AppData* app = w->app;
    ExplorerRow* sel = tree_nav_selected(app);
    gchar* sp = masked(sel != NULL ? sel->path : "none");
    g_string_append_printf(s, "view %d nav %d selected %s [%s] visible %u\n", app->sidebar_view, app->nav_prefix,
                           sel != NULL ? sel->type : "-", sp, explorer_tree_n_visible(app->tree));
    g_free(sp);
    dump_rows(s, w, explorer_tree_get_root(app->tree), 0);
    NotesManager* m = app->notes_mgr;
    if (m != NULL) {
        g_string_append_printf(s, "manager sort %d next %d trash %d notebooks %u trash %u\n", m->sort_mode,
                               m->next_note_id, m->trash_expanded, g_list_length(m->notebooks), g_list_length(m->trash));
        for (GList* l = m->notebooks; l != NULL; l = l->next) {
            NotebookItem* nb = l->data;
            g_string_append_printf(s, "  notebook %s %s expanded %d:", nb->name, nb->icon, nb->expanded);
            for (GList* n = nb->notes; n != NULL; n = n->next) {
                NoteItem* note = n->data;
                g_string_append_printf(s, " [%s %s %d]", note->title, note->filename, note->type);
            }
            g_string_append_c(s, '\n');
        }
    } else {
        g_string_append(s, "no manager\n");
    }
    for (gint i = 0; i < N_TABS; i++) {
        gchar* p = masked(w->tabs[i].path);
        g_string_append_printf(s, "tab %d %s [%s]\n", i, p, w->tabs[i].name);
        g_free(p);
    }
    g_string_append(s, "files:\n");
    dump_files(s, root, "");
    g_string_append_printf(s, "dialogs:\n%scalls %s\n", w->dialogs->str, calls->str);
    g_string_truncate(w->dialogs, 0);
    g_string_truncate(calls, 0);
    return g_string_free(s, FALSE);
}

/* Until no dialog is shown and the loop is idle (a menu's action runs in
 * an idle), then two frames */
static void settle(World* w) {
    gint64 end = g_get_monotonic_time() + 3000000;
    gint quiet = 0;
    while (g_get_monotonic_time() < end && quiet < 5) {
        gboolean busy = FALSE;
        for (gint i = 0; i < 100 && g_main_context_iteration(NULL, FALSE); i++) busy = TRUE;
        quiet = busy || find_dialog(w->win) != NULL ? 0 : quiet + 1;
        g_usleep(2000);
    }
    gtk_side_wait(w->win, 20);
}

/* --- Steps --- */

static ExplorerRow* some_row(World* w) {
    guint n = explorer_tree_n_visible(w->app->tree);
    guint i = (guint)gtk_side_pick(1000);
    return n > 0 ? explorer_tree_visible_row(w->app->tree, i % n) : NULL;
}

static GtkGesture* menu_gesture(GtkWidget* view) {
    GListModel* list = gtk_widget_observe_controllers(view);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list) && found == NULL; i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY) {
            found = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static GtkWidget* find_popover(GtkWidget* w) {
    if (GTK_IS_POPOVER(w) && gtk_widget_get_visible(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* p = find_popover(c);
        if (p != NULL) return p;
    }
    return NULL;
}

static const guint KEYS[] = {GDK_KEY_a, GDK_KEY_A, GDK_KEY_r, GDK_KEY_R, GDK_KEY_F2, GDK_KEY_m, GDK_KEY_d,
                             GDK_KEY_D, GDK_KEY_Delete, GDK_KEY_KP_Delete, GDK_KEY_J, GDK_KEY_K, GDK_KEY_o,
                             GDK_KEY_x, GDK_KEY_j};
static const GdkModifierType MODS[] = {0, 0, 0, 0, GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_SHIFT_MASK};
static const gchar* const SPECS[] = {"Plan", "Work/Plan", "Work/Ideas.org", "Plan.md", "Board.canvas", "New/Thing",
                                     "Thing.txt", "General/Untitled-1", ".hidden", "Work/.x", "", "/x", "a/b/c",
                                     "Other/Note.markdown", "Tasks.org"};

static void step(World* w, gint what, GString* s) {
    AppData* app = w->app;
    switch (what) {
    case 0: { /* a key */
        guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
        GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
        app->nav_prefix = 3;
        gboolean r = CALL(notes_handle_key)(app, key, mods);
        g_string_append_printf(s, "key %s %u -> %d", gdk_keyval_name(key), mods, r);
        break;
    }
    case 1: { /* a row selected, or none */
        ExplorerRow* row = some_row(w);
        if (row != NULL && gtk_side_pick(6) != 0) {
            select_row(app, row);
            g_string_append_printf(s, "select %s", row->name);
        } else {
            explorer_tree_unselect_all(app->tree);
            g_string_append(s, "unselect");
        }
        break;
    }
    case 2: { /* a row folded or unfolded */
        ExplorerRow* row = some_row(w);
        g_string_append_printf(s, "toggle %s", row != NULL ? row->name : "-");
        if (row != NULL) explorer_tree_toggle_expanded(app->tree, row);
        break;
    }
    case 3: { /* the context menu */
        gint y = gtk_side_pick(18) * 14 + 4;
        gint item = gtk_side_pick(1000);
        g_string_append_printf(s, "menu at %d item %d", y, item);
        GtkGesture* g = menu_gesture(app->tree_view);
        if (g == NULL) break;
        g_signal_emit_by_name(g, "pressed", 1, 30.0, (gdouble)y);
        gtk_side_wait(w->win, 10);
        GtkWidget* pop = find_popover(app->tree_view);
        if (pop == NULL) {
            g_string_append(s, " (no menu)");
            for (GtkWidget* c = gtk_widget_get_first_child(app->tree_view); c != NULL; c = gtk_widget_get_next_sibling(c))
                g_string_append_printf(s, " %s/%d", G_OBJECT_TYPE_NAME(c), gtk_widget_get_visible(c));
            break;
        }
        gchar* dump = widget_dump(pop);
        g_string_append_printf(s, "\n%s", dump);
        g_free(dump);
        gint n = widget_dump_count(pop, GTK_TYPE_BUTTON);
        item %= n + 2; /* the last two: the menu closed */
        if (item < n) {
            g_signal_emit_by_name(widget_dump_nth(pop, GTK_TYPE_BUTTON, item), "clicked");
        } else {
            gtk_popover_popdown(GTK_POPOVER(pop));
        }
        break;
    }
    case 4: { /* an action */
        gint a = gtk_side_pick(20);
        g_string_append_printf(s, "action %d", a);
        switch (a) {
        case 0: CALL(notes_new_note)(app); break;
        case 1: CALL(notes_new_notebook)(app); break;
        case 2: g_string_append_printf(s, " -> %d", CALL(notes_new_canvas)(app) != NULL); break;
        case 3: CALL(notes_edit_selected)(app); break;
        case 4: CALL(notes_convert_selected_type)(app, (NoteType)gtk_side_pick(NOTE_TYPE_COUNT)); break;
        case 5: CALL(notes_export_selected_markdown)(app); break;
        case 6: CALL(notes_move_selected)(app); break;
        case 7: CALL(notes_delete_selected)(app); break;
        case 8: CALL(notes_restore_selected)(app); break;
        case 9: CALL(notes_empty_trash)(app); break;
        case 10: CALL(notes_move_reorder)(app, gtk_side_pick(3) - 1); break;
        case 11: CALL(notes_toggle_sort)(app); break;
        case 12: g_string_append_printf(s, " -> %d", CALL(notes_any_expanded)(app)); break;
        case 13: CALL(notes_toggle_collapse_expand)(app); break;
        case 14: CALL(notes_activate_selected)(app); break;
        case 15: CALL(notes_refresh)(app); break;
        case 16: CALL(notes_reexpand)(app); break;
        case 17: CALL(notes_save)(app); break;
        case 18: {
            gchar* r = CALL(notes_get_root_dir)();
            gchar* m = masked(r);
            g_string_append_printf(s, " -> %s", m);
            g_free(m);
            g_free(r);
            break;
        }
        default: CALL(notes_activate_selected)(app); break;
        }
        break;
    }
    case 5: { /* a note named on the command line, at times every notebook folded first */
        if (gtk_side_pick(2) == 0 && CALL(notes_any_expanded)(app)) {
            g_string_append(s, "folded, ");
            CALL(notes_toggle_collapse_expand)(app);
        }
        const gchar* spec = gtk_side_pick(12) == 0 ? NULL : GTK_SIDE_SOME(SPECS);
        gchar* r = CALL(notes_find_or_create)(gtk_side_pick(15) == 0 ? NULL : app, spec);
        gchar* m = masked(r);
        g_string_append_printf(s, "find %s -> %s", spec != NULL ? spec : "NULL", m);
        g_free(m);
        g_free(r);
        break;
    }
    case 6: { /* the files changed under the module */
        gint k = gtk_side_pick(5);
        static const gchar* const TAKEN[] = {"General/Untitled-1.md", "General/Plan.md", "Work/Plan.org", "Plan/",
                                             "Notebook/", "General/Plan (2).md", "Work/Ideas é.txt",
                                             "General/Untitled-1.canvas/", "General/Untitled-3.canvas/",
                                             "General/Untitled-4.canvas/", "Work/Plan.md"};
        g_string_append_printf(s, "files %d", k);
        if (k < 3) {
            const gchar* t = GTK_SIDE_SOME(TAKEN);
            g_string_append_printf(s, " %s", t);
            if (g_str_has_suffix(t, "/")) {
                gchar* p = g_build_filename(root, t, NULL);
                g_mkdir_with_parents(p, 0755);
                g_free(p);
            } else {
                put(t, "taken\n");
            }
        } else if (app->notes_mgr != NULL) {
            /* a note's file removed (its renames fail) */
            NotesManager* m = app->notes_mgr;
            GList* l = g_list_nth(m->notebooks, (guint)gtk_side_pick(4));
            NotebookItem* nb = l != NULL ? l->data : NULL;
            GList* nl = nb != NULL ? g_list_nth(nb->notes, (guint)gtk_side_pick(3)) : NULL;
            if (nl != NULL) {
                NoteItem* note = nl->data;
                g_string_append_printf(s, " removed %s", note->title);
                remove_tree(note->path);
            }
        }
        break;
    }
    case 7: /* freed and read again */
        g_string_append(s, "reload");
        CALL(notes_free)(app);
        CALL(notes_free)(app);
        CALL(notes_init)(app);
        CALL(notes_refresh)(app);
        break;
    case 8: /* another view, or back */
        app->sidebar_view = app->sidebar_view == SIDEBAR_VIEW_NOTES ? SIDEBAR_VIEW_FILES : SIDEBAR_VIEW_NOTES;
        g_string_append_printf(s, "view %d", app->sidebar_view);
        if (app->sidebar_view == SIDEBAR_VIEW_NOTES) CALL(notes_refresh)(app);
        break;
    case 10: { /* a notebook selected, then a note made in it or the notebook edited */
        ExplorerRow* top = explorer_tree_get_root(app->tree);
        guint n = explorer_row_n_children(top);
        guint i = (guint)gtk_side_pick(1000);
        gboolean edit = gtk_side_pick(2);
        if (n == 0) break;
        ExplorerRow* nb = explorer_row_child(top, i % n);
        select_row(app, nb);
        g_string_append_printf(s, "%s in %s", edit ? "edit" : "new note", nb->name);
        if (edit) CALL(notes_edit_selected)(app);
        else CALL(notes_new_note)(app);
        break;
    }
    default: { /* rows appended to a root of their own */
        ExplorerRow* r = explorer_row_new_root();
        CALL(notes_append_rows)(gtk_side_pick(8) == 0 ? NULL : r, gtk_side_pick(8) == 0 ? NULL : app);
        g_string_append_printf(s, "rows %u\n", explorer_row_n_children(r));
        dump_rows(s, w, r, 1);
        g_object_unref(r);
        break;
    }
    }
}

/* --- A round --- */

static void make_notes(void) {
    remove_tree(root);
    gchar* buffers = g_build_filename(cfg, "lookinfiles", "buffers", NULL);
    remove_tree(buffers);
    gint k = gtk_side_pick(4);
    if (k == 0) {
        /* none: notes_init() makes General */
    } else if (k == 1) {
        /* a legacy buffers folder */
        gchar* sub = g_build_filename(buffers, "Old", NULL);
        g_mkdir_with_parents(sub, 0755);
        gchar* f = g_build_filename(buffers, "scratch.txt", NULL);
        g_file_set_contents(f, "scratch\n", -1, NULL);
        g_free(f);
        f = g_build_filename(sub, "kept.md", NULL);
        g_file_set_contents(f, "# kept\n", -1, NULL);
        g_free(f);
        f = g_build_filename(buffers, ".hidden", NULL);
        g_file_set_contents(f, "h\n", -1, NULL);
        g_free(f);
        g_free(sub);
    } else {
        put("General/Plan.md", "# Plan\n");
        put("General/Tasks.org", "* TODO x\n");
        put("Work/Ideas é.txt", "ideas\n");
        put("Work/a <b>.md", "markup\n");
        if (gtk_side_pick(2) == 0) put("Empty/.keep", "");
        gchar* canvas = g_build_filename(root, "Work", "Board.canvas", NULL);
        canvas_doc_create(canvas, "Board", NULL);
        g_free(canvas);
        if (k == 3) {
            put(".trash/1700000000_Old.md", "old\n");
            put("notes.xml", "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
                             "<notes version=\"1\" sort=\"0\" next_id=\"3\" trash_expanded=\"true\">\n"
                             "  <notebook name=\"Work\" icon=\"starred\" expanded=\"true\">\n"
                             "    <note filename=\"a &lt;b&gt;.md\" title=\"a &lt;b&gt;\" type=\"markdown\"/>\n"
                             "    <note filename=\"Board.canvas\" title=\"Board\" type=\"canvas\"/>\n"
                             "  </notebook>\n"
                             "  <trash>\n"
                             "    <trashed_note filename=\"1700000000_Old.md\" title=\"Old\" original_nb=\"Gone\" "
                             "trashed_at=\"1700000000\" type=\"markdown\"/>\n"
                             "  </trash>\n"
                             "</notes>\n");
        }
    }
    g_free(buffers);
}

static GtkTextBuffer* tab_buffer(void) {
    GtkTextBuffer* b = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(b, "text\n", -1);
    return b;
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        world = &w;
        w.dialogs = g_string_new(NULL);
        make_notes();
        AppData* app = g_new0(AppData, 1);
        w.app = app;
        app->sidebar_view = gtk_side_pick(10) == 0 ? SIDEBAR_VIEW_FILES : SIDEBAR_VIEW_NOTES;
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 500, 700);
        app->window = GTK_WINDOW(w.win);
        ExplorerTree* tree = explorer_tree_new();
        app->tree = tree;
        app->tree_view = explorer_tree_get_widget(tree);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_widget_set_vexpand(scroll, TRUE);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
        gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(scroll));
        g_signal_connect(tree, "row-toggled", G_CALLBACK(on_row_toggled), &w);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
        gtk_window_present(GTK_WINDOW(w.win));
        CALL(notes_init)(app);
        CALL(notes_attach_context_menu)(app);
        /* Editor tabs on notes, a notebook's folder or elsewhere */
        static const gchar* const TAB_PATHS[] = {"General/Plan.md", "Work/Board.canvas", "Work/Board.canvas/page.xml",
                                                 "Work/a <b>.md", "Work/Ideas é.txt", "Work", "Workx/y.md",
                                                 "Work/sub/x.md", "Generalx", "General/Plan.mdx", NULL};
        app->num_workspaces = 1 + gtk_side_pick(2);
        for (gint i = 0; i < N_TABS; i++) {
            const gchar* rel = GTK_SIDE_SOME(TAB_PATHS);
            w.tabs[i].path = rel != NULL ? g_build_filename(root, rel, NULL) : NULL;
            w.tabs[i].name = g_strdup_printf("tab%d", i);
            w.tabs[i].buffer = tab_buffer();
            w.tabs[i].app = app;
            gint ws = gtk_side_pick(app->num_workspaces);
            app->workspaces[ws].editors = g_list_append(app->workspaces[ws].editors, &w.tabs[i]);
        }
        guint answering = g_timeout_add(20, answer_dialog, &w);
        CALL(notes_refresh)(app);
        settle(&w);
        gchar* st = state_of(&w);
        gchar* label = g_strdup_printf("round %u start", round);
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        gint steps = 8 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            static const gint WHAT[] = {0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 4, 4, 4, 4, 4, 5, 5, 6, 7, 8, 9, 10, 10, 10};
            gint what = WHAT[gtk_side_pick(G_N_ELEMENTS(WHAT))];
            if (what == 8 && gtk_side_pick(3) != 0) what = 1;
            w.answer = gtk_side_pick(5);
            w.title = gtk_side_pick(G_N_ELEMENTS(TITLES) + 2);
            w.type = gtk_side_pick(5);
            w.nb = gtk_side_pick(5);
            w.icon = gtk_side_pick(26);
            preview_shown = gtk_side_pick(2);
            clock_now++;
            GString* s = g_string_new(NULL);
            g_string_append_printf(s, "step %d: ", what);
            step(&w, what, s);
            settle(&w);
            g_string_append_c(s, '\n');
            gchar* now = state_of(&w);
            g_string_append(s, now);
            g_free(now);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        g_source_remove(answering);
        CALL(notes_free)(app);
        app->sidebar_view = SIDEBAR_VIEW_FILES;
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
        w.win = NULL;
        world = NULL;
        for (gint i = 0; i < N_TABS; i++) {
            g_free(w.tabs[i].path);
            g_free(w.tabs[i].name);
            g_clear_object(&w.tabs[i].buffer);
        }
        for (gint k = 0; k < app->num_workspaces; k++) g_list_free(app->workspaces[k].editors);
        g_string_free(w.dialogs, TRUE);
        app_events_free(app);
        g_object_unref(tree);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    /* The configuration folder of this side (GLib reads it once) */
    const gchar* side = g_getenv("DIFF_SIDE");
    if (side != NULL) {
        const gchar* dir = g_getenv("DIFF_DIR");
        gchar* tmp = g_strdup_printf("%s/cfg%s-%d", dir != NULL ? dir : g_get_tmp_dir(), side, (gint)getpid());
        g_mkdir_with_parents(tmp, 0755);
        gchar* canon = realpath(tmp, NULL);
        cfg = g_strdup(canon != NULL ? canon : tmp);
        free(canon);
        g_free(tmp);
        g_setenv("XDG_CONFIG_HOME", cfg, TRUE);
        root = g_build_filename(cfg, "lookinfiles", "notes", NULL);
    }
    int rc = gtk_side_main(argc, argv, "notes", run);
    if (cfg != NULL) remove_tree(cfg);
    return rc;
}

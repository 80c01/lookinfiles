/* Differential test of session (tools/rust_difftest.sh
 * src/workspace/session.c), on the frame of gtk_side.h; each side its own
 * HOME and configuration (session.ini and the saved workspaces the side's
 * own).
 *
 * Each side: a window with the preview notebook, the editor panel, the
 * terminal panel (VTE terminals whose "shell" is a fake that waits), the
 * explorer (a focusable stand-in in the left box, shown or not); the real
 * editor, editor_session, terminal, term_layout, layout_store and
 * session_store modules. workspace.c (C) is replaced (-Wl,--wrap):
 * workspace_switch() records and makes the workspace current,
 * workspace_add() records and adds a workspace (up to the maximum),
 * workspace_restore_state() records its arguments and gives the workspace
 * that folder, expanded folders, selection, hidden files, sort and view.
 * Each round a fresh AppData with 1 to 3 workspaces whose folders exist,
 * are gone or unset, with expanded folders, a selection, a view, panels,
 * fractions and a remote id (unknown: no machine is ever connected).
 *
 * Random steps: session_save_now() (NULL too), session_save_workspace()
 * (an index out of range, a NULL path, a path that cannot be written),
 * session_open_workspace() (a saved file, a missing one, garbage, a folder
 * gone, a remote machine, all workspaces in use), session_restore() (NULL
 * too), session.ini written from templates (workspaces gone, remote,
 * panels with terminal panes, tabs, the current one out of range), removed
 * or made a folder (saving fails), files opened in editor tabs, the
 * workspaces changed, workspaces added, the explorer shown or hidden, the
 * focus moved.
 * Compared after each step: what the call returned and its error, the
 * files written (session.ini and the saved workspaces), every workspace
 * (folder, expanded folders, selection, hidden, sort, view, remote, panels,
 * fractions, orientation, terminal panes), the current workspace and how
 * many, the editor tabs, the focus, the wrapped calls, the events, the
 * messages printed and logged (the side's HOME masked).
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=workspace_switch -Wl,--wrap=workspace_add
 *        -Wl,--wrap=workspace_restore_state"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "workspace/session.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "terminal/terminal.h"
#include "widgets/dialog.h"
#include "workspace/session_store.h"
#include "gtk_side.h"
#include <glib/gstdio.h>

void c_session_save_now(AppData* app);
gboolean c_session_restore(AppData* app);
gboolean c_session_save_workspace(AppData* app, gint idx, const gchar* path, GError** error);
gboolean c_session_open_workspace(AppData* app, const gchar* path, GError** error);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static GtkWidget* other; /* a focusable widget outside the explorer */
static GString* events;
static GRegex* tmp_suffix; /* g_file_set_contents()'s temporary name */

/* ------------------------------------------------------------------------- */
/* Text                                                                      */
/* ------------------------------------------------------------------------- */

static gchar* replace_all(const gchar* text, const gchar* what, const gchar* by) {
    gchar** parts = g_strsplit(text, what, -1);
    gchar* out = g_strjoinv(by, parts);
    g_strfreev(parts);
    return out;
}

/* text with the side's configuration folder as "$CONFIG" and its HOME as
 * "~"; the random suffix of GLib's temporary files as "XXXXXX" */
static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar* a = replace_all(text, g_get_user_config_dir(), "$CONFIG");
    gchar* b = replace_all(a, g_get_home_dir(), "~");
    gchar* out = g_regex_replace(tmp_suffix, b, -1, 0, ".XXXXXX\\1", 0, NULL);
    g_free(b);
    g_free(a);
    return out;
}

static void append_masked(GString* s, const gchar* text) {
    gchar* m = masked(text);
    g_string_append(s, m);
    g_free(m);
}

/* path under the side's HOME ("~/..." given), or NULL */
static gchar* home_path(const gchar* rel) {
    if (rel == NULL) return NULL;
    return g_build_filename(g_get_home_dir(), rel, NULL);
}

static void print_handler(const gchar* text) {
    g_string_append(events, "[printerr ");
    append_masked(events, text);
    g_string_append_c(events, ']');
}

/* ------------------------------------------------------------------------- */
/* Wraps and events                                                          */
/* ------------------------------------------------------------------------- */

static void init_workspace(VirtualLayout* ws) {
    ws->files_vis = TRUE;
    ws->preview_vis = TRUE;
    ws->right_frac = 0.7;
    ws->editor_frac = 0.5;
    ws->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    terminal_workspace_init(app, ws);
}

void __wrap_workspace_switch(AppData* a, gint idx);
void __wrap_workspace_switch(AppData* a, gint idx) {
    g_string_append_printf(events, "[switch %d %d]", a == app, idx);
    if (idx >= 0 && idx < app->num_workspaces) app->current_ws = idx;
}

void __wrap_workspace_add(AppData* a);
void __wrap_workspace_add(AppData* a) {
    g_string_append_printf(events, "[add %d]", a == app);
    if (app->num_workspaces >= MAX_VIRTUAL_LAYOUTS) return;
    init_workspace(&app->workspaces[app->num_workspaces]);
    app->current_ws = app->num_workspaces++;
}

void __wrap_workspace_restore_state(AppData* a, gint idx, const gchar* dir, const gchar* const* expanded,
                                    const gchar* selected, gboolean show_hidden, gint sort_mode, gint view);
void __wrap_workspace_restore_state(AppData* a, gint idx, const gchar* dir, const gchar* const* expanded,
                                    const gchar* selected, gboolean show_hidden, gint sort_mode, gint view) {
    g_string_append_printf(events, "[restore %d %d dir ", a == app, idx);
    append_masked(events, dir);
    g_string_append(events, " expanded");
    for (gint i = 0; expanded != NULL && expanded[i] != NULL; i++) {
        g_string_append_c(events, ' ');
        append_masked(events, expanded[i]);
    }
    g_string_append(events, " selected ");
    append_masked(events, selected);
    g_string_append_printf(events, " hidden %d sort %d view %d]", show_hidden, sort_mode, view);
    if (idx < 0 || idx >= app->num_workspaces) return;
    VirtualLayout* ws = &app->workspaces[idx];
    g_free(ws->base_dir);
    ws->base_dir = g_strdup(dir);
    g_hash_table_remove_all(ws->expanded_paths);
    for (gint i = 0; expanded != NULL && expanded[i] != NULL; i++) {
        g_hash_table_add(ws->expanded_paths, g_strdup(expanded[i]));
    }
    g_free(ws->selected_path);
    ws->selected_path = g_strdup(selected);
    ws->show_hidden = show_hidden;
    ws->sort_mode = sort_mode;
    ws->sidebar_view = view;
}

static void on_layout_changed(AppData* a) {
    g_string_append_printf(events, "[layout changed %d]", a == app);
}

static void on_rebuilt(AppData* a) {
    g_string_append_printf(events, "[rebuilt %d]", a == app);
}

/* ------------------------------------------------------------------------- */
/* The world's dump                                                          */
/* ------------------------------------------------------------------------- */

static gint cmp_str(gconstpointer a, gconstpointer b) {
    return g_strcmp0(*(const gchar* const*)a, *(const gchar* const*)b);
}

static void dump_workspace(GString* s, gint i) {
    VirtualLayout* ws = &app->workspaces[i];
    g_string_append_printf(s, "ws %d: dir ", i);
    append_masked(s, ws->base_dir);
    g_string_append(s, " expanded");
    if (ws->expanded_paths != NULL) {
        GPtrArray* keys = g_hash_table_get_keys_as_ptr_array(ws->expanded_paths);
        g_ptr_array_sort(keys, cmp_str);
        for (guint k = 0; k < keys->len; k++) {
            g_string_append_c(s, ' ');
            append_masked(s, g_ptr_array_index(keys, k));
        }
        g_ptr_array_unref(keys);
    }
    g_string_append(s, " selected ");
    append_masked(s, ws->selected_path);
    g_string_append_printf(s, " hidden %d sort %d view %d remote %s\n", ws->show_hidden, ws->sort_mode,
                           ws->sidebar_view, ws->remote_id != NULL ? ws->remote_id : "(null)");
    g_string_append_printf(s, "  files %d preview %d term %d dedicated %d first %d orient %d fracs %.4f %.4f %.4f",
                           ws->files_vis, ws->preview_vis, ws->term_vis, ws->editor_dedicated, ws->editor_first,
                           ws->right_orient, ws->main_frac, ws->right_frac, ws->editor_frac);
    gchar* terms = term_layout_capture_box(terminal_workspace_box(ws));
    g_string_append_printf(s, " terminals %s editors %u\n", terms != NULL ? terms : "(null)",
                           i == app->current_ws ? g_list_length(app->editors) : g_list_length(ws->editors));
    g_free(terms);
}

static void dump_path(GString* s, const gchar* rel, const gchar* path) {
    gchar* text = NULL;
    if (g_file_test(path, G_FILE_TEST_IS_DIR)) {
        g_string_append_printf(s, "file %s: a folder\n", rel);
    } else if (g_file_get_contents(path, &text, NULL, NULL)) {
        g_string_append_printf(s, "file %s:\n", rel);
        append_masked(s, text);
        g_string_append_c(s, '\n');
    } else {
        g_string_append_printf(s, "file %s: none\n", rel);
    }
    g_free(text);
}

static void dump_file(GString* s, const gchar* rel) {
    gchar* path = home_path(rel);
    dump_path(s, rel, path);
    g_free(path);
}

static const gchar* const SAVED[] = {"bm/one.ini", "bm/two.ini"};

static void state(GString* s) {
    g_string_append_printf(s, "workspaces %d current %d\n", app->num_workspaces, app->current_ws);
    for (gint i = 0; i < app->num_workspaces; i++) dump_workspace(s, i);
    g_string_append(s, "editor tabs:");
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        g_string_append_c(s, ' ');
        append_masked(s, t->path != NULL ? t->path : t->name);
    }
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(win));
    g_string_append_printf(s, "\nfocus %s\n",
                           focus == NULL               ? "none"
                           : focus == app->tree_view   ? "tree"
                           : focus == other            ? "other"
                                                       : G_OBJECT_TYPE_NAME(focus));
    gchar* config = session_default_path();
    dump_path(s, "session.ini", config);
    g_free(config);
    for (guint i = 0; i < G_N_ELEMENTS(SAVED); i++) dump_file(s, SAVED[i]);
}

static gchar* settle_state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    state(s);
    g_string_append_printf(s, "events %s\n", events->str);
    return g_string_free(s, FALSE);
}

/* ------------------------------------------------------------------------- */
/* The world                                                                 */
/* ------------------------------------------------------------------------- */

static const gchar* const DIRS[] = {NULL, "a", "b", "gone", "a/sub", ""};
static const gchar* const EXPANDED[] = {"a/sub", "b", "zzz", "a"};
static const gchar* const SELECTED[] = {NULL, "a/one.txt", "gone.txt", "b", "b/two.c"};
static const gdouble FRACS[] = {0.0, 0.25, 0.5, 0.7};

static void set_path(gchar** field, const gchar* rel) {
    g_free(*field);
    *field = rel == NULL ? NULL : rel[0] == '\0' ? g_strdup("") : home_path(rel);
}

static void randomize_workspace(VirtualLayout* ws) {
    set_path(&ws->base_dir, DIRS[gtk_side_pick(G_N_ELEMENTS(DIRS))]);
    g_hash_table_remove_all(ws->expanded_paths);
    for (guint k = 0; k < G_N_ELEMENTS(EXPANDED); k++) {
        if (gtk_side_pick(2)) g_hash_table_add(ws->expanded_paths, home_path(EXPANDED[k]));
    }
    set_path(&ws->selected_path, SELECTED[gtk_side_pick(G_N_ELEMENTS(SELECTED))]);
    ws->show_hidden = gtk_side_pick(2);
    ws->sort_mode = gtk_side_pick(4);
    ws->sidebar_view = gtk_side_pick(4);
    g_free(ws->remote_id);
    ws->remote_id = gtk_side_pick(4) == 0 ? g_strdup("m1") : NULL;
    ws->files_vis = gtk_side_pick(2);
    ws->preview_vis = gtk_side_pick(2);
    ws->term_vis = gtk_side_pick(2);
    ws->editor_dedicated = gtk_side_pick(2);
    ws->editor_first = gtk_side_pick(2);
    ws->right_orient = gtk_side_pick(2) ? GTK_ORIENTATION_VERTICAL : GTK_ORIENTATION_HORIZONTAL;
    ws->main_frac = FRACS[gtk_side_pick(G_N_ELEMENTS(FRACS))];
    ws->right_frac = FRACS[gtk_side_pick(G_N_ELEMENTS(FRACS))];
    ws->editor_frac = FRACS[gtk_side_pick(G_N_ELEMENTS(FRACS))];
}

static void make_tree(void) {
    static const gchar* const MK[] = {"a/sub", "b", "bm"};
    for (guint i = 0; i < G_N_ELEMENTS(MK); i++) {
        gchar* p = home_path(MK[i]);
        g_mkdir_with_parents(p, 0700);
        g_free(p);
    }
    static const gchar* const FILES[] = {"a/one.txt", "b/two.c", "a/sub/three.md"};
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        gchar* p = home_path(FILES[i]);
        g_file_set_contents(p, "text\n", -1, NULL);
        g_free(p);
    }
    gchar* garbage = home_path("garbage.ini");
    g_file_set_contents(garbage, "not [a key file\n\x01", -1, NULL);
    g_free(garbage);
    gchar* gone = home_path("gone.ini");
    gchar* text = g_strdup_printf("[Session]\nworkspaces=1\ncurrent=1\n\n[Workspace 1]\ndir=%s/gone\n",
                                  g_get_home_dir());
    g_file_set_contents(gone, text, -1, NULL);
    g_free(text);
    g_free(gone);
    gchar* remote = home_path("remote.ini");
    text = g_strdup_printf("[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=/remote/x\nremote=m1\n");
    g_file_set_contents(remote, text, -1, NULL);
    g_free(text);
    g_free(remote);
}

/* session.ini from a template, "@" the side's HOME */
static void write_session(GString* s) {
    static const gchar* const T[] = {
        "[Session]\nworkspaces=2\ncurrent=2\n\n[Workspace 1]\ndir=@/a\nexpanded=@/a/sub;\nselected=@/a/one.txt\n"
        "hidden=true\nsort=2\n\n[Workspace 2]\ndir=@/b\nview=1\ntabs=@/b/two.c;@/a/one.txt;\n",
        "[Session]\nworkspaces=3\ncurrent=3\n\n[Workspace 1]\ndir=@/gone\n\n[Workspace 2]\ndir=@/a\nselected=@/gone.txt\n"
        "\n[Workspace 3]\ndir=@/b\nExplorer=false\nPreview=false\nTerminal=true\nTerminalPanes=H:0.500(T,T)\n"
        "TerminalBelow=true\nExplorerWidth=0.25\n",
        "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=@/gone\n",
        "[Session]\nworkspaces=2\ncurrent=9\n\n[Workspace 1]\ndir=/remote/y\nremote=m1\n\n[Workspace 2]\ndir=@/a/sub\n"
        "Explorer=false\nPreview=false\nTerminal=false\nEditorPanel=false\n",
        "[Session]\nworkspaces=9\ncurrent=1\n\n[Workspace 1]\ndir=@/a\n\n[Workspace 2]\ndir=@/b\n\n[Workspace 3]\n"
        "dir=@/a/sub\n\n[Workspace 4]\ndir=@/a\n\n[Workspace 5]\ndir=@/b\n\n[Workspace 6]\ndir=@/a\n\n[Workspace 7]\n"
        "dir=@/b\n\n[Workspace 8]\ndir=@/a\n\n[Workspace 9]\ndir=@/b\n",
        "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=@/b\npreview_tabs=[0,1]\ntabs=@/b/two.c;@/a/sub/three.md;\n"
        "Explorer=true\nTerminal=true\nTerminalPanes=V:0.300(T,H:0.500(T,T))\n",
        "garbage [\n",
        "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=@/a\nExplorer=true\nTerminal=true\nTerminalPanes=T\n",
        "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=@/b\nExplorer=true\nTerminal=false\nTerminalPanes=H:0.500(T,T)\n",
    };
    gint k = gtk_side_pick(G_N_ELEMENTS(T) + 2);
    gchar* path = session_default_path();
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0700);
    g_free(dir);
    if (g_file_test(path, G_FILE_TEST_IS_DIR)) g_rmdir(path);
    if (k == (gint)G_N_ELEMENTS(T)) {
        g_unlink(path);
        g_string_append(s, "session.ini removed");
    } else if (k == (gint)G_N_ELEMENTS(T) + 1) {
        g_unlink(path);
        g_mkdir(path, 0700);
        g_string_append(s, "session.ini a folder");
    } else {
        gchar** parts = g_strsplit(T[k], "@", -1);
        gchar* text = g_strjoinv(g_get_home_dir(), parts);
        g_strfreev(parts);
        g_file_set_contents(path, text, -1, NULL);
        g_free(text);
        g_string_append_printf(s, "session.ini %d", k);
    }
    g_free(path);
}

static void append_result(GString* s, gboolean ok, GError* err) {
    g_string_append_printf(s, " -> %d error ", ok);
    if (err != NULL) {
        g_string_append_printf(s, "%d ", err->code);
        append_masked(s, err->message);
    } else {
        g_string_append(s, "none");
    }
}

static const gchar* const SAVE_TO[] = {"bm/one.ini", "bm/two.ini", NULL, "missing/dir/x.ini", "a"};
static const gchar* const OPEN[] = {"bm/one.ini", "bm/two.ini", "missing.ini", "garbage.ini", "gone.ini",
                                    "remote.ini", NULL};
static const gchar* const OPEN_FILES[] = {"a/one.txt", "b/two.c", "a/sub/three.md", "gone.txt"};

static void step(GString* s) {
    gint what = gtk_side_pick(16);
    g_string_append_printf(s, "step %d: ", what);
    switch (what) {
    case 0:
    case 1: {
        gboolean null = gtk_side_pick(8) == 0;
        g_string_append_printf(s, "save now %d", null);
        CALL(session_save_now)(null ? NULL : app);
        break;
    }
    case 2:
    case 3: {
        gint idx = (gint)gtk_side_pick(app->num_workspaces + 2) - 1;
        const gchar* rel = SAVE_TO[gtk_side_pick(G_N_ELEMENTS(SAVE_TO))];
        gchar* path = home_path(rel);
        gboolean null = gtk_side_pick(10) == 0;
        GError* err = NULL;
        g_string_append_printf(s, "save workspace %d %d %s", null, idx, rel != NULL ? rel : "(null)");
        gboolean ok = CALL(session_save_workspace)(null ? NULL : app, idx, path, gtk_side_pick(5) ? &err : NULL);
        append_result(s, ok, err);
        g_clear_error(&err);
        g_free(path);
        break;
    }
    case 4:
    case 5: {
        const gchar* rel = OPEN[gtk_side_pick(G_N_ELEMENTS(OPEN))];
        gchar* path = home_path(rel);
        gboolean null = gtk_side_pick(10) == 0;
        GError* err = NULL;
        g_string_append_printf(s, "open workspace %d %s", null, rel != NULL ? rel : "(null)");
        gboolean ok = CALL(session_open_workspace)(null ? NULL : app, path, gtk_side_pick(5) ? &err : NULL);
        append_result(s, ok, err);
        g_clear_error(&err);
        g_free(path);
        break;
    }
    case 6:
    case 7: {
        gboolean null = gtk_side_pick(8) == 0;
        g_string_append_printf(s, "restore %d", null);
        g_string_append_printf(s, " -> %d", CALL(session_restore)(null ? NULL : app));
        break;
    }
    case 8:
        g_string_append(s, "write ");
        write_session(s);
        break;
    case 9: {
        gint i = gtk_side_pick(app->num_workspaces);
        g_string_append_printf(s, "change %d", i);
        randomize_workspace(&app->workspaces[i]);
        break;
    }
    case 10: {
        const gchar* rel = OPEN_FILES[gtk_side_pick(G_N_ELEMENTS(OPEN_FILES))];
        gchar* path = home_path(rel);
        gchar* name = g_path_get_basename(path);
        g_string_append_printf(s, "open file %s", rel);
        if (g_file_test(path, G_FILE_TEST_EXISTS)) editor_open_file(app, name, path);
        g_free(name);
        g_free(path);
        break;
    }
    case 11: {
        gint n = 1 + gtk_side_pick(MAX_VIRTUAL_LAYOUTS);
        g_string_append_printf(s, "add %d", n);
        for (gint i = 0; i < n; i++) __wrap_workspace_add(app);
        app->current_ws = gtk_side_pick(app->num_workspaces);
        break;
    }
    case 12: {
        gboolean shown = !gtk_widget_get_visible(app->left_vbox);
        g_string_append_printf(s, "explorer %d", shown);
        gtk_widget_set_visible(app->left_vbox, shown);
        break;
    }
    case 13:
        g_string_append(s, "focus other");
        gtk_widget_grab_focus(other);
        break;
    case 14:
        g_string_append_printf(s, "current %d", app->current_ws = gtk_side_pick(app->num_workspaces));
        break;
    default:
        g_string_append(s, "wait");
        gtk_side_wait(win, 30);
        break;
    }
    g_string_append_c(s, '\n');
}

static void setup_shell(void) {
    gchar* fake = g_build_filename(g_get_home_dir(), "shell", NULL);
    g_file_set_contents(fake, "#!/bin/sh\nexec sleep 600\n", -1, NULL);
    g_chmod(fake, 0755);
    g_setenv("SHELL", fake, TRUE);
    g_free(fake);
}

static void run(guint rounds) {
    setup_shell();
    make_tree();
    events = g_string_new(NULL);
    tmp_suffix = g_regex_new("\\.[A-Za-z0-9]{6}(\xe2\x80\x9d)", 0, 0, NULL);
    g_set_printerr_handler(print_handler);
    for (guint r = 0; r < rounds; r++) {
        for (guint i = 0; i < G_N_ELEMENTS(SAVED); i++) {
            gchar* p = home_path(SAVED[i]);
            g_unlink(p);
            g_free(p);
        }
        app = g_new0(AppData, 1);
        app->num_workspaces = 1 + gtk_side_pick(3);
        app->current_ws = gtk_side_pick(app->num_workspaces);
        app->default_editor_mode = EDITOR_MODE_NOTEPAD;
        app->text_view = gtk_text_view_new();
        app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        gtk_box_append(GTK_BOX(app->viewer_box), app->text_view);
        app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->editor_box, TRUE);
        app->term_scroll = gtk_scrolled_window_new();
        app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        app->tree_view = gtk_button_new_with_label("tree");
        gtk_box_append(GTK_BOX(app->left_vbox), app->tree_view);
        gtk_widget_set_visible(app->left_vbox, gtk_side_pick(4) != 0);
        other = gtk_button_new_with_label("other");
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_append(GTK_BOX(box), app->left_vbox);
        gtk_box_append(GTK_BOX(box), other);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        gtk_box_append(GTK_BOX(box), app->editor_box);
        gtk_box_append(GTK_BOX(box), app->term_scroll);
        win = gtk_window_new();
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
        gtk_window_set_default_size(GTK_WINDOW(win), 900, 500);
        app->window = GTK_WINDOW(win);
        terminal_init(app, app->term_scroll);
        for (gint w = 0; w < app->num_workspaces; w++) {
            init_workspace(&app->workspaces[w]);
            randomize_workspace(&app->workspaces[w]);
        }
        terminal_workspace_shown(app, &app->workspaces[app->current_ws]);
        app->editor_notebook = editor_notebook_new(app);
        gtk_box_append(GTK_BOX(app->editor_box), app->editor_notebook);
        app->editor_dedicated = gtk_side_pick(2);
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout_changed);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_set_state(settle_state, NULL);

        GString* s = g_string_new(NULL);
        if (gtk_side_pick(2)) {
            g_string_append(s, "start ");
            write_session(s);
        }
        gtk_side_wait(win, 60);
        g_string_append_c(s, '\n');
        state(s);
        gchar* label = g_strdup_printf("round %u start", r);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(events, 0);
        gint steps = 8 + gtk_side_pick(14);
        for (gint k = 0; k < steps; k++) {
            g_string_truncate(s, 0);
            step(s);
            gtk_side_settle(win);
            state(s);
            gchar* m = masked(events->str);
            g_string_append_printf(s, "events %s\n", m);
            g_free(m);
            g_string_truncate(events, 0);
            label = g_strdup_printf("round %u step %d", r, k);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        editor_free_tabs(app, app->editors, TRUE);
        app->editors = NULL;
        for (gint w = 0; w < app->num_workspaces; w++) app->workspaces[w].editors = NULL;
        gtk_window_destroy(GTK_WINDOW(win));
        app->term_scroll = NULL;
        gtk_side_wait(NULL, 30);
        terminal_free(app);
        app_events_free(app);
        g_object_unref(app->buffer);
        /* app kept: idle callbacks of the editor may still point to it */
        g_string_truncate(events, 0);
    }
}

int main(int argc, char** argv) {
    /* Each side its own HOME, data and configuration (both sides run at
     * once), emptied at its start */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "session", run);
}

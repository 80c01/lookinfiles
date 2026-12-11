/* Differential test of files_menu (tools/rust_difftest.sh
 * src/explorer/files_menu.c), on the frame of gtk_side.h (each side in a
 * process and an X server of its own; the mouse's side buttons through
 * XTest with xdotool). explorer_row, explorer_tree, tree_nav, file_list,
 * file_moves, path_copy, bookmarks, disk_usage_tab, git_tab and the
 * dialogs are Rust on both sides.
 *
 * One application with an explorer tree in a window (dialogs on its
 * overlay, a notebook beside it), the menu attached (not without an
 * application or a tree). Each round: a folder of files (text, HTML, a picture, a
 * binary, a video, a folder, a git repository) shown, the hidden files or
 * not, the editor's mode (Notepad, Vim, Emacs), the preview's file and
 * kind, a file chosen for compare or none, a browser or none, a move to
 * undo or none. Random steps: the right-click at a row (a file, a folder,
 * ".", none) in the files view or another one, an entry of the menu
 * clicked or the menu closed (its dialogs cancelled; opening with the
 * default application answered with an error, dismissed or not); a mouse
 * button pressed (back, forward, another one) by xdotool; the folder shown
 * again. Compared after each step: the rows, the selection, the folder
 * shown, the menu (its entries, their keys and separators), the popovers
 * on the tree, the calls of the C callees (replaced, -Wl,--wrap), the
 * dialogs seen, the status bar's notices, the notebook's pages, the move
 * to undo; HOME masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h), with EXTRA_LDFLAGS="-Wl,--wrap=editor_open_dedicated
 * -Wl,--wrap=editor_open_file -Wl,--wrap=video_tab_open -Wl,--wrap=deep_search_tab_show
 * -Wl,--wrap=diff_tab_open_files -Wl,--wrap=diff_tab_open_head -Wl,--wrap=diff_tab_select_for_compare
 * -Wl,--wrap=diff_tab_selected_for_compare -Wl,--wrap=browser_available -Wl,--wrap=browser_open
 * -Wl,--wrap=terminal_open -Wl,--wrap=preview_state_path -Wl,--wrap=preview_state_kind
 * -Wl,--wrap=search_clear_explorer -Wl,--wrap=search_forget_viewer_match -Wl,--wrap=audio_preview_stop
 * -Wl,--wrap=video_preview_stop -Wl,--wrap=preview_state_set_file -Wl,--wrap=gtk_file_launcher_launch
 * -Wl,--wrap=gtk_file_launcher_launch_finish" */
#include "explorer/files_menu.h"
#include "core/app_events.h"
#include "core/file_types.h"
#include "core/vfs.h"
#include "explorer/bookmarks.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/file_moves.h"
#include "explorer/tree_nav.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

void c_files_menu_attach(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static GString* calls;
static gchar* home;
static gchar* work;    /* the folder of files */
static gchar* compare; /* the file chosen for compare */
static gboolean browser;
static gchar* preview_path;
static gint preview_kind;
static gint launch_error; /* 0 none, 1 dismissed, 2 another */

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(text);
    g_string_replace(s, home, "~", 0);
    return g_string_free(s, FALSE);
}

static void note(const gchar* what, const gchar* path) {
    gchar* p = masked(path);
    g_string_append_printf(calls, "[%s %s]", what, p);
    g_free(p);
}

/* ---- the C callees, replaced --------------------------------------------- */

EditorTab* __wrap_editor_open_dedicated(AppData* a, const gchar* name, const gchar* full, GtkWidget* keep_focus);
EditorTab* __wrap_editor_open_dedicated(AppData* a, const gchar* name, const gchar* full, GtkWidget* keep_focus) {
    g_string_append_printf(calls, "[side %s %d %d]", name, a == app, keep_focus != NULL);
    note("side path", full);
    return NULL;
}

void __wrap_editor_open_file(AppData* a, const gchar* name, const gchar* full);
void __wrap_editor_open_file(AppData* a, const gchar* name, const gchar* full) {
    (void)a;
    g_string_append_printf(calls, "[editor %s]", name);
    note("editor path", full);
}

void __wrap_video_tab_open(AppData* a, const gchar* name, const gchar* path);
void __wrap_video_tab_open(AppData* a, const gchar* name, const gchar* path) {
    (void)a;
    g_string_append_printf(calls, "[video %s]", name);
    note("video path", path);
}

void __wrap_deep_search_tab_show(AppData* a, const gchar* path);
void __wrap_deep_search_tab_show(AppData* a, const gchar* path) {
    (void)a;
    note("search", path);
}

void __wrap_diff_tab_open_files(AppData* a, const gchar* left, const gchar* right);
void __wrap_diff_tab_open_files(AppData* a, const gchar* left, const gchar* right) {
    (void)a;
    note("compare left", left);
    note("compare right", right);
}

void __wrap_diff_tab_open_head(AppData* a, const gchar* path, const gchar* right_text);
void __wrap_diff_tab_open_head(AppData* a, const gchar* path, const gchar* right_text) {
    (void)a;
    note("head", path);
    g_string_append_printf(calls, "[head text %s]", right_text != NULL ? right_text : "(null)");
}

void __wrap_diff_tab_select_for_compare(AppData* a, const gchar* path);
void __wrap_diff_tab_select_for_compare(AppData* a, const gchar* path) {
    (void)a;
    note("select", path);
}

const gchar* __wrap_diff_tab_selected_for_compare(AppData* a);
const gchar* __wrap_diff_tab_selected_for_compare(AppData* a) {
    (void)a;
    return compare;
}

gboolean __wrap_browser_available(void);
gboolean __wrap_browser_available(void) {
    return browser;
}

void __wrap_browser_open(AppData* a, const gchar* uri);
void __wrap_browser_open(AppData* a, const gchar* uri) {
    (void)a;
    note("browser", uri);
}

void __wrap_terminal_open(AppData* a, gboolean new_row, const gchar* cwd);
void __wrap_terminal_open(AppData* a, gboolean new_row, const gchar* cwd) {
    (void)a;
    g_string_append_printf(calls, "[terminal %d]", new_row);
    note("terminal cwd", cwd);
}

const gchar* __wrap_preview_state_path(const AppData* a);
const gchar* __wrap_preview_state_path(const AppData* a) {
    (void)a;
    return preview_path;
}

gint __wrap_preview_state_kind(const AppData* a);
gint __wrap_preview_state_kind(const AppData* a) {
    (void)a;
    return preview_kind;
}

void __wrap_search_clear_explorer(AppData* a);
void __wrap_search_clear_explorer(AppData* a) {
    (void)a;
}

void __wrap_search_forget_viewer_match(AppData* a);
void __wrap_search_forget_viewer_match(AppData* a) {
    (void)a;
}

void __wrap_audio_preview_stop(AppData* a);
void __wrap_audio_preview_stop(AppData* a) {
    (void)a;
}

void __wrap_video_preview_stop(AppData* a);
void __wrap_video_preview_stop(AppData* a) {
    (void)a;
}

void __wrap_preview_state_set_file(AppData* a, const gchar* path, const gchar* name);
void __wrap_preview_state_set_file(AppData* a, const gchar* path, const gchar* name) {
    (void)a;
    (void)path;
    (void)name;
}

/* Opening with the default application: an error or not, later */
void __wrap_gtk_file_launcher_launch(GtkFileLauncher* launcher, GtkWindow* parent, GCancellable* cancellable,
                                     GAsyncReadyCallback callback, gpointer data);
void __wrap_gtk_file_launcher_launch(GtkFileLauncher* launcher, GtkWindow* parent, GCancellable* cancellable,
                                     GAsyncReadyCallback callback, gpointer data) {
    GFile* file = gtk_file_launcher_get_file(launcher);
    gchar* path = g_file_get_path(file);
    g_string_append_printf(calls, "[launch %d %d]", parent == GTK_WINDOW(win), cancellable != NULL);
    note("launch path", path);
    g_free(path);
    GTask* task = g_task_new(launcher, NULL, callback, data);
    if (launch_error == 1) {
        g_task_return_new_error(task, GTK_DIALOG_ERROR, GTK_DIALOG_ERROR_DISMISSED, "dismissed");
    } else if (launch_error == 2) {
        g_task_return_new_error(task, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED, "no application");
    } else {
        g_task_return_boolean(task, TRUE);
    }
    g_object_unref(task);
}

gboolean __wrap_gtk_file_launcher_launch_finish(GtkFileLauncher* launcher, GAsyncResult* res, GError** error);
gboolean __wrap_gtk_file_launcher_launch_finish(GtkFileLauncher* launcher, GAsyncResult* res, GError** error) {
    (void)launcher;
    return g_task_propagate_boolean(G_TASK(res), error);
}

/* ---- the state ----------------------------------------------------------- */

static void on_status(AppData* a) {
    gboolean undo = FALSE;
    guint serial = 0;
    const gchar* text = app_notice_get(a, &undo, &serial);
    gchar* t = masked(text);
    g_string_append_printf(calls, "[notice %s %d]", t, undo);
    g_free(t);
}

static void on_chrome(AppData* a) {
    (void)a;
    g_string_append(calls, "[chrome]");
}

/* A dialog shown: its title noted, cancelled (a few times dismissed) */
static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = widget_dump_nth(gtk_window_get_child(GTK_WINDOW(win)), APP_TYPE_DIALOG, 0);
    if (dialog == NULL || !gtk_widget_get_visible(dialog)) return G_SOURCE_CONTINUE;
    GtkWidget* title = widget_dump_nth(dialog, GTK_TYPE_LABEL, 0);
    g_string_append_printf(calls, "[dialog %s]", title != NULL ? gtk_label_get_text(GTK_LABEL(title)) : "-");
    app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    return G_SOURCE_CONTINUE;
}

static void dump_rows(ExplorerRow* row, gint depth, GString* s) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        gchar* p = masked(c->path);
        g_string_append_printf(s, "\n%*s%s '%s' %s%s", depth * 2, "", c->type, c->name, p,
                               explorer_tree_is_expanded(app->tree, c) ? " +" : "");
        g_free(p);
        if (explorer_tree_is_expanded(app->tree, c)) dump_rows(c, depth + 1, s);
    }
}

static gint count_popovers(void) {
    gint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(app->tree_view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        n += GTK_IS_POPOVER(c);
    }
    return n;
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    gchar* b = masked(app->base_dir);
    ExplorerRow* sel = tree_nav_selected(app);
    gchar* sp = masked(sel != NULL ? sel->path : NULL);
    gint page = gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook));
    g_string_append_printf(s, "base %s view %d selected %s undo %d popovers %d pages %d current %d viewer %d", b,
                           app->sidebar_view, sp, file_moves_can_undo(app), count_popovers(),
                           gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), page,
                           gtk_widget_get_visible(app->viewer_box));
    g_free(b);
    g_free(sp);
    dump_rows(explorer_tree_get_root(app->tree), 0, s);
    return g_string_free(s, FALSE);
}

/* ---- the steps ----------------------------------------------------------- */

static GtkWidget* find_popover(void) {
    GtkWidget* found = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(app->tree_view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) found = c;
    }
    return found;
}

static GtkGesture* gesture(guint button) {
    GListModel* list = gtk_widget_observe_controllers(app->tree_view);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button) {
            found = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* The menu at a point of the tree, an entry clicked or the menu closed */
static void context_menu(GString* r) {
    GtkGesture* g = gesture(GDK_BUTTON_SECONDARY);
    if (g == NULL) {
        g_string_append(r, " no menu");
        return;
    }
    gdouble y = gtk_side_pick(6) == 0 ? 560 : 5 + 24 * gtk_side_pick(11);
    g_string_append_printf(r, " menu at %d", (gint)y);
    g_signal_emit_by_name(g, "pressed", 1, 30.0, y);
    gtk_side_wait(win, 30);
    GtkWidget* pop = find_popover();
    if (pop == NULL) {
        g_string_append(r, " no popover");
        return;
    }
    gchar* dump = widget_dump(pop);
    gchar* m = masked(dump);
    g_string_append_printf(r, "\n[menu\n%s]", m);
    g_free(m);
    g_free(dump);
    gint nb = widget_dump_count(pop, GTK_TYPE_BUTTON);
    gint k = gtk_side_pick(nb + 2);
    if (k < nb) {
        g_string_append_printf(r, " clicked %d", k);
        g_signal_emit_by_name(widget_dump_nth(pop, GTK_TYPE_BUTTON, k), "clicked");
    } else {
        g_string_append(r, " closed");
        gtk_popover_popdown(GTK_POPOVER(pop));
    }
}

/* The text of the first label in w */
static const gchar* first_label(GtkWidget* w) {
    if (GTK_IS_LABEL(w)) return gtk_label_get_text(GTK_LABEL(w));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        const gchar* t = first_label(c);
        if (t != NULL) return t;
    }
    return NULL;
}

/* The menu of the row name clicked on its entry label (the folder rel shown
 * first); mount: the folder taken as a remote machine's before the click */
static void fixed_menu(const gchar* rel, const gchar* name, const gchar* label, gboolean mount) {
    GString* r = g_string_new(NULL);
    g_string_truncate(calls, 0);
    g_free(preview_path);
    preview_path = NULL;
    gchar* dir = g_build_filename(work, rel, NULL);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    reload_directory(app, dir);
    gtk_side_settle_for(win, 1500);
    gdouble y = -1;
    for (gdouble py = 1; py < 560 && y < 0; py += 2) {
        ExplorerRow* row = explorer_tree_row_at(app->tree, 30, py);
        if (row != NULL && g_strcmp0(row->name, name) == 0) y = py;
    }
    g_string_append_printf(r, "fixed '%s' %s: %s at %d", rel, name, label, (gint)y);
    GtkGesture* g = gesture(GDK_BUTTON_SECONDARY);
    if (g != NULL && y >= 0) {
        g_signal_emit_by_name(g, "pressed", 1, 30.0, y);
        gtk_side_wait(win, 30);
        GtkWidget* pop = find_popover();
        gint nb = pop != NULL ? widget_dump_count(pop, GTK_TYPE_BUTTON) : 0;
        for (gint k = 0; k < nb; k++) {
            GtkWidget* b = widget_dump_nth(pop, GTK_TYPE_BUTTON, k);
            if (g_strcmp0(first_label(b), label) == 0) {
                static const SshTarget target = {.host = "files-menu-diff-host"};
                if (mount) vfs_mount(dir, &target, "/srv");
                g_string_append_printf(r, " clicked %d", k);
                g_signal_emit_by_name(b, "clicked");
                break;
            }
        }
        if (pop != NULL && gtk_widget_get_visible(pop)) gtk_popover_popdown(GTK_POPOVER(pop));
    }
    gtk_side_settle_for(win, 1500);
    if (mount) vfs_unmount(dir);
    g_free(dir);
    gchar* st = state(NULL);
    gchar* c = masked(calls->str);
    g_string_append_printf(r, "\n%s\ncalls %s", st, c);
    g_free(c);
    g_free(st);
    gtk_side_record("fixed", r->str);
    g_string_free(r, TRUE);
}

/* A mouse button pressed on the tree by XTest */
static void side_button(GString* r) {
    static const gchar* const BUTTONS[] = {"8", "9", "8", "9", "2", "1"};
    const gchar* button = GTK_SIDE_SOME(BUTTONS);
    gint wx = 0, wy = 0;
    gtk_side_window_point(app->tree_view, 30, 5 + 24 * gtk_side_pick(8), &wx, &wy);
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    g_string_append_printf(r, " button %s", button);
    const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    gtk_side_xdotool(win, move);
    const gchar* click[] = {"click", button, NULL};
    gtk_side_xdotool(win, click);
    g_free(sx);
    g_free(sy);
}

static void write_file(const gchar* rel, const gchar* text) {
    gchar* p = g_build_filename(work, rel, NULL);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(p, text, -1, NULL);
    g_free(dir);
    g_free(p);
}

static gchar* work_path(const gchar* rel) {
    return rel == NULL ? NULL : g_build_filename(work, rel, NULL);
}

/* The folder shown again: the files view, the options of the round */
static void show_folder(GString* r) {
    static const gchar* const DIRS[] = {"", "", "", "repo", "sub"};
    const gchar* rel = GTK_SIDE_SOME(DIRS);
    gchar* dir = g_build_filename(work, rel, NULL);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    app->show_hidden = gtk_side_pick(2);
    g_string_append_printf(r, " folder '%s' hidden %d", rel, app->show_hidden);
    reload_directory(app, dir);
    g_free(dir);
}

static void round_options(GString* r) {
    static const gchar* const FILES[] = {NULL, "a.txt", "page.html", "pic.png", "repo/r.txt", "data.bin", "sub"};
    static const gint KINDS[] = {FILE_KIND_TEXT, FILE_KIND_BINARY, FILE_KIND_IMAGE, FILE_KIND_HTML, FILE_KIND_VIDEO};
    static const EditorMode MODES[] = {EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM, EDITOR_MODE_EMACS, EDITOR_MODE_ORGMODE};
    g_free(compare);
    compare = work_path(GTK_SIDE_SOME(FILES));
    g_free(preview_path);
    preview_path = work_path(GTK_SIDE_SOME(FILES));
    preview_kind = KINDS[gtk_side_pick(G_N_ELEMENTS(KINDS))];
    browser = gtk_side_pick(2);
    launch_error = gtk_side_pick(3);
    app->default_editor_mode = MODES[gtk_side_pick(G_N_ELEMENTS(MODES))];
    gchar* c = masked(compare);
    gchar* p = masked(preview_path);
    g_string_append_printf(r, " compare %s preview %s kind %d browser %d launch %d mode %d", c, p, preview_kind,
                           browser, launch_error, app->default_editor_mode);
    g_free(c);
    g_free(p);
    /* A move to undo, or none */
    gchar* from = work_path("m1.txt");
    gchar* to = work_path("m2.txt");
    g_unlink(to);
    g_file_set_contents(from, "m\n", -1, NULL);
    if (gtk_side_pick(2) == 0) {
        g_string_append_printf(r, " moved %d", file_moves_rename(app, from, to, NULL));
    } else if (file_moves_can_undo(app)) {
        g_free(file_moves_undo(app));
    }
    g_free(from);
    g_free(to);
}

static void step(GString* r, gint what) {
    switch (what) {
    case 0: show_folder(r); break;
    case 1: side_button(r); break;
    case 2: {
        gint view = gtk_side_pick(6) == 0 ? SIDEBAR_VIEW_REMOTE : SIDEBAR_VIEW_FILES;
        app->sidebar_view = view;
        g_string_append_printf(r, " view %d", view);
        context_menu(r);
        break;
    }
    default: context_menu(r); break;
    }
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    work = g_build_filename(home, "w", NULL);
    calls = g_string_new(NULL);
    write_file("a.txt", "text\n");
    write_file("page.html", "<html></html>\n");
    write_file("pic.png", "\x89PNG\r\n\x1a\n");
    write_file("data.bin", "\x01\x02\x03\x00\x04");
    write_file("movie.mp4", "\x00\x00\x00\x18" "ftypmp42");
    write_file(".hidden.txt", "h\n");
    write_file("sub/s.txt", "s\n");
    write_file("repo/r.txt", "r\n");
    write_file("repo/.git/HEAD", "ref: refs/heads/main\n");
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->num_workspaces = 1; /* the folders' history */
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_tree_row_toggled), app);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    app->preview_stack = gtk_stack_new();
    gtk_stack_add_named(GTK_STACK(app->preview_stack), app->text_view, "text");
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->preview_stack, gtk_label_new("Preview"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
    gtk_box_append(GTK_BOX(app->left_vbox), scroll);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_size_request(app->left_vbox, 300, -1);
    gtk_box_append(GTK_BOX(box), app->left_vbox);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 700, 600);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    bookmarks_init(app); /* Bookmark…: its dialog */
    gtk_side_set_state(state, NULL);
    /* Not attached without an application or a tree */
    CALL(files_menu_attach)(NULL);
    GtkWidget* view = app->tree_view;
    app->tree_view = NULL;
    CALL(files_menu_attach)(app);
    app->tree_view = view;
    GString* r0 = g_string_new(NULL);
    GListModel* controllers = gtk_widget_observe_controllers(view);
    g_string_append_printf(r0, "init controllers %u", g_list_model_get_n_items(controllers));
    g_object_unref(controllers);
    CALL(files_menu_attach)(app);
    show_folder(r0);
    gtk_side_settle_for(win, 1500);
    gchar* s = state(NULL);
    g_string_append_printf(r0, "\n%s\ncalls %s", s, calls->str);
    g_free(s);
    gtk_side_record("init", r0->str);
    g_string_free(r0, TRUE);
    guint drive_id = g_timeout_add(10, drive, NULL);
    /* Whatever the seed: Compare with HEAD in the repository, and Open With
     * Default App refused on a remote machine */
    fixed_menu("repo", "r.txt", "Compare with HEAD", FALSE);
    fixed_menu("", "pic.png", "Open With Default App", TRUE);
    for (guint round = 0; round < rounds; round++) {
        GString* r = g_string_new(NULL);
        g_string_truncate(calls, 0);
        g_string_append_printf(r, "round %u:", round);
        round_options(r);
        show_folder(r);
        gtk_side_settle_for(win, 1500);
        s = state(NULL);
        g_string_append_printf(r, "\n%s\ncalls %s", s, calls->str);
        g_free(s);
        gtk_side_record("round", r->str);
        g_string_free(r, TRUE);
        gint steps = 3 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            r = g_string_new(NULL);
            g_string_truncate(calls, 0);
            gint what = gtk_side_pick(8);
            g_string_append_printf(r, "round %u step %d:", round, what);
            step(r, what);
            gtk_side_settle_for(win, 1500);
            gtk_side_wait(win, 40); /* the idle that runs an entry, the popover unparented */
            gtk_side_settle_for(win, 1500);
            s = state(NULL);
            g_string_append_printf(r, "\n%s\ncalls %s", s, calls->str);
            g_free(s);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
    }
    g_source_remove(drive_id);
}

int main(int argc, char** argv) {
    /* Each side its own HOME and configuration (both sides run at once),
     * emptied at its start */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "files_menu", run);
}

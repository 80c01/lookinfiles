/* Unit tests of file_actions (rust/lookin/src/explorer/file_actions.rs) on
 * a folder of the test (HOME), with the dialogs answered from a timeout:
 * new file and new folder (the parent folder shown with '~', from the
 * selected folder or the selected file's folder, a name refused with '/'
 * or "..", a parent refused when missing or a file, relative to base_dir,
 * a file kept when it exists, the folders expanded, the file opened);
 * rename (the name selected without its extension, the same name, a name
 * refused, a name taken, the error dialogs); trash (the confirmation,
 * Cancel by default); only a file or folder of the files view, not
 * base_dir; on a remote machine (this program is the ssh it runs, SFTP
 * served from a folder of the test): new file and folder over SFTP, a
 * delete for good. The files opened are seen by the editor's open hook.
 * Needs a display: skipped without one. */
#include "explorer/file_actions.h"
#include "core/app_events.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "editor/editor.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "widgets/dialog.h"
#include "sftp_test_server.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <stdlib.h>

#define HOST "file-actions-test-host"
#define REMOTE "/virtual/fa"

static gchar* root;
static gchar* self;
static GString* seen; /* the dialogs and the files opened */
static GtkWidget* win;

/* The editor's open hook (a file without a tab): the file opened */
static gboolean on_open(AppData* app, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)app;
    (void)dedicated;
    g_string_append_printf(seen, "[open %s %s]", name, g_str_has_prefix(full, root) ? full + strlen(root) : full);
    return TRUE;
}

/* An answer: the texts typed (NULL: as they are) and the response
 * (0: OK, 1: Cancel, 2: dismissed) */
typedef struct {
    const gchar* name;
    const gchar* parent;
    gint response;
} Answer;

static const Answer* answers;
static guint n_answers;
static guint next_answer;

static GtkWidget* find_dialog(GtkWidget* w) {
    GtkWidget* found = APP_IS_DIALOG(w) ? w : NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* in = find_dialog(c);
        if (in != NULL) found = in;
    }
    return found;
}

static void describe(GtkWidget* w, GString* out, GPtrArray* entries) {
    if (GTK_IS_ENTRY(w)) {
        g_ptr_array_add(entries, w);
        return;
    }
    if (GTK_IS_BUTTON(w)) {
        g_string_append_printf(out, " <%s%s>", gtk_button_get_label(GTK_BUTTON(w)),
                               gtk_widget_has_css_class(w, "default") ? "*" : "");
        return;
    }
    if (GTK_IS_LABEL(w)) {
        const gchar* t = gtk_label_get_text(GTK_LABEL(w));
        g_string_append_printf(out, " '%s'", g_str_has_prefix(t, root) ? "<root>" : t);
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        describe(c, out, entries);
    }
}

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog(gtk_window_get_child(GTK_WINDOW(win)));
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    GPtrArray* entries = g_ptr_array_new();
    g_string_append(seen, "[");
    describe(dialog, seen, entries);
    for (guint i = 0; i < entries->len; i++) {
        GtkEditable* e = entries->pdata[i];
        gint start = 0, end = 0;
        /* The selection as the dialog opens (a focus grabbed again later
         * selects or not by the focus GTK thinks the entry had) */
        if (next_answer == 0) gtk_editable_get_selection_bounds(e, &start, &end);
        g_string_append_printf(seen, " {%s %d-%d%s}", gtk_editable_get_text(e), start, end,
                               gtk_widget_has_css_class(GTK_WIDGET(e), "error") ? " error" : "");
    }
    g_string_append(seen, "]");
    if (next_answer >= n_answers) {
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
        g_ptr_array_unref(entries);
        return G_SOURCE_CONTINUE;
    }
    const Answer* a = &answers[next_answer++];
    if (a->name != NULL && entries->len >= 1) gtk_editable_set_text(entries->pdata[0], a->name);
    if (a->parent != NULL && entries->len >= 2) gtk_editable_set_text(entries->pdata[1], a->parent);
    g_ptr_array_unref(entries);
    if (a->response == 0) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
    else if (a->response == 1) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    else app_dialog_dismiss_top(GTK_WINDOW(win));
    return G_SOURCE_CONTINUE;
}

static void settle(void) {
    gint64 end = g_get_monotonic_time() + 40000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef gchar* (*Action)(AppData* app);

/* Run an action with its dialogs answered; an error dialog shown after it
 * described and closed. The path returned, relative to root, and what was
 * seen in *out (caller frees both). */
static gchar* act(AppData* app, Action action, const Answer* list, guint n, gchar** out) {
    answers = list;
    n_answers = n;
    next_answer = 0;
    g_string_truncate(seen, 0);
    guint id = g_timeout_add(10, drive, NULL);
    gchar* path = action(app);
    g_source_remove(id);
    settle();
    GtkWidget* err = find_dialog(gtk_window_get_child(GTK_WINDOW(win)));
    if (err != NULL) {
        GPtrArray* entries = g_ptr_array_new();
        g_string_append(seen, "[after");
        describe(err, seen, entries);
        g_string_append(seen, "]");
        g_ptr_array_unref(entries);
        app_dialog_dismiss_top(GTK_WINDOW(win));
        settle();
    }
    *out = g_strdup(seen->str);
    gchar* rel = path != NULL && g_str_has_prefix(path, root) ? g_strdup(path + strlen(root)) : g_strdup(path);
    g_free(path);
    return rel;
}

#define ACT(app, action, ...)                                                              \
    do {                                                                                   \
        static const Answer list_[] = {__VA_ARGS__};                                       \
        got = act(app, action, list_, G_N_ELEMENTS(list_), &dialogs);                      \
    } while (0)

static gchar* at(const gchar* rel) {
    return g_build_filename(root, rel, NULL);
}

static gboolean there(const gchar* rel) {
    gchar* p = at(rel);
    gboolean found = g_file_test(p, G_FILE_TEST_EXISTS);
    g_free(p);
    return found;
}

typedef struct {
    AppData* app;
    ExplorerTree* tree;
} World;

static World world_new(void) {
    World w;
    w.app = g_new0(AppData, 1);
    w.tree = explorer_tree_new();
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 600, 500);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(w.tree));
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(scroll));
    gtk_window_present(GTK_WINDOW(win));
    w.app->window = GTK_WINDOW(win);
    w.app->tree = w.tree;
    w.app->sidebar_view = SIDEBAR_VIEW_FILES;
    w.app->base_dir = at("w");
    w.app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    settle();
    return w;
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(win));
    win = NULL;
    g_object_unref(w->tree);
    g_hash_table_destroy(w->app->expanded_paths);
    g_free(w->app->base_dir);
    app_events_free(w->app);
    g_free(w->app);
}

static ExplorerRow* row(World* w, const gchar* type, const gchar* rel) {
    gchar* p = rel[0] == '/' ? g_strdup(rel) : at(rel);
    gchar* name = g_path_get_basename(p);
    ExplorerRow* r = explorer_row_append(explorer_tree_get_root(w->tree), type, name, name, p);
    g_free(name);
    g_free(p);
    return r;
}

static void make(const gchar* rel, gboolean dir) {
    gchar* p = at(rel);
    if (dir) {
        g_mkdir_with_parents(p, 0755);
    } else {
        gchar* parent = g_path_get_dirname(p);
        g_mkdir_with_parents(parent, 0755);
        g_file_set_contents(p, "x", -1, NULL);
        g_free(parent);
    }
    g_free(p);
}

static gboolean expanded(World* w, const gchar* rel) {
    gchar* p = at(rel);
    gboolean in = g_hash_table_contains(w->app->expanded_paths, p);
    g_free(p);
    return in;
}

static void test_create(void) {
    if (no_display()) return;
    make("w/d", TRUE);
    make("w/f.txt", FALSE);
    World w = world_new();
    gchar* got;
    gchar* dialogs;
    /* Nothing selected: in base_dir, shown with '~'; the name trimmed */
    ACT(w.app, file_action_new_file, {"  n.txt  ", NULL, 0});
    g_assert_cmpstr(got, ==, "/w/n.txt");
    g_assert_cmpstr(dialogs, ==,
                    "[ 'New File' 'Name' 'Parent folder' <_Cancel> <_Create*> { 0-0} {~/w 0-0}][open n.txt /w/n.txt]");
    g_assert_true(there("w/n.txt"));
    g_assert_cmpuint(g_hash_table_size(w.app->expanded_paths), ==, 0); /* base_dir: not expanded */
    g_free(got);
    g_free(dialogs);
    /* A file there already: kept as it is */
    gchar* f = at("w/f.txt");
    g_file_set_contents(f, "keep", -1, NULL);
    ACT(w.app, file_action_new_file, {"f.txt", NULL, 0});
    g_assert_cmpstr(got, ==, "/w/f.txt");
    gchar* text = NULL;
    g_file_get_contents(f, &text, NULL, NULL);
    g_assert_cmpstr(text, ==, "keep");
    g_free(text);
    g_free(got);
    g_free(dialogs);
    /* A folder selected: in it; a name refused, then a parent refused
     * (missing, then a file), then one relative to base_dir */
    explorer_tree_select(w.tree, row(&w, "dir", "w/d"));
    ACT(w.app, file_action_new_folder, {"a/b", NULL, 0}, {"..", NULL, 0}, {"sub", "~/w/missing", 0},
        {NULL, "~/w/f.txt", 0}, {NULL, "d", 0});
    g_assert_cmpstr(got, ==, "/w/d/sub");
    g_assert_cmpstr(dialogs, ==,
                    "[ 'New Folder' 'Name' 'Parent folder' <_Cancel> <_Create*> {folder 0-6} {~/w/d 0-0}]"
                    "[ 'New Folder' 'Name' 'Parent folder' <_Cancel> <_Create*> {a/b 0-0 error} {~/w/d 0-0}]"
                    "[ 'New Folder' 'Name' 'Parent folder' <_Cancel> <_Create*> {.. 0-0 error} {~/w/d 0-0}]"
                    "[ 'New Folder' 'Name' 'Parent folder' <_Cancel> <_Create*> {sub 0-0} {~/w/missing 0-0 error}]"
                    "[ 'New Folder' 'Name' 'Parent folder' <_Cancel> <_Create*> {sub 0-0} {~/w/f.txt 0-0 error}]");
    g_assert_true(g_file_test(f, G_FILE_TEST_IS_REGULAR));
    g_assert_true(there("w/d/sub"));
    g_assert_true(expanded(&w, "w/d"));
    g_assert_true(expanded(&w, "w/d/sub"));
    g_free(got);
    g_free(dialogs);
    /* A file selected: in its folder; "~" alone for HOME */
    g_hash_table_remove_all(w.app->expanded_paths);
    explorer_tree_select(w.tree, row(&w, "file", "w/d/sub"));
    ACT(w.app, file_action_new_file, {"top.md", "~", 0});
    g_assert_cmpstr(got, ==, "/top.md");
    g_assert_true(g_str_has_prefix(dialogs, "[ 'New File' 'Name' 'Parent folder' <_Cancel> <_Create*> { 0-0} {~/w/d 0-0}]"));
    g_assert_true(expanded(&w, "")); /* root: not base_dir */
    g_free(got);
    g_free(dialogs);
    /* "~" only before a separator: a sibling of HOME as it is */
    gchar* sibling = g_strdup_printf("%s2/f", root);
    explorer_tree_select(w.tree, row(&w, "file", sibling));
    ACT(w.app, file_action_new_file, {NULL, NULL, 1});
    gchar* want = g_strdup_printf("[ 'New File' 'Name' 'Parent folder' <_Cancel> <_Create*> { 0-0} {%s2 0-0}]", root);
    g_assert_cmpstr(dialogs, ==, want);
    g_free(want);
    g_free(sibling);
    g_free(dialogs);
    explorer_tree_select(w.tree, row(&w, "file", "w/d/sub"));
    /* Cancel, dismissed, no app: nothing */
    ACT(w.app, file_action_new_folder, {"never", NULL, 1});
    g_assert_null(got);
    g_assert_false(there("w/d/sub/never"));
    g_free(dialogs);
    ACT(w.app, file_action_new_file, {"never", NULL, 2});
    g_assert_null(got);
    g_free(dialogs);
    g_assert_null(file_action_new_file(NULL));
    g_assert_null(file_action_new_folder(NULL));
    /* A base_dir row selected (its path empty): base_dir */
    explorer_tree_select(w.tree, row(&w, "dir", "w"));
    ACT(w.app, file_action_new_folder, {"inw", NULL, 0});
    g_assert_cmpstr(got, ==, "/w/inw");
    g_free(got);
    g_free(dialogs);
    g_free(f);
    world_free(&w);
}

static void test_rename(void) {
    if (no_display()) return;
    make("r/f.txt", FALSE);
    make("r/c d.tar.gz", FALSE);
    make("r/.hidden", FALSE);
    make("r/folder.d", TRUE);
    make("r/taken", FALSE);
    World w = world_new();
    g_free(w.app->base_dir);
    w.app->base_dir = at("r");
    gchar* got;
    gchar* dialogs;
    /* A file: its name without the extension selected */
    explorer_tree_select(w.tree, row(&w, "file", "r/f.txt"));
    ACT(w.app, file_action_rename_selected, {"g.txt", NULL, 0});
    g_assert_cmpstr(got, ==, "/r/g.txt");
    g_assert_cmpstr(dialogs, ==, "[ 'Rename File' 'Rename “f.txt” to:' <_Cancel> <_Rename*> {f.txt 0-1}]");
    g_assert_true(there("r/g.txt"));
    g_assert_false(there("r/f.txt"));
    g_free(got);
    g_free(dialogs);
    /* The last extension only; a leading dot, a folder: all of it */
    explorer_tree_select(w.tree, row(&w, "file", "r/c d.tar.gz"));
    ACT(w.app, file_action_rename_selected, {NULL, NULL, 1});
    g_assert_null(got);
    g_assert_cmpstr(dialogs, ==, "[ 'Rename File' 'Rename “c d.tar.gz” to:' <_Cancel> <_Rename*> {c d.tar.gz 0-7}]");
    g_free(dialogs);
    explorer_tree_select(w.tree, row(&w, "file", "r/.hidden"));
    ACT(w.app, file_action_rename_selected, {NULL, NULL, 1});
    g_assert_cmpstr(dialogs, ==, "[ 'Rename File' 'Rename “.hidden” to:' <_Cancel> <_Rename*> {.hidden 0-7}]");
    g_free(dialogs);
    explorer_tree_select(w.tree, row(&w, "dir", "r/folder.d"));
    ACT(w.app, file_action_rename_selected, {"  folder.d  ", NULL, 0}); /* the same, trimmed: nothing */
    g_assert_null(got);
    g_assert_cmpstr(dialogs, ==, "[ 'Rename Folder' 'Rename “folder.d” to:' <_Cancel> <_Rename*> {folder.d 0-8}]");
    g_free(dialogs);
    /* Refused: a path, a name taken; blank: nothing */
    ACT(w.app, file_action_rename_selected, {"x/y", NULL, 0});
    g_assert_null(got);
    g_assert_true(g_str_has_suffix(dialogs, "[after 'Cannot Rename' 'A name cannot contain “/” or be “.” or “..”.' <_Close>]"));
    g_free(dialogs);
    ACT(w.app, file_action_rename_selected, {"taken", NULL, 0});
    g_assert_null(got);
    g_assert_true(g_str_has_suffix(dialogs, "[after 'Cannot Rename' '“taken” already exists in this folder.' <_Close>]"));
    g_free(dialogs);
    ACT(w.app, file_action_rename_selected, {"   ", NULL, 0});
    g_assert_null(got);
    g_assert_cmpstr(dialogs, ==, "[ 'Rename Folder' 'Rename “folder.d” to:' <_Cancel> <_Rename*> {folder.d 0-8}]");
    g_assert_true(there("r/folder.d"));
    g_free(dialogs);
    ACT(w.app, file_action_rename_selected, {"x\\y", NULL, 0});
    g_assert_null(got);
    g_assert_true(g_str_has_suffix(dialogs, "[after 'Cannot Rename' 'A name cannot contain “/” or be “.” or “..”.' <_Close>]"));
    g_assert_true(there("r/folder.d"));
    g_free(dialogs);
    /* Not a file of the files view, base_dir: no dialog */
    explorer_tree_select(w.tree, row(&w, "bookmark", "r/taken"));
    ACT(w.app, file_action_rename_selected, {"z", NULL, 0});
    g_assert_null(got);
    g_assert_cmpstr(dialogs, ==, "");
    g_free(dialogs);
    explorer_tree_select(w.tree, row(&w, "dir", "r"));
    ACT(w.app, file_action_rename_selected, {"z", NULL, 0});
    g_assert_cmpstr(dialogs, ==, "");
    g_free(dialogs);
    explorer_tree_select(w.tree, row(&w, "file", "r/taken"));
    w.app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    ACT(w.app, file_action_trash_selected, {NULL, NULL, 0});
    g_assert_cmpstr(dialogs, ==, "");
    g_free(dialogs);
    w.app->sidebar_view = SIDEBAR_VIEW_FILES;
    g_assert_null(file_action_rename_selected(NULL));
    g_assert_null(file_action_trash_selected(NULL));
    world_free(&w);
}

static void test_trash(void) {
    if (no_display()) return;
    make("t/bin.txt", FALSE);
    make("t/dir", TRUE);
    World w = world_new();
    g_free(w.app->base_dir);
    w.app->base_dir = at("t");
    gchar* got;
    gchar* dialogs;
    explorer_tree_select(w.tree, row(&w, "file", "t/bin.txt"));
    ACT(w.app, file_action_trash_selected, {NULL, NULL, 1});
    g_assert_null(got);
    g_assert_cmpstr(dialogs, ==, "[ 'Delete File' 'Move the file “bin.txt” to the trash?' <_Cancel*> <_Move to Trash>]");
    g_assert_true(there("t/bin.txt"));
    g_free(dialogs);
    ACT(w.app, file_action_trash_selected, {NULL, NULL, 0});
    g_assert_cmpstr(got, ==, "/t");
    g_assert_false(there("t/bin.txt"));
    g_free(got);
    g_free(dialogs);
    explorer_tree_select(w.tree, row(&w, "dir", "t/dir"));
    ACT(w.app, file_action_trash_selected, {NULL, NULL, 0});
    g_assert_cmpstr(got, ==, "/t");
    g_assert_cmpstr(dialogs, ==, "[ 'Delete Folder' 'Move the folder “dir” to the trash?' <_Cancel*> <_Move to Trash>]");
    g_assert_false(there("t/dir"));
    g_free(got);
    g_free(dialogs);
    world_free(&w);
}

static gboolean is_ssh_call(int argc, char** argv) {
    for (int i = 1; i < argc - 1; i++) {
        if (strstr(argv[i], HOST) != NULL) return TRUE;
    }
    return FALSE;
}

static void test_remote(void) {
    if (no_display()) return;
    ssh_session_set_program(self);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE); /* the ssh program */
    const SshTarget target = {.host = HOST};
    gchar* sock = ssh_session_control_path(&target);
    g_file_set_contents(sock, "", 0, NULL); /* the master is "up" */
    make("rmt/old.txt", FALSE);
    make("rmt/olddir", TRUE);
    gchar* real = at("rmt");
    vfs_mount(REMOTE, &target, real);
    World w = world_new();
    g_free(w.app->base_dir);
    w.app->base_dir = g_strdup(REMOTE);
    gchar* got;
    gchar* dialogs;
    /* New file and folder there, over SFTP */
    ACT(w.app, file_action_new_file, {"made.txt", NULL, 0});
    g_assert_cmpstr(got, ==, REMOTE "/made.txt");
    g_assert_cmpstr(dialogs, ==,
                    "[ 'New File' 'Name' 'Parent folder' <_Cancel> <_Create*> { 0-0} {" REMOTE " 0-0}]"
                    "[open made.txt " REMOTE "/made.txt]");
    g_assert_true(there("rmt/made.txt"));
    g_free(got);
    g_free(dialogs);
    ACT(w.app, file_action_new_folder, {"madedir", NULL, 0});
    g_assert_cmpstr(got, ==, REMOTE "/madedir");
    g_assert_true(g_file_test(real, G_FILE_TEST_IS_DIR));
    g_assert_true(there("rmt/madedir"));
    g_free(got);
    g_free(dialogs);
    /* No trash there: deleted for good */
    explorer_tree_select(w.tree, row(&w, "file", REMOTE "/old.txt"));
    ACT(w.app, file_action_trash_selected, {NULL, NULL, 0});
    g_assert_cmpstr(got, ==, REMOTE);
    g_assert_cmpstr(dialogs, ==,
                    "[ 'Delete File' 'Delete the file “old.txt” for good? A remote machine has no trash: this cannot be "
                    "undone.' <_Cancel*> <_Delete>]");
    g_assert_false(there("rmt/old.txt"));
    g_free(got);
    g_free(dialogs);
    explorer_tree_select(w.tree, row(&w, "dir", REMOTE "/olddir"));
    ACT(w.app, file_action_trash_selected, {NULL, NULL, 0});
    g_assert_cmpstr(got, ==, REMOTE);
    g_assert_true(g_str_has_prefix(dialogs, "[ 'Delete Folder' 'Delete the folder “olddir” and everything in it"));
    g_assert_false(there("rmt/olddir"));
    g_free(got);
    g_free(dialogs);
    world_free(&w);
    vfs_unmount(REMOTE);
    g_unlink(sock);
    g_free(sock);
    g_free(real);
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        if (strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0) {
            Server s = {.fd = 0, .out_fd = 1};
            server_main(&s);
            return 0;
        }
        execl("/bin/sh", "sh", "-c", argv[argc - 1], (char*)NULL);
        return 127;
    }
    self = g_canonicalize_filename(argv[0], NULL);
    root = g_dir_make_tmp("test-file-actions-XXXXXX", NULL);
    g_setenv("HOME", root, TRUE);
    gchar* data = g_build_filename(root, ".data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_free(data);
    seen = g_string_new(NULL);
    editor_set_open_hook(on_open);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/file_actions/create", test_create);
    g_test_add_func("/file_actions/rename", test_rename);
    g_test_add_func("/file_actions/trash", test_trash);
    g_test_add_func("/file_actions/remote", test_remote);
    gint rc = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", root);
    if (system(cmd) != 0) g_printerr("cannot remove %s\n", root);
    g_free(cmd);
    return rc;
}

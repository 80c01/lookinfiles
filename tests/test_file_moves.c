/* Unit tests of file_moves (rust/lookin/src/explorer/file_moves.rs) on a
 * folder of the test: a rename with the editor tabs on the path or below it
 * following (their name and tab label too, not a tab on a longer name), the
 * expanded folders following; renames that fail (name taken, missing);
 * undo of a rename and of a trash (the restored entry's folder expanded
 * unless it is the top one), a failed undo forgotten, nothing to undo; the
 * notices; a tab's file watch following its file; on a remote machine
 * (this program is the ssh it runs, SFTP served from a folder of the test,
 * tests/sftp_test_server.h): exists, a rename there and from here to there
 * (refused), a delete. Needs a display (tab labels): skipped without one. */
#include "explorer/file_moves.h"
#include "core/app_events.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "editor/editor_watch.h"
#include "sftp_test_server.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <stdlib.h>
#include <unistd.h>

static gchar* root;

static gchar* at(const gchar* rel) {
    return g_build_filename(root, rel, NULL);
}

static void touch(const gchar* rel) {
    gchar* p = at(rel);
    g_file_set_contents(p, "x", 1, NULL);
    g_free(p);
}

static gboolean there(const gchar* rel) {
    gchar* p = at(rel);
    gboolean found = g_file_test(p, G_FILE_TEST_EXISTS);
    g_free(p);
    return found;
}

static EditorTab* tab_on(AppData* app, const gchar* path) {
    EditorTab* tab = g_new0(EditorTab, 1);
    tab->path = g_strdup(path);
    tab->name = g_path_get_basename(path);
    tab->is_buffer = TRUE;
    tab->tab_label = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    g_object_ref_sink(tab->tab_label);
    gtk_box_append(GTK_BOX(tab->tab_label), gtk_image_new());
    gtk_box_append(GTK_BOX(tab->tab_label), gtk_label_new(tab->name));
    app->editors = g_list_append(app->editors, tab);
    return tab;
}

static const gchar* label_of(EditorTab* tab) {
    return gtk_label_get_text(GTK_LABEL(gtk_widget_get_last_child(tab->tab_label)));
}

static void assert_notice(AppData* app, const gchar* text, gboolean undo) {
    gboolean u = !undo;
    g_assert_cmpstr(app_notice_get(app, &u, NULL), ==, text);
    g_assert_cmpint(u, ==, undo);
}

static void test_rename(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    app->base_dir = g_strdup(root);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    gchar* dir = at("dir");
    gchar* moved = at("moved");
    gchar* inner = at("dir/sub/f.c");
    gchar* longer = at("dirx");
    gchar* back = g_strconcat(dir, "\\w.c", NULL);
    g_mkdir(dir, 0755);
    gchar* sub = at("dir/sub");
    g_mkdir(sub, 0755);
    g_hash_table_add(app->expanded_paths, g_strdup(dir));
    EditorTab* on_dir = tab_on(app, dir);
    EditorTab* below = tab_on(app, inner);
    EditorTab* other = tab_on(app, longer);
    EditorTab* bs = tab_on(app, back);
    app->editors = g_list_append(app->editors, NULL);
    EditorTab* nopath = tab_on(app, "x");
    g_clear_pointer(&nopath->path, g_free);
    g_assert_false(file_moves_can_undo(app));
    g_assert_false(file_moves_can_undo(NULL));

    GError* err = NULL;
    g_assert_true(file_moves_rename(app, dir, moved, &err));
    g_assert_no_error(err);
    g_assert_false(there("dir"));
    g_assert_true(there("moved/sub"));
    g_assert_cmpstr(on_dir->path, ==, moved);
    g_assert_cmpstr(on_dir->name, ==, "moved");
    g_assert_cmpstr(label_of(on_dir), ==, "moved");
    gchar* inner_moved = at("moved/sub/f.c");
    g_assert_cmpstr(below->path, ==, inner_moved);
    g_assert_cmpstr(below->name, ==, "f.c");
    g_assert_cmpstr(label_of(below), ==, "f.c");
    g_assert_cmpstr(other->path, ==, longer);
    g_assert_cmpstr(label_of(other), ==, "dirx");
    gchar* back_moved = g_strconcat(moved, "\\w.c", NULL);
    g_assert_cmpstr(bs->path, ==, back_moved);
    g_assert_null(nopath->path);
    g_assert_true(g_hash_table_contains(app->expanded_paths, moved));
    assert_notice(app, "Renamed “dir” to “moved”", TRUE);
    g_assert_true(file_moves_can_undo(app));

    /* A name taken, a missing source: nothing moved, nothing remembered */
    touch("taken");
    gchar* taken = at("taken");
    g_assert_false(file_moves_rename(app, moved, taken, &err));
    g_assert_error(err, G_IO_ERROR, G_IO_ERROR_EXISTS);
    g_assert_cmpstr(err->message, ==, "“taken” already exists");
    g_clear_error(&err);
    gchar* nothing = at("nothing");
    gchar* nothing2 = at("nothing2");
    g_assert_false(file_moves_rename(app, nothing, nothing2, &err));
    g_assert_error(err, G_IO_ERROR, G_IO_ERROR_NOT_FOUND);
    g_clear_error(&err);
    g_assert_false(file_moves_rename(app, nothing, nothing2, NULL));
    g_assert_true(file_moves_exists(moved));
    g_assert_false(file_moves_exists(nothing));
    gchar* link = at("link");
    g_assert_cmpint(symlink("nowhere", link), ==, 0);
    g_assert_true(file_moves_exists(link)); /* a broken link exists */

    /* Undo: back, the tabs too, the top folder not added to the expanded */
    g_hash_table_remove_all(app->expanded_paths);
    gchar* select = file_moves_undo(app);
    g_assert_cmpstr(select, ==, dir);
    g_free(select);
    g_assert_true(there("dir/sub"));
    g_assert_cmpstr(on_dir->path, ==, dir);
    g_assert_cmpstr(below->path, ==, inner);
    assert_notice(app, "Renamed back to “dir”", FALSE);
    g_assert_cmpuint(g_hash_table_size(app->expanded_paths), ==, 0);
    g_assert_false(file_moves_can_undo(app));
    g_assert_null(file_moves_undo(app));
    assert_notice(app, "Nothing to undo", FALSE);
    g_assert_null(file_moves_undo(NULL));

    /* Undo below the top: its folder expanded */
    gchar* f1 = at("dir/sub/one");
    gchar* f2 = at("dir/sub/two");
    g_file_set_contents(f1, "1", 1, NULL);
    g_assert_true(file_moves_rename(app, f1, f2, NULL));
    select = file_moves_undo(app);
    g_assert_cmpstr(select, ==, f1);
    g_free(select);
    g_assert_true(g_hash_table_contains(app->expanded_paths, sub));
    g_assert_cmpuint(g_hash_table_size(app->expanded_paths), ==, 1);

    /* A failed undo is forgotten */
    g_assert_true(file_moves_rename(app, f1, f2, NULL));
    g_file_set_contents(f1, "again", -1, NULL);
    g_assert_null(file_moves_undo(app));
    assert_notice(app, "Cannot undo: “one” already exists", FALSE);
    g_assert_false(file_moves_can_undo(app));

    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* tab = l->data;
        if (tab == NULL) continue;
        g_free(tab->path);
        g_free(tab->name);
        g_object_unref(tab->tab_label);
        g_free(tab);
    }
    g_list_free(app->editors);
    g_hash_table_unref(app->expanded_paths);
    g_free(app->base_dir);
    g_free(app);
    g_unlink(f1);
    g_unlink(f2);
    g_unlink(link);
    g_unlink(taken);
    g_rmdir(sub);
    g_rmdir(dir);
    g_free(f1);
    g_free(f2);
    g_free(link);
    g_free(taken);
    g_free(nothing);
    g_free(nothing2);
    g_free(inner_moved);
    g_free(back_moved);
    g_free(sub);
    g_free(dir);
    g_free(moved);
    g_free(inner);
    g_free(longer);
    g_free(back);
}

/* The file watch of a tab follows the file renamed: a change made before
 * the rename is not seen as a change on disk */
static void test_watch(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    app->base_dir = g_strdup(root);
    touch("w1.txt");
    gchar* w1 = at("w1.txt");
    gchar* w2 = at("w2.txt");
    EditorTab* tab = tab_on(app, w1);
    tab->app = app;
    tab->buffer = gtk_text_buffer_new(NULL);
    editor_watch_record(tab);
    g_assert_true(g_file_set_contents(w1, "longer text", -1, NULL));
    g_assert_true(editor_watch_disk_changed(tab, NULL));
    g_assert_true(file_moves_rename(app, w1, w2, NULL));
    g_assert_cmpstr(tab->path, ==, w2);
    g_assert_false(editor_watch_disk_changed(tab, NULL)); /* read again at the rename */
    g_unlink(w2);
    g_free(w1);
    g_free(w2);
}

#define HOST "file-moves-test-host"
#define REMOTE "/virtual/fm"

static gchar* self;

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
    gchar* real = at("rmt");
    g_mkdir(real, 0755);
    touch("rmt/a");
    touch("rmt/b");
    vfs_mount(REMOTE, &target, real);
    AppData* app = g_new0(AppData, 1);
    app->base_dir = g_strdup(REMOTE);
    g_assert_true(file_moves_exists(REMOTE "/a"));
    g_assert_false(file_moves_exists(REMOTE "/none"));
    /* A rename there, over SFTP, and its undo */
    GError* err = NULL;
    g_assert_true(file_moves_rename(app, REMOTE "/a", REMOTE "/c", &err));
    g_assert_no_error(err);
    g_assert_false(there("rmt/a"));
    g_assert_true(there("rmt/c"));
    gchar* select = file_moves_undo(app);
    g_assert_cmpstr(select, ==, REMOTE "/a");
    g_free(select);
    g_assert_true(there("rmt/a"));
    /* From here to there: refused, nothing moved */
    touch("here.txt");
    gchar* here = at("here.txt");
    g_assert_false(file_moves_rename(app, here, REMOTE "/fresh", &err));
    g_assert_error(err, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED);
    g_clear_error(&err);
    g_assert_true(there("here.txt"));
    g_assert_false(there("rmt/fresh"));
    /* A delete, for good: a notice without undo */
    g_assert_true(file_moves_delete_remote(app, REMOTE "/b", &err));
    g_assert_no_error(err);
    g_assert_false(there("rmt/b"));
    assert_notice(app, "Deleted “b”", FALSE);
    g_assert_false(file_moves_can_undo(app));
    vfs_unmount(REMOTE);
    g_unlink(sock);
    g_free(sock);
    g_free(here);
    g_free(real);
    g_free(app->base_dir);
    g_free(app);
}

static void test_trash(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    app->base_dir = g_strdup(root);
    touch("bin.txt");
    gchar* p = at("bin.txt");
    GError* err = NULL;
    g_assert_true(file_moves_trash(app, p, &err));
    g_assert_no_error(err);
    g_assert_false(there("bin.txt"));
    assert_notice(app, "Moved “bin.txt” to the trash", TRUE);
    g_assert_true(file_moves_can_undo(app));
    gchar* select = file_moves_undo(app);
    g_assert_cmpstr(select, ==, p);
    g_free(select);
    g_assert_true(there("bin.txt"));
    assert_notice(app, "Restored “bin.txt” from the trash", FALSE);
    /* A missing file: not trashed, the undo kept as it was (none) */
    gchar* missing = at("missing");
    g_assert_false(file_moves_trash(app, missing, &err));
    g_assert_nonnull(err);
    g_clear_error(&err);
    g_assert_false(file_moves_can_undo(app));
    /* A remote delete of a local path fails, with no notice */
    app_notice(app, NULL, FALSE);
    g_assert_false(file_moves_delete_remote(app, p, &err));
    g_assert_nonnull(err);
    g_clear_error(&err);
    g_assert_null(app_notice_get(app, NULL, NULL));
    g_unlink(p);
    g_free(p);
    g_free(missing);
    g_free(app->base_dir);
    g_free(app);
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
    root = g_dir_make_tmp("test-file-moves-XXXXXX", NULL);
    /* The trash of the test's own (the folder is on the same disk) */
    g_setenv("HOME", root, TRUE);
    gchar* data = g_build_filename(root, ".data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/file_moves/rename", test_rename);
    g_test_add_func("/file_moves/trash", test_trash);
    g_test_add_func("/file_moves/watch", test_watch);
    g_test_add_func("/file_moves/remote", test_remote);
    gint rc = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", root);
    if (system(cmd) != 0) g_printerr("cannot remove %s\n", root);
    g_free(cmd);
    g_free(data);
    return rc;
}

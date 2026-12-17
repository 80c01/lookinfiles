/* Differential test of file_list (tools/rust_difftest.sh
 * src/explorer/file_list.c), on the frame of gtk_side.h (each side its own
 * HOME: the trees changed are the side's own).
 *
 * Each side has a tree in its HOME (folders three deep, an empty one, an
 * unreadable one, hidden entries, an archive by its name, a video, an
 * image and texts by their content, a Git repository with an untracked
 * and a modified file when git is there) and one AppData for the run: the
 * explorer tree in a window with a dialog overlay, its "row-toggled",
 * "row-activated" and "selection-changed" handlers connected as main.c
 * does, the text view and buffer, a preview stack, a notebook, the viewer
 * box (hidden at times), workspaces. The C views' modules (bookmarks,
 * remote), the search, the media, the editor and the preview state are
 * replaced (-Wl,--wrap): their calls are recorded, the bookmarks and
 * remote rows toggled and appended by the wraps; notes and games are Rust
 * on both sides. Random steps: reload_directory() and navigate_to_path()
 * (a folder, a file, a missing path, NULL), the parent folder, back /
 * forward / several steps in the history, reveal_path_in_tree() (inside,
 * deeper, outside, the root itself, NULL), refresh_listing() and
 * refresh_listing_with_path(), check_listing() after changes on disk (a
 * file made or removed, many files at once, a folder made with files, an
 * expanded folder removed), populate_tree(), the hidden entries and the
 * sort cycled, each view toggled, collapse / expand all, a folder or an
 * archive expanded or collapsed (and the parent collapsed while its
 * level is read), a row selected then Enter or a double click (files by
 * kind, the preview's file, folders, archives, the other views' rows),
 * the file actions with their dialogs answered (a name typed, OK,
 * Cancel) and undo, the scans cancelled, the git badges refreshed,
 * switching_ws set, the workspace out of range. Before the rounds, cases
 * made whatever the seed: the empty folder and the unreadable one shown,
 * the unreadable one expanded below, the hidden entries ("." among them).
 * After each step the main loop runs until the state is still. Compared:
 * the rows (type, name, label, path, badge, glyph, icon, loaded, a
 * container or not, expanded), the selection, the
 * application's fields (base_dir, expanded folders, view, hidden, sort,
 * scan pending, notebook page, preview stack page, buffer text, wrap mode,
 * file_dirty, workspace selection), what is on disk, the events (not
 * fs_watch's "files changed": its timing), the wraps' calls, the
 * notice, the dialogs seen, every message logged; the side's HOME masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h), with EXTRA_LDFLAGS="-Wl,--wrap=X"
 * for each X of: bookmarks_append_rows bookmarks_handle_row_toggled
 * bookmarks_reexpand bookmarks_refresh bookmarks_activate_selected
 * remote_handle_row_toggled remote_refresh remote_activate_selected
 * search_clear_explorer search_forget_viewer_match audio_preview_stop
 * video_preview_stop video_tab_open editor_open_file preview_state_set_file
 * preview_state_path preview_state_kind */
#include "explorer/file_list.h"
#include "core/app_events.h"
#include "explorer/explorer_tree.h"
#include "explorer/tree_nav.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <utime.h>

void c_refresh_git_status_in_place(AppData* app);
void c_cancel_git_status_scan(AppData* app);
void c_populate_tree(AppData* app, const gchar* dirname, gboolean show_hidden, gint sort_mode);
void c_reexpand_paths_recursive(AppData* app, ExplorerRow* parent);
void c_on_tree_row_toggled(ExplorerTree* tree, ExplorerRow* row, gboolean expanded, gpointer user_data);
void c_reload_directory(AppData* app, const gchar* new_dir);
void c_navigate_to_path(AppData* app, const gchar* path);
void c_refresh_listing(AppData* app);
void c_check_listing(AppData* app);
void c_cancel_listing_scans(AppData* app);
void c_refresh_listing_with_path(AppData* app, const gchar* select_path);
void c_reveal_path_in_tree(AppData* app, const gchar* path);
void c_toggle_hidden_files(AppData* app);
void c_toggle_bookmarks_view(AppData* app);
void c_toggle_notes_view(AppData* app);
void c_toggle_remote_view(AppData* app);
void c_toggle_games_view(AppData* app);
void c_cycle_sort_mode(AppData* app);
gboolean c_files_any_expanded(AppData* app);
void c_toggle_collapse_expand_files(AppData* app);
void c_create_new_file_in_tree(AppData* app);
void c_create_new_folder_in_tree(AppData* app);
void c_rename_selected_in_tree(AppData* app);
void c_trash_selected_in_tree(AppData* app);
void c_undo_last_file_move(AppData* app);
void c_activate_selected_entry(AppData* app);
void c_on_row_activated(ExplorerTree* tree, ExplorerRow* row, gpointer data);
void c_go_to_parent_directory(AppData* app);
void c_go_back_directory(AppData* app);
void c_go_forward_directory(AppData* app);
void c_go_history_directory(AppData* app, gboolean back, guint steps);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* home;
static GString* events;
static GtkWidget* win;
static AppData* app;
static gchar* preview_path; /* what preview_state_path() answers */
static gint preview_kind;
static gint answer;         /* the dialogs: 0 OK with a name, 1 Cancel, 2 OK as it is */
static guint names;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(NULL);
    gsize n = strlen(home);
    for (const gchar* p = text; *p != '\0';) {
        if (strncmp(p, home, n) == 0) {
            g_string_append(s, "<home>");
            p += n;
        } else {
            g_string_append_c(s, *p++);
        }
    }
    return g_string_free(s, FALSE);
}

static void note(const gchar* what, const gchar* text) {
    gchar* m = masked(text);
    g_string_append_printf(events, "[%s %s]", what, m);
    g_free(m);
}

/* ---- the C modules replaced ---------------------------------------------- */

#include "file_list_side.h"

/* ---- events ---------------------------------------------------------------- */

static void on_chrome(AppData* a) {
    (void)a;
    g_string_append(events, "[chrome]");
}

static void on_status(AppData* a) {
    const gchar* n = app_notice_get(a, NULL, NULL);
    note("status", n != NULL ? n : "-");
}

static void on_layout(AppData* a) {
    (void)a;
    g_string_append(events, "[layout]");
}

static void on_rebuilt(AppData* a) {
    (void)a;
    g_string_append(events, "[rebuilt]");
}

static void on_stale(AppData* a) {
    (void)a;
    g_string_append(events, "[stale]");
}

static void on_selection(ExplorerTree* tree, gpointer data) {
    (void)data;
    ExplorerRow* sel = explorer_tree_get_selected(tree);
    g_string_append_printf(events, "[selection %s]", sel != NULL ? sel->name : "-");
    if (app != NULL && app->notebook != NULL) gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0); /* as the preview */
}

static void on_toggled(ExplorerTree* tree, ExplorerRow* row, gboolean expanded, gpointer data) {
    g_string_append_printf(events, "[toggled %s %d]", row->name, expanded);
    CALL(on_tree_row_toggled)(tree, row, expanded, data);
}

static void on_activated(ExplorerTree* tree, ExplorerRow* row, gpointer data) {
    CALL(on_row_activated)(tree, row, data);
}

/* ---- the files ------------------------------------------------------------- */

static gchar* at(const gchar* rel) {
    return g_build_filename(home, rel, NULL);
}

static void write_file(const gchar* rel, const gchar* text, gsize len) {
    gchar* p = at(rel);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(p, text, (gssize)len, NULL);
    g_free(dir);
    g_free(p);
}

static void make_dir(const gchar* rel) {
    gchar* p = at(rel);
    g_mkdir_with_parents(p, 0700);
    g_free(p);
}

static const gchar* const DIRS[] = {"w", "w/a", "w/a/sub", "w/a/sub/deep", "w/b", "w/.hid", "w/locked", "repo", "repo/src", "w/ab", "w/e", "w/ab/b"};
static const gchar* const PATHS[] = {"w",          "w/a",         "w/a/sub",     "w/a/sub/deep", "w/b",
                                     "w/.hid",     "w/locked",    "w/f.txt",     "w/a/a1.txt",   "w/a/sub/s.c",
                                     "w/z.zip",    "w/movie.mp4", "w/pic.png",   "w/.dot.txt",   "repo",
                                     "repo/src",   "repo/new.txt", "w/missing",  "w/a/gone/x",   "",
                                     "w/a/sub/deep/d.txt", "w/many", "w/made", "w/ab/x.txt"};

static void make_tree(void) {
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) make_dir(DIRS[i]);
    write_file("w/f.txt", "text\n", 5);
    write_file("w/a/a1.txt", "a1\n", 3);
    write_file("w/a/a2.c", "int x;\n", 7);
    write_file("w/a/sub/s.c", "int s;\n", 7);
    write_file("w/a/sub/deep/d.txt", "d\n", 2);
    write_file("w/z.zip", "PK\003\004", 4);
    static const guchar MP4[] = {0, 0, 0, 0x18, 'f', 't', 'y', 'p', 'i', 's', 'o', 'm', 0, 0, 0, 0};
    write_file("w/movie.mp4", (const gchar*)MP4, sizeof MP4);
    static const guchar PNG[] = {0x89, 'P', 'N', 'G', '\r', '\n', 0x1a, '\n', 0, 0, 0, 0};
    write_file("w/pic.png", (const gchar*)PNG, sizeof PNG);
    write_file("w/.dot.txt", "dot\n", 4);
    write_file("w/ab/x.txt", "x\n", 2); /* its folder's name starts with "a" */
    write_file("w/.hid/h.txt", "h\n", 2);
    write_file("w/locked/l.txt", "l\n", 2);
    gchar* locked = at("w/locked");
    g_chmod(locked, 0);
    g_free(locked);
    write_file("repo/README", "readme\n", 7);
    write_file("repo/src/main.c", "int main;\n", 10);
    write_file("repo/src/lib.c", "int lib;\n", 9);
    gchar* repo = at("repo");
    gchar* git = g_find_program_in_path("git");
    if (git != NULL) {
        /* Its .git a file: the repository's own folder out of the tree (git
         * changes it at its own times, the order by date would follow) */
        gchar* gitdir = g_build_filename(g_get_user_data_dir(), "repo.git", NULL);
        const gchar* init[] = {git, "init", "-q", "--separate-git-dir", gitdir, NULL};
        g_spawn_sync(repo, (gchar**)init, NULL, G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL, NULL, NULL);
        const gchar* add[] = {git, "add", "README", "src/lib.c", NULL};
        g_spawn_sync(repo, (gchar**)add, NULL, G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL, NULL, NULL);
        const gchar* commit[] = {git, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "c", NULL};
        /* The same commit on both sides (its id has the dates) */
        gchar** env = g_get_environ();
        env = g_environ_setenv(env, "GIT_AUTHOR_DATE", "2020-01-01T00:00:00Z", TRUE);
        env = g_environ_setenv(env, "GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z", TRUE);
        g_spawn_sync(repo, (gchar**)commit, env, G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL, NULL, NULL);
        g_strfreev(env);
        g_free(gitdir);
        write_file("repo/README", "changed\n", 8);
        write_file("repo/new.txt", "new\n", 4);
    }
    g_free(git);
    g_free(repo);
}

static gchar* some_path(void) {
    gint k = gtk_side_pick(14);
    if (k == 0) return NULL;
    if (k == 1 && app->base_dir != NULL) return g_strdup(app->base_dir);
    return at(GTK_SIDE_SOME(PATHS));
}

static gint cmp_str(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

/* A change on disk in the folders shown */
static void do_change(GString* r, gint k) {
    gchar* name = g_strdup_printf("n%u.txt", names++);
    const gchar* dir = GTK_SIDE_SOME(((const gchar* const[]){"w", "w/a", "w/a/sub", "w/b", "repo"}));
    gchar* rel = g_build_filename(dir, name, NULL);
    g_string_append_printf(r, " disk %d %s", k, rel);
    if (k == 0 || k == 1) {
        write_file(rel, "n\n", 2);
    } else if (k == 2) { /* a file of the folder removed */
        gchar* d = at(dir);
        GDir* gd = g_dir_open(d, 0, NULL);
        const gchar* n;
        GPtrArray* files = g_ptr_array_new_with_free_func(g_free);
        while (gd != NULL && (n = g_dir_read_name(gd)) != NULL) g_ptr_array_add(files, g_strdup(n));
        if (gd != NULL) g_dir_close(gd);
        g_ptr_array_sort(files, cmp_str);
        if (files->len > 0) {
            gchar* victim = g_build_filename(d, g_ptr_array_index(files, gtk_side_pick((gint)files->len)), NULL);
            if (g_str_has_suffix(victim, "/e")) {
                /* the empty folder stays empty */
            } else if (g_file_test(victim, G_FILE_TEST_IS_DIR)) {
                gchar* sub = g_build_filename(victim, "keep", NULL);
                g_file_set_contents(sub, "", 0, NULL); /* a folder gets a file instead */
                g_free(sub);
            } else {
                g_unlink(victim);
            }
            g_free(victim);
        }
        g_ptr_array_unref(files);
        g_free(d);
    } else if (k == 3) { /* many files at once: the level rebuilt */
        for (gint i = 0; i < 70; i++) {
            gchar* m = g_strdup_printf("w/many/m%02d", i);
            write_file(m, "", 0);
            g_free(m);
        }
    } else if (k == 4) { /* a folder made with files */
        gchar* f = g_strdup_printf("w/made/%s", name);
        write_file(f, "", 0);
        g_free(f);
    } else if (k == 5) { /* a folder removed with what is in it */
        gchar* p = at(gtk_side_pick(2) ? "w/many" : "w/made");
        gtk_side_remove_tree(p);
        g_free(p);
    } else if (k == 7) { /* a tracked file in a subfolder changed or back: its badges */
        gchar* f = at("repo/src/lib.c");
        gchar* text = NULL;
        g_file_get_contents(f, &text, NULL, NULL);
        gboolean was = g_strcmp0(text, "int lib;\n") == 0;
        g_file_set_contents(f, was ? "int lib2;\n" : "int lib;\n", -1, NULL);
        g_free(text);
        g_free(f);
    } else if (k == 8) { /* everything staged: the statuses change, not the files */
        gchar* repo = at("repo");
        gchar* git = g_find_program_in_path("git");
        const gchar* add[] = {git, "add", "-A", NULL};
        if (git != NULL) {
            g_spawn_sync(repo, (gchar**)add, NULL, G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL,
                         NULL, NULL, NULL, NULL);
        }
        g_free(git);
        g_free(repo);
    } else if (k == 9) { /* README staged or nothing staged: the counts change, not the badges */
        gchar* repo = at("repo");
        gchar* git = g_find_program_in_path("git");
        gboolean add = gtk_side_pick(2);
        const gchar* stage[] = {git, "add", "README", NULL};
        const gchar* reset[] = {git, "reset", "-q", NULL};
        g_string_append(r, add ? " staged" : " unstaged");
        if (git != NULL) {
            g_spawn_sync(repo, (gchar**)(add ? stage : reset), NULL, G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL,
                         NULL, NULL, NULL, NULL, NULL, NULL);
        }
        g_free(git);
        g_free(repo);
    } else if (k == 10 && app->base_dir != NULL && g_str_has_prefix(app->base_dir, home)) {
        /* many files made or removed in the folder shown: its rows made again */
        gboolean made = FALSE;
        for (gint i = 0; i < 70; i++) {
            gchar* f = g_strdup_printf("%s/big%02d", app->base_dir, i);
            if (g_file_test(f, G_FILE_TEST_EXISTS)) {
                g_unlink(f);
            } else {
                g_file_set_contents(f, "", 0, NULL);
                made = TRUE;
            }
            g_free(f);
        }
        g_string_append(r, made ? " big made" : " big removed");
    } else { /* renamed: the order changes */
        gchar* a = at("w/f.txt");
        gchar* b = at("w/zz.txt");
        if (g_rename(a, b) != 0) g_rename(b, a);
        g_free(a);
        g_free(b);
    }
    g_free(rel);
    g_free(name);
}

/* A change on disk in the folders shown */
static void change_disk(GString* r) {
    do_change(r, gtk_side_pick(12));
}

/* ---- the state ------------------------------------------------------------- */

/* The rows of the last record (referenced): a row still there is marked
 * "=" (kept by a merge, not made again) */
static GHashTable* seen_rows;
static GHashTable* now_rows;

static void dump_rows(ExplorerRow* row, gint depth, GString* s) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        gchar* p = masked(c->path);
        gboolean expanded = explorer_tree_is_expanded(app->tree, c);
        g_string_append_printf(s, "\n%*s%s '%s' '%s' %s [%s] %s %s loaded %d%s%s", depth * 2, "", c->type, c->name,
                               c->label, p, c->badge != NULL ? c->badge : "", c->glyph != NULL ? c->glyph : "-",
                               c->icon_name != NULL ? c->icon_name : "-", c->loaded, c->children != NULL ? " c" : "",
                               expanded ? " +" : "");
        if (seen_rows != NULL && g_hash_table_contains(seen_rows, c)) g_string_append(s, " =");
        if (now_rows != NULL) g_hash_table_add(now_rows, g_object_ref(c));
        g_free(p);
        dump_rows(c, depth + 1, s); /* a collapsed row's children too: dropped or kept */
    }
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    gchar* b = masked(app->base_dir);
    ExplorerRow* sel = tree_nav_selected(app);
    gchar* sp = masked(sel != NULL ? sel->path : NULL);
    g_string_append_printf(s, "base %s view %d hidden %d sort %d pending %d dirty %d selected %s '%s'", b,
                           app->sidebar_view, app->show_hidden, app->sort_mode, app->dir_scan_pending, app->file_dirty,
                           sel != NULL ? sel->name : "-", sp);
    g_free(b);
    g_free(sp);
    GPtrArray* keys = g_ptr_array_new();
    GHashTableIter it;
    gpointer k;
    g_hash_table_iter_init(&it, app->expanded_paths);
    while (g_hash_table_iter_next(&it, &k, NULL)) g_ptr_array_add(keys, k);
    g_ptr_array_sort(keys, cmp_str);
    g_string_append(s, "\nexpanded:");
    for (guint i = 0; i < keys->len; i++) {
        gchar* m = masked(g_ptr_array_index(keys, i));
        g_string_append_printf(s, " %s", m);
        g_free(m);
    }
    g_ptr_array_unref(keys);
    GtkTextIter a, z;
    gtk_text_buffer_get_bounds(app->buffer, &a, &z);
    gchar* text = gtk_text_buffer_get_text(app->buffer, &a, &z, FALSE);
    g_string_append_printf(s, "\npage %d stack %s buffer '%s' wrap %d viewer %d left %d",
                           gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)),
                           gtk_stack_get_visible_child_name(GTK_STACK(app->preview_stack)), text,
                           gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(app->text_view)),
                           gtk_widget_get_visible(app->viewer_box), gtk_widget_get_visible(app->left_vbox));
    g_free(text);
    for (gint i = 0; i < 2; i++) {
        gchar* m = masked(app->workspaces[i].selected_path);
        g_string_append_printf(s, " ws%d %s", i, m);
        g_free(m);
    }
    gchar* n = masked(app_notice_get(app, NULL, NULL));
    g_string_append_printf(s, "\nnotice %s", n);
    g_free(n);
    now_rows = g_hash_table_new_full(NULL, NULL, g_object_unref, NULL);
    dump_rows(explorer_tree_get_root(app->tree), 0, s);
    if (data != NULL) { /* a record: these rows the next one's "seen" */
        if (seen_rows != NULL) g_hash_table_unref(seen_rows);
        seen_rows = now_rows;
    } else {
        g_hash_table_unref(now_rows);
    }
    now_rows = NULL;
    return g_string_free(s, FALSE);
}

/* What is on disk under rel, sorted ("name/" for a folder) */
static void dump_disk(const gchar* rel, GString* s) {
    gchar* d = at(rel);
    GDir* gd = g_dir_open(d, 0, NULL);
    g_free(d);
    if (gd == NULL) return;
    GPtrArray* names_in = g_ptr_array_new_with_free_func(g_free);
    const gchar* n;
    while ((n = g_dir_read_name(gd)) != NULL) {
        if (strcmp(n, ".git") != 0) g_ptr_array_add(names_in, g_strdup(n));
    }
    g_dir_close(gd);
    g_ptr_array_sort(names_in, cmp_str);
    for (guint i = 0; i < names_in->len; i++) {
        gchar* r = g_build_filename(rel, g_ptr_array_index(names_in, i), NULL);
        gchar* full = at(r);
        gboolean dir = g_file_test(full, G_FILE_TEST_IS_DIR);
        g_string_append_printf(s, " %s%s", r, dir ? "/" : "");
        if (dir) dump_disk(r, s);
        g_free(full);
        g_free(r);
    }
    g_ptr_array_unref(names_in);
}

/* Every entry under rel given a date of its own, the same on both sides
 * (sorted by date, the listing does not depend on when each side ran) */
static void fix_dates(const gchar* rel, gint64* t) {
    gchar* d = at(rel);
    GDir* gd = g_dir_open(d, 0, NULL);
    if (gd != NULL) {
        GPtrArray* in = g_ptr_array_new_with_free_func(g_free);
        const gchar* n;
        while ((n = g_dir_read_name(gd)) != NULL) g_ptr_array_add(in, g_strdup(n));
        g_dir_close(gd);
        g_ptr_array_sort(in, cmp_str);
        for (guint i = 0; i < in->len; i++) {
            gchar* r = g_build_filename(rel, g_ptr_array_index(in, i), NULL);
            if (strcmp(g_ptr_array_index(in, i), ".git") != 0) fix_dates(r, t);
            g_free(r);
        }
        g_ptr_array_unref(in);
    }
    struct utimbuf times = {(time_t)*t, (time_t)*t};
    utime(d, &times);
    *t += 61;
    g_free(d);
}

/* ---- the dialogs ------------------------------------------------------------ */

static GtkWidget* find_dialog(void) {
    GtkWidget* stack[256];
    gint n = 0;
    stack[n++] = gtk_window_get_child(GTK_WINDOW(win));
    GtkWidget* found = NULL;
    while (n > 0) {
        GtkWidget* w = stack[--n];
        if (w == NULL) continue;
        if (APP_IS_DIALOG(w) && gtk_widget_get_visible(w)) found = w;
        for (GtkWidget* c = gtk_widget_get_last_child(w); c != NULL && n < 256; c = gtk_widget_get_prev_sibling(c)) {
            stack[n++] = c;
        }
    }
    return found;
}

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gchar* dump = widget_dump(dialog);
    gchar* m = masked(dump);
    g_string_append_printf(events, "\n[dialog\n%s]", m);
    g_free(m);
    g_free(dump);
    GtkWidget* entry = find_type(dialog, GTK_TYPE_ENTRY);
    if (entry != NULL && answer == 0) {
        gchar* name = g_strdup_printf("new%u", names++);
        gtk_editable_set_text(GTK_EDITABLE(entry), name);
        g_free(name);
    }
    g_string_append_printf(events, "\nanswer %d", answer);
    app_dialog_response(APP_DIALOG(dialog), answer == 1 ? APP_RESPONSE_CANCEL : APP_RESPONSE_OK);
    answer = 1; /* an error dialog after it: closed */
    return G_SOURCE_CONTINUE;
}

/* ---- the run ----------------------------------------------------------------- */

static ExplorerRow* some_row(void) {
    GPtrArray* rows = g_ptr_array_new();
    GPtrArray* todo = g_ptr_array_new();
    g_ptr_array_add(todo, explorer_tree_get_root(app->tree));
    while (todo->len > 0) {
        ExplorerRow* r = g_ptr_array_steal_index(todo, todo->len - 1);
        for (guint i = 0; i < explorer_row_n_children(r); i++) {
            ExplorerRow* c = explorer_row_child(r, i);
            g_ptr_array_add(rows, c);
            if (explorer_tree_is_expanded(app->tree, c)) g_ptr_array_add(todo, c);
        }
    }
    ExplorerRow* row = rows->len > 0 ? g_ptr_array_index(rows, gtk_side_pick((gint)rows->len)) : NULL;
    g_ptr_array_unref(rows);
    g_ptr_array_unref(todo);
    return row;
}

static void select_some(GString* r);

/* GTK's "snapshot symbolic icon using mask" debug lines: as many as the
 * icons drawn, which depends on the frames */
static void drop_icon_logs(void) {
    static const gchar LINE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at_line;
    while ((at_line = strstr(gtk_side_log->str, LINE)) != NULL) {
        g_string_erase(gtk_side_log, at_line - gtk_side_log->str, strlen(LINE));
    }
}

/* A file row (else any) of the files view: the activations */
static void select_file(GString* r) {
    static const gchar* const FILES[] = {"w/movie.mp4", "w/pic.png", "w/z.zip", "w/f.txt", "w/a/a2.c"};
    gchar* p = at(GTK_SIDE_SOME(FILES));
    g_string_append_printf(r, " select file");
    if (!select_by_path(app, p)) select_some(r);
    g_free(p);
}

static void select_some(GString* r) {
    ExplorerRow* row = some_row();
    g_string_append_printf(r, " select %s", row != NULL ? row->name : "-");
    if (row != NULL) select_row(app, row);
}

/* A git scan overtaken (in the repository): asked again once it has read
 * the repository, the folder shown changed, or the view left meanwhile */
static void git_overtaken(GString* r) {
    gchar* repo = at("repo");
    if (app->sidebar_view != SIDEBAR_VIEW_FILES || !g_str_has_prefix(app->base_dir, repo)) {
        CALL(reload_directory)(app, repo);
        gtk_side_settle_for(win, 1500);
    }
    gint v = gtk_side_pick(3);
    g_string_append_printf(r, " git overtaken %d", v);
    if (v == 0) {
        if (gtk_side_pick(2)) do_change(r, 7); /* the badges shown then out of date */
        CALL(refresh_git_status_in_place)(app);
        g_usleep(300000); /* read: its result waits for the main loop */
        do_change(r, 7 + gtk_side_pick(3));
        CALL(refresh_git_status_in_place)(app);
    } else if (v == 1) {
        do_change(r, 7 + gtk_side_pick(3));
        CALL(refresh_git_status_in_place)(app);
        g_usleep(300000);
        gchar* src = at("repo/src");
        gboolean populate = gtk_side_pick(2);
        /* listed at once: out of the repository (its badges then wrong) */
        gchar* to = populate ? at("w") : g_strdup(g_strcmp0(app->base_dir, repo) == 0 ? src : repo);
        if (!populate) {
            CALL(reload_directory)(app, to);
        } else { /* listed at once (as at start-up): the scan running not cancelled */
            g_string_append(r, " populated");
            g_free(app->base_dir);
            app->base_dir = g_strdup(to);
            CALL(populate_tree)(app, to, app->show_hidden, app->sort_mode);
        }
        g_free(to);
        g_free(src);
    } else {
        do_change(r, 7 + gtk_side_pick(3));
        CALL(refresh_git_status_in_place)(app);
        g_usleep(300000);
        CALL(toggle_bookmarks_view)(app);
        CALL(refresh_git_status_in_place)(app);
        CALL(toggle_bookmarks_view)(app);
    }
    g_free(repo);
}

/* The files view shown, its hidden entries not */
static void files_view(void) {
    if (app->sidebar_view != SIDEBAR_VIEW_FILES) {
        CALL(go_to_parent_directory)(app);
        gtk_side_settle_for(win, 1500);
    }
    if (app->show_hidden) {
        CALL(toggle_hidden_files)(app);
        gtk_side_settle_for(win, 1500);
    }
}

static void show_dir(const gchar* rel) {
    files_view();
    gchar* d = at(rel);
    CALL(reload_directory)(app, d);
    gtk_side_settle_for(win, 1500);
    g_free(d);
}

static ExplorerRow* row_of(const gchar* rel) {
    gchar* p = at(rel);
    ExplorerRow* found = NULL;
    GPtrArray* todo = g_ptr_array_new();
    g_ptr_array_add(todo, explorer_tree_get_root(app->tree));
    while (todo->len > 0 && found == NULL) {
        ExplorerRow* r = g_ptr_array_steal_index(todo, todo->len - 1);
        for (guint i = 0; i < explorer_row_n_children(r); i++) {
            ExplorerRow* c = explorer_row_child(r, i);
            if (g_strcmp0(c->path, p) == 0) found = c;
            g_ptr_array_add(todo, c);
        }
    }
    g_ptr_array_unref(todo);
    g_free(p);
    return found;
}

/* A scenario of its own, each for a case the random steps seldom make */
static void scenario(GString* r) {
    gint k = gtk_side_pick(13);
    g_string_append_printf(r, " scenario %d", k);
    if (k == 0) { /* an empty folder at the top: no "(empty)" row there */
        show_dir("w/e");
    } else if (k == 1) { /* many changes at once: the level made again, its rows new */
        show_dir("w");
        ExplorerRow* a = row_of("w/a");
        if (a != NULL) g_object_ref(a);
        do_change(r, 10);
        CALL(refresh_listing)(app);
        gtk_side_settle_for(win, 1500);
        g_string_append_printf(r, " row a %s", a == NULL ? "-" : row_of("w/a") == a ? "kept" : "made again");
        if (a != NULL) g_object_unref(a);
    } else if (k == 2) { /* the upstream or the commits ahead change: the counts, not the badges */
        show_dir("repo");
        gchar* repo = at("repo");
        gchar* git = g_find_program_in_path("git");
        gint what = gtk_side_pick(3);
        g_string_append_printf(r, " upstream %d", what);
        const gchar* up[] = {git, "branch", "-f", "up", "HEAD", NULL};
        const gchar* track[] = {git, "branch", "-u", "up", NULL};
        const gchar* untrack[] = {git, "branch", "--unset-upstream", NULL};
        const gchar* commit[] = {git, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "e", NULL};
        gchar** env = g_get_environ();
        env = g_environ_setenv(env, "GIT_AUTHOR_DATE", "2020-01-01T00:00:00Z", TRUE);
        env = g_environ_setenv(env, "GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z", TRUE);
        const gchar** run[] = {what == 0 ? up : what == 1 ? untrack : commit, what == 0 ? track : NULL};
        for (guint i = 0; git != NULL && i < G_N_ELEMENTS(run) && run[i] != NULL; i++) {
            g_spawn_sync(repo, (gchar**)run[i], env, G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL,
                         NULL, NULL, NULL, NULL);
        }
        g_strfreev(env);
        CALL(refresh_git_status_in_place)(app);
        g_free(git);
        g_free(repo);
    } else if (k == 3) { /* a level read twice, the folder changed between: the first read kept */
        show_dir("w");
        ExplorerRow* a = row_of("w/a");
        if (a != NULL) {
            explorer_tree_set_expanded(app->tree, a, FALSE);
            gtk_side_settle_for(win, 1500);
            explorer_tree_set_expanded(app->tree, a, TRUE);
            g_usleep(200000); /* read: its result waits for the main loop */
            gchar* name = g_strdup_printf("w/a/late%u.txt", names++);
            write_file(name, "", 0);
            g_free(name);
            explorer_tree_set_expanded(app->tree, a, FALSE);
            if (gtk_side_pick(2)) explorer_tree_set_expanded(app->tree, a, TRUE);
            else g_string_append(r, " left collapsed");
        }
    } else if (k == 4) { /* a row toggled during a workspace switch: no layout change */
        show_dir("w");
        ExplorerRow* a = row_of("w/a");
        app->switching_ws = TRUE;
        if (a != NULL) explorer_tree_toggle_expanded(app->tree, a);
        app->switching_ws = FALSE;
    } else if (k == 5) { /* the entry selected revealed, the folder changed: selected again */
        show_dir("w");
        ExplorerRow* f = row_of("w/pic.png");
        if (f != NULL) {
            select_row(app, f);
            gchar* name = g_strdup_printf("w/n%u.txt", names++);
            write_file(name, "", 0);
            g_free(name);
            gchar* path = g_strdup(f->path);
            CALL(reveal_path_in_tree)(app, path);
            g_free(path);
        }
    } else if (k == 6) { /* back to a folder, not the parent, with nothing selected there */
        gchar* d = g_strdup_printf("w/h%u", names++); /* never left with a selection */
        gchar* inner = g_strdup_printf("%s/a1/b/f", d);
        gchar* other = g_strdup_printf("%s/b/f", d);
        write_file(inner, "", 0);
        write_file(other, "", 0);
        show_dir(d);
        explorer_tree_unselect_all(app->tree);
        gchar* to = g_strdup_printf("%s/a1/b", d);
        gchar* full = at(to);
        CALL(reload_directory)(app, full);
        gtk_side_settle_for(win, 1500);
        CALL(go_back_directory)(app);
        g_free(full);
        g_free(to);
        g_free(other);
        g_free(inner);
        g_free(d);
    } else if (k == 7) { /* a view shown and left: the first row selected (not for the bookmarks) */
        files_view();
        CALL(toggle_remote_view)(app);
        gtk_side_settle_for(win, 1500);
        CALL(toggle_remote_view)(app);
    } else if (k == 8) { /* a folder collapsed with an expanded folder in it: both forgotten */
        show_dir("w");
        ExplorerRow* a = row_of("w/a");
        if (a != NULL) {
            explorer_tree_set_expanded(app->tree, a, TRUE);
            gtk_side_settle_for(win, 1500);
            ExplorerRow* sub = row_of("w/a/sub");
            if (sub != NULL) explorer_tree_set_expanded(app->tree, sub, TRUE);
            gtk_side_settle_for(win, 1500);
            explorer_tree_set_expanded(app->tree, a, FALSE);
        }
    } else if (k == 9) { /* a workspace switch reading its folder: the preview refreshed */
        files_view();
        app->switching_ws = TRUE;
        gchar* d = at(gtk_side_pick(2) ? "w/a" : "w");
        CALL(reload_directory)(app, d);
        g_free(d);
        app->switching_ws = FALSE;
    } else { /* git scans overtaken */
        git_overtaken(r);
    }
}

static void step(GString* r, gint what) {
    gchar* p = NULL;
    switch (what) {
    case 0:
        p = gtk_side_pick(6) == 0 ? at("w/e") : some_path(); /* w/e: always empty */
        note("reload", p);
        CALL(reload_directory)(app, p);
        break;
    case 1:
        p = some_path();
        note("navigate", p);
        CALL(navigate_to_path)(gtk_side_pick(15) == 0 ? NULL : app, p);
        break;
    case 2:
        /* Not above the side's HOME (the other side's folders are there) */
        if (app->sidebar_view != SIDEBAR_VIEW_FILES || g_strcmp0(app->base_dir, home) != 0) {
            CALL(go_to_parent_directory)(app);
        } else {
            g_string_append(r, " at the top");
        }
        break;
    case 3: {
        gint k = gtk_side_pick(3);
        g_string_append_printf(r, " history %d", k);
        if (k == 0 && gtk_side_pick(2) == 0 && app->sidebar_view == SIDEBAR_VIEW_FILES) {
            /* into a subfolder with nothing selected, then back: that subfolder selected */
            ExplorerRow* sub = NULL;
            ExplorerRow* top = explorer_tree_get_root(app->tree);
            for (guint i = 0; i < explorer_row_n_children(top) && sub == NULL; i++) {
                ExplorerRow* c = explorer_row_child(top, i);
                if (explorer_row_is(c, "dir") && strcmp(c->name, ".") != 0) sub = c;
            }
            if (sub != NULL) {
                gchar* d = g_strdup(sub->path);
                g_string_append_printf(r, " into %s unselected", sub->name);
                explorer_tree_unselect_all(app->tree);
                CALL(reload_directory)(app, d);
                gtk_side_settle_for(win, 1500);
                g_free(d);
            }
            CALL(go_back_directory)(app);
        } else if (k == 0) CALL(go_back_directory)(app);
        else if (k == 1) CALL(go_forward_directory)(app);
        else CALL(go_history_directory)(app, gtk_side_pick(2), (guint)gtk_side_pick(4));
        break;
    }
    case 4: {
        ExplorerRow* sel = tree_nav_selected(app);
        gint k = gtk_side_pick(4);
        if (k == 0 && sel != NULL && sel->path[0] != '\0') p = g_strdup(sel->path); /* the row selected */
        else if (k == 1) p = at("w/a/sub/deep/d.txt");     /* deep: its folders expanded */
        else p = some_path();
        note("reveal", p);
        CALL(reveal_path_in_tree)(gtk_side_pick(15) == 0 ? NULL : app, p);
        break;
    }
    case 5:
        if (gtk_side_pick(2)) {
            CALL(refresh_listing)(app);
        } else {
            p = some_path();
            note("refresh_with", p);
            CALL(refresh_listing_with_path)(app, p);
        }
        break;
    case 6:
    case 7:
        change_disk(r);
        if (gtk_side_pick(3) == 0) CALL(refresh_listing)(app);
        else CALL(check_listing)(gtk_side_pick(15) == 0 ? NULL : app);
        break;
    case 8:
        p = some_path();
        note("populate", p);
        if (p != NULL) CALL(populate_tree)(app, p, gtk_side_pick(2), gtk_side_pick(4));
        break;
    case 9:
        if (gtk_side_pick(2)) CALL(toggle_hidden_files)(app);
        else CALL(cycle_sort_mode)(app);
        break;
    case 10: {
        gint k = gtk_side_pick(4);
        g_string_append_printf(r, " view %d", k);
        AppData* a = gtk_side_pick(15) == 0 ? NULL : app;
        if (k == 0) CALL(toggle_bookmarks_view)(a);
        else if (k == 1) CALL(toggle_notes_view)(a);
        else if (k == 2) CALL(toggle_remote_view)(a);
        else CALL(toggle_games_view)(a);
        break;
    }
    case 11:
        g_string_append_printf(r, " any %d", CALL(files_any_expanded)(gtk_side_pick(15) == 0 ? NULL : app));
        CALL(toggle_collapse_expand_files)(gtk_side_pick(15) == 0 ? NULL : app);
        break;
    case 12:
    case 13: {
        /* A row expanded or collapsed (its level read meanwhile: the parent
         * collapsed at times) */
        ExplorerRow* row = some_row();
        gboolean on = gtk_side_pick(3) != 0;
        g_string_append_printf(r, " expand %s %d", row != NULL ? row->name : "-", on);
        if (row != NULL && gtk_side_pick(4) == 0) { /* while the listing is read again */
            g_string_append(r, " refreshing");
            CALL(refresh_listing)(app);
        }
        if (row != NULL) {
            explorer_tree_set_expanded(app->tree, row, on);
            if (on && gtk_side_pick(4) == 0) { /* collapsed again before its level is read */
                explorer_tree_set_expanded(app->tree, row, FALSE);
                g_string_append(r, " collapsed again");
                if (gtk_side_pick(2)) {
                    explorer_tree_set_expanded(app->tree, row, TRUE);
                    g_string_append(r, " and expanded");
                }
            }
            if (on && row->parent != NULL && !row->parent->is_root && gtk_side_pick(4) == 0) {
                explorer_tree_set_expanded(app->tree, row->parent, FALSE);
                g_string_append(r, " parent collapsed");
            }
        }
        break;
    }
    case 14:
    case 15: {
        if (gtk_side_pick(2)) select_some(r);
        else select_file(r);
        g_free(preview_path);
        gint pk = gtk_side_pick(3);
        ExplorerRow* sel = tree_nav_selected(app);
        preview_path = pk == 0 ? NULL : pk == 1 && sel != NULL ? g_strdup(sel->path) : at(GTK_SIDE_SOME(PATHS));
        preview_kind = gtk_side_pick(3) == 0 ? 6 : gtk_side_pick(2) ? 4 : 0;
        gchar* m = masked(preview_path);
        g_string_append_printf(r, " preview %s %d", m, preview_kind);
        g_free(m);
        gtk_widget_set_visible(app->viewer_box, gtk_side_pick(2));
        if (gtk_side_pick(3) == 0) {
            ExplorerRow* row = some_row();
            g_string_append_printf(r, " double %s", row != NULL ? row->name : "-");
            if (row != NULL) g_signal_emit_by_name(app->tree, "row-activated", row);
        } else {
            CALL(activate_selected_entry)(app);
        }
        break;
    }
    case 16: {
        select_some(r);
        gint k = gtk_side_pick(5);
        answer = gtk_side_pick(3);
        g_string_append_printf(r, " action %d answer %d", k, answer);
        guint t = g_timeout_add(20, drive, NULL);
        if (k == 0) CALL(create_new_file_in_tree)(app);
        else if (k == 1) CALL(create_new_folder_in_tree)(app);
        else if (k == 2) CALL(rename_selected_in_tree)(app);
        else if (k == 3) CALL(trash_selected_in_tree)(app);
        else CALL(undo_last_file_move)(app);
        g_source_remove(t);
        break;
    }
    case 17: {
        gint k = gtk_side_pick(5);
        g_string_append_printf(r, " cancel %d", k);
        if (k == 0) CALL(cancel_listing_scans)(app);
        else if (k == 1) CALL(cancel_git_status_scan)(app);
        else if (k == 2) CALL(refresh_git_status_in_place)(gtk_side_pick(10) == 0 ? NULL : app);
        else if (k == 3) git_overtaken(r);
        else { /* asked again while it runs, the repository changed meanwhile */
            CALL(refresh_git_status_in_place)(app);
            change_disk(r);
            CALL(refresh_git_status_in_place)(app);
        }
        break;
    }
    case 19:
    case 20:
    case 21:
    case 22:
    case 23:
    case 24:
        scenario(r);
        break;
    default: {
        /* A workspace switch, a workspace out of range, the expanded
         * folders put back by hand */
        gint k = gtk_side_pick(3);
        g_string_append_printf(r, " workspace %d", k);
        if (k == 0) {
            app->switching_ws = TRUE;
            if (gtk_side_pick(3) == 0) { /* a row toggled meanwhile: no layout change */
                ExplorerRow* row = some_row();
                g_string_append_printf(r, " toggle %s", row != NULL ? row->name : "-");
                if (row != NULL) explorer_tree_toggle_expanded(app->tree, row);
            }
            p = some_path();
            note("switch reload", p);
            CALL(reload_directory)(app, p);
            CALL(check_listing)(app);
            app->switching_ws = FALSE;
        } else if (k == 1) {
            app->current_ws = gtk_side_pick(2) ? 5 : -1;
            p = some_path();
            CALL(reload_directory)(app, p);
            app->current_ws = 0;
        } else {
            gchar* d = at("w/a");
            g_hash_table_add(app->expanded_paths, g_strdup(d));
            g_free(d);
            CALL(reexpand_paths_recursive)(app, explorer_tree_get_root(app->tree));
        }
        break;
    }
    }
    g_free(p);
}

static void record_fixed(const gchar* what) {
    gtk_side_settle_for(win, 1500);
    gchar* s = state(app);
    gchar* r = g_strdup_printf("%s\n%s", what, s);
    drop_icon_logs();
    gtk_side_record("fixed", r);
    g_free(r);
    g_free(s);
}

/* Cases made whatever the seed: an empty folder and an unreadable one
 * shown at the top, the unreadable one expanded below its parent, the
 * hidden entries shown (the "." row among them) */
static void fixed_cases(void) {
    static const gchar* const SHOWN[] = {"w/e", "w/locked", "w"};
    for (guint i = 0; i < G_N_ELEMENTS(SHOWN); i++) {
        show_dir(SHOWN[i]);
        record_fixed(SHOWN[i]);
    }
    ExplorerRow* locked = row_of("w/locked");
    if (locked != NULL) explorer_tree_set_expanded(app->tree, locked, TRUE);
    record_fixed("locked expanded");
    CALL(toggle_hidden_files)(app);
    record_fixed("hidden");
    CALL(toggle_hidden_files)(app);
    record_fixed("not hidden");
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    events = g_string_new(NULL);
    make_tree();
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->num_workspaces = 2;
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    app->selection_changed_id = g_signal_connect(app->tree, "selection-changed", G_CALLBACK(on_selection), NULL);
    g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_toggled), app);
    g_signal_connect(app->tree, "row-activated", G_CALLBACK(on_activated), app);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    app->preview_stack = gtk_stack_new();
    gtk_stack_add_named(GTK_STACK(app->preview_stack), app->text_view, "text");
    gtk_stack_add_named(GTK_STACK(app->preview_stack), gtk_label_new("image"), "image");
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->preview_stack, gtk_label_new("Preview"));
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("x"), gtk_label_new("Tab"));
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("y"), gtk_label_new("Tab 2"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
    gtk_box_append(GTK_BOX(app->left_vbox), scroll);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->left_vbox);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 700, 500);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    gtk_side_set_state(state, NULL);
    gchar* w = at("w");
    CALL(populate_tree)(app, w, FALSE, 0);
    app->base_dir = g_strdup(w);
    g_free(w);
    gtk_side_settle_for(win, 1500);
    gchar* s = state(app);
    drop_icon_logs();
    gtk_side_record("init", s);
    g_free(s);
    fixed_cases();
    for (guint round = 0; round < rounds; round++) {
        gint steps = 3 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            GString* r = g_string_new(NULL);
            g_string_truncate(events, 0);
            if (gtk_side_pick(8) == 0) gtk_widget_set_visible(app->left_vbox, FALSE);
            gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), gtk_side_pick(3));
            app->editor_dedicated = gtk_side_pick(6) == 0;
            if (gtk_side_pick(3) == 0 && app->workspaces[0].selected_path == NULL) {
                app->workspaces[0].selected_path = g_strdup("seen"); /* reload_directory() forgets it */
            }
            gint64 t = 1577836800; /* 2020-01-01 */
            fix_dates("w", &t);
            fix_dates("repo", &t);
            gint what = gtk_side_pick(25); /* 19 to 24: a scenario */
            g_string_append_printf(r, "round %u step %d:", round, what);
            step(r, what);
            gtk_side_settle_for(win, 1500);
            s = state(app);
            g_string_append_printf(r, "\nevents %s\n%s\ndisk:", events->str, s);
            dump_disk("w", r);
            dump_disk("repo", r);
            g_free(s);
            drop_icon_logs();
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
            gtk_widget_set_visible(app->left_vbox, TRUE);
        }
    }
    CALL(cancel_listing_scans)(app);
    gtk_side_wait(win, 100);
    gchar* locked = at("w/locked");
    g_chmod(locked, 0700);
    g_free(locked);
    gtk_window_destroy(GTK_WINDOW(win));
    gtk_side_wait(NULL, 0);
}

int main(int argc, char** argv) {
    /* Each side its own HOME, data (the trash) and configuration (both
     * sides run at once), emptied at its start (a run again one side after
     * the other finds the first run's) */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gchar* chmod_argv[] = {"chmod", "-R", "u+rwx", own, NULL};
        g_spawn_sync(NULL, chmod_argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL,
                     NULL, NULL);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    g_setenv("GTK_SIDE_STABLE", "6", FALSE);
    g_setenv("GTK_SIDE_MIN_US", "400000", FALSE); /* fs_watch's debounce (150 ms) and its monitors' delays */
    return gtk_side_main(argc, argv, "file_list", run);
}

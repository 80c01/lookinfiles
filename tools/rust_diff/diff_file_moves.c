/* Differential test of file_moves (tools/rust_difftest.sh
 * src/explorer/file_moves.c), on the frame of gtk_side.h (each side its own
 * HOME, trash and runtime folder). vfs, trash_restore and app_events are
 * Rust on both sides.
 *
 * Each side has a local tree (<home>/w) and a "remote" one, mounted with
 * vfs_mount() at /virtual/r, this program being the ssh it runs (SFTP
 * served from <home>/rmt, tests/sftp_test_server.h). Each round: both
 * trees made again (files, folders, some names missing) and the working
 * folder emptied (<home>/cwd, for relative paths), an AppData with editor
 * tabs on paths in and around them (the same path, below it, a
 * prefix of a name, a '\\' after it), expanded folders (or no table) and
 * base_dir. Random steps: renames (local, remote, from one to the other,
 * to an existing name, from a missing one, into a missing folder; a broken
 * link among the names), trashes
 * (local, missing, remote), remote deletes (remote, missing, local),
 * exists(), can_undo() (NULL too), a path removed by the harness (an undo
 * can then fail) and undo (NULL too, twice in a row).
 * editor_tab_label_update() and editor_watch_retarget() are replaced
 * (-Wl,--wrap): their calls are recorded. Compared after each step: the
 * return values, the error (domain, code, message), the notice (text,
 * undo, serial), the tabs (path, name), the expanded folders, both trees
 * and the working folder on disk, the calls; the side's HOME masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h), with
 * EXTRA_LDFLAGS="-Wl,--wrap=editor_tab_label_update -Wl,--wrap=editor_watch_retarget" */
#include "explorer/file_moves.h"
#include "core/app_events.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "../../tests/sftp_test_server.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

gboolean c_file_moves_rename(AppData* app, const gchar* from, const gchar* to, GError** error);
gboolean c_file_moves_trash(AppData* app, const gchar* path, GError** error);
gboolean c_file_moves_delete_remote(AppData* app, const gchar* path, GError** error);
gboolean c_file_moves_exists(const gchar* path);
gboolean c_file_moves_can_undo(AppData* app);
gchar* c_file_moves_undo(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define HOST "filemoves-diff-host"
#define REMOTE "/virtual/r"

static const gchar* const NAMES[] = {"a", "b.txt", "dir", "dir/in.txt", "dir/sub", "dir/sub/deep", "c d", "été",
                                     "new", "dir2", "missing/x", "dirx", "a.bak", "lnk"};
static gchar* home;
static gchar* local_top;
static gchar* remote_real;
static GPtrArray* tab_bases; /* the paths the tabs were made on (before a suffix) */
static gchar* last_from;     /* the last move or trash done: its source... */
static gchar* last_to;       /* ...and target (NULL for a trash) */
static gchar* cwd_top; /* the working folder ("relative" paths), the side's own */
static GString* calls;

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

void __wrap_editor_tab_label_update(EditorTab* tab);
void __wrap_editor_tab_label_update(EditorTab* tab) {
    gchar* m = masked(tab->path);
    g_string_append_printf(calls, " label(%s %s)", m, tab->name);
    g_free(m);
}

void __wrap_editor_watch_retarget(EditorTab* tab);
void __wrap_editor_watch_retarget(EditorTab* tab) {
    gchar* m = masked(tab->path);
    g_string_append_printf(calls, " watch(%s)", m);
    g_free(m);
}

static void rm_tree(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    if (d != NULL) {
        const gchar* n;
        while ((n = g_dir_read_name(d)) != NULL) {
            gchar* p = g_build_filename(path, n, NULL);
            if (g_file_test(p, G_FILE_TEST_IS_DIR) && !g_file_test(p, G_FILE_TEST_IS_SYMLINK)) rm_tree(p);
            else g_remove(p);
            g_free(p);
        }
        g_dir_close(d);
    }
    g_remove(path);
}

static void make_tree(const gchar* top) {
    rm_tree(top);
    g_mkdir_with_parents(top, 0700);
    for (guint i = 0; i < G_N_ELEMENTS(NAMES); i++) {
        if (gtk_side_pick(3) == 0 || g_str_has_prefix(NAMES[i], "missing")) continue;
        gchar* p = g_build_filename(top, NAMES[i], NULL);
        if (strcmp(NAMES[i], "lnk") == 0) { /* a broken link */
            if (symlink("nowhere", p) != 0) g_error("symlink %s", p);
            g_free(p);
            continue;
        }
        gchar* dir = g_path_get_dirname(p);
        g_mkdir_with_parents(dir, 0700);
        if (g_str_has_prefix(NAMES[i], "dir") && strchr(NAMES[i], '.') == NULL) g_mkdir_with_parents(p, 0700);
        else g_file_set_contents(p, NAMES[i], -1, NULL);
        g_free(dir);
        g_free(p);
    }
}

static void list_tree(GString* r, const gchar* top, const gchar* rel) {
    gchar* path = g_build_filename(top, rel, NULL);
    GDir* d = g_dir_open(path, 0, NULL);
    if (d != NULL) {
        GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
        const gchar* n;
        while ((n = g_dir_read_name(d)) != NULL) g_ptr_array_add(names, g_strdup(n));
        g_dir_close(d);
        g_ptr_array_sort_values(names, (GCompareFunc)g_strcmp0);
        for (guint i = 0; i < names->len; i++) {
            gchar* sub = g_build_filename(rel, names->pdata[i], NULL);
            gchar* full = g_build_filename(top, sub, NULL);
            gboolean dir = g_file_test(full, G_FILE_TEST_IS_DIR);
            g_string_append_printf(r, " %s%s", sub, dir ? "/" : "");
            if (dir) list_tree(r, top, sub);
            g_free(full);
            g_free(sub);
        }
        g_ptr_array_unref(names);
    }
    g_free(path);
}

static gchar* some_path(void) {
    gint k = gtk_side_pick(12);
    const gchar* top = k < 7 ? local_top : k < 11 ? REMOTE : "/";
    if (k == 11) return g_strdup(gtk_side_pick(2) ? "/" : "relative");
    return g_build_filename(top, GTK_SIDE_SOME(NAMES), NULL);
}

static gchar* sibling(const gchar* path) {
    if (gtk_side_pick(4) == 0) return some_path();
    gchar* dir = g_path_get_dirname(path);
    gchar* to = g_build_filename(dir, GTK_SIDE_SOME(NAMES), NULL);
    g_free(dir);
    return to;
}

static void add_tabs(AppData* app) {
    gint n = gtk_side_pick(6);
    for (gint i = 0; i < n; i++) {
        EditorTab* tab = g_new0(EditorTab, 1);
        gint k = gtk_side_pick(8);
        if (k == 0) {
            tab->path = NULL;
        } else {
            gchar* p = gtk_side_pick(3) == 0 ? some_path()
                                             : g_build_filename(gtk_side_pick(2) ? local_top : REMOTE,
                                                                GTK_SIDE_SOME(NAMES), NULL);
            g_ptr_array_add(tab_bases, g_strdup(p));
            if (k == 1) tab->path = g_strconcat(p, "\\in", NULL);
            else if (k == 2) tab->path = g_strconcat(p, "x", NULL);
            else if (k == 3) tab->path = g_strconcat(p, "/below/f", NULL);
            else tab->path = g_strdup(p);
            g_free(p);
        }
        tab->name = g_strdup(gtk_side_pick(2) ? "old" : "");
        app->editors = g_list_append(app->editors, gtk_side_pick(10) == 0 ? NULL : tab);
    }
}

static void state(GString* r, AppData* app) {
    guint serial = 0;
    gboolean undo = FALSE;
    const gchar* notice = app_notice_get(app, &undo, &serial);
    gchar* m = masked(notice);
    g_string_append_printf(r, "\nnotice %s undo %d serial %u can %d calls%s", m, undo, serial,
                           CALL(file_moves_can_undo)(app), calls->str);
    g_free(m);
    g_string_truncate(calls, 0);
    g_string_append(r, "\ntabs:");
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* tab = l->data;
        if (tab == NULL) continue;
        m = masked(tab->path);
        g_string_append_printf(r, " [%s %s]", m, tab->name);
        g_free(m);
    }
    g_string_append(r, "\nexpanded:");
    if (app->expanded_paths != NULL) {
        GList* keys = g_list_sort(g_hash_table_get_keys(app->expanded_paths), (GCompareFunc)g_strcmp0);
        for (GList* l = keys; l != NULL; l = l->next) {
            m = masked(l->data);
            g_string_append_printf(r, " %s", m);
            g_free(m);
        }
        g_list_free(keys);
    } else {
        g_string_append(r, " (none)");
    }
    g_string_append(r, "\nlocal:");
    list_tree(r, local_top, "");
    g_string_append(r, "\nremote:");
    list_tree(r, remote_real, "");
    g_string_append(r, "\ncwd:");
    list_tree(r, cwd_top, "");
}

static void error_of(GString* r, gboolean ok, GError* err) {
    gchar* m = masked(err != NULL ? err->message : NULL);
    g_string_append_printf(r, " -> %d error %s %d %s", ok, err != NULL ? g_quark_to_string(err->domain) : "-",
                           err != NULL ? err->code : 0, m);
    g_free(m);
}

static void free_app(AppData* app) {
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* tab = l->data;
        if (tab == NULL) continue;
        g_free(tab->path);
        g_free(tab->name);
        g_free(tab);
    }
    g_list_free(app->editors);
    if (app->expanded_paths != NULL) g_hash_table_unref(app->expanded_paths);
    g_free(app->base_dir);
    /* app->file_undo is the module's own: left (a few bytes a round) */
    g_free(app);
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    calls = g_string_new(NULL);
    local_top = g_build_filename(home, "w", NULL);
    remote_real = g_build_filename(home, "rmt", NULL);
    cwd_top = g_build_filename(home, "cwd", NULL);
    tab_bases = g_ptr_array_new_with_free_func(g_free);
    for (guint round = 0; round < rounds; round++) {
        make_tree(local_top);
        make_tree(remote_real);
        rm_tree(cwd_top);
        g_ptr_array_set_size(tab_bases, 0);
        g_clear_pointer(&last_from, g_free);
        g_clear_pointer(&last_to, g_free);
        g_mkdir_with_parents(cwd_top, 0700);
        if (g_chdir(cwd_top) != 0) g_error("cannot enter %s", cwd_top);
        AppData* app = g_new0(AppData, 1);
        add_tabs(app);
        if (gtk_side_pick(5) != 0) {
            app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
            gint n = gtk_side_pick(5);
            for (gint i = 0; i < n; i++) g_hash_table_add(app->expanded_paths, some_path());
        }
        gint b = gtk_side_pick(4);
        app->base_dir = b == 0 ? NULL : b == 1 ? g_strdup(local_top) : b == 2 ? g_build_filename(local_top, "dir", NULL)
                                                                              : g_strdup(REMOTE);
        gint steps = 3 + gtk_side_pick(15);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(12);
            GString* r = g_string_new(NULL);
            g_string_append_printf(r, "round %u step %d:", round, what);
            GError* err = NULL;
            switch (what) {
            case 0:
            case 1:
            case 2:
            case 3: {
                gchar* from = tab_bases->len > 0 && gtk_side_pick(3) == 0
                                  ? g_strdup(g_ptr_array_index(tab_bases, gtk_side_pick((gint)tab_bases->len)))
                                  : some_path();
                gchar* to = sibling(from);
                if (gtk_side_pick(8) == 0) { /* a name never made, here or there */
                    g_free(to);
                    to = g_build_filename(gtk_side_pick(2) ? REMOTE : local_top, "fresh", NULL);
                }
                gchar* mf = masked(from);
                gchar* mt = masked(to);
                g_string_append_printf(r, " rename %s %s", mf, mt);
                gboolean ok = CALL(file_moves_rename)(app, from, to, gtk_side_pick(8) == 0 ? NULL : &err);
                error_of(r, ok, err);
                if (ok) {
                    g_free(last_from);
                    g_free(last_to);
                    last_from = g_strdup(from);
                    last_to = g_strdup(to);
                }
                g_free(mf);
                g_free(mt);
                g_free(from);
                g_free(to);
                break;
            }
            case 4:
            case 5: {
                gchar* p = gtk_side_pick(5) == 0 ? some_path() : g_build_filename(local_top, GTK_SIDE_SOME(NAMES), NULL);
                gchar* m = masked(p);
                g_string_append_printf(r, " trash %s", m);
                gboolean ok = CALL(file_moves_trash)(app, p, gtk_side_pick(8) == 0 ? NULL : &err);
                error_of(r, ok, err);
                if (ok) {
                    g_free(last_from);
                    g_free(last_to);
                    last_from = g_strdup(p);
                    last_to = NULL;
                }
                g_free(m);
                g_free(p);
                break;
            }
            case 6: {
                gchar* p = gtk_side_pick(4) == 0 ? some_path() : g_build_filename(REMOTE, GTK_SIDE_SOME(NAMES), NULL);
                gchar* m = masked(p);
                g_string_append_printf(r, " delete %s", m);
                gboolean ok = CALL(file_moves_delete_remote)(app, p, gtk_side_pick(8) == 0 ? NULL : &err);
                error_of(r, ok, err);
                g_free(m);
                g_free(p);
                break;
            }
            case 7: {
                gchar* p = some_path();
                gchar* m = masked(p);
                g_string_append_printf(r, " exists %s %d null %d", m, CALL(file_moves_exists)(p),
                                       CALL(file_moves_can_undo)(NULL));
                g_free(m);
                g_free(p);
                break;
            }
            case 8:
            case 9: { /* behind the module's back, mostly where the last move or
                       * trash went or came from: an undo can then fail */
                gint k = gtk_side_pick(5) % 3; /* the last move's target, its source, any */
                gchar* p;
                const gchar* last = k == 0 ? last_to : k == 1 ? last_from : NULL;
                if (last != NULL && g_str_has_prefix(last, REMOTE "/")) {
                    p = g_strconcat(remote_real, last + strlen(REMOTE), NULL); /* where the server keeps it */
                } else if (last != NULL) {
                    p = g_strdup(last);
                } else {
                    p = g_build_filename(gtk_side_pick(2) ? local_top : remote_real, GTK_SIDE_SOME(NAMES), NULL);
                }
                gchar* m = masked(p);
                if (k == 1) { /* made again: in the way */
                    g_string_append_printf(r, " make %s", m);
                    g_file_set_contents(p, "again", -1, NULL);
                } else {
                    g_string_append_printf(r, " remove %s", m);
                    rm_tree(p);
                }
                g_free(m);
                g_free(p);
                break;
            }
            default: {
                gboolean none = gtk_side_pick(15) == 0;
                gint times = 1 + (gtk_side_pick(4) == 0);
                for (gint t = 0; t < times; t++) {
                    gchar* sel = CALL(file_moves_undo)(none ? NULL : app);
                    gchar* m = masked(sel);
                    g_string_append_printf(r, " undo%s -> %s", none ? "(null)" : "", m);
                    g_free(m);
                    g_free(sel);
                }
                break;
            }
            }
            g_clear_error(&err);
            state(r, app);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
        free_app(app);
    }
}

/* Called as ssh: the host is in its arguments */
static gboolean is_ssh_call(int argc, char** argv) {
    for (int i = 1; i < argc - 1; i++) {
        if (strstr(argv[i], HOST) != NULL) return TRUE;
    }
    return FALSE;
}

static gchar* self;

static void start(guint rounds) {
    ssh_session_set_program(self);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE); /* the ssh program */
    const SshTarget target = {.host = HOST};
    gchar* sock = ssh_session_control_path(&target);
    g_file_set_contents(sock, "", 0, NULL); /* the master is "up" */
    g_free(sock);
    gchar* real = g_build_filename(g_get_home_dir(), "rmt", NULL);
    g_mkdir_with_parents(real, 0700);
    vfs_mount(REMOTE, &target, real);
    g_free(real);
    run(rounds);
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
    /* Each side its own HOME, trash, runtime folder (both sides run at
     * once), set before GLib reads them */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_RUNTIME_DIR"};
    for (guint i = 0; side != NULL && i < G_N_ELEMENTS(VARS); i++) {
        const gchar* dir = g_getenv(VARS[i]) != NULL ? g_getenv(VARS[i]) : g_getenv("HOME");
        gchar* own = g_strdup_printf("%s/%s-side%s", dir, VARS[i], side);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "file_moves", start);
}

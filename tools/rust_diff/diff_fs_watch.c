/* Differential test of fs_watch (tools/rust_difftest.sh
 * src/explorer/fs_watch.c), on the frame of gtk_side.h (each side its own
 * HOME and configuration folder: the trees changed are the side's own).
 *
 * Each side has a tree in its HOME (folders, files, a Git repository with
 * refs/heads, refs/tags and refs/remotes/origin, a second repository) and
 * one AppData for the run. Files are written in place (fopen()), not
 * through a temporary name as g_file_set_contents() does. The harness
 * sets which file the preview shows (preview_state_set_file(), Rust: the
 * real preview state, never wrapped): a file of the tree, one in the
 * configuration folder, a missing one, none. Random steps: base_dir set
 * (a folder, the repository or below it, a missing folder, NULL),
 * expanded folders set (some missing: pruned), sync_directory_monitors()
 * and monitor_directory() (NULL app too), monitor_file() (a file, a
 * folder, a missing file, NULL), editor tabs on the previewed file
 * (paused or not), changes on disk (a file made, removed, renamed,
 * written, its mode changed; ".lock", ".tmp", "~" and ".git" names; a
 * write in .git, a new refs folder, a ref written in it, the previewed
 * file written or removed, a new remote's folder then a ref written in it
 * once seen), the file previewed watched with tabs on it (paused or not;
 * a configuration file too) then written, fs_watch_git_changed(),
 * fs_watch_forget_dir_changes(), schedule_refresh(), a refresh asked twice
 * then fs_watch_free(), fs_watch_free() and watching again; directed
 * steps (twice as often, the events recorded after each part): a folder
 * watched then a lock, temporary, backup and plain name made in it (a
 * folder change sometimes forgotten at once), base_dir moved (a
 * repository, the other, none) then .git written (index, index.lock,
 * refs/heads, refs/remotes/origin), the file previewed watched then
 * its mode changed or removed, an expanded folder (and a missing one,
 * pruned) collapsed then changed,
 * the repository watched then a new remote's folder and a ref in it. After each step the main loop runs 400 ms (the 150 ms
 * debounce and the monitors' own delays). Compared: the events emitted
 * (files changed, git status changed, preview stale) in order, file_dirty,
 * whether app->fs_watch is set, the expanded folders left; the side's HOME masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "explorer/fs_watch.h"
#include "core/app_events.h"
#include "preview/preview_state.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

void c_sync_directory_monitors(AppData* app);
void c_monitor_directory(AppData* app);
void c_fs_watch_free(AppData* app);
void c_monitor_file(AppData* app, const char* path);
void c_schedule_refresh(AppData* app);
void c_fs_watch_git_changed(AppData* app);
void c_fs_watch_forget_dir_changes(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const DIRS[] = {"w", "w/a", "w/a/c", "w/b", "repo", "repo/src", "repo2", "gone"};
static const gchar* const FILES[] = {"w/f.txt", "w/a/g.c", "w/b/h", "repo/README", "repo/src/main.c", "w/gone.txt"};
static gchar* home;
static gchar* preview; /* the file the preview shows (preview_state_set_file()) */
static GString* events;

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

static gchar* at(const gchar* rel) {
    return g_build_filename(home, rel, NULL);
}

static void on_files(AppData* app) {
    (void)app;
    g_string_append(events, " files");
}

static void on_git(AppData* app) {
    (void)app;
    g_string_append(events, " git");
}

static void on_stale(AppData* app) {
    (void)app;
    g_string_append(events, " stale");
}

static void write_file(const gchar* rel, const gchar* text) {
    gchar* p = at(rel);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0700);
    FILE* fp = fopen(p, "w"); /* in place: g_file_set_contents() goes through a temporary name */
    if (fp != NULL) {
        fputs(text, fp);
        fclose(fp);
    }
    g_free(dir);
    g_free(p);
}

static void make_tree(void) {
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        if (g_strcmp0(DIRS[i], "gone") == 0) continue;
        gchar* p = at(DIRS[i]);
        g_mkdir_with_parents(p, 0700);
        g_free(p);
    }
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        if (!g_str_has_suffix(FILES[i], "gone.txt")) write_file(FILES[i], "x");
    }
    static const gchar* const GIT[] = {"repo/.git/refs/heads", "repo/.git/refs/tags", "repo/.git/refs/remotes/origin",
                                       "repo/.git/objects", "repo2/.git/refs/heads"};
    for (guint i = 0; i < G_N_ELEMENTS(GIT); i++) {
        gchar* p = at(GIT[i]);
        g_mkdir_with_parents(p, 0700);
        g_free(p);
    }
    write_file("repo/.git/HEAD", "ref: refs/heads/main\n");
    write_file("repo2/.git/HEAD", "ref: refs/heads/main\n");
    write_file("repo/.git/refs/heads/main", "0000000000000000000000000000000000000000\n");
    write_file("cfg/lookinfiles/buffer.txt", "buffer");
}

static gchar* some_dir(void) {
    gint k = gtk_side_pick(10);
    if (k == 0) return NULL;
    if (k == 1) return g_strdup("relative");
    return at(GTK_SIDE_SOME(DIRS));
}

static gchar* some_file(void) {
    gint k = gtk_side_pick(10);
    if (k == 0) return NULL;
    if (k == 1) return at("cfg/lookinfiles/buffer.txt");
    if (k == 2) return at(GTK_SIDE_SOME(DIRS));
    return at(GTK_SIDE_SOME(FILES));
}

/* A change on disk; its description appended to r */
static void change(GString* r) {
    static const gchar* const NAMES[] = {"new.txt", "x.lock", "x.tmp", "x~", ".git", "sub"};
    gint k = gtk_side_pick(13);
    const gchar* dir = GTK_SIDE_SOME(DIRS);
    gchar* d = at(dir);
    switch (k) {
    case 0:
    case 1: { /* a file made, then maybe removed */
        const gchar* name = GTK_SIDE_SOME(NAMES);
        gchar* p = g_build_filename(d, name, NULL);
        g_string_append_printf(r, " make %s/%s", dir, name);
        if (g_strcmp0(name, "sub") == 0) {
            g_mkdir(p, 0700);
        } else {
            gchar* rel = g_build_filename(dir, name, NULL);
            write_file(rel, "n");
            g_free(rel);
        }
        g_free(p);
        break;
    }
    case 2: { /* a file of the tree removed or made again */
        const gchar* f = GTK_SIDE_SOME(FILES);
        gchar* p = at(f);
        if (g_file_test(p, G_FILE_TEST_EXISTS)) {
            g_string_append_printf(r, " remove %s", f);
            g_remove(p);
        } else {
            g_string_append_printf(r, " remake %s", f);
            write_file(f, "again");
        }
        g_free(p);
        break;
    }
    case 3: { /* renamed */
        const gchar* f = GTK_SIDE_SOME(FILES);
        gchar* p = at(f);
        gchar* to = g_strconcat(p, ".moved", NULL);
        g_string_append_printf(r, " rename %s", f);
        if (g_rename(p, to) == 0) g_rename(to, p);
        g_free(to);
        g_free(p);
        break;
    }
    case 4:
    case 5: { /* written */
        const gchar* f = GTK_SIDE_SOME(FILES);
        gchar* p = at(f);
        g_string_append_printf(r, " write %s", f);
        FILE* fp = fopen(p, "a");
        if (fp != NULL) {
            fputs("more\n", fp);
            fclose(fp);
        }
        g_free(p);
        break;
    }
    case 6: { /* mode changed */
        const gchar* f = GTK_SIDE_SOME(FILES);
        gchar* p = at(f);
        g_string_append_printf(r, " chmod %s", f);
        g_chmod(p, gtk_side_pick(2) ? 0600 : 0644);
        g_free(p);
        break;
    }
    case 7: { /* .git written */
        static const gchar* const GITS[] = {"repo/.git/index", "repo/.git/index.lock", "repo2/.git/index"};
        const gchar* g = GTK_SIDE_SOME(GITS);
        g_string_append_printf(r, " git %s", g);
        write_file(g, "i");
        break;
    }
    case 8: { /* a new refs folder, then a ref in it */
        static const gchar* const REFS[] = {"repo/.git/refs/remotes/up", "repo/.git/refs/heads/feature",
                                            "repo/.git/objects/ab", "repo/.git/refs/remotes/origin"};
        const gchar* ref = GTK_SIDE_SOME(REFS);
        gchar* p = at(ref);
        g_string_append_printf(r, " refs %s", ref);
        g_mkdir_with_parents(p, 0700);
        g_free(p);
        break;
    }
    case 9: { /* a ref written below the remotes */
        static const gchar* const REFS[] = {"repo/.git/refs/remotes/up/main", "repo/.git/refs/remotes/origin/main",
                                            "repo/.git/refs/tags/v1", "repo/.git/refs/heads/main"};
        const gchar* ref = GTK_SIDE_SOME(REFS);
        g_string_append_printf(r, " ref %s", ref);
        gchar* p = at(ref);
        gchar* parent = g_path_get_dirname(p);
        if (g_file_test(parent, G_FILE_TEST_IS_DIR)) write_file(ref, "1111\n");
        g_free(parent);
        g_free(p);
        break;
    }
    case 10: /* the previewed file written */
        g_string_append(r, " preview written");
        if (preview != NULL && g_file_test(preview, G_FILE_TEST_IS_REGULAR)) {
            FILE* fp = fopen(preview, "a");
            if (fp != NULL) {
                fputs("p\n", fp);
                fclose(fp);
            }
        }
        break;
    case 11: { /* a new remote's folder, then a ref written in it once seen */
        static guint made;
        gchar* rel = g_strdup_printf("repo/.git/refs/remotes/r%u", made++);
        gchar* p = at(rel);
        g_string_append_printf(r, " new remote %s", rel);
        g_mkdir_with_parents(p, 0700);
        gtk_side_wait(NULL, 400);
        gchar* ref = g_build_filename(rel, "main", NULL);
        write_file(ref, "2222\n");
        g_free(ref);
        g_free(p);
        g_free(rel);
        break;
    }
    default: /* the gone folder made or removed */
        g_string_append(r, " gone");
        {
            gchar* p = at("gone");
            if (g_file_test(p, G_FILE_TEST_IS_DIR)) g_rmdir(p);
            else g_mkdir(p, 0700);
            g_free(p);
        }
        break;
    }
    g_free(d);
}

static void state(GString* r, AppData* app) {
    g_string_append_printf(r, "\nevents%s\nfile_dirty %d watch %d\nexpanded:", events->str, app->file_dirty,
                           app->fs_watch != NULL);
    g_string_truncate(events, 0);
    if (app->expanded_paths != NULL) {
        GList* keys = g_list_sort(g_hash_table_get_keys(app->expanded_paths), (GCompareFunc)g_strcmp0);
        for (GList* l = keys; l != NULL; l = l->next) {
            gchar* m = masked(l->data);
            g_string_append_printf(r, " %s", m);
            g_free(m);
        }
        g_list_free(keys);
    }
}

/* The events seen until now added to r after a label, then forgotten */
static void flush_events(GString* r, const gchar* label) {
    gtk_side_wait(NULL, 400);
    g_string_append_printf(r, " [%s:%s]", label, events->str);
    g_string_truncate(events, 0);
}

static void free_tabs(AppData* app) {
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* tab = l->data;
        if (tab == NULL) continue;
        g_free(tab->path);
        g_free(tab);
    }
    g_clear_pointer(&app->editors, g_list_free);
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    events = g_string_new(NULL);
    make_tree();
    AppData* app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
    app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, on_git);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    for (guint round = 0; round < rounds; round++) {
        make_tree();
        gint steps = 5 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(34);
            if (what >= 24) what = 19 + (what - 24) % 5; /* the directed steps twice as often */
            GString* r = g_string_new(NULL);
            g_string_append_printf(r, "round %u step %d:", round, what);
            switch (what) {
            case 0: {
                g_free(app->base_dir);
                app->base_dir = some_dir();
                gchar* m = masked(app->base_dir);
                g_string_append_printf(r, " base %s", m);
                g_free(m);
                break;
            }
            case 1: {
                g_hash_table_remove_all(app->expanded_paths);
                gint n = gtk_side_pick(5);
                g_string_append(r, " expanded");
                for (gint k = 0; k < n; k++) {
                    gchar* d = some_dir();
                    if (d == NULL) continue;
                    gchar* m = masked(d);
                    g_string_append_printf(r, " %s", m);
                    g_free(m);
                    g_hash_table_add(app->expanded_paths, d);
                }
                break;
            }
            case 2:
            case 3:
                g_string_append(r, " sync");
                if (gtk_side_pick(2)) CALL(sync_directory_monitors)(gtk_side_pick(10) == 0 ? NULL : app);
                else CALL(monitor_directory)(gtk_side_pick(10) == 0 ? NULL : app);
                break;
            case 4: {
                gchar* f = some_file();
                gchar* m = masked(f);
                g_string_append_printf(r, " monitor_file %s", m);
                g_free(m);
                CALL(monitor_file)(app, f);
                g_free(f);
                break;
            }
            case 5: {
                g_free(preview);
                preview = some_file();
                preview_state_set_file(app, preview, NULL);
                gchar* m = masked(preview);
                g_string_append_printf(r, " preview %s", m);
                g_free(m);
                break;
            }
            case 6: {
                free_tabs(app);
                gint n = gtk_side_pick(4);
                g_string_append(r, " tabs");
                for (gint k = 0; k < n; k++) {
                    EditorTab* tab = g_new0(EditorTab, 1);
                    tab->path = gtk_side_pick(3) == 0 && preview != NULL ? g_strdup(preview) : some_file();
                    tab->preview_paused = gtk_side_pick(2);
                    gchar* m = masked(tab->path);
                    g_string_append_printf(r, " [%s %d]", m, tab->preview_paused);
                    g_free(m);
                    app->editors = g_list_append(app->editors, gtk_side_pick(8) == 0 ? NULL : tab);
                }
                break;
            }
            case 7:
            case 8:
            case 9:
            case 10:
                change(r);
                break;
            case 11:
                g_string_append(r, " git_changed");
                CALL(fs_watch_git_changed)(app);
                break;
            case 12:
                g_string_append(r, " forget");
                CALL(fs_watch_forget_dir_changes)(app);
                break;
            case 13:
                g_string_append(r, " schedule");
                app->file_dirty = gtk_side_pick(2);
                CALL(schedule_refresh)(app);
                break;
            case 14:
                g_string_append(r, " free");
                CALL(fs_watch_free)(gtk_side_pick(10) == 0 ? NULL : app);
                break;
            case 16:
            case 17: { /* the file previewed, watched, its tabs, then written */
                g_free(preview);
                preview = gtk_side_pick(3) == 0 ? at("cfg/lookinfiles/buffer.txt") : at(GTK_SIDE_SOME(FILES));
                preview_state_set_file(app, preview, NULL);
                CALL(monitor_file)(app, preview);
                free_tabs(app);
                gint n = gtk_side_pick(3);
                for (gint k = 0; k < n; k++) {
                    EditorTab* tab = g_new0(EditorTab, 1);
                    tab->path = gtk_side_pick(4) == 0 ? some_file() : g_strdup(preview);
                    tab->preview_paused = gtk_side_pick(2);
                    gchar* m = masked(tab->path);
                    g_string_append_printf(r, " [%s %d]", m, tab->preview_paused);
                    g_free(m);
                    app->editors = g_list_append(app->editors, tab);
                }
                gchar* m = masked(preview);
                g_string_append_printf(r, " preview %s written", m);
                g_free(m);
                gtk_side_wait(NULL, 50);
                FILE* fp = fopen(preview, "a");
                if (fp != NULL) {
                    fputs("p\n", fp);
                    fclose(fp);
                }
                break;
            }
            case 19: { /* a folder watched, then a name made in it */
                static const gchar* const WATCHED[] = {"w", "w/a", "repo/src"};
                static const gchar* const NAMES[] = {"x.tmp", "x~", "x.lock", "new.txt"};
                const gchar* dir = GTK_SIDE_SOME(WATCHED);
                g_free(app->base_dir);
                app->base_dir = at(dir);
                CALL(sync_directory_monitors)(app);
                g_string_append_printf(r, " watched %s", dir);
                flush_events(r, "sync");
                for (guint k = 0; k < G_N_ELEMENTS(NAMES); k++) {
                    gchar* rel = g_build_filename(dir, NAMES[k], NULL);
                    gchar* p = at(rel);
                    g_remove(p);
                    write_file(rel, "t");
                    gboolean forget = gtk_side_pick(3) == 0;
                    if (forget) { /* the folder change dropped before the refresh */
                        gtk_side_wait(NULL, 30);
                        CALL(fs_watch_forget_dir_changes)(app);
                    }
                    gchar* label = g_strdup_printf("%s%s", NAMES[k], forget ? " forgot" : "");
                    flush_events(r, label);
                    g_free(label);
                    g_free(p);
                    g_free(rel);
                }
                break;
            }
            case 20: { /* base_dir moved (a repository, the other, none), then .git written */
                static const gchar* const BASES[] = {"repo/src", "repo2", "w"};
                static const gchar* const GITS[] = {"repo/.git/index", "repo/.git/index.lock", "repo2/.git/index",
                                                    "repo/.git/refs/heads/main", "repo/.git/refs/remotes/origin/main"};
                const gchar* base = GTK_SIDE_SOME(BASES);
                g_free(app->base_dir);
                app->base_dir = at(base);
                CALL(sync_directory_monitors)(app);
                g_string_append_printf(r, " base %s", base);
                flush_events(r, "sync");
                for (guint k = 0; k < G_N_ELEMENTS(GITS); k++) {
                    write_file(GITS[k], "g");
                    flush_events(r, GITS[k]);
                }
                break;
            }
            case 21: { /* the file previewed watched, its mode changed or removed */
                g_free(preview);
                const gchar* rel = GTK_SIDE_SOME(FILES);
                preview = at(rel);
                preview_state_set_file(app, preview, NULL);
                if (!g_file_test(preview, G_FILE_TEST_EXISTS)) write_file(rel, "x");
                CALL(monitor_file)(app, preview);
                gtk_side_wait(NULL, 50);
                gchar* m = masked(preview);
                if (gtk_side_pick(2)) {
                    g_string_append_printf(r, " preview %s chmod", m);
                    g_chmod(preview, gtk_side_pick(2) ? 0600 : 0644);
                } else {
                    g_string_append_printf(r, " preview %s removed", m);
                    g_remove(preview);
                }
                g_free(m);
                break;
            }
            case 22: { /* an expanded folder collapsed, then changed */
                g_free(app->base_dir);
                app->base_dir = at("w");
                g_hash_table_remove_all(app->expanded_paths);
                g_hash_table_add(app->expanded_paths, at("w/a"));
                g_hash_table_add(app->expanded_paths, at("gone")); /* missing: pruned */
                CALL(sync_directory_monitors)(app);
                g_string_append_printf(r, " expanded %u,", g_hash_table_size(app->expanded_paths));
                g_hash_table_remove_all(app->expanded_paths);
                CALL(sync_directory_monitors)(app);
                gtk_side_wait(NULL, 400);
                g_string_append(r, " w/a collapsed, made w/a/n.txt");
                write_file("w/a/n.txt", "n");
                break;
            }
            case 23: { /* the repository watched, a new remote's folder, then a ref in it */
                static guint made;
                g_free(app->base_dir);
                app->base_dir = at("repo/src");
                CALL(sync_directory_monitors)(app);
                gtk_side_wait(NULL, 400);
                gchar* rel = g_strdup_printf("repo/.git/refs/remotes/n%u", made++);
                gchar* p = at(rel);
                g_string_append_printf(r, " in repo, new remote %s", rel);
                g_mkdir_with_parents(p, 0700);
                gtk_side_wait(NULL, 400);
                gchar* ref = g_build_filename(rel, "main", NULL);
                write_file(ref, "3333\n");
                g_free(ref);
                g_free(p);
                g_free(rel);
                break;
            }
            case 18: /* a refresh asked twice, then the watch freed */
                g_string_append(r, " schedule twice, free");
                app->file_dirty = TRUE;
                CALL(schedule_refresh)(app);
                CALL(schedule_refresh)(app);
                CALL(fs_watch_free)(app);
                break;
            default:
                g_string_append(r, " change then forget");
                change(r);
                gtk_side_wait(NULL, 30);
                CALL(fs_watch_forget_dir_changes)(app);
                break;
            }
            gtk_side_wait(NULL, 400);
            state(r, app);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
    }
    CALL(fs_watch_free)(app);
}

int main(int argc, char** argv) {
    /* Each side its own HOME and configuration folder (both sides run at
     * once), set before GLib reads them */
    const gchar* side = g_getenv("DIFF_SIDE");
    if (side != NULL && g_getenv("HOME") != NULL) {
        gchar* own = g_strdup_printf("%s/HOME-side%s", g_getenv("HOME"), side);
        gchar* cfg = g_build_filename(own, "cfg", NULL);
        g_mkdir_with_parents(cfg, 0700);
        g_setenv("HOME", own, TRUE);
        g_setenv("XDG_CONFIG_HOME", cfg, TRUE);
        g_free(cfg);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "fs_watch", run);
}

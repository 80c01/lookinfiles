/* Differential test of nav_history (tools/rust_difftest.sh
 * src/explorer/nav_history.c), on the frame of gtk_side.h (each side its
 * own HOME and configuration: recent.ini). jump_list, session_store and
 * vfs are Rust on both sides.
 *
 * One AppData for the whole run (the recent list and the "walking" flag
 * are the module's own, for the process), 1 to 8 workspaces, folders made
 * in the side's HOME. Each round: some folders made or removed. Random
 * steps, as the explorer drives it: a folder change (from base_dir, from
 * another folder, to the same one, NULL ones; a selected path in the old
 * folder, below it, outside it, NULL), base_dir following it or not;
 * back / forward (the folder returned then shown, as file_list does, or
 * not); nav_history_go (back or forward, 0 to 6 steps or around the
 * number of folders that way, forward after going back first); can_go; the
 * folders before and after; the selection of a folder; a file opened
 * (absolute, relative, NULL); another workspace made current (out of range
 * too), one removed (nav_history_workspace_removed, NULL too); a NULL app;
 * 199 to 201 folders left with a selection at once (200 forget them all);
 * folders removed or made again (deleted folders skipped). Compared after
 * each step: the return values, base_dir, the folders before and after
 * and can_go both ways, the recent folders and files, recent.ini; every
 * message logged; the side's folder masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "explorer/nav_history.h"
#include "workspace/session_store.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

void c_nav_history_folder_changed(AppData* app, const gchar* old_dir, const gchar* new_dir, const gchar* selected);
void c_nav_history_file_opened(AppData* app, const gchar* path);
gchar* c_nav_history_back(AppData* app);
gchar* c_nav_history_forward(AppData* app);
gchar* c_nav_history_go(AppData* app, gboolean back, guint steps);
gboolean c_nav_history_can_go(AppData* app, gboolean back);
GPtrArray* c_nav_history_folders(AppData* app, gboolean back);
const gchar* c_nav_history_selection(AppData* app, const gchar* dir);
const RecentList* c_nav_history_recent(AppData* app);
void c_nav_history_workspace_removed(VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const NAMES[] = {"a", "b", "a/x", "a/x/y", "c", "c/", "b/deep/er", "gone"};
static gchar* home;
static gchar* last_left; /* the last folder left: its selection asked often */

static const gchar* s(const gchar* v) {
    return v != NULL ? v : "(null)";
}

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

static gchar* some_dir(void) {
    if (gtk_side_pick(14) == 0) return NULL;
    if (gtk_side_pick(14) == 0) return g_strdup("relative/dir");
    return g_build_filename(home, "d", GTK_SIDE_SOME(NAMES), NULL);
}

static void append_list(GString* r, const gchar* what, GPtrArray* list) {
    g_string_append_printf(r, "\n%s:", what);
    for (guint i = 0; list != NULL && i < list->len; i++) {
        gchar* m = masked(g_ptr_array_index(list, i));
        g_string_append_printf(r, " %s", m);
        g_free(m);
    }
}

static void state(GString* r, AppData* app) {
    gchar* base = masked(app->base_dir);
    g_string_append_printf(r, "\nbase %s ws %d/%d can %d %d", base, app->current_ws, app->num_workspaces,
                           CALL(nav_history_can_go)(app, TRUE), CALL(nav_history_can_go)(app, FALSE));
    g_free(base);
    GPtrArray* back = CALL(nav_history_folders)(app, TRUE);
    GPtrArray* fwd = CALL(nav_history_folders)(app, FALSE);
    append_list(r, "back", back);
    append_list(r, "forward", fwd);
    g_ptr_array_unref(back);
    g_ptr_array_unref(fwd);
    const RecentList* recent = CALL(nav_history_recent)(app);
    append_list(r, "recent folders", recent->folders);
    append_list(r, "recent files", recent->files);
    gchar* path = recent_default_path();
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) text = g_strdup("(none)");
    gchar* m = masked(text);
    g_string_append_printf(r, "\nrecent.ini %s", m);
    g_free(m);
    g_free(text);
    g_free(path);
}

static void set_base(AppData* app, const gchar* dir) {
    g_free(app->base_dir);
    app->base_dir = g_strdup(dir);
}

/* What file_list does with a folder from back / forward / go */
static void show(GString* r, AppData* app, gchar* dir) {
    gchar* m = masked(dir);
    g_string_append_printf(r, " -> %s", m);
    g_free(m);
    if (dir != NULL && gtk_side_pick(5) != 0) {
        CALL(nav_history_folder_changed)(app, app->base_dir, dir, NULL);
        set_base(app, dir);
        g_string_append(r, " shown");
    }
    g_free(dir);
}

static void make_dirs(void) {
    for (guint i = 0; i < G_N_ELEMENTS(NAMES); i++) {
        gchar* p = g_build_filename(home, "d", NAMES[i], NULL);
        if (gtk_side_pick(5) == 0) g_rmdir(p);
        else if (g_strcmp0(NAMES[i], "gone") != 0 || gtk_side_pick(2)) g_mkdir_with_parents(p, 0700);
        g_free(p);
    }
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    AppData* app = g_new0(AppData, 1);
    app->num_workspaces = 1 + gtk_side_pick(MAX_VIRTUAL_LAYOUTS);
    for (guint round = 0; round < rounds; round++) {
        make_dirs();
        if (app->base_dir == NULL) set_base(app, g_build_filename(home, "d", "a", NULL));
        gint steps = 10 + gtk_side_pick(40);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(16);
            GString* r = g_string_new(NULL);
            g_string_append_printf(r, "step %d:", what);
            switch (what) {
            case 0:
            case 1:
            case 2:
            case 3: {
                gchar* old_dir = gtk_side_pick(5) == 0 ? some_dir() : g_strdup(app->base_dir);
                gchar* new_dir = gtk_side_pick(10) == 0 ? g_strdup(old_dir) : some_dir();
                gchar* selected = NULL;
                gint k = gtk_side_pick(6);
                if (old_dir != NULL && k < 3) {
                    static const gchar* const BELOW[] = {"/f.txt", "/sub/deeper/f", "/", "//x", "x", "/sub/", ""};
                    selected = g_strconcat(old_dir, GTK_SIDE_SOME(BELOW), NULL);
                } else if (k == 3) {
                    selected = g_build_filename(home, "elsewhere", "f", NULL);
                }
                gchar* o = masked(old_dir);
                gchar* n = masked(new_dir);
                gchar* sm = masked(selected);
                g_string_append_printf(r, " changed %s -> %s selected %s", o, n, sm);
                g_free(o);
                g_free(n);
                g_free(sm);
                CALL(nav_history_folder_changed)(gtk_side_pick(20) == 0 ? NULL : app, old_dir, new_dir, selected);
                if (old_dir != NULL) {
                    g_free(last_left);
                    last_left = g_strdup(old_dir);
                }
                if (new_dir != NULL && gtk_side_pick(6) != 0) set_base(app, new_dir);
                g_free(old_dir);
                g_free(new_dir);
                g_free(selected);
                break;
            }
            case 4:
            case 5:
                g_string_append(r, " back");
                show(r, app, CALL(nav_history_back)(gtk_side_pick(20) == 0 ? NULL : app));
                break;
            case 6:
            case 7:
                g_string_append(r, " forward");
                show(r, app, CALL(nav_history_forward)(gtk_side_pick(20) == 0 ? NULL : app));
                break;
            case 8:
            case 9: {
                gboolean back = gtk_side_pick(2);
                guint n = (guint)gtk_side_pick(7);
                if (app->base_dir != NULL && gtk_side_pick(4) == 0) {
                    /* away and back: two folders back is the one shown */
                    gchar* here = g_strdup(app->base_dir);
                    gchar* away = g_build_filename(home, "d", "c", NULL);
                    CALL(nav_history_folder_changed)(app, here, away, NULL);
                    CALL(nav_history_folder_changed)(app, away, here, NULL);
                    g_free(away);
                    g_free(here);
                    back = TRUE;
                    n = 2;
                }
                if (!back && app->base_dir != NULL && gtk_side_pick(2) == 0) {
                    /* back first (1 to 3 folders), shown: folders forward */
                    guint k = 1 + (guint)gtk_side_pick(3);
                    gchar* dir = CALL(nav_history_go)(app, TRUE, k);
                    if (dir != NULL) {
                        CALL(nav_history_folder_changed)(app, app->base_dir, dir, NULL);
                        set_base(app, dir);
                    }
                    gchar* m = masked(dir);
                    g_string_append_printf(r, " back %u first -> %s", k, m);
                    g_free(m);
                    g_free(dir);
                }
                if (gtk_side_pick(2)) { /* around the ends: the folders that way, one less or one more */
                    GPtrArray* way = CALL(nav_history_folders)(app, back);
                    gint around = (gint)way->len + gtk_side_pick(3) - 1;
                    n = (guint)MAX(0, around);
                    g_ptr_array_unref(way);
                }
                g_string_append_printf(r, " go %d %u", back, n);
                show(r, app, CALL(nav_history_go)(gtk_side_pick(20) == 0 ? NULL : app, back, n));
                break;
            }
            case 10: {
                gint k = gtk_side_pick(4);
                gchar* dir = k == 0 ? some_dir() : k == 1 ? g_strdup(app->base_dir) : g_strdup(last_left);
                gchar* m = masked(dir);
                gchar* sel = masked(CALL(nav_history_selection)(gtk_side_pick(20) == 0 ? NULL : app, dir));
                g_string_append_printf(r, " selection %s: %s", m, sel);
                g_free(m);
                g_free(sel);
                g_free(dir);
                break;
            }
            case 11: {
                static const gchar* const FILES[] = {"f.txt", "a/x/n.md", "rel.txt"};
                const gchar* f = GTK_SIDE_SOME(FILES);
                gchar* path = gtk_side_pick(8) == 0 ? NULL
                              : g_strcmp0(f, "rel.txt") == 0 ? g_strdup(f) : g_build_filename(home, "d", f, NULL);
                gchar* m = masked(path);
                g_string_append_printf(r, " file %s", m);
                g_free(m);
                CALL(nav_history_file_opened)(gtk_side_pick(20) == 0 ? NULL : app, path);
                g_free(path);
                break;
            }
            case 12:
                app->current_ws = gtk_side_pick(app->num_workspaces + 2) - 1;
                g_string_append_printf(r, " current ws %d", app->current_ws);
                break;
            case 13: {
                gint k = gtk_side_pick(MAX_VIRTUAL_LAYOUTS + 1) - 1;
                g_string_append_printf(r, " ws %d removed", k);
                CALL(nav_history_workspace_removed)(k < 0 ? NULL : &app->workspaces[k]);
                break;
            }
            case 14:
                if (gtk_side_pick(4) == 0) {
                    /* 199 to 201 folders left with a selection: at 200 they are forgotten */
                    gint n = 199 + gtk_side_pick(3);
                    for (gint k = 0; k < n; k++) {
                        gchar* d = g_strdup_printf("/many/%d", k);
                        gchar* sel = g_strdup_printf("/many/%d/f%d", k, gtk_side_pick(3));
                        CALL(nav_history_folder_changed)(app, d, "/many", sel);
                        g_free(d);
                        g_free(sel);
                    }
                    gchar* m = masked(last_left);
                    g_string_append_printf(r, " %d selections: /many/0 %s /many/%d %s, %s %s", n,
                                           s(CALL(nav_history_selection)(app, "/many/0")), n - 1,
                                           s(CALL(nav_history_selection)(app, g_strdup_printf("/many/%d", n - 1))), m,
                                           s(CALL(nav_history_selection)(app, last_left)));
                    g_free(m);
                    break;
                }
                make_dirs();
                g_string_append(r, " folders changed");
                break;
            default:
                g_string_append_printf(r, " NULL app: %d %d", CALL(nav_history_can_go)(NULL, TRUE),
                                       CALL(nav_history_folders)(NULL, FALSE)->len);
                break;
            }
            state(r, app);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, r->str);
            g_free(label);
            g_string_free(r, TRUE);
        }
    }
}

int main(int argc, char** argv) {
    /* Each side its own HOME and configuration (recent.ini; both sides run
     * at once), set before GLib reads them */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_CONFIG_HOME"};
    for (guint i = 0; side != NULL && i < G_N_ELEMENTS(VARS); i++) {
        const gchar* dir = g_getenv(VARS[i]) != NULL ? g_getenv(VARS[i]) : g_getenv("HOME");
        gchar* own = g_strdup_printf("%s/%s-side%s", dir, VARS[i], side);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "nav_history", run);
}

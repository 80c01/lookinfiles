/* Differential test of file_actions (tools/rust_difftest.sh
 * src/explorer/file_actions.c), on the frame of gtk_side.h (each side its
 * own HOME, trash and runtime folder). file_moves, vfs, remote_path,
 * explorer_tree and the dialogs are Rust on both sides.
 *
 * Each side has a local tree (<home>/w) and a "remote" one, mounted with
 * vfs_mount() at /virtual/r, this program being the ssh it runs (SFTP
 * served from <home>/rmt, tests/sftp_test_server.h). A window with the
 * dialogs' overlay over an explorer tree. Each round: both trees made
 * again, rows to their entries (dir, file, another type, base_dir itself,
 * a missing path), base_dir (local, a subfolder, remote, NULL), expanded
 * folders or none, the sidebar on the files view or not, one row selected
 * or none. Random steps: new file, new folder, rename, trash (NULL app
 * too). A timeout answers each dialog: its widgets dumped (titles, texts,
 * entries with their selection, buttons, CSS classes), then names typed
 * (valid, blank, with '/', ".", "..", the same, a name taken, spaces
 * around) and parent folders (as shown, "~/w", relative to base_dir, a
 * file, missing, blank, the remote mount), then OK (a refused one again
 * with other texts), Cancel, or dismissed; an error dialog shown after is
 * dumped and closed. editor_open_file() (C) is replaced (-Wl,--wrap): its
 * calls are recorded. Compared after each step: the dialogs seen, the
 * returned path, the expanded folders, the notice, both trees and the
 * calls; the side's HOME masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h), with
 * EXTRA_LDFLAGS="-Wl,--wrap=editor_open_file" */
#include "explorer/file_actions.h"
#include "core/app_events.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "widgets/dialog.h"
#include "../../tests/sftp_test_server.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

gchar* c_file_action_new_file(AppData* app);
gchar* c_file_action_new_folder(AppData* app);
gchar* c_file_action_rename_selected(AppData* app);
gchar* c_file_action_trash_selected(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define HOST "fileactions-diff-host"
#define REMOTE "/virtual/r"

static const gchar* const ENTRIES[] = {"a.txt", "b", "dir", "dir/in.c", "dir/sub", "c d.tar.gz", ".hidden", "été", "x.d"};
static gchar* home;
static gchar* local_top;
static gchar* remote_real;
static GString* events;
static GtkWidget* win;
static gint answer; /* 0 OK, 1 Cancel, 2 dismissed */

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

void __wrap_editor_open_file(AppData* app, const gchar* name, const gchar* full);
void __wrap_editor_open_file(AppData* app, const gchar* name, const gchar* full) {
    gchar* m = masked(full);
    g_string_append_printf(events, "[open %d %s %s]", app != NULL, name, m);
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
    for (guint i = 0; i < G_N_ELEMENTS(ENTRIES); i++) {
        if (gtk_side_pick(6) == 0) continue;
        gchar* p = g_build_filename(top, ENTRIES[i], NULL);
        gchar* dir = g_path_get_dirname(p);
        g_mkdir_with_parents(dir, 0700);
        if ((strchr(ENTRIES[i], '.') == NULL && ENTRIES[i][0] != 'b') || g_str_has_suffix(ENTRIES[i], ".d")) g_mkdir_with_parents(p, 0700);
        else g_file_set_contents(p, ENTRIES[i], -1, NULL);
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
            gchar* text = NULL;
            if (!dir && g_file_get_contents(full, &text, NULL, NULL)) g_string_append_printf(r, "='%s'", text);
            g_free(text);
            if (dir) list_tree(r, top, sub);
            g_free(full);
            g_free(sub);
        }
        g_ptr_array_unref(names);
    }
    g_free(path);
}

static GtkWidget* find_dialog(void) {
    GtkWidget* stack[64];
    gint n = 0;
    stack[n++] = gtk_window_get_child(GTK_WINDOW(win));
    GtkWidget* found = NULL;
    while (n > 0) {
        GtkWidget* w = stack[--n];
        if (w == NULL) continue;
        if (APP_IS_DIALOG(w)) found = w; /* the last one: the top */
        for (GtkWidget* c = gtk_widget_get_last_child(w); c != NULL && n < 64; c = gtk_widget_get_prev_sibling(c)) {
            stack[n++] = c;
        }
    }
    return found;
}

static void entries_of(GtkWidget* root, GPtrArray* out) {
    if (GTK_IS_ENTRY(root)) g_ptr_array_add(out, root);
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        entries_of(c, out);
    }
}

/* The dialog's texts, entries (text, error class; their selection when
 * with_sel: as the dialog opens, made by gtk_editable_select_region(); a
 * focus grabbed again later selects or not by the focus GTK thinks the
 * entry had, unsteady in a window never active under Xvfb) and buttons */
static void dump_dialog(GtkWidget* dialog, GString* r, gboolean with_sel) {
    gchar* dump = widget_dump(dialog);
    gchar* m = masked(dump);
    g_string_append_printf(r, "\n[dialog\n%s", m);
    g_free(m);
    g_free(dump);
    GPtrArray* entries = g_ptr_array_new();
    entries_of(dialog, entries);
    for (guint i = 0; i < entries->len; i++) {
        GtkEditable* e = entries->pdata[i];
        gint start = 0, end = 0;
        if (with_sel) gtk_editable_get_selection_bounds(e, &start, &end);
        gchar* t = masked(gtk_editable_get_text(e));
        g_string_append_printf(r, "\nentry '%s' sel %d-%d error %d placeholder '%s' focus %d", t, start, end,
                               gtk_widget_has_css_class(GTK_WIDGET(e), "error"),
                               gtk_entry_get_placeholder_text(GTK_ENTRY(e)) ? gtk_entry_get_placeholder_text(GTK_ENTRY(e)) : "",
                               gtk_widget_has_focus(GTK_WIDGET(e)) || gtk_widget_is_focus(GTK_WIDGET(e)));
        g_free(t);
    }
    g_ptr_array_unref(entries);
    g_string_append(r, "]");
}

static const gchar* const NAMES[] = {"new.txt", "", "  spaced.md  ", "a/b", ".", "..", "x\\y", "a.txt", "dir",
                                     "fresh", "é.c", "b", "x.d", "c d.tar.gz"};

static gchar* some_parent(const gchar* shown) {
    switch (gtk_side_pick(9)) {
    case 0: return g_strdup("~/w");
    case 1: return g_strdup("dir"); /* relative to base_dir */
    case 2: return g_strdup("~/w/a.txt");
    case 3: return g_strdup("~/w/missing");
    case 4: return g_strdup("   ");
    case 5: return g_strdup(REMOTE);
    case 6: return g_strdup("~");
    default: return g_strdup(shown);
    }
}

static gint tries; /* the answers given to the dialog open */

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    /* The focus grabbed (and the selection it makes) settles a frame later */
    gint64 end = g_get_monotonic_time() + 40000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    dump_dialog(dialog, events, tries == 0);
    GPtrArray* entries = g_ptr_array_new();
    entries_of(dialog, entries);
    if (entries->len >= 1 && gtk_side_pick(4) != 0) {
        const gchar* name = GTK_SIDE_SOME(NAMES);
        g_string_append_printf(events, "\ntyped '%s'", name);
        gtk_editable_set_text(entries->pdata[0], name);
    }
    if (entries->len >= 2 && gtk_side_pick(3) == 0) {
        gchar* parent = some_parent(gtk_editable_get_text(entries->pdata[1]));
        gchar* m = masked(parent);
        g_string_append_printf(events, "\nparent '%s'", m);
        g_free(m);
        gtk_editable_set_text(entries->pdata[1], parent);
        g_free(parent);
    }
    g_ptr_array_unref(entries);
    tries++;
    gint a = tries > 3 ? 1 : answer;
    g_string_append_printf(events, "\nanswer %d", a);
    if (a == 0) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
    else if (a == 1) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    else app_dialog_dismiss_top(GTK_WINDOW(win));
    /* A dialog refused (kept open) is answered again by the next tick */
    return G_SOURCE_CONTINUE;
}

typedef struct {
    AppData* app;
    ExplorerTree* tree;
    GPtrArray* rows;
} World;

static gchar* some_row_path(void) {
    switch (gtk_side_pick(10)) {
    case 0: return g_build_filename(local_top, "missing", NULL);
    case 8: return g_strdup_printf("%s2/f", home); /* "~" only before a separator */
    case 9: return g_build_filename(REMOTE, GTK_SIDE_SOME(ENTRIES), NULL);
    case 1: return g_strdup(local_top);
    case 2:
    case 3: return g_build_filename(REMOTE, GTK_SIDE_SOME(ENTRIES), NULL);
    default: return g_build_filename(local_top, GTK_SIDE_SOME(ENTRIES), NULL);
    }
}

static void state(GString* r, AppData* app) {
    const gchar* notice = app_notice_get(app, NULL, NULL);
    gchar* m = masked(notice);
    g_string_append_printf(r, "\nnotice %s\nexpanded:", m);
    g_free(m);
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
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    events = g_string_new(NULL);
    local_top = g_build_filename(home, "w", NULL);
    remote_real = g_build_filename(home, "rmt", NULL);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        make_tree(local_top);
        make_tree(remote_real);
        World w = {0};
        w.app = g_new0(AppData, 1);
        w.tree = explorer_tree_new();
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 600, 500);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(w.tree));
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(scroll));
        gtk_window_present(GTK_WINDOW(win));
        w.app->window = GTK_WINDOW(win);
        w.app->tree = gtk_side_pick(10) == 0 ? NULL : w.tree;
        w.app->sidebar_view = gtk_side_pick(6) == 0 ? SIDEBAR_VIEW_BOOKMARKS : SIDEBAR_VIEW_FILES;
        gint b = gtk_side_pick(6);
        w.app->base_dir = b == 0 ? NULL : b == 1 ? g_build_filename(local_top, "dir", NULL)
                                              : b == 2 ? g_strdup(REMOTE) : g_strdup(local_top);
        if (gtk_side_pick(5) != 0) {
            w.app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
            if (gtk_side_pick(2)) g_hash_table_add(w.app->expanded_paths, g_build_filename(local_top, "dir", NULL));
        }
        ExplorerRow* root = explorer_tree_get_root(w.tree);
        w.rows = g_ptr_array_new_with_free_func(g_object_unref);
        gint n = 1 + gtk_side_pick(6);
        for (gint i = 0; i < n; i++) {
            static const gchar* const TYPES[] = {"dir", "file", "bookmark"};
            gchar* p = gtk_side_pick(10) == 0 && w.app->base_dir != NULL ? g_strdup(w.app->base_dir) : some_row_path();
            const gchar* type = gtk_side_pick(6) == 0 ? TYPES[2] : TYPES[gtk_side_pick(2)];
            if (gtk_side_pick(12) == 0) {
                g_free(p);
                p = g_strdup("");
            }
            gchar* name = g_path_get_basename(p);
            ExplorerRow* row = explorer_row_append(root, type, name, name, p);
            g_ptr_array_add(w.rows, g_object_ref(row));
            g_free(name);
            g_free(p);
        }
        gtk_side_set_state(NULL, NULL);
        gtk_side_wait(win, 50);
        gint steps = 2 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            if (gtk_side_pick(4) != 0) {
                ExplorerRow* sel = g_ptr_array_index(w.rows, gtk_side_pick((gint)w.rows->len));
                explorer_tree_select(w.tree, sel);
            } else {
                explorer_tree_select(w.tree, NULL);
            }
            if (gtk_side_pick(3) == 0) { /* the entries made again (some trashed, renamed) */
                make_tree(local_top);
                make_tree(remote_real);
            }
            gtk_side_wait(win, 20);
            ExplorerRow* sel = explorer_tree_get_selected(w.tree);
            gint what = gtk_side_pick(6);
            gboolean none = gtk_side_pick(15) == 0;
            answer = gtk_side_pick(5) == 0 ? 1 + gtk_side_pick(2) : 0;
            tries = 0;
            g_string_truncate(events, 0);
            GString* r = g_string_new(NULL);
            gchar* ms = masked(sel != NULL ? sel->path : NULL);
            g_string_append_printf(r, "round %u step %d app %d selected %s %s:", round, what, !none,
                                   sel != NULL ? sel->type : "-", ms);
            g_free(ms);
            guint id = g_timeout_add(10, drive, NULL);
            gchar* out = NULL;
            AppData* app = none ? NULL : w.app;
            switch (what) {
            case 0: out = CALL(file_action_new_file)(app); break;
            case 1: out = CALL(file_action_new_folder)(app); break;
            case 2: out = CALL(file_action_rename_selected)(app); break;
            case 4: out = CALL(file_action_rename_selected)(app); break;
            default: out = CALL(file_action_trash_selected)(app); break;
            }
            g_source_remove(id);
            gtk_side_wait(win, 30);
            /* An error dialog shown after: dumped, then closed */
            GtkWidget* err = find_dialog();
            if (err != NULL) {
                g_string_append(events, "\nafter:");
                dump_dialog(err, events, TRUE);
                app_dialog_dismiss_top(GTK_WINDOW(win));
                gtk_side_wait(win, 30);
            }
            gchar* m = masked(out);
            g_string_append_printf(r, " -> %s%s", m, events->str);
            g_free(m);
            g_free(out);
            state(r, w.app);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
        g_ptr_array_unref(w.rows);
        gtk_window_destroy(GTK_WINDOW(win));
        win = NULL;
        g_object_unref(w.tree);
        if (w.app->expanded_paths != NULL) g_hash_table_destroy(w.app->expanded_paths);
        g_free(w.app->base_dir);
        app_events_free(w.app);
        g_free(w.app);
        gtk_side_wait(NULL, 0);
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
    if (g_chdir(g_get_home_dir()) != 0) g_error("cannot enter HOME"); /* relative folders typed stay in the side's own */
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
    return gtk_side_main(argc, argv, "file_actions", start);
}

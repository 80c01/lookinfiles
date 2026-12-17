/* Differential test of local_machine (tools/rust_difftest.sh
 * src/explorer/local_machine.c), on the frame of gtk_side.h. explorer_row,
 * explorer_tree, tree_nav, disk_volumes, remote_path and remote_store are
 * Rust on both sides.
 *
 * The disks are fakes (tests/fake_volumes.h): g_volume_monitor_get() is
 * replaced (-Wl,--wrap) by a monitor whose mounts and volumes the harness
 * makes each round (mounted with a path equal to their name or not, one
 * without a local path, ones that cannot be unmounted, ejectable ones,
 * volumes not mounted with a uuid, a device or neither, ones that cannot
 * be mounted), and which mount, unmount and eject in the main loop or fail
 * (an error, G_IO_ERROR_FAILED_HANDLED). reload_directory() and
 * terminal_open() (C) are replaced too: their calls are recorded. One
 * application for the whole run (the module keeps it), with an explorer
 * tree in a window, base_dir (home, a disk or below it, a sibling of a
 * disk, a connected machine's folder, NULL), the current machine and the
 * workspaces drawn each round. Random steps: the Machines rows made again
 * (local_machine_append_row() on the root or NULL, then
 * local_machine_restore_expanded()), a row toggled, expanded state set, a
 * row selected (or none) and the selection queries, local_machine_disk() of
 * ids, make_current, open, open_terminal, open_dir, and the keys
 * (activate, toggle, terminal) with the async operations waited for, a
 * monitor signal (the view redrawn after 200 ms when the Machines view is
 * shown). Compared after each step: the rows (type, name, label, path,
 * glyph, badge, expanded), the queries, the fake disks' log, the calls,
 * the events emitted, the notice and the application's fields; HOME and
 * the host and user names masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h), with EXTRA_LDFLAGS="-Wl,--wrap=g_volume_monitor_get
 * -Wl,--wrap=reload_directory -Wl,--wrap=terminal_open" */
#include "explorer/local_machine.h"
#include "core/app_events.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/remote_store.h"
#include "../../tests/fake_volumes.h"
#include "gtk_side.h"

ExplorerRow* c_local_machine_append_row(ExplorerRow* parent, AppData* app);
void c_local_machine_restore_expanded(AppData* app, ExplorerRow* root);
gboolean c_local_machine_row_toggled(ExplorerRow* row, gboolean expanded);
gboolean c_local_machine_any_expanded(void);
void c_local_machine_set_expanded(gboolean expanded);
gboolean c_local_machine_selected(AppData* app);
gboolean c_local_machine_owns_selected(AppData* app);
const DiskVolume* c_local_machine_selected_disk(AppData* app);
const DiskVolume* c_local_machine_disk(const gchar* id);
gboolean c_local_machine_is_current(AppData* app);
void c_local_machine_open(AppData* app);
void c_local_machine_open_terminal(AppData* app);
void c_local_machine_make_current(AppData* app);
void c_local_machine_open_dir(AppData* app, const gchar* dir);
void c_local_machine_activate_selected(AppData* app);
void c_local_machine_toggle_selected(AppData* app);
void c_local_machine_terminal_selected(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* home;
static GString* calls;
static GtkWidget* win;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar* a = g_strdup(text);
    const gchar* const what[][2] = {{home, "<home>"}, {g_get_host_name(), "<host>"}, {g_get_user_name(), "<user>"}};
    for (guint i = 0; i < G_N_ELEMENTS(what); i++) {
        if (what[i][0] == NULL || what[i][0][0] == '\0') continue;
        gchar** parts = g_strsplit(a, what[i][0], -1);
        g_free(a);
        a = g_strjoinv(what[i][1], parts);
        g_strfreev(parts);
    }
    return a;
}

void __wrap_reload_directory(AppData* app, const gchar* dir);
void __wrap_reload_directory(AppData* app, const gchar* dir) {
    gchar* m = masked(dir);
    g_string_append_printf(calls, "[reload %d %s]", app != NULL, m);
    g_free(m);
    if (app != NULL) {
        g_free(app->base_dir);
        app->base_dir = g_strdup(dir);
    }
}

void __wrap_terminal_open(AppData* app, gboolean new_row, const gchar* cwd);
void __wrap_terminal_open(AppData* app, gboolean new_row, const gchar* cwd) {
    gchar* m = masked(cwd);
    g_string_append_printf(calls, "[terminal %d %d %s]", app != NULL, new_row, m);
    g_free(m);
}

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(calls, "[chrome]");
}

static void on_files(AppData* app) {
    (void)app;
    g_string_append(calls, "[files]");
}

static const gchar* const ICONS[] = {"drive-harddisk", "drive-removable-media-usb", "media-optical", "folder-remote",
                                     "drive-harddisk-system", "media-flash"};
static const gchar* const NAMES[] = {"Data", "USB KEY", "data", "Disc", "<b>&amp;</b>", "été", "Backup 10", "Backup 9"};

static gchar* disk_path(gint i) {
    return g_strdup_printf("%s/media/d%d", home, i);
}

static void make_disks(void) {
    fake_disk_clear();
    gint n = gtk_side_pick(6);
    for (gint i = 0; i < n; i++) {
        const gchar* name = GTK_SIDE_SOME(NAMES);
        const gchar* icon = GTK_SIDE_SOME(ICONS);
        gchar* path = disk_path(i);
        switch (gtk_side_pick(6)) {
        case 0:
        case 1:
            fake_disk_add_mount(name, path, icon, gtk_side_pick(4) != 0, gtk_side_pick(2) == 0,
                                gtk_side_pick(2) ? "/dev/sdb1" : NULL);
            break;
        case 2:
            fake_disk_add_mount(path, path, icon, gtk_side_pick(2), gtk_side_pick(2), NULL); /* name = path */
            break;
        case 3:
            fake_disk_add_mount(name, gtk_side_pick(4) == 0 ? NULL : "/", icon, TRUE, FALSE, NULL); /* no local path, or "/" */
            break;
        default: {
            gint k = gtk_side_pick(4);
            fake_disk_add_volume(name, k == 0 ? "1234-ABCD" : NULL, k <= 1 ? NULL : "/dev/sr0", icon, path,
                                 gtk_side_pick(5) != 0, gtk_side_pick(2));
            break;
        }
        }
        g_free(path);
    }
}

static void dump_rows(GString* r, AppData* app, ExplorerRow* row, gint depth) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        gchar* label = masked(c->label);
        gchar* name = masked(c->name);
        gchar* path = masked(c->path);
        gchar* badge = masked(c->badge);
        g_string_append_printf(r, "\n%*s%s '%s' '%s' '%s' glyph %s badge %s container %d expanded %d", depth * 2, "",
                               c->type, name, label, path, c->glyph, badge, c->children != NULL,
                               explorer_tree_contains(app->tree, c) && explorer_tree_is_expanded(app->tree, c));
        g_free(label);
        g_free(name);
        g_free(path);
        g_free(badge);
        dump_rows(r, app, c, depth + 1);
    }
}

static void disk_text(GString* r, const gchar* what, const DiskVolume* v) {
    if (v == NULL) {
        g_string_append_printf(r, "\n%s (none)", what);
        return;
    }
    gchar* path = masked(v->path);
    gchar* id = masked(v->id);
    g_string_append_printf(r, "\n%s id %s name %s path %s device %s kind %d mount %d unmount %d eject %d", what, id,
                           v->name, path, v->device ? v->device : "(null)", v->kind, v->can_mount, v->can_unmount,
                           v->can_eject);
    g_free(path);
    g_free(id);
}

static void state(GString* r, AppData* app) {
    const gchar* notice = app_notice_get(app, NULL, NULL);
    gchar* m = masked(notice);
    gchar* b = masked(app->base_dir);
    g_string_append_printf(r, "\nnotice %s\ncalls %s\ndisks %s\nbase %s view %d remote %s ws %d/%d",
                           m, calls->str, fake_disk_log->str, b, app->sidebar_view,
                           app->current_remote_id ? app->current_remote_id : "(null)", app->current_ws,
                           app->num_workspaces);
    for (gint i = 0; i < MAX_VIRTUAL_LAYOUTS && i < 4; i++) {
        g_string_append_printf(r, " %s", app->workspaces[i].remote_id ? app->workspaces[i].remote_id : "-");
    }
    g_string_append_printf(r, "\nany_expanded %d is_current %d", CALL(local_machine_any_expanded)(),
                           CALL(local_machine_is_current)(app));
    g_free(m);
    g_free(b);
    g_string_truncate(calls, 0);
    g_string_truncate(fake_disk_log, 0);
}

/* All the rows below root, in order */
static void all_rows(ExplorerRow* row, GPtrArray* out) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        g_ptr_array_add(out, c);
        all_rows(c, out);
    }
}

static ExplorerRow* some_row(ExplorerRow* root) {
    GPtrArray* rows = g_ptr_array_new();
    all_rows(root, rows);
    ExplorerRow* row = rows->len > 0 && gtk_side_pick(8) != 0 ? rows->pdata[gtk_side_pick((gint)rows->len)] : NULL;
    g_ptr_array_unref(rows);
    return row;
}

static gchar* some_dir(void) {
    switch (gtk_side_pick(8)) {
    case 0: return NULL;
    case 1: return g_strdup(home);
    case 2: return disk_path(gtk_side_pick(3));
    case 3: {
        gchar* d = disk_path(gtk_side_pick(3));
        gchar* p = g_strdup_printf("%s%s", d, gtk_side_pick(2) ? "/sub" : "x"); /* below it, or a sibling */
        g_free(d);
        return p;
    }
    case 4: return g_strdup("/virtual/m1/src");
    case 5: return g_strdup("/");
    default: return disk_path(gtk_side_pick(5));
    }
}

static void rebuild(AppData* app, ExplorerRow* root, GString* r) {
    explorer_row_remove_children(root);
    gboolean none = gtk_side_pick(12) == 0;
    ExplorerRow* row = CALL(local_machine_append_row)(none ? NULL : root, app);
    g_string_append_printf(r, " -> %s", row == NULL ? "(null)" : row->type);
    if (gtk_side_pick(4) != 0) CALL(local_machine_restore_expanded)(gtk_side_pick(15) == 0 ? NULL : app, root);
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    calls = g_string_new(NULL);
    g_object_unref(__wrap_g_volume_monitor_get());
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    AppData* app = g_new0(AppData, 1);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
    /* A connected machine whose files are at /virtual/m1 */
    RemoteMachine* rm = g_new0(RemoteMachine, 1);
    rm->id = g_strdup("rem_1");
    rm->name = g_strdup("m1");
    rm->host = g_strdup("h1");
    rm->remote_path = g_strdup("/home/u");
    rm->mount_point = g_strdup("/virtual/m1");
    rm->is_connected = TRUE;
    remote_machine_add(app, rm);
    ExplorerTree* tree = explorer_tree_new();
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 500, 600);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(tree));
    gtk_window_set_child(GTK_WINDOW(win), scroll);
    gtk_window_present(GTK_WINDOW(win));
    ExplorerRow* root = explorer_tree_get_root(tree);
    for (guint round = 0; round < rounds; round++) {
        make_disks();
        app->tree = gtk_side_pick(12) == 0 ? NULL : tree;
        g_free(app->base_dir);
        app->base_dir = some_dir();
        app->sidebar_view = gtk_side_pick(2) ? SIDEBAR_VIEW_REMOTE : gtk_side_pick(3);
        g_free(app->current_remote_id);
        app->current_remote_id = gtk_side_pick(2) ? g_strdup("rem_1") : NULL;
        app->num_workspaces = 1 + gtk_side_pick(3);
        app->current_ws = gtk_side_pick(5) - 1;
        for (gint i = 0; i < 4; i++) {
            g_free(app->workspaces[i].remote_id);
            app->workspaces[i].remote_id = gtk_side_pick(2) ? g_strdup("rem_1") : NULL;
        }
        GString* r = g_string_new(NULL);
        g_string_append_printf(r, "round %u start", round);
        rebuild(app, root, r);
        gtk_side_wait(win, 20);
        state(r, app);
        dump_rows(r, app, root, 0);
        gtk_side_record("start", r->str);
        g_string_free(r, TRUE);
        gint steps = 3 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            r = g_string_new(NULL);
            gint what = gtk_side_pick(21);
            if (what >= 16) what = what == 16 ? 12 : what == 17 ? 13 : 2; /* the disk keys, toggles more often */
            g_string_append_printf(r, "round %u step %d:", round, what);
            fake_disk_fail = gtk_side_pick(3) == 0 ? 1 + gtk_side_pick(2) : 0;
            ExplorerRow* sel = NULL;
            if (what >= 9 && what <= 13) { /* the selection queries and the keys */
                sel = some_row(root);
                if (gtk_side_pick(2) && explorer_row_n_children(root) > 0) { /* a disk mostly */
                    ExplorerRow* disks = explorer_row_child(explorer_row_child(root, 0), 0);
                    guint n = disks != NULL ? explorer_row_n_children(disks) : 0;
                    if (n > 1 && gtk_side_pick(3) != 0) sel = explorer_row_child(disks, 1 + (guint)gtk_side_pick((gint)n - 1));
                    else if (n > 0) sel = explorer_row_child(disks, (guint)gtk_side_pick((gint)n));
                }
                if (sel != NULL && app->tree != NULL && gtk_side_pick(3) != 0) { /* its parents expanded */
                    for (ExplorerRow* p = sel->parent; p != NULL && p != root; p = p->parent) {
                        explorer_tree_set_expanded(tree, p, TRUE);
                    }
                    for (ExplorerRow* p = sel->parent; p != NULL && p != root; p = p->parent) {
                        explorer_tree_set_expanded(tree, p, TRUE);
                    }
                }
                if (sel != NULL && app->tree != NULL && explorer_tree_contains(app->tree, sel)) {
                    explorer_tree_select(tree, sel);
                } else {
                    explorer_tree_unselect_all(tree);
                }
                ExplorerRow* s = explorer_tree_get_selected(tree);
                gchar* p = masked(s != NULL ? s->path : NULL);
                g_string_append_printf(r, " selected %s %s", s != NULL ? s->type : "-", p);
                g_free(p);
            }
            AppData* a = gtk_side_pick(20) == 0 ? NULL : app;
            switch (what) {
            case 0:
            case 1: rebuild(app, root, r); break;
            case 2: {
                ExplorerRow* row = some_row(root);
                gint which = gtk_side_pick(3);
                if (which < 2 && explorer_row_n_children(root) > 0) { /* the machine or Disks often */
                    row = explorer_row_child(root, 0);
                    if (which == 1 && explorer_row_n_children(row) > 0) row = explorer_row_child(row, 0);
                }
                gboolean e = gtk_side_pick(2);
                g_string_append_printf(r, " toggled %s %d -> %d", row != NULL ? row->type : "-", e,
                                       CALL(local_machine_row_toggled)(row, e));
                if (gtk_side_pick(3) != 0) rebuild(app, root, r); /* the view redrawn */
                break;
            }
            case 3: {
                gboolean e = gtk_side_pick(2);
                g_string_append_printf(r, " set_expanded %d", e);
                CALL(local_machine_set_expanded)(e);
                if (!e && gtk_side_pick(2) && explorer_row_n_children(root) > 0) {
                    /* then the machine expanded alone */
                    g_string_append_printf(r, " machine toggled -> %d",
                                           CALL(local_machine_row_toggled)(explorer_row_child(root, 0), TRUE));
                }
                if (gtk_side_pick(3) != 0) rebuild(app, root, r); /* the view redrawn */
                break;
            }
            case 4: {
                const gchar* id = NULL;
                gchar* own = NULL;
                switch (gtk_side_pick(4)) {
                case 0: id = "/"; break;
                case 1: id = "volume:1234-ABCD"; break;
                case 2: id = gtk_side_pick(2) ? "volume:/dev/sr0" : NULL; break;
                default: id = own = disk_path(gtk_side_pick(4)); break;
                }
                gchar* m = masked(id);
                g_string_append_printf(r, " disk %s", m);
                g_free(m);
                disk_text(r, "found", CALL(local_machine_disk)(id));
                g_free(own);
                break;
            }
            case 5: CALL(local_machine_make_current)(a); break;
            case 6: CALL(local_machine_open)(a); break;
            case 7: CALL(local_machine_open_terminal)(a); break;
            case 8: {
                gchar* d = some_dir();
                gchar* m = masked(d);
                g_string_append_printf(r, " open_dir %s", m);
                g_free(m);
                CALL(local_machine_open_dir)(a, d);
                g_free(d);
                break;
            }
            case 9:
                g_string_append_printf(r, " selected %d owns %d", CALL(local_machine_selected)(a),
                                       CALL(local_machine_owns_selected)(a));
                disk_text(r, "selected_disk", CALL(local_machine_selected_disk)(a));
                break;
            case 10:
            case 11: CALL(local_machine_activate_selected)(a); break;
            case 12: {
                const DiskVolume* v = CALL(local_machine_selected_disk)(app);
                if (v != NULL && v->path != NULL && v->mount != NULL && (v->can_eject || v->can_unmount) &&
                    gtk_side_pick(3) != 0) {
                    /* the explorer in the disk, below it or in a sibling */
                    static const gchar* const TAILS[] = {"", "/sub", "x", "x/sub"};
                    g_free(app->base_dir);
                    app->base_dir = g_strconcat(v->path, GTK_SIDE_SOME(TAILS), NULL);
                    gchar* m = masked(app->base_dir);
                    g_string_append_printf(r, " base %s", m);
                    g_free(m);
                }
                CALL(local_machine_toggle_selected)(a);
                break;
            }
            case 13: CALL(local_machine_terminal_selected)(a); break;
            default: {
                static const gchar* const SIGNALS[] = {"mount-added", "volume-removed", "mount-changed"};
                const gchar* s = GTK_SIDE_SOME(SIGNALS);
                g_string_append_printf(r, " signal %s", s);
                GList* objects = g_str_has_prefix(s, "volume") ? fake_volumes : fake_mounts;
                gint burst = 1 + gtk_side_pick(3);
                g_string_append_printf(r, " x%d", burst);
                for (gint k = 0; k < burst && objects != NULL; k++) g_signal_emit_by_name(fake_monitor, s, objects->data);
                gtk_side_wait(win, gtk_side_pick(2) ? 50 : 300);
                break;
            }
            }
            gtk_side_wait(win, 30); /* the mounts and unmounts answer from the main loop */
            state(r, app);
            dump_rows(r, app, root, 0);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
        /* The redraw timer of a signal is not left for the next round */
        gtk_side_wait(win, 260);
        g_string_truncate(calls, 0);
    }
    gtk_window_destroy(GTK_WINDOW(win));
    gtk_side_wait(NULL, 0);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "local_machine", run);
}

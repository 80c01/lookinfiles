/* Differential test of machine_wsl (tools/rust_difftest.sh
 * src/explorer/machine_wsl.c), on the frame of gtk_side.h. explorer_row,
 * explorer_tree, tree_nav, wsl_distros and local_machine are Rust on both
 * sides.
 *
 * Off Windows no distribution is ever listed (wsl.exe is not run): what
 * runs is the rest, on rows the harness makes as remote.c would: local
 * machine rows (expanded or not) with a WSL row and distribution rows below
 * them (or not), other rows. Each round the rows are made again; random
 * steps: machine_wsl_append() (on the local row or NULL, the application
 * or NULL: no row added), forget, restore_expanded, a row toggled (WSL,
 * another), set_expanded, a row selected (or none) and the queries
 * (owns_selected, selected, find), the keys (activate: the WSL row
 * expanded or collapsed; terminal; stop). Compared after each step: the
 * rows with their expanded state, the returns, the events emitted, the
 * notice; terminal_open_command() (C) is replaced (-Wl,--wrap) and its
 * calls recorded.
 *
 * usage: run <rounds> <seed> (gtk_side.h), with
 * EXTRA_LDFLAGS="-Wl,--wrap=terminal_open_command" */
#include "explorer/machine_wsl.h"
#include "core/app_events.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/local_machine.h"
#include "gtk_side.h"

void c_machine_wsl_append(ExplorerRow* local_row, AppData* app);
void c_machine_wsl_forget(void);
void c_machine_wsl_restore_expanded(AppData* app, ExplorerRow* root);
gboolean c_machine_wsl_row_toggled(ExplorerRow* row, gboolean expanded);
void c_machine_wsl_set_expanded(gboolean expanded);
gboolean c_machine_wsl_owns_selected(AppData* app);
const WslDistro* c_machine_wsl_selected(AppData* app);
const WslDistro* c_machine_wsl_find(const gchar* name);
void c_machine_wsl_activate_selected(AppData* app);
void c_machine_wsl_terminal_selected(AppData* app);
void c_machine_wsl_stop_selected(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

void __wrap_terminal_open_command(AppData* app, const gchar* const* argv, const gchar* cwd);
void __wrap_terminal_open_command(AppData* app, const gchar* const* argv, const gchar* cwd) {
    gchar* joined = argv != NULL ? g_strjoinv(" ", (gchar**)argv) : g_strdup("(null)");
    g_string_append_printf(calls, "[terminal %d %s %s]", app != NULL, joined, cwd ? cwd : "(null)");
    g_free(joined);
}

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(calls, "[chrome]");
}

static void on_files(AppData* app) {
    (void)app;
    g_string_append(calls, "[files]");
}

static void dump_rows(GString* r, ExplorerTree* tree, ExplorerRow* row, gint depth) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        g_string_append_printf(r, "\n%*s%s '%s' '%s' glyph %s badge %s expanded %d", depth * 2, "", c->type, c->name,
                               c->path, c->glyph, c->badge, explorer_tree_contains(tree, c) && explorer_tree_is_expanded(tree, c));
        dump_rows(r, tree, c, depth + 1);
    }
}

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

static const gchar* const DISTROS[] = {"Ubuntu", "Debian", "Ubuntu-22.04", "", "été"};

/* Rows as remote.c makes them: local machines with a WSL row (or not) */
static void make_rows(ExplorerTree* tree, ExplorerRow* root) {
    explorer_row_remove_children(root);
    gint n = gtk_side_pick(4);
    for (gint i = 0; i < n; i++) {
        gint kind = gtk_side_pick(5);
        if (kind == 0) {
            explorer_row_append(root, "remote", "m", "m", "rem_1");
            continue;
        }
        ExplorerRow* local = explorer_row_append_container(root, kind == 1 ? "remote" : LOCAL_MACHINE_ROW, "host", "host", "");
        if (gtk_side_pick(3) != 0) {
            ExplorerRow* group = explorer_row_append_container(local, MACHINE_WSL_ROW, "WSL", "WSL", "");
            gint k = gtk_side_pick(3) != 0 ? 1 + gtk_side_pick(3) : 0;
            for (gint j = 0; j < k; j++) {
                const gchar* d = GTK_SIDE_SOME(DISTROS);
                explorer_row_append(group, WSL_DISTRO_ROW, d, d, d);
            }
        }
        if (gtk_side_pick(3) == 0) explorer_row_append_container(local, LOCAL_DISKS_ROW, "Disks", "Disks", "");
        if (gtk_side_pick(2)) explorer_tree_set_expanded(tree, local, TRUE);
    }
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    AppData* app = g_new0(AppData, 1);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
    ExplorerTree* tree = explorer_tree_new();
    GtkWidget* win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 500, 600);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(tree));
    gtk_window_set_child(GTK_WINDOW(win), scroll);
    gtk_window_present(GTK_WINDOW(win));
    ExplorerRow* root = explorer_tree_get_root(tree);
    for (guint round = 0; round < rounds; round++) {
        app->tree = gtk_side_pick(10) == 0 ? NULL : tree;
        app->sidebar_view = gtk_side_pick(2) ? SIDEBAR_VIEW_REMOTE : SIDEBAR_VIEW_FILES;
        make_rows(tree, root);
        if (gtk_side_pick(3) != 0) CALL(machine_wsl_restore_expanded)(app, root); /* as remote.c */
        gint steps = 3 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            GString* r = g_string_new(NULL);
            gint what = gtk_side_pick(16);
            if (what >= 12) what = what < 14 ? 2 : 8; /* restore and Enter more often */
            g_string_append_printf(r, "round %u step %d:", round, what);
            if (what >= 7) {
                ExplorerRow* sel = some_row(root);
                if (gtk_side_pick(2)) { /* a WSL or distribution row mostly, shown */
                    GPtrArray* rows = g_ptr_array_new();
                    all_rows(root, rows);
                    for (guint k = rows->len; k > 0; k--) {
                        ExplorerRow* c = rows->pdata[k - 1];
                        if (!explorer_row_is(c, MACHINE_WSL_ROW) && !explorer_row_is(c, WSL_DISTRO_ROW)) {
                            g_ptr_array_remove_index(rows, k - 1);
                        }
                    }
                    if (rows->len > 0) sel = rows->pdata[gtk_side_pick((gint)rows->len)];
                    g_ptr_array_unref(rows);
                    if (sel != NULL && gtk_side_pick(3) != 0) {
                        for (gint k = 0; k < 2; k++) {
                            for (ExplorerRow* p = sel->parent; p != NULL && p != root; p = p->parent) {
                                explorer_tree_set_expanded(tree, p, TRUE);
                            }
                        }
                    }
                    if (sel != NULL && explorer_row_is(sel, MACHINE_WSL_ROW) && gtk_side_pick(2)) {
                        explorer_tree_set_expanded(tree, sel, TRUE);
                    }
                }
                if (sel != NULL && explorer_tree_contains(tree, sel)) explorer_tree_select(tree, sel);
                else explorer_tree_unselect_all(tree);
                ExplorerRow* s = explorer_tree_get_selected(tree);
                g_string_append_printf(r, " selected %s %s", s != NULL ? s->type : "-", s != NULL ? s->path : "-");
            }
            AppData* a = gtk_side_pick(20) == 0 ? NULL : app;
            switch (what) {
            case 0: {
                ExplorerRow* local = some_row(root);
                CALL(machine_wsl_append)(local, a);
                break;
            }
            case 1: CALL(machine_wsl_forget)(); break;
            case 2: CALL(machine_wsl_restore_expanded)(a, gtk_side_pick(10) == 0 ? NULL : root); break;
            case 3: {
                ExplorerRow* row = some_row(root);
                gboolean e = gtk_side_pick(2);
                g_string_append_printf(r, " toggled %s %d -> %d", row != NULL ? row->type : "-", e,
                                       CALL(machine_wsl_row_toggled)(row, e));
                break;
            }
            case 4: CALL(machine_wsl_set_expanded)(gtk_side_pick(2)); break;
            case 5:
                make_rows(tree, root);
                if (gtk_side_pick(3) != 0) CALL(machine_wsl_restore_expanded)(app, root);
                break;
            case 6: {
                const gchar* name = gtk_side_pick(4) == 0 ? NULL : GTK_SIDE_SOME(DISTROS);
                g_string_append_printf(r, " find %s -> %d", name ? name : "(null)", CALL(machine_wsl_find)(name) != NULL);
                break;
            }
            case 7:
                g_string_append_printf(r, " owns %d selected %d", CALL(machine_wsl_owns_selected)(a),
                                       CALL(machine_wsl_selected)(a) != NULL);
                break;
            case 8:
            case 9: CALL(machine_wsl_activate_selected)(a); break;
            case 10: CALL(machine_wsl_terminal_selected)(a); break;
            default: CALL(machine_wsl_stop_selected)(a); break;
            }
            gtk_side_wait(win, 10);
            const gchar* notice = app_notice_get(app, NULL, NULL);
            g_string_append_printf(r, "\ncalls %s notice %s", calls->str, notice ? notice : "(null)");
            g_string_truncate(calls, 0);
            dump_rows(r, tree, root, 0);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
    }
    gtk_window_destroy(GTK_WINDOW(win));
    gtk_side_wait(NULL, 0);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "machine_wsl", run);
}

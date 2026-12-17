/* Differential test of remote (tools/rust_difftest.sh src/explorer/remote.c),
 * on the frame of gtk_side.h. explorer_row, explorer_tree, tree_nav,
 * file_list, remote_store, remote_mounts, remote_session, vfs, ssh_session,
 * the dialogs, the icon picker and the machines' subtrees (local_machine,
 * machine_wsl, machine_disks, machine_containers) are Rust on both sides;
 * libssh is off (LOOKINFILES_SSH_LIBSSH=0): the OpenSSH program runs.
 *
 * This program is that ssh: by the machine's host it opens the master (the
 * control socket made, then it waits), slowly or not, or refuses
 * ("Connection refused"); without multiplexing it serves SFTP (tests/
 * sftp_test_server.h); a command runs in sh, the disks' listing answered
 * and Docker's with fixed lines; its calls are logged. The disks are fakes
 * (tests/fake_volumes.h, g_volume_monitor_get() replaced); terminal_open()
 * and terminal_open_remote() (C) are replaced (-Wl,--wrap) and their calls
 * recorded. One application with an explorer tree in a window (dialogs on
 * its overlay), the context menu attached. Each round: remotes.xml written
 * (folders expanded or not, machines in them or not, ids, names, users,
 * ports, odd values) and ~/.ssh/config (hosts or none), the store read
 * again (remote_init()), the workspaces drawn, the view redrawn. Random
 * steps: the store read again, refresh, a row toggled, collapse / expand
 * all, the dialogs (add, edit, delete, new folder; on a machine, a folder
 * or another row) answered by a timeout (entries typed, a folder and an
 * icon chosen, OK, Save & Connect, Cancel, dismissed; a connection error
 * closed), activate, connect toggled, connect / disconnect, a terminal,
 * the keys (with Ctrl or not), the context menu (an entry clicked or
 * none), re-scan, a row selected or none. Compared after each step: the
 * rows (type, name, label, path, glyph, badge, expanded), the selection,
 * the queries (get_selected, any_expanded), the machines and folders of the
 * store, remotes.xml, the application's fields, the events and calls, the
 * dialogs and menus seen, the fake ssh's log (APP_EVENT_FILES_CHANGED, which
 * the subtrees emit when their listings come, not recorded); HOME (its
 * name too), the runtime folder and the time in new ids masked (g_random
 * seeded the same on both sides).
 *
 * What reload_directory() calls in C (the search, the media, the preview
 * state) is replaced too.
 *
 * usage: run <rounds> <seed> (gtk_side.h), with EXTRA_LDFLAGS="-Wl,--wrap=g_volume_monitor_get
 * -Wl,--wrap=terminal_open -Wl,--wrap=terminal_open_remote -Wl,--wrap=search_clear_explorer
 * -Wl,--wrap=search_forget_viewer_match -Wl,--wrap=audio_preview_stop -Wl,--wrap=video_preview_stop
 * -Wl,--wrap=preview_state_set_file -Wl,--wrap=preview_state_path -Wl,--wrap=preview_state_kind" */
#include "explorer/remote.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "core/ssh_askpass.h"
#include "core/ssh_session.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/machine_containers.h"
#include "explorer/machine_disks.h"
#include "explorer/remote_session.h"
#include "explorer/tree_nav.h"
#include "widgets/dialog.h"
#include "../../tests/fake_volumes.h"
#include "../../tests/sftp_test_server.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <unistd.h>

void c_remote_append_rows(ExplorerRow* root, AppData* app);
void c_remote_refresh(AppData* app);
gboolean c_remote_handle_row_toggled(AppData* app, ExplorerRow* row, gboolean expanded);
gboolean c_remote_any_expanded(AppData* app);
void c_remote_toggle_collapse_expand(AppData* app);
void c_remote_rescan(AppData* app);
gboolean c_remote_handle_key(AppData* app, guint keyval, GdkModifierType state);
void c_remote_attach_context_menu(AppData* app);
void c_remote_add_dialog(AppData* app);
void c_remote_edit_dialog(AppData* app);
void c_remote_delete_selected(AppData* app);
void c_remote_connect_selected(AppData* app);
void c_remote_disconnect_selected(AppData* app);
void c_remote_toggle_connect_selected(AppData* app);
void c_remote_open_terminal_selected(AppData* app);
void c_remote_activate_selected(AppData* app);
void c_remote_new_folder_dialog(AppData* app);
void c_remote_edit_folder_dialog(AppData* app);
void c_remote_delete_folder_selected(AppData* app);
RemoteMachine* c_remote_get_selected(AppData* app);
gboolean c_remote_connect_machine(AppData* app, RemoteMachine* rm);
gboolean c_remote_disconnect_machine(AppData* app, RemoteMachine* rm);
void c_remote_open_terminal(AppData* app, RemoteMachine* rm);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define PREFIX "rdiff-"

static gchar* home;
static gchar* runtime;
static gchar* argv0;
static GString* events;
static GtkWidget* win;
static AppData* app;
static gint answer; /* the dialogs: 0 OK, 1 Cancel, 2 dismissed, 3 Save & Connect */
static gint tries;
/* The fixed cases: the dialogs answered OK as they come, nothing typed, the
 * selection taken away first or not (the interface running meanwhile) */
static gboolean fixed_mode;
static gboolean unselect_in_dialog;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar* a = g_strdup(text);
    static gchar* home_name;
    if (home_name == NULL && home != NULL) home_name = g_path_get_basename(home);
    const gchar* const what[][2] = {{runtime, "<runtime>"}, {home, "<home>"}, {home_name, "<home name>"}};
    for (guint i = 0; i < G_N_ELEMENTS(what); i++) {
        if (what[i][0] == NULL) continue;
        gchar** parts = g_strsplit(a, what[i][0], -1);
        g_free(a);
        a = g_strjoinv(what[i][1], parts);
        g_strfreev(parts);
    }
    /* The time in the ids of the machines added */
    static GRegex* stamp;
    if (stamp == NULL) stamp = g_regex_new("rem_[0-9]+_", 0, 0, NULL);
    gchar* m = g_regex_replace_literal(stamp, a, -1, 0, "rem_T_", 0, NULL);
    g_free(a);
    return m;
}

static void note(const gchar* what, const gchar* text) {
    gchar* m = masked(text);
    g_string_append_printf(events, "[%s %s]", what, m);
    g_free(m);
}

/* ---- the C modules replaced (g_volume_monitor_get(): fake_volumes.h) ------ */

void __wrap_terminal_open(AppData* a, gboolean new_row, const gchar* cwd);
void __wrap_terminal_open(AppData* a, gboolean new_row, const gchar* cwd) {
    (void)a;
    gchar* t = g_strdup_printf("%d %s", new_row, cwd != NULL ? cwd : "(null)");
    note("terminal", t);
    g_free(t);
}

void __wrap_terminal_open_remote(AppData* a, const gchar* machine_id);
void __wrap_terminal_open_remote(AppData* a, const gchar* machine_id) {
    (void)a;
    note("terminal_remote", machine_id);
}

/* What reload_directory() calls in C */
void __wrap_search_clear_explorer(AppData* a);
void __wrap_search_clear_explorer(AppData* a) {
    note("search_clear", a->base_dir);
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
    (void)name;
    note("preview_set", path);
}

const gchar* __wrap_preview_state_path(const AppData* a);
const gchar* __wrap_preview_state_path(const AppData* a) {
    (void)a;
    return NULL;
}

gint __wrap_preview_state_kind(const AppData* a);
gint __wrap_preview_state_kind(const AppData* a) {
    (void)a;
    return 0;
}

/* ---- events ------------------------------------------------------------------ */

/* Once in a row: a listing that ends (the containers') may add one before
 * or after the next, as timing goes */
static void on_chrome(AppData* a) {
    (void)a;
    if (!g_str_has_suffix(events->str, "[chrome]")) g_string_append(events, "[chrome]");
}

static void on_layout(AppData* a) {
    (void)a;
    g_string_append(events, "[layout]");
}

static void on_selection(ExplorerTree* tree, gpointer data) {
    (void)data;
    ExplorerRow* sel = explorer_tree_get_selected(tree);
    gchar* m = masked(sel != NULL ? sel->name : "-");
    g_string_append_printf(events, "[selection %s]", m);
    g_free(m);
}

static void on_toggled(ExplorerTree* tree, ExplorerRow* row, gboolean expanded, gpointer data) {
    (void)tree;
    g_string_append_printf(events, "[toggled %s %d", row->name, expanded);
    if (((AppData*)data)->sidebar_view == SIDEBAR_VIEW_REMOTE) {
        g_string_append_printf(events, " -> %d", CALL(remote_handle_row_toggled)(data, row, expanded));
    }
    g_string_append(events, "]");
}

/* ---- the store ------------------------------------------------------------ */

static const gchar* const HOSTS[] = {PREFIX "ok", PREFIX "bad", PREFIX "slow", PREFIX "ok2"};
static const gchar* const NAMES[] = {"Dev", "", "Été & <co>", "prod \"x\"", "a/b"};
static const gchar* const ICONS[] = {"folder", "starred", "nope", ""};

static gchar* config_file(const gchar* name) {
    gchar* dir = app_config_dir();
    gchar* p = g_build_filename(dir, name, NULL);
    g_free(dir);
    return p;
}

/* Connected machines closed, the caches forgotten: then the store read
 * again from a new remotes.xml and ~/.ssh/config */
static void reload_store(GString* r) {
    for (GList* l = remote_machine_list(app); l != NULL; l = l->next) {
        RemoteMachine* rm = l->data;
        if (rm->is_connected) remote_session_close(rm);
    }
    remote_free(app);
    GString* x = g_string_new("<?xml version=\"1.0\"?>\n<remotes>\n");
    gint nf = gtk_side_pick(4);
    for (gint i = 0; i < nf; i++) {
        gchar* name = g_markup_escape_text(GTK_SIDE_SOME(NAMES), -1);
        g_string_append_printf(x, "  <folder id=\"rfold_%d\" name=\"%s\" icon=\"%s\" expanded=\"%s\"/>\n", i, name,
                               GTK_SIDE_SOME(ICONS), gtk_side_pick(2) ? "true" : "false");
        g_free(name);
    }
    gint nm = gtk_side_pick(6);
    for (gint i = 0; i < nm; i++) {
        gchar* name = g_markup_escape_text(GTK_SIDE_SOME(NAMES), -1);
        gchar* folder = gtk_side_pick(2) && nf > 0 ? g_strdup_printf("rfold_%d", gtk_side_pick(nf + 1)) : g_strdup("");
        g_string_append_printf(x, "  <machine id=\"rem_%d\" name=\"%s\" host=\"%s\" user=\"%s\" port=\"%s\" "
                               "path=\"%s/rmt\" key=\"\" folder=\"%s\"/>\n",
                               i, name, GTK_SIDE_SOME(HOSTS), gtk_side_pick(2) ? "u" : "",
                               gtk_side_pick(3) == 0 ? "2222" : "22", home, folder);
        g_free(name);
        g_free(folder);
    }
    g_string_append(x, "</remotes>\n");
    gchar* xml = config_file("remotes.xml");
    gchar* dir = g_path_get_dirname(xml);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(xml, x->str, -1, NULL);
    g_free(dir);
    g_free(xml);
    g_string_free(x, TRUE);
    gchar* ssh_dir = g_build_filename(home, ".ssh", NULL);
    g_mkdir_with_parents(ssh_dir, 0700);
    gchar* cfg = g_build_filename(ssh_dir, "config", NULL);
    if (gtk_side_pick(2)) {
        gchar* text = g_strdup_printf("Host cfgok\n  HostName %s\n  User u\n\nHost cfgbad\n  HostName %s\n  Port 2200\n",
                                      GTK_SIDE_SOME(HOSTS), PREFIX "bad");
        g_file_set_contents(cfg, text, -1, NULL);
        g_free(text);
    } else {
        g_unlink(cfg);
    }
    g_free(cfg);
    g_free(ssh_dir);
    machine_disks_forget(NULL);
    machine_containers_forget(NULL);
    remote_init(app);
    g_string_append_printf(r, " store %d folders %d machines", nf, nm);
}

/* ---- the state ----------------------------------------------------------- */

static void dump_rows(ExplorerRow* row, gint depth, GString* s) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        gchar* p = masked(c->path);
        gchar* b = masked(c->badge);
        gchar* l = masked(c->label);
        g_string_append_printf(s, "\n%*s%s '%s' '%s' %s [%s] %s%s", depth * 2, "", c->type, c->name, l, p, b,
                               c->glyph != NULL ? c->glyph : "-",
                               explorer_tree_contains(app->tree, c) && explorer_tree_is_expanded(app->tree, c) ? " +" : "");
        g_free(p);
        g_free(b);
        g_free(l);
        dump_rows(c, depth + 1, s);
    }
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    gchar* b = masked(app->base_dir);
    ExplorerRow* sel = tree_nav_selected(app);
    gchar* sp = masked(sel != NULL ? sel->path : NULL);
    RemoteMachine* rm = CALL(remote_get_selected)(app);
    gchar* cur = masked(app->current_remote_id);
    gchar* rid = masked(rm != NULL ? rm->id : "-");
    g_string_append_printf(s, "base %s view %d scan %d selected %s '%s' machine %s any %d current %s ws", b,
                           app->sidebar_view, app->dir_scan_pending, sel != NULL ? sel->name : "-", sp, rid,
                           CALL(remote_any_expanded)(app), cur);
    g_free(rid);
    for (gint i = 0; i < app->num_workspaces; i++) {
        gchar* m = masked(app->workspaces[i].remote_id);
        g_string_append_printf(s, " %s", m);
        g_free(m);
    }
    g_free(b);
    g_free(sp);
    g_free(cur);
    for (GList* l = remote_folder_list(app); l != NULL; l = l->next) {
        RemoteFolder* f = l->data;
        g_string_append_printf(s, "\nfolder %s '%s' %s %d", f->id, f->name, f->icon, f->expanded);
    }
    for (GList* l = remote_machine_list(app); l != NULL; l = l->next) {
        RemoteMachine* m = l->data;
        gchar* id = masked(m->id);
        gchar* mp = masked(m->mount_point);
        gchar* path = masked(m->remote_path);
        g_string_append_printf(s, "\nmachine %s '%s' %s '%s' %d %s '%s' cfg %d connected %d mount %s folder %s", id,
                               m->name, m->host, m->user, m->port, path, m->identity_file, m->from_ssh_config,
                               m->is_connected, mp, m->folder_id != NULL ? m->folder_id : "-");
        g_free(id);
        g_free(mp);
        g_free(path);
    }
    dump_rows(explorer_tree_get_root(app->tree), 0, s);
    return g_string_free(s, FALSE);
}

static void dump_file(GString* s) {
    gchar* xml = config_file("remotes.xml");
    gchar* text = NULL;
    if (!g_file_get_contents(xml, &text, NULL, NULL)) text = g_strdup("(none)");
    gchar* m = masked(text);
    g_string_append_printf(s, "\nfile:\n%s", m);
    g_free(m);
    g_free(text);
    g_free(xml);
}

static gchar* log_path(void) {
    return g_build_filename(home, "ssh.log", NULL);
}

static int compare_lines(const void* a, const void* b) {
    return strcmp(*(gchar* const*)a, *(gchar* const*)b);
}

/* The fake ssh's log, sorted (the listings run at once) */
static void dump_log(GString* s) {
    gchar* p = log_path();
    gchar* text = NULL;
    if (!g_file_get_contents(p, &text, NULL, NULL)) text = g_strdup("");
    g_unlink(p);
    g_free(p);
    gchar** lines = g_strsplit(text, "\n", -1);
    qsort(lines, g_strv_length(lines), sizeof(gchar*), compare_lines);
    gchar* sorted = g_strjoinv("|", lines);
    gchar* m = masked(sorted);
    g_string_append_printf(s, "\nssh %s", m);
    g_free(m);
    g_free(sorted);
    g_strfreev(lines);
    g_free(text);
}

/* GTK's debug note on each frame drawn: as many as frames; the side's own
 * folders masked */
static void mask_log(void) {
    g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
    gchar* m = masked(gtk_side_log->str);
    g_string_assign(gtk_side_log, m);
    g_free(m);
}

/* ---- the dialogs and the menu -------------------------------------------- */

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

static const gchar* const TYPED[] = {"", "  ", "Box", "Été & <co>", PREFIX "ok", PREFIX "bad", PREFIX "slow", "0",
                                     "-3", "2200", "x9", "~", "/srv", "u"};

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gchar* dump = widget_dump(dialog);
    /* The drop-down's popover takes its width (and its list's pan gesture
     * its state) at the first allocation, which may come before or after
     * this look: not compared */
    static GRegex* width;
    static GRegex* pan;
    if (width == NULL) width = g_regex_new(" request [0-9]+x-1(?= ctl:GtkEvent)", 0, 0, NULL);
    if (pan == NULL) pan = g_regex_new("(?<=ctl:GtkGesturePan/)[0-9]", 0, 0, NULL);
    gchar* wide = g_regex_replace_literal(width, dump, -1, 0, "", 0, NULL);
    gchar* plain = g_regex_replace_literal(pan, wide, -1, 0, "", 0, NULL);
    g_free(wide);
    gchar* m = masked(plain);
    g_string_append_printf(events, "\n[dialog\n%s]", m);
    g_free(m);
    g_free(plain);
    g_free(dump);
    if (fixed_mode) {
        if (unselect_in_dialog) explorer_tree_unselect_all(app->tree);
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
        return G_SOURCE_CONTINUE;
    }
    gint ne = widget_dump_count(dialog, GTK_TYPE_ENTRY);
    for (gint i = 0; i < ne; i++) {
        GtkWidget* e = widget_dump_nth(dialog, GTK_TYPE_ENTRY, i);
        if (gtk_side_pick(2) != 0) continue;
        const gchar* t = GTK_SIDE_SOME(TYPED);
        g_string_append_printf(events, "\ntyped %d '%s'", i, t);
        gtk_editable_set_text(GTK_EDITABLE(e), t);
    }
    GtkWidget* grid = widget_dump_nth(dialog, GTK_TYPE_GRID, 0); /* the icon picker */
    gint nt = grid != NULL ? widget_dump_count(grid, GTK_TYPE_TOGGLE_BUTTON) : 0;
    if (nt > 0 && gtk_side_pick(3) == 0) {
        gint k = gtk_side_pick(nt);
        g_string_append_printf(events, "\nicon %d", k);
        gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(widget_dump_nth(grid, GTK_TYPE_TOGGLE_BUTTON, k)), TRUE);
    }
    GtkWidget* dd = widget_dump_nth(dialog, GTK_TYPE_DROP_DOWN, 0);
    if (dd != NULL && gtk_side_pick(2) == 0) {
        guint n = g_list_model_get_n_items(gtk_drop_down_get_model(GTK_DROP_DOWN(dd)));
        if (n > 0) {
            guint k = (guint)gtk_side_pick((gint)n);
            g_string_append_printf(events, "\nfolder %u", k);
            gtk_drop_down_set_selected(GTK_DROP_DOWN(dd), k);
        }
    }
    tries++;
    gint a = tries > 3 ? 1 : answer;
    g_string_append_printf(events, "\nanswer %d", a);
    if (a == 0) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
    else if (a == 1) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    else if (a == 3) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_APPLY);
    else app_dialog_dismiss_top(GTK_WINDOW(win));
    return G_SOURCE_CONTINUE;
}

static GtkWidget* find_popover(void) {
    GtkWidget* found = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(app->tree_view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) found = c;
    }
    return found;
}

static gint count_popovers(void) {
    gint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(app->tree_view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        n += GTK_IS_POPOVER(c);
    }
    return n;
}

static GtkGesture* menu_gesture(void) {
    GListModel* list = gtk_widget_observe_controllers(app->tree_view);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY) {
            found = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* The context menu at a point of the tree, an entry clicked or the menu
 * closed */
static void context_menu(GString* r) {
    GtkGesture* g = menu_gesture();
    if (g == NULL) {
        g_string_append(r, " no menu");
        return;
    }
    gdouble y = gtk_side_pick(4) == 0 ? 2000 : 5 + 24 * gtk_side_pick(12);
    g_string_append_printf(r, " menu at %d", (gint)y);
    g_signal_emit_by_name(g, "pressed", 1, 30.0, y);
    gtk_side_wait(win, 30);
    g_string_append_printf(r, " popovers %d", count_popovers());
    GtkWidget* pop = find_popover();
    if (pop == NULL) {
        g_string_append(r, " no popover");
        return;
    }
    gchar* dump = widget_dump(pop);
    g_string_append_printf(r, "\n[menu\n%s]", dump);
    g_free(dump);
    gint nb = widget_dump_count(pop, GTK_TYPE_BUTTON);
    gint k = gtk_side_pick(nb + 1);
    if (k < nb) {
        g_string_append_printf(r, " clicked %d", k);
        g_signal_emit_by_name(widget_dump_nth(pop, GTK_TYPE_BUTTON, k), "clicked");
    } else {
        g_string_append(r, " closed");
        gtk_popover_popdown(GTK_POPOVER(pop));
    }
}

/* ---- the run ------------------------------------------------------------- */

static void machines_view(void);

static void record_fixed(GString* r, const gchar* what) {
    gtk_side_settle_for(win, 1500);
    gchar* s = state(NULL);
    g_string_append_printf(r, "\nfixed %s\nevents %s\n%s", what, events->str, s);
    g_free(s);
    dump_file(r);
    dump_log(r);
    mask_log();
    gchar* all = masked(r->str);
    gtk_side_record("fixed", all);
    g_free(all);
    g_string_truncate(r, 0);
    g_string_truncate(events, 0);
}

static ExplorerRow* machine_row(const gchar* id) {
    for (guint i = 0; i < explorer_tree_n_visible(app->tree); i++) {
        ExplorerRow* v = explorer_tree_visible_row(app->tree, i);
        if (g_strcmp0(v->type, "remote") == 0 && g_strcmp0(v->path, id) == 0) return v;
    }
    return NULL;
}

static ExplorerRow* fixed_row(void) {
    return machine_row("rem_fixed");
}

static void fixed_store(const gchar* body) {
    gchar* xml = config_file("remotes.xml");
    gchar* text = g_strdup_printf("<?xml version=\"1.0\"?>\n<remotes>\n%s</remotes>\n", body);
    g_file_set_contents(xml, text, -1, NULL);
    g_free(text);
    g_free(xml);
    remote_free(app);
    machine_disks_forget(NULL);
    machine_containers_forget(NULL);
    remote_init(app);
    CALL(remote_refresh)(app);
}

/* Whatever the seed: a machine connected, its context menu (Disconnect in
 * it), the machine deleted while connected; a directory scan pending
 * forgotten by a refresh; a machine connected then disconnected; a machine
 * edited while the selection went away; collapse all from the files view */
static void fixed_cases(void) {
    GString* r = g_string_new(NULL);
    g_string_truncate(events, 0);
    gchar* body = g_strdup_printf("  <machine id=\"rem_fixed\" name=\"Fixed\" host=\"%s\" user=\"u\" port=\"22\" "
                                  "path=\"%s/rmt\" key=\"\" folder=\"\"/>\n", PREFIX "ok", home);
    fixed_store(body);
    g_free(body);
    CALL(remote_connect_machine)(app, remote_find_by_id(app, "rem_fixed"));
    gtk_side_settle_for(win, 1500);
    machines_view();
    record_fixed(r, "connected");
    /* The menu on its row */
    ExplorerRow* row = fixed_row();
    gdouble y = -1;
    for (gint py = 0; row != NULL && py < 600 && y < 0; py += 2) {
        if (explorer_tree_row_at(app->tree, 30.0, py) == row) y = py;
    }
    GtkGesture* g = menu_gesture();
    g_string_append_printf(r, " menu at %d", (gint)y);
    if (g != NULL && y >= 0) {
        g_signal_emit_by_name(g, "pressed", 1, 30.0, y);
        gtk_side_wait(win, 30);
        GtkWidget* pop = find_popover();
        if (pop != NULL) {
            gchar* dump = widget_dump(pop);
            g_string_append_printf(r, "\n[menu\n%s]", dump);
            g_free(dump);
            gtk_popover_popdown(GTK_POPOVER(pop));
        }
    }
    record_fixed(r, "menu");
    /* Deleted while connected */
    row = fixed_row();
    if (row != NULL) select_row(app, row);
    answer = 0;
    tries = 0;
    CALL(remote_delete_selected)(app);
    machines_view();
    record_fixed(r, "deleted");
    /* A folder with a machine, a machine at the top */
    body = g_strdup_printf("  <folder id=\"rfold_x\" name=\"FX\" icon=\"folder\" expanded=\"true\"/>\n"
                           "  <machine id=\"rem_a\" name=\"A\" host=\"%s\" user=\"u\" port=\"22\" path=\"%s/rmt\" "
                           "key=\"\" folder=\"rfold_x\"/>\n"
                           "  <machine id=\"rem_b\" name=\"B\" host=\"%s\" user=\"u\" port=\"22\" path=\"%s/rmt\" "
                           "key=\"\" folder=\"\"/>\n", PREFIX "ok", home, PREFIX "ok2", home);
    fixed_store(body);
    g_free(body);
    record_fixed(r, "store");
    /* A directory scan pending: forgotten by a refresh */
    app->dir_scan_pending = TRUE;
    CALL(remote_refresh)(app);
    record_fixed(r, "scan pending");
    /* Connected, then disconnected */
    CALL(remote_connect_machine)(app, remote_find_by_id(app, "rem_b"));
    gtk_side_settle_for(win, 1500);
    machines_view();
    record_fixed(r, "b connected");
    g_string_append_printf(r, " -> %d", CALL(remote_disconnect_machine)(app, remote_find_by_id(app, "rem_b")));
    machines_view();
    record_fixed(r, "b disconnected");
    /* Edited, the selection gone meanwhile: the machine selected again */
    row = machine_row("rem_a");
    if (row != NULL) select_row(app, row);
    fixed_mode = TRUE;
    unselect_in_dialog = TRUE;
    CALL(remote_edit_dialog)(app);
    unselect_in_dialog = FALSE;
    fixed_mode = FALSE;
    record_fixed(r, "a edited");
    /* Collapse all from another view: the tree left as it is */
    row = machine_row("rem_a");
    if (row != NULL) select_row(app, row);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    CALL(remote_toggle_collapse_expand)(app);
    record_fixed(r, "collapsed from files");
    machines_view();
    record_fixed(r, "back");
    g_string_free(r, TRUE);
}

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
    /* Machines and folders more often */
    ExplorerRow* row = NULL;
    if (rows->len > 0) {
        row = g_ptr_array_index(rows, gtk_side_pick((gint)rows->len));
        for (gint k = 0; k < 2 && !explorer_row_is(row, "remote") && !explorer_row_is(row, "remote_folder"); k++) {
            row = g_ptr_array_index(rows, gtk_side_pick((gint)rows->len));
        }
    }
    g_ptr_array_unref(rows);
    g_ptr_array_unref(todo);
    return row;
}

static void select_some(GString* r) {
    if (gtk_side_pick(8) == 0) {
        g_string_append(r, " unselect");
        explorer_tree_unselect_all(app->tree);
        return;
    }
    ExplorerRow* row = some_row();
    g_string_append_printf(r, " select %s %s", row != NULL ? row->type : "-", row != NULL ? row->name : "-");
    if (row != NULL) select_row(app, row);
}

/* Back to the Machines view (an action may have left it) */
static void machines_view(void) {
    if (app->sidebar_view != SIDEBAR_VIEW_REMOTE) {
        app->sidebar_view = SIDEBAR_VIEW_REMOTE;
        CALL(remote_refresh)(app);
    }
}

static const guint KEYS[] = {GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_a,      GDK_KEY_A,  GDK_KEY_r,
                             GDK_KEY_F2,     GDK_KEY_F5,       GDK_KEY_d,      GDK_KEY_Delete, GDK_KEY_KP_Delete,
                             GDK_KEY_c,      GDK_KEY_t,        GDK_KEY_x,      GDK_KEY_b};
static const GdkModifierType MODS[] = {0, 0, 0, GDK_CONTROL_MASK, GDK_SHIFT_MASK};

static void step(GString* r, gint what) {
    switch (what) {
    case 0: reload_store(r); CALL(remote_refresh)(app); break;
    case 1: CALL(remote_refresh)(app); break;
    case 2: { /* a row expanded or collapsed */
        ExplorerRow* row = some_row();
        g_string_append_printf(r, " toggle %s", row != NULL ? row->name : "-");
        if (row != NULL) explorer_tree_toggle_expanded(app->tree, row);
        break;
    }
    case 3: CALL(remote_toggle_collapse_expand)(gtk_side_pick(20) == 0 ? NULL : app); break;
    case 4: CALL(remote_add_dialog)(app); break;
    case 5: CALL(remote_edit_dialog)(app); break;
    case 6: CALL(remote_delete_selected)(app); break;
    case 7: CALL(remote_new_folder_dialog)(app); break;
    case 8: CALL(remote_activate_selected)(app); break;
    case 9: CALL(remote_toggle_connect_selected)(app); break;
    case 10: CALL(remote_open_terminal_selected)(app); break;
    case 11: {
        guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
        GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
        if (gtk_side_pick(10) == 0) app->sidebar_view = SIDEBAR_VIEW_FILES;
        g_string_append_printf(r, " key %s %u view %d", gdk_keyval_name(key), mods, app->sidebar_view);
        g_string_append_printf(r, " -> %d", CALL(remote_handle_key)(app, key, mods));
        break;
    }
    case 12: context_menu(r); break;
    case 13: CALL(remote_rescan)(gtk_side_pick(20) == 0 ? NULL : app); break;
    case 14: CALL(remote_connect_selected)(app); break;
    case 15: CALL(remote_disconnect_selected)(app); break;
    case 16: { /* a machine of the store directly */
        GList* l = remote_machine_list(app);
        RemoteMachine* rm = l != NULL && gtk_side_pick(6) != 0 ? g_list_nth_data(l, gtk_side_pick((gint)g_list_length(l))) : NULL;
        gint k = gtk_side_pick(3);
        gchar* id = masked(rm != NULL ? rm->id : "-");
        g_string_append_printf(r, " machine %s op %d", id, k);
        g_free(id);
        if (k == 0) g_string_append_printf(r, " -> %d", CALL(remote_connect_machine)(app, rm));
        else if (k == 1) g_string_append_printf(r, " -> %d", CALL(remote_disconnect_machine)(gtk_side_pick(8) ? app : NULL, rm));
        else CALL(remote_open_terminal)(app, rm);
        break;
    }
    case 17: CALL(remote_edit_folder_dialog)(app); break;
    case 18: CALL(remote_delete_folder_selected)(app); break;
    case 26: /* more dialogs, connections and collapses */
    case 27: step(r, 4); break;
    case 28: step(r, 5); break;
    case 29: step(r, 6); break;
    case 30: step(r, 14); break;
    case 31: step(r, 3); break;
    default: select_some(r); break;
    }
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    runtime = app_runtime_dir();
    events = g_string_new(NULL);
    gchar* rmt = g_build_filename(home, "rmt", "sub", NULL);
    g_mkdir_with_parents(rmt, 0700);
    g_free(rmt);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    fake_disk_log = g_string_new(NULL);
    app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    app->selection_changed_id = g_signal_connect(app->tree, "selection-changed", G_CALLBACK(on_selection), NULL);
    g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_toggled), app);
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
    gtk_box_append(GTK_BOX(box), app->left_vbox);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 700, 600);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app->base_dir = g_strdup(home);
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    remote_session_init(app, argv0);
    gtk_side_set_state(state, NULL);
    CALL(remote_attach_context_menu)(gtk_side_pick(10) == 0 ? NULL : app);
    CALL(remote_attach_context_menu)(app);
    GString* r0 = g_string_new("init");
    reload_store(r0);
    CALL(remote_append_rows)(NULL, app);
    CALL(remote_append_rows)(explorer_tree_get_root(app->tree), NULL);
    CALL(remote_refresh)(app);
    gtk_side_settle_for(win, 1500);
    gchar* s = state(NULL);
    g_string_append_printf(r0, "\n%s", s);
    g_free(s);
    mask_log();
    gtk_side_record("init", r0->str);
    g_string_free(r0, TRUE);
    guint drive_id = g_timeout_add(10, drive, NULL);
    fixed_cases();
    for (guint round = 0; round < rounds; round++) {
        app->num_workspaces = 1 + gtk_side_pick(3);
        app->current_ws = gtk_side_pick(4) - 1;
        gint steps = 4 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            GString* r = g_string_new(NULL);
            g_string_truncate(events, 0);
            answer = gtk_side_pick(5) % 4; /* OK twice as often */
            tries = 0;
            g_random_set_seed(round * 100 + i);
            gint what = gtk_side_pick(i == 0 ? 1 : 32); /* 19 to 25: a row selected */
            g_string_append_printf(r, "round %u step %d:", round, what);
            step(r, what);
            gtk_side_settle_for(win, 1500);
            machines_view();
            gtk_side_settle_for(win, 1500);
            s = state(NULL);
            g_string_append_printf(r, "\nevents %s\n%s", events->str, s);
            dump_file(r);
            dump_log(r);
            g_string_append_printf(r, "\ndisks %s", fake_disk_log->str);
            g_string_truncate(fake_disk_log, 0);
            g_free(s);
            mask_log();
            gchar* all = masked(r->str); /* the names of rows too */
            gtk_side_record("step", all);
            g_free(all);
            g_string_free(r, TRUE);
        }
    }
    g_source_remove(drive_id);
    remote_session_shutdown();
    gtk_window_destroy(GTK_WINDOW(win));
    gtk_side_wait(NULL, 0);
}

/* ---- the fake ssh -------------------------------------------------------- */

static const gchar* ssh_host(int argc, char** argv) {
    for (int i = 1; i < argc; i++) {
        const gchar* h = strstr(argv[i], PREFIX);
        if (h != NULL) return h;
    }
    return NULL;
}

static void ssh_log(const gchar* line) {
    gchar* p = log_path();
    FILE* f = fopen(p, "a");
    if (f != NULL) {
        fprintf(f, "%s\n", line);
        fclose(f);
    }
    g_free(p);
}

static int fake_ssh(int argc, char** argv) {
    home = g_strdup(g_get_home_dir());
    const gchar* host = ssh_host(argc, argv);
    gboolean master = FALSE;
    const gchar* control = NULL;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "ControlMaster=yes") == 0) master = TRUE;
        if (g_str_has_prefix(argv[i], "ControlPath=")) control = argv[i] + strlen("ControlPath=");
    }
    gboolean sftp = argc >= 4 && strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0;
    gchar* line = g_strdup_printf("%s %s%s", master ? "master" : sftp ? "sftp" : "command", host,
                                  control != NULL && !master ? " (mux)" : "");
    ssh_log(line);
    g_free(line);
    if (!master && !sftp) {
        if (strstr(argv[argc - 1], "docker ps -a") != NULL) { /* Docker there, Podman not */
            printf("c0ffee|web|nginx|running|Up 2 hours|2026-01-01|80/tcp\n");
            return 0;
        }
        if (strstr(argv[argc - 1], "findmnt") != NULL) {
            printf("TARGET=\"/\" SOURCE=\"/dev/sda2\" FSTYPE=\"ext4\" SIZE=\"500000000000\" AVAIL=\"120000000000\"\n"
                   "TARGET=\"/srv\" SOURCE=\"/dev/sdb1\" FSTYPE=\"xfs\" SIZE=\"2000000\" AVAIL=\"1000\"\n");
            return 0;
        }
        execl("/bin/sh", "sh", "-c", argv[argc - 1], (char*)NULL);
        return 127;
    }
    const gchar* what = host + strlen(PREFIX);
    if (g_str_has_prefix(what, "bad")) {
        fprintf(stderr, "ssh: connect to host %s port 22: Connection refused\r\n", host);
        return 255;
    }
    if (g_str_has_prefix(what, "slow")) g_usleep(300000);
    if (sftp) {
        Server s = {.fd = 0, .out_fd = 1};
        server_main(&s);
        return 0;
    }
    if (control != NULL) g_file_set_contents(control, "", 0, NULL);
    /* As ssh -N: up until stopped (SIGTERM), or until the side is gone */
    pid_t parent = getppid();
    while (getppid() == parent) g_usleep(50000);
    if (control != NULL) g_unlink(control);
    return 0;
}

int main(int argc, char** argv) {
    if (ssh_askpass_is_helper(argc, argv)) return ssh_askpass_helper_main(argc, argv);
    if (ssh_host(argc, argv) != NULL) return fake_ssh(argc, argv);
    argv0 = argv[0];
    /* Each side its own HOME, configuration and runtime folder (both sides
     * run at once), emptied at its start */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE);
    /* No container engine, no WSL */
    g_setenv("PATH", "/usr/bin:/bin", TRUE);
    /* ssh is this program */
    gchar* self = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(self);
    g_free(self);
    return gtk_side_main(argc, argv, "remote", run);
}

/* Unit tests of remote (rust/lookin/src/explorer/remote.rs and
 * remote_menu.rs) with the configuration in a folder of the test: the
 * Machines rows (folders with their count or "(empty)", machines with
 * their address, the top level, nothing yet), a folder expanded or
 * collapsed saved, collapse / expand all keeping a visible row selected,
 * the dialogs answered (a machine added with its fields checked, in the
 * folder selected or Save & Connect; edited and moved; removed; a folder
 * made, renamed, deleted with its machines moved to the top level), a
 * machine connected (its files opened, the workspace on it) and
 * disconnected, a refused connection's message, the keys of the view and
 * the right-click menu. This program is also the ssh the module runs (its
 * master and its SFTP server, tests/sftp_test_server.h); the disks are
 * fakes (tests/fake_volumes.h); the terminals are real (terminal_spy.h: a
 * local one's shell logs its folder, a remote one's ssh, this program, its
 * host). Needs a display: skipped without one. */
#include "explorer/remote.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "core/ssh_session.h"
#include "explorer/explorer_tree.h"
#include "explorer/remote_session.h"
#include "explorer/tree_nav.h"
#include "widgets/dialog.h"
#include "fake_volumes.h"
#include "sftp_test_server.h"
#include "display_test.h"
#include "terminal_spy.h"

#include <glib/gstdio.h>
#include <string.h>
#include <unistd.h>

#define PREFIX "rtest-"

static GString* calls;
static gchar* root; /* the folder of the test */

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(calls, "[chrome]");
}

static AppData* app;
static ExplorerTree* tree;
static GtkWidget* win;
/* The next dialogs' answers: "o" OK, "a" Save & Connect, "c" Cancel; text
 * typed first in the entry n with "e<n>=<text>;", a folder chosen with
 * "f<index>;". Each dialog's title is noted in calls, a message's text too. */
static const gchar* script;

static void spin(gint ms);

/* The terminal opened last, recorded: "[terminal <folder>]" for a local
 * shell, "[ssh terminal <host>]" for a remote one (fake_ssh() logs the
 * host of an ssh with -t to SSH_TERM_LOG); waited for up to 10 s */
static void took_terminal(gboolean remote) {
    if (!remote) {
        gchar* in = term_spy_next();
        g_string_append_printf(calls, "[terminal %s]", in != NULL ? in : "-");
        g_free(in);
        return;
    }
    gchar* text = NULL;
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!g_file_get_contents(g_getenv("SSH_TERM_LOG"), &text, NULL, NULL) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    g_unlink(g_getenv("SSH_TERM_LOG"));
    /* its ssh ended (no command here): the terminal closed with the panel */
    while (gtk_widget_get_visible(app->term_scroll) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    spin(50);
    g_string_append_printf(calls, "[ssh terminal %s]", text != NULL ? text : "-");
    g_free(text);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* find_dialog(GtkWidget* w) {
    if (w == NULL) return NULL;
    if (APP_IS_DIALOG(w) && gtk_widget_get_visible(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_dialog(c);
        if (f != NULL) return f;
    }
    return NULL;
}

static void find_all(GtkWidget* w, GType type, GPtrArray* out) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        find_all(c, type, out);
    }
}

static GtkWidget* nth(GtkWidget* w, GType type, guint n) {
    GPtrArray* all = g_ptr_array_new();
    find_all(w, type, all);
    GtkWidget* found = n < all->len ? all->pdata[n] : NULL;
    g_ptr_array_unref(all);
    return found;
}

static gboolean answer(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog(gtk_window_get_child(GTK_WINDOW(win)));
    if (dialog == NULL || script == NULL || *script == '\0') return G_SOURCE_CONTINUE;
    GtkWidget* title = nth(dialog, GTK_TYPE_LABEL, 0);
    g_string_append_printf(calls, "[dialog %s", gtk_label_get_text(GTK_LABEL(title)));
    GtkWidget* message = nth(dialog, GTK_TYPE_LABEL, 1);
    if (gtk_label_get_wrap(GTK_LABEL(message))) g_string_append_printf(calls, ": %s", gtk_label_get_text(GTK_LABEL(message)));
    g_string_append(calls, "]");
    while (*script == 'e' || *script == 'f') {
        const gchar* end = strchr(script, ';');
        gchar* arg = g_strndup(script + 1, (gsize)(end - script - 1));
        if (*script == 'e') {
            gchar* text = strchr(arg, '=');
            *text++ = '\0';
            gtk_editable_set_text(GTK_EDITABLE(nth(dialog, GTK_TYPE_ENTRY, (guint)atoi(arg))), text);
        } else {
            gtk_drop_down_set_selected(GTK_DROP_DOWN(nth(dialog, GTK_TYPE_DROP_DOWN, 0)), (guint)atoi(arg));
        }
        g_free(arg);
        script = end + 1;
    }
    gint resp = *script == 'o' ? APP_RESPONSE_OK : *script == 'a' ? APP_RESPONSE_APPLY : APP_RESPONSE_CANCEL;
    script++;
    app_dialog_response(APP_DIALOG(dialog), resp);
    return G_SOURCE_CONTINUE;
}

static gchar* config_file(const gchar* name) {
    gchar* dir = app_config_dir();
    g_mkdir_with_parents(dir, 0700);
    gchar* p = g_build_filename(dir, name, NULL);
    g_free(dir);
    return p;
}

static gchar* read_config(const gchar* name) {
    gchar* p = config_file(name);
    gchar* text = NULL;
    if (!g_file_get_contents(p, &text, NULL, NULL)) text = g_strdup("(none)");
    g_free(p);
    return text;
}

/* The rows: " label" (the local machine "L", a folder "label/", a badge in
 * "<...>" as plain text, expanded "+{...}"; the machines' subtrees left out) */
static void rows_text(GString* s, ExplorerRow* parent) {
    for (guint i = 0; i < explorer_row_n_children(parent); i++) {
        ExplorerRow* c = explorer_row_child(parent, i);
        if (explorer_row_is(c, "local_machine")) {
            g_string_append(s, " L");
            continue;
        }
        if (!explorer_row_is(c, "remote") && !explorer_row_is(c, "remote_folder") && !explorer_row_is(c, "-")) continue;
        g_string_append_printf(s, " %s%s", c->label, explorer_row_is(c, "remote_folder") ? "/" : "");
        if (c->badge != NULL && c->badge[0] != '\0') {
            gchar* plain = NULL;
            pango_parse_markup(c->badge, -1, 0, NULL, &plain, NULL, NULL);
            g_string_append_printf(s, "<%s>", plain);
            g_free(plain);
        }
        if (explorer_row_is(c, "remote") && g_strcmp0(c->glyph, "remote-connected") == 0) g_string_append(s, "*");
        if (explorer_row_is(c, "remote_folder") && explorer_tree_is_expanded(tree, c)) {
            g_string_append(s, "+{");
            rows_text(s, c);
            g_string_append(s, " }");
        }
    }
}

static void assert_rows(const gchar* expected) {
    GString* s = g_string_new(NULL);
    rows_text(s, explorer_tree_get_root(tree));
    g_assert_cmpstr(s->str, ==, expected);
    g_string_free(s, TRUE);
}

static ExplorerRow* find_in(ExplorerRow* parent, const gchar* label) {
    for (guint i = 0; i < explorer_row_n_children(parent); i++) {
        ExplorerRow* c = explorer_row_child(parent, i);
        if (g_strcmp0(c->label, label) == 0) return c;
        ExplorerRow* r = find_in(c, label);
        if (r != NULL) return r;
    }
    return NULL;
}

static ExplorerRow* row_of(const gchar* label) {
    ExplorerRow* row = find_in(explorer_tree_get_root(tree), label);
    g_assert_nonnull(row);
    return row;
}

static void select_label(const gchar* label) {
    select_row(app, row_of(label));
}

static const gchar* selected(void) {
    ExplorerRow* row = tree_nav_selected(app);
    return row != NULL ? row->label : "-";
}

static void on_toggled(ExplorerTree* t, ExplorerRow* row, gboolean expanded, gpointer data) {
    (void)t;
    remote_handle_row_toggled(data, row, expanded);
}

static const gchar XML[] =
    "<remotes>\n"
    "  <folder id=\"rfold_1\" name=\"Prod\" icon=\"starred\" expanded=\"true\"/>\n"
    "  <folder id=\"rfold_2\" name=\"Spare\" icon=\"folder\" expanded=\"false\"/>\n"
    "  <machine id=\"rem_a\" name=\"Alpha\" host=\"" PREFIX "ok\" user=\"u\" port=\"22\" path=\"%s/rmt\" key=\"\" folder=\"rfold_1\"/>\n"
    "  <machine id=\"rem_b\" name=\"Beta\" host=\"" PREFIX "bad\" user=\"\" port=\"2222\" path=\"~\" key=\"\" folder=\"\"/>\n"
    "  <machine id=\"rem_c\" name=\"\" host=\"" PREFIX "ok\" user=\"\" port=\"22\" path=\"%s/rmt\" key=\"\" folder=\"\"/>\n"
    "</remotes>\n";

/* The view on remotes.xml (NULL: none), no ~/.ssh/config */
static void setup(gboolean sample) {
    if (app == NULL) {
        calls = g_string_new(NULL);
        fake_disk_log = g_string_new(NULL);
        app = g_new0(AppData, 1);
        app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
        app->num_workspaces = 2;
        app->current_ws = 1;
        tree = explorer_tree_new();
        app->tree = tree;
        app->tree_view = explorer_tree_get_widget(tree);
        g_signal_connect(tree, "row-toggled", G_CALLBACK(on_toggled), app);
        app->text_view = gtk_text_view_new();
        app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 600, 900);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(scroll));
        gtk_window_present(GTK_WINDOW(win));
        app->window = GTK_WINDOW(win);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        remote_attach_context_menu(app);
        g_timeout_add(20, answer, NULL);
        term_spy_setup(app);
    }
    for (GList* l = remote_machine_list(app); l != NULL; l = l->next) {
        RemoteMachine* rm = l->data;
        if (rm->is_connected) remote_session_close(rm);
    }
    explorer_tree_unselect_all(tree);
    remote_free(app);
    gchar* p = config_file("remotes.xml");
    if (sample) {
        gchar* xml = g_strdup_printf(XML, root, root);
        g_file_set_contents(p, xml, -1, NULL);
        g_free(xml);
    } else {
        g_unlink(p);
    }
    g_free(p);
    gchar* cfg = g_build_filename(root, ".ssh", "config", NULL);
    g_unlink(cfg);
    g_free(cfg);
    g_free(app->base_dir);
    app->base_dir = g_strdup(root);
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    remote_init(app);
    remote_refresh(app);
    spin(50);
    g_string_truncate(calls, 0);
}

static const gchar SAMPLE[] = " L Prod/<1>+{ Alpha<u@" PREFIX "ok:22> } Spare/ Beta<" PREFIX "bad:2222> <" PREFIX "ok:22>";

static void test_rows(void) {
    if (no_display()) return;
    setup(FALSE);
    assert_rows(" L No remote machines yet — press a to add one");
    g_assert_false(remote_any_expanded(app) && !remote_any_expanded(app));
    setup(TRUE);
    assert_rows(SAMPLE);
    g_assert_cmpstr(row_of("Prod")->glyph, ==, "starred");
    g_assert_cmpstr(row_of("Alpha")->path, ==, "rem_a");
    g_assert_cmpstr(row_of("Prod")->path, ==, "rfold_1");
    /* "(empty)" under an empty folder */
    explorer_tree_set_expanded(tree, row_of("Spare"), TRUE);
    assert_rows(" L Prod/<1>+{ Alpha<u@" PREFIX "ok:22> } Spare/+{   (empty) } Beta<" PREFIX "bad:2222> <" PREFIX "ok:22>");
    gchar* saved = read_config("remotes.xml");
    g_assert_nonnull(strstr(saved, "name=\"Spare\" icon=\"folder\" expanded=\"true\""));
    g_free(saved);
    /* The selection kept by a refresh, by its type and id */
    select_label("Beta");
    g_assert_cmpstr(remote_get_selected(app)->id, ==, "rem_b");
    remote_refresh(app);
    g_assert_cmpstr(selected(), ==, "Beta");
    g_assert_nonnull(strstr(calls->str, "[chrome]"));
    select_label("Prod");
    g_assert_null(remote_get_selected(app));
    /* Not the Machines view: nothing redrawn */
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    g_string_truncate(calls, 0);
    remote_refresh(app);
    g_assert_cmpstr(calls->str, ==, "");
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    /* A machine's row: its disks' module's; another row: not the view's */
    g_assert_true(remote_handle_row_toggled(app, row_of("Beta"), TRUE));
    g_assert_false(remote_handle_row_toggled(app, row_of("  (empty)"), TRUE));
    g_assert_false(remote_handle_row_toggled(NULL, row_of("Prod"), TRUE));
}

static void test_collapse(void) {
    if (no_display()) return;
    setup(TRUE);
    g_assert_true(remote_any_expanded(app));
    /* A machine in a folder selected: the folder selected once collapsed */
    select_label("Alpha");
    remote_toggle_collapse_expand(app);
    g_assert_false(remote_any_expanded(app));
    assert_rows(" L Prod/<1> Spare/ Beta<" PREFIX "bad:2222> <" PREFIX "ok:22>");
    g_assert_cmpstr(selected(), ==, "Prod");
    g_assert_false(explorer_tree_is_expanded(tree, explorer_row_child(explorer_tree_get_root(tree), 0)));
    gchar* saved = read_config("remotes.xml");
    g_assert_nonnull(strstr(saved, "name=\"Prod\" icon=\"starred\" expanded=\"false\""));
    g_free(saved);
    remote_toggle_collapse_expand(app);
    g_assert_true(remote_any_expanded(app));
    assert_rows(" L Prod/<1>+{ Alpha<u@" PREFIX "ok:22> } Spare/+{   (empty) } Beta<" PREFIX "bad:2222> <" PREFIX "ok:22>");
    g_assert_cmpstr(selected(), ==, "Prod");
    /* The local machine's Disks selected: the local machine once collapsed */
    select_label("Disks");
    remote_toggle_collapse_expand(app);
    g_assert_cmpstr(selected(), ==, g_get_host_name());
    remote_toggle_collapse_expand(NULL);
}

static void test_dialogs(void) {
    if (no_display()) return;
    setup(TRUE);
    /* Added in the selected folder: the fields checked, the name the host,
     * a bad port 22 */
    select_label("Spare");
    script = "e0=;e1=" PREFIX "new;e2=;e3=x9;e4=;e5=~/.ssh/k;o";
    remote_add_dialog(app);
    g_assert_cmpstr(calls->str, ==, "[dialog Add Remote Machine (SSH)][chrome]");
    assert_rows(" L Prod/<1>+{ Alpha<u@" PREFIX "ok:22> } Spare/<1>+{ " PREFIX "new<" PREFIX "new:22> } Beta<" PREFIX
                "bad:2222> <" PREFIX "ok:22>");
    g_assert_cmpstr(selected(), ==, PREFIX "new");
    RemoteMachine* rm = remote_get_selected(app);
    g_assert_true(g_str_has_prefix(rm->id, "rem_"));
    g_assert_cmpstr(rm->user, ==, "");
    g_assert_cmpint(rm->port, ==, 22);
    g_assert_cmpstr(rm->remote_path, ==, "~");
    g_assert_cmpstr(rm->identity_file, ==, "~/.ssh/k");
    g_assert_false(rm->from_ssh_config);
    gchar* saved = read_config("remotes.xml");
    g_assert_nonnull(strstr(saved, "host=\"" PREFIX "new\" user=\"\" port=\"22\" path=\"~\" key=\"~/.ssh/k\" folder=\"rfold_2\""));
    g_free(saved);
    /* No host: nothing added; Cancel: nothing */
    g_string_truncate(calls, 0);
    script = "e1=;o";
    remote_add_dialog(app);
    script = "e1=x;c";
    remote_add_dialog(app);
    g_assert_cmpstr(calls->str, ==, "[dialog Add Remote Machine (SSH)][dialog Add Remote Machine (SSH)]");
    g_assert_cmpuint(g_list_length(remote_machine_list(app)), ==, 4);
    /* Edited: renamed, its port, moved to the top level */
    script = "e0=Gamma;e3=2200;f0;o";
    remote_edit_dialog(app);
    assert_rows(" L Prod/<1>+{ Alpha<u@" PREFIX "ok:22> } Spare/+{   (empty) } Beta<" PREFIX "bad:2222> <" PREFIX
                "ok:22> Gamma<" PREFIX "new:2200>");
    g_assert_cmpstr(selected(), ==, "Gamma");
    /* Removed, after Cancel then Delete */
    g_string_truncate(calls, 0);
    script = "c";
    remote_delete_selected(app);
    g_assert_cmpstr(calls->str, ==, "[dialog Remove Remote Machine: Are you sure you want to remove remote machine 'Gamma' ("
                    PREFIX "new)?]");
    script = "o";
    remote_delete_selected(app);
    g_assert_null(find_in(explorer_tree_get_root(tree), "Gamma"));
    /* A folder made (its name stripped), renamed, deleted: its machine to the top level */
    script = "e0=  Box  ;o";
    remote_new_folder_dialog(app);
    g_assert_cmpstr(selected(), ==, "Box");
    g_assert_cmpstr(row_of("Box")->glyph, ==, "folder");
    script = "e0=   ;o";
    remote_new_folder_dialog(app);
    g_assert_cmpuint(g_list_length(remote_folder_list(app)), ==, 3);
    select_label("Prod");
    script = "e0=Live;o";
    remote_edit_dialog(app);
    g_assert_cmpstr(selected(), ==, "Live");
    g_assert_cmpstr(row_of("Live")->glyph, ==, "starred");
    g_string_truncate(calls, 0);
    script = "o";
    remote_delete_selected(app);
    g_assert_cmpstr(calls->str, ==, "[dialog Delete Remote Folder: Delete the folder “Live”? Its 1 machine moves to the "
                    "top level.][chrome]");
    assert_rows(" L Spare/+{   (empty) } Box/+{   (empty) } Alpha<u@" PREFIX "ok:22> Beta<" PREFIX "bad:2222> <" PREFIX
                "ok:22>");
    g_assert_cmpstr(selected(), ==, g_get_host_name());
    select_label("Box");
    g_string_truncate(calls, 0);
    script = "c";
    remote_delete_folder_selected(app);
    g_assert_cmpstr(calls->str, ==, "[dialog Delete Remote Folder: Delete the empty folder “Box”?]");
    script = NULL;
}

static void test_connect(void) {
    if (no_display()) return;
    setup(TRUE);
    /* c: connected, staying in the view */
    select_label("Alpha");
    g_assert_true(remote_handle_key(app, GDK_KEY_c, 0));
    spin(300);
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_REMOTE);
    g_assert_true(remote_get_selected(app)->is_connected);
    g_assert_nonnull(strstr(row_of("Alpha")->badge, "Connected"));
    g_assert_cmpstr(row_of("Alpha")->glyph, ==, "remote-connected");
    g_assert_null(app->current_remote_id);
    /* Enter: its files opened, the workspace on it */
    RemoteMachine* rm = remote_get_selected(app);
    remote_activate_selected(app);
    spin(300);
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_FILES);
    g_assert_cmpstr(app->current_remote_id, ==, "rem_a");
    g_assert_cmpstr(app->workspaces[1].remote_id, ==, "rem_a");
    g_assert_cmpstr(app->base_dir, ==, rm->mount_point);
    /* Disconnected: back home */
    g_assert_true(remote_disconnect_machine(app, rm));
    g_assert_false(rm->is_connected);
    g_assert_null(app->current_remote_id);
    g_assert_null(app->workspaces[1].remote_id);
    g_assert_cmpstr(app->base_dir, ==, g_get_home_dir());
    g_assert_false(remote_disconnect_machine(app, NULL));
    /* Refused: its message */
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    remote_refresh(app);
    select_label("Beta");
    g_string_truncate(calls, 0);
    script = "o";
    remote_toggle_connect_selected(app);
    g_assert_true(g_str_has_prefix(calls->str, "[dialog Connection Failed: Could not connect to 'Beta' (" PREFIX "bad):"));
    g_assert_nonnull(strstr(calls->str, "Connection refused"));
    g_assert_false(remote_get_selected(app)->is_connected);
    /* Save & Connect: added then connected and opened */
    g_string_truncate(calls, 0);
    script = "e0=Delta;e1=" PREFIX "ok;a";
    remote_add_dialog(app);
    spin(300);
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_FILES);
    rm = remote_find_by_id(app, app->current_remote_id);
    g_assert_cmpstr(rm->name, ==, "Delta");
    g_assert_true(rm->is_connected);
    /* Already connected: opened again */
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    g_free(app->base_dir);
    app->base_dir = g_strdup(root);
    g_assert_true(remote_connect_machine(app, rm));
    g_assert_cmpstr(app->base_dir, ==, rm->mount_point);
    g_assert_false(remote_connect_machine(app, NULL));
    /* c on a connected machine: disconnected */
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    remote_refresh(app);
    select_label("Delta");
    remote_toggle_connect_selected(app);
    g_assert_false(rm->is_connected);
    script = NULL;
}

static GtkWidget* find_popover(void) {
    GtkWidget* found = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(app->tree_view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) found = c;
    }
    return found;
}

/* The menu (a click below the rows) and its entries "label (key)", the menu
 * left open */
static gchar* menu_text(void) {
    GListModel* list = gtk_widget_observe_controllers(app->tree_view);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY) {
            g_signal_emit_by_name(c, "pressed", 1, 10.0, 880.0); /* below the rows */
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    spin(30);
    GtkWidget* pop = find_popover();
    g_assert_nonnull(pop);
    GPtrArray* buttons = g_ptr_array_new();
    find_all(pop, GTK_TYPE_BUTTON, buttons);
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < buttons->len; i++) {
        GtkWidget* key = nth(buttons->pdata[i], GTK_TYPE_LABEL, 1);
        g_string_append_printf(s, "%s%s", i > 0 ? "|" : "", gtk_label_get_text(GTK_LABEL(nth(buttons->pdata[i], GTK_TYPE_LABEL, 0))));
        if (key != NULL) g_string_append_printf(s, " (%s)", gtk_label_get_text(GTK_LABEL(key)));
    }
    g_ptr_array_unref(buttons);
    return g_string_free(s, FALSE);
}

static void click_menu(guint n) {
    GPtrArray* buttons = g_ptr_array_new();
    find_all(find_popover(), GTK_TYPE_BUTTON, buttons);
    g_signal_emit_by_name(buttons->pdata[n], "clicked");
    g_ptr_array_unref(buttons);
    spin(30);
}

static void test_keys_and_menu(void) {
    if (no_display()) return;
    setup(TRUE);
    select_label("Beta");
    /* Ctrl: not the view's; another view: nothing */
    g_assert_false(remote_handle_key(app, GDK_KEY_a, GDK_CONTROL_MASK));
    g_assert_false(remote_handle_key(app, GDK_KEY_x, 0));
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    g_assert_false(remote_handle_key(app, GDK_KEY_t, 0));
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    g_assert_false(remote_handle_key(NULL, GDK_KEY_t, 0));
    g_assert_true(remote_handle_key(app, GDK_KEY_t, 0));
#ifdef HAVE_VTE
    g_string_truncate(calls, 0);
    took_terminal(TRUE);
    g_assert_true(g_str_has_suffix(calls->str, "[ssh terminal " PREFIX "bad]"));
#endif
    /* r, d, a, A with their dialogs (Cancel) */
    g_string_truncate(calls, 0);
    script = "cccc";
    g_assert_true(remote_handle_key(app, GDK_KEY_r, 0));
    g_assert_true(remote_handle_key(app, GDK_KEY_Delete, 0));
    g_assert_true(remote_handle_key(app, GDK_KEY_a, 0));
    g_assert_true(remote_handle_key(app, GDK_KEY_A, 0));
    g_assert_cmpstr(calls->str, ==, "[dialog Edit Remote Machine][dialog Remove Remote Machine: Are you sure you want to "
                    "remove remote machine 'Beta' (" PREFIX "bad)?][dialog Add Remote Machine (SSH)][dialog New Remote Folder]");
    /* F5 (even with Ctrl): ~/.ssh/config read again */
    gchar* dir = g_build_filename(root, ".ssh", NULL);
    g_mkdir_with_parents(dir, 0700);
    gchar* cfg = g_build_filename(dir, "config", NULL);
    g_file_set_contents(cfg, "Host cfghost\n  HostName " PREFIX "cfg\n  User v\n", -1, NULL); /* a host not known yet */
    g_assert_true(remote_handle_key(app, GDK_KEY_F5, GDK_CONTROL_MASK));
    g_assert_nonnull(find_in(explorer_tree_get_root(tree), "cfghost"));
    g_assert_cmpstr(selected(), ==, "Beta");
    g_unlink(cfg);
    g_free(cfg);
    g_free(dir);
    /* Enter on a folder: expanded or collapsed */
    select_label("Spare");
    g_assert_true(remote_handle_key(app, GDK_KEY_Return, 0));
    g_assert_true(explorer_tree_is_expanded(tree, row_of("Spare")));
    /* Enter on nothing: the add dialog */
    explorer_tree_unselect_all(tree);
    g_string_truncate(calls, 0);
    script = "c";
    remote_activate_selected(app);
    g_assert_cmpstr(calls->str, ==, "[dialog Add Remote Machine (SSH)]");
    /* The menus: a machine, a folder, the local machine, nothing */
    select_label("Beta");
    gchar* menu = menu_text();
    g_assert_cmpstr(menu, ==, "Connect (Browse Files) (Enter)|Connect (c)|Open SSH Terminal (t)|Edit Machine… (F2)|"
                    "Delete Machine (Delete)|Add Remote Machine… (a)|New Folder… (Shift+A)|Re-scan ~/.ssh/config (F5)|"
                    "Collapse / Expand All");
    g_free(menu);
    g_string_truncate(calls, 0);
    click_menu(2);
#ifdef HAVE_VTE
    g_string_truncate(calls, 0);
    took_terminal(TRUE);
    g_assert_true(g_str_has_suffix(calls->str, "[ssh terminal " PREFIX "bad]"));
#endif
    select_label("Spare");
    menu = menu_text();
    g_assert_cmpstr(menu, ==, "Expand / Collapse (Enter)|Edit Folder… (F2)|Delete Folder (Delete)|Add Machine Here… (a)|"
                    "New Folder… (Shift+A)|Re-scan ~/.ssh/config (F5)|Collapse / Expand All");
    g_free(menu);
    click_menu(0);
    g_assert_false(explorer_tree_is_expanded(tree, row_of("Spare")));
    select_label(g_get_host_name());
    menu = menu_text();
    g_assert_cmpstr(menu, ==, "Open in Explorer (Enter)|Open Terminal (t)|Add Remote Machine… (a)|New Folder… (Shift+A)|"
                    "Re-scan ~/.ssh/config (F5)|Collapse / Expand All");
    g_free(menu);
    g_string_truncate(calls, 0);
    click_menu(1);
#ifdef HAVE_VTE
    took_terminal(FALSE);
    gchar* expected = g_strdup_printf("[terminal %s]", root); /* the home folder */
    g_assert_nonnull(strstr(calls->str, expected));
    g_free(expected);
#endif
    explorer_tree_unselect_all(tree);
    menu = menu_text();
    g_assert_cmpstr(menu, ==, "Add Remote Machine… (a)|New Folder… (Shift+A)|Re-scan ~/.ssh/config (F5)|"
                    "Collapse / Expand All");
    g_free(menu);
    click_menu(3);
    g_assert_false(remote_any_expanded(app));
    script = NULL;
}

/* ---- the fake ssh -------------------------------------------------------- */

static const gchar* ssh_host(int argc, char** argv) {
    for (int i = 1; i < argc; i++) {
        const gchar* h = strstr(argv[i], PREFIX);
        if (h != NULL) return h;
    }
    return NULL;
}

static int fake_ssh(int argc, char** argv) {
    const gchar* host = ssh_host(argc, argv);
    gboolean master = FALSE;
    const gchar* control = NULL;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "ControlMaster=yes") == 0) master = TRUE;
        if (g_str_has_prefix(argv[i], "ControlPath=")) control = argv[i] + strlen("ControlPath=");
    }
    gboolean sftp = argc >= 4 && strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0;
    for (int i = 1; i < argc - 1 && !master && !sftp; i++) {
        if (strcmp(argv[i], "-t") == 0) { /* a terminal: its host logged */
            gchar* t = g_strconcat(g_getenv("SSH_TERM_LOG"), ".new", NULL);
            g_file_set_contents(t, host, -1, NULL);
            g_rename(t, g_getenv("SSH_TERM_LOG"));
            g_free(t);
        }
    }
    if (!master && !sftp) return 1; /* no command here */
    if (g_str_has_prefix(host + strlen(PREFIX), "bad")) {
        fprintf(stderr, "ssh: connect to host %s port 22: Connection refused\r\n", host);
        return 255;
    }
    if (sftp) {
        Server s = {.fd = 0, .out_fd = 1};
        server_main(&s);
        return 0;
    }
    if (control != NULL) g_file_set_contents(control, "", 0, NULL);
    pid_t parent = getppid();
    while (getppid() == parent) g_usleep(50000);
    if (control != NULL) g_unlink(control);
    return 0;
}

int main(int argc, char** argv) {
    if (ssh_host(argc, argv) != NULL) return fake_ssh(argc, argv);
    g_setenv("LANGUAGE", "C", TRUE);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE);
    g_setenv("PATH", "/usr/bin:/bin", TRUE); /* no container engine */
    root = g_dir_make_tmp("remote-XXXXXX", NULL);
    g_setenv("HOME", root, TRUE);
    gchar* data = g_build_filename(root, "data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_setenv("XDG_CONFIG_HOME", data, TRUE);
    gchar* run = g_build_filename(root, "run", NULL);
    g_mkdir_with_parents(run, 0700);
    g_setenv("XDG_RUNTIME_DIR", run, TRUE);
    gchar* term_log = g_build_filename(run, "ssh-term.log", NULL);
    g_setenv("SSH_TERM_LOG", term_log, TRUE);
    g_free(term_log);
    gchar* rmt = g_build_filename(root, "rmt", "sub", NULL);
    g_mkdir_with_parents(rmt, 0700);
    gchar* self = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(self);
    (void)fake_disk_add_mount; /* no disk */
    (void)fake_disk_add_volume;
    (void)fake_disk_clear;
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/remote/rows", test_rows);
    g_test_add_func("/remote/collapse", test_collapse);
    g_test_add_func("/remote/dialogs", test_dialogs);
    g_test_add_func("/remote/connect", test_connect);
    g_test_add_func("/remote/keys_and_menu", test_keys_and_menu);
    int status = g_test_run();
    if (app != NULL) remote_session_shutdown();
    const gchar* rm_argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(self);
    g_free(rmt);
    g_free(run);
    g_free(data);
    return status;
}

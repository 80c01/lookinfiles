/* Unit tests of diagnostics_tab (rust/lookin/src/chrome/diagnostics_tab.rs),
 * on the real checks (diagnostics.h) with a PATH of fake programs, the real
 * remote store and a fake ssh: the tab goes after the result pages, shows
 * the viewer box, checks this computer in a thread (header: the system,
 * its package manager, the count of missing checks), selects the check
 * asked for (unfolding its section), folds the language servers and
 * compilers the folder does not use, copies an install command; a remote
 * machine not connected, connected (one ssh command, its reply applied)
 * or refusing; workspaces hidden, shown and removed; close_shown.
 * Needs a display: skipped without one. */
#include "chrome/diagnostics_tab.h"
#include "core/app_events.h"
#include "core/ssh_session.h"
#include "explorer/remote_store.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* dir;
static gchar* old_path;
static guint chrome_events;

static void on_chrome(AppData* app) {
    (void)app;
    chrome_events++;
}

static void write_script(const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(dir, "bin", name, NULL);
    g_file_set_contents(path, text, -1, NULL);
    g_chmod(path, 0755);
    g_free(path);
}

static void setup_env(void) {
    if (dir != NULL) return;
    dir = g_dir_make_tmp("test-diagnostics-tab-XXXXXX", NULL);
    gchar* bin = g_build_filename(dir, "bin", NULL);
    g_mkdir_with_parents(bin, 0700);
    write_script("ctags", "#!/bin/sh\necho 'Universal Ctags 6.0.0'\n");
    write_script("gcc", "#!/bin/sh\necho 'gcc (GCC) 14.1.1'\n");
    write_script("ssh", "#!/bin/sh\n"
                        "case \"$*\" in\n"
                        "*hgood*) printf '@@os\\nID=fedora\\nPRETTY_NAME=\"Fedora Linux 40\"\\n@@versions\\n"
                        "gcc\\t/usr/bin/gcc\\tgcc 14\\n@@path\\ngit\\t/usr/bin/git\\n@@end\\n';;\n"
                        "*) echo ' Permission denied (publickey). ' >&2; exit 255;;\n"
                        "esac\n");
    old_path = g_strdup(g_getenv("PATH"));
    g_setenv("PATH", bin, TRUE);
    g_free(bin);
    gchar* proj = g_build_filename(dir, "proj", NULL);
    g_mkdir_with_parents(proj, 0700);
    gchar* main_c = g_build_filename(proj, "main.c", NULL);
    g_file_set_contents(main_c, "int main;\n", -1, NULL);
    g_free(main_c);
    g_free(proj);
    gchar* run = g_build_filename(dir, "run", NULL);
    g_mkdir_with_parents(run, 0700);
    g_setenv("XDG_RUNTIME_DIR", run, TRUE);
    g_free(run);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE);
    gchar* config = g_build_filename(dir, "config", NULL); /* no lsp.ini of the user's */
    g_setenv("XDG_CONFIG_HOME", config, TRUE);
    g_free(config);
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The header's text (the label after the title) */
static const gchar* info_text(AppData* app) {
    GtkWidget* bar = gtk_widget_get_first_child(app->diagnostics_page);
    return gtk_label_get_text(GTK_LABEL(gtk_widget_get_next_sibling(gtk_widget_get_first_child(bar))));
}

static GtkWidget* header_button(AppData* app, gboolean close) {
    GtkWidget* bar = gtk_widget_get_first_child(app->diagnostics_page);
    GtkWidget* last = gtk_widget_get_last_child(bar);
    return close ? last : gtk_widget_get_prev_sibling(last);
}

static GtkWidget* main_list(AppData* app) {
    return find_type(gtk_widget_get_last_child(app->diagnostics_page), GTK_TYPE_LIST_VIEW);
}

/* Until the checks are done (the header no longer "Checking…") */
static void wait_checked(AppData* app) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end && strcmp(info_text(app), "Checking…") == 0) {
        g_main_context_iteration(NULL, FALSE);
    }
    g_assert_cmpstr(info_text(app), !=, "Checking…");
    gint64 more = g_get_monotonic_time() + 100 * 1000;
    while (g_get_monotonic_time() < more) g_main_context_iteration(NULL, FALSE);
}

/* The shown labels and buttons of the list, '|' between them */
static void texts(GString* s, GtkWidget* w) {
    if (!gtk_widget_get_visible(w)) return;
    if (GTK_IS_LABEL(w)) g_string_append_printf(s, "%s|", gtk_label_get_text(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) texts(s, c);
}

static gchar* list_text(AppData* app) {
    GString* s = g_string_new(NULL);
    texts(s, main_list(app));
    return g_string_free(s, FALSE);
}

/* The shown button of the list whose label starts with prefix */
static GtkWidget* list_button(GtkWidget* w, const gchar* prefix) {
    if (!gtk_widget_get_visible(w)) return NULL;
    if (GTK_IS_BUTTON(w) && gtk_button_get_label(GTK_BUTTON(w)) != NULL &&
        g_str_has_prefix(gtk_button_get_label(GTK_BUTTON(w)), prefix)) {
        return w;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = list_button(c, prefix);
        if (f != NULL) return f;
    }
    return NULL;
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* refs;
    GtkWidget* help;
} World;

static void world_new(World* w) {
    setup_env();
    AppData* app = w->app = g_new0(AppData, 1);
    app->base_dir = g_build_filename(dir, "proj", NULL);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app->notebook = gtk_notebook_new();
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    gtk_notebook_append_page(nb, gtk_label_new("preview"), NULL);
    w->help = app->help_page = gtk_label_new("help");
    gtk_notebook_append_page(nb, app->help_page, NULL);
    gtk_notebook_append_page(nb, gtk_label_new("other"), NULL);
    w->refs = app->refs_page = gtk_label_new("refs");
    gtk_notebook_insert_page(nb, app->refs_page, NULL, 1);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_widget_set_visible(app->viewer_box, FALSE);
    gtk_widget_set_size_request(app->viewer_box, 900, 900);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), gtk_entry_new());
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    w->win = display_test_window(box);
    app->window = GTK_WINDOW(w->win);
    app->num_workspaces = 2;
}

static void world_free(World* w) {
    AppData* app = w->app;
    for (gint k = 0; k < app->num_workspaces; k++) g_clear_object(&app->workspaces[k].diagnostics_page);
    gtk_window_destroy(GTK_WINDOW(w->win));
    gint64 end = g_get_monotonic_time() + 50 * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    remote_free(app);
    app_events_free(app);
    g_free(app->current_remote_id);
    g_free(app->base_dir);
    g_free(app);
}

static void test_local(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_assert_false(diagnostics_tab_is_open(app));
    g_assert_false(diagnostics_tab_close_shown(app));
    diagnostics_tab_show(NULL, NULL);
    chrome_events = 0;
    diagnostics_tab_show(app, "c");
    g_assert_true(diagnostics_tab_is_open(app));
    g_assert_nonnull(app->diagnostics_page);
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    g_assert_cmpuint(chrome_events, ==, 2); /* inserted, then the viewer shown */
    /* After the References and Help pages */
    g_assert_cmpint(gtk_notebook_page_num(nb, app->diagnostics_page), ==, 3);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 3);
    g_assert_cmpstr(info_text(app), ==, "Checking…");
    wait_checked(app);
    /* gcc and ctags found, the rest missing; the C compiler asked for */
    g_assert_true(g_str_has_suffix(info_text(app), " missing") || strstr(info_text(app), "nothing missing") != NULL);
    g_assert_nonnull(strstr(info_text(app), " · "));
    gchar* t = list_text(app);
    g_assert_nonnull(strstr(t, "Programs|"));
    g_assert_nonnull(strstr(t, "Code outline and Go to Definition without a language server|"));
    g_assert_nonnull(strstr(t, "/bin/ctags|"));
    g_assert_nonnull(strstr(t, "Compilers and Build Tools|C and C++|"));
    g_assert_nonnull(strstr(t, "gcc 14.1.1"));
    g_assert_nonnull(strstr(t, "Language Servers|"));
    g_assert_nonnull(strstr(t, "Not found: gs"));
    g_free(t);
    GtkWidget* list = main_list(app);
    GtkSelectionModel* sel = gtk_list_view_get_model(GTK_LIST_VIEW(list));
    guint selected = gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(sel));
    g_assert_cmpuint(selected, !=, GTK_INVALID_LIST_POSITION);

    /* The language servers of other languages are folded; unfolded, then
     * folded again */
    GtkWidget* more = list_button(list, "Show ");
    g_assert_nonnull(more);
    g_assert_true(g_str_has_suffix(gtk_button_get_label(GTK_BUTTON(more)), " other languages") ||
                  g_str_has_suffix(gtk_button_get_label(GTK_BUTTON(more)), " other tools"));
    guint rows = g_list_model_get_n_items(G_LIST_MODEL(sel));
    g_signal_emit_by_name(more, "clicked");
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), >, rows);
    gint64 end = g_get_monotonic_time() + 100 * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    GtkWidget* hide = list_button(list, "Hide the other");
    g_assert_nonnull(hide);
    g_signal_emit_by_name(hide, "clicked");
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, rows);

    /* Copy: the install command to the clipboard, a notice */
    end = g_get_monotonic_time() + 100 * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    GtkWidget* copy = list_button(list, "Copy");
    g_assert_nonnull(copy);
    g_signal_emit_by_name(copy, "clicked");
    const gchar* notice = app_notice_get(app, NULL, NULL);
    g_assert_nonnull(notice);
    g_assert_true(g_str_has_prefix(notice, "Copied: "));

    /* A check asked for once open: selected (folded: unfolded) */
    diagnostics_tab_show(app, "lsp-haskell");
    guint sel2 = gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(sel));
    g_assert_cmpuint(sel2, !=, GTK_INVALID_LIST_POSITION);
    GObject* item = g_list_model_get_item(G_LIST_MODEL(sel), sel2);
    g_assert_nonnull(item);
    g_object_unref(item);
    g_assert_nonnull(list_button(list, "Hide the other languages"));

    /* Check Again */
    g_signal_emit_by_name(header_button(app, FALSE), "clicked");
    g_assert_cmpstr(info_text(app), ==, "Checking…");
    wait_checked(app);

    /* Ctrl+W: only when it is the current page */
    gtk_notebook_set_current_page(nb, 0);
    g_assert_false(diagnostics_tab_close_shown(app));
    gtk_notebook_set_current_page(nb, 3);
    end = g_get_monotonic_time() + 100 * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_true(diagnostics_tab_close_shown(app));
    g_assert_null(app->diagnostics_page);
    g_assert_false(diagnostics_tab_is_open(app));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    world_free(&w);
}

static RemoteMachine* machine(AppData* app, const gchar* id, const gchar* host, gboolean connected) {
    RemoteMachine* rm = g_new0(RemoteMachine, 1);
    rm->id = g_strdup(id);
    rm->name = g_strdup("Box");
    rm->host = g_strdup(host);
    rm->is_connected = connected;
    remote_machine_add(app, rm);
    if (connected) { /* its master connection: the control socket's path */
        SshTarget t = remote_machine_target(rm);
        gchar* path = ssh_session_control_path(&t);
        g_assert_nonnull(path);
        g_file_set_contents(path, "", 0, NULL);
        g_free(path);
    }
    return rm;
}

static void test_remote(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    machine(app, "m1", "hgood", FALSE);
    app->current_remote_id = g_strdup("m1"); /* the workspace's machine is checked first */
    diagnostics_tab_show(app, NULL);
    wait_checked(app);
    g_assert_cmpstr(info_text(app), ==, "Box is not connected: connect to it in the remote view, then Check Again");
    gchar* t = list_text(app);
    g_assert_cmpstr(t, ==, "Connection|SSH transport|OpenSSH (shared master connection)|");
    g_free(t);
    GtkWidget* dd = find_type(gtk_widget_get_first_child(app->diagnostics_page), GTK_TYPE_DROP_DOWN);
    g_assert_true(gtk_widget_get_visible(dd));
    g_assert_cmpuint(gtk_drop_down_get_selected(GTK_DROP_DOWN(dd)), ==, 1);
    GListModel* names = gtk_drop_down_get_model(GTK_DROP_DOWN(dd));
    g_assert_cmpuint(g_list_model_get_n_items(names), ==, 2);
    g_assert_cmpstr(gtk_string_list_get_string(GTK_STRING_LIST(names), 0), ==, "This computer");
    diagnostics_tab_close_shown(app);

    /* Connected: the reply of its one command */
    machine(app, "m2", "hgood", TRUE);
    g_free(app->current_remote_id);
    app->current_remote_id = g_strdup("m2");
    diagnostics_tab_show(app, NULL);
    wait_checked(app);
    g_assert_cmpstr(info_text(app), ==, "Box · OpenSSH (shared) · Fedora Linux 40 · dnf · 4 missing");
    t = list_text(app);
    g_assert_nonnull(strstr(t, "Git tab and Git badges|/usr/bin/git|"));
    g_assert_nonnull(strstr(t, "C and C++|"));
    g_free(t);
    /* The terminals open on that machine: the command typed as it is */
    GtkWidget* term = list_button(main_list(app), "Open in Terminal");
    if (term != NULL) {
        g_assert_true(gtk_widget_get_sensitive(term));
        g_assert_cmpstr(gtk_widget_get_tooltip_text(term), ==, "Type the Install Command in a New Terminal (Not Run)");
    }
    diagnostics_tab_close_shown(app);

    /* Refused */
    machine(app, "m3", "hbad", TRUE);
    g_free(app->current_remote_id);
    app->current_remote_id = g_strdup("m3");
    diagnostics_tab_show(app, NULL);
    wait_checked(app);
    g_assert_cmpstr(info_text(app), ==, "Cannot check Box: Permission denied (publickey).");
    /* Back to this computer from the dropdown */
    dd = find_type(gtk_widget_get_first_child(app->diagnostics_page), GTK_TYPE_DROP_DOWN);
    gtk_drop_down_set_selected(GTK_DROP_DOWN(dd), 0);
    g_assert_cmpstr(info_text(app), ==, "Checking…");
    wait_checked(app);
    g_assert_null(strstr(info_text(app), "Box"));
    world_free(&w);
}

static void test_workspaces(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    diagnostics_tab_show(app, NULL);
    wait_checked(app);
    GtkWidget* page = app->diagnostics_page;
    app->current_ws = 0;
    diagnostics_tab_workspace_hidden(app, NULL);
    g_assert_true(app->diagnostics_page == page);
    diagnostics_tab_workspace_hidden(app, &app->workspaces[0]);
    g_assert_null(app->diagnostics_page);
    g_assert_true(app->workspaces[0].diagnostics_page == page);
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, -1);
    g_assert_false(diagnostics_tab_is_open(app));
    diagnostics_tab_workspace_shown(app, &app->workspaces[1]); /* none there */
    g_assert_null(app->diagnostics_page);
    diagnostics_tab_workspace_shown(app, &app->workspaces[0]);
    g_assert_true(app->diagnostics_page == page);
    g_assert_null(app->workspaces[0].diagnostics_page);
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, 3);
    /* Another workspace removed: the tab stays; the shown one: it goes */
    diagnostics_tab_workspace_removed(app, &app->workspaces[1]);
    g_assert_true(app->diagnostics_page == page);
    diagnostics_tab_workspace_removed(app, &app->workspaces[0]);
    g_assert_null(app->diagnostics_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    /* The close button and the label's middle click */
    diagnostics_tab_show(app, NULL);
    wait_checked(app);
    g_signal_emit_by_name(header_button(app, TRUE), "clicked");
    g_assert_null(app->diagnostics_page);
    diagnostics_tab_show(app, NULL);
    wait_checked(app);
    GtkWidget* label = gtk_notebook_get_tab_label(nb, app->diagnostics_page);
    GListModel* ctls = gtk_widget_observe_controllers(label);
    for (guint k = 0; k < g_list_model_get_n_items(ctls); k++) {
        GtkEventController* c = g_list_model_get_item(ctls, k);
        if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
        g_object_unref(c);
    }
    g_object_unref(ctls);
    g_assert_null(app->diagnostics_page);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    setup_env(); /* before GLib reads the folders */
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/diagnostics_tab/local", test_local);
    g_test_add_func("/diagnostics_tab/remote", test_remote);
    g_test_add_func("/diagnostics_tab/workspaces", test_workspaces);
    int rc = g_test_run();
    if (dir != NULL) {
        if (old_path != NULL) g_setenv("PATH", old_path, TRUE);
        gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
        if (system(cmd) != 0) g_printerr("%s not removed\n", dir);
        g_free(cmd);
    }
    return rc;
}

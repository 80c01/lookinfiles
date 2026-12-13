/* Unit tests of terminal (rust/lookin/src/terminal/terminal.rs) on real
 * VTE terminals, their shell a fake that sets the title to "in <folder>",
 * logs the lines it reads and exits on "exit N", ssh a fake in PATH:
 * terminal_open() (a tab titled by the shell, a pane below), a command
 * that exits closing its tab and the panel, a missing program kept open
 * failed until Enter, text typed once the shell runs, a remote shell
 * (its cd, its label, an SSH failure kept with a notice), tabs added to /
 * moved into another notebook, a workspace hidden and shown with its
 * terminal tabs of the preview notebook, removed, terminal_forget(),
 * step_tab, the theme refreshed, a pane of a hidden workspace closed.
 * Needs a display and VTE: skipped without. */
#include "terminal/terminal_private.h"
#include "core/app_events.h"
#include "explorer/remote_store.h"
#include "theme/palette.h"
#include "display_test.h"
#include <glib/gstdio.h>
#include <string.h>

#ifdef HAVE_VTE
#include <vte/vte.h>

static AppData* app;
static GtkWidget* win;
static GtkWidget* preview;
static gchar* dir;
static gchar* shell_log;
static gchar* ssh_log;
static gint layout_changes;
static gint rebuilds;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* Until cond(data), at most 10 s */
static gboolean wait_for(gboolean (*cond)(gpointer), gpointer data) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!cond(data) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    return cond(data);
}

static void on_layout(AppData* a) {
    (void)a;
    layout_changes++;
}

static void on_rebuilt(AppData* a) {
    (void)a;
    rebuilds++;
}

static void write_script(const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(dir, name, NULL);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    g_chmod(path, 0755);
    g_free(path);
}

static void setup(void) {
    dir = g_dir_make_tmp("test-terminal-XXXXXX", NULL);
    gchar* bin = g_build_filename(dir, "bin", NULL);
    gchar* sub = g_build_filename(dir, "sub", NULL);
    g_mkdir(bin, 0700);
    g_mkdir(sub, 0700);
    g_free(sub);
    write_script("bin/shell", "#!/bin/sh\n"
                              "printf '\\033]0;in %s\\007' \"$(basename \"$PWD\")\"\n"
                              "while IFS= read -r line; do\n"
                              "  echo \"$(basename \"$PWD\") $line\" >> \"$SHELL_LOG\"\n"
                              "  case \"$line\" in exit*) exit ${line#exit };; esac\n"
                              "done\n");
    write_script("bin/ssh", "#!/bin/sh\necho \"$*\" >> \"$SSH_LOG\"\nexit ${SSH_EXIT:-255}\n");
    gchar* shell = g_build_filename(dir, "bin", "shell", NULL);
    g_setenv("SHELL", shell, TRUE);
    g_free(shell);
    gchar* path = g_strdup_printf("%s:%s", bin, g_getenv("PATH"));
    g_setenv("PATH", path, TRUE);
    g_free(path);
    g_free(bin);
    shell_log = g_build_filename(dir, "shell.log", NULL);
    ssh_log = g_build_filename(dir, "ssh.log", NULL);
    g_setenv("SHELL_LOG", shell_log, TRUE);
    g_setenv("SSH_LOG", ssh_log, TRUE);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE);

    app = g_new0(AppData, 1);
    app->base_dir = g_strdup(dir);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    layout_changes = rebuilds = 0;
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    app->notebook = gtk_notebook_new();
    preview = gtk_text_view_new();
    app->text_view = preview;
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), preview, gtk_label_new("Preview"));
    app->viewer_box = app->notebook;
    gtk_box_append(GTK_BOX(box), app->notebook);
    app->term_scroll = gtk_scrolled_window_new();
    gtk_widget_set_hexpand(app->term_scroll, TRUE);
    gtk_widget_set_visible(app->term_scroll, FALSE);
    gtk_box_append(GTK_BOX(box), app->term_scroll);
    terminal_init(app, app->term_scroll);
    app->num_workspaces = 2;
    terminal_workspace_init(app, &app->workspaces[0]);
    terminal_workspace_init(app, &app->workspaces[1]);
    terminal_workspace_shown(app, &app->workspaces[0]);
    win = display_test_window(box);
    gtk_window_set_default_size(GTK_WINDOW(win), 800, 400);
    app->window = GTK_WINDOW(win);
}

static void teardown(void) {
    gtk_window_destroy(GTK_WINDOW(win));
    app->term_scroll = NULL; /* the panel's "close when empty" idle comes after */
    spin(30);
    terminal_free(app);
    remote_free(app);
    app_events_free(app);
    g_free(app->base_dir);
    g_free(app);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(dir);
    g_free(shell_log);
    g_free(ssh_log);
}

static const gchar* tab_text(GtkWidget* vte) {
    GtkNotebook* nb = GTK_NOTEBOOK(gtk_widget_get_ancestor(gtk_widget_get_parent(vte), GTK_TYPE_NOTEBOOK));
    return gtk_label_get_text(GTK_LABEL(gtk_notebook_get_tab_label(nb, vte)));
}

static gboolean titled(gpointer vte) {
    return g_str_has_prefix(tab_text(vte), "in ");
}

static gboolean spawned(gpointer vte) {
    return g_object_get_data(G_OBJECT(vte), "lookin-term-spawned") != NULL;
}

static gboolean exited(gpointer vte) {
    return g_object_get_data(G_OBJECT(vte), "lookin-term-exited") != NULL;
}

static gboolean shows_hint(gpointer vte) {
    gchar* shown = vte_terminal_get_text_format(VTE_TERMINAL(vte), VTE_FORMAT_TEXT);
    gboolean yes = shown != NULL && strstr(shown, "Press Enter to close") != NULL;
    g_free(shown);
    return yes;
}

static gboolean no_terminal(gpointer data) {
    (void)data;
    GPtrArray* all = term_all_panes(app);
    gboolean none = all->len == 0;
    g_ptr_array_unref(all);
    return none;
}

static gboolean has_file(gpointer path) {
    return g_file_test(path, G_FILE_TEST_EXISTS);
}

static gchar* log_text(const gchar* path) {
    gchar* text = NULL;
    g_file_get_contents(path, &text, NULL, NULL);
    return text != NULL ? text : g_strdup("");
}

static gboolean log_has_lines(gpointer n) {
    gchar* text = log_text(shell_log);
    gint lines = 0;
    for (const gchar* c = text; *c != '\0'; c++) lines += *c == '\n';
    g_free(text);
    return lines >= GPOINTER_TO_INT(n);
}

/* The shell's VTE 0.78 title support: else the tabs keep "Terminal" */
static gboolean titles(void) {
    return vte_get_major_version() > 0 || vte_get_minor_version() >= 78;
}

/* The capture key controller of a terminal (its close keys once failed) */
static GtkEventController* key_controller(GtkWidget* t) {
    GtkEventController* keys = NULL;
    GListModel* ctrls = gtk_widget_observe_controllers(t);
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GObject* ctl = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(ctl) && gtk_event_controller_get_propagation_phase(GTK_EVENT_CONTROLLER(ctl)) == GTK_PHASE_CAPTURE)
            keys = GTK_EVENT_CONTROLLER(ctl);
        g_object_unref(ctl);
    }
    g_object_unref(ctrls);
    g_assert_nonnull(keys);
    return keys;
}

static gboolean is_null(gpointer p) {
    return *(gpointer*)p == NULL;
}

static guint pane_count(void) {
    GPtrArray* all = term_all_panes(app);
    guint n = all->len;
    g_ptr_array_unref(all);
    return n;
}

static GtkWidget* last_pane(void) {
    GPtrArray* all = term_all_panes(app);
    GtkWidget* t = all->len > 0 ? g_ptr_array_index(all, all->len - 1) : NULL;
    g_ptr_array_unref(all);
    return t;
}

static void test_open(void) {
    if (no_display()) return;
    setup();
    gchar* sub = g_build_filename(dir, "sub", NULL);
    terminal_open(app, FALSE, sub);
    g_assert_true(gtk_widget_get_visible(app->term_scroll));
    g_assert_cmpint(rebuilds, ==, 1);
    GtkWidget* a = last_pane();
    g_assert_nonnull(a);
    GtkNotebook* nb = term_notebook_of(a);
    g_assert_true(gtk_notebook_get_tab_detachable(nb, a));
    g_assert_true(gtk_notebook_get_tab_reorderable(nb, a));
    g_assert_cmpstr(gtk_notebook_get_group_name(nb), ==, TERM_TABS_GROUP);
    g_assert_nonnull(gtk_notebook_get_action_widget(nb, GTK_PACK_END));
    g_assert_true(wait_for(spawned, a));
    if (titles()) {
        g_assert_true(wait_for(titled, a));
        g_assert_cmpstr(tab_text(a), ==, "in sub");
        g_assert_cmpstr(gtk_widget_get_tooltip_text(gtk_notebook_get_tab_label(nb, a)), ==, "in sub");
    }
    /* A tab beside it (the explorer's folder), then a pane below */
    terminal_open(app, FALSE, NULL);
    GtkWidget* b = last_pane();
    g_assert_true(term_notebook_of(b) == nb);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 1);
    g_assert_true(terminal_last_focused(app) == b);
    g_assert_cmpint(rebuilds, ==, 1);
    layout_changes = 0;
    term_spawn_pane(app, TRUE);
    GtkWidget* c = last_pane();
    GtkWidget* paned = gtk_widget_get_parent(GTK_WIDGET(term_notebook_of(c)));
    g_assert_true(GTK_IS_PANED(paned));
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(paned)), ==, GTK_ORIENTATION_VERTICAL);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(paned)) == GTK_WIDGET(nb));
    g_assert_cmpint(layout_changes, ==, 1);
    GPtrArray* vis = term_visible_panes(app);
    g_assert_cmpuint(vis->len, ==, 2);
    g_assert_true(g_ptr_array_index(vis, 0) == b);
    g_ptr_array_unref(vis);
    g_assert_true(wait_for(spawned, b));
    g_assert_true(wait_for(spawned, c));
    /* No terminal focused last: a new one goes to the last pane */
    terminal_forget(app, terminal_last_focused(app));
    g_assert_null(terminal_last_focused(app));
    terminal_open(app, FALSE, NULL);
    g_assert_cmpint(gtk_notebook_get_n_pages(term_notebook_of(c)), ==, 2);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    /* A line typed: the shell gets it; "exit" closes its tab, its pane */
    vte_terminal_feed_child(VTE_TERMINAL(c), "hello\r", -1);
    g_assert_true(wait_for(log_has_lines, GINT_TO_POINTER(1)));
    gchar* text = log_text(shell_log);
    gchar* base = g_path_get_basename(dir);
    gchar* want = g_strdup_printf("%s hello\n", base);
    g_assert_cmpstr(text, ==, want);
    g_free(want);
    g_free(base);
    g_free(text);
    g_free(sub);
    teardown();
}

static void test_close(void) {
    if (no_display()) return;
    setup();
    terminal_open(app, FALSE, NULL);
    GtkWidget* a = last_pane();
    term_spawn_pane(app, TRUE);
    GtkWidget* b = last_pane();
    g_assert_true(wait_for(spawned, a));
    g_assert_true(wait_for(spawned, b));
    gtk_widget_grab_focus(b);
    spin(20);
    /* "exit" in the pane below: its pane goes, the focus to the other */
    vte_terminal_feed_child(VTE_TERMINAL(b), "exit 0\r", -1);
    g_assert_true(wait_for(log_has_lines, GINT_TO_POINTER(1)));
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (pane_count() > 1 && g_get_monotonic_time() < end) spin(10);
    g_assert_cmpuint(pane_count(), ==, 1);
    GtkWidget* box = term_current_box(app);
    g_assert_true(gtk_widget_get_first_child(box) == GTK_WIDGET(term_notebook_of(a)));
    spin(50);
    g_assert_true(gtk_widget_has_focus(a));
    /* The last one: the panel closes, the preview gets the focus */
    rebuilds = 0;
    vte_terminal_feed_child(VTE_TERMINAL(a), "exit 1\r", -1);
    g_assert_true(wait_for(no_terminal, NULL));
    g_assert_false(gtk_widget_get_visible(app->term_scroll));
    g_assert_cmpint(rebuilds, ==, 1);
    g_assert_true(gtk_widget_has_focus(preview));
    /* Nothing else shown: the preview comes back */
    gtk_widget_set_visible(app->viewer_box, FALSE);
    terminal_open(app, FALSE, NULL);
    a = last_pane();
    g_assert_true(wait_for(spawned, a));
    vte_terminal_feed_child(VTE_TERMINAL(a), "exit 0\r", -1);
    g_assert_true(wait_for(no_terminal, NULL));
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    teardown();
}

static void test_command(void) {
    if (no_display()) return;
    setup();
    /* A program that ends: its tab goes */
    const gchar* const ok[] = {"sh", "-c", "pwd > \"$SHELL_LOG\"", NULL};
    gchar* sub = g_build_filename(dir, "sub", NULL);
    terminal_open_command(app, ok, sub);
    g_assert_true(wait_for(has_file, shell_log));
    g_assert_true(wait_for(no_terminal, NULL));
    gchar* text = log_text(shell_log);
    gchar* want = g_strconcat(sub, "\n", NULL);
    g_assert_cmpstr(text, ==, want);
    g_free(want);
    g_free(text);
    /* A missing one: kept open with the error, closed by Enter */
    const gchar* const missing[] = {"no-such-program-here", NULL};
    terminal_open_command(app, missing, NULL);
    GtkWidget* t = last_pane();
    g_assert_true(wait_for(exited, t));
    g_assert_true(wait_for(shows_hint, t));
    gchar* shown = vte_terminal_get_text_format(VTE_TERMINAL(t), VTE_FORMAT_TEXT);
    g_assert_nonnull(strstr(shown, "no-such-program-here"));
    g_assert_nonnull(strstr(shown, "[ Press Enter to close ]"));
    g_free(shown);
    guint serial = 0;
    const gchar* notice = app_notice_get(app, NULL, &serial);
    g_assert_true(g_str_has_prefix(notice, "Cannot start terminal: "));
    /* Ctrl+Shift+V is no close key; Enter is */
    gtk_widget_grab_focus(t);
    spin(20);
    GtkEventController* keys = key_controller(t);
    gboolean handled = FALSE;
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_a, 0, 0, &handled);
    g_assert_false(handled);
    g_assert_cmpuint(pane_count(), ==, 1);
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_q, 0, GDK_CONTROL_MASK, &handled);
    g_assert_false(handled); /* Ctrl+Q never swallowed */
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Return, 0, 0, &handled);
    g_assert_true(handled);
    g_assert_true(no_terminal(NULL));
    /* Shift+Enter is no close key either; Ctrl+d is */
    terminal_open_command(app, missing, NULL);
    t = last_pane();
    g_assert_true(wait_for(exited, t));
    keys = key_controller(t);
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Return, 0, GDK_SHIFT_MASK, &handled);
    g_assert_false(handled);
    g_assert_cmpuint(pane_count(), ==, 1);
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_d, 0, GDK_CONTROL_MASK, &handled);
    g_assert_true(handled);
    g_assert_true(no_terminal(NULL));
    /* NULL or empty argv: nothing */
    const gchar* const empty[] = {NULL};
    terminal_open_command(app, empty, NULL);
    terminal_open_command(app, NULL, NULL);
    g_assert_true(no_terminal(NULL));
    g_free(sub);
    teardown();
}

static void test_typed_remote(void) {
    if (no_display()) return;
    setup();
    /* Typed once the shell runs */
    terminal_open_typed(app, "typed line\r");
    GtkWidget* t = last_pane();
    g_assert_true(wait_for(log_has_lines, GINT_TO_POINTER(1)));
    gchar* text = log_text(shell_log);
    gchar* base = g_path_get_basename(dir);
    gchar* want = g_strdup_printf("%s typed line\n", base);
    g_assert_cmpstr(text, ==, want);
    g_free(want);
    g_free(base);
    g_free(text);
    g_assert_null(g_object_get_data(G_OBJECT(t), "lookin-term-typed"));
    terminal_open_typed(app, NULL);
    g_assert_cmpuint(pane_count(), ==, 2);
    /* A remote shell: ssh with a cd to its folder (~ left out of the quotes),
     * the machine's name kept; SSH failing: kept open, a notice */
    RemoteMachine* rm = g_new0(RemoteMachine, 1);
    rm->id = g_strdup("m1");
    rm->name = g_strdup("Box");
    rm->host = g_strdup("fakehost");
    rm->remote_path = g_strdup("~/a b");
    remote_machine_add(app, rm);
    terminal_open_remote(app, "m1");
    GtkWidget* r = last_pane();
    g_assert_cmpstr(g_object_get_data(G_OBJECT(r), "lookin-term-remote"), ==, "Box");
    g_assert_true(wait_for(exited, r));
    text = log_text(ssh_log);
    g_assert_true(g_str_has_suffix(text, " fakehost cd ~/'a b' 2>/dev/null; exec $SHELL -l\n"));
    g_assert_nonnull(strstr(text, "-t"));
    g_free(text);
    const gchar* notice = app_notice_get(app, NULL, NULL);
    g_assert_cmpstr(notice, ==, "Remote terminal on Box closed (SSH error)");
    /* Unknown machine: a local shell; NULL: nothing */
    terminal_open_remote(app, "nope");
    g_assert_null(g_object_get_data(G_OBJECT(last_pane()), "lookin-term-remote"));
    guint n = pane_count();
    terminal_open_remote(app, NULL);
    g_assert_cmpuint(pane_count(), ==, n);
    /* The active machine for terminal_open(), its folder "~": no cd */
    g_free(rm->remote_path);
    rm->remote_path = g_strdup("~");
    g_unlink(ssh_log);
    app->current_remote_id = g_strdup("m1");
    terminal_open(app, FALSE, NULL);
    g_clear_pointer(&app->current_remote_id, g_free);
    g_assert_true(wait_for(has_file, ssh_log));
    g_assert_true(wait_for(exited, last_pane()));
    text = log_text(ssh_log);
    g_assert_true(g_str_has_suffix(text, " -t fakehost\n"));
    g_free(text);
    /* ssh ending otherwise (the remote shell's own status): the pane closes */
    g_setenv("SSH_EXIT", "1", TRUE);
    terminal_open_remote(app, "m1");
    GtkWidget* gone = last_pane();
    g_object_add_weak_pointer(G_OBJECT(gone), (gpointer*)&gone);
    g_assert_true(wait_for(is_null, &gone));
    g_unsetenv("SSH_EXIT");
    teardown();
}

static void test_tabs_workspaces(void) {
    if (no_display()) return;
    setup();
    terminal_open(app, FALSE, NULL);
    GtkWidget* a = last_pane();
    /* A shell added to the preview notebook, a panel one moved there */
    GtkWidget* p = terminal_add_tab(app, GTK_NOTEBOOK(app->notebook));
    GtkNotebook* pnb = GTK_NOTEBOOK(app->notebook);
    g_assert_cmpint(gtk_notebook_page_num(pnb, p), ==, 1);
    g_assert_cmpint(gtk_notebook_get_current_page(pnb), ==, 1);
    g_assert_true(gtk_notebook_get_tab_detachable(pnb, p));
    terminal_open(app, FALSE, NULL);
    GtkWidget* b = last_pane();
    g_assert_true(wait_for(spawned, b));
    GtkWidget* label = gtk_notebook_get_tab_label(term_notebook_of(b), b);
    terminal_move_tab(b, pnb);
    g_assert_cmpint(gtk_notebook_page_num(pnb, b), ==, 2);
    g_assert_true(gtk_notebook_get_tab_label(pnb, b) == label);
    terminal_move_tab(NULL, pnb);
    terminal_move_tab(a, NULL);
    g_assert_cmpuint(pane_count(), ==, 1);
    /* The workspace hidden: its preview terminals leave with it, in order */
    terminal_workspace_hidden(app, &app->workspaces[0]);
    g_assert_cmpint(gtk_notebook_get_n_pages(pnb), ==, 1);
    g_assert_cmpuint(terminal_workspace_preview_tab_count(&app->workspaces[0]), ==, 2);
    app->current_ws = 1;
    terminal_workspace_shown(app, &app->workspaces[1]);
    g_assert_null(terminal_last_focused(app));
    GtkWidget* box1 = terminal_workspace_box(&app->workspaces[1]);
    g_assert_true(gtk_stack_get_visible_child(GTK_STACK(gtk_widget_get_parent(box1))) == box1);
    GPtrArray* none = term_all_panes(app);
    g_assert_cmpuint(none->len, ==, 0);
    g_ptr_array_unref(none);
    terminal_workspace_hidden(app, &app->workspaces[1]);
    app->current_ws = 0;
    terminal_workspace_shown(app, &app->workspaces[0]);
    g_assert_cmpuint(terminal_workspace_preview_tab_count(&app->workspaces[0]), ==, 0);
    g_assert_cmpint(gtk_notebook_get_n_pages(pnb), ==, 3);
    g_assert_true(gtk_notebook_get_nth_page(pnb, 1) == p);
    g_assert_true(gtk_notebook_get_nth_page(pnb, 2) == b);
    g_assert_true(gtk_notebook_get_tab_label(pnb, b) == label);
    g_assert_true(gtk_notebook_get_tab_reorderable(pnb, b));
    /* The last focused terminal forgotten in every workspace */
    gtk_widget_grab_focus(a);
    spin(20);
    g_assert_true(terminal_last_focused(app) == a);
    terminal_forget(app, a);
    g_assert_null(terminal_last_focused(app));
    /* Step through the tabs from a focused terminal */
    term_spawn_pane(app, FALSE);
    spin(50);
    GtkWidget* c = last_pane();
    gtk_widget_grab_focus(c);
    spin(20);
    g_assert_true(terminal_step_tab(app, 1));
    g_assert_true(gtk_widget_has_focus(a));
    gtk_widget_grab_focus(preview);
    g_assert_false(terminal_step_tab(app, 1));
    /* The theme again: the palette's new terminal background */
    g_assert_true(palette_set(PAL_BG_TERMINAL, "#336699"));
    terminal_refresh_theme();
    GdkRGBA bg;
    vte_terminal_get_color_background_for_draw(VTE_TERMINAL(a), &bg);
    g_assert_cmpfloat_with_epsilon(bg.red, 0x33 / 255.0, 0.002);
    g_assert_cmpfloat_with_epsilon(bg.blue, 0x99 / 255.0, 0.002);
    palette_reset();
    terminal_refresh_theme();
    /* A terminal moved to the preview notebook and closed there: forgotten
     * once gone (its program ended before: no child-exited to close it) */
    const gchar* const missing[] = {"no-such-program-here", NULL};
    terminal_open_command(app, missing, NULL);
    GtkWidget* gone = last_pane();
    g_assert_true(wait_for(exited, gone));
    terminal_move_tab(gone, pnb);
    gtk_notebook_set_current_page(pnb, gtk_notebook_page_num(pnb, gone));
    gtk_widget_grab_focus(gone);
    spin(20);
    g_assert_true(terminal_last_focused(app) == gone);
    /* (the preview in front, nothing focused: no other terminal focused then) */
    gtk_notebook_set_current_page(pnb, 0);
    gtk_window_set_focus(GTK_WINDOW(win), NULL);
    spin(20);
    g_assert_true(terminal_last_focused(app) == gone);
    g_object_add_weak_pointer(G_OBJECT(gone), (gpointer*)&gone);
    gtk_notebook_remove_page(pnb, gtk_notebook_page_num(pnb, gone));
    g_assert_true(wait_for(is_null, &gone));
    g_assert_null(terminal_last_focused(app));
    /* The shown workspace removed: its preview terminals and panes go */
    terminal_workspace_removed(app, &app->workspaces[0]);
    g_assert_null(app->workspaces[0].term);
    g_assert_cmpint(gtk_notebook_get_n_pages(pnb), ==, 1);
    g_assert_null(terminal_workspace_box(&app->workspaces[0]));
    g_assert_cmpuint(terminal_workspace_preview_tab_count(&app->workspaces[0]), ==, 0);
    app->current_ws = 1;
    terminal_workspace_shown(app, &app->workspaces[1]);
    teardown();
}

static void test_hidden_close(void) {
    if (no_display()) return;
    setup();
    terminal_open(app, FALSE, NULL);
    GtkWidget* a = last_pane();
    term_spawn_pane(app, TRUE);
    GtkWidget* c = last_pane();
    g_assert_true(wait_for(spawned, a));
    g_assert_true(wait_for(spawned, c));
    gtk_widget_grab_focus(c);
    spin(20);
    g_assert_true(terminal_last_focused(app) == c);
    gpointer was_c = c;
    terminal_workspace_hidden(app, &app->workspaces[0]);
    app->current_ws = 1;
    terminal_workspace_shown(app, &app->workspaces[1]);
    terminal_open(app, FALSE, NULL);
    GtkWidget* x = last_pane();
    g_assert_true(wait_for(spawned, x));
    spin(50);
    /* The hidden workspace's pane ends: nothing changes in the one shown */
    layout_changes = rebuilds = 0;
    g_object_add_weak_pointer(G_OBJECT(c), (gpointer*)&c);
    vte_terminal_feed_child(VTE_TERMINAL(c), "exit 0\r", -1);
    g_assert_true(wait_for(is_null, &c));
    spin(50);
    g_assert_cmpint(layout_changes, ==, 0);
    g_assert_cmpint(rebuilds, ==, 0);
    g_assert_true(gtk_widget_get_visible(app->term_scroll));
    g_assert_cmpuint(pane_count(), ==, 1);
    /* Back to it: one pane left, the closed one forgotten */
    terminal_workspace_hidden(app, &app->workspaces[1]);
    app->current_ws = 0;
    terminal_workspace_shown(app, &app->workspaces[0]);
    g_assert_cmpuint(pane_count(), ==, 1);
    g_assert_true(last_pane() == a);
    g_assert_true(terminal_last_focused(app) != was_c);
    teardown();
}

#endif

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    /* An empty notebook shown makes GTK warn about its tab bar under Xvfb
     * (GtkGizmo min height -3): warnings not fatal, criticals still */
    g_log_set_always_fatal(G_LOG_FATAL_MASK | G_LOG_LEVEL_CRITICAL);
#ifdef HAVE_VTE
    g_test_add_func("/terminal/open", test_open);
    g_test_add_func("/terminal/close", test_close);
    g_test_add_func("/terminal/command", test_command);
    g_test_add_func("/terminal/typed_remote", test_typed_remote);
    g_test_add_func("/terminal/tabs_workspaces", test_tabs_workspaces);
    g_test_add_func("/terminal/hidden_close", test_hidden_close);
#endif
    return g_test_run();
}

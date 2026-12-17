/* Differential test of diagnostics_tab (tools/rust_difftest.sh
 * src/chrome/diagnostics_tab.c), on the frame of gtk_side.h.
 *
 * Each side: a window with an entry, the preview notebook (a preview page,
 * at times the Git page, a References, a
 * Search, a Help or a System Monitor page) in the viewer box (hidden at
 * times), and the terminal panel (terminal_init(), Rust on both sides).
 * The Git page is the real one (git_tab_init()) at times.
 * PATH is a folder of the side's own with fake programs (ctags, gcc, make,
 * cargo, git, clangd, rust-analyzer, pylsp, a fake ssh): the local checks
 * find those and nothing else; its own lsp.ini (none, one naming other
 * servers or turning some off), a project folder with C, Python, Rust and
 * Make files, a subfolder and hidden files. The remote store holds
 * machines (hosts the fake ssh answers for: a full reply of an apt system,
 * an apk one, one without os-release, a refusal on stderr, an empty reply),
 * connected or not (a connected one has its control socket path made, so
 * that ssh_exec_async() runs the fake ssh), with or without a name, user,
 * port and identity file; the workspace's machine at random (or an unknown
 * id); LOOKINFILES_SSH_LIBSSH 0 or 1 and the ssh program there or not by
 * round. SHELL is a fake shell that
 * puts its terminal in raw mode and logs what it is sent (the text typed
 * by Open in Terminal).
 *
 * Random steps: diagnostics_tab_show() (no check, a check, a check that
 * is folded, an unknown one; NULL app), diagnostics_tab_is_open(),
 * diagnostics_tab_close_shown() (another page current, the viewer box
 * hidden, the focus elsewhere), Check Again (once or twice at once),
 * the machine of the dropdown chosen, a button of the list clicked (Copy,
 * Open in Terminal, a fold), the close button, a middle click on the tab
 * label, the workspaces hidden / shown / removed, a machine connected or
 * disconnected, a machine added, the workspace's machine changed, the
 * folder or lsp.ini changed, the current page changed, the viewer box
 * hidden, the focus moved, a connected machine that answers chosen. Each
 * step waits until the checks are done (the header no longer says
 * Checking…) and Open in Terminal's text reached the shell's log.
 * Compared after each step: the notebook's pages and current page,
 * app->diagnostics_page and each workspace's, diagnostics_tab_is_open(),
 * the viewer box, the focus, the list's rows count and selection, the
 * dropdown's entries and selection, the page's widget dump (header, rows),
 * the events (CHROME_CHANGED, LAYOUT_REBUILT), the notice, the clipboard
 * text, the shell's log, the count of ssh runs and the terminals made.
 *
 * Build: no wraps
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/diagnostics_tab.h"
#include "core/app_events.h"
#include "core/ssh_session.h"
#include "explorer/remote_store.h"
#include "git/git_tab.h"
#include "terminal/terminal.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

void c_diagnostics_tab_show(AppData* app, const gchar* id);
gboolean c_diagnostics_tab_is_open(AppData* app);
gboolean c_diagnostics_tab_close_shown(AppData* app);
void c_diagnostics_tab_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_diagnostics_tab_workspace_shown(AppData* app, VirtualLayout* ws);
void c_diagnostics_tab_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GtkWidget* git_page;
static GString* events;
static gchar* work;
static gchar* shell_log;
static gchar* ssh_log; /* a line per ssh run */
static gchar* project;
/* Open in Terminal clicked: its text is awaited in the shell's log */
static gboolean expect_log;

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(events, "[chrome]");
}

static void on_rebuilt(AppData* app) {
    (void)app;
    g_string_append(events, "[rebuilt]");
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* entry;
} World;

static GtkWidget* find_type(GtkWidget* w, GType t) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, t);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The page's header bar (its first child) */
static GtkWidget* header_bar(AppData* app) {
    return app->diagnostics_page != NULL ? gtk_widget_get_first_child(app->diagnostics_page) : NULL;
}

/* The list of checks (in the scrolled window under the header; the
 * dropdown has a list of its own) */
static GtkWidget* main_list(AppData* app) {
    return app->diagnostics_page != NULL
               ? find_type(gtk_widget_get_last_child(app->diagnostics_page), GTK_TYPE_LIST_VIEW)
               : NULL;
}

static GtkWidget* dropdown(AppData* app) {
    GtkWidget* bar = header_bar(app);
    return bar != NULL ? find_type(bar, GTK_TYPE_DROP_DOWN) : NULL;
}

static GtkWidget* info_label(AppData* app) {
    GtkWidget* bar = header_bar(app);
    if (bar == NULL) return NULL;
    GtkWidget* first = gtk_widget_get_first_child(bar);
    return first != NULL ? gtk_widget_get_next_sibling(first) : NULL;
}

static gchar* read_file_or_empty(const gchar* path) {
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) text = g_strdup("");
    return text;
}

/* The shell's log, then the count of ssh runs */
static gchar* read_log(void) {
    gchar* text = read_file_or_empty(shell_log);
    gchar* runs = read_file_or_empty(ssh_log);
    gchar* all = g_strdup_printf("%s\nssh runs: %zu", text, strlen(runs));
    g_free(runs);
    g_free(text);
    return all;
}

static gint count_vte(AppData* app) {
    GType t = g_type_from_name("VteTerminal");
    return t != 0 && app->term_scroll != NULL ? widget_dump_count(app->term_scroll, t) : 0;
}

static gchar* clipboard_text(GtkWidget* w) {
    GdkContentProvider* p = gdk_clipboard_get_content(gtk_widget_get_clipboard(w));
    if (p == NULL) return g_strdup("(none)");
    GValue v = G_VALUE_INIT;
    g_value_init(&v, G_TYPE_STRING);
    gchar* text = gdk_content_provider_get_value(p, &v, NULL) ? g_value_dup_string(&v) : g_strdup("(?)");
    g_value_unset(&v);
    return text;
}

static gchar* state_of(gpointer data) {
    World* w = data;
    AppData* app = w->app;
    GString* s = g_string_new(NULL);
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_string_append_printf(s, "pages %d current %d:", gtk_notebook_get_n_pages(nb), gtk_notebook_get_current_page(nb));
    for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
        GtkWidget* p = gtk_notebook_get_nth_page(nb, i);
        g_string_append_printf(s, " %s", p == app->diagnostics_page ? "DIAG" : p == git_page ? "GIT" : gtk_widget_get_name(p));
        if (p == app->diagnostics_page) {
            gchar* l = widget_dump(gtk_notebook_get_tab_label(nb, p));
            g_string_append_printf(s, "\nlabel %s", l);
            g_free(l);
        }
    }
    g_string_append_printf(s, "\nopen %d viewer %d", CALL(diagnostics_tab_is_open)(app),
                           gtk_widget_get_visible(app->viewer_box));
    for (gint i = 0; i < app->num_workspaces; i++) {
        g_string_append_printf(s, " ws%d %d", i, app->workspaces[i].diagnostics_page != NULL);
    }
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w->win));
    g_string_append_printf(s, " focus %s", focus == NULL ? "none" : G_OBJECT_TYPE_NAME(focus));
    if (app->diagnostics_page != NULL) {
        GtkWidget* lv = main_list(app);
        GtkSelectionModel* m = gtk_list_view_get_model(GTK_LIST_VIEW(lv));
        g_string_append_printf(s, "\nrows %u selected %u", g_list_model_get_n_items(G_LIST_MODEL(m)),
                               gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(m)));
        GtkWidget* dd = dropdown(app);
        GListModel* names = gtk_drop_down_get_model(GTK_DROP_DOWN(dd));
        g_string_append_printf(s, " machines (sel %u):", gtk_drop_down_get_selected(GTK_DROP_DOWN(dd)));
        for (guint i = 0; names != NULL && i < g_list_model_get_n_items(names); i++) {
            g_string_append_printf(s, " %s", gtk_string_list_get_string(GTK_STRING_LIST(names), i));
        }
        g_string_append_c(s, '\n');
        gchar* dump = widget_dump(app->diagnostics_page);
        g_string_append(s, dump);
        g_free(dump);
    }
    gboolean undo = FALSE;
    guint serial = 0;
    const gchar* notice = app_notice_get(app, &undo, &serial);
    gchar* clip = clipboard_text(w->win);
    gchar* log = read_log();
    g_string_append_printf(s, "\nnotice %s (%u) clipboard [%s] terminals %d log [%s]", notice != NULL ? notice : "-",
                           serial, clip, count_vte(app), log);
    g_free(log);
    g_free(clip);
    /* the side's own folder */
    g_string_replace(s, work, "<work>", 0);
    return g_string_free(s, FALSE);
}

/* Until the checks are done and the shell's log is still */
static void wait_done(World* w) {
    gint64 end = g_get_monotonic_time() + 8 * G_USEC_PER_SEC;
    gchar* last = NULL;
    gint same = 0;
    while (g_get_monotonic_time() < end) {
        for (gint i = 0; i < 100 && g_main_context_iteration(NULL, FALSE); i++) {
        }
        GtkWidget* info = info_label(w->app);
        gboolean busy = info != NULL && g_strcmp0(gtk_label_get_text(GTK_LABEL(info)), "Checking…") == 0;
        gchar* log = read_log();
        same = last != NULL && strcmp(log, last) == 0 ? same + 1 : 0;
        g_free(last);
        last = log;
        if (!busy && same >= 20 && (!expect_log || log[0] != '\n')) break;
        g_usleep(5000);
    }
    g_free(last);
    expect_log = FALSE;
    gtk_side_settle(w->win);
}

static void write_script(const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(work, name, NULL);
    g_file_set_contents(path, text, -1, NULL);
    g_chmod(path, 0755);
    g_free(path);
}

static void write_file(const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(work, name, NULL);
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(path, text, -1, NULL);
    g_free(dir);
    g_free(path);
}

#define GOOD_REPLY                                                                                                     \
    "@@os\\nNAME=Ubuntu\\nID=ubuntu\\nPRETTY_NAME=\\\"Ubuntu 24.04 LTS\\\"\\n@@find\\nfind (GNU findutils) 4.9.0\\n"   \
    "@@jupyter\\n/usr/bin/python3\\n@@versions\\ngcc\\t/usr/bin/gcc\\tgcc (Ubuntu 13.2.0) 13.2.0\\n"                     \
    "make\\t/usr/bin/make\\tGNU Make 4.3\\nnode\\t/usr/bin/node\\tv18.19.1\\n"                                       \
    "@@path\\ngit\\t/usr/bin/git\\ngrep\\t/bin/grep\\npython3\\t/usr/bin/python3\\nclangd\\t/usr/bin/clangd\\n"        \
    "pylsp\\t\\n@@end\\n"
#define ALPINE_REPLY                                                                                                   \
    "@@os\\nID=alpine\\nPRETTY_NAME=\\\"Alpine Linux v3.19\\\"\\n@@find\\nBusyBox v1.36\\n@@jupyter\\n@@versions\\n"   \
    "@@path\\ngrep\\t/bin/grep\\ngopls\\t/root/go/bin/gopls\\n@@end\\n"

static void setup_files(void) {
    gchar* mine = g_strdup_printf("work%d", gtk_side_me);
    work = g_build_filename(gtk_side_dir, mine, NULL);
    g_free(mine);
    g_mkdir_with_parents(work, 0700);
    gchar* d = g_build_filename(work, "bin", NULL);
    g_mkdir_with_parents(d, 0700);
    g_free(d);
    write_script("bin/ctags", "#!/bin/sh\necho 'Universal Ctags 6.0.0'\n");
    write_script("bin/gcc", "#!/bin/sh\necho 'gcc (GCC) 14.1.1 20240720'\necho 'Copyright'\n");
    write_script("bin/make", "#!/bin/sh\necho 'GNU Make 4.4.1'\n");
    write_script("bin/cargo", "#!/bin/sh\necho 'cargo 1.83.0 (5ffbef321 2024-10-29)'\n");
    write_script("bin/git", "#!/bin/sh\necho 'git version 2.45'\n");
    write_script("bin/clangd", "#!/bin/sh\nexit 0\n");
    write_script("bin/rust-analyzer", "#!/bin/sh\nexit 0\n");
    write_script("bin/pylsp", "#!/bin/sh\nexit 0\n");
    write_script("bin/mypyls", "#!/bin/sh\nexit 0\n");
    write_script("bin/ssh",
                 "#!/bin/sh\n"
                 "printf x >> \"$SSH_LOG\"\n"
                 "case \"$*\" in\n"
                 "*hgood*) printf '" GOOD_REPLY "';;\n"
                 "*halpine*) printf '" ALPINE_REPLY "';;\n"
                 "*hnoos*) printf 'garbage\\n@@path\\ngit\\t/bin/git\\n@@end\\n';;\n"
                 "*hbad*) echo '  Permission denied (publickey).  ' >&2; exit 255;;\n"
                 "*) exit 0;;\n"
                 "esac\n");
    write_script("bin/shell", "#!/bin/sh\n/bin/stty raw -echo 2>/dev/null\nexec /bin/cat >> \"$SHELL_LOG\"\n");
    write_file("proj/main.c", "int main(void) { return 0; }\n");
    write_file("proj/Makefile", "all:\n");
    write_file("proj/sub/x.py", "print(1)\n");
    write_file("proj/sub/deeper/y.go", "package y\n");
    write_file("proj/.hidden.rs", "fn main() {}\n");
    write_file("proj/Cargo.toml", "[package]\n");
    write_file("proj2/a.rs", "fn main() {}\n");
    write_file("proj2/b.hs", "main = pure ()\n");
    project = g_build_filename(work, "proj", NULL);
    gchar* bin = g_build_filename(work, "bin", NULL);
    g_setenv("PATH", bin, TRUE);
    gchar* shell = g_build_filename(bin, "shell", NULL);
    g_setenv("SHELL", shell, TRUE);
    g_free(shell);
    g_free(bin);
    shell_log = g_build_filename(work, "shell.log", NULL);
    g_setenv("SHELL_LOG", shell_log, TRUE);
    ssh_log = g_build_filename(work, "ssh.log", NULL);
    g_setenv("SSH_LOG", ssh_log, TRUE);
    gchar* run = g_build_filename(work, "run", NULL);
    g_mkdir_with_parents(run, 0700);
    g_setenv("XDG_RUNTIME_DIR", run, TRUE);
    g_free(run);
    g_setenv("LANGUAGE", "C", TRUE);
}

static void write_lsp_ini(void) {
    static const gchar* const INIS[] = {NULL, "[servers]\npython=mypyls --stdio\nrust=off\n",
                                        "[servers]\nc=none\ngo=gopls serve\n", "not an ini [\n"};
    const gchar* text = GTK_SIDE_SOME(INIS);
    gchar* path = g_build_filename(g_get_user_config_dir(), "lookinfiles", "lsp.ini", NULL);
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0700);
    if (text == NULL) g_unlink(path);
    else g_file_set_contents(path, text, -1, NULL);
    g_free(dir);
    g_free(path);
}

static const gchar* const HOSTS[] = {"hgood", "halpine", "hnoos", "hbad", "hmute"};

static void set_connected(RemoteMachine* rm, gboolean on) {
    rm->is_connected = on;
    SshTarget t = remote_machine_target(rm);
    gchar* path = ssh_session_control_path(&t);
    if (path != NULL) {
        if (on) g_file_set_contents(path, "", 0, NULL);
        else g_unlink(path);
    }
    g_free(path);
}

static guint machine_serial;

static RemoteMachine* add_machine(AppData* app) {
    static const gchar* const NAMES[] = {"", "Box", NULL, "Été"};
    static const gchar* const USERS[] = {NULL, "bob", ""};
    static const gchar* const KEYS[] = {NULL, "", "/k/id rsa", "~/.ssh/id"};
    static const gint PORTS[] = {0, 22, 2222, -1};
    RemoteMachine* rm = g_new0(RemoteMachine, 1);
    rm->id = g_strdup_printf("m%u", machine_serial++);
    rm->name = g_strdup(GTK_SIDE_SOME(NAMES));
    rm->host = g_strdup(GTK_SIDE_SOME(HOSTS));
    rm->user = g_strdup(GTK_SIDE_SOME(USERS));
    rm->port = PORTS[gtk_side_pick(G_N_ELEMENTS(PORTS))];
    rm->identity_file = g_strdup(GTK_SIDE_SOME(KEYS));
    remote_machine_add(app, rm);
    set_connected(rm, gtk_side_pick(3) != 0);
    return rm;
}

static GtkWidget* named_page(const gchar* name) {
    GtkWidget* p = gtk_label_new(name);
    gtk_widget_set_name(p, name);
    return p;
}

static void click(GtkWidget* button) {
    g_signal_emit_by_name(button, "clicked");
}

static void set_base(AppData* app) {
    gchar* p2 = g_build_filename(work, "proj2", NULL);
    gchar* sub = g_build_filename(project, "sub", NULL);
    const gchar* bases[] = {project, p2, sub, NULL, "relative/dir", "/nonexistent/x", "sftp://h/x"};
    g_free(app->base_dir);
    app->base_dir = g_strdup(bases[gtk_side_pick(G_N_ELEMENTS(bases))]);
    g_free(p2);
    g_free(sub);
}

static void step(World* w, GString* s, gint what) {
    AppData* app = w->app;
    static const gchar* const IDS[] = {NULL, "ctags", "lsp-python", "c", "go", "lsp-rust", "zzz", "ssh-transport",
                                       "libssh", "lsp-haskell", "java", "jupyter", NULL};
    switch (what) {
    case 0: case 1: case 2: {
        const gchar* id = GTK_SIDE_SOME(IDS);
        gboolean null_app = gtk_side_pick(25) == 0;
        g_string_append_printf(s, "show %s%s", id != NULL ? id : "(null)", null_app ? " null app" : "");
        CALL(diagnostics_tab_show)(null_app ? NULL : app, id);
        break;
    }
    case 3: {
        gint k = gtk_side_pick(5);
        if (k == 0) gtk_widget_grab_focus(w->entry);
        else if (k == 1) gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
        else if (k == 2) gtk_widget_set_visible(app->viewer_box, FALSE);
        gtk_side_settle(w->win);
        gboolean closed = CALL(diagnostics_tab_close_shown)(gtk_side_pick(25) == 0 ? NULL : app);
        g_string_append_printf(s, "close shown (%d): %d", k, closed);
        break;
    }
    case 4: case 5: {
        GtkWidget* bar = header_bar(app);
        if (bar == NULL) {
            g_string_append(s, "no page to check again");
            break;
        }
        GtkWidget* refresh = gtk_widget_get_prev_sibling(gtk_widget_get_last_child(bar));
        gint times = 1 + (gtk_side_pick(3) == 0);
        for (gint i = 0; i < times; i++) click(refresh);
        g_string_append_printf(s, "check again x%d", times);
        break;
    }
    case 6: {
        GtkWidget* dd = dropdown(app);
        if (dd == NULL) {
            g_string_append(s, "no dropdown");
            break;
        }
        guint n = g_list_model_get_n_items(gtk_drop_down_get_model(GTK_DROP_DOWN(dd)));
        guint k = (guint)gtk_side_pick((gint)n + 1);
        if (gtk_side_pick(3) == 0) {
            /* the terminals of the workspace on a machine (maybe the one shown) */
            GList* list = remote_machine_list(app);
            RemoteMachine* rm = g_list_nth_data(list, gtk_side_pick((gint)g_list_length(list) + 1));
            g_free(app->current_remote_id);
            app->current_remote_id = rm != NULL ? g_strdup(rm->id) : NULL;
            g_string_append_printf(s, "active %s, ", rm != NULL ? rm->id : "-");
        }
        g_string_append_printf(s, "machine %u of %u", k, n);
        if (k < n) gtk_drop_down_set_selected(GTK_DROP_DOWN(dd), k);
        break;
    }
    case 7: case 8: case 9: {
        GtkWidget* lv = main_list(app);
        gint n = lv != NULL ? widget_dump_count(lv, GTK_TYPE_BUTTON) : 0;
        if (n == 0) {
            g_string_append(s, "no list button");
            break;
        }
        /* mostly a shown one */
        GtkWidget* b = NULL;
        for (gint tries = 0; tries < 30; tries++) {
            b = widget_dump_nth(lv, GTK_TYPE_BUTTON, gtk_side_pick(n));
            if (gtk_widget_get_visible(b) && gtk_widget_get_sensitive(b)) break;
        }
        const gchar* label = gtk_button_get_label(GTK_BUTTON(b));
        g_string_append_printf(s, "click [%s] vis %d", label != NULL ? label : "(null)", gtk_widget_get_visible(b));
        /* (a terminal of a machine runs the fake ssh, not the shell) */
        expect_log = g_strcmp0(label, "Open in Terminal") == 0 && gtk_widget_get_visible(b) &&
                     gtk_widget_get_sensitive(b) && remote_get_active_machine(app) == NULL;
        click(b);
        break;
    }
    case 10: {
        GtkWidget* bar = header_bar(app);
        if (bar == NULL) {
            g_string_append(s, "no close button");
            break;
        }
        click(gtk_widget_get_last_child(bar));
        g_string_append(s, "close button");
        break;
    }
    case 11: {
        GtkWidget* page = app->diagnostics_page;
        GtkWidget* label = page != NULL ? gtk_notebook_get_tab_label(GTK_NOTEBOOK(app->notebook), page) : NULL;
        if (label == NULL) {
            g_string_append(s, "no label");
            break;
        }
        GListModel* ctls = gtk_widget_observe_controllers(label);
        for (guint k = 0; k < g_list_model_get_n_items(ctls); k++) {
            GtkEventController* c = g_list_model_get_item(ctls, k);
            if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
            g_object_unref(c);
        }
        g_object_unref(ctls);
        g_string_append(s, "label middle click");
        break;
    }
    case 12: case 13: {
        gint k = gtk_side_pick(app->num_workspaces);
        VirtualLayout* ws = &app->workspaces[k];
        gint op = gtk_side_pick(3);
        gboolean null_ws = gtk_side_pick(20) == 0;
        if (op == 0) {
            g_string_append_printf(s, "ws %d hidden", k);
            CALL(diagnostics_tab_workspace_hidden)(app, null_ws ? NULL : ws);
        } else if (op == 1) {
            g_string_append_printf(s, "ws %d shown", k);
            CALL(diagnostics_tab_workspace_shown)(app, null_ws ? NULL : ws);
        } else {
            g_string_append_printf(s, "ws %d removed", k);
            CALL(diagnostics_tab_workspace_removed)(app, null_ws ? NULL : ws);
        }
        if (gtk_side_pick(3) == 0) {
            app->current_ws = gtk_side_pick(app->num_workspaces);
            g_string_append_printf(s, ", current %d", app->current_ws);
        }
        break;
    }
    case 14: {
        GList* list = remote_machine_list(app);
        gint n = (gint)g_list_length(list);
        gint k = gtk_side_pick(4);
        if (k == 0 || n == 0) {
            RemoteMachine* rm = add_machine(app);
            g_string_append_printf(s, "machine added %s %s", rm->id, rm->host);
        } else if (k == 1) {
            RemoteMachine* rm = g_list_nth_data(list, gtk_side_pick(n));
            set_connected(rm, !rm->is_connected);
            g_string_append_printf(s, "machine %s connected %d", rm->id, rm->is_connected);
        } else {
            g_free(app->current_remote_id);
            gint i = gtk_side_pick(n + 2);
            RemoteMachine* rm = i < n ? g_list_nth_data(list, i) : NULL;
            app->current_remote_id = rm != NULL ? g_strdup(rm->id) : i == n ? g_strdup("unknown") : NULL;
            g_string_append_printf(s, "active machine %s", app->current_remote_id ? app->current_remote_id : "-");
        }
        break;
    }
    case 15:
        if (gtk_side_pick(2)) {
            set_base(app);
            g_string_append_printf(s, "folder %s", app->base_dir != NULL ? app->base_dir : "(null)");
        } else {
            write_lsp_ini();
            g_string_append(s, "lsp.ini");
        }
        break;
    case 16: {
        GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
        gint k = gtk_side_pick(gtk_notebook_get_n_pages(nb));
        gtk_notebook_set_current_page(nb, k);
        if (gtk_side_pick(4) == 0) gtk_widget_set_visible(app->viewer_box, !gtk_widget_get_visible(app->viewer_box));
        g_string_append_printf(s, "page %d viewer %d", k, gtk_widget_get_visible(app->viewer_box));
        break;
    }
    case 17:
        gtk_widget_grab_focus(w->entry);
        g_string_append(s, "focus entry");
        break;
    case 18: {
        /* A machine that answers, connected, chosen in the dropdown; the
         * workspace's machine at random */
        GtkWidget* dd = dropdown(app);
        if (dd == NULL) {
            g_string_append(s, "no dropdown for a machine");
            break;
        }
        GList* list = remote_machine_list(app);
        RemoteMachine* rm = NULL;
        guint at = 0, i = 1;
        for (GList* l = list; l != NULL && rm == NULL; l = l->next, i++) {
            RemoteMachine* m = l->data;
            if (m->is_connected && (g_strcmp0(m->host, "hgood") == 0 || g_strcmp0(m->host, "halpine") == 0)) {
                rm = m;
                at = i;
            }
        }
        if (rm == NULL) {
            rm = add_machine(app);
            g_free(rm->host);
            rm->host = g_strdup(gtk_side_pick(3) == 0 ? "hgood" : "halpine");
            if (gtk_side_pick(2)) rm->port = 22;
            set_connected(rm, TRUE);
            g_string_append_printf(s, "machine added %s %s port %d, ", rm->id, rm->host, rm->port);
            click(gtk_widget_get_prev_sibling(gtk_widget_get_last_child(header_bar(app)))); /* the dropdown knows it */
            wait_done(w);
            at = (guint)g_list_index(remote_machine_list(app), rm) + 1;
        }
        gint k = gtk_side_pick(4);
        GList* all = remote_machine_list(app);
        RemoteMachine* active = k < 2 ? NULL : k == 2 ? rm : g_list_nth_data(all, gtk_side_pick((gint)g_list_length(all)));
        g_free(app->current_remote_id);
        app->current_remote_id = active != NULL ? g_strdup(active->id) : NULL;
        g_string_append_printf(s, "active %s, ", active != NULL ? active->id : "-");
        g_string_append_printf(s, "choose %s (%u)", rm->id, at);
        gtk_drop_down_set_selected(GTK_DROP_DOWN(dropdown(app)), at);
        if (gtk_side_pick(2)) break;
        /* and Open in Terminal on one of its rows */
        wait_done(w);
        GtkWidget* lv = main_list(app);
        gint n = lv != NULL ? widget_dump_count(lv, GTK_TYPE_BUTTON) : 0;
        GPtrArray* terms = g_ptr_array_new();
        for (gint j = 0; j < n; j++) {
            GtkWidget* b = widget_dump_nth(lv, GTK_TYPE_BUTTON, j);
            if (g_strcmp0(gtk_button_get_label(GTK_BUTTON(b)), "Open in Terminal") == 0 && gtk_widget_get_visible(b) &&
                gtk_widget_get_sensitive(b)) {
                g_ptr_array_add(terms, b);
            }
        }
        g_string_append_printf(s, ", %u to open in a terminal", terms->len);
        if (terms->len > 0) {
            expect_log = remote_get_active_machine(app) == NULL;
            click(terms->pdata[gtk_side_pick((gint)terms->len)]);
        }
        g_ptr_array_unref(terms);
        break;
    }
    default:
        g_string_append(s, "idle");
        break;
    }
}

static void run(guint rounds) {
    setup_files();
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        g_setenv("LOOKINFILES_SSH_LIBSSH", gtk_side_pick(4) == 0 ? "1" : "0", TRUE);
        {
            /* no ssh program at times (with libssh: not needed) */
            gchar* on = g_build_filename(work, "bin", "ssh", NULL);
            gchar* off = g_build_filename(work, "ssh.off", NULL);
            if (gtk_side_pick(4) == 0) g_rename(on, off);
            else g_rename(off, on);
            g_free(on);
            g_free(off);
        }
        write_lsp_ini();
        set_base(app);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
        gint machines = gtk_side_pick(4);
        for (gint i = 0; i < machines; i++) add_machine(app);
        if (machines > 0 && gtk_side_pick(3) == 0) app->current_remote_id = g_strdup("m0");
        app->notebook = gtk_notebook_new();
        gtk_widget_set_hexpand(app->notebook, TRUE);
        gtk_widget_set_vexpand(app->notebook, TRUE);
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("preview"), NULL);
        git_page = NULL;
        if (gtk_side_pick(2)) {
            git_tab_init(app); /* the real Git tab */
            git_page = git_tab_page(app);
        }
        GtkWidget** slots[] = {&app->refs_page, &app->search_page, &app->help_page, &app->sysmon_page};
        static const gchar* const SLOT_NAMES[] = {"refs", "search", "help", "sysmon"};
        for (gsize i = 0; i < G_N_ELEMENTS(slots); i++) {
            if (gtk_side_pick(3) != 0) continue;
            *slots[i] = named_page(SLOT_NAMES[i]);
            gint n = gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook));
            gtk_notebook_insert_page(GTK_NOTEBOOK(app->notebook), *slots[i], NULL, gtk_side_pick(n + 1));
        }
        if (gtk_side_pick(2)) gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("last"), NULL);
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->viewer_box, TRUE);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        gtk_widget_set_visible(app->viewer_box, gtk_side_pick(4) != 0);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        w.entry = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), w.entry);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        app->term_scroll = gtk_scrolled_window_new();
        gtk_widget_set_size_request(app->term_scroll, 150, -1);
        gtk_widget_set_visible(app->term_scroll, gtk_side_pick(2));
        gtk_box_append(GTK_BOX(box), app->term_scroll);
        w.win = gtk_window_new();
        app->window = GTK_WINDOW(w.win);
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1400, 1000);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        terminal_init(app, app->term_scroll);
        app->num_workspaces = 1 + gtk_side_pick(3);
        for (gint i = 0; i < app->num_workspaces; i++) terminal_workspace_init(app, &app->workspaces[i]);
        app->current_ws = gtk_side_pick(app->num_workspaces);
        terminal_workspace_shown(app, &app->workspaces[app->current_ws]);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(28);
            /* more machines chosen and buttons clicked */
            if (what >= 20) what = what < 22 ? 6 : what < 26 ? 7 : 18;
            if (app->diagnostics_page == NULL && gtk_side_pick(2) == 0) what = 0; /* mostly open */
            g_string_truncate(events, 0);
            gint64 t0 = g_get_monotonic_time();
            step(&w, s, what);
            gint64 t1 = g_get_monotonic_time();
            wait_done(&w);
            if (g_getenv("DIFF_TIME") != NULL)
                g_print("TIME step %d: %.2f + %.2f s\n", what, (t1 - t0) / 1e6, (g_get_monotonic_time() - t1) / 1e6);
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_append_printf(s, "\nevents %s", events->str);
            g_string_replace(s, work, "<work>", 0);
            /* GTK's debug line, once per symbolic icon drawn: as many as the frames drawn */
            g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
            g_unlink(shell_log);
            g_unlink(ssh_log);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        for (gint k = 0; k < app->num_workspaces; k++) g_clear_object(&app->workspaces[k].diagnostics_page);
        if (app->diagnostics_page != NULL) {
            gtk_notebook_remove_page(GTK_NOTEBOOK(app->notebook),
                                     gtk_notebook_page_num(GTK_NOTEBOOK(app->notebook), app->diagnostics_page));
            app->diagnostics_page = NULL;
        }
        gtk_window_destroy(GTK_WINDOW(w.win));
        app->term_scroll = NULL;
        gtk_side_wait(NULL, 50);
        terminal_free(app);
        git_tab_cleanup(app);
        remote_free(app);
        app_events_free(app);
        g_free(app->current_remote_id);
        g_free(app->base_dir);
        /* app leaks: a check still running holds the page */
        g_unlink(shell_log);
        g_unlink(ssh_log);
    }
}

int main(int argc, char** argv) {
    /* lsp.ini changes by round: a config folder per side, before GLib reads it */
    if (g_getenv("DIFF_SIDE") != NULL && g_getenv("DIFF_DIR") != NULL) {
        gchar* name = g_strdup_printf("config%s", g_getenv("DIFF_SIDE"));
        gchar* config = g_build_filename(g_getenv("DIFF_DIR"), name, NULL);
        g_mkdir_with_parents(config, 0700);
        g_setenv("XDG_CONFIG_HOME", config, TRUE);
        g_free(config);
        g_free(name);
    }
    return gtk_side_main(argc, argv, "diagnostics_tab", run);
}

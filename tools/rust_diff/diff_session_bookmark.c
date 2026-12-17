/* Differential test of session_bookmark (tools/rust_difftest.sh
 * src/workspace/session_bookmark.c), on the frame of gtk_side.h; each side
 * its own HOME and configuration (bookmarks.xml and sessions/ the side's
 * own). bookmarks, bookmark_dialog, session_store and the dialogs are Rust
 * on both sides, session (C or Rust) the same code on both.
 *
 * Each round: a window with the dialogs' overlay, an AppData with 1 to 3
 * workspaces (or all 8), the current one random, base_dir and each
 * workspace's folder a real folder, an accented one, "/", a relative one,
 * empty or NULL; the bookmarks loaded or not (bookmarks.xml written empty,
 * with links, malformed or missing); the explorer view the files, notes
 * or machines one (the bookmarks view needs a tree). Random steps:
 * session_bookmark_save() for a random session_save_ws (out of range too);
 * session_bookmark_open() on a random session_open_target (a workspace
 * saved by a save step, one written by the harness whose folder exists or
 * is gone, garbage, a missing id, an invalid or NULL target), with all
 * workspaces in use (so that every open fails); the sessions/ folder
 * made a file (saving fails) or a folder again. A timeout answers each dialog: its widgets
 * dumped, a name typed or not (blank, white space with \v and \f,
 * accented), then OK, Cancel or dismissed. Compared after each step: the
 * dialogs seen (widget tree, entry text and focus), session_open_target,
 * bookmarks.xml, the files of sessions/ and their content, the messages
 * logged; the ids of saved workspaces (random), temporary file names and
 * the side's folders masked.
 * The success path of session_open_workspace() (a new workspace built in
 * the window) needs the whole window and is not reached: each open step
 * says all workspaces are in use.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "workspace/session_bookmark.h"
#include "core/app_events.h"
#include "explorer/bookmarks.h"
#include "widgets/dialog.h"
#include "workspace/session_store.h"
#include "gtk_side.h"

void c_session_bookmark_save(AppData* app);
void c_session_bookmark_open(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* home;
static GString* events;
static GtkWidget* win;
static gint answer; /* 0 OK, 1 Cancel, 2 dismissed */
static gint tries;
static GPtrArray* known; /* targets of saved workspaces seen in bookmarks.xml */

/* HOME as <home>, a saved workspace's id (16 hex digits) as <id> */
static gchar* masked(const gchar* text) {
    static GRegex* id;
    if (text == NULL) return g_strdup("(null)");
    if (id == NULL) id = g_regex_new("[0-9a-f]{16}", 0, 0, NULL);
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
    gchar* out = g_regex_replace_literal(id, s->str, -1, 0, "<id>", 0, NULL);
    g_string_free(s, TRUE);
    /* the side's folders (HOME-side0, XDG_CONFIG_HOME-side1...) and the
     * temporary file of g_file_set_contents() */
    static GRegex* side;
    static GRegex* tmp;
    if (side == NULL) side = g_regex_new("-side[01]", 0, 0, NULL);
    if (tmp == NULL) tmp = g_regex_new("\\.ini\\.[A-Za-z0-9]{6}", 0, 0, NULL);
    gchar* a = g_regex_replace_literal(side, out, -1, 0, "-side?", 0, NULL);
    gchar* b = g_regex_replace_literal(tmp, a, -1, 0, ".ini.<tmp>", 0, NULL);
    g_free(a);
    g_free(out);
    return b;
}

static GtkWidget* find_dialog(void) {
    GtkWidget* stack[64];
    gint n = 0;
    stack[n++] = gtk_window_get_child(GTK_WINDOW(win));
    GtkWidget* found = NULL;
    while (n > 0) {
        GtkWidget* w = stack[--n];
        if (w == NULL) continue;
        if (APP_IS_DIALOG(w)) found = w;
        for (GtkWidget* c = gtk_widget_get_last_child(w); c != NULL && n < 64; c = gtk_widget_get_prev_sibling(c)) {
            stack[n++] = c;
        }
    }
    return found;
}

static gboolean focus_in(GtkWidget* e) {
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(win));
    return f != NULL && (f == e || gtk_widget_is_ancestor(f, e));
}

static void dump_dialog(GtkWidget* dialog) {
    gchar* dump = widget_dump(dialog);
    gchar* m = masked(dump);
    g_string_append_printf(events, "\n[dialog\n%s", m);
    g_free(m);
    g_free(dump);
    gint n = widget_dump_count(dialog, GTK_TYPE_ENTRY);
    for (gint i = 0; i < n; i++) {
        GtkWidget* e = widget_dump_nth(dialog, GTK_TYPE_ENTRY, i);
        gchar* t = masked(gtk_editable_get_text(GTK_EDITABLE(e)));
        g_string_append_printf(events, "\nentry '%s' activates %d focus %d", t,
                               gtk_entry_get_activates_default(GTK_ENTRY(e)), focus_in(e));
        g_free(t);
    }
    gint nb = widget_dump_count(dialog, GTK_TYPE_BUTTON);
    for (gint i = 0; i < nb; i++) {
        GtkWidget* b = widget_dump_nth(dialog, GTK_TYPE_BUTTON, i);
        g_string_append_printf(events, "\nbutton %d suggested %d", i, gtk_widget_has_css_class(b, "suggested-action"));
    }
    g_string_append(events, "]");
}

static const gchar* const NAMES[] = {"", " ", "\t", "\v", "\f x \v", "  Work  ", "été", "a/b", "<b>x</b> & y",
                                     "Projects", "\n", " \f"};

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gint64 end = g_get_monotonic_time() + 40000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    dump_dialog(dialog);
    GtkWidget* e = widget_dump_nth(dialog, GTK_TYPE_ENTRY, 0);
    if (e != NULL && gtk_side_pick(3) != 0) {
        const gchar* t = GTK_SIDE_SOME(NAMES);
        g_string_append_printf(events, "\ntyped '%s'", t);
        gtk_editable_set_text(GTK_EDITABLE(e), t);
    }
    tries++;
    gint a = tries > 3 ? 1 : answer;
    g_string_append_printf(events, "\nanswer %d", a);
    if (a == 0 && e != NULL && gtk_side_pick(3) == 0) {
        g_string_append(events, " (activate)");
        g_signal_emit_by_name(e, "activate");
    } else if (a == 0) {
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
    } else if (a == 1) {
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    } else {
        app_dialog_dismiss_top(GTK_WINDOW(win));
    }
    return G_SOURCE_CONTINUE;
}

static gchar* config_path(const gchar* name) {
    return g_build_filename(g_get_user_config_dir(), "lookinfiles", name, NULL);
}

static gchar* folder_choice(void) {
    switch (gtk_side_pick(8)) {
    case 0: return NULL;
    case 1: return g_strdup("");
    case 2: return g_strdup("/");
    case 3: return g_strdup("rel/dir");
    case 4: return g_build_filename(home, "été", NULL);
    case 5: return g_build_filename(home, "gone", NULL);
    case 6: return g_strdup(home);
    default: return g_build_filename(home, "w", "sub", NULL);
    }
}

/* The targets of the saved workspaces in bookmarks.xml, kept for open steps */
static void collect_targets(const gchar* xml) {
    const gchar* p = xml;
    while (p != NULL && (p = strstr(p, SESSION_TARGET_PREFIX)) != NULL) {
        gsize n = strlen(SESSION_TARGET_PREFIX);
        while (g_ascii_isxdigit(p[n])) n++;
        gchar* t = g_strndup(p, n);
        gboolean have = FALSE;
        for (guint i = 0; i < known->len; i++) have |= g_strcmp0(known->pdata[i], t) == 0;
        if (have) g_free(t);
        else g_ptr_array_add(known, t);
        p += n;
    }
}

static void dump_files(GString* r) {
    gchar* bm = config_path("bookmarks.xml");
    gchar* text = NULL;
    if (g_file_get_contents(bm, &text, NULL, NULL)) {
        collect_targets(text);
        gchar* m = masked(text);
        g_string_append_printf(r, "\nbookmarks.xml:\n%s", m);
        g_free(m);
    } else {
        g_string_append(r, "\nno bookmarks.xml");
    }
    g_free(text);
    g_free(bm);
    gchar* dir = config_path("sessions");
    GDir* d = g_dir_open(dir, 0, NULL);
    GPtrArray* lines = g_ptr_array_new_with_free_func(g_free);
    if (d != NULL) {
        const gchar* name;
        while ((name = g_dir_read_name(d)) != NULL) {
            gchar* path = g_build_filename(dir, name, NULL);
            gchar* content = NULL;
            g_file_get_contents(path, &content, NULL, NULL);
            gchar* line = g_strdup_printf("%s:\n%s", name, content != NULL ? content : "(unreadable)");
            g_ptr_array_add(lines, masked(line));
            g_free(line);
            g_free(content);
            g_free(path);
        }
        g_dir_close(d);
    } else {
        g_string_append_printf(r, "\nsessions is a folder %d", g_file_test(dir, G_FILE_TEST_IS_DIR));
    }
    g_ptr_array_sort_values(lines, (GCompareFunc)g_strcmp0); /* random ids: masked, then sorted */
    for (guint i = 0; i < lines->len; i++) g_string_append_printf(r, "\n%s", (gchar*)lines->pdata[i]);
    g_ptr_array_unref(lines);
    g_free(dir);
}

static const gchar* const BOOKMARK_FILES[] = {
    "<?xml version=\"1.0\"?>\n<bookmarks version=\"2\">\n</bookmarks>\n",
    "<?xml version=\"1.0\"?>\n<bookmarks version=\"2\">\n  <folder name=\"Work\" expanded=\"true\">\n"
    "    <link name=\"Docs\" target=\"/tmp\"/>\n  </folder>\n  <link name=\"Home\" target=\"~\"/>\n</bookmarks>\n",
    "<bookmarks version=\"2\"><link name=\"x\" target=\"/tmp\"",
};

/* A saved workspace written by the harness: its folder exists or is gone,
 * or garbage; returns its target */
static gchar* write_saved(void) {
    gchar* dir = config_path("sessions");
    g_mkdir_with_parents(dir, 0700);
    g_free(dir);
    static const gchar* const IDS[] = {"00aa", "00bb", "00cc"};
    gint k = gtk_side_pick(3);
    gchar* path = session_snapshot_path(IDS[k]);
    if (k == 2) {
        g_file_set_contents(path, "garbage [[[\n", -1, NULL);
    } else {
        Session* s = session_new();
        gchar* folder = k == 0 ? g_build_filename(home, "w", NULL) : g_build_filename(home, "gone", NULL);
        session_add_workspace(s, folder, NULL, NULL, FALSE, 0, NULL);
        session_save(s, path, NULL);
        session_free(s);
        g_free(folder);
    }
    g_free(path);
    return session_target_make(IDS[k]);
}

static gchar* open_target(void) {
    switch (gtk_side_pick(7)) {
    case 0: return NULL;
    case 1: return g_strdup("lookinfiles-session://ZZ");
    case 2: return g_strdup("/tmp/x");
    case 3: return g_strdup("lookinfiles-session://0123456789abcdef"); /* missing */
    case 4:
    case 5:
        if (known->len > 0) return g_strdup(known->pdata[gtk_side_pick((gint)known->len)]);
        return write_saved();
    default: return write_saved();
    }
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    events = g_string_new(NULL);
    known = g_ptr_array_new_with_free_func(g_free);
    gchar* w = g_build_filename(home, "w", "sub", NULL);
    g_mkdir_with_parents(w, 0700);
    g_free(w);
    gchar* acc = g_build_filename(home, "été", NULL);
    g_mkdir_with_parents(acc, 0700);
    g_free(acc);
    if (g_chdir(home) != 0) g_error("cannot enter HOME");
    gchar* cfg = config_path("");
    g_mkdir_with_parents(cfg, 0700);
    g_free(cfg);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 700, 600);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(gtk_label_new("x")));
        gtk_window_present(GTK_WINDOW(win));
        app->window = GTK_WINDOW(win);
        app->num_workspaces = gtk_side_pick(6) == 0 ? MAX_VIRTUAL_LAYOUTS : 1 + gtk_side_pick(3);
        app->current_ws = gtk_side_pick(app->num_workspaces);
        static const gint VIEWS[] = {SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_NOTES, SIDEBAR_VIEW_REMOTE};
        app->sidebar_view = VIEWS[gtk_side_pick(3)];
        GString* r0 = g_string_new(NULL);
        g_string_append_printf(r0, "round %u: %d workspaces, current %d, view %d", round, app->num_workspaces,
                               app->current_ws, app->sidebar_view);
        for (gint i = 0; i < app->num_workspaces; i++) {
            app->workspaces[i].base_dir = folder_choice();
            app->workspaces[i].show_hidden = gtk_side_pick(2);
            app->workspaces[i].sort_mode = gtk_side_pick(3);
            gchar* m = masked(app->workspaces[i].base_dir);
            g_string_append_printf(r0, "\nws %d '%s'", i, m);
            g_free(m);
        }
        app->base_dir = gtk_side_pick(4) == 0 ? folder_choice() : g_strdup(app->workspaces[app->current_ws].base_dir);
        gchar* mb = masked(app->base_dir);
        g_string_append_printf(r0, "\nbase_dir '%s'", mb);
        g_free(mb);
        gchar* bm = config_path("bookmarks.xml");
        gint bf = gtk_side_pick(5);
        if (bf < 3) g_file_set_contents(bm, BOOKMARK_FILES[bf], -1, NULL);
        else if (bf == 3) g_unlink(bm);
        g_free(bm);
        gboolean loaded = gtk_side_pick(5) != 0;
        if (loaded) bookmarks_init(app);
        g_string_append_printf(r0, "\nbookmarks file %d loaded %d", bf, loaded);
        gtk_side_set_state(NULL, NULL);
        gtk_side_wait(win, 50);
        gtk_side_record("round", r0->str);
        g_string_free(r0, TRUE);
        gint steps = 2 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            GString* r = g_string_new(NULL);
            gint what = gtk_side_pick(6);
            g_string_append_printf(r, "round %u step %d:", round, what);
            g_string_truncate(events, 0);
            answer = gtk_side_pick(3) == 0 ? gtk_side_pick(3) : 0;
            tries = 0;
            if (what <= 2) {
                app->session_save_ws = gtk_side_pick(8) == 0 ? gtk_side_pick(12) - 2 : gtk_side_pick(app->num_workspaces);
                g_string_append_printf(r, " save ws %d", app->session_save_ws);
                guint id = g_timeout_add(10, drive, NULL);
                CALL(session_bookmark_save)(app);
                g_source_remove(id);
            } else if (what <= 4) {
                gchar* t = open_target();
                gchar* m = masked(t);
                g_string_append_printf(r, " open '%s'", m);
                g_free(m);
                app->session_open_target = t;
                gint n = app->num_workspaces;
                app->num_workspaces = MAX_VIRTUAL_LAYOUTS; /* never a new workspace: every open fails */
                guint id = g_timeout_add(10, drive, NULL);
                CALL(session_bookmark_open)(app);
                g_source_remove(id);
                app->num_workspaces = n;
                g_string_append_printf(r, " target after %s", app->session_open_target == NULL ? "NULL" : "kept");
            } else {
                gchar* dir = config_path("sessions");
                if (gtk_side_pick(2) == 0) {
                    gchar* argv[] = {"rm", "-rf", dir, NULL};
                    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
                    g_file_set_contents(dir, "not a folder", -1, NULL);
                    g_string_append(r, " sessions made a file");
                } else {
                    g_unlink(dir);
                    g_mkdir_with_parents(dir, 0700);
                    g_string_append(r, " sessions made a folder");
                }
                g_free(dir);
            }
            gtk_side_wait(win, 20);
            g_string_append(r, events->str);
            dump_files(r);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
        gtk_window_destroy(GTK_WINDOW(win));
        win = NULL;
        bookmarks_free(app);
        for (gint i = 0; i < MAX_VIRTUAL_LAYOUTS; i++) g_free(app->workspaces[i].base_dir);
        g_free(app->base_dir);
        g_free(app->session_open_target);
        app_events_free(app);
        g_free(app);
        gtk_side_wait(NULL, 0);
    }
}

int main(int argc, char** argv) {
    /* Each side its own HOME, data and configuration (both sides run at
     * once), emptied at its start */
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
    return gtk_side_main(argc, argv, "session_bookmark", run);
}

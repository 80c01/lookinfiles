/* Differential test of ipynb_save (tools/rust_difftest.sh
 * src/jupyter/ipynb_save.c, with EXTRA_CFLAGS of the renames below and the
 * --wrap= of EXTRA_LDFLAGS), on the frame of gtk_side.h and ipynb_side.h.
 *
 * The functions of the other files are wrapped: ipynb_tab_set_status()
 * logs its text, ipynb_tab_find() answers another tab for a file named
 * "Open*", ipynb_tab_of() the page's tab, editor_page_set_file() logs;
 * remote_path_parse() takes "srv:<path>" (under the side's remote folder;
 * "srv:!" out of it) and remote_path_display() writes such paths back. Each
 * round: a tab over one of the notebooks of ipynb_side.h, its folder the
 * side's own (a file "Exists.ipynb" and a folder "Dir.ipynb" in it), its
 * path NULL or a file there (or in a folder that does not exist: saves
 * fail). Random steps: mark_changed() then a wait shorter or longer than
 * the save delay (a save pending fires before the next other step),
 * save_now() (closed at times), save_as() and save_may_close() and
 * confirm_quit() with their dialogs answered from the loop
 * app_dialog_run() runs (a name typed: empty, blanks, plain, long,
 * with .IPYNB, absolute, relative to a folder, ~/, a remote one, outside
 * the remote folder, open in another tab, the folder, the file that
 * exists; then Save, Cancel or Escape; Replace or Cancel; Save…, Close
 * Without Saving or Cancel; may_close on a notebook never saved and
 * changed at times), the path or dirty flag changed. Compared after
 * each step: each dialog shown (its tree, the entry's text), the answers,
 * the result, the calls logged, the tab's fields (label, tooltip), the
 * files written read back, the save timer pending; every message logged.
 * Paths are written with $DIR and $HOME for the side's folders, $SIDE for
 * their name.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "ipynb_side.h"
#include "core/app_types.h"
#include "jupyter/ipynb_tab.h"
#include "widgets/dialog.h"

#include <glib/gstdio.h>

void c_ipynb_tab_save_now(IpynbTab* t);
void c_ipynb_tab_mark_changed(IpynbTab* t);
gboolean c_ipynb_save_as(IpynbTab* t);
gboolean c_ipynb_save_may_close(IpynbTab* t);
gboolean c_ipynb_tab_confirm_quit(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* side_dir;  /* the side's folder */
static gchar* side_home; /* the side's folder under HOME */
static IpynbTab* other;  /* the tab "Open*" files are open in */
static IpynbTab* current;
static GtkWidget* win;
static GString* events;

/* text with the side's folders as $DIR and $HOME, the random suffix of a
 * temporary file as <tmp> (caller frees) */
static gchar* masked(const gchar* text) {
    static GRegex* tmp;
    if (tmp == NULL) tmp = g_regex_new("(\\.(ipynb|IPYNB))\\.[A-Za-z0-9]{6}", 0, 0, NULL);
    if (text == NULL) return g_strdup("(null)");
    gchar** a = g_strsplit(text, side_dir, -1);
    gchar* b = g_strjoinv("$DIR", a);
    g_strfreev(a);
    a = g_strsplit(b, side_home, -1);
    g_free(b);
    b = g_strjoinv("$HOME", a);
    g_strfreev(a);
    gchar* c = g_regex_replace(tmp, b, -1, 0, "\\1.<tmp>", 0, NULL);
    g_free(b);
    gchar* side = g_strdup_printf("save%d", gtk_side_me); /* the folder's name */
    a = g_strsplit(c, side, -1);
    g_free(c);
    g_free(side);
    c = g_strjoinv("$SIDE", a);
    g_strfreev(a);
    return c;
}

void __wrap_ipynb_tab_set_status(IpynbTab* t, const gchar* text, gboolean error) {
    gchar* m = masked(text);
    IPYNB_LOG("status(%s, %d, %s) ", t == current ? "t" : "other", error, m);
    g_free(m);
}

IpynbTab* __wrap_ipynb_tab_find(AppData* app, const gchar* path) {
    (void)app;
    gchar* base = g_path_get_basename(path);
    IpynbTab* found = g_str_has_prefix(base, "Open") ? other : g_str_has_prefix(base, "Self") ? current : NULL;
    g_free(base);
    return found;
}

IpynbTab* __wrap_ipynb_tab_of(GtkWidget* root) {
    return root == current->root ? current : NULL;
}

void __wrap_editor_page_set_file(GtkWidget* page, const gchar* path) {
    gchar* m = masked(path);
    IPYNB_LOG("page_set_file(%s, %s) ", page == current->root ? "root" : "?", m);
    g_free(m);
}

gboolean __wrap_remote_path_parse(AppData* app, const gchar* text, gchar** out_local) {
    (void)app;
    *out_local = NULL;
    if (!g_str_has_prefix(text, "srv:")) return FALSE;
    if (text[4] != '!') *out_local = g_build_filename(side_dir, "remote", text + 4, NULL);
    return TRUE;
}

gchar* __wrap_remote_path_display(AppData* app, const gchar* path) {
    (void)app;
    gchar* remote = g_build_filename(side_dir, "remote", NULL);
    gchar* shown = g_str_has_prefix(path, remote) ? g_strconcat("srv:", path + strlen(remote), NULL) : g_strdup(path);
    g_free(remote);
    return shown;
}

static const gchar* const NAMES[] = {"", "   ", "Fresh", "Upper.IPYNB", "Exists", "Exists.ipynb", "Dir.ipynb",
                                     "OpenElse", "Self", "sub/Deep", "nowhere/x", "srv:/Far", "srv:!", "~/H",
                                     "  Spaced  ", "Élan", "Self", "Self",
                                     "A notebook whose name is longer than the tab shows"};

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The top dialog shown (the last one) */
static GtkWidget* top_dialog(void) {
    GtkWidget* found = NULL;
    GtkWidget* overlay = gtk_window_get_child(GTK_WINDOW(win));
    for (GtkWidget* c = gtk_widget_get_first_child(overlay); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* d = find_type(c, APP_TYPE_DIALOG);
        if (d != NULL) found = d;
    }
    return found;
}

static gint dialogs_left; /* answered before every dialog is cancelled (no endless loop) */

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = top_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gchar* dump = ipynb_side_dump(dialog);
    gchar* m = masked(dump);
    g_string_append_printf(events, "[dialog\n%s", m);
    g_free(m);
    g_free(dump);
    GtkWidget* entry = find_type(dialog, GTK_TYPE_ENTRY);
    if (entry != NULL) {
        m = masked(gtk_editable_get_text(GTK_EDITABLE(entry)));
        g_string_append_printf(events, " entry '%s'", m);
        g_free(m);
        if (gtk_side_pick(5) != 0) {
            const gchar* name = gtk_side_some(NAMES, G_N_ELEMENTS(NAMES));
            gchar* typed = g_str_has_prefix(name, "~/") ? g_strdup_printf("~/save%d/%s", gtk_side_me, name + 2)
                           : g_str_has_prefix(name, "Self") || gtk_side_pick(3) != 0 ? g_strdup(name)
                                                                                     : g_build_filename(side_dir, name, NULL);
            gtk_editable_set_text(GTK_EDITABLE(entry), typed);
            m = masked(typed);
            g_string_append_printf(events, " typed '%s'", m);
            g_free(m);
            g_free(typed);
        }
    }
    gint answer = --dialogs_left <= 0 ? 1 : gtk_side_pick(6);
    g_string_append_printf(events, " answer %d]", answer);
    switch (answer) {
    case 0:
    case 1:
        app_dialog_response(APP_DIALOG(dialog), answer == 0 ? APP_RESPONSE_OK : APP_RESPONSE_CANCEL);
        break;
    case 2:
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_NO);
        break;
    case 3:
        app_dialog_dismiss_top(GTK_WINDOW(win));
        break;
    default:
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
        break;
    }
    return G_SOURCE_CONTINUE;
}

static void file_state(GString* s, const gchar* name) {
    gchar* path = g_build_filename(side_dir, name, NULL);
    gchar* text = NULL;
    if (g_file_get_contents(path, &text, NULL, NULL)) {
        IpynbDoc* doc = ipynb_doc_parse(text, strlen(text), NULL);
        g_string_append_printf(s, "file %s: %zu bytes parsed %d\n", name, strlen(text), doc != NULL);
        if (doc != NULL) ipynb_doc_free(doc);
        g_free(text);
        g_unlink(path);
    }
    g_free(path);
}

static void state(IpynbTab* t, GString* s) {
    gchar* m = masked(gtk_side_log->str);
    g_string_assign(gtk_side_log, m);
    g_free(m);
    m = masked(events->str);
    g_string_append_printf(s, "events %s\n", m);
    g_free(m);
    g_string_truncate(events, 0);
    m = masked(ipynb_calls->str);
    g_string_append_printf(s, "calls: %s\n", m);
    g_free(m);
    g_string_truncate(ipynb_calls, 0);
    GString* tab = g_string_new(NULL);
    ipynb_side_tab_state(t, tab);
    m = masked(tab->str);
    g_string_append(s, m);
    g_free(m);
    g_string_free(tab, TRUE);
    m = masked(t->dir);
    gchar* tip = masked(gtk_widget_get_tooltip_text(t->tab_label));
    gchar* label = masked(gtk_label_get_text(GTK_LABEL(t->label_text)));
    g_string_append_printf(s, "dir %s label %s width %d tip %s save pending %d\n", m, label,
                           gtk_label_get_width_chars(GTK_LABEL(t->label_text)), tip, t->save_source != 0);
    g_free(label);
    g_free(m);
    g_free(tip);
    static const gchar* const FILES[] = {"Test.ipynb", "Fresh.ipynb", "Upper.IPYNB", "Exists.ipynb", "Self.ipynb",
                                         "sub/Deep.ipynb", "remote/Far.ipynb", "Spaced.ipynb", "Élan.ipynb"};
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) file_state(s, FILES[i]);
    gchar* home = g_build_filename(side_home, "H.ipynb", NULL);
    if (g_file_test(home, G_FILE_TEST_EXISTS)) {
        g_string_append(s, "file ~/H.ipynb\n");
        g_unlink(home);
    }
    g_free(home);
}

/* A call with its dialogs driven */
static guint drive_start(void) {
    dialogs_left = 1 + gtk_side_pick(5);
    return g_timeout_add(5, drive, NULL);
}

static void drive_stop(guint id) {
    GSource* left = g_main_context_find_source_by_id(NULL, id);
    if (left != NULL) g_source_destroy(left);
}

static void run(guint rounds) {
    ipynb_calls = g_string_new(NULL);
    events = g_string_new(NULL);
    side_dir = g_strdup_printf("%s/save%d", gtk_side_dir, gtk_side_me);
    side_home = g_strdup_printf("%s/save%d", g_get_home_dir(), gtk_side_me);
    for (guint round = 0; round < rounds; round++) {
        gtk_side_remove_tree(side_dir);
        gtk_side_remove_tree(side_home);
        g_mkdir_with_parents(side_dir, 0700);
        g_mkdir_with_parents(side_home, 0700);
        gchar* p = g_build_filename(side_dir, "Dir.ipynb", NULL);
        g_mkdir(p, 0700);
        g_free(p);
        p = g_build_filename(side_dir, "sub", NULL);
        g_mkdir(p, 0700);
        g_free(p);
        p = g_build_filename(side_dir, "remote", NULL);
        g_mkdir(p, 0700);
        g_free(p);

        GtkWidget* tab_win;
        IpynbTab* t = ipynb_side_tab(&tab_win, (guint)gtk_side_pick(4));
        current = t;
        other = g_new0(IpynbTab, 1);
        /* The dialogs: on a window of their own with the overlay */
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 700, 500);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(gtk_label_new("explorer")));
        gtk_window_present(GTK_WINDOW(win));
        t->app->window = GTK_WINDOW(win);
        t->app->ipynb_pages = g_ptr_array_new();
        g_ptr_array_add(t->app->ipynb_pages, t->root);
        g_free(t->dir);
        t->dir = g_strdup(side_dir);
        gint where = gtk_side_pick(3);
        if (where > 0) t->path = g_build_filename(side_dir, where == 1 ? "Test.ipynb" : "missing/Test.ipynb", NULL);
        gtk_side_wait(win, 40);
        GString* s = g_string_new(NULL);
        gint steps = 3 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            p = g_build_filename(side_dir, "Exists.ipynb", NULL);
            g_file_set_contents(p, "{}", -1, NULL);
            g_free(p);
            gint what = gtk_side_pick(12);
            g_string_append_printf(s, "step %d: ", what);
            /* A save pending from a short wait: it fires first (not in the
             * middle of a step, whose length varies) */
            if (what > 1 && t->save_source != 0) {
                gtk_side_wait(win, 900);
                g_string_append(s, "(saved first) ");
            }
            switch (what) {
            case 0:
            case 1: {
                gint wait = gtk_side_pick(2) ? 200 : 1400;
                g_string_append_printf(s, "mark_changed wait %d", wait);
                CALL(ipynb_tab_mark_changed)(t);
                gtk_side_wait(win, wait);
                break;
            }
            case 2:
                t->closed = gtk_side_pick(5) == 0;
                g_string_append_printf(s, "save_now closed %d", t->closed);
                CALL(ipynb_tab_save_now)(t);
                t->closed = FALSE;
                break;
            case 3:
            case 4:
            case 5: {
                t->closed = gtk_side_pick(10) == 0;
                guint id = drive_start();
                gboolean r = CALL(ipynb_save_as)(gtk_side_pick(15) == 0 ? NULL : t);
                drive_stop(id);
                g_string_append_printf(s, "save_as -> %d", r);
                t->closed = FALSE;
                break;
            }
            case 6:
            case 7: {
                if (gtk_side_pick(2)) { /* never saved, changed: asked */
                    t->dirty = TRUE;
                    g_clear_pointer(&t->path, g_free);
                }
                guint id = drive_start();
                gboolean r = CALL(ipynb_save_may_close)(t);
                drive_stop(id);
                g_string_append_printf(s, "may_close -> %d", r);
                break;
            }
            case 8: {
                guint id = drive_start();
                gboolean r = CALL(ipynb_tab_confirm_quit)(gtk_side_pick(6) == 0 ? NULL : t->app);
                drive_stop(id);
                g_string_append_printf(s, "confirm_quit -> %d", r);
                break;
            }
            case 9:
                t->dirty = gtk_side_pick(3) != 0;
                g_string_append_printf(s, "dirty %d", t->dirty);
                break;
            case 10: {
                g_clear_pointer(&t->path, g_free);
                gint k = gtk_side_pick(3);
                if (k > 0) t->path = g_build_filename(side_dir, k == 1 ? "Test.ipynb" : "missing/Test.ipynb", NULL);
                g_string_append_printf(s, "path %d", k);
                break;
            }
            default:
                g_string_append(s, "wait");
                gtk_side_wait(win, 100);
                break;
            }
            gtk_side_wait(win, 30);
            g_string_append_c(s, '\n');
            state(t, s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        if (t->save_source != 0) g_source_remove(t->save_source);
        t->save_source = 0;
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_window_destroy(GTK_WINDOW(tab_win));
        gtk_side_wait(NULL, 30);
        g_ptr_array_unref(t->app->ipynb_pages);
        t->app->ipynb_pages = NULL;
        ipynb_side_tab_free(t);
        g_free(other);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "ipynb_save", run);
}

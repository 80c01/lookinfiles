/* Differential test of folder_suggest (tools/rust_difftest.sh
 * src/explorer/folder_suggest.c), on the frame of gtk_side.h (each side its
 * own HOME and configuration: recent.ini). path_suggest and nav_history are
 * Rust on both sides: only the extra suggestions (the recent folders)
 * differ between the old C and the Rust.
 *
 * Each side attaches to an entry with the focus in a window of its own. Each
 * round: 0 to 8 folders made recent (nav_history_folder_changed: folders
 * below HOME with names that start alike, out of HOME, HOME itself, names
 * to sort by collation, some again; some made on disk, so that the
 * subfolders listed meet them); then texts set in the field (paths
 * with '~', absolute, below HOME and not, names, fuzzy queries, nothing).
 * Compared after each step, once still: the suggestions shown, is_open()
 * (also on NULL and on an entry without suggestions); the side's HOME
 * masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "explorer/folder_suggest.h"
#include "explorer/nav_history.h"
#include "gtk_side.h"

void c_folder_suggest_attach(GtkWidget* entry, AppData* app);
gboolean c_folder_suggest_is_open(GtkWidget* entry);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* GTK's debug messages of its rendering (a symbolic icon drawn with a mask)
 * come at the frames' own times: left out of what is compared */
static void drop_debug_log(void) {
    static GRegex* debug;
    if (debug == NULL) debug = g_regex_new("\\[log 128 [^\\]]*\\]", 0, 0, NULL);
    gchar* kept = g_regex_replace_literal(debug, gtk_side_log->str, -1, 0, "", 0, NULL);
    g_string_assign(gtk_side_log, kept);
    g_free(kept);
}

static void record(const gchar* label, const gchar* state) {
    drop_debug_log();
    gtk_side_record(label, state);
}

static const gchar* const NAMES[] = {"proj", "proj/a", "projects", "Pro", "pr", "été", "ete", "a b", "x/proj",
                                     "x/y/z", "Zed", "zed", "b", "pa/pb", "proj/a/b"};
static const gchar* const TEXTS[] = {"~", "~/", "~/p", "~/pr", "~/proj", "~/proj/", "~/proj/a", "~/x", "~/x/",
                                     "~/é", "~/Z", "~p", "/", "/nowhere", "/nowhere/p", "p", "proj", "",
                                     "pa", "pj", "é", "zz", "a b", "z", "x/p", "~/a b", "~/zz"};
static gchar* home;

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

static GtkWidget* find_list(GtkWidget* w) {
    if (GTK_IS_LIST_VIEW(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_list(c);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* entry;

static gchar* state(gpointer data) {
    (void)data;
    GString* r = g_string_new(NULL);
    g_string_append_printf(r, "open %d:", CALL(folder_suggest_is_open)(entry));
    GtkWidget* list = find_list(entry);
    GListModel* model = NULL;
    if (list != NULL) {
        GtkSelectionModel* sel = gtk_list_view_get_model(GTK_LIST_VIEW(list));
        if (GTK_IS_SINGLE_SELECTION(sel)) model = gtk_single_selection_get_model(GTK_SINGLE_SELECTION(sel));
    }
    for (guint i = 0; model != NULL && i < g_list_model_get_n_items(model); i++) {
        GtkStringObject* o = g_list_model_get_item(model, i);
        gchar* m = masked(gtk_string_object_get_string(o));
        g_string_append_printf(r, " [%s]", m);
        g_free(m);
        g_object_unref(o);
    }
    return g_string_free(r, FALSE);
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    AppData* app = g_new0(AppData, 1);
    app->num_workspaces = 1;
    GtkWidget* win = gtk_window_new();
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    entry = gtk_entry_new();
    GtkWidget* plain = gtk_entry_new();
    gtk_box_append(GTK_BOX(box), entry);
    gtk_box_append(GTK_BOX(box), plain);
    gtk_window_set_child(GTK_WINDOW(win), box);
    gtk_window_set_default_size(GTK_WINDOW(win), 400, 600);
    CALL(folder_suggest_attach)(entry, app);
    gtk_window_present(GTK_WINDOW(win));
    gtk_side_set_state(state, NULL);
    gtk_side_wait(win, 100);
    gchar* last = g_build_filename(home, "start", NULL);
    for (guint round = 0; round < rounds; round++) {
        gint n = gtk_side_pick(9);
        GString* r = g_string_new("recent:");
        for (gint i = 0; i < n; i++) {
            gint k = gtk_side_pick(20);
            gchar* dir = k == 0   ? g_strdup(home)
                         : k == 1 ? g_build_filename("/nowhere", GTK_SIDE_SOME(NAMES), NULL)
                                  : g_build_filename(home, GTK_SIDE_SOME(NAMES), NULL);
            gchar* m = masked(dir);
            g_string_append_printf(r, " %s", m);
            g_free(m);
            if (gtk_side_pick(2) == 0 && k != 1) g_mkdir_with_parents(dir, 0700);
            nav_history_folder_changed(app, last, dir, NULL);
            g_free(last);
            last = dir;
        }
        record("recent", r->str);
        g_string_free(r, TRUE);
        gint steps = 1 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            const gchar* text = GTK_SIDE_SOME(TEXTS);
            gchar* t = g_strdup(text);
            if (gtk_side_pick(6) == 0 && text[0] == '~') {
                g_free(t);
                t = g_strconcat(home, text + 1, NULL);
            }
            gtk_widget_grab_focus(entry);
            gtk_editable_set_text(GTK_EDITABLE(entry), t);
            gtk_side_settle(win);
            gchar* st = state(NULL);
            gchar* m = masked(t);
            gchar* label = g_strdup_printf("text %s", m);
            record(label, st);
            g_free(label);
            g_free(m);
            g_free(st);
            g_free(t);
        }
        gchar* other = g_strdup_printf("null %d plain %d", CALL(folder_suggest_is_open)(NULL),
                                       CALL(folder_suggest_is_open)(plain));
        record("others", other);
        g_free(other);
    }
    g_free(last);
}

int main(int argc, char** argv) {
    /* Each side its own HOME and configuration (recent.ini; both sides run
     * at once), set before GLib reads them */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_CONFIG_HOME"};
    for (guint i = 0; side != NULL && i < G_N_ELEMENTS(VARS); i++) {
        const gchar* dir = g_getenv(VARS[i]) != NULL ? g_getenv(VARS[i]) : g_getenv("HOME");
        gchar* own = g_strdup_printf("%s/%s-side%s", dir, VARS[i], side);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "folder_suggest", run);
}

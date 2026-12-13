/* Differential test of diff_tab (tools/rust_difftest.sh
 * src/preview/diff_tab.c), on the frame of gtk_side.h.
 *
 * Each side has a folder of its own (its path masked as D in the records):
 * two text files rewritten with random lines each round, a Latin-1 file, a
 * binary, a file over 4 MiB, two files three hunks apart, a folder, a missing path, and a Git
 * repository (git CLI) with committed files, a changed one, an untracked
 * one. The editor's open hook makes a stand-in editor tab per file opened
 * (a buffer of 300 lines: the line the Diff tab asks for is its cursor).
 *
 * Each round: a window with the preview panel (viewer_box, app->notebook
 * with a fixed page), an editor panel (editor_box holding an editor
 * notebook with a fixed page; shown or hidden), an entry, two workspaces,
 * the global mode Notepad, Vim or Emacs. Steps: diff_tab_open_files()
 * (pairs of those paths, NULL too), diff_tab_open_head() (in and outside
 * the repository, with a buffer text or not), diff_tab_open_texts()
 * (titles, labels, paths, texts and language hints, NULL too),
 * diff_tab_select_for_compare() (NULL, "", paths; with the app or not) and
 * diff_tab_selected_for_compare(), diff_tab_close_shown(), diff_tab_free();
 * on a random tab: its buttons (previous / next hunk, Split, Unified, Swap,
 * Refresh, Edit), keys handed to its key controller (]c, [c, Alt+Down/Up,
 * Alt+n/p, F5, Return, Ctrl+Tab, F6, Ctrl+W, C-x, prefixes, letters, with
 * modifiers; its answer recorded) or typed through XTest, the focus moved
 * (left, right, unified view, the entry outside), the cursor put on a
 * random line of a view (at times its mode shown, the view focused and
 * Return), a double click on a view, a middle click on its
 * tab, its tab's menu (Close Tab or dismissed), a view scrolled (its page
 * shown first; the other follows); a walk through its hunks (next or
 * previous, up to 6 times), at times in a mode shown, by buttons or ]c / [c,
 * at times F5, and Return after it (on its page or on files / texts of three
 * hunks opened first); a view scrolled or the workspace hidden, at times
 * with such tabs opened first; a file rewritten on disk; another page shown; the editor panel
 * shown or hidden; the workspace hidden, shown again or removed.
 * Compared after each step (each comparison waited for, up to 5 s): the
 * step with its keys' answers (handled or not), both
 * notebooks' pages (a Diff tab: its widget tree, its tab label's tree,
 * reorderable / detachable, the split, unified buffers in runs of tags,
 * their cursor lines and language, the two split views in sync: up and
 * down, across after a scroll step), the current
 * pages, the focus, the editor panel's visibility, app->diff_pages and
 * each workspace's kept pages, the file selected for compare, the stand-in
 * editor tabs and their cursor lines, the events (notices, focus next /
 * previous panel, layout), messages.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/diff_tab.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "gtk_side.h"
#include "text_dump.h"
#include <math.h>
#ifdef HAVE_GSV
#include <gtksourceview/gtksource.h>
#endif

void c_diff_tab_open_files(AppData* app, const gchar* left_path, const gchar* right_path);
void c_diff_tab_open_head(AppData* app, const gchar* path, const gchar* right_text);
void c_diff_tab_open_texts(AppData* app, const gchar* title, const gchar* left_label, const gchar* left_path,
                           const gchar* left_text, const gchar* right_label, const gchar* right_path,
                           const gchar* right_text, const gchar* lang_hint);
void c_diff_tab_select_for_compare(AppData* app, const gchar* path);
const gchar* c_diff_tab_selected_for_compare(AppData* app);
gboolean c_diff_tab_close_shown(AppData* app);
void c_diff_tab_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_diff_tab_workspace_shown(AppData* app, VirtualLayout* ws);
void c_diff_tab_workspace_removed(AppData* app, VirtualLayout* ws);
void c_diff_tab_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gchar* dir; /* the side's folder */

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* nb2;   /* the editor notebook */
    GtkWidget* other; /* an entry outside the tabs */
} World;

static void on_layout(AppData* app) { (void)app; g_string_append(events, "layout\n"); }
static void on_chrome(AppData* app) { (void)app; g_string_append(events, "chrome\n"); }
static void on_next(AppData* app) { (void)app; g_string_append(events, "next panel\n"); }
static void on_prev(AppData* app) { (void)app; g_string_append(events, "previous panel\n"); }
static void on_status(AppData* app) {
    const gchar* n = app_notice_get(app, NULL, NULL);
    g_string_append_printf(events, "notice %s\n", n != NULL ? n : "NULL");
}

/* The editor: a stand-in tab per file (300 lines, no view) */
static gboolean on_open(AppData* app, const gchar* name, const gchar* full, gboolean dedicated) {
    g_string_append_printf(events, "open %s %s%s\n", name, full, dedicated ? " dedicated" : "");
    for (GList* l = app->editors; l != NULL; l = l->next) {
        if (g_strcmp0(((EditorTab*)l->data)->path, full) == 0) return TRUE;
    }
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->name = g_strdup(name);
    t->path = g_strdup(full);
    t->buffer = gtk_text_buffer_new(NULL);
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < 300; i++) g_string_append_printf(s, "line %d\n", i);
    gtk_text_buffer_set_text(t->buffer, s->str, -1);
    g_string_free(s, TRUE);
    app->editors = g_list_append(app->editors, t);
    return TRUE;
}

static gboolean is_diff(GtkWidget* page) {
    return page != NULL && g_object_get_data(G_OBJECT(page), "diff-tab") != NULL;
}

static GPtrArray* diff_pages(World* w) {
    GPtrArray* a = g_ptr_array_new();
    GtkWidget* nbs[] = {w->app->notebook, w->nb2};
    for (gint k = 0; k < 2; k++) {
        gint n = gtk_notebook_get_n_pages(GTK_NOTEBOOK(nbs[k]));
        for (gint i = 0; i < n; i++) {
            GtkWidget* p = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nbs[k]), i);
            if (is_diff(p)) g_ptr_array_add(a, p);
        }
    }
    return a;
}

/* A Diff tab's parts */
static GtkWidget* bar_of(GtkWidget* page) { return gtk_widget_get_first_child(page); }
static GtkWidget* stack_of(GtkWidget* page) { return gtk_widget_get_last_child(page); }
static GtkWidget* view_n(GtkWidget* page, gint n) { /* 0 left, 1 right, 2 unified */
    gint k = n;
    return widget_dump_find(stack_of(page), GTK_TYPE_TEXT_VIEW, &k);
}
/* The bar's buttons: 0 previous, 1 next, 2 Split, 3 Unified, 4 Swap, 5 Refresh, 6 Edit */
static GtkWidget* button_n(GtkWidget* page, gint n) {
    gint k = n;
    return widget_dump_find(bar_of(page), GTK_TYPE_BUTTON, &k);
}
static GtkWidget* scroll_n(GtkWidget* page, gint n) {
    return gtk_widget_get_ancestor(view_n(page, n), GTK_TYPE_SCROLLED_WINDOW);
}

static gchar* masked(gchar* s) {
    GString* g = g_string_new(s);
    g_string_replace(g, dir, "D", 0);
    g_free(s);
    return g_string_free(g, FALSE);
}

static void buffer_state(GString* s, GtkWidget* view, const gchar* name) {
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_insert(b));
    const gchar* lang = "-";
#ifdef HAVE_GSV
    GtkSourceLanguage* l = GTK_SOURCE_IS_BUFFER(b) ? gtk_source_buffer_get_language(GTK_SOURCE_BUFFER(b)) : NULL;
    if (l != NULL) lang = gtk_source_language_get_id(l);
#endif
    g_string_append_printf(s, "   %s cursor %d lang %s\n", name, gtk_text_iter_get_line(&it), lang);
    text_dump_text(s, b);
}

/* The split views scroll together: b's value is a's, clamped to b's range */
static gint in_sync(GtkAdjustment* a, GtkAdjustment* b) {
    gdouble lower = gtk_adjustment_get_lower(b);
    gdouble max_v = MAX(lower, gtk_adjustment_get_upper(b) - gtk_adjustment_get_page_size(b));
    return fabs(CLAMP(gtk_adjustment_get_value(a), lower, max_v) - gtk_adjustment_get_value(b)) < 0.5;
}

/* Across: only after a scroll step (the views laid out); a hunk jump
 * scrolls across while the lines are measured, at each side's pace */
static gboolean across;

static void sync_state(GString* s, GtkWidget* l, GtkWidget* r) {
    GtkScrolledWindow* ls = GTK_SCROLLED_WINDOW(l);
    GtkScrolledWindow* rs = GTK_SCROLLED_WINDOW(r);
    g_string_append_printf(s, " v %d %d",
                           in_sync(gtk_scrolled_window_get_vadjustment(ls), gtk_scrolled_window_get_vadjustment(rs)),
                           in_sync(gtk_scrolled_window_get_vadjustment(rs), gtk_scrolled_window_get_vadjustment(ls)));
    if (!across) return;
    g_string_append_printf(s, " h %d %d",
                           in_sync(gtk_scrolled_window_get_hadjustment(ls), gtk_scrolled_window_get_hadjustment(rs)),
                           in_sync(gtk_scrolled_window_get_hadjustment(rs), gtk_scrolled_window_get_hadjustment(ls)));
}

static void page_state(GString* s, GtkNotebook* nb, gint i) {
    GtkWidget* p = gtk_notebook_get_nth_page(nb, i);
    if (!is_diff(p)) {
        g_string_append_printf(s, "  page %s\n", gtk_widget_get_name(p));
        return;
    }
    GtkWidget* tab = gtk_notebook_get_tab_label(nb, p);
    g_string_append_printf(s, "  diff tab reorder %d detach %d\n", gtk_notebook_get_tab_reorderable(nb, p),
                           gtk_notebook_get_tab_detachable(nb, p));
    gchar* t = widget_dump(tab);
    g_string_append(s, t);
    g_free(t);
    t = widget_dump(p);
    g_string_append(s, t);
    g_free(t);
    static const gchar* const NAMES[] = {"left", "right", "unified"};
    for (gint k = 0; k < 3; k++) buffer_state(s, view_n(p, k), NAMES[k]);
    g_string_append(s, "   in sync");
    sync_state(s, scroll_n(p, 0), scroll_n(p, 1));
    g_string_append_c(s, '\n');
}

static gchar* focus_desc(World* w) {
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(w->win));
    if (f == NULL) return g_strdup("none");
    if (f == w->other || gtk_widget_is_ancestor(f, w->other)) return g_strdup("other entry");
    GPtrArray* pages = diff_pages(w);
    gchar* d = NULL;
    for (guint i = 0; i < pages->len && d == NULL; i++) {
        GtkWidget* p = g_ptr_array_index(pages, i);
        for (gint k = 0; k < 3 && d == NULL; k++) {
            if (f == view_n(p, k)) d = g_strdup_printf("view %d of diff %u", k, i);
        }
        if (d == NULL && gtk_widget_is_ancestor(f, p)) d = g_strdup_printf("%s in diff %u", G_OBJECT_TYPE_NAME(f), i);
    }
    g_ptr_array_unref(pages);
    return d != NULL ? d : g_strdup(G_OBJECT_TYPE_NAME(f));
}

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkWidget* nbs[] = {w->app->notebook, w->nb2};
    for (gint k = 0; k < 2; k++) {
        GtkNotebook* nb = GTK_NOTEBOOK(nbs[k]);
        g_string_append_printf(s, "%s current %d\n", k == 0 ? "preview" : "editor", gtk_notebook_get_current_page(nb));
        for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) page_state(s, nb, i);
    }
    gchar* f = focus_desc(w);
    const gchar* sel = CALL(diff_tab_selected_for_compare)(w->app);
    g_string_append_printf(s, "focus %s editor panel %d pages %d kept %d %d selected %s\n", f,
                           gtk_widget_get_visible(w->app->editor_box),
                           w->app->diff_pages != NULL ? (gint)w->app->diff_pages->len : -1,
                           w->app->workspaces[0].diff_pages != NULL ? (gint)w->app->workspaces[0].diff_pages->len : -1,
                           w->app->workspaces[1].diff_pages != NULL ? (gint)w->app->workspaces[1].diff_pages->len : -1,
                           sel != NULL ? sel : "NULL");
    g_free(f);
    for (GList* l = w->app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_mark(t->buffer, &it, gtk_text_buffer_get_insert(t->buffer));
        g_string_append_printf(s, "editor tab %s line %d\n", t->path, gtk_text_iter_get_line(&it));
    }
    return masked(g_string_free(s, FALSE));
}

static GtkWidget* find_popover(GtkWidget* root) {
    if (root == NULL) return NULL;
    if (GTK_IS_POPOVER(root) && gtk_widget_get_visible(root)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_popover(c);
        if (f != NULL) return f;
    }
    return NULL;
}

static const gchar* label_of(GtkWidget* w) {
    if (GTK_IS_LABEL(w)) return gtk_label_get_text(GTK_LABEL(w));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        const gchar* t = label_of(c);
        if (t != NULL) return t;
    }
    return NULL;
}

static GtkWidget* find_button(GtkWidget* root, const gchar* text) {
    if (GTK_IS_BUTTON(root) && g_strcmp0(label_of(root), text) == 0) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_button(c, text);
        if (f != NULL) return f;
    }
    return NULL;
}

/* Click button (1, 2, 3) at the middle of widget (twice: a double click) */
static void click(World* w, GtkWidget* widget, const gchar* button, gboolean twice) {
    graphene_rect_t r;
    if (!gtk_widget_get_mapped(widget) || !gtk_widget_compute_bounds(widget, w->win, &r)) return;
    gchar* x = g_strdup_printf("%d", (gint)(r.origin.x + r.size.width / 2));
    gchar* y = g_strdup_printf("%d", (gint)(r.origin.y + MIN(r.size.height / 2, 40)));
    const gchar* move[] = {"mousemove", "--window", "%w", x, y, NULL};
    gtk_side_xdotool(w->win, move);
    const gchar* args[] = {"click", "--repeat", twice ? "2" : "1", "--delay", "40", button, NULL};
    gtk_side_xdotool(w->win, args);
    g_free(x);
    g_free(y);
}

/* Every comparison done: no stats label saying "Comparing…" (up to 5 s) */
static void wait_compared(World* w) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    for (;;) {
        GPtrArray* pages = diff_pages(w);
        gboolean busy = FALSE;
        for (guint i = 0; i < pages->len; i++) {
            GtkWidget* stats = gtk_widget_get_first_child(bar_of(g_ptr_array_index(pages, i)));
            if (g_strcmp0(gtk_label_get_text(GTK_LABEL(stats)), "Comparing…") == 0) busy = TRUE;
        }
        g_ptr_array_unref(pages);
        if (!busy || g_get_monotonic_time() > end) return;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static const gchar* const WORDS[] = {"int main(void) {", "    return 0;", "}", "", "Ünïcödé ✓ line", "日本語の行",
                                     "\ttabbed", "a", "b", "c", "x = 1", "x = 2", "def f():", "    pass",
                                     "a much longer line of text that goes past the width of the view, with words"};

static gchar* random_text(void) {
    GString* s = g_string_new(NULL);
    gint n = gtk_side_pick(5) == 0 ? gtk_side_pick(3) : 3 + gtk_side_pick(gtk_side_pick(4) == 0 ? 120 : 25);
    for (gint i = 0; i < n; i++) {
        g_string_append(s, GTK_SIDE_SOME(WORDS));
        if (i < n - 1 || gtk_side_pick(4) != 0) g_string_append_c(s, '\n');
    }
    return g_string_free(s, FALSE);
}

/* A text close to base: lines changed, added, removed */
static gchar* edited(const gchar* base) {
    gchar** lines = g_strsplit(base, "\n", -1);
    GString* s = g_string_new(NULL);
    for (gchar** l = lines; *l != NULL; l++) {
        gint op = gtk_side_pick(10);
        if (op == 0) continue;
        if (op == 1) g_string_append_printf(s, "%s\n", GTK_SIDE_SOME(WORDS));
        if (op == 2) {
            g_string_append_printf(s, "%s changed\n", *l);
            continue;
        }
        g_string_append(s, *l);
        if (l[1] != NULL) g_string_append_c(s, '\n');
    }
    g_strfreev(lines);
    return g_string_free(s, FALSE);
}

/* Three hunks apart (a change, a line added, a line removed) */
#define HUNKS_COMMON(a, b, c) "1\n2\n" a "4\n5\n6\n7\n8 a much longer line of text, going on past the width of half the window, words and words\n9\n10\n11\n12\n" b "13\n14\n15\n16\n17\n18\n19\n20\n21\n" c "22\n"
static const gchar* const HUNKS_L = HUNKS_COMMON("3\n", "", "x\ny\n");
static const gchar* const HUNKS_R = HUNKS_COMMON("three\n", "added\n", "");

static gchar* path_of(const gchar* rel) {
    return g_build_filename(dir, rel, NULL);
}

static void put(const gchar* rel, const gchar* text, gssize len) {
    gchar* p = path_of(rel);
    g_file_set_contents(p, text, len, NULL);
    g_free(p);
}

static void git(const gchar* a, const gchar* b, const gchar* c) {
    gchar* repo = path_of("repo");
    const gchar* argv[] = {"git", "-c", "user.name=Side", "-c", "user.email=side@example.com", "-C", repo, a, b, c, NULL};
    g_spawn_sync(NULL, (gchar**)argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL,
                 NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(repo);
}

/* The side's files, made once */
static void make_files(void) {
    dir = g_strdup_printf("%s/dt-side%d", gtk_side_dir, gtk_side_me);
    gtk_side_remove_tree(dir);
    g_mkdir_with_parents(dir, 0700);
    gchar* sub = path_of("sub");
    g_mkdir(sub, 0700);
    g_free(sub);
    put("lat.txt", "caf\xe9 cr\xe8me br\xfbl\xe9\x65\nna\xefve\n", -1);
    put("h1.txt", HUNKS_L, -1);
    put("h2.txt", HUNKS_R, -1);
    put("bin.dat", "\x00\x01\x02\x00\xff\xfe\x00\x00", 8);
    gchar* big = g_malloc(4 * 1024 * 1024 + 1);
    memset(big, 'x', 4 * 1024 * 1024 + 1);
    put("big.txt", big, 4 * 1024 * 1024 + 1);
    g_free(big);
    gchar* repo = path_of("repo");
    g_mkdir(repo, 0700);
    g_free(repo);
    git("init", "-q", NULL);
    put("repo/r.txt", "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n", -1);
    put("repo/lat.txt", "caf\xe9\n", -1);
    put("repo/same.txt", "same\n", -1);
    git("add", ".", NULL);
    git("commit", "-q", "-minit");
}

static const gchar* const FILES[] = {"a.txt", "b.txt", "lat.txt", "bin.dat", "big.txt", "missing.txt", "sub",
                                     "repo/r.txt", "repo/same.txt"};
static const gchar* const HEADS[] = {"repo/r.txt", "repo/same.txt", "repo/lat.txt", "repo/new.txt", "a.txt",
                                     "repo/missing.txt"};
static const gchar* const TITLES[] = {"Saved ↔ Buffer", "a title much longer than twenty-four characters", "é",
                                      "<b>&amp;</b>", ""};
static const gchar* const HINTS[] = {"x.c", "a.py", "b.txt", "Makefile", ""};
static const gchar* const KEYS[] = {"bracketright c", "bracketleft c", "bracketright x", "alt+Down", "alt+Up",
                                    "alt+n", "alt+p", "F5", "Return", "KP_Enter", "ctrl+Tab", "F6", "shift+F6",
                                    "ctrl+w c", "ctrl+x o", "g t", "c", "j", "shift+Return", "ctrl+Return", "alt+shift+Down"};

/* Keys handed to the tab's key controller (its answer recorded) */
static const struct {
    const gchar* name;
    guint keyval;
    GdkModifierType state;
} CKEYS[] = {
    {"]", GDK_KEY_bracketright, 0}, {"[", GDK_KEY_bracketleft, 0}, {"c", GDK_KEY_c, 0},
    {"]", GDK_KEY_bracketright, 0}, {"c", GDK_KEY_c, 0}, {"C-c", GDK_KEY_c, GDK_CONTROL_MASK},
    {"M-c", GDK_KEY_c, GDK_ALT_MASK}, {"M-Down", GDK_KEY_Down, GDK_ALT_MASK}, {"M-Up", GDK_KEY_Up, GDK_ALT_MASK},
    {"M-n", GDK_KEY_n, GDK_ALT_MASK}, {"M-p", GDK_KEY_p, GDK_ALT_MASK}, {"M-S-Down", GDK_KEY_Down, GDK_ALT_MASK | GDK_SHIFT_MASK},
    {"C-M-n", GDK_KEY_n, GDK_ALT_MASK | GDK_CONTROL_MASK}, {"F5", GDK_KEY_F5, 0}, {"S-F5", GDK_KEY_F5, GDK_SHIFT_MASK},
    {"Return", GDK_KEY_Return, 0}, {"KP_Enter", GDK_KEY_KP_Enter, 0}, {"S-Return", GDK_KEY_Return, GDK_SHIFT_MASK},
    {"C-Tab", GDK_KEY_Tab, GDK_CONTROL_MASK}, {"F6", GDK_KEY_F6, 0}, {"C-w", GDK_KEY_w, GDK_CONTROL_MASK},
    {"C-x", GDK_KEY_x, GDK_CONTROL_MASK}, {"o", GDK_KEY_o, 0}, {"g", GDK_KEY_g, 0}, {"t", GDK_KEY_t, 0},
    {"Down", GDK_KEY_Down, 0}, {"a", GDK_KEY_a, 0}, {"F5", GDK_KEY_F5, 0}, {"F5", GDK_KEY_F5, 0},
};

static gboolean key_to(GtkWidget* page, guint keyval, GdkModifierType state) {
    GListModel* list = gtk_widget_observe_controllers(page);
    GtkEventController* keys = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list) && keys == NULL; i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) keys = GTK_EVENT_CONTROLLER(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    gboolean done = FALSE;
    if (keys != NULL) g_signal_emit_by_name(keys, "key-pressed", keyval, 0, state, &done);
    return done;
}

/* A Diff tab of three hunks opened (files or texts); its page */
static GtkWidget* open_hunks(World* w, gboolean texts) {
    GPtrArray* before = diff_pages(w);
    gchar* l = path_of("h1.txt");
    gchar* r = path_of("h2.txt");
    if (texts) {
        CALL(diff_tab_open_texts)(w->app, "hunks", "L", l, HUNKS_L, "R", r, HUNKS_R, l);
    } else {
        CALL(diff_tab_open_files)(w->app, l, r);
    }
    g_free(l);
    g_free(r);
    wait_compared(w);
    gtk_side_settle(w->win);
    GPtrArray* after = diff_pages(w);
    GtkWidget* page = NULL;
    for (guint i = 0; i < after->len && page == NULL; i++) {
        if (!g_ptr_array_find(before, after->pdata[i], NULL)) page = after->pdata[i];
    }
    if (page == NULL && after->len > 0) page = after->pdata[after->len - 1];
    g_ptr_array_unref(before);
    g_ptr_array_unref(after);
    return page;
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    make_files();
    editor_set_open_hook(on_open);
    static const EditorMode MODES[] = {EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM, EDITOR_MODE_EMACS};
    for (guint r = 0; r < rounds; r++) {
        gchar* ta = random_text();
        gchar* tb = gtk_side_pick(6) == 0 ? g_strdup(ta) : edited(ta);
        put("a.txt", ta, -1);
        put("b.txt", tb, -1);
        gchar* tr = edited("one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\n");
        put("repo/r.txt", tr, -1);
        put("repo/new.txt", "new\n", -1);
        g_free(tr);

        World w = {0};
        w.app = g_new0(AppData, 1);
        w.app->num_workspaces = 2;
        w.app->current_ws = 0;
        w.app->default_editor_mode = MODES[gtk_side_pick(3)];
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1000, 500);
        w.app->window = GTK_WINDOW(w.win);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        w.app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(w.app->viewer_box, TRUE);
        w.app->notebook = gtk_notebook_new();
        gtk_widget_set_vexpand(w.app->notebook, TRUE);
        GtkWidget* fixed = gtk_label_new("preview");
        gtk_widget_set_name(fixed, "Preview");
        gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), fixed, gtk_label_new("Preview"));
        gtk_box_append(GTK_BOX(w.app->viewer_box), w.app->notebook);
        gtk_box_append(GTK_BOX(box), w.app->viewer_box);
        w.app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(w.app->editor_box, TRUE);
        w.nb2 = gtk_notebook_new();
        gtk_widget_set_vexpand(w.nb2, TRUE);
        GtkWidget* ed = gtk_label_new("editor");
        gtk_widget_set_name(ed, "Editor");
        gtk_notebook_append_page(GTK_NOTEBOOK(w.nb2), ed, gtk_label_new("Editor"));
        gtk_box_append(GTK_BOX(w.app->editor_box), w.nb2);
        gtk_widget_set_visible(w.app->editor_box, gtk_side_pick(3) == 0);
        gtk_box_append(GTK_BOX(box), w.app->editor_box);
        w.other = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), w.other);
        app_events_subscribe(w.app, APP_EVENT_LAYOUT_CHANGED, on_layout);
        app_events_subscribe(w.app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(w.app, APP_EVENT_FOCUS_NEXT_PANEL, on_next);
        app_events_subscribe(w.app, APP_EVENT_FOCUS_PREV_PANEL, on_prev);
        app_events_subscribe(w.app, APP_EVENT_STATUS_CHANGED, on_status);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state, &w);
        gtk_side_settle(w.win);
        gboolean hidden = FALSE; /* workspace 0's tabs put aside */
        guint steps = 4 + gtk_side_pick(16);
        for (guint s = 0; s < steps; s++) {
            GPtrArray* pages = diff_pages(&w);
            GtkWidget* page = pages->len > 0 ? g_ptr_array_index(pages, gtk_side_pick(pages->len)) : NULL;
            gint op = gtk_side_pick(39);
            if (op >= 36) op = 21; /* scrolls more often */
            across = FALSE;
            gchar* what = NULL;
            if (page == NULL && ((op >= 10 && op < 24) || op >= 30)) op = gtk_side_pick(4);
            AppData* app = gtk_side_pick(25) ? w.app : NULL;
            if (op < 2) {
                gchar* l = gtk_side_pick(15) ? path_of(GTK_SIDE_SOME(FILES)) : NULL;
                gchar* rr = gtk_side_pick(15) ? path_of(GTK_SIDE_SOME(FILES)) : NULL;
                CALL(diff_tab_open_files)(app, l, rr);
                what = masked(g_strdup_printf("open files %s %s", l != NULL ? l : "NULL", rr != NULL ? rr : "NULL"));
                g_free(l);
                g_free(rr);
            } else if (op < 4) {
                gchar* p = gtk_side_pick(15) ? path_of(GTK_SIDE_SOME(HEADS)) : NULL;
                gchar* text = gtk_side_pick(2) ? random_text() : NULL;
                CALL(diff_tab_open_head)(app, p, text);
                what = masked(g_strdup_printf("open head %s with %s", p != NULL ? p : "NULL", text != NULL ? "text" : "NULL"));
                g_free(p);
                g_free(text);
            } else if (op < 6) {
                const gchar* title = gtk_side_pick(4) ? GTK_SIDE_SOME(TITLES) : NULL;
                const gchar* ll = gtk_side_pick(3) ? "Left side" : NULL;
                const gchar* rl = gtk_side_pick(3) ? "Right ✓" : NULL;
                gchar* lp = gtk_side_pick(2) ? path_of(GTK_SIDE_SOME(FILES)) : NULL;
                gchar* rp = gtk_side_pick(2) ? path_of(GTK_SIDE_SOME(FILES)) : NULL;
                gchar* lt = gtk_side_pick(8) ? random_text() : NULL;
                gchar* rt = gtk_side_pick(8) ? (lt != NULL && gtk_side_pick(2) ? edited(lt) : random_text()) : NULL;
                const gchar* hint = gtk_side_pick(3) ? GTK_SIDE_SOME(HINTS) : NULL;
                CALL(diff_tab_open_texts)(app, title, ll, lp, lt, rl, rp, rt, hint);
                what = masked(g_strdup_printf("open texts %s %s %s %s %s %s", title != NULL ? title : "NULL",
                                              ll != NULL ? ll : "NULL", lp != NULL ? lp : "NULL", rl != NULL ? rl : "NULL",
                                              rp != NULL ? rp : "NULL", hint != NULL ? hint : "NULL"));
                g_free(lp);
                g_free(rp);
                g_free(lt);
                g_free(rt);
            } else if (op == 6) {
                gint k = gtk_side_pick(4);
                gchar* p = k == 0 ? NULL : k == 1 ? g_strdup("") : path_of(GTK_SIDE_SOME(FILES));
                CALL(diff_tab_select_for_compare)(app, p);
                what = masked(g_strdup_printf("select %s", p != NULL ? p : "NULL"));
                g_free(p);
            } else if (op == 7) {
                gboolean closed = CALL(diff_tab_close_shown)(app);
                what = g_strdup_printf("close shown: %d", closed);
            } else if (op == 8) {
                if (gtk_side_pick(4) == 0) {
                    CALL(diff_tab_free)(app);
                    what = g_strdup("free");
                } else {
                    gchar* t = random_text();
                    put(gtk_side_pick(2) ? "a.txt" : "repo/r.txt", t, -1);
                    g_free(t);
                    what = g_strdup("file rewritten");
                }
            } else if (op == 9) {
                gint k = gtk_side_pick(3);
                if (k == 0) {
                    gtk_widget_set_visible(w.app->editor_box, !gtk_widget_get_visible(w.app->editor_box));
                    what = g_strdup("editor panel toggled");
                } else {
                    GtkNotebook* nb = GTK_NOTEBOOK(k == 1 ? w.app->notebook : w.nb2);
                    gtk_notebook_set_current_page(nb, gtk_side_pick(gtk_notebook_get_n_pages(nb)));
                    what = g_strdup("another page shown");
                }
            } else if (op < 13) {
                gint b = gtk_side_pick(7);
                GtkWidget* btn = button_n(page, b);
                if (GTK_IS_TOGGLE_BUTTON(btn)) {
                    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(btn), TRUE);
                } else {
                    g_signal_emit_by_name(btn, "clicked");
                }
                what = g_strdup_printf("button %d", b);
            } else if (op < 15) {
                guint n = 1 + gtk_side_pick(3);
                GString* d = g_string_new("keys");
                for (guint i = 0; i < n; i++) {
                    gint k = gtk_side_pick(G_N_ELEMENTS(CKEYS));
                    gboolean done = key_to(page, CKEYS[k].keyval, CKEYS[k].state);
                    g_string_append_printf(d, " %s:%d", CKEYS[k].name, done);
                }
                what = g_string_free(d, FALSE);
            } else if (op == 15) {
                const gchar* key = GTK_SIDE_SOME(KEYS);
                gchar** parts = g_strsplit(key, " ", -1);
                for (gchar** k = parts; *k != NULL; k++) {
                    const gchar* args[] = {"key", "--clearmodifiers", *k, NULL};
                    gtk_side_xdotool(w.win, args);
                }
                g_strfreev(parts);
                what = g_strdup_printf("key %s", key);
            } else if (op == 16) {
                gint k = gtk_side_pick(4);
                gtk_widget_grab_focus(k < 3 ? view_n(page, k) : w.other);
                what = g_strdup_printf("focus %d", k);
            } else if (op == 17) {
                gint k = gtk_side_pick(3);
                gboolean mode = gtk_side_pick(4) != 0; /* its mode shown, focused, Return */
                if (mode) gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(button_n(page, k < 2 ? 2 : 3)), TRUE);
                GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view_n(page, k)));
                GtkTextIter it;
                gint line = gtk_side_pick(gtk_text_buffer_get_line_count(b) + 2);
                gtk_text_buffer_get_iter_at_line(b, &it, line);
                gtk_text_buffer_place_cursor(b, &it);
                gboolean done = FALSE;
                if (mode) {
                    gtk_widget_grab_focus(view_n(page, k));
                    done = key_to(page, GDK_KEY_Return, 0);
                }
                what = g_strdup_printf("cursor of view %d on line %d%s %d", k, line, mode ? ", Return" : "", done);
            } else if (op == 18) {
                gint k = gtk_side_pick(3);
                click(&w, view_n(page, k), "1", TRUE);
                what = g_strdup_printf("double click on view %d", k);
            } else if (op == 19) {
                GtkNotebook* nb = GTK_NOTEBOOK(gtk_widget_get_ancestor(gtk_widget_get_parent(page), GTK_TYPE_NOTEBOOK));
                click(&w, gtk_notebook_get_tab_label(nb, page), "2", FALSE);
                what = g_strdup("middle click on a tab");
            } else if (op == 20) {
                GtkNotebook* nb = GTK_NOTEBOOK(gtk_widget_get_ancestor(gtk_widget_get_parent(page), GTK_TYPE_NOTEBOOK));
                GtkWidget* tab = gtk_notebook_get_tab_label(nb, page);
                click(&w, tab, "3", FALSE);
                gtk_side_settle(w.win);
                GtkWidget* pop = find_popover(tab);
                gint k = gtk_side_pick(2);
                GtkWidget* b = pop != NULL ? find_button(pop, "Close Tab") : NULL;
                if (b != NULL && k == 0) {
                    g_signal_emit_by_name(b, "clicked");
                } else if (pop != NULL) {
                    gtk_popover_popdown(GTK_POPOVER(pop));
                }
                what = g_strdup_printf("tab menu %s, %d", pop != NULL ? "shown" : "not shown", k);
            } else if (op < 23) {
                /* at times on a tab of three hunks (a long line in common); the
                 * page shown first, laid out */
                if (gtk_side_pick(2)) {
                    GtkWidget* p = open_hunks(&w, gtk_side_pick(2));
                    if (p != NULL) page = p;
                }
                GtkNotebook* pnb = GTK_NOTEBOOK(gtk_widget_get_ancestor(gtk_widget_get_parent(page), GTK_TYPE_NOTEBOOK));
                if (GTK_WIDGET(pnb) == w.nb2) gtk_widget_set_visible(w.app->editor_box, TRUE);
                gtk_notebook_set_current_page(pnb, gtk_notebook_page_num(pnb, page));
                gtk_side_settle(w.win);
                gint k = gtk_side_pick(2);
                gboolean horiz = gtk_side_pick(2);
                GtkScrolledWindow* sw = GTK_SCROLLED_WINDOW(scroll_n(page, k));
                GtkAdjustment* a = horiz ? gtk_scrolled_window_get_hadjustment(sw) : gtk_scrolled_window_get_vadjustment(sw);
                gdouble frac = gtk_side_pick(5) / 4.0;
                gtk_adjustment_set_value(a, gtk_adjustment_get_upper(a) * frac);
                across = TRUE;
                what = g_strdup_printf("view %d scrolled %s to %.2f", k, horiz ? "across" : "down", frac);
            } else if (op == 23) {
                gint k = gtk_side_pick(3);
                GtkWidget* v = view_n(page, k);
                gtk_widget_grab_focus(v);
                gtk_side_settle(w.win);
                const gchar* args[] = {"key", "--clearmodifiers", "Return", NULL};
                gtk_side_xdotool(w.win, args);
                what = g_strdup_printf("Return in view %d", k);
            } else if (op >= 32) {
                /* split or unified shown, a walk through the hunks (buttons or
                 * ]c / [c), then Return: the editor opened on the hunk */
                gint fresh = gtk_side_pick(3); /* 0 files, 1 texts of three hunks, 2 this page */
                if (fresh < 2) {
                    GtkWidget* p = open_hunks(&w, fresh == 1);
                    if (p != NULL) page = p;
                }
                gint mode = gtk_side_pick(2);
                gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(button_n(page, 2 + mode)), TRUE);
                gint b = gtk_side_pick(2);
                gint n = 1 + gtk_side_pick(6);
                gboolean vim = gtk_side_pick(2);
                GString* d = g_string_new(NULL);
                for (gint i = 0; i < n; i++) {
                    if (vim) {
                        gboolean a = key_to(page, b ? GDK_KEY_bracketleft : GDK_KEY_bracketright, 0);
                        gboolean c = key_to(page, GDK_KEY_c, 0);
                        g_string_append_printf(d, " %d%d", a, c);
                    } else {
                        g_signal_emit_by_name(button_n(page, b), "clicked");
                    }
                }
                gboolean f5 = gtk_side_pick(3) == 0 ? key_to(page, GDK_KEY_F5, 0) + 1 : 0;
                if (f5 != 0) wait_compared(&w);
                gtk_widget_grab_focus(view_n(page, mode ? 2 : gtk_side_pick(2)));
                gboolean done = key_to(page, GDK_KEY_Return, 0);
                what = g_strdup_printf("%s, mode %d, %s %d %d times%s, F5 %d, Return %d",
                                       fresh == 0 ? "hunk files" : fresh == 1 ? "hunk texts" : "this page", mode,
                                       vim ? "keys" : "button", b, n, d->str, f5, done);
                g_string_free(d, TRUE);
            } else if (op >= 30) {
                /* a walk through the hunks: next or previous, 1 to 6 times */
                gint b = gtk_side_pick(2);
                gint n = 1 + gtk_side_pick(6);
                for (gint i = 0; i < n; i++) g_signal_emit_by_name(button_n(page, b), "clicked");
                what = g_strdup_printf("button %d %d times", b, n);
            } else if (op < 28) {
                if (!hidden) {
                    gboolean two = gtk_side_pick(2); /* two tabs of three hunks in the preview first */
                    if (two) {
                        gtk_widget_set_visible(w.app->editor_box, FALSE);
                        open_hunks(&w, FALSE);
                        open_hunks(&w, TRUE);
                    }
                    CALL(diff_tab_workspace_hidden)(app, &w.app->workspaces[0]);
                    hidden = app != NULL;
                    what = g_strdup_printf("workspace hidden%s", two ? " (two tabs opened first)" : "");
                } else {
                    CALL(diff_tab_workspace_shown)(w.app, gtk_side_pick(20) ? &w.app->workspaces[0] : NULL);
                    hidden = FALSE;
                    what = g_strdup("workspace shown");
                }
            } else {
                gint k = gtk_side_pick(2);
                CALL(diff_tab_workspace_removed)(app, &w.app->workspaces[k]);
                if (k == 0 && app != NULL) hidden = FALSE;
                what = g_strdup_printf("workspace %d removed", k);
            }
            g_ptr_array_unref(pages);
            wait_compared(&w);
            gtk_side_settle(w.win);
            wait_compared(&w);
            gtk_side_settle(w.win);
            g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
            gchar* label = g_strdup_printf("round %u step %u: %s", r, s, what);
            gchar* st = state(&w);
            /* the step itself too: the keys' answers are in it */
            gchar* full = masked(g_strdup_printf("did %s|%s%s%s", what, st, events->str, gtk_side_logged()));
            gtk_side_record(label, full);
            g_string_truncate(events, 0);
            g_free(full);
            g_free(st);
            g_free(label);
            g_free(what);
        }
        gtk_side_set_state(NULL, NULL);
        GtkWidget* pop = find_popover(w.win);
        if (pop != NULL) gtk_popover_popdown(GTK_POPOVER(pop));
        gtk_side_wait(NULL, 20);
        for (gint k = 0; k < 2; k++) g_clear_pointer(&w.app->workspaces[k].diff_pages, g_ptr_array_unref);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
        for (GList* l = w.app->editors; l != NULL; l = l->next) {
            EditorTab* t = l->data;
            g_object_unref(t->buffer);
            g_free(t->name);
            g_free(t->path);
            g_free(t);
        }
        g_list_free(w.app->editors);
        g_clear_pointer(&w.app->diff_pages, g_ptr_array_unref);
        app_events_free(w.app);
        g_free(w.app);
        g_string_truncate(events, 0);
        g_free(ta);
        g_free(tb);
    }
    gtk_side_remove_tree(dir);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "diff_tab", run);
}

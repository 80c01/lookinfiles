/* Differential test of editor_layout (tools/rust_difftest.sh
 * src/workspace/editor_layout.c), on the frame of gtk_side.h.
 *
 * Each side: a window with the preview notebook (a fixed first page), the
 * editor panel (editor_box) and the terminal panel (terminal_init(): VTE
 * terminals whose "shell" is a fake that waits), the real editor modules.
 * Each round a fresh AppData, the panel dedicated or not, holding nothing,
 * a notebook, or notebooks split by editor_notebook_split(); then real
 * editor tabs (editor_open_untitled()), second views of a file
 * (editor_add_view()), terminal tabs (terminal_add_tab()), movable pages
 * (canvas-like), tool pages (editor_page_set_layout_key(): problems,
 * build, search) and fixed pages, in the panel's notebooks or the preview
 * notebook; the last focused tab set.
 *
 * Random steps:
 * - editor_layout_capture(), _capture_tools(), _file_count(),
 *   _terminal_count(), _wanted_terminals() (of random texts too);
 * - editor_layout_apply() / _apply_spare() of shape texts (the last
 *   capture, a capture mutated, random trees of notebooks "[0,t,o]" and
 *   splits, garbage, "", NULL), with or without the harness's spare array
 *   (terminals out of any notebook) and tool texts ("problems=e1;build=p",
 *   random places, garbage, NULL);
 * - editor_layout_place_tools() of tool texts;
 * - editor_layout_snapshot() kept in two slots, editor_layout_restore()
 *   with or without spare, editor_snapshot_same_panes() of the slots (NULL
 *   too), editor_snapshot_free();
 * - the world changed: a tab moved to another notebook, a new tab, a second
 *   view, a tab closed, a page added, a terminal added, detached into the
 *   spare array, or dropped from it, a page brought to the front, the
 *   last focused tab changed, a notebook split, the window resized, the
 *   panel dedicated or not.
 * Compared after each step: the return values (texts, counts, same_panes),
 * the panel's tree (splits, orientation, their saved share (not their
 * positions: GTK's, from the natural sizes of tab labels that change late);
 * notebooks, their pages in order, the current page), the preview
 * notebook's pages and current page, app->editor_notebook, the last
 * focused tab, the editors list (each tab's notebook), the spare array,
 * the terminals alive; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "workspace/editor_layout.h"
#include "editor/editor.h"
#include "terminal/terminal.h"
#include "terminal/terminal_private.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

gchar* c_editor_layout_capture(AppData* app);
guint c_editor_layout_file_count(AppData* app);
guint c_editor_layout_terminal_count(AppData* app);
guint c_editor_layout_wanted_terminals(const gchar* text);
void c_editor_layout_apply(AppData* app, const gchar* text);
void c_editor_layout_apply_spare(AppData* app, const gchar* text, GPtrArray* spare, const gchar* tools);
gchar* c_editor_layout_capture_tools(AppData* app);
void c_editor_layout_place_tools(AppData* app, const gchar* tools);
EditorSnapshot* c_editor_layout_snapshot(AppData* app);
void c_editor_layout_restore(AppData* app, const EditorSnapshot* snap, GPtrArray* spare);
gboolean c_editor_snapshot_same_panes(const EditorSnapshot* a, const EditorSnapshot* b);
void c_editor_snapshot_free(EditorSnapshot* snap);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define ID_KEY "harness-id"
#define FRAC_KEY "term-paned-frac"

static AppData* app;
static GtkWidget* win;
static GPtrArray* spare;   /* terminals out of any notebook (a ref each) */
static GPtrArray* alive;   /* terminals not finalized */
static GPtrArray* pages;   /* other pages made (a ref each) */
static EditorSnapshot* slots[2];
static gchar* last_capture;
static gint next_id, next_buffer;

static void on_finalized(gpointer data, GObject* gone) {
    (void)data;
    g_ptr_array_remove(alive, gone);
}

/* A widget's name: given when the harness makes it, or at first sight (in
 * the order of the dump: the same on both sides) */
static const gchar* id_of(GtkWidget* w) {
    if (w == NULL) return "null";
    const gchar* id = g_object_get_data(G_OBJECT(w), ID_KEY);
    if (id == NULL) {
        gboolean term = g_type_is_a(G_OBJECT_TYPE(w), VTE_TYPE_TERMINAL);
        gchar* n = g_strdup_printf("%s%d", term ? "T" : "u", ++next_id);
        g_object_set_data_full(G_OBJECT(w), ID_KEY, n, g_free);
        id = n;
        if (term) {
            g_ptr_array_add(alive, w);
            g_object_weak_ref(G_OBJECT(w), on_finalized, NULL);
        }
    }
    return id;
}

static void set_id(GtkWidget* w, const gchar* prefix) {
    g_object_set_data_full(G_OBJECT(w), ID_KEY, g_strdup_printf("%s%d", prefix, ++next_id), g_free);
}

static EditorTab* tab_of(GtkWidget* page) {
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t != NULL && t->container == page) return t;
    }
    return NULL;
}

static const gchar* buffer_id(GtkTextBuffer* b) {
    if (b == NULL) return "-";
    const gchar* id = g_object_get_data(G_OBJECT(b), ID_KEY);
    if (id == NULL) {
        gchar* n = g_strdup_printf("b%d", ++next_buffer);
        g_object_set_data_full(G_OBJECT(b), ID_KEY, n, g_free);
        id = n;
    }
    return id;
}

static void describe_page(GString* s, GtkWidget* p) {
    EditorTab* t = tab_of(p);
    g_string_append(s, id_of(p));
    if (t != NULL) g_string_append_printf(s, "/%s", buffer_id(t->buffer));
    const gchar* key = editor_page_layout_key(p);
    if (key != NULL) g_string_append_printf(s, ":%s", key);
}

static void dump_notebook(GString* s, GtkNotebook* nb) {
    g_string_append_printf(s, "nb%s%s cur %d [", GTK_WIDGET(nb) == app->editor_notebook ? "(editor_notebook)" : "",
                           gtk_widget_get_visible(GTK_WIDGET(nb)) ? "" : "(hidden)", gtk_notebook_get_current_page(nb));
    for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
        if (i > 0) g_string_append_c(s, ' ');
        describe_page(s, gtk_notebook_get_nth_page(nb, i));
    }
    g_string_append(s, "]");
}

static void dump_tree(GString* s, GtkWidget* w, gint depth) {
    g_string_append_printf(s, "%*s", depth * 2, "");
    if (w == NULL) {
        g_string_append(s, "(none)\n");
        return;
    }
    if (GTK_IS_NOTEBOOK(w)) {
        dump_notebook(s, GTK_NOTEBOOK(w));
        g_string_append_c(s, '\n');
        return;
    }
    if (GTK_IS_PANED(w)) {
        gdouble* frac = g_object_get_data(G_OBJECT(w), FRAC_KEY);
        /* (its position and size not compared: GTK's, from the tab labels'
         * natural sizes, which change when their icons come) */
        g_string_append_printf(s, "paned %s frac %s%.4f\n",
                               gtk_orientable_get_orientation(GTK_ORIENTABLE(w)) == GTK_ORIENTATION_VERTICAL ? "V" : "H",
                               frac != NULL ? "" : "-", frac != NULL ? *frac : 0.0);
        dump_tree(s, gtk_paned_get_start_child(GTK_PANED(w)), depth + 1);
        dump_tree(s, gtk_paned_get_end_child(GTK_PANED(w)), depth + 1);
        return;
    }
    g_string_append_printf(s, "%s %s\n", G_OBJECT_TYPE_NAME(w), id_of(w));
}

static void state(GString* s) {
    g_string_append(s, "panel:\n");
    for (GtkWidget* c = gtk_widget_get_first_child(app->editor_box); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        dump_tree(s, c, 1);
    }
    g_string_append(s, "preview: ");
    dump_notebook(s, GTK_NOTEBOOK(app->notebook));
    g_string_append_printf(s, "\ndedicated %d last %s editors:", app->editor_dedicated,
                           app->last_focused_editor != NULL && g_list_find(app->editors, app->last_focused_editor)
                               ? id_of(app->last_focused_editor->container)
                               : app->last_focused_editor != NULL ? "stale" : "null");
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        GtkWidget* parent = gtk_widget_get_parent(t->container);
        GtkWidget* holder = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK) : NULL;
        g_string_append_printf(s, " %s(nb %s)", id_of(t->container),
                               t->nb == NULL ? "null" : t->nb == holder ? "ok" : "wrong");
    }
    g_string_append_printf(s, "\nsame %d %d %d", CALL(editor_snapshot_same_panes)(slots[0], slots[1]),
                           CALL(editor_snapshot_same_panes)(slots[0], NULL), CALL(editor_snapshot_same_panes)(NULL, NULL));
    g_string_append(s, "\nspare:");
    for (guint i = 0; i < spare->len; i++) {
        GtkWidget* v = g_ptr_array_index(spare, i);
        g_string_append_printf(s, " %s%s", id_of(v), gtk_widget_get_parent(v) != NULL ? "(parented)" : "");
    }
    g_string_append(s, "\nalive:");
    GPtrArray* names = g_ptr_array_new();
    for (guint i = 0; i < alive->len; i++) g_ptr_array_add(names, (gpointer)id_of(g_ptr_array_index(alive, i)));
    g_ptr_array_sort_values(names, (GCompareFunc)g_strcmp0);
    for (guint i = 0; i < names->len; i++) g_string_append_printf(s, " %s", (gchar*)g_ptr_array_index(names, i));
    g_ptr_array_unref(names);
    g_string_append_c(s, '\n');
}

static gchar* settle_state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    state(s);
    return g_string_free(s, FALSE);
}

/* ------------------------------------------------------------------------- */
/* The world                                                                 */
/* ------------------------------------------------------------------------- */

static void collect_notebooks(GtkWidget* w, GPtrArray* out) {
    if (w == NULL) return;
    if (GTK_IS_NOTEBOOK(w)) {
        g_ptr_array_add(out, w);
        return;
    }
    if (GTK_IS_PANED(w)) {
        collect_notebooks(gtk_paned_get_start_child(GTK_PANED(w)), out);
        collect_notebooks(gtk_paned_get_end_child(GTK_PANED(w)), out);
    }
}

/* A notebook of the panel, or the preview's (with_preview), NULL if none */
static GtkNotebook* some_notebook(gboolean with_preview) {
    GPtrArray* all = g_ptr_array_new();
    collect_notebooks(gtk_widget_get_first_child(app->editor_box), all);
    if (with_preview) g_ptr_array_add(all, app->notebook);
    GtkNotebook* nb = all->len > 0 ? g_ptr_array_index(all, gtk_side_pick(all->len)) : NULL;
    g_ptr_array_unref(all);
    return nb;
}

static EditorTab* some_tab(void) {
    guint n = g_list_length(app->editors);
    return n > 0 ? g_list_nth_data(app->editors, gtk_side_pick(n)) : NULL;
}

/* Every terminal in a notebook of the panel or the preview */
static GtkWidget* some_terminal(void) {
    GPtrArray* all = g_ptr_array_new();
    GPtrArray* nbs = g_ptr_array_new();
    collect_notebooks(gtk_widget_get_first_child(app->editor_box), nbs);
    g_ptr_array_add(nbs, app->notebook);
    for (guint i = 0; i < nbs->len; i++) {
        GtkNotebook* nb = g_ptr_array_index(nbs, i);
        for (gint p = 0; p < gtk_notebook_get_n_pages(nb); p++) {
            GtkWidget* page = gtk_notebook_get_nth_page(nb, p);
            if (VTE_IS_TERMINAL(page)) g_ptr_array_add(all, page);
        }
    }
    GtkWidget* t = all->len > 0 ? g_ptr_array_index(all, gtk_side_pick(all->len)) : NULL;
    g_ptr_array_unref(all);
    g_ptr_array_unref(nbs);
    return t;
}

static const gchar* const TOOL_KEYS[] = {"problems", "build", "search"};

static void add_something(GString* s) {
    GtkNotebook* nb = some_notebook(TRUE);
    if (nb == NULL) nb = GTK_NOTEBOOK(app->notebook);
    gint what = gtk_side_pick(11);
    switch (what) {
    case 0:
    case 1:
    case 10:
    case 2: {
        if (what == 10) { /* a second view in a pane */
            EditorTab* from = some_tab();
            GtkNotebook* to = some_notebook(FALSE);
            EditorTab* t = from != NULL && to != NULL ? editor_add_view(app, from, to) : NULL;
            if (t != NULL) set_id(t->container, "t");
            g_string_append_printf(s, "view %s; ", t != NULL ? id_of(t->container) : "none");
            break;
        }
        EditorTab* t = editor_open_untitled(app, nb, EDITOR_MODE_NOTEPAD);
        if (t != NULL) set_id(t->container, "t");
        g_string_append_printf(s, "tab %s; ", t != NULL ? id_of(t->container) : "none");
        break;
    }
    case 3: {
        EditorTab* from = some_tab();
        EditorTab* t = from != NULL ? editor_add_view(app, from, nb) : NULL;
        if (t != NULL) set_id(t->container, "t");
        g_string_append_printf(s, "view %s; ", t != NULL ? id_of(t->container) : "none");
        break;
    }
    case 4:
    case 5: {
        if (nb == GTK_NOTEBOOK(app->notebook) && gtk_side_pick(2)) nb = some_notebook(FALSE);
        if (nb == NULL) break;
        GtkWidget* v = terminal_add_tab(app, nb);
        g_string_append_printf(s, "terminal %s; ", id_of(v));
        break;
    }
    case 6:
    case 7: { /* a tool page */
        GtkWidget* p = gtk_label_new("tool");
        set_id(p, "k");
        editor_page_set_movable(p);
        editor_page_set_layout_key(p, GTK_SIDE_SOME(TOOL_KEYS));
        g_ptr_array_add(pages, g_object_ref_sink(p));
        gtk_notebook_append_page(nb, p, gtk_label_new("Tool"));
        g_string_append_printf(s, "tool %s; ", id_of(p));
        break;
    }
    case 8: { /* a canvas-like page */
        GtkWidget* p = gtk_label_new("other");
        set_id(p, "o");
        editor_page_set_movable(p);
        g_ptr_array_add(pages, g_object_ref_sink(p));
        gtk_notebook_append_page(nb, p, gtk_label_new("Other"));
        g_string_append_printf(s, "other %s; ", id_of(p));
        break;
    }
    default: { /* a fixed page */
        GtkWidget* p = gtk_label_new("fixed");
        set_id(p, "f");
        g_ptr_array_add(pages, g_object_ref_sink(p));
        gtk_notebook_append_page(nb, p, gtk_label_new("Fixed"));
        g_string_append_printf(s, "fixed %s; ", id_of(p));
        break;
    }
    }
}

/* ------------------------------------------------------------------------- */
/* Texts                                                                     */
/* ------------------------------------------------------------------------- */

static void random_tree(GString* s, gint depth) {
    if (depth < 3 && gtk_side_pick(3) == 0) {
        static const gchar* const FRACS[] = {"0.500", "0.300", "0.750", "0.05", "1.2", "x"};
        g_string_append_printf(s, "%s:%s(", gtk_side_pick(2) ? "H" : "V", GTK_SIDE_SOME(FRACS));
        random_tree(s, depth + 1);
        g_string_append_c(s, ',');
        random_tree(s, depth + 1);
        g_string_append_c(s, ')');
        return;
    }
    g_string_append_c(s, '[');
    gint n = gtk_side_pick(4);
    for (gint i = 0; i < n; i++) {
        static const gchar* const TABS[] = {"0", "t", "t", "o", "0*", "t*", "3", "q", "t", "0"};
        if (i > 0) g_string_append_c(s, ',');
        g_string_append(s, GTK_SIDE_SOME(TABS));
    }
    g_string_append_c(s, ']');
}

/* A shape text: NULL at times (the string kept for the record) */
static gchar* random_shape(void) {
    gint k = gtk_side_pick(12);
    if (k == 0) return NULL;
    if (k == 1) return g_strdup("");
    if (k == 2) return g_strdup("garbage(");
    if (k <= 5 && last_capture != NULL) {
        gchar* t = g_strdup(last_capture);
        if (k == 5 && t[0] != '\0') { /* mutated: a terminal more, a split flipped */
            gchar* more = g_strdup_printf("H:0.500(%s,[t])", t);
            g_free(t);
            t = more;
        }
        return t;
    }
    GString* s = g_string_new(NULL);
    random_tree(s, 0);
    return g_string_free(s, FALSE);
}

static gchar* random_tools(void) {
    gint k = gtk_side_pick(8);
    if (k == 0) return NULL;
    if (k == 1) return g_strdup("");
    if (k == 2) return g_strdup("problems=;=e;build=e99x");
    GString* s = g_string_new(NULL);
    gint n = 1 + gtk_side_pick(3);
    for (gint i = 0; i < n; i++) {
        if (i > 0) g_string_append_c(s, ';');
        gint place = gtk_side_pick(5) - 1;
        if (place < 0) g_string_append_printf(s, "%s=p", GTK_SIDE_SOME(TOOL_KEYS));
        else g_string_append_printf(s, "%s=e%d", GTK_SIDE_SOME(TOOL_KEYS), place);
    }
    return g_string_free(s, FALSE);
}

/* ------------------------------------------------------------------------- */
/* Steps                                                                     */
/* ------------------------------------------------------------------------- */

/* Each case of step() with its weight */
static const gint STEP_WEIGHTS[24] = {1, 1, 1, 2, 2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 1, 2, 2, 2, 1, 3, 3, 1, 1, 1};

static void step(GString* s) {
    gint total = 0;
    for (gint i = 0; i < 24; i++) total += STEP_WEIGHTS[i];
    gint pick = gtk_side_pick(total), what = 0;
    while (pick >= STEP_WEIGHTS[what]) pick -= STEP_WEIGHTS[what++];
    g_string_append_printf(s, "step %d: ", what);
    switch (what) {
    case 0: {
        gchar* t = CALL(editor_layout_capture)(gtk_side_pick(10) == 0 ? NULL : app);
        g_string_append_printf(s, "capture [%s]", t);
        g_free(last_capture);
        last_capture = t;
        break;
    }
    case 1: {
        gchar* t = CALL(editor_layout_capture_tools)(gtk_side_pick(10) == 0 ? NULL : app);
        g_string_append_printf(s, "tools [%s]", t);
        g_free(t);
        break;
    }
    case 2: {
        gchar* shape = random_shape();
        g_string_append_printf(s, "counts files %u terms %u wanted(%s) %u", CALL(editor_layout_file_count)(app),
                               CALL(editor_layout_terminal_count)(app), shape != NULL ? shape : "NULL",
                               CALL(editor_layout_wanted_terminals)(shape));
        g_string_append_printf(s, " null %u %u", CALL(editor_layout_file_count)(NULL),
                               CALL(editor_layout_terminal_count)(NULL));
        g_free(shape);
        break;
    }
    case 3:
    case 4:
    case 5: {
        gchar* shape = random_shape();
        g_string_append_printf(s, "apply [%s]", shape != NULL ? shape : "NULL");
        CALL(editor_layout_apply)(gtk_side_pick(15) == 0 ? NULL : app, shape);
        g_free(shape);
        break;
    }
    case 6:
    case 7:
    case 8: {
        gchar* shape = random_shape();
        gchar* tools = random_tools();
        gboolean with = gtk_side_pick(3) != 0;
        g_string_append_printf(s, "apply spare %d [%s] tools [%s]", with, shape != NULL ? shape : "NULL",
                               tools != NULL ? tools : "NULL");
        CALL(editor_layout_apply_spare)(app, shape, with ? spare : NULL, tools);
        g_free(shape);
        g_free(tools);
        break;
    }
    case 9: {
        gchar* tools = random_tools();
        g_string_append_printf(s, "place tools [%s]", tools != NULL ? tools : "NULL");
        CALL(editor_layout_place_tools)(gtk_side_pick(10) == 0 ? NULL : app, tools);
        g_free(tools);
        break;
    }
    case 10:
    case 11: {
        gint k = gtk_side_pick(2);
        g_string_append_printf(s, "snapshot %d", k);
        CALL(editor_snapshot_free)(slots[k]);
        slots[k] = CALL(editor_layout_snapshot)(app);
        break;
    }
    case 12:
    case 13: {
        gint k = gtk_side_pick(2);
        gboolean with = gtk_side_pick(2);
        g_string_append_printf(s, "restore %d spare %d", k, with);
        CALL(editor_layout_restore)(gtk_side_pick(15) == 0 ? NULL : app, slots[k], with ? spare : NULL);
        break;
    }
    case 14: {
        gint a = gtk_side_pick(3), b = gtk_side_pick(3);
        const EditorSnapshot* sa = a < 2 ? slots[a] : NULL;
        const EditorSnapshot* sb = b < 2 ? slots[b] : NULL;
        g_string_append_printf(s, "same %d %d: %d", a, b, CALL(editor_snapshot_same_panes)(sa, sb));
        break;
    }
    case 15: { /* a tab moved */
        EditorTab* t = some_tab();
        GtkNotebook* nb = some_notebook(TRUE);
        if (t != NULL && nb != NULL) {
            g_string_append_printf(s, "move %s", id_of(t->container));
            editor_move_tab_to(app, t, nb, -1, gtk_side_pick(2));
        }
        break;
    }
    case 16:
    case 17:
        g_string_append(s, "add ");
        add_something(s);
        break;
    case 18: { /* a tab closed */
        EditorTab* t = some_tab();
        if (t != NULL) {
            g_string_append_printf(s, "close %s", id_of(t->container));
            editor_close_tab(app, t);
        }
        break;
    }
    case 19: { /* a terminal into the spare array, or one dropped */
        if (gtk_side_pick(3) == 0 && spare->len > 0) {
            guint i = gtk_side_pick(spare->len);
            g_string_append_printf(s, "drop %s", id_of(g_ptr_array_index(spare, i)));
            g_ptr_array_remove_index(spare, i);
            break;
        }
        GtkWidget* v = some_terminal();
        if (v != NULL) {
            g_string_append_printf(s, "detach %s", id_of(v));
            GtkWidget* got = terminal_detach_tab(v);
            if (got != NULL) g_ptr_array_add(spare, got);
        }
        break;
    }
    case 20: { /* a page to the front, the focus elsewhere */
        GtkNotebook* nb = some_notebook(TRUE);
        if (nb != NULL && gtk_notebook_get_n_pages(nb) > 0) {
            gint p = gtk_side_pick(gtk_notebook_get_n_pages(nb));
            g_string_append_printf(s, "front %d", p);
            gtk_notebook_set_current_page(nb, p);
        }
        EditorTab* t = gtk_side_pick(4) ? some_tab() : NULL;
        g_string_append_printf(s, " last %s", t != NULL ? id_of(t->container) : "null");
        app->last_focused_editor = t;
        break;
    }
    case 21: { /* a split */
        GtkNotebook* nb = some_notebook(FALSE);
        if (nb != NULL) {
            gboolean v = gtk_side_pick(2);
            GtkWidget* got = editor_notebook_split(app, nb, v);
            g_string_append_printf(s, "split %d %s", v, got != NULL ? "made" : "refused");
        }
        break;
    }
    case 22: {
        gint wd = 400 + gtk_side_pick(700), ht = gtk_side_pick(4) == 0 ? 60 : 300 + gtk_side_pick(400);
        gtk_window_set_default_size(GTK_WINDOW(win), wd, ht);
        g_string_append_printf(s, "size %dx%d", wd, ht);
        gtk_side_wait(win, 60);
        break;
    }
    default:
        app->editor_dedicated = gtk_side_pick(4) != 0;
        g_string_append_printf(s, "dedicated %d", app->editor_dedicated);
        break;
    }
    g_string_append_c(s, '\n');
}

static void setup_shell(void) {
    gchar* fake = g_build_filename(gtk_side_dir, C ? "shell0" : "shell1", NULL);
    g_file_set_contents(fake, "#!/bin/sh\nexec sleep 600\n", -1, NULL);
    g_chmod(fake, 0755);
    g_setenv("SHELL", fake, TRUE);
    g_free(fake);
}

static void run(guint rounds) {
    setup_shell();
    alive = g_ptr_array_new();
    for (guint r = 0; r < rounds; r++) {
        app = g_new0(AppData, 1);
        app->base_dir = g_strdup(gtk_side_dir);
        app->num_workspaces = 1;
        app->current_ws = 0;
        app->default_editor_mode = EDITOR_MODE_NOTEPAD;
        app->text_view = gtk_text_view_new();
        app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
        app->notebook = gtk_notebook_new();
        GtkWidget* prev = gtk_label_new("preview");
        set_id(prev, "preview");
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), prev, gtk_label_new("Preview"));
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->viewer_box, TRUE);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        gtk_box_append(GTK_BOX(app->viewer_box), app->text_view);
        app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->editor_box, TRUE);
        gtk_widget_set_vexpand(app->editor_box, TRUE);
        app->term_scroll = gtk_scrolled_window_new();
        gtk_widget_set_size_request(app->term_scroll, 150, -1);
        /* The other panels of fixed widths: the panel's width never waits
         * on their content (tab labels) */
        gtk_widget_set_hexpand(app->viewer_box, FALSE);
        GtkWidget* viewer_scroll = gtk_scrolled_window_new();
        gtk_widget_set_size_request(viewer_scroll, 200, -1);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(viewer_scroll), app->viewer_box);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_append(GTK_BOX(box), viewer_scroll);
        gtk_box_append(GTK_BOX(box), app->editor_box);
        gtk_box_append(GTK_BOX(box), app->term_scroll);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 900, 500);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
        app->window = GTK_WINDOW(win);
        terminal_init(app, app->term_scroll);
        terminal_workspace_init(app, &app->workspaces[0]);
        gtk_window_present(GTK_WINDOW(win));
        spare = g_ptr_array_new_with_free_func(g_object_unref);
        pages = g_ptr_array_new_with_free_func(g_object_unref);
        gtk_side_set_state(settle_state, NULL);

        GString* s = g_string_new(NULL);
        app->editor_dedicated = gtk_side_pick(4) != 0;
        if (gtk_side_pick(5) != 0) {
            GtkWidget* root = editor_notebook_new(app);
            gtk_box_append(GTK_BOX(app->editor_box), root);
            app->editor_notebook = root;
            gint splits = gtk_side_pick(4);
            for (gint i = 0; i < splits; i++) {
                GtkNotebook* nb = some_notebook(FALSE);
                if (nb != NULL) editor_notebook_split(app, nb, gtk_side_pick(2));
            }
        }
        gint n = gtk_side_pick(9);
        for (gint i = 0; i < n; i++) add_something(s);
        EditorTab* last = gtk_side_pick(4) ? some_tab() : NULL;
        app->last_focused_editor = last;
        gtk_side_wait(win, 60);
        g_string_append_c(s, '\n');
        state(s);
        gchar* label = g_strdup_printf("round %u start", r);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 8 + gtk_side_pick(16);
        for (gint k = 0; k < steps; k++) {
            g_string_truncate(s, 0);
            step(s);
            gtk_side_settle(win);
            state(s);
            label = g_strdup_printf("round %u step %d", r, k);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        for (gint k = 0; k < 2; k++) {
            CALL(editor_snapshot_free)(slots[k]);
            slots[k] = NULL;
        }
        g_clear_pointer(&last_capture, g_free);
        gtk_side_set_state(NULL, NULL);
        editor_free_tabs(app, app->editors, TRUE);
        app->editors = NULL;
        app->workspaces[0].editors = NULL;
        g_ptr_array_unref(spare);
        gtk_window_destroy(GTK_WINDOW(win));
        app->term_scroll = NULL;
        gtk_side_wait(NULL, 30);
        g_ptr_array_unref(pages);
        terminal_free(app);
        g_object_unref(app->buffer);
        g_free(app->base_dir);
        /* app kept: idle callbacks of the editor may still point to it */
        while (alive->len > 0) {
            g_object_weak_unref(g_ptr_array_index(alive, 0), on_finalized, NULL);
            g_ptr_array_remove_index(alive, 0);
        }
        next_id = 0;
        next_buffer = 0;
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_layout", run);
}

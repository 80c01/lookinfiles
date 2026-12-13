/* Differential test of layout_switcher (tools/rust_difftest.sh
 * src/workspace/layout_switcher.c), on the frame of gtk_side.h; each side
 * its own HOME and configuration (layouts.ini the side's own).
 *
 * Each side: the world of diff_layouts.c (the preview notebook, the editor
 * panel, the terminal panel with VTE terminals whose "shell" is a fake that
 * waits, a dialog overlay; the real editor, terminal, tagbar, tool tab,
 * editor_layout and layouts modules) and the top-bar layout button, shown or
 * not. workspace.c (C) is replaced: workspace_switch() and
 * workspace_show_panels() record their calls (-Wl,--wrap). The preview
 * delay (120 ms) is the harness's (g_timeout_add() wrapped): it fires at
 * chosen steps, never by the clock. Each round a fresh AppData with two
 * workspaces, the panel dedicated or not, editor tabs (a grid for Auto),
 * terminals, tool pages, at times a layouts.ini, the Auto rules of the
 * preferences at random.
 *
 * Random steps: layout_switcher_show() (Alt+L: opens, or the next row when
 * open; without the button mapped: the Edit Layouts dialog, dismissed by a
 * timeout; NULL app, out-of-range workspace), a row selected, the pointer
 * moved over a row (the motion controller), the preview delay fired, a row
 * activated (applied), Edit Layouts… clicked (the dialog after closing,
 * dismissed), the popover closed (Escape: the start put back), keys in the
 * popover (Alt+L, Ctrl+Q, others), the world changed (tabs, terminals, the
 * focus, layouts.ini, the button shown or hidden), a wait.
 * Compared after each step: the popover (made, shown, its rows dumped:
 * titles, summaries, separators; the selected row), the focus, the
 * workspace's panels, the panel tree, the preview notebook, the terminal
 * panes, the tool pages, preview active, the wrapped calls, the events
 * (Ctrl+Q's APP_EVENT_QUIT), the dialogs seen (dumped), every message
 * logged (the side's HOME masked).
 *
 * Popovers are made without autohide (gtk_popover_new() wrapped): the focus
 * taken by another window of the display never closes the switcher.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=workspace_switch -Wl,--wrap=workspace_show_panels
 *        -Wl,--wrap=g_timeout_add -Wl,--wrap=gtk_popover_new"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "workspace/layout_switcher.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "terminal/terminal.h"
#include "terminal/terminal_private.h"
#include "widgets/dialog.h"
#include "workspace/editor_layout.h"
#include "workspace/layout_store.h"
#include "workspace/layouts.h"
#include "gtk_side.h"

void c_layout_switcher_show(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define ID_KEY "harness-id"
#define FRAC_KEY "term-paned-frac"

static AppData* app;
static GtkWidget* win;
static GString* events;
static GPtrArray* pages; /* pages made (a ref each) */
static GtkWidget* button;
static GtkWidget* button_box;
static gint next_id, next_buffer;

/* ------------------------------------------------------------------------- */
/* Wraps and events                                                          */
/* ------------------------------------------------------------------------- */

/* The preview delay (120 ms) under the harness's control: its source never
 * fires by itself (g_source_remove() works on it), fire_settle() runs the
 * pending ones at chosen steps, so that previews never depend on the
 * machine's speed. Other timeouts are GLib's. */
#define SETTLE_MS 120
guint __real_g_timeout_add(guint interval, GSourceFunc func, gpointer data);
guint __wrap_g_timeout_add(guint interval, GSourceFunc func, gpointer data);

typedef struct {
    guint id;
    GSourceFunc func;
    gpointer data;
} Pending;

static GArray* pending; /* of Pending */

static gboolean never(gpointer data) {
    (void)data;
    return G_SOURCE_CONTINUE;
}

guint __wrap_g_timeout_add(guint interval, GSourceFunc func, gpointer data) {
    if (interval != SETTLE_MS) return __real_g_timeout_add(interval, func, data);
    if (pending == NULL) pending = g_array_new(FALSE, FALSE, sizeof(Pending));
    Pending p = {__real_g_timeout_add(G_MAXINT, never, NULL), func, data};
    g_array_append_val(pending, p);
    return p.id;
}

/* Run the settle timeouts still pending (not those they add) */
static gint fire_settle(void) {
    if (pending == NULL) return 0;
    GArray* now = pending;
    pending = NULL;
    gint fired = 0;
    for (guint i = 0; i < now->len; i++) {
        Pending* p = &g_array_index(now, Pending, i);
        if (g_main_context_find_source_by_id(NULL, p->id) == NULL) continue; /* removed */
        g_source_remove(p->id);
        p->func(p->data);
        fired++;
    }
    g_array_unref(now);
    return fired;
}

/* Drop the timeouts left at the end of a round */
static void drop_settle(void) {
    if (pending == NULL) return;
    for (guint i = 0; i < pending->len; i++) {
        Pending* p = &g_array_index(pending, Pending, i);
        if (g_main_context_find_source_by_id(NULL, p->id) != NULL) g_source_remove(p->id);
    }
    g_array_set_size(pending, 0);
}

G_GNUC_UNUSED static gint settle_pending(void) {
    gint n = 0;
    for (guint i = 0; pending != NULL && i < pending->len; i++) {
        if (g_main_context_find_source_by_id(NULL, g_array_index(pending, Pending, i).id) != NULL) n++;
    }
    return n;
}

/* Popovers that do not hide by themselves: an autohide popover closes when
 * its window loses the focus, which another window of the display (the
 * other side, another seed) can take at any moment; the harness closes it
 * (Escape, a row, a key) */
GtkWidget* __real_gtk_popover_new(void);
GtkWidget* __wrap_gtk_popover_new(void);
GtkWidget* __wrap_gtk_popover_new(void) {
    GtkWidget* p = __real_gtk_popover_new();
    gtk_popover_set_autohide(GTK_POPOVER(p), FALSE);
    return p;
}

void __wrap_workspace_switch(AppData* a, gint idx);
void __wrap_workspace_switch(AppData* a, gint idx) {
    g_string_append_printf(events, "[switch %d %d]", a == app, idx);
}

void __wrap_workspace_show_panels(AppData* a);
void __wrap_workspace_show_panels(AppData* a) {
    g_string_append_printf(events, "[show panels %d]", a == app);
}

static void on_layout_changed(AppData* a) {
    g_string_append_printf(events, "[layout changed %d]", a == app);
}

static void on_chrome(AppData* a) {
    g_string_append_printf(events, "[chrome %d]", a == app);
}

/* text with the side's HOME as "~" */
static gchar* masked(const gchar* text) {
    const gchar* home = g_get_home_dir();
    if (text == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(text, home, -1);
    gchar* out = g_strjoinv("~", parts);
    g_strfreev(parts);
    return out;
}

/* The phase of a scrolled window's pan gesture follows whether its content
 * can scroll at that moment (GTK, timing): not compared */
static void scrub(GString* s) {
    static const gchar* const PAN[] = {"ctl:GtkGesturePan/0", "ctl:GtkGesturePan/1", "ctl:GtkGesturePan/2"};
    for (guint i = 0; i < G_N_ELEMENTS(PAN); i++) g_string_replace(s, PAN[i], "ctl:GtkGesturePan/-", 0);
}

/* ------------------------------------------------------------------------- */
/* The world's dump (as in diff_editor_layout.c)                             */
/* ------------------------------------------------------------------------- */

static const gchar* id_of(GtkWidget* w) {
    if (w == NULL) return "null";
    const gchar* id = g_object_get_data(G_OBJECT(w), ID_KEY);
    if (id == NULL) {
        gboolean term = g_type_is_a(G_OBJECT_TYPE(w), VTE_TYPE_TERMINAL);
        gchar* n = g_strdup_printf("%s%d", term ? "T" : "u", ++next_id);
        g_object_set_data_full(G_OBJECT(w), ID_KEY, n, g_free);
        id = n;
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

static void describe_page(GString* s, GtkWidget* p) {
    EditorTab* t = tab_of(p);
    const gchar* key = editor_page_layout_key(p);
    if (key != NULL && g_object_get_data(G_OBJECT(p), ID_KEY) == NULL) {
        g_string_append_printf(s, "tool:%s", key); /* a real tool tab */
        return;
    }
    g_string_append(s, id_of(p));
    if (t != NULL) {
        const gchar* b = g_object_get_data(G_OBJECT(t->buffer), ID_KEY);
        if (b == NULL) {
            gchar* n = g_strdup_printf("b%d", ++next_buffer);
            g_object_set_data_full(G_OBJECT(t->buffer), ID_KEY, n, g_free);
            b = n;
        }
        g_string_append_printf(s, "/%s", b);
    }
    if (key != NULL) g_string_append_printf(s, ":%s", key);
}

static void dump_notebook(GString* s, GtkNotebook* nb) {
    g_string_append_printf(s, "nb%s cur %d [", GTK_WIDGET(nb) == app->editor_notebook ? "(editor_notebook)" : "",
                           gtk_notebook_get_current_page(nb));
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
        g_string_append_printf(s, "paned %s frac %s%.4f\n",
                               gtk_orientable_get_orientation(GTK_ORIENTABLE(w)) == GTK_ORIENTATION_VERTICAL ? "V" : "H",
                               frac != NULL ? "" : "-", frac != NULL ? *frac : 0.0);
        dump_tree(s, gtk_paned_get_start_child(GTK_PANED(w)), depth + 1);
        dump_tree(s, gtk_paned_get_end_child(GTK_PANED(w)), depth + 1);
        return;
    }
    if (GTK_IS_BOX(w)) {
        g_string_append(s, "box\n");
        for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
            dump_tree(s, c, depth + 1);
        }
        return;
    }
    g_string_append_printf(s, "%s %s\n", G_OBJECT_TYPE_NAME(w), id_of(w));
}

G_GNUC_UNUSED static void dump_layout(GString* s, const SavedLayout* l) {
    if (l == NULL) {
        g_string_append(s, "(no layout)\n");
        return;
    }
    gchar* summary = saved_layout_summary(l);
    g_string_append_printf(s,
                           "layout [%s] files %d preview %d term %d dedicated %d left %d stacked %d fracs %.4f %.4f "
                           "%.4f terminals [%s] splits [%s] tools [%s] tagbars %d %d %d width %d as_is %d (%s)\n",
                           l->name, l->files_vis, l->preview_vis, l->term_vis, l->editor_dedicated, l->editor_left,
                           l->stacked, l->main_frac, l->right_frac, l->editor_frac, l->terminals, l->editor_splits,
                           l->tool_tabs, l->tagbars, l->editor_tagbar, l->preview_tagbar, l->tagbar_width,
                           l->editor_tagbar_as_is, summary);
    g_free(summary);
}

G_GNUC_UNUSED static void append_file(GString* s, const gchar* what, gchar* path) {
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) text = g_strdup("(none)");
    gchar* m = masked(text);
    g_string_append_printf(s, "%s:\n%s\n", what, m);
    g_free(m);
    g_free(text);
    g_free(path);
}


static void on_quit(AppData* a) {
    g_string_append_printf(events, "[quit %d]", a == app);
}

static GtkWidget* find_popover(void) {
    if (button == NULL) return NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(button); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
}

/* A closed switcher finishes in an idle (the panels put back or a layout
 * applied, then the Edit Layouts dialog, answered by the driver): wait for
 * it, however late it runs, so that it never lands in a later step */
static void finish_closed(void) {
    GtkWidget* pop;
    for (gint k = 0; k < 1000 && (pop = find_popover()) != NULL && !gtk_widget_get_visible(pop); k++) {
        gtk_side_wait(win, 10);
    }
}

static GtkListBox* popover_list(GtkWidget* pop) {
    return pop != NULL ? GTK_LIST_BOX(widget_dump_nth(pop, GTK_TYPE_LIST_BOX, 0)) : NULL;
}

static gint row_count(GtkListBox* list) {
    gint n = 0;
    while (list != NULL && gtk_list_box_get_row_at_index(list, n) != NULL) n++;
    return n;
}

static void state(GString* s) {
    const VirtualLayout* ws = &app->workspaces[app->current_ws];
    g_string_append_printf(s, "ws %d: files %d preview %d term %d dedicated %d first %d orient %d fracs %.4f %.4f %.4f\n",
                           app->current_ws, ws->files_vis, ws->preview_vis, ws->term_vis, ws->editor_dedicated,
                           ws->editor_first, ws->right_orient, ws->main_frac, ws->right_frac, ws->editor_frac);
    g_string_append_printf(s, "app dedicated %d tagbar %d preview_tagbar %d width %d active %d\npanel:\n",
                           app->editor_dedicated, app->settings.tagbar, app->settings.preview_tagbar,
                           app->editor_tagbar_width, layouts_preview_active());
    for (GtkWidget* c = gtk_widget_get_first_child(app->editor_box); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        dump_tree(s, c, 1);
    }
    g_string_append(s, "preview: ");
    dump_notebook(s, GTK_NOTEBOOK(app->notebook));
    g_string_append(s, "\nterminals:\n");
    dump_tree(s, terminal_workspace_box(ws), 1);
    g_string_append_printf(s, "tools: problems %d refs %d search %d build %d deep %d debug %d\n",
                           app->problems_page != NULL, app->refs_page != NULL, app->search_page != NULL,
                           app->build_page != NULL, app->deep_search_page != NULL, app->debug_page != NULL);
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(win));
    GtkWidget* pop = find_popover();
    gboolean in_pop = focus != NULL && pop != NULL && gtk_widget_is_ancestor(focus, pop);
    g_string_append_printf(s, "focus %s\n", focus == NULL ? "none" : in_pop ? G_OBJECT_TYPE_NAME(focus) : id_of(focus));
    if (pop != NULL) {
        GtkListBox* list = popover_list(pop);
        GtkListBoxRow* sel = list != NULL ? gtk_list_box_get_selected_row(list) : NULL;
        gchar* d = widget_dump(pop);
        gchar* m = masked(d);
        g_string_append_printf(s, "popover shown %d selected %d\n%s", gtk_widget_get_visible(pop),
                               sel != NULL ? gtk_list_box_row_get_index(sel) : -1, m);
        g_free(m);
        g_free(d);
        for (gint i = 0; i < row_count(list); i++) {
            GtkWidget* h = gtk_list_box_row_get_header(gtk_list_box_get_row_at_index(list, i));
            if (h != NULL) g_string_append_printf(s, "header before %d\n", i);
        }
    } else {
        g_string_append(s, "no popover\n");
    }
}

static gchar* settle_state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    state(s);
    g_string_append_printf(s, "events %s pending %d\n", events->str, settle_pending());
    return g_string_free(s, FALSE);
}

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

static void add_something(GString* s) {
    GtkNotebook* nb = some_notebook(TRUE);
    if (nb == NULL) nb = GTK_NOTEBOOK(app->notebook);
    gint what = gtk_side_pick(8);
    if (what <= 2) {
        EditorTab* t = editor_open_untitled(app, nb, EDITOR_MODE_NOTEPAD);
        if (t != NULL) set_id(t->container, "t");
        g_string_append_printf(s, "tab %s; ", t != NULL ? id_of(t->container) : "none");
    } else if (what == 3) {
        EditorTab* from = some_tab();
        GtkNotebook* to = some_notebook(FALSE);
        EditorTab* t = from != NULL && to != NULL ? editor_add_view(app, from, to) : NULL;
        if (t != NULL) set_id(t->container, "t");
        g_string_append_printf(s, "view %s; ", t != NULL ? id_of(t->container) : "none");
    } else if (what == 4) {
        GtkNotebook* to = some_notebook(FALSE);
        if (to != NULL) g_string_append_printf(s, "terminal %s; ", id_of(terminal_add_tab(app, to)));
    } else if (what == 5) {
        term_spawn_pane(app, gtk_side_pick(2));
        g_string_append(s, "pane; ");
    } else if (what == 6) { /* a tool-like page of the harness */
        GtkWidget* p = gtk_label_new("tool");
        set_id(p, "k");
        editor_page_set_movable(p);
        editor_page_set_layout_key(p, "harness");
        g_ptr_array_add(pages, g_object_ref_sink(p));
        gtk_notebook_append_page(nb, p, gtk_label_new("Tool"));
        g_string_append_printf(s, "tool %s; ", id_of(p));
    } else {
        GtkWidget* p = gtk_label_new("other");
        set_id(p, "o");
        editor_page_set_movable(p);
        g_ptr_array_add(pages, g_object_ref_sink(p));
        gtk_notebook_append_page(nb, p, gtk_label_new("Other"));
        g_string_append_printf(s, "other %s; ", id_of(p));
    }
}

/* ------------------------------------------------------------------------- */
/* Layouts                                                                   */
/* ------------------------------------------------------------------------- */

static const gchar* const SPLITS[] = {"", "[0]", "[0,t]", "H:0.500([0],[t])", "V:0.300([0],[0,o])",
                                      "H:0.600(V:0.500([0],[t,t]),[0])", "[t,t]", "garbage(", "[o]"};
static const gchar* const TERMS[] = {"", "T", "T2", "H:0.500(T,T)", "V:0.400(T2,H:0.300(T,T))", "x("};
static const gchar* const TOOLS[] = {"", "problems=p", "build=e0", "problems=e1;references=p", "deep-search=p;debug=e0",
                                     "search=e2", "debug=p", "bad"};
static const gchar* const NAMES[] = {"Mine", "Code", "Default", "default", "Été", ""};

static gchar* maybe(const gchar* const* list, gint n) {
    return gtk_side_pick(10) == 0 ? NULL : g_strdup(list[gtk_side_pick(n)]);
}

G_GNUC_UNUSED static SavedLayout* random_layout(void) {
    SavedLayout* l = saved_layout_new(GTK_SIDE_SOME(NAMES));
    l->files_vis = gtk_side_pick(2);
    l->preview_vis = gtk_side_pick(2);
    l->term_vis = gtk_side_pick(2);
    l->editor_dedicated = gtk_side_pick(3) != 0;
    l->editor_left = gtk_side_pick(2);
    l->stacked = gtk_side_pick(2);
    l->main_frac = gtk_side_pick(4) / 4.0;
    l->right_frac = gtk_side_pick(10) / 10.0;
    l->editor_frac = gtk_side_pick(10) / 10.0;
    g_free(l->terminals);
    l->terminals = maybe(TERMS, G_N_ELEMENTS(TERMS));
    g_free(l->editor_splits);
    l->editor_splits = maybe(SPLITS, G_N_ELEMENTS(SPLITS));
    g_free(l->tool_tabs);
    l->tool_tabs = maybe(TOOLS, G_N_ELEMENTS(TOOLS));
    l->tagbars = gtk_side_pick(2);
    l->editor_tagbar = gtk_side_pick(2);
    l->preview_tagbar = gtk_side_pick(2);
    l->tagbar_width = gtk_side_pick(3) == 0 ? 0 : 100 + gtk_side_pick(200);
    l->editor_tagbar_as_is = gtk_side_pick(2);
    return l;
}


static void write_layouts_file(GString* s) {
    static const gchar* const FILES[] = {
        "",
        "[Default]\nExplorer=false\nPreview=true\nTerminal=true\n",
        "[Layout Mine]\nExplorer=true\nPreview=false\nTerminal=true\nTerminals=T2\n\n[Layout Other]\nPreview=true\n",
        "[Layout Code]\nExplorer=true\nEditor=true\nEditorSplits=H:0.500([0],[t])\n",
        "garbage\n[",
        "[Layout 1]\nName=Mine\nExplorer=false\nPreview=true\nTerminal=true\nTerminalPanes=H:0.500(T,T)\n"
        "TerminalBelow=true\n\n[Layout 2]\nName=Code\nEditorPanel=true\nEditorSplits=H:0.500([0],[0,t])\n"
        "ToolTabs=problems=e1;build=p\nEditorTagbar=true\nTagbarWidth=180\n\n[Default]\nTerminal=true\n"
        "TerminalPanes=T2\n",
        "[Layout 1]\nName=Focus\nExplorer=false\nPreview=false\n\n[Layout 2]\nName=Default\n",
        "[Layout 1]\nName=Auto\nExplorer=false\nTerminal=true\n",
    };
    gchar* path = layout_store_default_path();
    gint k = gtk_side_pick(G_N_ELEMENTS(FILES) + 1);
    if (k == G_N_ELEMENTS(FILES)) {
        g_unlink(path);
        g_string_append(s, "layouts.ini removed; ");
    } else {
        gchar* dir = g_path_get_dirname(path);
        g_mkdir_with_parents(dir, 0700);
        g_free(dir);
        g_file_set_contents(path, FILES[k], -1, NULL);
        g_string_append_printf(s, "layouts.ini %d; ", k);
    }
    g_free(path);
}

/* ------------------------------------------------------------------------- */
/* Dialogs                                                                   */
/* ------------------------------------------------------------------------- */

static GtkWidget* find_dialog(void) {
    GtkWidget* stack[512];
    gint n = 0;
    stack[n++] = gtk_window_get_child(GTK_WINDOW(win));
    GtkWidget* found = NULL;
    while (n > 0) {
        GtkWidget* w = stack[--n];
        if (w == NULL) continue;
        if (APP_IS_DIALOG(w) && gtk_widget_get_visible(w)) found = w;
        for (GtkWidget* c = gtk_widget_get_last_child(w); c != NULL && n < 512; c = gtk_widget_get_prev_sibling(c)) {
            stack[n++] = c;
        }
    }
    return found;
}

/* The Edit Layouts dialog (from Edit Layouts… or without the button):
 * dumped, then closed or dismissed */
static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gchar* dump = widget_dump(dialog);
    gchar* m = masked(dump);
    g_string_append_printf(events, "\n[dialog\n%s]", m);
    g_free(m);
    g_free(dump);
    if (gtk_side_pick(2)) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CLOSE);
    else app_dialog_dismiss_top(GTK_WINDOW(win));
    return G_SOURCE_CONTINUE;
}


/* ------------------------------------------------------------------------- */
/* Steps                                                                     */
/* ------------------------------------------------------------------------- */

static gboolean emit_key(GtkWidget* pop, guint keyval, GdkModifierType mods) {
    GListModel* ctls = gtk_widget_observe_controllers(pop);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(ctls); i++) {
        GObject* c = g_list_model_get_item(ctls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) { /* handled by any of them (the popover has its own) */
            gboolean one = FALSE;
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &one);
            handled |= one;
        }
        g_object_unref(c);
    }
    g_object_unref(ctls);
    return handled;
}

static void emit_motion(GtkListBox* list, gint k) {
    GtkListBoxRow* row = gtk_list_box_get_row_at_index(list, k);
    graphene_rect_t r;
    if (row == NULL || !gtk_widget_compute_bounds(GTK_WIDGET(row), GTK_WIDGET(list), &r)) return;
    GListModel* ctls = gtk_widget_observe_controllers(GTK_WIDGET(list));
    for (guint i = 0; i < g_list_model_get_n_items(ctls); i++) {
        GObject* c = g_list_model_get_item(ctls, i);
        if (GTK_IS_EVENT_CONTROLLER_MOTION(c)) {
            g_signal_emit_by_name(c, gtk_side_pick(3) == 0 ? "enter" : "motion", 5.0,
                                  (gdouble)(r.origin.y + r.size.height / 2));
        }
        g_object_unref(c);
    }
    g_object_unref(ctls);
}

static void step(GString* s) {
    gint what = gtk_side_pick(20);
    GtkWidget* pop = find_popover();
    /* Most steps need the switcher open: show it often while it is closed */
    if (pop == NULL && what > 2 && gtk_side_pick(3) != 0) what = 2;
    GtkListBox* list = popover_list(pop);
    gint rows = row_count(list);
    g_string_append_printf(s, "step %d: ", what);
    switch (what) {
    case 0:
    case 1:
    case 2: {
        gint who = gtk_side_pick(10);
        g_string_append_printf(s, "show %d", who);
        if (who == 0) {
            CALL(layout_switcher_show)(NULL);
        } else if (who == 1) {
            gint keep = app->current_ws;
            app->current_ws = app->num_workspaces;
            CALL(layout_switcher_show)(app);
            app->current_ws = keep;
        } else {
            CALL(layout_switcher_show)(app);
        }
        break;
    }
    case 3:
    case 4:
    case 5:
        if (rows > 0) {
            gint k = gtk_side_pick(rows);
            g_string_append_printf(s, "select %d", k);
            gtk_list_box_select_row(list, gtk_list_box_get_row_at_index(list, k));
            if (gtk_side_pick(2)) g_string_append_printf(s, " fired %d", fire_settle());
        }
        break;
    case 6:
        if (rows > 0) {
            gint k = gtk_side_pick(rows);
            g_string_append_printf(s, "motion %d", k);
            emit_motion(list, k);
        }
        break;
    case 7:
        if (rows > 0 && gtk_side_pick(2)) { /* back to the current row (after a preview) */
            g_string_append(s, "current ");
            gtk_list_box_select_row(list, gtk_list_box_get_row_at_index(list, 0));
        }
        /* fall through */
    case 8:
        g_string_append_printf(s, "fired %d", fire_settle());
        break;
    case 9:
        if (rows > 0) {
            gint k = gtk_side_pick(rows);
            g_string_append_printf(s, "activate %d", k);
            g_signal_emit_by_name(gtk_list_box_get_row_at_index(list, k), "activate");
        }
        break;
    case 10:
        if (pop != NULL) {
            GtkWidget* edit = widget_dump_nth(pop, GTK_TYPE_BUTTON, 0);
            g_string_append(s, "edit");
            /* "clicked" itself: an activated GtkButton clicks after a timeout */
            if (edit != NULL) g_signal_emit_by_name(edit, "clicked");
        }
        break;
    case 11:
        if (pop != NULL) {
            g_string_append(s, "escape");
            gtk_popover_popdown(GTK_POPOVER(pop));
        }
        break;
    case 12:
        if (pop != NULL) {
            static const guint KEYS[] = {GDK_KEY_l, GDK_KEY_L, GDK_KEY_q, GDK_KEY_Q, GDK_KEY_x};
            static const GdkModifierType MODS[] = {GDK_ALT_MASK, GDK_CONTROL_MASK, 0, GDK_ALT_MASK | GDK_SHIFT_MASK,
                                                   GDK_CONTROL_MASK | GDK_SHIFT_MASK};
            guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
            GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
            g_string_append_printf(s, "key %u %d -> %d", key, mods, emit_key(pop, key, mods));
        }
        break;
    case 13:
        g_string_append(s, "add ");
        add_something(s);
        break;
    case 14:
        g_string_append(s, "file ");
        write_layouts_file(s);
        break;
    case 15:
        if (pop == NULL) {
            gboolean shown = !gtk_widget_get_visible(button);
            gtk_widget_set_visible(button, shown);
            g_string_append_printf(s, "button %d", shown);
        }
        break;
    case 16: {
        EditorTab* t = some_tab();
        if (t != NULL && pop == NULL) {
            g_string_append_printf(s, "focus %s", id_of(t->container));
            gtk_widget_grab_focus(GTK_WIDGET(t->view));
        }
        break;
    }
    case 17:
        app->settings.auto_terminal = gtk_side_pick(3);
        app->settings.auto_preview = gtk_side_pick(3);
        app->settings.auto_tagbar = gtk_side_pick(3);
        app->settings.auto_terminal_place = gtk_side_pick(3);
        g_string_append_printf(s, "auto %d %d %d %d", app->settings.auto_terminal, app->settings.auto_preview,
                               app->settings.auto_tagbar, app->settings.auto_terminal_place);
        break;
    default:
        g_string_append(s, "wait");
        gtk_side_wait(win, 60);
        break;
    }
    g_string_append_c(s, '\n');
}

static void setup_shell(void) {
    gchar* fake = g_build_filename(g_get_home_dir(), "shell", NULL);
    g_file_set_contents(fake, "#!/bin/sh\nexec sleep 600\n", -1, NULL);
    g_chmod(fake, 0755);
    g_setenv("SHELL", fake, TRUE);
    g_free(fake);
}

static void run(guint rounds) {
    setup_shell();
    events = g_string_new(NULL);
    for (guint r = 0; r < rounds; r++) {
        app = g_new0(AppData, 1);
        app->base_dir = g_strdup(g_get_home_dir());
        app->num_workspaces = 2;
        app->current_ws = gtk_side_pick(2);
        app->default_editor_mode = EDITOR_MODE_NOTEPAD;
        app->text_view = gtk_text_view_new();
        app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
        app->notebook = gtk_notebook_new();
        GtkWidget* prev = gtk_label_new("preview");
        set_id(prev, "preview");
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), prev, gtk_label_new("Preview"));
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        gtk_box_append(GTK_BOX(app->viewer_box), app->text_view);
        GtkWidget* viewer_scroll = gtk_scrolled_window_new();
        gtk_widget_set_size_request(viewer_scroll, 200, -1);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(viewer_scroll), app->viewer_box);
        app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->editor_box, TRUE);
        gtk_widget_set_vexpand(app->editor_box, TRUE);
        app->term_scroll = gtk_scrolled_window_new();
        gtk_widget_set_size_request(app->term_scroll, 150, -1);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_append(GTK_BOX(box), viewer_scroll);
        gtk_box_append(GTK_BOX(box), app->editor_box);
        gtk_box_append(GTK_BOX(box), app->term_scroll);
        /* The top bar: the layout button */
        button_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        button = gtk_button_new_with_label("Layouts");
        set_id(button, "button");
        gtk_widget_set_halign(button, GTK_ALIGN_START);
        gtk_box_append(GTK_BOX(button_box), button);
        gtk_box_append(GTK_BOX(button_box), box);
        gtk_widget_set_visible(button, gtk_side_pick(6) != 0);
        app->layouts_btn = gtk_side_pick(10) != 0 ? button : NULL;
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 900, 500);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(button_box));
        app->window = GTK_WINDOW(win);
        app->main_paned = gtk_side_pick(2) ? box : NULL;
        terminal_init(app, app->term_scroll);
        for (gint w = 0; w < app->num_workspaces; w++) {
            VirtualLayout* ws = &app->workspaces[w];
            ws->files_vis = TRUE;
            ws->preview_vis = TRUE;
            ws->right_frac = 0.7;
            ws->editor_frac = 0.5;
            terminal_workspace_init(app, ws);
        }
        terminal_workspace_shown(app, &app->workspaces[app->current_ws]);
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout_changed);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_QUIT, on_quit);
        app->settings.auto_terminal = gtk_side_pick(3);
        app->settings.auto_terminal_place = gtk_side_pick(3);
        gtk_window_present(GTK_WINDOW(win));
        pages = g_ptr_array_new_with_free_func(g_object_unref);
        gtk_side_set_state(settle_state, NULL);
        /* Every dialog answered, whenever it opens (the Edit Layouts one
         * waits for the idle after closing, late under load) */
        guint driver = g_timeout_add(40, drive, NULL);

        GString* s = g_string_new(NULL);
        if (gtk_side_pick(3) != 0) write_layouts_file(s);
        app->editor_dedicated = gtk_side_pick(4) != 0;
        if (gtk_side_pick(4) != 0) {
            GtkWidget* root = editor_notebook_new(app);
            gtk_box_append(GTK_BOX(app->editor_box), root);
            app->editor_notebook = root;
            if (gtk_side_pick(2)) editor_notebook_split(app, GTK_NOTEBOOK(root), gtk_side_pick(2));
        }
        gint n = gtk_side_pick(7);
        for (gint i = 0; i < n; i++) add_something(s);
        gtk_side_wait(win, 60);
        g_string_append_c(s, '\n');
        state(s);
        gchar* label = g_strdup_printf("round %u start", r);
        scrub(s);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(events, 0);
        gint steps = 8 + gtk_side_pick(14);
        for (gint k = 0; k < steps; k++) {
            g_string_truncate(s, 0);
            step(s);
            finish_closed();
            gtk_side_settle(win);
            state(s);
            gchar* m = masked(events->str);
            g_string_append_printf(s, "events %s\n", m);
            g_free(m);
            g_string_truncate(events, 0);
            label = g_strdup_printf("round %u step %d", r, k);
            scrub(s);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        /* The switcher closed and finished before the world goes */
        GtkWidget* pop = find_popover();
        if (pop != NULL) {
            gtk_popover_popdown(GTK_POPOVER(pop));
            finish_closed();
            gtk_side_wait(win, 60);
        }
        g_source_remove(driver);
        drop_settle();
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        editor_free_tabs(app, app->editors, TRUE);
        app->editors = NULL;
        for (gint w = 0; w < app->num_workspaces; w++) app->workspaces[w].editors = NULL;
        gtk_window_destroy(GTK_WINDOW(win));
        app->term_scroll = NULL;
        button = NULL;
        gtk_side_wait(NULL, 30);
        g_ptr_array_unref(pages);
        terminal_free(app);
        app_events_free(app);
        g_object_unref(app->buffer);
        /* app kept: idle callbacks of the editor and tool tabs may still point to it */
        next_id = 0;
        next_buffer = 0;
        g_string_truncate(events, 0);
    }
}

int main(int argc, char** argv) {
    /* Each side its own HOME, data and configuration (both sides run at
     * once), emptied at its start */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "layout_switcher", run);
}

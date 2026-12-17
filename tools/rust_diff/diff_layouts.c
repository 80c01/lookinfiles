/* Differential test of layouts (tools/rust_difftest.sh
 * src/workspace/layouts.c), on the frame of gtk_side.h; each side its own
 * HOME and configuration (layouts.ini and settings.ini are the side's own).
 *
 * Each side: a window with the preview notebook (a fixed first page), the
 * editor panel and the terminal panel (terminal_init(): VTE terminals
 * whose "shell" is a fake that waits), a dialog overlay; the real editor,
 * terminal, tagbar and tool tab modules (Problems, References, Search,
 * Build, Deep Search, Debug open for real). workspace.c (C) is replaced:
 * workspace_switch() and workspace_show_panels() record their calls
 * (-Wl,--wrap). Each round a fresh AppData with two workspaces, the panel
 * dedicated or not with notebooks, editor tabs, terminals, tool pages; at
 * times a layouts.ini written (named layouts, a default, garbage).
 *
 * Random steps:
 * - layouts_capture() (every field of the layout compared);
 * - layouts_apply() of random layouts (panels, fractions, orientation, the
 *   editor panel's shape, terminals, tool tabs, tagbars; NULL and garbage
 *   texts) or of a capture;
 * - layouts_apply_panels() (NULL too);
 * - previews: layouts_preview_begin(), _show() of random layouts or NULL,
 *   _end() with a layout or NULL, layouts_preview_active();
 * - layouts_row_new(), layouts_list_separate_at() on a list of rows (the
 *   headers dumped), layouts_preset_title(), layouts_default_title();
 * - layouts_show_dialog() driven by a timeout: rows selected (none too), Save
 *   Current… (a name typed: empty, "Default", its case variants, a name
 *   taken, a preset's, a new one; Save, Cancel), the confirmations
 *   (Replace, Cancel), Delete / Reset Default, Apply, Close, dismissed;
 *   NULL app and an out-of-range workspace;
 * - the world changed: a tab added or moved, a terminal added, a tool page
 *   added, a real tool tab opened, the current workspace's panels changed
 *   by hand, the tagbar width (negative too).
 * Compared after each step: the return values, the workspace's recorded
 * panels, the panel tree (splits, saved shares, notebooks and their pages
 * in order), the preview notebook, the terminal panes, the tool pages
 * open, the tagbar settings and width, the files layouts.ini and
 * settings.ini, the wrapped calls, the events, the dialogs seen (dumped,
 * with their selected row and entry text),
 * every message logged (the side's HOME masked).
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=workspace_switch -Wl,--wrap=workspace_show_panels"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "workspace/layouts.h"
#include "core/app_events.h"
#include "code/code_problems.h"
#include "code/code_refs.h"
#include "core/settings_store.h"
#include "search/deep_search_tab.h"
#include "tasks/task_page.h"
#include "editor/editor.h"
#include "terminal/terminal.h"
#include "terminal/terminal_private.h"
#include "widgets/dialog.h"
#include "workspace/layout_store.h"
#include "gtk_side.h"

SavedLayout* c_layouts_capture(AppData* app, const gchar* name);
void c_layouts_apply(AppData* app, const SavedLayout* layout);
void c_layouts_apply_panels(AppData* app, const SavedLayout* layout);
gboolean c_layouts_preview_active(void);
LayoutsPreview* c_layouts_preview_begin(AppData* app);
void c_layouts_preview_show(LayoutsPreview* preview, const SavedLayout* layout);
gboolean c_layouts_preview_end(LayoutsPreview* preview, const SavedLayout* layout);
void c_layouts_show_dialog(AppData* app);
GtkWidget* c_layouts_row_new(const gchar* title, const SavedLayout* layout);
void c_layouts_list_separate_at(GtkListBox* list, gint index);
gchar* c_layouts_preset_title(const SavedLayout* preset);
gchar* c_layouts_default_title(const SavedLayout* def);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define ID_KEY "harness-id"
#define FRAC_KEY "term-paned-frac"

static AppData* app;
static GtkWidget* win;
static GString* events;
static GPtrArray* pages; /* pages made (a ref each) */
static LayoutsPreview* preview;
static gint next_id, next_buffer;
static gint answers[12]; /* the dialog answers of the step, in order */
static gint n_answers, answered;

/* ------------------------------------------------------------------------- */
/* Wraps and events                                                          */
/* ------------------------------------------------------------------------- */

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

static void dump_layout(GString* s, const SavedLayout* l) {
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

static void append_file(GString* s, const gchar* what, gchar* path) {
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) text = g_strdup("(none)");
    gchar* m = masked(text);
    g_string_append_printf(s, "%s:\n%s\n", what, m);
    g_free(m);
    g_free(text);
    g_free(path);
}

static void state(GString* s) {
    const VirtualLayout* ws = &app->workspaces[app->current_ws];
    g_string_append_printf(s, "ws %d: files %d preview %d term %d dedicated %d first %d orient %d fracs %.4f %.4f %.4f\n",
                           app->current_ws, ws->files_vis, ws->preview_vis, ws->term_vis, ws->editor_dedicated,
                           ws->editor_first, ws->right_orient, ws->main_frac, ws->right_frac, ws->editor_frac);
    g_string_append_printf(s, "app dedicated %d tagbar %d preview_tagbar %d width %d active %d\npanel:\n",
                           app->editor_dedicated, app->settings.tagbar, app->settings.preview_tagbar,
                           app->editor_tagbar_width, CALL(layouts_preview_active)());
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
    append_file(s, "layouts.ini", layout_store_default_path());
    append_file(s, "settings.ini", settings_store_path());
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

static const gchar* const TOOL_KEYS[] = {"problems", "build", "search", "references", "deep-search", "debug"};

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

static SavedLayout* random_layout(void) {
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

/* The answers: 0 OK/Apply/Save/Replace, 1 Cancel/Close, 2 dismissed, 3
 * Save Current… (row k first), 4 Delete / Reset, 5 a row activated, 6
 * Reset Default (the default's row, then as 4) */
static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gchar* dump = widget_dump(dialog);
    gchar* m = masked(dump);
    g_string_append_printf(events, "\n[dialog\n%s]", m);
    g_free(m);
    g_free(dump);
    GtkWidget* shown_list = widget_dump_nth(dialog, GTK_TYPE_LIST_BOX, 0);
    if (shown_list != NULL) {
        GtkListBoxRow* sel = gtk_list_box_get_selected_row(GTK_LIST_BOX(shown_list));
        g_string_append_printf(events, "\nselected %d", sel != NULL ? gtk_list_box_row_get_index(sel) : -1);
    }
    GtkWidget* shown_entry = widget_dump_nth(dialog, GTK_TYPE_ENTRY, 0);
    if (shown_entry != NULL) {
        g_string_append_printf(events, "\nentry '%s'", gtk_editable_get_text(GTK_EDITABLE(shown_entry)));
    }
    gint a = answered < n_answers ? answers[answered] : 1;
    answered++;
    /* A confirmation (no list, no entry): mostly answered */
    if (shown_list == NULL && shown_entry == NULL && a >= 3 && gtk_side_pick(3) != 0) a = 0;
    if (answered > 10) a = 2;
    GtkWidget* list = widget_dump_nth(dialog, GTK_TYPE_LIST_BOX, 0);
    if (a == 6) { /* Reset Default: the default's row */
        if (list != NULL) {
            g_string_append(events, "\nrow 0");
            gtk_list_box_select_row(GTK_LIST_BOX(list), gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), 0));
        }
        a = 4;
    } else if (list != NULL && (a == 0 || a == 3 || a == 4 || a == 5)) {
        gint rows = 0;
        while (gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), rows) != NULL) rows++;
        if (a == 4 && rows > 1 && gtk_side_pick(4) != 0) { /* Delete: the default or a named layout, mostly */
            gint k = gtk_side_pick(3) == 0 ? 0 : 1 + gtk_side_pick(MIN(rows - 1, 3));
            g_string_append_printf(events, "\nrow %d", k);
            gtk_list_box_select_row(GTK_LIST_BOX(list), gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), k));
        } else if (rows > 0 && gtk_side_pick(6) == 0) {
            g_string_append(events, "\nno row");
            gtk_list_box_unselect_all(GTK_LIST_BOX(list));
        } else if (rows > 0 && gtk_side_pick(3) != 0) {
            gint k = gtk_side_pick(rows);
            g_string_append_printf(events, "\nrow %d", k);
            gtk_list_box_select_row(GTK_LIST_BOX(list), gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), k));
        }
    }
    GtkWidget* entry = widget_dump_nth(dialog, GTK_TYPE_ENTRY, 0);
    if (entry != NULL && gtk_side_pick(5) != 0) {
        static const gchar* const TYPED[] = {"", "  ", "Default", "DEFAULT", "default", " DeFault ", "Mine", "Code",
                                             "Focus", "New one", " Spaced  ", "Other"};
        const gchar* t = GTK_SIDE_SOME(TYPED);
        g_string_append_printf(events, "\ntyped '%s'", t);
        gtk_editable_set_text(GTK_EDITABLE(entry), t);
    }
    g_string_append_printf(events, "\nanswer %d", a);
    if (a == 0) {
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
    } else if (a == 1) {
        GtkWidget* close = app_dialog_get_widget_for_response(APP_DIALOG(dialog), APP_RESPONSE_CLOSE);
        app_dialog_response(APP_DIALOG(dialog), close != NULL ? APP_RESPONSE_CLOSE : APP_RESPONSE_CANCEL);
    } else if (a == 3 && app_dialog_get_widget_for_response(APP_DIALOG(dialog), 1) != NULL) {
        app_dialog_response(APP_DIALOG(dialog), 1);
    } else if (a == 4 && app_dialog_get_widget_for_response(APP_DIALOG(dialog), 2) != NULL) {
        GtkWidget* del = app_dialog_get_widget_for_response(APP_DIALOG(dialog), 2);
        if (gtk_widget_get_sensitive(del)) app_dialog_response(APP_DIALOG(dialog), 2);
        else app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CLOSE);
    } else if (a == 5 && list != NULL && gtk_list_box_get_selected_row(GTK_LIST_BOX(list)) != NULL) {
        g_signal_emit_by_name(gtk_list_box_get_selected_row(GTK_LIST_BOX(list)), "activate");
    } else {
        app_dialog_dismiss_top(GTK_WINDOW(win));
    }
    return G_SOURCE_CONTINUE;
}

/* ------------------------------------------------------------------------- */
/* Steps                                                                     */
/* ------------------------------------------------------------------------- */

static void step(GString* s) {
    gint what = gtk_side_pick(27);
    g_string_append_printf(s, "step %d: ", what);
    switch (what) {
    case 0:
    case 1: {
        SavedLayout* l = CALL(layouts_capture)(app, gtk_side_pick(2) ? "Captured" : "");
        g_string_append(s, "capture ");
        dump_layout(s, l);
        saved_layout_free(l);
        break;
    }
    case 2:
    case 3:
    case 4: {
        SavedLayout* l = gtk_side_pick(4) == 0 ? CALL(layouts_capture)(app, "") : random_layout();
        g_string_append(s, "apply ");
        dump_layout(s, l);
        CALL(layouts_apply)(app, l);
        saved_layout_free(l);
        break;
    }
    case 5: {
        SavedLayout* l = gtk_side_pick(6) == 0 ? NULL : random_layout();
        g_string_append(s, "apply panels ");
        dump_layout(s, l);
        CALL(layouts_apply_panels)(gtk_side_pick(10) == 0 ? NULL : app, l);
        saved_layout_free(l);
        break;
    }
    case 6:
    case 7:
    case 24:
    case 25: {
        if (preview == NULL) {
            g_string_append(s, "preview begin");
            preview = CALL(layouts_preview_begin)(app);
            break;
        }
        SavedLayout* l = gtk_side_pick(4) == 0 ? NULL : random_layout();
        g_string_append(s, "preview show ");
        dump_layout(s, l);
        CALL(layouts_preview_show)(preview, l);
        saved_layout_free(l);
        break;
    }
    case 8: {
        if (preview == NULL) break;
        SavedLayout* l = gtk_side_pick(2) == 0 ? NULL : random_layout();
        g_string_append(s, "preview end ");
        dump_layout(s, l);
        g_string_append_printf(s, " -> %d", CALL(layouts_preview_end)(preview, l));
        preview = NULL;
        saved_layout_free(l);
        break;
    }
    case 9: { /* rows, titles, separators */
        GtkWidget* list = gtk_list_box_new();
        g_object_ref_sink(list);
        gint n = 1 + gtk_side_pick(5);
        for (gint i = 0; i < n; i++) {
            SavedLayout* l = gtk_side_pick(3) == 0 ? layout_store_builtin_default() : random_layout();
            gchar* t = i == 0 ? CALL(layouts_default_title)(l) : CALL(layouts_preset_title)(l);
            g_string_append_printf(s, "title [%s] ", t);
            gtk_list_box_append(GTK_LIST_BOX(list), CALL(layouts_row_new)(t, l));
            g_free(t);
            saved_layout_free(l);
        }
        gint at = gtk_side_pick(n + 2) - 1;
        CALL(layouts_list_separate_at)(GTK_LIST_BOX(list), at);
        if (gtk_side_pick(3) == 0) CALL(layouts_list_separate_at)(GTK_LIST_BOX(list), gtk_side_pick(n + 2) - 1);
        gtk_box_append(GTK_BOX(gtk_widget_get_parent(app->editor_box)), list);
        gtk_side_wait(win, 30);
        g_string_append_printf(s, "separate %d\n", at);
        for (gint i = 0; i < n; i++) {
            GtkListBoxRow* row = gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), i);
            GtkWidget* header = gtk_list_box_row_get_header(row);
            gchar* d = widget_dump(gtk_list_box_row_get_child(row));
            g_string_append_printf(s, "row %d header %s\n%s", i, header != NULL ? G_OBJECT_TYPE_NAME(header) : "none", d);
            g_free(d);
        }
        gtk_box_remove(GTK_BOX(gtk_widget_get_parent(app->editor_box)), list);
        g_object_unref(list);
        break;
    }
    case 10:
    case 11:
    case 12:
    case 20:
    case 21:
    case 22: { /* the dialog */
        static const gint WEIGHTED[] = {0, 0, 0, 3, 3, 3, 4, 4, 4, 5, 1, 2};
        /* Plans that save, replace, delete and reset (each dialog takes the
         * next answer: a confirmation not asked shifts them), or random */
        static const gint PLANS[][8] = {{3, 0, 0, 4, 0, 0, 1, 1}, {6, 0, 3, 0, 0, 4, 0, 1}, {3, 0, 0, 6, 0, 1, 1, 1}, {3, 0, 0, 3, 0, 0, 5, 1}};
        if (gtk_side_pick(2) == 0) {
            n_answers = 8;
            const gint* plan = PLANS[gtk_side_pick(G_N_ELEMENTS(PLANS))];
            for (gint i = 0; i < n_answers; i++) answers[i] = plan[i];
        } else {
            n_answers = 1 + gtk_side_pick(8);
            for (gint i = 0; i < n_answers; i++) answers[i] = WEIGHTED[gtk_side_pick(G_N_ELEMENTS(WEIGHTED))];
        }
        answered = 0;
        gint who = gtk_side_pick(12);
        g_string_append_printf(s, "dialog %d answers", who);
        for (gint i = 0; i < n_answers; i++) g_string_append_printf(s, " %d", answers[i]);
        guint id = g_timeout_add(40, drive, NULL);
        if (who == 0) {
            CALL(layouts_show_dialog)(NULL);
        } else if (who == 1) {
            gint keep = app->current_ws;
            app->current_ws = app->num_workspaces;
            CALL(layouts_show_dialog)(app);
            app->current_ws = keep;
        } else {
            CALL(layouts_show_dialog)(app);
        }
        g_source_remove(id);
        break;
    }
    case 13:
        g_string_append(s, "file ");
        write_layouts_file(s);
        break;
    case 14:
    case 15:
        g_string_append(s, "add ");
        add_something(s);
        break;
    case 16: {
        EditorTab* t = some_tab();
        GtkNotebook* nb = some_notebook(TRUE);
        if (t != NULL && nb != NULL) {
            g_string_append_printf(s, "move %s", id_of(t->container));
            editor_move_tab_to(app, t, nb, -1, TRUE);
        }
        break;
    }
    case 17: { /* the workspace's panels by hand */
        VirtualLayout* ws = &app->workspaces[app->current_ws];
        ws->files_vis = gtk_side_pick(2);
        ws->term_vis = gtk_side_pick(2);
        ws->main_frac = gtk_side_pick(5) / 5.0;
        g_string_append_printf(s, "panels %d %d", ws->files_vis, ws->term_vis);
        break;
    }
    case 18:
        app->editor_tagbar_width = gtk_side_pick(3) == 0 ? -1 - gtk_side_pick(5) : gtk_side_pick(300);
        app->settings.tagbar = gtk_side_pick(2);
        app->settings.preview_tagbar = gtk_side_pick(2);
        g_string_append_printf(s, "settings %d %d width %d", app->settings.tagbar, app->settings.preview_tagbar,
                               app->editor_tagbar_width);
        break;
    case 23:
    case 26: { /* a real tool tab opened by hand */
        gint k = gtk_side_pick(4);
        g_string_append_printf(s, "open tool %d", k);
        if (k == 0) code_problems_open(app);
        else if (k == 1) task_page_open(app);
        else if (k == 2) deep_search_tab_open(app);
        else code_refs_open(app, FALSE);
        break;
    }
    case 19:
        app->editor_dedicated = gtk_side_pick(3) != 0;
        g_string_append_printf(s, "dedicated %d", app->editor_dedicated);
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
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 900, 500);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
        app->window = GTK_WINDOW(win);
        terminal_init(app, app->term_scroll);
        for (gint w = 0; w < 2; w++) {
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
        app->settings.tagbar = gtk_side_pick(2);
        gtk_window_present(GTK_WINDOW(win));
        pages = g_ptr_array_new_with_free_func(g_object_unref);
        gtk_side_set_state(settle_state, NULL);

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
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(events, 0);
        gint steps = 6 + gtk_side_pick(12);
        for (gint k = 0; k < steps; k++) {
            g_string_truncate(s, 0);
            step(s);
            gtk_side_settle(win);
            state(s);
            gchar* m = masked(events->str);
            g_string_append_printf(s, "events %s\n", m);
            g_free(m);
            g_string_truncate(events, 0);
            label = g_strdup_printf("round %u step %d", r, k);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        if (preview != NULL) {
            CALL(layouts_preview_end)(preview, NULL);
            preview = NULL;
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        editor_free_tabs(app, app->editors, TRUE);
        app->editors = NULL;
        for (gint w = 0; w < 2; w++) app->workspaces[w].editors = NULL;
        gtk_window_destroy(GTK_WINDOW(win));
        app->term_scroll = NULL;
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
    return gtk_side_main(argc, argv, "layouts", run);
}

/* Differential test of debug_tab (tools/rust_difftest.sh src/debug/debug_tab.c
 * HEAD, with EXTRA_LDFLAGS="-Wl,--wrap=editor_remove_page
 * -Wl,--wrap=editor_page_show_context_menu"), on the frame of gtk_side.h.
 *
 * Each round: an AppData with a window, the preview notebook (a page of its
 * own first), an editor notebook beside it and two or three workspaces, the
 * current one chosen; the session's actions set (they log their calls;
 * fetch fills the store it gets with variables made from the reference),
 * or none. Random steps: the tab shown (in front or not), opened, its
 * state set (each state, texts with markup characters), cleared, text
 * appended (each kind, invalid UTF-8, long texts past the console's cut),
 * the call stack set (none, some, a selection), scopes set (unfolded or
 * not, with or without children, none), whether it has the focus, closed,
 * closed when shown, reopened, the page moved to the editor notebook,
 * another workspace shown (the current one hidden, the other shown) or
 * removed, a button clicked, a frame selected in the list, a variable
 * unfolded, an expression entered in the console, the tab's label clicked
 * with the middle button or the right one (the tab menu, its Close taken
 * or not). editor_remove_page() takes the page out of its notebook,
 * editor_page_show_context_menu() logs its call (both wrapped).
 * Compared after each step: which pages are the tab of the current
 * workspace, the session's, the parked one and each workspace's; the
 * notebooks' pages and current page; each tab page's widget tree (status,
 * buttons, entry, frames, variable rows shown), its console's text with
 * the tags of each run, its frames and selection, its variable rows (depth,
 * expanded, expandable, the texts shown); the actions called, every
 * message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "debug/debug_tab.h"
#include "editor/editor.h"
#include "gtk_side.h"

void c_debug_tab_set_actions(const DebugTabActions* actions);
GType c_debug_var_get_type(void);
DebugVar* c_debug_var_new(const gchar* name, const gchar* value, const gchar* type, gint64 reference);
void c_debug_var_set_unfold(DebugVar* var, gboolean unfold);
void c_debug_tab_show(AppData* app, gboolean front);
void c_debug_tab_set_state(AppData* app, DebugState state, const gchar* text);
void c_debug_tab_clear(AppData* app);
void c_debug_tab_append(AppData* app, const gchar* text, DebugOutKind kind);
void c_debug_tab_set_frames(AppData* app, const gchar* const* frames, guint selected);
void c_debug_tab_set_scopes(AppData* app, GListStore* scopes);
gboolean c_debug_tab_has_focus(AppData* app);
void c_debug_tab_close(AppData* app);
gboolean c_debug_tab_close_shown(AppData* app);
void c_debug_tab_reopen_closed(AppData* app);
GtkWidget* c_debug_tab_open(AppData* app);
void c_debug_tab_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_debug_tab_workspace_shown(AppData* app, VirtualLayout* ws);
void c_debug_tab_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;      /* what the actions and the wrapped functions got */
static gboolean menu_close; /* the tab menu's Close taken */

#define MAX_PAGES 16
typedef struct {
    GtkWidget* win;
    AppData* app;
    GtkWidget* editor_nb;
    GtkWidget* pages[MAX_PAGES]; /* every tab page seen (weak: NULL once freed) */
    gint n_pages;
} World;

static World* world;

/* --- The wrapped editor functions --- */

void __real_editor_remove_page(AppData* app, GtkWidget* child);
void __wrap_editor_remove_page(AppData* app, GtkWidget* child) {
    (void)app;
    GtkWidget* parent = gtk_widget_get_parent(child);
    GtkWidget* nb = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK) : NULL;
    g_string_append_printf(calls, "[remove_page %s]", nb != NULL ? gtk_widget_get_name(nb) : "none");
    if (nb != NULL) gtk_notebook_remove_page(GTK_NOTEBOOK(nb), gtk_notebook_page_num(GTK_NOTEBOOK(nb), child));
}

void __real_editor_page_show_context_menu(AppData* app, GtkWidget* child, GtkWidget* target_widget,
                                          EditorPageCloseFunc on_close, gpointer data);
void __wrap_editor_page_show_context_menu(AppData* app, GtkWidget* child, GtkWidget* target_widget,
                                          EditorPageCloseFunc on_close, gpointer data) {
    (void)app;
    g_string_append_printf(calls, "[menu %s %s close %d]", G_OBJECT_TYPE_NAME(child), G_OBJECT_TYPE_NAME(target_widget),
                           on_close != NULL);
    if (menu_close && on_close != NULL) on_close(child, data);
}

/* --- The actions --- */

static void act(AppData* app, DebugAction action) {
    (void)app;
    g_string_append_printf(calls, "[act %d]", action);
}

static void select_frame(AppData* app, guint index) {
    (void)app;
    g_string_append_printf(calls, "[select_frame %u]", index);
}

static void fetch(AppData* app, gint64 reference, GListStore* store) {
    (void)app;
    g_string_append_printf(calls, "[fetch %" G_GINT64_FORMAT "]", reference);
    /* Children: some with children of their own */
    gint n = (gint)(reference % 4);
    for (gint i = 0; i < n; i++) {
        gchar* name = g_strdup_printf("v%" G_GINT64_FORMAT "_%d", reference, i);
        gchar* value = g_strdup_printf("%d", i * 7);
        DebugVar* v = CALL(debug_var_new)(name, i == 2 ? NULL : value, i == 1 ? "int" : "", i == 0 ? reference * 3 : 0);
        g_list_store_append(store, v);
        g_object_unref(v);
        g_free(name);
        g_free(value);
    }
}

static void evaluate(AppData* app, const gchar* expression) {
    (void)app;
    g_string_append_printf(calls, "[evaluate %s]", expression);
}

/* --- The state --- */

static gint page_id(World* w, GtkWidget* page) {
    if (page == NULL) return -1;
    for (gint i = 0; i < w->n_pages; i++) {
        if (w->pages[i] == page) return i;
    }
    if (w->n_pages < MAX_PAGES) {
        w->pages[w->n_pages] = page;
        g_object_add_weak_pointer(G_OBJECT(page), (gpointer*)&w->pages[w->n_pages]);
        return w->n_pages++;
    }
    return 99;
}

static void dump_notebook(World* w, GString* s, GtkWidget* nb) {
    gint n = gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb));
    g_string_append_printf(s, "%s: %d pages, current %d:", gtk_widget_get_name(nb), n,
                           gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)));
    for (gint i = 0; i < n; i++) {
        GtkWidget* p = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), i);
        gboolean debug = gtk_widget_has_css_class(p, "debug-tab");
        g_string_append_printf(s, " %s", debug ? "debug" : gtk_widget_get_name(p));
        if (debug) {
            g_string_append_printf(s, "#%d reorder %d detach %d", page_id(w, p),
                                   gtk_notebook_get_tab_reorderable(GTK_NOTEBOOK(nb), p),
                                   gtk_notebook_get_tab_detachable(GTK_NOTEBOOK(nb), p));
            gchar* label = widget_dump(gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), p));
            g_string_append_printf(s, "\n  label %s", label);
            g_free(label);
        }
    }
    g_string_append_c(s, '\n');
}

/* The console's text, each run of the same tags in [] */
static void dump_console(GString* s, GtkTextBuffer* buf) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buf, &it);
    g_string_append_printf(s, "console %d chars:", gtk_text_buffer_get_char_count(buf));
    gint runs = 0;
    while (!gtk_text_iter_is_end(&it) && runs < 60) {
        GtkTextIter next = it;
        if (!gtk_text_iter_forward_to_tag_toggle(&next, NULL)) gtk_text_buffer_get_end_iter(buf, &next);
        GSList* tags = gtk_text_iter_get_tags(&it);
        g_string_append(s, " [");
        for (GSList* l = tags; l != NULL; l = l->next) {
            gchar* name = NULL;
            g_object_get(l->data, "name", &name, NULL);
            g_string_append_printf(s, "%s,", name);
            g_free(name);
        }
        g_slist_free(tags);
        gchar* text = gtk_text_iter_get_text(&it, &next);
        if (strlen(text) > 200) {
            g_string_append_printf(s, "] %zu bytes %.40s...%s", strlen(text), text, text + strlen(text) - 40);
        } else {
            g_string_append_printf(s, "] %s", text);
        }
        g_free(text);
        it = next;
        runs++;
    }
    g_string_append_c(s, '\n');
}

static void dump_page(World* w, GString* s, GtkWidget* page) {
    g_string_append_printf(s, "page #%d mapped %d:\n", page_id(w, page), gtk_widget_get_mapped(page));
    gchar* d = widget_dump(page);
    g_string_append(s, d);
    g_free(d);
    GtkWidget* tv = widget_dump_nth(page, GTK_TYPE_TEXT_VIEW, 0);
    if (tv != NULL) dump_console(s, gtk_text_view_get_buffer(GTK_TEXT_VIEW(tv)));
    for (gint k = 0; k < 2; k++) {
        GtkWidget* list = widget_dump_nth(page, GTK_TYPE_LIST_VIEW, k);
        if (list == NULL) continue;
        GtkSelectionModel* sel = gtk_list_view_get_model(GTK_LIST_VIEW(list));
        guint n = g_list_model_get_n_items(G_LIST_MODEL(sel));
        g_string_append_printf(s, "list %d: %u items, selected %u:", k, n,
                               gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(sel)));
        for (guint i = 0; i < n && i < 40; i++) {
            GObject* item = g_list_model_get_item(G_LIST_MODEL(sel), i);
            if (GTK_IS_STRING_OBJECT(item)) {
                g_string_append_printf(s, " [%s]", gtk_string_object_get_string(GTK_STRING_OBJECT(item)));
            } else if (GTK_IS_TREE_LIST_ROW(item)) {
                GtkTreeListRow* row = GTK_TREE_LIST_ROW(item);
                g_string_append_printf(s, " [d%u e%d x%d]", gtk_tree_list_row_get_depth(row),
                                       gtk_tree_list_row_get_expanded(row), gtk_tree_list_row_is_expandable(row));
            }
            g_object_unref(item);
        }
        g_string_append_c(s, '\n');
    }
}

static gchar* state_of(World* w, gboolean focus) {
    AppData* app = w->app;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "debug_page #%d session #%d parked #%d ws %d:", page_id(w, app->debug_page),
                           page_id(w, app->debug_session_page), page_id(w, app->debug_parked_page), app->current_ws);
    for (gint i = 0; i < app->num_workspaces; i++) {
        g_string_append_printf(s, " #%d", page_id(w, app->workspaces[i].debug_page));
    }
    g_string_append_c(s, '\n');
    dump_notebook(w, s, app->notebook);
    dump_notebook(w, s, w->editor_nb);
    for (gint i = 0; i < w->n_pages; i++) {
        if (w->pages[i] != NULL) dump_page(w, s, w->pages[i]);
        else g_string_append_printf(s, "page #%d: freed\n", i);
    }
    if (focus) g_string_append_printf(s, "has_focus %d\n", CALL(debug_tab_has_focus)(app));
    g_string_append_printf(s, "calls %s\n", calls->str);
    g_string_truncate(calls, 0);
    return g_string_free(s, FALSE);
}

static gchar* settle_state(gpointer data) {
    World* w = data;
    GString* keep = g_string_new(calls->str);
    gchar* st = state_of(w, FALSE);
    g_string_assign(calls, keep->str);
    g_string_free(keep, TRUE);
    return st;
}

/* --- The steps --- */

static const gchar* const TEXTS[] = {
    "", "main  main.c:12", "a <b> & c", "paused (breakpoint)", "é ü", "x\ny", NULL,
};

static gchar* some_text(void) {
    gint k = gtk_side_pick(6);
    if (k == 4 && gtk_side_pick(6) != 0) k = 0; /* long ones rarely */
    switch (k) {
    case 0: return g_strdup("hello\n");
    case 1: return g_strdup("no newline");
    case 2: return g_strdup("bad \xff\xfe utf8\n");
    case 3: return g_strdup("<b>&amp;</b>\n");
    case 4: { /* long: the console cut at 2 M characters */
        gsize n = 600000 + (gsize)gtk_side_pick(900000);
        gchar* t = g_malloc(n + 1);
        for (gsize i = 0; i < n; i++) t[i] = (gchar)('a' + (i % 26));
        t[n] = '\0';
        if (n > 10) t[n - 1] = '\n';
        return t;
    }
    default: return g_strdup("ünïcode ✓\n");
    }
}

static GListStore* some_scopes(void) {
    GListStore* store = g_list_store_new(CALL(debug_var_get_type)());
    gint n = gtk_side_pick(4);
    for (gint i = 0; i < n; i++) {
        static const gchar* const NAMES[] = {"Locals", "Globals", "Registers", "Args \xff"};
        gint64 ref = gtk_side_pick(3) == 0 ? 0 : 1 + gtk_side_pick(20);
        DebugVar* v = CALL(debug_var_new)(NAMES[gtk_side_pick(4)], gtk_side_pick(4) == 0 ? "val" : NULL,
                                          gtk_side_pick(3) == 0 ? "t" : NULL, ref);
        CALL(debug_var_set_unfold)(v, gtk_side_pick(2));
        g_list_store_append(store, v);
        g_object_unref(v);
    }
    CALL(debug_var_set_unfold)(NULL, TRUE);
    return store;
}

static GtkGesture* gesture_of(GtkWidget* w, guint button) {
    GListModel* ctls = gtk_widget_observe_controllers(w);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctls) && found == NULL; i++) {
        GObject* c = g_list_model_get_item(ctls, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button) {
            found = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(ctls);
    return found;
}

/* A tab page of the current workspace, NULL when none */
static GtkWidget* current_page(World* w) {
    return w->app->debug_page;
}

static void step(World* w, gint what, GString* s, gboolean* focus) {
    AppData* app = w->app;
    GtkWidget* page = current_page(w);
    switch (what) {
    case 0: {
        gboolean front = gtk_side_pick(2);
        g_string_append_printf(s, "show %d", front);
        CALL(debug_tab_show)(app, front);
        break;
    }
    case 1: {
        GtkWidget* p = CALL(debug_tab_open)(app);
        g_string_append_printf(s, "open #%d", page_id(w, p));
        break;
    }
    case 2:
    case 3: {
        DebugState st = gtk_side_pick(4);
        const gchar* text = GTK_SIDE_SOME(TEXTS);
        g_string_append_printf(s, "state %d %s", st, text != NULL ? text : "(null)");
        CALL(debug_tab_set_state)(app, st, text);
        break;
    }
    case 4:
        g_string_append(s, "clear");
        CALL(debug_tab_clear)(app);
        break;
    case 5:
    case 6: {
        gint n = 1 + gtk_side_pick(gtk_side_pick(8) == 0 ? 8 : 2);
        g_string_append_printf(s, "append %d:", n);
        for (gint i = 0; i < n; i++) {
            gchar* t = some_text();
            DebugOutKind kind = gtk_side_pick(4);
            g_string_append_printf(s, " %d/%zu", kind, strlen(t));
            CALL(debug_tab_append)(app, t, kind);
            g_free(t);
        }
        if (gtk_side_pick(6) == 0) CALL(debug_tab_append)(app, NULL, DEBUG_OUT_INFO);
        break;
    }
    case 7: {
        gint n = gtk_side_pick(3) == 0 ? -1 : gtk_side_pick(6);
        guint sel = (guint)gtk_side_pick(7);
        g_string_append_printf(s, "frames %d sel %u", n, sel);
        if (n < 0) {
            CALL(debug_tab_set_frames)(app, NULL, sel);
        } else {
            gchar** frames = g_new0(gchar*, n + 1);
            for (gint i = 0; i < n; i++) frames[i] = g_strdup_printf("f%d  file%d.c:%d", i, i, i * 10);
            CALL(debug_tab_set_frames)(app, (const gchar* const*)frames, sel);
            g_strfreev(frames);
        }
        break;
    }
    case 8:
    case 9: {
        gboolean none = gtk_side_pick(5) == 0;
        g_string_append_printf(s, "scopes %s", none ? "none" : "some");
        CALL(debug_tab_set_scopes)(app, none ? NULL : some_scopes());
        break;
    }
    case 10:
        g_string_append(s, "has_focus");
        *focus = TRUE;
        if (page != NULL && gtk_side_pick(2) == 0) {
            GtkWidget* tv = widget_dump_nth(page, GTK_TYPE_TEXT_VIEW, 0);
            if (tv != NULL && gtk_widget_get_mapped(tv)) gtk_widget_grab_focus(tv);
        }
        break;
    case 11:
        g_string_append(s, "close");
        CALL(debug_tab_close)(app);
        break;
    case 12:
        g_string_append_printf(s, "close_shown %d", CALL(debug_tab_close_shown)(app));
        break;
    case 13:
        g_string_append(s, "reopen");
        CALL(debug_tab_reopen_closed)(app);
        break;
    case 14: /* moved to the editor notebook, or back */
        g_string_append(s, "move");
        if (page != NULL) {
            GtkWidget* parent = gtk_widget_get_parent(page);
            GtkWidget* nb = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK) : NULL;
            if (nb != NULL) {
                GtkWidget* to = nb == app->notebook ? w->editor_nb : app->notebook;
                GtkWidget* label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), page);
                g_object_ref(page);
                g_object_ref(label);
                gtk_notebook_detach_tab(GTK_NOTEBOOK(nb), page);
                gtk_notebook_append_page(GTK_NOTEBOOK(to), page, label);
                g_object_unref(label);
                g_object_unref(page);
                g_string_append_printf(s, " to %s", gtk_widget_get_name(to));
            }
        }
        break;
    case 15: { /* another workspace */
        gint to = gtk_side_pick(app->num_workspaces);
        g_string_append_printf(s, "workspace %d", to);
        if (to != app->current_ws) {
            CALL(debug_tab_workspace_hidden)(app, &app->workspaces[app->current_ws]);
            app->current_ws = to;
            CALL(debug_tab_workspace_shown)(app, &app->workspaces[to]);
        }
        break;
    }
    case 16: {
        gint k = gtk_side_pick(app->num_workspaces);
        g_string_append_printf(s, "workspace removed %d", k);
        CALL(debug_tab_workspace_removed)(app, &app->workspaces[k]);
        CALL(debug_tab_workspace_removed)(NULL, &app->workspaces[k]);
        break;
    }
    case 17: { /* a button */
        GtkWidget* sensitive[16];
        gint n = 0;
        for (gint k = 0; page != NULL && n < 16 && widget_dump_nth(page, GTK_TYPE_BUTTON, k) != NULL; k++) {
            GtkWidget* btn = widget_dump_nth(page, GTK_TYPE_BUTTON, k);
            if (gtk_widget_is_sensitive(btn)) sensitive[n++] = btn;
        }
        gint b = n > 0 ? gtk_side_pick(n) : -1;
        g_string_append_printf(s, "button %d of %d", b, n);
        if (b >= 0) g_signal_emit_by_name(sensitive[b], "clicked");
        break;
    }
    case 18: { /* a frame chosen */
        GtkWidget* list = page != NULL ? widget_dump_nth(page, GTK_TYPE_LIST_VIEW, 0) : NULL;
        GtkSelectionModel* sel = list != NULL ? gtk_list_view_get_model(GTK_LIST_VIEW(list)) : NULL;
        guint pos = (guint)gtk_side_pick(sel != NULL ? (gint)g_list_model_get_n_items(G_LIST_MODEL(sel)) + 1 : 1);
        g_string_append_printf(s, "select frame %u", pos);
        if (sel != NULL) {
            if (pos < g_list_model_get_n_items(G_LIST_MODEL(sel))) gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(sel), pos);
        }
        break;
    }
    case 19: { /* a variable unfolded or folded */
        guint pos = (guint)gtk_side_pick(8);
        g_string_append_printf(s, "unfold %u", pos);
        GtkWidget* list = page != NULL ? widget_dump_nth(page, GTK_TYPE_LIST_VIEW, 1) : NULL;
        if (list != NULL) {
            GListModel* m = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
            if (pos < g_list_model_get_n_items(m)) {
                GtkTreeListRow* row = g_list_model_get_item(m, pos);
                gtk_tree_list_row_set_expanded(row, !gtk_tree_list_row_get_expanded(row));
                g_object_unref(row);
            }
        }
        break;
    }
    case 20: { /* an expression */
        static const gchar* const EXPR[] = {"", "x + 1", "a <b>", "p->next"};
        const gchar* e = GTK_SIDE_SOME(EXPR);
        g_string_append_printf(s, "evaluate [%s]", e);
        GtkWidget* entry = NULL;
        for (gint k = 0; page != NULL && entry == NULL && widget_dump_nth(page, GTK_TYPE_ENTRY, k) != NULL; k++) {
            GtkWidget* en = widget_dump_nth(page, GTK_TYPE_ENTRY, k);
            if (gtk_widget_has_css_class(en, "debug-eval")) entry = en;
        }
        if (entry != NULL) {
            gtk_editable_set_text(GTK_EDITABLE(entry), e);
            g_signal_emit_by_name(entry, "activate");
        } else {
            g_string_append(s, " (no entry)");
        }
        break;
    }
    case 21: { /* the tab's label clicked */
        gboolean middle = gtk_side_pick(2);
        menu_close = gtk_side_pick(2);
        g_string_append_printf(s, "label click %s close %d", middle ? "middle" : "right", menu_close);
        GtkWidget* parent = page != NULL ? gtk_widget_get_parent(page) : NULL;
        GtkWidget* nb = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK) : NULL;
        GtkWidget* label = nb != NULL ? gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), page) : NULL;
        GtkGesture* g = label != NULL ? gesture_of(label, middle ? GDK_BUTTON_MIDDLE : GDK_BUTTON_SECONDARY) : NULL;
        if (g != NULL) g_signal_emit_by_name(g, middle ? "released" : "pressed", 1, 2.0, 2.0);
        break;
    }
    default:
        g_string_append(s, "nothing");
        break;
    }
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        world = &w;
        AppData* app = g_new0(AppData, 1);
        w.app = app;
        app->num_workspaces = 2 + gtk_side_pick(2);
        app->current_ws = gtk_side_pick(app->num_workspaces);
        if (gtk_side_pick(6) != 0) {
            DebugTabActions a = {act, select_frame, fetch, evaluate};
            CALL(debug_tab_set_actions)(&a);
        } else {
            DebugTabActions a = {NULL, NULL, NULL, NULL};
            CALL(debug_tab_set_actions)(&a);
        }
        CALL(debug_tab_set_actions)(NULL);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1000, 700);
        app->window = GTK_WINDOW(w.win);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        app->notebook = gtk_notebook_new();
        gtk_widget_set_name(app->notebook, "preview-nb");
        gtk_widget_set_hexpand(app->notebook, TRUE);
        GtkWidget* preview = gtk_label_new("preview");
        gtk_widget_set_name(preview, "preview");
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), preview, gtk_label_new("Preview"));
        w.editor_nb = gtk_notebook_new();
        gtk_widget_set_name(w.editor_nb, "editor-nb");
        gtk_widget_set_hexpand(w.editor_nb, TRUE);
        GtkWidget* code = gtk_label_new("code");
        gtk_widget_set_name(code, "code");
        gtk_notebook_append_page(GTK_NOTEBOOK(w.editor_nb), code, gtk_label_new("main.c"));
        gtk_box_append(GTK_BOX(box), app->notebook);
        gtk_box_append(GTK_BOX(box), w.editor_nb);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(settle_state, &w);
        gtk_side_settle(w.win);
        gchar* st = state_of(&w, FALSE);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        gint steps = 6 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            static const gint COMMON[] = {2, 3, 5, 7, 7, 8, 17, 17, 18, 18, 19, 20, 21};
            gint what = gtk_side_pick(36);
            if (what >= 23) what = COMMON[what - 23];
            if (w.app->debug_page == NULL && gtk_side_pick(3) != 0) CALL(debug_tab_show)(w.app, gtk_side_pick(2));
            gboolean focus = FALSE;
            GString* s = g_string_new(NULL);
            g_string_append_printf(s, "step %d: ", what);
            step(&w, what, s, &focus);
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            gchar* now = state_of(&w, focus);
            g_string_append(s, now);
            g_free(now);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        /* The pages set aside go (their tab data clears the app's fields) */
        g_clear_object(&app->debug_parked_page);
        for (gint i = 0; i < app->num_workspaces; i++) g_clear_object(&app->workspaces[i].debug_page);
        for (gint i = 0; i < w.n_pages; i++) {
            if (w.pages[i] != NULL) g_object_remove_weak_pointer(G_OBJECT(w.pages[i]), (gpointer*)&w.pages[i]);
        }
        gtk_side_wait(NULL, 10);
        /* app kept: a tab page may still point to it */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "debug_tab", run);
}

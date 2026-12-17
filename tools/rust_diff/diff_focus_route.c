/* Differential test of focus_route (tools/rust_difftest.sh
 * src/widgets/focus_route.c), on the frame of gtk_side.h (each side in a
 * process and an X server of its own; keys typed through XTest with
 * xdotool).
 *
 * Each round builds a window like the program's: the explorer list; the
 * preview notebook (the Preview page with its text view, list pages with a
 * GtkListView or GtkColumnView and a filter field, a page with a widget
 * marked to take the focus, a page with nothing marked, a hidden page);
 * one or two editor notebooks ("editor-tabs") of editor tabs (some out of
 * app->editors), a terminal notebook ("term-tabs"), a field outside the
 * panels; the notebooks wired (focus_route_attach_notebook()), the lists
 * (attach_list, list_search with their field or none), the window's
 * focus changes sent to focus_route_focus_changed(). Then random steps
 * under a random mode: the focus put somewhere (a tab bar too) and read
 * (focus_route_get); the next / previous tab with or without the focus; a
 * page focused; keys of every mode typed where the focus is; a page closed
 * between return_target and return; the history held or released; the
 * Preview page focused from a widget, then Escape back; panel actions; widgets
 * marked; the focused widget removed; a list's filter field set or cleared; a
 * list page hidden and shown; the tab of a page. Compared after each step:
 * the results, where the focus is, every notebook's current page, the
 * lists' selections and scroll positions, the filter fields' text, the
 * prefix key and recenter step, the events emitted, the panes of the history
 * and the Preview's way back (object data both read), every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "widgets/focus_route.h"
#include "core/app_events.h"
#include "gtk_side.h"

void c_focus_route_get(AppData* app, FocusInfo* info);
EditorTab* c_focus_route_page_tab(AppData* app, GtkWidget* page);
void c_focus_route_focus_page(AppData* app, GtkWidget* page);
gboolean c_focus_route_step_tab(AppData* app, GtkNotebook* nb, gint step, gboolean focus);
void c_focus_route_mark_nav(GtkWidget* widget);
void c_focus_route_mark_focus(GtkWidget* widget);
void c_focus_route_focus_changed(AppData* app);
GtkWidget* c_focus_route_return_target(AppData* app, GtkWidget* page);
void c_focus_route_return(AppData* app, GtkWidget* target, GtkWidget* closed);
void c_focus_route_hold_history(AppData* app, gboolean hold);
void c_focus_route_preview_from(AppData* app, GtkWidget* from);
gboolean c_focus_route_preview_back(AppData* app);
void c_focus_route_panel_action(AppData* app, GtkWidget* widget, NavAction action);
void c_focus_route_attach_notebook(AppData* app, GtkWidget* notebook);
void c_focus_route_attach_list(AppData* app, GtkWidget* list, GtkSingleSelection* selection);
void c_focus_route_list_search(AppData* app, GtkWidget* list, GtkWidget* entry);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    AppData* app;
    GtkWidget* win;
    GPtrArray* notebooks; /* every notebook */
    GPtrArray* targets;   /* widgets the focus may go to (weak: some go away) */
    GPtrArray* lists;     /* the list widgets (with a selection) */
    GPtrArray* entries;   /* the filter fields */
    GList* tabs;          /* every editor tab made */
} World;

static gint events[3];

static void on_next(AppData* app) {
    (void)app;
    events[0]++;
}
static void on_prev(AppData* app) {
    (void)app;
    events[1]++;
}
static void on_close(AppData* app) {
    (void)app;
    events[2]++;
}

static void target(World* w, GtkWidget* widget) {
    g_assert(w->targets->len < 1024);
    g_ptr_array_add(w->targets, widget);
    g_object_add_weak_pointer(G_OBJECT(widget), (gpointer*)&w->targets->pdata[w->targets->len - 1]);
}

static GtkWidget* entry(World* w, const gchar* name) {
    GtkWidget* e = gtk_entry_new();
    gtk_widget_set_name(e, name);
    target(w, e);
    return e;
}

static void setup_row(GtkSignalListItemFactory* f, GtkListItem* item, gpointer data) {
    (void)f;
    (void)data;
    gtk_list_item_set_child(item, gtk_label_new(NULL));
}

static void bind_row(GtkSignalListItemFactory* f, GtkListItem* item, gpointer data) {
    (void)f;
    (void)data;
    GtkStringObject* s = gtk_list_item_get_item(item);
    gtk_label_set_text(GTK_LABEL(gtk_list_item_get_child(item)), gtk_string_object_get_string(s));
}

/* A list (a GtkListView or a GtkColumnView) of n rows, in a scrolled window */
static GtkWidget* list(World* w, const gchar* name, gboolean column, gint n, GtkWidget** scroll) {
    GtkStringList* rows = gtk_string_list_new(NULL);
    for (gint i = 0; i < n; i++) {
        gchar* t = g_strdup_printf("row %d", i);
        gtk_string_list_append(rows, t);
        g_free(t);
    }
    GtkSingleSelection* sel = gtk_single_selection_new(G_LIST_MODEL(rows));
    gtk_single_selection_set_autoselect(sel, gtk_side_pick(2));
    gtk_single_selection_set_can_unselect(sel, TRUE);
    if (!gtk_single_selection_get_autoselect(sel) || gtk_side_pick(3) == 0) {
        gtk_single_selection_set_selected(sel, gtk_side_pick(3) == 0 ? GTK_INVALID_LIST_POSITION
                                                                     : (guint)gtk_side_pick(MAX(n, 1)));
    }
    GtkListItemFactory* f = gtk_signal_list_item_factory_new();
    g_signal_connect(f, "setup", G_CALLBACK(setup_row), NULL);
    g_signal_connect(f, "bind", G_CALLBACK(bind_row), NULL);
    GtkWidget* l;
    if (column) {
        l = gtk_column_view_new(GTK_SELECTION_MODEL(sel));
        gtk_column_view_append_column(GTK_COLUMN_VIEW(l), gtk_column_view_column_new("rows", f));
    } else {
        l = gtk_list_view_new(GTK_SELECTION_MODEL(sel), f);
    }
    gtk_widget_set_name(l, name);
    *scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(*scroll), l);
    gtk_widget_set_vexpand(*scroll, TRUE);
    g_ptr_array_add(w->lists, g_object_ref(l));
    target(w, l);
    return l;
}

static void page(GtkWidget* nb, GtkWidget* p, const gchar* name) {
    gtk_widget_set_name(p, name);
    gtk_notebook_append_page(GTK_NOTEBOOK(nb), p, gtk_label_new(name));
}

/* A list page: a filter field above a list */
static GtkWidget* list_page(World* w, const gchar* name) {
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gchar* fname = g_strdup_printf("%s-filter", name);
    GtkWidget* filter = entry(w, fname);
    g_free(fname);
    g_ptr_array_add(w->entries, g_object_ref(filter));
    gtk_box_append(GTK_BOX(box), filter);
    gchar* lname = g_strdup_printf("%s-list", name);
    GtkWidget* scroll;
    GtkWidget* l = list(w, lname, gtk_side_pick(2), gtk_side_pick(4) == 0 ? 0 : 1 + gtk_side_pick(80), &scroll);
    g_free(lname);
    gtk_box_append(GTK_BOX(box), scroll);
    GtkSelectionModel* sel = GTK_IS_COLUMN_VIEW(l) ? gtk_column_view_get_model(GTK_COLUMN_VIEW(l))
                                                   : gtk_list_view_get_model(GTK_LIST_VIEW(l));
    if (gtk_side_pick(6) != 0) CALL(focus_route_attach_list)(w->app, l, GTK_SINGLE_SELECTION(sel));
    if (gtk_side_pick(4) != 0) CALL(focus_route_list_search)(w->app, l, filter);
    return box;
}

static GtkWidget* new_notebook(World* w, const gchar* name, const gchar* group) {
    GtkWidget* nb = gtk_notebook_new();
    gtk_widget_set_name(nb, name);
    if (group != NULL) gtk_notebook_set_group_name(GTK_NOTEBOOK(nb), group);
    gtk_widget_set_hexpand(nb, TRUE);
    gtk_widget_set_vexpand(nb, TRUE);
    g_ptr_array_add(w->notebooks, g_object_ref(nb)); /* held: one may be removed */
    target(w, nb);
    return nb;
}

static void add_editor_tab(World* w, GtkWidget* nb, gint i) {
    EditorTab* t = g_new0(EditorTab, 1);
    t->container = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gchar* name = g_strdup_printf("%s-tab%d", gtk_widget_get_name(nb), i);
    t->view = gtk_text_view_new();
    gchar* vname = g_strdup_printf("%s-view", name);
    gtk_widget_set_name(t->view, vname);
    g_free(vname);
    gtk_widget_set_vexpand(t->view, TRUE);
    target(w, t->view);
    gtk_box_append(GTK_BOX(t->container), t->view);
    /* A command line under the view */
    gchar* cname = g_strdup_printf("%s-cmd", name);
    gtk_box_append(GTK_BOX(t->container), entry(w, cname));
    g_free(cname);
    page(nb, t->container, name);
    g_free(name);
    w->tabs = g_list_append(w->tabs, t);
    /* Most tabs are the app's */
    if (gtk_side_pick(6) != 0) w->app->editors = g_list_append(w->app->editors, t);
}

static void on_focus_widget(GObject* win, GParamSpec* pspec, gpointer data) {
    (void)win;
    (void)pspec;
    CALL(focus_route_focus_changed)(data);
}

static void build(World* w) {
    AppData* app = g_malloc0(sizeof(AppData));
    w->app = app;
    w->notebooks = g_ptr_array_new_with_free_func(g_object_unref);
    /* Sized once: the weak pointers live in the array */
    w->targets = g_ptr_array_sized_new(1024);
    /* Held: a page closed frees its lists and fields */
    w->lists = g_ptr_array_new_with_free_func(g_object_unref);
    w->entries = g_ptr_array_new_with_free_func(g_object_unref);
    w->tabs = NULL;
    memset(events, 0, sizeof events);
    app_events_subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, on_next);
    app_events_subscribe(app, APP_EVENT_FOCUS_PREV_PANEL, on_prev);
    app_events_subscribe(app, APP_EVENT_CLOSE_TAB, on_close);
    app->default_editor_mode = gtk_side_pick(7) - 1;

    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 1000, 600);
    app->window = GTK_WINDOW(w->win);
    GtkWidget* top = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(top), entry(w, "outside"));
    GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_vexpand(row, TRUE);
    gtk_box_append(GTK_BOX(top), row);

    /* The explorer */
    GtkWidget* scroll;
    GtkWidget* explorer = list(w, "explorer", FALSE, 1 + gtk_side_pick(40), &scroll);
    gtk_widget_set_size_request(scroll, 150, -1);
    app->tree_view = explorer;
    gtk_box_append(GTK_BOX(row), scroll);
    if (gtk_side_pick(3) != 0) {
        GtkSelectionModel* sel = gtk_list_view_get_model(GTK_LIST_VIEW(explorer));
        CALL(focus_route_attach_list)(app, explorer, GTK_SINGLE_SELECTION(sel));
    }

    /* The preview notebook */
    GtkWidget* pnb = new_notebook(w, "preview-nb", NULL);
    app->notebook = pnb;
    GtkWidget* preview = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->text_view = gtk_text_view_new();
    gtk_widget_set_name(app->text_view, "preview-text");
    gtk_widget_set_vexpand(app->text_view, TRUE);
    target(w, app->text_view);
    if (gtk_side_pick(2)) CALL(focus_route_mark_nav)(app->text_view);
    gtk_box_append(GTK_BOX(preview), app->text_view);
    page(pnb, preview, "preview");
    gint extra = gtk_side_pick(5);
    for (gint i = 0; i < extra; i++) {
        gchar* name = g_strdup_printf("page%d", i);
        switch (gtk_side_pick(4)) {
        case 0: page(pnb, list_page(w, name), name); break;
        case 1: { /* a widget marked to take the focus (a web page) */
            GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
            gchar* bname = g_strdup_printf("%s-button", name);
            GtkWidget* b = gtk_button_new_with_label(bname);
            gtk_widget_set_name(b, bname);
            target(w, b);
            gtk_box_append(GTK_BOX(box), b);
            gchar* mname = g_strdup_printf("%s-web", name);
            GtkWidget* web = entry(w, mname);
            CALL(focus_route_mark_focus)(web);
            gtk_box_append(GTK_BOX(box), web);
            g_free(mname);
            g_free(bname);
            page(pnb, box, name);
            break;
        }
        case 2: { /* nothing marked */
            GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
            gchar* ename = g_strdup_printf("%s-field", name);
            gtk_box_append(GTK_BOX(box), entry(w, ename));
            g_free(ename);
            page(pnb, box, name);
            break;
        }
        default: { /* a hidden page */
            GtkWidget* p = list_page(w, name);
            page(pnb, p, name);
            gtk_widget_set_visible(p, FALSE);
            break;
        }
        }
        g_free(name);
    }
    if (gtk_side_pick(5) != 0) CALL(focus_route_attach_notebook)(app, pnb);
    gtk_box_append(GTK_BOX(row), pnb);

    /* Editor notebooks */
    gint n_editors = 1 + gtk_side_pick(2);
    for (gint e = 0; e < n_editors; e++) {
        gchar* name = g_strdup_printf("editor%d", e);
        GtkWidget* nb = new_notebook(w, name, "editor-tabs");
        g_free(name);
        gint tabs = gtk_side_pick(4);
        for (gint i = 0; i < tabs; i++) add_editor_tab(w, nb, i);
        if (gtk_side_pick(3) == 0) { /* a list page among the editor tabs */
            page(nb, list_page(w, "etab-list"), "etab-list");
        }
        if (gtk_side_pick(5) != 0) CALL(focus_route_attach_notebook)(app, nb);
        gtk_box_append(GTK_BOX(row), nb);
    }

    /* The terminal notebook */
    GtkWidget* tnb = new_notebook(w, "terms", "term-tabs");
    gint terms = 1 + gtk_side_pick(2);
    for (gint i = 0; i < terms; i++) {
        gchar* name = g_strdup_printf("term%d", i);
        GtkWidget* t = entry(w, name);
        if (gtk_side_pick(2)) CALL(focus_route_mark_nav)(t);
        page(tnb, t, name);
        g_free(name);
    }
    gtk_box_append(GTK_BOX(row), tnb);

    gtk_window_set_child(GTK_WINDOW(w->win), top);
    g_signal_connect(w->win, "notify::focus-widget", G_CALLBACK(on_focus_widget), app);
    gtk_window_present(GTK_WINDOW(w->win));
    gtk_side_wait(w->win, 200);
    /* The pointer in the window: the keys typed go to it */
    const gchar* in[] = {"mousemove", "--window", "%w", "500", "5", NULL};
    gtk_side_xdotool(w->win, in);
    /* No window manager: the X input focus put on the window */
    const gchar* focus[] = {"windowfocus", "--sync", "%w", NULL};
    gtk_side_xdotool(w->win, focus);
    gtk_side_wait(w->win, 30);
}

/* A widget as a name: its own, or its nearest named ancestor's and its type */
static void name_of(GString* s, GtkWidget* widget) {
    if (widget == NULL) {
        g_string_append(s, "NULL");
        return;
    }
    GtkWidget* named = widget;
    while (named != NULL && g_strcmp0(gtk_widget_get_name(named), G_OBJECT_TYPE_NAME(named)) == 0) {
        named = gtk_widget_get_parent(named);
    }
    g_string_append(s, named != NULL ? gtk_widget_get_name(named) : "-");
    if (named != widget) g_string_append_printf(s, "/%s", G_OBJECT_TYPE_NAME(widget));
}

static void state(World* w, GString* s) {
    AppData* app = w->app;
    FocusInfo info;
    CALL(focus_route_get)(app, &info);
    g_string_append_printf(s, "\nfocus ");
    name_of(s, gtk_window_get_focus(GTK_WINDOW(w->win)));
    g_string_append_printf(s, " | area %d focus ", info.area);
    name_of(s, info.focus);
    g_string_append(s, " nb ");
    name_of(s, GTK_WIDGET(info.notebook));
    g_string_append(s, " page ");
    name_of(s, info.page);
    g_string_append_printf(s, " tab %d nav %d", g_list_index(w->tabs, info.tab), info.nav_keys);
    g_string_append_printf(s, "\nprefix %d recenter %d events %d %d %d\npages", app->nav_prefix, app->nav_recenter_step,
                           events[0], events[1], events[2]);
    for (guint i = 0; i < w->notebooks->len; i++) {
        GtkNotebook* nb = g_ptr_array_index(w->notebooks, i);
        g_string_append_printf(s, " %s:%d/%d", gtk_widget_get_name(GTK_WIDGET(nb)), gtk_notebook_get_current_page(nb),
                               gtk_notebook_get_n_pages(nb));
    }
    g_string_append(s, "\nlists");
    for (guint i = 0; i < w->lists->len; i++) {
        GtkWidget* l = g_ptr_array_index(w->lists, i);
        GtkSelectionModel* sel = GTK_IS_COLUMN_VIEW(l) ? gtk_column_view_get_model(GTK_COLUMN_VIEW(l))
                                                       : gtk_list_view_get_model(GTK_LIST_VIEW(l));
        GtkAdjustment* adj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(l));
        g_string_append_printf(s, " %s:%d@%.0f", gtk_widget_get_name(l),
                               (gint)gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(sel)),
                               adj != NULL ? gtk_adjustment_get_value(adj) : -1.0);
    }
    g_string_append(s, "\nfilters");
    for (guint i = 0; i < w->entries->len; i++) {
        GtkWidget* e = g_ptr_array_index(w->entries, i);
        gint a = 0, b = 0;
        gboolean sel = gtk_editable_get_selection_bounds(GTK_EDITABLE(e), &a, &b);
        g_string_append_printf(s, " [%s %d %d-%d]", gtk_editable_get_text(GTK_EDITABLE(e)), sel, a, b);
    }
    /* The history and the way back: the object data both sides keep */
    g_string_append(s, "\nhistory");
    GWeakRef* refs = g_object_get_data(G_OBJECT(w->win), "lookin-focus-history");
    for (gint i = 0; refs != NULL && i < 8; i++) {
        GtkWidget* p = g_weak_ref_get(&refs[i]);
        g_string_append_c(s, ' ');
        name_of(s, p);
        if (p != NULL) g_object_unref(p);
    }
    GWeakRef* back = g_object_get_data(G_OBJECT(w->win), "lookin-focus-back");
    GtkWidget* from = back != NULL ? g_weak_ref_get(back) : NULL;
    g_string_append(s, " back ");
    name_of(s, from);
    if (from != NULL) g_object_unref(from);
    g_string_append_printf(s, " hold %d", GPOINTER_TO_INT(g_object_get_data(G_OBJECT(w->win), "lookin-focus-hold")));
    g_string_append_printf(s, "\n%s", gtk_side_logged());
}

static gchar* watch_state(gpointer data) {
    GString* s = g_string_new(NULL);
    state(data, s);
    return g_string_free(s, FALSE);
}

/* A widget the focus may go to (NULL when the one drawn went away) */
static GtkWidget* some_target(World* w) {
    return g_ptr_array_index(w->targets, gtk_side_pick(w->targets->len));
}

static GtkWidget* some_page(World* w) {
    GtkNotebook* nb = g_ptr_array_index(w->notebooks, gtk_side_pick(w->notebooks->len));
    gint n = gtk_notebook_get_n_pages(nb), k = gtk_side_pick(8);
    return n > 0 ? gtk_notebook_get_nth_page(nb, k % n) : NULL;
}

static const gchar* const KEYS[] = {
    "j", "k", "g", "shift+g", "Next", "Prior", "Down", "Up", "Home", "End", "ctrl+End", "ctrl+Home",
    "ctrl+w", "w", "shift+w", "c", "t", "ctrl+Tab", "ctrl+shift+Tab", "F6", "shift+F6", "ctrl+x", "o", "Right",
    "Left", "z", "b", "ctrl+l", "slash", "question", "ctrl+f", "ctrl+s", "ctrl+r", "Escape", "Return", "ctrl+g",
    "Shift_L", "Control_L", "a", "ctrl+n", "ctrl+p", "alt+v", "ctrl+v", "ctrl+F4", "ctrl+Page_Down", "space",
};

/* Sequences of every mode: panel and tab keys, prefixes, recentering,
 * the search key (space separated) */
static const gchar* const SEQUENCES[] = {
    "F6", "shift+F6", "ctrl+w w", "ctrl+w shift+w", "ctrl+w c", "g t", "g shift+t", "ctrl+x o", "ctrl+x k",
    "ctrl+x Right", "ctrl+x Left", "g", "z", "z z", "z t", "z b", "ctrl+l", "ctrl+l ctrl+l", "ctrl+l ctrl+l ctrl+l",
    "j", "k", "shift+g", "g g", "ctrl+f", "slash", "ctrl+s", "Next", "Prior", "ctrl+Tab", "ctrl+shift+Tab",
    "ctrl+F4", "ctrl+w", "ctrl+x", "ctrl+n ctrl+n", "alt+less", "alt+greater", "ctrl+v", "alt+v", "Escape",
};

/* The pages holding widget brought to front, shown */
static void bring_to_front(GtkWidget* widget) {
    for (GtkWidget* x = widget; x != NULL; x = gtk_widget_get_parent(x)) {
        GtkWidget* parent = gtk_widget_get_parent(x);
        GtkWidget* nb = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK) : NULL;
        gint num = nb != NULL ? gtk_notebook_page_num(GTK_NOTEBOOK(nb), x) : -1;
        if (num >= 0) {
            gtk_widget_set_visible(x, TRUE);
            gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), num);
        }
    }
}

/* A widget of array still in the window, scanning from a drawn index, its
 * page brought to front (NULL if none) */
static GtkWidget* mapped_of(World* w, GPtrArray* array, gint which) {
    for (guint k = 0; k < array->len; k++) {
        GtkWidget* x = g_ptr_array_index(array, (which + k) % array->len);
        if (gtk_widget_get_root(x) == GTK_ROOT(w->win)) {
            bring_to_front(x);
            gtk_side_settle(w->win);
            if (gtk_widget_get_mapped(x)) return x;
        }
    }
    return NULL;
}

static void type_one(World* w, GString* s, const gchar* key) {
    g_string_append_printf(s, " %s", key);
    const gchar* args[] = {"key", "--clearmodifiers", key, NULL};
    gtk_side_xdotool(w->win, args);
    gtk_side_settle(w->win);
}

/* Keys in a filter field, with text in it or not */
static void filter_keys(World* w, GString* s) {
    static const gchar* const FILTER_KEYS[] = {"Escape", "Escape", "Return", "KP_Enter", "Down", "KP_Down",
                                               "ctrl+g", "a", "shift+Escape", "ctrl+Down"};
    gint which = gtk_side_pick(64), text = gtk_side_pick(3), n = 1 + gtk_side_pick(2);
    GtkWidget* e = w->entries->len > 0 ? mapped_of(w, w->entries, which) : NULL;
    if (e == NULL) {
        g_string_append(s, "filter keys: none shown");
        return;
    }
    g_string_append_printf(s, "filter %s text %d grab %d keys", gtk_widget_get_name(e), text,
                           gtk_widget_grab_focus(e));
    gtk_editable_set_text(GTK_EDITABLE(e), text == 0 ? "" : text == 1 ? "ab" : "row 1");
    gtk_side_settle(w->win);
    for (gint i = 0; i < n; i++) type_one(w, s, GTK_SIDE_SOME(FILTER_KEYS));
}

/* Page and row keys in a list on screen */
static void list_keys(World* w, GString* s) {
    static const gchar* const LIST_KEYS[] = {"Next", "Prior", "Next", "Home", "End", "j", "k", "shift+g", "Down",
                                             "Up", "ctrl+v", "alt+v", "ctrl+f", "ctrl+b", "ctrl+d", "ctrl+u"};
    gint which = gtk_side_pick(64), n = 1 + gtk_side_pick(3);
    GtkWidget* l = mapped_of(w, w->lists, which);
    if (l == NULL) {
        g_string_append(s, "list keys: none shown");
        return;
    }
    g_string_append_printf(s, "list %s grab %d keys", gtk_widget_get_name(l), gtk_widget_grab_focus(l));
    gtk_side_settle(w->win);
    for (gint i = 0; i < n; i++) type_one(w, s, GTK_SIDE_SOME(LIST_KEYS));
}

static void type_keys(World* w, GString* s) {
    /* Mostly where the keys of the module work: a list, a notebook's tab bar */
    gint where = gtk_side_pick(4), which = gtk_side_pick(64);
    GtkWidget* to = NULL;
    if (where <= 1) { /* a list on screen, from a drawn one on */
        for (guint k = 0; k < w->lists->len && to == NULL; k++) {
            GtkWidget* l = g_ptr_array_index(w->lists, (which + k) % w->lists->len);
            if (gtk_widget_get_mapped(l)) to = l;
        }
    } else if (where == 2) {
        to = g_ptr_array_index(w->notebooks, which % w->notebooks->len);
    }
    if (to != NULL && gtk_widget_get_mapped(to)) {
        g_string_append(s, "in ");
        name_of(s, to);
        g_string_append_printf(s, " %d ", gtk_widget_grab_focus(to));
        gtk_side_settle(w->win);
    }
    gint n = 1 + gtk_side_pick(3);
    g_string_append(s, "keys");
    gchar** seq = NULL;
    if (gtk_side_pick(3) != 0) { /* a sequence of the table, else random keys */
        seq = g_strsplit(GTK_SIDE_SOME(SEQUENCES), " ", -1);
        n = g_strv_length(seq);
    }
    for (gint i = 0; i < n; i++) {
        const gchar* key = seq != NULL ? seq[i] : GTK_SIDE_SOME(KEYS);
        g_string_append_printf(s, " %s", key);
        const gchar* args[] = {"key", "--clearmodifiers", key, NULL};
        gtk_side_xdotool(w->win, args);
        gtk_side_settle(w->win);
    }
    g_strfreev(seq);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w;
        build(&w);
        gtk_side_set_state(watch_state, &w);
        AppData* app = w.app;
        gint steps = 1 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(24);
            if (gtk_side_pick(6) == 0) app->default_editor_mode = gtk_side_pick(7) - 1;
            g_string_append_printf(s, "mode %d: ", app->default_editor_mode);
            switch (what) {
            case 0:
            case 1: {
                GtkWidget* t = some_target(&w);
                g_string_append(s, "grab ");
                name_of(s, t);
                if (t != NULL) g_string_append_printf(s, " %d", gtk_widget_grab_focus(t));
                break;
            }
            case 2: {
                GtkNotebook* nb = g_ptr_array_index(w.notebooks, gtk_side_pick(w.notebooks->len));
                gint step = gtk_side_pick(5) - 2;
                gboolean focus = gtk_side_pick(2);
                g_string_append_printf(s, "step %s %d %d: %d", gtk_widget_get_name(GTK_WIDGET(nb)), step, focus,
                                       CALL(focus_route_step_tab)(app, gtk_side_pick(10) ? nb : NULL, step, focus));
                break;
            }
            case 3: {
                GtkWidget* p = some_page(&w);
                g_string_append(s, "focus page ");
                name_of(s, p);
                CALL(focus_route_focus_page)(gtk_side_pick(10) ? app : NULL, p);
                break;
            }
            case 4:
            case 5:
            case 6:
            case 16:
            case 17:
            case 18: type_keys(&w, s); break;
            case 19:
            case 20: filter_keys(&w, s); break;
            case 21:
            case 22: list_keys(&w, s); break;
            case 7: { /* a page closed (not the Preview page: the program never closes it) */
                GtkWidget* p = some_page(&w);
                if (p == NULL || p == gtk_notebook_get_nth_page(GTK_NOTEBOOK(app->notebook), 0)) break;
                GtkNotebook* nb = GTK_NOTEBOOK(gtk_widget_get_ancestor(gtk_widget_get_parent(p), GTK_TYPE_NOTEBOOK));
                GtkWidget* t = CALL(focus_route_return_target)(app, p);
                g_string_append(s, "close ");
                name_of(s, p);
                g_string_append(s, " target ");
                name_of(s, t);
                g_object_ref(p);
                gtk_notebook_remove_page(nb, gtk_notebook_page_num(nb, p));
                for (GList* l = w.tabs; l != NULL; l = l->next) {
                    EditorTab* tab = l->data;
                    if (tab->container == p) app->editors = g_list_remove(app->editors, tab);
                }
                CALL(focus_route_return)(app, t, p);
                g_object_unref(p);
                break;
            }
            case 8: {
                gboolean hold = gtk_side_pick(3) != 0;
                g_string_append_printf(s, "hold %d", hold);
                CALL(focus_route_hold_history)(gtk_side_pick(10) ? app : NULL, hold);
                break;
            }
            case 9:
            case 23: {
                GtkWidget* from = gtk_side_pick(6) ? some_target(&w) : NULL;
                g_string_append(s, "preview from ");
                name_of(s, from);
                CALL(focus_route_preview_from)(app, from);
                gtk_side_settle(w.win);
                if (gtk_side_pick(3) == 0) { /* elsewhere first */
                    GtkWidget* t = some_target(&w);
                    if (t != NULL) gtk_widget_grab_focus(t);
                    gtk_side_settle(w.win);
                }
                g_string_append_printf(s, " back %d", CALL(focus_route_preview_back)(gtk_side_pick(10) ? app : NULL));
                break;
            }
            case 10: {
                GtkWidget* t = gtk_side_pick(5) ? some_target(&w) : NULL;
                NavAction action = gtk_side_pick(NAV_TAB_CLOSE + 3);
                g_string_append_printf(s, "action %d on ", action);
                name_of(s, t);
                CALL(focus_route_panel_action)(gtk_side_pick(10) ? app : NULL, t, action);
                break;
            }
            case 11: {
                GtkWidget* t = some_target(&w);
                gboolean nav = gtk_side_pick(2);
                g_string_append_printf(s, "mark %s ", nav ? "nav" : "focus");
                name_of(s, t);
                if (nav) {
                    CALL(focus_route_mark_nav)(t);
                } else {
                    CALL(focus_route_mark_focus)(t);
                }
                break;
            }
            case 12: { /* the focused widget goes away */
                GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(w.win));
                g_string_append(s, "remove ");
                name_of(s, f);
                /* The focused widget or its nearest ancestor of the harness in a
                 * box (an entry, not its text); not the preview's text view:
                 * the program never removes it */
                GtkWidget* x = f;
                while (x != NULL && !(g_ptr_array_find(w.targets, x, NULL) && GTK_IS_BOX(gtk_widget_get_parent(x)))) {
                    x = gtk_widget_get_parent(x);
                }
                if (x != NULL && x != app->text_view) gtk_box_remove(GTK_BOX(gtk_widget_get_parent(x)), x);
                if (gtk_side_pick(2) == 0) {
                    app->switching_ws = TRUE;
                    g_string_append(s, " switching");
                }
                gtk_side_settle(w.win);
                app->switching_ws = FALSE;
                break;
            }
            case 13: {
                if (w.lists->len == 0) break;
                GtkWidget* l = g_ptr_array_index(w.lists, gtk_side_pick(w.lists->len));
                GtkWidget* e = gtk_side_pick(3) && w.entries->len > 0
                                   ? g_ptr_array_index(w.entries, gtk_side_pick(w.entries->len))
                                   : NULL;
                g_string_append_printf(s, "search %s ", gtk_widget_get_name(l));
                name_of(s, e);
                CALL(focus_route_list_search)(gtk_side_pick(10) ? app : NULL, gtk_side_pick(10) ? l : NULL, e);
                if (e != NULL && gtk_side_pick(2)) gtk_editable_set_text(GTK_EDITABLE(e), gtk_side_pick(2) ? "ab" : "");
                break;
            }
            case 14: { /* a page hidden, or shown again (its lists mapped) */
                GtkWidget* p = some_page(&w);
                if (p == NULL) break;
                gboolean show = gtk_side_pick(3) != 0;
                g_string_append_printf(s, "show %d ", show);
                name_of(s, p);
                gtk_widget_set_visible(p, show);
                if (show) {
                    GtkNotebook* nb = GTK_NOTEBOOK(gtk_widget_get_ancestor(gtk_widget_get_parent(p), GTK_TYPE_NOTEBOOK));
                    gtk_notebook_set_current_page(nb, gtk_notebook_page_num(nb, p));
                }
                break;
            }
            default: {
                GtkWidget* p = some_page(&w);
                EditorTab* t = CALL(focus_route_page_tab)(gtk_side_pick(10) ? app : NULL, p);
                g_string_append_printf(s, "tab of ");
                name_of(s, p);
                g_string_append_printf(s, ": %d", g_list_index(w.tabs, t));
                break;
            }
            }
            gtk_side_settle(w.win);
            state(&w, s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        gtk_side_set_state(NULL, NULL);
        for (guint i = 0; i < w.targets->len; i++) {
            if (w.targets->pdata[i] != NULL) {
                g_object_remove_weak_pointer(G_OBJECT(w.targets->pdata[i]), &w.targets->pdata[i]);
            }
        }
        g_signal_handlers_disconnect_by_func(w.win, on_focus_widget, app);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        g_list_free_full(w.tabs, g_free);
        g_list_free(app->editors);
        g_ptr_array_unref(w.notebooks);
        g_ptr_array_unref(w.targets);
        g_ptr_array_unref(w.lists);
        g_ptr_array_unref(w.entries);
        /* app is leaked: idles of the module may still name it */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "focus_route", run);
}

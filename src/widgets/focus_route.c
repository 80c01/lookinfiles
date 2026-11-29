/* Keyboard focus routing: which panel or page owns the focus, tab switching,
 * global mode keys in list pages. */
#include "widgets/focus_route.h"
#include "core/app_events.h"
#include "widgets/panels.h"

#include <string.h>

#define NAV_MARK "lookin-nav-keys"
#define FOCUS_MARK "lookin-focus-target"
#define EDITOR_TABS_GROUP "editor-tabs"
#define TERM_TABS_GROUP "term-tabs" /* terminal.h */

/* A terminal, also when dragged into an editor notebook */
static gboolean is_terminal(GtkWidget* w) {
#ifdef HAVE_VTE
    return VTE_IS_TERMINAL(w);
#else
    (void)w;
    return FALSE;
#endif
}

static gboolean is_terminal_notebook(GtkWidget* w) {
    return w != NULL && GTK_IS_NOTEBOOK(w) &&
           g_strcmp0(gtk_notebook_get_group_name(GTK_NOTEBOOK(w)), TERM_TABS_GROUP) == 0;
}

void focus_route_mark_nav(GtkWidget* widget) {
    if (widget != NULL) {
        g_object_set_data(G_OBJECT(widget), NAV_MARK, GINT_TO_POINTER(1));
    }
}

void focus_route_mark_focus(GtkWidget* widget) {
    if (widget != NULL) {
        g_object_set_data(G_OBJECT(widget), FOCUS_MARK, GINT_TO_POINTER(1));
    }
}

EditorTab* focus_route_page_tab(AppData* app, GtkWidget* page) {
    if (app == NULL || page == NULL) return NULL;
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = (EditorTab*)l->data;
        if (t != NULL && t->container == page) return t;
    }
    return NULL;
}

static void classify_page(AppData* app, FocusInfo* info, GtkNotebook* nb, GtkWidget* page) {
    info->notebook = nb;
    info->page = page;
    if (page == NULL) return;
    info->tab = focus_route_page_tab(app, page);
    if (info->tab != NULL) {
        info->area = FOCUS_AREA_EDITOR;
    } else if (app->text_view != NULL && gtk_widget_is_ancestor(app->text_view, page)) {
        info->area = FOCUS_AREA_PREVIEW;
    } else {
        info->area = FOCUS_AREA_PAGE;
    }
}

/* page is a page of a notebook (GTK puts pages in an internal box) */
static GtkNotebook* notebook_of_page(GtkWidget* page) {
    GtkWidget* parent = gtk_widget_get_parent(page);
    GtkWidget* nb = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK) : NULL;
    if (nb != NULL && gtk_notebook_page_num(GTK_NOTEBOOK(nb), page) >= 0) {
        return GTK_NOTEBOOK(nb);
    }
    return NULL;
}

static GtkWidget* current_page(GtkNotebook* nb) {
    gint cur = gtk_notebook_get_current_page(nb);
    return cur >= 0 ? gtk_notebook_get_nth_page(nb, cur) : NULL;
}

void focus_route_get(AppData* app, FocusInfo* info) {
    memset(info, 0, sizeof(*info));
    if (app == NULL || app->window == NULL) return;
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(app->window));
    info->focus = focus;
    for (GtkWidget* w = focus; w != NULL; w = gtk_widget_get_parent(w)) {
        if (g_object_get_data(G_OBJECT(w), NAV_MARK) != NULL) {
            info->nav_keys = TRUE;
        }
        if (app->tree_view != NULL && w == GTK_WIDGET(app->tree_view)) {
            info->area = FOCUS_AREA_EXPLORER;
            return;
        }
        if (is_terminal_notebook(w)) {
            info->nav_keys = FALSE; /* a terminal pane: not one of the areas above */
            return;
        }
        if (GTK_IS_NOTEBOOK(w)) {
            /* Tab bar (the notebook itself or a tab label): its current page */
            classify_page(app, info, GTK_NOTEBOOK(w), current_page(GTK_NOTEBOOK(w)));
            info->nav_keys = FALSE;
            return;
        }
        GtkNotebook* nb = notebook_of_page(w);
        if (nb != NULL && (is_terminal_notebook(GTK_WIDGET(nb)) || is_terminal(w))) {
            info->nav_keys = FALSE;
            return;
        }
        if (nb != NULL) {
            classify_page(app, info, nb, w);
            return;
        }
    }
    info->nav_keys = FALSE; /* a marked widget outside the panels above */
}

/* First widget marked with focus_route_mark_nav() or focus_route_mark_focus() under w */
static GtkWidget* find_marked(GtkWidget* w) {
    if (g_object_get_data(G_OBJECT(w), NAV_MARK) != NULL || g_object_get_data(G_OBJECT(w), FOCUS_MARK) != NULL) {
        return w;
    }
    if (GTK_IS_LIST_VIEW(w) || GTK_IS_COLUMN_VIEW(w) || GTK_IS_TEXT_VIEW(w)) return NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        /* Not the hidden pages of a GtkStack (the views of the Git tab) */
        if (!gtk_widget_get_visible(c) || !gtk_widget_get_child_visible(c)) continue;
        GtkWidget* found = find_marked(c);
        if (found != NULL) return found;
    }
    return NULL;
}

/* Focus a GtkColumnView or GtkListView, on its selected row. The page's
 * first focusable widget may be a filter field above the list. */
static gboolean focus_list(GtkWidget* list) {
    GtkSelectionModel* sel = GTK_IS_COLUMN_VIEW(list) ? gtk_column_view_get_model(GTK_COLUMN_VIEW(list))
                                                      : gtk_list_view_get_model(GTK_LIST_VIEW(list));
    guint pos = GTK_IS_SINGLE_SELECTION(sel) ? gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(sel))
                                             : GTK_INVALID_LIST_POSITION;
    /* The list's focus row (scroll_to does not take the keyboard focus from
     * another widget: grab_focus() then does, on that row) */
    if (pos != GTK_INVALID_LIST_POSITION && pos < g_list_model_get_n_items(G_LIST_MODEL(sel))) {
        if (GTK_IS_COLUMN_VIEW(list)) {
            gtk_column_view_scroll_to(GTK_COLUMN_VIEW(list), pos, NULL, GTK_LIST_SCROLL_FOCUS, NULL);
        } else {
            gtk_list_view_scroll_to(GTK_LIST_VIEW(list), pos, GTK_LIST_SCROLL_FOCUS, NULL);
        }
    }
    GtkRoot* root = gtk_widget_get_root(list);
    GtkWidget* focus = root != NULL ? gtk_root_get_focus(root) : NULL;
    if (focus == NULL || (focus != list && !gtk_widget_is_ancestor(focus, list))) {
        gtk_widget_grab_focus(list);
        focus = root != NULL ? gtk_root_get_focus(root) : NULL;
    }
    return focus != NULL && (focus == list || gtk_widget_is_ancestor(focus, list));
}

void focus_route_focus_page(AppData* app, GtkWidget* page) {
    if (app == NULL || page == NULL) return;
    EditorTab* tab = focus_route_page_tab(app, page);
    GtkWidget* target = NULL;
    if (tab != NULL) {
        target = tab->view;
    } else if (app->text_view != NULL && gtk_widget_is_ancestor(app->text_view, page)) {
        target = app->text_view;
    } else {
        target = find_marked(page);
    }
    if (target != NULL && (GTK_IS_COLUMN_VIEW(target) || GTK_IS_LIST_VIEW(target))) {
        if (focus_list(target)) return;
    } else if (target != NULL && gtk_widget_grab_focus(target)) {
        return;
    }
    gtk_widget_child_focus(page, GTK_DIR_TAB_FORWARD);
}

gboolean focus_route_step_tab(AppData* app, GtkNotebook* nb, gint step, gboolean focus) {
    if (nb == NULL) return FALSE;
    gint n = gtk_notebook_get_n_pages(nb);
    gint cur = gtk_notebook_get_current_page(nb);
    if (n <= 1 || cur < 0) return FALSE;
    gint dir = step < 0 ? -1 : 1;
    gint p = cur;
    /* Hidden pages (the Git tab outside a repository) are skipped */
    for (gint i = 1; i < n; i++) {
        p = ((p + dir) % n + n) % n;
        GtkWidget* page = gtk_notebook_get_nth_page(nb, p);
        if (page != NULL && gtk_widget_get_visible(page)) {
            gtk_notebook_set_current_page(nb, p);
            if (focus) focus_route_focus_page(app, page);
            return TRUE;
        }
    }
    return FALSE;
}

static gboolean is_tab_notebook(AppData* app, GtkWidget* w) {
    return w != NULL && GTK_IS_NOTEBOOK(w) &&
           (w == app->notebook ||
            g_strcmp0(gtk_notebook_get_group_name(GTK_NOTEBOOK(w)), EDITOR_TABS_GROUP) == 0);
}

/* After a click on a tab, GTK leaves the focus on the notebook: give it to
 * the page, where the keys of its mode work */
static gboolean redirect_idle(gpointer data) {
    AppData* app = (AppData*)data;
    GtkWidget* focus = app->window != NULL ? gtk_window_get_focus(GTK_WINDOW(app->window)) : NULL;
    if (is_tab_notebook(app, focus)) {
        focus_route_focus_page(app, current_page(GTK_NOTEBOOK(focus)));
    }
    return G_SOURCE_REMOVE;
}

/* --- Focus history: the panes focused last, newest first */

#define HISTORY_LEN 8
#define HISTORY_KEY "lookin-focus-history"
#define HOLD_KEY "lookin-focus-hold"

typedef struct {
    GWeakRef refs[HISTORY_LEN];
} FocusHistory;

static void history_free(gpointer data) {
    FocusHistory* h = data;
    for (gint i = 0; i < HISTORY_LEN; i++) g_weak_ref_clear(&h->refs[i]);
    g_free(h);
}

static FocusHistory* history(AppData* app) {
    if (app->window == NULL) return NULL;
    FocusHistory* h = g_object_get_data(G_OBJECT(app->window), HISTORY_KEY);
    if (h == NULL) {
        h = g_new0(FocusHistory, 1);
        for (gint i = 0; i < HISTORY_LEN; i++) g_weak_ref_init(&h->refs[i], NULL);
        g_object_set_data_full(G_OBJECT(app->window), HISTORY_KEY, h, history_free);
    }
    return h;
}

/* The pane a focused widget stands for: the explorer list, a notebook page
 * (its tab bar too), else the widget itself (terminal pane...) */
static GtkWidget* pane_of(AppData* app, GtkWidget* focus) {
    for (GtkWidget* w = focus; w != NULL; w = gtk_widget_get_parent(w)) {
        if (app->tree_view != NULL && w == GTK_WIDGET(app->tree_view)) return w;
        if (GTK_IS_NOTEBOOK(w)) return current_page(GTK_NOTEBOOK(w));
        if (notebook_of_page(w) != NULL) return w;
    }
    return focus;
}

static void history_push(AppData* app, GtkWidget* pane) {
    FocusHistory* h = history(app);
    if (h == NULL || pane == NULL) return;
    GtkWidget* old[HISTORY_LEN];
    for (gint i = 0; i < HISTORY_LEN; i++) old[i] = g_weak_ref_get(&h->refs[i]);
    gint n = 0;
    g_weak_ref_set(&h->refs[n++], pane);
    for (gint i = 0; i < HISTORY_LEN; i++) {
        if (old[i] != NULL && old[i] != pane && n < HISTORY_LEN) {
            g_weak_ref_set(&h->refs[n++], old[i]);
        }
    }
    while (n < HISTORY_LEN) g_weak_ref_set(&h->refs[n++], NULL);
    for (gint i = 0; i < HISTORY_LEN; i++) {
        if (old[i] != NULL) g_object_unref(old[i]);
    }
}

/* The pane is still in the window and shown (a page: its notebook is) */
static gboolean pane_usable(AppData* app, GtkWidget* pane) {
    if (pane == NULL || gtk_widget_get_root(pane) != GTK_ROOT(app->window)) return FALSE;
    GtkNotebook* nb = notebook_of_page(pane);
    if (nb != NULL) {
        return gtk_widget_get_visible(pane) && gtk_widget_get_mapped(GTK_WIDGET(nb));
    }
    return gtk_widget_get_mapped(pane);
}

static gboolean focus_pane(AppData* app, GtkWidget* pane) {
    if (!pane_usable(app, pane)) return FALSE;
    GtkNotebook* nb = notebook_of_page(pane);
    if (nb != NULL) {
        gtk_notebook_set_current_page(nb, gtk_notebook_page_num(nb, pane));
        focus_route_focus_page(app, pane);
        return TRUE;
    }
    return gtk_widget_grab_focus(pane);
}

/* Focus the most recent pane still shown that is not leaving (nor inside it) */
static gboolean focus_recent(AppData* app, GtkWidget* leaving) {
    FocusHistory* h = history(app);
    if (h == NULL) return FALSE;
    gboolean done = FALSE;
    for (gint i = 0; i < HISTORY_LEN && !done; i++) {
        GtkWidget* pane = g_weak_ref_get(&h->refs[i]);
        if (pane == NULL) continue;
        if (leaving == NULL || (pane != leaving && !gtk_widget_is_ancestor(pane, leaving))) {
            done = focus_pane(app, pane);
        }
        g_object_unref(pane);
    }
    return done;
}

GtkWidget* focus_route_return_target(AppData* app, GtkWidget* page) {
    if (app == NULL || app->window == NULL || page == NULL) return NULL;
    FocusInfo info;
    focus_route_get(app, &info);
    gboolean inside = info.page == page ||
                      (info.focus != NULL && gtk_widget_is_ancestor(info.focus, page));
    if (!inside) return NULL;
    FocusHistory* h = history(app);
    if (h == NULL) return NULL;
    for (gint i = 0; i < HISTORY_LEN; i++) {
        GtkWidget* pane = g_weak_ref_get(&h->refs[i]);
        if (pane == NULL) continue;
        if (pane != page && !gtk_widget_is_ancestor(pane, page)) return pane;
        g_object_unref(pane);
    }
    return g_object_ref(page); /* no earlier pane: any pane still shown */
}

void focus_route_return(AppData* app, GtkWidget* target, GtkWidget* closed) {
    if (target == NULL) return;
    if (app != NULL && app->window != NULL && (target == closed || !focus_pane(app, target))) {
        focus_recent(app, closed);
    }
    g_object_unref(target);
}

void focus_route_hold_history(AppData* app, gboolean hold) {
    if (app == NULL || app->window == NULL) return;
    gint n = GPOINTER_TO_INT(g_object_get_data(G_OBJECT(app->window), HOLD_KEY));
    n = hold ? n + 1 : MAX(n - 1, 0);
    g_object_set_data(G_OBJECT(app->window), HOLD_KEY, GINT_TO_POINTER(n));
}

static gboolean history_held(AppData* app) {
    return app->window != NULL &&
           GPOINTER_TO_INT(g_object_get_data(G_OBJECT(app->window), HOLD_KEY)) > 0;
}

/* The focused widget went away (its tab closed...): back to the last pane */
static gboolean lost_focus_idle(gpointer data) {
    AppData* app = (AppData*)data;
    if (app->window != NULL && gtk_window_get_focus(GTK_WINDOW(app->window)) == NULL &&
        !app->switching_ws && !app_layout_held(app)) {
        focus_recent(app, NULL);
    }
    return G_SOURCE_REMOVE;
}

/* --- Escape in the Preview page: back to the widget that sent the focus there */

#define BACK_KEY "lookin-focus-back"

static void back_free(gpointer data) {
    GWeakRef* ref = data;
    g_weak_ref_clear(ref);
    g_free(ref);
}

static GtkWidget* preview_page(AppData* app) {
    return app->notebook != NULL ? gtk_notebook_get_nth_page(GTK_NOTEBOOK(app->notebook), 0) : NULL;
}

static void set_back(AppData* app, GtkWidget* from) {
    if (app->window == NULL) return;
    if (from == NULL) {
        g_object_set_data(G_OBJECT(app->window), BACK_KEY, NULL);
        return;
    }
    GWeakRef* ref = g_new0(GWeakRef, 1);
    g_weak_ref_init(ref, from);
    g_object_set_data_full(G_OBJECT(app->window), BACK_KEY, ref, back_free);
}

void focus_route_preview_from(AppData* app, GtkWidget* from) {
    if (app == NULL) return;
    GtkWidget* page = preview_page(app);
    if (page == NULL) return;
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    focus_route_focus_page(app, page);
    set_back(app, from != NULL && !gtk_widget_is_ancestor(from, page) ? from : NULL);
}

gboolean focus_route_preview_back(AppData* app) {
    if (app == NULL || app->window == NULL) return FALSE;
    GWeakRef* ref = g_object_get_data(G_OBJECT(app->window), BACK_KEY);
    GtkWidget* from = ref != NULL ? g_weak_ref_get(ref) : NULL;
    set_back(app, NULL);
    if (from == NULL) return FALSE;
    GtkWidget* pane = pane_of(app, from);
    gboolean done = FALSE;
    if (pane_usable(app, pane)) {
        GtkNotebook* nb = notebook_of_page(pane);
        if (nb != NULL) gtk_notebook_set_current_page(nb, gtk_notebook_page_num(nb, pane));
        done = gtk_widget_get_mapped(from) && gtk_widget_grab_focus(from);
        if (!done) done = focus_pane(app, pane);
    }
    g_object_unref(from);
    return done;
}

void focus_route_focus_changed(AppData* app) {
    if (app == NULL) return;
    app->nav_prefix = NAV_PREFIX_NONE;
    app->nav_recenter_step = 0;
    GtkWidget* focus = app->window != NULL ? gtk_window_get_focus(GTK_WINDOW(app->window)) : NULL;
    if (focus == NULL) {
        g_idle_add(lost_focus_idle, app);
    } else if (is_tab_notebook(app, focus)) {
        g_idle_add(redirect_idle, app);
    } else if (!history_held(app)) {
        GtkWidget* pane = pane_of(app, focus);
        history_push(app, pane);
        if (pane != preview_page(app)) set_back(app, NULL); /* left the preview: Escape no longer goes back */
    }
}

void focus_route_panel_action(AppData* app, GtkWidget* widget, NavAction action) {
    if (app == NULL) return;
    switch (action) {
    case NAV_PANEL_NEXT: app_emit(app, APP_EVENT_FOCUS_NEXT_PANEL); break;
    case NAV_PANEL_PREV: app_emit(app, APP_EVENT_FOCUS_PREV_PANEL); break;
    case NAV_TAB_CLOSE: app_emit(app, APP_EVENT_CLOSE_TAB); break;
    case NAV_TAB_NEXT:
    case NAV_TAB_PREV: {
        GtkWidget* nb = widget != NULL ? gtk_widget_get_ancestor(widget, GTK_TYPE_NOTEBOOK) : NULL;
        if (nb != NULL) focus_route_step_tab(app, GTK_NOTEBOOK(nb), action == NAV_TAB_NEXT ? 1 : -1, TRUE);
        break;
    }
    default: break;
    }
}

/* --- Panel and tab keys of the global mode in every page of a notebook */

static gboolean on_notebook_key(GtkEventControllerKey* ctrl, guint keyval, guint keycode,
                                GdkModifierType state, gpointer data) {
    (void)keycode;
    AppData* app = data;
    /* Editor tabs, the preview and terminals have their own keys */
    FocusInfo info;
    focus_route_get(app, &info);
    if (info.area != FOCUS_AREA_PAGE) return FALSE;
    NavPrefix next = NAV_PREFIX_NONE;
    NavAction action = nav_keys_lookup(app_nav_style(app), (NavPrefix)app->nav_prefix, keyval, state, &next);
    app->nav_prefix = next;
    switch (action) {
    case NAV_PENDING: return TRUE;
    case NAV_PANEL_NEXT:
    case NAV_PANEL_PREV:
    case NAV_TAB_CLOSE:
    case NAV_TAB_NEXT:
    case NAV_TAB_PREV:
        focus_route_panel_action(app, gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(ctrl)), action);
        return TRUE;
    default: return FALSE;
    }
}

void focus_route_attach_notebook(AppData* app, GtkWidget* notebook) {
    if (app == NULL || notebook == NULL) return;
    GtkEventController* keys = gtk_event_controller_key_new();
    g_signal_connect(keys, "key-pressed", G_CALLBACK(on_notebook_key), app);
    gtk_widget_add_controller(notebook, keys);
}

/* --- Global mode keys in list pages */

typedef struct {
    AppData* app;
    GtkSingleSelection* selection;
} ListNav;

static void list_select(GtkWidget* list, ListNav* ln, guint pos) {
    gtk_single_selection_set_selected(ln->selection, pos);
    GtkListScrollFlags flags = GTK_LIST_SCROLL_FOCUS | GTK_LIST_SCROLL_SELECT;
    if (GTK_IS_LIST_VIEW(list)) {
        gtk_list_view_scroll_to(GTK_LIST_VIEW(list), pos, flags, NULL);
    } else if (GTK_IS_COLUMN_VIEW(list)) {
        gtk_column_view_scroll_to(GTK_COLUMN_VIEW(list), pos, NULL, flags, NULL);
    }
}

/* Rows shown at once, from the scroll adjustment */
static guint list_page_rows(GtkWidget* list, guint n) {
    GtkAdjustment* adj = GTK_IS_SCROLLABLE(list) ? gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(list)) : NULL;
    gdouble upper = adj != NULL ? gtk_adjustment_get_upper(adj) : 0.0;
    if (upper <= 0.0 || n == 0) return 10;
    guint rows = (guint)(gtk_adjustment_get_page_size(adj) * n / upper);
    return rows > 1 ? rows - 1 : 1; /* one row of the page stays in view */
}

/* Scroll so that the selected row sits at align of the viewport (0 top, 0.5
 * middle, 1 bottom: Vim zt / zz / zb, Emacs C-l) */
static void list_scroll(GtkWidget* list, guint pos, guint n, gdouble align) {
    GtkAdjustment* adj = GTK_IS_SCROLLABLE(list) ? gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(list)) : NULL;
    gdouble upper = adj != NULL ? gtk_adjustment_get_upper(adj) : 0.0;
    if (adj == NULL || upper <= 0.0 || n == 0 || pos >= n) return;
    gdouble h = upper / n;
    gdouble page = gtk_adjustment_get_page_size(adj);
    gdouble value = pos * h - align * (page - h);
    gdouble max = upper - page;
    gtk_adjustment_set_value(adj, CLAMP(value, 0.0, MAX(max, 0.0)));
}

static gboolean is_modifier_key(guint keyval) {
    return (keyval >= GDK_KEY_Shift_L && keyval <= GDK_KEY_Hyper_R) ||
           keyval == GDK_KEY_ISO_Level3_Shift || keyval == GDK_KEY_ISO_Level5_Shift;
}

#define LIST_SEARCH_KEY "lookin-list-search"

static gboolean on_list_key(GtkEventControllerKey* controller, guint keyval, guint keycode,
                            GdkModifierType state, gpointer data) {
    (void)keycode;
    ListNav* ln = (ListNav*)data;
    AppData* app = ln->app;
    GtkWidget* list = gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(controller));
    NavPrefix next = NAV_PREFIX_NONE;
    NavAction action = nav_keys_lookup(app_nav_style(app), (NavPrefix)app->nav_prefix, keyval, state, &next);
    app->nav_prefix = next;
    if (action != NAV_RECENTER && action != NAV_PENDING && !is_modifier_key(keyval)) {
        app->nav_recenter_step = 0;
    }

    guint n = g_list_model_get_n_items(G_LIST_MODEL(ln->selection));
    guint cur = gtk_single_selection_get_selected(ln->selection);
    gboolean none = cur == GTK_INVALID_LIST_POSITION || cur >= n;
    switch (action) {
    case NAV_NONE:
    case NAV_FORWARD:
    case NAV_BACKWARD:
        return FALSE; /* Enter activates, Left / Right are the list's */
    case NAV_DOWN:
        if (n > 0) list_select(list, ln, none ? 0 : MIN(cur + 1, n - 1));
        return TRUE;
    case NAV_UP:
        if (n > 0) list_select(list, ln, none || cur == 0 ? 0 : cur - 1);
        return TRUE;
    case NAV_FIRST:
        if (n > 0) list_select(list, ln, 0);
        return TRUE;
    case NAV_LAST:
        if (n > 0) list_select(list, ln, n - 1);
        return TRUE;
    case NAV_PAGE_DOWN:
        if (n > 0) list_select(list, ln, none ? 0 : MIN(cur + list_page_rows(list, n), n - 1));
        return TRUE;
    case NAV_PAGE_UP: {
        guint rows = list_page_rows(list, n);
        if (n > 0) list_select(list, ln, none || cur < rows ? 0 : cur - rows);
        return TRUE;
    }
    case NAV_CENTER:
        if (!none) list_scroll(list, cur, n, 0.5);
        return TRUE;
    case NAV_TOP:
        if (!none) list_scroll(list, cur, n, 0.0);
        return TRUE;
    case NAV_BOTTOM:
        if (!none) list_scroll(list, cur, n, 1.0);
        return TRUE;
    case NAV_RECENTER: {
        static const gdouble align[] = {0.5, 0.0, 1.0};
        if (!none) list_scroll(list, cur, n, align[app->nav_recenter_step % 3]);
        app->nav_recenter_step = (app->nav_recenter_step + 1) % 3;
        return TRUE;
    }
    case NAV_PANEL_NEXT:
    case NAV_PANEL_PREV:
    case NAV_TAB_CLOSE:
    case NAV_TAB_NEXT:
    case NAV_TAB_PREV:
        focus_route_panel_action(app, list, action);
        return TRUE;
    case NAV_SEARCH:
    case NAV_SEARCH_BACKWARD: {
        GtkWidget* entry = g_object_get_data(G_OBJECT(list), LIST_SEARCH_KEY);
        if (entry != NULL && gtk_widget_get_visible(entry)) {
            gtk_widget_grab_focus(entry);
            gtk_editable_select_region(GTK_EDITABLE(entry), 0, -1);
        }
        return TRUE;
    }
    default:
        return TRUE; /* prefixes, and keys a list has no use for */
    }
}

static void list_nav_free(gpointer data, GClosure* closure) {
    (void)closure;
    g_free(data);
}

void focus_route_attach_list(AppData* app, GtkWidget* list, GtkSingleSelection* selection) {
    if (app == NULL || list == NULL || selection == NULL) return;
    ListNav* ln = g_new0(ListNav, 1);
    ln->app = app;
    ln->selection = selection;
    focus_route_mark_nav(list);
    GtkEventController* keys = gtk_event_controller_key_new();
    gtk_event_controller_set_propagation_phase(keys, GTK_PHASE_CAPTURE);
    g_signal_connect_data(keys, "key-pressed", G_CALLBACK(on_list_key), ln,
                          list_nav_free, 0);
    gtk_widget_add_controller(list, keys);
}

/* The list a filter field goes back to */
typedef struct {
    AppData* app;
    GtkWidget* list; /* not owned: the list holds the field */
} ListFilter;

static void list_filter_free(gpointer data, GClosure* closure) {
    (void)closure;
    g_free(data);
}

/* Focus list, on its first row when none is selected */
static void focus_list_from_filter(GtkWidget* list) {
    GtkSelectionModel* sel = GTK_IS_COLUMN_VIEW(list) ? gtk_column_view_get_model(GTK_COLUMN_VIEW(list))
                             : GTK_IS_LIST_VIEW(list) ? gtk_list_view_get_model(GTK_LIST_VIEW(list))
                                                      : NULL;
    if (GTK_IS_SINGLE_SELECTION(sel) && g_list_model_get_n_items(G_LIST_MODEL(sel)) > 0 &&
        gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(sel)) == GTK_INVALID_LIST_POSITION) {
        gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(sel), 0);
    }
    gtk_widget_grab_focus(list);
}

static gboolean on_list_filter_key(GtkEventControllerKey* ctrl, guint keyval, guint keycode,
                                   GdkModifierType state, gpointer data) {
    (void)keycode;
    ListFilter* lf = data;
    GtkWidget* entry = gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(ctrl));
    GdkModifierType mods = state & (GDK_CONTROL_MASK | GDK_ALT_MASK | GDK_SHIFT_MASK);
    gboolean cancel = (mods == 0 && keyval == GDK_KEY_Escape) ||
                      (mods == GDK_CONTROL_MASK && gdk_keyval_to_lower(keyval) == GDK_KEY_g &&
                       app_nav_style(lf->app) == NAV_STYLE_EMACS);
    if (cancel) {
        const gchar* text = gtk_editable_get_text(GTK_EDITABLE(entry));
        if (text != NULL && text[0] != '\0') {
            gtk_editable_set_text(GTK_EDITABLE(entry), "");
        } else {
            focus_list_from_filter(lf->list);
        }
        return TRUE;
    }
    if (mods == 0 && (keyval == GDK_KEY_Return || keyval == GDK_KEY_KP_Enter || keyval == GDK_KEY_ISO_Enter ||
                      keyval == GDK_KEY_Down || keyval == GDK_KEY_KP_Down)) {
        focus_list_from_filter(lf->list);
        return TRUE;
    }
    return FALSE;
}

/* The list came on screen (its page shown): GtkNotebook gave the focus to
 * the first focusable widget of the page, the filter field above the list;
 * an empty field gives it to the list, where the keys of the mode work */
static gboolean list_mapped_idle(gpointer data) {
    GtkWidget* list = data;
    GtkWidget* entry = g_object_get_data(G_OBJECT(list), LIST_SEARCH_KEY);
    GtkRoot* root = gtk_widget_get_root(list);
    GtkWidget* focus = root != NULL ? gtk_root_get_focus(root) : NULL;
    if (entry != NULL && focus != NULL && gtk_widget_get_mapped(list) &&
        (focus == entry || gtk_widget_is_ancestor(focus, entry))) {
        const gchar* text = gtk_editable_get_text(GTK_EDITABLE(entry));
        if (text == NULL || text[0] == '\0') focus_list(list);
    }
    g_object_unref(list);
    return G_SOURCE_REMOVE;
}

static void on_list_mapped(GtkWidget* list, gpointer data) {
    (void)data;
    g_idle_add(list_mapped_idle, g_object_ref(list));
}

void focus_route_list_search(AppData* app, GtkWidget* list, GtkWidget* entry) {
    if (list == NULL) return;
    if (entry == NULL) {
        g_object_set_data(G_OBJECT(list), LIST_SEARCH_KEY, NULL);
        return;
    }
    g_object_set_data_full(G_OBJECT(list), LIST_SEARCH_KEY, g_object_ref(entry), g_object_unref);
    g_signal_connect(list, "map", G_CALLBACK(on_list_mapped), NULL);
    ListFilter* lf = g_new0(ListFilter, 1);
    lf->app = app;
    lf->list = list;
    GtkEventController* keys = gtk_event_controller_key_new();
    gtk_event_controller_set_propagation_phase(keys, GTK_PHASE_CAPTURE);
    g_signal_connect_data(keys, "key-pressed", G_CALLBACK(on_list_filter_key), lf, list_filter_free, 0);
    gtk_widget_add_controller(entry, keys);
}

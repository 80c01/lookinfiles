/* Differential test of panels (tools/rust_difftest.sh src/widgets/panels.c),
 * on the frame of gtk_side.h (each side in a process and an X server of its
 * own; the pointer moved, pressed and released through XTest with xdotool).
 *
 * Each round builds a window like the program's: the workspace box with the
 * help panel and the main paned (the explorer with its rows; the right
 * paned, horizontal or vertical, with the editor paned (the viewer and the
 * editor, a notebook or two split notebooks) and the terminal panel with a
 * terminal paned of its own); the four paneds wired, the size badge attached
 * or not; random workspaces (count, current, panels shown, fractions),
 * editor tabs (the last focused one in the list, out of it, none) and some
 * panels hidden. Then random steps: the navigation style of a mode; the
 * focus put in a field of a panel, of a notebook, outside or nowhere (a
 * notebook removed first at times), then the focused-panel highlight; the
 * workspace width with the box, the window, the main paned or the help
 * panel missing, hidden or narrow; a handle dragged (pressed on it, near
 * it, on a nested handle, away; moved one to three times; released), double
 * clicked, or hovered, then a button of the split handle menu activated;
 * the layout held or a workspace switch under way; a position set by the
 * program; fullscreen toggled; the explorer's widths. Compared after each
 * step: the results, the panels and notebooks highlighted, every handle's
 * position, the workspace's fractions, the terminal paned's fraction, the
 * layout events emitted, the drag state, the size badge (shown, its text),
 * the split handle menu's widgets, every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "widgets/panels.h"
#include "core/app_events.h"
#include "gtk_side.h"

NavStyle c_app_nav_style(AppData* app);
gboolean c_window_is_fullscreen(GtkWindow* win);
void c_toggle_fullscreen(GtkWindow* window);
gboolean c_update_active_panel_highlight(AppData* app);
gint c_get_workspace_total_width(AppData* app);
void c_wire_paned_controllers(GtkWidget* paned, AppData* app);
void c_paned_use_thin_handle(GtkWidget* paned);
void c_panels_size_popup_attach(AppData* app, GtkOverlay* overlay);
gint c_panels_explorer_natural_width(AppData* app);
gint c_panels_explorer_default_width(AppData* app);
gboolean c_panels_is_resizing(const AppData* app);
void c_panels_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* overlay;
    GtkWidget* term_paned;
    GtkWidget* editor_split; /* the paned of two split editor notebooks, or NULL */
    GPtrArray* fields;       /* the entries that take the focus */
    GList* stale;            /* editor tabs out of app->editors */
} World;

/* Layout events emitted since the step began: whether any, not how many
 * (a click released after the pointer moved reaches one nested paned or
 * two depending on whether GTK cancelled the click on the motion, the X
 * server's timing) */
static guint emits;

static void on_layout_changed(AppData* app) {
    (void)app;
    emits++;
}

static GtkWidget* field(World* w, const gchar* name) {
    GtkWidget* e = gtk_entry_new();
    gtk_editable_set_text(GTK_EDITABLE(e), name);
    gtk_widget_set_name(e, name);
    g_ptr_array_add(w->fields, e);
    return e;
}

static GtkWidget* notebook(World* w, const gchar* name, gint pages) {
    GtkWidget* nb = gtk_notebook_new();
    gtk_widget_set_name(nb, name);
    gtk_widget_set_vexpand(nb, TRUE);
    gtk_widget_set_hexpand(nb, TRUE);
    for (gint i = 0; i < pages; i++) {
        gchar* n = g_strdup_printf("%s-page%d", name, i);
        gtk_notebook_append_page(GTK_NOTEBOOK(nb), field(w, n), gtk_label_new(n));
        g_free(n);
    }
    return nb;
}

static GtkWidget* vbox(const gchar* name) {
    GtkWidget* b = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_name(b, name);
    gtk_widget_set_hexpand(b, TRUE);
    gtk_widget_set_vexpand(b, TRUE);
    return b;
}

static GtkWidget* paned(GtkOrientation o, const gchar* name, GtkWidget* start, GtkWidget* end) {
    GtkWidget* p = gtk_paned_new(o);
    gtk_widget_set_name(p, name);
    gtk_paned_set_start_child(GTK_PANED(p), start);
    gtk_paned_set_end_child(GTK_PANED(p), end);
    /* A side that may shrink to nothing: the split handle menu offers to
     * collapse it when the hooks allow that side */
    gtk_paned_set_shrink_start_child(GTK_PANED(p), gtk_side_pick(2));
    gtk_paned_set_shrink_end_child(GTK_PANED(p), gtk_side_pick(2));
    return p;
}

/* The state the waits watch (below) */
static gchar* world_state(gpointer data);

static void build(World* w) {
    static const gint SIZES[][2] = {{900, 600}, {1100, 700}, {700, 500}, {1300, 800}};
    AppData* app = g_malloc0(sizeof(AppData));
    w->app = app;
    w->fields = g_ptr_array_new();
    w->stale = NULL;
    emits = 0;
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout_changed);

    /* The explorer: a bar, then its rows in a scrolled window */
    app->left_vbox = vbox("explorer");
    gtk_box_append(GTK_BOX(app->left_vbox), field(w, "explorer-bar"));
    GtkWidget* rows = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gint n_rows = 1 + gtk_side_pick(12);
    for (gint i = 0; i < n_rows; i++) {
        gchar* t = g_strnfill(1 + gtk_side_pick(i % 4 == 0 ? 90 : 20), 'w');
        gtk_box_append(GTK_BOX(rows), gtk_label_new(t));
        g_free(t);
    }
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), rows);
    gtk_scrolled_window_set_propagate_natural_width(GTK_SCROLLED_WINDOW(scroll), gtk_side_pick(4) == 0);
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_box_append(GTK_BOX(app->left_vbox), scroll);

    app->viewer_box = vbox("viewer");
    gtk_box_append(GTK_BOX(app->viewer_box), notebook(w, "viewer-nb", 1 + gtk_side_pick(2)));
    app->editor_box = vbox("editor");
    w->editor_split = NULL;
    if (gtk_side_pick(2) == 0) {
        gtk_box_append(GTK_BOX(app->editor_box), notebook(w, "editor-nb", 1 + gtk_side_pick(3)));
    } else {
        w->editor_split = paned(gtk_side_pick(2) ? GTK_ORIENTATION_HORIZONTAL : GTK_ORIENTATION_VERTICAL, "split",
                                notebook(w, "split-a", 1 + gtk_side_pick(2)), notebook(w, "split-b", 1 + gtk_side_pick(2)));
        gtk_box_append(GTK_BOX(app->editor_box), w->editor_split);
    }
    app->editor_paned = paned(GTK_ORIENTATION_HORIZONTAL, "editor-paned", app->viewer_box, app->editor_box);
    w->term_paned = paned(GTK_ORIENTATION_HORIZONTAL, "term-paned", field(w, "term-a"), field(w, "term-b"));
    gtk_widget_set_hexpand(w->term_paned, TRUE);
    app->term_scroll = gtk_scrolled_window_new();
    gtk_widget_set_name(app->term_scroll, "terminal");
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(app->term_scroll), w->term_paned);
    GtkOrientation right_o = gtk_side_pick(2) ? GTK_ORIENTATION_HORIZONTAL : GTK_ORIENTATION_VERTICAL;
    app->right_paned = paned(right_o, "right-paned", app->editor_paned, app->term_scroll);
    app->main_paned = paned(GTK_ORIENTATION_HORIZONTAL, "main-paned", app->left_vbox, app->right_paned);
    gtk_widget_set_hexpand(app->main_paned, TRUE);

    app->help_window = vbox("help");
    gtk_box_append(GTK_BOX(app->help_window), field(w, "help-field"));
    gtk_widget_set_hexpand(app->help_window, FALSE);
    gtk_widget_set_size_request(app->help_window, gtk_side_pick(3) * 150, -1);
    gtk_widget_set_visible(app->help_window, gtk_side_pick(3) == 0);
    app->workspace_hbox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(app->workspace_hbox), app->main_paned);
    gtk_box_append(GTK_BOX(app->workspace_hbox), app->help_window);

    w->overlay = gtk_overlay_new();
    gtk_overlay_set_child(GTK_OVERLAY(w->overlay), app->workspace_hbox);
    GtkWidget* top = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(top), field(w, "outside"));
    gtk_box_append(GTK_BOX(top), w->overlay);
    gtk_widget_set_vexpand(w->overlay, TRUE);
    w->win = gtk_window_new();
    app->window = GTK_WINDOW(w->win);
    gint size = gtk_side_pick(G_N_ELEMENTS(SIZES));
    gtk_window_set_default_size(GTK_WINDOW(w->win), SIZES[size][0], SIZES[size][1]);
    gtk_window_set_child(GTK_WINDOW(w->win), top);

    /* Workspaces */
    app->num_workspaces = gtk_side_pick(4);
    app->current_ws = gtk_side_pick(app->num_workspaces + 2) - (gtk_side_pick(6) == 0 ? 1 : 0);
    if (app->current_ws >= app->num_workspaces && gtk_side_pick(3) != 0) app->current_ws = app->num_workspaces - 1;
    for (gint i = 0; i < app->num_workspaces; i++) {
        VirtualLayout* ws = &app->workspaces[i];
        ws->files_vis = gtk_side_pick(5) != 0;
        ws->preview_vis = gtk_side_pick(4) != 0;
        ws->term_vis = gtk_side_pick(3) != 0;
        ws->editor_dedicated = gtk_side_pick(2);
        ws->editor_first = gtk_side_pick(3) == 0;
        ws->right_orient = gtk_side_pick(5) == 0 ? (gint)!right_o : (gint)right_o;
        ws->main_frac = 0.1 * (1 + gtk_side_pick(7));
        ws->right_frac = 0.1 * (1 + gtk_side_pick(8));
        ws->editor_frac = 0.1 * (1 + gtk_side_pick(8));
    }

    /* Editor tabs: a page of an editor notebook each */
    GtkWidget* holder = w->editor_split != NULL ? w->editor_split : app->editor_box;
    gint n_tabs = gtk_side_pick(4);
    for (gint i = 0; i < n_tabs; i++) {
        GtkWidget* nb = widget_dump_nth(holder, GTK_TYPE_NOTEBOOK, gtk_side_pick(widget_dump_count(holder, GTK_TYPE_NOTEBOOK)));
        EditorTab* tab = g_malloc0(sizeof(EditorTab));
        tab->container = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), 0);
        if (gtk_side_pick(6) == 0) {
            w->stale = g_list_append(w->stale, tab);
        } else {
            app->editors = g_list_append(app->editors, tab);
        }
        if (gtk_side_pick(2) == 0) app->last_focused_editor = tab;
    }

    /* Panels hidden */
    GtkWidget* hide[] = {app->left_vbox, app->viewer_box, app->editor_box, app->term_scroll};
    for (guint i = 0; i < G_N_ELEMENTS(hide); i++) {
        if (gtk_side_pick(8) == 0) gtk_widget_set_visible(hide[i], FALSE);
    }

    if (gtk_side_pick(6) != 0) CALL(panels_size_popup_attach)(app, GTK_OVERLAY(w->overlay));
    GtkWidget* wire[] = {app->main_paned, app->editor_paned, app->right_paned, w->term_paned};
    for (guint i = 0; i < G_N_ELEMENTS(wire); i++) CALL(wire_paned_controllers)(wire[i], app);
    if (w->editor_split != NULL) CALL(paned_use_thin_handle)(w->editor_split);
    gtk_window_present(GTK_WINDOW(w->win));
    gtk_side_wait(w->win, 200);
    /* Positions of the handles set: GTK's first ones depend on how the
     * window's first allocations came (the X server's timing), not the same
     * in both sides */
    GtkWidget* pans[] = {app->main_paned, app->editor_paned, app->right_paned, w->term_paned, w->editor_split};
    gint at[] = {120 + gtk_side_pick(300), 80 + gtk_side_pick(300), 60 + gtk_side_pick(250), 40 + gtk_side_pick(150),
                 40 + gtk_side_pick(150)};
    for (guint i = 0; i < G_N_ELEMENTS(pans); i++) {
        if (pans[i] != NULL) gtk_paned_set_position(GTK_PANED(pans[i]), at[i]);
    }
    gtk_side_wait(w->win, 120);
    gtk_side_set_state(world_state, w);
}

static void destroy(World* w) {
    gtk_side_set_state(NULL, NULL);
    gtk_window_destroy(GTK_WINDOW(w->win));
    gtk_side_wait(NULL, 20);
    CALL(panels_free)(w->app);
    if (gtk_side_pick(4) == 0) CALL(panels_free)(w->app);
    g_list_free_full(w->app->editors, g_free);
    g_list_free_full(w->stale, g_free);
    app_events_free(w->app);
    g_free(w->app);
    g_ptr_array_unref(w->fields);
}

/* The path of w from the window: names and child indexes */
static void path_of(GtkWidget* w, GString* s) {
    GtkWidget* parent = gtk_widget_get_parent(w);
    if (parent != NULL) {
        path_of(parent, s);
        gint i = 0;
        for (GtkWidget* c = gtk_widget_get_first_child(parent); c != w; c = gtk_widget_get_next_sibling(c)) i++;
        g_string_append_printf(s, "/%d", i);
    }
    g_string_append_printf(s, "%s", gtk_widget_get_name(w));
}

static void highlighted(GtkWidget* w, GString* s) {
    static const gchar* const CLASSES[] = {"panel-focused", "notebook-focused"};
    for (guint i = 0; i < G_N_ELEMENTS(CLASSES); i++) {
        if (gtk_widget_has_css_class(w, CLASSES[i])) {
            g_string_append_printf(s, " %s@", CLASSES[i]);
            path_of(w, s);
        }
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) highlighted(c, s);
}

/* The split handle menu's bar (C) when shown, else NULL */
static GtkWidget* menu_bar(World* w) {
    GtkWidget* bar = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(w->overlay); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (c != w->app->workspace_hbox && gtk_widget_get_visible(c) && widget_dump_count(c, GTK_TYPE_BUTTON) > 0) bar = c;
    }
    return bar;
}

/* The overlays over the workspace: the size badge and the split handle
 * menu (menu FALSE: the badge only) */
static void overlays(World* w, GString* s, gboolean menu) {
    for (GtkWidget* c = gtk_widget_get_first_child(w->overlay); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (c == w->app->workspace_hbox) continue;
        if (!menu && g_strcmp0(gtk_widget_get_name(c), "dim-window") != 0) continue;
        /* A hidden one: its margins keep where it was last placed (the
         * split handle menu, C, places its bar on geometry changes) */
        if (!gtk_widget_get_visible(c)) {
            g_string_append_printf(s, "\noverlay %s hidden", gtk_widget_get_name(c));
            continue;
        }
        gchar* tree = widget_dump(c);
        g_string_append_printf(s, "\noverlay %s", tree);
        g_free(tree);
    }
}

/* full: the overlays too; 2: the badge but not the split handle menu */
static void state(World* w, GString* s, gint full) {
    AppData* app = w->app;
    GtkWidget* pans[] = {app->main_paned, app->editor_paned, app->right_paned, w->term_paned, w->editor_split};
    g_string_append(s, " pos");
    for (guint i = 0; i < G_N_ELEMENTS(pans); i++) {
        if (pans[i] != NULL) g_string_append_printf(s, " %d", gtk_paned_get_position(GTK_PANED(pans[i])));
    }
    for (gint i = 0; i < app->num_workspaces; i++) {
        VirtualLayout* ws = &app->workspaces[i];
        g_string_append_printf(s, " ws%d %.6f %.6f %.6f", i, ws->main_frac, ws->right_frac, ws->editor_frac);
    }
    gdouble* frac = g_object_get_data(G_OBJECT(w->term_paned), "term-paned-frac");
    if (frac != NULL) g_string_append_printf(s, " term %.6f", *frac);
    g_string_append_printf(s, " emitted %d resizing %d", emits > 0, CALL(panels_is_resizing)(app));
    highlighted(w->win, s);
    if (full) overlays(w, s, full == 1);
}

/* What the waits by condition watch (gtk_side.h): everything compared */
static gchar* world_state(gpointer data) {
    GString* s = g_string_new(NULL);
    state(data, s, 1);
    return g_string_free(s, FALSE);
}

/* A wired paned at random, its separator, and a point to press: on the
 * separator, near it, or away */
static GtkWidget* some_paned(World* w) {
    GtkWidget* pans[] = {w->app->main_paned, w->app->editor_paned, w->app->right_paned, w->term_paned};
    return pans[gtk_side_pick(G_N_ELEMENTS(pans))];
}

static GtkWidget* separator_of(GtkWidget* p) {
    for (GtkWidget* c = gtk_widget_get_first_child(p); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (g_strcmp0(gtk_widget_get_css_name(c), "separator") == 0) return c;
    }
    return NULL;
}

/* The pointer to (x, y) of widget; FALSE when it has no place */
static gboolean move_to(World* w, GtkWidget* widget, gdouble x, gdouble y) {
    gint wx, wy;
    if (!gtk_widget_get_mapped(widget) || !gtk_side_window_point(widget, x, y, &wx, &wy)) return FALSE;
    /* Inside the window (xdotool reads a negative number as an option) */
    wx = CLAMP(wx, 0, gtk_widget_get_width(w->win) - 1);
    wy = CLAMP(wy, 0, gtk_widget_get_height(w->win) - 1);
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    const gchar* args[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    gboolean ok = gtk_side_xdotool(w->win, args);
    g_free(sx);
    g_free(sy);
    return ok;
}

static void button(World* w, const gchar* what) {
    const gchar* args[] = {what, "1", NULL};
    gtk_side_xdotool(w->win, args);
}

static void step_drag(World* w, GString* s, gint kind) {
    GtkWidget* p = some_paned(w);
    GtkWidget* sep = separator_of(p);
    gboolean vertical = gtk_orientable_get_orientation(GTK_ORIENTABLE(p)) == GTK_ORIENTATION_VERTICAL;
    gint pw = gtk_widget_get_width(p), ph = gtk_widget_get_height(p);
    gdouble x = pw / 2.0, y = ph / 2.0;
    if (sep != NULL) {
        graphene_point_t in = GRAPHENE_POINT_INIT(gtk_widget_get_width(sep) / 2.0f, gtk_widget_get_height(sep) / 2.0f), at;
        if (gtk_widget_compute_point(sep, p, &in, &at)) {
            x = at.x;
            y = at.y;
        }
    }
    /* On the separator, within 20 or 40 pixels of it, or anywhere along */
    gdouble* along = vertical ? &y : &x;
    /* Hovered or double clicked: mostly on the separator */
    switch (kind != 0 && gtk_side_pick(4) != 0 ? 0 : gtk_side_pick(5)) {
    case 0: break;
    case 1: *along += gtk_side_pick(41) - 20; break;
    case 2: *along += gtk_side_pick(81) - 40; break;
    default: /* a fixed range: the draws never depend on GTK's sizes */
        *along = gtk_side_pick(1000) * (vertical ? ph : pw) / 1000.0;
        break;
    }
    g_string_append_printf(s, "%s at %.0f,%.0f", gtk_widget_get_name(p), x, y);
    if (!move_to(w, p, x, y)) {
        g_string_append(s, " (not shown)");
        return;
    }
    gtk_side_settle(w->win);
    if (kind == 1) { /* hovered: the split handle menu, then one of its buttons */
        /* Drawn whatever the menu shows: a step's draws never depend on what
         * GTK did (a difference would else shift every later step) */
        gint go = gtk_side_pick(3), tries[8];
        for (guint t = 0; t < G_N_ELEMENTS(tries); t++) tries[t] = gtk_side_pick(1000);
        state(w, s, TRUE);
        GtkWidget* bar = menu_bar(w);
        if (bar != NULL && go != 0) {
            /* A shown one mostly */
            gint n = widget_dump_count(bar, GTK_TYPE_BUTTON);
            GtkWidget* b = widget_dump_nth(bar, GTK_TYPE_BUTTON, tries[0] % n);
            for (guint t = 1; t < G_N_ELEMENTS(tries) && !gtk_widget_get_visible(b); t++) {
                b = widget_dump_nth(bar, GTK_TYPE_BUTTON, tries[t] % n);
            }
            g_string_append_printf(s, "\nbutton %s visible %d sensitive %d", gtk_widget_get_tooltip_text(b),
                                   gtk_widget_get_visible(b), gtk_widget_get_sensitive(b));
            if (gtk_widget_get_visible(b) && gtk_widget_get_sensitive(b)) gtk_widget_activate(b);
            gtk_side_settle(w->win);
        }
    } else if (kind == 2) { /* double click */
        const gchar* args[] = {"click", "--repeat", "2", "--delay", "40", "1", NULL};
        gtk_side_xdotool(w->win, args);
        gtk_side_settle(w->win);
    } else { /* dragged */
        button(w, "mousedown");
        gtk_side_settle(w->win);
        g_string_append(s, "\npressed");
        state(w, s, TRUE);
        gint moves = 1 + gtk_side_pick(3);
        for (gint i = 0; i < moves; i++) {
            gdouble d = gtk_side_pick(241) - 120;
            if (vertical) {
                y += d;
            } else {
                x += d;
            }
            move_to(w, p, x, y);
            gtk_side_settle(w->win);
            g_string_append_printf(s, "\nmoved %.0f", d);
            state(w, s, TRUE);
        }
        button(w, "mouseup");
        gtk_side_settle(w->win);
    }
    g_string_append(s, "\nend");
    /* After a drag, the split handle menu (C) shows its bar again on the
     * first motion over the handle: one that comes after the release or
     * not, the X server's timing. Its bar not compared then. */
    state(w, s, kind == 0 ? 2 : 1);
    /* The pointer away, the menu hidden: the split handle menu (C) hides
     * its bar 1 s after the pointer left (HIDE_DELAY_MS), a timer that would
     * else fire during a later step, earlier or later on each side. A drag
     * hid it on the press. */
    move_to(w, w->win, 1, 1);
    gtk_side_settle_for(w->win, 20);
    /* Its timer runs only while the bar is shown (split_menu_hide() removes
     * it): wait for the bar to go, 1 s at most after the pointer left */
    gint64 end = g_get_monotonic_time() + 1150000;
    while (kind != 0 && menu_bar(w) != NULL && g_get_monotonic_time() < end) gtk_side_wait(NULL, 10);
    if (kind != 0) gtk_side_wait(w->win, 0);
}

static void step_focus(World* w, GString* s) {
    AppData* app = w->app;
    if (w->editor_split != NULL && gtk_side_pick(6) == 0) { /* a split notebook removed */
        gboolean start = gtk_side_pick(2);
        GtkWidget* child = start ? gtk_paned_get_start_child(GTK_PANED(w->editor_split))
                                 : gtk_paned_get_end_child(GTK_PANED(w->editor_split));
        if (child != NULL) {
            for (guint i = 0; i < w->fields->len;) {
                if (gtk_widget_is_ancestor(w->fields->pdata[i], child)) {
                    g_ptr_array_remove_index(w->fields, i);
                } else {
                    i++;
                }
            }
            for (GList* l = app->editors; l != NULL; l = l->next) {
                EditorTab* t = l->data;
                if (t->container != NULL && gtk_widget_is_ancestor(t->container, child)) t->container = NULL;
            }
            if (start) {
                gtk_paned_set_start_child(GTK_PANED(w->editor_split), NULL);
            } else {
                gtk_paned_set_end_child(GTK_PANED(w->editor_split), NULL);
            }
            g_string_append_printf(s, "removed %d ", start);
        }
    }
    gint which = gtk_side_pick(w->fields->len + 2);
    if (which >= (gint)w->fields->len) {
        gtk_window_set_focus(GTK_WINDOW(w->win), NULL);
        g_string_append(s, "focus none");
    } else {
        GtkWidget* f = w->fields->pdata[which];
        gtk_widget_grab_focus(f);
        g_string_append_printf(s, "focus %s", gtk_widget_get_name(f));
    }
    gtk_side_settle_for(w->win, 20);
    g_string_append_printf(s, " -> %d", CALL(update_active_panel_highlight)(app));
    if (gtk_side_pick(3) == 0) g_string_append_printf(s, " again %d", CALL(update_active_panel_highlight)(app));
    state(w, s, FALSE);
}

static void step_width(World* w, GString* s) {
    AppData* app = w->app;
    switch (gtk_side_pick(4)) {
    case 0: gtk_widget_set_visible(app->help_window, !gtk_widget_get_visible(app->help_window)); break;
    case 1: gtk_widget_set_size_request(app->help_window, gtk_side_pick(4) * 120, -1); break;
    case 2: gtk_widget_set_size_request(app->workspace_hbox, gtk_side_pick(2) * 30, -1); break;
    default: break;
    }
    gtk_side_settle(w->win);
    GtkWidget** fields[] = {&app->workspace_hbox, (GtkWidget**)&app->window, &app->main_paned, &app->help_window};
    GtkWidget* saved[G_N_ELEMENTS(fields)];
    for (guint i = 0; i < G_N_ELEMENTS(fields); i++) saved[i] = *fields[i];
    guint mask = (guint)gtk_side_pick(16);
    for (guint i = 0; i < G_N_ELEMENTS(fields); i++) {
        if (mask & (1u << i)) *fields[i] = NULL;
    }
    g_string_append_printf(s, "width mask %u: %d null %d", mask, CALL(get_workspace_total_width)(app),
                           CALL(get_workspace_total_width)(NULL));
    for (guint i = 0; i < G_N_ELEMENTS(fields); i++) *fields[i] = saved[i];
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w;
        build(&w);
        gint steps = 1 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            AppData* app = w.app;
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(12);
            /* A workspace switch under way, or the layout held, at times */
            emits = 0;
            gboolean switching = gtk_side_pick(10) == 0, held = gtk_side_pick(10) == 0;
            app->switching_ws = switching;
            if (held) app_layout_hold(app);
            if (switching || held) g_string_append_printf(s, "switching %d held %d ", switching, held);
            switch (what) {
            case 0: {
                gint mode = gtk_side_pick(7) - 1;
                app->default_editor_mode = mode;
                g_string_append_printf(s, "nav %d: %d null %d", mode, CALL(app_nav_style)(gtk_side_pick(8) ? app : NULL),
                                       CALL(app_nav_style)(NULL));
                break;
            }
            case 1:
            case 2: step_focus(&w, s); break;
            case 3: step_width(&w, s); break;
            case 4:
            case 5:
            case 6: step_drag(&w, s, 0); break;
            case 7: step_drag(&w, s, 1); break;
            case 8: step_drag(&w, s, 2); break;
            case 9: { /* a position set by the program */
                GtkWidget* p = some_paned(&w);
                gtk_paned_set_position(GTK_PANED(p), gtk_side_pick(500));
                gtk_side_settle(w.win);
                g_string_append_printf(s, "set %s", gtk_widget_get_name(p));
                state(&w, s, TRUE);
                break;
            }
            case 10: {
                CALL(toggle_fullscreen)(GTK_WINDOW(w.win));
                gtk_side_wait(w.win, 200); /* the window's state: not in what is compared */
                g_string_append_printf(s, "fullscreen %d", CALL(window_is_fullscreen)(GTK_WINDOW(w.win)));
                break;
            }
            default: {
                GtkWidget* left = app->left_vbox;
                if (gtk_side_pick(5) == 0) app->left_vbox = NULL;
                g_string_append_printf(s, "explorer %d %d null %d %d", CALL(panels_explorer_natural_width)(app),
                                       CALL(panels_explorer_default_width)(app),
                                       CALL(panels_explorer_natural_width)(NULL),
                                       CALL(panels_explorer_default_width)(NULL));
                app->left_vbox = left;
                break;
            }
            }
            app->switching_ws = FALSE;
            if (held) app_layout_release(app);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        destroy(&w);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "panels", run);
}

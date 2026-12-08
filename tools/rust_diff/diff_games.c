/* Differential test of games (tools/rust_difftest.sh src/games/games.c,
 * with EXTRA_LDFLAGS=-Wl,--wrap=g_get_monotonic_time), on the frame of
 * gtk_side.h.
 *
 * The clock of the secret sequence is the harness's: while
 * games_check_help_key() runs, g_get_monotonic_time() reads a time the
 * harness moves on (a key's gap at random, short or past the second
 * allowed). Each round: an AppData with a real explorer tree (its
 * selection-changed handler recorded, the one games_refresh() blocks), the
 * explorer panel, a notebook (one or two pages of its own, Preview and
 * Guide), a help panel shown or not, 1 to 4 workspaces (the current one at
 * random, or none); the close-tab, chrome-changed, layout-rebuilt and
 * status events recorded. Random steps: keys of the help panel (the
 * sequence's keys and their synonyms, others, modifiers alone, with random
 * modifiers), the sequence typed (Up Up Down Down Left Right Left Right
 * then A B or B A, Return: its keys at random gaps, at times a key off, a
 * gap too long by a millisecond, a modifier pressed between, past 4 s in
 * all), games_refresh() (in the Games view or not), a row selected or a
 * folder opened or closed by the user, games_activate_selected(),
 * games_launch() (every game, unknown ids, NULL), games_tab_close_shown(),
 * games_close_tab() (a game tab, another page, NULL), a middle click on a
 * game tab's header, a workspace hidden, shown or removed (the current one
 * or another; mostly one keeping game tabs), games_append_rows() on a root
 * of its own and games_get_preview_summary() of its rows (and of rows of
 * other paths, no path, NULL), games_init(), the notebook's page, the
 * view, the panels shown changed. Compared after each step: the return
 * values, the events and selections recorded, the tree's rows (type, name,
 * label, path, glyph, badge, expanded) and selection, the app's view, game
 * mode flags and workspaces (unlocked, game tabs kept), the notice, which
 * panels are shown, the notebook's pages (game id, tab header) and current
 * page, which game has the focus; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "games/games.h"
#include "core/app_events.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "gtk_side.h"

#include <stdlib.h>

void c_games_init(AppData* app);
void c_games_append_rows(ExplorerRow* root, AppData* app);
void c_games_refresh(AppData* app);
void c_games_activate_selected(AppData* app);
gchar* c_games_get_preview_summary(ExplorerRow* row);
gboolean c_games_check_help_key(AppData* app, guint keyval, GdkModifierType state);
void c_games_launch(AppData* app, const gchar* game_id);
void c_games_close_tab(AppData* app, GtkWidget* page);
gboolean c_games_tab_close_shown(AppData* app);
void c_games_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_games_workspace_shown(AppData* app, VirtualLayout* ws);
void c_games_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* The clock: the harness's while fake_now >= 0 */
static gint64 fake_now = -1;
gint64 __real_g_get_monotonic_time(void);
gint64 __wrap_g_get_monotonic_time(void);
gint64 __wrap_g_get_monotonic_time(void) {
    return fake_now >= 0 ? fake_now : __real_g_get_monotonic_time();
}

static GString* events;
static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(events, " chrome");
}
static void on_layout(AppData* app) {
    (void)app;
    g_string_append(events, " layout");
}
static void on_status(AppData* app) {
    (void)app;
    g_string_append(events, " status");
}
static void on_close(AppData* app) {
    (void)app;
    g_string_append(events, " close");
}
static void on_selection(ExplorerTree* tree, gpointer data) {
    (void)data;
    ExplorerRow* row = explorer_tree_get_selected(tree);
    g_string_append_printf(events, " selected %s", row != NULL ? row->path : "(none)");
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* other; /* a widget not in the notebook */
} World;

static void dump_rows(ExplorerTree* tree, ExplorerRow* row, gint depth, GString* s) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* r = explorer_row_child(row, i);
        g_string_append_printf(s, "%*s%s|%s|%s|%s|%s|%s%s\n", depth * 2, "", r->type, r->name, r->label, r->path,
                               r->glyph, r->badge,
                               r->children != NULL ? (explorer_tree_is_expanded(tree, r) ? " open" : " closed") : "");
        if (r->children != NULL) dump_rows(tree, r, depth + 1, s);
    }
}

static const gchar* id_of(GtkWidget* page) {
    const gchar* id = g_object_get_data(G_OBJECT(page), "game-id");
    return id != NULL ? id : "-";
}

static void state(World* w, GString* s) {
    AppData* app = w->app;
    g_string_append_printf(s, "events:%s\n", events->str);
    g_string_truncate(events, 0);
    dump_rows(app->tree, explorer_tree_get_root(app->tree), 0, s);
    ExplorerRow* sel = explorer_tree_get_selected(app->tree);
    g_string_append_printf(s, "selected %s\n", sel != NULL ? sel->path : "(none)");
    g_string_append_printf(s, "view %d unlocked %d just %d help %d left %d\n", app->sidebar_view,
                           app->game_mode_unlocked, app->game_mode_just_unlocked,
                           gtk_widget_get_visible(app->help_window), gtk_widget_get_visible(app->left_vbox));
    /* (one past the workspaces too: nothing may be written there) */
    for (gint i = 0; i <= app->num_workspaces && i < MAX_VIRTUAL_LAYOUTS; i++) {
        VirtualLayout* ws = &app->workspaces[i];
        g_string_append_printf(s, "ws %d%s unlocked %d kept", i, i == app->current_ws ? " (current)" : "",
                               ws->games_unlocked);
        if (ws->game_pages != NULL) {
            for (guint k = 0; k < ws->game_pages->len; k++) {
                g_string_append_printf(s, " %s", id_of(g_ptr_array_index(ws->game_pages, k)));
            }
        } else {
            g_string_append(s, " (none)");
        }
        g_string_append_c(s, '\n');
    }
    gboolean undo = FALSE;
    guint serial = 0;
    const gchar* notice = app_notice_get(app, &undo, &serial);
    g_string_append_printf(s, "notice %s undo %d serial %u\n", notice != NULL ? notice : "(none)", undo, serial);
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w->win));
    g_string_append_printf(s, "pages %d current %d focus %s\n", gtk_notebook_get_n_pages(nb),
                           gtk_notebook_get_current_page(nb),
                           focus == NULL ? "none" : focus == app->tree_view ? "tree" : "other");
    for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
        GtkWidget* page = gtk_notebook_get_nth_page(nb, i);
        GtkWidget* game = g_object_get_data(G_OBJECT(page), "game-focus-widget");
        gchar* label = widget_dump(gtk_notebook_get_tab_label(nb, page));
        g_string_append_printf(s, "page %d %s game-tab %d focused %d tab:\n%s", i, id_of(page),
                               GPOINTER_TO_INT(g_object_get_data(G_OBJECT(page), "is-game-tab")),
                               game != NULL && focus != NULL && (focus == game || gtk_widget_is_ancestor(focus, game)),
                               label);
        g_free(label);
    }
}

static const guint KEYS[] = {
    GDK_KEY_Up,     GDK_KEY_KP_Up,     GDK_KEY_k,         GDK_KEY_K,       GDK_KEY_Down,     GDK_KEY_KP_Down,
    GDK_KEY_j,      GDK_KEY_J,         GDK_KEY_Left,      GDK_KEY_KP_Left, GDK_KEY_h,        GDK_KEY_H,
    GDK_KEY_Right,  GDK_KEY_KP_Right,  GDK_KEY_l,         GDK_KEY_L,       GDK_KEY_a,        GDK_KEY_A,
    GDK_KEY_b,      GDK_KEY_B,         GDK_KEY_Return,    GDK_KEY_KP_Enter, GDK_KEY_ISO_Enter, GDK_KEY_space,
    GDK_KEY_Shift_L, GDK_KEY_Shift_R,  GDK_KEY_Control_L, GDK_KEY_Control_R, GDK_KEY_Alt_L,  GDK_KEY_Alt_R,
    GDK_KEY_Super_L, GDK_KEY_Super_R,  GDK_KEY_Caps_Lock, GDK_KEY_Num_Lock, GDK_KEY_x,        GDK_KEY_Escape,
    GDK_KEY_F1,     GDK_KEY_c,         GDK_KEY_KP_Home,
};

/* The keys of each token: U D L R A B E */
static const guint TOKEN_KEYS[7][4] = {
    {GDK_KEY_Up, GDK_KEY_KP_Up, GDK_KEY_k, GDK_KEY_K},
    {GDK_KEY_Down, GDK_KEY_KP_Down, GDK_KEY_j, GDK_KEY_J},
    {GDK_KEY_Left, GDK_KEY_KP_Left, GDK_KEY_h, GDK_KEY_H},
    {GDK_KEY_Right, GDK_KEY_KP_Right, GDK_KEY_l, GDK_KEY_L},
    {GDK_KEY_a, GDK_KEY_A, GDK_KEY_a, GDK_KEY_A},
    {GDK_KEY_b, GDK_KEY_B, GDK_KEY_b, GDK_KEY_B},
    {GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_ISO_Enter, GDK_KEY_space},
};

/* The clock moved on (ms), then a key to the help panel */
static gboolean help_key(World* w, guint keyval, GdkModifierType mods, gint64 gap_ms, GString* s) {
    static gint64 now = 1000000000;
    now += gap_ms * 1000;
    fake_now = now;
    gboolean done = CALL(games_check_help_key)(w->app, keyval, mods);
    fake_now = -1;
    g_string_append_printf(s, " %x+%lld:%d", keyval, (long long)gap_ms, done);
    return done;
}

/* A gap between two keys: mostly short, at times longer than the second allowed */
static gint64 gap(void) {
    switch (gtk_side_pick(12)) {
    case 0: return 1000;
    case 1: return 1001;
    case 2: return 900 + gtk_side_pick(400);
    default: return gtk_side_pick(450);
    }
}

static void all_rows(ExplorerRow* row, GPtrArray* out) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* r = explorer_row_child(row, i);
        g_ptr_array_add(out, r);
        if (r->children != NULL) all_rows(r, out);
    }
}

static void summary(ExplorerRow* row, GString* s) {
    gchar* text = CALL(games_get_preview_summary)(row);
    g_string_append_printf(s, " summary[%s]", text != NULL ? text : "(null)");
    g_free(text);
}

static const gchar* IDS[] = {
    "game:pacman", "game:tetris", "game:space_commander", "game:street_fighter", "game:chess",
    "game:cards_blackjack", "game:cards_solitaire", "game:cards_memory", "game:zork", "game:unknown",
    "game:pac", "game_folder:cards", "", NULL,
};

static const gchar* PATHS[] = {
    "game:pacman2", "game:tetrisx", "game:space_commander", "game:street_fighter!", "game:chess",
    "game:cards_blackjack", "game:cards_solitaire", "game:cards_memory", "game:zorkmid", "game:cards",
    "game_folder:cards", "game_folder:card", "game:", "game", "", "/tmp/x", NULL,
};

static void run(guint rounds) {
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, "gtk-cursor-blink", FALSE, NULL);
    events = g_string_new(NULL);
    static const GdkModifierType MODS[] = {0, 0, 0, 0, 0, 0, GDK_SHIFT_MASK, GDK_CONTROL_MASK, GDK_ALT_MASK,
                                           GDK_SUPER_MASK, GDK_LOCK_MASK};
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = g_new0(AppData, 1);
        w.app = app;
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_layout);
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, on_close);
        app->tree = explorer_tree_new();
        app->tree_view = explorer_tree_get_widget(app->tree);
        if (gtk_side_pick(4) != 0) {
            app->selection_changed_id = g_signal_connect(app->tree, "selection-changed", G_CALLBACK(on_selection), NULL);
        }
        app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        GtkWidget* scrolled = gtk_scrolled_window_new();
        gtk_widget_set_size_request(scrolled, 200, 300);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scrolled), app->tree_view);
        gtk_box_append(GTK_BOX(app->left_vbox), scrolled);
        gtk_widget_set_visible(app->left_vbox, gtk_side_pick(3) != 0);
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
        if (gtk_side_pick(2)) {
            gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("guide"), gtk_label_new("Guide"));
            gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
        }
        gtk_widget_set_hexpand(app->notebook, TRUE);
        app->help_window = gtk_label_new("help");
        gtk_widget_set_visible(app->help_window, gtk_side_pick(2));
        app->num_workspaces = 1 + gtk_side_pick(4);
        app->current_ws = gtk_side_pick(app->num_workspaces + 1) - (gtk_side_pick(4) == 0 ? 1 : 0);
        app->sidebar_view = gtk_side_pick(6);
        w.other = gtk_label_new("other");
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_append(GTK_BOX(box), app->left_vbox);
        gtk_box_append(GTK_BOX(box), app->notebook);
        gtk_box_append(GTK_BOX(box), app->help_window);
        gtk_box_append(GTK_BOX(box), w.other);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 600);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 100);
        if (gtk_side_pick(2)) {
            app->sidebar_view = 4; /* SIDEBAR_VIEW_GAMES */
            CALL(games_refresh)(app);
        }
        GString* s = g_string_new("build\n");
        state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 10 + gtk_side_pick(30);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(20);
            g_string_append_printf(s, "step %d:", what);
            GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
            switch (what) {
            case 0:
            case 1: { /* keys of the help panel */
                for (gint k = 0, n = 1 + gtk_side_pick(6); k < n; k++) {
                    help_key(&w, KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))], MODS[gtk_side_pick(G_N_ELEMENTS(MODS))],
                             gap(), s);
                }
                break;
            }
            case 2:
            case 3:
            case 4: { /* the sequence typed, at times off */
                static const gint SEQ[] = {0, 0, 1, 1, 2, 3, 2, 3};
                gint tokens[11];
                memcpy(tokens, SEQ, sizeof SEQ);
                gboolean ba = gtk_side_pick(2);
                tokens[8] = ba ? 5 : 4;
                tokens[9] = ba ? 4 : 5;
                tokens[10] = 6;
                gint off = gtk_side_pick(3) == 0 ? gtk_side_pick(11) : -1;
                gint kind = gtk_side_pick(5);
                gint64 slow = gtk_side_pick(4) == 0 ? 360 + gtk_side_pick(100) : gtk_side_pick(200);
                g_string_append(s, " sequence");
                if (gtk_side_pick(3) == 0) help_key(&w, TOKEN_KEYS[gtk_side_pick(7)][gtk_side_pick(4)], 0, gap(), s);
                for (gint k = 0; k < 11; k++) {
                    gint64 g = k == 0 ? gap() : slow;
                    if (k == off) {
                        if (kind == 0) {
                            help_key(&w, GDK_KEY_x, 0, g, s); /* a key off: the sequence restarts */
                        } else if (kind == 1) {
                            g = 1001; /* a gap too long, by a millisecond */
                        } else if (kind == 2) {
                            help_key(&w, GDK_KEY_Shift_L, 0, g, s); /* a modifier alone: nothing */
                        } else if (kind == 3) {
                            help_key(&w, TOKEN_KEYS[tokens[k]][0], GDK_CONTROL_MASK, g, s); /* with Ctrl */
                        } else {
                            help_key(&w, TOKEN_KEYS[tokens[k]][0], GDK_SHIFT_MASK, g, s); /* with Shift: counts */
                            continue;
                        }
                    }
                    help_key(&w, TOKEN_KEYS[tokens[k]][gtk_side_pick(4)], 0, g, s);
                }
                break;
            }
            case 5: { /* refresh */
                if (gtk_side_pick(4) != 0) app->sidebar_view = 4;
                g_string_append_printf(s, " refresh view %d", app->sidebar_view);
                CALL(games_refresh)(app);
                break;
            }
            case 6: { /* a row selected, a folder opened or closed, by the user */
                GPtrArray* rows = g_ptr_array_new();
                all_rows(explorer_tree_get_root(app->tree), rows);
                if (rows->len > 0) {
                    ExplorerRow* row = g_ptr_array_index(rows, gtk_side_pick(rows->len));
                    if (row->children != NULL && gtk_side_pick(2)) {
                        g_string_append_printf(s, " toggle %s", row->path);
                        explorer_tree_toggle_expanded(app->tree, row);
                    } else {
                        g_string_append_printf(s, " select %s -> %d", row->path, explorer_tree_select(app->tree, row));
                    }
                } else if (gtk_side_pick(2)) {
                    explorer_tree_unselect_all(app->tree);
                }
                g_ptr_array_unref(rows);
                break;
            }
            case 7:
            case 8: { /* the selected row run */
                g_string_append(s, " activate");
                CALL(games_activate_selected)(app);
                break;
            }
            case 9:
            case 10: { /* a game launched */
                const gchar* id = IDS[gtk_side_pick(G_N_ELEMENTS(IDS))];
                g_string_append_printf(s, " launch %s", id != NULL ? id : "(null)");
                CALL(games_launch)(app, id);
                break;
            }
            case 11: { /* the tab shown closed (a page shown at random first) */
                if (gtk_notebook_get_n_pages(nb) > 0 && gtk_side_pick(2)) {
                    gtk_notebook_set_current_page(nb, gtk_side_pick(gtk_notebook_get_n_pages(nb)));
                }
                g_string_append_printf(s, " close shown %d -> %d", gtk_notebook_get_current_page(nb),
                                       CALL(games_tab_close_shown)(app));
                break;
            }
            case 12: { /* a tab closed: a page, another widget, NULL */
                gint n = gtk_notebook_get_n_pages(nb);
                gint which = gtk_side_pick(n + 2);
                GtkWidget* page = which < n ? gtk_notebook_get_nth_page(nb, which) : which == n ? w.other : NULL;
                g_string_append_printf(s, " close %d", which);
                CALL(games_close_tab)(app, page);
                break;
            }
            case 13: { /* a middle click on a game tab's header */
                gint n = gtk_notebook_get_n_pages(nb);
                if (n == 0) {
                    g_string_append(s, " no page");
                    break;
                }
                GtkWidget* page = gtk_notebook_get_nth_page(nb, gtk_side_pick(n));
                GtkWidget* header = gtk_notebook_get_tab_label(nb, page);
                GListModel* list = gtk_widget_observe_controllers(header);
                GtkGesture* click = NULL;
                for (guint k = 0; k < g_list_model_get_n_items(list); k++) {
                    GObject* c = g_list_model_get_item(list, k);
                    if (GTK_IS_GESTURE_CLICK(c)) click = GTK_GESTURE(c);
                    g_object_unref(c);
                }
                g_object_unref(list);
                g_string_append_printf(s, " middle click %s %d", id_of(page), click != NULL);
                if (click != NULL) g_signal_emit_by_name(click, "released", 1, 10.0, 5.0);
                break;
            }
            case 14: { /* a workspace hidden, shown, removed (the current one may change):
                        * mostly one that keeps game tabs, when one does */
                gint which = gtk_side_pick(app->num_workspaces + 1);
                if (gtk_side_pick(3) != 0) {
                    for (gint k = 0; k < app->num_workspaces; k++) {
                        if (app->workspaces[k].game_pages != NULL) which = k;
                    }
                }
                VirtualLayout* ws = which < app->num_workspaces ? &app->workspaces[which] : NULL;
                gint how = gtk_side_pick(4);
                g_string_append_printf(s, " ws %d how %d", which, how);
                if (how == 0) {
                    CALL(games_workspace_hidden)(app, ws);
                } else if (how == 1 || how == 2) {
                    CALL(games_workspace_shown)(app, ws);
                } else {
                    CALL(games_workspace_removed)(app, ws);
                }
                if (gtk_side_pick(3) == 0) app->current_ws = gtk_side_pick(app->num_workspaces + 1) - 1;
                break;
            }
            case 15: { /* the rows on a root of their own, their summaries */
                ExplorerRow* root = explorer_row_new_root();
                CALL(games_append_rows)(gtk_side_pick(6) == 0 ? NULL : root, app);
                GString* rows = g_string_new(NULL);
                GPtrArray* all = g_ptr_array_new();
                all_rows(root, all);
                for (guint k = 0; k < all->len; k++) {
                    ExplorerRow* r = g_ptr_array_index(all, k);
                    g_string_append_printf(rows, "\n%s|%s|%s|%s|%s|%s|%d", r->type, r->name, r->label, r->path, r->glyph,
                                           r->badge, r->children != NULL);
                    summary(r, rows);
                }
                g_ptr_array_unref(all);
                g_string_append(s, rows->str);
                g_string_free(rows, TRUE);
                g_object_unref(root);
                break;
            }
            case 16: { /* summaries of rows of other paths, no path, NULL */
                ExplorerRow* root = explorer_row_new_root();
                static const gchar* NAMES[] = {"Pac", "x%sy", "", "Échecs"};
                for (gint k = 0, n = 1 + gtk_side_pick(4); k < n; k++) {
                    const gchar* path = PATHS[gtk_side_pick(G_N_ELEMENTS(PATHS))];
                    ExplorerRow* r = explorer_row_append(root, "game", "x", NAMES[gtk_side_pick(G_N_ELEMENTS(NAMES))], path);
                    g_free(r->name);
                    r->name = g_strdup(NAMES[gtk_side_pick(G_N_ELEMENTS(NAMES))]);
                    if (path == NULL) {
                        g_free(r->path);
                        r->path = NULL;
                    }
                    g_string_append_printf(s, " [%s]", path != NULL ? path : "(null)");
                    summary(r, s);
                }
                if (gtk_side_pick(3) == 0) summary(NULL, s);
                g_object_unref(root);
                break;
            }
            case 17: { /* init */
                g_string_append(s, " init");
                CALL(games_init)(gtk_side_pick(5) == 0 ? NULL : app);
                break;
            }
            case 18: { /* the summary of the selected row */
                summary(explorer_tree_get_selected(app->tree), s);
                break;
            }
            default: { /* the notebook's page, the view, the panels changed */
                gint how = gtk_side_pick(4);
                g_string_append_printf(s, " change %d", how);
                if (how == 0) {
                    if (gtk_notebook_get_n_pages(nb) > 0) {
                        gtk_notebook_set_current_page(nb, gtk_side_pick(gtk_notebook_get_n_pages(nb)));
                    }
                } else if (how == 1) {
                    app->sidebar_view = gtk_side_pick(6);
                } else if (how == 2) {
                    gtk_widget_set_visible(app->help_window, gtk_side_pick(2));
                } else {
                    gtk_widget_set_visible(app->left_vbox, gtk_side_pick(2));
                }
                break;
            }
            }
            gtk_side_wait(w.win, 20);
            g_string_append_c(s, '\n');
            state(&w, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        for (gint i = 0; i < app->num_workspaces; i++) g_clear_pointer(&app->workspaces[i].game_pages, g_ptr_array_unref);
        if (app->selection_changed_id != 0) g_signal_handler_disconnect(app->tree, app->selection_changed_id);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        g_object_unref(app->tree);
        /* app kept: freed with its events at the end of the process */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "games", run);
}

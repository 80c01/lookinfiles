/* Differential test of topbar (tools/rust_difftest.sh src/chrome/topbar.c),
 * on the frame of gtk_side.h. The explorer, nav_history, sidebar,
 * status_bar, search, clock_pill, sysmon_indicator and icons are Rust on both
 * sides, help too (the real one: the help panel shown or hidden is
 * compared); help_guide and layout_history (C) are wrapped
 * (-Wl,--wrap: the calls noted, their answers set by the test).
 *
 * One application in a window: an explorer tree in the files panel, a
 * preview notebook, an editor box beside it under an editor paned, a
 * terminal box under a right paned, the top bar (topbar_new() with a
 * workspace minimap, a layouts button and a preferences button of the test)
 * and the split / swap buttons; update_path_label() on
 * APP_EVENT_CHROME_CHANGED, as main.c wires it. Each round: the folder
 * (under home, deep, accented, outside home: shown, not listed), the view,
 * sort, hidden files, the global mode, the panels shown or hidden, the
 * editor panel dedicated or not, an editor tab or none, the help panel /
 * guide open, the layout history's answers, then update_path_label().
 * Steps: a breadcrumb clicked; a panel pill clicked (the terminal only
 * while shown: showing it spawns a shell); the help pill clicked and
 * right-clicked; the history arrows clicked and right-clicked (the menu of
 * folders, an item of it clicked); the layout arrows clicked; the mode pill
 * clicked and an item of its menu; a field changed and update_path_label();
 * the timer, its expiry and the clock set. Compared after each step: the
 * top bar's and the split box's widget trees (times masked), the panels
 * shown, the focus, base_dir, view, mode, the navigation prefix, the
 * events, the wrapped calls; HOME masked. At the end topbar_free().
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/topbar.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "core/settings_store.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/nav_history.h"
#include "explorer/tree_nav.h"
#include "search/search.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

void c_update_path_label(AppData* app);
GtkWidget* c_topbar_new(AppData* app, GtkWidget* ws_minimap, GtkWidget* layouts_btn, GtkWidget* prefs_btn);
GtkWidget* c_topbar_split_button_new(AppData* app);
void c_topbar_set_timer(AppData* app, gint minutes);
void c_topbar_set_timer_expiry(AppData* app, SettingsExpiry expiry);
void c_topbar_set_clock(AppData* app, const Settings* settings);
void c_topbar_free(AppData* app);
void c_on_files_pill_clicked(GtkButton* btn, gpointer data);
void c_on_preview_pill_clicked(GtkButton* btn, gpointer data);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static GtkWidget* bar;
static GtkWidget* split;
static GString* calls;
static gchar* home;
static gchar* work;
static EditorTab tab;

/* ---- the wrapped C functions -------------------------------------------- */

static gboolean guide_open, guide_shown, can_back, can_fwd;

void __wrap_help_guide_show(AppData* a, const gchar* page) {
    (void)a;
    g_string_append_printf(calls, "[guide show %s]", page != NULL ? page : "-");
    guide_open = guide_shown = TRUE;
}
gboolean __wrap_help_guide_close_shown(AppData* a) {
    (void)a;
    g_string_append_printf(calls, "[guide close -> %d]", guide_shown);
    if (!guide_shown) return FALSE;
    guide_open = guide_shown = FALSE;
    return TRUE;
}
gboolean __wrap_help_guide_is_open(AppData* a) {
    (void)a;
    return guide_open;
}
void __wrap_layout_history_back(AppData* a) {
    (void)a;
    g_string_append(calls, "[layout back]");
}
void __wrap_layout_history_forward(AppData* a) {
    (void)a;
    g_string_append(calls, "[layout forward]");
}
gboolean __wrap_layout_history_can_go(AppData* a, gboolean back) {
    (void)a;
    return back ? can_back : can_fwd;
}

/* ---- the state ----------------------------------------------------------- */

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(text);
    g_string_replace(s, home, "~", 0);
    /* The clock: times of day and timers */
    GRegex* re = g_regex_new("[0-9]{1,2}:[0-9]{2}(:[0-9]{2})?( ?[AP]M)?", 0, 0, NULL);
    gchar* timed = g_regex_replace_literal(re, s->str, -1, 0, "TT", 0, NULL);
    g_regex_unref(re);
    g_string_free(s, TRUE);
    /* The CPU pill's tooltip and value: the machine's load once sampled
     * (sysmon_indicator) */
    re = g_regex_new("tip\\[(CPU [^]]*|System Monitor: [^]]*)\\]", 0, 0, NULL);
    gchar* tipped = g_regex_replace_literal(re, timed, -1, 0, "tip[sysmon]", 0, NULL);
    g_regex_unref(re);
    g_free(timed);
    re = g_regex_new("(\\.sysmon-indicator-value [^\n]*?label\\[)[^]]*\\]", 0, 0, NULL);
    gchar* out = g_regex_replace(re, tipped, -1, 0, "\\1load]", 0, NULL);
    g_regex_unref(re);
    g_free(tipped);
    return out;
}

static void on_event(AppData* a, const gchar* name) {
    (void)a;
    g_string_append_printf(calls, "[%s]", name);
}
static void on_status(AppData* a) { on_event(a, "status"); }
static void on_layout(AppData* a) { on_event(a, "layout"); }
static void on_rebuilt(AppData* a) { on_event(a, "rebuilt"); }
static void on_chrome(AppData* a) {
    on_event(a, "chrome");
    CALL(update_path_label)(a);
}

static const gchar* focus_name(void) {
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(win));
    if (f == NULL) return "none";
    if (f == app->tree_view || gtk_widget_is_ancestor(f, app->tree_view)) return "tree";
    if (f == app->text_view) return "text";
    if (f == tab.view) return "tab";
    return G_OBJECT_TYPE_NAME(f);
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    gchar* b = masked(app->base_dir);
    g_string_append_printf(s, "base %s view %d sort %d hidden %d mode %d prefix %d recenter %d focus %s", b,
                           app->sidebar_view, app->sort_mode, app->show_hidden, app->default_editor_mode,
                           app->nav_prefix, app->nav_recenter_step, focus_name());
    g_free(b);
    g_string_append_printf(s, "\npanels files %d preview %d editor %d editor paned %d right %d term %d",
                           gtk_widget_get_visible(app->left_vbox), gtk_widget_get_visible(app->viewer_box),
                           gtk_widget_get_visible(app->editor_box), gtk_widget_get_visible(app->editor_paned),
                           gtk_widget_get_visible(app->right_paned), gtk_widget_get_visible(app->term_scroll));
    g_string_append_printf(s, " help %d", app->help_window != NULL && gtk_widget_get_visible(app->help_window));
    gchar* d = masked(widget_dump(bar));
    g_string_append_printf(s, "\n%s", d);
    g_free(d);
    d = masked(widget_dump(split));
    g_string_append_printf(s, "\n%s", d);
    g_free(d);
    return g_string_free(s, FALSE);
}

static void record(const gchar* label, GString* r) {
    gtk_side_settle_for(win, 1500);
    gchar* s = state(NULL);
    g_string_append_printf(r, "\n%s\ncalls %s", s, calls->str);
    g_free(s);
    /* GTK's debug message of each drawing of a symbolic icon: as many as
     * frames drawn, which timing decides */
    g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
    gtk_side_record(label, r->str);
    g_string_truncate(calls, 0);
}

/* ---- the steps ----------------------------------------------------------- */

static const gchar* const DIRS[] = {"w", "w/sub", "w/sub/deep", "w/Été dir", "w/a/b/c/d/e/f", "w/a/b"};
static const gchar* const UNLISTED[] = {"/", "/usr", "/usr/share/doc", "relative/dir", "/a/b/c/d/e/f/g/h"};

static void popdown_all(void) {
    for (gint i = widget_dump_count(bar, GTK_TYPE_POPOVER) - 1; i >= 0; i--) {
        GtkWidget* p = widget_dump_nth(bar, GTK_TYPE_POPOVER, i);
        if (gtk_widget_get_visible(p)) gtk_popover_popdown(GTK_POPOVER(p));
    }
}

static void update(GString* r) {
    g_string_append(r, " update");
    CALL(update_path_label)(app);
}

static void set_dir(GString* r) {
    if (gtk_side_pick(4) == 0) {
        const gchar* d = GTK_SIDE_SOME(UNLISTED);
        g_string_append_printf(r, " base %s", d);
        g_free(app->base_dir);
        app->base_dir = g_strdup(d);
        return;
    }
    const gchar* rel = GTK_SIDE_SOME(DIRS);
    gchar* dir = g_build_filename(home, rel, NULL);
    g_string_append_printf(r, " dir %s", rel);
    if (app->sidebar_view == SIDEBAR_VIEW_FILES) {
        reload_directory(app, dir);
    } else {
        g_free(app->base_dir);
        app->base_dir = g_strdup(dir);
    }
    g_free(dir);
}

static void set_panels(GString* r) {
    GtkWidget* panels[] = {app->left_vbox, app->viewer_box, app->term_scroll, app->editor_box};
    /* Often a single panel: the one its pill keeps shown */
    gint only = gtk_side_pick(3) == 0 ? (gint)gtk_side_pick(G_N_ELEMENTS(panels)) : -1;
    for (guint i = 0; i < G_N_ELEMENTS(panels); i++)
        gtk_widget_set_visible(panels[i], only >= 0 ? (gint)i == only : gtk_side_pick(3) > 0);
    app->editor_dedicated = gtk_side_pick(2);
    gboolean with_tab = gtk_side_pick(2);
    g_list_free(app->editors);
    app->editors = with_tab ? g_list_append(NULL, &tab) : NULL;
    g_string_append_printf(r, " panels %d%d%d%d dedicated %d tab %d", gtk_widget_get_visible(app->left_vbox),
                           gtk_widget_get_visible(app->viewer_box), gtk_widget_get_visible(app->term_scroll),
                           gtk_widget_get_visible(app->editor_box), app->editor_dedicated, with_tab);
}

static void change_field(GString* r) {
    switch (gtk_side_pick(7)) {
    case 0: set_dir(r); break;
    case 1: {
        static const gint VIEWS[] = {SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_NOTES};
        app->sidebar_view = VIEWS[gtk_side_pick(G_N_ELEMENTS(VIEWS))];
        g_string_append_printf(r, " view %d", app->sidebar_view);
        break;
    }
    case 2:
        app->sort_mode = gtk_side_pick(SORT_COUNT);
        app->show_hidden = gtk_side_pick(2);
        g_string_append_printf(r, " sort %d hidden %d", app->sort_mode, app->show_hidden);
        break;
    case 3:
        app->default_editor_mode = gtk_side_pick(3);
        g_string_append_printf(r, " mode %d", app->default_editor_mode);
        break;
    case 4: set_panels(r); break;
    case 5:
        guide_open = gtk_side_pick(2);
        guide_shown = guide_open && gtk_side_pick(2);
        if (gtk_side_pick(2)) {
            if (app->help_window == NULL) app->help_window = g_object_ref_sink(gtk_label_new("help"));
            gtk_widget_set_visible(app->help_window, gtk_side_pick(2));
        }
        g_string_append_printf(r, " guide %d shown %d help %d", guide_open, guide_shown,
                               app->help_window != NULL && gtk_widget_get_visible(app->help_window));
        break;
    default:
        can_back = gtk_side_pick(2);
        can_fwd = gtk_side_pick(2);
        g_string_append_printf(r, " layout can %d %d", can_back, can_fwd);
        break;
    }
    update(r);
}

static GtkWidget* button_by_tip(GtkWidget* root, const gchar* prefix) {
    for (gint i = 0; i < widget_dump_count(root, GTK_TYPE_BUTTON); i++) {
        GtkWidget* b = widget_dump_nth(root, GTK_TYPE_BUTTON, i);
        if (g_str_has_prefix(gtk_widget_get_tooltip_text(b) != NULL ? gtk_widget_get_tooltip_text(b) : "", prefix))
            return b;
    }
    return NULL;
}

static void press(GtkWidget* w, guint button) {
    GListModel* ctl = gtk_widget_observe_controllers(w);
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button)
            g_signal_emit_by_name(c, "pressed", 1, 2.0, 3.0);
        g_object_unref(c);
    }
    g_object_unref(ctl);
}

static void click_breadcrumb(GString* r) {
    GtkWidget* crumbs = gtk_widget_get_next_sibling(gtk_widget_get_next_sibling(gtk_widget_get_first_child(bar)));
    gint n = widget_dump_count(crumbs, GTK_TYPE_BUTTON);
    if (n == 0) {
        g_string_append(r, " no breadcrumb");
        return;
    }
    gint k = gtk_side_pick(n);
    GtkWidget* b = widget_dump_nth(crumbs, GTK_TYPE_BUTTON, k);
    gchar* tip = masked(gtk_widget_get_tooltip_text(b));
    g_string_append_printf(r, " breadcrumb %d [%s]", k, tip);
    g_free(tip);
    g_signal_emit_by_name(b, "clicked");
}

static void click_pill(GString* r) {
    static const gchar* const PILLS[] = {"Show / Hide Explorer", "Show / Hide Preview", "Show / Hide Main",
                                         "Show / Hide Terminal"};
    const gchar* p = GTK_SIDE_SOME(PILLS);
    GtkWidget* b = button_by_tip(bar, p);
    g_string_append_printf(r, " pill %s %s", p, b != NULL ? "clicked" : "missing");
    if (b == NULL) return;
    /* Showing the terminal spawns a shell */
    if (g_str_has_suffix(p, "Terminal") && !gtk_widget_get_visible(app->term_scroll)) {
        g_string_append(r, ", hidden terminal: not clicked");
        return;
    }
    g_signal_emit_by_name(b, "clicked");
}

static void direct_pill(GString* r) {
    gboolean files = gtk_side_pick(2);
    g_string_append_printf(r, " on_%s_pill_clicked", files ? "files" : "preview");
    if (files) CALL(on_files_pill_clicked)(NULL, app);
    else CALL(on_preview_pill_clicked)(NULL, app);
}

static void help_pill(GString* r) {
    GtkWidget* b = button_by_tip(bar, "User Guide");
    gboolean right = gtk_side_pick(2);
    g_string_append_printf(r, " help %s", right ? "right-clicked" : "clicked");
    if (right) press(b, GDK_BUTTON_SECONDARY);
    else g_signal_emit_by_name(b, "clicked");
}

static void history(GString* r) {
    gboolean back = gtk_side_pick(2);
    GtkWidget* b = button_by_tip(bar, back ? "Back (" : "Forward (");
    gint how = gtk_side_pick(3);
    g_string_append_printf(r, " history %s %s", back ? "back" : "forward", how == 0 ? "clicked" : "right-clicked");
    if (how == 0) {
        g_signal_emit_by_name(b, "clicked");
        return;
    }
    press(b, GDK_BUTTON_SECONDARY);
    GtkWidget* p = widget_dump_nth(b, GTK_TYPE_POPOVER, 0);
    if (p == NULL || !gtk_widget_get_visible(p) || how == 1) return;
    gint n = widget_dump_count(p, GTK_TYPE_BUTTON);
    gint k = gtk_side_pick(n);
    GtkWidget* item = widget_dump_nth(p, GTK_TYPE_BUTTON, k);
    g_string_append_printf(r, ", item %d of %d sensitive %d", k, n, gtk_widget_get_sensitive(item));
    g_signal_emit_by_name(item, "clicked");
}

static void layout_arrow(GString* r) {
    gboolean back = gtk_side_pick(2);
    g_string_append_printf(r, " layout %s", back ? "back" : "forward");
    g_signal_emit_by_name(button_by_tip(bar, back ? "Previous Layout" : "Next Layout"), "clicked");
}

static void mode_pill(GString* r) {
    GtkWidget* b = button_by_tip(bar, "Global Mode");
    g_string_append(r, " mode pill");
    g_signal_emit_by_name(b, "clicked");
    GtkWidget* p = NULL;
    for (gint i = 0; i < widget_dump_count(b, GTK_TYPE_POPOVER); i++) {
        GtkWidget* q = widget_dump_nth(b, GTK_TYPE_POPOVER, i);
        if (gtk_widget_get_visible(q)) p = q;
    }
    if (p == NULL || gtk_side_pick(4) == 0) return;
    gint k = gtk_side_pick(widget_dump_count(p, GTK_TYPE_BUTTON));
    GtkWidget* item = widget_dump_nth(p, GTK_TYPE_BUTTON, k);
    app->nav_prefix = 1;
    app->nav_recenter_step = 2;
    g_string_append_printf(r, ", item %s", gtk_button_get_label(GTK_BUTTON(item)));
    g_signal_emit_by_name(item, "clicked");
}

static void clock_step(GString* r) {
    switch (gtk_side_pick(3)) {
    case 0: {
        static const gint MINUTES[] = {0, 1, 25, 60, 600};
        gint m = MINUTES[gtk_side_pick(G_N_ELEMENTS(MINUTES))];
        g_string_append_printf(r, " timer %d", m);
        CALL(topbar_set_timer)(app, m);
        break;
    }
    case 1: {
        SettingsExpiry e = gtk_side_pick(3);
        g_string_append_printf(r, " expiry %d", e);
        CALL(topbar_set_timer_expiry)(app, e);
        break;
    }
    default:
        app->settings.clock_shown = gtk_side_pick(2);
        app->settings.clock_12h = gtk_side_pick(2);
        app->settings.clock_seconds = gtk_side_pick(2);
        app->settings.timers_shown = gtk_side_pick(2);
        g_string_append_printf(r, " clock shown %d 12h %d seconds %d timers %d", app->settings.clock_shown,
                               app->settings.clock_12h, app->settings.clock_seconds, app->settings.timers_shown);
        CALL(topbar_set_clock)(app, &app->settings);
        break;
    }
}

static void split_buttons(GString* r) {
    /* Their visibility and tooltips (update_path_label()); a click moves
     * the editor tabs, which needs the editor notebooks: not clicked */
    GtkWidget* s = widget_dump_nth(split, GTK_TYPE_BUTTON, gtk_side_pick(2));
    g_string_append_printf(r, " split box [%s] shown %d", gtk_widget_get_tooltip_text(s), gtk_widget_get_visible(s));
}

static void step(GString* r, gint what) {
    switch (what) {
    case 0: click_breadcrumb(r); break;
    case 1: click_pill(r); break;
    case 2: direct_pill(r); break;
    case 3: help_pill(r); break;
    case 4: history(r); break;
    case 5: layout_arrow(r); break;
    case 6: mode_pill(r); break;
    case 7: clock_step(r); break;
    case 8: split_buttons(r); break;
    default: change_field(r); break;
    }
}

static void round_options(GString* r) {
    popdown_all();
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    set_dir(r);
    static const gint VIEWS[] = {SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_NOTES};
    app->sidebar_view = VIEWS[gtk_side_pick(G_N_ELEMENTS(VIEWS))];
    app->sort_mode = gtk_side_pick(SORT_COUNT);
    app->show_hidden = gtk_side_pick(2);
    app->default_editor_mode = gtk_side_pick(3);
    g_string_append_printf(r, " view %d sort %d hidden %d mode %d", app->sidebar_view, app->sort_mode,
                           app->show_hidden, app->default_editor_mode);
    set_panels(r);
    guide_open = gtk_side_pick(2);
    guide_shown = guide_open && gtk_side_pick(2);
    can_back = gtk_side_pick(2);
    can_fwd = gtk_side_pick(2);
    g_string_append_printf(r, " guide %d %d layout %d %d", guide_open, guide_shown, can_back, can_fwd);
    update(r);
}

/* ---- the window ---------------------------------------------------------- */

static void write_file(const gchar* rel) {
    gchar* p = g_build_filename(work, rel, NULL);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(p, "x\n", -1, NULL);
    g_free(dir);
    g_free(p);
}

static GtkWidget* window_new(void) {
    app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->num_workspaces = 1;
    search_init(app);
    settings_defaults(&app->settings);
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->text_view, gtk_label_new("Preview"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->viewer_box, TRUE);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    tab.view = gtk_text_view_new();
    tab.name = g_strdup("tab.txt");
    app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->editor_box), tab.view);
    app->editor_paned = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(app->editor_paned), app->viewer_box);
    gtk_box_append(GTK_BOX(app->editor_paned), app->editor_box);
    app->term_scroll = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->term_scroll), gtk_label_new("terminal"));
    app->right_paned = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->right_paned), app->editor_paned);
    gtk_box_append(GTK_BOX(app->right_paned), app->term_scroll);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
    gtk_box_append(GTK_BOX(app->left_vbox), scroll);
    gtk_widget_set_size_request(app->left_vbox, 250, -1);
    GtkWidget* outer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_vexpand(box, TRUE);
    gtk_box_append(GTK_BOX(box), app->left_vbox);
    gtk_box_append(GTK_BOX(box), app->right_paned);
    gtk_box_append(GTK_BOX(outer), box);
    GtkWidget* w = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w), 1400, 500);
    gtk_window_set_child(GTK_WINDOW(w), app_dialog_window_overlay_new(outer));
    gtk_window_present(GTK_WINDOW(w));
    app->window = GTK_WINDOW(w);
    app->base_dir = g_strdup(work);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    bar = CALL(topbar_new)(app, gtk_label_new("ws-minimap"), gtk_button_new_with_label("layouts"),
                           gtk_button_new_with_label("prefs"));
    gtk_box_prepend(GTK_BOX(outer), bar);
    split = CALL(topbar_split_button_new)(app);
    gtk_notebook_set_action_widget(GTK_NOTEBOOK(app->notebook), split, GTK_PACK_END);
    return w;
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    work = g_build_filename(home, "w", NULL);
    calls = g_string_new(NULL);
    static const gchar* const FILES[] = {"a.txt", "sub/s.txt", "sub/deep/d.txt", "Été dir/e.txt",
                                         "a/b/c/d/e/f/g.txt"};
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) write_file(FILES[i]);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);

    win = window_new();
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    gtk_side_set_state(state, NULL);
    GString* r = g_string_new("init");
    reload_directory(app, work);
    update(r);
    record("init", r);
    g_string_free(r, TRUE);
    for (guint round = 0; round < rounds; round++) {
        r = g_string_new(NULL);
        g_string_append_printf(r, "round %u:", round);
        round_options(r);
        record("round", r);
        g_string_free(r, TRUE);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            r = g_string_new(NULL);
            gint what = gtk_side_pick(12);
            g_string_append_printf(r, "round %u step %d:", round, what);
            step(r, what);
            record("step", r);
            g_string_free(r, TRUE);
        }
    }
    popdown_all();
    /* At exit: the bar's widgets forgotten; a new bar starts empty */
    CALL(topbar_free)(app);
    r = g_string_new(NULL);
    g_string_append_printf(r, "freed %d", app->topbar == NULL);
    CALL(update_path_label)(app);
    g_string_append_printf(r, " updated, bar %d", app->topbar != NULL);
    gtk_side_record("free", r->str);
    g_string_free(r, TRUE);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "topbar", run);
}

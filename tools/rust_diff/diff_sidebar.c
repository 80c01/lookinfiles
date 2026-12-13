/* Differential test of sidebar (tools/rust_difftest.sh src/chrome/sidebar.c),
 * on the frame of gtk_side.h. The explorer (tree, file list, bookmarks,
 * notes, machines, games) and the dialogs are Rust on both sides.
 *
 * One application with an explorer tree under the header in a window
 * (dialogs on its overlay), an entry holding the focus at each step's
 * start. First a header made without an application. Each round: the view
 * (files, bookmarks, notes, machines, games), the hidden files, the game
 * mode's unlock and the folder shown (an upper-case, a lower-case, an
 * accented, a deep one), then sidebar_header_update(). Random steps: a
 * button of the header clicked (any, shown or not: the view switches, the
 * actions of each bar, the collapse toggles); the title pressed; a field
 * changed (view, hidden, unlock, folder) and sidebar_header_update(); a
 * folder row expanded or collapsed (the collapse toggles follow at idle);
 * the tree's model swapped as a workspace switch does, and back; the header
 * made again (its widgets in place of the old ones). Compared after each
 * step: the header's widget tree (labels, tooltips, icons, classes, shown),
 * sidebar_header_update()'s result, the view, the hidden files, the folder,
 * the rows (expanded), whether the tree has the focus, the events and the
 * dialogs seen (cancelled), the notices; HOME and the configuration folders
 * masked. In the machines and games views the selection is cleared before
 * a click (a terminal, a connection or a game would start).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/sidebar.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "explorer/bookmarks.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/remote.h"
#include "explorer/tree_nav.h"
#include "notes/notes.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <utime.h>

GtkWidget* c_create_sidebar_header(AppData* app);
gboolean c_sidebar_header_update(AppData* app);
void c_sidebar_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static GtkWidget* header;
static GtkWidget* entry;
static GString* calls;
static gchar* home;
static gchar* work;
static gboolean last_update = -1;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(text);
    g_string_replace(s, g_getenv("XDG_CONFIG_HOME"), "$CONFIG", 0);
    g_string_replace(s, g_getenv("XDG_DATA_HOME"), "$DATA", 0);
    g_string_replace(s, home, "~", 0);
    return g_string_free(s, FALSE);
}

/* ---- the state ----------------------------------------------------------- */

static void on_event(AppData* a, const gchar* name) {
    (void)a;
    g_string_append_printf(calls, "[%s]", name);
}
static void on_status(AppData* a) {
    gchar* t = masked(app_notice_get(a, NULL, NULL));
    g_string_append_printf(calls, "[notice %s]", t);
    g_free(t);
}
static void on_chrome(AppData* a) { on_event(a, "chrome"); }
static void on_files(AppData* a) { on_event(a, "files"); }
static void on_layout(AppData* a) { on_event(a, "layout"); }
static void on_stale(AppData* a) { on_event(a, "stale"); }

/* A dialog shown: its title noted, cancelled */
static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = widget_dump_nth(gtk_window_get_child(GTK_WINDOW(win)), APP_TYPE_DIALOG, 0);
    if (dialog == NULL || !gtk_widget_get_visible(dialog)) return G_SOURCE_CONTINUE;
    GtkWidget* title = widget_dump_nth(dialog, GTK_TYPE_LABEL, 0);
    g_string_append_printf(calls, "[dialog %s]", title != NULL ? gtk_label_get_text(GTK_LABEL(title)) : "-");
    app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    return G_SOURCE_CONTINUE;
}

static void dump_rows(ExplorerRow* row, gint depth, GString* s) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        gchar* p = masked(c->path);
        gchar* l = masked(c->label);
        g_string_append_printf(s, "\n%*s%s '%s' %s%s", depth * 2, "", c->type, l, p,
                               explorer_tree_is_expanded(app->tree, c) ? " +" : "");
        g_free(l);
        g_free(p);
        if (explorer_tree_is_expanded(app->tree, c)) dump_rows(c, depth + 1, s);
    }
}

/* The icons of the header's buttons (GIcons: widget_dump() shows no name) */
static void icons(GtkWidget* w, GString* s) {
    g_string_append(s, "icons:");
    gint n = widget_dump_count(w, GTK_TYPE_IMAGE);
    for (gint i = 0; i < n; i++) {
        GtkImage* im = GTK_IMAGE(widget_dump_nth(w, GTK_TYPE_IMAGE, i));
        GIcon* icon = gtk_image_get_storage_type(im) == GTK_IMAGE_GICON ? gtk_image_get_gicon(im) : NULL;
        gchar* text = icon != NULL ? g_icon_to_string(icon) : g_strdup(gtk_image_get_icon_name(im));
        g_string_append_printf(s, " %s", text != NULL ? text : "-");
        g_free(text);
    }
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    gchar* b = masked(app->base_dir);
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(win));
    gboolean tree_focus = focus != NULL && (focus == app->tree_view || gtk_widget_is_ancestor(focus, app->tree_view));
    g_string_append_printf(s, "base %s view %d hidden %d unlocked %d update %d tree focus %d entry focus %d", b,
                           app->sidebar_view, app->show_hidden, app->game_mode_unlocked, last_update, tree_focus,
                           focus == entry || (focus != NULL && gtk_widget_is_ancestor(focus, entry)));
    g_free(b);
    gchar* d = masked(widget_dump(header));
    g_string_append_printf(s, "\n%s", d);
    g_free(d);
    icons(header, s);
    dump_rows(explorer_tree_get_root(app->tree), 0, s);
    return g_string_free(s, FALSE);
}

/* ---- the steps ----------------------------------------------------------- */

static const gint VIEWS[] = {SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_NOTES,
                             SIDEBAR_VIEW_REMOTE, SIDEBAR_VIEW_GAMES};
static const gchar* const DIRS[] = {"w", "w/sub", "w/Été dir", "w/sub/deep", "w/MiXed"};

/* A view switched to and drawn, as the window's chrome does */
static void show_view(gint view) {
    explorer_set_view(app, view);
    if (view == SIDEBAR_VIEW_BOOKMARKS) bookmarks_refresh(app);
    else if (view == SIDEBAR_VIEW_NOTES) notes_refresh(app);
    else if (view == SIDEBAR_VIEW_REMOTE) remote_refresh(app);
}

static void set_dir(GString* r) {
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

static void update(GString* r) {
    last_update = CALL(sidebar_header_update)(app);
    g_string_append_printf(r, " update -> %d", last_update);
}

static void change_field(GString* r) {
    switch (gtk_side_pick(4)) {
    case 0: {
        gint view = VIEWS[gtk_side_pick(G_N_ELEMENTS(VIEWS))];
        g_string_append_printf(r, " view %d", view);
        show_view(view);
        break;
    }
    case 1:
        app->show_hidden = !app->show_hidden;
        g_string_append_printf(r, " hidden %d", app->show_hidden);
        break;
    case 2:
        app->game_mode_unlocked = !app->game_mode_unlocked;
        g_string_append_printf(r, " unlocked %d", app->game_mode_unlocked);
        break;
    default: set_dir(r); break;
    }
    update(r);
}

static void click(GString* r) {
    gint n = widget_dump_count(header, GTK_TYPE_BUTTON);
    gint k = gtk_side_pick(n);
    GtkWidget* btn = widget_dump_nth(header, GTK_TYPE_BUTTON, k);
    if (app->sidebar_view == SIDEBAR_VIEW_REMOTE || app->sidebar_view == SIDEBAR_VIEW_GAMES) {
        explorer_tree_unselect_all(app->tree);
    }
    const gchar* tip = gtk_widget_get_tooltip_text(btn);
    g_string_append_printf(r, " click %d [%s]", k, tip != NULL ? tip : "-");
    g_signal_emit_by_name(btn, "clicked");
}

static void press_title(GString* r) {
    GtkWidget* title = widget_dump_nth(header, GTK_TYPE_LABEL, 0);
    GListModel* ctl = gtk_widget_observe_controllers(title);
    g_string_append(r, " title pressed");
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "pressed", 1, 2.0, 3.0);
        g_object_unref(c);
    }
    g_object_unref(ctl);
}

static void collect(ExplorerRow* row, GPtrArray* out) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        if (c->children != NULL) g_ptr_array_add(out, c);
        if (explorer_tree_is_expanded(app->tree, c)) collect(c, out);
    }
}

static void toggle_row(GString* r) {
    GPtrArray* rows = g_ptr_array_new();
    collect(explorer_tree_get_root(app->tree), rows);
    if (rows->len == 0) {
        g_string_append(r, " no folder row");
    } else {
        ExplorerRow* row = rows->pdata[gtk_side_pick(rows->len)];
        gchar* l = masked(row->label);
        g_string_append_printf(r, " toggle %s", l);
        g_free(l);
        explorer_tree_toggle_expanded(app->tree, row);
    }
    g_ptr_array_unref(rows);
}

static void swap_model(GString* r) {
    g_string_append(r, " model swapped and back");
    ExplorerTreeState* saved = explorer_tree_swap_state(app->tree, NULL);
    gtk_side_settle(win);
    gchar* s = state(NULL);
    g_string_append_printf(r, "\nwhile swapped:\n%s", s);
    g_free(s);
    explorer_tree_state_free(explorer_tree_swap_state(app->tree, saved));
}

static void remake(GString* r) {
    g_string_append(r, " header made again");
    GtkWidget* parent = gtk_widget_get_parent(header);
    gtk_box_remove(GTK_BOX(parent), header);
    header = CALL(create_sidebar_header)(app);
    gtk_box_prepend(GTK_BOX(parent), header);
}

static void step(GString* r, gint what) {
    gtk_widget_grab_focus(entry);
    switch (what) {
    case 0: case 1: case 2: case 3: click(r); break;
    case 4: press_title(r); break;
    case 5: case 6: change_field(r); break;
    case 7: toggle_row(r); break;
    case 8: swap_model(r); break;
    default: remake(r); break;
    }
}

static void round_options(GString* r) {
    gint view = VIEWS[gtk_side_pick(G_N_ELEMENTS(VIEWS))];
    app->show_hidden = gtk_side_pick(2);
    app->game_mode_unlocked = gtk_side_pick(2);
    show_view(SIDEBAR_VIEW_FILES);
    set_dir(r);
    show_view(view);
    g_string_append_printf(r, " view %d hidden %d unlocked %d", view, app->show_hidden, app->game_mode_unlocked);
    update(r);
}

/* ---- the files ----------------------------------------------------------- */

static void set_time(const gchar* path) {
    static time_t next = 1000000000;
    struct utimbuf t = {next, next};
    next += 100;
    utime(path, &t);
}

static void write_file(const gchar* rel, const gchar* text) {
    gchar* p = g_build_filename(work, rel, NULL);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(p, text, -1, NULL);
    set_time(p);
    g_free(dir);
    g_free(p);
}

static GtkWidget* window_new(void) {
    app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->num_workspaces = 1;
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_tree_row_toggled), app);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    app->preview_stack = gtk_stack_new();
    gtk_stack_add_named(GTK_STACK(app->preview_stack), app->text_view, "text");
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->preview_stack, gtk_label_new("Preview"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    entry = gtk_entry_new();
    gtk_box_append(GTK_BOX(app->viewer_box), entry);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    app->help_window = gtk_label_new("help");
    gtk_widget_set_visible(app->help_window, FALSE);
    gtk_box_append(GTK_BOX(app->viewer_box), app->help_window);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
    gtk_box_append(GTK_BOX(app->left_vbox), scroll);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_size_request(app->left_vbox, 300, -1);
    gtk_box_append(GTK_BOX(box), app->left_vbox);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    GtkWidget* w = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w), 700, 400);
    gtk_window_set_child(GTK_WINDOW(w), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(w));
    app->window = GTK_WINDOW(w);
    return w;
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

/* Whatever the seed: each view's switch clicked while that view is shown
 * (its list focused) and while another one is */
static void fixed_cases(void) {
    static const gchar* const SWITCHES[] = {"Explorer (Ctrl+A)", "Bookmarks (Ctrl+A)", "Notes (Ctrl+U)",
                                            "Machines (Ctrl+Shift+R)", "Games (Game Mode)"};
    for (gint v = 0; v < 5; v++) {
        for (gint other = 0; other < 2; other++) {
            gint shown = other ? (v + 1) % 5 : v;
            /* Through the files view, as a round starts (notes_refresh()
             * straight after toggle_bookmarks_view() from the notes view
             * did not return here) */
            show_view(SIDEBAR_VIEW_FILES);
            reload_directory(app, work);
            show_view(shown);
            explorer_tree_unselect_all(app->tree);
            GString* r = g_string_new(NULL);
            update(r);
            gtk_side_settle_for(win, 1500);
            gtk_widget_grab_focus(entry);
            g_string_append_printf(r, "fixed: view %d, %s clicked", shown, SWITCHES[v]);
            for (gint i = 0; i < widget_dump_count(header, GTK_TYPE_BUTTON); i++) {
                GtkWidget* btn = widget_dump_nth(header, GTK_TYPE_BUTTON, i);
                if (g_strcmp0(gtk_widget_get_tooltip_text(btn), SWITCHES[v]) == 0) g_signal_emit_by_name(btn, "clicked");
            }
            record("fixed", r);
            g_string_free(r, TRUE);
        }
    }
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    work = g_build_filename(home, "w", NULL);
    calls = g_string_new(NULL);
    write_file("a.txt", "text\n");
    write_file(".hidden.txt", "h\n");
    write_file("sub/s.txt", "s\n");
    write_file("sub/deep/d.txt", "d\n");
    write_file("sub/deep/more/m.txt", "m\n");
    write_file("Été dir/e.txt", "e\n");
    write_file("MiXed/x.txt", "x\n");
    write_file(".hid/y.txt", "y\n");
    /* Bookmarks: a folder with a bookmark of a folder */
    gchar* cfg = app_config_dir();
    g_mkdir_with_parents(cfg, 0700);
    gchar* bm = g_build_filename(cfg, "bookmarks.xml", NULL);
    gchar* xml = g_strdup_printf("<bookmarks version=\"2\">\n<folder name=\"BF\" expanded=\"false\">\n"
                                 "  <bookmark name=\"BS\" target=\"%s/sub\"/>\n</folder>\n"
                                 "<bookmark name=\"BA\" target=\"%s/a.txt\"/>\n</bookmarks>\n", work, work);
    g_file_set_contents(bm, xml, -1, NULL);
    g_free(xml);
    g_free(bm);
    g_free(cfg);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);

    /* A header without an application */
    GtkWidget* lone = g_object_ref_sink(CALL(create_sidebar_header)(NULL));
    gchar* d = widget_dump(lone);
    GString* ic = g_string_new(NULL);
    icons(lone, ic);
    gchar* rec = g_strdup_printf("no app\n%s\n%s\nupdate NULL -> %d", d, ic->str, CALL(sidebar_header_update)(NULL));
    g_string_free(ic, TRUE);
    gtk_side_record("no app", rec);
    g_free(rec);
    g_free(d);
    g_object_unref(lone);

    win = window_new();
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    bookmarks_init(app);
    notes_init(app);
    remote_init(app);
    gtk_side_set_state(state, NULL);
    app->base_dir = g_strdup(work);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    /* Before the header: FALSE */
    GString* r = g_string_new(NULL);
    g_string_append_printf(r, "before the header: update -> %d", CALL(sidebar_header_update)(app));
    reload_directory(app, work);
    header = CALL(create_sidebar_header)(app);
    gtk_box_prepend(GTK_BOX(app->left_vbox), header);
    record("init", r);
    g_string_free(r, TRUE);
    guint drive_id = g_timeout_add(10, drive, NULL);
    fixed_cases();
    for (guint round = 0; round < rounds; round++) {
        r = g_string_new(NULL);
        g_string_append_printf(r, "round %u:", round);
        round_options(r);
        record("round", r);
        g_string_free(r, TRUE);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            r = g_string_new(NULL);
            gint what = gtk_side_pick(10);
            g_string_append_printf(r, "round %u step %d:", round, what);
            step(r, what);
            record("step", r);
            g_string_free(r, TRUE);
        }
    }
    g_source_remove(drive_id);
    /* At exit: the header's widgets forgotten */
    CALL(sidebar_free)(app);
    r = g_string_new(NULL);
    g_string_append_printf(r, "freed %d update -> %d", app->sidebar_header == NULL, CALL(sidebar_header_update)(app));
    gtk_side_record("free", r->str);
    g_string_free(r, TRUE);
}

int main(int argc, char** argv) {
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    g_setenv("PATH", "/usr/bin:/bin", TRUE); /* no container engine */
    return gtk_side_main(argc, argv, "sidebar", run);
}

/* Differential test of bookmarks (tools/rust_difftest.sh
 * src/explorer/bookmarks.c), on the frame of gtk_side.h (each side its own
 * HOME and configuration: the bookmarks file is the side's own).
 *
 * One AppData for the run, in the bookmarks view: the explorer tree in a
 * window with a dialog overlay, its "row-toggled" handler calling
 * bookmarks_handle_row_toggled() (the files view's is Rust on both
 * sides), the text view, a notebook; the context menu attached. The
 * search, the media and the preview state are replaced (-Wl,--wrap):
 * their calls are recorded; the browser (C) too, available or not.
 * Random steps: the bookmarks file written (folders nested, links, names
 * missing, icons known or not, malformed, the legacy flat file, none) then
 * bookmarks_free() and bookmarks_init(); add, new folder, edit, delete
 * (from the selection, the keys, the context menu), each with its dialogs
 * answered (a name and a location typed or left, a folder and an icon
 * chosen, OK, Cancel, Remove, dismissed: a refused OK answered again);
 * move up / down; sort; collapse / expand all; a folder row expanded or
 * collapsed; reexpand; activate (folders, missing paths, folders and
 * files on disk, web pages, other URIs, saved workspaces and searches);
 * the keys of the view (with Ctrl, Alt, Shift); Ctrl+D from the files
 * view (a row selected or not); APP_EVENT_ADD_BOOKMARK's request;
 * bookmarks_add_session(), bookmarks_folder_names() and
 * bookmarks_add_fixed_at() from the bookmarks view or another one; the
 * context menu on a row or on nothing, an entry clicked. After each step
 * the main loop runs until the state is still. Compared: the rows (type,
 * name, label, path, badge, glyph, icon, id, expanded), the selection,
 * the view, base_dir, nav_prefix, any expanded, the folder names and
 * their default, the bookmarks file, the saved workspace and search files
 * left, the events, the wraps' calls, the dialogs and menus seen, every
 * message logged; the side's HOME masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h), with EXTRA_LDFLAGS="-Wl,--wrap=X"
 * for each X of: browser_available browser_open search_clear_explorer
 * search_forget_viewer_match audio_preview_stop video_preview_stop
 * preview_state_set_file preview_state_path preview_state_kind */
#include "explorer/bookmarks.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/tree_nav.h"
#include "search/deep_search_store.h"
#include "widgets/dialog.h"
#include "workspace/session_store.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

void c_bookmarks_init(AppData* app);
void c_bookmarks_free(AppData* app);
gboolean c_bookmarks_loaded(const AppData* app);
void c_bookmarks_save(AppData* app);
void c_bookmarks_append_rows(ExplorerRow* root, AppData* app);
void c_bookmarks_reexpand(AppData* app);
void c_bookmarks_refresh(AppData* app);
gboolean c_bookmarks_handle_row_toggled(AppData* app, ExplorerRow* row, gboolean expanded);
gboolean c_bookmarks_handle_key(AppData* app, guint keyval, GdkModifierType state);
void c_bookmarks_attach_context_menu(AppData* app);
void c_bookmarks_add_from_context(AppData* app);
void c_bookmarks_add_requested(AppData* app);
void c_bookmarks_add(AppData* app);
void c_bookmarks_new_folder(AppData* app);
void c_bookmarks_add_session(AppData* app, const gchar* name, const gchar* target);
gchar** c_bookmarks_folder_names(AppData* app, guint* out_default);
void c_bookmarks_add_fixed_at(AppData* app, const gchar* name, const gchar* target, guint folder_idx);
void c_bookmarks_edit_selected(AppData* app);
void c_bookmarks_delete_selected(AppData* app);
void c_bookmarks_move_selected(AppData* app, gint delta);
void c_bookmarks_activate_selected(AppData* app);
void c_bookmarks_toggle_sort(AppData* app);
gboolean c_bookmarks_any_expanded(AppData* app);
void c_bookmarks_toggle_collapse_expand(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* home;
static GString* events;
static GtkWidget* win;
static AppData* app;
static gboolean browser;
static gint answer; /* the dialogs: 0 OK, 1 Cancel, 2 dismissed, 3 Remove */
static gint tries;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(NULL);
    gsize n = strlen(home);
    for (const gchar* p = text; *p != '\0';) {
        if (strncmp(p, home, n) == 0) {
            g_string_append(s, "<home>");
            p += n;
        } else {
            g_string_append_c(s, *p++);
        }
    }
    return g_string_free(s, FALSE);
}

/* The side's own directories in the messages logged: masked; the GTK
 * frame notes dropped */
static void mask_log(void) {
    const gchar* side = g_getenv("DIFF_SIDE");
    if (side == NULL) return;
    gchar* own = g_strdup_printf("-side%s/", side);
    gchar** parts = g_strsplit(gtk_side_log->str, own, -1);
    gchar* joined = g_strjoinv("-side/", parts);
    g_string_assign(gtk_side_log, joined);
    g_free(joined);
    g_strfreev(parts);
    g_free(own);
    /* GTK's debug note on each frame drawn: as many as frames */
    g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
}

static void note(const gchar* what, const gchar* text) {
    gchar* m = masked(text);
    g_string_append_printf(events, "[%s %s]", what, m);
    g_free(m);
}

/* ---- the C modules replaced ---------------------------------------------- */

gboolean __wrap_browser_available(void);
gboolean __wrap_browser_available(void) {
    return browser;
}

void __wrap_browser_open(AppData* a, const gchar* uri);
void __wrap_browser_open(AppData* a, const gchar* uri) {
    (void)a;
    note("browser_open", uri);
}

void __wrap_search_clear_explorer(AppData* a);
void __wrap_search_clear_explorer(AppData* a) {
    note("search_clear", a->base_dir);
}

void __wrap_search_forget_viewer_match(AppData* a);
void __wrap_search_forget_viewer_match(AppData* a) {
    (void)a;
    note("search_forget", NULL);
}

void __wrap_audio_preview_stop(AppData* a);
void __wrap_audio_preview_stop(AppData* a) {
    (void)a;
    note("audio_stop", NULL);
}

void __wrap_video_preview_stop(AppData* a);
void __wrap_video_preview_stop(AppData* a) {
    (void)a;
    note("video_stop", NULL);
}

void __wrap_preview_state_set_file(AppData* a, const gchar* path, const gchar* name);
void __wrap_preview_state_set_file(AppData* a, const gchar* path, const gchar* name) {
    (void)a;
    gchar* m = masked(path);
    g_string_append_printf(events, "[preview_set %s %s]", m, name != NULL ? name : "(null)");
    g_free(m);
}

const gchar* __wrap_preview_state_path(const AppData* a);
const gchar* __wrap_preview_state_path(const AppData* a) {
    (void)a;
    return NULL;
}

gint __wrap_preview_state_kind(const AppData* a);
gint __wrap_preview_state_kind(const AppData* a) {
    (void)a;
    return 0;
}

/* ---- events ---------------------------------------------------------------- */

static void on_chrome(AppData* a) {
    (void)a;
    g_string_append(events, "[chrome]");
}

static void on_stale(AppData* a) {
    (void)a;
    g_string_append(events, "[stale]");
}

static void on_open_ws(AppData* a) {
    note("open_ws", a->session_open_target);
}

static void on_open_search(AppData* a) {
    note("open_search", a->deep_search_open_target);
}

static void on_save_ws(AppData* a) {
    g_string_append_printf(events, "[save_ws %d]", a->session_save_ws);
}

static void on_selection(ExplorerTree* tree, gpointer data) {
    (void)data;
    ExplorerRow* sel = explorer_tree_get_selected(tree);
    g_string_append_printf(events, "[selection %s]", sel != NULL ? sel->name : "-");
}

static void on_toggled(ExplorerTree* tree, ExplorerRow* row, gboolean expanded, gpointer data) {
    (void)tree;
    g_string_append_printf(events, "[toggled %s %d", row->name, expanded);
    if (((AppData*)data)->sidebar_view == SIDEBAR_VIEW_BOOKMARKS) {
        g_string_append_printf(events, " -> %d", CALL(bookmarks_handle_row_toggled)(data, row, expanded));
    }
    g_string_append(events, "]");
}

/* ---- the files --------------------------------------------------------------- */

static gchar* at(const gchar* rel) {
    return g_build_filename(home, rel, NULL);
}

static void write_file(const gchar* path, const gchar* text) {
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(path, text, -1, NULL);
    g_free(dir);
}

static gchar* config_file(const gchar* name) {
    gchar* dir = app_config_dir();
    gchar* p = g_build_filename(dir, name, NULL);
    g_free(dir);
    return p;
}

static const gchar* const SESSIONS[] = {"0123abcd", "0a0b0c0d", "deadbeef"};
static const gchar* const SEARCHES[] = {"deadbeef", "00ff00ff", "c0ffee00"};

/* The saved workspaces and searches the targets name: there again */
static void make_saved(void) {
    for (guint i = 0; i < G_N_ELEMENTS(SESSIONS); i++) {
        gchar* p = session_snapshot_path(SESSIONS[i]);
        if (p != NULL) write_file(p, "x");
        g_free(p);
        p = deep_search_store_path(SEARCHES[i]);
        if (p != NULL) write_file(p, "x");
        g_free(p);
    }
}

static void dump_saved(GString* s) {
    g_string_append(s, "\nsaved:");
    for (guint i = 0; i < G_N_ELEMENTS(SESSIONS); i++) {
        gchar* p = session_snapshot_path(SESSIONS[i]);
        g_string_append_printf(s, " %d", p != NULL && g_file_test(p, G_FILE_TEST_EXISTS));
        g_free(p);
        p = deep_search_store_path(SEARCHES[i]);
        g_string_append_printf(s, " %d", p != NULL && g_file_test(p, G_FILE_TEST_EXISTS));
        g_free(p);
    }
}

/* Targets: folders and files there or not, web pages, other URIs, saved
 * workspaces and searches */
static const gchar* const TARGETS[] = {
    "w", "w/a", "w/f.txt", "w/gone", "w/a/sub", "https://example.org/x", "http://h/p?q=1&r=<2>", "zzz://host/x",
    "lookinfiles-session://0123abcd", "lookinfiles-session://deadbeef", "lookinfiles-search://deadbeef",
    "lookinfiles-search://00ff00ff", "lookinfiles-session://zz", "",
};

/* A target as stored: paths under HOME */
static gchar* some_target(void) {
    const gchar* t = GTK_SIDE_SOME(TARGETS);
    if (t[0] == '\0' || strstr(t, "://") != NULL) return g_strdup(t);
    return at(t);
}

static const gchar* const NAMES[] = {"Work", "play", "Été", "a & <b>", "", "zeta", "Alpha", "work", "\"q\"", "x/y"};
static const gchar* const ICONS[] = {"folder", "starred", "notebook", "nope", ""};

static gchar* escaped(const gchar* text) {
    return g_markup_escape_text(text, -1);
}

static void xml_children(GString* s, gint depth) {
    gint n = gtk_side_pick(4);
    for (gint i = 0; i < n; i++) {
        gboolean folder = depth < 3 && gtk_side_pick(3) == 0;
        gchar* name = gtk_side_pick(6) == 0 ? NULL : escaped(GTK_SIDE_SOME(NAMES));
        if (folder) {
            g_string_append(s, "<folder");
            if (name != NULL) g_string_append_printf(s, " name=\"%s\"", name);
            if (gtk_side_pick(3)) g_string_append_printf(s, " icon=\"%s\"", GTK_SIDE_SOME(ICONS));
            if (gtk_side_pick(3)) g_string_append_printf(s, " expanded=\"%s\"", gtk_side_pick(2) ? "true" : "yes");
            g_string_append(s, ">");
            xml_children(s, depth + 1);
            g_string_append(s, "</folder>\n");
        } else {
            gchar* t = some_target();
            gchar* te = escaped(t);
            g_string_append(s, "<bookmark");
            if (name != NULL) g_string_append_printf(s, " name=\"%s\"", name);
            if (gtk_side_pick(8)) g_string_append_printf(s, " target=\"%s\"", te);
            g_string_append(s, "/>\n");
            g_free(te);
            g_free(t);
        }
        g_free(name);
    }
}

/* The bookmarks file written then read again */
static void reload_file(GString* r) {
    gchar* xml = config_file("bookmarks.xml");
    gchar* legacy = config_file("bookmarks");
    g_unlink(xml);
    g_unlink(legacy);
    gint k = gtk_side_pick(6);
    g_string_append_printf(r, " file %d", k);
    if (k <= 2) {
        GString* s = g_string_new("<?xml version=\"1.0\"?>\n<bookmarks version=\"2\">\n");
        xml_children(s, 0);
        if (k == 2) g_string_append(s, "<folder name=\"broken\"><bookmark target=\"/x\"></folder>");
        g_string_append(s, "</bookmarks>\n");
        write_file(xml, s->str);
        g_string_free(s, TRUE);
    } else if (k == 3) {
        GString* s = g_string_new(NULL);
        gint n = gtk_side_pick(5);
        for (gint i = 0; i < n; i++) {
            if (gtk_side_pick(3) == 0) {
                g_string_append_printf(s, "BM::%s\n", GTK_SIDE_SOME(NAMES));
            } else {
                gchar* t = some_target();
                g_string_append_printf(s, "  %s \n\n", t);
                g_free(t);
            }
        }
        write_file(legacy, s->str);
        g_string_free(s, TRUE);
    } else if (k == 4) {
        write_file(xml, "");
    }
    g_free(xml);
    g_free(legacy);
    CALL(bookmarks_free)(app);
    g_string_append_printf(r, " loaded %d", CALL(bookmarks_loaded)(app));
    CALL(bookmarks_init)(app);
    g_string_append_printf(r, " loaded %d", CALL(bookmarks_loaded)(app));
    CALL(bookmarks_refresh)(app);
    make_saved();
}

/* ---- the state ----------------------------------------------------------- */

static void dump_rows(ExplorerRow* row, gint depth, GString* s) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        gchar* p = masked(c->path);
        gchar* b = masked(c->badge);
        g_string_append_printf(s, "\n%*s%s '%s' '%s' %s [%s] %s %s id %u%s", depth * 2, "", c->type, c->name, c->label,
                               p, b, c->glyph != NULL ? c->glyph : "-", c->icon_name != NULL ? c->icon_name : "-",
                               c->bm_id, explorer_tree_is_expanded(app->tree, c) ? " +" : "");
        g_free(p);
        g_free(b);
        dump_rows(c, depth + 1, s);
    }
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    gchar* b = masked(app->base_dir);
    ExplorerRow* sel = tree_nav_selected(app);
    gchar* sp = masked(sel != NULL ? sel->path : NULL);
    g_string_append_printf(s, "base %s view %d prefix %d scan %d any %d selected %s '%s' id %u", b, app->sidebar_view,
                           app->nav_prefix, app->dir_scan_pending, CALL(bookmarks_any_expanded)(app), sel != NULL ? sel->name : "-", sp,
                           sel != NULL ? sel->bm_id : 0);
    g_free(b);
    g_free(sp);
    guint def = 99;
    gchar** names = CALL(bookmarks_folder_names)(app, &def);
    g_string_append_printf(s, "\nfolders %u:", def);
    for (gint i = 0; names != NULL && names[i] != NULL; i++) g_string_append_printf(s, " '%s'", names[i]);
    g_strfreev(names);
    dump_rows(explorer_tree_get_root(app->tree), 0, s);
    return g_string_free(s, FALSE);
}

static void dump_file(GString* s) {
    gchar* xml = config_file("bookmarks.xml");
    gchar* text = NULL;
    if (!g_file_get_contents(xml, &text, NULL, NULL)) text = g_strdup("(none)");
    gchar* m = masked(text);
    g_string_append_printf(s, "\nfile:\n%s", m);
    g_free(m);
    g_free(text);
    g_free(xml);
}

/* ---- the dialogs and the menu -------------------------------------------- */

static GtkWidget* find_dialog(void) {
    GtkWidget* stack[256];
    gint n = 0;
    stack[n++] = gtk_window_get_child(GTK_WINDOW(win));
    GtkWidget* found = NULL;
    while (n > 0) {
        GtkWidget* w = stack[--n];
        if (w == NULL) continue;
        if (APP_IS_DIALOG(w) && gtk_widget_get_visible(w)) found = w;
        for (GtkWidget* c = gtk_widget_get_last_child(w); c != NULL && n < 256; c = gtk_widget_get_prev_sibling(c)) {
            stack[n++] = c;
        }
    }
    return found;
}

static const gchar* const TYPED[] = {"", " ", "New", "Été & co", "~/w/a", "~/w/b", "w/a", "/nowhere", "https://x.org",
                                     "zzz://q", "~"};

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gchar* dump = widget_dump(dialog);
    /* The drop-down's popover takes its width (and its list's pan gesture
     * its state) at the first allocation, which may come before or after
     * this look: not compared */
    static GRegex* width;
    static GRegex* pan;
    if (width == NULL) width = g_regex_new(" request [0-9]+x-1(?= ctl:GtkEvent)", 0, 0, NULL);
    if (pan == NULL) pan = g_regex_new("(?<=ctl:GtkGesturePan/)[0-9]", 0, 0, NULL);
    gchar* plain = g_regex_replace_literal(width, dump, -1, 0, "", 0, NULL);
    g_free(dump);
    dump = g_regex_replace_literal(pan, plain, -1, 0, "", 0, NULL);
    g_free(plain);
    gchar* m = masked(dump);
    g_string_append_printf(events, "\n[dialog\n%s]", m);
    g_free(m);
    g_free(dump);
    gint ne = widget_dump_count(dialog, GTK_TYPE_ENTRY);
    for (gint i = 0; i < ne; i++) {
        GtkWidget* e = widget_dump_nth(dialog, GTK_TYPE_ENTRY, i);
        if (gtk_side_pick(3) != 0) continue;
        const gchar* t = GTK_SIDE_SOME(TYPED);
        g_string_append_printf(events, "\ntyped %d '%s'", i, t);
        gtk_editable_set_text(GTK_EDITABLE(e), t);
    }
    GtkWidget* grid = widget_dump_nth(dialog, GTK_TYPE_GRID, 0); /* the icon picker */
    gint nt = grid != NULL ? widget_dump_count(grid, GTK_TYPE_TOGGLE_BUTTON) : 0;
    if (nt > 0 && gtk_side_pick(2) == 0) {
        gint k = gtk_side_pick(nt);
        g_string_append_printf(events, "\nicon %d", k);
        gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(widget_dump_nth(grid, GTK_TYPE_TOGGLE_BUTTON, k)), TRUE);
    }
    GtkWidget* dd = widget_dump_nth(dialog, GTK_TYPE_DROP_DOWN, 0);
    if (dd != NULL && gtk_side_pick(2) == 0) {
        guint n = g_list_model_get_n_items(gtk_drop_down_get_model(GTK_DROP_DOWN(dd)));
        if (n > 0) {
            guint k = (guint)gtk_side_pick((gint)n);
            g_string_append_printf(events, "\nfolder %u", k);
            gtk_drop_down_set_selected(GTK_DROP_DOWN(dd), k);
        }
    }
    tries++;
    gint a = tries > 3 ? 1 : answer;
    g_string_append_printf(events, "\nanswer %d", a);
    if (a == 0) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
    else if (a == 1) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    else if (a == 3) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_REJECT);
    else app_dialog_dismiss_top(GTK_WINDOW(win));
    return G_SOURCE_CONTINUE;
}

static GtkWidget* find_popover(void) {
    GtkWidget* found = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(app->tree_view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) found = c;
    }
    return found;
}

static GtkGesture* menu_gesture(void) {
    GListModel* list = gtk_widget_observe_controllers(app->tree_view);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY) {
            found = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* The context menu at a point of the tree, an entry clicked or the menu
 * closed */
static void context_menu(GString* r) {
    GtkGesture* g = menu_gesture();
    if (g == NULL) {
        g_string_append(r, " no menu");
        return;
    }
    gdouble y = gtk_side_pick(4) == 0 ? 2000 : 5 + 24 * gtk_side_pick(10);
    g_string_append_printf(r, " menu at %d", (gint)y);
    g_signal_emit_by_name(g, "pressed", 1, 30.0, y);
    gtk_side_wait(win, 30);
    GtkWidget* pop = find_popover();
    if (pop == NULL) {
        g_string_append(r, " no popover");
        return;
    }
    gchar* dump = widget_dump(pop);
    g_string_append_printf(r, "\n[menu\n%s]", dump);
    g_free(dump);
    gint nb = widget_dump_count(pop, GTK_TYPE_BUTTON);
    gint k = gtk_side_pick(nb + 1);
    if (k < nb && gtk_widget_get_sensitive(widget_dump_nth(pop, GTK_TYPE_BUTTON, k))) {
        g_string_append_printf(r, " clicked %d", k);
        g_signal_emit_by_name(widget_dump_nth(pop, GTK_TYPE_BUTTON, k), "clicked");
    } else {
        g_string_append(r, " closed");
        gtk_popover_popdown(GTK_POPOVER(pop));
    }
}

/* ---- the run ------------------------------------------------------------- */

static ExplorerRow* some_row(void) {
    GPtrArray* rows = g_ptr_array_new();
    GPtrArray* todo = g_ptr_array_new();
    g_ptr_array_add(todo, explorer_tree_get_root(app->tree));
    while (todo->len > 0) {
        ExplorerRow* r = g_ptr_array_steal_index(todo, todo->len - 1);
        for (guint i = 0; i < explorer_row_n_children(r); i++) {
            ExplorerRow* c = explorer_row_child(r, i);
            g_ptr_array_add(rows, c);
            if (explorer_tree_is_expanded(app->tree, c)) g_ptr_array_add(todo, c);
        }
    }
    ExplorerRow* row = rows->len > 0 ? g_ptr_array_index(rows, gtk_side_pick((gint)rows->len)) : NULL;
    g_ptr_array_unref(rows);
    g_ptr_array_unref(todo);
    return row;
}

static void select_some(GString* r) {
    if (gtk_side_pick(6) == 0) {
        g_string_append(r, " unselect");
        explorer_tree_unselect_all(app->tree);
        return;
    }
    ExplorerRow* row = some_row();
    g_string_append_printf(r, " select %s", row != NULL ? row->name : "-");
    if (row != NULL) select_row(app, row);
}

/* Back to the bookmarks view (an activation may have left it) */
static void bookmarks_view(void) {
    if (app->sidebar_view != SIDEBAR_VIEW_BOOKMARKS) {
        explorer_set_view(app, SIDEBAR_VIEW_BOOKMARKS);
        CALL(bookmarks_refresh)(app);
    }
}

static const guint KEYS[] = {GDK_KEY_a, GDK_KEY_A, GDK_KEY_r, GDK_KEY_F2, GDK_KEY_d, GDK_KEY_D, GDK_KEY_Delete,
                             GDK_KEY_KP_Delete, GDK_KEY_J, GDK_KEY_K, GDK_KEY_j, GDK_KEY_o, GDK_KEY_Return};
static const GdkModifierType MODS[] = {0, 0, 0, GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_SHIFT_MASK};

static void step(GString* r, gint what) {
    switch (what) {
    case 0: reload_file(r); break;
    case 1: CALL(bookmarks_add)(app); break;
    case 2: CALL(bookmarks_new_folder)(app); break;
    case 3: CALL(bookmarks_edit_selected)(app); break;
    case 4: CALL(bookmarks_delete_selected)(app); break;
    case 5: CALL(bookmarks_move_selected)(app, gtk_side_pick(2) ? 1 : -1); break;
    case 6: CALL(bookmarks_toggle_sort)(app); break;
    case 7: CALL(bookmarks_toggle_collapse_expand)(app); break;
    case 8: CALL(bookmarks_activate_selected)(app); break;
    case 9: {
        guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
        /* Ctrl on the letters it changes: one time in two */
        gboolean ctrl_letter = key == GDK_KEY_a || key == GDK_KEY_A || key == GDK_KEY_d || key == GDK_KEY_D ||
                               key == GDK_KEY_J || key == GDK_KEY_K;
        GdkModifierType mods = ctrl_letter && gtk_side_pick(2) ? GDK_CONTROL_MASK : MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
        app->nav_prefix = gtk_side_pick(3);
        g_string_append_printf(r, " key %s %u", gdk_keyval_name(key), mods);
        g_string_append_printf(r, " -> %d", CALL(bookmarks_handle_key)(app, key, mods));
        break;
    }
    case 10: { /* Ctrl+D from another view */
        gint view = gtk_side_pick(3) == 0 ? SIDEBAR_VIEW_NOTES : SIDEBAR_VIEW_FILES;
        gchar* d = at(gtk_side_pick(2) ? "w" : "w/a");
        g_string_append_printf(r, " from view %d", view);
        explorer_set_view(app, view);
        if (view == SIDEBAR_VIEW_FILES) {
            reload_directory(app, d);
            gtk_side_settle_for(win, 1500);
            select_some(r);
        }
        g_free(d);
        CALL(bookmarks_add_from_context)(app);
        gtk_side_settle_for(win, 1500);
        bookmarks_view();
        break;
    }
    case 11: {
        gchar* t = some_target();
        app->bookmark_add_target = t[0] != '\0' || gtk_side_pick(2) ? t : NULL;
        if (app->bookmark_add_target == NULL) g_free(t);
        gint k = gtk_side_pick(3); /* no name, an empty one or some name */
        app->bookmark_add_name = k == 0 ? NULL : g_strdup(k == 1 ? "" : GTK_SIDE_SOME(NAMES));
        gchar* m = masked(app->bookmark_add_target);
        g_string_append_printf(r, " request '%s' '%s'", m, app->bookmark_add_name ? app->bookmark_add_name : "(null)");
        g_free(m);
        CALL(bookmarks_add_requested)(app);
        g_string_append_printf(r, " left %d", app->bookmark_add_target == NULL && app->bookmark_add_name == NULL);
        break;
    }
    case 12: { /* a saved workspace or search added, from this view or another */
        gboolean other = gtk_side_pick(2);
        if (other) explorer_set_view(app, SIDEBAR_VIEW_NOTES);
        const gchar* name = GTK_SIDE_SOME(NAMES);
        const gchar* target = gtk_side_pick(2) ? "lookinfiles-session://0a0b0c0d" : "lookinfiles-search://c0ffee00";
        if (gtk_side_pick(2)) {
            g_string_append_printf(r, " session %d '%s'", other, name);
            CALL(bookmarks_add_session)(app, name, target);
        } else {
            guint def = 99;
            gchar** names = CALL(bookmarks_folder_names)(app, &def);
            guint n = names != NULL ? g_strv_length(names) : 0;
            g_strfreev(names);
            guint idx = gtk_side_pick(2) ? def : (guint)gtk_side_pick((gint)n + 2);
            g_string_append_printf(r, " fixed %d '%s' default %u at %u", other, name, def, idx);
            CALL(bookmarks_add_fixed_at)(app, name, target, idx);
        }
        bookmarks_view();
        break;
    }
    case 13: { /* a row expanded or collapsed */
        ExplorerRow* row = some_row();
        g_string_append_printf(r, " toggle %s", row != NULL ? row->name : "-");
        if (row != NULL) explorer_tree_toggle_expanded(app->tree, row);
        break;
    }
    case 14:
        CALL(bookmarks_reexpand)(app);
        break;
    case 15:
        context_menu(r);
        break;
    case 16:
        app->dir_scan_pending = gtk_side_pick(2);
        CALL(bookmarks_refresh)(app);
        break;
    case 22: /* more saved workspaces and edits */
    case 23:
        step(r, 12);
        break;
    case 24:
    case 25:
        step(r, 3);
        break;
    default:
        select_some(r);
        break;
    }
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    events = g_string_new(NULL);
    static const gchar* const DIRS[] = {"w/a/sub", "w/b"};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* d = at(DIRS[i]);
        g_mkdir_with_parents(d, 0700);
        g_free(d);
    }
    gchar* f = at("w/f.txt");
    write_file(f, "text");
    g_free(f);
    make_saved();
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->num_workspaces = 2;
    app->current_ws = 1;
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    app->selection_changed_id = g_signal_connect(app->tree, "selection-changed", G_CALLBACK(on_selection), NULL);
    g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_toggled), app);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    app->preview_stack = gtk_stack_new();
    gtk_stack_add_named(GTK_STACK(app->preview_stack), app->text_view, "text");
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->preview_stack, gtk_label_new("Preview"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
    gtk_box_append(GTK_BOX(app->left_vbox), scroll);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->left_vbox);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 700, 500);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    app_events_subscribe(app, APP_EVENT_OPEN_WORKSPACE_BOOKMARK, on_open_ws);
    app_events_subscribe(app, APP_EVENT_OPEN_SEARCH_BOOKMARK, on_open_search);
    app_events_subscribe(app, APP_EVENT_SAVE_WORKSPACE_BOOKMARK, on_save_ws);
    app->base_dir = at("w");
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    gtk_side_set_state(state, NULL);
    CALL(bookmarks_attach_context_menu)(app);
    CALL(bookmarks_init)(app);
    CALL(bookmarks_refresh)(app);
    gtk_side_settle_for(win, 1500);
    gchar* s = state(NULL);
    mask_log();
    gtk_side_record("init", s);
    g_free(s);
    guint drive_id = g_timeout_add(10, drive, NULL);
    for (guint round = 0; round < rounds; round++) {
        gint steps = 3 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            GString* r = g_string_new(NULL);
            g_string_truncate(events, 0);
            browser = gtk_side_pick(2);
            answer = gtk_side_pick(2) == 0 ? 0 : gtk_side_pick(4);
            tries = 0;
            gint what = gtk_side_pick(round == 0 && i == 0 ? 1 : 26); /* 17 to 21: a row selected */
            g_string_append_printf(r, "round %u step %d:", round, what);
            step(r, what);
            gtk_side_settle_for(win, 1500);
            bookmarks_view();
            gtk_side_settle_for(win, 1500);
            s = state(NULL);
            g_string_append_printf(r, "\nevents %s\n%s", events->str, s);
            dump_file(r);
            dump_saved(r);
            g_free(s);
            mask_log();
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
    }
    g_source_remove(drive_id);
    CALL(bookmarks_free)(app);
    gtk_window_destroy(GTK_WINDOW(win));
    gtk_side_wait(NULL, 0);
}

int main(int argc, char** argv) {
    /* Each side its own HOME, data and configuration (both sides run at
     * once), emptied at its start */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "bookmarks", run);
}

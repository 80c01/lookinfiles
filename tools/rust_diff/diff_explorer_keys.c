/* Differential test of explorer_keys (tools/rust_difftest.sh
 * src/explorer/explorer_keys.c), on the frame of gtk_side.h.
 * explorer_row, explorer_tree, tree_nav, nav_keys, file_list, file_moves,
 * bookmarks, notes, remote, image_preview, focus_route, panels,
 * disk_usage_tab and the dialogs are Rust on both sides.
 *
 * One application with an explorer tree in a window (dialogs on its
 * overlay; a notebook of three pages and a help panel beside it). Each
 * round: a folder of files (text, a picture, a video, folders, hidden
 * ones) shown, the editor's mode (Notepad, Vim, Emacs), the preview's
 * file (none, one of the folder's, the selected row's), its kind (text,
 * image, video, audio, HTML, binary) and raw or not, a seek of the video
 * taken or not, the help shown or not, a move to undo or none. Random
 * steps: a key pressed (the view's, navigation, prefixes, zoom, Enter,
 * Space, letters, F2, Delete, Escape...) with modifiers or not, now and
 * then just after the game mode's unlock; the view changed (files,
 * bookmarks, notes, machines); a row selected. Compared after each step:
 * the key taken or not, the rows (expanded), the selection, the folder
 * shown, the hidden files and the sort, the view, the pending prefix and
 * C-l's step, the scroll, the notebook's page, the help, the fullscreen,
 * the events, the calls of the C callees (replaced, -Wl,--wrap) and the
 * dialogs seen (cancelled), the notices; HOME and the configuration
 * folders masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h), with EXTRA_LDFLAGS="-Wl,--wrap=show_search
 * -Wl,--wrap=do_search -Wl,--wrap=preview_state_set_raw -Wl,--wrap=video_preview_toggle_play
 * -Wl,--wrap=audio_preview_toggle_play -Wl,--wrap=toggle_help_panel -Wl,--wrap=video_preview_seek_key
 * -Wl,--wrap=editor_open_dedicated -Wl,--wrap=editor_open_file -Wl,--wrap=video_tab_open
 * -Wl,--wrap=deep_search_tab_show -Wl,--wrap=preview_state_path -Wl,--wrap=preview_state_kind
 * -Wl,--wrap=preview_state_name -Wl,--wrap=preview_state_raw -Wl,--wrap=preview_state_slides
 * -Wl,--wrap=preview_state_zoom -Wl,--wrap=preview_state_set_zoom -Wl,--wrap=search_clear_explorer
 * -Wl,--wrap=search_forget_viewer_match -Wl,--wrap=audio_preview_stop -Wl,--wrap=video_preview_stop
 * -Wl,--wrap=preview_state_set_file -Wl,--wrap=gtk_window_fullscreen -Wl,--wrap=gtk_window_unfullscreen
 * -Wl,--wrap=gtk_window_is_fullscreen -Wl,--wrap=terminal_open -Wl,--wrap=terminal_open_remote" */
#include "explorer/explorer_keys.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "core/file_types.h"
#include "explorer/bookmarks.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/file_moves.h"
#include "explorer/remote.h"
#include "explorer/nav_keys.h"
#include "explorer/tree_nav.h"
#include "notes/notes.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <utime.h>

gboolean c_on_tree_key_press(GtkEventControllerKey* controller, guint keyval, guint keycode, GdkModifierType state,
                             gpointer data);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static GString* calls;
static gchar* home;
static gchar* work; /* the folder of files */
static gchar* preview_path;
static gchar* preview_name;
static gint preview_kind;
static gboolean preview_raw;
static gboolean preview_slides;
static gdouble preview_zoom = 1.0;
static gboolean seek;
static gboolean fullscreen;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(text);
    g_string_replace(s, g_getenv("XDG_CONFIG_HOME"), "$CONFIG", 0); /* the notes */
    g_string_replace(s, g_getenv("XDG_DATA_HOME"), "$DATA", 0);
    g_string_replace(s, home, "~", 0);
    return g_string_free(s, FALSE);
}

static void note(const gchar* what, const gchar* path) {
    gchar* p = masked(path);
    g_string_append_printf(calls, "[%s %s]", what, p);
    g_free(p);
}

/* ---- the C callees, replaced --------------------------------------------- */

void __wrap_show_search(AppData* a, gboolean from_viewer, gboolean backward);
void __wrap_show_search(AppData* a, gboolean from_viewer, gboolean backward) {
    (void)a;
    g_string_append_printf(calls, "[search bar %d %d]", from_viewer, backward);
}

void __wrap_do_search(AppData* a, gint direction);
void __wrap_do_search(AppData* a, gint direction) {
    (void)a;
    g_string_append_printf(calls, "[search %d]", direction);
}

void __wrap_preview_state_set_raw(AppData* a, gboolean raw);
void __wrap_preview_state_set_raw(AppData* a, gboolean raw) {
    (void)a;
    g_string_append_printf(calls, "[raw %d]", raw);
    preview_raw = raw;
}

void __wrap_video_preview_toggle_play(AppData* a);
void __wrap_video_preview_toggle_play(AppData* a) {
    (void)a;
    g_string_append(calls, "[video play]");
}

void __wrap_audio_preview_toggle_play(AppData* a);
void __wrap_audio_preview_toggle_play(AppData* a) {
    (void)a;
    g_string_append(calls, "[audio play]");
}

void __wrap_toggle_help_panel(AppData* a);
void __wrap_toggle_help_panel(AppData* a) {
    g_string_append(calls, "[help]");
    gtk_widget_set_visible(a->help_window, !gtk_widget_get_visible(a->help_window));
}

gboolean __wrap_video_preview_seek_key(AppData* a, guint keyval, GdkModifierType state);
gboolean __wrap_video_preview_seek_key(AppData* a, guint keyval, GdkModifierType state) {
    (void)a;
    gboolean taken = seek && (keyval == GDK_KEY_Left || keyval == GDK_KEY_Right);
    g_string_append_printf(calls, "[seek %u %u -> %d]", keyval, state, taken);
    return taken;
}

EditorTab* __wrap_editor_open_dedicated(AppData* a, const gchar* name, const gchar* full, GtkWidget* keep_focus);
EditorTab* __wrap_editor_open_dedicated(AppData* a, const gchar* name, const gchar* full, GtkWidget* keep_focus) {
    g_string_append_printf(calls, "[side %s %s]", name,
                           keep_focus == NULL ? "focus" : keep_focus == a->tree_view ? "tree" : "other");
    note("side path", full);
    return NULL;
}

void __wrap_editor_open_file(AppData* a, const gchar* name, const gchar* full);
void __wrap_editor_open_file(AppData* a, const gchar* name, const gchar* full) {
    (void)a;
    g_string_append_printf(calls, "[editor %s]", name);
    note("editor path", full);
}

void __wrap_video_tab_open(AppData* a, const gchar* name, const gchar* path);
void __wrap_video_tab_open(AppData* a, const gchar* name, const gchar* path) {
    (void)a;
    g_string_append_printf(calls, "[video tab %s]", name);
    note("video path", path);
}

void __wrap_deep_search_tab_show(AppData* a, const gchar* path);
void __wrap_deep_search_tab_show(AppData* a, const gchar* path) {
    (void)a;
    note("deep search", path);
}

void __wrap_terminal_open(AppData* a, gboolean new_row, const gchar* cwd);
void __wrap_terminal_open(AppData* a, gboolean new_row, const gchar* cwd) {
    (void)a;
    g_string_append_printf(calls, "[terminal %d]", new_row);
    note("terminal cwd", cwd);
}

void __wrap_terminal_open_remote(AppData* a, const gchar* machine_id);
void __wrap_terminal_open_remote(AppData* a, const gchar* machine_id) {
    (void)a;
    g_string_append_printf(calls, "[ssh terminal %s]", machine_id);
}

const gchar* __wrap_preview_state_path(const AppData* a);
const gchar* __wrap_preview_state_path(const AppData* a) {
    (void)a;
    return preview_path;
}

const gchar* __wrap_preview_state_name(const AppData* a);
const gchar* __wrap_preview_state_name(const AppData* a) {
    (void)a;
    return preview_name;
}

gint __wrap_preview_state_kind(const AppData* a);
gint __wrap_preview_state_kind(const AppData* a) {
    (void)a;
    return preview_kind;
}

gboolean __wrap_preview_state_raw(const AppData* a);
gboolean __wrap_preview_state_raw(const AppData* a) {
    (void)a;
    return preview_raw;
}

gboolean __wrap_preview_state_slides(const AppData* a);
gboolean __wrap_preview_state_slides(const AppData* a) {
    (void)a;
    return preview_slides;
}

gdouble __wrap_preview_state_zoom(const AppData* a);
gdouble __wrap_preview_state_zoom(const AppData* a) {
    (void)a;
    return preview_zoom;
}

void __wrap_preview_state_set_zoom(AppData* a, gdouble zoom);
void __wrap_preview_state_set_zoom(AppData* a, gdouble zoom) {
    (void)a;
    g_string_append_printf(calls, "[zoom %.4f]", zoom);
    preview_zoom = zoom;
}

void __wrap_search_clear_explorer(AppData* a);
void __wrap_search_clear_explorer(AppData* a) {
    (void)a;
}

void __wrap_search_forget_viewer_match(AppData* a);
void __wrap_search_forget_viewer_match(AppData* a) {
    (void)a;
}

void __wrap_audio_preview_stop(AppData* a);
void __wrap_audio_preview_stop(AppData* a) {
    (void)a;
}

void __wrap_video_preview_stop(AppData* a);
void __wrap_video_preview_stop(AppData* a) {
    (void)a;
}

void __wrap_preview_state_set_file(AppData* a, const gchar* path, const gchar* name);
void __wrap_preview_state_set_file(AppData* a, const gchar* path, const gchar* name) {
    (void)a;
    (void)path;
    (void)name;
}

/* The fullscreen as a flag: the X server's answer comes late */
void __wrap_gtk_window_fullscreen(GtkWindow* w);
void __wrap_gtk_window_fullscreen(GtkWindow* w) {
    g_string_append_printf(calls, "[fullscreen %d]", w == GTK_WINDOW(win));
    fullscreen = TRUE;
}

void __wrap_gtk_window_unfullscreen(GtkWindow* w);
void __wrap_gtk_window_unfullscreen(GtkWindow* w) {
    g_string_append_printf(calls, "[unfullscreen %d]", w == GTK_WINDOW(win));
    fullscreen = FALSE;
}

gboolean __wrap_gtk_window_is_fullscreen(GtkWindow* w);
gboolean __wrap_gtk_window_is_fullscreen(GtkWindow* w) {
    (void)w;
    return fullscreen;
}

/* ---- the state ----------------------------------------------------------- */

static void on_event(AppData* a, const gchar* name) {
    (void)a;
    g_string_append_printf(calls, "[%s]", name);
}
static void on_status(AppData* a) {
    const gchar* text = app_notice_get(a, NULL, NULL);
    gchar* t = masked(text);
    g_string_append_printf(calls, "[notice %s]", t);
    g_free(t);
}
static void on_chrome(AppData* a) { on_event(a, "chrome"); }
static void on_layout(AppData* a) { on_event(a, "layout"); }
static void on_stale(AppData* a) { on_event(a, "stale"); }
static void on_next(AppData* a) { on_event(a, "next panel"); }
static void on_prev(AppData* a) { on_event(a, "prev panel"); }
static void on_close(AppData* a) { on_event(a, "close tab"); }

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

static GtkAdjustment* vadjustment(void) {
    GtkWidget* scroll = gtk_widget_get_ancestor(app->tree_view, GTK_TYPE_SCROLLED_WINDOW);
    return gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(scroll));
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    gchar* b = masked(app->base_dir);
    ExplorerRow* sel = tree_nav_selected(app);
    gchar* sp = masked(sel != NULL ? sel->path : NULL);
    g_string_append_printf(s,
                           "base %s view %d selected %s %s hidden %d sort %d prefix %d recenter %d unlocked %d "
                           "scroll %.0f page %d help %d fullscreen %d undo %d",
                           b, app->sidebar_view, sel != NULL ? sel->type : "-", sp, app->show_hidden, app->sort_mode,
                           app->nav_prefix, app->nav_recenter_step, app->game_mode_just_unlocked,
                           gtk_adjustment_get_value(vadjustment()),
                           gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)),
                           gtk_widget_get_visible(app->help_window), fullscreen, file_moves_can_undo(app));
    g_free(b);
    g_free(sp);
    dump_rows(explorer_tree_get_root(app->tree), 0, s);
    return g_string_free(s, FALSE);
}

/* ---- the steps ----------------------------------------------------------- */

static const guint KEYS[] = {
    GDK_KEY_space, GDK_KEY_p, GDK_KEY_P, GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_ISO_Enter, GDK_KEY_BackSpace,
    GDK_KEY_Up, GDK_KEY_KP_Up, GDK_KEY_Down, GDK_KEY_Left, GDK_KEY_Right, GDK_KEY_H, GDK_KEY_L, GDK_KEY_h, GDK_KEY_l,
    GDK_KEY_j, GDK_KEY_k, GDK_KEY_question, GDK_KEY_I, GDK_KEY_i, GDK_KEY_o, GDK_KEY_d, GDK_KEY_D, GDK_KEY_Delete,
    GDK_KEY_KP_Delete, GDK_KEY_a, GDK_KEY_A, GDK_KEY_e, GDK_KEY_u, GDK_KEY_U, GDK_KEY_r, GDK_KEY_R, GDK_KEY_F2,
    GDK_KEY_S, GDK_KEY_F, GDK_KEY_f, GDK_KEY_m, GDK_KEY_M, GDK_KEY_Escape, GDK_KEY_g, GDK_KEY_G, GDK_KEY_z,
    GDK_KEY_t, GDK_KEY_x, GDK_KEY_w, GDK_KEY_c, GDK_KEY_b, GDK_KEY_n, GDK_KEY_N, GDK_KEY_slash, GDK_KEY_question,
    GDK_KEY_Home, GDK_KEY_End, GDK_KEY_Page_Down, GDK_KEY_Page_Up, GDK_KEY_Tab, GDK_KEY_ISO_Left_Tab, GDK_KEY_plus,
    GDK_KEY_minus, GDK_KEY_0, GDK_KEY_equal, GDK_KEY_s, GDK_KEY_y, GDK_KEY_q, GDK_KEY_Shift_L, GDK_KEY_Control_L,
    GDK_KEY_F5, GDK_KEY_o, GDK_KEY_t, GDK_KEY_l, GDK_KEY_t,
};

static void press(GString* r) {
    static const GdkModifierType MODS[] = {0, 0, 0, 0, GDK_CONTROL_MASK, GDK_CONTROL_MASK, GDK_ALT_MASK,
                                           GDK_SHIFT_MASK, GDK_CONTROL_MASK | GDK_ALT_MASK};
    guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
    GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
    if (gtk_side_pick(12) == 0) app->game_mode_just_unlocked = TRUE;
    g_string_append_printf(r, " key %s mods %u unlocked %d", gdk_keyval_name(key), mods, app->game_mode_just_unlocked);
    gboolean taken = CALL(on_tree_key_press)(NULL, key, 0, mods, app);
    g_string_append_printf(r, " -> %d", taken);
}

static void select_some(GString* r) {
    GPtrArray* rows = g_ptr_array_new();
    GPtrArray* todo = g_ptr_array_new();
    g_ptr_array_add(todo, explorer_tree_get_root(app->tree));
    while (todo->len > 0) {
        ExplorerRow* row = g_ptr_array_steal_index(todo, todo->len - 1);
        for (guint i = 0; i < explorer_row_n_children(row); i++) {
            ExplorerRow* c = explorer_row_child(row, i);
            g_ptr_array_add(rows, c);
            if (explorer_tree_is_expanded(app->tree, c)) g_ptr_array_add(todo, c);
        }
    }
    g_ptr_array_unref(todo);
    gint k = gtk_side_pick(rows->len + 1);
    if (k < (gint)rows->len) {
        ExplorerRow* row = rows->pdata[k];
        gchar* p = masked(row->path);
        g_string_append_printf(r, " select %s", p);
        g_free(p);
        select_row(app, row);
        /* the preview on it, as when a row is selected */
        if (gtk_side_pick(2) == 0) {
            g_free(preview_path);
            preview_path = g_strdup(row->path);
        }
    } else {
        g_string_append(r, " unselect");
        explorer_tree_unselect_all(app->tree);
    }
    g_ptr_array_unref(rows);
}

/* A view switched to and drawn, as the window's chrome does */
static void show_view(gint view) {
    explorer_set_view(app, view);
    if (view == SIDEBAR_VIEW_BOOKMARKS) bookmarks_refresh(app);
    else if (view == SIDEBAR_VIEW_NOTES) notes_refresh(app);
    else if (view == SIDEBAR_VIEW_REMOTE) remote_refresh(app);
}

static void set_view(GString* r) {
    static const gint VIEWS[] = {SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_NOTES,
                                 SIDEBAR_VIEW_REMOTE};
    gint view = VIEWS[gtk_side_pick(G_N_ELEMENTS(VIEWS))];
    g_string_append_printf(r, " view %d", view);
    show_view(view);
}

/* Times of their own (the sort by date the same on both sides) */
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

static gchar* work_path(const gchar* rel) {
    return rel == NULL ? NULL : g_build_filename(work, rel, NULL);
}

static void round_options(GString* r) {
    static const gchar* const FILES[] = {NULL, "a.txt", "pic.png", "movie.mp4", "sub", "sub/s.txt"};
    static const gint KINDS[] = {FILE_KIND_TEXT, FILE_KIND_IMAGE, FILE_KIND_VIDEO, FILE_KIND_AUDIO,
                                 FILE_KIND_HTML, FILE_KIND_BINARY, FILE_KIND_MARKDOWN, FILE_KIND_PDF};
    static const EditorMode MODES[] = {EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM, EDITOR_MODE_EMACS};
    const gchar* rel = GTK_SIDE_SOME(FILES);
    g_free(preview_path);
    preview_path = work_path(rel);
    g_free(preview_name);
    preview_name = rel != NULL || gtk_side_pick(4) == 0 ? g_strdup(rel != NULL ? rel : "x") : NULL;
    preview_kind = KINDS[gtk_side_pick(G_N_ELEMENTS(KINDS))];
    preview_raw = gtk_side_pick(3) == 0;
    preview_slides = gtk_side_pick(6) == 0;
    preview_zoom = 1.0;
    seek = gtk_side_pick(2);
    app->default_editor_mode = MODES[gtk_side_pick(G_N_ELEMENTS(MODES))];
    app->nav_prefix = 0;
    app->nav_recenter_step = 0;
    gtk_widget_set_visible(app->help_window, gtk_side_pick(3) == 0);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    gchar* p = masked(preview_path);
    g_string_append_printf(r, " preview %s name %s kind %d raw %d slides %d seek %d mode %d help %d", p,
                           preview_name != NULL ? preview_name : "-", preview_kind, preview_raw, preview_slides, seek,
                           app->default_editor_mode, gtk_widget_get_visible(app->help_window));
    g_free(p);
    /* A move to undo, or none */
    gchar* from = work_path("m1.txt");
    gchar* to = work_path("m2.txt");
    g_unlink(to);
    g_file_set_contents(from, "m\n", -1, NULL);
    set_time(from);
    if (gtk_side_pick(2) == 0) {
        g_string_append_printf(r, " moved %d", file_moves_rename(app, from, to, NULL));
    } else if (file_moves_can_undo(app)) {
        g_free(file_moves_undo(app));
    }
    g_free(from);
    g_free(to);
    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    app->show_hidden = gtk_side_pick(2);
    reload_directory(app, work);
}

static void step(GString* r, gint what) {
    switch (what) {
    case 0: set_view(r); break;
    case 1:
    case 2: select_some(r); break;
    default: press(r); break;
    }
}

/* ---- the fixed cases ---------------------------------------------------- */

static ExplorerRow* row_named(ExplorerRow* parent, const gchar* name) {
    for (guint i = 0; i < explorer_row_n_children(parent); i++) {
        ExplorerRow* c = explorer_row_child(parent, i);
        if (g_strcmp0(c->name, name) == 0) return c;
        ExplorerRow* f = row_named(c, name);
        if (f != NULL) return f;
    }
    return NULL;
}

static void fixed_record(const gchar* what) {
    gtk_side_settle_for(win, 1500);
    gchar* s = state(NULL);
    gchar* r = g_strdup_printf("fixed %s\n%s\ncalls %s", what, s, calls->str);
    gtk_side_record("fixed", r);
    g_free(r);
    g_free(s);
    g_string_truncate(calls, 0);
}

static void fixed_select(const gchar* name) {
    ExplorerRow* row = row_named(explorer_tree_get_root(app->tree), name);
    if (row != NULL) select_row(app, row);
    else explorer_tree_unselect_all(app->tree);
}

/* A key in a mode (prefix -1: the one pending kept) */
static void fixed_key(const gchar* what, EditorMode mode, gint prefix, guint key, GdkModifierType mods) {
    app->default_editor_mode = mode;
    if (prefix >= 0) app->nav_prefix = prefix;
    gboolean taken = CALL(on_tree_key_press)(NULL, key, 0, mods, app);
    gchar* w = g_strdup_printf("%s -> %d", what, taken);
    fixed_record(w);
    g_free(w);
}

static void fixed_preview(const gchar* rel, gint kind) {
    g_free(preview_path);
    preview_path = work_path(rel);
    g_free(preview_name);
    preview_name = g_strdup(rel);
    preview_kind = kind;
}

/* Whatever the seed: the keys that need a mode, a prefix, a selection or a
 * preview that random steps rarely bring together */
static void fixed_cases(void) {
    const EditorMode N = EDITOR_MODE_NOTEPAD, V = EDITOR_MODE_VIM, E = EDITOR_MODE_EMACS;
    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    reload_directory(app, work);
    gtk_side_settle_for(win, 1500);
    /* Space: an archive opened, a video played, nothing just after the unlock */
    fixed_select("arch.zip");
    fixed_key("space on an archive", N, 0, GDK_KEY_space, 0);
    fixed_preview("movie.mp4", FILE_KIND_VIDEO);
    fixed_select("movie.mp4");
    fixed_key("space on the video shown", N, 0, GDK_KEY_space, 0);
    seek = TRUE;
    fixed_key("Left, a prefix pending", V, NAV_PREFIX_G, GDK_KEY_Left, 0);
    seek = FALSE;
    fixed_select("sub");
    app->game_mode_just_unlocked = TRUE;
    fixed_key("space after the unlock", N, 0, GDK_KEY_space, 0);
    /* e: the kind of the preview when it shows the row */
    fixed_preview("pic.png", FILE_KIND_TEXT);
    fixed_select("pic.png");
    fixed_key("e on a picture shown as text", N, 0, GDK_KEY_e, 0);
    /* + on a picture after a prefix */
    preview_kind = FILE_KIND_IMAGE;
    fixed_key("+ after z", V, NAV_PREFIX_Z, GDK_KEY_plus, 0);
    fixed_key("+ after Ctrl+W", V, NAV_PREFIX_CTRL_W, GDK_KEY_plus, 0);
    g_free(preview_path);
    preview_path = NULL;
    g_free(preview_name);
    preview_name = NULL;
    /* F: the folder of a file below a folder expanded; Alt+Shift+F nothing */
    fixed_key("Alt+Shift+F", N, 0, GDK_KEY_F, GDK_SHIFT_MASK | GDK_ALT_MASK);
    fixed_select("other");
    fixed_key("space on other", N, 0, GDK_KEY_space, 0);
    fixed_select("o.txt");
    fixed_key("F on other/o.txt", N, 0, GDK_KEY_F, GDK_SHIFT_MASK);
    /* Left: to the parent, then the folder collapsed */
    fixed_select("sub");
    fixed_key("space on sub", N, 0, GDK_KEY_space, 0);
    fixed_select("deep");
    fixed_key("Left on sub/deep", N, 0, GDK_KEY_Left, 0);
    fixed_key("Left on sub expanded", N, 0, GDK_KEY_Left, 0);
    /* Vim: zz, zb; Ctrl+W W and c; t */
    fixed_select("f10.txt");
    fixed_key("z", V, 0, GDK_KEY_z, 0);
    fixed_key("zz", V, -1, GDK_KEY_z, 0);
    fixed_key("z again", V, 0, GDK_KEY_z, 0);
    fixed_key("zb", V, -1, GDK_KEY_b, 0);
    fixed_key("Ctrl+W", V, 0, GDK_KEY_w, GDK_CONTROL_MASK);
    fixed_key("Ctrl+W W", V, -1, GDK_KEY_W, GDK_SHIFT_MASK);
    fixed_key("Ctrl+W again", V, 0, GDK_KEY_w, GDK_CONTROL_MASK);
    fixed_key("Ctrl+W c", V, -1, GDK_KEY_c, 0);
    fixed_select("a.txt");
    fixed_key("t", V, 0, GDK_KEY_t, 0);
    /* Emacs: C-o, C-r, C-l in turns, C-n resets them */
    fixed_key("C-o", E, 0, GDK_KEY_o, GDK_CONTROL_MASK);
    fixed_key("C-r", E, 0, GDK_KEY_r, GDK_CONTROL_MASK);
    fixed_select("f03.txt"); /* mid-list: top, center and bottom differ */
    app->nav_recenter_step = 0;
    fixed_key("C-l", E, 0, GDK_KEY_l, GDK_CONTROL_MASK);
    fixed_key("C-l 2", E, 0, GDK_KEY_l, GDK_CONTROL_MASK);
    fixed_key("C-l 3", E, 0, GDK_KEY_l, GDK_CONTROL_MASK);
    fixed_key("C-l 4", E, 0, GDK_KEY_l, GDK_CONTROL_MASK);
    fixed_key("C-n", E, 0, GDK_KEY_n, GDK_CONTROL_MASK);
    /* The bookmarks view: a folder opened by space, a bookmark by Right */
    show_view(SIDEBAR_VIEW_BOOKMARKS);
    gtk_side_settle_for(win, 1500);
    fixed_select("BF");
    fixed_key("space on a bookmark folder", N, 0, GDK_KEY_space, 0);
    fixed_select("BS");
    fixed_key("Right on a bookmark", N, 0, GDK_KEY_Right, 0);
    /* The notes view: its first row, space, r, F2, Delete */
    show_view(SIDEBAR_VIEW_NOTES);
    gtk_side_settle_for(win, 1500);
    ExplorerRow* root = explorer_tree_get_root(app->tree);
    if (explorer_row_n_children(root) > 0) select_row(app, explorer_row_child(root, 0));
    fixed_key("space in the notes", N, 0, GDK_KEY_space, 0);
    fixed_key("r in the notes", N, 0, GDK_KEY_r, 0);
    fixed_key("R in the notes", N, 0, GDK_KEY_R, GDK_SHIFT_MASK);
    fixed_key("F2 in the notes", N, 0, GDK_KEY_F2, 0);
    fixed_key("Delete in the notes", N, 0, GDK_KEY_Delete, 0);
    /* Back to the files */
    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    app->default_editor_mode = N;
    app->nav_prefix = 0;
    app->nav_recenter_step = 0;
    app->game_mode_just_unlocked = FALSE;
    preview_kind = FILE_KIND_TEXT;
    reload_directory(app, work);
    fixed_record("back");
}

static GtkWidget* window_new(void) {
    app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->num_workspaces = 1; /* the folders' history */
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_tree_row_toggled), app);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    app->preview_stack = gtk_stack_new();
    gtk_stack_add_named(GTK_STACK(app->preview_stack), app->text_view, "text");
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->preview_stack, gtk_label_new("Preview"));
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("two"), gtk_label_new("Two"));
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("three"), gtk_label_new("Three"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    app->help_window = gtk_label_new("help");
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
    gtk_window_set_default_size(GTK_WINDOW(w), 700, 300); /* fewer rows than the folder's: a scroll */
    gtk_window_set_child(GTK_WINDOW(w), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(w));
    app->window = GTK_WINDOW(w);
    return w;
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    work = g_build_filename(home, "w", NULL);
    calls = g_string_new(NULL);
    write_file("a.txt", "text\n");
    write_file("b.md", "# b\n");
    write_file("pic.png", "\x89PNG\r\n\x1a\n");
    write_file("movie.mp4", "\x00\x00\x00\x18" "ftypmp42");
    write_file("song.mp3", "ID3");
    write_file(".hidden.txt", "h\n");
    for (gint i = 0; i < 14; i++) {
        gchar* name = g_strdup_printf("f%02d.txt", i);
        write_file(name, "f\n");
        g_free(name);
    }
    write_file("sub/s.txt", "s\n");
    write_file("sub/deep/d.txt", "d\n");
    write_file("other/o.txt", "o\n");
    gchar* zip = work_path("arch.zip");
    static const gchar EMPTY_ZIP[22] = "PK\x05\x06"; /* an empty archive */
    g_file_set_contents(zip, EMPTY_ZIP, sizeof EMPTY_ZIP, NULL);
    set_time(zip);
    g_free(zip);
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
    static const gchar* const DIRS[] = {"sub/deep", "sub", "other"};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* d = work_path(DIRS[i]);
        set_time(d);
        g_free(d);
    }
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    win = window_new();
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    app_events_subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, on_next);
    app_events_subscribe(app, APP_EVENT_FOCUS_PREV_PANEL, on_prev);
    app_events_subscribe(app, APP_EVENT_CLOSE_TAB, on_close);
    bookmarks_init(app);
    notes_init(app);
    remote_init(app);
    gtk_side_set_state(state, NULL);
    app->base_dir = g_strdup(work);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    reload_directory(app, work);
    gtk_side_settle_for(win, 1500);
    gchar* s = state(NULL);
    gtk_side_record("init", s);
    g_free(s);
    guint drive_id = g_timeout_add(10, drive, NULL);
    fixed_cases();
    for (guint round = 0; round < rounds; round++) {
        GString* r = g_string_new(NULL);
        g_string_truncate(calls, 0);
        g_string_append_printf(r, "round %u:", round);
        round_options(r);
        gtk_side_settle_for(win, 1500);
        s = state(NULL);
        g_string_append_printf(r, "\n%s\ncalls %s", s, calls->str);
        g_free(s);
        gtk_side_record("round", r->str);
        g_string_free(r, TRUE);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            r = g_string_new(NULL);
            g_string_truncate(calls, 0);
            gint what = gtk_side_pick(10);
            g_string_append_printf(r, "round %u step %d:", round, what);
            step(r, what);
            gtk_side_settle_for(win, 1500);
            s = state(NULL);
            g_string_append_printf(r, "\n%s\ncalls %s", s, calls->str);
            g_free(s);
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
    }
    g_source_remove(drive_id);
}

int main(int argc, char** argv) {
    /* Each side its own HOME and configuration (both sides run at once),
     * emptied at its start */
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
    return gtk_side_main(argc, argv, "explorer_keys", run);
}

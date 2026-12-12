/* Unit tests of explorer_keys (rust/lookin/src/explorer/explorer_keys.rs)
 * on a folder of the test in the files view: the navigation keys of the
 * modes (down, into a folder and out, C-l's turns, a prefix and the key
 * after it), the view's keys (hidden files, sort, parent, Ctrl+Enter,
 * history, new file / rename / trash / bookmark dialogs, undo, disk usage
 * and deep search of the selected folder, the dedicated editor, e on a
 * text file only), the preview's (play and a video's seek: the real
 * audio and video players, raw, zoom), help, fullscreen, the key after
 * the game mode's unlock, the other views' keys; the search bar opened,
 * its text and n / N (the real search.h). The C callees are replaced
 * (-Wl,--wrap); the files opened are seen by the editor's open hook.
 * Needs a display: skipped without one. */
#include "explorer/explorer_keys.h"
#include "media/audio.h"
#include "media/video.h"
#include "core/app_events.h"
#include "core/file_types.h"
#include "explorer/bookmarks.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/file_moves.h"
#include "explorer/nav_keys.h"
#include "explorer/tree_nav.h"
#include "search/deep_search_tab.h"
#include "notes/notes.h"
#include "search/search.h"
#include "widgets/dialog.h"
#include "editor/editor.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static GString* calls;
static gchar* root;
static const gchar* preview_path;
static const gchar* preview_name;
static gint preview_kind;
static gboolean preview_raw;
static gboolean fullscreen;

static void note(const gchar* what, const gchar* path) {
    const gchar* rel = path != NULL && g_str_has_prefix(path, root) ? path + strlen(root) : path;
    g_string_append_printf(calls, "[%s %s]", what, rel != NULL ? rel : "-");
}

void __wrap_preview_state_set_raw(AppData* a, gboolean raw);
void __wrap_preview_state_set_raw(AppData* a, gboolean raw) {
    (void)a;
    g_string_append_printf(calls, "[raw %d]", raw);
    preview_raw = raw;
}

void __wrap_toggle_help_panel(AppData* a);
void __wrap_toggle_help_panel(AppData* a) {
    g_string_append(calls, "[help]");
    gtk_widget_set_visible(a->help_window, !gtk_widget_get_visible(a->help_window));
}

/* The editor's open hook (a file without a tab): the file opened, as a
 * page of its own. In the side panel, the focus first given to a decoy:
 * key() then tells whether the editor gave it back to the tree (C-o keeps
 * the focus) or left it ("focus": the editor takes it) */
static GtkWidget* decoy;
static gboolean side_open;
static gboolean on_open(AppData* a, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)a;
    (void)full;
    if (dedicated) {
        g_string_append_printf(calls, "[side %s", name);
        gtk_widget_grab_focus(decoy);
        side_open = TRUE;
    } else {
        g_string_append_printf(calls, "[editor %s]", name);
    }
    return TRUE;
}

void __wrap_terminal_open(AppData* a, gboolean new_row, const gchar* cwd);
void __wrap_terminal_open(AppData* a, gboolean new_row, const gchar* cwd) {
    (void)a;
    (void)new_row;
    note("terminal", cwd);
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
    return FALSE;
}

gdouble __wrap_preview_state_zoom(const AppData* a);
gdouble __wrap_preview_state_zoom(const AppData* a) {
    (void)a;
    return 1.0;
}

void __wrap_preview_state_set_zoom(AppData* a, gdouble zoom);
void __wrap_preview_state_set_zoom(AppData* a, gdouble zoom) {
    (void)a;
    g_string_append_printf(calls, "[zoom %.2f]", zoom);
}

void __wrap_preview_state_set_file(AppData* a, const gchar* path, const gchar* name);
void __wrap_preview_state_set_file(AppData* a, const gchar* path, const gchar* name) {
    (void)a;
    (void)path;
    (void)name;
}

void __wrap_gtk_window_fullscreen(GtkWindow* w);
void __wrap_gtk_window_fullscreen(GtkWindow* w) {
    (void)w;
    g_string_append(calls, "[fullscreen]");
    fullscreen = TRUE;
}

void __wrap_gtk_window_unfullscreen(GtkWindow* w);
void __wrap_gtk_window_unfullscreen(GtkWindow* w) {
    (void)w;
    g_string_append(calls, "[unfullscreen]");
    fullscreen = FALSE;
}

gboolean __wrap_gtk_window_is_fullscreen(GtkWindow* w);
gboolean __wrap_gtk_window_is_fullscreen(GtkWindow* w) {
    (void)w;
    return fullscreen;
}

static AppData* app;
static GtkWidget* win;
static GtkWidget* search_bar; /* the explorer's (search.h, real) */

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void on_status(AppData* a) {
    g_string_append_printf(calls, "[notice %s]", app_notice_get(a, NULL, NULL));
}
static void on_layout(AppData* a) {
    (void)a;
    g_string_append(calls, "[layout]");
}
static void on_stale(AppData* a) {
    (void)a;
    g_string_append(calls, "[stale]");
}
static void on_next(AppData* a) {
    (void)a;
    g_string_append(calls, "[next panel]");
}
static void on_close(AppData* a) {
    (void)a;
    g_string_append(calls, "[close tab]");
}

/* A dialog shown: its title noted, cancelled */
/* The first label in w (its title in a dialog) */
static const gchar* first_label(GtkWidget* w) {
    if (GTK_IS_LABEL(w)) return gtk_label_get_text(GTK_LABEL(w));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        const gchar* t = first_label(c);
        if (t != NULL) return t;
    }
    return NULL;
}

static gboolean answer(gpointer data) {
    (void)data;
    GtkWidget* overlay = gtk_window_get_child(GTK_WINDOW(win));
    for (GtkWidget* c = gtk_widget_get_first_child(overlay); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (APP_IS_DIALOG(c) && gtk_widget_get_visible(c)) {
            g_string_append_printf(calls, "[dialog %s]", first_label(c));
            app_dialog_response(APP_DIALOG(c), APP_RESPONSE_CANCEL);
        }
    }
    return G_SOURCE_CONTINUE;
}

static void write_file(const gchar* rel, const gchar* text) {
    gchar* p = g_build_filename(root, rel, NULL);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(p, text, -1, NULL);
    g_free(dir);
    g_free(p);
}

static void show(const gchar* rel) {
    gchar* dir = g_build_filename(root, rel, NULL);
    reload_directory(app, dir);
    g_free(dir);
    /* The listing done (slow under a loaded machine), then drawn */
    for (gint i = 0; i < 100 && (app->dir_cancellable != NULL || app->dir_scan_pending); i++) spin(50);
    spin(80);
}

static void setup(void) {
    if (app == NULL) {
        calls = g_string_new(NULL);
        app = g_new0(AppData, 1);
        app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
        app->num_workspaces = 1;
        app->tree = explorer_tree_new();
        app->tree_view = explorer_tree_get_widget(app->tree);
        g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_tree_row_toggled), app);
        app->text_view = gtk_text_view_new();
        app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("p"), gtk_label_new("Preview"));
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("2"), gtk_label_new("Two"));
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        app->help_window = gtk_label_new("help");
        gtk_box_append(GTK_BOX(app->viewer_box), app->help_window);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_widget_set_size_request(scroll, 300, -1);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
        gtk_widget_set_vexpand(scroll, TRUE);
        search_init(app);
        search_bar = search_bar_new(app, FALSE);
        GtkWidget* left = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(left), scroll);
        gtk_box_append(GTK_BOX(left), search_bar);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_append(GTK_BOX(box), left);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        decoy = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), decoy);
        editor_set_open_hook(on_open);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 700, 600);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
        gtk_window_present(GTK_WINDOW(win));
        app->window = GTK_WINDOW(win);
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
        app_events_subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, on_next);
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, on_close);
        bookmarks_init(app);
        notes_init(app);
        g_timeout_add(20, answer, NULL);
    }
    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    app->show_hidden = FALSE;
    app->sort_mode = 0;
    app->nav_prefix = 0;
    app->nav_recenter_step = 0;
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    preview_path = NULL;
    preview_name = NULL;
    preview_kind = FILE_KIND_TEXT;
    preview_raw = FALSE;
    gtk_widget_set_visible(app->help_window, FALSE);
    show("");
    g_string_truncate(calls, 0);
}

/* The folder field of the Deep Search tab (search/deep_search_tab.h, real),
 * relative to the test's folder; "-" without the tab */
static GtkWidget* first_entry(GtkWidget* w) {
    if (GTK_IS_ENTRY(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* e = first_entry(c);
        if (e != NULL) return e;
    }
    return NULL;
}

static const gchar* deep_folder(void) {
    if (app->deep_search_page == NULL) return "-";
    const gchar* text = gtk_editable_get_text(GTK_EDITABLE(first_entry(app->deep_search_page)));
    return g_str_has_prefix(text, root) ? text + strlen(root) : text;
}

static GtkWidget* find_named(GtkWidget* root_widget, const gchar* name) {
    if (g_strcmp0(gtk_widget_get_name(root_widget), name) == 0) return root_widget;
    for (GtkWidget* c = gtk_widget_get_first_child(root_widget); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_named(c, name);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* media_stack;

/* The real audio and video players (audio.h, video.h) in a preview stack
 * of their own, muted */
static void media_begin(void) {
    media_stack = g_object_ref_sink(gtk_stack_new());
    gtk_stack_add_named(GTK_STACK(media_stack), gtk_label_new("text"), "text");
    app->preview_stack = media_stack;
    audio_preview_init(app);
    video_preview_init(app);
    gtk_media_stream_set_muted(
        gtk_media_controls_get_media_stream(GTK_MEDIA_CONTROLS(find_named(media_stack, "audio-controls"))), TRUE);
    gtk_media_stream_set_muted(gtk_video_get_media_stream(GTK_VIDEO(find_named(media_stack, "video-player"))), TRUE);
}

static GtkMediaStream* video_stream(void) {
    return gtk_video_get_media_stream(GTK_VIDEO(find_named(media_stack, "video-player")));
}

static void media_end(void) {
    audio_preview_free(app);
    GtkMediaStream* v = video_stream();
    video_preview_free(app);
    gtk_media_file_clear(GTK_MEDIA_FILE(v));
    if (app->preview_cancellable != NULL) g_cancellable_cancel(app->preview_cancellable);
    spin(50);
    g_clear_object(&app->preview_cancellable);
    app->preview_stack = NULL;
    g_clear_object(&media_stack);
}

static gboolean key(guint keyval, GdkModifierType state) {
    gboolean taken = on_tree_key_press(NULL, keyval, 0, state, app);
    spin(40);
    if (side_open) {
        GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
        gboolean tree = focus != NULL && (focus == app->tree_view || gtk_widget_is_ancestor(focus, app->tree_view));
        g_string_append(calls, tree ? " tree]" : " focus]");
        side_open = FALSE;
    }
    return taken;
}

static const gchar* selected(void) {
    ExplorerRow* row = tree_nav_selected(app);
    return row != NULL ? row->name : "-";
}

/* The entry and the prompt of the explorer's search bar */
static GtkWidget* search_entry(void) {
    GtkWidget* w = gtk_widget_get_first_child(gtk_widget_get_first_child(search_bar));
    while (w != NULL && !GTK_IS_ENTRY(w)) w = gtk_widget_get_next_sibling(w);
    return w;
}

static const gchar* search_prompt(void) {
    return gtk_label_get_text(GTK_LABEL(gtk_widget_get_first_child(gtk_widget_get_first_child(search_bar))));
}

static void select_name(const gchar* name) {
    ExplorerRow* root_row = explorer_tree_get_root(app->tree);
    for (guint i = 0; i < explorer_row_n_children(root_row); i++) {
        ExplorerRow* c = explorer_row_child(root_row, i);
        if (g_strcmp0(c->name, name) == 0) {
            select_row(app, c);
            return;
        }
    }
    g_assert_not_reached();
}

/* The row named name anywhere in the tree */
static ExplorerRow* find_row(ExplorerRow* parent, const gchar* name) {
    for (guint i = 0; i < explorer_row_n_children(parent); i++) {
        ExplorerRow* c = explorer_row_child(parent, i);
        if (g_strcmp0(c->name, name) == 0) return c;
        ExplorerRow* f = find_row(c, name);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The rows of an expanded folder read (its placeholder gone), up to 5 s */
static void wait_children(ExplorerRow* row) {
    for (gint i = 0; i < 100; i++) {
        if (row != NULL && explorer_row_n_children(row) > 0 && explorer_row_child(row, 0)->name != NULL
            && explorer_row_child(row, 0)->name[0] != '\0') {
            break;
        }
        spin(50);
    }
    spin(50);
}

static gdouble scroll_value(void) {
    GtkWidget* scroll = gtk_widget_get_ancestor(app->tree_view, GTK_TYPE_SCROLLED_WINDOW);
    return gtk_adjustment_get_value(gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(scroll)));
}

static void test_navigation(void) {
    if (no_display()) return;
    setup();
    /* Notepad: Home, Down, Right into a folder, Right to its first child, Left out */
    g_assert_true(key(GDK_KEY_Home, 0));
    g_assert_cmpstr(selected(), ==, "other");
    g_assert_true(key(GDK_KEY_Down, 0));
    g_assert_cmpstr(selected(), ==, "sub");
    g_assert_true(key(GDK_KEY_Right, 0));
    g_assert_true(explorer_tree_is_expanded(app->tree, tree_nav_selected(app)));
    wait_children(tree_nav_selected(app)); /* its rows read */
    g_assert_true(key(GDK_KEY_Right, 0));
    g_assert_cmpstr(selected(), ==, "deep");
    g_assert_true(key(GDK_KEY_Left, 0));
    g_assert_cmpstr(selected(), ==, "sub");
    g_assert_true(key(GDK_KEY_Left, 0));
    g_assert_false(explorer_tree_is_expanded(app->tree, tree_nav_selected(app)));
    /* Space: a folder expanded and collapsed */
    g_assert_true(key(GDK_KEY_space, 0));
    g_assert_true(explorer_tree_is_expanded(app->tree, tree_nav_selected(app)));
    g_assert_true(key(GDK_KEY_space, 0));
    g_assert_false(explorer_tree_is_expanded(app->tree, tree_nav_selected(app)));
    g_assert_true(key(GDK_KEY_End, 0));
    g_assert_cmpstr(selected(), ==, "song.mp3");
    /* Vim: j, k, gg, G; t the dedicated editor (focus), C-w w the next panel */
    app->default_editor_mode = EDITOR_MODE_VIM;
    g_assert_true(key(GDK_KEY_k, 0));
    g_assert_cmpstr(selected(), ==, "pic.png");
    g_assert_true(key(GDK_KEY_g, 0));
    g_assert_cmpint(app->nav_prefix, !=, 0);
    g_assert_true(key(GDK_KEY_g, 0));
    g_assert_cmpstr(selected(), ==, "other");
    g_assert_cmpint(app->nav_prefix, ==, 0);
    g_assert_true(key(GDK_KEY_G, GDK_SHIFT_MASK));
    g_assert_cmpstr(selected(), ==, "song.mp3");
    g_assert_true(key(GDK_KEY_k, 0));
    g_assert_true(key(GDK_KEY_k, 0));
    g_assert_true(key(GDK_KEY_k, 0));
    g_assert_cmpstr(selected(), ==, "f13.txt");
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_t, 0));
    g_assert_cmpstr(calls->str, ==, "[side f13.txt focus]");
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_w, GDK_CONTROL_MASK));
    g_assert_true(key(GDK_KEY_w, 0));
    g_assert_cmpstr(calls->str, ==, "[next panel]");
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_w, GDK_CONTROL_MASK));
    g_assert_true(key(GDK_KEY_c, 0));
    g_assert_cmpstr(calls->str, ==, "[close tab]");
    /* gt: the next tab of the notebook */
    g_assert_true(key(GDK_KEY_g, 0));
    g_assert_true(key(GDK_KEY_t, 0));
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 1);
    /* / and n: the search bar opens (Vim's), its text selects, n and N move */
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_slash, 0));
    g_assert_true(gtk_widget_get_visible(search_bar));
    g_assert_cmpstr(search_prompt(), ==, "/");
    gtk_editable_set_text(GTK_EDITABLE(search_entry()), "mp");
    g_assert_cmpstr(selected(), ==, "movie.mp4");
    g_assert_true(key(GDK_KEY_n, 0));
    g_assert_cmpstr(selected(), ==, "song.mp3");
    g_assert_true(key(GDK_KEY_N, GDK_SHIFT_MASK));
    g_assert_cmpstr(selected(), ==, "movie.mp4");
    hide_search(app);
    select_name("f13.txt");
    g_assert_true(key(GDK_KEY_question, GDK_SHIFT_MASK)); /* ? the help, not a search */
    g_assert_cmpstr(calls->str, ==, "[help]");
    g_assert_false(gtk_widget_get_visible(search_bar));
    g_assert_true(key(GDK_KEY_question, GDK_SHIFT_MASK));
    /* Emacs: C-o the dedicated editor, the focus kept; C-l in turns; C-x o */
    app->default_editor_mode = EDITOR_MODE_EMACS;
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_o, GDK_CONTROL_MASK));
    g_assert_cmpstr(calls->str, ==, "[side f13.txt tree]");
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_true(gtk_widget_get_visible(search_bar));
    g_assert_cmpstr(search_prompt(), ==, "I-search backward: ");
    hide_search(app);
    g_assert_true(key(GDK_KEY_l, GDK_CONTROL_MASK));
    g_assert_cmpint(app->nav_recenter_step, ==, 1);
    g_assert_true(key(GDK_KEY_l, GDK_CONTROL_MASK));
    g_assert_cmpint(app->nav_recenter_step, ==, 2);
    g_assert_true(key(GDK_KEY_l, GDK_CONTROL_MASK));
    g_assert_cmpint(app->nav_recenter_step, ==, 0);
    g_assert_true(key(GDK_KEY_l, GDK_CONTROL_MASK));
    g_assert_true(key(GDK_KEY_n, GDK_CONTROL_MASK));
    g_assert_cmpint(app->nav_recenter_step, ==, 0);
    g_assert_cmpstr(selected(), ==, "movie.mp4");
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_true(key(GDK_KEY_q, 0)); /* the key after C-x is the prefix's */
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_cmpint(app->nav_prefix, ==, 0);
    g_assert_true(key(GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_true(key(GDK_KEY_o, 0));
    g_assert_cmpstr(calls->str, ==, "[next panel]");
    /* C-v / M-v pages, M-g as a prefix */
    g_assert_true(key(GDK_KEY_less, GDK_ALT_MASK | GDK_SHIFT_MASK));
    g_assert_cmpstr(selected(), ==, "other");
    g_assert_true(key(GDK_KEY_v, GDK_CONTROL_MASK));
    g_assert_cmpstr(selected(), !=, "other");
    /* C-l's turns where the rows scroll: center, top, bottom */
    gtk_window_set_default_size(GTK_WINDOW(win), 700, 160);
    spin(300);
    select_name("f05.txt");
    app->nav_recenter_step = 0;
    g_assert_true(key(GDK_KEY_l, GDK_CONTROL_MASK));
    spin(200);
    gdouble center = scroll_value();
    g_assert_true(key(GDK_KEY_l, GDK_CONTROL_MASK));
    spin(200);
    gdouble top = scroll_value();
    g_assert_true(key(GDK_KEY_l, GDK_CONTROL_MASK));
    spin(200);
    gdouble bottom = scroll_value();
    g_assert_cmpfloat(top, >, center);
    g_assert_cmpfloat(bottom, <, center);
    gtk_window_set_default_size(GTK_WINDOW(win), 700, 600);
    spin(300);
}

static void test_view_keys(void) {
    if (no_display()) return;
    setup();
    /* Hidden files, the sort */
    g_assert_true(key(GDK_KEY_i, 0));
    g_assert_true(app->show_hidden);
    g_assert_true(key(GDK_KEY_I, GDK_SHIFT_MASK));
    g_assert_false(app->show_hidden);
    g_assert_true(key(GDK_KEY_o, 0));
    g_assert_cmpint(app->sort_mode, ==, 1);
    /* Dialogs: a, A, r, F2, d, Delete, Ctrl+D (cancelled) */
    select_name("a.txt");
    g_string_truncate(calls, 0);
    static const guint DIALOG_KEYS[] = {GDK_KEY_a, GDK_KEY_A, GDK_KEY_r, GDK_KEY_F2, GDK_KEY_d, GDK_KEY_Delete,
                                        GDK_KEY_KP_Delete};
    static const gchar* const DIALOGS[] = {"[dialog New File]",    "[dialog New Folder]",  "[dialog Rename File]",
                                           "[dialog Rename File]", "[dialog Delete File]", "[dialog Delete File]",
                                           "[dialog Delete File]"};
    for (guint i = 0; i < G_N_ELEMENTS(DIALOG_KEYS); i++) {
        g_string_truncate(calls, 0);
        g_assert_true(key(DIALOG_KEYS[i], 0));
        spin(60);
        g_assert_cmpstr(calls->str, ==, DIALOGS[i]);
    }
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_d, GDK_CONTROL_MASK));
    spin(60);
    g_assert_cmpstr(calls->str, ==, "[dialog Add Bookmark]");
    g_assert_false(key(GDK_KEY_D, GDK_SHIFT_MASK));
    /* R and U: not rename, not undo */
    g_string_truncate(calls, 0);
    g_assert_false(key(GDK_KEY_R, GDK_SHIFT_MASK));
    g_assert_false(key(GDK_KEY_U, GDK_SHIFT_MASK));
    spin(60);
    g_assert_cmpstr(calls->str, ==, "");
    /* Ctrl+Enter on a file: nothing */
    gchar* shown = g_strdup(app->base_dir);
    g_assert_true(key(GDK_KEY_Return, GDK_CONTROL_MASK));
    spin(100);
    g_assert_cmpstr(app->base_dir, ==, shown);
    g_assert_cmpstr(calls->str, ==, "");
    g_free(shown);
    g_assert_true(key(GDK_KEY_r, GDK_CONTROL_MASK)); /* the notes' key: nothing here */
    /* e: a text file in the editor; not a picture */
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_e, 0));
    g_assert_cmpstr(calls->str, ==, "[editor a.txt]");
    g_assert_false(key(GDK_KEY_e, GDK_CONTROL_MASK));
    select_name("pic.png");
    g_assert_false(key(GDK_KEY_e, 0));
    /* The preview's kind when it shows the row */
    gchar* pic = g_build_filename(root, "pic.png", NULL);
    preview_path = pic;
    preview_kind = FILE_KIND_TEXT;
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_e, 0));
    g_assert_cmpstr(calls->str, ==, "[editor pic.png]"); /* no seek: no video shown */
    preview_path = NULL;
    g_free(pic);
    /* Not a folder */
    select_name("other");
    g_string_truncate(calls, 0);
    g_assert_false(key(GDK_KEY_e, 0));
    g_assert_cmpstr(calls->str, ==, "");
    /* Space on an archive: its contents */
    select_name("arch.zip");
    g_assert_true(key(GDK_KEY_space, 0));
    g_assert_true(explorer_tree_is_expanded(app->tree, tree_nav_selected(app)));
    g_assert_true(key(GDK_KEY_space, 0));
    /* F on a file of a folder expanded: that folder */
    select_name("other");
    g_assert_true(key(GDK_KEY_space, 0));
    wait_children(tree_nav_selected(app));
    ExplorerRow* o = find_row(explorer_tree_get_root(app->tree), "o.txt");
    g_assert_nonnull(o);
    select_row(app, o);
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_F, GDK_SHIFT_MASK));
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_cmpstr(deep_folder(), ==, "/other");
    g_assert_false(key(GDK_KEY_F, GDK_SHIFT_MASK | GDK_ALT_MASK));
    /* Enter: open; on a folder Ctrl+Enter shows it */
    select_name("sub");
    g_assert_true(key(GDK_KEY_Return, GDK_CONTROL_MASK));
    g_assert_true(g_str_has_suffix(app->base_dir, "/sub"));
    /* S and F: the selected folder or the file's, else the folder shown */
    select_name("s.txt");
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_F, GDK_SHIFT_MASK));
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_cmpstr(deep_folder(), ==, "/sub");
    g_assert_false(key(GDK_KEY_F, GDK_SHIFT_MASK | GDK_CONTROL_MASK));
    gint pages = gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook));
    g_assert_true(key(GDK_KEY_S, GDK_SHIFT_MASK));
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, pages + 1);
    g_assert_false(key(GDK_KEY_S, GDK_SHIFT_MASK | GDK_ALT_MASK));
    select_name("deep");
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_F, GDK_SHIFT_MASK));
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_cmpstr(deep_folder(), ==, "/sub/deep");
    /* BackSpace and Alt+Up: the parent; H and L: the history */
    g_assert_true(key(GDK_KEY_BackSpace, 0));
    g_assert_cmpstr(app->base_dir, ==, root);
    g_assert_true(key(GDK_KEY_H, GDK_SHIFT_MASK));
    g_assert_true(g_str_has_suffix(app->base_dir, "/sub"));
    g_assert_true(key(GDK_KEY_L, GDK_SHIFT_MASK));
    g_assert_cmpstr(app->base_dir, ==, root);
    g_assert_false(key(GDK_KEY_L, GDK_SHIFT_MASK | GDK_CONTROL_MASK));
    show("sub");
    g_assert_true(key(GDK_KEY_Up, GDK_ALT_MASK));
    g_assert_cmpstr(app->base_dir, ==, root);
    g_assert_false(key(GDK_KEY_Up, GDK_ALT_MASK | GDK_CONTROL_MASK));
    /* u: undo */
    gchar* from = g_build_filename(root, "m1", NULL);
    gchar* to = g_build_filename(root, "m2", NULL);
    g_file_set_contents(from, "m", -1, NULL);
    g_assert_true(file_moves_rename(app, from, to, NULL));
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_u, 0));
    g_assert_true(g_str_has_prefix(calls->str, "[notice Renamed back to “m1”]"));
    g_unlink(from);
    g_free(from);
    g_free(to);
    /* ?, Escape: the help; f: fullscreen */
    g_assert_true(key(GDK_KEY_question, 0));
    g_assert_true(gtk_widget_get_visible(app->help_window));
    g_assert_false(key(GDK_KEY_question, GDK_CONTROL_MASK));
    g_assert_true(key(GDK_KEY_Escape, 0));
    g_assert_false(gtk_widget_get_visible(app->help_window));
    g_assert_false(key(GDK_KEY_Escape, 0));
    g_assert_true(key(GDK_KEY_f, 0));
    g_assert_true(fullscreen);
    g_assert_true(key(GDK_KEY_f, 0));
    g_assert_false(fullscreen);
    /* Ctrl+F, Ctrl+Alt+F: never fullscreen, in any mode */
    static const EditorMode MODES[] = {EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM, EDITOR_MODE_EMACS};
    for (guint i = 0; i < G_N_ELEMENTS(MODES); i++) {
        app->default_editor_mode = MODES[i];
        key(GDK_KEY_f, GDK_CONTROL_MASK);
        app->nav_prefix = 0;
        g_assert_false(fullscreen);
        g_assert_false(key(GDK_KEY_f, GDK_CONTROL_MASK | GDK_ALT_MASK)); /* no navigation key: let through */
        app->nav_prefix = 0;
        g_assert_false(fullscreen);
    }
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    /* The key after Vim's Ctrl+W is the prefix's: i does not show the hidden files */
    app->nav_prefix = NAV_PREFIX_CTRL_W;
    g_assert_true(key(GDK_KEY_i, 0));
    g_assert_false(app->show_hidden);
    /* The view switched: Ctrl+A bookmarks, Ctrl+U notes */
    g_assert_true(key(GDK_KEY_a, GDK_CONTROL_MASK));
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_BOOKMARKS);
    g_assert_true(key(GDK_KEY_a, GDK_CONTROL_MASK));
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_FILES);
    g_assert_true(key(GDK_KEY_u, GDK_CONTROL_MASK));
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_NOTES);
    /* Not the files view: no file keys */
    g_assert_true(key(GDK_KEY_i, 0));
    g_assert_false(app->show_hidden);
    g_assert_false(key(GDK_KEY_H, GDK_SHIFT_MASK));
    g_assert_false(key(GDK_KEY_S, GDK_SHIFT_MASK));
    g_assert_true(key(GDK_KEY_u, GDK_CONTROL_MASK));
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_FILES);
    g_assert_false(key(GDK_KEY_y, 0));
}

/* The stream plays: only built with GStreamer (the program's own player);
 * GTK's own streams in the tests (GTK_MEDIA=none, display_test.h) never do */
static void assert_plays(GtkMediaStream* s) {
#ifdef HAVE_GSTREAMER
    g_assert_true(gtk_media_stream_get_playing(s));
#else
    (void)s;
#endif
}

static void test_preview_keys(void) {
    if (no_display()) return;
    setup();
    select_name("movie.mp4");
    media_begin();
    /* A video shown: space and p play it and pause it (no main loop in
     * between: the stream's own news, an error on this file, comes later);
     * not raw, not without a name */
    preview_name = "movie.mp4";
    preview_kind = FILE_KIND_VIDEO;
    gchar* shown = g_build_filename(root, "movie.mp4", NULL);
    render_video_preview(app, "movie.mp4", shown);
    g_free(shown);
    g_assert_true(on_tree_key_press(NULL, GDK_KEY_space, 0, 0, app));
    assert_plays(video_stream());
    g_assert_true(on_tree_key_press(NULL, GDK_KEY_p, 0, 0, app));
    g_assert_false(gtk_media_stream_get_playing(video_stream()));
    g_assert_true(on_tree_key_press(NULL, GDK_KEY_P, 0, GDK_SHIFT_MASK, app));
    assert_plays(video_stream());
    gtk_media_stream_pause(video_stream());
    g_assert_cmpstr(calls->str, ==, "");
    preview_kind = FILE_KIND_AUDIO;
    /* The audio player: no file loaded, nothing to play */
    GtkMediaStream* stream =
        gtk_media_controls_get_media_stream(GTK_MEDIA_CONTROLS(find_named(media_stack, "audio-controls")));
    g_assert_true(key(GDK_KEY_p, 0));
    g_assert_false(gtk_media_stream_get_playing(stream));
    /* A file loaded: p plays it, then pauses it (no main loop in between:
     * the stream's own news, an error on this text, comes later) */
    gchar* song = g_build_filename(root, "song.ogg", NULL);
    g_file_set_contents(song, "not a song", -1, NULL);
    render_audio_preview(app, "song.ogg", song);
    g_assert_true(on_tree_key_press(NULL, GDK_KEY_p, 0, 0, app));
    assert_plays(stream);
    g_assert_true(on_tree_key_press(NULL, GDK_KEY_p, 0, 0, app));
    g_assert_false(gtk_media_stream_get_playing(stream));
    g_assert_false(gtk_media_stream_get_playing(video_stream()));
    g_assert_cmpstr(calls->str, ==, "");
    media_end();
    g_unlink(song);
    g_free(song);
    preview_raw = TRUE;
    g_assert_false(key(GDK_KEY_p, 0));
    preview_raw = FALSE;
    preview_name = NULL;
    g_assert_false(key(GDK_KEY_p, 0));
    g_assert_true(key(GDK_KEY_space, 0)); /* taken all the same */
    /* m: raw, on a renderable kind only */
    preview_name = "b.md";
    preview_kind = FILE_KIND_MARKDOWN;
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_m, 0));
    g_assert_cmpstr(calls->str, ==, "[raw 1][layout]");
    preview_path = "/x/b.md";
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_M, GDK_SHIFT_MASK));
    g_assert_cmpstr(calls->str, ==, "[raw 0][layout][stale]");
    preview_kind = FILE_KIND_BINARY;
    g_assert_false(key(GDK_KEY_m, 0));
    /* + on a picture: its zoom */
    preview_kind = FILE_KIND_IMAGE;
    g_string_truncate(calls, 0);
    app->nav_prefix = 1;
    g_assert_true(key(GDK_KEY_plus, 0));
    g_assert_cmpstr(calls->str, ==, "[zoom 1.25][stale]");
    g_assert_cmpint(app->nav_prefix, ==, 0);
    g_assert_false(key(GDK_KEY_plus, GDK_CONTROL_MASK));
    /* After Vim's Ctrl+W, + is the prefix's: no zoom */
    app->default_editor_mode = EDITOR_MODE_VIM;
    app->nav_prefix = NAV_PREFIX_CTRL_W;
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_plus, 0));
    g_assert_cmpstr(calls->str, ==, "");
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    /* Left on the video shown, the selected row's (sub/s.txt, a video for
     * the preview): a seek, taken by the real player with the file loaded
     * (seekable or not); without it, Left goes up to the folder */
    gchar* movie = g_build_filename(root, "movie.mp4", NULL);
    select_name("sub");
    g_assert_true(key(GDK_KEY_Right, 0));
    wait_children(tree_nav_selected(app));
    g_assert_true(key(GDK_KEY_Right, 0));
    g_assert_true(key(GDK_KEY_Down, 0));
    g_assert_cmpstr(selected(), ==, "s.txt");
    gchar* nested = g_build_filename(root, "sub", "s.txt", NULL);
    preview_path = nested;
    media_begin();
    preview_kind = FILE_KIND_VIDEO;
    render_video_preview(app, "s.txt", nested);
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_Left, 0));
    g_assert_cmpstr(selected(), ==, "s.txt");
    video_preview_stop(app); /* no file: not taken */
    g_assert_true(key(GDK_KEY_Left, 0));
    g_assert_cmpstr(selected(), ==, "sub");
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_true(key(GDK_KEY_Left, 0)); /* folded again */
    g_assert_false(explorer_tree_is_expanded(app->tree, tree_nav_selected(app)));
    media_end();
    preview_path = movie;
    g_free(nested);
    /* Not the row shown, or a prefix pending: no seek */
    select_name("a.txt");
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_Right, 0));
    g_assert_cmpstr(calls->str, ==, "");
    preview_path = NULL;
    g_free(movie);
}

static void test_unlock_and_views(void) {
    if (no_display()) return;
    setup();
    select_name("sub");
    /* After the game mode's unlock, Return or Space is eaten once */
    app->game_mode_just_unlocked = TRUE;
    g_assert_true(key(GDK_KEY_space, 0));
    g_assert_false(app->game_mode_just_unlocked);
    g_assert_false(explorer_tree_is_expanded(app->tree, tree_nav_selected(app)));
    app->game_mode_just_unlocked = TRUE;
    g_assert_true(key(GDK_KEY_Down, 0));
    g_assert_false(app->game_mode_just_unlocked);
    g_assert_cmpstr(selected(), !=, "sub");
    /* The bookmarks view's keys go to it; o sorts it */
    explorer_set_view(app, SIDEBAR_VIEW_BOOKMARKS);
    g_string_truncate(calls, 0);
    g_assert_true(key(GDK_KEY_a, 0));
    spin(60);
    g_assert_cmpstr(calls->str, ==, "[dialog Add Bookmark]");
    g_assert_true(key(GDK_KEY_o, 0));
    /* Ctrl+Enter on a bookmark of a folder: no folder row, nothing */
    gchar* sub = g_build_filename(root, "sub", NULL);
    bookmarks_add_fixed_at(app, "Sub", sub, 0);
    g_assert_cmpstr(selected(), ==, "Sub");
    gchar* shown = g_strdup(app->base_dir);
    g_assert_true(key(GDK_KEY_Return, GDK_CONTROL_MASK));
    spin(100);
    g_assert_cmpstr(app->base_dir, ==, shown);
    g_free(shown);
    g_free(sub);
    /* The notes view: r edits the note, F2 too */
    explorer_set_view(app, SIDEBAR_VIEW_NOTES);
    g_assert_true(key(GDK_KEY_F2, 0));
    g_assert_true(key(GDK_KEY_o, 0));
    /* The machines view: t its terminal */
    explorer_set_view(app, SIDEBAR_VIEW_REMOTE);
    g_assert_true(key(GDK_KEY_F5, 0));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    root = g_dir_make_tmp("explorer_keys-XXXXXX", NULL);
    g_setenv("HOME", root, TRUE);
    gchar* data = g_build_filename(root, ".data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_setenv("XDG_CONFIG_HOME", data, TRUE);
    g_setenv("PATH", "/usr/bin:/bin", TRUE);
    write_file("a.txt", "text\n");
    write_file("b.md", "# b\n");
    write_file("pic.png", "\x89PNG\r\n\x1a\n");
    write_file("movie.mp4", "m");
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
    gchar* zip = g_build_filename(root, "arch.zip", NULL);
    static const gchar EMPTY_ZIP[22] = "PK\x05\x06"; /* an empty archive */
    g_file_set_contents(zip, EMPTY_ZIP, sizeof EMPTY_ZIP, NULL);
    g_free(zip);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/explorer_keys/navigation", test_navigation);
    g_test_add_func("/explorer_keys/view_keys", test_view_keys);
    g_test_add_func("/explorer_keys/preview_keys", test_preview_keys);
    g_test_add_func("/explorer_keys/unlock_and_views", test_unlock_and_views);
    int status = g_test_run();
    const gchar* rm_argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(data);
    return status;
}

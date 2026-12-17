/* Unit tests of editor_vim (rust/lookin/src/editor/editor_vim.rs): the
 * status line and command line built, activate / deactivate / free, the
 * mode badge and its classes, showcmd, Replace's overwrite, the echo area,
 * the getters, the claimed keys, the :set options of the view (number,
 * colorcolumn, wrap), the file commands (write, update, saveas, wq / x,
 * quit, split, only, edit, tabnext), the command line entry (Tab
 * completion, history, Ctrl+R, Ctrl+U, Escape, BackSpace, losing the
 * focus), the Ctrl+W window commands, the engine shared by the views of a
 * split file, the scrolls (Ctrl+E / Ctrl+Y, zt / zb, H / L). The editor
 * and editor_modes (Rust) are real: saves and save as write the file (the
 * files-changed event seen), a close asks for a modified file (answered
 * Cancel), splits make a second view (closed), :only closes the other
 * views, :set number toggles the view's numbers, :e opens through the
 * open hook, :tabnext steps the tab's notebook. Needs a display (GTK):
 * skipped without one. */
#include "core/app_events.h"
#include "editor/editor.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "editor/editor_watch.h"
#include "widgets/dialog.h"
#include "vim/vim_engine.h"
#include "widgets/color_column.h"
#include "widgets/diff_gutter.h"
#include "display_test.h"
#include <glib/gstdio.h>
#ifdef HAVE_GSV
#include <gtksourceview/gtksource.h>
#endif
#include <math.h>
#include <string.h>

static GString* events;

static const gchar* tab_id(EditorTab* tab);

/* The editor's open hook (the real editor_open_file() of a file without a
 * tab): the file opened */
static gboolean on_open(AppData* app, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)app;
    (void)dedicated;
    g_string_append_printf(events, "[open %s %s]", name, full);
    return TRUE;
}

/* A save by the real editor_save_current_force(): the files changed */
static void on_files_changed(AppData* app) {
    g_string_append_printf(events, "[save %s]", tab_id(app->last_focused_editor));
}

static void on_next_panel(AppData* app) {
    (void)app;
    g_string_append(events, "[next panel]");
}

static void on_prev_panel(AppData* app) {
    (void)app;
    g_string_append(events, "[prev panel]");
}

/* Two views of one buffer (a split file): the second only when asked */
typedef struct {
    AppData* app;
    GtkTextBuffer* buffer;
    EditorTab tab[3];
    EditorModeState st[3];
    GtkWidget* holder[3];
    GtkWidget* box;
    GtkWidget* win;
    GtkWidget* ed_nb; /* the editor panel's notebook of t0, when asked */
    const gchar* path;
    gint n;
} World;

static World* the_world;

static const gchar* tab_id(EditorTab* tab) {
    World* w = the_world;
    return tab == &w->tab[0] ? "t0" : tab == &w->tab[1] ? "t1" : tab == &w->tab[2] ? "t2" : "?";
}

static void add_view(World* w, gboolean window) {
    gint i = w->n++;
    EditorTab* t = &w->tab[i];
    EditorModeState* st = &w->st[i];
    t->app = w->app;
    t->name = g_strdup("a.txt");
    t->path = g_strdup(w->path);
    t->mode = EDITOR_MODE_VIM;
    t->mode_state = st;
    t->buffer = g_object_ref(w->buffer);
    st->tab = t;
    st->app = w->app;
    t->view = gtk_text_view_new_with_buffer(w->buffer);
    /* the view's own cursor, as editor_view_build() keeps it (a split's
     * view closed gives it back) */
    GtkTextIter start;
    gtk_text_buffer_get_start_iter(w->buffer, &start);
    t->view_insert = gtk_text_buffer_create_mark(w->buffer, NULL, &start, FALSE);
    t->view_bound = gtk_text_buffer_create_mark(w->buffer, NULL, &start, FALSE);
    t->scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(t->scroll), t->view);
    gtk_widget_set_size_request(t->scroll, 300, 80);
    w->holder[i] = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(w->holder[i]), color_column_wrap(t->scroll, t->view));
    t->window = window ? w->holder[i] : NULL;
    t->tab_label = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0));
    gtk_box_append(GTK_BOX(t->tab_label), gtk_image_new());
    gtk_box_append(GTK_BOX(t->tab_label), gtk_label_new(NULL));
    vim_build_ui(t, st);
    gtk_box_append(GTK_BOX(w->box), w->holder[i]);
    gtk_box_append(GTK_BOX(w->box), st->vim_box);
    w->app->editors = g_list_append(w->app->editors, t);
}

static World* world_new(const gchar* path, const gchar* text) {
    World* w = g_new0(World, 1);
    the_world = w;
    w->app = g_new0(AppData, 1);
    w->app->base_dir = g_strdup("/base");
    app_events_subscribe(w->app, APP_EVENT_FOCUS_NEXT_PANEL, on_next_panel);
    app_events_subscribe(w->app, APP_EVENT_FOCUS_PREV_PANEL, on_prev_panel);
    w->win = gtk_window_new();
    w->app->window = GTK_WINDOW(w->win);
    app_events_subscribe(w->app, APP_EVENT_FILES_CHANGED, on_files_changed);
    w->box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_window_set_child(GTK_WINDOW(w->win), app_dialog_window_overlay_new(w->box));
#ifdef HAVE_GSV
    w->buffer = GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL)); /* a split's view shares it */
#else
    w->buffer = gtk_text_buffer_new(NULL);
#endif
    gtk_text_buffer_set_text(w->buffer, text, -1);
    GtkTextIter s;
    gtk_text_buffer_get_start_iter(w->buffer, &s);
    gtk_text_buffer_place_cursor(w->buffer, &s);
    gtk_text_buffer_set_modified(w->buffer, FALSE);
    w->path = path;
    add_view(w, TRUE);
    gtk_window_present(GTK_WINDOW(w->win));
    g_string_truncate(events, 0);
    return w;
}

/* t0's page in a notebook of the editor panel (the real editor_split_tab()
 * splits it) */
static void in_panel(World* w) {
    gtk_window_set_default_size(GTK_WINDOW(w->win), 1000, 700);
    w->app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_prepend(GTK_BOX(w->box), w->app->editor_box);
    w->ed_nb = gtk_notebook_new();
    gtk_box_append(GTK_BOX(w->app->editor_box), w->ed_nb);
    g_object_ref(w->holder[0]);
    gtk_box_remove(GTK_BOX(w->box), w->holder[0]);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->ed_nb), w->holder[0], NULL);
    g_object_unref(w->holder[0]);
    w->tab[0].container = w->holder[0];
    w->tab[0].nb = w->ed_nb;
}

/* The views the real editor makes (a split's), not the test's */
static EditorTab* made_view(World* w) {
    for (GList* l = w->app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t != &w->tab[0] && t != &w->tab[1] && t != &w->tab[2]) return t;
    }
    return NULL;
}

static void world_free(World* w) {
    for (EditorTab* t = made_view(w); t != NULL; t = made_view(w)) editor_close_tab(w->app, t);
    editor_watch_free(w->app); /* (save as watches the file) */
    for (gint i = 0; i < w->n; i++) vim_free(&w->tab[i]);
    the_world = NULL; /* (no dialog to answer any more) */
    gtk_window_destroy(GTK_WINDOW(w->win));
    while (g_main_context_iteration(NULL, FALSE)) {}
    for (gint i = 0; i < w->n; i++) {
        g_signal_handlers_disconnect_matched(w->buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &w->tab[i]);
        g_object_unref(w->tab[i].buffer);
        g_object_unref(w->tab[i].tab_label);
        g_free(w->tab[i].name);
        g_free(w->tab[i].path);
    }
    g_object_unref(w->buffer);
    g_list_free(w->app->editors);
    g_free(w->app->base_dir);
    g_free(w->app);
    g_free(w);
}

/* The tab now dir/name, written with text and not modified; the file removed */
static void saved_as(World* w, const gchar* dir, const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(dir, name, NULL);
    gchar* written = NULL;
    g_assert_true(g_file_get_contents(path, &written, NULL, NULL));
    g_assert_cmpstr(written, ==, text);
    g_assert_cmpstr(w->tab[0].path, ==, path);
    g_assert_cmpstr(w->tab[0].name, ==, name);
    g_assert_false(gtk_text_buffer_get_modified(w->buffer));
    g_unlink(path);
    g_free(written);
    g_free(path);
}

static gboolean key_on(World* w, gint i, guint keyval, GdkModifierType mods) {
    return vim_handle_key(&w->tab[i], &w->st[i], keyval, mods);
}

static gboolean key(World* w, guint keyval, GdkModifierType mods) {
    return key_on(w, 0, keyval, mods);
}

static void keys(World* w, const gchar* s) {
    for (const gchar* p = s; *p != '\0'; p++) key(w, gdk_unicode_to_keyval((guchar)*p), 0);
}

/* The main loop run; a split made meanwhile (the real editor_split_tab():
 * a second view of the file in a notebook of its own, right of or below
 * t0's) logged and closed */
static void idle(void) {
    while (g_main_context_iteration(NULL, FALSE)) {}
    World* w = the_world;
    EditorTab* twin = w != NULL ? made_view(w) : NULL;
    if (twin == NULL) return;
    g_assert_true(twin->buffer == w->buffer);
    GtkWidget* paned = gtk_widget_get_parent(twin->nb);
    g_assert_true(GTK_IS_PANED(paned));
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(paned)) == twin->nb);
    gboolean right = gtk_orientable_get_orientation(GTK_ORIENTABLE(paned)) == GTK_ORIENTATION_HORIZONTAL;
    g_string_append_printf(events, "[split t0 %s]", right ? "right" : "down");
    editor_close_tab(w->app, twin);
    g_assert_null(made_view(w));
    while (g_main_context_iteration(NULL, FALSE)) {}
}

/* The question the real editor_close_tab() asks for a modified file
 * without another view: logged as [close <name>], answered Cancel (the
 * tab kept) */
static GtkWidget* find_label_ending(GtkWidget* w, const gchar* end) {
    if (GTK_IS_LABEL(w) && g_str_has_suffix(gtk_label_get_text(GTK_LABEL(w)), end)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_label_ending(c, end);
        if (f != NULL) return f;
    }
    return NULL;
}

static gboolean answer_close(gpointer data) {
    (void)data;
    World* w = the_world;
    if (w == NULL || !app_dialog_is_open(GTK_WINDOW(w->win))) return G_SOURCE_CONTINUE;
    static const gchar* const END = " has unsaved changes. Close anyway?";
    GtkWidget* l = find_label_ending(w->win, END);
    g_assert_nonnull(l);
    const gchar* text = gtk_label_get_text(GTK_LABEL(l));
    g_string_append_printf(events, "[close %.*s]", (gint)(strlen(text) - strlen(END)), text);
    app_dialog_dismiss_top(GTK_WINDOW(w->win));
    return G_SOURCE_CONTINUE;
}

/* idle() with t0's close asking (its buffer modified, not a buffer tab,
 * the other views out of the list meanwhile), their states put back */
static void idle_asking(World* w) {
    EditorTab* t = &w->tab[0];
    gboolean modified = gtk_text_buffer_get_modified(w->buffer), is_buffer = t->is_buffer;
    GList* editors = w->app->editors;
    gboolean listed = g_list_find(editors, t) != NULL;
    w->app->editors = listed ? g_list_append(NULL, t) : NULL;
    gtk_text_buffer_set_modified(w->buffer, TRUE);
    t->is_buffer = FALSE;
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end && strstr(events->str, "[close ") == NULL) g_main_context_iteration(NULL, FALSE);
    while (g_main_context_iteration(NULL, FALSE)) {}
    g_list_free(w->app->editors);
    w->app->editors = editors;
    t->is_buffer = is_buffer;
    gtk_text_buffer_set_modified(w->buffer, modified);
}

#define events_are(expected)                         \
    do {                                             \
        g_assert_cmpstr(events->str, ==, (expected)); \
        g_string_truncate(events, 0);                \
    } while (0)

/* a macro: a failure shows the caller's line */
#define echo_is(w, text, error)                                                                       \
    do {                                                                                              \
        g_assert_cmpstr(gtk_label_get_text(GTK_LABEL((w)->st[0].vim_cl_echo)), ==, (text));           \
        g_assert_cmpint(gtk_widget_has_css_class((w)->st[0].vim_cl_echo, "vim-message-error"), ==, (error)); \
    } while (0)

static void text_is(World* w, const gchar* expected) {
    GtkTextIter a, e;
    gtk_text_buffer_get_bounds(w->buffer, &a, &e);
    gchar* t = gtk_text_buffer_get_text(w->buffer, &a, &e, TRUE);
    g_assert_cmpstr(t, ==, expected);
    g_free(t);
}

/* not gtk_text_buffer_set_text(): an irreversible action, refused while
 * the engine has a user action open */
static void replace_text(World* w, const gchar* text) {
    GtkTextIter a, e;
    gtk_text_buffer_get_bounds(w->buffer, &a, &e);
    gtk_text_buffer_delete(w->buffer, &a, &e);
    gtk_text_buffer_insert(w->buffer, &a, text, -1);
}

static gint cursor(World* w) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(w->buffer, &it, gtk_text_buffer_get_insert(w->buffer));
    return gtk_text_iter_get_offset(&it);
}

static const gchar* badge(World* w) {
    return gtk_label_get_text(GTK_LABEL(w->st[0].vim_sl_mode));
}

static GtkWidget* focus(World* w) {
    return gtk_root_get_focus(GTK_ROOT(w->win));
}

static gboolean entry_focused(World* w, gint i) {
    GtkWidget* f = focus(w);
    return f != NULL && (f == w->st[i].vim_cl_entry || gtk_widget_is_ancestor(f, w->st[i].vim_cl_entry));
}

/* Feed the key controller of the command line entry */
static gboolean cl_key(World* w, guint keyval, GdkModifierType mods) {
    GListModel* ctrls = gtk_widget_observe_controllers(w->st[0].vim_cl_entry);
    gboolean r = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &r);
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return r;
}

static void cl_type(World* w, const gchar* text) {
    gtk_editable_set_text(GTK_EDITABLE(w->st[0].vim_cl_entry), text);
}

static const gchar* cl_text(World* w) {
    return gtk_editable_get_text(GTK_EDITABLE(w->st[0].vim_cl_entry));
}

/* ":" + the command + Enter */
static void ex(World* w, const gchar* cmd) {
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    g_assert_true(gtk_widget_get_visible(w->st[0].vim_cl_entry));
    cl_type(w, cmd);
    g_signal_emit_by_name(w->st[0].vim_cl_entry, "activate");
    g_assert_false(gtk_widget_get_visible(w->st[0].vim_cl_entry));
}

static void test_build(void) {
    if (no_display()) return;
    World* w = world_new(NULL, "");
    EditorModeState* st = &w->st[0];
    /* the status line in the window box, the command line in vim_box */
    g_assert_true(gtk_widget_get_parent(st->vim_statusline) == w->holder[0]);
    g_assert_true(gtk_widget_get_parent(st->vim_commandline) == st->vim_box);
    g_assert_false(gtk_widget_get_visible(st->vim_statusline));
    g_assert_true(gtk_widget_has_css_class(st->vim_statusline, "vim-statusline"));
    g_assert_true(gtk_widget_has_css_class(st->vim_commandline, "vim-commandline"));
    g_assert_cmpstr(badge(w), ==, "NORMAL");
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_mode, "vim-mode-badge"));
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_mode, "vim-mode-normal"));
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(st->vim_sl_mode)), ==, 9);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(st->vim_sl_file)), ==, "a.txt");
    g_assert_true(gtk_widget_get_hexpand(st->vim_sl_file));
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_showcmd, "vim-showcmd"));
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(st->vim_sl_showcmd)), ==, 10);
    g_assert_cmpint(gtk_label_get_max_width_chars(GTK_LABEL(st->vim_sl_showcmd)), ==, 10);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(st->vim_sl_ruler)), ==, "  0% ☰    1/1 ㏑ :  1");
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_ruler, "vim-ruler-badge"));
    g_assert_cmpint(gtk_widget_get_halign(st->vim_sl_ruler), ==, GTK_ALIGN_END);
    g_assert_false(gtk_widget_get_visible(st->vim_wild_label));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(st->vim_cl_prompt)), ==, ":");
    g_assert_false(gtk_widget_get_visible(st->vim_cl_prompt));
    g_assert_false(gtk_widget_get_visible(st->vim_cl_entry));
    g_assert_true(gtk_widget_has_css_class(st->vim_cl_entry, "vim-commandline-entry"));
    g_assert_true(gtk_widget_has_css_class(st->vim_cl_entry, "flat"));
    g_assert_true(gtk_widget_get_visible(st->vim_cl_echo));
    /* the order: mode, file, showcmd, info, ruler slot, wildmenu */
    GtkWidget* c = gtk_widget_get_first_child(st->vim_statusline);
    g_assert_true(c == st->vim_sl_mode);
    c = gtk_widget_get_next_sibling(c);
    g_assert_true(c == st->vim_sl_file);
    c = gtk_widget_get_next_sibling(c);
    g_assert_true(c == st->vim_sl_showcmd);
    c = gtk_widget_get_next_sibling(c);
    g_assert_true(c == st->vim_sl_info);
    c = gtk_widget_get_next_sibling(gtk_widget_get_next_sibling(c));
    g_assert_true(c == st->vim_wild_label);
    g_assert_null(st->vim);
    /* no window box: the status line goes in vim_box, above the command line */
    add_view(w, FALSE);
    g_assert_true(gtk_widget_get_parent(w->st[1].vim_statusline) == w->st[1].vim_box);
    g_assert_true(gtk_widget_get_first_child(w->st[1].vim_box) == w->st[1].vim_statusline);
    /* a tab without a name */
    g_free(w->tab[1].name);
    w->tab[1].name = NULL;
    EditorModeState st2 = {0};
    st2.tab = &w->tab[1];
    vim_build_ui(&w->tab[1], &st2);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(st2.vim_sl_file)), ==, "[No Name]");
    g_object_ref_sink(st2.vim_box);
    g_object_unref(st2.vim_box);
    world_free(w);
}

static void test_modes(void) {
    if (no_display()) return;
    World* w = world_new(NULL, "one two\nthree");
    EditorModeState* st = &w->st[0];
    GtkTextView* v = GTK_TEXT_VIEW(w->tab[0].view);
    gtk_text_view_set_overwrite(v, TRUE);
    vim_activate(&w->tab[0]);
    g_assert_nonnull(st->vim);
    g_assert_true(vim_engine_get_host_data(st->vim) == &w->tab[0]);
    g_assert_true(gtk_widget_get_visible(st->vim_statusline));
    g_assert_false(gtk_text_view_get_overwrite(v));
    g_assert_true(focus(w) == w->tab[0].view);
    g_assert_cmpstr(badge(w), ==, "NORMAL");
    g_assert_true(st->emacs_block_on);
    g_assert_false(vim_is_inserting(&w->tab[0]));
    /* Insert */
    g_assert_true(key(w, GDK_KEY_i, 0));
    g_assert_cmpstr(badge(w), ==, "INSERT");
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_mode, "vim-mode-insert"));
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_ruler, "vim-mode-insert"));
    g_assert_false(gtk_widget_has_css_class(st->vim_sl_mode, "vim-mode-normal"));
    g_assert_false(gtk_widget_has_css_class(st->vim_sl_ruler, "vim-mode-normal"));
    g_assert_true(vim_is_inserting(&w->tab[0]));
    g_assert_false(st->emacs_block_on);
    /* Ctrl+O: Normal for one command, "(insert)" in the label */
    key(w, GDK_KEY_o, GDK_CONTROL_MASK);
    g_assert_cmpstr(badge(w), ==, "(INSERT)");
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_mode, "vim-mode-normal"));
    g_assert_false(vim_is_inserting(&w->tab[0]));
    keys(w, "l"); /* the command done: Insert again */
    g_assert_cmpstr(badge(w), ==, "INSERT");
    /* Ctrl+O i: Insert mode still labelled "(insert)" */
    key(w, GDK_KEY_o, GDK_CONTROL_MASK);
    keys(w, "i");
    g_assert_cmpstr(badge(w), ==, "(INSERT)");
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_mode, "vim-mode-insert"));
    vim_engine_reset(st->vim);
    keys(w, "i");
    g_assert_cmpstr(badge(w), ==, "INSERT");
    key(w, GDK_KEY_Escape, 0);
    g_assert_cmpstr(badge(w), ==, "NORMAL");
    g_assert_true(st->emacs_block_on);
    /* Replace: overwrite in the view */
    key(w, GDK_KEY_R, GDK_SHIFT_MASK);
    g_assert_cmpstr(badge(w), ==, "REPLACE");
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_mode, "vim-mode-replace"));
    g_assert_true(gtk_text_view_get_overwrite(v));
    g_assert_true(vim_is_inserting(&w->tab[0]));
    key(w, GDK_KEY_Escape, 0);
    g_assert_false(gtk_text_view_get_overwrite(v));
    /* Visual modes */
    key(w, GDK_KEY_v, 0);
    g_assert_cmpstr(badge(w), ==, "VISUAL");
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_mode, "vim-mode-visual"));
    key(w, GDK_KEY_V, GDK_SHIFT_MASK);
    g_assert_cmpstr(badge(w), ==, "V-LINE");
    key(w, GDK_KEY_v, GDK_CONTROL_MASK);
    g_assert_cmpstr(badge(w), ==, "V-BLOCK");
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_ruler, "vim-mode-visual"));
    key(w, GDK_KEY_Escape, 0);
    /* operator pending, showcmd */
    keys(w, "2d");
    g_assert_cmpstr(badge(w), ==, "O-PENDING");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(st->vim_sl_showcmd)), ==, "2d");
    key(w, GDK_KEY_Escape, 0);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(st->vim_sl_showcmd)), ==, "");
    /* recording */
    keys(w, "qa");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(st->vim_sl_showcmd)), ==, "recording @a  ");
    keys(w, "2");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(st->vim_sl_showcmd)), ==, "recording @a  2");
    key(w, GDK_KEY_Escape, 0);
    keys(w, "q");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(st->vim_sl_showcmd)), ==, "");
    /* command line */
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    g_assert_cmpstr(badge(w), ==, "COMMAND");
    g_assert_true(gtk_widget_has_css_class(st->vim_sl_mode, "vim-mode-command"));
    g_assert_true(entry_focused(w, 0));
    g_assert_true(gtk_widget_get_visible(st->vim_cl_prompt));
    g_assert_false(gtk_widget_get_visible(st->vim_cl_echo));
    /* the engine leaving it by itself: the entry hides */
    vim_engine_cmdline_cancel(st->vim);
    g_assert_cmpstr(badge(w), ==, "NORMAL");
    g_assert_false(gtk_widget_get_visible(st->vim_cl_entry));
    g_assert_false(gtk_widget_get_visible(st->vim_cl_prompt));
    g_assert_true(gtk_widget_get_visible(st->vim_cl_echo));
    g_assert_true(focus(w) == w->tab[0].view);
    /* keys the engine does not take */
    g_assert_false(key(w, GDK_KEY_Shift_L, GDK_SHIFT_MASK));
    g_assert_false(key(w, GDK_KEY_F1, 0));
    /* activate again: back to Normal */
    key(w, GDK_KEY_i, 0);
    vim_activate(&w->tab[0]);
    g_assert_cmpstr(badge(w), ==, "NORMAL");
    /* deactivate */
    key(w, GDK_KEY_R, GDK_SHIFT_MASK);
    vim_deactivate(&w->tab[0]);
    g_assert_null(st->vim);
    g_assert_false(gtk_widget_get_visible(st->vim_statusline));
    g_assert_false(gtk_text_view_get_overwrite(v));
    g_assert_false(key(w, GDK_KEY_x, 0));
    g_assert_false(vim_is_inserting(&w->tab[0]));
    text_is(w, "one two\nthree");
    vim_deactivate(&w->tab[0]); /* twice: nothing */
    world_free(w);
}

static void test_echo(void) {
    if (no_display()) return;
    World* w = world_new(NULL, "abc");
    EditorModeState* st = &w->st[0];
    vim_echo(NULL, "x");
    vim_echo_error(NULL, "x");
    st->diag_shown = TRUE;
    vim_echo(&w->tab[0], "hello");
    echo_is(w, "hello", FALSE);
    g_assert_false(st->diag_shown);
    g_assert_false(st->vim_echo_sticky);
    vim_echo_error(&w->tab[0], "E1: bad");
    echo_is(w, "E1: bad", TRUE);
    vim_echo(&w->tab[0], NULL);
    echo_is(w, "", FALSE);
    /* a diagnostic shown in the echo area loses its classes */
    gtk_widget_add_css_class(st->vim_cl_echo, "editor-diag-error");
    vim_echo(&w->tab[0], "x");
    g_assert_false(gtk_widget_has_css_class(st->vim_cl_echo, "editor-diag-error"));
    /* a listing (several lines) stays until the next key */
    vim_activate(&w->tab[0]);
    vim_echo(&w->tab[0], "a\nb");
    g_assert_true(st->vim_echo_sticky);
    key(w, GDK_KEY_l, 0);
    echo_is(w, "", FALSE);
    g_assert_false(st->vim_echo_sticky);
    vim_echo(&w->tab[0], "one line");
    key(w, GDK_KEY_l, 0);
    echo_is(w, "one line", FALSE);
    /* the engine's messages */
    keys(w, "u");
    echo_is(w, "Already at oldest change", TRUE);
    keys(w, "n");
    echo_is(w, "E35: No previous regular expression", TRUE);
    /* a tab without mode state, a state without widgets */
    w->tab[0].mode_state = NULL;
    vim_echo(&w->tab[0], "ignored");
    w->tab[0].mode_state = st;
    echo_is(w, "E35: No previous regular expression", TRUE);
    EditorModeState bare = {0};
    bare.diag_shown = TRUE;
    w->tab[0].mode_state = &bare;
    vim_echo(&w->tab[0], "ignored");
    g_assert_false(bare.diag_shown);
    w->tab[0].mode_state = st;
    world_free(w);
}

static void test_getters(void) {
    if (no_display()) return;
    World* w = world_new(NULL, "abc def");
    EditorTab* t = &w->tab[0];
    g_assert_true(vim_autoread_enabled(NULL));
    g_assert_false(vim_fixeol_enabled(NULL));
    g_assert_true(vim_autoread_enabled(t));
    g_assert_false(vim_fixeol_enabled(t));
    t->mode_state = NULL;
    g_assert_true(vim_autoread_enabled(t));
    g_assert_false(vim_fixeol_enabled(t));
    g_assert_false(vim_is_inserting(t));
    g_assert_false(vim_claims_key(t, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_false(vim_cancel_pending(t));
    vim_deactivate(t);
    vim_free(t);
    t->mode_state = &w->st[0];
    /* the cursor: the buffer's without an engine */
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(w->buffer, &it, 7);
    gtk_text_buffer_place_cursor(w->buffer, &it);
    vim_cursor_get(t, &it);
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 7);
    t->mode_state = NULL;
    vim_cursor_get(t, &it);
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 7);
    t->mode_state = &w->st[0];
    /* the engine's: Normal mode stays on the last character */
    vim_activate(t);
    vim_cursor_get(t, &it);
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 6);
    keys(w, "0");
    vim_cursor_get(t, &it);
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 0);
    /* the options */
    VimOptions* o = vim_engine_options(w->st[0].vim);
    o->autoread = FALSE;
    o->fixendofline = TRUE;
    g_assert_false(vim_autoread_enabled(t));
    g_assert_true(vim_fixeol_enabled(t));
    o->autoread = TRUE;
    o->fixendofline = FALSE;
    g_assert_true(vim_autoread_enabled(t));
    g_assert_false(vim_fixeol_enabled(t));
    /* claimed keys: Ctrl+R always, Ctrl+T in Insert, Ctrl alone */
    g_assert_true(vim_claims_key(t, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_true(vim_claims_key(t, GDK_KEY_R, GDK_CONTROL_MASK));
    g_assert_false(vim_claims_key(t, GDK_KEY_r, 0));
    g_assert_false(vim_claims_key(t, GDK_KEY_r, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_false(vim_claims_key(t, GDK_KEY_r, GDK_CONTROL_MASK | GDK_ALT_MASK));
    g_assert_false(vim_claims_key(t, GDK_KEY_t, GDK_CONTROL_MASK));
    g_assert_false(vim_claims_key(t, GDK_KEY_x, GDK_CONTROL_MASK));
    keys(w, "i");
    g_assert_true(vim_claims_key(t, GDK_KEY_t, GDK_CONTROL_MASK));
    g_assert_true(vim_claims_key(t, GDK_KEY_T, GDK_CONTROL_MASK));
    g_assert_false(vim_claims_key(t, GDK_KEY_w, GDK_CONTROL_MASK));
    key(w, GDK_KEY_Escape, 0);
    keys(w, "R");
    g_assert_true(vim_claims_key(t, GDK_KEY_t, GDK_CONTROL_MASK));
    key(w, GDK_KEY_Escape, 0);
    /* cancel pending: the engine's keys, Ctrl+W */
    g_assert_false(vim_cancel_pending(t));
    keys(w, "d");
    vim_echo(t, "keep");
    g_assert_true(vim_cancel_pending(t));
    echo_is(w, "", FALSE);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w->st[0].vim_sl_showcmd)), ==, "");
    keys(w, "x");
    text_is(w, "bc def"); /* the d was dropped */
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    g_assert_true(w->st[0].vim_ctrl_w);
    g_assert_true(vim_cancel_pending(t));
    g_assert_false(w->st[0].vim_ctrl_w);
    echo_is(w, "", FALSE);
    world_free(w);
}

static void test_set(void) {
    if (no_display()) return;
    World* w = world_new(NULL, "abc");
    EditorTab* t = &w->tab[0];
    GtkTextView* v = GTK_TEXT_VIEW(t->view);
    vim_activate(t);
    /* number: the line numbers are off in the view; toggled by the real
     * editor_toggle_line_numbers() */
    diff_gutter_attach(t->view, TRUE);
    g_assert_false(diff_gutter_get_line_numbers(t->view));
    ex(w, "set nu");
    g_assert_true(diff_gutter_get_line_numbers(t->view));
    ex(w, "set number"); /* on: kept */
    g_assert_true(diff_gutter_get_line_numbers(t->view));
    ex(w, "set nonu");
    g_assert_false(diff_gutter_get_line_numbers(t->view));
    ex(w, "set nonumber");
    g_assert_false(diff_gutter_get_line_numbers(t->view));
    ex(w, "set nu!");
    g_assert_true(diff_gutter_get_line_numbers(t->view));
    ex(w, "set number!");
    g_assert_false(diff_gutter_get_line_numbers(t->view));
    ex(w, "set invnumber");
    g_assert_true(diff_gutter_get_line_numbers(t->view));
    ex(w, "set invnu");
    g_assert_false(diff_gutter_get_line_numbers(t->view));
    ex(w, "set nu?");
    echo_is(w, "  nonumber", FALSE);
    ex(w, "set number?");
    echo_is(w, "  nonumber", FALSE);
    events_are("");
    /* colorcolumn */
    ex(w, "set cc");
    echo_is(w, "  colorcolumn=", FALSE);
    ex(w, "set cc=80");
    g_assert_cmpint(color_column_get(t->view), ==, 80);
    ex(w, "set cc?");
    echo_is(w, "  colorcolumn=80", FALSE);
    ex(w, "set colorcolumn=1000");
    g_assert_cmpint(color_column_get(t->view), ==, 1000);
    ex(w, "set colorcolumn");
    echo_is(w, "  colorcolumn=1000", FALSE);
    ex(w, "set colorcolumn?");
    echo_is(w, "  colorcolumn=1000", FALSE);
    ex(w, "set cc=1");
    g_assert_cmpint(color_column_get(t->view), ==, 1);
    static const gchar* const BAD[] = {"set cc=0", "set cc=1001", "set cc=abc", "set cc=5x", "set cc=-3"};
    for (guint i = 0; i < G_N_ELEMENTS(BAD); i++) {
        vim_echo(t, "");
        ex(w, BAD[i]);
        echo_is(w, "E474: Invalid argument: colorcolumn (one column, 1 to 1000)", TRUE);
        g_assert_cmpint(color_column_get(t->view), ==, 1);
    }
    ex(w, "set cc=");
    g_assert_cmpint(color_column_get(t->view), ==, 0);
    echo_is(w, "", FALSE);
    /* other names than cc: engine options */
    ex(w, "set ccx");
    g_assert_cmpint(color_column_get(t->view), ==, 0);
    ex(w, "set c=3");
    g_assert_cmpint(color_column_get(t->view), ==, 0);
    /* wrap */
    ex(w, "set wrap");
    g_assert_cmpint(gtk_text_view_get_wrap_mode(v), ==, GTK_WRAP_WORD_CHAR);
    ex(w, "set nowrap");
    g_assert_cmpint(gtk_text_view_get_wrap_mode(v), ==, GTK_WRAP_NONE);
    ex(w, "set wrap!");
    g_assert_cmpint(gtk_text_view_get_wrap_mode(v), ==, GTK_WRAP_WORD_CHAR);
    ex(w, "set invwrap");
    g_assert_cmpint(gtk_text_view_get_wrap_mode(v), ==, GTK_WRAP_NONE);
    gtk_text_view_set_wrap_mode(v, GTK_WRAP_CHAR);
    ex(w, "set wrap!");
    g_assert_cmpint(gtk_text_view_get_wrap_mode(v), ==, GTK_WRAP_NONE);
    /* an engine option; an unknown one */
    ex(w, "set noautoread");
    g_assert_false(vim_autoread_enabled(t));
    ex(w, "set nosuchoption");
    echo_is(w, "E518: Unknown option: nosuchoption", TRUE);
    /* line numbers shown */
    diff_gutter_set_line_numbers(t->view, 0);
    g_assert_true(diff_gutter_get_line_numbers(t->view));
    ex(w, "set nu");
    g_assert_true(diff_gutter_get_line_numbers(t->view));
    ex(w, "set nonu");
    g_assert_false(diff_gutter_get_line_numbers(t->view));
    ex(w, "set nu!");
    g_assert_true(diff_gutter_get_line_numbers(t->view));
    ex(w, "set nu?");
    echo_is(w, "  number", FALSE);
    events_are("");
    world_free(w);
}

static void test_files(void) {
    if (no_display()) return;
    World* w = world_new(NULL, "one\ntwo");
    EditorTab* t = &w->tab[0];
    vim_activate(t);
    /* no file name */
    ex(w, "w");
    echo_is(w, "E32: No file name", TRUE);
    events_are("");
    gchar* dir = g_dir_make_tmp("test-vim-XXXXXX", NULL);
    gchar* cmd = g_strdup_printf("w %s/new.txt", dir);
    ex(w, cmd);
    g_free(cmd);
    events_are("[save ?]"); /* (written by save as: the files changed) */
    saved_as(w, dir, "new.txt", "one\ntwo\n");
    ex(w, "saveas");
    echo_is(w, "E471: Argument required", TRUE);
    ex(w, "saveas b.txt"); /* by the file's folder */
    events_are("[save ?]");
    saved_as(w, dir, "b.txt", "one\ntwo\n");
    /* with a path (the real save writes it) */
    gchar* a_path = g_build_filename(dir, "a.txt", NULL);
    g_free(t->path);
    t->path = g_strdup(a_path);
    editor_watch_retarget(t); /* (save as watched the file written) */
    g_free(t->name);
    t->name = g_strdup("a.txt");
    t->final_break = NULL; /* (set by the write: Vim's fixeol) */
    w->app->last_focused_editor = NULL;
    ex(w, "w");
    events_are("[save t0]");
    g_assert_true(w->app->last_focused_editor == t);
    echo_is(w, "\"a.txt\" 2L, 8B written", FALSE);
    gchar* written = NULL;
    g_assert_true(g_file_get_contents(a_path, &written, NULL, NULL));
    g_assert_cmpstr(written, ==, "one\ntwo\n");
    g_free(written);
    t->final_break = "\r\n";
    ex(w, "w!");
    echo_is(w, "\"a.txt\" 2L, 9B written", FALSE);
    events_are("[save t0]");
    t->final_break = NULL;
    /* in a folder that does not exist: not written, the buffer still modified */
    g_free(t->path);
    t->path = g_strdup("/nonexistent/dir/a.txt");
    editor_watch_retarget(t);
    gtk_text_buffer_set_modified(w->buffer, TRUE);
    ex(w, "write");
    echo_is(w, "E212: Cannot open file for writing: /nonexistent/dir/a.txt", TRUE);
    events_are("");
    g_free(t->path);
    t->path = g_strdup(a_path);
    editor_watch_retarget(t);
    ex(w, "wall");
    events_are("[save t0]");
    /* update: only when modified */
    ex(w, "update");
    events_are("");
    gtk_text_buffer_set_modified(w->buffer, TRUE);
    ex(w, "update");
    events_are("[save t0]");
    /* an empty file (no final line break: the write set one) */
    replace_text(w, "");
    t->final_break = NULL;
    ex(w, "w");
    echo_is(w, "\"a.txt\" 0L, 0B written", FALSE);
    events_are("[save t0]");
    replace_text(w, "x");
    gtk_text_buffer_set_modified(w->buffer, FALSE);
    /* quit: closed from the main loop (the real editor_close_tab(): it asks
     * for the buffer made modified meanwhile, answered Cancel) */
    ex(w, "q");
    events_are("");
    idle_asking(w);
    events_are("[close a.txt]");
    gtk_text_buffer_set_modified(w->buffer, TRUE);
    ex(w, "q");
    echo_is(w, "E37: No write since last change (add ! to override)", TRUE);
    ex(w, "close");
    echo_is(w, "E37: No write since last change (add ! to override)", TRUE);
    idle();
    events_are("");
    /* a buffer tab (no file) closes */
    t->is_buffer = TRUE;
    ex(w, "qall");
    idle_asking(w);
    events_are("[close a.txt]");
    t->is_buffer = FALSE;
    g_assert_true(gtk_text_buffer_get_modified(w->buffer));
    ex(w, "q!");
    g_assert_false(gtk_text_buffer_get_modified(w->buffer));
    idle_asking(w);
    events_are("[close a.txt]");
    /* closed in the meantime: nothing */
    ex(w, "q");
    w->app->editors = g_list_remove(w->app->editors, t);
    idle();
    events_are("");
    w->app->editors = g_list_append(w->app->editors, t);
    /* wq / x */
    ex(w, "x");
    idle_asking(w);
    events_are("[close a.txt]");
    ex(w, "wq");
    idle_asking(w);
    events_are("[save t0][close a.txt]");
    gtk_text_buffer_set_modified(w->buffer, TRUE);
    ex(w, "xit");
    idle_asking(w);
    events_are("[save t0][close a.txt]");
    gtk_text_buffer_set_modified(w->buffer, TRUE);
    ex(w, "xall");
    idle_asking(w);
    events_are("[save t0][close a.txt]");
    ex(w, "wqall");
    idle_asking(w);
    events_are("[save t0][close a.txt]");
    /* not written: not closed */
    g_free(t->path);
    t->path = g_strdup("/nonexistent/dir/a.txt");
    editor_watch_retarget(t);
    gtk_text_buffer_set_modified(w->buffer, TRUE);
    ex(w, "wq");
    idle_asking(w);
    events_are("");
    echo_is(w, "E212: Cannot open file for writing: /nonexistent/dir/a.txt", TRUE);
    cmd = g_strdup_printf("wq %s/c.txt", dir);
    ex(w, cmd);
    g_free(cmd);
    idle_asking(w);
    events_are("[save t0][close c.txt]"); /* (save as: the files changed) */
    saved_as(w, dir, "c.txt", "x\n");
    g_unlink(a_path);
    g_free(a_path);
    g_rmdir(dir);
    g_free(dir);
    g_free(t->path);
    t->path = g_strdup("/nonexistent/dir/a.txt");
    editor_watch_retarget(t);
    /* split (the real editor_split_tab(): t0's notebook in the editor panel) */
    in_panel(w);
    ex(w, "split");
    events_are("");
    idle();
    events_are("[split t0 down]");
    ex(w, "vsplit");
    idle();
    events_are("[split t0 right]");
    ex(w, "split other.txt");
    echo_is(w, "E488: Trailing characters (the split view shows this file)", TRUE);
    idle();
    events_are("");
    ex(w, "split");
    w->app->editors = g_list_remove(w->app->editors, t);
    idle();
    events_are("");
    w->app->editors = g_list_append(w->app->editors, t);
    /* only (the real editor_close_other_views()): none; two views made by
     * the editor, closed */
    vim_echo(t, "");
    ex(w, "only");
    events_are("");
    echo_is(w, "Already only one window", FALSE);
    editor_add_view(w->app, t, GTK_NOTEBOOK(w->ed_nb));
    editor_add_view(w->app, t, GTK_NOTEBOOK(w->ed_nb));
    g_assert_cmpuint(g_list_length(w->app->editors), ==, 3);
    gtk_widget_grab_focus(t->view); /* (the engine back in t0's view) */
    w->app->last_focused_editor = t;
    vim_echo(t, "");
    ex(w, "only");
    events_are("");
    echo_is(w, "", FALSE);
    g_assert_null(made_view(w));
    /* edit */
    gtk_text_buffer_set_modified(w->buffer, TRUE);
    ex(w, "e");
    echo_is(w, "E37: No write since last change (add ! to override)", TRUE);
    ex(w, "e other.txt");
    events_are("[open other.txt /nonexistent/dir/other.txt]");
    ex(w, "e sub/x.c");
    events_are("[open x.c /nonexistent/dir/sub/x.c]");
    ex(w, "e /abs/y.txt");
    events_are("[open y.txt /abs/y.txt]");
    g_free(t->path);
    t->path = NULL;
    ex(w, "e z.txt");
    events_are("[open z.txt /base/z.txt]");
    /* tabs: the notebook of the tab's page steps */
    GtkWidget* nb = g_object_ref_sink(gtk_notebook_new());
    for (gint i = 0; i < 3; i++) gtk_notebook_append_page(GTK_NOTEBOOK(nb), gtk_label_new("p"), NULL);
    t->container = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), 1);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), 1);
    ex(w, "tabnext");
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)), ==, 2);
    ex(w, "tabprevious");
    ex(w, "tabprevious");
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)), ==, 0);
    events_are("");
    t->container = NULL;
    g_object_unref(nb);
    /* unknown; known to the engine but not done here */
    ex(w, "nosuch");
    echo_is(w, "E492: Not an editor command: nosuch", TRUE);
    events_are("");
    vim_echo(t, "");
    ex(w, "enew");
    echo_is(w, "E492: Not an editor command", TRUE);
    vim_echo(t, "");
    ex(w, "help");
    echo_is(w, "E492: Not an editor command", TRUE);
    events_are("");
    world_free(w);
}

static void test_cmdline(void) {
    if (no_display()) return;
    World* w = world_new(NULL, "alpha beta\ngamma");
    EditorTab* t = &w->tab[0];
    EditorModeState* st = &w->st[0];
    vim_activate(t);
    /* the prompt; Escape */
    key(w, GDK_KEY_slash, 0);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(st->vim_cl_prompt)), ==, "/");
    g_assert_true(entry_focused(w, 0));
    g_assert_true(cl_key(w, GDK_KEY_Tab, 0)); /* no completion in a search */
    g_assert_cmpstr(cl_text(w), ==, "");
    g_assert_false(gtk_widget_get_visible(st->vim_wild_label));
    cl_type(w, "gam");
    g_assert_true(cl_key(w, GDK_KEY_Escape, 0));
    g_assert_false(gtk_widget_get_visible(st->vim_cl_entry));
    g_assert_true(focus(w) == t->view);
    g_assert_cmpstr(badge(w), ==, "NORMAL");
    g_assert_cmpint(cursor(w), ==, 0);
    /* Enter submits */
    key(w, GDK_KEY_slash, 0);
    cl_type(w, "gam");
    g_signal_emit_by_name(st->vim_cl_entry, "activate");
    g_assert_cmpint(cursor(w), ==, 11);
    /* Ctrl+C, Ctrl+[ cancel; BackSpace on an empty line cancels */
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(st->vim_cl_prompt)), ==, ":");
    g_assert_true(cl_key(w, GDK_KEY_c, GDK_CONTROL_MASK));
    g_assert_false(gtk_widget_get_visible(st->vim_cl_entry));
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    g_assert_true(cl_key(w, GDK_KEY_bracketleft, GDK_CONTROL_MASK));
    g_assert_false(gtk_widget_get_visible(st->vim_cl_entry));
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    cl_type(w, "x");
    g_assert_false(cl_key(w, GDK_KEY_BackSpace, 0));
    g_assert_false(cl_key(w, GDK_KEY_c, 0));
    g_assert_false(cl_key(w, GDK_KEY_bracketleft, 0));
    g_assert_true(gtk_widget_get_visible(st->vim_cl_entry));
    cl_type(w, "");
    g_assert_true(cl_key(w, GDK_KEY_BackSpace, 0));
    g_assert_false(gtk_widget_get_visible(st->vim_cl_entry));
    /* losing the focus cancels */
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    cl_type(w, "set nu");
    gtk_widget_grab_focus(t->view);
    g_assert_false(gtk_widget_get_visible(st->vim_cl_entry));
    g_assert_cmpstr(badge(w), ==, "NORMAL");
    events_are("");
    /* Ctrl+U clears */
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    cl_type(w, "abc");
    g_assert_true(cl_key(w, GDK_KEY_u, GDK_CONTROL_MASK));
    g_assert_cmpstr(cl_text(w), ==, "");
    g_assert_true(gtk_widget_get_visible(st->vim_cl_entry));
    /* Tab: one match completes */
    cl_type(w, "tabn");
    g_assert_true(cl_key(w, GDK_KEY_Tab, 0));
    g_assert_cmpstr(cl_text(w), ==, "tabnext");
    g_assert_cmpint(gtk_editable_get_position(GTK_EDITABLE(st->vim_cl_entry)), ==, 7);
    g_assert_null(st->vim_wild);
    /* several: the wildmenu replaces the status line, Tab cycles */
    cl_type(w, "w");
    g_assert_true(cl_key(w, GDK_KEY_Tab, 0));
    g_assert_nonnull(st->vim_wild);
    gint n = (gint)g_strv_length(st->vim_wild);
    g_assert_cmpint(n, >, 1);
    g_assert_cmpstr(st->vim_wild_orig, ==, "w");
    g_assert_cmpint(st->vim_wild_index, ==, 0);
    gchar* first = g_strdup(st->vim_wild[0]);
    g_assert_cmpstr(cl_text(w), ==, first);
    for (GtkWidget* c = gtk_widget_get_first_child(st->vim_statusline); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        g_assert_cmpint(gtk_widget_get_visible(c), ==, c == st->vim_wild_label);
    }
    const gchar* shown = gtk_label_get_label(GTK_LABEL(st->vim_wild_label));
    g_assert_nonnull(strstr(shown, "<span background="));
    g_assert_nonnull(strstr(shown, first));
    g_assert_true(cl_key(w, GDK_KEY_Tab, 0));
    g_assert_cmpint(st->vim_wild_index, ==, 1);
    g_assert_cmpstr(cl_text(w), ==, st->vim_wild[1]);
    g_assert_true(cl_key(w, GDK_KEY_ISO_Left_Tab, GDK_SHIFT_MASK));
    g_assert_cmpint(st->vim_wild_index, ==, 0);
    g_assert_true(cl_key(w, GDK_KEY_Tab, GDK_SHIFT_MASK));
    g_assert_cmpint(st->vim_wild_index, ==, -1);
    g_assert_cmpstr(cl_text(w), ==, "w"); /* back to the text typed */
    g_assert_true(cl_key(w, GDK_KEY_Tab, GDK_SHIFT_MASK));
    g_assert_cmpint(st->vim_wild_index, ==, n - 1);
    g_assert_true(cl_key(w, GDK_KEY_Tab, 0));
    g_assert_cmpint(st->vim_wild_index, ==, -1);
    g_assert_true(cl_key(w, GDK_KEY_Tab, 0));
    g_assert_cmpint(st->vim_wild_index, ==, 0);
    g_free(first);
    /* typing ends it: the status line comes back */
    cl_type(w, "set");
    g_assert_null(st->vim_wild);
    g_assert_null(st->vim_wild_orig);
    for (GtkWidget* c = gtk_widget_get_first_child(st->vim_statusline); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        g_assert_cmpint(gtk_widget_get_visible(c), ==, c != st->vim_wild_label);
    }
    /* completing an argument keeps the text before it */
    cl_type(w, "set nu");
    cl_key(w, GDK_KEY_Tab, 0);
    g_assert_true(g_str_has_prefix(cl_text(w), "set nu"));
    /* history: commands run, by prefix, Up / Down / Ctrl+P / Ctrl+N */
    cl_key(w, GDK_KEY_Escape, 0);
    ex(w, "set cc=10");
    ex(w, "set cc=20");
    ex(w, "noh");
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    g_assert_true(cl_key(w, GDK_KEY_Up, 0));
    g_assert_cmpstr(cl_text(w), ==, "noh");
    g_assert_cmpint(gtk_editable_get_position(GTK_EDITABLE(st->vim_cl_entry)), ==, 3);
    g_assert_true(cl_key(w, GDK_KEY_p, GDK_CONTROL_MASK));
    g_assert_cmpstr(cl_text(w), ==, "set cc=20");
    g_assert_true(cl_key(w, GDK_KEY_n, GDK_CONTROL_MASK));
    g_assert_cmpstr(cl_text(w), ==, "noh");
    g_assert_false(cl_key(w, GDK_KEY_p, 0));
    cl_type(w, "se");
    g_assert_null(st->vim_hist_prefix);
    g_assert_true(cl_key(w, GDK_KEY_Up, 0));
    g_assert_cmpstr(st->vim_hist_prefix, ==, "se");
    g_assert_cmpstr(cl_text(w), ==, "set cc=20");
    g_assert_true(cl_key(w, GDK_KEY_Up, 0));
    g_assert_cmpstr(cl_text(w), ==, "set cc=10");
    g_assert_true(cl_key(w, GDK_KEY_Down, 0));
    g_assert_cmpstr(cl_text(w), ==, "set cc=20");
    g_assert_cmpstr(st->vim_hist_prefix, ==, "se");
    /* a history step ends the wildmenu */
    cl_type(w, "w");
    cl_key(w, GDK_KEY_Tab, 0);
    g_assert_nonnull(st->vim_wild);
    cl_key(w, GDK_KEY_Up, 0);
    g_assert_null(st->vim_wild);
    /* reopening drops the prefix */
    cl_key(w, GDK_KEY_Escape, 0);
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    g_assert_null(st->vim_hist_prefix);
    /* Ctrl+R {register}: its text, one line */
    cl_key(w, GDK_KEY_Escape, 0);
    keys(w, "gg");
    keys(w, "yw");
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    cl_type(w, "s/");
    gtk_editable_set_position(GTK_EDITABLE(st->vim_cl_entry), -1);
    g_assert_true(cl_key(w, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_true(st->vim_cl_ctrl_r);
    g_assert_true(cl_key(w, GDK_KEY_quotedbl, GDK_SHIFT_MASK));
    g_assert_false(st->vim_cl_ctrl_r);
    g_assert_cmpstr(cl_text(w), ==, "s/alpha"); /* trailing blanks dropped */
    g_assert_cmpint(gtk_editable_get_position(GTK_EDITABLE(st->vim_cl_entry)), ==, 7);
    cl_key(w, GDK_KEY_Escape, 0);
    keys(w, "yy");
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    cl_key(w, GDK_KEY_r, GDK_CONTROL_MASK);
    cl_key(w, GDK_KEY_0, 0);
    g_assert_cmpstr(cl_text(w), ==, "alpha beta"); /* the line break dropped */
    /* an empty register, a modifier alone */
    cl_type(w, "");
    cl_key(w, GDK_KEY_r, GDK_CONTROL_MASK);
    g_assert_true(cl_key(w, GDK_KEY_z, 0));
    g_assert_cmpstr(cl_text(w), ==, "");
    cl_key(w, GDK_KEY_r, GDK_CONTROL_MASK);
    g_assert_true(cl_key(w, GDK_KEY_Shift_L, GDK_SHIFT_MASK));
    g_assert_false(st->vim_cl_ctrl_r);
    /* Ctrl+R Ctrl+W: the word under the cursor */
    cl_key(w, GDK_KEY_Escape, 0);
    keys(w, "w");
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    cl_key(w, GDK_KEY_r, GDK_CONTROL_MASK);
    g_assert_true(cl_key(w, GDK_KEY_w, GDK_CONTROL_MASK));
    g_assert_cmpstr(cl_text(w), ==, "beta");
    cl_key(w, GDK_KEY_Escape, 0);
    keys(w, "l");
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    cl_type(w, "x ");
    gtk_editable_set_position(GTK_EDITABLE(st->vim_cl_entry), -1);
    cl_key(w, GDK_KEY_r, GDK_CONTROL_MASK);
    cl_key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    g_assert_cmpstr(cl_text(w), ==, "x beta"); /* from the word start */
    /* without an engine: nothing */
    cl_key(w, GDK_KEY_Escape, 0);
    vim_deactivate(t);
    g_assert_false(cl_key(w, GDK_KEY_Escape, 0));
    cl_type(w, "abc");
    g_signal_emit_by_name(st->vim_cl_entry, "activate");
    world_free(w);
}

static void test_window_keys(void) {
    if (no_display()) return;
    World* w = world_new("/nonexistent/a.txt", "abc");
    EditorTab* t = &w->tab[0];
    EditorModeState* st = &w->st[0];
    in_panel(w); /* (splits) */
    vim_activate(t);
    /* Ctrl+W: only in Normal mode with nothing pending */
    keys(w, "d");
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    g_assert_false(st->vim_ctrl_w);
    key(w, GDK_KEY_Escape, 0);
    keys(w, "i");
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    g_assert_false(st->vim_ctrl_w);
    key(w, GDK_KEY_Escape, 0);
    g_assert_true(key(w, GDK_KEY_w, GDK_CONTROL_MASK));
    g_assert_true(st->vim_ctrl_w);
    echo_is(w, "^W", FALSE);
    /* a modifier alone keeps it */
    g_assert_true(key(w, GDK_KEY_Control_L, GDK_CONTROL_MASK));
    g_assert_true(st->vim_ctrl_w);
    /* split keys, Ctrl held or not */
    g_assert_true(key(w, GDK_KEY_v, 0));
    g_assert_false(st->vim_ctrl_w);
    echo_is(w, "", FALSE);
    idle();
    events_are("[split t0 right]");
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    key(w, GDK_KEY_s, GDK_CONTROL_MASK);
    idle();
    events_are("[split t0 down]");
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    key(w, GDK_KEY_S, GDK_SHIFT_MASK);
    idle();
    events_are("[split t0 down]");
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    key(w, GDK_KEY_V, GDK_CONTROL_MASK);
    idle();
    events_are("[split t0 right]");
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    key(w, GDK_KEY_o, 0);
    events_are("");
    echo_is(w, "Already only one window", FALSE);
    /* q: like :q */
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    key(w, GDK_KEY_q, 0);
    idle_asking(w);
    events_are("[close a.txt]");
    gtk_text_buffer_set_modified(w->buffer, TRUE);
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    key(w, GDK_KEY_q, GDK_CONTROL_MASK);
    echo_is(w, "E37: No write since last change (add ! to override)", TRUE);
    idle();
    events_are("");
    /* Alt: not a split key */
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    g_assert_true(key(w, GDK_KEY_v, GDK_ALT_MASK));
    g_assert_false(st->vim_ctrl_w);
    idle();
    events_are("");
    /* panels, closing the tab */
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    key(w, GDK_KEY_w, 0);
    events_are("[next panel]");
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    key(w, GDK_KEY_W, GDK_SHIFT_MASK);
    events_are("[prev panel]");
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    key(w, GDK_KEY_c, 0);
    events_are("");
    idle_asking(w);
    events_are("[close a.txt]"); /* asks itself, modified or not */
    /* an unknown key ends it */
    key(w, GDK_KEY_w, GDK_CONTROL_MASK);
    vim_echo(t, "^W");
    g_assert_true(key(w, GDK_KEY_z, 0));
    g_assert_false(st->vim_ctrl_w);
    echo_is(w, "", FALSE);
    events_are("");
    text_is(w, "abc");
    /* Ctrl+Space in Insert: completion, not the engine */
    keys(w, "i");
    g_assert_true(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    text_is(w, "abc");
    g_assert_false(key(w, GDK_KEY_space, 0)); /* typed by the view */
    gboolean shifted = key(w, GDK_KEY_space, GDK_CONTROL_MASK | GDK_SHIFT_MASK);
    g_assert_false(shifted); /* not completion: the engine's (none) */
    key(w, GDK_KEY_Escape, 0);
    world_free(w);
}

static void test_shared(void) {
    if (no_display()) return;
    World* w = world_new("/nonexistent/a.txt", "one\ntwo");
    add_view(w, TRUE);
    EditorTab* t0 = &w->tab[0];
    EditorTab* t1 = &w->tab[1];
    vim_activate(t0);
    VimEngine* e = w->st[0].vim;
    vim_activate(t1);
    g_assert_true(w->st[1].vim == e); /* one engine for the buffer */
    g_assert_true(vim_engine_get_host_data(e) == t1);
    /* the focused view hosts it, and shows its state */
    key_on(w, 1, GDK_KEY_i, 0);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w->st[1].vim_sl_mode)), ==, "INSERT");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w->st[0].vim_sl_mode)), ==, "NORMAL");
    gtk_widget_grab_focus(t0->view);
    g_assert_true(vim_engine_get_host_data(e) == t0);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w->st[0].vim_sl_mode)), ==, "INSERT");
    gtk_widget_grab_focus(t1->view);
    g_assert_true(vim_engine_get_host_data(e) == t1);
    key_on(w, 1, GDK_KEY_Escape, 0);
    /* a view of a split file closes without asking (the command line opens
     * in the host view) */
    gtk_widget_grab_focus(t0->view);
    gtk_text_buffer_set_modified(w->buffer, TRUE);
    ex(w, "q");
    g_assert_true(gtk_text_buffer_get_modified(w->buffer));
    idle_asking(w); /* (the other view out of the list: it asks) */
    events_are("[close a.txt]");
    ex(w, "q!");
    g_assert_true(gtk_text_buffer_get_modified(w->buffer)); /* the other view keeps the changes */
    idle_asking(w);
    events_are("[close a.txt]");
    /* activating a view again keeps the shared engine */
    vim_activate(t0);
    g_assert_true(w->st[0].vim == e);
    /* the host view goes: the other one hosts it */
    vim_deactivate(t1);
    g_assert_null(w->st[1].vim);
    g_assert_true(w->st[0].vim == e);
    g_assert_true(vim_engine_get_host_data(e) == t0);
    keys(w, "x");
    text_is(w, "ne\ntwo");
    /* a view that is not the host goes: the host stays */
    vim_activate(t1);
    g_assert_true(w->st[1].vim == e);
    gtk_widget_grab_focus(t0->view);
    g_assert_true(vim_engine_get_host_data(e) == t0);
    vim_free(t1);
    g_assert_null(w->st[1].vim);
    g_assert_true(vim_engine_get_host_data(e) == t0);
    /* three views, the host not the newest: it stays the host */
    add_view(w, TRUE);
    EditorTab* t2 = &w->tab[2];
    vim_activate(t1);
    vim_activate(t2);
    g_assert_true(w->st[2].vim == e);
    gtk_widget_grab_focus(t0->view);
    g_assert_true(vim_engine_get_host_data(e) == t0);
    vim_deactivate(t2);
    g_assert_true(vim_engine_get_host_data(e) == t0);
    /* the host goes: the newest left hosts it */
    vim_activate(t2);
    gtk_widget_grab_focus(t0->view);
    vim_deactivate(t0);
    g_assert_true(vim_engine_get_host_data(e) == t2);
    vim_activate(t0);
    vim_deactivate(t2);
    vim_deactivate(t1);
    g_assert_true(vim_engine_get_host_data(e) == t0);
    /* the last one: a new engine afterwards */
    vim_deactivate(t0);
    g_assert_null(w->st[0].vim);
    g_assert_null(g_object_get_data(G_OBJECT(w->buffer), "vim-shared-engine") );
    vim_activate(t1);
    g_assert_nonnull(w->st[1].vim);
    vim_activate(t0);
    g_assert_true(w->st[0].vim == w->st[1].vim);
    /* vim_free drops the wildmenu and the history prefix */
    key_on(w, 0, GDK_KEY_colon, GDK_SHIFT_MASK);
    cl_type(w, "w");
    cl_key(w, GDK_KEY_Up, 0);
    cl_key(w, GDK_KEY_Tab, 0);
    vim_free(t0);
    g_assert_null(w->st[0].vim_wild);
    g_assert_null(w->st[0].vim_wild_orig);
    g_assert_null(w->st[0].vim_hist_prefix);
    vim_free(t0);
    world_free(w);
}

/* Wait (5 s at most) until the view is laid out and its lines measured */
static gboolean laid_out(World* w) {
    GtkAdjustment* adj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w->tab[0].scroll));
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        if (gtk_adjustment_get_page_size(adj) > 0 &&
            gtk_adjustment_get_upper(adj) > gtk_adjustment_get_page_size(adj) * 2) {
            return TRUE;
        }
        g_usleep(1000);
    }
    return FALSE;
}

/* The main loop run for a while (the view laid out again after a move) */
static void settle(void) {
    gint64 end = g_get_monotonic_time() + G_USEC_PER_SEC / 5;
    while (g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
}

/* The adjustment's value once near target (scroll_to_mark waits for a
 * frame), 5 s at most */
static gdouble value_near(GtkAdjustment* adj, gdouble target) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end && fabs(gtk_adjustment_get_value(adj) - target) > 1.0) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    return gtk_adjustment_get_value(adj);
}

/* The completions shown: "< " when some are hidden before, " >" after */
static void wild_check(EditorModeState* st) {
    gint n = (gint)g_strv_length(st->vim_wild);
    const gchar* shown = gtk_label_get_text(GTK_LABEL(st->vim_wild_label));
    gboolean left = g_str_has_prefix(shown, "< ");
    gboolean right = g_str_has_suffix(shown, " >");
    gchar* body = g_strndup(shown + (left ? 2 : 0), strlen(shown) - (left ? 2 : 0) - (right ? 2 : 0));
    gchar** items = g_strsplit(body, "  ", -1);
    gint k = (gint)g_strv_length(items);
    g_assert_cmpint(k, >, 0);
    /* the items shown are a run of the completions, the current one in it */
    gint first = -1;
    for (gint i = 0; i < n && first < 0; i++) {
        if (g_strcmp0(st->vim_wild[i], items[0]) == 0) first = i;
    }
    g_assert_cmpint(first, >=, 0);
    for (gint i = 0; i < k; i++) g_assert_cmpstr(items[i], ==, st->vim_wild[first + i]);
    g_assert_cmpint(left, ==, first > 0);
    g_assert_cmpint(right, ==, first + k < n);
    if (st->vim_wild_index >= 0) {
        g_assert_cmpint(st->vim_wild_index, >=, first);
        g_assert_cmpint(st->vim_wild_index, <, first + k);
        gchar* hl = g_strdup_printf(">%s</span>", st->vim_wild[st->vim_wild_index]);
        g_assert_nonnull(strstr(gtk_label_get_label(GTK_LABEL(st->vim_wild_label)), hl));
        g_free(hl);
    }
    g_strfreev(items);
    g_free(body);
}

static void test_wildmenu(void) {
    if (no_display()) return;
    World* w = world_new(NULL, "abc");
    EditorModeState* st = &w->st[0];
    vim_activate(&w->tab[0]);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end && gtk_widget_get_width(st->vim_statusline) <= 0) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    if (gtk_widget_get_width(st->vim_statusline) <= 0) {
        g_test_skip("the status line was not laid out");
        world_free(w);
        return;
    }
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    cl_type(w, "");
    cl_key(w, GDK_KEY_Tab, 0);
    g_assert_nonnull(st->vim_wild);
    gint n = (gint)g_strv_length(st->vim_wild);
    g_assert_cmpint(n, >, 20); /* more than the line holds */
    wild_check(st);
    g_assert_false(g_str_has_prefix(gtk_label_get_text(GTK_LABEL(st->vim_wild_label)), "< "));
    g_assert_true(g_str_has_suffix(gtk_label_get_text(GTK_LABEL(st->vim_wild_label)), " >"));
    /* forward to the end, the window following */
    for (gint i = 1; i < n; i++) {
        cl_key(w, GDK_KEY_Tab, 0);
        g_assert_cmpint(st->vim_wild_index, ==, i);
        wild_check(st);
    }
    g_assert_true(g_str_has_prefix(gtk_label_get_text(GTK_LABEL(st->vim_wild_label)), "< "));
    /* the text typed (no current one), then the first again: back left */
    cl_key(w, GDK_KEY_Tab, 0);
    g_assert_cmpint(st->vim_wild_index, ==, -1);
    cl_key(w, GDK_KEY_Tab, 0);
    g_assert_cmpint(st->vim_wild_index, ==, 0);
    wild_check(st);
    g_assert_cmpint(st->vim_wild_first, ==, 0);
    g_assert_false(g_str_has_prefix(gtk_label_get_text(GTK_LABEL(st->vim_wild_label)), "< "));
    /* backward from the end */
    cl_key(w, GDK_KEY_ISO_Left_Tab, GDK_SHIFT_MASK);
    cl_key(w, GDK_KEY_ISO_Left_Tab, GDK_SHIFT_MASK);
    g_assert_cmpint(st->vim_wild_index, ==, n - 1);
    for (gint i = n - 2; i >= 0; i--) {
        cl_key(w, GDK_KEY_ISO_Left_Tab, GDK_SHIFT_MASK);
        g_assert_cmpint(st->vim_wild_index, ==, i);
        wild_check(st);
    }
    world_free(w);
}

static void test_cmdline_text(void) {
    if (no_display()) return;
    World* w = world_new("/nonexistent/dir/a.txt", "alpha beta\ngamma");
    EditorTab* t = &w->tab[0];
    EditorModeState* st = &w->st[0];
    vim_activate(t);
    /* ':' from Visual mode: the range typed, the cursor after it */
    keys(w, "vl");
    key(w, GDK_KEY_colon, GDK_SHIFT_MASK);
    g_assert_cmpstr(cl_text(w), ==, "'<,'>");
    g_assert_cmpint(gtk_editable_get_position(GTK_EDITABLE(st->vim_cl_entry)), ==, 5);
    g_assert_false(gtk_editable_get_selection_bounds(GTK_EDITABLE(st->vim_cl_entry), NULL, NULL));
    g_assert_false(st->vim_cl_setting);
    cl_key(w, GDK_KEY_Escape, 0);
    key(w, GDK_KEY_Escape, 0);
    /* the file name the engine shows: the path */
    key(w, GDK_KEY_g, GDK_CONTROL_MASK);
    g_assert_true(g_str_has_prefix(gtk_label_get_text(GTK_LABEL(st->vim_cl_echo)), "\"/nonexistent/dir/a.txt\""));
    g_free(t->path);
    t->path = NULL;
    key(w, GDK_KEY_g, GDK_CONTROL_MASK);
    g_assert_true(g_str_has_prefix(gtk_label_get_text(GTK_LABEL(st->vim_cl_echo)), "\"a.txt\""));
    /* a search typed moves the cursor; Ctrl+U takes it back */
    gint origin = cursor(w);
    key(w, GDK_KEY_slash, 0);
    cl_type(w, "gam");
    g_assert_cmpint(cursor(w), ==, 11);
    cl_key(w, GDK_KEY_u, GDK_CONTROL_MASK);
    g_assert_cmpint(cursor(w), ==, origin);
    cl_key(w, GDK_KEY_Escape, 0);
    world_free(w);
}

static void test_disk_changed(void) {
    if (no_display()) return;
    gchar* dir = g_dir_make_tmp("test_editor_vim-XXXXXX", NULL);
    gchar* path = g_build_filename(dir, "a.txt", NULL);
    g_file_set_contents(path, "one\ntwo\n", -1, NULL);
    World* w = world_new(path, "one\ntwo");
    EditorTab* t = &w->tab[0];
    t->final_break = "\n";
    vim_activate(t);
    editor_watch_record(t);
    ex(w, "w");
    events_are("[save t0]");
    /* changed on disk: :w refuses, :w! writes */
    g_file_set_contents(path, "one\nTWO and more\n", -1, NULL);
    ex(w, "w");
    events_are("");
    echo_is(w, "WARNING: The file has been changed since reading it!!! (use :w! to override)", TRUE);
    ex(w, "w!");
    events_are("[save t0]");
    echo_is(w, "\"a.txt\" 2L, 8B written", FALSE);
    /* (written: the disk matches; changed again) */
    g_file_set_contents(path, "changed again\n", -1, NULL);
    ex(w, "wq");
    idle();
    events_are("");
    ex(w, "wq!");
    idle_asking(w);
    events_are("[save t0][close a.txt]");
    editor_watch_free(w->app);
    world_free(w);
    g_unlink(path);
    g_rmdir(dir);
    g_free(path);
    g_free(dir);
}

static void test_scroll(void) {
    if (no_display()) return;
    GString* text = g_string_new(NULL);
    for (gint i = 0; i < 60; i++) g_string_append_printf(text, "%sline %d", i > 0 ? "\n" : "", i);
    World* w = world_new(NULL, text->str);
    g_string_free(text, TRUE);
    EditorTab* t = &w->tab[0];
    GtkTextView* v = GTK_TEXT_VIEW(t->view);
    GtkAdjustment* adj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(t->scroll));
    vim_activate(t);
    if (!laid_out(w)) {
        g_test_skip("the view was not laid out");
        world_free(w);
        return;
    }
    GtkTextIter it;
    gint y, h;
    gtk_text_buffer_get_start_iter(w->buffer, &it);
    gtk_text_view_get_line_yrange(v, &it, &y, &h);
    g_assert_cmpint(h, >, 0);
    /* the whole buffer measured: a scroll is then done at once (else it
     * waits, and the next one asked replaces it) */
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end && gtk_adjustment_get_upper(adj) < 60 * h) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    g_assert_cmpfloat(gtk_adjustment_get_upper(adj), >=, 60 * h);
    g_assert_cmpfloat(gtk_adjustment_get_value(adj), ==, 0);
    /* Ctrl+E / Ctrl+Y: one line, counts, clamped at the top */
    key(w, GDK_KEY_e, GDK_CONTROL_MASK);
    g_assert_cmpfloat(gtk_adjustment_get_value(adj), ==, h);
    keys(w, "3");
    key(w, GDK_KEY_e, GDK_CONTROL_MASK);
    g_assert_cmpfloat(gtk_adjustment_get_value(adj), ==, 4 * h);
    key(w, GDK_KEY_y, GDK_CONTROL_MASK);
    g_assert_cmpfloat(gtk_adjustment_get_value(adj), ==, 3 * h);
    keys(w, "9");
    key(w, GDK_KEY_y, GDK_CONTROL_MASK);
    g_assert_cmpfloat(gtk_adjustment_get_value(adj), ==, 0);
    /* clamped at the bottom */
    keys(w, "99");
    key(w, GDK_KEY_e, GDK_CONTROL_MASK);
    gdouble max = gtk_adjustment_get_upper(adj) - gtk_adjustment_get_page_size(adj);
    g_assert_cmpfloat(gtk_adjustment_get_value(adj), ==, max);
    keys(w, "99");
    key(w, GDK_KEY_y, GDK_CONTROL_MASK);
    g_assert_cmpfloat(gtk_adjustment_get_value(adj), ==, 0);
    /* H / L: the first and last lines wholly visible */
    gtk_adjustment_set_value(adj, 10 * h + h / 2);
    while (g_main_context_iteration(NULL, FALSE)) {}
    keys(w, "H");
    vim_cursor_get(t, &it);
    g_assert_cmpint(gtk_text_iter_get_line(&it), ==, 11);
    keys(w, "L");
    vim_cursor_get(t, &it);
    GdkRectangle r;
    gtk_text_view_get_visible_rect(v, &r);
    gint top;
    gtk_text_view_get_line_yrange(v, &it, &top, &h);
    g_assert_cmpint(top + h, <=, r.y + r.height);
    GtkTextIter next = it;
    gtk_text_iter_forward_line(&next);
    gint ntop, nh;
    gtk_text_view_get_line_yrange(v, &next, &ntop, &nh);
    g_assert_cmpint(ntop + nh, >, r.y + r.height);
    /* zt: the cursor line at the top */
    keys(w, "20G");
    settle();
    keys(w, "zt");
    vim_cursor_get(t, &it);
    g_assert_cmpint(gtk_text_iter_get_line(&it), ==, 19);
    gtk_text_view_get_line_yrange(v, &it, &top, &h);
    g_assert_cmpfloat_with_epsilon(value_near(adj, top), top, 1.0);
    /* zb: at the bottom */
    settle();
    keys(w, "zb");
    gdouble page = gtk_adjustment_get_page_size(adj);
    g_assert_cmpfloat_with_epsilon(value_near(adj, top + h - page) + page, top + h, 1.0);
    /* Text not measured again yet: the scroll waits, and is not lost to the
     * one that keeps the cursor on screen after each command */
    settle();
    gtk_text_buffer_get_end_iter(w->buffer, &it);
    gtk_text_buffer_insert(w->buffer, &it, " end", -1);
    keys(w, "zt");
    g_assert_cmpfloat_with_epsilon(value_near(adj, top), top, 1.0);
    settle();
    gtk_text_buffer_get_end_iter(w->buffer, &it);
    gtk_text_buffer_insert(w->buffer, &it, " end", -1);
    keys(w, "zb");
    g_assert_cmpfloat_with_epsilon(value_near(adj, top + h - page) + page, top + h, 1.0);
    world_free(w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    events = g_string_new(NULL);
    editor_set_open_hook(on_open);
    g_timeout_add(5, answer_close, NULL);
    g_test_add_func("/editor_vim/build", test_build);
    g_test_add_func("/editor_vim/modes", test_modes);
    g_test_add_func("/editor_vim/echo", test_echo);
    g_test_add_func("/editor_vim/getters", test_getters);
    g_test_add_func("/editor_vim/set", test_set);
    g_test_add_func("/editor_vim/files", test_files);
    g_test_add_func("/editor_vim/cmdline", test_cmdline);
    g_test_add_func("/editor_vim/window_keys", test_window_keys);
    g_test_add_func("/editor_vim/shared", test_shared);
    g_test_add_func("/editor_vim/scroll", test_scroll);
    g_test_add_func("/editor_vim/wildmenu", test_wildmenu);
    g_test_add_func("/editor_vim/cmdline_text", test_cmdline_text);
    g_test_add_func("/editor_vim/disk_changed", test_disk_changed);
    return g_test_run();
}

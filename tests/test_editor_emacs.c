/* Unit tests of editor_emacs (rust/lookin/src/editor/editor_emacs.rs): the
 * modeline and minibuffer built, the echo area, the prompts with their
 * callbacks and Tab completion, the M-x commands, saving and reverting
 * (with a file changed on disk), the prefixes (C-x, M-g, C-h, C-g), moves
 * with and without the mark, kill / yank, undo / redo, the case and fill
 * keys, pages and C-l, the incremental search (steps, DEL, C-w, wrapping,
 * failing, case, accepting and cancelling, other keys ending it). The
 * editor and editor_modes (Rust) are real: the text the commands change,
 * the alignment tags, the wrapping, the files written (the files-changed
 * event seen), the closes asking (answered Cancel), the splits (closed),
 * the line numbers, the modes switched, the buffer opened, the notebook
 * stepped, the messages in the echo area. Needs a display (GTK):
 * skipped without one. */
#include "core/app_events.h"
#include "editor/editor.h"
#include "editor/editor_fold.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "editor/editor_watch.h"
#include "widgets/dialog.h"
#include "widgets/diff_gutter.h"
#include "display_test.h"
#include <glib/gstdio.h>
#ifdef HAVE_GSV
#include <gtksourceview/gtksource.h>
#endif
#include <string.h>

static GString* events;

static const gchar* tab_id(EditorTab* tab);

/* The language servers of the views a split makes: none */
void __wrap_code_intel_attach(AppData* app, EditorTab* tab);
void __wrap_code_intel_attach(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
}
void __wrap_code_intel_detach(AppData* app, EditorTab* tab);
void __wrap_code_intel_detach(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
}

/* A save by the real editor_save_current_force(): the files changed */
static void on_files_changed(AppData* app) {
    g_string_append_printf(events, "[save %s]", tab_id(app->last_focused_editor));
}

static void on_next_panel(AppData* app) {
    (void)app;
    g_string_append(events, "[next panel]");
}

typedef struct {
    AppData* app;
    EditorTab tab;
    EditorModeState st;
    GtkWidget* win;
    GtkWidget* box;
    gchar* dir;
} World;

static World* the_world;

static const gchar* tab_id(EditorTab* tab) {
    return tab == &the_world->tab ? "t0" : tab == NULL ? "null" : "?";
}

static World* world_new(const gchar* name, const gchar* text) {
    World* w = g_new0(World, 1);
    the_world = w;
    w->app = g_new0(AppData, 1);
    app_events_subscribe(w->app, APP_EVENT_FOCUS_NEXT_PANEL, on_next_panel);
    app_events_subscribe(w->app, APP_EVENT_FILES_CHANGED, on_files_changed);
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 400, 300);
    w->app->window = GTK_WINDOW(w->win);
    EditorTab* t = &w->tab;
    t->app = w->app;
    t->name = g_strdup(name);
    t->mode = name != NULL && g_str_has_suffix(name, ".org") ? EDITOR_MODE_ORGMODE : EDITOR_MODE_EMACS;
    t->mode_state = &w->st;
#ifdef HAVE_GSV
    t->buffer = GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL)); /* a split's view shares it */
#else
    t->buffer = gtk_text_buffer_new(NULL);
#endif
    gtk_text_buffer_set_text(t->buffer, text, -1);
    GtkTextIter s;
    gtk_text_buffer_get_start_iter(t->buffer, &s);
    gtk_text_buffer_place_cursor(t->buffer, &s);
    /* the view's own cursor, as editor_view_build() keeps it (a split's
     * view closed gives it back) */
    t->view_insert = gtk_text_buffer_create_mark(t->buffer, NULL, &s, FALSE);
    t->view_bound = gtk_text_buffer_create_mark(t->buffer, NULL, &s, FALSE);
    gtk_text_buffer_set_modified(t->buffer, FALSE);
    w->st.tab = t;
    w->st.app = w->app;
    t->view = gtk_text_view_new_with_buffer(t->buffer);
    t->scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(t->scroll), t->view);
    gtk_widget_set_vexpand(t->scroll, TRUE);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(box), t->scroll);
    t->tab_label = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0));
    gtk_box_append(GTK_BOX(t->tab_label), gtk_image_new());
    gtk_box_append(GTK_BOX(t->tab_label), gtk_label_new(NULL));
    emacs_build_ui(t, &w->st);
    /* the other modes' bars too: the real editor_set_tab_mode() switches */
    notepad_build_ui(t, &w->st);
    vim_build_ui(t, &w->st);
    gtk_box_append(GTK_BOX(box), w->st.emacs_box);
    gtk_box_append(GTK_BOX(box), w->st.np_box);
    gtk_box_append(GTK_BOX(box), w->st.vim_box);
    gtk_widget_set_visible(w->st.np_box, FALSE);
    gtk_widget_set_visible(w->st.vim_box, FALSE);
    w->box = box;
    gtk_window_set_child(GTK_WINDOW(w->win), app_dialog_window_overlay_new(box));
    w->app->editors = g_list_append(NULL, t);
    gtk_window_present(GTK_WINDOW(w->win));
    g_string_truncate(events, 0);
    return w;
}

/* The views the real editor makes (a split's, a buffer's), not the test's */
static EditorTab* made_view(World* w) {
    for (GList* l = w->app->editors; l != NULL; l = l->next) {
        if (l->data != &w->tab) return l->data;
    }
    return NULL;
}

static void world_free(World* w) {
    EditorModeState* st = &w->st;
    for (EditorTab* t = made_view(w); t != NULL; t = made_view(w)) editor_close_tab(w->app, t);
    editor_watch_free(w->app); /* (save watches the file) */
    /* The test's own tab: its fold timers stopped, or they would read this
     * world's app in a later test's loop */
    editor_fold_release(&w->tab);
    g_clear_pointer(&w->app->editors, g_list_free);
    vim_free(&w->tab);
    the_world = NULL; /* (no dialog to answer any more) */
    gtk_window_destroy(GTK_WINDOW(w->win));
    while (g_main_context_iteration(NULL, FALSE)) {}
    editor_watch_free(w->app);
    g_object_unref(w->tab.buffer);
    g_object_unref(w->tab.tab_label);
    g_free(w->tab.name);
    g_free(w->tab.path);
    g_free(st->emacs_last_search);
    g_free(st->emacs_qr_find);
    g_free(st->emacs_qr_rep);
    g_free(st->emacs_prompt_data);
    if (st->emacs_completions != NULL) g_ptr_array_unref(st->emacs_completions);
    if (st->emacs_is_steps != NULL) g_array_unref(st->emacs_is_steps);
    if (w->dir != NULL) {
        gchar* argv[] = {"rm", "-rf", w->dir, NULL};
        g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
        g_free(w->dir);
    }
    g_free(w->app);
    g_free(w);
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

/* A split made (the real editor_split_tab(): a second view of the file in
 * a notebook of its own, right of or below the tab's) logged and closed */
static void log_split(World* w) {
    EditorTab* twin = made_view(w);
    if (twin == NULL) return;
    g_assert_true(twin->buffer == w->tab.buffer);
    GtkWidget* paned = gtk_widget_get_parent(twin->nb);
    g_assert_true(GTK_IS_PANED(paned));
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(paned)) == twin->nb);
    gboolean right = gtk_orientable_get_orientation(GTK_ORIENTABLE(paned)) == GTK_ORIENTATION_HORIZONTAL;
    g_string_append_printf(events, "[split t0 %s]", right ? "right" : "down");
    editor_close_tab(w->app, twin);
    g_assert_null(made_view(w));
    gtk_widget_grab_focus(w->tab.view);
    w->app->last_focused_editor = &w->tab;
}

static void settle(World* w, gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        while (g_main_context_iteration(NULL, FALSE)) {}
        g_usleep(1000);
    }
    (void)w;
}

static gboolean key(World* w, guint keyval, GdkModifierType mods) {
    return emacs_handle_key(&w->tab, &w->st, keyval, mods);
}

/* Feed the minibuffer's key controller */
static gboolean mb_key(World* w, guint keyval, GdkModifierType mods) {
    GListModel* ctrls = gtk_widget_observe_controllers(w->st.emacs_mb_entry);
    gboolean r = FALSE;
    gboolean fed = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls) && !fed; i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) &&
            gtk_event_controller_get_propagation_phase(GTK_EVENT_CONTROLLER(c)) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &r);
            fed = TRUE;
        }
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    g_assert_true(fed);
    return r;
}

/* Characters typed in the minibuffer, one at a time */
static void type(World* w, const gchar* text) {
    for (const gchar* p = text; *p != '\0'; p = g_utf8_next_char(p)) {
        gint pos = -1;
        gtk_editable_insert_text(GTK_EDITABLE(w->st.emacs_mb_entry), p, (gint)(g_utf8_next_char(p) - p), &pos);
    }
}

static void activate(World* w, const gchar* text) {
    gtk_editable_set_text(GTK_EDITABLE(w->st.emacs_mb_entry), text);
    g_signal_emit_by_name(w->st.emacs_mb_entry, "activate");
}

static const gchar* label(GtkWidget* l) {
    return gtk_label_get_text(GTK_LABEL(l));
}

static const gchar* echo(World* w) {
    return label(w->st.emacs_mb_echo);
}

static const gchar* entry(World* w) {
    return gtk_editable_get_text(GTK_EDITABLE(w->st.emacs_mb_entry));
}

static void events_are(const gchar* expected) {
    g_assert_cmpstr(events->str, ==, expected);
    g_string_truncate(events, 0);
}

/* The cursor's line after an alignment, as an event: its leading spaces
 * (the padding of a width) and the alignment tags on it */
static void note_align(World* w) {
    static const gchar* const NAMES[] = {"align-left", "align-center", "align-right", "align-fill"};
    GtkTextIter it, end;
    gtk_text_buffer_get_iter_at_mark(w->tab.buffer, &it, gtk_text_buffer_get_insert(w->tab.buffer));
    gtk_text_iter_set_line_offset(&it, 0);
    end = it;
    if (!gtk_text_iter_ends_line(&end)) gtk_text_iter_forward_to_line_end(&end);
    gchar* line = gtk_text_iter_get_text(&it, &end);
    gint pad = 0;
    while (line[pad] == ' ') pad++;
    g_string_append_printf(events, "[%d %s", pad, line + pad);
    g_free(line);
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(w->tab.buffer);
    for (guint i = 0; i < G_N_ELEMENTS(NAMES); i++) {
        GtkTextTag* t = gtk_text_tag_table_lookup(table, NAMES[i]);
        if (t == NULL) continue;
        GtkTextIter p = it;
        gboolean on = FALSE;
        while (!on && gtk_text_iter_compare(&p, &end) <= 0) {
            on = gtk_text_iter_has_tag(&p, t);
            if (!gtk_text_iter_forward_char(&p)) break;
        }
        if (on) g_string_append_printf(events, " %s", NAMES[i]);
    }
    g_string_append(events, "]");
}

/* The text, as an event */
static void note_text(World* w) {
    GtkTextIter a, e;
    gtk_text_buffer_get_bounds(w->tab.buffer, &a, &e);
    gchar* t = gtk_text_buffer_get_text(w->tab.buffer, &a, &e, TRUE);
    g_string_append_printf(events, "[%s]", t);
    g_free(t);
}

static gint cursor(World* w) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(w->tab.buffer, &it, gtk_text_buffer_get_insert(w->tab.buffer));
    return gtk_text_iter_get_offset(&it);
}

static gint bound(World* w) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(w->tab.buffer, &it, gtk_text_buffer_get_selection_bound(w->tab.buffer));
    return gtk_text_iter_get_offset(&it);
}

static void cursor_at(World* w, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(w->tab.buffer, &it, offset);
    gtk_text_buffer_place_cursor(w->tab.buffer, &it);
}

static gint mark_of(World* w) {
    g_assert_nonnull(w->st.emacs_mark);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(w->tab.buffer, &it, w->st.emacs_mark);
    return gtk_text_iter_get_offset(&it);
}

static gchar* text_of(World* w) {
    GtkTextIter a, e;
    gtk_text_buffer_get_bounds(w->tab.buffer, &a, &e);
    return gtk_text_buffer_get_text(w->tab.buffer, &a, &e, TRUE);
}

#define assert_text(w, expected)                                                                               \
    do {                                                                                                       \
        gchar* t_ = text_of(w);                                                                                \
        g_assert_cmpstr(t_, ==, expected);                                                                     \
        g_free(t_);                                                                                            \
    } while (0)

/* The ranges of a tag, as "[a b] [c d]" */
static gchar* tag_ranges(World* w, const gchar* name) {
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(w->tab.buffer), name);
    GString* s = g_string_new(NULL);
    if (t == NULL) return g_string_free(s, FALSE);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(w->tab.buffer, &it);
    do {
        if (gtk_text_iter_starts_tag(&it, t)) g_string_append_printf(s, "%s[%d", s->len > 0 ? " " : "", gtk_text_iter_get_offset(&it));
        if (gtk_text_iter_ends_tag(&it, t)) g_string_append_printf(s, " %d]", gtk_text_iter_get_offset(&it));
    } while (gtk_text_iter_forward_char(&it));
    if (gtk_text_iter_ends_tag(&it, t)) g_string_append_printf(s, " %d]", gtk_text_iter_get_offset(&it));
    return g_string_free(s, FALSE);
}

#define assert_tag(w, name, expected)                                                                          \
    do {                                                                                                       \
        gchar* r_ = tag_ranges(w, name);                                                                       \
        g_assert_cmpstr(r_, ==, expected);                                                                     \
        g_free(r_);                                                                                            \
    } while (0)

static gchar* clipboard_text(World* w);

/* ------------------------------------------------------------------------- */

static void test_build(void) {
    if (no_display()) return;
    World* w = world_new("notes.txt", "x");
    EditorModeState* st = &w->st;
    g_assert_true(gtk_widget_get_parent(st->emacs_modeline) == st->emacs_box);
    g_assert_true(gtk_widget_get_next_sibling(st->emacs_modeline) == st->emacs_minibuffer);
    g_assert_true(gtk_widget_has_css_class(st->emacs_modeline, "emacs-modeline"));
    g_assert_true(gtk_widget_has_css_class(st->emacs_minibuffer, "emacs-minibuffer"));
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(st->emacs_box)), ==, GTK_ORIENTATION_VERTICAL);
    g_assert_cmpint(gtk_box_get_spacing(GTK_BOX(st->emacs_modeline)), ==, 6);
    g_assert_cmpint(gtk_box_get_spacing(GTK_BOX(st->emacs_minibuffer)), ==, 0);
    /* the modeline: status, name, position, line / column, VC, modes, dashes */
    GtkWidget* order[] = {st->emacs_ml_status, st->emacs_ml_bufname, st->emacs_ml_pos, st->emacs_ml_linecol,
                          st->emacs_ml_vc, st->emacs_ml_modes};
    GtkWidget* c = gtk_widget_get_first_child(st->emacs_modeline);
    for (guint i = 0; i < G_N_ELEMENTS(order); i++, c = gtk_widget_get_next_sibling(c)) g_assert_true(c == order[i]);
    g_assert_nonnull(c);
    g_assert_null(gtk_widget_get_next_sibling(c));
    g_assert_cmpstr(label(st->emacs_ml_status), ==, "-U:--- ");
    g_assert_true(gtk_widget_has_css_class(st->emacs_ml_status, "emacs-modeline-status"));
    g_assert_cmpstr(label(st->emacs_ml_bufname), ==, "notes.txt");
    g_assert_true(gtk_widget_has_css_class(st->emacs_ml_bufname, "emacs-modeline-bufname"));
    g_assert_cmpint(gtk_label_get_ellipsize(GTK_LABEL(st->emacs_ml_bufname)), ==, PANGO_ELLIPSIZE_MIDDLE);
    g_assert_cmpstr(label(st->emacs_ml_modes), ==, "  (Text Fill)  ");
    g_assert_true(gtk_widget_has_css_class(st->emacs_ml_modes, "emacs-modeline-mode"));
    g_assert_cmpint(gtk_label_get_ellipsize(GTK_LABEL(st->emacs_ml_modes)), ==, PANGO_ELLIPSIZE_END);
    g_assert_cmpstr(gtk_widget_get_cursor(st->emacs_ml_modes) != NULL
                        ? gdk_cursor_get_name(gtk_widget_get_cursor(st->emacs_ml_modes)) : NULL, ==, "pointer");
    gboolean click = FALSE;
    GListModel* ctrls = gtk_widget_observe_controllers(st->emacs_ml_modes);
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GObject* o = g_list_model_get_item(ctrls, i);
        if (GTK_IS_GESTURE_CLICK(o)) click = g_signal_has_handler_pending(o, g_signal_lookup("released", G_OBJECT_TYPE(o)), 0, FALSE);
        g_object_unref(o);
    }
    g_object_unref(ctrls);
    g_assert_true(click);
    g_assert_cmpstr(label(st->emacs_ml_pos), ==, "Top");
    g_assert_cmpstr(label(st->emacs_ml_linecol), ==, "L1 C1");
    g_assert_cmpstr(label(st->emacs_ml_vc), ==, "");
    g_assert_cmpint(gtk_label_get_ellipsize(GTK_LABEL(st->emacs_ml_vc)), ==, PANGO_ELLIPSIZE_END);
    for (GtkWidget* l = st->emacs_ml_pos; l != NULL; l = l == st->emacs_ml_pos ? st->emacs_ml_linecol : l == st->emacs_ml_linecol ? st->emacs_ml_vc : NULL) {
        g_assert_true(gtk_widget_has_css_class(l, "emacs-modeline-pos"));
    }
    /* the dashes, clipped, fill the rest */
    g_assert_true(GTK_IS_SCROLLED_WINDOW(c));
    GtkWidget* dash = gtk_viewport_get_child(GTK_VIEWPORT(gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(c))));
    g_assert_true(GTK_IS_LABEL(dash));
    g_assert_cmpint(strlen(label(dash)), ==, 80);
    g_assert_true(gtk_widget_get_hexpand(dash));
    g_assert_cmpfloat(gtk_label_get_xalign(GTK_LABEL(dash)), ==, 0.0);
    g_assert_true(gtk_widget_has_css_class(dash, "emacs-modeline-pos"));
    /* the minibuffer: prompt, entry (hidden), echo */
    c = gtk_widget_get_first_child(st->emacs_minibuffer);
    g_assert_true(c == st->emacs_mb_prompt);
    g_assert_true(gtk_widget_get_next_sibling(c) == st->emacs_mb_entry);
    g_assert_true(gtk_widget_get_next_sibling(st->emacs_mb_entry) == st->emacs_mb_echo);
    g_assert_false(gtk_widget_get_visible(st->emacs_mb_prompt));
    g_assert_true(gtk_widget_has_css_class(st->emacs_mb_prompt, "emacs-minibuffer-prompt"));
    g_assert_false(gtk_widget_get_visible(st->emacs_mb_entry));
    g_assert_true(gtk_widget_has_css_class(st->emacs_mb_entry, "emacs-minibuffer-entry"));
    g_assert_true(gtk_widget_has_css_class(st->emacs_mb_entry, "flat"));
    g_assert_cmpint(gtk_widget_get_margin_end(st->emacs_mb_entry), ==, 8);
    g_assert_true(gtk_widget_get_hexpand(st->emacs_mb_entry));
    g_assert_cmpstr(echo(w), ==, "Emacs mode ready");
    g_assert_true(gtk_widget_get_visible(st->emacs_mb_echo));
    g_assert_true(gtk_widget_get_hexpand(st->emacs_mb_echo));
    g_assert_cmpfloat(gtk_label_get_xalign(GTK_LABEL(st->emacs_mb_echo)), ==, 0.0);
    g_assert_cmpint(gtk_label_get_ellipsize(GTK_LABEL(st->emacs_mb_echo)), ==, PANGO_ELLIPSIZE_END);
    g_assert_true(gtk_widget_has_css_class(st->emacs_mb_echo, "emacs-minibuffer-echo"));
    world_free(w);
    /* no name: *scratch* */
    w = world_new(NULL, "");
    g_assert_cmpstr(label(w->st.emacs_ml_bufname), ==, "*scratch*");
    world_free(w);
}

static void test_echo(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", "x");
    emacs_echo(NULL, "x"); /* nothing */
    gtk_widget_add_css_class(w->st.emacs_mb_echo, "editor-diag-error");
    w->st.diag_shown = TRUE;
    emacs_echo(&w->tab, "hello");
    g_assert_cmpstr(echo(w), ==, "hello");
    g_assert_false(w->st.diag_shown);
    g_assert_false(gtk_widget_has_css_class(w->st.emacs_mb_echo, "editor-diag-error"));
    g_assert_true(gtk_widget_has_css_class(w->st.emacs_mb_echo, "emacs-minibuffer-echo"));
    emacs_echo(&w->tab, NULL);
    g_assert_cmpstr(echo(w), ==, "");
    /* no widgets yet: the state only */
    GtkWidget* l = w->st.emacs_mb_echo;
    w->st.emacs_mb_echo = NULL;
    w->st.diag_shown = TRUE;
    emacs_echo(&w->tab, "x");
    g_assert_false(w->st.diag_shown);
    w->st.emacs_mb_echo = l;
    /* no mode state */
    w->tab.mode_state = NULL;
    emacs_echo(&w->tab, "y");
    w->tab.mode_state = &w->st;
    g_assert_cmpstr(echo(w), ==, "");
    world_free(w);
}

static gint answers;

static void on_answer(EditorTab* tab, const gchar* text, gchar* data) {
    World* w = the_world;
    answers++;
    /* closed before the callback */
    g_assert_cmpint(w->st.emacs_mini_mode, ==, EMACS_MINI_NONE);
    g_assert_null(w->st.emacs_prompt_cb);
    g_assert_null(w->st.emacs_prompt_data);
    g_string_append_printf(events, "[answer %s '%s' %s]", tab_id(tab), text, data != NULL ? data : "-");
    if (data != NULL && strcmp(data, "again") == 0) emacs_prompt(tab, "Next: ", NULL, on_answer, g_strdup("next"));
}

static GPtrArray* names(const gchar* first, ...) {
    GPtrArray* a = g_ptr_array_new_with_free_func(g_free);
    va_list ap;
    va_start(ap, first);
    for (const gchar* s = first; s != NULL; s = va_arg(ap, const gchar*)) g_ptr_array_add(a, g_strdup(s));
    va_end(ap);
    return a;
}

static void test_prompt(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", "x");
    EditorModeState* st = &w->st;
    gtk_widget_grab_focus(w->tab.view);
    emacs_prompt(&w->tab, "Question: ", "init", on_answer, g_strdup("d1"));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_CALLBACK);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Question: ");
    g_assert_cmpstr(entry(w), ==, "init");
    g_assert_cmpint(gtk_editable_get_position(GTK_EDITABLE(st->emacs_mb_entry)), ==, 4);
    g_assert_true(gtk_widget_get_visible(st->emacs_mb_prompt));
    g_assert_true(gtk_widget_get_visible(st->emacs_mb_entry));
    g_assert_false(gtk_widget_get_visible(st->emacs_mb_echo));
    g_assert_true(gtk_widget_has_focus(st->emacs_mb_entry) || gtk_widget_is_focus(st->emacs_mb_entry) ||
                  gtk_widget_is_ancestor(gtk_root_get_focus(GTK_ROOT(w->win)), st->emacs_mb_entry));
    g_assert_cmpstr(st->emacs_prompt_data, ==, "d1");
    g_assert_null(st->emacs_completions); /* none for a prompt */
    /* another prompt replaces it (its data freed) */
    emacs_prompt(&w->tab, "Other: ", NULL, on_answer, g_strdup("again"));
    g_assert_cmpstr(entry(w), ==, "");
    activate(w, "yes");
    g_assert_cmpint(answers, ==, 1);
    /* the callback asked again */
    events_are("[answer t0 'yes' again]");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_CALLBACK);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Next: ");
    g_assert_cmpstr(st->emacs_prompt_data, ==, "next");
    activate(w, "");
    events_are("[answer t0 '' next]");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    g_assert_false(gtk_widget_get_visible(st->emacs_mb_prompt));
    g_assert_false(gtk_widget_get_visible(st->emacs_mb_entry));
    g_assert_true(gtk_widget_get_visible(st->emacs_mb_echo));
    g_assert_true(gtk_widget_is_focus(w->tab.view));
    /* no callback: closed only */
    emacs_prompt(&w->tab, "Q: ", "", NULL, NULL);
    activate(w, "x");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    events_are("");
    /* typing hides the hint; C-g and Escape quit; Ctrl+Tab does nothing */
    emacs_prompt(&w->tab, "Q: ", "", on_answer, NULL);
    gtk_widget_set_visible(st->emacs_mb_echo, TRUE);
    type(w, "a");
    g_assert_false(gtk_widget_get_visible(st->emacs_mb_echo));
    g_assert_true(mb_key(w, GDK_KEY_Tab, GDK_CONTROL_MASK));
    g_assert_false(gtk_widget_get_visible(st->emacs_mb_echo));
    g_assert_true(mb_key(w, GDK_KEY_Tab, GDK_ALT_MASK));
    g_assert_false(gtk_widget_get_visible(st->emacs_mb_echo));
    g_assert_false(mb_key(w, GDK_KEY_a, 0));
    g_assert_false(mb_key(w, GDK_KEY_g, 0));
    g_assert_true(mb_key(w, GDK_KEY_G, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    g_assert_cmpstr(echo(w), ==, "Quit");
    emacs_prompt(&w->tab, "Q: ", "", on_answer, NULL);
    emacs_echo(&w->tab, "");
    g_assert_true(mb_key(w, GDK_KEY_Escape, 0));
    g_assert_cmpstr(echo(w), ==, "Quit");
    g_assert_cmpint(answers, ==, 2);
    world_free(w);
}

static void complete(World* w, const gchar* text, const gchar* entry_after, const gchar* hint) {
    gtk_editable_set_text(GTK_EDITABLE(w->st.emacs_mb_entry), text);
    gtk_editable_set_position(GTK_EDITABLE(w->st.emacs_mb_entry), 0);
    g_assert_true(mb_key(w, GDK_KEY_Tab, 0));
    g_assert_cmpstr(entry(w), ==, entry_after);
    if (hint != NULL) g_assert_cmpstr(echo(w), ==, hint);
    g_assert_true(gtk_widget_get_visible(w->st.emacs_mb_echo));
}

static void test_completion(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", "x");
    EditorModeState* st = &w->st;
    emacs_prompt(&w->tab, "Tags: ", "", on_answer, NULL);
    complete(w, "x", "x", "[No completions]");
    emacs_prompt_set_completions(&w->tab, names(NULL, NULL), FALSE);
    complete(w, "x", "x", "[No completions]");
    emacs_prompt_set_completions(&w->tab, names("alpha", "alpine", "beta", NULL), FALSE);
    g_assert_false(st->emacs_complete_word);
    complete(w, "a", "alp", "{alpha | alpine}");
    g_assert_cmpint(gtk_editable_get_position(GTK_EDITABLE(st->emacs_mb_entry)), ==, 3);
    complete(w, "alp", "alp", "{alpha | alpine}");
    gtk_editable_set_position(GTK_EDITABLE(st->emacs_mb_entry), 1);
    complete(w, "b", "beta", "[Sole completion]");
    g_assert_cmpint(gtk_editable_get_position(GTK_EDITABLE(st->emacs_mb_entry)), ==, 4);
    complete(w, "beta", "beta", "[Sole completion]");
    complete(w, "z", "z", "[No match]");
    complete(w, "", "", "{alpha | alpine | beta}");
    /* the whole text, not the last word */
    complete(w, "x b", "x b", "[No match]");
    /* the last word (after ':' or ' ') */
    emacs_prompt_set_completions(&w->tab, names("work", "home", "worm", NULL), TRUE);
    g_assert_true(st->emacs_complete_word);
    complete(w, "home:wo", "home:wor", "{work | worm}");
    complete(w, "a b:h", "a b:home", "[Sole completion]");
    complete(w, "x h", "x home", "[Sole completion]");
    complete(w, "h:", "h:", "{work | home | worm}");
    /* never half a character: é and è share their first byte */
    emacs_prompt_set_completions(&w->tab, names("éa", "èb", NULL), FALSE);
    complete(w, "", "", "{éa | èb}");
    emacs_prompt_set_completions(&w->tab, names("été", "étage", NULL), FALSE);
    complete(w, "", "ét", "{été | étage}");
    /* at most 30 listed */
    GPtrArray* many = g_ptr_array_new_with_free_func(g_free);
    for (gint i = 0; i < 31; i++) g_ptr_array_add(many, g_strdup_printf("n%02d", i));
    emacs_prompt_set_completions(&w->tab, many, FALSE);
    complete(w, "n", "n", NULL);
    g_assert_true(g_str_has_prefix(echo(w), "{n00 | n01 | "));
    g_assert_true(g_str_has_suffix(echo(w), " | n29 | ...}"));
    g_assert_null(strstr(echo(w), "n30"));
    many = g_ptr_array_new_with_free_func(g_free);
    for (gint i = 0; i < 30; i++) g_ptr_array_add(many, g_strdup_printf("n%02d", i));
    emacs_prompt_set_completions(&w->tab, many, FALSE);
    complete(w, "n", "n", NULL);
    g_assert_true(g_str_has_suffix(echo(w), " | n29}"));
    /* Shift+Tab and the keypad's Tab complete too */
    emacs_prompt_set_completions(&w->tab, names("zeta", NULL), FALSE);
    gtk_editable_set_text(GTK_EDITABLE(st->emacs_mb_entry), "z");
    g_assert_true(mb_key(w, GDK_KEY_ISO_Left_Tab, GDK_SHIFT_MASK));
    g_assert_cmpstr(entry(w), ==, "zeta");
    gtk_editable_set_text(GTK_EDITABLE(st->emacs_mb_entry), "z");
    g_assert_true(mb_key(w, GDK_KEY_KP_Tab, 0));
    g_assert_cmpstr(entry(w), ==, "zeta");
    /* a prompt drops the completions; closing too */
    emacs_prompt(&w->tab, "Again: ", "", on_answer, NULL);
    g_assert_null(st->emacs_completions);
    emacs_prompt_set_completions(&w->tab, names("a", NULL), TRUE);
    emacs_close_minibuffer(&w->tab);
    g_assert_null(st->emacs_completions);
    g_assert_null(st->emacs_prompt_cb);
    g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_NONE);
    world_free(w);
}

static void mx(World* w, const gchar* cmd) {
    g_assert_true(key(w, GDK_KEY_x, GDK_ALT_MASK));
    g_assert_cmpint(w->st.emacs_mini_mode, ==, EMACS_MINI_MX);
    activate(w, cmd);
}

static void test_mx(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", "hello world");
    EditorModeState* st = &w->st;
    g_assert_true(key(w, GDK_KEY_X, GDK_ALT_MASK));
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "M-x ");
    g_assert_nonnull(st->emacs_completions);
    g_assert_cmpint(st->emacs_completions->len, ==, 29);
    g_assert_false(st->emacs_complete_word);
    g_assert_cmpstr(g_ptr_array_index(st->emacs_completions, 0), ==, "auto-revert-mode");
    g_assert_cmpstr(g_ptr_array_index(st->emacs_completions, 28), ==, "write-file");
    for (guint i = 1; i < st->emacs_completions->len; i++) {
        g_assert_cmpint(strcmp(g_ptr_array_index(st->emacs_completions, i - 1), g_ptr_array_index(st->emacs_completions, i)), <, 0);
    }
    complete(w, "set-justification-c", "set-justification-center", "[Sole completion]");
    emacs_close_minibuffer(&w->tab);
    /* unknown: the text as typed */
    mx(w, "Nosuch Thing");
    g_assert_cmpstr(echo(w), ==, "[Undefined command: Nosuch Thing]");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* goto-line: a second prompt, then the line */
    mx(w, "  Goto-Line ");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_GOTO_LINE);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Goto line: ");
    gtk_text_buffer_set_text(w->tab.buffer, "hello\nworld", -1);
    activate(w, "12abc"); /* the last line */
    events_are("");
    g_assert_cmpint(cursor(w), ==, 6);
    gtk_text_buffer_set_text(w->tab.buffer, "hello world", -1);
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* query-replace: the query, the replacement */
    mx(w, "query-replace");
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Query replace: ");
    activate(w, "o");
    g_assert_cmpstr(st->emacs_qr_find, ==, "o");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_QUERY_REPLACE_REP);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Query replace with: ");
    g_assert_cmpstr(entry(w), ==, "");
    activate(w, "0");
    g_assert_cmpstr(st->emacs_qr_rep, ==, "0");
    events_are("");
    assert_text(w, "hell0 w0rld"); /* all of them */
    g_assert_cmpstr(echo(w), ==, "Replaced 2 occurrence(s)");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* commands of editor_modes */
    gtk_text_buffer_set_text(w->tab.buffer, "aaaa bbbb", -1);
    mx(w, "fill-paragraph");
    events_are("");
    assert_text(w, "aaaa bbbb");
    g_assert_cmpstr(echo(w), ==, "Filled paragraph");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    static const struct {
        const gchar* cmd;
        const gchar* ev;
        const gchar* echo;
    } ALIGN[] = {{"set-justification-center", "[35 aaaa bbbb]", "Center justified"}, /* 80 columns */
                 {"set-justification-left", "[0 aaaa bbbb]", "Left justified"},
                 {"set-justification-right", "[71 aaaa bbbb]", "Right justified"},
                 {"set-justification-full", "[71 aaaa bbbb align-fill]", "Full justified"}};
    for (guint i = 0; i < G_N_ELEMENTS(ALIGN); i++) {
        mx(w, ALIGN[i].cmd);
        note_align(w);
        events_are(ALIGN[i].ev);
        g_assert_cmpstr(echo(w), ==, ALIGN[i].echo);
        g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    }
    mx(w, "visual-line-mode");
    events_are("");
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w->tab.view)), ==, GTK_WRAP_WORD_CHAR);
    g_assert_cmpstr(echo(w), ==, "Visual-Line mode enabled");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    mx(w, "toggle-truncate-lines");
    events_are("");
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w->tab.view)), ==, GTK_WRAP_NONE);
    g_assert_cmpstr(echo(w), ==, "Visual-Line mode disabled");
    /* the view's numbers toggled (the real editor_toggle_line_numbers()) */
    diff_gutter_attach(w->tab.view, TRUE);
    g_assert_false(diff_gutter_get_line_numbers(w->tab.view));
    mx(w, "display-line-numbers-mode");
    events_are("");
    g_assert_true(diff_gutter_get_line_numbers(w->tab.view));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* undo / redo */
    gtk_text_buffer_set_text(w->tab.buffer, "hello world", -1);
    GtkTextIter it;
    gtk_text_buffer_get_end_iter(w->tab.buffer, &it);
    gtk_text_buffer_insert(w->tab.buffer, &it, "!", -1);
    mx(w, "undo");
    assert_text(w, "hello world");
    g_assert_cmpstr(echo(w), ==, "Undo!");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    mx(w, "redo");
    assert_text(w, "hello world!");
    g_assert_cmpstr(echo(w), ==, "Redo!");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* major modes */
    mx(w, "Org-Mode");
    events_are("");
    g_assert_cmpint(w->tab.mode, ==, EDITOR_MODE_ORGMODE); /* the real editor_set_tab_mode() */
    g_assert_false(w->tab.text_mode);
    g_assert_cmpstr(echo(w), ==, "Org-mode enabled");
    /* the minibuffer closed by the new mode's bars (editor_set_tab_mode) */
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    mx(w, "text-mode");
    events_are("");
    g_assert_cmpint(w->tab.mode, ==, EDITOR_MODE_EMACS);
    g_assert_true(w->tab.text_mode);
    g_assert_cmpstr(echo(w), ==, "Text mode enabled");
    w->tab.text_mode = FALSE;
    /* Org commands only on Org tabs */
    mx(w, "org-cycle");
    g_assert_cmpstr(echo(w), ==, "[Undefined command: org-cycle]");
    /* dunnet: its buffer opened (the real editor_open_buffer(): an Emacs
     * buffer tab in the preview notebook), closed */
    w->app->notebook = g_object_ref_sink(gtk_notebook_new());
    mx(w, " Dunnet ");
    events_are("");
    EditorTab* dungeon = made_view(w);
    g_assert_nonnull(dungeon);
    g_assert_cmpstr(dungeon->name, ==, "*dungeon*");
    g_assert_cmpint(dungeon->mode, ==, EDITOR_MODE_EMACS);
    g_assert_true(dungeon->is_buffer);
    g_assert_true(dungeon->nb == w->app->notebook);
    editor_close_tab(w->app, dungeon);
    g_assert_null(made_view(w));
    g_clear_object(&w->app->notebook);
    w->app->last_focused_editor = &w->tab;
    gtk_widget_grab_focus(w->tab.view);
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* auto-revert-mode toggles */
    mx(w, "auto-revert-mode");
    g_assert_true(st->emacs_auto_revert);
    g_assert_cmpstr(echo(w), ==, "Auto-Revert mode enabled in current buffer");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    mx(w, "auto-revert-mode");
    g_assert_false(st->emacs_auto_revert);
    g_assert_cmpstr(echo(w), ==, "Auto-Revert mode disabled in current buffer");
    /* without a file */
    mx(w, "revert-buffer");
    g_assert_cmpstr(echo(w), ==, "Buffer does not seem to be associated with any file");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    mx(w, "save-buffer");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_WRITE_FILE);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Write file: ");
    g_assert_cmpstr(entry(w), ==, "");
    activate(w, "");
    events_are("");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    mx(w, "write-file");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_WRITE_FILE);
    if (w->dir == NULL) w->dir = g_dir_make_tmp("test-emacs-XXXXXX", NULL);
    gchar* target = g_build_filename(w->dir, "new.txt", NULL);
    gchar* text = text_of(w);
    activate(w, target);
    events_are("[save t0]"); /* (written: the files changed) */
    /* written there, the tab that file now */
    gchar* written = NULL;
    g_assert_true(g_file_get_contents(target, &written, NULL, NULL));
    g_assert_cmpstr(written, ==, text);
    g_assert_cmpstr(w->tab.path, ==, target);
    g_assert_cmpstr(w->tab.name, ==, "new.txt");
    gchar* wrote = g_strdup_printf("Wrote %s", target);
    g_assert_cmpstr(echo(w), ==, wrote);
    g_free(wrote);
    g_free(written);
    g_free(text);
    g_free(target);
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* code commands: code navigation (a message without a server) */
    mx(w, "lsp-rename");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* "redo-x" is redo, "xundo" undo (a part of the name) */
    mx(w, "xundo");
    g_assert_cmpstr(echo(w), ==, "Undo!");
    mx(w, "revert-buffer-x");
    g_assert_cmpstr(echo(w), ==, "[Undefined command: revert-buffer-x]");
    world_free(w);
    /* on an Org tab: its names offered and its commands */
    w = world_new("a.org", "* A\nx\n* B");
    st = &w->st;
    g_assert_true(key(w, GDK_KEY_x, GDK_ALT_MASK));
    g_assert_cmpint(st->emacs_completions->len, >, 29);
    gboolean found = FALSE;
    for (guint i = 0; i < st->emacs_completions->len; i++) {
        if (strcmp(g_ptr_array_index(st->emacs_completions, i), "org-cycle") == 0) found = TRUE;
        if (i > 0) g_assert_cmpint(strcmp(g_ptr_array_index(st->emacs_completions, i - 1), g_ptr_array_index(st->emacs_completions, i)), <, 0);
    }
    g_assert_true(found);
    emacs_close_minibuffer(&w->tab);
    mx(w, "org-nosuch");
    g_assert_cmpstr(echo(w), ==, "[Undefined command: org-nosuch]");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    emacs_echo(&w->tab, "");
    mx(w, "ORG-SHOW-ALL");
    g_assert_cmpstr(echo(w), !=, "[Undefined command: org-show-all]");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    world_free(w);
}

static void write_file(const gchar* path, const gchar* text, gint64 mtime_s) {
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    GFile* f = g_file_new_for_path(path);
    g_file_set_attribute_uint64(f, G_FILE_ATTRIBUTE_TIME_MODIFIED, (guint64)mtime_s, G_FILE_QUERY_INFO_NONE, NULL, NULL);
    g_object_unref(f);
}

static void notify_hook(EditorTab* tab, const gchar* msg, gboolean is_error) {
    g_string_append_printf(events, "[notify %s %s %d]", tab_id(tab), msg, is_error);
}

static gboolean auto_reload_hook(EditorTab* tab) {
    return tab->mode_state != NULL && ((EditorModeState*)tab->mode_state)->emacs_auto_revert;
}

static void test_save_revert(void) {
    if (no_display()) return;
    World* w = world_new("f.txt", "buffer");
    EditorModeState* st = &w->st;
    w->dir = g_dir_make_tmp("emacs-XXXXXX", NULL);
    gchar* path = g_build_filename(w->dir, "f.txt", NULL);
    write_file(path, "disk\n", 1000000);
    w->tab.path = g_strdup(path);
    editor_watch_record(&w->tab);
    /* C-x C-s: saved */
    g_assert_true(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    events_are("[save t0]");
    g_assert_true(w->app->last_focused_editor == &w->tab);
    gchar* wrote = g_strdup_printf("Wrote %s", path);
    g_assert_cmpstr(echo(w), ==, wrote);
    /* changed on disk: asked first */
    write_file(path, "changed\n", 2000000);
    w->app->last_focused_editor = NULL;
    g_assert_true(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_S, GDK_CONTROL_MASK));
    events_are("");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_CALLBACK);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "f.txt changed on disk; really save the buffer? (y/n) ");
    activate(w, "n");
    events_are("");
    g_assert_cmpstr(echo(w), ==, "Save cancelled");
    mx(w, "save-buffer");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_CALLBACK);
    activate(w, " \tYes");
    events_are("[save t0]");
    g_assert_true(w->app->last_focused_editor == &w->tab);
    g_assert_cmpstr(echo(w), ==, wrote);
    /* removed on disk; the path as name without one */
    g_unlink(path);
    g_clear_pointer(&w->tab.name, g_free);
    g_assert_true(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    gchar* removed = g_strdup_printf("%s removed on disk; really save the buffer? (y/n) ", path);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, removed);
    g_free(removed);
    activate(w, "");
    g_assert_cmpstr(echo(w), ==, "Save cancelled");
    w->tab.name = g_strdup("f.txt");
    /* revert: a clean buffer reloads at once */
    write_file(path, "from disk\n", 3000000);
    editor_watch_record(&w->tab);
    gtk_text_buffer_set_modified(w->tab.buffer, FALSE);
    mx(w, "revert-buffer");
    assert_text(w, "from disk");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* modified: asked */
    gtk_text_buffer_set_text(w->tab.buffer, "edited", -1);
    gtk_text_buffer_set_modified(w->tab.buffer, TRUE);
    mx(w, "revert-buffer");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_CALLBACK);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Revert buffer from file f.txt? (y/n) ");
    activate(w, "no");
    g_assert_cmpstr(echo(w), ==, "Revert cancelled");
    assert_text(w, "edited");
    static const EditorWatchHooks NOTIFY = {NULL, notify_hook};
    editor_watch_set_hooks(&NOTIFY);
    g_string_truncate(events, 0);
    mx(w, "revert-buffer");
    activate(w, "y");
    assert_text(w, "from disk");
    events_are("[notify t0 Reverted buffer 'f.txt' 0]"); /* with its notice */
    editor_watch_set_hooks(NULL);
    /* a buffer (not a file's): no question */
    gtk_text_buffer_set_text(w->tab.buffer, "edited", -1);
    gtk_text_buffer_set_modified(w->tab.buffer, TRUE);
    w->tab.is_buffer = TRUE;
    mx(w, "revert-buffer");
    assert_text(w, "from disk");
    w->tab.is_buffer = FALSE;
    /* revert failing: its message */
    g_unlink(path);
    gtk_text_buffer_set_modified(w->tab.buffer, FALSE);
    emacs_echo(&w->tab, "");
    mx(w, "revert-buffer");
    g_assert_cmpstr(echo(w), !=, "");
    /* write-file shows the path */
    mx(w, "write-file");
    g_assert_cmpstr(entry(w), ==, path);
    emacs_close_minibuffer(&w->tab);
    /* C-x C-w too */
    g_assert_true(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_W, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_WRITE_FILE);
    g_assert_cmpstr(entry(w), ==, path);
    emacs_close_minibuffer(&w->tab);
    /* auto-revert checks the file at once (editor_modes' hook: reloaded) */
    static const EditorWatchHooks HOOKS = {auto_reload_hook, NULL};
    g_string_truncate(events, 0);
    editor_watch_set_hooks(&HOOKS);
    write_file(path, "auto\n", 4000000);
    gtk_text_buffer_set_modified(w->tab.buffer, FALSE);
    mx(w, "auto-revert-mode");
    settle(w, 50);
    assert_text(w, "auto");
    editor_watch_set_hooks(NULL);
    /* C-x C-s without a file asks for one */
    g_clear_pointer(&w->tab.path, g_free);
    g_assert_true(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_WRITE_FILE);
    g_assert_cmpstr(entry(w), ==, "");
    g_free(wrote);
    g_free(path);
    world_free(w);
}

static void test_prefixes(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", "one two\nthree");
    EditorModeState* st = &w->st;
    /* modifiers alone wait */
    g_assert_true(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(w), ==, "C-x-");
    g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_CTRL_X);
    static const guint MODS[] = {GDK_KEY_Shift_L, GDK_KEY_Control_R, GDK_KEY_Alt_L, GDK_KEY_Hyper_R,
                                 GDK_KEY_ISO_Level3_Shift};
    for (guint i = 0; i < G_N_ELEMENTS(MODS); i++) g_assert_false(key(w, MODS[i], 0));
    g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_CTRL_X);
    /* C-x keys */
    g_assert_true(key(w, GDK_KEY_h, 0));
    g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_NONE);
    g_assert_cmpstr(echo(w), ==, "Mark set (buffer)");
    g_assert_cmpint(MIN(cursor(w), bound(w)), ==, 0);
    g_assert_cmpint(MAX(cursor(w), bound(w)), ==, 13);
    static const struct {
        guint keyval;
        GdkModifierType mods;
        const gchar* ev;
        const gchar* echo;
    } CX[] = {{GDK_KEY_c, GDK_CONTROL_MASK, "[close a.txt]", NULL},
              {GDK_KEY_C, GDK_CONTROL_MASK, "[close a.txt]", NULL},
              {GDK_KEY_2, 0, "[split t0 down]", ""},
              {GDK_KEY_3, 0, "[split t0 right]", ""},
              {GDK_KEY_0, 0, "[close a.txt]", NULL},
              {GDK_KEY_1, 0, "", ""},
              {GDK_KEY_2, GDK_CONTROL_MASK, "", "[C-x command complete]"},
              {GDK_KEY_0, GDK_ALT_MASK, "", "[C-x command complete]"},
              {GDK_KEY_1, GDK_CONTROL_MASK, "", "[C-x command complete]"},
              {GDK_KEY_o, 0, "[next panel]", NULL},
              {GDK_KEY_Right, GDK_CONTROL_MASK, "", ""}, /* the notebook: page 2 */
              {GDK_KEY_Left, 0, "", ""},                /* page 1 */
              {GDK_KEY_f, GDK_CONTROL_MASK, "", NULL},
              {GDK_KEY_z, 0, "", "[C-x command complete]"}};
    /* The tab's page in a notebook of three of the editor panel, the second
     * shown (the real editor: closes ask, answered Cancel, for the buffer
     * made modified; splits make a second view, closed; C-x 1 has no other
     * view to close) */
    w->app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(w->box), w->app->editor_box);
    gtk_window_set_default_size(GTK_WINDOW(w->win), 1000, 700);
    GtkWidget* nb = g_object_ref(gtk_notebook_new());
    gtk_box_append(GTK_BOX(w->app->editor_box), nb);
    for (gint i = 0; i < 3; i++) gtk_notebook_append_page(GTK_NOTEBOOK(nb), gtk_label_new("p"), NULL);
    w->tab.container = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), 1);
    w->tab.nb = nb;
    gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), 1);
    for (guint i = 0; i < G_N_ELEMENTS(CX); i++) {
        gboolean modified = gtk_text_buffer_get_modified(w->tab.buffer);
        gtk_text_buffer_set_modified(w->tab.buffer, TRUE);
        g_assert_true(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
        g_assert_true(key(w, CX[i].keyval, CX[i].mods));
        log_split(w);
        gtk_text_buffer_set_modified(w->tab.buffer, modified);
        events_are(CX[i].ev);
        if (CX[i].keyval == GDK_KEY_Right) g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)), ==, 2);
        else g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)), ==, 1);
        if (CX[i].echo != NULL) g_assert_cmpstr(echo(w), ==, CX[i].echo);
        else g_assert_cmpstr(echo(w), ==, "C-x-");
        g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_NONE);
    }
    w->tab.container = NULL;
    w->tab.nb = NULL;
    g_object_unref(nb);
    /* C-x u: undo */
    GtkTextIter it;
    gtk_text_buffer_get_end_iter(w->tab.buffer, &it);
    gtk_text_buffer_insert(w->tab.buffer, &it, "!", -1);
    g_assert_true(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_U, 0));
    assert_text(w, "one two\nthree");
    g_assert_cmpstr(echo(w), ==, "Undo!");
    /* M-g */
    g_assert_true(key(w, GDK_KEY_G, GDK_ALT_MASK));
    g_assert_cmpstr(echo(w), ==, "M-g-");
    g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_META_G);
    g_assert_true(key(w, GDK_KEY_G, 0));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_GOTO_LINE);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Goto line: ");
    g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_NONE);
    emacs_close_minibuffer(&w->tab);
    g_string_truncate(events, 0);
    static const guint MG[] = {GDK_KEY_n, GDK_KEY_N, GDK_KEY_p, GDK_KEY_P};
    for (guint i = 0; i < G_N_ELEMENTS(MG); i++) {
        g_assert_true(key(w, GDK_KEY_g, GDK_ALT_MASK));
        emacs_echo(&w->tab, "-");
        g_assert_true(key(w, MG[i], 0));
        g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_NONE);
        /* a message in the echo area */
        g_assert_cmpstr(echo(w), !=, "-");
        g_assert_cmpstr(echo(w), !=, "");
        events_are("");
    }
    g_assert_true(key(w, GDK_KEY_g, GDK_ALT_MASK));
    g_assert_true(key(w, GDK_KEY_z, 0));
    events_are("");
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* C-h */
    g_assert_true(key(w, GDK_KEY_h, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(w), ==, "C-h-");
    g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_CTRL_H);
    g_assert_true(key(w, GDK_KEY_k, 0));
    g_assert_cmpstr(echo(w), ==, "C-h: no help command for this key (C-h . describes the symbol at point)");
    g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_NONE);
    g_assert_true(key(w, GDK_KEY_H, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_period, 0));
    g_assert_cmpstr(echo(w), ==, "C-h-");
    g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_NONE);
    /* C-M-h is not C-h; C-h after C-x is C-x's */
    emacs_echo(&w->tab, "");
    g_assert_false(key(w, GDK_KEY_h, GDK_CONTROL_MASK | GDK_ALT_MASK));
    g_assert_cmpstr(echo(w), ==, "");
    g_assert_true(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_h, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(w), ==, "Mark set (buffer)");
    /* C-g: the prefix, the mark, the minibuffer */
    g_assert_true(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    g_assert_true(st->emacs_mark_active);
    g_assert_true(key(w, GDK_KEY_x, GDK_ALT_MASK));
    g_assert_true(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_G, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_NONE);
    g_assert_false(st->emacs_mark_active);
    g_assert_cmpint(cursor(w), ==, bound(w));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    g_assert_cmpstr(echo(w), ==, "Quit");
    g_assert_false(gtk_widget_get_visible(st->emacs_mb_entry));
    /* a key not Emacs's */
    g_assert_false(key(w, GDK_KEY_a, 0));
    g_assert_false(key(w, GDK_KEY_F5, GDK_CONTROL_MASK));
    world_free(w);
}

static void move(World* w, guint keyval, GdkModifierType mods, gint expected) {
    g_assert_true(key(w, keyval, mods));
    g_assert_cmpint(cursor(w), ==, expected);
}

static void test_moves(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", "one two\nthree four\nfive");
    EditorModeState* st = &w->st;
    move(w, GDK_KEY_f, GDK_CONTROL_MASK, 1);
    move(w, GDK_KEY_F, GDK_CONTROL_MASK, 2);
    move(w, GDK_KEY_b, GDK_CONTROL_MASK, 1);
    move(w, GDK_KEY_B, GDK_CONTROL_MASK, 0);
    move(w, GDK_KEY_n, GDK_CONTROL_MASK, 8);
    move(w, GDK_KEY_N, GDK_CONTROL_MASK, 19);
    move(w, GDK_KEY_p, GDK_CONTROL_MASK, 8);
    move(w, GDK_KEY_P, GDK_CONTROL_MASK, 0);
    move(w, GDK_KEY_f, GDK_ALT_MASK, 3);
    move(w, GDK_KEY_F, GDK_ALT_MASK, 7);
    move(w, GDK_KEY_b, GDK_ALT_MASK, 4);
    move(w, GDK_KEY_B, GDK_ALT_MASK, 0);
    move(w, GDK_KEY_e, GDK_CONTROL_MASK, 7);
    move(w, GDK_KEY_E, GDK_CONTROL_MASK, 7); /* at the end already */
    move(w, GDK_KEY_a, GDK_CONTROL_MASK, 0);
    cursor_at(w, 3);
    move(w, GDK_KEY_A, GDK_CONTROL_MASK, 0);
    move(w, GDK_KEY_greater, GDK_ALT_MASK, 23);
    move(w, GDK_KEY_less, GDK_ALT_MASK, 0);
    g_assert_cmpint(bound(w), ==, 0);
    /* plain arrows: GtkTextView's own without the mark */
    g_assert_false(key(w, GDK_KEY_Right, 0));
    /* the mark: set, moves extend the region */
    cursor_at(w, 4);
    g_assert_true(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(w), ==, "Mark set");
    g_assert_true(st->emacs_mark_active);
    g_assert_true(st->emacs_last_set_mark);
    g_assert_cmpint(mark_of(w), ==, 4);
    g_assert_cmpstr(gtk_text_mark_get_name(st->emacs_mark), ==, "emacs_mark");
    g_assert_true(gtk_text_mark_get_left_gravity(st->emacs_mark));
    st->emacs_last_set_mark = FALSE;
    move(w, GDK_KEY_f, GDK_ALT_MASK, 7);
    g_assert_cmpint(bound(w), ==, 4);
    move(w, GDK_KEY_Right, 0, 8);
    move(w, GDK_KEY_Left, 0, 7);
    move(w, GDK_KEY_Down, 0, 8); /* to the next line's start */
    move(w, GDK_KEY_End, 0, 18);
    move(w, GDK_KEY_Up, 0, 0);
    move(w, GDK_KEY_f, GDK_ALT_MASK, 3);
    move(w, GDK_KEY_Home, 0, 0);
    move(w, GDK_KEY_End, 0, 7);
    move(w, GDK_KEY_End, 0, 7);
    g_assert_cmpint(bound(w), ==, 4);
    /* with a modifier: GtkTextView's */
    g_assert_false(key(w, GDK_KEY_Right, GDK_SHIFT_MASK));
    g_assert_false(key(w, GDK_KEY_Page_Down, 0));
    /* C-SPC C-SPC: the mark deactivated, activated again where it is */
    st->emacs_last_set_mark = TRUE;
    g_assert_true(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(w), ==, "Mark deactivated");
    g_assert_false(st->emacs_mark_active);
    g_assert_cmpint(cursor(w), ==, 7);
    g_assert_cmpint(bound(w), ==, 7);
    g_assert_true(key(w, GDK_KEY_at, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(w), ==, "Mark activated");
    g_assert_true(st->emacs_mark_active);
    g_assert_cmpint(mark_of(w), ==, 4);
    g_assert_cmpint(bound(w), ==, 4);
    /* C-SPC elsewhere moves the mark */
    st->emacs_last_set_mark = FALSE;
    cursor_at(w, 9);
    g_assert_true(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    g_assert_cmpint(mark_of(w), ==, 9);
    g_assert_cmpstr(echo(w), ==, "Mark set");
    /* without a mark, C-SPC C-SPC sets one */
    world_free(w);
    w = world_new("a.txt", "abc");
    w->st.emacs_last_set_mark = TRUE;
    g_assert_true(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(w), ==, "Mark set");
    g_assert_nonnull(w->st.emacs_mark);
    world_free(w);
}

static gchar* clip_text;

static void on_clip_text(GObject* src, GAsyncResult* res, gpointer data) {
    (void)data;
    clip_text = gdk_clipboard_read_text_finish(GDK_CLIPBOARD(src), res, NULL);
    if (clip_text == NULL) clip_text = g_strdup("(none)");
}

static gchar* clipboard_text(World* w) {
    g_clear_pointer(&clip_text, g_free);
    gdk_clipboard_read_text_async(gtk_widget_get_clipboard(w->tab.view), NULL, on_clip_text, NULL);
    for (gint i = 0; i < 2000 && clip_text == NULL; i++) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(500);
    }
    gchar* r = clip_text;
    clip_text = NULL;
    return r;
}

static void test_kill_yank(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", "one two\nthree four");
    EditorModeState* st = &w->st;
    /* C-k: to the line end, then the newline */
    cursor_at(w, 4);
    g_assert_true(key(w, GDK_KEY_k, GDK_CONTROL_MASK));
    assert_text(w, "one \nthree four");
    gchar* c = clipboard_text(w);
    g_assert_cmpstr(c, ==, "two");
    g_free(c);
    g_assert_true(key(w, GDK_KEY_K, GDK_CONTROL_MASK));
    assert_text(w, "one three four");
    c = clipboard_text(w);
    g_assert_cmpstr(c, ==, "\n");
    g_free(c);
    /* C-d, M-d, M-DEL */
    g_assert_true(key(w, GDK_KEY_d, GDK_CONTROL_MASK));
    assert_text(w, "one hree four");
    g_assert_true(key(w, GDK_KEY_D, GDK_ALT_MASK));
    assert_text(w, "one  four");
    cursor_at(w, 9);
    g_assert_true(key(w, GDK_KEY_d, GDK_CONTROL_MASK)); /* at the end: nothing */
    assert_text(w, "one  four");
    g_assert_true(key(w, GDK_KEY_BackSpace, GDK_ALT_MASK));
    assert_text(w, "one  ");
    g_assert_true(key(w, GDK_KEY_Delete, GDK_ALT_MASK));
    assert_text(w, "");
    /* undo / redo (GTK merges the deletions into undo steps) */
    g_assert_true(key(w, GDK_KEY_slash, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(w), ==, "Undo!");
    gchar* t1 = text_of(w);
    g_assert_cmpstr(t1, !=, "");
    g_assert_true(key(w, GDK_KEY_underscore, GDK_CONTROL_MASK));
    gchar* t2 = text_of(w);
    g_assert_cmpstr(t2, !=, t1);
    emacs_echo(&w->tab, "");
    g_assert_true(key(w, GDK_KEY_underscore, GDK_ALT_MASK));
    assert_text(w, t1);
    g_assert_cmpstr(echo(w), ==, "Redo!");
    /* C-S-_ is undo (C-_ comes first): redo never reached that way */
    emacs_echo(&w->tab, "");
    g_assert_true(key(w, GDK_KEY_underscore, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_cmpstr(echo(w), ==, "Undo!");
    assert_text(w, t2);
    g_free(t1);
    g_free(t2);
    /* the region: M-w copies and deactivates, C-w kills */
    gtk_text_buffer_set_text(w->tab.buffer, "alpha beta", -1);
    cursor_at(w, 0);
    st->emacs_last_set_mark = FALSE;
    g_assert_true(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    move(w, GDK_KEY_f, GDK_ALT_MASK, 5);
    g_assert_true(key(w, GDK_KEY_W, GDK_ALT_MASK));
    g_assert_cmpstr(echo(w), ==, "Kill ring save");
    g_assert_false(st->emacs_mark_active);
    g_assert_cmpint(bound(w), ==, 5);
    c = clipboard_text(w);
    g_assert_cmpstr(c, ==, "alpha");
    g_free(c);
    /* C-y at point, the region dropped first */
    st->emacs_last_set_mark = FALSE;
    cursor_at(w, 10);
    g_assert_true(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    move(w, GDK_KEY_b, GDK_ALT_MASK, 6);
    g_assert_true(key(w, GDK_KEY_y, GDK_CONTROL_MASK));
    g_assert_false(st->emacs_mark_active);
    g_assert_cmpstr(echo(w), ==, "Yank");
    settle(w, 100);
    assert_text(w, "alpha alphabeta");
    /* C-w */
    cursor_at(w, 0);
    st->emacs_last_set_mark = FALSE;
    g_assert_true(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    move(w, GDK_KEY_f, GDK_CONTROL_MASK, 1);
    g_assert_true(key(w, GDK_KEY_w, GDK_CONTROL_MASK));
    assert_text(w, "lpha alphabeta");
    g_assert_false(st->emacs_mark_active);
    g_assert_cmpstr(echo(w), ==, "Kill region");
    c = clipboard_text(w);
    g_assert_cmpstr(c, ==, "a");
    g_free(c);
    /* the case and fill keys */
    g_string_truncate(events, 0);
    cursor_at(w, 0);
    g_assert_true(key(w, GDK_KEY_u, GDK_ALT_MASK)); /* the word upcased */
    note_text(w);
    cursor_at(w, 0);
    g_assert_true(key(w, GDK_KEY_L, GDK_ALT_MASK)); /* downcased */
    note_text(w);
    cursor_at(w, 0);
    g_assert_true(key(w, GDK_KEY_c, GDK_ALT_MASK)); /* capitalized */
    note_text(w);
    events_are("[LPHA alphabeta][lpha alphabeta][Lpha alphabeta]");
    gtk_text_buffer_set_text(w->tab.buffer, "aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk llll mmmm nnnn oooo pppp", -1);
    cursor_at(w, 0);
    g_assert_true(key(w, GDK_KEY_Q, GDK_ALT_MASK)); /* filled at 72 columns */
    note_text(w);
    events_are("[aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj kkkk llll mmmm nnnn\noooo pppp]");
    g_assert_cmpstr(echo(w), ==, "fill-paragraph (72 cols)");
    /* M-%: query replace */
    g_assert_true(key(w, GDK_KEY_percent, GDK_ALT_MASK));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_QUERY_REPLACE_FIND);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Query replace: ");
    emacs_close_minibuffer(&w->tab);
    g_assert_true(key(w, GDK_KEY_5, GDK_ALT_MASK | GDK_SHIFT_MASK));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_QUERY_REPLACE_FIND);
    emacs_close_minibuffer(&w->tab);
    g_assert_false(key(w, GDK_KEY_5, GDK_ALT_MASK));
    /* code keys: messages without a server */
    static const struct {
        guint keyval;
        GdkModifierType mods;
    } CODE[] = {{GDK_KEY_period, GDK_ALT_MASK}, {GDK_KEY_question, GDK_ALT_MASK}, {GDK_KEY_comma, GDK_ALT_MASK},
                {GDK_KEY_comma, GDK_ALT_MASK | GDK_CONTROL_MASK}};
    for (guint i = 0; i < G_N_ELEMENTS(CODE); i++) {
        emacs_echo(&w->tab, "-");
        g_assert_true(key(w, CODE[i].keyval, CODE[i].mods));
        /* a message in the echo area */
        g_assert_cmpstr(echo(w), !=, "-");
        g_assert_cmpstr(echo(w), !=, "");
        events_are("");
    }
    g_assert_true(key(w, GDK_KEY_slash, GDK_ALT_MASK));
    g_assert_true(key(w, GDK_KEY_I, GDK_ALT_MASK | GDK_CONTROL_MASK));
    /* C-M-/ is not M-/: undo (C-/) */
    emacs_echo(&w->tab, "");
    g_assert_true(key(w, GDK_KEY_slash, GDK_ALT_MASK | GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(w), ==, "Undo!");
    g_assert_false(key(w, GDK_KEY_i, GDK_ALT_MASK));
    world_free(w);
}

static void test_pages(void) {
    if (no_display()) return;
    GString* text = g_string_new(NULL);
    for (gint i = 0; i < 200; i++) g_string_append_printf(text, "line %d\n", i);
    World* w = world_new("a.txt", text->str);
    g_string_free(text, TRUE);
    EditorModeState* st = &w->st;
    settle(w, 200);
    GtkAdjustment* adj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w->tab.scroll));
    gdouble page = gtk_adjustment_get_page_size(adj);
    g_assert_cmpfloat(page, >, 0);
    g_assert_true(key(w, GDK_KEY_v, GDK_CONTROL_MASK));
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(adj), page, 0.5);
    g_assert_true(key(w, GDK_KEY_V, GDK_CONTROL_MASK));
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(adj), 2 * page, 0.5);
    g_assert_true(key(w, GDK_KEY_v, GDK_ALT_MASK));
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(adj), page, 0.5);
    /* C-l: the cursor line middle, top, bottom */
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(w->tab.buffer, &it, 100);
    gtk_text_buffer_place_cursor(w->tab.buffer, &it);
    gint y, h;
    gtk_text_view_get_line_yrange(GTK_TEXT_VIEW(w->tab.view), &it, &y, &h);
    g_assert_cmpint(st->emacs_recenter_step, ==, 0);
    g_assert_true(key(w, GDK_KEY_l, GDK_CONTROL_MASK));
    settle(w, 50);
    g_assert_cmpint(st->emacs_recenter_step, ==, 1);
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(adj), y + h / 2 - (gint)page / 2, 1.5);
    g_assert_true(key(w, GDK_KEY_L, GDK_CONTROL_MASK));
    settle(w, 50);
    g_assert_cmpint(st->emacs_recenter_step, ==, 2);
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(adj), y, 1.5);
    g_assert_true(key(w, GDK_KEY_l, GDK_CONTROL_MASK));
    settle(w, 50);
    g_assert_cmpint(st->emacs_recenter_step, ==, 0);
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(adj), y + h - page, 1.5);
    world_free(w);
}

/* C-s / C-r (the entry emptied first: see test_isearch_exit) */
static void search(World* w, gboolean forward) {
    if (w->st.emacs_mini_mode == EMACS_MINI_NONE) gtk_editable_set_text(GTK_EDITABLE(w->st.emacs_mb_entry), "");
    g_assert_true(key(w, forward ? GDK_KEY_s : GDK_KEY_R, GDK_CONTROL_MASK));
    g_assert_cmpint(w->st.emacs_mini_mode, ==, forward ? EMACS_MINI_ISEARCH_FWD : EMACS_MINI_ISEARCH_BWD);
}

static void test_isearch(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", "foo bar foo\nFoo baz foo");
    EditorModeState* st = &w->st;
    cursor_at(w, 2);
    /* a selection is dropped, the mark deactivated */
    st->emacs_mark_active = TRUE;
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_offset(w->tab.buffer, &a, 2);
    gtk_text_buffer_get_iter_at_offset(w->tab.buffer, &b, 5);
    gtk_text_buffer_select_range(w->tab.buffer, &a, &b);
    search(w, TRUE);
    g_assert_false(st->emacs_mark_active);
    g_assert_cmpint(st->emacs_is_origin, ==, 2);
    g_assert_cmpint(cursor(w), ==, 2);
    g_assert_cmpint(bound(w), ==, 2);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "I-search: ");
    g_assert_false(gtk_widget_get_visible(st->emacs_mb_echo));
    g_assert_nonnull(st->emacs_is_steps);
    g_assert_cmpint(st->emacs_is_steps->len, ==, 0);
    /* typed: the next match from the origin, the others lit, the count */
    type(w, "f");
    g_assert_cmpint(st->emacs_is_steps->len, ==, 1);
    g_assert_true(st->emacs_is_has);
    g_assert_cmpint(st->emacs_is_ms, ==, 8);
    g_assert_cmpint(st->emacs_is_me, ==, 9);
    g_assert_cmpint(cursor(w), ==, 9);
    assert_tag(w, "emacs_isearch", "[8 9]");
    assert_tag(w, "emacs_isearch_lazy", "[0 1] [8 9] [12 13] [20 21]");
    g_assert_cmpstr(echo(w), ==, "[2/4]");
    g_assert_true(gtk_widget_get_visible(st->emacs_mb_echo));
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(w->tab.buffer);
    GtkTextTag* cur = gtk_text_tag_table_lookup(table, "emacs_isearch");
    GtkTextTag* lazy = gtk_text_tag_table_lookup(table, "emacs_isearch_lazy");
    g_assert_cmpint(gtk_text_tag_get_priority(cur), ==, gtk_text_tag_table_get_size(table) - 1);
    g_assert_cmpint(gtk_text_tag_get_priority(lazy), <, gtk_text_tag_get_priority(cur));
    gboolean bg_set = FALSE;
    g_object_get(cur, "background-set", &bg_set, NULL);
    g_assert_true(bg_set);
    type(w, "o");
    g_assert_cmpint(st->emacs_is_ms, ==, 8);
    g_assert_cmpint(cursor(w), ==, 10);
    g_assert_cmpstr(echo(w), ==, "[2/4]");
    g_assert_cmpstr(g_object_get_data(G_OBJECT(st->emacs_mb_entry), "isearch-query"), ==, "fo");
    /* C-s: the next ones, then failing, then wrapped */
    g_assert_true(mb_key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_is_ms, ==, 12);
    g_assert_cmpstr(echo(w), ==, "[3/4]");
    g_assert_true(mb_key(w, GDK_KEY_S, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_is_ms, ==, 20);
    g_assert_cmpstr(echo(w), ==, "[4/4]");
    g_assert_true(mb_key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_true(st->emacs_is_failing);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Failing I-search: ");
    g_assert_cmpstr(echo(w), ==, "[?/4]");
    g_assert_cmpint(st->emacs_is_ms, ==, 20);
    g_assert_true(mb_key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_false(st->emacs_is_failing);
    g_assert_true(st->emacs_is_wrapped);
    g_assert_cmpint(st->emacs_is_ms, ==, 0);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Wrapped I-search: ");
    g_assert_cmpstr(echo(w), ==, "[1/4]");
    /* C-r: the same match, the cursor at its start */
    g_assert_true(mb_key(w, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_is_ms, ==, 0);
    g_assert_cmpint(cursor(w), ==, 0);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Wrapped I-search backward: ");
    g_assert_true(mb_key(w, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_true(st->emacs_is_failing);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "Failing wrapped I-search backward: ");
    g_assert_true(mb_key(w, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_is_ms, ==, 20);
    g_assert_cmpint(cursor(w), ==, 20);
    g_assert_true(mb_key(w, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_is_ms, ==, 12);
    /* DEL: the steps back one by one */
    guint n = st->emacs_is_steps->len;
    g_assert_cmpint(n, ==, 10);
    g_assert_true(mb_key(w, GDK_KEY_BackSpace, 0));
    g_assert_cmpint(st->emacs_is_ms, ==, 20);
    g_assert_cmpint(st->emacs_is_steps->len, ==, n - 1);
    for (guint i = 0; i < n - 3; i++) g_assert_true(mb_key(w, GDK_KEY_BackSpace, 0));
    g_assert_cmpstr(entry(w), ==, "fo");
    g_assert_cmpint(st->emacs_is_ms, ==, 8);
    g_assert_true(st->emacs_is_forward);
    g_assert_false(st->emacs_is_wrapped);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "I-search: ");
    g_assert_true(mb_key(w, GDK_KEY_BackSpace, 0));
    g_assert_cmpstr(entry(w), ==, "f");
    g_assert_true(mb_key(w, GDK_KEY_BackSpace, 0));
    g_assert_cmpstr(entry(w), ==, "");
    g_assert_false(st->emacs_is_has);
    g_assert_cmpint(cursor(w), ==, 2);
    g_assert_cmpstr(echo(w), ==, "");
    g_assert_false(gtk_widget_get_visible(st->emacs_mb_echo));
    assert_tag(w, "emacs_isearch", "");
    assert_tag(w, "emacs_isearch_lazy", "");
    g_assert_true(mb_key(w, GDK_KEY_BackSpace, 0)); /* no step left */
    g_assert_cmpint(st->emacs_is_steps->len, ==, 0);
    /* C-w: the word after the match */
    type(w, "b");
    g_assert_cmpint(st->emacs_is_ms, ==, 4);
    g_assert_true(mb_key(w, GDK_KEY_w, GDK_CONTROL_MASK));
    g_assert_cmpstr(entry(w), ==, "bar");
    g_assert_cmpint(st->emacs_is_me, ==, 7);
    g_assert_cmpint(st->emacs_is_steps->len, ==, 2);
    g_assert_true(mb_key(w, GDK_KEY_BackSpace, 0));
    g_assert_cmpstr(entry(w), ==, "b");
    /* upper case: case-sensitive */
    g_assert_true(mb_key(w, GDK_KEY_BackSpace, 0));
    g_assert_cmpstr(entry(w), ==, "");
    g_assert_cmpint(st->emacs_is_steps->len, ==, 0);
    type(w, "F");
    g_assert_cmpint(st->emacs_is_ms, ==, 12);
    g_assert_cmpstr(echo(w), ==, "[1/1]");
    /* typing on failing stays failing */
    type(w, "x");
    g_assert_true(st->emacs_is_failing);
    type(w, "y");
    g_assert_true(st->emacs_is_failing);
    g_assert_cmpint(st->emacs_is_ms, ==, 12);
    /* C-g: the failing part dropped first, then cancelled */
    g_assert_true(mb_key(w, GDK_KEY_g, GDK_CONTROL_MASK));
    g_assert_cmpstr(entry(w), ==, "F");
    g_assert_false(st->emacs_is_failing);
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_ISEARCH_FWD);
    g_assert_true(mb_key(w, GDK_KEY_Escape, 0));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    g_assert_cmpint(cursor(w), ==, 2);
    g_assert_cmpstr(echo(w), ==, "Quit");
    g_assert_cmpint(st->emacs_is_steps->len, ==, 0);
    assert_tag(w, "emacs_isearch", "");
    assert_tag(w, "emacs_isearch_lazy", "");
    g_assert_null(st->emacs_last_search);
    world_free(w);
}

static void test_isearch_exit(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", "foo bar foo\nbaz");
    EditorModeState* st = &w->st;
    emacs_isearch_exit(&w->tab, TRUE); /* not searching: nothing */
    g_assert_cmpstr(echo(w), ==, "Emacs mode ready");
    /* RET: kept, the mark at the origin, the query remembered */
    cursor_at(w, 1);
    search(w, TRUE);
    type(w, "ba");
    g_assert_true(mb_key(w, GDK_KEY_Return, 0));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    g_assert_cmpint(cursor(w), ==, 6);
    g_assert_cmpstr(st->emacs_last_search, ==, "ba");
    g_assert_cmpint(mark_of(w), ==, 1);
    g_assert_cmpstr(echo(w), ==, "Mark saved where search started");
    assert_tag(w, "emacs_isearch_lazy", "");
    g_assert_true(gtk_widget_is_focus(w->tab.view));
    /* a wrapped search accepted: the next one starts unwrapped */
    cursor_at(w, 13);
    search(w, TRUE);
    type(w, "fo");
    g_assert_true(mb_key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_true(mb_key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_true(st->emacs_is_wrapped);
    emacs_isearch_exit(&w->tab, TRUE);
    search(w, TRUE);
    g_assert_false(st->emacs_is_wrapped);
    type(w, "o");
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "I-search: ");
    emacs_isearch_exit(&w->tab, FALSE);
    g_free(st->emacs_last_search);
    st->emacs_last_search = g_strdup("ba");
    gtk_editable_set_text(GTK_EDITABLE(st->emacs_mb_entry), "ba");
    cursor_at(w, 6);
    st->emacs_is_origin = 1;
    /* C behaviour kept: the entry still holds "ba", so opening the next
     * search runs one stale step that puts the cursor back where the
     * previous search started, and the new search starts there */
    g_assert_true(key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_is_origin, ==, 1);
    g_assert_cmpint(cursor(w), ==, 1);
    g_assert_cmpstr(entry(w), ==, "");
    g_assert_cmpint(st->emacs_is_steps->len, ==, 0);
    emacs_isearch_exit(&w->tab, FALSE);
    cursor_at(w, 6);
    /* C-s C-s: the last search again; C-r C-r backward */
    search(w, TRUE);
    g_assert_true(mb_key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_cmpstr(entry(w), ==, "ba");
    g_assert_cmpint(st->emacs_is_ms, ==, 12);
    g_assert_cmpint(st->emacs_is_steps->len, ==, 1);
    g_assert_true(mb_key(w, GDK_KEY_KP_Enter, 0));
    g_assert_cmpint(mark_of(w), ==, 6); /* moved */
    search(w, FALSE);
    g_assert_cmpstr(label(st->emacs_mb_prompt), ==, "I-search backward: ");
    g_assert_true(mb_key(w, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_is_ms, ==, 12); /* ending at the origin */
    g_assert_true(mb_key(w, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_is_ms, ==, 4);
    g_assert_cmpint(cursor(w), ==, 4);
    g_assert_cmpstr(echo(w), ==, "[1/2]");
    /* backward typing extends at the match */
    type(w, "r");
    g_assert_cmpint(st->emacs_is_ms, ==, 4);
    g_assert_cmpstr(entry(w), ==, "bar");
    /* accepted where it started: no mark message */
    emacs_isearch_exit(&w->tab, TRUE);
    cursor_at(w, 3);
    search(w, TRUE);
    emacs_isearch_exit(&w->tab, TRUE);
    g_assert_cmpstr(echo(w), ==, "");
    g_assert_cmpstr(st->emacs_last_search, ==, "bar"); /* an empty query keeps it */
    /* C-s with nothing searched before: nothing */
    g_clear_pointer(&st->emacs_last_search, g_free);
    search(w, TRUE);
    g_assert_true(mb_key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_cmpstr(entry(w), ==, "");
    g_assert_cmpint(st->emacs_is_steps->len, ==, 0);
    st->emacs_last_search = g_strdup("");
    g_assert_true(mb_key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_is_steps->len, ==, 0);
    /* C-g with an empty query: cancelled */
    g_assert_true(mb_key(w, GDK_KEY_G, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* C-g with a failing query from the start: cancelled at once */
    search(w, TRUE);
    type(w, "zz");
    g_assert_true(st->emacs_is_failing);
    g_assert_cmpint(st->emacs_is_steps->len, ==, 2);
    gtk_editable_set_text(GTK_EDITABLE(st->emacs_mb_entry), "q");
    g_array_set_size(st->emacs_is_steps, 0);
    g_assert_true(mb_key(w, GDK_KEY_g, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    g_assert_cmpint(cursor(w), ==, 3);
    /* another key: the search ends and the key runs */
    search(w, TRUE);
    type(w, "baz");
    g_assert_true(mb_key(w, GDK_KEY_a, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    g_assert_cmpstr(st->emacs_last_search, ==, "baz");
    g_assert_cmpint(cursor(w), ==, 12);
    search(w, TRUE);
    type(w, "foo");
    g_assert_true(mb_key(w, GDK_KEY_x, GDK_ALT_MASK));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_MX);
    emacs_close_minibuffer(&w->tab);
    /* a motion: ended, the view moves */
    cursor_at(w, 0);
    search(w, TRUE);
    type(w, "bar");
    g_assert_cmpint(cursor(w), ==, 7);
    g_assert_true(mb_key(w, GDK_KEY_Right, 0));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    g_assert_cmpint(cursor(w), ==, 8);
    search(w, TRUE);
    type(w, "baz");
    g_assert_true(mb_key(w, GDK_KEY_Home, 0));
    g_assert_cmpint(cursor(w), ==, 12);
    /* with the mark active, Emacs moves it */
    st->emacs_last_set_mark = FALSE;
    g_assert_true(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    search(w, TRUE);
    g_assert_false(st->emacs_mark_active);
    type(w, "z");
    g_assert_true(mb_key(w, GDK_KEY_Tab, 0));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    /* characters and modifiers alone: the entry's */
    search(w, TRUE);
    g_assert_false(mb_key(w, GDK_KEY_a, 0));
    g_assert_false(mb_key(w, GDK_KEY_Control_L, GDK_CONTROL_MASK));
    g_assert_false(mb_key(w, GDK_KEY_ISO_Level3_Shift, 0));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_ISEARCH_FWD);
    g_assert_true(mb_key(w, GDK_KEY_BackSpace, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_NONE);
    world_free(w);
}

static void test_isearch_many(void) {
    if (no_display()) return;
    gchar* text = g_strnfill(10002, 'a');
    World* w = world_new("a.txt", text);
    g_free(text);
    search(w, TRUE);
    type(w, "a");
    g_assert_cmpstr(w->st.emacs_mb_echo != NULL ? echo(w) : NULL, ==, "[1/10000+]");
    g_assert_true(mb_key(w, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_true(mb_key(w, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(w), ==, "[?/10000+]");
    emacs_isearch_exit(&w->tab, FALSE);
    world_free(w);
    /* C-w with no word left: the rest of the buffer */
    w = world_new("a.txt", "foo bar  ");
    search(w, TRUE);
    type(w, "bar");
    g_assert_true(mb_key(w, GDK_KEY_w, GDK_CONTROL_MASK));
    g_assert_cmpstr(entry(w), ==, "bar  ");
    g_assert_cmpint(w->st.emacs_is_me, ==, 9);
    world_free(w);
    /* accents: lower case folds, upper case does not */
    w = world_new("a.txt", "é É e");
    search(w, TRUE);
    type(w, "É");
    g_assert_cmpstr(echo(w), ==, "[1/1]");
    g_assert_cmpint(w->st.emacs_is_ms, ==, 2);
    g_assert_true(mb_key(w, GDK_KEY_BackSpace, 0));
    type(w, "é");
    g_assert_cmpstr(echo(w), ==, "[1/2]");
    world_free(w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    events = g_string_new(NULL);
    g_timeout_add(5, answer_close, NULL);
    g_test_add_func("/editor_emacs/build", test_build);
    g_test_add_func("/editor_emacs/echo", test_echo);
    g_test_add_func("/editor_emacs/prompt", test_prompt);
    g_test_add_func("/editor_emacs/completion", test_completion);
    g_test_add_func("/editor_emacs/mx", test_mx);
    g_test_add_func("/editor_emacs/save_revert", test_save_revert);
    g_test_add_func("/editor_emacs/prefixes", test_prefixes);
    g_test_add_func("/editor_emacs/moves", test_moves);
    g_test_add_func("/editor_emacs/kill_yank", test_kill_yank);
    g_test_add_func("/editor_emacs/pages", test_pages);
    g_test_add_func("/editor_emacs/isearch", test_isearch);
    g_test_add_func("/editor_emacs/isearch_exit", test_isearch_exit);
    g_test_add_func("/editor_emacs/isearch_many", test_isearch_many);
    return g_test_run();
}

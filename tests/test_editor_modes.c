/* Unit tests of editor_modes (rust/lookin/src/editor/editor_modes.rs): the
 * state and the three bars made for a tab (the old status line hidden),
 * the mode applied (the bar shown, Emacs overwrite off, Vim's engine), the
 * state freed; the text commands (alignments with and without a width,
 * fill paragraph, the case changes, indent / unindent, find forward and
 * backward with and without wrapping, replace one and all, go to a line,
 * the wrapping toggled); save as (relative to the file or to the base
 * folder, absolute, empty, a folder that is missing with its message per
 * mode, the tab renamed and its label); the file's text (a final break,
 * Vim's fixeol given to every view of the buffer); the status bars of each
 * mode and their refresh; the keys (C-u in Emacs and not in Vim, the tab
 * keys of Notepad and Vim stepping the notebook, modifiers keeping C-u,
 * Ctrl+Q left alone, no state), the keys claimed (only with the focus in
 * the view), the pending prefixes cancelled, messages per mode, the tab
 * label (modified, a buffer), the bars' clip and shrinkable labels, the
 * watch's hooks (auto reload per mode, notices). Needs a display (GTK):
 * skipped without one. */
#include "editor/editor.h"
#include "core/app_events.h"
#include "editor/editor_fold.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "editor/editor_watch.h"
#include "vim/vim_engine.h"
#include "display_test.h"
#include <glib/gstdio.h>
#ifdef HAVE_GSV
#include <gtksourceview/gtksource.h>
#endif
#include <string.h>

static GString* events;

static void on_files(AppData* a) {
    (void)a;
    g_string_append(events, "[files]");
}
static void on_status(AppData* a) {
    (void)a;
    g_string_append(events, "[status]");
}

typedef struct {
    AppData* app;
    EditorTab* tab;
    GtkWidget* win;
    GtkWidget* nb;
    gchar* dir;
} World;

static void wait_ms(guint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static World* world_new(const gchar* name, EditorMode mode, const gchar* text) {
    World* w = g_new0(World, 1);
    w->dir = g_dir_make_tmp("test-editor-modes-XXXXXX", NULL);
    w->app = g_new0(AppData, 1);
    w->app->base_dir = g_strdup(w->dir);
    app_events_subscribe(w->app, APP_EVENT_FILES_CHANGED, on_files);
    app_events_subscribe(w->app, APP_EVENT_STATUS_CHANGED, on_status);
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 600, 300);
    w->app->window = GTK_WINDOW(w->win);
    w->nb = gtk_notebook_new();
    gtk_window_set_child(GTK_WINDOW(w->win), w->nb);
    EditorTab* t = g_new0(EditorTab, 1);
    w->tab = t;
    t->app = w->app;
    t->name = g_strdup(name);
    t->mode = mode;
#ifdef HAVE_GSV
    t->buffer = GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL));
#else
    t->buffer = gtk_text_buffer_new(NULL);
#endif
    gtk_text_buffer_set_text(t->buffer, text, -1);
    gtk_text_buffer_set_modified(t->buffer, FALSE);
    GtkTextIter s;
    gtk_text_buffer_get_start_iter(t->buffer, &s);
    gtk_text_buffer_place_cursor(t->buffer, &s);
    t->view = gtk_text_view_new_with_buffer(t->buffer);
    t->scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(t->scroll), t->view);
    gtk_widget_set_vexpand(t->scroll, TRUE);
    t->container = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(t->container), t->scroll);
    t->status_bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(t->container), t->status_bar);
    t->tab_label = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0));
    gtk_box_append(GTK_BOX(t->tab_label), gtk_image_new());
    gtk_box_append(GTK_BOX(t->tab_label), gtk_label_new("-"));
    gtk_notebook_append_page(GTK_NOTEBOOK(w->nb), gtk_label_new("first"), NULL);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->nb), t->container, t->tab_label);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->nb), gtk_label_new("third"), NULL);
    t->nb = w->nb;
    w->app->editors = g_list_append(NULL, t);
    editor_modes_init_watch_hooks();
    editor_modes_init_tab(w->app, t);
    gtk_window_present(GTK_WINDOW(w->win));
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w->nb), 1);
    wait_ms(30);
    g_string_truncate(events, 0);
    return w;
}

static void world_free(World* w) {
    EditorTab* t = w->tab;
    editor_watch_free(w->app);
    g_signal_handlers_disconnect_matched(t->buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, t);
    editor_modes_free_tab(t);
    gtk_window_destroy(GTK_WINDOW(w->win));
    wait_ms(10);
    g_object_unref(t->tab_label);
    g_object_unref(t->buffer);
    g_free(t->path);
    g_free(t->name);
    g_free(t);
    g_list_free(w->app->editors);
    g_free(w->app->base_dir);
    g_free(w->app);
    gchar* argv[] = {"rm", "-rf", w->dir, NULL};
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(w->dir);
    g_free(w);
}

static EditorModeState* st_of(World* w) {
    return w->tab->mode_state;
}

static gchar* text_of(World* w) {
    GtkTextIter a, e;
    gtk_text_buffer_get_bounds(w->tab->buffer, &a, &e);
    return gtk_text_buffer_get_text(w->tab->buffer, &a, &e, TRUE);
}

static void assert_text(World* w, const gchar* expected) {
    gchar* t = text_of(w);
    g_assert_cmpstr(t, ==, expected);
    g_free(t);
}

static void select_range(World* w, gint ins, gint bound) {
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_offset(w->tab->buffer, &a, ins);
    gtk_text_buffer_get_iter_at_offset(w->tab->buffer, &b, bound);
    gtk_text_buffer_select_range(w->tab->buffer, &a, &b);
}

static void cursor_at(World* w, gint offset) {
    select_range(w, offset, offset);
}

/* The selection as "insert-bound" offsets */
static gchar* selection(World* w) {
    GtkTextIter a, b;
    GtkTextBuffer* buf = w->tab->buffer;
    gtk_text_buffer_get_iter_at_mark(buf, &a, gtk_text_buffer_get_insert(buf));
    gtk_text_buffer_get_iter_at_mark(buf, &b, gtk_text_buffer_get_selection_bound(buf));
    return g_strdup_printf("%d-%d", gtk_text_iter_get_offset(&a), gtk_text_iter_get_offset(&b));
}

static void assert_selection(World* w, const gchar* expected) {
    gchar* s = selection(w);
    g_assert_cmpstr(s, ==, expected);
    g_free(s);
}

static const gchar* label(GtkWidget* l) {
    return gtk_label_get_text(GTK_LABEL(l));
}

static const gchar* tab_title(World* w) {
    return label(gtk_widget_get_last_child(w->tab->tab_label));
}

/* The tag ranges of name as "[a b]" */
static gchar* tag_ranges(World* w, const gchar* name) {
    GtkTextBuffer* b = w->tab->buffer;
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), name);
    GString* s = g_string_new(NULL);
    if (t == NULL) return g_string_free(s, FALSE);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(b, &it);
    do {
        if (gtk_text_iter_starts_tag(&it, t)) g_string_append_printf(s, "[%d", gtk_text_iter_get_offset(&it));
        if (gtk_text_iter_ends_tag(&it, t)) g_string_append_printf(s, " %d]", gtk_text_iter_get_offset(&it));
    } while (gtk_text_iter_forward_to_tag_toggle(&it, t));
    return g_string_free(s, FALSE);
}

static void assert_tag(World* w, const gchar* name, const gchar* expected) {
    gchar* r = tag_ranges(w, name);
    g_assert_cmpstr(r, ==, expected);
    g_free(r);
}

static gchar* file_text(const gchar* path) {
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) return NULL;
    return text;
}

/* ------------------------------------------------------------------------- */

static void test_init_apply_free(void) {
    if (no_display()) return;
    World* w = world_new("notes.txt", EDITOR_MODE_NOTEPAD, "one\ntwo");
    EditorTab* t = w->tab;
    EditorModeState* st = st_of(w);
    g_assert_nonnull(st);
    g_assert_true(st->tab == t);
    g_assert_true(st->app == w->app);
    /* The three bars after the old status line, hidden; Notepad's shown */
    g_assert_false(gtk_widget_get_visible(t->status_bar));
    g_assert_true(gtk_widget_get_next_sibling(t->status_bar) == st->np_box);
    g_assert_true(gtk_widget_get_next_sibling(st->np_box) == st->emacs_box);
    g_assert_true(gtk_widget_get_next_sibling(st->emacs_box) == st->vim_box);
    g_assert_true(gtk_widget_get_visible(st->np_box));
    g_assert_false(gtk_widget_get_visible(st->emacs_box));
    g_assert_false(gtk_widget_get_visible(st->vim_box));
    /* The alignment tags made */
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(t->buffer);
    static const struct {
        const gchar* name;
        GtkJustification just;
    } TAGS[] = {{"align-left", GTK_JUSTIFY_LEFT},
                {"align-center", GTK_JUSTIFY_CENTER},
                {"align-right", GTK_JUSTIFY_RIGHT},
                {"align-fill", GTK_JUSTIFY_FILL}};
    for (guint i = 0; i < G_N_ELEMENTS(TAGS); i++) {
        GtkTextTag* tag = gtk_text_tag_table_lookup(table, TAGS[i].name);
        g_assert_nonnull(tag);
        GtkJustification just;
        g_object_get(tag, "justification", &just, NULL);
        g_assert_cmpint(just, ==, TAGS[i].just);
    }
    /* Emacs: Notepad's find bar closed, its bar, overwrite off, the status
     * event */
    g_assert_true(editor_modes_handle_key(w->app, t, GDK_KEY_f, 0, GDK_CONTROL_MASK));
    g_assert_true(gtk_widget_get_visible(st->np_find_bar));
    g_string_truncate(events, 0);
    gtk_text_view_set_overwrite(GTK_TEXT_VIEW(t->view), TRUE);
    editor_modes_apply_mode(w->app, t, EDITOR_MODE_EMACS);
    g_assert_cmpint(t->mode, ==, EDITOR_MODE_EMACS);
    g_assert_false(gtk_widget_get_visible(st->np_box));
    g_assert_true(gtk_widget_get_visible(st->emacs_box));
    g_assert_false(gtk_text_view_get_overwrite(GTK_TEXT_VIEW(t->view)));
    g_assert_false(gtk_widget_get_visible(st->np_find_bar));
    g_assert_cmpstr(events->str, ==, "[status]");
    g_assert_cmpstr(label(st->emacs_ml_bufname), ==, "notes.txt");
    /* Vim, without app: no event */
    g_string_truncate(events, 0);
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_VIM);
    g_assert_true(gtk_widget_get_visible(st->vim_box));
    g_assert_false(gtk_widget_get_visible(st->emacs_box));
    g_assert_cmpstr(label(st->vim_sl_mode), ==, "NORMAL");
    g_assert_cmpstr(events->str, ==, "");
    /* Org-mode: text mode off */
    t->text_mode = TRUE;
    editor_modes_apply_mode(w->app, t, EDITOR_MODE_ORGMODE);
    g_assert_false(t->text_mode);
    g_assert_true(gtk_widget_get_visible(st->emacs_box));
    g_assert_false(gtk_widget_get_visible(st->vim_box));
    /* Back to Notepad */
    gtk_text_view_set_overwrite(GTK_TEXT_VIEW(t->view), TRUE);
    editor_modes_apply_mode(w->app, t, EDITOR_MODE_NOTEPAD);
    g_assert_true(gtk_widget_get_visible(st->np_box));
    g_assert_false(gtk_text_view_get_overwrite(GTK_TEXT_VIEW(t->view)));
    /* NULL tab, NULL state: nothing */
    editor_modes_apply_mode(w->app, NULL, EDITOR_MODE_VIM);
    editor_modes_init_tab(w->app, NULL);
    editor_modes_free_tab(NULL);
    /* Freed: the state gone, twice is nothing */
    editor_modes_free_tab(t);
    g_assert_null(t->mode_state);
    editor_modes_free_tab(t);
    editor_modes_apply_mode(w->app, t, EDITOR_MODE_VIM);
    g_assert_cmpint(t->mode, ==, EDITOR_MODE_NOTEPAD);
    world_free(w);
}

static void test_align(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "  ab  \ncd\n\nef");
    /* No width: the tag only, on the cursor's line */
    cursor_at(w, 3);
    editor_mode_align_text(w->tab, GTK_JUSTIFY_CENTER, 0);
    assert_text(w, "  ab  \ncd\n\nef");
    assert_tag(w, "align-center", "[0 6]");
    editor_mode_align_text(w->tab, GTK_JUSTIFY_RIGHT, -1);
    assert_tag(w, "align-center", "");
    assert_tag(w, "align-right", "[0 6]");
    /* A width: centred / right / left by spaces, the text stripped */
    editor_mode_align_text(w->tab, GTK_JUSTIFY_CENTER, 10);
    assert_text(w, "    ab\ncd\n\nef");
    editor_mode_align_text(w->tab, GTK_JUSTIFY_RIGHT, 10);
    assert_text(w, "        ab\ncd\n\nef");
    editor_mode_align_text(w->tab, GTK_JUSTIFY_LEFT, 10);
    assert_text(w, "ab\ncd\n\nef");
    /* Wider than the width: no padding */
    editor_mode_align_text(w->tab, GTK_JUSTIFY_RIGHT, 1);
    assert_text(w, "ab\ncd\n\nef");
    /* Fill: the tag, the text kept */
    editor_mode_align_text(w->tab, GTK_JUSTIFY_FILL, 10);
    assert_text(w, "ab\ncd\n\nef");
    assert_tag(w, "align-fill", "[0 2]");
    /* A selection over lines (the empty one kept empty), to the end of its
     * last line */
    select_range(w, 0, 4);
    editor_mode_align_text(w->tab, GTK_JUSTIFY_RIGHT, 4);
    assert_text(w, "  ab\n  cd\n\nef");
    /* A selection from an empty line (as the C did: the empty line's end
     * is the next line's end, the two lines become one) */
    select_range(w, 10, 11);
    editor_mode_align_text(w->tab, GTK_JUSTIFY_CENTER, 6);
    assert_text(w, "  ab\n  cd\n  ef");
    /* A selection ending at a line start: to the end of that line */
    select_range(w, 0, 5);
    editor_mode_align_text(w->tab, GTK_JUSTIFY_LEFT, 6);
    assert_text(w, "ab\ncd\n  ef");
    /* An odd room: the half rounded down */
    gtk_text_buffer_set_text(w->tab->buffer, "abc", -1);
    cursor_at(w, 0);
    editor_mode_align_text(w->tab, GTK_JUSTIFY_CENTER, 10);
    assert_text(w, "   abc");
    editor_mode_align_text(w->tab, GTK_JUSTIFY_RIGHT, 10);
    assert_text(w, "       abc");
    editor_mode_align_text(w->tab, GTK_JUSTIFY_RIGHT, 3); /* just fits */
    assert_text(w, "abc");
    /* An empty line stays empty */
    gtk_text_buffer_set_text(w->tab->buffer, "ab\n", -1);
    cursor_at(w, 3);
    editor_mode_align_text(w->tab, GTK_JUSTIFY_CENTER, 10);
    assert_text(w, "ab\n");
    assert_tag(w, "align-center", "");
    editor_mode_align_text(NULL, GTK_JUSTIFY_CENTER, 6);
    world_free(w);
}

static void test_fill(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", EDITOR_MODE_NOTEPAD,
                         "intro\n\naaaa bbbb cccc\ndddd   eeee ffff gggg\n\nlast one");
    /* The paragraph from the cursor at its start, filled at 21 columns; as
     * the C did, the line break ending it goes too (the blank line after it
     * with it) */
    cursor_at(w, 7);
    editor_mode_format_paragraph(w->tab, 21);
    assert_text(w, "intro\n\naaaa bbbb cccc dddd\neeee ffff gggg\nlast one");
    /* 20 or less: 72 */
    cursor_at(w, 7);
    editor_mode_format_paragraph(w->tab, 20);
    assert_text(w, "intro\n\naaaa bbbb cccc dddd eeee ffff gggg last one");
    /* The cursor inside the paragraph's first line: as the C did, the search
     * starts a line up, here the paragraph before */
    gtk_text_buffer_set_text(w->tab->buffer, "intro\n\naaaa bbbb\ncccc", -1);
    cursor_at(w, 10);
    editor_mode_format_paragraph(w->tab, 30);
    assert_text(w, "intro\naaaa bbbb\ncccc");
    /* A selection: those words only */
    gtk_text_buffer_set_text(w->tab->buffer, "a  b\nc d", -1);
    select_range(w, 0, 6);
    editor_mode_format_paragraph(w->tab, 25);
    assert_text(w, "a b c d");
    /* The last paragraph, a word longer than the width */
    gtk_text_buffer_set_text(w->tab->buffer, "x\n\nabcdefghijklmnopqrstuvwxyz0123 b", -1);
    cursor_at(w, 3);
    editor_mode_format_paragraph(w->tab, 21);
    assert_text(w, "x\n\nabcdefghijklmnopqrstuvwxyz0123\nb");
    /* A line of the width exactly stays one */
    gtk_text_buffer_set_text(w->tab->buffer, "aaaa bbbb cccc dddd e\tf", -1);
    cursor_at(w, 0);
    editor_mode_format_paragraph(w->tab, 21);
    assert_text(w, "aaaa bbbb cccc dddd e\nf");
    editor_mode_format_paragraph(NULL, 21);
    world_free(w);
}

static void test_case_indent(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "héllo wörld\nsecond line");
    /* No selection: to the end of the word */
    cursor_at(w, 0);
    editor_mode_change_case(w->tab, CASE_UPPER);
    assert_text(w, "HÉLLO wörld\nsecond line");
    cursor_at(w, 2);
    editor_mode_change_case(w->tab, CASE_LOWER);
    assert_text(w, "HÉllo wörld\nsecond line");
    /* A selection */
    select_range(w, 0, 11);
    editor_mode_change_case(w->tab, CASE_TOGGLE);
    assert_text(w, "héLLO WÖRLD\nsecond line");
    select_range(w, 0, 23);
    editor_mode_change_case(w->tab, CASE_CAPITALIZE);
    assert_text(w, "Héllo Wörld\nSecond Line");
    /* Nothing to change: at the end */
    cursor_at(w, 23);
    editor_mode_change_case(w->tab, CASE_UPPER);
    assert_text(w, "Héllo Wörld\nSecond Line");
    /* Indent the cursor's line, then the selected lines; unindent by up to
     * four spaces or one tab */
    cursor_at(w, 13);
    editor_mode_indent_selection(w->tab, FALSE);
    assert_text(w, "Héllo Wörld\n    Second Line");
    select_range(w, 20, 2);
    editor_mode_indent_selection(w->tab, FALSE);
    assert_text(w, "    Héllo Wörld\n        Second Line");
    gtk_text_buffer_set_text(w->tab->buffer, "      six\n\ttab\n  two\nnone\n\t\tx", -1);
    select_range(w, 0, 30);
    editor_mode_indent_selection(w->tab, TRUE);
    assert_text(w, "  six\ntab\ntwo\nnone\n\tx");
    editor_mode_change_case(NULL, CASE_UPPER);
    editor_mode_indent_selection(NULL, FALSE);
    world_free(w);
}

static void test_find_replace(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "foo bar foo\nFoo baz foo");
    /* Forward from the cursor, the match selected; again from its end */
    cursor_at(w, 1);
    g_assert_true(editor_mode_find_next(w->tab, "foo", TRUE, FALSE));
    assert_selection(w, "8-11");
    g_assert_true(editor_mode_find_next(w->tab, "foo", TRUE, FALSE));
    assert_selection(w, "20-23"); /* case matters */
    g_assert_false(editor_mode_find_next(w->tab, "foo", TRUE, FALSE));
    assert_selection(w, "20-23");
    g_assert_true(editor_mode_find_next(w->tab, "foo", TRUE, TRUE)); /* wrapped */
    assert_selection(w, "0-3");
    /* Backward from the selection's start */
    g_assert_false(editor_mode_find_next(w->tab, "foo", FALSE, FALSE));
    g_assert_true(editor_mode_find_next(w->tab, "foo", FALSE, TRUE));
    assert_selection(w, "20-23");
    g_assert_true(editor_mode_find_next(w->tab, "foo", FALSE, FALSE));
    assert_selection(w, "8-11");
    cursor_at(w, 9);
    g_assert_true(editor_mode_find_next(w->tab, "o", FALSE, FALSE));
    assert_selection(w, "2-3");
    /* Wrapping stops at the cursor: a match across it is not found */
    gtk_text_buffer_set_text(w->tab->buffer, "xx foo", -1);
    cursor_at(w, 4);
    g_assert_false(editor_mode_find_next(w->tab, "foo", TRUE, TRUE));
    cursor_at(w, 4);
    g_assert_false(editor_mode_find_next(w->tab, "foo", FALSE, TRUE));
    gtk_text_buffer_set_text(w->tab->buffer, "foo bar foo\nFoo baz foo", -1);
    /* The match scrolled to */
    GString* lines = g_string_new(NULL);
    for (gint i = 0; i < 300; i++) g_string_append_printf(lines, "line %d\n", i);
    g_string_append(lines, "target");
    gtk_text_buffer_set_text(w->tab->buffer, lines->str, -1);
    g_string_free(lines, TRUE);
    cursor_at(w, 0);
    wait_ms(50);
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w->tab->view));
    g_assert_cmpfloat(gtk_adjustment_get_value(v), ==, 0);
    g_assert_true(editor_mode_find_next(w->tab, "target", TRUE, FALSE));
    wait_ms(100);
    g_assert_cmpfloat(gtk_adjustment_get_value(v), >, 0);
    gtk_text_buffer_set_text(w->tab->buffer, "foo bar foo\nFoo baz foo", -1);
    /* Not found, empty, NULL */
    g_assert_false(editor_mode_find_next(w->tab, "zzz", TRUE, TRUE));
    g_assert_false(editor_mode_find_next(w->tab, "", TRUE, TRUE));
    g_assert_false(editor_mode_find_next(w->tab, NULL, TRUE, TRUE));
    g_assert_false(editor_mode_find_next(NULL, "foo", TRUE, TRUE));
    /* Replace one: the selected match, then the next one selected */
    select_range(w, 8, 11);
    g_assert_cmpint(editor_mode_replace(w->tab, "foo", "X", FALSE), ==, 1);
    assert_text(w, "foo bar X\nFoo baz foo");
    assert_selection(w, "18-21");
    /* A selection that is not the query: the next match */
    select_range(w, 0, 2);
    g_assert_cmpint(editor_mode_replace(w->tab, "foo", "Y", FALSE), ==, 1);
    assert_text(w, "foo bar X\nFoo baz Y");
    assert_selection(w, "0-3"); /* the next (wrapped) */
    g_assert_cmpint(editor_mode_replace(w->tab, "nope", "Y", FALSE), ==, 0);
    /* All, NULL replacement as empty; the replacement holding the query */
    g_assert_cmpint(editor_mode_replace(w->tab, "o", "oo", TRUE), ==, 4);
    assert_text(w, "foooo bar X\nFoooo baz Y");
    g_assert_cmpint(editor_mode_replace(w->tab, "oo", NULL, TRUE), ==, 4);
    assert_text(w, "f bar X\nF baz Y");
    /* One undo step */
    gtk_text_buffer_undo(w->tab->buffer);
    assert_text(w, "foooo bar X\nFoooo baz Y");
    /* The text ending with the query */
    gtk_text_buffer_set_text(w->tab->buffer, "ab", -1);
    g_assert_cmpint(editor_mode_replace(w->tab, "b", "", TRUE), ==, 1);
    assert_text(w, "a");
    g_assert_cmpint(editor_mode_replace(w->tab, "", "x", TRUE), ==, 0);
    g_assert_cmpint(editor_mode_replace(NULL, "a", "x", TRUE), ==, 0);
    world_free(w);
}

static void test_goto_wrap(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "one\ntwo\nthree");
    editor_mode_goto_line(w->tab, 2);
    assert_selection(w, "4-4");
    g_assert_cmpstr(label(st_of(w)->np_info_label), !=, NULL);
    editor_mode_goto_line(w->tab, 99);
    assert_selection(w, "8-8");
    editor_mode_goto_line(w->tab, -3);
    assert_selection(w, "0-0");
    editor_mode_goto_line(w->tab, 3);
    editor_mode_goto_line(w->tab, 0);
    assert_selection(w, "0-0");
    /* The bars refreshed even with the cursor already there */
    gtk_label_set_text(GTK_LABEL(st_of(w)->np_info_label), "-");
    editor_mode_goto_line(w->tab, 1);
    g_assert_cmpstr(label(st_of(w)->np_info_label), !=, "-");
    editor_mode_goto_line(NULL, 1);
    /* Wrap */
    g_assert_false(editor_mode_get_wrap(w->tab));
    g_assert_true(editor_mode_toggle_wrap(w->tab));
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w->tab->view)), ==, GTK_WRAP_WORD_CHAR);
    g_assert_true(editor_mode_get_wrap(w->tab));
    gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(w->tab->view), GTK_WRAP_CHAR);
    g_assert_true(editor_mode_get_wrap(w->tab));
    g_assert_false(editor_mode_toggle_wrap(w->tab));
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w->tab->view)), ==, GTK_WRAP_NONE);
    g_assert_false(editor_mode_get_wrap(NULL));
    g_assert_false(editor_mode_toggle_wrap(NULL));
    world_free(w);
}

static void test_save_as(void) {
    if (no_display()) return;
    World* w = world_new("doc.txt", EDITOR_MODE_EMACS, "body");
    EditorTab* t = w->tab;
    gtk_text_buffer_set_modified(t->buffer, TRUE);
    /* Relative without a path: as the C did, by the base folder taken as a
     * file (in its parent folder) */
    g_free(w->app->base_dir);
    w->app->base_dir = g_build_filename(w->dir, "base", NULL);
    g_assert_true(editor_save_tab_as(w->app, t, "a.txt"));
    gchar* a = g_build_filename(w->dir, "a.txt", NULL);
    gchar* text = file_text(a);
    g_assert_cmpstr(text, ==, "body");
    g_free(text);
    g_assert_cmpstr(t->path, ==, a);
    g_assert_cmpstr(t->name, ==, "a.txt");
    g_assert_false(gtk_text_buffer_get_modified(t->buffer));
    g_assert_cmpstr(tab_title(w), ==, "a.txt");
    g_assert_cmpstr(events->str, ==, "[files][status]");
    gchar* wrote = g_strdup_printf("Wrote %s", a);
    g_assert_cmpstr(label(st_of(w)->emacs_mb_echo), ==, wrote);
    g_free(wrote);
    /* Relative to the file's folder */
    gchar* sub = g_build_filename(w->dir, "sub", NULL);
    g_mkdir(sub, 0755);
    gchar* abs = g_build_filename(sub, "b.txt", NULL);
    g_assert_true(editor_save_tab_as(w->app, t, abs)); /* absolute */
    g_assert_cmpstr(t->path, ==, abs);
    g_assert_true(editor_save_tab_as(NULL, t, "c.txt")); /* no app: no event */
    gchar* c = g_build_filename(sub, "c.txt", NULL);
    g_assert_cmpstr(t->path, ==, c);
    text = file_text(c);
    g_assert_cmpstr(text, ==, "body");
    g_free(text);
    /* A missing folder: FALSE, the message, the tab unchanged */
    g_string_truncate(events, 0);
    gchar* missing = g_build_filename(w->dir, "no", "x.txt", NULL);
    gtk_text_buffer_set_modified(t->buffer, TRUE);
    g_assert_false(editor_save_tab_as(w->app, t, missing));
    g_assert_cmpstr(t->path, ==, c);
    g_assert_true(gtk_text_buffer_get_modified(t->buffer));
    g_assert_true(g_str_has_prefix(label(st_of(w)->emacs_mb_echo), "Cannot save to "));
    g_assert_cmpstr(events->str, ==, "");
    /* Vim: its message, written as Vim says */
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_VIM);
    g_assert_false(editor_save_tab_as(w->app, t, missing));
    g_assert_true(g_str_has_prefix(label(st_of(w)->vim_cl_echo), "Cannot save to "));
    gchar* d = g_build_filename(sub, "d.txt", NULL);
    g_assert_true(editor_save_tab_as(w->app, t, d));
    g_assert_cmpstr(label(st_of(w)->vim_cl_echo), ==, "\"d.txt\" 1L, 4B written"); /* (the buffer's count) */
    text = file_text(d);
    g_assert_cmpstr(text, ==, "body\n"); /* fixeol */
    g_free(text);
    /* Empty, NULL: FALSE */
    g_assert_false(editor_save_tab_as(w->app, t, ""));
    g_assert_false(editor_save_tab_as(w->app, t, NULL));
    g_assert_false(editor_save_tab_as(w->app, NULL, "x.txt"));
    g_assert_cmpstr(t->path, ==, d);
    g_free(a);
    g_free(sub);
    g_free(abs);
    g_free(c);
    g_free(d);
    g_free(missing);
    world_free(w);
}

static void test_file_text(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "x\ny");
    EditorTab* t = w->tab;
    gchar* s = editor_tab_file_text(t);
    g_assert_cmpstr(s, ==, "x\ny");
    g_free(s);
    t->final_break = "\r\n";
    s = editor_tab_file_text(t);
    g_assert_cmpstr(s, ==, "x\ny\r\n");
    g_free(s);
    /* Vim's fixeol: a break of the line ending, for every view */
    EditorTab other = {0};
    other.buffer = t->buffer;
    EditorTab stranger = {0};
    stranger.buffer = gtk_text_buffer_new(NULL);
    w->app->editors = g_list_append(w->app->editors, &other);
    w->app->editors = g_list_append(w->app->editors, NULL);
    w->app->editors = g_list_append(w->app->editors, &stranger);
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_VIM);
    t->final_break = "";
    t->line_ending = "Windows (CRLF)";
    s = editor_tab_file_text(t);
    g_assert_cmpstr(s, ==, "x\ny\r\n");
    g_free(s);
    g_assert_cmpstr(t->final_break, ==, "\r\n");
    g_assert_cmpstr(other.final_break, ==, "\r\n");
    g_assert_null(stranger.final_break);
    /* An empty text: no break added */
    t->final_break = NULL;
    gtk_text_buffer_set_text(t->buffer, "", -1);
    s = editor_tab_file_text(t);
    g_assert_cmpstr(s, ==, "");
    g_free(s);
    g_assert_null(t->final_break);
    w->app->editors = g_list_remove(w->app->editors, &other);
    w->app->editors = g_list_remove(w->app->editors, NULL);
    w->app->editors = g_list_remove(w->app->editors, &stranger);
    g_object_unref(stranger.buffer);
    world_free(w);
}

static void test_status(void) {
    if (no_display()) return;
    World* w = world_new("notes.txt", EDITOR_MODE_NOTEPAD, "one\ntwo\nthree");
    EditorTab* t = w->tab;
    EditorModeState* st = st_of(w);
    t->line_ending = "Windows (CRLF)";
    cursor_at(w, 5);
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->np_file_label), ==, "notes.txt");
    g_assert_true(strstr(label(st->np_info_label), "Ln 2, Col 2") != NULL);
    g_assert_true(strstr(label(st->np_info_label), "Windows (CRLF)") != NULL);
    g_assert_cmpstr(label(st->emacs_ml_linecol), ==, "L2 C2");
    g_assert_cmpstr(label(st->emacs_ml_bufname), ==, "notes.txt");
    g_assert_cmpstr(label(st->emacs_ml_status), ==, "-U\\--- "); /* \\ : DOS */
    g_assert_true(strstr(label(st->vim_sl_info), "dos") != NULL);
    /* Modified: each bar says so */
    gtk_text_buffer_set_modified(t->buffer, TRUE);
    g_assert_cmpstr(label(st->emacs_ml_status), ==, "-U\\**- ");
    g_assert_true(strstr(label(st->vim_sl_file), "[+]") != NULL);
    /* The labels follow the cursor and edits */
    cursor_at(w, 0);
    g_assert_cmpstr(label(st->emacs_ml_linecol), ==, "L1 C1");
    /* Refresh: every tab; NULL */
    gtk_label_set_text(GTK_LABEL(st->emacs_ml_linecol), "-");
    editor_modes_refresh_bars(w->app);
    g_assert_cmpstr(label(st->emacs_ml_linecol), ==, "L1 C1");
    gtk_label_set_text(GTK_LABEL(st->emacs_ml_linecol), "-");
    editor_modes_refresh_git(w->app); /* the Git facts forgotten, the bars refreshed */
    g_assert_cmpstr(label(st->emacs_ml_linecol), ==, "L1 C1");
    editor_modes_refresh_bars(NULL);
    editor_modes_refresh_git(NULL);
    editor_modes_update_status(NULL);
    /* Emacs' position: Top on the first line of more than 100, Bot on the
     * last, All between */
    g_assert_cmpstr(label(st->emacs_ml_pos), ==, "All (33%)");
    GString* many = g_string_new(NULL);
    for (gint i = 0; i < 150; i++) g_string_append(many, "x\n");
    gtk_text_buffer_set_text(t->buffer, many->str, -1);
    g_string_free(many, TRUE);
    cursor_at(w, 0);
    g_assert_cmpstr(label(st->emacs_ml_pos), ==, "Top (0%)");
    cursor_at(w, 300);
    g_assert_cmpstr(label(st->emacs_ml_pos), ==, "Bot (100%)");
    gtk_text_buffer_set_text(t->buffer, "one\ntwo\nthree", -1);
    /* A diagnostic shown, none on the line now: cleared ("Ready" in
     * Notepad), unless a prompt, a prefix, a chord or a sticky message
     * holds the place */
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_NOTEPAD);
    st->diag_shown = TRUE;
    st->np_chord_k = TRUE;
    gtk_label_set_text(GTK_LABEL(st->np_status_label), "chord");
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->np_status_label), ==, "chord");
    st->np_chord_k = FALSE;
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->np_status_label), ==, "Ready");
    g_assert_false(st->diag_shown);
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_EMACS);
    st->diag_shown = TRUE;
    st->emacs_mini_mode = EMACS_MINI_GOTO_LINE;
    gtk_label_set_text(GTK_LABEL(st->emacs_mb_echo), "held");
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, "held");
    st->emacs_mini_mode = EMACS_MINI_NONE;
    st->org_prefix = ORG_PREFIX_C_C;
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, "held");
    st->org_prefix = ORG_PREFIX_NONE;
    st->emacs_prefix = EMACS_PREFIX_CTRL_X;
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, "held");
    st->emacs_prefix = EMACS_PREFIX_NONE;
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, "");
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_VIM);
    st->diag_shown = TRUE;
    gtk_label_set_text(GTK_LABEL(st->vim_cl_echo), "held");
    st->vim_echo_sticky = TRUE;
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->vim_cl_echo), ==, "held");
    st->vim_echo_sticky = FALSE;
    st->vim_ctrl_w = TRUE;
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->vim_cl_echo), ==, "held");
    st->vim_ctrl_w = FALSE;
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->vim_cl_echo), ==, "");
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_EMACS);
    /* No name: the facts kept until Git's refresh forgets them (an empty
     * path then, never *scratch* nor [No Name]); Vim's info: the word, the
     * type, the line ending */
    gchar* name = t->name;
    t->name = NULL;
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->emacs_ml_bufname), ==, "notes.txt"); /* the facts kept */
    editor_modes_refresh_git(w->app); /* forgotten, read again */
    g_assert_cmpstr(label(st->emacs_ml_bufname), ==, ""); /* (an empty path, never *scratch*) */
    g_assert_cmpstr(label(st->vim_sl_file), ==, " [+]"); /* (never [No Name]) */
    /* No app: no facts, *scratch* / [No Name] (the name if any) */
    st->app = NULL;
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->emacs_ml_bufname), ==, "*scratch*");
    g_assert_cmpstr(label(st->vim_sl_file), ==, "[No Name] [+]");
    st->app = w->app;
    t->name = g_strdup("a.py");
    editor_modes_refresh_git(w->app);
    g_assert_cmpstr(label(st->vim_sl_info), ==, "three  py  utf-8[dos]"); /* word, type, line ending */
    g_free(t->name);
    t->name = name;
#ifdef HAVE_GSV
    /* The highlighting by the path's name, not the tab's; Python's "python3"
     * shown "python" */
    gchar* real = t->path;
    t->path = g_build_filename(w->dir, "a.py", NULL);
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_VIM);
    GtkSourceLanguage* lang = gtk_source_buffer_get_language(GTK_SOURCE_BUFFER(t->buffer));
    g_assert_nonnull(lang);
    g_assert_cmpstr(gtk_source_language_get_id(lang), ==, "python3");
    editor_modes_refresh_git(w->app);
    g_assert_true(strstr(label(st->vim_sl_info), "  python  ") != NULL);
    g_free(t->path);
    t->path = real;
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_EMACS);
    editor_modes_refresh_git(w->app);
#endif
    /* Vim's Visual mode, either way: the column of Vim's cursor */
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_VIM);
    cursor_at(w, 0);
    editor_modes_handle_key(w->app, t, GDK_KEY_v, 0, 0);
    editor_modes_handle_key(w->app, t, GDK_KEY_l, 0, 0);
    g_assert_cmpstr(label(st->vim_sl_mode), ==, "VISUAL");
    g_assert_true(g_str_has_suffix(label(st->vim_sl_ruler), ":  2"));
    editor_modes_handle_key(w->app, t, GDK_KEY_Escape, 0, 0);
    cursor_at(w, 2);
    editor_modes_handle_key(w->app, t, GDK_KEY_v, 0, 0);
    editor_modes_handle_key(w->app, t, GDK_KEY_h, 0, 0);
    g_assert_true(g_str_has_suffix(label(st->vim_sl_ruler), ":  2"));
    /* A passive view: the cursor it keeps */
    editor_modes_handle_key(w->app, t, GDK_KEY_Escape, 0, 0);
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_EMACS);
    GtkTextIter at;
    gtk_text_buffer_get_iter_at_offset(t->buffer, &at, 9);
    t->view_insert = gtk_text_buffer_create_mark(t->buffer, NULL, &at, FALSE);
    t->view_passive = TRUE;
    cursor_at(w, 0);
    g_assert_cmpstr(label(st->emacs_ml_linecol), ==, "L3 C2");
    t->view_passive = FALSE;
    editor_modes_update_status(t);
    g_assert_cmpstr(label(st->emacs_ml_linecol), ==, "L1 C1");
    world_free(w);
}

static void test_keys(void) {
    if (no_display()) return;
    World* w = world_new("notes.txt", EDITOR_MODE_EMACS, "one two");
    EditorTab* t = w->tab;
    EditorModeState* st = st_of(w);
    /* C-u: the argument, kept by modifiers, cleared by a command */
    g_assert_true(editor_modes_handle_key(w->app, t, GDK_KEY_u, 0, GDK_CONTROL_MASK));
    g_assert_true(st->emacs_universal_arg);
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, "C-u-");
    editor_modes_handle_key(w->app, t, GDK_KEY_Shift_L, 0, GDK_SHIFT_MASK);
    g_assert_true(st->emacs_universal_arg);
    editor_modes_handle_key(w->app, t, GDK_KEY_f, 0, GDK_CONTROL_MASK);
    g_assert_false(st->emacs_universal_arg);
    /* C-M-u is not C-u */
    editor_modes_handle_key(w->app, t, GDK_KEY_u, 0, GDK_CONTROL_MASK | GDK_ALT_MASK);
    g_assert_false(st->emacs_universal_arg);
    /* Under a prefix, C-u belongs to it */
    g_assert_true(editor_modes_handle_key(w->app, t, GDK_KEY_x, 0, GDK_CONTROL_MASK));
    g_assert_cmpint(st->emacs_prefix, !=, EMACS_PREFIX_NONE);
    editor_modes_handle_key(w->app, t, GDK_KEY_u, 0, GDK_CONTROL_MASK);
    g_assert_false(st->emacs_universal_arg);
    st->emacs_prefix = EMACS_PREFIX_NONE;
    st->org_prefix = ORG_PREFIX_C_C; /* an Org prefix: neither */
    editor_modes_handle_key(w->app, t, GDK_KEY_u, 0, GDK_CONTROL_MASK);
    g_assert_false(st->emacs_universal_arg);
    st->org_prefix = ORG_PREFIX_NONE;
    /* C-SPC C-SPC and C-@ C-@ (the mark toggled when pressed in a row) */
    editor_modes_handle_key(w->app, t, GDK_KEY_g, 0, GDK_CONTROL_MASK);
    editor_modes_handle_key(w->app, t, GDK_KEY_space, 0, GDK_CONTROL_MASK);
    editor_modes_handle_key(w->app, t, GDK_KEY_space, 0, GDK_CONTROL_MASK);
    gchar* twice = g_strdup(label(st->emacs_mb_echo));
    editor_modes_handle_key(w->app, t, GDK_KEY_g, 0, GDK_CONTROL_MASK);
    editor_modes_handle_key(w->app, t, GDK_KEY_at, 0, GDK_CONTROL_MASK);
    editor_modes_handle_key(w->app, t, GDK_KEY_at, 0, GDK_CONTROL_MASK);
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, twice);
    editor_modes_handle_key(w->app, t, GDK_KEY_g, 0, GDK_CONTROL_MASK);
    editor_modes_handle_key(w->app, t, GDK_KEY_at, 0, GDK_CONTROL_MASK);
    g_assert_cmpstr(label(st->emacs_mb_echo), !=, twice);
    g_free(twice);
    /* The C-l cycle restarts on another key, not on a modifier */
    st->emacs_recenter_step = 2;
    editor_modes_handle_key(w->app, t, GDK_KEY_Control_L, 0, GDK_CONTROL_MASK);
    g_assert_cmpint(st->emacs_recenter_step, ==, 2);
    editor_modes_handle_key(w->app, t, GDK_KEY_Caps_Lock, 0, 0);
    editor_modes_handle_key(w->app, t, GDK_KEY_ISO_Level3_Shift, 0, 0);
    g_assert_cmpint(st->emacs_recenter_step, ==, 2);
    editor_modes_handle_key(w->app, t, GDK_KEY_l, 0, 0); /* l alone: another key */
    g_assert_cmpint(st->emacs_recenter_step, ==, 0);
    st->emacs_recenter_step = 2;
    editor_modes_handle_key(w->app, t, GDK_KEY_b, 0, GDK_CONTROL_MASK);
    g_assert_cmpint(st->emacs_recenter_step, ==, 0);
    st->emacs_last_set_mark = TRUE;
    editor_modes_handle_key(w->app, t, GDK_KEY_Alt_L, 0, GDK_ALT_MASK);
    g_assert_true(st->emacs_last_set_mark);
    editor_modes_handle_key(w->app, t, GDK_KEY_b, 0, GDK_CONTROL_MASK);
    g_assert_false(st->emacs_last_set_mark);
    /* Vim: C-u is not the argument */
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_VIM);
    editor_modes_handle_key(w->app, t, GDK_KEY_u, 0, GDK_CONTROL_MASK);
    g_assert_false(st->emacs_universal_arg);
    /* The tab keys: Notepad / Vim Ctrl+PgDn steps the notebook */
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w->nb)), ==, 1);
    g_assert_true(editor_modes_handle_key(w->app, t, GDK_KEY_Page_Down, 0, GDK_CONTROL_MASK));
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w->nb)), ==, 2);
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_NOTEPAD);
    g_assert_true(editor_modes_handle_key(w->app, t, GDK_KEY_Page_Up, 0, GDK_CONTROL_MASK));
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w->nb)), ==, 1);
    g_assert_true(editor_modes_handle_key(w->app, t, GDK_KEY_Tab, 0, GDK_CONTROL_MASK));
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w->nb)), ==, 2);
    /* Emacs: not those */
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_EMACS);
    editor_modes_handle_key(w->app, t, GDK_KEY_Page_Down, 0, GDK_CONTROL_MASK);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w->nb)), ==, 2);
    /* Ctrl+Q never; no state, no tab */
    g_assert_false(editor_modes_handle_key(w->app, t, GDK_KEY_q, 0, GDK_CONTROL_MASK));
    g_assert_false(editor_modes_handle_key(w->app, NULL, GDK_KEY_u, 0, GDK_CONTROL_MASK));
    /* step_tab: the notebook holding the page; the tab's nb; none */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w->nb), 1);
    editor_modes_step_tab(t, -1);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w->nb)), ==, 0);
    t->nb = NULL; /* the notebook holding the page, whatever tab->nb says */
    editor_modes_step_tab(t, -1); /* around */
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w->nb)), ==, 2);
    t->nb = w->nb;
    GtkWidget* loose = g_object_ref_sink(gtk_label_new("loose"));
    GtkWidget* container = t->container;
    t->container = loose;
    editor_modes_step_tab(t, 1);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w->nb)), ==, 0);
    t->nb = NULL;
    editor_modes_step_tab(t, 1);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w->nb)), ==, 0);
    t->container = NULL;
    editor_modes_step_tab(t, 1);
    editor_modes_step_tab(NULL, 1);
    t->container = container;
    t->nb = w->nb;
    g_object_unref(loose);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w->nb), 1);
    /* Without a state */
    EditorModeState* saved = t->mode_state;
    t->mode_state = NULL;
    g_assert_false(editor_modes_handle_key(w->app, t, GDK_KEY_u, 0, GDK_CONTROL_MASK));
    t->mode_state = saved;
    world_free(w);
}

/* The keys of the modules attached go first: LaTeX's (by the path), the
 * folds' */
static void test_attached_keys(void) {
    if (no_display()) return;
    World* w = world_new("a.tex", EDITOR_MODE_NOTEPAD, "");
    EditorTab* t = w->tab;
    t->path = g_build_filename(w->dir, "a.tex", NULL);
    g_assert_true(editor_modes_handle_key(w->app, t, GDK_KEY_b, 0, GDK_CONTROL_MASK));
    assert_text(w, "\\textbf{}");
    world_free(w);
    w = world_new("main.c", EDITOR_MODE_NOTEPAD, "x");
    t = w->tab;
    t->path = g_build_filename(w->dir, "main.c", NULL);
    editor_fold_attach(w->app, t);
    g_assert_true(editor_modes_handle_key(w->app, t, GDK_KEY_bracketright, 0, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_cmpstr(label(st_of(w)->np_status_label), ==, "No fold here");
    editor_fold_release(t);
    world_free(w);
}

static void test_claims_cancel(void) {
    if (no_display()) return;
    World* w = world_new("todo.org", EDITOR_MODE_ORGMODE, "* A\nx");
    EditorTab* t = w->tab;
    EditorModeState* st = st_of(w);
    /* Claimed: Org's M-Right, with the focus in the view */
    w->app->last_focused_editor = t;
    gtk_widget_grab_focus(t->view);
    wait_ms(20);
    g_assert_true(editor_modes_claims_key(w->app, GDK_KEY_Right, GDK_ALT_MASK));
    g_assert_false(editor_modes_claims_key(w->app, GDK_KEY_a, 0));
    /* Focus elsewhere, no tab, no window, no app, no state */
    gtk_root_set_focus(GTK_ROOT(w->win), NULL);
    g_assert_false(editor_modes_claims_key(w->app, GDK_KEY_Right, GDK_ALT_MASK));
    gtk_widget_grab_focus(t->view);
    w->app->last_focused_editor = NULL;
    g_assert_false(editor_modes_claims_key(w->app, GDK_KEY_Right, GDK_ALT_MASK));
    w->app->last_focused_editor = t;
    t->mode_state = NULL;
    g_assert_false(editor_modes_claims_key(w->app, GDK_KEY_Right, GDK_ALT_MASK));
    t->mode_state = st;
    w->app->window = NULL;
    g_assert_false(editor_modes_claims_key(w->app, GDK_KEY_Right, GDK_ALT_MASK));
    w->app->window = GTK_WINDOW(w->win);
    g_assert_false(editor_modes_claims_key(NULL, GDK_KEY_Right, GDK_ALT_MASK));
    /* Vim's keys (Ctrl+R: redo): claimed in Vim only */
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_VIM);
    g_assert_true(editor_modes_claims_key(w->app, GDK_KEY_r, GDK_CONTROL_MASK));
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_NOTEPAD);
    g_assert_false(editor_modes_claims_key(w->app, GDK_KEY_r, GDK_CONTROL_MASK));
    /* Cancel: the prefixes and C-u gone, the message cleared */
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_EMACS);
    st->emacs_prefix = EMACS_PREFIX_CTRL_X;
    st->org_prefix = ORG_PREFIX_C_C;
    st->emacs_universal_arg = TRUE;
    gtk_label_set_text(GTK_LABEL(st->emacs_mb_echo), "C-x-");
    editor_modes_cancel_pending(t);
    g_assert_cmpint(st->emacs_prefix, ==, EMACS_PREFIX_NONE);
    g_assert_cmpint(st->org_prefix, ==, ORG_PREFIX_NONE);
    g_assert_false(st->emacs_universal_arg);
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, "");
    /* Nothing pending: the message stays */
    gtk_label_set_text(GTK_LABEL(st->emacs_mb_echo), "kept");
    editor_modes_cancel_pending(t);
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, "kept");
    st->emacs_universal_arg = TRUE;
    editor_modes_cancel_pending(t);
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, "");
    st->org_prefix = ORG_PREFIX_C_C;
    gtk_label_set_text(GTK_LABEL(st->emacs_mb_echo), "C-c-");
    editor_modes_cancel_pending(t);
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, "");
    /* Vim: its pending keys cancelled (its command line cleared) */
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_VIM);
    editor_modes_handle_key(w->app, t, GDK_KEY_d, 0, 0);
    st->emacs_universal_arg = TRUE;
    gtk_label_set_text(GTK_LABEL(st->vim_cl_echo), "x");
    editor_modes_cancel_pending(t);
    g_assert_false(st->emacs_universal_arg);
    g_assert_cmpstr(label(st->vim_cl_echo), ==, "");
    editor_modes_cancel_pending(NULL);
    world_free(w);
}

static void test_message_label(void) {
    if (no_display()) return;
    World* w = world_new("notes.txt", EDITOR_MODE_NOTEPAD, "x");
    EditorTab* t = w->tab;
    EditorModeState* st = st_of(w);
    /* Each mode its own place, the diagnostic flag cleared */
    st->diag_shown = TRUE;
    gtk_widget_add_css_class(st->np_status_label, "editor-diag-error");
    editor_mode_message(t, "np");
    g_assert_cmpstr(label(st->np_status_label), ==, "np");
    g_assert_false(st->diag_shown);
    g_assert_false(gtk_widget_has_css_class(st->np_status_label, "editor-diag-error"));
    editor_mode_message(t, NULL);
    g_assert_cmpstr(label(st->np_status_label), ==, "");
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_EMACS);
    editor_mode_message(t, "em");
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, "em");
    g_assert_cmpstr(label(st->np_status_label), ==, "");
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_ORGMODE);
    editor_mode_message(t, "org");
    g_assert_cmpstr(label(st->emacs_mb_echo), ==, "org");
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_VIM);
    st->diag_shown = TRUE;
    editor_mode_message(t, "vi");
    g_assert_cmpstr(label(st->vim_cl_echo), ==, "vi");
    g_assert_false(st->diag_shown);
    editor_mode_message(NULL, "x");
    /* The tab label: the name, a dot when modified (not for a buffer), the
     * icon */
    editor_tab_label_update(t);
    g_assert_cmpstr(tab_title(w), ==, "notes.txt");
    g_assert_cmpint(gtk_image_get_storage_type(GTK_IMAGE(gtk_widget_get_first_child(t->tab_label))), !=,
                    GTK_IMAGE_EMPTY);
    gtk_text_buffer_set_modified(t->buffer, TRUE);
    editor_tab_label_update(t);
    g_assert_cmpstr(tab_title(w), ==, "notes.txt  \xe2\x80\xa2");
    t->is_buffer = TRUE;
    editor_tab_label_update(t);
    g_assert_cmpstr(tab_title(w), ==, "notes.txt");
    world_free(w);
}

static void test_bars(void) {
    if (no_display()) return;
    GtkWidget* l = gtk_label_new("text");
    editor_bar_label_shrinkable(l, PANGO_ELLIPSIZE_MIDDLE);
    g_assert_cmpint(gtk_label_get_ellipsize(GTK_LABEL(l)), ==, PANGO_ELLIPSIZE_MIDDLE);
    /* The clip takes the child's hexpand, never the pointer */
    gtk_widget_set_hexpand(l, TRUE);
    GtkWidget* clip = g_object_ref_sink(editor_bar_clip(l));
    g_assert_false(gtk_widget_get_can_target(clip));
    g_assert_true(GTK_IS_SCROLLED_WINDOW(clip));
    g_assert_true(gtk_widget_get_parent(l) == gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(clip))); /* (in a viewport) */
    GtkPolicyType h, v;
    gtk_scrolled_window_get_policy(GTK_SCROLLED_WINDOW(clip), &h, &v);
    g_assert_cmpint(h, ==, GTK_POLICY_EXTERNAL);
    g_assert_cmpint(v, ==, GTK_POLICY_NEVER);
    g_assert_true(gtk_widget_get_hexpand(clip));
    g_assert_true(gtk_scrolled_window_get_propagate_natural_height(GTK_SCROLLED_WINDOW(clip)));
    g_object_unref(clip);
    GtkWidget* l2 = gtk_label_new("x");
    clip = g_object_ref_sink(editor_bar_clip(l2));
    g_assert_false(gtk_widget_get_hexpand(clip));
    g_object_unref(clip);
    /* The CSS loaded once (twice is nothing) */
    editor_modes_load_css();
    editor_modes_load_css();
}

static void test_watch_hooks(void) {
    if (no_display()) return;
    World* w = world_new("f.txt", EDITOR_MODE_NOTEPAD, "old\n");
    EditorTab* t = w->tab;
    EditorModeState* st = st_of(w);
    t->path = g_build_filename(w->dir, "f.txt", NULL);
    g_file_set_contents(t->path, "old\n", -1, NULL);
    editor_watch_record(t);
    /* Changed on disk: Notepad reloads, with a notice */
    g_file_set_contents(t->path, "new\n", -1, NULL);
    GFile* f = g_file_new_for_path(t->path);
    GFileInfo* info = g_file_info_new();
    GDateTime* now = g_date_time_new_now_utc();
    GDateTime* later = g_date_time_add_seconds(now, 10);
    g_file_info_set_modification_date_time(info, later);
    g_file_set_attributes_from_info(f, info, G_FILE_QUERY_INFO_NONE, NULL, NULL);
    editor_watch_check_tab(w->app, t, FALSE);
    assert_text(w, "new"); /* (the final break apart) */
    g_assert_nonnull(app_notice_get(w->app, NULL, NULL));
    /* Emacs: not reloaded without auto-revert, said in the echo area */
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_EMACS);
    g_file_set_contents(t->path, "newer\n", -1, NULL);
    GDateTime* later2 = g_date_time_add_seconds(now, 20);
    g_file_info_set_modification_date_time(info, later2);
    g_file_set_attributes_from_info(f, info, G_FILE_QUERY_INFO_NONE, NULL, NULL);
    gtk_label_set_text(GTK_LABEL(st->emacs_mb_echo), "-");
    editor_watch_check_tab(w->app, t, TRUE);
    assert_text(w, "new"); /* (the final break apart) */
    g_assert_cmpstr(label(st->emacs_mb_echo), !=, "-");
    /* Modified in Notepad: not reloaded, the conflict banner (first in the
     * page) shown; hidden in Emacs, shown again back in Notepad */
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_NOTEPAD);
    gtk_text_buffer_set_modified(t->buffer, TRUE);
    GDateTime* later4 = g_date_time_add_seconds(now, 25);
    g_file_info_set_modification_date_time(info, later4);
    g_file_set_attributes_from_info(f, info, G_FILE_QUERY_INFO_NONE, NULL, NULL);
    g_date_time_unref(later4);
    editor_watch_check_tab(w->app, t, FALSE);
    assert_text(w, "new");
    GtkWidget* banner = gtk_widget_get_first_child(t->container);
    g_assert_true(banner != t->scroll);
    g_assert_true(gtk_widget_get_visible(banner));
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_EMACS);
    g_assert_false(gtk_widget_get_visible(banner));
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_NOTEPAD);
    g_assert_true(gtk_widget_get_visible(banner));
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_EMACS);
    gtk_text_buffer_set_modified(t->buffer, FALSE);
    /* With auto-revert: reloaded */
    st->emacs_auto_revert = TRUE;
    GDateTime* later3 = g_date_time_add_seconds(now, 30);
    g_file_info_set_modification_date_time(info, later3);
    g_file_set_attributes_from_info(f, info, G_FILE_QUERY_INFO_NONE, NULL, NULL);
    editor_watch_check_tab(w->app, t, FALSE);
    assert_text(w, "newer");
    /* Vim with 'noautoread': not reloaded, said on its command line; with
     * 'autoread': reloaded */
    editor_modes_apply_mode(NULL, t, EDITOR_MODE_VIM);
    vim_engine_options(st->vim)->autoread = FALSE;
    g_file_set_contents(t->path, "newest\n", -1, NULL);
    GDateTime* later5 = g_date_time_add_seconds(now, 40);
    g_file_info_set_modification_date_time(info, later5);
    g_file_set_attributes_from_info(f, info, G_FILE_QUERY_INFO_NONE, NULL, NULL);
    gtk_label_set_text(GTK_LABEL(st->vim_cl_echo), "-");
    editor_watch_check_tab(w->app, t, TRUE);
    assert_text(w, "newer");
    g_assert_cmpstr(label(st->vim_cl_echo), !=, "-");
    vim_engine_options(st->vim)->autoread = TRUE;
    GDateTime* later6 = g_date_time_add_seconds(now, 50);
    g_file_info_set_modification_date_time(info, later6);
    g_file_set_attributes_from_info(f, info, G_FILE_QUERY_INFO_NONE, NULL, NULL);
    editor_watch_check_tab(w->app, t, FALSE);
    assert_text(w, "newest");
    g_date_time_unref(later5);
    g_date_time_unref(later6);
    g_date_time_unref(later);
    g_date_time_unref(later2);
    g_date_time_unref(later3);
    g_date_time_unref(now);
    g_object_unref(info);
    g_object_unref(f);
    world_free(w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    events = g_string_new(NULL);
    g_test_add_func("/editor_modes/init_apply_free", test_init_apply_free);
    g_test_add_func("/editor_modes/align", test_align);
    g_test_add_func("/editor_modes/fill", test_fill);
    g_test_add_func("/editor_modes/case_indent", test_case_indent);
    g_test_add_func("/editor_modes/find_replace", test_find_replace);
    g_test_add_func("/editor_modes/goto_wrap", test_goto_wrap);
    g_test_add_func("/editor_modes/save_as", test_save_as);
    g_test_add_func("/editor_modes/file_text", test_file_text);
    g_test_add_func("/editor_modes/status", test_status);
    g_test_add_func("/editor_modes/keys", test_keys);
    g_test_add_func("/editor_modes/attached_keys", test_attached_keys);
    g_test_add_func("/editor_modes/claims_cancel", test_claims_cancel);
    g_test_add_func("/editor_modes/message_label", test_message_label);
    g_test_add_func("/editor_modes/bars", test_bars);
    g_test_add_func("/editor_modes/watch_hooks", test_watch_hooks);
    return g_test_run();
}

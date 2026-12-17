/* Unit tests of editor_notepad (rust/lookin/src/editor/editor_notepad.rs):
 * the bars built, find (typing, F3 / Shift+F3, around the end, not found,
 * the match tags, a selection as the query, closing selects the match),
 * replace and replace all, the keys of the entries, go to line, save and
 * save as, the Notepad keys (undo / redo, alignments, the Ctrl+K chord,
 * whole lines, code navigation messages, Escape), notepad_reset. The
 * editor and editor_modes (Rust) are real: the modes' messages in the
 * status label, the alignment tags, the cursor of go to line, the files
 * written by save and save as. Needs a display (GTK): skipped without one. */
#include "core/app_events.h"
#include "editor/editor.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "editor/editor_watch.h"
#include "display_test.h"
#include <glib/gstdio.h>
#include <string.h>

static GString* events;


static void on_next_panel(AppData* app) {
    (void)app;
    g_string_append(events, "[next panel]");
}

static void on_prev_panel(AppData* app) {
    (void)app;
    g_string_append(events, "[prev panel]");
}

typedef struct {
    AppData* app;
    EditorTab tab;
    EditorModeState st;
    GtkWidget* win;
} World;

static World* world_new(const gchar* name, const gchar* path, const gchar* text) {
    /* GtkText selects its text on focus by default: off, the bars select it */
    g_object_set(gtk_settings_get_default(), "gtk-entry-select-on-focus", FALSE, NULL);
    World* w = g_new0(World, 1);
    w->app = g_new0(AppData, 1);
    w->win = gtk_window_new();
    w->app->window = GTK_WINDOW(w->win);
    w->tab.app = w->app;
    w->tab.name = g_strdup(name);
    w->tab.path = g_strdup(path);
    w->tab.mode = EDITOR_MODE_NOTEPAD;
    w->tab.mode_state = &w->st;
    w->st.tab = &w->tab;
    w->st.app = w->app;
    w->tab.buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w->tab.buffer, text, -1);
    GtkTextIter s;
    gtk_text_buffer_get_start_iter(w->tab.buffer, &s);
    gtk_text_buffer_place_cursor(w->tab.buffer, &s);
    w->tab.view = gtk_text_view_new_with_buffer(w->tab.buffer);
    w->tab.tab_label = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0));
    gtk_box_append(GTK_BOX(w->tab.tab_label), gtk_image_new());
    gtk_box_append(GTK_BOX(w->tab.tab_label), gtk_label_new(NULL));
    notepad_build_ui(&w->tab, &w->st);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(box), w->tab.view);
    gtk_box_append(GTK_BOX(box), w->st.np_box);
    gtk_window_set_child(GTK_WINDOW(w->win), box);
    g_string_truncate(events, 0);
    return w;
}

static void world_free(World* w) {
    g_signal_handlers_disconnect_matched(w->tab.buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &w->tab);
    gtk_window_destroy(GTK_WINDOW(w->win));
    g_object_unref(w->tab.buffer);
    g_object_unref(w->tab.tab_label);
    g_free(w->tab.name);
    g_free(w->tab.path);
    g_free(w->app);
    g_free(w);
}

static gboolean key(World* w, guint keyval, GdkModifierType mods) {
    return notepad_handle_key(&w->tab, &w->st, keyval, mods);
}

static void events_are(const gchar* expected) {
    g_assert_cmpstr(events->str, ==, expected);
    g_string_truncate(events, 0);
}

static void status_is(World* w, const gchar* expected) {
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(w->st.np_status_label)), ==, expected);
}

/* A message of editor_mode_message() in the status label, then emptied */
static void message_is(World* w, const gchar* expected) {
    status_is(w, expected);
    gtk_label_set_text(GTK_LABEL(w->st.np_status_label), "");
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

static void text_is(World* w, const gchar* expected) {
    GtkTextIter a, e;
    gtk_text_buffer_get_bounds(w->tab.buffer, &a, &e);
    gchar* t = gtk_text_buffer_get_text(w->tab.buffer, &a, &e, TRUE);
    g_assert_cmpstr(t, ==, expected);
    g_free(t);
}

/* cursor (insert) and selection bound offsets */
static void cursor_is(World* w, gint insert, gint bound) {
    GtkTextIter i, b;
    gtk_text_buffer_get_iter_at_mark(w->tab.buffer, &i, gtk_text_buffer_get_insert(w->tab.buffer));
    gtk_text_buffer_get_iter_at_mark(w->tab.buffer, &b, gtk_text_buffer_get_selection_bound(w->tab.buffer));
    g_assert_cmpint(gtk_text_iter_get_offset(&i), ==, insert);
    g_assert_cmpint(gtk_text_iter_get_offset(&b), ==, bound);
}

static void select_range(World* w, gint from, gint to) {
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_offset(w->tab.buffer, &a, from);
    gtk_text_buffer_get_iter_at_offset(w->tab.buffer, &b, to);
    gtk_text_buffer_select_range(w->tab.buffer, &b, &a);
}

/* The ranges of a tag, as "[a b][c d]" */
static gchar* ranges_of(World* w, const gchar* name) {
    GString* s = g_string_new(NULL);
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(w->tab.buffer), name);
    if (t == NULL) return g_string_free(s, FALSE);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(w->tab.buffer, &it);
    do {
        if (gtk_text_iter_starts_tag(&it, t)) g_string_append_printf(s, "[%d", gtk_text_iter_get_offset(&it));
        if (gtk_text_iter_ends_tag(&it, t)) g_string_append_printf(s, " %d]", gtk_text_iter_get_offset(&it));
    } while (gtk_text_iter_forward_to_tag_toggle(&it, t));
    return g_string_free(s, FALSE);
}

#define assert_tags(w, all, current)                                                                           \
    do {                                                                                                       \
        gchar* a_ = ranges_of(w, "np-search-match");                                                           \
        gchar* c_ = ranges_of(w, "np-search-current");                                                         \
        g_assert_cmpstr(a_, ==, all);                                                                          \
        g_assert_cmpstr(c_, ==, current);                                                                      \
        g_free(a_);                                                                                            \
        g_free(c_);                                                                                            \
    } while (0)

static void set_entry(GtkWidget* e, const gchar* text) {
    gtk_editable_set_text(GTK_EDITABLE(e), text);
}

/* Feed the key controller of an entry */
static gboolean entry_key(GtkWidget* entry, guint keyval, GdkModifierType mods) {
    GListModel* ctrls = gtk_widget_observe_controllers(entry);
    gboolean r = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) &&
            gtk_event_controller_get_propagation_phase(GTK_EVENT_CONTROLLER(c)) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &r);
        }
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return r;
}

/* The buttons of a bar, in tree order */
static void buttons_of(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_BUTTON(w)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        buttons_of(c, out);
    }
}

static void click(GtkWidget* bar, guint n) {
    GPtrArray* b = g_ptr_array_new();
    buttons_of(bar, b);
    g_assert_cmpuint(n, <, b->len);
    g_signal_emit_by_name(g_ptr_array_index(b, n), "clicked");
    g_ptr_array_unref(b);
}

/* ------------------------------------------------------------------------- */

static void test_build(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", NULL, "");
    EditorModeState* st = &w->st;
    g_assert_cmpint(st->np_ms, ==, -1);
    g_assert_cmpint(st->np_me, ==, -1);
    g_assert_false(gtk_widget_get_visible(st->np_find_bar));
    g_assert_false(gtk_widget_get_visible(st->np_goto_bar));
    g_assert_false(gtk_widget_get_visible(st->np_save_bar));
    g_assert_true(gtk_widget_has_css_class(st->np_find_bar, "notepad-bar"));
    g_assert_true(gtk_widget_has_css_class(st->np_goto_bar, "notepad-bar"));
    g_assert_true(gtk_widget_has_css_class(st->np_save_bar, "notepad-bar"));
    g_assert_true(gtk_widget_get_parent(st->np_replace_box) != NULL);
    status_is(w, "Ready");
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(st->np_info_label)), ==,
                    "Ln 1, Col 1   |   100%   |   Unix (LF)   |   UTF-8");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(st->np_info_label), ==,
                    "Click to open Problems panel (Ctrl+Shift+M)");
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(st->np_file_label)), ==, "");
    g_assert_cmpint(gtk_label_get_ellipsize(GTK_LABEL(st->np_file_label)), ==, PANGO_ELLIPSIZE_START);
    g_assert_cmpint(gtk_label_get_ellipsize(GTK_LABEL(st->np_status_label)), ==, PANGO_ELLIPSIZE_END);
    g_assert_true(gtk_widget_get_hexpand(st->np_status_label));
    g_assert_cmpfloat(gtk_label_get_xalign(GTK_LABEL(st->np_info_label)), ==, 1.0);
    g_assert_cmpint(gtk_editable_get_width_chars(GTK_EDITABLE(st->np_goto_entry)), ==, 8);
    g_assert_cmpint(gtk_entry_get_input_purpose(GTK_ENTRY(st->np_goto_entry)), ==, GTK_INPUT_PURPOSE_DIGITS);
    g_assert_true(gtk_widget_get_hexpand(st->np_find_entry));
    /* The find bar: Find Next, Find Prev, close, Replace, Replace All, Left, Center, Right */
    GPtrArray* b = g_ptr_array_new();
    buttons_of(st->np_find_bar, b);
    g_assert_cmpuint(b->len, ==, 8);
    g_assert_cmpstr(gtk_button_get_label(g_ptr_array_index(b, 0)), ==, "Find Next");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(g_ptr_array_index(b, 1)), ==, "Find Previous (Shift+Enter / Shift+F3)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(g_ptr_array_index(b, 2)), ==, "Close Find Bar (Esc)");
    g_assert_cmpstr(gtk_button_get_label(g_ptr_array_index(b, 7)), ==, "Right");
    g_ptr_array_unref(b);
    /* The alignment buttons */
    gtk_text_buffer_set_text(w->tab.buffer, "ab", -1);
    click(st->np_find_bar, 5);
    note_align(w);
    click(st->np_find_bar, 6);
    note_align(w);
    click(st->np_find_bar, 7);
    note_align(w);
    events_are("[0 ab][39 ab][78 ab]"); /* 80 columns */
    world_free(w);
    /* NULL tabs and tabs without a mode state */
    notepad_show_find(NULL, FALSE);
    notepad_hide_find(NULL);
    notepad_show_save_as(NULL);
    notepad_hide_save_as(NULL);
    notepad_reset(NULL);
    EditorTab bare = {0};
    notepad_show_find(&bare, TRUE);
    notepad_reset(&bare);
    notepad_show_save_as(&bare);
    EditorModeState unbuilt = {0};
    bare.mode_state = &unbuilt;
    notepad_reset(&bare); /* the bars not built: nothing */
}

static void test_find(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", NULL, "Foo bar\nfoo FOO x");
    EditorModeState* st = &w->st;
    cursor_is(w, 0, 0);
    g_assert_true(key(w, GDK_KEY_f, GDK_CONTROL_MASK));
    g_assert_true(gtk_widget_get_visible(st->np_find_bar));
    g_assert_false(gtk_widget_get_visible(st->np_replace_box));
    status_is(w, "");
    /* Typing: the first match from where the search started, all tagged; a
     * status drops the diagnostic shown on the label */
    st->diag_shown = TRUE;
    gtk_widget_add_css_class(st->np_status_label, "editor-diag-error");
    set_entry(st->np_find_entry, "foo");
    g_assert_false(st->diag_shown);
    g_assert_false(gtk_widget_has_css_class(st->np_status_label, "editor-diag-error"));
    g_assert_cmpint(st->np_ms, ==, 0);
    g_assert_cmpint(st->np_me, ==, 3);
    assert_tags(w, "[0 3][8 11][12 15]", "[0 3]");
    cursor_is(w, 0, 0);
    /* F3 and the buttons */
    g_assert_true(key(w, GDK_KEY_F3, 0));
    g_assert_cmpint(st->np_ms, ==, 8);
    cursor_is(w, 8, 8);
    assert_tags(w, "[0 3][8 11][12 15]", "[8 11]");
    click(st->np_find_bar, 0);
    g_assert_cmpint(st->np_ms, ==, 12);
    click(st->np_find_bar, 0); /* around the end */
    g_assert_cmpint(st->np_ms, ==, 0);
    g_assert_true(key(w, GDK_KEY_F3, GDK_SHIFT_MASK)); /* around the start */
    g_assert_cmpint(st->np_ms, ==, 12);
    click(st->np_find_bar, 1);
    g_assert_cmpint(st->np_ms, ==, 8);
    /* The entry's keys */
    g_assert_true(entry_key(st->np_find_entry, GDK_KEY_Return, 0));
    g_assert_cmpint(st->np_ms, ==, 12);
    g_assert_true(entry_key(st->np_find_entry, GDK_KEY_KP_Enter, GDK_SHIFT_MASK));
    g_assert_cmpint(st->np_ms, ==, 8);
    g_assert_true(entry_key(st->np_find_entry, GDK_KEY_ISO_Enter, 0));
    g_assert_cmpint(st->np_ms, ==, 12);
    g_assert_true(entry_key(st->np_find_entry, GDK_KEY_F3, GDK_SHIFT_MASK));
    g_assert_cmpint(st->np_ms, ==, 8);
    g_assert_false(entry_key(st->np_find_entry, GDK_KEY_Return, GDK_CONTROL_MASK));
    g_assert_false(entry_key(st->np_find_entry, GDK_KEY_a, 0));
    g_assert_cmpint(st->np_ms, ==, 8);
    /* Typing in the view: the current match goes, the tags follow */
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(w->tab.buffer, &it);
    gtk_text_buffer_insert(w->tab.buffer, &it, "foo ", -1);
    g_assert_cmpint(st->np_ms, ==, -1);
    assert_tags(w, "[0 3][4 7][12 15][16 19]", "");
    /* Not found: the cursor back where the search started */
    set_entry(st->np_find_entry, "zzz");
    status_is(w, "Cannot find \"zzz\"");
    assert_tags(w, "", "");
    cursor_is(w, 0, 0);
    g_assert_true(key(w, GDK_KEY_F3, 0));
    status_is(w, "Cannot find \"zzz\"");
    /* An empty query: no tags, the cursor back */
    set_entry(st->np_find_entry, "bar");
    g_assert_cmpint(st->np_ms, ==, 8);
    gint end = -1;
    gtk_editable_insert_text(GTK_EDITABLE(st->np_find_entry), "z", -1, &end); /* "barz": one change */
    status_is(w, "Cannot find \"barz\""); /* not found: the current match goes */
    g_assert_cmpint(st->np_ms, ==, -1);
    assert_tags(w, "", "");
    set_entry(st->np_find_entry, "");
    g_assert_cmpint(st->np_ms, ==, -1);
    status_is(w, "");
    cursor_is(w, 0, 0);
    /* F3 with nothing to find opens the bar */
    notepad_hide_find(&w->tab);
    g_assert_true(key(w, GDK_KEY_F3, 0));
    g_assert_true(gtk_widget_get_visible(st->np_find_bar));
    /* Escape in the entry closes the bar; the match becomes the selection */
    set_entry(st->np_find_entry, "bar");
    g_assert_true(entry_key(st->np_find_entry, GDK_KEY_Escape, 0));
    g_assert_false(gtk_widget_get_visible(st->np_find_bar));
    cursor_is(w, 11, 8);
    assert_tags(w, "", "");
    g_assert_cmpint(st->np_ms, ==, -1);
    /* With the bar closed, F3 selects the next match (past the selection) */
    g_assert_true(key(w, GDK_KEY_F3, 0));
    cursor_is(w, 11, 8); /* the only one, found again around the end */
    gtk_text_buffer_set_text(w->tab.buffer, "bar bar", -1);
    select_range(w, 0, 3);
    g_assert_true(key(w, GDK_KEY_F3, 0));
    cursor_is(w, 7, 4);
    g_assert_true(key(w, GDK_KEY_F3, GDK_SHIFT_MASK));
    cursor_is(w, 3, 0);
    /* Overlapping matches: tagged one after the other */
    gtk_text_buffer_set_text(w->tab.buffer, "aaa", -1);
    notepad_show_find(&w->tab, FALSE);
    set_entry(st->np_find_entry, "aa");
    assert_tags(w, "[0 2]", "[0 2]");
    /* A selection ending where the current match starts: found again */
    gtk_text_buffer_set_text(w->tab.buffer, "xbar bar", -1);
    notepad_show_find(&w->tab, FALSE);
    set_entry(st->np_find_entry, "zz");
    set_entry(st->np_find_entry, "bar");
    g_assert_cmpint(st->np_ms, ==, 1);
    select_range(w, 0, 1);
    g_assert_true(key(w, GDK_KEY_F3, 0));
    g_assert_cmpint(st->np_ms, ==, 1);
    notepad_hide_find(&w->tab);
    /* Ctrl+Shift+F and Ctrl+F6 are not taken */
    g_assert_false(key(w, GDK_KEY_f, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    world_free(w);
}

static void test_selection_query(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", NULL, "one two\nthree two");
    EditorModeState* st = &w->st;
    /* A selection on one line becomes the query, the search from its start */
    select_range(w, 4, 7);
    notepad_show_find(&w->tab, TRUE);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(st->np_find_entry)), ==, "two");
    g_assert_cmpint(st->np_origin, ==, 4);
    g_assert_cmpint(st->np_ms, ==, -1); /* set without a search */
    gint a = -1, b = -1;
    g_assert_true(gtk_editable_get_selection_bounds(GTK_EDITABLE(st->np_find_entry), &a, &b));
    g_assert_cmpint(a, ==, 0);
    g_assert_cmpint(b, ==, 3);
    g_assert_true(gtk_widget_get_visible(st->np_replace_box));
    assert_tags(w, "[4 7][14 17]", "");
    /* Across lines: kept */
    select_range(w, 2, 10);
    notepad_show_find(&w->tab, FALSE);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(st->np_find_entry)), ==, "two");
    g_assert_false(gtk_widget_get_visible(st->np_replace_box));
    g_assert_cmpint(st->np_origin, ==, 2);
    /* Longer than 200 characters: kept */
    gchar* longer = g_strnfill(201, 'a');
    gtk_text_buffer_set_text(w->tab.buffer, longer, -1);
    select_range(w, 0, 201);
    notepad_show_find(&w->tab, FALSE);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(st->np_find_entry)), ==, "two");
    select_range(w, 0, 200);
    notepad_show_find(&w->tab, FALSE);
    g_assert_cmpuint(strlen(gtk_editable_get_text(GTK_EDITABLE(st->np_find_entry))), ==, 200);
    g_free(longer);
    /* The go to bar closes when the find bar opens */
    gtk_widget_set_visible(st->np_goto_bar, TRUE);
    notepad_show_find(&w->tab, FALSE);
    g_assert_false(gtk_widget_get_visible(st->np_goto_bar));
    world_free(w);
}

static void test_replace(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", NULL, "a cat, a Cat, a dog");
    EditorModeState* st = &w->st;
    g_assert_true(key(w, GDK_KEY_h, GDK_CONTROL_MASK));
    g_assert_true(gtk_widget_get_visible(st->np_replace_box));
    set_entry(st->np_replace_entry, "lion");
    /* Nothing to replace yet: Replace finds first */
    set_entry(st->np_find_entry, "zzz");
    set_entry(st->np_find_entry, "");
    click(st->np_find_bar, 3);
    text_is(w, "a cat, a Cat, a dog");
    set_entry(st->np_find_entry, "cat");
    g_assert_cmpint(st->np_ms, ==, 2);
    click(st->np_find_bar, 3);
    text_is(w, "a lion, a Cat, a dog");
    status_is(w, "Occurrence replaced");
    g_assert_cmpint(st->np_ms, ==, 10);
    cursor_is(w, 10, 10);
    /* One undo step */
    gtk_text_buffer_undo(w->tab.buffer);
    text_is(w, "a cat, a Cat, a dog");
    gtk_text_buffer_redo(w->tab.buffer);
    /* The text changed: the match is dropped, Enter finds first */
    g_assert_cmpint(st->np_ms, ==, -1);
    g_assert_true(entry_key(st->np_replace_entry, GDK_KEY_Return, 0));
    text_is(w, "a lion, a Cat, a dog");
    g_assert_cmpint(st->np_ms, ==, 10);
    /* Enter again replaces; the last one: not found after */
    g_assert_true(entry_key(st->np_replace_entry, GDK_KEY_Return, 0));
    text_is(w, "a lion, a lion, a dog");
    status_is(w, "Cannot find \"cat\"");
    /* Shift+Enter in the replace entry: the previous match */
    set_entry(st->np_find_entry, "a");
    g_assert_true(entry_key(st->np_replace_entry, GDK_KEY_Return, GDK_SHIFT_MASK));
    text_is(w, "a lion, a lion, a dog");
    /* A selection equal to the query is replaced */
    notepad_hide_find(&w->tab);
    gtk_text_buffer_set_text(w->tab.buffer, "x dog y", -1);
    notepad_show_find(&w->tab, TRUE);
    set_entry(st->np_find_entry, "zz");
    set_entry(st->np_find_entry, "DOG");
    st->np_ms = st->np_me = -1;
    select_range(w, 2, 5);
    click(st->np_find_bar, 3);
    text_is(w, "x lion y");
    /* A selection that is not the query: found first */
    set_entry(st->np_find_entry, "zz");
    set_entry(st->np_find_entry, "y");
    st->np_ms = st->np_me = -1;
    select_range(w, 0, 3);
    click(st->np_find_bar, 3);
    text_is(w, "x lion y");
    g_assert_cmpint(st->np_ms, ==, 7);
    /* A selection longer than the match */
    st->np_ms = st->np_me = -1;
    select_range(w, 6, 8);
    click(st->np_find_bar, 3);
    text_is(w, "x lion y");
    gtk_text_buffer_set_text(w->tab.buffer, "x lion yy", -1);
    st->np_ms = st->np_me = -1;
    select_range(w, 7, 9); /* starts with the match, longer */
    click(st->np_find_bar, 3);
    text_is(w, "x lion yy");
    /* The cursor moved off the current match: replaced there, the cursor after */
    gtk_text_buffer_set_text(w->tab.buffer, "a cat, a dog", -1);
    set_entry(st->np_find_entry, "zz");
    set_entry(st->np_find_entry, "cat");
    g_assert_cmpint(st->np_ms, ==, 2);
    GtkTextIter at;
    gtk_text_buffer_get_iter_at_offset(w->tab.buffer, &at, 10);
    gtk_text_buffer_place_cursor(w->tab.buffer, &at);
    click(st->np_find_bar, 3);
    text_is(w, "a lion, a dog");
    status_is(w, "Cannot find \"cat\"");
    cursor_is(w, 6, 6);
    /* Replace All */
    gtk_text_buffer_set_text(w->tab.buffer, "aaa Aa", -1);
    set_entry(st->np_find_entry, "a");
    set_entry(st->np_replace_entry, "ab");
    click(st->np_find_bar, 4);
    text_is(w, "ababab abab");
    status_is(w, "Replaced 5 occurrences");
    assert_tags(w, "[0 1][2 3][4 5][7 8][9 10]", ""); /* the "a" in the new text */
    gtk_text_buffer_undo(w->tab.buffer);
    text_is(w, "aaa Aa");
    set_entry(st->np_find_entry, "aaa");
    click(st->np_find_bar, 4);
    status_is(w, "Replaced 1 occurrence");
    set_entry(st->np_find_entry, "q");
    click(st->np_find_bar, 4);
    status_is(w, "Cannot find \"q\"");
    /* An empty query: nothing */
    set_entry(st->np_find_entry, "");
    status_is(w, "");
    click(st->np_find_bar, 4);
    click(st->np_find_bar, 3);
    status_is(w, "");
    text_is(w, "ab Aa");
    /* The close button */
    click(st->np_find_bar, 2);
    g_assert_false(gtk_widget_get_visible(st->np_find_bar));
    world_free(w);
}

static void test_goto(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", NULL, "one\ntwo\nthree");
    EditorModeState* st = &w->st;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(w->tab.buffer, &it, 1);
    gtk_text_buffer_place_cursor(w->tab.buffer, &it);
    notepad_show_find(&w->tab, FALSE);
    set_entry(st->np_find_entry, "three");
    g_assert_true(key(w, GDK_KEY_g, GDK_CONTROL_MASK));
    g_assert_true(gtk_widget_get_visible(st->np_goto_bar));
    g_assert_false(gtk_widget_get_visible(st->np_find_bar)); /* closed, the match selected */
    cursor_is(w, 13, 8);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(st->np_goto_entry)), ==, "3"); /* the line of the cursor: the match */
    gint a = -1, b = -1;
    g_assert_true(gtk_editable_get_selection_bounds(GTK_EDITABLE(st->np_goto_entry), &a, &b));
    g_assert_cmpint(a, ==, 0);
    g_assert_cmpint(b, ==, 1);
    static const struct {
        const gchar* text;
        const gchar* status;
    } BAD[] = {{"abc", "Type a line number"}, {"", "Type a line number"},     {"0", "Type a line number"},
               {"-1", "Type a line number"}, {"2x", "Type a line number"}, {"4", "The file has 3 lines"},
               {"99", "The file has 3 lines"}};
    for (guint i = 0; i < G_N_ELEMENTS(BAD); i++) {
        set_entry(st->np_goto_entry, BAD[i].text);
        g_signal_emit_by_name(st->np_goto_entry, "activate");
        status_is(w, BAD[i].status);
        g_assert_true(gtk_widget_get_visible(st->np_goto_bar));
    }
    events_are("");
    set_entry(st->np_goto_entry, " 3 \t");
    click(st->np_goto_bar, 0);
    events_are("");
    GtkTextIter cursor;
    gtk_text_buffer_get_iter_at_mark(w->tab.buffer, &cursor, gtk_text_buffer_get_insert(w->tab.buffer));
    g_assert_cmpint(gtk_text_iter_get_line(&cursor), ==, 2);
    g_assert_true(gtk_text_iter_starts_line(&cursor));
    status_is(w, "");
    g_assert_false(gtk_widget_get_visible(st->np_goto_bar));
    /* Escape in the entry, the close button */
    g_assert_true(key(w, GDK_KEY_G, GDK_CONTROL_MASK));
    g_assert_false(entry_key(st->np_goto_entry, GDK_KEY_a, 0));
    g_assert_true(entry_key(st->np_goto_entry, GDK_KEY_Escape, 0));
    g_assert_false(gtk_widget_get_visible(st->np_goto_bar));
    g_assert_true(key(w, GDK_KEY_g, GDK_CONTROL_MASK));
    click(st->np_goto_bar, 1);
    g_assert_false(gtk_widget_get_visible(st->np_goto_bar));
    /* One line */
    gtk_text_buffer_set_text(w->tab.buffer, "x", -1);
    g_assert_true(key(w, GDK_KEY_g, GDK_CONTROL_MASK));
    set_entry(st->np_goto_entry, "2");
    g_signal_emit_by_name(st->np_goto_entry, "activate");
    status_is(w, "The file has 1 line");
    /* notepad_reset closes it */
    notepad_reset(&w->tab);
    g_assert_false(gtk_widget_get_visible(st->np_goto_bar));
    world_free(w);
}

static void test_save(void) {
    if (no_display()) return;
    World* w = world_new("doc.txt", NULL, "x");
    EditorModeState* st = &w->st;
    /* No path: Ctrl+S asks for one */
    g_assert_true(key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    events_are("");
    g_assert_true(gtk_widget_get_visible(st->np_save_bar));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(st->np_save_entry)), ==, "doc.txt");
    set_entry(st->np_save_entry, "");
    g_signal_emit_by_name(st->np_save_entry, "activate");
    events_are("");
    g_assert_false(gtk_widget_get_visible(st->np_save_bar));
    notepad_show_save_as(&w->tab);
    gchar* dir = g_dir_make_tmp("test-notepad-XXXXXX", NULL);
    gchar* target = g_build_filename(dir, "new.txt", NULL);
    set_entry(st->np_save_entry, target);
    click(st->np_save_bar, 0);
    events_are("");
    /* Written there; the tab now that file */
    gchar* written = NULL;
    g_assert_true(g_file_get_contents(target, &written, NULL, NULL));
    g_assert_cmpstr(written, ==, "x");
    g_free(written);
    g_assert_cmpstr(w->tab.path, ==, target);
    g_assert_cmpstr(w->tab.name, ==, "new.txt");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(gtk_widget_get_last_child(w->tab.tab_label))), ==, "new.txt");
    g_unlink(target);
    g_rmdir(dir);
    g_free(target);
    g_free(dir);
    g_assert_false(gtk_widget_get_visible(st->np_save_bar));
    /* Cancel, Escape */
    notepad_show_save_as(&w->tab);
    click(st->np_save_bar, 1);
    g_assert_false(gtk_widget_get_visible(st->np_save_bar));
    events_are("");
    notepad_show_save_as(&w->tab);
    g_assert_true(entry_key(st->np_save_entry, GDK_KEY_Escape, 0));
    g_assert_false(gtk_widget_get_visible(st->np_save_bar));
    /* An empty path as no path; no name: untitled.txt */
    g_free(w->tab.path);
    w->tab.path = g_strdup("");
    g_free(w->tab.name);
    w->tab.name = NULL;
    g_assert_true(key(w, GDK_KEY_S, GDK_CONTROL_MASK));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(st->np_save_entry)), ==, "untitled.txt");
    notepad_hide_save_as(&w->tab);
    /* A path: saved (the real editor_save_current(): the current tab
     * written over the file, unmodified); Ctrl+Shift+S asks */
    gchar* save_dir = g_dir_make_tmp("test_editor_notepad-XXXXXX", NULL);
    g_free(w->tab.path);
    w->tab.path = g_build_filename(save_dir, "doc.txt", NULL);
    w->tab.final_break = "\n";
    w->tab.line_ending = "Unix (LF)";
    w->app->editors = g_list_append(NULL, &w->tab);
    g_assert_true(g_file_set_contents(w->tab.path, "older text\n", -1, NULL));
    editor_watch_record(&w->tab); /* as opened from it: no conflict */
    gtk_text_buffer_set_modified(w->tab.buffer, TRUE);
    g_assert_true(key(w, GDK_KEY_s, GDK_CONTROL_MASK));
    gchar* saved = NULL;
    GtkTextIter ws, we;
    gtk_text_buffer_get_bounds(w->tab.buffer, &ws, &we);
    gchar* want = gtk_text_buffer_get_text(w->tab.buffer, &ws, &we, FALSE);
    gchar* want_file = g_strconcat(want, "\n", NULL);
    g_assert_true(g_file_get_contents(w->tab.path, &saved, NULL, NULL));
    g_assert_cmpstr(saved, ==, want_file);
    g_assert_false(gtk_text_buffer_get_modified(w->tab.buffer));
    g_free(saved);
    g_free(want);
    g_free(want_file);
    editor_watch_free(w->app);
    g_list_free(w->app->editors);
    w->app->editors = NULL;
    g_unlink(w->tab.path);
    g_rmdir(save_dir);
    g_free(save_dir);
    events_are("");
    g_assert_false(gtk_widget_get_visible(st->np_save_bar));
    g_assert_true(key(w, GDK_KEY_S, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_true(gtk_widget_get_visible(st->np_save_bar));
    events_are("");
    /* notepad_reset closes every bar */
    gtk_widget_set_visible(st->np_goto_bar, TRUE);
    notepad_show_find(&w->tab, FALSE);
    notepad_reset(&w->tab);
    g_assert_false(gtk_widget_get_visible(st->np_find_bar));
    g_assert_false(gtk_widget_get_visible(st->np_goto_bar));
    g_assert_false(gtk_widget_get_visible(st->np_save_bar));
    /* Escape closes them too */
    notepad_show_save_as(&w->tab);
    gtk_widget_set_visible(st->np_goto_bar, TRUE);
    notepad_show_find(&w->tab, FALSE);
    gtk_widget_set_visible(st->np_goto_bar, TRUE);
    g_assert_true(key(w, GDK_KEY_Escape, 0));
    g_assert_false(gtk_widget_get_visible(st->np_find_bar));
    g_assert_false(gtk_widget_get_visible(st->np_goto_bar));
    g_assert_false(gtk_widget_get_visible(st->np_save_bar));
    world_free(w);
}

static void test_keys(void) {
    if (no_display()) return;
    World* w = world_new("a.txt", NULL, "one\ntwo\nthree");
    EditorModeState* st = &w->st;
    /* Undo, redo (Ctrl+Y, Ctrl+Shift+Z) */
    GtkTextIter it;
    gtk_text_buffer_get_end_iter(w->tab.buffer, &it);
    gtk_text_buffer_insert(w->tab.buffer, &it, "!", -1);
    g_assert_true(key(w, GDK_KEY_z, GDK_CONTROL_MASK));
    text_is(w, "one\ntwo\nthree");
    g_assert_true(key(w, GDK_KEY_y, GDK_CONTROL_MASK));
    text_is(w, "one\ntwo\nthree!");
    g_assert_true(key(w, GDK_KEY_Z, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_Z, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    text_is(w, "one\ntwo\nthree!");
    /* Alignments */
    g_assert_true(key(w, GDK_KEY_l, GDK_CONTROL_MASK));
    note_align(w);
    g_assert_true(key(w, GDK_KEY_E, GDK_CONTROL_MASK));
    note_align(w);
    g_assert_true(key(w, GDK_KEY_r, GDK_CONTROL_MASK));
    note_align(w);
    g_assert_true(key(w, GDK_KEY_J, GDK_CONTROL_MASK));
    note_align(w);
    events_are("[0 three!][37 three!][74 three!][74 three! align-fill]"); /* 80 columns; fill keeps the spaces */
    g_assert_false(key(w, GDK_KEY_l, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    /* The Ctrl+K chord */
    g_assert_true(key(w, GDK_KEY_k, GDK_CONTROL_MASK));
    g_assert_true(st->np_chord_k);
    status_is(w, "Ctrl+K was pressed: waiting for the second key");
    g_assert_false(key(w, GDK_KEY_Control_L, GDK_CONTROL_MASK));
    g_assert_false(key(w, GDK_KEY_ISO_Level3_Shift, 0));
    g_assert_true(st->np_chord_k);
    g_assert_true(key(w, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_false(st->np_chord_k);
    status_is(w, "Ctrl+K: no command for this key");
    g_assert_true(key(w, GDK_KEY_K, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_o, 0));
    status_is(w, "Ctrl+K: no command for this key");
    g_assert_true(key(w, GDK_KEY_k, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_I, GDK_CONTROL_MASK)); /* no help card: nothing */
    status_is(w, "");
    g_assert_false(key(w, GDK_KEY_k, GDK_CONTROL_MASK | GDK_ALT_MASK));
    /* Ctrl+K Ctrl+R: rename (no language server here) */
    g_assert_true(key(w, GDK_KEY_k, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_false(st->np_chord_k);
    events_are("");
    message_is(w, "No code navigation for this file type");
    /* Whole lines */
    gtk_text_buffer_set_text(w->tab.buffer, "one\ntwo\nthree", -1);
    gtk_text_buffer_get_iter_at_line(w->tab.buffer, &it, 1);
    gtk_text_buffer_place_cursor(w->tab.buffer, &it);
    g_assert_true(key(w, GDK_KEY_Up, GDK_ALT_MASK));
    text_is(w, "two\none\nthree");
    g_assert_true(key(w, GDK_KEY_KP_Down, GDK_ALT_MASK));
    text_is(w, "one\ntwo\nthree");
    g_assert_true(key(w, GDK_KEY_KP_Up, GDK_ALT_MASK));
    text_is(w, "two\none\nthree");
    g_assert_true(key(w, GDK_KEY_Down, GDK_ALT_MASK | GDK_SHIFT_MASK));
    text_is(w, "two\ntwo\none\nthree");
    g_assert_true(key(w, GDK_KEY_K, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    text_is(w, "two\none\nthree");
    g_assert_false(key(w, GDK_KEY_Up, GDK_ALT_MASK | GDK_CONTROL_MASK));
    /* Comments: none known for a text file */
    g_assert_true(key(w, GDK_KEY_slash, GDK_CONTROL_MASK));
    message_is(w, "No comments known for this file type");
    g_assert_true(key(w, GDK_KEY_KP_Divide, GDK_CONTROL_MASK));
    message_is(w, "No comments known for this file type");
    g_free(w->tab.name);
    w->tab.name = g_strdup("a.c");
    g_assert_true(key(w, GDK_KEY_slash, GDK_CONTROL_MASK));
    events_are("");
    status_is(w, "");
    text_is(w, "two\n// one\nthree"); /* the line of the cursor */
    /* Code navigation without a language server: messages */
    g_assert_true(key(w, GDK_KEY_minus, GDK_CONTROL_MASK | GDK_ALT_MASK));
    message_is(w, "No previous location");
    g_assert_true(key(w, GDK_KEY_minus, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    message_is(w, "No next location");
    g_assert_true(key(w, GDK_KEY_underscore, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    message_is(w, "No next location");
    g_assert_true(key(w, GDK_KEY_KP_Subtract, GDK_CONTROL_MASK | GDK_ALT_MASK));
    message_is(w, "No previous location");
    events_are("");
    /* F6: the panels; Ctrl+F6 not taken */
    app_events_subscribe(w->app, APP_EVENT_FOCUS_NEXT_PANEL, on_next_panel);
    app_events_subscribe(w->app, APP_EVENT_FOCUS_PREV_PANEL, on_prev_panel);
    g_assert_true(key(w, GDK_KEY_F6, 0));
    g_assert_true(key(w, GDK_KEY_F6, GDK_SHIFT_MASK));
    events_are("[next panel][prev panel]");
    g_assert_false(key(w, GDK_KEY_F6, GDK_CONTROL_MASK));
    g_assert_false(key(w, GDK_KEY_F3, GDK_CONTROL_MASK));
    /* Other keys taken */
    static const struct {
        guint keyval;
        GdkModifierType mods;
    } TAKEN[] = {{GDK_KEY_space, GDK_CONTROL_MASK},
                 {GDK_KEY_space, GDK_CONTROL_MASK | GDK_SHIFT_MASK},
                 {GDK_KEY_M, GDK_CONTROL_MASK | GDK_SHIFT_MASK},
                 {GDK_KEY_period, GDK_CONTROL_MASK},
                 {GDK_KEY_F8, 0},
                 {GDK_KEY_F8, GDK_SHIFT_MASK}};
    for (guint i = 0; i < G_N_ELEMENTS(TAKEN); i++) g_assert_true(key(w, TAKEN[i].keyval, TAKEN[i].mods));
    /* Not taken */
    g_assert_false(key(w, GDK_KEY_a, 0));
    g_assert_false(key(w, GDK_KEY_q, GDK_CONTROL_MASK));
    g_assert_false(key(w, GDK_KEY_F8, GDK_CONTROL_MASK));
    g_assert_false(key(w, GDK_KEY_F2, 0));
    g_assert_false(key(w, GDK_KEY_period, GDK_CONTROL_MASK | GDK_ALT_MASK));
    /* A click on the info label opens the Problems panel (kept to the end:
     * the page stays) */
    GtkWidget* nb = gtk_notebook_new();
    g_object_ref_sink(nb);
    w->app->notebook = nb;
    GListModel* ctrls = gtk_widget_observe_controllers(st->np_info_label);
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "released", 1, 1.0, 1.0);
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb)), ==, 1);
    world_free(w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    events = g_string_new(NULL);
    g_test_add_func("/editor_notepad/build", test_build);
    g_test_add_func("/editor_notepad/find", test_find);
    g_test_add_func("/editor_notepad/selection_query", test_selection_query);
    g_test_add_func("/editor_notepad/replace", test_replace);
    g_test_add_func("/editor_notepad/goto", test_goto);
    g_test_add_func("/editor_notepad/save", test_save);
    g_test_add_func("/editor_notepad/keys", test_keys);
    return g_test_run();
}

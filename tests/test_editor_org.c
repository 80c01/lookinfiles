/* Unit tests of editor_org (rust/lookin/src/editor/editor_org.rs): which
 * tabs are Org, folding (startup, TAB on headings and drawers, Shift+TAB,
 * show all, the cursor revealing a fold), structure editing (promote,
 * demote, moves with their folds, new headings and items), TODO keywords,
 * priorities, tags, checkboxes and cookies, tables, timestamps, templates,
 * the prompts (dates, tags, links, regexps), links opened, navigation, the
 * C-c prefixes and their messages, the keys claimed, the M-x names, the
 * tab label updated (the real editor_tab_label_update()). The files opened
 * are seen by the editor's open hook, the clock is wrapped, the Emacs
 * minibuffer is real;
 * Vim tabs have a real engine (Insert mode unless set otherwise). Needs a display (GTK): skipped without one. */
#include "editor/editor.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "vim/vim_engine.h"
#include "display_test.h"
#include <glib/gstdio.h>
#include <string.h>

static GString* events;

/* The editor's open hook (a file without a tab): the file opened */
static gboolean on_open(AppData* app, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)app;
    (void)dedicated;
    g_string_append_printf(events, "[open %s %s]", name, strrchr(full, '/') + 1);
    return TRUE;
}

void __wrap_gtk_uri_launcher_launch(GtkUriLauncher* self, GtkWindow* parent, GCancellable* cancellable,
                                    GAsyncReadyCallback callback, gpointer user_data);
void __wrap_gtk_uri_launcher_launch(GtkUriLauncher* self, GtkWindow* parent, GCancellable* cancellable,
                                    GAsyncReadyCallback callback, gpointer user_data) {
    (void)parent;
    (void)cancellable;
    (void)callback;
    (void)user_data;
    const gchar* uri = gtk_uri_launcher_get_uri(self);
    const gchar* last = strrchr(uri, '/');
    g_string_append_printf(events, "[launch %s]", g_str_has_prefix(uri, "file://") ? last + 1 : uri);
}

/* Wednesday 4 November 2026, 10:07 */
GDateTime* __wrap_g_date_time_new_now_local(void);
GDateTime* __wrap_g_date_time_new_now_local(void) {
    return g_date_time_new_local(2026, 11, 4, 10, 7, 30);
}

/* ------------------------------------------------------------------------- */

typedef struct {
    AppData* app;
    EditorTab tab;
    EditorModeState st;
    GtkWidget* win;
} World;

/* Vim's Insert mode on or off: the engine of the tab (made the first
 * time), the cursor left where it is */
static void set_inserting(World* w, gboolean on) {
    static const VimHost HOST = {0};
    if (w->st.vim == NULL) w->st.vim = vim_engine_new(w->tab.buffer, &HOST, &w->tab);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(w->tab.buffer, &it, gtk_text_buffer_get_insert(w->tab.buffer));
    gint at = gtk_text_iter_get_offset(&it);
    vim_engine_reset(w->st.vim);
    if (on) vim_engine_feed(w->st.vim, 'i');
    gtk_text_buffer_get_iter_at_offset(w->tab.buffer, &it, at);
    gtk_text_buffer_place_cursor(w->tab.buffer, &it);
}

static World* cur;

/* The Emacs echo area */
static const gchar* echo_now(void) {
    return gtk_label_get_text(GTK_LABEL(cur->st.emacs_mb_echo));
}

static void echo_clear(void) {
    gtk_label_set_text(GTK_LABEL(cur->st.emacs_mb_echo), "");
}

/* The prompt opened since the last look, as events: emacs_prompt() sets
 * the prompt label, emptied here once seen */
static void flush_prompt(void) {
    if (cur == NULL) return;
    EditorModeState* st = &cur->st;
    GtkLabel* l = GTK_LABEL(st->emacs_mb_prompt);
    if (st->emacs_mini_mode != EMACS_MINI_CALLBACK || *gtk_label_get_text(l) == '\0') return;
    g_string_append_printf(events, "[prompt '%s' '%s' %s]", gtk_label_get_text(l),
                           gtk_editable_get_text(GTK_EDITABLE(st->emacs_mb_entry)),
                           st->emacs_prompt_data != NULL ? st->emacs_prompt_data : "-");
    if (st->emacs_completions != NULL) {
        g_string_append_printf(events, "[completions %d", st->emacs_complete_word);
        for (guint i = 0; i < st->emacs_completions->len; i++) {
            g_string_append_printf(events, " %s", (const gchar*)g_ptr_array_index(st->emacs_completions, i));
        }
        g_string_append(events, "]");
    }
    gtk_label_set_text(l, "");
}

/* The tab label's text (set by editor_tab_label_update(): the name, a dot
 * when modified) and its icon, then "-" again */
static void label_was(World* w, const gchar* text) {
    GtkWidget* label = gtk_widget_get_last_child(w->tab.tab_label);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, text);
    g_assert_cmpint(gtk_image_get_storage_type(GTK_IMAGE(gtk_widget_get_first_child(w->tab.tab_label))), !=, GTK_IMAGE_EMPTY);
    gtk_label_set_text(GTK_LABEL(label), "-");
}

static const gchar* events_now(void) {
    flush_prompt();
    return events->str;
}

static World* world_new(const gchar* name, EditorMode mode, const gchar* text) {
    World* w = g_new0(World, 1);
    w->app = g_new0(AppData, 1);
    w->win = gtk_window_new();
    w->app->window = GTK_WINDOW(w->win);
    w->tab.app = w->app;
    w->tab.name = g_strdup(name);
    w->tab.mode = mode;
    w->tab.mode_state = &w->st;
    w->st.tab = &w->tab;
    w->st.np_status_label = g_object_ref_sink(gtk_label_new(""));
    w->tab.buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w->tab.buffer, text, -1);
    GtkTextIter s;
    gtk_text_buffer_get_start_iter(w->tab.buffer, &s);
    gtk_text_buffer_place_cursor(w->tab.buffer, &s);
    w->tab.view = gtk_text_view_new_with_buffer(w->tab.buffer);
    gtk_window_set_child(GTK_WINDOW(w->win), w->tab.view);
    w->tab.tab_label = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0));
    gtk_box_append(GTK_BOX(w->tab.tab_label), gtk_image_new());
    gtk_box_append(GTK_BOX(w->tab.tab_label), gtk_label_new("-"));
    emacs_build_ui(&w->tab, &w->st);
    g_object_ref_sink(w->st.emacs_box);
    cur = w;
    g_string_truncate(events, 0);
    w->st.vim_cl_echo = g_object_ref_sink(gtk_label_new(""));
    if (mode == EDITOR_MODE_VIM) set_inserting(w, TRUE);
    return w;
}

static void world_free(World* w) {
    g_signal_handlers_disconnect_matched(w->tab.buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &w->tab);
    gtk_window_destroy(GTK_WINDOW(w->win));
    g_object_unref(w->tab.buffer);
    g_object_unref(w->st.np_status_label);
    g_object_unref(w->st.vim_cl_echo);
    g_object_unref(w->tab.tab_label);
    if (w->st.vim != NULL) vim_engine_free(w->st.vim);
    g_free(w->tab.name);
    g_free(w->tab.path);
    g_free(w->app);
    g_object_unref(w->st.emacs_box);
    g_free(w->st.emacs_prompt_data);
    if (w->st.emacs_completions != NULL) g_ptr_array_unref(w->st.emacs_completions);
    g_free(w);
    cur = NULL;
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

/* The lines hidden by the fold tag, as "0110..." */
static gchar* hidden_of(World* w) {
    GString* s = g_string_new(NULL);
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(w->tab.buffer), "org_folded");
    for (gint i = 0; i < gtk_text_buffer_get_line_count(w->tab.buffer); i++) {
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_line(w->tab.buffer, &it, i);
        g_string_append_c(s, t != NULL && gtk_text_iter_has_tag(&it, t) ? '1' : '0');
    }
    return g_string_free(s, FALSE);
}

#define assert_hidden(w, expected)                                                                             \
    do {                                                                                                       \
        gchar* h_ = hidden_of(w);                                                                              \
        g_assert_cmpstr(h_, ==, expected);                                                                     \
        g_free(h_);                                                                                            \
    } while (0)

static void cursor_at(World* w, gint line, gint col) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(w->tab.buffer, &it, line, col);
    gtk_text_buffer_place_cursor(w->tab.buffer, &it);
}

static void cursor_is(World* w, gint line, gint col) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(w->tab.buffer, &it, gtk_text_buffer_get_insert(w->tab.buffer));
    g_assert_cmpint(gtk_text_iter_get_line(&it), ==, line);
    g_assert_cmpint(gtk_text_iter_get_line_offset(&it), ==, col);
}

static gboolean key(World* w, guint keyval, GdkModifierType mods) {
    return orgmode_editor_handle_key(w->app, &w->tab, keyval, mods);
}

/* C-c then a key (with Ctrl or not) */
static void cc(World* w, guint keyval, gboolean ctrl) {
    g_assert_true(key(w, GDK_KEY_c, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo_now(), ==, "C-c-");
    g_assert_true(key(w, keyval, ctrl ? GDK_CONTROL_MASK : 0));
}

static void echo_is(const gchar* expected) {
    g_assert_cmpstr(echo_now(), ==, expected);
}

static void events_are(const gchar* expected) {
    flush_prompt();
    g_assert_cmpstr(events->str, ==, expected);
    g_string_truncate(events, 0);
}

/* The answer typed in the minibuffer (RET) */
static void answer(const gchar* text) {
    flush_prompt();
    EditorModeState* st = &cur->st;
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_CALLBACK);
    g_assert_nonnull(st->emacs_prompt_cb);
    gtk_editable_set_text(GTK_EDITABLE(st->emacs_mb_entry), text);
    g_signal_emit_by_name(st->emacs_mb_entry, "activate");
}

/* ------------------------------------------------------------------------- */

static void test_is_org(void) {
    if (no_display()) return;
    World* w = world_new("a.org", EDITOR_MODE_NOTEPAD, "");
    g_assert_true(orgmode_editor_is_org(&w->tab));
    w->tab.text_mode = TRUE;
    g_assert_false(orgmode_editor_is_org(&w->tab));
    w->tab.mode = EDITOR_MODE_ORGMODE;
    g_assert_true(orgmode_editor_is_org(&w->tab));
    w->tab.mode = EDITOR_MODE_EMACS;
    w->tab.text_mode = FALSE;
    g_free(w->tab.name);
    w->tab.name = g_strdup("a.txt");
    g_assert_false(orgmode_editor_is_org(&w->tab));
    g_free(w->tab.name);
    w->tab.name = NULL;
    g_assert_false(orgmode_editor_is_org(&w->tab));
    g_assert_false(orgmode_editor_is_org(NULL));
    /* Not Org: keys, commands and names are not taken */
    g_assert_false(key(w, GDK_KEY_Tab, 0));
    g_assert_false(orgmode_editor_command(&w->tab, "org-cycle"));
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    orgmode_editor_add_command_names(&w->tab, names);
    g_assert_cmpuint(names->len, ==, 0);
    w->tab.mode = EDITOR_MODE_ORGMODE;
    orgmode_editor_add_command_names(&w->tab, names);
    g_assert_cmpuint(names->len, ==, 44);
    g_assert_cmpstr(g_ptr_array_index(names, 0), ==, "org-cycle");
    g_assert_cmpstr(g_ptr_array_index(names, 2), ==, "org-shifttab");
    g_assert_cmpstr(g_ptr_array_index(names, 43), ==, "org-table-align");
    g_ptr_array_unref(names);
    g_assert_false(orgmode_editor_command(&w->tab, "org-nothing"));
    /* No mode state: no key */
    w->tab.mode_state = NULL;
    g_assert_false(key(w, GDK_KEY_Tab, 0));
    g_assert_false(orgmode_editor_claims_key(&w->tab, GDK_KEY_Left, GDK_ALT_MASK));
    world_free(w);
}

static const gchar* DOC = "#+STARTUP: overview\n"
                          "* One\n"
                          "text one\n"
                          "** Two\n"
                          "text two\n"
                          "* Three\n"
                          ":PROPERTIES:\n"
                          ":ID: 1\n"
                          ":END:\n"
                          "body";

static void test_folding(void) {
    if (no_display()) return;
    World* w = world_new("a.org", EDITOR_MODE_ORGMODE, DOC);
    cursor_at(w, 4, 0);
    orgmode_editor_init(&w->tab);
    assert_hidden(w, "0011101111");
    cursor_is(w, 1, 0); /* the cursor left the hidden lines */
    /* TAB on a folded heading: its children, then the subtree, then folded */
    g_assert_true(key(w, GDK_KEY_Tab, 0));
    echo_is("CHILDREN");
    assert_hidden(w, "0000101111");
    g_assert_true(key(w, GDK_KEY_Tab, 0));
    echo_is("SUBTREE");
    assert_hidden(w, "0000001111");
    g_assert_true(key(w, GDK_KEY_Tab, 0));
    echo_is("FOLDED");
    assert_hidden(w, "0011101111");
    /* A heading without children: its drawer stays folded */
    cursor_at(w, 5, 0);
    g_assert_true(key(w, GDK_KEY_Tab, 0));
    echo_is("SUBTREE (NO CHILDREN)");
    assert_hidden(w, "0011100110");
    /* A drawer shows and folds */
    cursor_at(w, 6, 0);
    g_assert_true(key(w, GDK_KEY_Tab, 0));
    echo_is("Shown");
    assert_hidden(w, "0011100000");
    g_assert_true(key(w, GDK_KEY_Tab, 0));
    echo_is("Folded");
    assert_hidden(w, "0011100110");
    /* Nothing to fold: TAB not taken, the command says so */
    cursor_at(w, 0, 0);
    g_assert_false(key(w, GDK_KEY_Tab, 0));
    g_assert_true(orgmode_editor_command(&w->tab, "org-cycle"));
    echo_is("Nothing to fold here");
    /* Global cycling: OVERVIEW -> CONTENTS -> SHOW ALL -> OVERVIEW */
    g_assert_true(key(w, GDK_KEY_ISO_Left_Tab, GDK_SHIFT_MASK));
    echo_is("CONTENTS");
    assert_hidden(w, "0010101111");
    g_assert_true(key(w, GDK_KEY_Tab, GDK_SHIFT_MASK));
    echo_is("SHOW ALL");
    assert_hidden(w, "0000000000");
    g_assert_true(orgmode_editor_command(&w->tab, "org-global-cycle"));
    echo_is("OVERVIEW");
    assert_hidden(w, "0011101111");
    /* The cursor moved into a fold reveals the entry and its parents */
    cursor_at(w, 4, 2);
    assert_hidden(w, "0010001111");
    /* Show all */
    g_assert_true(orgmode_editor_command(&w->tab, "org-show-all"));
    echo_is("SHOW ALL");
    assert_hidden(w, "0000000000");
    g_assert_true(key(w, GDK_KEY_ISO_Left_Tab, 0));
    echo_is("OVERVIEW");
    /* Text mode: reset shows everything */
    w->tab.text_mode = TRUE;
    w->tab.mode = EDITOR_MODE_EMACS;
    orgmode_editor_reset_visibility(&w->tab);
    assert_hidden(w, "0000000000");
    world_free(w);

    /* An empty heading, #+STARTUP: content, Vim and Notepad messages */
    w = world_new("a.org", EDITOR_MODE_VIM, "#+STARTUP: content\n* A\n* B\nx\n** C\ny");
    orgmode_editor_init(&w->tab);
    assert_hidden(w, "000101");
    cursor_at(w, 1, 0);
    g_assert_true(key(w, GDK_KEY_Tab, 0));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w->st.vim_cl_echo)), ==, "EMPTY ENTRY"); /* vim_echo */
    w->tab.mode = EDITOR_MODE_NOTEPAD;
    cursor_at(w, 2, 0);
    g_assert_true(key(w, GDK_KEY_Tab, 0));
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(w->st.np_status_label)), ==, "CHILDREN");
    world_free(w);

    /* OVERVIEW folds only the level-1 subtrees; the cursor in a deep fold
     * reveals every parent */
    w = world_new("a.org", EDITOR_MODE_ORGMODE, "#+STARTUP: overview\n** X\nx\n* A\n** B\n*** C\nc");
    orgmode_editor_init(&w->tab);
    assert_hidden(w, "0000111");
    cursor_at(w, 6, 0);
    assert_hidden(w, "0000000");
    world_free(w);
}

static void test_structure(void) {
    if (no_display()) return;
    World* w = world_new("a.org", EDITOR_MODE_ORGMODE, "* A\na\n** B\n* C\nc");
    orgmode_editor_reset_visibility(&w->tab);
    orgmode_editor_command(&w->tab, "org-show-all");
    /* Demote a heading, then its subtree */
    cursor_at(w, 0, 2);
    g_assert_true(orgmode_editor_claims_key(&w->tab, GDK_KEY_Right, GDK_ALT_MASK));
    g_assert_false(orgmode_editor_claims_key(&w->tab, GDK_KEY_Right, GDK_ALT_MASK | GDK_CONTROL_MASK));
    g_assert_false(orgmode_editor_claims_key(&w->tab, GDK_KEY_Up, GDK_ALT_MASK));
    g_assert_true(key(w, GDK_KEY_Right, GDK_ALT_MASK));
    assert_text(w, "** A\na\n** B\n* C\nc");
    events_are("");
    label_was(w, "a.org  \xe2\x80\xa2");
    gtk_text_buffer_set_modified(w->tab.buffer, FALSE);
    g_assert_true(key(w, GDK_KEY_Left, GDK_ALT_MASK));
    g_assert_true(key(w, GDK_KEY_Right, GDK_ALT_MASK | GDK_SHIFT_MASK));
    assert_text(w, "** A\na\n*** B\n* C\nc");
    g_assert_true(key(w, GDK_KEY_Left, GDK_ALT_MASK | GDK_SHIFT_MASK));
    assert_text(w, "* A\na\n** B\n* C\nc");
    /* Move the subtree down: folds travel with it */
    cursor_at(w, 3, 0);
    key(w, GDK_KEY_Tab, 0);
    assert_hidden(w, "00001");
    cursor_at(w, 0, 0);
    g_assert_true(key(w, GDK_KEY_Down, GDK_ALT_MASK));
    assert_text(w, "* C\nc\n* A\na\n** B");
    assert_hidden(w, "01000");
    cursor_is(w, 2, 0);
    g_assert_false(key(w, GDK_KEY_Down, GDK_ALT_MASK | GDK_SHIFT_MASK));
    g_assert_true(key(w, GDK_KEY_Up, GDK_ALT_MASK));
    assert_text(w, "* A\na\n** B\n* C\nc");
    assert_hidden(w, "00001");
    orgmode_editor_command(&w->tab, "org-show-all");
    /* New headings: M-RET, M-S-RET (TODO), C-RET after the subtree */
    cursor_at(w, 0, 3);
    g_assert_true(key(w, GDK_KEY_Return, GDK_ALT_MASK));
    assert_text(w, "* A\na\n** B\n* \n* C\nc");
    g_assert_true(key(w, GDK_KEY_Return, GDK_ALT_MASK | GDK_SHIFT_MASK));
    assert_text(w, "* A\na\n** B\n* \n* TODO \n* C\nc");
    cursor_at(w, 0, 0);
    g_assert_true(key(w, GDK_KEY_Return, GDK_CONTROL_MASK));
    assert_text(w, "* A\na\n** B\n* \n* \n* TODO \n* C\nc");
    g_assert_true(key(w, GDK_KEY_Return, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    assert_text(w, "* A\na\n** B\n* \n* TODO \n* \n* TODO \n* C\nc");
    world_free(w);

    /* Lists: M-RET new item (checkbox with Shift), indent, move, bullets */
    w = world_new("a.org", EDITOR_MODE_EMACS, "- one\n- two");
    cursor_at(w, 0, 5);
    g_assert_true(orgmode_editor_claims_key(&w->tab, GDK_KEY_Left, GDK_ALT_MASK));
    g_assert_true(key(w, GDK_KEY_Return, GDK_ALT_MASK));
    assert_text(w, "- one\n- \n- two");
    g_assert_true(key(w, GDK_KEY_Return, GDK_ALT_MASK | GDK_SHIFT_MASK));
    assert_text(w, "- one\n- \n- [ ] \n- two");
    cursor_at(w, 3, 2);
    g_assert_true(key(w, GDK_KEY_Up, GDK_ALT_MASK));
    assert_text(w, "- one\n- \n- two\n- [ ] ");
    g_assert_false(key(w, GDK_KEY_Up, GDK_ALT_MASK | GDK_SHIFT_MASK));
    cursor_at(w, 2, 0);
    g_assert_true(key(w, GDK_KEY_Right, GDK_ALT_MASK));
    assert_text(w, "- one\n- \n  - two\n- [ ] ");
    g_assert_true(key(w, GDK_KEY_Right, GDK_SHIFT_MASK));
    assert_text(w, "- one\n- \n  + two\n- [ ] ");
    g_assert_false(key(w, GDK_KEY_Up, GDK_SHIFT_MASK));
    /* A full item: TAB leaves it; an empty item: TAB indents it */
    cursor_at(w, 0, 5);
    g_assert_false(key(w, GDK_KEY_Tab, 0));
    cursor_at(w, 1, 2);
    g_assert_true(key(w, GDK_KEY_Tab, 0));
    assert_text(w, "- one\n  - \n    + two\n- [ ] ");
    /* Ctrl+Space on a checkbox toggles it; elsewhere it is not taken */
    cursor_at(w, 3, 0);
    g_assert_true(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    assert_text(w, "- one\n  - \n    + two\n- [X] ");
    cursor_at(w, 0, 0);
    g_assert_false(key(w, GDK_KEY_space, GDK_CONTROL_MASK));
    /* C-c * makes a heading */
    cc(w, GDK_KEY_asterisk, FALSE);
    assert_text(w, "* one\n  - \n    + two\n- [X] ");
    world_free(w);
    /* M-Left/Right is taken on the next lines of an item */
    w = world_new("a.org", EDITOR_MODE_EMACS, "- one\n  more\n- two");
    cursor_at(w, 2, 5);
    g_assert_false(key(w, GDK_KEY_Tab, 0)); /* a full item that could be indented */
    assert_text(w, "- one\n  more\n- two");
    cursor_at(w, 1, 1);
    g_assert_true(orgmode_editor_claims_key(&w->tab, GDK_KEY_Left, GDK_ALT_MASK));
    world_free(w);
}

static void test_todo_priority_tags(void) {
    if (no_display()) return;
    World* w = world_new("a.org", EDITOR_MODE_ORGMODE, "intro\n* Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    /* Before the first heading */
    cc(w, GDK_KEY_t, FALSE);
    echo_is("Before first heading");
    cursor_at(w, 1, 3);
    g_assert_true(key(w, GDK_KEY_Right, GDK_SHIFT_MASK));
    assert_text(w, "intro\n* TODO Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, GDK_KEY_t, FALSE);
    assert_text(w, "intro\n* DONE Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    g_assert_true(key(w, GDK_KEY_Left, GDK_SHIFT_MASK));
    assert_text(w, "intro\n* TODO Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    /* Priorities: Shift+Up, C-c , letter, C-c , space */
    g_assert_true(key(w, GDK_KEY_Up, GDK_SHIFT_MASK));
    assert_text(w, "intro\n* TODO [#A] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    g_assert_true(key(w, GDK_KEY_Down, GDK_SHIFT_MASK));
    assert_text(w, "intro\n* TODO [#B] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, GDK_KEY_comma, FALSE);
    echo_is("Priority A-C (SPC removes it): ");
    g_assert_true(orgmode_editor_claims_key(&w->tab, GDK_KEY_a, 0));
    g_assert_true(key(w, GDK_KEY_c, 0));
    assert_text(w, "intro\n* TODO [#C] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, GDK_KEY_comma, FALSE);
    g_assert_true(key(w, GDK_KEY_a, 0));
    assert_text(w, "intro\n* TODO [#A] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, GDK_KEY_comma, FALSE);
    g_assert_true(key(w, GDK_KEY_space, 0));
    assert_text(w, "intro\n* TODO Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, GDK_KEY_comma, FALSE);
    g_assert_true(key(w, GDK_KEY_1, 0));
    echo_is("Priority must be a letter (SPC removes it)");
    /* Tags: the prompt with the current ones and the file's */
    g_string_truncate(events, 0);
    cc(w, GDK_KEY_q, FALSE);
    events_are("[prompt 'Tags (a:b or a b): ' '' -][completions 1]");
    answer("work home");
    gchar* t = text_of(w);
    g_assert_true(g_str_has_prefix(t, "intro\n* TODO Task "));
    g_assert_true(g_str_has_suffix(t, " :work:home:\n* Sum [1/2]\n- [ ] a\n- [X] b"));
    g_free(t);
    events_are("");
    label_was(w, "a.org  \xe2\x80\xa2");
    cc(w, GDK_KEY_q, FALSE);
    events_are("[prompt 'Tags (a:b or a b): ' 'work:home' -][completions 1 home work]");
    answer("");
    /* C-c C-c on a heading: tags; on a checkbox: toggled with the cookies */
    cc(w, GDK_KEY_c, TRUE);
    g_assert_nonnull(strstr(events_now(), "[prompt 'Tags"));
    g_string_truncate(events, 0);
    cursor_at(w, 3, 0);
    cc(w, GDK_KEY_c, TRUE);
    assert_text(w, "intro\n* TODO Task\n* Sum [2/2]\n- [X] a\n- [X] b");
    /* C-c C-c sees only an empty cookie ([/] or [%]): a filled one is a heading */
    cursor_at(w, 2, 0);
    g_string_truncate(events, 0);
    cc(w, GDK_KEY_c, TRUE);
    events_are("[prompt 'Tags (a:b or a b): ' '' -][completions 1]"); /* the empty answer removed the tags */
    gtk_text_buffer_set_text(w->tab.buffer, "intro\n* Sum [/]\n- [X] a", -1);
    cursor_at(w, 1, 0);
    cc(w, GDK_KEY_c, TRUE);
    echo_is("Statistics cookies updated");
    assert_text(w, "intro\n* Sum [1/1]\n- [X] a");
    gtk_text_buffer_set_text(w->tab.buffer, "intro\n* Sum [%]\n- [X] a", -1);
    cursor_at(w, 1, 0);
    cc(w, GDK_KEY_c, TRUE);
    assert_text(w, "intro\n* Sum [100%]\n- [X] a");
    cc(w, GDK_KEY_numbersign, FALSE);
    echo_is("Statistics cookies are up to date");
    cursor_at(w, 0, 0);
    cc(w, GDK_KEY_c, TRUE);
    echo_is("C-c C-c can do nothing useful here");
    /* Not Emacs: commands asking a question refuse */
    w->tab.mode = EDITOR_MODE_NOTEPAD;
    w->tab.name = g_strdup("b.org");
    g_assert_true(orgmode_editor_command(&w->tab, "org-set-tags-command"));
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(w->st.np_status_label)), ==,
                    "This Org command asks a question: use the Emacs or Org-mode editor mode");
    /* Not Emacs: C-c is not a prefix */
    g_assert_false(key(w, GDK_KEY_c, GDK_CONTROL_MASK));
    world_free(w);
}

static void test_dates(void) {
    if (no_display()) return;
    World* w = world_new("a.org", EDITOR_MODE_EMACS, "* Task\nAt <2026-11-02 Mon 10:00> ok");
    cursor_at(w, 0, 0);
    cc(w, GDK_KEY_s, FALSE);
    events_are("[prompt 'Scheduled (today, +3, +2w, mon, 2026-11-02 10:00, none): ' '' SCHEDULED]");
    answer("+3");
    assert_text(w, "* Task\nSCHEDULED: <2026-11-07 Sat>\nAt <2026-11-02 Mon 10:00> ok");
    echo_is("SCHEDULED <2026-11-07 Sat>");
    cc(w, GDK_KEY_s, FALSE);
    answer("none");
    assert_text(w, "* Task\nAt <2026-11-02 Mon 10:00> ok");
    echo_is("SCHEDULED removed");
    cc(w, GDK_KEY_d, FALSE);
    answer("nonsense");
    echo_is("Cannot read the date \"nonsense\"");
    /* Timestamps at the cursor: active, inactive, with the time (C-u) */
    cursor_at(w, 0, 6);
    g_string_truncate(events, 0);
    cc(w, GDK_KEY_period, FALSE);
    events_are("[prompt 'Date (today, +3, +2w, mon, 2026-11-02 10:00): ' '' <]");
    answer("today");
    assert_text(w, "* Task<2026-11-04 Wed>\nAt <2026-11-02 Mon 10:00> ok");
    w->st.emacs_universal_arg = TRUE;
    cc(w, GDK_KEY_exclam, FALSE);
    g_assert_nonnull(strstr(events_now(), "'Date and time (now, +3, +2w, mon, 2026-11-02 10:00): ' '' @["));
    answer("today"); /* the cursor is on the new timestamp: replaced */
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2026-11-02 Mon 10:00> ok");
    /* On a timestamp: replaced */
    cursor_at(w, 1, 6);
    cc(w, GDK_KEY_period, FALSE);
    answer("2026-12-25");
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2026-12-25 Fri 10:07> ok");
    w->st.emacs_universal_arg = FALSE;
    /* Shift+arrows on a timestamp: the day, the field under the cursor, minutes by 5 */
    cursor_at(w, 1, 6);
    g_assert_true(key(w, GDK_KEY_Right, GDK_SHIFT_MASK));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2026-12-26 Sat 10:07> ok");
    g_assert_true(key(w, GDK_KEY_Up, GDK_SHIFT_MASK));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2027-12-26 Sun 10:07> ok");
    cursor_at(w, 1, 24);
    g_assert_true(key(w, GDK_KEY_Down, GDK_SHIFT_MASK));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2027-12-26 Sun 10:02> ok");
    /* A selection: Shift+arrows are not taken */
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_line(w->tab.buffer, &a, 1);
    b = a;
    gtk_text_iter_forward_chars(&b, 3);
    gtk_text_buffer_select_range(w->tab.buffer, &a, &b);
    g_assert_false(key(w, GDK_KEY_Right, GDK_SHIFT_MASK));
    /* Clocking */
    cursor_at(w, 0, 0);
    cc(w, GDK_KEY_x, TRUE);
    echo_is("C-c C-x-");
    g_assert_true(key(w, GDK_KEY_i, 0));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\n:LOGBOOK:\nCLOCK: [2026-11-04 Wed 10:07]\n:END:\n"
                   "At <2027-12-26 Sun 10:02> ok");
    cc(w, GDK_KEY_x, TRUE);
    g_assert_true(key(w, GDK_KEY_o, 0));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\n:LOGBOOK:\n"
                   "CLOCK: [2026-11-04 Wed 10:07]--[2026-11-04 Wed 10:07] =>  0:00\n:END:\n"
                   "At <2027-12-26 Sun 10:02> ok");
    cc(w, GDK_KEY_x, TRUE);
    g_assert_true(key(w, GDK_KEY_z, 0));
    echo_is("C-c C-x z is undefined");
    world_free(w);
}

static void test_tables_templates(void) {
    if (no_display()) return;
    World* w = world_new("a.org", EDITOR_MODE_EMACS, "| a | bb |\n|-\n| ccc | d |\n<s");
    cursor_at(w, 0, 2);
    g_assert_true(orgmode_editor_claims_key(&w->tab, GDK_KEY_Right, GDK_ALT_MASK));
    g_assert_true(key(w, GDK_KEY_Tab, 0));
    assert_text(w, "| a   | bb |\n|-----+----|\n| ccc | d  |\n<s");
    cursor_is(w, 0, 8);
    g_assert_true(key(w, GDK_KEY_ISO_Left_Tab, GDK_SHIFT_MASK));
    cursor_is(w, 0, 2);
    g_assert_true(key(w, GDK_KEY_Right, GDK_ALT_MASK));
    assert_text(w, "| bb | a   |\n|----+-----|\n| d  | ccc |\n<s");
    g_assert_true(key(w, GDK_KEY_Right, GDK_ALT_MASK | GDK_SHIFT_MASK));
    g_assert_true(key(w, GDK_KEY_Left, GDK_ALT_MASK | GDK_SHIFT_MASK));
    g_assert_true(key(w, GDK_KEY_Down, GDK_ALT_MASK));
    g_assert_true(key(w, GDK_KEY_Down, GDK_ALT_MASK | GDK_SHIFT_MASK));
    g_assert_true(key(w, GDK_KEY_Up, GDK_ALT_MASK | GDK_SHIFT_MASK));
    cc(w, GDK_KEY_minus, FALSE);
    g_assert_true(key(w, GDK_KEY_Return, 0));
    gchar* t = text_of(w);
    g_assert_true(g_str_has_suffix(t, "\n<s"));
    g_free(t);
    g_assert_true(orgmode_editor_command(&w->tab, "org-table-align"));
    /* Outside a table */
    cursor_at(w, gtk_text_buffer_get_line_count(w->tab.buffer) - 1, 2);
    g_assert_true(orgmode_editor_command(&w->tab, "org-table-align"));
    echo_is("Not in a table");
    g_assert_false(key(w, GDK_KEY_Return, 0));
    /* RET in a table in Vim's normal mode: not taken */
    w->tab.mode = EDITOR_MODE_VIM;
    set_inserting(w, FALSE);
    cursor_at(w, 0, 2);
    g_assert_false(key(w, GDK_KEY_Return, 0));
    cursor_at(w, gtk_text_buffer_get_line_count(w->tab.buffer) - 1, 2);
    /* The template: TAB expands it (not in Vim's normal mode) */
    w->tab.mode = EDITOR_MODE_VIM;
    set_inserting(w, FALSE);
    g_assert_false(key(w, GDK_KEY_Tab, 0));
    set_inserting(w, TRUE);
    g_assert_true(key(w, GDK_KEY_Tab, 0));
    t = text_of(w);
    g_assert_true(g_str_has_suffix(t, "\n#+begin_src \n\n#+end_src"));
    g_free(t);
    world_free(w);
}

static void test_links_navigation(void) {
    if (no_display()) return;
    gchar* dir = g_dir_make_tmp("editor-org-XXXXXX", NULL);
    gchar* other = g_build_filename(dir, "other.org", NULL);
    gchar* pic = g_build_filename(dir, "pic.png", NULL);
    gchar* sub = g_build_filename(dir, "sub", NULL);
    g_file_set_contents(other, "* x\n", -1, NULL);
    g_file_set_contents(pic, "\x89PNG\r\n\x1a\n\0\0\0\rIHDR", 16, NULL);
    g_mkdir(sub, 0700);
    World* w = world_new("a.org", EDITOR_MODE_ORGMODE,
                         "* Top\n[[https://e.org][site]] [[*Sub]] [[file:other.org::x]] [[pic.png]] [[file:sub]] "
                         "[[./gone.txt]] [[*None]] [[*Top]]\n** Sub\n*** Deep\n** Sub2\nend");
    w->tab.path = g_build_filename(dir, "a.org", NULL);
    static const struct {
        gint col;
        const gchar* events;
        const gchar* echo;
    } LINKS[] = {
        {3, "[launch https://e.org]", "https://e.org"},
        {24, "", NULL},
        {33, "[open other.org other.org]", NULL},
        {55, "[launch pic.png]", NULL},
        {68, "[launch sub]", NULL},
        {81, "", "No match for link \"./gone.txt\""},
        {98, "", "No match for link \"*None\""},
        {-1, "", "No link under the cursor"},
    };
    for (guint i = 0; i < G_N_ELEMENTS(LINKS); i++) {
        if (LINKS[i].col < 0) cursor_at(w, 5, 1);
        else cursor_at(w, 1, LINKS[i].col);
        echo_clear();
        cc(w, GDK_KEY_o, FALSE);
        events_are(LINKS[i].events);
        if (LINKS[i].echo != NULL) echo_is(LINKS[i].echo);
    }
    cursor_at(w, 1, 110);
    cc(w, GDK_KEY_o, FALSE);
    cursor_is(w, 0, 0); /* to the first line */
    cursor_at(w, 1, 24);
    cc(w, GDK_KEY_o, FALSE);
    cursor_is(w, 2, 0); /* the internal link */
    /* Navigation */
    cc(w, GDK_KEY_n, FALSE);
    cursor_is(w, 3, 0);
    cc(w, GDK_KEY_u, FALSE);
    cursor_is(w, 2, 0);
    cc(w, GDK_KEY_f, FALSE);
    cursor_is(w, 4, 0);
    cc(w, GDK_KEY_b, FALSE);
    cursor_is(w, 2, 0);
    cc(w, GDK_KEY_p, FALSE);
    cursor_is(w, 0, 0);
    cc(w, GDK_KEY_p, FALSE);
    echo_is("No more headings");
    cc(w, GDK_KEY_u, FALSE);
    echo_is("Already at top level of the outline");
    /* Insert a link: target, then its description */
    cursor_at(w, 5, 3);
    cc(w, GDK_KEY_l, FALSE);
    events_are("[prompt 'Link (URL, file:path, *Heading): ' '' -][completions 0 *Top *Sub *Deep *Sub2]");
    answer("  ");
    echo_is("No link inserted");
    cc(w, GDK_KEY_l, FALSE);
    answer(" https://x.org ");
    g_string_truncate(events, 0);
    answer("X");
    gchar* t = text_of(w);
    g_assert_true(g_str_has_suffix(t, "\nend[[https://x.org][X]]"));
    g_free(t);
    world_free(w);
    gchar* argv[] = {"rm", "-rf", dir, NULL};
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(dir);
    g_free(other);
    g_free(pic);
    g_free(sub);
}

static void test_sparse_prefixes(void) {
    if (no_display()) return;
    World* w = world_new("a.org", EDITOR_MODE_ORGMODE, "head\n* TODO A\nx\n* DONE B\n* C\nfoo\n** TODO D\n");
    cc(w, GDK_KEY_slash, FALSE);
    echo_is("Sparse tree: [t]odo entries, [/] regexp");
    g_assert_true(key(w, GDK_KEY_t, 0));
    echo_is("2 TODO entries found");
    assert_hidden(w, "00110100");
    cc(w, GDK_KEY_slash, FALSE);
    g_assert_true(key(w, GDK_KEY_r, 0));
    events_are("[prompt 'Regexp: ' '' -]");
    answer("FOO");
    echo_is("1 match found");
    assert_hidden(w, "01110010");
    g_assert_true(orgmode_editor_command(&w->tab, "org-occur"));
    answer("[");
    g_assert_cmpstr(echo_now(), !=, "");
    g_assert_true(orgmode_editor_command(&w->tab, "org-sparse-tree"));
    answer("TODO|DONE");
    echo_is("3 matches found");
    echo_clear();
    g_assert_true(orgmode_editor_command(&w->tab, "org-sparse-tree"));
    answer("");
    g_assert_cmpstr(echo_now(), ==, "");
    cc(w, GDK_KEY_slash, FALSE);
    g_assert_true(key(w, GDK_KEY_x, 0));
    echo_is("C-c / x is undefined");
    /* C-g and Escape quit a prefix; unknown second keys */
    cc(w, GDK_KEY_g, TRUE);
    echo_is("Quit");
    g_assert_true(key(w, GDK_KEY_c, GDK_CONTROL_MASK));
    g_assert_true(key(w, GDK_KEY_Escape, 0));
    echo_is("Quit");
    cc(w, GDK_KEY_c, FALSE);
    echo_is("C-c c is undefined");
    cc(w, GDK_KEY_z, TRUE);
    echo_is("C-c C-z is undefined");
    g_assert_false(orgmode_editor_claims_key(&w->tab, GDK_KEY_a, 0));
    /* Modifier keys and an Emacs prefix are left alone */
    g_assert_true(key(w, GDK_KEY_c, GDK_CONTROL_MASK));
    g_assert_false(key(w, GDK_KEY_Shift_L, GDK_SHIFT_MASK));
    g_assert_false(key(w, GDK_KEY_ISO_Level3_Shift, 0));
    g_assert_false(key(w, GDK_KEY_Num_Lock, 0));
    g_assert_true(key(w, GDK_KEY_t, 0)); /* the prefix stayed */
    w->st.emacs_prefix = EMACS_PREFIX_CTRL_X;
    g_assert_false(key(w, GDK_KEY_c, GDK_CONTROL_MASK));
    w->st.emacs_prefix = EMACS_PREFIX_NONE;
    /* C-c C-c on #+ lines */
    gtk_text_buffer_set_text(w->tab.buffer, "#+TITLE: x", -1);
    cc(w, GDK_KEY_c, TRUE);
    echo_is("Local setup has been refreshed");
    world_free(w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    events = g_string_new(NULL);
    editor_set_open_hook(on_open);
    g_test_add_func("/editor_org/is_org", test_is_org);
    g_test_add_func("/editor_org/folding", test_folding);
    g_test_add_func("/editor_org/structure", test_structure);
    g_test_add_func("/editor_org/todo_priority_tags", test_todo_priority_tags);
    g_test_add_func("/editor_org/dates", test_dates);
    g_test_add_func("/editor_org/tables_templates", test_tables_templates);
    g_test_add_func("/editor_org/links_navigation", test_links_navigation);
    g_test_add_func("/editor_org/sparse_prefixes", test_sparse_prefixes);
    return g_test_run();
}

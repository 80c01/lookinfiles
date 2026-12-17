/* Unit tests of editor_latex (rust/lookin/src/editor/editor_latex.rs): the
 * LaTeX files taken (.tex, .TEX, .sty..., not .bib / .BIB, not other
 * files); commands wrapped around the selection or empty (Notepad Ctrl+B /
 * I, Emacs C-c C-f C-b / i / e / t); environments inserted (empty with the
 * line broken around them, around selected lines, indented) from Vim :Env,
 * the Emacs prompts and the Notepad dialogs (Ctrl+K Ctrl+E / W), with the
 * last names offered again; Enter after an open \begin; Emacs C-c ] and
 * the other C-c keys (C-g, @, misses), C-M-a / C-M-e; Notepad
 * Ctrl+Shift+\ and editor_latex_match_pair(); keys left alone (prefixes,
 * minibuffer, modifiers, Vim outside Insert mode); the linked names of a
 * \begin and its \end (renamed while typing, the link ended by an edit
 * elsewhere or a broken name, one undo step for both, undo and redo not
 * renaming again, Vim's own undo, two views). The messages are the texts
 * the real editor_mode_message() puts in the mode's message label
 * (gtk_label_set_text wrapped to log them; not the Notepad chord's
 * "Ctrl+K" and its clearing); the Emacs minibuffer is real;
 * Vim's Insert mode is the engine's. Needs a display (GTK): skipped without
 * one. */
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "vim/vim_engine.h"
#include "widgets/dialog.h"
#include "display_test.h"
#include <string.h>

static GString* events;

/* The modes' message labels (Notepad's status, Emacs' echo, Vim's command
 * line) are marked: each text put there is logged */
void __real_gtk_label_set_text(GtkLabel* label, const gchar* text);
void __wrap_gtk_label_set_text(GtkLabel* label, const gchar* text);
void __wrap_gtk_label_set_text(GtkLabel* label, const gchar* text) {
    __real_gtk_label_set_text(label, text);
    /* (not Notepad's chord: its "Ctrl+K" shown, then cleared) */
    if (g_object_get_data(G_OBJECT(label), "test-message") == NULL) return;
    if (g_object_get_data(G_OBJECT(label), "test-chord") != NULL && (*text == '\0' || g_str_has_prefix(text, "Ctrl+K")))
        return;
    g_string_append_printf(events, "[%s]", text);
}

/* ------------------------------------------------------------------------- */

typedef struct {
    AppData* app;
    GtkTextBuffer* buffer;
    EditorTab tab;
    EditorModeState st;
    GtkWidget* win;
    GtkWidget* main_win;
    VimEngine* vim;
} World;
static World* cur;

static void wait_ms(guint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

/* text: '|' marks the cursor, a second '|' the selection's other end */
static void set_text(GtkTextBuffer* b, const gchar* text) {
    GString* t = g_string_new(NULL);
    gint marks[2] = {-1, -1}, n = 0;
    for (const gchar* p = text; *p != '\0'; p++) {
        if (*p == '|' && n < 2) {
            marks[n++] = (gint)g_utf8_strlen(t->str, -1);
        } else {
            g_string_append_c(t, *p);
        }
    }
    gtk_text_buffer_set_text(b, t->str, -1);
    GtkTextIter a, c;
    gtk_text_buffer_get_iter_at_offset(b, &a, marks[0] < 0 ? 0 : marks[0]);
    gtk_text_buffer_get_iter_at_offset(b, &c, marks[1] < 0 ? (marks[0] < 0 ? 0 : marks[0]) : marks[1]);
    gtk_text_buffer_select_range(b, &c, &a);
    g_string_free(t, TRUE);
}

/* The text with '|' at the cursor (and at the selection bound when there is one) */
static gchar* get_text(GtkTextBuffer* b) {
    GtkTextIter s, e, c, sb;
    gtk_text_buffer_get_bounds(b, &s, &e);
    gtk_text_buffer_get_iter_at_mark(b, &c, gtk_text_buffer_get_insert(b));
    gtk_text_buffer_get_iter_at_mark(b, &sb, gtk_text_buffer_get_selection_bound(b));
    gchar* text = gtk_text_buffer_get_slice(b, &s, &e, TRUE);
    GString* out = g_string_new(text);
    gint co = gtk_text_iter_get_offset(&c), so = gtk_text_iter_get_offset(&sb);
    gint hi = MAX(co, so), lo = MIN(co, so);
    g_string_insert_c(out, g_utf8_offset_to_pointer(out->str, hi) - out->str, '|');
    if (hi != lo) g_string_insert_c(out, g_utf8_offset_to_pointer(out->str, lo) - out->str, '|');
    g_free(text);
    return g_string_free(out, FALSE);
}

#define assert_text(w, expected)                                                                               \
    do {                                                                                                       \
        gchar* got_ = get_text((w)->buffer);                                                                   \
        g_assert_cmpstr(got_, ==, expected);                                                                   \
        g_free(got_);                                                                                          \
    } while (0)

/* The text alone */
#define assert_plain(w, expected)                                                                              \
    do {                                                                                                       \
        GtkTextIter s_, e_;                                                                                    \
        gtk_text_buffer_get_bounds((w)->buffer, &s_, &e_);                                                     \
        gchar* got_ = gtk_text_buffer_get_slice((w)->buffer, &s_, &e_, TRUE);                                  \
        g_assert_cmpstr(got_, ==, expected);                                                                   \
        g_free(got_);                                                                                          \
    } while (0)

static const VimHost HOST = {0};

static World* world_new(const gchar* text, const gchar* path, EditorMode mode) {
    World* w = g_new0(World, 1);
    w->app = g_new0(AppData, 1);
    w->main_win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->main_win), 500, 300);
    gtk_window_set_child(GTK_WINDOW(w->main_win), app_dialog_window_overlay_new(gtk_label_new("main")));
    gtk_window_present(GTK_WINDOW(w->main_win));
    w->app->window = GTK_WINDOW(w->main_win);
    w->buffer = gtk_text_buffer_new(NULL);
    w->vim = vim_engine_new(w->buffer, &HOST, NULL);
    EditorTab* t = &w->tab;
    t->app = w->app;
    t->path = path != NULL ? g_strdup(path) : NULL;
    t->buffer = w->buffer;
    t->mode = mode;
    t->mode_state = &w->st;
    w->st.tab = t;
    w->st.vim = w->vim;
    w->st.np_status_label = g_object_ref_sink(gtk_label_new("Ctrl+K"));
    t->view = gtk_text_view_new_with_buffer(w->buffer);
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), t->view);
    gtk_widget_set_size_request(sw, 360, 200);
    w->win = display_test_window(sw);
    emacs_build_ui(t, &w->st);
    g_object_ref_sink(w->st.emacs_box);
    w->st.vim_cl_echo = g_object_ref_sink(gtk_label_new(NULL));
    g_object_set_data(G_OBJECT(w->st.np_status_label), "test-message", GINT_TO_POINTER(1));
    g_object_set_data(G_OBJECT(w->st.np_status_label), "test-chord", GINT_TO_POINTER(1));
    g_object_set_data(G_OBJECT(w->st.emacs_mb_echo), "test-message", GINT_TO_POINTER(1));
    g_object_set_data(G_OBJECT(w->st.vim_cl_echo), "test-message", GINT_TO_POINTER(1));
    cur = w;
    editor_latex_attach(t);
    set_text(w->buffer, text);
    g_string_truncate(events, 0);
    return w;
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    gtk_window_destroy(GTK_WINDOW(w->main_win));
    vim_engine_free(w->vim);
    g_object_unref(w->st.np_status_label);
    g_object_unref(w->st.vim_cl_echo);
    g_free(w->tab.path);
    g_object_unref(w->buffer);
    g_free(w->app);
    g_object_unref(w->st.emacs_box);
    g_free(w->st.emacs_prompt_data);
    if (w->st.emacs_completions != NULL) g_ptr_array_unref(w->st.emacs_completions);
    g_free(w);
    cur = NULL;
    wait_ms(10);
}

static gboolean key(World* w, guint keyval, GdkModifierType state) {
    return editor_latex_handle_key(&w->tab, keyval, state);
}

/* The prompt opened since the last look, as an event: emacs_prompt() sets
 * the prompt label, emptied here once seen */
static void flush_prompt(void) {
    if (cur == NULL) return;
    EditorModeState* st = &cur->st;
    GtkLabel* l = GTK_LABEL(st->emacs_mb_prompt);
    if (st->emacs_mini_mode != EMACS_MINI_CALLBACK || *gtk_label_get_text(l) == '\0') return;
    g_string_append_printf(events, "[prompt %s|%s]", gtk_label_get_text(l),
                           gtk_editable_get_text(GTK_EDITABLE(st->emacs_mb_entry)));
    gtk_label_set_text(l, "");
}

/* The answer typed in the minibuffer (RET); NULL goes to the callback as is */
static void answer_prompt(const gchar* text) {
    flush_prompt();
    EditorModeState* st = &cur->st;
    g_assert_cmpint(st->emacs_mini_mode, ==, EMACS_MINI_CALLBACK);
    g_assert_nonnull(st->emacs_prompt_cb);
    if (text == NULL) {
        EmacsPromptFunc cb = st->emacs_prompt_cb;
        gchar* data = st->emacs_prompt_data;
        st->emacs_prompt_cb = NULL;
        st->emacs_prompt_data = NULL;
        emacs_close_minibuffer(&cur->tab);
        cb(&cur->tab, NULL, data);
        g_free(data);
        return;
    }
    gtk_editable_set_text(GTK_EDITABLE(st->emacs_mb_entry), text);
    g_signal_emit_by_name(st->emacs_mb_entry, "activate");
    g_assert_cmpint(st->emacs_mini_mode, !=, EMACS_MINI_CALLBACK);
}

static void events_are(const gchar* expected) {
    flush_prompt();
    g_assert_cmpstr(events->str, ==, expected);
    g_string_truncate(events, 0);
}

#define CTL GDK_CONTROL_MASK
#define ALT GDK_ALT_MASK
#define SHF GDK_SHIFT_MASK

/* ------------------------------------------------------------------------- */

static void test_files(void) {
    if (no_display()) return;
    static const struct {
        const gchar* path;
        gboolean latex;
    } FILES[] = {{"/p/a.tex", TRUE},  {"/p/a.TEX", TRUE},  {"/p/a.sty", TRUE},     {"/p/a.cls", TRUE},
                 {"/p/a.ltx", TRUE},  {"/p/a.bib", FALSE}, {"/p/A.BIB", FALSE},    {"/p/a.Bib", FALSE},
                 {"/p/a.txt", FALSE}, {"/p/a.c", FALSE},   {NULL, FALSE}};
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        World* w = world_new("x|", FILES[i].path, EDITOR_MODE_NOTEPAD);
        g_assert_cmpint(key(w, GDK_KEY_b, CTL), ==, FILES[i].latex);
        assert_text(w, FILES[i].latex ? "x\\textbf{|}" : "x|");
        gtk_text_buffer_set_text(w->buffer, "\\begin{a}\\end{a}", -1);
        GtkTextIter it;
        gtk_text_buffer_get_start_iter(w->buffer, &it);
        g_assert_cmpint(editor_latex_match_pair(&w->tab, &it), ==, FILES[i].latex);
        g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, FILES[i].latex ? 9 : 0);
        gchar* error = NULL;
        g_assert_cmpint(editor_latex_env_command(&w->tab, "x", &error), ==, FILES[i].latex);
        g_assert_cmpstr(error, ==, FILES[i].latex ? NULL : ":Env works in LaTeX files only");
        g_free(error);
        world_free(w);
    }
    g_assert_false(editor_latex_handle_key(NULL, GDK_KEY_b, CTL));
    g_assert_false(editor_latex_match_pair(NULL, NULL));
    g_assert_false(editor_latex_env_command(NULL, "x", NULL));
    editor_latex_attach(NULL);
    /* No mode state, no buffer: nothing */
    World* w = world_new("x|", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    w->tab.mode_state = NULL;
    g_assert_false(key(w, GDK_KEY_b, CTL));
    w->tab.mode_state = &w->st;
    w->tab.buffer = NULL;
    g_assert_false(key(w, GDK_KEY_b, CTL));
    w->tab.buffer = w->buffer;
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(w->buffer, &it);
    g_assert_false(editor_latex_match_pair(&w->tab, NULL));
    assert_text(w, "x|");
    /* Org-mode: nothing */
    w->tab.mode = EDITOR_MODE_ORGMODE;
    g_assert_false(key(w, GDK_KEY_b, CTL));
    g_assert_false(key(w, GDK_KEY_Return, 0));
    world_free(w);
}

static void test_commands(void) {
    if (no_display()) return;
    World* w = world_new("a |bold| c", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    g_assert_true(key(w, GDK_KEY_B, CTL)); /* Caps Lock */
    assert_text(w, "a \\textbf{bold}| c");
    /* One undo step */
    gtk_text_buffer_undo(w->buffer);
    gchar* t = get_text(w->buffer);
    g_assert_null(strstr(t, "textbf"));
    g_assert_nonnull(strstr(t, "bold"));
    g_free(t);
    set_text(w->buffer, "x|");
    g_assert_true(key(w, GDK_KEY_i, CTL));
    assert_text(w, "x\\textit{|}");
    /* Not with Shift or Alt */
    g_assert_false(key(w, GDK_KEY_b, CTL | SHF));
    g_assert_false(key(w, GDK_KEY_i, CTL | ALT));
    g_assert_false(key(w, GDK_KEY_b, 0));
    /* Modifiers alone */
    static const guint MODS[] = {GDK_KEY_Control_L, GDK_KEY_Control_R, GDK_KEY_Shift_L,         GDK_KEY_Shift_R,
                                 GDK_KEY_Alt_L,     GDK_KEY_Alt_R,     GDK_KEY_Meta_L,          GDK_KEY_Meta_R,
                                 GDK_KEY_Super_L,   GDK_KEY_Super_R,   GDK_KEY_ISO_Level3_Shift, GDK_KEY_Caps_Lock};
    w->st.np_chord_k = TRUE;
    for (guint i = 0; i < G_N_ELEMENTS(MODS); i++) g_assert_false(key(w, MODS[i], CTL));
    g_assert_true(w->st.np_chord_k);
    w->st.np_chord_k = FALSE;
    world_free(w);
}

static void test_env_command(void) {
    if (no_display()) return;
    World* w = world_new("|", "/p/a.tex", EDITOR_MODE_VIM);
    gchar* error = NULL;
    /* Empty line: no break around */
    g_assert_true(editor_latex_env_command(&w->tab, " figure ", &error));
    g_assert_null(error);
    assert_text(w, "\\begin{figure}\n    |\n\\end{figure}");
    /* Inside a line: broken before and after, its indentation kept */
    set_text(w->buffer, "  ab|cd");
    g_assert_true(editor_latex_env_command(&w->tab, "align*", NULL));
    assert_text(w, "  ab\n  \\begin{align*}\n      |\n  \\end{align*}\n  cd");
    /* Blank before only, and after only */
    set_text(w->buffer, "\t|cd");
    g_assert_true(editor_latex_env_command(&w->tab, "", NULL)); /* the last one */
    assert_text(w, "\t\\begin{align*}\n\t    |\n\t\\end{align*}\n\tcd");
    set_text(w->buffer, "ab|  ");
    g_assert_true(editor_latex_env_command(&w->tab, "x", NULL));
    assert_text(w, "ab\n\\begin{x}\n    |\n\\end{x}  ");
    /* Selected lines (ending at a line start): indented, blank lines not; the
     * cursor at the end of the \begin line */
    set_text(w->buffer, "  o|ne\n\ntwo\n|three");
    g_assert_true(editor_latex_env_command(&w->tab, "quote", NULL));
    assert_text(w, "  \\begin{quote}|\n      one\n\n    two\n  \\end{quote}\nthree");
    /* A selection inside one line: the whole line */
    set_text(w->buffer, "a|b|c\nd");
    g_assert_true(editor_latex_env_command(&w->tab, "q", NULL));
    assert_text(w, "\\begin{q}|\n    abc\n\\end{q}\nd");
    /* Invalid names */
    set_text(w->buffer, "x|");
    g_assert_false(editor_latex_env_command(&w->tab, "bad name", &error));
    g_assert_cmpstr(error, ==, "E474: Invalid argument");
    g_clear_pointer(&error, g_free);
    g_assert_false(editor_latex_env_command(&w->tab, "\\emph", NULL)); /* no backslash for environments */
    events_are("[Not an environment name][Not an environment name]");
    assert_text(w, "x|");
    /* NULL: the last name */
    set_text(w->buffer, "|");
    g_assert_true(editor_latex_env_command(&w->tab, NULL, NULL));
    assert_text(w, "\\begin{q}\n    |\n\\end{q}");
    /* One undo step */
    gtk_text_buffer_undo(w->buffer);
    assert_text(w, "|");
    world_free(w);
}

static void test_enter(void) {
    if (no_display()) return;
    World* w = world_new("  \\begin{itemize}|", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    g_assert_true(key(w, GDK_KEY_Return, 0));
    assert_text(w, "  \\begin{itemize}\n      |\n  \\end{itemize}");
    /* Tabs indent with a tab */
    set_text(w->buffer, "\t\\begin{a}|");
    g_assert_true(key(w, GDK_KEY_KP_Enter, 0));
    assert_text(w, "\t\\begin{a}\n\t\t|\n\t\\end{a}");
    /* Closed already, a selection, modifiers: not */
    set_text(w->buffer, "\\begin{a}|\n\\end{a}");
    g_assert_false(key(w, GDK_KEY_Return, 0));
    set_text(w->buffer, "\\begin{a}|x|");
    g_assert_false(key(w, GDK_KEY_Return, 0));
    set_text(w->buffer, "|\\begin{a}|"); /* the cursor after the \begin, a selection */
    g_assert_false(key(w, GDK_KEY_Return, 0));
    set_text(w->buffer, "\\begin{a}|");
    g_assert_false(key(w, GDK_KEY_Return, SHF));
    g_assert_false(key(w, GDK_KEY_Return, CTL));
    g_assert_false(key(w, GDK_KEY_Return, ALT));
    assert_text(w, "\\begin{a}|");
    /* Emacs */
    w->tab.mode = EDITOR_MODE_EMACS;
    g_assert_true(key(w, GDK_KEY_Return, 0));
    assert_text(w, "\\begin{a}\n    |\n\\end{a}");
    /* Vim: in Insert mode only */
    w->tab.mode = EDITOR_MODE_VIM;
    set_text(w->buffer, "\\begin{a}|");
    g_assert_false(key(w, GDK_KEY_Return, 0));
    vim_engine_feed(w->vim, 'A'); /* Insert mode, at the line end */
    g_assert_false(key(w, GDK_KEY_Return, SHF));
    g_assert_false(key(w, GDK_KEY_b, CTL));
    g_assert_true(key(w, GDK_KEY_Return, 0));
    assert_text(w, "\\begin{a}\n    |\n\\end{a}");
    vim_engine_reset(w->vim); /* Insert mode left: its change closed */
    gtk_text_buffer_undo(w->buffer);
    assert_text(w, "\\begin{a}|");
    world_free(w);
}

static void test_emacs(void) {
    if (no_display()) return;
    World* w = world_new("  \\begin{a}\n  x\n    |", "/p/a.tex", EDITOR_MODE_EMACS);
    /* C-c ]: on a blank line, the indentation replaced */
    g_assert_true(key(w, GDK_KEY_c, CTL));
    events_are("[C-c-]");
    g_assert_true(key(w, GDK_KEY_bracketright, 0));
    assert_text(w, "  \\begin{a}\n  x\n  \\end{a}|");
    /* After text: a new line */
    set_text(w->buffer, "\\begin{b}\nx|");
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_bracketright, 0);
    assert_text(w, "\\begin{b}\nx\n\\end{b}|");
    /* Nothing open */
    key(w, GDK_KEY_c, CTL);
    g_string_truncate(events, 0);
    key(w, GDK_KEY_bracketright, 0);
    events_are("[No open environment here]");
    /* With a modifier: not C-c ] */
    key(w, GDK_KEY_c, CTL);
    g_string_truncate(events, 0);
    g_assert_true(key(w, GDK_KEY_bracketright, CTL));
    events_are("[C-c: this key is not a LaTeX command]");
    key(w, GDK_KEY_c, CTL);
    g_assert_true(key(w, GDK_KEY_bracketright, ALT));
    /* The prefix is spent: ] alone is not taken */
    g_assert_false(key(w, GDK_KEY_bracketright, 0));
    g_string_truncate(events, 0);
    /* C-c C-g, C-c x, C-c g */
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_g, CTL);
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_g, 0);
    events_are("[C-c-][Quit][C-c-][C-c: this key is not a LaTeX command]");
    /* C-c @: the fold prefix; with Ctrl or Alt not */
    key(w, GDK_KEY_c, CTL);
    g_assert_true(key(w, GDK_KEY_at, 0));
    g_assert_cmpint(GPOINTER_TO_INT(g_object_get_data(G_OBJECT(w->tab.view), "editor-fold-prefix")), !=, 0);
    g_object_set_data(G_OBJECT(w->tab.view), "editor-fold-prefix", NULL);
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_at, CTL);
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_at, ALT);
    g_assert_cmpint(GPOINTER_TO_INT(g_object_get_data(G_OBJECT(w->tab.view), "editor-fold-prefix")), ==, 0);
    g_string_truncate(events, 0);
    /* C-c C-f: fonts */
    static const struct {
        guint key;
        const gchar* name;
    } FONTS[] = {{GDK_KEY_b, "textbf"}, {GDK_KEY_i, "textit"}, {GDK_KEY_e, "emph"}, {GDK_KEY_T, "texttt"}};
    for (guint i = 0; i < G_N_ELEMENTS(FONTS); i++) {
        set_text(w->buffer, "|");
        key(w, GDK_KEY_c, CTL);
        g_assert_true(key(w, GDK_KEY_f, CTL));
        g_assert_true(key(w, FONTS[i].key, CTL));
        gchar* expected = g_strdup_printf("\\%s{|}", FONTS[i].name);
        assert_text(w, expected);
        g_free(expected);
    }
    events_are("[C-c-][C-c C-f-][C-c-][C-c C-f-][C-c-][C-c C-f-][C-c-][C-c C-f-]");
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_f, CTL);
    g_assert_true(key(w, GDK_KEY_g, CTL));
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_f, CTL);
    g_assert_true(key(w, GDK_KEY_b, 0));
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_f, CTL);
    g_assert_true(key(w, GDK_KEY_g, 0));
    events_are("[C-c-][C-c C-f-][Quit][C-c-][C-c C-f-][C-c C-f: C-b, C-i, C-e or C-t][C-c-][C-c C-f-]"
               "[C-c C-f: C-b, C-i, C-e or C-t]");
    assert_text(w, "\\texttt{|}");
    /* C-M-c is not C-c; another prefix or the minibuffer: nothing */
    g_assert_false(key(w, GDK_KEY_c, CTL | ALT));
    w->st.emacs_prefix = EMACS_PREFIX_CTRL_X;
    g_assert_false(key(w, GDK_KEY_c, CTL));
    w->st.emacs_prefix = EMACS_PREFIX_NONE;
    key(w, GDK_KEY_c, CTL);
    w->st.emacs_mini_mode = EMACS_MINI_CALLBACK;
    g_assert_false(key(w, GDK_KEY_bracketright, 0));
    w->st.emacs_mini_mode = EMACS_MINI_NONE;
    static const guint MODS[] = {GDK_KEY_Control_L, GDK_KEY_Control_R, GDK_KEY_Shift_L,         GDK_KEY_Shift_R,
                                 GDK_KEY_Alt_L,     GDK_KEY_Alt_R,     GDK_KEY_Meta_L,          GDK_KEY_Meta_R,
                                 GDK_KEY_Super_L,   GDK_KEY_Super_R,   GDK_KEY_ISO_Level3_Shift, GDK_KEY_Caps_Lock};
    for (guint i = 0; i < G_N_ELEMENTS(MODS); i++) g_assert_false(key(w, MODS[i], 0)); /* modifiers alone */
    /* the prefix is still there */
    set_text(w->buffer, "\\begin{z}\n|");
    g_assert_true(key(w, GDK_KEY_bracketright, 0));
    assert_text(w, "\\begin{z}\n\\end{z}|");
    events_are("[C-c-]");
    world_free(w);
}

/* The names offered are the last ones (of every tab): itemize and emph again */
static void prime(World* w) {
    g_assert_true(editor_latex_env_command(&w->tab, "itemize", NULL));
    EditorMode mode = w->tab.mode;
    w->tab.mode = EDITOR_MODE_EMACS;
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_m, CTL);
    answer_prompt("emph");
    w->tab.mode = mode;
    set_text(w->buffer, "|");
    g_string_truncate(events, 0);
}

static void test_emacs_prompts(void) {
    if (no_display()) return;
    World* w = world_new("|", "/p/a.tex", EDITOR_MODE_EMACS);
    prime(w);
    key(w, GDK_KEY_c, CTL);
    g_assert_true(key(w, GDK_KEY_e, CTL));
    events_are("[C-c-][prompt Environment type (default itemize): |]");
    answer_prompt("");
    assert_text(w, "\\begin{itemize}\n    |\n\\end{itemize}");
    set_text(w->buffer, "|");
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_E, CTL);
    events_are("[C-c-][prompt Environment type (default itemize): |]");
    answer_prompt("center");
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_e, CTL);
    events_are("[C-c-][prompt Environment type (default center): |]");
    answer_prompt("\\bad");
    events_are("[Not an environment name]");
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_e, CTL);
    events_are("[C-c-][prompt Environment type (default center): |]");
    answer_prompt(NULL);
    set_text(w->buffer, "x|");
    key(w, GDK_KEY_c, CTL);
    g_assert_true(key(w, GDK_KEY_m, CTL));
    events_are("[C-c-][prompt Macro (default emph): |]");
    answer_prompt("  \\underline ");
    assert_text(w, "x\\underline{|}");
    set_text(w->buffer, "x|");
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_m, CTL);
    events_are("[C-c-][prompt Macro (default underline): |]");
    answer_prompt("\\");
    assert_text(w, "x\\underline{|}");
    key(w, GDK_KEY_c, CTL);
    key(w, GDK_KEY_m, CTL);
    answer_prompt("x y");
    events_are("[C-c-][prompt Macro (default underline): |][Not a command name]");
    /* :Env took the environment's default too */
    set_text(w->buffer, "|");
    g_assert_true(editor_latex_env_command(&w->tab, "", NULL));
    assert_text(w, "\\begin{center}\n    |\n\\end{center}");
    world_free(w);
}

/* The dialog answered from the loop */
static const gchar* dialog_typed;
static gint dialog_answer; /* 0 OK, 1 Cancel, 2 Enter in the entry, 3 Escape */
static gchar* dialog_seen;

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static void labels(GtkWidget* w, GString* s) {
    if (GTK_IS_LABEL(w) && gtk_widget_get_visible(w)) g_string_append_printf(s, "[%s]", gtk_label_get_label(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) labels(c, s);
}

static gboolean drive(gpointer data) {
    World* w = data;
    GtkWidget* overlay = gtk_window_get_child(GTK_WINDOW(w->main_win));
    GtkWidget* dialog = find_type(overlay, APP_TYPE_DIALOG);
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    GtkWidget* entry = find_type(dialog, GTK_TYPE_ENTRY);
    GString* s = g_string_new(NULL);
    labels(dialog, s);
    g_string_append_printf(s, " entry %s", gtk_editable_get_text(GTK_EDITABLE(entry)));
    dialog_seen = g_string_free(s, FALSE);
    if (dialog_typed != NULL) gtk_editable_set_text(GTK_EDITABLE(entry), dialog_typed);
    if (dialog_answer == 0) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
    if (dialog_answer == 1) app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    if (dialog_answer == 2) g_signal_emit_by_name(find_type(entry, GTK_TYPE_TEXT), "activate"); /* Enter */
    if (dialog_answer == 3) app_dialog_dismiss_top(GTK_WINDOW(w->main_win));
    return G_SOURCE_REMOVE;
}

static gboolean chord(World* w, guint keyval, GdkModifierType state, const gchar* typed, gint answer) {
    w->st.np_chord_k = TRUE;
    gtk_label_set_text(GTK_LABEL(w->st.np_status_label), "Ctrl+K");
    dialog_typed = typed;
    dialog_answer = answer;
    g_clear_pointer(&dialog_seen, g_free);
    guint id = g_timeout_add(5, drive, w);
    gboolean handled = key(w, keyval, state);
    if (dialog_seen == NULL) g_source_remove(id);
    return handled;
}

static void test_notepad_dialogs(void) {
    if (no_display()) return;
    World* w = world_new("|", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    prime(w);
    g_assert_true(chord(w, GDK_KEY_e, CTL, NULL, 0));
    g_assert_false(w->st.np_chord_k);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w->st.np_status_label)), ==, "");
    g_assert_cmpstr(dialog_seen, ==,
                    "[Insert Environment][Environment name (itemize, figure, align*...)][_Cancel][_Insert] entry itemize");
    assert_text(w, "\\begin{itemize}\n    |\n\\end{itemize}");
    /* Enter in the entry: the default response */
    set_text(w->buffer, "|");
    g_assert_true(chord(w, GDK_KEY_E, CTL, "table", 2));
    assert_text(w, "\\begin{table}\n    |\n\\end{table}");
    /* Cancel, Escape: nothing; the name is offered still */
    set_text(w->buffer, "|");
    g_assert_true(chord(w, GDK_KEY_e, CTL, "other", 1));
    g_assert_true(chord(w, GDK_KEY_e, CTL, "other", 3));
    assert_text(w, "|");
    g_assert_true(chord(w, GDK_KEY_e, CTL, "bad name", 0));
    g_assert_cmpstr(dialog_seen, ==,
                    "[Insert Environment][Environment name (itemize, figure, align*...)][_Cancel][_Insert] entry table");
    events_are("[Not an environment name]");
    assert_text(w, "|");
    /* Ctrl+K Ctrl+W: a command */
    set_text(w->buffer, "|word|");
    g_assert_true(chord(w, GDK_KEY_w, CTL, "\\textsc", 0));
    g_assert_cmpstr(dialog_seen, ==,
                    "[Wrap in Command][Command name, without the backslash (emph, textbf, underline...)][_Cancel]"
                    "[_Wrap] entry emph");
    assert_text(w, "\\textsc{word}|");
    set_text(w->buffer, "|");
    g_assert_true(chord(w, GDK_KEY_W, CTL | SHF, NULL, 0));
    g_assert_cmpstr(dialog_seen + strlen(dialog_seen) - 6, ==, "textsc");
    assert_text(w, "\\textsc{|}");
    /* Other second keys stay the chord's */
    g_assert_false(chord(w, GDK_KEY_e, 0, NULL, 0));
    g_assert_false(chord(w, GDK_KEY_e, CTL | ALT, NULL, 0));
    g_assert_false(chord(w, GDK_KEY_x, CTL, NULL, 0));
    g_assert_false(chord(w, GDK_KEY_b, CTL, NULL, 0));
    g_assert_false(chord(w, GDK_KEY_Return, 0, NULL, 0));
    g_assert_null(dialog_seen);
    g_assert_true(w->st.np_chord_k);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w->st.np_status_label)), ==, "Ctrl+K");
    world_free(w);
    g_clear_pointer(&dialog_seen, g_free);
}

static void test_moves(void) {
    if (no_display()) return;
    /*                       0          11      19         30 */
    World* w = world_new("\\begin{a}\n\\begin{b}\nx|\n\\end{b}\n\\end{a}\n", "/p/a.tex", EDITOR_MODE_EMACS);
    /* C-M-a: the \begin around; again: the outer one */
    g_assert_true(key(w, GDK_KEY_a, CTL | ALT));
    assert_text(w, "\\begin{a}\n|\\begin{b}\nx\n\\end{b}\n\\end{a}\n");
    /* At a \begin: its own environment is the enclosing one (latex_edit) */
    set_text(w->buffer, "\\begin{a}\n\\begin{b}\nx|\n\\end{b}\n\\end{a}\n");
    g_assert_true(key(w, GDK_KEY_e, CTL | ALT));
    assert_text(w, "\\begin{a}\n\\begin{b}\nx\n\\end{b}|\n\\end{a}\n");
    /* Again: the end of the one around */
    g_assert_true(key(w, GDK_KEY_E, CTL | ALT));
    assert_text(w, "\\begin{a}\n\\begin{b}\nx\n\\end{b}\n\\end{a}|\n");
    /* Nothing around */
    set_text(w->buffer, "x|");
    key(w, GDK_KEY_e, CTL | ALT);
    key(w, GDK_KEY_a, CTL | ALT);
    events_are("[No closed environment here][No environment here]");
    /* Unclosed: C-M-a goes, C-M-e does not */
    set_text(w->buffer, "\\begin{a}\nx|");
    key(w, GDK_KEY_e, CTL | ALT);
    events_are("[No closed environment here]");
    key(w, GDK_KEY_a, CTL | ALT);
    assert_text(w, "|\\begin{a}\nx");
    /* Inside a closed one at its end, the outer not closed */
    set_text(w->buffer, "\\begin{a}\n\\begin{b}\\end{b}|");
    key(w, GDK_KEY_e, CTL | ALT);
    events_are("[No closed environment here]");
    /* C-a, C-e alone are not taken */
    g_assert_false(key(w, GDK_KEY_a, CTL));
    g_assert_false(key(w, GDK_KEY_e, ALT));
    /* Notepad Ctrl+Shift+\ / |: the partner, else the \begin around */
    w->tab.mode = EDITOR_MODE_NOTEPAD;
    set_text(w->buffer, "\\begin{a}\nx\n\\e|nd{a}");
    g_assert_true(key(w, GDK_KEY_bar, CTL | SHF));
    assert_text(w, "|\\begin{a}\nx\n\\end{a}");
    g_assert_true(key(w, GDK_KEY_backslash, CTL | SHF));
    assert_text(w, "\\begin{a}\nx\n|\\end{a}");
    set_text(w->buffer, "\\begin{a}\nx|\n\\end{a}");
    g_assert_true(key(w, GDK_KEY_bar, CTL | SHF));
    assert_text(w, "|\\begin{a}\nx\n\\end{a}");
    /* A token with no partner: nothing, even inside another */
    set_text(w->buffer, "\\begin{a}\n\\end{b|}\n\\end{a}");
    g_assert_true(key(w, GDK_KEY_bar, CTL | SHF));
    events_are("[No environment here]");
    g_assert_false(key(w, GDK_KEY_backslash, CTL));
    g_assert_false(key(w, GDK_KEY_bar, CTL | SHF | ALT));
    /* editor_latex_match_pair(): the partner of the token at pos, a picture before */
    gtk_text_buffer_set_text(w->buffer, "x\\begin{ab}\n\\end{ab}", -1);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(w->buffer, &it);
    gtk_text_buffer_insert_paintable(w->buffer, &it, GDK_PAINTABLE(gdk_paintable_new_empty(1, 1)));
    gtk_text_buffer_get_iter_at_offset(w->buffer, &it, 9);
    g_assert_true(editor_latex_match_pair(&w->tab, &it));
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 13);
    g_assert_true(editor_latex_match_pair(&w->tab, &it));
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 2);
    gtk_text_buffer_get_iter_at_offset(w->buffer, &it, 1);
    g_assert_false(editor_latex_match_pair(&w->tab, &it));
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 1);
    /* Folded (invisible) text before: offsets still those of the buffer */
    gtk_text_buffer_set_text(w->buffer, "hidden\n\\begin{ab}\n\\end{ab}", -1);
    GtkTextTag* tag = gtk_text_buffer_create_tag(w->buffer, NULL, "invisible", TRUE, NULL);
    GtkTextIter s0, s1;
    gtk_text_buffer_get_iter_at_offset(w->buffer, &s0, 0);
    gtk_text_buffer_get_iter_at_offset(w->buffer, &s1, 7);
    gtk_text_buffer_apply_tag(w->buffer, tag, &s0, &s1);
    gtk_text_buffer_get_iter_at_offset(w->buffer, &it, 9);
    g_assert_true(editor_latex_match_pair(&w->tab, &it));
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 18);
    world_free(w);
}

/* Typed at the cursor, as a key would */
static void type(World* w, const gchar* text) {
    gtk_text_buffer_begin_user_action(w->buffer);
    gtk_text_buffer_insert_at_cursor(w->buffer, text, -1);
    gtk_text_buffer_end_user_action(w->buffer);
}

static void backspace(World* w) {
    GtkTextIter c, p;
    gtk_text_buffer_get_iter_at_mark(w->buffer, &c, gtk_text_buffer_get_insert(w->buffer));
    p = c;
    gtk_text_iter_backward_char(&p);
    gtk_text_buffer_begin_user_action(w->buffer);
    gtk_text_buffer_delete(w->buffer, &p, &c);
    gtk_text_buffer_end_user_action(w->buffer);
}

static void cursor_at(World* w, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(w->buffer, &it, offset);
    gtk_text_buffer_place_cursor(w->buffer, &it);
}

static void test_linked(void) {
    if (no_display()) return;
    World* w = world_new("\\begin{ab}\nx\n\\end{ab}", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    cursor_at(w, 9); /* \begin{ab|} */
    type(w, "c");
    assert_text(w, "\\begin{abc|}\nx\n\\end{abc}");
    backspace(w);
    backspace(w);
    backspace(w);
    assert_text(w, "\\begin{|}\nx\n\\end{}");
    type(w, "q*");
    assert_text(w, "\\begin{q*|}\nx\n\\end{q*}");
    /* One undo step for both names; undo and redo do not rename again */
    gtk_text_buffer_undo(w->buffer);
    assert_text(w, "\\begin{|}\nx\n\\end{}");
    gtk_text_buffer_redo(w->buffer);
    assert_plain(w, "\\begin{q*}\nx\n\\end{q*}");
    gtk_text_buffer_undo(w->buffer);
    assert_plain(w, "\\begin{}\nx\n\\end{}");
    world_free(w);

    /* From the \end; the cursor at the name's end stays linked */
    w = world_new("\\begin{ab}\n\\end{ab}", "/p/a.tex", EDITOR_MODE_EMACS);
    cursor_at(w, 18); /* \end{ab|} */
    type(w, "x");
    type(w, "y");
    assert_text(w, "\\begin{abxy}\n\\end{abxy|}");
    /* An invalid name ends the link */
    type(w, "!");
    type(w, "k");
    assert_text(w, "\\begin{abxy}\n\\end{abxy!k|}");
    world_free(w);

    /* An edit in the partner (not at the cursor) ends the link: not undone */
    w = world_new("\\begin{ab}\nxx\n\\end{ab}", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    cursor_at(w, 8);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(w->buffer, &it, 21);
    gtk_text_buffer_insert(w->buffer, &it, "z", -1);
    assert_text(w, "\\begin{a|b}\nxx\n\\end{abz}");
    /* Names that differ are not partners: no link */
    cursor_at(w, 0);
    cursor_at(w, 8);
    type(w, "c");
    assert_text(w, "\\begin{ac|b}\nxx\n\\end{abz}");
    world_free(w);

    /* The name broken (a brace typed) ends the link */
    w = world_new("\\begin{ab}\nxx\n\\end{ab}", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    cursor_at(w, 8);
    type(w, "}");
    type(w, "d");
    assert_text(w, "\\begin{a}d|b}\nxx\n\\end{ab}");
    world_free(w);

    /* A line without \begin or \end: no link; two names on one line */
    w = world_new("\\begin{a}\\end{a} \\begin{b} x\n\\end{b}", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    cursor_at(w, 25); /* \begin{b|} */
    type(w, "b");
    assert_text(w, "\\begin{a}\\end{a} \\begin{bb|} x\n\\end{bb}");
    cursor_at(w, 15); /* \end{a|} */
    type(w, "a");
    assert_text(w, "\\begin{aa}\\end{aa|} \\begin{bb} x\n\\end{bb}");
    world_free(w);

    /* The caller's iterator is valid after the partner changed */
    w = world_new("\\begin{a}\n\\end{a}", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    cursor_at(w, 16); /* \end{a|} */
    gtk_text_buffer_get_iter_at_offset(w->buffer, &it, 16);
    gtk_text_buffer_insert(w->buffer, &it, "bc", -1);
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 20);
    g_assert_cmpint(gtk_text_iter_get_char(&it), ==, '}');
    assert_text(w, "\\begin{abc}\n\\end{abc|}");
    /* A deletion too */
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_offset(w->buffer, &a, 18);
    gtk_text_buffer_get_iter_at_offset(w->buffer, &b, 20);
    gtk_text_buffer_delete(w->buffer, &a, &b);
    g_assert_cmpint(gtk_text_iter_get_offset(&a), ==, 16);
    g_assert_cmpint(gtk_text_iter_get_offset(&b), ==, 16);
    assert_text(w, "\\begin{a}\n\\end{a|}");
    world_free(w);

    /* The { before the name deleted: the link ends */
    w = world_new("\\begin{ab}\n\\end{ab}", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    cursor_at(w, 7); /* \begin{|ab} */
    backspace(w);
    type(w, "x");
    assert_text(w, "\\beginx|ab}\n\\end{ab}");
    world_free(w);
    /* The } after it deleted: the link ends */
    w = world_new("\\begin{ab}\n\\end{ab}", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    cursor_at(w, 9); /* \begin{ab|} */
    gtk_text_buffer_get_iter_at_offset(w->buffer, &a, 9);
    gtk_text_buffer_get_iter_at_offset(w->buffer, &b, 10);
    gtk_text_buffer_delete(w->buffer, &a, &b);
    type(w, "x");
    assert_text(w, "\\begin{abx|\n\\end{ab}");
    world_free(w);
    /* The cursor moved off the name (to a line without \begin / \end): an
     * edit in the name afterwards is not mirrored */
    w = world_new("\\begin{ab}\nx\n\\end{ab}", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    cursor_at(w, 8);
    cursor_at(w, 11);
    gtk_text_buffer_get_iter_at_offset(w->buffer, &it, 8);
    gtk_text_buffer_insert(w->buffer, &it, "z", -1);
    assert_text(w, "\\begin{azb}\n|x\n\\end{ab}");
    /* Only the name links: the cursor on "\begin" does not */
    cursor_at(w, 2);
    gtk_text_buffer_get_iter_at_offset(w->buffer, &it, 8);
    gtk_text_buffer_insert(w->buffer, &it, "y", -1);
    assert_text(w, "\\b|egin{ayzb}\nx\n\\end{ab}");
    world_free(w);

    /* Not LaTeX: no link */
    w = world_new("\\begin{a}\n\\end{a}", "/p/a.bib", EDITOR_MODE_NOTEPAD);
    cursor_at(w, 8);
    type(w, "b");
    assert_text(w, "\\begin{ab|}\n\\end{a}");
    world_free(w);
}

static void test_linked_vim_and_views(void) {
    if (no_display()) return;
    World* w = world_new("\\begin{a}\n\\end{a}", "/p/a.tex", EDITOR_MODE_VIM);
    /* Vim's own undo replays edits: their partners come with them */
    vim_engine_feed_keys(w->vim, "lllllllaxy\x1b");
    assert_text(w, "\\begin{ax|y}\n\\end{axy}" /* Escape: back one */);
    vim_engine_feed_keys(w->vim, "u");
    assert_plain(w, "\\begin{a}\n\\end{a}");
    world_free(w);

    /* Two views of the buffer: each renames once */
    w = world_new("\\begin{a}\n\\end{a}", "/p/a.tex", EDITOR_MODE_NOTEPAD);
    EditorTab tab2 = w->tab;
    EditorModeState st2 = w->st;
    st2.tab = &tab2;
    tab2.mode_state = &st2;
    tab2.view = gtk_text_view_new_with_buffer(w->buffer);
    g_object_ref_sink(tab2.view);
    editor_latex_attach(&tab2);
    editor_latex_attach(&tab2);
    cursor_at(w, 8);
    type(w, "b");
    assert_text(w, "\\begin{ab|}\n\\end{ab}");
    gtk_text_buffer_undo(w->buffer);
    assert_text(w, "\\begin{a|}\n\\end{a}");
    /* The second view gone: the first still renames */
    g_object_unref(tab2.view);
    cursor_at(w, 0);
    cursor_at(w, 8);
    type(w, "c");
    assert_text(w, "\\begin{ac|}\n\\end{ac}");
    world_free(w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    events = g_string_new(NULL);
    g_test_add_func("/editor_latex/files", test_files);
    g_test_add_func("/editor_latex/commands", test_commands);
    g_test_add_func("/editor_latex/env_command", test_env_command);
    g_test_add_func("/editor_latex/enter", test_enter);
    g_test_add_func("/editor_latex/emacs", test_emacs);
    g_test_add_func("/editor_latex/emacs_prompts", test_emacs_prompts);
    g_test_add_func("/editor_latex/notepad_dialogs", test_notepad_dialogs);
    g_test_add_func("/editor_latex/moves", test_moves);
    g_test_add_func("/editor_latex/linked", test_linked);
    g_test_add_func("/editor_latex/linked_vim_and_views", test_linked_vim_and_views);
    return g_test_run();
}

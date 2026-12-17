/* Differential test of editor_latex (tools/rust_difftest.sh
 * src/editor/editor_latex.c), on the frame of gtk_side.h.
 *
 * Each round: one editor tab, at times a second view of the same buffer
 * (a split, in its own mode), each a text view with an EditorModeState
 * (Notepad, Vim, Emacs or Org-mode) and a Vim engine on the buffer, on a
 * LaTeX file (.tex, .TEX, .sty, .cls, .ltx), a BibTeX file (.bib, .BIB), a
 * text file, a file without extension or no path; random LaTeX lines
 * (environments nested, unclosed, starred, indented with spaces or tabs,
 * wide characters, pictures (U+FFFC), \begin and \end on one line).
 * editor_latex_attach() on each view (at times twice).
 *
 * Random steps:
 * - keys of editor_latex_handle_key(): Enter (with modifiers, keypad),
 *   Ctrl+B / I, Ctrl+Shift+\ / |, Ctrl+K chords then E / W / others, Emacs
 *   C-c then C-e, C-m, C-f (then C-b, C-i, C-e, C-t, C-g, others), ], @,
 *   C-g, others; C-M-a, C-M-e; modifiers alone; with the Ctrl+K chord, the
 *   Emacs prefix or minibuffer state set at times; a NULL tab, no mode
 *   state; Vim inserting or not (vim_is_inserting() a fake);
 * - the cursor moved anywhere, into a name of a \begin / \end, a selection
 *   (several lines, ending at a line start);
 * - text typed or deleted in a name (the partner renamed), elsewhere,
 *   braces broken, names emptied, invalid characters; in the other view;
 * - GTK undo and redo, Vim u and Ctrl-R (the engine's own undo);
 * - editor_latex_match_pair() anywhere (NULL pos and tab too);
 * - editor_latex_env_command() with names valid or not, NULL error;
 * - Emacs prompts (emacs_prompt() a fake keeping the callback) answered
 *   with a name, blanks, a backslash, an invalid name; Notepad dialogs
 *   (the real AppDialog) answered from the loop: OK with a name typed or
 *   not, Cancel, Escape;
 * - the second view destroyed.
 * Compared after each step: the return values, the text, the cursor and
 * selection, the undo state, the chord and status label, the fold prefix,
 * the fakes' calls (editor_mode_message() too) and the dialogs shown.
 *
 * Build: EXTRA_CFLAGS="-Deditor_latex_attach=c_editor_latex_attach
 *   -Deditor_latex_handle_key=c_editor_latex_handle_key
 *   -Deditor_latex_match_pair=c_editor_latex_match_pair
 *   -Deditor_latex_env_command=c_editor_latex_env_command" (declared in
 *   editor_modes_private.h) EXTRA_LDFLAGS="-Wl,--wrap=editor_mode_message
 *   -Wl,--wrap=emacs_prompt -Wl,--wrap=vim_is_inserting"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "vim/vim_engine.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

void c_editor_latex_attach(EditorTab* tab);
gboolean c_editor_latex_handle_key(EditorTab* tab, guint keyval, GdkModifierType state);
gboolean c_editor_latex_match_pair(EditorTab* tab, GtkTextIter* pos);
gboolean c_editor_latex_env_command(EditorTab* tab, const gchar* args, gchar** error);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gboolean inserting;

typedef struct {
    EditorTab* tab;
    EmacsPromptFunc cb;
    gchar* data;
} Prompt;
static Prompt prompt;

void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg);
void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg) {
    (void)tab;
    g_string_append_printf(events, "[message %s]", msg);
}

void __wrap_emacs_prompt(EditorTab* tab, const gchar* text, const gchar* initial, EmacsPromptFunc cb, gchar* data);
void __wrap_emacs_prompt(EditorTab* tab, const gchar* text, const gchar* initial, EmacsPromptFunc cb, gchar* data) {
    g_string_append_printf(events, "[prompt '%s' '%s' %s]", text, initial, data);
    g_free(prompt.data);
    prompt = (Prompt){tab, cb, data};
}

gboolean __wrap_vim_is_inserting(EditorTab* tab);
gboolean __wrap_vim_is_inserting(EditorTab* tab) {
    (void)tab;
    g_string_append_printf(events, "[inserting %d]", inserting);
    return inserting;
}

static const gchar* const PATHS[] = {"/p/doc.tex", "/p/a.TEX",  "/p/s.sty",     "/p/c.cls",   "/p/l.ltx",
                                     "/p/doc.tex", "/p/doc.tex", "/p/refs.bib", "/p/REFS.BIB", "/p/notes.txt",
                                     "/p/Makefile", NULL};
static const gchar* const LINES[] = {"\\begin{itemize}", "\\end{itemize}", "  \\item one", "\\begin{figure*}",
                                     "\\end{figure*}",   "    \\begin{align}", "    \\end{align}", "\ttext ＷＩＤＥ",
                                     "\t\\begin{enumerate}", "",              "plain text here", "\\begin{x}\\end{x}",
                                     "a \\begin{quote} b", "\\end{quote}", "\\begin{}", "\\begin{itemize",
                                     "% \\begin{comment}", "\\end{document}", "\\begin{document}"};
static const gchar* const ANSWERS[] = {"", "   ", "figure", " center ", "\\textbf", "\\", "bad name!", "align*",
                                       "\\begin", "x{y}", "itemize", "émph"};
static const gchar* const TYPED[] = {"a", "z", "*", "", " ", "{", "}", "\\", "x\n", "ab", "é", "1", "\t"};

typedef struct {
    EditorTab tab;
    EditorModeState st;
    GtkWidget* win;
} View;

static AppData* app;
static GtkWidget* dialog_win;
static View views[2];
static gint n_views;
static VimEngine* engine;
static gint dialogs_left;

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static void labels(GtkWidget* w, GString* s) {
    if (GTK_IS_LABEL(w)) g_string_append_printf(s, " '%s'", gtk_label_get_label(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) labels(c, s);
}

static GtkWidget* top_dialog(void) {
    GtkWidget* found = NULL;
    GtkWidget* overlay = gtk_window_get_child(GTK_WINDOW(dialog_win));
    for (GtkWidget* c = gtk_widget_get_first_child(overlay); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* d = find_type(c, APP_TYPE_DIALOG);
        if (d != NULL) found = d;
    }
    return found;
}

static guint drive_id;

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = top_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    g_string_append(events, "[dialog");
    labels(dialog, events);
    GtkWidget* entry = find_type(dialog, GTK_TYPE_ENTRY);
    if (entry != NULL) {
        g_string_append_printf(events, " entry '%s'", gtk_editable_get_text(GTK_EDITABLE(entry)));
        if (gtk_side_pick(3) != 0) {
            const gchar* typed = ANSWERS[gtk_side_pick(G_N_ELEMENTS(ANSWERS))];
            gtk_editable_set_text(GTK_EDITABLE(entry), typed);
            g_string_append_printf(events, " typed '%s'", typed);
        }
    }
    gint answer = --dialogs_left <= 0 ? 1 : gtk_side_pick(5);
    g_string_append_printf(events, " answer %d]", answer);
    if (answer == 1) {
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    } else if (answer == 2) {
        app_dialog_dismiss_top(GTK_WINDOW(dialog_win));
    } else if (answer == 3 && entry != NULL) {
        g_signal_emit_by_name(find_type(entry, GTK_TYPE_TEXT), "activate"); /* Enter: the default response */
    } else {
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
    }
    /* Answered: the dialog closes (a later tick would find it still there) */
    drive_id = 0;
    return G_SOURCE_REMOVE;
}

static void vim_message(gpointer data, const gchar* text, gboolean error) {
    (void)data;
    g_string_append_printf(events, "[vim %s %d]", text, error);
}

static const VimHost HOST = {.message = vim_message};

static void view_new(View* v, GtkTextBuffer* buffer, const gchar* path, gint mode) {
    memset(v, 0, sizeof *v);
    v->tab.app = app;
    v->tab.path = g_strdup(path);
    v->tab.buffer = g_object_ref(buffer);
    v->tab.mode = mode;
    v->tab.mode_state = &v->st;
    v->st.tab = &v->tab;
    v->st.vim = engine;
    v->st.np_status_label = gtk_label_new("Ctrl+K");
    g_object_ref_sink(v->st.np_status_label);
    v->tab.view = gtk_text_view_new_with_buffer(buffer);
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), v->tab.view);
    v->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(v->win), 360, 300);
    gtk_window_set_child(GTK_WINDOW(v->win), sw);
    gtk_window_present(GTK_WINDOW(v->win));
}

static void view_free(View* v) {
    if (v->win != NULL) gtk_window_destroy(GTK_WINDOW(v->win));
    v->win = NULL;
    v->tab.view = NULL;
    g_clear_object(&v->st.np_status_label);
    g_clear_object(&v->tab.buffer);
    g_clear_pointer(&v->tab.path, g_free);
}

static void state(GString* s) {
    GtkTextBuffer* b = views[0].tab.buffer;
    GtkTextIter st, en, c, sb;
    gtk_text_buffer_get_bounds(b, &st, &en);
    gchar* text = gtk_text_buffer_get_slice(b, &st, &en, TRUE);
    gtk_text_buffer_get_iter_at_mark(b, &c, gtk_text_buffer_get_insert(b));
    gtk_text_buffer_get_iter_at_mark(b, &sb, gtk_text_buffer_get_selection_bound(b));
    g_string_append_printf(s, "\ntext <%s>\ncursor %d sel %d undo %d redo %d", text, gtk_text_iter_get_offset(&c),
                           gtk_text_iter_get_offset(&sb), gtk_text_buffer_get_can_undo(b),
                           gtk_text_buffer_get_can_redo(b));
    g_free(text);
    for (gint i = 0; i < n_views; i++) {
        View* v = &views[i];
        g_string_append_printf(s, "\nview %d chord %d status '%s' fold prefix %d", i, v->st.np_chord_k,
                               gtk_label_get_text(GTK_LABEL(v->st.np_status_label)),
                               v->tab.view != NULL ? GPOINTER_TO_INT(g_object_get_data(G_OBJECT(v->tab.view),
                                                                                       "editor-fold-prefix"))
                                                   : -1);
    }
    g_string_append_printf(s, "\nprompt %d\n%s", prompt.cb != NULL, events->str);
    g_string_truncate(events, 0);
}

typedef struct {
    guint key;
    GdkModifierType mods;
} Key;

#define CTL GDK_CONTROL_MASK
#define ALT GDK_ALT_MASK
#define SHF GDK_SHIFT_MASK

static const Key KEYS[] = {
    {GDK_KEY_Return, 0},          {GDK_KEY_Return, 0},          {GDK_KEY_KP_Enter, 0},
    {GDK_KEY_Return, SHF},        {GDK_KEY_Return, CTL},        {GDK_KEY_Return, ALT},
    {GDK_KEY_b, CTL},             {GDK_KEY_i, CTL},             {GDK_KEY_B, CTL},
    {GDK_KEY_b, CTL | SHF},       {GDK_KEY_i, CTL | ALT},       {GDK_KEY_backslash, CTL | SHF},
    {GDK_KEY_bar, CTL | SHF},     {GDK_KEY_backslash, CTL},     {GDK_KEY_bar, CTL | SHF | ALT},
    {GDK_KEY_e, CTL},             {GDK_KEY_w, CTL},             {GDK_KEY_E, CTL},
    {GDK_KEY_W, CTL | SHF},       {GDK_KEY_e, CTL | ALT},       {GDK_KEY_x, CTL},
    {GDK_KEY_e, 0},               {GDK_KEY_c, CTL},             {GDK_KEY_C, CTL},
    {GDK_KEY_c, CTL | ALT},       {GDK_KEY_a, CTL | ALT},       {GDK_KEY_e, CTL | ALT},
    {GDK_KEY_A, CTL | ALT},       {GDK_KEY_a, CTL},             {GDK_KEY_Control_L, CTL},
    {GDK_KEY_Shift_R, SHF},       {GDK_KEY_Alt_L, ALT},         {GDK_KEY_Meta_R, 0},
    {GDK_KEY_Super_L, 0},         {GDK_KEY_ISO_Level3_Shift, 0}, {GDK_KEY_Caps_Lock, 0},
    {GDK_KEY_Control_R, 0},       {GDK_KEY_Shift_L, 0},         {GDK_KEY_Alt_R, 0},
    {GDK_KEY_Meta_L, 0},          {GDK_KEY_Super_R, 0},         {GDK_KEY_x, 0},
};

/* After C-c */
static const Key CC_KEYS[] = {
    {GDK_KEY_e, CTL}, {GDK_KEY_e, CTL}, {GDK_KEY_m, CTL}, {GDK_KEY_m, CTL}, {GDK_KEY_bracketright, 0},
    {GDK_KEY_bracketright, 0}, {GDK_KEY_e, CTL}, {GDK_KEY_E, CTL}, {GDK_KEY_m, CTL}, {GDK_KEY_f, CTL}, {GDK_KEY_f, CTL},
    {GDK_KEY_bracketright, 0}, {GDK_KEY_bracketright, CTL}, {GDK_KEY_bracketright, ALT}, {GDK_KEY_at, 0},
    {GDK_KEY_at, CTL}, {GDK_KEY_at, ALT}, {GDK_KEY_g, CTL}, {GDK_KEY_x, 0}, {GDK_KEY_e, 0}, {GDK_KEY_m, 0},
    {GDK_KEY_f, 0}, {GDK_KEY_g, 0}, {GDK_KEY_Shift_L, SHF},
};

/* After C-c C-f */
static const Key CF_KEYS[] = {
    {GDK_KEY_b, CTL}, {GDK_KEY_i, CTL}, {GDK_KEY_e, CTL}, {GDK_KEY_t, CTL}, {GDK_KEY_T, CTL}, {GDK_KEY_g, CTL},
    {GDK_KEY_x, CTL}, {GDK_KEY_b, 0}, {GDK_KEY_g, 0}, {GDK_KEY_g, 0}, {GDK_KEY_G, 0}, {GDK_KEY_t, ALT | CTL},
};

/* After Ctrl+K */
static const Key CHORD_KEYS[] = {
    {GDK_KEY_e, CTL}, {GDK_KEY_w, CTL}, {GDK_KEY_E, CTL}, {GDK_KEY_W, CTL | SHF}, {GDK_KEY_e, CTL | ALT},
    {GDK_KEY_e, 0},   {GDK_KEY_w, 0},   {GDK_KEY_x, CTL}, {GDK_KEY_Return, 0},     {GDK_KEY_b, CTL},
};

/* The Emacs prompt answered */
static void answer_prompt(GString* s) {
    const gchar* answer = gtk_side_pick(10) == 0 ? NULL : ANSWERS[gtk_side_pick(G_N_ELEMENTS(ANSWERS))];
    Prompt p = prompt;
    memset(&prompt, 0, sizeof prompt);
    p.cb(p.tab, answer, p.data);
    g_free(p.data);
    g_string_append_printf(s, " answered '%s'", answer ? answer : "(null)");
}

static gboolean press(View* v, const Key* k, GString* s) {
    drive_id = 0;
    if (v->tab.mode == EDITOR_MODE_NOTEPAD && v->st.np_chord_k) {
        dialogs_left = 1 + gtk_side_pick(3);
        drive_id = g_timeout_add(5, drive, NULL);
    }
    gboolean handled = CALL(editor_latex_handle_key)(&v->tab, k->key, k->mods);
    if (drive_id != 0) g_source_remove(drive_id);
    drive_id = 0;
    g_string_append_printf(s, " key %x %x -> %d", k->key, k->mods, handled);
    if (prompt.cb != NULL && gtk_side_pick(3) != 0) answer_prompt(s);
    return handled;
}

static void cursor_step(GtkTextBuffer* b, GString* s, gboolean select);

static void key_step(View* v, GString* s) {
    if (gtk_side_pick(4) == 0) cursor_step(views[0].tab.buffer, s, TRUE);
    if (v->tab.mode == EDITOR_MODE_EMACS && gtk_side_pick(3)) {
        /* A sequence */
        Key seq[3];
        gint n = 0;
        seq[n++] = (Key){GDK_KEY_c, CTL};
        if (gtk_side_pick(3) == 0) {
            seq[n++] = (Key){GDK_KEY_f, CTL};
            seq[n++] = CF_KEYS[gtk_side_pick(G_N_ELEMENTS(CF_KEYS))];
        } else {
            seq[n++] = CC_KEYS[gtk_side_pick(G_N_ELEMENTS(CC_KEYS))];
        }
        for (gint j = 0; j < n; j++) {
            if (gtk_side_pick(12) == 0) v->st.emacs_prefix = 1;
            if (gtk_side_pick(12) == 0) v->st.emacs_mini_mode = 1;
            press(v, &seq[j], s);
            v->st.emacs_prefix = 0;
            v->st.emacs_mini_mode = 0;
        }
        return;
    }
    if (v->tab.mode == EDITOR_MODE_NOTEPAD && gtk_side_pick(3) == 0) {
        v->st.np_chord_k = TRUE;
        gtk_label_set_text(GTK_LABEL(v->st.np_status_label), "Ctrl+K");
        press(v, &CHORD_KEYS[gtk_side_pick(G_N_ELEMENTS(CHORD_KEYS))], s);
        return;
    }
    const Key* k = &KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
    if (gtk_side_pick(6) == 0) v->st.np_chord_k = TRUE;
    if (gtk_side_pick(8) == 0) v->st.emacs_prefix = 1;
    if (gtk_side_pick(8) == 0) v->st.emacs_mini_mode = 1;
    inserting = gtk_side_pick(3) != 0;
    gint null = gtk_side_pick(20);
    if (null == 0) {
        g_string_append_printf(s, " null %d", CALL(editor_latex_handle_key)(NULL, k->key, k->mods));
    } else {
        GtkTextBuffer* b = v->tab.buffer;
        if (null == 1) v->tab.mode_state = NULL;
        if (null == 2) v->tab.buffer = NULL;
        press(v, k, s);
        v->tab.mode_state = &v->st;
        v->tab.buffer = b;
    }
    v->st.emacs_prefix = 0;
    v->st.emacs_mini_mode = 0;
}

/* The offsets of the names of \begin{ / \end{ */
static gint name_offset(GtkTextBuffer* b) {
    GtkTextIter s, e;
    gtk_text_buffer_get_bounds(b, &s, &e);
    gchar* text = gtk_text_buffer_get_slice(b, &s, &e, TRUE);
    GArray* at = g_array_new(FALSE, FALSE, sizeof(gint));
    for (const gchar* p = text; (p = strchr(p, '\\')) != NULL; p++) {
        const gchar* q = g_str_has_prefix(p, "\\begin{") ? p + 7 : g_str_has_prefix(p, "\\end{") ? p + 5 : NULL;
        if (q == NULL) continue;
        gint o = (gint)g_utf8_pointer_to_offset(text, q);
        gint len = 0;
        while (q[len] != '\0' && q[len] != '}' && q[len] != '\n') len++;
        o += gtk_side_pick(len + 1);
        g_array_append_val(at, o);
    }
    gint o = at->len > 0 ? g_array_index(at, gint, gtk_side_pick((gint)at->len)) : -1;
    g_array_free(at, TRUE);
    g_free(text);
    return o;
}

static void cursor_step(GtkTextBuffer* b, GString* s, gboolean select) {
    gint chars = gtk_text_buffer_get_char_count(b);
    GtkTextIter it, other;
    gint kind = select ? 4 : gtk_side_pick(5);
    gint o = kind < 2 ? name_offset(b) : -1;
    if (o < 0) o = gtk_side_pick(chars + 1);
    gtk_text_buffer_get_iter_at_offset(b, &it, o);
    if (kind == 4) {
        /* A selection: at times whole lines, ending at a line start */
        gint o2 = gtk_side_pick(chars + 1);
        gtk_text_buffer_get_iter_at_offset(b, &other, o2);
        if (gtk_side_pick(2)) {
            gtk_text_iter_set_line_offset(&it, 0);
            gtk_text_iter_forward_line(&other);
        }
        gtk_text_buffer_select_range(b, &it, &other);
        g_string_append_printf(s, " select %d %d", gtk_text_iter_get_offset(&it), gtk_text_iter_get_offset(&other));
    } else {
        gtk_text_buffer_place_cursor(b, &it);
        g_string_append_printf(s, " cursor %d", o);
    }
}

static void edit_step(GtkTextBuffer* b, GString* s) {
    GtkTextIter c, e;
    gtk_text_buffer_get_iter_at_mark(b, &c, gtk_text_buffer_get_insert(b));
    gint kind = gtk_side_pick(8);
    gtk_text_buffer_begin_user_action(b);
    if (kind >= 6) {
        /* In a name away from the cursor (the partner's at times) */
        gint o = name_offset(b);
        if (o >= 0) {
            GtkTextIter it;
            gtk_text_buffer_get_iter_at_offset(b, &it, o);
            const gchar* t = TYPED[gtk_side_pick(G_N_ELEMENTS(TYPED))];
            gtk_text_buffer_insert(b, &it, t, -1);
            g_string_append_printf(s, " typed '%s' at %d iter %d", t, o, gtk_text_iter_get_offset(&it));
        }
        gtk_text_buffer_end_user_action(b);
        return;
    }
    if (kind <= 2) {
        const gchar* t = TYPED[gtk_side_pick(G_N_ELEMENTS(TYPED))];
        gtk_text_buffer_insert(b, &c, t, -1);
        g_string_append_printf(s, " typed '%s'", t);
    } else if (kind == 3 || kind == 4) {
        /* Backspace or Delete */
        e = c;
        gboolean moved = kind == 3 ? gtk_text_iter_backward_chars(&c, 1 + gtk_side_pick(2))
                                   : gtk_text_iter_forward_chars(&e, 1 + gtk_side_pick(2));
        if (moved || !gtk_text_iter_equal(&c, &e)) gtk_text_buffer_delete(b, &c, &e);
        g_string_append_printf(s, " deleted %d iters %d %d", kind, gtk_text_iter_get_offset(&c),
                               gtk_text_iter_get_offset(&e));
    } else {
        /* The word at the cursor replaced */
        e = c;
        while (!gtk_text_iter_starts_line(&c)) {
            GtkTextIter p = c;
            gtk_text_iter_backward_char(&p);
            gunichar ch = gtk_text_iter_get_char(&p);
            if (ch == '{' || ch == '}' || ch == '\\') break;
            c = p;
        }
        while (!gtk_text_iter_ends_line(&e) && gtk_text_iter_get_char(&e) != '}') gtk_text_iter_forward_char(&e);
        gtk_text_buffer_delete(b, &c, &e);
        const gchar* t = gtk_side_pick(3) ? "" : ANSWERS[gtk_side_pick(G_N_ELEMENTS(ANSWERS))];
        gtk_text_buffer_insert(b, &c, t, -1);
        g_string_append_printf(s, " replaced '%s'", t);
    }
    gtk_text_buffer_end_user_action(b);
}

static void build_text(GtkTextBuffer* b) {
    gint n = 2 + gtk_side_pick(12);
    GtkTextIter it;
    for (gint i = 0; i < n; i++) {
        gtk_text_buffer_get_end_iter(b, &it);
        if (i > 0) gtk_text_buffer_insert(b, &it, "\n", -1);
        if (gtk_side_pick(6) == 0) {
            gtk_text_buffer_create_child_anchor(b, &it);
            continue;
        }
        gtk_text_buffer_insert(b, &it, LINES[gtk_side_pick(G_N_ELEMENTS(LINES))], -1);
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    static const gchar* const MODES[] = {"notepad", "vim", "emacs", "org"};
    for (guint round = 0; round < rounds; round++) {
        app = g_new0(AppData, 1);
        dialog_win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(dialog_win), 600, 400);
        gtk_window_set_child(GTK_WINDOW(dialog_win), app_dialog_window_overlay_new(gtk_label_new("main")));
        gtk_window_present(GTK_WINDOW(dialog_win));
        app->window = GTK_WINDOW(dialog_win);
        GtkTextBuffer* buffer = gtk_text_buffer_new(NULL);
        build_text(buffer);
        GtkTextIter start;
        gtk_text_buffer_get_start_iter(buffer, &start);
        gtk_text_buffer_place_cursor(buffer, &start);
        engine = vim_engine_new(buffer, &HOST, NULL);
        const gchar* path = PATHS[gtk_side_pick(G_N_ELEMENTS(PATHS))];
        static const gint MODE_PICKS[] = {0, 0, 1, 2, 2, 2, 3};
        gint mode = MODE_PICKS[gtk_side_pick(G_N_ELEMENTS(MODE_PICKS))];
        n_views = 1 + (gtk_side_pick(3) == 0);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "round %u path %s mode %s views %d", round, path ? path : "(null)", MODES[mode],
                               n_views);
        for (gint i = 0; i < n_views; i++) {
            view_new(&views[i], buffer, path, i == 0 ? mode : gtk_side_pick(4));
            CALL(editor_latex_attach)(&views[i].tab);
            if (gtk_side_pick(4) == 0) CALL(editor_latex_attach)(&views[i].tab);
        }
        CALL(editor_latex_attach)(NULL);
        g_object_unref(buffer);
        gtk_side_wait(dialog_win, 10);
        state(s);
        gtk_side_record("start", s->str);
        g_string_truncate(s, 0);
        gint steps = 5 + gtk_side_pick(30);
        for (gint step = 0; step < steps; step++) {
            View* v = &views[n_views > 1 && views[1].win != NULL ? gtk_side_pick(2) : 0];
            GtkTextBuffer* b = views[0].tab.buffer;
            gint what = gtk_side_pick(17);
            g_string_append_printf(s, "step %d view %d:", what, (gint)(v - views));
            if (what <= 4) {
                key_step(v, s);
            } else if (what <= 7) {
                cursor_step(b, s, FALSE);
            } else if (what <= 10) {
                if (gtk_side_pick(2)) {
                    gint o = name_offset(b);
                    if (o >= 0) {
                        GtkTextIter it;
                        gtk_text_buffer_get_iter_at_offset(b, &it, o);
                        gtk_text_buffer_place_cursor(b, &it);
                        g_string_append_printf(s, " cursor %d", o);
                    }
                }
                gint n = 1 + gtk_side_pick(3);
                for (gint i = 0; i < n; i++) edit_step(b, s);
            } else if (what == 11) {
                gint how = gtk_side_pick(4);
                if (how == 0 && gtk_text_buffer_get_can_undo(b)) gtk_text_buffer_undo(b);
                if (how == 1 && gtk_text_buffer_get_can_redo(b)) gtk_text_buffer_redo(b);
                if (how == 2) vim_engine_feed_keys(engine, "u");
                if (how == 3) vim_engine_feed_keys(engine, "\x12");
                g_string_append_printf(s, " undo %d", how);
            } else if (what == 12) {
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(b, &it, gtk_side_pick(gtk_text_buffer_get_char_count(b) + 1));
                gint pick = gtk_side_pick(12);
                gboolean r = CALL(editor_latex_match_pair)(pick == 0 ? NULL : &v->tab, pick == 1 ? NULL : &it);
                g_string_append_printf(s, " match %d at %d", r, gtk_text_iter_get_offset(&it));
            } else if (what == 13) {
                if (gtk_side_pick(2)) cursor_step(b, s, TRUE);
                const gchar* args = gtk_side_pick(8) == 0 ? NULL : ANSWERS[gtk_side_pick(G_N_ELEMENTS(ANSWERS))];
                gchar* error = NULL;
                gboolean r = CALL(editor_latex_env_command)(&v->tab, args, gtk_side_pick(5) == 0 ? NULL : &error);
                g_string_append_printf(s, " env '%s' %d error %s", args ? args : "(null)", r, error ? error : "-");
                g_free(error);
            } else if (what == 14 && prompt.cb != NULL) {
                answer_prompt(s);
            } else if (what == 15 && n_views > 1 && views[1].win != NULL && gtk_side_pick(3) == 0) {
                view_free(&views[1]);
                g_string_append(s, " view 1 closed");
            } else {
                /* Typing in the other view's name: the cursor in a name first */
                gint o = name_offset(b);
                if (o >= 0) {
                    GtkTextIter it;
                    gtk_text_buffer_get_iter_at_offset(b, &it, o);
                    gtk_text_buffer_place_cursor(b, &it);
                    edit_step(b, s);
                }
            }
            state(s);
            gchar* label = g_strdup_printf("round %u step %d", round, step);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        g_free(prompt.data);
        memset(&prompt, 0, sizeof prompt);
        for (gint i = n_views - 1; i >= 0; i--) view_free(&views[i]);
        vim_engine_free(engine);
        engine = NULL;
        gtk_window_destroy(GTK_WINDOW(dialog_win));
        gtk_side_wait(NULL, 5);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_latex", run);
}

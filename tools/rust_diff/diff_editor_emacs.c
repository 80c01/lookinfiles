/* Differential test of editor_emacs (tools/rust_difftest.sh
 * src/editor/editor_emacs.c), on the frame of gtk_side.h.
 *
 * Each round: one editor tab in Emacs or Org-mode mode (a text view in a
 * scrolled window, the modeline and minibuffer of emacs_build_ui() under
 * it), named like a text or Org file or not, with a path or not, random
 * text. The bars' tree is dumped at the start.
 *
 * Random steps:
 * - emacs_handle_key() with Emacs keys (C-g, the C-x / M-g / C-h prefixes
 *   and their second keys, moves with and without an active mark, xref,
 *   pages, C-l, the mark, kill / yank, undo / redo, C-s / C-r, M-%, M-q,
 *   M-u / M-l / M-c, M-x, modifiers alone, plain keys);
 * - in the minibuffer: its key controller fed (C-s, C-r, C-w, C-g, Escape,
 *   DEL, RET, the arrows / Home / End / pages, Tab, C-x, M-x, characters),
 *   text typed (one character inserted, or the whole text set), "activate"
 *   with a text fit for the open mode (M-x commands, line numbers, file
 *   names, queries, answers);
 * - emacs_prompt() with a logging callback and data, then sometimes
 *   emacs_prompt_set_completions(); emacs_echo (NULL tab or message),
 *   emacs_isearch_exit, emacs_close_minibuffer; the cursor moved; the
 *   C-u / C-SPC flags reset; the modified flag flipped; the mode switched.
 * The C of editor.c and editor_modes.c it calls is wrapped (calls logged):
 * editor_set_tab_mode, editor_mode_goto_line, editor_mode_align_text,
 * editor_mode_toggle_wrap, editor_close_tab, editor_split_tab,
 * editor_close_other_views, editor_toggle_line_numbers,
 * editor_save_current_force, editor_save_tab_as, editor_modes_step_tab,
 * editor_mode_format_paragraph, editor_mode_change_case, editor_mode_replace,
 * editor_mode_message, editor_open_buffer, editor_modes_update_status. The
 * scrolls asked are logged (their effect waits for the layout):
 * gtk_text_view_scroll_to_iter, gtk_text_view_scroll_mark_onscreen,
 * gtk_adjustment_set_value on the view's vertical adjustment. The Rust it
 * calls (Org, code navigation on non-code files, the watch) runs for real.
 * Compared after each step: the text, cursor and selection, the search tags
 * (ranges and priority), the labels of the modeline and minibuffer (text,
 * CSS classes, visibility), the entry's text, the state fields with the
 * search steps, the focus, the view's wrap mode and the fakes' calls.
 *
 * Build: EXTRA_CFLAGS="-Demacs_echo=c_emacs_echo
 *   -Demacs_close_minibuffer=c_emacs_close_minibuffer
 *   -Demacs_prompt_set_completions=c_emacs_prompt_set_completions
 *   -Demacs_prompt=c_emacs_prompt -Demacs_isearch_exit=c_emacs_isearch_exit
 *   -Demacs_build_ui=c_emacs_build_ui -Demacs_handle_key=c_emacs_handle_key"
 *   EXTRA_LDFLAGS="-Wl,--wrap=editor_set_tab_mode -Wl,--wrap=editor_mode_goto_line
 *   -Wl,--wrap=editor_mode_align_text -Wl,--wrap=editor_mode_toggle_wrap
 *   -Wl,--wrap=editor_close_tab -Wl,--wrap=editor_split_tab
 *   -Wl,--wrap=editor_close_other_views -Wl,--wrap=editor_toggle_line_numbers
 *   -Wl,--wrap=editor_save_current_force -Wl,--wrap=editor_save_tab_as
 *   -Wl,--wrap=editor_modes_step_tab -Wl,--wrap=editor_mode_format_paragraph
 *   -Wl,--wrap=editor_mode_change_case -Wl,--wrap=editor_mode_replace
 *   -Wl,--wrap=editor_mode_message -Wl,--wrap=editor_open_buffer
 *   -Wl,--wrap=editor_modes_update_status -Wl,--wrap=gtk_text_view_scroll_to_iter
 *   -Wl,--wrap=gtk_text_view_scroll_mark_onscreen -Wl,--wrap=gtk_adjustment_set_value"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "editor/editor_watch.h"
#include "gtk_side.h"
#include <glib/gstdio.h>
#include <math.h>
#include <string.h>

void c_emacs_echo(EditorTab* tab, const gchar* msg);
void c_emacs_close_minibuffer(EditorTab* tab);
void c_emacs_prompt_set_completions(EditorTab* tab, GPtrArray* candidates, gboolean last_word);
void c_emacs_prompt(EditorTab* tab, const gchar* prompt, const gchar* initial, EmacsPromptFunc cb, gchar* data);
void c_emacs_isearch_exit(EditorTab* tab, gboolean accept);
void c_emacs_build_ui(EditorTab* tab, EditorModeState* st);
gboolean c_emacs_handle_key(EditorTab* tab, EditorModeState* st, guint keyval, GdkModifierType state);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static AppData* app;
static EditorTab tab;
static EditorModeState st;
static GtkWidget* win;
static gchar* side_dir; /* this side's own directory (the file f.txt) */
static guint64 mtime = 1000000;

static const gchar* tab_id(EditorTab* t) {
    return t == &tab ? "t0" : t == NULL ? "null" : "?";
}

static gchar* rel(const gchar* path) {
    if (path == NULL) return g_strdup("(null)");
    return g_str_has_prefix(path, gtk_side_dir) ? g_strdup(path + strlen(gtk_side_dir)) : g_strdup(path);
}

void __wrap_editor_set_tab_mode(AppData* a, EditorTab* t, EditorMode mode);
void __wrap_editor_set_tab_mode(AppData* a, EditorTab* t, EditorMode mode) {
    (void)a;
    g_string_append_printf(events, "[set mode %s %d]", tab_id(t), mode);
    t->mode = mode;
}

void __wrap_editor_mode_goto_line(EditorTab* t, gint line);
void __wrap_editor_mode_goto_line(EditorTab* t, gint line) {
    g_string_append_printf(events, "[goto %s %d]", tab_id(t), line);
}

void __wrap_editor_mode_align_text(EditorTab* t, GtkJustification just, gint width);
void __wrap_editor_mode_align_text(EditorTab* t, GtkJustification just, gint width) {
    g_string_append_printf(events, "[align %s %d %d]", tab_id(t), just, width);
}

gboolean __wrap_editor_mode_toggle_wrap(EditorTab* t);
gboolean __wrap_editor_mode_toggle_wrap(EditorTab* t) {
    gboolean r = gtk_side_pick(2);
    g_string_append_printf(events, "[wrap %s -> %d]", tab_id(t), r);
    return r;
}

void __wrap_editor_close_tab(AppData* a, EditorTab* t);
void __wrap_editor_close_tab(AppData* a, EditorTab* t) {
    (void)a;
    g_string_append_printf(events, "[close %s]", tab_id(t));
}

void __wrap_editor_split_tab(AppData* a, EditorTab* t, EditorMoveDirection dir);
void __wrap_editor_split_tab(AppData* a, EditorTab* t, EditorMoveDirection dir) {
    (void)a;
    g_string_append_printf(events, "[split %s %d]", tab_id(t), dir);
}

gint __wrap_editor_close_other_views(AppData* a, EditorTab* t);
gint __wrap_editor_close_other_views(AppData* a, EditorTab* t) {
    (void)a;
    g_string_append_printf(events, "[only %s]", tab_id(t));
    return 0;
}

void __wrap_editor_toggle_line_numbers(AppData* a, EditorTab* t);
void __wrap_editor_toggle_line_numbers(AppData* a, EditorTab* t) {
    (void)a;
    g_string_append_printf(events, "[numbers %s]", tab_id(t));
}

gboolean __wrap_editor_save_current_force(AppData* a);
gboolean __wrap_editor_save_current_force(AppData* a) {
    g_string_append_printf(events, "[save %s]", tab_id(a->last_focused_editor));
    if (gtk_side_pick(3) && a->last_focused_editor != NULL) {
        gtk_text_buffer_set_modified(a->last_focused_editor->buffer, FALSE);
    }
    return TRUE;
}

gboolean __wrap_editor_save_tab_as(AppData* a, EditorTab* t, const gchar* path);
gboolean __wrap_editor_save_tab_as(AppData* a, EditorTab* t, const gchar* path) {
    (void)a;
    gchar* r = rel(path);
    g_string_append_printf(events, "[save as %s '%s']", tab_id(t), r);
    g_free(r);
    return gtk_side_pick(2);
}

void __wrap_editor_modes_step_tab(EditorTab* t, gint step);
void __wrap_editor_modes_step_tab(EditorTab* t, gint step) {
    g_string_append_printf(events, "[step %s %d]", tab_id(t), step);
}

void __wrap_editor_mode_format_paragraph(EditorTab* t, gint width);
void __wrap_editor_mode_format_paragraph(EditorTab* t, gint width) {
    g_string_append_printf(events, "[fill %s %d]", tab_id(t), width);
}

void __wrap_editor_mode_change_case(EditorTab* t, gint mode);
void __wrap_editor_mode_change_case(EditorTab* t, gint mode) {
    g_string_append_printf(events, "[case %s %d]", tab_id(t), mode);
}

gint __wrap_editor_mode_replace(EditorTab* t, const gchar* query, const gchar* replacement, gboolean all);
gint __wrap_editor_mode_replace(EditorTab* t, const gchar* query, const gchar* replacement, gboolean all) {
    gint n = gtk_side_pick(4);
    g_string_append_printf(events, "[replace %s '%s' '%s' %d -> %d]", tab_id(t), query != NULL ? query : "(null)",
                           replacement != NULL ? replacement : "(null)", all, n);
    return n;
}

void __wrap_editor_mode_message(EditorTab* t, const gchar* msg);
void __wrap_editor_mode_message(EditorTab* t, const gchar* msg) {
    g_string_append_printf(events, "[message %s '%s']", tab_id(t), msg != NULL ? msg : "(null)");
}

EditorTab* __wrap_editor_open_buffer(AppData* a, const gchar* name, EditorMode mode);
EditorTab* __wrap_editor_open_buffer(AppData* a, const gchar* name, EditorMode mode) {
    (void)a;
    g_string_append_printf(events, "[open buffer '%s' %d]", name, mode);
    return NULL;
}

void __wrap_editor_modes_update_status(EditorTab* t);
void __wrap_editor_modes_update_status(EditorTab* t) {
    g_string_append_printf(events, "[status %s]", tab_id(t));
}

void __real_gtk_text_view_scroll_to_iter(GtkTextView* v, GtkTextIter* it, gdouble margin, gboolean use_align,
                                         gdouble xa, gdouble ya);
void __wrap_gtk_text_view_scroll_to_iter(GtkTextView* v, GtkTextIter* it, gdouble margin, gboolean use_align,
                                         gdouble xa, gdouble ya);
void __wrap_gtk_text_view_scroll_to_iter(GtkTextView* v, GtkTextIter* it, gdouble margin, gboolean use_align,
                                         gdouble xa, gdouble ya) {
    g_string_append_printf(events, "[scroll to %d %.2f %d %.2f %.2f]", gtk_text_iter_get_offset(it), margin, use_align,
                           xa, ya);
    __real_gtk_text_view_scroll_to_iter(v, it, margin, use_align, xa, ya);
}

void __real_gtk_text_view_scroll_mark_onscreen(GtkTextView* v, GtkTextMark* mark);
void __wrap_gtk_text_view_scroll_mark_onscreen(GtkTextView* v, GtkTextMark* mark);
void __wrap_gtk_text_view_scroll_mark_onscreen(GtkTextView* v, GtkTextMark* mark) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(gtk_text_view_get_buffer(v), &it, mark);
    g_string_append_printf(events, "[onscreen %d]", gtk_text_iter_get_offset(&it));
    __real_gtk_text_view_scroll_mark_onscreen(v, mark);
}

void __real_gtk_adjustment_set_value(GtkAdjustment* adj, gdouble value);
void __wrap_gtk_adjustment_set_value(GtkAdjustment* adj, gdouble value);
void __wrap_gtk_adjustment_set_value(GtkAdjustment* adj, gdouble value) {
    if (tab.scroll != NULL && adj == gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(tab.scroll))) {
        /* the value depends on the layout's progress: only a page's
         * direction (C-v / M-v) */
        gdouble d = value - gtk_adjustment_get_value(adj), page = gtk_adjustment_get_page_size(adj);
        if (page > 0 && fabs(fabs(d) - page) < 0.01) g_string_append_printf(events, "[vscroll page %c]", d > 0 ? '+' : '-');
        else g_string_append(events, "[vscroll]");
    }
    __real_gtk_adjustment_set_value(adj, value);
}

static void on_answer(EditorTab* t, const gchar* text, gchar* data) {
    g_string_append_printf(events, "[answer %s '%s' '%s']", tab_id(t), text != NULL ? text : "(null)",
                           data != NULL ? data : "(null)");
    /* sometimes another prompt from the callback */
    if (gtk_side_pick(4) == 0) CALL(emacs_prompt)(t, "Again: ", "x", on_answer, g_strdup("again"));
}

static const gchar* const NAMES[] = {"notes.txt", "a.org", "main.c", NULL};
static const gchar* const LINES[] = {"foo bar baz", "  indented line", "", "x", "* Heading", "** TODO Sub :tag:",
                                     "- [ ] item", "café É ＷＩＤＥ", "Foo FOO foo", "aaa aaa aaa",
                                     "the quick brown fox", "tab\there", "#+STARTUP: content"};
static const gchar* const MX[] = {
    "dunnet", "org-mode", "text-mode", "Org-Mode", "goto-line", "query-replace", "fill-paragraph", "save-buffer",
    "revert-buffer", "auto-revert-mode", "write-file", "set-justification-center", "set-justification-left",
    "set-justification-right", "set-justification-full", "org-cycle", "org-todo", "org-nosuch", "visual-line-mode",
    "toggle-truncate-lines", "display-line-numbers-mode", "undo", "redo", "  undo  ", "nosuch", "", "lsp-rename",
    "lsp-format-buffer", "imenu-list", "flymake-show-buffer-diagnostics", "revert-buffer-x", "xundo",
    "lsp-execute-code-action", "org-show-all", "ORG-TODO"};
static const gchar* const ANSWERS[] = {"", "y", "Y", "  yes", "n", "no", " \ty", "12", "0", "-3", "abc", "out.txt",
                                       "foo", "bar", "a b"};
static const gchar* const TYPED[] = {"o", "f", "F", "a", " ", "x", "é", "org-", "set-j", "s", "lsp-f", "zz", "re",
                                     "", "u"};
static const gchar* const CANDIDATES[] = {"alpha", "alpine", "beta", "al", "work", "home", "été", "étage"};

typedef struct {
    guint keyval;
    GdkModifierType mods;
} Combo;
#define A GDK_ALT_MASK
#define S GDK_SHIFT_MASK
#define K GDK_CONTROL_MASK
static const Combo COMBOS[] = {
    {GDK_KEY_g, K}, {GDK_KEY_G, K}, {GDK_KEY_x, K}, {GDK_KEY_x, K}, {GDK_KEY_X, K}, {GDK_KEY_g, A},
    {GDK_KEY_h, K}, {GDK_KEY_period, 0}, {GDK_KEY_s, K}, {GDK_KEY_S, K}, {GDK_KEY_w, K}, {GDK_KEY_u, 0},
    {GDK_KEY_U, 0}, {GDK_KEY_h, 0}, {GDK_KEY_c, K}, {GDK_KEY_2, 0}, {GDK_KEY_3, 0}, {GDK_KEY_0, 0},
    {GDK_KEY_1, 0}, {GDK_KEY_o, 0}, {GDK_KEY_Right, K}, {GDK_KEY_Left, K}, {GDK_KEY_f, K}, {GDK_KEY_f, 0},
    {GDK_KEY_2, K}, {GDK_KEY_g, 0}, {GDK_KEY_i, 0}, {GDK_KEY_s, 0}, {GDK_KEY_n, 0}, {GDK_KEY_p, 0},
    {GDK_KEY_G, 0}, {GDK_KEY_Left, 0}, {GDK_KEY_Right, 0}, {GDK_KEY_Up, 0}, {GDK_KEY_Down, 0},
    {GDK_KEY_Home, 0}, {GDK_KEY_End, 0}, {GDK_KEY_Left, S}, {GDK_KEY_b, K}, {GDK_KEY_n, K}, {GDK_KEY_p, K},
    {GDK_KEY_f, A}, {GDK_KEY_b, A}, {GDK_KEY_a, K}, {GDK_KEY_e, K}, {GDK_KEY_E, K}, {GDK_KEY_period, A},
    {GDK_KEY_question, A}, {GDK_KEY_slash, A}, {GDK_KEY_i, A | K}, {GDK_KEY_comma, A}, {GDK_KEY_comma, A | K},
    {GDK_KEY_less, A}, {GDK_KEY_greater, A}, {GDK_KEY_v, K}, {GDK_KEY_v, A}, {GDK_KEY_l, K}, {GDK_KEY_l, K},
    {GDK_KEY_space, K}, {GDK_KEY_space, K}, {GDK_KEY_at, K}, {GDK_KEY_w, A}, {GDK_KEY_y, K}, {GDK_KEY_k, K},
    {GDK_KEY_d, K}, {GDK_KEY_d, A}, {GDK_KEY_BackSpace, A}, {GDK_KEY_Delete, A}, {GDK_KEY_slash, K},
    {GDK_KEY_underscore, K}, {GDK_KEY_underscore, K | S}, {GDK_KEY_underscore, A}, {GDK_KEY_r, K},
    {GDK_KEY_R, K}, {GDK_KEY_percent, A}, {GDK_KEY_5, A | S}, {GDK_KEY_5, A}, {GDK_KEY_q, A}, {GDK_KEY_u, A},
    {GDK_KEY_l, A}, {GDK_KEY_c, A}, {GDK_KEY_x, A}, {GDK_KEY_X, A}, {GDK_KEY_Control_L, K},
    {GDK_KEY_Shift_L, S}, {GDK_KEY_Alt_L, A}, {GDK_KEY_ISO_Level3_Shift, 0}, {GDK_KEY_Hyper_R, 0},
    {GDK_KEY_a, 0}, {GDK_KEY_Return, 0}, {GDK_KEY_v, A | K}, {GDK_KEY_h, A | K}, {GDK_KEY_x, 0}};
static const Combo MB_KEYS[] = {
    {GDK_KEY_s, K}, {GDK_KEY_S, K}, {GDK_KEY_r, K}, {GDK_KEY_w, K}, {GDK_KEY_g, K}, {GDK_KEY_G, K},
    {GDK_KEY_Escape, 0}, {GDK_KEY_BackSpace, 0}, {GDK_KEY_BackSpace, K}, {GDK_KEY_BackSpace, A},
    {GDK_KEY_Return, 0}, {GDK_KEY_KP_Enter, 0}, {GDK_KEY_Left, 0}, {GDK_KEY_Right, 0}, {GDK_KEY_Up, 0},
    {GDK_KEY_Down, 0}, {GDK_KEY_Home, 0}, {GDK_KEY_End, 0}, {GDK_KEY_Page_Up, 0}, {GDK_KEY_Page_Down, 0},
    {GDK_KEY_Tab, 0}, {GDK_KEY_Tab, K}, {GDK_KEY_Tab, A}, {GDK_KEY_ISO_Left_Tab, S}, {GDK_KEY_KP_Tab, 0},
    {GDK_KEY_x, K}, {GDK_KEY_x, A}, {GDK_KEY_f, K}, {GDK_KEY_a, 0}, {GDK_KEY_Shift_L, S},
    {GDK_KEY_Control_L, K}, {GDK_KEY_space, K}, {GDK_KEY_less, A}};
#undef A
#undef S
#undef K

static void classes_of(GString* s, GtkWidget* w) {
    gchar** classes = gtk_widget_get_css_classes(w);
    for (gchar** p = classes; *p != NULL; p++) g_string_append_printf(s, " .%s", *p);
    g_strfreev(classes);
}

static void label_dump(GString* s, const gchar* what, GtkWidget* l) {
    g_string_append_printf(s, "\n  %s vis %d '%s'", what, gtk_widget_get_visible(l), gtk_label_get_label(GTK_LABEL(l)));
    classes_of(s, l);
}

static void tag_dump(GString* s, const gchar* name) {
    GtkTextBuffer* b = tab.buffer;
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), name);
    g_string_append_printf(s, "\n  tag %s", name);
    if (t == NULL) {
        g_string_append(s, " none");
        return;
    }
    GdkRGBA* rgba = NULL;
    g_object_get(t, "background-rgba", &rgba, NULL);
    gchar* bg = rgba != NULL ? gdk_rgba_to_string(rgba) : NULL;
    if (rgba != NULL) gdk_rgba_free(rgba);
    g_string_append_printf(s, " prio %d/%d bg %s:", gtk_text_tag_get_priority(t),
                           gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(b)), bg != NULL ? bg : "-");
    g_free(bg);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(b, &it);
    do {
        if (gtk_text_iter_starts_tag(&it, t)) g_string_append_printf(s, " [%d", gtk_text_iter_get_offset(&it));
        if (gtk_text_iter_ends_tag(&it, t)) g_string_append_printf(s, " %d]", gtk_text_iter_get_offset(&it));
    } while (gtk_text_iter_forward_char(&it));
    if (gtk_text_iter_ends_tag(&it, t)) g_string_append_printf(s, " %d]", gtk_text_iter_get_offset(&it));
}

typedef struct {
    gchar* query;
    gint ms, me;
    gboolean has, failing, wrapped, forward;
} Step;

static void state_dump(GString* s) {
    GtkTextBuffer* b = tab.buffer;
    GtkTextIter a, e, c, sb;
    gtk_text_buffer_get_bounds(b, &a, &e);
    gchar* text = gtk_text_buffer_get_slice(b, &a, &e, TRUE);
    gtk_text_buffer_get_iter_at_mark(b, &c, gtk_text_buffer_get_insert(b));
    gtk_text_buffer_get_iter_at_mark(b, &sb, gtk_text_buffer_get_selection_bound(b));
    g_string_append_printf(s, "\ntext <%s>\ncursor %d sel %d modified %d undo %d redo %d mode %d", text,
                           gtk_text_iter_get_offset(&c), gtk_text_iter_get_offset(&sb),
                           gtk_text_buffer_get_modified(b), gtk_text_buffer_get_can_undo(b),
                           gtk_text_buffer_get_can_redo(b), tab.mode);
    g_free(text);
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
    g_string_append_printf(s, "\nfocus view %d entry %d wrap %d", focus == tab.view,
                           focus != NULL && (focus == st.emacs_mb_entry || gtk_widget_is_ancestor(focus, st.emacs_mb_entry)),
                           gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(tab.view)));
    tag_dump(s, "emacs_isearch");
    tag_dump(s, "emacs_isearch_lazy");
    if (st.emacs_box != NULL) {
        label_dump(s, "status", st.emacs_ml_status);
        label_dump(s, "bufname", st.emacs_ml_bufname);
        label_dump(s, "modes", st.emacs_ml_modes);
        label_dump(s, "pos", st.emacs_ml_pos);
        label_dump(s, "linecol", st.emacs_ml_linecol);
        label_dump(s, "vc", st.emacs_ml_vc);
        label_dump(s, "prompt", st.emacs_mb_prompt);
        label_dump(s, "echo", st.emacs_mb_echo);
        const gchar* q = g_object_get_data(G_OBJECT(st.emacs_mb_entry), "isearch-query");
        g_string_append_printf(s, "\n  entry vis %d '%s' pos %d query '%s'", gtk_widget_get_visible(st.emacs_mb_entry),
                               gtk_editable_get_text(GTK_EDITABLE(st.emacs_mb_entry)),
                               gtk_editable_get_position(GTK_EDITABLE(st.emacs_mb_entry)), q != NULL ? q : "(null)");
    }
    gint mark = -1;
    if (st.emacs_mark != NULL) {
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_mark(b, &it, st.emacs_mark);
        mark = gtk_text_iter_get_offset(&it);
        g_string_append_printf(s, "\nmark named %d left %d", gtk_text_mark_get_name(st.emacs_mark) != NULL &&
                                                                 strcmp(gtk_text_mark_get_name(st.emacs_mark), "emacs_mark") == 0,
                               gtk_text_mark_get_left_gravity(st.emacs_mark));
    }
    g_string_append_printf(s,
                           "\nprefix %d mini %d mark_active %d mark %d last '%s' qr '%s' '%s' diag %d"
                           "\nis origin %d ms %d me %d has %d failing %d wrapped %d forward %d setting %d",
                           st.emacs_prefix, st.emacs_mini_mode, st.emacs_mark_active, mark,
                           st.emacs_last_search != NULL ? st.emacs_last_search : "(null)",
                           st.emacs_qr_find != NULL ? st.emacs_qr_find : "(null)",
                           st.emacs_qr_rep != NULL ? st.emacs_qr_rep : "(null)", st.diag_shown, st.emacs_is_origin,
                           st.emacs_is_ms, st.emacs_is_me, st.emacs_is_has, st.emacs_is_failing, st.emacs_is_wrapped,
                           st.emacs_is_forward, st.emacs_is_setting);
    g_string_append_printf(s, "\nsteps %d:", st.emacs_is_steps != NULL ? (gint)st.emacs_is_steps->len : -1);
    if (st.emacs_is_steps != NULL) {
        g_string_append_printf(s, " size %u", g_array_get_element_size(st.emacs_is_steps));
        for (guint i = 0; i < st.emacs_is_steps->len; i++) {
            Step* p = &g_array_index(st.emacs_is_steps, Step, i);
            g_string_append_printf(s, " <'%s' %d %d %d %d %d %d>", p->query, p->ms, p->me, p->has, p->failing,
                                   p->wrapped, p->forward);
        }
    }
    g_string_append_printf(s, "\ncb %d data '%s' word %d uarg %d setmark %d recenter %d revert %d completions",
                           st.emacs_prompt_cb != NULL, st.emacs_prompt_data != NULL ? st.emacs_prompt_data : "(null)",
                           st.emacs_complete_word, st.emacs_universal_arg, st.emacs_last_set_mark,
                           st.emacs_recenter_step, st.emacs_auto_revert);
    if (st.emacs_completions == NULL) g_string_append(s, " (null)");
    else {
        for (guint i = 0; i < st.emacs_completions->len; i++) {
            g_string_append_printf(s, " <%s>", (const gchar*)g_ptr_array_index(st.emacs_completions, i));
        }
    }
    g_string_append_printf(s, "\nlast focused %s\n%s", tab_id(app->last_focused_editor), events->str);
    g_string_truncate(events, 0);
}

/* The record without this side's directory */
static gchar* norm(const gchar* text) {
    gchar** parts = g_strsplit(text, side_dir, -1);
    gchar* r = g_strjoinv("<dir>", parts);
    g_strfreev(parts);
    return r;
}

static void write_file(const gchar* path, const gchar* text) {
    g_file_set_contents(path, text, -1, NULL);
    mtime += 10;
    GFile* f = g_file_new_for_path(path);
    g_file_set_attribute_uint64(f, G_FILE_ATTRIBUTE_TIME_MODIFIED, mtime, G_FILE_QUERY_INFO_NONE, NULL, NULL);
    g_object_unref(f);
}

static void move_cursor(void) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(tab.buffer, &it, gtk_side_pick(gtk_text_buffer_get_char_count(tab.buffer) + 1));
    gtk_text_buffer_place_cursor(tab.buffer, &it);
}

/* Feed the key controller of the minibuffer entry */
static gboolean entry_key(guint keyval, GdkModifierType mods) {
    GListModel* ctrls = gtk_widget_observe_controllers(st.emacs_mb_entry);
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
    return r;
}

static const gchar* answer_for_mode(void) {
    switch (st.emacs_mini_mode) {
    case EMACS_MINI_MX: return MX[gtk_side_pick(G_N_ELEMENTS(MX))];
    case EMACS_MINI_ISEARCH_FWD:
    case EMACS_MINI_ISEARCH_BWD: return TYPED[gtk_side_pick(G_N_ELEMENTS(TYPED))];
    default: return ANSWERS[gtk_side_pick(G_N_ELEMENTS(ANSWERS))];
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    app = g_new0(AppData, 1);
    side_dir = g_build_filename(gtk_side_dir, C ? "side0" : "side1", NULL);
    g_mkdir_with_parents(side_dir, 0700);
    gchar* file = g_build_filename(side_dir, "f.txt", NULL);
    for (guint round = 0; round < rounds; round++) {
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 600, 400);
        app->window = GTK_WINDOW(win);
        GtkWidget* outer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_window_set_child(GTK_WINDOW(win), outer);
        write_file(file, "on disk\nsecond line\n");
        GtkTextBuffer* buffer = gtk_text_buffer_new(NULL);
        GString* text = g_string_new(NULL);
        gint n = gtk_side_pick(10);
        for (gint i = 0; i < n; i++) {
            if (i > 0) g_string_append_c(text, '\n');
            g_string_append(text, LINES[gtk_side_pick(G_N_ELEMENTS(LINES))]);
        }
        gtk_text_buffer_set_text(buffer, text->str, -1);
        g_string_free(text, TRUE);
        const gchar* name = NAMES[gtk_side_pick(G_N_ELEMENTS(NAMES))];
        gint pk = gtk_side_pick(3);
        const gchar* path = pk == 0 ? NULL : pk == 1 ? file : "/nonexistent/dir/g.txt";
        memset(&tab, 0, sizeof tab);
        memset(&st, 0, sizeof st);
        tab.app = app;
        tab.name = g_strdup(name);
        tab.path = g_strdup(path);
        tab.is_buffer = gtk_side_pick(4) == 0;
        tab.mode = gtk_side_pick(3) == 0 ? EDITOR_MODE_ORGMODE : EDITOR_MODE_EMACS;
        tab.mode_state = &st;
        tab.buffer = buffer;
        st.tab = &tab;
        st.app = app;
        tab.view = gtk_text_view_new_with_buffer(buffer);
        tab.scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(tab.scroll), tab.view);
        gtk_widget_set_size_request(tab.scroll, 300, 60);
        gtk_box_append(GTK_BOX(outer), tab.scroll);
        CALL(emacs_build_ui)(&tab, &st);
        gtk_box_append(GTK_BOX(outer), st.emacs_box);
        app->editors = g_list_append(app->editors, &tab);
        gtk_window_present(GTK_WINDOW(win));
        for (gint i = 0; i < 400 && !gtk_window_is_active(GTK_WINDOW(win)); i++) gtk_side_wait(win, 5);
        gtk_side_wait(win, 20);
        gtk_text_buffer_remove_selection_clipboard(buffer, gtk_widget_get_primary_clipboard(tab.view));
        gtk_widget_grab_focus(tab.view);
        move_cursor();
        GString* s = g_string_new(NULL);
        gchar* tree = widget_dump(outer);
        g_string_append_printf(s, "round %u name %s path %d\n%s", round, name != NULL ? name : "-", pk, tree);
        g_free(tree);
        state_dump(s);
        gchar* rec = norm(s->str);
        gtk_side_record("start", rec);
        g_free(rec);
        g_string_truncate(s, 0);
        gint steps = 5 + gtk_side_pick(40);
        for (gint step = 0; step < steps; step++) {
            gint what = gtk_side_pick(38);
            if (path != NULL && pk == 1 && what == 31) what = 35; /* the file more often */
            if (what >= 30 && what <= 31 && gtk_side_pick(2)) what = 12; /* more searches */
            g_string_append_printf(s, "step %d:", what);
            if (what <= 11) {
                gint times = 1 + gtk_side_pick(3);
                for (gint k = 0; k < times; k++) {
                    Combo c = COMBOS[gtk_side_pick(G_N_ELEMENTS(COMBOS))];
                    gboolean r = CALL(emacs_handle_key)(&tab, &st, c.keyval, c.mods);
                    g_string_append_printf(s, " key %s %d -> %d", gdk_keyval_name(c.keyval), c.mods, r);
                }
            } else if (what <= 13) {
                /* a search: C-s / C-r, a query likely found, then search
                 * keys (repeat, DEL, C-w, C-g, RET) and characters */
                static const gchar* const QUERIES[] = {"o", "a", "foo", "Foo", "ba", "aa", "x", " ", "é", "fo", "e"};
                static const Combo SEARCH_KEYS[] = {
                    {GDK_KEY_s, GDK_CONTROL_MASK}, {GDK_KEY_s, GDK_CONTROL_MASK}, {GDK_KEY_r, GDK_CONTROL_MASK},
                    {GDK_KEY_r, GDK_CONTROL_MASK}, {GDK_KEY_BackSpace, 0},         {GDK_KEY_BackSpace, 0},
                    {GDK_KEY_w, GDK_CONTROL_MASK}, {GDK_KEY_g, GDK_CONTROL_MASK}, {GDK_KEY_Return, 0},
                    {GDK_KEY_o, 0},                {GDK_KEY_Right, 0},            {GDK_KEY_f, GDK_CONTROL_MASK}};
                gboolean fwd = gtk_side_pick(2);
                gboolean r = CALL(emacs_handle_key)(&tab, &st, fwd ? GDK_KEY_s : GDK_KEY_r, GDK_CONTROL_MASK);
                const gchar* typed = gtk_side_pick(4) == 0 ? "" : QUERIES[gtk_side_pick(G_N_ELEMENTS(QUERIES))];
                for (const gchar* p = typed; *p != '\0'; p = g_utf8_next_char(p)) {
                    gint pos = -1;
                    gtk_editable_insert_text(GTK_EDITABLE(st.emacs_mb_entry), p, (gint)(g_utf8_next_char(p) - p), &pos);
                }
                g_string_append_printf(s, " search %d -> %d typed '%s'", fwd, r, typed);
                gint times = gtk_side_pick(6);
                for (gint k = 0; k < times; k++) {
                    Combo c = SEARCH_KEYS[gtk_side_pick(G_N_ELEMENTS(SEARCH_KEYS))];
                    if (c.keyval == GDK_KEY_o) {
                        gint pos = -1;
                        gtk_editable_insert_text(GTK_EDITABLE(st.emacs_mb_entry), "o", 1, &pos);
                        g_string_append(s, " +o");
                    } else {
                        gboolean rk = entry_key(c.keyval, c.mods);
                        g_string_append_printf(s, " mb key %s %d -> %d", gdk_keyval_name(c.keyval), c.mods, rk);
                    }
                }
            } else if (what <= 18) {
                gint times = 1 + gtk_side_pick(3);
                for (gint k = 0; k < times; k++) {
                    Combo c = MB_KEYS[gtk_side_pick(G_N_ELEMENTS(MB_KEYS))];
                    gboolean r = entry_key(c.keyval, c.mods);
                    g_string_append_printf(s, " mb key %s %d -> %d", gdk_keyval_name(c.keyval), c.mods, r);
                }
            } else if (what <= 20) {
                const gchar* typed = TYPED[gtk_side_pick(G_N_ELEMENTS(TYPED))];
                if (gtk_side_pick(2)) {
                    gint pos = -1;
                    gtk_editable_insert_text(GTK_EDITABLE(st.emacs_mb_entry), typed, -1, &pos);
                } else {
                    gtk_editable_set_text(GTK_EDITABLE(st.emacs_mb_entry), typed);
                }
                g_string_append_printf(s, " typed '%s'", typed);
            } else if (what <= 23) {
                /* the minibuffer opened if closed (M-x, M-g g, M-%, C-x C-w) */
                if (st.emacs_mini_mode == EMACS_MINI_NONE) {
                    static const Combo OPEN[] = {{GDK_KEY_x, GDK_ALT_MASK}, {GDK_KEY_percent, GDK_ALT_MASK}};
                    gint o = gtk_side_pick(4);
                    if (o < 2) CALL(emacs_handle_key)(&tab, &st, OPEN[o].keyval, OPEN[o].mods);
                    else if (o == 2) {
                        CALL(emacs_handle_key)(&tab, &st, GDK_KEY_g, GDK_ALT_MASK);
                        CALL(emacs_handle_key)(&tab, &st, GDK_KEY_g, 0);
                    } else {
                        CALL(emacs_handle_key)(&tab, &st, GDK_KEY_x, GDK_CONTROL_MASK);
                        CALL(emacs_handle_key)(&tab, &st, GDK_KEY_w, GDK_CONTROL_MASK);
                    }
                    g_string_append_printf(s, " opened %d", o);
                }
                const gchar* answer = answer_for_mode();
                gtk_editable_set_text(GTK_EDITABLE(st.emacs_mb_entry), answer);
                g_signal_emit_by_name(st.emacs_mb_entry, "activate");
                g_string_append_printf(s, " activate '%s'", answer);
            } else if (what == 24) {
                static const gchar* const DATA[] = {NULL, "d1", ""};
                const gchar* d = DATA[gtk_side_pick(G_N_ELEMENTS(DATA))];
                const gchar* initial = gtk_side_pick(3) == 0 ? NULL : "init";
                CALL(emacs_prompt)(&tab, "Question? ", initial, gtk_side_pick(5) == 0 ? NULL : on_answer, g_strdup(d));
                g_string_append_printf(s, " prompt '%s' '%s'", initial != NULL ? initial : "(null)", d != NULL ? d : "(null)");
                gint c = gtk_side_pick(3);
                if (c > 0) {
                    GPtrArray* cands = g_ptr_array_new_with_free_func(g_free);
                    gint m = gtk_side_pick(G_N_ELEMENTS(CANDIDATES) + 1);
                    for (gint i = 0; i < m; i++) g_ptr_array_add(cands, g_strdup(CANDIDATES[gtk_side_pick(G_N_ELEMENTS(CANDIDATES))]));
                    if (gtk_side_pick(6) == 0) {
                        for (gint i = 0; i < 35; i++) g_ptr_array_add(cands, g_strdup_printf("al%02d", i));
                    }
                    CALL(emacs_prompt_set_completions)(&tab, cands, c == 2);
                    g_string_append_printf(s, " completions %d %d", (gint)cands->len, c == 2);
                }
            } else if (what == 25) {
                static const gchar* const MSGS[] = {"hello", "", "two\nlines", NULL};
                const gchar* m = MSGS[gtk_side_pick(G_N_ELEMENTS(MSGS))];
                EditorTab* target = gtk_side_pick(6) == 0 ? NULL : &tab;
                if (gtk_side_pick(4) == 0) gtk_widget_add_css_class(st.emacs_mb_echo, "editor-diag-error");
                st.diag_shown = TRUE;
                CALL(emacs_echo)(target, m);
                g_string_append_printf(s, " echo %s %s", tab_id(target), m != NULL ? m : "(null)");
            } else if (what == 26) {
                gboolean acc = gtk_side_pick(2);
                CALL(emacs_isearch_exit)(&tab, acc);
                g_string_append_printf(s, " isearch exit %d", acc);
            } else if (what == 27) {
                CALL(emacs_close_minibuffer)(&tab);
                g_string_append(s, " close minibuffer");
            } else if (what == 28) {
                st.emacs_universal_arg = gtk_side_pick(2);
                st.emacs_last_set_mark = gtk_side_pick(2);
                g_string_append(s, " flags");
            } else if (what == 29) {
                gtk_text_buffer_set_modified(tab.buffer, !gtk_text_buffer_get_modified(tab.buffer));
                if (gtk_side_pick(3) == 0) tab.mode = tab.mode == EDITOR_MODE_EMACS ? EDITOR_MODE_ORGMODE : EDITOR_MODE_EMACS;
                g_string_append(s, " modified flipped");
            } else if (what == 32 || what == 37) {
                /* a prefix and its second key */
                static const Combo PREFIX[] = {{GDK_KEY_x, GDK_CONTROL_MASK}, {GDK_KEY_x, GDK_CONTROL_MASK},
                                               {GDK_KEY_g, GDK_ALT_MASK}, {GDK_KEY_h, GDK_CONTROL_MASK}};
                static const Combo SECOND[] = {
                    {GDK_KEY_s, GDK_CONTROL_MASK}, {GDK_KEY_S, GDK_CONTROL_MASK}, {GDK_KEY_w, GDK_CONTROL_MASK},
                    {GDK_KEY_u, 0}, {GDK_KEY_h, 0}, {GDK_KEY_c, GDK_CONTROL_MASK}, {GDK_KEY_2, 0}, {GDK_KEY_3, 0},
                    {GDK_KEY_0, 0}, {GDK_KEY_1, 0}, {GDK_KEY_2, GDK_CONTROL_MASK}, {GDK_KEY_3, GDK_ALT_MASK},
                    {GDK_KEY_0, GDK_ALT_MASK}, {GDK_KEY_0, GDK_CONTROL_MASK}, {GDK_KEY_1, GDK_ALT_MASK},
                    {GDK_KEY_o, 0}, {GDK_KEY_Right, 0}, {GDK_KEY_Left, GDK_CONTROL_MASK}, {GDK_KEY_f, GDK_CONTROL_MASK},
                    {GDK_KEY_z, 0}, {GDK_KEY_g, 0}, {GDK_KEY_i, 0}, {GDK_KEY_n, 0}, {GDK_KEY_p, 0}, {GDK_KEY_P, 0},
                    {GDK_KEY_period, 0}, {GDK_KEY_comma, 0}, {GDK_KEY_k, 0}, {GDK_KEY_h, GDK_CONTROL_MASK},
                    {GDK_KEY_x, GDK_ALT_MASK}, {GDK_KEY_g, GDK_CONTROL_MASK}, {GDK_KEY_ISO_Level3_Shift, 0},
                    {GDK_KEY_Hyper_R, 0}, {GDK_KEY_Shift_L, GDK_SHIFT_MASK}, {GDK_KEY_h, GDK_CONTROL_MASK | GDK_ALT_MASK}};
                Combo p = PREFIX[gtk_side_pick(G_N_ELEMENTS(PREFIX))];
                gboolean r1 = CALL(emacs_handle_key)(&tab, &st, p.keyval, p.mods);
                gint times = 1 + gtk_side_pick(2);
                g_string_append_printf(s, " prefix %s %d -> %d", gdk_keyval_name(p.keyval), p.mods, r1);
                for (gint k = 0; k < times; k++) {
                    Combo c = SECOND[gtk_side_pick(G_N_ELEMENTS(SECOND))];
                    gboolean r = CALL(emacs_handle_key)(&tab, &st, c.keyval, c.mods);
                    g_string_append_printf(s, " key %s %d -> %d", gdk_keyval_name(c.keyval), c.mods, r);
                }
            } else if (what == 33) {
                /* the mark set, then moves */
                static const Combo MOVES[] = {
                    {GDK_KEY_Left, 0}, {GDK_KEY_Right, 0}, {GDK_KEY_Up, 0}, {GDK_KEY_Down, 0}, {GDK_KEY_Home, 0},
                    {GDK_KEY_End, 0}, {GDK_KEY_End, GDK_SHIFT_MASK}, {GDK_KEY_e, GDK_CONTROL_MASK},
                    {GDK_KEY_f, GDK_ALT_MASK}, {GDK_KEY_b, GDK_ALT_MASK}, {GDK_KEY_w, GDK_ALT_MASK},
                    {GDK_KEY_w, GDK_CONTROL_MASK}, {GDK_KEY_y, GDK_CONTROL_MASK}, {GDK_KEY_space, GDK_CONTROL_MASK},
                    {GDK_KEY_g, GDK_CONTROL_MASK}, {GDK_KEY_Right, GDK_CONTROL_MASK}};
                st.emacs_last_set_mark = gtk_side_pick(3) == 0;
                gboolean r1 = CALL(emacs_handle_key)(&tab, &st, GDK_KEY_space, GDK_CONTROL_MASK);
                g_string_append_printf(s, " mark -> %d", r1);
                gint times = 1 + gtk_side_pick(3);
                for (gint k = 0; k < times; k++) {
                    Combo c = MOVES[gtk_side_pick(G_N_ELEMENTS(MOVES))];
                    gboolean r = CALL(emacs_handle_key)(&tab, &st, c.keyval, c.mods);
                    g_string_append_printf(s, " key %s %d -> %d", gdk_keyval_name(c.keyval), c.mods, r);
                }
            } else if (what == 34) {
                /* Tab completion in a prompt with candidates, or in M-x */
                static const gchar* const TEXTS[] = {"a", "al", "x h", "home:w", "é", "", "set-j", "org-", "zz",
                                                     "w", "a b:h", "ét", "al0"};
                if (st.emacs_mini_mode == EMACS_MINI_NONE) {
                    if (gtk_side_pick(2)) {
                        CALL(emacs_handle_key)(&tab, &st, GDK_KEY_x, GDK_ALT_MASK);
                    } else {
                        CALL(emacs_prompt)(&tab, "Q? ", "", on_answer, NULL);
                        GPtrArray* cands = g_ptr_array_new_with_free_func(g_free);
                        gint m = gtk_side_pick(G_N_ELEMENTS(CANDIDATES) + 1);
                        for (gint i = 0; i < m; i++) g_ptr_array_add(cands, g_strdup(CANDIDATES[gtk_side_pick(G_N_ELEMENTS(CANDIDATES))]));
                        if (gtk_side_pick(4) == 0) {
                            for (gint i = 0; i < 29 + gtk_side_pick(4); i++) g_ptr_array_add(cands, g_strdup_printf("al%02d", i));
                        }
                        CALL(emacs_prompt_set_completions)(&tab, cands, gtk_side_pick(2));
                    }
                }
                const gchar* t = TEXTS[gtk_side_pick(G_N_ELEMENTS(TEXTS))];
                gtk_editable_set_text(GTK_EDITABLE(st.emacs_mb_entry), t);
                gtk_editable_set_position(GTK_EDITABLE(st.emacs_mb_entry), 0);
                gboolean r = entry_key(GDK_KEY_Tab, 0);
                g_string_append_printf(s, " complete '%s' -> %d", t, r);
            } else if (what == 35) {
                /* the file on disk: recorded, changed, removed */
                gint d = gtk_side_pick(4);
                if (d == 0) editor_watch_record(&tab);
                if (d == 1) write_file(file, gtk_side_pick(2) ? "changed\n" : "on disk\nsecond line\n");
                if (d == 2) g_unlink(file);
                if (d == 3) {
                    write_file(file, "again\n");
                    editor_watch_record(&tab);
                }
                g_string_append_printf(s, " disk %d", d);
                /* then save or revert, and answer the question if one comes */
                gint act = gtk_side_pick(4);
                if (act == 1) {
                    CALL(emacs_handle_key)(&tab, &st, GDK_KEY_x, GDK_CONTROL_MASK);
                    CALL(emacs_handle_key)(&tab, &st, GDK_KEY_s, GDK_CONTROL_MASK);
                } else if (act >= 2) {
                    if (st.emacs_mini_mode != EMACS_MINI_NONE) CALL(emacs_close_minibuffer)(&tab);
                    CALL(emacs_handle_key)(&tab, &st, GDK_KEY_x, GDK_ALT_MASK);
                    gtk_editable_set_text(GTK_EDITABLE(st.emacs_mb_entry), act == 2 ? "revert-buffer" : "save-buffer");
                    g_signal_emit_by_name(st.emacs_mb_entry, "activate");
                }
                if (act > 0 && gtk_side_pick(2)) {
                    gtk_side_wait(win, 1);
                    if (st.emacs_mini_mode == EMACS_MINI_CALLBACK) {
                        const gchar* ans = gtk_side_pick(2) ? "y" : "n";
                        gtk_editable_set_text(GTK_EDITABLE(st.emacs_mb_entry), ans);
                        g_signal_emit_by_name(st.emacs_mb_entry, "activate");
                        g_string_append_printf(s, " answered %s", ans);
                    }
                }
                g_string_append_printf(s, " act %d", act);
            } else if (what == 36) {
                gboolean down = gtk_side_pick(2);
                gboolean r = CALL(emacs_handle_key)(&tab, &st, GDK_KEY_v, down ? GDK_CONTROL_MASK : GDK_ALT_MASK);
                g_string_append_printf(s, " page %d -> %d", down, r);
            } else {
                move_cursor();
                g_string_append(s, " moved");
            }
            gtk_side_wait(win, 1);
            state_dump(s);
            gchar* label = g_strdup_printf("round %u step %d", round, step);
            gchar* rec = norm(s->str);
            gtk_side_record(label, rec);
            g_free(rec);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 2);
        g_signal_handlers_disconnect_matched(buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &tab);
        g_free(tab.name);
        g_free(tab.path);
        g_free(st.emacs_last_search);
        g_free(st.emacs_qr_find);
        g_free(st.emacs_qr_rep);
        g_free(st.emacs_prompt_data);
        if (st.emacs_completions != NULL) g_ptr_array_unref(st.emacs_completions);
        if (st.emacs_is_steps != NULL) g_array_unref(st.emacs_is_steps);
        g_clear_pointer(&app->editors, g_list_free);
        app->last_focused_editor = NULL;
        g_object_unref(buffer);
    }
    g_free(file);
    g_free(side_dir);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_emacs", run);
}

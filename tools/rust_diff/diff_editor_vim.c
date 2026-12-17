/* Differential test of editor_vim (tools/rust_difftest.sh
 * src/editor/editor_vim.c), on the frame of gtk_side.h.
 *
 * Each round: one editor tab (a text view in a scrolled window in its window box, the status
 * line and command line of vim_build_ui() under it), sometimes a second
 * view of the same buffer (a split file: one shared engine), named like a
 * text or LaTeX file, with a path or not, random text. The bars' tree is
 * dumped at the start.
 *
 * Random steps:
 * - vim_handle_key() with Vim keys (motions, operators, Insert / Visual /
 *   Replace modes, counts, registers, macros, folds, z commands, Ctrl+W
 *   window commands, z scrolls, Ctrl+Space in Insert, the code navigation keys, :, /
 *   and ?), on either view;
 * - in the command line: text typed, its key controller fed (Tab and
 *   Shift+Tab completion, Up / Down / Ctrl+P / Ctrl+N history, Ctrl+R with
 *   a register or Ctrl+W, Ctrl+U, Escape, Ctrl+C, BackSpace on an empty
 *   line, others), "activate" with an Ex command (set number / cc / wrap,
 *   write, update, wq, x, quit, close, split, vsplit, only, checktime, edit,
 *   tabnext, tag, saveas, Env, unknown names), the entry losing the focus;
 * - vim_activate / vim_deactivate / vim_free / vim_cancel_pending /
 *   vim_claims_key / vim_echo / vim_echo_error, the getters
 *   (vim_autoread_enabled, vim_fixeol_enabled, vim_cursor_get,
 *   vim_is_inserting), the focus moved to a view, the info label released,
 *   the buffer modified flag flipped, the cursor moved.
 * The C of editor.c and editor_modes.c it calls is wrapped (calls logged):
 * editor_save_tab_as, editor_save_current_force, editor_close_tab,
 * editor_split_tab, editor_close_other_views, editor_toggle_line_numbers,
 * editor_open_file, editor_modes_update_status, editor_modes_step_tab,
 * editor_mode_message. The scrolls asked are logged (their effect waits
 * for the layout, at its own pace): gtk_text_view_scroll_to_mark,
 * gtk_text_view_scroll_mark_onscreen, gtk_adjustment_set_value on a view's
 * vertical adjustment (wrapped, then run). The Rust it calls (the engine, folds, LaTeX, code
 * navigation on non-code files, the watch) runs for real.
 * Compared after each step: the text, cursor and selection, the engine's
 * mode and pending keys, the labels of the status line and command line
 * (text, CSS classes, visibility), the wildmenu, the entry's text, the
 * state fields, the view's overwrite / wrap / colour column, the focus,
 * the engine's host and the fakes' calls.
 *
 * Build: EXTRA_CFLAGS="-Dvim_echo=c_vim_echo -Dvim_echo_error=c_vim_echo_error
 *   -Dvim_autoread_enabled=c_vim_autoread_enabled
 *   -Dvim_fixeol_enabled=c_vim_fixeol_enabled -Dvim_cursor_get=c_vim_cursor_get
 *   -Dvim_is_inserting=c_vim_is_inserting -Dvim_build_ui=c_vim_build_ui
 *   -Dvim_activate=c_vim_activate -Dvim_deactivate=c_vim_deactivate
 *   -Dvim_free=c_vim_free -Dvim_claims_key=c_vim_claims_key
 *   -Dvim_cancel_pending=c_vim_cancel_pending -Dvim_handle_key=c_vim_handle_key"
 *   EXTRA_LDFLAGS="-Wl,--wrap=editor_save_tab_as
 *   -Wl,--wrap=editor_save_current_force -Wl,--wrap=editor_close_tab
 *   -Wl,--wrap=editor_split_tab -Wl,--wrap=editor_close_other_views
 *   -Wl,--wrap=editor_toggle_line_numbers -Wl,--wrap=editor_open_file
 *   -Wl,--wrap=editor_modes_update_status -Wl,--wrap=editor_modes_step_tab
 *   -Wl,--wrap=editor_mode_message -Wl,--wrap=gtk_text_view_scroll_to_mark
 *   -Wl,--wrap=gtk_text_view_scroll_mark_onscreen -Wl,--wrap=gtk_adjustment_set_value"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "vim/vim_engine.h"
#include "widgets/color_column.h"
#include "gtk_side.h"
#include <glib/gstdio.h>
#include <string.h>

void c_vim_echo(EditorTab* tab, const gchar* msg);
void c_vim_echo_error(EditorTab* tab, const gchar* msg);
gboolean c_vim_autoread_enabled(EditorTab* tab);
gboolean c_vim_fixeol_enabled(EditorTab* tab);
void c_vim_cursor_get(EditorTab* tab, GtkTextIter* it);
gboolean c_vim_is_inserting(EditorTab* tab);
void c_vim_build_ui(EditorTab* tab, EditorModeState* st);
void c_vim_activate(EditorTab* tab);
void c_vim_deactivate(EditorTab* tab);
void c_vim_free(EditorTab* tab);
gboolean c_vim_claims_key(EditorTab* tab, guint keyval, GdkModifierType state);
gboolean c_vim_cancel_pending(EditorTab* tab);
gboolean c_vim_handle_key(EditorTab* tab, EditorModeState* st, guint keyval, GdkModifierType state);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static AppData* app;
static EditorTab tabs[2];
static EditorModeState sts[2];
static GtkWidget* holders[2]; /* the window box of each view */
static gint n_tabs;
static GtkWidget* win;
static GtkWidget* outer;

static const gchar* tab_id(EditorTab* tab) {
    return tab == &tabs[0] ? "t0" : tab == &tabs[1] ? "t1" : tab == NULL ? "null" : "?";
}

gboolean __wrap_editor_save_tab_as(AppData* a, EditorTab* tab, const gchar* path);
gboolean __wrap_editor_save_tab_as(AppData* a, EditorTab* tab, const gchar* path) {
    (void)a;
    g_string_append_printf(events, "[save as %s '%s']", tab_id(tab), path);
    return gtk_side_pick(2);
}

gboolean __wrap_editor_save_current_force(AppData* a);
gboolean __wrap_editor_save_current_force(AppData* a) {
    g_string_append_printf(events, "[save %s]", tab_id(a->last_focused_editor));
    /* saved or not */
    if (gtk_side_pick(3) && a->last_focused_editor != NULL) {
        gtk_text_buffer_set_modified(a->last_focused_editor->buffer, FALSE);
    }
    return TRUE;
}

void __wrap_editor_close_tab(AppData* a, EditorTab* tab);
void __wrap_editor_close_tab(AppData* a, EditorTab* tab) {
    (void)a;
    g_string_append_printf(events, "[close %s]", tab_id(tab));
}

void __wrap_editor_split_tab(AppData* a, EditorTab* tab, EditorMoveDirection dir);
void __wrap_editor_split_tab(AppData* a, EditorTab* tab, EditorMoveDirection dir) {
    (void)a;
    g_string_append_printf(events, "[split %s %d]", tab_id(tab), dir);
}

gint __wrap_editor_close_other_views(AppData* a, EditorTab* tab);
gint __wrap_editor_close_other_views(AppData* a, EditorTab* tab) {
    (void)a;
    gint n = gtk_side_pick(2);
    g_string_append_printf(events, "[only %s -> %d]", tab_id(tab), n);
    return n;
}

void __wrap_editor_toggle_line_numbers(AppData* a, EditorTab* tab);
void __wrap_editor_toggle_line_numbers(AppData* a, EditorTab* tab) {
    (void)a;
    g_string_append_printf(events, "[numbers %s]", tab_id(tab));
}

void __wrap_editor_open_file(AppData* a, const gchar* name, const gchar* full);
void __wrap_editor_open_file(AppData* a, const gchar* name, const gchar* full) {
    (void)a;
    gchar* rel = g_str_has_prefix(full, gtk_side_dir) ? g_strdup(full + strlen(gtk_side_dir)) : g_strdup(full);
    g_string_append_printf(events, "[open '%s' '%s']", name, rel);
    g_free(rel);
}

void __wrap_editor_modes_update_status(EditorTab* tab);
void __wrap_editor_modes_update_status(EditorTab* tab) {
    g_string_append_printf(events, "[status %s]", tab_id(tab));
}

void __wrap_editor_modes_step_tab(EditorTab* tab, gint step);
void __wrap_editor_modes_step_tab(EditorTab* tab, gint step) {
    g_string_append_printf(events, "[step %s %d]", tab_id(tab), step);
}

void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg);
void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg) {
    g_string_append_printf(events, "[message %s '%s']", tab_id(tab), msg != NULL ? msg : "(null)");
}

static gint mark_offset(GtkTextView* v, GtkTextMark* mark) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(gtk_text_view_get_buffer(v), &it, mark);
    return gtk_text_iter_get_offset(&it);
}

static const gchar* view_id(GtkTextView* v) {
    return (GtkWidget*)v == tabs[0].view ? "t0" : (GtkWidget*)v == tabs[1].view ? "t1" : "?";
}

void __real_gtk_text_view_scroll_to_mark(GtkTextView* v, GtkTextMark* mark, gdouble margin, gboolean use_align,
                                         gdouble xa, gdouble ya);
void __wrap_gtk_text_view_scroll_to_mark(GtkTextView* v, GtkTextMark* mark, gdouble margin, gboolean use_align,
                                         gdouble xa, gdouble ya);
void __wrap_gtk_text_view_scroll_to_mark(GtkTextView* v, GtkTextMark* mark, gdouble margin, gboolean use_align,
                                         gdouble xa, gdouble ya) {
    g_string_append_printf(events, "[scroll to %s %d %.2f %d %.2f %.2f]", view_id(v), mark_offset(v, mark), margin,
                           use_align, xa, ya);
    __real_gtk_text_view_scroll_to_mark(v, mark, margin, use_align, xa, ya);
}

void __real_gtk_text_view_scroll_mark_onscreen(GtkTextView* v, GtkTextMark* mark);
void __wrap_gtk_text_view_scroll_mark_onscreen(GtkTextView* v, GtkTextMark* mark);
void __wrap_gtk_text_view_scroll_mark_onscreen(GtkTextView* v, GtkTextMark* mark) {
    g_string_append_printf(events, "[onscreen %s %d]", view_id(v), mark_offset(v, mark));
    __real_gtk_text_view_scroll_mark_onscreen(v, mark);
}

void __real_gtk_adjustment_set_value(GtkAdjustment* adj, gdouble value);
void __wrap_gtk_adjustment_set_value(GtkAdjustment* adj, gdouble value);
void __wrap_gtk_adjustment_set_value(GtkAdjustment* adj, gdouble value) {
    for (gint i = 0; i < n_tabs; i++) {
        if (tabs[i].scroll != NULL && adj == gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(tabs[i].scroll))) {
            /* the value (and its clamping) depends on the layout's progress */
            g_string_append_printf(events, "[vscroll %s]", tab_id(&tabs[i]));
        }
    }
    __real_gtk_adjustment_set_value(adj, value);
}

static const gchar* const NAMES[] = {"notes.txt", "a.tex", "README", NULL};
static const gchar* const LINES[] = {"foo bar baz", "  indented line", "", "x", "\\begin{itemize}", "\\item one",
                                     "\\end{itemize}", "café É ＷＩＤＥ", "{", "    a = b;", "}", "tab\there",
                                     "the quick brown fox", "aaa aaa aaa"};
static const gchar* const EX[] = {
    "set nu", "set number", "set nonu", "set nonumber", "set nu!", "set invnumber", "set number?", "set nu?",
    "set cc=80", "set cc", "set cc?", "set colorcolumn=12", "set cc=", "set cc=0", "set cc=abc", "set cc=1001",
    "set cc=5x", "set wrap", "set nowrap", "set wrap!", "set invwrap", "set ic", "set ts=4", "w", "w!",
    "w out.txt", "update", "wall", "wq", "x", "xall", "wqall", "q", "q!", "qall", "close", "split", "vsplit",
    "split foo", "only", "checktime", "e", "e!", "e other.txt", "e /abs/x.txt", "tabnext", "tabprevious",
    "tag foo", "tag! foo", "saveas", "saveas new.txt", "Env", "Env itemize", "reg", "s/o/0/g", "%s/a/b/",
    "nosuch", "3", "$", "noh", "marks", "1,2d", "g/x/d", "normal x", "set nosuchoption", "enew", "help"};
static const gchar* const TYPED[] = {"s", "se", "set n", "e ", "w", "ta", "q", "", "%s/", "foo", "set cc"};

typedef struct {
    guint keyval;
    GdkModifierType mods;
} Combo;
#define A GDK_ALT_MASK
#define S GDK_SHIFT_MASK
#define K GDK_CONTROL_MASK
static const Combo COMBOS[] = {
    {GDK_KEY_i, 0}, {GDK_KEY_a, 0}, {GDK_KEY_A, S}, {GDK_KEY_I, S}, {GDK_KEY_o, 0}, {GDK_KEY_O, S},
    {GDK_KEY_Escape, 0}, {GDK_KEY_Escape, 0}, {GDK_KEY_bracketleft, K}, {GDK_KEY_c, K}, {GDK_KEY_x, 0},
    {GDK_KEY_d, 0}, {GDK_KEY_y, 0}, {GDK_KEY_p, 0}, {GDK_KEY_P, S}, {GDK_KEY_u, 0}, {GDK_KEY_r, K},
    {GDK_KEY_period, 0}, {GDK_KEY_colon, S}, {GDK_KEY_colon, S}, {GDK_KEY_slash, 0}, {GDK_KEY_question, S},
    {GDK_KEY_n, 0}, {GDK_KEY_N, S}, {GDK_KEY_v, 0}, {GDK_KEY_V, S}, {GDK_KEY_v, K}, {GDK_KEY_R, S},
    {GDK_KEY_r, 0}, {GDK_KEY_2, 0}, {GDK_KEY_3, 0}, {GDK_KEY_g, 0}, {GDK_KEY_G, S}, {GDK_KEY_w, 0},
    {GDK_KEY_b, 0}, {GDK_KEY_e, 0}, {GDK_KEY_0, 0}, {GDK_KEY_dollar, S}, {GDK_KEY_h, 0}, {GDK_KEY_j, 0},
    {GDK_KEY_k, 0}, {GDK_KEY_l, 0}, {GDK_KEY_w, K}, {GDK_KEY_w, K}, {GDK_KEY_W, K | S}, {GDK_KEY_s, 0},
    {GDK_KEY_S, S}, {GDK_KEY_q, 0}, {GDK_KEY_c, 0}, {GDK_KEY_o, K}, {GDK_KEY_Tab, 0}, {GDK_KEY_space, K},
    {GDK_KEY_space, 0}, {GDK_KEY_z, 0}, {GDK_KEY_t, 0}, {GDK_KEY_M, S}, {GDK_KEY_bracketright, 0},
    {GDK_KEY_bracketleft, 0}, {GDK_KEY_K, S}, {GDK_KEY_percent, S}, {GDK_KEY_at, S}, {GDK_KEY_f, 0},
    {GDK_KEY_Return, 0}, {GDK_KEY_BackSpace, 0}, {GDK_KEY_Left, 0}, {GDK_KEY_Down, 0}, {GDK_KEY_e, K},
    {GDK_KEY_y, K}, {GDK_KEY_d, K}, {GDK_KEY_t, K}, {GDK_KEY_Control_L, K}, {GDK_KEY_Shift_L, S},
    {GDK_KEY_ISO_Level3_Shift, 0}, {GDK_KEY_l, A}, {GDK_KEY_F1, 0}, {GDK_KEY_less, S}, {GDK_KEY_greater, S},
    {GDK_KEY_asciitilde, S}, {GDK_KEY_J, S}, {GDK_KEY_m, 0}, {GDK_KEY_apostrophe, 0}, {GDK_KEY_asterisk, S}};
#undef A
#undef S
#undef K
static const guint CL_KEYS[] = {GDK_KEY_Tab, GDK_KEY_Tab, GDK_KEY_ISO_Left_Tab, GDK_KEY_Up, GDK_KEY_Down,
                                GDK_KEY_p, GDK_KEY_n, GDK_KEY_r, GDK_KEY_w, GDK_KEY_a, GDK_KEY_u, GDK_KEY_Escape,
                                GDK_KEY_c, GDK_KEY_bracketleft, GDK_KEY_BackSpace, GDK_KEY_x, GDK_KEY_quotedbl,
                                GDK_KEY_slash, GDK_KEY_Return};

static void classes_of(GString* s, GtkWidget* w) {
    gchar** classes = gtk_widget_get_css_classes(w);
    for (gchar** p = classes; *p != NULL; p++) g_string_append_printf(s, " .%s", *p);
    g_strfreev(classes);
}

static void label_dump(GString* s, const gchar* what, GtkWidget* l) {
    g_string_append_printf(s, "\n  %s vis %d '%s'", what, gtk_widget_get_visible(l), gtk_label_get_label(GTK_LABEL(l)));
    classes_of(s, l);
}

static void tab_dump(GString* s, gint i) {
    EditorTab* t = &tabs[i];
    EditorModeState* st = &sts[i];
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
    g_string_append_printf(s, "\n%s vim %d host %s overwrite %d wrap %d cc %d focus view %d entry %d block %d", tab_id(t),
                           st->vim != NULL, st->vim != NULL ? tab_id(vim_engine_get_host_data(st->vim)) : "-",
                           gtk_text_view_get_overwrite(GTK_TEXT_VIEW(t->view)),
                           gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(t->view)), color_column_get(t->view),
                           focus == t->view,
                           focus != NULL && (focus == st->vim_cl_entry || gtk_widget_is_ancestor(focus, st->vim_cl_entry)),
                           st->emacs_block_on);
    if (st->vim_statusline == NULL) return;
    g_string_append_printf(s, "\n  statusline vis %d", gtk_widget_get_visible(st->vim_statusline));
    for (GtkWidget* c = gtk_widget_get_first_child(st->vim_statusline); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        g_string_append_printf(s, " %d", gtk_widget_get_visible(c));
    }
    label_dump(s, "mode", st->vim_sl_mode);
    label_dump(s, "file", st->vim_sl_file);
    label_dump(s, "showcmd", st->vim_sl_showcmd);
    label_dump(s, "ruler", st->vim_sl_ruler);
    label_dump(s, "wild", st->vim_wild_label);
    label_dump(s, "prompt", st->vim_cl_prompt);
    label_dump(s, "echo", st->vim_cl_echo);
    g_string_append_printf(s, "\n  entry vis %d '%s' pos %d", gtk_widget_get_visible(st->vim_cl_entry),
                           gtk_editable_get_text(GTK_EDITABLE(st->vim_cl_entry)),
                           gtk_editable_get_position(GTK_EDITABLE(st->vim_cl_entry)));
    g_string_append_printf(s, "\n  setting %d ctrl_r %d sticky %d ctrl_w %d hist '%s' diag %d", st->vim_cl_setting,
                           st->vim_cl_ctrl_r, st->vim_echo_sticky, st->vim_ctrl_w,
                           st->vim_hist_prefix != NULL ? st->vim_hist_prefix : "(null)", st->diag_shown);
    g_string_append_printf(s, "\n  wild %d orig '%s' at %" G_GSIZE_FORMAT " index %d first %d", st->vim_wild != NULL,
                           st->vim_wild_orig != NULL ? st->vim_wild_orig : "(null)", st->vim_wild_at,
                           st->vim_wild_index, st->vim_wild_first);
    if (st->vim_wild != NULL) {
        for (gchar** p = st->vim_wild; *p != NULL; p++) g_string_append_printf(s, " <%s>", *p);
    }
    /* the getters */
    GtkTextIter it;
    CALL(vim_cursor_get)(t, &it);
    g_string_append_printf(s, "\n  inserting %d autoread %d fixeol %d cursor %d", CALL(vim_is_inserting)(t),
                           CALL(vim_autoread_enabled)(t), CALL(vim_fixeol_enabled)(t), gtk_text_iter_get_offset(&it));
    if (st->vim != NULL) {
        gchar* pending = vim_engine_pending_keys(st->vim);
        g_string_append_printf(s, " mode %d '%s' pending '%s'", vim_engine_mode(st->vim),
                               vim_engine_mode_label(st->vim), pending);
        g_free(pending);
    }
}

static void state_dump(GString* s) {
    GtkTextBuffer* b = tabs[0].buffer;
    GtkTextIter a, e, c, sb;
    gtk_text_buffer_get_bounds(b, &a, &e);
    gchar* text = gtk_text_buffer_get_slice(b, &a, &e, TRUE);
    gtk_text_buffer_get_iter_at_mark(b, &c, gtk_text_buffer_get_insert(b));
    gtk_text_buffer_get_iter_at_mark(b, &sb, gtk_text_buffer_get_selection_bound(b));
    g_string_append_printf(s, "\ntext <%s>\ncursor %d sel %d modified %d undo %d redo %d", text,
                           gtk_text_iter_get_offset(&c), gtk_text_iter_get_offset(&sb),
                           gtk_text_buffer_get_modified(b), gtk_text_buffer_get_can_undo(b),
                           gtk_text_buffer_get_can_redo(b));
    g_free(text);
    for (gint i = 0; i < n_tabs; i++) tab_dump(s, i);
    g_string_append_printf(s, "\nlast focused %s\n%s", tab_id(app->last_focused_editor), events->str);
    g_string_truncate(events, 0);
}

static void move_cursor(void) {
    GtkTextBuffer* b = tabs[0].buffer;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(b, &it, gtk_side_pick(gtk_text_buffer_get_char_count(b) + 1));
    gtk_text_buffer_place_cursor(b, &it);
}

/* Feed the key controller of the command line entry */
static gboolean entry_key(GtkWidget* entry, guint keyval, GdkModifierType mods) {
    GListModel* ctrls = gtk_widget_observe_controllers(entry);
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

/* The focus controller's "leave" of the command line entry */
static void entry_leave(GtkWidget* entry) {
    GListModel* ctrls = gtk_widget_observe_controllers(entry);
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_FOCUS(c)) g_signal_emit_by_name(c, "leave");
        g_object_unref(c);
    }
    g_object_unref(ctrls);
}

static void build_tab(gint i, GtkTextBuffer* buffer, const gchar* name, const gchar* path) {
    EditorTab* t = &tabs[i];
    EditorModeState* st = &sts[i];
    memset(t, 0, sizeof *t);
    memset(st, 0, sizeof *st);
    t->app = app;
    t->name = g_strdup(name);
    t->path = g_strdup(path);
    t->mode = EDITOR_MODE_VIM;
    t->mode_state = st;
    t->buffer = g_object_ref(buffer);
    st->tab = t;
    st->app = app;
    t->view = gtk_text_view_new_with_buffer(buffer);
    t->scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(t->scroll), t->view);
    gtk_widget_set_size_request(t->scroll, 300, 60);
    GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(holder), color_column_wrap(t->scroll, t->view));
    t->window = gtk_side_pick(4) ? holder : NULL;
    holders[i] = holder;
    CALL(vim_build_ui)(t, st);
    gtk_box_append(GTK_BOX(outer), holder);
    gtk_box_append(GTK_BOX(outer), st->vim_box);
    app->editors = g_list_append(app->editors, t);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    app = g_new0(AppData, 1);
    gchar* file = g_build_filename(gtk_side_dir, "f.txt", NULL);
    if (!g_file_test(file, G_FILE_TEST_EXISTS)) g_file_set_contents(file, "on disk\nsecond line\n", -1, NULL);
    for (guint round = 0; round < rounds; round++) {
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 600, 400);
        app->window = GTK_WINDOW(win);
        app->base_dir = g_strdup(gtk_side_dir);
        outer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_window_set_child(GTK_WINDOW(win), outer);
        GtkTextBuffer* buffer = gtk_text_buffer_new(NULL);
        GString* text = g_string_new(NULL);
        gint n = gtk_side_pick(8);
        for (gint i = 0; i < n; i++) {
            if (i > 0) g_string_append_c(text, '\n');
            g_string_append(text, LINES[gtk_side_pick(G_N_ELEMENTS(LINES))]);
        }
        gtk_text_buffer_set_text(buffer, text->str, -1);
        g_string_free(text, TRUE);
        const gchar* name = NAMES[gtk_side_pick(G_N_ELEMENTS(NAMES))];
        gint pk = gtk_side_pick(3);
        const gchar* path = pk == 0 ? NULL : pk == 1 ? file : "/nonexistent/dir/g.txt";
        n_tabs = gtk_side_pick(3) == 0 ? 2 : 1;
        for (gint i = 0; i < n_tabs; i++) build_tab(i, buffer, name, path);
        gtk_window_present(GTK_WINDOW(win));
        for (gint i = 0; i < 400 && !gtk_window_is_active(GTK_WINDOW(win)); i++) gtk_side_wait(win, 5);
        gtk_side_wait(win, 20);
        gtk_text_buffer_remove_selection_clipboard(buffer, gtk_widget_get_primary_clipboard(tabs[0].view));
        for (gint i = 0; i < n_tabs; i++) {
            if (gtk_side_pick(5)) CALL(vim_activate)(&tabs[i]);
        }
        GString* s = g_string_new(NULL);
        gchar* tree = widget_dump(outer);
        g_string_append_printf(s, "round %u name %s path %d tabs %d window %d\n%s", round, name != NULL ? name : "-",
                               pk, n_tabs, tabs[0].window != NULL, tree);
        g_free(tree);
        state_dump(s);
        gtk_side_record("start", s->str);
        g_string_truncate(s, 0);
        gint steps = 5 + gtk_side_pick(40);
        for (gint step = 0; step < steps; step++) {
            gint ti = gtk_side_pick(n_tabs);
            EditorTab* t = &tabs[ti];
            EditorModeState* st = &sts[ti];
            gint what = gtk_side_pick(31);
            g_string_append_printf(s, "step %d on %s:", what, tab_id(t));
            if (what <= 11) {
                gint times = 1 + gtk_side_pick(3);
                for (gint k = 0; k < times; k++) {
                    Combo c = COMBOS[gtk_side_pick(G_N_ELEMENTS(COMBOS))];
                    gboolean r = CALL(vim_handle_key)(t, st, c.keyval, c.mods);
                    g_string_append_printf(s, " key %s %d -> %d", gdk_keyval_name(c.keyval), c.mods, r);
                }
            } else if (what <= 17) {
                /* an Ex command: ':' then its text, Enter (the tab in Vim
                 * mode first) */
                if (st->vim == NULL) {
                    CALL(vim_activate)(t);
                    g_string_append(s, " activated");
                }
                if (vim_engine_mode(st->vim) != VIM_MODE_CMDLINE) {
                    CALL(vim_handle_key)(t, st, GDK_KEY_Escape, 0);
                    CALL(vim_handle_key)(t, st, GDK_KEY_colon, GDK_SHIFT_MASK);
                }
                const gchar* ex = EX[gtk_side_pick(G_N_ELEMENTS(EX))];
                gtk_editable_set_text(GTK_EDITABLE(st->vim_cl_entry), ex);
                g_signal_emit_by_name(st->vim_cl_entry, "activate");
                g_string_append_printf(s, " ex '%s'", ex);
            } else if (what <= 19) {
                const gchar* typed = TYPED[gtk_side_pick(G_N_ELEMENTS(TYPED))];
                if (gtk_side_pick(3) == 0) {
                    gint pos = -1;
                    gtk_editable_insert_text(GTK_EDITABLE(st->vim_cl_entry), "e", 1, &pos);
                } else {
                    gtk_editable_set_text(GTK_EDITABLE(st->vim_cl_entry), typed);
                }
                g_string_append_printf(s, " typed '%s'", typed);
            } else if (what <= 22) {
                guint k = CL_KEYS[gtk_side_pick(G_N_ELEMENTS(CL_KEYS))];
                GdkModifierType mods = 0;
                gint m = gtk_side_pick(5);
                if (m == 0) mods = GDK_SHIFT_MASK;
                if (m == 1 || m == 2) mods = GDK_CONTROL_MASK;
                gboolean r = entry_key(st->vim_cl_entry, k, mods);
                g_string_append_printf(s, " cl key %s %d -> %d", gdk_keyval_name(k), mods, r);
            } else if (what == 23) {
                gint f = gtk_side_pick(4);
                if (f == 0) CALL(vim_activate)(t);
                if (f == 1) CALL(vim_deactivate)(t);
                if (f == 2) {
                    CALL(vim_free)(t);
                    if (gtk_side_pick(2)) CALL(vim_activate)(t);
                }
                if (f == 3) g_string_append_printf(s, " cancel -> %d", CALL(vim_cancel_pending)(t));
                g_string_append_printf(s, " life %d", f);
            } else if (what == 24) {
                static const guint CLAIM[] = {GDK_KEY_r, GDK_KEY_R, GDK_KEY_t, GDK_KEY_T, GDK_KEY_x, GDK_KEY_w};
                static const GdkModifierType MODS[] = {0, GDK_CONTROL_MASK, GDK_CONTROL_MASK | GDK_SHIFT_MASK,
                                                       GDK_CONTROL_MASK | GDK_ALT_MASK, GDK_CONTROL_MASK};
                guint k = CLAIM[gtk_side_pick(G_N_ELEMENTS(CLAIM))];
                GdkModifierType m = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                g_string_append_printf(s, " claims %s %d -> %d", gdk_keyval_name(k), m, CALL(vim_claims_key)(t, k, m));
            } else if (what == 25) {
                static const gchar* const MSGS[] = {"hello", "", "two\nlines", NULL, "E1: bad"};
                const gchar* m = MSGS[gtk_side_pick(G_N_ELEMENTS(MSGS))];
                EditorTab* target = gtk_side_pick(6) == 0 ? NULL : t;
                if (gtk_side_pick(2)) CALL(vim_echo)(target, m);
                else CALL(vim_echo_error)(target, m);
                g_string_append_printf(s, " echo %s", m != NULL ? m : "(null)");
            } else if (what == 26) {
                gtk_widget_grab_focus(t->view);
                g_string_append(s, " focus view");
            } else if (what == 27) {
                entry_leave(st->vim_cl_entry);
                g_string_append(s, " entry leave");
            } else if (what == 28) {
                GListModel* ctrls = gtk_widget_observe_controllers(st->vim_sl_info);
                for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
                    GObject* c = g_list_model_get_item(ctrls, i);
                    if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "released", 1, 1.0, 1.0);
                    g_object_unref(c);
                }
                g_object_unref(ctrls);
                gtk_text_buffer_set_modified(t->buffer, !gtk_text_buffer_get_modified(t->buffer));
                g_string_append(s, " info released, modified flipped");
            } else if (what == 29) {
                /* z scrolls: zz zt zb z. z- z<Enter> */
                static const guint Z[] = {GDK_KEY_z, GDK_KEY_t, GDK_KEY_b, GDK_KEY_period, GDK_KEY_minus,
                                          GDK_KEY_Return};
                guint k = Z[gtk_side_pick(G_N_ELEMENTS(Z))];
                gboolean r1 = CALL(vim_handle_key)(t, st, GDK_KEY_z, 0);
                gboolean r2 = CALL(vim_handle_key)(t, st, k, 0);
                g_string_append_printf(s, " z %s -> %d %d", gdk_keyval_name(k), r1, r2);
            } else {
                move_cursor();
                g_string_append(s, " moved");
            }
            gtk_side_wait(win, 1);
            state_dump(s);
            gchar* label = g_strdup_printf("round %u step %d", round, step);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        for (gint i = 0; i < n_tabs; i++) CALL(vim_free)(&tabs[i]);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 2);
        for (gint i = 0; i < n_tabs; i++) {
            g_signal_handlers_disconnect_matched(tabs[i].buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &tabs[i]);
            g_object_unref(tabs[i].buffer);
            g_free(tabs[i].name);
            g_free(tabs[i].path);
        }
        g_clear_pointer(&app->editors, g_list_free);
        g_clear_pointer(&app->base_dir, g_free);
        app->last_focused_editor = NULL;
        g_object_unref(buffer);
    }
    g_free(file);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_vim", run);
}

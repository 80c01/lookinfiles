/* Differential test of editor_modes (tools/rust_difftest.sh
 * src/editor/editor_modes.c), on the frame of gtk_side.h.
 *
 * Each round: a window with a notebook of three pages, one of them an
 * editor tab built as editor_view does (a text view in a scrolled window in
 * the tab's box, the old status line under it, a tab label of an icon and a
 * name), named like a file or not, with a path in this side's folder or
 * not, random text; editor_modes_init_tab() gives it its mode state and the
 * three modes' bars (the Rust of the modes runs for real); the watch hooks
 * of the module set. app->editors holds the tab, at times a second view of
 * the same buffer.
 *
 * Random steps over every function of the module: keys through
 * editor_modes_handle_key() in each mode (C-u, C-l, C-SPC, the tab keys,
 * prefixes, the debugger's F-keys, letters, Escape, modifiers alone...);
 * editor_modes_apply_mode(); the operations (align with or without a width,
 * fill a paragraph, the case changes, indent / unindent, find forward /
 * backward with or without wrapping, replace one / all, go to a line, wrap
 * toggled); save as (relative, absolute, a missing folder, empty, NULL tab);
 * the status refresh (the tab's, the bars', git's); the file's text (Vim's
 * fixeol, line endings, a final break or not, a second view); the keys
 * claimed with the focus on the view or not; the next / previous tab; the
 * pending prefixes cancelled; messages; the tab label; the bars' clip and
 * shrinkable labels; the state freed and made again; the file changed on
 * disk and the watch's check (the hooks: auto reload or notices); the
 * cursor and selection moved, a passive view, text typed. code_intel's
 * attach / detach (C) are wrapped and logged.
 * Compared after each step: the results, the text, cursor and selection,
 * undo / redo, modified, the alignment tags' ranges, wrap and overwrite,
 * the mode, text_mode, path, name, final break, the three bars' visibility
 * and every label of them (texts, classes), the tab label, the old status
 * line's visibility, the state fields the module writes, the files on
 * disk, the notebook's page, the focus, the events and notices, the
 * messages logged.
 *
 * Build: EXTRA_CFLAGS: -D<f>=c_<f> for each function of editor_modes.c
 *   (see the log's replay command); EXTRA_LDFLAGS="-Wl,--wrap=code_intel_attach
 *   -Wl,--wrap=code_intel_detach"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "editor/editor_watch.h"
#include "core/app_events.h"
#include "gtk_side.h"
#include <glib/gstdio.h>
#include <string.h>

void c_editor_modes_load_css(void);
void c_editor_bar_label_shrinkable(GtkWidget* label, PangoEllipsizeMode mode);
GtkWidget* c_editor_bar_clip(GtkWidget* child);
gboolean c_editor_save_tab_as(AppData* app, EditorTab* tab, const gchar* new_path);
void c_editor_mode_align_text(EditorTab* tab, GtkJustification just, gint target_width);
void c_editor_mode_format_paragraph(EditorTab* tab, gint target_width);
void c_editor_mode_change_case(EditorTab* tab, gint mode);
void c_editor_mode_indent_selection(EditorTab* tab, gboolean unindent);
gboolean c_editor_mode_find_next(EditorTab* tab, const gchar* query, gboolean forward, gboolean wrap);
gint c_editor_mode_replace(EditorTab* tab, const gchar* query, const gchar* replacement, gboolean replace_all);
void c_editor_mode_goto_line(EditorTab* tab, gint line);
gboolean c_editor_mode_get_wrap(EditorTab* tab);
gboolean c_editor_mode_toggle_wrap(EditorTab* tab);
void c_editor_modes_update_status(EditorTab* tab);
void c_editor_modes_refresh_bars(AppData* app);
void c_editor_modes_refresh_git(AppData* app);
void c_editor_modes_init_tab(AppData* app, EditorTab* tab);
void c_editor_modes_free_tab(EditorTab* tab);
void c_editor_modes_apply_mode(AppData* app, EditorTab* tab, EditorMode mode);
gchar* c_editor_tab_file_text(EditorTab* tab);
void c_editor_modes_init_watch_hooks(void);
gboolean c_editor_modes_handle_key(AppData* app, EditorTab* tab, guint keyval, guint keycode, GdkModifierType state);
gboolean c_editor_modes_claims_key(AppData* app, guint keyval, GdkModifierType state);
void c_editor_modes_step_tab(EditorTab* tab, gint step);
void c_editor_modes_cancel_pending(EditorTab* tab);
void c_editor_mode_message(EditorTab* tab, const gchar* msg);
void c_editor_tab_label_update(EditorTab* tab);

/* rust_difftest.sh renames every function of editor_modes.h in the old C,
 * the echoes of the Emacs and Vim modes (Rust) too: to the real ones */
void c_emacs_echo(EditorTab* tab, const gchar* msg);
void c_emacs_echo(EditorTab* tab, const gchar* msg) {
    emacs_echo(tab, msg);
}
void c_vim_echo(EditorTab* tab, const gchar* msg);
void c_vim_echo(EditorTab* tab, const gchar* msg) {
    vim_echo(tab, msg);
}

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;

void __real_code_intel_attach(AppData* app, EditorTab* tab);
void __wrap_code_intel_attach(AppData* app, EditorTab* tab);
void __wrap_code_intel_attach(AppData* app, EditorTab* tab) {
    (void)app;
    g_string_append_printf(events, "[intel attach %d]", tab != NULL);
}
void __real_code_intel_detach(AppData* app, EditorTab* tab);
void __wrap_code_intel_detach(AppData* app, EditorTab* tab);
void __wrap_code_intel_detach(AppData* app, EditorTab* tab) {
    (void)app;
    g_string_append_printf(events, "[intel detach %d]", tab != NULL);
}

static void on_files(AppData* a) {
    (void)a;
    g_string_append(events, "[files]");
}
static void on_status(AppData* a) {
    (void)a;
    g_string_append(events, "[status]");
}
static void on_chrome(AppData* a) {
    (void)a;
    g_string_append(events, "[chrome]");
}

static const gchar* const NAMES[] = {"notes.txt", "main.c", "script.py", "todo.org", "README", "x.tex", NULL};
static const gchar* const WORDS[] = {"foo", "Foo", "FOO", "bar", "foobar", "é", "É", "ＷＩＤＥ", "a", "aa", "aaa",
                                     " ", "  ", "\n", "\n\n", "\t", "    ", "x.y", "f(o)", "// c", "#x", "café",
                                     "CAFÉ", "* H", "word_1", "ǅ", "ß", "1", "\n  ", "\n\t"};
static const gchar* const QUERIES[] = {"foo", "FOO", "o", "a", "aa", "é", "café", "zzz", "", "bar\n", " ", "oo",
                                       NULL};
static const gchar* const REPLACEMENTS[] = {"", "X", "foo", "FOOfoo", "é", "longer text", "\n", NULL};
static const gchar* const ENDINGS[] = {"Unix (LF)", "Windows (CRLF)", "Mac (CR)", NULL, "other"};
static const gchar* const BREAKS[] = {"", "\n", "\r\n", NULL};
static const gchar* const MESSAGES[] = {"hello", "", NULL, "Saved", "ＷＩＤＥ é"};

typedef struct {
    guint keyval;
    GdkModifierType mods;
} Combo;
#define A GDK_ALT_MASK
#define S GDK_SHIFT_MASK
#define K GDK_CONTROL_MASK
static const Combo COMBOS[] = {
    {GDK_KEY_u, K}, {GDK_KEY_U, K}, {GDK_KEY_u, K | A}, {GDK_KEY_l, K}, {GDK_KEY_L, K}, {GDK_KEY_space, K},
    {GDK_KEY_at, K}, {GDK_KEY_Page_Down, K}, {GDK_KEY_Page_Up, K}, {GDK_KEY_Tab, K}, {GDK_KEY_ISO_Left_Tab, K | S},
    {GDK_KEY_x, K}, {GDK_KEY_c, K}, {GDK_KEY_g, K}, {GDK_KEY_g, A}, {GDK_KEY_a, 0}, {GDK_KEY_b, 0}, {GDK_KEY_f, K},
    {GDK_KEY_b, K}, {GDK_KEY_n, K}, {GDK_KEY_p, K}, {GDK_KEY_e, K}, {GDK_KEY_Escape, 0}, {GDK_KEY_i, 0},
    {GDK_KEY_colon, 0}, {GDK_KEY_j, 0}, {GDK_KEY_k, 0}, {GDK_KEY_w, 0}, {GDK_KEY_x, 0}, {GDK_KEY_Return, 0},
    {GDK_KEY_Control_L, K}, {GDK_KEY_Shift_L, S}, {GDK_KEY_Alt_L, A}, {GDK_KEY_Caps_Lock, 0},
    {GDK_KEY_ISO_Level3_Shift, 0}, {GDK_KEY_F5, 0}, {GDK_KEY_F9, 0}, {GDK_KEY_F10, 0}, {GDK_KEY_F11, S},
    {GDK_KEY_Right, 0}, {GDK_KEY_Left, 0}, {GDK_KEY_Up, A}, {GDK_KEY_Tab, 0}, {GDK_KEY_Tab, S}, {GDK_KEY_period, K},
    {GDK_KEY_h, K}, {GDK_KEY_z, K}, {GDK_KEY_space, 0}, {GDK_KEY_slash, K}, {GDK_KEY_F3, 0}};
#undef A
#undef S
#undef K

static gchar* dir; /* this side's folder (the sides run at once) */
static GRegex* tmp_re;
static AppData* app;
static EditorTab* tab;
static EditorTab* second; /* a second view of the buffer, at times */
static GtkWidget* win;
static GtkWidget* notebook;
static GtkWidget* other_page;
static gboolean renew; /* the tab's state freed: a new world next */

static void tag_ranges(GString* s, const gchar* name) {
    GtkTextBuffer* b = tab->buffer;
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), name);
    g_string_append_printf(s, " %s", name);
    if (t == NULL) {
        g_string_append(s, " -");
        return;
    }
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(b, &it);
    do {
        if (gtk_text_iter_starts_tag(&it, t)) g_string_append_printf(s, " [%d", gtk_text_iter_get_offset(&it));
        if (gtk_text_iter_ends_tag(&it, t)) g_string_append_printf(s, " %d]", gtk_text_iter_get_offset(&it));
    } while (gtk_text_iter_forward_to_tag_toggle(&it, t));
}

/* text with this side's folder as $D */
static gchar* rel(const gchar* path) {
    if (path == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(path, dir, -1);
    gchar* joined = g_strjoinv("$D", parts);
    g_strfreev(parts);
    /* the temporary file of a write, its random part */
    gchar* r = g_regex_replace_literal(tmp_re, joined, -1, 0, ".XXXXXX\xe2\x80\x9d", 0, NULL);
    g_free(joined);
    return r;
}

static void label_of(GString* s, const gchar* what, GtkWidget* w) {
    if (w == NULL) {
        g_string_append_printf(s, "\n%s -", what);
        return;
    }
    gchar* text = rel(gtk_label_get_label(GTK_LABEL(w)));
    g_string_append_printf(s, "\n%s '%s' vis %d ell %d", what, text, gtk_widget_get_visible(w),
                           gtk_label_get_ellipsize(GTK_LABEL(w)));
    g_free(text);
    gchar** classes = gtk_widget_get_css_classes(w);
    for (gchar** p = classes; *p != NULL; p++) g_string_append_printf(s, " .%s", *p);
    g_strfreev(classes);
}

static void file_of(GString* s, const gchar* name) {
    gchar* p = g_build_filename(dir, name, NULL);
    gchar* text = NULL;
    gsize len = 0;
    if (g_file_get_contents(p, &text, &len, NULL)) {
        gchar* esc = g_strescape(text, NULL);
        g_string_append_printf(s, " %s=<%s>", name, esc);
        g_free(esc);
        g_free(text);
    } else {
        g_string_append_printf(s, " %s=none", name);
    }
    g_free(p);
}

static void state_dump(GString* s) {
    GtkTextBuffer* b = tab->buffer;
    GtkTextIter a, e, c, sb;
    gtk_text_buffer_get_bounds(b, &a, &e);
    gchar* text = gtk_text_buffer_get_slice(b, &a, &e, TRUE);
    gchar* esc = g_strescape(text, NULL);
    gtk_text_buffer_get_iter_at_mark(b, &c, gtk_text_buffer_get_insert(b));
    gtk_text_buffer_get_iter_at_mark(b, &sb, gtk_text_buffer_get_selection_bound(b));
    g_string_append_printf(s, "\ntext <%s>\ncursor %d sel %d undo %d redo %d modified %d", esc,
                           gtk_text_iter_get_offset(&c), gtk_text_iter_get_offset(&sb),
                           gtk_text_buffer_get_can_undo(b), gtk_text_buffer_get_can_redo(b),
                           gtk_text_buffer_get_modified(b));
    g_free(esc);
    g_free(text);
    g_string_append(s, "\ntags");
    tag_ranges(s, "align-left");
    tag_ranges(s, "align-center");
    tag_ranges(s, "align-right");
    tag_ranges(s, "align-fill");
    gchar* path = rel(tab->path);
    gchar* fb = tab->final_break != NULL ? g_strescape(tab->final_break, NULL) : g_strdup("(null)");
    g_string_append_printf(s, "\nmode %d text_mode %d path %s name %s fb <%s> wrap %d overwrite %d status_bar %d", tab->mode,
                           tab->text_mode, path, tab->name != NULL ? tab->name : "(null)", fb,
                           gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(tab->view)),
                           gtk_text_view_get_overwrite(GTK_TEXT_VIEW(tab->view)), gtk_widget_get_visible(tab->status_bar));
    g_free(path);
    g_free(fb);
    if (second != NULL) {
        gchar* fb2 = second->final_break != NULL ? g_strescape(second->final_break, NULL) : g_strdup("(null)");
        g_string_append_printf(s, " second fb <%s>", fb2);
        g_free(fb2);
    }
    gchar** classes = gtk_widget_get_css_classes(tab->view);
    g_string_append(s, " view");
    for (gchar** p = classes; *p != NULL; p++) g_string_append_printf(s, " .%s", *p);
    g_strfreev(classes);
    label_of(s, "tab label", gtk_widget_get_last_child(tab->tab_label));
    GtkWidget* img = gtk_widget_get_first_child(tab->tab_label);
    g_string_append_printf(s, " icon %s", gtk_image_get_icon_name(GTK_IMAGE(img)) ? gtk_image_get_icon_name(GTK_IMAGE(img)) : "-");
    EditorModeState* st = tab->mode_state;
    if (st == NULL) {
        g_string_append(s, "\nno state");
    } else {
        g_string_append_printf(s, "\nboxes np %d emacs %d vim %d", gtk_widget_get_visible(st->np_box),
                               gtk_widget_get_visible(st->emacs_box), gtk_widget_get_visible(st->vim_box));
        g_string_append_printf(s, "\nprefix %d org %d mini %d uarg %d recenter %d lastmark %d diag %d revert %d chord %d",
                               st->emacs_prefix, st->org_prefix, st->emacs_mini_mode, st->emacs_universal_arg,
                               st->emacs_recenter_step, st->emacs_last_set_mark, st->diag_shown, st->emacs_auto_revert,
                               st->np_chord_k);
        label_of(s, "np file", st->np_file_label);
        label_of(s, "np info", st->np_info_label);
        label_of(s, "np status", st->np_status_label);
        label_of(s, "ml status", st->emacs_ml_status);
        label_of(s, "ml buf", st->emacs_ml_bufname);
        label_of(s, "ml modes", st->emacs_ml_modes);
        label_of(s, "ml pos", st->emacs_ml_pos);
        label_of(s, "ml lc", st->emacs_ml_linecol);
        label_of(s, "ml vc", st->emacs_ml_vc);
        label_of(s, "mb echo", st->emacs_mb_echo);
        label_of(s, "mb prompt", st->emacs_mb_prompt);
        label_of(s, "sl file", st->vim_sl_file);
        label_of(s, "sl info", st->vim_sl_info);
        label_of(s, "sl ruler", st->vim_sl_ruler);
        label_of(s, "sl mode", st->vim_sl_mode);
        label_of(s, "cl echo", st->vim_cl_echo);
    }
    g_string_append(s, "\nfiles");
    file_of(s, "f.txt");
    file_of(s, "out.txt");
    file_of(s, "sub.c");
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
    g_string_append_printf(s, "\npage %d focus %s", gtk_notebook_get_current_page(GTK_NOTEBOOK(notebook)),
                           focus == NULL ? "none" : focus == tab->view ? "view" : G_OBJECT_TYPE_NAME(focus));
    guint serial = 0;
    gchar* notice = rel(app_notice_get(app, NULL, &serial));
    g_string_append_printf(s, "\nnotice %s\n%s", notice, events->str);
    g_free(notice);
    g_string_truncate(events, 0);
}

static void move_cursor(void) {
    GtkTextIter it, other;
    gint n = gtk_text_buffer_get_char_count(tab->buffer);
    gtk_text_buffer_get_iter_at_offset(tab->buffer, &it, gtk_side_pick(n + 1));
    gint k = gtk_side_pick(4);
    if (k == 0) {
        other = it;
        gtk_text_iter_forward_chars(&other, 1 + gtk_side_pick(5));
        if (gtk_side_pick(2)) gtk_text_buffer_select_range(tab->buffer, &other, &it);
        else gtk_text_buffer_select_range(tab->buffer, &it, &other);
    } else if (k == 1) {
        gtk_text_buffer_get_iter_at_offset(tab->buffer, &other, gtk_side_pick(n + 1));
        gtk_text_buffer_select_range(tab->buffer, &it, &other);
    } else {
        gtk_text_buffer_place_cursor(tab->buffer, &it);
    }
}

static gchar* random_text(void) {
    GString* text = g_string_new(NULL);
    gint n = gtk_side_pick(30);
    for (gint i = 0; i < n; i++) g_string_append(text, GTK_SIDE_SOME(WORDS));
    return g_string_free(text, FALSE);
}

static EditorTab* tab_new(GtkTextBuffer* buffer) {
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->buffer = g_object_ref(buffer);
    t->view = gtk_text_view_new_with_buffer(buffer);
    t->scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(t->scroll), t->view);
    gtk_widget_set_vexpand(t->scroll, TRUE);
    t->container = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(t->container), t->scroll);
    t->status_bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(t->status_bar), gtk_label_new("status"));
    gtk_box_append(GTK_BOX(t->container), t->status_bar);
    t->tab_label = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 4);
    gtk_box_append(GTK_BOX(t->tab_label), gtk_image_new());
    gtk_box_append(GTK_BOX(t->tab_label), gtk_label_new("x"));
    g_object_ref_sink(t->tab_label);
    t->line_ending = GTK_SIDE_SOME(ENDINGS);
    t->final_break = BREAKS[gtk_side_pick(4)];
    return t;
}

static void tab_free(EditorTab* t) {
    if (t == NULL) return;
    CALL(editor_modes_free_tab)(t);
    g_object_unref(t->tab_label);
    g_object_unref(t->buffer);
    g_free(t->path);
    g_free(t->name);
    g_free(t);
}

static void files_clear(void) {
    for (const gchar* const* p = (const gchar* const[]){"f.txt", "out.txt", "sub.c", NULL}; *p != NULL; p++) {
        gchar* f = g_build_filename(dir, *p, NULL);
        g_unlink(f);
        g_free(f);
    }
}

static void world_new(guint round) {
    files_clear();
    app = g_new0(AppData, 1);
    app->base_dir = g_strdup(dir);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 640, 400);
    app->window = GTK_WINDOW(win);
    notebook = gtk_notebook_new();
    gtk_window_set_child(GTK_WINDOW(win), notebook);
    GtkTextBuffer* buffer = gtk_text_buffer_new(NULL);
    gchar* text = random_text();
    gtk_text_buffer_set_text(buffer, text, -1);
    g_free(text);
    gtk_text_buffer_set_modified(buffer, gtk_side_pick(3) == 0);
    tab = tab_new(buffer);
    g_object_unref(buffer);
    const gchar* name = GTK_SIDE_SOME(NAMES);
    tab->name = g_strdup(name);
    gint pk = gtk_side_pick(3);
    tab->path = pk == 0 ? NULL : pk == 1 ? g_strdup("") : g_build_filename(dir, "f.txt", NULL);
    if (pk == 2) {
        gchar* p = g_build_filename(dir, "f.txt", NULL);
        g_file_set_contents(p, "on disk\n", -1, NULL);
        g_free(p);
    }
    tab->mode = gtk_side_pick(4);
    tab->is_buffer = gtk_side_pick(5) == 0;
    gtk_notebook_append_page(GTK_NOTEBOOK(notebook), gtk_label_new("first"), gtk_label_new("1"));
    gtk_notebook_append_page(GTK_NOTEBOOK(notebook), tab->container, tab->tab_label);
    other_page = gtk_label_new("third");
    gtk_notebook_append_page(GTK_NOTEBOOK(notebook), other_page, gtk_label_new("3"));
    tab->nb = notebook;
    app->editors = g_list_append(NULL, tab);
    second = NULL;
    if (gtk_side_pick(4) == 0) {
        second = tab_new(tab->buffer);
        second->name = g_strdup(name);
        app->editors = g_list_append(app->editors, second);
    }
    CALL(editor_modes_init_watch_hooks)();
    CALL(editor_modes_init_tab)(app, tab);
    gtk_window_present(GTK_WINDOW(win));
    for (gint i = 0; i < 400 && !gtk_window_is_active(GTK_WINDOW(win)); i++) gtk_side_wait(win, 5);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(notebook), 1);
    gtk_side_wait(win, 20);
    gtk_text_buffer_remove_selection_clipboard(tab->buffer, gtk_widget_get_primary_clipboard(tab->view));
    if (tab->path != NULL && tab->path[0] != '\0') editor_watch_record(tab);
    move_cursor();
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "round %u name %s path %d second %d", round, name != NULL ? name : "-", pk,
                           second != NULL);
    state_dump(s);
    gtk_side_record("start", s->str);
    g_string_free(s, TRUE);
}

static void world_free(void) {
    editor_watch_free(app); /* its file monitors (by app->editors) */
    /* As editor.c closes a tab: its page (the view) destroyed while the tab
     * is alive (code_help's and code_complete's view-destroy handlers read
     * it), then the state freed */
    gtk_window_destroy(GTK_WINDOW(win));
    gtk_side_wait(NULL, 10);
    tab_free(tab);
    tab = NULL;
    if (second != NULL) {
        tab_free(second); /* (its widgets, never shown, left) */
        second = NULL;
    }
    g_list_free(app->editors);
    app->editors = NULL;
    g_free(app->base_dir);
    g_free(app);
    app = NULL;
    files_clear();
}

static void step(GString* s) {
    gint what = gtk_side_pick(30);
    g_string_append_printf(s, "op %d", what);
    if (what <= 6) {
        Combo c = COMBOS[gtk_side_pick(G_N_ELEMENTS(COMBOS))];
        EditorModeState* st = tab->mode_state;
        if (st != NULL && gtk_side_pick(4) == 0) {
            /* a prefix or the C-u flag pending */
            gint k = gtk_side_pick(3);
            if (k == 0) st->emacs_prefix = gtk_side_pick(4);
            if (k == 1) st->org_prefix = gtk_side_pick(2);
            if (k == 2) st->emacs_universal_arg = TRUE;
        }
        if (gtk_side_pick(3) == 0) move_cursor();
        gboolean odd = gtk_side_pick(25) == 0;
        gboolean r = CALL(editor_modes_handle_key)(app, odd ? NULL : tab, c.keyval, 0, c.mods);
        g_string_append_printf(s, " key %s %d -> %d", gdk_keyval_name(c.keyval), c.mods, r);
    } else if (what == 7) {
        EditorMode m = gtk_side_pick(4);
        if (gtk_side_pick(4) == 0) {
            g_free(tab->name);
            tab->name = g_strdup(GTK_SIDE_SOME(NAMES));
        }
        CALL(editor_modes_apply_mode)(gtk_side_pick(5) ? app : NULL, gtk_side_pick(25) ? tab : NULL, m);
        g_string_append_printf(s, " apply %d", m);
    } else if (what == 8) {
        static const gint WIDTHS[] = {-1, 0, 5, 10, 40};
        GtkJustification j = gtk_side_pick(4);
        gint w = WIDTHS[gtk_side_pick(5)];
        if (gtk_side_pick(2)) move_cursor();
        CALL(editor_mode_align_text)(gtk_side_pick(25) ? tab : NULL, j, w);
        g_string_append_printf(s, " align %d %d", j, w);
    } else if (what == 9) {
        static const gint WIDTHS[] = {0, 15, 21, 25, 40};
        gint w = WIDTHS[gtk_side_pick(5)];
        if (gtk_side_pick(2)) move_cursor();
        CALL(editor_mode_format_paragraph)(gtk_side_pick(25) ? tab : NULL, w);
        g_string_append_printf(s, " fill %d", w);
    } else if (what == 10) {
        gint m = gtk_side_pick(5);
        if (gtk_side_pick(2)) move_cursor();
        CALL(editor_mode_change_case)(gtk_side_pick(25) ? tab : NULL, m);
        g_string_append_printf(s, " case %d", m);
    } else if (what == 11) {
        gboolean un = gtk_side_pick(2);
        if (gtk_side_pick(2)) move_cursor();
        CALL(editor_mode_indent_selection)(gtk_side_pick(25) ? tab : NULL, un);
        g_string_append_printf(s, " indent %d", un);
    } else if (what == 12) {
        const gchar* q = GTK_SIDE_SOME(QUERIES);
        gboolean fwd = gtk_side_pick(2), wrap = gtk_side_pick(2);
        if (gtk_side_pick(2)) move_cursor();
        gboolean r = CALL(editor_mode_find_next)(gtk_side_pick(25) ? tab : NULL, q, fwd, wrap);
        g_string_append_printf(s, " find '%s' %d %d -> %d", q ? q : "(null)", fwd, wrap, r);
    } else if (what == 13) {
        const gchar* q = GTK_SIDE_SOME(QUERIES);
        const gchar* rp = GTK_SIDE_SOME(REPLACEMENTS);
        gboolean all = gtk_side_pick(3) == 0;
        if (gtk_side_pick(2)) move_cursor();
        if (q != NULL && gtk_side_pick(3) == 0) CALL(editor_mode_find_next)(tab, q, TRUE, TRUE);
        gint r = CALL(editor_mode_replace)(gtk_side_pick(25) ? tab : NULL, q, rp, all);
        g_string_append_printf(s, " replace '%s' '%s' %d -> %d", q ? q : "(null)", rp ? rp : "(null)", all, r);
    } else if (what == 14) {
        static const gint LINES[] = {-3, 0, 1, 2, 3, 5, 999};
        gint l = LINES[gtk_side_pick(7)];
        CALL(editor_mode_goto_line)(gtk_side_pick(25) ? tab : NULL, l);
        g_string_append_printf(s, " goto %d", l);
    } else if (what == 15) {
        gboolean t = gtk_side_pick(2);
        EditorTab* tt = gtk_side_pick(25) ? tab : NULL;
        gboolean r = t ? CALL(editor_mode_toggle_wrap)(tt) : CALL(editor_mode_get_wrap)(tt);
        g_string_append_printf(s, " wrap %d -> %d", t, r);
    } else if (what == 16) {
        gchar* abs = g_build_filename(dir, "sub.c", NULL);
        gchar* missing = g_build_filename(dir, "no", "such", "x.txt", NULL);
        const gchar* const PATHS[] = {"out.txt", abs, missing, "", NULL, "srv:/x", "out.txt"};
        gint k = gtk_side_pick(7);
        gboolean r = CALL(editor_save_tab_as)(gtk_side_pick(4) ? app : NULL, gtk_side_pick(25) ? tab : NULL, PATHS[k]);
        g_string_append_printf(s, " save_as %d -> %d", k, r);
        g_free(abs);
        g_free(missing);
    } else if (what == 17) {
        gint k = gtk_side_pick(4);
        if (k == 0) CALL(editor_modes_update_status)(gtk_side_pick(25) ? tab : NULL);
        if (k == 1) CALL(editor_modes_refresh_bars)(gtk_side_pick(10) ? app : NULL);
        if (k == 2) CALL(editor_modes_refresh_git)(gtk_side_pick(10) ? app : NULL);
        if (k == 3) {
            /* the view passive: another view has the cursor */
            tab->view_passive = !tab->view_passive;
            if (tab->view_insert == NULL) {
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(tab->buffer, &it,
                                                   gtk_side_pick(gtk_text_buffer_get_char_count(tab->buffer) + 1));
                tab->view_insert = gtk_text_buffer_create_mark(tab->buffer, NULL, &it, FALSE);
            }
            CALL(editor_modes_update_status)(tab);
        }
        g_string_append_printf(s, " status %d", k);
    } else if (what == 18) {
        tab->line_ending = GTK_SIDE_SOME(ENDINGS);
        if (gtk_side_pick(2)) tab->final_break = BREAKS[gtk_side_pick(4)];
        if (second != NULL && gtk_side_pick(2)) second->final_break = BREAKS[gtk_side_pick(4)];
        if (gtk_side_pick(3) == 0) {
            GtkTextIter a, e;
            gtk_text_buffer_get_bounds(tab->buffer, &a, &e);
            gtk_text_buffer_delete(tab->buffer, &a, &e);
        }
        gchar* t = CALL(editor_tab_file_text)(tab);
        gchar* esc = g_strescape(t, NULL);
        g_string_append_printf(s, " file_text <%s>", esc);
        g_free(esc);
        g_free(t);
    } else if (what == 19) {
        Combo c = COMBOS[gtk_side_pick(G_N_ELEMENTS(COMBOS))];
        gint k = gtk_side_pick(5);
        if (k == 0) gtk_widget_grab_focus(tab->view);
        if (k == 1) gtk_root_set_focus(GTK_ROOT(win), NULL);
        app->last_focused_editor = gtk_side_pick(4) ? tab : NULL;
        gboolean r = CALL(editor_modes_claims_key)(gtk_side_pick(20) ? app : NULL, c.keyval, c.mods);
        g_string_append_printf(s, " claims %s %d -> %d", gdk_keyval_name(c.keyval), c.mods, r);
    } else if (what == 20) {
        gint st = gtk_side_pick(2) ? 1 : -1;
        if (gtk_side_pick(4) == 0) gtk_notebook_set_current_page(GTK_NOTEBOOK(notebook), gtk_side_pick(3));
        CALL(editor_modes_step_tab)(gtk_side_pick(25) ? tab : NULL, st);
        g_string_append_printf(s, " step_tab %d", st);
    } else if (what == 21) {
        EditorModeState* st = tab->mode_state;
        if (st != NULL) {
            st->emacs_prefix = gtk_side_pick(2) ? gtk_side_pick(4) : 0;
            st->org_prefix = gtk_side_pick(3) == 0;
            st->emacs_universal_arg = gtk_side_pick(3) == 0;
        }
        CALL(editor_modes_cancel_pending)(gtk_side_pick(25) ? tab : NULL);
        g_string_append(s, " cancel");
    } else if (what == 22) {
        const gchar* m = GTK_SIDE_SOME(MESSAGES);
        CALL(editor_mode_message)(gtk_side_pick(25) ? tab : NULL, m);
        g_string_append_printf(s, " message %s", m ? m : "(null)");
    } else if (what == 23) {
        if (gtk_side_pick(2)) gtk_text_buffer_set_modified(tab->buffer, gtk_side_pick(2));
        if (gtk_side_pick(3) == 0) tab->is_buffer = !tab->is_buffer;
        if (gtk_side_pick(3) == 0) {
            g_free(tab->name);
            tab->name = g_strdup(GTK_SIDE_SOME(NAMES));
        }
        if (tab->name != NULL) CALL(editor_tab_label_update)(tab);
        g_string_append(s, " label_update");
    } else if (what == 24) {
        GtkWidget* label = gtk_label_new("a long label to clip");
        CALL(editor_bar_label_shrinkable)(label, gtk_side_pick(4));
        GtkWidget* clip = CALL(editor_bar_clip)(label);
        gtk_widget_set_hexpand(label, gtk_side_pick(2));
        g_object_ref_sink(clip);
        g_string_append_printf(s, " clip ell %d %s policy-h %d hexpand %d target %d natural %d",
                               gtk_label_get_ellipsize(GTK_LABEL(label)), G_OBJECT_TYPE_NAME(clip),
                               GTK_IS_SCROLLED_WINDOW(clip), gtk_widget_get_hexpand(clip), gtk_widget_get_can_target(clip),
                               gtk_scrolled_window_get_propagate_natural_height(GTK_SCROLLED_WINDOW(clip)));
        GtkPolicyType h, v;
        gtk_scrolled_window_get_policy(GTK_SCROLLED_WINDOW(clip), &h, &v);
        g_string_append_printf(s, " %d %d child %d", h, v, gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(clip)) == label);
        g_object_unref(clip);
        CALL(editor_modes_load_css)();
    } else if (what == 25) {
        /* the state freed (as when the tab closes; init_tab again on the
         * same buffer would connect its handlers twice, never done): the
         * next step starts a new world */
        CALL(editor_modes_free_tab)(gtk_side_pick(10) ? tab : NULL);
        CALL(editor_modes_free_tab)(tab);
        renew = TRUE;
        g_string_append(s, " free");
    } else if (what == 26) {
        /* the file changed on disk: the watch and the module's hooks */
        if (tab->path != NULL && tab->path[0] != '\0') {
            if (gtk_side_pick(2)) editor_watch_record(tab);
            g_file_set_contents(tab->path, gtk_side_pick(2) ? "changed\nfile\n" : "other", -1, NULL);
            if (tab->mode_state != NULL && gtk_side_pick(2)) tab->mode_state->emacs_auto_revert = gtk_side_pick(2);
            if (gtk_side_pick(3) == 0) gtk_text_buffer_set_modified(tab->buffer, TRUE);
            /* the same mtime as recorded is not a change: a later one */
            GFile* f = g_file_new_for_path(tab->path);
            GFileInfo* info = g_file_info_new();
            GDateTime* dt = g_date_time_new_now_utc();
            GDateTime* later = g_date_time_add_seconds(dt, 5 + gtk_side_pick(5));
            g_file_info_set_modification_date_time(info, later);
            g_file_set_attributes_from_info(f, info, G_FILE_QUERY_INFO_NONE, NULL, NULL);
            g_date_time_unref(later);
            g_date_time_unref(dt);
            g_object_unref(info);
            g_object_unref(f);
            editor_watch_check_tab(app, tab, gtk_side_pick(2));
            g_string_append(s, " disk changed");
        }
    } else if (what == 27) {
        gchar* text = random_text();
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
        gtk_text_buffer_insert(tab->buffer, &it, text, -1);
        g_free(text);
        g_string_append(s, " typed");
    } else {
        move_cursor();
        g_string_append(s, " moved");
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    dir = g_build_filename(gtk_side_dir, C ? "side-c" : "side-rust", NULL);
    g_mkdir_with_parents(dir, 0755);
    /* save as without app nor path: by "." (the folder of "."), here */
    g_chdir(dir);
    tmp_re = g_regex_new("\\.[A-Za-z0-9]{6}\xe2\x80\x9d", 0, 0, NULL); /* ...x.ABC123” */
    for (guint round = 0; round < rounds; round++) {
        world_new(round);
        GString* s = g_string_new(NULL);
        gint steps = 6 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            if (renew) {
                renew = FALSE;
                world_free();
                world_new(round);
            }
            step(s);
            gtk_side_settle(win);
            state_dump(s);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        world_free();
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_modes", run);
}

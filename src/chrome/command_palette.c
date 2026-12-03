/* The command palette (see command_palette.h) */
#include "chrome/command_palette.h"
#include "chrome/preferences.h"
#include "code/code_actions.h"
#include "code/code_goto.h"
#include "code/code_help.h"
#include "code/code_nav.h"
#include "code/code_problems.h"
#include "code/code_refs.h"
#include "code/code_rename.h"
#include "code/code_symbols.h"
#include "code/code_workspace_symbols.h"
#include "core/app_events.h"
#include "core/i18n.h"
#include "debug/debug_session.h"
#include "editor/editor.h"
#include "editor/editor_expand.h"
#include "editor/editor_fold.h"
#include "editor/editor_lines.h"
#include "editor/editor_modes.h"
#include "editor/editor_tagbar.h"
#include "search/fuzzy_match.h"
#include "search/project_search.h"
#include "search/quick_open.h"
#include "tasks/task_run.h"
#include "terminal/terminal.h"
#include "theme/palette.h"
#include "widgets/dialog.h"

#include <string.h>

#define RESPONSE_RUN 1
#define RECENT_MAX 8

/* A command: run on the app, and on the current editor tab when it needs
 * one (tab: NULL otherwise) */
typedef void (*CommandFunc)(AppData* app, EditorTab* tab);

typedef struct {
    const gchar* id;     /* kept in the recent list */
    const gchar* label;  /* N_() */
    const gchar* keys;   /* in Notepad mode or globally, or NULL */
    gboolean needs_tab;
    CommandFunc run;
} Command;

static void msg(EditorTab* tab, const gchar* text) {
    editor_mode_message(tab, text);
}

/* --- The commands --- */

static void c_format(AppData* a, EditorTab* t) { code_actions_format(a, t, TRUE, msg); }
static void c_format_sel(AppData* a, EditorTab* t) { code_actions_format(a, t, FALSE, msg); }
static void c_actions(AppData* a, EditorTab* t) { code_actions_show(a, t, msg); }
static void c_rename(AppData* a, EditorTab* t) { code_rename_start(a, t, msg); }
static void c_definition(AppData* a, EditorTab* t) { code_nav_goto_definition(a, t, FALSE, msg); }
static void c_declaration(AppData* a, EditorTab* t) { code_nav_goto_definition(a, t, TRUE, msg); }
static void c_references(AppData* a, EditorTab* t) { code_refs_find(a, t, msg); }
static void c_expand(AppData* a, EditorTab* t) {
    (void)a;
    if (!editor_expand_run(t, TRUE, 1)) msg(t, _("No larger selection"));
}
static void c_shrink(AppData* a, EditorTab* t) {
    (void)a;
    if (!editor_expand_run(t, FALSE, 1)) msg(t, _("No smaller selection"));
}
static void c_implementation(AppData* a, EditorTab* t) { code_goto_implementation(a, t, FALSE, msg); }
static void c_type_definition(AppData* a, EditorTab* t) { code_goto_implementation(a, t, TRUE, msg); }
static void fold(EditorTab* t, EditorFoldAction action) {
    if (!editor_fold_run(t, action)) msg(t, _("No fold here"));
}
static void c_fold(AppData* a, EditorTab* t) { (void)a; fold(t, EDITOR_FOLD_CLOSE); }
static void c_unfold(AppData* a, EditorTab* t) { (void)a; fold(t, EDITOR_FOLD_OPEN); }
static void c_fold_all(AppData* a, EditorTab* t) { (void)a; fold(t, EDITOR_FOLD_CLOSE_EVERYTHING); }
static void c_unfold_all(AppData* a, EditorTab* t) { (void)a; fold(t, EDITOR_FOLD_OPEN_EVERYTHING); }
static void c_back(AppData* a, EditorTab* t) { code_nav_back(a, t, msg); }
static void c_forward(AppData* a, EditorTab* t) { code_nav_forward(a, t, msg); }
static void c_symbols(AppData* a, EditorTab* t) { code_symbols_show(a, t, msg); }
static void c_ws_symbols(AppData* a, EditorTab* t) { code_workspace_symbols_show(a, t, msg); }
static void c_problems(AppData* a, EditorTab* t) { code_problems_show(a, t); }
static void c_next_problem(AppData* a, EditorTab* t) { code_problems_step(a, t, TRUE, msg); }
static void c_prev_problem(AppData* a, EditorTab* t) { code_problems_step(a, t, FALSE, msg); }
static void c_help(AppData* a, EditorTab* t) { code_help_show(a, t); }
static void c_signature(AppData* a, EditorTab* t) { code_help_signature(a, t); }
static void c_tagbar(AppData* a, EditorTab* t) { editor_tagbar_toggle(a, t, msg); }
static void c_comment(AppData* a, EditorTab* t) {
    (void)a;
    if (!editor_lines_toggle_comment(t)) msg(t, _("No comments known for this file type"));
}
static void c_move_up(AppData* a, EditorTab* t) { (void)a; editor_lines_move(t, -1); }
static void c_move_down(AppData* a, EditorTab* t) { (void)a; editor_lines_move(t, 1); }
static void c_copy_up(AppData* a, EditorTab* t) { (void)a; editor_lines_duplicate(t, -1); }
static void c_copy_down(AppData* a, EditorTab* t) { (void)a; editor_lines_duplicate(t, 1); }
static void c_delete_line(AppData* a, EditorTab* t) { (void)a; editor_lines_delete(t); }
static void c_indent(AppData* a, EditorTab* t) { (void)a; editor_mode_indent_selection(t, FALSE); }
static void c_unindent(AppData* a, EditorTab* t) { (void)a; editor_mode_indent_selection(t, TRUE); }
static void c_upper(AppData* a, EditorTab* t) { (void)a; editor_mode_change_case(t, CASE_UPPER); }
static void c_lower(AppData* a, EditorTab* t) { (void)a; editor_mode_change_case(t, CASE_LOWER); }
static void c_wrap(AppData* a, EditorTab* t) { (void)a; editor_mode_toggle_wrap(t); }
static void c_numbers(AppData* a, EditorTab* t) { editor_toggle_line_numbers(a, t); }
static void c_save(AppData* a, EditorTab* t) { (void)t; editor_save_current(a); }
static void c_save_all(AppData* a, EditorTab* t) { (void)t; editor_save_all_buffers(a); }
static void c_close(AppData* a, EditorTab* t) { (void)t; editor_close_current(a); }
static void c_debug(AppData* a, EditorTab* t) { debug_start_or_continue(a, t); }
static void c_debug_stop(AppData* a, EditorTab* t) { (void)t; debug_stop(a); }
static void c_debug_choose(AppData* a, EditorTab* t) { debug_choose_and_start(a, t); }
static void c_breakpoint(AppData* a, EditorTab* t) { debug_toggle_breakpoint(a, t); }
static void c_quick_open(AppData* a, EditorTab* t) { (void)t; quick_open_show(a); }
static void c_recent(AppData* a, EditorTab* t) { (void)t; quick_open_show_recent(a); }
static void c_search(AppData* a, EditorTab* t) { (void)t; project_search_show(a); }
static void c_task(AppData* a, EditorTab* t) { (void)t; task_run_again(a); }
static void c_task_choose(AppData* a, EditorTab* t) { (void)t; task_run_choose(a); }
static void c_task_stop(AppData* a, EditorTab* t) {
    (void)t;
    if (!task_run_stop(a)) app_notice(a, _("No task is running"), FALSE);
}
static void c_terminal(AppData* a, EditorTab* t) { (void)t; terminal_open(a, FALSE, NULL); }
static void c_terminal_below(AppData* a, EditorTab* t) { (void)t; terminal_open(a, TRUE, NULL); }
static void c_preferences(AppData* a, EditorTab* t) { (void)t; preferences_show(a, NULL); }
static void c_themes(AppData* a, EditorTab* t) { (void)t; preferences_show(a, PREFERENCES_APPEARANCE); }
static void c_quit(AppData* a, EditorTab* t) { (void)t; app_emit(a, APP_EVENT_QUIT); }

static const Command COMMANDS[] = {
    { "format", N_("Format Document"), "Shift+Alt+F", TRUE, c_format },
    { "format-selection", N_("Format Selection"), "Ctrl+K Ctrl+F", TRUE, c_format_sel },
    { "code-actions", N_("Code Actions…"), "Ctrl+.", TRUE, c_actions },
    { "rename", N_("Rename Symbol…"), "Shift+F2", TRUE, c_rename },
    { "definition", N_("Go to Definition"), "F12", TRUE, c_definition },
    { "declaration", N_("Go to Declaration"), "Ctrl+F12", TRUE, c_declaration },
    { "references", N_("Find All References"), "Shift+F12", TRUE, c_references },
    { "implementation", N_("Go to Implementations"), "Ctrl+Shift+F12", TRUE, c_implementation },
    { "type-definition", N_("Go to Type Definition"), NULL, TRUE, c_type_definition },
    { "back", N_("Go Back"), "Ctrl+Alt+-", TRUE, c_back },
    { "forward", N_("Go Forward"), "Ctrl+Shift+-", TRUE, c_forward },
    { "symbols", N_("Go to Symbol in File…"), "Ctrl+Shift+O", TRUE, c_symbols },
    { "workspace-symbols", N_("Go to Symbol in Project…"), "Ctrl+Alt+O", TRUE, c_ws_symbols },
    { "problems", N_("Show Problems"), "Ctrl+Shift+M", TRUE, c_problems },
    { "next-problem", N_("Go to Next Problem"), "F8", TRUE, c_next_problem },
    { "previous-problem", N_("Go to Previous Problem"), "Shift+F8", TRUE, c_prev_problem },
    { "help", N_("Show Help Card"), "Ctrl+K Ctrl+I", TRUE, c_help },
    { "signature", N_("Show Signature"), "Ctrl+Shift+Space", TRUE, c_signature },
    { "tagbar", N_("Toggle Tagbar"), "Ctrl+K Ctrl+O", TRUE, c_tagbar },
    { "expand-selection", N_("Expand Selection"), "Shift+Alt+Right", TRUE, c_expand },
    { "shrink-selection", N_("Shrink Selection"), "Shift+Alt+Left", TRUE, c_shrink },
    { "fold", N_("Fold"), "Ctrl+Shift+[", TRUE, c_fold },
    { "unfold", N_("Unfold"), "Ctrl+Shift+]", TRUE, c_unfold },
    { "fold-all", N_("Fold All"), "Ctrl+K Ctrl+0", TRUE, c_fold_all },
    { "unfold-all", N_("Unfold All"), "Ctrl+K Ctrl+J", TRUE, c_unfold_all },
    { "comment", N_("Toggle Line Comment"), "Ctrl+/", TRUE, c_comment },
    { "move-up", N_("Move Line Up"), "Alt+Up", TRUE, c_move_up },
    { "move-down", N_("Move Line Down"), "Alt+Down", TRUE, c_move_down },
    { "copy-up", N_("Copy Line Up"), "Shift+Alt+Up", TRUE, c_copy_up },
    { "copy-down", N_("Copy Line Down"), "Shift+Alt+Down", TRUE, c_copy_down },
    { "delete-line", N_("Delete Line"), "Ctrl+Shift+K", TRUE, c_delete_line },
    { "indent", N_("Indent Lines"), "Tab", TRUE, c_indent },
    { "unindent", N_("Outdent Lines"), "Shift+Tab", TRUE, c_unindent },
    { "upper", N_("Transform to Uppercase"), NULL, TRUE, c_upper },
    { "lower", N_("Transform to Lowercase"), NULL, TRUE, c_lower },
    { "wrap", N_("Toggle Word Wrap"), NULL, TRUE, c_wrap },
    { "line-numbers", N_("Toggle Line Numbers"), "Ctrl+Alt+N", TRUE, c_numbers },
    { "debug", N_("Start Debugging or Continue"), "F5", TRUE, c_debug },
    { "debug-choose", N_("Choose the Program and Start Debugging…"), "Ctrl+F5", TRUE, c_debug_choose },
    { "debug-stop", N_("Stop Debugging"), "Shift+F5", FALSE, c_debug_stop },
    { "breakpoint", N_("Toggle Breakpoint"), "F9", TRUE, c_breakpoint },
    { "save", N_("Save"), "Ctrl+S", TRUE, c_save },
    { "save-all", N_("Save All"), NULL, TRUE, c_save_all },
    { "close", N_("Close Editor"), "Ctrl+W", TRUE, c_close },
    { "quick-open", N_("Go to File…"), "Ctrl+P", FALSE, c_quick_open },
    { "recent", N_("Open Recent…"), "Alt+R", FALSE, c_recent },
    { "search", N_("Search in Files…"), "Ctrl+Shift+F", FALSE, c_search },
    { "task", N_("Run Task"), "F7", FALSE, c_task },
    { "task-choose", N_("Choose and Run Task…"), "Shift+F7", FALSE, c_task_choose },
    { "task-stop", N_("Stop Task"), "Ctrl+F7", FALSE, c_task_stop },
    { "terminal", N_("New Terminal"), "Ctrl+T", FALSE, c_terminal },
    { "terminal-below", N_("New Terminal Below"), "Ctrl+Shift+T", FALSE, c_terminal_below },
    { "preferences", N_("Preferences…"), "Ctrl+,", FALSE, c_preferences },
    { "themes", N_("Themes and Fonts…"), "Alt+T", FALSE, c_themes },
    { "quit", N_("Quit"), "Ctrl+Q", FALSE, c_quit },
};

/* The ids of the commands run last, most recent first (this session) */
static GPtrArray* recent_ids;

static gint recent_rank(const gchar* id) {
    for (guint i = 0; recent_ids != NULL && i < recent_ids->len; i++) {
        if (strcmp(g_ptr_array_index(recent_ids, i), id) == 0) return (gint)i;
    }
    return -1;
}

static void remember(const gchar* id) {
    if (recent_ids == NULL) recent_ids = g_ptr_array_new();
    gint at = recent_rank(id);
    if (at >= 0) g_ptr_array_remove_index(recent_ids, (guint)at);
    g_ptr_array_insert(recent_ids, 0, (gpointer)id); /* the table's static strings */
    if (recent_ids->len > RECENT_MAX) g_ptr_array_set_size(recent_ids, RECENT_MAX);
}

/* --- The dialog --- */

typedef struct {
    AppData* app;
    EditorTab* tab;          /* current editor tab when opened, or NULL */
    GtkWidget* dialog;
    GtkWidget* entry;
    GtkWidget* list;
    GtkStringList* shown;    /* the labels listed */
    GArray* shown_index;     /* their indexes in COMMANDS */
    GtkSingleSelection* selection;
    gchar* query;
} Palette;

static void palette_free(Palette* p) {
    g_array_unref(p->shown_index);
    g_free(p->query);
    g_free(p);
}

static gboolean available(const Palette* p, const Command* c) {
    return !c->needs_tab || p->tab != NULL;
}

typedef struct {
    gint score;
    guint index;
} Scored;

static gint compare_scored(gconstpointer a, gconstpointer b) {
    const Scored* x = a;
    const Scored* y = b;
    if (x->score != y->score) return y->score - x->score;
    return (gint)x->index - (gint)y->index;
}

static void refilter(Palette* p) {
    gboolean empty = p->query == NULL || p->query[0] == '\0';
    GArray* scored = g_array_new(FALSE, FALSE, sizeof(Scored));
    for (guint i = 0; i < G_N_ELEMENTS(COMMANDS); i++) {
        const Command* c = &COMMANDS[i];
        if (!available(p, c)) continue;
        gint score = fuzzy_match_score(p->query, _(c->label));
        if (score < 0) continue;
        gint rank = recent_rank(c->id);
        if (empty) score = rank >= 0 ? G_MAXINT / 2 - rank : 0; /* the last run first, then the table */
        else if (rank >= 0) score += RECENT_MAX - rank;       /* ties go to the recent ones */
        Scored s = { score, i };
        g_array_append_val(scored, s);
    }
    g_array_sort(scored, compare_scored);
    const gchar** labels = g_new0(const gchar*, scored->len + 1);
    g_array_set_size(p->shown_index, 0);
    for (guint i = 0; i < scored->len; i++) {
        guint idx = g_array_index(scored, Scored, i).index;
        labels[i] = _(COMMANDS[idx].label);
        g_array_append_val(p->shown_index, idx);
    }
    gtk_string_list_splice(p->shown, 0, g_list_model_get_n_items(G_LIST_MODEL(p->shown)), labels);
    g_free(labels);
    if (scored->len > 0) {
        gtk_single_selection_set_selected(p->selection, 0);
        gtk_list_view_scroll_to(GTK_LIST_VIEW(p->list), 0, GTK_LIST_SCROLL_NONE, NULL);
    }
    g_array_unref(scored);
}

static void on_search_changed(GtkSearchEntry* entry, gpointer data) {
    Palette* p = data;
    g_free(p->query);
    p->query = g_strdup(gtk_editable_get_text(GTK_EDITABLE(entry)));
    refilter(p);
}

static void run_selected(Palette* p) {
    guint pos = gtk_single_selection_get_selected(p->selection);
    if (pos == GTK_INVALID_LIST_POSITION || pos >= p->shown_index->len) return;
    const Command* c = &COMMANDS[g_array_index(p->shown_index, guint, pos)];
    AppData* app = p->app;
    EditorTab* tab = p->tab;
    app_dialog_destroy(APP_DIALOG(p->dialog)); /* frees p; the focus goes back */
    if (c->needs_tab && (tab == NULL || g_list_find(app->editors, tab) == NULL)) return;
    remember(c->id);
    c->run(app, c->needs_tab ? tab : NULL);
}

static void on_response(AppDialog* dialog, gint response, gpointer data) {
    if (response == RESPONSE_RUN) {
        run_selected(data);
        return;
    }
    app_dialog_destroy(dialog);
}

static void on_activate_row(GtkListView* view, guint position, gpointer data) {
    (void)view;
    Palette* p = data;
    gtk_single_selection_set_selected(p->selection, position);
    run_selected(p);
}

static void move_selection(Palette* p, gint delta) {
    guint n = g_list_model_get_n_items(G_LIST_MODEL(p->shown));
    if (n == 0) return;
    guint cur = gtk_single_selection_get_selected(p->selection);
    gint next = cur == GTK_INVALID_LIST_POSITION ? 0 : CLAMP((gint)cur + delta, 0, (gint)n - 1);
    gtk_single_selection_set_selected(p->selection, (guint)next);
    gtk_list_view_scroll_to(GTK_LIST_VIEW(p->list), (guint)next, GTK_LIST_SCROLL_NONE, NULL);
}

/* Up / Down (Ctrl+N / Ctrl+P, Ctrl+J / Ctrl+K), Page Up / Down move in the
 * list, Enter runs, Escape cancels */
static gboolean on_entry_key(GtkEventControllerKey* ctrl, guint keyval, guint keycode, GdkModifierType state,
                             gpointer data) {
    (void)ctrl;
    (void)keycode;
    Palette* p = data;
    switch (keyval) {
    case GDK_KEY_Down: case GDK_KEY_KP_Down: move_selection(p, 1); return TRUE;
    case GDK_KEY_Up: case GDK_KEY_KP_Up: move_selection(p, -1); return TRUE;
    case GDK_KEY_Page_Down: case GDK_KEY_KP_Page_Down: move_selection(p, 10); return TRUE;
    case GDK_KEY_Page_Up: case GDK_KEY_KP_Page_Up: move_selection(p, -10); return TRUE;
    case GDK_KEY_Return: case GDK_KEY_KP_Enter: case GDK_KEY_ISO_Enter: run_selected(p); return TRUE;
    case GDK_KEY_Escape: app_dialog_response(APP_DIALOG(p->dialog), APP_RESPONSE_CANCEL); return TRUE;
    default: break;
    }
    if ((state & GDK_CONTROL_MASK) != 0) {
        switch (gdk_keyval_to_lower(keyval)) {
        case GDK_KEY_n: case GDK_KEY_j: move_selection(p, 1); return TRUE;
        case GDK_KEY_p: case GDK_KEY_k: move_selection(p, -1); return TRUE;
        default: break;
        }
    }
    return FALSE;
}

static void on_setup(GtkSignalListItemFactory* f, GtkListItem* item, gpointer data) {
    (void)f;
    (void)data;
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 12);
    gtk_widget_set_margin_start(box, 6);
    gtk_widget_set_margin_end(box, 6);
    GtkWidget* label = gtk_label_new(NULL);
    gtk_label_set_xalign(GTK_LABEL(label), 0.0f);
    gtk_label_set_ellipsize(GTK_LABEL(label), PANGO_ELLIPSIZE_END);
    gtk_widget_set_hexpand(label, TRUE);
    gtk_box_append(GTK_BOX(box), label);
    GtkWidget* keys = gtk_label_new(NULL);
    gtk_widget_add_css_class(keys, "dim-label");
    gtk_box_append(GTK_BOX(box), keys);
    gtk_list_item_set_child(item, box);
}

/* The label, the characters matched highlighted, and its keys */
static void on_bind(GtkSignalListItemFactory* f, GtkListItem* item, gpointer data) {
    (void)f;
    Palette* p = data;
    guint pos = gtk_list_item_get_position(item);
    if (pos >= p->shown_index->len) return;
    const Command* c = &COMMANDS[g_array_index(p->shown_index, guint, pos)];
    const gchar* label = _(c->label);
    gsize* hits = p->query != NULL && p->query[0] != '\0' ? fuzzy_match_positions(p->query, label) : NULL;
    GString* markup = g_string_new(NULL);
    const gchar* accent = palette_color(PAL_ACCENT_FG);
    for (const gchar* ch = label; *ch != '\0'; ch = g_utf8_next_char(ch)) {
        const gchar* next = g_utf8_next_char(ch);
        gboolean hit = FALSE;
        for (const gsize* q = hits; q != NULL && *q != G_MAXSIZE; q++) {
            if (*q >= (gsize)(ch - label) && *q < (gsize)(next - label)) hit = TRUE;
        }
        gchar* esc = g_markup_escape_text(ch, next - ch);
        if (hit) {
            g_string_append_printf(markup, "<span foreground=\"%s\"><b>%s</b></span>", accent, esc);
        } else {
            g_string_append(markup, esc);
        }
        g_free(esc);
    }
    g_free(hits);
    GtkWidget* row = gtk_list_item_get_child(item);
    gtk_label_set_markup(GTK_LABEL(gtk_widget_get_first_child(row)), markup->str);
    g_string_free(markup, TRUE);
    /* Keys: those of Notepad mode, and of the window (an editor command in
     * Vim or Emacs mode has keys of its own: see the help) */
    gboolean notepad = p->tab == NULL || p->tab->mode == EDITOR_MODE_NOTEPAD;
    const gchar* keys = c->keys != NULL && (notepad || !c->needs_tab) ? c->keys : "";
    gtk_label_set_text(GTK_LABEL(gtk_widget_get_last_child(row)), keys);
}

void command_palette_show(AppData* app) {
    if (app == NULL || app->window == NULL || app_dialog_is_open(app->window)) return;
    Palette* p = g_new0(Palette, 1);
    p->app = app;
    p->tab = editor_current_tab(app);
    p->query = g_strdup("");
    p->shown_index = g_array_new(FALSE, FALSE, sizeof(guint));
    p->dialog = app_dialog_new(_("Commands"), app->window, _("_Cancel"), APP_RESPONSE_CANCEL, _("_Run"),
                               RESPONSE_RUN, NULL);
    app_dialog_set_width(APP_DIALOG(p->dialog), 560);
    app_dialog_set_default_response(APP_DIALOG(p->dialog), RESPONSE_RUN);
    GtkWidget* area = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_margin_top(area, 14);
    gtk_widget_set_margin_bottom(area, 14);
    gtk_widget_set_margin_start(area, 16);
    gtk_widget_set_margin_end(area, 16);
    gtk_box_append(GTK_BOX(app_dialog_get_content_area(APP_DIALOG(p->dialog))), area);

    p->entry = gtk_search_entry_new();
    gtk_search_entry_set_placeholder_text(GTK_SEARCH_ENTRY(p->entry), _("Type part of a command"));
    gtk_search_entry_set_search_delay(GTK_SEARCH_ENTRY(p->entry), 30);
    g_signal_connect(p->entry, "search-changed", G_CALLBACK(on_search_changed), p);
    GtkEventController* keys = gtk_event_controller_key_new();
    gtk_event_controller_set_propagation_phase(keys, GTK_PHASE_CAPTURE);
    g_signal_connect(keys, "key-pressed", G_CALLBACK(on_entry_key), p);
    gtk_widget_add_controller(p->entry, keys);
    gtk_box_append(GTK_BOX(area), p->entry);

    p->shown = gtk_string_list_new(NULL);
    p->selection = gtk_single_selection_new(G_LIST_MODEL(p->shown)); /* takes p->shown */
    GtkListItemFactory* factory = gtk_signal_list_item_factory_new();
    g_signal_connect(factory, "setup", G_CALLBACK(on_setup), p);
    g_signal_connect(factory, "bind", G_CALLBACK(on_bind), p);
    p->list = gtk_list_view_new(GTK_SELECTION_MODEL(p->selection), factory);
    g_signal_connect(p->list, "activate", G_CALLBACK(on_activate_row), p);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_widget_set_size_request(scroll, -1, 340);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), p->list);
    gtk_widget_add_css_class(scroll, "dialog-list");
    gtk_widget_set_margin_top(scroll, 6);
    gtk_box_append(GTK_BOX(area), scroll);

    g_signal_connect(p->dialog, "response", G_CALLBACK(on_response), p);
    g_object_set_data_full(G_OBJECT(p->dialog), "palette", p, (GDestroyNotify)palette_free);
    refilter(p);
    app_dialog_present(APP_DIALOG(p->dialog));
    gtk_widget_grab_focus(p->entry);
}

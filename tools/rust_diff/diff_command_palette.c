/* Differential test of command_palette (tools/rust_difftest.sh
 * src/chrome/command_palette.c), on the frame of gtk_side.h. The commands'
 * modules (editor, code, debug, tasks, preferences...), fuzzy_match,
 * palette and the dialogs are Rust on both sides.
 *
 * One application window (dialogs on its overlay). First
 * command_palette_show() without an application, without a window, and
 * while a dialog is open; commands run, then a query they tie on (the
 * recent one first); a tab command run after its tab closed (not
 * remembered). Each round: an editor tab (a fake one: its mode
 * Notepad, Vim, Emacs or Org) the current one or none, then palette
 * sessions. Each session opens the palette, then steps: a query typed
 * (empty, matching many, few, none, accented), a key pressed in the entry
 * (Down, Up, Page Down / Up, Ctrl+N / J / P / K, a letter, other Ctrl keys,
 * Escape, Enter),
 * a row activated (a valid position or past the end), Run or Cancel
 * clicked, the tab closed or its mode changed behind the palette. A
 * command is run (Enter, Run, a row) only if it is harmless here: Stop
 * Debugging, Stop Task (its notice), Preferences and Themes (the dialog
 * opened, its section noted, another one shown, cancelled), Quit (its event), or a command of
 * the tab once the tab is closed (not run); else the palette is
 * cancelled. Compared after each step: the palette (shown or not, the
 * entry, the commands listed in order, the selection, the rows drawn: their
 * markup and keys), the focus, the events, the notice, the dialogs seen,
 * the messages logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/command_palette.h"
#include "core/app_events.h"
#include "core/settings_store.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <string.h>

void c_command_palette_show(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static GString* calls;
static EditorTab tab;

/* Commands that can run here (no tab needed) */
static const gchar* const SAFE[] = {"Stop Debugging", "Stop Task", "Preferences…", "Themes and Fonts…", "Quit"};
/* Commands that need no tab (the others need one) */
static const gchar* const NO_TAB[] = {"Stop Debugging", "Go to File…", "Open Recent…", "Search in Files…",
                                      "Run Task", "Choose and Run Task…", "Stop Task", "New Terminal",
                                      "New Terminal Below", "Preferences…", "Themes and Fonts…", "Quit"};

static gboolean listed(const gchar* const* list, gsize n, const gchar* s) {
    for (gsize i = 0; i < n; i++) {
        if (g_strcmp0(list[i], s) == 0) return TRUE;
    }
    return FALSE;
}

/* ---- the state ----------------------------------------------------------- */

static void on_quit(AppData* a) {
    (void)a;
    g_string_append(calls, "[quit]");
}
static void on_status(AppData* a) {
    (void)a;
    g_string_append(calls, "[status]");
}

/* The palette: the topmost dialog without a stack (Preferences has one) */
static GtkWidget* palette(void) {
    GtkWidget* root = gtk_window_get_child(GTK_WINDOW(win));
    GtkWidget* found = NULL;
    for (gint i = 0; i < widget_dump_count(root, APP_TYPE_DIALOG); i++) {
        GtkWidget* d = widget_dump_nth(root, APP_TYPE_DIALOG, i);
        if (gtk_widget_get_visible(d) && widget_dump_count(d, GTK_TYPE_SEARCH_ENTRY) > 0) found = d;
    }
    return found;
}

static GtkWidget* palette_entry(GtkWidget* d) { return widget_dump_nth(d, GTK_TYPE_SEARCH_ENTRY, 0); }
static GtkWidget* palette_list(GtkWidget* d) { return widget_dump_nth(d, GTK_TYPE_LIST_VIEW, 0); }

static GtkSingleSelection* selection_of(GtkWidget* list) {
    return GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
}

/* The label listed at pos, NULL past the end */
static const gchar* label_at(GtkWidget* list, guint pos) {
    GListModel* m = G_LIST_MODEL(selection_of(list));
    if (pos >= g_list_model_get_n_items(m)) return NULL;
    GtkStringObject* o = g_list_model_get_item(m, pos);
    const gchar* s = gtk_string_object_get_string(o);
    g_object_unref(o); /* the list keeps it */
    return s;
}

static void dump_rows(GString* s, GtkWidget* w) {
    if (GTK_IS_LABEL(w)) {
        g_string_append_printf(s, " '%s'", gtk_label_get_label(GTK_LABEL(w)));
        return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        dump_rows(s, c);
    }
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    GtkWidget* d = palette();
    const gchar* notice = app_notice_get(app, NULL, NULL);
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(win));
    g_string_append_printf(s, "notice '%s' focus %s editors %d", notice != NULL ? notice : "(none)",
                           focus != NULL ? G_OBJECT_TYPE_NAME(focus) : "none", g_list_length(app->editors));
    if (d == NULL) {
        g_string_append(s, " palette none");
        return g_string_free(s, FALSE);
    }
    GtkWidget* list = palette_list(d);
    GtkSingleSelection* sel = selection_of(list);
    guint n = g_list_model_get_n_items(G_LIST_MODEL(sel));
    g_string_append_printf(s, " palette entry '%s' placeholder '%s' n %u selected %d\nlisted",
                           gtk_editable_get_text(GTK_EDITABLE(palette_entry(d))),
                           gtk_search_entry_get_placeholder_text(GTK_SEARCH_ENTRY(palette_entry(d))), n,
                           (gint)gtk_single_selection_get_selected(sel));
    for (guint i = 0; i < n; i++) g_string_append_printf(s, " [%s]", label_at(list, i));
    g_string_append(s, "\nrows");
    dump_rows(s, list);
    gchar* tree = widget_dump(d);
    /* The list's rows are dumped above (which are drawn: their scroll) */
    gchar* cut = strstr(tree, "GtkScrolledWindow");
    if (cut != NULL) *cut = '\0';
    g_string_append_printf(s, "\n%s", tree);
    g_free(tree);
    return g_string_free(s, FALSE);
}

static void record(const gchar* label, GString* r) {
    gtk_side_settle_for(win, 300);
    gchar* s = state(NULL);
    g_string_append_printf(r, "\n%s\ncalls %s", s, calls->str);
    g_free(s);
    g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
    gtk_side_record(label, r->str);
    g_string_truncate(calls, 0);
}

/* The Preferences dialog a command opens: noted, cancelled */
static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* root = gtk_window_get_child(GTK_WINDOW(win));
    for (gint i = 0; i < widget_dump_count(root, APP_TYPE_DIALOG); i++) {
        GtkWidget* d = widget_dump_nth(root, APP_TYPE_DIALOG, i);
        if (!gtk_widget_get_visible(d) || widget_dump_count(d, GTK_TYPE_STACK) == 0) continue;
        GtkStack* stack = GTK_STACK(widget_dump_nth(d, GTK_TYPE_STACK, 0));
        const gchar* name = gtk_stack_get_visible_child_name(stack);
        g_string_append_printf(calls, "[preferences %s", name != NULL ? name : "(none)");
        /* Another section shown last: what Preferences opens next */
        static const gchar* const SECTIONS[] = {"appearance", "editor", "clock", "remote"};
        const gchar* next = GTK_SIDE_SOME(SECTIONS);
        gtk_stack_set_visible_child_name(stack, next);
        g_string_append_printf(calls, ", left on %s]", next);
        app_dialog_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
        break;
    }
    return G_SOURCE_CONTINUE;
}

/* ---- the steps ----------------------------------------------------------- */

/* Whether running the command labelled label is harmless here */
static gboolean can_run(const gchar* label) {
    if (label == NULL) return TRUE; /* nothing runs */
    if (listed(SAFE, G_N_ELEMENTS(SAFE), label)) return TRUE;
    /* A command of the tab, the tab closed: not run */
    return !listed(NO_TAB, G_N_ELEMENTS(NO_TAB), label) && g_list_find(app->editors, &tab) == NULL;
}

static GtkEventController* entry_keys(GtkWidget* entry) {
    GtkEventController* found = NULL;
    GListModel* ctl = gtk_widget_observe_controllers(entry);
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) &&
            gtk_event_controller_get_propagation_phase(GTK_EVENT_CONTROLLER(c)) == GTK_PHASE_CAPTURE) {
            found = GTK_EVENT_CONTROLLER(c);
        }
        g_object_unref(c);
    }
    g_object_unref(ctl);
    return found;
}

/* The query the entry last reported */
static gchar* reported;

static void on_changed(GtkSearchEntry* e, gpointer data) {
    (void)data;
    g_free(reported);
    reported = g_strdup(gtk_editable_get_text(GTK_EDITABLE(e)));
}

/* q typed, once the entry reports it (after its search delay; replacing
 * the text reports the empty text at once on the way) */
static void type_query(GtkWidget* entry, const gchar* q) {
    if (g_strcmp0(gtk_editable_get_text(GTK_EDITABLE(entry)), q) == 0) return;
    g_clear_pointer(&reported, g_free);
    gulong id = g_signal_connect(entry, "search-changed", G_CALLBACK(on_changed), NULL);
    gtk_editable_set_text(GTK_EDITABLE(entry), q);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_strcmp0(reported, q) != 0 && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_signal_handler_disconnect(entry, id);
}

static void cancel(GString* r, GtkWidget* d, const gchar* why) {
    g_string_append_printf(r, " (%s: cancelled)", why);
    app_dialog_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
}

static void press(GString* r, GtkWidget* d) {
    static const struct {
        guint keyval;
        GdkModifierType state;
        const gchar* name;
    } KEYS[] = {
        {GDK_KEY_Down, 0, "Down"},           {GDK_KEY_Up, 0, "Up"},
        {GDK_KEY_KP_Down, 0, "KP_Down"},     {GDK_KEY_KP_Up, 0, "KP_Up"},
        {GDK_KEY_Page_Down, 0, "Page_Down"}, {GDK_KEY_Page_Up, 0, "Page_Up"},
        {GDK_KEY_KP_Page_Down, 0, "KP_Page_Down"}, {GDK_KEY_KP_Page_Up, 0, "KP_Page_Up"},
        {GDK_KEY_n, GDK_CONTROL_MASK, "Ctrl+n"}, {GDK_KEY_J, GDK_CONTROL_MASK, "Ctrl+J"},
        {GDK_KEY_p, GDK_CONTROL_MASK, "Ctrl+p"}, {GDK_KEY_k, GDK_CONTROL_MASK, "Ctrl+k"},
        {GDK_KEY_n, 0, "n"},                 {GDK_KEY_x, GDK_CONTROL_MASK, "Ctrl+x"},
        {GDK_KEY_q, GDK_CONTROL_MASK, "Ctrl+q"}, {GDK_KEY_A, GDK_CONTROL_MASK | GDK_SHIFT_MASK, "Ctrl+Shift+A"},
        {GDK_KEY_Escape, 0, "Escape"},       {GDK_KEY_Return, 0, "Return"},
        {GDK_KEY_KP_Enter, 0, "KP_Enter"},   {GDK_KEY_ISO_Enter, 0, "ISO_Enter"},
    };
    guint k = gtk_side_pick(G_N_ELEMENTS(KEYS));
    g_string_append_printf(r, " key %s", KEYS[k].name);
    guint keyval = KEYS[k].keyval;
    if (keyval == GDK_KEY_Return || keyval == GDK_KEY_KP_Enter || keyval == GDK_KEY_ISO_Enter) {
        GtkWidget* list = palette_list(d);
        const gchar* label = label_at(list, gtk_single_selection_get_selected(selection_of(list)));
        if (!can_run(label)) {
            cancel(r, d, label);
            return;
        }
    }
    gboolean handled = FALSE;
    g_signal_emit_by_name(entry_keys(palette_entry(d)), "key-pressed", keyval, 0, KEYS[k].state, &handled);
    g_string_append_printf(r, " -> %d", handled);
}

static void step(GString* r, GtkWidget* d) {
    GtkWidget* list = palette_list(d);
    switch (gtk_side_pick(9)) {
    case 0:
    case 1: {
        static const gchar* const QUERIES[] = {"",     "go",   "fold",      "tog",    "xyz",      "Pref",
                                               "q",    "save", "é",         "gtd",    "line",     "STOP",
                                               "o",    "quit", "stop task", "themes", "stop deb", "wrap"};
        const gchar* q = GTK_SIDE_SOME(QUERIES);
        g_string_append_printf(r, " query '%s'", q);
        type_query(palette_entry(d), q);
        break;
    }
    case 2:
    case 3:
    case 8: press(r, d); break;
    case 4: {
        guint n = g_list_model_get_n_items(G_LIST_MODEL(selection_of(list)));
        guint pos = gtk_side_pick(4) == 0 ? n + 2 : (n > 0 ? (guint)gtk_side_pick(n) : 0);
        const gchar* label = label_at(list, pos);
        g_string_append_printf(r, " activate %u [%s]", pos, label != NULL ? label : "-");
        if (!can_run(label)) {
            cancel(r, d, label);
            break;
        }
        g_signal_emit_by_name(list, "activate", pos);
        break;
    }
    case 5: {
        const gchar* label = label_at(list, gtk_single_selection_get_selected(selection_of(list)));
        if (gtk_side_pick(2) && can_run(label)) {
            g_string_append_printf(r, " Run [%s]", label != NULL ? label : "-");
            app_dialog_response(APP_DIALOG(d), 1);
        } else {
            g_string_append(r, " Cancel");
            app_dialog_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
        }
        break;
    }
    case 6:
        if (g_list_find(app->editors, &tab) != NULL) {
            g_string_append(r, " tab closed");
            app->editors = g_list_remove(app->editors, &tab);
        } else {
            g_string_append(r, " no tab to close");
        }
        break;
    default:
        tab.mode = gtk_side_pick(4);
        g_string_append_printf(r, " tab mode %d", tab.mode);
        break;
    }
}

static void session(guint round, gint i) {
    GString* r = g_string_new(NULL);
    g_string_append_printf(r, "round %u session %d: show", round, i);
    CALL(command_palette_show)(app);
    record("show", r);
    g_string_free(r, TRUE);
    gint steps = 2 + gtk_side_pick(8);
    for (gint k = 0; k < steps && palette() != NULL; k++) {
        r = g_string_new(NULL);
        g_string_append_printf(r, "round %u session %d step %d:", round, i, k);
        step(r, palette());
        record("step", r);
        g_string_free(r, TRUE);
    }
    GtkWidget* d = palette();
    if (d != NULL) app_dialog_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
}

static void fixed_cases(void) {
    GString* r = g_string_new("fixed:");
    CALL(command_palette_show)(NULL);
    AppData bare = {0};
    CALL(command_palette_show)(&bare);
    g_string_append_printf(r, " no app, no window: palette %d", palette() != NULL);
    GtkWidget* other = app_dialog_new("Other", app->window, "_Close", APP_RESPONSE_CLOSE, NULL);
    app_dialog_present(APP_DIALOG(other));
    CALL(command_palette_show)(app);
    g_string_append_printf(r, " while a dialog is open: palette %d", palette() != NULL);
    app_dialog_destroy(APP_DIALOG(other));
    record("fixed", r);
    g_string_free(r, TRUE);
    /* A command run, then a query it ties on: the recent one first */
    static const gchar* const RUNS[][2] = {{"stop task", "stop"}, {"stop deb", "stop"}, {"quit", "t"}};
    for (guint i = 0; i < G_N_ELEMENTS(RUNS); i++) {
        r = g_string_new(NULL);
        g_string_append_printf(r, "fixed: run '%s', then '%s'", RUNS[i][0], RUNS[i][1]);
        CALL(command_palette_show)(app);
        type_query(palette_entry(palette()), RUNS[i][0]);
        gboolean handled = FALSE;
        g_signal_emit_by_name(entry_keys(palette_entry(palette())), "key-pressed", GDK_KEY_Return, 0, 0, &handled);
        CALL(command_palette_show)(app);
        type_query(palette_entry(palette()), RUNS[i][1]);
        record("fixed", r);
        g_string_free(r, TRUE);
        app_dialog_response(APP_DIALOG(palette()), APP_RESPONSE_CANCEL);
    }
    /* A tab command, its tab closed behind the palette: not run nor
     * remembered (the recent order shows it) */
    r = g_string_new("fixed: tab command, tab closed, then the recent order");
    tab.mode = 0;
    app->editors = g_list_append(NULL, &tab);
    app->last_focused_editor = &tab;
    CALL(command_palette_show)(app);
    type_query(palette_entry(palette()), "toggle word wrap");
    app->editors = g_list_remove(app->editors, &tab);
    app->last_focused_editor = NULL;
    gboolean handled = FALSE;
    g_signal_emit_by_name(entry_keys(palette_entry(palette())), "key-pressed", GDK_KEY_Return, 0, 0, &handled);
    CALL(command_palette_show)(app);
    record("fixed", r);
    g_string_free(r, TRUE);
    app_dialog_response(APP_DIALOG(palette()), APP_RESPONSE_CANCEL);
}

static GtkWidget* window_new(void) {
    app = g_new0(AppData, 1);
    app->num_workspaces = 1;
    settings_defaults(&app->settings);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    tab.view = gtk_text_view_new();
    tab.name = g_strdup("tab.txt");
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(box), app->text_view);
    gtk_box_append(GTK_BOX(box), tab.view);
    GtkWidget* w = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w), 820, 610);
    gtk_window_set_child(GTK_WINDOW(w), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(w));
    app->window = GTK_WINDOW(w);
    return w;
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    win = window_new();
    app_events_subscribe(app, APP_EVENT_QUIT, on_quit);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    gtk_side_set_state(state, NULL);
    gtk_side_settle_for(win, 500);
    guint drive_id = g_timeout_add(10, drive, NULL);
    fixed_cases();
    for (guint round = 0; round < rounds; round++) {
        GString* r = g_string_new(NULL);
        g_string_append_printf(r, "round %u:", round);
        g_list_free(app->editors);
        app->editors = NULL;
        app->last_focused_editor = NULL;
        if (gtk_side_pick(3) > 0) {
            tab.mode = gtk_side_pick(4);
            app->editors = g_list_append(NULL, &tab);
            app->last_focused_editor = &tab;
            g_string_append_printf(r, " tab mode %d", tab.mode);
        } else {
            g_string_append(r, " no tab");
        }
        app_notice(app, NULL, FALSE);
        record("round", r);
        g_string_free(r, TRUE);
        gint sessions = 1 + gtk_side_pick(3);
        for (gint i = 0; i < sessions; i++) session(round, i);
    }
    g_source_remove(drive_id);
}

int main(int argc, char** argv) {
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "command_palette", run);
}

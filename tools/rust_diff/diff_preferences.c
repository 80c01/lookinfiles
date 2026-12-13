/* Differential test of preferences (tools/rust_difftest.sh
 * src/chrome/preferences.c), on the frame of gtk_side.h. themes, topbar,
 * settings_store, the editor, search, minimap, color_column, ssh_session
 * and the dialogs are Rust on both sides; workspace (C) is wrapped
 * (-Wl,--wrap: the calls noted). Each side has its own HOME and
 * configuration folders (settings.ini, lsp.ini).
 *
 * One application window (dialogs on its overlay) with a top bar, a
 * preview text view (line numbers or not), an editor tab in this workspace
 * and one in another (fake tabs: a text view), a minimap. First the calls
 * without a dialog: preferences_editor_mode() of every value,
 * preferences_apply_startup(), preferences_apply_ssh() of each choice,
 * preferences_show() without an application and while a dialog is open.
 * Each round: settings.ini written (random values, out of range ones too)
 * or removed, lsp.ini removed, the user's own or kept, the application's
 * settings and global mode set, then preferences_show() of a section (each
 * one, NULL: the last shown, an unknown one). Each run of the dialog: its
 * pages' widget trees, its section, focus and buttons noted, random
 * changes (check buttons toggled, drop-downs set, spin buttons set to
 * values in and out of range, another section shown), then
 * a response: Apply, Cancel, Close, Escape, Use the current size (the
 * dialog runs again), Edit lsp.ini. Compared after each session:
 * settings.ini, lsp.ini, the application's settings, mode, navigation
 * prefix, the column line of the preview and of both tabs, their preview
 * pause, the minimaps, the SSH transport, the top bar's clock, the events,
 * the wrapped calls, the files opened (the editor's open hook), the
 * messages logged; the configuration folders masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/preferences.h"
#include "chrome/topbar.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "core/settings_store.h"
#include "core/ssh_session.h"
#include "editor/editor.h"
#include "search/search.h"
#include "widgets/color_column.h"
#include "widgets/diff_gutter.h"
#include "widgets/dialog.h"
#include "widgets/minimap.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

void c_preferences_show(AppData* app, const gchar* section);
EditorMode c_preferences_editor_mode(SettingsEditor editor);
void c_preferences_apply_startup(AppData* app, const Settings* settings);
void c_preferences_apply_ssh(SettingsSsh ssh);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static GtkWidget* bar;
static GtkWidget* minimap;
static GString* calls;
static GString* dialogs;
static EditorTab tab, other_tab;
/* The dialog is answered while a session runs */
static gboolean session;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(text);
    g_string_replace(s, g_getenv("XDG_CONFIG_HOME"), "$CONFIG", 0);
    g_string_replace(s, g_getenv("XDG_DATA_HOME"), "$DATA", 0);
    g_string_replace(s, g_get_home_dir(), "~", 0);
    /* The clock: times of day and timers */
    GRegex* re = g_regex_new("[0-9]{1,2}:[0-9]{2}(:[0-9]{2})?( ?[AP]M)?", 0, 0, NULL);
    gchar* timed = g_regex_replace_literal(re, s->str, -1, 0, "TT", 0, NULL);
    g_regex_unref(re);
    g_string_free(s, TRUE);
    /* The CPU pill: the machine's load once sampled (sysmon_indicator) */
    re = g_regex_new("tip\\[(CPU [^]]*|System Monitor: [^]]*)\\]", 0, 0, NULL);
    gchar* tipped = g_regex_replace_literal(re, timed, -1, 0, "tip[sysmon]", 0, NULL);
    g_regex_unref(re);
    g_free(timed);
    re = g_regex_new("(\\.sysmon-indicator-value [^\n]*?label\\[)[^]]*\\]", 0, 0, NULL);
    gchar* loaded = g_regex_replace(re, tipped, -1, 0, "\\1load]", 0, NULL);
    g_regex_unref(re);
    g_free(tipped);
    /* A drop-down's popover takes its width once the drop-down is laid out
     * (GTK, when its page was last shown) */
    re = g_regex_new("(GtkPopover [^\n]*?) request -?[0-9]+x-?[0-9]+", 0, 0, NULL);
    gchar* out = g_regex_replace(re, loaded, -1, 0, "\\1", 0, NULL);
    g_regex_unref(re);
    g_free(loaded);
    return out;
}

/* ---- wrapped C ----------------------------------------------------------- */

void __real_workspace_set_preview_tagbar(AppData* app, gboolean shown);
void __wrap_workspace_set_preview_tagbar(AppData* a, gboolean shown) {
    g_string_append_printf(calls, "[ws tagbar %d %d]", a == app, shown);
}
void __real_workspace_set_preview_minimap(AppData* app, gboolean enabled);
void __wrap_workspace_set_preview_minimap(AppData* a, gboolean enabled) {
    g_string_append_printf(calls, "[ws minimap %d %d]", a == app, enabled);
}

/* ---- the state ----------------------------------------------------------- */

static void on_chrome(AppData* a) {
    (void)a;
    g_string_append(calls, "[chrome]");
    update_path_label(a);
}

static gboolean open_hook(AppData* a, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)a;
    gchar* f = masked(full);
    g_string_append_printf(calls, "[open %s %s %d]", name, f, dedicated);
    g_free(f);
    return TRUE;
}

static void dump_file(GString* s, const gchar* label, const gchar* path) {
    gchar* text = NULL;
    if (g_file_get_contents(path, &text, NULL, NULL)) {
        gchar* m = masked(text);
        g_string_append_printf(s, "\n-- %s:\n%s", label, m);
        g_free(m);
    } else {
        g_string_append_printf(s, "\n-- %s: none", label);
    }
    g_free(text);
}

static void dump_settings(GString* s, const Settings* t) {
    g_string_append_printf(s,
                           "editor %d numbers %d wrap %d column %d tagbar %d ptagbar %d minimap %d update %d "
                           "save %d latex %d auto %d %d %d place %d clock %d 12h %d sec %d timers %d minutes %d "
                           "expiry %d ssh %d size %dx%d welcome %d",
                           t->editor, t->line_numbers, t->wrap, t->color_column, t->tagbar, t->preview_tagbar,
                           t->minimap, t->update_preview, t->task_save_first, t->latex_on_save, t->auto_terminal,
                           t->auto_preview, t->auto_tagbar, t->auto_terminal_place, t->clock_shown, t->clock_12h,
                           t->clock_seconds, t->timers_shown, t->timer_minutes, t->timer_expiry, t->ssh, t->width,
                           t->height, t->welcome);
}

static gchar* lsp_path(void) {
    gchar* dir = app_config_dir();
    gchar* p = g_build_filename(dir, "lsp.ini", NULL);
    g_free(dir);
    return p;
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new("app ");
    dump_settings(s, &app->settings);
    g_string_append_printf(s, "\nmode %d prefix %d recenter %d column %d %d %d paused %d %d minimap %d ssh %d",
                           app->default_editor_mode, app->nav_prefix, app->nav_recenter_step,
                           color_column_get(app->text_view), color_column_get(tab.view),
                           color_column_get(other_tab.view), tab.preview_paused, other_tab.preview_paused,
                           minimap_view_enabled(minimap), ssh_session_transport(NULL));
    gchar* p = settings_store_path();
    dump_file(s, "settings.ini", p);
    g_free(p);
    p = lsp_path();
    dump_file(s, "lsp.ini", p);
    g_free(p);
    gchar* d = masked(widget_dump(bar));
    g_string_append_printf(s, "\n%s", d);
    g_free(d);
    return g_string_free(s, FALSE);
}

static void record(const gchar* label, GString* r) {
    gtk_side_settle_for(win, 300);
    gchar* s = state(NULL);
    g_string_append_printf(r, "\n%s\ndialogs %s\ncalls %s", s, dialogs->str, calls->str);
    g_free(s);
    g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
    gtk_side_record(label, r->str);
    g_string_truncate(calls, 0);
    g_string_truncate(dialogs, 0);
}

/* ---- the dialog ---------------------------------------------------------- */

static GtkWidget* top_dialog(void) {
    GtkWidget* top = NULL;
    GtkWidget* root = gtk_window_get_child(GTK_WINDOW(win));
    for (gint i = 0; i < widget_dump_count(root, APP_TYPE_DIALOG); i++) {
        GtkWidget* d = widget_dump_nth(root, APP_TYPE_DIALOG, i);
        if (gtk_widget_get_visible(d)) top = d;
    }
    return top;
}

/* The widgets of type t in w, the Appearance page left out (themes.c) */
static void collect(GtkWidget* w, GType t, GtkWidget* skip, GPtrArray* out) {
    if (w == skip) return;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect(c, t, skip, out);
    }
}

static const gchar* tip_of(GtkWidget* w) {
    const gchar* t = gtk_widget_get_tooltip_text(w);
    return t != NULL ? t : "(none)";
}

static void change(GtkWidget* d, GtkStack* stack) {
    GtkWidget* skip = gtk_stack_get_child_by_name(stack, PREFERENCES_APPEARANCE);
    GPtrArray* w = g_ptr_array_new();
    switch (gtk_side_pick(5)) {
    case 0:
    case 4: {
        collect(d, GTK_TYPE_CHECK_BUTTON, skip, w);
        if (w->len == 0) break;
        GtkWidget* c = g_ptr_array_index(w, gtk_side_pick(w->len));
        gboolean on = !gtk_check_button_get_active(GTK_CHECK_BUTTON(c));
        g_string_append_printf(dialogs, " [check '%.40s' %d]", tip_of(c), on);
        gtk_check_button_set_active(GTK_CHECK_BUTTON(c), on);
        break;
    }
    case 1: {
        collect(d, GTK_TYPE_DROP_DOWN, skip, w);
        if (w->len == 0) break;
        GtkWidget* c = g_ptr_array_index(w, gtk_side_pick(w->len));
        guint n = g_list_model_get_n_items(gtk_drop_down_get_model(GTK_DROP_DOWN(c)));
        guint k = gtk_side_pick(n);
        g_string_append_printf(dialogs, " [drop '%.40s' %u]", tip_of(c), k);
        gtk_drop_down_set_selected(GTK_DROP_DOWN(c), k);
        break;
    }
    case 2: {
        collect(d, GTK_TYPE_SPIN_BUTTON, skip, w);
        if (w->len == 0) break;
        GtkWidget* c = g_ptr_array_index(w, gtk_side_pick(w->len));
        static const gdouble VALUES[] = {-5, 0, 1, 25, 81, 100, 299, 450, 1000, 1441, 2000, 20000};
        gdouble v = VALUES[gtk_side_pick(G_N_ELEMENTS(VALUES))];
        g_string_append_printf(dialogs, " [spin '%.40s' %g]", tip_of(c), v);
        gtk_spin_button_set_value(GTK_SPIN_BUTTON(c), v);
        break;
    }
    default: {
        static const gchar* const SECTIONS[] = {"appearance", "editor", "window", "layouts", "clock", "code",
                                                "remote"};
        const gchar* name = GTK_SIDE_SOME(SECTIONS);
        g_string_append_printf(dialogs, " [section %s]", name);
        gtk_stack_set_visible_child_name(stack, name);
        break;
    }
    }
    g_ptr_array_unref(w);
}

/* A run of the dialog: noted, changed, answered */
static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* d = top_dialog();
    if (!session || d == NULL) return G_SOURCE_CONTINUE;
    GtkStack* stack = GTK_STACK(widget_dump_nth(d, GTK_TYPE_STACK, 0));
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(win));
    g_string_append_printf(dialogs, "\n[run: section %s focus %s %s", gtk_stack_get_visible_child_name(stack),
                           focus != NULL ? G_OBJECT_TYPE_NAME(focus) : "none",
                           focus != NULL ? tip_of(focus) : "");
    /* Which control has it: its type and rank in the dialog */
    GType kinds[] = {GTK_TYPE_SPIN_BUTTON, GTK_TYPE_DROP_DOWN, GTK_TYPE_CHECK_BUTTON, GTK_TYPE_LIST_BOX_ROW,
                     GTK_TYPE_BUTTON};
    for (GtkWidget* f = focus; f != NULL; f = gtk_widget_get_parent(f)) {
        gboolean found = FALSE;
        for (guint k = 0; k < G_N_ELEMENTS(kinds) && !found; k++) {
            if (!G_TYPE_CHECK_INSTANCE_TYPE(f, kinds[k])) continue;
            for (gint i = 0; i < widget_dump_count(d, kinds[k]); i++) {
                if (widget_dump_nth(d, kinds[k], i) == f) {
                    g_string_append_printf(dialogs, " in %s #%d", g_type_name(kinds[k]), i);
                    found = TRUE;
                    break;
                }
            }
        }
        if (found) break;
    }
    g_string_append(dialogs, "]");
    /* The pages but Appearance (Rust on both sides, its own test) */
    GtkWidget* skip = gtk_stack_get_child_by_name(stack, PREFERENCES_APPEARANCE);
    for (GtkWidget* c = gtk_widget_get_first_child(GTK_WIDGET(stack)); c != NULL;
         c = gtk_widget_get_next_sibling(c)) {
        if (c == skip) continue;
        gchar* m = masked(widget_dump(c));
        g_string_append_printf(dialogs, "\n%s", m);
        g_free(m);
    }
    /* The dialog's own buttons */
    for (gint i = 0; i < widget_dump_count(d, GTK_TYPE_BUTTON); i++) {
        GtkWidget* b = widget_dump_nth(d, GTK_TYPE_BUTTON, i);
        if (gtk_widget_is_ancestor(b, GTK_WIDGET(stack)) || gtk_button_get_label(GTK_BUTTON(b)) == NULL) continue;
        g_string_append_printf(dialogs, " [button '%s' default %d]", gtk_button_get_label(GTK_BUTTON(b)),
                               gtk_widget_has_css_class(b, "suggested-action") || gtk_widget_has_css_class(b, "default"));
    }
    gint changes = gtk_side_pick(9);
    for (gint i = 0; i < changes; i++) change(d, stack);
    static const gint RESPONSES[] = {APP_RESPONSE_OK,           APP_RESPONSE_OK, APP_RESPONSE_OK, APP_RESPONSE_CANCEL,
                                     APP_RESPONSE_CLOSE,        APP_RESPONSE_DELETE_EVENT,      21, 21, 20};
    gint response = RESPONSES[gtk_side_pick(G_N_ELEMENTS(RESPONSES))];
    g_string_append_printf(dialogs, " -> %d", response);
    app_dialog_response(APP_DIALOG(d), response);
    return G_SOURCE_CONTINUE;
}

/* ---- the rounds ---------------------------------------------------------- */

static void random_settings(Settings* s) {
    settings_defaults(s);
    s->editor = gtk_side_pick(3);
    s->line_numbers = gtk_side_pick(2);
    s->wrap = gtk_side_pick(2);
    static const gint COLUMNS[] = {0, 0, 1, 81, 120, 1000};
    s->color_column = COLUMNS[gtk_side_pick(G_N_ELEMENTS(COLUMNS))];
    s->tagbar = gtk_side_pick(2);
    s->preview_tagbar = gtk_side_pick(2);
    s->minimap = gtk_side_pick(2);
    s->update_preview = gtk_side_pick(2);
    s->task_save_first = gtk_side_pick(2);
    s->latex_on_save = gtk_side_pick(2);
    s->auto_terminal = gtk_side_pick(3);
    s->auto_preview = gtk_side_pick(3);
    s->auto_tagbar = gtk_side_pick(3);
    s->auto_terminal_place = gtk_side_pick(3);
    s->clock_shown = gtk_side_pick(2);
    s->clock_12h = gtk_side_pick(2);
    s->clock_seconds = gtk_side_pick(2);
    s->timers_shown = gtk_side_pick(2);
    static const gint MINUTES[] = {0, 1, 25, 1440};
    s->timer_minutes = MINUTES[gtk_side_pick(G_N_ELEMENTS(MINUTES))];
    s->timer_expiry = gtk_side_pick(3);
    s->ssh = gtk_side_pick(3);
    static const gint SIZES[] = {400, 820, 1600, 16384};
    s->width = SIZES[gtk_side_pick(G_N_ELEMENTS(SIZES))];
    s->height = SIZES[gtk_side_pick(G_N_ELEMENTS(SIZES))] * 3 / 4;
    s->welcome = gtk_side_pick(2);
}

static void round_setup(GString* r) {
    gchar* p = settings_store_path();
    switch (gtk_side_pick(4)) {
    case 0:
        g_unlink(p);
        g_string_append(r, " no settings.ini");
        break;
    case 1: {
        static const gchar* const RAW[] = {"[editor]\nmode=emacs\ncolor_column=5000\n",
                                           "[window]\nwidth=10\nheight=99999\n[clock]\ntimer=-3\n",
                                           "not an ini file"};
        const gchar* raw = GTK_SIDE_SOME(RAW);
        gchar* dir = g_path_get_dirname(p);
        g_mkdir_with_parents(dir, 0700);
        g_free(dir);
        g_file_set_contents(p, raw, -1, NULL);
        g_string_append_printf(r, " settings.ini raw %zu", strlen(raw));
        break;
    }
    default: {
        Settings s;
        random_settings(&s);
        settings_store_save(p, &s, NULL);
        g_string_append(r, " settings.ini ");
        dump_settings(r, &s);
        break;
    }
    }
    g_free(p);
    switch (gtk_side_pick(4)) {
    case 0:
        p = lsp_path();
        g_unlink(p);
        g_free(p);
        g_string_append(r, " no lsp.ini");
        break;
    case 1: {
        /* The user's own: kept */
        p = lsp_path();
        gchar* dir = g_path_get_dirname(p);
        g_mkdir_with_parents(dir, 0700);
        g_free(dir);
        g_file_set_contents(p, "[servers]\nc=none\n", -1, NULL);
        g_free(p);
        g_string_append(r, " own lsp.ini");
        break;
    }
    default: break;
    }
    if (gtk_side_pick(2)) {
        random_settings(&app->settings);
        g_string_append(r, "\napp settings ");
        dump_settings(r, &app->settings);
    }
    /* The fields applied to what is open when changed, whatever the rest */
    app->settings.update_preview = gtk_side_pick(2);
    app->settings.minimap = gtk_side_pick(2);
    app->settings.tagbar = gtk_side_pick(2);
    gboolean shown = gtk_side_pick(2);
    minimap_set_enabled(shown);
    tab.preview_paused = gtk_side_pick(2);
    g_string_append_printf(r, "\nupdate %d minimap %d (shown %d) tagbar %d paused %d", app->settings.update_preview,
                           app->settings.minimap, shown, app->settings.tagbar, tab.preview_paused);
    app->default_editor_mode = gtk_side_pick(4); /* Org-mode too */
    app->nav_prefix = gtk_side_pick(3);
    app->nav_recenter_step = gtk_side_pick(3);
    diff_gutter_set_line_numbers(app->text_view, gtk_side_pick(2) ? 1 : 0);
    g_string_append_printf(r, "\nmode %d prefix %d recenter %d numbers %d", app->default_editor_mode,
                           app->nav_prefix, app->nav_recenter_step, diff_gutter_get_line_numbers(app->text_view));
}

static void show(GString* r) {
    static const gchar* const SECTIONS[] = {NULL, NULL, PREFERENCES_APPEARANCE, "editor", "window", "layouts",
                                            "clock", "code", "remote", "nowhere"};
    const gchar* section = GTK_SIDE_SOME(SECTIONS);
    g_string_append_printf(r, " show %s", section != NULL ? section : "(null)");
    session = TRUE;
    CALL(preferences_show)(app, section);
    session = FALSE;
}

static void fixed_cases(void) {
    GString* r = g_string_new("modes");
    for (gint e = -1; e < 5; e++) g_string_append_printf(r, " %d", CALL(preferences_editor_mode)((SettingsEditor)e));
    AppData other = {0};
    Settings s;
    settings_defaults(&s);
    s.width = 1234;
    s.minimap = FALSE;
    CALL(preferences_apply_startup)(&other, &s);
    g_string_append(r, "\nstartup ");
    dump_settings(r, &other.settings);
    g_string_append_printf(r, " minimap %d", minimap_view_enabled(minimap));
    minimap_set_enabled(TRUE);
    static const SettingsSsh SSH[] = {SETTINGS_SSH_LIBSSH, SETTINGS_SSH_OPENSSH, SETTINGS_SSH_AUTO, (SettingsSsh)7};
    for (guint i = 0; i < G_N_ELEMENTS(SSH); i++) {
        CALL(preferences_apply_ssh)(SSH[i]);
        g_string_append_printf(r, "\nssh %d -> %d", SSH[i], ssh_session_transport(NULL));
    }
    CALL(preferences_show)(NULL, "editor");
    /* A dialog already open: nothing shown */
    GtkWidget* other_dialog = app_dialog_new("Other", app->window, "_Close", APP_RESPONSE_CLOSE, NULL);
    app_dialog_present(APP_DIALOG(other_dialog));
    session = TRUE; /* answered if shown anyway */
    CALL(preferences_show)(app, "editor");
    session = FALSE;
    g_string_append_printf(r, "\nwhile open: top is other %d", top_dialog() == other_dialog);
    app_dialog_destroy(APP_DIALOG(other_dialog));
    record("fixed", r);
    g_string_free(r, TRUE);
}

static GtkWidget* window_new(void) {
    app = g_new0(AppData, 1);
    app->num_workspaces = 2;
    app->current_ws = 0;
    search_init(app);
    settings_defaults(&app->settings);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    tab.view = gtk_text_view_new();
    tab.name = g_strdup("tab.txt");
    other_tab.view = gtk_text_view_new();
    other_tab.name = g_strdup("other.txt");
    app->editors = g_list_append(NULL, &tab);
    app->workspaces[1].editors = g_list_append(NULL, &other_tab);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    bar = topbar_new(app, gtk_label_new("ws"), gtk_button_new(), gtk_button_new());
    gtk_box_append(GTK_BOX(box), bar);
    /* The views with their column line (color_column_wrap) */
    GtkWidget* views[] = {app->text_view, tab.view, other_tab.view};
    for (guint i = 0; i < G_N_ELEMENTS(views); i++) {
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), views[i]);
        gtk_box_append(GTK_BOX(box), color_column_wrap(scroll, views[i]));
    }
    GtkWidget* mm_view = gtk_text_view_new();
    minimap = minimap_new_for_view(mm_view, "test");
    gtk_box_append(GTK_BOX(box), mm_view);
    gtk_box_append(GTK_BOX(box), minimap);
    GtkWidget* w = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w), 820, 610);
    gtk_window_set_child(GTK_WINDOW(w), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(w));
    app->window = GTK_WINDOW(w);
    return w;
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    dialogs = g_string_new(NULL);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    win = window_new();
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    editor_set_open_hook(open_hook);
    gtk_side_set_state(state, NULL);
    gtk_side_settle_for(win, 500);
    guint drive_id = g_timeout_add(10, drive, NULL);
    fixed_cases();
    for (guint round = 0; round < rounds; round++) {
        GString* r = g_string_new(NULL);
        g_string_append_printf(r, "round %u:", round);
        round_setup(r);
        record("round", r);
        g_string_free(r, TRUE);
        gint sessions = 1 + gtk_side_pick(4);
        for (gint i = 0; i < sessions; i++) {
            r = g_string_new(NULL);
            g_string_append_printf(r, "round %u session %d:", round, i);
            show(r);
            record("session", r);
            g_string_free(r, TRUE);
        }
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
    return gtk_side_main(argc, argv, "preferences", run);
}

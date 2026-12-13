/* Unit tests of preferences (rust/lookin/src/chrome/preferences.rs): the
 * editor mode of a settings value, the startup settings, the SSH choice,
 * and the dialog: its sections (the one asked, the last one shown), the
 * values shown from settings.ini and from the application, Apply saving
 * every field and applying what changed (the global mode, the column line,
 * the timer and the clock of a real top bar), Cancel changing nothing,
 * Use the current size, Edit lsp.ini (created, opened through the
 * editor's open hook). The Appearance page and the dialogs are the real
 * ones. Needs a display: skipped without one. */
#include "chrome/preferences.h"
#include "chrome/themes.h"
#include "chrome/topbar.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "core/settings_store.h"
#include "core/ssh_session.h"
#include "editor/editor.h"
#include "search/search.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static AppData* app;
static GtkWidget* win;
static GString* events;
static GString* opened;
static gchar* root;
/* What the next dialog run does: a function on the dialog, then a response */
static void (*act)(GtkWidget* dialog);
/* The responses of the next dialogs, in turn */
static gint answers[4];
static guint n_answers, next_answer;
static gchar* shown_section;

static GtkWidget* find_nth(GtkWidget* w, GType t, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_nth(c, t, n);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* nth(GtkWidget* w, GType t, gint n) {
    return find_nth(w, t, &n);
}

/* The widget of w with this tooltip */
static GtkWidget* by_tip(GtkWidget* w, const gchar* tip) {
    if (g_strcmp0(gtk_widget_get_tooltip_text(w), tip) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = by_tip(c, tip);
        if (f != NULL) return f;
    }
    return NULL;
}

static void on_chrome(AppData* a) {
    (void)a;
    g_string_append(events, "[chrome]");
}

static gboolean open_hook(AppData* a, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)a;
    (void)dedicated;
    g_string_append_printf(opened, "[%s %s]", name, full);
    return TRUE;
}

static GtkWidget* top_dialog(void) {
    GtkWidget* top = NULL;
    GtkWidget* r = gtk_window_get_child(GTK_WINDOW(win));
    for (gint i = 0;; i++) {
        GtkWidget* d = nth(r, APP_TYPE_DIALOG, i);
        if (d == NULL) break;
        if (gtk_widget_get_visible(d)) top = d;
    }
    return top;
}

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* d = top_dialog();
    if (d == NULL || next_answer >= n_answers) return G_SOURCE_CONTINUE;
    GtkWidget* stack = nth(d, GTK_TYPE_STACK, 0);
    g_free(shown_section);
    shown_section = g_strdup(stack != NULL ? gtk_stack_get_visible_child_name(GTK_STACK(stack)) : NULL);
    if (act != NULL) act(d);
    gint r = answers[next_answer++];
    act = NULL;
    app_dialog_response(APP_DIALOG(d), r);
    return G_SOURCE_CONTINUE;
}

static gchar* settings_text(void) {
    gchar* p = settings_store_path();
    gchar* t = NULL;
    if (!g_file_get_contents(p, &t, NULL, NULL)) t = g_strdup("");
    g_free(p);
    return t;
}

static void setup(void) {
    if (app != NULL) return;
    events = g_string_new(NULL);
    opened = g_string_new(NULL);
    app = g_new0(AppData, 1);
    app->num_workspaces = 1;
    search_init(app);
    settings_defaults(&app->settings);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(box), topbar_new(app, gtk_label_new("ws"), gtk_button_new(), gtk_button_new()));
    gtk_box_append(GTK_BOX(box), app->text_view);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 820, 610);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    editor_set_open_hook(open_hook);
    g_timeout_add(10, drive, NULL);
}

static void test_modes(void) {
    g_assert_cmpint(preferences_editor_mode(SETTINGS_EDITOR_NOTEPAD), ==, EDITOR_MODE_NOTEPAD);
    g_assert_cmpint(preferences_editor_mode(SETTINGS_EDITOR_VIM), ==, EDITOR_MODE_VIM);
    g_assert_cmpint(preferences_editor_mode(SETTINGS_EDITOR_EMACS), ==, EDITOR_MODE_EMACS);
    g_assert_cmpint(preferences_editor_mode((SettingsEditor)9), ==, EDITOR_MODE_NOTEPAD);
    AppData a = {0};
    Settings s;
    settings_defaults(&s);
    s.width = 1234;
    s.minimap = FALSE;
    preferences_apply_startup(&a, &s);
    g_assert_cmpint(a.settings.width, ==, 1234);
    preferences_apply_ssh(SETTINGS_SSH_OPENSSH);
    g_assert_cmpint(ssh_session_transport(NULL), !=, SSH_TRANSPORT_LIBSSH);
    preferences_apply_ssh(SETTINGS_SSH_AUTO);
}

/* ---- the dialog ---------------------------------------------------------- */

static void show_section(GtkWidget* d, const gchar* name) {
    gtk_stack_set_visible_child_name(GTK_STACK(nth(d, GTK_TYPE_STACK, 0)), name);
}

/* The window's width when Use the current size is clicked */
static gint width_at_click;

static void go_window(GtkWidget* d) {
    show_section(d, "window");
    width_at_click = gtk_widget_get_width(win);
}

static void set_fields(GtkWidget* d) {
    show_section(d, "clock");
    gtk_drop_down_set_selected(GTK_DROP_DOWN(by_tip(d, "Keys of new editor tabs, and of the explorer and preview "
                                                       "(the global mode of the status bar; -e on the command line)")),
                               1);
    gtk_check_button_set_active(GTK_CHECK_BUTTON(by_tip(d, "Long lines continue on the next line instead of scrolling "
                                                           "sideways")), TRUE);
    GtkWidget* ruler = by_tip(d, "A line before this column in every editor tab, the tabs already open too, and in "
                                 "code previews (Vim: :set colorcolumn=81)");
    gtk_check_button_set_active(GTK_CHECK_BUTTON(ruler), TRUE);
    gtk_spin_button_set_value(GTK_SPIN_BUTTON(by_tip(d, "81: the line follows the 80th character")), 100);
    gtk_spin_button_set_value(GTK_SPIN_BUTTON(by_tip(d, "0: no timer. Applying a new duration restarts the timer")),
                              25);
    gtk_drop_down_set_selected(GTK_DROP_DOWN(by_tip(d, "Restart at once, stay at 0:00 or count on below 0:00 "
                                                       "(-0:01, -0:02…)")), 2);
    gtk_drop_down_set_selected(GTK_DROP_DOWN(by_tip(d, "How the top bar shows the time")), 1);
    gtk_drop_down_set_selected(GTK_DROP_DOWN(by_tip(d, "Terminal panel with the Auto layout")), 2);
    gtk_drop_down_set_selected(GTK_DROP_DOWN(by_tip(d, "Terminal below the preview and the editor panel, or on their "
                                                       "right, with the Auto layout (as Ctrl+Shift+L does)")), 1);
}

static void check_clock_sensitivity(GtkWidget* d) {
    GtkWidget* shown = by_tip(d, "When hidden, an icon opens the timers while none runs (if the timers are shown)");
    GtkWidget* format = by_tip(d, "How the top bar shows the time");
    GtkWidget* timers = by_tip(d, "When off, the top bar shows no timer and a click on the clock does nothing");
    GtkWidget* timer = by_tip(d, "0: no timer. Applying a new duration restarts the timer");
    gtk_check_button_set_active(GTK_CHECK_BUTTON(shown), FALSE);
    g_assert_false(gtk_widget_get_sensitive(format));
    gtk_check_button_set_active(GTK_CHECK_BUTTON(shown), TRUE);
    g_assert_true(gtk_widget_get_sensitive(format));
    gtk_check_button_set_active(GTK_CHECK_BUTTON(timers), FALSE);
    g_assert_false(gtk_widget_get_sensitive(gtk_widget_get_parent(timer)));
    gtk_check_button_set_active(GTK_CHECK_BUTTON(timers), TRUE);
    g_assert_true(gtk_widget_get_sensitive(gtk_widget_get_parent(timer)));
}

static void run2(const gchar* section, void (*f)(GtkWidget*), gint response, gint then) {
    act = f;
    answers[0] = response;
    answers[1] = then;
    n_answers = then != 0 ? 2 : 1;
    next_answer = 0;
    preferences_show(app, section);
}

static void run(const gchar* section, void (*f)(GtkWidget*), gint response) {
    run2(section, f, response, 0);
}

static void test_dialog(void) {
    if (no_display()) return;
    setup();
    /* Cancel: nothing saved; the section asked */
    run("clock", check_clock_sensitivity, APP_RESPONSE_CANCEL);
    g_assert_cmpstr(shown_section, ==, "clock");
    gchar* t = settings_text();
    g_assert_cmpstr(t, ==, "");
    g_free(t);
    /* NULL: the last one shown */
    run(NULL, NULL, APP_RESPONSE_CANCEL);
    g_assert_cmpstr(shown_section, ==, "clock");
    /* Unknown: the first one */
    run("nowhere", NULL, APP_RESPONSE_CANCEL);
    g_assert_cmpstr(shown_section, ==, PREFERENCES_APPEARANCE);
    /* Apply: saved and applied */
    g_string_truncate(events, 0);
    run(PREFERENCES_APPEARANCE, set_fields, APP_RESPONSE_OK);
    g_assert_cmpint(app->default_editor_mode, ==, EDITOR_MODE_VIM);
    g_assert_cmpint(app->settings.color_column, ==, 100);
    g_assert_cmpint(app->settings.timer_minutes, ==, 25);
    g_assert_cmpint(app->settings.timer_expiry, ==, SETTINGS_EXPIRY_COUNT_ON);
    g_assert_true(app->settings.clock_12h);
    g_assert_true(app->settings.wrap);
    g_assert_cmpint(app->settings.auto_terminal, ==, SETTINGS_PANEL_HIDE);
    g_assert_cmpint(app->settings.auto_terminal_place, ==, SETTINGS_PLACE_BELOW);
    g_assert_nonnull(strstr(events->str, "[chrome]"));
    Settings s;
    gchar* path = settings_store_path();
    settings_store_load(path, &s);
    g_free(path);
    g_assert_cmpint(s.editor, ==, SETTINGS_EDITOR_VIM);
    g_assert_cmpint(s.color_column, ==, 100);
    g_assert_cmpint(s.timer_minutes, ==, 25);
    g_assert_true(s.clock_12h);
    /* Shown again: the values saved */
    run(NULL, NULL, APP_RESPONSE_CANCEL);
    g_assert_cmpstr(shown_section, ==, "clock");
    /* Use the current size, then Apply */
    run2("window", go_window, 21, APP_RESPONSE_OK); /* the loop runs the dialog again */
    path = settings_store_path();
    settings_store_load(path, &s);
    g_free(path);
    g_assert_cmpint(s.width, ==, MAX(width_at_click, SETTINGS_MIN_WIDTH));
}

static void test_lsp(void) {
    if (no_display()) return;
    setup();
    gchar* dir = app_config_dir();
    gchar* lsp = g_build_filename(dir, "lsp.ini", NULL);
    g_free(dir);
    g_assert_false(g_file_test(lsp, G_FILE_TEST_EXISTS));
    g_string_truncate(opened, 0);
    run("code", NULL, 20);
    g_assert_true(g_file_test(lsp, G_FILE_TEST_EXISTS));
    gchar* want = g_strdup_printf("[lsp.ini %s]", lsp);
    g_assert_cmpstr(opened->str, ==, want);
    g_free(want);
    gchar* text = NULL;
    g_file_get_contents(lsp, &text, NULL, NULL);
    g_assert_true(g_str_has_prefix(text, "# Language server commands"));
    g_free(text);
    g_free(lsp);
    /* An open dialog: not shown again */
    GtkWidget* other = app_dialog_new("Other", app->window, "_Close", APP_RESPONSE_CLOSE, NULL);
    app_dialog_present(APP_DIALOG(other));
    g_free(shown_section);
    shown_section = NULL;
    preferences_show(app, "code");
    app_dialog_destroy(APP_DIALOG(other));
    preferences_show(NULL, NULL);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    root = g_dir_make_tmp("preferences-XXXXXX", NULL);
    gchar* home = g_build_filename(root, ".home", NULL);
    g_setenv("HOME", home, TRUE);
    gchar* data = g_build_filename(home, ".data", NULL);
    gchar* config = g_build_filename(home, ".config", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_setenv("XDG_CONFIG_HOME", config, TRUE);
    g_unsetenv("LOOKINFILES_SSH_LIBSSH");
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preferences/modes", test_modes);
    g_test_add_func("/preferences/dialog", test_dialog);
    g_test_add_func("/preferences/lsp", test_lsp);
    int status = g_test_run();
    const gchar* rm_argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(config);
    g_free(data);
    g_free(home);
    return status;
}

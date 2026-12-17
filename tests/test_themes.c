/* Unit tests of themes (rust/lookin/src/chrome/themes.rs): a theme applied
 * (remembered or not, a missing one), the zoom keys, themes_refresh(), the
 * current theme's file edited (applied again, renamed, broken: the error
 * dialog), and the Appearance page: its rows and summaries, the live
 * preview of a selection, Edit / Delete only for the user's themes, the
 * sizes and families of the fonts, Save As, From Image, Delete, Edit (the
 * file opened once the page is freed), Cancel bringing the look back.
 * theme_store, palette, fonts and the dialogs are the real ones; the files
 * opened go through the editor's open hook. Needs a display: skipped
 * without one. */
#include "chrome/themes.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "theme/fonts.h"
#include "theme/palette.h"
#include "theme/theme_store.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>
#include <utime.h>

static gchar* root;
static gchar* udir;
static AppData* app;
static GtkWidget* win;
static GString* events;
static GString* opened;
static GString* dialogs;
/* The answers of the next dialogs: 0 cancel; the text of the (last) entry */
static gint answer_ok;
static const gchar* answer_text;
static const gchar* answer_path;

/* The n-th descendant of w of type t (depth first, w included) */
static GtkWidget* find_nth(GtkWidget* w, GType t, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_nth(c, t, n);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* widget_dump_nth(GtkWidget* w, GType t, gint n) {
    return find_nth(w, t, &n);
}

static gint widget_dump_count(GtkWidget* w, GType t) {
    gint n = G_TYPE_CHECK_INSTANCE_TYPE(w, t) ? 1 : 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        n += widget_dump_count(c, t);
    }
    return n;
}

static void on_git(AppData* a) {
    (void)a;
    g_string_append(events, "[git]");
}
static void on_files(AppData* a) {
    (void)a;
    g_string_append(events, "[files]");
}
static void on_stale(AppData* a) {
    (void)a;
    g_string_append(events, "[stale]");
}

static gboolean open_hook(AppData* a, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)a;
    (void)dedicated;
    g_string_append_printf(opened, "[%s %s]", name, full);
    return TRUE;
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* top_dialog(void) {
    GtkWidget* top = NULL;
    GtkWidget* r = gtk_window_get_child(GTK_WINDOW(win));
    for (gint i = 0; i < widget_dump_count(r, APP_TYPE_DIALOG); i++) {
        GtkWidget* d = widget_dump_nth(r, APP_TYPE_DIALOG, i);
        if (gtk_widget_get_visible(d)) top = d;
    }
    return top;
}

/* A dialog shown: its first label noted, answered */
static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* d = top_dialog();
    if (d == NULL) return G_SOURCE_CONTINUE;
    g_string_append_printf(dialogs, "[%s|", gtk_label_get_text(GTK_LABEL(widget_dump_nth(d, GTK_TYPE_LABEL, 0))));
    GtkWidget* msg = widget_dump_nth(d, GTK_TYPE_LABEL, 1);
    g_string_append_printf(dialogs, "%s]", msg != NULL ? gtk_label_get_text(GTK_LABEL(msg)) : "");
    gint entries = widget_dump_count(d, GTK_TYPE_ENTRY);
    if (answer_ok && entries == 2 && answer_path != NULL) {
        gtk_editable_set_text(GTK_EDITABLE(widget_dump_nth(d, GTK_TYPE_ENTRY, 0)), answer_path);
    }
    if (answer_ok && entries > 0 && answer_text != NULL) {
        gtk_editable_set_text(GTK_EDITABLE(widget_dump_nth(d, GTK_TYPE_ENTRY, entries - 1)), answer_text);
    }
    gint resp = app_dialog_get_widget_for_response(APP_DIALOG(d), APP_RESPONSE_OK) == NULL ? APP_RESPONSE_CLOSE
                : answer_ok                                                                ? APP_RESPONSE_OK
                                                                                           : APP_RESPONSE_CANCEL;
    app_dialog_response(APP_DIALOG(d), resp);
    return G_SOURCE_CONTINUE;
}

static void write_theme(const gchar* file, const gchar* text) {
    static time_t next = 1000000000;
    gchar* p = g_build_filename(udir, file, NULL);
    g_mkdir_with_parents(udir, 0700);
    g_file_set_contents(p, text, -1, NULL);
    struct utimbuf t = {next, next};
    next += 100;
    utime(p, &t);
    g_free(p);
}

static gchar* choice_text(void) {
    gchar* p = theme_store_choice_path();
    gchar* t = NULL;
    if (!g_file_get_contents(p, &t, NULL, NULL)) t = g_strdup("");
    g_free(p);
    return t;
}

static void setup(void) {
    if (app != NULL) return;
    events = g_string_new(NULL);
    opened = g_string_new(NULL);
    dialogs = g_string_new(NULL);
    udir = theme_store_user_dir();
    app = g_new0(AppData, 1);
    app->num_workspaces = 1;
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 700, 500);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(app->text_view));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, on_git);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    editor_set_open_hook(open_hook);
    g_timeout_add(10, drive, NULL);
    write_theme("mine.ini", "[Theme]\nname=Mine\ndark=false\n[Colors]\nbg_view=#fafafa\naccent=#aa3300\n");
}

static gboolean prefer_dark(void) {
    gboolean dark = FALSE;
    g_object_get(gtk_settings_get_default(), "gtk-application-prefer-dark-theme", &dark, NULL);
    return dark;
}

static void test_apply(void) {
    if (no_display()) return;
    setup();
    g_assert_cmpstr(themes_current_name(), ==, THEME_DEFAULT_NAME);
    g_string_truncate(events, 0);
    GError* error = NULL;
    g_assert_true(themes_apply(app, "Mine", FALSE, &error));
    g_assert_no_error(error);
    g_assert_cmpstr(themes_current_name(), ==, "Mine");
    g_assert_cmpstr(palette_color(PAL_BG_VIEW), ==, "#fafafa");
    g_assert_false(prefer_dark());
    g_assert_cmpstr(events->str, ==, "[git][files][stale]");
    gchar* t = choice_text();
    g_assert_null(strstr(t, "Mine")); /* not remembered */
    g_free(t);
    g_assert_true(themes_apply(app, "High Contrast Dark", TRUE, NULL));
    g_assert_true(prefer_dark());
    g_assert_cmpstr(palette_color(PAL_BG_VIEW), ==, "#000000");
    t = choice_text();
    g_assert_nonnull(strstr(t, "current=High Contrast Dark"));
    g_free(t);
    /* Missing: FALSE, nothing changed */
    g_string_truncate(events, 0);
    g_assert_false(themes_apply(app, "Nowhere", TRUE, &error));
    g_assert_nonnull(error);
    g_clear_error(&error);
    g_assert_cmpstr(themes_current_name(), ==, "High Contrast Dark");
    g_assert_cmpstr(events->str, ==, "");
    /* No application: applied, no event */
    g_assert_true(themes_apply(NULL, "Dark Modern", TRUE, NULL));
    g_assert_cmpstr(events->str, ==, "");
    themes_refresh(NULL, TRUE);
    themes_refresh(app, TRUE);
    g_assert_cmpstr(events->str, ==, "[git][files][stale]");
}

static void test_zoom(void) {
    if (no_display()) return;
    setup();
    themes_apply(app, "Dark Modern", TRUE, NULL);
    gint ui = fonts_size(FONT_UI);
    gint code = fonts_size(FONT_CODE);
    themes_zoom(app, 1);
    g_assert_cmpint(fonts_size(FONT_UI), ==, ui + 1);
    g_assert_cmpint(fonts_size(FONT_CODE), ==, code + 1);
    gchar* t = choice_text();
    gchar* want = g_strdup_printf("ui_size=%d", ui + 1);
    g_assert_nonnull(strstr(t, want));
    g_free(want);
    g_free(t);
    themes_zoom(app, -1);
    themes_zoom(app, -1);
    g_assert_cmpint(fonts_size(FONT_UI), ==, ui - 1);
    themes_zoom(app, 0);
    g_assert_cmpint(fonts_size(FONT_UI), ==, ui);
    g_assert_cmpint(fonts_size(FONT_CODE), ==, code);
    for (gint i = 0; i < 80; i++) themes_zoom(app, 1);
    g_assert_cmpint(fonts_size(FONT_UI), ==, FONTS_MAX_SIZE);
    themes_zoom(app, 0);
}

static void test_file_edited(void) {
    if (no_display()) return;
    setup();
    themes_apply(app, "Mine", TRUE, NULL);
    g_string_truncate(events, 0);
    themes_on_files_changed(app); /* same time: nothing */
    g_assert_cmpstr(events->str, ==, "");
    write_theme("mine.ini", "[Theme]\nname=Mine\ndark=false\n[Colors]\nbg_view=#eeeeee\n");
    themes_on_files_changed(app);
    g_assert_cmpstr(palette_color(PAL_BG_VIEW), ==, "#eeeeee");
    g_assert_cmpstr(events->str, ==, "[git][files][stale]");
    /* Renamed: the new name, remembered */
    write_theme("mine.ini", "[Theme]\nname=Mine Two\ndark=false\n[Colors]\nbg_view=#dddddd\n");
    themes_on_files_changed(app);
    g_assert_cmpstr(themes_current_name(), ==, "Mine Two");
    gchar* t = choice_text();
    g_assert_nonnull(strstr(t, "current=Mine Two"));
    g_free(t);
    /* Broken: the error once the save is over */
    write_theme("mine.ini", "[Theme]\nname=Mine Two\n[Colors]\nbg_view=bad\n");
    g_string_truncate(dialogs, 0);
    themes_on_files_changed(app);
    g_assert_cmpstr(dialogs->str, ==, "");
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC; /* from an idle: late under load */
    while (dialogs->len == 0 && g_get_monotonic_time() < end) spin(10);
    spin(50); /* the dialog answered */
    gchar* p = g_build_filename(udir, "mine.ini", NULL);
    g_assert_true(g_str_has_prefix(dialogs->str, "[Theme Not Applied|"));
    g_assert_nonnull(strstr(dialogs->str, p));
    g_assert_nonnull(strstr(dialogs->str, "bg_view"));
    g_free(p);
    g_assert_cmpstr(palette_color(PAL_BG_VIEW), ==, "#dddddd");
    write_theme("mine.ini", "[Theme]\nname=Mine\ndark=false\n[Colors]\nbg_view=#fafafa\naccent=#aa3300\n");
    themes_apply(app, "Dark Modern", TRUE, NULL);
}

/* ---- the page ------------------------------------------------------------ */

static GtkWidget* dialog;
static ThemesPage* page;
static GtkWidget* pw;
static GString* responses;

static void on_response(AppDialog* d, gint r, gpointer data) {
    (void)d;
    (void)data;
    g_string_append_printf(responses, "[%d]", r);
}

static void page_open(void) {
    responses = responses != NULL ? responses : g_string_new(NULL);
    g_string_truncate(responses, 0);
    dialog = app_dialog_new("Preferences", app->window, "_Cancel", APP_RESPONSE_CANCEL, NULL);
    g_signal_connect(dialog, "response", G_CALLBACK(on_response), NULL);
    page = themes_page_new(app, APP_DIALOG(dialog));
    pw = themes_page_widget(page);
    gtk_box_append(GTK_BOX(app_dialog_get_content_area(APP_DIALOG(dialog))), pw);
}

static void page_close(gboolean keep) {
    themes_page_finish(page, keep);
    app_dialog_destroy(APP_DIALOG(dialog));
    themes_page_free(page);
    page = NULL;
}

static GtkListBox* list(void) { return GTK_LIST_BOX(widget_dump_nth(pw, GTK_TYPE_LIST_BOX, 0)); }

/* The row of the theme name */
static GtkListBoxRow* row_of(const gchar* name) {
    for (gint i = 0;; i++) {
        GtkListBoxRow* r = gtk_list_box_get_row_at_index(list(), i);
        if (r == NULL) return NULL;
        GtkWidget* l = widget_dump_nth(GTK_WIDGET(r), GTK_TYPE_LABEL, 0);
        if (g_strcmp0(gtk_label_get_text(GTK_LABEL(l)), name) == 0) return r;
    }
}

static const gchar* summary(const gchar* name) {
    return gtk_label_get_text(GTK_LABEL(widget_dump_nth(GTK_WIDGET(row_of(name)), GTK_TYPE_LABEL, 1)));
}

static GtkWidget* button(const gchar* label) {
    for (gint i = 0; i < widget_dump_count(pw, GTK_TYPE_BUTTON); i++) {
        GtkWidget* b = widget_dump_nth(pw, GTK_TYPE_BUTTON, i);
        if (g_strcmp0(gtk_button_get_label(GTK_BUTTON(b)), label) == 0) return b;
    }
    return NULL;
}

static GtkWidget* family_entry(gint role) {
    gint seen = 0;
    for (gint i = 0; i < widget_dump_count(pw, GTK_TYPE_ENTRY); i++) {
        GtkWidget* e = widget_dump_nth(pw, GTK_TYPE_ENTRY, i);
        if (GTK_IS_SPIN_BUTTON(e) || GTK_IS_SPIN_BUTTON(gtk_widget_get_parent(e))) continue;
        if (seen++ == role) return e;
    }
    return NULL;
}

static void test_page(void) {
    if (no_display()) return;
    setup();
    themes_apply(app, "Dark Modern", TRUE, NULL);
    page_open();
    /* Every theme, the one in use selected and focused */
    GPtrArray* all = theme_store_list(udir, NULL);
    gint n = 0;
    while (gtk_list_box_get_row_at_index(list(), n) != NULL) n++;
    g_assert_cmpint(n, ==, (gint)all->len);
    g_ptr_array_free(all, TRUE);
    g_assert_cmpstr(summary("Dark Modern"), ==, "Dark · built-in · in use");
    g_assert_cmpstr(summary("Mine"), ==, "Light · your theme, mine.ini");
    g_assert_true(gtk_list_box_get_selected_row(list()) == row_of("Dark Modern"));
    g_assert_true(themes_page_focus(page) == GTK_WIDGET(row_of("Dark Modern")));
    g_assert_false(gtk_widget_get_sensitive(button("_Edit")));
    g_assert_false(gtk_widget_get_sensitive(button("_Delete")));
    g_assert_cmpstr(palette_color(PAL_BG_VIEW), !=, "#fafafa");
    /* Live preview of a selection; Edit and Delete for a user's theme */
    g_string_truncate(events, 0);
    gtk_list_box_select_row(list(), row_of("Mine"));
    g_assert_cmpstr(themes_current_name(), ==, "Mine");
    g_assert_cmpstr(palette_color(PAL_BG_VIEW), ==, "#fafafa");
    g_assert_cmpstr(events->str, ==, "[git][files][stale]");
    g_assert_true(gtk_widget_get_sensitive(button("_Edit")));
    g_assert_true(gtk_widget_get_sensitive(button("_Delete")));
    /* Nothing selected: the focus on the list */
    gtk_list_box_unselect_all(list());
    g_assert_true(themes_page_focus(page) == GTK_WIDGET(list()));
    /* A row activated, a page button clicked: responses of the dialog */
    g_signal_emit_by_name(list(), "row-activated", row_of("Mine"));
    g_signal_emit_by_name(button("_Save As…"), "clicked");
    g_assert_cmpstr(responses->str, ==, "[-5][1]");
    gboolean close = TRUE;
    g_assert_false(themes_page_handle(page, 99, &close));
    g_assert_false(close);
    /* Cancel: the look before */
    page_close(FALSE);
    g_assert_cmpstr(themes_current_name(), ==, "Dark Modern");
    gchar* t = choice_text();
    g_assert_nonnull(strstr(t, "current=Dark Modern"));
    g_free(t);
}

static void test_page_fonts(void) {
    if (no_display()) return;
    setup();
    themes_apply(app, "Dark Modern", TRUE, NULL);
    gint ui = fonts_size(FONT_UI);
    page_open();
    GtkWidget* size_ui = widget_dump_nth(pw, GTK_TYPE_SPIN_BUTTON, 0);
    g_assert_cmpint(gtk_spin_button_get_value_as_int(GTK_SPIN_BUTTON(size_ui)), ==, ui);
    g_assert_cmpstr(gtk_entry_get_placeholder_text(GTK_ENTRY(family_entry(FONT_UI))), ==, fonts_family(FONT_UI));
    gtk_spin_button_set_value(GTK_SPIN_BUTTON(size_ui), ui + 4);
    g_assert_cmpint(fonts_size(FONT_UI), ==, ui + 4);
    /* A family: applied once the typing pauses, or at a button */
    gtk_editable_set_text(GTK_EDITABLE(family_entry(FONT_CODE)), "Bad;Font{");
    spin(700);
    g_assert_true(gtk_widget_has_css_class(family_entry(FONT_CODE), "error"));
    gtk_editable_set_text(GTK_EDITABLE(family_entry(FONT_CODE)), "Monospace");
    gboolean close = FALSE;
    themes_page_handle(page, 99, &close);
    g_assert_false(gtk_widget_has_css_class(family_entry(FONT_CODE), "error"));
    g_assert_cmpstr(fonts_family(FONT_CODE), ==, "Monospace");
    /* Kept: saved */
    page_close(TRUE);
    gchar* t = choice_text();
    gchar* want = g_strdup_printf("ui_size=%d", ui + 4);
    g_assert_nonnull(strstr(t, want));
    g_assert_nonnull(strstr(t, "code=Monospace"));
    g_free(want);
    g_free(t);
    /* Back to the theme's size: no override */
    page_open();
    gtk_spin_button_set_value(GTK_SPIN_BUTTON(widget_dump_nth(pw, GTK_TYPE_SPIN_BUTTON, 0)), ui);
    gtk_editable_set_text(GTK_EDITABLE(family_entry(FONT_CODE)), "");
    page_close(TRUE);
    t = choice_text();
    g_assert_null(strstr(t, "ui_size"));
    g_assert_null(strstr(t, "code="));
    g_free(t);
}

static void test_page_actions(void) {
    if (no_display()) return;
    setup();
    themes_apply(app, "Dark Modern", TRUE, NULL);
    page_open();
    gboolean close = TRUE;
    /* Save As: a built-in name refused, a new one saved and selected */
    answer_ok = TRUE;
    answer_text = "Light Modern";
    g_string_truncate(dialogs, 0);
    g_assert_true(themes_page_handle(page, THEMES_RESPONSE_SAVE_AS, &close));
    g_assert_false(close);
    g_assert_cmpstr(dialogs->str, ==, "[Save Theme As|Save the current colours and fonts as a theme named:]"
                                      "[Theme Not Saved|A built-in theme has this name: choose another one.]");
    answer_text = "  Saved One ";
    g_string_truncate(dialogs, 0);
    themes_page_handle(page, THEMES_RESPONSE_SAVE_AS, &close);
    g_assert_nonnull(row_of("Saved One"));
    g_assert_true(gtk_list_box_get_selected_row(list()) == row_of("Saved One"));
    g_assert_cmpstr(themes_current_name(), ==, "Saved One");
    /* Cancelled: nothing */
    answer_ok = FALSE;
    themes_page_handle(page, THEMES_RESPONSE_SAVE_AS, &close);
    /* From Image: a file that is not one, then an image */
    answer_ok = TRUE;
    answer_path = "/nonexistent/x.png";
    answer_text = "Pic";
    g_string_truncate(dialogs, 0);
    themes_page_handle(page, THEMES_RESPONSE_FROM_IMAGE, &close);
    g_assert_nonnull(strstr(dialogs->str, "[Theme Not Created|/nonexistent/x.png cannot be read as an image"));
    gchar* png = g_build_filename(root, "pic.png", NULL);
    answer_path = png;
    themes_page_handle(page, THEMES_RESPONSE_FROM_IMAGE, &close);
    g_assert_nonnull(row_of("Pic"));
    g_assert_cmpstr(themes_current_name(), ==, "Pic");
    g_free(png);
    /* Delete: asked, then the file gone and Dark Modern selected */
    gtk_list_box_select_row(list(), row_of("Saved One"));
    answer_ok = FALSE;
    themes_page_handle(page, THEMES_RESPONSE_DELETE, &close);
    g_assert_nonnull(row_of("Saved One"));
    answer_ok = TRUE;
    g_string_truncate(dialogs, 0);
    themes_page_handle(page, THEMES_RESPONSE_DELETE, &close);
    g_assert_true(g_str_has_prefix(dialogs->str, "[Delete Theme|Delete the theme “Saved One” and its file "));
    g_assert_null(row_of("Saved One"));
    g_assert_true(gtk_list_box_get_selected_row(list()) == row_of("Dark Modern"));
    g_assert_cmpstr(themes_current_name(), ==, "Dark Modern");
    /* A built-in theme: no Delete, no Edit */
    g_string_truncate(dialogs, 0);
    themes_page_handle(page, THEMES_RESPONSE_DELETE, &close);
    themes_page_handle(page, THEMES_RESPONSE_EDIT, &close);
    g_assert_false(close);
    g_assert_cmpstr(dialogs->str, ==, "");
    /* Edit: closes, the file opened once the page is freed */
    gtk_list_box_select_row(list(), row_of("Mine"));
    themes_page_handle(page, THEMES_RESPONSE_EDIT, &close);
    g_assert_true(close);
    g_string_truncate(opened, 0);
    page_close(TRUE);
    gchar* want = g_strdup_printf("[mine.ini %s/mine.ini]", udir);
    g_assert_cmpstr(opened->str, ==, want);
    g_free(want);
    g_assert_cmpstr(themes_current_name(), ==, "Mine");
    themes_apply(app, "Dark Modern", TRUE, NULL);
}

static void make_image(void) {
    gchar* path = g_build_filename(root, "pic.png", NULL);
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 40, 30);
    guchar* px = gdk_pixbuf_get_pixels(pb);
    gint stride = gdk_pixbuf_get_rowstride(pb);
    for (gint y = 0; y < 30; y++) {
        for (gint x = 0; x < 40; x++) {
            guchar* p = px + y * stride + x * 3;
            p[0] = (guchar)(x * 6);
            p[1] = (guchar)(y < 15 ? 30 : 200);
            p[2] = (guchar)(120 + y * 3);
        }
    }
    gdk_pixbuf_save(pb, path, "png", NULL, NULL);
    g_object_unref(pb);
    g_free(path);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    root = g_dir_make_tmp("themes-XXXXXX", NULL);
    gchar* home = g_build_filename(root, ".home", NULL);
    g_setenv("HOME", home, TRUE);
    gchar* data = g_build_filename(home, ".data", NULL);
    gchar* config = g_build_filename(home, ".config", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_setenv("XDG_CONFIG_HOME", config, TRUE);
    make_image();
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/themes/apply", test_apply);
    g_test_add_func("/themes/zoom", test_zoom);
    g_test_add_func("/themes/file_edited", test_file_edited);
    g_test_add_func("/themes/page", test_page);
    g_test_add_func("/themes/page_fonts", test_page_fonts);
    g_test_add_func("/themes/page_actions", test_page_actions);
    int status = g_test_run();
    const gchar* rm_argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(config);
    g_free(data);
    g_free(home);
    return status;
}

/* Unit tests of latex_build (rust/lookin/src/latex/latex_build.rs): a
 * saved .tex file asks for a compilation (APP_EVENT_LATEX_SAVED with
 * latex_saved_path) only when compiling on save is on, not for other
 * files; a built PDF shown in the preview as a selected file (raw off,
 * zoom 1, from the editor, the status updated) or reloaded when it is
 * shown already (APP_EVENT_PREVIEW_STALE); a selected tab's PDF found in a
 * worker (the main document of a chapter) and shown, not when it was not
 * built, when another tab was selected meanwhile, when shown already, when
 * freed meanwhile, when another tab's search came at once (not cut by a
 * non-LaTeX one); latex_sync told after a build; free. A load of the
 * preview is seen at the status that follows it (a new preview job, then
 * cancelled: there is no viewer here). Needs a display (GTK): skipped
 * without one. */
#include "latex/latex_build.h"
#include "core/app_events.h"
#include "explorer/fs_watch.h"
#include "latex/latex_sync.h"
#include "preview/preview_state.h"
#include "display_test.h"
#include <glib/gstdio.h>
#include <string.h>

static GString* calls;
static gchar* dir;
static AppData* app;
static EditorTab tabs[2];

static GCancellable* seen_load; /* the preview job seen last (a reference) */

/* A new preview job since the last status: the file loaded (the state names
 * it then), its job cancelled (its result dropped, there is no viewer) */
static void note_load(AppData* a) {
    if (a->preview_cancellable == NULL || a->preview_cancellable == seen_load) return;
    g_set_object(&seen_load, a->preview_cancellable);
    gchar* base = g_path_get_basename(preview_state_path(a));
    g_string_append_printf(calls, "[load %s %s]", preview_state_name(a), base);
    g_free(base);
    g_cancellable_cancel(a->preview_cancellable);
}

static void on_saved(AppData* a) {
    gchar* base = g_path_get_basename(a->latex_saved_path);
    g_string_append_printf(calls, "[saved %s]", base);
    g_free(base);
}
static void on_stale(AppData* a) {
    (void)a;
    g_string_append(calls, "[stale]");
}
static void on_status(AppData* a) {
    note_load(a);
    g_string_append(calls, "[status]");
}

static gchar* in_dir(const gchar* name) {
    return g_build_filename(dir, name, NULL);
}

static void write_file(const gchar* name, const gchar* text) {
    gchar* path = in_dir(name);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    g_free(path);
}

static void check_calls(const gchar* want) {
    g_assert_cmpstr(calls->str, ==, want);
    g_string_truncate(calls, 0);
}

/* Spin until calls holds want (at most 5 s) */
static void wait_calls(const gchar* want) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (strcmp(calls->str, want) != 0 && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    check_calls(want);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void setup(void) {
    calls = g_string_new(NULL);
    dir = g_dir_make_tmp("test-latex-build-XXXXXX", NULL);
    write_file("main.tex", "\\documentclass{article}\n\\begin{document}\n\\input{intro}\n\\end{document}\n");
    write_file("intro.tex", "\\section{Intro}\n");
    write_file("notes.txt", "x");
    app = g_new0(AppData, 1);
    app->settings.latex_on_save = TRUE;
    app_events_subscribe(app, APP_EVENT_LATEX_SAVED, on_saved);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    tabs[0].path = in_dir("intro.tex");
    tabs[1].path = in_dir("notes.txt");
}

static void teardown(void) {
    latex_build_free(app);
    g_assert_null(app->latex_build);
    g_assert_null(app->latex_saved_path);
    spin(50);
    monitor_file(app, NULL);
    preview_state_free(app);
    g_clear_object(&app->preview_cancellable);
    g_clear_object(&seen_load);
    app_events_free(app);
    g_free(app);
    for (gint i = 0; i < 2; i++) g_free(tabs[i].path);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(dir);
    g_string_free(calls, TRUE);
}

static void test_saved(void) {
    if (no_display()) return;
    setup();
    latex_build_saved(app, tabs[0].path);
    check_calls("[saved intro.tex]");
    latex_build_saved(app, tabs[1].path); /* not LaTeX */
    latex_build_saved(app, NULL);
    latex_build_saved(NULL, tabs[0].path);
    check_calls("");
    gchar* upper = in_dir("A.TEX");
    latex_build_saved(app, upper); /* the suffix is .tex, lower case */
    g_free(upper);
    app->settings.latex_on_save = FALSE;
    latex_build_saved(app, tabs[0].path);
    check_calls("");
    g_assert_true(g_str_has_suffix(app->latex_saved_path, "intro.tex"));
    teardown();
}

static void test_show_built(void) {
    if (no_display()) return;
    setup();
    write_file("main.pdf", "%PDF");
    gchar* pdf = in_dir("main.pdf");
    preview_state_set_raw(app, TRUE);
    preview_state_set_zoom(app, 3.0);
    app->file_dirty = TRUE;
    latex_build_show_built(app, pdf);
    check_calls("[load main.pdf main.pdf][status]");
    g_assert_cmpstr(preview_state_path(app), ==, pdf);
    g_assert_cmpstr(preview_state_name(app), ==, "main.pdf");
    g_assert_false(preview_state_raw(app));
    g_assert_cmpfloat(preview_state_zoom(app), ==, 1.0);
    g_assert_true(preview_state_from_editor(app));
    g_assert_false(app->file_dirty);
    /* Shown already: reloaded where it is */
    preview_state_set_zoom(app, 2.0);
    latex_build_show_built(app, pdf);
    check_calls("[stale]");
    g_assert_cmpfloat(preview_state_zoom(app), ==, 2.0);
    latex_build_show_built(app, NULL);
    latex_build_show_built(NULL, pdf);
    check_calls("");
    /* latex_sync told: it follows the preview's changes from then on */
    GtkWidget* win = gtk_window_new();
    app->window = GTK_WINDOW(win);
    app->buffer = gtk_text_buffer_new(NULL);
    latex_sync_init(app);
    guint changed = g_signal_lookup("changed", GTK_TYPE_TEXT_BUFFER);
    g_assert_false(g_signal_has_handler_pending(app->buffer, changed, 0, FALSE));
    latex_build_show_built(app, pdf);
    check_calls("[stale]");
    g_assert_true(g_signal_has_handler_pending(app->buffer, changed, 0, FALSE));
    latex_sync_free(app);
    g_clear_object(&app->buffer);
    gtk_window_destroy(GTK_WINDOW(win));
    app->window = NULL;
    g_free(pdf);
    teardown();
}

static void test_show_pdf(void) {
    if (no_display()) return;
    setup();
    /* Not built yet: nothing */
    app->last_focused_editor = &tabs[0];
    latex_build_show_pdf(app, tabs[0].path);
    g_assert_nonnull(app->latex_build);
    spin(300);
    check_calls("");
    /* Built: the chapter's main document's PDF is shown */
    write_file("main.pdf", "%PDF");
    latex_build_show_pdf(app, tabs[0].path);
    wait_calls("[load main.pdf main.pdf][status]");
    /* Shown already: left as it is */
    latex_build_show_pdf(app, tabs[0].path);
    spin(300);
    check_calls("");
    /* Another tab selected meanwhile */
    preview_state_set_file(app, NULL, NULL);
    app->last_focused_editor = &tabs[1];
    latex_build_show_pdf(app, tabs[0].path);
    spin(300);
    check_calls("");
    /* Not LaTeX, NULL: no search, the one under way goes on */
    latex_build_free(app);
    latex_build_show_pdf(app, tabs[1].path);
    latex_build_show_pdf(app, NULL);
    latex_build_show_pdf(NULL, tabs[0].path);
    g_assert_null(app->latex_build);
    app->last_focused_editor = &tabs[0];
    latex_build_show_pdf(app, tabs[0].path);
    latex_build_show_pdf(app, tabs[1].path);
    wait_calls("[load main.pdf main.pdf][status]");
    /* Another tab's search at once: the first one's answer is dropped */
    preview_state_set_file(app, NULL, NULL);
    gchar* main_tex = in_dir("main.tex");
    latex_build_show_pdf(app, tabs[0].path);
    latex_build_show_pdf(app, main_tex);
    g_free(main_tex);
    spin(300);
    check_calls("");
    /* Freed meanwhile: nothing comes */
    latex_build_show_pdf(app, tabs[0].path);
    latex_build_free(app);
    spin(300);
    check_calls("");
    /* The same tab twice: shown once */
    latex_build_show_pdf(app, tabs[0].path);
    latex_build_show_pdf(app, tabs[0].path);
    wait_calls("[load main.pdf main.pdf][status]");
    spin(200);
    check_calls("");
    teardown();
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/latex_build/saved", test_saved);
    g_test_add_func("/latex_build/show_built", test_show_built);
    g_test_add_func("/latex_build/show_pdf", test_show_pdf);
    return g_test_run();
}

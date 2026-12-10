/* Differential test of editor_request (tools/rust_difftest.sh
 * src/editor/editor_request.c), on the frame of gtk_side.h.
 *
 * Steps: app->edit_request_path set to a random path (absolute, relative,
 * a folder, a trailing slash, UTF-8 or invalid bytes, empty) or NULL, then
 * editor_edit_requested() (NULL app too). editor_open_at() is a fake
 * (wrapped, still C): it records its arguments and returns a tab or NULL
 * at random. Compared after each step: the calls of the fake, whether the
 * request path was taken, the notice of the app (app_notice_get(), its undo
 * flag and serial); every message logged.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=editor_open_at"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_request.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "gtk_side.h"

void c_editor_edit_requested(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gboolean open_ok;
static EditorTab fake_tab;

EditorTab* __wrap_editor_open_at(AppData* a, const gchar* path, gint line, gint index);
EditorTab* __wrap_editor_open_at(AppData* a, const gchar* path, gint line, gint index) {
    (void)a;
    gchar* esc = g_strescape(path, NULL);
    g_string_append_printf(events, "[open %s %d %d -> %s]", esc, line, index, open_ok ? "tab" : "NULL");
    g_free(esc);
    return open_ok ? &fake_tab : NULL;
}

static const gchar* const PATHS[] = {
    "/tmp/a.txt", "/tmp/dir/", "relative/file.c", "file", "/", "", "/tmp/ünïcödé “quoted”.md",
    "/tmp/bad\xff\xfe.txt", "/tmp/%s %d %%", "/a/b/c/d/e/f.tar.gz", "//double//slash",
};

static void run(guint rounds) {
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        gint steps = 3 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(6);
            open_ok = gtk_side_pick(2);
            AppData* a = what == 0 ? NULL : app;
            if (what != 1) {
                g_free(app->edit_request_path);
                app->edit_request_path = g_strdup(GTK_SIDE_SOME(PATHS));
            }
            gchar* esc = app->edit_request_path ? g_strescape(app->edit_request_path, NULL) : g_strdup("(null)");
            g_string_append_printf(s, "step %d app %s path %s open %d: ", what, a ? "set" : "NULL", esc, open_ok);
            g_free(esc);
            CALL(editor_edit_requested)(a);
            gboolean undo = FALSE;
            guint serial = 0;
            const gchar* notice = app_notice_get(app, &undo, &serial);
            gchar* n = notice ? g_strescape(notice, NULL) : g_strdup("(null)");
            g_string_append_printf(s, "%s taken %d notice %s undo %d serial %u", events->str,
                                   app->edit_request_path == NULL, n, undo, serial);
            g_free(n);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        g_free(app->edit_request_path);
        app_events_free(app);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_request", run);
}

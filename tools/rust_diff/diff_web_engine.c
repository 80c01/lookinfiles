/* Differential test of web_engine (tools/rust_difftest.sh
 * src/preview/web_engine.c), on the frame of gtk_side.h, built with
 * HAVE_WEBKIT. The module both sides open is a stand-in
 * (tests/web_engine_fake.c, built by make for test_web_engine under
 * build/tests/fake-webkit: FAKE_WEBKIT_DIR): WebKit itself needs user
 * namespaces for its sandbox, refused here. Its views are labels that
 * record the calls they get.
 *
 * The module is opened once per process: the seed picks the case of the
 * whole run, (seed - 1) % 5: 0 the stand-in, 1 no module, 2 a file that is
 * not a module, 3 a table of another ABI, 4 a library without the table
 * (LOOKINFILES_MODULEDIR, the same path for both sides: messages
 * compared).
 *
 * Each round: web_engine_available(), then steps: a view made (related to
 * the last one at times, callbacks or none), an address loaded (one of a
 * few, NULL), reload, stop, back, forward, on the last view. Compared after
 * each step: available, the view's text and the calls it got, can go back
 * / forward, loading, progress, address, title, the notices the module
 * sent with their data, messages.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/web_engine.h"
#include "gtk_side.h"

gboolean c_web_engine_available(void);
GtkWidget* c_web_engine_new(GtkWidget* related, const WebEngineCallbacks* callbacks, gpointer data);
void c_web_engine_load(GtkWidget* view, const gchar* uri);
void c_web_engine_reload(GtkWidget* view);
void c_web_engine_stop(GtkWidget* view);
void c_web_engine_go_back(GtkWidget* view);
void c_web_engine_go_forward(GtkWidget* view);
gboolean c_web_engine_can_go_back(GtkWidget* view);
gboolean c_web_engine_can_go_forward(GtkWidget* view);
gboolean c_web_engine_is_loading(GtkWidget* view);
gdouble c_web_engine_progress(GtkWidget* view);
const gchar* c_web_engine_uri(GtkWidget* view);
const gchar* c_web_engine_title(GtkWidget* view);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* notices;

static void on_notice(gpointer data, const gchar* message) {
    g_string_append_printf(notices, "notice %s: %s\n", data != NULL ? (const gchar*)data : "NULL", message);
}

static const WebEngineCallbacks CBS = { NULL, NULL, NULL, NULL, NULL, on_notice };
static const WebEngineCallbacks NONE = { NULL, NULL, NULL, NULL, NULL, NULL };

static void record(const gchar* label, GtkWidget* view) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "available %d\n", CALL(web_engine_available)() != 0);
    if (view != NULL) {
        g_string_append_printf(s, "%s", G_OBJECT_TYPE_NAME(view));
        if (GTK_IS_LABEL(view)) g_string_append_printf(s, " \"%s\" wrap %d", gtk_label_get_text(GTK_LABEL(view)),
                                                       gtk_label_get_wrap(GTK_LABEL(view)));
        GString* calls = g_object_get_data(G_OBJECT(view), "calls");
        const gchar* uri = CALL(web_engine_uri)(view);
        const gchar* title = CALL(web_engine_title)(view);
        g_string_append_printf(s, "\ncalls %s\nback %d forward %d loading %d progress %.2f\nuri %s\ntitle %s\n",
                               calls != NULL ? calls->str : "(none)", CALL(web_engine_can_go_back)(view) != 0,
                               CALL(web_engine_can_go_forward)(view) != 0, CALL(web_engine_is_loading)(view) != 0,
                               CALL(web_engine_progress)(view), uri != NULL ? uri : "NULL",
                               title != NULL ? title : "NULL");
    }
    g_string_append(s, notices->str);
    g_string_append(s, gtk_side_logged());
    gtk_side_record(label, s->str);
    g_string_free(s, TRUE);
    g_string_truncate(notices, 0);
}

static void run(guint rounds) {
    notices = g_string_new(NULL);
    const gchar* uris[] = { "https://example.org/", "file:///tmp/page.html", "about:blank", NULL };
    const gchar* datas[] = { "tab", "other", NULL };
    for (guint r = 0; r < rounds; r++) {
        gchar* label = g_strdup_printf("round %u: start", r);
        record(label, NULL);
        g_free(label);
        GPtrArray* views = g_ptr_array_new_with_free_func(g_object_unref);
        GtkWidget* view = NULL;
        guint steps = 2 + gtk_side_pick(8);
        for (guint s = 0; s < steps; s++) {
            gint op = gtk_side_pick(10);
            gchar* what = NULL;
            if (view == NULL || op < 3) {
                GtkWidget* related = view != NULL && gtk_side_pick(2) ? view : NULL;
                const gchar* data = datas[gtk_side_pick(3)];
                view = CALL(web_engine_new)(related, gtk_side_pick(4) ? &CBS : &NONE, (gpointer)data);
                g_ptr_array_add(views, g_object_ref_sink(view));
                what = g_strdup_printf("new%s %s", related != NULL ? " related" : "", data != NULL ? data : "NULL");
            } else if (op < 6) {
                const gchar* uri = uris[gtk_side_pick(G_N_ELEMENTS(uris))];
                if (uri == NULL && gtk_side_pick(2)) uri = "https://example.org/";
                CALL(web_engine_load)(view, uri);
                what = g_strdup_printf("load %s", uri != NULL ? uri : "NULL");
            } else if (op == 6) {
                CALL(web_engine_reload)(view);
                what = g_strdup("reload");
            } else if (op == 7) {
                CALL(web_engine_stop)(view);
                what = g_strdup("stop");
            } else if (op == 8) {
                CALL(web_engine_go_back)(view);
                what = g_strdup("back");
            } else {
                CALL(web_engine_go_forward)(view);
                what = g_strdup("forward");
            }
            label = g_strdup_printf("round %u step %u: %s", r, s, what);
            record(label, view);
            g_free(label);
            g_free(what);
        }
        g_ptr_array_unref(views);
    }
}

int main(int argc, char** argv) {
    gint mode = argc >= 3 ? (atoi(argv[2]) - 1) % 5 : 0;
    if (mode < 0) mode = 0;
    const gchar* fakes = g_getenv("FAKE_WEBKIT_DIR");
    if (fakes == NULL) {
        g_printerr("FAKE_WEBKIT_DIR: build/tests/fake-webkit (make builds it with test_web_engine)\n");
        return 2;
    }
    /* Made by the parent: the sides (run again from main()) find it */
    gboolean mine = g_getenv("WEB_ENGINE_DIR") == NULL;
    gchar* dir = mine ? g_dir_make_tmp("web-engine-XXXXXX", NULL) : g_strdup(g_getenv("WEB_ENGINE_DIR"));
    g_setenv("WEB_ENGINE_DIR", dir, TRUE);
    gchar* garbage = g_build_filename(dir, "lookinfiles-webkit.so", NULL);
    if (mine) g_file_set_contents(garbage, "not a module\n", -1, NULL);
    gchar* missing = g_build_filename(dir, "empty", NULL);
    gchar* moduledir = mode == 0   ? g_build_filename(fakes, "ok", NULL)
                       : mode == 1 ? g_strdup(missing)
                       : mode == 2 ? g_strdup(dir)
                       : mode == 3 ? g_build_filename(fakes, "abi", NULL)
                                   : g_build_filename(fakes, "none", NULL);
    g_setenv("LOOKINFILES_MODULEDIR", moduledir, TRUE);
    int rc = gtk_side_main(argc, argv, "web_engine", run);
    if (mine) {
        g_unlink(garbage);
        g_rmdir(dir);
    }
    g_free(moduledir);
    g_free(missing);
    g_free(garbage);
    g_free(dir);
    return rc;
}

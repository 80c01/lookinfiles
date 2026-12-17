/* Unit tests of web_engine (rust/lookin/src/preview/web_engine.rs). Built
 * with WebKit, the module is opened at the first view; the tests open
 * stand-ins of it (tests/web_engine_fake.c, the Makefile builds them under
 * tests/fake-webkit/): the table found, each call reaching the module's
 * table with its view; no module, a file that is not one, a table of
 * another ABI, a library without the table: a label in place of the view,
 * one message, the engine no longer available, the calls doing nothing.
 * The module is opened once per process: each case runs in a subprocess.
 * Built without WebKit: no engine. Needs a display: skipped without one. */
#include "preview/web_engine.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* fakes; /* tests/fake-webkit next to this test */
static GString* notices;

static void on_notice(gpointer data, const gchar* message) {
    g_string_append_printf(notices, "%s %s;", (const gchar*)data, message);
}

static const WebEngineCallbacks CBS = { NULL, NULL, NULL, NULL, NULL, on_notice };

#ifdef HAVE_WEBKIT
static const gchar* calls(GtkWidget* view) {
    GString* s = g_object_get_data(G_OBJECT(view), "calls");
    return s != NULL ? s->str : "(none)";
}

static void use_dir(const gchar* name) {
    gchar* dir = g_build_filename(fakes, name, NULL);
    g_setenv("LOOKINFILES_MODULEDIR", dir, TRUE);
    g_free(dir);
}

static void found_body(void) {
    use_dir("ok");
    g_assert_true(web_engine_available());
    GtkWidget* view = g_object_ref_sink(web_engine_new(NULL, &CBS, "data"));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(view)), ==, "fake view 1");
    g_assert_cmpstr(notices->str, ==, "data fake view 1;");
    g_assert_true(web_engine_available());
    g_assert_null(web_engine_uri(view));
    g_assert_null(web_engine_title(view));
    g_assert_false(web_engine_can_go_back(view));
    g_assert_false(web_engine_can_go_forward(view));
    g_assert_false(web_engine_is_loading(view));
    g_assert_cmpfloat(web_engine_progress(view), ==, 0.0);
    web_engine_load(view, "https://example.org/a");
    g_assert_cmpstr(web_engine_uri(view), ==, "https://example.org/a");
    g_assert_cmpstr(web_engine_title(view), ==, "fake view 1");
    g_assert_false(web_engine_can_go_back(view));
    g_assert_true(web_engine_can_go_forward(view));
    g_assert_true(web_engine_is_loading(view));
    g_assert_cmpfloat(web_engine_progress(view), ==, 0.25);
    web_engine_load(view, "https://example.org/b");
    g_assert_true(web_engine_can_go_back(view));
    g_assert_false(web_engine_can_go_forward(view));
    g_assert_false(web_engine_is_loading(view));
    g_assert_cmpfloat(web_engine_progress(view), ==, 0.5);
    web_engine_reload(view);
    web_engine_stop(view);
    web_engine_go_back(view);
    web_engine_go_forward(view);
    g_assert_cmpstr(calls(view), ==,
                    "new related NULL;load https://example.org/a;load https://example.org/b;reload;stop;back;forward;");
    /* A view related to the first: the module opened once */
    GtkWidget* other = g_object_ref_sink(web_engine_new(view, &CBS, "other"));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(other)), ==, "fake view 2");
    g_assert_cmpstr(calls(other), ==, "new related fake view 1;");
    g_assert_cmpstr(calls(view), ==,
                    "new related NULL;load https://example.org/a;load https://example.org/b;reload;stop;back;forward;");
    g_object_unref(other);
    g_object_unref(view);
}

/* A label in place of the view, the calls doing nothing, not tried again */
static void check_label(void) {
    GtkWidget* view = g_object_ref_sink(web_engine_new(NULL, &CBS, "data"));
    g_assert_true(GTK_IS_LABEL(view));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(view)), ==,
                    "Browser tabs could not load WebKitGTK 6.0 (see the terminal output)");
    g_assert_true(gtk_label_get_wrap(GTK_LABEL(view)));
    g_assert_false(web_engine_available());
    web_engine_load(view, "https://example.org/");
    web_engine_reload(view);
    web_engine_stop(view);
    web_engine_go_back(view);
    web_engine_go_forward(view);
    g_assert_false(web_engine_can_go_back(view));
    g_assert_false(web_engine_can_go_forward(view));
    g_assert_false(web_engine_is_loading(view));
    g_assert_cmpfloat(web_engine_progress(view), ==, 0.0);
    g_assert_null(web_engine_uri(view));
    g_assert_null(web_engine_title(view));
    g_assert_cmpstr(notices->str, ==, "");
    GtkWidget* again = g_object_ref_sink(web_engine_new(view, &CBS, "data"));
    g_assert_true(GTK_IS_LABEL(again));
    g_assert_false(web_engine_available());
    g_object_unref(again);
    g_object_unref(view);
}

static void missing_body(void) {
    use_dir("not-there");
    g_assert_false(web_engine_available());
    /* Looked for once: a module there now is not seen */
    use_dir("ok");
    g_assert_false(web_engine_available());
    check_label();
}

static void not_module_body(void) {
    gchar* dir = g_dir_make_tmp("web_engine-XXXXXX", NULL);
    gchar* file = g_build_filename(dir, "lookinfiles-webkit.so", NULL);
    g_file_set_contents(file, "not a module\n", -1, NULL);
    g_setenv("LOOKINFILES_MODULEDIR", dir, TRUE);
    /* Found: available until it is opened */
    g_assert_true(web_engine_available());
    check_label();
    g_unlink(file);
    g_rmdir(dir);
    g_free(file);
    g_free(dir);
}

static void abi_body(void) {
    use_dir("abi");
    g_assert_true(web_engine_available());
    check_label();
}

static void no_table_body(void) {
    use_dir("none");
    g_assert_true(web_engine_available());
    check_label();
}

/* The case run in a subprocess (the module is opened once per process) */
static void in_subprocess(void (*body)(void), const gchar* stderr_pattern) {
    if (no_display()) return;
    if (g_test_subprocess()) {
        body();
        return;
    }
    g_test_trap_subprocess(NULL, 60 * G_USEC_PER_SEC, G_TEST_SUBPROCESS_DEFAULT);
    g_test_trap_assert_passed();
    if (stderr_pattern != NULL) g_test_trap_assert_stderr(stderr_pattern);
    else g_test_trap_assert_stderr("");
}

static void test_found(void) {
    in_subprocess(found_body, NULL);
}

static void test_missing(void) {
    in_subprocess(missing_body, "lookinfiles: browser tabs: cannot use lookinfiles-webkit.so: "
                                "not found (make builds it next to the program)\n");
}

static void test_not_module(void) {
    in_subprocess(not_module_body, "lookinfiles: browser tabs: cannot use /*/lookinfiles-webkit.so: *\n");
}

static void test_abi(void) {
    in_subprocess(abi_body, "lookinfiles: browser tabs: cannot use /*/abi/lookinfiles-webkit.so: "
                            "another version of the module\n");
}

static void test_no_table(void) {
    in_subprocess(no_table_body, "lookinfiles: browser tabs: cannot use /*/none/lookinfiles-webkit.so: "
                                 "another version of the module\n");
}
#else
static void test_none(void) {
    if (no_display()) return;
    g_assert_false(web_engine_available());
    GtkWidget* view = g_object_ref_sink(web_engine_new(NULL, &CBS, "data"));
    g_assert_true(GTK_IS_DRAWING_AREA(view));
    web_engine_load(view, "https://example.org/");
    g_assert_false(web_engine_can_go_back(view));
    g_assert_false(web_engine_is_loading(view));
    g_assert_null(web_engine_uri(view));
    g_assert_cmpstr(notices->str, ==, "");
    g_object_unref(view);
}
#endif

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    notices = g_string_new(NULL);
    gchar* tests_dir = g_path_get_dirname(argv[0]);
    fakes = g_build_filename(tests_dir, "fake-webkit", NULL);
    if (!g_path_is_absolute(fakes)) {
        gchar* cwd = g_get_current_dir();
        gchar* abs = g_build_filename(cwd, fakes, NULL);
        g_free(fakes);
        fakes = abs;
        g_free(cwd);
    }
    g_free(tests_dir);
#ifdef HAVE_WEBKIT
    g_test_add_func("/web_engine/found", test_found);
    g_test_add_func("/web_engine/missing", test_missing);
    g_test_add_func("/web_engine/not_module", test_not_module);
    g_test_add_func("/web_engine/abi", test_abi);
    g_test_add_func("/web_engine/no_table", test_no_table);
#else
    g_test_add_func("/web_engine/none", test_none);
#endif
    return g_test_run();
}

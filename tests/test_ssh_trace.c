/* Unit tests for src/core/ssh_trace.c: the LOOKINFILES_SSH_LOG debug log,
 * read once per process (set before the first test). */
#include "core/ssh_trace.h"

#include <glib/gstdio.h>
#include <libssh/callbacks.h>
#include <string.h>

static gchar* log_path;

/* The log's lines without their time and thread ("12:00:00.000000 [0x..] ") */
static gchar* lines(void) {
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(log_path, &text, NULL, NULL));
    GString* out = g_string_new(NULL);
    gchar** v = g_strsplit(text, "\n", -1);
    for (gchar** l = v; *l != NULL; l++) {
        if (**l == '\0') continue;
        const gchar* rest = strstr(*l, "] ");
        g_assert_nonnull(rest);
        g_assert_cmpuint((gsize)(strchr(*l, ' ') - *l), ==, 15); /* %H:%M:%S.%f */
        g_string_append_printf(out, "%s\n", rest + 2);
    }
    g_strfreev(v);
    g_free(text);
    return g_string_free(out, FALSE);
}

static void test_log(void) {
    g_assert_true(ssh_trace_enabled());
    ssh_trace("step %s [%d]", "one", 7);
    /* libssh messages: repeats folded into one count */
    ssh_trace_thread();
    ssh_logging_callback cb = ssh_get_log_callback();
    g_assert_nonnull(cb);
    for (int i = 0; i < 3; i++) cb(2, "ssh_connect", "again", NULL);
    cb(1, NULL, NULL, NULL);
    g_autofree gchar* got = lines();
    g_assert_cmpstr(got, ==,
                    "---- ssh log started\n"
                    "step one [7]\n"
                    "libssh(2) ssh_connect: again\n"
                    "libssh: (previous message 2 more times)\n"
                    "libssh(1) : \n");
    /* Read once: another path later changes nothing */
    g_setenv("LOOKINFILES_SSH_LOG", "/nonexistent-dir/x.log", TRUE);
    ssh_trace_setup();
    g_assert_true(ssh_trace_enabled());
}

/* The first 300 calls, then one in a thousand */
static void test_sample(void) {
    guint counter = 0;
    guint yes = 0;
    for (guint i = 0; i < 3000; i++) yes += ssh_trace_sample(&counter);
    g_assert_cmpuint(counter, ==, 3000);
    g_assert_cmpuint(yes, ==, 300 + 3); /* 1000, 2000, 3000 */
}

static void test_session(void) {
    ssh_session s = ssh_new();
    ssh_options_set(s, SSH_OPTIONS_HOST, "example.org");
    ssh_options_set(s, SSH_OPTIONS_USER, "alice");
    unsigned int port = 2222;
    ssh_options_set(s, SSH_OPTIONS_PORT, &port);
    ssh_trace_session(s);
    ssh_free(s);
    g_autofree gchar* got = lines();
    g_autofree gchar* want = g_strdup_printf("connect alice@example.org port 2222 proxy=none (libssh %s)\n", ssh_version(0));
    g_assert_true(g_str_has_suffix(got, want));
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    gchar* dir = g_dir_make_tmp("ssh_trace_test_XXXXXX", NULL);
    log_path = g_build_filename(dir, "ssh.log", NULL);
    g_setenv("LOOKINFILES_SSH_LOG", log_path, TRUE);
    ssh_trace_setup();
    g_test_add_func("/ssh_trace/log", test_log);
    g_test_add_func("/ssh_trace/sample", test_sample);
    g_test_add_func("/ssh_trace/session", test_session);
    int rc = g_test_run();
    g_unlink(log_path);
    g_rmdir(dir);
    g_free(log_path);
    g_free(dir);
    return rc;
}

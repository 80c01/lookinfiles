/* For the unit tests of the modules that ask the language servers
 * (code_intel): a fake server, tests/fixtures/fake_lsp_script.py, run as
 * the server of chosen languages through lsp.ini in a configuration folder
 * of the test's own (every other language has none). The test says what
 * the server can do (fake_lsp_caps()), answers some methods at once
 * (fake_lsp_auto()), finds the requests the server got (fake_lsp_wait())
 * and answers them when it likes (fake_lsp_reply()). Waits spin the main
 * context, at most 10 s.
 *
 * fake_lsp_init() goes first in main(), before anything reads the
 * configuration folder, fake_lsp_cleanup() last; code_intel_shutdown()
 * ends a test's servers. */
#ifndef FAKE_LSP_H
#define FAKE_LSP_H

#include <glib.h>
#include <glib/gstdio.h>
#include <stdio.h>
#include <string.h>

#include "code/code_intel.h"

static gchar* fake_lsp_dir;     /* the server's folder (caps.json, auto.json, log, ctl/) */
static gchar* fake_lsp_config;  /* XDG_CONFIG_HOME */
static GString* fake_lsp_autos; /* "\"method\":result," of auto.json */
static guint fake_lsp_seq;
static gchar* fake_lsp_name;   /* the server's name */

#define FAKE_LSP_WAIT_US (10 * G_USEC_PER_SEC)

/* Spin the main context until cond holds (at most 10 s); then assert it */
#define FAKE_LSP_SPIN_UNTIL(cond)                                                  \
    do {                                                                           \
        gint64 fake_lsp_end_ = g_get_monotonic_time() + FAKE_LSP_WAIT_US;          \
        while (!(cond) && g_get_monotonic_time() < fake_lsp_end_) {                \
            if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);            \
        }                                                                          \
        g_assert_true(cond);                                                       \
    } while (0)

static inline void fake_lsp_write(const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(fake_lsp_dir, name, NULL);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    g_free(path);
}

static inline void fake_lsp_write_autos(void) {
    gchar* text = g_strdup_printf("{%.*s}", (gint)(fake_lsp_autos->len > 0 ? fake_lsp_autos->len - 1 : 0),
                                  fake_lsp_autos->str);
    fake_lsp_write("auto.json", text);
    g_free(text);
}

/* What the next server started says it can do (a JSON capabilities object) */
static inline void fake_lsp_caps(const gchar* capabilities) {
    gchar* text = g_strdup_printf("{\"name\":\"%s\",\"capabilities\":%s}", fake_lsp_name, capabilities);
    fake_lsp_write("caps.json", text);
    g_free(text);
}

/* The server's log, its lines forgotten, the automatic answers dropped */
static inline void fake_lsp_reset(void) {
    fake_lsp_write("log", "");
    g_string_truncate(fake_lsp_autos, 0);
    fake_lsp_write_autos();
}

/* Answer method at once with result (JSON; NULL: an error) from now on */
static inline void fake_lsp_auto(const gchar* method, const gchar* result) {
    g_string_append_printf(fake_lsp_autos, "\"%s\":%s,", method,
                           result != NULL ? result : "{\"__error__\":\"failed\"}");
    fake_lsp_write_autos();
}

/* The lines of the log */
static inline gchar** fake_lsp_lines(void) {
    gchar* path = g_build_filename(fake_lsp_dir, "log", NULL);
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) text = g_strdup("");
    g_free(path);
    gchar** lines = g_strsplit(text, "\n", -1);
    g_free(text);
    return lines;
}

/* How many messages of method the server got */
static inline guint fake_lsp_count(const gchar* method) {
    gchar** lines = fake_lsp_lines();
    gsize n = strlen(method);
    guint count = 0;
    for (gchar** l = lines; *l != NULL; l++) {
        if (strncmp(*l, method, n) == 0 && (*l)[n] == ' ') count++;
    }
    g_strfreev(lines);
    return count;
}

/* The nth (from 0) message of method: its id (-1 for a notification; the
 * test fails if it does not come), params the parameters (JSON, caller
 * frees; may be NULL) */
static inline gint64 fake_lsp_find(const gchar* method, guint nth, gchar** params) {
    gchar** lines = fake_lsp_lines();
    gsize n = strlen(method);
    gint64 id = G_MININT64;
    for (gchar** l = lines; *l != NULL; l++) {
        if (strncmp(*l, method, n) != 0 || (*l)[n] != ' ') continue;
        if (nth-- > 0) continue;
        gchar** parts = g_strsplit(*l + n + 1, " ", 2);
        id = g_strcmp0(parts[0], "-") == 0 ? -1 : g_ascii_strtoll(parts[0], NULL, 10);
        if (params != NULL) *params = g_strdup(parts[1] != NULL ? parts[1] : "");
        g_strfreev(parts);
        break;
    }
    g_strfreev(lines);
    return id;
}

/* fake_lsp_find(), waited for */
static inline gint64 fake_lsp_wait(const gchar* method, guint nth, gchar** params) {
    gint64 end = g_get_monotonic_time() + FAKE_LSP_WAIT_US;
    for (;;) {
        gint64 id = fake_lsp_find(method, nth, params);
        if (id != G_MININT64) return id;
        if (g_get_monotonic_time() > end) break;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    g_error("the fake language server got no %s #%u", method, nth);
    return -1;
}

static inline void fake_lsp_control(const gchar* json) {
    gchar* name = g_strdup_printf("%08u", fake_lsp_seq++);
    gchar* tmp = g_strdup_printf("ctl/%s.tmp", name);
    gchar* final = g_strdup_printf("ctl/%s.json", name);
    fake_lsp_write(tmp, json);
    gchar* from = g_build_filename(fake_lsp_dir, tmp, NULL);
    gchar* to = g_build_filename(fake_lsp_dir, final, NULL);
    g_assert_cmpint(g_rename(from, to), ==, 0);
    g_free(to);
    g_free(from);
    g_free(final);
    g_free(tmp);
    g_free(name);
}

/* Answer request id with result (JSON; NULL: an error) */
static inline void fake_lsp_reply(gint64 id, const gchar* result) {
    gchar* json = result != NULL ? g_strdup_printf("{\"reply\":%" G_GINT64_FORMAT ",\"result\":%s}", id, result)
                                 : g_strdup_printf("{\"reply\":%" G_GINT64_FORMAT ",\"error\":\"failed\"}", id);
    fake_lsp_control(json);
    g_free(json);
}

/* Send a message (JSON-RPC object without "jsonrpc") to the client */
static inline void fake_lsp_send(const gchar* message) {
    gchar* json = g_strdup_printf("{\"send\":%s}", message);
    fake_lsp_control(json);
    g_free(json);
}

/* Wait until the client has read everything the server sent so far: a
 * request of the server, answered once the client got to it */
static inline void fake_lsp_barrier(void) {
    static guint n;
    gchar* id = g_strdup_printf("\"barrier%u\"", n++);
    gchar* msg = g_strdup_printf("{\"id\":%s,\"method\":\"fake/barrier\",\"params\":{}}", id);
    fake_lsp_send(msg);
    gchar* line = g_strdup_printf("response %s ", id);
    gint64 end = g_get_monotonic_time() + FAKE_LSP_WAIT_US;
    gboolean seen = FALSE;
    while (!seen) {
        gchar** lines = fake_lsp_lines();
        for (gchar** l = lines; *l != NULL && !seen; l++) seen = g_str_has_prefix(*l, line);
        g_strfreev(lines);
        if (seen) break;
        g_assert_cmpint(g_get_monotonic_time(), <, end);
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    g_free(line);
    g_free(msg);
    g_free(id);
}

/* Remove the folders of fake_lsp_init() (end of main()) */
static inline void fake_lsp_cleanup(void) {
    gchar* base = g_path_get_dirname(fake_lsp_dir);
    gchar* q = g_shell_quote(base);
    gchar* cmd = g_strdup_printf("rm -rf %s", q);
    g_assert_true(g_spawn_command_line_sync(cmd, NULL, NULL, NULL, NULL));
    g_free(cmd);
    g_free(q);
    g_free(base);
}

/* Start the server of tab and wait until it is ready */
static inline void fake_lsp_ready(AppData* app, EditorTab* tab) {
    g_assert_true(code_intel_provides(app, tab, CODE_INTEL_START, NULL));
    FAKE_LSP_SPIN_UNTIL(code_intel_provides(app, tab, CODE_INTEL_READY, NULL));
}

/* The fake server serves the languages of keys from now on (lsp.ini keys,
 * comma separated: "c,python"; NULL: none), for the CodeIntel made next
 * (a new AppData, or after code_intel_shutdown()) */
static inline void fake_lsp_serve(const gchar* keys) {
    static const gchar* const all[] = {"c", "cpp", "objective-c", "java", "csharp", "python", "shellscript",
                                       "javascript", "go", "rust", "lua", "ruby", "php", "perl", "kotlin", "swift",
                                       "scala", "dart", "haskell", "elixir", "erlang", "latex"};
    gchar* base = g_path_get_dirname(fake_lsp_dir);
    gchar* program = g_build_filename(base, "bin", fake_lsp_name, NULL);
    gchar** served = keys != NULL ? g_strsplit(keys, ",", -1) : g_new0(gchar*, 1);
    GString* ini = g_string_new("[servers]\n");
    for (gsize i = 0; i < G_N_ELEMENTS(all); i++) {
        gboolean on = g_strv_contains((const gchar* const*)served, all[i]);
        g_string_append_printf(ini, "%s=%s\n", all[i], on ? program : "none");
    }
    gchar* ini_path = g_build_filename(fake_lsp_config, "lookinfiles", "lsp.ini", NULL);
    g_assert_true(g_file_set_contents(ini_path, ini->str, -1, NULL));
    g_free(ini_path);
    g_string_free(ini, TRUE);
    g_strfreev(served);
    g_free(program);
    g_free(base);
}

/* The fake server, named name ("clangd": the program's name, then the
 * serverInfo name), serves the languages of keys (fake_lsp_serve()) */
static inline void fake_lsp_init(const gchar* name, const gchar* keys) {
    gchar* base = g_dir_make_tmp("fake-lsp-XXXXXX", NULL);
    g_assert_nonnull(base);
    fake_lsp_dir = g_build_filename(base, "server", NULL);
    fake_lsp_config = g_build_filename(base, "config", NULL);
    fake_lsp_name = g_strdup(name != NULL ? name : "fake-lsp");
    gchar* bin = g_build_filename(base, "bin", NULL);
    gchar* ctl = g_build_filename(fake_lsp_dir, "ctl", NULL);
    gchar* lookin = g_build_filename(fake_lsp_config, "lookinfiles", NULL);
    g_mkdir_with_parents(ctl, 0755);
    g_mkdir_with_parents(bin, 0755);
    g_mkdir_with_parents(lookin, 0755);
    g_setenv("XDG_CONFIG_HOME", fake_lsp_config, TRUE);

    gchar* cwd = g_get_current_dir();
    gchar* script = g_build_filename(cwd, "tests", "fixtures", "fake_lsp_script.py", NULL);
    gchar* program = g_build_filename(bin, fake_lsp_name, NULL);
    gchar* q_script = g_shell_quote(script);
    gchar* q_dir = g_shell_quote(fake_lsp_dir);
    gchar* sh = g_strdup_printf("#!/bin/sh\nexec python3 %s %s\n", q_script, q_dir);
    g_assert_true(g_file_set_contents(program, sh, -1, NULL));
    g_chmod(program, 0755);
    g_free(sh);
    g_free(q_dir);
    g_free(q_script);
    g_free(program);
    g_free(script);
    g_free(cwd);
    g_free(lookin);
    g_free(ctl);
    g_free(bin);
    g_free(base);
    fake_lsp_serve(keys);
    fake_lsp_autos = g_string_new(NULL);
    fake_lsp_caps("{}");
    fake_lsp_reset();
}

/* The position of a request's parameters (line -1 without) */
static inline void fake_lsp_position(const gchar* params, gint* line, gint* character) {
    const gchar* p = params != NULL ? strstr(params, "\"position\":{\"line\":") : NULL;
    *line = *character = -1;
    if (p != NULL) sscanf(p, "\"position\":{\"line\":%d,\"character\":%d", line, character);
}

#endif /* FAKE_LSP_H */

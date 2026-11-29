/* How a project's program is debugged (see debug_config.h) */
#include "debug/debug_config.h"
#include "core/i18n.h"

#include <glib/gstdio.h>
#include <string.h>

DebugConfig* debug_config_new(void) {
    DebugConfig* c = g_new0(DebugConfig, 1);
    c->program = g_strdup("");
    c->args = g_strdup("");
    c->cwd = g_strdup("");
    c->env = g_strdup("");
    c->python = g_strdup("");
    c->module = g_strdup("");
    c->build_first = TRUE;
    c->just_my_code = TRUE;
    return c;
}

void debug_config_free(DebugConfig* c) {
    if (c == NULL) return;
    g_free(c->program);
    g_free(c->args);
    g_free(c->cwd);
    g_free(c->env);
    g_free(c->python);
    g_free(c->module);
    g_free(c);
}

static gboolean is_default(const DebugConfig* c) {
    return c->program[0] == '\0' && c->args[0] == '\0' && c->cwd[0] == '\0' && c->env[0] == '\0' &&
           c->python[0] == '\0' && c->module[0] == '\0' && !c->stop_on_entry && c->build_first && c->just_my_code;
}

struct DebugConfigStore {
    gchar* file;
    GHashTable* configs; /* root -> DebugConfig* */
};

static gchar* get_string(GKeyFile* kf, const gchar* group, const gchar* key) {
    gchar* v = g_key_file_get_string(kf, group, key, NULL);
    return v != NULL ? v : g_strdup("");
}

static gboolean get_bool(GKeyFile* kf, const gchar* group, const gchar* key, gboolean fallback) {
    GError* err = NULL;
    gboolean v = g_key_file_get_boolean(kf, group, key, &err);
    if (err == NULL) return v;
    g_error_free(err);
    return fallback;
}

DebugConfigStore* debug_config_store_new(const gchar* file) {
    DebugConfigStore* s = g_new0(DebugConfigStore, 1);
    s->file = g_strdup(file);
    s->configs = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, (GDestroyNotify)debug_config_free);
    GKeyFile* kf = g_key_file_new();
    if (file != NULL && g_key_file_load_from_file(kf, file, G_KEY_FILE_NONE, NULL)) {
        gchar** roots = g_key_file_get_groups(kf, NULL);
        for (gint i = 0; roots != NULL && roots[i] != NULL; i++) {
            DebugConfig* c = debug_config_new();
            const gchar* g = roots[i];
#define READ(field, key)                  \
    g_free(c->field);                     \
    c->field = get_string(kf, g, key)
            READ(program, "program");
            READ(args, "args");
            READ(cwd, "cwd");
            READ(env, "env");
            READ(python, "python");
            READ(module, "module");
#undef READ
            c->stop_on_entry = get_bool(kf, g, "stop-on-entry", FALSE);
            c->build_first = get_bool(kf, g, "build-first", TRUE);
            c->just_my_code = get_bool(kf, g, "just-my-code", TRUE);
            g_hash_table_replace(s->configs, g_strdup(g), c);
        }
        g_strfreev(roots);
    }
    g_key_file_free(kf);
    return s;
}

void debug_config_store_free(DebugConfigStore* s) {
    if (s == NULL) return;
    g_hash_table_destroy(s->configs);
    g_free(s->file);
    g_free(s);
}

DebugConfig* debug_config_store_get(DebugConfigStore* s, const gchar* root) {
    const gchar* key = root != NULL ? root : "";
    DebugConfig* c = g_hash_table_lookup(s->configs, key);
    if (c == NULL) {
        c = debug_config_new();
        g_hash_table_replace(s->configs, g_strdup(key), c);
    }
    return c;
}

gboolean debug_config_store_has(DebugConfigStore* s, const gchar* root) {
    DebugConfig* c = root != NULL ? g_hash_table_lookup(s->configs, root) : NULL;
    return c != NULL && !is_default(c);
}

static gint by_name(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

gboolean debug_config_store_save(DebugConfigStore* s, GError** error) {
    if (s->file == NULL) return TRUE;
    GKeyFile* kf = g_key_file_new();
    GPtrArray* roots = g_ptr_array_new();
    GHashTableIter it;
    gpointer key, value;
    g_hash_table_iter_init(&it, s->configs);
    while (g_hash_table_iter_next(&it, &key, &value)) {
        if (((const gchar*)key)[0] != '\0' && !is_default(value)) g_ptr_array_add(roots, key);
    }
    g_ptr_array_sort(roots, by_name); /* the same file for the same configurations */
    for (guint i = 0; i < roots->len; i++) {
        const gchar* g = g_ptr_array_index(roots, i);
        const DebugConfig* c = g_hash_table_lookup(s->configs, g);
        g_key_file_set_string(kf, g, "program", c->program);
        g_key_file_set_string(kf, g, "args", c->args);
        g_key_file_set_string(kf, g, "cwd", c->cwd);
        g_key_file_set_string(kf, g, "env", c->env);
        g_key_file_set_string(kf, g, "python", c->python);
        g_key_file_set_string(kf, g, "module", c->module);
        g_key_file_set_boolean(kf, g, "stop-on-entry", c->stop_on_entry);
        g_key_file_set_boolean(kf, g, "build-first", c->build_first);
        g_key_file_set_boolean(kf, g, "just-my-code", c->just_my_code);
    }
    g_ptr_array_unref(roots);
    gchar* dir = g_path_get_dirname(s->file);
    g_mkdir_with_parents(dir, 0700);
    g_free(dir);
    gboolean ok = g_key_file_save_to_file(kf, s->file, error);
    g_key_file_free(kf);
    return ok;
}

gchar* debug_config_path(const gchar* root, const gchar* text) {
    if (text == NULL) return NULL;
    gchar* t = g_strstrip(g_strdup(text));
    gchar* out = NULL;
    if (t[0] == '\0') {
        out = NULL;
    } else if (strcmp(t, "~") == 0) {
        out = g_strdup(g_get_home_dir());
    } else if (g_str_has_prefix(t, "~/")) {
        out = g_build_filename(g_get_home_dir(), t + 2, NULL);
    } else if (g_path_is_absolute(t) || root == NULL) {
        out = g_strdup(t);
    } else {
        out = g_build_filename(root, t, NULL);
    }
    g_free(t);
    if (out == NULL) return NULL;
    gchar* canon = g_canonicalize_filename(out, NULL); /* "./build/app", "../x" */
    g_free(out);
    return canon;
}

gchar** debug_config_split_args(const gchar* text, GError** error) {
    gchar** argv = NULL;
    const gchar* t = text != NULL ? text : "";
    while (*t == ' ' || *t == '\t' || *t == '\n') t++;
    if (*t == '\0') return g_new0(gchar*, 1);
    if (!g_shell_parse_argv(t, NULL, &argv, error)) return NULL;
    return argv;
}

static gboolean is_name(const gchar* s, gsize n) {
    if (n == 0 || g_ascii_isdigit(s[0])) return FALSE;
    for (gsize i = 0; i < n; i++) {
        if (!g_ascii_isalnum(s[i]) && s[i] != '_') return FALSE;
    }
    return TRUE;
}

gchar** debug_config_split_env(const gchar* text, GError** error) {
    gchar** pairs = debug_config_split_args(text, error);
    for (gint i = 0; pairs != NULL && pairs[i] != NULL; i++) {
        const gchar* eq = strchr(pairs[i], '=');
        if (eq == NULL || !is_name(pairs[i], (gsize)(eq - pairs[i]))) {
            g_set_error(error, G_SHELL_ERROR, G_SHELL_ERROR_FAILED, _("Not a NAME=value pair: %s"), pairs[i]);
            g_strfreev(pairs);
            return NULL;
        }
    }
    return pairs;
}

gchar** debug_config_merge_env(gchar** envp, const gchar* const* pairs) {
    for (gint i = 0; pairs != NULL && pairs[i] != NULL; i++) {
        const gchar* eq = strchr(pairs[i], '=');
        if (eq == NULL) continue;
        gchar* name = g_strndup(pairs[i], (gsize)(eq - pairs[i]));
        envp = g_environ_setenv(envp, name, eq + 1, TRUE);
        g_free(name);
    }
    return envp;
}

/* What to start to debug a file (see debug_launch.h) */
#include "debug/debug_launch.h"
#include "code/lsp_protocol.h"
#include "debug/debug_config.h"
#include "jupyter/ipynb_python.h"

#include <glib/gstdio.h>
#include <string.h>

static const gchar* const NATIVE_EXTS[] = { "c", "h", "cc", "cpp", "cxx", "c++", "hpp", "hh", "hxx", "m", "mm",
                                            "rs", "zig", "go", "f", "f90", "f95", "f03", "d", "nim", "odin",
                                            "swift", "s", "asm", NULL };

DebugKind debug_launch_kind(const gchar* path) {
    if (path == NULL) return DEBUG_KIND_NONE;
    const gchar* dot = strrchr(path, '.');
    const gchar* slash = strrchr(path, '/');
    if (dot == NULL || (slash != NULL && dot < slash)) return DEBUG_KIND_NONE;
    gchar* ext = g_ascii_strdown(dot + 1, -1);
    DebugKind kind = DEBUG_KIND_NONE;
    if (strcmp(ext, "py") == 0 || strcmp(ext, "pyw") == 0) {
        kind = DEBUG_KIND_PYTHON;
    } else {
        for (gint i = 0; NATIVE_EXTS[i] != NULL; i++) {
            if (strcmp(ext, NATIVE_EXTS[i]) == 0) kind = DEBUG_KIND_NATIVE;
        }
    }
    g_free(ext);
    return kind;
}

DebugAdapter debug_launch_adapter(DebugKind kind, DebugFindFunc find, gchar*** argv, gchar** name) {
    *argv = NULL;
    if (name != NULL) *name = NULL;
    if (kind == DEBUG_KIND_PYTHON) {
        const gchar* pythons[] = { "python3", "python", NULL };
        for (gint i = 0; pythons[i] != NULL; i++) {
            gchar* py = find(pythons[i]);
            if (py == NULL) continue;
            gchar* v[] = { py, (gchar*)"-m", (gchar*)"debugpy.adapter", NULL };
            *argv = g_strdupv(v);
            g_free(py);
            if (name != NULL) *name = g_strdup("debugpy");
            return DEBUG_ADAPTER_DEBUGPY;
        }
        return DEBUG_ADAPTER_NONE;
    }
    if (kind != DEBUG_KIND_NATIVE) return DEBUG_ADAPTER_NONE;
    const gchar* lldbs[] = { "lldb-dap", "lldb-vscode", NULL };
    for (gint i = 0; lldbs[i] != NULL; i++) {
        gchar* p = find(lldbs[i]);
        if (p == NULL) continue;
        gchar* v[] = { p, NULL };
        *argv = g_strdupv(v);
        g_free(p);
        if (name != NULL) *name = g_strdup(lldbs[i]);
        return DEBUG_ADAPTER_LLDB;
    }
    /* Debian and Ubuntu name it after its LLVM version only */
    for (gint v = 30; v >= 14; v--) {
        for (gint i = 0; lldbs[i] != NULL; i++) {
            gchar* versioned = g_strdup_printf("%s-%d", lldbs[i], v);
            gchar* p = find(versioned);
            if (p == NULL) {
                g_free(versioned);
                continue;
            }
            gchar* vv[] = { p, NULL };
            *argv = g_strdupv(vv);
            g_free(p);
            if (name != NULL) {
                *name = versioned;
            } else {
                g_free(versioned);
            }
            return DEBUG_ADAPTER_LLDB;
        }
    }
    gchar* gdb = find("gdb");
    if (gdb == NULL) return DEBUG_ADAPTER_NONE;
    gchar* v[] = { gdb, (gchar*)"-i", (gchar*)"dap", (gchar*)"-q", NULL };
    *argv = g_strdupv(v);
    g_free(gdb);
    if (name != NULL) *name = g_strdup("gdb");
    return DEBUG_ADAPTER_GDB;
}

gchar** debug_launch_debugpy_argv(const gchar* python) {
    gchar* v[] = { (gchar*)python, (gchar*)"-m", (gchar*)"debugpy.adapter", NULL };
    return g_strdupv(v);
}

gboolean debug_launch_venv_has_debugpy(const gchar* venv) {
    if (venv == NULL) return FALSE;
    gchar* win = g_build_filename(venv, "Lib", "site-packages", "debugpy", NULL);
    gboolean found = g_file_test(win, G_FILE_TEST_IS_DIR);
    g_free(win);
    gchar* lib = g_build_filename(venv, "lib", NULL);
    GDir* d = found ? NULL : g_dir_open(lib, 0, NULL);
    const gchar* name;
    while (d != NULL && !found && (name = g_dir_read_name(d)) != NULL) {
        if (!g_str_has_prefix(name, "python")) continue;
        gchar* pkg = g_build_filename(lib, name, "site-packages", "debugpy", NULL);
        found = g_file_test(pkg, G_FILE_TEST_IS_DIR);
        g_free(pkg);
    }
    if (d != NULL) g_dir_close(d);
    g_free(lib);
    return found;
}

static void append_strings(GString* s, const gchar* const* list) {
    g_string_append_c(s, '[');
    for (gint i = 0; list != NULL && list[i] != NULL; i++) {
        if (i > 0) g_string_append_c(s, ',');
        lsp_json_append_string(s, list[i]);
    }
    g_string_append_c(s, ']');
}

static void append_env(GString* s, DebugAdapter adapter, const gchar* const* env) {
    if (env == NULL || env[0] == NULL) return;
    g_string_append(s, ",\"env\":");
    if (adapter == DEBUG_ADAPTER_LLDB) { /* lldb-dap 19: a list of NAME=value */
        append_strings(s, env);
        return;
    }
    g_string_append_c(s, '{');
    gboolean first = TRUE;
    for (gint i = 0; env[i] != NULL; i++) {
        const gchar* eq = strchr(env[i], '=');
        if (eq == NULL) continue;
        if (!first) g_string_append_c(s, ',');
        first = FALSE;
        gchar* name = g_strndup(env[i], (gsize)(eq - env[i]));
        lsp_json_append_string(s, name);
        g_free(name);
        g_string_append_c(s, ':');
        lsp_json_append_string(s, eq + 1);
    }
    g_string_append_c(s, '}');
}

gchar* debug_launch_arguments(DebugAdapter adapter, const DebugLaunch* l) {
    GString* s = g_string_new("{");
    switch (adapter) {
    case DEBUG_ADAPTER_LLDB: g_string_append(s, "\"name\":\"Launch\",\"type\":\"lldb-dap\",\"request\":\"launch\","); break;
    case DEBUG_ADAPTER_DEBUGPY: g_string_append(s, "\"name\":\"Launch\",\"type\":\"python\",\"request\":\"launch\","); break;
    default: break;
    }
    if (adapter == DEBUG_ADAPTER_DEBUGPY && l->module != NULL && l->module[0] != '\0') {
        g_string_append(s, "\"module\":");
        lsp_json_append_string(s, l->module);
    } else {
        g_string_append(s, "\"program\":");
        lsp_json_append_string(s, l->program != NULL ? l->program : "");
    }
    g_string_append(s, ",\"args\":");
    append_strings(s, l->args);
    if (l->cwd != NULL) {
        g_string_append(s, ",\"cwd\":");
        lsp_json_append_string(s, l->cwd);
    }
    append_env(s, adapter, l->env);
    if (adapter == DEBUG_ADAPTER_DEBUGPY && l->python != NULL) {
        g_string_append(s, ",\"python\":");
        lsp_json_append_string(s, l->python);
    }
    const gchar* stop = l->stop_on_entry ? "true" : "false";
    switch (adapter) {
    case DEBUG_ADAPTER_GDB: g_string_append_printf(s, ",\"stopAtBeginningOfMainSubprogram\":%s", stop); break;
    case DEBUG_ADAPTER_DEBUGPY:
        g_string_append_printf(s, ",\"stopOnEntry\":%s,\"console\":\"internalConsole\",\"justMyCode\":%s,"
                                  "\"redirectOutput\":true",
                               stop, l->all_code ? "false" : "true");
        break;
    case DEBUG_ADAPTER_LLDB:
        /* ASLR kept: turning it off (personality()) is refused in containers;
         * lldb-dap 19 ignores disableASLR, the setting does it */
        g_string_append_printf(s, ",\"stopOnEntry\":%s,\"disableASLR\":false,"
                                  "\"initCommands\":[\"settings set target.disable-aslr false\"]",
                               stop);
        break;
    default: g_string_append_printf(s, ",\"stopOnEntry\":%s", stop); break;
    }
    g_string_append_c(s, '}');
    return g_string_free(s, FALSE);
}

/* A configured Python made a program's path: a virtual environment's folder
 * gives its Python, a bare name is looked for in PATH */
static gchar* configured_python(const gchar* chosen, const gchar* root, DebugFindFunc find) {
    gchar* text = g_strstrip(g_strdup(chosen));
    if (text[0] == '\0') {
        g_free(text);
        return NULL;
    }
    gchar* python = NULL;
    if (strchr(text, '/') == NULL && strchr(text, '\\') == NULL && text[0] != '~') {
        python = find(text);
    }
    if (python == NULL) python = debug_config_path(root, text);
    g_free(text);
    gchar* cfg = g_build_filename(python, "pyvenv.cfg", NULL);
    if (g_file_test(cfg, G_FILE_TEST_IS_REGULAR)) {
        gchar* venv_python = ipynb_python_venv_python(python);
        g_free(python);
        python = venv_python;
    }
    g_free(cfg);
    return python;
}

gchar* debug_launch_python(const gchar* chosen, const gchar* root, const gchar* dir, const gchar* choices,
                           DebugFindFunc find) {
    if (chosen != NULL && chosen[0] != '\0') {
        gchar* python = configured_python(chosen, root, find);
        if (python != NULL) return python;
    }
    gchar* python = choices != NULL && dir != NULL ? ipynb_python_chosen(choices, dir) : NULL;
    if (python != NULL && python[0] != '\0') {
        gchar* full = configured_python(python, NULL, find);
        g_free(python);
        return full;
    }
    g_free(python);
    gchar* venv = dir != NULL ? ipynb_python_find_venv(dir) : NULL;
    python = venv != NULL ? ipynb_python_venv_python(venv) : NULL;
    g_free(venv);
    return python;
}

DebugAdapter debug_launch_python_adapter(const gchar* python, DebugFindFunc find, gchar*** argv, gchar** name,
                                         gchar** debuggee) {
    *debuggee = NULL;
    gchar* venv = python != NULL ? ipynb_python_venv_of(python) : NULL;
    gboolean own = python != NULL && (venv == NULL || debug_launch_venv_has_debugpy(venv));
    g_free(venv);
    if (!own) {
        DebugAdapter a = debug_launch_adapter(DEBUG_KIND_PYTHON, find, argv, name);
        if (a != DEBUG_ADAPTER_NONE && python != NULL) *debuggee = g_strdup(python);
        return a;
    }
    *argv = debug_launch_debugpy_argv(python);
    if (name != NULL) *name = g_strdup("debugpy");
    return DEBUG_ADAPTER_DEBUGPY;
}

/* Whether path starts like a program (ELF, Mach-O, PE) */
static gboolean is_binary_program(const gchar* path) {
    FILE* f = g_fopen(path, "rb");
    if (f == NULL) return FALSE;
    guchar m[4] = { 0 };
    gsize n = fread(m, 1, sizeof m, f);
    fclose(f);
    if (n < 2) return FALSE;
    if (n == 4 && m[0] == 0x7f && m[1] == 'E' && m[2] == 'L' && m[3] == 'F') return TRUE;
    if (n == 4 && ((m[0] == 0xcf && m[1] == 0xfa && m[2] == 0xed && m[3] == 0xfe) ||
                   (m[0] == 0xce && m[1] == 0xfa && m[2] == 0xed && m[3] == 0xfe))) {
        return TRUE;
    }
    return m[0] == 'M' && m[1] == 'Z';
}

typedef struct {
    gchar* path;
    gint64 mtime;
} Candidate;

static gint newest_first(gconstpointer a, gconstpointer b) {
    const Candidate* x = a;
    const Candidate* y = b;
    if (x->mtime != y->mtime) return x->mtime > y->mtime ? -1 : 1;
    return g_strcmp0(x->path, y->path);
}

GPtrArray* debug_launch_programs(const gchar* root, guint max) {
    GPtrArray* out = g_ptr_array_new_with_free_func(g_free);
    if (root == NULL) return out;
    static const gchar* const DIRS[] = { "", "build", "target/debug", "bin", "out", "zig-out/bin", "Debug",
                                         "cmake-build-debug", NULL };
    GArray* found = g_array_new(FALSE, FALSE, sizeof(Candidate));
    for (gint d = 0; DIRS[d] != NULL; d++) {
        gchar* dir = DIRS[d][0] != '\0' ? g_build_filename(root, DIRS[d], NULL) : g_strdup(root);
        GDir* gd = g_dir_open(dir, 0, NULL);
        const gchar* name;
        while (gd != NULL && (name = g_dir_read_name(gd)) != NULL) {
            if (name[0] == '.') continue;
            gchar* full = g_build_filename(dir, name, NULL);
            GStatBuf st;
            if (g_stat(full, &st) == 0 && S_ISREG(st.st_mode) && (st.st_mode & 0111) != 0 &&
                g_str_has_suffix(name, ".so") == FALSE && is_binary_program(full)) {
                Candidate c = { full, (gint64)st.st_mtime };
                g_array_append_val(found, c);
            } else {
                g_free(full);
            }
        }
        if (gd != NULL) g_dir_close(gd);
        g_free(dir);
    }
    g_array_sort(found, newest_first);
    for (guint i = 0; i < found->len; i++) {
        Candidate* c = &g_array_index(found, Candidate, i);
        if (max == 0 || out->len < max) {
            g_ptr_array_add(out, c->path);
        } else {
            g_free(c->path);
        }
    }
    g_array_unref(found);
    return out;
}

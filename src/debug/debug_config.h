#ifndef DEBUG_CONFIG_H
#define DEBUG_CONFIG_H

/* How a project's program is debugged (docs/debugger.md): the program, its
 * arguments, folder and environment, the Python that runs it, set in the
 * Debug tab (Configuration) and kept in debug.ini of the configuration
 * folder, a group per project root:
 *   [/home/me/project]
 *   program=build/app
 *   args=-v "a b"
 *   cwd=
 *   env=LOG=debug
 *   python=
 *   module=
 *   stop-on-entry=false
 *   build-first=true
 *   just-my-code=true
 * Pure GLib (layer 1), unit-tested. */
#include <glib.h>

typedef struct {
    gchar* program;         /* compiled: the executable; Python: the script ("": the current file);
                             * relative to the root or absolute, as typed */
    gchar* args;            /* as a shell splits them */
    gchar* cwd;             /* the program's folder ("": the project folder) */
    gchar* env;             /* NAME=value pairs, as a shell splits them */
    gchar* python;          /* Python: the interpreter ("": found) */
    gchar* module;          /* Python: run as python -m module ("": the script) */
    gboolean stop_on_entry; /* stop at the program's start */
    gboolean build_first;   /* compiled: the project's task (F7) runs first */
    gboolean just_my_code;  /* Python: the libraries are not stepped into */
} DebugConfig;

DebugConfig* debug_config_new(void);
void debug_config_free(DebugConfig* config);

/* The configurations of the projects, read from file (missing: none) */
typedef struct DebugConfigStore DebugConfigStore;

DebugConfigStore* debug_config_store_new(const gchar* file);
void debug_config_store_free(DebugConfigStore* store);
/* The configuration of the project at root (made with the defaults when it
 * has none: it is saved once changed); owned by the store */
DebugConfig* debug_config_store_get(DebugConfigStore* store, const gchar* root);
/* Whether the project at root has a configuration saved or changed */
gboolean debug_config_store_has(DebugConfigStore* store, const gchar* root);
/* Write the file (the projects left with the defaults are not written) */
gboolean debug_config_store_save(DebugConfigStore* store, GError** error);

/* A path as typed (absolute, ~/..., or relative to root) made absolute;
 * NULL for an empty text. Caller frees. */
gchar* debug_config_path(const gchar* root, const gchar* text);

/* The arguments of a text as a shell splits them (empty: none); NULL with
 * error set when the quotes do not close. Free with g_strfreev(). */
gchar** debug_config_split_args(const gchar* text, GError** error);

/* The NAME=value pairs of a text (as above); NULL with error set when one
 * is not a pair or its name is not one of a variable. Free with g_strfreev(). */
gchar** debug_config_split_env(const gchar* text, GError** error);

/* envp (taken) with the pairs set over it. Free with g_strfreev(). */
gchar** debug_config_merge_env(gchar** envp, const gchar* const* pairs);

#endif /* DEBUG_CONFIG_H */

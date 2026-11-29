#ifndef DEBUG_LAUNCH_H
#define DEBUG_LAUNCH_H

/* What to start to debug a file (docs/debugger.md): the kind of program
 * (compiled, Python), the adapter found in PATH and the arguments of its
 * launch request. Pure GLib (layer 1; the PATH lookup and the folder
 * listing are passed in or done on demand), unit-tested. */
#include <glib.h>

typedef enum {
    DEBUG_KIND_NONE,
    DEBUG_KIND_NATIVE, /* a compiled program: C, C++, Rust, Zig, Go, Fortran... */
    DEBUG_KIND_PYTHON  /* the Python file itself */
} DebugKind;

typedef enum {
    DEBUG_ADAPTER_NONE,
    DEBUG_ADAPTER_LLDB,    /* lldb-dap, lldb-vscode */
    DEBUG_ADAPTER_GDB,     /* gdb -i dap (GDB 14+) */
    DEBUG_ADAPTER_DEBUGPY  /* python3 -m debugpy.adapter */
} DebugAdapter;

/* The kind of program a source file is part of, from its name */
DebugKind debug_launch_kind(const gchar* path);

/* A program's path in PATH, or NULL (g_find_program_in_path() in the
 * application; caller frees) */
typedef gchar* (*DebugFindFunc)(const gchar* program);

/* The adapter for kind and its command line (NULL-terminated; *argv NULL
 * when none is installed); *name its name for messages ("lldb-dap"). For
 * compiled programs: lldb-dap, lldb-vscode, their versioned names
 * (lldb-dap-19: Debian, Ubuntu), else gdb. */
DebugAdapter debug_launch_adapter(DebugKind kind, DebugFindFunc find, gchar*** argv, gchar** name);

/* The command line of debugpy's adapter run by python */
gchar** debug_launch_debugpy_argv(const gchar* python);

/* Whether the virtual environment venv has debugpy installed (its
 * site-packages read: nothing is run) */
gboolean debug_launch_venv_has_debugpy(const gchar* venv);

/* What the launch request asks for */
typedef struct {
    const gchar* program;        /* the executable or the script (not sent with module) */
    const gchar* module;         /* debugpy: python -m module (NULL: program) */
    const gchar* const* args;    /* its arguments (NULL: none) */
    const gchar* cwd;            /* its folder (NULL: the adapter's) */
    const gchar* const* env;     /* NAME=value pairs set for it (NULL: none); GDB replaces the
                                  * whole environment with them (give it the merged one) */
    const gchar* python;         /* debugpy: the Python that runs the program (NULL: the adapter's) */
    gboolean stop_on_entry;
    gboolean all_code;           /* debugpy: step into the libraries too (justMyCode off) */
} DebugLaunch;

/* The arguments of the launch request (a JSON object) */
gchar* debug_launch_arguments(DebugAdapter adapter, const DebugLaunch* launch);

/* The Python for a Python program of the project at root, in folder dir:
 * chosen (as configured: a path, ~/..., relative to root, a virtual
 * environment's folder, or a name in PATH), else the one chosen for dir in
 * the notebooks' choices file (jupyter.ini; NULL: none), else the one of
 * the virtual environment of dir (.venv, venv, env up to the repository's
 * top); NULL: python3 of the PATH. Caller frees. */
gchar* debug_launch_python(const gchar* chosen, const gchar* root, const gchar* dir, const gchar* choices,
                           DebugFindFunc find);

/* debugpy's adapter for a program run by python (NULL: python3 of the
 * PATH): python itself, unless it is the Python of a virtual environment
 * without debugpy: then python3 of the PATH runs the adapter and
 * *debuggee is python (the launch's python); else *debuggee is NULL. */
DebugAdapter debug_launch_python_adapter(const gchar* python, DebugFindFunc find, gchar*** argv, gchar** name,
                                         gchar** debuggee);

/* The executables a compiled project may build, for the program asked
 * (regular files with the execute bit, not scripts: ELF, Mach-O or PE
 * magic), newest first: in root, build/, target/debug/, bin/, out/,
 * zig-out/bin/ (not recursive); at most max. Caller unrefs. */
GPtrArray* debug_launch_programs(const gchar* root, guint max);

#endif /* DEBUG_LAUNCH_H */

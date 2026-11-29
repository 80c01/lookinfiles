#ifndef CODE_DIAG_H
#define CODE_DIAG_H

/* The diagnostics of the files: those a language server (code_intel) or
 * the built-in checker (code_lint) publishes for an open file, and those of
 * the last build or test task, with byte columns. Underlined in the open
 * tabs (text tags with palette roles), counted, listed (Problems tab) and
 * stepped through. Each change emits APP_EVENT_STATUS_CHANGED and
 * APP_EVENT_DIAGNOSTICS_CHANGED. */
#include "core/app_types.h"
#include "code/lsp_protocol.h"

/* One diagnostic entry in a snapshot of all known diagnostics */
typedef struct {
    gchar* path;
    LspDiagnostic diag;
} CodeDiagEntry;

void code_diag_entry_free(CodeDiagEntry* entry);

/* The diagnostics of path (canonical) published by its server or checker,
 * replacing the previous ones (diags: GPtrArray of LspDiagnostic, taken),
 * underlined in buffer (NULL: the open tab of path) */
void code_diag_store(AppData* app, const gchar* path, GtkTextBuffer* buffer, GPtrArray* diags);
/* Drop the server's diagnostics of path (closed) */
void code_diag_forget(AppData* app, const gchar* path);
/* Whether path has any diagnostic (server or task) */
gboolean code_diag_known(AppData* app, const gchar* path);
/* Underline the diagnostics of path in buf again */
void code_diag_apply_buffer(AppData* app, GtkTextBuffer* buf, const gchar* path);

/* The diagnostics of path (canonical): the server's (or the built-in
 * checker's) and the last task's, except a task's on a line where the
 * server reports one of the same severity. A new array of borrowed
 * diagnostics (valid until the next change), NULL when there is none. */
GPtrArray* code_diag_file(AppData* app, const gchar* path);

/* Diagnostics at the position (line, byte index) of tab as Markdown, or
 * NULL when there is none */
gchar* code_diag_at(AppData* app, EditorTab* tab, gint line, gint index);
/* Most severe diagnostic covering 0-based line of tab as a single plain line
 * (for the editor status bar / echo area), or NULL when the line has none.
 * Caller frees. */
gchar* code_diag_line(AppData* app, EditorTab* tab, gint line, LspSeverity* out_severity);
/* Snapshot of all diagnostics across all files, sorted by path/line/col
 * (GPtrArray* of CodeDiagEntry*, caller unrefs) */
GPtrArray* code_diag_all(AppData* app);
/* Next (forward) or previous diagnostic in tab, wrapping around. Returns FALSE
 * when tab has no diagnostics. *out_diag (optional) is a copy; caller frees
 * with lsp_diagnostic_free(). */
gboolean code_diag_step(AppData* app, EditorTab* tab, gint line, gint index, gboolean forward,
                        gint* out_line, gint* out_index, LspDiagnostic** out_diag);
/* The errors and warnings of tab's file */
void code_diag_count(AppData* app, EditorTab* tab, guint* errors, guint* warnings);

/* The messages of the last build or test task (CodeDiagEntry*: absolute
 * path, 0-based line and character column, severity, message, source),
 * replacing the previous task's (NULL or empty: none). They are underlined
 * and counted like a server's, listed in the Problems tab and stepped
 * through, except where the server reports the same thing on the line. */
void code_diag_set_task(AppData* app, const GPtrArray* entries);

/* Free everything (application exit) */
void code_diag_shutdown(AppData* app);

#endif /* CODE_DIAG_H */

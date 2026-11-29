#ifndef CODE_EDITS_H
#define CODE_EDITS_H

/* The workspace edits of language servers (rename, code actions,
 * workspace/applyEdit) and the text edits of formatting: an open tab's
 * buffer is changed (one undo step), a file not open is rewritten on a
 * worker thread (vfs: remote files too). */
#include "core/app_types.h"
#include "code/lsp_protocol.h"

/* Applied: how many edits, in how many files, and the files that could not
 * be read or written */
typedef void (*CodeEditsDoneFunc)(AppData* app, guint edits, guint files, guint failed, gpointer data);

/* The text of line in buf (no newline; "" out of range). Caller frees. */
gchar* code_edits_line(GtkTextBuffer* buf, gint line);

/* Apply edits (LspTextEdit*, server columns; utf8: the server counts bytes)
 * to buf as one user action, the last first; how many were applied */
guint code_edits_apply_buffer(GtkTextBuffer* buf, const GPtrArray* edits, gboolean utf8);

/* Apply edit: its open files at once, the others on a worker; done (may be
 * NULL) is called once all are, at once when every file is open */
void code_edits_apply(AppData* app, const LspWorkspaceEdit* edit, gboolean utf8, CodeEditsDoneFunc done,
                      gpointer data);

#endif /* CODE_EDITS_H */

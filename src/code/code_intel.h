#ifndef CODE_INTEL_H
#define CODE_INTEL_H

/* Language servers for code navigation (docs/code-nav.md): one
 * LspClient per project and server command, started on the first request
 * from a tab of its language (lsp_config), fed the text of the open tabs
 * before each request (full text), and closed documents dropped. Results
 * come back with byte columns, on the UI thread, only while the tab of the
 * request is still open.
 *
 * Every function returning gboolean returns FALSE when no server serves
 * the tab (not installed, failed, or the capability is missing): the
 * caller then uses the built-in index. Once TRUE, the callback is always
 * called, with NULL results when the server did not answer. */
#include "core/app_types.h"
#include "code/lsp_actions.h"
#include "code/lsp_protocol.h"

/* A location with a byte column (LspLocation, column converted) */
typedef void (*CodeIntelLocationsFunc)(AppData* app, EditorTab* tab, GPtrArray* locations, gpointer data);
typedef void (*CodeIntelTextFunc)(AppData* app, EditorTab* tab, const gchar* markdown, gpointer data);
typedef void (*CodeIntelSignatureFunc)(AppData* app, EditorTab* tab, const LspSignature* sig, gpointer data);
/* LspSymbol with byte columns */
typedef void (*CodeIntelSymbolsFunc)(AppData* app, EditorTab* tab, GPtrArray* symbols, gpointer data);
typedef void (*CodeIntelCompletionFunc)(AppData* app, EditorTab* tab, const LspCompletionList* list, gpointer data);
typedef void (*CodeIntelPrepareRenameFunc)(AppData* app, EditorTab* tab, gboolean ok, const gchar* placeholder,
                                           gint start_line, gint start_col, gint end_line, gint end_col, gpointer data);
typedef void (*CodeIntelWorkspaceEditFunc)(AppData* app, EditorTab* tab, LspWorkspaceEdit* edit, gpointer data);
/* Formatting: answered (FALSE: failed), the edits (LspTextEdit*, server
 * columns; NULL or empty: nothing to change) */
typedef void (*CodeIntelEditsFunc)(AppData* app, EditorTab* tab, gboolean answered, const GPtrArray* edits,
                                   gboolean utf8, gpointer data);
/* Code actions (LspCodeAction*, NULL: none) */
typedef void (*CodeIntelActionsFunc)(AppData* app, EditorTab* tab, GPtrArray* actions, gboolean utf8,
                                     gpointer data);
/* A code action resolved (NULL: failed) */
typedef void (*CodeIntelActionFunc)(AppData* app, EditorTab* tab, const LspCodeAction* action, gboolean utf8,
                                    gpointer data);

typedef enum {
    CODE_INTEL_FORMAT,       /* textDocument/formatting */
    CODE_INTEL_FORMAT_RANGE, /* textDocument/rangeFormatting */
    CODE_INTEL_CODE_ACTIONS  /* textDocument/codeAction */
} CodeIntelFeature;


/* Definition / declaration / references of the position (line, byte
 * index) in tab */
gboolean code_intel_definition(AppData* app, EditorTab* tab, gint line, gint index, gboolean declaration,
                               CodeIntelLocationsFunc func, gpointer data);
gboolean code_intel_references(AppData* app, EditorTab* tab, gint line, gint index, CodeIntelLocationsFunc func,
                               gpointer data);
gboolean code_intel_hover(AppData* app, EditorTab* tab, gint line, gint index, CodeIntelTextFunc func,
                          gpointer data);
gboolean code_intel_signature(AppData* app, EditorTab* tab, gint line, gint index, CodeIntelSignatureFunc func,
                              gpointer data);
gboolean code_intel_document_symbols(AppData* app, EditorTab* tab, CodeIntelSymbolsFunc func, gpointer data);
/* Workspace symbols / completion: return > 0 request id (cancelable with
 * code_intel_cancel()), or 0 when no server supports the capability */
gint64 code_intel_workspace_symbols(AppData* app, EditorTab* tab, const gchar* query, CodeIntelSymbolsFunc func,
                                    gpointer data);
gint64 code_intel_completion(AppData* app, EditorTab* tab, gint line, gint index, const gchar* trigger_char,
                             CodeIntelCompletionFunc func, gpointer data);
void code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id);

/* Rename support */
gboolean code_intel_supports_rename(AppData* app, EditorTab* tab);
gboolean code_intel_utf8_positions(AppData* app, EditorTab* tab);
gboolean code_intel_prepare_rename(AppData* app, EditorTab* tab, gint line, gint index,
                                   CodeIntelPrepareRenameFunc func, gpointer data);
gboolean code_intel_rename(AppData* app, EditorTab* tab, gint line, gint index, const gchar* new_name,
                           CodeIntelWorkspaceEditFunc func, gpointer data);

/* Follow a new editor tab: its server starts and gets the text (so its
 * diagnostics come), edits are sent after a short pause, and diagnostics
 * are underlined (errors red, warnings yellow, others blue) */
void code_intel_attach(AppData* app, EditorTab* tab);
/* Stop following a closed editor tab: if no other view of its file remains
 * open, close the LSP document and drop its diagnostics. */
void code_intel_detach(AppData* app, EditorTab* tab);


/* --- Any request (docs/code-nav.md, "Adding a request") --- */

/* Which server may take a request: one started for it if needed (START),
 * one already running, even still starting (RUNNING), or only a ready one
 * (READY: for a key, whose answer much later would surprise) */
typedef enum {
    CODE_INTEL_START,
    CODE_INTEL_RUNNING,
    CODE_INTEL_READY
} CodeIntelWhen;

/* The params of a request (JSON object, caller frees; NULL: do not send)
 * for path (canonical), with columns in the server's unit (utf8: bytes,
 * else UTF-16; code_intel_server_column()) */
typedef gchar* (*CodeIntelParamsFunc)(AppData* app, EditorTab* tab, const gchar* path, gboolean utf8,
                                      gpointer data);
/* The answer: the raw result (NULL when the server failed or did not
 * answer; a JSON null when it has nothing), with columns in the server's
 * unit (code_intel_byte_index()). Not called once tab is closed. */
typedef void (*CodeIntelResultFunc)(AppData* app, EditorTab* tab, const JsonValue* result, gboolean utf8,
                                    gpointer data);

/* Whether a server of tab, as when asks, gives provider (a top-level
 * capability such as "foldingRangeProvider"; NULL: any server). TRUE while
 * the server starts (its capabilities are not known yet). Starts a server
 * only with CODE_INTEL_START. */
gboolean code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider);
/* Send method to the server of tab, after the text of the open tabs:
 * params builds its parameters, func gets the answer, destroy (may be
 * NULL) frees data afterwards, also when nothing is sent. Returns the
 * request id (cancel with code_intel_cancel()), 0 when no server takes it. */
gint64 code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                          const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func, gpointer data,
                          GDestroyNotify destroy);
/* A byte index of line in path (its open tab, else the file) as a server
 * column, and back */
gint code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8);
gint code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8);

/* Whether a ready server of tab provides feature (starts nothing) */
gboolean code_intel_supports(AppData* app, EditorTab* tab, CodeIntelFeature feature);
/* Format tab's document (start_line < 0) or the range between two
 * positions (line, byte index) with the editor's indentation; FALSE when no
 * ready server formats it */
gboolean code_intel_format(AppData* app, EditorTab* tab, gint start_line, gint start_index, gint end_line,
                           gint end_index, gint tab_size, gboolean insert_spaces, CodeIntelEditsFunc func,
                           gpointer data);
/* The code actions of a range (positions with byte indexes), with the
 * diagnostics it touches */
gboolean code_intel_code_actions(AppData* app, EditorTab* tab, gint start_line, gint start_index, gint end_line,
                                 gint end_index, CodeIntelActionsFunc func, gpointer data);
/* codeAction/resolve of an action that has no edit yet; FALSE when the
 * server does not resolve */
gboolean code_intel_resolve_action(AppData* app, EditorTab* tab, const LspCodeAction* action,
                                   CodeIntelActionFunc func, gpointer data);
/* workspace/executeCommand (the server may then send workspace/applyEdit,
 * applied to the tabs and files: code_edits); FALSE when no server runs it */
gboolean code_intel_execute_command(AppData* app, EditorTab* tab, const gchar* command, const gchar* arguments);

/* Characters that trigger signature help in tab ("(," by default) */
const gchar* code_intel_signature_triggers(AppData* app, EditorTab* tab);
/* Characters that trigger completion in tab, or NULL when none */
const gchar* code_intel_completion_triggers(AppData* app, EditorTab* tab);

/* Name of the server serving tab ("clangd"), "clangd (starting)", or NULL
 * when none; starts nothing */
gchar* code_intel_server_label(AppData* app, EditorTab* tab);

/* Name of the server serving tab ("clangd" or "clangd (starting)") with,
 * once it is ready, the errors and warnings it reports for tab; NULL (and
 * no diagnostics) when none; starts nothing */
gchar* code_intel_server_status(AppData* app, EditorTab* tab, guint* errors, guint* warnings);

/* Stop every server (application exit) */
void code_intel_shutdown(AppData* app);

#endif /* CODE_INTEL_H */

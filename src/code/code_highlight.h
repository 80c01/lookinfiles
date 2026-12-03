#ifndef CODE_HIGHLIGHT_H
#define CODE_HIGHLIGHT_H

/* The other occurrences of the identifier at the cursor, highlighted in
 * its file (docs/code-nav.md, "Occurrences"): those of the symbol as the
 * language server sees it (textDocument/documentHighlight) when a ready
 * server gives them, else the same whole word. 250 ms after the cursor
 * stops; edits clear them. */
#include "core/app_types.h"

/* Highlight in the view of tab (called by code_help_attach) */
void code_highlight_attach(AppData* app, EditorTab* tab);
/* The view of tab goes away: no handler runs afterwards */
void code_highlight_detach(EditorTab* tab);

#endif /* CODE_HIGHLIGHT_H */

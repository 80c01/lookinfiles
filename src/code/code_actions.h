#ifndef CODE_ACTIONS_H
#define CODE_ACTIONS_H

/* Formatting and code actions of a language server (docs/code-nav.md),
 * the same in the three editor modes: format the document or the
 * selection (textDocument/formatting, rangeFormatting), and the code
 * actions at the cursor or the selection (quick fixes, refactorings) in a
 * popover at the cursor (preferred first; Enter or 1-9 applies one, Esc
 * closes). An action's edit is applied to the tabs and files (code_edits),
 * resolved first when the server sends it later, then its command run. */
#include "core/app_types.h"
#include "code/code_nav.h"

/* Format the selection of tab when there is one (and the server formats
 * ranges), else the whole document */
void code_actions_format(AppData* app, EditorTab* tab, gboolean whole, CodeNavMessageFunc message);

/* The code actions at the cursor (or the selection) of tab */
void code_actions_show(AppData* app, EditorTab* tab, CodeNavMessageFunc message);

/* The indentation of tab's text: tabs when a line of its start is indented
 * with a tab, else spaces (*size: 4, or 8 with tabs) */
gboolean code_actions_indent_spaces(GtkTextBuffer* buffer, gint* size);

#endif /* CODE_ACTIONS_H */

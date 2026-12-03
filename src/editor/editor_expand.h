#ifndef EDITOR_EXPAND_H
#define EDITOR_EXPAND_H

/* Expand / shrink the selection of an editor tab (docs/code-nav.md,
 * "Expanding the selection"): to the next syntax node around it, as a ready
 * language server gives them (textDocument/selectionRange), else word,
 * string, brackets, line, whole text (selection_ranges). Shrinking goes back
 * through the selections expanded from; an edit or another selection starts
 * afresh. Notepad Shift+Alt+Right / Left, Emacs C-= / C--, Vim an / in. */
#include "core/app_types.h"

/* Grow (FALSE: shrink) the selection of tab count times; FALSE when there is
 * nothing to grow to or to shrink back to */
gboolean editor_expand_run(EditorTab* tab, gboolean grow, gint count);

#endif /* EDITOR_EXPAND_H */

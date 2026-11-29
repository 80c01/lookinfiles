#ifndef EDITOR_LINES_H
#define EDITOR_LINES_H

/* Whole-line edits of an editor tab, as VS Code does them (Notepad mode):
 * the lines of the selection (its last line left out when the selection
 * ends at its start), else the cursor's line. Each is one undo step; the
 * cursor and the selection follow the lines. */
#include "core/app_types.h"

/* Comment the lines, or uncomment them when all are commented
 * (line_comment); FALSE when the file's comments are not known */
gboolean editor_lines_toggle_comment(EditorTab* tab);

/* Move the lines one line up (dir < 0) or down; FALSE at the top / bottom */
gboolean editor_lines_move(EditorTab* tab, gint dir);

/* Copy the lines above (dir < 0: the cursor stays on the upper copy) or
 * below them (the cursor goes to the lower copy) */
void editor_lines_duplicate(EditorTab* tab, gint dir);

/* Delete the lines; the cursor stays in its column on the next line */
void editor_lines_delete(EditorTab* tab);

#endif /* EDITOR_LINES_H */

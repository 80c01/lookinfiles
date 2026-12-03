#ifndef EDITOR_FOLD_H
#define EDITOR_FOLD_H

/* Folding of the editor tabs (docs/code-nav.md, "Folding"): the ranges come
 * from the language server (textDocument/foldingRange) when it gives them,
 * else from fold_ranges (braces, indentation, Markdown, LaTeX), read again
 * 600 ms after the last edit. A folded range keeps its first line shown and
 * hides the others with an invisible tag of the buffer, so the views of a
 * split file share their folds. Arrows in the gutter show and toggle them.
 * The cursor never stays hidden: a line-by-line move steps over a fold, a
 * jump into one (search, definition, diagnostic) opens it, and so does an
 * edit of its hidden lines. Org-mode tabs keep their own folding. */
#include "core/app_types.h"

typedef enum {
    EDITOR_FOLD_TOGGLE,            /* za, Ctrl+K Ctrl+L, C-c @ C-c */
    EDITOR_FOLD_CLOSE,             /* zc, Ctrl+Shift+[, C-c @ C-h */
    EDITOR_FOLD_OPEN,              /* zo, Ctrl+Shift+], C-c @ C-s */
    EDITOR_FOLD_TOGGLE_ALL_LEVELS, /* zA */
    EDITOR_FOLD_CLOSE_ALL_LEVELS,  /* zC, Ctrl+K Ctrl+[ */
    EDITOR_FOLD_OPEN_ALL_LEVELS,   /* zO, Ctrl+K Ctrl+] */
    EDITOR_FOLD_CLOSE_EVERYTHING,  /* zM, Ctrl+K Ctrl+0, C-c @ C-M-h */
    EDITOR_FOLD_OPEN_EVERYTHING,   /* zR, Ctrl+K Ctrl+J, C-c @ C-M-s */
    EDITOR_FOLD_NEXT,              /* zj: the start of the next fold */
    EDITOR_FOLD_PREVIOUS           /* zk: the end of the previous fold */
} EditorFoldAction;

/* Fold the view of tab (its buffer's folds are made with the first view) */
void editor_fold_attach(AppData* app, EditorTab* tab);
/* The view of tab goes away */
void editor_fold_release(EditorTab* tab);

/* Run action at the cursor of tab; FALSE when there is no fold to act on */
gboolean editor_fold_run(EditorTab* tab, EditorFoldAction action);

/* C-c @ typed in a tab whose C-c prefix is another module's (LaTeX): the
 * next key is a fold command */
void editor_fold_emacs_prefix(EditorTab* tab);

#endif /* EDITOR_FOLD_H */

#ifndef DIFF_GUTTER_H
#define DIFF_GUTTER_H

#include <gtk/gtk.h>

/* Width in pixels of the change bar column on the left of a text view */
#define DIFF_GUTTER_WIDTH 4

/* Add a gutter column with change bars (git changes since the last commit, as in VS Code:
 * green = added, blue = modified, red triangle = deleted) to the left of
 * text_view. live: the buffer is edited and the marks follow the edits;
 * otherwise (preview) any change of the buffer clears the marks until the
 * next diff_gutter_set_file(). */
void diff_gutter_attach(GtkWidget* text_view, gboolean live);

/* Compare the buffer of text_view with the HEAD version of path (read in a
 * worker thread). NULL clears the marks. No effect if not attached. */
void diff_gutter_set_file(GtkWidget* text_view, const gchar* path);

/* Show line numbers before the change bars: buffer line first_line is
 * numbered 1 and the lines above it get no number (e.g. a header); -1 hides
 * them. In a preview (not live) any change of the buffer hides them again,
 * so set them after the text. The cursor line is highlighted when live. */
void diff_gutter_set_line_numbers(GtkWidget* text_view, gint first_line);

/* TRUE when text_view shows line numbers */
gboolean diff_gutter_get_line_numbers(GtkWidget* text_view);

/* Change marks of text_view (one LineDiffMark set per buffer line), NULL when
 * none; *n_lines receives their number. Owned by the gutter. */
const guint8* diff_gutter_get_marks(GtkWidget* text_view, guint* n_lines);

/* Also redraw widget (e.g. the minimap of text_view) when the marks change */
void diff_gutter_add_companion(GtkWidget* text_view, GtkWidget* widget);

/* Read the HEAD version again for every text view showing a file (after a
 * commit, checkout...) */
void diff_gutter_refresh_all(void);

/* Line marks of a debugger, in a column of their own at the left of the
 * live gutters (editor tabs): a breakpoint (a dot; hollow when the debugger
 * has not verified it) and the line where the program is stopped (an
 * arrow). One function answers for every gutter. */
enum {
    DIFF_GUTTER_MARK_BREAKPOINT = 1 << 0,
    DIFF_GUTTER_MARK_UNVERIFIED = 1 << 1, /* with BREAKPOINT */
    DIFF_GUTTER_MARK_CURRENT = 1 << 2
};
/* The marks (DIFF_GUTTER_MARK_*) of 0-based line of view */
typedef guint (*DiffGutterMarkFunc)(GtkTextView* view, gint line, gpointer data);
/* A click in the mark column on line */
typedef void (*DiffGutterClickFunc)(GtkTextView* view, gint line, gpointer data);
/* Set the functions (NULL: no mark column); every live gutter is redrawn */
void diff_gutter_set_mark_funcs(DiffGutterMarkFunc marks, DiffGutterClickFunc click, gpointer data);
/* Fold arrows of an editor view, in a column between the line numbers and
 * the change bars: an open fold points down, a closed one right. Set per
 * view (NULL fold: no column). */
enum {
    DIFF_GUTTER_FOLD_NONE = 0,
    DIFF_GUTTER_FOLD_OPEN,
    DIFF_GUTTER_FOLD_CLOSED
};
/* The fold state (DIFF_GUTTER_FOLD_*) of 0-based line of view */
typedef guint (*DiffGutterFoldFunc)(GtkTextView* view, gint line, gpointer data);
void diff_gutter_set_fold_funcs(GtkWidget* text_view, DiffGutterFoldFunc fold, DiffGutterClickFunc click,
                                gpointer data);

/* Redraw the marks of every gutter */
void diff_gutter_queue_draw_all(void);

#endif /* DIFF_GUTTER_H */

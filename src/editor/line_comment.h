#ifndef LINE_COMMENT_H
#define LINE_COMMENT_H

/* Comments of source files for the editor's comment toggle (Notepad
 * Ctrl+/): the comment syntax of a file name, and lines commented or
 * uncommented. Pure GLib (layer 1), unit-tested. */
#include <glib.h>

typedef struct {
    const gchar* line;  /* the line comment ("//", "#", "--", ";", "%"), or NULL */
    const gchar* open;  /* else a block comment around each line: "<!--", or slash star in CSS */
    const gchar* close; /* its end: "-->", or star slash */
} LineCommentSyntax;

/* The comments of name (a file name or path: its extension, or a known
 * name such as Makefile); FALSE when the file has none known */
gboolean line_comment_syntax(const gchar* name, LineCommentSyntax* out);

/* Toggle the comments of text (whole lines, '\n'-separated): when every
 * line that is not blank is commented already, the markers go (with one
 * space after the line marker, or inside a block); else every line that is
 * not blank is commented, the marker at the smallest indentation of them
 * and a space after it (a block around the rest of the line). Blank lines
 * are left alone. Caller frees. */
gchar* line_comment_toggle(const gchar* text, const LineCommentSyntax* syntax);

#endif /* LINE_COMMENT_H */

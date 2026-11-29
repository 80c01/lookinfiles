#ifndef HTML_GRID_H
#define HTML_GRID_H

#include <glib.h>

/* HTML split for showing, as the text/html outputs of Jupyter notebooks
 * need (pandas DataFrames, Styler, IPython.display.HTML): its tables as
 * grids of cells (rowspan and colspan placed, as a MultiIndex gives them),
 * the HTML around them as it is. Pure GLib, unit-tested. */

typedef struct {
    gchar* text;      /* plain text: tags removed, entities decoded, spaces folded */
    guint row, col;   /* where it starts in the grid */
    guint rows, cols; /* its rowspan and colspan (1 or more) */
    gboolean header;  /* a th cell (a column name, or an index value) */
} HtmlGridCell;

typedef struct {
    GPtrArray* cells;     /* HtmlGridCell*, row by row */
    guint n_rows, n_cols; /* of the grid */
    guint n_head;         /* the first rows are its head (thead) */
    guint more_rows;      /* body rows left out (over max_rows) */
    gchar* caption;       /* or NULL */
} HtmlGrid;

typedef struct {
    gchar* html;           /* HTML between the tables (something to show in it), or NULL */
    HtmlGrid* table; /* or a table */
} HtmlGridPart;

/* The parts of html in order: the top-level tables (at most max_rows body
 * rows each, 0: no limit) and the HTML between them that shows something
 * (not only styles, scripts, comments or white space). Free with
 * g_ptr_array_unref(). */
GPtrArray* html_grid_split(const gchar* html, guint max_rows);

/* TRUE when html shows as written: no script, iframe, canvas or object
 * (Plotly, Bokeh and widget outputs need a browser) */
gboolean html_grid_is_static(const gchar* html);

/* html as Markdown for the Markdown renderer: each table a pipe table (its
 * first row the header, the other head rows and th cells in bold, a span
 * written in its first place, at most max_rows body rows, 0: no limit, the
 * others counted under it), the HTML around as paragraphs, headings,
 * lists, bold, italic and code. Markdown characters of the text are
 * escaped. "" when nothing shows. Caller frees. */
gchar* html_grid_markdown(const gchar* html, guint max_rows);

#endif /* HTML_GRID_H */

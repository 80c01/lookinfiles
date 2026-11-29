#ifndef IPYNB_OUTPUT_H
#define IPYNB_OUTPUT_H

#include <gtk/gtk.h>

#include "jupyter/ipynb_doc.h"

/* The widget showing an output of a notebook's code cell
 * (ipynb_doc_cell_outputs()): text or an error, an image, a formula (drawn
 * with the Pango context of context), HTML (its tables as grids of cells,
 * as JupyterLab shows a DataFrame, the rest rendered as rich text) or
 * Markdown; pictures with a relative path are read next to doc_path (the
 * notebook, or NULL). Wide tables scroll sideways; the vertical wheel goes
 * on to the cells' scrolled window. */
GtkWidget* ipynb_output_new(const IpynbOutput* o, GtkWidget* context, const gchar* doc_path);

#endif /* IPYNB_OUTPUT_H */

#ifndef SELECTION_RANGES_H
#define SELECTION_RANGES_H

/* Expand / shrink selection without a language server (docs/code-nav.md,
 * "Expanding the selection"): the ranges around a place of a text, each
 * containing the one before. Pure GLib, unit-tested. */
#include <glib.h>

#include "code/code_symbol.h"

typedef struct {
    gsize start, end; /* byte offsets, end excluded */
} SelectionRange;

/* The ranges around byte offset at of text, smallest first, each strictly
 * containing the one before: the word, the inside and then the whole of
 * each enclosing string and bracket pair ((), [], {}), the line without its
 * indentation, the whole text. Strings end with their line. */
GArray* selection_ranges_compute(const gchar* text, gsize len, gsize at, CodeLang lang);

/* The first of ranges (smallest first) strictly containing [start, end),
 * or NULL */
const SelectionRange* selection_ranges_around(const GArray* ranges, gsize start, gsize end);

#endif /* SELECTION_RANGES_H */

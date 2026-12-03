#ifndef FOLD_RANGES_H
#define FOLD_RANGES_H

/* Folding ranges of a text without a language server (docs/code-nav.md,
 * "Folding"): braces and block comments (C family, JavaScript, Rust...),
 * indentation (Python, YAML, Makefile and every other text), Markdown
 * headings and fences, LaTeX sections and environments. A range keeps its
 * first line visible and hides the lines after it up to its last one, as
 * the LSP foldingRange with lineFoldingOnly. Pure GLib, unit-tested. */
#include <glib.h>

typedef enum {
    FOLD_KIND_REGION = 0, /* a block, a section, a #region */
    FOLD_KIND_COMMENT,
    FOLD_KIND_IMPORTS
} FoldKind;

typedef struct {
    gint start;    /* 0-based line shown when folded */
    gint end;      /* last line hidden (> start) */
    FoldKind kind;
} FoldRange;

typedef enum {
    FOLD_STYLE_INDENT = 0, /* any text */
    FOLD_STYLE_BRACES,     /* { } [ ], // and / * comments */
    FOLD_STYLE_BRACES_HASH, /* { } [ ], # comments (Perl, R, Tcl) */
    FOLD_STYLE_MARKDOWN,
    FOLD_STYLE_LATEX
} FoldStyle;

/* At most this many ranges are kept (the outermost first) */
#define FOLD_RANGES_MAX 5000

/* The style of a file name */
FoldStyle fold_style_for_name(const gchar* name);

/* The ranges of text (len bytes, -1: NUL-terminated), normalized
 * (fold_ranges_normalize()); FoldRange array */
GArray* fold_ranges_compute(const gchar* text, gssize len, FoldStyle style);

/* Sort by first line, drop the ranges hiding nothing, keep the longest of
 * those starting on the same line, clamp to n_lines (< 0: no clamp) and
 * cap at FOLD_RANGES_MAX */
void fold_ranges_normalize(GArray* ranges, gint n_lines);

/* Index of the innermost range holding line (its first line included), or -1 */
gint fold_ranges_innermost(const GArray* ranges, gint line);
/* Index of the range starting on line, or -1 */
gint fold_ranges_starting(const GArray* ranges, gint line);

#endif /* FOLD_RANGES_H */

/* Folding ranges without a language server (see fold_ranges.h) */
#include "code/fold_ranges.h"
#include "code/code_symbol.h"

#include <string.h>

FoldStyle fold_style_for_name(const gchar* name) {
    if (name == NULL) return FOLD_STYLE_INDENT;
    const gchar* base = strrchr(name, '/');
    base = base != NULL ? base + 1 : name;
    const gchar* dot = strrchr(base, '.');
    if (dot != NULL) {
        gchar* ext = g_ascii_strdown(dot + 1, -1);
        static const gchar* const MARKDOWN[] = {"md", "markdown", "mdown", "mkd", NULL};
        static const gchar* const BRACES[] = {"json", "jsonc", "json5", "css", "scss", "less", "glsl", "hlsl",
                                              "proto", "zig", "groovy", "gradle", NULL};
        gboolean md = g_strv_contains(MARKDOWN, ext);
        gboolean braces = g_strv_contains(BRACES, ext);
        g_free(ext);
        if (md) return FOLD_STYLE_MARKDOWN;
        if (braces) return FOLD_STYLE_BRACES;
    }
    switch (code_lang_from_name(name)) {
        case CODE_LANG_C:
        case CODE_LANG_CPP:
        case CODE_LANG_JAVA:
        case CODE_LANG_CSHARP:
        case CODE_LANG_JS:
        case CODE_LANG_GO:
        case CODE_LANG_RUST:
        case CODE_LANG_OBJC:
        case CODE_LANG_PHP:
        case CODE_LANG_KOTLIN:
        case CODE_LANG_SWIFT:
        case CODE_LANG_SCALA:
        case CODE_LANG_DART:
            return FOLD_STYLE_BRACES;
        case CODE_LANG_PERL:
        case CODE_LANG_R:
        case CODE_LANG_TCL:
            return FOLD_STYLE_BRACES_HASH;
        case CODE_LANG_LATEX:
            return FOLD_STYLE_LATEX;
        default:
            return FOLD_STYLE_INDENT;
    }
}

/* --- Lines --- */

typedef struct {
    const gchar* text;
    gsize len;
    GArray* starts; /* byte offset of each line */
} Lines;

static void lines_init(Lines* l, const gchar* text, gssize len) {
    l->text = text != NULL ? text : "";
    l->len = len < 0 ? strlen(l->text) : (gsize)len;
    l->starts = g_array_new(FALSE, FALSE, sizeof(gsize));
    gsize zero = 0;
    g_array_append_val(l->starts, zero);
    for (gsize i = 0; i < l->len; i++) {
        if (l->text[i] == '\n') {
            gsize next = i + 1;
            g_array_append_val(l->starts, next);
        }
    }
}

static gint lines_count(const Lines* l) {
    return (gint)l->starts->len;
}

/* The text of line (without its break) */
static const gchar* line_at(const Lines* l, gint line, gsize* out_len) {
    gsize s = g_array_index(l->starts, gsize, line);
    gsize e = line + 1 < lines_count(l) ? g_array_index(l->starts, gsize, line + 1) - 1 : l->len;
    if (e > s && l->text[e - 1] == '\r') e--;
    *out_len = e - s;
    return l->text + s;
}

/* Width of the leading blanks (a tab to the next multiple of 8), -1 for a
 * blank line */
static gint line_indent(const Lines* l, gint line) {
    gsize n = 0;
    const gchar* p = line_at(l, line, &n);
    gint w = 0;
    for (gsize i = 0; i < n; i++) {
        if (p[i] == ' ') w++;
        else if (p[i] == '\t') w = (w / 8 + 1) * 8;
        else if (p[i] == '\f') continue;
        else return w;
    }
    return -1;
}

/* The line without its leading blanks (NUL not guaranteed: *n bytes) */
static const gchar* line_trimmed(const Lines* l, gint line, gsize* n) {
    const gchar* p = line_at(l, line, n);
    while (*n > 0 && (*p == ' ' || *p == '\t')) {
        p++;
        (*n)--;
    }
    return p;
}

static gboolean starts_with(const gchar* p, gsize n, const gchar* word) {
    gsize w = strlen(word);
    return n >= w && memcmp(p, word, w) == 0;
}

static void add_range(GArray* out, gint start, gint end, FoldKind kind) {
    if (end <= start) return;
    FoldRange r = {start, end, kind};
    g_array_append_val(out, r);
}

/* The last non-blank line in (after, before), else after */
static gint last_filled(const Lines* l, gint after, gint before) {
    for (gint i = before - 1; i > after; i--) {
        if (line_indent(l, i) >= 0) return i;
    }
    return after;
}

/* --- Indentation --- */

static void indent_ranges(const Lines* l, GArray* out) {
    GArray* stack = g_array_new(FALSE, FALSE, sizeof(gint)); /* lines opening a block */
    gint n = lines_count(l);
    gint prev = -1; /* last non-blank line */
    for (gint i = 0; i <= n; i++) {
        gint d = i < n ? line_indent(l, i) : 0;
        if (i < n && d < 0) continue;
        while (stack->len > 0) {
            gint top = g_array_index(stack, gint, stack->len - 1);
            if (i < n && line_indent(l, top) < d) break;
            add_range(out, top, prev, FOLD_KIND_REGION);
            g_array_set_size(stack, stack->len - 1);
        }
        if (i < n) g_array_append_val(stack, i);
        prev = i;
    }
    g_array_unref(stack);
}

/* --- Braces --- */

typedef struct {
    gint line;
    gchar open;
} Open;

/* A comment marker of a region: "#region", "// #region", "#pragma region" */
static gint region_marker(const gchar* p, gsize n) {
    if (starts_with(p, n, "//")) {
        p += 2;
        n -= 2;
        while (n > 0 && *p == ' ') {
            p++;
            n--;
        }
    }
    if (starts_with(p, n, "#pragma ")) {
        p += 8;
        n -= 8;
        if (starts_with(p, n, "region")) return 1;
        if (starts_with(p, n, "endregion")) return -1;
        return 0;
    }
    if (starts_with(p, n, "#region")) return 1;
    if (starts_with(p, n, "#endregion")) return -1;
    return 0;
}

static gboolean is_import(const gchar* p, gsize n) {
    return starts_with(p, n, "#include") || starts_with(p, n, "#import") || starts_with(p, n, "import ") ||
           starts_with(p, n, "use ") || starts_with(p, n, "using ") || starts_with(p, n, "require ") ||
           starts_with(p, n, "require_once ");
}

/* Runs of at least two lines that all match: comments, imports */
static void line_runs(const Lines* l, GArray* out, gboolean hash) {
    gint n = lines_count(l);
    gint comment_from = -1, import_from = -1, last_import = -1;
    for (gint i = 0; i <= n; i++) {
        gsize len = 0;
        const gchar* p = i < n ? line_trimmed(l, i, &len) : "";
        gboolean marker = i < n && region_marker(p, len) != 0;
        gboolean comment = i < n && !marker && (hash ? starts_with(p, len, "#") : starts_with(p, len, "//"));
        if (comment && comment_from < 0) comment_from = i;
        if (!comment && comment_from >= 0) {
            add_range(out, comment_from, i - 1, FOLD_KIND_COMMENT);
            comment_from = -1;
        }
        if (hash) continue;
        gboolean import = i < n && is_import(p, len);
        if (import) {
            if (import_from < 0) import_from = i;
            last_import = i;
        } else if (import_from >= 0 && (i == n || len > 0)) {
            /* Blank lines between imports keep the run */
            add_range(out, import_from, last_import, FOLD_KIND_IMPORTS);
            import_from = -1;
        }
    }
}

static void brace_ranges(const Lines* l, GArray* out, gboolean hash) {
    GArray* stack = g_array_new(FALSE, FALSE, sizeof(Open));
    GArray* regions = g_array_new(FALSE, FALSE, sizeof(gint));
    const gchar* t = l->text;
    gint line = 0;
    gint comment_start = -1; /* line of an open block comment */
    gchar quote = 0;         /* open string */
    gboolean line_start = TRUE;
    for (gsize i = 0; i < l->len; i++) {
        gchar c = t[i];
        if (c == '\n') {
            line++;
            line_start = TRUE;
            if (quote != '`') quote = 0; /* strings end with their line (but templates) */
            continue;
        }
        if (comment_start >= 0) {
            if (c == '*' && i + 1 < l->len && t[i + 1] == '/') {
                add_range(out, comment_start, line, FOLD_KIND_COMMENT);
                comment_start = -1;
                i++;
            }
            continue;
        }
        if (quote != 0) {
            if (c == '\\') i++;
            else if (c == quote) quote = 0;
            continue;
        }
        if (line_start && c != ' ' && c != '\t') {
            line_start = FALSE;
            gsize n = 0;
            const gchar* p = line_trimmed(l, line, &n);
            gint marker = region_marker(p, n);
            if (marker > 0) {
                g_array_append_val(regions, line);
            } else if (marker < 0 && regions->len > 0) {
                add_range(out, g_array_index(regions, gint, regions->len - 1), line, FOLD_KIND_REGION);
                g_array_set_size(regions, regions->len - 1);
            }
            if (c == '#' && !hash) {
                /* A preprocessor line: its braces do not count */
                while (i + 1 < l->len && t[i + 1] != '\n') i++;
                continue;
            }
        }
        if (hash ? c == '#' : (c == '/' && i + 1 < l->len && t[i + 1] == '/')) {
            while (i + 1 < l->len && t[i + 1] != '\n') i++;
            continue;
        }
        if (!hash && c == '/' && i + 1 < l->len && t[i + 1] == '*') {
            comment_start = line;
            i++;
            continue;
        }
        if (c == '"' || c == '`') {
            quote = c;
            continue;
        }
        if (c == '\'') {
            /* A character literal ('a', '\n'), else a lifetime or an apostrophe */
            if (i + 2 < l->len && t[i + 1] == '\\') {
                quote = '\'';
                i++;
            } else if (i + 2 < l->len && t[i + 2] == '\'') {
                i += 2;
            } else if (hash) {
                quote = '\'';
            }
            continue;
        }
        if (c == '{' || c == '[' || c == '(') {
            Open o = {line, c};
            g_array_append_val(stack, o);
        } else if (c == '}' || c == ']' || c == ')') {
            gchar want = c == '}' ? '{' : c == ']' ? '[' : '(';
            /* Unbalanced: drop the opens the close skips */
            gint k = (gint)stack->len - 1;
            while (k >= 0 && g_array_index(stack, Open, k).open != want) k--;
            if (k < 0) continue;
            gint open_line = g_array_index(stack, Open, k).line;
            g_array_set_size(stack, (guint)k);
            /* The closing line stays shown when it starts with the close */
            gsize n = 0;
            const gchar* p = line_trimmed(l, line, &n);
            gint end = (n > 0 && p == t + i) ? line - 1 : line;
            add_range(out, open_line, end, FOLD_KIND_REGION);
        }
    }
    g_array_unref(stack);
    g_array_unref(regions);
    line_runs(l, out, hash);
}

/* --- Markdown --- */

static gint markdown_heading(const gchar* p, gsize n) {
    gint level = 0;
    while ((gsize)level < n && p[level] == '#') level++;
    if (level == 0 || level > 6) return 0;
    return (gsize)level == n || p[level] == ' ' || p[level] == '\t' ? level : 0;
}

static void close_sections(const Lines* l, GArray* out, GArray* open, gint level, gint before) {
    while (open->len > 0) {
        gint top = g_array_index(open, gint, open->len - 1);
        gsize n = 0;
        const gchar* p = line_at(l, top, &n);
        gint top_level = markdown_heading(p, n);
        if (top_level < level) break;
        add_range(out, top, last_filled(l, top, before), FOLD_KIND_REGION);
        g_array_set_size(open, open->len - 1);
    }
}

static void markdown_ranges(const Lines* l, GArray* out) {
    GArray* open = g_array_new(FALSE, FALSE, sizeof(gint));
    gint n = lines_count(l);
    gint fence = -1;
    gchar fence_char = 0;
    for (gint i = 0; i < n; i++) {
        gsize len = 0;
        const gchar* p = line_trimmed(l, i, &len);
        gboolean is_fence = len >= 3 && (p[0] == '`' || p[0] == '~') && p[1] == p[0] && p[2] == p[0];
        if (fence >= 0) {
            if (is_fence && p[0] == fence_char) {
                add_range(out, fence, i, FOLD_KIND_REGION);
                fence = -1;
            }
            continue;
        }
        if (is_fence) {
            fence = i;
            fence_char = p[0];
            continue;
        }
        gsize raw = 0;
        const gchar* line = line_at(l, i, &raw);
        gint level = markdown_heading(line, raw);
        if (level == 0) continue;
        close_sections(l, out, open, level, i);
        g_array_append_val(open, i);
    }
    close_sections(l, out, open, 0, n);
    g_array_unref(open);
}

/* --- LaTeX --- */

static gint latex_level(const gchar* p, gsize n) {
    static const gchar* const NAMES[] = {"\\part", "\\chapter", "\\section", "\\subsection", "\\subsubsection",
                                         "\\paragraph", "\\subparagraph"};
    for (gint k = G_N_ELEMENTS(NAMES) - 1; k >= 0; k--) {
        gsize w = strlen(NAMES[k]);
        if (n > w && memcmp(p, NAMES[k], w) == 0 && (p[w] == '{' || p[w] == '*' || p[w] == '[')) return k + 1;
    }
    return 0;
}

/* name of \begin{name} / \end{name} at p, else NULL (caller frees) */
static gchar* latex_env(const gchar* p, gsize n, const gchar* cmd) {
    gsize w = strlen(cmd);
    if (n <= w + 1 || memcmp(p, cmd, w) != 0 || p[w] != '{') return NULL;
    const gchar* close = memchr(p + w + 1, '}', n - w - 1);
    return close != NULL ? g_strndup(p + w + 1, (gsize)(close - p - w - 1)) : NULL;
}

typedef struct {
    gint line;
    gint level;
} Section;

static void latex_close(const Lines* l, GArray* out, GArray* sections, gint level, gint before) {
    while (sections->len > 0) {
        Section s = g_array_index(sections, Section, sections->len - 1);
        if (s.level < level) break;
        add_range(out, s.line, last_filled(l, s.line, before), FOLD_KIND_REGION);
        g_array_set_size(sections, sections->len - 1);
    }
}

static void latex_ranges(const Lines* l, GArray* out) {
    GArray* sections = g_array_new(FALSE, FALSE, sizeof(Section));
    GPtrArray* env_names = g_ptr_array_new_with_free_func(g_free);
    GArray* env_lines = g_array_new(FALSE, FALSE, sizeof(gint));
    gint n = lines_count(l);
    for (gint i = 0; i < n; i++) {
        gsize len = 0;
        const gchar* p = line_trimmed(l, i, &len);
        if (len == 0 || p[0] == '%') continue;
        gint level = latex_level(p, len);
        if (level > 0) {
            latex_close(l, out, sections, level, i);
            Section s = {i, level};
            g_array_append_val(sections, s);
            continue;
        }
        gchar* name = latex_env(p, len, "\\begin");
        if (name != NULL) {
            g_ptr_array_add(env_names, name);
            g_array_append_val(env_lines, i);
            continue;
        }
        name = latex_env(p, len, "\\end");
        if (name == NULL) continue;
        if (g_strcmp0(name, "document") == 0) latex_close(l, out, sections, 0, i);
        for (gint k = (gint)env_names->len - 1; k >= 0; k--) {
            if (g_strcmp0(g_ptr_array_index(env_names, k), name) != 0) continue;
            add_range(out, g_array_index(env_lines, gint, k), i - 1, FOLD_KIND_REGION);
            g_ptr_array_set_size(env_names, (guint)k);
            g_array_set_size(env_lines, (guint)k);
            break;
        }
        g_free(name);
    }
    latex_close(l, out, sections, 0, n);
    g_array_unref(sections);
    g_ptr_array_unref(env_names);
    g_array_unref(env_lines);
}

/* --- Results --- */

GArray* fold_ranges_compute(const gchar* text, gssize len, FoldStyle style) {
    GArray* out = g_array_new(FALSE, FALSE, sizeof(FoldRange));
    Lines l;
    lines_init(&l, text, len);
    switch (style) {
        case FOLD_STYLE_BRACES: brace_ranges(&l, out, FALSE); break;
        case FOLD_STYLE_BRACES_HASH: brace_ranges(&l, out, TRUE); break;
        case FOLD_STYLE_MARKDOWN: markdown_ranges(&l, out); break;
        case FOLD_STYLE_LATEX: latex_ranges(&l, out); break;
        case FOLD_STYLE_INDENT: indent_ranges(&l, out); break;
    }
    fold_ranges_normalize(out, lines_count(&l));
    g_array_unref(l.starts);
    return out;
}

static gint compare_ranges(gconstpointer a, gconstpointer b) {
    const FoldRange* x = a;
    const FoldRange* y = b;
    if (x->start != y->start) return x->start < y->start ? -1 : 1;
    if (x->end != y->end) return x->end > y->end ? -1 : 1;
    return 0;
}

void fold_ranges_normalize(GArray* ranges, gint n_lines) {
    if (ranges == NULL) return;
    for (guint i = 0; i < ranges->len; i++) {
        FoldRange* r = &g_array_index(ranges, FoldRange, i);
        if (n_lines >= 0 && r->end > n_lines - 1) r->end = n_lines - 1;
    }
    g_array_sort(ranges, compare_ranges);
    guint kept = 0;
    for (guint i = 0; i < ranges->len; i++) {
        FoldRange r = g_array_index(ranges, FoldRange, i);
        if (r.start < 0 || r.end <= r.start) continue;
        if (kept > 0 && g_array_index(ranges, FoldRange, kept - 1).start == r.start) continue;
        g_array_index(ranges, FoldRange, kept++) = r;
    }
    if (kept > FOLD_RANGES_MAX) kept = FOLD_RANGES_MAX;
    g_array_set_size(ranges, kept);
}

gint fold_ranges_innermost(const GArray* ranges, gint line) {
    gint best = -1;
    for (guint i = 0; ranges != NULL && i < ranges->len; i++) {
        const FoldRange* r = &g_array_index(ranges, FoldRange, i);
        if (r->start > line) break;
        if (line <= r->end) best = (gint)i;
    }
    return best;
}

gint fold_ranges_starting(const GArray* ranges, gint line) {
    if (ranges == NULL) return -1;
    gint lo = 0, hi = (gint)ranges->len - 1;
    while (lo <= hi) {
        gint mid = (lo + hi) / 2;
        gint s = g_array_index(ranges, FoldRange, mid).start;
        if (s == line) return mid;
        if (s < line) lo = mid + 1;
        else hi = mid - 1;
    }
    return -1;
}

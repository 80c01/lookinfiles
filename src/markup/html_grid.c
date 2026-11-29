/* HTML tables as grids (see html_grid.h). */
#include "markup/html_grid.h"
#include "markup/html_text.h"
#include "core/i18n.h"

#include <string.h>

#define MAX_SPAN 1000 /* a rowspan or colspan larger than this is taken as 1 */

/* The name of the tag at p ('<'), lower case, in name (size n), and whether
 * it is a closing tag; "" when p does not start a tag */
static void tag_name(const gchar* p, gchar* name, gsize n, gboolean* closing) {
    const gchar* s = p + 1;
    *closing = *s == '/';
    if (*closing) s++;
    gsize i = 0;
    while (g_ascii_isalnum(*s) && i + 1 < n) name[i++] = g_ascii_tolower(*s++);
    name[i] = '\0';
    /* A longer name is another tag ("<theadx>") */
    if (g_ascii_isalnum(*s)) name[0] = '\0';
}

/* Past the element at p whose content is not HTML (a comment, a style or a
 * script), or NULL when p is not one */
static const gchar* skip_raw(const gchar* p) {
    if (strncmp(p, "<!--", 4) == 0) {
        const gchar* end = strstr(p + 4, "-->");
        return end != NULL ? end + 3 : p + strlen(p);
    }
    gchar name[16];
    gboolean closing;
    tag_name(p, name, sizeof name, &closing);
    if (closing || (strcmp(name, "style") != 0 && strcmp(name, "script") != 0)) return NULL;
    gchar* close = g_strconcat("</", name, NULL);
    const gchar* end = html_text_find_case(p, close, NULL);
    g_free(close);
    if (end == NULL) return p + strlen(p);
    const gchar* gt = strchr(end, '>');
    return gt != NULL ? gt + 1 : end + strlen(end);
}

/* Whether the HTML from start to end shows something: text, or a picture */
static gboolean shows_something(const gchar* start, const gchar* end) {
    GString* kept = g_string_new(NULL);
    const gchar* p = start;
    while (p < end) {
        const gchar* past = *p == '<' ? skip_raw(p) : NULL;
        if (past != NULL) {
            p = MIN(past, end);
            continue;
        }
        g_string_append_c(kept, *p++);
    }
    gboolean shows = html_text_find_case(kept->str, "<img", NULL) != NULL ||
                     html_text_find_case(kept->str, "<svg", NULL) != NULL;
    if (!shows) {
        gchar* text = html_text_strip(kept->str);
        shows = text[0] != '\0';
        g_free(text);
    }
    g_string_free(kept, TRUE);
    return shows;
}

/* A span attribute of the tag from p to gt: 1 when absent or invalid */
static guint span_attr(const gchar* p, const gchar* gt, const gchar* attr) {
    gchar* tag = g_strndup(p, (gsize)(gt - p + 1));
    gchar* value = html_text_attr(tag, attr);
    g_free(tag);
    guint64 n = value != NULL ? g_ascii_strtoull(value, NULL, 10) : 1;
    g_free(value);
    return n >= 1 && n <= MAX_SPAN ? (guint)n : 1;
}

static void cell_free(gpointer data) {
    HtmlGridCell* c = data;
    g_free(c->text);
    g_free(c);
}

static void table_free(HtmlGrid* t) {
    if (t == NULL) return;
    g_ptr_array_unref(t->cells);
    g_free(t->caption);
    g_free(t);
}

static void part_free(gpointer data) {
    HtmlGridPart* part = data;
    g_free(part->html);
    table_free(part->table);
    g_free(part);
}

/* Reading a table */
typedef struct {
    HtmlGrid* table;
    guint max_rows;
    GPtrArray* row;      /* HtmlGridCell*: the cells of the row being read (owned until placed) */
    gboolean row_open;
    gboolean row_head;   /* the row is in thead */
    const gchar* cell;   /* where the content of the cell being read starts, or NULL */
    HtmlGridCell* pending;
    GArray* busy;        /* guint per column: the rows a rowspan above still takes */
    guint body_rows;
} TableReader;

static void end_cell(TableReader* r, const gchar* at) {
    if (r->pending == NULL) return;
    gchar* raw = g_strndup(r->cell, (gsize)(at - r->cell));
    r->pending->text = html_text_strip(raw);
    g_free(raw);
    if (!r->row_open) r->row_open = TRUE; /* a cell without its <tr> */
    g_ptr_array_add(r->row, r->pending);
    r->pending = NULL;
    r->cell = NULL;
}

/* Place the cells of the row read in the grid */
static void end_row(TableReader* r, const gchar* at) {
    end_cell(r, at);
    if (!r->row_open) return;
    r->row_open = FALSE;
    HtmlGrid* t = r->table;
    if (r->row->len == 0) return;
    /* Without a thead, a first row of th cells is the head */
    gboolean all_th = TRUE;
    for (guint i = 0; i < r->row->len; i++) {
        all_th = all_th && ((HtmlGridCell*)g_ptr_array_index(r->row, i))->header;
    }
    if (t->n_rows == 0 && all_th) r->row_head = TRUE;
    if (!r->row_head) {
        r->body_rows++;
        if (r->max_rows > 0 && r->body_rows > r->max_rows) {
            t->more_rows++;
            for (guint i = 0; i < r->row->len; i++) cell_free(g_ptr_array_index(r->row, i));
            g_ptr_array_set_size(r->row, 0);
            return;
        }
    }
    guint row = t->n_rows;
    guint col = 0;
    for (guint i = 0; i < r->row->len; i++) {
        HtmlGridCell* c = g_ptr_array_index(r->row, i);
        while (col < r->busy->len && g_array_index(r->busy, guint, col) > 0) col++;
        c->row = row;
        c->col = col;
        if (r->busy->len < col + c->cols) {
            guint old = r->busy->len;
            g_array_set_size(r->busy, col + c->cols);
            for (guint k = old; k < r->busy->len; k++) g_array_index(r->busy, guint, k) = 0;
        }
        for (guint k = col; k < col + c->cols; k++) g_array_index(r->busy, guint, k) = c->rows;
        col += c->cols;
        if (r->row_head) c->header = TRUE;
    }
    /* The cells move to the table */
    for (guint i = 0; i < r->row->len; i++) g_ptr_array_add(t->cells, g_ptr_array_index(r->row, i));
    g_ptr_array_set_size(r->row, 0);
    for (guint k = 0; k < r->busy->len; k++) {
        guint* left = &g_array_index(r->busy, guint, k);
        if (*left > 0) (*left)--;
    }
    t->n_rows++;
    if (r->row_head) t->n_head = t->n_rows;
    t->n_cols = MAX(t->n_cols, MAX(col, r->busy->len));
}

/* The table at p ("<table"); *end: past its "</table>" */
static HtmlGrid* read_table(const gchar* p, guint max_rows, const gchar** end) {
    TableReader r = { 0 };
    r.table = g_new0(HtmlGrid, 1);
    r.table->cells = g_ptr_array_new_with_free_func(cell_free);
    r.max_rows = max_rows;
    r.row = g_ptr_array_new();
    r.busy = g_array_new(FALSE, TRUE, sizeof(guint));
    gint depth = 0;
    gboolean in_head = FALSE;
    while (*p != '\0') {
        if (*p != '<') {
            p++;
            continue;
        }
        const gchar* past = skip_raw(p);
        if (past != NULL) {
            p = past;
            continue;
        }
        gchar name[16];
        gboolean closing;
        tag_name(p, name, sizeof name, &closing);
        const gchar* gt = strchr(p, '>');
        if (gt == NULL) break;
        if (strcmp(name, "table") == 0) {
            depth += closing ? -1 : 1;
            if (depth == 0) {
                end_row(&r, p);
                p = gt + 1;
                break;
            }
        } else if (depth == 1) {
            if (strcmp(name, "thead") == 0 || strcmp(name, "tbody") == 0 || strcmp(name, "tfoot") == 0) {
                end_row(&r, p);
                in_head = !closing && strcmp(name, "thead") == 0;
            } else if (strcmp(name, "tr") == 0) {
                end_row(&r, p);
                if (!closing) {
                    r.row_open = TRUE;
                    r.row_head = in_head;
                }
            } else if (strcmp(name, "th") == 0 || strcmp(name, "td") == 0) {
                end_cell(&r, p);
                if (!closing) {
                    if (!r.row_open) {
                        r.row_open = TRUE;
                        r.row_head = in_head;
                    }
                    r.pending = g_new0(HtmlGridCell, 1);
                    r.pending->header = name[1] == 'h';
                    r.pending->rows = span_attr(p, gt, "rowspan");
                    r.pending->cols = span_attr(p, gt, "colspan");
                    r.cell = gt + 1;
                }
            } else if (strcmp(name, "caption") == 0 && !closing) {
                const gchar* close = html_text_find_case(gt, "</caption", NULL);
                if (close != NULL) {
                    gchar* raw = g_strndup(gt + 1, (gsize)(close - gt - 1));
                    gchar* text = html_text_strip(raw);
                    g_free(raw);
                    if (text[0] != '\0' && r.table->caption == NULL) {
                        r.table->caption = text;
                    } else {
                        g_free(text);
                    }
                    gt = strchr(close, '>');
                    if (gt == NULL) break;
                }
            }
        }
        p = gt + 1;
    }
    end_row(&r, p);
    *end = p;
    g_ptr_array_unref(r.row);
    g_array_free(r.busy, TRUE);
    return r.table;
}

/* The next "<table" at depth 0 from p (comments, styles and scripts left
 * out), or NULL */
static const gchar* next_table(const gchar* p) {
    while (*p != '\0') {
        if (*p != '<') {
            p++;
            continue;
        }
        const gchar* past = skip_raw(p);
        if (past != NULL) {
            p = past;
            continue;
        }
        gchar name[16];
        gboolean closing;
        tag_name(p, name, sizeof name, &closing);
        if (!closing && strcmp(name, "table") == 0) return p;
        p++;
    }
    return NULL;
}

static void add_html(GPtrArray* parts, const gchar* start, const gchar* end) {
    if (end <= start || !shows_something(start, end)) return;
    HtmlGridPart* part = g_new0(HtmlGridPart, 1);
    part->html = g_strndup(start, (gsize)(end - start));
    g_ptr_array_add(parts, part);
}

GPtrArray* html_grid_split(const gchar* html, guint max_rows) {
    GPtrArray* parts = g_ptr_array_new_with_free_func(part_free);
    if (html == NULL) return parts;
    const gchar* p = html;
    const gchar* table;
    while ((table = next_table(p)) != NULL) {
        add_html(parts, p, table);
        const gchar* end = NULL;
        HtmlGrid* t = read_table(table, max_rows, &end);
        if (t->cells->len > 0) {
            HtmlGridPart* part = g_new0(HtmlGridPart, 1);
            part->table = t;
            g_ptr_array_add(parts, part);
        } else {
            table_free(t);
        }
        p = end;
    }
    add_html(parts, p, p + strlen(p));
    return parts;
}

gboolean html_grid_is_static(const gchar* html) {
    static const gchar* const LIVE[] = { "script", "iframe", "canvas", "object", "embed" };
    for (const gchar* p = html != NULL ? strchr(html, '<') : NULL; p != NULL; p = strchr(p + 1, '<')) {
        gchar name[16];
        gboolean closing;
        tag_name(p, name, sizeof name, &closing);
        for (gsize i = 0; i < G_N_ELEMENTS(LIVE); i++) {
            if (!closing && strcmp(name, LIVE[i]) == 0) return FALSE;
        }
    }
    return TRUE;
}

/* --- As Markdown --- */

/* Append text with its Markdown characters escaped (and the pipes in a
 * table cell) */
static void append_escaped(GString* out, const gchar* text, gboolean cell) {
    for (const gchar* p = text; *p != '\0'; p++) {
        if (strchr("\\*_`$[]<>#", *p) != NULL || (cell && *p == '|')) g_string_append_c(out, '\\');
        g_string_append_c(out, *p);
    }
}

static void append_table(GString* md, const HtmlGrid* t) {
    if (t->caption != NULL) {
        g_string_append_c(md, '*');
        append_escaped(md, t->caption, FALSE);
        g_string_append(md, "*\n\n");
    }
    const HtmlGridCell** places = g_new0(const HtmlGridCell*, (gsize)t->n_rows * t->n_cols);
    for (guint i = 0; i < t->cells->len; i++) {
        const HtmlGridCell* c = g_ptr_array_index(t->cells, i);
        places[c->row * t->n_cols + c->col] = c;
    }
    for (guint r = 0; r < t->n_rows; r++) {
        g_string_append_c(md, '|');
        for (guint k = 0; k < t->n_cols; k++) {
            const HtmlGridCell* c = places[r * t->n_cols + k];
            /* The header row is in bold already; the other th cells (the
             * index, a second head row) are made so */
            gboolean bold = c != NULL && c->text[0] != '\0' && r > 0 && (c->header || r < t->n_head);
            g_string_append_c(md, ' ');
            if (bold) g_string_append(md, "**");
            if (c != NULL) append_escaped(md, c->text, TRUE);
            if (bold) g_string_append(md, "**");
            g_string_append(md, " |");
        }
        g_string_append_c(md, '\n');
        if (r == 0) {
            /* Right-aligned, as JupyterLab shows a DataFrame */
            g_string_append_c(md, '|');
            for (guint k = 0; k < t->n_cols; k++) g_string_append(md, " ---: |");
            g_string_append_c(md, '\n');
        }
    }
    g_free(places);
    g_string_append_c(md, '\n');
    if (t->more_rows > 0) {
        g_string_append_c(md, '*');
        gchar* more = g_strdup_printf(ngettext("… (%u more row not shown)", "… (%u more rows not shown)", t->more_rows),
                                      t->more_rows);
        append_escaped(md, more, FALSE);
        g_free(more);
        g_string_append(md, "*\n\n");
    }
}

/* out ends a paragraph (blank line) / a line */
static void end_paragraph(GString* out) {
    if (out->len == 0) return;
    while (out->len > 0 && out->str[out->len - 1] == ' ') g_string_truncate(out, out->len - 1);
    if (out->str[out->len - 1] != '\n') g_string_append_c(out, '\n');
    if (out->len < 2 || out->str[out->len - 2] != '\n') g_string_append_c(out, '\n');
}

static void end_line(GString* out) {
    if (out->len > 0 && out->str[out->len - 1] != '\n') g_string_append_c(out, '\n');
}

/* The HTML between tables as Markdown */
static void append_text(GString* md, const gchar* html) {
    static const gchar* const BLOCKS[] = { "p", "div", "br", "ul", "ol", "dl", "pre", "blockquote", "hr",
                                           "section", "article", "header", "footer", "figure", "table" };
    GString* out = g_string_new(NULL);
    gboolean space = FALSE;
    const gchar* p = html;
    while (*p != '\0') {
        if (*p == '<') {
            const gchar* past = skip_raw(p);
            if (past != NULL) {
                p = past;
                continue;
            }
            gchar name[16];
            gboolean closing;
            tag_name(p, name, sizeof name, &closing);
            const gchar* gt = strchr(p, '>');
            if (gt == NULL) break;
            p = gt + 1;
            if (name[0] == 'h' && name[1] >= '1' && name[1] <= '6' && name[2] == '\0') {
                end_paragraph(out);
                if (!closing) {
                    for (gint i = 0; i < name[1] - '0'; i++) g_string_append_c(out, '#');
                    g_string_append_c(out, ' ');
                }
                space = FALSE;
            } else if (strcmp(name, "li") == 0) {
                end_line(out);
                if (!closing) g_string_append(out, "- ");
                space = FALSE;
            } else if (strcmp(name, "b") == 0 || strcmp(name, "strong") == 0) {
                if (!closing && space && out->len > 0 && out->str[out->len - 1] != '\n') g_string_append_c(out, ' ');
                if (!closing) space = FALSE;
                g_string_append(out, "**");
            } else if (strcmp(name, "i") == 0 || strcmp(name, "em") == 0) {
                if (!closing && space && out->len > 0 && out->str[out->len - 1] != '\n') g_string_append_c(out, ' ');
                if (!closing) space = FALSE;
                g_string_append_c(out, '*');
            } else if (strcmp(name, "code") == 0) {
                if (!closing && space && out->len > 0 && out->str[out->len - 1] != '\n') g_string_append_c(out, ' ');
                if (!closing) space = FALSE;
                g_string_append_c(out, '`');
            } else {
                for (gsize i = 0; i < G_N_ELEMENTS(BLOCKS); i++) {
                    if (strcmp(name, BLOCKS[i]) == 0) {
                        end_paragraph(out);
                        space = FALSE;
                        break;
                    }
                }
            }
            continue;
        }
        if (g_ascii_isspace(*p)) {
            space = TRUE;
            p++;
            continue;
        }
        if (space && out->len > 0 && out->str[out->len - 1] != '\n') g_string_append_c(out, ' ');
        space = FALSE;
        if (*p == '&') {
            GString* entity = g_string_new(NULL);
            html_text_append_entity(entity, &p);
            append_escaped(out, entity->str, FALSE);
            g_string_free(entity, TRUE);
            continue;
        }
        gchar one[2] = { *p++, '\0' };
        append_escaped(out, one, FALSE);
    }
    gchar* text = g_strstrip(g_string_free(out, FALSE));
    if (text[0] != '\0') g_string_append_printf(md, "%s\n\n", text);
    g_free(text);
}

gchar* html_grid_markdown(const gchar* html, guint max_rows) {
    GString* md = g_string_new(NULL);
    GPtrArray* parts = html_grid_split(html, max_rows);
    for (guint i = 0; i < parts->len; i++) {
        const HtmlGridPart* part = g_ptr_array_index(parts, i);
        if (part->table != NULL) {
            append_table(md, part->table);
        } else {
            append_text(md, part->html);
        }
    }
    g_ptr_array_unref(parts);
    while (md->len > 0 && md->str[md->len - 1] == '\n') g_string_truncate(md, md->len - 1);
    return g_string_free(md, FALSE);
}

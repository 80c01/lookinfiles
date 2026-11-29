/* The HTML outputs of Jupyter notebooks (see ipynb_html.h). */
#include "jupyter/ipynb_html.h"
#include "markup/html_text.h"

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
    IpynbHtmlCell* c = data;
    g_free(c->text);
    g_free(c);
}

static void table_free(IpynbHtmlTable* t) {
    if (t == NULL) return;
    g_ptr_array_unref(t->cells);
    g_free(t->caption);
    g_free(t);
}

static void part_free(gpointer data) {
    IpynbHtmlPart* part = data;
    g_free(part->html);
    table_free(part->table);
    g_free(part);
}

/* Reading a table */
typedef struct {
    IpynbHtmlTable* table;
    guint max_rows;
    GPtrArray* row;      /* IpynbHtmlCell*: the cells of the row being read (owned until placed) */
    gboolean row_open;
    gboolean row_head;   /* the row is in thead */
    const gchar* cell;   /* where the content of the cell being read starts, or NULL */
    IpynbHtmlCell* pending;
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
    IpynbHtmlTable* t = r->table;
    if (r->row->len == 0) return;
    /* Without a thead, a first row of th cells is the head */
    gboolean all_th = TRUE;
    for (guint i = 0; i < r->row->len; i++) {
        all_th = all_th && ((IpynbHtmlCell*)g_ptr_array_index(r->row, i))->header;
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
        IpynbHtmlCell* c = g_ptr_array_index(r->row, i);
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
static IpynbHtmlTable* read_table(const gchar* p, guint max_rows, const gchar** end) {
    TableReader r = { 0 };
    r.table = g_new0(IpynbHtmlTable, 1);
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
                    r.pending = g_new0(IpynbHtmlCell, 1);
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
    IpynbHtmlPart* part = g_new0(IpynbHtmlPart, 1);
    part->html = g_strndup(start, (gsize)(end - start));
    g_ptr_array_add(parts, part);
}

GPtrArray* ipynb_html_split(const gchar* html, guint max_rows) {
    GPtrArray* parts = g_ptr_array_new_with_free_func(part_free);
    if (html == NULL) return parts;
    const gchar* p = html;
    const gchar* table;
    while ((table = next_table(p)) != NULL) {
        add_html(parts, p, table);
        const gchar* end = NULL;
        IpynbHtmlTable* t = read_table(table, max_rows, &end);
        if (t->cells->len > 0) {
            IpynbHtmlPart* part = g_new0(IpynbHtmlPart, 1);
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

gboolean ipynb_html_is_static(const gchar* html) {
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

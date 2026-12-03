/* Expand / shrink selection without a server (see selection_ranges.h) */
#include "code/selection_ranges.h"

static void add(GArray* out, gsize start, gsize end, gsize at) {
    if (start >= end || start > at || end < at) return;
    SelectionRange r = {start, end};
    g_array_append_val(out, r);
}

static gint by_size(gconstpointer a, gconstpointer b) {
    const SelectionRange* x = a;
    const SelectionRange* y = b;
    gsize sx = x->end - x->start, sy = y->end - y->start;
    if (sx != sy) return sx < sy ? -1 : 1;
    return x->start < y->start ? 1 : (x->start > y->start ? -1 : 0);
}

static gboolean is_quote(gchar c) {
    return c == '"' || c == '\'' || c == '`';
}

/* The end of the string opened at i (its closing quote), or 0 when it is
 * not closed on its line */
static gsize string_end(const gchar* text, gsize len, gsize i) {
    gchar q = text[i];
    for (gsize j = i + 1; j < len && text[j] != '\n'; j++) {
        if (text[j] == '\\') {
            j++;
            if (j >= len || text[j] == '\n') return 0;
        } else if (text[j] == q) {
            return j;
        }
    }
    return 0;
}

static gchar closer_of(gchar c) {
    return c == '(' ? ')' : c == '[' ? ']' : c == '{' ? '}' : 0;
}

/* The bracket closing the one opened at open, or len */
static gsize matching_closer(const gchar* text, gsize len, gsize open) {
    GString* stack = g_string_new(NULL);
    g_string_append_c(stack, closer_of(text[open]));
    gsize i = open + 1;
    for (; i < len; i++) {
        gchar c = text[i];
        if (is_quote(c)) {
            gsize e = string_end(text, len, i);
            if (e > 0) i = e;
        } else if (closer_of(c) != 0) {
            g_string_append_c(stack, closer_of(c));
        } else if (c == ')' || c == ']' || c == '}') {
            if (c != stack->str[stack->len - 1]) break; /* not balanced */
            g_string_truncate(stack, stack->len - 1);
            if (stack->len == 0) break;
        }
    }
    gboolean found = stack->len == 0;
    g_string_free(stack, TRUE);
    return found ? i : len;
}

GArray* selection_ranges_compute(const gchar* text, gsize len, gsize at, CodeLang lang) {
    GArray* all = g_array_new(FALSE, FALSE, sizeof(SelectionRange));
    if (text == NULL) return all;
    at = MIN(at, len);
    /* The word */
    gsize ws = at, we = at;
    while (ws > 0) {
        const gchar* p = g_utf8_find_prev_char(text, text + ws);
        if (p == NULL || !code_is_word_char(lang, g_utf8_get_char(p))) break;
        ws = (gsize)(p - text);
    }
    while (we < len && code_is_word_char(lang, g_utf8_get_char(text + we))) {
        we = (gsize)(g_utf8_next_char(text + we) - text);
    }
    add(all, ws, we, at);
    /* The line, and the string of the line around at */
    gsize ls = at, le = at;
    while (ls > 0 && text[ls - 1] != '\n') ls--;
    while (le < len && text[le] != '\n') le++;
    gsize indent = ls;
    while (indent < le && (text[indent] == ' ' || text[indent] == '\t')) indent++;
    add(all, indent, le, at);
    /* Brackets open at at, outermost first; strings skipped */
    GArray* opens = g_array_new(FALSE, FALSE, sizeof(gsize));
    for (gsize i = 0; i < at; i++) {
        gchar c = text[i];
        if (is_quote(c)) {
            gsize e = string_end(text, len, i);
            if (e > 0 && e < at) {
                i = e;
            } else if (e >= at) {
                add(all, i + 1, e, at); /* at is in this string */
                add(all, i, e + 1, at);
                break;
            }
        } else if (closer_of(c) != 0) {
            g_array_append_val(opens, i);
        } else if ((c == ')' || c == ']' || c == '}') && opens->len > 0) {
            gsize o = g_array_index(opens, gsize, opens->len - 1);
            if (closer_of(text[o]) == c) g_array_set_size(opens, opens->len - 1);
        }
    }
    for (guint k = 0; k < opens->len; k++) {
        gsize o = g_array_index(opens, gsize, k);
        gsize c = matching_closer(text, len, o);
        if (c >= len) continue;
        add(all, o + 1, c, at);
        add(all, o, c + 1, at);
    }
    g_array_unref(opens);
    add(all, 0, len, at);
    /* Smallest first, each containing the one before */
    g_array_sort(all, by_size);
    GArray* out = g_array_new(FALSE, FALSE, sizeof(SelectionRange));
    for (guint i = 0; i < all->len; i++) {
        SelectionRange* r = &g_array_index(all, SelectionRange, i);
        if (out->len > 0) {
            SelectionRange* last = &g_array_index(out, SelectionRange, out->len - 1);
            if (r->start > last->start || r->end < last->end || (r->start == last->start && r->end == last->end)) {
                continue;
            }
        }
        g_array_append_val(out, *r);
    }
    g_array_unref(all);
    return out;
}

const SelectionRange* selection_ranges_around(const GArray* ranges, gsize start, gsize end) {
    if (ranges == NULL) return NULL;
    for (guint i = 0; i < ranges->len; i++) {
        const SelectionRange* r = &g_array_index(ranges, SelectionRange, i);
        if (r->start <= start && r->end >= end && (r->start != start || r->end != end)) return r;
    }
    return NULL;
}

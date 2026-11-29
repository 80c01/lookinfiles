/* Whole-line edits of an editor tab (see editor_lines.h) */
#include "editor/editor_lines.h"
#include "editor/line_comment.h"

#include <string.h>

/* Where the cursor and the other end of the selection are (line, char
 * offset), to put them back after an edit */
typedef struct {
    gint ins_line, ins_off;
    gint sel_line, sel_off;
} Marks;

static void marks_save(GtkTextBuffer* b, Marks* m) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_insert(b));
    m->ins_line = gtk_text_iter_get_line(&it);
    m->ins_off = gtk_text_iter_get_line_offset(&it);
    gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_selection_bound(b));
    m->sel_line = gtk_text_iter_get_line(&it);
    m->sel_off = gtk_text_iter_get_line_offset(&it);
}

/* The iter at line and char offset, both clamped */
static void iter_at(GtkTextBuffer* b, GtkTextIter* it, gint line, gint off) {
    gint lines = gtk_text_buffer_get_line_count(b);
    gtk_text_buffer_get_iter_at_line(b, it, CLAMP(line, 0, lines - 1));
    GtkTextIter eol = *it;
    if (!gtk_text_iter_ends_line(&eol)) gtk_text_iter_forward_to_line_end(&eol);
    gtk_text_iter_set_line_offset(it, CLAMP(off, 0, gtk_text_iter_get_line_offset(&eol)));
}

/* The marks back, dl lines down, columns moved by dcol on the lines whose
 * length changed (dcol_ins, dcol_sel: the change of their own line) */
static void marks_restore(GtkTextBuffer* b, const Marks* m, gint dl, gint dcol_ins, gint dcol_sel) {
    GtkTextIter ins, sel;
    iter_at(b, &ins, m->ins_line + dl, MAX(m->ins_off + dcol_ins, 0));
    iter_at(b, &sel, m->sel_line + dl, MAX(m->sel_off + dcol_sel, 0));
    gtk_text_buffer_select_range(b, &ins, &sel);
}

/* The lines the edit takes: first and last (0-based) */
static void line_span(GtkTextBuffer* b, gint* first, gint* last) {
    GtkTextIter s, e;
    gboolean sel = gtk_text_buffer_get_selection_bounds(b, &s, &e);
    if (!sel) {
        gtk_text_buffer_get_iter_at_mark(b, &s, gtk_text_buffer_get_insert(b));
        e = s;
    }
    *first = gtk_text_iter_get_line(&s);
    *last = gtk_text_iter_get_line(&e);
    if (sel && *last > *first && gtk_text_iter_starts_line(&e)) (*last)--;
}

/* The iters at the start of line first and the end of line last (before
 * its newline) */
static void span_iters(GtkTextBuffer* b, gint first, gint last, GtkTextIter* s, GtkTextIter* e) {
    gtk_text_buffer_get_iter_at_line(b, s, first);
    gtk_text_buffer_get_iter_at_line(b, e, last);
    if (!gtk_text_iter_ends_line(e)) gtk_text_iter_forward_to_line_end(e);
}

static gint line_chars(GtkTextBuffer* b, gint line) {
    GtkTextIter s, e;
    span_iters(b, line, line, &s, &e);
    return gtk_text_iter_get_line_offset(&e);
}

static void scroll_to_cursor(EditorTab* tab) {
    if (tab->view != NULL) {
        gtk_text_view_scroll_mark_onscreen(GTK_TEXT_VIEW(tab->view), gtk_text_buffer_get_insert(tab->buffer));
    }
}

gboolean editor_lines_toggle_comment(EditorTab* tab) {
    if (tab == NULL || tab->buffer == NULL) return FALSE;
    LineCommentSyntax syntax;
    if (!line_comment_syntax(tab->path != NULL ? tab->path : tab->name, &syntax)) return FALSE;
    GtkTextBuffer* b = tab->buffer;
    gint first, last;
    line_span(b, &first, &last);
    Marks m;
    marks_save(b, &m);
    gint ins_before = line_chars(b, m.ins_line);
    gint sel_before = line_chars(b, m.sel_line);
    GtkTextIter s, e;
    span_iters(b, first, last, &s, &e);
    gchar* text = gtk_text_buffer_get_text(b, &s, &e, FALSE);
    gchar* out = line_comment_toggle(text, &syntax);
    if (strcmp(text, out) != 0) {
        gtk_text_buffer_begin_user_action(b);
        gtk_text_buffer_delete(b, &s, &e);
        gtk_text_buffer_insert(b, &s, out, -1);
        gtk_text_buffer_end_user_action(b);
        /* A cursor at the start of a line stays there; else it follows the text */
        gint dins = m.ins_off == 0 ? 0 : line_chars(b, m.ins_line) - ins_before;
        gint dsel = m.sel_off == 0 ? 0 : line_chars(b, m.sel_line) - sel_before;
        marks_restore(b, &m, 0, dins, dsel);
    }
    g_free(text);
    g_free(out);
    return TRUE;
}

gboolean editor_lines_move(EditorTab* tab, gint dir) {
    if (tab == NULL || tab->buffer == NULL || dir == 0) return FALSE;
    GtkTextBuffer* b = tab->buffer;
    gint lines = gtk_text_buffer_get_line_count(b);
    gint first, last;
    line_span(b, &first, &last);
    if ((dir < 0 && first == 0) || (dir > 0 && last >= lines - 1)) return FALSE;
    Marks m;
    marks_save(b, &m);
    /* The lines and the one they pass, rotated by one */
    gint a = dir < 0 ? first - 1 : first;
    gint z = dir < 0 ? last : last + 1;
    GtkTextIter s, e;
    span_iters(b, a, z, &s, &e);
    gchar* text = gtk_text_buffer_get_text(b, &s, &e, FALSE);
    gchar** rows = g_strsplit(text, "\n", -1);
    guint n = g_strv_length(rows);
    GString* out = g_string_new(NULL);
    if (dir < 0) {
        for (guint i = 1; i < n; i++) g_string_append_printf(out, "%s\n", rows[i]);
        g_string_append(out, rows[0]);
    } else {
        g_string_append(out, rows[n - 1]);
        for (guint i = 0; i + 1 < n; i++) g_string_append_printf(out, "\n%s", rows[i]);
    }
    gtk_text_buffer_begin_user_action(b);
    gtk_text_buffer_delete(b, &s, &e);
    gtk_text_buffer_insert(b, &s, out->str, (gint)out->len);
    gtk_text_buffer_end_user_action(b);
    marks_restore(b, &m, dir < 0 ? -1 : 1, 0, 0);
    scroll_to_cursor(tab);
    g_string_free(out, TRUE);
    g_strfreev(rows);
    g_free(text);
    return TRUE;
}

void editor_lines_duplicate(EditorTab* tab, gint dir) {
    if (tab == NULL || tab->buffer == NULL) return;
    GtkTextBuffer* b = tab->buffer;
    gint first, last;
    line_span(b, &first, &last);
    Marks m;
    marks_save(b, &m);
    GtkTextIter s, e;
    span_iters(b, first, last, &s, &e);
    gchar* text = gtk_text_buffer_get_text(b, &s, &e, FALSE);
    gchar* copy = g_strconcat("\n", text, NULL);
    gtk_text_buffer_begin_user_action(b);
    gtk_text_buffer_insert(b, &e, copy, -1); /* below the lines */
    gtk_text_buffer_end_user_action(b);
    /* Up: the cursor stays on the upper copy (the lines themselves) */
    marks_restore(b, &m, dir < 0 ? 0 : last - first + 1, 0, 0);
    scroll_to_cursor(tab);
    g_free(copy);
    g_free(text);
}

void editor_lines_delete(EditorTab* tab) {
    if (tab == NULL || tab->buffer == NULL) return;
    GtkTextBuffer* b = tab->buffer;
    gint lines = gtk_text_buffer_get_line_count(b);
    gint first, last;
    line_span(b, &first, &last);
    Marks m;
    marks_save(b, &m);
    GtkTextIter s, e;
    if (last + 1 < lines) {
        gtk_text_buffer_get_iter_at_line(b, &s, first);
        gtk_text_buffer_get_iter_at_line(b, &e, last + 1);
    } else if (first > 0) { /* the last lines: the newline before them goes */
        span_iters(b, first - 1, last, &s, &e);
        if (!gtk_text_iter_ends_line(&s)) gtk_text_iter_forward_to_line_end(&s);
    } else {
        gtk_text_buffer_get_bounds(b, &s, &e);
    }
    gtk_text_buffer_begin_user_action(b);
    gtk_text_buffer_delete(b, &s, &e);
    gtk_text_buffer_end_user_action(b);
    GtkTextIter at;
    iter_at(b, &at, last + 1 < lines ? first : first - 1, m.ins_off);
    gtk_text_buffer_place_cursor(b, &at);
    scroll_to_cursor(tab);
}

/* Differential test of editor_lines (tools/rust_difftest.sh
 * src/editor/editor_lines.c), on the frame of gtk_side.h.
 *
 * Each round: an editor tab (a view on a buffer, in a window, or no view)
 * named for a language with line comments (C, Python, shell), block
 * comments only (CSS, HTML) or none (text), by its path or its name;
 * random lines (empty, indented, commented already, wide characters, a
 * last line with or without a newline), at times a range of them hidden
 * by an invisible tag (as a fold). Random steps: a cursor or a selection
 * (either direction, ending at a line start too), then toggle comment,
 * move up or down, duplicate up or down, delete; at times an undo after
 * it. Compared after each step: the return value, the text, the cursor
 * and selection bound (offsets), can-undo; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_lines.h"
#include "gtk_side.h"

gboolean c_editor_lines_toggle_comment(EditorTab* tab);
gboolean c_editor_lines_move(EditorTab* tab, gint dir);
void c_editor_lines_duplicate(EditorTab* tab, gint dir);
void c_editor_lines_delete(EditorTab* tab);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const NAMES[] = {"main.c", "script.py", "run.sh", "style.css", "page.html", "notes.txt", "Makefile"};
static const gchar* const LINES[] = {"", "int x = 1;", "    indented()", "// already", "# hash", "/* block */",
                                      "<!-- html -->", "wide ＷＩＤＥ", "\ttab", "  ", "x"};

static void state(GtkTextBuffer* b, GString* s) {
    GtkTextIter a, z;
    gtk_text_buffer_get_bounds(b, &a, &z);
    gchar* text = gtk_text_buffer_get_text(b, &a, &z, TRUE);
    gchar* esc = g_strescape(text, NULL);
    GtkTextIter ins, sel;
    gtk_text_buffer_get_iter_at_mark(b, &ins, gtk_text_buffer_get_insert(b));
    gtk_text_buffer_get_iter_at_mark(b, &sel, gtk_text_buffer_get_selection_bound(b));
    g_string_append_printf(s, "text \"%s\" ins %d sel %d undo %d", esc, gtk_text_iter_get_offset(&ins),
                           gtk_text_iter_get_offset(&sel), gtk_text_buffer_get_can_undo(b));
    g_free(esc);
    g_free(text);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        EditorTab tab = {0};
        const gchar* name = GTK_SIDE_SOME(NAMES);
        if (gtk_side_pick(2)) tab.path = g_strdup_printf("/project/%s", name);
        tab.name = g_strdup(gtk_side_pick(5) == 0 ? "untitled" : name);
        GtkTextBuffer* b = gtk_text_buffer_new(NULL);
        tab.buffer = b;
        GString* text = g_string_new(NULL);
        gint nlines = 1 + gtk_side_pick(7);
        for (gint i = 0; i < nlines; i++) {
            g_string_append(text, GTK_SIDE_SOME(LINES));
            if (i + 1 < nlines || gtk_side_pick(2)) g_string_append_c(text, '\n');
        }
        gtk_text_buffer_set_text(b, text->str, -1);
        g_string_free(text, TRUE);
        if (gtk_side_pick(5) == 0) {
            GtkTextTag* fold = gtk_text_buffer_create_tag(b, "fold", "invisible", TRUE, NULL);
            GtkTextIter s, e;
            gint l = gtk_side_pick(gtk_text_buffer_get_line_count(b));
            gtk_text_buffer_get_iter_at_line(b, &s, l);
            gtk_text_buffer_get_iter_at_line(b, &e, l + 1 + gtk_side_pick(2));
            gtk_text_buffer_apply_tag(b, fold, &s, &e);
        }
        GtkWidget* win = NULL;
        if (gtk_side_pick(3) > 0) {
            win = gtk_window_new();
            gtk_window_set_default_size(GTK_WINDOW(win), 300, 200);
            tab.view = gtk_text_view_new_with_buffer(b);
            GtkWidget* scroll = gtk_scrolled_window_new();
            gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), tab.view);
            gtk_window_set_child(GTK_WINDOW(win), scroll);
            gtk_window_present(GTK_WINDOW(win));
            gtk_side_wait(win, 20);
        }
        GString* s = g_string_new(NULL);
        gint steps = 3 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint chars = gtk_text_buffer_get_char_count(b);
            GtkTextIter x, y;
            gint how = gtk_side_pick(4);
            gtk_text_buffer_get_iter_at_offset(b, &x, gtk_side_pick(chars + 1));
            if (how == 0) {
                y = x;
            } else if (how == 1) {
                gtk_text_buffer_get_iter_at_line(b, &y, gtk_side_pick(gtk_text_buffer_get_line_count(b)));
            } else {
                gtk_text_buffer_get_iter_at_offset(b, &y, gtk_side_pick(chars + 1));
            }
            gtk_text_buffer_select_range(b, &x, &y);
            gint what = gtk_side_pick(7);
            g_string_append_printf(s, "%s step %d sel %d-%d: ", tab.path ? tab.path : tab.name, what,
                                   gtk_text_iter_get_offset(&x), gtk_text_iter_get_offset(&y));
            EditorTab* t = gtk_side_pick(25) == 0 ? NULL : &tab;
            switch (what) {
            case 0:
            case 1:
                g_string_append_printf(s, "comment %d", CALL(editor_lines_toggle_comment)(t));
                break;
            case 2:
                g_string_append_printf(s, "move up %d", CALL(editor_lines_move)(t, -1 - gtk_side_pick(2)));
                break;
            case 3:
                g_string_append_printf(s, "move down %d", CALL(editor_lines_move)(t, gtk_side_pick(4) == 0 ? 0 : 1));
                break;
            case 4:
                CALL(editor_lines_duplicate)(t, gtk_side_pick(2) ? -1 : 1);
                g_string_append(s, "duplicate");
                break;
            default:
                CALL(editor_lines_delete)(t);
                g_string_append(s, "delete");
                break;
            }
            g_string_append_c(s, '\n');
            state(b, s);
            if (gtk_side_pick(4) == 0 && gtk_text_buffer_get_can_undo(b)) {
                gtk_text_buffer_undo(b);
                g_string_append(s, "\nundone: ");
                state(b, s);
            }
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        if (win != NULL) gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 5);
        g_object_unref(b);
        g_free(tab.path);
        g_free(tab.name);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_lines", run);
}

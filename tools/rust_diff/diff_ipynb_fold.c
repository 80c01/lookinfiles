/* Differential test of ipynb_fold (tools/rust_difftest.sh
 * src/jupyter/ipynb_fold.c, with EXTRA_CFLAGS of the renames below and the
 * --wrap= of EXTRA_LDFLAGS), on the frame of gtk_side.h and ipynb_side.h.
 *
 * The functions of ipynb_tab.c it calls are wrapped: ipynb_tab_focus_cell()
 * logs its index and makes the cell the current one, ipynb_tab_track_focus()
 * logs; marking the notebook changed and the cell menus run for real (the
 * save timer dropped after each step). Each round: a tab over one of the
 * notebooks of ipynb_side.h (cells added at times: headings of random
 * levels, code), built as the tab does: the side's add_heading() on each
 * Markdown cell, add_source() and outputs_wrap() (a box of 0 to 3 outputs,
 * then refresh_outputs()) on each code cell, then apply(). Random steps:
 * toggle_section, cycle_all, reveal and step (with results) on any index,
 * a fold button clicked (a section's arrow or note, a code arrow or note,
 * an outputs head; the note focused first at times), a cell's source
 * changed (blank lines, one line, many, empty, not UTF-8) then
 * refresh_source, refresh_outputs with another count (the execution count
 * changed: none, 0, more), source_note, the folding flags set in the
 * notebook then apply, a code view focused then its arrow clicked, the
 * current cell changed, a wait. Compared after each step: the widget tree
 * of the cells (arrows' icons, tooltips, notes, what shows), the focused
 * widget, the results, the calls logged, the notebook (its metadata) and
 * the tab's fields; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "ipynb_side.h"

void c_ipynb_fold_add_heading(IpynbTab* t, guint index, GtkWidget* view, GtkWidget* head, GtkWidget* cell);
void c_ipynb_fold_add_source(IpynbTab* t, guint index, GtkWidget* view, GtkWidget* head, GtkWidget* cell);
void c_ipynb_fold_refresh_source(IpynbTab* t, guint index);
GtkWidget* c_ipynb_fold_source_note(IpynbTab* t, guint index);
GtkWidget* c_ipynb_fold_outputs_wrap(IpynbTab* t, guint index, GtkWidget* view, GtkWidget* outputs);
void c_ipynb_fold_refresh_outputs(IpynbTab* t, guint index, guint n_outputs);
void c_ipynb_fold_apply(IpynbTab* t);
void c_ipynb_fold_toggle_section(IpynbTab* t, guint index);
void c_ipynb_fold_cycle_all(IpynbTab* t);
gboolean c_ipynb_fold_reveal(IpynbTab* t, guint index);
guint c_ipynb_fold_step(IpynbTab* t, guint index, gint step);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

void __wrap_ipynb_tab_focus_cell(IpynbTab* t, guint index) {
    IPYNB_LOG("focus_cell(%u) ", index);
    if (index < t->views->len) t->current = index;
}

void __wrap_ipynb_tab_track_focus(IpynbTab* t, GtkWidget* widget, guint index) {
    (void)t;
    IPYNB_LOG("track_focus(%s, %u) ", G_OBJECT_TYPE_NAME(widget), index);
}

static const gchar* const SOURCES[] = {"", "one line", "\n\n  \nafter blanks\nand more\n", "a\nb\nc\nd\n\n",
                                       "   \n\t\n", "\xff\xfe bad\nline", "# Heading\ntext", "## Sub", "#### Deep"};

/* The buttons of the folding in w (arrows, notes, outputs heads) */
static void fold_buttons(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_BUTTON(w) && (gtk_widget_has_css_class(w, "ipynb-fold") || gtk_widget_has_css_class(w, "ipynb-fold-note") ||
                             gtk_widget_has_css_class(w, "ipynb-src-note") || gtk_widget_has_css_class(w, "ipynb-out-head"))) {
        g_ptr_array_add(out, w);
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) fold_buttons(c, out);
}

/* The cells built as the tab does (the outputs: n labels each) */
static void build(IpynbTab* t) {
    ipynb_side_build_cells(t);
    for (guint i = 0; i < t->views->len; i++) {
        GtkWidget* view = g_ptr_array_index(t->views, i);
        GtkWidget* cell = gtk_widget_get_parent(view);
        GtkWidget* head = gtk_widget_get_first_child(cell);
        IpynbCellType type = ipynb_doc_cell_type(t->doc, i);
        if (type == IPYNB_CELL_MARKDOWN) {
            CALL(ipynb_fold_add_heading)(t, i, view, head, cell);
        } else if (type == IPYNB_CELL_CODE) {
            CALL(ipynb_fold_add_source)(t, i, view, head, cell);
            GtkWidget* outputs = gtk_box_new(GTK_ORIENTATION_VERTICAL, 2);
            guint n = (guint)gtk_side_pick(4);
            for (guint k = 0; k < n; k++) gtk_box_append(GTK_BOX(outputs), gtk_label_new("output"));
            gtk_box_append(GTK_BOX(cell), CALL(ipynb_fold_outputs_wrap)(t, i, view, outputs));
            CALL(ipynb_fold_refresh_outputs)(t, i, n);
        }
    }
    CALL(ipynb_fold_apply)(t);
}

/* Which widget has the focus: a cell's view, a button of a cell, other */
static void focus_state(IpynbTab* t, GtkWidget* win, GString* s) {
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
    gint view = -1, in = -1;
    for (guint i = 0; i < t->views->len; i++) {
        GtkWidget* v = g_ptr_array_index(t->views, i);
        if (focus == v) view = (gint)i;
        if (focus != NULL && gtk_widget_is_ancestor(focus, gtk_widget_get_parent(v))) in = (gint)i;
    }
    g_string_append_printf(s, "focus %s view %d in cell %d\n", focus != NULL ? G_OBJECT_TYPE_NAME(focus) : "none", view, in);
}

static void state(IpynbTab* t, GtkWidget* win, GString* s) {
    gchar* dump = ipynb_side_dump(t->cells_box);
    g_string_append(s, dump);
    g_free(dump);
    focus_state(t, win, s);
    g_string_append_printf(s, "calls: %s\n", ipynb_calls->str);
    g_string_truncate(ipynb_calls, 0);
    ipynb_side_tab_state(t, s);
    /* The save after a change: not this test's (and not timed by steps) */
    g_string_append_printf(s, "save pending %d\n", t->save_source != 0);
    if (t->save_source != 0) g_source_remove(t->save_source);
    t->save_source = 0;
}

static void run(guint rounds) {
    ipynb_calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win;
        IpynbTab* t = ipynb_side_tab(&win, (guint)gtk_side_pick(4));
        if (ipynb_doc_n_cells(t->doc) == 0 || gtk_side_pick(2) == 0) {
            /* More cells: headings of random levels, code */
            for (gint k = 2 + gtk_side_pick(6); k > 0; k--) {
                guint n = ipynb_doc_n_cells(t->doc);
                guint at = (guint)gtk_side_pick((gint)n + 1);
                gboolean heading = gtk_side_pick(2);
                ipynb_doc_insert_cell(t->doc, at, heading ? IPYNB_CELL_MARKDOWN : IPYNB_CELL_CODE);
                gchar* src = heading ? g_strdup_printf("%.*s Head %d", 1 + gtk_side_pick(4), "####", k)
                                     : g_strdup_printf("x = %d\ny = %d", k, k + 1);
                ipynb_doc_set_source(t->doc, at, src);
                g_free(src);
                if (gtk_side_pick(4) == 0) ipynb_doc_set_cell_flag(t->doc, at, IPYNB_FLAG_HEADING_COLLAPSED, TRUE);
            }
        }
        build(t);
        guint n = ipynb_doc_n_cells(t->doc);
        t->current = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
        gtk_side_wait(win, 40);
        GString* s = g_string_new(NULL);
        gint steps = 5 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(13);
            n = ipynb_doc_n_cells(t->doc);
            guint k = (guint)gtk_side_pick((gint)n + 1);
            g_string_append_printf(s, "step %d on %u: ", what, k);
            switch (what) {
            case 0:
                CALL(ipynb_fold_toggle_section)(t, k);
                g_string_append(s, "toggle_section");
                break;
            case 1:
                CALL(ipynb_fold_cycle_all)(t);
                g_string_append(s, "cycle_all");
                break;
            case 2:
                g_string_append_printf(s, "reveal -> %d", CALL(ipynb_fold_reveal)(t, k));
                break;
            case 3: {
                gint step = gtk_side_pick(2) ? 1 : -1;
                g_string_append_printf(s, "step %d -> %u", step, CALL(ipynb_fold_step)(t, k, step));
                break;
            }
            case 4:
            case 5: { /* a fold button clicked */
                GPtrArray* buttons = g_ptr_array_new();
                fold_buttons(t->cells_box, buttons);
                if (buttons->len > 0) {
                    guint b = (guint)gtk_side_pick((gint)buttons->len);
                    GtkWidget* button = buttons->pdata[b];
                    gboolean focus = gtk_side_pick(3) == 0 && gtk_widget_get_visible(button);
                    if (focus) gtk_widget_grab_focus(button);
                    g_string_append_printf(s, "clicked %u of %u focused %d", b, buttons->len, focus);
                    g_signal_emit_by_name(button, "clicked");
                } else {
                    g_string_append(s, "no button");
                }
                g_ptr_array_unref(buttons);
                break;
            }
            case 6:
                if (k < n) ipynb_doc_set_source(t->doc, k, gtk_side_some(SOURCES, G_N_ELEMENTS(SOURCES)));
                CALL(ipynb_fold_refresh_source)(t, k);
                g_string_append(s, "source changed, refresh_source");
                break;
            case 7: {
                guint count = (guint)gtk_side_pick(4);
                gint run = gtk_side_pick(4) - 1; /* the execution count: none, 0, 1, 2 */
                if (k < n && ipynb_doc_cell_type(t->doc, k) == IPYNB_CELL_CODE) ipynb_doc_set_execution_count(t->doc, k, run);
                CALL(ipynb_fold_refresh_outputs)(t, k, count);
                g_string_append_printf(s, "execution count %d, refresh_outputs %u", run, count);
                break;
            }
            case 8: {
                GtkWidget* note = CALL(ipynb_fold_source_note)(t, k);
                gint which = -1;
                if (note != NULL) {
                    for (guint j = 0; j < t->views->len; j++) {
                        if (gtk_widget_get_parent(note) == gtk_widget_get_parent(g_ptr_array_index(t->views, j))) which = (gint)j;
                    }
                }
                g_string_append_printf(s, "source_note %s in cell %d", note != NULL ? G_OBJECT_TYPE_NAME(note) : "NULL", which);
                break;
            }
            case 9: {
                static const IpynbCellFlag FLAGS[] = {IPYNB_FLAG_HEADING_COLLAPSED, IPYNB_FLAG_SOURCE_HIDDEN,
                                                      IPYNB_FLAG_OUTPUTS_HIDDEN};
                IpynbCellFlag flag = FLAGS[gtk_side_pick(3)];
                gboolean on = gtk_side_pick(2);
                if (k < n) ipynb_doc_set_cell_flag(t->doc, k, flag, on);
                CALL(ipynb_fold_apply)(t);
                g_string_append_printf(s, "flag %d %d, apply", flag, on);
                break;
            }
            case 10: { /* a code view focused, then its arrow */
                if (k < n && ipynb_doc_cell_type(t->doc, k) == IPYNB_CELL_CODE) {
                    GtkWidget* view = g_ptr_array_index(t->views, k);
                    if (gtk_widget_get_visible(view)) gtk_widget_grab_focus(view);
                    GPtrArray* buttons = g_ptr_array_new();
                    fold_buttons(gtk_widget_get_first_child(gtk_widget_get_parent(view)), buttons);
                    if (buttons->len > 0) g_signal_emit_by_name(buttons->pdata[0], "clicked");
                    g_string_append_printf(s, "view focused, arrow of %u", buttons->len);
                    g_ptr_array_unref(buttons);
                } else {
                    g_string_append(s, "not code");
                }
                break;
            }
            case 11:
                t->current = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                g_string_append_printf(s, "current %u", t->current);
                break;
            default:
                g_string_append(s, "wait");
                gtk_side_wait(win, 60);
                break;
            }
            gtk_side_wait(win, 30);
            g_string_append_c(s, '\n');
            state(t, win, s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
        ipynb_side_tab_free(t);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "ipynb_fold", run);
}

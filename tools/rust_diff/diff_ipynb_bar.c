/* Differential test of ipynb_bar (tools/rust_difftest.sh
 * src/jupyter/ipynb_bar.c, with EXTRA_CFLAGS=-Dipynb_bar_new=c_ipynb_bar_new
 * and the --wrap= of EXTRA_LDFLAGS below), on the frame of gtk_side.h and
 * ipynb_side.h.
 *
 * The functions of the other files the bar calls are wrapped: they log
 * their arguments (ipynb_save_as() answers at random, ipynb_run_bar() adds
 * a button to the bar and returns a kernel button). Each round: a tab over
 * one of the notebooks of ipynb_side.h, its bar made by the side's
 * ipynb_bar_new() under the cells. Random steps: a button of the bar
 * clicked (any GtkButton in it, the menu's items too: the menu popped up
 * first at times), the current cell changed (G_MAXUINT too), the path set
 * or not, the outputs of the notebook cleared by hand, a wait. Compared
 * after each step: the bar's widget tree (popover included), the calls
 * logged, the notebook and the tab's fields; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "ipynb_side.h"
#include "editor/editor.h"

GtkWidget* c_ipynb_bar_new(IpynbTab* t);

#define C (gtk_side_me == 0)

GtkWidget* __wrap_ipynb_run_bar(IpynbTab* t, GtkWidget* bar) {
    IPYNB_LOG("run_bar(%d) ", gtk_widget_get_first_child(bar) != NULL);
    gtk_box_append(GTK_BOX(bar), gtk_button_new_with_label("Run"));
    t->kernel_state = gtk_label_new("idle");
    return gtk_button_new_with_label("Kernel");
}

void __wrap_ipynb_tab_insert_cell(IpynbTab* t, guint at, IpynbCellType type) {
    (void)t;
    IPYNB_LOG("insert_cell(%u, %d) ", at, type);
}

void __wrap_ipynb_select_undo_delete(IpynbTab* t) {
    (void)t;
    IPYNB_LOG("undo_delete ");
}

void __wrap_ipynb_tab_mark_changed(IpynbTab* t) {
    t->dirty = TRUE;
    IPYNB_LOG("mark_changed ");
}

void __wrap_ipynb_tab_rebuild_cells(IpynbTab* t) {
    (void)t;
    IPYNB_LOG("rebuild_cells ");
}

gboolean __wrap_ipynb_save_as(IpynbTab* t) {
    gboolean ok = gtk_side_pick(2);
    IPYNB_LOG("save_as -> %d ", ok);
    if (ok) t->path = g_build_filename(t->dir, "Saved.ipynb", NULL);
    return ok;
}

void __wrap_ipynb_tab_save_now(IpynbTab* t) {
    IPYNB_LOG("save_now(%s) ", t->path != NULL ? "path" : "none");
}

void __wrap_editor_open_text_file(AppData* app, const gchar* name, const gchar* full) {
    (void)app;
    gchar* base = full != NULL ? g_path_get_basename(full) : g_strdup("(null)");
    IPYNB_LOG("open_text(%s, %s) ", name, base);
    g_free(base);
}

void __wrap_ipynb_tagbar_toggle(IpynbTab* t) {
    (void)t;
    IPYNB_LOG("tagbar_toggle ");
}

static void state(IpynbTab* t, GtkWidget* bar, GString* s) {
    gchar* dump = ipynb_side_dump(bar);
    g_string_append(s, dump);
    g_free(dump);
    g_string_append_printf(s, "undo is t->undo_button %d in bar %d\n", t->undo_button != NULL,
                           t->undo_button != NULL && gtk_widget_is_ancestor(t->undo_button, bar));
    g_string_append_printf(s, "calls: %s\n", ipynb_calls->str);
    g_string_truncate(ipynb_calls, 0);
    ipynb_side_tab_state(t, s);
}

static void popdown_all(GtkWidget* bar) {
    gint n = widget_dump_count(bar, GTK_TYPE_POPOVER);
    for (gint i = 0; i < n; i++) gtk_popover_popdown(GTK_POPOVER(widget_dump_nth(bar, GTK_TYPE_POPOVER, i)));
}

static void run(guint rounds) {
    ipynb_calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win;
        IpynbTab* t = ipynb_side_tab(&win, (guint)gtk_side_pick(4));
        t->current = (guint)gtk_side_pick(3);
        if (gtk_side_pick(2)) t->path = g_build_filename(t->dir, "Test.ipynb", NULL);
        GtkWidget* old_undo = t->undo_button;
        GtkWidget* bar = C ? c_ipynb_bar_new(t) : ipynb_bar_new(t);
        gtk_box_append(GTK_BOX(t->root), bar);
        gtk_side_wait(win, 60);
        GString* s = g_string_new("build\n");
        g_string_append_printf(s, "undo replaced %d\n", t->undo_button != old_undo);
        state(t, bar, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(10);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2:
            case 3: { /* a button clicked */
                gint n = widget_dump_count(bar, GTK_TYPE_BUTTON);
                gint k = gtk_side_pick(MAX(n, 1));
                g_string_append_printf(s, "click %d of %d", k, n);
                GtkWidget* b = widget_dump_nth(bar, GTK_TYPE_BUTTON, k);
                if (b != NULL) g_signal_emit_by_name(b, "clicked");
                break;
            }
            case 4: { /* the menu popped up */
                GtkWidget* mb = widget_dump_nth(bar, GTK_TYPE_MENU_BUTTON, 0);
                g_string_append_printf(s, "popup %d", mb != NULL);
                if (mb != NULL) gtk_menu_button_popup(GTK_MENU_BUTTON(mb));
                break;
            }
            case 5:
                t->current = gtk_side_pick(4) == 0 ? G_MAXUINT : (guint)gtk_side_pick(6);
                g_string_append_printf(s, "current %u", t->current);
                break;
            case 6:
                g_clear_pointer(&t->path, g_free);
                if (gtk_side_pick(2)) t->path = g_build_filename(t->dir, "Other.ipynb", NULL);
                g_string_append_printf(s, "path %d", t->path != NULL);
                break;
            case 7:
                g_string_append_printf(s, "cleared %d", ipynb_doc_clear_outputs(t->doc, G_MAXUINT));
                break;
            default:
                g_string_append(s, "wait");
                break;
            }
            gtk_side_wait(win, 40);
            g_string_append_c(s, '\n');
            state(t, bar, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        popdown_all(bar);
        gtk_side_wait(win, 30);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "ipynb_bar", run);
}

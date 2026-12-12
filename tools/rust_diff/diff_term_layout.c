/* Differential test of term_layout (tools/rust_difftest.sh
 * src/terminal/term_layout.c), on the frame of gtk_side.h.
 *
 * Each side: a window with the terminal panel (terminal_init(), the real
 * terminal module: VTE terminals whose "shell" is a fake that waits, SHELL
 * set to it) and two workspaces (terminal_workspace_init()), plus an
 * "editor" notebook of the harness. Each terminal gets a number when made
 * (term_new_pane() and the panel's own) to tell them apart.
 *
 * Random steps:
 * - term_layout_apply() / term_layout_apply_spare() of layout texts (one
 *   pane, tabs counts, splits nested two or three deep, fractions, invalid
 *   texts, ""), with the harness's spare array (terminals out of any
 *   notebook);
 * - term_spawn_pane() (new tab or new row) of the terminal module;
 * - term_layout_capture() / term_layout_capture_box() of each workspace
 *   (NULL too), term_pane_count();
 * - term_snapshot_take() kept in two slots, term_snapshot_restore() with
 *   or without spare, term_snapshot_same_panes() of the slots (NULL too),
 *   term_snapshot_free();
 * - terminal_detach_tab() of a terminal (held by the harness, or put in the
 *   spare array), NULL and a terminal in no notebook; terminal_attach_tab()
 *   of a held terminal into a panel notebook or the editor notebook; a tab
 *   moved to the editor notebook; tab pages made not detachable;
 * - a terminal closed (out of its notebook, its last reference dropped:
 *   the snapshots' weak references go);
 * - the shown workspace switched (current_ws -1 at times: no box);
 * - the window resized (the splits' fractions from their positions or
 *   from their saved value when too small).
 * Compared after each step: the return values (texts, counts, the
 * snapshots' same_panes), each workspace's pane tree (splits, orientation,
 * saved fraction, position when laid out, notebooks, their terminals in
 * order, the current page, tab detachable / reorderable, label), the
 * editor notebook, the spare array, the terminals held, those alive, the
 * last focused terminal (terminal_last_focused()); captures of trees the
 * harness makes (splits missing a child, saved fractions, never laid out).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "terminal/terminal_private.h"
#include "gtk_side.h"

gchar* c_term_layout_capture(AppData* app);
gchar* c_term_layout_capture_box(GtkWidget* term_box);
guint c_term_pane_count(AppData* app);
void c_term_layout_apply(AppData* app, const gchar* text);
void c_term_layout_apply_spare(AppData* app, const gchar* text, GPtrArray* spare);
TermSnapshot* c_term_snapshot_take(AppData* app);
void c_term_snapshot_restore(AppData* app, const TermSnapshot* snap, GPtrArray* spare);
gboolean c_term_snapshot_same_panes(const TermSnapshot* a, const TermSnapshot* b);
void c_term_snapshot_free(TermSnapshot* snap);
GtkWidget* c_terminal_detach_tab(GtkWidget* vte);
void c_terminal_attach_tab(GtkWidget* vte, GtkNotebook* nb);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static GtkWidget* editor_nb;
static GPtrArray* spare;  /* terminals out of any notebook (owned refs) */
static GPtrArray* held;   /* detached terminals the harness holds (owned refs) */
static GPtrArray* alive;  /* every terminal made (weak) */
static TermSnapshot* slots[2];
static gint next_id;

static const gchar* const LAYOUTS[] = {
    "T", "T2", "T3", "T5", "H:0.500(T,T)", "V:0.300(T2,T)", "H:0.700(V:0.400(T,T3),T)",
    "V:0.250(T,H:0.600(T2,V:0.500(T,T)))", "H:0.010(T,T)", "V:0.990(T4,T)", "", "X", "H:(T,T)",
    "H:0.5(T)", "T0", "T40", "V:0.5(T,T", "H:0.200(H:0.300(T,T),H:0.700(T,T2))",
};

static void on_finalized(gpointer data, GObject* where) {
    (void)data;
    g_ptr_array_remove(alive, where);
}

/* The number of a terminal: given when first seen */
static gint id_of(GtkWidget* vte) {
    gint id = GPOINTER_TO_INT(g_object_get_data(G_OBJECT(vte), "harness-id"));
    if (id == 0) {
        id = ++next_id;
        g_object_set_data(G_OBJECT(vte), "harness-id", GINT_TO_POINTER(id));
        g_ptr_array_add(alive, vte);
        g_object_weak_ref(G_OBJECT(vte), on_finalized, NULL);
    }
    return id;
}

static void dump(GtkWidget* w, GString* s) {
    if (w == NULL) {
        g_string_append(s, "-");
        return;
    }
    if (GTK_IS_NOTEBOOK(w)) {
        GtkNotebook* nb = GTK_NOTEBOOK(w);
        g_string_append_printf(s, "nb[%s cur %d:", gtk_notebook_get_group_name(nb) != NULL ? "term" : "?",
                               gtk_notebook_get_current_page(nb));
        for (gint p = 0; p < gtk_notebook_get_n_pages(nb); p++) {
            GtkWidget* page = gtk_notebook_get_nth_page(nb, p);
            GtkWidget* label = gtk_notebook_get_tab_label(nb, page);
            g_string_append_printf(s, " %d%s%s%s", id_of(page), gtk_notebook_get_tab_detachable(nb, page) ? "d" : "",
                                   gtk_notebook_get_tab_reorderable(nb, page) ? "r" : "",
                                   GTK_IS_LABEL(label) ? gtk_label_get_text(GTK_LABEL(label)) : "?");
        }
        g_string_append(s, "]");
        return;
    }
    if (GTK_IS_PANED(w)) {
        gdouble* frac = g_object_get_data(G_OBJECT(w), "term-paned-frac");
        g_string_append_printf(s, "%s(", gtk_orientable_get_orientation(GTK_ORIENTABLE(w)) == GTK_ORIENTATION_VERTICAL ? "V" : "H");
        if (frac != NULL) g_string_append_printf(s, "%.3f ", *frac);
        dump(gtk_paned_get_start_child(GTK_PANED(w)), s);
        g_string_append(s, ",");
        dump(gtk_paned_get_end_child(GTK_PANED(w)), s);
        g_string_append(s, ")");
        return;
    }
    if (GTK_IS_BOX(w)) {
        g_string_append(s, "box{");
        for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
            dump(c, s);
            g_string_append(s, ";");
        }
        g_string_append(s, "}");
        return;
    }
    g_string_append_printf(s, "%s", G_OBJECT_TYPE_NAME(w));
}

static void ids(GPtrArray* a, GString* s) {
    for (guint i = 0; a != NULL && i < a->len; i++) g_string_append_printf(s, " %d", id_of(g_ptr_array_index(a, i)));
}

static void state(GString* s) {
    for (gint w = 0; w < app->num_workspaces; w++) {
        g_string_append_printf(s, "\nws%d%s ", w, w == app->current_ws ? "*" : "");
        dump(terminal_workspace_box(&app->workspaces[w]), s);
    }
    g_string_append(s, "\neditor ");
    dump(editor_nb, s);
    g_string_append(s, "\nspare");
    ids(spare, s);
    g_string_append(s, " held");
    ids(held, s);
    g_string_append_printf(s, " alive %u", alive->len);
    /* The terminal a split goes beside (gone: -1) */
    GtkWidget* focus = terminal_last_focused(app);
    g_string_append_printf(s, " focus %d", focus == NULL ? 0 : g_ptr_array_find(alive, focus, NULL) ? id_of(focus) : -1);
    g_string_append_printf(s, "\n%s", gtk_side_logged());
}

static GtkWidget* random_terminal(void) {
    GPtrArray* all = g_ptr_array_new();
    GPtrArray* panes = app->current_ws >= 0 ? term_all_panes(app) : g_ptr_array_new();
    for (guint i = 0; i < panes->len; i++) g_ptr_array_add(all, g_ptr_array_index(panes, i));
    g_ptr_array_unref(panes);
    for (gint p = 0; p < gtk_notebook_get_n_pages(GTK_NOTEBOOK(editor_nb)); p++) {
        g_ptr_array_add(all, gtk_notebook_get_nth_page(GTK_NOTEBOOK(editor_nb), p));
    }
    GtkWidget* vte = all->len > 0 ? g_ptr_array_index(all, gtk_side_pick(all->len)) : NULL;
    g_ptr_array_unref(all);
    return vte;
}

static GtkNotebook* random_notebook(void) {
    GPtrArray* panes = app->current_ws >= 0 ? term_all_panes(app) : g_ptr_array_new();
    GtkNotebook* nb = NULL;
    if (panes->len > 0 && gtk_side_pick(3) != 0) {
        nb = term_notebook_of(g_ptr_array_index(panes, gtk_side_pick(panes->len)));
    }
    g_ptr_array_unref(panes);
    return nb != NULL ? nb : GTK_NOTEBOOK(editor_nb);
}

/* A pane tree made by the harness (described in made) */
static GtkWidget* made_tree(GString* made, gint depth) {
    gint k = gtk_side_pick(depth < 2 ? 4 : 2);
    if (k == 0) {
        GtkWidget* nb = gtk_notebook_new();
        gint n = gtk_side_pick(4);
        for (gint i = 0; i < n; i++) gtk_notebook_append_page(GTK_NOTEBOOK(nb), gtk_label_new("x"), NULL);
        g_string_append_printf(made, "nb%d", n);
        return nb;
    }
    if (k == 1) {
        g_string_append(made, "label");
        return gtk_label_new("y");
    }
    static const gdouble FRACS[] = {0.01, 0.3, 0.5, 0.99, -1};
    gdouble f = FRACS[gtk_side_pick(G_N_ELEMENTS(FRACS))];
    gboolean vertical = gtk_side_pick(2);
    GtkWidget* paned = gtk_paned_new(vertical ? GTK_ORIENTATION_VERTICAL : GTK_ORIENTATION_HORIZONTAL);
    if (f >= 0) {
        gdouble* frac = g_new(gdouble, 1);
        *frac = f;
        g_object_set_data_full(G_OBJECT(paned), "term-paned-frac", frac, g_free);
    }
    g_string_append_printf(made, "%s%.2f(", vertical ? "V" : "H", f);
    gint which = gtk_side_pick(4); /* 0: no start child, 1: no end child */
    if (which != 0) {
        gtk_paned_set_start_child(GTK_PANED(paned), made_tree(made, depth + 1));
    } else {
        g_string_append(made, "-");
    }
    g_string_append(made, ",");
    if (which != 1) {
        gtk_paned_set_end_child(GTK_PANED(paned), made_tree(made, depth + 1));
    } else {
        g_string_append(made, "-");
    }
    g_string_append(made, ")");
    return paned;
}

static void step(GString* s) {
    switch (gtk_side_pick(17)) {
    case 0:
    case 1: {
        const gchar* text = GTK_SIDE_SOME(LAYOUTS);
        g_string_append_printf(s, "apply '%s'", text);
        CALL(term_layout_apply)(app, text);
        break;
    }
    case 2: {
        const gchar* text = GTK_SIDE_SOME(LAYOUTS);
        gboolean with = gtk_side_pick(4) != 0;
        g_string_append_printf(s, "apply_spare '%s' %d", text, with);
        CALL(term_layout_apply_spare)(app, text, with ? spare : NULL);
        break;
    }
    case 3:
        if (app->current_ws >= 0) {
            gboolean row = gtk_side_pick(2);
            term_spawn_pane(app, row);
            g_string_append_printf(s, "spawn %d", row);
        }
        break;
    case 4: {
        gint w = gtk_side_pick(app->num_workspaces + 1);
        gchar* text = w < app->num_workspaces ? CALL(term_layout_capture_box)(terminal_workspace_box(&app->workspaces[w]))
                                              : CALL(term_layout_capture)(app);
        g_string_append_printf(s, "capture %d '%s' count %u", w, text,
                               app->current_ws >= 0 ? CALL(term_pane_count)(app) : 0);
        g_free(text);
        if (gtk_side_pick(4) == 0) {
            text = CALL(term_layout_capture_box)(NULL);
            g_string_append_printf(s, " NULL '%s'", text);
            g_free(text);
        }
        if (gtk_side_pick(2) == 0) {
            /* A box of the harness, never laid out: the splits' saved
             * fractions (clamped), a split missing a child, other widgets */
            GtkWidget* box = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_VERTICAL, 0));
            GString* made = g_string_new(NULL);
            gtk_box_append(GTK_BOX(box), made_tree(made, 0));
            text = CALL(term_layout_capture_box)(box);
            g_string_append_printf(s, " made %s '%s'", made->str, text);
            g_free(text);
            g_string_free(made, TRUE);
            g_object_unref(box);
        }
        break;
    }
    case 5:
    case 6: {
        gint k = gtk_side_pick(2);
        GtkWidget* vte = gtk_side_pick(2) ? random_terminal() : NULL;
        GtkNotebook* nb = vte != NULL ? term_notebook_of(vte) : NULL;
        if (nb != NULL) {
            /* Another tab in front first: kept by the snapshot */
            gtk_notebook_set_current_page(nb, gtk_notebook_page_num(nb, vte));
            g_string_append_printf(s, "front %d ", id_of(vte));
        }
        CALL(term_snapshot_free)(slots[k]);
        slots[k] = CALL(term_snapshot_take)(app);
        g_string_append_printf(s, "take %d %s", k, slots[k] != NULL ? "yes" : "NULL");
        break;
    }
    case 7: {
        gint k = gtk_side_pick(2);
        gboolean with = gtk_side_pick(2);
        if (with && gtk_side_pick(2)) {
            /* One of the snapshot's terminals in spare: taken from there */
            GtkWidget* vte = random_terminal();
            GtkWidget* got = vte != NULL ? CALL(terminal_detach_tab)(vte) : NULL;
            if (got != NULL) {
                g_ptr_array_add(spare, got);
                g_string_append_printf(s, "spare %d ", id_of(got));
            }
        }
        g_string_append_printf(s, "restore %d %d", k, with);
        CALL(term_snapshot_restore)(app, slots[k], with ? spare : NULL);
        break;
    }
    case 8: {
        if (app->current_ws >= 0 && gtk_side_pick(2)) {
            /* Taken around a change: a new tab (the others in their pane),
             * or a layout moving terminals between panes */
            CALL(term_snapshot_free)(slots[0]);
            slots[0] = CALL(term_snapshot_take)(app);
            if (gtk_side_pick(2)) {
                term_spawn_pane(app, FALSE);
                g_string_append(s, "around spawn: ");
            } else {
                const gchar* text = GTK_SIDE_SOME(LAYOUTS);
                CALL(term_layout_apply)(app, text);
                g_string_append_printf(s, "around '%s': ", text);
            }
            gtk_side_wait(win, 30);
            CALL(term_snapshot_free)(slots[1]);
            slots[1] = CALL(term_snapshot_take)(app);
        }
        gint a = gtk_side_pick(3), b = gtk_side_pick(3);
        TermSnapshot* sa = a < 2 ? slots[a] : NULL;
        TermSnapshot* sb = b < 2 ? slots[b] : NULL;
        g_string_append_printf(s, "same %d %d -> %d", a, b, CALL(term_snapshot_same_panes)(sa, sb));
        break;
    }
    case 9:
    case 10: {
        GtkWidget* vte = random_terminal();
        if (gtk_side_pick(6) == 0) vte = held->len > 0 ? g_ptr_array_index(held, 0) : NULL;
        g_string_append_printf(s, "detach %d", vte != NULL ? id_of(vte) : 0);
        GtkWidget* got = CALL(terminal_detach_tab)(vte);
        g_string_append_printf(s, " -> %d", got != NULL ? id_of(got) : 0);
        if (got != NULL) g_ptr_array_add(gtk_side_pick(2) ? spare : held, got);
        break;
    }
    case 11: {
        GPtrArray* from = gtk_side_pick(2) ? held : spare;
        if (from->len == 0) break;
        GtkWidget* vte = g_ptr_array_steal_index(from, gtk_side_pick(from->len));
        GtkNotebook* nb = random_notebook();
        g_string_append_printf(s, "attach %d to %s", id_of(vte), GTK_WIDGET(nb) == editor_nb ? "editor" : "panel");
        CALL(terminal_attach_tab)(vte, nb);
        g_object_unref(vte);
        break;
    }
    case 12: {
        GtkWidget* vte = random_terminal();
        GtkNotebook* nb = vte != NULL ? term_notebook_of(vte) : NULL;
        if (nb == NULL) break;
        if (gtk_side_pick(2)) {
            g_string_append_printf(s, "not detachable %d", id_of(vte));
            gtk_notebook_set_tab_detachable(nb, vte, FALSE);
        } else {
            g_string_append_printf(s, "close %d", id_of(vte));
            terminal_forget(app, vte);
            gtk_notebook_remove_page(nb, gtk_notebook_page_num(nb, vte));
        }
        break;
    }
    case 13: {
        GtkWidget* vte = random_terminal();
        if (vte == NULL || GTK_WIDGET(term_notebook_of(vte)) == editor_nb) break;
        gboolean snap = gtk_side_pick(2);
        if (snap) {
            /* Taken before: the restore brings it back from the editor */
            CALL(term_snapshot_free)(slots[0]);
            slots[0] = CALL(term_snapshot_take)(app);
        }
        g_string_append_printf(s, "to editor %d", id_of(vte));
        terminal_move_tab(vte, GTK_NOTEBOOK(editor_nb));
        if (snap) {
            gtk_side_wait(win, 30);
            g_string_append(s, " restore 0 0");
            CALL(term_snapshot_restore)(app, slots[0], NULL);
        }
        break;
    }
    case 14: {
        gint w = gtk_side_pick(app->num_workspaces + 1);
        if (app->current_ws >= 0) terminal_workspace_hidden(app, &app->workspaces[app->current_ws]);
        if (w == app->num_workspaces) {
            app->current_ws = -1;
        } else {
            app->current_ws = w;
            terminal_workspace_shown(app, &app->workspaces[w]);
        }
        g_string_append_printf(s, "workspace %d", app->current_ws);
        break;
    }
    case 15: {
        gint wd = 300 + gtk_side_pick(500), ht = gtk_side_pick(3) == 0 ? 60 : 200 + gtk_side_pick(400);
        gtk_window_set_default_size(GTK_WINDOW(win), wd, ht);
        g_string_append_printf(s, "size %dx%d", wd, ht);
        gtk_side_wait(win, 60);
        break;
    }
    default: {
        /* A spare or held terminal dropped (its shell ends) */
        GPtrArray* from = gtk_side_pick(2) ? held : spare;
        if (from->len == 0) break;
        guint i = gtk_side_pick(from->len);
        g_string_append_printf(s, "drop %d", id_of(g_ptr_array_index(from, i)));
        g_ptr_array_remove_index(from, i);
        break;
    }
    }
    gtk_side_wait(win, 30);
}

static gchar* settle_state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    for (gint w = 0; w < app->num_workspaces; w++) dump(terminal_workspace_box(&app->workspaces[w]), s);
    return g_string_free(s, FALSE);
}

static void setup_shell(void) {
    gchar* fake = g_build_filename(gtk_side_dir, C ? "shell0" : "shell1", NULL);
    g_file_set_contents(fake, "#!/bin/sh\nexec sleep 600\n", -1, NULL);
    g_chmod(fake, 0755);
    g_setenv("SHELL", fake, TRUE);
    g_free(fake);
}

static void run(guint rounds) {
    setup_shell();
    alive = g_ptr_array_new();
    for (guint r = 0; r < rounds; r++) {
        app = g_new0(AppData, 1);
        app->base_dir = g_strdup(gtk_side_dir);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 700, 500);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        app->term_scroll = gtk_scrolled_window_new();
        gtk_widget_set_hexpand(app->term_scroll, TRUE);
        gtk_box_append(GTK_BOX(box), app->term_scroll);
        editor_nb = gtk_notebook_new();
        gtk_box_append(GTK_BOX(box), editor_nb);
        gtk_window_set_child(GTK_WINDOW(win), box);
        app->window = GTK_WINDOW(win);
        terminal_init(app, app->term_scroll);
        app->num_workspaces = 2;
        for (gint w = 0; w < 2; w++) terminal_workspace_init(app, &app->workspaces[w]);
        app->current_ws = 0;
        gtk_window_present(GTK_WINDOW(win));
        spare = g_ptr_array_new_with_free_func(g_object_unref);
        held = g_ptr_array_new_with_free_func(g_object_unref);
        gtk_side_set_state(settle_state, NULL);
        gint n = gtk_side_pick(3);
        for (gint i = 0; i < n; i++) term_spawn_pane(app, gtk_side_pick(2));
        gtk_side_wait(win, 50);
        GString* s = g_string_new(NULL);
        state(s);
        gchar* label = g_strdup_printf("round %u start", r);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 10 + gtk_side_pick(20);
        for (gint k = 0; k < steps; k++) {
            g_string_truncate(s, 0);
            step(s);
            gtk_side_settle(win);
            state(s);
            label = g_strdup_printf("round %u step %d", r, k);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        for (gint k = 0; k < 2; k++) {
            CALL(term_snapshot_free)(slots[k]);
            slots[k] = NULL;
        }
        g_ptr_array_unref(spare);
        g_ptr_array_unref(held);
        gtk_window_destroy(GTK_WINDOW(win));
        app->term_scroll = NULL; /* the panel's "close when empty" idle comes after */
        gtk_side_wait(NULL, 30);
        terminal_free(app);
        g_free(app->base_dir);
        g_free(app);
        while (alive->len > 0) {
            g_object_weak_unref(g_ptr_array_index(alive, 0), on_finalized, NULL);
            g_ptr_array_remove_index(alive, 0);
        }
        next_id = 0;
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "term_layout", run);
}

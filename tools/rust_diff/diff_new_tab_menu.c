/* Differential test of new_tab_menu (tools/rust_difftest.sh
 * src/chrome/new_tab_menu.c), on the frame of gtk_side.h.
 *
 * Each side: a window with an entry, the viewer box holding the preview
 * notebook (a preview page), the editor box where editor notebooks are made
 * (editor_notebook_new(): the real editor, Rust on both sides) and the
 * terminal panel (terminal_init(): a shell that logs what it is sent, so
 * that a terminal tab stays). The applications, editor, terminal and
 * Diagnostics tabs a menu opens are the real ones.
 *
 * Random steps: new_tab_menu_attach() on the preview notebook or an editor
 * notebook (NULL app or notebook at times; the menus closed first: a +
 * button replaced with its menu open warns), new_tab_menu_init() (then each
 * editor notebook made has the button), an editor notebook made, the +
 * button of a notebook clicked (its menu pops up), an item of an open menu
 * clicked, the menu closed, the notebook of an open menu taken out of the
 * window (then an item clicked), the global editor mode changed, the focus
 * moved. Compared after each step: every notebook's action widgets (their
 * widget dump: name, tooltip, picture, focusable), its pages (launcher,
 * editor tab with its mode, terminal, Diagnostics, other) and current page,
 * the menus open (their widget dump: items, sensitivity, tooltips), the
 * focus, the editors and the terminals.
 *
 * Build: no wraps
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/new_tab_menu.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "terminal/terminal.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

void c_new_tab_menu_attach(AppData* app, GtkNotebook* nb);
void c_new_tab_menu_init(void);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* entry;
    GtkWidget* spare; /* a notebook out of the window */
} World;

static void notebooks(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_NOTEBOOK(w)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) notebooks(c, out);
}

static void page_kind(GString* s, AppData* app, GtkWidget* p) {
    if (gtk_widget_has_css_class(p, "launcher")) {
        g_string_append(s, "LAUNCHER");
        return;
    }
    if (p == app->diagnostics_page) {
        g_string_append(s, "DIAG");
        return;
    }
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t->container == p || (t->view != NULL && gtk_widget_is_ancestor(t->view, p))) {
            g_string_append_printf(s, "editor[mode %d]", t->mode);
            return;
        }
    }
    GType vte = g_type_from_name("VteTerminal");
    if (vte != 0 && widget_dump_count(p, vte) > 0) {
        g_string_append(s, "TERMINAL");
        return;
    }
    const gchar* name = gtk_widget_get_name(p);
    g_string_append(s, name != NULL ? name : G_OBJECT_TYPE_NAME(p));
}

/* The popovers open under w (the + buttons') */
static void popovers(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_POPOVER(w)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) popovers(c, out);
}

/* widget_dump() without the tooltip windows (shown where the pointer of
 * the X server happens to rest: not the module's) */
static gchar* dump_no_tooltips(GtkWidget* w) {
    gchar* dump = widget_dump(w);
    gchar** lines = g_strsplit(dump, "\n", -1);
    g_free(dump);
    GString* out = g_string_new(NULL);
    gint skip = -1;
    for (gint i = 0; lines[i] != NULL; i++) {
        gint indent = 0;
        while (lines[i][indent] == ' ') indent++;
        if (skip >= 0 && indent > skip) continue;
        skip = -1;
        if (g_str_has_prefix(lines[i] + indent, "GtkTooltipWindow")) {
            skip = indent;
            continue;
        }
        if (lines[i][0] != '\0') g_string_append_printf(out, "%s\n", lines[i]);
    }
    g_strfreev(lines);
    return g_string_free(out, FALSE);
}

static void all_roots(World* w, GPtrArray* out) {
    g_ptr_array_add(out, w->win);
    if (w->spare != NULL) g_ptr_array_add(out, w->spare);
}

static gchar* state_of(gpointer data) {
    World* w = data;
    AppData* app = w->app;
    GString* s = g_string_new(NULL);
    GPtrArray* roots = g_ptr_array_new();
    all_roots(w, roots);
    GPtrArray* nbs = g_ptr_array_new();
    for (guint r = 0; r < roots->len; r++) notebooks(roots->pdata[r], nbs);
    for (guint k = 0; k < nbs->len; k++) {
        GtkNotebook* nb = nbs->pdata[k];
        g_string_append_printf(s, "%s %d current %d:",
                               GTK_WIDGET(nb) == app->notebook ? "preview"
                               : GTK_WIDGET(nb) == w->spare    ? "spare"
                                                               : "notebook",
                               gtk_notebook_get_n_pages(nb), gtk_notebook_get_current_page(nb));
        for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
            g_string_append_c(s, ' ');
            page_kind(s, app, gtk_notebook_get_nth_page(nb, i));
        }
        g_string_append_c(s, '\n');
        for (gint pack = GTK_PACK_START; pack <= GTK_PACK_END; pack++) {
            GtkWidget* aw = gtk_notebook_get_action_widget(nb, pack);
            if (aw == NULL) continue;
            gchar* dump = dump_no_tooltips(aw);
            g_string_append_printf(s, "action %d: %s", pack, dump);
            g_free(dump);
        }
    }
    GPtrArray* pops = g_ptr_array_new();
    for (guint r = 0; r < roots->len; r++) popovers(roots->pdata[r], pops);
    for (guint k = 0; k < pops->len; k++) {
        gchar* dump = dump_no_tooltips(pops->pdata[k]);
        g_string_append_printf(s, "popover %u visible %d: %s", k, gtk_widget_get_visible(pops->pdata[k]), dump);
        g_free(dump);
    }
    g_ptr_array_unref(pops);
    g_ptr_array_unref(nbs);
    g_ptr_array_unref(roots);
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w->win));
    g_string_append_printf(s, "focus %s editors %u diag %d\n", focus == NULL ? "none" : G_OBJECT_TYPE_NAME(focus),
                           g_list_length(app->editors), app->diagnostics_page != NULL);
    return g_string_free(s, FALSE);
}

/* Every menu closed (each unparents itself on "closed"): a + button
 * replaced or a window destroyed with a menu still parented warns */
static void close_menus(World* w) {
    GPtrArray* roots = g_ptr_array_new();
    all_roots(w, roots);
    GPtrArray* pops = g_ptr_array_new();
    for (guint r = 0; r < roots->len; r++) popovers(roots->pdata[r], pops);
    for (guint k = 0; k < pops->len; k++) gtk_popover_popdown(GTK_POPOVER(pops->pdata[k]));
    g_ptr_array_unref(pops);
    g_ptr_array_unref(roots);
    gtk_side_settle(w->win);
}

static GtkWidget* some_notebook(World* w, gboolean spare_too) {
    GPtrArray* nbs = g_ptr_array_new();
    notebooks(w->win, nbs);
    if (spare_too && w->spare != NULL) g_ptr_array_add(nbs, w->spare);
    GtkWidget* nb = nbs->pdata[gtk_side_pick((gint)nbs->len)];
    g_ptr_array_unref(nbs);
    return nb;
}

/* An open menu at random, or NULL */
static GtkWidget* some_popover(World* w) {
    GPtrArray* roots = g_ptr_array_new();
    all_roots(w, roots);
    GPtrArray* pops = g_ptr_array_new();
    for (guint r = 0; r < roots->len; r++) popovers(roots->pdata[r], pops);
    GtkWidget* p = pops->len > 0 ? pops->pdata[gtk_side_pick((gint)pops->len)] : NULL;
    g_ptr_array_unref(pops);
    g_ptr_array_unref(roots);
    return p;
}

static void step(World* w, GString* s, gint what) {
    AppData* app = w->app;
    switch (what) {
    case 0: case 1: {
        GtkWidget* nb = gtk_side_pick(3) == 0 ? some_notebook(w, TRUE) : app->notebook;
        gboolean null_app = gtk_side_pick(15) == 0, null_nb = gtk_side_pick(15) == 0;
        g_string_append_printf(s, "attach %s%s%s", nb == app->notebook ? "preview" : "a notebook",
                               null_app ? " null app" : "", null_nb ? " null nb" : "");
        close_menus(w);
        CALL(new_tab_menu_attach)(null_app ? NULL : app, null_nb ? NULL : GTK_NOTEBOOK(nb));
        break;
    }
    case 2: case 3: {
        if (gtk_side_pick(3) == 0) {
            CALL(new_tab_menu_init)();
            g_string_append(s, "init, ");
        }
        GtkWidget* nb = editor_notebook_new(app);
        gtk_box_append(GTK_BOX(app->editor_box), nb);
        gtk_widget_set_visible(app->editor_box, TRUE);
        g_string_append(s, "editor notebook made");
        break;
    }
    case 4: case 5: case 6: {
        /* Not the spare's: a popover popped up out of a window crashes GTK */
        GtkWidget* nb = some_notebook(w, FALSE);
        GtkWidget* plus = gtk_notebook_get_action_widget(GTK_NOTEBOOK(nb), GTK_PACK_END);
        if (plus == NULL || !GTK_IS_BUTTON(plus)) {
            g_string_append(s, "no + button");
            break;
        }
        g_signal_emit_by_name(plus, "clicked");
        g_string_append_printf(s, "+ of %s", nb == app->notebook ? "preview" : nb == w->spare ? "spare" : "a notebook");
        break;
    }
    case 7: case 8: case 9: case 10: {
        GtkWidget* pop = some_popover(w);
        GtkWidget* box = pop != NULL ? gtk_popover_get_child(GTK_POPOVER(pop)) : NULL;
        if (box == NULL) {
            g_string_append(s, "no menu");
            break;
        }
        gint n = 0;
        for (GtkWidget* c = gtk_widget_get_first_child(box); c != NULL; c = gtk_widget_get_next_sibling(c)) n++;
        gint k = gtk_side_pick(n);
        GtkWidget* item = gtk_widget_get_first_child(box);
        for (gint i = 0; i < k; i++) item = gtk_widget_get_next_sibling(item);
        g_string_append_printf(s, "item %d of %d (sensitive %d)", k, n, gtk_widget_get_sensitive(item));
        if (gtk_widget_get_sensitive(item)) g_signal_emit_by_name(item, "clicked");
        break;
    }
    case 11: {
        GtkWidget* pop = some_popover(w);
        if (pop == NULL) {
            g_string_append(s, "no menu to close");
            break;
        }
        gtk_popover_popdown(GTK_POPOVER(pop));
        g_string_append(s, "menu closed");
        break;
    }
    case 12: {
        /* an editor notebook out of the window, its menu open or not */
        GPtrArray* nbs = g_ptr_array_new();
        notebooks(app->editor_box, nbs);
        if (nbs->len == 0 || w->spare != NULL) {
            g_string_append(s, "no notebook to take out");
            g_ptr_array_unref(nbs);
            break;
        }
        GtkWidget* nb = nbs->pdata[gtk_side_pick((gint)nbs->len)];
        g_ptr_array_unref(nbs);
        /* At times its menu opened first */
        GtkWidget* plus = gtk_notebook_get_action_widget(GTK_NOTEBOOK(nb), GTK_PACK_END);
        if (gtk_side_pick(2) == 0 && plus != NULL && GTK_IS_BUTTON(plus)) {
            g_signal_emit_by_name(plus, "clicked");
            gtk_side_settle(w->win);
            g_string_append(s, "menu opened, ");
        }
        w->spare = g_object_ref_sink(g_object_ref(nb));
        gtk_box_remove(GTK_BOX(app->editor_box), nb);
        g_string_append(s, "notebook taken out");
        break;
    }
    case 13:
        app->default_editor_mode = gtk_side_pick(4);
        g_string_append_printf(s, "mode %d", app->default_editor_mode);
        break;
    case 14:
        gtk_widget_grab_focus(w->entry);
        g_string_append(s, "focus entry");
        break;
    default:
        g_string_append(s, "idle");
        break;
    }
}

static GtkWidget* named_page(const gchar* name) {
    GtkWidget* p = gtk_label_new(name);
    gtk_widget_set_name(p, name);
    return p;
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        editor_set_notebook_hook(NULL);
        app->num_workspaces = 1;
        app->default_editor_mode = gtk_side_pick(4);
        app->settings.update_preview = TRUE;
        app->text_view = gtk_text_view_new();
        app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("preview"), gtk_label_new("Preview"));
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->viewer_box, TRUE);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        gtk_box_append(GTK_BOX(app->viewer_box), app->text_view);
        app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->editor_box, TRUE);
        gtk_widget_set_visible(app->editor_box, FALSE);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        w.entry = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), w.entry);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        gtk_box_append(GTK_BOX(box), app->editor_box);
        app->term_scroll = gtk_scrolled_window_new();
        gtk_widget_set_size_request(app->term_scroll, 150, -1);
        gtk_box_append(GTK_BOX(box), app->term_scroll);
        w.win = gtk_window_new();
        gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(box));
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1300, 900);
        app->window = GTK_WINDOW(w.win);
        terminal_init(app, app->term_scroll);
        terminal_workspace_init(app, &app->workspaces[0]);
        terminal_workspace_shown(app, &app->workspaces[0]);
        gtk_window_present(GTK_WINDOW(w.win));
        /* Most rounds start with the + of the preview notebook, some with
         * that of every editor notebook made */
        if (gtk_side_pick(3) != 0) CALL(new_tab_menu_attach)(app, GTK_NOTEBOOK(app->notebook));
        if (gtk_side_pick(2) == 0) CALL(new_tab_menu_init)();
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(16);
            step(&w, s, what);
            gtk_side_settle_for(w.win, 300);
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        close_menus(&w);
        gtk_side_set_state(NULL, NULL);
        editor_set_notebook_hook(NULL);
        g_clear_object(&app->workspaces[0].diagnostics_page);
        gtk_window_destroy(GTK_WINDOW(w.win));
        app->term_scroll = NULL;
        gtk_side_wait(NULL, 50);
        terminal_free(app);
        g_clear_object(&w.spare);
        /* app and its editor tabs leak: their views may still be bound */
    }
}

int main(int argc, char** argv) {
    /* Canvas notes and terminals: folders and a shell of the side's own */
    if (g_getenv("DIFF_SIDE") != NULL && g_getenv("DIFF_DIR") != NULL) {
        static const gchar* const VARS[] = {"XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR"};
        for (guint i = 0; i < G_N_ELEMENTS(VARS); i++) {
            gchar* name = g_strdup_printf("%s%s", VARS[i], g_getenv("DIFF_SIDE"));
            gchar* d = g_build_filename(g_getenv("DIFF_DIR"), name, NULL);
            g_mkdir_with_parents(d, 0700);
            g_setenv(VARS[i], d, TRUE);
            g_free(d);
            g_free(name);
        }
        gchar* shell = g_build_filename(g_getenv("DIFF_DIR"), g_getenv("DIFF_SIDE"), NULL);
        gchar* path = g_strconcat(shell, "-shell", NULL);
        g_file_set_contents(path, "#!/bin/sh\n/bin/stty raw -echo 2>/dev/null\nexec /bin/cat > /dev/null\n", -1, NULL);
        g_chmod(path, 0755);
        g_setenv("SHELL", path, TRUE);
        g_free(path);
        g_free(shell);
    }
    g_setenv("LANGUAGE", "C", TRUE);
    return gtk_side_main(argc, argv, "new_tab_menu", run);
}

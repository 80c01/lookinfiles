/* Differential test of launcher_tab (tools/rust_difftest.sh
 * src/chrome/launcher_tab.c), on the frame of gtk_side.h.
 *
 * Each side: a window with the preview notebook (a preview page, others at
 * times) in the viewer box and the editor box, where editor notebooks
 * (editor_notebook_new(), the real editor: Rust on both sides) are added;
 * the real editor, Canvas notes and Jupyter tabs open the applications
 * (XDG data and config folders of the side's own: notes are files). The
 * global editor mode at random.
 *
 * Random steps: launcher_tab_open() (the preview notebook, an editor
 * notebook, a new one, NULL), text typed in a tab's search field (a word
 * of a label, a description, an id, upper case, accents, blanks, nothing
 * matching), keys on the field's key controller (Up / Down / Page Up /
 * Page Down and their keypad forms, Escape, with Ctrl, Shift or Alt, a
 * letter), Enter in the field, a row of the list activated (as a click),
 * launcher_tab_close_shown() (the focus in a tab, elsewhere; another page
 * current; the viewer hidden), a middle click on a tab label, the
 * workspaces hidden / shown / removed, a page made current, the focus
 * moved, a launcher dragged to the front of its notebook. Compared after
 * each step: every notebook's pages (their kind:
 * launcher, editor tab with its name and mode, other), current page, tab
 * reorderable / detachable, each launcher page's widget dump (search text,
 * rows: title, description, icons, sensitivity; the empty label) and
 * selection, the workspaces' kept tabs, the focus, the editors.
 *
 * Build: no wraps
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/launcher_tab.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

void c_launcher_tab_open(AppData* app, GtkNotebook* nb);
gboolean c_launcher_tab_close_shown(AppData* app);
void c_launcher_tab_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_launcher_tab_workspace_shown(AppData* app, VirtualLayout* ws);
void c_launcher_tab_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* entry;
} World;

static GtkWidget* find_type(GtkWidget* w, GType t) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, t);
        if (f != NULL) return f;
    }
    return NULL;
}

/* A launcher page: a box with the class "launcher" */
static gboolean is_launcher(GtkWidget* page) {
    return GTK_IS_BOX(page) && gtk_widget_has_css_class(page, "launcher");
}

/* Every launcher page of the window, in the order of the notebooks */
static void launchers(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_NOTEBOOK(w)) {
        for (gint i = 0; i < gtk_notebook_get_n_pages(GTK_NOTEBOOK(w)); i++) {
            GtkWidget* p = gtk_notebook_get_nth_page(GTK_NOTEBOOK(w), i);
            if (is_launcher(p)) g_ptr_array_add(out, p);
        }
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) launchers(c, out);
}

static void notebooks(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_NOTEBOOK(w)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) notebooks(c, out);
}

static void page_kind(GString* s, AppData* app, GtkWidget* p) {
    if (is_launcher(p)) {
        g_string_append(s, "LAUNCHER");
        return;
    }
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t->container == p || (t->view != NULL && gtk_widget_is_ancestor(t->view, p))) {
            g_string_append_printf(s, "editor[%s mode %d]", t->name != NULL ? t->name : "?", t->mode);
            return;
        }
    }
    const gchar* name = gtk_widget_get_name(p);
    g_string_append(s, name != NULL ? name : G_OBJECT_TYPE_NAME(p));
}

static gchar* state_of(gpointer data) {
    World* w = data;
    AppData* app = w->app;
    GString* s = g_string_new(NULL);
    GPtrArray* nbs = g_ptr_array_new();
    notebooks(w->win, nbs);
    for (guint k = 0; k < nbs->len; k++) {
        GtkNotebook* nb = nbs->pdata[k];
        g_string_append_printf(s, "%s %d current %d:", GTK_WIDGET(nb) == app->notebook ? "preview" : "notebook",
                               gtk_notebook_get_n_pages(nb), gtk_notebook_get_current_page(nb));
        for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
            GtkWidget* p = gtk_notebook_get_nth_page(nb, i);
            g_string_append_c(s, ' ');
            page_kind(s, app, p);
            g_string_append_printf(s, "(r%d d%d)", gtk_notebook_get_tab_reorderable(nb, p),
                                   gtk_notebook_get_tab_detachable(nb, p));
        }
        g_string_append_c(s, '\n');
    }
    g_ptr_array_unref(nbs);
    for (gint i = 0; i < app->num_workspaces; i++) {
        GPtrArray* kept = app->workspaces[i].launcher_pages;
        g_string_append_printf(s, "ws%d %d ", i, kept != NULL ? (gint)kept->len : -1);
    }
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w->win));
    g_string_append_printf(s, "focus %s viewer %d editors %u\n", focus == NULL ? "none" : G_OBJECT_TYPE_NAME(focus),
                           gtk_widget_get_visible(app->viewer_box), g_list_length(app->editors));
    GPtrArray* ls = g_ptr_array_new();
    launchers(w->win, ls);
    for (guint k = 0; k < ls->len; k++) {
        GtkWidget* lv = find_type(ls->pdata[k], GTK_TYPE_LIST_VIEW);
        GtkSelectionModel* m = gtk_list_view_get_model(GTK_LIST_VIEW(lv));
        g_string_append_printf(s, "launcher %u: rows %u selected %u\n", k, g_list_model_get_n_items(G_LIST_MODEL(m)),
                               gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(m)));
        gchar* dump = widget_dump(ls->pdata[k]);
        g_string_append(s, dump);
        g_free(dump);
    }
    g_ptr_array_unref(ls);
    return g_string_free(s, FALSE);
}

/* A launcher page at random, or NULL */
static GtkWidget* some_launcher(World* w) {
    GPtrArray* ls = g_ptr_array_new();
    launchers(w->win, ls);
    GtkWidget* p = ls->len > 0 ? ls->pdata[gtk_side_pick((gint)ls->len)] : NULL;
    g_ptr_array_unref(ls);
    return p;
}

static GtkWidget* some_notebook(World* w) {
    GPtrArray* nbs = g_ptr_array_new();
    notebooks(w->win, nbs);
    GtkWidget* nb = nbs->pdata[gtk_side_pick((gint)nbs->len)];
    g_ptr_array_unref(nbs);
    return nb;
}

static GtkEventController* key_controller(GtkWidget* entry) {
    GListModel* ctls = gtk_widget_observe_controllers(entry);
    GtkEventController* found = NULL;
    for (guint k = 0; k < g_list_model_get_n_items(ctls) && found == NULL; k++) {
        GtkEventController* c = g_list_model_get_item(ctls, k);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            found = c;
        }
        g_object_unref(c);
    }
    g_object_unref(ctls);
    return found;
}

static void step(World* w, GString* s, gint what) {
    AppData* app = w->app;
    static const gchar* const TEXTS[] = {"", "vim", "  Note ", "EMACS", "editor", "keys", "web", "zzz", "é",
                                         "org", "pictures", "md", "Notepad", " ", "a"};
    static const guint KEYS[] = {GDK_KEY_Down, GDK_KEY_Up, GDK_KEY_Page_Down, GDK_KEY_Page_Up, GDK_KEY_KP_Down,
                                 GDK_KEY_KP_Up, GDK_KEY_KP_Page_Down, GDK_KEY_KP_Page_Up, GDK_KEY_Escape, GDK_KEY_a,
                                 GDK_KEY_Down, GDK_KEY_Up};
    static const GdkModifierType MODS[] = {0, 0, 0, 0, 0, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK,
                                           GDK_SUPER_MASK};
    switch (what) {
    case 0: case 1: case 2: {
        gint k = gtk_side_pick(10);
        GtkWidget* nb;
        if (k == 0) {
            nb = editor_notebook_new(app);
            gtk_box_append(GTK_BOX(app->editor_box), nb);
            gtk_widget_set_visible(app->editor_box, TRUE);
        } else if (k < 6) {
            nb = app->notebook;
        } else {
            nb = some_notebook(w);
        }
        gboolean null_app = gtk_side_pick(25) == 0, null_nb = gtk_side_pick(25) == 0;
        g_string_append_printf(s, "open in %s%s%s", nb == app->notebook ? "preview" : "notebook",
                               null_app ? " null app" : "", null_nb ? " null nb" : "");
        CALL(launcher_tab_open)(null_app ? NULL : app, null_nb ? NULL : GTK_NOTEBOOK(nb));
        break;
    }
    case 3: case 4: {
        GtkWidget* p = some_launcher(w);
        if (p == NULL) {
            g_string_append(s, "no launcher to type in");
            break;
        }
        const gchar* t = GTK_SIDE_SOME(TEXTS);
        GtkWidget* e = find_type(p, GTK_TYPE_SEARCH_ENTRY);
        gtk_editable_set_text(GTK_EDITABLE(e), t);
        g_signal_emit_by_name(e, "search-changed");
        g_string_append_printf(s, "type '%s'", t);
        break;
    }
    case 5: case 6: case 7: {
        GtkWidget* p = some_launcher(w);
        if (p == NULL) {
            g_string_append(s, "no launcher for keys");
            break;
        }
        GtkEventController* c = key_controller(find_type(p, GTK_TYPE_SEARCH_ENTRY));
        gint presses = 1 + gtk_side_pick(4);
        g_string_append(s, "keys");
        for (gint i = 0; i < presses && c != NULL; i++) {
            guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
            GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
            gboolean handled = FALSE;
            g_object_ref(c);
            g_signal_emit_by_name(c, "key-pressed", key, 0, mods, &handled);
            gboolean gone = gtk_event_controller_get_widget(c) == NULL ||
                            gtk_widget_get_ancestor(gtk_event_controller_get_widget(c), GTK_TYPE_NOTEBOOK) == NULL;
            g_object_unref(c);
            g_string_append_printf(s, " %s/%d:%d", gdk_keyval_name(key), mods, handled);
            if (gone) break; /* Escape closed it */
        }
        break;
    }
    case 8: {
        GtkWidget* p = some_launcher(w);
        if (p == NULL) {
            g_string_append(s, "no launcher for Enter");
            break;
        }
        g_signal_emit_by_name(find_type(p, GTK_TYPE_SEARCH_ENTRY), "activate");
        g_string_append(s, "enter");
        break;
    }
    case 9: {
        GtkWidget* p = some_launcher(w);
        if (p == NULL) {
            g_string_append(s, "no launcher to click");
            break;
        }
        GtkWidget* lv = find_type(p, GTK_TYPE_LIST_VIEW);
        guint n = g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(lv))));
        guint pos = (guint)gtk_side_pick((gint)n + 1);
        g_string_append_printf(s, "activate %u of %u", pos, n);
        g_signal_emit_by_name(lv, "activate", pos);
        break;
    }
    case 10: case 11: {
        gint k = gtk_side_pick(6);
        if (k == 0) gtk_widget_grab_focus(w->entry);
        else if (k == 1) gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
        else if (k == 2) gtk_widget_set_visible(app->viewer_box, FALSE);
        else if (k == 3) {
            GtkWidget* p = some_launcher(w);
            if (p != NULL) gtk_widget_grab_focus(find_type(p, GTK_TYPE_SEARCH_ENTRY));
        }
        gtk_side_settle(w->win);
        gboolean closed = CALL(launcher_tab_close_shown)(gtk_side_pick(25) == 0 ? NULL : app);
        g_string_append_printf(s, "close shown (%d): %d", k, closed);
        break;
    }
    case 12: {
        GtkWidget* p = some_launcher(w);
        GtkWidget* nb = p != NULL ? gtk_widget_get_ancestor(p, GTK_TYPE_NOTEBOOK) : NULL;
        GtkWidget* label = nb != NULL ? gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), p) : NULL;
        if (label == NULL) {
            g_string_append(s, "no label");
            break;
        }
        GListModel* ctls = gtk_widget_observe_controllers(label);
        for (guint k = 0; k < g_list_model_get_n_items(ctls); k++) {
            GtkEventController* c = g_list_model_get_item(ctls, k);
            if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
            g_object_unref(c);
        }
        g_object_unref(ctls);
        g_string_append(s, "label middle click");
        break;
    }
    case 13: case 14: {
        gint k = gtk_side_pick(app->num_workspaces);
        VirtualLayout* ws = &app->workspaces[k];
        gint op = gtk_side_pick(3);
        gboolean null_ws = gtk_side_pick(20) == 0;
        if (op == 0) {
            g_string_append_printf(s, "ws %d hidden", k);
            CALL(launcher_tab_workspace_hidden)(app, null_ws ? NULL : ws);
        } else if (op == 1) {
            g_string_append_printf(s, "ws %d shown", k);
            CALL(launcher_tab_workspace_shown)(app, null_ws ? NULL : ws);
        } else {
            g_string_append_printf(s, "ws %d removed", k);
            CALL(launcher_tab_workspace_removed)(app, null_ws ? NULL : ws);
        }
        if (gtk_side_pick(3) == 0) {
            app->current_ws = gtk_side_pick(app->num_workspaces);
            g_string_append_printf(s, ", current %d", app->current_ws);
        }
        break;
    }
    case 15: {
        GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
        gint n = gtk_notebook_get_n_pages(nb);
        gint k = gtk_side_pick(n);
        gtk_notebook_set_current_page(nb, k);
        if (gtk_side_pick(4) == 0) gtk_widget_set_visible(app->viewer_box, !gtk_widget_get_visible(app->viewer_box));
        g_string_append_printf(s, "page %d viewer %d", k, gtk_widget_get_visible(app->viewer_box));
        break;
    }
    case 16:
        gtk_widget_grab_focus(w->entry);
        g_string_append(s, "focus entry");
        break;
    case 17: {
        /* a launcher dragged to the front of its notebook */
        GtkWidget* p = some_launcher(w);
        GtkWidget* nb = p != NULL ? gtk_widget_get_ancestor(p, GTK_TYPE_NOTEBOOK) : NULL;
        if (nb == NULL) {
            g_string_append(s, "no launcher to move");
            break;
        }
        gtk_notebook_reorder_child(GTK_NOTEBOOK(nb), p, 0);
        g_string_append(s, "launcher moved first");
        break;
    }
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
        app->num_workspaces = 1 + gtk_side_pick(3);
        app->current_ws = gtk_side_pick(app->num_workspaces);
        app->default_editor_mode = gtk_side_pick(4);
        app->settings.update_preview = TRUE;
        app->text_view = gtk_text_view_new();
        app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("preview"), gtk_label_new("Preview"));
        if (gtk_side_pick(2)) gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("other"), NULL);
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
        w.win = gtk_window_new();
        gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(box));
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1200, 800);
        app->window = GTK_WINDOW(w.win);
        gtk_window_present(GTK_WINDOW(w.win));
        if (gtk_side_pick(2)) {
            GtkWidget* nb = editor_notebook_new(app);
            gtk_box_append(GTK_BOX(app->editor_box), nb);
            gtk_widget_set_visible(app->editor_box, TRUE);
        }
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(19);
            if (gtk_side_pick(3) != 0) {
                GPtrArray* ls = g_ptr_array_new();
                launchers(w.win, ls);
                if (ls->len == 0) what = 0; /* mostly one open */
                g_ptr_array_unref(ls);
            }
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
        gtk_side_set_state(NULL, NULL);
        for (gint k = 0; k < app->num_workspaces; k++) g_clear_pointer(&app->workspaces[k].launcher_pages, g_ptr_array_unref);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
        /* app and its editor tabs leak: their views may still be bound */
    }
}

int main(int argc, char** argv) {
    /* Canvas notes are files: data and config folders per side */
    if (g_getenv("DIFF_SIDE") != NULL && g_getenv("DIFF_DIR") != NULL) {
        static const gchar* const VARS[] = {"XDG_CONFIG_HOME", "XDG_DATA_HOME"};
        for (guint i = 0; i < G_N_ELEMENTS(VARS); i++) {
            gchar* name = g_strdup_printf("%s%s", VARS[i], g_getenv("DIFF_SIDE"));
            gchar* d = g_build_filename(g_getenv("DIFF_DIR"), name, NULL);
            g_mkdir_with_parents(d, 0700);
            g_setenv(VARS[i], d, TRUE);
            g_free(d);
            g_free(name);
        }
    }
    return gtk_side_main(argc, argv, "launcher_tab", run);
}

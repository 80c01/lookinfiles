/* Differential test of task_picker (tools/rust_difftest.sh
 * src/tasks/task_picker.c), on the frame of gtk_side.h.
 *
 * Each round: a window with a dialog overlay, a list of tasks drawn (labels
 * and commands of a few words, upper and lower case, folders the project's
 * or not, some equal), the one chosen among them, a copy of one, another
 * or none; the picker shown (at times a second time while open, or for a
 * window without overlay / with none). Random steps: text typed in the
 * filter (search-changed after its delay), a key on the
 * field's controllers (arrows, pages, their keypad twins, Escape, others),
 * Enter in the field, a row activated, the Run or Cancel button, the
 * dialog dismissed, the picker shown again. Compared after each step: the
 * widget tree of the window's content (the rows shown, the field, the
 * note), the selection and the row count of the list, the tasks run
 * (label, folder, project); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "tasks/task_picker.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

void c_task_picker_show(AppData* app, const gchar* project, const GPtrArray* tasks, const TaskDef* chosen,
                        TaskPickerRun run);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

typedef struct {
    AppData* app;
    GtkWidget* win;
    gchar* project;
    GPtrArray* tasks;
    TaskDef* chosen;
} World;

static void on_run(AppData* app, const TaskDef* def, const gchar* project) {
    g_string_append_printf(calls, "[run %d %s | %s | %s | %s]", app != NULL, def->label,
                           def->detail != NULL ? def->detail : "-", def->dir, project);
}

static const gchar* const WORDS[] = {"make", "test", "Build", "cargo", "npm run", "lint", "<b>x</b>", "a&b",
                                     "MAKE", "deploy", "é", "check"};
static const gchar* const DIRS[] = {"/p/proj", "/p/proj/sub", "/p/other", "/p/proj"};

static gchar* words(void) {
    GString* s = g_string_new(NULL);
    for (gint n = 1 + gtk_side_pick(3); n > 0; n--) {
        if (s->len > 0) g_string_append_c(s, ' ');
        g_string_append(s, GTK_SIDE_SOME(WORDS));
    }
    return g_string_free(s, FALSE);
}

static TaskDef* task_new(void) {
    gchar* label = words();
    const gchar* argv[] = {"make", label, NULL};
    TaskDef* def = task_def_new(label, argv, GTK_SIDE_SOME(DIRS));
    g_free(label);
    if (gtk_side_pick(2) == 0) def->detail = words();
    return def;
}

static GtkWidget* dialog_of(World* w) {
    gint n = widget_dump_count(w->win, APP_TYPE_DIALOG);
    return n > 0 ? widget_dump_nth(w->win, APP_TYPE_DIALOG, n - 1) : NULL;
}

static GtkWidget* entry_of(World* w) {
    GtkWidget* d = dialog_of(w);
    return d != NULL && widget_dump_count(d, GTK_TYPE_SEARCH_ENTRY) > 0 ? widget_dump_nth(d, GTK_TYPE_SEARCH_ENTRY, 0)
                                                                         : NULL;
}

static GtkWidget* list_of(World* w) {
    GtkWidget* d = dialog_of(w);
    return d != NULL && widget_dump_count(d, GTK_TYPE_LIST_VIEW) > 0 ? widget_dump_nth(d, GTK_TYPE_LIST_VIEW, 0)
                                                                      : NULL;
}

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "open %d\n", app_dialog_is_open(GTK_WINDOW(w->win)));
    GtkWidget* list = list_of(w);
    if (list != NULL) {
        GtkSelectionModel* m = gtk_list_view_get_model(GTK_LIST_VIEW(list));
        g_string_append_printf(s, "%u rows, selected %u\n", g_list_model_get_n_items(G_LIST_MODEL(m)),
                               gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(m)));
    }
    GtkWidget* entry = entry_of(w);
    if (entry != NULL) g_string_append_printf(s, "text %s\n", gtk_editable_get_text(GTK_EDITABLE(entry)));
    return g_string_free(s, FALSE);
}

static void record(World* w, const gchar* label, GString* s) {
    gchar* st = state(w);
    g_string_append(s, st);
    g_free(st);
    /* (not the window: its tooltip comes and goes with the X pointer) */
    gchar* dump = widget_dump(gtk_window_get_child(GTK_WINDOW(w->win)));
    g_string_append(s, dump);
    g_free(dump);
    g_string_append_printf(s, "calls %s\n", calls->str);
    g_string_truncate(calls, 0);
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

static gboolean key(GtkWidget* w, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(w);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

static void show(World* w, GString* s) {
    TaskDef* chosen = w->chosen;
    switch (gtk_side_pick(5)) {
    case 0: chosen = NULL; break;
    case 1:
        if (w->tasks->len > 0) chosen = g_ptr_array_index(w->tasks, gtk_side_pick((gint)w->tasks->len));
        break;
    default: break;
    }
    g_string_append_printf(s, "show chosen %s", chosen != NULL ? chosen->label : "NULL");
    CALL(task_picker_show)(w->app, w->project, w->tasks, chosen, on_run);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    static const guint KEYS[] = {GDK_KEY_Down, GDK_KEY_Up, GDK_KEY_KP_Down, GDK_KEY_KP_Up, GDK_KEY_Page_Down,
                                 GDK_KEY_Page_Up, GDK_KEY_KP_Page_Down, GDK_KEY_KP_Page_Up, GDK_KEY_Escape,
                                 GDK_KEY_Return, GDK_KEY_a, GDK_KEY_Home, GDK_KEY_Down, GDK_KEY_Up};
    static const gchar* const TEXTS[] = {"", "m", "make", "TEST", "b", "x", "é", "a&", "zz", "run", "/p", "sub",
                                         "MAKE", "Build", "É", "Lint"};
    for (guint round = 0; round < rounds; round++) {
        World* w = g_new0(World, 1);
        w->app = g_malloc0(sizeof(AppData));
        w->win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w->win), 500 + gtk_side_pick(500), 300 + gtk_side_pick(500));
        GtkWidget* content = gtk_label_new("content");
        gtk_window_set_child(GTK_WINDOW(w->win), app_dialog_window_overlay_new(content));
        w->app->window = gtk_side_pick(12) == 0 ? NULL : GTK_WINDOW(w->win);
        gtk_window_present(GTK_WINDOW(w->win));
        w->project = g_strdup(gtk_side_pick(4) == 0 ? "/p/other" : "/p/proj");
        w->tasks = g_ptr_array_new_with_free_func((GDestroyNotify)task_def_free);
        for (gint n = gtk_side_pick(8) == 0 ? 0 : 1 + gtk_side_pick(25); n > 0; n--) {
            if (w->tasks->len > 0 && gtk_side_pick(6) == 0) {
                g_ptr_array_add(w->tasks, task_def_copy(g_ptr_array_index(w->tasks, gtk_side_pick((gint)w->tasks->len))));
            } else {
                g_ptr_array_add(w->tasks, task_new());
            }
        }
        if (w->tasks->len > 0 && gtk_side_pick(3) != 0) {
            w->chosen = task_def_copy(g_ptr_array_index(w->tasks, gtk_side_pick((gint)w->tasks->len)));
        } else {
            w->chosen = task_new();
        }
        gtk_side_set_state(state, w);
        gtk_side_wait(w->win, 100);
        GString* s = g_string_new("build: ");
        show(w, s);
        g_string_append_c(s, '\n');
        gtk_side_settle(w->win);
        gchar* label = g_strdup_printf("round %u build", round);
        record(w, label, s);
        g_free(label);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(12);
            g_string_append_printf(s, "step %d: ", what);
            GtkWidget* entry = entry_of(w);
            GtkWidget* list = list_of(w);
            switch (what) {
            case 0:
            case 1: {
                if (entry == NULL) {
                    g_string_append(s, "no field");
                    break;
                }
                /* search-changed comes after the entry's delay */
                const gchar* t = GTK_SIDE_SOME(TEXTS);
                g_string_append_printf(s, "type %s", t);
                gtk_editable_set_text(GTK_EDITABLE(entry), t);
                gtk_side_wait(w->win, 300);
                break;
            }
            case 2:
            case 3:
            case 4: {
                if (entry == NULL) {
                    g_string_append(s, "no field");
                    break;
                }
                guint k = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType m = gtk_side_pick(5) == 0 ? GDK_CONTROL_MASK : 0;
                g_string_append_printf(s, "key %s %d", gdk_keyval_name(k), m);
                gboolean handled = key(entry, k, m);
                g_string_append_printf(s, ": %d", handled);
                break;
            }
            case 5:
                if (entry == NULL) {
                    g_string_append(s, "no field");
                    break;
                }
                g_string_append(s, "enter");
                g_signal_emit_by_name(entry, "activate");
                break;
            case 6: {
                if (list == NULL) {
                    g_string_append(s, "no list");
                    break;
                }
                guint n = g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
                if (n == 0) {
                    g_string_append(s, "no row");
                    break;
                }
                guint pos = (guint)gtk_side_pick((gint)n);
                g_string_append_printf(s, "activate %u", pos);
                g_signal_emit_by_name(list, "activate", pos);
                break;
            }
            case 7:
            case 8: {
                GtkWidget* d = dialog_of(w);
                if (d == NULL) {
                    g_string_append(s, "no dialog");
                    break;
                }
                gint r = what == 7 ? 1 : APP_RESPONSE_CANCEL;
                GtkWidget* b = app_dialog_get_widget_for_response(APP_DIALOG(d), r);
                g_string_append_printf(s, "button %d", r);
                if (b != NULL) g_signal_emit_by_name(b, "clicked");
                break;
            }
            case 9:
                g_string_append(s, "dismiss");
                app_dialog_dismiss_top(GTK_WINDOW(w->win));
                break;
            default:
                show(w, s);
                break;
            }
            gtk_side_settle(w->win);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(w, label, s);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w->win));
        gtk_side_wait(NULL, 30);
        g_ptr_array_unref(w->tasks);
        task_def_free(w->chosen);
        g_free(w->project);
        g_free(w->app);
        g_free(w);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "task_picker", run);
}

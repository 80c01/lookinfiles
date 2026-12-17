/* Differential test of editor_swap (tools/rust_difftest.sh
 * src/editor/editor_swap.c), on the frame of gtk_side.h.
 *
 * Each round: an AppData with 0 to 3 workspaces (editor_first at random),
 * a current workspace in or out of range (-1, num_workspaces), the
 * editor paned with the preview box and the editor panel box in either
 * order, or none of them (editor_paned, viewer_box or editor_box NULL at
 * times), in a window; the layout and chrome events subscribed and
 * counted. Random steps: editor_swap_active(), editor_swap_place(),
 * editor_swap_toggle(), editor_swap_preview_side() (NULL app too), the
 * current workspace changed, a workspace's side flipped behind the
 * module's back, the paned's children swapped by hand. Compared after
 * each step: the return values, the paned's start and end children, each
 * workspace's editor_first, the events emitted, app_layout_held(), the
 * reference counts of the boxes; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_swap.h"
#include "core/app_events.h"
#include "gtk_side.h"

gboolean c_editor_swap_active(AppData* app);
void c_editor_swap_place(AppData* app);
void c_editor_swap_toggle(AppData* app);
EditorMoveDirection c_editor_swap_preview_side(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(events, "[chrome]");
}
static void on_layout(AppData* app) {
    (void)app;
    g_string_append(events, "[layout changed]");
}
static void on_rebuilt(AppData* app) {
    (void)app;
    g_string_append(events, "[layout rebuilt]");
}

static const gchar* child_name(AppData* app, GtkWidget* w, GtkWidget* viewer, GtkWidget* editor) {
    (void)app;
    if (w == NULL) return "none";
    if (w == viewer) return "viewer";
    if (w == editor) return "editor";
    return "other";
}

static void state(AppData* app, GtkWidget* paned, GtkWidget* viewer, GtkWidget* editor, GString* s) {
    g_string_append_printf(s, "start %s end %s\n",
                           child_name(app, gtk_paned_get_start_child(GTK_PANED(paned)), viewer, editor),
                           child_name(app, gtk_paned_get_end_child(GTK_PANED(paned)), viewer, editor));
    for (gint i = 0; i < 3; i++) g_string_append_printf(s, "ws%d first %d\n", i, app->workspaces[i].editor_first);
    g_string_append_printf(s, "refs viewer %u editor %u held %d events %s\n", G_OBJECT(viewer)->ref_count,
                           G_OBJECT(editor)->ref_count, app_layout_held(app), events->str);
    g_string_truncate(events, 0);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
        app->num_workspaces = gtk_side_pick(4);
        for (gint i = 0; i < 3; i++) app->workspaces[i].editor_first = gtk_side_pick(2);
        app->current_ws = gtk_side_pick(app->num_workspaces + 2) - 1;
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 500, 300);
        GtkWidget* paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
        GtkWidget* viewer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        GtkWidget* editor = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        g_object_ref_sink(viewer);
        g_object_ref_sink(editor);
        if (gtk_side_pick(2)) {
            gtk_paned_set_start_child(GTK_PANED(paned), viewer);
            gtk_paned_set_end_child(GTK_PANED(paned), editor);
        } else {
            gtk_paned_set_start_child(GTK_PANED(paned), editor);
            gtk_paned_set_end_child(GTK_PANED(paned), viewer);
        }
        gint missing = gtk_side_pick(8);
        app->editor_paned = missing == 0 ? NULL : paned;
        app->viewer_box = missing == 1 ? NULL : viewer;
        app->editor_box = missing == 2 ? NULL : editor;
        gtk_window_set_child(GTK_WINDOW(win), paned);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 30);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "build ws %d of %d missing %d\n", app->current_ws, app->num_workspaces, missing);
        state(app, paned, viewer, editor, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(10);
            AppData* a = gtk_side_pick(12) == 0 ? NULL : app;
            g_string_append_printf(s, "step %d app %s: ", what, a ? "set" : "NULL");
            switch (what) {
            case 0:
                g_string_append_printf(s, "active %d", CALL(editor_swap_active)(a));
                break;
            case 1:
            case 2:
                g_string_append(s, "place");
                CALL(editor_swap_place)(a);
                break;
            case 3:
            case 4:
                g_string_append(s, "toggle");
                CALL(editor_swap_toggle)(a);
                break;
            case 5:
                g_string_append_printf(s, "preview side %d", CALL(editor_swap_preview_side)(a));
                break;
            case 6:
                app->current_ws = gtk_side_pick(app->num_workspaces + 2) - 1;
                g_string_append_printf(s, "current ws %d", app->current_ws);
                break;
            case 7: {
                gint k = gtk_side_pick(3);
                app->workspaces[k].editor_first = !app->workspaces[k].editor_first;
                g_string_append_printf(s, "ws %d flipped", k);
                break;
            }
            case 8: { /* the children swapped by hand */
                GtkWidget* a1 = gtk_paned_get_start_child(GTK_PANED(paned));
                GtkWidget* b1 = gtk_paned_get_end_child(GTK_PANED(paned));
                if (a1 != NULL && b1 != NULL) {
                    g_object_ref(a1);
                    g_object_ref(b1);
                    gtk_paned_set_start_child(GTK_PANED(paned), NULL);
                    gtk_paned_set_end_child(GTK_PANED(paned), NULL);
                    gtk_paned_set_start_child(GTK_PANED(paned), b1);
                    gtk_paned_set_end_child(GTK_PANED(paned), a1);
                    g_object_unref(a1);
                    g_object_unref(b1);
                }
                g_string_append(s, "swapped by hand");
                break;
            }
            default:
                app_layout_release(app);
                g_string_append(s, "layout released");
                break;
            }
            gtk_side_wait(win, 5);
            g_string_append_c(s, '\n');
            state(app, paned, viewer, editor, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        g_object_unref(viewer);
        g_object_unref(editor);
        gtk_side_wait(NULL, 10);
        app_events_free(app);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_swap", run);
}

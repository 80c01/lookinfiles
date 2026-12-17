/* Differential test of deep_search_preview (tools/rust_difftest.sh
 * src/search/deep_search_preview.c), on the frame of gtk_side.h, linked
 * with -Wl,--wrap=deep_search_list_view,--wrap=deep_search_list_count,
 * --wrap=deep_search_list_preview_selected: the results list is a list
 * view of the harness with a count it sets, and previewing its selected
 * result passes "/selected" (line 2) back as Space does.
 *
 * Each round: a window holding the viewer box (the preview notebook, a
 * Preview page first) and an editor notebook, a button elsewhere; the Deep
 * Search page (the list in a box) in either notebook or put aside, and its
 * DeepSearchPreview. Random steps: the page moved to the preview notebook,
 * the editor one, aside or into a box that is a page of either; the count of results; the focus on the results,
 * a row or elsewhere; the viewer box hidden or shown; a result previewed
 * (moved to or asked, NULL path too), several in a row without waiting (a
 * held key); cancel; a notebook's other page made current; a wait.
 * Compared after each step: the APP_EVENT_PREVIEW_PATH emitted (path,
 * line), the chrome and layout events, the selected result asked, the
 * preview request left, the viewer box shown, each notebook's current page,
 * deep_search_page_notebook(), the focus; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "search/deep_search_preview.h"
#include "core/app_events.h"
#include "search/deep_search_list.h"
#include "gtk_side.h"

DeepSearchPreview* c_deep_search_preview_new(AppData* app, GtkWidget* page, GtkWidget* list);
void c_deep_search_preview_free(DeepSearchPreview* dp);
void c_deep_search_preview_cancel(DeepSearchPreview* dp);
void c_deep_search_preview_result(DeepSearchPreview* dp, const gchar* path, gint line, gboolean asked);
GtkNotebook* c_deep_search_page_notebook(GtkWidget* page);
void c_deep_search_show_preview_panel(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    AppData* app;
    GtkWidget* editor; /* the other notebook */
    GtkWidget* page;   /* the Deep Search page (a ref) */
    GtkWidget* list;
    GtkWidget* view;
    GtkWidget* elsewhere;
    DeepSearchPreview* dp;
    guint count;
} World;

static World* world;
static GString* events;

GtkWidget* __wrap_deep_search_list_view(GtkWidget* list);
GtkWidget* __wrap_deep_search_list_view(GtkWidget* list) {
    return list == world->list ? world->view : NULL;
}

guint __wrap_deep_search_list_count(GtkWidget* list);
guint __wrap_deep_search_list_count(GtkWidget* list) {
    return list == world->list ? world->count : 0;
}

void __wrap_deep_search_list_preview_selected(GtkWidget* list);
void __wrap_deep_search_list_preview_selected(GtkWidget* list) {
    g_string_append_printf(events, "[selected %d]", list == world->list);
    if (world->count > 0) CALL(deep_search_preview_result)(world->dp, "/selected", 2, TRUE);
}

static void on_preview_path(AppData* app) {
    g_string_append_printf(events, "[preview %s %d]", app->preview_request_path, app->preview_request_line);
}
static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(events, "[chrome]");
}
static void on_layout_changed(AppData* app) {
    (void)app;
    g_string_append(events, "[layout changed]");
}
static void on_layout_rebuilt(AppData* app) {
    (void)app;
    g_string_append(events, "[layout rebuilt]");
}

static const gchar* name_of(World* w, GtkWidget* x) {
    if (x == NULL) return "none";
    if (x == w->view) return "view";
    if (gtk_widget_is_ancestor(x, w->view)) return "in view";
    if (x == w->elsewhere) return "elsewhere";
    if (x == w->app->notebook) return "preview nb";
    if (x == w->editor) return "editor nb";
    if (gtk_widget_is_ancestor(x, w->app->notebook)) return "in preview nb";
    if (gtk_widget_is_ancestor(x, w->editor)) return "in editor nb";
    return G_OBJECT_TYPE_NAME(x);
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GtkNotebook* nb = CALL(deep_search_page_notebook)(w->page);
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(w->win));
    return g_strdup_printf("events %s request %s viewer %d preview nb %d/%d editor nb %d/%d page in %s focus %s",
                           events->str, w->app->preview_request_path ? w->app->preview_request_path : "-",
                           gtk_widget_get_visible(w->app->viewer_box),
                           gtk_notebook_get_current_page(GTK_NOTEBOOK(w->app->notebook)),
                           gtk_notebook_get_n_pages(GTK_NOTEBOOK(w->app->notebook)),
                           gtk_notebook_get_current_page(GTK_NOTEBOOK(w->editor)),
                           gtk_notebook_get_n_pages(GTK_NOTEBOOK(w->editor)),
                           nb == NULL ? "none" : GTK_WIDGET(nb) == w->app->notebook ? "preview" : "editor",
                           name_of(w, focus));
}

static GtkWidget* filler(const gchar* text) {
    GtkWidget* b = gtk_button_new_with_label(text);
    return b;
}

/* The page out of its notebook or of the box holding it (kept by the world's ref) */
static void take_out(World* w) {
    GtkNotebook* nb = c_deep_search_page_notebook(w->page);
    if (nb != NULL) gtk_notebook_remove_page(nb, gtk_notebook_page_num(nb, w->page));
    GtkWidget* parent = gtk_widget_get_parent(w->page);
    if (parent != NULL && GTK_IS_BOX(parent)) {
        gtk_box_remove(GTK_BOX(parent), w->page);
        GtkWidget* nb2 = gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK);
        if (nb2 != NULL) gtk_notebook_remove_page(GTK_NOTEBOOK(nb2), gtk_notebook_page_num(GTK_NOTEBOOK(nb2), parent));
    }
}

/* The page inside a box, itself a page of nb (a split of the editor
 * panel): not a page of the notebook */
static void put_nested(World* w, GtkWidget* nb) {
    take_out(w);
    GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(holder), w->page);
    gint at = gtk_notebook_append_page(GTK_NOTEBOOK(nb), holder, gtk_label_new("Split"));
    gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), at);
}

static void put_in(World* w, GtkWidget* nb) {
    take_out(w);
    gint at = gtk_notebook_append_page(GTK_NOTEBOOK(nb), w->page, gtk_label_new("Deep Search"));
    if (gtk_side_pick(3) != 0) gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), at);
}

static const gchar* const PATHS[] = {"/tmp/a.txt", "/home/me/b c.md", "/x/ç.c", "", NULL};

static void run(guint rounds) {
    events = g_string_new(NULL);
    GtkSettings* gs = gtk_settings_get_default();
    g_object_set(gs, "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        world = &w;
        AppData* app = w.app = g_new0(AppData, 1);
        w.win = gtk_window_new();
        app->window = GTK_WINDOW(w.win);
        gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 600);
        GtkWidget* outer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        GtkWidget* hbox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_widget_set_vexpand(hbox, TRUE);
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->viewer_box, TRUE);
        app->notebook = gtk_notebook_new();
        gtk_widget_set_vexpand(app->notebook, TRUE);
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), filler("preview"), gtk_label_new("Preview"));
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), filler("other"), gtk_label_new("Other"));
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        w.editor = gtk_notebook_new();
        gtk_widget_set_hexpand(w.editor, TRUE);
        gtk_notebook_append_page(GTK_NOTEBOOK(w.editor), filler("editor"), gtk_label_new("Editor"));
        gtk_box_append(GTK_BOX(hbox), w.editor);
        gtk_box_append(GTK_BOX(hbox), app->viewer_box);
        w.elsewhere = filler("elsewhere");
        gtk_box_append(GTK_BOX(outer), w.elsewhere);
        gtk_box_append(GTK_BOX(outer), hbox);
        gtk_window_set_child(GTK_WINDOW(w.win), outer);

        w.page = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_VERTICAL, 0));
        w.list = gtk_scrolled_window_new();
        gtk_widget_set_vexpand(w.list, TRUE);
        GtkStringList* items = gtk_string_list_new((const gchar* const[]){"one", "two", "three", NULL});
        GtkListItemFactory* f = gtk_signal_list_item_factory_new();
        w.view = gtk_list_view_new(GTK_SELECTION_MODEL(gtk_single_selection_new(G_LIST_MODEL(items))), f);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.list), w.view);
        gtk_box_append(GTK_BOX(w.page), w.list);
        w.count = (guint)gtk_side_pick(3);

        app_events_subscribe(app, APP_EVENT_PREVIEW_PATH, on_preview_path);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout_changed);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_layout_rebuilt);

        gint start = gtk_side_pick(3);
        if (start == 0) put_in(&w, app->notebook);
        else if (start == 1) put_in(&w, w.editor);
        w.dp = CALL(deep_search_preview_new)(app, w.page, w.list);
        if (gtk_side_pick(4) == 0) gtk_widget_set_visible(app->viewer_box, FALSE);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "start %d count %u\n", start, w.count);
        gchar* state = state_of(&w);
        g_string_append(s, state);
        g_free(state);
        g_string_truncate(events, 0);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            gint what = gtk_side_pick(14);
            switch (what) {
            case 0:
            case 1: { /* the page moved */
                gint to = gtk_side_pick(5);
                g_string_append_printf(s, "move to %d", to);
                if (to == 0) put_in(&w, app->notebook);
                else if (to == 1) put_in(&w, w.editor);
                else if (to == 2) take_out(&w);
                else put_nested(&w, to == 3 ? w.editor : app->notebook);
                break;
            }
            case 2:
                w.count = (guint)gtk_side_pick(4);
                g_string_append_printf(s, "count %u", w.count);
                break;
            case 3:
            case 4: { /* the focus */
                gint k = gtk_side_pick(3);
                g_string_append_printf(s, "focus %d", k);
                if (k == 0) gtk_widget_grab_focus(w.view);
                else if (k == 1) gtk_widget_grab_focus(w.elsewhere);
                else {
                    GtkWidget* row = gtk_widget_get_first_child(w.view);
                    while (row != NULL && !gtk_widget_get_focusable(row)) row = gtk_widget_get_next_sibling(row);
                    if (row != NULL) gtk_widget_grab_focus(row);
                }
                break;
            }
            case 5: {
                gboolean v = gtk_side_pick(2);
                g_string_append_printf(s, "viewer %d", v);
                gtk_widget_set_visible(app->viewer_box, v);
                break;
            }
            case 6:
            case 7:
            case 8: { /* a result */
                const gchar* path = GTK_SIDE_SOME(PATHS);
                gint line = gtk_side_pick(4) - 1;
                gboolean asked = gtk_side_pick(4) == 0;
                g_string_append_printf(s, "result %s %d %d", path ? path : "NULL", line, asked);
                CALL(deep_search_preview_result)(w.dp, path, line, asked);
                CALL(deep_search_preview_result)(NULL, path, line, asked);
                break;
            }
            case 9: { /* a held key: several at once */
                gint n = 2 + gtk_side_pick(4);
                g_string_append_printf(s, "held %d", n);
                for (gint k = 0; k < n; k++) {
                    gchar* path = g_strdup_printf("/held/%d", k);
                    CALL(deep_search_preview_result)(w.dp, path, k, FALSE);
                    g_free(path);
                }
                break;
            }
            case 10:
                g_string_append(s, "cancel");
                CALL(deep_search_preview_cancel)(w.dp);
                CALL(deep_search_preview_cancel)(NULL);
                break;
            case 11: { /* another page of a notebook in front */
                GtkWidget* nb = gtk_side_pick(2) ? app->notebook : w.editor;
                gint n = gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb));
                gint k = gtk_side_pick(n);
                g_string_append_printf(s, "%s page %d", nb == app->notebook ? "preview" : "editor", k);
                gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), k);
                break;
            }
            case 12:
                g_string_append(s, "show panel");
                CALL(deep_search_show_preview_panel)(app);
                break;
            default:
                g_string_append(s, "wait");
                gtk_side_wait(w.win, 80);
                break;
            }
            gtk_side_settle(w.win);
            gtk_side_wait(w.win, 0);
            g_string_append_c(s, '\n');
            state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_truncate(events, 0);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        CALL(deep_search_preview_free)(w.dp);
        take_out(&w);
        gtk_window_destroy(GTK_WINDOW(w.win));
        g_object_unref(w.page);
        gtk_side_wait(NULL, 50);
        app_events_free(app);
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "deep_search_preview", run);
}

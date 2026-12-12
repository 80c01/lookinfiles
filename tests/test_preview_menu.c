/* Unit tests of preview_menu (rust/lookin/src/preview/preview_menu.rs): the
 * right-click menu of the Preview tab title lists only what applies (Copy
 * Name, Copy Git Relative Path in a work tree, Copy Path, Copy Value Path,
 * Tagbar and Minimap toggles with their check marks), its rows act and
 * close it; nothing is shown when nothing applies;
 * a page without a tab label gets none. Needs a display: skipped
 * without one. */
#include "preview/preview_menu.h"
#include "preview/preview_location.h"
#include "preview/preview_state.h"
#include "preview/preview_tagbar.h"
#include "widgets/minimap.h"
#include "display_test.h"

#include <string.h>

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* label;
} Fixture;

static void spin(void) {
    for (gint i = 0; i < 50; i++) g_main_context_iteration(NULL, FALSE);
}

static void setup(Fixture* f, gboolean minimap) {
    f->app = g_new0(AppData, 1);
    f->win = gtk_window_new();
    f->app->window = GTK_WINDOW(f->win);
    gtk_window_set_default_size(GTK_WINDOW(f->win), 600, 400);
    f->app->notebook = gtk_notebook_new();
    f->app->text_view = gtk_text_view_new();
    f->app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(f->app->text_view));
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), f->app->text_view);
    GtkWidget* page = preview_tagbar_wrap(f->app, sw, f->app->text_view);
    f->label = gtk_label_new("Preview");
    gtk_notebook_append_page(GTK_NOTEBOOK(f->app->notebook), page, f->label);
    gtk_window_set_child(GTK_WINDOW(f->win), f->app->notebook);
    if (minimap) minimap_viewer_new(f->app);
    gtk_window_present(GTK_WINDOW(f->win));
    spin();
    preview_menu_attach(f->app);
}

static void teardown(Fixture* f) {
    gtk_window_destroy(GTK_WINDOW(f->win));
    spin();
}

static GtkGesture* gesture_of(GtkWidget* label) {
    GListModel* list = gtk_widget_observe_controllers(label);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c)) found = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static GtkWidget* popover_of(Fixture* f) {
    for (GtkWidget* c = gtk_widget_get_first_child(f->label); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
}

/* Right click on the label: TRUE when a menu shows */
static gboolean right_click(Fixture* f) {
    GtkGesture* g = gesture_of(f->label);
    g_assert_nonnull(g);
    g_assert_cmpuint(gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(g)), ==, GDK_BUTTON_SECONDARY);
    GtkWidget* before = popover_of(f);
    if (before != NULL) gtk_popover_popdown(GTK_POPOVER(before));
    spin();
    g_signal_emit_by_name(g, "pressed", 1, 5.0, 5.0);
    spin();
    GtkWidget* pop = popover_of(f);
    return pop != NULL && gtk_widget_get_visible(pop);
}

static void collect(GtkWidget* w, GPtrArray* buttons, GString* rows) {
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_SEPARATOR(c)) {
            g_string_append(rows, "|---");
        } else if (GTK_IS_BUTTON(c)) {
            g_ptr_array_add(buttons, c);
            g_string_append(rows, "|");
            GtkWidget* row = gtk_button_get_child(GTK_BUTTON(c));
            for (GtkWidget* r = gtk_widget_get_first_child(row); r != NULL; r = gtk_widget_get_next_sibling(r)) {
                if (GTK_IS_LABEL(r)) {
                    g_string_append_printf(rows, "%s%s", gtk_widget_has_css_class(r, "shortcut-badge") ? " key " : "",
                                           gtk_label_get_text(GTK_LABEL(r)));
                } else {
                    g_string_append(rows, gtk_widget_get_opacity(r) > 0.5 ? "[x] " : "[ ] ");
                }
            }
        } else {
            collect(c, buttons, rows);
        }
    }
}

/* The menu's rows ("|Copy Name|---|[x] Tagbar key o"...) */
static gchar* rows_of(Fixture* f, GPtrArray* buttons) {
    GtkWidget* pop = popover_of(f);
    if (pop == NULL) return g_strdup("(none)");
    GString* rows = g_string_new(NULL);
    collect(pop, buttons, rows);
    return g_string_free(rows, FALSE);
}

static GtkWidget* button_named(GPtrArray* buttons, const gchar* name) {
    for (guint i = 0; i < buttons->len; i++) {
        GtkWidget* row = gtk_button_get_child(GTK_BUTTON(buttons->pdata[i]));
        for (GtkWidget* r = gtk_widget_get_first_child(row); r != NULL; r = gtk_widget_get_next_sibling(r)) {
            if (GTK_IS_LABEL(r) && strcmp(gtk_label_get_text(GTK_LABEL(r)), name) == 0) return buttons->pdata[i];
        }
    }
    g_assert_not_reached();
    return NULL;
}

static gchar* clipboard_text(Fixture* f) {
    GdkContentProvider* p = gdk_clipboard_get_content(gtk_widget_get_clipboard(f->win));
    if (p == NULL) return g_strdup("(none)");
    GValue v = G_VALUE_INIT;
    g_value_init(&v, G_TYPE_STRING);
    gchar* out = gdk_content_provider_get_value(p, &v, NULL) ? g_strdup(g_value_get_string(&v)) : g_strdup("(?)");
    g_value_unset(&v);
    return out;
}

static void click_row(Fixture* f, const gchar* name) {
    GPtrArray* buttons = g_ptr_array_new();
    g_free(rows_of(f, buttons));
    GtkWidget* pop = popover_of(f);
    g_signal_emit_by_name(button_named(buttons, name), "clicked");
    /* The menu closed */
    g_assert_false(gtk_widget_get_visible(pop));
    g_ptr_array_free(buttons, TRUE);
    spin();
}

static void set_headings(Fixture* f) {
    GtkTextBuffer* b = f->app->buffer;
    gtk_text_buffer_create_tag(b, "md_h1", NULL);
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(b, &end);
    gtk_text_buffer_insert_with_tags_by_name(b, &end, "Heading\n", -1, "md_h1", NULL);
    gtk_text_buffer_get_end_iter(b, &end);
    gtk_text_buffer_insert(b, &end, "{ \"a\": 1 }\n", -1);
}

static void test_items(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, TRUE);
    gchar* cwd = g_get_current_dir();
    gchar* repo_file = g_build_filename(cwd, "src", "main.c", NULL);
    preview_state_set_file(f.app, repo_file, "main.c");
    set_headings(&f);
    PreviewDoc* doc = preview_doc_new();
    preview_doc_add_path(doc, 0, "$.a");
    preview_location_shown(f.app, doc, repo_file);
    preview_doc_free(doc);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(f.app->buffer, &it);
    gtk_text_buffer_place_cursor(f.app->buffer, &it);
    g_assert_true(right_click(&f));
    GPtrArray* buttons = g_ptr_array_new();
    gchar* rows = rows_of(&f, buttons);
    gboolean minimap_on = minimap_viewer_enabled(f.app);
    gchar* want = g_strdup_printf("|Copy Name|Copy Git Relative Path|Copy Path|Copy Value Path key y|---"
                                  "|[ ] Tagbar key o|%s Minimap",
                                  minimap_on ? "[x]" : "[ ]");
    g_assert_cmpstr(rows, ==, want);
    g_free(want);
    g_free(rows);
    g_ptr_array_free(buttons, TRUE);
    g_assert_true(gtk_widget_get_visible(popover_of(&f)));
    /* Each row does its action, the menu closed */
    click_row(&f, "Copy Path");
    gchar* clip = clipboard_text(&f);
    g_assert_cmpstr(clip, ==, repo_file);
    g_free(clip);
    g_assert_true(right_click(&f));
    click_row(&f, "Copy Name");
    clip = clipboard_text(&f);
    g_assert_cmpstr(clip, ==, "main.c");
    g_free(clip);
    g_assert_true(right_click(&f));
    click_row(&f, "Copy Git Relative Path");
    clip = clipboard_text(&f);
    g_assert_cmpstr(clip, ==, "src/main.c");
    g_free(clip);
    g_assert_true(right_click(&f));
    click_row(&f, "Copy Value Path");
    clip = clipboard_text(&f);
    g_assert_cmpstr(clip, ==, "$.a");
    g_free(clip);
    g_assert_true(right_click(&f));
    click_row(&f, "Tagbar");
    g_assert_true(preview_tagbar_shown(f.app));
    g_assert_true(right_click(&f));
    click_row(&f, "Minimap");
    g_assert_cmpint(minimap_viewer_enabled(f.app), ==, !minimap_on);
    /* The toggles marked as they are now */
    g_assert_true(right_click(&f));
    buttons = g_ptr_array_new();
    rows = rows_of(&f, buttons);
    g_assert_nonnull(strstr(rows, "|[x] Tagbar key o"));
    g_assert_nonnull(strstr(rows, minimap_on ? "|[ ] Minimap" : "|[x] Minimap"));
    g_free(rows);
    g_ptr_array_free(buttons, TRUE);
    g_free(repo_file);
    g_free(cwd);
    teardown(&f);
}

static void test_some_items(void) {
    if (no_display()) return;
    Fixture f;
    /* Outside a work tree, no value path, no headings, no minimap */
    setup(&f, FALSE);
    preview_state_set_file(f.app, "/tmp/plain.txt", "plain.txt");
    g_assert_true(right_click(&f));
    GPtrArray* buttons = g_ptr_array_new();
    gchar* rows = rows_of(&f, buttons);
    g_assert_cmpstr(rows, ==, "|Copy Name|Copy Path");
    g_free(rows);
    g_ptr_array_free(buttons, TRUE);
    teardown(&f);

    /* No file: the toggles only, without a line before them */
    setup(&f, TRUE);
    g_assert_true(right_click(&f));
    buttons = g_ptr_array_new();
    rows = rows_of(&f, buttons);
    g_assert_true(g_str_has_prefix(rows, "|[") && g_str_has_suffix(rows, " Minimap"));
    g_free(rows);
    g_ptr_array_free(buttons, TRUE);
    teardown(&f);

    /* A file and the minimap, no headings: the line before the toggle */
    setup(&f, TRUE);
    preview_state_set_file(f.app, "/tmp/plain.txt", "plain.txt");
    g_assert_true(right_click(&f));
    buttons = g_ptr_array_new();
    rows = rows_of(&f, buttons);
    g_assert_true(g_str_has_prefix(rows, "|Copy Name|Copy Path|---|[") && g_str_has_suffix(rows, " Minimap"));
    g_free(rows);
    g_ptr_array_free(buttons, TRUE);
    teardown(&f);

    /* Nothing applies: no menu */
    setup(&f, FALSE);
    g_assert_false(right_click(&f));
    g_assert_null(popover_of(&f));
    teardown(&f);
}

static void test_no_label(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    app->notebook = gtk_notebook_new();
    g_object_ref_sink(app->notebook);
    /* A page added without a tab label (none until the notebook is
     * shown): nothing attached, nothing broken */
    GtkWidget* page = gtk_label_new("page");
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), page, NULL);
    g_assert_null(gtk_notebook_get_tab_label(GTK_NOTEBOOK(app->notebook), page));
    preview_menu_attach(app);
    g_assert_null(gtk_notebook_get_tab_label(GTK_NOTEBOOK(app->notebook), page));
    g_object_unref(app->notebook);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preview_menu/items", test_items);
    g_test_add_func("/preview_menu/some_items", test_some_items);
    g_test_add_func("/preview_menu/no_label", test_no_label);
    return g_test_run();
}

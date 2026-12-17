/* Unit tests of notes_search (rust/lookin/src/notes/notes_search.rs): the
 * area's exclusions and the Canvas page's name, a note's file described as
 * its note (title, notebook, icon from the file name or the path), a file
 * that is no note left alone by describe() and open(), a file of a Canvas
 * note opened, no manager. */
#include "notes/notes_search.h"
#include "notes/notes_store.h"

static void test_area(void) {
    const SearchArea* a = notes_search_area();
    g_assert_true(a == notes_search_area());
    g_assert_cmpstr(a->exclude, ==, ".trash/, notes.xml");
    g_assert_cmpstr(a->xml_name, ==, "page.xml");
    g_assert_nonnull(a->describe);
    g_assert_nonnull(a->open);
}

static void test_describe(void) {
    const SearchArea* a = notes_search_area();
    NotesManager* m = g_new0(NotesManager, 1);
    m->root = g_strdup("/n");
    NotebookItem* nb = notebook_item_new("Work", "book", "/n/Work");
    nb->notes = g_list_append(nb->notes, note_item_new("Plan.md", "Plan <1>", "/n/Work/Plan.md", NOTE_TYPE_MARKDOWN));
    nb->notes = g_list_append(nb->notes, note_item_new(NULL, "Board", "/n/Work/Board.canvas", NOTE_TYPE_CANVAS));
    m->notebooks = g_list_append(m->notebooks, nb);
    AppData* app = g_new0(AppData, 1);
    app->notes_mgr = m;
    gchar *title = NULL, *detail = NULL, *icon = NULL;
    g_assert_true(a->describe(app, "/n/Work/Plan.md", &title, &detail, &icon));
    g_assert_cmpstr(title, ==, "Plan <1>");
    g_assert_cmpstr(detail, ==, "Work");
    g_assert_cmpstr(icon, ==, "Plan.md");
    g_free(title);
    g_free(detail);
    g_free(icon);
    g_assert_true(a->describe(app, "/n/Work/Board.canvas", &title, &detail, &icon));
    g_assert_cmpstr(icon, ==, "/n/Work/Board.canvas"); /* no file name: the path */
    g_free(title);
    g_free(detail);
    g_free(icon);
    title = (gchar*)"unset";
    g_assert_false(a->describe(app, "/n/Work", &title, &detail, &icon));
    g_assert_false(a->describe(app, "/elsewhere.md", &title, &detail, &icon));
    g_assert_false(a->open(app, "/elsewhere.md", 3, 0));
    /* a Canvas note opens in its view (none here: no editor notebook) */
    g_assert_true(a->open(app, "/n/Work/Board.canvas/page.xml", 3, 0));
    g_assert_cmpstr(title, ==, "unset");
    app->notes_mgr = NULL;
    g_assert_false(a->describe(app, "/n/Work/Plan.md", &title, &detail, &icon));
    g_assert_false(a->open(app, "/n/Work/Plan.md", 3, 0));
    g_free(app);
    notes_store_free(m);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/notes_search/area", test_area);
    g_test_add_func("/notes_search/describe", test_describe);
    return g_test_run();
}

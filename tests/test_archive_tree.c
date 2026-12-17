/* Unit tests of archive_tree (rust/lookin/src/explorer/archive_tree.rs):
 * archive rows made like file_list makes them in an explorer tree of a
 * window, the tree's "row-toggled" handled by
 * archive_tree_handle_row_toggled(). Listing (folders first, names without
 * case, folders made from the files' paths, unsafe names cleaned or dropped, empty
 * folders, the entry paths as stored), an archive collapsed then opened
 * again, collapsed or removed while listing, unreadable, empty and too
 * large archives; resolving an entry (extracted in the background, the
 * selection signalled again, then the cached copy; an error in the buffer;
 * not for other rows). Needs a display: skipped without one. */
#include "explorer/archive_tree.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "zip_builder.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <stdlib.h>

static gchar* root;
static AppData* app;
static ExplorerTree* tree;
static GtkWidget* win;
static gint selections;

static void on_toggled(ExplorerTree* t, ExplorerRow* row, gboolean expanded, gpointer data) {
    (void)t;
    (void)data;
    archive_tree_handle_row_toggled(app, row, expanded);
}

static void on_selection(ExplorerTree* t, gpointer data) {
    (void)t;
    (void)data;
    selections++;
}

static void wait_ms(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* Spin until cond holds, up to 5 s: the extraction runs late on a loaded
 * machine */
#define WAIT_FOR(cond)                                                     \
    do {                                                                   \
        gint64 end_ = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;         \
        while (!(cond) && g_get_monotonic_time() < end_) wait_ms(10);      \
    } while (0)

static gboolean busy(ExplorerRow* row) {
    return g_object_get_data(G_OBJECT(row), "arc-loading") != NULL;
}

static void wait_listed(ExplorerRow* row) {
    for (gint i = 0; i < 500 && busy(row); i++) wait_ms(10);
    g_assert_false(busy(row));
    wait_ms(20);
}

static gchar* at(const gchar* name) {
    return g_build_filename(root, name, NULL);
}

static void write_zip(const gchar* name, ZipBuilder* zb) {
    GBytes* b = zip_builder_finish(zb);
    gchar* p = at(name);
    g_file_set_contents(p, g_bytes_get_data(b, NULL), (gssize)g_bytes_get_size(b), NULL);
    g_free(p);
    g_bytes_unref(b);
}

static void setup(void) {
    app = g_new0(AppData, 1);
    tree = explorer_tree_new();
    app->tree = tree;
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 400, 600);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(tree));
    gtk_window_set_child(GTK_WINDOW(win), scroll);
    gtk_window_present(GTK_WINDOW(win));
    g_signal_connect(tree, "row-toggled", G_CALLBACK(on_toggled), NULL);
    g_signal_connect(tree, "selection-changed", G_CALLBACK(on_selection), NULL);
    selections = 0;
}

static void teardown(void) {
    wait_ms(50);
    gtk_window_destroy(GTK_WINDOW(win));
    g_object_unref(tree);
    if (app->buffer != NULL) g_object_unref(app->buffer);
    g_free(app);
}

/* As file_list makes it: a container "file" row, not loaded, "..." */
static ExplorerRow* add_archive(const gchar* name) {
    gchar* path = at(name);
    ExplorerRow* row = explorer_row_append_container(explorer_tree_get_root(tree), "file", name, name, path);
    explorer_row_set_loaded(row, FALSE);
    explorer_row_append(row, "-", "", "...", "");
    g_free(path);
    return row;
}

/* The rows under row: "type label [path after '!/'] *loaded ~glyph" */
static void dump(GString* s, ExplorerRow* row, gint depth) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        const gchar* bang = strstr(c->path, "!/");
        g_string_append_printf(s, "%*s%s '%s'", depth * 2, "", c->type, c->label);
        if (bang != NULL) g_string_append_printf(s, " %s", bang + 2);
        if (c->loaded && explorer_row_is(c, "arc_dir")) g_string_append(s, " *");
        if (c->glyph != NULL && c->glyph[0] != '\0') g_string_append_printf(s, " ~%s", c->glyph);
        g_string_append_c(s, '\n');
        dump(s, c, depth + 1);
    }
}

static gchar* rows(ExplorerRow* row) {
    GString* s = g_string_new(NULL);
    dump(s, row, 0);
    return g_string_free(s, FALSE);
}

static void assert_rows(ExplorerRow* row, const gchar* want) {
    gchar* got = rows(row);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
}

static ExplorerRow* find(ExplorerRow* row, const gchar* name) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        if (g_str_equal(c->name, name)) return c;
        ExplorerRow* in = find(c, name);
        if (in != NULL) return in;
    }
    return NULL;
}

static const gchar* const MAIN_ROWS =
    "arc_dir 'Alpha' Alpha * ~folder\n"
    "  - '  (empty)'\n"
    "arc_dir 'docs' docs * ~folder\n"
    "  arc_dir 'sub' docs/sub * ~folder\n"
    "    arc_file 'deep.c' docs/sub/deep.c\n"
    "  arc_file 'double.txt' docs//double.txt\n"
    "  arc_file 'readme.txt' docs/readme.txt\n"
    "arc_dir 'dot' dot * ~folder\n"
    "  arc_file 'x' ./dot/x\n"
    "arc_dir 'empty' empty * ~folder\n"
    "  - '  (empty)'\n"
    "arc_dir 'zeta' zeta * ~folder\n"
    "  arc_file 'a' zeta/a\n"
    "arc_file 'abs.txt' /abs.txt\n"
    "arc_file 'alpha.txt' alpha.txt\n"
    "arc_file 'b.txt' b.txt\n"
    "arc_file 'B.txt' B.txt\n"
    "arc_file 'top.md' top.md\n";

static void make_main(const gchar* name) {
    ZipBuilder* zb = zip_builder_new(FALSE);
    zip_builder_add(zb, "docs/readme.txt", "hello archive\n", TRUE);
    zip_builder_add(zb, "docs/sub/deep.c", "int x;\n", FALSE);
    zip_builder_add(zb, "top.md", "# top\n", FALSE);
    zip_builder_add(zb, "b.txt", "lower\n", TRUE);
    zip_builder_add(zb, "B.txt", "upper\n", FALSE);
    zip_builder_add(zb, "empty/", "", FALSE);
    zip_builder_add(zb, "docs/", "", FALSE);
    zip_builder_add(zb, "../evil.txt", "evil\n", FALSE);
    zip_builder_add(zb, "./dot/x", "dot\n", FALSE);
    zip_builder_add(zb, "/abs.txt", "abs\n", FALSE);
    zip_builder_add(zb, "zeta/a", "za\n", FALSE);
    zip_builder_add(zb, "Alpha/", "", FALSE);
    zip_builder_add(zb, "alpha.txt", "al\n", FALSE);
    zip_builder_add(zb, "docs//double.txt", "dd\n", FALSE);
    write_zip(name, zb);
}

static void test_kinds(void) {
    if (no_display()) return;
    setup();
    make_main("k.zip");
    ExplorerRow* arc = add_archive("k.zip");
    ExplorerRow* top = explorer_tree_get_root(tree);
    ExplorerRow* plain = explorer_row_append(top, "file", "plain.zip", "plain.zip", "/x/plain.zip");
    ExplorerRow* dir = explorer_row_append_container(top, "dir", "d", "d", root);
    g_assert_true(archive_tree_row_is_archive(arc));
    g_assert_false(archive_tree_row_is_archive(plain)); /* no children */
    g_assert_false(archive_tree_row_is_archive(dir));
    g_assert_false(archive_tree_row_is_archive(NULL));
    g_assert_false(archive_tree_is_entry(arc));
    g_assert_false(archive_tree_handle_row_toggled(app, plain, TRUE));
    g_assert_false(archive_tree_handle_row_toggled(app, dir, TRUE));
    explorer_tree_set_expanded(tree, arc, TRUE);
    wait_listed(arc);
    ExplorerRow* docs = find(arc, "docs");
    ExplorerRow* readme = find(arc, "readme.txt");
    g_assert_true(archive_tree_is_entry(docs));
    g_assert_true(archive_tree_is_entry(readme));
    g_assert_false(archive_tree_row_is_archive(readme));
    /* An archive folder: handled, nothing to list */
    g_assert_true(archive_tree_handle_row_toggled(app, docs, TRUE));
    g_assert_true(archive_tree_handle_row_toggled(app, docs, FALSE));
    g_assert_cmpuint(explorer_row_n_children(docs), ==, 3);
    /* An entry is no archive: not handled */
    g_assert_false(archive_tree_handle_row_toggled(app, readme, TRUE));
    teardown();
}

static void test_listing(void) {
    if (no_display()) return;
    setup();
    make_main("m.zip");
    ExplorerRow* arc = add_archive("m.zip");
    /* Listed only while expanded: the placeholder reused */
    g_assert_true(archive_tree_handle_row_toggled(app, arc, TRUE));
    assert_rows(arc, "- '  (reading...)'\n");
    wait_listed(arc);
    assert_rows(arc, "- '  (reading...)'\n");
    g_assert_false(arc->loaded);
    explorer_tree_set_expanded(tree, arc, TRUE);
    wait_listed(arc);
    assert_rows(arc, MAIN_ROWS);
    g_assert_true(arc->loaded);
    g_assert_true(explorer_tree_is_expanded(tree, arc));
    /* Loaded: expanding again lists nothing */
    g_assert_true(archive_tree_handle_row_toggled(app, arc, TRUE));
    g_assert_false(busy(arc));
    /* Collapsed: the entries dropped, read again next time */
    explorer_tree_set_expanded(tree, arc, FALSE);
    assert_rows(arc, "- '...'\n");
    g_assert_false(arc->loaded);
    gchar* p = at("m.zip");
    ZipBuilder* zb = zip_builder_new(FALSE);
    zip_builder_add(zb, "only.txt", "o\n", FALSE);
    zip_builder_add(zb, "e1/", "", FALSE);
    zip_builder_add(zb, "e2/sub/", "", FALSE);
    write_zip("m.zip", zb);
    explorer_tree_set_expanded(tree, arc, TRUE);
    wait_listed(arc);
    assert_rows(arc, "arc_dir 'e1' e1 * ~folder\n"
                     "  - '  (empty)'\n"
                     "arc_dir 'e2' e2 * ~folder\n"
                     "  arc_dir 'sub' e2/sub * ~folder\n"
                     "    - '  (empty)'\n"
                     "arc_file 'only.txt' only.txt\n");
    /* Collapsed while listing: kept as it is, then listed */
    explorer_tree_set_expanded(tree, arc, FALSE);
    explorer_tree_set_expanded(tree, arc, TRUE);
    explorer_tree_set_expanded(tree, arc, FALSE);
    g_assert_true(busy(arc));
    assert_rows(arc, "- '  (reading...)'\n");
    explorer_tree_set_expanded(tree, arc, TRUE);
    wait_listed(arc);
    g_assert_cmpuint(explorer_row_n_children(arc), ==, 3);
    /* Several rows at the start: one note left, the others removed */
    explorer_tree_set_expanded(tree, arc, FALSE);
    explorer_row_remove_children(arc);
    explorer_row_append(arc, "x", "x", "x", "");
    explorer_row_append(arc, "y", "y", "y", "");
    explorer_row_set_loaded(arc, FALSE);
    archive_tree_handle_row_toggled(app, arc, TRUE);
    assert_rows(arc, "- '  (reading...)'\n");
    wait_listed(arc);
    g_free(p);
    teardown();
}

static void test_errors(void) {
    if (no_display()) return;
    setup();
    gchar* bad = at("bad.zip");
    g_file_set_contents(bad, "PK\3\4 not a zip at all", -1, NULL);
    write_zip("none.zip", zip_builder_new(FALSE));
    ZipBuilder* zb = zip_builder_new(FALSE);
    for (guint i = 0; i < 20002; i++) {
        gchar* n = g_strdup_printf("f%05u", i);
        zip_builder_add(zb, n, "", FALSE);
        g_free(n);
    }
    write_zip("many.zip", zb);
    ExplorerRow* b = add_archive("bad.zip");
    ExplorerRow* missing = add_archive("missing.zip");
    ExplorerRow* none = add_archive("none.zip");
    ExplorerRow* many = add_archive("many.zip");
    explorer_tree_set_expanded(tree, b, TRUE);
    explorer_tree_set_expanded(tree, missing, TRUE);
    explorer_tree_set_expanded(tree, none, TRUE);
    explorer_tree_set_expanded(tree, many, TRUE);
    wait_listed(b);
    wait_listed(missing);
    wait_listed(none);
    wait_listed(many);
    gchar* label = rows(b);
    g_assert_true(g_str_has_prefix(label, "- '  (") && g_str_has_suffix(label, ")'\n"));
    g_assert_null(strstr(label, "reading"));
    g_free(label);
    g_assert_false(b->loaded); /* read again next time */
    /* Read again while expanded: its note reused (the selection kept) */
    ExplorerRow* note = explorer_row_child(b, 0);
    g_assert_true(explorer_tree_select(tree, note));
    g_assert_true(archive_tree_handle_row_toggled(app, b, TRUE));
    g_assert_true(explorer_tree_get_selected(tree) == note);
    g_assert_cmpstr(note->label, ==, "  (reading...)");
    wait_listed(b);
    gchar* want = g_strdup_printf("- '  (Error opening file %s/missing.zip: No such file or directory)'\n", root);
    assert_rows(missing, want);
    g_free(want);
    assert_rows(none, "- '  (empty)'\n");
    g_assert_true(none->loaded);
    g_assert_cmpuint(explorer_row_n_children(many), ==, 20001);
    ExplorerRow* last = explorer_row_child(many, 20000);
    g_assert_cmpstr(last->label, ==, "  (more entries not shown)");
    g_assert_cmpstr(explorer_row_child(many, 19999)->name, ==, "f19999");
    /* Removed while listing: nothing added */
    ExplorerRow* gone = add_archive("none.zip");
    g_object_ref(gone);
    explorer_tree_set_expanded(tree, gone, TRUE);
    explorer_row_remove(gone);
    wait_listed(gone);
    assert_rows(gone, "- '  (reading...)'\n");
    g_object_unref(gone);
    g_free(bad);
    teardown();
}

static gchar* contents(const gchar* path) {
    gchar* text = NULL;
    g_file_get_contents(path, &text, NULL, NULL);
    return text;
}

static gboolean buffer_starts(const gchar* prefix) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(app->buffer, &a, &b);
    gchar* shown = gtk_text_buffer_get_text(app->buffer, &a, &b, FALSE);
    gboolean yes = g_str_has_prefix(shown, prefix);
    g_free(shown);
    return yes;
}

/* Resolved once extracted (NULL while in flight) */
static gboolean resolved(ExplorerRow* row) {
    gchar* path = archive_tree_resolve(app, row);
    g_free(path);
    return path != NULL;
}

static void test_resolve(void) {
    if (no_display()) return;
    setup();
    app->buffer = gtk_text_buffer_new(NULL);
    make_main("r.zip");
    ExplorerRow* arc = add_archive("r.zip");
    explorer_tree_set_expanded(tree, arc, TRUE);
    wait_listed(arc);
    ExplorerRow* readme = find(arc, "readme.txt");
    ExplorerRow* deep = find(arc, "deep.c");
    explorer_tree_set_expanded(tree, find(arc, "docs"), TRUE);
    explorer_tree_set_expanded(tree, find(arc, "zeta"), TRUE);
    wait_ms(30);
    /* Selected: extracted, the selection signalled again */
    g_assert_true(explorer_tree_select(tree, readme));
    selections = 0;
    g_assert_null(archive_tree_resolve(app, readme));
    /* In flight: NULL, not extracted twice; on a loaded machine the thread
     * may already be done, then the cached path */
    gchar* again = archive_tree_resolve(app, readme);
    g_assert_true(again == NULL || g_str_has_suffix(again, "/docs/readme.txt"));
    g_free(again);
    WAIT_FOR(selections == 1);
    wait_ms(50);
    g_assert_cmpint(selections, ==, 1);
    gchar* cached = archive_tree_resolve(app, readme);
    g_assert_nonnull(cached);
    g_assert_true(g_str_has_suffix(cached, "/docs/readme.txt"));
    gchar* text = contents(cached);
    g_assert_cmpstr(text, ==, "hello archive\n");
    g_free(text);
    g_free(cached);
    /* Not selected: extracted, no signal */
    selections = 0;
    g_assert_null(archive_tree_resolve(app, deep));
    WAIT_FOR(resolved(deep));
    g_assert_cmpint(selections, ==, 0);
    cached = archive_tree_resolve(app, deep);
    text = contents(cached);
    g_assert_cmpstr(text, ==, "int x;\n");
    g_free(text);
    g_free(cached);
    /* Other rows: nothing, even selected */
    gtk_text_buffer_set_text(app->buffer, "kept", -1);
    g_assert_true(explorer_tree_select(tree, find(arc, "docs")));
    selections = 0;
    g_assert_null(archive_tree_resolve(app, find(arc, "docs")));
    wait_ms(300);
    g_assert_cmpint(selections, ==, 0);
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(app->buffer, &a, &b);
    gchar* shown = gtk_text_buffer_get_text(app->buffer, &a, &b, FALSE);
    g_assert_cmpstr(shown, ==, "kept");
    g_free(shown);
    g_assert_null(archive_tree_resolve(app, arc));
    /* The archive spoiled: the error in the buffer when selected */
    gchar* p = at("r.zip");
    g_file_set_contents(p, "spoiled", -1, NULL);
    ExplorerRow* top = find(arc, "top.md");
    g_assert_true(explorer_tree_select(tree, top));
    selections = 0;
    g_assert_null(archive_tree_resolve(app, top));
    WAIT_FOR(buffer_starts("top.md\n\nCannot show this entry: "));
    g_assert_cmpint(selections, ==, 0);
    gtk_text_buffer_get_bounds(app->buffer, &a, &b);
    shown = gtk_text_buffer_get_text(app->buffer, &a, &b, FALSE);
    g_assert_true(g_str_has_prefix(shown, "top.md\n\nCannot show this entry: "));
    g_free(shown);
    /* Failed, so no longer in flight: tried (and failing) again */
    make_main("r.zip");
    gchar* ghost_path = g_strdup_printf("%s!/ghost.txt", arc->path);
    ExplorerRow* ghost = explorer_row_append(arc, "arc_file", "ghost.txt", "ghost.txt", ghost_path);
    g_free(ghost_path);
    g_assert_true(explorer_tree_select(tree, ghost));
    for (gint i = 0; i < 2; i++) {
        gtk_text_buffer_set_text(app->buffer, "kept", -1);
        g_assert_null(archive_tree_resolve(app, ghost));
        WAIT_FOR(buffer_starts("ghost.txt\n\nCannot show this entry: "));
        gtk_text_buffer_get_bounds(app->buffer, &a, &b);
        shown = gtk_text_buffer_get_text(app->buffer, &a, &b, FALSE);
        g_assert_true(g_str_has_prefix(shown, "ghost.txt\n\nCannot show this entry: "));
        g_free(shown);
    }
    g_file_set_contents(p, "spoiled", -1, NULL);
    /* Not selected, no buffer: nothing shown */
    gtk_text_buffer_set_text(app->buffer, "kept", -1);
    g_assert_null(archive_tree_resolve(app, find(arc, "x")));
    wait_ms(300);
    gtk_text_buffer_get_bounds(app->buffer, &a, &b);
    shown = gtk_text_buffer_get_text(app->buffer, &a, &b, FALSE);
    g_assert_cmpstr(shown, ==, "kept");
    g_free(shown);
    g_clear_object(&app->buffer);
    ExplorerRow* za = find(arc, "a");
    g_assert_true(explorer_tree_select(tree, za));
    g_assert_null(archive_tree_resolve(app, za));
    wait_ms(300);
    g_free(p);
    teardown();
}

int main(int argc, char** argv) {
    root = g_dir_make_tmp("test-archive-tree-XXXXXX", NULL);
    gchar* cache = g_build_filename(root, "cache", NULL);
    g_setenv("XDG_CACHE_HOME", cache, TRUE);
    g_free(cache);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/archive_tree/kinds", test_kinds);
    g_test_add_func("/archive_tree/listing", test_listing);
    g_test_add_func("/archive_tree/errors", test_errors);
    g_test_add_func("/archive_tree/resolve", test_resolve);
    gint rc = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", root);
    if (system(cmd) != 0) g_printerr("cannot remove %s\n", root);
    g_free(cmd);
    return rc;
}

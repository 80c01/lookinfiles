/* Unit tests of dir_preview (rust/lookin/src/preview/dir_preview.rs) on
 * folders of the test: the overview of a folder (title, path, totals,
 * kinds, the git branch with the explorer's counts, the table with sizes,
 * dates and git letters, hidden entries left out or shown, the sort), a
 * README under it (Markdown rendered, plain text, cut at PREVIEW_BYTES),
 * an empty, an unreadable and a missing folder, more than 200 entries, a
 * Maildir's message table, the cached overview shown at once and kept when
 * nothing changed (redrawn when the folder changed), a second folder
 * cancelling the first; the buttons over the view (shown with an
 * overview, hidden by other text or another buffer, the Search and Disk
 * Usage tabs opened on the folder). The worker's end is polled (5 s at
 * most). Needs a display: skipped without one. */
#include "preview/dir_preview.h"
#include "git/git_state.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>
#include <utime.h>

typedef struct {
    GtkWidget* win;
    GtkWidget* view;
    AppData* app;
    gchar* dir;
} World;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The job done: no one but the app holds the preview's cancellable */
static void wait_job(World* w) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        GCancellable* c = w->app->preview_cancellable;
        if (c == NULL || G_OBJECT(c)->ref_count == 1) break;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_true(w->app->preview_cancellable == NULL || G_OBJECT(w->app->preview_cancellable)->ref_count == 1);
    spin(10);
}

static World world_new(void) {
    World w = { 0 };
    g_setenv("LANGUAGE", "C", TRUE);
    w.dir = g_dir_make_tmp("test-dir-preview-XXXXXX", NULL);
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 800, 600);
    w.view = gtk_text_view_new();
    w.app = g_new0(AppData, 1);
    w.app->text_view = w.view;
    w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), w.view);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), dir_preview_wrap(w.app, sw));
    w.app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    w.app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), gtk_label_new("preview"), NULL);
    gtk_box_append(GTK_BOX(w.app->viewer_box), w.app->notebook);
    gtk_box_append(GTK_BOX(box), w.app->viewer_box);
    gtk_window_set_child(GTK_WINDOW(w.win), box);
    gtk_window_present(GTK_WINDOW(w.win));
    spin(50);
    return w;
}

static void world_free(World* w) {
    if (w->app->preview_cancellable != NULL) {
        g_cancellable_cancel(w->app->preview_cancellable);
        wait_job(w);
        g_clear_object(&w->app->preview_cancellable);
    }
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
    if (w->app->git_state != NULL) git_state_free(w->app->git_state);
    g_free(w->app);
    gchar* argv[] = { "chmod", "-R", "u+rwx", w->dir, NULL };
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    gchar* rm[] = { "rm", "-rf", w->dir, NULL };
    g_spawn_sync(NULL, rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(w->dir);
}

static gchar* make(World* w, const gchar* rel, const gchar* text, gint64 mtime) {
    gchar* path = g_build_filename(w->dir, rel, NULL);
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0755);
    g_free(parent);
    if (text != NULL) {
        g_assert_true(g_file_set_contents(path, text, -1, NULL));
    } else {
        g_mkdir_with_parents(path, 0755);
    }
    if (mtime > 0) {
        struct utimbuf ut = { (time_t)mtime, (time_t)mtime };
        utime(path, &ut);
    }
    return path;
}

static gchar* text_of(World* w) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(w->app->buffer, &a, &b);
    return gtk_text_buffer_get_slice(w->app->buffer, &a, &b, TRUE); /* paintables as U+FFFC: offsets kept */
}

static void show(World* w, const gchar* path) {
    gchar* name = g_path_get_basename(path);
    dir_preview_show(w->app, name, path);
    g_free(name);
}

static GtkWidget* buttons(World* w) {
    return g_object_get_data(G_OBJECT(w->view), "lookin-dir-buttons");
}

/* The text of line n (from 0) of the buffer */
static gchar* line(World* w, gint n) {
    gchar* t = text_of(w);
    gchar** lines = g_strsplit(t, "\n", -1);
    gchar* out = n < (gint)g_strv_length(lines) ? g_strdup(lines[n]) : NULL;
    g_strfreev(lines);
    g_free(t);
    return out;
}

static gboolean has_tag_at(World* w, const gchar* text, const gchar* tag) {
    gchar* t = text_of(w);
    const gchar* at = strstr(t, text);
    gboolean found = FALSE;
    if (at != NULL) {
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_offset(w->app->buffer, &it, (gint)g_utf8_pointer_to_offset(t, at));
        GtkTextTag* tt = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(w->app->buffer), tag);
        found = tt != NULL && gtk_text_iter_has_tag(&it, tt);
    }
    g_free(t);
    return found;
}

#define OLD 946684800 /* 2000-01-01 */

static void test_overview(void) {
    if (no_display()) return;
    World w = world_new();
    gchar* top = make(&w, "proj", NULL, 0);
    g_free(make(&w, "proj/b.txt", "hello", OLD));
    g_free(make(&w, "proj/a.c", "int x;\n", OLD + 86400));
    g_free(make(&w, "proj/.hidden", "h", OLD));
    g_free(make(&w, "proj/sub", NULL, OLD));
    g_free(make(&w, "proj/.git/HEAD", "ref: refs/heads/main\n", 0));
    g_free(make(&w, "proj/README.md", "# Title\n\nSome *text*.\n", OLD));
    /* The explorer's git status: a.c modified, b.txt untracked */
    GHashTable* st = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
    g_hash_table_insert(st, g_build_filename(top, "a.c", NULL), g_strdup("M"));
    g_hash_table_insert(st, g_build_filename(top, "b.txt", NULL), g_strdup("U"));
    w.app->git_state = git_state_new(st, top, FALSE, 0, 0);
    show(&w, top);
    g_assert_cmpint(G_OBJECT(w.app->preview_cancellable)->ref_count, >, 1); /* a job pending */
    wait_job(&w);
    gchar* t = text_of(&w);
    /* Title (after the folder glyph), path, totals, git */
    gchar* l = line(&w, 0);
    g_assert_true(g_str_has_suffix(l, "proj"));
    g_free(l);
    l = line(&w, 1);
    g_assert_cmpstr(l, ==, top);
    g_free(l);
    g_assert_nonnull(strstr(t, "3 files · 1 folder · "));
    g_assert_nonnull(strstr(t, " in files · last change 2000-01-02\n"));
    g_assert_nonnull(strstr(t, "⎇ main · 1 modified · 1 untracked\n"));
    /* The table: folders first, sizes, dates, git letters; no hidden file */
    g_assert_null(strstr(t, ".hidden"));
    const gchar* sub = strstr(t, "sub/");
    const gchar* a = strstr(t, "a.c ");
    const gchar* b = strstr(t, "b.txt");
    g_assert_true(sub != NULL && a != NULL && b != NULL && sub < a && a < b);
    g_assert_nonnull(strstr(t, "7 bytes  2000-01-02 M\n"));
    g_assert_nonnull(strstr(t, "5 bytes  2000-01-01 U\n"));
    g_assert_true(has_tag_at(&w, "sub/", "dir_folder"));
    g_assert_true(has_tag_at(&w, " M\n", "dir_git_M"));
    g_assert_true(has_tag_at(&w, "proj\n", "dir_title"));
    /* The README: its heading, then rendered (no "# ", no stars) */
    g_assert_true(has_tag_at(&w, "README.md\n", "dir_section"));
    const gchar* readme = strstr(t, "README.md\n");
    g_assert_nonnull(readme);
    g_assert_nonnull(strstr(readme, "Title"));
    g_assert_null(strstr(readme, "*text*"));
    g_free(t);
    /* The buttons on the folder */
    g_assert_true(gtk_widget_get_visible(buttons(&w)));
    g_assert_cmpstr(g_object_get_data(G_OBJECT(buttons(&w)), "lookin-dir-preview-path"), ==, top);
    g_assert_false(gtk_text_view_get_monospace(GTK_TEXT_VIEW(w.view)));
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w.view)), ==, GTK_WRAP_WORD_CHAR);
    /* Hidden entries shown, sorted by size: b.txt (5) before a.c (7)? by
     * size the biggest first */
    w.app->show_hidden = TRUE;
    w.app->sort_mode = SORT_SIZE;
    show(&w, top);
    wait_job(&w);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, ".hidden"));
    g_assert_nonnull(strstr(t, ".git/"));
    a = strstr(t, "a.c ");
    b = strstr(t, "b.txt");
    g_assert_true(a != NULL && b != NULL && a < b);
    g_free(t);
    /* Other text: the buttons go; another buffer too */
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(w.app->buffer, &end);
    gtk_text_buffer_insert(w.app->buffer, &end, "x", -1);
    g_assert_false(gtk_widget_get_visible(buttons(&w)));
    show(&w, top);
    wait_job(&w);
    g_assert_true(gtk_widget_get_visible(buttons(&w)));
    GtkTextBuffer* other = gtk_text_buffer_new(NULL);
    gtk_text_view_set_buffer(GTK_TEXT_VIEW(w.view), other);
    g_assert_false(gtk_widget_get_visible(buttons(&w)));
    w.app->buffer = other;
    show(&w, top);
    wait_job(&w);
    g_assert_true(gtk_widget_get_visible(buttons(&w)));
    gtk_text_buffer_get_end_iter(other, &end);
    gtk_text_buffer_insert(other, &end, "x", -1);
    g_assert_false(gtk_widget_get_visible(buttons(&w)));
    g_object_unref(other);
    g_free(top);
    world_free(&w);
}

static void test_readmes(void) {
    if (no_display()) return;
    World w = world_new();
    /* Plain text, as it is */
    gchar* d = make(&w, "plain", NULL, 0);
    g_free(make(&w, "plain/README", "# not markdown *here*\n", OLD));
    show(&w, d);
    wait_job(&w);
    gchar* t = text_of(&w);
    g_assert_nonnull(strstr(t, "README\n# not markdown *here*\n"));
    g_assert_true(has_tag_at(&w, "# not markdown", "dir_plain"));
    g_assert_null(strstr(t, "\n…\n"));
    g_free(t);
    g_free(d);
    /* Longer than PREVIEW_BYTES: cut, "…" after it */
    d = make(&w, "long", NULL, 0);
    GString* big = g_string_new(NULL);
    while (big->len <= PREVIEW_BYTES + 100) g_string_append(big, "0123456789 abcdefghij\n");
    g_string_append(big, "THE END\n");
    g_free(make(&w, "long/README.txt", big->str, OLD));
    show(&w, d);
    wait_job(&w);
    t = text_of(&w);
    g_assert_null(strstr(t, "THE END"));
    /* Its first PREVIEW_BYTES exactly */
    g_string_truncate(big, PREVIEW_BYTES);
    g_string_append(big, "\n…\n");
    g_assert_true(g_str_has_suffix(t, big->str));
    g_string_free(big, TRUE);
    g_free(t);
    g_free(d);
    /* An Org README rendered */
    d = make(&w, "org", NULL, 0);
    g_free(make(&w, "org/README.org", "* Heading\nSome /text/\n", OLD));
    show(&w, d);
    wait_job(&w);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, "README.org\n"));
    g_assert_nonnull(strstr(t, "Heading"));
    g_assert_null(strstr(t, "/text/"));
    g_free(t);
    g_free(d);
    /* Invalid UTF-8: made valid */
    d = make(&w, "bad", NULL, 0);
    gchar* p = g_build_filename(d, "README", NULL);
    g_assert_true(g_file_set_contents(p, "ok \xff\xfe end\n", -1, NULL));
    g_free(p);
    show(&w, d);
    wait_job(&w);
    t = text_of(&w);
    g_assert_true(g_utf8_validate(t, -1, NULL));
    g_assert_nonnull(strstr(t, "ok "));
    g_assert_nonnull(strstr(t, " end\n"));
    g_free(t);
    g_free(d);
    world_free(&w);
}

static void test_special_folders(void) {
    if (no_display()) return;
    World w = world_new();
    /* Empty */
    gchar* d = make(&w, "empty", NULL, 0);
    show(&w, d);
    wait_job(&w);
    gchar* t = text_of(&w);
    g_assert_nonnull(strstr(t, "\n0 files\n"));
    g_assert_nonnull(strstr(t, "\n  (empty)\n"));
    g_assert_null(strstr(t, "⎇"));
    g_free(t);
    g_assert_true(gtk_widget_get_visible(buttons(&w)));
    g_free(d);
    /* Missing: unreadable, no totals, no buttons */
    gtk_widget_set_visible(buttons(&w), FALSE);
    d = g_build_filename(w.dir, "missing", NULL);
    show(&w, d);
    wait_job(&w);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, "  (cannot read directory)\n"));
    g_assert_null(strstr(t, "files"));
    g_free(t);
    g_assert_false(gtk_widget_get_visible(buttons(&w)));
    g_free(d);
    /* Folders only; more than 200 entries: the rest counted */
    d = make(&w, "many", NULL, 0);
    for (gint i = 0; i < 205; i++) {
        gchar* rel = g_strdup_printf("many/d%03d", i);
        g_free(make(&w, rel, NULL, OLD));
        g_free(rel);
    }
    show(&w, d);
    wait_job(&w);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, "\n205 folders · last change "));
    g_assert_nonnull(strstr(t, "d199/"));
    g_assert_null(strstr(t, "d200/"));
    g_assert_nonnull(strstr(t, "  … and 5 more (showing 200)\n"));
    g_free(t);
    g_free(d);
    /* 201 entries: one more */
    d = make(&w, "many2", NULL, 0);
    for (gint i = 0; i < 201; i++) {
        gchar* rel = g_strdup_printf("many2/f%03d", i);
        g_free(make(&w, rel, "", OLD));
        g_free(rel);
    }
    show(&w, d);
    wait_job(&w);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, "  … and 1 more (showing 200)\n"));
    g_free(t);
    g_free(d);
    /* A Maildir: its messages (tests run from the top of the tree), no buttons */
    gtk_widget_set_visible(buttons(&w), FALSE);
    show(&w, "tests/fixtures/mail/Maildir");
    wait_job(&w);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, "Maildir folder · 3 messages, 1 unread"));
    g_assert_nonnull(strstr(t, "New one"));
    g_assert_null(strstr(t, "cur/"));
    g_free(t);
    g_assert_false(gtk_widget_get_visible(buttons(&w)));
    world_free(&w);
}

static void test_cache(void) {
    if (no_display()) return;
    World w = world_new();
    gchar* d = make(&w, "cached", NULL, 0);
    gchar* f = make(&w, "cached/one.txt", "1", OLD);
    show(&w, d);
    wait_job(&w);
    /* Again: the overview drawn at once, kept when nothing changed */
    gtk_text_buffer_set_text(w.app->buffer, "", 0);
    show(&w, d);
    gchar* t = text_of(&w);
    g_assert_nonnull(strstr(t, "one.txt"));
    g_free(t);
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(w.app->buffer, &end);
    gtk_text_buffer_insert(w.app->buffer, &end, "MARKER", -1);
    wait_job(&w);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, "MARKER"));
    g_free(t);
    /* Changed: drawn again */
    g_free(make(&w, "cached/two.txt", "22", OLD));
    show(&w, d);
    gtk_text_buffer_get_end_iter(w.app->buffer, &end);
    gtk_text_buffer_insert(w.app->buffer, &end, "MARKER", -1);
    wait_job(&w);
    t = text_of(&w);
    g_assert_null(strstr(t, "MARKER"));
    g_assert_nonnull(strstr(t, "two.txt"));
    g_free(t);
    /* Shown with hidden entries: another overview (not the cached one) */
    g_free(make(&w, "cached/.dot", "d", OLD));
    w.app->show_hidden = TRUE;
    gtk_text_buffer_set_text(w.app->buffer, "", 0);
    show(&w, d);
    t = text_of(&w);
    g_assert_cmpstr(t, ==, "");
    g_free(t);
    wait_job(&w);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, ".dot"));
    g_free(t);
    w.app->show_hidden = FALSE;
    /* The README's text changed alone (same size, same date): drawn again */
    gchar* r = make(&w, "cached/README", "aaaa\n", OLD);
    show(&w, d);
    wait_job(&w);
    g_free(make(&w, "cached/README", "bbbb\n", OLD));
    show(&w, d);
    gtk_text_buffer_get_end_iter(w.app->buffer, &end);
    gtk_text_buffer_insert(w.app->buffer, &end, "MARKER", -1);
    wait_job(&w);
    t = text_of(&w);
    g_assert_null(strstr(t, "MARKER"));
    g_assert_nonnull(strstr(t, "bbbb"));
    g_free(t);
    g_unlink(r);
    g_free(r);
    /* The branch changed alone (.git is hidden): drawn again */
    g_free(make(&w, "cached/.git/HEAD", "ref: refs/heads/main\n", 0));
    show(&w, d);
    wait_job(&w);
    g_free(make(&w, "cached/.git/HEAD", "ref: refs/heads/dev\n", 0));
    show(&w, d);
    gtk_text_buffer_get_end_iter(w.app->buffer, &end);
    gtk_text_buffer_insert(w.app->buffer, &end, "MARKER", -1);
    wait_job(&w);
    t = text_of(&w);
    g_assert_null(strstr(t, "MARKER"));
    g_assert_nonnull(strstr(t, "⎇ dev\n"));
    g_free(t);
    /* Scrolled down: the next overview starts at the top */
    gchar* big = make(&w, "big", NULL, 0);
    for (gint i = 0; i < 150; i++) {
        gchar* rel = g_strdup_printf("big/e%03d", i);
        g_free(make(&w, rel, "", OLD));
        g_free(rel);
    }
    gchar* big2 = make(&w, "big2", NULL, 0);
    for (gint i = 0; i < 150; i++) {
        gchar* rel = g_strdup_printf("big2/g%03d", i);
        g_free(make(&w, rel, "", OLD));
        g_free(rel);
    }
    show(&w, big);
    wait_job(&w);
    spin(100);
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w.view));
    gtk_adjustment_set_value(v, gtk_adjustment_get_upper(v));
    spin(50);
    g_assert_cmpfloat(gtk_adjustment_get_value(v), >, 0.0);
    show(&w, big2);
    wait_job(&w);
    spin(100);
    g_assert_cmpfloat(gtk_adjustment_get_value(v), ==, gtk_adjustment_get_lower(v));
    g_free(big2);
    g_free(big);
    /* Another sort: another overview (not the cached one) */
    w.app->sort_mode = SORT_DATE;
    gtk_text_buffer_set_text(w.app->buffer, "", 0);
    show(&w, d);
    t = text_of(&w);
    g_assert_cmpstr(t, ==, "");
    g_free(t);
    wait_job(&w);
    /* A second folder at once: the first never drawn */
    gchar* d2 = make(&w, "second", NULL, 0);
    g_free(make(&w, "second/zzz.txt", "z", OLD));
    w.app->sort_mode = SORT_NAME;
    gchar* d3 = make(&w, "third", NULL, 0);
    g_free(make(&w, "third/yyy.txt", "y", OLD));
    show(&w, d3);
    show(&w, d2);
    wait_job(&w);
    spin(200);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, "zzz.txt"));
    g_assert_null(strstr(t, "yyy.txt"));
    g_free(t);
    g_free(d3);
    g_free(d2);
    g_free(f);
    g_free(d);
    world_free(&w);
}

static void test_buttons(void) {
    if (no_display()) return;
    World w = world_new();
    gchar* d = make(&w, "tools", NULL, 0);
    g_free(make(&w, "tools/a.txt", "a", OLD));
    show(&w, d);
    wait_job(&w);
    GtkWidget* box = buttons(&w);
    g_assert_true(gtk_widget_get_visible(box));
    GtkWidget* search = gtk_widget_get_first_child(box);
    GtkWidget* usage = gtk_widget_get_next_sibling(search);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(search), ==, "Search in This Folder (Shift+F)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(usage), ==, "Disk Usage of This Folder (Shift+S)");
    g_assert_false(gtk_widget_get_focusable(search));
    g_assert_true(gtk_widget_has_css_class(usage, "dir-tool"));
    /* Each opens its tab on the folder */
    gint pages = gtk_notebook_get_n_pages(GTK_NOTEBOOK(w.app->notebook));
    g_signal_emit_by_name(search, "clicked");
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(w.app->notebook)), ==, pages + 1);
    g_signal_emit_by_name(usage, "clicked");
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(w.app->notebook)), ==, pages + 2);
    spin(200);
    g_free(d);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/dir_preview/overview", test_overview);
    g_test_add_func("/dir_preview/readmes", test_readmes);
    g_test_add_func("/dir_preview/special_folders", test_special_folders);
    g_test_add_func("/dir_preview/cache", test_cache);
    g_test_add_func("/dir_preview/buttons", test_buttons);
    return g_test_run();
}

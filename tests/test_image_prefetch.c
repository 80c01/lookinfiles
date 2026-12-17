/* Unit tests of image_prefetch (rust/lookin/src/preview/image_prefetch.rs):
 * the images next to the selection (the two below, the one above) decoded
 * ahead, not GIFs, other files, other types of rows, rows without a path,
 * nothing without a selection or a tree. What is decoded is seen on the
 * files opened: each row's path is a named pipe that this test serves
 * (opened for writing while a reader waits, closed at once: an empty
 * file). Waits poll. Needs a display: skipped without one. */
#include "preview/image_prefetch.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "display_test.h"

#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static gchar* dir;
static GPtrArray* pipes;   /* paths */
static GHashTable* opened; /* basenames of the pipes opened */
static guint serial;

static gchar* new_pipe(const gchar* name) {
    gchar* path = g_strdup_printf("%s/%u-%s", dir, serial++, name);
    g_assert_cmpint(mkfifo(path, 0600), ==, 0);
    g_ptr_array_add(pipes, g_strdup(path));
    return path;
}

static gboolean serve(void) {
    gboolean any = FALSE;
    for (guint i = 0; i < pipes->len; i++) {
        const gchar* path = g_ptr_array_index(pipes, i);
        int fd = open(path, O_WRONLY | O_NONBLOCK);
        if (fd < 0) continue;
        close(fd);
        any = TRUE;
        const gchar* base = strchr(strrchr(path, '/') + 1, '-') + 1;
        g_hash_table_add(opened, g_strdup(base));
    }
    return any;
}

/* Serve the pipes until none was opened for 300 ms (5 s at most) */
static void serve_until_quiet(void) {
    gint64 last = g_get_monotonic_time();
    gint64 cap = last + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() - last < 300 * 1000 && g_get_monotonic_time() < cap) {
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        if (serve()) last = g_get_monotonic_time();
        g_usleep(2000);
    }
}

/* The names opened since the last call, sorted, space-separated */
static gchar* take_opened(void) {
    GList* keys = g_list_sort(g_hash_table_get_keys(opened), (GCompareFunc)strcmp);
    GString* s = g_string_new(NULL);
    for (GList* l = keys; l != NULL; l = l->next) {
        if (s->len > 0) g_string_append_c(s, ' ');
        g_string_append(s, l->data);
    }
    g_list_free(keys);
    g_hash_table_remove_all(opened);
    return g_string_free(s, FALSE);
}

static ExplorerRow* add(ExplorerRow* parent, const gchar* type, const gchar* name, gboolean with_path) {
    gchar* path = with_path ? new_pipe(name) : g_strdup("");
    ExplorerRow* r = explorer_row_append(parent, type, name, name, path);
    g_free(path);
    return r;
}

/* New pipes for the rows (never decoded yet) */
static void renew(ExplorerRow* root) {
    GListModel* children = G_LIST_MODEL(root->children);
    for (guint i = 0; i < g_list_model_get_n_items(children); i++) {
        ExplorerRow* r = g_list_model_get_item(children, i);
        if (r->path[0] != '\0') {
            gchar* path = new_pipe(r->name);
            g_free(r->path);
            r->path = path;
        }
        g_object_unref(r);
    }
}

static gchar* prefetch(AppData* app, ExplorerRow* root) {
    renew(root);
    image_prefetch_neighbours(app);
    serve_until_quiet();
    return take_opened();
}

static void test_neighbours(void) {
    if (no_display()) return;
    GtkWidget* win = gtk_window_new();
    GtkWidget* view = gtk_text_view_new();
    gtk_window_set_child(GTK_WINDOW(win), view);
    gtk_window_set_default_size(GTK_WINDOW(win), 400, 300);
    gtk_window_present(GTK_WINDOW(win));
    AppData* app = g_new0(AppData, 1);
    app->text_view = view;

    /* No tree: nothing */
    gchar* got;
    image_prefetch_neighbours(app);

    ExplorerTree* tree = explorer_tree_new();
    app->tree = tree;
    ExplorerRow* root = explorer_tree_get_root(tree);
    add(root, "file", "x.txt", TRUE);      /* 0 */
    ExplorerRow* a = add(root, "file", "a.png", TRUE);  /* 1 */
    add(root, "file", "b.gif", TRUE);      /* 2 */
    ExplorerRow* c = add(root, "file", "c.jpg", TRUE);  /* 3 */
    add(root, "file", "d.PNG", TRUE);      /* 4 */
    add(root, "dir", "e.png", TRUE);       /* 5 */
    ExplorerRow* f = add(root, "file", "f.png", TRUE);  /* 6 */
    add(root, "file", "g.png", FALSE);     /* 7: no path */
    add(root, "arc_file", "h.png", TRUE);  /* 8 */
    add(root, "file", "i.GIF", TRUE);      /* 9 */
    ExplorerRow* j = add(root, "file", "j.jpeg", TRUE); /* 10 */

    /* No selection: nothing */
    got = prefetch(app, root);
    g_assert_cmpstr(got, ==, "");
    g_free(got);
    /* a.png: b.gif below (not), x.txt above (not), c.jpg two below */
    g_assert_true(explorer_tree_select(tree, a));
    got = prefetch(app, root);
    g_assert_cmpstr(got, ==, "c.jpg");
    g_free(got);
    /* c.jpg: d.PNG below, b.gif above (not), e.png two below (a dir) */
    g_assert_true(explorer_tree_select(tree, c));
    got = prefetch(app, root);
    g_assert_cmpstr(got, ==, "d.PNG");
    g_free(got);
    /* f.png: g.png (no path), e.png above (a dir), h.png (an archive entry) */
    g_assert_true(explorer_tree_select(tree, f));
    got = prefetch(app, root);
    g_assert_cmpstr(got, ==, "");
    g_free(got);
    /* The last row: i.GIF above (not); a.png at the top, f.png... */
    g_assert_true(explorer_tree_select(tree, j));
    got = prefetch(app, root);
    g_assert_cmpstr(got, ==, "");
    g_free(got);
    /* The first row: a.png below, b.gif two below; nothing above */
    g_assert_true(explorer_tree_select(tree, explorer_tree_visible_row(tree, 0)));
    got = prefetch(app, root);
    g_assert_cmpstr(got, ==, "a.png");
    g_free(got);
    /* d.PNG: e.png below (a dir), c.jpg above, f.png two below */
    g_assert_true(explorer_tree_select(tree, explorer_tree_visible_row(tree, 4)));
    got = prefetch(app, root);
    g_assert_cmpstr(got, ==, "c.jpg f.png");
    g_free(got);

    g_object_unref(tree);
    app->tree = NULL;
    image_prefetch_neighbours(app);
    serve_until_quiet();
    g_free(app);
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    dir = g_dir_make_tmp("image-prefetch-XXXXXX", NULL);
    pipes = g_ptr_array_new_with_free_func(g_free);
    opened = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    g_test_add_func("/image_prefetch/neighbours", test_neighbours);
    int status = g_test_run();
    for (guint i = 0; i < pipes->len; i++) g_unlink(g_ptr_array_index(pipes, i));
    g_rmdir(dir);
    g_free(dir);
    return status;
}

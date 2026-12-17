/* Differential test of image_prefetch (tools/rust_difftest.sh
 * src/preview/image_prefetch.c), on the frame of gtk_side.h.
 *
 * What a prefetch decodes is seen on the files it opens: every row's path
 * is a named pipe (a fresh one each step), so a decoding thread opening it
 * blocks until this test opens it for writing (non-blocking: it succeeds
 * only while a reader waits) and closes it at once (the decoding reads an
 * empty file and fails). After each call the pipes are watched until none
 * was opened for 300 ms; the set of pipes opened is compared (the order
 * is the decoding threads' own).
 *
 * Each round: an AppData with an explorer tree (rows of type "file",
 * "dir", "arc_file", "bookmark"; names of images, GIFs in both cases,
 * text, without extension; an empty path at times; a container with
 * children, expanded or not; half the rounds mostly image files) and a text view in a window (its size is the
 * decoding size), at times no tree (NULL). Steps: a row selected (first,
 * last, middle, none), a container expanded or collapsed, then the call.
 * Compared after each step: the selection's position, the rows' count,
 * the names whose pipes were opened.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/image_prefetch.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "gtk_side.h"

#include <errno.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>

void c_image_prefetch_neighbours(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const NAMES[] = { "a.png", "b.jpg", "c.JPEG", "d.gif", "e.GIF", "f.txt", "g", "h.webp", "i.PNG",
                                      "j.bmp", "k.c" };
static const gchar* const TYPES[] = { "file", "file", "file", "file", "dir", "arc_file", "bookmark" };

/* Every pipe made, by path: its row name; "opened" once a reader came */
static GHashTable* pipes;
static GHashTable* opened;
static guint serial;
static gchar* dir;

static gchar* new_pipe(const gchar* name) {
    gchar* path = g_strdup_printf("%s/%u-%s", dir, serial++, name);
    if (mkfifo(path, 0600) != 0) g_error("mkfifo %s: %s", path, g_strerror(errno));
    g_hash_table_insert(pipes, g_strdup(path), g_strdup(name));
    return path;
}

/* Let every waiting reader go (an empty file); TRUE if one was waiting */
static gboolean serve(void) {
    gboolean any = FALSE;
    GHashTableIter it;
    gpointer path, name;
    g_hash_table_iter_init(&it, pipes);
    while (g_hash_table_iter_next(&it, &path, &name)) {
        int fd = open(path, O_WRONLY | O_NONBLOCK);
        if (fd < 0) continue;
        close(fd);
        any = TRUE;
        if (!g_hash_table_contains(opened, path)) g_hash_table_add(opened, g_strdup(path));
    }
    return any;
}

/* Serve the pipes until none was opened for quiet_ms */
static void serve_until_quiet(gint quiet_ms) {
    gint64 last = g_get_monotonic_time();
    gint64 cap = last + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() - last < (gint64)quiet_ms * 1000 && g_get_monotonic_time() < cap) {
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        if (serve()) last = g_get_monotonic_time();
        g_usleep(2000);
    }
}

static gint compare_str(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

/* The names of the pipes opened since the last call, sorted */
static gchar* opened_names(void) {
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    GHashTableIter it;
    gpointer path;
    g_hash_table_iter_init(&it, opened);
    while (g_hash_table_iter_next(&it, &path, NULL)) {
        const gchar* base = strrchr(path, '/') + 1;
        g_ptr_array_add(names, g_strdup(strchr(base, '-') + 1));
    }
    g_ptr_array_sort(names, compare_str);
    GString* s = g_string_new("opened:");
    for (guint i = 0; i < names->len; i++) g_string_append_printf(s, " %s", (gchar*)g_ptr_array_index(names, i));
    g_ptr_array_unref(names);
    g_hash_table_remove_all(opened);
    return g_string_free(s, FALSE);
}

typedef struct {
    ExplorerTree* tree;
    GPtrArray* rows; /* every row, in order of creation */
    GPtrArray* containers;
    gboolean images; /* mostly images: most rows decoded */
} World;

/* New pipes for every row with a path (a fresh name: never decoded yet) */
static void refresh_paths(World* w) {
    for (guint i = 0; i < w->rows->len; i++) {
        ExplorerRow* r = g_ptr_array_index(w->rows, i);
        if (r->path[0] == '\0') continue;
        gchar* path = new_pipe(r->name);
        g_free(r->path);
        r->path = path;
    }
}

static void add_rows(World* w, ExplorerRow* parent, gint n) {
    for (gint i = 0; i < n; i++) {
        static const gchar* const IMAGES[] = { "a.png", "b.jpg", "c.JPEG", "h.webp", "i.PNG", "j.bmp" };
        gboolean image = w->images && gtk_side_pick(6) > 0;
        const gchar* name = image ? IMAGES[gtk_side_pick(G_N_ELEMENTS(IMAGES))] : GTK_SIDE_SOME(NAMES);
        const gchar* type = image ? "file" : GTK_SIDE_SOME(TYPES);
        gboolean empty = gtk_side_pick(10) == 0;
        ExplorerRow* r = explorer_row_append(parent, type, name, name, empty ? "" : "pending");
        g_ptr_array_add(w->rows, r);
    }
}

static void run(guint rounds) {
    /* Each side its own pipes (the XDG folders are shared by both sides) */
    dir = g_strdup_printf("%s/pipes-%d", gtk_side_dir, gtk_side_me);
    g_mkdir_with_parents(dir, 0700);
    pipes = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
    opened = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    GtkWidget* win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 500, 400);
    GtkWidget* view = gtk_text_view_new();
    gtk_window_set_child(GTK_WINDOW(win), view);
    gtk_window_present(GTK_WINDOW(win));
    gtk_side_wait(win, 100);
    for (guint round = 0; round < rounds; round++) {
        World w = { 0 };
        w.rows = g_ptr_array_new();
        w.containers = g_ptr_array_new();
        AppData* app = g_new0(AppData, 1);
        app->text_view = view;
        w.images = gtk_side_pick(2) == 0;
        if (gtk_side_pick(6) > 0) {
            w.tree = explorer_tree_new();
            app->tree = w.tree;
            ExplorerRow* root = explorer_tree_get_root(w.tree);
            add_rows(&w, root, gtk_side_pick(8));
            for (gint c = gtk_side_pick(3); c > 0; c--) {
                ExplorerRow* box = explorer_row_append_container(root, "dir", "box", "box", "");
                g_ptr_array_add(w.containers, box);
                add_rows(&w, box, 1 + gtk_side_pick(4));
                add_rows(&w, root, gtk_side_pick(3));
            }
        }
        gint steps = 2 + gtk_side_pick(8);
        GString* s = g_string_new(NULL);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            if (w.tree != NULL) {
                if (w.containers->len > 0 && gtk_side_pick(3) == 0) {
                    ExplorerRow* box = g_ptr_array_index(w.containers, gtk_side_pick((gint)w.containers->len));
                    explorer_tree_toggle_expanded(w.tree, box);
                }
                guint n = explorer_tree_n_visible(w.tree);
                gint pick = gtk_side_pick(5);
                if (pick == 0 || n == 0) {
                    explorer_tree_unselect_all(w.tree);
                } else {
                    guint pos = pick == 1 ? 0 : pick == 2 ? n - 1 : (guint)gtk_side_pick((gint)n);
                    explorer_tree_select(w.tree, explorer_tree_visible_row(w.tree, pos));
                }
                ExplorerRow* sel = explorer_tree_get_selected(w.tree);
                g_string_append_printf(s, "rows %u selected %d\n", n,
                                       sel != NULL ? explorer_tree_position(w.tree, sel) : -1);
            }
            refresh_paths(&w);
            CALL(image_prefetch_neighbours)(app);
            serve_until_quiet(300);
            gchar* names = opened_names();
            g_string_append_printf(s, "%s\n", names);
            g_free(names);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        /* An empty prefetch: the last ones cancelled */
        AppData none = { 0 };
        none.text_view = view;
        CALL(image_prefetch_neighbours)(&none);
        serve_until_quiet(200);
        g_hash_table_remove_all(opened);
        if (w.tree != NULL) g_object_unref(w.tree);
        g_ptr_array_unref(w.rows);
        g_ptr_array_unref(w.containers);
        g_free(app);
    }
    serve_until_quiet(300);
    GHashTableIter it;
    gpointer path;
    g_hash_table_iter_init(&it, pipes);
    while (g_hash_table_iter_next(&it, &path, NULL)) g_unlink(path);
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "image_prefetch", run);
}

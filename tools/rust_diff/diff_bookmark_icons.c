/* Differential test of bookmark_icons (tools/rust_difftest.sh
 * src/explorer/bookmark_icons.c), on the frame of gtk_side.h (each side its
 * own HOME: files made and removed there). path_kind, explorer_tree and
 * tree_nav are Rust on both sides.
 *
 * Each round: a tree of link rows ("bookmark") and other rows to the same
 * targets (folders, files, missing paths below HOME, URLs, saved workspace
 * and search targets, valid or not), one of them selected or none, the
 * sidebar on any view, the tree set or not, the icons of some rows applied
 * (the others keep their old label). Random steps: a check of a
 * target (NULL app, NULL target, a URL too), an icon applied to a row, the
 * targets changed on disk (a folder becomes a file, removed, made again),
 * the kinds read forgotten (path_kind_clear), the view changed, another
 * row selected, bookmark_target_is_uri() on texts. Compared after each
 * step, once still: every row (type, path, label, icon, glyph), the
 * "selection-changed" emissions, the return values; the side's HOME
 * masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "explorer/bookmark_icons.h"
#include "core/path_kind.h"
#include "explorer/explorer_tree.h"
#include "search/deep_search_store.h"
#include "workspace/session_store.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

gboolean c_bookmark_target_is_uri(const gchar* target);
void c_bookmark_icon_apply(ExplorerRow* row);
void c_bookmark_icon_check(AppData* app, const gchar* target);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const URIS[] = {"https://example.org/a", "file:///etc", "a://b", "://x", "1a://b", "x:/y",
                                    "sftp://h/p", "/p://q", "mailto:x", "a+b-c.d://e", "", "h ttp://x"};
static const gchar* const NAMES[] = {"d", "f.txt", "f.c", "gone", "d/sub", "Makefile", "e"};
static gchar* home;
static guint emitted;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(NULL);
    gsize n = strlen(home);
    for (const gchar* p = text; *p != '\0';) {
        if (strncmp(p, home, n) == 0) {
            g_string_append(s, "<home>");
            p += n;
        } else {
            g_string_append_c(s, *p++);
        }
    }
    return g_string_free(s, FALSE);
}

static gchar* some_target(void) {
    switch (gtk_side_pick(8)) {
    case 0:
        return g_strdup(GTK_SIDE_SOME(URIS));
    case 1:
    case 2: {
        static const gchar* const IDS[] = {"0123abcd", "deadbeef", "XYZ", "", "0123456789abcdef0123456789abcdef0"};
        const gchar* id = GTK_SIDE_SOME(IDS);
        gchar* t = gtk_side_pick(2) ? session_target_make(id) : deep_search_target_make(id);
        if (t == NULL) t = g_strconcat(gtk_side_pick(2) ? "session:" : "search:", id, NULL);
        return t;
    }
    default:
        return g_build_filename(home, GTK_SIDE_SOME(NAMES), NULL);
    }
}

static void all_rows(ExplorerRow* row, GPtrArray* out) {
    if (row->children == NULL) return;
    for (guint i = 0; i < g_list_model_get_n_items(G_LIST_MODEL(row->children)); i++) {
        ExplorerRow* c = g_list_model_get_item(G_LIST_MODEL(row->children), i);
        g_ptr_array_add(out, c);
        all_rows(c, out);
        g_object_unref(c);
    }
}

typedef struct {
    AppData* app;
    ExplorerTree* tree;
    GtkWidget* win;
} World;

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "emitted %u view %d tree %d", emitted, w->app->sidebar_view, w->app->tree != NULL);
    GPtrArray* rows = g_ptr_array_new();
    all_rows(explorer_tree_get_root(w->tree), rows);
    for (guint i = 0; i < rows->len; i++) {
        ExplorerRow* r = g_ptr_array_index(rows, i);
        gchar* p = masked(r->path);
        g_string_append_printf(s, "\n%s %s [%s] icon [%s] glyph [%s]", r->type, p, r->label, r->icon_name, r->glyph);
        g_free(p);
    }
    g_ptr_array_free(rows, TRUE);
    return g_string_free(s, FALSE);
}

static void on_selection(ExplorerTree* tree, gpointer data) {
    (void)tree;
    (void)data;
    emitted++;
}

static void change_disk(void) {
    for (guint i = 0; i < G_N_ELEMENTS(NAMES); i++) {
        if (gtk_side_pick(3) != 0) continue;
        gchar* p = g_build_filename(home, NAMES[i], NULL);
        gint k = gtk_side_pick(3);
        if (g_file_test(p, G_FILE_TEST_IS_DIR)) {
            gchar* sub = g_build_filename(p, "sub", NULL);
            g_rmdir(sub);
            g_free(sub);
            g_rmdir(p);
        } else {
            g_remove(p);
        }
        if (k == 1) g_mkdir_with_parents(p, 0700);
        else if (k == 2) g_file_set_contents(p, "x", 1, NULL);
        g_free(p);
    }
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        emitted = 0;
        change_disk();
        if (gtk_side_pick(2) == 0) path_kind_clear();
        w.app = g_new0(AppData, 1);
        w.tree = explorer_tree_new();
        w.app->tree = gtk_side_pick(8) == 0 ? NULL : w.tree;
        w.app->sidebar_view = gtk_side_pick(3) == 0 ? gtk_side_pick(5) : SIDEBAR_VIEW_BOOKMARKS;
        ExplorerRow* root = explorer_tree_get_root(w.tree);
        gint n = 1 + gtk_side_pick(10);
        for (gint i = 0; i < n; i++) {
            gchar* t = some_target();
            gchar* name = g_strdup_printf("n%d", i);
            gchar* label = g_strdup_printf("old%d", i);
            ExplorerRow* parent = root;
            if (gtk_side_pick(4) == 0) {
                parent = explorer_row_append_container(root, "folder", "group", "group", "");
            }
            explorer_row_append(parent, gtk_side_pick(5) == 0 ? "file" : "bookmark", name, label, t);
            g_free(t);
            g_free(name);
            g_free(label);
        }
        g_signal_connect(w.tree, "selection-changed", G_CALLBACK(on_selection), NULL);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 300, 400);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(w.tree));
        gtk_window_set_child(GTK_WINDOW(w.win), scroll);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_wait(w.win, 50);
        GPtrArray* rows = g_ptr_array_new_with_free_func(g_object_unref);
        all_rows(root, rows);
        for (guint i = 0; i < rows->len; i++) g_object_ref(g_ptr_array_index(rows, i));
        /* Some rows shown with their icon already, the others with their
         * old label: a relabel shows on them */
        for (guint i = 0; i < rows->len; i++) {
            if (gtk_side_pick(2) == 0) CALL(bookmark_icon_apply)(g_ptr_array_index(rows, i));
        }
        if (gtk_side_pick(4) != 0) {
            explorer_tree_select(w.tree, g_ptr_array_index(rows, gtk_side_pick((gint)rows->len)));
        }
        gtk_side_settle(w.win);
        emitted = 0;
        gint steps = 3 + gtk_side_pick(25);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(10);
            GString* r = g_string_new(NULL);
            g_string_append_printf(r, "round %u step %d:", round, what);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                gchar* t = NULL;
                gint k = gtk_side_pick(6); /* a row's own target, half the time */
                if (k >= 3) {
                    ExplorerRow* row = g_ptr_array_index(rows, gtk_side_pick((gint)rows->len));
                    t = g_strdup(row->path);
                } else if (k == 1) {
                    t = some_target();
                } else if (k == 2) {
                    t = g_build_filename(home, GTK_SIDE_SOME(NAMES), NULL);
                }
                if (gtk_side_pick(10) == 0) {
                    g_free(t);
                    t = NULL;
                }
                gchar* m = masked(t);
                g_string_append_printf(r, " check %s", m);
                g_free(m);
                CALL(bookmark_icon_check)(gtk_side_pick(15) == 0 ? NULL : w.app, t);
                g_free(t);
                break;
            }
            case 3:
            case 4: {
                ExplorerRow* row = g_ptr_array_index(rows, gtk_side_pick((gint)rows->len));
                g_string_append_printf(r, " apply %s", row->name);
                CALL(bookmark_icon_apply)(row);
                break;
            }
            case 5:
                g_string_append(r, " disk");
                change_disk();
                break;
            case 6:
                g_string_append(r, " clear");
                path_kind_clear();
                break;
            case 7:
                w.app->sidebar_view = gtk_side_pick(2) ? SIDEBAR_VIEW_BOOKMARKS : gtk_side_pick(5);
                g_string_append_printf(r, " view %d", w.app->sidebar_view);
                break;
            case 8: {
                ExplorerRow* row = g_ptr_array_index(rows, gtk_side_pick((gint)rows->len));
                g_string_append_printf(r, " select %s", row->name);
                explorer_tree_select(w.tree, row);
                break;
            }
            default:
                for (guint k = 0; k < G_N_ELEMENTS(URIS); k++) {
                    g_string_append_printf(r, " %d", CALL(bookmark_target_is_uri)(URIS[k]));
                }
                g_string_append_printf(r, " %d", CALL(bookmark_target_is_uri)(NULL));
                break;
            }
            gtk_side_settle(w.win);
            gchar* st = state_of(&w);
            gtk_side_record(r->str, st);
            g_free(st);
            g_string_free(r, TRUE);
        }
        g_ptr_array_unref(rows);
        gtk_window_destroy(GTK_WINDOW(w.win));
        g_object_unref(w.tree);
        g_free(w.app);
        gtk_side_wait(NULL, 0);
    }
}

int main(int argc, char** argv) {
    /* Each side its own HOME (files made and removed; both sides run at
     * once), set before GLib reads it */
    const gchar* side = g_getenv("DIFF_SIDE");
    if (side != NULL && g_getenv("HOME") != NULL) {
        gchar* own = g_strdup_printf("%s/HOME-side%s", g_getenv("HOME"), side);
        g_mkdir_with_parents(own, 0700);
        g_setenv("HOME", own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "bookmark_icons", run);
}

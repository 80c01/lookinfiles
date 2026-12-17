/* Differential test of archive_tree (tools/rust_difftest.sh
 * src/explorer/archive_tree.c), on the frame of gtk_side.h (each side its
 * own HOME and cache folder). explorer_tree, explorer_row, archive_listing
 * and archive_extract are Rust on both sides.
 *
 * Archives made in <home>/arc at the start (zip_builder.h, and tar): nested
 * folders with and without their own entries, an empty folder, names
 * differing only in case, unsafe names ("../", "./", "/abs"), non-ASCII,
 * a file under a folder named like a file, flat, folders only, no entries,
 * not an archive, missing, one of 20005 entries (more than kept). Each
 * round: an explorer tree in a window, its root rows made like file_list
 * makes them (an archive: a container "file" row, not loaded, with a "..."
 * placeholder), plus a plain file row and a folder row; the tree's
 * "row-toggled" goes to archive_tree_handle_row_toggled() (its return
 * value recorded). Random steps: a row expanded or collapsed (twice in a
 * row, or collapsed while listing), an archive row removed while listing,
 * archive_tree_resolve() on a row (selected first or not, asked twice at
 * once, an entry of a removed archive, the archive file spoiled first, the
 * cache emptied), row_is_archive() / is_entry() on a row or NULL, the
 * selection moved while extracting, app->buffer set or not. The listings
 * and extractions are waited for. Compared after each step: the returned
 * values, the whole tree (type, name, label, path, loaded, expanded,
 * glyph), the "selection-changed" emissions, the buffer's text, the
 * extracted file's content; the side's HOME and cache masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "explorer/archive_tree.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "formats/archive_extract.h"
#include "../../tests/zip_builder.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

gboolean c_archive_tree_row_is_archive(ExplorerRow* row);
gboolean c_archive_tree_is_entry(ExplorerRow* row);
gboolean c_archive_tree_handle_row_toggled(AppData* app, ExplorerRow* row, gboolean expanded);
gchar* c_archive_tree_resolve(AppData* app, ExplorerRow* row);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const ARCHIVES[] = {"a.zip", "flat.zip", "dirs.zip", "empty.zip", "bad.zip", "missing.zip",
                                        "t.tar.gz", "big.zip", "spoil.zip"};
static gchar* home;
static gchar* cache;
static gchar* arc_dir;
static GString* events;
static AppData* app;
static ExplorerTree* tree;
static GtkWidget* win;
static GPtrArray* pending; /* cache files being extracted */
static GPtrArray* removed; /* archive rows removed while listing (refs) */

/* GTK's rendering debug messages come and go with the frames drawn */
static void drop_debug_log(void) {
    static GRegex* debug;
    if (debug == NULL) debug = g_regex_new("\\[log 128 [^\\]]*\\]", 0, 0, NULL);
    gchar* kept = g_regex_replace_literal(debug, gtk_side_log->str, -1, 0, "", 0, NULL);
    g_string_assign(gtk_side_log, kept);
    g_free(kept);
}

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(NULL);
    gsize nc = strlen(cache), nh = strlen(home);
    for (const gchar* p = text; *p != '\0';) {
        if (strncmp(p, cache, nc) == 0) {
            g_string_append(s, "<cache>");
            p += nc;
        } else if (strncmp(p, home, nh) == 0) {
            g_string_append(s, "<home>");
            p += nh;
        } else {
            g_string_append_c(s, *p++);
        }
    }
    /* The cache folder: a hash of the archive's path, under the side's HOME */
    static GRegex* hash;
    if (hash == NULL) hash = g_regex_new("/archive/[0-9a-f]{40}/", 0, 0, NULL);
    gchar* out = g_regex_replace_literal(hash, s->str, -1, 0, "/archive/<hash>/", 0, NULL);
    g_string_free(s, TRUE);
    return out;
}

static void write_bytes(const gchar* name, GBytes* bytes) {
    gchar* p = g_build_filename(arc_dir, name, NULL);
    gsize len = 0;
    const gchar* data = g_bytes_get_data(bytes, &len);
    g_file_set_contents(p, data, (gssize)len, NULL);
    g_free(p);
    g_bytes_unref(bytes);
}

static GBytes* main_zip(void) {
    ZipBuilder* zb = zip_builder_new(FALSE);
    zip_builder_add(zb, "docs/readme.txt", "hello archive\n", TRUE);
    zip_builder_add(zb, "docs/sub/deep.c", "int x;\n", FALSE);
    zip_builder_add(zb, "top.md", "# top\n", FALSE);
    zip_builder_add(zb, "B.txt", "upper\n", FALSE);
    zip_builder_add(zb, "b.txt", "lower\n", TRUE);
    zip_builder_add(zb, "empty/", "", FALSE);
    zip_builder_add(zb, "docs/", "", FALSE);
    zip_builder_add(zb, "../evil.txt", "evil\n", FALSE);
    zip_builder_add(zb, "./dot/x", "dot\n", FALSE);
    zip_builder_add(zb, "/abs.txt", "abs\n", FALSE);
    zip_builder_add(zb, "Ünï/été.txt", "utf\n", FALSE);
    zip_builder_add(zb, "zeta/a", "za\n", FALSE);
    zip_builder_add(zb, "Alpha/", "", FALSE);
    zip_builder_add(zb, "alpha.txt", "al\n", FALSE);
    zip_builder_add(zb, "docs//double.txt", "dd\n", FALSE);
    /* Long enough to extract for a second resolve() to find it in flight */
    static gchar* slow;
    if (slow == NULL) {
        slow = g_malloc(8 * 1024 * 1024 + 1);
        for (guint i = 0; i < 8 * 1024 * 1024; i++) slow[i] = (gchar)('a' + (i * 7 + i / 13) % 26);
        slow[8 * 1024 * 1024] = '\0';
    }
    zip_builder_add(zb, "slow.bin", slow, TRUE);
    return zip_builder_finish(zb);
}

static void make_archives(void) {
    arc_dir = g_build_filename(home, "arc", NULL);
    g_mkdir_with_parents(arc_dir, 0700);
    write_bytes("a.zip", main_zip());
    write_bytes("spoil.zip", main_zip());
    ZipBuilder* zb = zip_builder_new(FALSE);
    zip_builder_add(zb, "one.txt", "one\n", FALSE);
    write_bytes("flat.zip", zip_builder_finish(zb));
    zb = zip_builder_new(FALSE);
    zip_builder_add(zb, "e1/", "", FALSE);
    zip_builder_add(zb, "e2/sub/", "", FALSE);
    write_bytes("dirs.zip", zip_builder_finish(zb));
    write_bytes("empty.zip", zip_builder_finish(zip_builder_new(FALSE)));
    gchar* bad = g_build_filename(arc_dir, "bad.zip", NULL);
    g_file_set_contents(bad, "PK\3\4 this is not a zip", -1, NULL);
    g_free(bad);
    zb = zip_builder_new(FALSE);
    for (guint i = 0; i < 20005; i++) {
        gchar* n = g_strdup_printf("d%u/f%05u", i % 3, i);
        zip_builder_add(zb, n, "", FALSE);
        g_free(n);
    }
    write_bytes("big.zip", zip_builder_finish(zb));
    gchar* src = g_build_filename(home, "tsrc", NULL);
    gchar* sub = g_build_filename(src, "in/deeper", NULL);
    g_mkdir_with_parents(sub, 0700);
    gchar* f = g_build_filename(sub, "t.txt", NULL);
    g_file_set_contents(f, "tar text\n", -1, NULL);
    gchar* cmd = g_strdup_printf("tar czf '%s/t.tar.gz' -C '%s' in", arc_dir, src);
    g_spawn_command_line_sync(cmd, NULL, NULL, NULL, NULL);
    g_free(cmd);
    g_free(f);
    g_free(sub);
    g_free(src);
}

static void rows_of(ExplorerRow* row, GPtrArray* out) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        g_ptr_array_add(out, c);
        rows_of(c, out);
    }
}

static void dump(GString* r, ExplorerRow* row, gint depth) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        gchar* path = masked(c->path);
        g_string_append_printf(r, "\n%*s%s '%s' '%s' %s loaded %d exp %d glyph %s n %u", depth * 2, "", c->type,
                               c->name, c->label, path, c->loaded, explorer_tree_is_expanded(tree, c),
                               c->glyph != NULL ? c->glyph : "-", explorer_row_n_children(c));
        g_free(path);
        if (depth < 4) dump(r, c, depth + 1);
        else if (explorer_row_n_children(c) > 0) g_string_append(r, " ...");
    }
}

/* The big listing dumped in short: its count and a few rows */
static void dump_tree(GString* r) {
    ExplorerRow* root = explorer_tree_get_root(tree);
    GString* full = g_string_new(NULL);
    dump(full, root, 0);
    if (full->len > 20000) {
        g_string_append_printf(r, "\n(tree of %u bytes, %u lines) %.3000s ... %s", (guint)full->len,
                               (guint)(g_strv_length(g_strsplit(full->str, "\n", -1))), full->str,
                               full->str + full->len - 2000);
    } else {
        g_string_append(r, full->str);
    }
    g_string_free(full, TRUE);
}

static void on_toggled(ExplorerTree* t, ExplorerRow* row, gboolean expanded, gpointer data) {
    (void)t;
    (void)data;
    gboolean handled = CALL(archive_tree_handle_row_toggled)(app, row, expanded);
    g_string_append_printf(events, "[toggled %s %d -> %d]", row->name, expanded, handled);
}

static void on_selection(ExplorerTree* t, gpointer data) {
    (void)t;
    (void)data;
    ExplorerRow* s = explorer_tree_get_selected(tree);
    g_string_append_printf(events, "[selection %s]", s != NULL ? s->name : "-");
}

static gboolean loading(void) {
    GPtrArray* all = g_ptr_array_new();
    rows_of(explorer_tree_get_root(tree), all);
    gboolean busy = FALSE;
    for (guint i = 0; i < all->len && !busy; i++) {
        busy = g_object_get_data(all->pdata[i], "arc-loading") != NULL;
    }
    g_ptr_array_unref(all);
    return busy;
}

/* Listings done and extractions given time (their end shows nowhere else) */
static void settle(gint ms) {
    gtk_side_wait(win, ms);
    for (gint i = 0; i < 150 && loading(); i++) gtk_side_wait(win, 10);
    /* The extractions: their file there (a failed one: never, 1 s), then
     * their end handled */
    for (guint k = 0; k < pending->len; k++) {
        for (gint i = 0; i < 100 && !g_file_test(pending->pdata[k], G_FILE_TEST_IS_REGULAR); i++) {
            gtk_side_wait(win, 10);
        }
    }
    g_ptr_array_set_size(pending, 0);
    gtk_side_wait(win, 40);
}

static ExplorerRow* add_archive(const gchar* name) {
    ExplorerRow* root = explorer_tree_get_root(tree);
    gchar* path = g_build_filename(arc_dir, name, NULL);
    ExplorerRow* row = explorer_row_append_container(root, "file", name, name, path);
    explorer_row_set_icon_name(row, name);
    explorer_row_set_loaded(row, FALSE);
    explorer_row_append(row, "-", "", "...", "");
    g_free(path);
    return row;
}

static ExplorerRow* some_row(gint kind) {
    GPtrArray* all = g_ptr_array_new();
    rows_of(explorer_tree_get_root(tree), all);
    GPtrArray* match = g_ptr_array_new();
    for (guint i = 0; i < all->len; i++) {
        ExplorerRow* r = all->pdata[i];
        if (kind == 0 || (kind == 1 && explorer_row_is(r, "arc_file")) ||
            (kind == 2 && (explorer_row_get_parent(r) == explorer_tree_get_root(tree))) ||
            (kind == 3 && r->children != NULL)) {
            g_ptr_array_add(match, r);
        }
    }
    ExplorerRow* r = match->len > 0 ? match->pdata[gtk_side_pick((gint)match->len)] : NULL;
    g_ptr_array_unref(match);
    g_ptr_array_unref(all);
    return r;
}

static void rm_tree(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    if (d != NULL) {
        const gchar* n;
        while ((n = g_dir_read_name(d)) != NULL) {
            gchar* p = g_build_filename(path, n, NULL);
            if (g_file_test(p, G_FILE_TEST_IS_DIR) && !g_file_test(p, G_FILE_TEST_IS_SYMLINK)) rm_tree(p);
            else g_remove(p);
            g_free(p);
        }
        g_dir_close(d);
    }
    g_remove(path);
}

static void resolve(ExplorerRow* row, GString* r) {
    if (row != NULL && gtk_side_pick(3) != 0) explorer_tree_select(tree, row);
    gchar* out = CALL(archive_tree_resolve)(app, row);
    if (out == NULL && row != NULL && explorer_row_is(row, "arc_file")) {
        ExplorerRow* arc = explorer_row_get_parent(row);
        while (arc != NULL && !explorer_row_is(arc, "file")) arc = explorer_row_get_parent(arc);
        if (arc != NULL && g_str_has_prefix(row->path, arc->path)) {
            gchar* dest = archive_extract_cache_path(arc->path, row->path + strlen(arc->path) + 2);
            if (dest != NULL) g_ptr_array_add(pending, dest);
        }
    }
    gchar* m = masked(out);
    g_string_append_printf(r, " resolve %s -> %s", row != NULL ? row->name : "(null)", m);
    if (out != NULL) {
        gchar* text = NULL;
        g_file_get_contents(out, &text, NULL, NULL);
        g_string_append_printf(r, " '%s'", text != NULL ? text : "(unreadable)");
        g_free(text);
    }
    g_free(m);
    g_free(out);
}

/* An archive row, collapsed (so its entries dropped) when loaded */
static ExplorerRow* unloaded_archive(void) {
    ExplorerRow* top = explorer_tree_get_root(tree);
    GPtrArray* arcs = g_ptr_array_new();
    for (guint i = 0; i < explorer_row_n_children(top); i++) {
        ExplorerRow* c = explorer_row_child(top, i);
        if (explorer_row_is(c, "file") && c->children != NULL) g_ptr_array_add(arcs, c);
    }
    ExplorerRow* row = arcs->len > 0 ? arcs->pdata[gtk_side_pick((gint)arcs->len)] : NULL;
    g_ptr_array_unref(arcs);
    if (row != NULL && row->loaded) {
        explorer_tree_set_expanded(tree, row, FALSE);
        settle(0);
    }
    return row != NULL && !row->loaded && g_object_get_data(G_OBJECT(row), "arc-loading") == NULL ? row : NULL;
}

/* Sequences the random steps seldom make */
static void directed(GString* r) {
    switch (gtk_side_pick(9)) {
    case 7: { /* a nested entry, a folder entry, the archive row resolved */
        ExplorerRow* arc = NULL;
        ExplorerRow* top = explorer_tree_get_root(tree);
        for (guint i = 0; i < explorer_row_n_children(top) && arc == NULL; i++) {
            ExplorerRow* c = explorer_row_child(top, i);
            if (g_str_equal(c->name, "a.zip") && c->loaded) arc = c;
        }
        if (arc == NULL) {
            arc = add_archive("a.zip");
            explorer_tree_set_expanded(tree, arc, TRUE);
            settle(0);
        }
        g_string_append(r, "sweep:");
        static const gchar* const NAMES[] = {"deep.c", "readme.txt", "docs", "sub", "x"};
        GPtrArray* all = g_ptr_array_new();
        rows_of(arc, all);
        const gchar* want = GTK_SIDE_SOME(NAMES);
        for (guint i = 0; i < all->len; i++) {
            ExplorerRow* c = all->pdata[i];
            if (g_str_equal(c->name, want)) resolve(c, r);
        }
        g_ptr_array_unref(all);
        resolve(arc, r);
        break;
    }
    case 8: { /* more entries than kept */
        ExplorerRow* top = explorer_tree_get_root(tree);
        ExplorerRow* big = NULL;
        for (guint i = 0; i < explorer_row_n_children(top) && big == NULL; i++) {
            ExplorerRow* c = explorer_row_child(top, i);
            if (g_str_equal(c->name, "big.zip")) big = c;
        }
        if (big == NULL) big = add_archive("big.zip");
        g_string_append(r, "big.zip expanded");
        explorer_tree_set_expanded(tree, big, TRUE);
        break;
    }
    case 6: { /* a loaded archive told it is expanded again, an entry selected */
        ExplorerRow* top = explorer_tree_get_root(tree);
        ExplorerRow* row = NULL;
        for (guint i = 0; i < explorer_row_n_children(top) && row == NULL; i++) {
            ExplorerRow* c = explorer_row_child(top, i);
            if (explorer_row_is(c, "file") && c->loaded && c->children != NULL && explorer_row_n_children(c) > 0) row = c;
        }
        if (row == NULL) break;
        explorer_tree_select(tree, explorer_row_child(row, 0));
        gboolean h = CALL(archive_tree_handle_row_toggled)(app, row, TRUE);
        g_string_append_printf(r, "loaded %s expanded again -> %d", row->name, h);
        break;
    }
    case 5: { /* a failed listing's note selected, the archive listed again (its note reused) */
        ExplorerRow* top = explorer_tree_get_root(tree);
        ExplorerRow* row = NULL;
        for (guint i = 0; i < explorer_row_n_children(top) && row == NULL; i++) {
            ExplorerRow* c = explorer_row_child(top, i);
            if (g_str_equal(c->name, "bad.zip") || g_str_equal(c->name, "missing.zip")) row = c;
        }
        if (row == NULL) row = add_archive(gtk_side_pick(2) ? "bad.zip" : "missing.zip");
        explorer_tree_set_expanded(tree, row, TRUE);
        settle(0);
        if (explorer_row_n_children(row) == 0 || !explorer_tree_is_expanded(tree, row)) break;
        explorer_tree_select(tree, explorer_row_child(row, 0));
        gboolean h = CALL(archive_tree_handle_row_toggled)(app, row, TRUE);
        g_string_append_printf(r, "note of %s selected, listed again -> %d", row->name, h);
        break;
    }
    case 0: { /* expanded, collapsed, expanded again while listing */
        ExplorerRow* row = unloaded_archive();
        if (row == NULL) break;
        g_string_append_printf(r, "expand-collapse-expand %s", row->name);
        explorer_tree_set_expanded(tree, row, TRUE);
        explorer_tree_set_expanded(tree, row, FALSE);
        if (gtk_side_pick(3) != 0) explorer_tree_set_expanded(tree, row, TRUE);
        break;
    }
    case 1: { /* its placeholder selected, then expanded */
        ExplorerRow* row = unloaded_archive();
        if (row == NULL || explorer_row_n_children(row) == 0) break;
        g_string_append_printf(r, "placeholder of %s selected, expanded", row->name);
        explorer_tree_set_expanded(tree, row, TRUE);
        explorer_tree_set_expanded(tree, row, FALSE);
        settle(0);
        explorer_tree_select(tree, explorer_row_child(row, 0));
        explorer_tree_set_expanded(tree, row, TRUE);
        break;
    }
    case 2: { /* several rows in an unloaded archive */
        ExplorerRow* row = unloaded_archive();
        if (row == NULL) break;
        g_string_append_printf(r, "stale rows in %s, expanded", row->name);
        explorer_tree_set_expanded(tree, row, FALSE);
        explorer_row_remove_children(row);
        explorer_row_append(row, "x", "x", "stale x", "");
        explorer_row_append(row, "-", "", "stale -", "");
        explorer_row_set_loaded(row, FALSE);
        explorer_tree_set_expanded(tree, row, TRUE);
        break;
    }
    case 3: { /* a selected entry of a spoiled archive */
        ExplorerRow* row = NULL;
        ExplorerRow* top = explorer_tree_get_root(tree);
        ExplorerRow* spoil = NULL;
        for (guint i = 0; i < explorer_row_n_children(top); i++) {
            ExplorerRow* c = explorer_row_child(top, i);
            if (g_str_equal(c->name, "spoil.zip")) spoil = c;
        }
        if (spoil == NULL || !spoil->loaded) { /* listed first, from a sound copy */
            gchar* p = g_build_filename(arc_dir, "spoil.zip", NULL);
            GBytes* b = main_zip();
            g_file_set_contents(p, g_bytes_get_data(b, NULL), (gssize)g_bytes_get_size(b), NULL);
            g_bytes_unref(b);
            g_free(p);
            if (spoil == NULL) spoil = add_archive("spoil.zip");
            explorer_tree_set_expanded(tree, spoil, TRUE);
            settle(0);
        }
        GPtrArray* all = g_ptr_array_new();
        rows_of(explorer_tree_get_root(tree), all);
        for (guint i = 0; i < all->len && row == NULL; i++) {
            ExplorerRow* c = all->pdata[i];
            if (explorer_row_is(c, "arc_file") && strstr(c->path, "/spoil.zip!/") != NULL) row = c;
        }
        g_ptr_array_unref(all);
        if (row == NULL) break;
        g_string_append_printf(r, "spoiled, cache emptied, %s selected:", row->name);
        rm_tree(cache);
        gchar* p = g_build_filename(arc_dir, "spoil.zip", NULL);
        g_file_set_contents(p, "garbage", -1, NULL);
        g_free(p);
        if (gtk_side_pick(4) != 0 && app->buffer == NULL) app->buffer = gtk_text_buffer_new(NULL);
        explorer_tree_select(tree, row);
        resolve(row, r);
        break;
    }
    default: { /* listed while collapsed */
        ExplorerRow* row = unloaded_archive();
        if (row == NULL) break;
        explorer_tree_set_expanded(tree, row, FALSE);
        gboolean h = CALL(archive_tree_handle_row_toggled)(app, row, TRUE);
        g_string_append_printf(r, "listed collapsed %s -> %d", row->name, h);
        break;
    }
    }
}

static void step(GString* r) {
    if (gtk_side_pick(4) == 0) {
        directed(r);
        return;
    }
    switch (gtk_side_pick(14)) {
    case 0:
    case 1:
    case 2:
    case 3: { /* expand or collapse */
        ExplorerRow* row = gtk_side_pick(2) == 0 ? some_row(2) : some_row(3);
        if (row == NULL) break;
        gboolean e = gtk_side_pick(3) != 0;
        g_string_append_printf(r, "set_expanded %s %d", row->name, e);
        explorer_tree_set_expanded(tree, row, e);
        if (gtk_side_pick(4) == 0) {
            e = gtk_side_pick(2);
            g_string_append_printf(r, " then %d", e);
            explorer_tree_set_expanded(tree, row, e);
        }
        break;
    }
    case 4: { /* toggled straight, any row */
        ExplorerRow* row = some_row(0);
        if (row == NULL) break;
        gboolean e = gtk_side_pick(2);
        gboolean h = CALL(archive_tree_handle_row_toggled)(app, row, e);
        g_string_append_printf(r, "handle %s %d -> %d", row->name, e, h);
        break;
    }
    case 5: { /* an archive row removed while listing */
        ExplorerRow* row = some_row(2);
        if (row == NULL || !explorer_row_is(row, "file")) break;
        explorer_tree_set_expanded(tree, row, TRUE);
        g_string_append_printf(r, "remove %s while listing", row->name);
        g_ptr_array_add(removed, g_object_ref(row));
        explorer_row_remove(row);
        break;
    }
    case 6:
    case 7:
    case 8: resolve(some_row(gtk_side_pick(5) == 0 ? 0 : 1), r); break;
    case 9: { /* twice at once (a long one), the selection moved or not */
        ExplorerRow* row = NULL; /* a short one may end between both */
        GPtrArray* all = g_ptr_array_new();
        rows_of(explorer_tree_get_root(tree), all);
        for (guint i = 0; i < all->len; i++) {
            ExplorerRow* s = all->pdata[i];
            if (g_str_equal(s->name, "slow.bin")) row = s;
        }
        g_ptr_array_unref(all);
        if (row == NULL) {
            resolve(some_row(1), r);
            break;
        }
        resolve(row, r);
        if (gtk_side_pick(2)) explorer_tree_select(tree, some_row(0));
        resolve(row, r);
        break;
    }
    case 10: { /* the cache emptied, the spoiled archive written again */
        g_string_append(r, "cache emptied");
        rm_tree(cache);
        gchar* p = g_build_filename(arc_dir, "spoil.zip", NULL);
        if (gtk_side_pick(2)) {
            g_string_append(r, ", spoil.zip spoiled");
            g_file_set_contents(p, "garbage", -1, NULL);
        } else {
            GBytes* b = main_zip();
            g_file_set_contents(p, g_bytes_get_data(b, NULL), (gssize)g_bytes_get_size(b), NULL);
            g_bytes_unref(b);
        }
        g_free(p);
        break;
    }
    case 11: {
        ExplorerRow* row = gtk_side_pick(6) == 0 ? NULL : some_row(0);
        g_string_append_printf(r, "is %s: archive %d entry %d", row != NULL ? row->name : "(null)",
                               CALL(archive_tree_row_is_archive)(row), CALL(archive_tree_is_entry)(row));
        break;
    }
    case 12: { /* the buffer there or not */
        gboolean on = gtk_side_pick(3) != 0;
        g_string_append_printf(r, "buffer %d", on);
        if (on && app->buffer == NULL) app->buffer = gtk_text_buffer_new(NULL);
        if (!on && app->buffer != NULL) g_clear_object(&app->buffer);
        break;
    }
    default: {
        ExplorerRow* row = gtk_side_pick(4) == 0 ? NULL : some_row(0);
        g_string_append_printf(r, "select %s", row != NULL ? row->name : "(none)");
        if (row != NULL) explorer_tree_select(tree, row);
        else explorer_tree_unselect_all(tree);
        break;
    }
    }
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    cache = g_build_filename(g_get_user_cache_dir(), NULL);
    events = g_string_new(NULL);
    pending = g_ptr_array_new_with_free_func(g_free);
    removed = g_ptr_array_new_with_free_func(g_object_unref);
    make_archives();
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        if (gtk_side_pick(3) == 0) rm_tree(cache);
        app = g_new0(AppData, 1);
        tree = explorer_tree_new();
        app->tree = tree;
        app->buffer = gtk_side_pick(4) != 0 ? gtk_text_buffer_new(NULL) : NULL;
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 400, 600);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(tree));
        gtk_window_set_child(GTK_WINDOW(win), scroll);
        gtk_window_present(GTK_WINDOW(win));
        g_signal_connect(tree, "row-toggled", G_CALLBACK(on_toggled), NULL);
        g_signal_connect(tree, "selection-changed", G_CALLBACK(on_selection), NULL);
        gint n = 1 + gtk_side_pick(4);
        for (gint i = 0; i < n; i++) {
            static const gchar* const FULL[] = {"a.zip", "spoil.zip", "t.tar.gz"};
            const gchar* name = gtk_side_pick(2) == 0 ? GTK_SIDE_SOME(FULL) : GTK_SIDE_SOME(ARCHIVES);
            if (g_str_equal(name, "big.zip") && gtk_side_pick(3) != 0) name = "a.zip";
            add_archive(name);
        }
        ExplorerRow* root = explorer_tree_get_root(tree);
        gchar* plain = g_build_filename(arc_dir, "plain.zip", NULL);
        explorer_row_append(root, "file", "plain.zip", "plain.zip", plain); /* no children: not an archive */
        g_free(plain);
        ExplorerRow* dir = explorer_row_append_container(root, "dir", "folder", "folder", arc_dir);
        explorer_row_append(dir, "-", "", "...", "");
        gtk_side_set_state(NULL, NULL);
        gtk_side_wait(win, 30);
        if (gtk_side_pick(3) != 0) { /* an archive opened to begin with */
            ExplorerRow* first = explorer_row_child(root, 0);
            explorer_tree_set_expanded(tree, first, TRUE);
            settle(10);
        }
        gint steps = 3 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(events, 0);
            GString* r = g_string_new(NULL);
            g_string_append_printf(r, "round %u step %d: ", round, i);
            step(r);
            g_string_append_printf(r, " %s", events->str);
            g_string_truncate(events, 0);
            settle(gtk_side_pick(4) == 0 ? 0 : 40);
            gchar* ev = masked(events->str);
            g_string_append_printf(r, "\nafter: %s", ev);
            g_free(ev);
            if (app->buffer != NULL) {
                GtkTextIter a, b;
                gtk_text_buffer_get_bounds(app->buffer, &a, &b);
                gchar* text = gtk_text_buffer_get_text(app->buffer, &a, &b, FALSE);
                g_string_append_printf(r, "\nbuffer '%s'", text);
                g_free(text);
            }
            ExplorerRow* sel = explorer_tree_get_selected(tree);
            g_string_append_printf(r, "\nselected %s '%s'%s", sel != NULL ? sel->name : "-", sel != NULL ? sel->label : "",
                                   loading() ? " (still listing)" : "");
            dump_tree(r);
            for (guint k = 0; k < removed->len; k++) {
                g_string_append_printf(r, "\nremoved %u:", k);
                dump(r, removed->pdata[k], 1);
            }
            drop_debug_log();
            gchar* all = masked(r->str); /* the labels hold paths too */
            gtk_side_record("step", all);
            g_free(all);
            g_string_free(r, TRUE);
        }
        /* The extractions still running end before the tree goes */
        gtk_side_wait(win, 60);
        gtk_window_destroy(GTK_WINDOW(win));
        g_ptr_array_set_size(removed, 0);
        g_object_unref(tree);
        if (app->buffer != NULL) g_object_unref(app->buffer);
        g_free(app);
        app = NULL;
        tree = NULL;
        gtk_side_wait(NULL, 0);
    }
}

int main(int argc, char** argv) {
    /* Each side its own HOME and cache (both sides run at once), set
     * before GLib reads them */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_CACHE_HOME"};
    for (guint i = 0; side != NULL && i < G_N_ELEMENTS(VARS); i++) {
        const gchar* d = g_getenv(VARS[i]) != NULL ? g_getenv(VARS[i]) : g_getenv("HOME");
        gchar* own = g_strdup_printf("%s/%s-side%s", d, VARS[i], side);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "archive_tree", run);
}

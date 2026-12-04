/* Differential test: old C preview_summary (c_*, git show <port>~1) vs the
 * Rust port. usage: run <dir> <seed> (dir: an empty scratch directory).
 * Random machines, disks, WSL distributions, containers and saved searches
 * (NULL and empty fields, odd numbers); random explorer row trees
 * (notebooks, bookmark folders, trash, machine lists, bookmarks to saved
 * searches present or missing, Canvas notes); Canvas note directories
 * (pages of every block kind, empty, broken, too large); every line (kind,
 * text, detail, glyph, file icon), item widths and the plain text. */
#include "preview/preview_summary.h"
#include "canvas/canvas_doc.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

GPtrArray* c_preview_summary_remote_lines(const RemoteMachine* rm);
GPtrArray* c_preview_summary_local_lines(const gchar* host, const gchar* user, const gchar* home, const gchar* system,
                                         gboolean current);
GPtrArray* c_preview_summary_disk_lines(const DiskVolume* v);
GPtrArray* c_preview_summary_remote_disk_lines(const gchar* machine, const RemoteDisk* d);
GPtrArray* c_preview_summary_wsl_lines(const WslDistro* d);
GPtrArray* c_preview_summary_container_info_lines(const gchar* engine, const gchar* machine, const Container* c);
GPtrArray* c_preview_summary_container_lines(ExplorerRow* row);
GPtrArray* c_preview_summary_canvas_lines(const gchar* name, const gchar* path);
GPtrArray* c_preview_summary_search_lines(const gchar* name, const SavedDeepSearch* saved);
glong c_preview_summary_item_width(GPtrArray* lines, guint i);
gchar* c_preview_summary_to_text(GPtrArray* lines);
gchar* c_preview_summary_remote(const RemoteMachine* rm);
gchar* c_preview_summary_local(const gchar* host, const gchar* user, const gchar* home, const gchar* system, gboolean current);
gchar* c_preview_summary_disk(const DiskVolume* v);
gchar* c_preview_summary_wsl(const WslDistro* d);
gchar* c_preview_summary_container_info(const gchar* engine, const gchar* machine, const Container* c);
gchar* c_preview_summary_remote_disk(const gchar* machine, const RemoteDisk* d);
gchar* c_preview_summary_container(ExplorerRow* row);
gchar* c_preview_summary_canvas(const gchar* name, const gchar* path);
gchar* c_preview_summary_search(const gchar* name, const SavedDeepSearch* saved);

static gint failures;
static glong compared, lines_seen;
static GRand* rnd;

static void same(const gchar* what, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 200 ? i - 200 : 0;
        printf("DIFF %s at %zu\n  C:    %.700s\n  Rust: %.700s\n", what, i, c ? c + from : "(null)", r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

/* Every line, the item widths at every index, then the plain text; the
 * array is unreffed */
static gchar* dump(GPtrArray* lines, gboolean rust) {
    if (lines == NULL) return g_strdup("NULL");
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < lines->len; i++) {
        const PreviewSummaryLine* l = g_ptr_array_index(lines, i);
        lines_seen++;
        g_string_append_printf(s, "%d<%s><%s><%s><%s> w%ld\n", l->kind, l->text, l->detail ? l->detail : "NULL",
                               l->glyph ? l->glyph : "NULL", l->file_icon ? l->file_icon : "NULL",
                               rust ? preview_summary_item_width(lines, i) : c_preview_summary_item_width(lines, i));
    }
    gchar* text = rust ? preview_summary_to_text(lines) : c_preview_summary_to_text(lines);
    g_string_append_printf(s, "----\n%s", text);
    g_free(text);
    g_ptr_array_unref(lines);
    return g_string_free(s, FALSE);
}

static const gchar* pick(const gchar* const* items, gint n) { return items[g_rand_int_range(rnd, 0, n)]; }
#define PICK(a) pick(a, G_N_ELEMENTS(a))

static const gchar* const WORDS[] = { NULL, "", "alpha", "été café", "a<b>&c", "漢字テキスト", "x", "/home/u/dir with space",
                                      "a very long name that goes past forty characters for sure", "%s %d", "tab\there", "line\nbreak" };
static const gchar* word(void) { return PICK(WORDS); }
static gchar* dup_word(void) { return g_strdup(word()); }
static const gchar* nn_word(void) { /* never NULL */
    const gchar* w = word();
    return w ? w : "";
}

static RemoteMachine* random_remote(void) {
    RemoteMachine* rm = g_new0(RemoteMachine, 1);
    rm->name = dup_word();
    rm->host = dup_word();
    rm->user = dup_word();
    rm->port = g_rand_int_range(rnd, -5, 70000);
    rm->remote_path = dup_word();
    rm->identity_file = dup_word();
    rm->is_connected = g_rand_boolean(rnd);
    rm->from_ssh_config = g_rand_boolean(rnd);
    return rm;
}

static void machine_free(RemoteMachine* rm) {
    g_free(rm->name);
    g_free(rm->host);
    g_free(rm->user);
    g_free(rm->remote_path);
    g_free(rm->identity_file);
    g_free(rm);
}

static SavedDeepSearch* random_search(void) {
    SavedDeepSearch* s = g_new0(SavedDeepSearch, 1);
    s->folder = dup_word();
    s->use_current_folder = g_rand_int_range(rnd, 0, 4) == 0;
    s->name = dup_word();
    s->extensions = dup_word();
    s->family = g_rand_int_range(rnd, -2, 9);
    s->content = dup_word();
    s->content_opts.match_case = g_rand_boolean(rnd);
    s->content_opts.whole_word = g_rand_boolean(rnd);
    s->content_opts.regex = g_rand_boolean(rnd);
    s->content_opts.fuzzy = g_rand_boolean(rnd);
    s->kind = g_rand_int_range(rnd, 0, 4);
    static const gchar* const SIZES[] = { NULL, "", "10M", "1k", "7d", "2026-01-01" };
    s->min_size = g_strdup(PICK(SIZES));
    s->max_size = g_strdup(PICK(SIZES));
    s->after = g_strdup(PICK(SIZES));
    s->before = g_strdup(PICK(SIZES));
    s->exclude = dup_word();
    s->depth = g_strdup(PICK(((const gchar* const[]){ NULL, "", "2", "x" })));
    s->hidden = g_rand_boolean(rnd);
    s->one_filesystem = g_rand_boolean(rnd);
    return s;
}

/* Canvas notes and saved searches made in main() */
static GPtrArray* canvas_paths;
static const gchar* const SEARCH_IDS[] = { "a1", "b2", "c3", "ff", "0", "XY", "abc" }; /* ff, 0: no file; XY: invalid */

static gchar* random_path(void) {
    switch (g_rand_int_range(rnd, 0, 5)) {
    case 0:
        return g_strdup(g_ptr_array_index(canvas_paths, g_rand_int_range(rnd, 0, canvas_paths->len)));
    case 1:
        return g_strdup_printf("lookinfiles-search://%s", PICK(SEARCH_IDS));
    default:
        return dup_word();
    }
}

static const gchar* const TYPES[] = { "notebook", "bm_folder", "trash", "remote_folder", "machine_disks", "remote_disks", "machine_wsl",
                                      "containers", "bookmark", "note", "dir", "file", "-", "trash_note", "remote", "disk" };
static const gchar* const BADGES[] = { NULL, "", "md", "org", "<b>md</b>", "<span foreground=\"red\">org</span>", "<bad", "from General",
                                       "a &amp; b", "txt", "canvas" };

static void decorate(ExplorerRow* r) {
    if (g_rand_boolean(rnd)) explorer_row_set_badge(r, PICK(BADGES));
    if (g_rand_boolean(rnd)) explorer_row_set_glyph(r, PICK(((const gchar* const[]){ "", "folder", "trash", "notebook" })));
    if (g_rand_boolean(rnd)) explorer_row_set_icon_name(r, PICK(((const gchar* const[]){ "", "a.md", "x.canvas", "b.org" })));
}

static void add_children(ExplorerRow* parent, gint depth) {
    gint n = g_rand_int_range(rnd, 0, 7);
    for (gint i = 0; i < n; i++) {
        const gchar* type = PICK(TYPES);
        gchar* path = random_path();
        gboolean container = depth < 2 && g_rand_boolean(rnd);
        ExplorerRow* r = container ? explorer_row_append_container(parent, type, word(), NULL, path)
                                   : explorer_row_append(parent, type, word(), NULL, path);
        decorate(r);
        if (container) add_children(r, depth + 1);
        g_free(path);
    }
}

static void compare_row(ExplorerRow* row) {
    same("container", dump(c_preview_summary_container_lines(row), FALSE), dump(preview_summary_container_lines(row), TRUE));
    same("container_text", c_preview_summary_container(row), preview_summary_container(row));
}

int main(int argc, char** argv) {
    if (argc < 3) return 2;
    rnd = g_rand_new_with_seed(atoi(argv[2]));
    const gchar* root = argv[1];
    gchar* cfg = g_build_filename(root, "config", NULL);
    g_setenv("XDG_CONFIG_HOME", cfg, TRUE);

    /* Saved searches: some ids have a file, one a broken one */
    for (guint i = 0; i < 3; i++) {
        SavedDeepSearch* s = random_search();
        gchar* path = deep_search_store_path(SEARCH_IDS[i]);
        gchar* dir = g_path_get_dirname(path);
        g_mkdir_with_parents(dir, 0755);
        if (i == 2) g_file_set_contents(path, "not a key file [", -1, NULL);
        else deep_search_store_save(s, path, NULL);
        g_free(dir);
        g_free(path);
        saved_deep_search_free(s);
    }

    /* Canvas notes */
    canvas_paths = g_ptr_array_new_with_free_func(g_free);
    gchar* nb = g_build_filename(root, "notebook", NULL);
    g_mkdir_with_parents(nb, 0755);
    for (gint i = 0; i < 40; i++) {
        gchar* name = g_strdup_printf("Note %d.canvas", i);
        gchar* dir = g_build_filename(nb, name, NULL);
        canvas_doc_create(dir, i % 3 == 0 ? NULL : "Title", NULL);
        CanvasDoc* doc = canvas_doc_load(dir, NULL);
        for (gint k = g_rand_int_range(rnd, 0, 12); k > 0; k--) {
            switch (g_rand_int_range(rnd, 0, 4)) {
            case 0: canvas_block_add_run(canvas_doc_add_text(doc, g_rand_int_range(rnd, 0, 500), g_rand_int_range(rnd, 0, 500), 0, nn_word()), 0, 3, CANVAS_STYLE_BOLD); break;
            case 1: canvas_doc_add_image(doc, g_rand_int_range(rnd, 0, 500), 10, 10, 10, "media/0001.png"); break;
            case 2: canvas_doc_add_shape(doc, 1, g_rand_int_range(rnd, 0, 500), 20, 20, CANVAS_SHAPE_RECT)->text = g_strdup(word()); break;
            default: canvas_table_set_cell(canvas_doc_add_table(doc, 5, g_rand_int_range(rnd, 0, 500), 2, 2), 0, 0, word());
            }
        }
        canvas_doc_save(doc, dir, NULL);
        canvas_doc_free(doc);
        gchar* page = g_build_filename(dir, "page.xml", NULL);
        if (i == 5) g_file_set_contents(page, "<broken", -1, NULL);
        if (i == 6) { /* too large */
            GString* big = g_string_new("<canvas>");
            while (big->len <= 64 * 1024) g_string_append(big, "<text x=\"1\" y=\"2\" w=\"3\">padding padding padding</text>");
            g_string_append(big, "</canvas>");
            g_file_set_contents(page, big->str, -1, NULL);
            g_string_free(big, TRUE);
        }
        if (i == 7) g_remove(page); /* no page yet: empty */
        g_free(page);
        g_ptr_array_add(canvas_paths, dir);
        g_free(name);
    }
    gchar* file_canvas = g_build_filename(nb, "file.canvas", NULL); /* a file, not a directory */
    g_file_set_contents(file_canvas, "x", 1, NULL);
    g_ptr_array_add(canvas_paths, file_canvas);
    g_ptr_array_add(canvas_paths, g_build_filename(nb, "missing.canvas", NULL));
    g_ptr_array_add(canvas_paths, g_strdup(nb));

    for (gint k = 0; k < 3000; k++) {
        RemoteMachine* rm = random_remote();
        same("remote", dump(c_preview_summary_remote_lines(rm), FALSE), dump(preview_summary_remote_lines(rm), TRUE));
        same("remote_text", c_preview_summary_remote(rm), preview_summary_remote(rm));
        machine_free(rm);

        const gchar *host = word(), *user = word(), *home = word(), *sys = word();
        gboolean current = g_rand_boolean(rnd);
        same("local", dump(c_preview_summary_local_lines(host, user, home, sys, current), FALSE),
             dump(preview_summary_local_lines(host, user, home, sys, current), TRUE));
        same("local_text", c_preview_summary_local(host, user, home, sys, current), preview_summary_local(host, user, home, sys, current));

        DiskVolume v = { 0 };
        v.name = (gchar*)word();
        v.path = (gchar*)word();
        v.device = (gchar*)word();
        v.kind = g_rand_int_range(rnd, 0, 5);
        v.can_eject = g_rand_boolean(rnd);
        same("disk", dump(c_preview_summary_disk_lines(&v), FALSE), dump(preview_summary_disk_lines(&v), TRUE));
        same("disk_text", c_preview_summary_disk(&v), preview_summary_disk(&v));

        RemoteDisk d = { 0 };
        d.target = (gchar*)word();
        d.name = (gchar*)word();
        d.source = (gchar*)word();
        d.fstype = (gchar*)word();
        d.size = g_rand_int_range(rnd, 0, 3) == 0 ? 0 : (guint64)g_rand_double_range(rnd, 0, 1e14);
        d.avail = (guint64)g_rand_double_range(rnd, 0, 1e13);
        d.kind = g_rand_int_range(rnd, 0, 5);
        const gchar* machine = word();
        same("remote_disk", dump(c_preview_summary_remote_disk_lines(machine, &d), FALSE),
             dump(preview_summary_remote_disk_lines(machine, &d), TRUE));
        same("remote_disk_text", c_preview_summary_remote_disk(machine, &d), preview_summary_remote_disk(machine, &d));

        WslDistro w = { (gchar*)nn_word(), g_rand_int_range(rnd, -1, 4), g_rand_boolean(rnd), g_rand_boolean(rnd) };
        same("wsl", dump(c_preview_summary_wsl_lines(&w), FALSE), dump(preview_summary_wsl_lines(&w), TRUE));
        same("wsl_text", c_preview_summary_wsl(&w), preview_summary_wsl(&w));

        Container c = { (gchar*)word(), (gchar*)word(), (gchar*)word(), (gchar*)word(), (gchar*)nn_word(), (gchar*)word(),
                        (gchar*)word(), g_rand_boolean(rnd) };
        const gchar* engine = PICK(((const gchar* const[]){ NULL, "Docker", "Podman", "" }));
        same("container_info", dump(c_preview_summary_container_info_lines(engine, machine, &c), FALSE),
             dump(preview_summary_container_info_lines(engine, machine, &c), TRUE));
        same("container_info_text", c_preview_summary_container_info(engine, machine, &c), preview_summary_container_info(engine, machine, &c));

        SavedDeepSearch* s = random_search();
        const gchar* sname = word();
        same("search", dump(c_preview_summary_search_lines(sname, s), FALSE), dump(preview_summary_search_lines(sname, s), TRUE));
        same("search_text", c_preview_summary_search(sname, s), preview_summary_search(sname, s));
        saved_deep_search_free(s);

        gchar* cpath = random_path();
        const gchar* cname = word();
        same("canvas", dump(c_preview_summary_canvas_lines(cname, cpath), FALSE), dump(preview_summary_canvas_lines(cname, cpath), TRUE));
        same("canvas_text", c_preview_summary_canvas(cname, cpath), preview_summary_canvas(cname, cpath));
        g_free(cpath);

        /* Explorer rows: every row of a random tree */
        ExplorerRow* tree = explorer_row_new_root();
        add_children(tree, 0);
        for (guint i = 0; i < explorer_row_n_children(tree); i++) {
            ExplorerRow* r = explorer_row_child(tree, i);
            compare_row(r);
            for (guint j = 0; j < explorer_row_n_children(r); j++) compare_row(explorer_row_child(r, j));
        }
        g_object_unref(tree);
    }
    same("nulls", g_strdup_printf("%p %p %p %p %p %p %p %p %p", (void*)c_preview_summary_remote_lines(NULL), (void*)c_preview_summary_disk_lines(NULL),
                                  (void*)c_preview_summary_remote_disk_lines("m", NULL), (void*)c_preview_summary_wsl_lines(NULL),
                                  (void*)c_preview_summary_container_info_lines("D", "m", NULL), (void*)c_preview_summary_container_lines(NULL),
                                  (void*)c_preview_summary_canvas_lines("n", NULL), (void*)c_preview_summary_search_lines("n", NULL),
                                  (void*)c_preview_summary_to_text(NULL)),
         g_strdup_printf("%p %p %p %p %p %p %p %p %p", (void*)preview_summary_remote_lines(NULL), (void*)preview_summary_disk_lines(NULL),
                         (void*)preview_summary_remote_disk_lines("m", NULL), (void*)preview_summary_wsl_lines(NULL),
                         (void*)preview_summary_container_info_lines("D", "m", NULL), (void*)preview_summary_container_lines(NULL),
                         (void*)preview_summary_canvas_lines("n", NULL), (void*)preview_summary_search_lines("n", NULL),
                         (void*)preview_summary_to_text(NULL)));
    printf("%ld lines, %ld comparisons, %d differences\n", lines_seen, compared, failures);
    return failures != 0;
}

/* Differential test of dir_preview (tools/rust_difftest.sh
 * src/preview/dir_preview.c), on the frame of gtk_side.h.
 *
 * Each side builds the same folders under its own run folder: files of
 * sizes 0 to megabytes, folders, hidden entries, dates from 1999 to the
 * future (and a few hours ago, in the middle of the hour), names in
 * several scripts and long ones, a README of each kind (Markdown, Org,
 * plain text, a long one cut at PREVIEW_BYTES, invalid UTF-8, an empty one,
 * an unreadable one), a .git/HEAD (a branch, a detached head, none), a
 * Maildir and an MH folder (tests/fixtures/mail), an unreadable folder, a
 * missing one, an empty one, one of 300 entries; one of 5100 entries made
 * once per run.
 *
 * Each round: a window with the preview's text view wrapped by
 * dir_preview_wrap() (or not: no buttons), an AppData with the explorer's
 * git state (badges on some files, M U A D R ! and others) or none, then
 * steps: dir_preview_show() of a folder (hidden shown or not, each sort
 * mode), at times twice in a row (the second cancels the first), at times
 * with marker text put after the cached overview drawn at once (kept when
 * the folder is unchanged, redrawn when it changed: a file added or
 * touched between), the view's buffer replaced or edited (the buttons
 * hidden), the window resized. After each step the side waits until the
 * job is done (the preview's cancellable no longer held by a job, capped
 * at 5 s), then compares: the buffer's text in runs of the same tags with
 * the paintables (type, size, hash of what they draw), every tag with its
 * properties, the buttons' visibility and the folder they hold, the view's
 * wrap and monospace, both scroll positions, the window's widget dump, and
 * the messages logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/dir_preview.h"
#include "git/git_state.h"
#include "gtk_side.h"
#include "text_dump.h"

#include <sys/stat.h>
#include <utime.h>

void c_dir_preview_show(AppData* app, const gchar* name, const gchar* full);
GtkWidget* c_dir_preview_wrap(AppData* app, GtkWidget* content);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* root;   /* the folders of the side */
static gint64 now_s;  /* the side's time at the start */

static const gchar* const names[] = {
    "a.txt", "main.c", "picture.png", "song.ogg", "movie.mp4", "notes.md", "doc.pdf", "archive.tar.gz",
    "Makefile", "noext", "Ünïcödé ñame.txt", "日本語.md", "a very long file name that goes past the name column.rs",
    "data.json", "sheet.xlsx", "x", "UPPER.TXT", "space name.org", "script.sh", "lib.so",
};
static const gchar* const dir_names[] = { "src", "docs", "build", "Ωmega", "a folder with a long name past forty" };
static const gchar* const readmes[] = { "README.md", "README.org", "README.txt", "README", "readme.markdown",
                                        "Readme.rst", "README.html" };

static void touch_at(const gchar* path, gint64 t) {
    struct utimbuf ut = { (time_t)t, (time_t)t };
    utime(path, &ut);
}

/* A date: old (a date shown), recent (hours, days, mid-bucket), future, 0 */
static gint64 some_date(void) {
    switch (gtk_side_pick(7)) {
    case 0: return 946684800 + (gint64)gtk_side_pick(600) * 86400 * 10; /* 2000-2016 */
    case 1: return now_s - 3 * 3600 - 1800;
    case 2: return now_s - 20 * 3600 - 1800;
    case 3: return now_s - 36 * 3600;
    case 4: return now_s - 5 * 86400 - 43200;
    case 5: return now_s + 86400 * 3; /* the future */
    default: return 1262304000 + (gint64)gtk_side_pick(1000) * 3600 * 24; /* 2010-2012 */
    }
}

static void write_file(const gchar* path, gsize size, gboolean invalid) {
    gchar* data = g_malloc(size + 1);
    for (gsize i = 0; i < size; i++) data[i] = (gchar)("abcdefgh ij\n# *-_[]()`>"[(i * 7 + size) % 24]);
    if (invalid && size > 4) {
        data[size / 2] = (gchar)0xff;
        data[size / 2 + 1] = (gchar)0xc3;
    }
    g_file_set_contents(path, data, (gssize)size, NULL);
    g_free(data);
}

static const gchar* const md_texts[] = {
    "# Project\n\nSome *text* and `code`.\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
    "* Heading\n** Sub\nText with /italic/ and =code=.\n- item\n",
    "Plain readme\nwith two lines\n",
    "",
    "<h1>Title</h1><p>html</p>\n",
};

static void make_readme(const gchar* dir) {
    const gchar* name = GTK_SIDE_SOME(readmes);
    gchar* path = g_build_filename(dir, name, NULL);
    gint how = gtk_side_pick(8);
    if (how == 0) write_file(path, 64 * 1024 + 500 + gtk_side_pick(3000), FALSE); /* cut */
    else if (how == 1) write_file(path, 300, TRUE);                               /* invalid UTF-8 */
    else g_file_set_contents(path, GTK_SIDE_SOME(md_texts), -1, NULL);
    if (gtk_side_pick(12) == 0) g_chmod(path, 0); /* unreadable */
    touch_at(path, some_date());
    g_free(path);
}

static void make_git(const gchar* dir) {
    gchar* git = g_build_filename(dir, ".git", NULL);
    g_mkdir(git, 0755);
    gchar* head = g_build_filename(git, "HEAD", NULL);
    static const gchar* const heads[] = { "ref: refs/heads/main\n", "ref: refs/heads/feature/x\n",
                                          "0123456789abcdef0123456789abcdef01234567\n", "" };
    g_file_set_contents(head, GTK_SIDE_SOME(heads), -1, NULL);
    touch_at(git, 946684800);
    g_free(head);
    g_free(git);
}

/* A fixture of the tree's tests (this file is tools/rust_diff/ of it) */
static gchar* fixture(const gchar* rel) {
    gchar* here = g_path_get_dirname(__FILE__);
    gchar* path = g_build_filename(here, "..", "..", "tests", "fixtures", rel, NULL);
    g_free(here);
    return path;
}

static void copy_tree(const gchar* from, const gchar* to) {
    gchar* argv[] = { "cp", "-r", (gchar*)from, (gchar*)to, NULL };
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL, NULL, NULL, NULL, NULL, NULL, NULL);
}

/* A folder of n random entries under root, its name returned (owned) */
static gchar* make_folder(gint index) {
    gchar* dir = g_strdup_printf("%s/f%d", root, index);
    g_mkdir_with_parents(dir, 0755);
    gint kind = gtk_side_pick(14);
    if (kind == 0) { /* empty */
    } else if (kind == 1) {
        gchar* src = fixture("mail/Maildir");
        gchar* to = g_build_filename(dir, "Maildir", NULL);
        copy_tree(src, to);
        g_free(dir);
        g_free(src);
        return to;
    } else if (kind == 2) {
        gchar* src = fixture("mail/mh");
        gchar* to = g_build_filename(dir, "mh", NULL);
        copy_tree(src, to);
        g_free(dir);
        g_free(src);
        return to;
    } else if (kind == 3) { /* many */
        for (gint i = 0; i < 300; i++) {
            gchar* p = g_strdup_printf("%s/e%03d.%s", dir, i, i % 3 == 0 ? "c" : "txt");
            write_file(p, (gsize)(i * 13), FALSE);
            touch_at(p, 946684800 + i * 86400);
            g_free(p);
        }
    } else {
        gint n = 1 + gtk_side_pick(kind < 8 ? 6 : 25);
        for (gint i = 0; i < n; i++) {
            gboolean is_dir = gtk_side_pick(5) == 0;
            gchar* base = g_strdup_printf("%s%s%s", gtk_side_pick(6) == 0 ? "." : "",
                                          is_dir ? GTK_SIDE_SOME(dir_names) : GTK_SIDE_SOME(names),
                                          gtk_side_pick(3) == 0 ? "~" : "");
            gchar* p = g_build_filename(dir, base, NULL);
            if (is_dir) {
                g_mkdir(p, 0755);
            } else {
                static const gsize sizes[] = { 0, 1, 999, 1000, 1024, 4096, 123456, 1048576 * 3 };
                write_file(p, sizes[gtk_side_pick(G_N_ELEMENTS(sizes))], FALSE);
            }
            touch_at(p, some_date());
            g_free(base);
            g_free(p);
        }
        if (gtk_side_pick(2) == 0) make_readme(dir);
        if (gtk_side_pick(3) == 0) make_git(dir);
        if (kind == 13) g_chmod(dir, 0); /* unreadable */
    }
    return dir;
}

/* The big folder (5100 entries: the scan stops at 5000) */
static gchar* big;

static void make_big(void) {
    big = g_build_filename(root, "big", NULL);
    g_mkdir_with_parents(big, 0755);
    for (gint i = 0; i < 5100; i++) {
        gchar* p = g_strdup_printf("%s/n%04d", big, i);
        g_file_set_contents(p, "", 0, NULL);
        touch_at(p, 946684800);
        g_free(p);
    }
}

/* The names in dir, sorted (readdir's order differs between the sides) */
static GPtrArray* sorted_names(const gchar* dir) {
    GPtrArray* list = g_ptr_array_new_with_free_func(g_free);
    GDir* d = g_dir_open(dir, 0, NULL);
    if (d != NULL) {
        const gchar* n;
        while ((n = g_dir_read_name(d)) != NULL) g_ptr_array_add(list, g_strdup(n));
        g_dir_close(d);
    }
    g_ptr_array_sort_values(list, (GCompareFunc)strcmp);
    return list;
}

/* Badges of the explorer's git status on some of the files of dir */
static GitState* git_for(const gchar* dir) {
    GHashTable* statuses = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
    static const gchar* const badges[] = { "M", "U", "A", "D", "R", "!", "?", "MM", " M", "", "C" };
    GPtrArray* list = sorted_names(dir);
    for (guint i = 0; i < list->len; i++) {
        if (gtk_side_pick(2) == 0) continue;
        g_hash_table_insert(statuses, g_build_filename(dir, list->pdata[i], NULL), g_strdup(GTK_SIDE_SOME(badges)));
    }
    g_ptr_array_unref(list);
    if (gtk_side_pick(4) == 0) g_hash_table_insert(statuses, g_build_filename(dir, "gone.txt", NULL), g_strdup("D"));
    GitState* st = git_state_new(statuses, dir, FALSE, 0, 0);
    return st;
}

typedef struct {
    GtkWidget* win;
    GtkWidget* view;
    GtkWidget* overlay; /* dir_preview_wrap()'s, or NULL */
    AppData* app;
} World;

/* The job done: no one but the app holds the preview's cancellable */
static void wait_job(World* w) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        GCancellable* c = w->app->preview_cancellable;
        if (c == NULL || G_OBJECT(c)->ref_count == 1) break;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    gtk_side_settle(w->win);
}

static const gchar* rel(const gchar* path) {
    if (path == NULL) return "NULL";
    return g_str_has_prefix(path, root) ? path + strlen(root) : path;
}

/* What each paintable of the buffer draws: its render node serialized, hashed */
static void paintables(GString* s, GtkTextBuffer* buffer) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buffer, &it);
    do {
        GdkPaintable* p = gtk_text_iter_get_paintable(&it);
        if (p == NULL) continue;
        GtkSnapshot* snap = gtk_snapshot_new();
        gdk_paintable_snapshot(p, snap, 16, 16);
        GskRenderNode* node = gtk_snapshot_free_to_node(snap);
        gchar* sum = NULL;
        if (node != NULL) {
            GBytes* bytes = gsk_render_node_serialize(node);
            sum = g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, bytes);
            g_bytes_unref(bytes);
            gsk_render_node_unref(node);
        }
        g_string_append_printf(s, "paintable @%d %s %dx%d\n", gtk_text_iter_get_offset(&it), sum != NULL ? sum : "-",
                               gdk_paintable_get_intrinsic_width(p), gdk_paintable_get_intrinsic_height(p));
        g_free(sum);
    } while (gtk_text_iter_forward_char(&it));
}

/* The run folder in the text as "<root>" */
static gchar* no_root(const gchar* text) {
    gchar** parts = g_strsplit(text, root, -1);
    gchar* out = g_strjoinv("<root>", parts);
    g_strfreev(parts);
    return out;
}

/* widget_dump() of w without the tooltip windows (shown or not as the
 * pointer of the X server happens to rest: not the module's), as
 * ipynb_side.h does */
static gchar* dump_no_tooltips(GtkWidget* w) {
    gchar* dump = widget_dump(w);
    gchar** lines = g_strsplit(dump, "\n", -1);
    g_free(dump);
    GString* out = g_string_new(NULL);
    gint skip = -1; /* the indent of the tooltip window being skipped */
    for (gint i = 0; lines[i] != NULL; i++) {
        gint indent = 0;
        while (lines[i][indent] == ' ') indent++;
        if (skip >= 0 && indent > skip) continue;
        skip = -1;
        if (g_str_has_prefix(lines[i] + indent, "GtkTooltipWindow")) {
            skip = indent;
            continue;
        }
        if (lines[i][0] != '\0') g_string_append_printf(out, "%s\n", lines[i]);
    }
    g_strfreev(lines);
    return g_string_free(out, FALSE);
}

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    text_dump_text(s, buffer);
    text_dump_tags(s, buffer);
    GtkWidget* buttons = g_object_get_data(G_OBJECT(w->view), "lookin-dir-buttons");
    if (buttons != NULL) {
        g_string_append_printf(s, "buttons visible %d folder %s\n", gtk_widget_get_visible(buttons),
                               rel(g_object_get_data(G_OBJECT(buttons), "lookin-dir-preview-path")));
    }
    g_string_append_printf(s, "wrap %d mono %d\n", gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w->view)),
                           gtk_text_view_get_monospace(GTK_TEXT_VIEW(w->view)));
    GtkAdjustment* h = gtk_scrollable_get_hadjustment(GTK_SCROLLABLE(w->view));
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w->view));
    g_string_append_printf(s, "scroll %.0f %.0f\n", h != NULL ? gtk_adjustment_get_value(h) : -1.0,
                           v != NULL ? gtk_adjustment_get_value(v) : -1.0);
    gchar* dump = dump_no_tooltips(w->win);
    g_string_append(s, dump);
    g_free(dump);
    gchar* out = no_root(s->str);
    g_string_free(s, TRUE);
    return out;
}

/* The messages logged, but GTK's own of the paintables' snapshots */
static gchar* logged(void) {
    gchar** parts = g_strsplit(gtk_side_logged(), "[log 128 snapshot symbolic icon using mask]", -1);
    gchar* out = g_strjoinv("", parts);
    g_strfreev(parts);
    return out;
}

static void record(World* w, const gchar* label) {
    gchar* st = state(w);
    GString* s = g_string_new(st);
    paintables(s, gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view)));
    gchar* log = logged();
    g_string_append_printf(s, "logged %s\n", log);
    g_free(log);
    gtk_side_record(label, s->str);
    g_string_free(s, TRUE);
    g_free(st);
}

static void show(World* w, const gchar* dir) {
    gchar* name = g_path_get_basename(dir);
    CALL(dir_preview_show)(w->app, name, dir);
    g_free(name);
}

static void cleanup(void) {
    gchar* argv[] = { "chmod", "-R", "u+rwx", root, NULL };
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL, NULL, NULL);
}

static void run(guint rounds) {
    /* The side's own folders, new (the run folder is both sides', and a
     * difference runs the sides again in it) */
    gchar* tree = g_strdup_printf("tree%d", gtk_side_me);
    root = g_build_filename(gtk_side_dir, tree, NULL);
    g_free(tree);
    cleanup();
    gchar* rm[] = { "rm", "-rf", root, NULL };
    g_spawn_sync(NULL, rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    now_s = g_get_real_time() / G_USEC_PER_SEC;
    g_mkdir_with_parents(root, 0755);
    make_big();
    gint next_folder = 0;
    for (guint round = 0; round < rounds; round++) {
        World w = { 0 };
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 500 + gtk_side_pick(400), 300 + gtk_side_pick(300));
        w.view = gtk_text_view_new();
        w.app = g_new0(AppData, 1);
        w.app->text_view = w.view;
        w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
        GtkWidget* sw = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), w.view);
        if (gtk_side_pick(5) > 0) {
            w.overlay = CALL(dir_preview_wrap)(w.app, sw);
            gtk_window_set_child(GTK_WINDOW(w.win), w.overlay);
        } else {
            gtk_window_set_child(GTK_WINDOW(w.win), sw);
        }
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state, &w);
        gtk_side_wait(w.win, 30);
        GPtrArray* folders = g_ptr_array_new_with_free_func(g_free);
        gint nf = 1 + gtk_side_pick(4);
        for (gint i = 0; i < nf; i++) g_ptr_array_add(folders, make_folder(next_folder++));
        g_ptr_array_add(folders, g_build_filename(root, "missing", NULL));
        g_ptr_array_add(folders, g_strdup(big));
        record(&w, "start");
        gint steps = 1 + gtk_side_pick(8);
        for (gint step = 0; step < steps; step++) {
            gint op = gtk_side_pick(12);
            const gchar* dir = g_ptr_array_index(folders, gtk_side_pick(4) == 0 ? (gint)folders->len - 1 - gtk_side_pick(2)
                                                                               : gtk_side_pick(nf));
            gchar* label = NULL;
            if (op <= 5) {
                w.app->show_hidden = gtk_side_pick(3) == 0;
                w.app->sort_mode = gtk_side_pick(5);
                if (gtk_side_pick(3) == 0) {
                    if (w.app->git_state != NULL) git_state_free(w.app->git_state);
                    w.app->git_state = gtk_side_pick(4) == 0 ? NULL : git_for(dir);
                }
                gboolean twice = gtk_side_pick(6) == 0;
                if (twice) show(&w, g_ptr_array_index(folders, gtk_side_pick(nf)));
                show(&w, dir);
                gboolean marker = gtk_side_pick(3) == 0;
                if (marker) {
                    GtkTextIter end;
                    gtk_text_buffer_get_end_iter(w.app->buffer, &end);
                    gtk_text_buffer_insert(w.app->buffer, &end, "MARKER\n", -1);
                }
                label = g_strdup_printf("show %s hidden %d sort %d twice %d marker %d git %d", rel(dir),
                                        w.app->show_hidden, w.app->sort_mode, twice, marker, w.app->git_state != NULL);
            } else if (op == 6) {
                /* The folder changed: a file added, or one touched */
                gchar* p = g_strdup_printf("%s/added%d.txt", dir, step);
                if (gtk_side_pick(2) == 0) write_file(p, (gsize)gtk_side_pick(5000), FALSE);
                else {
                    GPtrArray* list = sorted_names(dir);
                    if (list->len > 0) {
                        gchar* q = g_build_filename(dir, list->pdata[0], NULL);
                        touch_at(q, 1262304000 + step);
                        g_free(q);
                    }
                    g_ptr_array_unref(list);
                }
                g_free(p);
                label = g_strdup_printf("changed %s", rel(dir));
            } else if (op == 7) {
                GtkTextBuffer* b = gtk_text_buffer_new(NULL);
                gtk_text_view_set_buffer(GTK_TEXT_VIEW(w.view), b);
                w.app->buffer = b;
                g_object_unref(b);
                label = g_strdup("new buffer");
            } else if (op == 8) {
                GtkTextIter end;
                gtk_text_buffer_get_end_iter(w.app->buffer, &end);
                gtk_text_buffer_insert(w.app->buffer, &end, "edited", -1);
                label = g_strdup("edited");
            } else if (op == 9) {
                gint ww = 300 + gtk_side_pick(700), hh = 200 + gtk_side_pick(500);
                gtk_window_set_default_size(GTK_WINDOW(w.win), ww, hh);
                label = g_strdup_printf("resized %dx%d", ww, hh);
            } else if (op == 10) {
                /* Scrolled down: the next overview starts at the top again */
                GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w.view));
                if (v != NULL) gtk_adjustment_set_value(v, gtk_adjustment_get_upper(v));
                label = g_strdup("scrolled");
            } else {
                /* A shown folder and another before its job starts (the
                 * delay is 50 ms), or once it is done: only the last one
                 * drawn (a wait between the two would make the record hang
                 * on the speed of the side's thread) */
                show(&w, g_ptr_array_index(folders, gtk_side_pick(nf)));
                if (gtk_side_pick(2) == 0) gtk_side_wait(w.win, gtk_side_pick(20));
                else wait_job(&w);
                show(&w, dir);
                label = g_strdup_printf("show after a wait %s", rel(dir));
            }
            wait_job(&w);
            record(&w, label);
            g_free(label);
        }
        if (w.app->preview_cancellable != NULL) {
            g_cancellable_cancel(w.app->preview_cancellable);
            wait_job(&w);
            g_clear_object(&w.app->preview_cancellable);
        }
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 10);
        if (w.app->git_state != NULL) git_state_free(w.app->git_state);
        g_free(w.app);
        g_ptr_array_unref(folders);
    }
    cleanup();
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "dir_preview", run);
}

/* Differential test of path_copy (tools/rust_difftest.sh
 * src/core/path_copy.c), on the frame of gtk_side.h.
 *
 * Each side has its own folder (recorded as <d>): a repository (a .git
 * folder) with files and folders, a nested repository, files outside any.
 * Each round: an AppData with a window (or none: NULL). Random steps:
 * path_copy_has_relative() and path_copy() of a path (in the repository,
 * its root, below the nested one, outside, a missing file, a relative
 * path, "..", trailing slashes, "", NULL) and a kind (name, relative,
 * absolute, an unknown one). Compared after each step: the return value,
 * the clipboard's text, the notice (text, undo, serial); every message
 * logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "core/path_copy.h"
#include "core/app_events.h"
#include "gtk_side.h"

gboolean c_path_copy_has_relative(const gchar* path);
void c_path_copy(AppData* app, const gchar* path, PathCopyKind kind);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* base;

static gchar* plain(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(text);
    g_string_replace(s, base, "<d>", 0);
    return g_string_free(s, FALSE);
}

static void touch(const gchar* rel) {
    gchar* p = g_build_filename(base, rel, NULL);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(p, "x", 1, NULL);
    g_free(dir);
    g_free(p);
}

static void mkdirs(const gchar* rel) {
    gchar* p = g_build_filename(base, rel, NULL);
    g_mkdir_with_parents(p, 0700);
    g_free(p);
}

static const gchar* const RELS[] = {"repo/a.txt", "repo/src/main.c", "repo/src", "repo", "repo/", "repo/src/",
                                    "repo/sub/inner/x.md", "repo/sub", "repo/sub/inner", "out/b.txt", "out",
                                    "repo/missing.c", "repo/src/../a.txt", "repo/.git", "repo/.git/config",
                                    "repo/été ç.txt", "repo//src//main.c"};
static const gchar* const OTHERS[] = {"", "rel/a.txt", "..", "/", "/nonexistent/x", "a.txt", NULL};

static gchar* some_path(void) {
    if (gtk_side_pick(5) == 0) {
        const gchar* o = GTK_SIDE_SOME(OTHERS);
        return o != NULL ? g_strdup(o) : NULL;
    }
    return g_build_filename(base, GTK_SIDE_SOME(RELS), NULL);
}

static gchar* clipboard_text(GtkWidget* win) {
    GdkClipboard* cb = gtk_widget_get_clipboard(win);
    GdkContentProvider* p = gdk_clipboard_get_content(cb);
    if (p == NULL) return g_strdup("(none)");
    GValue v = G_VALUE_INIT;
    g_value_init(&v, G_TYPE_STRING);
    gchar* out = gdk_content_provider_get_value(p, &v, NULL) ? g_value_dup_string(&v) : g_strdup("(no value)");
    g_value_unset(&v);
    return out;
}

static void run(guint rounds) {
    base = g_build_filename(gtk_side_dir, C ? "c" : "rust", NULL);
    for (guint i = 0; i < G_N_ELEMENTS(RELS); i++) {
        if (g_str_has_suffix(RELS[i], ".txt") || g_str_has_suffix(RELS[i], ".c") || g_str_has_suffix(RELS[i], ".md")) {
            if (strstr(RELS[i], "missing") == NULL && strstr(RELS[i], "..") == NULL) touch(RELS[i]);
        }
    }
    mkdirs("repo/.git");
    touch("repo/.git/config");
    mkdirs("repo/sub/inner/.git");
    mkdirs("out");
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        GtkWidget* win = gtk_window_new();
        app->window = GTK_WINDOW(win);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 30);
        gint steps = 5 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gchar* path = some_path();
            gchar* pp = plain(path);
            gint what = gtk_side_pick(3);
            if (what == 0) {
                g_string_append_printf(s, "has relative %s: %d", pp, CALL(path_copy_has_relative)(path));
            } else {
                gint kind = gtk_side_pick(8) == 0 ? 3 : gtk_side_pick(3);
                gboolean none = gtk_side_pick(10) == 0;
                CALL(path_copy)(none ? NULL : app, path, (PathCopyKind)kind);
                g_string_append_printf(s, "copy %s kind %d app %d", pp, kind, !none);
            }
            gtk_side_wait(NULL, 5);
            gchar* clip = clipboard_text(win);
            gchar* cp = plain(clip);
            gboolean undo = FALSE;
            guint serial = 0;
            gchar* notice = plain(app_notice_get(app, &undo, &serial));
            g_string_append_printf(s, "\nclipboard %s\nnotice %s undo %d serial %u\n", cp, notice, undo, serial);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_free(notice);
            g_free(cp);
            g_free(clip);
            g_free(pp);
            g_free(path);
            g_string_free(s, TRUE);
        }
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 10);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "path_copy", run);
}

/* Differential test of notes_search (tools/rust_difftest.sh
 * src/notes/notes_search.c HEAD, with EXTRA_LDFLAGS="-Wl,--wrap=editor_open_at
 * -Wl,--wrap=canvas_view_open"): the old C (c_notes_search_area) and the
 * Rust, on the same random notes managers: 0 to 4 notebooks of 0 to 5 notes
 * of every type (file names or none, titles with markup and UTF-8, paths
 * shared or not), the app's manager NULL at times. Compared: the area's
 * exclude and XML name; describe() and open() of note paths, files in a
 * note's directory (a Canvas page), paths only starting as a note's,
 * notebook paths, a path of the trash, unknown ones, "" and NULL, with random lines
 * and columns: the results, the title, detail and icon name given, and the
 * calls of editor_open_at() and canvas_view_open() (wrapped: they log).
 *
 * usage: run <rounds> <seed> */
#include "notes/notes_search.h"
#include "notes/notes_store.h"
#include "editor/editor.h"
#include "canvas/canvas_view.h"

#include <string.h>

const SearchArea* c_notes_search_area(void);

static GRand* rnd;
static GString* out;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

EditorTab* __real_editor_open_at(AppData* app, const gchar* path, gint line, gint index);
EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index) {
    (void)app;
    g_string_append_printf(out, "[open %s %d %d]", path, line, index);
    return NULL;
}

GtkWidget* __real_canvas_view_open(AppData* app, const gchar* dir, const gchar* title);
GtkWidget* __wrap_canvas_view_open(AppData* app, const gchar* dir, const gchar* title) {
    (void)app;
    g_string_append_printf(out, "[canvas %s %s]", dir, title);
    return NULL;
}

static const gchar* const TITLES[] = {"Meeting", "a <b> & c", "été", "", "Tasks", "x"};
static const gchar* const EXTS[] = {".txt", ".md", ".org", ".canvas"};

static NotesManager* some_manager(GPtrArray* paths) {
    NotesManager* m = g_new0(NotesManager, 1);
    m->root = g_strdup("/notes");
    gint n_nb = pick(5);
    for (gint b = 0; b < n_nb; b++) {
        gchar* name = g_strdup_printf("nb%d%s", b, pick(4) == 0 ? " é" : "");
        gchar* dir = g_strdup_printf("/notes/%s", name);
        NotebookItem* nb = notebook_item_new(name, "book", dir);
        g_ptr_array_add(paths, g_strdup(dir));
        for (gint k = pick(6); k > 0; k--) {
            NoteType type = (NoteType)pick(NOTE_TYPE_COUNT);
            const gchar* title = TITLES[pick(G_N_ELEMENTS(TITLES))];
            gchar* file = g_strdup_printf("%s%d%s", title, k, EXTS[type]);
            gchar* path = pick(8) == 0 && paths->len > 0 ? g_strdup(g_ptr_array_index(paths, pick((gint)paths->len)))
                                                         : g_strdup_printf("%s/%s", dir, file);
            NoteItem* note = note_item_new(pick(5) == 0 ? NULL : file, title, path, type);
            nb->notes = g_list_append(nb->notes, note);
            g_ptr_array_add(paths, path);
            /* a file in a Canvas note's directory, or one whose name only starts as the note's */
            if (pick(2) == 0) g_ptr_array_add(paths, g_strconcat(path, pick(3) == 0 ? "x" : "/page.xml", NULL));
            g_free(file);
        }
        m->notebooks = g_list_append(m->notebooks, nb);
        g_free(name);
        g_free(dir);
    }
    g_ptr_array_add(paths, g_strdup("/notes/.trash/old.md"));
    g_ptr_array_add(paths, g_strdup("/elsewhere/x.md"));
    g_ptr_array_add(paths, g_strdup(""));
    return m;
}

static void call(const SearchArea* area, AppData* app, const gchar* path, gint line, gint column, gboolean describe) {
    g_string_append_printf(out, "area [%s] [%s] %s: ", area->exclude, area->xml_name, path != NULL ? path : "(null)");
    if (describe) {
        gchar* title = (gchar*)"unset";
        gchar* detail = (gchar*)"unset";
        gchar* icon = (gchar*)"unset";
        gboolean ok = area->describe(app, path, &title, &detail, &icon);
        g_string_append_printf(out, "describe %d", ok);
        if (ok) {
            g_string_append_printf(out, " [%s] [%s] [%s]", title, detail, icon);
            g_free(title);
            g_free(detail);
            g_free(icon);
        }
    } else {
        g_string_append_printf(out, "open %d", area->open(app, path, line, column));
    }
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    guint64 checks = 0, differences = 0;
    GString* logs[2] = {g_string_new(NULL), g_string_new(NULL)};
    const SearchArea* areas[2] = {c_notes_search_area(), notes_search_area()};
    for (guint round = 0; round < rounds; round++) {
        GPtrArray* paths = g_ptr_array_new_with_free_func(g_free);
        NotesManager* m = some_manager(paths);
        AppData* app = g_new0(AppData, 1);
        app->notes_mgr = pick(10) == 0 ? NULL : m;
        for (gint n = 0; n < 40; n++) {
            const gchar* path = pick(15) == 0 ? NULL : g_ptr_array_index(paths, pick((gint)paths->len));
            gint line = pick(100) - 2, column = pick(40) - 2;
            gboolean describe = pick(2);
            for (gint side = 0; side < 2; side++) {
                out = logs[side];
                g_string_truncate(out, 0);
                call(areas[side], app, path, line, column, describe);
            }
            checks++;
            if (strcmp(logs[0]->str, logs[1]->str) != 0) {
                differences++;
                if (differences < 6) g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, logs[0]->str, logs[1]->str);
            }
        }
        g_free(app);
        notes_store_free(m);
        g_ptr_array_unref(paths);
    }
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    return differences == 0 ? 0 : 1;
}

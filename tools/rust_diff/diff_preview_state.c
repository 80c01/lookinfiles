/* Differential test of preview_state (tools/rust_difftest.sh
 * src/preview/preview_state.c): the old C (c_preview_state_*) and the Rust
 * (preview_state_*), each on an AppData of its own (or NULL), through the
 * same random calls: set_file (paths and names from a small set, NULL,
 * empty, the current path or name given back), set_from_editor,
 * set_detected (kinds -1 to 30, encodings from a table of static strings
 * or NULL, content types or NULL, the current one given back), set_raw and
 * set_slides (0, 1, other true values), set_zoom, set_page (page above
 * pages too), free (then going on). After each step every getter is read
 * and logged (strings by text, the encoding by its index in the table).
 * Compared: the log of each step.
 *
 * usage: run <rounds> <seed> */
#include "preview/preview_state.h"

#include <stdlib.h>
#include <string.h>

const gchar* c_preview_state_path(const AppData* app);
const gchar* c_preview_state_name(const AppData* app);
void c_preview_state_set_file(AppData* app, const gchar* path, const gchar* name);
gboolean c_preview_state_from_editor(const AppData* app);
void c_preview_state_set_from_editor(AppData* app);
FileKind c_preview_state_kind(const AppData* app);
const gchar* c_preview_state_content_type(const AppData* app);
const gchar* c_preview_state_encoding(const AppData* app);
gboolean c_preview_state_set_detected(AppData* app, FileKind kind, const gchar* encoding, const gchar* content_type);
gboolean c_preview_state_raw(const AppData* app);
void c_preview_state_set_raw(AppData* app, gboolean raw);
gdouble c_preview_state_zoom(const AppData* app);
void c_preview_state_set_zoom(AppData* app, gdouble zoom);
gboolean c_preview_state_slides(const AppData* app);
void c_preview_state_set_slides(AppData* app, gboolean slides);
guint c_preview_state_page(const AppData* app);
guint c_preview_state_pages(const AppData* app);
void c_preview_state_set_page(AppData* app, guint page, guint pages);
void c_preview_state_free(AppData* app);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static const gchar* encodings[] = { "UTF-8", "ISO-8859-1", "UTF-16LE", "WINDOWS-1252" };
static const gchar* paths[] = { "/tmp/a.txt", "/home/u/b.md", "", "/x/é.png", "/a/b/c/d/e/f/g.pdf" };
static const gchar* names[] = { "a.txt", "b.md", "", "é.png", "g.pdf" };
static const gchar* types[] = { "text/plain", "text/markdown", "", "application/pdf", "text/plain" };

static gint encoding_index(const gchar* e) {
    if (e == NULL) return -1;
    for (guint i = 0; i < G_N_ELEMENTS(encodings); i++) {
        if (e == encodings[i]) return (gint)i;
    }
    return 99; /* another pointer */
}

#define CALL(f, ...) (rust ? preview_state_##f(__VA_ARGS__) : c_preview_state_##f(__VA_ARGS__))

static void dump(GString* out, gboolean rust, const AppData* app) {
    const gchar* p = CALL(path, app);
    const gchar* n = CALL(name, app);
    const gchar* t = CALL(content_type, app);
    g_string_append_printf(out, " {path %s name %s editor %d kind %d type %s enc %d raw %d zoom %.17g slides %d page %u/%u}",
                           p != NULL ? p : "(null)", n != NULL ? n : "(null)", CALL(from_editor, app),
                           (gint)CALL(kind, app), t != NULL ? t : "(null)", encoding_index(CALL(encoding, app)),
                           CALL(raw, app), CALL(zoom, app), CALL(slides, app), CALL(page, app), CALL(pages, app));
}

/* One step with the values drawn by the caller (the same on both sides) */
static void step(GString* out, gboolean rust, AppData* app, gint op, gint a, gint b, guint32 r) {
    AppData* target = app;
    switch (op) {
    case 0:
    case 1:
    case 2: {
        const gchar* path = a < 5 ? paths[a] : a == 5 ? NULL : CALL(path, app);
        const gchar* name = b < 5 ? names[b] : b == 5 ? NULL : CALL(name, app);
        CALL(set_file, target, path, name);
        break;
    }
    case 3: CALL(set_from_editor, target); break;
    case 4:
    case 5:
    case 6: {
        FileKind kind = (FileKind)(pick(4) == 0 ? pick(32) - 1 : pick(4));
        const gchar* enc = a < 4 ? encodings[a] : NULL;
        const gchar* type = b < 5 ? types[b] : b == 5 ? NULL : CALL(content_type, app);
        g_string_append_printf(out, " changed %d", CALL(set_detected, target, kind, enc, type));
        break;
    }
    case 7: CALL(set_raw, target, a == 0 ? 0 : a == 1 ? 1 : (gboolean)r); break;
    case 8: CALL(set_slides, target, a == 0 ? 0 : a == 1 ? 1 : (gboolean)r); break;
    case 9: {
        gdouble zooms[] = { 1.0, 0.1, 8.0, 1.25, -1.0, 0.0, (gdouble)r / 1000.0 };
        CALL(set_zoom, target, zooms[a % G_N_ELEMENTS(zooms)]);
        break;
    }
    case 10: {
        guint page = a < 3 ? (guint)a : r % 20, pages = b < 3 ? (guint)b : (r >> 8) % 20;
        if (b == 6) pages = G_MAXUINT;
        CALL(set_page, target, page, pages);
        break;
    }
    case 11:
        if (pick(4) == 0) {
            CALL(free, NULL);
            break;
        }
        /* fall through */
    default: CALL(free, target); break;
    }
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    GString* logs[2] = { g_string_new(NULL), g_string_new(NULL) };
    for (guint round = 0; round < rounds; round++) {
        AppData* apps[2] = { g_new0(AppData, 1), g_new0(AppData, 1) };
        for (gint n = pick(80); n > 0; n--) {
            gint op = pick(13);
            gint a = pick(7), b = pick(7);
            guint32 r = g_rand_int(rnd);
            /* The same draws of step() on both sides: save the generator */
            GRand* saved = g_rand_copy(rnd);
            for (gint side = 0; side < 2; side++) {
                if (side == 1) {
                    g_rand_free(rnd);
                    rnd = g_rand_copy(saved);
                }
                g_string_truncate(logs[side], 0);
                step(logs[side], side, apps[side], op, a, b, r);
                dump(logs[side], side, apps[side]);
                dump(logs[side], side, NULL);
            }
            g_rand_free(saved);
            checks++;
            if (strcmp(logs[0]->str, logs[1]->str) != 0) {
                differences++;
                if (differences < 6) {
                    g_print("DIFF round %u op %d (%d %d)\n  C:    %s\n  Rust: %s\n", round, op, a, b, logs[0]->str,
                            logs[1]->str);
                }
            }
        }
        c_preview_state_free(apps[0]);
        preview_state_free(apps[1]);
        g_assert_null(apps[0]->preview_state);
        g_assert_null(apps[1]->preview_state);
        g_free(apps[0]);
        g_free(apps[1]);
    }
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_string_free(logs[0], TRUE);
    g_string_free(logs[1], TRUE);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

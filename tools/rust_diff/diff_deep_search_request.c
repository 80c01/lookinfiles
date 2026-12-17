/* Differential test of deep_search_request (tools/rust_difftest.sh
 * src/search/deep_search_request.c), on the frame of gtk_side.h, linked
 * with -Wl,--wrap=deep_search_tab_run_saved: the Deep Search tab is not
 * opened, the criteria it is given are recorded instead.
 *
 * Each round, random steps: deep_search_request_run() with a NULL app, no
 * request, or a request of random fields (NULL, empty, sizes, dates,
 * extensions, globs, a NULL folder). Compared after each step: whether the
 * tab was asked to run, every field of the SavedDeepSearch it was given
 * (and that the request was left as it was); every message logged.
 *
 * usage: EXTRA_LDFLAGS=-Wl,--wrap=deep_search_tab_run_saved run <rounds> <seed> (gtk_side.h) */
#include "search/deep_search_request.h"
#include "search/deep_search_store.h"
#include "gtk_side.h"

void c_deep_search_request_run(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* asked;

static void str_field(GString* s, const gchar* name, const gchar* v) {
    g_string_append_printf(s, " %s=%s", name, v != NULL ? v : "(null)");
}

void __wrap_deep_search_tab_run_saved(AppData* app, const SavedDeepSearch* saved);
void __wrap_deep_search_tab_run_saved(AppData* app, const SavedDeepSearch* saved) {
    g_string_append_printf(asked, "run app %d", app != NULL);
    str_field(asked, "folder", saved->folder);
    g_string_append_printf(asked, " current %d", saved->use_current_folder);
    str_field(asked, "name", saved->name);
    str_field(asked, "ext", saved->extensions);
    g_string_append_printf(asked, " family %d", saved->family);
    str_field(asked, "content", saved->content);
    g_string_append_printf(asked, " opts %d %d %d %d kind %d", saved->content_opts.match_case,
                           saved->content_opts.whole_word, saved->content_opts.regex, saved->content_opts.fuzzy,
                           saved->kind);
    str_field(asked, "min", saved->min_size);
    str_field(asked, "max", saved->max_size);
    str_field(asked, "after", saved->after);
    str_field(asked, "before", saved->before);
    str_field(asked, "exclude", saved->exclude);
    str_field(asked, "depth", saved->depth);
    g_string_append_printf(asked, " hidden %d onefs %d\n", saved->hidden, saved->one_filesystem);
}

static const gchar* const FOLDERS[] = {"/tmp", "/", "/home/me/Pictures", "", "relative/dir", "/a b/ç", NULL};
static const gchar* const EXTS[] = {"c, h", "jpg", "", ".png,.gif", NULL, NULL};
static const gchar* const SIZES[] = {"1024", "10M", "0", "", "1.5G", "abc", NULL, NULL};
static const gchar* const DATES[] = {"7d", "today", "2024-01-31", "", "yesterday", NULL, NULL};
static const gchar* const EXCLUDES[] = {"/build, /a/b.c", "*.o", "", NULL, NULL};

static void run(guint rounds) {
    asked = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        for (gint step = 0; step < 20; step++) {
            gint what = gtk_side_pick(10);
            DeepSearchRequest r = {GTK_SIDE_SOME(FOLDERS), GTK_SIDE_SOME(EXTS), GTK_SIDE_SOME(SIZES),
                                   GTK_SIDE_SOME(SIZES), GTK_SIDE_SOME(DATES), GTK_SIDE_SOME(DATES),
                                   GTK_SIDE_SOME(EXCLUDES)};
            DeepSearchRequest copy = r;
            app->deep_search_request = what == 0 ? NULL : &r;
            CALL(deep_search_request_run)(what == 1 ? NULL : app);
            g_string_append_printf(asked, "same request %d kept %d", memcmp(&r, &copy, sizeof r) == 0,
                                   app->deep_search_request == (what == 0 ? NULL : &r));
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, step, what);
            gtk_side_record(label, asked->str);
            g_string_truncate(asked, 0);
            g_free(label);
            app->deep_search_request = NULL;
        }
        g_free(app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "deep_search_request", run);
}

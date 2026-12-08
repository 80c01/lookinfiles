/* Unit tests of disk_usage_stats (rust/lookin/src/diskuse/disk_usage_stats.rs),
 * on a folder written and read here: the note before a scan; the sections
 * in order (overview, kinds, sizes, ages, extensions, largest files, the
 * unreadable entries); the overview's facts; a largest file revealed by its
 * path, an age, an extension and a size group searched below the folder
 * (not "(none)", nothing without a search handler); the room of a work
 * tree (its top as shown, a mode button per tally, no row for an empty
 * untracked tally, the largest ignored entries); a tree read with a git
 * filter (what it counted, the way back, the groups not searchable); calls
 * on NULL and on another widget. Needs a display: skipped without one. */
#include "diskuse/disk_usage_stats.h"
#include "core/disk_stats.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>
#include <unistd.h>

static GString* calls;

static void on_reveal(gpointer data, const gchar* path) {
    (void)data;
    g_string_append_printf(calls, "[reveal %s]", path);
}

static void on_filter(gpointer data, GitFilterMode mode) {
    (void)data;
    g_string_append_printf(calls, "[filter %d]", mode);
}

static void on_search(gpointer data, DeepSearchRequest* r) {
    (void)data;
    g_string_append_printf(calls, "[search %s ext %s min %s max %s after %s before %s]", r->folder,
                           r->extensions ? r->extensions : "-", r->min_size ? r->min_size : "-",
                           r->max_size ? r->max_size : "-", r->after ? r->after : "-", r->before ? r->before : "-");
}

/* Every label under w with css (NULL: any), in order, "|" between */
static void labels_rec(GtkWidget* w, const gchar* css, GString* out) {
    if (GTK_IS_LABEL(w) && (css == NULL || gtk_widget_has_css_class(w, css))) {
        g_string_append_printf(out, "%s|", gtk_label_get_text(GTK_LABEL(w)));
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        labels_rec(c, css, out);
    }
}

static gchar* labels(GtkWidget* w, const gchar* css) {
    GString* out = g_string_new(NULL);
    labels_rec(w, css, out);
    return g_string_free(out, FALSE);
}

static void assert_labels(GtkWidget* w, const gchar* css, const gchar* want) {
    gchar* got = labels(w, css);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
}

static gboolean has_label(GtkWidget* w, const gchar* text) {
    gchar* all = labels(w, NULL);
    gchar* needle = g_strdup_printf("|%s|", text);
    gchar* hay = g_strconcat("|", all, NULL);
    gboolean found = strstr(hay, needle) != NULL;
    g_free(hay);
    g_free(needle);
    g_free(all);
    return found;
}

/* The label just after the label named name (a fact's value) */
static GtkWidget* find_label(GtkWidget* w, const gchar* text) {
    if (GTK_IS_LABEL(w) && g_strcmp0(gtk_label_get_text(GTK_LABEL(w)), text) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_label(c, text);
        if (found != NULL) return found;
    }
    return NULL;
}

static const gchar* fact(GtkWidget* stats, const gchar* name) {
    GtkWidget* n = find_label(stats, name);
    g_assert_nonnull(n);
    GtkWidget* v = gtk_widget_get_next_sibling(n);
    return gtk_label_get_text(GTK_LABEL(v));
}

/* The button whose label is text, NULL if none */
static GtkWidget* button(GtkWidget* stats, const gchar* text) {
    GtkWidget* l = find_label(stats, text);
    return l != NULL ? gtk_widget_get_ancestor(l, GTK_TYPE_BUTTON) : NULL;
}

static void click(GtkWidget* stats, const gchar* text) {
    GtkWidget* b = button(stats, text);
    g_assert_nonnull(b);
    g_signal_emit_by_name(b, "clicked");
}

static GtkWidget* first_area(GtkWidget* w) {
    if (GTK_IS_DRAWING_AREA(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = first_area(c);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkEventController* keys_of(GtkWidget* w) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) found = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static void write_file(const gchar* dir, const gchar* name, gsize size) {
    gchar* path = g_build_filename(dir, name, NULL);
    gchar* data = g_malloc0(size + 1);
    g_assert_true(g_file_set_contents(path, data, (gssize)size, NULL));
    g_free(data);
    g_free(path);
}

/* root: a.c (3000), b.c (100), img.png (50000), README (10), e.txt (0),
 * sub/x.mp4 (200000), locked/ unreadable (not as root) */
static gchar* folder_new(gboolean* locked) {
    gchar* root = g_dir_make_tmp("test_du_stats_XXXXXX", NULL);
    write_file(root, "a.c", 3000);
    write_file(root, "b.c", 100);
    write_file(root, "img.png", 50000);
    write_file(root, "README", 10);
    write_file(root, "e.txt", 0);
    gchar* sub = g_build_filename(root, "sub", NULL);
    g_mkdir(sub, 0755);
    write_file(sub, "x.mp4", 200000);
    g_free(sub);
    *locked = getuid() != 0;
    if (*locked) {
        gchar* l = g_build_filename(root, "locked", NULL);
        g_mkdir(l, 0);
        g_free(l);
    }
    return root;
}

static void folder_free(gchar* root) {
    gchar* cmd = g_strdup_printf("chmod -R u+rwx '%s' && rm -rf '%s'", root, root);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(root);
}

static void test_scan(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    gboolean locked = FALSE;
    gchar* root = folder_new(&locked);
    DiskScan* scan = disk_scan_new(root, TRUE);
    disk_scan_run(scan, NULL);

    GtkWidget* stats = disk_usage_stats_new(on_reveal, on_filter, on_search, NULL);
    GtkWidget* win = display_test_window(stats);
    assert_labels(stats, NULL, "The statistics come once the folder is read|");
    disk_usage_stats_show(stats, scan, NULL, GIT_FILTER_NONE);
    assert_labels(stats, "du-section",
                  locked ? "Overview|By Kind|By Size|By Last Change|By Extension|Largest Files|Unreadable (1 entry)|"
                         : "Overview|By Kind|By Size|By Last Change|By Extension|Largest Files|");
    g_assert_cmpstr(fact(stats, "Files"), ==, "6");
    g_assert_cmpstr(fact(stats, "Folders"), ==, locked ? "2" : "1");
    g_assert_cmpstr(fact(stats, "Empty files"), ==, "1");
    gchar* size = g_format_size(253110);
    g_assert_cmpstr(fact(stats, "Size"), ==, size);
    g_free(size);
    gchar* avg = g_format_size(253110 / 6);
    g_assert_cmpstr(fact(stats, "Average file"), ==, avg);
    g_free(avg);
    g_assert_false(has_label(stats, "Symbolic links"));
    g_assert_true(g_str_has_prefix(fact(stats, "Deepest folder"), "1 level: "));

    /* The largest file: its path below the folder, revealed in full */
    GtkWidget* largest = button(stats, "sub/x.mp4");
    g_assert_nonnull(largest);
    gchar* tip = g_strdup_printf("Show in Explorer: %s/sub/x.mp4", root);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(largest), ==, tip);
    g_free(tip);
    g_signal_emit_by_name(largest, "clicked");
    gchar* want = g_strdup_printf("[reveal %s/sub/x.mp4]", root);
    g_assert_cmpstr(calls->str, ==, want);
    g_free(want);
    g_string_truncate(calls, 0);

    /* An extension, an age, a size group: searched below the folder */
    click(stats, ".c");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(stats, ".c")), ==,
                    ".c\nList These Files in Deep Search (Click / Enter)");
    g_assert_null(button(stats, "(none)"));
    g_assert_true(has_label(stats, "(none)"));
    click(stats, "Less than a day");
    g_assert_null(button(stats, "Over 3 years")); /* no file */
    gchar *after = NULL, *before = NULL;
    disk_age_criteria(DISK_AGE_DAY, &after, &before);
    want = g_strdup_printf("[search %s ext c min - max - after - before -][search %s ext - min - max - after %s before %s]",
                           root, root, after ? after : "-", before ? before : "-");
    g_assert_cmpstr(calls->str, ==, want);
    g_free(want);
    g_free(after);
    g_free(before);
    g_string_truncate(calls, 0);
    /* The size histogram: Enter on the empty files' group, then on an
     * empty group (1 to 10 MB): nothing */
    GtkWidget* chart = first_area(stats);
    g_assert_true(gtk_widget_get_focusable(chart));
    gboolean handled = FALSE;
    GtkEventController* keys = keys_of(chart);
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Home, 0, 0, &handled);
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Return, 0, 0, &handled);
    for (gint i = 0; i < DISK_SIZE_1M; i++) g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Right, 0, 0, &handled);
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Return, 0, 0, &handled);
    gchar *min = NULL, *max = NULL;
    disk_size_criteria(DISK_SIZE_EMPTY, &min, &max);
    want = g_strdup_printf("[search %s ext - min %s max %s after - before -]", root, min ? min : "-", max ? max : "-");
    g_assert_cmpstr(calls->str, ==, want);
    g_free(min);
    g_free(max);
    g_free(want);
    g_string_truncate(calls, 0);

    /* Without a search handler: no group to click */
    GtkWidget* plain = disk_usage_stats_new(on_reveal, on_filter, NULL, NULL);
    g_object_ref_sink(plain);
    disk_usage_stats_show(plain, scan, NULL, GIT_FILTER_NONE);
    g_assert_null(button(plain, ".c"));
    g_assert_null(button(plain, "Less than a day"));
    g_assert_nonnull(button(plain, "sub/x.mp4"));
    g_object_unref(plain);

    /* Back to the note */
    disk_usage_stats_show(stats, NULL, NULL, GIT_FILTER_NONE);
    assert_labels(stats, NULL, "The statistics come once the folder is read|");
    /* Calls on NULL and on another widget */
    disk_usage_stats_show(NULL, scan, NULL, GIT_FILTER_NONE);
    GtkWidget* label = g_object_ref_sink(gtk_label_new("x"));
    disk_usage_stats_show(label, scan, NULL, GIT_FILTER_NONE);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "x");
    g_object_unref(label);
    gtk_window_destroy(GTK_WINDOW(win));
    disk_scan_free(scan);
    folder_free(root);
    g_string_free(calls, TRUE);
}

static void test_git(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    gboolean locked = FALSE;
    gchar* root = folder_new(&locked);
    DiskScan* scan = disk_scan_new(root, TRUE);
    disk_scan_run(scan, NULL);
    GtkWidget* stats = disk_usage_stats_new(on_reveal, on_filter, on_search, NULL);
    GtkWidget* win = display_test_window(stats);

    GitSpace git = {0};
    git.top = g_strdup("/repo");
    git.top_shown = g_strdup("machine:/repo");
    git.inside = TRUE;
    git.tracked = (DiskTally){3100, 2};
    git.ignored = (DiskTally){200000, 1};
    git.history = (DiskTally){5000, 9};
    git.ignored_top = g_array_new(FALSE, TRUE, sizeof(GitSpaceEntry));
    git.tracked_top = g_array_new(FALSE, TRUE, sizeof(GitSpaceEntry));
    GitSpaceEntry e = {g_build_filename(root, "sub", NULL), 200000, 1, TRUE};
    g_array_append_val(git.ignored_top, e);
    disk_usage_stats_show(stats, scan, &git, GIT_FILTER_NONE);
    gchar* sections = labels(stats, "du-section");
    g_assert_true(g_str_has_prefix(sections, "Overview|Git Repository|By Kind|"));
    g_assert_nonnull(strstr(sections, "|Largest Files|Largest Ignored Entries|"));
    g_assert_null(strstr(sections, "Largest Tracked Files"));
    g_free(sections);
    g_assert_cmpstr(fact(stats, "Repository"), ==, "machine:/repo");
    g_assert_null(button(stats, "Untracked"));
    g_assert_true(has_label(stats, "History (.git)"));
    g_assert_null(button(stats, "History (.git)"));
    g_assert_false(has_label(stats, "Submodules, nested repositories"));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(stats, "Tracked")), ==,
                    "Count Only the Repository Files (Tracked and Untracked)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(stats, "Ignored")), ==, "Count Only the Ignored Files");
    click(stats, "Tracked");
    click(stats, "Ignored");
    click(stats, "sub");
    gchar* want = g_strdup_printf("[filter 1][filter 2][reveal %s/sub]", root);
    g_assert_cmpstr(calls->str, ==, want);
    g_free(want);
    g_string_truncate(calls, 0);
    /* Untracked files: a row; outside the tree: no top */
    git.untracked = (DiskTally){0, 4};
    git.inside = FALSE;
    disk_usage_stats_show(stats, scan, &git, GIT_FILTER_NONE);
    g_assert_nonnull(button(stats, "Untracked"));
    g_assert_null(find_label(stats, "Repository"));
    /* No top as shown: the top */
    git.inside = TRUE;
    g_clear_pointer(&git.top_shown, g_free);
    disk_usage_stats_show(stats, scan, &git, GIT_FILTER_NONE);
    g_assert_cmpstr(fact(stats, "Repository"), ==, "/repo");

    /* A tree read with a filter: its groups cannot be searched */
    disk_usage_stats_show(stats, scan, NULL, GIT_FILTER_REPO);
    g_assert_cmpstr(fact(stats, "Counted"), ==, "The repository files (tracked and untracked)");
    g_assert_null(button(stats, ".c"));
    g_assert_null(button(stats, "Less than a day"));
    g_assert_false(gtk_widget_get_focusable(first_area(stats)));
    click(stats, "Count All Files");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(stats, "Count All Files")), ==, "Count All Files Again");
    disk_usage_stats_show(stats, scan, NULL, GIT_FILTER_IGNORED);
    g_assert_cmpstr(fact(stats, "Counted"), ==, "The ignored files");
    g_assert_cmpstr(calls->str, ==, "[filter 0]");
    gtk_window_destroy(GTK_WINDOW(win));
    g_free(e.path);
    g_array_unref(git.ignored_top);
    g_array_unref(git.tracked_top);
    g_free(git.top);
    disk_scan_free(scan);
    folder_free(root);
    g_string_free(calls, TRUE);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/disk_usage_stats/scan", test_scan);
    g_test_add_func("/disk_usage_stats/git", test_git);
    return g_test_run();
}

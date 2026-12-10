/* Unit tests of bookmark_dialog (rust/lookin/src/explorer/bookmark_dialog.rs):
 * the target helpers (a path under HOME shown with '~', saved workspaces
 * and searches, URIs kept, file:// URIs and '~' turned into paths, a path
 * relative to base_dir, the default name from a URL's host or a file
 * name) and the dialogs, answered from a timeout: the message dialog (its
 * default button, OK, Cancel, dismissed), the bookmark dialog (a blank
 * location refused with the error class, cleared on typing, the "Current
 * Directory" button, the name defaulting to the location's, the folder
 * chosen, Remove) and the folder dialog (a blank name refused, the icon
 * chosen, no location). Needs a display: skipped without one. */
#include "explorer/bookmark_dialog.h"
#include "core/app_events.h"
#include "notes/notebook_icons.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static GtkWidget* win;

/* What the timeout does with the dialog: texts typed into the entries
 * (NULL: as they are), the "Current Directory" button clicked, the
 * folder and icon chosen (-1: as they are), then the response; a refused
 * OK is answered by the next one */
typedef struct {
    const gchar* name;
    const gchar* location;
    gboolean current_dir;
    gint folder;
    gint icon;
    gboolean show_after; /* the dialog described again once typed */
    gint response;
} Answer;

static const Answer* answers;
static guint n_answers;
static guint next_answer;
static GString* seen;

static GtkWidget* find_dialog(GtkWidget* w) {
    GtkWidget* found = APP_IS_DIALOG(w) ? w : NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* in = find_dialog(c);
        if (in != NULL) found = in;
    }
    return found;
}

static void collect(GtkWidget* w, GType type, GPtrArray* out) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect(c, type, out);
    }
}

/* The dialog's entries: "[text|error|editable]" each, the labels of its
 * buttons ('*' the default one) */
static void describe(GtkWidget* dialog) {
    GPtrArray* entries = g_ptr_array_new();
    collect(dialog, GTK_TYPE_ENTRY, entries);
    for (guint i = 0; i < entries->len; i++) {
        GtkWidget* e = entries->pdata[i];
        const gchar* t = gtk_editable_get_text(GTK_EDITABLE(e));
        const gchar* home = g_get_home_dir();
        g_string_append_printf(seen, "[%s|%d|%d]", g_str_has_prefix(t, home) ? "<home>" : t,
                               gtk_widget_has_css_class(e, "error"), gtk_editable_get_editable(GTK_EDITABLE(e)));
    }
    g_ptr_array_unref(entries);
    GPtrArray* buttons = g_ptr_array_new();
    collect(dialog, GTK_TYPE_BUTTON, buttons);
    for (guint i = 0; i < buttons->len; i++) {
        GtkWidget* b = buttons->pdata[i];
        const gchar* label = gtk_button_get_label(GTK_BUTTON(b));
        if (label != NULL && !GTK_IS_TOGGLE_BUTTON(b)) {
            g_string_append_printf(seen, " <%s%s>", label, gtk_widget_has_css_class(b, "default") ? "*" : "");
        }
    }
    g_ptr_array_unref(buttons);
}

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog(gtk_window_get_child(GTK_WINDOW(win)));
    if (dialog == NULL || next_answer >= n_answers) return G_SOURCE_CONTINUE;
    const Answer* a = &answers[next_answer++];
    g_string_append(seen, "{");
    describe(dialog);
    g_string_append(seen, "}");
    GPtrArray* entries = g_ptr_array_new();
    collect(dialog, GTK_TYPE_ENTRY, entries);
    if (a->name != NULL) gtk_editable_set_text(entries->pdata[0], a->name);
    if (a->location != NULL) gtk_editable_set_text(entries->pdata[1], a->location);
    g_ptr_array_unref(entries);
    if (a->current_dir) {
        GPtrArray* buttons = g_ptr_array_new();
        collect(dialog, GTK_TYPE_BUTTON, buttons);
        for (guint i = 0; i < buttons->len; i++) {
            if (g_strcmp0(gtk_button_get_label(buttons->pdata[i]), "Current Directory") == 0) {
                g_signal_emit_by_name(buttons->pdata[i], "clicked");
            }
        }
        g_ptr_array_unref(buttons);
    }
    if (a->folder >= 0) {
        GPtrArray* dd = g_ptr_array_new();
        collect(dialog, GTK_TYPE_DROP_DOWN, dd);
        gtk_drop_down_set_selected(dd->pdata[0], (guint)a->folder);
        g_ptr_array_unref(dd);
    }
    if (a->icon >= 0) {
        GPtrArray* grids = g_ptr_array_new();
        collect(dialog, GTK_TYPE_GRID, grids);
        GPtrArray* toggles = g_ptr_array_new();
        collect(grids->pdata[0], GTK_TYPE_TOGGLE_BUTTON, toggles);
        gtk_toggle_button_set_active(toggles->pdata[a->icon], TRUE);
        g_ptr_array_unref(toggles);
        g_ptr_array_unref(grids);
    }
    if (a->show_after) {
        g_string_append(seen, "=>{");
        describe(dialog);
        g_string_append(seen, "}");
    }
    if (a->response == APP_RESPONSE_DELETE_EVENT) app_dialog_dismiss_top(GTK_WINDOW(win));
    else app_dialog_response(APP_DIALOG(dialog), a->response);
    return G_SOURCE_CONTINUE;
}

static AppData* setup(const Answer* list, guint n, const gchar* base_dir) {
    answers = list;
    n_answers = n;
    next_answer = 0;
    g_string_truncate(seen, 0);
    AppData* app = g_new0(AppData, 1);
    win = gtk_window_new();
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(gtk_label_new("x")));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app->base_dir = g_strdup(base_dir);
    return app;
}

static void teardown(AppData* app) {
    g_assert_cmpuint(next_answer, ==, n_answers);
    gtk_window_destroy(GTK_WINDOW(win));
    win = NULL;
    g_free(app->base_dir);
    app_events_free(app);
    g_free(app);
    while (g_main_context_iteration(NULL, FALSE)) {
    }
}

static gchar* under_home(const gchar* rel) {
    return g_build_filename(g_get_home_dir(), rel, NULL);
}

static void test_display_location(void) {
    gchar* s = bookmark_display_location(NULL);
    g_assert_cmpstr(s, ==, "");
    g_free(s);
    gchar* p = under_home("projects/a");
    s = bookmark_display_location(p);
    g_assert_cmpstr(s, ==, "~/projects/a");
    g_free(s);
    g_free(p);
    s = bookmark_display_location(g_get_home_dir());
    g_assert_cmpstr(s, ==, "~");
    g_free(s);
    /* A sibling of HOME with its name as a prefix is not under it */
    p = g_strdup_printf("%s2/x", g_get_home_dir());
    s = bookmark_display_location(p);
    g_assert_cmpstr(s, ==, p);
    g_free(s);
    g_free(p);
    p = g_strdup_printf("%s\\x", g_get_home_dir());
    s = bookmark_display_location(p);
    g_assert_cmpstr(s, ==, "~\\x");
    g_free(s);
    g_free(p);
    s = bookmark_display_location("lookinfiles-session://0123abcd");
    g_assert_cmpstr(s, ==, "Saved workspace");
    g_free(s);
    s = bookmark_display_location("lookinfiles-search://deadbeef");
    g_assert_cmpstr(s, ==, "Saved search");
    g_free(s);
    /* An invalid id: a URI as it is */
    s = bookmark_display_location("lookinfiles-search://XYZ");
    g_assert_cmpstr(s, ==, "lookinfiles-search://XYZ");
    g_free(s);
    s = bookmark_display_location("/etc/hosts");
    g_assert_cmpstr(s, ==, "/etc/hosts");
    g_free(s);
}

static void test_normalize_target(void) {
    g_assert_null(bookmark_normalize_target(NULL, NULL));
    g_assert_null(bookmark_normalize_target(" \t\n ", "/tmp"));
    gchar* s = bookmark_normalize_target("  https://example.org/a b ", NULL);
    g_assert_cmpstr(s, ==, "https://example.org/a b");
    g_free(s);
    s = bookmark_normalize_target("file:///tmp/a%20b/../c", NULL);
    g_assert_cmpstr(s, ==, "/tmp/c");
    g_free(s);
    s = bookmark_normalize_target("FILE:///etc/hosts", NULL);
    g_assert_cmpstr(s, ==, "/etc/hosts");
    g_free(s);
    /* A file URI GLib cannot turn into a path stays a URI */
    s = bookmark_normalize_target("file:///a%2Fb", NULL);
    g_assert_cmpstr(s, ==, "file:///a%2Fb");
    g_free(s);
    gchar* p = under_home("w/x");
    s = bookmark_normalize_target("~/w/./x/", "/tmp");
    g_assert_cmpstr(s, ==, p);
    g_free(s);
    g_free(p);
    s = bookmark_normalize_target("~", NULL);
    g_assert_cmpstr(s, ==, g_get_home_dir());
    g_free(s);
    s = bookmark_normalize_target("sub/../d", "/srv/base");
    g_assert_cmpstr(s, ==, "/srv/base/d");
    g_free(s);
    /* "~x" is a name, a relative base_dir is ignored (the current folder) */
    gchar* cwd = g_get_current_dir();
    p = g_build_filename(cwd, "~x", NULL);
    s = bookmark_normalize_target("~x", "rel/dir");
    g_assert_cmpstr(s, ==, p);
    g_free(s);
    g_free(p);
    g_free(cwd);
    s = bookmark_normalize_target("/a//b/../c", NULL);
    g_assert_cmpstr(s, ==, "/a/c");
    g_free(s);
}

static void test_default_name(void) {
    gchar* s = bookmark_default_name(NULL);
    g_assert_cmpstr(s, ==, "");
    g_free(s);
    s = bookmark_default_name("");
    g_assert_cmpstr(s, ==, "");
    g_free(s);
    s = bookmark_default_name("https://user@www.example.org:8080/p?q");
    g_assert_cmpstr(s, ==, "www.example.org");
    g_free(s);
    s = bookmark_default_name("mailto://");
    g_assert_cmpstr(s, ==, "mailto://");
    g_free(s);
    s = bookmark_default_name("/home/u/projects/");
    g_assert_cmpstr(s, ==, "projects");
    g_free(s);
    s = bookmark_default_name("/");
    g_assert_cmpstr(s, ==, "/");
    g_free(s);
}

static void test_message(void) {
    if (no_display()) return;
    const Answer ok[] = {{.folder = -1, .icon = -1, .response = APP_RESPONSE_OK}};
    AppData* app = setup(ok, 1, NULL);
    guint id = g_timeout_add(10, drive, NULL);
    g_assert_true(bookmark_message(app, "Title", "Text", "_Remove", "_Keep"));
    g_source_remove(id);
    g_assert_cmpstr(seen->str, ==, "{ <_Keep*> <_Remove>}");
    teardown(app);

    const Answer dismissed[] = {{.folder = -1, .icon = -1, .response = APP_RESPONSE_DELETE_EVENT}};
    app = setup(dismissed, 1, NULL);
    id = g_timeout_add(10, drive, NULL);
    g_assert_false(bookmark_message(app, "Title", "Text", "_OK", NULL));
    g_source_remove(id);
    g_assert_cmpstr(seen->str, ==, "{ <_OK*>}");
    teardown(app);

    const Answer cancel[] = {{.folder = -1, .icon = -1, .response = APP_RESPONSE_CANCEL}};
    app = setup(cancel, 1, NULL);
    id = g_timeout_add(10, drive, NULL);
    g_assert_false(bookmark_message(app, "Title", "Text", "_OK", "_Cancel"));
    g_source_remove(id);
    teardown(app);
}

static const gchar* const FOLDERS[] = {"(top)", "Work", "Play", NULL};

static void test_link_dialog(void) {
    if (no_display()) return;
    /* A blank location refused (error class), then typed: the name
     * defaults to the file name, the folder chosen */
    const Answer answers1[] = {
        {.location = "  ", .folder = -1, .icon = -1, .response = APP_RESPONSE_OK},
        {.location = "~/projects/lookin/", .folder = 2, .icon = -1, .show_after = TRUE, .response = APP_RESPONSE_OK},
    };
    AppData* app = setup(answers1, 2, "/tmp");
    BookmarkDialogSpec spec = {.title = "Add Bookmark", .ok_label = "_Add", .folders = FOLDERS, .folder = 1};
    gchar* name = NULL;
    gchar* target = NULL;
    const gchar* icon = "unset";
    guint folder = 99;
    guint id = g_timeout_add(10, drive, NULL);
    gint resp = bookmark_item_dialog(app, &spec, &name, &target, &icon, &folder);
    g_source_remove(id);
    g_assert_cmpint(resp, ==, APP_RESPONSE_OK);
    g_assert_cmpstr(seen->str, ==,
                    "{[|0|1][|0|1] <Current Directory> <_Cancel> <_Add*>}{[|0|1][  |1|1] <Current Directory> <_Cancel> <_Add*>}"
                    "=>{[|0|1][~/projects/lookin/|0|1] <Current Directory> <_Cancel> <_Add*>}");
    gchar* p = under_home("projects/lookin");
    g_assert_cmpstr(target, ==, p);
    g_free(p);
    g_assert_cmpstr(name, ==, "lookin");
    g_assert_null(icon);
    g_assert_cmpuint(folder, ==, 2);
    g_free(name);
    g_free(target);
    teardown(app);

    /* "Current Directory" fills base_dir as shown, a name typed is trimmed */
    const Answer answers2[] = {
        {.name = "  Mine  ", .current_dir = TRUE, .folder = -1, .icon = -1, .show_after = TRUE,
         .response = APP_RESPONSE_OK},
    };
    gchar* base = under_home("w");
    app = setup(answers2, 1, base);
    spec.target = "https://example.org/x";
    spec.name = "Example";
    spec.allow_remove = TRUE;
    id = g_timeout_add(10, drive, NULL);
    resp = bookmark_item_dialog(app, &spec, &name, &target, &icon, &folder);
    g_source_remove(id);
    g_assert_cmpint(resp, ==, APP_RESPONSE_OK);
    g_assert_cmpstr(seen->str, ==,
                    "{[Example|0|1][https://example.org/x|0|1] <Current Directory> <_Remove Bookmark> <_Cancel> <_Add*>}"
                    "=>{[  Mine  |0|1][~/w|0|1] <Current Directory> <_Remove Bookmark> <_Cancel> <_Add*>}");
    g_assert_cmpstr(target, ==, base);
    g_assert_cmpstr(name, ==, "Mine");
    g_assert_cmpuint(folder, ==, 1);
    g_free(name);
    g_free(target);
    teardown(app);
    g_free(base);

    /* Remove: the outputs untouched */
    const Answer answers3[] = {{.folder = -1, .icon = -1, .response = APP_RESPONSE_REJECT}};
    app = setup(answers3, 1, NULL);
    name = (gchar*)"unset";
    id = g_timeout_add(10, drive, NULL);
    resp = bookmark_item_dialog(app, &spec, &name, &target, &icon, &folder);
    g_source_remove(id);
    g_assert_cmpint(resp, ==, APP_RESPONSE_REJECT);
    g_assert_cmpstr(name, ==, "unset");
    teardown(app);

    /* A saved workspace keeps its target, not editable, no button; a URL
     * name defaults to its host */
    const Answer answers4[] = {{.name = "", .location = "/elsewhere", .folder = -1, .icon = -1, .response = APP_RESPONSE_OK}};
    app = setup(answers4, 1, NULL);
    spec.target = "lookinfiles-session://00ff";
    spec.allow_remove = FALSE;
    id = g_timeout_add(10, drive, NULL);
    resp = bookmark_item_dialog(app, &spec, &name, &target, &icon, &folder);
    g_source_remove(id);
    g_assert_cmpint(resp, ==, APP_RESPONSE_OK);
    g_assert_cmpstr(seen->str, ==, "{[Example|0|1][Saved workspace|0|0] <_Cancel> <_Add*>}");
    g_assert_cmpstr(target, ==, "lookinfiles-session://00ff");
    g_assert_cmpstr(name, ==, "00ff"); /* its host */
    g_free(name);
    g_free(target);
    teardown(app);

    const Answer answers5[] = {{.name = " ", .location = "https://www.gnome.org/x", .folder = -1, .icon = -1,
                                .response = APP_RESPONSE_OK}};
    app = setup(answers5, 1, NULL);
    spec.target = NULL;
    id = g_timeout_add(10, drive, NULL);
    resp = bookmark_item_dialog(app, &spec, &name, &target, &icon, &folder);
    g_source_remove(id);
    g_assert_cmpstr(name, ==, "www.gnome.org");
    g_assert_cmpstr(target, ==, "https://www.gnome.org/x");
    g_free(name);
    g_free(target);
    teardown(app);
}

static void test_folder_dialog(void) {
    if (no_display()) return;
    /* A blank name refused, then given; the icon chosen */
    const Answer answers1[] = {
        {.name = " \t", .folder = -1, .icon = -1, .response = APP_RESPONSE_OK},
        {.name = "Reading", .folder = 0, .icon = 3, .response = APP_RESPONSE_OK},
    };
    AppData* app = setup(answers1, 2, NULL);
    BookmarkDialogSpec spec = {.title = "New Folder", .ok_label = "_Create", .is_folder = TRUE, .icon = NOTEBOOK_ICONS[1],
                               .folders = FOLDERS, .folder = 2};
    gchar* name = NULL;
    gchar* target = (gchar*)"unset";
    const gchar* icon = NULL;
    guint folder = 99;
    guint id = g_timeout_add(10, drive, NULL);
    gint resp = bookmark_item_dialog(app, &spec, &name, &target, &icon, &folder);
    g_source_remove(id);
    g_assert_cmpint(resp, ==, APP_RESPONSE_OK);
    g_assert_cmpstr(seen->str, ==, "{[|0|1] <_Cancel> <_Create*>}{[ \t|1|1] <_Cancel> <_Create*>}");
    g_assert_cmpstr(name, ==, "Reading");
    g_assert_null(target);
    g_assert_true(icon == NOTEBOOK_ICONS[3]);
    g_assert_cmpuint(folder, ==, 0);
    g_free(name);
    teardown(app);

    /* The icon as it was */
    const Answer answers2[] = {{.name = "x", .folder = -1, .icon = -1, .response = APP_RESPONSE_OK}};
    app = setup(answers2, 1, NULL);
    id = g_timeout_add(10, drive, NULL);
    resp = bookmark_item_dialog(app, &spec, &name, &target, &icon, &folder);
    g_source_remove(id);
    g_assert_true(icon == NOTEBOOK_ICONS[1]);
    g_assert_cmpuint(folder, ==, 2);
    g_free(name);
    teardown(app);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    seen = g_string_new(NULL);
    g_test_add_func("/bookmark_dialog/display_location", test_display_location);
    g_test_add_func("/bookmark_dialog/normalize_target", test_normalize_target);
    g_test_add_func("/bookmark_dialog/default_name", test_default_name);
    g_test_add_func("/bookmark_dialog/message", test_message);
    g_test_add_func("/bookmark_dialog/link_dialog", test_link_dialog);
    g_test_add_func("/bookmark_dialog/folder_dialog", test_folder_dialog);
    return g_test_run();
}

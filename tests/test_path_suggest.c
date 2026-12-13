/* Unit tests of path_suggest (rust/lookin/src/widgets/path_suggest.rs):
 * the folders of the text typed ('~' too), the keys (Down, Up, Tab, Enter,
 * Escape, Ctrl+Space), the programs (Pythons first, folders with '/'),
 * the extra suggestions without duplicates, and an entry removed with the
 * focus while its folder is read (nothing shown, no crash). Needs a
 * display: skipped without one. */
#include "widgets/path_suggest.h"
#include "display_test.h"

#include <glib/gstdio.h>

static gchar* root;

static void make_tree(void) {
    root = g_dir_make_tmp("test-path-suggest-XXXXXX", NULL);
    static const gchar* const DIRS[] = {"alpha", "alphabet", "beta", "bin", "bin/sub", "bin/sub/inner"};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* p = g_build_filename(root, DIRS[i], NULL);
        g_mkdir(p, 0755);
        g_free(p);
    }
    static const gchar* const FILES[] = {"bin/tool", "bin/python3", "bin/notes.txt"};
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        gchar* p = g_build_filename(root, FILES[i], NULL);
        g_file_set_contents(p, "#!/bin/sh\n", -1, NULL);
        g_chmod(p, i < 2 ? 0755 : 0644);
        g_free(p);
    }
}

static void remove_tree(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    if (d != NULL) {
        const gchar* name;
        while ((name = g_dir_read_name(d)) != NULL) {
            gchar* p = g_build_filename(path, name, NULL);
            if (g_file_test(p, G_FILE_TEST_IS_DIR)) {
                remove_tree(p);
            } else {
                g_unlink(p);
            }
            g_free(p);
        }
        g_dir_close(d);
    }
    g_rmdir(path);
}

static GtkEventController* controller(GtkWidget* w, GType type) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type)) found = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static gboolean key(GtkWidget* entry, guint keyval, GdkModifierType mods) {
    gboolean handled = FALSE;
    g_signal_emit_by_name(controller(entry, GTK_TYPE_EVENT_CONTROLLER_KEY), "key-pressed", keyval, 0, mods, &handled);
    return handled;
}

/* The main loop run 150 ms: the folder read */
static void run_loop(void) {
    gint64 end = g_get_monotonic_time() + 150000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The suggestions shown, space separated, "~" for the tree's folder */
static gchar* shown(GtkWidget* entry) {
    GString* out = g_string_new(NULL);
    for (GtkWidget* c = gtk_widget_get_first_child(entry); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (!GTK_IS_POPOVER(c)) continue;
        GtkWidget* list = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(gtk_popover_get_child(GTK_POPOVER(c))));
        GListModel* model = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
        for (guint i = 0; i < g_list_model_get_n_items(model); i++) {
            GtkStringObject* o = g_list_model_get_item(model, i);
            const gchar* t = gtk_string_object_get_string(o);
            if (g_str_has_prefix(t, root)) {
                g_string_append_printf(out, "%s~%s", out->len ? " " : "", t + strlen(root));
            } else {
                g_string_append_printf(out, "%s%s", out->len ? " " : "", t);
            }
            g_object_unref(o);
        }
    }
    return g_string_free(out, FALSE);
}

static void type(GtkWidget* entry, const gchar* text) {
    gtk_editable_set_text(GTK_EDITABLE(entry), text);
    gtk_editable_set_position(GTK_EDITABLE(entry), -1);
    run_loop();
    /* folders are listed in the background: later under load */
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!path_suggest_is_open(entry) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* What is shown once it is expected, or after 10 s (background listing) */
static gchar* shown_when(GtkWidget* entry, const gchar* expected) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    gchar* got = shown(entry);
    while (g_strcmp0(got, expected) != 0 && g_get_monotonic_time() < end) {
        g_free(got);
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
        got = shown(entry);
    }
    return got;
}

#define assert_shown(entry, expected)            \
    do {                                         \
        gchar* got_ = shown_when(entry, expected); \
        g_assert_cmpstr(got_, ==, expected);     \
        g_free(got_);                            \
    } while (0)

static GtkWidget* field(PathSuggestKind kind, GtkWidget** win) {
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* entry = gtk_entry_new();
    gtk_box_append(GTK_BOX(box), entry);
    gtk_box_append(GTK_BOX(box), gtk_button_new_with_label("other"));
    path_suggest_attach(entry, kind);
    *win = display_test_window(box);
    gtk_widget_grab_focus(entry);
    run_loop();
    return entry;
}

static void test_folders(void) {
    if (no_display()) return;
    GtkWidget* win;
    GtkWidget* entry = field(PATH_SUGGEST_FOLDERS, &win);
    g_assert_false(path_suggest_is_open(entry));
    g_assert_false(path_suggest_is_open(NULL));
    type(entry, "~/al");
    g_assert_true(path_suggest_is_open(entry));
    assert_shown(entry, "~/alpha ~/alphabet");
    /* Down, Up past the first (back to the text), Tab: the first, then its entries (none) */
    g_assert_true(key(entry, GDK_KEY_Down, 0));
    g_assert_true(key(entry, GDK_KEY_Up, 0));
    g_assert_true(key(entry, GDK_KEY_Down, 0));
    g_assert_true(key(entry, GDK_KEY_Down, 0));
    g_assert_true(key(entry, GDK_KEY_Return, 0));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry)), ==, "~/alphabet");
    g_assert_false(path_suggest_is_open(entry));
    type(entry, "~/");
    assert_shown(entry, "~/alpha ~/alphabet ~/beta ~/bin");
    g_assert_true(key(entry, GDK_KEY_Tab, 0));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry)), ==, "~/alpha/");
    run_loop();
    g_assert_false(path_suggest_is_open(entry));
    /* Escape hides; Enter with none chosen is the field's own */
    type(entry, "~/b");
    g_assert_true(path_suggest_is_open(entry));
    g_assert_true(key(entry, GDK_KEY_Escape, 0));
    g_assert_false(path_suggest_is_open(entry));
    g_assert_false(key(entry, GDK_KEY_Down, 0));
    /* Ctrl+Space shows them for the text as it is */
    g_assert_true(key(entry, GDK_KEY_space, GDK_CONTROL_MASK));
    run_loop();
    g_assert_true(path_suggest_is_open(entry));
    assert_shown(entry, "~/beta ~/bin ~/alphabet"); /* names containing it after */
    g_assert_false(key(entry, GDK_KEY_Return, 0));
    g_assert_false(path_suggest_is_open(entry));
    /* The focus elsewhere: hidden, typing shows nothing */
    type(entry, "~/a");
    g_assert_true(path_suggest_is_open(entry));
    gtk_widget_grab_focus(gtk_widget_get_next_sibling(entry));
    g_assert_false(path_suggest_is_open(entry));
    type(entry, "~/b");
    g_assert_false(path_suggest_is_open(entry));
    gtk_window_destroy(GTK_WINDOW(win));
}

static void extra(const gchar* text, gboolean is_path, GPtrArray* out, gpointer data) {
    g_string_append_printf(data, "[%s %d %u]", text, is_path, out->len);
    g_ptr_array_add(out, g_strdup("python3.12"));
    g_ptr_array_add(out, g_strdup("python3.12"));
}

static void test_programs(void) {
    if (no_display()) return;
    GtkWidget* win;
    GtkWidget* entry = field(PATH_SUGGEST_PROGRAMS, &win);
    gchar* text = g_strconcat(root, "/bin/", NULL);
    type(entry, text);
    /* The Python first, folders with '/', no file that does not run */
    assert_shown(entry, "~/bin/python3 ~/bin/sub/ ~/bin/tool");
    /* Enter on a folder: no program, its entries listed */
    g_assert_true(key(entry, GDK_KEY_Down, 0));
    g_assert_true(key(entry, GDK_KEY_Down, 0));
    g_assert_true(key(entry, GDK_KEY_Return, 0));
    run_loop();
    g_assert_true(g_str_has_suffix(gtk_editable_get_text(GTK_EDITABLE(entry)), "/bin/sub/"));
    assert_shown(entry, "~/bin/sub/inner/");
    g_assert_true(key(entry, GDK_KEY_Escape, 0));
    GString* calls = g_string_new(NULL);
    path_suggest_set_extra(entry, extra, calls);
    path_suggest_set_extra(NULL, extra, calls);
    type(entry, "py");
    g_assert_cmpstr(calls->str, ==, "[ 0 0][py 0 0]"); /* set_text() clears first */
    assert_shown(entry, "python3.12");
    type(entry, text);
    assert_shown(entry, "~/bin/python3 ~/bin/sub/ ~/bin/tool python3.12");
    g_string_free(calls, TRUE);
    g_free(text);
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_removed(void) {
    if (no_display()) return;
    GtkWidget* win;
    GtkWidget* entry = field(PATH_SUGGEST_FOLDERS, &win);
    GtkWidget* button = gtk_widget_get_next_sibling(entry);
    type(entry, "~/");
    g_assert_true(path_suggest_is_open(entry));
    gtk_editable_set_text(GTK_EDITABLE(entry), "~/bin/");
    /* Removed with the focus and its suggestions shown while a folder is
     * read: it outlives its removal, its listing then shows nothing (no
     * popover out of a window: the old C crashed) */
    g_object_ref(entry);
    gtk_box_remove(GTK_BOX(gtk_widget_get_parent(entry)), entry);
    run_loop();
    g_assert_false(path_suggest_is_open(entry));
    g_object_unref(entry);
    gtk_widget_grab_focus(button);
    run_loop();
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    make_tree();
    g_setenv("HOME", root, TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/path_suggest/folders", test_folders);
    g_test_add_func("/path_suggest/programs", test_programs);
    g_test_add_func("/path_suggest/removed", test_removed);
    gint rc = g_test_run();
    remove_tree(root);
    return rc;
}

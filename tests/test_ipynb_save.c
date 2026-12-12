/* Unit tests of ipynb_save (rust/lookin/src/jupyter/ipynb_save.rs): saving
 * a notebook tab made by hand (ipynb_test_tab.h; another one open on
 * Open.ipynb), the file of its page (editor_page_file()) checked: saved now (only when
 * changed; without a file it only says so; a failure said and logged),
 * saved after a pause once changed, Save As with its dialog answered (the
 * name typed, .ipynb added, problems shown in the dialog asked again, a
 * file that exists replaced only once confirmed, its own file not taken
 * for another tab's), the question before closing a notebook never saved
 * (Escape keeps it open), confirm_quit(). Needs a display: skipped without
 * one. */
#include "display_test.h"
#include "ipynb_test_tab.h"
#include "editor/editor.h"
#include "jupyter/ipynb_tab.h"
#include "widgets/dialog.h"

#include <glib/gstdio.h>

static IpynbTab* current;
static GtkWidget* other_win;

/* The file name of t's page (editor_page_file()), or "-" */
static void assert_page_file(IpynbTab* t, const gchar* expected) {
    const gchar* path = editor_page_file(t->root);
    gchar* base = path != NULL ? g_path_get_basename(path) : g_strdup("-");
    g_assert_cmpstr(base, ==, expected);
    g_free(base);
}

static void assert_calls(const gchar* expected) {
    gchar* calls = ipynb_test_take_calls();
    g_assert_cmpstr(calls, ==, expected);
    g_free(calls);
}

/* --- Dialogs answered from the loop app_dialog_run() runs --- */

typedef struct {
    const gchar* text; /* typed in the entry, or NULL */
    gint response;     /* 0: dismissed */
} Answer;

static const Answer* answers;
static GString* seen; /* "[entry text|error label]" of each dialog */
static GtkWidget* dialog_win;

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static void labels(GtkWidget* w, GString* s) {
    if (GTK_IS_LABEL(w) && !GTK_IS_BUTTON(gtk_widget_get_parent(w)) &&
        g_strcmp0(gtk_label_get_text(GTK_LABEL(w)), "explorer") != 0) {
        g_string_append_printf(s, "%s%s;", gtk_widget_has_css_class(w, "error") ? "!" : "", gtk_label_get_text(GTK_LABEL(w)));
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) labels(c, s);
}

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_type(gtk_window_get_child(GTK_WINDOW(dialog_win)), APP_TYPE_DIALOG);
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    g_assert_nonnull(answers);
    g_string_append_c(seen, '[');
    labels(dialog, seen);
    GtkWidget* entry = find_type(dialog, GTK_TYPE_ENTRY);
    if (entry != NULL) {
        gchar* base = g_path_get_basename(gtk_editable_get_text(GTK_EDITABLE(entry)));
        g_string_append_printf(seen, "entry %s", base);
        g_free(base);
        if (answers->text != NULL) gtk_editable_set_text(GTK_EDITABLE(entry), answers->text);
    }
    g_string_append_c(seen, ']');
    if (answers->response == 0) {
        app_dialog_dismiss_top(GTK_WINDOW(dialog_win));
    } else {
        app_dialog_response(APP_DIALOG(dialog), answers->response);
    }
    answers++;
    return G_SOURCE_CONTINUE;
}

static guint drive_with(const Answer* list) {
    answers = list;
    g_string_truncate(seen, 0);
    return g_timeout_add(5, drive, NULL);
}

static void drive_end(guint id) {
    g_source_remove(id);
    answers = NULL;
}

/* A tab whose folder is a new temporary one (*dir, caller removes) */
static IpynbTab* save_tab(GtkWidget** win, gchar** dir) {
    IpynbTab* t = ipynb_test_tab(IPYNB_TEST_DOC, win);
    *dir = g_dir_make_tmp("test_ipynb_save-XXXXXX", NULL);
    g_assert_nonnull(*dir);
    g_free(t->dir);
    t->dir = g_strdup(*dir);
    dialog_win = gtk_window_new();
    gtk_window_set_child(GTK_WINDOW(dialog_win), app_dialog_window_overlay_new(gtk_label_new("explorer")));
    gtk_window_present(GTK_WINDOW(dialog_win));
    t->app->window = GTK_WINDOW(dialog_win);
    current = t;
    /* The tabs open: this one, another on Open.ipynb */
    IpynbTab* other = ipynb_test_tab(IPYNB_TEST_DOC, &other_win);
    other->path = g_build_filename(*dir, "Open.ipynb", NULL);
    ipynb_test_watched = t;
    t->app->ipynb_pages = g_ptr_array_new();
    g_ptr_array_add(t->app->ipynb_pages, t->root);
    g_ptr_array_add(t->app->ipynb_pages, other->root);
    g_free(ipynb_test_take_calls());
    if (seen == NULL) seen = g_string_new(NULL);
    return t;
}

static gboolean file_is_notebook(const gchar* path) {
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) return FALSE;
    IpynbDoc* doc = ipynb_doc_parse(text, strlen(text), NULL);
    gboolean ok = doc != NULL && ipynb_doc_n_cells(doc) == 4;
    if (doc != NULL) ipynb_doc_free(doc);
    g_free(text);
    return ok;
}

static void remove_dir(gchar* dir) {
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(dir);
}

static void test_save_now(void) {
    if (no_display()) return;
    GtkWidget* win;
    gchar* dir;
    IpynbTab* t = save_tab(&win, &dir);
    /* Not changed: nothing */
    ipynb_tab_save_now(t);
    assert_calls("");
    /* No file yet: only said (not once closed) */
    t->dirty = TRUE;
    ipynb_tab_save_now(t);
    assert_calls("status(Not saved yet (Ctrl+S to choose a file),0)");
    t->closed = TRUE;
    ipynb_tab_save_now(t);
    assert_calls("");
    t->closed = FALSE;
    /* Written */
    t->path = g_build_filename(dir, "A.ipynb", NULL);
    ipynb_tab_save_now(t);
    assert_calls("status(Saved,0)");
    g_assert_false(t->dirty);
    g_assert_true(file_is_notebook(t->path));
    /* A failure: said and logged */
    g_free(t->path);
    t->path = g_build_filename(dir, "missing", "B.ipynb", NULL);
    t->dirty = TRUE;
    g_test_expect_message(NULL, G_LOG_LEVEL_WARNING, "*missing/B.ipynb: Not saved: *");
    ipynb_tab_save_now(t);
    g_test_assert_expected_messages();
    gchar* calls = ipynb_test_take_calls();
    g_assert_true(g_str_has_prefix(calls, "status(Not saved: "));
    g_assert_true(g_str_has_suffix(calls, ",1)"));
    g_free(calls);
    g_assert_true(t->dirty);
    /* Changed: Modified, saved after a pause */
    g_free(t->path);
    t->path = g_build_filename(dir, "C.ipynb", NULL);
    ipynb_tab_mark_changed(t);
    g_assert_true(t->dirty);
    g_assert_cmpuint(t->save_source, !=, 0);
    assert_calls("status(Modified,0)");
    ipynb_test_spin(300);
    g_assert_false(g_file_test(t->path, G_FILE_TEST_EXISTS));
    for (gint i = 0; i < 300 && t->dirty; i++) ipynb_test_spin(10);
    g_assert_false(t->dirty);
    g_assert_cmpuint(t->save_source, ==, 0);
    g_assert_true(file_is_notebook(t->path));
    assert_calls("status(Saved,0)");
    /* Saved now: the timer dropped */
    ipynb_tab_mark_changed(t);
    assert_calls("status(Modified,0)");
    ipynb_tab_save_now(t);
    g_assert_cmpuint(t->save_source, ==, 0);
    assert_calls("status(Saved,0)");
    gtk_window_destroy(GTK_WINDOW(dialog_win));
    gtk_window_destroy(GTK_WINDOW(other_win));
    gtk_window_destroy(GTK_WINDOW(win));
    remove_dir(dir);
}

static void test_save_as(void) {
    if (no_display()) return;
    GtkWidget* win;
    gchar* dir;
    IpynbTab* t = save_tab(&win, &dir);
    gchar* exists = g_build_filename(dir, "Exists.ipynb", NULL);
    g_file_set_contents(exists, "{}", -1, NULL);
    gchar* folder = g_build_filename(dir, "Dir.ipynb", NULL);
    g_mkdir(folder, 0700);
    /* Cancelled */
    guint id = drive_with((const Answer[]){{"Other", APP_RESPONSE_CANCEL}});
    g_assert_false(ipynb_save_as(t));
    drive_end(id);
    assert_page_file(t, "-");
    g_assert_cmpstr(seen->str, ==, "[Save Notebook;File name (from the notebook's folder):;entry Test.ipynb]");
    g_assert_null(t->path);
    /* Empty, a folder, open elsewhere, a file that exists (not replaced, then
     * replaced): asked again each time with the problem */
    id = drive_with((const Answer[]){{"  ", APP_RESPONSE_OK},
                                     {"Dir", APP_RESPONSE_OK},
                                     {"Open", APP_RESPONSE_OK},
                                     {"Exists", APP_RESPONSE_OK},
                                     {NULL, APP_RESPONSE_CANCEL},
                                     {NULL, APP_RESPONSE_OK},
                                     {NULL, APP_RESPONSE_OK}});
    g_assert_true(ipynb_save_as(t));
    drive_end(id);
    gchar* want = g_strdup_printf("[Save Notebook;File name (from the notebook's folder):;entry Test.ipynb]"
                                  "[Save Notebook;File name (from the notebook's folder):;!Type a file name.;entry   ]"
                                  "[Save Notebook;File name (from the notebook's folder):;!%s is a folder.;entry Dir]"
                                  "[Save Notebook;File name (from the notebook's folder):;!%s/Open.ipynb is open in another tab.;entry Open]"
                                  "[Replace File;%s already exists. Replace it?;]"
                                  "[Save Notebook;File name (from the notebook's folder):;entry Exists]"
                                  "[Replace File;%s already exists. Replace it?;]",
                                  folder, dir, exists, exists);
    g_assert_cmpstr(seen->str, ==, want);
    g_free(want);
    g_assert_cmpstr(t->path, ==, exists);
    g_assert_cmpstr(t->name, ==, "Exists.ipynb");
    g_assert_cmpstr(t->dir, ==, dir);
    g_assert_false(t->dirty);
    g_assert_true(file_is_notebook(exists));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->label_text)), ==, "Exists.ipynb");
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(t->label_text)), ==, 12);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(t->tab_label), ==, exists);
    assert_page_file(t, "Exists.ipynb");
    assert_calls("status(Saved,0)");
    /* Its own file: not open in another tab, replaced once confirmed (the
     * page's file cleared first, to see it set again) */
    editor_page_set_file(t->root, NULL);
    id = drive_with((const Answer[]){{"Exists", APP_RESPONSE_OK}, {NULL, APP_RESPONSE_OK}});
    g_assert_true(ipynb_save_as(t));
    drive_end(id);
    want = g_strdup_printf("[Save Notebook;File name (from the notebook's folder):;entry Exists.ipynb]"
                           "[Replace File;%s already exists. Replace it?;]",
                           exists);
    g_assert_cmpstr(seen->str, ==, want);
    g_free(want);
    assert_page_file(t, "Exists.ipynb");
    assert_calls("status(Saved,0)");
    /* A long name, .IPYNB kept, the label's width capped */
    id = drive_with((const Answer[]){{"A notebook with a long name.IPYNB", APP_RESPONSE_OK}});
    g_assert_true(ipynb_save_as(t));
    drive_end(id);
    g_assert_cmpstr(t->name, ==, "A notebook with a long name.IPYNB");
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(t->label_text)), ==, IPYNB_TAB_MAX_CHARS);
    assert_page_file(t, "A notebook with a long name.IPYNB");
    assert_calls("status(Saved,0)");
    /* Dismissed (Escape); a closed tab or none: nothing asked */
    id = drive_with((const Answer[]){{"X", 0}});
    g_assert_false(ipynb_save_as(t));
    drive_end(id);
    t->closed = TRUE;
    g_assert_false(ipynb_save_as(t));
    t->closed = FALSE;
    g_assert_false(ipynb_save_as(NULL));
    assert_calls("");
    assert_page_file(t, "A notebook with a long name.IPYNB");
    g_free(exists);
    g_free(folder);
    gtk_window_destroy(GTK_WINDOW(dialog_win));
    gtk_window_destroy(GTK_WINDOW(other_win));
    gtk_window_destroy(GTK_WINDOW(win));
    remove_dir(dir);
}

static void test_may_close(void) {
    if (no_display()) return;
    GtkWidget* win;
    gchar* dir;
    IpynbTab* t = save_tab(&win, &dir);
    /* Not changed, or with a file: closes without asking */
    g_assert_true(ipynb_save_may_close(t));
    g_assert_true(ipynb_save_may_close(NULL));
    t->dirty = TRUE;
    t->path = g_build_filename(dir, "Test.ipynb", NULL);
    g_assert_true(ipynb_save_may_close(t));
    g_clear_pointer(&t->path, g_free);
    /* Cancel: stays open */
    guint id = drive_with((const Answer[]){{NULL, APP_RESPONSE_CANCEL}});
    g_assert_false(ipynb_save_may_close(t));
    drive_end(id);
    g_assert_cmpstr(seen->str, ==, "[Unsaved Notebook;Test.ipynb has never been saved. Save it before closing?;]");
    g_assert_true(t->dirty);
    /* Dismissed (Escape): stays open */
    id = drive_with((const Answer[]){{NULL, 0}});
    g_assert_false(ipynb_save_may_close(t));
    drive_end(id);
    g_assert_true(t->dirty);
    /* Save…: Save As, cancelled: stays open */
    id = drive_with((const Answer[]){{NULL, APP_RESPONSE_OK}, {NULL, APP_RESPONSE_CANCEL}});
    g_assert_false(ipynb_save_may_close(t));
    drive_end(id);
    /* confirm_quit asks the same of every notebook page */
    id = drive_with((const Answer[]){{NULL, APP_RESPONSE_CANCEL}});
    g_assert_false(ipynb_tab_confirm_quit(t->app));
    drive_end(id);
    g_assert_cmpstr(seen->str, ==, "[Unsaved Notebook;Test.ipynb has never been saved. Save it before closing?;]");
    /* Close Without Saving: given up */
    id = drive_with((const Answer[]){{NULL, APP_RESPONSE_NO}});
    g_assert_true(ipynb_tab_confirm_quit(t->app));
    drive_end(id);
    g_assert_false(t->dirty);
    g_assert_true(ipynb_tab_confirm_quit(NULL));
    /* Save…: saved where typed */
    t->dirty = TRUE;
    id = drive_with((const Answer[]){{NULL, APP_RESPONSE_OK}, {"Kept", APP_RESPONSE_OK}});
    g_assert_true(ipynb_save_may_close(t));
    drive_end(id);
    gchar* kept = g_build_filename(dir, "Kept.ipynb", NULL);
    g_assert_cmpstr(t->path, ==, kept);
    g_assert_true(file_is_notebook(kept));
    g_free(kept);
    assert_page_file(t, "Kept.ipynb");
    assert_calls("status(Saved,0)");
    gtk_window_destroy(GTK_WINDOW(dialog_win));
    gtk_window_destroy(GTK_WINDOW(other_win));
    gtk_window_destroy(GTK_WINDOW(win));
    remove_dir(dir);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ipynb_save/save_now", test_save_now);
    g_test_add_func("/ipynb_save/save_as", test_save_as);
    g_test_add_func("/ipynb_save/may_close", test_may_close);
    return g_test_run();
}

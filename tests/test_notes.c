/* Unit tests of the notes family (rust/lookin/src/notes/notes.rs,
 * notes_actions.rs, notes_dialogs.rs): the folder made by notes_init()
 * (General), the explorer rows (notebooks with their count, notes with
 * their type badge, the trash and its empty labels), notes named on the
 * command line (found by title or file name, created in a notebook made
 * for them, invalid names refused), reordering and the sort cycle saved to
 * notes.xml, a note moved to the trash (renamed with the time), restored,
 * trashed again and the trash emptied after its confirmation, a notebook
 * made from the keyboard through its dialog, a name taken told in a
 * notice, the keys left to others (Ctrl, Alt, another view), the context
 * menu's items. Needs a display: skipped without one. */
#include "notes/notes.h"
#include "notes/notes_store.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/tree_nav.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* cfg;
static gchar* root;

typedef struct {
    GtkWidget* win;
    AppData* app;
} World;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void remove_tree(const gchar* path) {
    const gchar* argv[] = {"/bin/rm", "-rf", path, NULL};
    g_spawn_sync(NULL, (gchar**)argv, NULL, G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL, NULL, NULL);
}

static World* world_new(void) {
    remove_tree(root);
    World* w = g_new0(World, 1);
    AppData* app = g_new0(AppData, 1);
    w->app = app;
    app->sidebar_view = SIDEBAR_VIEW_NOTES;
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 400, 600);
    app->window = GTK_WINDOW(w->win);
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
    gtk_window_set_child(GTK_WINDOW(w->win), app_dialog_window_overlay_new(scroll));
    gtk_window_present(GTK_WINDOW(w->win));
    notes_init(app);
    notes_refresh(app);
    spin(30);
    return w;
}

static void world_free(World* w) {
    notes_free(w->app);
    g_assert_null(w->app->notes_mgr);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
    g_object_unref(w->app->tree);
    g_free(w->app);
    g_free(w);
}

static gchar* in_root(const gchar* rel) {
    return g_build_filename(root, rel, NULL);
}

static gboolean exists(const gchar* rel) {
    gchar* p = in_root(rel);
    gboolean e = g_file_test(p, G_FILE_TEST_EXISTS);
    g_free(p);
    return e;
}

static ExplorerRow* row_of(World* w, const gchar* rel) {
    gchar* p = in_root(rel);
    ExplorerRow* r = explorer_row_find_by_path(explorer_tree_get_root(w->app->tree), p);
    g_free(p);
    return r;
}

static void select_rel(World* w, const gchar* rel) {
    ExplorerRow* r = row_of(w, rel);
    g_assert_nonnull(r);
    g_assert_true(reveal_row(w->app, r));
}

static gchar* manifest(void) {
    gchar* p = in_root("notes.xml");
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(p, &text, NULL, NULL));
    g_free(p);
    return text;
}

/* The titles of a notebook's rows, joined */
static gchar* titles(World* w, const gchar* rel) {
    ExplorerRow* nb = row_of(w, rel);
    g_assert_nonnull(nb);
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < explorer_row_n_children(nb); i++) {
        g_string_append_printf(s, "%s%s", i > 0 ? "," : "", explorer_row_child(nb, i)->label);
    }
    return g_string_free(s, FALSE);
}

/* --- Dialogs answered from a timeout --- */

static const gchar* answer_text; /* the entry's text, NULL: Cancel */
static gint dialogs_seen;
static gchar* dialog_labels; /* the texts of the last dialog's labels */

static GtkWidget* find_dialog(GtkWidget* w) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, APP_TYPE_DIALOG) && gtk_widget_get_visible(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* d = find_dialog(c);
        if (d != NULL) return d;
    }
    return NULL;
}

static GtkWidget* find_type(GtkWidget* w, GType t) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, t);
        if (f != NULL) return f;
    }
    return NULL;
}

static void labels_of(GString* s, GtkWidget* w) {
    if (GTK_IS_LABEL(w)) g_string_append_printf(s, "%s|", gtk_label_get_text(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) labels_of(s, c);
}

static gboolean answer(gpointer data) {
    GtkWidget* d = find_dialog(data);
    if (d == NULL) return G_SOURCE_CONTINUE;
    dialogs_seen++;
    GString* s = g_string_new(NULL);
    labels_of(s, d);
    g_free(dialog_labels);
    dialog_labels = g_string_free(s, FALSE);
    GtkWidget* e = find_type(d, GTK_TYPE_ENTRY);
    if (answer_text != NULL && e != NULL) gtk_editable_set_text(GTK_EDITABLE(e), answer_text);
    app_dialog_response(APP_DIALOG(d), answer_text != NULL ? APP_RESPONSE_OK : APP_RESPONSE_CLOSE);
    answer_text = NULL; /* then Close / Cancel */
    return G_SOURCE_CONTINUE;
}

/* Until n dialogs were answered (a notice comes after its action
 * returned), at most 5 s: make check runs under load */
static void wait_dialogs(gint n) {
    for (gint i = 0; i < 500 && dialogs_seen < n; i++) spin(10);
    spin(50);
}

/* --- Tests --- */

static void test_rows(void) {
    if (no_display()) return;
    World* w = world_new();
    g_assert_true(exists("General"));
    gchar* r = notes_get_root_dir();
    g_assert_cmpstr(r, ==, root);
    g_free(r);
    ExplorerRow* top = explorer_tree_get_root(w->app->tree);
    g_assert_cmpuint(explorer_row_n_children(top), ==, 2);
    ExplorerRow* trash = explorer_row_child(top, 1);
    g_assert_cmpstr(trash->type, ==, "trash");
    g_assert_cmpstr(trash->label, ==, "Trash (empty)");
    g_assert_cmpstr(trash->glyph, ==, "trash");
    gchar* t = titles(w, "General");
    g_assert_cmpstr(t, ==, "Welcome Note"); /* notes_store_load()'s */
    g_free(t);

    /* Named notes: created, then found by title or file name */
    gchar* p = notes_find_or_create(w->app, "Work/Plan.org");
    gchar* want = in_root("Work/Plan.org");
    g_assert_cmpstr(p, ==, want);
    g_free(p);
    p = notes_find_or_create(w->app, "Plan");
    g_assert_cmpstr(p, ==, want);
    g_free(p);
    p = notes_find_or_create(w->app, "Work/Plan.org");
    g_assert_cmpstr(p, ==, want);
    g_free(p);
    g_free(want);
    p = notes_find_or_create(w->app, "Idea");
    want = in_root("General/Idea.md");
    g_assert_cmpstr(p, ==, want);
    g_free(want);
    g_free(p);
    gchar* text = NULL;
    p = in_root("General/Idea.md");
    g_assert_true(g_file_get_contents(p, &text, NULL, NULL));
    g_assert_true(g_str_has_prefix(text, "# Idea\n\nMarkdown note"));
    g_free(text);
    g_free(p);
    p = in_root("Work/Plan.org");
    g_assert_true(g_file_get_contents(p, &text, NULL, NULL));
    g_assert_true(g_str_has_prefix(text, "#+TITLE: Plan\n#+DATE: <"));
    g_free(text);
    g_free(p);
    g_assert_null(notes_find_or_create(w->app, ".hidden"));
    g_assert_null(notes_find_or_create(w->app, "Work/"));
    g_assert_null(notes_find_or_create(w->app, "/x"));
    g_assert_null(notes_find_or_create(w->app, "a/b/c"));
    g_assert_null(notes_find_or_create(w->app, NULL));
    g_assert_null(notes_find_or_create(NULL, "x"));

    notes_refresh(w->app);
    ExplorerRow* work = row_of(w, "Work");
    g_assert_nonnull(work);
    g_assert_cmpstr(work->badge, ==, "<span foreground=\"#6e7681\">1</span>");
    g_assert_cmpstr(work->glyph, ==, "notebook");
    ExplorerRow* plan = row_of(w, "Work/Plan.org");
    g_assert_cmpstr(plan->icon_name, ==, "note.org");
    g_assert_cmpstr(plan->badge, ==, "<span foreground=\"#c586c0\" size=\"small\">org</span>");
    g_assert_true(explorer_tree_is_expanded(w->app->tree, work));
    g_assert_true(notes_any_expanded(w->app));
    notes_toggle_collapse_expand(w->app);
    g_assert_false(notes_any_expanded(w->app));
    g_assert_false(explorer_tree_is_expanded(w->app->tree, row_of(w, "Work")));
    notes_toggle_collapse_expand(w->app);
    g_assert_true(notes_any_expanded(w->app));

    /* Rows only for the Notes view */
    ExplorerRow* other = explorer_row_new_root();
    w->app->sidebar_view = SIDEBAR_VIEW_FILES;
    notes_append_rows(other, w->app);
    g_assert_cmpuint(explorer_row_n_children(other), ==, 0);
    g_assert_false(notes_handle_key(w->app, GDK_KEY_a, 0));
    w->app->sidebar_view = SIDEBAR_VIEW_NOTES;
    notes_append_rows(other, w->app);
    g_assert_cmpuint(explorer_row_n_children(other), ==, 3);
    g_object_unref(other);
    world_free(w);
}

static void test_order(void) {
    if (no_display()) return;
    World* w = world_new();
    for (const gchar* const* n = (const gchar* const[]){"B", "a", "C", NULL}; *n != NULL; n++) {
        g_free(notes_find_or_create(w->app, *n));
    }
    notes_refresh(w->app);
    gchar* t = titles(w, "General");
    g_assert_cmpstr(t, ==, "Welcome Note,B,a,C");
    g_free(t);
    select_rel(w, "General/B.md");
    notes_move_reorder(w->app, 1);
    t = titles(w, "General");
    g_assert_cmpstr(t, ==, "Welcome Note,a,B,C");
    g_free(t);
    g_assert_cmpstr(tree_nav_selected(w->app)->name, ==, "B"); /* still selected */
    notes_move_reorder(w->app, 5);
    notes_move_reorder(w->app, 1);
    t = titles(w, "General");
    g_assert_cmpstr(t, ==, "Welcome Note,a,C,B");
    g_free(t);
    notes_move_reorder(w->app, 1); /* the last: stays */
    notes_toggle_sort(w->app);     /* A-Z (the C locale: bytes) */
    t = titles(w, "General");
    g_assert_cmpstr(t, ==, "B,C,Welcome Note,a");
    g_free(t);
    gchar* m = manifest();
    g_assert_nonnull(strstr(m, "sort=\"1\""));
    g_free(m);
    notes_toggle_sort(w->app); /* Z-A */
    t = titles(w, "General");
    g_assert_cmpstr(t, ==, "a,Welcome Note,C,B");
    g_free(t);
    notes_toggle_sort(w->app); /* manual: as it is */
    t = titles(w, "General");
    g_assert_cmpstr(t, ==, "a,Welcome Note,C,B");
    g_free(t);
    select_rel(w, "General/B.md");
    notes_move_reorder(w->app, -1);
    t = titles(w, "General");
    g_assert_cmpstr(t, ==, "a,Welcome Note,B,C");
    g_free(t);
    m = manifest();
    g_assert_nonnull(strstr(m, "sort=\"0\""));
    g_free(m);
    world_free(w);
}

static void test_trash(void) {
    if (no_display()) return;
    World* w = world_new();
    guint answering = g_timeout_add(20, answer, w->win);
    g_free(notes_find_or_create(w->app, "Gone"));
    notes_refresh(w->app);
    select_rel(w, "General/Gone.md");
    notes_delete_selected(w->app);
    g_assert_false(exists("General/Gone.md"));
    NotesManager* mgr = w->app->notes_mgr;
    g_assert_cmpuint(g_list_length(mgr->trash), ==, 1);
    TrashNoteItem* t = mgr->trash->data;
    g_assert_cmpstr(t->title, ==, "Gone");
    g_assert_cmpstr(t->original_nb, ==, "General");
    /* named with the time (read again for trashed_at: a second may pass) */
    g_assert_true(g_str_has_suffix(t->filename, "_Gone.md"));
    gint64 named = g_ascii_strtoll(t->filename, NULL, 10);
    g_assert_true(named == t->trashed_at || named + 1 == t->trashed_at);
    ExplorerRow* trash = explorer_row_child(explorer_tree_get_root(w->app->tree), 1);
    g_assert_cmpstr(trash->label, ==, "Trash");
    ExplorerRow* tr = explorer_row_child(trash, 0);
    g_assert_cmpstr(tr->type, ==, "trash_note");
    g_assert_cmpstr(tr->badge, ==, "<span foreground=\"#6e7681\" size=\"small\">from General</span>");

    /* Restored where it was, then trashed again and the trash emptied */
    g_assert_true(reveal_row(w->app, tr));
    notes_restore_selected(w->app);
    g_assert_true(exists("General/Gone.md"));
    g_assert_null(mgr->trash);
    g_assert_cmpstr(tree_nav_selected(w->app)->name, ==, "Gone");
    notes_delete_selected(w->app);
    g_assert_cmpuint(g_list_length(mgr->trash), ==, 1);
    dialogs_seen = 0;
    answer_text = NULL; /* Cancel: kept */
    notes_empty_trash(w->app);
    g_assert_cmpint(dialogs_seen, ==, 1);
    g_assert_cmpuint(g_list_length(mgr->trash), ==, 1);
    answer_text = "";
    notes_empty_trash(w->app);
    g_assert_null(mgr->trash);
    gchar* tdir = in_root(".trash");
    GDir* d = g_dir_open(tdir, 0, NULL);
    g_assert_null(g_dir_read_name(d));
    g_dir_close(d);
    g_free(tdir);
    /* Empty: a notice */
    dialogs_seen = 0;
    notes_empty_trash(w->app);
    wait_dialogs(1);
    g_assert_cmpint(dialogs_seen, ==, 1);
    g_assert_nonnull(strstr(dialog_labels, "|The Trash bin is already empty.|"));
    g_source_remove(answering);
    world_free(w);
}

static void test_keys(void) {
    if (no_display()) return;
    World* w = world_new();
    guint answering = g_timeout_add(20, answer, w->win);
    w->app->nav_prefix = 2;
    answer_text = "  Ideas  ";
    g_assert_true(notes_handle_key(w->app, GDK_KEY_A, GDK_SHIFT_MASK));
    g_assert_cmpint(w->app->nav_prefix, ==, 0);
    g_assert_true(exists("Ideas"));
    g_assert_cmpstr(tree_nav_selected(w->app)->name, ==, "Ideas");
    /* The same name again: a notice */
    answer_text = "Ideas";
    dialogs_seen = 0;
    notes_new_notebook(w->app);
    wait_dialogs(2);
    g_assert_cmpint(dialogs_seen, ==, 2);
    g_assert_nonnull(strstr(dialog_labels, "|A notebook with that name already exists. Please choose a different name.|"));
    /* "..": refused (no notice of a name taken) */
    answer_text = "..";
    dialogs_seen = 0;
    notes_new_notebook(w->app);
    wait_dialogs(2); /* a notice would come */
    g_assert_cmpint(dialogs_seen, ==, 1);
    g_assert_cmpuint(g_list_length(((NotesManager*)w->app->notes_mgr)->notebooks), ==, 2);
    /* Left to others */
    w->app->nav_prefix = 2;
    g_assert_false(notes_handle_key(w->app, GDK_KEY_a, GDK_CONTROL_MASK));
    g_assert_false(notes_handle_key(w->app, GDK_KEY_d, GDK_CONTROL_MASK));
    g_assert_false(notes_handle_key(w->app, GDK_KEY_K, GDK_CONTROL_MASK));
    g_assert_false(notes_handle_key(w->app, GDK_KEY_a, GDK_ALT_MASK));
    g_assert_false(notes_handle_key(w->app, GDK_KEY_x, 0));
    g_assert_cmpint(w->app->nav_prefix, ==, 2);
    g_assert_false(notes_handle_key(NULL, GDK_KEY_a, 0));
    g_source_remove(answering);
    world_free(w);
}

static void test_menu(void) {
    if (no_display()) return;
    World* w = world_new();
    notes_attach_context_menu(w->app);
    GListModel* list = gtk_widget_observe_controllers(w->app->tree_view);
    GtkGesture* menu = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY) {
            menu = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    g_assert_nonnull(menu);
    /* Below the rows: none selected, the menu to make notes */
    g_signal_emit_by_name(menu, "pressed", 1, 10.0, 500.0);
    spin(30);
    g_assert_null(tree_nav_selected(w->app));
    GtkWidget* pop = find_type(w->app->tree_view, GTK_TYPE_POPOVER);
    g_assert_nonnull(pop);
    g_assert_true(gtk_widget_get_visible(pop));
    GtkWidget* first = find_type(pop, GTK_TYPE_LABEL);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(first)), ==, "New Note");
    gtk_popover_popdown(GTK_POPOVER(pop));
    spin(50);
    g_assert_null(find_type(w->app->tree_view, GTK_TYPE_POPOVER)); /* unparented */
    world_free(w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    cfg = g_dir_make_tmp("test-notes-XXXXXX", NULL);
    g_setenv("XDG_CONFIG_HOME", cfg, TRUE);
    root = g_build_filename(cfg, "lookinfiles", "notes", NULL);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/notes/rows", test_rows);
    g_test_add_func("/notes/order", test_order);
    g_test_add_func("/notes/trash", test_trash);
    g_test_add_func("/notes/keys", test_keys);
    g_test_add_func("/notes/menu", test_menu);
    int rc = g_test_run();
    remove_tree(cfg);
    return rc;
}

/* Unit tests of editor_tab_menu (rust/lookin/src/editor/editor_tab_menu.rs):
 * the menu of an editor tab (the moves that do something by notebook and
 * side of the preview, the mode items and their dot, the toggles and their
 * check, the shortcuts of each mode, the file items of a file in a Git work
 * tree, outside, modified, a buffer, the file selected for compare), each
 * item's action; the menu of a movable page (moves, extra item, Close Tab,
 * separators, pages outside the editor); the moves done by the real editor
 * notebooks (split, to a neighbour, to the preview, to the editor panel);
 * the tab label's clicks. The C functions the menus call (diff_tab.c) are
 * wrapped; the editor's (split, line numbers, modes, preview pause, close)
 * and the wrapping (editor_modes) are the real ones, their effects checked; a remote machine is a mount never reached. Needs a display (GTK): skipped without one. */
#include "editor/editor.h"
#include "core/app_events.h"
#include "core/vfs.h"
#include "editor/editor_modes.h"
#include "editor/editor_private.h"
#include "git/git_state.h"
#include "widgets/diff_gutter.h"
#include "widgets/minimap.h"
#include "display_test.h"
#include <glib/gstdio.h>
#ifdef HAVE_GSV
#include <gtksourceview/gtksource.h>
#endif
#include <string.h>

static GString* events;
static const gchar* selected;

/* The language servers of the tabs: none */
void __wrap_code_intel_attach(AppData* app, EditorTab* tab);
void __wrap_code_intel_attach(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
}
void __wrap_code_intel_detach(AppData* app, EditorTab* tab);
void __wrap_code_intel_detach(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
}
void __wrap_diff_tab_open_texts(AppData* a, const gchar* title, const gchar* ll, const gchar* lp, const gchar* lt,
                                const gchar* rl, const gchar* rp, const gchar* rt, const gchar* hint);
void __wrap_diff_tab_open_texts(AppData* a, const gchar* title, const gchar* ll, const gchar* lp, const gchar* lt,
                                const gchar* rl, const gchar* rp, const gchar* rt, const gchar* hint) {
    (void)a;
    (void)lp;
    (void)rp;
    g_string_append_printf(events, "[texts %s|%s|%s|%s|%s|%s]", title, ll, lt, rl, rt, hint);
}
void __wrap_diff_tab_open_head(AppData* a, const gchar* path, const gchar* text);
void __wrap_diff_tab_open_head(AppData* a, const gchar* path, const gchar* text) {
    (void)a;
    g_string_append_printf(events, "[head %s %s]", strrchr(path, '/') + 1, text != NULL ? text : "(null)");
}
void __wrap_diff_tab_select_for_compare(AppData* a, const gchar* path);
void __wrap_diff_tab_select_for_compare(AppData* a, const gchar* path) {
    (void)a;
    g_string_append_printf(events, "[select %s]", strrchr(path, '/') + 1);
}
const gchar* __wrap_diff_tab_selected_for_compare(AppData* a);
const gchar* __wrap_diff_tab_selected_for_compare(AppData* a) {
    (void)a;
    return selected;
}
void __wrap_diff_tab_open_files(AppData* a, const gchar* l, const gchar* r);
void __wrap_diff_tab_open_files(AppData* a, const gchar* l, const gchar* r) {
    (void)a;
    g_string_append_printf(events, "[files %s %s]", l, strrchr(r, '/') + 1);
}

/* ------------------------------------------------------------------------- */

typedef struct {
    AppData* app;
    EditorTab* tab;
    GtkWidget* win;
    GtkWidget* ed_nb;      /* an editor notebook (in the editor box) */
    GtkWidget* outside_nb; /* a notebook outside it */
    GtkWidget* up_nb;      /* an editor notebook above ed_nb, or NULL */
    gchar* dir;
    gchar* in_repo;
    gchar* outside;
} World;

static void wait_ms(guint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static World* world_new(gboolean in_repo, EditorMode mode) {
    World* w = g_new0(World, 1);
    w->dir = g_dir_make_tmp("tab-menu-XXXXXX", NULL);
    gchar* git = g_build_filename(w->dir, "repo", ".git", NULL);
    g_mkdir_with_parents(git, 0700);
    g_free(git);
    w->in_repo = g_build_filename(w->dir, "repo", "main.c", NULL);
    w->outside = g_build_filename(w->dir, "notes.txt", NULL);
    g_file_set_contents(w->in_repo, "disk text\n", -1, NULL);
    g_file_set_contents(w->outside, "notes\n", -1, NULL);
    AppData* app = w->app = g_new0(AppData, 1);
    w->win = gtk_window_new();
    app->window = GTK_WINDOW(w->win);
    GtkWidget* root = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), NULL);
    gtk_box_append(GTK_BOX(root), app->notebook);
    app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(root), app->editor_box);
    w->ed_nb = gtk_notebook_new();
    gtk_box_append(GTK_BOX(app->editor_box), w->ed_nb);
    w->outside_nb = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(w->outside_nb), gtk_label_new("x"), NULL);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->outside_nb), gtk_label_new("y"), NULL);
    gtk_box_append(GTK_BOX(root), w->outside_nb);
    EditorTab* t = w->tab = g_new0(EditorTab, 1);
    t->app = app;
    t->path = g_strdup(in_repo ? w->in_repo : w->outside);
    t->name = g_path_get_basename(t->path);
    t->mode = mode;
#ifdef HAVE_GSV
    t->buffer = GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL)); /* a split's second view shares it */
#else
    t->buffer = gtk_text_buffer_new(NULL);
#endif
    gtk_text_buffer_set_text(t->buffer, "buffer text\n", -1);
    gtk_text_buffer_set_modified(t->buffer, FALSE);
    /* The view's own cursor, as editor_view_build() keeps it (a split's
     * second view closed gives it back) */
    GtkTextIter start;
    gtk_text_buffer_get_start_iter(t->buffer, &start);
    t->view_insert = gtk_text_buffer_create_mark(t->buffer, NULL, &start, FALSE);
    t->view_bound = gtk_text_buffer_create_mark(t->buffer, NULL, &start, FALSE);
    t->view = gtk_text_view_new_with_buffer(t->buffer);
    diff_gutter_attach(t->view, TRUE);
    t->tab_label = gtk_label_new("tab");
    GtkWidget* page = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_name(page, "page");
    gtk_box_append(GTK_BOX(page), t->view);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->ed_nb), page, t->tab_label);
    t->container = g_object_ref(page); /* the editor's refs: editor_close_tab() drops them */
    g_object_ref(t->tab_label);
    t->nb = w->ed_nb;
    app->editors = g_list_append(NULL, t);
    gtk_window_set_child(GTK_WINDOW(w->win), root);
    gtk_window_present(GTK_WINDOW(w->win));
    wait_ms(50);
    selected = NULL;
    g_string_truncate(events, 0);
    return w;
}

/* Wait until w is laid out */
static void wait_allocated(GtkWidget* w) {
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end && (gtk_widget_get_height(w) <= 0 || gtk_widget_get_width(w) <= 0)) {
        g_main_context_iteration(NULL, FALSE);
    }
    wait_ms(30);
}

/* An editor notebook above ed_nb: its neighbour up */
static void add_up_neighbor(World* w) {
    w->up_nb = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(w->up_nb), gtk_label_new("u"), NULL);
    gtk_box_prepend(GTK_BOX(w->app->editor_box), w->up_nb);
    wait_allocated(w->up_nb);
}

static void remove_up_neighbor(World* w) {
    gtk_box_remove(GTK_BOX(w->app->editor_box), w->up_nb);
    w->up_nb = NULL;
    wait_ms(30);
}

/* The notebook holding child as a page, or NULL */
static GtkNotebook* page_notebook(GtkWidget* child) {
    GtkWidget* parent = gtk_widget_get_parent(child);
    GtkWidget* nb = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK) : NULL;
    return nb != NULL && gtk_notebook_page_num(GTK_NOTEBOOK(nb), child) >= 0 ? GTK_NOTEBOOK(nb) : NULL;
}

/* child is the current page of nb */
static void assert_current_in(GtkWidget* child, GtkWidget* nb) {
    g_assert_true(page_notebook(child) == GTK_NOTEBOOK(nb));
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)), ==, gtk_notebook_page_num(GTK_NOTEBOOK(nb), child));
}

static void world_free(World* w) {
    /* (a watch timer may still walk the tabs once the window is gone) */
    g_clear_pointer(&w->app->editors, g_list_free);
    gtk_window_destroy(GTK_WINDOW(w->win));
    wait_ms(10);
    gchar* argv[] = {"rm", "-rf", w->dir, NULL};
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(w->dir);
    g_free(w->in_repo);
    g_free(w->outside);
    g_free(w);
    /* app and tab leak: handlers may still point at them */
}

static GtkWidget* popover_of(GtkWidget* target) {
    GtkWidget* found = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(target); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) found = c;
    }
    return found;
}

static void collect(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_BUTTON(w) || GTK_IS_SEPARATOR(w) ||
        (GTK_IS_LABEL(w) && gtk_widget_has_css_class(w, "dim-label"))) {
        g_ptr_array_add(out, w);
        if (GTK_IS_BUTTON(w)) return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) collect(c, out);
}

/* The menu as text: "Label [key]" per item, "*" before a marked one (dot or
 * check shown), "-" per separator, "(Header)" for the mode label */
static gchar* menu_text(GtkWidget* target) {
    GtkWidget* pop = popover_of(target);
    if (pop == NULL) return g_strdup("(none)");
    GPtrArray* items = g_ptr_array_new();
    collect(pop, items);
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < items->len; i++) {
        GtkWidget* it = g_ptr_array_index(items, i);
        if (s->len > 0) g_string_append_c(s, ';');
        if (GTK_IS_SEPARATOR(it)) {
            g_string_append_c(s, '-');
            continue;
        }
        if (GTK_IS_LABEL(it)) {
            g_string_append_printf(s, "(%s)", gtk_label_get_label(GTK_LABEL(it)));
            continue;
        }
        GtkWidget* row = gtk_button_get_child(GTK_BUTTON(it));
        GtkWidget* first = gtk_widget_get_first_child(row);
        gboolean marker = GTK_IS_IMAGE(first) || (GTK_IS_LABEL(first) && g_strcmp0(gtk_label_get_label(GTK_LABEL(first)), "●") == 0);
        if (marker && gtk_widget_get_opacity(first) > 0.5) g_string_append_c(s, '*');
        for (GtkWidget* c = marker ? gtk_widget_get_next_sibling(first) : first; c != NULL; c = gtk_widget_get_next_sibling(c)) {
            if (!GTK_IS_LABEL(c)) continue;
            if (gtk_widget_has_css_class(c, "shortcut-badge")) {
                g_string_append_printf(s, " [%s]", gtk_label_get_label(GTK_LABEL(c)));
            } else {
                g_string_append(s, gtk_label_get_label(GTK_LABEL(c)));
            }
        }
    }
    g_ptr_array_free(items, TRUE);
    return g_string_free(s, FALSE);
}

#define assert_menu(target, expected)                                                                          \
    do {                                                                                                       \
        gchar* got_ = menu_text(target);                                                                       \
        g_assert_cmpstr(got_, ==, expected);                                                                   \
        g_free(got_);                                                                                          \
    } while (0)

/* The item whose label starts with prefix clicked; the popover then closes */
static void click(GtkWidget* target, const gchar* prefix) {
    GtkWidget* pop = popover_of(target);
    g_assert_nonnull(pop);
    GPtrArray* items = g_ptr_array_new();
    collect(pop, items);
    GtkWidget* hit = NULL;
    for (guint i = 0; i < items->len && hit == NULL; i++) {
        GtkWidget* it = g_ptr_array_index(items, i);
        if (!GTK_IS_BUTTON(it)) continue;
        for (GtkWidget* c = gtk_widget_get_first_child(gtk_button_get_child(GTK_BUTTON(it))); c != NULL;
             c = gtk_widget_get_next_sibling(c)) {
            if (GTK_IS_LABEL(c) && g_str_has_prefix(gtk_label_get_label(GTK_LABEL(c)), prefix)) hit = it;
        }
    }
    g_ptr_array_free(items, TRUE);
    g_assert_nonnull(hit);
    g_signal_emit_by_name(hit, "clicked");
    wait_ms(30);
    g_assert_null(popover_of(target)); /* popped down, unparented */
}

static void close_menu(GtkWidget* target) {
    GtkWidget* pop = popover_of(target);
    if (pop != NULL) gtk_popover_popdown(GTK_POPOVER(pop));
    wait_ms(20);
}

static void events_are(const gchar* expected) {
    g_assert_cmpstr(events->str, ==, expected);
    g_string_truncate(events, 0);
}

#define SHOW(w) editor_tab_show_context_menu((w)->app, (w)->tab, (w)->tab->tab_label)

/* ------------------------------------------------------------------------- */

static void test_tab_menu_items(void) {
    if (no_display()) return;
    World* w = world_new(TRUE, EDITOR_MODE_NOTEPAD);
    /* Editor notebook with one page, no neighbour: Move Left (to the preview) only */
    SHOW(w);
    assert_menu(w->tab->tab_label,
                "Move Left [Ctrl+Alt+Left];-;(Tab Mode);*Notepad;Emacs;Vim;-;Line Numbers [Ctrl+Alt+N];Wrap Lines;-;"
                "Split Right;Split Down;-;Reload from Disk;Compare with HEAD;Select for Compare;Copy Name;"
                "Copy Git Relative Path;Copy Path;-;Close Tab [Ctrl+W]");
    GtkWidget* pop = popover_of(w->tab->tab_label);
    g_assert_true(gtk_popover_get_has_arrow(GTK_POPOVER(pop)));
    g_assert_cmpint(gtk_popover_get_position(GTK_POPOVER(pop)), ==, GTK_POS_BOTTOM);
    g_assert_false(gtk_widget_get_hexpand(pop));
    g_assert_true(gtk_widget_get_hexpand_set(pop));
    close_menu(w->tab->tab_label);
    g_assert_null(popover_of(w->tab->tab_label));

    /* More pages and neighbours; Vim keys; toggles marked; modified; a file selected */
    gtk_notebook_append_page(GTK_NOTEBOOK(w->ed_nb), gtk_label_new("2"), NULL);
    add_up_neighbor(w);
    w->tab->mode = EDITOR_MODE_VIM;
    diff_gutter_set_line_numbers(w->tab->view, TRUE);
    gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(w->tab->view), GTK_WRAP_WORD_CHAR);
    g_free(w->tab->name);
    w->tab->name = g_strdup("main.md"); /* renderable: its saves update the preview */
    gtk_text_buffer_set_modified(w->tab->buffer, TRUE);
    selected = "/x/other.c";
    w->tab->minimap = minimap_new_for_view(w->tab->view, "editor");
    minimap_view_set_enabled(w->tab->minimap, FALSE);
    SHOW(w);
    assert_menu(w->tab->tab_label,
                "Move Right [Ctrl+Alt+Right];Move Left [Ctrl+Alt+Left];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;"
                "(Tab Mode);Notepad;Emacs;*Vim;-;*Line Numbers [Ctrl+Alt+N];*Wrap Lines;Minimap;*Update Preview;-;"
                "Split Right [Ctrl+W v];Split Down [Ctrl+W s];-;Reload from Disk [:e!];Compare with Saved;"
                "Compare with HEAD;Select for Compare;Compare with “other.c”;Copy Name;Copy Git Relative Path;"
                "Copy Path;-;Close Tab [Ctrl+W]");
    close_menu(w->tab->tab_label);

    /* The preview notebook: every move but toward the preview's side; Org-mode */
    w->tab->nb = w->app->notebook;
    w->tab->mode = EDITOR_MODE_ORGMODE;
    w->tab->preview_paused = TRUE;
    selected = w->tab->path; /* itself: no Compare with */
    SHOW(w);
    assert_menu(w->tab->tab_label,
                "Move Right [Ctrl+Alt+Right];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;(Tab Mode);Notepad;"
                "*Emacs (Org-mode);Vim;-;*Line Numbers [Ctrl+Alt+N];*Wrap Lines;Minimap;Update Preview;-;"
                "Split Right [C-x 3];Split Down [C-x 2];-;Reload from Disk [M-x revert-buffer];Compare with Saved;"
                "Compare with HEAD;Select for Compare;Copy Name;Copy Git Relative Path;Copy Path;-;Close Tab [Ctrl+W]");
    close_menu(w->tab->tab_label);
    /* The editor panel left of the preview: the preview is right */
    w->app->num_workspaces = 1;
    w->app->current_ws = 0;
    w->app->workspaces[0].editor_first = TRUE;
    w->tab->mode = EDITOR_MODE_EMACS;
    SHOW(w);
    gchar* t = menu_text(w->tab->tab_label);
    g_assert_true(g_str_has_prefix(t, "Move Left [Ctrl+Alt+Left];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;"
                                      "(Tab Mode);Notepad;*Emacs;Vim"));
    g_free(t);
    close_menu(w->tab->tab_label);
    /* No notebook of its own: the target notebook's moves (the editor
     * panel's first notebook, one page, ed_nb below it) */
    w->tab->nb = NULL;
    SHOW(w);
    t = menu_text(w->tab->tab_label);
    g_assert_true(g_str_has_prefix(t, "Move Right [Ctrl+Alt+Right];Move Down [Ctrl+Alt+Down];-;(Tab Mode)"));
    g_free(t);
    close_menu(w->tab->tab_label);
    /* No notebook at all: no moves */
    GtkWidget* preview = w->app->notebook;
    w->app->notebook = NULL;
    gtk_widget_set_visible(w->app->editor_box, FALSE);
    SHOW(w);
    t = menu_text(w->tab->tab_label);
    g_assert_true(g_str_has_prefix(t, "(Tab Mode);Notepad;*Emacs;Vim;-;"));
    g_free(t);
    close_menu(w->tab->tab_label);
    w->app->notebook = preview;
    gtk_widget_set_visible(w->app->editor_box, TRUE);
    /* A lone page of an editor notebook moving away from the preview, no neighbour: not offered */
    w->tab->nb = w->ed_nb;
    gtk_notebook_remove_page(GTK_NOTEBOOK(w->ed_nb), 1);
    remove_up_neighbor(w);
    wait_allocated(w->ed_nb);
    SHOW(w);
    t = menu_text(w->tab->tab_label);
    g_assert_true(g_str_has_prefix(t, "Move Right [Ctrl+Alt+Right];-;(Tab Mode)"));
    g_free(t);
    close_menu(w->tab->tab_label);
    /* NULL arguments: no menu */
    editor_tab_show_context_menu(NULL, w->tab, w->tab->tab_label);
    editor_tab_show_context_menu(w->app, NULL, w->tab->tab_label);
    editor_tab_show_context_menu(w->app, w->tab, NULL);
    g_assert_null(popover_of(w->tab->tab_label));
    world_free(w);

    /* Outside a work tree: no HEAD nor relative path */
    w = world_new(FALSE, EDITOR_MODE_NOTEPAD);
    SHOW(w);
    assert_menu(w->tab->tab_label,
                "Move Left [Ctrl+Alt+Left];-;(Tab Mode);*Notepad;Emacs;Vim;-;Line Numbers [Ctrl+Alt+N];Wrap Lines;-;"
                "Split Right;Split Down;-;Reload from Disk;Select for Compare;Copy Name;Copy Path;-;Close Tab [Ctrl+W]");
    close_menu(w->tab->tab_label);
    /* A remote file: Compare with HEAD when the explorer's Git state covers it */
    g_free(w->tab->path);
    w->tab->path = g_strdup("/virtual/tab-menu/src/x.c");
    SHOW(w);
    t = menu_text(w->tab->tab_label);
    g_assert_null(strstr(t, "Compare with HEAD"));
    g_free(t);
    close_menu(w->tab->tab_label);
    w->app->git_state = git_state_new(g_hash_table_new(g_str_hash, g_str_equal), "/virtual/tab-menu", FALSE, 0, 0);
    SHOW(w);
    t = menu_text(w->tab->tab_label);
    g_assert_nonnull(strstr(t, "Reload from Disk;Compare with HEAD;Select for Compare;Copy Name;Copy Path;-;"));
    g_free(t);
    close_menu(w->tab->tab_label);
    /* Not remote: the Git state alone does not offer it */
    g_free(w->tab->path);
    w->tab->path = g_strdup("/elsewhere/tab-menu/x.c");
    git_state_free(w->app->git_state);
    w->app->git_state = git_state_new(g_hash_table_new(g_str_hash, g_str_equal), "/elsewhere/tab-menu", FALSE, 0, 0);
    SHOW(w);
    t = menu_text(w->tab->tab_label);
    g_assert_null(strstr(t, "Compare with HEAD"));
    g_free(t);
    close_menu(w->tab->tab_label);
    /* A buffer: no file items */
    w->tab->is_buffer = TRUE;
    SHOW(w);
    assert_menu(w->tab->tab_label,
                "Move Left [Ctrl+Alt+Left];-;(Tab Mode);*Notepad;Emacs;Vim;-;Line Numbers [Ctrl+Alt+N];Wrap Lines;-;"
                "Split Right;Split Down;-;Close Tab [Ctrl+W]");
    close_menu(w->tab->tab_label);
    world_free(w);
}

static void test_tab_menu_actions(void) {
    if (no_display()) return;
    World* w = world_new(TRUE, EDITOR_MODE_NOTEPAD);
    editor_modes_init_tab(w->app, w->tab); /* its modes' state: the modes switch */
    gtk_notebook_append_page(GTK_NOTEBOOK(w->ed_nb), gtk_label_new("2"), NULL);
    add_up_neighbor(w);
    static const struct {
        const gchar* item;
        const gchar* events;
    } ITEMS[] = {
        {"Split Right", ""}, {"Split Down", ""}, {"Line Numbers", ""},
        {"Wrap Lines", ""},   {"Emacs", ""},    {"Vim", ""},       {"Notepad", ""},
        {"Select for Compare", "[select main.c]"},
        {"Compare with HEAD", "[head main.c (null)]"},
    };
    for (guint i = 0; i < G_N_ELEMENTS(ITEMS); i++) {
        gboolean numbers = diff_gutter_get_line_numbers(w->tab->view);
        SHOW(w);
        click(w->tab->tab_label, ITEMS[i].item);
        events_are(ITEMS[i].events);
        if (i <= 1) {
            /* A split (the real editor_split_tab()): a second view of the
             * file in a notebook of its own, right of or below ed_nb; closed */
            g_assert_cmpuint(g_list_length(w->app->editors), ==, 2);
            EditorTab* twin = g_list_last(w->app->editors)->data;
            g_assert_cmpstr(twin->path, ==, w->tab->path);
            g_assert_true(twin->buffer == w->tab->buffer);
            GtkWidget* paned = gtk_widget_get_parent(twin->nb);
            g_assert_true(GTK_IS_PANED(paned));
            g_assert_true(gtk_paned_get_end_child(GTK_PANED(paned)) == twin->nb);
            g_assert_true(gtk_orientable_get_orientation(GTK_ORIENTABLE(paned)) ==
                          (i == 0 ? GTK_ORIENTATION_HORIZONTAL : GTK_ORIENTATION_VERTICAL));
            editor_close_tab(w->app, twin);
            g_assert_cmpuint(g_list_length(w->app->editors), ==, 1);
            wait_ms(20);
        }
        /* Line Numbers: the view's numbers toggled (the real
         * editor_toggle_line_numbers()) */
        g_assert_cmpint(diff_gutter_get_line_numbers(w->tab->view), ==, i == 2 ? !numbers : numbers);
        /* The modes: the tab's (the real editor_set_tab_mode()) */
        if (i >= 4 && i <= 6) {
            g_assert_cmpint(w->tab->mode, ==, i == 4 ? EDITOR_MODE_EMACS : i == 5 ? EDITOR_MODE_VIM : EDITOR_MODE_NOTEPAD);
        }
        /* Wrap Lines: the view's wrapping toggled (editor_mode_toggle_wrap) */
        g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w->tab->view)), ==,
                        i >= 3 ? GTK_WRAP_WORD_CHAR : GTK_WRAP_NONE);
    }
    /* Copies: the notice says what */
    SHOW(w);
    click(w->tab->tab_label, "Copy Name");
    g_assert_cmpstr(app_notice_get(w->app, NULL, NULL), ==, "Copied “main.c”");
    SHOW(w);
    click(w->tab->tab_label, "Copy Git Relative Path");
    g_assert_cmpstr(app_notice_get(w->app, NULL, NULL), ==, "Copied “main.c”");
    SHOW(w);
    click(w->tab->tab_label, "Copy Path");
    gchar* expected = g_strdup_printf("Copied “%s”", w->in_repo);
    g_assert_cmpstr(app_notice_get(w->app, NULL, NULL), ==, expected);
    g_free(expected);
    /* Update Preview (a renderable file): paused toggled (the real
     * editor_set_preview_paused()) */
    g_free(w->tab->name);
    w->tab->name = g_strdup("main.md");
    w->tab->preview_paused = TRUE;
    SHOW(w);
    click(w->tab->tab_label, "Update Preview");
    g_assert_false(w->tab->preview_paused);
    SHOW(w);
    click(w->tab->tab_label, "Update Preview");
    g_assert_true(w->tab->preview_paused);
    events_are("");
    g_free(w->tab->name);
    w->tab->name = g_strdup("main.c");
    /* Minimap: this tab's toggled */
    w->tab->minimap = minimap_new_for_view(w->tab->view, "editor");
    minimap_view_set_enabled(w->tab->minimap, TRUE);
    SHOW(w);
    click(w->tab->tab_label, "Minimap");
    g_assert_false(minimap_view_enabled(w->tab->minimap));
    SHOW(w);
    click(w->tab->tab_label, "Minimap");
    g_assert_true(minimap_view_enabled(w->tab->minimap));
    /* Compare with Saved, with HEAD on a modified buffer, with the selected file */
    gtk_text_buffer_set_modified(w->tab->buffer, TRUE);
    SHOW(w);
    click(w->tab->tab_label, "Compare with Saved");
    events_are("[texts main.c (Saved ↔ Buffer)|main.c (Saved)|disk text\n|main.c (Buffer)|buffer text\n|main.c]");
    g_free(w->tab->name);
    w->tab->name = NULL;
    SHOW(w);
    click(w->tab->tab_label, "Compare with Saved");
    g_assert_true(g_str_has_prefix(events->str, "[texts /"));
    g_assert_nonnull(strstr(events->str, "/repo/main.c (Saved)|disk text"));
    g_string_truncate(events, 0);
    SHOW(w);
    click(w->tab->tab_label, "Compare with HEAD");
    events_are("[head main.c buffer text\n]");
    selected = "/x/other.c";
    SHOW(w);
    click(w->tab->tab_label, "Compare with “other.c”");
    events_are("[files /x/other.c main.c]");
    /* Saved file gone: nothing */
    g_unlink(w->in_repo);
    SHOW(w);
    click(w->tab->tab_label, "Compare with Saved");
    events_are("");
    /* Reload from Disk: the buffer reads the file again */
    g_file_set_contents(w->in_repo, "new disk\n", -1, NULL);
    gtk_text_buffer_set_modified(w->tab->buffer, FALSE);
    SHOW(w);
    click(w->tab->tab_label, "Reload from Disk");
    GtkTextIter a, e;
    gtk_text_buffer_get_bounds(w->tab->buffer, &a, &e);
    gchar* text = gtk_text_buffer_get_text(w->tab->buffer, &a, &e, TRUE);
    g_assert_cmpstr(text, ==, "new disk"); /* the reload drops the last newline */
    g_free(text);
    /* Close Tab: the real editor_close_tab(), its page gone */
    gtk_text_buffer_set_modified(w->tab->buffer, FALSE);
    GtkWidget* page = w->tab->container;
    g_assert_cmpint(gtk_notebook_page_num(GTK_NOTEBOOK(w->ed_nb), page), >=, 0);
    SHOW(w);
    click(w->tab->tab_label, "Close Tab");
    g_assert_null(w->app->editors);
    g_assert_cmpint(gtk_notebook_page_num(GTK_NOTEBOOK(w->ed_nb), page), ==, -1);
    events_are("");
    world_free(w);
}

/* The four moves, each from ed_nb with two pages and a neighbour up (one
 * page; the preview to the left) */
static void test_tab_menu_moves(void) {
    if (no_display()) return;
    static const gchar* MOVES[] = {"Move Right", "Move Left", "Move Up", "Move Down"};
    for (guint i = 0; i < G_N_ELEMENTS(MOVES); i++) {
        World* w = world_new(TRUE, EDITOR_MODE_NOTEPAD);
        GtkWidget* other = gtk_label_new("2");
        gtk_notebook_append_page(GTK_NOTEBOOK(w->ed_nb), other, NULL);
        add_up_neighbor(w);
        GtkWidget* page = w->tab->container;
        SHOW(w);
        click(w->tab->tab_label, MOVES[i]);
        events_are("");
        GtkWidget* nb = w->tab->nb;
        g_assert_true(w->app->last_focused_editor == w->tab);
        g_assert_true(gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), page) == w->tab->tab_label);
        g_assert_true(gtk_notebook_get_tab_reorderable(GTK_NOTEBOOK(nb), page));
        g_assert_true(gtk_notebook_get_tab_detachable(GTK_NOTEBOOK(nb), page));
        assert_current_in(page, nb);
        assert_current_in(other, w->ed_nb); /* left alone in ed_nb */
        g_assert_true(gtk_widget_get_visible(w->app->editor_box));
        if (i == 1) { /* toward the preview: into it */
            g_assert_true(nb == w->app->notebook);
            g_assert_cmpint(gtk_notebook_page_num(GTK_NOTEBOOK(nb), page), ==, 1);
        } else if (i == 2) { /* the neighbour */
            g_assert_true(nb == w->up_nb);
        } else { /* ed_nb split: the new notebook right of it, or below */
            GtkWidget* paned = gtk_widget_get_parent(nb);
            g_assert_true(GTK_IS_PANED(paned));
            g_assert_true(gtk_widget_get_parent(paned) == w->app->editor_box);
            g_assert_true(gtk_paned_get_start_child(GTK_PANED(paned)) == w->ed_nb);
            g_assert_true(gtk_paned_get_end_child(GTK_PANED(paned)) == nb);
            g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(paned)), ==,
                            i == 0 ? GTK_ORIENTATION_HORIZONTAL : GTK_ORIENTATION_VERTICAL);
            g_assert_cmpstr(gtk_widget_get_name(nb), ==, "editor-notebook");
            g_assert_cmpstr(gtk_notebook_get_group_name(GTK_NOTEBOOK(nb)), ==, "editor-tabs");
        }
        world_free(w);
    }
}

static void on_close(GtkWidget* child, gpointer data) {
    g_string_append_printf(events, "[on_close %s %s]", gtk_widget_get_name(child), (const gchar*)data);
}

static void on_extra(GtkWidget* child, gpointer data) {
    g_string_append_printf(events, "[on_extra %s %s]", gtk_widget_get_name(child), (const gchar*)data);
}

static void test_page_menu(void) {
    if (no_display()) return;
    World* w = world_new(TRUE, EDITOR_MODE_NOTEPAD);
    /* A movable page alone in ed_nb (the editor tab gone) */
    GtkWidget* child = gtk_label_new("p");
    gtk_widget_set_name(child, "page");
    editor_page_set_movable(child);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->ed_nb), child, gtk_label_new("p"));
    gtk_notebook_remove_page(GTK_NOTEBOOK(w->ed_nb), 0);
    g_clear_pointer(&w->app->editors, g_list_free);
    GtkWidget* target = gtk_label_new("target");
    gtk_box_append(GTK_BOX(gtk_widget_get_parent(w->app->editor_box)), target);
    wait_allocated(target);
    editor_page_show_context_menu(w->app, child, target, on_close, "d");
    assert_menu(target, "Move Left [Ctrl+Alt+Left];-;Close Tab [Ctrl+W]");
    click(target, "Close Tab");
    events_are("[on_close page d]");
    /* No close: no Close Tab */
    editor_page_show_context_menu(w->app, child, target, NULL, "d");
    assert_menu(target, "Move Left [Ctrl+Alt+Left]");
    close_menu(target);
    /* An extra item first */
    editor_page_show_context_menu_extra(w->app, child, target, on_close, "d", "Extra", on_extra);
    assert_menu(target, "Extra;-;Move Left [Ctrl+Alt+Left];-;Close Tab [Ctrl+W]");
    click(target, "Extra");
    events_are("[on_extra page d]");
    /* Without its function: no extra item */
    editor_page_show_context_menu_extra(w->app, child, target, on_close, "d", "Extra", NULL);
    assert_menu(target, "Move Left [Ctrl+Alt+Left];-;Close Tab [Ctrl+W]");
    close_menu(target);
    /* Outside the editor box (the terminal panel), in no notebook: no moves */
    GtkWidget* outside = gtk_notebook_get_nth_page(GTK_NOTEBOOK(w->outside_nb), 0);
    gtk_widget_set_name(outside, "out");
    editor_page_show_context_menu_extra(w->app, outside, target, on_close, "d", "Extra", on_extra);
    assert_menu(target, "Extra;-;Close Tab [Ctrl+W]");
    close_menu(target);
    GtkWidget* loose = g_object_ref_sink(gtk_label_new("loose"));
    editor_page_show_context_menu(w->app, loose, target, on_close, "d");
    assert_menu(target, "Close Tab [Ctrl+W]");
    close_menu(target);
    g_object_unref(loose);
    /* Move Left: into the preview notebook; ed_nb left empty goes, the
     * editor panel hides */
    editor_page_show_context_menu(w->app, child, target, on_close, "d");
    click(target, "Move Left");
    assert_current_in(child, w->app->notebook);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(w->app->notebook)), ==, 2);
    g_assert_null(gtk_widget_get_first_child(w->app->editor_box));
    g_assert_false(gtk_widget_get_visible(w->app->editor_box));
    g_assert_true(gtk_notebook_get_tab_detachable(GTK_NOTEBOOK(w->app->notebook), child));
    w->ed_nb = NULL;
    /* The preview notebook: away from the preview's side only, each into a
     * notebook of the editor panel (made when there is none), the preview
     * back on its first page */
    static const gchar* MOVES[] = {"Move Up", "Move Down", "Move Right"};
    GtkWidget* panel_nb = NULL;
    for (guint i = 0; i < G_N_ELEMENTS(MOVES); i++) {
        gtk_notebook_set_current_page(GTK_NOTEBOOK(w->app->notebook), 1);
        editor_page_show_context_menu(w->app, child, target, on_close, "d");
        assert_menu(target, "Move Right [Ctrl+Alt+Right];Move Down [Ctrl+Alt+Down];Move Up [Ctrl+Alt+Up];-;Close Tab [Ctrl+W]");
        click(target, MOVES[i]);
        g_assert_nonnull(w->app->editor_notebook);
        if (panel_nb == NULL) panel_nb = w->app->editor_notebook;
        g_assert_true(w->app->editor_notebook == panel_nb); /* made once */
        g_assert_true(gtk_widget_get_parent(panel_nb) == w->app->editor_box);
        assert_current_in(child, panel_nb);
        g_assert_true(gtk_widget_get_visible(w->app->editor_box));
        g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w->app->notebook)), ==, 0);
        editor_move_page_to(w->app, child, GTK_NOTEBOOK(w->app->notebook), -1);
        assert_current_in(child, w->app->notebook);
    }
    events_are("");
    /* NULL arguments: no menu */
    editor_page_show_context_menu(NULL, child, target, on_close, "d");
    editor_page_show_context_menu(w->app, NULL, target, on_close, "d");
    editor_page_show_context_menu(w->app, child, NULL, on_close, "d");
    g_assert_null(popover_of(target));
    world_free(w);
}

static void emit_click(GtkWidget* label, guint button, const gchar* signal) {
    GListModel* ctls = gtk_widget_observe_controllers(label);
    gint found = 0;
    for (guint i = 0; i < g_list_model_get_n_items(ctls); i++) {
        GtkEventController* c = g_list_model_get_item(ctls, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button) {
            g_signal_emit_by_name(c, signal, 1, 3.0, 4.0);
            found++;
        }
        g_object_unref(c);
    }
    g_object_unref(ctls);
    g_assert_cmpint(found, ==, 1);
}

static void test_label_clicks(void) {
    if (no_display()) return;
    World* w = world_new(TRUE, EDITOR_MODE_NOTEPAD);
    editor_tab_label_connect(w->tab);
    emit_click(w->tab->tab_label, GDK_BUTTON_SECONDARY, "pressed");
    g_assert_nonnull(popover_of(w->tab->tab_label));
    close_menu(w->tab->tab_label);
    g_assert_null(w->app->last_focused_editor);
    emit_click(w->tab->tab_label, GDK_BUTTON_PRIMARY, "pressed");
    g_assert_true(w->app->last_focused_editor == w->tab);
    wait_ms(20);
    g_assert_true(gtk_widget_has_focus(w->tab->view));
    events_are("");
    /* No app: nothing */
    w->tab->app = NULL;
    emit_click(w->tab->tab_label, GDK_BUTTON_MIDDLE, "released");
    emit_click(w->tab->tab_label, GDK_BUTTON_SECONDARY, "pressed");
    g_assert_null(popover_of(w->tab->tab_label));
    g_assert_nonnull(w->app->editors);
    w->tab->app = w->app;
    /* The middle button released: closed (the real editor_close_tab()) */
    emit_click(w->tab->tab_label, GDK_BUTTON_MIDDLE, "pressed");
    g_assert_nonnull(w->app->editors);
    emit_click(w->tab->tab_label, GDK_BUTTON_MIDDLE, "released");
    g_assert_null(w->app->editors);
    events_are("");
    world_free(w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    events = g_string_new(NULL);
    /* A remote machine never reached: its paths are remote (vfs_is_remote) */
    SshTarget dead = {.host = "tab-menu-dead-host"};
    vfs_mount("/virtual/tab-menu", &dead, "/srv");
    g_test_add_func("/editor_tab_menu/tab_menu_items", test_tab_menu_items);
    g_test_add_func("/editor_tab_menu/tab_menu_actions", test_tab_menu_actions);
    g_test_add_func("/editor_tab_menu/tab_menu_moves", test_tab_menu_moves);
    g_test_add_func("/editor_tab_menu/page_menu", test_page_menu);
    g_test_add_func("/editor_tab_menu/label_clicks", test_label_clicks);
    return g_test_run();
}

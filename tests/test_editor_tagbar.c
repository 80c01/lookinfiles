/* Unit tests of editor_tagbar (rust/lookin/src/editor/editor_tagbar.rs):
 * the preference followed by new tabs, available / shown / list by file
 * type; toggle (a message for a text file, the focus in the list or back
 * in the view, the layout event, NULL); set_shown over every workspace;
 * set_width moving the handles; the outline read again after a pause in
 * the edits, a hidden tagbar shown when the file gets an outline; the
 * cursor followed (not while the list has the focus); a row activated
 * (the jump through the real editor_open_at, or the cursor placed and
 * centred by the real editor_center_cursor in a buffer without a file), Escape and q in the list, the close button; Vim
 * mode (the status line, its sort and file, the inactive class by the
 * focus, the command line hidden while the search bar shows); Markdown
 * headings without a sort button; release (the list left takes no key);
 * the states taken, compared (the preference alone too) and restored.
 * The real code_intel asks a fake language server (fake_lsp.h) for C files,
 * which has no symbols: the outline comes from the scanner, each reading
 * seen as a request of the server. Needs a display (GTK): skipped without
 * one. */
#include "editor/editor_tagbar.h"
#include "code/code_intel.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "display_test.h"
#include "fake_lsp.h"
#include <string.h>

static GString* calls;

static gchar* project;
static guint symbols_seen; /* the outline requests of the server checked */

/* A tab's path: "/p/" is the project folder */
static gchar* path_of(const gchar* path) {
    if (path == NULL || !g_str_has_prefix(path, "/p/")) return g_strdup(path);
    return g_build_filename(project, path + 3, NULL);
}

static void message(EditorTab* tab, const gchar* text) {
    g_string_append_printf(calls, "[message %s: %s]", tab->name, text);
}

static void on_layout(AppData* app) {
    (void)app;
    g_string_append(calls, "[layout]");
}

/* The calls since the last check: the outline read for a file ("[symbols
 * name]", in this order, a request of the server) then the other calls */
static void check_calls(const gchar* want) {
    GString* others = g_string_new(NULL);
    GString* symbols = g_string_new(NULL);
    guint n = 0;
    for (const gchar* p = want; *p != '\0';) {
        const gchar* end = strchr(p, ']');
        g_assert_nonnull(end);
        if (g_str_has_prefix(p, "[symbols ")) {
            g_string_append_len(symbols, p, end + 1 - p);
            n++;
        } else {
            g_string_append_len(others, p, end + 1 - p);
        }
        p = end + 1;
    }
    if (n > 0) {
        FAKE_LSP_SPIN_UNTIL(fake_lsp_count("textDocument/documentSymbol") >= symbols_seen + n);
        fake_lsp_barrier(); /* and no more */
    }
    GString* got = g_string_new(NULL);
    for (guint i = symbols_seen; i < fake_lsp_count("textDocument/documentSymbol"); i++) {
        gchar* params = NULL;
        fake_lsp_find("textDocument/documentSymbol", i, &params);
        gchar* uri_end = strstr(params, "\"}");
        g_assert_nonnull(uri_end);
        *uri_end = '\0';
        g_string_append_printf(got, "[symbols %s]", strrchr(params, '/') + 1);
        g_free(params);
        symbols_seen++;
    }
    g_assert_cmpstr(got->str, ==, symbols->str);
    g_assert_cmpstr(calls->str, ==, others->str);
    g_string_truncate(calls, 0);
    g_string_free(got, TRUE);
    g_string_free(symbols, TRUE);
    g_string_free(others, TRUE);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static const gchar* const C_TEXT = "int alpha(void) {\n    return 1;\n}\n\nstruct beta {\n    int x;\n};\n\nvoid "
                                   "delta(int a) {\n    alpha();\n}\n";
static const gchar* const MD_TEXT = "# Title\n\ntext\n\n## Sub part\n\nmore\n";

typedef struct {
    EditorTab tab;
    GtkWidget* paned;
    GtkWidget* statusline;
    GtkWidget* commandline;
    GtkWidget* host;
} Tab;

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* box;
} World;

static void world_init(World* w, gboolean pref) {
    fake_lsp_reset();
    fake_lsp_caps("{\"documentSymbolProvider\":true}");
    fake_lsp_auto("textDocument/documentSymbol", "[]");
    symbols_seen = 0;
    w->app = g_new0(AppData, 1);
    app_events_subscribe(w->app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    w->app->settings.tagbar = pref;
    w->app->editor_tagbar_width = 200;
    w->box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_size_request(w->box, 700, 600);
    w->win = display_test_window(w->box);
}

static void tab_init(World* w, Tab* t, const gchar* path, const gchar* name, const gchar* text) {
    memset(t, 0, sizeof *t);
    t->tab.app = w->app;
    t->tab.path = path_of(path);
    t->tab.name = g_strdup(name);
    t->tab.buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(t->tab.buffer, text, -1);
    GtkTextIter start;
    gtk_text_buffer_get_start_iter(t->tab.buffer, &start);
    gtk_text_buffer_place_cursor(t->tab.buffer, &start);
    t->tab.view = gtk_text_view_new_with_buffer(t->tab.buffer);
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), t->tab.view);
    gtk_widget_set_hexpand(sw, TRUE);
    t->paned = editor_tagbar_wrap(w->app, &t->tab, sw);
    gtk_widget_set_vexpand(t->paned, TRUE);
    gtk_box_append(GTK_BOX(w->box), t->paned);
    t->statusline = gtk_label_new("status");
    gtk_box_append(GTK_BOX(w->box), t->statusline);
    t->host = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    t->commandline = gtk_label_new("command");
    gtk_box_append(GTK_BOX(t->host), t->commandline);
    gtk_box_append(GTK_BOX(w->box), t->host);
    w->app->editors = g_list_append(w->app->editors, &t->tab);
}

static void tab_clear(Tab* t) {
    editor_tagbar_release(&t->tab);
    g_object_unref(t->tab.buffer);
    g_free(t->tab.path);
    g_free(t->tab.name);
}

static void world_clear(World* w) {
    code_intel_shutdown(w->app);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
    g_list_free(w->app->editors);
    for (gint i = 0; i < w->app->num_workspaces; i++) g_list_free(w->app->workspaces[i].editors);
    g_free(w->app);
    g_string_truncate(calls, 0);
}

static guint rows(Tab* t) {
    GtkWidget* list = editor_tagbar_list(&t->tab);
    g_assert_nonnull(list);
    return g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
}

static guint selected(Tab* t) {
    GtkWidget* list = editor_tagbar_list(&t->tab);
    return gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
}

/* Wait until the list of t has n rows (5 s at most) */
static void wait_rows(Tab* t, guint n) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (rows(t) != n && g_get_monotonic_time() < end) spin(10);
    g_assert_cmpuint(rows(t), ==, n);
}

static GtkWidget* focus_of(World* w) {
    return gtk_root_get_focus(GTK_ROOT(w->win));
}

static gboolean focus_in(World* w, GtkWidget* widget) {
    GtkWidget* f = focus_of(w);
    return f != NULL && (f == widget || gtk_widget_is_ancestor(f, widget));
}

static void place_line(Tab* t, gint line) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(t->tab.buffer, &it, line);
    gtk_text_buffer_place_cursor(t->tab.buffer, &it);
}

/* A key typed in the list (its key controller, or an ancestor's) */
static gboolean key(GtkWidget* w, guint keyval) {
    for (GtkWidget* x = w; x != NULL; x = gtk_widget_get_parent(x)) {
        GListModel* ctl = gtk_widget_observe_controllers(x);
        for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
            GtkEventController* c = g_list_model_get_item(ctl, i);
            g_object_unref(c);
            if (GTK_IS_EVENT_CONTROLLER_KEY(c)) {
                g_object_unref(ctl);
                gboolean handled = FALSE;
                g_signal_emit_by_name(c, "key-pressed", keyval, 0, 0, &handled);
                return handled;
            }
        }
        g_object_unref(ctl);
    }
    return FALSE;
}

/* The first descendant of w of type t */
static GtkWidget* find(GtkWidget* w, GType type) {
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type)) return c;
        GtkWidget* d = find(c, type);
        if (d != NULL) return d;
    }
    return NULL;
}

/* The tagbar's "Tagbar" status line (its first label is the badge) */
static GtkWidget* status_of(Tab* t) {
    GtkWidget* stack[64];
    gint n = 0;
    stack[n++] = t->paned;
    while (n > 0) {
        GtkWidget* x = stack[--n];
        if (gtk_widget_has_css_class(x, "vim-statusline")) return x;
        for (GtkWidget* c = gtk_widget_get_first_child(x); c != NULL && n < 64; c = gtk_widget_get_next_sibling(c)) {
            stack[n++] = c;
        }
    }
    return NULL;
}

static const gchar* label_text(GtkWidget* status, gint index) {
    GtkWidget* c = gtk_widget_get_first_child(status);
    for (gint i = 0; i < index; i++) c = gtk_widget_get_next_sibling(c);
    return gtk_label_get_text(GTK_LABEL(c));
}

static void test_show(void) {
    if (no_display()) return;
    World w;
    world_init(&w, TRUE);
    Tab c, md, txt;
    tab_init(&w, &c, "/p/main.c", "main.c", C_TEXT);
    tab_init(&w, &md, "/p/notes.md", "notes.md", MD_TEXT);
    tab_init(&w, &txt, "/p/plain.txt", "plain.txt", "words\n");
    spin(50);
    /* New tabs follow the preference, by file type */
    g_assert_true(editor_tagbar_available(&c.tab));
    g_assert_true(editor_tagbar_shown(&c.tab));
    g_assert_true(editor_tagbar_available(&md.tab));
    g_assert_true(editor_tagbar_shown(&md.tab));
    g_assert_false(editor_tagbar_available(&txt.tab));
    g_assert_false(editor_tagbar_shown(&txt.tab));
    g_assert_null(editor_tagbar_list(&txt.tab));
    g_assert_false(editor_tagbar_available(NULL));
    g_assert_false(editor_tagbar_shown(NULL));
    g_assert_null(editor_tagbar_list(NULL));
    wait_rows(&c, 7);
    wait_rows(&md, 2);
    check_calls("[symbols main.c]");
    /* Toggle: a message for a text file */
    editor_tagbar_toggle(w.app, &txt.tab, message);
    check_calls("[message plain.txt: No tagbar for this file type (code and Markdown files)]");
    editor_tagbar_toggle(w.app, &txt.tab, NULL);
    editor_tagbar_toggle(NULL, &c.tab, message);
    editor_tagbar_toggle(w.app, NULL, message);
    check_calls("");
    g_assert_true(editor_tagbar_shown(&c.tab));
    /* Hidden, the focus in the view; shown, the focus in the list */
    editor_tagbar_toggle(w.app, &c.tab, message);
    g_assert_false(editor_tagbar_shown(&c.tab));
    g_assert_true(focus_of(&w) == c.tab.view);
    editor_tagbar_toggle(w.app, &c.tab, message);
    g_assert_true(editor_tagbar_shown(&c.tab));
    spin(30);
    g_assert_true(focus_in(&w, editor_tagbar_list(&c.tab)));
    check_calls("[layout][layout]");
    g_assert_true(w.app->settings.tagbar); /* this tab only */
    /* The preference: every tab, here and in another workspace */
    w.app->num_workspaces = 2;
    w.app->current_ws = 0;
    w.app->editors = g_list_remove(w.app->editors, &md.tab);
    w.app->workspaces[1].editors = g_list_append(NULL, &md.tab);
    editor_tagbar_set_shown(w.app, FALSE);
    g_assert_false(w.app->settings.tagbar);
    g_assert_false(editor_tagbar_shown(&c.tab));
    g_assert_false(editor_tagbar_shown(&md.tab));
    editor_tagbar_set_shown(NULL, TRUE);
    /* A tab opened next: hidden */
    Tab c2;
    tab_init(&w, &c2, "/p/two.c", "two.c", C_TEXT);
    g_assert_false(editor_tagbar_shown(&c2.tab));
    editor_tagbar_set_shown(w.app, TRUE);
    g_assert_true(editor_tagbar_shown(&md.tab));
    g_assert_true(editor_tagbar_shown(&c2.tab));
    g_assert_false(editor_tagbar_shown(&txt.tab));
    /* The width: the handles moved */
    spin(100);
    gint before = gtk_paned_get_position(GTK_PANED(c.paned));
    editor_tagbar_set_width(w.app, 300);
    spin(100);
    g_assert_cmpint(w.app->editor_tagbar_width, ==, 300);
    g_assert_cmpint(gtk_paned_get_position(GTK_PANED(c.paned)), ==, before - 100);
    g_assert_cmpint(gtk_paned_get_position(GTK_PANED(md.paned)), ==, before - 100);
    editor_tagbar_set_width(NULL, 10);
    check_calls("[symbols two.c]");
    tab_clear(&c);
    tab_clear(&md);
    tab_clear(&txt);
    tab_clear(&c2);
    world_clear(&w);
}

static void test_follow(void) {
    if (no_display()) return;
    World w;
    world_init(&w, TRUE);
    Tab c, txt;
    tab_init(&w, &c, "/p/main.c", "main.c", C_TEXT);
    tab_init(&w, &txt, "/p/plain.txt", "plain.txt", "words\n");
    wait_rows(&c, 7);
    check_calls("[symbols main.c]");
    /* An edit: read again after a pause (that starts again at each edit) */
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(c.tab.buffer, &end);
    gtk_text_buffer_insert(c.tab.buffer, &end, "\nint epsilon(void) { return 0; }\n", -1);
    spin(300);
    gtk_text_buffer_get_end_iter(c.tab.buffer, &end);
    gtk_text_buffer_insert(c.tab.buffer, &end, "\n", -1);
    spin(400);
    check_calls("");
    wait_rows(&c, 8);
    check_calls("[symbols main.c]");
    /* The cursor followed */
    gtk_widget_grab_focus(c.tab.view);
    place_line(&c, 8);
    spin(150);
    g_assert_cmpuint(selected(&c), ==, 4);
    place_line(&c, 0);
    spin(150);
    g_assert_cmpuint(selected(&c), ==, 3);
    /* Another mark: not followed (the cursor moved while the list had the
     * focus, then the view focused) */
    gtk_widget_grab_focus(editor_tagbar_list(&c.tab));
    place_line(&c, 8);
    spin(150);
    gtk_widget_grab_focus(c.tab.view);
    spin(30);
    g_assert_cmpuint(selected(&c), ==, 3);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(c.tab.buffer, &it, 8);
    gtk_text_buffer_create_mark(c.tab.buffer, "other", &it, TRUE);
    spin(150);
    g_assert_cmpuint(selected(&c), ==, 3);
    /* A passive view: its own cursor */
    c.tab.view_passive = TRUE;
    c.tab.view_insert = gtk_text_buffer_get_mark(c.tab.buffer, "other");
    place_line(&c, 1);
    spin(150);
    g_assert_cmpuint(selected(&c), ==, 4);
    c.tab.view_passive = FALSE;
    c.tab.view_insert = NULL;
    /* Not while the list has the focus */
    gtk_widget_grab_focus(editor_tagbar_list(&c.tab));
    place_line(&c, 0);
    spin(150);
    g_assert_cmpuint(selected(&c), ==, 4);
    /* Hidden: the cursor not followed */
    gtk_widget_grab_focus(c.tab.view);
    place_line(&c, 0);
    spin(150);
    g_assert_cmpuint(selected(&c), ==, 3);
    editor_tagbar_toggle(w.app, &c.tab, NULL);
    place_line(&c, 8);
    spin(150);
    editor_tagbar_toggle(w.app, &c.tab, NULL);
    g_assert_cmpuint(selected(&c), ==, 3);
    check_calls("[layout][layout]");
    /* Hidden: no reading; an edit read when shown again */
    editor_tagbar_toggle(w.app, &c.tab, NULL);
    gtk_text_buffer_get_end_iter(c.tab.buffer, &end);
    gtk_text_buffer_insert(c.tab.buffer, &end, "int zeta(void) { return 0; }\n", -1);
    spin(700);
    check_calls("[layout]");
    editor_tagbar_toggle(w.app, &c.tab, NULL);
    check_calls("[symbols main.c][layout]");
    /* Shown again without an edit: not read again */
    editor_tagbar_toggle(w.app, &c.tab, NULL);
    editor_tagbar_toggle(w.app, &c.tab, NULL);
    check_calls("[layout][layout]");
    /* A text file renamed to a C file: shown at its next edit */
    g_free(txt.tab.path);
    txt.tab.path = path_of("/p/plain.c");
    g_free(txt.tab.name);
    txt.tab.name = g_strdup("plain.c");
    g_assert_false(editor_tagbar_shown(&txt.tab));
    gtk_text_buffer_set_text(txt.tab.buffer, "int one(void) { return 1; }\n", -1);
    g_assert_true(editor_tagbar_shown(&txt.tab));
    wait_rows(&txt, 2);
    spin(700);
    check_calls("[symbols plain.c][symbols plain.c]"); /* set_text: a deletion (shown), an insertion (later) */
    /* Release: nothing followed any more */
    gpointer tb = txt.tab.tagbar;
    editor_tagbar_release(&txt.tab);
    g_assert_null(txt.tab.tagbar);
    g_assert_cmpuint(g_signal_handler_find(txt.tab.buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, tb), ==, 0);
    /* The list left in the pane takes no key */
    GtkWidget* left = find(txt.paned, GTK_TYPE_LIST_VIEW);
    g_assert_nonnull(left);
    g_assert_false(key(left, GDK_KEY_Down));
    g_assert_false(key(left, GDK_KEY_Escape));
    editor_tagbar_toggle(w.app, &txt.tab, message);
    editor_tagbar_set_vim(&txt.tab, txt.statusline, txt.commandline);
    g_assert_false(editor_tagbar_shown(&txt.tab));
    g_assert_false(editor_tagbar_available(&txt.tab));
    editor_tagbar_release(&txt.tab);
    check_calls("");
    tab_clear(&c);
    tab_clear(&txt);
    world_clear(&w);
}

static void test_activate(void) {
    if (no_display()) return;
    World w;
    world_init(&w, TRUE);
    Tab c, md;
    tab_init(&w, &c, "/p/main.c", "main.c", C_TEXT);
    /* A long scratch text: its heading far down, the view scrolled to it */
    GString* long_md = g_string_new("# Title\n");
    for (gint i = 0; i < 200; i++) g_string_append(long_md, "line\n");
    g_string_append(long_md, "## Sub part\n\nmore\n");
    tab_init(&w, &md, NULL, "scratch.md", long_md->str);
    g_string_free(long_md, TRUE);
    wait_rows(&c, 7);
    wait_rows(&md, 2);
    check_calls("[symbols main.c]");
    /* Markdown: headings, no sort button */
    g_assert_true(gtk_widget_get_visible(find(c.paned, GTK_TYPE_BUTTON)));
    g_assert_false(gtk_widget_get_visible(find(md.paned, GTK_TYPE_BUTTON)));
    /* A file: the jump (the real editor_open_at(): the tab of the file
     * focused, its cursor on the symbol) */
    g_signal_emit_by_name(editor_tagbar_list(&c.tab), "activate", 4);
    spin(30);
    check_calls("");
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(c.tab.buffer, &it, gtk_text_buffer_get_insert(c.tab.buffer));
    g_assert_cmpint(gtk_text_iter_get_line(&it), ==, 8);
    g_assert_cmpint(gtk_text_iter_get_line_index(&it), ==, 5);
    g_assert_true(w.app->last_focused_editor == &c.tab);
    g_assert_true(focus_of(&w) == c.tab.view);
    /* No file: the cursor placed and centred (the real
     * editor_center_cursor(): the view scrolled down to it) */
    GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(md.tab.view));
    gtk_adjustment_set_value(vadj, 0);
    spin(30);
    g_assert_cmpfloat(gtk_adjustment_get_value(vadj), ==, 0);
    g_signal_emit_by_name(editor_tagbar_list(&md.tab), "activate", 1);
    spin(60);
    check_calls("");
    gtk_text_buffer_get_iter_at_mark(md.tab.buffer, &it, gtk_text_buffer_get_insert(md.tab.buffer));
    g_assert_cmpint(gtk_text_iter_get_line(&it), ==, 201);
    for (gint i = 0; i < 100 && gtk_adjustment_get_value(vadj) == 0; i++) spin(20);
    g_assert_cmpfloat(gtk_adjustment_get_value(vadj), >, 0);
    g_assert_true(focus_of(&w) == md.tab.view);
    /* An empty path is no file either: back to the top */
    md.tab.path = g_strdup("");
    g_signal_emit_by_name(editor_tagbar_list(&md.tab), "activate", 0);
    spin(60);
    check_calls("");
    gtk_text_buffer_get_iter_at_mark(md.tab.buffer, &it, gtk_text_buffer_get_insert(md.tab.buffer));
    g_assert_cmpint(gtk_text_iter_get_line(&it), ==, 0);
    for (gint i = 0; i < 100 && gtk_adjustment_get_value(vadj) > 0; i++) spin(20);
    g_assert_cmpfloat(gtk_adjustment_get_value(vadj), ==, 0);
    /* Escape: back to the view; q: closed */
    gtk_widget_grab_focus(editor_tagbar_list(&c.tab));
    g_assert_true(key(focus_of(&w), GDK_KEY_Escape));
    g_assert_true(focus_of(&w) == c.tab.view);
    g_assert_true(editor_tagbar_shown(&c.tab));
    gtk_widget_grab_focus(editor_tagbar_list(&c.tab));
    g_assert_true(key(focus_of(&w), GDK_KEY_q));
    g_assert_false(editor_tagbar_shown(&c.tab));
    g_assert_true(focus_of(&w) == c.tab.view);
    check_calls("[layout]");
    /* The close button */
    GtkWidget* button = gtk_widget_get_last_child(gtk_widget_get_parent(find(md.paned, GTK_TYPE_BUTTON)));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button), ==, "Hide Tagbar (q)");
    g_assert_nonnull(button);
    g_signal_emit_by_name(button, "clicked");
    g_assert_false(editor_tagbar_shown(&md.tab));
    check_calls("[layout]");
    tab_clear(&c);
    tab_clear(&md);
    world_clear(&w);
}

static void test_vim(void) {
    if (no_display()) return;
    World w;
    world_init(&w, TRUE);
    Tab c;
    tab_init(&w, &c, "/p/main.c", "main.c", C_TEXT);
    wait_rows(&c, 7);
    GtkWidget* status = status_of(&c);
    g_assert_nonnull(status);
    g_assert_false(gtk_widget_get_visible(status));
    /* Hidden: not filled */
    g_assert_cmpstr(label_text(status, 1), ==, "");
    g_assert_cmpstr(label_text(status, 2), ==, "");
    editor_tagbar_set_vim(&c.tab, c.statusline, c.commandline);
    g_assert_true(gtk_widget_get_visible(status));
    g_assert_cmpstr(label_text(status, 0), ==, "Tagbar");
    g_assert_cmpstr(label_text(status, 1), ==, "Name");
    g_assert_cmpstr(label_text(status, 2), ==, "main.c");
    /* The sort button: "Order" (file order), "Name" again */
    GtkWidget* sort = find(c.paned, GTK_TYPE_BUTTON);
    g_signal_emit_by_name(sort, "clicked");
    g_assert_cmpstr(label_text(status, 1), ==, "Order");
    g_signal_emit_by_name(sort, "clicked");
    g_assert_cmpstr(label_text(status, 1), ==, "Name");
    /* By the focus: the tagbar's status line or the view's greyed */
    gtk_widget_grab_focus(c.tab.view);
    spin(30);
    g_assert_true(gtk_widget_has_css_class(status, "vim-statusline-inactive"));
    g_assert_false(gtk_widget_has_css_class(c.statusline, "vim-statusline-inactive"));
    gtk_widget_grab_focus(editor_tagbar_list(&c.tab));
    spin(30);
    g_assert_false(gtk_widget_has_css_class(status, "vim-statusline-inactive"));
    g_assert_true(gtk_widget_has_css_class(c.statusline, "vim-statusline-inactive"));
    /* The search bar in the command line area, in place of the command line */
    GtkWidget* bar = gtk_widget_get_last_child(c.host);
    g_assert_true(bar != c.commandline);
    gtk_widget_set_visible(bar, TRUE);
    g_assert_false(gtk_widget_get_visible(c.commandline));
    gtk_widget_set_visible(bar, FALSE);
    g_assert_true(gtk_widget_get_visible(c.commandline));
    gtk_widget_set_visible(bar, TRUE);
    /* The file renamed: shown at the next outline */
    g_free(c.tab.name);
    c.tab.name = g_strdup("renamed.c");
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(c.tab.buffer, &end);
    gtk_text_buffer_insert(c.tab.buffer, &end, "int eta(void) { return 0; }\n", -1);
    spin(700);
    g_assert_cmpstr(label_text(status, 2), ==, "renamed.c");
    /* Out of Vim: the command line back, the view's status line as it was */
    editor_tagbar_set_vim(&c.tab, NULL, NULL);
    g_assert_false(gtk_widget_get_visible(status));
    g_assert_true(gtk_widget_get_visible(c.commandline));
    g_assert_false(gtk_widget_has_css_class(c.statusline, "vim-statusline-inactive"));
    g_assert_true(gtk_widget_get_last_child(c.host) == c.commandline);
    editor_tagbar_set_vim(NULL, NULL, NULL);
    /* Release takes Vim mode away too */
    editor_tagbar_set_vim(&c.tab, c.statusline, c.commandline);
    gtk_widget_set_visible(gtk_widget_get_last_child(c.host), TRUE);
    gtk_widget_grab_focus(editor_tagbar_list(&c.tab));
    spin(30);
    editor_tagbar_release(&c.tab);
    g_assert_true(gtk_widget_get_visible(c.commandline));
    g_assert_false(gtk_widget_has_css_class(c.statusline, "vim-statusline-inactive"));
    tab_clear(&c);
    world_clear(&w);
}

static void test_states(void) {
    if (no_display()) return;
    World w;
    world_init(&w, FALSE);
    Tab a, b, d;
    tab_init(&w, &a, "/p/a.c", "a.c", C_TEXT);
    tab_init(&w, &b, "/p/b.md", "b.md", MD_TEXT);
    tab_init(&w, &d, "/p/d.c", "d.c", C_TEXT);
    w.app->num_workspaces = 2;
    w.app->current_ws = 0;
    w.app->editors = g_list_remove(w.app->editors, &d.tab);
    w.app->workspaces[1].editors = g_list_append(NULL, &d.tab);
    EditorTagbarStates* s0 = editor_tagbar_states_take(w.app);
    g_assert_true(editor_tagbar_states_same(s0, s0));
    g_assert_false(editor_tagbar_states_same(s0, NULL));
    g_assert_false(editor_tagbar_states_same(NULL, s0));
    g_assert_true(editor_tagbar_states_same(NULL, NULL));
    /* Only the preference differs */
    w.app->settings.tagbar = !w.app->settings.tagbar;
    EditorTagbarStates* pref = editor_tagbar_states_take(w.app);
    g_assert_false(editor_tagbar_states_same(s0, pref));
    editor_tagbar_states_free(pref);
    w.app->settings.tagbar = !w.app->settings.tagbar;
    editor_tagbar_toggle(w.app, &b.tab, NULL);
    editor_tagbar_toggle(w.app, &d.tab, NULL);
    EditorTagbarStates* s1 = editor_tagbar_states_take(w.app);
    g_assert_false(editor_tagbar_states_same(s0, s1));
    /* Back: the tabs and the preference */
    editor_tagbar_set_shown(w.app, TRUE);
    EditorTagbarStates* s2 = editor_tagbar_states_take(w.app);
    g_assert_false(editor_tagbar_states_same(s1, s2)); /* the preference */
    editor_tagbar_states_restore(w.app, s0);
    g_assert_false(w.app->settings.tagbar);
    g_assert_false(editor_tagbar_shown(&a.tab));
    g_assert_false(editor_tagbar_shown(&b.tab));
    g_assert_false(editor_tagbar_shown(&d.tab));
    EditorTagbarStates* s3 = editor_tagbar_states_take(w.app);
    g_assert_true(editor_tagbar_states_same(s0, s3));
    editor_tagbar_states_restore(w.app, s1);
    g_assert_true(editor_tagbar_shown(&b.tab));
    g_assert_true(editor_tagbar_shown(&d.tab));
    g_assert_false(editor_tagbar_shown(&a.tab));
    /* A tab released or closed meanwhile: skipped */
    editor_tagbar_release(&a.tab);
    editor_tagbar_states_restore(w.app, s2);
    g_assert_false(editor_tagbar_shown(&a.tab));
    gpointer gone = b.tab.tagbar;
    gtk_box_remove(GTK_BOX(w.box), b.paned);
    g_signal_handlers_disconnect_matched(b.tab.buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, gone);
    b.tab.tagbar = NULL; /* the tab closed */
    w.app->editors = g_list_remove(w.app->editors, &b.tab);
    editor_tagbar_states_restore(w.app, s0);
    g_assert_true(editor_tagbar_states_same(s1, s0) == FALSE);
    editor_tagbar_states_restore(NULL, s0);
    editor_tagbar_states_restore(w.app, NULL);
    /* Only the panes still alive in both count */
    EditorTagbarStates* s4 = editor_tagbar_states_take(w.app);
    g_assert_false(editor_tagbar_shown(&d.tab));
    g_assert_true(editor_tagbar_states_same(s3, s4));
    editor_tagbar_states_free(s0);
    editor_tagbar_states_free(s1);
    editor_tagbar_states_free(s2);
    editor_tagbar_states_free(s3);
    editor_tagbar_states_free(s4);
    editor_tagbar_states_free(NULL);
    tab_clear(&a);
    tab_clear(&b);
    tab_clear(&d);
    world_clear(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    fake_lsp_init("clangd", "c");
    project = g_dir_make_tmp("tagbar-test-XXXXXX", NULL);
    calls = g_string_new(NULL);
    g_test_add_func("/editor_tagbar/show", test_show);
    g_test_add_func("/editor_tagbar/follow", test_follow);
    g_test_add_func("/editor_tagbar/activate", test_activate);
    g_test_add_func("/editor_tagbar/vim", test_vim);
    g_test_add_func("/editor_tagbar/states", test_states);
    gint rc = g_test_run();
    fake_lsp_cleanup();
    g_rmdir(project);
    return rc;
}

/* Differential test of code_refs: the C of HEAD (c_ prefix) and the Rust
 * port, side by side on the same random sequences.
 *
 * A project on disk (a .git folder, C files and a header with the same
 * names in them, one file outside), two of its files open in tabs (one
 * modified, its text not saved), a window with the preview notebook (a Git
 * page or not, other pages) and the viewer box. Fakes (wrapped, still C):
 * code_intel_references() (no server, or kept and answered at a later
 * step: no answer, locations in open and closed files, out of their
 * lines), code_intel_server_label(), editor_open_at() (a tab or none),
 * editor_find_tab(), editor_remove_page(), editor_page_set_movable(),
 * editor_page_set_layout_key(), editor_page_show_context_menu(),
 * code_nav_remember(), remote_path_display_name(). The Git page is the
 * real Git tab's (Rust: git_tab_page() is not wrapped). The index lookup
 * (a worker) is real. Steps: find at the cursor (on a word or
 * not, a text tab), the server's answer, implementations shown, a search
 * shown (results with lengths, notes, an area that describes and opens
 * its files) or set in a page set aside, searching, the Search page
 * detached and attached, the workspaces hidden / shown / removed, open /
 * close each page, close the shown one, rows activated (headers too), the
 * back keys of the three styles (and keys that are not) in the list, the
 * tab labels clicked. Long lines (the occurrence shown with what is around
 * it), a tab changed but not marked modified or shorter than its file, a
 * file out of the project whose path starts with the project folder's.
 * Compared after each step:
 * the notebook's pages, both pages (widget dumps), the focus, the calls of
 * the fakes and the messages (each side has its own project folder and
 * outside file: recorded as <root> and <out>, their names as <root-name>
 * and <out-name>).
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_references -Wl,--wrap=code_intel_server_label
 *   -Wl,--wrap=editor_open_at -Wl,--wrap=editor_find_tab -Wl,--wrap=editor_remove_page
 *   -Wl,--wrap=editor_page_set_movable -Wl,--wrap=editor_page_set_layout_key
 *   -Wl,--wrap=editor_page_show_context_menu
 *   -Wl,--wrap=code_nav_remember -Wl,--wrap=remote_path_display_name"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_refs.h"
#include "code/code_index.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "editor/editor.h"
#include "git/git_tab.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <string.h>
#include <unistd.h>

gboolean c_code_refs_find(AppData* app, EditorTab* tab, CodeNavMessageFunc message);
void c_code_refs_show_implementations(AppData* app, EditorTab* tab, CodeNavMessageFunc message, const gchar* name,
                                      GPtrArray* locations);
GtkWidget* c_code_refs_page(AppData* app);
GtkWidget* c_code_refs_search_page(AppData* app);
void c_code_refs_show_searching(AppData* app, const gchar* query, const gchar* root);
void c_code_refs_show_search(AppData* app, const gchar* query, GPtrArray* refs, const gchar* root, const gchar* how,
                             const gchar* note, const SearchArea* area);
void c_code_refs_set_search(GtkWidget* page, const gchar* query, GPtrArray* refs, const gchar* root, const gchar* how,
                            const gchar* note, const SearchArea* area);
GtkWidget* c_code_refs_detach_search(AppData* app);
void c_code_refs_attach_search(AppData* app, GtkWidget* page);
void c_code_refs_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_code_refs_workspace_shown(AppData* app, VirtualLayout* ws);
void c_code_refs_workspace_removed(AppData* app, VirtualLayout* ws);
GtkWidget* c_code_refs_open(AppData* app, gboolean search);
void c_code_refs_close(AppData* app, gboolean search);
gboolean c_code_refs_close_shown(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gchar* root;      /* the project folder of this side */
static gchar* outside;   /* a file out of it */
static gboolean server_on;
static const gchar* server_label;
static CodeIntelLocationsFunc refs_func;
static gpointer refs_data;
static EditorTab* refs_tab;
static gboolean open_gives_tab;
static EditorPageCloseFunc menu_close;
static gpointer menu_data;
static GtkWidget* menu_child;
static AppData* the_app;

gboolean __wrap_code_intel_references(AppData* app, EditorTab* tab, gint line, gint index,
                                      CodeIntelLocationsFunc func, gpointer data);
gboolean __wrap_code_intel_references(AppData* app, EditorTab* tab, gint line, gint index,
                                      CodeIntelLocationsFunc func, gpointer data) {
    (void)app;
    g_string_append_printf(events, "[references %d:%d %d]", line, index, server_on);
    if (!server_on) return FALSE;
    /* An older request is not answered any more (its data leaks, as when code_intel drops it) */
    refs_func = func;
    refs_data = data;
    refs_tab = tab;
    return TRUE;
}

gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab);
gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return g_strdup(server_label);
}

EditorTab* __wrap_editor_find_tab(AppData* app, const gchar* path);
EditorTab* __wrap_editor_find_tab(AppData* app, const gchar* path) {
    gchar* want = g_canonicalize_filename(path, NULL);
    EditorTab* found = NULL;
    for (GList* l = app->editors; l != NULL && found == NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t->path != NULL && g_strcmp0(t->path, want) == 0) found = t;
    }
    g_free(want);
    return found;
}

/* Text with the project folder as <root> */
static void append_rooted(GString* s, const gchar* text) {
    gchar** parts = g_strsplit(text != NULL ? text : "(null)", root, -1);
    gchar* joined = g_strjoinv("<root>", parts);
    g_string_append(s, joined);
    g_free(joined);
    g_strfreev(parts);
}

/* text with every name of a side's own: the outside file as <out>, the
 * project folder as <root>, their base names as <out-name>, <root-name> */
static gchar* sided(const gchar* text) {
    gchar* out_name = g_path_get_basename(outside);
    gchar* root_name = g_path_get_basename(root);
    const gchar* from[] = {outside, root, out_name, root_name};
    const gchar* to[] = {"<out>", "<root>", "<out-name>", "<root-name>"};
    gchar* t = g_strdup(text);
    for (guint k = 0; k < G_N_ELEMENTS(from); k++) {
        gchar** parts = g_strsplit(t, from[k], -1);
        g_free(t);
        t = g_strjoinv(to[k], parts);
        g_strfreev(parts);
    }
    g_free(out_name);
    g_free(root_name);
    return t;
}

EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index);
EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index) {
    g_string_append(events, "[open ");
    append_rooted(events, path);
    g_string_append_printf(events, " %d:%d]", line, index);
    return open_gives_tab && app->editors != NULL ? app->editors->data : NULL;
}

void __wrap_editor_remove_page(AppData* app, GtkWidget* page);
void __wrap_editor_remove_page(AppData* app, GtkWidget* page) {
    (void)app;
    (void)page;
    g_string_append(events, "[editor remove]");
}

void __wrap_editor_page_set_movable(GtkWidget* page);
void __wrap_editor_page_set_movable(GtkWidget* page) {
    (void)page;
    g_string_append(events, "[movable]");
}

void __wrap_editor_page_set_layout_key(GtkWidget* page, const gchar* key);
void __wrap_editor_page_set_layout_key(GtkWidget* page, const gchar* key) {
    (void)page;
    g_string_append_printf(events, "[layout key %s]", key);
}

void __wrap_editor_page_show_context_menu(AppData* app, GtkWidget* child, GtkWidget* target, EditorPageCloseFunc close,
                                          gpointer data);
void __wrap_editor_page_show_context_menu(AppData* app, GtkWidget* child, GtkWidget* target, EditorPageCloseFunc close,
                                          gpointer data) {
    (void)app;
    (void)target;
    g_string_append(events, "[menu]");
    menu_close = close;
    menu_data = data;
    menu_child = child;
}

void __wrap_code_nav_remember(AppData* app, const gchar* path, gint line, gint index);
void __wrap_code_nav_remember(AppData* app, const gchar* path, gint line, gint index) {
    (void)app;
    g_string_append(events, "[remember ");
    append_rooted(events, path);
    g_string_append_printf(events, " %d:%d]", line, index);
}

gchar* __wrap_remote_path_display_name(AppData* app, const gchar* path);
gchar* __wrap_remote_path_display_name(AppData* app, const gchar* path) {
    (void)app;
    return path != NULL ? g_path_get_basename(path) : g_strdup("(none)");
}

static void on_message(EditorTab* tab, const gchar* message) {
    g_string_append_printf(events, "[message %s: ", tab != NULL ? tab->name : "(null)");
    append_rooted(events, message);
    g_string_append_c(events, ']');
}

/* The area of a notes folder: .note files shown by title, opened its way */
static gboolean area_describe(AppData* app, const gchar* path, gchar** title, gchar** detail, gchar** icon_name) {
    (void)app;
    if (!g_str_has_suffix(path, ".h")) return FALSE;
    *title = g_strdup("Header <b>");
    *detail = g_str_has_suffix(path, "c.h") ? g_strdup("in sub") : NULL;
    *icon_name = g_strdup("x.h");
    return TRUE;
}

static gboolean area_open(AppData* app, const gchar* path, gint line, gint column) {
    (void)app;
    g_string_append(events, "[area open ");
    append_rooted(events, path);
    g_string_append_printf(events, " %d:%d]", line, column);
    return g_str_has_suffix(path, ".h");
}

static const SearchArea AREA = {NULL, NULL, area_describe, area_open};

typedef struct {
    AppData* app;
    EditorTab* tabs[2];
    GtkWidget* entry;
} World;

static gchar* state_of(gpointer data) {
    World* w = data;
    AppData* app = w->app;
    GString* s = g_string_new(NULL);
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_string_append_printf(s, "pages %d current %d:", gtk_notebook_get_n_pages(nb), gtk_notebook_get_current_page(nb));
    for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
        GtkWidget* p = gtk_notebook_get_nth_page(nb, i);
        g_string_append_printf(s, " %s", p == app->refs_page ? "REFS" : p == app->search_page ? "SEARCH" : gtk_widget_get_name(p));
        if (p == app->refs_page || p == app->search_page) {
            g_string_append_printf(s, "(r%d d%d)", gtk_notebook_get_tab_reorderable(nb, p), gtk_notebook_get_tab_detachable(nb, p));
        }
    }
    g_string_append_printf(s, "\nrefs %d search %d viewer %d", app->refs_page != NULL, app->search_page != NULL,
                           gtk_widget_get_visible(app->viewer_box));
    for (gint i = 0; i < app->num_workspaces; i++) g_string_append_printf(s, " ws%d %d", i, app->workspaces[i].refs_page != NULL);
    GtkWidget* focus = gtk_window_get_focus(app->window);
    g_string_append_printf(s, " focus %s pending %d\n", focus == NULL ? "none" : G_OBJECT_TYPE_NAME(focus), refs_func != NULL);
    GtkWidget* pages[] = {app->refs_page, app->search_page};
    for (guint k = 0; k < 2; k++) {
        if (pages[k] == NULL) continue;
        gchar* dump = widget_dump(pages[k]);
        append_rooted(s, dump);
        g_free(dump);
    }
    return g_string_free(s, FALSE);
}

static const gchar* const NAMES[] = {"count", "total", "count", "helper", "nothing"};
static const gchar* const LABELS[] = {NULL, "clangd", "pyright <x>"};
static const gchar* const HOWS[] = {"any case", "whole words, regex", ""};
static const gchar* const NOTES[] = {NULL, NULL, "stopped at 1000 results", "skipped <binary> files"};
static const gchar* const QUERIES[] = {"count", "a<b>", "", "é"};

static void write_project(void) {
    gchar* sub = g_build_filename(root, "sub", NULL);
    gchar* git = g_build_filename(root, ".git", NULL);
    g_mkdir_with_parents(sub, 0700);
    g_mkdir_with_parents(git, 0700);
    struct {
        const gchar* name;
        const gchar* text;
    } files[] = {
        {"a.c", "int count = 0;\nint total(void) {\n\treturn count + helper(count);\n}\n"},
        {"b.c", "#include \"sub/c.h\"\nvoid helper(int count) {\n    total();\r\n}\n"
                "/* a long line: the occurrence shown with what is around it */ int xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx = count;\n"},
        {"sub/c.h", "extern int count;\nint total(void);\n"},
        {"notes.txt", "count is not code\n"},
    };
    for (guint i = 0; i < G_N_ELEMENTS(files); i++) {
        gchar* p = g_build_filename(root, files[i].name, NULL);
        g_file_set_contents(p, files[i].text, -1, NULL);
        g_free(p);
    }
    g_file_set_contents(outside, "int count;\n", -1, NULL);
    g_free(sub);
    g_free(git);
}

/* Locations of a server: in the files, some out of their lines */
static GPtrArray* some_locations(void) {
    GPtrArray* locs = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_location_free);
    static const gchar* const FILES[] = {"a.c", "b.c", "sub/c.h", "sub/../a.c", "missing.c"};
    gint n = gtk_side_pick(6);
    for (gint i = 0; i < n; i++) {
        LspLocation* l = g_new0(LspLocation, 1);
        l->path = gtk_side_pick(8) == 0 ? g_strdup(outside) : g_build_filename(root, GTK_SIDE_SOME(FILES), NULL);
        l->line = gtk_side_pick(5);
        l->column = gtk_side_pick(12);
        g_ptr_array_add(locs, l);
    }
    return locs;
}

static GPtrArray* some_results(void) {
    GPtrArray* refs = g_ptr_array_new_with_free_func((GDestroyNotify)code_reference_free);
    static const gchar* const FILES[] = {"a.c", "b.c", "sub/c.h"};
    static const gchar* const TEXTS[] = {"int count = 0;", "x <b> & y", "", "café count",
                                         "/* long */ yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy"
                                         "yyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyyy = count + éé;"};
    gint n = gtk_side_pick(7);
    gint f = 0;
    for (gint i = 0; i < n; i++) {
        if (gtk_side_pick(3) == 0) f = (f + 1) % 3;
        CodeReference* r = g_new0(CodeReference, 1);
        r->path = gtk_side_pick(10) == 0 ? g_strdup(outside) : g_build_filename(root, FILES[f], NULL);
        r->line = gtk_side_pick(4);
        r->column = gtk_side_pick(6);
        r->length = gtk_side_pick(3) == 0 ? 0 : gtk_side_pick(5);
        r->text = g_strdup(GTK_SIDE_SOME(TEXTS));
        if (strlen(r->text) > 100) r->column = 118 + gtk_side_pick(10); /* around the first 120 bytes */
        g_ptr_array_add(refs, r);
    }
    return refs;
}

static GtkWidget* named_page(const gchar* name) {
    GtkWidget* p = gtk_label_new(name);
    gtk_widget_set_name(p, name);
    return p;
}

static void place_cursor(EditorTab* tab, GString* s) {
    GtkTextIter it;
    gint n = gtk_text_buffer_get_char_count(tab->buffer);
    gtk_text_buffer_get_iter_at_offset(tab->buffer, &it, gtk_side_pick(n + 1));
    if (gtk_side_pick(3) != 0) { /* on a word, mostly */
        while (!gtk_text_iter_is_end(&it) && !g_unichar_isalnum(gtk_text_iter_get_char(&it))) gtk_text_iter_forward_char(&it);
    }
    gtk_text_buffer_place_cursor(tab->buffer, &it);
    g_string_append_printf(s, "cursor %d; ", gtk_text_iter_get_offset(&it));
}

/* The index worker: until it answers (the state changes) or a while */
static void wait_lookup(World* w) {
    gchar* before = state_of(w);
    for (gint i = 0; i < 60; i++) {
        gtk_side_wait(GTK_WIDGET(w->app->window), 25);
        gchar* now = state_of(w);
        gboolean same = g_strcmp0(before, now) == 0;
        g_free(now);
        if (!same) break;
    }
    g_free(before);
}

/* The real Git tab (Rust: never wrapped), its page named "git": built in
 * the Bookmarks view so that it reads no repository, then shown */
static void real_git_page(AppData* app) {
    gint view = app->sidebar_view;
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    git_tab_init(app);
    app->sidebar_view = view;
    GtkWidget* p = git_tab_page(app);
    gtk_widget_set_name(p, "git");
    gtk_widget_set_visible(p, TRUE);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    root = g_strdup_printf("%s/lookin-refs-%d-%d", g_get_tmp_dir(), gtk_side_me, (gint)getpid());
    outside = g_strdup_printf("%s-out.c", root); /* root's prefix, out of it */
    write_project();
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = the_app = g_new0(AppData, 1);
        for (gint k = 0; k < 2; k++) {
            EditorTab* tab = w.tabs[k] = g_new0(EditorTab, 1);
            const gchar* name = k == 0 ? (gtk_side_pick(6) == 0 ? "notes.txt" : "a.c") : "b.c";
            tab->name = g_strdup(name);
            tab->path = g_build_filename(root, name, NULL);
            tab->buffer = gtk_text_buffer_new(NULL);
            gchar* text = NULL;
            g_file_get_contents(tab->path, &text, NULL, NULL);
            gtk_text_buffer_set_text(tab->buffer, text != NULL ? text : "", -1);
            g_free(text);
            gint edit = gtk_side_pick(6);
            if (edit <= 2) { /* changed: kept modified, or the flag cleared (another text than the file's) */
                GtkTextIter e;
                gtk_text_buffer_get_end_iter(tab->buffer, &e);
                gtk_text_buffer_insert(tab->buffer, &e, "int count2 = count;\n", -1);
                if (edit == 2) gtk_text_buffer_set_modified(tab->buffer, FALSE);
            } else if (edit == 3) { /* shorter than its file: lines past its end read from the file */
                gtk_text_buffer_set_text(tab->buffer, "int count = 0;", -1);
                gtk_text_buffer_set_modified(tab->buffer, FALSE);
            } else {
                gtk_text_buffer_set_modified(tab->buffer, FALSE);
            }
            tab->view = gtk_text_view_new_with_buffer(tab->buffer);
            app->editors = g_list_append(app->editors, tab);
        }
        app->notebook = gtk_notebook_new();
        gtk_widget_set_vexpand(app->notebook, TRUE);
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("preview"), NULL);
        if (gtk_side_pick(2)) real_git_page(app);
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("last"), NULL);
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        gtk_widget_set_visible(app->viewer_box, gtk_side_pick(3) != 0);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        w.entry = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), w.entry);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_widget_set_size_request(scroll, 200, -1);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), w.tabs[0]->view);
        gtk_box_append(GTK_BOX(box), scroll);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        app->window = GTK_WINDOW(gtk_window_new());
        gtk_window_set_default_size(app->window, 1000, 500);
        gtk_window_set_child(app->window, box);
        gtk_window_present(app->window);
        app->num_workspaces = 1 + gtk_side_pick(3);
        app->current_ws = gtk_side_pick(app->num_workspaces + 1) - (gtk_side_pick(8) == 0 ? 1 : 0);
        static const EditorMode MODES[] = {EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM, EDITOR_MODE_EMACS};
        app->default_editor_mode = MODES[gtk_side_pick(3)]; /* the back key's style */
        server_on = gtk_side_pick(3) != 0;
        server_label = GTK_SIDE_SOME(LABELS);
        open_gives_tab = gtk_side_pick(2);
        refs_func = NULL;
        menu_close = NULL;
        GtkWidget* aside = NULL; /* a Search page set aside */
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(GTK_WIDGET(app->window));
        GString* s = g_string_new(NULL);
        g_string_truncate(events, 0);
        gint steps = 5 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(22);
            if (what >= 20 && (app->refs_page != NULL || app->search_page != NULL)) what = 13; /* the lists often */
            if (refs_func != NULL && gtk_side_pick(2) == 0) what = 2; /* mostly answered */
            switch (what) {
            case 0: case 1: {
                EditorTab* tab = w.tabs[gtk_side_pick(2)];
                place_cursor(tab, s);
                gboolean ok = CALL(code_refs_find)(gtk_side_pick(25) == 0 ? NULL : app, tab,
                                                   gtk_side_pick(4) == 0 ? NULL : on_message);
                g_string_append_printf(s, "find %s: %d", tab->name, ok);
                if (refs_func == NULL) wait_lookup(&w);
                break;
            }
            case 2: {
                if (refs_func == NULL) {
                    g_string_append(s, "nothing to answer");
                    break;
                }
                CodeIntelLocationsFunc f = refs_func;
                refs_func = NULL;
                GPtrArray* locs = gtk_side_pick(4) == 0 ? NULL : some_locations();
                g_string_append_printf(s, "answer %d", locs != NULL ? (gint)locs->len : -1);
                f(app, refs_tab, locs, refs_data);
                if (locs != NULL) g_ptr_array_unref(locs);
                else wait_lookup(&w);
                break;
            }
            case 3: {
                GPtrArray* locs = some_locations();
                const gchar* name = GTK_SIDE_SOME(NAMES);
                g_string_append_printf(s, "implementations %s %u", name, locs->len);
                CALL(code_refs_show_implementations)(app, w.tabs[gtk_side_pick(2)], gtk_side_pick(3) == 0 ? NULL : on_message,
                                                     gtk_side_pick(20) == 0 ? NULL : name, locs);
                g_ptr_array_unref(locs);
                break;
            }
            case 4: case 5: {
                GPtrArray* refs = some_results();
                const gchar* q = GTK_SIDE_SOME(QUERIES);
                const gchar* how = GTK_SIDE_SOME(HOWS);
                const gchar* note = GTK_SIDE_SOME(NOTES);
                const SearchArea* area = gtk_side_pick(3) == 0 ? &AREA : NULL;
                const gchar* r = gtk_side_pick(4) == 0 ? NULL : root;
                if (aside != NULL && gtk_side_pick(3) == 0) {
                    g_string_append_printf(s, "set search aside '%s' %u", q, refs->len);
                    CALL(code_refs_set_search)(aside, q, refs, r, how, note, area);
                } else {
                    g_string_append_printf(s, "search '%s' %u area %d", q, refs->len, area != NULL);
                    CALL(code_refs_show_search)(app, q, refs, r, how, note, area);
                }
                g_ptr_array_unref(refs);
                break;
            }
            case 6:
                g_string_append(s, "searching");
                CALL(code_refs_show_searching)(app, GTK_SIDE_SOME(QUERIES), gtk_side_pick(4) == 0 ? "/" : root);
                break;
            case 7:
                if (aside == NULL) {
                    aside = CALL(code_refs_detach_search)(gtk_side_pick(20) == 0 ? NULL : app);
                    g_string_append_printf(s, "detach search: %d", aside != NULL);
                } else {
                    g_string_append(s, "attach search");
                    CALL(code_refs_attach_search)(app, aside);
                    aside = NULL;
                }
                break;
            case 8: case 9: {
                gint k = gtk_side_pick(app->num_workspaces);
                VirtualLayout* ws = &app->workspaces[k];
                gint op = gtk_side_pick(3);
                if (op == 0) {
                    g_string_append_printf(s, "ws %d hidden", k);
                    CALL(code_refs_workspace_hidden)(app, gtk_side_pick(20) == 0 ? NULL : ws);
                } else if (op == 1) {
                    g_string_append_printf(s, "ws %d shown", k);
                    CALL(code_refs_workspace_shown)(app, ws);
                } else {
                    g_string_append_printf(s, "ws %d removed", k);
                    CALL(code_refs_workspace_removed)(app, ws);
                }
                break;
            }
            case 10: {
                gboolean search = gtk_side_pick(2);
                GtkWidget* p = CALL(code_refs_open)(gtk_side_pick(20) == 0 ? NULL : app, search);
                g_string_append_printf(s, "open %d: %d", search, p != NULL && p == (search ? app->search_page : app->refs_page));
                break;
            }
            case 11: {
                gboolean search = gtk_side_pick(2);
                g_string_append_printf(s, "close %d", search);
                CALL(code_refs_close)(app, search);
                break;
            }
            case 12: {
                gint k = gtk_side_pick(3);
                if (k == 0) gtk_widget_grab_focus(w.entry);
                else if (k == 1) gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), gtk_side_pick(3));
                gboolean closed = CALL(code_refs_close_shown)(gtk_side_pick(20) == 0 ? NULL : app);
                g_string_append_printf(s, "close shown (%d): %d", k, closed);
                break;
            }
            case 13: case 14: case 15: {
                GtkWidget* page = gtk_side_pick(2) ? app->refs_page : app->search_page;
                GtkWidget* list = page != NULL ? widget_dump_nth(page, GTK_TYPE_LIST_VIEW, 0) : NULL;
                if (list == NULL) {
                    g_string_append(s, "no list");
                    break;
                }
                GListModel* m = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
                guint n = g_list_model_get_n_items(m);
                if (gtk_side_pick(2) == 0) { /* a back key: mostly the style's, or another, or not one */
                    static const struct {
                        guint key;
                        GdkModifierType mods;
                    } KEYS[] = {{GDK_KEY_minus, GDK_CONTROL_MASK | GDK_ALT_MASK},
                                {GDK_KEY_KP_Subtract, GDK_CONTROL_MASK | GDK_ALT_MASK},
                                {GDK_KEY_o, GDK_CONTROL_MASK}, {GDK_KEY_O, GDK_CONTROL_MASK | GDK_SHIFT_MASK},
                                {GDK_KEY_comma, GDK_ALT_MASK}, {GDK_KEY_a, GDK_CONTROL_MASK | GDK_ALT_MASK},
                                {GDK_KEY_minus, GDK_CONTROL_MASK}};
                    if (app->refs_page != NULL) { /* the References list: where it goes back */
                        list = widget_dump_nth(app->refs_page, GTK_TYPE_LIST_VIEW, 0);
                    }
                    gint k = gtk_side_pick(G_N_ELEMENTS(KEYS));
                    if (gtk_side_pick(2)) {
                        k = app->default_editor_mode == EDITOR_MODE_VIM     ? 2 + gtk_side_pick(2)
                            : app->default_editor_mode == EDITOR_MODE_EMACS ? 4
                                                                            : gtk_side_pick(2);
                    }
                    GListModel* ctls = gtk_widget_observe_controllers(list);
                    gboolean handled = FALSE;
                    for (guint c = 0; c < g_list_model_get_n_items(ctls) && !handled; c++) {
                        GtkEventController* ctl = g_list_model_get_item(ctls, c);
                        if (GTK_IS_EVENT_CONTROLLER_KEY(ctl)) {
                            g_signal_emit_by_name(ctl, "key-pressed", KEYS[k].key, 0, KEYS[k].mods, &handled);
                        }
                        g_object_unref(ctl);
                    }
                    g_object_unref(ctls);
                    g_string_append_printf(s, "back key %d: %d", k, handled);
                    break;
                }
                guint pos = n > 0 ? (guint)gtk_side_pick((gint)n + 1) : 0;
                g_string_append_printf(s, "activate %u of %u", pos, n);
                if (n > 0 && pos < n) g_signal_emit_by_name(list, "activate", pos);
                break;
            }
            case 16: {
                GtkWidget* page = gtk_side_pick(2) ? app->refs_page : app->search_page;
                GtkWidget* label = page != NULL ? gtk_notebook_get_tab_label(GTK_NOTEBOOK(app->notebook), page) : NULL;
                if (label == NULL) {
                    g_string_append(s, "no label");
                    break;
                }
                GListModel* ctls = gtk_widget_observe_controllers(label);
                gboolean middle = gtk_side_pick(2);
                for (guint k = 0; k < g_list_model_get_n_items(ctls); k++) {
                    GtkEventController* c = g_list_model_get_item(ctls, k);
                    if (GTK_IS_GESTURE_CLICK(c)) {
                        guint b = gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c));
                        if (middle && b == GDK_BUTTON_MIDDLE) g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
                        if (!middle && b == GDK_BUTTON_SECONDARY) g_signal_emit_by_name(c, "pressed", 1, 2.0, 2.0);
                    }
                    g_object_unref(c);
                }
                g_object_unref(ctls);
                g_string_append_printf(s, "label %s", middle ? "middle" : "right");
                if (!middle && menu_close != NULL && gtk_side_pick(2)) {
                    g_string_append(s, " menu close");
                    EditorPageCloseFunc f = menu_close;
                    menu_close = NULL;
                    f(menu_child, menu_data);
                }
                break;
            }
            case 17: {
                GtkWidget* page = gtk_side_pick(2) ? app->refs_page : app->search_page;
                GtkWidget* button = page != NULL ? widget_dump_nth(page, GTK_TYPE_BUTTON, 0) : NULL;
                if (button == NULL) {
                    g_string_append(s, "no close button");
                    break;
                }
                g_signal_emit_by_name(button, "clicked");
                g_string_append(s, "close button");
                break;
            }
            case 18:
                server_on = gtk_side_pick(3) != 0;
                server_label = GTK_SIDE_SOME(LABELS);
                open_gives_tab = gtk_side_pick(2);
                g_string_append_printf(s, "server %d '%s' open tab %d", server_on, server_label != NULL ? server_label : "(null)",
                                       open_gives_tab);
                break;
            case 19: {
                gint k = gtk_side_pick(3);
                GtkWidget* got = k == 0 ? CALL(code_refs_page)(app) : k == 1 ? CALL(code_refs_search_page)(app) : NULL;
                g_string_append_printf(s, "page %d: %d", k, got != NULL && (got == app->refs_page || got == app->search_page));
                if (k == 2) gtk_widget_grab_focus(w.tabs[0]->view);
                break;
            }
            default:
                g_string_append(s, "idle");
                gtk_side_wait(GTK_WIDGET(app->window), 30);
                break;
            }
            gtk_side_settle(GTK_WIDGET(app->window));
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_append_printf(s, "events %s\n", events->str);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gchar* rec = sided(s->str);
            gtk_side_record(label, rec);
            g_free(rec);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        /* A lookup still running: answered into this round's app, kept alive */
        gtk_side_wait(NULL, 200);
        refs_func = NULL;
        for (gint k = 0; k < app->num_workspaces; k++) g_clear_object(&app->workspaces[k].refs_page);
        if (aside != NULL) g_object_unref(aside);
        CALL(code_refs_close)(app, FALSE);
        CALL(code_refs_close)(app, TRUE);
        git_tab_cleanup(app);
        gtk_window_destroy(app->window);
        gtk_side_wait(NULL, 30);
        /* app and its tabs leak: a late answer may still read them */
    }
    gchar* argv[] = {"rm", "-rf", root, outside, NULL};
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_refs", run);
}

/* Differential test of code_nav: the C of HEAD (c_ prefix) and the Rust
 * port, side by side on the same random sequences.
 *
 * A small project on disk (C sources and header, Python, a script without
 * extension, a text file; .git at its root) and up to three editor tabs on
 * its files (or a file outside it, or none), their text the file's or an
 * edited one (modified: searched as edited), a random cursor, Org mode at
 * times; some tabs are closed (out of app->editors) and opened again. The
 * built-in index answers for real, in workers: g_task_new() is wrapped to
 * count the tasks in flight, and each step waits for them. Fakes (wrapped,
 * still C): code_intel_definition() (a server, none; its requests kept and
 * answered at a later step with no place, the word itself, places in the
 * project or elsewhere, or dropped), code_intel_server_label(),
 * editor_open_at() (NULL, the tab of the path, the first tab),
 * editor_find_tab(), preview_state_path() and preview_state_kind() (the
 * preview of a Ctrl+Click, through XTest, on a text view of the window).
 * Steps: go to the definition / declaration, to a typed name, find a name
 * (the answer recorded), jump, remember, back, forward, the cursor moved,
 * the text changed, a server answer or drop, the server switched, is_code
 * and backend_label, a tab closed or opened, two lookups at once (the
 * first dropped), a Ctrl+Click (or a plain click) on the preview. Compared
 * after each step: the calls of the fakes, the messages, the answers.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_definition -Wl,--wrap=code_intel_server_label
 *   -Wl,--wrap=editor_open_at -Wl,--wrap=editor_find_tab -Wl,--wrap=preview_state_path
 *   -Wl,--wrap=preview_state_kind -Wl,--wrap=g_task_new"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_nav.h"
#include "code/code_index.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "editor/editor.h"
#include "preview/preview_state.h"
#include "gtk_side.h"

const gchar* c_code_nav_backend_label(EditorTab* tab);
gboolean c_code_nav_is_code(EditorTab* tab);
gboolean c_code_nav_goto_definition(AppData* app, EditorTab* tab, gboolean declaration, CodeNavMessageFunc message);
gboolean c_code_nav_goto_symbol(AppData* app, EditorTab* tab, const gchar* name, gboolean declaration,
                                CodeNavMessageFunc message);
gboolean c_code_nav_find(AppData* app, EditorTab* tab, const gchar* name, CodeNavFoundFunc func, gpointer data);
EditorTab* c_code_nav_jump(AppData* app, EditorTab* from, const gchar* path, gint line, gint index);
void c_code_nav_remember(AppData* app, const gchar* path, gint line, gint index);
gboolean c_code_nav_back(AppData* app, EditorTab* tab, CodeNavMessageFunc message);
gboolean c_code_nav_forward(AppData* app, EditorTab* tab, CodeNavMessageFunc message);
void c_code_nav_attach_preview(AppData* app, CodeNavMessageFunc message);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gchar* project;
static AppData* app;
#define N_TABS 3
static EditorTab* tabs[N_TABS];
static gint open_mode;   /* editor_open_at(): 0 NULL, 1 the tab of the path, 2 the first tab */
static gint server_mode; /* code_intel_definition(): 0 none, 1 a server */
static const gchar* server_label;
static const gchar* preview_path; /* relative to the project, or NULL */
static FileKind preview_kind;

/* g_task_new(): the tasks in flight counted until their callback */
static gint inflight;
typedef struct {
    GAsyncReadyCallback callback;
    gpointer data;
} Tramp;

static void tramp_done(GObject* source, GAsyncResult* res, gpointer data) {
    Tramp* t = data;
    inflight--;
    t->callback(source, res, t->data);
    g_free(t);
}

GTask* __real_g_task_new(gpointer source, GCancellable* cancellable, GAsyncReadyCallback callback, gpointer data);
GTask* __wrap_g_task_new(gpointer source, GCancellable* cancellable, GAsyncReadyCallback callback, gpointer data);
GTask* __wrap_g_task_new(gpointer source, GCancellable* cancellable, GAsyncReadyCallback callback, gpointer data) {
    if (callback == NULL) return __real_g_task_new(source, cancellable, callback, data);
    Tramp* t = g_new0(Tramp, 1);
    t->callback = callback;
    t->data = data;
    inflight++;
    return __real_g_task_new(source, cancellable, tramp_done, t);
}

static void wait_tasks(void) {
    gint64 until = g_get_monotonic_time() + 20 * G_USEC_PER_SEC;
    while (inflight > 0 && g_get_monotonic_time() < until) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(500);
    }
    while (g_main_context_iteration(NULL, FALSE)) {
    }
    if (inflight > 0) g_string_append_printf(events, "[%d tasks still running]", inflight);
}

static gchar* fix(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GRegex* re = g_regex_new(g_regex_escape_string(project, -1), 0, 0, NULL);
    gchar* out = g_regex_replace_literal(re, text, -1, 0, "<p>", 0, NULL);
    g_regex_unref(re);
    return out;
}

static const gchar* tab_name(EditorTab* tab) {
    if (tab == NULL) return "(null)";
    for (gint i = 0; i < N_TABS; i++) {
        if (tabs[i] == tab) {
            static gchar names[N_TABS][64];
            g_snprintf(names[i], sizeof names[i], "%d:%s", i, tab->name);
            return names[i];
        }
    }
    return "(other)";
}

static gboolean in_editors(EditorTab* tab) {
    return g_list_find(app->editors, tab) != NULL;
}

/* The tab of a path among the open ones */
static EditorTab* tab_of(const gchar* path) {
    gchar* canon = g_canonicalize_filename(path, NULL);
    EditorTab* found = NULL;
    for (GList* l = app->editors; l != NULL && found == NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t->path == NULL) continue;
        gchar* c = g_canonicalize_filename(t->path, NULL);
        if (strcmp(c, canon) == 0) found = t;
        g_free(c);
    }
    g_free(canon);
    return found;
}

typedef struct {
    CodeIntelLocationsFunc func;
    gpointer data;
    EditorTab* tab;
    gint line, index, end; /* the word under the cursor: start and end bytes */
} Pending;
static GPtrArray* pending;

gboolean __wrap_code_intel_definition(AppData* a, EditorTab* tab, gint line, gint index, gboolean declaration,
                                      CodeIntelLocationsFunc func, gpointer data);
gboolean __wrap_code_intel_definition(AppData* a, EditorTab* tab, gint line, gint index, gboolean declaration,
                                      CodeIntelLocationsFunc func, gpointer data) {
    (void)a;
    g_string_append_printf(events, "[definition %s %d:%d decl %d server %d]", tab_name(tab), line, index, declaration,
                           server_mode);
    if (server_mode == 0) return FALSE;
    Pending* p = g_new0(Pending, 1);
    p->func = func;
    p->data = data;
    p->tab = tab;
    p->line = line;
    p->index = index;
    p->end = index;
    GtkTextIter it;
    if (gtk_text_buffer_get_iter_at_line_index(tab->buffer, &it, line, index)) {
        while (!gtk_text_iter_ends_line(&it) && (g_unichar_isalnum(gtk_text_iter_get_char(&it)) ||
                                                 gtk_text_iter_get_char(&it) == '_')) {
            gtk_text_iter_forward_char(&it);
        }
        p->end = gtk_text_iter_get_line_index(&it);
    }
    g_ptr_array_add(pending, p);
    return TRUE;
}

gchar* __wrap_code_intel_server_label(AppData* a, EditorTab* tab);
gchar* __wrap_code_intel_server_label(AppData* a, EditorTab* tab) {
    (void)a;
    g_string_append_printf(events, "[label %s]", tab_name(tab));
    return g_strdup(server_label);
}

EditorTab* __wrap_editor_open_at(AppData* a, const gchar* path, gint line, gint index);
EditorTab* __wrap_editor_open_at(AppData* a, const gchar* path, gint line, gint index) {
    (void)a;
    EditorTab* tab = open_mode == 0 || strstr(path, "gone") != NULL ? NULL : open_mode == 1 ? tab_of(path) : app->editors != NULL ? app->editors->data
                                                                                                  : NULL;
    gchar* shown = fix(path);
    g_string_append_printf(events, "[open %s:%d:%d -> %s]", shown, line, index, tab_name(tab));
    g_free(shown);
    return tab;
}

EditorTab* __wrap_editor_find_tab(AppData* a, const gchar* path);
EditorTab* __wrap_editor_find_tab(AppData* a, const gchar* path) {
    (void)a;
    EditorTab* tab = tab_of(path);
    gchar* shown = fix(path);
    g_string_append_printf(events, "[find tab %s -> %s]", shown, tab_name(tab));
    g_free(shown);
    return tab;
}

static gchar* preview_full;
const gchar* __wrap_preview_state_path(const AppData* a);
const gchar* __wrap_preview_state_path(const AppData* a) {
    (void)a;
    g_free(preview_full);
    preview_full = preview_path == NULL ? NULL
                   : preview_path[0] == '/' ? g_strdup(preview_path)
                                            : g_build_filename(project, preview_path, NULL);
    return preview_full;
}

FileKind __wrap_preview_state_kind(const AppData* a);
FileKind __wrap_preview_state_kind(const AppData* a) {
    (void)a;
    return preview_kind;
}

static void on_message(EditorTab* tab, const gchar* message) {
    gchar* shown = fix(message);
    g_string_append_printf(events, "[message %s: %s]", tab_name(tab), shown);
    g_free(shown);
}

static void on_found(AppData* a, EditorTab* tab, const CodeMatch* m, const gchar* doc, const gchar* root,
                     gpointer data) {
    (void)a;
    gchar* r = fix(root);
    gchar* d = fix(doc);
    g_string_append_printf(events, "[found %s data %d root %s doc %s", tab_name(tab), GPOINTER_TO_INT(data), r, d);
    if (m != NULL) {
        gchar* p = fix(m->path);
        const CodeSymbol* s = m->symbol;
        g_string_append_printf(events, " match %s %s kind %d decl %d %d:%d text %s sig %s", p, s->name, s->kind,
                               s->declaration, s->line, s->column, s->text, s->signature != NULL ? s->signature : "-");
        g_free(p);
    }
    g_string_append(events, "]");
    g_free(r);
    g_free(d);
}

/* The project's files: path, text */
static const gchar* const FILES[][2] = {
    {"src/list.h", "struct node {\n    int v;\n    struct node* next;\n};\n/** Counts the nodes. */\n"
                   "int list_count(struct node* n);\nint list_sum(struct node* n);\nextern int list_total;\n"},
    {"src/list.c", "#include \"list.h\"\n\nint list_total;\n\n/* Counts the nodes,\n * one by one. */\n"
                   "int list_count(struct node* n) {\n    int total = 0;\n    for (; n != NULL; n = n->next) total++;\n"
                   "    return total;\n}\n\nstatic int helper(int x) { return x * 2; }\n\n"
                   "int list_sum(struct node* n) { return helper(list_count(n)); }\n"},
    {"src/main.c", "#include \"list.h\"\n\nint main(void) {\n    int local = 3;\n    local += list_total;\n"
                   "    return list_sum(NULL) + local + list_count(NULL) + missing_fn() + helper(1);\n}\n"},
    {"tool.py", "def run(x):\n    \"\"\"Runs it.\"\"\"\n    return helper(x)\n\n\ndef helper(y):\n    return y\n\n\n"
                "class Tool:\n    def go(self):\n        value = run(1)\n        return value + undefined_name\n"},
    {"script", "#!/bin/sh\nfoo() {\n    echo hi\n}\nfoo\nbar\n"},
    {"notes.txt", "list_count helper run\n"},
    {"other/helper.c", "/* Another helper */\nint helper(int y) { return y; }\nint list_count(void);\n"},
};

/* Edited texts of a tab (modified buffers are searched as edited) */
static const gchar* const EDITED[] = {
    "int helper(int z);\n\nint main(void) {\n    return helper(2) + list_count(0);\n}\n",
    "#include \"list.h\"\n// moved\n\n\nint list_count(struct node* n) {\n    return n ? 1 : 0;\n}\n"
    "int user(void) { return list_count(0) + list_sum(0); }\n",
    "def run(z):\n    return z\n\nrun(run(3))\nhelper(1)\n",
    "x = é_var + helper(1);\nint é_var;\n",
    "",
    "#!/usr/bin/env python3\ndef main():\n    return main()\n",
    "struct twin; int twin(void) { return 0; }\nint use(void) { return twin(); }\nstruct twin { int v; };\n",
    "struct twin; int twin(void) { return 0; }\nint use(void) { return twin(); }\nstruct twin { int v; };\n",
};

static const gchar* const TAB_PATHS[] = {"src/main.c", "src/list.c", "src/list.h", "tool.py", "script",
                                         "notes.txt", "other/helper.c", "src/main.c", "src/list.c", "tool.py",
                                         "/nonexistent/far.c", NULL};

static gchar* file_text(const gchar* rel) {
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        if (strcmp(FILES[i][0], rel) == 0) return g_strdup(FILES[i][1]);
    }
    return g_strdup("int far(void) { return far(); }\n");
}

static gboolean is_word_char(gunichar c, gpointer data) {
    (void)data;
    return g_unichar_isalnum(c) || c == '_';
}

static void place_cursor(EditorTab* tab) {
    if (tab->buffer == NULL) return;
    GtkTextIter it;
    gint lines = gtk_text_buffer_get_line_count(tab->buffer);
    gtk_text_buffer_get_iter_at_line(tab->buffer, &it, gtk_side_pick(lines + 1));
    gint chars = gtk_text_iter_get_chars_in_line(&it);
    gtk_text_iter_set_line_offset(&it, chars > 0 ? gtk_side_pick(chars) : 0);
    /* Mostly on a word */
    if (gtk_side_pick(4) != 0 && !is_word_char(gtk_text_iter_get_char(&it), NULL)) {
        if (!gtk_text_iter_forward_find_char(&it, is_word_char, NULL, NULL)) gtk_text_buffer_get_start_iter(tab->buffer, &it);
    }
    gtk_text_buffer_place_cursor(tab->buffer, &it);
}

static gchar* cursor_text(EditorTab* tab) {
    if (tab == NULL || tab->buffer == NULL) return g_strdup("-");
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
    return g_strdup_printf("%d:%d", gtk_text_iter_get_line(&it), gtk_text_iter_get_line_index(&it));
}

static void set_tab_text(EditorTab* tab) {
    if (tab->buffer == NULL) return;
    gboolean edited = gtk_side_pick(4) == 0;
    gchar* text = edited ? g_strdup(GTK_SIDE_SOME(EDITED)) : file_text(tab->name);
    gtk_text_buffer_set_text(tab->buffer, text, -1);
    gtk_text_buffer_set_modified(tab->buffer, edited ? gtk_side_pick(4) != 0 : gtk_side_pick(6) == 0);
    g_free(text);
    place_cursor(tab);
}

static void tab_free(EditorTab* tab) {
    if (tab == NULL) return;
    app->editors = g_list_remove(app->editors, tab);
    g_clear_object(&tab->buffer);
    g_free(tab->path);
    g_free(tab->name);
    g_free(tab);
}

static EditorTab* tab_new(void) {
    EditorTab* tab = g_new0(EditorTab, 1);
    const gchar* rel = GTK_SIDE_SOME(TAB_PATHS);
    if (rel == NULL) {
        tab->name = g_strdup("Untitled.c");
    } else {
        tab->name = g_strdup(rel);
        tab->path = rel[0] == '/' ? g_strdup(rel) : g_build_filename(project, rel, NULL);
    }
    tab->mode = gtk_side_pick(10) == 0 ? EDITOR_MODE_ORGMODE : gtk_side_pick(3);
    if (tab->mode == EDITOR_MODE_ORGMODE) tab->mode = gtk_side_pick(10) == 0 ? EDITOR_MODE_ORGMODE : 0;
    tab->buffer = gtk_side_pick(30) == 0 ? NULL : gtk_text_buffer_new(NULL);
    set_tab_text(tab);
    return tab;
}

static EditorTab* some_tab(void) {
    if (gtk_side_pick(12) == 0) return NULL;
    EditorTab* tab = tabs[gtk_side_pick(N_TABS)];
    return tab != NULL ? tab : tabs[0];
}

static const gchar* const NAMES[] = {"list_count", "list_count", "twin", "  helper ", "", NULL, "nothing_here", "Tool", "run", "main",
                                     "local", "list_total", "foo", "node", "go", "é_var"};

static gchar* some_path(void) {
    static const gchar* const P[] = {"src/main.c", "src/list.c", "tool.py", "gone.c", "/nonexistent/x.c"};
    const gchar* p = GTK_SIDE_SOME(P);
    return p[0] == '/' ? g_strdup(p) : g_build_filename(project, p, NULL);
}

/* A server answer: places (NULL: none) */
static GPtrArray* answer_locations(Pending* p) {
    gint what = gtk_side_pick(6);
    if (what == 0) return NULL;
    GPtrArray* locs = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_location_free);
    gint n = what == 1 ? 0 : 1 + gtk_side_pick(4);
    for (gint i = 0; i < n; i++) {
        LspLocation* loc = g_new0(LspLocation, 1);
        gint where = gtk_side_pick(3) == 0 ? 0 : 1 + gtk_side_pick(5);
        if (where == 0 && p->tab != NULL && p->tab->path != NULL) {
            /* at and around the word under the cursor */
            loc->path = g_strdup(p->tab->path);
            loc->line = gtk_side_pick(3) == 0 ? p->line + gtk_side_pick(3) - 1 : p->line;
            gint at = gtk_side_pick(5);
            loc->column = at == 0 ? p->index + gtk_side_pick(14) - 2
                          : at == 1 ? p->index : at == 2 ? p->index - 1 : at == 3 ? p->end : p->end + 1;
        } else if (where == 1) {
            loc->path = g_build_filename(project, "src/list.c", NULL);
            loc->line = gtk_side_pick(15);
            loc->column = gtk_side_pick(10);
        } else if (where == 2) {
            /* not canonical */
            loc->path = g_build_filename(project, "src/../tool.py", NULL);
            loc->line = gtk_side_pick(12);
            loc->column = gtk_side_pick(6);
        } else if (where == 3) {
            loc->path = g_strdup("/usr/include/stdio.h");
            loc->line = gtk_side_pick(400);
            loc->column = 0;
        } else if (where == 4) {
            loc->path = g_build_filename(project, "other/helper.c", NULL);
            loc->line = 1;
            loc->column = 4;
        } else {
            /* starts with the project's path, out of it */
            loc->path = g_strconcat(project, "-out.c", NULL);
            loc->line = gtk_side_pick(5);
            loc->column = 2;
        }
        g_ptr_array_add(locs, loc);
    }
    return locs;
}

static void record_locations(GString* s, GPtrArray* locs) {
    if (locs == NULL) {
        g_string_append(s, " NULL");
        return;
    }
    for (guint i = 0; i < locs->len; i++) {
        LspLocation* loc = g_ptr_array_index(locs, i);
        gchar* shown = fix(loc->path);
        g_string_append_printf(s, " %s:%d:%d", shown, loc->line, loc->column);
        g_free(shown);
    }
}

static GtkWidget* win;
static GtkWidget* preview_view;

/* A click on the preview, with Ctrl (or Shift as well, or nothing) */
static void preview_click(GString* s) {
    static const gchar* const P[] = {"src/main.c", "src/list.c", "tool.py", "notes.txt", NULL, "src/list.h"};
    preview_path = GTK_SIDE_SOME(P);
    preview_kind = gtk_side_pick(5) == 0 ? FILE_KIND_IMAGE : FILE_KIND_TEXT;
    gchar* text = preview_path != NULL ? file_text(preview_path) : g_strdup("plain\n");
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(preview_view)), text, -1);
    g_free(text);
    gtk_side_settle(win);
    gint line = gtk_side_pick(8), col = gtk_side_pick(30);
    gint mods = gtk_side_pick(5);
    const gchar* key = mods == 0 ? NULL : mods <= 2 ? "ctrl+shift" : "ctrl";
    gint dbl = gtk_side_pick(8) == 0;
    g_string_append_printf(s, "click %s at %d:%d kind %d keys %s double %d", preview_path != NULL ? preview_path : "-",
                           line, col, preview_kind, key != NULL ? key : "-", dbl);
    GdkRectangle r;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(gtk_text_view_get_buffer(GTK_TEXT_VIEW(preview_view)), &it, line, col);
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(preview_view), &it, &r);
    gint bx, by;
    gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(preview_view), GTK_TEXT_WINDOW_WIDGET, r.x + 1, r.y + r.height / 2,
                                          &bx, &by);
    gint wx, wy;
    if (!gtk_side_window_point(preview_view, bx, by, &wx, &wy)) return;
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    gtk_side_xdotool(win, move);
    gtk_side_settle(win);
    if (key != NULL) {
        const gchar* down[] = {"keydown", key, NULL};
        gtk_side_xdotool(win, down);
    }
    const gchar* click[] = {"click", "--repeat", dbl ? "2" : "1", "--delay", "30", "1", NULL};
    gtk_side_xdotool(win, click);
    if (key != NULL) {
        const gchar* up[] = {"keyup", key, NULL};
        gtk_side_xdotool(win, up);
    }
    gtk_side_settle(win);
    wait_tasks();
    const gchar* away[] = {"mousemove", "--window", "%w", "1", "1", NULL};
    gtk_side_xdotool(win, away);
    gtk_side_wait(win, 20);
    wait_tasks();
    g_free(sx);
    g_free(sy);
}

static void make_project(void) {
    project = g_dir_make_tmp("nav-XXXXXX", NULL);
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        gchar* p = g_build_filename(project, FILES[i][0], NULL);
        gchar* dir = g_path_get_dirname(p);
        g_mkdir_with_parents(dir, 0755);
        g_file_set_contents(p, FILES[i][1], -1, NULL);
        g_free(dir);
        g_free(p);
    }
    gchar* git = g_build_filename(project, ".git", NULL);
    g_mkdir(git, 0755);
    g_free(git);
}

static void step(GString* s, gint what) {
    switch (what) {
    case 0: case 1: case 2: {
        EditorTab* tab = some_tab();
        gboolean decl = gtk_side_pick(3) == 0;
        gboolean with_message = gtk_side_pick(6) != 0;
        gboolean with_app = gtk_side_pick(20) != 0;
        gchar* cur = cursor_text(tab);
        gboolean r = CALL(code_nav_goto_definition)(with_app ? app : NULL, tab, decl, with_message ? on_message : NULL);
        g_string_append_printf(s, "definition %s at %s decl %d message %d app %d: %d", tab_name(tab), cur, decl,
                               with_message, with_app, r);
        g_free(cur);
        break;
    }
    case 3: {
        EditorTab* tab = some_tab();
        const gchar* name = GTK_SIDE_SOME(NAMES);
        gboolean decl = gtk_side_pick(2) == 0;
        gboolean r = CALL(code_nav_goto_symbol)(gtk_side_pick(20) != 0 ? app : NULL, tab, name, decl,
                                                gtk_side_pick(6) != 0 ? on_message : NULL);
        g_string_append_printf(s, "symbol %s of %s decl %d: %d", name != NULL ? name : "(null)", tab_name(tab), decl,
                               r);
        break;
    }
    case 4: {
        EditorTab* tab = some_tab();
        const gchar* name = GTK_SIDE_SOME(NAMES);
        gint data = gtk_side_pick(100);
        gboolean with_func = gtk_side_pick(15) != 0;
        gboolean r = CALL(code_nav_find)(gtk_side_pick(20) != 0 ? app : NULL, tab, name, with_func ? on_found : NULL,
                                         GINT_TO_POINTER(data));
        g_string_append_printf(s, "find %s in %s data %d func %d: %d", name != NULL ? name : "(null)", tab_name(tab),
                               data, with_func, r);
        break;
    }
    case 5: {
        /* never from a tab without a buffer: the C reads an uninitialised
         * iterator for its cursor */
        EditorTab* tab = some_tab();
        if (tab != NULL && tab->buffer == NULL) tab = NULL;
        gchar* path = gtk_side_pick(15) == 0 ? NULL : some_path();
        gint line = gtk_side_pick(10), index = gtk_side_pick(10);
        gchar* cur = cursor_text(tab);
        open_mode = gtk_side_pick(3);
        EditorTab* r = CALL(code_nav_jump)(gtk_side_pick(20) != 0 ? app : NULL, tab, path, line, index);
        gchar* shown = fix(path);
        g_string_append_printf(s, "jump from %s at %s to %s:%d:%d open %d: %s", tab_name(tab), cur, shown, line, index,
                               open_mode, tab_name(r));
        g_free(shown);
        g_free(cur);
        g_free(path);
        break;
    }
    case 6: {
        gchar* path = gtk_side_pick(15) == 0 ? NULL : some_path();
        gint line = gtk_side_pick(10), index = gtk_side_pick(10);
        CALL(code_nav_remember)(gtk_side_pick(20) != 0 ? app : NULL, path, line, index);
        gchar* shown = fix(path);
        g_string_append_printf(s, "remember %s:%d:%d", shown, line, index);
        g_free(shown);
        g_free(path);
        break;
    }
    case 7: case 8: case 9: {
        EditorTab* tab = gtk_side_pick(6) == 0 ? NULL : some_tab();
        gboolean back = what != 9;
        gchar* cur = cursor_text(tab);
        open_mode = gtk_side_pick(5) == 0 ? 0 : 1 + gtk_side_pick(2);
        gboolean r = (back ? CALL(code_nav_back) : CALL(code_nav_forward))(gtk_side_pick(20) != 0 ? app : NULL, tab,
                                                                           gtk_side_pick(6) != 0 ? on_message : NULL);
        g_string_append_printf(s, "%s from %s at %s open %d: %d", back ? "back" : "forward", tab_name(tab), cur,
                               open_mode, r);
        g_free(cur);
        break;
    }
    case 10: case 11: {
        EditorTab* tab = tabs[gtk_side_pick(N_TABS)];
        if (tab != NULL) place_cursor(tab);
        gchar* cur = cursor_text(tab);
        g_string_append_printf(s, "cursor of %s: %s", tab_name(tab), cur);
        g_free(cur);
        break;
    }
    case 12: {
        EditorTab* tab = tabs[gtk_side_pick(N_TABS)];
        if (tab != NULL) {
            set_tab_text(tab);
            if (gtk_side_pick(8) == 0) tab->mode = tab->mode == EDITOR_MODE_ORGMODE ? 0 : EDITOR_MODE_ORGMODE;
        }
        gchar* cur = cursor_text(tab);
        g_string_append_printf(s, "text of %s mode %d modified %d cursor %s", tab_name(tab), tab ? (gint)tab->mode : -1,
                               tab && tab->buffer ? gtk_text_buffer_get_modified(tab->buffer) : -1, cur);
        g_free(cur);
        break;
    }
    case 13: case 14: case 15: {
        g_string_append_printf(s, "answer of %u", pending->len);
        if (pending->len == 0) break;
        Pending* p = g_ptr_array_steal_index(pending, gtk_side_pick((gint)pending->len));
        open_mode = gtk_side_pick(4) == 0 ? 0 : 1 + gtk_side_pick(2);
        server_label = gtk_side_pick(3) == 0 ? NULL : "clangd";
        GPtrArray* locs = answer_locations(p);
        g_string_append_printf(s, " for %s open %d label %s:", tab_name(p->tab), open_mode,
                               server_label != NULL ? server_label : "-");
        record_locations(s, locs);
        p->func(app, p->tab, locs, p->data);
        if (locs != NULL) g_ptr_array_unref(locs);
        g_free(p);
        break;
    }
    case 16:
        server_mode = gtk_side_pick(3) != 0;
        g_string_append_printf(s, "server %d", server_mode);
        break;
    case 17: {
        EditorTab* tab = some_tab();
        gboolean code = CALL(code_nav_is_code)(tab);
        const gchar* label = CALL(code_nav_backend_label)(tab);
        g_string_append_printf(s, "is_code %s: %d label %s", tab_name(tab), code, label != NULL ? label : "(null)");
        break;
    }
    case 18: {
        gint k = gtk_side_pick(N_TABS);
        EditorTab* tab = tabs[k];
        if (tab != NULL && in_editors(tab) && gtk_side_pick(2)) {
            app->editors = g_list_remove(app->editors, tab);
            g_string_append_printf(s, "close %s", tab_name(tab));
        } else if (tab != NULL && !in_editors(tab)) {
            app->editors = g_list_append(app->editors, tab);
            g_string_append_printf(s, "reopen %s", tab_name(tab));
        } else if (pending->len == 0) {
            /* replaced by a new tab (none of the pending requests is its) */
            tab_free(tab);
            tabs[k] = tab_new();
            app->editors = g_list_append(app->editors, tabs[k]);
            gchar* cur = cursor_text(tabs[k]);
            g_string_append_printf(s, "new %s mode %d cursor %s", tab_name(tabs[k]), tabs[k]->mode, cur);
            g_free(cur);
        } else {
            g_string_append(s, "nothing");
        }
        break;
    }
    case 19: {
        /* Two lookups at once: the first one's answer is dropped */
        EditorTab* tab = some_tab();
        const gchar* name = GTK_SIDE_SOME(NAMES);
        gboolean find = gtk_side_pick(2);
        gboolean r1 = find ? CALL(code_nav_find)(app, tab, name, on_found, GINT_TO_POINTER(1))
                           : CALL(code_nav_goto_symbol)(app, tab, name, FALSE, on_message);
        const gchar* name2 = GTK_SIDE_SOME(NAMES);
        /* the same kind of lookup (a find and a jump answer in any order) */
        gboolean r2 = find ? CALL(code_nav_find)(app, tab, name2, on_found, GINT_TO_POINTER(2))
                           : CALL(code_nav_goto_definition)(app, tab, gtk_side_pick(2), on_message);
        g_string_append_printf(s, "twice in %s %s %s then %s: %d %d", tab_name(tab), find ? "find" : "symbol",
                               name != NULL ? name : "(null)", name2 != NULL ? name2 : "(null)", r1, r2);
        break;
    }
    case 20: {
        g_string_append_printf(s, "drop of %u", pending->len);
        if (pending->len == 0) break;
        /* the request is forgotten: a newer one makes its answer stale */
        Pending* p = g_ptr_array_steal_index(pending, gtk_side_pick((gint)pending->len));
        GPtrArray* locs = answer_locations(p);
        EditorTab* tab = some_tab();
        gboolean r = CALL(code_nav_goto_symbol)(app, tab, "list_count", FALSE, on_message);
        g_string_append_printf(s, " (newer symbol lookup in %s: %d) then the answer:", tab_name(tab), r);
        record_locations(s, locs);
        wait_tasks();
        p->func(app, p->tab, locs, p->data);
        if (locs != NULL) g_ptr_array_unref(locs);
        g_free(p);
        break;
    }
    case 21: {
        /* A C file where the word under the cursor is followed by a
         * definition of the same name on its line */
        EditorTab* tab = tabs[0];
        if (tab->buffer == NULL) {
            g_string_append(s, "twin: no buffer");
            break;
        }
        g_free(tab->path);
        tab->path = g_build_filename(project, "src/twin.c", NULL);
        /* or main.c: a local's first use in its scope */
        gboolean twin = gtk_side_pick(2);
        gtk_text_buffer_set_text(tab->buffer, twin ? EDITED[G_N_ELEMENTS(EDITED) - 1] : FILES[2][1], -1);
        static const gint AT[][2] = {{0, 7}, {0, 9}, {0, 17}, {1, 24}, {2, 8}, {4, 4}, {5, 28}, {3, 10}, {4, 6}};
        gint k = twin ? gtk_side_pick(5) : 5 + gtk_side_pick(4);
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_line_index(tab->buffer, &it, AT[k][0], AT[k][1]);
        gtk_text_buffer_place_cursor(tab->buffer, &it);
        gint saved = server_mode;
        server_mode = 0;
        open_mode = 1 + gtk_side_pick(2);
        gboolean decl = gtk_side_pick(2);
        gboolean r = CALL(code_nav_goto_definition)(app, tab, decl, on_message);
        server_mode = saved;
        g_string_append_printf(s, "twin at %d:%d decl %d open %d: %d", AT[k][0], AT[k][1], decl, open_mode, r);
        break;
    }
    case 22: {
        /* Back over some places, then forward while nothing opens: each
         * one forgotten in turn */
        EditorTab* tab = some_tab();
        static const gchar* const P[] = {"src/list.c", "gone.c", "src/main.c", "tool.py"};
        for (guint k = 0; k < G_N_ELEMENTS(P); k++) {
            if (gtk_side_pick(4) == 0) continue;
            gchar* path = g_build_filename(project, P[k], NULL);
            CALL(code_nav_remember)(app, path, (gint)k + 1, (gint)k);
            g_free(path);
        }
        open_mode = 1;
        gint backs = 1 + gtk_side_pick(3);
        g_string_append_printf(s, "walk from %s, back %d:", tab_name(tab), backs);
        for (gint k = 0; k < backs; k++) {
            g_string_append_printf(s, " %d", CALL(code_nav_back)(app, tab, on_message));
        }
        open_mode = gtk_side_pick(3) == 0 ? 1 : 0;
        g_string_append_printf(s, ", forward open %d:", open_mode);
        for (gint k = 0; k < 2; k++) {
            g_string_append_printf(s, " %d", CALL(code_nav_forward)(app, tab, on_message));
        }
        break;
    }
    default:
        open_mode = gtk_side_pick(4) == 0 ? 0 : 1 + gtk_side_pick(2);
        preview_click(s);
        g_string_append_printf(s, " open %d", open_mode);
        break;
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    pending = g_ptr_array_new();
    make_project();
    app = g_new0(AppData, 1);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 600, 400);
    preview_view = gtk_text_view_new();
    gtk_text_view_set_editable(GTK_TEXT_VIEW(preview_view), FALSE);
    gtk_window_set_child(GTK_WINDOW(win), preview_view);
    gtk_window_present(GTK_WINDOW(win));
    app->text_view = preview_view;
    CALL(code_nav_attach_preview)(NULL, on_message);
    CALL(code_nav_attach_preview)(app, on_message);
    gtk_side_settle(win);
    GString* s = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        /* Requests of the previous round never answered */
        for (guint k = 0; k < pending->len; k++) g_free(g_ptr_array_index(pending, k));
        g_ptr_array_set_size(pending, 0);
        for (gint i = 0; i < N_TABS; i++) {
            tab_free(tabs[i]);
            tabs[i] = gtk_side_pick(8) == 0 && i > 0 ? NULL : tab_new();
            if (tabs[i] != NULL && gtk_side_pick(8) != 0) app->editors = g_list_append(app->editors, tabs[i]);
        }
        server_mode = gtk_side_pick(3) != 0;
        server_label = gtk_side_pick(3) == 0 ? NULL : "clangd";
        open_mode = 1;
        g_string_truncate(s, 0);
        for (gint i = 0; i < N_TABS; i++) {
            gchar* cur = cursor_text(tabs[i]);
            g_string_append_printf(s, "%s path %d mode %d open %d buffer %d cursor %s; ", tab_name(tabs[i]),
                                   tabs[i] && tabs[i]->path, tabs[i] ? (gint)tabs[i]->mode : -1,
                                   tabs[i] && in_editors(tabs[i]), tabs[i] && tabs[i]->buffer != NULL, cur);
            g_free(cur);
        }
        gchar* label = g_strdup_printf("round %u", round);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 6 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            g_string_truncate(events, 0);
            gint what = gtk_side_pick(25);
            if (what >= 23 && gtk_side_pick(2) != 0) what = gtk_side_pick(23);
            step(s, what);
            wait_tasks();
            g_string_append_printf(s, "\nevents %s\n", events->str);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
    }
    g_string_free(s, TRUE);
    gtk_side_remove_tree(project);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_nav", run);
}

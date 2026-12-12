/* Differential test of deep_search_tab (tools/rust_difftest.sh
 * src/search/deep_search_tab.c), on the frame of gtk_side.h, linked with
 * EXTRA_LDFLAGS=-Wl,--wrap=editor_open_at,--wrap=editor_remove_page,
 * --wrap=editor_move_page_direction,--wrap=editor_page_set_movable,
 * --wrap=editor_page_set_layout_key: the editor panel (C) is a notebook of
 * the harness, a page moved there when the move is allowed (a random
 * answer), its calls recorded. The results list, its charts and preview,
 * the deep search, the folder suggestions and the focus route are Rust on
 * both sides.
 *
 * Each side searches a tree of its own (same names, contents, sizes and
 * times of last change: whole days apart, from half past the last hour; a
 * binary file, a folder that cannot be read), its path shown as <root> (its
 * name as <tree>). Each round: a window holding the viewer box (the preview
 * notebook with a Preview page, and a Help page, app->help_page, in some
 * rounds) and the editor notebook; the explorer's folder the root, a folder
 * below it or none; two workspaces; the tab shown in most rounds. Random
 * steps: the tab shown on a folder (the root, below it, missing, NULL),
 * opened, closed, closed when shown (the preview page or the tab current,
 * the focus in it or not); a field set to a random value (sizes, dates,
 * depths valid or not, regular expressions, globs; the folder: "~", typed
 * with spaces around, the locked one, a file); 1 to 3 Alt keys (or Alt+L
 * then Alt+W); an option toggled, by its key (Alt+M/W/R/L, any case) or
 * directly; the category and the kind chosen; the check buttons; Enter in a
 * field, F5, Escape, Down in a field or out of them, a key with Ctrl; the
 * buttons (Reset, Search, Stop, Bookmark, beside the preview, Close, the
 * parent folder (only below the side's tree), the explorer's folder); a
 * click in the extensions; a middle click on the tab; the criteria read back
 * (deep_search_tab_read_saved(), after a name (with spaces around in half of
 * them) and extensions typed and the other fields mostly emptied); a saved
 * search run; the explorer's folder changed and synced; a workspace put
 * aside, shown or removed, or left and come back to; a chart's keys (a bar
 * chosen: the rows listed); the page moved beside the preview. Right after a
 * search may have started (before the main loop runs again) the buttons and
 * the status are recorded, then the search is waited for to its end.
 * Compared after each step: the page (widget_dump: the form, its errors, the
 * status with the duration masked, the list of results, the charts), the
 * drop-downs' choices, which notebook holds it and where, each notebook's
 * current page, the viewer box shown, the workspaces' pages and sides, the
 * events emitted and the editor calls, the widget with the focus, the return
 * values and the criteria read; every message logged but GTK's rendering
 * debug and widget_dump()'s own complaints.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "search/deep_search_tab.h"
#include "core/app_events.h"
#include "core/file_types.h"
#include "search/deep_query.h"
#include "gtk_side.h"

#include <utime.h>

void c_deep_search_tab_show(AppData* app, const gchar* path);
GtkWidget* c_deep_search_tab_open(AppData* app);
void c_deep_search_tab_close(AppData* app);
gboolean c_deep_search_tab_read_saved(AppData* app, SavedDeepSearch* out);
void c_deep_search_tab_run_saved(AppData* app, const SavedDeepSearch* saved);
void c_deep_search_tab_sync_folder(AppData* app);
gboolean c_deep_search_tab_close_shown(AppData* app);
void c_deep_search_tab_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_deep_search_tab_workspace_shown(AppData* app, VirtualLayout* ws);
void c_deep_search_tab_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    AppData* app;
    GtkWidget* editor; /* the editor panel's notebook */
    GtkWidget* elsewhere;
    gchar* root;
    time_t base_time; /* the files' times: half past an hour, the same on both sides */
} World;

static World* world;
static GString* events;
static gboolean move_ok;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(text, world->root, -1);
    gchar* rooted = g_strjoinv("<root>", parts);
    g_strfreev(parts);
    /* the results' breadcrumb shows the root's name apart */
    gchar* base = g_path_get_basename(world->root);
    parts = g_strsplit(rooted, base, -1);
    gchar* joined = g_strjoinv("<tree>", parts);
    g_strfreev(parts);
    g_free(base);
    g_free(rooted);
    static GRegex* duration;
    if (duration == NULL) duration = g_regex_new("[0-9]+(\\.[0-9])? s\\b|[0-9]+ min [0-9]+ s", 0, 0, NULL);
    gchar* out = g_regex_replace_literal(duration, joined, -1, 0, "<time>", 0, NULL);
    g_free(joined);
    return out;
}

static void note(const gchar* what, const gchar* path) {
    gchar* m = masked(path);
    g_string_append_printf(events, "[%s %s]", what, m);
    g_free(m);
}

EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index);
EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index) {
    (void)app;
    gchar* l = g_strdup_printf("open %d %d", line, index);
    note(l, path);
    g_free(l);
    return NULL;
}

void __wrap_editor_remove_page(AppData* app, GtkWidget* child);
void __wrap_editor_remove_page(AppData* app, GtkWidget* child) {
    (void)app;
    g_string_append(events, "[editor remove]");
    GtkWidget* nb = gtk_widget_get_ancestor(child, GTK_TYPE_NOTEBOOK);
    if (nb != NULL) gtk_notebook_remove_page(GTK_NOTEBOOK(nb), gtk_notebook_page_num(GTK_NOTEBOOK(nb), child));
}

gboolean __wrap_editor_move_page_direction(AppData* app, GtkWidget* child, gint dir);
gboolean __wrap_editor_move_page_direction(AppData* app, GtkWidget* child, gint dir) {
    g_string_append_printf(events, "[editor move %d: %d]", dir, move_ok);
    if (!move_ok) return FALSE;
    GtkWidget* label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(app->notebook), child);
    if (label != NULL) g_object_ref(label);
    g_object_ref(child);
    gtk_notebook_remove_page(GTK_NOTEBOOK(app->notebook), gtk_notebook_page_num(GTK_NOTEBOOK(app->notebook), child));
    gtk_notebook_append_page(GTK_NOTEBOOK(world->editor), child, label);
    g_object_unref(child);
    if (label != NULL) g_object_unref(label);
    return TRUE;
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

static void on_event(AppData* app, const gchar* name) {
    (void)app;
    g_string_append_printf(events, "[%s]", name);
}
static void on_chrome(AppData* app) { on_event(app, "chrome"); }
static void on_layout(AppData* app) { on_event(app, "layout"); }
static void on_bookmark(AppData* app) { on_event(app, "bookmark"); }
static void on_preview(AppData* app) {
    note("preview", app->preview_request_path);
}

/* The tree searched: the same on both sides, under the side's own root */
static void write_bytes(const gchar* rel, const gchar* text, gssize len, gint days_ago) {
    gchar* p = g_build_filename(world->root, rel, NULL);
    gchar* d = g_path_get_dirname(p);
    g_mkdir_with_parents(d, 0700);
    g_file_set_contents(p, text, len, NULL);
    struct utimbuf t;
    t.actime = t.modtime = world->base_time - (time_t)days_ago * 86400;
    utime(p, &t);
    g_free(d);
    g_free(p);
}

/* GTK's debug messages of its rendering (a symbolic icon drawn with a mask)
 * come at the frames' own times; widget_dump() reading a box laid out by
 * its own layout manager (the charts' histogram) complains once per dump,
 * and the waits dump as many times as they need: left out of what is
 * compared */
static void drop_debug_log(void) {
    static GRegex* debug;
    if (debug == NULL) {
        debug = g_regex_new("\\[log 128 [^\\]]*\\]|\\[log 8 gtk_(box_layout_get_(homogeneous|spacing)|orientable_get_"
                            "orientation): assertion [^\\]]*\\]",
                            0, 0, NULL);
    }
    gchar* kept = g_regex_replace_literal(debug, gtk_side_log->str, -1, 0, "", 0, NULL);
    g_string_assign(gtk_side_log, kept);
    g_free(kept);
}

static void dir_time(const gchar* rel) {
    gchar* p = g_build_filename(world->root, rel, NULL);
    struct utimbuf t;
    t.actime = t.modtime = world->base_time - 86400;
    utime(p, &t);
    g_free(p);
}

static void write_file(const gchar* rel, const gchar* text, gint days_ago) {
    write_bytes(rel, text, -1, days_ago);
}

static void make_tree(void) {
    write_file("a.txt", "hello\n", 0);
    write_file("b.c", "int hello_world;\n", 3);
    write_file("README.md", "# Hello\nworld\n", 10);
    write_file(".hidden.txt", "hello\n", 1);
    write_bytes("big.bin", "\x01\x02hello\x00\x03", 9, 40); /* binary: skipped by a content search */
    write_file("sub/c.txt", "hello world\n", 400);
    write_file("sub/editor_vim.c", "/* edit vim */\n", 2);
    write_file("sub/IMG_0001.jpg", "jpg", 20);
    write_file("sub/deep/d.h", "#define HELLO 1\n", 5);
    write_file("sub/deep/x.md", "xyz\n", 0);
    write_file("node_modules/m.js", "hello\n", 0);
    gchar* big = g_strnfill(3000, 'h');
    write_file("sub/large.txt", big, 8);
    g_free(big);
    /* the folders' times too (their files written: now) */
    /* a folder that cannot be read: unreadable, or "cannot be read" searched */
    gchar* locked = g_build_filename(world->root, "locked", NULL);
    g_mkdir(locked, 0700);
    static const gchar* const DIRS[] = {"sub/deep", "sub", "node_modules", "locked", ""};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) dir_time(DIRS[i]);
    g_chmod(locked, 0);
    g_free(locked);
}

static const gchar* const NAMES[] = {"", "a", "txt", "*.c", "IMG_????.jpg", "sub", "x?z", "  ", "README", "e", " c "};
static const gchar* const EXTS[] = {"", "c", "txt, md", "C,H", "jpg", " md "};
static const gchar* const CONTENTS[] = {"", "hello", "HELLO", "hel+o", "(", "edvim", "wor", "[a-", "world"};
static const gchar* const SIZES[] = {"", "10", "1k", "abc", "2G", "0", "-1", "100", " 2k "};
static const gchar* const DATES[] = {"", "7d", "1y", "today", "yesterday", "2026-01-01", "soon", "2d", "30d", "2w"};
/* the second date: a day includes its files (changed an hour ago, or days ago) */
static const gchar* const BEFORES[] = {"", "today", "today", "today", "yesterday", "2d", "soon", "3d"};
static const gchar* const EXCLUDES[] = {"", "sub", "sub/", "/sub/deep", ".git, node_modules", "deep/"};
static const gchar* const DEPTHS[] = {"", "1", "2", "0", "x", " 3 ", "10001", "10000", "2x", "1 2"};

enum { F_FOLDER, F_NAME, F_EXT, F_CONTENT, F_MIN, F_MAX, F_AFTER, F_BEFORE, F_EXCLUDE, F_DEPTH, F_COUNT };

static GtkWidget* page(void) {
    return world->app->deep_search_page;
}

static GtkWidget* field(gint f) {
    return page() != NULL ? widget_dump_nth(page(), GTK_TYPE_ENTRY, f) : NULL;
}

static GtkWidget* by_tip(GtkWidget* w, const gchar* tip) {
    if (w == NULL) return NULL;
    if (g_strcmp0(gtk_widget_get_tooltip_text(w), tip) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = by_tip(c, tip);
        if (f != NULL) return f;
    }
    return NULL;
}

static gchar* folder_value(void) {
    switch (gtk_side_pick(12)) {
    case 0: return g_strdup("");
    case 1: return g_strdup("/no/such/folder");
    case 2: return g_strdup("~");
    case 3: return g_strdup_printf("  %s/sub ", world->root);
    case 4: return g_strdup_printf("%s/sub/deep/", world->root);
    case 5: return g_strdup_printf("%s/a.txt", world->root);
    case 6: return g_strdup("~/x");
    case 7: return g_strdup_printf("%s/locked", world->root);
    case 8: return g_strdup_printf("  %s", world->root);
    default: return g_strdup(world->root);
    }
}

static gchar* value_for(gint f) {
    switch (f) {
    case F_FOLDER: return folder_value();
    case F_NAME: return g_strdup(GTK_SIDE_SOME(NAMES));
    case F_EXT: return g_strdup(GTK_SIDE_SOME(EXTS));
    case F_CONTENT: return g_strdup(GTK_SIDE_SOME(CONTENTS));
    case F_MIN:
    case F_MAX: return g_strdup(GTK_SIDE_SOME(SIZES));
    case F_AFTER: return g_strdup(GTK_SIDE_SOME(DATES));
    case F_BEFORE: return g_strdup(GTK_SIDE_SOME(BEFORES));
    case F_EXCLUDE: return g_strdup(GTK_SIDE_SOME(EXCLUDES));
    default: return g_strdup(GTK_SIDE_SOME(DEPTHS));
    }
}

static const gchar* focus_name(void) {
    GtkWidget* f = gtk_root_get_focus(GTK_ROOT(world->win));
    if (f == NULL) return "none";
    for (gint i = 0; i < F_COUNT && page() != NULL; i++) {
        GtkWidget* e = field(i);
        if (e != NULL && (f == e || gtk_widget_is_ancestor(f, e))) {
            static gchar name[16];
            g_snprintf(name, sizeof name, "field %d", i);
            return name;
        }
    }
    if (page() != NULL && gtk_widget_is_ancestor(f, page())) return G_OBJECT_TYPE_NAME(f);
    if (f == world->elsewhere) return "elsewhere";
    return "other";
}

static gint nb_index(GtkWidget* nb, GtkWidget* p) {
    return p != NULL ? gtk_notebook_page_num(GTK_NOTEBOOK(nb), p) : -2;
}

static gchar* state_of(gpointer data) {
    (void)data;
    AppData* app = world->app;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "events %s\npage %d in preview %d in editor %d; current %d %d; viewer %d; focus %s\n",
                           events->str, page() != NULL, nb_index(app->notebook, page()), nb_index(world->editor, page()),
                           gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)),
                           gtk_notebook_get_current_page(GTK_NOTEBOOK(world->editor)),
                           gtk_widget_get_visible(app->viewer_box), focus_name());
    for (gint i = 0; i < 2; i++) {
        g_string_append_printf(s, "ws %d: page %d first %d\n", i, app->workspaces[i].deep_search_page != NULL,
                               app->workspaces[i].editor_first);
    }
    /* the pages put aside are dumped too */
    GtkWidget* p = page();
    for (gint i = 0; i < 2 && p == NULL; i++) p = app->workspaces[i].deep_search_page;
    if (p != NULL) {
        /* the drop-downs' choices (not in the dump) */
        for (gint i = 0; i < 2; i++) {
            GtkWidget* d = widget_dump_nth(p, GTK_TYPE_DROP_DOWN, i);
            if (d != NULL) g_string_append_printf(s, "drop down %d: %u\n", i, gtk_drop_down_get_selected(GTK_DROP_DOWN(d)));
        }
        gchar* d = widget_dump(p);
        gchar* m = masked(d);
        g_string_append(s, m);
        g_free(m);
        g_free(d);
    }
    return g_string_free(s, FALSE);
}

/* The page's label with the CSS class css */
static GtkWidget* labelled(GtkWidget* p, const gchar* css) {
    GtkWidget* l = NULL;
    for (gint i = 0; (l = widget_dump_nth(p, GTK_TYPE_LABEL, i)) != NULL; i++) {
        if (gtk_widget_has_css_class(l, css)) return l;
    }
    return NULL;
}

/* Right after a search may have started, before the main loop runs again
 * (its end comes through it): the buttons, the status, the folder line */
static void started(GString* r) {
    GtkWidget* p = page();
    if (p == NULL) return;
    GtkWidget* stop = by_tip(p, "Stop the Search (Escape)");
    GtkWidget* go = by_tip(p, "Search (Enter / F5)");
    GtkWidget* status = labelled(p, "ds-status");
    GtkWidget* current = labelled(p, "ds-current");
    g_string_append_printf(r, " started: stop %d search %d status[%s] current %d", gtk_widget_get_visible(stop),
                           gtk_widget_get_visible(go), status != NULL ? gtk_label_get_text(GTK_LABEL(status)) : "-",
                           current != NULL && gtk_widget_get_visible(current));
}

/* A search started: to its end (5 s at most), then still */
static void wait_search(void) {
    for (gint k = 0; k < 2; k++) {
        GtkWidget* p = page();
        for (gint i = 0; i < 2 && p == NULL; i++) p = world->app->workspaces[i].deep_search_page;
        GtkWidget* stop = by_tip(p, "Stop the Search (Escape)");
        gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
        while (stop != NULL && gtk_widget_get_visible(stop) && g_get_monotonic_time() < end) {
            if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
        }
        gtk_side_settle(world->win);
    }
}

static gboolean page_key(guint keyval, GdkModifierType state) {
    if (page() == NULL) return FALSE;
    GListModel* ctl = gtk_widget_observe_controllers(page());
    GtkEventController* keys = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) keys = c;
        g_object_unref(c);
    }
    g_object_unref(ctl);
    gboolean handled = FALSE;
    if (keys != NULL) g_signal_emit_by_name(keys, "key-pressed", keyval, 0, state, &handled);
    return handled;
}

static void dump_saved(GString* r, const SavedDeepSearch* s) {
    gchar* folder = masked(s->folder);
    g_string_append_printf(r, " folder %s current %d name %s ext %s family %d content %s opts %d%d%d%d kind %d size %s-%s "
                           "dates %s-%s exclude %s depth %s hidden %d onefs %d",
                           folder, s->use_current_folder, s->name ? s->name : "-", s->extensions ? s->extensions : "-",
                           s->family, s->content ? s->content : "-", s->content_opts.match_case,
                           s->content_opts.whole_word, s->content_opts.regex, s->content_opts.fuzzy, s->kind,
                           s->min_size ? s->min_size : "-", s->max_size ? s->max_size : "-", s->after ? s->after : "-",
                           s->before ? s->before : "-", s->exclude ? s->exclude : "-", s->depth ? s->depth : "-",
                           s->hidden, s->one_filesystem);
    g_free(folder);
}

static gchar* maybe(const gchar* const* list, gint n) {
    return gtk_side_pick(3) == 0 ? NULL : g_strdup(list[gtk_side_pick(n)]);
}

static void gesture_emit(GtkWidget* w, guint button, const gchar* signal) {
    if (w == NULL) return;
    GListModel* ctl = gtk_widget_observe_controllers(w);
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c) && (button == 0 || gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button)) {
            g_signal_emit_by_name(c, signal, 1, 1.0, 1.0);
            g_object_unref(c);
            break;
        }
        g_object_unref(c);
    }
    g_object_unref(ctl);
}

static void step(GString* r, gint what) {
    AppData* app = world->app;
    switch (what) {
    case 0:
    case 1: {
        gint k = gtk_side_pick(6);
        gchar* path = k == 0 ? NULL : k == 1 ? g_strdup("/no/such") : k == 2 ? g_strdup_printf("%s/sub", world->root)
                                                                             : g_strdup(world->root);
        CALL(deep_search_tab_show)(app, path);
        note("show", path);
        g_string_append(r, events->str);
        g_string_truncate(events, 0);
        g_free(path);
        break;
    }
    case 2:
        g_string_append_printf(r, "open %d", CALL(deep_search_tab_open)(gtk_side_pick(10) == 0 ? NULL : app) != NULL);
        break;
    case 3:
        CALL(deep_search_tab_close)(gtk_side_pick(10) == 0 ? NULL : app);
        g_string_append(r, "close");
        break;
    case 4: {
        gint cur = gtk_side_pick(3);
        if (cur == 0) gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
        if (gtk_side_pick(2)) gtk_widget_grab_focus(world->elsewhere);
        else if (field(1) != NULL) gtk_widget_grab_focus(field(1));
        gtk_side_settle(world->win);
        g_string_append_printf(r, "close shown (%d): %d", cur, CALL(deep_search_tab_close_shown)(gtk_side_pick(12) == 0 ? NULL : app));
        break;
    }
    case 5:
    case 6:
    case 7:
    case 8: {
        gint f = gtk_side_pick(3) == 0 ? F_FOLDER : gtk_side_pick(F_COUNT);
        gchar* v = value_for(f);
        if (field(f) != NULL) gtk_editable_set_text(GTK_EDITABLE(field(f)), v);
        gchar* m = masked(v);
        g_string_append_printf(r, "field %d [%s]", f, m);
        g_free(m);
        g_free(v);
        break;
    }
    case 9: {
        static const guint KEYS[] = {GDK_KEY_m, GDK_KEY_w, GDK_KEY_r, GDK_KEY_l, GDK_KEY_R, GDK_KEY_L, GDK_KEY_x};
        gboolean pair = gtk_side_pick(3) == 0; /* letters in order, then whole word (taken) */
        for (gint n = pair ? 2 : 1 + gtk_side_pick(3); n > 0; n--) {
            guint key = pair ? (n == 2 ? GDK_KEY_l : GDK_KEY_w) : KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
            GdkModifierType mods = gtk_side_pick(6) == 0 ? GDK_ALT_MASK | GDK_SHIFT_MASK : GDK_ALT_MASK;
            g_string_append_printf(r, "alt key %u %d: %d; ", key, mods, page_key(key, mods));
        }
        break;
    }
    case 10: {
        gint opt = gtk_side_pick(4);
        GtkWidget* b = page() != NULL ? widget_dump_nth(page(), GTK_TYPE_TOGGLE_BUTTON, opt) : NULL;
        if (b != NULL && !GTK_IS_CHECK_BUTTON(b)) gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(b), !gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(b)));
        g_string_append_printf(r, "option %d", opt);
        break;
    }
    case 11: {
        gint which = gtk_side_pick(2);
        guint sel = which == 0 ? (guint)gtk_side_pick(FILE_FAMILY_OTHER + 1) : (guint)gtk_side_pick(3);
        GtkWidget* d = page() != NULL ? widget_dump_nth(page(), GTK_TYPE_DROP_DOWN, which) : NULL;
        if (d != NULL) gtk_drop_down_set_selected(GTK_DROP_DOWN(d), sel);
        g_string_append_printf(r, "drop down %d: %u", which, sel);
        break;
    }
    case 12: {
        gint which = gtk_side_pick(2);
        GtkWidget* c = page() != NULL ? widget_dump_nth(page(), GTK_TYPE_CHECK_BUTTON, which) : NULL;
        if (c != NULL) gtk_check_button_set_active(GTK_CHECK_BUTTON(c), !gtk_check_button_get_active(GTK_CHECK_BUTTON(c)));
        g_string_append_printf(r, "check %d", which);
        break;
    }
    case 13:
    case 14:
    case 15: {
        gint f = gtk_side_pick(F_COUNT);
        if (field(f) != NULL) g_signal_emit_by_name(field(f), "activate");
        g_string_append_printf(r, "enter in %d", f);
        started(r);
        wait_search();
        break;
    }
    case 16: {
        static const guint KEYS[] = {GDK_KEY_F5, GDK_KEY_Escape, GDK_KEY_Down, GDK_KEY_KP_Down, GDK_KEY_a};
        guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
        GdkModifierType mods = gtk_side_pick(4) == 0 ? GDK_CONTROL_MASK : 0;
        if (key == GDK_KEY_Down || key == GDK_KEY_KP_Down) {
            gint where = gtk_side_pick(4);
            if (where < 2 && field(gtk_side_pick(F_COUNT)) != NULL) gtk_widget_grab_focus(field(gtk_side_pick(F_COUNT)));
            else if (where == 2) gtk_widget_grab_focus(world->elsewhere);
        }
        g_string_append_printf(r, "key %u %d: %d", key, mods, page_key(key, mods));
        started(r);
        wait_search();
        break;
    }
    case 17:
    case 18: {
        static const gchar* const TIPS[] = {"Reset the Criteria and the Results", "Search (Enter / F5)",
                                            "Stop the Search (Escape)", "Save Search as Bookmark…",
                                            "Show the Preview on the Right", "Close Deep Search", "Parent Folder",
                                            "Use the Explorer's Folder"};
        gint b = gtk_side_pick(G_N_ELEMENTS(TIPS));
        move_ok = gtk_side_pick(2);
        GtkWidget* w = by_tip(page(), TIPS[b]);
        if (w != NULL && b == 6) {
            /* The parent folder only below the side's tree: above it the
             * other side's tree and the run's own files */
            gchar* below = g_strconcat(world->root, "/", NULL);
            gchar* text = g_strstrip(g_strdup(gtk_editable_get_text(GTK_EDITABLE(field(F_FOLDER)))));
            if (!g_str_has_prefix(text, below)) w = NULL;
            g_free(text);
            g_free(below);
        }
        if (w != NULL) g_signal_emit_by_name(w, "clicked");
        g_string_append_printf(r, "button %d", b);
        started(r);
        wait_search();
        break;
    }
    case 19:
        gesture_emit(field(F_EXT), 0, "pressed");
        g_string_append(r, "press in extensions");
        break;
    case 20:
        if (page() != NULL) {
            GtkWidget* label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(app->notebook), page());
            if (label == NULL) label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(world->editor), page());
            gesture_emit(label, GDK_BUTTON_MIDDLE, "released");
        }
        g_string_append(r, "middle click");
        break;
    case 28:
        /* A name and extensions typed, the fields that can be wrong mostly
         * emptied: a read that succeeds */
        if (page() != NULL) {
            static const gchar* const SPACED[] = {"  ", " c ", "a "};
            gtk_editable_set_text(GTK_EDITABLE(field(F_NAME)), gtk_side_pick(2) ? GTK_SIDE_SOME(SPACED) : GTK_SIDE_SOME(NAMES));
            gtk_editable_set_text(GTK_EDITABLE(field(F_EXT)), GTK_SIDE_SOME(EXTS));
            static const gint WRONG[] = {F_FOLDER, F_CONTENT, F_MIN, F_MAX, F_AFTER, F_BEFORE, F_DEPTH};
            for (guint i = 0; i < G_N_ELEMENTS(WRONG); i++) {
                if (gtk_side_pick(4) != 0) gtk_editable_set_text(GTK_EDITABLE(field(WRONG[i])), "");
            }
        }
        /* fall through */
    case 21: {
        SavedDeepSearch s;
        memset(&s, 0, sizeof s);
        gboolean ok = CALL(deep_search_tab_read_saved)(gtk_side_pick(15) == 0 ? NULL : app, gtk_side_pick(15) == 0 ? NULL : &s);
        g_string_append_printf(r, "read %d", ok);
        if (ok) {
            dump_saved(r, &s);
            saved_deep_search_clear(&s);
        }
        break;
    }
    case 22: {
        SavedDeepSearch s;
        saved_deep_search_init(&s);
        s.use_current_folder = gtk_side_pick(2);
        gint k = gtk_side_pick(4);
        s.folder = k == 0 ? NULL : k == 1 ? g_strdup("") : k == 2 ? g_strdup_printf("%s/sub", world->root) : g_strdup(world->root);
        s.name = maybe(NAMES, G_N_ELEMENTS(NAMES));
        s.extensions = maybe(EXTS, G_N_ELEMENTS(EXTS));
        s.family = gtk_side_pick(FILE_FAMILY_OTHER + 3) - 1;
        s.content = maybe(CONTENTS, G_N_ELEMENTS(CONTENTS));
        s.content_opts.match_case = gtk_side_pick(2);
        s.content_opts.whole_word = gtk_side_pick(2);
        s.content_opts.regex = gtk_side_pick(2);
        s.content_opts.fuzzy = gtk_side_pick(2);
        s.kind = gtk_side_pick(3);
        s.min_size = maybe(SIZES, G_N_ELEMENTS(SIZES));
        s.max_size = maybe(SIZES, G_N_ELEMENTS(SIZES));
        s.after = maybe(DATES, G_N_ELEMENTS(DATES));
        s.before = maybe(DATES, G_N_ELEMENTS(DATES));
        s.exclude = maybe(EXCLUDES, G_N_ELEMENTS(EXCLUDES));
        s.depth = maybe(DEPTHS, G_N_ELEMENTS(DEPTHS));
        s.hidden = gtk_side_pick(2);
        s.one_filesystem = gtk_side_pick(2);
        g_string_append(r, "run saved");
        dump_saved(r, &s);
        CALL(deep_search_tab_run_saved)(gtk_side_pick(15) == 0 ? NULL : app, gtk_side_pick(15) == 0 ? NULL : &s);
        saved_deep_search_clear(&s);
        started(r);
        wait_search();
        break;
    }
    case 23: {
        gint k = gtk_side_pick(4);
        g_free(app->base_dir);
        app->base_dir = k == 0 ? NULL : k == 1 ? g_strdup_printf("%s/sub", world->root) : k == 2 ? g_strdup("") : g_strdup(world->root);
        CALL(deep_search_tab_sync_folder)(gtk_side_pick(10) == 0 ? NULL : app);
        g_string_append_printf(r, "sync folder %d", k);
        break;
    }
    case 24:
    case 25: {
        gint ws = gtk_side_pick(2), how = gtk_side_pick(3);
        app->current_ws = gtk_side_pick(4) == 0 ? 1 - ws : ws;
        VirtualLayout* l = &app->workspaces[ws];
        if (how == 0) CALL(deep_search_tab_workspace_hidden)(app, l);
        else if (how == 1) CALL(deep_search_tab_workspace_shown)(app, l);
        else CALL(deep_search_tab_workspace_removed)(app, l);
        g_string_append_printf(r, "workspace %d %d (current %d)", ws, how, app->current_ws);
        break;
    }
    case 26:
    case 27: {
        /* A chart's keys: the cursor moved, a bar chosen (or chosen again) */
        gint which = gtk_side_pick(2), moves = gtk_side_pick(5);
        GtkWidget* chart = page() != NULL ? widget_dump_nth(page(), GTK_TYPE_DRAWING_AREA, which) : NULL;
        GtkEventController* keys = NULL;
        if (chart != NULL) {
            GListModel* ctl = gtk_widget_observe_controllers(chart);
            for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
                GtkEventController* c = g_list_model_get_item(ctl, i);
                if (GTK_IS_EVENT_CONTROLLER_KEY(c)) keys = c;
                g_object_unref(c);
            }
            g_object_unref(ctl);
        }
        gboolean handled = FALSE;
        if (keys != NULL) {
            if (gtk_side_pick(2)) g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Home, 0, 0, &handled);
            for (gint i = 0; i < moves; i++) g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Right, 0, 0, &handled);
            g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Return, 0, 0, &handled);
        }
        g_string_append_printf(r, "chart %d right %d: %d", which, moves, handled);
        break;
    }
    case 29: {
        /* Beside the preview, the move allowed: in the editor panel */
        move_ok = TRUE;
        GtkWidget* w = by_tip(page(), "Show the Preview on the Right");
        if (w != NULL) g_signal_emit_by_name(w, "clicked");
        g_string_append(r, "beside");
        break;
    }
    case 30: {
        /* Down with the focus out of the fields (a button of the page, or
         * out of the page) */
        GtkWidget* button = by_tip(page(), "Reset the Criteria and the Results");
        if (button != NULL && gtk_side_pick(2)) gtk_widget_grab_focus(button);
        else gtk_widget_grab_focus(world->elsewhere);
        g_string_append_printf(r, "down out of the fields: %d", page_key(GDK_KEY_Down, 0));
        break;
    }
    case 31: {
        /* A workspace left and come back to */
        VirtualLayout* l = &app->workspaces[app->current_ws];
        CALL(deep_search_tab_workspace_hidden)(app, l);
        gtk_side_settle(world->win);
        CALL(deep_search_tab_workspace_shown)(app, l);
        g_string_append(r, "workspace round trip");
        break;
    }
    case 32: {
        /* A field set, Enter; then emptied (the error fixed), Enter */
        static const gint FIELDS[] = {F_MIN, F_MAX, F_AFTER, F_BEFORE, F_DEPTH, F_CONTENT, F_FOLDER};
        gint f = FIELDS[gtk_side_pick(G_N_ELEMENTS(FIELDS))];
        if (field(f) == NULL) {
            g_string_append(r, "fix: no page");
            break;
        }
        gchar* v = value_for(f);
        gtk_editable_set_text(GTK_EDITABLE(field(f)), v);
        g_signal_emit_by_name(field(F_NAME), "activate");
        gchar* m = masked(v);
        g_string_append_printf(r, "fix %d [%s]", f, m);
        g_free(m);
        g_free(v);
        started(r);
        wait_search();
        if (gtk_side_pick(2) && page() != NULL) {
            gtk_editable_set_text(GTK_EDITABLE(field(f)), f == F_FOLDER ? world->root : "");
            g_signal_emit_by_name(field(F_NAME), "activate");
            g_string_append(r, " emptied");
            started(r);
            wait_search();
        }
        break;
    }
    case 33: {
        /* The parent of a folder typed with spaces around */
        gchar* v = g_strdup_printf("  %s/sub%s ", world->root, gtk_side_pick(2) ? "/deep" : "");
        GtkWidget* w = by_tip(page(), "Parent Folder");
        if (w != NULL) {
            gtk_editable_set_text(GTK_EDITABLE(field(F_FOLDER)), v);
            g_signal_emit_by_name(w, "clicked");
        }
        g_string_append(r, "parent of spaced");
        g_free(v);
        break;
    }
    default:
        gtk_widget_set_visible(app->viewer_box, !gtk_widget_get_visible(app->viewer_box));
        g_string_append(r, "viewer box toggled");
        break;
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    gchar* root = g_strdup_printf("%s/side%d-tree", gtk_side_dir, gtk_side_me);
    World w = {0};
    world = &w;
    w.root = root;
    gint64 now = g_get_real_time() / G_USEC_PER_SEC;
    w.base_time = (time_t)(now - now % 3600 - 1800); /* half past: never midnight */
    make_tree();
    for (guint round = 0; round < rounds; round++) {
        AppData* app = w.app = g_new0(AppData, 1);
        app->num_workspaces = 2;
        app->current_ws = 0;
        gint b = gtk_side_pick(3);
        app->base_dir = b == 0 ? NULL : b == 1 ? g_strdup_printf("%s/sub", root) : g_strdup(root);
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->viewer_box, TRUE);
        app->notebook = gtk_notebook_new();
        gtk_widget_set_vexpand(app->notebook, TRUE);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
        if (gtk_side_pick(2)) {
            app->help_page = gtk_label_new("help");
            gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->help_page, gtk_label_new("Help"));
        }
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("other"), gtk_label_new("Other"));
        w.editor = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(w.editor), gtk_label_new("file"), gtk_label_new("File"));
        w.elsewhere = gtk_button_new_with_label("elsewhere");
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_append(GTK_BOX(box), w.elsewhere);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        gtk_box_append(GTK_BOX(box), w.editor);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1100, 700);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        app->window = GTK_WINDOW(w.win);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_layout);
        app_events_subscribe(app, APP_EVENT_SAVE_SEARCH_BOOKMARK, on_bookmark);
        app_events_subscribe(app, APP_EVENT_PREVIEW_PATH, on_preview);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, NULL);
        gtk_side_wait(w.win, 100);
        /* Most rounds start with the tab shown */
        if (gtk_side_pick(4) != 0) CALL(deep_search_tab_show)(app, root);
        gtk_side_settle(w.win);
        gchar* st = state_of(NULL);
        gchar* label = g_strdup_printf("round %u build (base %d)", round, b);
        drop_debug_log();
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        g_string_truncate(events, 0);
        gint steps = 5 + gtk_side_pick(30);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(35);
            GString* r = g_string_new(NULL);
            g_string_append_printf(r, "step %d: ", what);
            step(r, what);
            gtk_side_settle(w.win);
            g_string_append_c(r, '\n');
            st = state_of(NULL);
            g_string_append(r, st);
            g_free(st);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            drop_debug_log();
            gtk_side_record(label, r->str);
            g_free(label);
            g_string_free(r, TRUE);
            g_string_truncate(events, 0);
        }
        gtk_side_set_state(NULL, NULL);
        /* The tab closed, the pages aside dropped, then the window */
        CALL(deep_search_tab_close)(app);
        for (gint i = 0; i < 2; i++) CALL(deep_search_tab_workspace_removed)(app, &app->workspaces[i]);
        gtk_side_wait(NULL, 30);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        app_events_free(app);
        g_free(app->base_dir);
        g_free(app);
        g_string_truncate(events, 0);
    }
    gchar* locked = g_build_filename(root, "locked", NULL);
    g_chmod(locked, 0700);
    g_free(locked);
    gtk_side_remove_tree(root);
    g_free(root);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "deep_search_tab", run);
}

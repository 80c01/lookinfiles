/* Differential test of disk_usage_tab (tools/rust_difftest.sh
 * src/diskuse/disk_usage_tab.c, EXTRA_LDFLAGS: --wrap of
 * gtk_tooltip_set_text, remote_path_display, git_tab_page and
 * reveal_path_in_tree), on the frame of gtk_side.h and disk_usage_side.h.
 *
 * Each side writes the same random folders under its own run folder
 * (DIFF_DIR/files<k>, "@" in what is compared): files of random sizes and
 * ages, names a Deep Search pattern cannot hold (a comma, a wildcard),
 * folders below folders. The window: a notebook (app->notebook) in the
 * preview box (hidden at times), with or without the Git tab (what
 * git_tab_page() answers), the result pages, the help and the system
 * monitor pages; a field for the explorer (app->tree_view); three
 * workspaces. remote_path_display() writes "disp:<path>", reveal_path_in_
 * tree() is logged, the events (chrome, layout, Deep Search with its
 * request) are logged, app_notice()'s message read.
 *
 * Random steps: the tab shown on a folder (the same or another, or a file,
 * or a folder gone); a key on the page (F5, Escape, v, others, with
 * modifiers); a header button clicked (up, read again, include, stop,
 * close); a key on the list (Enter, Right, Left, Backspace) or a row
 * activated (then the way up at times); a right click on a row then an
 * item of its menu (open, reveal, copy, exclude); a button of the
 * statistics (a file, a group, a git mode); a group of a histogram; a
 * middle click on the tab label; the current page closed (Ctrl+W, the tab
 * current or not); a workspace hidden, shown or removed; the window
 * resized. After each step the reading is waited for (the stop button
 * hidden), and the paneds are placed at half before each record (see
 * place_paneds(); their positions, set there, not compared: the
 * module's placement is in its unit test). Compared: the page's widget
 * tree (durations masked; GTK's pan gesture and hover state and the
 * inside of the progress bar left out), the row selected in the list,
 * the notebook's pages and the current one, app->disk_usage_page and the
 * workspaces', the progress bar's visibility, the calls; every message
 * logged but GTK's debug ones and the criticals of a box dumped while it
 * goes (see record()).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "diskuse/disk_usage_tab.h"
#include "core/app_events.h"
#include "core/remote_path.h"
#include "explorer/file_list.h"
#include "git/git_tab.h"
#include "disk_usage_side.h"

#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>
#include <utime.h>

void c_disk_usage_tab_show(AppData* app, const gchar* path);
gboolean c_disk_usage_tab_close_shown(AppData* app);
void c_disk_usage_tab_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_disk_usage_tab_workspace_shown(AppData* app, VirtualLayout* ws);
void c_disk_usage_tab_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;
static gchar* side_dir;
static GtkWidget* git_page; /* what git_tab_page() answers */

gchar* __wrap_remote_path_display(AppData* app, const gchar* path);
gchar* __wrap_remote_path_display(AppData* app, const gchar* path) {
    (void)app;
    return g_strdup_printf("disp:%s", path);
}

GtkWidget* __wrap_git_tab_page(AppData* app);
GtkWidget* __wrap_git_tab_page(AppData* app) {
    (void)app;
    return git_page;
}

void __wrap_reveal_path_in_tree(AppData* app, const gchar* path);
void __wrap_reveal_path_in_tree(AppData* app, const gchar* path) {
    (void)app;
    g_string_append_printf(calls, "[reveal %s]", path);
}

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(calls, "[chrome]");
}

static void on_rebuilt(AppData* app) {
    (void)app;
    g_string_append(calls, "[rebuilt]");
    app_layout_release(app);
}

static void on_deep_search(AppData* app) {
    const DeepSearchRequest* r = app->deep_search_request;
    g_string_append_printf(calls, "[search folder %s ext %s min %s max %s after %s before %s exclude %s]", r->folder,
                           r->extensions ? r->extensions : "-", r->min_size ? r->min_size : "-",
                           r->max_size ? r->max_size : "-", r->after ? r->after : "-", r->before ? r->before : "-",
                           r->exclude ? r->exclude : "-");
}

/* text with side_dir as "@" and the durations as "T" */
static gchar* masked(const gchar* text) {
    gchar** parts = g_strsplit(text != NULL ? text : "(null)", side_dir, -1);
    gchar* joined = g_strjoinv("@", parts);
    g_strfreev(parts);
    static GRegex* re;
    if (re == NULL) re = g_regex_new("[0-9]+\\.[0-9] s|[0-9]+ min [0-9]+ s", 0, 0, NULL);
    gchar* out = g_regex_replace_literal(re, joined, -1, 0, "T", 0, NULL);
    g_free(joined);
    /* GTK's own: the pan gesture of a scrolled window on when one way only
     * scrolls, the scrollbar under the pointer */
    static GRegex* gtk_own;
    if (gtk_own == NULL) gtk_own = g_regex_new("GtkGesturePan/[0-9]| \\.hovering", 0, 0, NULL);
    gchar* plain = g_regex_replace_literal(gtk_own, out, -1, 0, "", 0, NULL);
    g_free(out);
    return plain;
}

/* The folders */

static gint64 base_time;

static void write_file(const gchar* path, gint64 size, gint days) {
    gint fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) return;
    if (size > 0 && ftruncate(fd, size) != 0) g_printerr("not sized\n");
    close(fd);
    struct utimbuf t = {base_time - (gint64)days * 86400, base_time - (gint64)days * 86400};
    utime(path, &t);
}

static void fill_dir(const gchar* dir, gint depth) {
    static const gchar* const NAMES[] = {"a.c", "photo.JPG", "movie.mp4", "a,b.txt", "x*y.c", "q?.h", "README",
                                         ".hidden", "日本.txt", "song.flac"};
    static const gint64 SIZES[] = {0, 10, 4000, 300000, 5000000, 2000000000LL};
    static const gint DAYS[] = {0, 3, 15, 100, 700, 2000};
    gint nf = gtk_side_pick(depth == 0 ? 8 : 5);
    for (gint i = 0; i < nf; i++) {
        gchar* name = g_strdup_printf("%d%s", i, GTK_SIDE_SOME(NAMES));
        gchar* path = g_build_filename(dir, name, NULL);
        write_file(path, SIZES[gtk_side_pick(G_N_ELEMENTS(SIZES))] + gtk_side_pick(50),
                   DAYS[gtk_side_pick(G_N_ELEMENTS(DAYS))]);
        g_free(path);
        g_free(name);
    }
    static const gchar* const DIRS[] = {"src", "build", "日本", "a,b", "w*", "deep"};
    gint nd = depth >= 3 ? 0 : gtk_side_pick(depth == 0 ? 5 : 3);
    for (gint i = 0; i < nd; i++) {
        gchar* name = g_strdup_printf("%s%d", GTK_SIDE_SOME(DIRS), i);
        gchar* sub = g_build_filename(dir, name, NULL);
        g_mkdir(sub, 0755);
        fill_dir(sub, depth + 1);
        g_free(sub);
        g_free(name);
    }
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* nb;
    GtkWidget* viewer;
    gchar* roots[3];
    guint serial;
} World;

static GtkWidget* page_of(World* w) {
    return w->app->disk_usage_page;
}

/* The page of a workspace or the app's */
static GtkWidget* any_page(World* w) {
    if (w->app->disk_usage_page != NULL) return w->app->disk_usage_page;
    for (gint i = 0; i < 3; i++) {
        if (w->app->workspaces[i].disk_usage_page != NULL) return w->app->workspaces[i].disk_usage_page;
    }
    return NULL;
}

/* The header's buttons: up, read again, include, stop, close */
static GtkWidget* header_button(GtkWidget* page, gint k) {
    GtkWidget* bar = gtk_widget_get_first_child(page);
    gint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(bar); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_BUTTON(c) && n++ == k) return c;
    }
    return NULL;
}

static GtkWidget* progress_of(GtkWidget* page) {
    return widget_dump_nth(page, GTK_TYPE_PROGRESS_BAR, 0);
}

static gboolean reading(World* w) {
    GtkWidget* page = any_page(w);
    return page != NULL && gtk_widget_get_visible(header_button(page, 3));
}

/* The paneds placed again: the module places them the first time they have
 * a size, and that size follows the content of the moment (the reading's
 * progress, the frames drawn under load: the machine's timing); placed
 * here at half the same way on both sides (the module's placement is in
 * its unit test) */
static gchar* paned_sizes(GtkWidget* page) {
    GString* s = g_string_new(gtk_widget_get_mapped(page) ? "mapped" : "unmapped");
    for (gint i = 0, n = widget_dump_count(page, GTK_TYPE_PANED); i < n; i++) {
        gint max = 0;
        g_object_get(widget_dump_nth(page, GTK_TYPE_PANED, i), "max-position", &max, NULL);
        g_string_append_printf(s, " %d", max);
    }
    return g_string_free(s, FALSE);
}

static void place_paneds(World* w) {
    GtkWidget* page = any_page(w);
    if (page == NULL) return;
    /* Mapped and sized: the same 3 frames in a row (3 s at most) */
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    gchar* last = NULL;
    gint same = 0;
    while (g_get_monotonic_time() < end) {
        widget_dump_frames(w->win, 1);
        while (g_main_context_iteration(NULL, FALSE)) {}
        gchar* now = paned_sizes(page);
        same = last != NULL && strcmp(now, last) == 0 ? same + 1 : 0;
        g_free(last);
        last = now;
        if (same >= 3 && g_str_has_prefix(now, "mapped")) break;
    }
    g_free(last);
    if (!gtk_widget_get_mapped(page)) return;
    for (gint i = 0, n = widget_dump_count(page, GTK_TYPE_PANED); i < n; i++) {
        GtkWidget* p = widget_dump_nth(page, GTK_TYPE_PANED, i);
        gint max = 0;
        g_object_get(p, "max-position", &max, NULL);
        gtk_paned_set_position(GTK_PANED(p), max / 2);
    }
}

/* Wait for the reading (30 s at most: a loaded machine) */
static void wait_read(World* w) {
    gint64 end = g_get_monotonic_time() + 30 * G_USEC_PER_SEC;
    while (reading(w) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    gtk_side_wait(w->win, 30);
    place_paneds(w);
    gtk_side_wait(w->win, 30);
}

static void cells_of(GtkWidget* w, GPtrArray* out);

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkNotebook* nb = GTK_NOTEBOOK(w->nb);
    g_string_append_printf(s, "pages %d current %d du %d", gtk_notebook_get_n_pages(nb),
                           gtk_notebook_get_current_page(nb),
                           page_of(w) != NULL ? gtk_notebook_page_num(nb, page_of(w)) : -2);
    for (gint i = 0; i < 3; i++) g_string_append_printf(s, " ws%d %d", i, w->app->workspaces[i].disk_usage_page != NULL);
    g_string_append_printf(s, " viewer %d\n", gtk_widget_get_visible(w->viewer));
    GtkWidget* page = any_page(w);
    if (page != NULL) {
        g_string_append_printf(s, "reading %d progress %d\n", reading(w), gtk_widget_get_visible(progress_of(page)));
        /* The title, the status, the folder shown */
        GtkWidget* title = gtk_widget_get_next_sibling(gtk_widget_get_first_child(gtk_widget_get_first_child(page)));
        GtkWidget* status = gtk_widget_get_next_sibling(progress_of(page));
        GtkWidget* labels[] = {title, status, gtk_widget_get_next_sibling(status)};
        for (gint i = 0; i < 3; i++) g_string_append_printf(s, "label %s\n", gtk_label_get_text(GTK_LABEL(labels[i])));
        /* For the waits: the layout done (paneds placed, rows made) */
        gint n = widget_dump_count(page, GTK_TYPE_PANED);
        for (gint i = 0; i < n; i++) {
            g_string_append_printf(s, "paned %d ", gtk_paned_get_position(GTK_PANED(widget_dump_nth(page, GTK_TYPE_PANED, i))));
        }
        GPtrArray* cells = g_ptr_array_new();
        cells_of(page, cells);
        g_string_append_printf(s, "cells %u", cells->len);
        GtkWidget* view = widget_dump_nth(page, GTK_TYPE_COLUMN_VIEW, 0);
        GtkSelectionModel* model = view != NULL ? gtk_column_view_get_model(GTK_COLUMN_VIEW(view)) : NULL;
        if (GTK_IS_SINGLE_SELECTION(model)) {
            g_string_append_printf(s, " row %u", gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(model)));
        }
        g_string_append_c(s, '\n');
        g_ptr_array_unref(cells);
    }
    gchar* out = masked(s->str);
    g_string_free(s, TRUE);
    return out;
}

/* The progress bar's inside left out (its text, the trough empty or
 * pulsing): the last tick of the reading shown before it ended, the
 * machine's timing; the bar itself is hidden once read */
static gchar* without_progress(const gchar* dump) {
    gchar** lines = g_strsplit(dump, "\n", -1);
    GString* out = g_string_new(NULL);
    gint bar_indent = -1;
    for (gint i = 0; lines[i] != NULL; i++) {
        gint indent = (gint)strspn(lines[i], " ");
        if (bar_indent >= 0 && indent <= bar_indent) bar_indent = -1;
        if (bar_indent >= 0) continue;
        if (strncmp(lines[i] + indent, "GtkProgressBar", 14) == 0) bar_indent = indent;
        if (i > 0) g_string_append_c(out, '\n');
        g_string_append(out, lines[i]);
    }
    g_strfreev(lines);
    return g_string_free(out, FALSE);
}

static void record(World* w, const gchar* label, GString* s) {
    /* The paneds at half of what they have now (see place_paneds()), the
     * layout then settled */
    place_paneds(w);
    gtk_side_settle_for(w->win, 1500);
    gchar* st = state(w);
    /* The paneds' positions are the harness's (see place_paneds()) */
    static GRegex* paned_re;
    if (paned_re == NULL) paned_re = g_regex_new("paned -?[0-9]+ ", 0, 0, NULL);
    gchar* st_out = g_regex_replace_literal(paned_re, st, -1, 0, "", 0, NULL);
    g_string_append(s, st_out);
    g_free(st_out);
    g_free(st);
    GtkWidget* page = any_page(w);
    if (page != NULL) {
        gchar* full = widget_dump(page);
        gchar* d = without_progress(full);
        g_free(full);
        gchar* m = masked(d);
        g_string_append(s, m);
        g_free(m);
        g_free(d);
    }
    guint serial = 0;
    const gchar* notice = app_notice_get(w->app, NULL, &serial);
    if (serial != w->serial) {
        g_string_append_printf(s, "notice %s\n", notice != NULL ? notice : "(null)");
        w->serial = serial;
    }
    gchar* c = masked(calls->str);
    g_string_append_printf(s, "calls %s\n", c);
    g_free(c);
    g_string_truncate(calls, 0);
    /* Out of the messages: GTK's debug ones (one per frame drawn) and the
     * criticals of a box dumped while it goes (the frames and the moment a
     * popover goes are the machine's timing, on both sides) */
    static GRegex* noise;
    if (noise == NULL) {
        noise = g_regex_new("\\[log 128 [^\\]]*\\]|\\[log 8 (gtk_box_layout_get_[a-z]+|gtk_orientable_get_orientation): "
                            "assertion [^\\]]*\\]", 0, 0, NULL);
    }
    gchar* kept = g_regex_replace_literal(noise, gtk_side_log->str, -1, 0, "", 0, NULL);
    g_string_assign(gtk_side_log, kept);
    g_free(kept);
    gchar* all = masked(s->str);
    gtk_side_record(label, all);
    g_free(all);
    g_string_truncate(s, 0);
}

static void cells_of(GtkWidget* w, GPtrArray* out) {
    if (!gtk_widget_get_mapped(w)) return;
    if (du_controller(w, GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_SECONDARY) != NULL &&
        gtk_widget_get_ancestor(w, GTK_TYPE_COLUMN_VIEW) != NULL) {
        g_ptr_array_add(out, w);
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (!GTK_IS_POPOVER(c)) cells_of(c, out);
    }
}

static gboolean key_on(GtkWidget* widget, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(widget);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

static void build(World* w, guint round) {
    w->app = g_malloc0(sizeof(AppData));
    AppData* app = w->app;
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    app_events_subscribe(app, APP_EVENT_RUN_DEEP_SEARCH, on_deep_search);
    app->num_workspaces = 3;
    app->current_ws = gtk_side_pick(3);
    app->default_editor_mode = gtk_side_pick(3) - 1;
    w->win = gtk_window_new();
    app->window = GTK_WINDOW(w->win);
    gtk_window_set_default_size(GTK_WINDOW(w->win), 500 + gtk_side_pick(700), 400 + gtk_side_pick(500));
    GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    app->tree_view = gtk_entry_new();
    gtk_box_append(GTK_BOX(row), app->tree_view);
    w->viewer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(w->viewer, TRUE);
    app->viewer_box = gtk_side_pick(4) == 0 ? NULL : w->viewer;
    gtk_widget_set_visible(w->viewer, gtk_side_pick(3) != 0);
    w->nb = gtk_notebook_new();
    gtk_widget_set_vexpand(w->nb, TRUE);
    app->notebook = w->nb;
    gtk_box_append(GTK_BOX(w->viewer), w->nb);
    gtk_box_append(GTK_BOX(row), w->viewer);
    gtk_window_set_child(GTK_WINDOW(w->win), row);
    /* Pages before the tab, some of them known */
    git_page = NULL;
    GtkWidget** known[] = {&git_page, &app->refs_page, &app->search_page, &app->help_page, &app->sysmon_page};
    gint n = gtk_side_pick(6);
    for (gint i = 0; i < n; i++) {
        gchar* name = g_strdup_printf("page %d", i);
        GtkWidget* p = gtk_label_new(name);
        gtk_notebook_append_page(GTK_NOTEBOOK(w->nb), p, gtk_label_new(name));
        if (gtk_side_pick(2) == 0) *known[gtk_side_pick(G_N_ELEMENTS(known))] = p;
        g_free(name);
    }
    for (gint i = 0; i < 3; i++) {
        gchar* root = g_strdup_printf("%s/r%u-%d", side_dir, round, i);
        g_mkdir_with_parents(root, 0755);
        fill_dir(root, 0);
        w->roots[i] = root;
    }
    gtk_window_present(GTK_WINDOW(w->win));
}

/* A folder (or a file, or a path gone) to show */
static gchar* pick_path(World* w) {
    gchar* root = w->roots[gtk_side_pick(3)];
    switch (gtk_side_pick(10)) {
    case 0: return g_build_filename(root, "gone", NULL);
    case 1: {
        GDir* d = g_dir_open(root, 0, NULL);
        const gchar* name = d != NULL ? g_dir_read_name(d) : NULL;
        gchar* p = name != NULL ? g_build_filename(root, name, NULL) : g_strdup(root);
        if (d != NULL) g_dir_close(d);
        return p;
    }
    case 2: return g_strconcat(root, "/", NULL);
    default: return g_strdup(root);
    }
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    side_dir = g_strdup_printf("%s/files%d", gtk_side_dir, gtk_side_me);
    base_time = (g_get_real_time() / G_USEC_PER_SEC / 86400) * 86400 - 43200;
    static const guint PAGE_KEYS[] = {GDK_KEY_F5, GDK_KEY_Escape, GDK_KEY_v, GDK_KEY_x};
    static const guint LIST_KEYS[] = {GDK_KEY_Return, GDK_KEY_Right, GDK_KEY_Left, GDK_KEY_BackSpace, GDK_KEY_Up,
                                      GDK_KEY_Down, GDK_KEY_l, GDK_KEY_h};
    for (guint round = 0; round < rounds; round++) {
        World* w = g_new0(World, 1);
        build(w, round);
        gtk_side_set_state(state, w);
        gtk_side_wait(w->win, 80);
        if (gtk_side_pick(5) != 0) {
            gchar* p = pick_path(w);
            CALL(disk_usage_tab_show)(w->app, p);
            g_free(p);
            wait_read(w);
        }
        gtk_side_settle_for(w->win, 1500);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(w, label, s);
        g_free(label);
        gint steps = 8 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(16);
            g_string_append_printf(s, "step %d: ", what);
            GtkWidget* page = page_of(w);
            switch (what) {
            case 0:
            case 1: {
                gchar* p = pick_path(w);
                g_string_append_printf(s, "show %s", p);
                CALL(disk_usage_tab_show)(w->app, p);
                g_free(p);
                break;
            }
            case 2: {
                if (page == NULL) break;
                guint k = PAGE_KEYS[gtk_side_pick(G_N_ELEMENTS(PAGE_KEYS))];
                GdkModifierType m = gtk_side_pick(4) == 0 ? GDK_CONTROL_MASK : 0;
                g_string_append_printf(s, "page key %s %d: %d", gdk_keyval_name(k), m, key_on(page, k, m));
                break;
            }
            case 3:
            case 4: {
                if (page == NULL) break;
                gint b = gtk_side_pick(5);
                GtkWidget* button = header_button(page, b);
                g_string_append_printf(s, "header button %d visible %d sensitive %d", b,
                                       gtk_widget_get_visible(button), gtk_widget_get_sensitive(button));
                if (gtk_widget_get_visible(button) && gtk_widget_get_sensitive(button)) {
                    g_signal_emit_by_name(button, "clicked");
                }
                break;
            }
            case 5: {
                if (page == NULL) break;
                GtkWidget* view = widget_dump_nth(page, GTK_TYPE_COLUMN_VIEW, 0);
                guint k = LIST_KEYS[gtk_side_pick(G_N_ELEMENTS(LIST_KEYS))];
                GdkModifierType m = gtk_side_pick(5) == 0 ? GDK_ALT_MASK : 0;
                g_string_append_printf(s, "list key %s %d: %d", gdk_keyval_name(k), m, key_on(view, k, m));
                break;
            }
            case 6: {
                if (page == NULL) break;
                GtkWidget* view = widget_dump_nth(page, GTK_TYPE_COLUMN_VIEW, 0);
                guint n = g_list_model_get_n_items(G_LIST_MODEL(gtk_column_view_get_model(GTK_COLUMN_VIEW(view))));
                guint pos = (guint)gtk_side_pick((gint)n + 1);
                g_string_append_printf(s, "activate %u", pos);
                g_signal_emit_by_name(view, "activate", pos);
                GtkWidget* up = header_button(page, 0);
                if (gtk_side_pick(2) == 0 && gtk_widget_get_sensitive(up)) {
                    /* Back up at once: the folder left selected */
                    wait_read(w);
                    g_string_append(s, " then up");
                    g_signal_emit_by_name(up, "clicked");
                }
                break;
            }
            case 7:
            case 8: {
                if (page == NULL) break;
                GtkWidget* view = widget_dump_nth(page, GTK_TYPE_COLUMN_VIEW, 0);
                GPtrArray* cells = g_ptr_array_new();
                cells_of(view, cells);
                if (cells->len == 0) {
                    g_string_append(s, "no cell");
                    g_ptr_array_unref(cells);
                    break;
                }
                gint k = gtk_side_pick((gint)cells->len);
                g_string_append_printf(s, "menu on cell %d of %u", k, cells->len);
                du_press(g_ptr_array_index(cells, k), GDK_BUTTON_SECONDARY, 1, 5, 5);
                g_ptr_array_unref(cells);
                gtk_side_settle_for(w->win, 1500);
                GtkWidget* pop = NULL;
                for (GtkWidget* c = gtk_widget_get_first_child(view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
                    if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) pop = c;
                }
                if (pop == NULL) break;
                gtk_side_watch_popover(pop);
                gint nb = widget_dump_count(pop, GTK_TYPE_BUTTON);
                /* The last item at times: exclude */
                gint b = gtk_side_pick(2) == 0 ? nb - 1 : gtk_side_pick(nb);
                GtkWidget* item = widget_dump_nth(pop, GTK_TYPE_BUTTON, b);
                g_string_append_printf(s, " item %d %s", b,
                                       gtk_label_get_text(GTK_LABEL(widget_dump_nth(item, GTK_TYPE_LABEL, 0))));
                g_signal_emit_by_name(item, "clicked");
                break;
            }
            case 9: {
                if (page == NULL) break;
                GtkWidget* stats = gtk_paned_get_end_child(GTK_PANED(widget_dump_nth(page, GTK_TYPE_PANED, 0)));
                gint n = widget_dump_count(stats, GTK_TYPE_BUTTON);
                if (n == 0) break;
                gint k = gtk_side_pick(n);
                g_string_append_printf(s, "stats button %d of %d", k, n);
                g_signal_emit_by_name(widget_dump_nth(stats, GTK_TYPE_BUTTON, k), "clicked");
                break;
            }
            case 10: {
                if (page == NULL) break;
                GtkWidget* stats = gtk_paned_get_end_child(GTK_PANED(widget_dump_nth(page, GTK_TYPE_PANED, 0)));
                GtkWidget* h = widget_dump_nth(stats, GTK_TYPE_DRAWING_AREA, 0);
                if (h == NULL) break;
                gint bin = gtk_side_pick(DISK_SIZE_COUNT);
                g_string_append_printf(s, "size bin %d", bin);
                du_press(h, GDK_BUTTON_PRIMARY, 1, (bin + 0.5) * gtk_widget_get_width(h) / DISK_SIZE_COUNT, 40);
                break;
            }
            case 11: {
                if (page == NULL) break;
                GtkWidget* tab = gtk_notebook_get_tab_label(GTK_NOTEBOOK(w->nb), page);
                g_string_append(s, "middle click on the label");
                GtkEventController* c = du_controller(tab, GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_MIDDLE);
                if (c != NULL) g_signal_emit_by_name(c, "released", 1, 5.0, 5.0);
                break;
            }
            case 12: {
                if (gtk_side_pick(2) == 0) {
                    gint n = gtk_notebook_get_n_pages(GTK_NOTEBOOK(w->nb));
                    if (n > 0) gtk_notebook_set_current_page(GTK_NOTEBOOK(w->nb), gtk_side_pick(n));
                }
                g_string_append_printf(s, "close shown: %d", CALL(disk_usage_tab_close_shown)(w->app));
                break;
            }
            case 13:
            case 14: {
                gint k = gtk_side_pick(3);
                gint op = gtk_side_pick(3);
                VirtualLayout* ws = gtk_side_pick(6) == 0 ? NULL : &w->app->workspaces[k];
                g_string_append_printf(s, "workspace %d op %d", ws != NULL ? k : -1, op);
                if (op == 0) {
                    CALL(disk_usage_tab_workspace_hidden)(w->app, ws);
                    if (ws != NULL) w->app->current_ws = gtk_side_pick(3);
                } else if (op == 1) {
                    CALL(disk_usage_tab_workspace_shown)(w->app, ws);
                    if (ws != NULL) w->app->current_ws = k;
                } else {
                    CALL(disk_usage_tab_workspace_removed)(w->app, ws);
                }
                break;
            }
            default: {
                gint ww = 400 + gtk_side_pick(900), hh = 300 + gtk_side_pick(600);
                g_string_append_printf(s, "resize %dx%d", ww, hh);
                gtk_window_set_default_size(GTK_WINDOW(w->win), ww, hh);
                gtk_side_wait(w->win, 80);
                break;
            }
            }
            if (page == NULL && what >= 2 && what <= 11) g_string_append(s, "no page");
            wait_read(w);
            gtk_side_settle_for(w->win, 1500);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(w, label, s);
            g_free(label);
        }
        if (gtk_side_pick(2) == 0) { /* calls on NULL */
            CALL(disk_usage_tab_show)(NULL, "/");
            CALL(disk_usage_tab_show)(w->app, NULL);
            CALL(disk_usage_tab_close_shown)(NULL);
            CALL(disk_usage_tab_workspace_hidden)(NULL, &w->app->workspaces[0]);
            CALL(disk_usage_tab_workspace_shown)(w->app, NULL);
            CALL(disk_usage_tab_workspace_removed)(NULL, NULL);
            g_string_append(s, "calls on NULL\n");
            record(w, "calls on NULL", s);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        /* The pages put aside go with their workspaces */
        for (gint i = 0; i < 3; i++) g_clear_object(&w->app->workspaces[i].disk_usage_page);
        gtk_window_destroy(GTK_WINDOW(w->win));
        gtk_side_wait(NULL, 50);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "disk_usage_tab", run);
}

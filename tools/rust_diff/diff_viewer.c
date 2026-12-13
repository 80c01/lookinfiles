/* Differential test of viewer (tools/rust_difftest.sh src/preview/viewer.c),
 * on the frame of gtk_side.h.
 *
 * Each side builds the same files under its own run folder: plain text
 * (with and without a final line break, CRLF, empty), code (by its name, by
 * a #! line), Markdown, HTML and Org documents, a text past
 * PREVIEW_THRESHOLD (cut, the rest by chunks), UTF-16, Latin-1 and UTF-8
 * with a BOM, invalid UTF-8, binary data (hex dump), an unreadable file, a
 * missing one, and copies of tests/fixtures (structured previews: CSV,
 * JSON, logs, calendars, office documents, archives, a mailbox of several
 * pages...). Media files (pictures, players, PDF) are left out: their
 * viewers are other modules, set up by the window.
 *
 * Each round: a window with the preview's text view in a notebook (another
 * page at times in front), an explorer tree of rows (files, folders,
 * notes, bookmarks, placeholders, rows without files: a local machine, a
 * disk, remote machines, games) with its selection wired to
 * on_selection_changed(), then steps: load_file_content() of a file (raw or
 * not, a zoom, a page, the preview state naming it already or not, at
 * times twice at once), a row selected (the preview following it after
 * the explorer's frame), the preview reloaded, a key in the viewer
 * (scrolling, paging, m, p, the arrows, prefixes, in each editor mode's
 * keys; not e, Ctrl+F, Ctrl+D / A / U nor ?: the editor, the search bar,
 * the bookmarks, notes and help panels are other modules set up by the
 * window), viewer_scroll_*() and
 * viewer_goto(), viewer_explorer_focused() after a preview from the
 * editor, viewer_show_preview_page(). After each step the side waits until
 * the preview's job is done (its cancellable held by no job, capped at
 * 5 s), then compares: the buffer's text in runs of the same tags, every
 * tag, the preview state, the view's wrap and monospace, the scroll
 * positions, the notebook's page, the events emitted, the key's result,
 * the window's widget dump and the messages logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/viewer.h"
#include "preview/preview_state.h"
#include "explorer/explorer_tree.h"
#include "explorer/explorer_row.h"
#include "core/app_events.h"
#include "core/settings_store.h"
#include "gtk_side.h"
#include "text_dump.h"

#include <sys/stat.h>
#include <utime.h>

void c_viewer_scroll_lines(AppData* app, gint lines);
void c_viewer_scroll_page(AppData* app, gint direction);
void c_viewer_goto(AppData* app, gboolean top);
gboolean c_on_viewer_key_press(GtkEventControllerKey* controller, guint keyval, guint keycode, GdkModifierType state,
                               gpointer data);
void c_load_file_content(AppData* app, const gchar* name, const gchar* full);
void c_viewer_reload_preview(AppData* app);
void c_on_selection_changed(ExplorerTree* tree, gpointer user_data);
void c_viewer_explorer_focused(AppData* app);
void c_viewer_show_preview_page(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* root; /* the files of the side */
static GPtrArray* files; /* their paths */
static GString* events;

typedef struct {
    GtkWidget* win;
    GtkWidget* view;
    AppData* app;
    gboolean key_result;
} World;

static void touch_at(const gchar* path, gint64 t) {
    struct utimbuf ut = { (time_t)t, (time_t)t };
    utime(path, &ut);
}

static void put(const gchar* name, const gchar* data, gssize len) {
    gchar* path = g_build_filename(root, name, NULL);
    g_file_set_contents(path, data, len, NULL);
    touch_at(path, 1262304000);
    g_ptr_array_add(files, path);
}

/* A fixture of the tree's tests (this file is tools/rust_diff/ of it) */
static void copy_fixture(const gchar* rel) {
    gchar* here = g_path_get_dirname(__FILE__);
    gchar* from = g_build_filename(here, "..", "..", "tests", "fixtures", rel, NULL);
    gchar* data = NULL;
    gsize len = 0;
    if (g_file_get_contents(from, &data, &len, NULL)) {
        gchar* base = g_path_get_basename(rel);
        put(base, data, (gssize)len);
        g_free(base);
    }
    g_free(data);
    g_free(from);
    g_free(here);
}

static void make_files(void) {
    files = g_ptr_array_new_with_free_func(g_free);
    put("a.txt", "hello\nworld\n", -1);
    put("nobreak.txt", "no final break", -1);
    put("crlf.txt", "one\r\ntwo\r\n", -1);
    put("empty.txt", "", 0);
    put("main.c", "#include <stdio.h>\nint main(void) {\n    return 0;\n}\n", -1);
    put("script", "#!/bin/sh\necho hi\n", -1);
    put("README.md", "# Title\n\nSome *text*, `code`.\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n", -1);
    put("page.html", "<html><body><h1>Head</h1><p>Para <b>bold</b></p></body></html>\n", -1);
    put("notes.org", "* Heading\n** Sub\nText /it/ =code=\n- item\n", -1);
    put("utf16.txt", "\xff\xfeh\0i\0\n\0", 8);
    put("latin1.txt", "caf\xe9 cr\xe8me\n", -1);
    put("bom.txt", "\xef\xbb\xbfwith bom\n", -1);
    put("bad.txt", "ok \xc3 bad\n", -1);
    put("data.bin", "\x01\x02\x03\x00\xff\xfe binary \x00\x00", 16);
    GString* big = g_string_new(NULL);
    for (gint i = 0; big->len < 600 * 1024; i++) g_string_append_printf(big, "line %d of a big text file\n", i);
    put("big.log.txt", big->str, (gssize)big->len);
    GString* lines = g_string_new(NULL);
    for (gint i = 0; i < 400; i++) g_string_append_printf(lines, "row %d\n", i);
    put("long.txt", lines->str, (gssize)lines->len);
    g_string_free(lines, TRUE);
    g_string_free(big, TRUE);
    put("unreadable.txt", "secret\n", -1);
    g_chmod(g_ptr_array_index(files, files->len - 1), 0);
    gchar* missing = g_build_filename(root, "missing.txt", NULL);
    g_ptr_array_add(files, missing);
    static const gchar* const fixtures[] = {
        "preview/sample.csv", "preview/sample.json", "preview/events.jsonl", "preview/app.log",
        "preview/contacts.vcf", "preview/editor.desktop", "preview/fix-parser.patch", "preview/fr.po",
        "preview/lookin.1", "preview/meetings.ics", "preview/sample.toml", "preview/sample.xml",
        "preview/sample.yaml", "preview/sample.tar.gz", "preview/server.crt", "preview/analysis.ipynb",
        "preview/report.odt", "preview/budget.xlsx", "preview/roadmap.pptx", "mail/mboxcl.mbox",
        "mail/alternative.eml",
    };
    for (guint i = 0; i < G_N_ELEMENTS(fixtures); i++) copy_fixture(fixtures[i]);
    gchar* sub = g_build_filename(root, "sub", NULL);
    g_mkdir(sub, 0755);
    gchar* in = g_build_filename(sub, "inner.txt", NULL);
    g_file_set_contents(in, "inner\n", -1, NULL);
    touch_at(in, 1262304000);
    touch_at(sub, 1262304000);
    g_free(in);
    g_free(sub);
}

static const gchar* rel(const gchar* path) {
    if (path == NULL) return "NULL";
    return g_str_has_prefix(path, root) ? path + strlen(root) : path;
}

static gchar* no_root(const gchar* s) {
    gchar** parts = g_strsplit(s, root, -1);
    gchar* out = g_strjoinv("<root>", parts);
    g_strfreev(parts);
    return out;
}

/* widget_dump() of w without the tooltip windows (shown or not as the
 * pointer of the X server happens to rest: not the module's) */
static gchar* dump_no_tooltips(GtkWidget* w) {
    gchar* dump = widget_dump(w);
    gchar** lines = g_strsplit(dump, "\n", -1);
    g_free(dump);
    GString* out = g_string_new(NULL);
    gint skip = -1;
    for (gint i = 0; lines[i] != NULL; i++) {
        gint indent = 0;
        while (lines[i][indent] == ' ') indent++;
        if (skip >= 0 && indent > skip) continue;
        skip = -1;
        if (g_str_has_prefix(lines[i] + indent, "GtkTooltipWindow")) {
            skip = indent;
            continue;
        }
        if (lines[i][0] != '\0') g_string_append_printf(out, "%s\n", lines[i]);
    }
    g_strfreev(lines);
    return g_string_free(out, FALSE);
}

static void on_status(AppData* app) { (void)app; g_string_append(events, "[status]"); }
static void on_layout(AppData* app) { (void)app; g_string_append(events, "[layout]"); }
static void on_panel_next(AppData* app) { (void)app; g_string_append(events, "[panel next]"); }
static void on_panel_prev(AppData* app) { (void)app; g_string_append(events, "[panel prev]"); }
static void on_close(AppData* app) { (void)app; g_string_append(events, "[close tab]"); }

static gchar* state(gpointer data) {
    World* w = data;
    AppData* app = w->app;
    GString* s = g_string_new(NULL);
    GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    text_dump_text(s, buffer);
    text_dump_tags(s, buffer);
    g_string_append_printf(s, "state %s %s kind %d enc %s type %s raw %d zoom %.3f page %u/%u slides %d editor %d\n",
                           rel(preview_state_path(app)), preview_state_name(app) != NULL ? preview_state_name(app) : "NULL",
                           preview_state_kind(app),
                           preview_state_encoding(app) != NULL ? preview_state_encoding(app) : "NULL",
                           preview_state_content_type(app) != NULL ? preview_state_content_type(app) : "NULL",
                           preview_state_raw(app), preview_state_zoom(app), preview_state_page(app),
                           preview_state_pages(app), preview_state_slides(app), preview_state_from_editor(app));
    g_string_append_printf(s, "wrap %d mono %d nb %d dirty %d prefix %d key %d\n",
                           gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w->view)),
                           gtk_text_view_get_monospace(GTK_TEXT_VIEW(w->view)),
                           gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), app->file_dirty,
                           app->nav_prefix, w->key_result);
    GtkAdjustment* h = gtk_scrollable_get_hadjustment(GTK_SCROLLABLE(w->view));
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w->view));
    g_string_append_printf(s, "scroll %.0f %.0f\n", h != NULL ? gtk_adjustment_get_value(h) : -1.0,
                           v != NULL ? gtk_adjustment_get_value(v) : -1.0);
    g_string_append_printf(s, "events %s\n", events->str);
    gchar* dump = dump_no_tooltips(w->win);
    g_string_append(s, dump);
    g_free(dump);
    gchar* out = no_root(s->str);
    g_string_free(s, TRUE);
    return out;
}

/* The job done: no one but the app holds the preview's cancellable */
static void wait_job(World* w) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        GCancellable* c = w->app->preview_cancellable;
        if (c == NULL || G_OBJECT(c)->ref_count == 1) break;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    gtk_side_settle(w->win);
}

static void record(World* w, const gchar* label) {
    gchar* st = state(w);
    GString* s = g_string_new(st);
    gchar* log = no_root(gtk_side_logged());
    g_string_append_printf(s, "logged %s\n", log);
    g_free(log);
    gtk_side_record(label, s->str);
    g_string_free(s, TRUE);
    g_free(st);
    g_string_truncate(events, 0);
}

static void on_selection(ExplorerTree* tree, gpointer data) {
    CALL(on_selection_changed)(tree, data);
}

/* The explorer's rows: the files and folders, rows of other kinds */
static GPtrArray* make_rows(AppData* app) {
    ExplorerRow* top = explorer_tree_get_root(app->tree);
    GPtrArray* rows = g_ptr_array_new();
    guint pos = 0;
    for (guint i = 0; i < files->len; i++) {
        if (gtk_side_pick(3) == 0) continue;
        const gchar* p = g_ptr_array_index(files, i);
        gchar* base = g_path_get_basename(p);
        static const gchar* const types[] = { "file", "file", "file", "file", "note", "bookmark", "trash_note" };
        g_ptr_array_add(rows, explorer_row_insert(top, pos++, FALSE, GTK_SIDE_SOME(types), base, base, p));
        g_free(base);
    }
    gchar* sub = g_build_filename(root, "sub", NULL);
    g_ptr_array_add(rows, explorer_row_insert(top, pos++, TRUE, "dir", "sub", "sub", sub));
    g_ptr_array_add(rows, explorer_row_insert(top, pos++, FALSE, "bookmark", "sub", "sub", sub));
    g_free(sub);
    g_ptr_array_add(rows, explorer_row_insert(top, pos++, FALSE, "-", "(empty)", "(empty)", ""));
    g_ptr_array_add(rows, explorer_row_insert(top, pos++, FALSE, "buffer_create", "new", "new", "x"));
    g_ptr_array_add(rows, explorer_row_insert(top, pos++, FALSE, "remote", "host", "host", "nosuchid"));
    g_ptr_array_add(rows, explorer_row_insert(top, pos++, FALSE, "remote_hint", "Loading…", "Loading…", "nosuchid"));
    g_ptr_array_add(rows, explorer_row_insert(top, pos++, FALSE, "container_hint", "No containers",
                                              "No containers", "docker"));
    g_ptr_array_add(rows, explorer_row_insert(top, pos++, FALSE, "bookmark", "web", "web", "https://example.org/"));
    g_ptr_array_add(rows, explorer_row_insert(top, pos++, FALSE, "bookmark", "gone", "gone", "/no/such/place"));
    return rows;
}

static const guint keys[] = {
    GDK_KEY_Down, GDK_KEY_Up, GDK_KEY_Page_Down, GDK_KEY_Page_Up, GDK_KEY_Home, GDK_KEY_End, GDK_KEY_j, GDK_KEY_k,
    GDK_KEY_g, GDK_KEY_G, GDK_KEY_m, GDK_KEY_M, GDK_KEY_p, GDK_KEY_space, GDK_KEY_Left, GDK_KEY_Right,
    GDK_KEY_x, GDK_KEY_w, GDK_KEY_z, GDK_KEY_l, GDK_KEY_h, GDK_KEY_f, GDK_KEY_q, GDK_KEY_Tab,
    GDK_KEY_plus, GDK_KEY_minus, GDK_KEY_0, GDK_KEY_Escape,
};

static void run(guint rounds) {
    root = g_build_filename(gtk_side_dir, C ? "files0" : "files1", NULL);
    gchar* rm[] = { "rm", "-rf", root, NULL };
    g_spawn_sync(NULL, rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_mkdir_with_parents(root, 0755);
    make_files();
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = { 0 };
        AppData* app = g_new0(AppData, 1);
        w.app = app;
        app->default_editor_mode = gtk_side_pick(4); /* the keys of the editor mode: Notepad, Vim, Emacs, Org */
        app->settings.color_column = gtk_side_pick(3) == 0 ? 80 : 0;
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
        app_events_subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, on_panel_next);
        app_events_subscribe(app, APP_EVENT_FOCUS_PREV_PANEL, on_panel_prev);
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, on_close);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 500 + gtk_side_pick(300), 300 + gtk_side_pick(300));
        app->window = GTK_WINDOW(w.win);
        w.view = gtk_text_view_new();
        app->text_view = w.view;
        app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
        GtkWidget* sw = gtk_scrolled_window_new();
        gtk_widget_set_hexpand(sw, TRUE);
        gtk_widget_set_vexpand(sw, TRUE);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), w.view);
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), sw, gtk_label_new("Preview"));
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("other"), gtk_label_new("Other"));
        if (gtk_side_pick(3) == 0) gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
        app->tree = explorer_tree_new();
        app->tree_view = explorer_tree_get_widget(app->tree);
        GtkWidget* tsw = gtk_scrolled_window_new();
        gtk_widget_set_size_request(tsw, 150, 200);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(tsw), app->tree_view);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_append(GTK_BOX(box), tsw);
        gtk_box_append(GTK_BOX(box), app->notebook);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        gtk_window_present(GTK_WINDOW(w.win));
        app->selection_changed_id = g_signal_connect(app->tree, "selection-changed", G_CALLBACK(on_selection), app);
        GPtrArray* rows = make_rows(app);
        gtk_side_set_state(state, &w);
        gtk_side_wait(w.win, 30);
        record(&w, "start");
        gint steps = 1 + gtk_side_pick(10);
        for (gint step = 0; step < steps; step++) {
            gint op = gtk_side_pick(14);
            gchar* label = NULL;
            w.key_result = -1;
            if (op <= 3) {
                const gchar* p = g_ptr_array_index(files, gtk_side_pick(files->len));
                gchar* base = g_path_get_basename(p);
                preview_state_set_raw(app, gtk_side_pick(3) == 0);
                static const gdouble zooms[] = { 1.0, 1.0, 0.5, 2.0 };
                preview_state_set_zoom(app, zooms[gtk_side_pick(4)]);
                gboolean named = gtk_side_pick(2) == 0;
                if (named) preview_state_set_file(app, p, base);
                gboolean twice = gtk_side_pick(6) == 0;
                if (twice) {
                    const gchar* q = g_ptr_array_index(files, gtk_side_pick(files->len));
                    gchar* qb = g_path_get_basename(q);
                    CALL(load_file_content)(app, qb, q);
                    g_free(qb);
                }
                CALL(load_file_content)(app, base, p);
                if (!named && gtk_side_pick(2) == 0) preview_state_set_file(app, p, base);
                label = g_strdup_printf("load %s raw %d zoom %.1f named %d twice %d", rel(p), preview_state_raw(app),
                                        preview_state_zoom(app), named, twice);
                g_free(base);
            } else if (op <= 6) {
                ExplorerRow* row = g_ptr_array_index(rows, gtk_side_pick(rows->len));
                app->switching_ws = gtk_side_pick(6) == 0;
                app->file_dirty = gtk_side_pick(4) == 0;
                explorer_tree_select(app->tree, row);
                gtk_side_wait(w.win, 80); /* the explorer's frame */
                label = g_strdup_printf("select %s %s ws %d", row->type, rel(row->path), app->switching_ws);
                wait_job(&w);
                app->switching_ws = FALSE;
            } else if (op == 7) {
                CALL(viewer_reload_preview)(app);
                label = g_strdup("reload");
            } else if (op <= 9) {
                guint key = keys[gtk_side_pick(G_N_ELEMENTS(keys))];
                static const GdkModifierType MODS[] = { 0, 0, 0, 0, GDK_SHIFT_MASK, GDK_CONTROL_MASK, GDK_ALT_MASK };
                GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                if (mods == GDK_CONTROL_MASK && (key == GDK_KEY_d || key == GDK_KEY_a || key == GDK_KEY_u)) mods = 0;
                if (key == GDK_KEY_q) mods = 0; /* never Ctrl+Q */
                /* Not Ctrl+F (the search bar is another module's; no key of the list is another style's search key) */
                if (mods == GDK_CONTROL_MASK && key == GDK_KEY_f) mods = 0;
                w.key_result = CALL(on_viewer_key_press)(NULL, key, 0, mods, app);
                label = g_strdup_printf("key %s mods %d", gdk_keyval_name(key), mods);
            } else if (op == 10) {
                gint how = gtk_side_pick(4);
                if (how == 0) CALL(viewer_scroll_lines)(app, gtk_side_pick(20) - 10);
                else if (how == 1) CALL(viewer_scroll_page)(app, gtk_side_pick(2) ? 1 : -1);
                else CALL(viewer_goto)(app, how == 2);
                label = g_strdup_printf("scroll %d", how);
            } else if (op == 11) {
                if (gtk_side_pick(2)) preview_state_set_from_editor(app);
                CALL(viewer_explorer_focused)(app);
                label = g_strdup("explorer focused");
            } else if (op == 12) {
                gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
                CALL(viewer_show_preview_page)(gtk_side_pick(5) == 0 ? NULL : app);
                label = g_strdup("show preview page");
            } else {
                /* A file changed on disk, then reloaded */
                const gchar* p = g_ptr_array_index(files, gtk_side_pick(4));
                gchar* text = g_strdup_printf("changed %d\n", step);
                g_file_set_contents(p, text, -1, NULL);
                g_free(text);
                app->file_dirty = TRUE;
                CALL(viewer_reload_preview)(app);
                label = g_strdup_printf("changed %s", rel(p));
            }
            wait_job(&w);
            record(&w, label);
            g_free(label);
        }
        g_signal_handler_disconnect(app->tree, app->selection_changed_id);
        if (app->preview_cancellable != NULL) {
            g_cancellable_cancel(app->preview_cancellable);
            wait_job(&w);
            g_clear_object(&app->preview_cancellable);
        }
        gtk_side_wait(NULL, 60); /* a pending selection's frame wait */
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 10);
        g_ptr_array_unref(rows);
        g_object_unref(app->tree);
        preview_state_free(app);
        app_events_free(app);
        /* The AppData kept: the viewer's watch, a frame wait may hold it */
    }
    gchar* chmod[] = { "chmod", "-R", "u+rwx", root, NULL };
    g_spawn_sync(NULL, chmod, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "viewer", run);
}

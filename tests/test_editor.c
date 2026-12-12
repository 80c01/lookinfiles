/* Unit tests of editor (rust/lookin/src/editor/editor.rs) in a window made
 * by hand: the preview notebook (its first page the preview) in the viewer
 * box, the editor panel's box, a viewer buffer for messages. Files of a
 * folder of the test opened as tabs (their text, line ending and final
 * break, the language, the page made current, opened once), a missing or
 * too large file said in the viewer, media previewed only, a binary file
 * refused and another encoding converted (notices), the open hook, the
 * dedicated panel (open there, set / toggle, the tabs moved and back),
 * buffers and untitled tabs (their names), find_tab by any spelling of the
 * path, open_at (the cursor clamped, inside a character: its start), split,
 * views and close_other_views, the current tab, the switch-page handler,
 * closes (asking for a modified file: Cancel keeps it, OK closes), close
 * page / current, the workspace's tabs detached, attached and freed, the
 * workspace's question, saves (written, the preview updated, LaTeX told,
 * the disk changed), buffers saved, the preview paused, tab_write. The C
 * it calls is wrapped (preview_state, latex_build, code_intel). Needs a
 * display: skipped without one. */
#include "editor/editor.h"
#include "core/app_events.h"
#include "core/file_types.h"
#include "editor/editor_private.h"
#include "editor/editor_watch.h"
#include "widgets/diff_gutter.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static GString* events;
static gchar* preview_path; /* what preview_state_path() gives */
static gint preview_kind;
static gint answer = -1; /* the response to the next question (-1: none expected) */

const gchar* __wrap_preview_state_path(const AppData* app);
const gchar* __wrap_preview_state_path(const AppData* app) {
    (void)app;
    return preview_path;
}
gint __wrap_preview_state_kind(const AppData* app);
gint __wrap_preview_state_kind(const AppData* app) {
    (void)app;
    return preview_kind;
}
void __wrap_preview_state_set_file(AppData* app, const gchar* path, const gchar* name);
void __wrap_preview_state_set_file(AppData* app, const gchar* path, const gchar* name) {
    (void)app;
    gchar* base = g_path_get_basename(path);
    g_string_append_printf(events, "[preview %s %s]", base, name);
    g_free(base);
    g_free(preview_path);
    preview_path = g_strdup(path);
}
void __wrap_preview_state_set_raw(AppData* app, gboolean raw);
void __wrap_preview_state_set_raw(AppData* app, gboolean raw) {
    (void)app;
    g_string_append_printf(events, "[raw %d]", raw);
}
void __wrap_preview_state_set_zoom(AppData* app, gdouble zoom);
void __wrap_preview_state_set_zoom(AppData* app, gdouble zoom) {
    (void)app;
    g_string_append_printf(events, "[zoom %.1f]", zoom);
}
void __wrap_preview_state_set_from_editor(AppData* app);
void __wrap_preview_state_set_from_editor(AppData* app) {
    (void)app;
    g_string_append(events, "[from editor]");
}
void __wrap_latex_build_saved(AppData* app, const gchar* path);
void __wrap_latex_build_saved(AppData* app, const gchar* path) {
    (void)app;
    gchar* base = g_path_get_basename(path);
    g_string_append_printf(events, "[latex saved %s]", base);
    g_free(base);
}
void __wrap_latex_build_show_pdf(AppData* app, const gchar* path);
void __wrap_latex_build_show_pdf(AppData* app, const gchar* path) {
    (void)app;
    gchar* base = g_path_get_basename(path);
    g_string_append_printf(events, "[latex pdf %s]", base);
    g_free(base);
}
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

static void on_event(AppData* app, const gchar* what) {
    (void)app;
    g_string_append_printf(events, "[%s]", what);
}
static void on_chrome(AppData* app) {
    on_event(app, "chrome");
}
static void on_rebuilt(AppData* app) {
    on_event(app, "rebuilt");
}
static void on_layout(AppData* app) {
    on_event(app, "layout");
}
static void on_stale(AppData* app) {
    on_event(app, "stale");
}
static void on_files(AppData* app) {
    on_event(app, "files");
}
static gboolean quiet_status; /* the status refreshes not logged */
static void on_status(AppData* app) {
    if (!quiet_status) on_event(app, "status");
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    gchar* dir;
} World;

static World the;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The question asked (a dialog of the window): its message logged,
 * answered with `answer` */
static GtkWidget* find_button(GtkWidget* w, const gchar* label) {
    if (GTK_IS_BUTTON(w) && g_strcmp0(gtk_button_get_label(GTK_BUTTON(w)), label) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_button(c, label);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* find_label_ending(GtkWidget* w, const gchar* end) {
    if (GTK_IS_LABEL(w) && g_str_has_suffix(gtk_label_get_text(GTK_LABEL(w)), end)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_label_ending(c, end);
        if (f != NULL) return f;
    }
    return NULL;
}

static gboolean on_answer(gpointer data) {
    (void)data;
    if (the.win == NULL || !app_dialog_is_open(GTK_WINDOW(the.win))) return G_SOURCE_CONTINUE;
    GtkWidget* l = find_label_ending(the.win, "Close anyway?");
    if (l == NULL) l = find_label_ending(the.win, "on Disk");
    g_string_append_printf(events, "[asked %s]", l != NULL ? gtk_label_get_text(GTK_LABEL(l)) : "?");
    g_assert_cmpint(answer, !=, -1);
    if (answer == 1) {
        GtkWidget* b = find_button(the.win, "Close _Without Saving");
        g_assert_nonnull(b);
        g_signal_emit_by_name(b, "clicked");
    } else {
        app_dialog_dismiss_top(GTK_WINDOW(the.win));
    }
    return G_SOURCE_CONTINUE;
}

static gchar* file_in(const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(the.dir, name, NULL);
    if (text != NULL) g_assert_true(g_file_set_contents(path, text, -1, NULL));
    return path;
}

static AppData* world_new(void) {
    AppData* app = g_new0(AppData, 1);
    the.app = app;
    app->num_workspaces = 1;
    app->current_ws = 0;
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    app->settings.update_preview = TRUE;
    app->text_view = gtk_text_view_new();
    app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->viewer_box, TRUE);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_box_append(GTK_BOX(app->viewer_box), app->text_view);
    app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->editor_box, TRUE);
    gtk_widget_set_visible(app->editor_box, FALSE);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    gtk_box_append(GTK_BOX(box), app->editor_box);
    the.win = display_test_window(app_dialog_window_overlay_new(box));
    gtk_window_set_default_size(GTK_WINDOW(the.win), 1000, 600);
    app->window = GTK_WINDOW(the.win);
    g_signal_connect(app->notebook, "switch-page", G_CALLBACK(on_editor_switch_page_changed), app);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    the.dir = g_dir_make_tmp("test_editor-XXXXXX", NULL);
    g_free(preview_path);
    preview_path = NULL;
    preview_kind = FILE_KIND_TEXT;
    answer = -1;
    spin(20);
    g_string_truncate(events, 0);
    return app;
}

static void world_free(void) {
    AppData* app = the.app;
    editor_watch_free(app);
    editor_set_open_hook(NULL);
    editor_free_tabs(app, app->editors, TRUE);
    app->editors = NULL;
    app->workspaces[0].editors = NULL;
    GtkWidget* win = the.win;
    the.win = NULL;
    gtk_window_destroy(GTK_WINDOW(win));
    spin(20);
    editor_watch_free(app);
    gchar* argv[] = {"rm", "-rf", the.dir, NULL};
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(the.dir);
    g_object_unref(app->buffer);
    g_free(app);
    the.app = NULL;
    g_string_truncate(events, 0);
}

static void events_are(const gchar* expected) {
    g_assert_cmpstr(events->str, ==, expected);
    g_string_truncate(events, 0);
}

static gchar* text_of(GtkTextBuffer* b) {
    GtkTextIter s, e;
    gtk_text_buffer_get_bounds(b, &s, &e);
    return gtk_text_buffer_get_text(b, &s, &e, TRUE);
}

#define ASSERT_TEXT(buffer, expected)                                                                                  \
    do {                                                                                                               \
        gchar* t_ = text_of(buffer);                                                                                   \
        g_assert_cmpstr(t_, ==, expected);                                                                             \
        g_free(t_);                                                                                                    \
    } while (0)

static gint page_of(GtkWidget* nb, EditorTab* t) {
    return gtk_notebook_page_num(GTK_NOTEBOOK(nb), t->container);
}

static void cursor(EditorTab* t, gint* line, gint* index) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(t->buffer, &it, gtk_text_buffer_get_insert(t->buffer));
    *line = gtk_text_iter_get_line(&it);
    *index = gtk_text_iter_get_line_index(&it);
}

/* ------------------------------------------------------------------------- */

static void test_open(void) {
    if (no_display()) return;
    AppData* app = world_new();
    gchar* a = file_in("a.txt", "one\ntwo\n");
    gchar* dos = file_in("dos.txt", "x\r\ny");
    gchar* org = file_in("plan.org", "* TODO\n");
    /* A text file: a tab of the preview notebook, current and focused */
    editor_open_file(app, "a.txt", a);
    g_assert_cmpuint(g_list_length(app->editors), ==, 1);
    EditorTab* t = app->editors->data;
    g_assert_cmpstr(t->name, ==, "a.txt");
    g_assert_cmpstr(t->path, ==, a);
    g_assert_true(t->nb == app->notebook);
    ASSERT_TEXT(t->buffer, "one\ntwo"); /* the final break kept apart */
    g_assert_cmpstr(t->final_break, ==, "\n");
    g_assert_cmpstr(t->line_ending, ==, "Unix (LF)");
    g_assert_false(gtk_text_buffer_get_modified(t->buffer));
    g_assert_false(t->is_buffer);
    g_assert_cmpint(t->mode, ==, EDITOR_MODE_NOTEPAD);
    g_assert_cmpint(page_of(app->notebook, t), ==, 1);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 1);
    g_assert_true(app->last_focused_editor == t);
    gint line, index;
    cursor(t, &line, &index);
    g_assert_cmpint(line, ==, 0);
    g_assert_cmpint(index, ==, 0);
    g_assert_true(app->workspaces[0].editors == app->editors);
    g_assert_cmpint(app->workspaces[0].notebook_page, ==, 1);
    g_assert_nonnull(strstr(events->str, "[chrome]"));
    g_string_truncate(events, 0);
    /* Again: the same tab, made current */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    app->last_focused_editor = NULL;
    editor_open_file(app, "a.txt", a);
    g_assert_cmpuint(g_list_length(app->editors), ==, 1);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 1);
    g_assert_true(app->last_focused_editor == t);
    /* CRLF, no final break; an Org file in Org mode */
    editor_open_file(app, "dos.txt", dos);
    EditorTab* d = editor_find_tab(app, dos);
    g_assert_nonnull(d);
    g_assert_cmpstr(d->line_ending, ==, "Windows (CRLF)");
    g_assert_cmpstr(d->final_break, ==, "");
    g_assert_cmpint(page_of(app->notebook, d), ==, 2);
    app->default_editor_mode = EDITOR_MODE_VIM;
    editor_open_file(app, "plan.org", org);
    EditorTab* o = editor_find_tab(app, org);
    g_assert_cmpint(o->mode, ==, EDITOR_MODE_ORGMODE);
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    /* find_tab: any spelling of the path; none */
    gchar* odd = g_strdup_printf("%s/./sub/../a.txt", the.dir);
    g_assert_true(editor_find_tab(app, odd) == t);
    g_free(odd);
    g_assert_null(editor_find_tab(app, "/nonexistent/a.txt"));
    g_assert_null(editor_find_tab(app, NULL));
    g_assert_null(editor_find_tab(NULL, a));
    /* Missing: said in the viewer */
    gchar* gone = g_build_filename(the.dir, "gone.txt", NULL);
    editor_open_file(app, "gone.txt", gone);
    ASSERT_TEXT(app->buffer, "[ Cannot read: gone.txt ]");
    g_assert_cmpuint(g_list_length(app->editors), ==, 3);
    /* Too large: said */
    gchar* big = file_in("big.txt", NULL);
    FILE* f = fopen(big, "w");
    g_assert_nonnull(f);
    g_assert_cmpint(fseek(f, 2 * 1024 * 1024, SEEK_SET), ==, 0);
    fputc('x', f);
    fclose(f);
    editor_open_file(app, "big.txt", big);
    ASSERT_TEXT(app->buffer, "[ big.txt is too large to edit (2097153 bytes, limit 2097152) ]");
    g_assert_cmpuint(g_list_length(app->editors), ==, 3);
    /* Media: the viewer shown on the preview, no tab */
    gchar* png = g_build_filename(the.dir, "pic.png", NULL);
    g_assert_true(g_file_set_contents(png, "\x89PNG\r\n\x1a\n\0\0\0\rIHDR", 16, NULL));
    gtk_widget_set_visible(app->viewer_box, FALSE);
    g_string_truncate(events, 0);
    editor_open_file(app, "pic.png", png);
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 0);
    g_assert_cmpuint(g_list_length(app->editors), ==, 3);
    g_assert_nonnull(strstr(events->str, "[chrome][rebuilt]"));
    /* The preview's kind when it shows the file: an image kind previews a
     * text file, a text kind opens */
    gchar* txt = file_in("shown.txt", "text\n");
    preview_path = g_strdup(txt);
    preview_kind = FILE_KIND_IMAGE;
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
    editor_open_file(app, "shown.txt", txt);
    g_assert_null(editor_find_tab(app, txt));
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 0);
    preview_kind = FILE_KIND_TEXT;
    editor_open_file(app, "shown.txt", txt);
    g_assert_nonnull(editor_find_tab(app, txt));
    g_free(preview_path);
    preview_path = NULL;
    g_free(txt);
    /* A binary file: refused (a notice); another encoding: converted */
    gchar* bin = g_build_filename(the.dir, "data.bin", NULL);
    g_assert_true(g_file_set_contents(bin, "\x00\x01\x02\xff\x00", 5, NULL));
    editor_open_file(app, "data.bin", bin);
    g_assert_null(editor_find_tab(app, bin));
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "data.bin is a binary file: previewed, not edited");
    gchar* latin = g_build_filename(the.dir, "latin.txt", NULL);
    g_assert_true(g_file_set_contents(latin, "caf\xe9\n", -1, NULL));
    editor_open_file(app, "latin.txt", latin);
    EditorTab* l = editor_find_tab(app, latin);
    g_assert_nonnull(l);
    gchar* lt = text_of(l->buffer);
    g_assert_true(g_utf8_validate(lt, -1, NULL) && g_str_has_prefix(lt, "caf") && strlen(lt) > 3);
    g_free(lt);
    g_assert_nonnull(strstr(app_notice_get(app, NULL, NULL), "latin.txt read as "));
    g_assert_true(g_str_has_suffix(app_notice_get(app, NULL, NULL), ": saving writes UTF-8"));
    /* No notebook: nothing */
    GtkWidget* nb = app->notebook;
    app->notebook = NULL;
    app->last_focused_editor = NULL;
    gchar* c = file_in("c.txt", "c");
    editor_open_file(app, "c.txt", c);
    g_assert_null(editor_find_tab(app, c));
    app->notebook = nb;
    /* Just the limit: opened */
    GString* full = g_string_new(NULL);
    while (full->len < 2 * 1024 * 1024) g_string_append(full, "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\n");
    g_assert_cmpuint(full->len, ==, 2 * 1024 * 1024);
    gchar* limit = file_in("limit.txt", full->str);
    g_string_free(full, TRUE);
    editor_open_file(app, "limit.txt", limit);
    g_assert_nonnull(editor_find_tab(app, limit));
    g_free(limit);
    g_free(a);
    g_free(dos);
    g_free(org);
    g_free(gone);
    g_free(big);
    g_free(png);
    g_free(bin);
    g_free(latin);
    g_free(c);
    world_free();
}

static GString* hooked;
static gboolean hook_takes;
static gboolean on_hook(AppData* app, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)app;
    gchar* base = g_path_get_basename(full);
    g_string_append_printf(hooked, "[hook %s %s %d]", name, base, dedicated);
    g_free(base);
    return hook_takes;
}

static void test_hook_and_dedicated(void) {
    if (no_display()) return;
    AppData* app = world_new();
    hooked = g_string_new(NULL);
    gchar* a = file_in("a.txt", "a\n");
    gchar* b = file_in("b.txt", "b\n");
    /* The hook takes the file: no tab; the focus kept where asked */
    editor_set_open_hook(on_hook);
    hook_takes = TRUE;
    GtkWidget* keep = gtk_entry_new();
    gtk_box_append(GTK_BOX(app->viewer_box), keep);
    editor_open_file(app, "a.txt", a);
    g_assert_null(app->editors);
    g_assert_null(editor_open_dedicated(app, "b.txt", b, keep));
    g_assert_cmpstr(hooked->str, ==, "[hook a.txt a.txt 0][hook b.txt b.txt 1]");
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(the.win));
    g_assert_true(focus != NULL && (focus == keep || gtk_widget_is_ancestor(focus, keep)));
    g_assert_null(app->editors);
    /* Declined: opened; open: not asked again */
    hook_takes = FALSE;
    g_string_truncate(hooked, 0);
    editor_open_file(app, "a.txt", a);
    EditorTab* ta = editor_find_tab(app, a);
    g_assert_nonnull(ta);
    editor_open_file(app, "a.txt", a);
    g_assert_cmpstr(hooked->str, ==, "[hook a.txt a.txt 0]");
    editor_set_open_hook(NULL);
    /* Dedicated: opened in the panel, its notebook made and shown; the
     * focus in the tab, or kept */
    g_string_truncate(events, 0);
    EditorTab* tb = editor_open_dedicated(app, "b.txt", b, NULL);
    g_assert_nonnull(tb);
    g_assert_true(tb->nb != app->notebook);
    g_assert_true(gtk_widget_is_ancestor(tb->nb, app->editor_box));
    g_assert_true(gtk_widget_get_visible(app->editor_box));
    g_assert_true(app->last_focused_editor == tb);
    g_assert_null(editor_open_dedicated(NULL, "b.txt", b, NULL));
    g_assert_null(editor_open_dedicated(app, "b.txt", NULL, NULL));
    gchar* gone = g_build_filename(the.dir, "gone.txt", NULL);
    g_assert_null(editor_open_dedicated(app, "gone.txt", gone, NULL));
    /* Again from the preview: moved to the panel, the focus kept */
    gtk_widget_grab_focus(keep);
    app->last_focused_editor = ta;
    g_assert_true(editor_open_dedicated(app, "a.txt", a, keep) == ta);
    g_assert_true(ta->nb == tb->nb);
    focus = gtk_root_get_focus(GTK_ROOT(the.win));
    g_assert_true(focus != NULL && (focus == keep || gtk_widget_is_ancestor(focus, keep)));
    /* Docked back: every tab in the preview; then to the panel again */
    app->editor_dedicated = TRUE;
    g_string_truncate(events, 0);
    editor_toggle_dedicated(app);
    g_assert_true(ta->nb == app->notebook);
    g_assert_true(tb->nb == app->notebook);
    g_assert_true(g_str_has_prefix(events->str, "[layout]"));
    g_assert_nonnull(strstr(events->str, "[rebuilt]"));
    editor_set_dedicated(app, TRUE);
    g_assert_true(ta->nb != app->notebook);
    g_assert_true(tb->nb == ta->nb);
    /* the tab in front kept in front (each move makes the moved one current) */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(ta->nb), gtk_notebook_page_num(GTK_NOTEBOOK(ta->nb), ta->container));
    gtk_widget_grab_focus(ta->view);
    app->last_focused_editor = ta;
    editor_set_dedicated(app, FALSE);
    g_assert_true(ta->nb == app->notebook);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, page_of(app->notebook, ta));
    g_assert_true(app->last_focused_editor == ta);
    editor_toggle_dedicated(NULL);
    GtkWidget* nb = app->notebook;
    app->notebook = NULL;
    editor_set_dedicated(app, TRUE); /* no preview notebook: nothing */
    app->notebook = nb;
    g_assert_true(ta->nb == app->notebook);
    g_free(a);
    g_free(b);
    g_free(gone);
    g_string_free(hooked, TRUE);
    world_free();
}

static void test_buffers(void) {
    if (no_display()) return;
    AppData* app = world_new();
    /* Untitled: the first free number, an extension; no notebook: none */
    EditorTab* u1 = editor_open_untitled(app, GTK_NOTEBOOK(app->notebook), EDITOR_MODE_EMACS);
    g_assert_cmpstr(u1->name, ==, "Untitled-1");
    g_assert_null(u1->path);
    g_assert_cmpint(u1->mode, ==, EDITOR_MODE_EMACS);
    g_assert_cmpstr(u1->line_ending, ==, "Unix (LF)");
    g_assert_cmpstr(u1->final_break, ==, "\n");
    g_assert_false(u1->is_buffer);
    EditorTab* u2 = editor_open_untitled_as(app, GTK_NOTEBOOK(app->notebook), EDITOR_MODE_NOTEPAD, ".md");
    g_assert_cmpstr(u2->name, ==, "Untitled-1.md");
    EditorTab* u3 = editor_open_untitled(app, GTK_NOTEBOOK(app->notebook), EDITOR_MODE_NOTEPAD);
    g_assert_cmpstr(u3->name, ==, "Untitled-2");
    g_assert_null(editor_open_untitled(app, NULL, EDITOR_MODE_NOTEPAD));
    g_assert_null(editor_open_untitled(NULL, GTK_NOTEBOOK(app->notebook), EDITOR_MODE_NOTEPAD));
    g_assert_cmpint(page_of(app->notebook, u3), ==, 3);
    g_assert_true(app->last_focused_editor == u3);
    /* In a notebook of its own; the dedicated panel hidden: shown */
    GtkWidget* own = gtk_notebook_new();
    gtk_box_append(GTK_BOX(app->viewer_box), own);
    app->editor_dedicated = TRUE;
    g_string_truncate(events, 0);
    EditorTab* u4 = editor_open_untitled(app, GTK_NOTEBOOK(own), EDITOR_MODE_NOTEPAD);
    g_assert_true(app->last_focused_editor == u4);
    g_assert_true(gtk_widget_get_visible(app->editor_box));
    g_assert_nonnull(strstr(events->str, "[rebuilt]"));
    app->editor_dedicated = FALSE;
    gtk_widget_set_visible(app->editor_box, FALSE);
    app->last_focused_editor = u3;
    /* A named buffer: once; its mode */
    EditorTab* s = editor_open_buffer(app, "*scratch*", EDITOR_MODE_EMACS);
    g_assert_nonnull(s);
    g_assert_true(s->is_buffer);
    g_assert_null(s->path);
    g_assert_cmpint(s->mode, ==, EDITOR_MODE_EMACS);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    g_assert_true(editor_open_buffer(app, "*scratch*", EDITOR_MODE_VIM) == s);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, page_of(app->notebook, s));
    g_assert_null(editor_open_buffer(app, NULL, EDITOR_MODE_EMACS));
    g_assert_null(editor_open_buffer(NULL, "*x*", EDITOR_MODE_EMACS));
    GtkWidget* nb = app->notebook;
    app->notebook = NULL;
    app->last_focused_editor = NULL;
    g_assert_null(editor_open_buffer(app, "*other*", EDITOR_MODE_EMACS));
    app->notebook = nb;
    /* A file of the configuration folder: a buffer, saved as it changes */
    gchar* cfg = g_build_filename(g_get_user_config_dir(), "test_editor-notes.txt", NULL);
    g_mkdir_with_parents(g_get_user_config_dir(), 0700);
    g_assert_true(g_file_set_contents(cfg, "note\n", -1, NULL));
    editor_open_file(app, "notes.txt", cfg);
    EditorTab* n = editor_find_tab(app, cfg);
    g_assert_nonnull(n);
    g_assert_true(n->is_buffer);
    gtk_text_buffer_set_text(n->buffer, "changed", -1);
    g_assert_false(gtk_text_buffer_get_modified(n->buffer)); /* written at once */
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(cfg, &text, NULL, NULL));
    g_assert_cmpstr(text, ==, "changed\n");
    g_free(text);
    /* save_all_buffers: the buffers with a file written */
    n->is_buffer = FALSE; /* (not at once) */
    gtk_text_buffer_set_text(n->buffer, "later", -1);
    n->is_buffer = TRUE;
    editor_save_all_buffers(app);
    editor_save_all_buffers(NULL);
    g_assert_false(gtk_text_buffer_get_modified(n->buffer));
    g_assert_true(g_file_get_contents(cfg, &text, NULL, NULL));
    g_assert_cmpstr(text, ==, "later\n");
    g_free(text);
    /* A new tab while dedicated and the panel hidden: the panel shown, the
     * workspace dedicated too */
    app->editor_dedicated = TRUE;
    app->workspaces[0].editor_dedicated = FALSE;
    gtk_widget_set_visible(app->editor_box, FALSE);
    g_assert_nonnull(editor_open_buffer(app, "*new*", EDITOR_MODE_EMACS));
    g_assert_true(gtk_widget_get_visible(app->editor_box));
    g_assert_true(app->workspaces[0].editor_dedicated);
    app->editor_dedicated = FALSE;
    gtk_widget_set_visible(app->editor_box, FALSE);
    /* the handler without a tab */
    on_editor_modified_changed(n->buffer, NULL);
    g_unlink(cfg);
    g_free(cfg);
    world_free();
}

static void test_open_at(void) {
    if (no_display()) return;
    AppData* app = world_new();
    gchar* a = file_in("a.txt", "first\nsecond é line\nlast\n");
    /* Not open: opened, the cursor placed and focused */
    EditorTab* t = editor_open_at(app, a, 1, 3);
    g_assert_nonnull(t);
    gint line, index;
    cursor(t, &line, &index);
    g_assert_cmpint(line, ==, 1);
    g_assert_cmpint(index, ==, 3);
    g_assert_true(app->last_focused_editor == t);
    /* Clamped: the last line, the line's end; negative: the start */
    g_assert_true(editor_open_at(app, a, 9, 99) == t);
    cursor(t, &line, &index);
    g_assert_cmpint(line, ==, 2);
    g_assert_cmpint(index, ==, 4);
    editor_open_at(app, a, 1, 99);
    cursor(t, &line, &index);
    g_assert_cmpint(line, ==, 1);
    g_assert_cmpint(index, ==, 14);
    editor_open_at(app, a, -3, -2);
    cursor(t, &line, &index);
    g_assert_cmpint(line, ==, 0);
    g_assert_cmpint(index, ==, 0);
    /* Inside "é" (bytes 7 and 8): its start */
    editor_open_at(app, a, 1, 8);
    cursor(t, &line, &index);
    g_assert_cmpint(line, ==, 1);
    g_assert_cmpint(index, ==, 7);
    /* Already open elsewhere: switched to */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    app->last_focused_editor = NULL;
    g_assert_true(editor_open_at(app, a, 0, 2) == t);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 1);
    g_assert_true(app->last_focused_editor == t);
    /* Missing, a folder, NULL: nothing */
    gchar* gone = g_build_filename(the.dir, "gone.txt", NULL);
    gtk_text_buffer_set_text(app->buffer, "", -1);
    g_assert_null(editor_open_at(app, gone, 0, 0));
    g_assert_null(editor_open_at(app, the.dir, 0, 0));
    ASSERT_TEXT(app->buffer, ""); /* not tried: nothing said */
    g_assert_null(editor_open_at(app, NULL, 0, 0));
    g_assert_null(editor_open_at(NULL, a, 0, 0));
    /* A media file: previewed only */
    gchar* png = g_build_filename(the.dir, "pic.png", NULL);
    g_assert_true(g_file_set_contents(png, "\x89PNG\r\n\x1a\n\0\0\0\rIHDR", 16, NULL));
    g_assert_null(editor_open_at(app, png, 0, 0));
    /* center_cursor: scrolls a long text to the cursor */
    GString* lines = g_string_new(NULL);
    for (gint i = 0; i < 400; i++) g_string_append_printf(lines, "line %d\n", i);
    gchar* longf = file_in("long.txt", lines->str);
    g_string_free(lines, TRUE);
    EditorTab* lt = editor_open_at(app, longf, 300, 0);
    g_assert_nonnull(lt);
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(lt->view));
    for (gint i = 0; i < 100 && gtk_adjustment_get_value(v) == 0; i++) spin(20);
    g_assert_cmpfloat(gtk_adjustment_get_value(v), >, 0);
    editor_center_cursor(NULL);
    g_free(a);
    g_free(gone);
    g_free(png);
    g_free(longf);
    world_free();
}

static void test_views(void) {
    if (no_display()) return;
    AppData* app = world_new();
    gchar* a = file_in("a.txt", "abc\n");
    editor_open_file(app, "a.txt", a);
    EditorTab* t = editor_find_tab(app, a);
    /* Line numbers toggled */
    gboolean numbers = diff_gutter_get_line_numbers(t->view);
    editor_toggle_line_numbers(app, t);
    g_assert_cmpint(diff_gutter_get_line_numbers(t->view), ==, !numbers);
    app->last_focused_editor = t;
    editor_toggle_line_numbers(app, NULL); /* the current tab */
    g_assert_cmpint(diff_gutter_get_line_numbers(t->view), ==, numbers);
    /* Split: the preview tab moved to the panel first, a second view of
     * the file in a notebook right of it, alike */
    gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(t->view), GTK_WRAP_WORD);
    editor_split_tab(app, t, EDITOR_MOVE_RIGHT);
    g_assert_cmpuint(g_list_length(app->editors), ==, 2);
    EditorTab* v = g_list_last(app->editors)->data;
    g_assert_true(t->nb != app->notebook);
    g_assert_true(v->buffer == t->buffer);
    g_assert_cmpstr(v->path, ==, a);
    g_assert_cmpstr(v->name, ==, "a.txt");
    g_assert_true(v->nb != t->nb);
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(v->view)), ==, GTK_WRAP_WORD);
    g_assert_cmpint(diff_gutter_get_line_numbers(v->view), ==, diff_gutter_get_line_numbers(t->view));
    GtkWidget* paned = gtk_widget_get_parent(v->nb);
    g_assert_true(GTK_IS_PANED(paned));
    g_assert_true(gtk_orientable_get_orientation(GTK_ORIENTABLE(paned)) == GTK_ORIENTATION_HORIZONTAL);
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(paned)) == v->nb);
    g_assert_true(app->last_focused_editor == v);
    /* find_tab: the view in use */
    g_assert_true(editor_find_tab(app, a) == v);
    /* Down, left, up */
    editor_split_tab(app, t, EDITOR_MOVE_DOWN);
    EditorTab* w = g_list_last(app->editors)->data;
    paned = gtk_widget_get_parent(w->nb);
    g_assert_true(gtk_orientable_get_orientation(GTK_ORIENTABLE(paned)) == GTK_ORIENTATION_VERTICAL);
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(paned)) == w->nb);
    editor_split_tab(app, t, EDITOR_MOVE_LEFT);
    EditorTab* x = g_list_last(app->editors)->data;
    paned = gtk_widget_get_parent(x->nb);
    g_assert_true(gtk_orientable_get_orientation(GTK_ORIENTABLE(paned)) == GTK_ORIENTATION_HORIZONTAL);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(paned)) == x->nb);
    editor_split_tab(app, t, EDITOR_MOVE_UP);
    EditorTab* y = g_list_last(app->editors)->data;
    paned = gtk_widget_get_parent(y->nb);
    g_assert_true(gtk_orientable_get_orientation(GTK_ORIENTABLE(paned)) == GTK_ORIENTATION_VERTICAL);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(paned)) == y->nb);
    /* The others closed: t focused */
    g_assert_cmpint(editor_close_other_views(app, t), ==, 4);
    g_assert_cmpuint(g_list_length(app->editors), ==, 1);
    g_assert_true(app->last_focused_editor == t);
    g_assert_cmpint(editor_close_other_views(app, t), ==, 0);
    g_assert_cmpint(editor_close_other_views(NULL, t), ==, 0);
    g_assert_cmpint(editor_close_other_views(app, NULL), ==, 0);
    /* add_view into a notebook */
    EditorTab* z = editor_add_view(app, t, GTK_NOTEBOOK(t->nb));
    g_assert_true(z->nb == t->nb);
    g_assert_true(z->buffer == t->buffer);
    g_assert_cmpint(editor_close_other_views(app, z), ==, 1);
    /* No tab given: the current one */
    app->last_focused_editor = z; /* (t closed above) */
    editor_split_tab(app, NULL, EDITOR_MOVE_RIGHT);
    g_assert_cmpuint(g_list_length(app->editors), ==, 2);
    g_assert_cmpint(editor_close_other_views(app, z), ==, 1);
    /* NULL / no view: nothing */
    editor_split_tab(NULL, t, EDITOR_MOVE_RIGHT);
    app->last_focused_editor = NULL;
    GList* editors = app->editors;
    app->editors = NULL;
    editor_split_tab(app, NULL, EDITOR_MOVE_RIGHT);
    app->editors = editors;
    g_assert_cmpuint(g_list_length(app->editors), ==, 1);
    editor_toggle_line_numbers(app, NULL);
    g_free(a);
    world_free();
}

static void test_current_and_switch(void) {
    if (no_display()) return;
    AppData* app = world_new();
    g_assert_null(editor_current_tab(app));
    g_assert_null(editor_current_tab(NULL));
    gchar* a = file_in("a.txt", "a\n");
    gchar* b = file_in("b.txt", "b\n");
    editor_open_file(app, "a.txt", a);
    editor_open_file(app, "b.txt", b);
    EditorTab* ta = editor_find_tab(app, a);
    EditorTab* tb = editor_find_tab(app, b);
    /* The last focused; a stale one forgotten: the focused view, else the
     * current page, else the first */
    app->last_focused_editor = ta;
    g_assert_true(editor_current_tab(app) == ta);
    app->last_focused_editor = (EditorTab*)app; /* not a tab */
    gtk_widget_grab_focus(tb->view);
    g_assert_true(editor_current_tab(app) == tb);
    g_assert_true(app->last_focused_editor == tb);
    app->last_focused_editor = NULL;
    GtkWidget* other = gtk_entry_new();
    gtk_box_append(GTK_BOX(app->viewer_box), other);
    gtk_widget_grab_focus(other);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 2);
    app->last_focused_editor = NULL;
    g_assert_true(editor_current_tab(app) == tb); /* the preview's page */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    app->last_focused_editor = NULL;
    gtk_widget_grab_focus(other);
    EditorTab stale = {0};
    app->last_focused_editor = &stale;
    g_assert_true(editor_current_tab(app) == ta); /* the first */
    g_assert_null(app->last_focused_editor);     /* the stale one forgotten */
    /* The panel's current page first when shown */
    editor_open_dedicated(app, "b.txt", b, NULL);
    gtk_widget_grab_focus(other);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
    app->last_focused_editor = NULL;
    g_assert_true(editor_current_tab(app) == tb);
    /* switch-page: the workspace's page, the tab last focused, the status
     * refreshed once */
    editor_set_dedicated(app, FALSE);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    spin(20);
    app->last_focused_editor = NULL;
    g_string_truncate(events, 0);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), page_of(app->notebook, tb));
    g_assert_true(app->last_focused_editor == tb);
    g_assert_cmpint(app->workspaces[0].notebook_page, ==, page_of(app->notebook, tb));
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), page_of(app->notebook, ta));
    spin(20);
    g_assert_cmpstr(events->str, ==, "[status]");
    g_string_truncate(events, 0);
    /* Not while a workspace switches */
    app->switching_ws = TRUE;
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    g_assert_cmpint(app->workspaces[0].notebook_page, ==, page_of(app->notebook, ta));
    app->switching_ws = FALSE;
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), page_of(app->notebook, ta));
    /* Back to the preview showing a modified tab's file: written, the
     * preview made stale; paused: not */
    preview_path = g_strdup(a);
    gtk_text_buffer_set_text(ta->buffer, "edited", -1);
    g_string_truncate(events, 0);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    g_assert_false(gtk_text_buffer_get_modified(ta->buffer));
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(a, &text, NULL, NULL));
    g_assert_cmpstr(text, ==, "edited\n");
    g_free(text);
    g_assert_true(g_str_has_prefix(events->str, "[stale]"));
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), page_of(app->notebook, ta));
    ta->preview_paused = TRUE;
    app->file_dirty = TRUE;
    g_string_truncate(events, 0);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    g_assert_false(app->file_dirty);
    g_assert_null(strstr(events->str, "[stale]"));
    ta->preview_paused = FALSE;
    on_editor_switch_page_changed(GTK_NOTEBOOK(app->notebook), NULL, 0, NULL);
    g_free(a);
    g_free(b);
    world_free();
}

static void test_close(void) {
    if (no_display()) return;
    AppData* app = world_new();
    g_timeout_add(5, on_answer, NULL);
    gchar* a = file_in("a.txt", "a\n");
    gchar* b = file_in("b.txt", "b\n");
    gchar* c = file_in("c.txt", "c\n");
    editor_open_file(app, "a.txt", a);
    editor_open_file(app, "b.txt", b);
    editor_open_file(app, "c.txt", c);
    EditorTab* ta = editor_find_tab(app, a);
    EditorTab* tb = editor_find_tab(app, b);
    /* Unmodified: closed without a question */
    editor_close_tab(app, tb);
    g_assert_null(editor_find_tab(app, b));
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 3);
    /* Modified: asked; Cancel keeps it, OK closes */
    gtk_text_buffer_set_text(ta->buffer, "changed", -1);
    g_assert_true(gtk_text_buffer_get_modified(ta->buffer));
    answer = 0;
    quiet_status = TRUE; /* (the status refreshed as the question goes) */
    g_string_truncate(events, 0);
    editor_close_tab(app, ta);
    events_are("[asked a.txt has unsaved changes. Close anyway?]");
    g_assert_true(editor_find_tab(app, a) == ta);
    g_assert_false(editor_confirm_discard(app, ta));
    events_are("[asked a.txt has unsaved changes. Close anyway?]");
    g_assert_false(editor_confirm_discard_workspace(app, app->editors));
    events_are("[asked a.txt has unsaved changes. Close anyway?]");
    answer = 1;
    g_assert_true(editor_confirm_discard_workspace(app, app->editors));
    events_are("[asked a.txt has unsaved changes. Close anyway?]");
    g_assert_true(editor_confirm_discard(NULL, NULL));
    /* a second view keeps the changes: no question */
    EditorTab* v = editor_add_view(app, ta, GTK_NOTEBOOK(app->notebook));
    g_assert_true(editor_confirm_discard(app, ta));
    GList* both = g_list_append(g_list_append(NULL, ta), v);
    answer = 0;
    g_string_truncate(events, 0);
    g_assert_true(editor_confirm_discard_workspace(app, both)); /* the twin keeps them */
    events_are("");
    g_list_free(both);
    editor_close_tab(app, v);
    g_assert_null(strstr(events->str, "[asked")); /* not asked */
    g_string_truncate(events, 0);
    answer = 1;
    editor_close_tab(app, ta);
    g_assert_null(editor_find_tab(app, a));
    g_string_truncate(events, 0);
    /* A buffer with a file: written when it closes */
    EditorTab* tc = editor_find_tab(app, c);
    tc->is_buffer = TRUE;
    gtk_text_buffer_set_text(tc->buffer, "kept", -1); /* (written at once too) */
    editor_close_page(app, page_of(app->notebook, tc));
    g_assert_null(editor_find_tab(app, c));
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(c, &text, NULL, NULL));
    g_assert_cmpstr(text, ==, "kept\n");
    g_free(text);
    /* The current tab; the preview's file closed: the preview stale */
    editor_open_file(app, "b.txt", b);
    preview_path = g_strdup(b);
    app->file_dirty = TRUE;
    g_string_truncate(events, 0);
    editor_close_current(app);
    g_assert_null(app->editors);
    g_assert_false(app->file_dirty);
    g_assert_nonnull(strstr(events->str, "[stale]"));
    g_assert_cmpint(app->workspaces[0].notebook_page, ==, 0);
    editor_close_current(app);
    editor_close_current(NULL);
    editor_close_page(app, 0); /* the preview: no tab */
    editor_close_page(app, -1);
    editor_close_page(NULL, 1);
    editor_close_tab(app, NULL);
    /* The panel left empty: hidden */
    editor_open_dedicated(app, "b.txt", b, NULL);
    g_assert_true(gtk_widget_get_visible(app->editor_box));
    app->file_dirty = TRUE; /* (the preview shows b.txt: made stale) */
    g_string_truncate(events, 0);
    editor_close_tab(app, editor_find_tab(app, b));
    g_assert_false(app->file_dirty);
    g_assert_nonnull(strstr(events->str, "[stale]"));
    g_assert_false(gtk_widget_get_visible(app->editor_box));
    g_assert_null(gtk_widget_get_first_child(app->editor_box));
    answer = -1;
    quiet_status = FALSE;
    g_free(a);
    g_free(b);
    g_free(c);
    world_free();
}

static void test_workspace(void) {
    if (no_display()) return;
    AppData* app = world_new();
    gchar* a = file_in("a.txt", "a\n");
    gchar* b = file_in("b.txt", "b\n");
    editor_open_file(app, "a.txt", a);
    editor_open_dedicated(app, "b.txt", b, NULL);
    EditorTab* ta = editor_find_tab(app, a);
    EditorTab* tb = editor_find_tab(app, b);
    GtkWidget* panel_nb = tb->nb;
    /* Detached: the preview keeps its own page, the panel's content taken */
    GList* editors = app->editors;
    GtkWidget* panel = editor_detach_tabs(app);
    g_assert_nonnull(panel);
    g_assert_null(app->editors);
    g_assert_null(app->editor_notebook);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 1);
    g_assert_null(gtk_widget_get_first_child(app->editor_box));
    g_assert_true(gtk_widget_is_ancestor(panel_nb, panel) || panel == panel_nb);
    g_assert_null(editor_detach_tabs(NULL));
    /* Attached back */
    editor_attach_tabs(app, editors, panel);
    g_assert_true(app->editors == editors);
    g_assert_cmpint(page_of(app->notebook, ta), ==, 1);
    g_assert_true(gtk_widget_get_first_child(app->editor_box) == panel);
    g_assert_true(app->editor_notebook == panel_nb);
    editor_attach_tabs(NULL, NULL, NULL);
    GtkWidget* extra = g_object_ref_sink(gtk_label_new("x"));
    editor_attach_tabs(NULL, NULL, g_object_ref(extra)); /* its reference dropped */
    g_object_unref(extra);
    /* Freed: the window's pages gone, the last focused forgotten */
    app->last_focused_editor = ta;
    editors = app->editors;
    editor_free_tabs(app, editors, TRUE);
    app->editors = NULL;
    app->workspaces[0].editors = NULL;
    g_assert_null(app->last_focused_editor);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 1);
    g_assert_null(gtk_widget_get_first_child(app->editor_box));
    editor_free_tabs(NULL, NULL, FALSE);
    g_free(a);
    g_free(b);
    world_free();
}

static void test_save(void) {
    if (no_display()) return;
    AppData* app = world_new();
    g_timeout_add(5, on_answer, NULL);
    gchar* a = file_in("a.md", "old\r\nline\r\n");
    gchar* tex = file_in("doc.tex", "x\n");
    gchar* c = file_in("code.c", "int x;\n");
    g_assert_false(editor_save_current(app)); /* no tab */
    editor_open_file(app, "a.md", a);
    spin(30); /* (the status refreshed after the switch) */
    EditorTab* t = editor_find_tab(app, a);
    gtk_text_buffer_set_text(t->buffer, "new\nlines", -1);
    g_clear_pointer(&preview_path, g_free); /* (the preview elsewhere) */
    g_string_truncate(events, 0);
    /* Written with the file's final break; the preview of
     * a renderable file updated */
    g_assert_true(editor_save_current(app));
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(a, &text, NULL, NULL));
    g_assert_cmpstr(text, ==, "new\nlines\r\n"); /* the lines as they are, the final break kept */
    g_free(text);
    g_assert_false(gtk_text_buffer_get_modified(t->buffer));
    events_are("[files][raw 0][zoom 1.0][preview a.md a.md][from editor][stale][status][latex saved a.md]");
    /* Shown already: stale only */
    g_assert_true(editor_save_current_force(app));
    events_are("[files][stale][status][latex saved a.md]");
    /* Focused again, its file shown already: nothing; another file shown:
     * this one shown */
    gtk_widget_grab_focus(app->text_view);
    spin(30);
    g_string_truncate(events, 0);
    gtk_widget_grab_focus(t->view);
    events_are("[status]"); /* (the status follows the focus) */
    gtk_widget_grab_focus(app->text_view);
    g_free(preview_path);
    preview_path = g_strdup(tex);
    gtk_widget_grab_focus(t->view);
    events_are("[raw 0][zoom 1.0][preview a.md a.md][from editor][stale][status][latex saved a.md][status]");
    /* Paused: no preview */
    editor_set_preview_paused(app, t, TRUE);
    g_assert_true(editor_preview_paused(app, a));
    g_assert_true(editor_save_current(app));
    events_are("[files]");
    g_string_truncate(events, 0);
    editor_set_preview_paused(app, t, FALSE); /* what was saved meanwhile shown */
    events_are("[stale][status][latex saved a.md]");
    /* Changed on disk: asked (Cancel: not written) */
    g_assert_true(g_file_set_contents(a, "other\n", -1, NULL));
    g_usleep(20000);
    g_assert_true(g_file_set_contents(a, "other text\n", -1, NULL));
    gtk_text_buffer_set_text(t->buffer, "mine", -1);
    answer = 0;
    g_string_truncate(events, 0);
    g_assert_false(editor_save_current(app));
    /* (the watch may ask again as it sees the change) */
    g_assert_true(g_str_has_prefix(events->str, "[asked File Changed on Disk]"));
    g_string_truncate(events, 0);
    g_assert_true(g_file_get_contents(a, &text, NULL, NULL));
    g_assert_cmpstr(text, ==, "other text\n");
    g_free(text);
    g_assert_true(editor_save_current_force(app)); /* force: written */
    g_assert_true(g_file_get_contents(a, &text, NULL, NULL));
    g_assert_cmpstr(text, ==, "mine\r\n");
    g_free(text);
    /* A LaTeX document: its PDF built, not previewed */
    g_string_truncate(events, 0);
    editor_open_file(app, "doc.tex", tex);
    g_assert_nonnull(strstr(events->str, "[latex pdf doc.tex]")); /* its PDF shown */
    spin(30); /* (the status refreshed after the switch) */
    g_string_truncate(events, 0);
    g_assert_true(editor_save_current(app));
    events_are("[files][latex saved doc.tex]");
    g_assert_true(editor_tab_updates_preview(editor_find_tab(app, tex)));
    /* Code: no preview update */
    editor_open_file(app, "code.c", c);
    spin(30); /* (the status refreshed after the switch) */
    EditorTab* tc = editor_find_tab(app, c);
    g_assert_false(editor_tab_updates_preview(tc));
    g_assert_true(editor_tab_updates_preview(t));
    g_string_truncate(events, 0);
    g_assert_true(editor_save_current(app));
    events_are("[files][latex saved code.c]");
    /* Cannot write: a notice */
    gchar* gone = g_build_filename(the.dir, "no", "where.c", NULL);
    g_free(tc->path);
    tc->path = gone;
    editor_watch_record(tc);
    gtk_text_buffer_set_text(tc->buffer, "int y;", -1);
    g_string_truncate(events, 0);
    g_assert_true(editor_save_current_force(app));
    events_are("[status]"); /* (the notice shown) */
    g_assert_true(gtk_text_buffer_get_modified(tc->buffer));
    g_assert_true(g_str_has_prefix(app_notice_get(app, NULL, NULL), "Cannot save code.c: "));
    /* No path: nothing */
    EditorTab* u = editor_open_untitled(app, GTK_NOTEBOOK(app->notebook), EDITOR_MODE_NOTEPAD);
    spin(30);
    app->last_focused_editor = u;
    g_assert_false(editor_save_current(app));
    g_assert_false(editor_tab_updates_preview(u));
    g_assert_false(editor_tab_updates_preview(NULL));
    u->is_buffer = TRUE;
    u->path = g_strdup(a);
    gchar* uname = u->name;
    u->name = g_strdup("buffer.md");
    g_assert_false(editor_tab_updates_preview(u)); /* a buffer */
    g_free(u->name);
    u->name = uname;
    g_free(u->path);
    u->path = NULL;
    u->is_buffer = FALSE;
    /* Paused for every tab; for one file's views */
    editor_set_all_preview_paused(app, TRUE);
    g_assert_true(tc->preview_paused && t->preview_paused && u->preview_paused);
    editor_set_all_preview_paused(app, FALSE);
    g_assert_false(tc->preview_paused || t->preview_paused);
    editor_set_all_preview_paused(NULL, TRUE);
    EditorTab* tv2 = editor_add_view(app, t, GTK_NOTEBOOK(app->notebook));
    editor_set_preview_paused(app, tv2, TRUE);
    g_assert_true(t->preview_paused);
    g_assert_false(tc->preview_paused);
    g_assert_false(editor_preview_paused(app, c));
    g_assert_false(editor_preview_paused(app, NULL));
    g_assert_false(editor_preview_paused(NULL, a));
    editor_set_preview_paused(NULL, t, FALSE);
    editor_set_preview_paused(app, u, FALSE); /* no path */
    g_assert_true(t->preview_paused);
    /* tab_write to another path: written, the watch not moved */
    gchar* copy = g_build_filename(the.dir, "copy.md", NULL);
    GError* error = NULL;
    g_assert_true(editor_tab_write(t, copy, &error));
    g_assert_no_error(error);
    g_assert_true(g_file_get_contents(copy, &text, NULL, NULL));
    g_assert_cmpstr(text, ==, "mine\r\n");
    g_free(text);
    g_assert_false(editor_tab_write(t, the.dir, &error)); /* a folder */
    g_assert_nonnull(error);
    g_clear_error(&error);
    answer = -1;
    g_free(a);
    g_free(tex);
    g_free(c);
    g_free(copy);
    world_free();
}

static void test_modes_and_language(void) {
    if (no_display()) return;
    AppData* app = world_new();
    gchar* a = file_in("a.c", "int x;\n");
    editor_open_file(app, "a.c", a);
    EditorTab* t = editor_find_tab(app, a);
    editor_set_tab_mode(app, t, EDITOR_MODE_EMACS);
    g_assert_cmpint(t->mode, ==, EDITOR_MODE_EMACS);
    editor_set_tab_mode(app, t, EDITOR_MODE_VIM);
    g_assert_cmpint(t->mode, ==, EDITOR_MODE_VIM);
    editor_set_tab_mode(app, NULL, EDITOR_MODE_VIM);
#ifdef HAVE_GSV
    GtkSourceLanguage* lang = gtk_source_buffer_get_language(GTK_SOURCE_BUFFER(t->buffer));
    g_assert_nonnull(lang);
    g_assert_cmpstr(gtk_source_language_get_id(lang), ==, "c");
    editor_apply_language(t->buffer, "notes.unknownext");
    g_assert_null(gtk_source_buffer_get_language(GTK_SOURCE_BUFFER(t->buffer)));
    g_assert_false(gtk_source_buffer_get_highlight_syntax(GTK_SOURCE_BUFFER(t->buffer)));
    editor_apply_language(t->buffer, "x.py");
    g_assert_true(gtk_source_buffer_get_highlight_syntax(GTK_SOURCE_BUFFER(t->buffer)));
    g_assert_true(g_str_has_prefix(
        gtk_source_language_get_id(gtk_source_buffer_get_language(GTK_SOURCE_BUFFER(t->buffer))), "python"));
#endif
    g_free(a);
    world_free();
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    events = g_string_new(NULL);
    g_test_add_func("/editor/open", test_open);
    g_test_add_func("/editor/hook_and_dedicated", test_hook_and_dedicated);
    g_test_add_func("/editor/buffers", test_buffers);
    g_test_add_func("/editor/open_at", test_open_at);
    g_test_add_func("/editor/views", test_views);
    g_test_add_func("/editor/current_and_switch", test_current_and_switch);
    g_test_add_func("/editor/close", test_close);
    g_test_add_func("/editor/workspace", test_workspace);
    g_test_add_func("/editor/save", test_save);
    g_test_add_func("/editor/modes_and_language", test_modes_and_language);
    return g_test_run();
}

/* Unit tests of editor_watch (rust/lookin/src/editor/editor_watch.rs) on
 * real files in a temporary folder: disk changes seen (rewritten, same
 * bytes, removed, retargeted), the reload (errors, Latin-1, line ending and
 * final break on every view, cursor kept, not modified, one undo step,
 * messages per mode), the checks (auto reload of a clean Notepad buffer,
 * conflicts with the banner in Notepad and messages in Vim and Emacs,
 * reported once unless forced, the active view of a split preferred, the
 * file monitor's debounced check), the banner's buttons, the save and
 * reload dialogs answered, editor_watch_free(). diff_tab_open_texts() is
 * wrapped (C). Needs a display: skipped without one. */
#include "editor/editor_watch.h"
#include "core/app_events.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* tmp;
static GString* calls;
static gint auto_answer = -1; /* -1: no hooks */
static gint answer;           /* button of the next dialog; -1 Escape */

void __wrap_diff_tab_open_texts(AppData* app, const gchar* title, const gchar* left_label, const gchar* left_path,
                                const gchar* left_text, const gchar* right_label, const gchar* right_path,
                                const gchar* right_text, const gchar* lang_hint);
void __wrap_diff_tab_open_texts(AppData* app, const gchar* title, const gchar* left_label, const gchar* left_path,
                                const gchar* left_text, const gchar* right_label, const gchar* right_path,
                                const gchar* right_text, const gchar* lang_hint) {
    (void)app;
    (void)left_path;
    (void)right_path;
    g_string_append_printf(calls, "[diff %s|%s|%s|%s|%s|%s]", title, left_label, left_text, right_label, right_text,
                           lang_hint);
}

static gboolean hook_auto(EditorTab* tab) {
    (void)tab;
    return auto_answer;
}

static void hook_notify(EditorTab* tab, const gchar* msg, gboolean is_error) {
    g_string_append_printf(calls, "[%s: %s %d]", tab->name, msg, is_error);
}

static void use_hooks(gint a) {
    auto_answer = a;
    EditorWatchHooks hooks = {hook_auto, hook_notify};
    editor_watch_set_hooks(a < 0 ? NULL : &hooks);
}

static gchar* path_of(const gchar* name) {
    return g_build_filename(tmp, name, NULL);
}

static void put(const gchar* name, const gchar* data, gssize len) {
    gchar* p = path_of(name);
    g_usleep(2000);
    g_assert_true(g_file_set_contents(p, data, len, NULL));
    g_free(p);
}

static void drop(const gchar* name) {
    gchar* p = path_of(name);
    g_unlink(p);
    g_free(p);
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* box;
} World;

static World world(void) {
    World w = {g_new0(AppData, 1), gtk_window_new(), gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0)};
    w.app->window = GTK_WINDOW(w.win);
    gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(w.box));
    gtk_window_present(GTK_WINDOW(w.win));
    return w;
}

static EditorTab* tab_new(World* w, const gchar* name, GtkTextBuffer* shared, const gchar* text) {
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = w->app;
    t->name = g_strdup(name);
    t->path = path_of(name);
    t->buffer = shared != NULL ? g_object_ref(shared) : gtk_text_buffer_new(NULL);
    if (shared == NULL) {
        gtk_text_buffer_set_text(t->buffer, text, -1);
        gtk_text_buffer_set_modified(t->buffer, FALSE);
    }
    t->final_break = "\n";
    t->line_ending = "Unix (LF)";
    t->view = gtk_text_view_new_with_buffer(t->buffer);
    t->scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(t->scroll), t->view);
    t->container = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(t->container), t->scroll);
    gtk_box_append(GTK_BOX(w->box), t->container);
    w->app->editors = g_list_append(w->app->editors, t);
    return t;
}

static void world_free(World* w) {
    editor_watch_free(w->app);
    g_assert_null(w->app->editor_watch);
    gtk_window_destroy(GTK_WINDOW(w->win));
    for (GList* l = w->app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        g_object_unref(t->buffer);
        g_free(t->name);
        g_free(t->path);
        g_free(t);
    }
    g_list_free(w->app->editors);
    app_events_free(w->app);
    g_free(w->app);
    while (g_main_context_iteration(NULL, FALSE)) {
    }
    use_hooks(-1);
    g_string_truncate(calls, 0);
}

static gchar* text_of(EditorTab* t) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(t->buffer, &a, &b);
    return gtk_text_buffer_get_text(t->buffer, &a, &b, TRUE);
}

static void check_text(EditorTab* t, const gchar* want) {
    gchar* s = text_of(t);
    g_assert_cmpstr(s, ==, want);
    g_free(s);
}

static void check_calls(const gchar* want) {
    g_assert_cmpstr(calls->str, ==, want);
    g_string_truncate(calls, 0);
}

static GtkWidget* banner(EditorTab* t) {
    GtkWidget* b = gtk_widget_get_first_child(t->container);
    return b == t->scroll ? NULL : b;
}

/* The banner shown: its text, else NULL; buttons' visibility in *shown */
static const gchar* banner_text(EditorTab* t, gchar* shown) {
    GtkWidget* b = banner(t);
    if (b == NULL || !gtk_widget_get_visible(b)) return NULL;
    GtkWidget* label = gtk_widget_get_first_child(b);
    gint i = 0;
    for (GtkWidget* c = gtk_widget_get_next_sibling(label); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        shown[i++] = gtk_widget_get_visible(c) ? '1' : '0';
    }
    shown[i] = '\0';
    return gtk_label_get_text(GTK_LABEL(label));
}

static GtkWidget* button(EditorTab* t, gint k) {
    GtkWidget* c = gtk_widget_get_first_child(banner(t));
    for (gint i = 0; i <= k; i++) c = gtk_widget_get_next_sibling(c);
    return c;
}

static gint cursor(EditorTab* t) {
    GtkTextIter c;
    gtk_text_buffer_get_iter_at_mark(t->buffer, &c, gtk_text_buffer_get_insert(t->buffer));
    return gtk_text_iter_get_offset(&c);
}

static void place(EditorTab* t, gint line, gint col) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(t->buffer, &it, line, col);
    gtk_text_buffer_place_cursor(t->buffer, &it);
}

static void test_disk_changed(void) {
    if (no_display()) return;
    World w = world();
    put("a.txt", "one\ntwo\n", -1);
    EditorTab* t = tab_new(&w, "a.txt", NULL, "one\ntwo");
    gboolean removed = TRUE;
    g_assert_false(editor_watch_disk_changed(t, &removed)); /* nothing recorded */
    g_assert_false(removed);
    editor_watch_record(t);
    g_assert_false(editor_watch_disk_changed(t, &removed));
    put("a.txt", "one\nTWO\n", -1);
    g_assert_true(editor_watch_disk_changed(t, &removed));
    g_assert_false(removed);
    g_assert_true(editor_watch_disk_changed(t, NULL));
    put("a.txt", "one\ntwo\n", -1); /* the buffer's bytes: the stamp taken */
    g_assert_false(editor_watch_disk_changed(t, &removed));
    put("a.txt", "one\ntwo", -1); /* no final break */
    g_assert_true(editor_watch_disk_changed(t, &removed));
    drop("a.txt");
    g_assert_true(editor_watch_disk_changed(t, &removed));
    g_assert_true(removed);
    g_assert_true(editor_watch_disk_changed(t, NULL));
    /* Retargeted: the new file is the one watched */
    put("b.txt", "bee\n", -1);
    g_free(t->path);
    t->path = path_of("b.txt");
    editor_watch_retarget(t);
    g_assert_false(editor_watch_disk_changed(t, &removed));
    put("a.txt", "again\n", -1);
    g_assert_false(editor_watch_disk_changed(t, &removed));
    put("b.txt", "bee2\n", -1);
    g_assert_true(editor_watch_disk_changed(t, &removed));
    g_assert_false(editor_watch_disk_changed(NULL, &removed));
    /* Over 2 MiB: never compared with the buffer (a tab without a view) */
    gsize n = 2 * 1024 * 1024 + 1;
    gchar* big = g_malloc(n + 1);
    memset(big, 'x', n);
    big[n] = '\0';
    put("big.txt", big, (gssize)n);
    EditorTab bt = {.app = w.app, .name = "big.txt", .final_break = ""};
    bt.path = path_of("big.txt");
    bt.buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(bt.buffer, big, (gint)n);
    editor_watch_record(&bt);
    put("big.txt", big, (gssize)n);
    g_assert_true(editor_watch_disk_changed(&bt, &removed));
    put("big.txt", "x", 1);
    gtk_text_buffer_set_text(bt.buffer, "x", -1);
    editor_watch_record(&bt);
    put("big.txt", "x", 1);
    g_assert_false(editor_watch_disk_changed(&bt, &removed)); /* small: compared */
    g_object_unref(bt.buffer);
    g_free(bt.path);
    g_free(big);
    world_free(&w);
}

static void on_changed(GtkTextBuffer* b, gpointer data) {
    g_string_append_printf(calls, "[changed %d]", editor_watch_is_reloading(b));
    (void)data;
}

static void test_reload(void) {
    if (no_display()) return;
    World w = world();
    use_hooks(0);
    put("r.txt", "alpha\nbeta\ngamma\n", -1);
    EditorTab* t = tab_new(&w, "r.txt", NULL, "alpha\nbeta\ngamma");
    EditorTab* split = tab_new(&w, "r.txt", t->buffer, NULL);
    t->mode = EDITOR_MODE_VIM;
    editor_watch_record(t);
    gchar* err = NULL;
    /* Errors */
    g_assert_false(editor_watch_reload_tab(w.app, NULL, TRUE, &err));
    g_assert_cmpstr(err, ==, "No file to reload");
    g_clear_pointer(&err, g_free);
    put("r.txt", "\x01\x02\x00\x03\xff\xfe", 6);
    g_assert_false(editor_watch_reload_tab(w.app, t, TRUE, &err));
    g_assert_cmpstr(err, ==, "r.txt is now a binary file: not reloaded");
    g_clear_pointer(&err, g_free);
    gchar* big = g_malloc(2 * 1024 * 1024 + 1);
    memset(big, 'x', 2 * 1024 * 1024 + 1);
    put("r.txt", big, 2 * 1024 * 1024 + 1);
    g_free(big);
    g_assert_false(editor_watch_reload_tab(w.app, t, TRUE, &err));
    g_assert_cmpstr(err, ==, "r.txt is too large to reload");
    g_clear_pointer(&err, g_free);
    drop("r.txt");
    g_assert_false(editor_watch_reload_tab(w.app, t, TRUE, &err));
    g_assert_cmpstr(err, ==, "Cannot read r.txt: file does not exist");
    g_clear_pointer(&err, g_free);
    g_assert_false(editor_watch_reload_tab(w.app, t, TRUE, NULL));
    check_text(t, "alpha\nbeta\ngamma");
    check_calls("");
    /* Reloaded: CRLF without a final break, one user action, the cursor kept */
    g_signal_connect(t->buffer, "changed", G_CALLBACK(on_changed), NULL);
    put("r.txt", "alpha\r\nBETA!\r\nc", -1);
    place(t, 1, 3);
    gtk_text_buffer_set_modified(t->buffer, TRUE);
    g_assert_true(editor_watch_reload_tab(w.app, t, TRUE, &err));
    g_assert_null(err);
    check_text(t, "alpha\r\nBETA!\r\nc");
    g_assert_cmpint(cursor(t), ==, 7 + 3);
    g_assert_false(gtk_text_buffer_get_modified(t->buffer));
    g_assert_false(editor_watch_is_reloading(t->buffer));
    g_assert_cmpstr(t->line_ending, ==, "Windows (CRLF)");
    g_assert_cmpstr(t->final_break, ==, "");
    g_assert_cmpstr(split->line_ending, ==, "Windows (CRLF)");
    g_assert_cmpstr(split->final_break, ==, "");
    check_calls("[changed 1][changed 1][r.txt: \"r.txt\" reloaded (changed on disk) 0]");
    gtk_text_buffer_undo(t->buffer);
    check_text(t, "alpha\nbeta\ngamma");
    g_string_truncate(calls, 0);
    /* Latin-1, the cursor clamped to the shorter line then the last line */
    put("r.txt", "caf\xe9\nab\n", -1);
    place(t, 1, 4);
    t->mode = EDITOR_MODE_EMACS;
    g_assert_true(editor_watch_reload_tab(w.app, t, TRUE, NULL));
    check_text(t, "café\nab");
    g_assert_cmpint(cursor(t), ==, 7);
    g_assert_cmpstr(t->final_break, ==, "\n");
    check_calls("[changed 1][changed 1][r.txt: Reverted buffer 'r.txt' 0]");
    put("r.txt", "x\nab\ny\n", -1); /* past a middle line's end: at its end */
    gtk_text_buffer_set_text(t->buffer, "line zero\nlong line one\nz", -1);
    place(t, 1, 9);
    g_assert_true(editor_watch_reload_tab(w.app, t, FALSE, NULL));
    g_assert_cmpint(cursor(t), ==, 4);
    g_string_truncate(calls, 0);
    put("r.txt", "x\n", -1);
    place(t, 1, 1);
    t->mode = EDITOR_MODE_ORGMODE;
    g_assert_true(editor_watch_reload_tab(w.app, t, TRUE, NULL));
    g_assert_cmpint(cursor(t), ==, 1);
    put("r.txt", "x\n\nlong line\n", -1);
    place(t, 0, 0);
    g_assert_true(editor_watch_reload_tab(w.app, t, TRUE, NULL));
    g_assert_cmpint(cursor(t), ==, 0);
    check_calls("[changed 1][changed 1][r.txt: Reverted buffer 'r.txt' 0][changed 1][changed 1]"
                "[r.txt: Reverted buffer 'r.txt' 0]");
    /* Notepad, without notice; without app: only this tab's fields */
    t->mode = EDITOR_MODE_NOTEPAD;
    g_free(t->name);
    t->name = NULL;
    put("r.txt", "n\r\n", -1);
    g_assert_true(editor_watch_reload_tab(w.app, t, TRUE, NULL));
    g_assert_true(editor_watch_reload_tab(w.app, t, FALSE, NULL));
    gchar* want = g_strdup_printf("[changed 1][changed 1][(null): Reloaded %s (changed on disk) 0][changed 1][changed 1]",
                                  t->path);
    check_calls(want);
    g_free(want);
    split->final_break = "\n";
    t->final_break = "\n";
    g_assert_true(editor_watch_reload_tab(NULL, t, FALSE, NULL));
    g_assert_cmpstr(t->final_break, ==, "\r\n");
    g_assert_cmpstr(split->final_break, ==, "\n");
    t->name = g_strdup("r.txt");
    world_free(&w);
}

static void test_notice_default(void) {
    if (no_display()) return;
    World w = world();
    put("d.txt", "d\n", -1);
    EditorTab* t = tab_new(&w, "d.txt", NULL, "d");
    editor_watch_record(t);
    put("d.txt", "dd\n", -1);
    g_assert_true(editor_watch_reload_tab(w.app, t, TRUE, NULL)); /* no hooks: app_notice() */
    g_assert_cmpstr(app_notice_get(w.app, NULL, NULL), ==, "Reloaded d.txt (changed on disk)");
    world_free(&w);
}

static void test_check(void) {
    if (no_display()) return;
    World w = world();
    put("c.txt", "c1\n", -1);
    EditorTab* t = tab_new(&w, "c.txt", NULL, "c1");
    gchar shown[8];
    /* Not recorded yet: recorded */
    editor_watch_check_tab(w.app, t, FALSE);
    g_assert_false(editor_watch_disk_changed(t, NULL));
    /* A clean Notepad buffer: reloaded in place */
    put("c.txt", "c2\n", -1);
    editor_watch_check_tab(w.app, t, FALSE);
    check_text(t, "c2");
    g_assert_null(banner_text(t, shown));
    /* Modified: the banner */
    gtk_text_buffer_set_modified(t->buffer, TRUE);
    put("c.txt", "c3\n", -1);
    editor_watch_check_tab(w.app, t, FALSE);
    check_text(t, "c2");
    g_assert_cmpstr(banner_text(t, shown), ==, "This file changed on disk.");
    g_assert_cmpstr(shown, ==, "111");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(button(t, 2))), ==, "Keep Mine");
    /* Back to the stamp's bytes on disk: the conflict cleared */
    put("c.txt", "c2\n", -1);
    editor_watch_check_tab(w.app, t, FALSE);
    g_assert_null(banner_text(t, shown));
    /* Removed */
    drop("c.txt");
    editor_watch_check_tab(w.app, t, FALSE);
    g_assert_cmpstr(banner_text(t, shown), ==, "This file was removed from disk.");
    g_assert_cmpstr(shown, ==, "001");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(button(t, 2))), ==, "Keep");
    /* Other modes: no banner; messages once, again when forced */
    use_hooks(0);
    t->mode = EDITOR_MODE_VIM;
    editor_watch_sync_view(t);
    g_assert_null(banner_text(t, shown));
    editor_watch_check_tab(w.app, t, FALSE); /* this stamp reported already (in Notepad: no message) */
    check_calls("");
    editor_watch_check_tab(w.app, t, TRUE);
    check_calls("[c.txt: W12: Warning: File \"c.txt\" no longer exists 1]");
    editor_watch_check_tab(w.app, t, FALSE);
    check_calls("");
    put("c.txt", "c4\n", -1);
    editor_watch_check_tab(w.app, t, FALSE);
    check_calls("[c.txt: W11: Warning: File \"c.txt\" has changed since editing started (use :e! to reload) 1]");
    t->mode = EDITOR_MODE_EMACS;
    put("c.txt", "c5\n", -1);
    editor_watch_check_tab(w.app, t, FALSE);
    check_calls("[c.txt: c.txt changed on disk; type M-x revert-buffer to reload 0]");
    drop("c.txt");
    t->mode = EDITOR_MODE_ORGMODE;
    editor_watch_check_tab(w.app, t, FALSE);
    check_calls("[c.txt: c.txt no longer exists on disk 0]");
    /* The hook's auto reload: a clean Emacs buffer reloaded, or not */
    put("c.txt", "c6\n", -1);
    gtk_text_buffer_set_modified(t->buffer, FALSE);
    editor_watch_check_tab(w.app, t, FALSE);
    check_calls("[c.txt: c.txt changed on disk; type M-x revert-buffer to reload 0]");
    use_hooks(1);
    editor_watch_check_tab(w.app, t, FALSE);
    check_text(t, "c6");
    check_calls("[c.txt: Reverted buffer 'c.txt' 0]");
    /* A reload failing: the conflict, the error */
    put("c.txt", "\x01\x00\xff", 3);
    t->mode = EDITOR_MODE_NOTEPAD;
    editor_watch_check_tab(w.app, t, FALSE);
    check_calls("[c.txt: c.txt is now a binary file: not reloaded 1]");
    g_assert_cmpstr(banner_text(t, shown), ==, "This file changed on disk.");
    editor_watch_check_tab(NULL, t, FALSE);
    editor_watch_check_tab(w.app, NULL, FALSE);
    world_free(&w);
}

static void test_banner_buttons(void) {
    if (no_display()) return;
    World w = world();
    put("b.txt", "disk\n", -1);
    EditorTab* t = tab_new(&w, "b.txt", NULL, "mine");
    editor_watch_record(t);
    gtk_text_buffer_set_modified(t->buffer, TRUE);
    put("b.txt", "disk \xe9\n", -1);
    editor_watch_check_tab(w.app, t, FALSE);
    gchar shown[8];
    g_assert_nonnull(banner_text(t, shown));
    g_signal_emit_by_name(button(t, 0), "clicked"); /* Compare */
    /* Not UTF-8: converted (too short to tell Latin-1: a replacement character) */
    check_calls("[diff b.txt (Disk ↔ Buffer)|b.txt (On Disk)|disk \357\277\275\n|b.txt (Current Buffer)|mine|b.txt]");
    g_signal_emit_by_name(button(t, 2), "clicked"); /* Keep Mine */
    g_assert_null(banner_text(t, shown));
    editor_watch_check_tab(w.app, t, FALSE);
    g_assert_null(banner_text(t, shown));
    check_text(t, "mine");
    put("b.txt", "disk2\n", -1);
    editor_watch_check_tab(w.app, t, FALSE);
    g_assert_nonnull(banner_text(t, shown));
    g_signal_emit_by_name(button(t, 1), "clicked"); /* Reload */
    check_text(t, "disk2");
    g_assert_null(banner_text(t, shown));
    g_assert_cmpstr(app_notice_get(w.app, NULL, NULL), ==, "Reloaded b.txt (changed on disk)");
    /* Reload failing: the error noticed */
    gtk_text_buffer_set_modified(t->buffer, TRUE);
    put("b.txt", "disk3\n", -1);
    editor_watch_check_tab(w.app, t, FALSE);
    put("b.txt", "\x01\x00\xff", 3);
    g_signal_emit_by_name(button(t, 1), "clicked");
    g_assert_cmpstr(app_notice_get(w.app, NULL, NULL), ==, "b.txt is now a binary file: not reloaded");
    world_free(&w);
}

static void test_check_all(void) {
    if (no_display()) return;
    World w = world();
    use_hooks(0);
    put("s.txt", "s\n", -1);
    put("u.txt", "u\n", -1);
    EditorTab* active = tab_new(&w, "s.txt", NULL, "s");
    EditorTab* passive = tab_new(&w, "s.txt", active->buffer, NULL);
    EditorTab* other = tab_new(&w, "u.txt", NULL, "u");
    g_free(passive->name);
    passive->name = g_strdup("passive");
    passive->view_passive = TRUE;
    active->mode = EDITOR_MODE_VIM;
    passive->mode = EDITOR_MODE_EMACS;
    other->mode = EDITOR_MODE_EMACS;
    editor_watch_check_all(w.app); /* records */
    put("s.txt", "s2\n", -1);
    editor_watch_check_all(w.app);
    check_calls("[s.txt: W11: Warning: File \"s.txt\" has changed since editing started (use :e! to reload) 1]");
    /* The passive view first in the list: the active one still checked */
    w.app->editors = g_list_remove(w.app->editors, active);
    w.app->editors = g_list_append(w.app->editors, active);
    editor_watch_check_all(w.app);
    check_calls("");
    put("s.txt", "s3\n", -1);
    editor_watch_check_all(w.app);
    check_calls("[s.txt: W11: Warning: File \"s.txt\" has changed since editing started (use :e! to reload) 1]");
    /* The monitor: a change seen without a call, after the debounce */
    use_hooks(1);
    put("u.txt", "u2\n", -1);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    gchar* s = NULL;
    while (g_get_monotonic_time() < end) {
        g_free(s);
        s = text_of(other);
        if (strcmp(s, "u2") == 0) break;
        g_main_context_iteration(NULL, FALSE);
        g_usleep(2000);
    }
    g_assert_cmpstr(s, ==, "u2");
    g_free(s);
    /* After editor_watch_free(): no more */
    editor_watch_free(w.app);
    put("u.txt", "u3\n", -1);
    end = g_get_monotonic_time() + 400 * 1000;
    while (g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(2000);
    }
    check_text(other, "u2");
    world_free(&w);
}

static gboolean answer_dialog(gpointer data) {
    World* w = data;
    GtkWidget* d = NULL;
    GtkWidget* stack[64];
    gint n = 0;
    stack[n++] = w->win;
    while (n > 0 && d == NULL) {
        GtkWidget* x = stack[--n];
        if (G_TYPE_CHECK_INSTANCE_TYPE(x, APP_TYPE_DIALOG) && gtk_widget_get_visible(x)) d = x;
        for (GtkWidget* c = gtk_widget_get_first_child(x); c != NULL && n < 64; c = gtk_widget_get_next_sibling(c)) {
            stack[n++] = c;
        }
    }
    if (d == NULL) return G_SOURCE_CONTINUE;
    /* The buttons in their order, the message */
    GPtrArray* buttons = g_ptr_array_new();
    n = 0;
    stack[n++] = d;
    while (n > 0) {
        GtkWidget* x = stack[--n];
        if (GTK_IS_BUTTON(x)) g_ptr_array_insert(buttons, 0, x);
        if (GTK_IS_LABEL(x) && gtk_label_get_wrap(GTK_LABEL(x))) {
            g_string_append_printf(calls, "{%s}", gtk_label_get_text(GTK_LABEL(x)));
        }
        for (GtkWidget* c = gtk_widget_get_first_child(x); c != NULL && n < 64; c = gtk_widget_get_next_sibling(c)) {
            stack[n++] = c;
        }
    }
    for (guint i = 0; i < buttons->len; i++) {
        const gchar* l = gtk_button_get_label(buttons->pdata[i]);
        if (l != NULL) g_string_append_printf(calls, "<%s>", l);
    }
    if (answer < 0) {
        app_dialog_response(APP_DIALOG(d), APP_RESPONSE_DELETE_EVENT);
    } else {
        GtkWidget* b = NULL;
        gint k = 0;
        for (guint i = 0; i < buttons->len; i++) {
            if (gtk_button_get_label(buttons->pdata[i]) != NULL && k++ == answer) b = buttons->pdata[i];
        }
        g_signal_emit_by_name(b, "clicked");
    }
    g_ptr_array_free(buttons, TRUE);
    return G_SOURCE_CONTINUE;
}

static void test_before_save(void) {
    if (no_display()) return;
    World w = world();
    guint src = g_timeout_add(10, answer_dialog, &w);
    put("v.txt", "v\n", -1);
    EditorTab* t = tab_new(&w, "v.txt", NULL, "mine");
    g_assert_cmpint(editor_watch_before_save(w.app, t), ==, EDITOR_WATCH_SAVE_OK); /* no stamp */
    editor_watch_record(t);
    g_assert_cmpint(editor_watch_before_save(w.app, t), ==, EDITOR_WATCH_SAVE_OK);
    check_calls("");
    put("v.txt", "v2\n", -1);
    answer = 0;
    g_assert_cmpint(editor_watch_before_save(w.app, t), ==, EDITOR_WATCH_SAVE_CANCEL);
    check_calls("{“v.txt” has changed on disk since it was opened. Overwrite it with your changes, or reload from "
                "disk?}<_Cancel><_Reload><_Overwrite>");
    answer = -1;
    g_assert_cmpint(editor_watch_before_save(w.app, t), ==, EDITOR_WATCH_SAVE_CANCEL);
    g_string_truncate(calls, 0);
    answer = 2;
    g_assert_cmpint(editor_watch_before_save(w.app, t), ==, EDITOR_WATCH_SAVE_OK);
    check_text(t, "mine");
    g_string_truncate(calls, 0);
    answer = 1;
    g_assert_cmpint(editor_watch_before_save(w.app, t), ==, EDITOR_WATCH_SAVE_RELOADED);
    check_text(t, "v2");
    g_assert_cmpstr(app_notice_get(w.app, NULL, NULL), ==, "Reloaded v.txt (changed on disk)");
    g_string_truncate(calls, 0);
    drop("v.txt");
    answer = 1;
    g_assert_cmpint(editor_watch_before_save(w.app, t), ==, EDITOR_WATCH_SAVE_OK);
    check_calls("{“v.txt” was removed from disk. Save the current buffer anyway?}<_Cancel><_Save>");
    g_assert_cmpint(editor_watch_before_save(NULL, t), ==, EDITOR_WATCH_SAVE_OK);
    check_calls("");
    g_source_remove(src);
    world_free(&w);
}

static void test_reload_interactive(void) {
    if (no_display()) return;
    World w = world();
    guint src = g_timeout_add(10, answer_dialog, &w);
    use_hooks(0);
    put("i.txt", "disk\n", -1);
    EditorTab* t = tab_new(&w, "i.txt", NULL, "mine");
    gtk_text_buffer_set_modified(t->buffer, TRUE);
    answer = 0;
    editor_watch_reload_interactive(w.app, t);
    check_calls("{Discard unsaved changes in “i.txt” and reload from disk?}<_Cancel><_Reload>");
    check_text(t, "mine");
    answer = 1;
    editor_watch_reload_interactive(w.app, t);
    check_text(t, "disk");
    check_calls("{Discard unsaved changes in “i.txt” and reload from disk?}<_Cancel><_Reload>"
                "[i.txt: Reloaded i.txt (changed on disk) 0]");
    /* A buffer tab (*scratch*): no question */
    gtk_text_buffer_set_text(t->buffer, "mine", -1);
    t->is_buffer = TRUE;
    editor_watch_reload_interactive(w.app, t);
    check_text(t, "disk");
    check_calls("[i.txt: Reloaded i.txt (changed on disk) 0]");
    drop("i.txt");
    editor_watch_reload_interactive(w.app, t);
    check_calls("[i.txt: Cannot read i.txt: file does not exist 1]");
    g_source_remove(src);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    tmp = g_dir_make_tmp("editor_watch_XXXXXX", NULL);
    calls = g_string_new(NULL);
    g_test_add_func("/editor_watch/disk_changed", test_disk_changed);
    g_test_add_func("/editor_watch/reload", test_reload);
    g_test_add_func("/editor_watch/notice_default", test_notice_default);
    g_test_add_func("/editor_watch/check", test_check);
    g_test_add_func("/editor_watch/banner_buttons", test_banner_buttons);
    g_test_add_func("/editor_watch/check_all", test_check_all);
    g_test_add_func("/editor_watch/before_save", test_before_save);
    g_test_add_func("/editor_watch/reload_interactive", test_reload_interactive);
    int rc = g_test_run();
    gchar* argv_rm[] = {"rm", "-rf", tmp, NULL};
    g_spawn_sync(NULL, argv_rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    return rc;
}

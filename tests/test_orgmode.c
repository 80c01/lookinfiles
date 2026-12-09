/* Unit tests of orgmode (rust/lookin/src/org/orgmode.rs): the heading
 * level, TODO cycling and checkbox toggling written back to the Org file
 * (statistics cookies updated, lines that do not apply, missing files),
 * the GtkSourceView spec installed, rewritten when older and left alone
 * when current, and with a display the Org tags with their values, a
 * document shown with its line maps, and the viewer keys (Tab, Shift+Tab, t, Space; modifiers, a raw
 * preview and another file ignored). */
#include "org/orgmode.h"
#include "org/org_fold.h"
#include "core/app_events.h"
#include "preview/preview_state.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <stdlib.h>
#include <string.h>
#include <utime.h>

static gchar* tmp_dir;
static gint stale;

static void on_stale(AppData* app) {
    (void)app;
    stale++;
}

static gchar* write_org(const gchar* text) {
    gchar* path = g_build_filename(tmp_dir, "doc.org", NULL);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    return path;
}

static gchar* read_file(const gchar* path) {
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(path, &text, NULL, NULL));
    return text;
}

static void test_heading_level(void) {
    g_assert_cmpint(orgmode_heading_level("** Title"), ==, 2);
    g_assert_cmpint(orgmode_heading_level("* "), ==, 1);
    g_assert_cmpint(orgmode_heading_level("*bold*"), ==, 0);
    g_assert_cmpint(orgmode_heading_level(" * x"), ==, 0);
    g_assert_cmpint(orgmode_heading_level(NULL), ==, 0);
}

static void test_file_edits(void) {
    gchar* path = write_org("* TODO a\n* b [0/2]\n- [ ] x\n- [ ] y\n");
    g_assert_true(orgmode_cycle_todo_at_line(path, 0));
    gchar* text = read_file(path);
    g_assert_true(g_str_has_prefix(text, "* DONE a\n"));
    g_free(text);
    /* not a heading, out of range: nothing written */
    g_assert_false(orgmode_cycle_todo_at_line(path, 2));
    g_assert_false(orgmode_cycle_todo_at_line(path, -1));
    g_assert_false(orgmode_cycle_todo_at_line(path, 99));
    g_assert_true(orgmode_toggle_checkbox_at_line(path, 2));
    text = read_file(path);
    g_assert_nonnull(strstr(text, "* b [1/2]\n- [X] x\n- [ ] y\n"));
    g_free(text);
    g_assert_false(orgmode_toggle_checkbox_at_line(path, 1));
    g_assert_false(orgmode_toggle_checkbox_at_line(NULL, 2));
    g_assert_false(orgmode_cycle_todo_at_line("/nonexistent/doc.org", 0));
    g_unlink(path);
    g_free(path);
}

static void test_spec(void) {
    gchar* spec = g_build_filename(g_get_user_data_dir(), "gtksourceview-5", "language-specs", "org.lang", NULL);
    orgmode_install_gtksourceview_spec();
    gchar* text = read_file(spec);
    g_assert_true(g_str_has_prefix(text, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<language id=\"org\""));
    g_assert_true(g_str_has_suffix(text, "</language>\n"));
    gsize len = strlen(text);
    g_free(text);
    g_assert_true(g_file_set_contents(spec, "<old/>", -1, NULL));
    orgmode_install_gtksourceview_spec();
    text = read_file(spec);
    g_assert_cmpuint(strlen(text), ==, len);
    g_free(text);
    /* the current spec is not written again */
    struct utimbuf old = {1000000, 1000000};
    g_assert_cmpint(utime(spec, &old), ==, 0);
    orgmode_install_gtksourceview_spec();
    GStatBuf st;
    g_assert_cmpint(g_stat(spec, &st), ==, 0);
    g_assert_cmpint(st.st_mtime, ==, 1000000);
    g_unlink(spec);
    g_free(spec);
}

static void test_tags(void) {
    if (no_display()) return;
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    ensure_orgmode_tags(buf);
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(buf);
    g_assert_cmpint(gtk_text_tag_table_get_size(table), ==, 42);
    gdouble scale = 0;
    gint weight = 0, left = 0, right = 0, underline = 0;
    gboolean strike = FALSE;
    g_object_get(gtk_text_tag_table_lookup(table, "org_h1"), "scale", &scale, "weight", &weight, NULL);
    g_assert_cmpfloat(scale, ==, 1.35);
    g_assert_cmpint(weight, ==, PANGO_WEIGHT_BOLD);
    g_object_get(gtk_text_tag_table_lookup(table, "org_cancelled"), "strikethrough", &strike, NULL);
    g_assert_true(strike);
    g_object_get(gtk_text_tag_table_lookup(table, "org_timestamp"), "underline", &underline, NULL);
    g_assert_cmpint(underline, ==, PANGO_UNDERLINE_SINGLE);
    g_object_get(gtk_text_tag_table_lookup(table, "org_src_block"), "left-margin", &left, "right-margin", &right, NULL);
    g_assert_cmpint(left, ==, 24);
    g_assert_cmpint(right, ==, 24);
    g_object_get(gtk_text_tag_table_lookup(table, "org_tag"), "scale", &scale, NULL);
    g_assert_cmpfloat(scale, ==, 0.85);
    ensure_orgmode_tags(buf);
    g_assert_cmpint(gtk_text_tag_table_get_size(table), ==, 42);
    g_object_unref(buf);
}

static gchar* buffer_text(GtkTextBuffer* buf) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    return gtk_text_buffer_get_text(buf, &a, &b, TRUE);
}

static void test_render(void) {
    if (no_display()) return;
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    render_orgmode_to_buffer(buf, NULL, "* TODO a\n- [ ] x", NULL, FALSE, NULL, 0, NULL, 0);
    gchar* text = buffer_text(buf);
    g_assert_cmpstr(text, ==, "▼  TODO  a\n  ☐ x\n");
    g_free(text);
    GPtrArray* maps = g_object_get_data(G_OBJECT(buf), "org_line_maps");
    g_assert_nonnull(maps);
    g_assert_cmpuint(maps->len, ==, 2);
    render_orgmode_to_buffer(buf, NULL, NULL, NULL, FALSE, NULL, 0, NULL, 0);
    text = buffer_text(buf);
    g_assert_cmpstr(text, ==, "▼  TODO  a\n  ☐ x\n");
    g_free(text);
    render_orgmode_to_buffer(NULL, NULL, "* a", NULL, FALSE, NULL, 0, NULL, 0);
    g_object_unref(buf);
}

static void cursor_at(AppData* app, gint line) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(app->buffer, &it, line);
    gtk_text_buffer_place_cursor(app->buffer, &it);
}

static void show(AppData* app, const gchar* path) {
    gchar* text = read_file(path);
    gint global = 0;
    GHashTable* folded = org_fold_state(app, &global);
    render_orgmode_to_buffer(app->buffer, NULL, text, path, FALSE, "doc.org", 0, folded, global);
    g_free(text);
}

static void test_keys(void) {
    if (no_display()) return;
    gchar* path = write_org("* TODO a\n- [ ] x\n* b");
    AppData* app = g_new0(AppData, 1);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    app->buffer = gtk_text_buffer_new(NULL);
    preview_state_set_file(app, path, "doc.org");
    show(app, path);
    stale = 0;
    gint global = -1;

    /* Space on the checkbox line toggles it in the file */
    cursor_at(app, 1);
    g_assert_false(orgmode_handle_viewer_key(app, GDK_KEY_space, GDK_CONTROL_MASK));
    g_assert_true(orgmode_handle_viewer_key(app, GDK_KEY_space, 0));
    g_assert_cmpint(stale, ==, 1);
    gchar* text = read_file(path);
    g_assert_cmpstr(text, ==, "* TODO a\n- [X] x\n* b");
    g_free(text);
    /* Space elsewhere, t off a heading: not handled */
    cursor_at(app, 0);
    g_assert_false(orgmode_handle_viewer_key(app, GDK_KEY_Return, 0));
    cursor_at(app, 1);
    g_assert_false(orgmode_handle_viewer_key(app, GDK_KEY_t, 0));
    /* t on the heading cycles its keyword */
    cursor_at(app, 0);
    g_assert_false(orgmode_handle_viewer_key(app, GDK_KEY_t, GDK_ALT_MASK));
    g_assert_true(orgmode_handle_viewer_key(app, GDK_KEY_t, 0));
    text = read_file(path);
    g_assert_true(g_str_has_prefix(text, "* DONE a\n"));
    g_free(text);
    /* Tab on a heading folds it; off a heading cycles the global state */
    show(app, path);
    cursor_at(app, 0);
    g_assert_true(orgmode_handle_viewer_key(app, GDK_KEY_Tab, 0));
    GHashTable* folded = org_fold_state(app, &global);
    g_assert_nonnull(folded);
    g_assert_true(g_hash_table_contains(folded, GINT_TO_POINTER(0)));
    g_assert_cmpint(global, ==, 0);
    g_assert_true(orgmode_handle_viewer_key(app, GDK_KEY_Tab, GDK_SHIFT_MASK));
    org_fold_state(app, &global);
    g_assert_cmpint(global, ==, 1);
    g_assert_true(orgmode_handle_viewer_key(app, GDK_KEY_ISO_Left_Tab, 0));
    org_fold_state(app, &global);
    g_assert_cmpint(global, ==, 2);
    gtk_text_buffer_set_text(app->buffer, "plain", -1);
    g_object_set_data(G_OBJECT(app->buffer), "org_line_maps", NULL); /* no line known */
    g_assert_true(orgmode_handle_viewer_key(app, GDK_KEY_Tab, 0));
    org_fold_state(app, &global);
    g_assert_cmpint(global, ==, 0);
    g_assert_false(orgmode_handle_viewer_key(app, GDK_KEY_a, 0));

    /* A raw preview, another file, no app: not handled */
    preview_state_set_raw(app, TRUE);
    g_assert_false(orgmode_handle_viewer_key(app, GDK_KEY_Tab, 0));
    preview_state_set_raw(app, FALSE);
    preview_state_set_file(app, path, "doc.md");
    g_assert_false(orgmode_handle_viewer_key(app, GDK_KEY_Tab, 0));
    g_assert_false(orgmode_handle_viewer_key(NULL, GDK_KEY_Tab, 0));
    g_assert_false(orgmode_handle_click(NULL, 0, 0));
    g_assert_false(orgmode_handle_click(app, 0, 0)); /* no text view */

    org_fold_free(app);
    g_object_unref(app->buffer);
    g_free(app);
    g_unlink(path);
    g_free(path);
}

int main(int argc, char** argv) {
    tmp_dir = g_dir_make_tmp("test_orgmode_XXXXXX", NULL);
    gchar* data = g_build_filename(tmp_dir, "data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/orgmode/heading_level", test_heading_level);
    g_test_add_func("/orgmode/file_edits", test_file_edits);
    g_test_add_func("/orgmode/spec", test_spec);
    g_test_add_func("/orgmode/tags", test_tags);
    g_test_add_func("/orgmode/render", test_render);
    g_test_add_func("/orgmode/keys", test_keys);
    gint r = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", tmp_dir);
    (void)system(cmd);
    g_free(cmd);
    g_free(data);
    return r;
}

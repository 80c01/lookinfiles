/* Unit tests of preview_full (rust/lookin/src/preview/preview_full.rs): the
 * bar hidden until a preview stops short, its text for bytes, pages and
 * slides (singular and plural), update_shown choosing slides or bytes, the
 * button asking the whole file at once under the limits (the preview
 * stale, the bar "Loading…", the button off), the confirmation above them
 * (Cancel keeps it, Load asks, another file shown meanwhile drops it),
 * reset forgetting another file's request, no bar: nothing. Needs a
 * display: skipped without one. */
#include "preview/preview_full.h"
#include "core/app_events.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <string.h>

static gint stale;

static void on_stale(AppData* app) {
    (void)app;
    stale++;
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* wrap;
    GtkWidget* bar;
    GtkWidget* label;
    GtkWidget* button;
} Fixture;

static void setup(Fixture* f) {
    stale = 0;
    f->app = g_new0(AppData, 1);
    app_events_subscribe(f->app, APP_EVENT_PREVIEW_STALE, on_stale);
    f->win = gtk_window_new();
    GtkWidget* content = gtk_label_new("preview");
    f->wrap = preview_full_wrap(f->app, content);
    g_assert_true(GTK_IS_BOX(f->wrap));
    f->bar = gtk_widget_get_first_child(f->wrap);
    g_assert_true(gtk_widget_get_next_sibling(f->bar) == content);
    f->label = gtk_widget_get_first_child(f->bar);
    f->button = gtk_widget_get_last_child(f->bar);
    g_assert_true(GTK_IS_LABEL(f->label));
    g_assert_true(GTK_IS_BUTTON(f->button));
    gtk_window_set_child(GTK_WINDOW(f->win), app_dialog_window_overlay_new(f->wrap));
    f->app->window = GTK_WINDOW(f->win);
    gtk_window_present(GTK_WINDOW(f->win));
}

static void teardown(Fixture* f) {
    gtk_window_destroy(GTK_WINDOW(f->win));
    /* The bar gone with its box: no dangling pointer, the calls do nothing */
    g_assert_null(f->app->preview_full);
    g_assert_false(preview_full_wanted(f->app, "/a"));
    preview_full_update(f->app, "/a", 1, 2);
    app_events_free(f->app);
    g_free(f->app);
}

static const gchar* text(Fixture* f) {
    return gtk_label_get_text(GTK_LABEL(f->label));
}

static gint answer;
static GtkWidget* dialog_win;
static gchar* dialog_text;

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

/* The message of the dialog: its label that wraps */
static void find_message(GtkWidget* root) {
    if (GTK_IS_LABEL(root) && gtk_label_get_wrap(GTK_LABEL(root))) {
        g_free(dialog_text);
        dialog_text = g_strdup(gtk_label_get_text(GTK_LABEL(root)));
    }
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) find_message(c);
}

static AppData* drive_app;

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_type(gtk_window_get_child(GTK_WINDOW(dialog_win)), APP_TYPE_DIALOG);
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    find_message(dialog);
    if (answer == 2) preview_full_update(drive_app, "/other", 1, 2);
    if (answer == 3) app_dialog_dismiss_top(GTK_WINDOW(dialog_win));
    else app_dialog_response(APP_DIALOG(dialog), answer == 1 ? APP_RESPONSE_CANCEL : APP_RESPONSE_OK);
    return G_SOURCE_REMOVE;
}

static void click_answer(Fixture* f, gint a) {
    answer = a;
    dialog_win = f->win;
    drive_app = f->app;
    g_clear_pointer(&dialog_text, g_free);
    g_timeout_add(5, drive, NULL);
    g_signal_emit_by_name(f->button, "clicked");
    g_assert_nonnull(dialog_text);
}

/* A click that must not ask: a dialog that comes anyway is cancelled */
static void click_direct(Fixture* f) {
    answer = 1;
    dialog_win = f->win;
    drive_app = f->app;
    g_clear_pointer(&dialog_text, g_free);
    guint id = g_timeout_add(5, drive, NULL);
    g_signal_emit_by_name(f->button, "clicked");
    g_assert_null(dialog_text);
    g_source_remove(id);
}

static void test_bar(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    g_assert_false(gtk_widget_get_visible(f.bar));
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(f.button)), ==, "Load Whole File");
    g_assert_false(gtk_widget_get_focusable(f.button));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(f.button), ==, "Load Whole File into the Preview");
    g_assert_false(preview_full_wanted(f.app, NULL));
    /* Whole, or nothing shown: hidden */
    preview_full_update(f.app, "/a", 10, 10);
    g_assert_false(gtk_widget_get_visible(f.bar));
    preview_full_update(f.app, "/a", -1, 10);
    g_assert_false(gtk_widget_get_visible(f.bar));
    preview_full_update(f.app, NULL, 1, 10);
    g_assert_false(gtk_widget_get_visible(f.bar));
    /* Bytes */
    preview_full_update(f.app, "/a", 1000, 2000000);
    g_assert_true(gtk_widget_get_visible(f.bar));
    g_assert_cmpstr(text(&f), ==, "Partial preview: 1.0\302\240kB of 2.0\302\240MB shown");
    /* Pages and slides, by the total */
    preview_full_update_count(f.app, "/a", 0, 1 + 1, PREVIEW_FULL_PAGES);
    g_assert_cmpstr(text(&f), ==, "Partial preview: 0 of 2 pages shown");
    preview_full_update_count(f.app, "/a", 1, 3, PREVIEW_FULL_PAGES);
    g_assert_cmpstr(text(&f), ==, "Partial preview: 1 of 3 pages shown");
    preview_full_update_count(f.app, "/a", 0, 1, PREVIEW_FULL_SLIDES);
    g_assert_cmpstr(text(&f), ==, "Partial preview: 0 of 1 slide drawn");
    preview_full_update_count(f.app, "/a", 3, 7, PREVIEW_FULL_SLIDES);
    g_assert_cmpstr(text(&f), ==, "Partial preview: 3 of 7 slides drawn");
    /* update_shown: slides while some are not drawn, else the bytes */
    PreviewDoc* doc = preview_doc_new();
    doc->parts = 9;
    doc->parts_drawn = 4;
    preview_full_update_shown(f.app, "/a", doc, 5, 10);
    g_assert_cmpstr(text(&f), ==, "Partial preview: 4 of 9 slides drawn");
    doc->parts_drawn = 9;
    preview_full_update_shown(f.app, "/a", doc, 5, 10);
    g_assert_cmpstr(text(&f), ==, "Partial preview: 5 bytes of 10 bytes shown");
    preview_full_update_shown(f.app, "/a", NULL, -1, 10);
    g_assert_false(gtk_widget_get_visible(f.bar));
    preview_doc_free(doc);

    /* The button under the limit: asked at once */
    preview_full_update(f.app, "/a", 10, 64 * 1024 * 1024);
    g_assert_false(preview_full_wanted(f.app, "/a"));
    click_direct(&f);
    g_assert_true(preview_full_wanted(f.app, "/a"));
    g_assert_false(preview_full_wanted(f.app, "/b"));
    g_assert_false(preview_full_wanted(f.app, NULL));
    g_assert_cmpint(stale, ==, 1);
    g_assert_cmpstr(text(&f), ==, "Loading the whole file…");
    g_assert_false(gtk_widget_get_sensitive(f.button));
    /* Shown again in part: the button back */
    preview_full_update(f.app, "/a", 10, 20);
    g_assert_true(gtk_widget_get_sensitive(f.button));
    /* reset: the same file keeps its request and bar */
    preview_full_reset(f.app, "/a");
    g_assert_true(preview_full_wanted(f.app, "/a"));
    g_assert_true(gtk_widget_get_visible(f.bar));
    /* another forgets both */
    preview_full_reset(f.app, "/b");
    g_assert_false(preview_full_wanted(f.app, "/a"));
    g_assert_false(gtk_widget_get_visible(f.bar));
    /* Hidden: the button does nothing */
    click_direct(&f);
    g_assert_cmpint(stale, ==, 1);
    teardown(&f);
}

static void test_confirm(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    /* Above 64 MB: Cancel keeps the bar */
    preview_full_update(f.app, "/big", 10, 64 * 1024 * 1024 + 1);
    click_answer(&f, 1);
    g_assert_nonnull(strstr(dialog_text, "This file is 67.1\302\240MB."));
    g_assert_false(preview_full_wanted(f.app, "/big"));
    g_assert_cmpint(stale, ==, 0);
    g_assert_true(gtk_widget_get_sensitive(f.button));
    /* Dismissed: kept too */
    click_answer(&f, 3);
    g_assert_false(preview_full_wanted(f.app, "/big"));
    g_assert_cmpint(stale, ==, 0);
    /* Load */
    click_answer(&f, 0);
    g_assert_true(preview_full_wanted(f.app, "/big"));
    g_assert_cmpint(stale, ==, 1);
    /* Another file shown while it asks: dropped */
    preview_full_update_count(f.app, "/doc", 1, 101, PREVIEW_FULL_PAGES);
    click_answer(&f, 2);
    g_assert_nonnull(strstr(dialog_text, "This document has 101 pages."));
    g_assert_false(preview_full_wanted(f.app, "/doc"));
    g_assert_false(preview_full_wanted(f.app, "/other"));
    g_assert_cmpint(stale, ==, 1);
    /* 100 pages: no question; 101 slides: one */
    preview_full_update_count(f.app, "/doc", 1, 100, PREVIEW_FULL_PAGES);
    click_direct(&f);
    g_assert_true(preview_full_wanted(f.app, "/doc"));
    preview_full_update_count(f.app, "/s", 1, 101, PREVIEW_FULL_SLIDES);
    click_answer(&f, 0);
    g_assert_nonnull(strstr(dialog_text, "This presentation has 101 slides."));
    g_assert_true(preview_full_wanted(f.app, "/s"));
    g_assert_cmpint(stale, ==, 3);
    teardown(&f);
    g_clear_pointer(&dialog_text, g_free);
}

static void test_none(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    preview_full_update(app, "/a", 1, 2);
    preview_full_update_count(app, "/a", 1, 2, PREVIEW_FULL_PAGES);
    preview_full_update_shown(app, "/a", NULL, 1, 2);
    preview_full_reset(app, "/a");
    g_assert_false(preview_full_wanted(app, "/a"));
    g_free(app);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preview_full/bar", test_bar);
    g_test_add_func("/preview_full/confirm", test_confirm);
    g_test_add_func("/preview_full/none", test_none);
    return g_test_run();
}

/* Unit tests of dialog (rust/lookin/src/widgets/dialog.rs): the overlay,
 * a dialog's title, buttons and responses, the default button and its
 * style, presenting over the window (the content then inert), Escape,
 * stacked dialogs and the focus given back, app_dialog_run(), a window
 * without an overlay, calls on what is not a dialog. Needs a display:
 * skipped without one. */
#include "widgets/dialog.h"
#include "display_test.h"

static gint last_response;

static void on_response(AppDialog* dialog, gint response, gpointer data) {
    (void)dialog;
    (void)data;
    last_response = response;
}

typedef struct {
    GtkWidget* window;
    GtkWidget* content;
    GtkWidget* entry;
} Win;

static Win make_window(void) {
    Win w;
    w.content = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    w.entry = gtk_entry_new();
    gtk_box_append(GTK_BOX(w.content), w.entry);
    GtkWidget* overlay = app_dialog_window_overlay_new(w.content);
    g_assert_true(GTK_IS_OVERLAY(overlay));
    g_assert_cmpstr(gtk_widget_get_name(overlay), ==, "dialog-overlay");
    w.window = display_test_window(overlay);
    return w;
}

static void test_buttons(void) {
    if (no_display()) return;
    Win w = make_window();
    GtkWidget* d = app_dialog_new("Delete?", GTK_WINDOW(w.window), "_Cancel", APP_RESPONSE_CANCEL, "_Delete",
                                  APP_RESPONSE_OK, NULL);
    g_assert_true(APP_IS_DIALOG(d));
    g_assert_false(g_object_is_floating(d));
    g_assert_true(gtk_widget_has_css_class(d, "dialog-scrim"));
    GtkWidget* ok = app_dialog_get_widget_for_response(APP_DIALOG(d), APP_RESPONSE_OK);
    GtkWidget* cancel = app_dialog_get_widget_for_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
    g_assert_true(GTK_IS_BUTTON(ok));
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(ok)), ==, "_Delete");
    g_assert_true(gtk_button_get_use_underline(GTK_BUTTON(ok)));
    g_assert_null(app_dialog_get_widget_for_response(APP_DIALOG(d), 99));
    /* The default is styled as the primary button, unless it dismisses */
    app_dialog_set_default_response(APP_DIALOG(d), APP_RESPONSE_OK);
    g_assert_true(gtk_widget_has_css_class(ok, "suggested-action"));
    app_dialog_set_default_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
    g_assert_false(gtk_widget_has_css_class(ok, "suggested-action"));
    g_assert_false(gtk_widget_has_css_class(cancel, "suggested-action"));
    /* A destructive button keeps its style */
    GtkWidget* wipe = app_dialog_add_button(APP_DIALOG(d), "_Wipe", 5);
    gtk_widget_add_css_class(wipe, "destructive-action");
    app_dialog_set_default_response(APP_DIALOG(d), 5);
    g_assert_false(gtk_widget_has_css_class(wipe, "suggested-action"));
    /* Clicks and responses */
    g_signal_connect(d, "response", G_CALLBACK(on_response), NULL);
    g_signal_emit_by_name(ok, "clicked");
    g_assert_cmpint(last_response, ==, APP_RESPONSE_OK);
    app_dialog_response(APP_DIALOG(d), 3);
    g_assert_cmpint(last_response, ==, 3);
    GtkWidget* area = app_dialog_get_content_area(APP_DIALOG(d));
    g_assert_true(GTK_IS_BOX(area));
    app_dialog_destroy(APP_DIALOG(d)); /* never shown: the caller's reference goes */
    gtk_window_destroy(GTK_WINDOW(w.window));
}

static void test_present(void) {
    if (no_display()) return;
    Win w = make_window();
    gtk_widget_grab_focus(w.entry);
    g_assert_false(app_dialog_is_open(GTK_WINDOW(w.window)));
    GtkWidget* d = app_dialog_new(NULL, GTK_WINDOW(w.window), "_OK", APP_RESPONSE_OK, NULL);
    GtkWidget* ok = app_dialog_get_widget_for_response(APP_DIALOG(d), APP_RESPONSE_OK);
    app_dialog_set_default_response(APP_DIALOG(d), APP_RESPONSE_OK);
    app_dialog_present(APP_DIALOG(d));
    g_assert_true(app_dialog_is_open(GTK_WINDOW(w.window)));
    g_assert_false(gtk_widget_get_can_target(w.content));
    g_assert_false(gtk_widget_get_can_focus(w.content));
    g_assert_true(gtk_window_get_default_widget(GTK_WINDOW(w.window)) == ok);
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.window)) == ok);

    /* A second dialog on top: only it takes clicks */
    GtkWidget* d2 = app_dialog_new("Second", GTK_WINDOW(w.window), NULL, NULL);
    GtkWidget* entry2 = gtk_entry_new();
    gtk_box_append(GTK_BOX(app_dialog_get_content_area(APP_DIALOG(d2))), entry2);
    app_dialog_present(APP_DIALOG(d2));
    g_assert_false(gtk_widget_get_can_target(d));
    g_assert_true(gtk_widget_get_can_target(d2));
    g_assert_true(gtk_widget_is_ancestor(gtk_window_get_focus(GTK_WINDOW(w.window)), entry2) ||
                  gtk_window_get_focus(GTK_WINDOW(w.window)) == entry2);

    /* Escape answers the top one */
    g_signal_connect(d2, "response", G_CALLBACK(on_response), NULL);
    last_response = 0;
    app_dialog_dismiss_top(GTK_WINDOW(w.window));
    g_assert_cmpint(last_response, ==, APP_RESPONSE_DELETE_EVENT);
    app_dialog_destroy(APP_DIALOG(d2));
    g_assert_true(gtk_widget_get_can_target(d));
    g_assert_true(gtk_window_get_default_widget(GTK_WINDOW(w.window)) == ok);

    /* The last one gone: the content is live again, the focus back */
    app_dialog_destroy(APP_DIALOG(d));
    g_assert_false(app_dialog_is_open(GTK_WINDOW(w.window)));
    g_assert_true(gtk_widget_get_can_target(w.content));
    g_assert_null(gtk_window_get_default_widget(GTK_WINDOW(w.window)));
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w.window));
    g_assert_true(focus == w.entry || gtk_widget_is_ancestor(focus, w.entry));
    gtk_window_destroy(GTK_WINDOW(w.window));
}

static void test_escape(void) {
    if (no_display()) return;
    GtkWidget* d = app_dialog_new(NULL, NULL, NULL, NULL);
    g_signal_connect(d, "response", G_CALLBACK(on_response), NULL);
    GListModel* list = gtk_widget_observe_controllers(d);
    GtkEventController* keys = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) keys = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    g_assert_nonnull(keys);
    gboolean handled = TRUE;
    last_response = 0;
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_a, 0, 0, &handled);
    g_assert_false(handled);
    g_assert_cmpint(last_response, ==, 0);
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Escape, 0, 0, &handled);
    g_assert_true(handled);
    g_assert_cmpint(last_response, ==, APP_RESPONSE_DELETE_EVENT);
    app_dialog_destroy(APP_DIALOG(d));
}

static gboolean click_later(gpointer data) {
    g_signal_emit_by_name(data, "clicked");
    return G_SOURCE_REMOVE;
}

static void test_run(void) {
    if (no_display()) return;
    Win w = make_window();
    GtkWidget* d = app_dialog_new("Run", GTK_WINDOW(w.window), "_Yes", APP_RESPONSE_YES, NULL);
    GtkWidget* yes = app_dialog_get_widget_for_response(APP_DIALOG(d), APP_RESPONSE_YES);
    g_idle_add(click_later, yes);
    g_assert_cmpint(app_dialog_run(APP_DIALOG(d), NULL), ==, APP_RESPONSE_YES);
    g_assert_true(app_dialog_is_open(GTK_WINDOW(w.window)));
    app_dialog_destroy(APP_DIALOG(d));
    gtk_window_destroy(GTK_WINDOW(w.window));
}

static void test_misuse(void) {
    if (no_display()) return;
    /* A window without the overlay: not shown, a critical */
    GtkWidget* bare = gtk_window_new();
    GtkWidget* d = app_dialog_new(NULL, GTK_WINDOW(bare), NULL, NULL);
    g_test_expect_message(NULL, G_LOG_LEVEL_CRITICAL, "app_dialog_present: the parent window has no dialog overlay*");
    app_dialog_present(APP_DIALOG(d));
    g_test_assert_expected_messages();
    g_assert_false(app_dialog_is_open(GTK_WINDOW(bare)));
    g_assert_false(app_dialog_is_open(NULL));
    app_dialog_dismiss_top(NULL);
    app_dialog_destroy(APP_DIALOG(d));
    gtk_window_destroy(GTK_WINDOW(bare));
    /* Not a dialog */
    GtkWidget* label = g_object_ref_sink(gtk_label_new("x"));
    g_test_expect_message(NULL, G_LOG_LEVEL_CRITICAL, "app_dialog_get_content_area: assertion*failed");
    g_assert_null(app_dialog_get_content_area((AppDialog*)(gpointer)label));
    g_test_assert_expected_messages();
    g_test_expect_message(NULL, G_LOG_LEVEL_CRITICAL, "app_dialog_run: assertion*failed");
    g_assert_cmpint(app_dialog_run(NULL, NULL), ==, APP_RESPONSE_NONE);
    g_test_assert_expected_messages();
    g_object_unref(label);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/dialog/buttons", test_buttons);
    g_test_add_func("/dialog/present", test_present);
    g_test_add_func("/dialog/escape", test_escape);
    g_test_add_func("/dialog/run", test_run);
    g_test_add_func("/dialog/misuse", test_misuse);
    return g_test_run();
}

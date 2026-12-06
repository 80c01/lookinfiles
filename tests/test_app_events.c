/* Unit tests of the event bus (app_events, rust/lookin/src/core/app_events.rs):
 * subscriptions in order, emits, the handlers' limit, notices, the layout
 * hold, and APP_EVENT_COUNT the same in C and Rust. */
#include "core/app_events.h"

static GString* calls;

static void first(AppData* app) {
    (void)app;
    g_string_append(calls, "1");
}

static void second(AppData* app) {
    (void)app;
    g_string_append(calls, "2");
}

/* Subscribes first to the event being emitted: it runs in the same emit */
static void late(AppData* app) {
    g_string_append(calls, "L");
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, first);
}

static void on_status(AppData* app) {
    (void)app;
    g_string_append(calls, "S");
}

static void on_layout(AppData* app) {
    g_string_append(calls, app_layout_held(app) ? "H" : "F");
}

static void test_emit(void) {
    calls = g_string_new(NULL);
    AppData* app = g_new0(AppData, 1);
    app_emit(app, APP_EVENT_CHROME_CHANGED); /* nothing subscribed */
    app_emit(NULL, APP_EVENT_CHROME_CHANGED);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, second);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, first);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
    app_emit(app, (AppEvent)-1);
    app_emit(app, APP_EVENT_COUNT);
    g_assert_cmpstr(calls->str, ==, "21");
    /* Four handlers an event at most */
    for (gint i = 0; i < 3; i++) app_events_subscribe(app, APP_EVENT_FILES_CHANGED, second);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_status);
    g_test_expect_message(NULL, G_LOG_LEVEL_CRITICAL, "*APP_EVENT_MAX_HANDLERS*");
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, first);
    g_test_assert_expected_messages();
    g_string_truncate(calls, 0);
    app_emit(app, APP_EVENT_FILES_CHANGED);
    g_assert_cmpstr(calls->str, ==, "222S");
    g_test_expect_message(NULL, G_LOG_LEVEL_CRITICAL, "*event >= 0*");
    app_events_subscribe(app, APP_EVENT_COUNT, first);
    g_test_assert_expected_messages();
    g_test_expect_message(NULL, G_LOG_LEVEL_CRITICAL, "*handler != NULL*");
    app_events_subscribe(app, APP_EVENT_QUIT, NULL);
    g_test_assert_expected_messages();
    /* The last event of the enum is known to the Rust */
    app_events_subscribe(app, (AppEvent)(APP_EVENT_COUNT - 1), first);
    g_string_truncate(calls, 0);
    app_emit(app, (AppEvent)(APP_EVENT_COUNT - 1));
    g_assert_cmpstr(calls->str, ==, "1");
    app_events_free(app);
    g_assert_null(app->events);
    app_events_free(app);
    g_free(app);
    g_string_free(calls, TRUE);
}

/* A handler subscribing to the event emitted runs in the same emit */
static void test_subscribe_in_emit(void) {
    calls = g_string_new(NULL);
    AppData* app = g_new0(AppData, 1);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, late);
    app_emit(app, APP_EVENT_FILES_CHANGED);
    g_assert_cmpstr(calls->str, ==, "L1");
    app_events_free(app);
    g_free(app);
    g_string_free(calls, TRUE);
}

static void test_notice(void) {
    calls = g_string_new(NULL);
    AppData* app = g_new0(AppData, 1);
    gboolean undo = TRUE;
    guint serial = 9;
    g_assert_null(app_notice_get(app, &undo, &serial));
    g_assert_false(undo);
    g_assert_cmpuint(serial, ==, 0);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_notice(app, "Moved 2 files", TRUE);
    g_assert_cmpstr(app_notice_get(app, &undo, &serial), ==, "Moved 2 files");
    g_assert_true(undo);
    g_assert_cmpuint(serial, ==, 1);
    app_notice(app, NULL, TRUE); /* cleared: no Undo */
    g_assert_null(app_notice_get(app, &undo, NULL));
    g_assert_false(undo);
    app_notice(app, "Saved", FALSE);
    g_assert_cmpstr(app_notice_get(app, NULL, &serial), ==, "Saved");
    g_assert_cmpuint(serial, ==, 3);
    g_assert_cmpstr(calls->str, ==, "SSS");
    app_notice(NULL, "x", FALSE);
    app_events_free(app);
    g_free(app);
    g_string_free(calls, TRUE);
}

static void test_layout(void) {
    calls = g_string_new(NULL);
    AppData* app = g_new0(AppData, 1);
    g_assert_false(app_layout_held(app));
    g_assert_false(app_layout_held(NULL));
    app_layout_release(app); /* nothing held */
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_layout_begin(app); /* the snapshot comes before the hold */
    g_assert_true(app_layout_held(app));
    app_layout_release(app);
    g_assert_false(app_layout_held(app));
    app_layout_hold(app);
    g_assert_true(app_layout_held(app));
    g_assert_cmpstr(calls->str, ==, "F");
    app_events_free(app);
    g_free(app);
    g_string_free(calls, TRUE);
}

static void test_count(void) {
    g_assert_cmpint(app_events_rust_count(), ==, APP_EVENT_COUNT);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/app_events/emit", test_emit);
    g_test_add_func("/app_events/subscribe_in_emit", test_subscribe_in_emit);
    g_test_add_func("/app_events/notice", test_notice);
    g_test_add_func("/app_events/layout", test_layout);
    g_test_add_func("/app_events/count", test_count);
    return g_test_run();
}

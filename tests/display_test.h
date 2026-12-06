/* For the unit tests of widget modules (DISPLAY_TESTS in the Makefile,
 * which make test runs under xvfb-run when there is no display): GTK
 * started once, the test skipped without a display. */
#ifndef DISPLAY_TEST_H
#define DISPLAY_TEST_H

#include <gtk/gtk.h>

/* TRUE (and the test skipped) without a display; start each test with
 * if (no_display()) return; */
static inline gboolean no_display(void) {
    static gint state = -1;
    if (state < 0) {
        /* No accessibility bus: its warning would be fatal in a test */
        g_setenv("GTK_A11Y", "none", TRUE);
        state = gtk_init_check();
    }
    if (state) return FALSE;
    g_test_skip("no display (run under xvfb-run)");
    return TRUE;
}

#endif /* DISPLAY_TEST_H */

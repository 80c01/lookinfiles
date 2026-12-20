#ifndef DIALOG_H
#define DIALOG_H

/* Modal dialog drawn inside the main window: a card with a title, a content
 * area and a row of response buttons, centred over a dimmed layer that covers
 * the window and blocks the interface behind it. No separate window is opened
 * (project rule: every interaction stays inside the application).
 *
 * Same model as GtkDialog: buttons carry a response id, the "response" signal
 * reports the chosen one (void handler(AppDialog* dialog, gint response,
 * gpointer data)), Escape reports APP_RESPONSE_DELETE_EVENT.
 *
 * The dialog itself is Rust (rust/lookin/src/widgets/dialog.rs, AppDialog);
 * this header keeps what C uses: the type and app_dialog_is_open(). */
#include <gtk/gtk.h>

typedef enum {
    APP_RESPONSE_NONE = -1,
    APP_RESPONSE_REJECT = -2,
    APP_RESPONSE_ACCEPT = -3,
    APP_RESPONSE_DELETE_EVENT = -4,
    APP_RESPONSE_OK = -5,
    APP_RESPONSE_CANCEL = -6,
    APP_RESPONSE_CLOSE = -7,
    APP_RESPONSE_YES = -8,
    APP_RESPONSE_NO = -9,
    APP_RESPONSE_APPLY = -10
} AppResponse;

#define APP_TYPE_DIALOG (app_dialog_get_type())
G_DECLARE_FINAL_TYPE(AppDialog, app_dialog, APP, DIALOG, GtkBox)

/* TRUE while a dialog is shown over this window (window-wide shortcuts are
 * then disabled) */
gboolean app_dialog_is_open(GtkWindow* window);

#endif /* DIALOG_H */

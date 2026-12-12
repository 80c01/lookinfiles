/* A stand-in for the WebKit module (lookinfiles-webkit.so) in the tests of
 * web_engine: the table of web_engine_module.h, without WebKit (whose
 * sandbox needs user namespaces, often refused in containers). Each view
 * is a label; each call is recorded in the view's "calls" (a GString) and
 * answers from what the view was given. Built three ways by the Makefile:
 * FAKE_ok the table, FAKE_abi a table of another ABI, FAKE_none no table. */
#include "preview/web_engine_module.h"

#include <gmodule.h>

#if defined(FAKE_ok) || defined(FAKE_abi)
static guint views; /* made by this module (once loaded) */

static void rec(GtkWidget* view, const gchar* format, const gchar* arg) {
    GString* calls = view != NULL ? g_object_get_data(G_OBJECT(view), "calls") : NULL;
    if (calls == NULL) return;
    g_string_append_printf(calls, format, arg != NULL ? arg : "NULL");
    g_string_append_c(calls, ';');
}

static void free_calls(gpointer data) {
    g_string_free(data, TRUE);
}

static GtkWidget* fake_new_view(GtkWidget* related, const WebEngineCallbacks* callbacks, gpointer data) {
    gchar* name = g_strdup_printf("fake view %u", ++views);
    GtkWidget* view = gtk_label_new(name);
    g_free(name);
    g_object_set_data_full(G_OBJECT(view), "calls", g_string_new(NULL), free_calls);
    rec(view, "new related %s", related != NULL ? gtk_label_get_text(GTK_LABEL(related)) : NULL);
    /* The callbacks and their data reach the module */
    if (callbacks != NULL && callbacks->notice != NULL) callbacks->notice(data, gtk_label_get_text(GTK_LABEL(view)));
    return view;
}

static void fake_load(GtkWidget* view, const gchar* uri) {
    rec(view, "load %s", uri);
    g_object_set_data_full(G_OBJECT(view), "uri", g_strdup(uri), g_free);
    gint n = GPOINTER_TO_INT(g_object_get_data(G_OBJECT(view), "loads"));
    g_object_set_data(G_OBJECT(view), "loads", GINT_TO_POINTER(n + 1));
}

static void fake_reload(GtkWidget* view) {
    rec(view, "reload%s", "");
}

static void fake_stop(GtkWidget* view) {
    rec(view, "stop%s", "");
}

static void fake_go_back(GtkWidget* view) {
    rec(view, "back%s", "");
}

static void fake_go_forward(GtkWidget* view) {
    rec(view, "forward%s", "");
}

static gint loads(GtkWidget* view) {
    return GPOINTER_TO_INT(g_object_get_data(G_OBJECT(view), "loads"));
}

static gboolean fake_can_go_back(GtkWidget* view) {
    return loads(view) >= 2;
}

static gboolean fake_can_go_forward(GtkWidget* view) {
    return loads(view) % 2 == 1;
}

static gboolean fake_is_loading(GtkWidget* view) {
    return loads(view) % 3 == 1;
}

static gdouble fake_progress(GtkWidget* view) {
    return loads(view) / 4.0;
}

static const gchar* fake_uri(GtkWidget* view) {
    return g_object_get_data(G_OBJECT(view), "uri");
}

static const gchar* fake_title(GtkWidget* view) {
    return loads(view) > 0 ? gtk_label_get_text(GTK_LABEL(view)) : NULL;
}

G_MODULE_EXPORT const WebEngineOps web_engine_module_ops = {
#ifdef FAKE_abi
    .abi = WEB_ENGINE_MODULE_ABI + 1,
#else
    .abi = WEB_ENGINE_MODULE_ABI,
#endif
    .new_view = fake_new_view,
    .load = fake_load,
    .reload = fake_reload,
    .stop = fake_stop,
    .go_back = fake_go_back,
    .go_forward = fake_go_forward,
    .can_go_back = fake_can_go_back,
    .can_go_forward = fake_can_go_forward,
    .is_loading = fake_is_loading,
    .progress = fake_progress,
    .uri = fake_uri,
    .title = fake_title,
};
#else
G_MODULE_EXPORT int web_engine_fake_without_table = 1;
#endif

/* A stand-in for the WebKit module (lookinfiles-webkit.so) in the tests of
 * web_engine: the table of web_engine_module.h, without WebKit (whose
 * sandbox needs user namespaces, often refused in containers). Each view
 * is a label; each call is recorded in the view's "calls" (a GString) and
 * answers from what the view was given (a file: address has no title);
 * the view's callbacks are called
 * as the engine would: "changed" after each load (title, address,
 * loading, progress) and each move, and on the addresses fake:create,
 * fake:ready, fake:close, fake:external, fake:file, file:///fake the callback of that
 * name (a new window, ready to show, window.close(), an address or a file
 * for the default application). Built three ways by the Makefile:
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

typedef struct {
    const WebEngineCallbacks* cb;
    gpointer data;
} Engine;

static Engine* engine_of(GtkWidget* view) {
    return g_object_get_data(G_OBJECT(view), "engine");
}

static void changed(GtkWidget* view, WebEngineChange what) {
    Engine* e = engine_of(view);
    if (e != NULL && e->cb != NULL && e->cb->changed != NULL) e->cb->changed(e->data, what);
}

static void free_calls(gpointer data) {
    g_string_free(data, TRUE);
}

static GtkWidget* fake_new_view(GtkWidget* related, const WebEngineCallbacks* callbacks, gpointer data) {
    gchar* name = g_strdup_printf("fake view %u", ++views);
    GtkWidget* view = gtk_label_new(name);
    g_free(name);
    gtk_label_set_selectable(GTK_LABEL(view), TRUE); /* takes the focus, as a web view */
    g_object_set_data_full(G_OBJECT(view), "calls", g_string_new(NULL), free_calls);
    rec(view, "new related %s", related != NULL ? gtk_label_get_text(GTK_LABEL(related)) : NULL);
    Engine* e = g_new0(Engine, 1);
    e->cb = callbacks;
    e->data = data;
    g_object_set_data_full(G_OBJECT(view), "engine", e, g_free);
    /* The callbacks and their data reach the module */
    if (callbacks != NULL && callbacks->notice != NULL) callbacks->notice(data, gtk_label_get_text(GTK_LABEL(view)));
    return view;
}

static void fake_load(GtkWidget* view, const gchar* uri) {
    rec(view, "load %s", uri);
    g_object_set_data_full(G_OBJECT(view), "uri", g_strdup(uri), g_free);
    gint n = GPOINTER_TO_INT(g_object_get_data(G_OBJECT(view), "loads"));
    g_object_set_data(G_OBJECT(view), "loads", GINT_TO_POINTER(n + 1));
    Engine* e = engine_of(view);
    const WebEngineCallbacks* cb = e != NULL ? e->cb : NULL;
    if (cb == NULL) return;
    if (g_strcmp0(uri, "fake:create") == 0) {
        GtkWidget* made = cb->create != NULL ? cb->create(e->data, view, uri) : NULL;
        rec(view, "created %s", made != NULL ? gtk_label_get_text(GTK_LABEL(made)) : NULL);
    } else if (g_strcmp0(uri, "fake:ready") == 0) {
        if (cb->ready_to_show != NULL) cb->ready_to_show(e->data);
    } else if (g_strcmp0(uri, "fake:close") == 0) {
        if (cb->close != NULL) cb->close(e->data);
    } else if (g_strcmp0(uri, "fake:external") == 0 || g_strcmp0(uri, "fake:file") == 0) {
        if (cb->external != NULL) cb->external(e->data, uri, g_strcmp0(uri, "fake:file") == 0);
    } else if (g_strcmp0(uri, "file:///fake") == 0) {
        if (cb->external != NULL) cb->external(e->data, uri, TRUE);
    } else {
        changed(view, WEB_ENGINE_URI | WEB_ENGINE_TITLE | WEB_ENGINE_LOADING | WEB_ENGINE_PROGRESS);
    }
}

static void fake_reload(GtkWidget* view) {
    rec(view, "reload%s", "");
    changed(view, WEB_ENGINE_LOADING);
}

static void fake_stop(GtkWidget* view) {
    rec(view, "stop%s", "");
    changed(view, WEB_ENGINE_LOADING);
}

static void fake_go_back(GtkWidget* view) {
    rec(view, "back%s", "");
    changed(view, WEB_ENGINE_LOADING);
}

static void fake_go_forward(GtkWidget* view) {
    rec(view, "forward%s", "");
    changed(view, WEB_ENGINE_LOADING);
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

/* A file has no title (as a page without <title>) */
static const gchar* fake_title(GtkWidget* view) {
    const gchar* uri = g_object_get_data(G_OBJECT(view), "uri");
    if (uri != NULL && g_str_has_prefix(uri, "file:")) return "";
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

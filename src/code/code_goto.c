/* Go to the implementations or the type definition (see code_goto.h) */
#include "code/code_goto.h"
#include "code/code_index.h"
#include "code/code_intel.h"
#include "code/code_refs.h"
#include "code/code_symbol.h"
#include "code/lsp_protocol.h"
#include "core/i18n.h"

#include <string.h>

typedef struct {
    guint serial;
    gboolean type;      /* typeDefinition, else implementation */
    gchar* name;
    gint line, start, end; /* the word under the cursor (byte indexes) */
    gchar* origin;      /* canonical path of the tab */
    CodeNavMessageFunc message;
} Goto;

static guint goto_serial = 0;

static void goto_free(gpointer p) {
    Goto* g = p;
    g_free(g->name);
    g_free(g->origin);
    g_free(g);
}

static void say(Goto* g, EditorTab* tab, const gchar* text) {
    if (g->message != NULL) g->message(tab, text);
}

static gchar* goto_params(AppData* app, EditorTab* tab, const gchar* path, gboolean utf8, gpointer data) {
    (void)tab;
    Goto* g = data;
    return lsp_params_position(path, g->line, code_intel_server_column(app, path, g->line, g->start, utf8), -1);
}

/* path for messages: relative to the project root when inside it */
static const gchar* shown_path(const gchar* path, const gchar* root) {
    gsize n = root != NULL ? strlen(root) : 0;
    if (n > 0 && strncmp(path, root, n) == 0 && path[n] == '/') return path + n + 1;
    return path;
}

static void on_locations(AppData* app, EditorTab* tab, const JsonValue* result, gboolean utf8, gpointer data) {
    Goto* g = data;
    if (g->serial != goto_serial) return;
    GPtrArray* locs = result != NULL ? lsp_parse_locations(result) : NULL;
    if (locs == NULL) {
        say(g, tab, _("The language server did not answer"));
        return;
    }
    /* Byte columns; the word under the cursor is not a destination */
    for (gint i = (gint)locs->len - 1; i >= 0; i--) {
        LspLocation* loc = g_ptr_array_index(locs, i);
        loc->column = code_intel_byte_index(app, loc->path, loc->line, loc->column, utf8);
        gchar* canon = g_canonicalize_filename(loc->path, NULL);
        gboolean here = strcmp(canon, g->origin) == 0 && loc->line == g->line && loc->column >= g->start &&
                        loc->column <= g->end;
        g_free(canon);
        if (here) g_ptr_array_remove_index(locs, (guint)i);
    }
    gchar* msg = NULL;
    if (locs->len == 0) {
        msg = g_strdup_printf(g->type ? _("No type definition found for %s") : _("No implementation of %s found"),
                              g->name);
    } else if (locs->len > 1 && !g->type) {
        code_refs_show_implementations(app, tab, g->message, g->name, locs);
    } else {
        LspLocation* loc = g_ptr_array_index(locs, 0);
        EditorTab* dest = code_nav_jump(app, tab, loc->path, loc->line, loc->column);
        gchar* root = code_index_project_root(g->origin);
        gchar* server = code_intel_server_label(app, tab);
        const gchar* path = shown_path(loc->path, root);
        if (dest == NULL) {
            msg = g_strdup_printf(_("%1$s:%2$d cannot be opened in an editor tab"), path, loc->line + 1);
        } else {
            /* TRANSLATORS: the last %s is the language server, e.g. clangd */
            msg = g_strdup_printf(g->type ? _("Type of %1$s: %2$s:%3$d (%4$s)")
                                          : _("Implementation of %1$s: %2$s:%3$d (%4$s)"),
                                  g->name, path, loc->line + 1, server != NULL ? server : _("language server"));
            tab = dest;
        }
        g_free(server);
        g_free(root);
    }
    if (msg != NULL) say(g, tab, msg);
    g_free(msg);
    g_ptr_array_unref(locs);
}

gboolean code_goto_implementation(AppData* app, EditorTab* tab, gboolean type_definition,
                                  CodeNavMessageFunc message) {
    if (app == NULL || tab == NULL || tab->buffer == NULL) return FALSE;
    if (!code_nav_is_code(tab)) {
        if (message != NULL) message(tab, _("No code navigation for this file type"));
        return FALSE;
    }
    GtkTextIter it, s, e;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
    s = it;
    gtk_text_iter_set_line_offset(&s, 0);
    e = s;
    if (!gtk_text_iter_ends_line(&e)) gtk_text_iter_forward_to_line_end(&e);
    gchar* line = gtk_text_iter_get_slice(&s, &e);
    gint ws = 0, we = 0;
    gboolean found = code_word_at(line, -1, gtk_text_iter_get_line_index(&it), code_lang_from_name(tab->path), &ws, &we);
    if (!found) {
        g_free(line);
        if (message != NULL) message(tab, _("No identifier under the cursor"));
        return TRUE;
    }
    const gchar* provider = type_definition ? "typeDefinitionProvider" : "implementationProvider";
    if (!code_intel_provides(app, tab, CODE_INTEL_START, provider)) {
        g_free(line);
        if (message != NULL) {
            message(tab, type_definition ? _("No language server gives type definitions for this file")
                                         : _("No language server gives implementations for this file"));
        }
        return TRUE;
    }
    Goto* g = g_new0(Goto, 1);
    g->serial = ++goto_serial;
    g->type = type_definition;
    g->name = g_strndup(line + ws, (gsize)(we - ws));
    g->line = gtk_text_iter_get_line(&it);
    g->start = ws;
    g->end = we;
    g->origin = g_canonicalize_filename(tab->path, NULL);
    g->message = message;
    g_free(line);
    gint64 id = code_intel_request(app, tab, CODE_INTEL_START, provider,
                                   type_definition ? "textDocument/typeDefinition" : "textDocument/implementation",
                                   goto_params, on_locations, g, goto_free);
    if (id == 0 && message != NULL) message(tab, _("The language server did not answer"));
    return TRUE;
}

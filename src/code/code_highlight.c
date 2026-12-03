/* Occurrences of the identifier at the cursor (see code_highlight.h) */
#include "code/code_highlight.h"
#include "code/code_intel.h"
#include "code/code_nav.h"
#include "code/code_symbol.h"
#include "code/lsp_highlight.h"
#include "code/lsp_protocol.h"
#include "theme/text_tags.h"

#define HIGHLIGHT_KEY "code-highlight"
#define HIGHLIGHT_DELAY_MS 250
#define HIGHLIGHT_MAX_CHARS (2 * 1024 * 1024)
#define HIGHLIGHT_TAG "code-occurrence"

typedef struct {
    AppData* app;
    EditorTab* tab;
    guint timer;
    guint serial;     /* of the latest lookup: older answers are dropped */
    gint64 request;   /* the server request running, or 0 */
    gboolean shown;   /* the tag is applied */
    gint line, start, end; /* the word last looked up (byte indexes), line -1: none */
} Highlight;

typedef struct {
    GWeakRef view;
    guint serial;
    gchar* word;
} Lookup;

static Highlight* highlight_of(EditorTab* tab) {
    return tab != NULL && tab->view != NULL ? g_object_get_data(G_OBJECT(tab->view), HIGHLIGHT_KEY) : NULL;
}

static void lookup_free(gpointer p) {
    Lookup* l = p;
    g_weak_ref_clear(&l->view);
    g_free(l->word);
    g_free(l);
}

static void cancel_request(Highlight* h) {
    if (h->request != 0) code_intel_cancel(h->app, h->tab, h->request);
    h->request = 0;
}

static void clear(Highlight* h) {
    h->serial++;
    cancel_request(h);
    h->line = -1;
    if (!h->shown) return;
    GtkTextIter s, e;
    gtk_text_buffer_get_bounds(h->tab->buffer, &s, &e);
    gtk_text_buffer_remove_tag_by_name(h->tab->buffer, HIGHLIGHT_TAG, &s, &e);
    h->shown = FALSE;
}

static void ensure_tag(GtkTextBuffer* buf) {
    if (gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), HIGHLIGHT_TAG) == NULL) {
        text_tag_create(buf, HIGHLIGHT_TAG, "background", "@editor_occurrence", NULL);
    }
}

/* Every whole word equal to word */
static void highlight_words(Highlight* h, const gchar* word) {
    GtkTextBuffer* buf = h->tab->buffer;
    CodeLang lang = code_lang_from_name(h->tab->path);
    ensure_tag(buf);
    GtkTextIter from, ms, me;
    gtk_text_buffer_get_start_iter(buf, &from);
    while (gtk_text_iter_forward_search(&from, word, GTK_TEXT_SEARCH_TEXT_ONLY, &ms, &me, NULL)) {
        GtkTextIter before = ms;
        gboolean start_ok = !gtk_text_iter_backward_char(&before) || !code_is_word_char(lang, gtk_text_iter_get_char(&before));
        gboolean end_ok = gtk_text_iter_is_end(&me) || !code_is_word_char(lang, gtk_text_iter_get_char(&me));
        if (start_ok && end_ok) {
            gtk_text_buffer_apply_tag_by_name(buf, HIGHLIGHT_TAG, &ms, &me);
            h->shown = TRUE;
        }
        from = me;
    }
}

/* The iter at a byte index of line, clamped to the line; FALSE past the end */
static gboolean iter_at(GtkTextBuffer* buf, GtkTextIter* it, gint line, gint index) {
    if (line >= gtk_text_buffer_get_line_count(buf)) return FALSE;
    gtk_text_buffer_get_iter_at_line(buf, it, line);
    GtkTextIter end = *it;
    if (!gtk_text_iter_ends_line(&end)) gtk_text_iter_forward_to_line_end(&end);
    gint len = gtk_text_iter_get_line_index(&end);
    gtk_text_buffer_get_iter_at_line_index(buf, it, line, CLAMP(index, 0, len));
    return TRUE;
}

static void on_server_highlights(AppData* app, EditorTab* tab, const JsonValue* result, gboolean utf8,
                                 gpointer data) {
    Lookup* l = data;
    GtkWidget* view = g_weak_ref_get(&l->view);
    if (view == NULL) return;
    Highlight* h = g_object_get_data(G_OBJECT(view), HIGHLIGHT_KEY);
    g_object_unref(view);
    if (h == NULL || h->tab != tab || l->serial != h->serial) return;
    h->request = 0;
    GArray* places = lsp_highlight_parse(result);
    if (places == NULL) {
        highlight_words(h, l->word); /* the server failed: whole words */
        return;
    }
    GtkTextBuffer* buf = tab->buffer;
    ensure_tag(buf);
    for (guint i = 0; i < places->len; i++) {
        LspHighlight* p = &g_array_index(places, LspHighlight, i);
        GtkTextIter s, e;
        if (!iter_at(buf, &s, p->line, code_intel_byte_index(app, tab->path, p->line, p->column, utf8)) ||
            !iter_at(buf, &e, p->end_line, code_intel_byte_index(app, tab->path, p->end_line, p->end_column, utf8)) ||
            gtk_text_iter_compare(&s, &e) >= 0) {
            continue;
        }
        gtk_text_buffer_apply_tag_by_name(buf, HIGHLIGHT_TAG, &s, &e);
        h->shown = TRUE;
    }
    g_array_unref(places);
}

static gchar* highlight_params(AppData* app, EditorTab* tab, const gchar* path, gboolean utf8, gpointer data) {
    (void)tab;
    Lookup* l = data;
    GtkWidget* view = g_weak_ref_get(&l->view);
    if (view == NULL) return NULL;
    Highlight* h = g_object_get_data(G_OBJECT(view), HIGHLIGHT_KEY);
    g_object_unref(view);
    if (h == NULL || h->line < 0) return NULL;
    return lsp_params_position(path, h->line, code_intel_server_column(app, path, h->line, h->start, utf8), -1);
}

static gboolean on_timer(gpointer data) {
    Highlight* h = data;
    h->timer = 0;
    GtkTextBuffer* buf = h->tab->buffer;
    GtkTextIter it, s, e;
    gtk_text_buffer_get_iter_at_mark(buf, &it, gtk_text_buffer_get_insert(buf));
    gchar* word = NULL;
    gint line = gtk_text_iter_get_line(&it), ws = 0, we = 0;
    if (!gtk_text_buffer_get_has_selection(buf) && gtk_text_buffer_get_char_count(buf) < HIGHLIGHT_MAX_CHARS &&
        code_nav_is_code(h->tab)) {
        s = it;
        gtk_text_iter_set_line_offset(&s, 0);
        e = s;
        if (!gtk_text_iter_ends_line(&e)) gtk_text_iter_forward_to_line_end(&e);
        gchar* text = gtk_text_iter_get_slice(&s, &e);
        if (code_word_at(text, -1, gtk_text_iter_get_line_index(&it), code_lang_from_name(h->tab->path), &ws, &we)) {
            word = g_strndup(text + ws, (gsize)(we - ws));
        }
        g_free(text);
    }
    /* Still in the word looked up, with no edit since: nothing changes */
    if (word != NULL && h->line == line && h->start == ws && h->end == we) {
        g_free(word);
        return G_SOURCE_REMOVE;
    }
    clear(h);
    if (word == NULL) return G_SOURCE_REMOVE;
    h->line = line;
    h->start = ws;
    h->end = we;
    if (code_intel_provides(h->app, h->tab, CODE_INTEL_READY, "documentHighlightProvider")) {
        Lookup* l = g_new0(Lookup, 1);
        g_weak_ref_init(&l->view, h->tab->view);
        l->serial = h->serial;
        l->word = g_strdup(word);
        h->request = code_intel_request(h->app, h->tab, CODE_INTEL_READY, "documentHighlightProvider",
                                        "textDocument/documentHighlight", highlight_params, on_server_highlights, l,
                                        lookup_free);
    }
    if (h->request == 0) highlight_words(h, word);
    g_free(word);
    return G_SOURCE_REMOVE;
}

static void schedule(Highlight* h) {
    if (h->timer != 0) g_source_remove(h->timer);
    h->timer = g_timeout_add(HIGHLIGHT_DELAY_MS, on_timer, h);
}

/* An edit may make or break occurrences, and moves them: look again */
static void on_edit(Highlight* h) {
    if (h->line < 0 && !h->shown) return;
    clear(h);
    schedule(h);
}

static void on_insert_text(GtkTextBuffer* buffer, GtkTextIter* at, gchar* text, gint len, gpointer data) {
    (void)buffer;
    (void)at;
    (void)text;
    (void)len;
    on_edit(data);
}

static void on_delete_range(GtkTextBuffer* buffer, GtkTextIter* s, GtkTextIter* e, gpointer data) {
    (void)buffer;
    (void)s;
    (void)e;
    on_edit(data);
}

static void on_cursor_moved(GObject* buffer, GParamSpec* pspec, gpointer data) {
    (void)buffer;
    (void)pspec;
    Highlight* h = data;
    if (h->tab->view_passive) return; /* another view of the split file moved it */
    schedule(h);
}

static void on_view_destroy(GtkWidget* view, gpointer data) {
    Highlight* h = data;
    if (h->timer != 0) g_source_remove(h->timer);
    h->timer = 0;
    cancel_request(h);
    h->serial++;
    g_signal_handlers_disconnect_by_data(h->tab->buffer, h);
    g_signal_handlers_disconnect_by_func(view, (gpointer)on_view_destroy, h);
    g_object_set_data(G_OBJECT(view), HIGHLIGHT_KEY, NULL); /* frees h */
}

void code_highlight_detach(EditorTab* tab) {
    Highlight* h = highlight_of(tab);
    if (h != NULL) on_view_destroy(tab->view, h);
}

void code_highlight_attach(AppData* app, EditorTab* tab) {
    if (tab == NULL || tab->view == NULL || tab->buffer == NULL || highlight_of(tab) != NULL) return;
    Highlight* h = g_new0(Highlight, 1);
    h->app = app;
    h->tab = tab;
    h->line = -1;
    g_object_set_data_full(G_OBJECT(tab->view), HIGHLIGHT_KEY, h, g_free);
    g_signal_connect(tab->view, "destroy", G_CALLBACK(on_view_destroy), h);
    g_signal_connect_after(tab->buffer, "insert-text", G_CALLBACK(on_insert_text), h);
    g_signal_connect_after(tab->buffer, "delete-range", G_CALLBACK(on_delete_range), h);
    g_signal_connect(tab->buffer, "notify::cursor-position", G_CALLBACK(on_cursor_moved), h);
}

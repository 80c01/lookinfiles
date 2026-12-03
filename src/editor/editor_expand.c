/* Expand / shrink the selection (see editor_expand.h) */
#include "editor/editor_expand.h"
#include "editor/editor_modes_private.h"
#include "code/code_intel.h"
#include "code/code_symbol.h"
#include "code/lsp_selection.h"
#include "code/selection_ranges.h"
#include "editor/editor_modes.h"
#include "core/i18n.h"
#include "vim/vim_engine.h"
#include "vim/vim_keys.h"

#define EXPAND_KEY "editor-expand"

typedef struct {
    gint start, end; /* character offsets, end excluded */
} Span;

typedef struct {
    EditorTab* tab;
    GArray* ranges;   /* Span around the place asked, smallest first, or NULL */
    GArray* history;  /* Span selected before each growth */
    Span applied;     /* the selection set last ({-1, -1}: none) */
    gint pending;     /* growths waiting for the server */
    guint serial;     /* of the latest server lookup */
    gulong changed_id;
} Expand;

typedef struct {
    GWeakRef view;
    guint serial;
    gint line, index; /* where it was asked (byte index) */
} Lookup;

static void expand_free(gpointer p) {
    Expand* x = p;
    if (x->changed_id != 0 && x->tab->buffer != NULL) g_signal_handler_disconnect(x->tab->buffer, x->changed_id);
    if (x->ranges != NULL) g_array_unref(x->ranges);
    g_array_unref(x->history);
    g_free(x);
}

static void reset(Expand* x) {
    g_clear_pointer(&x->ranges, g_array_unref);
    g_array_set_size(x->history, 0);
    x->applied = (Span){-1, -1};
    x->pending = 0;
    x->serial++;
}

static void on_changed(GtkTextBuffer* buffer, gpointer data) {
    (void)buffer;
    reset(data);
}

static Expand* expand_of(EditorTab* tab, gboolean create) {
    if (tab == NULL || tab->view == NULL || tab->buffer == NULL) return NULL;
    Expand* x = g_object_get_data(G_OBJECT(tab->view), EXPAND_KEY);
    if (x != NULL || !create) return x;
    x = g_new0(Expand, 1);
    x->tab = tab;
    x->history = g_array_new(FALSE, FALSE, sizeof(Span));
    x->applied = (Span){-1, -1};
    x->changed_id = g_signal_connect(tab->buffer, "changed", G_CALLBACK(on_changed), x);
    g_object_set_data_full(G_OBJECT(tab->view), EXPAND_KEY, x, expand_free);
    return x;
}

static VimEngine* vim_of(EditorTab* tab) {
    EditorModeState* st = tab->mode_state;
    return tab->mode == EDITOR_MODE_VIM && st != NULL ? st->vim : NULL;
}

/* The selection now (a point when there is none) */
static Span current(EditorTab* tab) {
    GtkTextIter s, e;
    VimEngine* vim = vim_of(tab);
    if (vim != NULL) {
        if (!vim_engine_visual_range(vim, &s, &e)) {
            vim_engine_get_cursor(vim, &s);
            e = s;
        }
    } else if (!gtk_text_buffer_get_selection_bounds(tab->buffer, &s, &e)) {
        gtk_text_buffer_get_iter_at_mark(tab->buffer, &s, gtk_text_buffer_get_insert(tab->buffer));
        e = s;
    }
    return (Span){gtk_text_iter_get_offset(&s), gtk_text_iter_get_offset(&e)};
}

static void apply(Expand* x, Span span) {
    EditorTab* tab = x->tab;
    GtkTextIter s, e;
    gtk_text_buffer_get_iter_at_offset(tab->buffer, &s, span.start);
    gtk_text_buffer_get_iter_at_offset(tab->buffer, &e, span.end);
    VimEngine* vim = vim_of(tab);
    if (vim != NULL) {
        vim_engine_select(vim, &s, &e);
    } else {
        gtk_text_buffer_select_range(tab->buffer, &e, &s);
    }
    gtk_text_view_scroll_mark_onscreen(GTK_TEXT_VIEW(tab->view), gtk_text_buffer_get_insert(tab->buffer));
    x->applied = current(tab); /* as the mode shows it */
}

/* Grow count times through x->ranges; FALSE when it could not grow once */
static gboolean grow(Expand* x, gint count) {
    gboolean any = FALSE;
    for (gint i = 0; i < count; i++) {
        Span cur = current(x->tab);
        const Span* next = NULL;
        for (guint k = 0; x->ranges != NULL && k < x->ranges->len; k++) {
            const Span* r = &g_array_index(x->ranges, Span, k);
            if (r->start <= cur.start && r->end >= cur.end && (r->start != cur.start || r->end != cur.end)) {
                next = r;
                break;
            }
        }
        if (next == NULL) break;
        g_array_append_val(x->history, cur);
        apply(x, *next);
        any = TRUE;
    }
    return any;
}

/* Byte ranges of a text as Spans; the text starts at character 0 */
static GArray* spans_of_bytes(const gchar* text, const GArray* ranges) {
    GArray* out = g_array_new(FALSE, FALSE, sizeof(Span));
    for (guint i = 0; i < ranges->len; i++) {
        const SelectionRange* r = &g_array_index(ranges, SelectionRange, i);
        Span s = {(gint)g_utf8_pointer_to_offset(text, text + r->start),
                  (gint)g_utf8_pointer_to_offset(text, text + r->end)};
        g_array_append_val(out, s);
    }
    return out;
}

/* The built-in ranges around character offset at */
static GArray* builtin_ranges(EditorTab* tab, gint at) {
    GtkTextIter s, e, it;
    gtk_text_buffer_get_bounds(tab->buffer, &s, &e);
    gchar* text = gtk_text_buffer_get_text(tab->buffer, &s, &e, TRUE);
    gtk_text_buffer_get_iter_at_offset(tab->buffer, &it, at);
    gsize byte = (gsize)(g_utf8_offset_to_pointer(text, at) - text);
    GArray* bytes = selection_ranges_compute(text, strlen(text), byte, code_lang_from_name(tab->path));
    GArray* out = spans_of_bytes(text, bytes);
    g_array_unref(bytes);
    g_free(text);
    return out;
}

static void lookup_free(gpointer p) {
    Lookup* l = p;
    g_weak_ref_clear(&l->view);
    g_free(l);
}

/* A position of the server in the buffer, as a character offset */
static gint offset_at(AppData* app, EditorTab* tab, gint line, gint column, gboolean utf8) {
    GtkTextIter it;
    if (line >= gtk_text_buffer_get_line_count(tab->buffer)) {
        gtk_text_buffer_get_end_iter(tab->buffer, &it);
        return gtk_text_iter_get_offset(&it);
    }
    gtk_text_buffer_get_iter_at_line(tab->buffer, &it, line);
    GtkTextIter end = it;
    if (!gtk_text_iter_ends_line(&end)) gtk_text_iter_forward_to_line_end(&end);
    gint index = code_intel_byte_index(app, tab->path, line, column, utf8);
    gtk_text_buffer_get_iter_at_line_index(tab->buffer, &it, line, CLAMP(index, 0, gtk_text_iter_get_line_index(&end)));
    return gtk_text_iter_get_offset(&it);
}

static void on_server_ranges(AppData* app, EditorTab* tab, const JsonValue* result, gboolean utf8, gpointer data) {
    Lookup* l = data;
    GtkWidget* view = g_weak_ref_get(&l->view);
    if (view == NULL) return;
    Expand* x = g_object_get_data(G_OBJECT(view), EXPAND_KEY);
    g_object_unref(view);
    if (x == NULL || x->tab != tab || x->serial != l->serial || x->pending == 0) return;
    GArray* found = lsp_selection_parse(result);
    GtkTextIter at;
    gtk_text_buffer_get_iter_at_line_index(tab->buffer, &at, l->line, l->index);
    if (found == NULL) {
        x->ranges = builtin_ranges(tab, gtk_text_iter_get_offset(&at)); /* the server failed */
    } else {
        x->ranges = g_array_new(FALSE, FALSE, sizeof(Span));
        for (guint i = 0; i < found->len; i++) {
            LspSelection* s = &g_array_index(found, LspSelection, i);
            Span span = {offset_at(app, tab, s->line, s->column, utf8), offset_at(app, tab, s->end_line, s->end_column, utf8)};
            if (span.start < span.end) g_array_append_val(x->ranges, span);
        }
        Span all = {0, gtk_text_buffer_get_char_count(tab->buffer)};
        g_array_append_val(x->ranges, all);
        g_array_unref(found);
    }
    gint count = x->pending;
    x->pending = 0;
    if (!grow(x, count)) editor_mode_message(tab, _("No larger selection"));
}

static gchar* lookup_params(AppData* app, EditorTab* tab, const gchar* path, gboolean utf8, gpointer data) {
    (void)tab;
    Lookup* l = data;
    return lsp_selection_params(path, l->line, code_intel_server_column(app, path, l->line, l->index, utf8));
}

gboolean editor_expand_run(EditorTab* tab, gboolean grow_it, gint count) {
    Expand* x = expand_of(tab, TRUE);
    if (x == NULL || tab->mode == EDITOR_MODE_ORGMODE) return FALSE;
    count = MAX(count, 1);
    Span cur = current(tab);
    if (cur.start != x->applied.start || cur.end != x->applied.end) reset(x);
    if (!grow_it) {
        if (x->pending > 0) {
            x->pending = MAX(x->pending - count, 0);
            return TRUE;
        }
        if (x->history->len == 0) return FALSE;
        for (gint i = 0; i < count && x->history->len > 0; i++) {
            Span back = g_array_index(x->history, Span, x->history->len - 1);
            g_array_set_size(x->history, x->history->len - 1);
            if (back.start == back.end) {
                /* Back to no selection: the cursor where it was */
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(tab->buffer, &it, back.start);
                VimEngine* vim = vim_of(tab);
                if (vim != NULL) {
                    vim_engine_feed(vim, VIM_KEY_ESC); /* leaves Visual mode */
                }
                gtk_text_buffer_place_cursor(tab->buffer, &it);
                x->applied = current(tab);
            } else {
                apply(x, back);
            }
        }
        return TRUE;
    }
    if (x->pending > 0) {
        x->pending += count;
        return TRUE;
    }
    if (x->ranges != NULL) return grow(x, count);
    /* The ranges around the start of the selection */
    GtkTextIter at;
    gtk_text_buffer_get_iter_at_offset(tab->buffer, &at, cur.start);
    AppData* app = tab->app;
    if (code_intel_provides(app, tab, CODE_INTEL_READY, "selectionRangeProvider")) {
        Lookup* l = g_new0(Lookup, 1);
        g_weak_ref_init(&l->view, tab->view);
        l->serial = x->serial;
        l->line = gtk_text_iter_get_line(&at);
        l->index = gtk_text_iter_get_line_index(&at);
        x->pending = count;
        x->applied = cur;
        if (code_intel_request(app, tab, CODE_INTEL_READY, "selectionRangeProvider", "textDocument/selectionRange",
                               lookup_params, on_server_ranges, l, lookup_free) != 0) {
            return TRUE;
        }
        x->pending = 0;
    }
    x->ranges = builtin_ranges(tab, cur.start);
    return grow(x, count);
}

gboolean editor_expand_claims_key(EditorTab* tab, guint keyval, GdkModifierType state) {
    if (tab == NULL || tab->mode_state == NULL) return FALSE;
    gboolean ctrl = (state & GDK_CONTROL_MASK) != 0, alt = (state & GDK_ALT_MASK) != 0;
    gboolean shift = (state & GDK_SHIFT_MASK) != 0;
    if (tab->mode == EDITOR_MODE_NOTEPAD) {
        return alt && shift && !ctrl && (keyval == GDK_KEY_Left || keyval == GDK_KEY_Right);
    }
    if (tab->mode == EDITOR_MODE_EMACS) {
        return ctrl && !alt && !shift && (keyval == GDK_KEY_equal || keyval == GDK_KEY_minus);
    }
    return FALSE;
}

gboolean editor_expand_handle_key(EditorTab* tab, guint keyval, GdkModifierType state) {
    if (!editor_expand_claims_key(tab, keyval, state)) return FALSE;
    gboolean grow_it = keyval == GDK_KEY_Right || keyval == GDK_KEY_equal;
    if (!editor_expand_run(tab, grow_it, 1)) {
        editor_mode_message(tab, grow_it ? _("No larger selection") : _("No smaller selection"));
    }
    return TRUE;
}

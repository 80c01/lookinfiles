/* The diagnostics of the open files (see code_diag.h) */
#include "code/code_diag.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "theme/text_tags.h"
#include <string.h>

typedef struct CodeDiag {
    GHashTable* diagnostics;      /* canonical path -> GPtrArray of LspDiagnostic (byte columns) */
    GHashTable* task_diagnostics; /* the same, of the last build or test task (code_diag_set_task()) */
} CodeDiag;

static CodeDiag* diag_of(AppData* app) {
    if (app->code_diag == NULL) {
        CodeDiag* cd = g_new0(CodeDiag, 1);
        cd->diagnostics = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, (GDestroyNotify)g_ptr_array_unref);
        cd->task_diagnostics = g_hash_table_new_full(g_str_hash, g_str_equal, g_free,
                                                     (GDestroyNotify)g_ptr_array_unref);
        app->code_diag = cd;
    }
    return app->code_diag;
}

void code_diag_shutdown(AppData* app) {
    if (app == NULL || app->code_diag == NULL) return;
    CodeDiag* cd = app->code_diag;
    g_hash_table_destroy(cd->diagnostics);
    g_hash_table_destroy(cd->task_diagnostics);
    g_free(cd);
    app->code_diag = NULL;
}

static const gchar* const DIAG_TAGS[] = {NULL, "lsp-error", "lsp-warning", "lsp-info", "lsp-hint"};
#define DIAG_ERROR_LINE_TAG "lsp-error-line"

static void ensure_diag_tags(GtkTextBuffer* buf) {
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(buf);
    GtkTextTag* line_tag = gtk_text_tag_table_lookup(table, DIAG_ERROR_LINE_TAG);
    if (line_tag == NULL) {
        line_tag = text_tag_create(buf, DIAG_ERROR_LINE_TAG, "paragraph-background", "@diff_removed_bg", NULL);
    }
    if (gtk_text_tag_table_lookup(table, "lsp-error") == NULL) {
        text_tag_create(buf, "lsp-error", "underline", PANGO_UNDERLINE_DOUBLE,
                        "underline-rgba", "@error", NULL);
        text_tag_create(buf, "lsp-warning", "underline", PANGO_UNDERLINE_DOUBLE,
                        "underline-rgba", "@warning", "background", "@bg_code_inline", NULL);
        text_tag_create(buf, "lsp-info", "underline", PANGO_UNDERLINE_SINGLE,
                        "underline-rgba", "@link", NULL);
        text_tag_create(buf, "lsp-hint", "underline", PANGO_UNDERLINE_SINGLE,
                        "underline-rgba", "@link", NULL);
    }
    /* Keep diagnostic tags above GtkSourceBuffer syntax tags */
    gint top = gtk_text_tag_table_get_size(table) - 1;
    if (top > 0) {
        gtk_text_tag_set_priority(line_tag, top);
        for (gint i = 4; i >= 1; i--) {
            GtkTextTag* t = gtk_text_tag_table_lookup(table, DIAG_TAGS[i]);
            if (t != NULL) gtk_text_tag_set_priority(t, top);
        }
    }
}

static void iter_at(GtkTextBuffer* buf, GtkTextIter* it, gint line, gint index) {
    gint lines = gtk_text_buffer_get_line_count(buf);
    gtk_text_buffer_get_iter_at_line(buf, it, CLAMP(line, 0, lines - 1));
    GtkTextIter eol = *it;
    if (!gtk_text_iter_ends_line(&eol)) gtk_text_iter_forward_to_line_end(&eol);
    gtk_text_iter_set_line_index(it, CLAMP(index, 0, gtk_text_iter_get_line_index(&eol)));
}

/* The diagnostics of path (canonical): the server's (or the built-in
 * checker's) and the last task's, except a task's on a line where the server
 * reports one of the same severity (the compiler and its server say the same
 * thing twice). A new array of borrowed diagnostics, NULL when there is none. */
GPtrArray* code_diag_file(AppData* app, const gchar* path) {
    if (app == NULL || app->code_diag == NULL || path == NULL) return NULL;
    CodeDiag* cd = diag_of(app);
    GPtrArray* own = g_hash_table_lookup(cd->diagnostics, path);
    GPtrArray* task = g_hash_table_lookup(cd->task_diagnostics, path);
    if ((own == NULL || own->len == 0) && (task == NULL || task->len == 0)) return NULL;
    GPtrArray* out = g_ptr_array_new();
    for (guint i = 0; own != NULL && i < own->len; i++) g_ptr_array_add(out, g_ptr_array_index(own, i));
    for (guint i = 0; task != NULL && i < task->len; i++) {
        LspDiagnostic* t = g_ptr_array_index(task, i);
        gboolean same = FALSE;
        for (guint j = 0; own != NULL && j < own->len && !same; j++) {
            const LspDiagnostic* d = g_ptr_array_index(own, j);
            same = d->line == t->line && d->severity == t->severity;
        }
        if (!same) g_ptr_array_add(out, t);
    }
    return out;
}

/* Highlight and underline the diagnostics of path in buffer */
void code_diag_apply_buffer(AppData* app, GtkTextBuffer* buf, const gchar* path) {
    if (app == NULL || buf == NULL || path == NULL) return;
    ensure_diag_tags(buf);
    GtkTextIter s, e;
    gtk_text_buffer_get_bounds(buf, &s, &e);
    gtk_text_buffer_remove_tag_by_name(buf, DIAG_ERROR_LINE_TAG, &s, &e);
    for (gint i = 1; i <= 4; i++) gtk_text_buffer_remove_tag_by_name(buf, DIAG_TAGS[i], &s, &e);
    gint lines = gtk_text_buffer_get_line_count(buf);
    GPtrArray* diags = code_diag_file(app, path);
    for (guint i = 0; diags != NULL && i < diags->len; i++) {
        LspDiagnostic* d = g_ptr_array_index(diags, i);
        if (d->severity == LSP_SEVERITY_ERROR && lines > 0) {
            GtkTextIter ls, le;
            gtk_text_buffer_get_iter_at_line(buf, &ls, CLAMP(d->line, 0, lines - 1));
            le = ls;
            if (!gtk_text_iter_ends_line(&le)) gtk_text_iter_forward_to_line_end(&le);
            if (!gtk_text_iter_is_end(&le)) gtk_text_iter_forward_char(&le);
            gtk_text_buffer_apply_tag_by_name(buf, DIAG_ERROR_LINE_TAG, &ls, &le);
        }
        GtkTextIter a, b;
        iter_at(buf, &a, d->line, d->column);
        iter_at(buf, &b, d->end_line, d->end_column);
        if (gtk_text_iter_equal(&a, &b)) {
            /* Empty range: if at end-of-line (e.g. missing ';'), cover the
             * preceding visible word/char instead of an invisible newline */
            if (gtk_text_iter_ends_line(&a)) {
                if (gtk_text_iter_get_line_offset(&a) > 0) {
                    gtk_text_iter_backward_char(&a);
                    if (gtk_text_iter_inside_word(&a)) gtk_text_iter_backward_word_start(&a);
                }
            } else if (gtk_text_iter_inside_word(&b) || gtk_text_iter_starts_word(&b)) {
                gtk_text_iter_forward_word_end(&b);
            } else {
                gtk_text_iter_forward_char(&b);
            }
        }
        if (!gtk_text_iter_equal(&a, &b)) {
            gtk_text_buffer_apply_tag_by_name(buf, DIAG_TAGS[d->severity], &a, &b);
        }
    }
    if (diags != NULL) g_ptr_array_unref(diags);
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t != NULL && t->buffer == buf && t->minimap != NULL) {
            gtk_widget_queue_draw(t->minimap);
        }
    }
}

/* Highlight and underline the diagnostics of path in its open tab */
static void apply_diagnostics(AppData* app, const gchar* path) {
    EditorTab* tab = editor_find_tab(app, path);
    if (tab == NULL || tab->buffer == NULL) return;
    code_diag_apply_buffer(app, tab->buffer, path);
}

void code_diag_entry_free(CodeDiagEntry* entry) {
    if (entry == NULL) return;
    g_free(entry->path);
    g_free(entry->diag.message);
    g_free(entry->diag.source);
    g_free(entry);
}

static gint cmp_diag_entry(gconstpointer a, gconstpointer b) {
    const CodeDiagEntry* da = *(const CodeDiagEntry* const*)a;
    const CodeDiagEntry* db = *(const CodeDiagEntry* const*)b;
    gint p = g_strcmp0(da->path, db->path);
    if (p != 0) return p;
    if (da->diag.line != db->diag.line) return da->diag.line - db->diag.line;
    if (da->diag.column != db->diag.column) return da->diag.column - db->diag.column;
    return (gint)da->diag.severity - (gint)db->diag.severity;
}

GPtrArray* code_diag_all(AppData* app) {
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)code_diag_entry_free);
    if (app == NULL || app->code_diag == NULL) return out;
    GHashTable* paths = g_hash_table_new(g_str_hash, g_str_equal);
    GHashTable* tables[] = {diag_of(app)->diagnostics, diag_of(app)->task_diagnostics};
    for (guint t = 0; t < G_N_ELEMENTS(tables); t++) {
        GHashTableIter pit;
        gpointer path_key = NULL;
        g_hash_table_iter_init(&pit, tables[t]);
        while (g_hash_table_iter_next(&pit, &path_key, NULL)) g_hash_table_add(paths, path_key);
    }
    GHashTableIter it;
    gpointer key = NULL;
    g_hash_table_iter_init(&it, paths);
    while (g_hash_table_iter_next(&it, &key, NULL)) {
        const gchar* path = key;
        GPtrArray* list = code_diag_file(app, path);
        for (guint i = 0; list != NULL && i < list->len; i++) {
            const LspDiagnostic* d = g_ptr_array_index(list, i);
            CodeDiagEntry* e = g_new0(CodeDiagEntry, 1);
            e->path = g_strdup(path);
            e->diag = *d;
            e->diag.message = g_strdup(d->message);
            e->diag.source = g_strdup(d->source);
            g_ptr_array_add(out, e);
        }
        if (list != NULL) g_ptr_array_unref(list);
    }
    g_hash_table_unref(paths);
    g_ptr_array_sort(out, cmp_diag_entry);
    return out;
}

static gint cmp_diag_pos(gconstpointer a, gconstpointer b) {
    const LspDiagnostic* da = *(const LspDiagnostic* const*)a;
    const LspDiagnostic* db = *(const LspDiagnostic* const*)b;
    if (da->line != db->line) return da->line - db->line;
    if (da->column != db->column) return da->column - db->column;
    return (gint)da->severity - (gint)db->severity;
}

gboolean code_diag_step(AppData* app, EditorTab* tab, gint line, gint index, gboolean forward,
                        gint* out_line, gint* out_index, LspDiagnostic** out_diag) {
    if (out_diag != NULL) *out_diag = NULL;
    if (app == NULL || app->code_diag == NULL || tab == NULL || tab->path == NULL) return FALSE;
    gchar* path = g_canonicalize_filename(tab->path, NULL);
    GPtrArray* sorted = code_diag_file(app, path);
    g_free(path);
    if (sorted == NULL) return FALSE;
    g_ptr_array_sort(sorted, cmp_diag_pos);

    const LspDiagnostic* chosen = NULL;
    if (forward) {
        for (guint i = 0; i < sorted->len; i++) {
            const LspDiagnostic* d = g_ptr_array_index(sorted, i);
            if (d->line > line || (d->line == line && d->column > index)) {
                chosen = d;
                break;
            }
        }
        if (chosen == NULL) chosen = g_ptr_array_index(sorted, 0);
    } else {
        for (gint i = (gint)sorted->len - 1; i >= 0; i--) {
            const LspDiagnostic* d = g_ptr_array_index(sorted, (guint)i);
            if (d->line < line || (d->line == line && d->column < index)) {
                chosen = d;
                break;
            }
        }
        if (chosen == NULL) chosen = g_ptr_array_index(sorted, sorted->len - 1);
    }
    g_ptr_array_free(sorted, TRUE);
    if (chosen == NULL) return FALSE;

    if (out_line != NULL) *out_line = chosen->line;
    if (out_index != NULL) *out_index = chosen->column;
    if (out_diag != NULL) {
        LspDiagnostic* copy = g_new0(LspDiagnostic, 1);
        *copy = *chosen;
        copy->message = g_strdup(chosen->message);
        copy->source = g_strdup(chosen->source);
        *out_diag = copy;
    }
    return TRUE;
}

gchar* code_diag_at(AppData* app, EditorTab* tab, gint line, gint index) {
    if (app == NULL || app->code_diag == NULL || tab == NULL || tab->path == NULL) return NULL;
    gchar* path = g_canonicalize_filename(tab->path, NULL);
    GPtrArray* diags = code_diag_file(app, path);
    g_free(path);
    GString* out = NULL;
    static const gchar* const NAMES[] = {NULL, "error", "warning", "info", "hint"};
    for (guint i = 0; diags != NULL && i < diags->len; i++) {
        LspDiagnostic* d = g_ptr_array_index(diags, i);
        gboolean after_start = line > d->line || (line == d->line && index >= d->column);
        gboolean before_end = line < d->end_line || (line == d->end_line && index <= MAX(d->end_column, d->column + 1));
        if (!after_start || !before_end) continue;
        if (out == NULL) out = g_string_new(NULL);
        else g_string_append(out, "\n\n");
        g_string_append_printf(out, "**%s**%s%s%s: ", NAMES[d->severity], d->source != NULL ? " (" : "",
                               d->source != NULL ? d->source : "", d->source != NULL ? ")" : "");
        /* Plain text in Markdown: escape the special characters */
        for (const gchar* p = d->message; *p != '\0'; p++) {
            if (strchr("\\`*_[]<>#|", *p) != NULL) g_string_append_c(out, '\\');
            g_string_append_c(out, *p);
        }
    }
    if (diags != NULL) g_ptr_array_unref(diags);
    return out != NULL ? g_string_free(out, FALSE) : NULL;
}

gchar* code_diag_line(AppData* app, EditorTab* tab, gint line, LspSeverity* out_severity) {
    if (out_severity != NULL) *out_severity = LSP_SEVERITY_ERROR;
    if (app == NULL || app->code_diag == NULL || tab == NULL || tab->path == NULL || line < 0) return NULL;
    gchar* path = g_canonicalize_filename(tab->path, NULL);
    GPtrArray* diags = code_diag_file(app, path);
    g_free(path);
    if (diags == NULL) return NULL;

    const LspDiagnostic* best = NULL;
    for (guint i = 0; i < diags->len; i++) {
        const LspDiagnostic* d = g_ptr_array_index(diags, i);
        if (line < d->line || line > d->end_line) continue;
        if (best == NULL || d->severity < best->severity ||
            (d->severity == best->severity && d->column < best->column)) {
            best = d;
        }
    }
    g_ptr_array_unref(diags); /* best stays: the tables own it */
    if (best == NULL || best->message == NULL) return NULL;
    if (out_severity != NULL) *out_severity = best->severity;

    GString* s = g_string_new(NULL);
    gboolean prev_sp = FALSE;
    for (const gchar* p = best->message; *p != '\0'; p++) {
        if (*p == '\n' || *p == '\r' || *p == '\t') {
            if (!prev_sp && s->len > 0) g_string_append_c(s, ' ');
            prev_sp = TRUE;
        } else {
            g_string_append_c(s, *p);
            prev_sp = (*p == ' ');
        }
    }
    if (best->source != NULL && best->source[0] != '\0') {
        g_string_append_printf(s, " [%s]", best->source);
    }
    return g_string_free(s, FALSE);
}

void code_diag_count(AppData* app, EditorTab* tab, guint* errors, guint* warnings) {
    *errors = *warnings = 0;
    if (app->code_diag == NULL || tab == NULL || tab->path == NULL) return;
    gchar* path = g_canonicalize_filename(tab->path, NULL);
    GPtrArray* diags = code_diag_file(app, path);
    g_free(path);
    for (guint i = 0; diags != NULL && i < diags->len; i++) {
        LspDiagnostic* d = g_ptr_array_index(diags, i);
        if (d->severity == LSP_SEVERITY_ERROR) (*errors)++;
        else if (d->severity == LSP_SEVERITY_WARNING) (*warnings)++;
    }
    if (diags != NULL) g_ptr_array_unref(diags);
}

/* The byte index of the 0-based character column in line of path, from
 * its open tab (a closed file is not read: the column is taken as bytes) */
static gint task_column_to_byte(AppData* app, const gchar* path, gint line, gint column) {
    EditorTab* t = editor_find_tab(app, path);
    if (t == NULL || t->buffer == NULL || column <= 0) return MAX(column, 0);
    if (line < 0 || line >= gtk_text_buffer_get_line_count(t->buffer)) return column;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(t->buffer, &it, line);
    gint chars = gtk_text_iter_get_chars_in_line(&it);
    gtk_text_iter_set_line_offset(&it, MIN(column, MAX(chars - 1, 0)));
    return gtk_text_iter_get_line_index(&it);
}

void code_diag_set_task(AppData* app, const GPtrArray* entries) {
    if (app == NULL) return;
    CodeDiag* ci = diag_of(app);
    if (g_hash_table_size(ci->task_diagnostics) == 0 && (entries == NULL || entries->len == 0)) return;
    /* The files to underline again: those of the last task and of this one */
    GHashTable* touched = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    GHashTableIter it;
    gpointer key = NULL;
    g_hash_table_iter_init(&it, ci->task_diagnostics);
    while (g_hash_table_iter_next(&it, &key, NULL)) g_hash_table_add(touched, g_strdup(key));
    g_hash_table_remove_all(ci->task_diagnostics);
    for (guint i = 0; entries != NULL && i < entries->len; i++) {
        const CodeDiagEntry* e = g_ptr_array_index(entries, i);
        if (e->path == NULL) continue;
        gchar* canon = g_canonicalize_filename(e->path, NULL);
        GPtrArray* list = g_hash_table_lookup(ci->task_diagnostics, canon);
        if (list == NULL) {
            list = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_diagnostic_free);
            g_hash_table_insert(ci->task_diagnostics, g_strdup(canon), list);
        }
        LspDiagnostic* d = g_new0(LspDiagnostic, 1);
        *d = e->diag;
        d->column = task_column_to_byte(app, canon, e->diag.line, e->diag.column);
        d->end_line = d->line;
        d->end_column = d->column;
        d->message = g_strdup(e->diag.message);
        d->source = g_strdup(e->diag.source);
        g_ptr_array_add(list, d);
        g_hash_table_add(touched, canon);
    }
    g_hash_table_iter_init(&it, touched);
    while (g_hash_table_iter_next(&it, &key, NULL)) apply_diagnostics(app, key);
    g_hash_table_unref(touched);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
    app_emit(app, APP_EVENT_DIAGNOSTICS_CHANGED);
}

void code_diag_store(AppData* app, const gchar* path, GtkTextBuffer* buffer, GPtrArray* diags) {
    if (app == NULL || path == NULL) return;
    g_hash_table_replace(diag_of(app)->diagnostics, g_strdup(path), diags);
    if (buffer != NULL) {
        code_diag_apply_buffer(app, buffer, path);
    } else {
        apply_diagnostics(app, path);
    }
    app_emit(app, APP_EVENT_STATUS_CHANGED);
    app_emit(app, APP_EVENT_DIAGNOSTICS_CHANGED);
}

void code_diag_forget(AppData* app, const gchar* path) {
    if (app == NULL || app->code_diag == NULL || path == NULL) return;
    if (g_hash_table_remove(diag_of(app)->diagnostics, path)) {
        app_emit(app, APP_EVENT_STATUS_CHANGED);
        app_emit(app, APP_EVENT_DIAGNOSTICS_CHANGED);
    }
}

gboolean code_diag_known(AppData* app, const gchar* path) {
    if (app == NULL || app->code_diag == NULL || path == NULL) return FALSE;
    CodeDiag* cd = diag_of(app);
    return g_hash_table_contains(cd->diagnostics, path) || g_hash_table_contains(cd->task_diagnostics, path);
}

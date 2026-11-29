/* Workspace edits of language servers (see code_edits.h) */
#include "code/code_edits.h"
#include "code/lsp_edit.h"
#include "core/vfs.h"
#include "editor/editor.h"
#include "editor/file_save.h"

/* Deep copy of LspFileEdits* for background worker */
static LspFileEdits* copy_file_edits(const LspFileEdits* src) {
    LspFileEdits* dst = g_new0(LspFileEdits, 1);
    dst->path = g_strdup(src->path);
    dst->edits = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_text_edit_free);
    for (guint i = 0; src->edits != NULL && i < src->edits->len; i++) {
        const LspTextEdit* te = g_ptr_array_index(src->edits, i);
        LspTextEdit* c = g_new0(LspTextEdit, 1);
        *c = *te;
        c->new_text = g_strdup(te->new_text);
        g_ptr_array_add(dst->edits, c);
    }
    return dst;
}

/* Apply edits directly to an open GtkTextBuffer in descending order (single undo) */
typedef struct {
    gint sl, sc;
    gint el, ec;
    const gchar* text;
} BufEdit;

static gint cmp_buf_edit_desc(gconstpointer a, gconstpointer b) {
    const BufEdit* ea = a;
    const BufEdit* eb = b;
    if (ea->sl != eb->sl) return eb->sl - ea->sl;
    if (ea->sc != eb->sc) return eb->sc - ea->sc;
    if (ea->el != eb->el) return eb->el - ea->el;
    return eb->ec - ea->ec;
}

gchar* code_edits_line(GtkTextBuffer* buf, gint line) {
    gint lines = gtk_text_buffer_get_line_count(buf);
    if (line < 0 || line >= lines) return g_strdup("");
    GtkTextIter s, e;
    gtk_text_buffer_get_iter_at_line(buf, &s, line);
    e = s;
    if (!gtk_text_iter_ends_line(&e)) gtk_text_iter_forward_to_line_end(&e);
    return gtk_text_iter_get_slice(&s, &e);
}

guint code_edits_apply_buffer(GtkTextBuffer* buf, const GPtrArray* edits, gboolean utf8) {
    if (buf == NULL || edits == NULL || edits->len == 0) return 0;
    GArray* list = g_array_sized_new(FALSE, FALSE, sizeof(BufEdit), edits->len);
    for (guint i = 0; i < edits->len; i++) {
        const LspTextEdit* te = g_ptr_array_index(edits, i);
        gchar* sline = code_edits_line(buf, te->start_line);
        gint sc = lsp_column_to_byte(sline, -1, te->start_col, utf8);
        g_free(sline);
        gchar* eline = code_edits_line(buf, te->end_line);
        gint ec = lsp_column_to_byte(eline, -1, te->end_col, utf8);
        g_free(eline);
        BufEdit be = {.sl = te->start_line, .sc = sc, .el = te->end_line, .ec = ec,
                      .text = te->new_text != NULL ? te->new_text : ""};
        g_array_append_val(list, be);
    }
    g_array_sort(list, cmp_buf_edit_desc);

    gint lines = gtk_text_buffer_get_line_count(buf);
    gtk_text_buffer_begin_user_action(buf);
    for (guint i = 0; i < list->len; i++) {
        const BufEdit* be = &g_array_index(list, BufEdit, i);
        GtkTextIter s, e;
        gtk_text_buffer_get_iter_at_line(buf, &s, CLAMP(be->sl, 0, lines - 1));
        GtkTextIter seol = s;
        if (!gtk_text_iter_ends_line(&seol)) gtk_text_iter_forward_to_line_end(&seol);
        gtk_text_iter_set_line_index(&s, CLAMP(be->sc, 0, gtk_text_iter_get_line_index(&seol)));

        gtk_text_buffer_get_iter_at_line(buf, &e, CLAMP(be->el, 0, lines - 1));
        GtkTextIter eeol = e;
        if (!gtk_text_iter_ends_line(&eeol)) gtk_text_iter_forward_to_line_end(&eeol);
        gtk_text_iter_set_line_index(&e, CLAMP(be->ec, 0, gtk_text_iter_get_line_index(&eeol)));

        gtk_text_buffer_delete(buf, &s, &e);
        gtk_text_buffer_insert(buf, &s, be->text, -1);
    }
    gtk_text_buffer_end_user_action(buf);
    guint n = list->len;
    g_array_free(list, TRUE);
    return n;
}

typedef struct {
    AppData* app;
    gboolean utf8;
    GPtrArray* files; /* LspFileEdits* written on the worker */
    guint edits;      /* applied so far (open tabs, then the files) */
    guint done_files;
    guint failed;
    CodeEditsDoneFunc done;
    gpointer data;
} DiskJob;

static void disk_job_free(gpointer data) {
    DiskJob* j = data;
    if (j->files != NULL) g_ptr_array_unref(j->files);
    g_free(j);
}

static void disk_worker(GTask* task, gpointer src, gpointer task_data, GCancellable* canc) {
    (void)src;
    (void)canc;
    DiskJob* j = task_data;
    for (guint i = 0; i < j->files->len; i++) {
        LspFileEdits* fe = g_ptr_array_index(j->files, i);
        gchar* content = NULL;
        gsize len = 0;
        if (!vfs_file_get_contents(fe->path, 64 * 1024 * 1024, &content, &len, NULL)) {
            j->failed++;
            continue;
        }
        gchar* updated = lsp_edit_apply(content, fe->edits, j->utf8, NULL);
        g_free(content);
        if (updated == NULL) {
            j->failed++;
            continue;
        }
        if (file_save_text(fe->path, updated, -1, NULL)) {
            j->done_files++;
            j->edits += fe->edits->len;
        } else {
            j->failed++;
        }
        g_free(updated);
    }
    g_task_return_boolean(task, TRUE);
}

static void on_disk_done(GObject* src, GAsyncResult* res, gpointer data) {
    (void)src;
    (void)data;
    DiskJob* j = g_task_get_task_data(G_TASK(res));
    if (j == NULL) return;
    if (j->done != NULL) j->done(j->app, j->edits, j->done_files, j->failed, j->data);
}

void code_edits_apply(AppData* app, const LspWorkspaceEdit* edit, gboolean utf8, CodeEditsDoneFunc done,
                      gpointer data) {
    DiskJob* j = g_new0(DiskJob, 1);
    j->app = app;
    j->utf8 = utf8;
    j->done = done;
    j->data = data;
    j->files = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_file_edits_free);
    for (guint i = 0; edit != NULL && edit->files != NULL && i < edit->files->len; i++) {
        LspFileEdits* fe = g_ptr_array_index(edit->files, i);
        if (fe == NULL || fe->path == NULL || fe->edits == NULL || fe->edits->len == 0) continue;
        EditorTab* open = editor_find_tab(app, fe->path);
        if (open != NULL && open->buffer != NULL) {
            j->edits += code_edits_apply_buffer(open->buffer, fe->edits, utf8);
            j->done_files++;
        } else {
            g_ptr_array_add(j->files, copy_file_edits(fe));
        }
    }
    if (j->files->len == 0) {
        if (done != NULL) done(app, j->edits, j->done_files, 0, data);
        disk_job_free(j);
        return;
    }
    GTask* task = g_task_new(NULL, NULL, on_disk_done, NULL);
    g_task_set_task_data(task, j, disk_job_free);
    g_task_run_in_thread(task, disk_worker);
    g_object_unref(task);
}

/* Multi-file symbol rename via LSP (see code_rename.h) */
#include "code/code_rename.h"
#include "code/code_edits.h"
#include "code/code_intel.h"
#include "code/code_symbol.h"
#include "core/app_events.h"
#include "core/i18n.h"
#include "widgets/dialog.h"
#include <string.h>

#define RESPONSE_RENAME 1

typedef struct {
    AppData* app;
    EditorTab* tab;
    CodeNavMessageFunc message;
    gint line;
    gint col; /* byte index */
    gchar* old_name;
    gchar* new_name;
    gboolean utf8;
} RenameCtx;

static void rename_ctx_free(RenameCtx* ctx) {
    if (ctx == NULL) return;
    g_free(ctx->old_name);
    g_free(ctx->new_name);
    g_free(ctx);
}

static gboolean tab_alive(AppData* app, EditorTab* tab) {
    return app != NULL && tab != NULL && g_list_find(app->editors, tab) != NULL;
}

static void report_msg(RenameCtx* ctx, const gchar* msg) {
    if (ctx->message != NULL && tab_alive(ctx->app, ctx->tab)) {
        ctx->message(ctx->tab, msg);
    }
}

static void finish_rename_summary(AppData* app, EditorTab* tab, CodeNavMessageFunc message,
                                  const gchar* old_name, const gchar* new_name,
                                  guint total_edits, guint total_files, guint failed) {
    gchar* e_str = g_strdup_printf(ngettext("%u edit", "%u edits", total_edits), total_edits);
    gchar* f_str = g_strdup_printf(ngettext("%u file", "%u files", total_files), total_files);
    gchar* summary;
    if (failed > 0) {
        summary = g_strdup_printf(_("Renamed “%1$s” to “%2$s” (%3$s in %4$s; %5$u failed)"),
                                  old_name, new_name, e_str, f_str, failed);
    } else {
        summary = g_strdup_printf(_("Renamed “%1$s” to “%2$s” (%3$s in %4$s)"),
                                  old_name, new_name, e_str, f_str);
    }
    app_notice(app, summary, FALSE);
    if (message != NULL && tab_alive(app, tab)) message(tab, summary);
    g_free(summary);
    g_free(e_str);
    g_free(f_str);
    app_emit(app, APP_EVENT_FILES_CHANGED);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}

/* After the edits: the summary (ctx freed) */
static void on_renamed(AppData* app, guint edits, guint files, guint failed, gpointer data) {
    RenameCtx* ctx = data;
    finish_rename_summary(app, ctx->tab, ctx->message, ctx->old_name, ctx->new_name, edits, files, failed);
    rename_ctx_free(ctx);
}

static void on_rename_edits(AppData* app, EditorTab* tab, LspWorkspaceEdit* edit, gpointer data) {
    (void)tab;
    RenameCtx* ctx = data;
    if (edit == NULL || edit->files == NULL || edit->files->len == 0) {
        report_msg(ctx, _("No rename edits returned by language server"));
        rename_ctx_free(ctx);
        return;
    }
    code_edits_apply(app, edit, ctx->utf8, on_renamed, ctx);
}

typedef struct {
    RenameCtx* ctx;
    GtkWidget* dialog;
    GtkWidget* entry;
} RenameDialog;

static void rename_dialog_free(gpointer data) {
    RenameDialog* rd = data;
    if (rd->ctx != NULL) rename_ctx_free(rd->ctx);
    g_free(rd);
}

static void submit_rename(RenameDialog* rd) {
    gchar* next = g_strdup(gtk_editable_get_text(GTK_EDITABLE(rd->entry)));
    g_strstrip(next);
    if (next[0] == '\0' || g_strcmp0(next, rd->ctx->old_name) == 0) {
        g_free(next);
        app_dialog_destroy(APP_DIALOG(rd->dialog));
        return;
    }
    RenameCtx* ctx = rd->ctx;
    rd->ctx = NULL; /* transferred to rename request */
    ctx->new_name = next;
    app_dialog_destroy(APP_DIALOG(rd->dialog));

    if (!tab_alive(ctx->app, ctx->tab) ||
        !code_intel_rename(ctx->app, ctx->tab, ctx->line, ctx->col, ctx->new_name, on_rename_edits, ctx)) {
        report_msg(ctx, _("Could not send rename request to language server"));
        rename_ctx_free(ctx);
    }
}

static void on_dialog_response(AppDialog* dialog, gint response, gpointer data) {
    RenameDialog* rd = data;
    if (response == RESPONSE_RENAME) {
        submit_rename(rd);
        return;
    }
    app_dialog_destroy(dialog);
}

static void on_entry_activate(GtkEntry* entry, gpointer data) {
    (void)entry;
    submit_rename(data);
}

static void show_rename_dialog(RenameCtx* ctx) {
    if (!tab_alive(ctx->app, ctx->tab) || ctx->app->window == NULL || app_dialog_is_open(ctx->app->window)) {
        rename_ctx_free(ctx);
        return;
    }
    RenameDialog* rd = g_new0(RenameDialog, 1);
    rd->ctx = ctx;

    rd->dialog = app_dialog_new(_("Rename Symbol"), ctx->app->window,
                                _("_Cancel"), APP_RESPONSE_CANCEL,
                                _("_Rename"), RESPONSE_RENAME, NULL);
    app_dialog_set_width(APP_DIALOG(rd->dialog), 420);
    app_dialog_set_default_response(APP_DIALOG(rd->dialog), RESPONSE_RENAME);

    GtkWidget* area = gtk_box_new(GTK_ORIENTATION_VERTICAL, 8);
    gtk_widget_set_margin_top(area, 14);
    gtk_widget_set_margin_bottom(area, 14);
    gtk_widget_set_margin_start(area, 16);
    gtk_widget_set_margin_end(area, 16);
    gtk_box_append(GTK_BOX(app_dialog_get_content_area(APP_DIALOG(rd->dialog))), area);

    gchar* prompt = g_strdup_printf(_("New name for “%s”:"), ctx->old_name);
    GtkWidget* lbl = gtk_label_new(prompt);
    g_free(prompt);
    gtk_label_set_xalign(GTK_LABEL(lbl), 0.0f);
    gtk_box_append(GTK_BOX(area), lbl);

    rd->entry = gtk_entry_new();
    gtk_editable_set_text(GTK_EDITABLE(rd->entry), ctx->old_name);
    gtk_editable_select_region(GTK_EDITABLE(rd->entry), 0, -1);
    g_signal_connect(rd->entry, "activate", G_CALLBACK(on_entry_activate), rd);
    gtk_box_append(GTK_BOX(area), rd->entry);

    g_signal_connect(rd->dialog, "response", G_CALLBACK(on_dialog_response), rd);
    g_object_set_data_full(G_OBJECT(rd->dialog), "rename-dialog", rd, rename_dialog_free);
    app_dialog_present(APP_DIALOG(rd->dialog));
    gtk_widget_grab_focus(rd->entry);
}

static void on_prepare_done(AppData* app, EditorTab* tab, gboolean ok, const gchar* placeholder,
                            gint sl, gint sc, gint el, gint ec, gpointer data) {
    (void)app;
    RenameCtx* ctx = data;
    if (!ok) {
        report_msg(ctx, _("Cannot rename the symbol at the cursor"));
        rename_ctx_free(ctx);
        return;
    }
    if (placeholder != NULL && placeholder[0] != '\0') {
        g_free(ctx->old_name);
        ctx->old_name = g_strdup(placeholder);
    } else if (sl >= 0 && sl == el && ec > sc && tab_alive(ctx->app, tab)) {
        gchar* line = code_edits_line(tab->buffer, sl);
        gsize len = strlen(line);
        if ((gsize)ec <= len) {
            g_free(ctx->old_name);
            ctx->old_name = g_strndup(line + sc, (gsize)(ec - sc));
        }
        g_free(line);
    }
    show_rename_dialog(ctx);
}

void code_rename_start(AppData* app, EditorTab* tab, CodeNavMessageFunc message) {
    if (app == NULL || tab == NULL || tab->buffer == NULL) return;
    if (!code_nav_is_code(tab)) {
        if (message != NULL) message(tab, _("No code navigation for this file type"));
        return;
    }
    if (!code_intel_supports_rename(app, tab)) {
        if (message != NULL) message(tab, _("Rename requires a running language server"));
        return;
    }

    GtkTextIter cur;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &cur, gtk_text_buffer_get_insert(tab->buffer));
    gint line = gtk_text_iter_get_line(&cur);
    gint col = gtk_text_iter_get_line_index(&cur);

    gchar* line_str = code_edits_line(tab->buffer, line);
    gint ws = 0, we = 0;
    CodeLang lang = code_lang_from_name(tab->path);
    gchar* word = code_word_at(line_str, -1, col, lang, &ws, &we)
                      ? g_strndup(line_str + ws, (gsize)(we - ws))
                      : NULL;
    g_free(line_str);
    if (word == NULL || word[0] == '\0') {
        g_free(word);
        if (message != NULL) message(tab, _("No symbol at the cursor"));
        return;
    }

    RenameCtx* ctx = g_new0(RenameCtx, 1);
    ctx->app = app;
    ctx->tab = tab;
    ctx->message = message;
    ctx->line = line;
    ctx->col = col;
    ctx->old_name = word;
    ctx->utf8 = code_intel_utf8_positions(app, tab);

    if (!code_intel_prepare_rename(app, tab, line, col, on_prepare_done, ctx)) {
        show_rename_dialog(ctx);
    }
}

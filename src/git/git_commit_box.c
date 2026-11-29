/* The commit box of the Changes view (see git_commit_box.h) */
#include "git/git_commit_box.h"
#include "core/i18n.h"
#include "git/git_stage.h"
#include "theme/theme.h"

#define GIT_COMMIT_BOX_KEY "lookin-git-commit-box"

struct GitCommitBox {
    AppData* app;
    GtkWidget* widget;       /* the box (owns this struct) */
    GtkTextBuffer* buffer;   /* the message */
    GtkWidget* view;
    GtkWidget* placeholder;  /* over the empty message */
    GtkWidget* amend;        /* GtkCheckButton */
    GtkWidget* button;       /* Commit */
    GtkWidget* status;       /* the last commit, or what failed */
    gchar* root;
    guint staged;
    gboolean running;        /* a commit is on its way */
    GCancellable* cancel;    /* the commit or the read of the HEAD message */
    GitCommittedFunc committed;
    GitCommitLeaveFunc leave;
    gpointer data;
};

static void ensure_css(void) {
    static gboolean done = FALSE;
    if (done) return;
    done = TRUE;
    theme_add_css("#git-commit-box textview, #git-commit-box textview text { background-color: @bg_input; color: @fg; }"
                  "#git-commit-box .git-commit-frame { border: 1px solid @border; border-radius: 4px; }"
                  "#git-commit-box .git-commit-frame:focus-within { border-color: @focus_ring; }"
                  "#git-commit-box label.git-commit-placeholder { color: @fg_faint; }"
                  "#git-commit-box label.git-commit-error { color: @error; }"
                  "#git-commit-box label.git-commit-done { color: @fg_subtle; }");
}

static gboolean message_empty(GitCommitBox* b) {
    GtkTextIter start;
    GtkTextIter end;
    gtk_text_buffer_get_bounds(b->buffer, &start, &end);
    gchar* text = gtk_text_buffer_get_text(b->buffer, &start, &end, FALSE);
    g_strstrip(text);
    gboolean empty = text[0] == '\0';
    g_free(text);
    return empty;
}

static gboolean amending(GitCommitBox* b) {
    return gtk_check_button_get_active(GTK_CHECK_BUTTON(b->amend));
}

/* The button's label and sensitivity, the placeholder */
static void update(GitCommitBox* b) {
    gchar* label = amending(b) ? g_strdup(_("_Amend Last Commit"))
                 : b->staged > 0 ? g_strdup_printf(ngettext("_Commit %u File", "_Commit %u Files", b->staged), b->staged)
                                 : g_strdup(_("_Commit"));
    gtk_button_set_label(GTK_BUTTON(b->button), label);
    g_free(label);
    gboolean can = b->root != NULL && !b->running && !message_empty(b) && (b->staged > 0 || amending(b));
    gtk_widget_set_sensitive(b->button, can);
    gtk_widget_set_sensitive(b->widget, b->root != NULL);
    gtk_widget_set_visible(b->placeholder, gtk_text_buffer_get_char_count(b->buffer) == 0);
}

static void show_status(GitCommitBox* b, const gchar* text, gboolean error) {
    gtk_label_set_text(GTK_LABEL(b->status), text != NULL ? text : "");
    gtk_widget_remove_css_class(b->status, error ? "git-commit-done" : "git-commit-error");
    gtk_widget_add_css_class(b->status, error ? "git-commit-error" : "git-commit-done");
    gtk_widget_set_visible(b->status, text != NULL && text[0] != '\0');
}

void git_commit_box_show_error(GitCommitBox* b, const gchar* text) {
    if (b != NULL) show_status(b, text, TRUE);
}

static void cancel_running(GitCommitBox* b) {
    if (b->cancel != NULL) {
        g_cancellable_cancel(b->cancel);
        g_clear_object(&b->cancel);
    }
    b->running = FALSE;
}

static void on_committed(GObject* source, GAsyncResult* res, gpointer data) {
    (void)source;
    GError* error = NULL;
    gchar* id = git_write_finish(res, &error);
    if (g_error_matches(error, G_IO_ERROR, G_IO_ERROR_CANCELLED)) { /* the box may be gone */
        g_error_free(error);
        return;
    }
    GitCommitBox* b = data;
    g_clear_object(&b->cancel);
    b->running = FALSE;
    if (id == NULL) {
        show_status(b, error->message, TRUE);
        g_error_free(error);
        update(b);
        return;
    }
    gchar* text = g_strdup_printf(_("Committed %s"), id);
    show_status(b, text, FALSE);
    g_free(text);
    gtk_text_buffer_set_text(b->buffer, "", 0);
    gtk_check_button_set_active(GTK_CHECK_BUTTON(b->amend), FALSE);
    update(b);
    if (b->committed != NULL) b->committed(id, b->data);
    g_free(id);
}

static void commit(GitCommitBox* b) {
    if (!gtk_widget_get_sensitive(b->button)) {
        if (b->root != NULL && !b->running && b->staged == 0 && !amending(b)) {
            show_status(b, _("Nothing is staged to commit: stage files with s"), TRUE);
        }
        return;
    }
    GtkTextIter start;
    GtkTextIter end;
    gtk_text_buffer_get_bounds(b->buffer, &start, &end);
    gchar* message = gtk_text_buffer_get_text(b->buffer, &start, &end, FALSE);
    cancel_running(b);
    b->running = TRUE;
    b->cancel = g_cancellable_new();
    show_status(b, _("Committing…"), FALSE);
    git_write_async(b->root, amending(b) ? GIT_WRITE_AMEND : GIT_WRITE_COMMIT, NULL, message, b->cancel,
                    on_committed, b);
    g_free(message);
    update(b);
}

static void on_commit_clicked(GtkButton* button, gpointer data) {
    (void)button;
    commit(data);
}

/* Amend checked on an empty message: the message of the commit amended */
static void on_head_message(GObject* source, GAsyncResult* res, gpointer data) {
    (void)source;
    GError* error = NULL;
    gchar* msg = git_write_finish(res, &error);
    if (g_error_matches(error, G_IO_ERROR, G_IO_ERROR_CANCELLED)) {
        g_error_free(error);
        return;
    }
    GitCommitBox* b = data;
    g_clear_object(&b->cancel);
    if (msg != NULL && amending(b) && gtk_text_buffer_get_char_count(b->buffer) == 0) {
        gchar* valid = g_utf8_make_valid(msg, -1);
        gtk_text_buffer_set_text(b->buffer, valid, -1);
        g_free(valid);
    }
    g_clear_error(&error);
    g_free(msg);
    update(b);
}

static void on_amend_toggled(GtkCheckButton* check, gpointer data) {
    GitCommitBox* b = data;
    if (gtk_check_button_get_active(check) && b->root != NULL && !b->running &&
        gtk_text_buffer_get_char_count(b->buffer) == 0) {
        cancel_running(b);
        b->cancel = g_cancellable_new();
        git_write_async(b->root, GIT_WRITE_HEAD_MESSAGE, NULL, NULL, b->cancel, on_head_message, b);
    }
    update(b);
}

static void on_buffer_changed(GtkTextBuffer* buffer, gpointer data) {
    (void)buffer;
    update(data);
}

/* Ctrl+Enter commits, Esc leaves; every other key is the text view's
 * (Ctrl+Q goes on to the window) */
static gboolean on_key(GtkEventControllerKey* ctrl, guint keyval, guint keycode, GdkModifierType state,
                       gpointer data) {
    (void)ctrl;
    (void)keycode;
    GitCommitBox* b = data;
    GdkModifierType mods = state & (GDK_CONTROL_MASK | GDK_ALT_MASK | GDK_SHIFT_MASK);
    if (mods == GDK_CONTROL_MASK && (keyval == GDK_KEY_Return || keyval == GDK_KEY_KP_Enter)) {
        commit(b);
        return TRUE;
    }
    if (mods == 0 && keyval == GDK_KEY_Escape) {
        if (b->leave != NULL) b->leave(b->data);
        return TRUE;
    }
    return FALSE;
}

void git_commit_box_set_root(GitCommitBox* b, const gchar* root) {
    if (b == NULL) return;
    if (g_strcmp0(b->root, root) != 0) {
        cancel_running(b);
        g_free(b->root);
        b->root = g_strdup(root);
        gtk_text_buffer_set_text(b->buffer, "", 0);
        gtk_check_button_set_active(GTK_CHECK_BUTTON(b->amend), FALSE);
        show_status(b, NULL, FALSE);
    }
    update(b);
}

void git_commit_box_set_staged(GitCommitBox* b, guint n) {
    if (b == NULL) return;
    b->staged = n;
    update(b);
}

void git_commit_box_focus(GitCommitBox* b) {
    if (b != NULL) gtk_widget_grab_focus(b->view);
}

GtkWidget* git_commit_box_widget(GitCommitBox* b) {
    return b != NULL ? b->widget : NULL;
}

static void git_commit_box_free(gpointer data) {
    GitCommitBox* b = data;
    cancel_running(b);
    g_free(b->root);
    g_free(b);
}

GitCommitBox* git_commit_box_new(AppData* app, GitCommittedFunc committed, GitCommitLeaveFunc leave,
                                 gpointer data) {
    ensure_css();
    GitCommitBox* b = g_new0(GitCommitBox, 1);
    b->app = app;
    b->committed = committed;
    b->leave = leave;
    b->data = data;

    b->view = gtk_text_view_new();
    b->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(b->view));
    gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(b->view), GTK_WRAP_WORD_CHAR);
    gtk_text_view_set_accepts_tab(GTK_TEXT_VIEW(b->view), FALSE);
    gtk_text_view_set_left_margin(GTK_TEXT_VIEW(b->view), 6);
    gtk_text_view_set_right_margin(GTK_TEXT_VIEW(b->view), 6);
    gtk_text_view_set_top_margin(GTK_TEXT_VIEW(b->view), 4);
    gtk_text_view_set_bottom_margin(GTK_TEXT_VIEW(b->view), 4);
    gtk_widget_set_tooltip_text(b->view, _("Commit Message (Ctrl+Enter: commit, Esc: back to the list)"));
    g_signal_connect(b->buffer, "changed", G_CALLBACK(on_buffer_changed), b);
    GtkEventController* keys = gtk_event_controller_key_new();
    gtk_event_controller_set_propagation_phase(keys, GTK_PHASE_CAPTURE);
    g_signal_connect(keys, "key-pressed", G_CALLBACK(on_key), b);
    gtk_widget_add_controller(b->view, keys);

    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_min_content_height(GTK_SCROLLED_WINDOW(scroll), 48);
    gtk_scrolled_window_set_max_content_height(GTK_SCROLLED_WINDOW(scroll), 140);
    gtk_scrolled_window_set_propagate_natural_height(GTK_SCROLLED_WINDOW(scroll), TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), b->view);

    b->placeholder = gtk_label_new(_("Message (Ctrl+Enter to commit)"));
    gtk_widget_add_css_class(b->placeholder, "git-commit-placeholder");
    gtk_widget_set_halign(b->placeholder, GTK_ALIGN_START);
    gtk_widget_set_valign(b->placeholder, GTK_ALIGN_START);
    gtk_widget_set_margin_start(b->placeholder, 8);
    gtk_widget_set_margin_top(b->placeholder, 4);
    gtk_widget_set_can_target(b->placeholder, FALSE);
    GtkWidget* overlay = gtk_overlay_new();
    gtk_overlay_set_child(GTK_OVERLAY(overlay), scroll);
    gtk_overlay_add_overlay(GTK_OVERLAY(overlay), b->placeholder);
    gtk_widget_add_css_class(overlay, "git-commit-frame");

    b->amend = gtk_check_button_new_with_mnemonic(_("A_mend"));
    gtk_widget_set_tooltip_text(b->amend, _("Replace the last commit (its message is offered)"));
    g_signal_connect(b->amend, "toggled", G_CALLBACK(on_amend_toggled), b);
    b->button = gtk_button_new_with_mnemonic(_("_Commit"));
    gtk_widget_set_tooltip_text(b->button, _("Commit Staged Changes (Ctrl+Enter)"));
    g_signal_connect(b->button, "clicked", G_CALLBACK(on_commit_clicked), b);
    b->status = gtk_label_new(NULL);
    gtk_label_set_xalign(GTK_LABEL(b->status), 0.0f);
    gtk_label_set_ellipsize(GTK_LABEL(b->status), PANGO_ELLIPSIZE_END);
    gtk_label_set_selectable(GTK_LABEL(b->status), TRUE);
    gtk_widget_set_hexpand(b->status, TRUE);
    gtk_widget_set_visible(b->status, FALSE);

    GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    gtk_box_append(GTK_BOX(row), b->status);
    GtkWidget* spacer = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_hexpand(spacer, TRUE);
    gtk_box_append(GTK_BOX(row), spacer);
    gtk_box_append(GTK_BOX(row), b->amend);
    gtk_box_append(GTK_BOX(row), b->button);

    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 4);
    gtk_widget_set_name(box, "git-commit-box");
    gtk_widget_set_margin_start(box, 8);
    gtk_widget_set_margin_end(box, 8);
    gtk_widget_set_margin_top(box, 6);
    gtk_widget_set_margin_bottom(box, 4);
    gtk_box_append(GTK_BOX(box), overlay);
    gtk_box_append(GTK_BOX(box), row);
    b->widget = box;
    g_object_set_data_full(G_OBJECT(box), GIT_COMMIT_BOX_KEY, b, git_commit_box_free);
    update(b);
    return b;
}

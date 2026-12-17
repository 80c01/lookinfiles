/* Panel status bars: the explorer bar (Git branch, app_notice() messages,
 * shown in the top bar while the explorer is hidden, sort order) and the preview bar
 * (name, size, modification date, type and encoding of the previewed entry). Editor tabs have
 * their own bar (editor_modes).
 *
 * The C before its port to Rust, for tools/rust_diff/diff_status_bar.c,
 * with the fix of the port: after a branch checkout the listing is reloaded
 * from the task's folder, not app->base_dir (reload_directory() frees it
 * before its scan reads the folder it was given). */
#include "chrome/status_bar.h"
#include "git/git_state.h"
#include "preview/preview_state.h"
#include "preview/preview_location.h"
#include "preview/dir_summary.h"
#include "core/i18n.h"
#include "core/remote_path.h"
#include "core/vfs.h"
#include "git/git_remote.h"
#include "core/app_events.h"
#include "explorer/file_list.h"
#include "core/file_types.h"
#include "git/git_utils.h"

/* Private to this file: the widgets of the explorer bar, the top-bar notice
 * and the preview bar (NULL until their create_*() call) */
struct StatusBars {
    GtkWidget* branch;        /* explorer bar: Git branch of base_dir */
    GtkWidget* notice_label;  /* explorer bar: app_notice() message */
    GtkWidget* undo_btn;      /* explorer bar: Undo after the message */
    GtkWidget* sort;          /* explorer bar: sort order of the files view */
    GtkWidget* topbar_notice; /* top bar: the message while the explorer is hidden */
    GtkWidget* topbar_notice_label;
    GtkWidget* topbar_undo_btn;
    GtkWidget* preview_bar;   /* shown under the preview page */
    GtkWidget* selection;     /* preview bar: previewed entry name */
    GtkWidget* size;          /* preview bar: file size */
    GtkWidget* mtime;         /* preview bar: modification age, full date in the tooltip */
    GtkWidget* type;          /* preview bar: file type / language */
    GtkWidget* encoding;      /* preview bar: text encoding, hidden if not text */
    GtkWidget* location;      /* preview bar: path of the value at the cursor (JSON) */
};

static struct StatusBars* bars_get(AppData* app) {
    if (app->status_bars == NULL) {
        app->status_bars = g_new0(struct StatusBars, 1);
    }
    return app->status_bars;
}

void status_bar_free(AppData* app) {
    g_clear_pointer(&app->status_bars, g_free);
}

/* How long an app_notice() message stays */
#define NOTICE_SECONDS 8

static guint notice_timeout_id;
static guint notice_shown_serial;

static gboolean on_notice_timeout(gpointer data) {
    notice_timeout_id = 0;
    app_notice((AppData*)data, NULL, FALSE);
    return G_SOURCE_REMOVE;
}

static void on_undo_clicked(GtkButton* btn, gpointer data) {
    (void)btn;
    undo_last_file_move((AppData*)data);
}

static void set_notice(GtkWidget* label, GtkWidget* undo, const gchar* text, gboolean with_undo) {
    if (label == NULL) {
        return;
    }
    gtk_label_set_text(GTK_LABEL(label), text != NULL ? text : "");
    gtk_widget_set_visible(label, text != NULL);
    gtk_widget_set_visible(undo, text != NULL && with_undo);
}

/* The app_notice() message and its Undo button, in the explorer bar or, while
 * the explorer is hidden, in the top bar; a new message restarts the timeout */
static void update_notice(AppData* app) {
    struct StatusBars* b = bars_get(app);
    gboolean undo = FALSE;
    guint serial = 0;
    const gchar* notice = app_notice_get(app, &undo, &serial);
    gboolean shown = (notice != NULL);
    gboolean in_explorer = (app->left_vbox == NULL) || gtk_widget_get_visible(app->left_vbox);
    set_notice(b->notice_label, b->undo_btn, in_explorer ? notice : NULL, undo);
    set_notice(b->topbar_notice_label, b->topbar_undo_btn, in_explorer ? NULL : notice, undo);
    if (b->topbar_notice != NULL) {
        gtk_widget_set_visible(b->topbar_notice, shown && !in_explorer);
    }
    if (notice_shown_serial != serial) {
        notice_shown_serial = serial;
        if (notice_timeout_id != 0) {
            g_source_remove(notice_timeout_id);
            notice_timeout_id = 0;
        }
        if (shown) {
            notice_timeout_id = g_timeout_add_seconds(NOTICE_SECONDS, on_notice_timeout, app);
        }
    }
}

static GtkWidget* undo_button_new(AppData* app) {
    GtkWidget* undo = gtk_button_new_with_mnemonic(_("_Undo"));
    gtk_button_set_has_frame(GTK_BUTTON(undo), FALSE);
    gtk_widget_set_focusable(undo, FALSE);
    gtk_widget_set_tooltip_text(undo, _("Undo the Last Trash or Rename (u)"));
    gtk_widget_set_visible(undo, FALSE);
    g_signal_connect(undo, "clicked", G_CALLBACK(on_undo_clicked), app);
    return undo;
}

static GtkWidget* git_branches_popover = NULL;

/* A branch checkout, run in a worker thread (libgit2 rewrites the work tree) */
typedef struct {
    AppData* app;
    gchar* dir;
    gchar* branch_name;
    gboolean ok;
    gchar* err_msg;
} BranchSwitchData;

static void branch_switch_data_free(gpointer data) {
    BranchSwitchData* bd = data;
    g_free(bd->dir);
    g_free(bd->branch_name);
    g_free(bd->err_msg);
    g_free(bd);
}

static void switch_branch_thread(GTask* task, gpointer source, gpointer task_data,
                                 GCancellable* cancellable) {
    (void)source;
    (void)cancellable;
    BranchSwitchData* bd = task_data;
    bd->ok = vfs_is_remote(bd->dir) ? git_remote_checkout(bd->dir, bd->branch_name, &bd->err_msg)
                                    : git_checkout_branch(bd->dir, bd->branch_name, &bd->err_msg);
    g_task_return_boolean(task, TRUE);
}

static void on_branch_switched(GObject* source, GAsyncResult* res, gpointer user_data) {
    (void)source;
    (void)user_data;
    BranchSwitchData* bd = g_task_get_task_data(G_TASK(res));
    AppData* app = bd->app;
    if (bd->ok) {
        gchar* msg = g_strdup_printf(_("Switched to branch “%s”"), bd->branch_name);
        app_notice(app, msg, FALSE);
        g_free(msg);
        /* The explorer may have moved elsewhere meanwhile: only reload the
         * listing that showed the repository */
        if (g_strcmp0(app->base_dir, bd->dir) == 0) {
            reload_directory(app, bd->dir);
        }
        app_emit(app, APP_EVENT_GIT_STATUS_CHANGED);
        app_emit(app, APP_EVENT_STATUS_CHANGED);
    } else {
        gchar* msg = g_strdup_printf(_("Could not switch to branch “%s”: %s"), bd->branch_name,
                                     bd->err_msg != NULL ? bd->err_msg : "unknown error");
        app_notice(app, msg, FALSE);
        g_free(msg);
    }
}

static void start_branch_switch(AppData* app, const gchar* branch_name) {
    BranchSwitchData* bd = g_new0(BranchSwitchData, 1);
    bd->app = app;
    bd->dir = g_strdup(app->base_dir);
    bd->branch_name = g_strdup(branch_name);
    GTask* task = g_task_new(NULL, NULL, on_branch_switched, NULL);
    g_task_set_task_data(task, bd, branch_switch_data_free);
    g_task_run_in_thread(task, switch_branch_thread);
    g_object_unref(task);
}

static void on_branch_item_clicked(GtkButton* btn, gpointer data) {
    GtkWidget* popover = GTK_WIDGET(data);
    AppData* app = (AppData*)g_object_get_data(G_OBJECT(btn), "app");
    const gchar* branch_name = (const gchar*)g_object_get_data(G_OBJECT(btn), "branch-name");
    gboolean is_head = GPOINTER_TO_INT(g_object_get_data(G_OBJECT(btn), "is-head"));

    gtk_popover_popdown(GTK_POPOVER(popover));

    if (is_head || app == NULL || branch_name == NULL) {
        return;
    }

    if (app->base_dir != NULL) {
        start_branch_switch(app, branch_name);
    }
}

static gboolean unparent_idle(gpointer data) {
    gtk_widget_unparent(GTK_WIDGET(data));
    g_object_unref(data);
    return G_SOURCE_REMOVE;
}

static void on_branches_popover_closed(GtkPopover* popover, gpointer data) {
    (void)data;
    git_branches_popover = NULL;
    g_idle_add(unparent_idle, g_object_ref(popover));
}

static gboolean on_branches_popover_key_pressed(GtkEventControllerKey* controller, guint keyval,
                                                guint keycode, GdkModifierType state, gpointer data) {
    (void)controller;
    (void)keycode;
    GtkWidget* popover = GTK_WIDGET(data);
    GdkModifierType mods = state & (GDK_CONTROL_MASK | GDK_ALT_MASK | GDK_SHIFT_MASK);
    if ((mods & GDK_CONTROL_MASK) && (keyval == GDK_KEY_q || keyval == GDK_KEY_Q)) {
        AppData* app = (AppData*)g_object_get_data(G_OBJECT(popover), "app");
        gtk_popover_popdown(GTK_POPOVER(popover));
        if (app != NULL) {
            app_emit(app, APP_EVENT_QUIT);
            return TRUE;
        }
    }
    return FALSE;
}

/* The branches popover, over the branch of the status bar (takes branches) */
static void popup_branches(AppData* app, GPtrArray* branches) {
    struct StatusBars* b = app->status_bars;
    GtkWidget* popover = gtk_popover_new();
    git_branches_popover = popover;
    gtk_widget_set_parent(popover, b->branch);
    gtk_popover_set_has_arrow(GTK_POPOVER(popover), FALSE);
    gtk_popover_set_position(GTK_POPOVER(popover), GTK_POS_TOP);
    gtk_widget_set_halign(popover, GTK_ALIGN_START);
    gtk_widget_set_size_request(popover, 260, -1);
    g_object_set_data(G_OBJECT(popover), "app", app);

    GtkEventController* key_ctrl = gtk_event_controller_key_new();
    g_signal_connect(key_ctrl, "key-pressed", G_CALLBACK(on_branches_popover_key_pressed), popover);
    gtk_widget_add_controller(popover, key_ctrl);

    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 2);
    gtk_widget_set_margin_start(box, 4);
    gtk_widget_set_margin_end(box, 4);
    gtk_widget_set_margin_top(box, 4);
    gtk_widget_set_margin_bottom(box, 4);

    GtkWidget* title = gtk_label_new(_("Git Branches"));
    gtk_widget_add_css_class(title, "dim-label");
    gtk_widget_set_margin_start(title, 6);
    gtk_widget_set_margin_top(title, 2);
    gtk_widget_set_margin_bottom(title, 4);
    gtk_label_set_xalign(GTK_LABEL(title), 0.0f);
    gtk_box_append(GTK_BOX(box), title);

    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_max_content_height(GTK_SCROLLED_WINDOW(scroll), 280);
    gtk_scrolled_window_set_propagate_natural_height(GTK_SCROLLED_WINDOW(scroll), TRUE);
    gtk_scrolled_window_set_propagate_natural_width(GTK_SCROLLED_WINDOW(scroll), TRUE);

    GtkWidget* list_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 1);
    gboolean has_remote_sep = FALSE;

    for (guint i = 0; i < branches->len; i++) {
        const GitBranchInfo* b = g_ptr_array_index(branches, i);
        if (b->is_remote && !has_remote_sep) {
            has_remote_sep = TRUE;
            GtkWidget* sep = gtk_separator_new(GTK_ORIENTATION_HORIZONTAL);
            gtk_widget_set_margin_top(sep, 4);
            gtk_widget_set_margin_bottom(sep, 4);
            gtk_box_append(GTK_BOX(list_box), sep);

            GtkWidget* rem_title = gtk_label_new(_("Remote Branches"));
            gtk_widget_add_css_class(rem_title, "dim-label");
            gtk_widget_set_margin_start(rem_title, 6);
            gtk_widget_set_margin_bottom(rem_title, 2);
            gtk_label_set_xalign(GTK_LABEL(rem_title), 0.0f);
            gtk_box_append(GTK_BOX(list_box), rem_title);
        }

        GtkWidget* btn = gtk_button_new();
        gtk_button_set_has_frame(GTK_BUTTON(btn), FALSE);
        gtk_widget_add_css_class(btn, "flat");

        GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);

        GtkWidget* mark = gtk_label_new("●");
        gtk_widget_set_opacity(mark, b->is_head ? 1.0 : 0.0);
        gtk_box_append(GTK_BOX(row), mark);

        GtkWidget* icon_label = gtk_label_new("⎇");
        if (b->is_remote) {
            gtk_widget_add_css_class(icon_label, "dim-label");
        }
        gtk_box_append(GTK_BOX(row), icon_label);

        GtkWidget* name_label = gtk_label_new(b->name);
        gtk_label_set_xalign(GTK_LABEL(name_label), 0.0f);
        gtk_label_set_ellipsize(GTK_LABEL(name_label), PANGO_ELLIPSIZE_MIDDLE);
        gtk_widget_set_hexpand(name_label, TRUE);
        if (b->is_remote) {
            gtk_widget_add_css_class(name_label, "dim-label");
        }
        gtk_box_append(GTK_BOX(row), name_label);

        if (b->is_head) {
            gtk_widget_add_css_class(btn, "menu-item-current");
            GtkWidget* cur = gtk_label_new(_("(current)"));
            gtk_widget_add_css_class(cur, "dim-label");
            gtk_box_append(GTK_BOX(row), cur);
            gtk_widget_set_tooltip_text(btn, _("Currently checked out branch"));
        } else if (b->is_remote) {
            gchar* tip = g_strdup_printf(_("Switch to remote tracking branch %s"), b->name);
            gtk_widget_set_tooltip_text(btn, tip);
            g_free(tip);
        } else {
            gchar* tip = g_strdup_printf(_("Switch to branch %s"), b->name);
            gtk_widget_set_tooltip_text(btn, tip);
            g_free(tip);
        }

        gtk_button_set_child(GTK_BUTTON(btn), row);

        g_object_set_data(G_OBJECT(btn), "app", app);
        g_object_set_data_full(G_OBJECT(btn), "branch-name", g_strdup(b->name), g_free);
        g_object_set_data(G_OBJECT(btn), "is-head", GINT_TO_POINTER(b->is_head));
        g_signal_connect(btn, "clicked", G_CALLBACK(on_branch_item_clicked), popover);

        gtk_box_append(GTK_BOX(list_box), btn);
    }

    g_ptr_array_unref(branches);

    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), list_box);
    gtk_box_append(GTK_BOX(box), scroll);

    gtk_popover_set_child(GTK_POPOVER(popover), box);
    g_signal_connect(popover, "closed", G_CALLBACK(on_branches_popover_closed), NULL);
    gtk_popover_popup(GTK_POPOVER(popover));
}

/* A remote machine's branches, listed there (git for-each-ref) off the
 * interface thread */
typedef struct {
    AppData* app;
    gchar* dir;
    GPtrArray* branches;
} BranchList;

static void branch_list_free(gpointer data) {
    BranchList* bl = data;
    g_free(bl->dir);
    if (bl->branches != NULL) g_ptr_array_unref(bl->branches);
    g_free(bl);
}

static void list_branches_thread(GTask* task, gpointer source, gpointer data, GCancellable* cancellable) {
    (void)task;
    (void)source;
    BranchList* bl = data;
    bl->branches = git_remote_list_branches(bl->dir, cancellable);
}

static void on_branches_listed(GObject* source, GAsyncResult* res, gpointer data) {
    (void)source;
    (void)data;
    BranchList* bl = g_task_get_task_data(G_TASK(res));
    AppData* app = bl->app;
    /* Still the folder shown, and no popover opened meanwhile */
    if (bl->branches == NULL || git_branches_popover != NULL || g_strcmp0(app->base_dir, bl->dir) != 0) return;
    popup_branches(app, g_steal_pointer(&bl->branches));
}

static void show_git_branches_popover(AppData* app) {
    if (app == NULL || app->status_bars == NULL || app->status_bars->branch == NULL || app->base_dir == NULL) {
        return;
    }
    if (git_branches_popover != NULL) {
        gtk_popover_popdown(GTK_POPOVER(git_branches_popover));
        return;
    }
    if (vfs_is_remote(app->base_dir)) {
        BranchList* bl = g_new0(BranchList, 1);
        bl->app = app;
        bl->dir = g_strdup(app->base_dir);
        GTask* task = g_task_new(NULL, NULL, on_branches_listed, NULL);
        g_task_set_task_data(task, bl, branch_list_free);
        g_task_run_in_thread(task, list_branches_thread);
        g_object_unref(task);
        return;
    }
    GPtrArray* branches = git_list_branches(app->base_dir);
    if (branches != NULL) popup_branches(app, branches);
}

static void on_status_branch_clicked(GtkGestureClick* gesture, gint n_press, gdouble x, gdouble y, gpointer data) {
    (void)gesture;
    (void)n_press;
    (void)x;
    (void)y;
    AppData* app = (AppData*)data;
    if (app != NULL) {
        show_git_branches_popover(app);
    }
}

static void on_status_sort_clicked(GtkGestureClick* gesture, gint n_press, gdouble x, gdouble y,
                                   gpointer data) {
    (void)gesture;
    (void)n_press;
    (void)x;
    (void)y;
    cycle_sort_mode((AppData*)data);
}

static GtkWidget* status_item_new(void) {
    GtkWidget* label = gtk_label_new("");
    gtk_widget_add_css_class(label, "status-item");
    gtk_label_set_ellipsize(GTK_LABEL(label), PANGO_ELLIPSIZE_MIDDLE);
    gtk_label_set_single_line_mode(GTK_LABEL(label), TRUE);
    gtk_widget_set_visible(label, FALSE);
    return label;
}

GtkWidget* create_explorer_bar(AppData* app) {
    GtkWidget* bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_add_css_class(bar, "panel-statusbar");

    GtkWidget* status_branch = status_item_new();
    gtk_widget_add_css_class(status_branch, "status-branch");
    gtk_widget_set_tooltip_text(status_branch, _("Git Branch of the Current Directory — Click to View Branches"));
    gtk_widget_set_cursor_from_name(status_branch, "pointer");
    GtkGesture* branch_click = gtk_gesture_click_new();
    g_signal_connect(branch_click, "pressed", G_CALLBACK(on_status_branch_clicked), app);
    gtk_widget_add_controller(status_branch, GTK_EVENT_CONTROLLER(branch_click));
    gtk_box_append(GTK_BOX(bar), status_branch);

    GtkWidget* status_notice = status_item_new();
    gtk_widget_set_hexpand(status_notice, TRUE);
    gtk_widget_set_halign(status_notice, GTK_ALIGN_START);
    gtk_box_append(GTK_BOX(bar), status_notice);

    GtkWidget* status_undo = undo_button_new(app);
    gtk_widget_add_css_class(status_undo, "status-item");
    gtk_box_append(GTK_BOX(bar), status_undo);

    /* Sort order of the files view; the other views are ordered by hand */
    GtkWidget* status_sort = status_item_new();
    gtk_widget_add_css_class(status_sort, "status-dim");
    gtk_widget_set_cursor_from_name(status_sort, "pointer");
    GtkGesture* sort_click = gtk_gesture_click_new();
    g_signal_connect(sort_click, "pressed", G_CALLBACK(on_status_sort_clicked), app);
    gtk_widget_add_controller(status_sort, GTK_EVENT_CONTROLLER(sort_click));
    gtk_box_append(GTK_BOX(bar), status_sort);

    struct StatusBars* b = bars_get(app);
    b->branch = status_branch;
    b->notice_label = status_notice;
    b->undo_btn = status_undo;
    b->sort = status_sort;
    return bar;
}

GtkWidget* create_topbar_notice(AppData* app) {
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 2);
    gtk_widget_set_valign(box, GTK_ALIGN_CENTER);
    gtk_widget_set_visible(box, FALSE);

    GtkWidget* label = gtk_label_new("");
    gtk_label_set_ellipsize(GTK_LABEL(label), PANGO_ELLIPSIZE_END);
    gtk_label_set_single_line_mode(GTK_LABEL(label), TRUE);
    gtk_widget_add_css_class(label, "topbar-notice");
    gtk_box_append(GTK_BOX(box), label);

    GtkWidget* undo = undo_button_new(app);
    gtk_widget_add_css_class(undo, "status-pill");
    gtk_box_append(GTK_BOX(box), undo);

    struct StatusBars* b = bars_get(app);
    b->topbar_notice = box;
    b->topbar_notice_label = label;
    b->topbar_undo_btn = undo;
    return box;
}

/* Preview bar: name of the previewed entry on the left; size, modification
 * date, type and encoding on the right */
GtkWidget* create_preview_bar(AppData* app) {
    GtkWidget* bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_add_css_class(bar, "panel-statusbar");

    GtkWidget* status_selection = status_item_new();
    gtk_widget_add_css_class(status_selection, "status-dim");
    gtk_box_append(GTK_BOX(bar), status_selection);

    GtkWidget* status_location = status_item_new();
    gtk_widget_set_tooltip_text(status_location, _("Path of the value at the cursor (y copies it)"));
    gtk_box_append(GTK_BOX(bar), status_location);

    GtkWidget* spacer = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_hexpand(spacer, TRUE);
    gtk_box_append(GTK_BOX(bar), spacer);

    GtkWidget* status_size = status_item_new();
    gtk_box_append(GTK_BOX(bar), status_size);

    GtkWidget* status_mtime = status_item_new();
    gtk_box_append(GTK_BOX(bar), status_mtime);

    GtkWidget* status_type = status_item_new();
    gtk_box_append(GTK_BOX(bar), status_type);

    GtkWidget* status_encoding = status_item_new();
    gtk_box_append(GTK_BOX(bar), status_encoding);

    struct StatusBars* b = bars_get(app);
    b->preview_bar = bar;
    b->selection = status_selection;
    b->size = status_size;
    b->mtime = status_mtime;
    b->type = status_type;
    b->encoding = status_encoding;
    b->location = status_location;
    return bar;
}

void status_bar_show_location(AppData* app) {
    struct StatusBars* b = app->status_bars;
    if (b == NULL || b->location == NULL) {
        return;
    }
    const gchar* path = preview_location_current(app);
    gtk_label_set_text(GTK_LABEL(b->location), path != NULL ? path : "");
    gtk_widget_set_visible(b->location, path != NULL);
}

/* Human-readable type / language of an explorer entry, like VS Code's language mode */
static gchar* status_type_label(const gchar* name, const gchar* type, FileKind kind,
                                const gchar* content_type) {
    if (g_strcmp0(type, "dir") == 0) {
        return g_strdup(_("Folder"));
    }
    if (g_strcmp0(type, "bookmark") == 0) {
        return g_strdup(_("Bookmark"));
    }
    if (g_strcmp0(type, "bm_folder") == 0) {
        return g_strdup(_("Bookmark Folder"));
    }
    if (g_strcmp0(type, "notebook") == 0) {
        return g_strdup(_("Notebook"));
    }
    if (g_strcmp0(type, "remote") == 0) {
        return g_strdup(_("Remote Machine"));
    }
    if (g_strcmp0(type, "local_machine") == 0) {
        return g_strdup(_("Local Machine"));
    }
    if (g_strcmp0(type, "machine_disks") == 0 || g_strcmp0(type, "remote_disks") == 0) {
        return g_strdup(_("Disks"));
    }
    if (g_strcmp0(type, "containers") == 0) {
        return g_strdup(_("Containers"));
    }
    if (g_strcmp0(type, "container") == 0) {
        return g_strdup(_("Container"));
    }
    if (g_strcmp0(type, "machine_wsl") == 0) {
        return g_strdup("WSL");
    }
    if (g_strcmp0(type, "wsl_distro") == 0) {
        return g_strdup(_("WSL Distribution"));
    }
    if (g_strcmp0(type, "disk") == 0 || g_strcmp0(type, "remote_disk") == 0) {
        return g_strdup(_("Disk"));
    }
    if (g_strcmp0(type, "remote_folder") == 0) {
        return g_strdup(_("Remote Folder"));
    }
    if (g_strcmp0(type, "trash") == 0) {
        return g_strdup(_("Trash"));
    }
    if (g_strcmp0(type, "trash_note") == 0) {
        return g_strdup(_("Trashed Note"));
    }
    if (g_strcmp0(type, "note") == 0 || g_strcmp0(type, "buffer") == 0) {
        return g_strdup(_("Note"));
    }
    const gchar* label = file_kind_label(kind);
    if (label != NULL) {
        return g_strdup(g_dpgettext2(NULL, "file kind", label));
    }
#ifdef HAVE_GSV
    /* The content type of the previewed text also finds scripts without extension (#!) */
    GtkSourceLanguageManager* lm = gtk_source_language_manager_get_default();
    GtkSourceLanguage* lang = gtk_source_language_manager_guess_language(lm, name, content_type);
    if (lang != NULL) {
        return g_strdup(gtk_source_language_get_name(lang));
    }
#else
    (void)content_type;
#endif
    const gchar* ext = file_extension(name);
    if (ext[0] != '\0') {
        return g_ascii_strup(ext, -1);
    }
    return g_strdup(_("Plain Text"));
}

/* Refresh the explorer bar (branch, message) and the preview bar (selected entry) */
void update_status_bar(AppData* app) {
    struct StatusBars* b = (app != NULL) ? app->status_bars : NULL;
    if (b == NULL || b->selection == NULL) {
        return;
    }

    /* The branch only makes sense for the files view (like the Git tab) */
    gboolean files_view = (app->sidebar_view == SIDEBAR_VIEW_FILES);
    gboolean remote = files_view && app->base_dir != NULL && vfs_is_remote(app->base_dir);
    const GitState* git = app->git_state;
    /* A remote machine's branch comes with its scan (git ran there) */
    gchar* branch = !files_view ? NULL
                    : remote    ? g_strdup(git_state_branch(git))
                                : git_read_branch(app->base_dir);
    if (branch != NULL) {
        gchar* root = remote ? NULL : find_git_root(app->base_dir);
        gboolean in_scanned_repo = remote || (root != NULL && g_strcmp0(root, git_state_root(git)) == 0);
        g_free(root);

        GString* text = g_string_new(NULL);
        g_string_append_printf(text, "⎇ %s", branch);
        if (in_scanned_repo && git_state_has_changes(git)) {
            g_string_append(text, " *");
        }
        if (in_scanned_repo && git_state_has_upstream(git)) {
            if (git_state_ahead(git) > 0) {
                g_string_append_printf(text, " ↑%u", git_state_ahead(git));
            }
            if (git_state_behind(git) > 0) {
                g_string_append_printf(text, " ↓%u", git_state_behind(git));
            }
        }
        gtk_label_set_text(GTK_LABEL(b->branch), text->str);
        g_string_free(text, TRUE);

        GString* tip = g_string_new(NULL);
        g_string_append_printf(tip, _("Git Branch: %s"), branch);
        if (in_scanned_repo && git_state_has_changes(git)) {
            g_string_append(tip, _(" (uncommitted modifications)"));
        }
        if (in_scanned_repo && git_state_has_upstream(git)) {
            if (git_state_ahead(git) > 0 && git_state_behind(git) > 0) {
                gchar* ahead = g_strdup_printf(ngettext("%u commit ahead", "%u commits ahead",
                                                        git_state_ahead(git)), git_state_ahead(git));
                gchar* behind = g_strdup_printf(ngettext("%u commit behind upstream",
                                                         "%u commits behind upstream",
                                                         git_state_behind(git)), git_state_behind(git));
                /* TRANSLATORS: "2 commits ahead, 1 commit behind upstream" */
                g_string_append_c(tip, '\n');
                g_string_append_printf(tip, _("%s, %s"), ahead, behind);
                g_free(ahead);
                g_free(behind);
            } else if (git_state_ahead(git) > 0) {
                g_string_append_c(tip, '\n');
                g_string_append_printf(tip, ngettext("%u commit ahead of upstream",
                                                     "%u commits ahead of upstream", git_state_ahead(git)),
                                       git_state_ahead(git));
            } else if (git_state_behind(git) > 0) {
                g_string_append_c(tip, '\n');
                g_string_append_printf(tip, ngettext("%u commit behind upstream",
                                                     "%u commits behind upstream", git_state_behind(git)),
                                       git_state_behind(git));
            } else {
                g_string_append_c(tip, '\n');
                g_string_append(tip, _("Up to date with upstream"));
            }
        }
        g_string_append_c(tip, '\n');
        g_string_append(tip, _("Click to view branches"));
        gtk_widget_set_tooltip_text(b->branch, tip->str);
        g_string_free(tip, TRUE);
    }
    gtk_widget_set_visible(b->branch, branch != NULL);
    g_free(branch);

    if (b->sort != NULL) {
        static const gchar* sort_labels[SORT_COUNT] = {N_("⇅ Name"), N_("⇅ Date"), N_("⇅ Size"), N_("⇅ Ext")};
        static const gchar* sort_tips[SORT_COUNT] = {
            N_("Sorted by Name"), N_("Sorted by Date (Newest First)"), N_("Sorted by Size (Largest First)"),
            N_("Sorted by Extension")
        };
        gint mode = CLAMP(app->sort_mode, 0, SORT_COUNT - 1);
        gtk_label_set_text(GTK_LABEL(b->sort), _(sort_labels[mode]));
        gchar* tip = g_strdup_printf(_("%s — Click to Change (o)"), _(sort_tips[mode]));
        gtk_widget_set_tooltip_text(b->sort, tip);
        g_free(tip);
        gtk_widget_set_visible(b->sort, files_view);
    }

    gchar* name = NULL;
    gchar* type = NULL;
    gchar* full = NULL;
    ExplorerRow* row = (app->tree != NULL) ? explorer_tree_get_selected(app->tree) : NULL;
    if (row != NULL) {
        name = g_strdup(row->name);
        type = g_strdup(row->type);
        full = g_strdup(row->path);
    }
    /* A file shown by the save of its editor tab, not selected in the
     * explorer: the bar is the file's */
    const gchar* shown = preview_state_path(app);
    if (shown != NULL && g_strcmp0(shown, full) != 0) {
        for (GList* l = app->editors; l != NULL; l = l->next) {
            EditorTab* t = (EditorTab*)l->data;
            if (t == NULL || g_strcmp0(t->path, shown) != 0) continue;
            g_free(name);
            g_free(type);
            g_free(full);
            name = g_strdup(preview_state_name(app) != NULL ? preview_state_name(app) : t->name);
            type = g_strdup("file");
            full = g_strdup(shown);
            break;
        }
    }

    gboolean has_sel = (name != NULL && type != NULL && g_strcmp0(type, "-") != 0);
    gboolean has_size = FALSE;
    gboolean has_mtime = FALSE;
    gboolean has_encoding = FALSE;
    if (has_sel) {
        gtk_label_set_text(GTK_LABEL(b->selection), name);
        gchar* tip = remote_path_display(app, full); /* machine:path, not the mount */
        gtk_widget_set_tooltip_text(b->selection, tip);
        g_free(tip);

        /* The previewed file's kind comes from its content; others from their name */
        gboolean previewed = (full != NULL && g_strcmp0(full, preview_state_path(app)) == 0);
        FileKind kind = previewed ? preview_state_kind(app) : file_kind_from_name(name);
        gchar* type_label = status_type_label(name, type, kind,
                                              previewed ? preview_state_content_type(app) : NULL);
        gtk_label_set_text(GTK_LABEL(b->type), type_label);
        g_free(type_label);
        /* Encoding of a previewed text file, as detected */
        has_encoding = (previewed && preview_state_encoding(app) != NULL);
        if (has_encoding) {
            gtk_label_set_text(GTK_LABEL(b->encoding), preview_state_encoding(app));
        }

        /* Virtual entries have no date or size of their own; folders have a date only */
        gboolean is_dir = (g_strcmp0(type, "dir") == 0);
        gboolean on_disk = (g_strcmp0(type, "bookmark") != 0 && g_strcmp0(type, "bm_folder") != 0 &&
                            g_strcmp0(type, "notebook") != 0 && g_strcmp0(type, "trash") != 0 &&
                            g_strcmp0(type, "remote_folder") != 0);
        gint64 fsize = 0;
        gint64 mtime = 0;
        gboolean known = FALSE;
        if (on_disk && full != NULL && vfs_is_remote(full)) {
            VfsEntry e = { 0 }; /* as last listed: never a wait for the network */
            known = vfs_peek(full, &e);
            fsize = e.size;
            mtime = e.mtime;
        } else if (on_disk && full != NULL) {
            GStatBuf st;
            known = g_stat(full, &st) == 0;
            fsize = known ? (gint64)st.st_size : 0;
            mtime = known ? (gint64)st.st_mtime : 0;
        }
        if (known) {
            if (!is_dir) {
                gchar* size_str = g_format_size((guint64)fsize);
                gtk_label_set_text(GTK_LABEL(b->size), size_str);
                g_free(size_str);
                has_size = TRUE;
            }
            GDateTime* dt = g_date_time_new_from_unix_local(mtime);
            if (mtime > 0 && dt != NULL) {
                gchar* age = dir_summary_format_age(mtime, g_get_real_time() / G_USEC_PER_SEC);
                gtk_label_set_text(GTK_LABEL(b->mtime), age);
                g_free(age);
                gchar* date = g_date_time_format(dt, "%Y-%m-%d %H:%M:%S");
                gchar* tip = g_strdup_printf(_("Modified %s"), date);
                gtk_widget_set_tooltip_text(b->mtime, tip);
                g_free(tip);
                g_free(date);
                has_mtime = TRUE;
            }
            g_clear_pointer(&dt, g_date_time_unref);
        }
    }
    gtk_widget_set_visible(b->selection, has_sel);
    gtk_widget_set_visible(b->type, has_sel);
    gtk_widget_set_visible(b->size, has_size);
    gtk_widget_set_visible(b->mtime, has_mtime);
    gtk_widget_set_visible(b->encoding, has_encoding);
    status_bar_show_location(app);
    /* Only under the preview page: editor, Git and Help tabs have their own bars */
    if (b->preview_bar != NULL && app->notebook != NULL) {
        gtk_widget_set_visible(b->preview_bar,
                               gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)) == 0);
    }

    update_notice(app);

    g_free(name);
    g_free(type);
    g_free(full);
}

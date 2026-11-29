/* Formatting and code actions (see code_actions.h) */
#include "code/code_actions.h"
#include "code/code_edits.h"
#include "code/code_intel.h"
#include "code/lsp_actions.h"
#include "core/i18n.h"
#include "theme/theme.h"

#define ACTIONS_MAX 9 /* listed: 1-9 apply them */

typedef struct {
    AppData* app;
    EditorTab* tab;
    CodeNavMessageFunc message;
    gboolean range;
} Job;

static gboolean tab_alive(AppData* app, EditorTab* tab) {
    return app != NULL && tab != NULL && g_list_find(app->editors, tab) != NULL;
}

static void say(Job* j, const gchar* text) {
    if (j->message != NULL && tab_alive(j->app, j->tab)) j->message(j->tab, text);
}

static Job* job_new(AppData* app, EditorTab* tab, CodeNavMessageFunc message) {
    Job* j = g_new0(Job, 1);
    j->app = app;
    j->tab = tab;
    j->message = message;
    return j;
}

gboolean code_actions_indent_spaces(GtkTextBuffer* buffer, gint* size) {
    gboolean spaces = TRUE;
    gint lines = buffer != NULL ? MIN(gtk_text_buffer_get_line_count(buffer), 400) : 0;
    for (gint l = 0; l < lines; l++) {
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_line(buffer, &it, l);
        if (gtk_text_iter_get_char(&it) == '\t') {
            spaces = FALSE;
            break;
        }
    }
    if (size != NULL) *size = spaces ? 4 : 8;
    return spaces;
}

/* --- Formatting --- */

static void on_formatted(AppData* app, EditorTab* tab, gboolean answered, const GPtrArray* edits, gboolean utf8,
                         gpointer data) {
    (void)app;
    Job* j = data;
    if (!answered) {
        say(j, _("The language server could not format the file"));
    } else if (edits == NULL || edits->len == 0) {
        say(j, j->range ? _("The selection is formatted already") : _("The file is formatted already"));
    } else {
        /* The cursor stays on its line and column as far as they still exist */
        GtkTextIter cur;
        gtk_text_buffer_get_iter_at_mark(tab->buffer, &cur, gtk_text_buffer_get_insert(tab->buffer));
        gint line = gtk_text_iter_get_line(&cur);
        gint offset = gtk_text_iter_get_line_offset(&cur);
        guint n = code_edits_apply_buffer(tab->buffer, edits, utf8);
        gint lines = gtk_text_buffer_get_line_count(tab->buffer);
        gtk_text_buffer_get_iter_at_line(tab->buffer, &cur, MIN(line, lines - 1));
        gint chars = gtk_text_iter_get_chars_in_line(&cur);
        if (!gtk_text_iter_ends_line(&cur)) chars--; /* not past the newline */
        gtk_text_iter_set_line_offset(&cur, CLAMP(offset, 0, MAX(chars, 0)));
        gtk_text_buffer_place_cursor(tab->buffer, &cur);
        if (tab->view != NULL) {
            gtk_text_view_scroll_mark_onscreen(GTK_TEXT_VIEW(tab->view), gtk_text_buffer_get_insert(tab->buffer));
        }
        gchar* text = g_strdup_printf(ngettext("Formatted: %u change", "Formatted: %u changes", n), n);
        say(j, text);
        g_free(text);
    }
    g_free(j);
}

void code_actions_format(AppData* app, EditorTab* tab, gboolean whole, CodeNavMessageFunc message) {
    if (app == NULL || tab == NULL || tab->buffer == NULL) return;
    GtkTextIter s, e;
    gboolean selection = !whole && gtk_text_buffer_get_selection_bounds(tab->buffer, &s, &e);
    gboolean range = selection && code_intel_supports(app, tab, CODE_INTEL_FORMAT_RANGE);
    if (!range && !code_intel_supports(app, tab, CODE_INTEL_FORMAT)) {
        if (message != NULL) {
            message(tab, selection && code_intel_supports(app, tab, CODE_INTEL_FORMAT)
                             ? _("The language server formats whole files only")
                             : _("Formatting requires a running language server that formats this file"));
        }
        return;
    }
    gint size = 4;
    gboolean spaces = code_actions_indent_spaces(tab->buffer, &size);
    Job* j = job_new(app, tab, message);
    j->range = range;
    gboolean sent = range ? code_intel_format(app, tab, gtk_text_iter_get_line(&s), gtk_text_iter_get_line_index(&s),
                                              gtk_text_iter_get_line(&e), gtk_text_iter_get_line_index(&e), size,
                                              spaces, on_formatted, j)
                          : code_intel_format(app, tab, -1, 0, 0, 0, size, spaces, on_formatted, j);
    if (!sent) {
        g_free(j);
        if (message != NULL) message(tab, _("Formatting requires a running language server that formats this file"));
    }
}

/* --- Code actions --- */

/* The popover of the actions of a tab */
typedef struct {
    Job job;
    gboolean utf8;
    GPtrArray* actions;   /* LspCodeAction*, listed */
    GtkWidget* popover;
} Menu;

static void menu_free(gpointer data) {
    Menu* m = data;
    if (m->actions != NULL) g_ptr_array_unref(m->actions);
    g_free(m);
}

static void on_applied(AppData* app, guint edits, guint files, guint failed, gpointer data) {
    (void)app;
    (void)edits;
    (void)files;
    Job* j = data;
    if (failed > 0) {
        gchar* text = g_strdup_printf(ngettext("%u file could not be changed", "%u files could not be changed",
                                               failed),
                                      failed);
        say(j, text);
        g_free(text);
    }
    g_free(j);
}

/* The edit, then the command of action */
static void apply_action(Job* from, const LspCodeAction* action, gboolean utf8) {
    if (!tab_alive(from->app, from->tab)) return;
    gchar* text = g_strdup_printf(_("Applied: %s"), action->title);
    say(from, text);
    g_free(text);
    if (action->edit != NULL) {
        code_edits_apply(from->app, action->edit, utf8, on_applied, job_new(from->app, from->tab, from->message));
    }
    if (action->command != NULL && !code_intel_execute_command(from->app, from->tab, action->command,
                                                               action->arguments)) {
        say(from, _("The language server does not run the commands of its actions"));
    }
}

static void on_resolved(AppData* app, EditorTab* tab, const LspCodeAction* action, gboolean utf8, gpointer data) {
    (void)app;
    (void)tab;
    Job* j = data;
    if (action == NULL || (action->edit == NULL && action->command == NULL)) {
        say(j, _("The language server gave no change for this action"));
    } else {
        apply_action(j, action, utf8);
    }
    g_free(j);
}

static void choose(Menu* m, guint index) {
    if (index >= m->actions->len) return;
    LspCodeAction* a = g_ptr_array_index(m->actions, index);
    Job* j = &m->job;
    if (a->disabled != NULL) {
        gchar* text = a->disabled[0] != '\0' ? g_strdup_printf(_("Not available: %s"), a->disabled)
                                             : g_strdup(_("This action is not available here"));
        say(j, text);
        g_free(text);
    } else if (a->edit == NULL && a->command == NULL) {
        Job* r = job_new(j->app, j->tab, j->message);
        if (!code_intel_resolve_action(j->app, j->tab, a, on_resolved, r)) {
            g_free(r);
            say(j, _("The language server gave no change for this action"));
        }
    } else {
        apply_action(j, a, m->utf8);
    }
    gtk_popover_popdown(GTK_POPOVER(m->popover));
}

static void on_item_clicked(GtkButton* button, gpointer data) {
    choose(data, (guint)GPOINTER_TO_INT(g_object_get_data(G_OBJECT(button), "index")));
}

/* 1-9 apply the action of that number */
static gboolean on_menu_key(GtkEventControllerKey* ctrl, guint keyval, guint keycode, GdkModifierType state,
                            gpointer data) {
    (void)ctrl;
    (void)keycode;
    if ((state & (GDK_CONTROL_MASK | GDK_ALT_MASK)) != 0) return FALSE;
    guint n = keyval >= GDK_KEY_1 && keyval <= GDK_KEY_9       ? keyval - GDK_KEY_1
            : keyval >= GDK_KEY_KP_1 && keyval <= GDK_KEY_KP_9 ? keyval - GDK_KEY_KP_1
                                                               : G_MAXUINT;
    if (n == G_MAXUINT) return FALSE;
    choose(data, n);
    return TRUE;
}

static gboolean unparent_idle(gpointer data) {
    gtk_widget_unparent(GTK_WIDGET(data));
    g_object_unref(data);
    return G_SOURCE_REMOVE;
}

static void on_menu_closed(GtkPopover* popover, gpointer data) {
    Menu* m = data;
    if (tab_alive(m->job.app, m->job.tab) && m->job.tab->view != NULL) gtk_widget_grab_focus(m->job.tab->view);
    g_idle_add(unparent_idle, g_object_ref(popover));
}

static void ensure_css(void) {
    static gboolean done = FALSE;
    if (done) return;
    done = TRUE;
    theme_add_css("popover.code-actions label.code-action-key { color: @fg_subtle; font-family: @font_code; }"
                  "popover.code-actions label.code-action-kind { color: @fg_subtle; }"
                  "popover.code-actions button.code-action-preferred label.code-action-title { font-weight: bold; }");
}

/* The rectangle of the cursor of tab in its container */
static gboolean cursor_rect(EditorTab* tab, GdkRectangle* out) {
    GtkTextView* view = GTK_TEXT_VIEW(tab->view);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
    GdkRectangle r;
    gtk_text_view_get_iter_location(view, &it, &r);
    gint wx = 0, wy = 0;
    gtk_text_view_buffer_to_window_coords(view, GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &wx, &wy);
    graphene_point_t in_view = GRAPHENE_POINT_INIT((float)wx, (float)wy), in_parent;
    if (!gtk_widget_compute_point(tab->view, tab->container, &in_view, &in_parent)) return FALSE;
    *out = (GdkRectangle){ (gint)in_parent.x, (gint)in_parent.y, MAX(r.width, 1), MAX(r.height, 1) };
    return TRUE;
}

static void show_menu(Menu* m) {
    EditorTab* tab = m->job.tab;
    ensure_css();
    GtkWidget* popover = gtk_popover_new();
    m->popover = popover;
    gtk_widget_add_css_class(popover, "code-actions");
    gtk_popover_set_has_arrow(GTK_POPOVER(popover), FALSE);
    gtk_popover_set_position(GTK_POPOVER(popover), GTK_POS_BOTTOM);
    gtk_widget_set_halign(popover, GTK_ALIGN_START);
    gtk_widget_set_parent(popover, tab->container); /* not the text view: it takes its own children only */
    g_object_set_data_full(G_OBJECT(popover), "code-actions-menu", m, menu_free);
    GdkRectangle at;
    if (cursor_rect(tab, &at)) gtk_popover_set_pointing_to(GTK_POPOVER(popover), &at);

    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    for (guint i = 0; i < m->actions->len && i < ACTIONS_MAX; i++) {
        const LspCodeAction* a = g_ptr_array_index(m->actions, i);
        GtkWidget* btn = gtk_button_new();
        gtk_button_set_has_frame(GTK_BUTTON(btn), FALSE);
        if (a->preferred) gtk_widget_add_css_class(btn, "code-action-preferred");
        GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 12);
        gchar* num = g_strdup_printf("%u", i + 1);
        GtkWidget* key = gtk_label_new(num);
        g_free(num);
        gtk_widget_add_css_class(key, "code-action-key");
        gtk_box_append(GTK_BOX(row), key);
        GtkWidget* title = gtk_label_new(a->title);
        gtk_label_set_xalign(GTK_LABEL(title), 0.0f);
        gtk_label_set_ellipsize(GTK_LABEL(title), PANGO_ELLIPSIZE_END);
        gtk_label_set_max_width_chars(GTK_LABEL(title), 70);
        gtk_widget_set_hexpand(title, TRUE);
        gtk_widget_add_css_class(title, "code-action-title");
        gtk_box_append(GTK_BOX(row), title);
        if (a->kind != NULL && a->kind[0] != '\0') {
            GtkWidget* kind = gtk_label_new(a->kind);
            gtk_widget_add_css_class(kind, "code-action-kind");
            gtk_box_append(GTK_BOX(row), kind);
        }
        gtk_button_set_child(GTK_BUTTON(btn), row);
        if (a->disabled != NULL) {
            gtk_widget_add_css_class(btn, "dim-label");
            if (a->disabled[0] != '\0') gtk_widget_set_tooltip_text(btn, a->disabled);
        }
        g_object_set_data(G_OBJECT(btn), "index", GINT_TO_POINTER(i));
        g_signal_connect(btn, "clicked", G_CALLBACK(on_item_clicked), m);
        gtk_box_append(GTK_BOX(box), btn);
    }
    gtk_popover_set_child(GTK_POPOVER(popover), box);
    GtkEventController* keys = gtk_event_controller_key_new();
    g_signal_connect(keys, "key-pressed", G_CALLBACK(on_menu_key), m);
    gtk_widget_add_controller(popover, keys);
    g_signal_connect(popover, "closed", G_CALLBACK(on_menu_closed), m);
    gtk_popover_popup(GTK_POPOVER(popover));
    GtkWidget* first = gtk_widget_get_first_child(box);
    if (first != NULL) gtk_widget_grab_focus(first);
}

static void on_actions(AppData* app, EditorTab* tab, GPtrArray* actions, gboolean utf8, gpointer data) {
    (void)app;
    (void)tab;
    Menu* m = data;
    if (actions == NULL || actions->len == 0) {
        say(&m->job, _("No code actions here"));
        menu_free(m);
        return;
    }
    m->utf8 = utf8;
    m->actions = g_ptr_array_ref(actions);
    show_menu(m);
}

void code_actions_show(AppData* app, EditorTab* tab, CodeNavMessageFunc message) {
    if (app == NULL || tab == NULL || tab->buffer == NULL || tab->view == NULL || tab->container == NULL) return;
    if (!code_intel_supports(app, tab, CODE_INTEL_CODE_ACTIONS)) {
        if (message != NULL) message(tab, _("Code actions require a running language server"));
        return;
    }
    GtkTextIter s, e;
    if (!gtk_text_buffer_get_selection_bounds(tab->buffer, &s, &e)) {
        gtk_text_buffer_get_iter_at_mark(tab->buffer, &s, gtk_text_buffer_get_insert(tab->buffer));
        e = s;
    }
    Menu* m = g_new0(Menu, 1);
    m->job.app = app;
    m->job.tab = tab;
    m->job.message = message;
    if (!code_intel_code_actions(app, tab, gtk_text_iter_get_line(&s), gtk_text_iter_get_line_index(&s),
                                 gtk_text_iter_get_line(&e), gtk_text_iter_get_line_index(&e), on_actions, m)) {
        menu_free(m);
        if (message != NULL) message(tab, _("Code actions require a running language server"));
    }
}

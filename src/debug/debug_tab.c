/* The Debug tab (see debug_tab.h) */
#include "debug/debug_tab.h"
#include "core/i18n.h"
#include "debug/debug_config_view.h"
#include "editor/editor.h"
#include "theme/icons.h"
#include "theme/text_style.h"
#include "theme/text_tags.h"
#include "theme/theme.h"
#include "widgets/focus_route.h"
#include "widgets/panels.h"

#define MAX_CONSOLE_CHARS (2 * 1024 * 1024)

static DebugTabActions actions;

void debug_tab_set_actions(const DebugTabActions* a) {
    if (a != NULL) actions = *a;
}

/* --- Variables --- */

struct _DebugVar {
    GObject parent_instance;
    gchar* name;
    gchar* value;
    gchar* type;
    gint64 reference;
    GListStore* children; /* read on the first unfold */
    gboolean unfold;      /* a scope unfolded when shown */
};

G_DEFINE_FINAL_TYPE(DebugVar, debug_var, G_TYPE_OBJECT)

static void debug_var_finalize(GObject* object) {
    DebugVar* v = DEBUG_VAR(object);
    g_free(v->name);
    g_free(v->value);
    g_free(v->type);
    g_clear_object(&v->children);
    G_OBJECT_CLASS(debug_var_parent_class)->finalize(object);
}

static void debug_var_class_init(DebugVarClass* klass) {
    G_OBJECT_CLASS(klass)->finalize = debug_var_finalize;
}

static void debug_var_init(DebugVar* self) {
    (void)self;
}

DebugVar* debug_var_new(const gchar* name, const gchar* value, const gchar* type, gint64 reference) {
    DebugVar* v = g_object_new(DEBUG_TYPE_VAR, NULL);
    v->name = g_utf8_make_valid(name != NULL ? name : "", -1);
    v->value = value != NULL ? g_utf8_make_valid(value, -1) : NULL;
    v->type = type != NULL && type[0] != '\0' ? g_utf8_make_valid(type, -1) : NULL;
    v->reference = reference;
    return v;
}

void debug_var_set_unfold(DebugVar* var, gboolean unfold) {
    if (var != NULL) var->unfold = unfold;
}

/* --- The page --- */

typedef struct DebugTab {
    AppData* app;
    GtkWidget* page;
    GtkWidget* label;      /* the notebook tab's (owned ref) */
    GtkWidget* status;
    GtkWidget* config;     /* the Configuration section */
    GtkWidget* buttons[DEBUG_ACT_STOP + 1];
    GtkStringList* frames;
    GtkSingleSelection* frame_sel;
    GtkWidget* frame_list;
    GtkTreeListModel* vars;
    GtkWidget* var_list;
    GtkTextBuffer* console;
    GtkWidget* console_view;
    GtkTextMark* console_end;
    GtkWidget* entry;
    gboolean selecting;    /* setting the frames: no select_frame */
} DebugTab;

/* The notebook holding page (the preview notebook, an editor notebook or a
 * terminal pane), or NULL when it is out of every notebook */
static GtkNotebook* page_notebook(GtkWidget* page) {
    GtkWidget* parent = page != NULL ? gtk_widget_get_parent(page) : NULL;
    GtkWidget* nb = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK) : NULL;
    return (nb != NULL && gtk_notebook_page_num(GTK_NOTEBOOK(nb), page) >= 0) ? GTK_NOTEBOOK(nb) : NULL;
}

#define TAB_KEY "lookin-debug-tab"

static DebugTab* page_tab(GtkWidget* page) {
    return page != NULL ? g_object_get_data(G_OBJECT(page), TAB_KEY) : NULL;
}

/* The Debug tab of the current workspace */
static DebugTab* tab_of(AppData* app) {
    return app != NULL ? page_tab(app->debug_page) : NULL;
}

/* The Debug tab the session writes to: the one of the workspace it was
 * started from, set aside with it while another workspace is shown */
static DebugTab* session_tab(AppData* app) {
    return app != NULL ? page_tab(app->debug_session_page) : NULL;
}

static void ensure_css(void) {
    static gboolean done = FALSE;
    if (done) return;
    done = TRUE;
    theme_add_css(".debug-tab .debug-header { padding: 4px 8px; background-color: @bg_bar; }"
                  ".debug-tab label.debug-pane-title { color: @fg_subtle; font-weight: bold; padding: 4px 8px; }"
                  ".debug-tab label.debug-var-value { font-family: @font_code; }"
                  ".debug-tab label.debug-var-type { color: @fg_subtle; }"
                  ".debug-tab label.debug-frame { font-family: @font_code; }"
                  ".debug-tab entry.debug-eval { font-family: @font_code; }");
}

static GtkWidget* scrolled(GtkWidget* child) {
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_AUTOMATIC, GTK_POLICY_AUTOMATIC);
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_widget_set_hexpand(scroll, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), child);
    return scroll;
}

static GtkWidget* titled(const gchar* title, GtkWidget* child) {
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* label = gtk_label_new(title);
    gtk_label_set_xalign(GTK_LABEL(label), 0.0f);
    gtk_widget_add_css_class(label, "debug-pane-title");
    gtk_box_append(GTK_BOX(box), label);
    gtk_box_append(GTK_BOX(box), child);
    return box;
}

static void on_button(GtkButton* button, gpointer data) {
    DebugTab* t = data;
    DebugAction a = (DebugAction)GPOINTER_TO_INT(g_object_get_data(G_OBJECT(button), "debug-action"));
    if (actions.act != NULL) actions.act(t->app, a);
}

static void on_frame_selected(GtkSingleSelection* sel, GParamSpec* pspec, gpointer data) {
    (void)pspec;
    DebugTab* t = data;
    guint pos = gtk_single_selection_get_selected(sel);
    if (t->selecting || pos == GTK_INVALID_LIST_POSITION || actions.select_frame == NULL) return;
    actions.select_frame(t->app, pos);
}

static void on_frame_setup(GtkSignalListItemFactory* f, GtkListItem* item, gpointer data) {
    (void)f;
    (void)data;
    GtkWidget* label = gtk_label_new(NULL);
    gtk_label_set_xalign(GTK_LABEL(label), 0.0f);
    gtk_label_set_ellipsize(GTK_LABEL(label), PANGO_ELLIPSIZE_MIDDLE);
    gtk_widget_add_css_class(label, "debug-frame");
    gtk_widget_set_margin_start(label, 8);
    gtk_list_item_set_child(item, label);
}

static void on_frame_bind(GtkSignalListItemFactory* f, GtkListItem* item, gpointer data) {
    (void)f;
    (void)data;
    GtkStringObject* s = gtk_list_item_get_item(item);
    gtk_label_set_text(GTK_LABEL(gtk_list_item_get_child(item)), gtk_string_object_get_string(s));
}

/* GtkTreeListModel: the children of a variable, read when first unfolded */
static GListModel* var_children(gpointer item, gpointer data) {
    DebugTab* t = data;
    DebugVar* v = item;
    if (v->reference <= 0) return NULL;
    if (v->children == NULL) {
        v->children = g_list_store_new(DEBUG_TYPE_VAR);
        if (actions.fetch != NULL) actions.fetch(t->app, v->reference, v->children);
    }
    return G_LIST_MODEL(g_object_ref(v->children));
}

static void on_var_setup(GtkSignalListItemFactory* f, GtkListItem* item, gpointer data) {
    (void)f;
    (void)data;
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 6);
    GtkWidget* name = gtk_label_new(NULL);
    gtk_label_set_xalign(GTK_LABEL(name), 0.0f);
    gtk_box_append(GTK_BOX(box), name);
    GtkWidget* value = gtk_label_new(NULL);
    gtk_label_set_xalign(GTK_LABEL(value), 0.0f);
    gtk_label_set_ellipsize(GTK_LABEL(value), PANGO_ELLIPSIZE_END);
    gtk_label_set_selectable(GTK_LABEL(value), TRUE);
    gtk_widget_set_hexpand(value, TRUE);
    gtk_widget_add_css_class(value, "debug-var-value");
    gtk_box_append(GTK_BOX(box), value);
    GtkWidget* type = gtk_label_new(NULL);
    gtk_widget_add_css_class(type, "debug-var-type");
    gtk_box_append(GTK_BOX(box), type);
    GtkWidget* expander = gtk_tree_expander_new();
    gtk_tree_expander_set_child(GTK_TREE_EXPANDER(expander), box);
    gtk_list_item_set_child(item, expander);
}

static void on_var_bind(GtkSignalListItemFactory* f, GtkListItem* item, gpointer data) {
    (void)f;
    (void)data;
    GtkTreeListRow* row = gtk_list_item_get_item(item);
    DebugVar* v = gtk_tree_list_row_get_item(row);
    GtkWidget* expander = gtk_list_item_get_child(item);
    gtk_tree_expander_set_list_row(GTK_TREE_EXPANDER(expander), row);
    GtkWidget* box = gtk_tree_expander_get_child(GTK_TREE_EXPANDER(expander));
    GtkWidget* name = gtk_widget_get_first_child(box);
    GtkWidget* value = gtk_widget_get_next_sibling(name);
    GtkWidget* type = gtk_widget_get_next_sibling(value);
    gchar* shown = v->value != NULL ? g_strconcat(v->name, " =", NULL) : g_strdup(v->name);
    gtk_label_set_text(GTK_LABEL(name), shown);
    g_free(shown);
    gtk_label_set_text(GTK_LABEL(value), v->value != NULL ? v->value : "");
    gtk_widget_set_tooltip_text(value, v->value);
    gtk_label_set_text(GTK_LABEL(type), v->type != NULL ? v->type : "");
    g_object_unref(v);
}

static void on_eval(GtkEntry* entry, gpointer data) {
    DebugTab* t = data;
    const gchar* text = gtk_editable_get_text(GTK_EDITABLE(entry));
    if (text[0] == '\0' || actions.evaluate == NULL) return;
    gchar* line = g_strdup_printf("> %s\n", text);
    debug_tab_append(t->app, line, DEBUG_OUT_INFO);
    g_free(line);
    actions.evaluate(t->app, text);
    gtk_editable_set_text(GTK_EDITABLE(entry), "");
}

static void on_close_clicked(GtkButton* button, gpointer data) {
    (void)button;
    debug_tab_close(((DebugTab*)data)->app);
}

static void on_label_middle_click(GtkGestureClick* g, gint n, gdouble x, gdouble y, gpointer data) {
    (void)g;
    (void)n;
    (void)x;
    (void)y;
    debug_tab_close(((DebugTab*)data)->app);
}

static void tab_free(gpointer data) {
    DebugTab* t = data;
    if (t->app != NULL && t->app->debug_page == t->page) t->app->debug_page = NULL;
    if (t->app != NULL && t->app->debug_session_page == t->page) t->app->debug_session_page = NULL;
    g_clear_object(&t->label);
    g_clear_object(&t->frame_sel);
    g_clear_object(&t->vars);
    g_free(t);
}

static void on_menu_close(GtkWidget* child, gpointer data) {
    (void)child;
    debug_tab_close(((DebugTab*)data)->app);
}

/* The tab menu, as for an editor tab: move, close */
static void on_label_right_click(GtkGestureClick* g, gint n, gdouble x, gdouble y, gpointer data) {
    (void)n;
    (void)x;
    (void)y;
    gtk_gesture_set_state(GTK_GESTURE(g), GTK_EVENT_SEQUENCE_CLAIMED);
    DebugTab* t = data;
    editor_page_show_context_menu(t->app, t->page, t->label, on_menu_close, t);
}

static void tab_set_state(DebugTab* t, DebugState state, const gchar* text);

static GtkWidget* action_button(DebugTab* t, GtkWidget* bar, DebugAction a, const gchar* icon, const gchar* tip) {
    GtkWidget* b = icon_button_new(icon, tip);
    g_object_set_data(G_OBJECT(b), "debug-action", GINT_TO_POINTER(a));
    g_signal_connect(b, "clicked", G_CALLBACK(on_button), t);
    gtk_box_append(GTK_BOX(bar), b);
    t->buttons[a] = b;
    return b;
}

static void ensure_tags(GtkTextBuffer* buf) {
    if (gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), "debug-error") != NULL) return;
    text_tag_create(buf, "debug-error", "foreground", "@error", NULL);
    text_tag_create(buf, "debug-info", "foreground", "@fg_subtle", NULL);
    text_tag_create(buf, "debug-result", "foreground", "@accent_text", NULL);
}

/* Put the page at the end of the preview notebook; it moves from there like
 * an editor tab */
static void insert_page(AppData* app, DebugTab* t) {
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    gtk_notebook_append_page(nb, t->page, t->label);
    gtk_notebook_set_tab_reorderable(nb, t->page, TRUE);
    gtk_notebook_set_tab_detachable(nb, t->page, TRUE);
    app->debug_page = t->page;
}

static DebugTab* ensure_tab(AppData* app) {
    DebugTab* t = tab_of(app);
    if (t != NULL || app == NULL || app->notebook == NULL) return t;
    if (app->debug_parked_page != NULL) {
        /* The session's tab closed: back as it was (console, call stack) */
        GtkWidget* page = g_steal_pointer(&app->debug_parked_page);
        t = page_tab(page);
        if (t != NULL) insert_page(app, t);
        g_object_unref(page);
        if (t != NULL) return t;
    }
    ensure_css();
    t = g_new0(DebugTab, 1);
    t->app = app;
    GtkWidget* page = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_add_css_class(page, "debug-tab");
    gtk_widget_set_hexpand(page, TRUE);
    gtk_widget_set_vexpand(page, TRUE);

    GtkWidget* bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 4);
    gtk_widget_add_css_class(bar, "debug-header");
    t->status = gtk_label_new(NULL);
    gtk_label_set_xalign(GTK_LABEL(t->status), 0.0f);
    gtk_label_set_ellipsize(GTK_LABEL(t->status), PANGO_ELLIPSIZE_END);
    gtk_widget_set_hexpand(t->status, TRUE);
    gtk_box_append(GTK_BOX(bar), t->status);
    action_button(t, bar, DEBUG_ACT_CONTINUE, "media-playback-start", _("Start or Continue (F5)"));
    action_button(t, bar, DEBUG_ACT_PAUSE, "media-playback-pause", _("Pause (F6)"));
    action_button(t, bar, DEBUG_ACT_STEP_OVER, "go-next", _("Step Over (F10)"));
    action_button(t, bar, DEBUG_ACT_STEP_INTO, "pan-down", _("Step Into (F11)"));
    action_button(t, bar, DEBUG_ACT_STEP_OUT, "pan-up", _("Step Out (Shift+F11)"));
    action_button(t, bar, DEBUG_ACT_RESTART, "view-refresh", _("Restart (Ctrl+Shift+F5)"));
    action_button(t, bar, DEBUG_ACT_STOP, "process-stop", _("Stop (Shift+F5)"));
    GtkWidget* close = icon_button_new("window-close", _("Close Debug"));
    g_signal_connect(close, "clicked", G_CALLBACK(on_close_clicked), t);
    gtk_box_append(GTK_BOX(bar), close);
    gtk_box_append(GTK_BOX(page), bar);
    t->config = debug_config_view_new(app);
    gtk_box_append(GTK_BOX(page), t->config);

    /* Left: call stack over variables; right: the console */
    t->frames = gtk_string_list_new(NULL);
    t->frame_sel = gtk_single_selection_new(G_LIST_MODEL(t->frames)); /* takes the list */
    gtk_single_selection_set_autoselect(t->frame_sel, FALSE);
    g_signal_connect(t->frame_sel, "notify::selected", G_CALLBACK(on_frame_selected), t);
    GtkListItemFactory* ff = gtk_signal_list_item_factory_new();
    g_signal_connect(ff, "setup", G_CALLBACK(on_frame_setup), NULL);
    g_signal_connect(ff, "bind", G_CALLBACK(on_frame_bind), NULL);
    t->frame_list = gtk_list_view_new(GTK_SELECTION_MODEL(g_object_ref(t->frame_sel)), ff);

    GListStore* root = g_list_store_new(DEBUG_TYPE_VAR);
    t->vars = gtk_tree_list_model_new(G_LIST_MODEL(root), FALSE, FALSE, var_children, t, NULL);
    GtkSingleSelection* vsel = gtk_single_selection_new(G_LIST_MODEL(g_object_ref(t->vars)));
    gtk_single_selection_set_autoselect(vsel, FALSE);
    gtk_single_selection_set_can_unselect(vsel, TRUE);
    GtkListItemFactory* vf = gtk_signal_list_item_factory_new();
    g_signal_connect(vf, "setup", G_CALLBACK(on_var_setup), NULL);
    g_signal_connect(vf, "bind", G_CALLBACK(on_var_bind), NULL);
    t->var_list = gtk_list_view_new(GTK_SELECTION_MODEL(g_object_ref(vsel)), vf);
    /* The global mode's keys (j / k, gt / gT, Ctrl+W w...) in both lists */
    focus_route_attach_list(app, t->frame_list, t->frame_sel);
    focus_route_attach_list(app, t->var_list, vsel);
    g_object_unref(vsel);

    GtkWidget* left = gtk_paned_new(GTK_ORIENTATION_VERTICAL);
    paned_use_thin_handle(left);
    gtk_paned_set_start_child(GTK_PANED(left), titled(_("Call Stack"), scrolled(t->frame_list)));
    gtk_paned_set_end_child(GTK_PANED(left), titled(_("Variables"), scrolled(t->var_list)));
    gtk_paned_set_shrink_start_child(GTK_PANED(left), FALSE);
    gtk_paned_set_shrink_end_child(GTK_PANED(left), FALSE);
    gtk_paned_set_position(GTK_PANED(left), 140);

    t->console_view = gtk_text_view_new();
    gtk_text_view_set_editable(GTK_TEXT_VIEW(t->console_view), FALSE);
    gtk_text_view_set_cursor_visible(GTK_TEXT_VIEW(t->console_view), FALSE);
    gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(t->console_view), GTK_WRAP_WORD_CHAR);
    set_view_text_padding(t->console_view);
    set_view_monospace(t->console_view, TRUE);
    t->console = gtk_text_view_get_buffer(GTK_TEXT_VIEW(t->console_view));
    ensure_tags(t->console);
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(t->console, &end);
    t->console_end = gtk_text_buffer_create_mark(t->console, NULL, &end, FALSE);
    t->entry = gtk_entry_new();
    gtk_widget_add_css_class(t->entry, "debug-eval");
    gtk_entry_set_placeholder_text(GTK_ENTRY(t->entry), _("Expression to evaluate (Enter)"));
    g_signal_connect(t->entry, "activate", G_CALLBACK(on_eval), t);
    GtkWidget* right = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(right), scrolled(t->console_view));
    gtk_box_append(GTK_BOX(right), t->entry);

    GtkWidget* paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    paned_use_thin_handle(paned);
    gtk_widget_set_vexpand(paned, TRUE);
    gtk_paned_set_start_child(GTK_PANED(paned), left);
    gtk_paned_set_end_child(GTK_PANED(paned), titled(_("Console"), right));
    gtk_paned_set_shrink_start_child(GTK_PANED(paned), FALSE);
    gtk_paned_set_shrink_end_child(GTK_PANED(paned), FALSE);
    gtk_paned_set_position(GTK_PANED(paned), 320);
    gtk_box_append(GTK_BOX(page), paned);

    t->page = page;
    g_object_set_data_full(G_OBJECT(page), TAB_KEY, t, tab_free);
    t->label = g_object_ref_sink(icon_label_new("media-playback-start", _("Debug")));
    GtkGesture* mclick = gtk_gesture_click_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(mclick), GDK_BUTTON_MIDDLE);
    g_signal_connect(mclick, "released", G_CALLBACK(on_label_middle_click), t);
    gtk_widget_add_controller(t->label, GTK_EVENT_CONTROLLER(mclick));
    GtkGesture* rclick = gtk_gesture_click_new();
    gtk_gesture_single_set_button(GTK_GESTURE_SINGLE(rclick), GDK_BUTTON_SECONDARY);
    g_signal_connect(rclick, "pressed", G_CALLBACK(on_label_right_click), t);
    gtk_widget_add_controller(t->label, GTK_EVENT_CONTROLLER(rclick));
    editor_page_set_movable(page); /* tab drops move it to an editor pane or a terminal pane */
    editor_page_set_layout_key(page, "debug");
    insert_page(app, t);
    tab_set_state(t, DEBUG_STATE_IDLE, NULL);
    return t;
}

void debug_tab_show(AppData* app, gboolean front) {
    DebugTab* t = ensure_tab(app);
    if (t == NULL) return;
    DebugTab* old = session_tab(app);
    if (old != t) {
        /* The session moves to this workspace's tab: the other one rests */
        if (old != NULL) tab_set_state(old, DEBUG_STATE_IDLE, NULL);
        app->debug_session_page = t->page;
        g_clear_object(&app->debug_parked_page); /* the old one, closed, goes */
    }
    debug_config_view_refresh(t->config);
    if (!front) return;
    GtkNotebook* nb = page_notebook(t->page);
    if (nb == NULL) return;
    gint n = gtk_notebook_page_num(nb, t->page);
    if (n < 0) return;
    gtk_notebook_set_current_page(nb, n);
    /* The keys of the global mode work there at once: the call stack once
     * it has frames, the console before */
    if (g_list_model_get_n_items(G_LIST_MODEL(t->frames)) > 0) {
        focus_route_focus_page(app, t->page);
    } else {
        gtk_widget_grab_focus(t->console_view);
    }
}

void debug_tab_set_state(AppData* app, DebugState state, const gchar* text) {
    DebugTab* t = session_tab(app);
    if (t != NULL) tab_set_state(t, state, text);
}

static void tab_set_state(DebugTab* t, DebugState state, const gchar* text) {
    const gchar* word = state == DEBUG_STATE_STARTING  ? _("Starting…")
                      : state == DEBUG_STATE_RUNNING   ? _("Running")
                      : state == DEBUG_STATE_STOPPED   ? _("Paused")
                                                       : _("Not debugging (F5 starts)");
    gchar* markup = text != NULL && text[0] != '\0' ? g_markup_printf_escaped("<b>%s</b>  %s", word, text)
                                                    : g_markup_printf_escaped("<b>%s</b>", word);
    gtk_label_set_markup(GTK_LABEL(t->status), markup);
    g_free(markup);
    gboolean on = state != DEBUG_STATE_IDLE;
    gboolean stopped = state == DEBUG_STATE_STOPPED;
    gtk_widget_set_sensitive(t->buttons[DEBUG_ACT_CONTINUE], !on || stopped);
    gtk_widget_set_sensitive(t->buttons[DEBUG_ACT_PAUSE], state == DEBUG_STATE_RUNNING);
    gtk_widget_set_sensitive(t->buttons[DEBUG_ACT_STEP_OVER], stopped);
    gtk_widget_set_sensitive(t->buttons[DEBUG_ACT_STEP_INTO], stopped);
    gtk_widget_set_sensitive(t->buttons[DEBUG_ACT_STEP_OUT], stopped);
    gtk_widget_set_sensitive(t->buttons[DEBUG_ACT_RESTART], on);
    gtk_widget_set_sensitive(t->buttons[DEBUG_ACT_STOP], on);
    gtk_widget_set_sensitive(t->entry, stopped);
}

void debug_tab_clear(AppData* app) {
    DebugTab* t = session_tab(app);
    if (t == NULL) return;
    gtk_text_buffer_set_text(t->console, "", 0);
    debug_tab_set_frames(app, NULL, 0);
    debug_tab_set_scopes(app, NULL);
}

void debug_tab_append(AppData* app, const gchar* text, DebugOutKind kind) {
    DebugTab* t = session_tab(app);
    if (t == NULL || text == NULL) return;
    gchar* valid = g_utf8_make_valid(text, -1);
    GtkTextIter end;
    if (gtk_text_buffer_get_char_count(t->console) > MAX_CONSOLE_CHARS) {
        GtkTextIter start, cut;
        gtk_text_buffer_get_start_iter(t->console, &start);
        gtk_text_buffer_get_iter_at_offset(t->console, &cut, MAX_CONSOLE_CHARS / 2);
        gtk_text_buffer_delete(t->console, &start, &cut);
    }
    gtk_text_buffer_get_end_iter(t->console, &end);
    const gchar* tag = kind == DEBUG_OUT_ERROR ? "debug-error"
                     : kind == DEBUG_OUT_INFO  ? "debug-info"
                     : kind == DEBUG_OUT_RESULT ? "debug-result"
                                                : NULL;
    if (tag != NULL) {
        gtk_text_buffer_insert_with_tags_by_name(t->console, &end, valid, -1, tag, NULL);
    } else {
        gtk_text_buffer_insert(t->console, &end, valid, -1);
    }
    g_free(valid);
    gtk_text_view_scroll_mark_onscreen(GTK_TEXT_VIEW(t->console_view), t->console_end);
}

void debug_tab_set_frames(AppData* app, const gchar* const* frames, guint selected) {
    DebugTab* t = session_tab(app);
    if (t == NULL) return;
    t->selecting = TRUE;
    gtk_string_list_splice(t->frames, 0, g_list_model_get_n_items(G_LIST_MODEL(t->frames)), frames);
    if (frames != NULL && frames[0] != NULL) gtk_single_selection_set_selected(t->frame_sel, selected);
    t->selecting = FALSE;
}

void debug_tab_set_scopes(AppData* app, GListStore* scopes) {
    DebugTab* t = session_tab(app);
    if (t == NULL) {
        if (scopes != NULL) g_object_unref(scopes);
        return;
    }
    GListModel* root = gtk_tree_list_model_get_model(t->vars);
    GListStore* store = G_LIST_STORE(root);
    g_list_store_remove_all(store);
    guint n = scopes != NULL ? g_list_model_get_n_items(G_LIST_MODEL(scopes)) : 0;
    for (guint i = 0; i < n; i++) {
        gpointer item = g_list_model_get_item(G_LIST_MODEL(scopes), i);
        g_list_store_append(store, item);
        g_object_unref(item);
    }
    if (scopes != NULL) g_object_unref(scopes);
    /* The scopes unfolded (their rows move down as the ones above unfold:
     * the last first) */
    for (guint i = n; i-- > 0;) {
        DebugVar* v = g_list_model_get_item(G_LIST_MODEL(store), i);
        GtkTreeListRow* row = gtk_tree_list_model_get_child_row(t->vars, i);
        if (row != NULL && v != NULL && v->unfold) gtk_tree_list_row_set_expanded(row, TRUE);
        if (row != NULL) g_object_unref(row);
        if (v != NULL) g_object_unref(v);
    }
}

gboolean debug_tab_has_focus(AppData* app) {
    DebugTab* t = tab_of(app);
    if (t == NULL || app->window == NULL) return FALSE;
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(app->window));
    return focus != NULL && (focus == t->page || gtk_widget_is_ancestor(focus, t->page));
}

void debug_tab_close(AppData* app) {
    DebugTab* t = tab_of(app);
    if (t == NULL) return;
    GtkNotebook* nb = page_notebook(t->page);
    if (nb == NULL) return;
    /* The session's tab is kept aside, still written to, until reopened */
    if (app->debug_session_page == t->page) {
        g_clear_object(&app->debug_parked_page);
        app->debug_parked_page = g_object_ref(t->page);
    }
    app->debug_page = NULL;
    if (GTK_WIDGET(nb) == app->notebook) {
        gtk_notebook_remove_page(nb, gtk_notebook_page_num(nb, t->page)); /* frees t unless kept aside */
    } else {
        editor_remove_page(app, t->page); /* an editor notebook left empty goes */
    }
}

gboolean debug_tab_close_shown(AppData* app) {
    DebugTab* t = tab_of(app);
    if (t == NULL) return FALSE;
    GtkNotebook* nb = page_notebook(t->page);
    if (nb == NULL) return FALSE;
    gint n = gtk_notebook_page_num(nb, t->page);
    if (n < 0 || gtk_notebook_get_current_page(nb) != n || !gtk_widget_get_mapped(t->page)) return FALSE;
    debug_tab_close(app);
    return TRUE;
}

void debug_tab_reopen_closed(AppData* app) {
    if (app != NULL && app->debug_parked_page != NULL && tab_of(app) == NULL) ensure_tab(app);
}

GtkWidget* debug_tab_open(AppData* app) {
    DebugTab* t = ensure_tab(app);
    return t != NULL ? t->page : NULL;
}

/* The page of the workspace left, an owned ref (or NULL): taken out of the
 * preview notebook with its tab; in the editor panel or a terminal pane, it
 * already left with them (editor_detach_tabs()) */
static GtkWidget* detach_page(AppData* app) {
    GtkWidget* page = app->debug_page;
    if (page_tab(page) == NULL || app->notebook == NULL) return NULL;
    GtkRoot* root = gtk_widget_get_root(page);
    GtkWidget* focus = root != NULL ? gtk_root_get_focus(root) : NULL;
    if (focus != NULL && gtk_widget_is_ancestor(focus, page)) gtk_root_set_focus(root, NULL);
    g_object_ref(page);
    app->debug_page = NULL;
    GtkNotebook* nb = page_notebook(page);
    if (nb != NULL && GTK_WIDGET(nb) == app->notebook) gtk_notebook_remove_page(nb, gtk_notebook_page_num(nb, page));
    return page;
}

void debug_tab_workspace_hidden(AppData* app, VirtualLayout* ws) {
    if (app == NULL || ws == NULL) return;
    GtkWidget* page = detach_page(app);
    if (page == NULL) return;
    if (ws->debug_page != NULL) g_object_unref(ws->debug_page);
    ws->debug_page = page;
}

void debug_tab_workspace_shown(AppData* app, VirtualLayout* ws) {
    if (app == NULL || ws == NULL || ws->debug_page == NULL) return;
    GtkWidget* page = ws->debug_page;
    ws->debug_page = NULL;
    DebugTab* t = page_tab(page);
    if (t != NULL && app->notebook != NULL && app->debug_page == NULL) {
        if (page_notebook(page) != NULL) {
            app->debug_page = page; /* back with the editor panel or the terminal panes */
        } else {
            insert_page(app, t);
        }
    }
    g_object_unref(page);
}

void debug_tab_workspace_removed(AppData* app, VirtualLayout* ws) {
    if (app == NULL || ws == NULL) return;
    if (app->current_ws >= 0 && app->current_ws < app->num_workspaces && ws == &app->workspaces[app->current_ws]) {
        GtkWidget* page = detach_page(app);
        if (page != NULL) {
            GtkNotebook* nb = page_notebook(page);
            if (nb != NULL) editor_remove_page(app, page); /* still in the editor panel shown */
            g_object_unref(page);
        }
    }
    g_clear_object(&ws->debug_page);
}

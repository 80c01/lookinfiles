/* Completion by the kernel in the code cells of a Jupyter notebook tab
 * (see ipynb_tab_private.h): Tab after a word, or Ctrl+Space, asks the
 * running kernel for the completions at the cursor (as JupyterLab does);
 * one match is put in at once, several show in a list under the word,
 * filtered as you type. The list is a popover on the tab's root that never
 * takes the focus: the source view keeps it, and the tab's key handler
 * gives the list its keys first (ipynb_complete_key()). */
#include "core/i18n.h"
#include "jupyter/ipynb_tab_private.h"
#include "theme/theme.h"

#include <string.h>

#define MAX_SHOWN 200 /* matches in the list (an empty word can give thousands) */

struct IpynbComplete {
    GtkWidget* popover;
    GtkWidget* list;
    GtkStringList* shown;    /* the matches in the list */
    GtkSingleSelection* selection;
    GtkWidget* view;         /* the source view asked from (weak), or NULL */
    guint serial;            /* the last request */
    guint waiting;           /* the request answered next, 0: none */
    gint request_cursor;     /* where the cursor was then (characters) */
    gint request_chars;      /* how long the code was then */
    gboolean visible;
    gboolean applying;       /* putting a match in: not a change to follow */
    gchar** matches;         /* the kernel's answer */
    GHashTable* kinds;       /* match -> its kind ("function"...) */
    gint start, end;         /* the code it replaces, when asked */
};

static void ensure_css(void) {
    static gboolean done = FALSE;
    if (done) return;
    done = TRUE;
    theme_add_css("popover.ipynb-complete > contents { padding: 2px; background-color: @bg_raised;"
                  " border: 1px solid @border_strong; }"
                  ".ipynb-complete-name { font-family: @font_code; font-size: @size_code; }"
                  ".ipynb-complete-kind { font-family: @font_code; font-size: @size_small; color: @accent_fg;"
                  " background-color: @bg_block; border-radius: 3px; padding: 0 4px; }");
}

static IpynbComplete* complete_of(IpynbTab* t) {
    if (t->complete == NULL) {
        t->complete = g_new0(IpynbComplete, 1);
        t->complete->kinds = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
    }
    return t->complete;
}

static GtkTextBuffer* view_buffer(IpynbComplete* c) {
    return c->view != NULL ? gtk_text_view_get_buffer(GTK_TEXT_VIEW(c->view)) : NULL;
}

static void set_view(IpynbComplete* c, GtkWidget* view) {
    if (c->view == view) return;
    if (c->view != NULL) g_object_remove_weak_pointer(G_OBJECT(c->view), (gpointer*)&c->view);
    c->view = view;
    if (view != NULL) g_object_add_weak_pointer(G_OBJECT(view), (gpointer*)&c->view);
}

void ipynb_complete_hide(IpynbTab* t) {
    IpynbComplete* c = t->complete;
    if (c == NULL) return;
    c->waiting = 0;
    if (c->visible && c->popover != NULL) gtk_popover_popdown(GTK_POPOVER(c->popover));
    c->visible = FALSE;
}

void ipynb_complete_release(IpynbTab* t) {
    IpynbComplete* c = t->complete;
    if (c == NULL) return;
    t->complete = NULL;
    set_view(c, NULL);
    if (c->popover != NULL) gtk_widget_unparent(c->popover);
    g_clear_object(&c->selection);
    g_strfreev(c->matches);
    g_hash_table_unref(c->kinds);
    g_free(c);
}

/* The short tag of a kind, as the editor's completion shows it */
static const gchar* kind_tag(const gchar* kind) {
    static const struct {
        const gchar* kind;
        const gchar* tag;
    } TAGS[] = { { "function", "fn" }, { "class", "cls" }, { "module", "mod" }, { "instance", "var" },
                 { "keyword", "kw" }, { "statement", "var" }, { "param", "par" }, { "property", "prop" },
                 { "path", "path" }, { "magic", "mag" } };
    for (gsize i = 0; kind != NULL && i < G_N_ELEMENTS(TAGS); i++) {
        if (strcmp(kind, TAGS[i].kind) == 0) return TAGS[i].tag;
    }
    return NULL;
}

/* Put the match in place of the word (and of what was typed since) */
static void apply_match(IpynbTab* t, const gchar* match) {
    IpynbComplete* c = t->complete;
    GtkTextBuffer* buffer = view_buffer(c);
    if (buffer == NULL || match == NULL) {
        ipynb_complete_hide(t);
        return;
    }
    GtkTextIter start, end, cursor;
    gint grown = gtk_text_buffer_get_char_count(buffer) - c->request_chars;
    gtk_text_buffer_get_iter_at_offset(buffer, &start, c->start);
    gtk_text_buffer_get_iter_at_offset(buffer, &end, MAX(c->end + grown, c->start));
    gtk_text_buffer_get_iter_at_mark(buffer, &cursor, gtk_text_buffer_get_insert(buffer));
    if (gtk_text_iter_compare(&cursor, &end) > 0) end = cursor;
    if (gtk_text_iter_compare(&end, &start) < 0) end = start;
    gchar* valid = g_utf8_make_valid(match, -1);
    c->applying = TRUE;
    gtk_text_buffer_begin_user_action(buffer);
    gtk_text_buffer_delete(buffer, &start, &end);
    gtk_text_buffer_insert(buffer, &start, valid, -1);
    gtk_text_buffer_end_user_action(buffer);
    c->applying = FALSE;
    g_free(valid);
    ipynb_complete_hide(t);
}

static void apply_selected(IpynbTab* t) {
    IpynbComplete* c = t->complete;
    guint pos = gtk_single_selection_get_selected(c->selection);
    const gchar* match = pos != GTK_INVALID_LIST_POSITION ? gtk_string_list_get_string(c->shown, pos) : NULL;
    apply_match(t, match);
}

static void on_row_activate(GtkListView* list, guint pos, gpointer data) {
    (void)list;
    IpynbTab* t = data;
    gtk_single_selection_set_selected(t->complete->selection, pos);
    apply_selected(t);
}

static void on_setup(GtkSignalListItemFactory* factory, GtkListItem* item, gpointer data) {
    (void)factory;
    (void)data;
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 6);
    gtk_widget_set_margin_start(box, 4);
    gtk_widget_set_margin_end(box, 6);
    GtkWidget* kind = gtk_label_new(NULL);
    gtk_widget_add_css_class(kind, "ipynb-complete-kind");
    gtk_label_set_width_chars(GTK_LABEL(kind), 4);
    gtk_box_append(GTK_BOX(box), kind);
    GtkWidget* name = gtk_label_new(NULL);
    gtk_widget_add_css_class(name, "ipynb-complete-name");
    gtk_label_set_xalign(GTK_LABEL(name), 0.0f);
    gtk_label_set_ellipsize(GTK_LABEL(name), PANGO_ELLIPSIZE_END);
    gtk_widget_set_hexpand(name, TRUE);
    gtk_box_append(GTK_BOX(box), name);
    gtk_list_item_set_child(item, box);
}

static void on_bind(GtkSignalListItemFactory* factory, GtkListItem* item, gpointer data) {
    (void)factory;
    IpynbTab* t = data;
    GtkWidget* box = gtk_list_item_get_child(item);
    GtkWidget* kind = gtk_widget_get_first_child(box);
    GtkWidget* name = gtk_widget_get_last_child(box);
    const gchar* match = gtk_string_object_get_string(GTK_STRING_OBJECT(gtk_list_item_get_item(item)));
    gtk_label_set_text(GTK_LABEL(name), match);
    const gchar* tag = t->complete != NULL ? kind_tag(g_hash_table_lookup(t->complete->kinds, match)) : NULL;
    gtk_label_set_text(GTK_LABEL(kind), tag != NULL ? tag : "");
    gtk_widget_set_visible(kind, tag != NULL);
}

static void ensure_popover(IpynbTab* t) {
    IpynbComplete* c = t->complete;
    if (c->popover != NULL) return;
    ensure_css();
    c->popover = gtk_popover_new();
    gtk_widget_add_css_class(c->popover, "ipynb-complete");
    gtk_popover_set_autohide(GTK_POPOVER(c->popover), FALSE);
    gtk_popover_set_has_arrow(GTK_POPOVER(c->popover), FALSE);
    gtk_popover_set_position(GTK_POPOVER(c->popover), GTK_POS_BOTTOM);
    gtk_widget_set_halign(c->popover, GTK_ALIGN_START); /* under the word, not centred on it */
    gtk_widget_set_can_focus(c->popover, FALSE);
    gtk_widget_set_parent(c->popover, t->root);
    c->shown = gtk_string_list_new(NULL);
    c->selection = gtk_single_selection_new(G_LIST_MODEL(c->shown)); /* takes it */
    GtkListItemFactory* factory = gtk_signal_list_item_factory_new();
    g_signal_connect(factory, "setup", G_CALLBACK(on_setup), NULL);
    g_signal_connect(factory, "bind", G_CALLBACK(on_bind), t);
    c->list = gtk_list_view_new(GTK_SELECTION_MODEL(g_object_ref(c->selection)), factory);
    gtk_list_view_set_single_click_activate(GTK_LIST_VIEW(c->list), TRUE);
    gtk_widget_set_can_focus(c->list, FALSE);
    g_signal_connect(c->list, "activate", G_CALLBACK(on_row_activate), t);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(scroll), GTK_POLICY_NEVER, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_propagate_natural_height(GTK_SCROLLED_WINDOW(scroll), TRUE);
    gtk_scrolled_window_set_max_content_height(GTK_SCROLLED_WINDOW(scroll), 240);
    gtk_widget_set_size_request(scroll, 320, -1);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), c->list);
    gtk_popover_set_child(GTK_POPOVER(c->popover), scroll);
}

/* Show the list under the start of the word */
static void place(IpynbTab* t) {
    IpynbComplete* c = t->complete;
    GtkTextBuffer* buffer = view_buffer(c);
    GtkTextIter at;
    gtk_text_buffer_get_iter_at_offset(buffer, &at, c->start);
    GdkRectangle r;
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(c->view), &at, &r);
    gint wx = 0, wy = 0;
    gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(c->view), GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &wx, &wy);
    graphene_point_t p;
    if (!gtk_widget_compute_point(c->view, t->root, &GRAPHENE_POINT_INIT((float)wx, (float)wy), &p)) {
        ipynb_complete_hide(t);
        return;
    }
    GdkRectangle rect = { (gint)p.x, (gint)p.y, MAX(r.width, 1), MAX(r.height, 1) };
    gtk_popover_set_pointing_to(GTK_POPOVER(c->popover), &rect);
    if (!c->visible) {
        c->visible = TRUE;
        gtk_popover_popup(GTK_POPOVER(c->popover));
    }
}

/* The list again for the word typed so far (from the start of the
 * replaced code to the cursor); hidden when the cursor left the word */
static void refilter(IpynbTab* t) {
    IpynbComplete* c = t->complete;
    GtkTextBuffer* buffer = view_buffer(c);
    if (buffer == NULL || c->matches == NULL) {
        ipynb_complete_hide(t);
        return;
    }
    GtkTextIter start, cursor;
    gtk_text_buffer_get_iter_at_mark(buffer, &cursor, gtk_text_buffer_get_insert(buffer));
    gtk_text_buffer_get_iter_at_offset(buffer, &start, c->start);
    if (gtk_text_iter_compare(&cursor, &start) < 0) {
        ipynb_complete_hide(t);
        return;
    }
    gchar* typed = gtk_text_iter_get_slice(&start, &cursor);
    for (const gchar* p = typed; *p != '\0'; p = g_utf8_next_char(p)) {
        if (g_unichar_isspace(g_utf8_get_char(p))) {
            g_free(typed);
            ipynb_complete_hide(t);
            return;
        }
    }
    /* Nothing typed since the request: every match (a kernel may complete
     * what does not start with the word, a dictionary key, a path) */
    gboolean all = gtk_text_iter_get_offset(&cursor) == c->request_cursor;
    gchar* low = g_utf8_casefold(typed, -1);
    gsize len = strlen(low);
    GPtrArray* kept = g_ptr_array_new();
    for (guint i = 0; c->matches[i] != NULL && kept->len < MAX_SHOWN; i++) {
        gchar* m = g_utf8_casefold(c->matches[i], -1);
        if (all || strncmp(m, low, len) == 0) g_ptr_array_add(kept, c->matches[i]);
        g_free(m);
    }
    g_free(low);
    g_free(typed);
    if (kept->len == 0) {
        g_ptr_array_unref(kept);
        ipynb_complete_hide(t);
        return;
    }
    ensure_popover(t);
    g_ptr_array_add(kept, NULL);
    gtk_string_list_splice(c->shown, 0, g_list_model_get_n_items(G_LIST_MODEL(c->shown)),
                           (const gchar* const*)kept->pdata);
    g_ptr_array_unref(kept);
    gtk_single_selection_set_selected(c->selection, 0);
    gtk_list_view_scroll_to(GTK_LIST_VIEW(c->list), 0, GTK_LIST_SCROLL_NONE, NULL);
    place(t);
}

void ipynb_complete_reply(IpynbTab* t, guint request, const gchar* const* matches, const gchar* const* kinds,
                          gint start, gint end) {
    IpynbComplete* c = t->complete;
    if (c == NULL || request == 0 || request != c->waiting) return;
    c->waiting = 0;
    GtkTextBuffer* buffer = view_buffer(c);
    if (buffer == NULL || !gtk_widget_has_focus(c->view)) return;
    if (matches[0] == NULL) {
        ipynb_tab_set_status(t, _("No completions"), FALSE);
        return;
    }
    g_strfreev(c->matches);
    c->matches = g_strdupv((gchar**)matches);
    g_hash_table_remove_all(c->kinds);
    for (guint i = 0; matches[i] != NULL; i++) {
        if (kinds[i] != NULL && kinds[i][0] != '\0') {
            g_hash_table_replace(c->kinds, g_strdup(matches[i]), g_strdup(kinds[i]));
        }
    }
    c->start = MIN(start, c->request_cursor);
    c->end = MAX(end, c->start);
    /* One match, and nothing typed since: put it in, as JupyterLab does */
    GtkTextIter cursor;
    gtk_text_buffer_get_iter_at_mark(buffer, &cursor, gtk_text_buffer_get_insert(buffer));
    if (matches[1] == NULL && gtk_text_iter_get_offset(&cursor) == c->request_cursor) {
        apply_match(t, matches[0]);
        return;
    }
    refilter(t);
}

/* The source view of a code cell with the focus, or NULL */
static GtkWidget* focused_code_view(IpynbTab* t) {
    GtkRoot* root = gtk_widget_get_root(t->root);
    GtkWidget* focus = root != NULL ? gtk_root_get_focus(root) : NULL;
    guint index;
    if (focus == NULL || !g_ptr_array_find(t->views, focus, &index)) return NULL;
    return ipynb_doc_cell_type(t->doc, index) == IPYNB_CELL_CODE ? focus : NULL;
}

static gboolean kernel_ready(IpynbTab* t) {
    if (t->kernel == NULL) return FALSE;
    IpynbKernelState state = ipynb_kernel_get_state(t->kernel);
    return state == IPYNB_KERNEL_IDLE || state == IPYNB_KERNEL_BUSY;
}

/* Tab completes after a word, not at the start of a line or after a space
 * (it indents there), nor with a selection */
static gboolean tab_completes(GtkTextBuffer* buffer) {
    if (gtk_text_buffer_get_has_selection(buffer)) return FALSE;
    GtkTextIter cursor;
    gtk_text_buffer_get_iter_at_mark(buffer, &cursor, gtk_text_buffer_get_insert(buffer));
    if (gtk_text_iter_starts_line(&cursor)) return FALSE;
    GtkTextIter before = cursor;
    gtk_text_iter_backward_char(&before);
    return !g_unichar_isspace(gtk_text_iter_get_char(&before));
}

static void request(IpynbTab* t, GtkWidget* view) {
    IpynbComplete* c = complete_of(t);
    ipynb_complete_hide(t);
    set_view(c, view);
    GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    GtkTextIter start, end, cursor;
    gtk_text_buffer_get_bounds(buffer, &start, &end);
    gtk_text_buffer_get_iter_at_mark(buffer, &cursor, gtk_text_buffer_get_insert(buffer));
    gchar* code = gtk_text_buffer_get_text(buffer, &start, &end, TRUE);
    c->request_cursor = gtk_text_iter_get_offset(&cursor);
    c->request_chars = gtk_text_buffer_get_char_count(buffer);
    c->waiting = ++c->serial;
    if (c->serial == 0) c->waiting = c->serial = 1;
    ipynb_kernel_complete(t->kernel, c->waiting, code, c->request_cursor);
    g_free(code);
}

gboolean ipynb_complete_key(IpynbTab* t, guint keyval, GdkModifierType mods) {
    IpynbComplete* c = t->complete;
    if (c != NULL && c->visible) {
        if (mods == 0) {
            guint n = g_list_model_get_n_items(G_LIST_MODEL(c->shown));
            guint pos = gtk_single_selection_get_selected(c->selection);
            gint step = 0;
            switch (keyval) {
            case GDK_KEY_Up: step = -1; break;
            case GDK_KEY_Down: step = 1; break;
            case GDK_KEY_Page_Up: step = -8; break;
            case GDK_KEY_Page_Down: step = 8; break;
            case GDK_KEY_Return:
            case GDK_KEY_KP_Enter:
            case GDK_KEY_Tab:
                apply_selected(t);
                return TRUE;
            case GDK_KEY_Escape:
                ipynb_complete_hide(t);
                return TRUE;
            case GDK_KEY_Left:
            case GDK_KEY_Right:
            case GDK_KEY_Home:
            case GDK_KEY_End:
                ipynb_complete_hide(t);
                return FALSE;
            default:
                return FALSE; /* typed: the change filters the list */
            }
            if (n > 0) {
                gint to = CLAMP((gint)(pos == GTK_INVALID_LIST_POSITION ? 0 : pos) + step, 0, (gint)n - 1);
                gtk_single_selection_set_selected(c->selection, (guint)to);
                gtk_list_view_scroll_to(GTK_LIST_VIEW(c->list), (guint)to, GTK_LIST_SCROLL_NONE, NULL);
            }
            return TRUE;
        }
        /* A capital typed filters; Shift+Enter (run) and the other
         * shortcuts hide the list and do what they do */
        gboolean enter = keyval == GDK_KEY_Return || keyval == GDK_KEY_KP_Enter || keyval == GDK_KEY_ISO_Left_Tab;
        if (mods == GDK_SHIFT_MASK && !enter) return FALSE;
        ipynb_complete_hide(t);
    }
    gboolean tab = keyval == GDK_KEY_Tab && mods == 0;
    gboolean space = keyval == GDK_KEY_space && mods == GDK_CONTROL_MASK;
    if (!tab && !space) return FALSE;
    GtkWidget* view = focused_code_view(t);
    if (view == NULL) return FALSE;
    if (tab && !tab_completes(gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)))) return FALSE;
    if (!kernel_ready(t)) {
        if (tab) return FALSE; /* indents, as without a kernel in JupyterLab */
        ipynb_tab_set_status(t, _("Completion asks the kernel: run a cell to start it"), FALSE);
        return TRUE;
    }
    request(t, view);
    return TRUE;
}

static void on_buffer_changed(GtkTextBuffer* buffer, gpointer data) {
    IpynbTab* t = data;
    IpynbComplete* c = t->complete;
    if (c == NULL || c->applying || buffer != view_buffer(c)) return;
    if (c->visible) {
        refilter(t);
    } else if (c->waiting != 0 && gtk_text_buffer_get_char_count(buffer) < c->request_chars) {
        c->waiting = 0; /* erased while waiting: the answer is for other code */
    }
}

static void on_cursor_moved(GtkTextBuffer* buffer, GParamSpec* pspec, gpointer data) {
    (void)pspec;
    IpynbTab* t = data;
    IpynbComplete* c = t->complete;
    if (c != NULL && c->visible && !c->applying && buffer == view_buffer(c)) refilter(t);
}

static void on_focus_leave(GtkEventControllerFocus* ctrl, gpointer data) {
    IpynbTab* t = data;
    IpynbComplete* c = t->complete;
    if (c != NULL && c->view == gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(ctrl))) ipynb_complete_hide(t);
}

void ipynb_complete_attach(IpynbTab* t, GtkWidget* view) {
    GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    g_signal_connect(buffer, "changed", G_CALLBACK(on_buffer_changed), t);
    g_signal_connect(buffer, "notify::cursor-position", G_CALLBACK(on_cursor_moved), t);
    GtkEventController* focus = gtk_event_controller_focus_new();
    g_signal_connect(focus, "leave", G_CALLBACK(on_focus_leave), t);
    gtk_widget_add_controller(view, focus);
}

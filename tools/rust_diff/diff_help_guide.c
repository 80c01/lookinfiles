/* Differential test of help_guide (tools/rust_difftest.sh
 * src/chrome/help_guide.c), on the frame of gtk_side.h.
 *
 * Each side: a window with an entry, the viewer box holding the preview
 * notebook (a preview page, the real Git tab or not, References and Search
 * pages or not at random places) and the cheat sheet (create_help_panel(),
 * Rust on both sides) beside it; the real user guide (its resources), the
 * real Markdown renderer, Diagnostics tab and browser (no web engine: run
 * it from a folder without the engine module beside it or in build/; a
 * web link goes to the default browser, of which the side has none: its
 * XDG data folders are empty); the global editor mode at random; workspaces.
 *
 * Random steps: help_guide_show() (NULL, the contents, a page of the
 * guide, a page that does not exist, search results; NULL app), keys on
 * the view's key controller (the navigation keys of the three modes:
 * arrows, j / k, C-n / C-p, Page Down / Up, Home / End, gg, G, C-v; the
 * search keys; n / N, F3 / Shift+F3; Tab / Shift+Tab, Enter; Shift+H /
 * Shift+L; ?; Escape; Ctrl+W, gt / gT, Ctrl+Tab; with modifiers), the
 * search field (words typed then Enter, Escape), the header buttons (Back,
 * Forward, Contents, Shortcuts, Close), a link of the page activated (a page
 * of the guide, an anchor, a lookinfiles: link, a web link, a source file),
 * help_guide_close_shown() (the tab current or not, the viewer hidden),
 * a middle click on the tab label, the workspaces hidden / shown / removed,
 * a page made current, the focus moved. Compared after each step: the
 * notebook's pages and current page, app->help_page and each workspace's,
 * help_guide_is_open(), the header (title, Back / Forward sensitivity,
 * search text), the page's text (length and a digest), the highlighted
 * ranges (all, current), the selection, the help-target mark and the line
 * at the top of the view (not pixels: see run()), the cheat
 * sheet shown, the focus, the notice, the events (CHROME_CHANGED,
 * LAYOUT_REBUILT, FOCUS_NEXT/PREV_PANEL, CLOSE_TAB, SHOW_WELCOME) and the
 * Diagnostics tab open.
 *
 * Build: no wraps; EXTRA_OBJS=$BUILD_DIR/guide_resources.o (the guide)
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/help_guide.h"
#include "chrome/diagnostics_tab.h"
#include "chrome/help.h"
#include "core/app_events.h"
#include "git/git_tab.h"
#include "markup/markdown_link.h"
#include "gtk_side.h"

void c_help_guide_show(AppData* app, const gchar* page);
gboolean c_help_guide_is_open(AppData* app);
gboolean c_help_guide_close_shown(AppData* app);
void c_help_guide_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_help_guide_workspace_shown(AppData* app, VirtualLayout* ws);
void c_help_guide_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* entry;
} World;

static guint events[APP_EVENT_COUNT];

#define COUNTER(name, ev)                                                                                             \
    static void name(AppData* app) {                                                                                   \
        (void)app;                                                                                                     \
        events[ev]++;                                                                                                  \
    }
COUNTER(on_chrome, APP_EVENT_CHROME_CHANGED)
COUNTER(on_rebuilt, APP_EVENT_LAYOUT_REBUILT)
COUNTER(on_next, APP_EVENT_FOCUS_NEXT_PANEL)
COUNTER(on_prev, APP_EVENT_FOCUS_PREV_PANEL)
COUNTER(on_close_tab, APP_EVENT_CLOSE_TAB)
COUNTER(on_welcome, APP_EVENT_SHOW_WELCOME)

static GtkWidget* find_type(GtkWidget* w, GType t) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, t);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* view_of(AppData* app) {
    return app->help_page != NULL ? find_type(app->help_page, GTK_TYPE_TEXT_VIEW) : NULL;
}

static GtkWidget* header(AppData* app) {
    return app->help_page != NULL ? gtk_widget_get_first_child(app->help_page) : NULL;
}

/* The nth child of the header bar: Back, Forward, Contents, title, search,
 * Shortcuts, Close */
static GtkWidget* header_child(AppData* app, gint n) {
    GtkWidget* c = header(app) != NULL ? gtk_widget_get_first_child(header(app)) : NULL;
    for (gint i = 0; i < n && c != NULL; i++) c = gtk_widget_get_next_sibling(c);
    return c;
}

static void tag_ranges(GString* s, GtkTextBuffer* buffer, const gchar* name) {
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buffer), name);
    g_string_append_printf(s, " %s:", name);
    if (tag == NULL) return;
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buffer, &it);
    gint n = 0;
    do {
        if (gtk_text_iter_starts_tag(&it, tag)) {
            GtkTextIter e = it;
            gtk_text_iter_forward_to_tag_toggle(&e, tag);
            if (n++ < 12) g_string_append_printf(s, " %d-%d", gtk_text_iter_get_offset(&it), gtk_text_iter_get_offset(&e));
        }
    } while (gtk_text_iter_forward_to_tag_toggle(&it, tag));
    g_string_append_printf(s, " (%d)", n);
}

static void page_name(GString* s, AppData* app, GtkWidget* p) {
    if (p == app->help_page) g_string_append(s, "HELP");
    else if (p == git_tab_page(app)) g_string_append(s, "GIT");
    else if (p == app->diagnostics_page) g_string_append(s, "DIAG");
    else if (g_object_get_data(G_OBJECT(p), "lookin-help-guide") != NULL) g_string_append(s, "help(other)");
    else g_string_append(s, gtk_widget_get_name(p));
}

static gchar* state_of(gpointer data) {
    World* w = data;
    AppData* app = w->app;
    GString* s = g_string_new(NULL);
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_string_append_printf(s, "pages %d current %d:", gtk_notebook_get_n_pages(nb), gtk_notebook_get_current_page(nb));
    for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
        g_string_append_c(s, ' ');
        page_name(s, app, gtk_notebook_get_nth_page(nb, i));
    }
    g_string_append_printf(s, "\nopen %d", CALL(help_guide_is_open)(app));
    for (gint i = 0; i < app->num_workspaces; i++) {
        g_string_append_printf(s, " ws%d %s", i, app->workspaces[i].help_page != NULL ? "kept" : "-");
    }
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w->win));
    GtkWidget* view = view_of(app);
    const gchar* fname = focus == NULL                                  ? "none"
                         : focus == view                                ? "view"
                         : focus == w->entry                            ? "entry"
                         : focus == app->help_window                    ? "cheat sheet"
                         : app->help_page != NULL && gtk_widget_is_ancestor(focus, app->help_page) ? G_OBJECT_TYPE_NAME(focus)
                                                                                                   : "elsewhere";
    guint serial = 0;
    const gchar* notice = app_notice_get(app, NULL, &serial);
    g_string_append_printf(s, " focus %s viewer %d sheet %d notice %s (%u) events", fname,
                           gtk_widget_get_visible(app->viewer_box),
                           app->help_window != NULL && gtk_widget_get_visible(app->help_window),
                           notice != NULL ? notice : "-", serial);
    for (gint e = 0; e < APP_EVENT_COUNT; e++) {
        if (events[e] != 0) g_string_append_printf(s, " %d:%u", e, events[e]);
    }
    g_string_append_printf(s, " prefix %d\n", app->nav_prefix);
    if (app->help_page != NULL) {
        GtkWidget* label = gtk_notebook_get_tab_label(nb, app->help_page);
        gchar* ldump = label != NULL ? widget_dump(label) : g_strdup("no label\n");
        g_string_append_printf(s, "label %s", ldump);
        g_free(ldump);
        gchar* hdump = widget_dump(header(app));
        g_string_append(s, hdump);
        g_free(hdump);
        GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
        GtkTextIter a, b;
        gtk_text_buffer_get_bounds(buffer, &a, &b);
        gchar* text = gtk_text_buffer_get_text(buffer, &a, &b, FALSE);
        gchar* digest = g_compute_checksum_for_string(G_CHECKSUM_SHA1, text, -1);
        g_string_append_printf(s, "text %ld %s [%.80s]\n", (glong)g_utf8_strlen(text, -1), digest, text);
        g_free(digest);
        g_free(text);
        tag_ranges(s, buffer, "help-search-match");
        tag_ranges(s, buffer, "help-search-current");
        gtk_text_buffer_get_selection_bounds(buffer, &a, &b);
        g_string_append_printf(s, "\nselection %d-%d links %u", gtk_text_iter_get_offset(&a),
                               gtk_text_iter_get_offset(&b), markdown_link_count(buffer));
        GtkAdjustment* adj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(view));
        GdkRectangle rect;
        gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(view), &rect);
        GtkTextIter top;
        gtk_text_view_get_iter_at_location(GTK_TEXT_VIEW(view), &top, 0, rect.y);
        /* The line at the top, not the pixels: a long page is laid out in
         * idle chunks and its tables are widgets sized later, so the
         * pixels of a line depend on how far the layout got */
        (void)adj;
        GtkTextMark* target = gtk_text_buffer_get_mark(buffer, "help-target");
        if (target != NULL) {
            GtkTextIter it;
            gtk_text_buffer_get_iter_at_mark(buffer, &it, target);
            g_string_append_printf(s, " target %d", gtk_text_iter_get_offset(&it));
        }
        if (gtk_widget_get_mapped(view)) g_string_append_printf(s, " top line %d\n", gtk_text_iter_get_line(&top));
        else g_string_append(s, " not shown\n");
    }
    return g_string_free(s, FALSE);
}

static void press(GtkWidget* view, guint key, GdkModifierType mods, GString* s) {
    GListModel* ctls = gtk_widget_observe_controllers(view);
    GtkEventController* c = NULL;
    for (guint k = 0; k < g_list_model_get_n_items(ctls) && c == NULL; k++) {
        GtkEventController* x = g_list_model_get_item(ctls, k);
        if (GTK_IS_EVENT_CONTROLLER_KEY(x) && gtk_event_controller_get_propagation_phase(x) == GTK_PHASE_CAPTURE) c = x;
        g_object_unref(x);
    }
    g_object_unref(ctls);
    if (c == NULL) return;
    gboolean handled = FALSE;
    g_object_ref(c);
    g_signal_emit_by_name(c, "key-pressed", key, 0, mods, &handled);
    g_object_unref(c);
    g_string_append_printf(s, " %s/%d:%d", gdk_keyval_name(key), mods, handled);
}

static void step(World* w, GString* s, gint what) {
    AppData* app = w->app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    static const gchar* const PAGES[] = {NULL, NULL, "user-guide/README.md", "user-guide/vim.md",
                                         "user-guide/editor.md", "user-guide/nothing.md", "search:vim keys",
                                         "search:", "search:zzzqqq", "user-guide/diagnostics.md", "README.md"};
    static const gchar* const QUERIES[] = {"vim", "  Tab  close ", "minimap", "zzzz", "ssh", "é", "", "git commit",
                                           "Ctrl+W"};
    static const struct {
        guint key;
        GdkModifierType mods;
    } KEYS[] = {
        {GDK_KEY_Down, 0}, {GDK_KEY_Up, 0}, {GDK_KEY_j, 0}, {GDK_KEY_k, 0}, {GDK_KEY_n, GDK_CONTROL_MASK},
        {GDK_KEY_p, GDK_CONTROL_MASK}, {GDK_KEY_Page_Down, 0}, {GDK_KEY_Page_Up, 0}, {GDK_KEY_Home, 0},
        {GDK_KEY_End, 0}, {GDK_KEY_g, 0}, {GDK_KEY_G, GDK_SHIFT_MASK}, {GDK_KEY_v, GDK_CONTROL_MASK},
        {GDK_KEY_f, GDK_CONTROL_MASK}, {GDK_KEY_slash, 0}, {GDK_KEY_s, GDK_CONTROL_MASK}, {GDK_KEY_n, 0},
        {GDK_KEY_N, GDK_SHIFT_MASK}, {GDK_KEY_F3, 0}, {GDK_KEY_F3, GDK_SHIFT_MASK}, {GDK_KEY_Tab, 0}, {GDK_KEY_Tab, 0},
        {GDK_KEY_ISO_Left_Tab, GDK_SHIFT_MASK}, {GDK_KEY_Return, 0}, {GDK_KEY_KP_Enter, 0},
        {GDK_KEY_H, GDK_SHIFT_MASK}, {GDK_KEY_L, GDK_SHIFT_MASK}, {GDK_KEY_question, GDK_SHIFT_MASK},
        {GDK_KEY_Escape, 0}, {GDK_KEY_w, GDK_CONTROL_MASK}, {GDK_KEY_t, 0}, {GDK_KEY_T, GDK_SHIFT_MASK},
        {GDK_KEY_Tab, GDK_CONTROL_MASK}, {GDK_KEY_x, GDK_CONTROL_MASK}, {GDK_KEY_o, 0}, {GDK_KEY_Return, GDK_ALT_MASK},
        {GDK_KEY_a, 0}, {GDK_KEY_l, GDK_CONTROL_MASK},
        /* more often: paging, links and the history (Tab, then another
         * page, then Tab; scrolled, then away and back) */
        {GDK_KEY_Page_Down, 0}, {GDK_KEY_Page_Down, 0}, {GDK_KEY_Page_Up, 0}, {GDK_KEY_Tab, 0},
        {GDK_KEY_Tab, 0}, {GDK_KEY_Return, 0}, {GDK_KEY_H, GDK_SHIFT_MASK}, {GDK_KEY_H, GDK_SHIFT_MASK},
        {GDK_KEY_L, GDK_SHIFT_MASK}};
    switch (what) {
    case 0: case 1: case 2: {
        const gchar* page = GTK_SIDE_SOME(PAGES);
        gboolean null_app = gtk_side_pick(25) == 0;
        g_string_append_printf(s, "show %s%s", page != NULL ? page : "(null)", null_app ? " null app" : "");
        CALL(help_guide_show)(null_app ? NULL : app, page);
        break;
    }
    case 3: case 4: case 5: case 6: case 7: {
        GtkWidget* view = view_of(app);
        if (view == NULL) {
            g_string_append(s, "no view for keys");
            break;
        }
        gint presses = 1 + gtk_side_pick(4);
        g_string_append(s, "keys");
        for (gint i = 0; i < presses && view_of(app) == view; i++) {
            gint k = gtk_side_pick(G_N_ELEMENTS(KEYS));
            press(view, KEYS[k].key, KEYS[k].mods, s);
        }
        break;
    }
    case 8: case 9: {
        GtkWidget* e = header_child(app, 4);
        if (e == NULL) {
            g_string_append(s, "no search field");
            break;
        }
        const gchar* q = GTK_SIDE_SOME(QUERIES);
        gtk_widget_grab_focus(e);
        gtk_editable_set_text(GTK_EDITABLE(e), q);
        if (gtk_side_pick(5) == 0) {
            g_signal_emit_by_name(e, "stop-search");
            g_string_append_printf(s, "typed '%s', Escape", q);
        } else {
            g_signal_emit_by_name(e, "activate");
            g_string_append_printf(s, "search '%s'", q);
        }
        break;
    }
    case 10: case 11: {
        static const gint BUTTONS[] = {0, 0, 1, 2, 5, 6};
        gint k = BUTTONS[gtk_side_pick(G_N_ELEMENTS(BUTTONS))];
        GtkWidget* b = header_child(app, k);
        if (b == NULL) {
            g_string_append(s, "no header button");
            break;
        }
        g_string_append_printf(s, "button %d (sensitive %d)", k, gtk_widget_get_sensitive(b));
        if (gtk_widget_get_sensitive(b)) g_signal_emit_by_name(b, "clicked");
        break;
    }
    case 12: case 13: {
        GtkWidget* view = view_of(app);
        GtkTextBuffer* buffer = view != NULL ? gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)) : NULL;
        guint n = buffer != NULL ? markdown_link_count(buffer) : 0;
        if (n == 0) {
            g_string_append(s, "no link");
            break;
        }
        guint k = (guint)gtk_side_pick((gint)n);
        gchar* url = g_strdup(markdown_link_get(buffer, k, NULL, NULL));
        g_string_append_printf(s, "link %u of %u: %s", k, n, url);
        markdown_link_activate(GTK_TEXT_VIEW(view), url);
        g_free(url);
        break;
    }
    case 14: {
        gint k = gtk_side_pick(5);
        if (k == 0) gtk_notebook_set_current_page(nb, 0);
        else if (k == 1) gtk_widget_set_visible(app->viewer_box, FALSE);
        else if (k == 2) gtk_widget_grab_focus(w->entry);
        gtk_side_settle(w->win);
        gboolean closed = CALL(help_guide_close_shown)(gtk_side_pick(20) == 0 ? NULL : app);
        g_string_append_printf(s, "close shown (%d): %d", k, closed);
        break;
    }
    case 15: {
        GtkWidget* label = app->help_page != NULL ? gtk_notebook_get_tab_label(nb, app->help_page) : NULL;
        if (label == NULL) {
            g_string_append(s, "no label");
            break;
        }
        GListModel* ctls = gtk_widget_observe_controllers(label);
        for (guint k = 0; k < g_list_model_get_n_items(ctls); k++) {
            GtkEventController* c = g_list_model_get_item(ctls, k);
            if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
            g_object_unref(c);
        }
        g_object_unref(ctls);
        g_string_append(s, "label middle click");
        break;
    }
    case 16: case 17: {
        gint k = gtk_side_pick(app->num_workspaces);
        VirtualLayout* ws = gtk_side_pick(20) == 0 ? NULL : &app->workspaces[k];
        gint op = gtk_side_pick(3);
        if (op == 0) {
            g_string_append_printf(s, "ws %d hidden", k);
            CALL(help_guide_workspace_hidden)(app, ws);
        } else if (op == 1) {
            g_string_append_printf(s, "ws %d shown", k);
            CALL(help_guide_workspace_shown)(app, ws);
        } else {
            g_string_append_printf(s, "ws %d removed", k);
            CALL(help_guide_workspace_removed)(app, ws);
        }
        if (gtk_side_pick(3) == 0) {
            app->current_ws = gtk_side_pick(app->num_workspaces);
            g_string_append_printf(s, ", current %d", app->current_ws);
        }
        break;
    }
    case 18: {
        gint k = gtk_side_pick(gtk_notebook_get_n_pages(nb));
        gtk_notebook_set_current_page(nb, k);
        if (gtk_side_pick(4) == 0) gtk_widget_set_visible(app->viewer_box, !gtk_widget_get_visible(app->viewer_box));
        g_string_append_printf(s, "page %d viewer %d", k, gtk_widget_get_visible(app->viewer_box));
        break;
    }
    case 19:
        if (gtk_side_pick(2) && view_of(app) != NULL) gtk_widget_grab_focus(view_of(app));
        else gtk_widget_grab_focus(w->entry);
        app->default_editor_mode = gtk_side_pick(4);
        g_string_append_printf(s, "focus, mode %d", app->default_editor_mode);
        break;
    default:
        g_string_append(s, "idle");
        break;
    }
}

static GtkWidget* named_page(const gchar* name) {
    GtkWidget* p = gtk_label_new(name);
    gtk_widget_set_name(p, name);
    return p;
}

/* The offset of the view's "help-target" mark (where help_guide last
 * scrolled to), -1 without one */
static gint target_offset(AppData* app) {
    GtkWidget* view = view_of(app);
    if (view == NULL) return -1;
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    GtkTextMark* m = gtk_text_buffer_get_mark(b, "help-target");
    if (m == NULL) return -1;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(b, &it, m);
    return gtk_text_iter_get_offset(&it) + (gint)(gtk_text_buffer_get_char_count(b) << 16);
}

static void resnap(AppData* app) {
    GtkWidget* view = view_of(app);
    if (view == NULL) return;
    GtkTextMark* m = gtk_text_buffer_get_mark(gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)), "help-target");
    if (m != NULL) gtk_text_view_scroll_to_mark(GTK_TEXT_VIEW(view), m, 0.0, TRUE, 0.0, 0.0);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        memset(events, 0, sizeof events);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
        app_events_subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, on_next);
        app_events_subscribe(app, APP_EVENT_FOCUS_PREV_PANEL, on_prev);
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, on_close_tab);
        app_events_subscribe(app, APP_EVENT_SHOW_WELCOME, on_welcome);
        app->num_workspaces = 1 + gtk_side_pick(3);
        app->current_ws = gtk_side_pick(app->num_workspaces);
        app->default_editor_mode = gtk_side_pick(4);
        app->notebook = gtk_notebook_new();
        gtk_widget_set_hexpand(app->notebook, TRUE);
        gtk_widget_set_vexpand(app->notebook, TRUE);
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("preview"), NULL);
        gboolean git = gtk_side_pick(2);
        if (git) git_tab_init(app);
        GtkWidget** slots[] = {&app->refs_page, &app->search_page};
        static const gchar* const SLOT_NAMES[] = {"refs", "search"};
        for (gsize i = 0; i < G_N_ELEMENTS(slots); i++) {
            if (gtk_side_pick(2)) continue;
            *slots[i] = named_page(SLOT_NAMES[i]);
            gint n = gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook));
            gtk_notebook_insert_page(GTK_NOTEBOOK(app->notebook), *slots[i], NULL, gtk_side_pick(n + 1));
        }
        if (gtk_side_pick(2)) gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("last"), NULL);
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->viewer_box, TRUE);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        gtk_widget_set_visible(app->viewer_box, gtk_side_pick(4) != 0);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        w.entry = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), w.entry);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        w.win = gtk_window_new();
        app->window = GTK_WINDOW(w.win);
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1200, 900);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        create_help_panel(GTK_WINDOW(w.win), app);
        gtk_box_append(GTK_BOX(box), app->help_window);
        app->tree_view = GTK_WIDGET(gtk_list_view_new(NULL, NULL));
        gtk_box_prepend(GTK_BOX(box), GTK_WIDGET(app->tree_view));
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(22);
            if (app->help_page == NULL && gtk_side_pick(2) == 0) what = 0; /* mostly open */
            gint target = target_offset(app);
            step(&w, s, what);
            /* Until the text view has laid out the whole page (its height,
             * the scroll position: what the next keys scroll from) */
            gtk_side_settle_for(w.win, 3000);
            /* A page shown at a place (its top, an anchor, a place of the
             * history): the view scrolled to the module's "help-target"
             * mark before the page was laid out, from estimated line
             * heights, which a loaded machine leaves further from the real
             * ones (both sides: GTK's). Scrolled there again once laid out,
             * so that where the page stands, and what the next keys scroll
             * from, is the place the module asked for */
            if (target_offset(app) != target) {
                /* twice: the first scroll may lay out more of the page */
                for (gint k = 0; k < 2; k++) {
                    resnap(app);
                    gtk_side_settle_for(w.win, 3000);
                }
            }
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            /* GTK's debug messages of icon drawing: when a frame is drawn */
            g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
            g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using color-matrix]", "", 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        for (gint k = 0; k < app->num_workspaces; k++) {
            g_clear_object(&app->workspaces[k].help_page);
            g_clear_object(&app->workspaces[k].diagnostics_page);
        }
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
        if (git) git_tab_cleanup(app);
        app_events_free(app);
        /* app leaks: a check of the Diagnostics tab may still run */
    }
}

int main(int argc, char** argv) {
    /* No default browser: data folders of the side's own, empty */
    if (g_getenv("DIFF_SIDE") != NULL && g_getenv("DIFF_DIR") != NULL) {
        static const gchar* const VARS[] = {"XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_DATA_DIRS"};
        for (guint i = 0; i < G_N_ELEMENTS(VARS); i++) {
            gchar* name = g_strdup_printf("%s%s", VARS[i], g_getenv("DIFF_SIDE"));
            gchar* d = g_build_filename(g_getenv("DIFF_DIR"), name, NULL);
            g_mkdir_with_parents(d, 0700);
            g_setenv(VARS[i], d, TRUE);
            g_free(d);
            g_free(name);
        }
    }
    g_unsetenv("BROWSER");
    /* The text view lays out a long page (its tables are widgets) in idle
     * chunks, which a loaded machine spaces out: still for 5 frames */
    g_setenv("GTK_SIDE_STABLE", "5", FALSE);
    g_setenv("LANGUAGE", "C", TRUE);
    return gtk_side_main(argc, argv, "help_guide", run);
}

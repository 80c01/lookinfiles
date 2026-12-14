/* Differential test of ui (tools/rust_difftest.sh src/chrome/ui.c), on the
 * frame of gtk_side.h: the whole application in each side (lookin_main()
 * on a folder of the side's own HOME, each side its own configuration;
 * terminals' "shell" a fake that waits). The application's own calls (the
 * window's key controller, the events' subscribers, the top bar) reach the
 * Rust ui in both sides; the harness's calls reach the old C in side 0 and
 * the Rust in side 1.
 *
 * Each round, random steps: on_window_key_press() with a key of the
 * window's set or another, under random modifiers (Ctrl+Q leaves the main
 * loop only when it runs: the harness's own loop is put aside meanwhile);
 * focus_adjacent_panel() (a step of -2 to 2), focus_next_panel() /
 * focus_prev_panel(); close_shown_tab(); ui_confirm_quit() / ui_quit();
 * layout_toggle(), layout_build() (the pane pair exists: its orientation),
 * layout_position_idle(); and to vary the state: a file opened in an
 * editor tab (in the editor panel or the notebook), the current editor
 * changed (unsaved), the focus put on the explorer, the preview, an editor,
 * a terminal or a notebook's tab bar, the editor mode of new tabs and of
 * the current one, the explorer view (files, notes), the editor panel
 * shown or not, another workspace. Dialogs that run (unsaved changes...)
 * are answered by a timeout (OK, Cancel, dismissed) after their widgets
 * are recorded; after each step, the popovers and dialogs shown are
 * recorded then closed, and the main loop runs until the state is still.
 * Compared: the key's return value, the events emitted, the workspaces
 * (current, count, panels), the panels' widgets (shown, the pane pair's
 * orientation and shrink), each notebook's tabs and current
 * page, the editor tabs (file, unsaved, mode), the terminals, the focus
 * (panel, widget type, tab), the explorer view, the configuration files
 * (fonts, settings, session), the messages logged; HOME masked.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/ui.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "terminal/terminal.h"
#include "widgets/dialog.h"
#include "workspace/workspace.h"
#include "gtk_side.h"
#include <glib/gstdio.h>

int lookin_main(int argc, char** argv);

void c_wire_focus_tracking(AppData* app);
void c_focus_adjacent_panel(gint step, AppData* app);
void c_focus_next_panel(AppData* app);
void c_focus_prev_panel(AppData* app);
void c_close_shown_tab(AppData* app);
gboolean c_ui_confirm_quit(AppData* app);
void c_ui_quit(AppData* app);
gboolean c_on_window_key_press(GtkEventControllerKey* controller, guint keyval, guint keycode, GdkModifierType state,
                               gpointer data);
gboolean c_layout_position_idle(gpointer data);
void c_layout_build(AppData* app, GtkOrientation orientation);
void c_layout_toggle(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static gchar* home;
static gchar* proj;
static guint rounds_wanted;
static gint counts[32];
static GString* events;
static gint answer;
static gint tries;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(NULL);
    gsize n = strlen(home);
    for (const gchar* p = text; *p != '\0';) {
        if (strncmp(p, home, n) == 0) {
            g_string_append(s, "<home>");
            p += n;
        } else {
            g_string_append_c(s, *p++);
        }
    }
    static GRegex* side;
    if (side == NULL) side = g_regex_new("-side[01]", 0, 0, NULL);
    gchar* out = g_regex_replace_literal(side, s->str, -1, 0, "-side?", 0, NULL);
    g_string_free(s, TRUE);
    return out;
}

/* Counters of the events (a handler per event) */
#define COUNTER(n) \
    static void count_##n(AppData* a) { (void)a; counts[n]++; }
COUNTER(0) COUNTER(1) COUNTER(2) COUNTER(3) COUNTER(4) COUNTER(5) COUNTER(6) COUNTER(7) COUNTER(8) COUNTER(9)
COUNTER(10) COUNTER(11) COUNTER(12) COUNTER(13) COUNTER(14) COUNTER(15) COUNTER(16) COUNTER(17) COUNTER(18)
COUNTER(19) COUNTER(20) COUNTER(21) COUNTER(22) COUNTER(23) COUNTER(24) COUNTER(25) COUNTER(26) COUNTER(27)
COUNTER(28) COUNTER(29) COUNTER(30) COUNTER(31)
static const AppEventHandler COUNTERS[] = {
    count_0,  count_1,  count_2,  count_3,  count_4,  count_5,  count_6,  count_7,  count_8,  count_9,  count_10,
    count_11, count_12, count_13, count_14, count_15, count_16, count_17, count_18, count_19, count_20, count_21,
    count_22, count_23, count_24, count_25, count_26, count_27, count_28, count_29, count_30, count_31};

static const gchar* vis(GtkWidget* w) {
    if (w == NULL) return "-";
    return gtk_widget_get_visible(w) ? "1" : "0";
}

/* The text of a notebook tab's label (its first label) */
static gchar* tab_text(GtkWidget* label) {
    if (label == NULL) return g_strdup("-");
    if (GTK_IS_LABEL(label)) return masked(gtk_label_get_text(GTK_LABEL(label)));
    for (GtkWidget* c = gtk_widget_get_first_child(label); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        gchar* t = tab_text(c);
        if (strcmp(t, "-") != 0) return t;
        g_free(t);
    }
    return g_strdup("-");
}

static void append_notebook(GString* s, GtkWidget* nb) {
    if (!GTK_IS_NOTEBOOK(nb)) {
        g_string_append(s, " none");
        return;
    }
    gint n = gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb));
    g_string_append_printf(s, " [%d/%d:", gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)), n);
    for (gint i = 0; i < n; i++) {
        GtkWidget* page = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), i);
        gchar* t = tab_text(gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), page));
        g_string_append_printf(s, " '%s'%s", t, gtk_widget_get_mapped(page) ? "m" : "");
        g_free(t);
    }
    g_string_append(s, "]");
}

static GPtrArray* all_notebooks(void) {
    GPtrArray* list = editor_get_all_notebooks(app);
    g_ptr_array_insert(list, 0, app->notebook);
    return list;
}

/* Where the focus is: the panel, the widget's type, the notebook and page */
static void append_focus(GString* s) {
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(win));
    const gchar* where = "other";
    if (f == NULL) where = "none";
    else if (app->tree_view != NULL && (f == app->tree_view || gtk_widget_is_ancestor(f, app->tree_view))) where = "tree";
    else if (app->left_vbox != NULL && gtk_widget_is_ancestor(f, app->left_vbox)) where = "left";
    else if (app->text_view != NULL && f == app->text_view) where = "preview";
    else if (app->editor_box != NULL && gtk_widget_is_ancestor(f, app->editor_box)) where = "editor panel";
    else if (app->notebook != NULL && gtk_widget_is_ancestor(f, app->notebook)) where = "notebook";
    else if (app->term_scroll != NULL && gtk_widget_is_ancestor(f, app->term_scroll)) where = "terminal";
    else if (app->viewer_box != NULL && gtk_widget_is_ancestor(f, app->viewer_box)) where = "viewer";
    g_string_append_printf(s, "\nfocus %s %s", where, f != NULL ? G_OBJECT_TYPE_NAME(f) : "");
    if (f == NULL) return;
    GtkWidget* nb = gtk_widget_get_ancestor(f, GTK_TYPE_NOTEBOOK);
    if (nb != NULL) {
        GPtrArray* nbs = all_notebooks();
        guint k = 0;
        gboolean found = g_ptr_array_find(nbs, nb, &k);
        g_ptr_array_unref(nbs);
        g_string_append_printf(s, " in notebook %d page %d", found ? (gint)k : -1,
                               gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)));
    }
}

static gint count_type(GtkWidget* w, GType t) {
    if (w == NULL) return 0;
    gint n = G_TYPE_CHECK_INSTANCE_TYPE(w, t) ? 1 : 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) n += count_type(c, t);
    return n;
}

/* The configuration files (fonts, settings, the session) */
static void append_config(GString* s) {
    gchar* dir = g_build_filename(g_get_user_config_dir(), "lookinfiles", NULL);
    GDir* d = g_dir_open(dir, 0, NULL);
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    const gchar* n;
    while (d != NULL && (n = g_dir_read_name(d)) != NULL) g_ptr_array_add(names, g_strdup(n));
    if (d != NULL) g_dir_close(d);
    g_ptr_array_sort_values(names, (GCompareFunc)g_strcmp0);
    for (guint i = 0; i < names->len; i++) {
        gchar* p = g_build_filename(dir, names->pdata[i], NULL);
        gchar* text = NULL;
        if (g_file_test(p, G_FILE_TEST_IS_REGULAR) && g_file_get_contents(p, &text, NULL, NULL)) {
            gchar* m = masked(text);
            /* (the terminal panes' shares come from their allocations, at
             * their own time when many are nested: their shape only) */
            static GRegex* share;
            if (share == NULL) share = g_regex_new("([VH]):[0-9.]+\\(", 0, 0, NULL);
            gchar* shaped = g_regex_replace(share, m, -1, 0, "\\1(", 0, NULL);
            g_string_append_printf(s, "\nconfig %s:\n%s", (gchar*)names->pdata[i], shaped);
            g_free(shaped);
            g_free(m);
            g_free(text);
        } else {
            g_string_append_printf(s, "\nconfig %s/", (gchar*)names->pdata[i]);
        }
        g_free(p);
    }
    g_ptr_array_unref(names);
    g_free(dir);
}

/* The terminal panel's shape: panes (T), splits P<orientation>(...) */
static void append_shape(GString* s, GtkWidget* w) {
    if (w == NULL) return;
    GType vte = g_type_from_name("VteTerminal");
    if (vte != 0 && G_TYPE_CHECK_INSTANCE_TYPE(w, vte)) {
        g_string_append(s, "T");
        return;
    }
    if (GTK_IS_PANED(w)) {
        g_string_append_printf(s, "P%d(", gtk_orientable_get_orientation(GTK_ORIENTABLE(w)));
        append_shape(s, gtk_paned_get_start_child(GTK_PANED(w)));
        g_string_append(s, ",");
        append_shape(s, gtk_paned_get_end_child(GTK_PANED(w)));
        g_string_append(s, ")");
        return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) append_shape(s, c);
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "workspaces %d current %d editor %d mode %d view %d", app->num_workspaces,
                           app->current_ws, app->editor_dedicated, app->default_editor_mode, app->sidebar_view);
    for (gint i = 0; i < app->num_workspaces; i++) {
        VirtualLayout* w = &app->workspaces[i];
        g_string_append_printf(s, "\nws %d: files %d preview %d term %d editor %d orient %d editors %u", i, w->files_vis,
                               w->preview_vis, w->term_vis, w->editor_dedicated, w->right_orient,
                               g_list_length(w->editors));
    }
    g_string_append_printf(s, "\nshown left %s viewer %s editor %s right %s term %s", vis(app->left_vbox),
                           vis(app->viewer_box), vis(app->editor_box), vis(app->right_paned), vis(app->term_scroll));
    if (app->right_paned != NULL) {
        g_string_append_printf(s, " orient %d shrink %d %d resize %d %d",
                               gtk_orientable_get_orientation(GTK_ORIENTABLE(app->right_paned)),
                               gtk_paned_get_shrink_start_child(GTK_PANED(app->right_paned)),
                               gtk_paned_get_shrink_end_child(GTK_PANED(app->right_paned)),
                               gtk_paned_get_resize_start_child(GTK_PANED(app->right_paned)),
                               gtk_paned_get_resize_end_child(GTK_PANED(app->right_paned)));
    }
    /* (the split positions settle with the allocations, at their own time:
     * the workspace sets them, not ui) */
    g_string_append(s, "\nnotebooks");
    GPtrArray* nbs = all_notebooks();
    for (guint i = 0; i < nbs->len; i++) append_notebook(s, nbs->pdata[i]);
    g_ptr_array_unref(nbs);
    g_string_append(s, "\neditors");
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        gchar* m = masked(t->path);
        g_string_append_printf(s, " '%s' %d %d", m, t->buffer != NULL && gtk_text_buffer_get_modified(t->buffer),
                               t->mode);
        g_free(m);
    }
    g_string_append_printf(s, "\nterminals %d in the window %d shape ",
                           count_type(app->term_scroll, g_type_from_name("VteTerminal")),
                           count_type(win, g_type_from_name("VteTerminal")));
    append_shape(s, app->term_scroll);
    append_focus(s);
    append_config(s);
    return g_string_free(s, FALSE);
}

static GtkWidget* find_app_view(GtkWidget* w) {
    if (w == NULL) return NULL;
    if (GTK_IS_TEXT_VIEW(w) && g_object_get_data(G_OBJECT(w), "app") != NULL) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_app_view(c);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* find_dialog(void) {
    GtkWidget* stack[256];
    gint n = 0;
    stack[n++] = gtk_window_get_child(GTK_WINDOW(win));
    GtkWidget* found = NULL;
    while (n > 0) {
        GtkWidget* w = stack[--n];
        if (w == NULL) continue;
        if (APP_IS_DIALOG(w) && gtk_widget_get_visible(w)) found = w;
        for (GtkWidget* c = gtk_widget_get_last_child(w); c != NULL && n < 256; c = gtk_widget_get_prev_sibling(c)) {
            stack[n++] = c;
        }
    }
    return found;
}

static void dump_into(GString* s, const gchar* what, GtkWidget* w) {
    gchar* d = widget_dump(w);
    gchar* m = masked(d);
    g_string_append_printf(s, "\n[%s\n%s]", what, m);
    g_free(m);
    g_free(d);
}

/* A dialog that runs (unsaved changes, a name...): recorded, then answered */
static gboolean drive_dialog(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    gint64 end = g_get_monotonic_time() + 40000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    dump_into(events, "running dialog", dialog);
    tries++;
    gint a = tries > 3 ? 1 : answer;
    g_string_append_printf(events, "\nanswer %d", a);
    if (a == 0) {
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
    } else if (a == 1) {
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL);
    } else {
        app_dialog_dismiss_top(GTK_WINDOW(win));
    }
    return G_SOURCE_CONTINUE;
}

/* The popovers shown (anywhere in the window): recorded, then closed */
static void close_popovers(GtkWidget* w, GString* s) {
    if (w == NULL) return;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c) &&
            g_strcmp0(G_OBJECT_TYPE_NAME(c), "GtkTooltipWindow") != 0) {
            if (s != NULL) {
                g_string_append_printf(s, "\npopover %s on %s", G_OBJECT_TYPE_NAME(c), G_OBJECT_TYPE_NAME(w));
                /* (its list fills at its own time: the widgets outside it) */
                GtkWidget* child = gtk_popover_get_child(GTK_POPOVER(c));
                if (child != NULL) {
                    gint labels = count_type(child, GTK_TYPE_LABEL), entries = count_type(child, GTK_TYPE_ENTRY);
                    g_string_append_printf(s, " %s entries %d labels>0 %d", G_OBJECT_TYPE_NAME(child), entries,
                                           labels > 0);
                }
            }
            gtk_popover_popdown(GTK_POPOVER(c));
        }
        close_popovers(c, s);
    }
}

/* Dialogs left open (the preferences, the layouts...): recorded, closed */
static void close_dialogs(GString* s) {
    for (gint i = 0; i < 5; i++) {
        GtkWidget* d = find_dialog();
        if (d == NULL) break;
        if (s != NULL) dump_into(s, "dialog", d);
        app_dialog_dismiss_top(GTK_WINDOW(win));
        gtk_side_wait(win, 30);
    }
}

/* GTK's debug messages (level 128) come with the frames drawn: dropped */
static void drop_debug_logs(void) {
    static GRegex* debug;
    if (debug == NULL) debug = g_regex_new("\\[log 128 [^\\]]*\\]", 0, 0, NULL);
    gchar* kept = g_regex_replace_literal(debug, gtk_side_log->str, -1, 0, "", 0, NULL);
    g_string_assign(gtk_side_log, kept);
    g_free(kept);
}


/* Folders and files of the side's HOME, the same names in both */
static const gchar* const DIRS[] = {"proj", "proj/src", "proj/docs", "other"};
static const gchar* const FILES[] = {"proj/readme.md", "proj/src/main.c", "proj/docs/b.txt", "proj/zeta.txt",
                                     "proj/notes.org", "other/one.py"};

static void settle(void) {
    gtk_side_settle_for(win, 1500);
}

static gchar* home_path(const gchar* rel) {
    return g_build_filename(home, rel, NULL);
}

typedef struct {
    guint keyval;
    const gchar* name;
} Key;

static const Key KEYS[] = {
    {GDK_KEY_q, "q"},          {GDK_KEY_Q, "Q"},         {GDK_KEY_w, "w"},          {GDK_KEY_W, "W"},
    {GDK_KEY_F1, "F1"},        {GDK_KEY_F2, "F2"},       {GDK_KEY_F7, "F7"},        {GDK_KEY_F8, "F8"},
    {GDK_KEY_Page_Down, "PgDn"}, {GDK_KEY_Page_Up, "PgUp"}, {GDK_KEY_f, "f"},       {GDK_KEY_F, "F"},
    {GDK_KEY_p, "p"},          {GDK_KEY_P, "P"},         {GDK_KEY_o, "o"},          {GDK_KEY_O, "O"},
    {GDK_KEY_equal, "="},      {GDK_KEY_plus, "+"},      {GDK_KEY_KP_Add, "KP+"},   {GDK_KEY_minus, "-"},
    {GDK_KEY_KP_Subtract, "KP-"}, {GDK_KEY_0, "0"},      {GDK_KEY_KP_0, "KP0"},     {GDK_KEY_comma, ","},
    {GDK_KEY_Left, "Left"},    {GDK_KEY_Right, "Right"}, {GDK_KEY_Up, "Up"},        {GDK_KEY_Down, "Down"},
    {GDK_KEY_1, "1"},          {GDK_KEY_2, "2"},         {GDK_KEY_3, "3"},          {GDK_KEY_8, "8"},
    {GDK_KEY_9, "9"},          {GDK_KEY_t, "t"},         {GDK_KEY_T, "T"},          {GDK_KEY_r, "r"},
    {GDK_KEY_R, "R"},          {GDK_KEY_l, "l"},         {GDK_KEY_L, "L"},          {GDK_KEY_b, "b"},
    {GDK_KEY_B, "B"},          {GDK_KEY_s, "s"},         {GDK_KEY_S, "S"},          {GDK_KEY_h, "h"},
    {GDK_KEY_j, "j"},          {GDK_KEY_k, "k"},         {GDK_KEY_n, "n"},          {GDK_KEY_N, "N"},
    {GDK_KEY_Tab, "Tab"},      {GDK_KEY_Escape, "Esc"},  {GDK_KEY_a, "a"},          {GDK_KEY_x, "x"},
    {GDK_KEY_g, "g"},          {GDK_KEY_c, "c"},         {GDK_KEY_Return, "Return"}, {GDK_KEY_Control_L, "Ctrl"},
};

static const guint MODS[] = {0,
                             GDK_CONTROL_MASK,
                             GDK_CONTROL_MASK,
                             GDK_ALT_MASK,
                             GDK_ALT_MASK,
                             GDK_SHIFT_MASK,
                             GDK_CONTROL_MASK | GDK_SHIFT_MASK,
                             GDK_CONTROL_MASK | GDK_SHIFT_MASK,
                             GDK_CONTROL_MASK | GDK_ALT_MASK,
                             GDK_CONTROL_MASK | GDK_ALT_MASK,
                             GDK_ALT_MASK | GDK_SHIFT_MASK,
                             GDK_CONTROL_MASK | GDK_ALT_MASK | GDK_SHIFT_MASK,
                             GDK_CONTROL_MASK | GDK_SUPER_MASK};

/* The window's shortcuts (and the keys of the Vim and Emacs sequences
 * the explorer and the pages take) */
#define K(k, m) {GDK_KEY_##k, m, #k}
#define CT GDK_CONTROL_MASK
#define AL GDK_ALT_MASK
#define SH GDK_SHIFT_MASK
typedef struct {
    guint keyval;
    guint mods;
    const gchar* name;
} Shortcut;
static const Shortcut SHORTCUTS[] = {
    K(q, CT), K(Q, CT | SH), K(w, CT), K(W, CT | SH), K(F1, 0), K(F7, 0), K(F7, CT), K(F7, SH), K(F7, CT | SH),
    K(F8, 0), K(F8, CT), K(F8, SH), K(Page_Down, CT), K(Page_Up, CT), K(f, CT | SH), K(F, CT | SH), K(equal, CT),
    K(plus, CT | SH), K(KP_Add, CT), K(minus, CT), K(KP_Subtract, CT), K(0, CT), K(KP_0, CT), K(comma, CT),
    K(Left, AL), K(Right, AL), K(Left, AL | SH), K(Right, AL | SH), K(1, AL), K(2, AL), K(3, AL), K(8, AL),
    K(plus, AL), K(equal, AL), K(KP_Add, AL), K(minus, AL), K(KP_Subtract, AL), K(t, AL), K(T, AL | SH), K(r, AL),
    K(l, AL), K(L, AL | SH), K(l, CT | SH), K(L, CT | SH), K(b, CT | SH), K(B, CT | SH), K(p, CT | SH),
    K(P, CT | SH), K(p, CT), K(o, CT | AL), K(O, CT | AL), K(s, CT), K(S, CT), K(Right, CT | AL), K(l, CT | AL),
    K(Left, CT | AL), K(h, CT | AL), K(Down, CT | AL), K(j, CT | AL), K(Up, CT | AL), K(k, CT | AL),
    K(Right, CT | AL | SH), K(Left, CT | AL | SH), K(n, CT | AL), K(N, CT | AL | SH), K(r, CT | SH), K(R, CT | SH),
    K(r, CT), K(F2, 0), K(F2, SH), K(t, CT), K(T, CT | SH), K(x, CT), K(f, CT), K(g, AL), K(s, 0), K(c, 0),
    K(h, 0), K(l, 0), K(Tab, CT), K(g, CT), K(Escape, 0),
};

/* The terminal panes and editor views of the window, in tree order */
static void collect(GtkWidget* w, GType t, GPtrArray* out) {
    if (w == NULL) return;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t) && gtk_widget_get_mapped(w)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) collect(c, t, out);
}

static void step_focus(GString* r) {
    GtkWidget* target = NULL;
    const gchar* what = "?";
    switch (gtk_side_pick(6)) {
    case 0:
        target = app->tree_view;
        what = "tree";
        break;
    case 1:
        target = app->text_view;
        what = "preview";
        break;
    case 2: {
        EditorTab* t = editor_current_tab(app);
        target = t != NULL ? t->view : NULL;
        what = "editor";
        break;
    }
    case 3: {
        GPtrArray* terms = g_ptr_array_new();
        GType vte = g_type_from_name("VteTerminal");
        if (vte != 0) collect(app->term_scroll, vte, terms);
        if (terms->len > 0) target = terms->pdata[gtk_side_pick(terms->len)];
        g_ptr_array_unref(terms);
        what = "terminal";
        break;
    }
    case 4: {
        /* A notebook's tab (the tab bar has the focus) */
        GPtrArray* nbs = all_notebooks();
        GtkWidget* nb = nbs->pdata[gtk_side_pick(nbs->len)];
        g_ptr_array_unref(nbs);
        if (GTK_IS_NOTEBOOK(nb) && gtk_widget_get_mapped(nb)) {
            gtk_widget_grab_focus(nb);
            target = NULL;
        }
        what = "tabs";
        break;
    }
    default: {
        GPtrArray* views = g_ptr_array_new();
        collect(gtk_window_get_child(GTK_WINDOW(win)), GTK_TYPE_TEXT_VIEW, views);
        if (views->len > 0) target = views->pdata[gtk_side_pick(views->len)];
        g_ptr_array_unref(views);
        what = "a text view";
        break;
    }
    }
    g_string_append_printf(r, " focus %s", what);
    if (target != NULL) g_string_append_printf(r, " -> %d", gtk_widget_grab_focus(target));
}

static void step_open(GString* r) {
    gchar* f = home_path(GTK_SIDE_SOME(FILES));
    gchar* m = masked(f);
    gboolean dedicated = gtk_side_pick(2);
    g_string_append_printf(r, " edit '%s' dedicated %d", m, dedicated);
    g_free(m);
    if (dedicated != app->editor_dedicated) editor_set_dedicated(app, dedicated);
    g_free(app->edit_request_path);
    app->edit_request_path = f;
    app_emit(app, APP_EVENT_EDIT_PATH);
}

static void step_vary(GString* r) {
    switch (gtk_side_pick(5)) {
    case 0: {
        EditorTab* t = editor_current_tab(app);
        g_string_append_printf(r, " change the current editor %d", t != NULL);
        if (t != NULL && t->buffer != NULL) {
            GtkTextIter it;
            gtk_text_buffer_get_end_iter(t->buffer, &it);
            gtk_text_buffer_insert(t->buffer, &it, "more\n", -1);
        }
        break;
    }
    case 1: {
        gint mode = gtk_side_pick(4);
        g_string_append_printf(r, " editor mode %d", mode);
        app->default_editor_mode = (EditorMode)mode;
        EditorTab* t = editor_current_tab(app);
        if (t != NULL && gtk_side_pick(2) == 0) {
            g_string_append(r, " (the current tab's too, focused)");
            editor_set_tab_mode(app, t, (EditorMode)mode);
            if (t->view != NULL) gtk_widget_grab_focus(t->view);
        }
        break;
    }
    case 2: {
        gint view = gtk_side_pick(3) == 0 ? SIDEBAR_VIEW_NOTES : SIDEBAR_VIEW_FILES;
        g_string_append_printf(r, " view %d", view);
        app->sidebar_view = view;
        break;
    }
    case 3: {
        gboolean d = gtk_side_pick(2);
        g_string_append_printf(r, " editor panel %d", d);
        editor_set_dedicated(app, d);
        break;
    }
    default:
        g_string_append(r, " open an editor");
        step_open(r);
        break;
    }
}

/* The current workspace's panels changed, then shown */
static void step_panels(GString* r) {
    VirtualLayout* w = &app->workspaces[app->current_ws];
    w->files_vis = gtk_side_pick(3) != 0;
    w->preview_vis = gtk_side_pick(4) != 0;
    w->term_vis = gtk_side_pick(3) == 0;
    if (gtk_side_pick(3) == 0) w->editor_dedicated = !w->editor_dedicated; /* its tabs may stay hidden */
    g_string_append_printf(r, " panels %d %d %d %d", w->files_vis, w->preview_vis, w->term_vis, w->editor_dedicated);
    workspace_show_panels(app);
}

/* Another page in front of a notebook (an editor tab behind the Git tab) */
static void step_page(GString* r) {
    GPtrArray* nbs = all_notebooks();
    guint k = gtk_side_pick(nbs->len);
    GtkWidget* nb = nbs->pdata[k];
    g_ptr_array_unref(nbs);
    if (!GTK_IS_NOTEBOOK(nb)) return;
    gint n = gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb));
    gint p = n > 0 ? gtk_side_pick(n) : -1;
    g_string_append_printf(r, " notebook %u page %d", k, p);
    if (p >= 0) gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), p);
}

/* Keys whose meaning depends on the focus (an editor of a mode with its
 * own keys, a terminal, a page) */
static const Shortcut FOCUS_KEYS[] = {
    K(w, CT), K(W, CT | SH), K(p, CT), K(P, CT | SH), K(s, CT), K(o, CT | AL), K(t, CT), K(F7, 0), K(r, CT),
    K(f, CT | SH), K(b, CT | SH), K(l, AL), K(Right, CT | AL), K(Page_Down, CT), K(x, CT), K(g, AL),
    K(T, CT | SH), K(T, CT | SH), K(L, CT | SH),
};

/* Keys a Vim, Emacs or Org-mode editor keeps */
static const Shortcut MODAL_KEYS[] = {
    K(p, CT), K(P, CT), K(w, CT), K(s, CT), K(r, CT), K(f, CT | SH), K(b, CT | SH), K(l, AL),
};

/* Sometimes another page in front, the focus put somewhere, then a key that
 * depends on it (or the shown tab closed) */
static void step_focused_key(GString* r) {
    if (gtk_side_pick(2) == 0) step_page(r);
    EditorTab* t = editor_current_tab(app);
    gboolean modal = FALSE;
    if (t != NULL && t->view != NULL && gtk_side_pick(3) == 0) {
        /* The current editor, in a mode of its own */
        gint mode = gtk_side_pick(4);
        g_string_append_printf(r, " editor in mode %d focused", mode);
        editor_set_tab_mode(app, t, (EditorMode)mode);
        /* (its view, or its tab bar: the editor's own keys do not run there) */
        GtkWidget* nb = t->container != NULL ? gtk_widget_get_ancestor(t->container, GTK_TYPE_NOTEBOOK) : NULL;
        gboolean bar = nb != NULL && gtk_side_pick(2) == 0;
        g_string_append_printf(r, "%s -> %d", bar ? " (tab bar)" : "", gtk_widget_grab_focus(bar ? nb : t->view));
        modal = TRUE;
    } else {
        step_focus(r);
    }
    settle();
    memset(counts, 0, sizeof counts); /* the key's events only */
    if (gtk_side_pick(4) == 0) {
        g_string_append(r, " close shown tab");
        CALL(close_shown_tab)(app);
        return;
    }
    const Shortcut* k = modal && gtk_side_pick(2) == 0 ? &MODAL_KEYS[gtk_side_pick(G_N_ELEMENTS(MODAL_KEYS))]
                                                       : &FOCUS_KEYS[gtk_side_pick(G_N_ELEMENTS(FOCUS_KEYS))];
    g_string_append_printf(r, " key %s mods %#x prefix %d", k->name, k->mods, app->nav_prefix);
    gboolean handled = CALL(on_window_key_press)(NULL, k->keyval, 0, (GdkModifierType)k->mods, app);
    g_string_append_printf(r, " -> %d", handled);
}

static void press(GString* r, guint keyval, guint mods, const gchar* name) {
    g_string_append_printf(r, " key %s mods %#x prefix %d", name, mods, app->nav_prefix);
    gboolean handled = CALL(on_window_key_press)(NULL, keyval, 0, (GdkModifierType)mods, app);
    g_string_append_printf(r, " -> %d", handled);
}

/* The last step of each round, in turn: a situation where the shortcuts
 * differ (so that every round tries one of them, whatever the draws) */
static void step_probe(GString* r, guint round) {
    switch (round % 5) {
    case 0:
        g_string_append(r, " probe quit key");
        press(r, gtk_side_pick(2) ? GDK_KEY_q : GDK_KEY_Q, gtk_side_pick(2) ? CT : AL, "q");
        break;
    case 1: {
        g_string_append_printf(r, " probe panel keys: tree -> %d", gtk_widget_grab_focus(app->tree_view));
        settle();
        memset(counts, 0, sizeof counts);
        gboolean right = gtk_side_pick(2);
        press(r, right ? GDK_KEY_Right : GDK_KEY_Left, AL, right ? "Right" : "Left");
        break;
    }
    case 2: {
        g_string_append(r, " probe terminal Ctrl+W");
        GPtrArray* terms = g_ptr_array_new();
        GType vte = g_type_from_name("VteTerminal");
        if (vte != 0) collect(app->term_scroll, vte, terms);
        if (terms->len < 3) { /* (not too many: each one is a shell) */
            terminal_open(app, gtk_side_pick(2), NULL);
            settle();
            g_ptr_array_set_size(terms, 0);
            if (vte != 0) collect(app->term_scroll, vte, terms);
        }
        g_string_append_printf(r, " terminals %u", terms->len);
        if (terms->len > 0) g_string_append_printf(r, " -> %d", gtk_widget_grab_focus(terms->pdata[terms->len - 1]));
        g_ptr_array_unref(terms);
        settle();
        memset(counts, 0, sizeof counts);
        press(r, GDK_KEY_w, CT, "w");
        break;
    }
    case 3: {
        g_string_append(r, " probe modal Ctrl+P");
        if (editor_current_tab(app) == NULL) {
            step_open(r);
            settle();
        }
        EditorTab* t = editor_current_tab(app);
        if (t != NULL) {
            gint mode = 1 + gtk_side_pick(3);
            editor_set_tab_mode(app, t, (EditorMode)mode);
            GtkWidget* nb = t->container != NULL ? gtk_widget_get_ancestor(t->container, GTK_TYPE_NOTEBOOK) : NULL;
            g_string_append_printf(r, " mode %d tab bar %d", mode, nb != NULL);
            if (nb != NULL) g_string_append_printf(r, " -> %d", gtk_widget_grab_focus(nb));
        }
        settle();
        memset(counts, 0, sizeof counts);
        press(r, GDK_KEY_p, CT, "p");
        break;
    }
    default: {
        VirtualLayout* w = &app->workspaces[app->current_ws];
        w->files_vis = FALSE;
        w->preview_vis = TRUE;
        workspace_show_panels(app);
        settle();
        gint step = gtk_side_pick(2) ? 1 : -1;
        g_string_append_printf(r, " probe explorer hidden: preview -> %d, adjacent %d",
                               gtk_widget_grab_focus(app->text_view), step);
        settle();
        memset(counts, 0, sizeof counts);
        CALL(focus_adjacent_panel)(step, app);
        break;
    }
    }
}

static gboolean drive(gpointer data) {
    (void)data;
    for (GList* l = gtk_window_list_toplevels(); l != NULL; l = l->next) {
        GtkWidget* tv = find_app_view(l->data);
        if (tv != NULL) {
            win = l->data;
            app = g_object_get_data(G_OBJECT(tv), "app");
        }
    }
    if (app == NULL) return G_SOURCE_CONTINUE;
    for (gint i = 0; i < APP_EVENT_COUNT && i < (gint)G_N_ELEMENTS(COUNTERS); i++) {
        app_events_subscribe(app, i, COUNTERS[i]);
    }
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    events = g_string_new(NULL);
    GMainLoop* real_loop = app->main_loop;
    GMainLoop* idle_loop = g_main_loop_new(NULL, FALSE); /* never running: Ctrl+Q does not leave */
    gtk_side_set_state(state, NULL);
    settle();
    drop_debug_logs();
    gtk_side_record("start", state(NULL));

    for (guint round = 0; round < rounds_wanted; round++) {
        gint steps = 4 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            GString* r = g_string_new(NULL);
            static const gint WHAT[] = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 3, 4, 5, 6, 7, 7, 8, 8, 9, 9, 10,
                                        11, 12, 12, 13, 14, 14, 14, 14, 14, 14, 5, 5, 1, 1};
            gint what = i == steps - 1 ? 15 : WHAT[gtk_side_pick(G_N_ELEMENTS(WHAT))];
            g_string_append_printf(r, "round %u step %d:", round, what);
            memset(counts, 0, sizeof counts);
            g_string_truncate(events, 0);
            answer = gtk_side_pick(3) == 0 ? gtk_side_pick(3) : 0;
            tries = 0;
            app->main_loop = idle_loop;
            guint id = g_timeout_add(10, drive_dialog, NULL);
            switch (what) {
            case 0: {
                guint keyval, mods;
                const gchar* name;
                if (gtk_side_pick(3) != 0) {
                    const Shortcut* k = &SHORTCUTS[gtk_side_pick(G_N_ELEMENTS(SHORTCUTS))];
                    keyval = k->keyval;
                    mods = k->mods;
                    name = k->name;
                } else {
                    const Key* k = &KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                    keyval = k->keyval;
                    mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                    name = k->name;
                }
                g_string_append_printf(r, " key %s mods %#x prefix %d", name, mods, app->nav_prefix);
                gboolean handled = CALL(on_window_key_press)(NULL, keyval, 0, (GdkModifierType)mods, app);
                g_string_append_printf(r, " -> %d", handled);
                break;
            }
            case 1: {
                gint step = gtk_side_pick(5) - 2;
                g_string_append_printf(r, " focus adjacent %d", step);
                CALL(focus_adjacent_panel)(step, app);
                break;
            }
            case 2:
                if (gtk_side_pick(2) == 0) {
                    g_string_append(r, " focus next");
                    CALL(focus_next_panel)(app);
                } else {
                    g_string_append(r, " focus prev");
                    CALL(focus_prev_panel)(app);
                }
                break;
            case 3:
                g_string_append(r, " close shown tab");
                CALL(close_shown_tab)(app);
                break;
            case 4:
                if (gtk_side_pick(2) == 0) {
                    g_string_append_printf(r, " confirm quit -> %d", CALL(ui_confirm_quit)(app));
                } else {
                    g_string_append(r, " quit");
                    CALL(ui_quit)(app);
                }
                break;
            case 5:
                if (gtk_side_pick(3) == 0) {
                    gint o = gtk_side_pick(2);
                    g_string_append_printf(r, " layout build %d", o);
                    CALL(layout_build)(app, o);
                } else if (gtk_side_pick(2) == 0) {
                    g_string_append_printf(r, " position idle -> %d", CALL(layout_position_idle)(app));
                } else {
                    g_string_append(r, " layout toggle");
                    CALL(layout_toggle)(app);
                }
                break;
            case 6:
                step_open(r);
                break;
            case 7:
                step_focus(r);
                break;
            case 8:
                step_vary(r);
                break;
            case 9:
                step_focus(r);
                break;
            case 11:
                step_panels(r);
                break;
            case 12:
                step_page(r);
                break;
            case 14:
                step_focused_key(r);
                break;
            case 15:
                step_probe(r, round);
                break;
            case 13: {
                gboolean below = gtk_side_pick(2);
                g_string_append_printf(r, " terminal below %d", below);
                terminal_open(app, below, NULL);
                break;
            }
            default: {
                gint idx = gtk_side_pick(app->num_workspaces + 1);
                g_string_append_printf(r, " workspace %d", idx);
                if (idx == app->num_workspaces) workspace_add(app);
                else workspace_switch(app, idx);
                break;
            }
            }
            /* The events the call emitted (not the layout's: the panes'
             * moves come with the allocations, at their own time) */
            g_string_append(r, "\nevents");
            /* (a dialog that ran let the main loop run meanwhile: not compared) */
            for (gint k = 0; tries == 0 && k < APP_EVENT_COUNT && k < (gint)G_N_ELEMENTS(COUNTERS); k++) {
                g_string_append_printf(r, " %d", k == APP_EVENT_LAYOUT_CHANGED ? -1 : counts[k]);
            }
            gtk_side_wait(win, 60);
            g_string_append(r, events->str);
            g_string_truncate(events, 0);
            close_popovers(win, r);
            close_dialogs(r);
            g_source_remove(id);
            app->main_loop = real_loop;
            settle();
            close_popovers(win, NULL);
            gchar* st = state(NULL);
            g_string_append_printf(r, "\n%s", st);
            g_free(st);
            drop_debug_logs();
            gtk_side_record("step", r->str);
            g_string_free(r, TRUE);
        }
    }
    close_popovers(win, NULL);
    close_dialogs(NULL);
    gtk_side_wait(win, 20);
    /* Unsaved editors dropped: the quit asks nothing */
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t->buffer != NULL) gtk_text_buffer_set_modified(t->buffer, FALSE);
    }
    g_main_loop_quit(real_loop);
    return G_SOURCE_REMOVE;
}

static void run(guint rounds) {
    rounds_wanted = rounds;
    home = g_strdup(g_get_home_dir());
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* d = home_path(DIRS[i]);
        g_mkdir_with_parents(d, 0700);
        g_free(d);
    }
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        gchar* f = home_path(FILES[i]);
        gchar* text = g_strdup_printf("%s\nline two\n", FILES[i]);
        g_file_set_contents(f, text, -1, NULL);
        g_free(text);
        g_free(f);
    }
    gchar* fake = home_path("shell");
    g_file_set_contents(fake, "#!/bin/sh\nexec sleep 600\n", -1, NULL);
    g_chmod(fake, 0755);
    g_setenv("SHELL", fake, TRUE);
    g_free(fake);
    gchar* cfg = g_build_filename(g_get_user_config_dir(), "lookinfiles", NULL);
    g_mkdir_with_parents(cfg, 0700); /* not a first launch: no welcome tab */
    g_free(cfg);
    proj = home_path("proj");
    g_idle_add(drive, NULL);
    gchar* argv[] = {"lookinfiles", proj, NULL};
    lookin_main(2, argv);
}

int main(int argc, char** argv) {
    /* Each side its own HOME, data and configuration (both sides run at
     * once), emptied at its start */
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME",
                                        "XDG_RUNTIME_DIR"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    return gtk_side_main(argc, argv, "ui", run);
}

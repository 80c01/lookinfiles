/* Differential test of editor_tab_menu (tools/rust_difftest.sh
 * src/editor/editor_tab_menu.c), on the frame of gtk_side.h.
 *
 * Each round: an app with the preview notebook, an editor box holding one
 * to three editor notebooks (one to three pages each), a notebook outside
 * the editor box, workspaces with the editor panel left or right; a tab of a
 * file (in a Git work tree or not, on disk or not, a C file or a text file)
 * or on a remote machine (a mount never reached), or a buffer, modified or not, in each mode, with a real gutter (line
 * numbers on or off), at times a real minimap and a real tagbar.
 * The C functions the menus call are faked (wrapped): the tab's notebook
 * (one of those, NULL), the neighbour notebooks, the notebook of a page,
 * the preview state, wrap, the file selected for compare,
 * and every action (they log their arguments).
 *
 * Random steps:
 * - editor_tab_show_context_menu() (NULL arguments too), its menu dumped
 *   (every widget: type, classes, margins, opacity, labels), then one item
 *   clicked (or the menu closed); the popover after;
 * - editor_page_show_context_menu() / _extra() for a page of one of the
 *   notebooks (or outside any), with or without Close and an extra item,
 *   dumped, one item clicked: the callbacks logged;
 * - editor_tab_label_connect() once, then the label's gestures: right
 *   click (the menu), left click (focus, last tab), middle release (close).
 * Compared after each step: the menus, the fakes' calls, the tab's state
 * (mode, line numbers, minimap, tagbar, buffer text), the notice of the
 * copies, the clipboard is not read (the notice has the text).
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=editor_move_tab_direction
 *   -Wl,--wrap=editor_split_tab -Wl,--wrap=editor_toggle_line_numbers
 *   -Wl,--wrap=editor_close_tab -Wl,--wrap=editor_set_preview_paused
 *   -Wl,--wrap=editor_preview_paused -Wl,--wrap=editor_tab_notebook
 *   -Wl,--wrap=editor_tab_updates_preview -Wl,--wrap=editor_neighbor_notebook
 *   -Wl,--wrap=editor_notebook_of_page -Wl,--wrap=editor_move_page_direction
 *   -Wl,--wrap=editor_mode_toggle_wrap -Wl,--wrap=editor_mode_get_wrap
 *   -Wl,--wrap=editor_set_tab_mode -Wl,--wrap=diff_tab_open_texts
 *   -Wl,--wrap=diff_tab_open_head -Wl,--wrap=diff_tab_select_for_compare
 *   -Wl,--wrap=diff_tab_selected_for_compare -Wl,--wrap=diff_tab_open_files"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor.h"
#include "core/app_events.h"
#include "editor/editor_modes.h"
#include "editor/editor_private.h"
#include "editor/editor_tagbar.h"
#include "core/vfs.h"
#include "git/git_state.h"
#include "widgets/diff_gutter.h"
#include "widgets/minimap.h"
#include "gtk_side.h"

void c_editor_tab_show_context_menu(AppData* app, EditorTab* tab, GtkWidget* target_widget);
void c_editor_tab_label_connect(EditorTab* tab);
void c_editor_page_show_context_menu(AppData* app, GtkWidget* child, GtkWidget* target_widget,
                                     EditorPageCloseFunc on_close, gpointer data);
void c_editor_page_show_context_menu_extra(AppData* app, GtkWidget* child, GtkWidget* target_widget,
                                           EditorPageCloseFunc on_close, gpointer data, const gchar* extra_label,
                                           EditorPageCloseFunc on_extra);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static AppData* app;
static GtkWidget* nbs[4]; /* editor notebooks (in the editor box), then one outside */
static gint n_nbs;
static GtkNotebook* tab_nb;    /* editor_tab_notebook() */
static GtkNotebook* page_nb;   /* editor_notebook_of_page() */
static gboolean neighbor[4];   /* editor_neighbor_notebook() by direction */
static gboolean paused, updates, wrap;
static const gchar* selected; /* diff_tab_selected_for_compare() */
static gchar* side_dir;
static gboolean remote_tab; /* the tab's file is on a (dead) remote machine */

static const gchar* nb_name(gpointer nb) {
    if (nb == NULL) return "(null)";
    if (nb == app->notebook) return "preview";
    for (gint i = 0; i < n_nbs; i++) {
        if (nb == nbs[i]) return i == n_nbs - 1 ? "outside" : i == 0 ? "ed0" : i == 1 ? "ed1" : "ed2";
    }
    return "other";
}

/* The side's folder shown as <dir> */
static gchar* masked(const gchar* s) {
    if (s == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(s, side_dir, -1);
    gchar* out = g_strjoinv("<dir>", parts);
    g_strfreev(parts);
    return out;
}

#define LOG_PATH(fmt, p)                                                                                       \
    do {                                                                                                       \
        gchar* m_ = masked(p);                                                                                 \
        g_string_append_printf(events, fmt, m_);                                                               \
        g_free(m_);                                                                                            \
    } while (0)

void __wrap_editor_move_tab_direction(AppData* a, EditorTab* t, EditorMoveDirection d);
void __wrap_editor_move_tab_direction(AppData* a, EditorTab* t, EditorMoveDirection d) {
    g_string_append_printf(events, "[move tab %d %d %d]", a == app, t != NULL, d);
}
void __wrap_editor_split_tab(AppData* a, EditorTab* t, EditorMoveDirection d);
void __wrap_editor_split_tab(AppData* a, EditorTab* t, EditorMoveDirection d) {
    g_string_append_printf(events, "[split %d %d %d]", a == app, t != NULL, d);
}
void __wrap_editor_toggle_line_numbers(AppData* a, EditorTab* t);
void __wrap_editor_toggle_line_numbers(AppData* a, EditorTab* t) {
    g_string_append_printf(events, "[line numbers %d]", a == app);
    diff_gutter_set_line_numbers(t->view, diff_gutter_get_line_numbers(t->view) ? -1 : 1);
}
void __wrap_editor_close_tab(AppData* a, EditorTab* t);
void __wrap_editor_close_tab(AppData* a, EditorTab* t) {
    g_string_append_printf(events, "[close %d %d]", a == app, t != NULL);
}
void __wrap_editor_set_preview_paused(AppData* a, EditorTab* t, gboolean p);
void __wrap_editor_set_preview_paused(AppData* a, EditorTab* t, gboolean p) {
    (void)t;
    g_string_append_printf(events, "[paused %d %d]", a == app, p);
    paused = p;
}
gboolean __wrap_editor_preview_paused(AppData* a, const gchar* path);
gboolean __wrap_editor_preview_paused(AppData* a, const gchar* path) {
    (void)a;
    LOG_PATH("[paused? %s]", path);
    return paused;
}
GtkNotebook* __wrap_editor_tab_notebook(AppData* a, EditorTab* t);
GtkNotebook* __wrap_editor_tab_notebook(AppData* a, EditorTab* t) {
    (void)a;
    (void)t;
    return tab_nb;
}
gboolean __wrap_editor_tab_updates_preview(const EditorTab* t);
gboolean __wrap_editor_tab_updates_preview(const EditorTab* t) {
    (void)t;
    return updates;
}
GtkWidget* __wrap_editor_neighbor_notebook(AppData* a, GtkNotebook* nb, EditorMoveDirection d);
GtkWidget* __wrap_editor_neighbor_notebook(AppData* a, GtkNotebook* nb, EditorMoveDirection d) {
    (void)a;
    g_string_append_printf(events, "[neighbor %s %d]", nb_name(nb), d);
    return neighbor[d] ? nbs[0] : NULL;
}
GtkNotebook* __wrap_editor_notebook_of_page(GtkWidget* child);
GtkNotebook* __wrap_editor_notebook_of_page(GtkWidget* child) {
    (void)child;
    return page_nb;
}
gboolean __wrap_editor_move_page_direction(AppData* a, GtkWidget* child, EditorMoveDirection d);
gboolean __wrap_editor_move_page_direction(AppData* a, GtkWidget* child, EditorMoveDirection d) {
    g_string_append_printf(events, "[move page %d %s %d]", a == app, gtk_widget_get_name(child), d);
    return TRUE;
}
gboolean __wrap_editor_mode_toggle_wrap(EditorTab* t);
gboolean __wrap_editor_mode_toggle_wrap(EditorTab* t) {
    (void)t;
    wrap = !wrap;
    g_string_append_printf(events, "[wrap %d]", wrap);
    return wrap;
}
gboolean __wrap_editor_mode_get_wrap(EditorTab* t);
gboolean __wrap_editor_mode_get_wrap(EditorTab* t) {
    (void)t;
    return wrap;
}
void __wrap_editor_set_tab_mode(AppData* a, EditorTab* t, EditorMode mode);
void __wrap_editor_set_tab_mode(AppData* a, EditorTab* t, EditorMode mode) {
    g_string_append_printf(events, "[mode %d %d]", a == app, mode);
    t->mode = mode;
}
void __wrap_diff_tab_open_texts(AppData* a, const gchar* title, const gchar* ll, const gchar* lp, const gchar* lt,
                                const gchar* rl, const gchar* rp, const gchar* rt, const gchar* hint);
void __wrap_diff_tab_open_texts(AppData* a, const gchar* title, const gchar* ll, const gchar* lp, const gchar* lt,
                                const gchar* rl, const gchar* rp, const gchar* rt, const gchar* hint) {
    gchar* all = g_strdup_printf("[texts %d %s|%s|%s|%s|%s|%s|%s|%s]", a == app, title, ll, lp, lt, rl, rp, rt, hint);
    LOG_PATH("%s", all);
    g_free(all);
}
void __wrap_diff_tab_open_head(AppData* a, const gchar* path, const gchar* text);
void __wrap_diff_tab_open_head(AppData* a, const gchar* path, const gchar* text) {
    gchar* all = g_strdup_printf("[head %d %s %s]", a == app, path, text ? text : "(null)");
    LOG_PATH("%s", all);
    g_free(all);
}
void __wrap_diff_tab_select_for_compare(AppData* a, const gchar* path);
void __wrap_diff_tab_select_for_compare(AppData* a, const gchar* path) {
    (void)a;
    LOG_PATH("[select %s]", path);
}
const gchar* __wrap_diff_tab_selected_for_compare(AppData* a);
const gchar* __wrap_diff_tab_selected_for_compare(AppData* a) {
    (void)a;
    return selected;
}
void __wrap_diff_tab_open_files(AppData* a, const gchar* l, const gchar* r);
void __wrap_diff_tab_open_files(AppData* a, const gchar* l, const gchar* r) {
    gchar* all = g_strdup_printf("[files %d %s %s]", a == app, l, r);
    LOG_PATH("%s", all);
    g_free(all);
}

/* Every widget of w: type, name, classes, margins, opacity, label */
static void dump(GtkWidget* w, gint depth, GString* s) {
    g_string_append_printf(s, "\n%*s%s", depth * 2, "", G_OBJECT_TYPE_NAME(w));
    const gchar* name = gtk_widget_get_name(w);
    if (g_strcmp0(name, G_OBJECT_TYPE_NAME(w)) != 0) g_string_append_printf(s, " #%s", name);
    gchar** classes = gtk_widget_get_css_classes(w);
    for (gchar** c = classes; c != NULL && *c != NULL; c++) g_string_append_printf(s, " .%s", *c);
    g_strfreev(classes);
    g_string_append_printf(s, " m%d,%d,%d,%d op%.1f hx%d/%d vx%d/%d", gtk_widget_get_margin_start(w),
                           gtk_widget_get_margin_end(w), gtk_widget_get_margin_top(w), gtk_widget_get_margin_bottom(w),
                           gtk_widget_get_opacity(w), gtk_widget_get_hexpand(w), gtk_widget_get_hexpand_set(w),
                           gtk_widget_get_vexpand(w), gtk_widget_get_vexpand_set(w));
    if (GTK_IS_LABEL(w)) {
        g_string_append_printf(s, " '%s' x%.1f", gtk_label_get_label(GTK_LABEL(w)), gtk_label_get_xalign(GTK_LABEL(w)));
    }
    if (GTK_IS_BOX(w)) g_string_append_printf(s, " spacing %d", gtk_box_get_spacing(GTK_BOX(w)));
    if (GTK_IS_BUTTON(w)) g_string_append_printf(s, " frame %d", gtk_button_get_has_frame(GTK_BUTTON(w)));
    if (GTK_IS_POPOVER(w)) {
        g_string_append_printf(s, " arrow %d pos %d visible %d", gtk_popover_get_has_arrow(GTK_POPOVER(w)),
                               gtk_popover_get_position(GTK_POPOVER(w)), gtk_widget_get_visible(w));
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        dump(c, depth + 1, s);
    }
}

static GtkWidget* popover_of(GtkWidget* target) {
    GtkWidget* found = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(target); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) found = c;
    }
    return found;
}

static void buttons(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_BUTTON(w)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) buttons(c, out);
}

/* The menu under target dumped, then one of its items clicked, or closed */
static void use_menu(GtkWidget* target, GtkWidget* win, GString* s, gboolean avoid_reload) {
    GtkWidget* pop = popover_of(target);
    if (pop == NULL) {
        g_string_append(s, " no menu");
        return;
    }
    gtk_side_wait(win, 10);
    dump(pop, 0, s);
    GPtrArray* bs = g_ptr_array_new();
    buttons(pop, bs);
    gint pick = gtk_side_pick((gint)bs->len + 1);
    if (gtk_side_pick(2) == 0) {
        /* Half the time a file item (Compare, Copy, Reload) when there is one: their cases are many */
        GArray* cmp = g_array_new(FALSE, FALSE, sizeof(gint));
        for (guint i = 0; i < bs->len; i++) {
            GtkWidget* l = gtk_widget_get_first_child(gtk_button_get_child(GTK_BUTTON(g_ptr_array_index(bs, i))));
            while (l != NULL && !GTK_IS_LABEL(l)) l = gtk_widget_get_next_sibling(l);
            if (l != NULL && (g_str_has_prefix(gtk_label_get_label(GTK_LABEL(l)), "Compare") ||
                              g_str_has_prefix(gtk_label_get_label(GTK_LABEL(l)), "Copy") ||
                              g_str_has_prefix(gtk_label_get_label(GTK_LABEL(l)), "Reload")))
                g_array_append_val(cmp, i);
        }
        if (cmp->len > 0) pick = g_array_index(cmp, gint, gtk_side_pick((gint)cmp->len));
        g_array_free(cmp, TRUE);
    }
    if (pick < (gint)bs->len) {
        GtkWidget* b = g_ptr_array_index(bs, pick);
        GtkWidget* lbl = gtk_widget_get_first_child(gtk_button_get_child(GTK_BUTTON(b)));
        while (lbl != NULL && !GTK_IS_LABEL(lbl)) lbl = gtk_widget_get_next_sibling(lbl);
        const gchar* text = lbl != NULL ? gtk_label_get_label(GTK_LABEL(lbl)) : "";
        if ((avoid_reload && g_strcmp0(text, "Reload from Disk") == 0) ||
            (remote_tab && (g_strcmp0(text, "Reload from Disk") == 0 || g_strcmp0(text, "Compare with Saved") == 0))) {
            /* a remote file would be read over ssh */
            g_string_append(s, "\n(reload skipped)");
            gtk_popover_popdown(GTK_POPOVER(pop));
        } else {
            g_string_append_printf(s, "\nclick %d '%s'", pick, text);
            g_signal_emit_by_name(b, "clicked");
        }
    } else {
        g_string_append(s, "\nclosed");
        gtk_popover_popdown(GTK_POPOVER(pop));
    }
    g_ptr_array_free(bs, TRUE);
    gtk_side_wait(win, 10);
    g_string_append_printf(s, "\nafter: popover %s", popover_of(target) != NULL ? "still" : "gone");
}

static void on_page_close(GtkWidget* child, gpointer data) {
    g_string_append_printf(events, "[page close %s %s]", gtk_widget_get_name(child), (const gchar*)data);
}

static void on_page_extra(GtkWidget* child, gpointer data) {
    g_string_append_printf(events, "[page extra %s %s]", gtk_widget_get_name(child), (const gchar*)data);
}

static void write_file(const gchar* path, const gchar* text) {
    g_file_set_contents(path, text, -1, NULL);
}

static void emit_click(GtkWidget* label, guint button, const gchar* signal) {
    GListModel* ctls = gtk_widget_observe_controllers(label);
    for (guint i = 0; i < g_list_model_get_n_items(ctls); i++) {
        GtkEventController* c = g_list_model_get_item(ctls, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button) {
            g_signal_emit_by_name(c, signal, 1, 3.0, 4.0);
        }
        g_object_unref(c);
    }
    g_object_unref(ctls);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    /* A remote machine never reached: vfs_is_remote() says yes under it */
    SshTarget dead = {.host = "tab-menu-dead-host"};
    vfs_mount("/virtual/tm", &dead, "/srv");
    side_dir = g_strdup_printf("%s/files%d", gtk_side_dir, gtk_side_me); /* side%d is the output */
    for (guint round = 0; round < rounds; round++) {
        gtk_side_remove_tree(side_dir);
        gchar* git = g_build_filename(side_dir, "repo", ".git", NULL);
        g_mkdir_with_parents(git, 0700);
        g_free(git);
        gchar* src = g_build_filename(side_dir, "repo", "src", NULL);
        g_mkdir_with_parents(src, 0700);
        g_free(src);
        gchar* in_repo = g_build_filename(side_dir, "repo", "src", "main.c", NULL);
        gchar* outside = g_build_filename(side_dir, "notes.txt", NULL);
        gchar* missing = g_build_filename(side_dir, "gone.txt", NULL);
        write_file(in_repo, "int main(void) { return 1; }\n"); /* not the buffer: a reload shows */
        write_file(outside, "plain notes\n");

        app = g_new0(AppData, 1);
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 700, 400);
        app->window = GTK_WINDOW(win);
        GtkWidget* root = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_window_set_child(GTK_WINDOW(win), root);
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), NULL);
        gtk_box_append(GTK_BOX(root), app->notebook);
        app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(root), app->editor_box);
        gint editors = 1 + gtk_side_pick(3);
        n_nbs = editors + 1;
        for (gint i = 0; i < n_nbs; i++) {
            nbs[i] = gtk_notebook_new();
            gint pages = 1 + gtk_side_pick(3);
            for (gint p = 0; p < pages; p++) gtk_notebook_append_page(GTK_NOTEBOOK(nbs[i]), gtk_label_new("p"), NULL);
            gtk_box_append(GTK_BOX(i < editors ? app->editor_box : root), nbs[i]);
        }
        gint gs = gtk_side_pick(4);
        gchar* gs_root = gs == 0   ? NULL
                         : gs == 1 ? g_build_filename(side_dir, "repo", NULL)
                         : gs == 2 ? g_strdup(side_dir)
                                   : g_strdup("/virtual/tm");
        app->git_state = gs_root != NULL ? git_state_new(g_hash_table_new(g_str_hash, g_str_equal), gs_root, FALSE, 0, 0) : NULL;
        g_free(gs_root);
        app->num_workspaces = 2;
        app->current_ws = gtk_side_pick(3) - 1; /* -1: none */
        app->workspaces[0].editor_first = gtk_side_pick(2);
        app->workspaces[1].editor_first = gtk_side_pick(2);

        /* The tab */
        EditorTab* tab = g_new0(EditorTab, 1);
        tab->app = app;
        gint which = gtk_side_pick(6);
        const gchar* path = which == 0   ? in_repo
                            : which == 1 ? outside
                            : which == 2 ? missing
                            : which == 3 ? in_repo
                            : which == 5 ? "/virtual/tm/src/remote.c"
                                         : NULL;
        remote_tab = which == 5;
        tab->path = g_strdup(path);
        tab->name = path != NULL && gtk_side_pick(4) != 0 ? g_path_get_basename(path) : NULL;
        tab->is_buffer = path == NULL || gtk_side_pick(6) == 0;
        tab->mode = gtk_side_pick(4);
        tab->buffer = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_text(tab->buffer, "int main(void) { return 0; }\n", -1);
        gtk_text_buffer_set_modified(tab->buffer, gtk_side_pick(2));
        tab->view = gtk_text_view_new_with_buffer(tab->buffer);
        diff_gutter_attach(tab->view, TRUE);
        diff_gutter_set_line_numbers(tab->view, gtk_side_pick(2) ? 1 : -1);
        GtkWidget* content = tab->view;
        if (gtk_side_pick(2)) {
            tab->minimap = minimap_new_for_view(tab->view, "editor");
            minimap_view_set_enabled(tab->minimap, gtk_side_pick(2));
        }
        if (gtk_side_pick(2)) content = editor_tagbar_wrap(app, tab, tab->view);
        tab->tab_label = gtk_label_new("tab");
        GtkWidget* tbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(tbox), tab->tab_label);
        gtk_box_append(GTK_BOX(tbox), content);
        if (tab->minimap != NULL) gtk_box_append(GTK_BOX(tbox), tab->minimap);
        gtk_widget_set_size_request(tbox, 300, 300);
        gtk_notebook_append_page(GTK_NOTEBOOK(nbs[0]), tbox, NULL);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 20);
        gboolean connected = FALSE;
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "round %u path %d buffer %d mode %d editors %d ws %d", round, which, tab->is_buffer,
                               tab->mode, editors, app->current_ws);
        gtk_side_record("start", s->str);
        g_string_truncate(s, 0);
        gint steps = 3 + gtk_side_pick(10);
        for (gint step = 0; step < steps; step++) {
            /* The fakes' answers */
            gint nb_pick = gtk_side_pick(n_nbs + 2);
            tab_nb = nb_pick < n_nbs ? GTK_NOTEBOOK(nbs[nb_pick]) : nb_pick == n_nbs ? GTK_NOTEBOOK(app->notebook) : NULL;
            nb_pick = gtk_side_pick(n_nbs + 2);
            page_nb = nb_pick < n_nbs ? GTK_NOTEBOOK(nbs[nb_pick]) : nb_pick == n_nbs ? GTK_NOTEBOOK(app->notebook) : NULL;
            for (gint d = 0; d < 4; d++) neighbor[d] = gtk_side_pick(3) == 0;
            paused = gtk_side_pick(2);
            updates = gtk_side_pick(2);
            wrap = gtk_side_pick(2);
            gint sel = gtk_side_pick(4);
            selected = sel == 0 ? NULL : sel == 1 ? tab->path : sel == 2 ? "/elsewhere/other.c" : "plain";
            gtk_text_buffer_set_modified(tab->buffer, gtk_side_pick(2));
            gboolean modified = gtk_text_buffer_get_modified(tab->buffer);
            gint what = gtk_side_pick(10);
            g_string_append_printf(s, "step %d tab_nb %s page_nb %s n %d%d%d%d paused %d updates %d wrap %d "
                                      "sel %d modified %d:",
                                   what, nb_name(tab_nb), nb_name(page_nb), neighbor[0], neighbor[1], neighbor[2],
                                   neighbor[3], paused, updates, wrap, sel, modified);
            if (what <= 4) {
                gint null = gtk_side_pick(12);
                CALL(editor_tab_show_context_menu)(null == 0 ? NULL : app, null == 1 ? NULL : tab,
                                                   null == 2 ? NULL : tab->tab_label);
                use_menu(tab->tab_label, win, s, modified);
            } else if (what <= 7) {
                GtkWidget* child = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nbs[0]), 0);
                gtk_widget_set_name(child, "page0");
                gboolean close = gtk_side_pick(4) != 0;
                gint extra = gtk_side_pick(3);
                gint null = gtk_side_pick(15);
                if (extra == 0) {
                    CALL(editor_page_show_context_menu)(null == 0 ? NULL : app, null == 1 ? NULL : child,
                                                        null == 2 ? NULL : tab->tab_label,
                                                        close ? on_page_close : NULL, "data");
                } else {
                    CALL(editor_page_show_context_menu_extra)(null == 0 ? NULL : app, null == 1 ? NULL : child,
                                                              null == 2 ? NULL : tab->tab_label,
                                                              close ? on_page_close : NULL, "data",
                                                              extra == 1 ? "Extra Item" : NULL,
                                                              gtk_side_pick(4) != 0 ? on_page_extra : NULL);
                }
                g_string_append_printf(s, " page close %d extra %d null %d", close, extra, null);
                use_menu(tab->tab_label, win, s, FALSE);
            } else {
                if (!connected) {
                    CALL(editor_tab_label_connect)(tab);
                    connected = TRUE;
                }
                gint b = gtk_side_pick(3);
                app->last_focused_editor = NULL;
                if (b == 0) {
                    emit_click(tab->tab_label, GDK_BUTTON_SECONDARY, "pressed");
                    use_menu(tab->tab_label, win, s, modified);
                } else if (b == 1) {
                    emit_click(tab->tab_label, GDK_BUTTON_PRIMARY, "pressed");
                    gtk_side_wait(win, 5);
                    g_string_append_printf(s, " left: last %d focus %d", app->last_focused_editor == tab,
                                           gtk_widget_has_focus(tab->view));
                } else {
                    emit_click(tab->tab_label, GDK_BUTTON_MIDDLE, "released");
                }
            }
            GtkTextIter a, e;
            gtk_text_buffer_get_bounds(tab->buffer, &a, &e);
            gchar* text = gtk_text_buffer_get_text(tab->buffer, &a, &e, TRUE);
            gboolean undo = FALSE;
            guint serial = 0;
            gchar* notice = masked(app_notice_get(app, &undo, &serial));
            g_string_append_printf(s, "\nstate mode %d numbers %d minimap %d tagbar %d/%d paused %d wrap %d text <%s> notice %s",
                                   tab->mode, diff_gutter_get_line_numbers(tab->view),
                                   tab->minimap != NULL ? minimap_view_enabled(tab->minimap) : -1,
                                   editor_tagbar_available(tab), editor_tagbar_shown(tab), paused, wrap, text, notice);
            g_free(notice);
            g_free(text);
            gchar* ev = masked(events->str);
            g_string_append_printf(s, "\n%s", ev);
            g_free(ev);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d", round, step);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 5);
        /* the tab and app leak: handlers of their widgets may still point at them */
        g_free(in_repo);
        g_free(outside);
        g_free(missing);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_tab_menu", run);
}

/* Differential test of canvas_view (tools/rust_difftest.sh
 * src/canvas/canvas_view.c, EXTRA_LDFLAGS -Wl,--wrap=editor_add_page_like_file
 * -Wl,--wrap=editor_remove_page -Wl,--wrap=g_timeout_add), on the frame of
 * gtk_side.h and canvas_page_side.h (the two editor functions, still C,
 * wrapped: a tab goes into the notebook of the harness and out of it).
 *
 * Each round: a note of random blocks opened with the side's
 * canvas_view_open(), two other notes beside it, HOME the side's own
 * folder (exports). Random steps: canvas_view_open() of a note (open or
 * not, NULL arguments, a page of a hidden workspace), page_dir() of a tab,
 * another widget or a closed page, save(), close_path() (a note, its
 * parent, another path, NULL), path_moved() (the note's folder renamed or
 * its parent's, a title or NULL), close_shown() (the focus in a page, or the
 * notebook's current tab, or neither), claims_key() of zoom keys and
 * others, the workspace hidden, shown and removed; a button of the tool
 * bar, the panel, the format bar or the table bar clicked, mostly with a
 * selection it acts on (a text box or table edited, blocks selected;
 * exports to HOME too; a drawing tool picked before the panel now and
 * then), a change undone or redone, the zoom button clicked, the tab label
 * middle or right clicked (a tab in the notebook; the tab menu is the
 * real one, editor_tab_menu being Rust), the focus moved (a block selected
 * or edited, the page, out of the page). Compared after each step: the results, every Canvas tab (its
 * note, title, tab text and tooltip, zoom label, closed), the notebook's
 * pages and current one and reorderable flags, the workspace's kept
 * pages, the shown page (its blocks, selection, focus, tool, flags, undo
 * and redo, centred text boxes, widget tree and tab label; read once the
 * block sizes, the floating bars' places and the scrolling hold over three
 * frames, animations off), the notice, the files exported to HOME, the
 * notes' page.xml, every message logged.
 *
 * The pages' 800 ms save timers are held (-Wl,--wrap=g_timeout_add, Rust's
 * calls included) and run out after a step one time in three.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_history.h"
#include "canvas/canvas_keys.h"
#include "canvas/canvas_view.h"
#include "canvas/canvas_viewport.h"
#include "canvas_page_side.h"
#include "core/app_events.h"
#include "widget_dump.h"

GtkWidget* c_canvas_view_open(AppData* app, const gchar* dir, const gchar* title);
const gchar* c_canvas_view_page_dir(GtkWidget* page);
void c_canvas_view_ensure_css(void);
void c_canvas_view_save(AppData* app);
gboolean c_canvas_view_close_path(AppData* app, const gchar* path);
void c_canvas_view_path_moved(AppData* app, const gchar* old_path, const gchar* new_path, const gchar* title);
gboolean c_canvas_view_close_shown(AppData* app);
gboolean c_canvas_view_claims_key(AppData* app, guint keyval, GdkModifierType state);
void c_canvas_view_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_canvas_view_workspace_shown(AppData* app, VirtualLayout* ws);
void c_canvas_view_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    PageSide w;
    gchar* base;     /* the notes' parent */
    gchar* notes[3]; /* the note, two others (renamed as they move) */
    gchar* home;
} World;

static CanvasPage* page_of(GtkWidget* root) {
    return root != NULL ? g_object_get_data(G_OBJECT(root), CANVAS_PAGE_KEY) : NULL;
}

/* Every widget of type t under w */
static void collect(GtkWidget* w, GType t, GPtrArray* out) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect(c, t, out);
    }
    if (GTK_IS_MENU_BUTTON(w)) {
        GtkPopover* pop = gtk_menu_button_get_popover(GTK_MENU_BUTTON(w));
        if (pop != NULL && gtk_widget_get_parent(GTK_WIDGET(pop)) != w) collect(GTK_WIDGET(pop), t, out);
    }
}

static gchar* relative(World* wd, const gchar* path) {
    if (path == NULL) return g_strdup("(null)");
    gchar* a = page_side_replace(path, wd->base, "<base>");
    return a;
}

static void files_of(const gchar* dir, GString* s) {
    GDir* d = g_dir_open(dir, 0, NULL);
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    for (const gchar* n; d != NULL && (n = g_dir_read_name(d)) != NULL;) g_ptr_array_add(names, g_strdup(n));
    if (d != NULL) g_dir_close(d);
    g_ptr_array_sort_values(names, (GCompareFunc)g_strcmp0);
    for (guint i = 0; i < names->len; i++) {
        gchar* path = g_build_filename(dir, g_ptr_array_index(names, i), NULL);
        struct stat st;
        gboolean big = g_stat(path, &st) == 0 && st.st_size > 0;
        g_string_append_printf(s, " %s%s", (const gchar*)g_ptr_array_index(names, i), big ? "" : "(empty)");
        g_free(path);
    }
    g_ptr_array_unref(names);
}

/* The page of the notebook's current tab (closed pages are freed) */
static void refresh_shown(World* wd) {
    GtkNotebook* nb = GTK_NOTEBOOK(wd->w.app->notebook);
    gint cur = gtk_notebook_get_current_page(nb);
    wd->w.page = cur >= 0 ? page_of(gtk_notebook_get_nth_page(nb, cur)) : NULL;
}

/* The blocks' sizes, the floating bars' places and the view's scrolling:
 * the text views lay out their lines over several idles, a tick callback
 * places the bars */
static gchar* layout_of(CanvasPage* p) {
    GString* g = g_string_new(NULL);
    for (GtkWidget* c = gtk_widget_get_first_child(p->surface); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        gint nat = 0, min_w = 0;
        /* (at no less than its least width: GTK warns below it) */
        gtk_widget_measure(c, GTK_ORIENTATION_HORIZONTAL, -1, &min_w, NULL, NULL, NULL);
        gtk_widget_measure(c, GTK_ORIENTATION_VERTICAL, MAX(gtk_widget_get_width(c), MAX(min_w, 1)), NULL, &nat, NULL,
                           NULL);
        g_string_append_printf(g, "%d,%d/%d ", gtk_widget_get_width(c), gtk_widget_get_height(c), nat);
    }
    gint sw, sh;
    gtk_widget_get_size_request(p->surface, &sw, &sh);
    g_string_append_printf(g, "surface %d,%d ", sw, sh);
    GPtrArray* bars = g_ptr_array_new();
    collect(p->root, GTK_TYPE_WIDGET, bars);
    for (guint i = 0; i < bars->len; i++) {
        GtkWidget* w = g_ptr_array_index(bars, i);
        if (gtk_widget_has_css_class(w, "canvas-float-bar")) {
            g_string_append_printf(g, "%d,%d ", gtk_widget_get_margin_start(w), gtk_widget_get_margin_top(w));
        }
        if (GTK_IS_SCROLLED_WINDOW(w)) {
            GtkAdjustment* h = gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(w));
            GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w));
            g_string_append_printf(g, "[%.0f/%.0f %.0f/%.0f] ", gtk_adjustment_get_value(h),
                                   gtk_adjustment_get_upper(h), gtk_adjustment_get_value(v),
                                   gtk_adjustment_get_upper(v));
        }
    }
    g_ptr_array_unref(bars);
    return g_string_free(g, FALSE);
}

/* Until the layout holds over three frames in a row (5 s at most) */
static void wait_laid_out(World* wd, CanvasPage* p) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    /* A text view that validated its lines after its frame was given a
     * size does not always ask for a new one: the frames resized again, so
     * the sizes read come from the lines laid out, not from when the first
     * size happened to be given */
    for (GtkWidget* c = gtk_widget_get_first_child(p->surface); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        gtk_widget_queue_resize(c);
    }
    gchar* last = layout_of(p);
    for (gint same = 0; same < 3 && g_get_monotonic_time() < end;) {
        for (gint i = 0; i < 500 && g_main_context_pending(NULL); i++) g_main_context_iteration(NULL, FALSE);
        widget_dump_frames(wd->w.win, 1);
        gchar* now = layout_of(p);
        same = strcmp(now, last) == 0 ? same + 1 : 0;
        g_free(last);
        last = now;
    }
    g_free(last);
}

/* The shown page beyond page_side_state(): its layout, history, widgets
 * and tab label */
static void shown_state(World* wd, GString* s) {
    CanvasPage* p = wd->w.page;
    wait_laid_out(wd, p);
    gchar* lay = layout_of(p);
    g_string_append_printf(s, "layout %s\nundo %d redo %d centered", lay, canvas_history_can_undo(p->history),
                           canvas_history_can_redo(p->history));
    g_free(lay);
    CanvasItem* items[64];
    gint n = page_side_items(&wd->w, items, 64);
    for (gint i = 0; i < n; i++) g_string_append_printf(s, " %d", canvas_item_centered(items[i]));
    g_string_append_c(s, '\n');
    gchar* tree = widget_dump(p->root);
    g_string_append(s, tree);
    g_free(tree);
    tree = widget_dump(p->tab_label);
    g_string_append(s, tree);
    g_free(tree);
}

static void world_state(World* wd, GString* s) {
    AppData* app = wd->w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_string_append_printf(s, "notebook %d pages, current %d\n", gtk_notebook_get_n_pages(nb),
                           gtk_notebook_get_current_page(nb));
    for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
        GtkWidget* root = gtk_notebook_get_nth_page(nb, i);
        CanvasPage* p = page_of(root);
        if (p == NULL) {
            g_string_append_printf(s, " tab %d: %s\n", i, G_OBJECT_TYPE_NAME(root));
            continue;
        }
        GtkWidget* text = g_object_get_data(G_OBJECT(p->tab_label), "canvas-tab-text");
        gchar* dir = relative(wd, p->dir);
        g_string_append_printf(s, " tab %d: %s title %s tab %s (%d chars) tooltip %s zoom %s closed %d label %d\n", i,
                               dir, gtk_label_get_text(GTK_LABEL(p->title)),
                               text != NULL ? gtk_label_get_text(GTK_LABEL(text)) : "-",
                               text != NULL ? gtk_label_get_width_chars(GTK_LABEL(text)) : -9,
                               gtk_widget_get_tooltip_text(p->tab_label), gtk_button_get_label(GTK_BUTTON(p->zoom_button)),
                               p->closed, gtk_notebook_get_tab_label(nb, root) == p->tab_label);
        g_string_append_printf(s, "  reorderable %d\n", gtk_notebook_get_tab_reorderable(nb, root));
        g_free(dir);
    }
    g_string_append_printf(s, "canvas pages %u ws kept %u\n", app->canvas_pages != NULL ? app->canvas_pages->len : 0,
                           app->workspaces[0].canvas_pages != NULL ? app->workspaces[0].canvas_pages->len : 0);
    for (guint i = 0; app->canvas_pages != NULL && i < app->canvas_pages->len; i++) {
        CanvasPage* p = page_of(g_ptr_array_index(app->canvas_pages, i));
        gchar* dir = relative(wd, p != NULL ? p->dir : NULL);
        g_string_append_printf(s, " page %u %s closed %d shown %d\n", i, dir, p != NULL ? p->closed : -1,
                               p != NULL && gtk_widget_get_root(p->root) == GTK_ROOT(wd->w.win));
        g_free(dir);
    }
    /* The page shown */
    refresh_shown(wd);
    if (wd->w.page != NULL && !wd->w.page->closed) {
        page_side_state(&wd->w, s);
        shown_state(wd, s);
    }
    gboolean undo = FALSE;
    const gchar* notice = app_notice_get(app, &undo, NULL);
    g_string_append_printf(s, "notice %s undo %d\nhome", notice != NULL ? notice : "-", undo);
    files_of(wd->home, s);
    g_string_append_c(s, '\n');
    for (gint i = 0; i < 3; i++) {
        gchar* xml_path = g_build_filename(wd->notes[i], "page.xml", NULL);
        gchar* xml = NULL;
        g_file_get_contents(xml_path, &xml, NULL, NULL);
        gchar* sum = xml != NULL ? g_compute_checksum_for_string(G_CHECKSUM_MD5, xml, -1) : g_strdup("none");
        g_string_append_printf(s, "note %d %.8s\n", i, sum);
        g_free(sum);
        g_free(xml);
        g_free(xml_path);
    }
}

/* A button of the tool bar, panel, format or table bar of the shown page */
static void click_bar(World* wd, GString* s) {
    CanvasPage* p = wd->w.page;
    if (p == NULL || p->closed) return;
    GPtrArray* buttons = g_ptr_array_new();
    gint k = gtk_side_pick(4);
    /* Mostly a selection the bar acts on: a text box or a table edited,
     * blocks selected (the lock of one toggled now and then) */
    CanvasItem* items[64];
    gint n = page_side_items(&wd->w, items, 64);
    if (n > 0 && gtk_side_pick(4) != 0) {
        CanvasItem* fit[64];
        gint m = 0;
        for (gint i = 0; i < n; i++) {
            CanvasBlockKind want = k == 2 ? CANVAS_BLOCK_TEXT : CANVAS_BLOCK_TABLE;
            if (k < 2 || items[i]->kind == want) fit[m++] = items[i];
        }
        if (m > 0) {
            CanvasItem* it = fit[gtk_side_pick(m)];
            if (k >= 2) {
                canvas_item_edit(it);
            } else {
                canvas_item_select(it);
                for (gint more = gtk_side_pick(4); more > 0; more--) {
                    canvas_page_select_toggle(p, items[gtk_side_pick(n)]);
                }
            }
            if (gtk_side_pick(8) == 0) canvas_item_set_locked(it, !it->locked);
            /* (the panel of a drawing tool: its style for the next shapes) */
            if (k == 1 && gtk_side_pick(4) == 0) {
                canvas_page_set_tool(p, (CanvasTool)(CANVAS_TOOL_RECT + gtk_side_pick(6)));
                g_string_append_printf(s, " [tool %d]", p->tool);
            }
            g_string_append_printf(s, " [%s %d sel %u]", k >= 2 ? "edit" : "select", page_side_index(&wd->w, it),
                                   p->selection->len);
            gtk_side_wait(wd->w.win, 20);
        }
    }
    GtkWidget* bar = k == 0   ? canvas_toolbar_get_widget(p->toolbar)
                     : k == 1 ? canvas_props_get_widget(p->props)
                     : k == 2 ? canvas_format_bar_get_widget(p->format_bar)
                              : canvas_table_bar_get_widget(p->table_bar);
    collect(bar, GTK_TYPE_BUTTON, buttons);
    collect(bar, GTK_TYPE_CHECK_BUTTON, buttons);
    if (buttons->len > 0) {
        guint i = (guint)gtk_side_pick(buttons->len);
        GtkWidget* b = g_ptr_array_index(buttons, i);
        const gchar* tip = gtk_widget_get_tooltip_text(b);
        const gchar* label = GTK_IS_BUTTON(b) ? gtk_button_get_label(GTK_BUTTON(b)) : NULL;
        g_string_append_printf(s, " bar %d button %u (%s, %s)", k, i, tip != NULL ? tip : "-", label != NULL ? label : "-");
        if (GTK_IS_CHECK_BUTTON(b)) {
            gtk_check_button_set_active(GTK_CHECK_BUTTON(b), !gtk_check_button_get_active(GTK_CHECK_BUTTON(b)));
        } else {
            g_signal_emit_by_name(b, "clicked");
        }
    }
    g_ptr_array_unref(buttons);
}

static GtkGesture* tab_gesture(CanvasPage* p, guint button) {
    GListModel* list = gtk_widget_observe_controllers(p->tab_label);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list) && found == NULL; i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button) found = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static CanvasPage* random_page(World* wd) {
    AppData* app = wd->w.app;
    if (app->canvas_pages == NULL || app->canvas_pages->len == 0) return NULL;
    return page_of(g_ptr_array_index(app->canvas_pages, gtk_side_pick(app->canvas_pages->len)));
}

/* The pages' 800 ms saves put off (-Wl,--wrap=g_timeout_add): run out
 * when a step says so, not when the machine's load lets them */
#define SAVE_DELAY_MS 800
guint __real_g_timeout_add(guint interval, GSourceFunc func, gpointer data);
guint __wrap_g_timeout_add(guint interval, GSourceFunc func, gpointer data);
typedef struct {
    guint id;
    GSourceFunc func;
    gpointer data;
} HeldSave;
static HeldSave held[64];
static guint n_held;

guint __wrap_g_timeout_add(guint interval, GSourceFunc func, gpointer data) {
    if (interval != SAVE_DELAY_MS) return __real_g_timeout_add(interval, func, data);
    guint id = __real_g_timeout_add(24 * 3600 * 1000, func, data);
    if (n_held == G_N_ELEMENTS(held)) {
        memmove(held, held + 1, sizeof held - sizeof held[0]);
        n_held--;
    }
    held[n_held++] = (HeldSave){id, func, data};
    return id;
}

/* The save put off of p runs out now (as after its 800 ms) */
static void save_run_out(CanvasPage* p) {
    for (guint i = 0; p != NULL && p->save_source != 0 && i < n_held; i++) {
        if (held[i].id != p->save_source) continue;
        GSource* source = g_main_context_find_source_by_id(NULL, held[i].id);
        if (source == NULL) return;
        g_source_ref(source);
        if (!held[i].func(held[i].data) && !g_source_is_destroyed(source)) g_source_destroy(source);
        g_source_unref(source);
        return;
    }
}

static void step(World* wd, GString* s, gint op) {
    AppData* app = wd->w.app;
    refresh_shown(wd);
    CanvasPage* p = random_page(wd);
    const gchar* note = wd->notes[gtk_side_pick(3)];
    g_string_append_printf(s, "op %d:", op);
    switch (op) {
    case 0:
    case 1:
    case 2: {
        gint k = gtk_side_pick(14);
        static const gchar* const TITLES[] = {"Note", "A very long title for a canvas note here", "é", ""};
        const gchar* title = k == 0 ? NULL : GTK_SIDE_SOME(TITLES);
        gchar* rel = relative(wd, note);
        g_string_append_printf(s, " open %s title %s", k == 1 ? "(null)" : rel, title != NULL ? title : "(null)");
        g_free(rel);
        GtkWidget* r = CALL(canvas_view_open)(k == 2 ? NULL : app, k == 1 ? NULL : note, title);
        g_string_append_printf(s, " -> %s", r != NULL ? "page" : "NULL");
        break;
    }
    case 3: {
        gint k = gtk_side_pick(4);
        GtkWidget* wdg = k == 0 ? wd->w.win : k == 1 ? NULL : p != NULL ? p->root : NULL;
        gchar* d = relative(wd, CALL(canvas_view_page_dir)(wdg));
        g_string_append_printf(s, " page dir %d -> %s", k, d);
        g_free(d);
        break;
    }
    case 4:
        g_string_append(s, " save");
        CALL(canvas_view_save)(gtk_side_pick(8) == 0 ? NULL : app);
        break;
    case 5: {
        gint k = gtk_side_pick(5);
        gchar* half = g_strndup(note, strlen(note) - 1);
        const gchar* path = k == 0 ? wd->base : k == 1 ? NULL : k == 2 ? half : note;
        gboolean r = CALL(canvas_view_close_path)(app, path);
        g_string_append_printf(s, " close path %d -> %d", k, r);
        g_free(half);
        break;
    }
    case 6: {
        /* The note's folder renamed (or the notes' parent) */
        gint i = gtk_side_pick(3);
        gboolean parent = gtk_side_pick(4) == 0;
        const gchar* title = gtk_side_pick(3) == 0 ? NULL : "Moved";
        if (parent) {
            gchar* nb = g_strdup_printf("%s-m", wd->base);
            if (g_rename(wd->base, nb) == 0) {
                CALL(canvas_view_path_moved)(app, wd->base, nb, title);
                for (gint j = 0; j < 3; j++) {
                    gchar* n = g_strconcat(nb, wd->notes[j] + strlen(wd->base), NULL);
                    g_free(wd->notes[j]);
                    wd->notes[j] = n;
                }
                /* Back to its name for the next ones (the pages follow too) */
                g_rename(nb, wd->base);
                CALL(canvas_view_path_moved)(app, nb, wd->base, NULL);
                for (gint j = 0; j < 3; j++) {
                    gchar* n = g_strconcat(wd->base, wd->notes[j] + strlen(nb), NULL);
                    g_free(wd->notes[j]);
                    wd->notes[j] = n;
                }
            }
            g_string_append_printf(s, " parent moved and back, title %s", title != NULL ? title : "(null)");
            g_free(nb);
        } else {
            gchar* nn = g_strdup_printf("%s-m", wd->notes[i]);
            if (g_rename(wd->notes[i], nn) == 0) {
                CALL(canvas_view_path_moved)(gtk_side_pick(10) == 0 ? NULL : app, wd->notes[i], nn, title);
                g_free(wd->notes[i]);
                wd->notes[i] = nn;
            } else {
                g_free(nn);
            }
            g_string_append_printf(s, " note %d moved, title %s", i, title != NULL ? title : "(null)");
        }
        break;
    }
    case 7: {
        gint k = gtk_side_pick(3);
        if (k == 0 && p != NULL && !p->closed && gtk_widget_get_root(p->root) != NULL) {
            gtk_widget_grab_focus(p->surface);
        } else if (k == 1) {
            gtk_root_set_focus(GTK_ROOT(wd->w.win), NULL);
        }
        gboolean r = CALL(canvas_view_close_shown)(gtk_side_pick(10) == 0 ? NULL : app);
        g_string_append_printf(s, " close shown %d -> %d", k, r);
        break;
    }
    case 8: {
        static const guint KEYS[] = {GDK_KEY_equal, GDK_KEY_minus, GDK_KEY_0, GDK_KEY_plus, GDK_KEY_a, GDK_KEY_KP_0};
        static const GdkModifierType ST[] = {0, GDK_CONTROL_MASK, GDK_CONTROL_MASK | GDK_SHIFT_MASK,
                                             GDK_CONTROL_MASK | GDK_ALT_MASK};
        if (p != NULL && !p->closed && gtk_side_pick(2) == 0 && gtk_widget_get_root(p->root) != NULL) {
            gtk_widget_grab_focus(p->surface);
        }
        guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
        GdkModifierType st = ST[gtk_side_pick(G_N_ELEMENTS(ST))];
        gboolean nodir = p != NULL && gtk_side_pick(6) == 0;
        gchar* saved = NULL;
        if (nodir) {
            saved = p->dir;
            p->dir = NULL;
        }
        gboolean r = CALL(canvas_view_claims_key)(gtk_side_pick(10) == 0 ? NULL : app, key, st);
        if (nodir) p->dir = saved;
        g_string_append_printf(s, " claims %s %#x nodir %d -> %d", gdk_keyval_name(key), st, nodir, r);
        break;
    }
    case 9: {
        gboolean null_ws = gtk_side_pick(8) == 0;
        g_string_append_printf(s, " workspace hidden%s", null_ws ? " (NULL)" : "");
        CALL(canvas_view_workspace_hidden)(app, null_ws ? NULL : &app->workspaces[0]);
        break;
    }
    case 10:
        g_string_append(s, " workspace shown");
        CALL(canvas_view_workspace_shown)(app, &app->workspaces[0]);
        break;
    case 11: {
        app->current_ws = gtk_side_pick(3) - 1;
        g_string_append_printf(s, " workspace removed (current %d)", app->current_ws);
        CALL(canvas_view_workspace_removed)(app, &app->workspaces[0]);
        app->current_ws = 0;
        break;
    }
    case 12:
    case 13:
    case 14:
    case 15:
        click_bar(wd, s);
        break;
    case 16:
        if (wd->w.page != NULL && !wd->w.page->closed) {
            g_string_append(s, " zoom button");
            canvas_viewport_zoom_step(wd->w.page->viewport, gtk_side_pick(3) - 1);
            g_signal_emit_by_name(wd->w.page->zoom_button, "clicked");
        }
        break;
    case 17:
        /* (a tab in the notebook: the menu pops up from its label) */
        if (p != NULL && gtk_widget_get_root(p->tab_label) != NULL) {
            gboolean middle = gtk_side_pick(2);
            g_string_append_printf(s, " tab %s click", middle ? "middle" : "right");
            GtkGesture* g = tab_gesture(p, middle ? GDK_BUTTON_MIDDLE : GDK_BUTTON_SECONDARY);
            if (g != NULL) g_signal_emit_by_name(g, middle ? "released" : "pressed", 1, 1.0, 1.0);
        }
        break;
    case 30:
        /* Undone or redone (what each change put in the history) */
        if (wd->w.page != NULL && !wd->w.page->closed) {
            gboolean redo = gtk_side_pick(3) == 0;
            g_string_append_printf(s, " %s", redo ? "redo" : "undo");
            canvas_page_undo(wd->w.page, redo);
        }
        break;
    default: {
        /* The focus moved */
        CanvasPage* q = wd->w.page;
        if (q == NULL || q->closed) break;
        CanvasItem* items[64];
        gint n = page_side_items(&wd->w, items, 64);
        gint k = gtk_side_pick(5);
        if (k <= 1 && n > 0) {
            canvas_item_select(items[gtk_side_pick(n)]);
        } else if (k == 2 && n > 0) {
            canvas_item_edit(items[gtk_side_pick(n)]);
        } else if (k == 3) {
            gtk_widget_grab_focus(q->surface);
        } else {
            gtk_root_set_focus(GTK_ROOT(wd->w.win), NULL);
        }
        g_string_append_printf(s, " focus %d", k);
        break;
    }
    }
}

static void run(guint rounds) {
    GString* s = g_string_new(NULL);
    gchar* home = g_strdup_printf("%s/home-%d", gtk_side_dir, gtk_side_me);
    g_mkdir_with_parents(home, 0755);
    g_setenv("HOME", home, TRUE);
    if (g_strcmp0(g_get_home_dir(), home) != 0) g_printerr("HOME not taken: %s\n", g_get_home_dir());
    CALL(canvas_view_ensure_css)();
    /* No transition: a frame takes its size at once */
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World wd = {0};
        wd.home = home;
        page_side_open_with(&wd.w, round, 1 + gtk_side_pick(6), CALL(canvas_view_open));
        wd.base = g_path_get_dirname(wd.w.dir);
        wd.notes[0] = g_strdup(wd.w.dir);
        wd.notes[1] = g_strdup(wd.w.dir2);
        wd.notes[2] = g_strdup_printf("%s-third", wd.w.dir);
        page_side_note(wd.notes[2], 1 + gtk_side_pick(3));
        wd.w.app->num_workspaces = 1;
        wd.w.app->current_ws = 0;
        world_state(&wd, s);
        page_side_record("opened", s->str);
        g_string_truncate(s, 0);
        gint steps = 8 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            /* No tab left: mostly one back (the workspace shown, or a note opened) */
            if (gtk_notebook_get_n_pages(GTK_NOTEBOOK(wd.w.app->notebook)) == 0 && gtk_side_pick(4) != 0) {
                if (wd.w.app->workspaces[0].canvas_pages != NULL && gtk_side_pick(2) == 0) {
                    g_string_append(s, "(shown) ");
                    CALL(canvas_view_workspace_shown)(wd.w.app, &wd.w.app->workspaces[0]);
                } else {
                    g_string_append(s, "(opened) ");
                    CALL(canvas_view_open)(wd.w.app, wd.notes[gtk_side_pick(3)], "Again");
                }
                gtk_side_wait(wd.w.win, 60);
            }
            /* Laid out before the step too (the extent is made of the
             * blocks' sizes when a step changes it) */
            refresh_shown(&wd);
            if (wd.w.page != NULL && !wd.w.page->closed) wait_laid_out(&wd, wd.w.page);
            /* (the bars' buttons more often) */
            gint op = gtk_side_pick(30);
            step(&wd, s, op >= 27 ? 30 : op >= 21 ? 12 : op);
            gtk_side_wait(wd.w.win, 80);
            refresh_shown(&wd);
            if (wd.w.page != NULL && !wd.w.page->closed && gtk_side_pick(3) == 0) {
                g_string_append(s, " [save timer out]");
                save_run_out(wd.w.page);
                gtk_side_wait(wd.w.win, 20);
            }
            g_string_append_c(s, '\n');
            world_state(&wd, s);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            page_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
            if (page_side_count_class(wd.w.win, "dialog-scrim") > 0) {
                page_side_key(wd.w.win, "Escape");
                gtk_side_wait(wd.w.win, 80);
            }
            g_string_truncate(page_side_log, 0);
        }
        CALL(canvas_view_workspace_removed)(wd.w.app, &wd.w.app->workspaces[0]);
        page_side_close(&wd.w);
        for (gint j = 0; j < 3; j++) g_free(wd.notes[j]);
        g_free(wd.base);
        gtk_side_remove_tree(home);
        g_mkdir_with_parents(home, 0755);
    }
    g_free(home);
    g_string_free(s, TRUE);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_view", run);
}

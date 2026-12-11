/* A Canvas page for the differential tests of the page family
 * (canvas_page_private.h: canvas_clip, canvas_menu, canvas_drag,
 * canvas_keys, canvas_page, canvas_view), on the frame of gtk_side.h:
 * an AppData of its own (a window, an editor notebook), a note made in
 * the side's folder with random blocks, opened with canvas_view_open().
 *
 * The editor functions canvas_view.c calls are wrapped (link with
 * CANVAS_PAGE_SIDE_WRAPS in EXTRA_LDFLAGS): the page goes into the
 * notebook and out of it, the tab menu logs; tree_nav_selected() gives no
 * row. */
#ifndef CANVAS_PAGE_SIDE_H
#define CANVAS_PAGE_SIDE_H

#include "canvas/canvas_doc.h"
#include "canvas/canvas_page_private.h"
#include "canvas/canvas_view.h"
#include "core/app_types.h"
#include "explorer/explorer_row.h"
#include "gtk_side.h"
#include "widgets/dialog.h"

#include <gdk-pixbuf/gdk-pixbuf.h>

static GString* page_side_log;

void __wrap_editor_add_page_like_file(AppData* app, GtkWidget* child, GtkWidget* label);
void __wrap_editor_remove_page(AppData* app, GtkWidget* child);
void __wrap_editor_page_show_context_menu(AppData* app, GtkWidget* child, GtkWidget* target_widget,
                                          void (*on_close)(GtkWidget* child, gpointer data), gpointer data);
ExplorerRow* __wrap_tree_nav_selected(AppData* app);

void __wrap_editor_add_page_like_file(AppData* app, GtkWidget* child, GtkWidget* label) {
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), child, label);
    if (page_side_log != NULL) g_string_append(page_side_log, " [tab added]");
}

void __wrap_editor_remove_page(AppData* app, GtkWidget* child) {
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    gint n = gtk_notebook_page_num(nb, child);
    if (n >= 0) gtk_notebook_remove_page(nb, n);
    if (page_side_log != NULL) g_string_append_printf(page_side_log, " [tab removed %d]", n);
}

void __wrap_editor_page_show_context_menu(AppData* app, GtkWidget* child, GtkWidget* target_widget,
                                          void (*on_close)(GtkWidget* child, gpointer data), gpointer data) {
    (void)app;
    (void)child;
    (void)target_widget;
    (void)on_close;
    (void)data;
    if (page_side_log != NULL) g_string_append(page_side_log, " [tab menu]");
}

ExplorerRow* __wrap_tree_nav_selected(AppData* app) {
    (void)app;
    return NULL;
}

#define CANVAS_PAGE_SIDE_WRAPS                                                                                      \
    "-Wl,--wrap=editor_add_page_like_file -Wl,--wrap=editor_remove_page "                                           \
    "-Wl,--wrap=editor_page_show_context_menu -Wl,--wrap=tree_nav_selected"

typedef struct {
    AppData* app;
    GtkWidget* win;
    gchar* dir;  /* the note */
    gchar* dir2; /* another note (pictures pasted from it) */
    CanvasPage* page;
} PageSide;

/* A picture of random pixels at dir/rel */
static inline void page_side_picture(const gchar* dir, const gchar* rel, gint w, gint h) {
    gchar* path = g_build_filename(dir, rel, NULL);
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0755);
    g_free(parent);
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, w, h);
    guchar* px = gdk_pixbuf_get_pixels(pb);
    gint stride = gdk_pixbuf_get_rowstride(pb);
    guint32 seed = (guint32)gtk_side_pick(1 << 30);
    for (gint y = 0; y < h; y++) {
        for (gint x = 0; x < 3 * w; x++) {
            seed = seed * 1103515245u + 12345u;
            px[y * stride + x] = (guchar)(seed >> 16);
        }
    }
    gdk_pixbuf_save(pb, path, "png", NULL, NULL);
    g_object_unref(pb);
    g_free(path);
}

static const gchar* const PAGE_SIDE_TEXTS[] = {"Hello", "two\nlines", "é à ü", "[ ] task", "# Title", ""};

/* A random block added to doc */
static inline CanvasBlock* page_side_block(CanvasDoc* doc) {
    gint kind = gtk_side_pick(10);
    gint x = gtk_side_pick(500), y = gtk_side_pick(400);
    CanvasBlock* b;
    if (kind <= 2) {
        b = canvas_doc_add_text(doc, x, y, 80 + gtk_side_pick(160), GTK_SIDE_SOME(PAGE_SIDE_TEXTS));
        if (gtk_side_pick(3) == 0) canvas_block_add_run(b, 0, 3, (guint)(1 + gtk_side_pick(255)));
    } else if (kind == 3) {
        b = canvas_doc_add_image(doc, x, y, 40 + gtk_side_pick(120), 40 + gtk_side_pick(90), "media/0001.png");
    } else if (kind == 4) {
        b = canvas_doc_add_table(doc, x, y, 1 + gtk_side_pick(3), 1 + gtk_side_pick(3));
        canvas_table_set_cell(b, 0, 0, "cell");
    } else {
        CanvasShapeType type = (CanvasShapeType)gtk_side_pick(7);
        b = canvas_doc_add_shape(doc, x, y, 20 + gtk_side_pick(160), 20 + gtk_side_pick(120), type);
        b->rough = gtk_side_pick(2);
        b->fill_style = (CanvasFillStyle)gtk_side_pick(3);
        if (type == CANVAS_SHAPE_LINE || type == CANVAS_SHAPE_ARROW || type == CANVAS_SHAPE_FREEHAND) {
            gint n = 2 + gtk_side_pick(3);
            for (gint i = 0; i < n; i++) {
                CanvasPoint p = {gtk_side_pick(b->w + 1), gtk_side_pick(b->h + 1)};
                g_array_append_val(b->points, p);
            }
        } else if (gtk_side_pick(3) == 0) {
            g_free(b->text);
            b->text = g_strdup("label");
        }
        if (gtk_side_pick(4) == 0 && type <= CANVAS_SHAPE_DIAMOND) b->angle = gtk_side_pick(360);
    }
    b->locked = gtk_side_pick(8) == 0;
    b->group = gtk_side_pick(4) == 0 ? 1 + gtk_side_pick(2) : 0;
    return b;
}

/* A note with n random blocks at dir (what a run before left there
 * removed first: the media files are numbered after those found) */
static inline void page_side_note(const gchar* dir, gint n) {
    gtk_side_remove_tree(dir);
    g_mkdir_with_parents(dir, 0755);
    page_side_picture(dir, "media/0001.png", 10 + gtk_side_pick(60), 10 + gtk_side_pick(60));
    CanvasDoc* doc = canvas_doc_new();
    for (gint i = 0; i < n; i++) page_side_block(doc);
    canvas_doc_save(doc, dir, NULL);
    canvas_doc_free(doc);
}

typedef GtkWidget* (*PageSideOpen)(AppData* app, const gchar* dir, const gchar* title);

/* The world of a round: the window, the notebook, the note opened with
 * open (NULL: canvas_view_open()) */
static inline void page_side_open_with(PageSide* w, guint round, gint blocks, PageSideOpen open) {
    if (page_side_log == NULL) page_side_log = g_string_new(NULL);
    w->dir = g_strdup_printf("%s/canvas-%d-%u", gtk_side_dir, gtk_side_me, round);
    w->dir2 = g_strdup_printf("%s/canvas-%d-%u-other", gtk_side_dir, gtk_side_me, round);
    page_side_note(w->dir, blocks);
    page_side_note(w->dir2, 1 + gtk_side_pick(3));
    w->app = g_new0(AppData, 1);
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 820, 640);
    w->app->window = GTK_WINDOW(w->win);
    w->app->notebook = gtk_notebook_new();
    /* (the dialogs of the page, the Crop dialog, on the window's overlay) */
    gtk_window_set_child(GTK_WINDOW(w->win), app_dialog_window_overlay_new(w->app->notebook));
    gtk_window_present(GTK_WINDOW(w->win));
    GtkWidget* root = (open != NULL ? open : canvas_view_open)(w->app, w->dir, "Note");
    w->page = root != NULL ? g_object_get_data(G_OBJECT(root), CANVAS_PAGE_KEY) : NULL;
    gtk_side_wait(w->win, 150);
}

static inline void page_side_open(PageSide* w, guint round, gint blocks) {
    page_side_open_with(w, round, blocks, NULL);
}

static inline void page_side_close(PageSide* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    gtk_side_wait(NULL, 30);
    if (w->app->canvas_pages != NULL) g_ptr_array_unref(w->app->canvas_pages);
    g_free(w->app);
    g_free(w->dir);
    g_free(w->dir2);
}

/* The items on the page surface, in drawing order */
static inline gint page_side_items(PageSide* w, CanvasItem** out, gint max) {
    gint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w->page->surface); c != NULL && n < max;
         c = gtk_widget_get_next_sibling(c)) {
        CanvasItem* it = canvas_item_of(c);
        if (it != NULL) out[n++] = it;
    }
    return n;
}

static inline gint page_side_index(PageSide* w, CanvasItem* it) {
    if (it == NULL) return -1;
    gint k = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w->page->surface); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        CanvasItem* x = canvas_item_of(c);
        if (x == it) return k;
        if (x != NULL) k++;
    }
    return 99;
}

/* The page: the document of its blocks, the selection, the focus, the
 * tool, the history's size, the flags; the note's files */
static inline void page_side_state(PageSide* w, GString* s) {
    CanvasPage* p = w->page;
    if (p == NULL) {
        g_string_append(s, "no page\n");
        return;
    }
    CanvasDoc* doc = canvas_items_to_doc(p->surface);
    gchar* xml = canvas_doc_to_xml(doc);
    g_string_append_printf(s, "doc %s\n", xml);
    g_free(xml);
    canvas_doc_free(doc);
    g_string_append(s, "selection");
    for (guint i = 0; i < p->selection->len; i++) {
        g_string_append_printf(s, " %d", page_side_index(w, canvas_item_of(g_ptr_array_index(p->selection, i))));
    }
    GtkWidget* f = gtk_root_get_focus(GTK_ROOT(w->win));
    g_string_append_printf(s, "\nfocus %s of %d; tool %d dirty %d closed %d grid %d generation %u\n",
                           f != NULL ? G_OBJECT_TYPE_NAME(f) : "-", page_side_index(w, canvas_item_of(f)), p->tool,
                           p->dirty, p->closed, p->snap_grid, p->generation);
    g_string_append_printf(s, "log%s\n", page_side_log->str);
    g_string_truncate(page_side_log, 0);
}

static inline gchar* page_side_replace(const gchar* text, const gchar* what, const gchar* by) {
    gchar** parts = g_strsplit(text, what, -1);
    gchar* r = g_strjoinv(by, parts);
    g_strfreev(parts);
    return r;
}

/* gtk_side_record() with the side's folder and number out of the state,
 * and GTK's debug message of each symbolic icon drawn dropped (as many as
 * frames) */
/* s without the messages that start with start (up to their "]") */
static inline gchar* page_side_drop(const gchar* s, const gchar* start) {
    GString* out = g_string_new(NULL);
    for (const gchar* at; (at = strstr(s, start)) != NULL;) {
        g_string_append_len(out, s, at - s);
        const gchar* end = strchr(at, ']');
        s = end != NULL ? end + 1 : at + strlen(at);
    }
    g_string_append(out, s);
    return g_string_free(out, FALSE);
}

/* The side's folder as <dir> and canvas-S-, in s (free it) */
static inline gchar* page_side_folders(const gchar* s) {
    gchar* a = page_side_replace(s, gtk_side_dir, "<dir>");
    gchar* side = g_strdup_printf("canvas-%d-", gtk_side_me);
    gchar* b = page_side_replace(a, side, "canvas-S-");
    g_free(side);
    g_free(a);
    return b;
}

static inline void page_side_record(const gchar* label, const gchar* state) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* quiet = page_side_replace(gtk_side_log->str, NOISE, "");
    /* GTK measuring a narrow text box: as many times as it lays out, which
     * depends on the timing */
    gchar* quieter = page_side_drop(quiet, "[log 16 Trying to measure GtkTextView ");
    gchar* log = page_side_folders(quieter);
    g_string_assign(gtk_side_log, log);
    g_free(log);
    g_free(quieter);
    g_free(quiet);
    gchar* b = page_side_folders(state);
    gtk_side_record(label, b);
    g_free(b);
}

/* Take the controllers [from, from + n) of w off it, counted in the order
 * they were added (gtk_widget_observe_controllers() lists the last added
 * first): those an attach of the module under test added on the page
 * (canvas_view_open() calls the plain names, the Rust ones), the side's
 * own attach then called in their place; n 0: up to the end */
static inline void page_side_remove_controllers(GtkWidget* w, guint from, guint n) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GPtrArray* found = g_ptr_array_new_with_free_func(g_object_unref);
    guint total = g_list_model_get_n_items(list);
    for (guint i = from; i < total && (n == 0 || i < from + n); i++) {
        g_ptr_array_add(found, g_list_model_get_item(list, total - 1 - i));
    }
    g_object_unref(list);
    for (guint i = 0; i < found->len; i++) gtk_widget_remove_controller(w, g_ptr_array_index(found, i));
    g_ptr_array_unref(found);
}

/* The controllers of w in the order they were added: their types, and
 * the button of gestures */
static inline void page_side_controllers(GtkWidget* w, GString* s) {
    GListModel* list = gtk_widget_observe_controllers(w);
    guint total = g_list_model_get_n_items(list);
    for (guint i = 0; i < total; i++) {
        GObject* c = g_list_model_get_item(list, total - 1 - i);
        g_string_append_printf(s, " %s", G_OBJECT_TYPE_NAME(c));
        if (GTK_IS_GESTURE_SINGLE(c)) g_string_append_printf(s, "/%u", gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)));
        g_string_append_printf(s, "/%d", gtk_event_controller_get_propagation_phase(GTK_EVENT_CONTROLLER(c)));
        g_object_unref(c);
    }
    g_object_unref(list);
}

static inline guint page_side_n_controllers(GtkWidget* w) {
    GListModel* list = gtk_widget_observe_controllers(w);
    guint n = g_list_model_get_n_items(list);
    g_object_unref(list);
    return n;
}

/* xdotool: the pointer to (x, y) of widget, then cmd ("click", "mousedown",
 * "mouseup") of button (none: a move only); then a wait */
static inline void page_side_pointer(GtkWidget* widget, GtkWidget* win, gdouble x, gdouble y, const gchar* cmd,
                                     const gchar* button) {
    gint wx = 0, wy = 0;
    if (!gtk_side_window_point(widget, x, y, &wx, &wy)) return;
    gchar* sx = g_strdup_printf("%d", MAX(wx, 0));
    gchar* sy = g_strdup_printf("%d", MAX(wy, 0));
    const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    gtk_side_xdotool(win, move);
    if (cmd != NULL) {
        const gchar* act[] = {cmd, button, NULL};
        gtk_side_xdotool(win, act);
    }
    g_free(sx);
    g_free(sy);
    gtk_side_wait(win, 40);
}

/* The widgets of w with CSS class cls */
static inline gint page_side_count_class(GtkWidget* w, const gchar* cls) {
    gint n = gtk_widget_has_css_class(w, cls) ? 1 : 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        n += page_side_count_class(c, cls);
    }
    return n;
}

static inline void page_side_key(GtkWidget* win, const gchar* key) {
    const gchar* args[] = {"key", "--clearmodifiers", "--window", "%w", key, NULL};
    gtk_side_xdotool(win, args);
    gtk_side_wait(win, 40);
}

#endif /* CANVAS_PAGE_SIDE_H */

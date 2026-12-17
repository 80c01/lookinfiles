/* Shared by the differential tests of the Disk Usage views
 * (tools/rust_diff/diff_disk_usage_*.c, on the frame of gtk_side.h):
 *
 * - random trees of DiskNode built by hand, the same in both sides (drawn
 *   with gtk_side_pick()): folders a few levels deep (some with hundreds
 *   of entries, past what a view draws), files listed or summed up, sizes
 *   0, small, huge, names with dots, wide characters, the same name twice,
 *   unreadable folders, a size larger than the content, no arrays;
 * - the text of the tooltips set by gtk_tooltip_set_text() (link with
 *   EXTRA_LDFLAGS=-Wl,--wrap=gtk_tooltip_set_text): GtkTooltip has no
 *   getter;
 * - the gestures and key controllers of a widget, to emit their signals. */
#ifndef DISK_USAGE_SIDE_H
#define DISK_USAGE_SIDE_H

#include "core/disk_scan.h"
#include "gtk_side.h"

/* The text of the last gtk_tooltip_set_text() */
static GString* du_tooltip_text;

void __real_gtk_tooltip_set_text(GtkTooltip* tooltip, const gchar* text);
void __wrap_gtk_tooltip_set_text(GtkTooltip* tooltip, const gchar* text);
void __wrap_gtk_tooltip_set_text(GtkTooltip* tooltip, const gchar* text) {
    if (du_tooltip_text == NULL) du_tooltip_text = g_string_new(NULL);
    g_string_append_printf(du_tooltip_text, "[tooltip %s]", text != NULL ? text : "(null)");
    __real_gtk_tooltip_set_text(tooltip, text);
}

/* Ask w for its tooltip at (x, y): its answer and text, appended to s */
static inline void du_query_tooltip(GtkWidget* w, gint x, gint y, gboolean keyboard, GString* s) {
    if (du_tooltip_text == NULL) du_tooltip_text = g_string_new(NULL);
    g_string_truncate(du_tooltip_text, 0);
    GtkTooltip* tooltip = g_object_new(GTK_TYPE_TOOLTIP, NULL);
    gboolean shown = FALSE;
    g_signal_emit_by_name(w, "query-tooltip", x, y, keyboard, tooltip, &shown);
    g_object_unref(tooltip);
    g_string_append_printf(s, "query %d,%d: %d %s\n", x, y, shown, du_tooltip_text->str);
}

/* The controller of w of type (the n-th; for GtkGestureClick, of button
 * when button >= 0) */
static inline GtkEventController* du_controller(GtkWidget* w, GType type, gint button) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list) && found == NULL; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type) &&
            (button < 0 || !GTK_IS_GESTURE_SINGLE(c) || (gint)gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button)) {
            found = c;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* A click of n presses at (x, y) on w's GtkGestureClick of button */
static inline void du_press(GtkWidget* w, gint button, gint n, gdouble x, gdouble y) {
    GtkEventController* c = du_controller(w, GTK_TYPE_GESTURE_CLICK, button);
    if (c != NULL) g_signal_emit_by_name(c, "pressed", n, x, y);
}

/* A key on w's key controller (the first): handled or not */
static inline gboolean du_key(GtkWidget* w, guint keyval, GdkModifierType mods) {
    GtkEventController* c = du_controller(w, GTK_TYPE_EVENT_CONTROLLER_KEY, -1);
    gboolean handled = FALSE;
    if (c != NULL) g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
    return handled;
}

/* A tree drawn at random */

typedef struct {
    DiskNode* root;
    GPtrArray* nodes; /* every folder, the root first */
} DuTree;

static const gchar* const DU_NAMES[] = {"src", "build", ".git", "node_modules", "日本語", "a.tar.GZ", "notes.TXT", "x",
                                        "photo.jpg", "movie.MKV", "song.mp3", "lib.so", "main.c", "README", ".hidden",
                                        "a very long name of a folder that does not fit", "data.verylongextension",
                                        "pkg.zip", "doc.pdf", "src", "é.rs", "trailing.", "a,b*c?"};

static inline guint64 du_amount(void) {
    switch (gtk_side_pick(8)) {
    case 0: return 0;
    case 1: return (guint64)gtk_side_pick(2000);
    case 2: return (guint64)gtk_side_pick(1000000) * 1000;
    case 3: return (guint64)gtk_side_pick(1000) * 1000000000ULL;
    default: return (guint64)gtk_side_pick(1000000);
    }
}

static inline gchar* du_entry_name(const gchar* kind, gint i) {
    if (gtk_side_pick(5) == 0) return g_strdup(DU_NAMES[gtk_side_pick(G_N_ELEMENTS(DU_NAMES))]);
    static const gchar* const EXT[] = {"", ".c", ".png", ".mp4", ".flac", ".gz", ".exe", ".odt", ".py", ".JPG"};
    return g_strdup_printf("%s%d%s", kind, i, EXT[gtk_side_pick(G_N_ELEMENTS(EXT))]);
}

static gint du_cmp_node(gconstpointer a, gconstpointer b) {
    const DiskNode* x = *(DiskNode* const*)a;
    const DiskNode* y = *(DiskNode* const*)b;
    return x->size > y->size ? -1 : x->size < y->size ? 1 : 0;
}

static gint du_cmp_file(gconstpointer a, gconstpointer b) {
    const DiskFile* x = a;
    const DiskFile* y = b;
    return x->size > y->size ? -1 : x->size < y->size ? 1 : 0;
}

static inline DiskNode* du_node(DuTree* t, DiskNode* parent, gchar* name, gint depth) {
    DiskNode* n = g_new0(DiskNode, 1);
    n->name = name;
    n->parent = parent;
    g_ptr_array_add(t->nodes, n);
    gboolean many = gtk_side_pick(12) == 0;
    gint nk = depth >= 4 ? 0 : many ? 150 + gtk_side_pick(250) : gtk_side_pick(depth == 0 ? 8 : 5);
    gint nf = many ? 100 + gtk_side_pick(300) : gtk_side_pick(7);
    if (nk > 0 || gtk_side_pick(4) != 0) n->children = g_ptr_array_new();
    for (gint i = 0; i < nk; i++) {
        DiskNode* c = du_node(t, n, du_entry_name("dir", i), many ? 4 : depth + 1);
        g_ptr_array_add(n->children, c);
        n->size += c->size;
        n->disk += c->disk;
        n->n_files += c->n_files;
        n->n_dirs += 1 + c->n_dirs;
        n->mtime = MAX(n->mtime, c->mtime);
    }
    if (n->children != NULL) g_ptr_array_sort(n->children, du_cmp_node);
    if (nf > 0 || gtk_side_pick(3) != 0) n->files = g_array_new(FALSE, TRUE, sizeof(DiskFile));
    guint64 listed = 0;
    for (gint i = 0; i < nf && n->files != NULL; i++) {
        DiskFile f = {du_entry_name("file", i), many ? (guint64)gtk_side_pick(5000) : du_amount(), 0,
                      1600000000 + gtk_side_pick(100000000)};
        f.disk = f.size + (guint64)gtk_side_pick(4096);
        g_array_append_val(n->files, f);
        listed += f.size;
        n->mtime = MAX(n->mtime, f.mtime);
    }
    if (n->files != NULL) g_array_sort(n->files, du_cmp_file);
    guint listed_n = n->files != NULL ? n->files->len : 0;
    n->files_count = listed_n + (gtk_side_pick(3) == 0 ? (guint64)gtk_side_pick(60) : 0);
    n->files_size = listed + (n->files_count > listed_n ? du_amount() : 0);
    n->size += n->files_size;
    n->disk += n->files_size + (guint64)gtk_side_pick(10000);
    n->n_files += n->files_count;
    if (gtk_side_pick(10) == 0) n->size += du_amount(); /* more than its entries */
    if (gtk_side_pick(15) == 0) n->size = 0;
    n->unreadable = gtk_side_pick(10) == 0;
    if (gtk_side_pick(12) == 0) n->mtime = 0;
    for (gint g = 0; g < DISK_SIZE_COUNT; g++) {
        if (gtk_side_pick(3) == 0) continue;
        n->sizes[g].count = (guint64)gtk_side_pick(500);
        n->sizes[g].size = du_amount();
    }
    for (gint a = 0; a < DISK_AGE_COUNT; a++) {
        if (gtk_side_pick(3) == 0) continue;
        n->ages[a].count = (guint64)gtk_side_pick(500);
        n->ages[a].size = du_amount();
    }
    return n;
}

static inline DuTree* du_tree_new(void) {
    DuTree* t = g_new0(DuTree, 1);
    t->nodes = g_ptr_array_new();
    static const gchar* const ROOTS[] = {"/data/root", "/", "/home/user/a folder", "/srv/日本"};
    t->root = du_node(t, NULL, g_strdup(ROOTS[gtk_side_pick(G_N_ELEMENTS(ROOTS))]), 0);
    return t;
}

/* A folder of the tree, or NULL at times */
static inline DiskNode* du_pick_node(DuTree* t, gboolean null_too) {
    if (null_too && gtk_side_pick(8) == 0) return NULL;
    if (gtk_side_pick(3) == 0) return t->root;
    return g_ptr_array_index(t->nodes, gtk_side_pick((gint)t->nodes->len));
}

/* A name of an entry of node, or another (NULL at times) */
static inline const gchar* du_pick_name(DiskNode* node) {
    if (gtk_side_pick(8) == 0) return NULL;
    if (node != NULL && gtk_side_pick(4) != 0) {
        guint nk = node->children != NULL ? node->children->len : 0;
        guint nf = node->files != NULL ? node->files->len : 0;
        if (nk + nf > 0) {
            guint i = (guint)gtk_side_pick((gint)MIN(nk + nf, 12));
            if (i < nk) return ((DiskNode*)g_ptr_array_index(node->children, i))->name;
            if (i - nk < nf) return g_array_index(node->files, DiskFile, i - nk).name;
        }
    }
    return DU_NAMES[gtk_side_pick(G_N_ELEMENTS(DU_NAMES))];
}

/* The tree is kept until the process ends (a view may still point into
 * it until the window is gone) */

#endif /* DISK_USAGE_SIDE_H */

/* Differential test of preview_folding (tools/rust_difftest.sh
 * src/preview/preview_folding.c), on the frame of gtk_side.h.
 *
 * Each round: an AppData with a text view (a left gutter and margins as the
 * viewer's half the rounds) in a scrolled window in a window,
 * APP_EVENT_PREVIEW_STALE counted. Random JSON-like trees (a few blocks,
 * or many with many members: taller than the view) are shown as the
 * viewer does: built with preview_folding_state() of their file (each
 * block folded as preview_fold_is_folded() says), the text in the buffer,
 * PREVIEW_FOLD_AUTO meaning level 2 or all open (a round's builder), the
 * file set in preview_state at times only, preview_folding_shown()
 * with the fold points (a NULL doc, no points, a NULL path at times), each
 * block's first line with a twisty or, at times, none, some member lines
 * starting with a twisty of the text, a tag of the viewer made after the
 * marks' at times. Steps: a new tree
 * shown (its path among two), the same tree shown again, the shown file
 * changed, the cursor moved (by the buffer), the view scrolled, a key
 * (Tab, KP_Tab, Shift+Tab, ISO_Left_Tab, with Ctrl or Alt, other keys;
 * up to 4 times in a row), a
 * click on a line's start, on its twisty, past it, or outside the text,
 * the view's buffer replaced, free; after a step that asked for a rebuild,
 * the tree mostly built again at once. Compared after each step: the
 * results, the buffer's text with its tags (the block and cursor line
 * marks), the cursor and whether its line is in the view, the
 * events counted, preview_folding_state() of both paths and NULL (level,
 * blocks toggled), preview_folding_restoring() of both, whether a handler of
 * the AppData is on the buffer, messages.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/preview_folding.h"
#include "preview/preview_state.h"
#include "core/app_events.h"
#include "gtk_side.h"
#include "text_dump.h"

PreviewFold* c_preview_folding_state(AppData* app, const gchar* path);
void c_preview_folding_shown(AppData* app, const PreviewDoc* doc, const gchar* path);
gboolean c_preview_folding_restoring(AppData* app, const gchar* path);
gboolean c_preview_folding_key(AppData* app, guint keyval, GdkModifierType state);
gboolean c_preview_folding_click(AppData* app, gdouble x, gdouble y);
void c_preview_folding_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const PATHS[] = { "/tmp/a.json", "/tmp/b.yaml" };

/* A block of the tree shown: its id and members (blocks or NULL: a key) */
typedef struct Block {
    gchar* id;
    GPtrArray* members;
    gint value;
} Block;

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* sw;
    gint events;
    GPtrArray* tree; /* top blocks of the tree last shown, NULL: none */
    const gchar* path;
    gboolean marks;
    gint auto_level; /* PREVIEW_FOLD_AUTO resolved by this round's builder */
} World;

static void block_free(gpointer data) {
    Block* b = data;
    if (b == NULL) return;
    g_free(b->id);
    g_ptr_array_unref(b->members);
    g_free(b);
}

static Block* block_new(gint depth, gint* serial, gboolean many) {
    Block* b = g_new0(Block, 1);
    b->id = g_strdup_printf("b%d", (*serial)++);
    b->members = g_ptr_array_new_with_free_func(block_free);
    b->value = gtk_side_pick(1000);
    gint members = many ? 2 + gtk_side_pick(5) : gtk_side_pick(4);
    for (gint m = 0; m < members; m++) {
        g_ptr_array_add(b->members, depth < 3 && gtk_side_pick(3) == 0 ? block_new(depth + 1, serial, many) : NULL);
    }
    return b;
}

/* The block's lines appended to text as the viewer builds them with this
 * fold state, its fold point added to doc */
static void render_block(GString* text, PreviewDoc* doc, const Block* b, gint depth, const PreviewFold* fold,
                         gint level, gboolean marks) {
    gint start = (gint)g_utf8_strlen(text->str, -1);
    gboolean folded = preview_fold_is_folded(fold, b->id, depth, level);
    for (gint i = 0; i < depth; i++) g_string_append(text, "  ");
    if (marks) g_string_append(text, folded ? PREVIEW_FOLD_MARK_CLOSED " " : PREVIEW_FOLD_MARK_OPEN " ");
    g_string_append_printf(text, "\"%s\": {\n", b->id);
    if (!folded) {
        for (guint m = 0; m < b->members->len; m++) {
            const Block* c = g_ptr_array_index(b->members, m);
            if (c != NULL) {
                render_block(text, doc, c, depth + 1, fold, level, marks);
            } else {
                for (gint i = 0; i <= depth; i++) g_string_append(text, "  ");
                if ((b->value + (gint)m) % 5 == 0) {
                    /* A twisty in the text: not a block's */
                    g_string_append_printf(text, "%s k%u,\n", m % 2 ? PREVIEW_FOLD_MARK_OPEN : PREVIEW_FOLD_MARK_CLOSED, m);
                } else {
                    g_string_append_printf(text, "\"k%u\": %d,\n", m, b->value + (gint)m);
                }
            }
        }
    }
    for (gint i = 0; i < depth; i++) g_string_append(text, "  ");
    g_string_append(text, "}\n");
    gint end = (gint)g_utf8_strlen(text->str, -1) - 1;
    preview_doc_add_fold(doc, start, end, b->id, folded);
}

/* The tree shown again with the fold state of its file, as the viewer does
 * on APP_EVENT_PREVIEW_STALE */
static void render(World* w, gboolean null_doc) {
    PreviewFold* fold = w->path != NULL ? CALL(preview_folding_state)(w->app, w->path) : NULL;
    gint level = fold == NULL || fold->level == PREVIEW_FOLD_AUTO ? w->auto_level : fold->level;
    GString* text = g_string_new("header line\n");
    PreviewDoc* doc = preview_doc_new();
    for (guint k = 0; k < w->tree->len; k++) {
        render_block(text, doc, g_ptr_array_index(w->tree, k), 0, fold, level, w->marks);
    }
    gtk_text_buffer_set_text(w->app->buffer, text->str, -1);
    if (gtk_side_pick(2)) {
        /* A tag of the viewer made after the marks' */
        gchar* name = g_strdup_printf("viewer%d", gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(w->app->buffer)));
        gtk_text_buffer_create_tag(w->app->buffer, name, "weight", PANGO_WEIGHT_BOLD, NULL);
        g_free(name);
    }
    CALL(preview_folding_shown)(w->app, null_doc ? NULL : doc, w->path);
    if (fold != NULL) preview_fold_free(fold);
    preview_doc_free(doc);
    g_string_free(text, TRUE);
}

static void on_stale(AppData* app) {
    World* w = g_object_get_data(G_OBJECT(app->text_view), "world");
    w->events++;
}

static gchar* fold_dump(AppData* app, const gchar* path) {
    PreviewFold* fold = CALL(preview_folding_state)(app, path);
    if (fold == NULL) return g_strdup("none");
    GList* keys = g_list_sort(g_hash_table_get_keys(fold->toggled), (GCompareFunc)g_strcmp0);
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "level %d [", fold->level);
    for (GList* l = keys; l != NULL; l = l->next) g_string_append_printf(s, " %s", (const gchar*)l->data);
    g_string_append(s, " ]");
    g_list_free(keys);
    preview_fold_free(fold);
    return g_string_free(s, FALSE);
}

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    text_dump_text(s, w->app->buffer);
    text_dump_tags(s, w->app->buffer);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(w->app->buffer, &it, gtk_text_buffer_get_insert(w->app->buffer));
    gchar* a = fold_dump(w->app, PATHS[0]);
    gchar* b = fold_dump(w->app, PATHS[1]);
    gchar* n = fold_dump(w->app, NULL);
    /* The cursor's line in the view: -1 above, 0 in it, 1 below */
    GdkRectangle visible, line;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(w->app->text_view), &visible);
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(w->app->text_view), &it, &line);
    gint quarter = visible.height <= 0             ? -2
                 : line.y + line.height <= visible.y ? -1
                 : line.y >= visible.y + visible.height ? 1
                                                    : 0;
    /* Whether this AppData follows the buffer's cursor (a handler on it) */
    gboolean followed = g_signal_handler_find(w->app->buffer, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, w->app) != 0;
    g_string_append_printf(s, "followed %d cursor %d at %d events %d fold a %s b %s null %s restoring %d %d\n", followed,
                           gtk_text_iter_get_offset(&it), quarter, w->events, a, b, n,
                           CALL(preview_folding_restoring)(w->app, PATHS[0]),
                           CALL(preview_folding_restoring)(w->app, PATHS[1]));
    g_free(n);
    g_free(a);
    g_free(b);
    return g_string_free(s, FALSE);
}

/* Widget coordinates of the character at offset (its middle when mid) */
static void point_of(World* w, gint offset, gint dx, gdouble* x, gdouble* y) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(w->app->buffer, &it, offset);
    GdkRectangle r;
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(w->app->text_view), &it, &r);
    gint wx, wy;
    gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(w->app->text_view), GTK_TEXT_WINDOW_WIDGET, r.x + dx,
                                          r.y + r.height / 2, &wx, &wy);
    *x = wx + 0.5;
    *y = wy + 0.5;
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = { 0 };
        w.app = g_new0(AppData, 1);
        w.auto_level = gtk_side_pick(2) ? 2 : PREVIEW_FOLD_OPEN;
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 500, 300);
        w.app->text_view = gtk_text_view_new();
        g_object_set_data(G_OBJECT(w.app->text_view), "world", &w);
        w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.app->text_view));
        if (gtk_side_pick(2)) {
            /* Margins as the viewer's: widget and text coordinates differ */
            gtk_text_view_set_left_margin(GTK_TEXT_VIEW(w.app->text_view), 24);
            gtk_text_view_set_top_margin(GTK_TEXT_VIEW(w.app->text_view), 16);
            GtkWidget* gutter = gtk_label_new("gutter");
            gtk_widget_set_size_request(gutter, 50, -1);
            gtk_text_view_set_gutter(GTK_TEXT_VIEW(w.app->text_view), GTK_TEXT_WINDOW_LEFT, gutter);
        }
        w.sw = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.sw), w.app->text_view);
        gtk_window_set_child(GTK_WINDOW(w.win), w.sw);
        gtk_window_present(GTK_WINDOW(w.win));
        app_events_subscribe(w.app, APP_EVENT_PREVIEW_STALE, on_stale);
        gtk_side_set_state(state, &w);
        gtk_side_wait(w.win, 30);
        gint steps = 3 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(14);
            gint events = w.events;
            if (what < 3) {
                /* A new tree shown, as the viewer does */
                if (w.tree != NULL) g_ptr_array_unref(w.tree);
                w.tree = g_ptr_array_new_with_free_func(block_free);
                gint serial = 0;
                gboolean many = gtk_side_pick(3) == 0;
                w.marks = gtk_side_pick(5) > 0;
                gint blocks = many ? 4 + gtk_side_pick(8) : gtk_side_pick(4);
                for (gint k = 0; k < blocks; k++) g_ptr_array_add(w.tree, block_new(0, &serial, many));
                w.path = gtk_side_pick(10) == 0 ? NULL : PATHS[gtk_side_pick(2)];
                gboolean null_doc = gtk_side_pick(10) == 0;
                if (gtk_side_pick(8) > 0) preview_state_set_file(w.app, w.path, "name");
                g_string_append_printf(s, "show %s blocks %d marks %d%s\n", w.path ? w.path : "NULL", blocks, w.marks,
                                       null_doc ? " NULL doc" : "");
                render(&w, null_doc);
            } else if ((what == 11 || what == 12) && w.tree != NULL) {
                g_string_append(s, "shown again\n");
                render(&w, FALSE);
            } else if (what == 3) {
                const gchar* path = gtk_side_pick(2) ? w.path : gtk_side_pick(4) == 0 ? NULL : PATHS[gtk_side_pick(2)];
                preview_state_set_file(w.app, path, "name");
                g_string_append_printf(s, "file %s\n", path ? path : "NULL");
            } else if (what == 4) {
                gint offset = gtk_side_pick(gtk_text_buffer_get_char_count(w.app->buffer) + 1);
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_offset(w.app->buffer, &it, offset);
                gtk_text_buffer_place_cursor(w.app->buffer, &it);
                g_string_append_printf(s, "cursor %d\n", offset);
            } else if (what < 8) {
                static const guint KEYS[] = { GDK_KEY_Tab, GDK_KEY_Tab, GDK_KEY_KP_Tab, GDK_KEY_ISO_Left_Tab, GDK_KEY_ISO_Left_Tab,
                                              GDK_KEY_a };
                static const GdkModifierType MODS[] = { 0, 0, 0, GDK_SHIFT_MASK, GDK_SHIFT_MASK, GDK_CONTROL_MASK,
                                                        GDK_ALT_MASK };
                gint lines = gtk_text_buffer_get_line_count(w.app->buffer);
                if (lines > 1 && gtk_side_pick(3) > 0) {
                    /* On a line of a block, at its start or within it */
                    GtkTextIter it;
                    gtk_text_buffer_get_iter_at_line(w.app->buffer, &it, 1 + gtk_side_pick(lines - 1));
                    if (gtk_side_pick(2)) gtk_text_iter_forward_chars(&it, gtk_side_pick(6));
                    gtk_text_buffer_place_cursor(w.app->buffer, &it);
                    g_string_append_printf(s, "cursor %d, ", gtk_text_iter_get_offset(&it));
                }
                guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mod = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                gint times = gtk_side_pick(3) == 0 ? 2 + gtk_side_pick(3) : 1;
                for (gint t = 0; t < times; t++) {
                    gboolean r = CALL(preview_folding_key)(w.app, key, mod);
                    g_string_append_printf(s, "key %x %x: %d\n", key, mod, r);
                }
            } else if (what < 10) {
                /* A click on a line's start, its twisty, past it, outside */
                gtk_side_settle(w.win); /* the lines laid out */
                gint lines = gtk_text_buffer_get_line_count(w.app->buffer);
                GtkTextIter it;
                gint pick = gtk_side_pick(lines);
                if (gtk_side_pick(3) > 0) {
                    /* Mostly a line whose text starts with a twisty */
                    GArray* marked = g_array_new(FALSE, FALSE, sizeof(gint));
                    for (gint l = 0; l < lines; l++) {
                        GtkTextIter t;
                        gtk_text_buffer_get_iter_at_line(w.app->buffer, &t, l);
                        while (gtk_text_iter_get_char(&t) == ' ') gtk_text_iter_forward_char(&t);
                        gunichar c = gtk_text_iter_get_char(&t);
                        if (c == 0x25BE || c == 0x25B8) g_array_append_val(marked, l);
                    }
                    if (marked->len > 0) pick = g_array_index(marked, gint, gtk_side_pick((gint)marked->len));
                    g_array_free(marked, TRUE);
                }
                gtk_text_buffer_get_iter_at_line(w.app->buffer, &it, pick);
                gint off = gtk_text_iter_get_offset(&it);
                if (gtk_side_pick(4) > 0) {
                    /* The line brought into the view (its place known) */
                    gtk_text_view_scroll_to_iter(GTK_TEXT_VIEW(w.app->text_view), &it, 0.0, FALSE, 0.0, 0.0);
                    gtk_side_settle(w.win);
                    gtk_text_buffer_get_iter_at_offset(w.app->buffer, &it, off);
                }
                /* Past the indentation: on the twisty, if any */
                GtkTextIter t = it;
                while (gtk_text_iter_get_char(&t) == ' ') gtk_text_iter_forward_char(&t);
                static const gint WHERE[] = { 0, 1, 1, 1, 2, 3 };
                gint where = WHERE[gtk_side_pick(G_N_ELEMENTS(WHERE))];
                gdouble x, y;
                if (where == 0) point_of(&w, off, 1, &x, &y);
                else if (where == 1) point_of(&w, gtk_text_iter_get_offset(&t), 2, &x, &y);
                else if (where == 2) point_of(&w, gtk_text_iter_get_offset(&t) + 3, 1, &x, &y);
                else {
                    x = 400;
                    y = 290;
                }
                GtkTextIter le = it;
                if (!gtk_text_iter_ends_line(&le)) gtk_text_iter_forward_to_line_end(&le);
                gchar* lt = gtk_text_iter_get_text(&it, &le);
                gboolean r = CALL(preview_folding_click)(w.app, x, y);
                g_string_append_printf(s, "click line at %d [%s] where %d: %d\n", off, lt, where, r);
                g_free(lt);
            } else if (what == 10) {
                if (gtk_side_pick(2)) {
                    GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w.sw));
                    gtk_adjustment_set_value(v, gtk_adjustment_get_upper(v) * gtk_side_pick(4) / 4);
                    g_string_append(s, "scrolled\n");
                } else {
                    GtkTextBuffer* b = gtk_text_buffer_new(NULL);
                    gtk_text_view_set_buffer(GTK_TEXT_VIEW(w.app->text_view), b);
                    g_object_unref(b);
                    w.app->buffer = b;
                    g_string_append(s, "buffer replaced\n");
                }
            } else if (what == 13 || (what >= 11 && gtk_side_pick(2))) {
                g_string_append(s, "free\n");
                CALL(preview_folding_free)(w.app);
            }
            if (w.events != events && w.tree != NULL && gtk_side_pick(4) > 0) {
                /* The viewer builds again at once */
                gtk_side_settle(w.win);
                g_string_append(s, "built again\n");
                render(&w, FALSE);
            }
            gtk_side_settle(w.win);
            gchar* st = state(&w);
            g_string_append(s, st);
            g_free(st);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        gtk_side_set_state(NULL, NULL);
        CALL(preview_folding_free)(w.app);
        if (w.tree != NULL) g_ptr_array_unref(w.tree);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 10);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "preview_folding", run);
}

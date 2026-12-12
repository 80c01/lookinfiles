/* Differential test of preview_sync (tools/rust_difftest.sh
 * src/preview/preview_sync.c), on the frame of gtk_side.h.
 *
 * Each round: an AppData with its window (app->window), the preview's text
 * view in a scrolled window, and an editor tab (or two, sharing a buffer,
 * one passive) of a file in app->editors, its view in a scrolled window
 * beside the preview (none at times); preview_state names a file (one of
 * two, or none) and a page. Steps as the viewer and the editor make them:
 * a preview built (preview_sync_loading(), the buffer's text replaced by
 * one of three documents, many lines or few, as text lines from a first
 * line (preview_sync_text_lines()) or as a rendered document with source
 * lines (an MdOut), or neither, then preview_sync_showing() with keep or
 * not), preview_sync_goto_line() (a path or NULL, a line or -1), the
 * preview scrolled, the editor's cursor moved, the focus given to the
 * editor, the preview or nothing, last_focused_editor set, preview_state
 * changed (file, page), the editor tabs taken out of app->editors, the
 * preview's view unmapped (hidden), preview_sync_free(). Compared after
 * each step, once the view is still: the preview's scroll (vertical,
 * horizontal), the sync mark's offset, the editor's cursor, messages.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/preview_sync.h"
#include "preview/preview_state.h"
#include "gtk_side.h"

void c_preview_sync_goto_line(AppData* app, const gchar* path, gint line);
void c_preview_sync_loading(AppData* app, const gchar* path);
void c_preview_sync_showing(AppData* app, const gchar* path, const MdOut* md, gboolean keep);
void c_preview_sync_text_lines(AppData* app, gint first_line);
void c_preview_sync_free(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const PATHS[] = { "/tmp/a.md", "/tmp/b.txt" };

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* preview_sw;
    EditorTab* tabs[2];
    GtkTextBuffer* ebuf;
    GList* editors; /* the tabs, put in app->editors or not */
    gboolean laid_out; /* the last build waited for the lines' heights */
    gboolean editing;  /* the next build: the editor's file, kept */
} World;

static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    /* Hidden: its scroll waits for the next layout (when, a matter of
     * timing), not compared */
    gboolean mapped = gtk_widget_get_mapped(w->app->text_view);
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w->app->text_view));
    GtkAdjustment* h = gtk_scrollable_get_hadjustment(GTK_SCROLLABLE(w->app->text_view));
    /* A long document built at once: the lines far from the view keep
     * estimated heights a while after the sync stopped placing the view,
     * so the value moves by a line or two from run to run (the C alone):
     * only whether the mark is in sight is compared then */
    gboolean is_long = gtk_adjustment_get_upper(v) > 2500 && !w->laid_out;
    if (mapped && !is_long) {
        g_string_append_printf(s, "v %.0f / %.0f h %.0f", gtk_adjustment_get_value(v), gtk_adjustment_get_upper(v),
                               gtk_adjustment_get_value(h));
    } else if (mapped) {
        g_string_append_printf(s, "v at %s h %.0f", gtk_adjustment_get_value(v) > 0 ? "some line" : "top",
                               gtk_adjustment_get_value(h));
    }
    GtkTextMark* mark = gtk_text_buffer_get_mark(w->app->buffer, "preview-sync");
    if (mark != NULL && mapped) {
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_mark(w->app->buffer, &it, mark);
        g_string_append_printf(s, " mark %d", gtk_text_iter_get_offset(&it));
        if (is_long) {
            GdkRectangle vis, loc;
            gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(w->app->text_view), &vis);
            gtk_text_view_get_iter_location(GTK_TEXT_VIEW(w->app->text_view), &it, &loc);
            g_string_append_printf(s, " in sight %d", loc.y + loc.height > vis.y && loc.y < vis.y + vis.height);
        }
    }
    if (w->ebuf != NULL) {
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_mark(w->ebuf, &it, gtk_text_buffer_get_insert(w->ebuf));
        g_string_append_printf(s, " editor cursor %d focus %d%d state %s", gtk_text_iter_get_line(&it),
                               w->tabs[0] != NULL && gtk_widget_has_focus(w->tabs[0]->view),
                               w->tabs[1] != NULL && gtk_widget_has_focus(w->tabs[1]->view),
                               preview_state_path(w->app) != NULL ? preview_state_path(w->app) : "NULL");
    }
    g_string_append_printf(s, " mapped %d\n", gtk_widget_get_mapped(w->app->text_view));
    return g_string_free(s, FALSE);
}

/* Until the sync no longer keeps the view on a line (its handler of the
 * frame clock's "layout" gone, 3 s at most; not while the view is hidden:
 * its ticks wait): a scroll made meanwhile would be undone or not at
 * random */
static void wait_settled(World* w) {
    GdkFrameClock* clock = gtk_widget_get_frame_clock(w->app->text_view);
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while (clock != NULL && gtk_widget_get_mapped(w->app->text_view) && g_get_monotonic_time() < end &&
           g_signal_handler_find(clock, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, w->app) != 0) {
        gtk_side_wait(w->win, 20);
    }
}

/* A document of n lines (a few long ones, wider than the view) */
static gchar* lines_text(gint n, gint seed) {
    GString* t = g_string_new(NULL);
    for (gint i = 0; i < n; i++) {
        g_string_append_printf(t, "line %d of %d", i, seed);
        if ((i + seed) % 7 == 0) {
            for (gint k = 0; k < 30; k++) g_string_append(t, " long words");
        }
        if ((i + seed) % 5 == 0) g_string_append(t, "\nwrapped part");
        g_string_append_c(t, '\n');
    }
    return g_string_free(t, FALSE);
}

/* Until the view has laid out every line of its new text (the height of
 * the document still for a few checks), 3 s at most */
static void wait_laid_out(World* w) {
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w->app->text_view));
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    gdouble last = -1;
    gint same = 0;
    while (same < 4 && gtk_widget_get_mapped(w->app->text_view) && g_get_monotonic_time() < end) {
        gtk_side_wait(w->win, 30);
        gdouble upper = gtk_adjustment_get_upper(v);
        same = upper == last ? same + 1 : 0;
        last = upper;
    }
}

/* The preview built again, as the viewer does (at times the text laid out
 * before it is shown: the heights known, the places exact); lines: a long
 * document with lines (rendered or text lines) */
static void build_doc(World* w, const gchar* path, gboolean lines) {
    CALL(preview_sync_loading)(w->app, path);
    static const gint SIZES[] = { 3, 40, 120 };
    gint n = lines ? 120 : SIZES[gtk_side_pick(3)];
    gint seed = gtk_side_pick(3);
    gint kind = gtk_side_pick(lines ? 2 : 3);
    MdOut* md = NULL;
    gboolean keep = gtk_side_pick(4) != 0 || w->editing;
    w->laid_out = gtk_side_pick(3) != 0;
    if (kind == 0) {
        /* Rendered: a source line every few output lines */
        md = md_out_new();
        gint src = gtk_side_pick(3);
        for (gint i = 0; i < n; i++) {
            if (i % 3 == 0) md_out_mark_source(md, src);
            src += 1 + gtk_side_pick(3);
            gchar* line = g_strdup_printf("para %d of %d%s\n", i, seed,
                                          (i + seed) % 6 == 0 ? " with more words to make it wrap in the view, more words" : "");
            md_out_append(md, line, -1);
            g_free(line);
        }
        gtk_text_buffer_set_text(w->app->buffer, md->text->str, -1);
        if (w->laid_out) wait_laid_out(w);
    } else {
        gchar* text = lines_text(n, seed);
        gint first = kind == 1 ? gtk_side_pick(3) : -1;
        gchar* full = first > 0 ? g_strdup_printf("%s%s", first == 1 ? "header\n" : "header\nmore\n", text) : g_strdup(text);
        gtk_text_buffer_set_text(w->app->buffer, full, -1);
        if (w->laid_out) wait_laid_out(w);
        g_free(full);
        g_free(text);
        if (first >= 0 && gtk_side_pick(4) == 0) CALL(preview_sync_text_lines)(w->app, first); /* reset by showing */
        CALL(preview_sync_showing)(w->app, path, md, keep);
        if (first >= 0) CALL(preview_sync_text_lines)(w->app, first);
        return;
    }
    CALL(preview_sync_showing)(w->app, path, md, keep);
    if (md != NULL && gtk_side_pick(4) == 0) CALL(preview_sync_text_lines)(w->app, 0);
    if (md != NULL) md_out_free(md);
}

static void build(World* w, const gchar* path) {
    build_doc(w, path, FALSE);
}

static EditorTab* tab_new(GtkTextBuffer* buffer, const gchar* path, gboolean passive) {
    EditorTab* t = g_new0(EditorTab, 1);
    t->buffer = buffer;
    t->path = g_strdup(path);
    t->view = gtk_text_view_new_with_buffer(buffer);
    t->view_passive = passive;
    return t;
}

static void run(guint rounds) {
    for (guint r = 0; r < rounds; r++) {
        World w = { 0 };
        w.app = g_new0(AppData, 1);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 600, 400);
        w.app->window = GTK_WINDOW(w.win);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        GtkWidget* view = gtk_text_view_new();
        if (gtk_side_pick(2)) gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(view), GTK_WRAP_WORD_CHAR);
        if (gtk_side_pick(2)) gtk_text_view_set_top_margin(GTK_TEXT_VIEW(view), 12);
        w.app->text_view = view;
        w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
        w.preview_sw = gtk_scrolled_window_new();
        gtk_widget_set_hexpand(w.preview_sw, TRUE);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.preview_sw), view);
        gtk_box_append(GTK_BOX(box), w.preview_sw);
        const gchar* epath = PATHS[gtk_side_pick(4) == 0];
        if (gtk_side_pick(4) != 0) {
            w.ebuf = gtk_text_buffer_new(NULL);
            gchar* etext = lines_text(150, 0);
            gtk_text_buffer_set_text(w.ebuf, etext, -1);
            g_free(etext);
            gint ntabs = 1 + gtk_side_pick(2);
            for (gint i = 0; i < ntabs; i++) {
                w.tabs[i] = tab_new(w.ebuf, epath, i == 0 && ntabs == 2 && gtk_side_pick(2));
                GtkWidget* sw = gtk_scrolled_window_new();
                gtk_widget_set_hexpand(sw, TRUE);
                gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), w.tabs[i]->view);
                gtk_box_append(GTK_BOX(box), sw);
                w.editors = g_list_append(w.editors, w.tabs[i]);
            }
            if (gtk_side_pick(4) != 0) w.app->editors = w.editors;
        }
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state, &w);
        if (gtk_side_pick(4) != 0) preview_state_set_file(w.app, gtk_side_pick(4) ? epath : GTK_SIDE_SOME(PATHS), "f");
        gtk_side_settle(w.win);
        gboolean freed = FALSE;
        const gchar* last = NULL; /* the path last built (one of PATHS) */
        guint steps = 3 + gtk_side_pick(12);
        for (guint s = 0; s < steps && !freed; s++) {
            gint op = gtk_side_pick(20);
            gchar* what = NULL;
            if (op >= 4 && op < 8 && last != NULL) {
                /* The file shown again after a scroll (saved), or on a line
                 * asked for (the same file mostly) */
                gchar* first;
                if (op < 6) {
                    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(view));
                    gdouble max = gtk_adjustment_get_upper(v) - gtk_adjustment_get_page_size(v);
                    gdouble to = max > 0 ? (gdouble)(gint)(max * gtk_side_pick(11) / 10) : 0;
                    gtk_adjustment_set_value(v, to);
                    first = g_strdup_printf("scroll %.0f", to);
                } else {
                    gint line = gtk_side_pick(80) - 3;
                    const gchar* gp = gtk_side_pick(5) ? last : PATHS[last == PATHS[0]];
                    CALL(preview_sync_goto_line)(w.app, gp, line);
                    first = g_strdup_printf("goto %s %d", gp, line);
                }
                gtk_side_settle_for(w.win, 600);
                wait_settled(&w);
                gtk_side_wait(w.win, 60); /* the lines laid out where the view now is */
                build_doc(&w, last, gtk_side_pick(3) != 0);
                what = g_strdup_printf("%s, build %s", first, last);
                g_free(first);
            } else if (op < 8) {
                /* Mostly the file shown again (kept), or the editor's */
                const gchar* path = gtk_side_pick(10) == 0 ? NULL
                                    : last != NULL && gtk_side_pick(2) ? last
                                    : gtk_side_pick(3) == 0 ? GTK_SIDE_SOME(PATHS)
                                    : preview_state_path(w.app) != NULL ? preview_state_path(w.app) : epath;
                /* One of PATHS (the state's string may go) */
                if (path != NULL) path = g_strcmp0(path, PATHS[0]) == 0 ? PATHS[0] : PATHS[1];
                build(&w, path);
                last = path;
                what = g_strdup_printf("build %s", path != NULL ? path : "NULL");
            } else if (op == 8) {
                const gchar* path = gtk_side_pick(5) == 0 ? NULL : GTK_SIDE_SOME(PATHS);
                gint line = gtk_side_pick(60) - 5;
                CALL(preview_sync_goto_line)(w.app, path, line);
                what = g_strdup_printf("goto %s %d", path != NULL ? path : "NULL", line);
            } else if (op < 10) {
                /* Down, or sideways (the long lines) */
                gboolean side = gtk_side_pick(3) == 0;
                GtkAdjustment* v = side ? gtk_scrollable_get_hadjustment(GTK_SCROLLABLE(view))
                                        : gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(view));
                gdouble max = gtk_adjustment_get_upper(v) - gtk_adjustment_get_page_size(v);
                gdouble to = max > 0 ? (gdouble)(gint)(max * gtk_side_pick(11) / 10) : 0;
                gtk_adjustment_set_value(v, to);
                what = g_strdup_printf("scroll %s%.0f", side ? "sideways " : "", to);
            } else if (op < 13 && w.ebuf != NULL) {
                /* At times the editor's file shown first, the tab in
                 * app->editors, as when it is being edited */
                gboolean editing = gtk_side_pick(2) == 0;
                if (editing) {
                    w.app->editors = w.editors;
                    preview_state_set_file(w.app, epath, "f");
                    w.editing = TRUE;
                    build_doc(&w, epath, TRUE);
                    w.editing = FALSE;
                    last = epath;
                    gtk_side_settle_for(w.win, 600);
                    wait_settled(&w);
                }
                gint line = gtk_side_pick(150);
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_line(w.ebuf, &it, line);
                EditorTab* t = w.tabs[gtk_side_pick(w.tabs[1] != NULL ? 2 : 1)];
                if (gtk_side_pick(editing ? 4 : 2)) gtk_widget_grab_focus(t->view); /* typing there */
                gtk_text_buffer_place_cursor(w.ebuf, &it);
                gtk_text_view_scroll_to_mark(GTK_TEXT_VIEW(t->view), gtk_text_buffer_get_insert(w.ebuf), 0.0, TRUE, 0.0,
                                             gtk_side_pick(3) * 0.5);
                what = g_strdup_printf("%seditor cursor %d", editing ? "editing, " : "", line);
            } else if (op < 15) {
                gint who = gtk_side_pick(4);
                if (who < 2 && w.tabs[who] != NULL) {
                    gtk_widget_grab_focus(w.tabs[who]->view);
                } else if (who == 2) {
                    gtk_widget_grab_focus(view);
                } else {
                    gtk_window_set_focus(GTK_WINDOW(w.win), NULL);
                }
                what = g_strdup_printf("focus %d", who);
            } else if (op == 15) {
                w.app->last_focused_editor = gtk_side_pick(2) ? w.tabs[0] : NULL;
                what = g_strdup("last focused editor");
            } else if (op == 16) {
                if (gtk_side_pick(2)) {
                    const gchar* p = gtk_side_pick(4) == 0 ? NULL : GTK_SIDE_SOME(PATHS);
                    preview_state_set_file(w.app, p, "f");
                    what = g_strdup_printf("state %s", p != NULL ? p : "NULL");
                } else {
                    guint page = gtk_side_pick(3);
                    preview_state_set_page(w.app, page, 3);
                    what = g_strdup_printf("page %u", page);
                }
            } else if (op == 17) {
                w.app->editors = w.app->editors != NULL ? NULL : w.editors;
                what = g_strdup_printf("editors %d", w.app->editors != NULL);
            } else if (op == 18) {
                gtk_widget_set_visible(w.preview_sw, !gtk_widget_get_visible(w.preview_sw));
                what = g_strdup_printf("preview visible %d", gtk_widget_get_visible(w.preview_sw));
            } else {
                CALL(preview_sync_free)(w.app);
                freed = gtk_side_pick(4) == 0;
                what = g_strdup("free");
            }
            gtk_side_settle_for(w.win, 600);
            wait_settled(&w);
            gtk_side_settle_for(w.win, 600);
            gchar* label = g_strdup_printf("round %u step %u: %s", r, s, what);
            gchar* st = state(&w);
            gchar* full = g_strdup_printf("%s%s", st, gtk_side_logged());
            gtk_side_record(label, full);
            g_free(full);
            g_free(st);
            g_free(label);
            g_free(what);
        }
        CALL(preview_sync_free)(w.app);
        gtk_side_set_state(NULL, NULL);
        preview_state_free(w.app);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 10);
        for (gint i = 0; i < 2; i++) {
            if (w.tabs[i] != NULL) {
                g_free(w.tabs[i]->path);
                g_free(w.tabs[i]);
            }
        }
        g_list_free(w.editors);
        if (w.ebuf != NULL) g_object_unref(w.ebuf);
        g_free(w.app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "preview_sync", run);
}

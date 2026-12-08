/* Differential test of minimap (tools/rust_difftest.sh
 * src/widgets/minimap.c), on the frame of gtk_side.h (each side in a
 * process and an X server of its own; clicks, drags and the wheel through
 * XTest with xdotool).
 *
 * Each side has a git repository of its own, one committed file. Each
 * round: a window of random size, a text view in a scrolled window (wrap
 * mode at random) beside its minimap: the preview's (minimap_viewer_new() of
 * an AppData with a notebook whose first page is the Preview), or one of
 * minimap_new_for_view() with an extra condition at times; the text the
 * committed file's, changed, with a gutter comparing it to HEAD at times
 * (change marks). The text: lines of random lengths and words, tags with
 * a foreground colour, a paragraph background, a larger scale, invisible
 * text; images (textures) and widgets embedded; at times thousands of lines
 * (one bar per line), at times few (no minimap). Random steps: the view
 * scrolled; the window resized; text set, inserted, deleted; a tag's colour
 * changed; the buffer marked paged; every minimap turned off or on, this
 * one; the condition changed and the visibility checked; the Preview page
 * left and back; the render dropped; a click, a drag on the minimap, the
 * wheel over it. Compared after each step, once still: the minimap shown,
 * enabled, hidden (viewer), the scrolled window's vertical policy, the
 * view's adjustments, and the render of the minimap; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "widgets/minimap.h"
#include "widgets/diff_gutter.h"
#include "gtk_side.h"

GtkWidget* c_minimap_viewer_new(AppData* app);
gboolean c_minimap_viewer_is_hidden(AppData* app);
void c_minimap_viewer_set_enabled(AppData* app, gboolean enabled);
gboolean c_minimap_viewer_enabled(AppData* app);
void c_minimap_viewer_cache_clear(AppData* app);
void c_minimap_invalidate(AppData* app);
void c_minimap_update_visibility(AppData* app);
GtkWidget* c_minimap_new_for_view(GtkWidget* text_view, const gchar* who);
void c_minimap_view_set_shown_if(GtkWidget* minimap, MinimapShownIf shown_if, gpointer data);
void c_minimap_view_update_visibility(GtkWidget* minimap);
void c_minimap_view_cache_clear(GtkWidget* minimap);
void c_minimap_set_enabled(gboolean enabled);
void c_minimap_view_set_enabled(GtkWidget* minimap, gboolean enabled);
gboolean c_minimap_view_enabled(GtkWidget* minimap);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const WORDS[] = {"alpha", "beta", "if", "(x)", "return", "{", "}", "the", "a", "minimap",
                                     "élan", "    ", "\t", "int", "value;", "/* note */", "x", "0xFF"};

static gchar* repo_file;

typedef struct {
    GtkWidget* win;
    GtkWidget* view;
    GtkWidget* sw;
    GtkWidget* minimap;
    GtkWidget* notebook;
    AppData* app; /* the viewer's, or NULL */
    gboolean viewer;
    gboolean allowed; /* the extra condition */
    GtkTextTag* tags[4];
} World;

static gboolean shown_if(gpointer data) {
    return ((World*)data)->allowed;
}

static void git(const gchar* const* args) {
    gchar* dir = g_path_get_dirname(repo_file);
    GPtrArray* argv = g_ptr_array_new();
    const gchar* head[] = {"git", "-C", dir, "-c", "user.name=t", "-c", "user.email=t@t", NULL};
    for (gint i = 0; head[i] != NULL; i++) g_ptr_array_add(argv, (gpointer)head[i]);
    for (gint i = 0; args[i] != NULL; i++) g_ptr_array_add(argv, (gpointer)args[i]);
    g_ptr_array_add(argv, NULL);
    g_spawn_sync(NULL, (gchar**)argv->pdata, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL |
                 G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL, NULL, NULL);
    g_ptr_array_free(argv, TRUE);
    g_free(dir);
}

static gchar* some_line(void) {
    GString* s = g_string_new(NULL);
    gint n = gtk_side_pick(5) == 0 ? 0 : gtk_side_pick(8) == 0 ? 40 + gtk_side_pick(60) : gtk_side_pick(14);
    for (gint i = 0; i < n; i++) g_string_append_printf(s, "%s%s", i ? " " : "", GTK_SIDE_SOME(WORDS));
    return g_string_free(s, FALSE);
}

static gchar* some_text(gint lines) {
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < lines; i++) {
        gchar* l = some_line();
        g_string_append_printf(s, "%s\n", l);
        g_free(l);
    }
    return g_string_free(s, FALSE);
}

static gint some_count(void) {
    switch (gtk_side_pick(6)) {
    case 0: return gtk_side_pick(8);
    case 1: return 5500 + gtk_side_pick(500); /* dense: one bar per line */
    default: return 20 + gtk_side_pick(400);
    }
}

static void make_repo(void) {
    gchar* dir = g_strdup_printf("%s/minimap-repo%d", gtk_side_dir, gtk_side_me);
    g_mkdir_with_parents(dir, 0755);
    repo_file = g_build_filename(dir, "f.txt", NULL);
    g_free(dir);
    const gchar* init[] = {"init", "-q", NULL};
    git(init);
    gchar* text = some_text(300);
    g_file_set_contents(repo_file, text, -1, NULL);
    g_free(text);
    const gchar* add[] = {"add", "-A", NULL};
    git(add);
    const gchar* commit[] = {"commit", "-q", "-m", "base", NULL};
    git(commit);
}

static GdkTexture* some_texture(void) {
    gint w = 20 + gtk_side_pick(300), h = 10 + gtk_side_pick(200);
    GBytes* bytes;
    guchar* data = g_malloc((gsize)w * h * 4);
    guint32 c = g_rand_int(gtk_side_rnd);
    for (gint i = 0; i < w * h; i++) {
        data[i * 4] = (guchar)(c + i);
        data[i * 4 + 1] = (guchar)(c >> 8);
        data[i * 4 + 2] = (guchar)(c >> 16);
        data[i * 4 + 3] = 255;
    }
    bytes = g_bytes_new_take(data, (gsize)w * h * 4);
    GdkTexture* t = gdk_memory_texture_new(w, h, GDK_MEMORY_R8G8B8A8, bytes, (gsize)w * 4);
    g_bytes_unref(bytes);
    return t;
}

/* Tags on random ranges, images and widgets in random places */
static void decorate(World* w, GString* s) {
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    gint lines = gtk_text_buffer_get_line_count(b);
    gint n = gtk_side_pick(8);
    for (gint i = 0; i < n; i++) {
        GtkTextIter a, z;
        gint l0 = gtk_side_pick(lines);
        gtk_text_buffer_get_iter_at_line(b, &a, l0);
        gtk_text_buffer_get_iter_at_line(b, &z, MIN(lines - 1, l0 + gtk_side_pick(20)));
        gtk_text_iter_forward_to_line_end(&z);
        gint t = gtk_side_pick(4);
        gtk_text_buffer_apply_tag(b, w->tags[t], &a, &z);
        g_string_append_printf(s, " tag%d %d+", t, l0);
    }
    if (lines > 5000 && gtk_side_pick(2)) { /* most lines folded away */
        GtkTextIter a, z;
        gint from = gtk_side_pick(200);
        gtk_text_buffer_get_iter_at_line(b, &a, from);
        gtk_text_buffer_get_iter_at_line(b, &z, lines - 1 - gtk_side_pick(100));
        gtk_text_buffer_apply_tag(b, w->tags[3], &a, &z);
        g_string_append_printf(s, " folded from %d", from);
    }
    n = gtk_side_pick(3);
    for (gint i = 0; i < n; i++) {
        GtkTextIter at;
        gtk_text_buffer_get_iter_at_line(b, &at, gtk_side_pick(lines));
        if (gtk_side_pick(2) && !gtk_text_iter_ends_line(&at)) gtk_text_iter_forward_to_line_end(&at);
        if (gtk_side_pick(2)) {
            GdkTexture* t = some_texture();
            gtk_text_buffer_insert_paintable(b, &at, GDK_PAINTABLE(t));
            g_object_unref(t);
            g_string_append(s, " image");
        } else {
            GtkTextChildAnchor* anchor = gtk_text_buffer_create_child_anchor(b, &at);
            GtkWidget* child = gtk_label_new("embedded");
            gtk_widget_set_size_request(child, 40 + gtk_side_pick(200), 20 + gtk_side_pick(100));
            gtk_text_view_add_child_at_anchor(GTK_TEXT_VIEW(w->view), child, anchor);
            g_string_append(s, " widget");
        }
    }
}

static void set_text(World* w, GString* s) {
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    gint lines = some_count();
    g_string_append_printf(s, "text %d lines", lines);
    if (lines > 0 && lines < 400 && gtk_side_pick(2)) {
        /* The committed file, changed */
        gchar* text = NULL;
        g_file_get_contents(repo_file, &text, NULL, NULL);
        gtk_text_buffer_set_text(b, text, -1);
        g_free(text);
        gint edits = gtk_side_pick(6);
        for (gint i = 0; i < edits; i++) {
            GtkTextIter a, z;
            gint n = gtk_text_buffer_get_line_count(b);
            gint l = gtk_side_pick(n);
            gtk_text_buffer_get_iter_at_line(b, &a, l);
            if (gtk_side_pick(2)) {
                gchar* line = some_text(1 + gtk_side_pick(3));
                gtk_text_buffer_insert(b, &a, line, -1);
                g_free(line);
            } else {
                gtk_text_buffer_get_iter_at_line(b, &z, MIN(n - 1, l + 1 + gtk_side_pick(4)));
                gtk_text_buffer_delete(b, &a, &z);
            }
        }
        if (gtk_side_pick(3) == 0) { /* the last lines deleted */
            GtkTextIter a, z;
            gint n = gtk_text_buffer_get_line_count(b);
            gtk_text_buffer_get_iter_at_line(b, &a, MAX(0, n - 1 - 1 - gtk_side_pick(5)));
            gtk_text_buffer_get_end_iter(b, &z);
            gtk_text_buffer_delete(b, &a, &z);
            g_string_append(s, " (end deleted)");
        }
        g_string_append_printf(s, " (the file, %d edits)", edits);
    } else {
        gchar* text = some_text(lines);
        gtk_text_buffer_set_text(b, text, -1);
        g_free(text);
    }
    decorate(w, s);
}

static gchar* render_of(GtkWidget* w) {
    return widget_dump_render(w);
}

static void light_state(World* w, GString* s) {
    GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w->sw));
    GtkAdjustment* h = gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(w->sw));
    GtkPolicyType hp, vp;
    gtk_scrolled_window_get_policy(GTK_SCROLLED_WINDOW(w->sw), &hp, &vp);
    g_string_append_printf(s, "minimap shown %d enabled %d policy %d/%d\n", gtk_widget_get_visible(w->minimap),
                           CALL(minimap_view_enabled)(w->minimap), hp, vp);
    g_string_append_printf(s, "v %.0f of %.0f page %.0f, h %.0f\n", gtk_adjustment_get_value(v),
                           gtk_adjustment_get_upper(v), gtk_adjustment_get_page_size(v), gtk_adjustment_get_value(h));
    if (w->viewer) {
        g_string_append_printf(s, "viewer hidden %d enabled %d\n", CALL(minimap_viewer_is_hidden)(w->app),
                               CALL(minimap_viewer_enabled)(w->app));
    }
    gchar* r = render_of(w->minimap);
    g_string_append_printf(s, "%s\n", r);
    g_free(r);
}

static gchar* watch_state(gpointer data) {
    GString* s = g_string_new(NULL);
    light_state(data, s);
    return g_string_free(s, FALSE);
}

/* The minimap's timers (one frame, 120 ms after a resize, 200 ms for a
 * layout, the idle fill): waited, then still */
static void settle(World* w) {
    gtk_side_wait(w->win, 400);
    gtk_side_settle(w->win);
}

static void build(World* w) {
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 400 + gtk_side_pick(500), 200 + gtk_side_pick(500));
    w->view = gtk_text_view_new();
    gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(w->view), gtk_side_pick(2) ? GTK_WRAP_WORD_CHAR : GTK_WRAP_NONE);
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    w->tags[0] = gtk_text_buffer_create_tag(b, "fg", "foreground", "#c04040", NULL);
    w->tags[1] = gtk_text_buffer_create_tag(b, "panel", "paragraph-background", "#203040", NULL);
    w->tags[2] = gtk_text_buffer_create_tag(b, "big", "scale", 2.0, NULL);
    w->tags[3] = gtk_text_buffer_create_tag(b, "hidden", "invisible", TRUE, NULL);
    w->sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w->sw), w->view);
    gtk_widget_set_hexpand(w->sw, TRUE);
    GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(row), w->sw);
    w->viewer = gtk_side_pick(3) == 0;
    w->allowed = TRUE;
    if (gtk_side_pick(4) == 0) CALL(minimap_set_enabled)(gtk_side_pick(3) != 0);
    if (w->viewer) {
        w->app = g_new0(AppData, 1);
        w->app->text_view = w->view;
        w->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(w->notebook), row, gtk_label_new("Preview"));
        gtk_notebook_append_page(GTK_NOTEBOOK(w->notebook), gtk_label_new("other"), gtk_label_new("Git"));
        w->app->notebook = gtk_side_pick(4) ? w->notebook : NULL;
        w->minimap = CALL(minimap_viewer_new)(w->app);
        gtk_window_set_child(GTK_WINDOW(w->win), w->notebook);
    } else {
        w->minimap = CALL(minimap_new_for_view)(w->view, "test");
        if (gtk_side_pick(3) == 0) CALL(minimap_view_set_shown_if)(w->minimap, shown_if, w);
        gtk_window_set_child(GTK_WINDOW(w->win), row);
    }
    gtk_box_append(GTK_BOX(row), w->minimap);
    if (gtk_side_pick(2)) {
        diff_gutter_attach(w->view, TRUE);
        diff_gutter_set_file(w->view, repo_file);
    }
    GString* s = g_string_new(NULL);
    set_text(w, s);
    g_string_free(s, TRUE);
    gtk_window_present(GTK_WINDOW(w->win));
    gtk_side_wait(w->win, 150);
    gtk_side_set_state(watch_state, w);
    settle(w);
}

static void destroy(World* w) {
    gtk_side_set_state(NULL, NULL);
    gtk_window_destroy(GTK_WINDOW(w->win));
    gtk_side_wait(NULL, 300);
    g_free(w->app);
}

static gboolean minimap_point(World* w, gdouble fy, gint* wx, gint* wy) {
    if (!gtk_widget_get_mapped(w->minimap)) return FALSE;
    return gtk_side_window_point(w->minimap, gtk_widget_get_width(w->minimap) / 2.0,
                                 fy * gtk_widget_get_height(w->minimap), wx, wy);
}

static void pointer(World* w, const gchar* const* args) {
    gtk_side_xdotool(w->win, args);
    gtk_side_wait(w->win, 30);
}

static void run(guint rounds) {
    make_repo();
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        build(&w);
        GString* s = g_string_new("build\n");
        light_state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(16);
            g_string_append_printf(s, "step %d: ", what);
            GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
            GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w.sw));
            switch (what) {
            case 0:
            case 1: { /* scrolled */
                gdouble to = gtk_side_pick(4) == 0 ? gtk_adjustment_get_upper(v) : g_rand_double(gtk_side_rnd) * gtk_adjustment_get_upper(v);
                g_string_append_printf(s, "scroll to %.0f", to);
                gtk_adjustment_set_value(v, to);
                if (gtk_side_pick(2)) {
                    GtkAdjustment* h = gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(w.sw));
                    gdouble hto = g_rand_double(gtk_side_rnd) * gtk_adjustment_get_upper(h);
                    g_string_append_printf(s, ", h to %.0f", hto);
                    gtk_adjustment_set_value(h, hto);
                }
                break;
            }
            case 2: { /* resized */
                gint ww = 300 + gtk_side_pick(700), hh = 150 + gtk_side_pick(600);
                g_string_append_printf(s, "resize %dx%d", ww, hh);
                gtk_window_set_default_size(GTK_WINDOW(w.win), ww, hh);
                break;
            }
            case 3: /* new text */
                set_text(&w, s);
                break;
            case 4: { /* lines inserted or deleted */
                GtkTextIter a, z;
                gint n = gtk_text_buffer_get_line_count(b);
                gint l = gtk_side_pick(n);
                gtk_text_buffer_get_iter_at_line(b, &a, l);
                if (gtk_side_pick(2)) {
                    gint k = 1 + gtk_side_pick(60);
                    gchar* text = some_text(k);
                    gtk_text_buffer_insert(b, &a, text, -1);
                    g_free(text);
                    g_string_append_printf(s, "insert %d at %d", k, l);
                } else {
                    gint k = 1 + gtk_side_pick(60);
                    gtk_text_buffer_get_iter_at_line(b, &z, MIN(n - 1, l + k));
                    gtk_text_buffer_delete(b, &a, &z);
                    g_string_append_printf(s, "delete %d at %d", k, l);
                }
                break;
            }
            case 5: { /* a tag's colour */
                g_string_append(s, "tag colour");
                g_object_set(w.tags[gtk_side_pick(2)], gtk_side_pick(2) ? "foreground" : "paragraph-background",
                             gtk_side_pick(2) ? "#40c040" : "#404080", NULL);
                break;
            }
            case 6: /* paged */
                g_string_append(s, "paged");
                g_object_set_data(G_OBJECT(b), "minimap_paged", GINT_TO_POINTER(gtk_side_pick(2)));
                CALL(minimap_view_cache_clear)(w.minimap);
                gtk_widget_queue_draw(w.minimap);
                break;
            case 7: { /* every minimap */
                gboolean on = gtk_side_pick(3) != 0;
                g_string_append_printf(s, "all enabled %d", on);
                CALL(minimap_set_enabled)(on);
                break;
            }
            case 8: { /* this one */
                gboolean on = gtk_side_pick(3) != 0;
                g_string_append_printf(s, "enabled %d", on);
                if (w.viewer) CALL(minimap_viewer_set_enabled)(w.app, on);
                else CALL(minimap_view_set_enabled)(w.minimap, on);
                break;
            }
            case 9: /* the condition, checked */
                w.allowed = gtk_side_pick(2);
                g_string_append_printf(s, "allowed %d, checked", w.allowed);
                if (w.viewer) CALL(minimap_update_visibility)(w.app);
                else CALL(minimap_view_update_visibility)(w.minimap);
                break;
            case 10: /* the Preview page left or back */
                if (w.viewer) {
                    gint page = gtk_side_pick(2);
                    g_string_append_printf(s, "page %d", page);
                    gtk_notebook_set_current_page(GTK_NOTEBOOK(w.notebook), page);
                    CALL(minimap_update_visibility)(w.app);
                    break;
                }
                /* fall through */
            case 11: /* the render dropped, invalidated */
                g_string_append(s, "cache clear");
                if (w.viewer) {
                    if (gtk_side_pick(2)) CALL(minimap_viewer_cache_clear)(w.app);
                    else CALL(minimap_invalidate)(w.app);
                } else {
                    CALL(minimap_view_cache_clear)(w.minimap);
                }
                gtk_widget_queue_draw(w.minimap);
                break;
            case 12:
            case 13: { /* a click */
                gdouble fy = g_rand_double(gtk_side_rnd);
                gint wx, wy;
                g_string_append_printf(s, "click at %.2f", fy);
                if (!minimap_point(&w, fy, &wx, &wy)) break;
                gchar* sx = g_strdup_printf("%d", wx);
                gchar* sy = g_strdup_printf("%d", wy);
                const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
                pointer(&w, move);
                const gchar* click[] = {"click", "1", NULL};
                pointer(&w, click);
                g_free(sx);
                g_free(sy);
                break;
            }
            case 14: { /* a drag */
                gdouble fy = g_rand_double(gtk_side_rnd);
                gint by = (gint)gtk_side_pick(301) - 150;
                gint wx, wy;
                g_string_append_printf(s, "drag from %.2f by %d", fy, by);
                if (!minimap_point(&w, fy, &wx, &wy)) break;
                gchar* sx = g_strdup_printf("%d", wx);
                gchar* sy = g_strdup_printf("%d", wy);
                gchar* d = g_strdup_printf("%d", by / 3);
                const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
                pointer(&w, move);
                const gchar* down[] = {"mousedown", "1", NULL};
                pointer(&w, down);
                for (gint k = 0; k < 3; k++) {
                    const gchar* rel[] = {"mousemove_relative", "--", "0", d, NULL};
                    pointer(&w, rel);
                }
                const gchar* up[] = {"mouseup", "1", NULL};
                pointer(&w, up);
                g_free(sx);
                g_free(sy);
                g_free(d);
                break;
            }
            default: { /* the wheel */
                gdouble fy = g_rand_double(gtk_side_rnd);
                gint wx, wy;
                const gchar* button = gtk_side_pick(2) ? "4" : "5";
                gint n = 1 + gtk_side_pick(3);
                g_string_append_printf(s, "wheel %s x%d at %.2f", button, n, fy);
                if (!minimap_point(&w, fy, &wx, &wy)) break;
                gchar* sx = g_strdup_printf("%d", wx);
                gchar* sy = g_strdup_printf("%d", wy);
                const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
                pointer(&w, move);
                for (gint k = 0; k < n; k++) {
                    const gchar* click[] = {"click", button, NULL};
                    pointer(&w, click);
                }
                g_free(sx);
                g_free(sy);
                break;
            }
            }
            settle(&w);
            /* The pointer away: no hover on what is compared */
            const gchar* away[] = {"mousemove", "--window", "%w", "1", "1", NULL};
            gtk_side_xdotool(w.win, away);
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            light_state(&w, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        destroy(&w);
        CALL(minimap_set_enabled)(TRUE);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "minimap", run);
}

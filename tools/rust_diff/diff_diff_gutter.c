/* Differential test of diff_gutter (tools/rust_difftest.sh
 * src/widgets/diff_gutter.c), on the frame of gtk_side.h (each side in a
 * process and an X server of its own; clicks through XTest with xdotool).
 *
 * Each side has a git repository of its own (files committed again with new
 * text during the run). Each round: a window with a text view in a
 * scrolled window (random height, space above lines), its text a committed
 * file's, changed or not; a gutter attached, live (an editor) or not (a
 * preview), at times twice. Then random steps: the file compared (a
 * committed one, an untracked one, a missing one, one outside the
 * repository, NULL); the text edited (lines inserted, deleted, replaced, the
 * whole text set); line numbers from a random line or hidden; a new commit,
 * then every gutter refreshed; the debugger's mark functions and a view's
 * fold functions set or cleared; the view scrolled; a click in the gutter
 * at a random point (the mark column, the numbers, the fold column, the
 * bar); the cursor moved; lines folded away (an invisible tag); a companion
 * widget set, cleared or destroyed; every function on a view without a
 * gutter; every gutter redrawn. Compared after each step: the marks, the
 * numbers shown, the gutter widget (size, size request, controllers), what
 * it draws (its pixels), the cursor line, the focus, the clicks the
 * callbacks got, every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "widgets/diff_gutter.h"
#include "gtk_side.h"

void c_diff_gutter_attach(GtkWidget* text_view, gboolean live);
void c_diff_gutter_set_file(GtkWidget* text_view, const gchar* path);
void c_diff_gutter_set_line_numbers(GtkWidget* text_view, gint first_line);
gboolean c_diff_gutter_get_line_numbers(GtkWidget* text_view);
const guint8* c_diff_gutter_get_marks(GtkWidget* text_view, guint* n_lines);
void c_diff_gutter_add_companion(GtkWidget* text_view, GtkWidget* widget);
void c_diff_gutter_refresh_all(void);
void c_diff_gutter_set_mark_funcs(DiffGutterMarkFunc marks, DiffGutterClickFunc click, gpointer data);
void c_diff_gutter_set_fold_funcs(GtkWidget* text_view, DiffGutterFoldFunc fold, DiffGutterClickFunc click,
                                  gpointer data);
void c_diff_gutter_queue_draw_all(void);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const WORDS[] = {"alpha", "beta", "gamma", "delta", "", "  indented", "épsilon", "zeta eta"};
static const gchar* const FILES[] = {"a.txt", "b.txt", "sub/c.txt"};

static gchar* repo;
/* What the callbacks got, since the last record */
static GString* calls;
/* The salt of the mark and fold functions */
static gint mark_salt, fold_salt;

typedef struct {
    GtkWidget* win;
    GtkWidget* view;
    GtkWidget* plain; /* a view without a gutter */
    GtkWidget* box;
    GtkWidget* companion; /* weak */
    GtkTextTag* hidden;
} World;

static void git(const gchar* const* args) {
    GPtrArray* argv = g_ptr_array_new();
    const gchar* head[] = {"git", "-C", repo, "-c", "user.name=t", "-c", "user.email=t@t", NULL};
    for (gint i = 0; head[i] != NULL; i++) g_ptr_array_add(argv, (gpointer)head[i]);
    for (gint i = 0; args[i] != NULL; i++) g_ptr_array_add(argv, (gpointer)args[i]);
    g_ptr_array_add(argv, NULL);
    g_spawn_sync(NULL, (gchar**)argv->pdata, NULL,
                 G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL,
                 NULL, NULL, NULL);
    g_ptr_array_unref(argv);
}

/* Random lines, with a last newline or not */
static gchar* some_text(void) {
    GString* s = g_string_new(NULL);
    gint n = gtk_side_pick(6) == 0 ? 0 : 1 + gtk_side_pick(40);
    for (gint i = 0; i < n; i++) {
        if (i > 0) g_string_append_c(s, '\n');
        g_string_append(s, GTK_SIDE_SOME(WORDS));
    }
    if (n > 0 && gtk_side_pick(2)) g_string_append_c(s, '\n');
    return g_string_free(s, FALSE);
}

static gchar* file_path(const gchar* name) {
    return g_build_filename(repo, name, NULL);
}

/* A committed file gets new text, committed */
static void commit_some(void) {
    const gchar* name = GTK_SIDE_SOME(FILES);
    gchar* path = file_path(name);
    gchar* text = some_text();
    g_file_set_contents(path, text, -1, NULL);
    const gchar* add[] = {"add", "-A", NULL};
    git(add);
    const gchar* commit[] = {"commit", "-q", "--allow-empty", "-m", "m", NULL};
    git(commit);
    g_free(text);
    g_free(path);
}

static void make_repo(void) {
    repo = g_strdup_printf("%s/repo%d", gtk_side_dir, gtk_side_me);
    gchar* sub = g_build_filename(repo, "sub", NULL);
    g_mkdir_with_parents(sub, 0755);
    g_free(sub);
    const gchar* init[] = {"init", "-q", NULL};
    git(init);
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) commit_some();
    gchar* untracked = file_path("untracked.txt");
    g_file_set_contents(untracked, "alpha\nbeta\n", -1, NULL);
    g_free(untracked);
    gchar* outside = g_strdup_printf("%s/outside%d.txt", gtk_side_dir, gtk_side_me);
    g_file_set_contents(outside, "alpha\n", -1, NULL);
    g_free(outside);
}

/* The file compared: a committed, untracked, missing or outside one, NULL */
static gchar* some_path(void) {
    switch (gtk_side_pick(8)) {
    case 0: return NULL;
    case 1: return file_path("untracked.txt");
    case 2: return file_path("missing.txt");
    case 3: return g_strdup_printf("%s/outside%d.txt", gtk_side_dir, gtk_side_me);
    default: return file_path(GTK_SIDE_SOME(FILES));
    }
}

/* The marks of the debugger: a function of the line */
static guint mark_of(GtkTextView* view, gint line, gpointer data) {
    (void)view;
    (void)data;
    static const guint MARKS[] = {0,
                                  DIFF_GUTTER_MARK_BREAKPOINT,
                                  DIFF_GUTTER_MARK_BREAKPOINT | DIFF_GUTTER_MARK_UNVERIFIED,
                                  DIFF_GUTTER_MARK_CURRENT,
                                  DIFF_GUTTER_MARK_BREAKPOINT | DIFF_GUTTER_MARK_CURRENT,
                                  0,
                                  0};
    return MARKS[(guint)(line * 7 + mark_salt) % G_N_ELEMENTS(MARKS)];
}

static guint fold_of(GtkTextView* view, gint line, gpointer data) {
    (void)view;
    (void)data;
    switch ((guint)(line + fold_salt) % 5) {
    case 0: return DIFF_GUTTER_FOLD_OPEN;
    case 1: return DIFF_GUTTER_FOLD_CLOSED;
    default: return DIFF_GUTTER_FOLD_NONE;
    }
}

static void on_mark_click(GtkTextView* view, gint line, gpointer data) {
    (void)view;
    g_string_append_printf(calls, "[mark click %d %s]", line, (const gchar*)data);
}

static void on_fold_click(GtkTextView* view, gint line, gpointer data) {
    (void)view;
    g_string_append_printf(calls, "[fold click %d %s]", line, (const gchar*)data);
}

/* The gutter's drawing area (the text view wraps it in a GtkTextViewChild) */
static GtkWidget* gutter_of(World* w) {
    GtkWidget* child = gtk_text_view_get_gutter(GTK_TEXT_VIEW(w->view), GTK_TEXT_WINDOW_LEFT);
    for (GtkWidget* c = child != NULL ? gtk_widget_get_first_child(child) : NULL; c != NULL;
         c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_DRAWING_AREA(c)) return c;
    }
    return NULL;
}

static void light_state(World* w, GString* s) {
    guint n = 0;
    const guint8* marks = CALL(diff_gutter_get_marks)(w->view, &n);
    g_string_append_printf(s, "marks %u:", n);
    for (guint i = 0; i < n; i++) g_string_append_printf(s, "%x", marks[i]);
    g_string_append_printf(s, " numbers %d", CALL(diff_gutter_get_line_numbers)(w->view));
    GtkWidget* g = gutter_of(w);
    if (g != NULL) {
        gint rw = 0, rh = 0;
        gtk_widget_get_size_request(g, &rw, &rh);
        g_string_append_printf(s, " gutter content %d request %dx%d", gtk_drawing_area_get_content_width(GTK_DRAWING_AREA(g)),
                               rw, rh);
    }
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    GtkTextIter cur;
    gtk_text_buffer_get_iter_at_mark(b, &cur, gtk_text_buffer_get_insert(b));
    g_string_append_printf(s, " cursor %d focus %d", gtk_text_iter_get_line(&cur), gtk_widget_has_focus(w->view));
}

static gchar* watch_state(gpointer data) {
    GString* s = g_string_new(NULL);
    light_state(data, s);
    return g_string_free(s, FALSE);
}

static void state(World* w, GString* s) {
    light_state(w, s);
    GtkWidget* g = gutter_of(w);
    if (g != NULL) {
        gchar* one = widget_dump_one(g);
        gchar* render = widget_dump_render(g);
        g_string_append_printf(s, "\n%s\n%s", one, render);
        g_free(one);
        g_free(render);
    }
    g_string_append_printf(s, "\n%s%s", calls->str, gtk_side_logged());
    g_string_truncate(calls, 0);
}

static void build(World* w) {
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 320, 200 + gtk_side_pick(200));
    w->box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_widget_set_hexpand(scroll, TRUE);
    gtk_widget_set_vexpand(scroll, TRUE);
    w->view = gtk_text_view_new();
    gtk_text_view_set_pixels_above_lines(GTK_TEXT_VIEW(w->view), gtk_side_pick(4));
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), w->view);
    gtk_box_append(GTK_BOX(w->box), scroll);
    w->plain = gtk_text_view_new();
    gtk_box_append(GTK_BOX(w->box), w->plain);
    gtk_window_set_child(GTK_WINDOW(w->win), w->box);
    w->companion = NULL;
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    w->hidden = gtk_text_buffer_create_tag(b, NULL, "invisible", TRUE, NULL);
    /* The text of a committed file, changed or not */
    gchar* path = file_path(GTK_SIDE_SOME(FILES));
    gchar* text = NULL;
    if (gtk_side_pick(3) == 0 || !g_file_get_contents(path, &text, NULL, NULL)) {
        g_free(text);
        text = some_text();
    }
    gtk_text_buffer_set_text(b, text, -1);
    g_free(text);
    g_free(path);
    gboolean live = gtk_side_pick(2);
    CALL(diff_gutter_attach)(w->view, live);
    if (gtk_side_pick(5) == 0) CALL(diff_gutter_attach)(w->view, !live);
    /* An editor's folds, at times from the start */
    if (gtk_side_pick(2)) {
        fold_salt = gtk_side_pick(100);
        CALL(diff_gutter_set_fold_funcs)(w->view, fold_of, gtk_side_pick(4) ? on_fold_click : NULL, "folds");
    }
    /* A file compared from the start, as an editor opens one */
    gint open = gtk_side_pick(2) ? gtk_side_pick(G_N_ELEMENTS(FILES)) : -1;
    if (open >= 0) {
        gchar* compared = file_path(FILES[open]);
        CALL(diff_gutter_set_file)(w->view, compared);
        g_free(compared);
    }
    gtk_window_present(GTK_WINDOW(w->win));
    gtk_side_wait(w->win, 150);
    gtk_side_set_state(watch_state, w);
}

static void destroy(World* w) {
    gtk_side_set_state(NULL, NULL);
    if (w->companion != NULL) g_object_remove_weak_pointer(G_OBJECT(w->companion), (gpointer*)&w->companion);
    gtk_window_destroy(GTK_WINDOW(w->win));
    /* A read of HEAD under way holds the view until it is back */
    gtk_side_wait(NULL, 150);
}

static void set_file(World* w, GString* s) {
    gchar* path = some_path();
    gchar* base = path != NULL ? g_path_get_basename(path) : NULL;
    /* outside<side>.txt: one name for both */
    if (base != NULL && g_str_has_prefix(base, "outside")) base[strlen("outside")] = '_';
    g_string_append_printf(s, "set file %s", base != NULL ? base : "NULL");
    CALL(diff_gutter_set_file)(w->view, path);
    g_free(base);
    g_free(path);
}

/* The HEAD read in a thread, the debounce of 250 ms: their own waits */
static void wait_read(World* w) {
    gtk_side_wait(w->win, 150);
}

static void step_edit(World* w, GString* s) {
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    gint lines = gtk_text_buffer_get_line_count(b);
    GtkTextIter a, z;
    switch (gtk_side_pick(5)) {
    case 0: { /* the whole text */
        gchar* text = some_text();
        gtk_text_buffer_set_text(b, text, -1);
        g_free(text);
        g_string_append(s, "edit: set");
        break;
    }
    case 1:
    case 2: { /* lines inserted */
        gint at = gtk_side_pick(lines + 1);
        gchar* text = some_text();
        gtk_text_buffer_get_iter_at_line(b, &a, at);
        gtk_text_buffer_insert(b, &a, text, -1);
        g_string_append_printf(s, "edit: insert at %d", at);
        g_free(text);
        break;
    }
    case 3: { /* lines deleted */
        gint from = gtk_side_pick(lines), n = 1 + gtk_side_pick(5);
        gtk_text_buffer_get_iter_at_line(b, &a, from);
        gtk_text_buffer_get_iter_at_line(b, &z, from + n);
        if (from + n >= lines) gtk_text_buffer_get_end_iter(b, &z);
        gtk_text_buffer_delete(b, &a, &z);
        g_string_append_printf(s, "edit: delete %d+%d", from, n);
        break;
    }
    default: { /* a word typed in a line */
        gint at = gtk_side_pick(lines);
        gtk_text_buffer_get_iter_at_line(b, &a, at);
        gtk_text_buffer_insert(b, &a, GTK_SIDE_SOME(WORDS), -1);
        g_string_append_printf(s, "edit: type at %d", at);
        break;
    }
    }
    /* Live: the marks follow after 250 ms */
    gtk_side_wait(w->win, 320);
}

static void step_click(World* w, GString* s) {
    GtkWidget* g = gutter_of(w);
    if (g == NULL || !gtk_widget_get_mapped(g)) {
        g_string_append(s, "click: no gutter");
        return;
    }
    gint width = gtk_widget_get_width(g), height = gtk_widget_get_height(g);
    /* In the mark column, the fold column, the bar or anywhere (draws of
     * fixed ranges: they never depend on GTK's sizes) */
    gint column = gtk_side_pick(4), off = gtk_side_pick(14), any = gtk_side_pick(1000), down = gtk_side_pick(1000);
    gdouble x = column == 0   ? off
                : column == 1 ? width - 4 - 14 + off
                : column == 2 ? width - 1 - off % 4
                              : any * width / 1000.0;
    gdouble y = down * height / 1000.0;
    x = CLAMP(x, 0, MAX(width - 1, 0));
    gint wx, wy;
    g_string_append_printf(s, "click at %.0f,%.0f of %dx%d", x, y, width, height);
    if (!gtk_side_window_point(g, x, y, &wx, &wy)) return;
    wx = CLAMP(wx, 0, gtk_widget_get_width(w->win) - 1);
    wy = CLAMP(wy, 0, gtk_widget_get_height(w->win) - 1);
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    gtk_side_xdotool(w->win, move);
    gtk_side_settle(w->win);
    const gchar* click[] = {"click", "1", NULL};
    gtk_side_xdotool(w->win, click);
    gtk_side_settle(w->win);
    /* Away, for the next click to be one */
    const gchar* away[] = {"mousemove", "--window", "%w", "1", "1", NULL};
    gtk_side_xdotool(w->win, away);
    gtk_side_wait(w->win, 20);
    g_free(sx);
    g_free(sy);
}

static void step_plain(World* w, GString* s) {
    gchar* path = file_path("a.txt");
    CALL(diff_gutter_set_file)(w->plain, path);
    CALL(diff_gutter_set_line_numbers)(w->plain, 1);
    CALL(diff_gutter_add_companion)(w->plain, w->box);
    CALL(diff_gutter_set_fold_funcs)(w->plain, fold_of, on_fold_click, "plain");
    guint n = 7;
    const guint8* marks = CALL(diff_gutter_get_marks)(w->plain, &n);
    g_string_append_printf(s, "plain: numbers %d marks %p %u gutter %p", CALL(diff_gutter_get_line_numbers)(w->plain),
                           (const void*)marks, n,
                           (void*)gtk_text_view_get_gutter(GTK_TEXT_VIEW(w->plain), GTK_TEXT_WINDOW_LEFT));
    g_free(path);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    make_repo();
    for (guint round = 0; round < rounds; round++) {
        World w;
        build(&w);
        gint steps = 1 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(17);
            GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
            switch (what) {
            case 0:
            case 1:
                set_file(&w, s);
                wait_read(&w);
                break;
            case 2:
            case 3: step_edit(&w, s); break;
            case 4: {
                gint from = gtk_side_pick(7) - 2;
                g_string_append_printf(s, "numbers from %d", from);
                CALL(diff_gutter_set_line_numbers)(w.view, from);
                gtk_side_settle(w.win);
                break;
            }
            case 5:
                commit_some();
                g_string_append(s, "commit, refresh all");
                CALL(diff_gutter_refresh_all)();
                wait_read(&w);
                break;
            case 6: {
                gboolean on = gtk_side_pick(3) != 0, click = gtk_side_pick(3) != 0;
                mark_salt = gtk_side_pick(100);
                g_string_append_printf(s, "mark funcs %d click %d salt %d", on, click, mark_salt);
                CALL(diff_gutter_set_mark_funcs)(on ? mark_of : NULL, click ? on_mark_click : NULL, "marks");
                gtk_side_settle(w.win);
                break;
            }
            case 7: {
                gboolean on = gtk_side_pick(3) != 0, click = gtk_side_pick(3) != 0;
                fold_salt = gtk_side_pick(100);
                g_string_append_printf(s, "fold funcs %d click %d salt %d", on, click, fold_salt);
                CALL(diff_gutter_set_fold_funcs)(w.view, on ? fold_of : NULL, click ? on_fold_click : NULL, "folds");
                gtk_side_settle(w.win);
                break;
            }
            case 8: {
                GtkAdjustment* adj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w.view));
                gdouble frac = gtk_side_pick(101) / 100.0;
                g_string_append_printf(s, "scroll %.2f", frac);
                gtk_adjustment_set_value(adj, frac * (gtk_adjustment_get_upper(adj) - gtk_adjustment_get_page_size(adj)));
                gtk_side_settle(w.win);
                break;
            }
            case 9:
            case 15:
            case 16: step_click(&w, s); break;
            case 10: {
                GtkTextIter it;
                gint line = gtk_side_pick(gtk_text_buffer_get_line_count(b));
                gtk_text_buffer_get_iter_at_line(b, &it, line);
                gtk_text_buffer_place_cursor(b, &it);
                g_string_append_printf(s, "cursor to %d", line);
                gtk_side_settle(w.win);
                break;
            }
            case 11: { /* lines folded away, or shown again */
                GtkTextIter a, z;
                gint lines = gtk_text_buffer_get_line_count(b), from = gtk_side_pick(lines);
                gtk_text_buffer_get_iter_at_line(b, &a, from);
                gtk_text_buffer_get_iter_at_line(b, &z, from + 1 + gtk_side_pick(4));
                gboolean hide = gtk_side_pick(3) != 0;
                if (hide) {
                    gtk_text_buffer_apply_tag(b, w.hidden, &a, &z);
                } else {
                    gtk_text_buffer_get_bounds(b, &a, &z);
                    gtk_text_buffer_remove_tag(b, w.hidden, &a, &z);
                }
                g_string_append_printf(s, "fold %d from %d", hide, from);
                gtk_side_settle(w.win);
                break;
            }
            case 12: { /* a companion: new, NULL or destroyed */
                gint k = gtk_side_pick(3);
                if (k == 2 && w.companion != NULL) {
                    gtk_box_remove(GTK_BOX(w.box), w.companion); /* freed: the weak pointers cleared */
                    g_string_append(s, "companion destroyed");
                } else {
                    if (w.companion != NULL) g_object_remove_weak_pointer(G_OBJECT(w.companion), (gpointer*)&w.companion);
                    w.companion = NULL;
                    if (k == 0) {
                        w.companion = gtk_drawing_area_new();
                        gtk_box_append(GTK_BOX(w.box), w.companion);
                        g_object_add_weak_pointer(G_OBJECT(w.companion), (gpointer*)&w.companion);
                    }
                    g_string_append_printf(s, "companion %s", k == 0 ? "new" : "NULL");
                    CALL(diff_gutter_add_companion)(w.view, w.companion);
                }
                gtk_side_settle(w.win);
                break;
            }
            case 13: step_plain(&w, s); break;
            default: { /* a preview: text, file, then numbers */
                gchar* text = some_text();
                gtk_text_buffer_set_text(b, text, -1);
                g_free(text);
                set_file(&w, s);
                gint from = gtk_side_pick(3);
                CALL(diff_gutter_set_line_numbers)(w.view, from);
                g_string_append_printf(s, " numbers %d; redraw all", from);
                CALL(diff_gutter_queue_draw_all)();
                wait_read(&w);
                break;
            }
            }
            g_string_append_c(s, '\n');
            state(&w, s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        destroy(&w);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "diff_gutter", run);
}

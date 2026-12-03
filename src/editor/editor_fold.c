/* Folding of the editor tabs (see editor_fold.h) */
#include "editor/editor_fold.h"
#include "code/code_intel.h"
#include "code/code_symbol.h"
#include "code/fold_ranges.h"
#include "code/lsp_fold.h"
#include "core/i18n.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "widgets/diff_gutter.h"

#include <string.h>

#define FOLD_KEY "editor-fold"
#define PREFIX_KEY "editor-fold-prefix"
#define FOLD_DELAY_MS 600
#define FOLD_FIRST_DELAY_MS 200 /* the tab's server is started by then */
/* A server that has not answered by then (starting, indexing) is not waited for */
#define SERVER_WAIT_MS 2500
/* Larger texts are not scanned */
#define FOLD_MAX_CHARS (4 * 1024 * 1024)

/* A folded range */
typedef struct {
    GtkTextMark* mark; /* start of its shown line; right gravity: text typed
                        * at the start of the line pushes it along */
    gint lines;        /* lines hidden after it */
} Folded;

typedef struct {
    AppData* app;
    GtkTextBuffer* buffer;
    GtkTextTag* tag;      /* invisible */
    GArray* ranges;       /* FoldRange: the lines as they are (moved by edits) */
    GPtrArray* folded;    /* Folded* */
    guint timer;          /* read the ranges again */
    guint wait_timer;     /* the server's answer awaited */
    guint serial;         /* of the last reading: older answers are dropped */
    guint server_serial;  /* the reading the server answered */
    gint64 request;       /* the server's request, 0 when none */
    GCancellable* cancel; /* the built-in scan */
    gint cursor_line;     /* where the cursor was before its last move */
    gboolean adjusting;   /* the cursor moved here */
} Folds;

/* A reading of the ranges: answers find their buffer again (if still there) */
typedef struct {
    GWeakRef buffer;
    guint serial;
    gchar* text;      /* built-in scan */
    FoldStyle style;
    GArray* ranges;   /* its result */
} Job;

static void job_free(gpointer p) {
    Job* j = p;
    g_weak_ref_clear(&j->buffer);
    g_free(j->text);
    if (j->ranges != NULL) g_array_unref(j->ranges);
    g_free(j);
}

static Job* job_new(Folds* f) {
    Job* j = g_new0(Job, 1);
    g_weak_ref_init(&j->buffer, f->buffer);
    j->serial = f->serial;
    return j;
}

/* The folds of the job's buffer while the job is the last reading */
static Folds* job_folds(Job* j) {
    GtkTextBuffer* buffer = g_weak_ref_get(&j->buffer);
    if (buffer == NULL) return NULL;
    Folds* f = g_object_get_data(G_OBJECT(buffer), FOLD_KEY);
    g_object_unref(buffer);
    return f != NULL && f->serial == j->serial ? f : NULL;
}

static Folds* folds_of(EditorTab* tab) {
    if (tab == NULL || tab->buffer == NULL || tab->mode == EDITOR_MODE_ORGMODE) return NULL;
    return g_object_get_data(G_OBJECT(tab->buffer), FOLD_KEY);
}

/* A tab showing the buffer */
static EditorTab* tab_of(Folds* f) {
    for (GList* l = f->app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t != NULL && t->buffer == f->buffer) return t;
    }
    return NULL;
}

/* --- Folded ranges --- */

static gint folded_line(Folds* f, const Folded* fd) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(f->buffer, &it, fd->mark);
    return gtk_text_iter_get_line(&it);
}

/* The hidden text of a fold: its lines after the shown one, with their breaks */
static gboolean folded_region(Folds* f, const Folded* fd, GtkTextIter* a, GtkTextIter* b) {
    gint line = folded_line(f, fd);
    gint n = gtk_text_buffer_get_line_count(f->buffer);
    if (line + 1 >= n) return FALSE;
    gtk_text_buffer_get_iter_at_line(f->buffer, a, line + 1);
    if (line + fd->lines + 1 < n) gtk_text_buffer_get_iter_at_line(f->buffer, b, line + fd->lines + 1);
    else gtk_text_buffer_get_end_iter(f->buffer, b);
    return TRUE;
}

static gint folded_index_at(Folds* f, gint line) {
    for (guint i = 0; i < f->folded->len; i++) {
        if (folded_line(f, g_ptr_array_index(f->folded, i)) == line) return (gint)i;
    }
    return -1;
}

static void folded_remove(Folds* f, guint i) {
    Folded* fd = g_ptr_array_index(f->folded, i);
    gtk_text_buffer_delete_mark(f->buffer, fd->mark);
    g_free(fd);
    g_ptr_array_remove_index(f->folded, i);
}

/* The outermost fold hiding line, or NULL */
static Folded* folded_hiding(Folds* f, gint line, gint* start) {
    Folded* best = NULL;
    gint best_lines = -1;
    for (guint i = 0; i < f->folded->len; i++) {
        Folded* fd = g_ptr_array_index(f->folded, i);
        gint s = folded_line(f, fd);
        if (line > s && line <= s + fd->lines && fd->lines > best_lines) {
            best = fd;
            best_lines = fd->lines;
            *start = s;
        }
    }
    return best;
}

static void place_cursor_line(Folds* f, gint line, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(f->buffer, &it, line);
    GtkTextIter end = it;
    if (!gtk_text_iter_ends_line(&end)) gtk_text_iter_forward_to_line_end(&end);
    gtk_text_iter_set_line_offset(&it, MIN(offset, gtk_text_iter_get_line_offset(&end)));
    f->adjusting = TRUE;
    gtk_text_buffer_place_cursor(f->buffer, &it);
    f->adjusting = FALSE;
    f->cursor_line = line;
}

static void cursor(Folds* f, gint* line, gint* offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(f->buffer, &it, gtk_text_buffer_get_insert(f->buffer));
    *line = gtk_text_iter_get_line(&it);
    if (offset != NULL) *offset = gtk_text_iter_get_line_offset(&it);
}

/* Hide the folded lines (and nothing else); a hidden cursor goes to the
 * shown line of its fold */
static void refresh(Folds* f) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(f->buffer, &a, &b);
    gtk_text_buffer_remove_tag(f->buffer, f->tag, &a, &b);
    for (guint i = 0; i < f->folded->len; i++) {
        if (folded_region(f, g_ptr_array_index(f->folded, i), &a, &b)) {
            gtk_text_buffer_apply_tag(f->buffer, f->tag, &a, &b);
        }
    }
    gint line = 0, offset = 0, start = 0;
    cursor(f, &line, &offset);
    if (folded_hiding(f, line, &start) != NULL) place_cursor_line(f, start, offset);
    diff_gutter_queue_draw_all();
}

static void fold_range(Folds* f, const FoldRange* r) {
    if (folded_index_at(f, r->start) >= 0) return;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(f->buffer, &it, r->start);
    Folded* fd = g_new0(Folded, 1);
    fd->mark = gtk_text_buffer_create_mark(f->buffer, NULL, &it, FALSE);
    fd->lines = r->end - r->start;
    g_ptr_array_add(f->folded, fd);
}

/* --- Edits --- */

/* An edit inside a fold opens it (and the line breaks it adds or removes
 * move the ranges until they are read again) */
static void on_insert_text(GtkTextBuffer* buffer, GtkTextIter* pos, gchar* text, gint len, gpointer data) {
    (void)buffer;
    Folds* f = data;
    gboolean opened = FALSE;
    for (gint i = (gint)f->folded->len - 1; i >= 0; i--) {
        GtkTextIter a, b;
        if (!folded_region(f, g_ptr_array_index(f->folded, i), &a, &b)) continue;
        if (gtk_text_iter_compare(pos, &a) >= 0 && gtk_text_iter_compare(pos, &b) < 0) {
            folded_remove(f, (guint)i);
            opened = TRUE;
        }
    }
    if (opened) refresh(f);
    gint added = 0;
    for (gint i = 0; i < len; i++) {
        if (text[i] == '\n') added++;
    }
    if (added == 0) return;
    gint line = gtk_text_iter_get_line(pos);
    for (guint i = 0; i < f->ranges->len; i++) {
        FoldRange* r = &g_array_index(f->ranges, FoldRange, i);
        if (r->start > line) r->start += added;
        if (r->end >= line) r->end += added;
    }
}

static void on_delete_range(GtkTextBuffer* buffer, GtkTextIter* start, GtkTextIter* end, gpointer data) {
    (void)buffer;
    Folds* f = data;
    gboolean opened = FALSE;
    for (gint i = (gint)f->folded->len - 1; i >= 0; i--) {
        GtkTextIter a, b;
        if (!folded_region(f, g_ptr_array_index(f->folded, i), &a, &b)) continue;
        /* The hidden lines, or the break before them */
        if (gtk_text_iter_compare(start, &b) < 0 && gtk_text_iter_compare(end, &a) >= 0) {
            folded_remove(f, (guint)i);
            opened = TRUE;
        }
    }
    if (opened) refresh(f);
    gint first = gtk_text_iter_get_line(start);
    gint removed = gtk_text_iter_get_line(end) - first;
    if (removed == 0) return;
    for (guint i = 0; i < f->ranges->len; i++) {
        FoldRange* r = &g_array_index(f->ranges, FoldRange, i);
        if (r->start > first + removed) r->start -= removed;
        else if (r->start > first) r->start = r->end = -1; /* gone */
        if (r->end > first) r->end = MAX(r->end - removed, first);
    }
    fold_ranges_normalize(f->ranges, -1);
}

/* --- The cursor --- */

/* A line-by-line move steps over a fold; any other move into one opens it */
static void on_mark_set(GtkTextBuffer* buffer, const GtkTextIter* where, GtkTextMark* mark, gpointer data) {
    Folds* f = data;
    if (mark != gtk_text_buffer_get_insert(buffer) || f->adjusting) return;
    gint line = gtk_text_iter_get_line(where);
    gint from = f->cursor_line;
    f->cursor_line = line;
    gint start = 0;
    Folded* fd = f->folded->len > 0 ? folded_hiding(f, line, &start) : NULL;
    if (fd == NULL) return;
    gint end = start + fd->lines;
    gint offset = gtk_text_iter_get_line_offset(where);
    if (from == start && line == start + 1) {
        place_cursor_line(f, end + 1 < gtk_text_buffer_get_line_count(buffer) ? end + 1 : start, offset);
        return;
    }
    if (from == end + 1 && line == end) {
        place_cursor_line(f, start, offset);
        return;
    }
    while ((fd = folded_hiding(f, line, &start)) != NULL) {
        g_ptr_array_remove(f->folded, fd);
        gtk_text_buffer_delete_mark(buffer, fd->mark);
        g_free(fd);
    }
    refresh(f);
}

/* --- Reading the ranges --- */

static void apply_ranges(Folds* f, GArray* ranges) {
    g_array_unref(f->ranges);
    f->ranges = ranges;
    /* A fold stays while a range still starts on its line */
    for (gint i = (gint)f->folded->len - 1; i >= 0; i--) {
        Folded* fd = g_ptr_array_index(f->folded, i);
        gint k = fold_ranges_starting(ranges, folded_line(f, fd));
        if (k < 0) folded_remove(f, (guint)i);
        else fd->lines = g_array_index(ranges, FoldRange, k).end - g_array_index(ranges, FoldRange, k).start;
    }
    refresh(f);
}

static void scan_worker(GTask* task, gpointer src, gpointer task_data, GCancellable* cancel) {
    (void)src;
    Job* j = task_data;
    if (!g_cancellable_is_cancelled(cancel)) j->ranges = fold_ranges_compute(j->text, -1, j->style);
    g_task_return_boolean(task, !g_cancellable_is_cancelled(cancel));
}

static void on_scanned(GObject* src, GAsyncResult* res, gpointer data) {
    (void)src;
    (void)data;
    GTask* task = G_TASK(res);
    if (!g_task_propagate_boolean(task, NULL)) return;
    Job* j = g_task_get_task_data(task);
    Folds* f = job_folds(j);
    if (f == NULL || f->server_serial == j->serial || j->ranges == NULL) return;
    apply_ranges(f, g_steal_pointer(&j->ranges));
}

static void start_scan(Folds* f, EditorTab* tab) {
    if (f->cancel != NULL) {
        g_cancellable_cancel(f->cancel);
        g_clear_object(&f->cancel);
    }
    if (gtk_text_buffer_get_char_count(f->buffer) > FOLD_MAX_CHARS) {
        apply_ranges(f, g_array_new(FALSE, FALSE, sizeof(FoldRange)));
        return;
    }
    Job* j = job_new(f);
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(f->buffer, &a, &b);
    j->text = gtk_text_buffer_get_text(f->buffer, &a, &b, TRUE);
    j->style = fold_style_for_name(tab->path);
    f->cancel = g_cancellable_new();
    GTask* task = g_task_new(NULL, f->cancel, on_scanned, NULL);
    g_task_set_task_data(task, j, job_free);
    g_task_run_in_thread(task, scan_worker);
    g_object_unref(task);
}

static gboolean on_server_late(gpointer data) {
    Folds* f = data;
    f->wait_timer = 0;
    EditorTab* tab = tab_of(f);
    if (tab != NULL) start_scan(f, tab);
    return G_SOURCE_REMOVE;
}

static gchar* server_params(AppData* app, EditorTab* tab, const gchar* path, gboolean utf8, gpointer data) {
    (void)app;
    (void)tab;
    (void)utf8;
    (void)data;
    return lsp_fold_params(path);
}

static void on_server_ranges(AppData* app, EditorTab* tab, const JsonValue* result, gboolean utf8, gpointer data) {
    (void)app;
    (void)tab;
    (void)utf8;
    Folds* f = job_folds(data);
    if (f == NULL) return;
    f->request = 0;
    GArray* ranges = lsp_fold_parse(result, gtk_text_buffer_get_line_count(f->buffer));
    if (ranges == NULL) {
        /* Failed: the built-in scan, unless it already runs */
        if (f->wait_timer != 0) {
            g_source_remove(f->wait_timer);
            on_server_late(f);
        }
        return;
    }
    if (f->wait_timer != 0) {
        g_source_remove(f->wait_timer);
        f->wait_timer = 0;
    }
    f->server_serial = f->serial;
    apply_ranges(f, ranges);
}

static gboolean on_timer(gpointer data) {
    Folds* f = data;
    f->timer = 0;
    EditorTab* tab = tab_of(f);
    if (tab == NULL) return G_SOURCE_REMOVE;
    f->serial++;
    if (f->wait_timer != 0) {
        g_source_remove(f->wait_timer);
        f->wait_timer = 0;
    }
    if (f->request > 0) {
        code_intel_cancel(f->app, tab, f->request);
        f->request = 0;
    }
    if (code_intel_provides(f->app, tab, CODE_INTEL_RUNNING, "foldingRangeProvider")) {
        f->request = code_intel_request(f->app, tab, CODE_INTEL_RUNNING, "foldingRangeProvider",
                                        "textDocument/foldingRange", server_params, on_server_ranges, job_new(f),
                                        job_free);
        if (f->request > 0) {
            f->wait_timer = g_timeout_add(SERVER_WAIT_MS, on_server_late, f);
            return G_SOURCE_REMOVE;
        }
    }
    start_scan(f, tab);
    return G_SOURCE_REMOVE;
}

static void schedule(Folds* f, guint delay) {
    if (f->timer != 0) g_source_remove(f->timer);
    f->timer = g_timeout_add(delay, on_timer, f);
}

static void on_changed(GtkTextBuffer* buffer, gpointer data) {
    (void)buffer;
    Folds* f = data;
    f->serial++; /* answers for the text before are dropped */
    schedule(f, FOLD_DELAY_MS);
    diff_gutter_queue_draw_all();
}

static void folds_free(gpointer p) {
    Folds* f = p;
    if (f->timer != 0) g_source_remove(f->timer);
    if (f->wait_timer != 0) g_source_remove(f->wait_timer);
    if (f->cancel != NULL) {
        g_cancellable_cancel(f->cancel);
        g_object_unref(f->cancel);
    }
    g_array_unref(f->ranges);
    g_ptr_array_unref(f->folded); /* the marks go with the buffer */
    g_free(f);
}

/* --- The gutter --- */

static guint gutter_state(GtkTextView* view, gint line, gpointer data) {
    (void)view;
    Folds* f = folds_of(data);
    if (f == NULL) return DIFF_GUTTER_FOLD_NONE;
    if (folded_index_at(f, line) >= 0) return DIFF_GUTTER_FOLD_CLOSED;
    return fold_ranges_starting(f->ranges, line) >= 0 ? DIFF_GUTTER_FOLD_OPEN : DIFF_GUTTER_FOLD_NONE;
}

static void gutter_click(GtkTextView* view, gint line, gpointer data) {
    Folds* f = folds_of(data);
    if (f == NULL) return;
    gint i = folded_index_at(f, line);
    if (i >= 0) {
        folded_remove(f, (guint)i);
    } else {
        gint k = fold_ranges_starting(f->ranges, line);
        if (k < 0) return;
        fold_range(f, &g_array_index(f->ranges, FoldRange, k));
    }
    refresh(f);
    gtk_widget_grab_focus(GTK_WIDGET(view));
}

void editor_fold_attach(AppData* app, EditorTab* tab) {
    if (app == NULL || tab == NULL || tab->buffer == NULL || tab->view == NULL) return;
    diff_gutter_set_fold_funcs(tab->view, gutter_state, gutter_click, tab);
    if (g_object_get_data(G_OBJECT(tab->buffer), FOLD_KEY) != NULL) return;
    Folds* f = g_new0(Folds, 1);
    f->app = app;
    f->buffer = tab->buffer;
    f->tag = gtk_text_buffer_create_tag(tab->buffer, NULL, "invisible", TRUE, NULL);
    f->ranges = g_array_new(FALSE, FALSE, sizeof(FoldRange));
    f->folded = g_ptr_array_new();
    cursor(f, &f->cursor_line, NULL);
    g_object_set_data_full(G_OBJECT(tab->buffer), FOLD_KEY, f, folds_free);
    g_signal_connect(tab->buffer, "insert-text", G_CALLBACK(on_insert_text), f);
    g_signal_connect(tab->buffer, "delete-range", G_CALLBACK(on_delete_range), f);
    g_signal_connect(tab->buffer, "mark-set", G_CALLBACK(on_mark_set), f);
    g_signal_connect(tab->buffer, "changed", G_CALLBACK(on_changed), f);
    schedule(f, FOLD_FIRST_DELAY_MS);
}

void editor_fold_release(EditorTab* tab) {
    if (tab == NULL || tab->view == NULL) return;
    diff_gutter_set_fold_funcs(tab->view, NULL, NULL, NULL);
}

/* --- Commands --- */

/* The ranges holding line, innermost first (indexes) */
static GArray* ranges_holding(Folds* f, gint line) {
    GArray* out = g_array_new(FALSE, FALSE, sizeof(guint));
    for (guint i = 0; i < f->ranges->len; i++) {
        const FoldRange* r = &g_array_index(f->ranges, FoldRange, i);
        if (r->start > line) break;
        if (line <= r->end) g_array_prepend_val(out, i);
    }
    return out;
}

static FoldRange* range_at(Folds* f, guint i) {
    return &g_array_index(f->ranges, FoldRange, i);
}

/* Open the folds starting in [first, last] */
static gboolean open_between(Folds* f, gint first, gint last) {
    gboolean any = FALSE;
    for (gint i = (gint)f->folded->len - 1; i >= 0; i--) {
        gint s = folded_line(f, g_ptr_array_index(f->folded, i));
        if (s < first || s > last) continue;
        folded_remove(f, (guint)i);
        any = TRUE;
    }
    return any;
}

static gboolean close_one(Folds* f, gint line) {
    GArray* holding = ranges_holding(f, line);
    gboolean done = FALSE;
    for (guint k = 0; k < holding->len && !done; k++) {
        FoldRange* r = range_at(f, g_array_index(holding, guint, k));
        if (folded_index_at(f, r->start) >= 0) continue;
        fold_range(f, r);
        done = TRUE;
    }
    g_array_unref(holding);
    return done;
}

static gboolean close_levels(Folds* f, gint line) {
    GArray* holding = ranges_holding(f, line);
    for (guint k = 0; k < holding->len; k++) fold_range(f, range_at(f, g_array_index(holding, guint, k)));
    gboolean any = holding->len > 0;
    g_array_unref(holding);
    return any;
}

/* zO: the fold on the cursor line and every fold inside it */
static gboolean open_levels(Folds* f, gint line) {
    gint i = folded_index_at(f, line);
    if (i < 0) return FALSE;
    Folded* fd = g_ptr_array_index(f->folded, i);
    return open_between(f, line, line + fd->lines);
}

static gboolean step(Folds* f, gint line, gboolean forward) {
    gint target = -1;
    for (guint i = 0; i < f->ranges->len; i++) {
        const FoldRange* r = range_at(f, i);
        if (forward && r->start > line) {
            gint s = 0;
            if (folded_hiding(f, r->start, &s) != NULL) continue;
            target = r->start;
            break;
        }
        if (!forward && r->end < line && r->end > target) target = r->end;
    }
    if (target < 0) return FALSE;
    gint s = 0;
    if (!forward && folded_hiding(f, target, &s) != NULL) target = s;
    if (target == line) return FALSE;
    place_cursor_line(f, target, 0);
    return TRUE;
}

gboolean editor_fold_run(EditorTab* tab, EditorFoldAction action) {
    Folds* f = folds_of(tab);
    if (f == NULL) return FALSE;
    gint line = 0;
    cursor(f, &line, NULL);
    gboolean done = FALSE;
    switch (action) {
        case EDITOR_FOLD_TOGGLE: {
            gint i = folded_index_at(f, line);
            if (i >= 0) folded_remove(f, (guint)i);
            done = i >= 0 || close_one(f, line);
            break;
        }
        case EDITOR_FOLD_CLOSE: done = close_one(f, line); break;
        case EDITOR_FOLD_OPEN: {
            gint i = folded_index_at(f, line);
            if (i >= 0) folded_remove(f, (guint)i);
            done = i >= 0;
            break;
        }
        case EDITOR_FOLD_TOGGLE_ALL_LEVELS:
            done = folded_index_at(f, line) >= 0 ? open_levels(f, line) : close_levels(f, line);
            break;
        case EDITOR_FOLD_CLOSE_ALL_LEVELS: done = close_levels(f, line); break;
        case EDITOR_FOLD_OPEN_ALL_LEVELS: done = open_levels(f, line); break;
        case EDITOR_FOLD_CLOSE_EVERYTHING:
            for (guint i = 0; i < f->ranges->len; i++) fold_range(f, range_at(f, i));
            done = f->ranges->len > 0;
            break;
        case EDITOR_FOLD_OPEN_EVERYTHING:
            done = f->folded->len > 0 || f->ranges->len > 0;
            open_between(f, 0, G_MAXINT);
            break;
        case EDITOR_FOLD_NEXT: return step(f, line, TRUE);
        case EDITOR_FOLD_PREVIOUS: return step(f, line, FALSE);
    }
    refresh(f);
    return done;
}

/* --- Notepad and Emacs keys --- */

typedef enum {
    PREFIX_NONE = 0,
    PREFIX_C_C,
    PREFIX_C_C_AT
} Prefix;

static Prefix prefix_of(EditorTab* tab) {
    return (Prefix)GPOINTER_TO_INT(g_object_get_data(G_OBJECT(tab->view), PREFIX_KEY));
}

static void set_prefix(EditorTab* tab, Prefix p) {
    g_object_set_data(G_OBJECT(tab->view), PREFIX_KEY, GINT_TO_POINTER(p));
}

static void run_key(EditorTab* tab, EditorFoldAction action) {
    if (!editor_fold_run(tab, action)) editor_mode_message(tab, _("No fold here"));
}

static gboolean is_letter(guint keyval, guint lower) {
    return gdk_keyval_to_lower(keyval) == lower;
}

/* LaTeX tabs have their own C-c prefix, which hands C-c @ over */
static gboolean latex_owns_c_c(EditorTab* tab) {
    if (tab->path == NULL || code_lang_from_name(tab->path) != CODE_LANG_LATEX) return FALSE;
    const gchar* dot = strrchr(tab->path, '.');
    return dot == NULL || g_ascii_strcasecmp(dot, ".bib") != 0;
}

void editor_fold_emacs_prefix(EditorTab* tab) {
    if (tab == NULL || tab->view == NULL) return;
    set_prefix(tab, PREFIX_C_C_AT);
    editor_mode_message(tab, "C-c @-");
}

/* hideshow: C-c @ C-c / C-e toggle, C-h / C-d hide, C-s show, C-M-h / C-t
 * hide all, C-M-s / C-a show all */
static void emacs_command(EditorTab* tab, guint keyval, gboolean ctrl, gboolean alt) {
    editor_mode_message(tab, "");
    if (ctrl && alt && is_letter(keyval, GDK_KEY_h)) run_key(tab, EDITOR_FOLD_CLOSE_EVERYTHING);
    else if (ctrl && alt && is_letter(keyval, GDK_KEY_s)) run_key(tab, EDITOR_FOLD_OPEN_EVERYTHING);
    else if (ctrl && (is_letter(keyval, GDK_KEY_c) || is_letter(keyval, GDK_KEY_e))) run_key(tab, EDITOR_FOLD_TOGGLE);
    else if (ctrl && (is_letter(keyval, GDK_KEY_h) || is_letter(keyval, GDK_KEY_d))) run_key(tab, EDITOR_FOLD_CLOSE);
    else if (ctrl && is_letter(keyval, GDK_KEY_s)) run_key(tab, EDITOR_FOLD_OPEN);
    else if (ctrl && is_letter(keyval, GDK_KEY_t)) run_key(tab, EDITOR_FOLD_CLOSE_EVERYTHING);
    else if (ctrl && is_letter(keyval, GDK_KEY_a)) run_key(tab, EDITOR_FOLD_OPEN_EVERYTHING);
    else if (ctrl && is_letter(keyval, GDK_KEY_g)) editor_mode_message(tab, "Quit");
    else editor_mode_message(tab, "C-c @: C-c, C-h, C-s, C-M-h or C-M-s");
}

static gboolean emacs_key(EditorTab* tab, EditorModeState* st, guint keyval, GdkModifierType state) {
    gboolean ctrl = (state & GDK_CONTROL_MASK) != 0;
    gboolean alt = (state & GDK_ALT_MASK) != 0;
    Prefix prefix = prefix_of(tab);
    if (prefix != PREFIX_NONE) {
        set_prefix(tab, PREFIX_NONE);
        if (prefix == PREFIX_C_C_AT) {
            emacs_command(tab, keyval, ctrl, alt);
        } else if (!ctrl && !alt && keyval == GDK_KEY_at) {
            editor_fold_emacs_prefix(tab);
        } else {
            editor_mode_message(tab, ctrl && is_letter(keyval, GDK_KEY_g) ? "Quit" : "C-c: C-c @ for folds");
        }
        return TRUE;
    }
    if (ctrl && !alt && is_letter(keyval, GDK_KEY_c) && st->emacs_prefix == EMACS_PREFIX_NONE &&
        st->emacs_mini_mode == EMACS_MINI_NONE && !latex_owns_c_c(tab)) {
        set_prefix(tab, PREFIX_C_C);
        editor_mode_message(tab, "C-c-");
        return TRUE;
    }
    return FALSE;
}

/* Ctrl+Shift+[ / ], and the second key of Ctrl+K: Ctrl+L, Ctrl+[, Ctrl+],
 * Ctrl+0, Ctrl+J */
static gboolean notepad_key(EditorTab* tab, EditorModeState* st, guint keyval, GdkModifierType state) {
    gboolean ctrl = (state & GDK_CONTROL_MASK) != 0;
    gboolean shift = (state & GDK_SHIFT_MASK) != 0;
    gboolean alt = (state & GDK_ALT_MASK) != 0;
    if (!ctrl || alt) return FALSE;
    if (st->np_chord_k) {
        EditorFoldAction action;
        if (is_letter(keyval, GDK_KEY_l)) action = EDITOR_FOLD_TOGGLE;
        else if (keyval == GDK_KEY_bracketleft) action = EDITOR_FOLD_CLOSE_ALL_LEVELS;
        else if (keyval == GDK_KEY_bracketright) action = EDITOR_FOLD_OPEN_ALL_LEVELS;
        else if (keyval == GDK_KEY_0 || keyval == GDK_KEY_agrave) action = EDITOR_FOLD_CLOSE_EVERYTHING;
        else if (is_letter(keyval, GDK_KEY_j)) action = EDITOR_FOLD_OPEN_EVERYTHING;
        else return FALSE;
        st->np_chord_k = FALSE;
        editor_mode_message(tab, "");
        run_key(tab, action);
        return TRUE;
    }
    if (shift && (keyval == GDK_KEY_braceleft || keyval == GDK_KEY_bracketleft)) {
        run_key(tab, EDITOR_FOLD_CLOSE);
        return TRUE;
    }
    if (shift && (keyval == GDK_KEY_braceright || keyval == GDK_KEY_bracketright)) {
        run_key(tab, EDITOR_FOLD_OPEN);
        return TRUE;
    }
    return FALSE;
}

gboolean editor_fold_claims_key(EditorTab* tab, guint keyval, GdkModifierType state) {
    if (tab == NULL || tab->mode_state == NULL || folds_of(tab) == NULL) return FALSE;
    gboolean ctrl = (state & GDK_CONTROL_MASK) != 0;
    if (ctrl && is_letter(keyval, GDK_KEY_q)) return FALSE; /* Ctrl+Q always quits */
    EditorModeState* st = tab->mode_state;
    if (tab->mode == EDITOR_MODE_EMACS) return prefix_of(tab) != PREFIX_NONE;
    return tab->mode == EDITOR_MODE_NOTEPAD && st->np_chord_k && ctrl &&
           (keyval == GDK_KEY_0 || keyval == GDK_KEY_agrave || is_letter(keyval, GDK_KEY_j) ||
            is_letter(keyval, GDK_KEY_l) || keyval == GDK_KEY_bracketleft || keyval == GDK_KEY_bracketright);
}

gboolean editor_fold_handle_key(EditorTab* tab, guint keyval, GdkModifierType state) {
    if (tab == NULL || tab->mode_state == NULL || folds_of(tab) == NULL) return FALSE;
    if ((keyval >= GDK_KEY_Shift_L && keyval <= GDK_KEY_Hyper_R) || keyval == GDK_KEY_ISO_Level3_Shift) {
        return FALSE;
    }
    EditorModeState* st = tab->mode_state;
    switch (tab->mode) {
        case EDITOR_MODE_NOTEPAD: return notepad_key(tab, st, keyval, state);
        case EDITOR_MODE_EMACS: return emacs_key(tab, st, keyval, state);
        default: return FALSE;
    }
}

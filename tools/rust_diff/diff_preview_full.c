/* Differential test of preview_full (tools/rust_difftest.sh
 * src/preview/preview_full.c), on the frame of gtk_side.h.
 *
 * Each round: an AppData whose window holds the dialog overlay and, in it,
 * the bar put above a label by preview_full_wrap() (or no bar, a sixth of
 * the rounds: every call does nothing, wanted is FALSE),
 * APP_EVENT_PREVIEW_STALE counted. Random steps: update (bytes), its
 * count form (bytes, pages, slides, an unknown unit), update_shown (a doc
 * with some slides drawn or all, NULL), with paths among three and NULL, shown
 * below, at and past the total, small counts (1 to 3), negative, 0 and 1 (singular and plural), totals around the confirmation
 * limits (64 MB, 100 pages or slides); reset with a path; the button
 * clicked (half the time on a 5 GB file): above a limit its dialog is answered from the loop
 * app_dialog_run() runs (Load, Cancel, dismissed, or another file shown
 * while it is open, then Load). Compared after each step: the wrap's
 * widget tree (the bar shown, its label, the button's sensitivity), the
 * dialog's widget tree when one came, wanted for each path and NULL, the
 * events counted; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/preview_full.h"
#include "core/app_events.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

GtkWidget* c_preview_full_wrap(AppData* app, GtkWidget* content);
void c_preview_full_update(AppData* app, const gchar* path, gint64 shown, gint64 total);
void c_preview_full_update_count(AppData* app, const gchar* path, gint64 shown, gint64 total, PreviewFullUnit unit);
void c_preview_full_update_shown(AppData* app, const gchar* path, const PreviewDoc* doc, gint64 text_shown,
                                 gint64 total);
gboolean c_preview_full_wanted(AppData* app, const gchar* path);
void c_preview_full_reset(AppData* app, const gchar* path);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const PATHS[] = { "/tmp/a.txt", "/tmp/b.pdf", "/tmp/ü c.pptx", NULL };
static const gint64 TOTALS[] = { 0, 1, 99, 100, 101, 1000, 4096, 1048576, 64 * 1024 * 1024, 64 * 1024 * 1024 + 1,
                                 (gint64)5 << 30 };

static gint stale;
static GtkWidget* win;
static AppData* app;
static GString* events;
static gint answer;

static void on_stale(AppData* a) {
    (void)a;
    stale++;
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

/* The dialog answered from the loop app_dialog_run() runs */
static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_type(gtk_window_get_child(GTK_WINDOW(win)), APP_TYPE_DIALOG);
    if (dialog == NULL) {
        g_string_append(events, "[no dialog yet]");
        return G_SOURCE_CONTINUE;
    }
    gchar* dump = widget_dump(dialog);
    g_string_append_printf(events, "[dialog\n%s][answer %d]", dump, answer);
    g_free(dump);
    switch (answer) {
    case 0: app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK); break;
    case 1: app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_CANCEL); break;
    case 2: app_dialog_dismiss_top(GTK_WINDOW(win)); break;
    default:
        /* Another preview while the dialog is open, then Load */
        CALL(preview_full_update)(app, "/tmp/other.txt", 1, 2);
        app_dialog_response(APP_DIALOG(dialog), APP_RESPONSE_OK);
        break;
    }
    return G_SOURCE_REMOVE;
}

static gchar* state(gpointer data) {
    GtkWidget* wrap = data;
    GString* s = g_string_new(NULL);
    if (wrap != NULL) {
        gchar* dump = widget_dump(wrap);
        g_string_append(s, dump);
        g_free(dump);
    }
    g_string_append(s, "wanted");
    for (guint i = 0; i < G_N_ELEMENTS(PATHS); i++) g_string_append_printf(s, " %d", CALL(preview_full_wanted)(app, PATHS[i]));
    g_string_append_printf(s, " other %d stale %d\n", CALL(preview_full_wanted)(app, "/tmp/other.txt"), stale);
    return g_string_free(s, FALSE);
}

static GtkWidget* find_button(GtkWidget* root) {
    return find_type(root, GTK_TYPE_BUTTON);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        stale = 0;
        app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 700, 500);
        GtkWidget* content = gtk_label_new("the preview");
        gboolean has = gtk_side_pick(6) > 0;
        GtkWidget* wrap = has ? CALL(preview_full_wrap)(app, content) : NULL;
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(has ? wrap : content));
        app->window = GTK_WINDOW(win);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_set_state(state, wrap);
        gtk_side_wait(win, 30);
        gint steps = 3 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(events, 0);
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(10);
            const gchar* path = GTK_SIDE_SOME(PATHS);
            gint64 total = TOTALS[gtk_side_pick(G_N_ELEMENTS(TOTALS))];
            gint pick = gtk_side_pick(7);
            gint64 shown = pick == 0 ? -1 : pick == 1 ? total : pick == 2 ? total + 1 : pick == 3 ? 0 : pick == 4 ? 1
                         : total > 1 ? gtk_side_pick(total > 1000000 ? 1000000 : (gint)total) : 0;
            switch (what) {
            case 0:
            case 1:
                g_string_append_printf(s, "update %s %" G_GINT64_FORMAT "/%" G_GINT64_FORMAT, path ? path : "NULL", shown, total);
                CALL(preview_full_update)(app, path, shown, total);
                break;
            case 2:
            case 3: {
                gint unit = gtk_side_pick(7) == 0 ? 3 : gtk_side_pick(3);
                g_string_append_printf(s, "count %s %" G_GINT64_FORMAT "/%" G_GINT64_FORMAT " unit %d", path ? path : "NULL", shown, total, unit);
                CALL(preview_full_update_count)(app, path, shown, total, (PreviewFullUnit)unit);
                break;
            }
            case 4: {
                PreviewDoc* doc = gtk_side_pick(3) == 0 ? NULL : preview_doc_new();
                if (doc != NULL) {
                    doc->parts = (guint)gtk_side_pick(150);
                    doc->parts_drawn = gtk_side_pick(3) == 0 ? doc->parts : (guint)gtk_side_pick(150);
                }
                g_string_append_printf(s, "shown %s doc %u/%u text %" G_GINT64_FORMAT "/%" G_GINT64_FORMAT,
                                       path ? path : "NULL", doc ? doc->parts_drawn : 0, doc ? doc->parts : 0, shown, total);
                CALL(preview_full_update_shown)(app, path, doc, shown, total);
                if (doc != NULL) preview_doc_free(doc);
                break;
            }
            case 6: {
                /* Small counts: singular and plural forms */
                static const gint64 small[] = { 1, 2, 3 };
                gint64 t = small[gtk_side_pick(3)];
                gint64 sh = gtk_side_pick(2);
                gint unit = gtk_side_pick(3);
                g_string_append_printf(s, "small %s %" G_GINT64_FORMAT "/%" G_GINT64_FORMAT " unit %d", path ? path : "NULL", sh, t, unit);
                CALL(preview_full_update_count)(app, path, sh, t, (PreviewFullUnit)unit);
                break;
            }
            case 5:
                g_string_append_printf(s, "reset %s", path ? path : "NULL");
                CALL(preview_full_reset)(app, path);
                break;
            default: {
                GtkWidget* button = has ? find_button(wrap) : NULL;
                answer = gtk_side_pick(4);
                g_string_append_printf(s, "click (answer %d)", answer);
                /* Half the clicks on a large file: a dialog */
                if (gtk_side_pick(2) == 0) {
                    g_string_append(s, " large");
                    CALL(preview_full_update)(app, "/tmp/a.txt", 1, (gint64)5 << 30);
                }
                if (button != NULL) {
                    guint id = g_timeout_add(5, drive, NULL);
                    gint before = stale;
                    g_signal_emit_by_name(button, "clicked");
                    /* No dialog: the timeout is still there */
                    GSource* src = g_main_context_find_source_by_id(NULL, id);
                    if (src != NULL && !g_source_is_destroyed(src)) g_source_remove(id);
                    g_string_append_printf(s, " stale +%d", stale - before);
                }
                break;
            }
            }
            gtk_side_wait(win, 20);
            g_string_append_printf(s, "\nevents %s\n", events->str);
            gchar* st = state(wrap);
            g_string_append(s, st);
            g_free(st);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 20);
        /* app kept: the bar's data went with the box */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "preview_full", run);
}

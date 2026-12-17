/* Differential test of dialog (tools/rust_difftest.sh src/widgets/dialog.c
 * tools/rust_diff/dialog_old.c: the old C with its type renamed CAppDialog
 * and its functions c_app_dialog_*, as both types live in one process),
 * run under xvfb-run. Each side has a window of its own whose child is its
 * overlay (app_dialog_window_overlay_new() around a box with an entry and
 * a button), and a window without one; then the same random steps: dialogs
 * made (titles NULL, empty or not; the side's window, the one without an
 * overlay or NULL; 0 to 3 buttons with mnemonics and responses, known or
 * not, 0 too), buttons added, defaults set (dismissing responses, a button
 * styled destructive or suggested already, one that is not there), widths,
 * entries put in the content area, presented (twice too), destroyed (shown
 * or never shown), responses emitted, Escape and another key sent to the
 * key controller, buttons clicked, is_open() and dismiss_top() (on NULL
 * too), app_dialog_run() ended from an idle (a click, Escape, dismiss_top
 * or a response) with a widget to focus or not, the focus moved in the
 * window, every function on NULL and on a widget that is not a dialog.
 * Compared after each step: the results (widgets by their path in the
 * window), the responses emitted, the window's focus and default widget,
 * is_open(), the overlay's widget tree with can-focus (the C type name
 * written as the Rust's), each dialog's state, and every message logged
 * (the old names written as the new).
 *
 * usage: run <rounds> <seed> (DIFF_SHOW set: each step's state printed) */
#include "widgets/dialog.h"
#include "widget_dump.h"

GtkWidget* c_app_dialog_window_overlay_new(GtkWidget* content);
GtkWidget* c_app_dialog_new(const gchar* title, GtkWindow* parent, const gchar* first_button_label, ...);
GtkWidget* c_app_dialog_get_content_area(AppDialog* dialog);
GtkWidget* c_app_dialog_add_button(AppDialog* dialog, const gchar* label, gint response);
void c_app_dialog_set_default_response(AppDialog* dialog, gint response);
GtkWidget* c_app_dialog_get_widget_for_response(AppDialog* dialog, gint response);
void c_app_dialog_set_width(AppDialog* dialog, gint width);
void c_app_dialog_response(AppDialog* dialog, gint response);
void c_app_dialog_present(AppDialog* dialog);
void c_app_dialog_destroy(AppDialog* dialog);
gint c_app_dialog_run(AppDialog* dialog, GtkWidget* focus);
gboolean c_app_dialog_is_open(GtkWindow* window);
void c_app_dialog_dismiss_top(GtkWindow* window);

static GRand* rnd;
static guint64 checks, differences;
static GString* logs[2];
static gint side;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

/* The old names written as the new ones */
static gchar* normalize(const gchar* s) {
    static const gchar* const FROM[] = {"c_app_dialog_", "C_APP_IS_DIALOG", "CAppDialog"};
    static const gchar* const TO[] = {"app_dialog_", "APP_IS_DIALOG", "AppDialog"};
    gchar* out = g_strdup(s);
    for (guint i = 0; i < G_N_ELEMENTS(FROM); i++) {
        gchar** parts = g_strsplit(out, FROM[i], -1);
        g_free(out);
        out = g_strjoinv(TO[i], parts);
        g_strfreev(parts);
    }
    return out;
}

static GLogWriterOutput on_log(GLogLevelFlags level, const GLogField* fields, gsize n, gpointer data) {
    (void)data;
    const gchar *domain = "-", *message = "";
    for (gsize i = 0; i < n; i++) {
        if (g_strcmp0(fields[i].key, "GLIB_DOMAIN") == 0) domain = fields[i].value;
        if (g_strcmp0(fields[i].key, "MESSAGE") == 0) message = fields[i].value;
    }
    gchar* m = normalize(message);
    g_string_append_printf(logs[side], "[log %s %d %s]", domain, level & G_LOG_LEVEL_MASK, m);
    g_free(m);
    return G_LOG_WRITER_HANDLED;
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    gchar* nc = normalize(c);
    if (g_strcmp0(nc, r) != 0) {
        differences++;
        if (differences < 4) g_print("DIFF %s round %u\n  C:    %.5000s\n  Rust: %.5000s\n", what, round, nc, r);
    }
    g_free(nc);
}

/* Where w is: child indexes from the root, or "none" / "outside" */
static void path_of(GString* s, GtkWidget* w, GtkWidget* root) {
    if (w == NULL) {
        g_string_append(s, "none");
        return;
    }
    GArray* idx = g_array_new(FALSE, FALSE, sizeof(gint));
    GtkWidget* cur = w;
    while (cur != NULL && cur != root) {
        gint i = 0;
        for (GtkWidget* c = gtk_widget_get_prev_sibling(cur); c != NULL; c = gtk_widget_get_prev_sibling(c)) i++;
        g_array_prepend_val(idx, i);
        cur = gtk_widget_get_parent(cur);
    }
    if (cur == NULL) g_string_append_printf(s, "outside(%s)", G_OBJECT_TYPE_NAME(w));
    else {
        g_string_append(s, "root");
        for (guint i = 0; i < idx->len; i++) g_string_append_printf(s, "/%d", g_array_index(idx, gint, i));
        g_string_append_printf(s, "(%s)", G_OBJECT_TYPE_NAME(w));
    }
    g_array_unref(idx);
}

typedef struct {
    GtkWidget* window;
    GtkWidget* bare; /* a window whose child is not an overlay */
    GtkWidget* overlay;
    GtkWidget* entry;
    GtkWidget* button;
    GPtrArray* dialogs; /* alive: presented ones are the overlay's, others ours */
    GPtrArray* shown;   /* parallel: TRUE once presented */
} Side;

static Side sides[2];
/* The response of the last button added (a default often set to it) */
static gint last_added;

static void on_response(GtkWidget* dialog, gint response, gpointer data) {
    (void)dialog;
    g_string_append_printf(logs[GPOINTER_TO_INT(data)], "[response %d]", response);
}

static void call_new(gint k, const gchar* title, GtkWindow* parent, gint nb, const gchar** labels, const gint* responses) {
    GtkWidget* d;
    GtkWidget* (*fn)(const gchar*, GtkWindow*, const gchar*, ...) = k == 0 ? c_app_dialog_new : app_dialog_new;
    switch (nb) {
    case 0: d = fn(title, parent, NULL); break;
    case 1: d = fn(title, parent, labels[0], responses[0], NULL); break;
    case 2: d = fn(title, parent, labels[0], responses[0], labels[1], responses[1], NULL); break;
    default: d = fn(title, parent, labels[0], responses[0], labels[1], responses[1], labels[2], responses[2], NULL); break;
    }
    g_string_append_printf(logs[k], "new floating %d refs %u ", g_object_is_floating(d), G_OBJECT(d)->ref_count);
    g_signal_connect(d, "response", G_CALLBACK(on_response), GINT_TO_POINTER(k));
    /* Whether it can be shown (its window has the overlay) */
    g_object_set_data(G_OBJECT(d), "harness-showable", GINT_TO_POINTER(parent == GTK_WINDOW(sides[k].window)));
    g_ptr_array_add(sides[k].dialogs, d);
    g_ptr_array_add(sides[k].shown, GINT_TO_POINTER(0));
}

static gboolean on_run_idle(gpointer data) {
    gint what = GPOINTER_TO_INT(data) & 0xff;
    gint k = GPOINTER_TO_INT(data) >> 8;
    Side* s = &sides[k];
    gpointer top = s->dialogs->pdata[s->dialogs->len - 1];
    switch (what) {
    case 0: (k == 0 ? c_app_dialog_dismiss_top : app_dialog_dismiss_top)(GTK_WINDOW(s->window)); break;
    case 1: (k == 0 ? c_app_dialog_response : app_dialog_response)(top, 7); break;
    default: {
        GtkWidget* b = (k == 0 ? c_app_dialog_get_widget_for_response : app_dialog_get_widget_for_response)(top, APP_RESPONSE_OK);
        if (b != NULL) g_signal_emit_by_name(b, "clicked");
        else (k == 0 ? c_app_dialog_response : app_dialog_response)(top, APP_RESPONSE_OK);
        break;
    }
    }
    return G_SOURCE_REMOVE;
}

/* The key controller of a dialog */
static GtkEventController* key_controller(GtkWidget* d) {
    GListModel* list = gtk_widget_observe_controllers(d);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) found = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static gchar* state(gint k) {
    Side* s = &sides[k];
    GString* out = g_string_new(logs[k]->str);
    g_string_append(out, "\nfocus ");
    path_of(out, gtk_window_get_focus(GTK_WINDOW(s->window)), s->window);
    g_string_append(out, " default ");
    path_of(out, gtk_window_get_default_widget(GTK_WINDOW(s->window)), s->window);
    g_string_append_printf(out, " open %d bare-open %d\n", (k == 0 ? c_app_dialog_is_open : app_dialog_is_open)(GTK_WINDOW(s->window)),
                           (k == 0 ? c_app_dialog_is_open : app_dialog_is_open)(GTK_WINDOW(s->bare)));
    gchar* tree = widget_dump(s->overlay);
    g_string_append(out, tree);
    g_free(tree);
    for (guint i = 0; i < s->dialogs->len; i++) {
        GtkWidget* d = s->dialogs->pdata[i];
        g_string_append_printf(out, "dialog %u shown %d can-focus %d refs %u parent ", i, GPOINTER_TO_INT(s->shown->pdata[i]),
                               gtk_widget_get_can_focus(d), G_OBJECT(d)->ref_count);
        path_of(out, d, s->window);
        g_string_append_c(out, '\n');
        if (!GPOINTER_TO_INT(s->shown->pdata[i])) {
            gchar* t = widget_dump(d);
            g_string_append(out, t);
            g_free(t);
        }
    }
    return g_string_free(out, FALSE);
}

static const gchar* const LABELS[] = {"_OK", "_Cancel", "Delete", "_Yes", "No", "Apply __now", "", "Close"};
static const gint RESPONSES[] = {APP_RESPONSE_OK,  APP_RESPONSE_CANCEL, APP_RESPONSE_DELETE_EVENT, APP_RESPONSE_YES,
                                 APP_RESPONSE_NO,  APP_RESPONSE_REJECT, APP_RESPONSE_ACCEPT,       APP_RESPONSE_APPLY,
                                 APP_RESPONSE_CLOSE, 0,                 1,                         42};

static void test_one(guint round) {
    for (gint k = 0; k < 2; k++) {
        Side* s = &sides[k];
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        s->entry = gtk_entry_new();
        s->button = gtk_button_new_with_label("content");
        gtk_box_append(GTK_BOX(box), s->entry);
        gtk_box_append(GTK_BOX(box), s->button);
        s->overlay = (k == 0 ? c_app_dialog_window_overlay_new : app_dialog_window_overlay_new)(box);
        s->window = widget_dump_window(s->overlay);
        s->bare = gtk_window_new();
        gtk_window_set_child(GTK_WINDOW(s->bare), gtk_label_new("bare"));
        s->dialogs = g_ptr_array_new();
        s->shown = g_ptr_array_new();
        if (pick(2)) gtk_widget_grab_focus(s->entry);
    }
    GtkWidget* not_dialog = g_object_ref_sink(gtk_label_new("x"));
    for (gint step = 1 + pick(30); step > 0; step--) {
        gint what = pick(18);
        gint n = (gint)sides[0].dialogs->len;
        gint di = n > 0 ? pick(n) : -1;
        gint resp = RESPONSES[pick(G_N_ELEMENTS(RESPONSES))];
        const gchar* label = LABELS[pick(G_N_ELEMENTS(LABELS))];
        gint nb = pick(4);
        const gchar* labels[3];
        gint responses[3];
        for (gint i = 0; i < 3; i++) {
            labels[i] = LABELS[pick(G_N_ELEMENTS(LABELS))];
            responses[i] = RESPONSES[pick(G_N_ELEMENTS(RESPONSES))];
        }
        static const gchar* const TITLES[] = {NULL, "", "Delete file?", "A very long title that goes on and on"};
        const gchar* title = TITLES[pick(G_N_ELEMENTS(TITLES))];
        gint where = pick(6); /* 0: NULL, 1: the bare window, else the side's window */
        gint style = pick(4);
        gint width = pick(3) == 0 ? -1 : pick(500);
        gint bad = pick(3); /* for step 16: NULL or not a dialog */
        gint key = pick(2);
        gint idle = pick(3);
        gint focus_kind = pick(3);
        gchar* st[2];
        for (gint k = 0; k < 2; k++) {
            side = k;
            Side* s = &sides[k];
            g_string_truncate(logs[k], 0);
            gpointer d = di >= 0 ? s->dialogs->pdata[di] : NULL;
            if (d == NULL && what >= 1 && what <= 11 && what != 9) what = 0;
            switch (what) {
            case 0: {
                if (n >= 5) break;
                GtkWindow* parent = where == 0 ? NULL : where == 1 ? GTK_WINDOW(s->bare) : GTK_WINDOW(s->window);
                call_new(k, title, parent, nb, labels, responses);
                break;
            }
            case 1: {
                GtkWidget* b = (k == 0 ? c_app_dialog_add_button : app_dialog_add_button)(d, label, resp);
                last_added = resp;
                if (style == 1) gtk_widget_add_css_class(b, "destructive-action");
                if (style == 2) gtk_widget_add_css_class(b, "suggested-action");
                break;
            }
            case 2:
            case 3:
                (k == 0 ? c_app_dialog_set_default_response : app_dialog_set_default_response)(d, key ? last_added : resp);
                break;
            case 4: (k == 0 ? c_app_dialog_set_width : app_dialog_set_width)(d, width); break;
            case 5: {
                GtkWidget* area = (k == 0 ? c_app_dialog_get_content_area : app_dialog_get_content_area)(d);
                g_string_append_printf(logs[k], "area children %d ", widget_dump_count(area, GTK_TYPE_WIDGET));
                if (style < 2) gtk_box_append(GTK_BOX(area), gtk_entry_new());
                break;
            }
            case 6:
            case 7:
                (k == 0 ? c_app_dialog_present : app_dialog_present)(d);
                if (gtk_widget_get_parent(d) != NULL) s->shown->pdata[di] = GINT_TO_POINTER(1);
                break;
            case 8:
                (k == 0 ? c_app_dialog_destroy : app_dialog_destroy)(d);
                g_ptr_array_remove_index(s->dialogs, di);
                g_ptr_array_remove_index(s->shown, di);
                break;
            case 9: (k == 0 ? c_app_dialog_response : app_dialog_response)(d != NULL ? d : NULL, resp); break;
            case 10: {
                GtkEventController* c = key_controller(d);
                gboolean handled = FALSE;
                g_signal_emit_by_name(c, "key-pressed", key ? GDK_KEY_Escape : GDK_KEY_a, 0, 0, &handled);
                g_string_append_printf(logs[k], "key handled %d ", handled);
                break;
            }
            case 11: {
                /* Half the time a button of the dialog clicked, by position */
                gint count = widget_dump_count(d, GTK_TYPE_BUTTON);
                if (key && count > 0) {
                    GtkWidget* nth = widget_dump_nth(d, GTK_TYPE_BUTTON, (width < 0 ? 0 : width) % count);
                    g_string_append(logs[k], "click ");
                    g_signal_emit_by_name(nth, "clicked");
                }
                GtkWidget* b = (k == 0 ? c_app_dialog_get_widget_for_response : app_dialog_get_widget_for_response)(d, resp);
                g_string_append(logs[k], "for response ");
                path_of(logs[k], b, s->window);
                if (b == NULL) {
                    g_string_append(logs[k], " ");
                } else {
                    g_string_append_c(logs[k], ' ');
                    g_signal_emit_by_name(b, "clicked");
                }
                break;
            }
            case 12: (k == 0 ? c_app_dialog_dismiss_top : app_dialog_dismiss_top)(where == 0 ? NULL : GTK_WINDOW(s->window)); break;
            case 13: {
                /* Run the topmost dialog not shown yet, ended from an idle */
                gint i = (gint)s->dialogs->len - 1;
                if (i < 0 || GPOINTER_TO_INT(s->shown->pdata[i])) break;
                gpointer top = s->dialogs->pdata[i];
                if (!g_object_get_data(G_OBJECT(top), "harness-showable")) break;
                g_idle_add(on_run_idle, GINT_TO_POINTER(idle | (k << 8)));
                GtkWidget* focus = focus_kind == 0 ? NULL : focus_kind == 1 ? s->entry : NULL;
                gint r = (k == 0 ? c_app_dialog_run : app_dialog_run)(top, focus);
                g_string_append_printf(logs[k], "run %d ", r);
                if (gtk_widget_get_parent(top) != NULL) s->shown->pdata[i] = GINT_TO_POINTER(1);
                break;
            }
            case 14: gtk_widget_grab_focus(focus_kind == 0 ? s->entry : s->button); break;
            case 15: gtk_window_set_focus(GTK_WINDOW(s->window), NULL); break;
            default: {
                gpointer x = bad == 0 ? NULL : (gpointer)not_dialog;
                (k == 0 ? c_app_dialog_get_content_area : app_dialog_get_content_area)(x);
                (k == 0 ? c_app_dialog_add_button : app_dialog_add_button)(x, "x", 1);
                (k == 0 ? c_app_dialog_set_default_response : app_dialog_set_default_response)(x, 1);
                (k == 0 ? c_app_dialog_get_widget_for_response : app_dialog_get_widget_for_response)(x, 1);
                (k == 0 ? c_app_dialog_set_width : app_dialog_set_width)(x, 1);
                (k == 0 ? c_app_dialog_response : app_dialog_response)(x, 1);
                (k == 0 ? c_app_dialog_present : app_dialog_present)(x);
                (k == 0 ? c_app_dialog_destroy : app_dialog_destroy)(x);
                g_string_append_printf(logs[k], "run %d ", (k == 0 ? c_app_dialog_run : app_dialog_run)(x, NULL));
                break;
            }
            }
            st[k] = state(k);
        }
        if (g_getenv("DIFF_SHOW") != NULL) g_print("step %d: %s\n", what, st[1]);
        gchar* lbl = g_strdup_printf("step %d", what);
        same(lbl, round, st[0], st[1]);
        g_free(lbl);
        g_free(st[0]);
        g_free(st[1]);
    }
    for (gint k = 0; k < 2; k++) {
        Side* s = &sides[k];
        for (guint i = 0; i < s->dialogs->len; i++) {
            if (!GPOINTER_TO_INT(s->shown->pdata[i])) g_object_unref(s->dialogs->pdata[i]);
        }
        g_ptr_array_unref(s->dialogs);
        g_ptr_array_unref(s->shown);
        gtk_window_destroy(GTK_WINDOW(s->window));
        gtk_window_destroy(GTK_WINDOW(s->bare));
    }
    g_object_unref(not_dialog);
    widget_dump_settle();
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    if (rounds == 0) return 0;
    logs[0] = g_string_new(NULL);
    logs[1] = g_string_new(NULL);
    if (!widget_dump_init()) {
        g_printerr("no display: run under xvfb-run\n");
        return 2;
    }
    g_log_set_writer_func(on_log, NULL, NULL);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    g_rand_int(rnd);
    for (guint round = 0; round < rounds; round++) test_one(round);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

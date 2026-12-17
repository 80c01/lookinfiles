/* Differential test of code_kind_drop (tools/rust_difftest.sh
 * src/code/code_kind_drop.c), on the frame of gtk_side.h.
 *
 * Each round: one or two drop-downs in a window, each on a remembered row
 * (NULL, or a row 0 to 14: past the last is row 0), plus the hint label.
 * Random steps: counts set (random, many zeros, sometimes all zero), a key
 * (k / K / another, with Alt, Shift, Control in any mix), the row chosen
 * as a user would (set_selected, sometimes past the end), a drop-down
 * destroyed. Compared after each step: kinds() of each drop-down, its rows
 * (the labels), the row chosen, the remembered row, how many times the
 * changed callback ran, the key's answer, the widget trees (tooltips,
 * classes); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_kind_drop.h"
#include "gtk_side.h"

CodeKindDrop* c_code_kind_drop_new(guint* remembered, CodeKindDropChanged changed, gpointer data);
GtkWidget* c_code_kind_drop_widget(CodeKindDrop* kd);
GtkWidget* c_code_kind_drop_hint_new(void);
guint c_code_kind_drop_kinds(CodeKindDrop* kd);
void c_code_kind_drop_set_counts(CodeKindDrop* kd, const guint* counts);
gboolean c_code_kind_drop_key(CodeKindDrop* kd, guint keyval, GdkModifierType state);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    CodeKindDrop* kd;
    GtkWidget* widget;
    guint remembered;
    gboolean has_remembered;
    gint changed;
} Drop;

static void on_changed(gpointer data) {
    Drop* d = data;
    d->changed++;
}

static void state(Drop* drops, gint n, GtkWidget* hint, GString* s) {
    for (gint i = 0; i < n; i++) {
        Drop* d = &drops[i];
        if (d->widget == NULL) {
            g_string_append_printf(s, "drop %d gone\n", i);
            continue;
        }
        GListModel* m = gtk_drop_down_get_model(GTK_DROP_DOWN(d->widget));
        g_string_append_printf(s, "drop %d: kinds %u selected %u remembered %u changed %d focus-on-click %d rows:", i,
                               CALL(code_kind_drop_kinds)(d->kd), gtk_drop_down_get_selected(GTK_DROP_DOWN(d->widget)),
                               d->remembered, d->changed, gtk_widget_get_focus_on_click(d->widget));
        for (guint r = 0; r < g_list_model_get_n_items(m); r++) {
            g_string_append_printf(s, " [%s]", gtk_string_list_get_string(GTK_STRING_LIST(m), r));
        }
        gchar* dump = widget_dump(d->widget);
        g_string_append_printf(s, "\n%s", dump);
        g_free(dump);
    }
    gchar* dump = widget_dump(hint);
    g_string_append(s, dump);
    g_free(dump);
}

static void run(guint rounds) {
    static const guint KEYS[] = {GDK_KEY_k, GDK_KEY_K, GDK_KEY_k, GDK_KEY_K, GDK_KEY_j, GDK_KEY_Down};
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win = gtk_window_new();
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_window_set_child(GTK_WINDOW(win), box);
        Drop drops[2] = {0};
        gint n = 1 + gtk_side_pick(2);
        for (gint i = 0; i < n; i++) {
            Drop* d = &drops[i];
            d->has_remembered = gtk_side_pick(4) != 0;
            d->remembered = (guint)gtk_side_pick(15);
            d->kd = CALL(code_kind_drop_new)(d->has_remembered ? &d->remembered : NULL,
                                             gtk_side_pick(5) == 0 ? NULL : on_changed, d);
            d->widget = CALL(code_kind_drop_widget)(d->kd);
            g_object_add_weak_pointer(G_OBJECT(d->widget), (gpointer*)&d->widget);
            gtk_box_append(GTK_BOX(box), d->widget);
        }
        GtkWidget* hint = CALL(code_kind_drop_hint_new)();
        gtk_box_append(GTK_BOX(box), hint);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 30);
        GString* s = g_string_new("build\n");
        state(drops, n, hint, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(10);
            gint k = gtk_side_pick(n);
            Drop* d = &drops[k];
            g_string_append_printf(s, "step %d on %d: ", what, k);
            switch (what) {
            case 0:
            case 1: { /* counts */
                guint counts[CODE_SYM_N_KINDS];
                gboolean none = gtk_side_pick(6) == 0;
                for (gint c = 0; c < CODE_SYM_N_KINDS; c++) {
                    counts[c] = none || gtk_side_pick(2) == 0 ? 0 : (guint)gtk_side_pick(40);
                    g_string_append_printf(s, "%u ", counts[c]);
                }
                if (d->widget != NULL) CALL(code_kind_drop_set_counts)(d->kd, counts);
                break;
            }
            case 2:
            case 3:
            case 4:
            case 5: { /* a key */
                guint keyval = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType st = 0;
                if (gtk_side_pick(5) != 0) st |= GDK_ALT_MASK;
                if (gtk_side_pick(2) == 0) st |= GDK_SHIFT_MASK;
                if (gtk_side_pick(6) == 0) st |= GDK_CONTROL_MASK;
                if (gtk_side_pick(8) == 0) st |= GDK_SUPER_MASK;
                g_string_append_printf(s, "key %u state %u", keyval, st);
                if (d->widget != NULL) g_string_append_printf(s, " -> %d", CALL(code_kind_drop_key)(d->kd, keyval, st));
                break;
            }
            case 6:
            case 7: { /* chosen */
                guint row = (guint)gtk_side_pick(15);
                g_string_append_printf(s, "select %u", row);
                if (d->widget != NULL) gtk_drop_down_set_selected(GTK_DROP_DOWN(d->widget), row);
                break;
            }
            case 8: /* destroyed */
                if (gtk_side_pick(3) == 0) {
                    g_string_append(s, "destroy");
                    if (d->widget != NULL) gtk_box_remove(GTK_BOX(box), d->widget);
                    break;
                }
                /* fall through */
            default:
                g_string_append(s, "nothing");
                break;
            }
            gtk_side_wait(win, 5);
            g_string_append_c(s, '\n');
            state(drops, n, hint, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        for (gint i = 0; i < n; i++) {
            if (drops[i].widget != NULL) g_object_remove_weak_pointer(G_OBJECT(drops[i].widget), (gpointer*)&drops[i].widget);
        }
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 10);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_kind_drop", run);
}

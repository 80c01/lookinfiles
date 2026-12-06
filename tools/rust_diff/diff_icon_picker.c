/* Differential test of icon_picker (tools/rust_difftest.sh
 * src/widgets/icon_picker.c), run under xvfb-run: the old C
 * (c_icon_picker_*) and the Rust on the same random pickers: 0 to 30 icons
 * of NOTEBOOK_ICONS (more than a row of 11, repeats too), the selected one
 * NULL, absent or present (the first, a repeat), with or without a
 * callback. Compared: the widget tree (tools/rust_diff/widget_dump.h), the
 * reference handed over (floating, one reference), icon_picker_get_icon()
 * (the very pointer), then after each of 0 to 12 random clicks (activating
 * or deactivating a button, a click on the active one) the callbacks run
 * with their icon and data, the chosen icon and the tree; at the end the
 * picker is destroyed (its callback data freed: no leak, no crash).
 *
 * usage: run <rounds> <seed> (SHOW=1: print each new picker) */
#include "widgets/icon_picker.h"
#include "notes/notebook_icons.h"
#include "widget_dump.h"

GtkWidget* c_icon_picker_new(const gchar* const* icons, const gchar* selected, IconPickerChanged on_changed,
                             gpointer data);
const gchar* c_icon_picker_get_icon(GtkWidget* picker);

static GRand* rnd;
static guint64 checks, differences;
static GString* logs[2];

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) g_print("DIFF %s round %u\n  C:    %.1500s\n  Rust: %.1500s\n", what, round, c, r);
    }
}

static void on_changed(const gchar* icon, gpointer data) {
    GString* log = data;
    g_string_append_printf(log, " changed %p:%s", (void*)icon, icon);
}

static gchar* state(GtkWidget* w, const gchar* icon) {
    gchar* tree = widget_dump(w);
    gchar* s = g_strdup_printf("icon %p %s\n%s", (void*)icon, icon != NULL ? icon : "(null)", tree);
    g_free(tree);
    return s;
}

static void test_one(guint round) {
    gint n_all = 0;
    while (NOTEBOOK_ICONS[n_all] != NULL) n_all++;
    gint n = pick(4) == 0 ? 0 : 1 + pick(30);
    const gchar** icons = g_new0(const gchar*, n + 1);
    for (gint i = 0; i < n; i++) icons[i] = NOTEBOOK_ICONS[pick(3) == 0 ? pick(n_all) : i % n_all];
    const gchar* selected = NULL;
    switch (pick(4)) {
    case 0: break;
    case 1: selected = "no-such-icon"; break;
    default: selected = n > 0 ? icons[pick(n)] : "folder"; break;
    }
    /* Not the same pointer: compared as strings */
    gchar* sel = g_strdup(selected);
    gboolean with_cb = pick(3) > 0;
    GtkWidget* w[2];
    w[0] = c_icon_picker_new(icons, sel, with_cb ? on_changed : NULL, logs[0]);
    w[1] = icon_picker_new(icons, sel, with_cb ? on_changed : NULL, logs[1]);
    gchar* st[2];
    for (gint k = 0; k < 2; k++) {
        GObject* o = G_OBJECT(w[k]);
        g_string_printf(logs[k], "floating %d refs %u", g_object_is_floating(o), o->ref_count);
        g_object_ref_sink(o);
    }
    same("handed over", round, logs[0]->str, logs[1]->str);
    st[0] = state(w[0], c_icon_picker_get_icon(w[0]));
    st[1] = state(w[1], icon_picker_get_icon(w[1]));
    if (g_getenv("SHOW") != NULL) g_print("---- round %u %s\n%.1200s\n", round, logs[1]->str, st[1]);
    same("new", round, st[0], st[1]);
    g_free(st[0]);
    g_free(st[1]);
    for (gint k = pick(13); k > 0; k--) {
        gint b = n > 0 ? pick(n) : 0;
        gboolean on = pick(4) > 0;
        for (gint s = 0; s < 2; s++) {
            g_string_truncate(logs[s], 0);
            GtkWidget* btn = widget_dump_nth(w[s], GTK_TYPE_TOGGLE_BUTTON, b);
            if (btn != NULL) {
                gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(btn), on);
            }
        }
        st[0] = state(w[0], c_icon_picker_get_icon(w[0]));
        st[1] = state(w[1], icon_picker_get_icon(w[1]));
        gchar* a = g_strconcat(logs[0]->str, "\n", st[0], NULL);
        gchar* r = g_strconcat(logs[1]->str, "\n", st[1], NULL);
        same("click", round, a, r);
        g_free(a);
        g_free(r);
        g_free(st[0]);
        g_free(st[1]);
    }
    for (gint k = 0; k < 2; k++) g_object_unref(w[k]);
    g_free(sel);
    g_free(icons);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    if (rounds == 0) return 0;
    if (!widget_dump_init()) {
        g_printerr("no display: run under xvfb-run\n");
        return 2;
    }
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    logs[0] = g_string_new(NULL);
    logs[1] = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) test_one(round);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_string_free(logs[0], TRUE);
    g_string_free(logs[1], TRUE);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

/* Differential test of canvas_props (tools/rust_difftest.sh
 * src/canvas/canvas_props.c), on the frame of gtk_side.h.
 *
 * Each round: a properties panel (callbacks logging, some missing, or none
 * given) as an overlay of a window. Random steps: show_shape() of a random
 * style (colours of the panel, older names, unknown, NULL; fills in and
 * out of range; widths -1..8; rough or clean) with or without the fill
 * row, hide_shape(), show_selection() of a random selection (or NULL, or
 * none selected), a choice of the panel toggled on (colour, fill, width,
 * style), a button clicked (align, distribute, layers, lock, group,
 * ungroup, crop), default_style(), color_name() of a list of names, calls
 * on NULL, the panel freed and made again. Compared after each step: the
 * panel's widget tree (visibility, sensitivity, tooltips, classes), the
 * names of its icons, which choices are active, what the panel draws (the previews of the choices),
 * the callbacks logged with their style; every message logged (but GTK's
 * debug message of each icon drawn).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_props.h"
#include "gtk_side.h"

CanvasProps* c_canvas_props_new(const CanvasPropsCallbacks* cbs, gpointer user_data);
GtkWidget* c_canvas_props_get_widget(CanvasProps* props);
void c_canvas_props_free(CanvasProps* props);
void c_canvas_props_default_style(CanvasShapeStyle* style);
const gchar* c_canvas_props_color_name(const gchar* name);
void c_canvas_props_show_shape(CanvasProps* props, const CanvasShapeStyle* style, gboolean with_fill);
void c_canvas_props_hide_shape(CanvasProps* props);
void c_canvas_props_show_selection(CanvasProps* props, const CanvasPropsSelection* sel);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

static void on_shape_style(const CanvasShapeStyle* st, gpointer d) {
    g_string_append_printf(calls, " style(%s, %d, %d, %d; %d)", st->stroke_color != NULL ? st->stroke_color : "(null)",
                           st->fill, st->stroke_width, st->rough, GPOINTER_TO_INT(d));
}

static void on_align(CanvasAlignOp op, gpointer d) {
    g_string_append_printf(calls, " align(%d; %d)", op, GPOINTER_TO_INT(d));
}

static void on_order(gint where, gpointer d) {
    g_string_append_printf(calls, " order(%d; %d)", where, GPOINTER_TO_INT(d));
}

static void on_lock(gpointer d) {
    g_string_append_printf(calls, " lock(%d)", GPOINTER_TO_INT(d));
}

static void on_group(gboolean group, gpointer d) {
    g_string_append_printf(calls, " group(%d; %d)", group, GPOINTER_TO_INT(d));
}

static void on_crop(gpointer d) {
    g_string_append_printf(calls, " crop(%d)", GPOINTER_TO_INT(d));
}

static const gchar* const NAMES[] = {"fg",      "fg_subtle", "accent",  "error", "success", "warning", "icon_purple",
                                     "danger",  "muted",     "bogus",   "",      "@accent", "FG",      NULL};

static CanvasProps* make(gint n) {
    if (gtk_side_pick(8) == 0) return CALL(canvas_props_new)(NULL, GINT_TO_POINTER(n));
    CanvasPropsCallbacks cbs = {
        gtk_side_pick(6) ? on_shape_style : NULL, gtk_side_pick(6) ? on_align : NULL,
        gtk_side_pick(6) ? on_order : NULL,       gtk_side_pick(6) ? on_lock : NULL,
        gtk_side_pick(6) ? on_group : NULL,       gtk_side_pick(6) ? on_crop : NULL,
    };
    return CALL(canvas_props_new)(&cbs, GINT_TO_POINTER(n));
}

static void collect(GtkWidget* w, GType type, GPtrArray* out) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect(c, type, out);
    }
}

/* The names of the themed icons of the images in w */
static void gicons(GtkWidget* w, GString* s) {
    if (GTK_IS_IMAGE(w) && gtk_image_get_storage_type(GTK_IMAGE(w)) == GTK_IMAGE_GICON) {
        GIcon* icon = gtk_image_get_gicon(GTK_IMAGE(w));
        if (G_IS_THEMED_ICON(icon)) {
            const gchar* const* names = g_themed_icon_get_names(G_THEMED_ICON(icon));
            g_string_append_printf(s, " %s", names[0] != NULL ? names[0] : "-");
        } else {
            g_string_append(s, " ?");
        }
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) gicons(c, s);
}

static void state(GtkWidget* panel, GString* s) {
    gchar* dump = widget_dump(panel);
    g_string_append(s, dump);
    g_free(dump);
    GPtrArray* toggles = g_ptr_array_new();
    collect(panel, GTK_TYPE_TOGGLE_BUTTON, toggles);
    g_string_append(s, "active");
    for (guint i = 0; i < toggles->len; i++) {
        g_string_append_printf(s, " %d", gtk_toggle_button_get_active(g_ptr_array_index(toggles, i)));
    }
    g_ptr_array_unref(toggles);
    g_string_append(s, "\nicons");
    gicons(panel, s);
    gchar* r = widget_dump_render(panel);
    g_string_append_printf(s, "\n%s\n", r);
    g_free(r);
}

/* GTK's debug message of each icon drawn: as many as frames */
static void drop_frame_messages(void) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at;
    while ((at = strstr(gtk_side_log->str, NOISE)) != NULL) {
        g_string_erase(gtk_side_log, at - gtk_side_log->str, sizeof NOISE - 1);
    }
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    gint made = 0;
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 400 + gtk_side_pick(300), 500 + gtk_side_pick(300));
        GtkWidget* overlay = gtk_overlay_new();
        gtk_overlay_set_child(GTK_OVERLAY(overlay), gtk_label_new("page"));
        gtk_window_set_child(GTK_WINDOW(win), overlay);
        CanvasProps* props = make(++made);
        GtkWidget* panel = CALL(canvas_props_get_widget)(props);
        gtk_overlay_add_overlay(GTK_OVERLAY(overlay), panel);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 80);
        GString* s = g_string_new("build\n");
        state(panel, s);
        drop_frame_messages();
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(14);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                CanvasShapeStyle st;
                st.stroke_color = GTK_SIDE_SOME(NAMES);
                st.fill = (CanvasFillStyle)gtk_side_pick(4);
                st.stroke_width = gtk_side_pick(10) - 1;
                st.rough = gtk_side_pick(3);
                gboolean fill = gtk_side_pick(2);
                gboolean null_style = gtk_side_pick(12) == 0;
                g_string_append_printf(s, "show shape %s %d %d %d fill row %d%s",
                                       st.stroke_color != NULL ? st.stroke_color : "(null)", st.fill, st.stroke_width,
                                       st.rough, fill, null_style ? " (NULL style)" : "");
                CALL(canvas_props_show_shape)(props, null_style ? NULL : &st, fill);
                break;
            }
            case 3:
                g_string_append(s, "hide shape");
                CALL(canvas_props_hide_shape)(props);
                break;
            case 4:
            case 5: {
                CanvasPropsSelection sel = {
                    (guint)gtk_side_pick(5), (guint)gtk_side_pick(5), gtk_side_pick(2),
                    gtk_side_pick(2),        gtk_side_pick(2),        gtk_side_pick(2),
                };
                gboolean null_sel = gtk_side_pick(10) == 0;
                g_string_append_printf(s, "selection %u %u %d %d %d %d%s", sel.selected, sel.movable, sel.locked,
                                       sel.groupable, sel.grouped, sel.picture, null_sel ? " (NULL)" : "");
                CALL(canvas_props_show_selection)(props, null_sel ? NULL : &sel);
                break;
            }
            case 6:
            case 7: {
                GPtrArray* all = g_ptr_array_new();
                collect(panel, GTK_TYPE_TOGGLE_BUTTON, all);
                gint k = gtk_side_pick((gint)all->len);
                g_string_append_printf(s, "choice %d", k);
                gtk_toggle_button_set_active(g_ptr_array_index(all, k), TRUE);
                g_ptr_array_unref(all);
                break;
            }
            case 8:
            case 9: {
                GPtrArray* all = g_ptr_array_new();
                collect(panel, GTK_TYPE_BUTTON, all);
                GPtrArray* plain = g_ptr_array_new();
                for (guint j = 0; j < all->len; j++) {
                    if (!GTK_IS_TOGGLE_BUTTON(g_ptr_array_index(all, j))) g_ptr_array_add(plain, g_ptr_array_index(all, j));
                }
                gint k = gtk_side_pick((gint)plain->len);
                g_string_append_printf(s, "click %d", k);
                g_signal_emit_by_name(g_ptr_array_index(plain, k), "clicked");
                g_ptr_array_unref(plain);
                g_ptr_array_unref(all);
                break;
            }
            case 10: {
                CanvasShapeStyle st = {"x", 9, 9, 9};
                CALL(canvas_props_default_style)(&st);
                g_string_append_printf(s, "default %s %d %d %d; names", st.stroke_color, st.fill, st.stroke_width,
                                       st.rough);
                for (guint j = 0; j < G_N_ELEMENTS(NAMES); j++) {
                    g_string_append_printf(s, " %s", CALL(canvas_props_color_name)(NAMES[j]));
                }
                break;
            }
            case 11: {
                g_string_append(s, "NULL calls");
                CanvasShapeStyle st;
                c_canvas_props_default_style(&st);
                CALL(canvas_props_show_shape)(NULL, &st, TRUE);
                CALL(canvas_props_hide_shape)(NULL);
                CanvasPropsSelection sel = {2, 2, 0, 0, 0, 0};
                CALL(canvas_props_show_selection)(NULL, &sel);
                g_string_append_printf(s, " widget %d", CALL(canvas_props_get_widget)(NULL) == NULL);
                break;
            }
            case 12:
                g_string_append(s, "wait");
                gtk_side_wait(win, 60);
                break;
            default:
                g_string_append(s, "free, new");
                gtk_overlay_remove_overlay(GTK_OVERLAY(overlay), panel);
                CALL(canvas_props_free)(props);
                props = make(++made);
                panel = CALL(canvas_props_get_widget)(props);
                gtk_overlay_add_overlay(GTK_OVERLAY(overlay), panel);
                break;
            }
            gtk_side_wait(win, 30);
            g_string_append_c(s, '\n');
            state(panel, s);
            g_string_append_printf(s, "calls%s\n", calls->str);
            g_string_truncate(calls, 0);
            drop_frame_messages();
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 20);
        CALL(canvas_props_free)(props);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_props", run);
}

/* Widget trees as text, for the differential tests of the widget modules
 * (stage 3, docs/rust-port-status.md): the tree the old C builds and the
 * one the Rust builds are dumped and compared. Each widget: its type, name,
 * CSS classes, state (visible, sensitive, focusable, can-target), layout
 * (expand, align, margins, size request), tooltip, its event controllers by
 * type, the properties of the common widget types (labels, buttons, images,
 * entries, boxes, grids, scrolled windows, popovers...), then its children.
 * Header-only, included by tools/rust_diff/diff_<module>.c. */
#ifndef WIDGET_DUMP_H
#define WIDGET_DUMP_H

#include <gtk/gtk.h>

/* Start a harness on Xvfb (run it under xvfb-run): FALSE without a display */
static inline gboolean widget_dump_init(void) {
    return gtk_init_check();
}

/* Let pending idles and redraws run */
static inline void widget_dump_settle(void) {
    for (gint i = 0; i < 50 && g_main_context_iteration(NULL, FALSE); i++) {
    }
}

static inline void widget_dump_props(GString* s, GtkWidget* w) {
#define WD_STR(fmt, v) g_string_append_printf(s, fmt, (v) != NULL ? (v) : "(null)")
    if (GTK_IS_LABEL(w)) {
        GtkLabel* l = GTK_LABEL(w);
        WD_STR(" label[%s]", gtk_label_get_label(l));
        g_string_append_printf(s, " markup %d mnemonic %d wrap %d ellipsize %d xalign %.2f yalign %.2f select %d width-chars %d max %d lines %d justify %d",
                               gtk_label_get_use_markup(l), gtk_label_get_use_underline(l), gtk_label_get_wrap(l),
                               gtk_label_get_ellipsize(l), gtk_label_get_xalign(l), gtk_label_get_yalign(l),
                               gtk_label_get_selectable(l), gtk_label_get_width_chars(l), gtk_label_get_max_width_chars(l),
                               gtk_label_get_lines(l), gtk_label_get_justify(l));
    }
    if (GTK_IS_BUTTON(w)) {
        WD_STR(" button[%s]", gtk_button_get_label(GTK_BUTTON(w)));
        g_string_append_printf(s, " frame %d", gtk_button_get_has_frame(GTK_BUTTON(w)));
        WD_STR(" icon %s", gtk_button_get_icon_name(GTK_BUTTON(w)));
    }
    if (GTK_IS_TOGGLE_BUTTON(w)) {
        g_string_append_printf(s, " active %d", gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(w)));
    }
    if (GTK_IS_CHECK_BUTTON(w)) {
        g_string_append_printf(s, " checked %d", gtk_check_button_get_active(GTK_CHECK_BUTTON(w)));
        WD_STR(" check[%s]", gtk_check_button_get_label(GTK_CHECK_BUTTON(w)));
    }
    if (GTK_IS_MENU_BUTTON(w)) {
        WD_STR(" menubutton[%s]", gtk_menu_button_get_label(GTK_MENU_BUTTON(w)));
        WD_STR(" icon %s", gtk_menu_button_get_icon_name(GTK_MENU_BUTTON(w)));
    }
    if (GTK_IS_IMAGE(w)) {
        GtkImage* im = GTK_IMAGE(w);
        g_string_append_printf(s, " storage %d size %d", gtk_image_get_storage_type(im), gtk_image_get_pixel_size(im));
        if (gtk_image_get_storage_type(im) == GTK_IMAGE_ICON_NAME) WD_STR(" icon %s", gtk_image_get_icon_name(im));
    }
    if (GTK_IS_EDITABLE(w) && !GTK_IS_TEXT(w)) {
        WD_STR(" text[%s]", gtk_editable_get_text(GTK_EDITABLE(w)));
        g_string_append_printf(s, " editable %d width-chars %d", gtk_editable_get_editable(GTK_EDITABLE(w)),
                               gtk_editable_get_width_chars(GTK_EDITABLE(w)));
    }
    if (GTK_IS_ENTRY(w)) {
        WD_STR(" placeholder[%s]", gtk_entry_get_placeholder_text(GTK_ENTRY(w)));
        g_string_append_printf(s, " visibility %d activates %d", gtk_entry_get_visibility(GTK_ENTRY(w)),
                               gtk_entry_get_activates_default(GTK_ENTRY(w)));
    }
    if (GTK_IS_BOX(w)) {
        g_string_append_printf(s, " orient %d spacing %d homog %d",
                               gtk_orientable_get_orientation(GTK_ORIENTABLE(w)), gtk_box_get_spacing(GTK_BOX(w)),
                               gtk_box_get_homogeneous(GTK_BOX(w)));
    }
    if (GTK_IS_GRID(w)) {
        g_string_append_printf(s, " rowsp %d colsp %d", gtk_grid_get_row_spacing(GTK_GRID(w)),
                               gtk_grid_get_column_spacing(GTK_GRID(w)));
    }
    GtkWidget* parent = gtk_widget_get_parent(w);
    if (parent != NULL && GTK_IS_GRID(parent)) {
        gint c, r, cw, rh;
        gtk_grid_query_child(GTK_GRID(parent), w, &c, &r, &cw, &rh);
        g_string_append_printf(s, " at %d,%d %dx%d", c, r, cw, rh);
    }
    if (GTK_IS_SCROLLED_WINDOW(w)) {
        GtkPolicyType h, v;
        gtk_scrolled_window_get_policy(GTK_SCROLLED_WINDOW(w), &h, &v);
        g_string_append_printf(s, " policy %d,%d propagate %d,%d min %d,%d", h, v,
                               gtk_scrolled_window_get_propagate_natural_width(GTK_SCROLLED_WINDOW(w)),
                               gtk_scrolled_window_get_propagate_natural_height(GTK_SCROLLED_WINDOW(w)),
                               gtk_scrolled_window_get_min_content_width(GTK_SCROLLED_WINDOW(w)),
                               gtk_scrolled_window_get_min_content_height(GTK_SCROLLED_WINDOW(w)));
    }
    if (GTK_IS_POPOVER(w)) {
        g_string_append_printf(s, " autohide %d arrow %d pos %d", gtk_popover_get_autohide(GTK_POPOVER(w)),
                               gtk_popover_get_has_arrow(GTK_POPOVER(w)), gtk_popover_get_position(GTK_POPOVER(w)));
    }
    if (GTK_IS_REVEALER(w)) {
        g_string_append_printf(s, " reveal %d", gtk_revealer_get_reveal_child(GTK_REVEALER(w)));
    }
    if (GTK_IS_STACK(w)) {
        WD_STR(" page %s", gtk_stack_get_visible_child_name(GTK_STACK(w)));
    }
    if (GTK_IS_PANED(w)) {
        g_string_append_printf(s, " orient %d wide %d resize %d,%d shrink %d,%d",
                               gtk_orientable_get_orientation(GTK_ORIENTABLE(w)), gtk_paned_get_wide_handle(GTK_PANED(w)),
                               gtk_paned_get_resize_start_child(GTK_PANED(w)), gtk_paned_get_resize_end_child(GTK_PANED(w)),
                               gtk_paned_get_shrink_start_child(GTK_PANED(w)), gtk_paned_get_shrink_end_child(GTK_PANED(w)));
    }
    if (GTK_IS_DRAWING_AREA(w)) {
        g_string_append_printf(s, " content %dx%d", gtk_drawing_area_get_content_width(GTK_DRAWING_AREA(w)),
                               gtk_drawing_area_get_content_height(GTK_DRAWING_AREA(w)));
    }
    if (GTK_IS_TEXT_VIEW(w)) {
        GtkTextView* tv = GTK_TEXT_VIEW(w);
        g_string_append_printf(s, " editable %d wrap %d cursor %d mono %d", gtk_text_view_get_editable(tv),
                               gtk_text_view_get_wrap_mode(tv), gtk_text_view_get_cursor_visible(tv),
                               gtk_text_view_get_monospace(tv));
    }
#undef WD_STR
}

static inline void widget_dump_rec(GString* s, GtkWidget* w, gint depth);

/* w alone, without its children (caller frees) */
static inline gchar* widget_dump_one(GtkWidget* w);

static inline void widget_dump_rec(GString* s, GtkWidget* w, gint depth) {
    g_string_append_printf(s, "%*s%s", MAX(depth, 0) * 2, "", G_OBJECT_TYPE_NAME(w));
    const gchar* name = gtk_widget_get_name(w);
    if (name != NULL && g_strcmp0(name, G_OBJECT_TYPE_NAME(w)) != 0) g_string_append_printf(s, " #%s", name);
    gchar** classes = gtk_widget_get_css_classes(w);
    for (gchar** c = classes; c != NULL && *c != NULL; c++) g_string_append_printf(s, " .%s", *c);
    g_strfreev(classes);
    g_string_append_printf(s, " vis %d sens %d focusable %d target %d hexp %d/%d vexp %d/%d align %d,%d margin %d,%d,%d,%d",
                           gtk_widget_get_visible(w), gtk_widget_get_sensitive(w), gtk_widget_get_focusable(w),
                           gtk_widget_get_can_target(w), gtk_widget_get_hexpand(w), gtk_widget_get_hexpand_set(w),
                           gtk_widget_get_vexpand(w), gtk_widget_get_vexpand_set(w), gtk_widget_get_halign(w),
                           gtk_widget_get_valign(w), gtk_widget_get_margin_start(w), gtk_widget_get_margin_end(w),
                           gtk_widget_get_margin_top(w), gtk_widget_get_margin_bottom(w));
    gint rw, rh;
    gtk_widget_get_size_request(w, &rw, &rh);
    if (rw != -1 || rh != -1) g_string_append_printf(s, " request %dx%d", rw, rh);
    const gchar* tip = gtk_widget_get_tooltip_markup(w);
    if (tip != NULL) g_string_append_printf(s, " tip[%s]", tip);
    if (gtk_widget_get_cursor(w) != NULL) g_string_append_printf(s, " cursor %s", gdk_cursor_get_name(gtk_widget_get_cursor(w)));
    GListModel* ctl = gtk_widget_observe_controllers(w);
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        g_string_append_printf(s, " ctl:%s/%d", G_OBJECT_TYPE_NAME(c), gtk_event_controller_get_propagation_phase(c));
        g_object_unref(c);
    }
    g_object_unref(ctl);
    widget_dump_props(s, w);
    g_string_append_c(s, '\n');
    if (depth < 0) return;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        widget_dump_rec(s, c, depth + 1);
    }
}

/* The tree of w as text (caller frees) */
static inline gchar* widget_dump(GtkWidget* w) {
    if (w == NULL) return g_strdup("(null widget)\n");
    GString* s = g_string_new(NULL);
    widget_dump_rec(s, w, 0);
    return g_string_free(s, FALSE);
}

static inline gchar* widget_dump_one(GtkWidget* w) {
    GString* s = g_string_new(NULL);
    widget_dump_rec(s, w, -1);
    return g_string_free(s, FALSE);
}

/* The n-th descendant of w of type t, depth first (NULL if none) */
static inline GtkWidget* widget_dump_find(GtkWidget* w, GType t, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = widget_dump_find(c, t, n);
        if (f != NULL) return f;
    }
    return NULL;
}

static inline GtkWidget* widget_dump_nth(GtkWidget* w, GType t, gint n) {
    return widget_dump_find(w, t, &n);
}

/* The number of descendants of w of type t */
static inline gint widget_dump_count(GtkWidget* w, GType t) {
    gint n = G_TYPE_CHECK_INSTANCE_TYPE(w, t) ? 1 : 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        n += widget_dump_count(c, t);
    }
    return n;
}

static inline gboolean widget_dump_tick(GtkWidget* w, GdkFrameClock* clock, gpointer data) {
    (void)w;
    (void)clock;
    (*(gint*)data)++;
    return G_SOURCE_CONTINUE;
}

/* Wait until w's window has drawn n frames (1 s at most): GTK has drawn
 * what was queued, so w's render node is current (nothing is queued here:
 * a widget that forgets to queue its redraw shows its old drawing) */
static inline void widget_dump_frames(GtkWidget* w, gint n) {
    gint frames = 0;
    guint id = gtk_widget_add_tick_callback(w, widget_dump_tick, &frames, NULL);
    gint64 end = g_get_monotonic_time() + G_USEC_PER_SEC;
    while (frames < n && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    gtk_widget_remove_tick_callback(w, id);
    widget_dump_settle();
}

/* A window of the harness holding w (a test window: the rule of no other
 * window is for src/); w shown at its natural size, mapped */
static inline GtkWidget* widget_dump_window(GtkWidget* w) {
    GtkWidget* win = gtk_window_new();
    gtk_window_set_child(GTK_WINDOW(win), w);
    gtk_window_present(GTK_WINDOW(win));
    /* Mapped once the X server answers: wait for it (2 s at most) */
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (!gtk_widget_get_mapped(w) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    widget_dump_settle();
    return win;
}

/* What w draws (allocated, in a window), as the checksum of its pixels and
 * its size: the render nodes of its snapshot drawn with cairo (caller
 * frees; WIDGET_DUMP_PNG=<dir>: also saved as PNG files there) */
static inline gchar* widget_dump_render(GtkWidget* w) {
    widget_dump_settle();
    if (!gtk_widget_get_mapped(w)) return g_strdup("render: not mapped");
    widget_dump_frames(w, 2);
    gint width = gtk_widget_get_width(w), height = gtk_widget_get_height(w);
    if (width <= 0 || height <= 0) return g_strdup_printf("render %dx%d", width, height);
    GdkPaintable* paintable = gtk_widget_paintable_new(w);
    GtkSnapshot* snapshot = gtk_snapshot_new();
    gdk_paintable_snapshot(paintable, GDK_SNAPSHOT(snapshot), width, height);
    GskRenderNode* node = gtk_snapshot_free_to_node(snapshot);
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, width, height);
    if (node != NULL) {
        cairo_t* cr = cairo_create(surface);
        gsk_render_node_draw(node, cr);
        cairo_destroy(cr);
        gsk_render_node_unref(node);
    }
    cairo_surface_flush(surface);
    if (g_getenv("WIDGET_DUMP_PNG") != NULL) {
        static gint n;
        gchar* f = g_strdup_printf("%s/render%03d.png", g_getenv("WIDGET_DUMP_PNG"), n++);
        cairo_surface_write_to_png(surface, f);
        g_free(f);
    }
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(surface),
                                             (gsize)cairo_image_surface_get_stride(surface) * height);
    gchar* s = g_strdup_printf("render %dx%d %s", width, height, sum);
    g_free(sum);
    cairo_surface_destroy(surface);
    g_object_unref(paintable);
    return s;
}

#endif /* WIDGET_DUMP_H */

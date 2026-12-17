/* Unit tests of canvas_format_bar (rust/lookin/src/canvas/canvas_format_bar.rs):
 * the bar's buttons and menus in order (tooltips, items), each calling its
 * callback with its flag, preset, list prefix or indent step, the style
 * buttons and Center Text shown pressed, callbacks missing, the bar shown
 * over a block and hidden. Needs a display: skipped without one. */
#include "canvas/canvas_format_bar.h"
#include "canvas/canvas_doc.h"
#include "display_test.h"

static GString* calls;

static void on_style(guint flag, gpointer d) {
    g_string_append_printf(calls, "style %u %d;", flag, GPOINTER_TO_INT(d));
}

static void on_preset(CanvasPreset preset, gpointer d) {
    g_string_append_printf(calls, "preset %d %d;", preset, GPOINTER_TO_INT(d));
}

static void on_list(const gchar* prefix, gpointer d) {
    g_string_append_printf(calls, "list [%s] %d;", prefix, GPOINTER_TO_INT(d));
}

static void on_indent(gint step, gpointer d) {
    g_string_append_printf(calls, "indent %d %d;", step, GPOINTER_TO_INT(d));
}

static void on_checkbox(gpointer d) {
    g_string_append_printf(calls, "checkbox %d;", GPOINTER_TO_INT(d));
}

static void on_center(gpointer d) {
    g_string_append_printf(calls, "center %d;", GPOINTER_TO_INT(d));
}

static const CanvasFormatBarCallbacks CBS = {on_style, on_preset, on_list, on_indent, on_checkbox, on_center};

/* The child of w with tooltip tip (in the bar or in a menu) */
static GtkWidget* by_tip(GtkWidget* w, const gchar* tip) {
    if (g_strcmp0(gtk_widget_get_tooltip_text(w), tip) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = by_tip(c, tip);
        if (f != NULL) return f;
    }
    if (GTK_IS_MENU_BUTTON(w) && gtk_menu_button_get_popover(GTK_MENU_BUTTON(w)) != NULL) {
        return by_tip(GTK_WIDGET(gtk_menu_button_get_popover(GTK_MENU_BUTTON(w))), tip);
    }
    return NULL;
}

/* The menu item labelled label in the menu with tooltip menu */
static GtkWidget* item(GtkWidget* bar, const gchar* menu, const gchar* label) {
    GtkWidget* mb = by_tip(bar, menu);
    g_assert_nonnull(mb);
    GtkPopover* pop = gtk_menu_button_get_popover(GTK_MENU_BUTTON(mb));
    GtkWidget* box = gtk_popover_get_child(pop);
    for (GtkWidget* c = gtk_widget_get_first_child(box); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_BUTTON(c) && g_strcmp0(gtk_button_get_label(GTK_BUTTON(c)), label) == 0) return c;
    }
    return NULL;
}

static void click(GtkWidget* w) {
    g_assert_nonnull(w);
    g_signal_emit_by_name(w, "clicked");
}

static gboolean pressed(GtkWidget* w) {
    return (gtk_widget_get_state_flags(w) & GTK_STATE_FLAG_CHECKED) != 0;
}

static void test_layout(void) {
    if (no_display()) return;
    CanvasFormatBar* bar = canvas_format_bar_new(&CBS, GINT_TO_POINTER(7));
    GtkWidget* w = g_object_ref_sink(canvas_format_bar_get_widget(bar));
    g_assert_true(GTK_IS_BOX(w));
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(w)), ==, GTK_ORIENTATION_HORIZONTAL);
    g_assert_cmpint(gtk_box_get_spacing(GTK_BOX(w)), ==, 1);
    /* In order: Paragraph Style, |, B, I, U, S, colours, more, |, center, |,
     * bullet, numbered, checkbox, indent less, indent more */
    static const gchar* const TIPS[] = {
        "Paragraph Style (Ctrl+Alt+1, 2, 0, Q)", NULL, "Bold (Ctrl+B)", "Italic (Ctrl+I)", "Underline (Ctrl+U)",
        "Strikethrough (Ctrl+Shift+S)", "Text Color", "More Styles", NULL, "Center Text", NULL, "Bullet List",
        "Numbered List", "Task Checkbox (Ctrl+Space)", "Decrease Indent", "Increase Indent",
    };
    GtkWidget* c = gtk_widget_get_first_child(w);
    for (guint i = 0; i < G_N_ELEMENTS(TIPS); i++, c = gtk_widget_get_next_sibling(c)) {
        g_assert_nonnull(c);
        g_assert_cmpstr(gtk_widget_get_tooltip_text(c), ==, TIPS[i]);
        if (TIPS[i] == NULL) g_assert_true(GTK_IS_SEPARATOR(c));
        else g_assert_false(gtk_widget_get_focus_on_click(c));
    }
    g_assert_null(c);
    /* The menus: vertical but the colours, their items */
    GtkWidget* mb = by_tip(w, "Text Color");
    GtkWidget* box = gtk_popover_get_child(gtk_menu_button_get_popover(GTK_MENU_BUTTON(mb)));
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(box)), ==, GTK_ORIENTATION_HORIZONTAL);
    g_assert_false(gtk_menu_button_get_has_frame(GTK_MENU_BUTTON(mb)));
    g_assert_true(gtk_widget_has_css_class(mb, "canvas-fmt"));
    mb = by_tip(w, "More Styles");
    box = gtk_popover_get_child(gtk_menu_button_get_popover(GTK_MENU_BUTTON(mb)));
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(box)), ==, GTK_ORIENTATION_VERTICAL);
    gint n = 0;
    for (GtkWidget* i = gtk_widget_get_first_child(box); i != NULL; i = gtk_widget_get_next_sibling(i), n++) {
        g_assert_true(gtk_widget_has_css_class(i, "canvas-pop-item"));
        g_assert_false(gtk_button_get_has_frame(GTK_BUTTON(i)));
        g_assert_cmpfloat(gtk_label_get_xalign(GTK_LABEL(gtk_button_get_child(GTK_BUTTON(i)))), ==, 0.0);
    }
    g_assert_cmpint(n, ==, 6);
    /* The swatch of the colour menu and of each colour */
    GtkWidget* sw = by_tip(w, "Red Text");
    g_assert_nonnull(sw);
    GtkWidget* dot = gtk_button_get_child(GTK_BUTTON(sw));
    g_assert_true(gtk_widget_has_css_class(dot, "canvas-fmt-swatch"));
    g_assert_true(gtk_widget_has_css_class(dot, "canvas-fmt-c-error"));
    dot = gtk_menu_button_get_child(GTK_MENU_BUTTON(by_tip(w, "Text Color")));
    g_assert_true(gtk_widget_has_css_class(dot, "canvas-fmt-c-accent"));
    g_assert_true(gtk_widget_has_css_class(gtk_button_get_child(GTK_BUTTON(by_tip(w, "Grey Text"))),
                                           "canvas-fmt-c-fg_subtle"));
    canvas_format_bar_free(bar);
    g_object_unref(w);
}

static void test_callbacks(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    CanvasFormatBar* bar = canvas_format_bar_new(&CBS, GINT_TO_POINTER(7));
    GtkWidget* w = g_object_ref_sink(canvas_format_bar_get_widget(bar));
    click(by_tip(w, "Bold (Ctrl+B)"));
    click(by_tip(w, "Italic (Ctrl+I)"));
    click(by_tip(w, "Underline (Ctrl+U)"));
    click(by_tip(w, "Strikethrough (Ctrl+Shift+S)"));
    g_assert_cmpstr(calls->str, ==, "style 1 7;style 2 7;style 4 7;style 8 7;");
    g_string_truncate(calls, 0);
    static const struct {
        const gchar* tip;
        guint flag;
    } COLORS[] = {{"Grey Text", CANVAS_STYLE_MUTED},     {"Accent Text", CANVAS_STYLE_ACCENT},
                  {"Red Text", CANVAS_STYLE_DANGER},     {"Green Text", CANVAS_STYLE_SUCCESS},
                  {"Yellow Text", CANVAS_STYLE_WARNING}};
    for (guint i = 0; i < G_N_ELEMENTS(COLORS); i++) {
        click(by_tip(w, COLORS[i].tip));
        gchar* want = g_strdup_printf("style %u 7;", COLORS[i].flag);
        g_assert_cmpstr(calls->str, ==, want);
        g_free(want);
        g_string_truncate(calls, 0);
    }
    static const struct {
        const gchar* label;
        guint flag;
    } MORE[] = {{"Highlight (Ctrl+H)", CANVAS_STYLE_HIGHLIGHT}, {"Code (Ctrl+E)", CANVAS_STYLE_CODE},
                {"Serif Font", CANVAS_STYLE_SERIF},         {"Monospace Font", CANVAS_STYLE_MONO},
                {"Small Size", CANVAS_STYLE_SMALL},         {"Large Size", CANVAS_STYLE_LARGE}};
    for (guint i = 0; i < G_N_ELEMENTS(MORE); i++) {
        click(item(w, "More Styles", MORE[i].label));
        gchar* want = g_strdup_printf("style %u 7;", MORE[i].flag);
        g_assert_cmpstr(calls->str, ==, want);
        g_free(want);
        g_string_truncate(calls, 0);
    }
    static const struct {
        const gchar* label;
        CanvasPreset preset;
    } PRESETS[] = {{"Heading 1", CANVAS_PRESET_H1}, {"Heading 2", CANVAS_PRESET_H2},
                   {"Body Text", CANVAS_PRESET_BODY}, {"Quote", CANVAS_PRESET_QUOTE}};
    for (guint i = 0; i < G_N_ELEMENTS(PRESETS); i++) {
        click(item(w, "Paragraph Style (Ctrl+Alt+1, 2, 0, Q)", PRESETS[i].label));
        gchar* want = g_strdup_printf("preset %d 7;", PRESETS[i].preset);
        g_assert_cmpstr(calls->str, ==, want);
        g_free(want);
        g_string_truncate(calls, 0);
    }
    click(by_tip(w, "Center Text"));
    click(by_tip(w, "Bullet List"));
    click(by_tip(w, "Numbered List"));
    click(by_tip(w, "Task Checkbox (Ctrl+Space)"));
    click(by_tip(w, "Decrease Indent"));
    click(by_tip(w, "Increase Indent"));
    g_assert_cmpstr(calls->str, ==, "center 7;list [- ] 7;list [1. ] 7;checkbox 7;indent -1 7;indent 1 7;");
    canvas_format_bar_free(bar);
    g_object_unref(w);

    /* No callbacks: nothing called, nothing broken */
    g_string_truncate(calls, 0);
    bar = canvas_format_bar_new(NULL, NULL);
    w = g_object_ref_sink(canvas_format_bar_get_widget(bar));
    click(by_tip(w, "Bold (Ctrl+B)"));
    click(by_tip(w, "Center Text"));
    click(by_tip(w, "Bullet List"));
    click(by_tip(w, "Task Checkbox (Ctrl+Space)"));
    click(by_tip(w, "Increase Indent"));
    click(item(w, "Paragraph Style (Ctrl+Alt+1, 2, 0, Q)", "Quote"));
    canvas_format_bar_free(bar);
    g_object_unref(w);
    CanvasFormatBarCallbacks some = {0};
    some.on_center = on_center;
    bar = canvas_format_bar_new(&some, GINT_TO_POINTER(3));
    w = g_object_ref_sink(canvas_format_bar_get_widget(bar));
    click(by_tip(w, "Bold (Ctrl+B)"));
    click(by_tip(w, "Center Text"));
    g_assert_cmpstr(calls->str, ==, "center 3;");
    canvas_format_bar_free(bar);
    g_object_unref(w);
    g_string_free(calls, TRUE);
}

static void test_pressed(void) {
    if (no_display()) return;
    CanvasFormatBar* bar = canvas_format_bar_new(&CBS, NULL);
    GtkWidget* w = g_object_ref_sink(canvas_format_bar_get_widget(bar));
    GtkWidget* b = by_tip(w, "Bold (Ctrl+B)");
    GtkWidget* i = by_tip(w, "Italic (Ctrl+I)");
    GtkWidget* u = by_tip(w, "Underline (Ctrl+U)");
    GtkWidget* s = by_tip(w, "Strikethrough (Ctrl+Shift+S)");
    GtkWidget* red = by_tip(w, "Red Text");
    GtkWidget* center = by_tip(w, "Center Text");
    canvas_format_bar_set_styles(bar, CANVAS_STYLE_BOLD | CANVAS_STYLE_STRIKE | CANVAS_STYLE_DANGER);
    g_assert_true(pressed(b));
    g_assert_false(pressed(i));
    g_assert_false(pressed(u));
    g_assert_true(pressed(s));
    g_assert_false(pressed(red)); /* colours are not shown pressed */
    g_assert_false(pressed(center));
    canvas_format_bar_set_styles(bar, CANVAS_STYLE_ITALIC | CANVAS_STYLE_UNDERLINE);
    g_assert_false(pressed(b));
    g_assert_true(pressed(i));
    g_assert_true(pressed(u));
    g_assert_false(pressed(s));
    canvas_format_bar_set_centered(bar, TRUE);
    g_assert_true(pressed(center));
    canvas_format_bar_set_centered(bar, FALSE);
    canvas_format_bar_set_centered(bar, 2); /* any true value */
    g_assert_true(pressed(center));
    canvas_format_bar_set_centered(bar, FALSE);
    g_assert_false(pressed(center));
    canvas_format_bar_set_styles(NULL, 1);
    canvas_format_bar_set_centered(NULL, TRUE);
    canvas_format_bar_show_for(NULL, w);
    canvas_format_bar_free(bar);
    canvas_format_bar_free(NULL);
    g_object_unref(w);
}

static void test_show(void) {
    if (no_display()) return;
    CanvasFormatBar* bar = canvas_format_bar_new(&CBS, NULL);
    GtkWidget* overlay = gtk_overlay_new();
    gtk_widget_set_size_request(overlay, 900, 400);
    GtkWidget* page = gtk_fixed_new();
    gtk_overlay_set_child(GTK_OVERLAY(overlay), page);
    GtkWidget* block = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_size_request(block, 120, 60);
    gtk_fixed_put(GTK_FIXED(page), block, 100, 200);
    GtkWidget* w = canvas_format_bar_get_widget(bar);
    gtk_overlay_add_overlay(GTK_OVERLAY(overlay), w);
    GtkWidget* win = display_test_window(overlay);
    g_assert_false(gtk_widget_get_visible(w));
    canvas_format_bar_show_for(bar, block);
    g_assert_true(gtk_widget_get_visible(w));
    canvas_format_bar_show_for(bar, NULL);
    g_assert_false(gtk_widget_get_visible(w));
    gtk_window_destroy(GTK_WINDOW(win));
    canvas_format_bar_free(bar);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_format_bar/layout", test_layout);
    g_test_add_func("/canvas_format_bar/callbacks", test_callbacks);
    g_test_add_func("/canvas_format_bar/pressed", test_pressed);
    g_test_add_func("/canvas_format_bar/show", test_show);
    return g_test_run();
}

/* The outputs of a notebook's code cells (see ipynb_output.h) */
#include "jupyter/ipynb_output.h"
#include "core/i18n.h"
#include "jupyter/ipynb_html.h"
#include "markup/html.h"
#include "markup/html_tags.h"
#include "markup/markdown.h"
#include "markup/math_paintable.h"
#include "theme/fonts.h"
#include "theme/text_style.h"
#include "theme/theme.h"

#include <math.h>

#define IMAGE_MAX_HEIGHT 480
#define TABLE_MAX_ROWS 200   /* of a table's body; pandas shows 60 at most by default */
#define CELL_MAX_CHARS 60    /* a longer cell is cut (whole in its tooltip) */

static void ensure_css(void) {
    static gboolean done = FALSE;
    if (done) return;
    done = TRUE;
    theme_add_css(".ipynb-tab .ipynb-table label { padding: 3px 10px; color: @fg_text; font-family: @font_ui;"
                  " font-size: @size_bar; }"
                  ".ipynb-tab .ipynb-table label.ipynb-th { font-weight: bold; }"
                  ".ipynb-tab .ipynb-table label.ipynb-thead-end { border-bottom: 1px solid @border_strong; }"
                  ".ipynb-tab .ipynb-table label.ipynb-row-alt { background-color: @bg_block; }"
                  ".ipynb-tab .ipynb-table-note { color: @fg_muted; font-size: @size_bar; }"
                  ".ipynb-tab .ipynb-rich-output, .ipynb-tab .ipynb-rich-output text { background-color: @bg_view;"
                  " color: @fg_text; }");
}

static GtkWidget* output_label(const gchar* text, gboolean error) {
    gchar* valid = g_utf8_make_valid(text, -1);
    GtkWidget* label = gtk_label_new(valid);
    g_free(valid);
    gtk_label_set_xalign(GTK_LABEL(label), 0.0f);
    gtk_label_set_selectable(GTK_LABEL(label), TRUE);
    gtk_label_set_wrap(GTK_LABEL(label), TRUE);
    gtk_label_set_wrap_mode(GTK_LABEL(label), PANGO_WRAP_WORD_CHAR);
    gtk_widget_set_focusable(label, FALSE);
    gtk_widget_add_css_class(label, "ipynb-output");
    if (error) gtk_widget_add_css_class(label, "ipynb-error");
    return label;
}

static GtkWidget* output_image(const IpynbOutput* o) {
    GdkTexture* texture = gdk_texture_new_from_bytes(o->image, NULL);
    if (texture == NULL) return output_label(_("(image not shown)"), FALSE);
    GtkWidget* picture = gtk_picture_new_for_paintable(GDK_PAINTABLE(texture));
    gtk_picture_set_can_shrink(GTK_PICTURE(picture), TRUE);
    gtk_picture_set_content_fit(GTK_PICTURE(picture), GTK_CONTENT_FIT_SCALE_DOWN);
    gtk_widget_set_halign(picture, GTK_ALIGN_START);
    gtk_widget_set_size_request(picture, -1, MIN(gdk_texture_get_height(texture), IMAGE_MAX_HEIGHT));
    g_object_unref(texture);
    return picture;
}

/* A formula output, scaled down to the cell's width */
static GtkWidget* output_math(const IpynbOutput* o, GtkWidget* context) {
    GdkPaintable* math = math_paintable_new(gtk_widget_get_pango_context(context), o->text, TRUE,
                                            fonts_size(FONT_UI), NULL);
    GtkWidget* picture = gtk_picture_new_for_paintable(math);
    gtk_picture_set_can_shrink(GTK_PICTURE(picture), TRUE);
    gtk_picture_set_content_fit(GTK_PICTURE(picture), GTK_CONTENT_FIT_SCALE_DOWN);
    gtk_widget_set_halign(picture, GTK_ALIGN_START);
    gtk_widget_set_size_request(picture, -1, gdk_paintable_get_intrinsic_height(math));
    gtk_widget_set_tooltip_text(picture, o->text);
    g_object_unref(math);
    return picture;
}

/* --- Frames scrolling sideways --- */

/* The vertical wheel over a frame that scrolls only sideways goes to the
 * scrolled window of the cells (it would take it for itself); Shift+wheel
 * scrolls the frame */
static gboolean on_frame_scroll(GtkEventControllerScroll* ctrl, gdouble dx, gdouble dy, gpointer data) {
    (void)dx;
    (void)data;
    GtkWidget* frame = gtk_event_controller_get_widget(GTK_EVENT_CONTROLLER(ctrl));
    GdkModifierType state = gtk_event_controller_get_current_event_state(GTK_EVENT_CONTROLLER(ctrl));
    GtkWidget* parent = gtk_widget_get_parent(frame);
    GtkWidget* outer = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_SCROLLED_WINDOW) : NULL;
    if (dy == 0 || outer == NULL || (state & GDK_SHIFT_MASK) != 0) return FALSE;
    GtkAdjustment* adj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(outer));
    gdouble page = gtk_adjustment_get_page_size(adj);
    /* As GtkScrolledWindow does: a wheel step scrolls page^(2/3) */
    gdouble step = gtk_event_controller_scroll_get_unit(ctrl) == GDK_SCROLL_UNIT_WHEEL ? pow(page, 2.0 / 3.0) : 1.0;
    gtk_adjustment_set_value(adj, gtk_adjustment_get_value(adj) + dy * step);
    return TRUE;
}

/* child in a frame as tall as it is, scrolling sideways (policy: EXTERNAL
 * for a text view that wraps to its width, AUTOMATIC for a grid) */
static GtkWidget* sideways_frame(GtkWidget* child, GtkPolicyType policy) {
    GtkWidget* frame = gtk_scrolled_window_new();
    gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(frame), policy, GTK_POLICY_NEVER);
    gtk_scrolled_window_set_propagate_natural_height(GTK_SCROLLED_WINDOW(frame), TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(frame), child);
    GtkEventController* wheel = gtk_event_controller_scroll_new(GTK_EVENT_CONTROLLER_SCROLL_VERTICAL);
    gtk_event_controller_set_propagation_phase(wheel, GTK_PHASE_CAPTURE);
    g_signal_connect(wheel, "scroll", G_CALLBACK(on_frame_scroll), NULL);
    gtk_widget_add_controller(frame, wheel);
    return frame;
}

/* --- Rich text: HTML and Markdown --- */

/* A read-only view of HTML (html TRUE) or Markdown text */
static GtkWidget* output_rich(const gchar* text, gboolean html, const gchar* doc_path) {
    GtkWidget* view = gtk_text_view_new();
    gtk_widget_add_css_class(view, "ipynb-rich-output");
    gtk_text_view_set_editable(GTK_TEXT_VIEW(view), FALSE);
    gtk_text_view_set_cursor_visible(GTK_TEXT_VIEW(view), FALSE);
    gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(view), GTK_WRAP_WORD_CHAR);
    gtk_widget_set_focusable(view, FALSE);
    set_view_monospace(view, FALSE);
    GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    gchar* valid = g_utf8_make_valid(text, -1);
    if (html) {
        ensure_html_tags(buffer);
        render_html_to_buffer(buffer, GTK_TEXT_VIEW(view), valid, doc_path, FALSE, NULL, 0);
    } else {
        ensure_markdown_tags(buffer);
        render_markdown_to_buffer(buffer, GTK_TEXT_VIEW(view), valid, doc_path, FALSE, NULL, 0);
    }
    g_free(valid);
    /* Without the blank lines the renderers leave at the end */
    GtkTextIter start, end;
    gtk_text_buffer_get_end_iter(buffer, &end);
    start = end;
    while (gtk_text_iter_backward_char(&start) && gtk_text_iter_get_char(&start) == '\n') {
    }
    if (gtk_text_iter_get_char(&start) != '\n') gtk_text_iter_forward_char(&start);
    gtk_text_buffer_delete(buffer, &start, &end);
    return sideways_frame(view, GTK_POLICY_EXTERNAL);
}

/* --- Tables --- */

static GtkWidget* table_note(const gchar* text) {
    GtkWidget* label = gtk_label_new(text);
    gtk_label_set_xalign(GTK_LABEL(label), 0.0f);
    gtk_label_set_wrap(GTK_LABEL(label), TRUE);
    gtk_widget_add_css_class(label, "ipynb-table-note");
    return label;
}

/* A cell of the grid at row: the look of its row */
static GtkWidget* grid_cell(const IpynbHtmlTable* t, const gchar* text, guint row, guint rows, gboolean header) {
    gchar* valid = g_utf8_make_valid(text, -1);
    /* One line as wide as its text, so that a wide table scrolls (a label
     * that wraps or ellipsizes would be measured narrow, and tall); a long
     * text is cut, whole in the tooltip */
    GtkWidget* label;
    if (g_utf8_strlen(valid, -1) > CELL_MAX_CHARS) {
        gchar* cut = g_utf8_substring(valid, 0, CELL_MAX_CHARS - 1);
        gchar* shown = g_strconcat(cut, "…", NULL);
        label = gtk_label_new(shown);
        gtk_widget_set_tooltip_text(label, valid);
        g_free(shown);
        g_free(cut);
    } else {
        label = gtk_label_new(valid);
    }
    gtk_label_set_selectable(GTK_LABEL(label), valid[0] != '\0');
    g_free(valid);
    /* Right-aligned at the top, as JupyterLab shows a DataFrame */
    gtk_label_set_xalign(GTK_LABEL(label), 1.0f);
    gtk_label_set_yalign(GTK_LABEL(label), 0.0f);
    gtk_widget_set_focusable(label, FALSE);
    if (header || row < t->n_head) gtk_widget_add_css_class(label, "ipynb-th");
    if (row < t->n_head && row + rows == t->n_head) gtk_widget_add_css_class(label, "ipynb-thead-end");
    if (row >= t->n_head && (row - t->n_head) % 2 == 1) gtk_widget_add_css_class(label, "ipynb-row-alt");
    return label;
}

static GtkWidget* output_table(const IpynbHtmlTable* t) {
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 4);
    if (t->caption != NULL) gtk_box_append(GTK_BOX(box), table_note(t->caption));
    GtkWidget* grid = gtk_grid_new();
    gtk_widget_add_css_class(grid, "ipynb-table");
    gtk_widget_set_halign(grid, GTK_ALIGN_START);
    /* Every place of the grid gets a cell, so that the rows are striped
     * across (short rows, the places under a span) */
    gboolean* taken = g_new0(gboolean, (gsize)t->n_rows * t->n_cols);
    for (guint i = 0; i < t->cells->len; i++) {
        const IpynbHtmlCell* c = g_ptr_array_index(t->cells, i);
        guint rows = MIN(c->rows, t->n_rows - c->row);
        guint cols = MIN(c->cols, t->n_cols - c->col);
        gtk_grid_attach(GTK_GRID(grid), grid_cell(t, c->text, c->row, rows, c->header), (gint)c->col, (gint)c->row,
                        (gint)cols, (gint)rows);
        for (guint r = c->row; r < c->row + rows; r++) {
            for (guint k = c->col; k < c->col + cols; k++) taken[r * t->n_cols + k] = TRUE;
        }
    }
    for (guint r = 0; r < t->n_rows; r++) {
        for (guint k = 0; k < t->n_cols; k++) {
            if (!taken[r * t->n_cols + k]) gtk_grid_attach(GTK_GRID(grid), grid_cell(t, "", r, 1, FALSE), (gint)k, (gint)r, 1, 1);
        }
    }
    g_free(taken);
    GtkWidget* frame = sideways_frame(grid, GTK_POLICY_AUTOMATIC);
    gtk_scrolled_window_set_propagate_natural_width(GTK_SCROLLED_WINDOW(frame), TRUE);
    gtk_widget_set_halign(frame, GTK_ALIGN_START);
    gtk_box_append(GTK_BOX(box), frame);
    if (t->more_rows > 0) {
        gchar* more = g_strdup_printf(ngettext("… (%u more row not shown)", "… (%u more rows not shown)", t->more_rows),
                                      t->more_rows);
        gtk_box_append(GTK_BOX(box), table_note(more));
        g_free(more);
    }
    return box;
}

/* An HTML output: its tables as grids, the rest as rich text */
static GtkWidget* output_html(const gchar* html, const gchar* doc_path) {
    GPtrArray* parts = ipynb_html_split(html, TABLE_MAX_ROWS);
    GtkWidget* shown;
    if (parts->len == 1 && ((IpynbHtmlPart*)g_ptr_array_index(parts, 0))->html != NULL) {
        shown = output_rich(html, TRUE, doc_path); /* no table: as written, styles too */
    } else {
        shown = gtk_box_new(GTK_ORIENTATION_VERTICAL, 6);
        for (guint i = 0; i < parts->len; i++) {
            const IpynbHtmlPart* part = g_ptr_array_index(parts, i);
            gtk_box_append(GTK_BOX(shown), part->table != NULL ? output_table(part->table)
                                                               : output_rich(part->html, TRUE, doc_path));
        }
    }
    g_ptr_array_unref(parts);
    return shown;
}

GtkWidget* ipynb_output_new(const IpynbOutput* o, GtkWidget* context, const gchar* doc_path) {
    ensure_css();
    switch (o->kind) {
    case IPYNB_OUTPUT_IMAGE:
        return output_image(o);
    case IPYNB_OUTPUT_MATH:
        return output_math(o, context);
    case IPYNB_OUTPUT_HTML:
        return output_html(o->text, doc_path);
    case IPYNB_OUTPUT_MARKDOWN:
        return output_rich(o->text, FALSE, doc_path);
    case IPYNB_OUTPUT_ERROR:
        return output_label(o->text, TRUE);
    case IPYNB_OUTPUT_TEXT:
    default:
        return output_label(o->text, FALSE);
    }
}

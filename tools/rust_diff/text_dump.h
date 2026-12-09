/* What a GtkTextBuffer holds, as text, for the differential tests of the
 * rich text renderers (markdown, html, md_show, orgmode): the text in runs
 * of the same tags, the objects at their offsets (child anchors and their
 * widgets, paintables with their type and size), and the tags of the tag
 * table with every property they set. Include after widget_dump.h. */
#ifndef TEXT_DUMP_H
#define TEXT_DUMP_H

#include "widget_dump.h"

#include <string.h>

/* The properties tag sets ("foo" with "foo-set" TRUE, or always for the
 * ones without such a flag but changed from their default) */
static inline void text_dump_tag(GString* s, GtkTextTag* tag) {
    gchar* name = NULL;
    g_object_get(tag, "name", &name, NULL);
    g_string_append_printf(s, "tag %s prio %d:", name != NULL ? name : "(anon)", gtk_text_tag_get_priority(tag));
    g_free(name);
    guint n = 0;
    GParamSpec** props = g_object_class_list_properties(G_OBJECT_GET_CLASS(tag), &n);
    for (guint i = 0; i < n; i++) {
        const gchar* pn = props[i]->name;
        if (g_str_has_suffix(pn, "-set") || strcmp(pn, "name") == 0 || !(props[i]->flags & G_PARAM_READABLE)) continue;
        /* write-only and alias properties (foreground for foreground-rgba) */
        if (strcmp(pn, "foreground") == 0 || strcmp(pn, "background") == 0 || strcmp(pn, "paragraph-background") == 0 ||
            strcmp(pn, "font") == 0 || strcmp(pn, "underline-rgba") == 0 || strcmp(pn, "overline-rgba") == 0 ||
            strcmp(pn, "strikethrough-rgba") == 0)
            continue;
        gchar* set_name = g_strconcat(pn, "-set", NULL);
        GParamSpec* set_spec = g_object_class_find_property(G_OBJECT_GET_CLASS(tag), set_name);
        gboolean show;
        if (set_spec != NULL) {
            gboolean is_set = FALSE;
            g_object_get(tag, set_name, &is_set, NULL);
            show = is_set;
        } else {
            GValue v = G_VALUE_INIT;
            g_value_init(&v, props[i]->value_type);
            g_object_get_property(G_OBJECT(tag), pn, &v);
            show = !g_param_value_defaults(props[i], &v);
            g_value_unset(&v);
        }
        g_free(set_name);
        if (!show) continue;
        GValue v = G_VALUE_INIT;
        g_value_init(&v, props[i]->value_type);
        g_object_get_property(G_OBJECT(tag), pn, &v);
        gchar* text;
        if (G_VALUE_HOLDS(&v, GDK_TYPE_RGBA)) {
            const GdkRGBA* c = g_value_get_boxed(&v);
            text = c != NULL ? gdk_rgba_to_string(c) : g_strdup("NULL");
        } else if (G_VALUE_HOLDS(&v, PANGO_TYPE_FONT_DESCRIPTION)) {
            const PangoFontDescription* d = g_value_get_boxed(&v);
            text = d != NULL ? pango_font_description_to_string(d) : g_strdup("NULL");
        } else if (G_VALUE_HOLDS(&v, PANGO_TYPE_TAB_ARRAY)) {
            const PangoTabArray* t = g_value_get_boxed(&v);
            text = t != NULL ? pango_tab_array_to_string((PangoTabArray*)t) : g_strdup("NULL");
        } else {
            text = g_strdup_value_contents(&v);
        }
        g_string_append_printf(s, " %s=%s", pn, text);
        g_free(text);
        g_value_unset(&v);
    }
    g_free(props);
    g_string_append_c(s, '\n');
}

static gint text_dump_tag_cmp(gconstpointer a, gconstpointer b) {
    gchar *na = NULL, *nb = NULL;
    g_object_get(*(GtkTextTag* const*)a, "name", &na, NULL);
    g_object_get(*(GtkTextTag* const*)b, "name", &nb, NULL);
    gint r = g_strcmp0(na, nb);
    g_free(na);
    g_free(nb);
    return r;
}

static void text_dump_collect(GtkTextTag* tag, gpointer data) {
    g_ptr_array_add(data, tag);
}

/* The tags of the table, by name */
static inline void text_dump_tags(GString* s, GtkTextBuffer* buffer) {
    GPtrArray* tags = g_ptr_array_new();
    gtk_text_tag_table_foreach(gtk_text_buffer_get_tag_table(buffer), text_dump_collect, tags);
    g_ptr_array_sort(tags, text_dump_tag_cmp);
    g_string_append_printf(s, "%u tags\n", tags->len);
    for (guint i = 0; i < tags->len; i++) text_dump_tag(s, g_ptr_array_index(tags, i));
    g_ptr_array_unref(tags);
}

static inline void text_dump_tag_names(GString* s, const GtkTextIter* it) {
    GSList* tags = gtk_text_iter_get_tags(it);
    g_string_append_c(s, '[');
    for (GSList* l = tags; l != NULL; l = l->next) {
        gchar* name = NULL;
        g_object_get(l->data, "name", &name, NULL);
        g_string_append_printf(s, "%s%s", name != NULL ? name : "(anon)", l->next != NULL ? "," : "");
        g_free(name);
    }
    g_slist_free(tags);
    g_string_append_c(s, ']');
}

/* The text in runs of the same tags, the objects in it; widgets of child
 * anchors dumped with widget_dump() */
static inline void text_dump_text(GString* s, GtkTextBuffer* buffer) {
    GtkTextIter it, end;
    gtk_text_buffer_get_bounds(buffer, &it, &end);
    g_string_append_printf(s, "%d chars %d lines\n", gtk_text_buffer_get_char_count(buffer),
                           gtk_text_buffer_get_line_count(buffer));
    while (!gtk_text_iter_is_end(&it)) {
        GtkTextIter next = it;
        if (!gtk_text_iter_forward_to_tag_toggle(&next, NULL)) next = end;
        /* objects cut the runs */
        GtkTextIter o = it;
        while (gtk_text_iter_compare(&o, &next) < 0) {
            if (gtk_text_iter_get_char(&o) == 0xFFFC) break;
            gtk_text_iter_forward_char(&o);
        }
        if (gtk_text_iter_equal(&o, &it)) {
            g_string_append_printf(s, "@%d ", gtk_text_iter_get_offset(&it));
            text_dump_tag_names(s, &it);
            GtkTextChildAnchor* anchor = gtk_text_iter_get_child_anchor(&it);
            GdkPaintable* paintable = gtk_text_iter_get_paintable(&it);
            if (anchor != NULL) {
                guint n = 0;
                GtkWidget** ws = gtk_text_child_anchor_get_widgets(anchor, &n);
                g_string_append_printf(s, " anchor %u widgets\n", n);
                for (guint k = 0; k < n; k++) {
                    gchar* d = widget_dump(ws[k]);
                    g_string_append(s, d);
                    g_free(d);
                }
                g_free(ws);
            } else if (paintable != NULL) {
                g_string_append_printf(s, " paintable %s %dx%d\n", G_OBJECT_TYPE_NAME(paintable),
                                       gdk_paintable_get_intrinsic_width(paintable),
                                       gdk_paintable_get_intrinsic_height(paintable));
            } else {
                g_string_append(s, " U+FFFC\n");
            }
            gtk_text_iter_forward_char(&it);
            continue;
        }
        g_string_append_printf(s, "@%d ", gtk_text_iter_get_offset(&it));
        text_dump_tag_names(s, &it);
        gchar* text = gtk_text_iter_get_slice(&it, &o);
        g_string_append_printf(s, " %s\n", text);
        g_free(text);
        it = o;
    }
}

/* Marks of the buffer (named ones only, sorted), with their offsets */
static inline void text_dump_marks(GString* s, GtkTextBuffer* buffer) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buffer, &it);
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    do {
        GSList* marks = gtk_text_iter_get_marks(&it);
        for (GSList* l = marks; l != NULL; l = l->next) {
            const gchar* n = gtk_text_mark_get_name(l->data);
            if (n != NULL && strcmp(n, "insert") != 0 && strcmp(n, "selection_bound") != 0) {
                g_ptr_array_add(names, g_strdup_printf("%s@%d", n, gtk_text_iter_get_offset(&it)));
            }
        }
        g_slist_free(marks);
    } while (gtk_text_iter_forward_char(&it));
    GSList* marks = gtk_text_iter_get_marks(&it);
    for (GSList* l = marks; l != NULL; l = l->next) {
        const gchar* n = gtk_text_mark_get_name(l->data);
        if (n != NULL && strcmp(n, "insert") != 0 && strcmp(n, "selection_bound") != 0) {
            g_ptr_array_add(names, g_strdup_printf("%s@%d", n, gtk_text_iter_get_offset(&it)));
        }
    }
    g_slist_free(marks);
    g_string_append(s, "marks:");
    for (guint i = 0; i < names->len; i++) g_string_append_printf(s, " %s", (gchar*)g_ptr_array_index(names, i));
    g_string_append_c(s, '\n');
    g_ptr_array_unref(names);
}


#ifdef MD_OUT_H
/* An MdOut (md_out.h): its text, spans, links, objects and source points */
static inline void text_dump_md_out(GString* s, const MdOut* md) {
    if (md == NULL) {
        g_string_append(s, "md NULL\n");
        return;
    }
    g_string_append_printf(s, "md %d chars %d lines len %u\ntext[%s]\n", md->n_chars, md->n_lines,
                           (guint)md->text->len, md->text->str);
    g_string_append(s, "spans:");
    for (guint i = 0; i < md->spans->len; i++) {
        const MdSpan* sp = &g_array_index(md->spans, MdSpan, i);
        g_string_append_printf(s, " %d-%d %s", sp->start, sp->end, sp->tag);
    }
    g_string_append(s, "\nlinks:");
    for (guint i = 0; i < md->links->len; i++) {
        const MdLinkSpan* l = &g_array_index(md->links, MdLinkSpan, i);
        g_string_append_printf(s, " %d-%d %s", l->start, l->end, l->url);
    }
    g_string_append(s, "\nobjects:");
    for (guint i = 0; i < md->objects->len; i++) {
        const MdObject* o = &g_array_index(md->objects, MdObject, i);
        g_string_append_printf(s, " [%d @%d name %s text %s", o->kind, o->offset, o->name ? o->name : "NULL",
                               o->text ? o->text : "NULL");
        if (o->image != NULL) {
            g_string_append_printf(s, " image %s", G_OBJECT_TYPE_NAME(o->image));
            if (GDK_IS_PIXBUF(o->image))
                g_string_append_printf(s, " %dx%d", gdk_pixbuf_get_width(GDK_PIXBUF(o->image)),
                                       gdk_pixbuf_get_height(GDK_PIXBUF(o->image)));
        }
        if (o->rows != NULL) {
            g_string_append_printf(s, " cols %u rows", o->cols);
            for (guint r = 0; r < o->rows->len; r++) {
                GPtrArray* cells = g_ptr_array_index(o->rows, r);
                g_string_append(s, " (");
                for (guint c = 0; c < cells->len; c++) g_string_append_printf(s, "%s|", (gchar*)g_ptr_array_index(cells, c));
                g_string_append(s, ")");
            }
        }
        if (o->aligns != NULL) {
            g_string_append(s, " aligns");
            for (guint c = 0; c < o->aligns->len; c++) g_string_append_printf(s, " %s", (gchar*)g_ptr_array_index(o->aligns, c));
        }
        g_string_append(s, "]");
    }
    g_string_append(s, "\nsources:");
    for (guint i = 0; i < md->sources->len; i++) {
        const MdSource* src = &g_array_index(md->sources, MdSource, i);
        g_string_append_printf(s, " %d:%d", src->line, src->offset);
    }
    g_string_append_c(s, '\n');
}
#endif

#endif /* TEXT_DUMP_H */

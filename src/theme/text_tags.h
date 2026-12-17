#ifndef TEXT_TAGS_H
#define TEXT_TAGS_H

/* Text tags that follow the theme. text_tag_create() is
 * gtk_text_buffer_create_tag() where a string value may name a palette
 * role ("@accent", "@fg_subtle") or a font role ("@font_code",
 * "@font_ui"): the value is resolved now and remembered, and
 * text_tags_refresh_all() sets it again after the palette or fonts change,
 * in every buffer that has such tags.
 *
 * Colour properties of type GdkRGBA ("underline-rgba"...) take a string
 * here too (a colour or a role), not a GdkRGBA pointer. */
#include <gtk/gtk.h>
#include <gobject/gvaluecollector.h>

/* What text_tag_create() and text_tag_ensure() do, with the properties
 * collected: n names and values (string and GdkRGBA properties as a
 * string); stop_name, a property GtkTextTag does not have, or stop_error,
 * a value that could not be collected, ends the list there (NULL when
 * neither): warned about when the tag is made. ensure: the tag of the
 * table named name when there is one, untouched. */
GtkTextTag* text_tag_make(GtkTextBuffer* buffer, const gchar* name, gboolean ensure, guint n,
                          const gchar* const* names, const GValue* values, const gchar* stop_name,
                          const gchar* stop_error);

/* The properties of a NULL-terminated list collected for text_tag_make()
 * (a C-variadic function is a C wrapper: Rust cannot define one) */
static inline GtkTextTag* text_tag_make_valist(GtkTextBuffer* buffer, const gchar* name, gboolean ensure,
                                               const gchar* first_property, va_list args) {
    GObjectClass* klass = g_type_class_ref(GTK_TYPE_TEXT_TAG);
    GPtrArray* names = g_ptr_array_new();
    GArray* values = g_array_new(FALSE, TRUE, sizeof(GValue));
    g_array_set_clear_func(values, (GDestroyNotify)g_value_unset);
    const gchar* stop_name = NULL;
    gchar* stop_error = NULL;
    for (const gchar* p = first_property; p != NULL; p = va_arg(args, const gchar*)) {
        GParamSpec* pspec = g_object_class_find_property(klass, p);
        if (pspec == NULL) {
            stop_name = p;
            break;
        }
        GType type = G_PARAM_SPEC_VALUE_TYPE(pspec);
        GValue value = G_VALUE_INIT;
        if (type == G_TYPE_STRING || type == GDK_TYPE_RGBA) {
            g_value_init(&value, G_TYPE_STRING);
            g_value_set_static_string(&value, va_arg(args, const gchar*));
        } else {
            G_VALUE_COLLECT_INIT(&value, type, args, 0, &stop_error);
            if (stop_error != NULL) break;
        }
        g_ptr_array_add(names, (gpointer)p);
        g_array_append_val(values, value);
    }
    GtkTextTag* tag = text_tag_make(buffer, name, ensure, names->len, (const gchar* const*)names->pdata,
                                    (const GValue*)(gpointer)values->data, stop_name, stop_error);
    g_free(stop_error);
    g_array_unref(values);
    g_ptr_array_unref(names);
    g_type_class_unref(klass);
    return tag;
}

static inline GtkTextTag* text_tag_create(GtkTextBuffer* buffer, const gchar* name, const gchar* first_property,
                                          ...) G_GNUC_NULL_TERMINATED;
static inline GtkTextTag* text_tag_create(GtkTextBuffer* buffer, const gchar* name, const gchar* first_property,
                                          ...) {
    va_list args;
    va_start(args, first_property);
    GtkTextTag* tag = text_tag_make_valist(buffer, name, FALSE, first_property, args);
    va_end(args);
    return tag;
}

/* The tag of the table named name, created with the properties if missing */
static inline GtkTextTag* text_tag_ensure(GtkTextBuffer* buffer, const gchar* name, const gchar* first_property,
                                          ...) G_GNUC_NULL_TERMINATED;
static inline GtkTextTag* text_tag_ensure(GtkTextBuffer* buffer, const gchar* name, const gchar* first_property,
                                          ...) {
    va_list args;
    va_start(args, first_property);
    GtkTextTag* tag = text_tag_make_valist(buffer, name, TRUE, first_property, args);
    va_end(args);
    return tag;
}

/* Resolve the role values of every tag made by text_tag_create() again */
void text_tags_refresh_all(void);

/* "@role" -> current value (static string), NULL if s is not a role */
const gchar* text_tags_resolve(const gchar* s);

#endif /* TEXT_TAGS_H */

#ifndef JSON_VIEW_H
#define JSON_VIEW_H

#include <glib.h>

#include "preview/preview_doc.h"

/* JSON pretty-printer for the preview: parses a document (tolerant: comments,
 * trailing commas, unquoted keys, NaN / Infinity, as in JSONC and JSON5) or a
 * JSON Lines file (one value per line), and appends it re-indented with two
 * spaces and coloured like VS Code: keys, strings, numbers, keywords. Short
 * arrays of scalars stay on one line. Strings are kept as written (escapes
 * included). Pure GLib, unit-tested. */

/* Most lines written; the rest is replaced by a note */
#define JSON_VIEW_MAX_LINES 10000

typedef struct {
    gboolean lines;        /* JSON Lines: several top-level values */
    guint n_values;        /* top-level values */
    gchar root;            /* '{', '[' or 0 (scalar) of the first value */
    guint n_root_items;    /* keys or items of the first value */
    gint level;            /* fold level in effect (PreviewFold.level, never AUTO) */
    gboolean cut;          /* the cut text ended inside a value (shown up to there) */
} JsonViewInfo;

/* Append the pretty-printed text to doc. FALSE with error set (line and
 * column of the problem) when the text is not JSON; doc is then unchanged. */
gboolean json_view_append(PreviewDoc* doc, const gchar* text, gsize len, JsonViewInfo* info,
                          GError** error);
/* The same, for a text that may stop before the end of the file (cut: the
 * first PREVIEW_BYTES of a large file): the values open at the end are shown
 * up to there, the last one ending with a dimmed "…" line instead of its
 * bracket, and a number, word or string the cut may have shortened is left
 * out. Folds the objects and arrays written on several lines as fold
 * asks (NULL: PREVIEW_FOLD_AUTO), each recorded as a fold point of doc named
 * by its path ("$", "$.name", "$.list[2]", "$[\"odd key\"]"; "$[n]" is
 * record n of JSON Lines). PREVIEW_FOLD_AUTO opens everything when it fits in
 * JSON_VIEW_MAX_LINES, else folds below the deepest level that fits (with a
 * note saying so). The members of an outer object are tagged
 * PREVIEW_STYLE_OUTLINE1 for the tagbar, and each line gets the path of its
 * value (preview_doc_add_path(); a closing bracket: its block's). */
gboolean json_view_append_folded(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut,
                                 const PreviewFold* fold, JsonViewInfo* info, GError** error);

/* The whole preview of a JSON file in doc (monospace, not wrapped): a
 * dimmed summary line ("Object · 12 keys", "JSON Lines · 30 records"), the
 * note if not NULL (the text was cut), then json_view_append_folded().
 * FALSE with error set when the text is not JSON. */
gboolean json_view_build(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut,
                         const PreviewFold* fold, const gchar* note, GError** error);

/* The same as a tree (data_tree.h): the members of the document (the
 * records of JSON Lines, "$[n]") are the first level, with the same fold
 * points and paths as json_view_build() */
gboolean json_view_build_tree(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut,
                              const PreviewFold* fold, const gchar* note, GError** error);

/* --- Reading JSON values (notebooks...) --- */

typedef struct JsonValue JsonValue;

typedef enum {
    JSON_VALUE_OBJECT,
    JSON_VALUE_ARRAY,
    JSON_VALUE_STRING,
    JSON_VALUE_NUMBER,
    JSON_VALUE_KEYWORD   /* true, false, null */
} JsonValueType;

/* Parse one JSON value (same tolerance as json_view_append()); NULL with
 * error set if invalid. The tree points into text: keep text alive until
 * json_value_free(). */
JsonValue* json_value_parse(const gchar* text, gsize len, GError** error);
void json_value_free(JsonValue* value);
G_DEFINE_AUTOPTR_CLEANUP_FUNC(JsonValue, json_value_free)

JsonValueType json_value_get_type(const JsonValue* value);
/* Member of an object (NULL if missing or value is not an object) */
const JsonValue* json_value_get(const JsonValue* value, const gchar* key);
/* Items of an array or members of an object */
guint json_value_get_length(const JsonValue* value);
const JsonValue* json_value_get_item(const JsonValue* value, guint index);
/* Name of an object member (an item of json_value_get_item() on an object),
 * unquoted and unescaped; NULL for an array item. Caller frees. */
gchar* json_value_dup_key(const JsonValue* member);
/* String value unescaped, or the raw text of a number / keyword. Caller frees. */
gchar* json_value_dup_string(const JsonValue* value);
/* Text of a string, or the concatenation of an array of strings (Jupyter
 * "source" fields), NULL otherwise. Caller frees. */
gchar* json_value_dup_text(const JsonValue* value);
/* Number value (0 if not a number) */
gdouble json_value_get_number(const JsonValue* value);
/* The value written back as compact JSON (keys and strings double-quoted,
 * NaN and Infinity as null), "null" for NULL. Caller frees. */
gchar* json_value_to_json(const JsonValue* value);

#endif /* JSON_VIEW_H */

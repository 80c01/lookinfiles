/* Differential test of text_tags (tools/rust_difftest.sh
 * src/theme/text_tags.c, the old C built with its own header: see the
 * replay line in docs/rust-port-status.md). The old C (c_text_tag_*) and
 * the Rust (text_tag_create() and text_tag_ensure(), the C wrappers of the
 * new header) each fill buffers of their own through the same random
 * calls: tags created or ensured (names NULL, new, existing) with lists of
 * properties of every kind (strings and GdkRGBA as colours, palette roles
 * known or not, font roles, NULL; integers, doubles, enums, booleans; a
 * property set twice; an unknown property ending the list), tags removed
 * from their table (finalized), the palette and the fonts changed then
 * text_tags_refresh_all(), text_tags_resolve() on random strings. Compared
 * after each call: the tag returned, every property of every tag still in
 * the tables (g_strdup_value_contents()), the messages logged (warnings,
 * criticals) and text_tags_resolve() (its value, and whether it is the
 * palette's or the fonts' own string).
 *
 * usage: run <rounds> <seed> */
#include "theme/text_tags.h"
#include "theme/fonts.h"
#include "theme/palette.h"

GtkTextTag* c_text_tag_create(GtkTextBuffer* buffer, const gchar* name, const gchar* first_property, ...);
GtkTextTag* c_text_tag_ensure(GtkTextBuffer* buffer, const gchar* name, const gchar* first_property, ...);
void c_text_tags_refresh_all(void);
const gchar* c_text_tags_resolve(const gchar* s);

static GRand* rnd;
static guint64 checks, differences;
static GString* logs[2];
static gint side;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) g_print("DIFF %s round %u\n  C:    %.2500s\n  Rust: %.2500s\n", what, round, c, r);
    }
}

/* Every message, structured or not, logged by the side running */
static GLogWriterOutput on_log(GLogLevelFlags level, const GLogField* fields, gsize n, gpointer data) {
    (void)data;
    const gchar *domain = "-", *message = "";
    for (gsize i = 0; i < n; i++) {
        if (g_strcmp0(fields[i].key, "GLIB_DOMAIN") == 0) domain = fields[i].value;
        if (g_strcmp0(fields[i].key, "MESSAGE") == 0) message = fields[i].value;
    }
    g_string_append_printf(logs[side], "[%s %d %s]", domain, level & G_LOG_LEVEL_MASK, message);
    return G_LOG_WRITER_HANDLED;
}

static const gchar* colour(void) {
    static const gchar* const C[] = {"@accent", "@fg_subtle", "@bg_view", "#123456", "red", "@nope", "@",
                                     "@font_code", "not a colour", NULL, ""};
    return C[pick(G_N_ELEMENTS(C))];
}

static const gchar* family(void) {
    static const gchar* const F[] = {"@font_code", "@font_ui", "@font_serif", "Sans", "@accent", "@x", NULL, "Monospace"};
    return F[pick(G_N_ELEMENTS(F))];
}

static const gchar* tag_name(void) {
    static const gchar* const N[] = {NULL, "a", "b", "c", "d", "e"};
    return N[pick(G_N_ELEMENTS(N))];
}

/* The same call on a side, by template t with the values drawn */
typedef struct {
    gint t;
    const gchar *name, *s1, *s2, *s3;
    gint i;
    gdouble d;
    gboolean b;
} Call;

#define CALL(fn, buffer, c, ...) fn(buffer, c->name, __VA_ARGS__)

static GtkTextTag* call(gint k, GtkTextBuffer* buffer, const Call* c, gboolean ensure) {
    GtkTextTag* (*fn)(GtkTextBuffer*, const gchar*, const gchar*, ...) =
        k == 0 ? (ensure ? c_text_tag_ensure : c_text_tag_create) : NULL;
    if (k == 0) {
        switch (c->t) {
        case 0: return CALL(fn, buffer, c, NULL);
        case 1: return CALL(fn, buffer, c, "foreground", c->s1, NULL);
        case 2: return CALL(fn, buffer, c, "foreground", c->s1, "weight", c->i, NULL);
        case 3: return CALL(fn, buffer, c, "family", c->s2, "scale", c->d, "underline-rgba", c->s3, NULL);
        case 4: return CALL(fn, buffer, c, "background", c->s1, "nosuch", "x", "weight", c->i, NULL);
        case 5: return CALL(fn, buffer, c, "paragraph-background", c->s1, "style", c->i % 3, "foreground-rgba", c->s3, NULL);
        case 6: return CALL(fn, buffer, c, "weight", c->i, "foreground", c->s1, "foreground", c->s3, NULL);
        case 7: return CALL(fn, buffer, c, "editable", c->b, "family", c->s2, "font", c->s2, NULL);
        case 8: return CALL(fn, buffer, c, "left-margin", c->i, "underline", c->i % 5, "strikethrough-rgba", c->s1, NULL);
        default: return CALL(fn, buffer, c, "family", c->s2, "family", c->s1, "background-rgba", c->s3, NULL);
        }
    }
    if (ensure) {
        switch (c->t) {
        case 0: return text_tag_ensure(buffer, c->name, NULL);
        case 1: return text_tag_ensure(buffer, c->name, "foreground", c->s1, NULL);
        case 2: return text_tag_ensure(buffer, c->name, "foreground", c->s1, "weight", c->i, NULL);
        case 3: return text_tag_ensure(buffer, c->name, "family", c->s2, "scale", c->d, "underline-rgba", c->s3, NULL);
        case 4: return text_tag_ensure(buffer, c->name, "background", c->s1, "nosuch", "x", "weight", c->i, NULL);
        case 5: return text_tag_ensure(buffer, c->name, "paragraph-background", c->s1, "style", c->i % 3, "foreground-rgba", c->s3, NULL);
        case 6: return text_tag_ensure(buffer, c->name, "weight", c->i, "foreground", c->s1, "foreground", c->s3, NULL);
        case 7: return text_tag_ensure(buffer, c->name, "editable", c->b, "family", c->s2, "font", c->s2, NULL);
        case 8: return text_tag_ensure(buffer, c->name, "left-margin", c->i, "underline", c->i % 5, "strikethrough-rgba", c->s1, NULL);
        default: return text_tag_ensure(buffer, c->name, "family", c->s2, "family", c->s1, "background-rgba", c->s3, NULL);
        }
    }
    switch (c->t) {
    case 0: return text_tag_create(buffer, c->name, NULL);
    case 1: return text_tag_create(buffer, c->name, "foreground", c->s1, NULL);
    case 2: return text_tag_create(buffer, c->name, "foreground", c->s1, "weight", c->i, NULL);
    case 3: return text_tag_create(buffer, c->name, "family", c->s2, "scale", c->d, "underline-rgba", c->s3, NULL);
    case 4: return text_tag_create(buffer, c->name, "background", c->s1, "nosuch", "x", "weight", c->i, NULL);
    case 5: return text_tag_create(buffer, c->name, "paragraph-background", c->s1, "style", c->i % 3, "foreground-rgba", c->s3, NULL);
    case 6: return text_tag_create(buffer, c->name, "weight", c->i, "foreground", c->s1, "foreground", c->s3, NULL);
    case 7: return text_tag_create(buffer, c->name, "editable", c->b, "family", c->s2, "font", c->s2, NULL);
    case 8: return text_tag_create(buffer, c->name, "left-margin", c->i, "underline", c->i % 5, "strikethrough-rgba", c->s1, NULL);
    default: return text_tag_create(buffer, c->name, "family", c->s2, "family", c->s1, "background-rgba", c->s3, NULL);
    }
}

/* Every property of a tag */
static void dump_tag(GString* s, GtkTextTag* tag) {
    guint n = 0;
    GParamSpec** specs = g_object_class_list_properties(G_OBJECT_GET_CLASS(tag), &n);
    for (guint i = 0; i < n; i++) {
        if (!(specs[i]->flags & G_PARAM_READABLE)) continue;
        GValue v = G_VALUE_INIT;
        g_value_init(&v, specs[i]->value_type);
        g_object_get_property(G_OBJECT(tag), specs[i]->name, &v);
        gchar* text;
        GType t = specs[i]->value_type;
        if (t == GDK_TYPE_RGBA) {
            const GdkRGBA* c = g_value_get_boxed(&v);
            text = c != NULL ? gdk_rgba_to_string(c) : g_strdup("NULL");
        } else if (t == PANGO_TYPE_FONT_DESCRIPTION) {
            const PangoFontDescription* d = g_value_get_boxed(&v);
            text = d != NULL ? pango_font_description_to_string(d) : g_strdup("NULL");
        } else if (G_TYPE_FUNDAMENTAL(t) == G_TYPE_BOXED || G_TYPE_FUNDAMENTAL(t) == G_TYPE_POINTER) {
            text = g_strdup(g_value_peek_pointer(&v) != NULL ? "set" : "NULL");
        } else {
            text = g_strdup_value_contents(&v);
        }
        g_string_append_printf(s, " %s=%s", specs[i]->name, text);
        g_free(text);
        g_value_unset(&v);
    }
    g_free(specs);
    g_string_append_c(s, '\n');
}

static void collect(GtkTextTag* tag, gpointer data) {
    g_ptr_array_add(data, tag);
}

/* The tables: named tags by name, anonymous ones in order of priority */
static gchar* dump_buffers(GtkTextBuffer** buffers) {
    GString* s = g_string_new(NULL);
    for (gint b = 0; b < 2; b++) {
        GtkTextTagTable* table = gtk_text_buffer_get_tag_table(buffers[b]);
        g_string_append_printf(s, "buffer %d: %d tags\n", b, gtk_text_tag_table_get_size(table));
        static const gchar* const NAMES[] = {"a", "b", "c", "d", "e"};
        for (guint i = 0; i < G_N_ELEMENTS(NAMES); i++) {
            GtkTextTag* t = gtk_text_tag_table_lookup(table, NAMES[i]);
            if (t != NULL) dump_tag(s, t);
        }
    }
    return g_string_free(s, FALSE);
}

/* The anonymous tags' properties, by priority */
static gchar* dump_anonymous(GtkTextBuffer** buffers) {
    GString* s = g_string_new(NULL);
    for (gint b = 0; b < 2; b++) {
        GtkTextTagTable* table = gtk_text_buffer_get_tag_table(buffers[b]);
        gint size = gtk_text_tag_table_get_size(table);
        GtkTextTag** by_priority = g_new0(GtkTextTag*, size);
        GPtrArray* all = g_ptr_array_new();
        gtk_text_tag_table_foreach(table, collect, all);
        for (guint i = 0; i < all->len; i++) {
            GtkTextTag* t = g_ptr_array_index(all, i);
            by_priority[gtk_text_tag_get_priority(t)] = t;
        }
        for (gint i = 0; i < size; i++) {
            gchar* name = NULL;
            g_object_get(by_priority[i], "name", &name, NULL);
            if (name == NULL) dump_tag(s, by_priority[i]);
            g_free(name);
        }
        g_ptr_array_unref(all);
        g_free(by_priority);
    }
    return g_string_free(s, FALSE);
}

static GtkTextBuffer* buffers[2][2];

static gchar* side_state(gint k, GtkTextTag* returned) {
    gchar* named = dump_buffers(buffers[k]);
    gchar* anon = dump_anonymous(buffers[k]);
    gchar* ret = NULL;
    if (returned == NULL) ret = g_strdup("returned NULL");
    else {
        gchar* name = NULL;
        g_object_get(returned, "name", &name, NULL);
        ret = g_strdup_printf("returned %s priority %d", name != NULL ? name : "(anonymous)",
                              gtk_text_tag_get_priority(returned));
        g_free(name);
    }
    gchar* s = g_strdup_printf("%s\nlog %s\n%s%s", ret, logs[k]->str, named, anon);
    g_free(ret);
    g_free(named);
    g_free(anon);
    return s;
}

static void test_one(guint round) {
    for (gint k = 0; k < 2; k++) {
        for (gint b = 0; b < 2; b++) buffers[k][b] = gtk_text_buffer_new(NULL);
    }
    for (gint step = 1 + pick(25); step > 0; step--) {
        gint what = pick(10);
        Call c = {pick(10), tag_name(), colour(), family(), colour(), pick(1000), g_rand_double_range(rnd, 0.1, 3), pick(2)};
        gint b = pick(2);
        gint remove_at = pick(6);
        static const gchar* const PROBES[] = {"@accent", "@font_code", "@font_ui", "@font_serif", "@nope", "accent",
                                              "@", "", NULL, "@bg_view", "@fg_subtle"};
        const gchar* probe = PROBES[pick(G_N_ELEMENTS(PROBES))];
        /* The palette and fonts are shared: changed once, both refresh */
        if (what == 8) {
            if (pick(3) == 0) {
                palette_reset();
                fonts_reset();
            } else {
                gchar* v = g_strdup_printf("#%06x", g_rand_int(rnd) & 0xffffff);
                palette_set((PaletteRole)pick(PAL_COUNT), v);
                g_free(v);
                if (pick(2)) fonts_set(pick(2) ? FONT_CODE : FONT_UI, pick(2) ? "Serif" : "Monospace", 10 + pick(8));
            }
        }
        gchar* st[2];
        for (gint k = 0; k < 2; k++) {
            side = k;
            g_string_truncate(logs[k], 0);
            GtkTextTag* returned = NULL;
            if (what < 4) {
                /* A name already in the table: GTK refuses it (and the
                 * old C crashed on the NULL tag), so a new name or none */
                Call fresh = c;
                if (c.name != NULL && gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buffers[k][b]), c.name))
                    fresh.name = NULL;
                returned = call(k, buffers[k][b], &fresh, FALSE);
            } else if (what < 7) {
                returned = call(k, buffers[k][b], &c, TRUE);
            } else if (what == 7) {
                /* Remove a named tag (finalized: its bindings go) */
                GtkTextTagTable* table = gtk_text_buffer_get_tag_table(buffers[k][b]);
                static const gchar* const NAMES[] = {"a", "b", "c", "d", "e", "a"};
                GtkTextTag* t = gtk_text_tag_table_lookup(table, NAMES[remove_at]);
                if (t != NULL) gtk_text_tag_table_remove(table, t);
            } else if (what == 8) {
                (k == 0 ? c_text_tags_refresh_all : text_tags_refresh_all)();
            } else {
                const gchar* r = (k == 0 ? c_text_tags_resolve : text_tags_resolve)(probe);
                /* The value, and whether it is the palette's or the fonts'
                 * own storage (as the C gives it) */
                gboolean shared = FALSE;
                for (gint role = 0; role < PAL_COUNT; role++) shared |= (r == palette_color((PaletteRole)role));
                shared |= (r == fonts_family(FONT_CODE)) || (r == fonts_family(FONT_UI));
                g_string_append_printf(logs[k], "resolve %s shared %d", r != NULL ? r : "(null)", shared);
            }
            st[k] = side_state(k, returned);
        }
        gchar* label = g_strdup_printf("step %d template %d", what, c.t);
        same(label, round, st[0], st[1]);
        g_free(label);
        g_free(st[0]);
        g_free(st[1]);
    }
    for (gint k = 0; k < 2; k++) {
        for (gint b = 0; b < 2; b++) g_object_unref(buffers[k][b]);
    }
    palette_reset();
    fonts_reset();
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
    g_log_set_writer_func(on_log, NULL, NULL);
    g_setenv("GTK_A11Y", "none", TRUE);
    if (!gtk_init_check()) {
        g_printerr("no display: run under xvfb-run\n");
        return 2;
    }
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    for (guint round = 0; round < rounds; round++) test_one(round);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

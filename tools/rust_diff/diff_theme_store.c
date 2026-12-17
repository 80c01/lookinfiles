/* Differential test: old C theme_store (c_*, git show <port>~1) vs the Rust
 * port. usage: EXTRA_OBJS=$BUILD_DIR/theme_resources.o run <dir> <seed>
 * (dir: an empty scratch directory). Random INI texts parsed by both
 * (themes or errors); directories of random theme files listed by both
 * (themes, errors); random names applied by both from the same palette and
 * fonts (result, error, dark, every palette colour, fonts, icon set, the
 * current theme as INI); themes saved under random names; theme.ini files
 * with random choices and fonts read and written by both; icon set names. */
#include "theme/theme_store.h"
#include "theme/palette.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void c_theme_free(gpointer theme);
Theme* c_theme_parse(const gchar* text, const gchar* path, GError** error);
GPtrArray* c_theme_store_list(const gchar* dir, GPtrArray* errors);
gboolean c_theme_store_apply(GPtrArray* themes, const gchar* name, gboolean* dark, GError** error);
const gchar* c_theme_store_icon_set(void);
gboolean c_theme_store_icon_set_valid(const gchar* name);
gchar* c_theme_store_current_to_ini(const gchar* name, gboolean dark);
gchar* c_theme_store_save_current(const gchar* dir, const gchar* name, gboolean dark, GError** error);
void c_font_choice_clear(FontChoice* fonts);
void c_theme_store_load_fonts(const gchar* path, FontChoice* fonts);
gboolean c_theme_store_save_fonts(const gchar* path, const FontChoice* fonts, GError** error);
void c_theme_store_apply_fonts(const FontChoice* fonts);
gchar* c_theme_store_user_dir(void);
gchar* c_theme_store_choice_path(void);
gchar* c_theme_store_load_choice(const gchar* path);
gboolean c_theme_store_save_choice(const gchar* path, const gchar* name, GError** error);

static gint failures;
static glong compared, themes_seen, chained;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 200 ? i - 200 : 0;
        printf("DIFF %s at %zu\n  input: %.400s\n  C:    %.600s\n  Rust: %.600s\n", what, i, ctx, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* error_text(GError** error) {
    gchar* s = *error ? g_strdup_printf("%s [%s %d]", (*error)->message, g_quark_to_string((*error)->domain), (*error)->code)
                      : g_strdup("(no error)");
    g_clear_error(error);
    return s;
}

static void theme_dump(GString* s, const Theme* t) {
    themes_seen++;
    g_string_append_printf(s, "\ntheme %s|%s d%d hd%d icons %s path %s", t->name, t->inherits ? t->inherits : "-", t->dark,
                           t->has_dark, t->icon_set ? t->icon_set : "-", t->path ? t->path : "-");
    GHashTableIter it;
    gpointer k, v;
    g_hash_table_iter_init(&it, t->colors);
    while (g_hash_table_iter_next(&it, &k, &v)) g_string_append_printf(s, " %s=%s", (gchar*)k, (gchar*)v);
    for (gint r = 0; r < FONT_COUNT; r++)
        g_string_append_printf(s, " font%d %s/%d", r, t->font_family[r] ? t->font_family[r] : "-", t->font_size[r]);
}

static gchar* parsed(Theme* t, GError** error, gboolean rust) {
    if (t == NULL) return error_text(error);
    GString* s = g_string_new("ok");
    theme_dump(s, t);
    if (rust) theme_free(t);
    else c_theme_free(t);
    return g_string_free(s, FALSE);
}

static gchar* list_dump(GPtrArray* themes, GPtrArray* errors) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < themes->len; i++) theme_dump(s, g_ptr_array_index(themes, i));
    for (guint i = 0; errors && i < errors->len; i++) g_string_append_printf(s, "\nerror %s", (gchar*)g_ptr_array_index(errors, i));
    return g_string_free(s, FALSE);
}

static gchar* state(gboolean ok, GError** error, gboolean dark, const gchar* icons, gchar* ini) {
    GString* s = g_string_new(NULL);
    gchar* e = error_text(error);
    g_string_append_printf(s, "ok%d %s dark%d icons %s", ok, e, dark, icons ? icons : "-");
    g_free(e);
    for (gint i = 0; i < PAL_COUNT; i++) g_string_append_printf(s, " %s", palette_color((PaletteRole)i));
    for (gint r = 0; r < FONT_COUNT; r++) g_string_append_printf(s, " %s/%d", fonts_family((FontRole)r), fonts_size((FontRole)r));
    g_string_append_printf(s, "\n%s", ini);
    g_free(ini);
    return g_string_free(s, FALSE);
}

static const gchar* const NAMES[] = { "Dark Modern", "Light Modern", "High Contrast Dark", "A", "B", "C", "Loop1", "Loop2",
                                      "Solarized Light", "  Spaced  ", "", "Missing" };

static const gchar* pick(GRand* rnd, const gchar* const* items, gint n) { return items[g_rand_int_range(rnd, 0, n)]; }
#define PICK(rnd, a) pick(rnd, a, G_N_ELEMENTS(a))

static void random_line(GRand* rnd, GString* s, gint group) {
    static const gchar* const THEME_KEYS[] = { "name", "name", "inherits", "dark", "icons", "unknown", "name[fr]", "Name" };
    static const gchar* const DARK[] = { "true", "FALSE", "True ", "yes", "", "1" };
    static const gchar* const ICONS[] = { "desktop", "default", "a b", "", "x_y-2",
                                          "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "é" };
    static const gchar* const COLORS[] = { "#abc", "#a1b2c3", "  #ABCDEF  ", "red", "#12345", "", "#1234567", "#ggg", "\\s#fff" };
    static const gchar* const FONT_KEYS[] = { "ui", "ui_size", "code", "code_size", "weird", "UI" };
    static const gchar* const FAMILIES[] = { "Ubuntu, sans-serif", "", "Bad;Font", "JetBrains Mono, monospace", " Mono ",
                                             "'Quoted'", "a,,b" };
    static const gchar* const SIZES[] = { "12", "+12", "0x10", " 14 ", "6", "72", "73", "5", "", "99999999999999999999", "-1",
                                          "12px", "13.5" };
    switch (group) {
    case 0: {
        const gchar* key = PICK(rnd, THEME_KEYS);
        const gchar* v = strcmp(key, "dark") == 0 ? PICK(rnd, DARK) : strcmp(key, "icons") == 0 ? PICK(rnd, ICONS) : PICK(rnd, NAMES);
        g_string_append_printf(s, "%s=%s\n", key, v);
        break;
    }
    case 1: {
        /* Mostly a few roles, so that a theme and its parents set the same ones */
        gint pick_role = g_rand_int_range(rnd, 0, 3) == 0 ? g_rand_int_range(rnd, 0, PAL_COUNT) : g_rand_int_range(rnd, 0, 4);
        const gchar* role = g_rand_int_range(rnd, 0, 10) == 0 ? "nope" : palette_name((PaletteRole)pick_role);
        g_string_append_printf(s, "%s=%s\n", role, PICK(rnd, COLORS));
        break;
    }
    case 2: {
        const gchar* key = PICK(rnd, FONT_KEYS);
        g_string_append_printf(s, "%s=%s\n", key, g_str_has_suffix(key, "size") ? PICK(rnd, SIZES) : PICK(rnd, FAMILIES));
        break;
    }
    default:
        g_string_append(s, PICK(rnd, ((const gchar* const[]){ "# comment\n", "\n", "garbage line\n", "x=1\n" })));
    }
}

/* A valid line of a group (Theme: nothing more than its name, inherits, dark) */
static void valid_line(GRand* rnd, GString* s, gint group) {
    if (group == 1) {
        gint role = g_rand_int_range(rnd, 0, 3) == 0 ? g_rand_int_range(rnd, 0, PAL_COUNT) : g_rand_int_range(rnd, 0, 4);
        g_string_append_printf(s, "%s=#%06x\n", palette_name((PaletteRole)role), g_rand_int_range(rnd, 0, 0x1000000));
    } else if (group == 2) {
        if (g_rand_boolean(rnd)) g_string_append_printf(s, "%s=Mono%d, monospace\n", g_rand_boolean(rnd) ? "ui" : "code", g_rand_int_range(rnd, 0, 3));
        else g_string_append_printf(s, "%s=%d\n", g_rand_boolean(rnd) ? "ui_size" : "code_size", g_rand_int_range(rnd, 6, 73));
    }
}

static gchar* random_ini(GRand* rnd, gboolean valid_bias) {
    static const gchar* const GROUPS[] = { "[Theme]", "[Colors]", "[Fonts]", "[Other]", "[theme]", "" };
    GString* s = g_string_new(NULL);
    gint n_groups = valid_bias ? g_rand_int_range(rnd, 1, 4) : g_rand_int_range(rnd, 0, 5);
    for (gint g = 0; g < n_groups; g++) {
        gint kind = valid_bias ? g % 3 : g_rand_int_range(rnd, 0, G_N_ELEMENTS(GROUPS));
        if (g_rand_int_range(rnd, 0, valid_bias ? 100 : 30) == 0) kind = 3;
        g_string_append_printf(s, "%s\n", GROUPS[kind]);
        gint n = g_rand_int_range(rnd, 0, kind == 1 ? 8 : 4);
        if (kind == 0 && valid_bias) {
            g_string_append_printf(s, "name=%s\n", PICK(rnd, NAMES));
            if (g_rand_boolean(rnd)) g_string_append_printf(s, "inherits=%s\n", PICK(rnd, NAMES));
            if (g_rand_boolean(rnd)) g_string_append_printf(s, "dark=%s\n", g_rand_boolean(rnd) ? "true" : "false");
            if (g_rand_int_range(rnd, 0, 4) == 0) g_string_append_printf(s, "icons=%s\n", g_rand_boolean(rnd) ? "default" : "desktop");
        }
        for (gint i = 0; i < n; i++) {
            if (valid_bias && g_rand_int_range(rnd, 0, 30) != 0) valid_line(rnd, s, kind);
            else random_line(rnd, s, valid_bias ? MIN(kind, 3) : g_rand_int_range(rnd, 0, 4));
        }
    }
    return g_string_free(s, FALSE);
}

static void fonts_snapshot(GString* s, const FontChoice* f) {
    for (gint r = 0; r < FONT_COUNT; r++) g_string_append_printf(s, " %s/%d", f->family[r] ? f->family[r] : "-", f->size[r]);
}

static gchar* file_text(const gchar* path) {
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) return g_strdup("(missing)");
    return text;
}

int main(int argc, char** argv) {
    if (argc < 3) return 2;
    GRand* rnd = g_rand_new_with_seed(atoi(argv[2]));
    const gchar* root = argv[1];

    /* Parsing */
    for (gint k = 0; k < 30000; k++) {
        gchar* text = random_ini(rnd, g_rand_boolean(rnd));
        const gchar* path = g_rand_boolean(rnd) ? NULL : "/x/t.ini";
        GError *ec = NULL, *er = NULL;
        gchar* c = parsed(c_theme_parse(text, path, &ec), &ec, FALSE);
        gchar* r = parsed(theme_parse(text, path, &er), &er, TRUE);
        same("parse", text, c, r);
        g_free(text);
    }

    /* Lists, apply, save */
    for (gint d = 0; d < 400; d++) {
        gchar* dir = g_strdup_printf("%s/d%d", root, d);
        g_mkdir_with_parents(dir, 0755);
        gint n = g_rand_int_range(rnd, 0, 7);
        for (gint i = 0; i < n; i++) {
            static const gchar* const FILES[] = { "a.ini", "b.ini", "c.ini", "z.INI", "notes.txt", "light.ini", "0.ini" };
            gchar* path = g_build_filename(dir, PICK(rnd, FILES), NULL);
            gchar* text = random_ini(rnd, g_rand_int_range(rnd, 0, 4) != 0);
            g_file_set_contents(path, text, -1, NULL);
            g_free(text);
            g_free(path);
        }
        if (g_rand_int_range(rnd, 0, 10) == 0) {
            gchar* sub = g_build_filename(dir, "dir.ini", NULL);
            g_mkdir_with_parents(sub, 0755);
            g_free(sub);
        }
        const gchar* list_dir = g_rand_int_range(rnd, 0, 20) == 0 ? NULL : dir;
        gboolean want_errors = g_rand_int_range(rnd, 0, 5) != 0;
        GPtrArray* ec = want_errors ? g_ptr_array_new_with_free_func(g_free) : NULL;
        GPtrArray* er = want_errors ? g_ptr_array_new_with_free_func(g_free) : NULL;
        GPtrArray* tc = c_theme_store_list(list_dir, ec);
        GPtrArray* tr = theme_store_list(list_dir, er);
        same("list", dir, list_dump(tc, ec), list_dump(tr, er));
        for (gint a = 0; a < 16; a++) {
            const gchar* name = g_rand_int_range(rnd, 0, 15) == 0 ? NULL : PICK(rnd, NAMES);
            gchar* ini_name = g_strdup_printf("Saved %d", a);
            GError *gc = NULL, *gr = NULL;
            gboolean dc = 7, dr = 7;
            gboolean* dark_c = g_rand_int_range(rnd, 0, 8) == 0 ? NULL : &dc;
            gboolean* dark_r = dark_c ? &dr : NULL;
            palette_reset();
            fonts_reset();
            gboolean okc = c_theme_store_apply(tc, name, dark_c, &gc);
            for (guint i = 0; okc && name != NULL && i < tc->len; i++) {
                const Theme* t = g_ptr_array_index(tc, i);
                if (strcmp(t->name, name) == 0 && t->inherits != NULL && strcmp(t->inherits, "Dark Modern") != 0) chained++;
            }
            gchar* sc = state(okc, &gc, dc, c_theme_store_icon_set(), c_theme_store_current_to_ini(ini_name, dc));
            palette_reset();
            fonts_reset();
            gboolean okr = theme_store_apply(tr, name, dark_r, &gr);
            gchar* sr = state(okr, &gr, dr, theme_store_icon_set(), theme_store_current_to_ini(ini_name, dr));
            same("apply", name ? name : "(null)", sc, sr);
            g_free(ini_name);
        }
        /* Save the current theme under a random name */
        static const gchar* const SAVE[] = { "My Theme!", "", "   ", "--", "été", "A/B", "Dark Modern", "x" };
        const gchar* save_name = g_rand_int_range(rnd, 0, 10) == 0 ? NULL : PICK(rnd, SAVE);
        gchar* save_c = g_strdup_printf("%s/save_c%d", dir, d);
        gchar* save_r = g_strdup_printf("%s/save_r%d", dir, d);
        if (g_rand_int_range(rnd, 0, 10) == 0) { /* a file in the way: the directory cannot be made */
            g_file_set_contents(save_c, "", 0, NULL);
            g_file_set_contents(save_r, "", 0, NULL);
        }
        GError *gc = NULL, *gr = NULL;
        gchar* pc = c_theme_store_save_current(save_c, save_name, TRUE, &gc);
        gchar* pr = theme_store_save_current(save_r, save_name, TRUE, &gr);
        gchar* rc = g_strdup_printf("%s %s %s", pc ? pc + strlen(save_c) : "-", error_text(&gc), pc ? file_text(pc) : "");
        gchar* rr = g_strdup_printf("%s %s %s", pr ? pr + strlen(save_r) : "-", error_text(&gr), pr ? file_text(pr) : "");
        /* Error messages name each side's directory */
        gchar* fix = rr;
        GString* swapped = g_string_new(NULL);
        for (gchar* p = fix; *p; p++) {
            if (g_str_has_prefix(p, save_r)) {
                g_string_append(swapped, save_c);
                p += strlen(save_r) - 1;
            } else {
                g_string_append_c(swapped, *p);
            }
        }
        g_free(rr);
        same("save", save_name ? save_name : "(null)", rc, g_string_free(swapped, FALSE));
        g_free(pc);
        g_free(pr);
        g_free(save_c);
        g_free(save_r);
        g_ptr_array_free(tc, TRUE);
        g_ptr_array_free(tr, TRUE);
        if (ec) g_ptr_array_free(ec, TRUE);
        if (er) g_ptr_array_free(er, TRUE);
        g_free(dir);
    }

    /* theme.ini: choice and fonts */
    for (gint k = 0; k < 3000; k++) {
        gchar* pc = g_strdup_printf("%s/choice/c%d/theme.ini", root, k);
        gchar* pr = g_strdup_printf("%s/choice/r%d/theme.ini", root, k);
        if (g_rand_int_range(rnd, 0, 6) != 0) {
            GString* s = g_string_new("# kept comment\n");
            if (g_rand_boolean(rnd)) g_string_append_printf(s, "[Theme]\ncurrent=%s\n", PICK(rnd, NAMES));
            if (g_rand_boolean(rnd)) {
                g_string_append(s, "[Fonts]\n# fonts comment\n");
                for (gint i = 0; i < 4; i++) random_line(rnd, s, 2);
            }
            if (g_rand_int_range(rnd, 0, 10) == 0) g_string_append(s, "broken\n");
            gchar* dc = g_path_get_dirname(pc);
            gchar* dr = g_path_get_dirname(pr);
            g_mkdir_with_parents(dc, 0755);
            g_mkdir_with_parents(dr, 0755);
            g_file_set_contents(pc, s->str, -1, NULL);
            g_file_set_contents(pr, s->str, -1, NULL);
            g_free(dc);
            g_free(dr);
            g_string_free(s, TRUE);
        }
        same("load_choice", pc, c_theme_store_load_choice(pc), theme_store_load_choice(pr));
        FontChoice fc = { 0 }, fr = { 0 };
        fc.family[0] = g_strdup("stale");
        fr.family[0] = g_strdup("stale");
        fc.size[1] = fr.size[1] = 9;
        gboolean null_path = g_rand_int_range(rnd, 0, 20) == 0;
        c_theme_store_load_fonts(null_path ? NULL : pc, &fc);
        theme_store_load_fonts(null_path ? NULL : pr, &fr);
        GString* a = g_string_new(NULL);
        GString* b = g_string_new(NULL);
        fonts_snapshot(a, &fc);
        fonts_snapshot(b, &fr);
        same("load_fonts", pc, g_string_free(a, FALSE), g_string_free(b, FALSE));
        /* Apply the fonts read */
        fonts_reset();
        c_theme_store_apply_fonts(&fc);
        gchar* applied_c = g_strdup_printf("%s/%d %s/%d", fonts_family(0), fonts_size(0), fonts_family(1), fonts_size(1));
        fonts_reset();
        theme_store_apply_fonts(&fr);
        gchar* applied_r = g_strdup_printf("%s/%d %s/%d", fonts_family(0), fonts_size(0), fonts_family(1), fonts_size(1));
        same("apply_fonts", pc, applied_c, applied_r);
        /* Write a choice and fonts */
        GError *gc = NULL, *gr = NULL;
        if (g_rand_boolean(rnd)) {
            const gchar* name = PICK(rnd, NAMES);
            gboolean okc = c_theme_store_save_choice(pc, name, &gc);
            gboolean okr = theme_store_save_choice(pr, name, &gr);
            same("save_choice", pc, g_strdup_printf("%d %s %s", okc, error_text(&gc), file_text(pc)),
                 g_strdup_printf("%d %s %s", okr, error_text(&gr), file_text(pr)));
        }
        if (g_rand_boolean(rnd)) {
            static const gchar* const FAMS[] = { "Ubuntu", "Mono, monospace", NULL };
            FontChoice w = { { g_strdup(PICK(rnd, FAMS)), g_strdup(PICK(rnd, FAMS)) },
                             { g_rand_int_range(rnd, -1, 30), g_rand_int_range(rnd, -1, 30) } };
            gboolean okc = c_theme_store_save_fonts(pc, &w, &gc);
            gboolean okr = theme_store_save_fonts(pr, &w, &gr);
            same("save_fonts", pc, g_strdup_printf("%d %s %s", okc, error_text(&gc), file_text(pc)),
                 g_strdup_printf("%d %s %s", okr, error_text(&gr), file_text(pr)));
            c_font_choice_clear(&w);
        }
        c_font_choice_clear(&fc);
        font_choice_clear(&fr);
        g_free(pc);
        g_free(pr);
    }
    same("user_dir", "-", c_theme_store_user_dir(), theme_store_user_dir());
    same("choice_path", "-", c_theme_store_choice_path(), theme_store_choice_path());
    same("load_choice", "NULL", c_theme_store_load_choice(NULL), theme_store_load_choice(NULL));

    /* Icon set names */
    for (gint k = 0; k < 100000; k++) {
        gchar name[80];
        gint n = g_rand_int_range(rnd, 0, k % 100 == 0 ? 70 : 12);
        static const gchar ALPHABET[] = "abcXYZ019-_ ./\xc3\xa9";
        for (gint i = 0; i < n; i++) name[i] = ALPHABET[g_rand_int_range(rnd, 0, sizeof ALPHABET - 1)];
        name[n] = '\0';
        same("icon_set_valid", name, g_strdup_printf("%d", c_theme_store_icon_set_valid(name)),
             g_strdup_printf("%d", theme_store_icon_set_valid(name)));
    }
    same("icon_set_valid", "NULL", g_strdup_printf("%d", c_theme_store_icon_set_valid(NULL)),
         g_strdup_printf("%d", theme_store_icon_set_valid(NULL)));
    printf("%ld themes, %ld applied through a parent, %ld comparisons, %d differences\n", themes_seen, chained, compared, failures);
    return failures != 0;
}

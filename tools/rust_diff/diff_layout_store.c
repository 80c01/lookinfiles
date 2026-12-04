/* Differential test: old C layout_store (c_*, git show <port>~1) vs the Rust
 * port. usage: run <dir> <seed> (dir: an empty scratch directory). Terminal
 * pane trees parsed, printed and counted; tool tab texts normalized, added
 * to and searched; editor grids; editor areas and Auto layouts of random
 * layouts and rules; summaries; customized or not; layouts read from and
 * written to key files; layouts.ini files loaded and saved; presets; find,
 * put and remove on arrays. */
#include "workspace/layout_store.h"

#include <glib/gstdio.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

SavedLayout* c_saved_layout_new(const gchar* name);
SavedLayout* c_saved_layout_copy(const SavedLayout* layout);
void c_saved_layout_free(gpointer layout);
gchar* c_saved_layout_summary(const SavedLayout* layout);
gchar* c_layout_store_tool_tabs_add(const gchar* text, const gchar* key, gint place);
gboolean c_layout_store_tool_tab_place(const gchar* text, const gchar* key, gint* place);
gchar* c_layout_store_tool_tabs_normalize(const gchar* text);
SavedLayout* c_layout_store_builtin_default(void);
gboolean c_layout_store_is_customized(const SavedLayout* layout);
GPtrArray* c_layout_store_presets(GPtrArray* saved);
SavedLayout* c_layout_store_auto(const SavedLayout* current, guint files, const AutoRules* rules, gint width, gint height);
gchar* c_layout_store_grid_splits(guint files, gint width, gint height);
void c_layout_store_editor_area(const SavedLayout* l, gint width, gint height, gint* editor_w, gint* editor_h);
gchar* c_layout_store_default_path(void);
GPtrArray* c_layout_store_load(const gchar* path);
SavedLayout* c_layout_store_load_default(const gchar* path);
gboolean c_layout_store_save(const gchar* path, GPtrArray* layouts, const SavedLayout* default_layout, GError** error);
SavedLayout* c_saved_layout_read(GKeyFile* kf, const gchar* group, const gchar* name);
void c_saved_layout_write(GKeyFile* kf, const gchar* group, const SavedLayout* layout, gboolean named);
SavedLayout* c_layout_store_find(GPtrArray* layouts, const gchar* name);
void c_layout_store_put(GPtrArray* layouts, SavedLayout* layout);
gboolean c_layout_store_remove(GPtrArray* layouts, const gchar* name);
TermLayoutNode* c_term_layout_parse(const gchar* text);
gchar* c_term_layout_to_string(const TermLayoutNode* node);
guint c_term_layout_count(const TermLayoutNode* node);
void c_term_layout_free(TermLayoutNode* node);

static gint failures;
static glong compared, parsed_trees, layouts_seen;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 200 ? i - 200 : 0;
        printf("DIFF %s at %zu\n  input: %.300s\n  C:    %.600s\n  Rust: %.600s\n", what, i, ctx, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static void layout_dump(GString* s, const SavedLayout* l) {
    layouts_seen++;
    g_string_append_printf(s, "\n[%s] %d%d%d%d%d%d %.17g %.17g %.17g T<%s> E<%s> tools<%s> tb%d%d%d w%d asis%d", l->name,
                           l->files_vis, l->preview_vis, l->term_vis, l->editor_dedicated, l->editor_left, l->stacked,
                           l->main_frac, l->right_frac, l->editor_frac, l->terminals, l->editor_splits, l->tool_tabs,
                           l->tagbars, l->editor_tagbar, l->preview_tagbar, l->tagbar_width, l->editor_tagbar_as_is);
}

static gchar* one(SavedLayout* l, gboolean rust) {
    GString* s = g_string_new(NULL);
    layout_dump(s, l);
    if (rust) saved_layout_free(l);
    else c_saved_layout_free(l);
    return g_string_free(s, FALSE);
}

static gchar* array_dump(GPtrArray* a) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < a->len; i++) layout_dump(s, g_ptr_array_index(a, i));
    return g_string_free(s, FALSE);
}

static const gchar* pick(GRand* rnd, const gchar* const* items, gint n) { return items[g_rand_int_range(rnd, 0, n)]; }
#define PICK(rnd, a) pick(rnd, a, G_N_ELEMENTS(a))

/* A terminal tree text, valid or slightly broken */
static void random_tree(GRand* rnd, GString* s, gint depth) {
    static const gchar* const FRACS[] = { "0.5", "0.333", "1", "0", "-3", "nan", "inf", "0x1p-1", " 0.4", "1e-400", "", "0.5x", ".25" };
    static const gchar* const TABS[] = { "", "", "2", "32", "33", "0", "01", "99999999999999999999999", "3x" };
    if (depth > 18 || g_rand_int_range(rnd, 0, 3) == 0) {
        g_string_append_printf(s, "%s%s", g_rand_int_range(rnd, 0, 30) == 0 ? "t" : "T", PICK(rnd, TABS));
        return;
    }
    g_string_append_printf(s, "%c%s%s(", g_rand_boolean(rnd) ? 'H' : 'V', g_rand_int_range(rnd, 0, 30) == 0 ? "" : ":", PICK(rnd, FRACS));
    random_tree(rnd, s, depth + 1);
    if (g_rand_int_range(rnd, 0, 40) != 0) g_string_append_c(s, ',');
    random_tree(rnd, s, depth + 1);
    if (g_rand_int_range(rnd, 0, 40) != 0) g_string_append_c(s, ')');
}

static gchar* tree_text(GRand* rnd) {
    if (g_rand_int_range(rnd, 0, 20) == 0) return g_strdup(PICK(rnd, ((const gchar* const[]){ "", "T", "T2", "x", "H:0.5(T,T)junk", "T,", " T" })));
    GString* s = g_string_new(NULL);
    random_tree(rnd, s, g_rand_int_range(rnd, 0, 3) == 0 ? 10 : 0);
    return g_string_free(s, FALSE);
}

static gchar* tool_text(GRand* rnd) {
    static const gchar* const KEYS[] = { "problems", "references", "a-1", "Up", "", "x", "toolong-toolong-toolong-toolong-x", "é", "a b" };
    static const gchar* const PLACES[] = { "p", "e0", "e1", "e63", "e64", "e01", "e", "ex", "P", "", "e99999999999999999999", "e-1", "e 1" };
    GString* s = g_string_new(NULL);
    gint n = g_rand_int_range(rnd, 0, 6);
    for (gint i = 0; i < n; i++) {
        if (i > 0 || g_rand_int_range(rnd, 0, 10) == 0) g_string_append_c(s, ';');
        if (g_rand_int_range(rnd, 0, 15) == 0) g_string_append(s, "noequals");
        else g_string_append_printf(s, "%s=%s", PICK(rnd, KEYS), PICK(rnd, PLACES));
    }
    return g_string_free(s, FALSE);
}

static gchar* splits_text(GRand* rnd) {
    static const gchar* const SPLITS[] = { "", "[0]", "H:0.500([0],[t,t])", "V:0.4([0],H:0.5([0],[0]))", "[t]", "[0,t,t,t]", "bad", "H:0.5([0])" };
    return g_strdup(PICK(rnd, SPLITS));
}

static gdouble random_frac(GRand* rnd) {
    switch (g_rand_int_range(rnd, 0, 8)) {
    case 0: return 0.0;
    case 1: return NAN;
    case 2: return g_rand_double_range(rnd, -1, 2);
    case 3: return 0.7;
    case 4: return 0.5;
    default: return g_rand_double(rnd);
    }
}

/* The same random layout from either side's constructor */
static SavedLayout* random_layout(GRand* rnd, gboolean rust, guint32 seed) {
    GRand* r = g_rand_new_with_seed(seed);
    static const gchar* const NAMES[] = { "Default", "Code", "Terminal", "Focus", "Mine", "", "Été" };
    const gchar* name = PICK(r, NAMES);
    SavedLayout* l = rust ? saved_layout_new(name) : c_saved_layout_new(name);
    if (g_rand_int_range(r, 0, 4) != 0) {
        l->files_vis = g_rand_boolean(r);
        l->preview_vis = g_rand_boolean(r);
        l->term_vis = g_rand_boolean(r);
        l->editor_dedicated = g_rand_boolean(r);
        l->editor_left = g_rand_int_range(r, 0, 4) == 0;
        l->stacked = g_rand_boolean(r);
        l->main_frac = random_frac(r);
        l->right_frac = random_frac(r);
        l->editor_frac = random_frac(r);
        g_free(l->terminals);
        l->terminals = tree_text(r);
        g_free(l->editor_splits);
        l->editor_splits = splits_text(r);
        g_free(l->tool_tabs);
        l->tool_tabs = tool_text(r);
        l->tagbars = g_rand_boolean(r);
        l->editor_tagbar = g_rand_boolean(r);
        l->preview_tagbar = g_rand_boolean(r);
        l->tagbar_width = g_rand_int_range(r, -5, 5000);
        l->editor_tagbar_as_is = g_rand_boolean(r);
    }
    g_rand_free(r);
    (void)rnd;
    return l;
}

static gchar* random_ini(GRand* rnd) {
    static const gchar* const GROUPS[] = { "Default", "Layout 1", "Layout 2", "Layout 3", "Other" };
    static const gchar* const KEYS[] = { "Name", "Explorer", "Preview", "Terminal", "EditorPanel", "EditorLeft", "TerminalBelow",
                                         "ExplorerWidth", "PreviewShare", "EditorShare", "TerminalPanes", "EditorSplits", "ToolTabs",
                                         "EditorTagbar", "PreviewTagbar", "TagbarWidth" };
    static const gchar* const BOOLS[] = { "true", "false", "1", "0", "yes", "", "TRUE" };
    static const gchar* const NUMS[] = { "0.3", "0.01", "0.99", "nan", "-inf", "1e5", "x", "", "0,5", "0.7 ", "12", "-7", "4001", "99999999999" };
    static const gchar* const NAMES[] = { "Mine", "Code", "Focus", "", "Mine", "Été", "a;b" };
    GString* s = g_string_new(NULL);
    gint n = g_rand_int_range(rnd, 0, 5);
    for (gint g = 0; g < n; g++) {
        g_string_append_printf(s, "[%s]\n", PICK(rnd, GROUPS));
        gint k = g_rand_int_range(rnd, 0, 12);
        for (gint i = 0; i < k; i++) {
            const gchar* key = PICK(rnd, KEYS);
            gchar* v;
            if (strcmp(key, "Name") == 0) v = g_strdup(PICK(rnd, NAMES));
            else if (strcmp(key, "TerminalPanes") == 0) v = tree_text(rnd);
            else if (strcmp(key, "EditorSplits") == 0) v = splits_text(rnd);
            else if (strcmp(key, "ToolTabs") == 0) v = tool_text(rnd);
            else if (strstr(key, "Width") || strstr(key, "Share")) v = g_strdup(PICK(rnd, NUMS));
            else v = g_strdup(PICK(rnd, BOOLS));
            g_string_append_printf(s, "%s=%s\n", key, v);
            g_free(v);
        }
    }
    if (g_rand_int_range(rnd, 0, 20) == 0) g_string_append(s, "garbage\n");
    return g_string_free(s, FALSE);
}

static gchar* kf_text(GKeyFile* kf) {
    gchar* t = g_key_file_to_data(kf, NULL, NULL);
    g_key_file_free(kf);
    return t;
}

int main(int argc, char** argv) {
    if (argc < 3) return 2;
    GRand* rnd = g_rand_new_with_seed(atoi(argv[2]));
    const gchar* root = argv[1];

    for (gint k = 0; k < 60000; k++) {
        gchar* t = tree_text(rnd);
        TermLayoutNode* nc = c_term_layout_parse(t);
        TermLayoutNode* nr = term_layout_parse(t);
        if (nc != NULL) parsed_trees++;
        same("term_layout", t, nc ? g_strdup_printf("%s #%u", c_term_layout_to_string(nc), c_term_layout_count(nc)) : g_strdup("NULL"),
             nr ? g_strdup_printf("%s #%u", term_layout_to_string(nr), term_layout_count(nr)) : g_strdup("NULL"));
        c_term_layout_free(nc);
        term_layout_free(nr);
        g_free(t);
    }
    same("term_layout", "NULL", g_strdup_printf("%p %u", (void*)c_term_layout_parse(NULL), c_term_layout_count(NULL)),
         g_strdup_printf("%p %u", (void*)term_layout_parse(NULL), term_layout_count(NULL)));
    same("term_to_string", "NULL", c_term_layout_to_string(NULL), term_layout_to_string(NULL));

    for (gint k = 0; k < 60000; k++) {
        gchar* t = g_rand_int_range(rnd, 0, 30) == 0 ? NULL : tool_text(rnd);
        same("normalize", t ? t : "(null)", c_layout_store_tool_tabs_normalize(t), layout_store_tool_tabs_normalize(t));
        static const gchar* const KEYS[] = { "problems", "references", "a-1", "Up", "", "new", NULL };
        const gchar* key = PICK(rnd, KEYS);
        gint place = g_rand_int_range(rnd, -3, 70);
        same("add", t ? t : "(null)", c_layout_store_tool_tabs_add(t, key, place), layout_store_tool_tabs_add(t, key, place));
        gint pc = 99, pr = 99;
        gboolean want = g_rand_int_range(rnd, 0, 10) != 0;
        gboolean fc = c_layout_store_tool_tab_place(t, key, want ? &pc : NULL);
        gboolean fr = layout_store_tool_tab_place(t, key, want ? &pr : NULL);
        same("place", t ? t : "(null)", g_strdup_printf("%d %d", fc, pc), g_strdup_printf("%d %d", fr, pr));
        g_free(t);
    }

    for (gint k = 0; k < 60000; k++) {
        guint files = g_rand_int_range(rnd, 0, 4) == 0 ? g_rand_int(rnd) : (guint)g_rand_int_range(rnd, 0, 7);
        gint w = g_rand_int_range(rnd, 0, 8) == 0 ? (gint)g_rand_int(rnd) : g_rand_int_range(rnd, -10, 4000);
        gint h = g_rand_int_range(rnd, 0, 8) == 0 ? (gint)g_rand_int(rnd) : g_rand_int_range(rnd, -10, 3000);
        gchar* ctx = g_strdup_printf("%u %d %d", files, w, h);
        same("grid", ctx, c_layout_store_grid_splits(files, w, h), layout_store_grid_splits(files, w, h));
        g_free(ctx);
    }

    for (gint k = 0; k < 40000; k++) {
        guint32 seed = g_rand_int(rnd);
        SavedLayout* lc = random_layout(rnd, FALSE, seed);
        SavedLayout* lr = random_layout(rnd, TRUE, seed);
        gchar* ctx = g_strdup_printf("seed %u", seed);
        same("summary", ctx, c_saved_layout_summary(lc), saved_layout_summary(lr));
        same("customized", ctx, g_strdup_printf("%d", c_layout_store_is_customized(lc)), g_strdup_printf("%d", layout_store_is_customized(lr)));
        gint w = g_rand_int_range(rnd, 0, 10) == 0 ? (gint)g_rand_int(rnd) : g_rand_int_range(rnd, -10, 4000);
        gint h = g_rand_int_range(rnd, 0, 10) == 0 ? (gint)g_rand_int(rnd) : g_rand_int_range(rnd, -10, 3000);
        gint ewc = 0, ehc = 0, ewr = 0, ehr = 0;
        c_layout_store_editor_area(lc, w, h, &ewc, &ehc);
        layout_store_editor_area(lr, w, h, &ewr, &ehr);
        same("area", ctx, g_strdup_printf("%d %d", ewc, ehc), g_strdup_printf("%d %d", ewr, ehr));
        AutoRules rules = { g_rand_int_range(rnd, -1, 2), g_rand_int_range(rnd, -1, 2), g_rand_int_range(rnd, -1, 2),
                            g_rand_boolean(rnd) ? 0.0 : random_frac(rnd), g_rand_int_range(rnd, -1, 2) };
        const AutoRules* rp = g_rand_int_range(rnd, 0, 5) == 0 ? NULL : &rules;
        guint files = g_rand_int_range(rnd, 0, 6);
        same("auto", ctx, one(c_layout_store_auto(lc, files, rp, w, h), FALSE), one(layout_store_auto(lr, files, rp, w, h), TRUE));
        same("copy", ctx, one(c_saved_layout_copy(lc), FALSE), one(saved_layout_copy(lr), TRUE));
        /* Written to a key file, then read back */
        GKeyFile* kc = g_key_file_new();
        GKeyFile* kr = g_key_file_new();
        gboolean named = g_rand_boolean(rnd);
        c_saved_layout_write(kc, "G", lc, named);
        saved_layout_write(kr, "G", lr, named);
        gchar* tc = kf_text(kc);
        gchar* tr = kf_text(kr);
        kc = g_key_file_new();
        g_key_file_load_from_data(kc, tc, -1, G_KEY_FILE_NONE, NULL);
        same("read_back", tc, one(c_saved_layout_read(kc, "G", "N"), FALSE), one(saved_layout_read(kc, "G", "N"), TRUE));
        g_key_file_free(kc);
        same("write", ctx, tc, tr);
        g_free(ctx);
        c_saved_layout_free(lc);
        saved_layout_free(lr);
    }

    for (gint k = 0; k < 4000; k++) {
        gchar* text = random_ini(rnd);
        gchar* path = g_strdup_printf("%s/in%d.ini", root, k);
        g_file_set_contents(path, text, -1, NULL);
        const gchar* p = g_rand_int_range(rnd, 0, 30) == 0 ? NULL : g_rand_int_range(rnd, 0, 30) == 0 ? "/nonexistent/x.ini" : path;
        GKeyFile* kf = g_key_file_new();
        if (g_key_file_load_from_data(kf, text, -1, G_KEY_FILE_NONE, NULL)) {
            static const gchar* const GROUPS[] = { "Default", "Layout 1", "Layout 2", "Missing" };
            const gchar* g = PICK(rnd, GROUPS);
            same("read", text, one(c_saved_layout_read(kf, g, "Read"), FALSE), one(saved_layout_read(kf, g, "Read"), TRUE));
        }
        g_key_file_free(kf);
        GPtrArray* ac = c_layout_store_load(p);
        GPtrArray* ar = layout_store_load(p);
        same("load", text, array_dump(ac), array_dump(ar));
        same("load_default", text, one(c_layout_store_load_default(p), FALSE), one(layout_store_load_default(p), TRUE));
        /* Presets beside them (or alone) */
        gboolean no_saved = g_rand_int_range(rnd, 0, 5) == 0;
        GPtrArray* pc = c_layout_store_presets(no_saved ? NULL : ac);
        GPtrArray* pr = layout_store_presets(no_saved ? NULL : ar);
        same("presets", text, array_dump(pc), array_dump(pr));
        g_ptr_array_free(pc, TRUE);
        g_ptr_array_free(pr, TRUE);
        /* Edits on both arrays, then saved */
        for (gint e = 0; e < 6; e++) {
            static const gchar* const NAMES[] = { "Mine", "Code", "Focus", "", "Été", "New", NULL };
            const gchar* name = PICK(rnd, NAMES);
            switch (g_rand_int_range(rnd, 0, 3)) {
            case 0: {
                guint32 seed = g_rand_int(rnd);
                SavedLayout* lc = random_layout(rnd, FALSE, seed);
                SavedLayout* lr = random_layout(rnd, TRUE, seed);
                c_layout_store_put(ac, lc);
                layout_store_put(ar, lr);
                break;
            }
            case 1:
                same("remove", name ? name : "(null)", g_strdup_printf("%d", c_layout_store_remove(ac, name)),
                     g_strdup_printf("%d", layout_store_remove(ar, name)));
                break;
            default: {
                SavedLayout* fc = c_layout_store_find(ac, name);
                SavedLayout* fr = layout_store_find(ar, name);
                same("find", name ? name : "(null)", g_strdup_printf("%d", fc ? (gint)(g_ptr_array_find(ac, fc, NULL) ? 1 : 0) : -1),
                     g_strdup_printf("%d", fr ? (gint)(g_ptr_array_find(ar, fr, NULL) ? 1 : 0) : -1));
            }
            }
        }
        same("edited", text, array_dump(ac), array_dump(ar));
        guint32 seed = g_rand_int(rnd);
        SavedLayout* dc = g_rand_int_range(rnd, 0, 4) == 0 ? NULL : random_layout(rnd, FALSE, seed);
        SavedLayout* dr = dc ? random_layout(rnd, TRUE, seed) : NULL;
        gchar* sc = g_strdup_printf("%s/save/c%d/layouts.ini", root, k);
        gchar* sr = g_strdup_printf("%s/save/r%d/layouts.ini", root, k);
        GError *ec = NULL, *er = NULL;
        gboolean okc = c_layout_store_save(sc, ac, dc, &ec);
        gboolean okr = layout_store_save(sr, ar, dr, &er);
        gchar *fc = NULL, *fr = NULL;
        g_file_get_contents(sc, &fc, NULL, NULL);
        g_file_get_contents(sr, &fr, NULL, NULL);
        same("save", text, g_strdup_printf("%d %s", okc, fc ? fc : "-"), g_strdup_printf("%d %s", okr, fr ? fr : "-"));
        g_free(fc);
        g_free(fr);
        g_clear_error(&ec);
        g_clear_error(&er);
        if (dc) c_saved_layout_free(dc);
        if (dr) saved_layout_free(dr);
        g_ptr_array_free(ac, TRUE);
        g_ptr_array_free(ar, TRUE);
        g_free(sc);
        g_free(sr);
        g_free(path);
        g_free(text);
    }
    same("default_path", "-", c_layout_store_default_path(), layout_store_default_path());
    same("builtin", "-", one(c_layout_store_builtin_default(), FALSE), one(layout_store_builtin_default(), TRUE));
    same("new_null", "-", one(c_saved_layout_new(NULL), FALSE), one(saved_layout_new(NULL), TRUE));
    printf("%ld trees parsed, %ld layouts, %ld comparisons, %d differences\n", parsed_trees, layouts_seen, compared, failures);
    return failures != 0;
}

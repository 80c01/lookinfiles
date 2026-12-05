/* Differential test of explorer_row (tools/rust_difftest.sh src/explorer/explorer_row.c):
 * the old C (c_explorer_row_*, its type named "CExplorerRow") and the Rust
 * (explorer_row_*), driven with the same random operations in each round:
 * rows appended, inserted (containers or leaves, positions past the end),
 * made then inserted by level (with a row of another parent among them),
 * removed by position, all children, by themselves; held by the test as a
 * view would, or dropped (finalized, their children detached); lookups
 * (children, parents, index after moves, depth, descendants, types, find by
 * path and by a function); setters with the same value, another, NULL, and
 * their "changed" signals; wrong arguments (NULL, a plain GObject) and the
 * critical warnings they give. After each operation the results, and at the
 * end of the round every row still alive (all its fields, its parent, its
 * children), are compared.
 *
 * usage: EXTRA_CFLAGS="-Dexplorer_row_get_type=c_explorer_row_get_type -Dg_intern_static_string=diff_c_intern"
 *        tools/rust_difftest.sh src/explorer/explorer_row.c <old> tools/rust_diff/diff_explorer_row.c <rounds> <seed> */
#include "explorer/explorer_row.h"

#include <string.h>

GType c_explorer_row_get_type(void);
ExplorerRow* c_explorer_row_new_root(void);
ExplorerRow* c_explorer_row_append(ExplorerRow*, const gchar*, const gchar*, const gchar*, const gchar*);
ExplorerRow* c_explorer_row_append_container(ExplorerRow*, const gchar*, const gchar*, const gchar*, const gchar*);
ExplorerRow* c_explorer_row_insert(ExplorerRow*, guint, gboolean, const gchar*, const gchar*, const gchar*,
                                   const gchar*);
ExplorerRow* c_explorer_row_new_child(ExplorerRow*, gboolean, const gchar*, const gchar*, const gchar*,
                                      const gchar*);
void c_explorer_row_insert_rows(ExplorerRow*, guint, GPtrArray*);
void c_explorer_row_remove_at(ExplorerRow*, guint);
void c_explorer_row_remove_children(ExplorerRow*);
void c_explorer_row_remove(ExplorerRow*);
guint c_explorer_row_n_children(ExplorerRow*);
ExplorerRow* c_explorer_row_child(ExplorerRow*, guint);
ExplorerRow* c_explorer_row_get_parent(ExplorerRow*);
gint c_explorer_row_index(ExplorerRow*);
guint c_explorer_row_depth(ExplorerRow*);
gboolean c_explorer_row_is_descendant(ExplorerRow*, ExplorerRow*);
gboolean c_explorer_row_is(ExplorerRow*, const gchar*);
void c_explorer_row_set_label(ExplorerRow*, const gchar*);
void c_explorer_row_set_badge(ExplorerRow*, const gchar*);
void c_explorer_row_set_icon_name(ExplorerRow*, const gchar*);
void c_explorer_row_set_glyph(ExplorerRow*, const gchar*);
void c_explorer_row_set_loaded(ExplorerRow*, gboolean);
void c_explorer_row_set_bm_id(ExplorerRow*, guint);
ExplorerRow* c_explorer_row_find(ExplorerRow*, ExplorerRowMatch, gpointer);
ExplorerRow* c_explorer_row_find_by_path(ExplorerRow*, const gchar*);

/* The type names of the old C: "C" + name */
const gchar* diff_c_intern(const gchar* name);
const gchar* diff_c_intern(const gchar* name) {
    gchar* c = g_strconcat("C", name, NULL);
    const gchar* interned = g_intern_string(c);
    g_free(c);
    return interned;
}

typedef struct {
    GType (*get_type)(void);
    ExplorerRow* (*new_root)(void);
    ExplorerRow* (*append)(ExplorerRow*, const gchar*, const gchar*, const gchar*, const gchar*);
    ExplorerRow* (*append_container)(ExplorerRow*, const gchar*, const gchar*, const gchar*, const gchar*);
    ExplorerRow* (*insert)(ExplorerRow*, guint, gboolean, const gchar*, const gchar*, const gchar*, const gchar*);
    ExplorerRow* (*new_child)(ExplorerRow*, gboolean, const gchar*, const gchar*, const gchar*, const gchar*);
    void (*insert_rows)(ExplorerRow*, guint, GPtrArray*);
    void (*remove_at)(ExplorerRow*, guint);
    void (*remove_children)(ExplorerRow*);
    void (*remove)(ExplorerRow*);
    guint (*n_children)(ExplorerRow*);
    ExplorerRow* (*child)(ExplorerRow*, guint);
    ExplorerRow* (*get_parent)(ExplorerRow*);
    gint (*index)(ExplorerRow*);
    guint (*depth)(ExplorerRow*);
    gboolean (*is_descendant)(ExplorerRow*, ExplorerRow*);
    gboolean (*is)(ExplorerRow*, const gchar*);
    void (*set_str[4])(ExplorerRow*, const gchar*);
    void (*set_loaded)(ExplorerRow*, gboolean);
    void (*set_bm_id)(ExplorerRow*, guint);
    ExplorerRow* (*find)(ExplorerRow*, ExplorerRowMatch, gpointer);
    ExplorerRow* (*find_by_path)(ExplorerRow*, const gchar*);
} Api;

static const Api apis[2] = {
    { c_explorer_row_get_type, c_explorer_row_new_root, c_explorer_row_append, c_explorer_row_append_container,
      c_explorer_row_insert, c_explorer_row_new_child, c_explorer_row_insert_rows, c_explorer_row_remove_at,
      c_explorer_row_remove_children, c_explorer_row_remove, c_explorer_row_n_children, c_explorer_row_child,
      c_explorer_row_get_parent, c_explorer_row_index, c_explorer_row_depth, c_explorer_row_is_descendant,
      c_explorer_row_is,
      { c_explorer_row_set_label, c_explorer_row_set_badge, c_explorer_row_set_icon_name, c_explorer_row_set_glyph },
      c_explorer_row_set_loaded, c_explorer_row_set_bm_id, c_explorer_row_find, c_explorer_row_find_by_path },
    { explorer_row_get_type, explorer_row_new_root, explorer_row_append, explorer_row_append_container,
      explorer_row_insert, explorer_row_new_child, explorer_row_insert_rows, explorer_row_remove_at,
      explorer_row_remove_children, explorer_row_remove, explorer_row_n_children, explorer_row_child,
      explorer_row_get_parent, explorer_row_index, explorer_row_depth, explorer_row_is_descendant, explorer_row_is,
      { explorer_row_set_label, explorer_row_set_badge, explorer_row_set_icon_name, explorer_row_set_glyph },
      explorer_row_set_loaded, explorer_row_set_bm_id, explorer_row_find, explorer_row_find_by_path },
};

/* ------------------------------------------------------------------------- */
/* One side's rows                                                           */
/* ------------------------------------------------------------------------- */

#define MAX_ROWS 400

typedef struct {
    const Api* api;
    GString* out;
    ExplorerRow* root;
    ExplorerRow* rows[MAX_ROWS]; /* weak pointers: NULL once finalized */
    gboolean held[MAX_ROWS];     /* the test holds a reference (a view) */
    guint n;
    guint changed[MAX_ROWS];
} Side;

static Side* current;

static guint row_id(Side* s, ExplorerRow* r) {
    if (r == NULL) return 0;
    if (r == s->root) return 1;
    return GPOINTER_TO_UINT(g_object_get_data(G_OBJECT(r), "diff-id"));
}

static void log_row(Side* s, const gchar* what, ExplorerRow* r) {
    g_string_append_printf(s->out, " %s=%u", what, row_id(s, r));
}

static void on_changed(ExplorerRow* row, gpointer data) {
    (void)row;
    current->changed[GPOINTER_TO_UINT(data)]++;
}

/* A new row: its id, a weak pointer, its "changed" counted */
static void track(Side* s, ExplorerRow* r) {
    if (r == NULL || s->n >= MAX_ROWS) return;
    guint id = s->n++;
    g_object_set_data(G_OBJECT(r), "diff-id", GUINT_TO_POINTER(id));
    s->rows[id] = r;
    g_object_add_weak_pointer(G_OBJECT(r), (gpointer*)&s->rows[id]);
    g_signal_connect(r, "changed", G_CALLBACK(on_changed), GUINT_TO_POINTER(id));
}

/* Messages of g_return_if_fail() and the like */
static void on_log(const gchar* domain, GLogLevelFlags level, const gchar* message, gpointer data) {
    (void)data;
    if (current == NULL) return;
    gchar* m = g_strdup(g_str_has_prefix(message, "c_") ? message + 2 : message); /* the old C's renamed functions */
    gchar* e = g_strescape(m, NULL);
    g_string_append_printf(current->out, " LOG[%s|%d|%s]", domain != NULL ? domain : "-", level & G_LOG_LEVEL_MASK,
                           e);
    g_free(e);
    g_free(m);
}

static void dump(Side* s) {
    g_string_append(s->out, " | rows:");
    for (guint i = 2; i < s->n; i++) {
        ExplorerRow* r = s->rows[i];
        if (r == NULL) {
            g_string_append_printf(s->out, " [%u gone]", i);
            continue;
        }
        g_string_append_printf(s->out, " [%u %s|%s|%s|%s|%s|%s|%s l%d b%u root%d h%u p%u c%u", i, r->type, r->name,
                               r->label, r->icon_name, r->glyph, r->path, r->badge, r->loaded, r->bm_id, r->is_root,
                               r->index_hint, row_id(s, r->parent), s->changed[i]);
        if (r->children == NULL) {
            g_string_append(s->out, " leaf]");
        } else {
            guint n = g_list_model_get_n_items(G_LIST_MODEL(r->children));
            g_string_append(s->out, " {");
            for (guint k = 0; k < n; k++) {
                ExplorerRow* c = g_list_model_get_item(G_LIST_MODEL(r->children), k);
                g_string_append_printf(s->out, "%s%u", k > 0 ? "," : "", row_id(s, c));
                g_object_unref(c);
            }
            g_string_append(s->out, "}]");
        }
    }
    guint n = g_list_model_get_n_items(G_LIST_MODEL(s->root->children));
    g_string_append(s->out, " top{");
    for (guint k = 0; k < n; k++) {
        ExplorerRow* c = g_list_model_get_item(G_LIST_MODEL(s->root->children), k);
        g_string_append_printf(s->out, "%s%u", k > 0 ? "," : "", row_id(s, c));
        g_object_unref(c);
    }
    g_string_append_printf(s->out, "} root:%s|%d|%u", s->root->type, s->root->is_root, s->root->loaded);
}

/* ------------------------------------------------------------------------- */
/* Choices                                                                   */
/* ------------------------------------------------------------------------- */

#define MAX_STEPS 40

typedef struct {
    guint op;
    guint a, b;        /* row choices (a row index modulo the rows, or a special) */
    guint pos;
    gboolean flag;
    guint s[4];        /* string choices */
    guint k;           /* a count */
    guint bad;         /* 0 fine, 1 NULL row, 2 a plain GObject */
} Step;

typedef struct {
    guint nsteps;
    Step steps[MAX_STEPS];
} Choice;

static const gchar* const TYPES[] = { NULL, "", "dir", "file", "bookmark", "-", "note" };
static const gchar* const STRS[] = { NULL, "", "a", "b", "📁 src", "/w/a", "/w/b", "<b>M</b>", "a" };
static const guint POSITIONS[] = { 0, 1, 2, 3, 5, G_MAXUINT };

static void pick(GRand* r, Choice* c) {
    memset(c, 0, sizeof *c);
    c->nsteps = (guint)g_rand_int_range(r, 1, MAX_STEPS + 1);
    for (guint i = 0; i < c->nsteps; i++) {
        Step* s = &c->steps[i];
        s->op = (guint)g_rand_int_range(r, 0, 20);
        s->a = g_rand_int(r);
        s->b = g_rand_int(r);
        s->pos = POSITIONS[g_rand_int_range(r, 0, G_N_ELEMENTS(POSITIONS))];
        s->flag = g_rand_boolean(r);
        for (int k = 0; k < 4; k++) s->s[k] = (guint)g_rand_int_range(r, 0, 9);
        s->k = (guint)g_rand_int_range(r, 0, 4);
        guint x = (guint)g_rand_int_range(r, 0, 100);
        s->bad = x < 94 ? 0 : x < 97 ? 1 : 2;
    }
}

/* A row of the side: the root (1 in 8), else one alive (NULL if none) */
static ExplorerRow* pick_row(Side* s, guint choice) {
    if (choice % 8 == 0 || s->n <= 2) return s->root;
    guint alive[MAX_ROWS];
    guint n = 0;
    for (guint i = 2; i < s->n; i++)
        if (s->rows[i] != NULL) alive[n++] = i;
    if (n == 0) return s->root;
    return s->rows[alive[(choice / 8) % n]];
}

static ExplorerRow* bad_row(guint bad, GObject* plain, ExplorerRow* r) {
    if (bad == 1) return NULL;
    if (bad == 2) return (ExplorerRow*)plain;
    return r;
}

static gboolean match_type(ExplorerRow* row, gpointer data) {
    return g_strcmp0(row->type, data) == 0;
}

static gboolean match_badge(ExplorerRow* row, gpointer data) {
    (void)data;
    return row->badge[0] != '\0';
}

/* ------------------------------------------------------------------------- */
/* A round on one side                                                       */
/* ------------------------------------------------------------------------- */

static void run_side(int side, const Choice* c, GString* res) {
    Side* s = g_new0(Side, 1);
    s->api = &apis[side];
    s->out = res;
    current = s;
    const Api* api = s->api;
    GObject* plain = g_object_new(G_TYPE_OBJECT, NULL);
    s->root = api->new_root();
    s->n = 2;
    for (guint i = 0; i < c->nsteps; i++) {
        const Step* st = &c->steps[i];
        ExplorerRow* a = bad_row(st->bad, plain, pick_row(s, st->a));
        ExplorerRow* b = pick_row(s, st->b);
        const gchar* ty = TYPES[st->s[0] % G_N_ELEMENTS(TYPES)];
        g_string_append_printf(res, " #%u:%u", i, st->op);
        switch (st->op) {
        case 0:
        case 1: {
            ExplorerRow* r = api->append(a, ty, STRS[st->s[1]], STRS[st->s[2]], STRS[st->s[3]]);
            track(s, r);
            log_row(s, "new", r);
            break;
        }
        case 2:
        case 3: {
            ExplorerRow* r = api->append_container(a, ty, STRS[st->s[1]], STRS[st->s[2]], STRS[st->s[3]]);
            track(s, r);
            log_row(s, "new", r);
            break;
        }
        case 4: {
            ExplorerRow* r = api->insert(a, st->pos, st->flag, ty, STRS[st->s[1]], STRS[st->s[2]], STRS[st->s[3]]);
            track(s, r);
            log_row(s, "new", r);
            break;
        }
        case 5: { /* a level made then inserted at once */
            GPtrArray* rows = st->k == 0 && st->flag ? NULL : g_ptr_array_new_with_free_func(g_object_unref);
            for (guint k = 0; rows != NULL && k < st->k; k++) {
                ExplorerRow* r = api->new_child(a, (k + st->s[1]) % 2, ty, STRS[(st->s[1] + k) % 9],
                                                STRS[st->s[2]], STRS[(st->s[3] + k) % 9]);
                if (r == NULL) continue;
                track(s, r);
                g_ptr_array_add(rows, r);
            }
            if (rows != NULL && st->bad == 0 && st->s[0] == 6 && a != b && b->children != NULL) {
                ExplorerRow* other = api->new_child(b, FALSE, "file", "x", "x", "/x"); /* not a's */
                track(s, other);
                g_ptr_array_add(rows, other);
            }
            api->insert_rows(a, st->pos, rows);
            if (rows != NULL) {
                g_string_append_printf(res, " level=%u", rows->len);
                g_ptr_array_unref(rows);
            }
            break;
        }
        case 6:
            api->remove_at(a, st->pos == G_MAXUINT ? 7 : st->pos);
            break;
        case 7:
            api->remove_children(a);
            break;
        case 8:
            api->remove(a);
            break;
        case 9:
            g_string_append_printf(res, " n=%u", api->n_children(a));
            log_row(s, "child", api->child(a, st->pos == G_MAXUINT ? 4 : st->pos));
            break;
        case 10:
            log_row(s, "parent", api->get_parent(a));
            g_string_append_printf(res, " index=%d depth=%u", api->index(a), api->depth(a));
            break;
        case 11: /* no type check there: never a plain GObject */
            if (st->bad == 2) a = pick_row(s, st->a);
            g_string_append_printf(res, " desc=%d,%d,%d is=%d,%d", api->is_descendant(a, b),
                                   api->is_descendant(b, a), api->is_descendant(NULL, a), api->is(a, ty),
                                   api->is(st->flag ? NULL : a, "dir"));
            break;
        case 12:
        case 13:
            api->set_str[st->s[0] % 4](a, STRS[st->s[1]]);
            break;
        case 14:
            api->set_loaded(a, st->flag);
            api->set_bm_id(a, st->s[1] * 7);
            break;
        case 15:
            log_row(s, "found", api->find_by_path(a, STRS[st->s[3]]));
            log_row(s, "found_type", api->find(a, match_type, (gpointer)(ty != NULL ? ty : "-")));
            log_row(s, "found_badge", api->find(a, match_badge, NULL));
            break;
        case 16: { /* hold a row as a view does, or let it go */
            ExplorerRow* r = pick_row(s, st->a);
            guint id = row_id(s, r);
            if (id >= 2) {
                if (!s->held[id]) {
                    g_object_ref(r);
                    s->held[id] = TRUE;
                } else {
                    s->held[id] = FALSE;
                    g_object_unref(r);
                }
            }
            break;
        }
        case 17: /* a move: removed while held, then the index of a sibling */
            if (b != s->root && b->parent != NULL) {
                ExplorerRow* parent = b->parent;
                g_object_ref(b);
                api->remove(b);
                g_string_append_printf(res, " moved_index=%d", api->index(b));
                ExplorerRow* r = api->insert(parent, st->pos, st->flag, ty, "m", "m", "/m");
                track(s, r);
                log_row(s, "new", r);
                if (api->n_children(parent) > 0) {
                    ExplorerRow* sib = api->child(parent, 0);
                    sib->index_hint = st->s[1]; /* a stale hint */
                    g_string_append_printf(res, " sib_index=%d", api->index(sib));
                }
                g_object_unref(b);
            }
            break;
        default:
            g_string_append_printf(res, " depth=%u", api->depth(b));
            log_row(s, "parent", api->get_parent(b));
            break;
        }
    }
    dump(s);
    for (guint i = 2; i < s->n; i++) {
        if (s->held[i] && s->rows[i] != NULL) g_object_unref(s->rows[i]);
    }
    g_object_unref(s->root);
    /* every row gone with the root (none held any more) */
    guint alive = 0;
    for (guint i = 2; i < s->n; i++) {
        if (s->rows[i] != NULL) {
            alive++;
            g_object_remove_weak_pointer(G_OBJECT(s->rows[i]), (gpointer*)&s->rows[i]);
        }
    }
    g_string_append_printf(res, " alive_after=%u", alive);
    g_object_unref(plain);
    current = NULL;
    g_free(s);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    g_log_set_default_handler(on_log, NULL);
    g_log_set_always_fatal(G_LOG_FATAL_MASK);
    guint rounds = (guint)atoi(argv[1]);
    GRand* r = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    guint64 differences = 0;
    for (guint round = 0; round < rounds; round++) {
        Choice c;
        pick(r, &c);
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            run_side(side, &c, res[side]);
        }
        if (verbose) g_print("%u:%s\n", round, res[0]->str);
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, res[0]->str, res[1]->str);
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
    }
    g_print("%u rounds, %u comparisons, %" G_GUINT64_FORMAT " differences\n", rounds, rounds, differences);
    g_rand_free(r);
    return differences == 0 ? 0 : 1;
}

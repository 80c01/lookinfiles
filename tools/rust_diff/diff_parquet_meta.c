/* Differential test of parquet_meta (tools/rust_difftest.sh src/formats/parquet_meta.c):
 * the old C (c_*) and the Rust parse the same random Thrift compact data.
 *
 * Footers: FileMetaData with version, num_rows, created_by (8-bit, NULs),
 * a schema written from a random tree (groups with LIST, MAP and their
 * converted types, legacy two-level lists, repetitions, primitive types,
 * every logical type with its parameters, converted types, num_children
 * off by one, missing or negative), row groups with column chunks (file
 * paths, metadata or not, encodings in and out of range, codecs, sizes,
 * offsets, too many or too few chunks), key-value metadata, fields twice,
 * unknown fields of every type (bool, byte, i16, double, binary, list,
 * set, map, nested structs past the depth limit), long-form field ids,
 * wrong types; then bytes changed, cut, or junk. Page headers: DATA_PAGE,
 * DATA_PAGE_V2, DICTIONARY_PAGE headers, negative sizes, unknown fields.
 * The footers of the Parquet fixtures (given after the seed), whole and
 * changed. Compared: the whole ParquetMeta (or the error), every leaf's
 * parquet_leaf_type(), parquet_page_header_parse() with its header and
 * length, parquet_codec_name() and parquet_encoding_name().
 *
 * usage: run <rounds> <seed> [files.parquet...] */
#include "formats/parquet_meta.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

ParquetMeta* c_parquet_meta_parse(const guchar* data, gsize len, GError** error);
void c_parquet_meta_free(ParquetMeta* meta);
gsize c_parquet_page_header_parse(const guchar* data, gsize len, ParquetPageHeader* header);
const gchar* c_parquet_codec_name(gint codec);
const gchar* c_parquet_encoding_name(gint encoding);
gchar* c_parquet_leaf_type(const ParquetMeta* meta, const ParquetLeaf* leaf);

static GRand* rnd;
static gint failures;
static glong checks;
static GPtrArray* footers;
static glong parsed_ok, leaves_seen, pages_ok;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

static gboolean chance(gint n) {
    return pick(n) == 0;
}

static void same(const gchar* what, gint round, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 10) {
        fprintf(stderr, "DIFF %s (round %d)\n--- C:\n%.3000s\n--- Rust:\n%.3000s\n", what, round, c ? c : "(NULL)",
                r ? r : "(NULL)");
    }
    g_free(c);
    g_free(r);
}

/* ---- Thrift compact writer ---- */

enum { T_TRUE = 1, T_FALSE = 2, T_BYTE = 3, T_I16 = 4, T_I32 = 5, T_I64 = 6, T_DOUBLE = 7, T_BINARY = 8,
       T_LIST = 9, T_SET = 10, T_MAP = 11, T_STRUCT = 12 };

typedef struct {
    GByteArray* b;
    gint last[64];  /* last field id per struct level */
    gint level;
} W;

static void put(W* w, guint8 c) {
    g_byte_array_append(w->b, &c, 1);
}

static void varint(W* w, guint64 v) {
    while (v >= 0x80) {
        put(w, (guint8)(v | 0x80));
        v >>= 7;
    }
    put(w, (guint8)v);
}

static void zz(W* w, gint64 v) {
    varint(w, ((guint64)v << 1) ^ (guint64)(v >> 63));
}

static void field(W* w, gint id, gint type) {
    gint delta = id - w->last[w->level];
    if (delta >= 1 && delta <= 15 && !chance(8)) {
        put(w, (guint8)(delta << 4 | type));
    } else {
        put(w, (guint8)type);
        zz(w, (gint16)id);
    }
    w->last[w->level] = id;
}

static void begin(W* w) {
    if (w->level < 63) w->level++;
    w->last[w->level] = 0;
}

static void end(W* w) {
    put(w, 0);
    if (w->level > 0) w->level--;
}

static void list_header(W* w, guint64 n, gint elem) {
    if (n < 15 && !chance(6)) {
        put(w, (guint8)(n << 4 | elem));
    } else {
        put(w, (guint8)(0xF0 | elem));
        varint(w, n);
    }
}

static gint64 rnd_int(void) {
    switch (pick(6)) {
    case 0: return pick(20) - 3;
    case 1: return pick(1000);
    case 2: return (gint64)g_rand_int(rnd) - G_MAXINT32;
    case 3: return ((gint64)g_rand_int(rnd) << 32) | g_rand_int(rnd);
    case 4: return -1;
    default: return pick(100000);
    }
}

static void binary(W* w, const gchar* s, gsize n) {
    varint(w, n);
    g_byte_array_append(w->b, (const guint8*)s, (guint)n);
}

static const gchar* const STRINGS[] = { "id", "name", "tags", "list", "element", "key", "value", "item", "", "\xe9t\xe9",
                                        "a\0b", "caf\xc3\xa9", "key_value", "array", "x.y", "parquet-cpp-arrow 15.0.0" };

static void rnd_string(W* w) {
    const gchar* s = STRINGS[pick(G_N_ELEMENTS(STRINGS))];
    binary(w, s, s[0] == 'a' && s[1] == '\0' ? 3 : strlen(s));
}

static void junk_value(W* w, gint type, gint depth);

static void junk_struct(W* w, gint depth) {
    begin(w);
    gint n = pick(4);
    gint id = 0;
    for (gint i = 0; i < n; i++) {
        gint type = 1 + pick(12);
        id += 1 + pick(20);
        field(w, id, type);
        junk_value(w, type, depth + 1);
    }
    end(w);
}

static void junk_value(W* w, gint type, gint depth) {
    switch (type) {
    case T_TRUE: case T_FALSE: break;
    case T_BYTE: put(w, (guint8)pick(256)); break;
    case T_I16: case T_I32: case T_I64: zz(w, rnd_int()); break;
    case T_DOUBLE: for (gint i = 0; i < 8; i++) put(w, (guint8)pick(256)); break;
    case T_BINARY: rnd_string(w); break;
    case T_LIST: case T_SET: {
        gint elem = 1 + pick(12);
        gint n = pick(4);
        list_header(w, n, elem);
        for (gint i = 0; i < n; i++) {
            if (elem == T_TRUE || elem == T_FALSE) put(w, (guint8)pick(2));
            else junk_value(w, elem, depth + 1);
        }
        break;
    }
    case T_MAP: {
        gint n = pick(3);
        varint(w, n);
        if (n == 0) break;
        gint k = 1 + pick(12), v = 1 + pick(12);
        put(w, (guint8)(k << 4 | v));
        for (gint i = 0; i < n; i++) {
            junk_value(w, k, depth + 1);
            junk_value(w, v, depth + 1);
        }
        break;
    }
    case T_STRUCT:
        if (depth > 40 || (depth > 3 && !chance(3))) {
            begin(w);
            end(w);
        } else {
            junk_struct(w, depth);
        }
        break;
    default: break;
    }
}

/* A stray field in a known struct, sometimes */
static void maybe_junk(W* w, gint* id) {
    if (!chance(6)) return;
    gint type = 1 + pick(12);
    *id += 1 + pick(5);
    field(w, *id, type);
    junk_value(w, type, chance(20) ? 30 : 0);
}

static void deep_struct(W* w, gint levels) {
    begin(w);
    if (levels > 0) {
        field(w, 1, T_STRUCT);
        deep_struct(w, levels - 1);
    }
    end(w);
}

/* ---- Schema ---- */

typedef struct Node {
    gint type, repetition, logical, converted, children;
    struct Node* kids[5];
} Node;

static Node* rnd_tree(gint depth, gint parent_logical) {
    Node* n = g_new0(Node, 1);
    n->repetition = pick(3);
    n->logical = -1;
    n->converted = -1;
    gboolean group = depth < 6 && (depth == 0 || chance(3) || parent_logical == 3 || parent_logical == 2);
    if (group) {
        n->type = -1;
        n->children = depth == 0 ? 1 + pick(5) : pick(4);
        if (chance(3)) n->logical = (gint[]){ 2, 3, 3 }[pick(3)];
        else if (chance(4)) n->converted = (gint[]){ 1, 3, 2 }[pick(3)];
        if (parent_logical == 3 || parent_logical == 2) {
            n->repetition = chance(5) ? pick(3) : 2;
            n->children = parent_logical == 2 ? 2 : (chance(2) ? 1 : 2);
        }
        for (gint i = 0; i < n->children && i < 5; i++) {
            n->kids[i] = rnd_tree(depth + 1, n->logical >= 0 ? n->logical : (n->converted == 3 ? 3 : n->converted == 1 ? 2 : 0));
        }
    } else {
        n->type = chance(15) ? pick(10) - 1 : pick(8);
        if (chance(2)) n->logical = pick(20);
        if (chance(3)) n->converted = pick(23) - 1;
    }
    return n;
}

static void write_logical(W* w, gint logical) {
    begin(w);
    if (chance(10)) {
        field(w, 30, T_I32);
        zz(w, 1);
    }
    field(w, logical, T_STRUCT);
    begin(w);
    gint id = 0;
    if (logical == 5) {
        if (chance(4)) { field(w, 1, T_I32); zz(w, pick(10)); id = 1; }
        field(w, 2, T_I32); zz(w, pick(40)); id = 2;
        if (chance(3)) { field(w, 1, T_I32); zz(w, pick(10) - 2); id = 1; }
    } else if (logical == 7 || logical == 8) {
        field(w, 1, chance(2) ? T_TRUE : T_FALSE);
        field(w, 2, T_STRUCT);
        begin(w);
        gint unit = pick(5);
        if (unit > 0) {
            field(w, unit, chance(8) ? T_I32 : T_STRUCT);
            if (w->b->data[w->b->len - 1] % 16 == T_I32) zz(w, 1); else { begin(w); end(w); }
        }
        end(w);
        id = 2;
    } else if (logical == 10) {
        field(w, 1, chance(8) ? T_I32 : T_BYTE);
        put(w, (guint8)(gint8)(gint[]){ 8, 16, 32, 64, -8, 0, 7 }[pick(7)]);
        field(w, 2, chance(2) ? T_TRUE : T_FALSE);
        id = 2;
    }
    maybe_junk(w, &id);
    end(w);
    if (chance(6)) {
        field(w, logical + 1, T_STRUCT);
        begin(w);
        end(w);
    }
    end(w);
}

static void write_node(W* w, Node* n, gboolean root) {
    begin(w);
    gint id = 0;
    if (n->type >= 0 && !(root && chance(2))) { field(w, 1, T_I32); zz(w, n->type); id = 1; }
    if (n->type == 7 || chance(10)) { field(w, 2, T_I32); zz(w, pick(20)); id = 2; }
    if (!root || chance(5)) { field(w, 3, T_I32); zz(w, n->repetition); id = 3; }
    if (!chance(20)) {
        field(w, 4, chance(30) ? T_I32 : T_BINARY);
        if (w->b->data[w->b->len - 1] % 16 == T_I32) zz(w, 1); else rnd_string(w);
        id = 4;
    }
    if (n->type < 0 || chance(15)) {
        gint c = n->children;
        if (chance(15)) c += pick(3) - 1;
        if (chance(40)) c = -1;
        field(w, 5, T_I32);
        zz(w, c);
        id = 5;
    }
    if (n->converted >= 0) { field(w, 6, T_I32); zz(w, n->converted); id = 6; }
    if (chance(6)) { field(w, 7, T_I32); zz(w, pick(5)); id = 7; }
    if (chance(6)) { field(w, 8, T_I32); zz(w, pick(30)); id = 8; }
    maybe_junk(w, &id);
    if (n->logical >= 0) { field(w, 10, T_STRUCT); write_logical(w, n->logical); id = 10; }
    if (chance(20)) { field(w, 4, T_BINARY); rnd_string(w); }
    end(w);
}

static void flatten(Node* n, GPtrArray* out) {
    g_ptr_array_add(out, n);
    for (gint i = 0; i < n->children && i < 5; i++) flatten(n->kids[i], out);
}

static void tree_free(Node* n) {
    for (gint i = 0; i < n->children && i < 5; i++) tree_free(n->kids[i]);
    g_free(n);
}

/* ---- Row groups ---- */

static void write_chunk(W* w) {
    begin(w);
    gint id = 0;
    if (chance(8)) { field(w, 1, T_BINARY); rnd_string(w); id = 1; }
    if (chance(10)) { field(w, 2, T_I64); zz(w, rnd_int()); id = 2; }
    if (!chance(8)) {
        field(w, 3, T_STRUCT);
        begin(w);
        gint mid = 0;
        field(w, 1, T_I32); zz(w, pick(9) - 1); mid = 1;
        if (!chance(5)) {
            field(w, 2, T_LIST);
            gint elem = chance(10) ? T_I64 : T_I32;
            gint n = pick(5);
            list_header(w, n, elem);
            for (gint i = 0; i < n; i++) zz(w, pick(14) - 2);
            mid = 2;
        }
        if (chance(3)) { field(w, 3, T_LIST); list_header(w, 1, T_BINARY); rnd_string(w); mid = 3; }
        field(w, 4, chance(15) ? T_I64 : T_I32); zz(w, pick(10) - 1); mid = 4;
        for (gint f = 5; f <= 11; f++) {
            if (f == 8 || f == 10 || chance(5)) continue;
            field(w, f, chance(15) ? T_I32 : T_I64);
            zz(w, rnd_int());
            mid = f;
        }
        maybe_junk(w, &mid);
        end(w);
        id = 3;
    }
    maybe_junk(w, &id);
    end(w);
}

static void write_row_group(W* w, gint n_leaves) {
    begin(w);
    gint id = 0;
    if (!chance(10)) {
        field(w, 1, chance(30) ? T_SET : T_LIST);
        gint n = chance(4) ? pick(n_leaves + 3) : n_leaves;
        list_header(w, n, chance(30) ? T_I32 : T_STRUCT);
        for (gint i = 0; i < n; i++) write_chunk(w);
        id = 1;
    }
    if (!chance(5)) { field(w, 2, T_I64); zz(w, rnd_int()); id = 2; }
    if (!chance(5)) { field(w, 3, chance(15) ? T_I32 : T_I64); zz(w, rnd_int()); id = 3; }
    maybe_junk(w, &id);
    if (chance(15)) {
        field(w, 1, T_LIST);
        list_header(w, 1, T_STRUCT);
        write_chunk(w);
    }
    end(w);
}

static GByteArray* rnd_footer(void) {
    W w = { .b = g_byte_array_new() };
    Node* root = rnd_tree(0, 0);
    GPtrArray* nodes = g_ptr_array_new();
    flatten(root, nodes);
    gint n_leaves = 0;
    for (guint i = 1; i < nodes->len; i++) n_leaves += ((Node*)nodes->pdata[i])->type >= 0;
    gint id = 0;
    if (!chance(10)) { field(&w, 1, T_I32); zz(&w, pick(3)); id = 1; }
    if (!chance(15)) {
        field(&w, 2, chance(40) ? T_SET : T_LIST);
        gint n = (gint)nodes->len;
        if (chance(10)) n = pick(n + 1);
        if (chance(15)) n = 0;
        list_header(&w, n, chance(40) ? T_I32 : T_STRUCT);
        for (gint i = 0; i < n; i++) write_node(&w, nodes->pdata[i], i == 0);
        id = 2;
    }
    if (chance(10)) {
        field(&w, 2, T_LIST);
        list_header(&w, 1, T_STRUCT);
        write_node(&w, nodes->pdata[0], TRUE);
    }
    if (!chance(5)) { field(&w, 3, T_I64); zz(&w, rnd_int()); id = 3; }
    if (!chance(6)) {
        field(&w, 4, T_LIST);
        gint n = chance(6) ? 0 : pick(4);
        list_header(&w, n, chance(40) ? T_BINARY : T_STRUCT);
        for (gint i = 0; i < n; i++) write_row_group(&w, n_leaves);
        id = 4;
        if (chance(6)) {
            field(&w, 4, T_LIST);
            list_header(&w, 1, T_STRUCT);
            write_row_group(&w, n_leaves);
        }
    }
    if (chance(3)) {
        field(&w, 5, T_LIST);
        gint n = pick(4);
        list_header(&w, n, chance(40) ? T_I32 : T_STRUCT);
        for (gint i = 0; i < n; i++) {
            begin(&w);
            gint kid = 0;
            if (!chance(5)) { field(&w, 1, T_BINARY); rnd_string(&w); kid = 1; }
            if (chance(2)) { field(&w, 2, T_BINARY); rnd_string(&w); kid = 2; }
            if (chance(8)) { field(&w, 1, T_BINARY); rnd_string(&w); kid = 1; }
            maybe_junk(&w, &kid);
            end(&w);
        }
        id = 5;
        if (chance(6)) {
            field(&w, 5, T_LIST);
            list_header(&w, 0, T_STRUCT);
        }
    }
    if (chance(2)) { field(&w, 6, T_BINARY); rnd_string(&w); id = 6; }
    maybe_junk(&w, &id);
    if (chance(15)) {
        field(&w, id + 1, T_STRUCT);
        deep_struct(&w, 25 + pick(15));
    }
    put(&w, 0);
    g_ptr_array_free(nodes, TRUE);
    tree_free(root);
    return w.b;
}

static GByteArray* rnd_page(void) {
    W w = { .b = g_byte_array_new() };
    gint id = 0;
    gint type = pick(5) - (chance(10) ? 1 : 0);
    if (!chance(15)) { field(&w, 1, T_I32); zz(&w, type); id = 1; }
    if (!chance(10)) { field(&w, 2, T_I32); zz(&w, chance(10) ? -pick(5) : pick(5000)); id = 2; }
    if (!chance(10)) { field(&w, 3, T_I32); zz(&w, chance(10) ? -pick(5) : pick(5000)); id = 3; }
    if (chance(4)) { field(&w, 4, T_I32); zz(&w, rnd_int()); id = 4; }
    gint which = (gint[]){ 5, 7, 8, 6, 5, 8 }[pick(6)];
    field(&w, which, chance(15) ? T_I32 : T_STRUCT);
    if (w.b->data[w.b->len - 1] % 16 == T_I32) {
        zz(&w, 1);
    } else {
        begin(&w);
        gint did = 0;
        gint nf = which == 8 ? 8 : 5;
        for (gint f = chance(10) ? 0 : 1; f <= nf; f++) {
            if (chance(4)) continue;
            if (f == 7 && which == 8) {
                field(&w, 7, chance(2) ? T_TRUE : T_FALSE);
            } else {
                field(&w, f, chance(12) ? T_I64 : T_I32);
                zz(&w, chance(10) ? -1 - pick(3) : pick(300));
            }
            did = f;
        }
        maybe_junk(&w, &did);
        end(&w);
    }
    id = which;
    maybe_junk(&w, &id);
    put(&w, 0);
    if (chance(3)) for (gint i = pick(10); i > 0; i--) put(&w, (guint8)pick(256)); /* page data after it */
    return w.b;
}

static void damage(GByteArray* b) {
    if (b->len == 0) return;
    if (chance(3)) {
        for (gint k = 1 + pick(3); k > 0; k--) b->data[pick((gint)b->len)] = (guint8)pick(256);
    }
    if (chance(4)) g_byte_array_set_size(b, (guint)pick((gint)b->len + 1));
}

/* ---- dump ---- */

typedef gchar* (*LeafTypeFn)(const ParquetMeta*, const ParquetLeaf*);

static gchar* dump_meta(ParquetMeta* m, GError* e, LeafTypeFn leaf_type) {
    if (m == NULL) return g_strdup_printf("error %s %d [%s]", e ? g_quark_to_string(e->domain) : "-", e ? e->code : -1,
                                          e ? e->message : "-");
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "v%d rows %" G_GINT64_FORMAT " by [%s]\n", m->version, m->num_rows,
                           m->created_by ? m->created_by : "(NULL)");
    for (guint i = 0; i < m->n_nodes; i++) {
        ParquetNode* n = &m->nodes[i];
        g_string_append_printf(s, "node [%s] %d %d %d %d %d %d %d %d %d %d %d %d\n", n->name, n->type, n->type_length,
                               n->repetition, n->num_children, n->converted, n->scale, n->precision, n->logical,
                               n->unit, n->utc, n->int_bits, n->int_signed);
    }
    for (guint i = 0; i < m->n_leaves; i++) {
        ParquetLeaf* l = &m->leaves[i];
        gchar* t = leaf_type(m, l);
        g_string_append_printf(s, "leaf [%s] [%s] %u %d %d [%s]", l->path, l->label, l->node, l->max_def, l->max_rep, t);
        for (gint k = 0; k < PARQUET_MAX_REP; k++) g_string_append_printf(s, " %d/%d", l->rep_def[k], l->rep_map[k]);
        g_string_append_c(s, '\n');
        g_free(t);
    }
    for (guint i = 0; i < m->n_row_groups; i++) {
        ParquetRowGroup* g = &m->row_groups[i];
        g_string_append_printf(s, "group %" G_GINT64_FORMAT " %" G_GINT64_FORMAT " %" G_GINT64_FORMAT " %u %s\n",
                               g->num_rows, g->total_byte_size, g->compressed_size, g->n_chunks,
                               g->chunks ? "chunks" : "none");
        for (guint k = 0; k < g->n_chunks; k++) {
            ParquetChunk* c = &g->chunks[k];
            g_string_append_printf(s, " chunk %d %d %x %" G_GINT64_FORMAT " %" G_GINT64_FORMAT " %" G_GINT64_FORMAT
                                   " %" G_GINT64_FORMAT " %" G_GINT64_FORMAT " %d\n",
                                   c->type, c->codec, c->encodings, c->num_values, c->compressed_size,
                                   c->uncompressed_size, c->data_page_offset, c->dictionary_page_offset, c->external);
        }
    }
    for (guint i = 0; i < m->n_keys; i++) {
        g_string_append_printf(s, "kv [%s] [%s]\n", m->keys[i], m->values[i] ? m->values[i] : "(NULL)");
    }
    if (m->keys != NULL) g_string_append_printf(s, "keys end %p %p\n", (void*)m->keys[m->n_keys], (void*)m->values[m->n_keys]);
    return g_string_free(s, FALSE);
}

static void compare_footer(gint round, const guint8* d, gsize n) {
    GError* ec = NULL;
    GError* er = NULL;
    ParquetMeta* mc = c_parquet_meta_parse(d, n, &ec);
    ParquetMeta* mr = parquet_meta_parse(d, n, &er);
    if (mc != NULL) {
        parsed_ok++;
        leaves_seen += mc->n_leaves;
    }
    gchar* sc = dump_meta(mc, ec, c_parquet_leaf_type);
    gchar* sr = dump_meta(mr, er, parquet_leaf_type);
    same("footer", round, sc, sr);
    /* Each one's leaf type of the other's meta: the same layout */
    if (mc != NULL && mr != NULL && mc->n_leaves == mr->n_leaves) {
        for (guint i = 0; i < mc->n_leaves; i++) {
            same("leaf_type cross", round, c_parquet_leaf_type(mr, &mr->leaves[i]), parquet_leaf_type(mc, &mc->leaves[i]));
        }
    }
    c_parquet_meta_free(mc);
    parquet_meta_free(mr);
    g_clear_error(&ec);
    g_clear_error(&er);
}

static gchar* dump_page(gsize used, const ParquetPageHeader* h) {
    return g_strdup_printf("%zu: %d %d %d %d %d %d %d %d %d %d %d %d", used, h->type, h->uncompressed_size,
                           h->compressed_size, h->num_values, h->encoding, h->def_encoding, h->rep_encoding,
                           h->num_nulls, h->num_rows, h->def_length, h->rep_length, h->is_compressed);
}

static void compare_page(gint round, const guint8* d, gsize n) {
    ParquetPageHeader hc, hr;
    memset(&hc, 0x5A, sizeof(hc));
    memset(&hr, 0x5A, sizeof(hr));
    gsize uc = c_parquet_page_header_parse(d, n, &hc);
    gsize ur = parquet_page_header_parse(d, n, &hr);
    pages_ok += uc > 0;
    same("page", round, dump_page(uc, &hc), dump_page(ur, &hr));
}

/* The footer of a Parquet file: the bytes before its length and magic */
static void add_fixture(const gchar* path) {
    gchar* data = NULL;
    gsize len = 0;
    if (!g_file_get_contents(path, &data, &len, NULL) || len < 12) {
        g_free(data);
        return;
    }
    guint32 flen = (guint8)data[len - 8] | (guint8)data[len - 7] << 8 | (guint8)data[len - 6] << 16 |
                   (guint32)(guint8)data[len - 5] << 24;
    if (flen <= len - 12) {
        GBytes* f = g_bytes_new(data + len - 8 - flen, flen);
        g_ptr_array_add(footers, f);
        compare_footer(-1, g_bytes_get_data(f, NULL), flen);
        /* Page headers: at the start of the data (after the magic) */
        compare_page(-1, (const guint8*)data + 4, len - 4);
    }
    g_free(data);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed> [files.parquet...]\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    footers = g_ptr_array_new_with_free_func((GDestroyNotify)g_bytes_unref);
    for (gint i = 3; i < argc; i++) add_fixture(argv[i]);
    for (gint i = -3; i < 13; i++) {
        same("codec", i, g_strdup(c_parquet_codec_name(i)), g_strdup(parquet_codec_name(i)));
        same("encoding", i, g_strdup(c_parquet_encoding_name(i)), g_strdup(parquet_encoding_name(i)));
    }
    for (gint round = 0; round < rounds; round++) {
        GByteArray* b;
        if (footers->len > 0 && chance(6)) {
            GBytes* f = footers->pdata[pick((gint)footers->len)];
            gsize n = 0;
            const guint8* d = g_bytes_get_data(f, &n);
            b = g_byte_array_new();
            g_byte_array_append(b, d, (guint)n);
        } else if (chance(30)) {
            b = g_byte_array_new();
            for (gint i = pick(40); i > 0; i--) {
                guint8 c = (guint8)pick(256);
                g_byte_array_append(b, &c, 1);
            }
        } else {
            b = rnd_footer();
        }
        if (chance(4)) damage(b);
        compare_footer(round, b->data, b->len);
        g_byte_array_unref(b);
        b = rnd_page();
        if (chance(5)) damage(b);
        compare_page(round, b->data, b->len);
        g_byte_array_unref(b);
        if (round % 1000 == 0) {
            ParquetPageHeader hc, hr;
            same("page NULL", round, dump_page(c_parquet_page_header_parse(NULL, 0, &hc), &hc),
                 dump_page(parquet_page_header_parse(NULL, 0, &hr), &hr));
            GError* ec = NULL;
            GError* er = NULL;
            ParquetMeta* mc = c_parquet_meta_parse(NULL, 0, &ec);
            ParquetMeta* mr = parquet_meta_parse(NULL, 0, &er);
            same("meta NULL", round, dump_meta(mc, ec, c_parquet_leaf_type), dump_meta(mr, er, parquet_leaf_type));
            g_clear_error(&ec);
            g_clear_error(&er);
        }
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) printf("parsed %ld, leaves %ld, pages %ld\n", parsed_ok, leaves_seen, pages_ok);
    g_ptr_array_unref(footers);
    return failures == 0 ? 0 : 1;
}

/* Differential test: old C lsp_protocol (c_*, git show <port>~1) vs the
 * Rust port. usage: run <count> <seed>: <count> rounds of random input for
 * every function: framed streams fed in random pieces (odd headers, NULs,
 * huge and negative lengths, bodies with NULs); JSON strings with every
 * control byte and invalid UTF-8; paths and URIs (spaces, '%', non-ASCII,
 * relative, "file:" without "//"); path mapping in messages (prefixes that
 * go on or not, NULs); language ids; requests, notifications, replies and
 * every parameter builder; messages (ids of every type, methods null and
 * not strings); and LSP-shaped JSON with random members missing, of the
 * wrong type, null, false, huge or negative numbers, NaN-free floats for
 * capabilities, locations, hover, signature help, symbols, diagnostics,
 * completions, prepareRename and workspace edits; columns and bytes of
 * random lines in UTF-8 and UTF-16. */
#include "code/lsp_protocol.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gchar* c_lsp_frame(const gchar* body, gsize* out_len);
LspReader* c_lsp_reader_new(void);
void c_lsp_reader_free(LspReader* reader);
void c_lsp_reader_feed(LspReader* reader, const gchar* data, gsize len);
gchar* c_lsp_reader_next(LspReader* reader, gsize* len);
void c_lsp_json_append_string(GString* out, const gchar* s);
gchar* c_lsp_path_to_uri(const gchar* path);
gchar* c_lsp_uri_to_path(const gchar* uri);
gchar* c_lsp_map_paths(const gchar* text, gsize len, const gchar* from, const gchar* to, gsize* out_len);
const gchar* c_lsp_language_id(const gchar* path);
gchar* c_lsp_request(gint64 id, const gchar* method, const gchar* params_json);
gchar* c_lsp_notification(const gchar* method, const gchar* params_json);
gchar* c_lsp_reply(const gchar* id_json, const gchar* result_json);
gchar* c_lsp_params_initialize(gint pid, const gchar* root_path);
gchar* c_lsp_params_did_open(const gchar* path, const gchar* language_id, gint version, const gchar* text);
gchar* c_lsp_params_did_change(const gchar* path, gint version, const gchar* text);
gchar* c_lsp_params_did_close(const gchar* path);
gchar* c_lsp_params_position(const gchar* path, gint line, gint column, gint include_declaration);
gchar* c_lsp_params_completion(const gchar* path, gint line, gint column, const gchar* trigger_char);
gchar* c_lsp_params_rename(const gchar* path, gint line, gint column, const gchar* new_name);
gchar* c_lsp_params_document(const gchar* path);
gchar* c_lsp_params_workspace_symbol(const gchar* query);
gchar* c_lsp_params_cancel(gint64 id);
LspMessage* c_lsp_message_parse(gchar* body, gsize len);
void c_lsp_message_free(LspMessage* msg);
LspCapabilities* c_lsp_parse_capabilities(const JsonValue* result);
void c_lsp_capabilities_free(LspCapabilities* caps);
gboolean c_lsp_capabilities_provides(const LspCapabilities* caps, const gchar* provider);
GPtrArray* c_lsp_parse_locations(const JsonValue* result);
gchar* c_lsp_parse_hover(const JsonValue* result);
LspSignature* c_lsp_parse_signature_help(const JsonValue* result);
void c_lsp_signature_free(LspSignature* sig);
GPtrArray* c_lsp_parse_symbols(const JsonValue* result);
CodeSymbolKind c_lsp_symbol_kind(gint kind);
GPtrArray* c_lsp_parse_diagnostics(const JsonValue* params, gchar** path);
LspCompletionList* c_lsp_parse_completions(const JsonValue* result);
void c_lsp_completion_list_free(LspCompletionList* list);
gboolean c_lsp_parse_prepare_rename(const JsonValue* result, gint* start_line, gint* start_col, gint* end_line,
                                    gint* end_col, gchar** placeholder);
LspWorkspaceEdit* c_lsp_parse_workspace_edit(const JsonValue* result);
void c_lsp_workspace_edit_free(LspWorkspaceEdit* edit);
gint c_lsp_column_to_byte(const gchar* line, gssize len, gint column, gboolean utf8);
gint c_lsp_byte_to_column(const gchar* line, gssize len, gint byte, gboolean utf8);

static gint failures;
static glong compared, messages, parsed_items;
static GRand* rnd;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 200 ? i - 200 : 0;
        printf("DIFF %s at %zu\n  ctx:  %.600s\n  C:    %.700s\n  Rust: %.700s\n", what, i, ctx ? ctx : "-",
               c ? c + from : "(null)", r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gint rint(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

#define PICK(v) (v)[rint(G_N_ELEMENTS(v))]

static gchar* bytes_dump(const gchar* s, gsize len) {
    if (s == NULL) return g_strdup("(null)");
    GString* o = g_string_new(NULL);
    g_string_append_printf(o, "[%zu]", len);
    for (gsize i = 0; i < len; i++) {
        guchar c = (guchar)s[i];
        if (c >= 0x20 && c < 0x7f && c != '\\') g_string_append_c(o, (gchar)c);
        else g_string_append_printf(o, "\\x%02x", c);
    }
    return g_string_free(o, FALSE);
}

static gchar* str_dump(const gchar* s) {
    return s ? bytes_dump(s, strlen(s)) : g_strdup("(null)");
}

/* --- random text --- */

static const gchar* const WORDS[] = {"a", "main", "int x", "caf\xc3\xa9", "\xf0\x9f\x98\x80", "\xe2\x98\x83", "\xff",
                                     "\xc3", "\xed\xa0\x80", "\xf4\x90\x80\x80", "\xc0\xaf", "\"q\"", "back\\slash",
                                     "\n", "\r\n", "\t", "\b\f", "\x01\x1f", "(", ")", ",", " ", "  ", "\x7f", "foo(int a, int b)",
                                     "param", "%20", "\xf8\x88\x80\x80\x80", "\xf0\x90\x80\x80", "\xef\xbf\xbf"};

static gchar* rtext(gint max) {
    GString* s = g_string_new(NULL);
    gint n = rint(max + 1);
    for (gint i = 0; i < n; i++) g_string_append(s, PICK(WORDS));
    return g_string_free(s, FALSE);
}

static const gchar* const PATHS[] = {"/home/u/proj/main.c", "/tmp/a b/c%d.py", "/caf\xc3\xa9/x.rs", "/", "/r",
                                     "/home/u/proj", "/home/u/projX/y.go", "rel/path.c", "/w/\xff.c", "/a/b.TSX",
                                     "/a/b.ts", "/a/b.mts", "/a/b.cts", "/a/b.jsx", "/a/b.Bib", "/a/Makefile",
                                     "/a/x.hpp", "/a/x.kt", "/a/x.tex", "/a/.bashrc", "/a/x.unknown", "/a.d/x",
                                     "/a/x.R", "/a/x.ex", "/a/x.erl", "/a/x.jl", "/a/x.tcl", "/a/x.dart", "/a/x.m",
                                     "/a/x.php", "/a/x.pl", "/a/x.swift", "/a/x.scala", "/a/x.hs", "/a/x.lua",
                                     "/a/x.rb", "/a/x.cs", "/a/x.java", "/a/x.sh", "/a/x.js", "/a/x.cpp"};

static const gchar* const URIS[] = {"file:///home/u/proj/main.c", "file:///tmp/a%20b/c%25d.py", "file:///caf%C3%A9/x.rs",
                                    "file:/x/y", "file://host/x", "http://x/y", "file:///w/%FF.c", "FILE:///x",
                                    "file:///home/u/proj", "file:///a%2", "", "file:", "file:///%00x", "file:///a/../b"};

/* --- random JSON --- */

static void jstr(GString* s, const gchar* t) {
    g_string_append_c(s, '"');
    for (const guchar* p = (const guchar*)t; *p; p++) {
        if (*p == '"' || *p == '\\') g_string_append_printf(s, "\\%c", *p);
        else if (*p < 0x20) g_string_append_printf(s, "\\u%04x", *p);
        else g_string_append_c(s, (gchar)*p);
    }
    g_string_append_c(s, '"');
}

static void jnum(GString* s) {
    static const gchar* const N[] = {"0", "1", "2", "3", "7", "12", "-1", "-5", "2.5", "1e3", "4294967296", "2147483648",
                                     "-2147483649", "1e30", "-1e30", "99999999999", "0.999", "26", "22", "15", "4",
                                     "5", "-0", "1e-5", "9223372036854775808", "18446744073709551616"};
    g_string_append(s, PICK(N));
}

static void jvalue(GString* s, gint depth);

static void jany(GString* s, gint depth) {
    switch (rint(depth > 2 ? 5 : 7)) {
    case 0: jnum(s); break;
    case 1: {
        gchar* t = rtext(4);
        jstr(s, t);
        g_free(t);
        break;
    }
    case 2: g_string_append(s, PICK(((const gchar* const[]){"null", "true", "false"}))); break;
    case 3: jstr(s, PICK(URIS)); break;
    case 4: g_string_append(s, "{}"); break;
    default: jvalue(s, depth + 1);
    }
}

static void jvalue(GString* s, gint depth) {
    if (rint(2)) {
        g_string_append_c(s, '[');
        gint n = rint(4);
        for (gint i = 0; i < n; i++) {
            if (i) g_string_append_c(s, ',');
            jany(s, depth + 1);
        }
        g_string_append_c(s, ']');
    } else {
        g_string_append(s, "{\"k\":");
        jany(s, depth + 1);
        g_string_append_c(s, '}');
    }
}

/* A member "key": value, the value usually of the expected kind */
typedef void (*Gen)(GString* s, gint depth);

static gboolean member(GString* s, gboolean first, const gchar* key, Gen gen, gint depth) {
    if (rint(8) == 0) return first; /* missing */
    if (!first) g_string_append_c(s, ',');
    jstr(s, key);
    g_string_append_c(s, ':');
    switch (rint(10)) {
    case 0: g_string_append(s, "null"); break;
    case 1: jany(s, depth + 1); break; /* of any kind */
    default: gen(s, depth + 1);
    }
    return FALSE;
}

static void g_num(GString* s, gint d) {
    (void)d;
    jnum(s);
}
static void g_smallnum(GString* s, gint d) {
    (void)d;
    g_string_append_printf(s, "%d", rint(6));
}
static void g_text(GString* s, gint d) {
    (void)d;
    gchar* t = rtext(5);
    jstr(s, t);
    g_free(t);
}
static void g_uri(GString* s, gint d) {
    (void)d;
    jstr(s, PICK(URIS));
}
static void g_bool(GString* s, gint d) {
    (void)d;
    g_string_append(s, rint(2) ? "true" : "false");
}
static void g_pos(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "line", g_num, d);
    f = member(s, f, "character", g_num, d);
    g_string_append_c(s, '}');
}
static void g_range(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "start", g_pos, d);
    f = member(s, f, "end", g_pos, d);
    g_string_append_c(s, '}');
}
static void g_location(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    if (rint(3) == 0) {
        f = member(s, f, "targetUri", g_uri, d);
        f = member(s, f, "targetSelectionRange", g_range, d);
        f = member(s, f, "targetRange", g_range, d);
    } else {
        f = member(s, f, "uri", g_uri, d);
        f = member(s, f, "range", g_range, d);
    }
    g_string_append_c(s, '}');
}
static void g_markup(GString* s, gint d) {
    gboolean f = TRUE;
    if (rint(3) == 0) {
        g_text(s, d);
        return;
    }
    g_string_append_c(s, '{');
    f = member(s, f, "kind", g_text, d);
    f = member(s, f, "value", g_text, d);
    f = member(s, f, "language", g_text, d);
    g_string_append_c(s, '}');
}
static void array_of(GString* s, Gen gen, gint d, gint max) {
    g_string_append_c(s, '[');
    gint n = rint(max + 1);
    for (gint i = 0; i < n; i++) {
        if (i) g_string_append_c(s, ',');
        if (rint(12) == 0) jany(s, d + 1);
        else gen(s, d + 1);
    }
    g_string_append_c(s, ']');
}
static void g_markups(GString* s, gint d) {
    array_of(s, g_markup, d, 4);
}
static void g_triggers(GString* s, gint d) {
    (void)d;
    static const gchar* const T[] = {"(", ",", ".", ">", ":", "", "->", "\xc3\xa9", "(,"};
    g_string_append_c(s, '[');
    gint n = rint(5);
    for (gint i = 0; i < n; i++) {
        if (i) g_string_append_c(s, ',');
        if (rint(10) == 0) jnum(s);
        else jstr(s, PICK(T));
    }
    g_string_append_c(s, ']');
}
static void g_provider(GString* s, gint d) {
    gboolean f = TRUE;
    switch (rint(4)) {
    case 0: g_bool(s, d); return;
    case 1: g_string_append(s, "{}"); return;
    }
    g_string_append_c(s, '{');
    f = member(s, f, "triggerCharacters", g_triggers, d);
    f = member(s, f, "retriggerCharacters", g_triggers, d);
    f = member(s, f, "resolveProvider", g_bool, d);
    f = member(s, f, "prepareProvider", g_bool, d);
    g_string_append_c(s, '}');
}
static void g_encoding(GString* s, gint d) {
    (void)d;
    jstr(s, PICK(((const gchar* const[]){"utf-8", "utf-16", "UTF-8", "utf-32", ""})));
}
static void g_caps(GString* s, gint d) {
    static const gchar* const P[] = {"definitionProvider", "declarationProvider", "referencesProvider",
                                     "hoverProvider", "documentSymbolProvider", "workspaceSymbolProvider",
                                     "signatureHelpProvider", "completionProvider", "renameProvider",
                                     "documentFormattingProvider", "documentRangeFormattingProvider",
                                     "codeActionProvider", "executeCommandProvider", "foldingRangeProvider",
                                     "xProvider", "Provider", "providerX", "textDocumentSync"};
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "positionEncoding", g_encoding, d);
    gint n = rint(10);
    for (gint i = 0; i < n; i++) f = member(s, f, PICK(P), g_provider, d);
    g_string_append_c(s, '}');
}
static void g_server_info(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "name", g_text, d);
    f = member(s, f, "version", g_text, d);
    g_string_append_c(s, '}');
}
static void g_init_result(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "capabilities", g_caps, d);
    f = member(s, f, "serverInfo", g_server_info, d);
    g_string_append_c(s, '}');
}
static void g_param_name(GString* s, gint d) {
    (void)d;
    jstr(s, PICK(((const gchar* const[]){"a", "int a", "x", "op", "f", "b", "e", "g", "add", "int b"})));
}
static void g_param_info(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    if (rint(3) == 0) {
        f = member(s, f, "label", g_text, d);
    } else if (rint(2)) {
        f = member(s, f, "label", g_param_name, d);
    } else {
        if (!f) g_string_append_c(s, ',');
        g_string_append_printf(s, "\"label\":[%d,%d]", rint(30) - 3, rint(40) - 3);
        f = FALSE;
    }
    f = member(s, f, "documentation", g_markup, d);
    g_string_append_c(s, '}');
}
static void g_params_infos(GString* s, gint d) {
    array_of(s, g_param_info, d, 4);
}
static void g_label(GString* s, gint d) {
    (void)d;
    static const gchar* const L[] = {"int add(int a, int b)", "f(x)", "op()(int a)", "caf\xc3\xa9(\xf0\x9f\x98\x80 e, int a)",
                                     "", "noparen a b", "g(a, a, a)"};
    jstr(s, PICK(L));
}
static void g_signature(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "label", g_label, d);
    f = member(s, f, "documentation", g_markup, d);
    f = member(s, f, "parameters", g_params_infos, d);
    f = member(s, f, "activeParameter", rint(3) ? g_smallnum : g_num, d);
    g_string_append_c(s, '}');
}
static void g_signatures(GString* s, gint d) {
    array_of(s, g_signature, d, 3);
}
static void g_sig_help(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "signatures", g_signatures, d);
    f = member(s, f, "activeSignature", g_num, d);
    f = member(s, f, "activeParameter", rint(3) ? g_smallnum : g_num, d);
    g_string_append_c(s, '}');
}
static void g_symbol(GString* s, gint d);
static void g_symbols(GString* s, gint d) {
    if (d > 6) {
        g_string_append(s, "[]");
        return;
    }
    array_of(s, g_symbol, d, 3);
}
static void g_symbol(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "name", g_text, d);
    f = member(s, f, "detail", g_text, d);
    f = member(s, f, "kind", g_num, d);
    if (rint(2)) {
        f = member(s, f, "location", g_location, d);
        f = member(s, f, "containerName", g_text, d);
    } else {
        f = member(s, f, "selectionRange", g_range, d);
        f = member(s, f, "range", g_range, d);
        f = member(s, f, "children", g_symbols, d);
    }
    g_string_append_c(s, '}');
}
static void g_diag(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "range", g_range, d);
    f = member(s, f, "severity", g_num, d);
    f = member(s, f, "message", g_text, d);
    f = member(s, f, "source", g_text, d);
    g_string_append_c(s, '}');
}
static void g_diags(GString* s, gint d) {
    array_of(s, g_diag, d, 4);
}
static void g_diag_params(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "uri", g_uri, d);
    f = member(s, f, "diagnostics", g_diags, d);
    g_string_append_c(s, '}');
}
static void g_text_edit(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, rint(4) ? "range" : "insert", g_range, d);
    f = member(s, f, "newText", g_text, d);
    g_string_append_c(s, '}');
}
static void g_completion(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "label", g_text, d);
    f = member(s, f, "detail", g_text, d);
    f = member(s, f, "documentation", g_markup, d);
    f = member(s, f, "insertText", g_text, d);
    f = member(s, f, "filterText", g_text, d);
    f = member(s, f, "sortText", g_text, d);
    f = member(s, f, "kind", g_num, d);
    f = member(s, f, "textEdit", g_text_edit, d);
    g_string_append_c(s, '}');
}
static void g_completions_arr(GString* s, gint d) {
    array_of(s, g_completion, d, 4);
}
static void g_completions(GString* s, gint d) {
    gboolean f = TRUE;
    if (rint(3) == 0) {
        g_completions_arr(s, d);
        return;
    }
    g_string_append_c(s, '{');
    f = member(s, f, "isIncomplete", g_bool, d);
    f = member(s, f, "items", g_completions_arr, d);
    g_string_append_c(s, '}');
}
static void g_edits(GString* s, gint d) {
    array_of(s, g_text_edit, d, 3);
}
static void g_td(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "uri", g_uri, d);
    f = member(s, f, "version", g_num, d);
    g_string_append_c(s, '}');
}
static void g_doc_change(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "textDocument", g_td, d);
    f = member(s, f, "edits", g_edits, d);
    g_string_append_c(s, '}');
}
static void g_doc_changes(GString* s, gint d) {
    array_of(s, g_doc_change, d, 4);
}
static void g_changes(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    gint n = rint(4);
    for (gint i = 0; i < n; i++) f = member(s, f, PICK(URIS), g_edits, d);
    g_string_append_c(s, '}');
}
static void g_ws_edit(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "documentChanges", g_doc_changes, d);
    f = member(s, f, "changes", g_changes, d);
    g_string_append_c(s, '}');
}
static void g_prepare(GString* s, gint d) {
    gboolean f = TRUE;
    switch (rint(4)) {
    case 0: g_range(s, d); return;
    case 1:
        g_string_append_c(s, '{');
        f = member(s, f, "defaultBehavior", g_bool, d);
        g_string_append_c(s, '}');
        return;
    }
    g_string_append_c(s, '{');
    f = member(s, f, "range", g_range, d);
    f = member(s, f, "placeholder", g_text, d);
    g_string_append_c(s, '}');
}
static void g_hover(GString* s, gint d) {
    gboolean f = TRUE;
    g_string_append_c(s, '{');
    f = member(s, f, "contents", rint(2) ? g_markups : g_markup, d);
    f = member(s, f, "range", g_range, d);
    g_string_append_c(s, '}');
}
static void g_locations(GString* s, gint d) {
    if (rint(3) == 0) g_location(s, d);
    else array_of(s, g_location, d, 4);
}

/* Random top-level JSON of gen (or of any kind, null, false) */
static JsonValue* make(Gen gen, gchar** text) {
    GString* s = g_string_new(NULL);
    switch (rint(14)) {
    case 0: g_string_append(s, "null"); break;
    case 1: g_string_append(s, "false"); break;
    case 2: jany(s, 0); break;
    default: gen(s, 0);
    }
    *text = g_string_free(s, FALSE);
    return json_value_parse(*text, strlen(*text), NULL);
}

/* --- dumps --- */

static gchar* caps_dump(LspCapabilities* c, gboolean rust) {
    if (c == NULL) return g_strdup("(null)");
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%d%d%d%d%d%d%d%d%d%d%d%d%d%d%d%d sig=%s comp=%s name=%s prov=", c->utf8_positions,
                           c->definition, c->declaration, c->references, c->hover, c->document_symbol,
                           c->workspace_symbol, c->signature_help, c->completion, c->rename, c->prepare_rename,
                           c->formatting, c->range_formatting, c->code_action, c->code_action_resolve,
                           c->execute_command, c->signature_triggers, c->completion_triggers,
                           c->server_name ? c->server_name : "(null)");
    static const gchar* const P[] = {"definitionProvider", "foldingRangeProvider", "xProvider", "Provider",
                                     "providerX", "textDocumentSync", "codeActionProvider", "hoverProvider"};
    for (gsize i = 0; i < G_N_ELEMENTS(P); i++)
        g_string_append_printf(s, "%d", rust ? lsp_capabilities_provides(c, P[i]) : c_lsp_capabilities_provides(c, P[i]));
    g_string_append_printf(s, " n=%u null=%d", g_hash_table_size(c->providers),
                           rust ? lsp_capabilities_provides(c, NULL) : c_lsp_capabilities_provides(c, NULL));
    return g_string_free(s, FALSE);
}

static gchar* locations_dump(GPtrArray* a) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; a && i < a->len; i++) {
        LspLocation* l = a->pdata[i];
        g_string_append_printf(s, "%s:%d:%d;", l->path, l->line, l->column);
        parsed_items++;
    }
    return g_string_free(s, FALSE);
}

static gchar* sig_dump(LspSignature* g) {
    if (g == NULL) return g_strdup("(null)");
    return g_strdup_printf("%s|%s|%d|%d|%u", g->label, g->documentation ? g->documentation : "(null)", g->param_start,
                           g->param_end, g->count);
}

static gchar* symbols_dump(GPtrArray* a) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; a && i < a->len; i++) {
        LspSymbol* y = a->pdata[i];
        g_string_append_printf(s, "%s|%s|%s|%s|%d|%d|%d;", y->name, y->detail ? y->detail : "-",
                               y->container ? y->container : "-", y->path ? y->path : "-", y->kind, y->line, y->column);
        parsed_items++;
    }
    return g_string_free(s, FALSE);
}

static gchar* diags_dump(GPtrArray* a, gchar* path) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%s %p:", path ? path : "(null)", (void*)(a != NULL));
    for (guint i = 0; a && i < a->len; i++) {
        LspDiagnostic* d = a->pdata[i];
        g_string_append_printf(s, "%d,%d-%d,%d s%d %s|%s;", d->line, d->column, d->end_line, d->end_column, d->severity,
                               d->message, d->source ? d->source : "-");
        parsed_items++;
    }
    g_free(path);
    return g_string_free(s, FALSE);
}

static gchar* completions_dump(LspCompletionList* l) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "inc=%d:", l->incomplete);
    for (guint i = 0; i < l->items->len; i++) {
        LspCompletionItem* it = l->items->pdata[i];
        g_string_append_printf(s, "%s|%s|%s|%s|%s|%s|%d|%d|%d,%d,%d,%d|%s;", it->label, it->detail ? it->detail : "-",
                               it->documentation ? it->documentation : "-", it->insert_text ? it->insert_text : "-",
                               it->filter_text ? it->filter_text : "-", it->sort_text ? it->sort_text : "-", it->kind,
                               it->has_edit, it->edit_start_line, it->edit_start_col, it->edit_end_line, it->edit_end_col,
                               it->edit_text ? it->edit_text : "-");
        parsed_items++;
    }
    return g_string_free(s, FALSE);
}

static gchar* ws_dump(LspWorkspaceEdit* w) {
    if (w == NULL) return g_strdup("(null)");
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < w->files->len; i++) {
        LspFileEdits* fe = w->files->pdata[i];
        g_string_append_printf(s, "%s:", fe->path);
        for (guint j = 0; j < fe->edits->len; j++) {
            LspTextEdit* e = fe->edits->pdata[j];
            g_string_append_printf(s, "%d,%d-%d,%d=%s;", e->start_line, e->start_col, e->end_line, e->end_col, e->new_text);
            parsed_items++;
        }
    }
    return g_string_free(s, FALSE);
}

static gchar* msg_dump(LspMessage* m) {
    if (m == NULL) return g_strdup("(null)");
    gchar* r = m->result ? json_value_dup_text(m->result) : g_strdup("-");
    gchar* e = m->error ? json_value_dup_text(m->error) : g_strdup("-");
    gchar* p = m->params ? json_value_dup_text(m->params) : g_strdup("-");
    gchar* out = g_strdup_printf("method=%s id=%" G_GINT64_FORMAT " id_json=%s r=%s e=%s p=%s",
                                 m->method ? m->method : "(null)", m->id, m->id_json ? m->id_json : "(null)", r, e, p);
    g_free(r);
    g_free(e);
    g_free(p);
    return out;
}

/* --- rounds --- */

static void round_framing(void) {
    GString* stream = g_string_new(NULL);
    gint n = rint(5);
    for (gint i = 0; i < n; i++) {
        gchar* body = rtext(6);
        gsize blen = strlen(body);
        if (rint(6) == 0) blen += rint(3); /* the NUL and beyond */
        switch (rint(10)) {
        case 0: g_string_append_printf(stream, "content-length:%zu\r\n\r\n", blen); break;
        case 1: g_string_append_printf(stream, "Content-Type: x\r\nContent-Length: %zu\r\n\r\n", blen); break;
        case 2: g_string_append(stream, "X: y\r\n\r\n"); break; /* broken: dropped */
        case 3: g_string_append(stream, "Content-Length: -4\r\n\r\n"); break;
        case 4: g_string_append(stream, "Content-Length: 99999999999999999999\r\n\r\n"); break;
        case 5: g_string_append_printf(stream, "Content-Length: \v %zu\r\n\r\n", blen); break;
        case 6: g_string_append_printf(stream, "Content-Length: %zu\nX: z\r\n\r\n", blen); break;
        case 7: g_string_append_printf(stream, "Con\0tent-Length: %zu\r\n\r\n", blen); break;
        default: g_string_append_printf(stream, "Content-Length: %zu\r\n\r\n", blen);
        }
        g_string_append_len(stream, body, (gssize)MIN(blen, strlen(body)));
        if (blen > strlen(body)) g_string_append_len(stream, "\0zz", (gssize)(blen - strlen(body)));
        if (rint(5) == 0) {
            gchar* nul = g_strdup_printf("Content-Length: 3\r\n\r\na%cb", 0);
            g_string_append_len(stream, nul, 24);
            g_free(nul);
        }
        g_free(body);
    }
    if (rint(3) == 0) g_string_append(stream, "Content-Length: 5\r\n\r\nab"); /* cut */
    LspReader* c = c_lsp_reader_new();
    LspReader* r = lsp_reader_new();
    GString* oc = g_string_new(NULL);
    GString* or = g_string_new(NULL);
    for (gsize at = 0; at < stream->len;) {
        gsize piece = MIN(stream->len - at, (gsize)rint(40) + (rint(4) == 0 ? 0 : 1));
        c_lsp_reader_feed(c, stream->str + at, piece);
        lsp_reader_feed(r, stream->str + at, piece);
        at += piece;
        for (gint k = 0; k < 2; k++) {
            LspReader* rd = k ? r : c;
            GString* o = k ? or : oc;
            gchar* body;
            gsize len = 777;
            while ((body = k ? lsp_reader_next(rd, &len) : c_lsp_reader_next(rd, &len)) != NULL) {
                gchar* d = bytes_dump(body, strlen(body));
                g_string_append_printf(o, "%zu %s|", len, d);
                g_free(d);
                g_free(body);
                len = 777;
                messages++;
            }
        }
    }
    gchar* ctx = bytes_dump(stream->str, stream->len);
    same("reader", ctx, g_string_free(oc, FALSE), g_string_free(or, FALSE));
    g_free(ctx);
    c_lsp_reader_free(c);
    lsp_reader_free(r);
    c_lsp_reader_free(NULL);
    lsp_reader_free(NULL);
    g_string_free(stream, TRUE);

    gchar* body = rtext(5);
    gsize lc = 0, lr = 0;
    gchar* fc = c_lsp_frame(body, &lc);
    gchar* fr = lsp_frame(body, &lr);
    same("frame", body, g_strdup_printf("%zu %s", lc, fc), g_strdup_printf("%zu %s", lr, fr));
    g_free(fc);
    g_free(fr);
    same("frame NULL len", body, c_lsp_frame(body, NULL), lsp_frame(body, NULL));
    g_free(body);
}

static void round_writing(void) {
    gchar* t = rtext(6);
    const gchar* u = rint(10) ? t : NULL;
    GString* c = g_string_new("pre");
    GString* r = g_string_new("pre");
    c_lsp_json_append_string(c, u);
    lsp_json_append_string(r, u);
    same("json string", t, g_string_free(c, FALSE), g_string_free(r, FALSE));

    const gchar* path = PICK(PATHS);
    const gchar* uri = rint(8) ? PICK(URIS) : NULL;
    same("to uri", path, c_lsp_path_to_uri(path), lsp_path_to_uri(path));
    same("to path", uri, c_lsp_uri_to_path(uri), lsp_uri_to_path(uri));
    same("language", path, g_strdup(c_lsp_language_id(path)), g_strdup(lsp_language_id(path)));
    same("language NULL", NULL, g_strdup(c_lsp_language_id(NULL)), g_strdup(lsp_language_id(NULL)));

    /* map paths: a message quoting paths and URIs */
    static const gchar* const FROMS[] = {"/home/u/proj", "/tmp/a b", "/caf\xc3\xa9", "/", "rel", "", "/home/u/proj/"};
    static const gchar* const TOS[] = {"/remote/p", "/x y", "", "/", "/caf\xc3\xa9"};
    GString* msg = g_string_new(NULL);
    gint n = rint(6);
    for (gint i = 0; i < n; i++) {
        switch (rint(6)) {
        case 0: g_string_append_printf(msg, "\"%s\"", PICK(PATHS)); break;
        case 1: g_string_append_printf(msg, "\"%s\"", PICK(URIS)); break;
        case 2: g_string_append(msg, PICK(FROMS)); break;
        case 3: g_string_append_len(msg, "\0/home/u/proj/x", 15); break;
        case 4: g_string_append_printf(msg, "\"%s\\\\/x\"", PICK(FROMS)); break; /* followed by an escape */
        default: g_string_append(msg, PICK(WORDS));
        }
    }
    const gchar* from = rint(10) ? PICK(FROMS) : NULL;
    const gchar* to = rint(10) ? PICK(TOS) : NULL;
    gsize lc = 0, lr = 0;
    gchar* mc = c_lsp_map_paths(msg->str, msg->len, from, to, &lc);
    gchar* mr = lsp_map_paths(msg->str, msg->len, from, to, &lr);
    gchar* ctx = bytes_dump(msg->str, msg->len);
    same("map", ctx, bytes_dump(mc, lc), bytes_dump(mr, lr));
    same("map NULL len", ctx, c_lsp_map_paths(msg->str, msg->len, from, to, NULL), lsp_map_paths(msg->str, msg->len, from, to, NULL));
    g_free(ctx);
    g_free(mc);
    g_free(mr);
    g_string_free(msg, TRUE);

    gint64 id = rint(3) == 0 ? (gint64)g_rand_int(rnd) * -1000003 : rint(1000);
    gchar* params = rint(4) ? g_strdup("{\"a\":1}") : NULL;
    same("request", t, c_lsp_request(id, u, params), lsp_request(id, u, params));
    same("notification", t, c_lsp_notification(u, params), lsp_notification(u, params));
    const gchar* id_json = rint(8) ? "7" : NULL;
    same("reply", t, c_lsp_reply(id_json, params), lsp_reply(id_json, params));
    same("cancel", NULL, c_lsp_params_cancel(id), lsp_params_cancel(id));
    gint pid = rint(3) - 1, line = rint(2000) - 5, col = rint(300) - 5, ver = rint(100) - 3;
    same("initialize", path, c_lsp_params_initialize(pid, path), lsp_params_initialize(pid, path));
    same("did open", path, c_lsp_params_did_open(path, u, ver, t), lsp_params_did_open(path, u, ver, t));
    same("did change", path, c_lsp_params_did_change(path, ver, u), lsp_params_did_change(path, ver, u));
    same("did close", path, c_lsp_params_did_close(path), lsp_params_did_close(path));
    same("document", path, c_lsp_params_document(path), lsp_params_document(path));
    gint inc = rint(4) - 1;
    same("position", path, c_lsp_params_position(path, line, col, inc), lsp_params_position(path, line, col, inc));
    const gchar* trig = rint(3) ? PICK(((const gchar* const[]){".", "", "(", "\"", "\xc3\xa9"})) : NULL;
    same("completion", path, c_lsp_params_completion(path, line, col, trig), lsp_params_completion(path, line, col, trig));
    same("rename", path, c_lsp_params_rename(path, line, col, u), lsp_params_rename(path, line, col, u));
    same("workspace symbol", t, c_lsp_params_workspace_symbol(u), lsp_params_workspace_symbol(u));
    g_free(params);
    g_free(t);
}

static void round_message(void) {
    GString* s = g_string_new(NULL);
    if (rint(10) == 0) {
        jany(s, 0);
    } else {
        gboolean f = TRUE;
        g_string_append_c(s, '{');
        f = member(s, f, "jsonrpc", g_text, 0);
        if (rint(2)) f = member(s, f, "method", g_text, 0);
        if (rint(4)) {
            if (!f) g_string_append_c(s, ',');
            static const gchar* const IDS[] = {"7", "-3", "2.5", "\"abc\"", "\"q\\\"x\"", "null", "true", "{\"a\":1}",
                                               "[1]", "1e30", "9223372036854775807", "-9223372036854775809", "0"};
            g_string_append_printf(s, "\"id\":%s", PICK(IDS));
            f = FALSE;
        }
        f = member(s, f, "result", g_locations, 0);
        f = member(s, f, "error", g_server_info, 0);
        f = member(s, f, "params", g_diag_params, 0);
        g_string_append_c(s, '}');
    }
    if (rint(15) == 0) g_string_truncate(s, s->len / 2);
    LspMessage* c = c_lsp_message_parse(g_strndup(s->str, s->len), s->len);
    LspMessage* r = lsp_message_parse(g_strndup(s->str, s->len), s->len);
    same("message", s->str, msg_dump(c), msg_dump(r));
    c_lsp_message_free(c);
    lsp_message_free(r);
    g_string_free(s, TRUE);
}

static void round_results(void) {
    gchar* text;
    JsonValue* v;

    v = make(g_init_result, &text);
    LspCapabilities* cc = c_lsp_parse_capabilities(v);
    LspCapabilities* rc = lsp_parse_capabilities(v);
    same("capabilities", text, caps_dump(cc, FALSE), caps_dump(rc, TRUE));
    c_lsp_capabilities_free(cc);
    lsp_capabilities_free(rc);
    json_value_free(v);
    g_free(text);

    v = make(g_locations, &text);
    GPtrArray* ca = c_lsp_parse_locations(v);
    GPtrArray* ra = lsp_parse_locations(v);
    same("locations", text, locations_dump(ca), locations_dump(ra));
    g_ptr_array_unref(ca);
    g_ptr_array_unref(ra);
    json_value_free(v);
    g_free(text);

    v = make(g_hover, &text);
    same("hover", text, c_lsp_parse_hover(v), lsp_parse_hover(v));
    json_value_free(v);
    g_free(text);

    v = make(g_sig_help, &text);
    LspSignature* cs = c_lsp_parse_signature_help(v);
    LspSignature* rs = lsp_parse_signature_help(v);
    same("signature", text, sig_dump(cs), sig_dump(rs));
    c_lsp_signature_free(cs);
    lsp_signature_free(rs);
    json_value_free(v);
    g_free(text);

    v = make(g_symbols, &text);
    ca = c_lsp_parse_symbols(v);
    ra = lsp_parse_symbols(v);
    same("symbols", text, symbols_dump(ca), symbols_dump(ra));
    g_ptr_array_unref(ca);
    g_ptr_array_unref(ra);
    json_value_free(v);
    g_free(text);

    v = rint(20) ? make(g_diag_params, &text) : (text = g_strdup("(NULL)"), NULL);
    gchar *pc = (gchar*)"x", *pr = (gchar*)"x";
    ca = c_lsp_parse_diagnostics(v, &pc);
    ra = lsp_parse_diagnostics(v, &pr);
    same("diagnostics", text, diags_dump(ca, pc), diags_dump(ra, pr));
    if (ca) g_ptr_array_unref(ca);
    if (ra) g_ptr_array_unref(ra);
    if (v) json_value_free(v);
    g_free(text);

    v = rint(20) ? make(g_completions, &text) : (text = g_strdup("(NULL)"), NULL);
    LspCompletionList* cl = c_lsp_parse_completions(v);
    LspCompletionList* rl = lsp_parse_completions(v);
    same("completions", text, completions_dump(cl), completions_dump(rl));
    c_lsp_completion_list_free(cl);
    lsp_completion_list_free(rl);
    if (v) json_value_free(v);
    g_free(text);

    v = make(g_prepare, &text);
    gint a[4], b[4];
    gchar *phc = NULL, *phr = NULL;
    gboolean all = rint(4) != 0;
    gboolean okc = c_lsp_parse_prepare_rename(v, &a[0], all ? &a[1] : NULL, &a[2], all ? &a[3] : NULL, all ? &phc : NULL);
    gboolean okr = lsp_parse_prepare_rename(v, &b[0], all ? &b[1] : NULL, &b[2], all ? &b[3] : NULL, all ? &phr : NULL);
    same("prepare", text,
         g_strdup_printf("%d %d %d %d %d %s", okc, a[0], all ? a[1] : 0, a[2], all ? a[3] : 0, phc ? phc : "(null)"),
         g_strdup_printf("%d %d %d %d %d %s", okr, b[0], all ? b[1] : 0, b[2], all ? b[3] : 0, phr ? phr : "(null)"));
    g_free(phc);
    g_free(phr);
    json_value_free(v);
    g_free(text);

    v = make(g_ws_edit, &text);
    LspWorkspaceEdit* cw = c_lsp_parse_workspace_edit(v);
    LspWorkspaceEdit* rw = lsp_parse_workspace_edit(v);
    same("workspace edit", text, ws_dump(cw), ws_dump(rw));
    c_lsp_workspace_edit_free(cw);
    lsp_workspace_edit_free(rw);
    json_value_free(v);
    g_free(text);

    gint k = rint(40) - 5;
    same("symbol kind", NULL, g_strdup_printf("%d", c_lsp_symbol_kind(k)), g_strdup_printf("%d", lsp_symbol_kind(k)));
}

static void round_positions(void) {
    gchar* line = rtext(8);
    gsize full = strlen(line);
    gssize len = rint(4) == 0 ? -1 : (gssize)rint((gint)full + 3);
    if (len > (gssize)full) len = (gssize)full; /* never past the string */
    gint col = rint(40) - 3;
    gboolean utf8 = rint(2);
    const gchar* l = rint(30) ? line : NULL;
    same("col->byte", line, g_strdup_printf("%d", c_lsp_column_to_byte(l, len, col, utf8)),
         g_strdup_printf("%d", lsp_column_to_byte(l, len, col, utf8)));
    same("byte->col", line, g_strdup_printf("%d", c_lsp_byte_to_column(l, len, col, utf8)),
         g_strdup_printf("%d", lsp_byte_to_column(l, len, col, utf8)));
    g_free(line);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <count> <seed>\n", argv[0]);
        return 2;
    }
    gint count = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    for (gint i = 0; i < count; i++) {
        round_framing();
        round_writing();
        round_message();
        round_results();
        round_positions();
    }
    /* every symbol kind and every language */
    for (gint k = -2; k < 40; k++)
        same("symbol kind", NULL, g_strdup_printf("%d", c_lsp_symbol_kind(k)), g_strdup_printf("%d", lsp_symbol_kind(k)));
    for (gsize i = 0; i < G_N_ELEMENTS(PATHS); i++)
        same("language", PATHS[i], g_strdup(c_lsp_language_id(PATHS[i])), g_strdup(lsp_language_id(PATHS[i])));
    printf("%d rounds, %ld framed messages, %ld parsed items, %ld comparisons, %d differences\n", count, messages,
           parsed_items, compared, failures);
    return failures != 0;
}

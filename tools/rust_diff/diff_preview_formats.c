/* Differential test: old C preview_formats (c_*, git show <port>~1) vs the
 * Rust port. usage: run <empty dir> <seed> <file or dir>... : random files
 * of every format are written into the empty dir (CSV and TSV of up to 1,300
 * rows and 120 columns, logs up to 400 kB with errors and warnings, diffs,
 * JSON / XML / TOML / YAML, calendars, contacts, desktop entries, manual
 * pages, .po catalogs, notebooks, RTF, gzipped files with and without their
 * name, mailboxes up to 1,100 messages, Thunderbird indexes, mails, binary
 * files behind the magic of each binary format, random bytes, empty files);
 * then every file of the dir and of the arguments (recursively) is read by
 * both: preview_format_build_file() with random text limits and raw views,
 * and preview_format_build() with random inputs (kind detected or any kind,
 * names, sizes, heads cut, texts cut or absent, pages, raw, zoom, whole,
 * fold levels); every field of the documents (text, spans, images, folds,
 * paths, layout, pages, font files) or the errors are compared. Then hex
 * dumps of random bytes, sizes, and the registry of every kind. */
#include "preview/preview_formats.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_preview_format_has_builder(FileKind kind);
gboolean c_preview_format_has_raw_builder(FileKind kind);
gboolean c_preview_format_reads_file(const PreviewInput* in);
PreviewDoc* c_preview_format_build(const PreviewInput* input, GCancellable* cancellable, GError** error);
PreviewDoc* c_preview_format_build_file(const gchar* path, const gchar* name, gsize text_limit, gboolean raw,
                                        GCancellable* cancellable, FileKind* kind, GError** error);
PreviewDoc* c_preview_format_hex_dump(const gchar* name, FileKind kind, gint64 size, const guchar* data, gsize len,
                                      const gchar* reason);
gchar* c_preview_format_size(gint64 size);

static gint failures;
static glong compared, docs, errors, spans;
static GRand* rnd;

#define RND(n) g_rand_int_range(rnd, 0, (n))
#define PICK(a) (a)[RND(G_N_ELEMENTS(a))]

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 6) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        printf("DIFF %s %s at %zu\n  C:    %.900s\n  Rust: %.900s\n", what, ctx, i, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* doc_dump(PreviewDoc* doc, GError* error) {
    if (doc == NULL) {
        errors++;
        gchar* s = error ? g_strdup_printf("NULL %s %d %s", g_quark_to_string(error->domain), error->code, error->message)
                         : g_strdup("NULL -");
        g_clear_error(&error);
        return s;
    }
    docs++;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "fmt%d #%d mono%d wrap%d lw%d end%d pages%u paged%d drawn%u parts%u zoom%g err%s\n",
                           doc->format, doc->n_chars, doc->monospace, doc->wrap, doc->label_width, doc->scroll_to_end,
                           doc->pages, doc->paged, doc->parts_drawn, doc->parts, doc->image_zoom,
                           error ? error->message : "-");
    g_clear_error(&error);
    g_string_append_len(s, doc->text->str, (gssize)doc->text->len);
    for (guint i = 0; i < doc->spans->len; i++) {
        const PreviewSpan* sp = &g_array_index(doc->spans, PreviewSpan, i);
        spans++;
        g_string_append_printf(s, "\n[%d,%d) %d %s", sp->start, sp->end, sp->style, sp->arg ? sp->arg : "-");
    }
    for (guint i = 0; i < doc->images->len; i++) {
        const PreviewImage* im = &g_array_index(doc->images, PreviewImage, i);
        g_string_append_printf(s, "\nimg %d %d %dx%d %u", im->offset, im->max_width, im->width, im->height,
                               im->data ? g_bytes_hash(im->data) : 0u);
    }
    for (guint i = 0; doc->folds != NULL && i < doc->folds->len; i++) {
        const PreviewFoldPoint* f = &g_array_index(doc->folds, PreviewFoldPoint, i);
        g_string_append_printf(s, "\nfold %d %d %s %d", f->start, f->end, f->id ? f->id : "-", f->folded);
    }
    for (guint i = 0; doc->paths != NULL && i < doc->paths->len; i++) {
        const PreviewPathPoint* p = &g_array_index(doc->paths, PreviewPathPoint, i);
        g_string_append_printf(s, "\npath %d %s", p->start, p->path ? p->path : "-");
    }
    for (guint i = 0; doc->font_files != NULL && i < doc->font_files->len; i++) {
        g_string_append_printf(s, "\nfont %s", (const gchar*)g_ptr_array_index(doc->font_files, i));
    }
    preview_doc_free(doc);
    return g_string_free(s, FALSE);
}

/* --- Random files --- */

static const gchar* const WORDS[] = {"alpha", "beta", "Gamma", "δέλτα", "naïve", "x", "", "42", "-7.5", "1e3",
                                     "true", "null", "a,b", "\"q\"", "tab\there", "line\nbreak", "€", "\xff\xfe"};

static void put(const gchar* dir, const gchar* name, const gchar* data, gssize len) {
    gchar* path = g_build_filename(dir, name, NULL);
    g_file_set_contents(path, data, len, NULL);
    g_free(path);
}

static void gen_csv(const gchar* dir, gint n) {
    static const gchar SEPS[] = {',', ';', '\t', '|'};
    GString* s = g_string_new(NULL);
    gchar sep = PICK(SEPS);
    gint rows = RND(4) == 0 ? RND(1300) : RND(40), cols = RND(5) == 0 ? 95 + RND(25) : 1 + RND(8);
    for (gint r = 0; r < rows; r++) {
        gint c_n = RND(6) == 0 ? 1 + RND(cols) : cols;
        for (gint c = 0; c < c_n; c++) {
            if (c > 0) g_string_append_c(s, sep);
            const gchar* w = r == 0 && RND(2) ? "Name" : PICK(WORDS);
            if (RND(4) == 0) g_string_append_printf(s, "\"%s\"", w);
            else if (RND(3) == 0) g_string_append_printf(s, "%d", RND(100000) - 500);
            else g_string_append(s, w);
        }
        g_string_append(s, RND(10) == 0 ? "\r\n" : "\n");
    }
    gchar* name = g_strdup_printf("table%d.%s", n, sep == '\t' ? "tsv" : "csv");
    put(dir, name, s->str, (gssize)s->len);
    g_free(name);
    g_string_free(s, TRUE);
}

static GString* gen_log_text(gint lines) {
    static const gchar* const LEVELS[] = {"ERROR", "WARN", "WARNING", "INFO", "DEBUG", "error:", "warning:", "fatal",
                                          "", "E", "[err]", "Exception"};
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < lines; i++) {
        if (RND(3)) g_string_append_printf(s, "2026-%02d-%02d %02d:%02d:%02d ", 1 + RND(12), 1 + RND(28), RND(24),
                                           RND(60), RND(60));
        g_string_append_printf(s, "%s %s %s %d\n", PICK(LEVELS), PICK(WORDS), PICK(WORDS), RND(1000));
    }
    return s;
}

static void gen_gz(const gchar* dir, const gchar* name, const gchar* inner, const gchar* data, gsize len) {
    GZlibCompressor* z = g_zlib_compressor_new(G_ZLIB_COMPRESSOR_FORMAT_GZIP, -1);
    if (inner != NULL) {
        GFileInfo* info = g_file_info_new();
        g_file_info_set_name(info, inner);
        g_zlib_compressor_set_file_info(z, info);
        g_object_unref(info);
    }
    GOutputStream* mem = g_memory_output_stream_new_resizable();
    GOutputStream* out = g_converter_output_stream_new(mem, G_CONVERTER(z));
    g_output_stream_write_all(out, data, len, NULL, NULL, NULL);
    g_output_stream_close(out, NULL, NULL);
    put(dir, name, g_memory_output_stream_get_data(G_MEMORY_OUTPUT_STREAM(mem)),
        (gssize)g_memory_output_stream_get_data_size(G_MEMORY_OUTPUT_STREAM(mem)));
    g_object_unref(out);
    g_object_unref(mem);
    g_object_unref(z);
}

static void gen_mbox(const gchar* dir, const gchar* name, gint n) {
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < n; i++) {
        g_string_append_printf(s, "From someone@example.org Mon Jan %2d 10:%02d:00 2026\n", 1 + RND(28), RND(60));
        if (RND(5)) g_string_append_printf(s, "From: %s <p%d@example.org>\n", PICK(WORDS), RND(9));
        if (RND(5)) g_string_append_printf(s, "Subject: %s %s\n", PICK(WORDS), PICK(WORDS));
        if (RND(4)) g_string_append_printf(s, "Date: Mon, %d Jan 2026 10:00:00 +0100\n", 1 + RND(28));
        if (RND(4) == 0) {
            g_string_append(s, "Content-Type: multipart/mixed; boundary=\"b\"\n\n--b\nContent-Type: text/plain\n\n"
                               "body\n--b\nContent-Type: application/octet-stream\nContent-Disposition: attachment; "
                               "filename=\"a.bin\"\n\nxyz\n--b--\n");
        } else {
            g_string_append_printf(s, "\n%s %s\n>From the start\n", PICK(WORDS), PICK(WORDS));
        }
        g_string_append_c(s, '\n');
    }
    put(dir, name, s->str, (gssize)s->len);
    g_string_free(s, TRUE);
}

static void gen_binary(const gchar* dir, const gchar* name, const gchar* magic, gsize magic_len) {
    gsize len = magic_len + (gsize)RND(RND(4) == 0 ? 70000 : 600);
    guchar* data = g_malloc(len + 1);
    memcpy(data, magic, magic_len);
    for (gsize i = magic_len; i < len; i++) data[i] = (guchar)(RND(3) == 0 ? RND(256) : RND(8));
    put(dir, name, (const gchar*)data, (gssize)len);
    g_free(data);
}

static void gen_files(const gchar* dir) {
    for (gint i = 0; i < 8; i++) gen_csv(dir, i);
    for (gint i = 0; i < 4; i++) {
        GString* log = gen_log_text(i == 3 ? 9000 : RND(200));
        gchar* name = g_strdup_printf("app%d.log", i);
        put(dir, name, log->str, (gssize)log->len);
        g_free(name);
        g_string_free(log, TRUE);
    }
    put(dir, "change.diff", "--- a/x.c\n+++ b/x.c\n@@ -1,3 +1,3 @@\n a\n-b\n+c\n d\n", -1);
    put(dir, "nothing.patch", "just some text\nno changes\n", -1);
    put(dir, "data.json", "{\"a\": [1, 2, {\"b\": null, \"c\": \"δ\"}], \"d\": {\"e\": true}}\n", -1);
    put(dir, "broken.json", "{\"a\": [1, 2,\n", -1);
    put(dir, "data.xml", "<?xml version=\"1.0\"?>\n<r a=\"1\"><x>t</x><y/><!-- c --></r>\n", -1);
    put(dir, "data.toml", "[server]\nhost = \"x\"\nport = 80\n[[a]]\nb = [1, 2]\n", -1);
    put(dir, "data.yaml", "a: 1\nb:\n  - x\n  - y: z\nc: |\n  text\n", -1);
    put(dir, "bad.yaml", "a: [1, 2\n  b: :\n", -1);
    put(dir, "cal.ics", "BEGIN:VCALENDAR\nBEGIN:VEVENT\nSUMMARY:Meet\nDTSTART:20261204T100000Z\nEND:VEVENT\n"
                        "END:VCALENDAR\n", -1);
    put(dir, "empty.ics", "nothing\n", -1);
    put(dir, "card.vcf", "BEGIN:VCARD\nFN:Ada\nEMAIL:a@b.c\nEND:VCARD\n", -1);
    put(dir, "app.desktop", "[Desktop Entry]\nName=App\nExec=app %U\nType=Application\n", -1);
    put(dir, "tool.1", ".TH TOOL 1\n.SH NAME\ntool \\- does things\n.SH SYNOPSIS\n.B tool\n[\\fIfile\\fR]\n", -1);
    put(dir, "notman.1", "plain text, not troff\n", -1);
    put(dir, "fr.po", "msgid \"\"\nmsgstr \"Language: fr\\n\"\n\nmsgid \"Open\"\nmsgstr \"Ouvrir\"\n\n#, fuzzy\n"
                      "msgid \"Close\"\nmsgstr \"Fermer\"\n", -1);
    put(dir, "bad.po", "msgid \"unterminated\n", -1);
    put(dir, "nb.ipynb", "{\"cells\": [{\"cell_type\": \"code\", \"source\": [\"print(1)\"], \"outputs\": []},"
                         " {\"cell_type\": \"markdown\", \"source\": \"# T\"}], \"metadata\": {\"kernelspec\":"
                         " {\"display_name\": \"Python 3\"}}, \"nbformat\": 4, \"nbformat_minor\": 5}\n", -1);
    put(dir, "doc.rtf", "{\\rtf1\\ansi{\\fonttbl\\f0 Arial;}\\f0 Hello {\\b bold} world\\par}\n", -1);
    put(dir, "note.eml", "From: a@b.c\nTo: d@e.f\nSubject: Hi\nDate: Mon, 1 Jan 2026 10:00:00 +0000\n\nBody\n", -1);
    put(dir, "Inbox.msf", "// <!-- <mdb:mork:z v=\"1.4\"/> -->\n< <(a=c)> // (f=iso-8859-1)\n", -1);
    put(dir, "a.msf", "// <!-- <mdb:mork:z v=\"1.4\"/> -->\n", -1);
    put(dir, "x16.msf", "// <!-- <mdb:mor", 16);
    put(dir, "empty.txt", "", 0);
    put(dir, "empty.mbox", "", 0);
    gen_mbox(dir, "small.mbox", 1 + RND(30));
    gen_mbox(dir, "big.mbox", 1100);
    /* Gzipped files */
    GString* log = gen_log_text(300);
    gen_gz(dir, "app.log.gz", NULL, log->str, log->len);
    gen_gz(dir, "named.gz", "events.log", log->str, log->len);
    g_string_free(log, TRUE);
    const gchar* json = "{\"k\": [1, 2, 3]}\n";
    gen_gz(dir, "data.json.gz", NULL, json, strlen(json));
    gen_gz(dir, "data.csv.gz", NULL, "a,b\n1,2\n3,4\n", 12);
    gen_gz(dir, "plain.txt.gz", NULL, "hello\nworld\n", 12);
    gen_gz(dir, "nested.tar.gz", NULL, "not a tar", 9);
    gen_gz(dir, "empty.gz", NULL, "", 0);
    gen_gz(dir, ".gz", NULL, "dot", 3);
    guchar bin[3000];
    for (gsize i = 0; i < sizeof bin; i++) bin[i] = (guchar)RND(256);
    gen_gz(dir, "blob.bin.gz", NULL, (const gchar*)bin, sizeof bin);
    gen_gz(dir, "tool.1.gz", NULL, ".TH TOOL 1\n.SH NAME\ntool \\- x\n", 30);
    /* Binary formats behind their magic */
    gen_binary(dir, "A.class", "\xca\xfe\xba\xbe\x00\x00\x00\x34", 8);
    gen_binary(dir, "m.wasm", "\0asm\x01\0\0\0", 8);
    gen_binary(dir, "t.torrent", "d8:announce", 11);
    gen_binary(dir, "c.pyc", "\x55\x0d\x0d\x0a\0\0\0\0", 8);
    gen_binary(dir, "f.tfm", "\0\x12\0\x02", 4);
    gen_binary(dir, "p.pcap", "\xd4\xc3\xb2\xa1\x02\0\x04\0", 8);
    gen_binary(dir, "d.parquet", "PAR1", 4);
    gen_binary(dir, "s.db", "SQLite format 3", 16);
    gen_binary(dir, "f.ttf", "\0\x01\0\0\0\x05", 6);
    gen_binary(dir, "f.woff", "wOFF", 4);
    gen_binary(dir, "e.so", "\x7f" "ELF\x02\x01\x01", 7);
    gen_binary(dir, "k.der", "\x30\x82\x01\x0a", 4);
    gen_binary(dir, "a.zip", "PK\x03\x04", 4);
    gen_binary(dir, "o.doc", "\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1", 8);
    gen_binary(dir, "w.dat", "\x78\x9f\x3e\x22", 4);
    gen_binary(dir, "o.pst", "!BDN", 4);
    gen_binary(dir, "r.bin", "", 0);
    gen_binary(dir, "fr.mo", "\xde\x12\x04\x95", 4);
}

/* --- Inputs --- */

static void collect(GPtrArray* files, const gchar* path) {
    if (g_file_test(path, G_FILE_TEST_IS_DIR)) {
        GDir* dir = g_dir_open(path, 0, NULL);
        if (dir == NULL) return;
        for (const gchar* n; (n = g_dir_read_name(dir)) != NULL;) {
            gchar* child = g_build_filename(path, n, NULL);
            collect(files, child);
            g_free(child);
        }
        g_dir_close(dir);
    } else if (g_file_test(path, G_FILE_TEST_IS_REGULAR)) {
        g_ptr_array_add(files, g_strdup(path));
    }
}

static gint by_name(gconstpointer a, gconstpointer b) { return strcmp(*(gchar* const*)a, *(gchar* const*)b); }

static const gchar* const NAMES[] = {"x.csv", "x.tsv", "x.json", "x.log", "x.gz", "x.eml", "x.mbox", "x.diff",
                                     "x.ics", "x.vcf", "x.desktop", "x.1", "x.po", "x.mo", "x.pem", "x.ipynb",
                                     "x.rtf", "x", "", "Inbox", "x.msf", "x.yaml", "x.toml", "x.xml"};

static void one_input(const gchar* path, const gchar* data, gsize len, GPtrArray* folds) {
    gchar* base = g_path_get_basename(path);
    PreviewInput in = {0};
    in.path = path;
    in.name = RND(5) == 0 ? PICK(NAMES) : base;
    gsize head_len = MIN(len, (gsize)FILE_SNIFF_BYTES);
    if (RND(6) == 0) head_len = (gsize)RND((gint)head_len + 1);
    in.head = (const guchar*)data;
    in.head_len = head_len;
    in.kind = RND(4) == 0 ? (FileKind)RND(FILE_KIND_LAST + 1) : file_kind_detect(in.name, in.head, head_len);
    /* Thunderbird indexes are read by the mail builder */
    if (g_str_has_suffix(path, ".msf") && RND(2)) in.kind = FILE_KIND_MAIL;
    in.size = (gint64)len;
    if (RND(8) == 0) in.size = RND(3) == 0 ? -1 : (gint64)RND(100000000);
    gchar* text = NULL;
    gboolean has_text = RND(4) == 0 ? RND(2) : file_content_is_text(in.head, head_len);
    if (has_text) {
        gsize cut = RND(3) == 0 ? (gsize)RND((gint)MIN(len, (gsize)400000) + 1) : len;
        text = g_utf8_make_valid(data, (gssize)cut);
        in.text = text;
        in.text_len = strlen(text);
        in.text_truncated = cut < len || RND(8) == 0;
    }
    in.page = RND(3) == 0 ? (guint)RND(1200) : (guint)RND(3);
    in.fold = RND(3) == 0 ? g_ptr_array_index(folds, RND((gint)folds->len)) : NULL;
    in.raw = RND(3) == 0;
    static const gdouble ZOOMS[] = {0, 1, 0.5, 2};
    in.zoom = PICK(ZOOMS);
    in.whole = RND(4) == 0;
    gchar* ctx = g_strdup_printf("%s as %s kind %d text %s/%zu%s page %u raw %d", path, in.name, in.kind,
                                 text ? "yes" : "no", in.text_len, in.text_truncated ? " cut" : "", in.page, in.raw);
    same("reads_file", ctx, g_strdup_printf("%d", c_preview_format_reads_file(&in)),
         g_strdup_printf("%d", preview_format_reads_file(&in)));
    GError *ec = NULL, *er = NULL;
    gboolean no_error = RND(10) == 0;
    PreviewDoc* dc = c_preview_format_build(&in, NULL, no_error ? NULL : &ec);
    PreviewDoc* dr = preview_format_build(&in, NULL, no_error ? NULL : &er);
    same("build", ctx, doc_dump(dc, ec), doc_dump(dr, er));
    g_free(ctx);
    g_free(text);
    g_free(base);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <empty dir> <seed> <file or dir>...\n", argv[0]);
        return 2;
    }
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gen_files(argv[1]);
    GPtrArray* files = g_ptr_array_new_with_free_func(g_free);
    collect(files, argv[1]);
    for (gint i = 3; i < argc; i++) collect(files, argv[i]);
    g_ptr_array_sort(files, by_name);
    GPtrArray* folds = g_ptr_array_new_with_free_func((GDestroyNotify)preview_fold_free);
    static const gint LEVELS[] = {PREVIEW_FOLD_AUTO, 1, 2, 3, PREVIEW_FOLD_OPEN};
    for (guint i = 0; i < G_N_ELEMENTS(LEVELS); i++) g_ptr_array_add(folds, preview_fold_new(LEVELS[i]));
    preview_fold_toggle(g_ptr_array_index(folds, 1), "$");
    preview_fold_toggle(g_ptr_array_index(folds, 2), "$.a");

    static const gsize LIMITS[] = {0, 64, 4096, 5000, 65536, 300000};
    for (guint f = 0; f < files->len; f++) {
        const gchar* path = g_ptr_array_index(files, f);
        gchar* base = g_path_get_basename(path);
        /* The file as the viewer reads it */
        for (gint k = 0; k < 2; k++) {
            gsize limit = PICK(LIMITS);
            gboolean raw = RND(3) == 0;
            const gchar* name = RND(6) == 0 ? PICK(NAMES) : base;
            FileKind kc = 99, kr = 99;
            GError *ec = NULL, *er = NULL;
            PreviewDoc* dc = c_preview_format_build_file(path, name, limit, raw, NULL, &kc, &ec);
            PreviewDoc* dr = preview_format_build_file(path, name, limit, raw, NULL, &kr, &er);
            gchar* ctx = g_strdup_printf("%s as %s limit %zu raw %d", path, name, limit, raw);
            same("build_file kind", ctx, g_strdup_printf("%d", kc), g_strdup_printf("%d", kr));
            same("build_file", ctx, doc_dump(dc, ec), doc_dump(dr, er));
            g_free(ctx);
        }
        /* Random inputs on its bytes */
        gchar* data = NULL;
        gsize len = 0;
        if (g_file_get_contents(path, &data, &len, NULL)) {
            for (gint k = 0; k < 4; k++) one_input(path, data, len, folds);
        }
        g_free(data);
        g_free(base);
    }
    GError *ec = NULL, *er = NULL;
    same("missing", "-", doc_dump(c_preview_format_build_file("/nonexistent/x.csv", "x.csv", 0, FALSE, NULL, NULL, &ec), ec),
         doc_dump(preview_format_build_file("/nonexistent/x.csv", "x.csv", 0, FALSE, NULL, NULL, &er), er));

    /* Hex dumps, sizes, registry */
    static const gchar* const REASONS[] = {NULL, "too large", "unreadable"};
    for (gint i = 0; i < 3000; i++) {
        gsize len = (gsize)(RND(3) == 0 ? RND(5000) : RND(80));
        guchar* data = g_malloc(len + 1);
        for (gsize k = 0; k < len; k++) data[k] = (guchar)RND(256);
        FileKind kind = (FileKind)RND(FILE_KIND_LAST + 1);
        gint64 size = RND(3) == 0 ? -1 : (gint64)len + (RND(2) ? RND(100000) : 0);
        const gchar* name = RND(10) == 0 ? NULL : PICK(NAMES);
        const gchar* reason = PICK(REASONS);
        gchar* ctx = g_strdup_printf("hex %zu kind %d size %" G_GINT64_FORMAT, len, kind, size);
        same("hex", ctx, doc_dump(c_preview_format_hex_dump(name, kind, size, data, len, reason), NULL),
             doc_dump(preview_format_hex_dump(name, kind, size, data, len, reason), NULL));
        g_free(ctx);
        g_free(data);
        gint64 n = RND(4) == 0 ? -(gint64)RND(1000) : (gint64)g_rand_int(rnd) * RND(1 << 20);
        same("size", "-", c_preview_format_size(n), preview_format_size(n));
    }
    for (gint k = -2; k <= FILE_KIND_LAST + 2; k++) {
        gchar* ctx = g_strdup_printf("kind %d", k);
        same("registry", ctx, g_strdup_printf("%d %d", c_preview_format_has_builder(k), c_preview_format_has_raw_builder(k)),
             g_strdup_printf("%d %d", preview_format_has_builder(k), preview_format_has_raw_builder(k)));
        g_free(ctx);
    }
    printf("%u files, %ld documents, %ld errors, %ld spans, %ld comparisons, %d differences\n", files->len, docs, errors,
           spans, compared, failures);
    g_ptr_array_unref(folds);
    g_ptr_array_unref(files);
    g_rand_free(rnd);
    return failures != 0;
}

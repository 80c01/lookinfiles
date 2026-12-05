/* Differential test of file_types (tools/rust_difftest.sh
 * src/core/file_types.c): the old C (c_*) and the Rust classify the same
 * names and contents.
 *
 * Names: every extension the module knows (random case, with dots before,
 * in folders), manual page sections ("ls.1", "x.3pm.gz", "a.10", "b.1abcd"),
 * rotated logs, the special names (Cargo.lock, .clang-format,
 * winmail.dat...) bare and in a folder, dot-files, a trailing dot, "",
 * NULL. Contents: every magic number of the module (whole, cut short, at
 * the right lengths and one byte short, with random tails), ZIP heads
 * naming office and e-book parts, text heads (XML, YAML, SVG with
 * declarations, comments and doctypes, HTML, certificates, RTF, calendars,
 * vCards, desktop entries, notebooks, roff, diffs, mails and mboxes, JSON),
 * after blanks and a byte order mark, UTF-16 with and without a mark,
 * text with NUL bytes around an SVG head, invalid and cut UTF-8, control characters, NUL bytes, random bytes, empty
 * and NULL. Compared: every function of the header for every name and
 * content (labels and family names as strings), and file_kind_of_path() on
 * files written with the content (shorter and longer than
 * FILE_SNIFF_BYTES), a folder, a missing path and NULL.
 *
 * usage: run <rounds> <seed> <work dir> */
#include "core/file_types.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

const gchar* c_file_extension(const gchar* name);
gboolean c_is_markdown_file(const gchar* name);
gboolean c_is_html_file(const gchar* name);
gboolean c_is_org_file(const gchar* name);
gboolean c_is_image_file(const gchar* name);
gboolean c_is_pdf_file(const gchar* name);
gboolean c_is_postscript_file(const gchar* name);
gboolean c_is_dvi_file(const gchar* name);
gboolean c_head_is_postscript(const guchar* head, gsize len);
gboolean c_head_is_dvi(const gchar* name, const guchar* head, gsize len);
gboolean c_is_video_file(const gchar* name);
gboolean c_is_audio_file(const gchar* name);
gboolean c_is_raw_photo_file(const gchar* name);
gboolean c_is_word_document_file(const gchar* name);
gboolean c_is_renderable_file(const gchar* name);
FileKind c_file_kind_from_name(const gchar* name);
FileKind c_file_kind_detect(const gchar* name, const guchar* head, gsize len);
FileKind c_file_kind_of_path(const gchar* path, const gchar* name);
gboolean c_file_kind_is_media(FileKind kind);
gboolean c_file_kind_is_renderable(FileKind kind);
gboolean c_file_kind_is_text(FileKind kind);
gboolean c_file_content_is_text(const guchar* head, gsize len);
const gchar* c_file_kind_label(FileKind kind);
FileFamily c_file_family_of_kind(FileKind kind);
FileFamily c_file_family_from_name(const gchar* name);
const gchar* c_file_family_name(FileFamily family);

static GRand* rnd;
static guint64 comparisons, differences;
static guint seen[FILE_KIND_LAST + 1]; /* kinds detected (DIFF_VERBOSE) */

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static const gchar* const EXTS[] = {
    "md", "markdown", "mdown", "mkd", "mkdn", "html", "htm", "xhtml", "shtml", "org", "org_archive", "cr2", "nef", "nrw",
    "arw", "srf", "sr2", "dng", "orf", "rw2", "pef", "srw", "raf", "3fr", "erf", "kdc", "mos", "iiq", "png", "jpg",
    "jpeg", "gif", "svg", "svgz", "bmp", "ico", "webp", "tiff", "tif", "pnm", "pbm", "pgm", "ppm", "xpm", "xbm", "tga",
    "icns", "cur", "heic", "heif", "avif", "jxl", "pdf", "ps", "eps", "epsf", "epsi", "dvi", "docx", "docm", "dotx",
    "dotm", "mp4", "m4v", "mkv", "webm", "mov", "qt", "avi", "flv", "wmv", "asf", "ogv", "ts", "mts", "m2ts", "3gp", "vob",
    "mpg", "mpeg", "mp3", "wav", "wave", "ogg", "oga", "opus", "flac", "aac", "m4a", "wma", "aiff", "aif", "alac", "mid",
    "midi", "odt", "ott", "xlsx", "xlsm", "xltx", "xltm", "ods", "ots", "pptx", "pptm", "ppsx", "potx", "odp", "otp",
    "epub", "zip", "jar", "war", "ear", "apk", "aar", "whl", "nupkg", "vsix", "xpi", "cbz", "tar", "tgz", "gz", "tbz",
    "tbz2", "bz2", "xz", "txz", "lz", "lzma", "zst", "tzst", "7z", "rar", "cbr", "deb", "a", "iso", "cpio", "rpm", "cab",
    "lzh", "lha", "xar", "lz4", "Z", "z", "ttf", "otf", "ttc", "otc", "woff", "woff2", "sqlite", "sqlite3", "db", "db3",
    "gpkg", "mbtiles", "pem", "crt", "cer", "der", "csr", "key", "csv", "tsv", "tab", "psv", "json", "jsonl", "ndjson",
    "geojson", "jsonc", "json5", "webmanifest", "har", "xml", "xsd", "xsl", "xslt", "wsdl", "xaml", "csproj", "vbproj",
    "fsproj", "vcxproj", "props", "targets", "nuspec", "resx", "plist", "gpx", "kml", "rss", "atom", "opml", "xlf",
    "xliff", "glade", "xib", "storyboard", "rdf", "xspf", "xul", "musicxml", "fodt", "fods", "fodp", "toml", "yaml",
    "yml", "cff", "ipynb", "diff", "patch", "rej", "log", "ics", "ical", "ifb", "vcs", "vcf", "vcard", "desktop", "rtf",
    "eml", "emlx", "mbox", "mbx", "msf", "msg", "pst", "ost", "dbx", "doc", "dot", "xls", "xlt", "ppt", "pps", "po",
    "pot", "mo", "gmo", "class", "wasm", "torrent", "pyc", "pyo", "tfm", "vf", "ofm", "pfb", "pcap", "pcapng", "cap",
    "parquet", "parq", "pqt", "c", "txt", "", "1", "3pm", "1ssl", "8", "10", "1abcd", "1abc", "0", "9x", "dat", "lock" };

static const gchar* const SPECIAL[] = { "Cargo.lock", "poetry.lock", "uv.lock", "pdm.lock", "Pipfile", ".clang-format",
                                        ".clang-tidy", ".yamllint", "winmail.dat", "WINMAIL.DAT", "cargo.lock", "syslog.log.1",
                                        "app.log.2.gz", "a.log.x", "x.log.", "ls.1.gz", "x.3pm.bz2", "y.1.xz", "z.8.zst",
                                        "w.x.gz", ".log.5", "a.", ".", "..", "", ".bashrc", "a/.md", "dir.md/file",
                                        "dir/Cargo.lock", "dir/", "dir//", "/", "README" };

static gchar* random_name(void) {
    if (pick(8) == 0) return pick(4) == 0 ? NULL : g_strdup(SPECIAL[pick(G_N_ELEMENTS(SPECIAL))]);
    GString* s = g_string_new(NULL);
    if (pick(4) == 0) g_string_append(s, pick(2) ? "dir/" : "a.b/");
    if (pick(6) == 0) g_string_append_c(s, '.');
    g_string_append(s, pick(2) ? "file" : "x.y");
    if (pick(5) > 0) {
        gchar* ext = g_strdup(EXTS[pick(G_N_ELEMENTS(EXTS))]);
        for (gchar* p = ext; *p; p++) {
            if (pick(4) == 0) *p = g_ascii_toupper(*p);
        }
        g_string_append_printf(s, ".%s", ext);
        g_free(ext);
    }
    if (pick(10) == 0) g_string_append(s, pick(2) ? ".gz" : ".log.3");
    return g_string_free(s, FALSE);
}

typedef struct {
    const gchar* bytes;
    gsize len;
    gsize off;
} Magic;

#define M(s) { s, sizeof(s) - 1, 0 }
#define MO(o, s) { s, sizeof(s) - 1, o }
static const Magic MAGICS[] = {
    M("\x89PNG\r\n\x1a\n"), M("\xFF\xD8\xFF"), M("GIF87a"), M("GIF89a"), M("RIFF"), MO(8, "WEBP"), M("II*\0"),
    M("MM\0*"), M("\0\0\1\0\1\0"), M("\0\0\2\0\0\0"), M("\0\0\1\0"), M("icns"), M("\x1F\x8B"), MO(4, "ftyp"),
    MO(8, "avif"), MO(8, "avis"), MO(8, "heic"), MO(8, "mif1"), M("\xFF\x0A"), M("\0\0\0\x0CJXL "), M("FUJIFILMCCD-RAW"),
    M("IIRO"), M("IIU\0"), M("\x7F" "ELF"), M("%PDF-"), M("%!PS"), M("\xC5\xD0\xD3\xC6"), M("\xF7\x02"), M("PK\x03\x04"),
    M("PK\x05\x06"), M("SQLite format 3"), M("\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1"), M("\x78\x9F\x3E\x22"), M("!BDN"),
    M("\xCF\xAD\x12\xFE"), M("\xDE\x12\x04\x95"), M("\x95\x04\x12\xDE"), M("\xCA\xFE\xBA\xBE\0\0\0\x34"),
    M("\xCA\xFE\xBA\xBE\0\1\0\x2C"), M("\xCA\xFE\xBA\xBE\0\0\0\x2D"), M("\xCA\xFE\xBA\xBE"), M("\0asm\1\0\0\0"), M("\0asm"), M("d8:announce"), M("d4:info"),
    M("d3:abc"), M("\xA1\xB2\xC3\xD4"), M("\xD4\xC3\xB2\xA1"), M("\xA1\xB2\x3C\x4D"), M("\x4D\x3C\xB2\xA1"),
    M("\x0A\x0D\x0D\x0A\0\0\0\0\0\0\0\0"), M("\x0A\x0D\x0D\x0A"), M("PAR1"), M("PARE"), M("\x55\x0D\r\n"),
    M("\xBB\x0B\r\n"), M("\x03\xF3\r\n"), M("\xA0\x0F\r\n"), M("\x03\xF3\r"), M("\x80\x01\0\0\0\0"), M("\x80\x01"),
    M("\xF7\xCA\0\0\0\0\0\0\0\0\0"), M("\xF7\xCA"), M("\0\x20\0\x02\0\x20\0\x7F"), M("\x01\0\0\x02\0\x20\0\x10"), M("\0\x20\0\x02\0\x21\0\x20"), M("\0\x08\0\x02\0\x21\0\x20"),
    M("OTTO"), M("ttcf"), M("wOFF"), M("wOF2"), M("\0\1\0\0"), M("true"), MO(257, "ustar"), M("\xFD" "7zXZ"),
    M("\x28\xB5\x2F\xFD"), M("7z\xBC\xAF\x27\x1C"), M("Rar!\x1A\x07"), M("LZIP"), M("!<arch>\n"), M("\xED\xAB\xEE\xDB"),
    M("MSCF\0\0\0\0"), M("\x04\x22\x4D\x18"), M("BZh9"), M("BZh0"), M("BZh"), M("fLaC"), M("ID3"), M("MThd"), MO(8, "WAVE"),
    M("FORM"), MO(8, "AIFF"), MO(8, "AIFC"), MO(8, "M4A "), MO(8, "M4B "), MO(8, "M4P "), MO(8, "F4A "), MO(8, "AVI "),
    M("FLV\x01"), M("\0\0\x01\xBA"), M("\0\0\x01\xB3"), M("OggS"), M("\x1A\x45\xDF\xA3"),
    M("\x30\x26\xB2\x75\x8E\x66\xCF\x11"), M("\x30\x82"), M("\x47"), M("\xFF\xFB"), M("\xFF\xF1"), M("BM"),
    M("\xFF\xFE"), M("\xFE\xFF"), M("\xEF\xBB\xBF"),
};

static const gchar* const TEXTS[] = {
    "<?xml version=\"1.0\"?>\n<root/>", "<?xml\tversion", "<?xml?>", "%YAML 1.2\n---\n", "-----BEGIN CERTIFICATE-----\n",
    "{\\rtf1\\ansi", "BEGIN:VCALENDAR\r\nVERSION:2.0", "begin:vcalendar", "BEGIN:VCARD\nFN:x", "BEGIN:VCAR",
    "[Desktop Entry]\nName=x", "# c\n[Desktop Entry]", "x [Desktop Entry]", "{\n \"cells\": []}", ".TH LS 1\n",
    ".\\\" comment\n", "'\\\" t\n", "text\n.TH X 1", "diff --git a/x b/x\n", "diff -u a b\n",
    "From 1234 Mon Sep 17 00:00:00 2001\nFrom: a\n", "--- a\n+++ b\n@@", "--- a\n", "Index: x\n=====\n",
    "From: a@b\nTo: c@d\nSubject: s\n\nbody", "From a@b Sat Jan 1\nFrom: a\nDate: x\n\n", "12\nFrom: a\nTo: b\n\n",
    "Received: x\n  continued\nMessage-ID: y\r\n\r\n", "From: a\nBad Header: b\n", ": x\n", "From: a\n",
    "{\"a\": 1}", "{ }", "[ {\"a\":1} ]", "[1, 2]", "[]", "{x}", "<svg xmlns=\"x\">", "<?xml version=\"1.0\"?>\n<!-- c -->\n"
    "<!DOCTYPE svg>\n<svg\n>", "<svg>", "<svgx>", "<!-- unclosed", "<?xml version='1.0'?><html>", "<!DOCTYPE html>",
    "<!doctype HTML><p>", "<html lang=en>", "<HTML>", "<htm", "<p>fragment</p>", "/* XPM */\nstatic", "#define x_width 8",
    "P1\n2 2\n", "P3 1 1", "P4\n", "# Title\n\ntext", "* org heading", "a,b,c\n1,2,3\n", "plain text\n",
    "héllo wörld ☃", "\t\n  \r\n", "key = \"value\"\n", "x: 1\ny: 2\n", "msgid \"\"\nmsgstr \"\"\n", "2026-01-01 ERROR x\n",
};

/* A random content: a magic number, a text head or bytes; NULL allowed */
static guint8* random_head(gsize* out_len, gboolean* null_head) {
    *null_head = pick(30) == 0;
    gsize cap = pick(6) == 0 ? 5000 : 600;
    guint8* buf = g_malloc0(cap + 1);
    gsize len = 0;
    gint w = pick(10);
    if (w < 5) {
        /* one or two magic numbers at their offsets */
        for (gint k = pick(3) == 0 ? 2 : 1; k > 0; k--) {
            const Magic* m = &MAGICS[pick(G_N_ELEMENTS(MAGICS))];
            if (m->off + m->len <= cap) {
                memcpy(buf + m->off, m->bytes, m->len);
                len = MAX(len, m->off + m->len);
            }
        }
        if (pick(2)) { /* the ZIP parts */
            static const gchar* const PARTS[] = { "application/epub+zip", "APPLICATION/VND.OASIS.OPENDOCUMENT.TEXT",
                                                  "application/vnd.oasis.opendocument.spreadsheet",
                                                  "application/vnd.oasis.opendocument.presentation", "[Content_Types].xml",
                                                  "word/document.xml", "word/", "xl/workbook.xml", "xl/", "ppt/",
                                                  "ppt/presentation.xml", "theora", "\x01video", "8:announce", "4:info" };
            const gchar* part = PARTS[pick(G_N_ELEMENTS(PARTS))];
            gsize at = 30 + (gsize)pick(100);
            if (pick(2)) {
                memcpy(buf, "PK\x03\x04", 4);
                len = MAX(len, 4);
            }
            if (at + strlen(part) <= cap) {
                memcpy(buf + at, part, strlen(part));
                len = MAX(len, at + strlen(part));
            }
        }
    } else if (w < 9) {
        gsize at = 0;
        if (pick(4) == 0) {
            memcpy(buf, "\xEF\xBB\xBF", 3);
            at = 3;
        }
        while (pick(3) == 0 && at < 20) buf[at++] = " \t\n\r\f\v"[pick(6)];
        const gchar* t = TEXTS[pick(G_N_ELEMENTS(TEXTS))];
        gsize n = MIN(strlen(t), cap - at);
        memcpy(buf + at, t, n);
        len = at + n;
        if (pick(5) == 0) { /* UTF-16 */
            gsize l2 = MIN(len * 2, cap);
            guint8* u = g_malloc0(cap + 1);
            gboolean be = pick(2);
            for (gsize i = 0; i * 2 + 1 < l2; i++) u[i * 2 + (be ? 1 : 0)] = buf[i];
            if (pick(2)) memcpy(u, be ? "\xFE\xFF" : "\xFF\xFE", 2);
            memcpy(buf, u, cap);
            g_free(u);
            len = l2;
        }
    }
    if (w == 9) { /* text with NUL bytes (UTF-16 without a mark) around an XML head */
        static const gchar* const PRE[] = { "<?", "<!--", "<!", "<?x?>", "" };
        const gchar* pre = PRE[pick(G_N_ELEMENTS(PRE))];
        len = strlen(pre);
        memcpy(buf, pre, len);
        if (len % 2 == 1) buf[len++] = ' ';
        for (gint i = 8 + pick(40); i > 0; i--) {
            buf[len++] = (guint8)('a' + pick(26));
            buf[len++] = 0;
        }
        static const gchar* const POST[] = { "?><svg>", "--><svg ", "><svg>", "?>", "<svg>" };
        const gchar* post = POST[pick(G_N_ELEMENTS(POST))];
        memcpy(buf + len, post, strlen(post));
        len += strlen(post);
    }
    /* A random tail: text, controls, invalid UTF-8, NUL, anything */
    gint tail = pick(6);
    gsize extra = tail == 0 ? 0 : (gsize)pick(60);
    if (pick(8) == 0) extra = cap - len;
    for (gsize i = 0; i < extra && len < cap; i++) {
        switch (tail) {
        case 1: buf[len++] = (guint8)(' ' + pick(95)); break;
        case 2: buf[len++] = (guint8)pick(32); break;
        case 3: buf[len++] = (guint8)(0x80 + pick(128)); break;
        case 4: buf[len++] = pick(10) == 0 ? 0 : (guint8)('a' + pick(26)); break;
        default: buf[len++] = (guint8)pick(256); break;
        }
    }
    if (pick(6) == 0 && len > 0) len = (gsize)pick((gint)len + 1); /* cut */
    if (pick(10) == 0 && len >= 376) buf[0] = buf[188] = buf[376] = 0x47;
    *out_len = len;
    return buf;
}

static void cmp_int(const gchar* what, gint a, gint b, const gchar* name) {
    comparisons++;
    if (a != b) {
        differences++;
        if (differences <= 20) printf("DIFF %s [%s]: C %d, Rust %d\n", what, name ? name : "NULL", a, b);
    }
}

static void cmp_str(const gchar* what, const gchar* a, const gchar* b, const gchar* name) {
    comparisons++;
    if (g_strcmp0(a, b) != 0) {
        differences++;
        if (differences <= 20) printf("DIFF %s [%s]: C %s, Rust %s\n", what, name ? name : "NULL", a ? a : "NULL", b ? b : "NULL");
    }
}

static void names_round(void) {
    gchar* name = random_name();
    const gchar* ea = c_file_extension(name);
    const gchar* eb = file_extension(name);
    cmp_str("extension", ea, eb, name);
    if (name != NULL) { /* a pointer into name, or a static "" */
        gsize n = strlen(name);
        gint at_a = ea >= name && ea <= name + n ? (gint)(ea - name) : -1;
        gint at_b = eb >= name && eb <= name + n ? (gint)(eb - name) : -1;
        cmp_int("extension at", at_a, at_b, name);
    }
    cmp_int("markdown", c_is_markdown_file(name), is_markdown_file(name), name);
    cmp_int("html", c_is_html_file(name), is_html_file(name), name);
    cmp_int("org", c_is_org_file(name), is_org_file(name), name);
    cmp_int("image", c_is_image_file(name), is_image_file(name), name);
    cmp_int("pdf", c_is_pdf_file(name), is_pdf_file(name), name);
    cmp_int("ps", c_is_postscript_file(name), is_postscript_file(name), name);
    cmp_int("dvi", c_is_dvi_file(name), is_dvi_file(name), name);
    cmp_int("video", c_is_video_file(name), is_video_file(name), name);
    cmp_int("audio", c_is_audio_file(name), is_audio_file(name), name);
    cmp_int("raw", c_is_raw_photo_file(name), is_raw_photo_file(name), name);
    cmp_int("word", c_is_word_document_file(name), is_word_document_file(name), name);
    cmp_int("renderable", c_is_renderable_file(name), is_renderable_file(name), name);
    cmp_int("from_name", c_file_kind_from_name(name), file_kind_from_name(name), name);
    cmp_int("family_from_name", c_file_family_from_name(name), file_family_from_name(name), name);
    g_free(name);
}

static void content_round(const gchar* work) {
    gchar* name = random_name();
    gsize len = 0;
    gboolean null_head = FALSE;
    guint8* head = random_head(&len, &null_head);
    const guint8* h = null_head ? NULL : head;
    FileKind kind = c_file_kind_detect(name, h, len);
    if (kind <= FILE_KIND_LAST) seen[kind]++;
    cmp_int("detect", kind, file_kind_detect(name, h, len), name);
    cmp_int("is_text", c_file_content_is_text(h, len), file_content_is_text(h, len), name);
    cmp_int("head_ps", c_head_is_postscript(h, len), head_is_postscript(h, len), name);
    cmp_int("head_dvi", c_head_is_dvi(name, h, len), head_is_dvi(name, h, len), name);
    if (pick(4) == 0) {
        gchar* path = g_build_filename(work, "f", NULL);
        gint w = pick(10);
        const gchar* p = path;
        if (w == 0) {
            p = work; /* a folder */
        } else if (w == 1) {
            p = "/nonexistent/x";
        } else if (w == 2) {
            p = NULL;
        } else {
            g_file_set_contents(path, (const gchar*)head, (gssize)len, NULL);
        }
        cmp_int("of_path", c_file_kind_of_path(p, name), file_kind_of_path(p, name), name);
        g_free(path);
    }
    g_free(head);
    g_free(name);
}

static void kinds(void) {
    for (gint k = -3; k <= FILE_KIND_LAST + 3; k++) {
        cmp_int("is_media", c_file_kind_is_media((FileKind)k), file_kind_is_media((FileKind)k), "kind");
        cmp_int("is_renderable", c_file_kind_is_renderable((FileKind)k), file_kind_is_renderable((FileKind)k), "kind");
        cmp_int("kind_is_text", c_file_kind_is_text((FileKind)k), file_kind_is_text((FileKind)k), "kind");
        cmp_str("label", c_file_kind_label((FileKind)k), file_kind_label((FileKind)k), "kind");
        cmp_int("family", c_file_family_of_kind((FileKind)k), file_family_of_kind((FileKind)k), "kind");
    }
    for (gint f = -2; f <= FILE_FAMILY_COUNT + 2; f++) {
        cmp_str("family_name", c_file_family_name((FileFamily)f), file_family_name((FileFamily)f), "family");
    }
}

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rounds> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    g_mkdir_with_parents(argv[3], 0755);
    kinds();
    for (gint round = 0; round < rounds; round++) {
        names_round();
        content_round(argv[3]);
    }
    if (g_getenv("DIFF_VERBOSE") != NULL) {
        for (gint k = 0; k <= FILE_KIND_LAST; k++) printf("kind %d (%s): %u\n", k, c_file_kind_label((FileKind)k), seen[k]);
    }
    printf("%d rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds, comparisons,
           differences);
    return differences == 0 ? 0 : 1;
}

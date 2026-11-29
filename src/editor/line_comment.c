/* Comments of source files (see line_comment.h) */
#include "editor/line_comment.h"

#include <string.h>

typedef struct {
    const gchar* const* exts; /* lowercase extensions, NULL-terminated */
    LineCommentSyntax syntax;
} Family;

static const gchar* const SLASH_EXTS[] = {
    "c", "h", "cc", "cpp", "cxx", "c++", "hpp", "hh", "hxx", "h++", "ino", "m", "mm", "java", "js", "mjs", "cjs",
    "jsx", "ts", "mts", "cts", "tsx", "go", "rs", "swift", "kt", "kts", "scala", "sc", "dart", "cs", "php", "groovy",
    "gradle", "v", "zig", "proto", "jsonc", "json5", "scss", "less", "glsl", "vert", "frag", "hlsl", "d", "sol",
    "fs", "fsx", "hx", "vala", "qml", "odin", NULL,
};
static const gchar* const HASH_EXTS[] = {
    "py", "pyw", "pyi", "sh", "bash", "zsh", "fish", "ksh", "rb", "pl", "pm", "r", "yaml", "yml", "toml", "conf",
    "cfg", "mk", "mak", "cmake", "nix", "tcl", "ps1", "psm1", "jl", "ex", "exs", "awk", "coffee", "cr", "nim",
    "gitignore", "gitattributes", "dockerignore", "properties", "desktop", "service", "env", "tf", "hcl", "rake",
    "gemspec", "pyx", "bzl", "star", "mojo", NULL,
};
static const gchar* const DASH_EXTS[] = { "sql", "lua", "hs", "lhs", "elm", "ada", "adb", "ads", "vhd", "vhdl",
                                          "purs", "agda", "idr", NULL };
static const gchar* const SEMI_EXTS[] = { "lisp", "lsp", "el", "clj", "cljs", "cljc", "edn", "scm", "ss", "rkt",
                                          "asm", "s", "ini", "reg", "fnl", NULL };
static const gchar* const PERCENT_EXTS[] = { "tex", "sty", "cls", "ltx", "dtx", "bib", "erl", "hrl", NULL };
static const gchar* const QUOTE_EXTS[] = { "vim", NULL };
static const gchar* const BANG_EXTS[] = { "f90", "f95", "f03", "f08", NULL };
static const gchar* const APOS_EXTS[] = { "vb", "bas", "vbs", NULL };
static const gchar* const XML_EXTS[] = { "html", "htm", "xhtml", "xml", "svg", "xsl", "xslt", "md", "markdown",
                                         "vue", "svelte", "plist", "xaml", "csproj", "ui", NULL };
static const gchar* const CSS_EXTS[] = { "css", NULL };

static const Family FAMILIES[] = {
    { SLASH_EXTS, { "//", NULL, NULL } },
    { HASH_EXTS, { "#", NULL, NULL } },
    { DASH_EXTS, { "--", NULL, NULL } },
    { SEMI_EXTS, { ";", NULL, NULL } },
    { PERCENT_EXTS, { "%", NULL, NULL } },
    { QUOTE_EXTS, { "\"", NULL, NULL } },
    { BANG_EXTS, { "!", NULL, NULL } },
    { APOS_EXTS, { "'", NULL, NULL } },
    { XML_EXTS, { NULL, "<!--", "-->" } },
    { CSS_EXTS, { NULL, "/*", "*/" } },
};

/* Files known by their whole name, with a '#' comment */
static const gchar* const HASH_NAMES[] = {
    "makefile", "gnumakefile", "cmakelists.txt", "dockerfile", "containerfile", "pkgbuild", "rakefile", "gemfile",
    "vagrantfile", "justfile", ".bashrc", ".bash_profile", ".zshrc", ".profile", ".gitignore", ".gitconfig",
    "build", "workspace", NULL,
};

gboolean line_comment_syntax(const gchar* name, LineCommentSyntax* out) {
    if (name == NULL || out == NULL) return FALSE;
    gchar* base = g_path_get_basename(name);
    gchar* lower = g_ascii_strdown(base, -1);
    g_free(base);
    gboolean found = FALSE;
    if (g_strcmp0(lower, ".vimrc") == 0 || g_strcmp0(lower, "_vimrc") == 0) {
        *out = (LineCommentSyntax){ "\"", NULL, NULL };
        found = TRUE;
    }
    for (gint i = 0; !found && HASH_NAMES[i] != NULL; i++) {
        if (strcmp(lower, HASH_NAMES[i]) == 0) {
            *out = (LineCommentSyntax){ "#", NULL, NULL };
            found = TRUE;
        }
    }
    const gchar* dot = strrchr(lower, '.');
    const gchar* ext = dot != NULL ? dot + 1 : NULL;
    for (gsize f = 0; !found && ext != NULL && f < G_N_ELEMENTS(FAMILIES); f++) {
        for (gint i = 0; FAMILIES[f].exts[i] != NULL; i++) {
            if (strcmp(ext, FAMILIES[f].exts[i]) == 0) {
                *out = FAMILIES[f].syntax;
                found = TRUE;
                break;
            }
        }
    }
    g_free(lower);
    return found;
}

static gsize indent_of(const gchar* line) {
    gsize n = 0;
    while (line[n] == ' ' || line[n] == '\t') n++;
    return n;
}

static gboolean is_blank(const gchar* line) {
    return line[indent_of(line)] == '\0';
}

/* The length of line without its trailing blanks */
static gsize trimmed_len(const gchar* line) {
    gsize len = strlen(line);
    while (len > 0 && (line[len - 1] == ' ' || line[len - 1] == '\t' || line[len - 1] == '\r')) len--;
    return len;
}

static gboolean is_commented(const gchar* line, const LineCommentSyntax* s) {
    const gchar* p = line + indent_of(line);
    if (s->line != NULL) return g_str_has_prefix(p, s->line);
    gsize len = trimmed_len(line);
    gsize close = strlen(s->close);
    return g_str_has_prefix(p, s->open) && (gsize)(p - line) + strlen(s->open) + close <= len &&
           strncmp(line + len - close, s->close, close) == 0;
}

static void uncomment(GString* out, const gchar* line, const LineCommentSyntax* s) {
    gsize indent = indent_of(line);
    g_string_append_len(out, line, (gssize)indent);
    const gchar* p = line + indent;
    if (s->line != NULL) {
        p += strlen(s->line);
        if (*p == ' ') p++;
        g_string_append(out, p);
        return;
    }
    p += strlen(s->open);
    if (*p == ' ') p++;
    gsize len = trimmed_len(line);
    const gchar* end = line + len - strlen(s->close);
    if (end > p && end[-1] == ' ') end--;
    if (end > p) g_string_append_len(out, p, end - p);
    g_string_append(out, line + len); /* the trailing blanks, as they were */
}

static void comment(GString* out, const gchar* line, gsize at, const LineCommentSyntax* s) {
    g_string_append_len(out, line, (gssize)at);
    if (s->line != NULL) {
        g_string_append(out, s->line);
        g_string_append_c(out, ' ');
        g_string_append(out, line + at);
        return;
    }
    gsize len = trimmed_len(line);
    g_string_append(out, s->open);
    g_string_append_c(out, ' ');
    g_string_append_len(out, line + at, (gssize)(len - at));
    g_string_append_c(out, ' ');
    g_string_append(out, s->close);
}

gchar* line_comment_toggle(const gchar* text, const LineCommentSyntax* syntax) {
    if (text == NULL) return g_strdup("");
    if (syntax == NULL || (syntax->line == NULL && (syntax->open == NULL || syntax->close == NULL))) {
        return g_strdup(text);
    }
    gchar** lines = g_strsplit(text, "\n", -1);
    gboolean all = TRUE;
    gboolean any = FALSE;
    gsize at = G_MAXSIZE;
    for (gint i = 0; lines[i] != NULL; i++) {
        if (is_blank(lines[i])) continue;
        any = TRUE;
        if (!is_commented(lines[i], syntax)) all = FALSE;
        at = MIN(at, indent_of(lines[i]));
    }
    GString* out = g_string_new(NULL);
    for (gint i = 0; lines[i] != NULL; i++) {
        if (i > 0) g_string_append_c(out, '\n');
        if (!any || is_blank(lines[i])) {
            g_string_append(out, lines[i]);
        } else if (all) {
            uncomment(out, lines[i], syntax);
        } else {
            comment(out, lines[i], at, syntax);
        }
    }
    g_strfreev(lines);
    return g_string_free(out, FALSE);
}

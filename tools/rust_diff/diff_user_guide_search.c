/* Differential test: old C user_guide_search (c_*) vs the Rust port */
#include "chrome/user_guide_search.h"
#include "chrome/user_guide.h"

#include <stdio.h>
#include <string.h>

void c_user_guide_hit_free(gpointer hit);
GArray* c_user_guide_match_ranges(const gchar* text, const gchar* query);
gboolean c_user_guide_matches_all(const gchar* text, const gchar* query);
gchar* c_user_guide_plain(const gchar* line);
gchar* c_user_guide_md_escape(const gchar* text);
void c_user_guide_search_text(const gchar* page, const gchar* markdown, const gchar* query, GPtrArray* hits);
GPtrArray* c_user_guide_search(const gchar* query);
gchar* c_user_guide_search_page(const gchar* query);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  input: %.300s\n  C:    %.600s\n  Rust: %.600s\n", what, input, c, r);
    g_free(c);
    g_free(r);
}

#define S(x) ((x) ? (x) : "NULL")

static gchar* dump_hits(GPtrArray* hits) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < hits->len; i++) {
        UserGuideHit* h = g_ptr_array_index(hits, i);
        g_string_append_printf(s, "{%s|%s|%s|%s|%s|%d}", S(h->page), S(h->anchor), S(h->page_title), S(h->heading),
                               S(h->excerpt), h->score);
    }
    g_ptr_array_unref(hits);
    return g_string_free(s, FALSE);
}

static gchar* dump_ranges(GArray* a) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < a->len; i++) g_string_append_printf(s, "%d-%d ", ((gint*)(void*)a->data)[2 * i], ((gint*)(void*)a->data)[2 * i + 1]);
    g_array_unref(a);
    return g_string_free(s, FALSE);
}

static const gchar* PIECES[] = {
    "# Title", "## Editor", "### Keys and *more*", "#### deep", "####### no", "#nospace", "```", "```c", "text",
    "the editor", "Éditeur", "éditeur", "EDITOR", "settings", "set", "- item", "* item", "+ item", "1. one", "2) two",
    "10.x", "> quote", ">> deeper", "| a | b |", "|---|:-:|", "| `x|y` | \\| esc |", "`code`", "``a ` b``", "` x `",
    "**bold**", "_emph_", "PREVIEW_BYTES", "~~strike~~", "[link](page.md)", "[nested [x]](a(b)c)", "![img](x.png)",
    "<https://x.org>", "<b>tag</b>", "<mailto:a@b>", "\\*", "\\\\", "line\\", "  ", "\t", "’quote’", "“dq”",
    "a\xc2\xa0b", "ﬁle", "Ctrl+Q", "日本語", "café", "naïve", "ß", "İstanbul", "x_y_z", "_", "*", "[", "(", "<",
    "&amp;", "$math$", "a|b", "very long text with many words to make excerpts longer than two hundred characters "
    "so that the cutting logic is exercised with an ellipsis before and after the first match of the query words",
};

static gchar* random_md(void) {
    GString* s = g_string_new(NULL);
    gint lines = R(30);
    for (gint i = 0; i < lines; i++) {
        gint k = 1 + R(4);
        if (R(5) == 0) g_string_append(s, "  ");
        for (gint j = 0; j < k; j++) {
            if (j) g_string_append_c(s, ' ');
            g_string_append(s, PIECES[R(G_N_ELEMENTS(PIECES))]);
        }
        g_string_append(s, R(10) ? "\n" : "\r\n");
        if (R(4) == 0) g_string_append_c(s, '\n');
    }
    return g_string_free(s, FALSE);
}

static const gchar* QUERIES[] = { "editor", "edit", "set settings", "éditeur", "EDITOR keys", "", "  ", "x", "ctrl+q",
                                  "café", "cafe", "naive", "item one", "'quote'", "\"dq\"", "a b", "bold", "file",
                                  "istanbul", "日本", "words query", "zzz", NULL };

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    glong hits = 0;
    for (gint it = 0; it < iters; it++) {
        gchar* md = random_md();
        const gchar* q = QUERIES[R(G_N_ELEMENTS(QUERIES))];
        GPtrArray* hc = g_ptr_array_new_with_free_func(c_user_guide_hit_free);
        GPtrArray* hr = g_ptr_array_new_with_free_func(user_guide_hit_free);
        c_user_guide_search_text("p.md", md, q, hc);
        user_guide_search_text("p.md", md, q, hr);
        hits += hc->len;
        same("search_text", md, dump_hits(hc), dump_hits(hr));
        same("ranges", md, dump_ranges(c_user_guide_match_ranges(md, q)), dump_ranges(user_guide_match_ranges(md, q)));
        same("matches_all", md, g_strdup_printf("%d", c_user_guide_matches_all(md, q)), g_strdup_printf("%d", user_guide_matches_all(md, q)));
        gchar** lines = g_strsplit(md, "\n", -1);
        for (gint i = 0; lines[i] != NULL; i++) {
            same("plain", lines[i], c_user_guide_plain(lines[i]), user_guide_plain(lines[i]));
            same("escape", lines[i], c_user_guide_md_escape(lines[i]), user_guide_md_escape(lines[i]));
        }
        g_strfreev(lines);
        g_free(md);
    }
    same("null plain", "", c_user_guide_plain(NULL), user_guide_plain(NULL));
    same("null ranges", "", dump_ranges(c_user_guide_match_ranges(NULL, "x")), dump_ranges(user_guide_match_ranges(NULL, "x")));
    same("null all", "", g_strdup_printf("%d", c_user_guide_matches_all(NULL, "x")), g_strdup_printf("%d", user_guide_matches_all(NULL, "x")));
    /* The real guide */
    static const gchar* GQ[] = { "editor", "terminal", "git", "search", "ctrl", "theme colour", "remote machine",
                                 "preview pdf", "debug", "keyboard shortcut", "a", "e", "zzzz", "", "the", NULL };
    GPtrArray* probe = c_user_guide_search("editor");
    printf("guide hits for 'editor': %u\n", probe->len);
    g_ptr_array_unref(probe);
    for (guint i = 0; i < G_N_ELEMENTS(GQ); i++) {
        same("search", S(GQ[i]), dump_hits(c_user_guide_search(GQ[i])), dump_hits(user_guide_search(GQ[i])));
        same("page", S(GQ[i]), c_user_guide_search_page(GQ[i]), user_guide_search_page(GQ[i]));
    }
    printf("%d iterations, %d differences (%ld hits)\n", iters, failures, hits);
    return failures != 0;
}

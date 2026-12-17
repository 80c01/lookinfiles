/* Differential test of text_style (tools/rust_difftest.sh
 * src/theme/text_style.c, with
 * EXTRA_LDFLAGS=-Wl,--wrap=gtk_css_provider_load_from_string),
 * run under xvfb-run. The state is the process's (the scheme loaded, its
 * buffers, the display styled) and GtkSourceView's scheme manager, so each
 * round runs each side in a child process of its own, the old C (c_*) then
 * the Rust, with the same seed: XDG_CACHE_HOME a folder of the test
 * (sometimes the scheme folder cannot be made, or its file written); two text views, source
 * buffers and a plain one, an AppData whose buffer is one of them or
 * NULL; 1 to 30 steps: monospace on or off (NULL view too), padding,
 * is_code_file() and both language functions on random names (code
 * extensions in any case, names without extension, .org, content types
 * given or not; org on or off; plain buffers and NULL), the viewer
 * background, the Dark+ scheme put on buffers, the palette changed and
 * the scheme refreshed (dark or light base), buffers dropped and new ones
 * made. Compared: everything the child logs: results, each view's name,
 * classes, monospace and margins, each buffer's language, highlighting and
 * scheme (its id and styles of its own and of its parent scheme), the
 * scheme file written, the CSS added (theme_add_css() is Rust: the real
 * one, never wrapped; the CSS it loads is noted, from the GTK call
 * gtk_css_provider_load_from_string(), wrapped, without the palette's
 * @define-color lines) and what is printed to stderr.
 *
 * usage: run <rounds> <seed> */
#include "theme/text_style.h"
#include "theme/palette.h"

#include <gtksourceview/gtksource.h>
#include <glib/gstdio.h>
#include <sys/wait.h>
#include <unistd.h>

void c_set_view_monospace(GtkWidget* view, gboolean monospace);
void c_set_view_text_padding(GtkWidget* view);
gboolean c_is_code_file(const gchar* name);
gboolean c_apply_viewer_language(AppData* app, const gchar* name, const gchar* content_type);
void c_apply_buffer_language(GtkTextBuffer* buffer, const gchar* name, gboolean org);
void c_apply_viewer_background(GtkWidget* view);
void c_apply_vscode_scheme(GtkTextBuffer* buffer, GtkWidget* view);
void c_text_style_refresh_scheme(gboolean dark);

static GRand* rnd;
static GString* out;
static gchar* root;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

void __real_gtk_css_provider_load_from_string(GtkCssProvider* provider, const char* string);
void __wrap_gtk_css_provider_load_from_string(GtkCssProvider* provider, const char* string);
void __wrap_gtk_css_provider_load_from_string(GtkCssProvider* provider, const char* string) {
    const gchar* css = string;
    for (const gchar* p = string; p != NULL && *p != '\0';) { /* after the palette's colours */
        const gchar* nl = strchr(p, '\n');
        if (!g_str_has_prefix(p, "@define-color ") || nl == NULL) break;
        p = css = nl + 1;
    }
    g_string_append_printf(out, "  css %s\n", css);
    __real_gtk_css_provider_load_from_string(provider, string);
}

static void on_printerr(const gchar* text) {
    g_string_append_printf(out, "  stderr %s", text);
}

static void remove_tree(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    if (d == NULL) {
        g_remove(path);
        return;
    }
    const gchar* e;
    while ((e = g_dir_read_name(d)) != NULL) {
        gchar* p = g_build_filename(path, e, NULL);
        remove_tree(p);
        g_free(p);
    }
    g_dir_close(d);
    g_rmdir(path);
}

static const gchar* style_text(GtkSourceStyleScheme* s, const gchar* id) {
    static gchar text[256];
    GtkSourceStyle* st = s != NULL ? gtk_source_style_scheme_get_style(s, id) : NULL;
    if (st == NULL) return "none";
    gchar *fg = NULL, *bg = NULL;
    gboolean bold = FALSE;
    g_object_get(st, "foreground", &fg, "background", &bg, "bold", &bold, NULL);
    g_snprintf(text, sizeof text, "%s/%s/%d", fg != NULL ? fg : "-", bg != NULL ? bg : "-", bold);
    g_free(fg);
    g_free(bg);
    return text;
}

static void dump_view(gint i, GtkWidget* v) {
    gchar** classes = gtk_widget_get_css_classes(v);
    gchar* cls = g_strjoinv(",", classes);
    GtkTextView* t = GTK_TEXT_VIEW(v);
    g_string_append_printf(out, "  view %d name %s classes %s mono %d margins %d %d %d %d\n", i, gtk_widget_get_name(v), cls,
                           gtk_text_view_get_monospace(t), gtk_text_view_get_left_margin(t),
                           gtk_text_view_get_right_margin(t), gtk_text_view_get_top_margin(t),
                           gtk_text_view_get_bottom_margin(t));
    g_free(cls);
    g_strfreev(classes);
}

static void dump_buffer(gint i, GtkTextBuffer* b) {
    if (!GTK_SOURCE_IS_BUFFER(b)) {
        g_string_append_printf(out, "  buffer %d plain\n", i);
        return;
    }
    GtkSourceBuffer* sb = GTK_SOURCE_BUFFER(b);
    GtkSourceLanguage* lang = gtk_source_buffer_get_language(sb);
    GtkSourceStyleScheme* s = gtk_source_buffer_get_style_scheme(sb);
    g_string_append_printf(out, "  buffer %d lang %s highlight %d scheme %s", i,
                           lang != NULL ? gtk_source_language_get_id(lang) : "(none)",
                           gtk_source_buffer_get_highlight_syntax(sb), s != NULL ? gtk_source_style_scheme_get_id(s) : "(none)");
    g_string_append_printf(out, " text %s", style_text(s, "text"));
    g_string_append_printf(out, " keyword %s", style_text(s, "def:keyword"));
    g_string_append_printf(out, " parent %s\n", style_text(s, "diff:added-line"));
}

static const gchar* const NAMES[] = {
    "a.c",        "Makefile",   "MAKEFILE",   "x.PY",       "foo.org",   "script",     "notes.txt",   "x.md",
    "a.tar.gz",   ".bashrc",    "README",     "CMakeLists.TXT", "x.unknownext", "dir/file.rs", "",      "x.",
    "y.LOG",      "z.json",     "q.sql",      "Dockerfile", "t.tex",     "o.ml",       "k.hs",        "meson.build",
    "file.HPP",   "w.Svelte",   "page.xhtml", "m.lisp",     "dockerfile", "makefile",  "build.gradle", "a.org.txt"};

static const gchar* name(void) {
    gint i = pick(G_N_ELEMENTS(NAMES) + 2);
    return i < (gint)G_N_ELEMENTS(NAMES) ? NAMES[i] : NULL;
}

static const gchar* content_type(void) {
    static const gchar* const T[] = {NULL, NULL, "text/x-python", "text/plain", "application/x-shellscript", "text/x-csrc",
                                     "application/octet-stream", "text/org"};
    return T[pick(G_N_ELEMENTS(T))];
}

static void side(gint k, guint32 seed, const gchar* file) {
    rnd = g_rand_new_with_seed(seed);
    out = g_string_new(NULL);
    g_set_printerr_handler(on_printerr);
    gchar* cache = g_build_filename(root, "cache", NULL);
    remove_tree(cache);
    g_mkdir_with_parents(cache, 0755);
    gint broken = pick(8);
    if (broken == 0) {
        /* The scheme folder cannot be made */
        gchar* app = g_build_filename(cache, "lookinfiles", NULL);
        g_file_set_contents(app, "a file", -1, NULL);
        g_free(app);
    } else if (broken == 1) {
        /* The scheme file cannot be written: no scheme found */
        gchar* xml = g_build_filename(cache, "lookinfiles", "scheme", "vscode-dark.xml", NULL);
        g_mkdir_with_parents(xml, 0755);
        g_free(xml);
    }
    g_setenv("XDG_CACHE_HOME", cache, TRUE);
    g_setenv("GTK_A11Y", "none", TRUE);
    gtk_init();
    GtkWidget* views[2];
    for (gint i = 0; i < 2; i++) views[i] = g_object_ref_sink(gtk_text_view_new());
    GtkTextBuffer* buffers[3] = {GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL)), GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL)),
                                 gtk_text_buffer_new(NULL)};
    AppData* app = g_malloc0(sizeof(AppData));
    gint steps = 1 + pick(30);
    for (gint step = 0; step < steps; step++) {
        gint what = pick(12);
        GtkWidget* view = views[pick(2)];
        GtkTextBuffer* buffer = buffers[pick(3)];
        GtkTextBuffer* source = buffers[pick(2)];
        const gchar* n = name();
        const gchar* ct = content_type();
        gint b = pick(2);
        gint which = pick(4);
        g_string_append_printf(out, "step %d what %d name %s type %s which %d b %d\n", step, what, n != NULL ? n : "(null)",
                               ct != NULL ? ct : "(null)", which, b);
        switch (what) {
        case 0: (k == 0 ? c_set_view_monospace : set_view_monospace)(pick(6) == 0 ? NULL : view, b); break;
        case 1: (k == 0 ? c_set_view_text_padding : set_view_text_padding)(view); break;
        case 2: g_string_append_printf(out, "  code %d\n", (k == 0 ? c_is_code_file : is_code_file)(n)); break;
        case 3:
            app->buffer = which == 3 ? NULL : buffers[which];
            g_string_append_printf(out, "  viewer lang %d\n",
                                   (k == 0 ? c_apply_viewer_language : apply_viewer_language)(app, n, ct));
            break;
        case 4:
            /* .org names a third of the time: never Org-mode without org */
            if (pick(3) == 0) n = pick(2) ? "notes.org" : "dir/Plan.org";
            (k == 0 ? c_apply_buffer_language : apply_buffer_language)(which == 3 ? NULL : buffers[which], n, b);
            break;
        case 5: (k == 0 ? c_apply_viewer_background : apply_viewer_background)(view); break;
        case 6:
        case 7: (k == 0 ? c_apply_vscode_scheme : apply_vscode_scheme)(source, view); break;
        case 8: {
            gchar* v = g_strdup_printf("#%06x", g_rand_int(rnd) & 0xffffff);
            palette_set((PaletteRole)pick(PAL_COUNT), v);
            g_free(v);
            break;
        }
        case 9:
        case 10: (k == 0 ? c_text_style_refresh_scheme : text_style_refresh_scheme)(b); break;
        default: {
            /* A source buffer dropped (its weak reference) and a new one */
            gint i = pick(2);
            if (app->buffer == buffers[i]) app->buffer = NULL;
            g_object_unref(buffers[i]);
            buffers[i] = GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL));
            break;
        }
        }
        (void)buffer;
        for (gint i = 0; i < 2; i++) dump_view(i, views[i]);
        for (gint i = 0; i < 3; i++) dump_buffer(i, buffers[i]);
    }
    gchar* scheme_file = g_build_filename(cache, "lookinfiles", "scheme", "vscode-dark.xml", NULL);
    gchar* text = NULL;
    if (g_file_get_contents(scheme_file, &text, NULL, NULL)) g_string_append_printf(out, "scheme file:\n%s", text);
    g_free(text);
    g_free(scheme_file);
    g_file_set_contents(file, out->str, (gssize)out->len, NULL);
    remove_tree(cache);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    if (rounds == 0) return 0;
    if (g_getenv("DISPLAY") == NULL && g_getenv("WAYLAND_DISPLAY") == NULL) {
        g_printerr("no display: run under xvfb-run\n");
        return 2;
    }
    root = g_dir_make_tmp("text-style-XXXXXX", NULL);
    GRand* seeds = g_rand_new_with_seed((guint32)atoi(argv[2]));
    g_rand_int(seeds); /* the first draw of nearby seeds is alike */
    guint64 checks = 0, differences = 0;
    for (guint round = 0; round < rounds; round++) {
        guint32 seed = g_rand_int(seeds);
        gchar* logs[2];
        for (gint k = 0; k < 2; k++) {
            gchar* file = g_strdup_printf("%s/side%d", root, k);
            g_remove(file);
            pid_t pid = fork();
            if (pid == 0) {
                side(k, seed, file);
                exit(0);
            }
            gint status = 0;
            waitpid(pid, &status, 0);
            gchar* text = NULL;
            if (!g_file_get_contents(file, &text, NULL, NULL)) text = g_strdup("(no log)");
            logs[k] = g_strdup_printf("%s(exit %d)", text, status);
            g_free(text);
            g_free(file);
        }
        checks++;
        if (g_getenv("DIFF_SHOW") != NULL) g_print("round %u:\n%s\n", round, logs[1]);
        if (g_strcmp0(logs[0], logs[1]) != 0) {
            differences++;
            if (differences < 4) g_print("DIFF round %u\n  C:\n%.6000s\n  Rust:\n%.6000s\n", round, logs[0], logs[1]);
        }
        g_free(logs[0]);
        g_free(logs[1]);
    }
    remove_tree(root);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    return differences == 0 ? 0 : 1;
}

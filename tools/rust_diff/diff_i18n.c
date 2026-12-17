/* Differential test of i18n (tools/rust_difftest.sh src/core/i18n.c): the
 * old C (c_i18n_*, built with the Makefile's LOCALEDIR) and the Rust
 * (i18n_*, given it by cargo) on the same inputs.
 *
 * i18n_locale_dir(): a random tree (build/locale, share/locale,
 * ../share/locale each a folder, a file, a link to a folder, a dangling link
 * or missing), exe_dir that tree, a relative one, a missing one, "", NULL,
 * with a trailing slash; LOOKINFILES_LOCALEDIR set, empty or unset;
 * fallback a path, "" or NULL.
 *
 * i18n_init(): the same kind of tree made next to this program (found by
 * /proc/self/exe), LANG / LC_ALL / LANGUAGE set, LOOKINFILES_LOCALEDIR set or
 * not, argv0 NULL, a name or a path; compared by what it set: the locale,
 * the catalog folder, codeset and domain of gettext, and a translation.
 *
 * usage: tools/rust_difftest.sh src/core/i18n.c <old> tools/rust_diff/diff_i18n.c <rounds> <seed> */
#include "core/i18n.h"

#include <glib/gstdio.h>
#include <locale.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

gchar* c_i18n_locale_dir(const char* exe_dir, const char* fallback);
void c_i18n_init(const char* argv0);

static GRand* rnd;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static const char* const SUBS[] = { "build/locale", "share/locale", "../share/locale" };

/* Make or not each candidate under exe (a folder, a file, links) */
static void make_candidates(const gchar* exe, gchar* made[3]) {
    for (int i = 0; i < 3; i++) {
        made[i] = NULL;
        gchar* p = g_build_filename(exe, SUBS[i], NULL);
        gchar* parent = g_path_get_dirname(p);
        g_mkdir_with_parents(parent, 0700);
        g_free(parent);
        switch (pick(6)) {
        case 0:
        case 1: g_mkdir_with_parents(p, 0700); break;
        case 2: g_file_set_contents(p, "x", -1, NULL); break;
        case 3: { /* a link to a folder */
            gchar* target = g_strconcat(p, ".target", NULL);
            g_mkdir_with_parents(target, 0700);
            if (symlink(target, p) != 0) g_printerr("symlink failed\n");
            g_free(target);
            break;
        }
        case 4:
            if (symlink("/nonexistent-diff-i18n", p) != 0) g_printerr("symlink failed\n");
            break;
        default: break;
        }
        made[i] = p;
    }
}

static void remove_tree(const char* path) {
    GDir* dir = g_dir_open(path, 0, NULL);
    if (dir != NULL) {
        const char* name;
        while ((name = g_dir_read_name(dir)) != NULL) {
            gchar* child = g_build_filename(path, name, NULL);
            if (g_file_test(child, G_FILE_TEST_IS_DIR) && !g_file_test(child, G_FILE_TEST_IS_SYMLINK))
                remove_tree(child);
            else
                g_unlink(child);
            g_free(child);
        }
        g_dir_close(dir);
    }
    g_rmdir(path);
}

static void set_env(const char* name, const char* const* values, gint n) {
    gint k = pick(n + 1);
    if (k == n)
        g_unsetenv(name);
    else
        g_setenv(name, values[k], TRUE);
}

static gchar* show(const gchar* s) {
    if (s == NULL) return g_strdup("NULL");
    gchar* e = g_strescape(s, NULL);
    gchar* r = g_strdup_printf("\"%s\"", e);
    g_free(e);
    return r;
}

static guint64 differences = 0, comparisons = 0;

static void compare(guint round, const char* what, gchar* a, gchar* b) {
    comparisons++;
    if (g_strcmp0(a, b) != 0) {
        differences++;
        g_print("DIFF round %u %s\n  C:    %s\n  Rust: %s\n", round, what, a, b);
    }
    g_free(a);
    g_free(b);
}

static void round_dir(guint round, const gchar* tmp, gboolean verbose) {
    gchar* root = g_build_filename(tmp, "t", "bin", NULL);
    g_mkdir_with_parents(root, 0700);
    gchar* made[3];
    make_candidates(root, made);
    static const char* const ENV[] = { "/somewhere", "", "rel/dir" };
    set_env("LOOKINFILES_LOCALEDIR", ENV, 3);
    gchar* rel = NULL;
    const gchar* exe = NULL;
    gchar* cwd = g_get_current_dir();
    switch (pick(7)) {
    case 0: exe = NULL; break;
    case 1: exe = ""; break;
    case 2: exe = "/nonexistent-diff-i18n/bin"; break;
    case 3: /* relative to the current folder */
        if (chdir(tmp) != 0) g_printerr("chdir failed\n");
        exe = rel = g_strdup("t/bin");
        break;
    case 4: exe = rel = g_strconcat(root, "/", NULL); break;
    default: exe = root; break;
    }
    static const char* const FALLBACK[] = { "/usr/share/locale", "", NULL };
    const char* fallback = FALLBACK[pick(3)];
    gchar* a = c_i18n_locale_dir(exe, fallback);
    gchar* b = i18n_locale_dir(exe, fallback);
    if (verbose) g_print("%u: dir %s\n", round, a != NULL ? a : "NULL");
    compare(round, "locale_dir", show(a), show(b));
    g_free(a);
    g_free(b);
    if (chdir(cwd) != 0) g_printerr("chdir back failed\n");
    g_free(cwd);
    g_free(rel);
    for (int i = 0; i < 3; i++) g_free(made[i]);
    gchar* t = g_build_filename(tmp, "t", NULL);
    remove_tree(t);
    gchar* share = g_build_filename(tmp, "share", NULL);
    remove_tree(share);
    g_free(share);
    g_free(t);
    g_free(root);
}

/* What i18n_init() set */
static gchar* init_state(void) {
    const char* loc = setlocale(LC_ALL, NULL);
    const char* dir = bindtextdomain(GETTEXT_PACKAGE, NULL);
    const char* codeset = bind_textdomain_codeset(GETTEXT_PACKAGE, NULL);
    const char* domain = textdomain(NULL);
    gchar* a = show(loc);
    gchar* b = show(dir);
    gchar* c = show(codeset);
    gchar* d = show(domain);
    gchar* r = g_strdup_printf("locale=%s dir=%s codeset=%s domain=%s tr=%s", a, b, c, d, _("Cancel"));
    g_free(a);
    g_free(b);
    g_free(c);
    g_free(d);
    return r;
}

static void reset_state(void) {
    setlocale(LC_ALL, "C");
    bindtextdomain(GETTEXT_PACKAGE, "/reset-diff-i18n");
    bind_textdomain_codeset(GETTEXT_PACKAGE, "ISO-8859-1");
    textdomain("messages");
}

static void round_init(guint round, const gchar* exe_dir, const gchar* argv_path, gboolean verbose) {
    gchar* made[3];
    make_candidates(exe_dir, made);
    static const char* const ENV[] = { "/somewhere", "", "po-dir" };
    set_env("LOOKINFILES_LOCALEDIR", ENV, 3);
    static const char* const LANGS[] = { "C", "fr_FR.UTF-8", "en_US.UTF-8", "C.UTF-8", "xx_YY", "" };
    set_env("LANG", LANGS, 6);
    set_env("LC_ALL", LANGS, 6);
    set_env("LANGUAGE", (const char* const[]){ "fr", "de:fr", "" }, 3);
    static const char* argvs[4];
    argvs[0] = NULL;
    argvs[1] = "lookinfiles";
    argvs[2] = argv_path;
    argvs[3] = "/nonexistent-diff-i18n/lookinfiles";
    const char* argv0 = argvs[pick(4)];
    gchar* res[2];
    for (int side = 0; side < 2; side++) {
        reset_state();
        if (side == 0)
            c_i18n_init(argv0);
        else
            i18n_init(argv0);
        res[side] = init_state();
    }
    if (verbose) g_print("%u: init %s\n", round, res[0]);
    compare(round, "init", res[0], res[1]);
    for (int i = 0; i < 3; i++) {
        gchar* p = made[i];
        if (g_file_test(p, G_FILE_TEST_IS_SYMLINK) || !g_file_test(p, G_FILE_TEST_IS_DIR))
            g_unlink(p);
        else
            g_rmdir(p);
        gchar* target = g_strconcat(p, ".target", NULL);
        g_rmdir(target);
        g_free(target);
        gchar* parent = g_path_get_dirname(p);
        g_rmdir(parent);
        g_free(parent);
        g_free(p);
    }
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    gchar* tmp = g_dir_make_tmp("diff_i18n_XXXXXX", NULL);
    gchar* self = g_file_read_link("/proc/self/exe", NULL);
    gchar* exe_dir = g_path_get_dirname(self);
    for (guint round = 0; round < rounds; round++) {
        if (pick(3))
            round_dir(round, tmp, verbose);
        else
            round_init(round, exe_dir, self, verbose);
    }
    remove_tree(tmp);
    g_free(tmp);
    g_free(self);
    g_free(exe_dir);
    g_print("%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds, comparisons,
            differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}

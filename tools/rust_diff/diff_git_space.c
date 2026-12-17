/* Differential test of git_space (tools/rust_difftest.sh
 * src/git/git_space.c): the old C (c_*) and the Rust compute the room of
 * the same work trees from the same disk scans.
 *
 * Each round makes, with a shell script of random steps run twice (a
 * local copy and a "remote" one, mounted with vfs_mount() at /virtual/r,
 * this program being the ssh that runs git there with sh): a repository
 * with tracked files (sparse big ones, empty ones, equal sizes, more than
 * GIT_SPACE_TOP of them), ignored files and folders (some tracked anyway
 * with add -f), untracked files and folders, tracked files deleted from
 * the work tree, hard links and symbolic links, a nested repository, a
 * submodule (its .git a "gitdir:" file), a folder that cannot be read, a
 * .git folder that is not a repository (git looks above it).
 * Scans of the top, of a sub-folder (inside), of the nested repository, of
 * .git, of a folder outside any repository, on both copies, with random
 * exclusions; the same scan given to both sides, then cancelled after 0
 * to 59 checks (g_cancellable_is_cancelled() replaced with -Wl,--wrap on
 * the main thread) or not. Compared: NULL or not, top, inside, every tally,
 * both lists (path, size, count, dir).
 *
 * usage: run <rounds> <seed> <work dir>, with
 * EXTRA_LDFLAGS="-Wl,--wrap=g_cancellable_is_cancelled" */
#include "git/git_space.h"

#include "core/vfs.h"
#include "core/ssh_session.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

GitSpace* c_git_space_compute(DiskScan* scan, GCancellable* cancel);
void c_git_space_free(GitSpace* space);

#define HOST "gitspace-diff-host"
#define REMOTE "/virtual/r"

static GRand* rnd;
static GThread* main_thread;
static gint cancel_after = -1;
static gint cancel_calls;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

gboolean __real_g_cancellable_is_cancelled(GCancellable* cancellable);
gboolean __wrap_g_cancellable_is_cancelled(GCancellable* cancellable);
gboolean __wrap_g_cancellable_is_cancelled(GCancellable* cancellable) {
    if (cancel_after < 0 || g_thread_self() != main_thread) return __real_g_cancellable_is_cancelled(cancellable);
    return cancel_calls++ >= cancel_after;
}

static void sh(const gchar* dir, const gchar* script) {
    gchar* argv[] = { "sh", "-c", (gchar*)script, NULL };
    gint status = 0;
    g_spawn_sync(dir, argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL,
                 NULL, NULL, NULL, &status, NULL);
}

static void rm_tree(const gchar* path) {
    gchar* script = g_strdup_printf("chmod -R u+rwx '%s' 2>/dev/null; rm -rf '%s'", path, path);
    sh(NULL, script);
    g_free(script);
}

static const gchar* const DIRS[] = { "", "src/", "src/deep/", "build/", "docs/", "out/x/", ".hidden/" };
static const gchar* const EXTS[] = { ".c", ".o", ".log", ".txt", "", ".md" };
static const gint SIZES[] = { 0, 1, 10, 100, 100, 1000, 4096, 50000, 1 << 20, 30 << 20 };

/* A script making the repository in the current folder (the same for both copies) */
static gchar* make_script(void) {
    GString* s = g_string_new("export GIT_AUTHOR_DATE='2026-01-01T00:00:00Z' GIT_COMMITTER_DATE='2026-01-01T00:00:00Z'\n"
                              "g() { git -c user.name=n -c user.email=n@x -c commit.gpgsign=false "
                              "-c protocol.file.allow=always \"$@\"; }\n"
                              "mkdir -p other && cd other && git init -q && echo sub > s.txt && g add s.txt && "
                              "g commit -qm s && cd ..\n"
                              "mkdir -p loose && echo x > loose/l.txt\n"
                              "git init -q repo && cd repo\n");
    g_string_append(s, "printf '*.o\\nbuild/\\n*.log\\n!keep.log\\nout/\\n' > .gitignore\n");
    gint n = 5 + pick(25);
    for (gint i = 0; i < n; i++) {
        const gchar* dir = DIRS[pick(G_N_ELEMENTS(DIRS))];
        gchar* path = g_strdup_printf("%sf%d%s", dir, pick(40), pick(9) == 0 ? "keep.log" : EXTS[pick(G_N_ELEMENTS(EXTS))]);
        gint size = SIZES[pick(G_N_ELEMENTS(SIZES))];
        if (dir[0] != '\0') g_string_append_printf(s, "mkdir -p %s\n", dir);
        if (size > 60000 || pick(3) == 0) {
            g_string_append_printf(s, "truncate -s %d '%s'\n", size, path);
        } else {
            g_string_append_printf(s, "head -c %d /dev/zero | tr '\\0' 'a' > '%s'\n", size, path);
        }
        gint what = pick(10);
        if (what < 5) g_string_append_printf(s, "g add '%s' 2>/dev/null\n", path);
        else if (what == 5) g_string_append_printf(s, "g add -f '%s'\n", path);
        g_free(path);
    }
    g_string_append(s, "g add .gitignore && g commit -qm one\n");
    if (pick(2)) g_string_append(s, "f=$(git ls-files | grep -v gitignore | head -1); [ -n \"$f\" ] && rm -f \"$f\"\n");
    if (pick(2)) g_string_append(s, "f=$(git ls-files | grep -v gitignore | tail -1); [ -n \"$f\" ] && ln -f \"$f\" \"$f.hard\" && g add \"$f.hard\"\n");
    if (pick(3) == 0) g_string_append(s, "f=$(git ls-files | grep -v gitignore | tail -1); [ -n \"$f\" ] && ln -f \"$f\" \"$f.untracked\"\n");
    if (pick(2)) g_string_append(s, "ln -s .gitignore link && g add link\n");
    if (pick(3) == 0) g_string_append(s, "ln -s missing broken\n");
    if (pick(2)) g_string_append(s, "mkdir -p vendor/lib && cd vendor/lib && git init -q && head -c 300 /dev/zero > v.c && "
                                    "g add v.c && g commit -qm v && cd ../..\n");
    if (pick(3) == 0) g_string_append(s, "g submodule add -q ../other sub 2>/dev/null && g commit -qm sub\n");
    if (pick(3) == 0) g_string_append(s, "mkdir -p build/locked && echo z > build/locked/z.o && chmod 000 build/locked\n");
    if (pick(3) == 0) g_string_append(s, "mkdir -p newdir/inner && head -c 777 /dev/zero > newdir/inner/n.txt\n");
    if (pick(4) == 0) g_string_append(s, "mkfifo pipe.txt\n");
    /* Not a repository (git looks above it), but a .git folder for find_git_root() */
    if (pick(3) == 0) g_string_append(s, "mkdir -p src/.git && head -c 900 /dev/zero > src/.git/junk\n");
    return g_string_free(s, FALSE);
}

static void dump_str(GString* out, const gchar* s) {
    if (s == NULL) {
        g_string_append(out, "(null)");
        return;
    }
    gchar* e = g_strescape(s, NULL);
    g_string_append_printf(out, "\"%s\"", e);
    g_free(e);
}

static void dump_entries(GString* out, const gchar* what, GArray* a) {
    g_string_append_printf(out, "\n %s (%u, elt %u):", what, a->len, g_array_get_element_size(a));
    for (guint i = 0; i < a->len; i++) {
        const GitSpaceEntry* e = &g_array_index(a, GitSpaceEntry, i);
        g_string_append(out, "\n  ");
        dump_str(out, e->path);
        g_string_append_printf(out, " %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT " %d", e->size, e->count, e->dir);
    }
}

static void dump_space(GString* out, const GitSpace* sp) {
    if (sp == NULL) {
        g_string_append(out, " NULL");
        return;
    }
    g_string_append(out, " top=");
    dump_str(out, sp->top);
    g_string_append(out, " shown=");
    dump_str(out, sp->top_shown);
    const DiskTally* t[] = { &sp->tracked, &sp->untracked, &sp->ignored, &sp->history, &sp->nested };
    g_string_append_printf(out, " inside=%d", sp->inside);
    for (guint i = 0; i < G_N_ELEMENTS(t); i++) g_string_append_printf(out, " %" G_GUINT64_FORMAT "/%" G_GUINT64_FORMAT, t[i]->size, t[i]->count);
    dump_entries(out, "ignored", sp->ignored_top);
    dump_entries(out, "tracked", sp->tracked_top);
}

static gboolean is_ssh_call(int argc, char** argv) {
    for (int i = 1; i < argc - 1; i++) {
        if (strstr(argv[i], HOST) != NULL) return TRUE;
    }
    return FALSE;
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        execl("/bin/sh", "sh", "-c", argv[argc - 1], (char*)NULL);
        return 127;
    }
    main_thread = g_thread_self();
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rounds> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gchar* work = g_canonicalize_filename(argv[3], NULL);
    g_mkdir_with_parents(work, 0755);
    gchar* local = g_build_filename(work, "tree", NULL);
    gchar* remote_real = g_build_filename(work, "rmt", NULL);
    gchar* program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE);
    g_setenv("GIT_CONFIG_NOSYSTEM", "1", TRUE);
    gchar* runtime = g_build_filename(work, "run", NULL);
    g_mkdir(runtime, 0700);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE);
    g_setenv("XDG_CACHE_HOME", runtime, TRUE);
    g_setenv("HOME", runtime, TRUE);
    const SshTarget target = { .host = HOST };
    gchar* sock = ssh_session_control_path(&target);
    g_file_set_contents(sock, "", 0, NULL);
    vfs_mount(REMOTE, &target, remote_real);
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    gint differences = 0, comparisons = 0;
    static const gchar* const ROOTS[] = { "repo", "repo", "repo", "repo/src", "repo/src/deep", "repo/vendor/lib",
                                          "repo/.git", "loose", "repo/build", "repo/sub", "repo/missing" };
    for (gint round = 0; round < rounds; round++) {
        rm_tree(local);
        rm_tree(remote_real);
        g_mkdir_with_parents(local, 0755);
        g_mkdir_with_parents(remote_real, 0755);
        gchar* script = make_script();
        sh(local, script);
        sh(remote_real, script);
        g_free(script);
        for (gint k = 0; k < 4; k++) {
            gboolean remote = pick(3) == 0;
            gchar* root = g_build_filename(remote ? REMOTE : local, ROOTS[pick(G_N_ELEMENTS(ROOTS))], NULL);
            DiskScan* scan = disk_scan_new(root, pick(2));
            for (gint e = pick(3); e > 0; e--) {
                static const gchar* const EX[] = { "src", "build", "repo/src", "repo/.gitignore", "repo/vendor",
                                                   "repo/sub", "repo/link" };
                gchar* ex = g_build_filename(remote ? REMOTE : local, EX[pick(G_N_ELEMENTS(EX))], NULL);
                disk_scan_exclude(scan, ex);
                g_free(ex);
            }
            disk_scan_run(scan, NULL);
            gint cancel = pick(4) == 0 ? pick(60) : -1;
            gboolean with_cancellable = pick(2);
            GString* outs[2];
            for (int side = 0; side < 2; side++) {
                outs[side] = g_string_new(NULL);
                GCancellable* c = with_cancellable ? g_cancellable_new() : NULL;
                cancel_after = cancel;
                cancel_calls = 0;
                GitSpace* sp = (side ? git_space_compute : c_git_space_compute)(scan, c);
                cancel_after = -1;
                dump_space(outs[side], sp);
                (side ? git_space_free : c_git_space_free)(sp);
                if (c != NULL) g_object_unref(c);
            }
            comparisons++;
            if (verbose) printf("round %d %s cancel %d:%s\n", round, root, cancel, outs[0]->str);
            if (strcmp(outs[0]->str, outs[1]->str) != 0) {
                differences++;
                if (differences <= 5) printf("DIFF round %d %s cancel %d\n--- C:%s\n--- Rust:%s\n", round, root, cancel, outs[0]->str, outs[1]->str);
            }
            g_string_free(outs[0], TRUE);
            g_string_free(outs[1], TRUE);
            disk_scan_free(scan);
            g_free(root);
        }
    }
    c_git_space_free(NULL);
    git_space_free(NULL);
    rm_tree(local);
    rm_tree(remote_real);
    vfs_shutdown();
    printf("%d rounds, %d comparisons, %d differences\n", rounds, comparisons, differences);
    return differences == 0 ? 0 : 1;
}

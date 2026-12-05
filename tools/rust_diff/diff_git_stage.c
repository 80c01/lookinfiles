/* Differential test of git_stage (tools/rust_difftest.sh
 * src/git/git_stage.c): the old C (c_*) and the Rust each get their own
 * copy of the same repository and run the same writes on it.
 *
 * A round makes a repository with git (fixed dates): files in folders,
 * names with spaces, quotes and glob characters, committed or not (an
 * unborn branch), an identity or none, then changes: edits, deletes, new
 * files and folders, staged or not, a symbolic link, sometimes a merge
 * stopped on a conflict (resolved and staged or not), sometimes a stale
 * index.lock (every write fails) or a locked branch (commits fail). It is
 * copied for each
 * side, twice: one copy is local (libgit2), one is "remote", mounted with
 * vfs_mount(), this program being the ssh both run (SFTP served from the
 * disk, commands through sh), so the remote branch runs git there.
 *
 * 1 to 9 random writes then run on both: stage, unstage, discard (paths
 * that exist, are deleted, are folders, do not exist, glob characters; NULL
 * and empty lists; at times on a folder that is not a work tree), commit and amend (messages empty, only comments, with
 * blanks, CRLF), the HEAD message, each also through git_write_async().
 * Compared after each: the result (a local commit's hash only as "a prefix
 * of HEAD of that length": its date is the clock's), the error (domain,
 * code, message with the copy's folder named the same), and the state of
 * the copy: status, index (modes, ids, stages), every commit (tree,
 * parents, message, author and committer names), MERGE_HEAD, the files.
 * Also git_stage_clean_message() of random texts and the four remote
 * command lines of random path lists.
 *
 * usage: run <rounds> <seed> <work dir> */
#include "git/git_stage.h"

#include "core/ssh_process.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "git/git_lib.h"
#include "../../tests/sftp_test_server.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

gboolean c_git_stage_paths(const gchar* root, const gchar* const* paths, GError** error);
gboolean c_git_unstage_paths(const gchar* root, const gchar* const* paths, GError** error);
gboolean c_git_discard_paths(const gchar* root, const gchar* const* paths, GError** error);
gchar* c_git_commit_staged(const gchar* root, const gchar* message, gboolean amend, GError** error);
gchar* c_git_head_message(const gchar* root);
gchar* c_git_stage_clean_message(const gchar* text);
void c_git_write_async(const gchar* root, GitWriteOp op, const gchar* const* paths, const gchar* message,
                       GCancellable* cancel, GAsyncReadyCallback callback, gpointer data);
gchar* c_git_write_finish(GAsyncResult* res, GError** error);
gchar* c_git_stage_remote_command(const gchar* const* paths);
gchar* c_git_unstage_remote_command(const gchar* const* paths);
gchar* c_git_discard_remote_command(const gchar* const* paths);
gchar* c_git_commit_remote_command(gboolean amend);

#define HOST "gitstage-diff-host"

static GRand* rnd;
static gchar* work;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

/* sh -c command in dir: its standard output */
static gchar* sh(const gchar* dir, const gchar* command) {
    const gchar* argv[] = { "sh", "-c", command, NULL };
    gchar* out = NULL;
    g_spawn_sync(dir, (gchar**)argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, &out, NULL,
                 NULL, NULL);
    return out != NULL ? out : g_strdup("");
}

static void run(const gchar* dir, const gchar* command) {
    g_free(sh(dir, command));
}

static const gchar* const NAMES[] = { "a.txt", "b.c", "d/c.md", "d/e/f.txt", "with space.txt", "it's.txt",
                                      "g[1].txt", "star*.c", "été.txt", "z" };

static void write_file(const gchar* root, const gchar* name) {
    gchar* path = g_build_filename(root, name, NULL);
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0755);
    g_unlink(path);
    gchar* text = g_strdup_printf("line %d\n%s", pick(5), pick(3) ? "more\n" : "");
    g_file_set_contents(path, text, -1, NULL);
    g_free(text);
    g_free(parent);
    g_free(path);
}

static gchar* quoted(const gchar* s) {
    return g_shell_quote(s);
}

static void make_repo(const gchar* root) {
    gchar* q = quoted(root);
    gchar* c = g_strdup_printf("rm -rf %s && mkdir -p %s && git init -q -b main %s", q, q, q);
    run(NULL, c);
    g_free(c);
    g_free(q);
    if (pick(8) != 0) {
        run(root, "git config user.name 'Test User' && git config user.email t@example.com");
    }
    run(root, "git config core.autocrlf false && git config commit.gpgsign false");
    for (gint n = 1 + pick(7); n > 0; n--) write_file(root, NAMES[pick(G_N_ELEMENTS(NAMES))]);
    gboolean committed = pick(5) != 0;
    if (committed) run(root, "git add -A && git -c user.name=I -c user.email=i@e commit -q -m first");
    if (committed && pick(5) == 0) {
        run(root, "git checkout -q -b other && echo theirs > a.txt && git add -A && "
                  "git -c user.name=I -c user.email=i@e commit -q -m other && git checkout -q main && "
                  "echo ours > a.txt && git add -A && git -c user.name=I -c user.email=i@e commit -q -m main && "
                  "git -c user.name=I -c user.email=i@e merge -q other");
        switch (pick(3)) {
        case 0: run(root, "echo resolved > a.txt && git add a.txt"); break;
        case 1: run(root, "git checkout -q --ours a.txt && git add a.txt"); break; /* the tree of HEAD */
        default: break;
        }
    }
    if (pick(3) == 0) { /* hooks talk before the hash (git only: libgit2 runs none) */
        run(root, "printf '#!/bin/sh\\necho hook says hi\\n' > .git/hooks/post-commit && chmod +x .git/hooks/post-commit");
    }
    if (pick(2)) write_file(root, pick(2) ? "b.c" : "star*.c"); /* for the "*.c" path */
    if (pick(12) == 0) run(root, "touch .git/index.lock"); /* every write fails */
    if (pick(10) == 0) run(root, "mkdir -p .git/refs/heads && touch .git/refs/heads/main.lock"); /* commits fail */
    for (gint n = pick(8); n > 0; n--) {
        const gchar* name = NAMES[pick(G_N_ELEMENTS(NAMES))];
        gchar* path = g_build_filename(root, name, NULL);
        switch (pick(6)) {
        case 0: g_unlink(path); break;
        case 1: {
            gchar* qn = quoted(name);
            gchar* cmd = g_strdup_printf("git add -- %s", qn);
            run(root, cmd);
            g_free(cmd);
            g_free(qn);
            break;
        }
        case 2:
            g_unlink(path);
            if (symlink("a.txt", path) != 0) g_printerr("symlink failed\n");
            break;
        case 3: write_file(root, pick(2) ? "new/n.txt" : "n2.txt"); break;
        default: write_file(root, name); break;
        }
        g_free(path);
    }
}

/* The state of a copy, its folder written "ROOT" */
static void dump_state(GString* out, const gchar* root) {
    gchar* s = sh(root, "git status --porcelain=v1 -uall; echo ==; git ls-files -s; echo ==; "
                        "git log --all --format='%T|%P|%an|%cn|%B' 2>/dev/null | "
                        "sed -E 's/^([0-9a-f]{40})\\|([0-9a-f ]*)\\|/\\1|parents:\\2|/'; echo ==; "
                        "test -e .git/MERGE_HEAD && echo merging; "
                        "find . -path ./.git -prune -o -type f -print -exec cat {} \\; | sort");
    /* the parents' ids depend on the commit dates: count them */
    gchar** lines = g_strsplit(s, "\n", -1);
    for (gint i = 0; lines[i] != NULL; i++) {
        gchar* p = strstr(lines[i], "|parents:");
        if (p != NULL) {
            gchar* end = strchr(p + 9, '|');
            gint n = 0;
            for (gchar* x = p + 9; end != NULL && x < end; x++) n += *x == ' ';
            gboolean any = end != NULL && end > p + 9;
            g_string_append_len(out, lines[i], p - lines[i]);
            g_string_append_printf(out, "|parents=%d%s\n", any ? n + 1 : 0, end != NULL ? end : "");
        } else {
            g_string_append_printf(out, "%s\n", lines[i]);
        }
    }
    g_strfreev(lines);
    g_free(s);
}

static void dump_error(GString* out, GError* error, const gchar* root) {
    if (error == NULL) {
        g_string_append(out, " error=none");
        return;
    }
    gchar** parts = g_strsplit(error->message, root, -1);
    gchar* msg = g_strjoinv("ROOT", parts);
    g_strfreev(parts);
    g_string_append_printf(out, " error=%s/%d/%s", g_quark_to_string(error->domain), error->code, msg);
    g_free(msg);
    g_error_free(error);
}

/* A local commit's hash: its length and whether HEAD starts with it */
static void dump_hash(GString* out, const gchar* result, const gchar* root, gboolean remote) {
    if (result == NULL) {
        g_string_append(out, " result=NULL");
        return;
    }
    if (remote || result[0] == '\0' || !g_ascii_isxdigit(result[0])) {
        g_string_append_printf(out, " result=[%s]", result);
        return;
    }
    gchar* head = sh(root, "git rev-parse HEAD");
    g_string_append_printf(out, " hash len=%zu of HEAD=%d", strlen(result), g_str_has_prefix(head, result));
    g_free(head);
}

typedef struct {
    gint op;     /* 0 stage, 1 unstage, 2 discard, 3 commit, 4 amend, 5 head message */
    gboolean async;
    gboolean elsewhere; /* a folder that is not a work tree */
    gchar** paths;
    gchar* message;
} Write;

static gchar* async_result;
static GError* async_error;
static gboolean async_done;

static void on_write(GObject* source, GAsyncResult* res, gpointer data) {
    (void)source;
    async_result = (GPOINTER_TO_INT(data) ? git_write_finish : c_git_write_finish)(res, &async_error);
    async_done = TRUE;
}

static void run_write(int side, const Write* w, const gchar* top, gboolean remote, const gchar* real, GString* out) {
    const gchar* const* paths = (const gchar* const*)w->paths;
    gchar* root = w->elsewhere ? g_build_filename(top, "d", NULL) : g_strdup(top);
    GError* error = NULL;
    gchar* result = NULL;
    if (w->async) {
        async_done = FALSE;
        async_result = NULL;
        async_error = NULL;
        (side ? git_write_async : c_git_write_async)(root, (GitWriteOp)w->op, paths, w->message, NULL, on_write,
                                                     GINT_TO_POINTER(side));
        while (!async_done) g_main_context_iteration(NULL, TRUE);
        result = async_result;
        error = async_error;
    } else {
        switch (w->op) {
        case 0:
        case 1:
        case 2: {
            gboolean (*f)(const gchar*, const gchar* const*, GError**) =
                w->op == 0   ? (side ? git_stage_paths : c_git_stage_paths)
                : w->op == 1 ? (side ? git_unstage_paths : c_git_unstage_paths)
                             : (side ? git_discard_paths : c_git_discard_paths);
            result = f(root, paths, &error) ? g_strdup("ok") : NULL;
            break;
        }
        case 3:
        case 4: result = (side ? git_commit_staged : c_git_commit_staged)(root, w->message, w->op == 4, &error); break;
        default: result = (side ? git_head_message : c_git_head_message)(root); break;
        }
    }
    gchar* shown = w->message != NULL ? g_strescape(w->message, NULL) : g_strdup("NULL");
    g_string_append_printf(out, "\nop %d async %d message [%s]:", w->op, w->async, shown);
    g_free(shown);
    if (w->op == 3 || w->op == 4) {
        dump_hash(out, result, real, remote);
    } else {
        g_string_append_printf(out, " result=%s", result != NULL ? result : "NULL");
    }
    dump_error(out, error, real);
    g_free(result);
    g_free(root);
    g_string_append(out, "\n");
    dump_state(out, real);
}

static gchar** random_paths(void) {
    if (pick(10) == 0) return NULL;
    gint n = pick(4);
    gchar** v = g_new0(gchar*, n + 1);
    for (gint i = 0; i < n; i++) {
        switch (pick(9)) {
        case 0: v[i] = g_strdup("d"); break;
        case 1: v[i] = g_strdup("missing.txt"); break;
        case 2: v[i] = g_strdup("new"); break;
        case 3:
        case 4: v[i] = g_strdup("*.c"); break;
        default: v[i] = g_strdup(NAMES[pick(G_N_ELEMENTS(NAMES))]); break;
        }
    }
    return v;
}

static gchar* random_message(void) {
    static const gchar* const M[] = { "", "  \n\n", "# only a comment\n", "Fix it", "Title\n\nBody  \n\n\n", "Fix", "More",
                                      "Line\r\nCRLF\r\n", "  lead\n# drop\nkeep  \n", "été ☃", NULL };
    return g_strdup(M[pick(G_N_ELEMENTS(M))]);
}

static gint differences, comparisons;

static void compare(const gchar* what, gint round, GString* a, GString* b) {
    comparisons++;
    if (strcmp(a->str, b->str) != 0) {
        differences++;
        printf("DIFF round %d %s\n--- C:%s\n--- Rust:%s\n", round, what, a->str, b->str);
    }
}

static void pure_round(gint round) {
    for (gint i = 0; i < 20; i++) {
        gchar* m = random_message();
        if (pick(2)) {
            gchar* x = g_strdup_printf("%s\n# c\n\n  x \t\n%s", m ? m : "", pick(2) ? "\n\n" : "");
            g_free(m);
            m = x;
        }
        gchar* a = c_git_stage_clean_message(m);
        gchar* b = git_stage_clean_message(m);
        comparisons++;
        if (strcmp(a, b) != 0) {
            differences++;
            printf("DIFF round %d clean [%s]: [%s] [%s]\n", round, m ? m : "NULL", a, b);
        }
        g_free(a);
        g_free(b);
        g_free(m);
        gchar** paths = random_paths();
        const gchar* const* p = (const gchar* const*)paths;
        gchar* ca[4] = { c_git_stage_remote_command(p), c_git_unstage_remote_command(p),
                         c_git_discard_remote_command(p), c_git_commit_remote_command(i % 2) };
        gchar* ra[4] = { git_stage_remote_command(p), git_unstage_remote_command(p), git_discard_remote_command(p),
                         git_commit_remote_command(i % 2) };
        for (int k = 0; k < 4; k++) {
            comparisons++;
            if (strcmp(ca[k], ra[k]) != 0) {
                differences++;
                printf("DIFF round %d command %d: [%s] [%s]\n", round, k, ca[k], ra[k]);
            }
            g_free(ca[k]);
            g_free(ra[k]);
        }
        g_strfreev(paths);
    }
}

static gboolean is_ssh_call(int argc, char** argv) {
    for (int i = 1; i < argc - 1; i++) {
        if (strstr(argv[i], HOST) != NULL) return TRUE;
    }
    return FALSE;
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        if (strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0) {
            Server s = { .fd = 0, .out_fd = 1 };
            server_main(&s);
            return 0;
        }
        execl("/bin/sh", "sh", "-c", argv[argc - 1], (char*)NULL);
        return 127;
    }
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rounds> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    /* libgit2 set up before the first call of either side: before it,
     * git_message_prettify() fails (the first of them would see it) */
    git_lib_ready();
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    g_mkdir_with_parents(argv[3], 0755);
    work = g_canonicalize_filename(argv[3], NULL);
    gchar* home = g_build_filename(work, "home", NULL);
    g_mkdir_with_parents(home, 0755);
    g_setenv("HOME", home, TRUE);
    g_setenv("XDG_CONFIG_HOME", home, TRUE);
    g_setenv("GIT_CONFIG_NOSYSTEM", "1", TRUE);
    g_setenv("GIT_AUTHOR_DATE", "2026-01-02T03:04:05Z", TRUE);
    g_setenv("GIT_COMMITTER_DATE", "2026-01-02T03:04:05Z", TRUE);
    gchar* program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE);
    gchar* runtime = g_build_filename(work, "run", NULL);
    g_mkdir(runtime, 0700);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE);
    g_setenv("XDG_CACHE_HOME", runtime, TRUE);
    const SshTarget target = { .host = HOST };
    gchar* sock = ssh_session_control_path(&target);
    g_file_set_contents(sock, "", 0, NULL);
    gchar* base = g_build_filename(work, "base", NULL);
    gchar* local[2] = { g_build_filename(work, "l0", NULL), g_build_filename(work, "l1", NULL) };
    gchar* real[2] = { g_build_filename(work, "r0", NULL), g_build_filename(work, "r1", NULL) };
    const gchar* mount[2] = { "/virtual/g0", "/virtual/g1" };
    for (int side = 0; side < 2; side++) vfs_mount(mount[side], &target, real[side]);
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    for (gint round = 0; round < rounds; round++) {
        make_repo(base);
        for (int side = 0; side < 2; side++) {
            gchar* qb = quoted(base);
            gchar* ql = quoted(local[side]);
            gchar* qr = quoted(real[side]);
            gchar* c = g_strdup_printf("rm -rf %s %s && cp -a %s %s && cp -a %s %s", ql, qr, qb, ql, qb, qr);
            run(NULL, c);
            g_free(c);
            g_free(qb);
            g_free(ql);
            g_free(qr);
        }
        gint nwrites = 1 + pick(9);
        Write* writes = g_new0(Write, nwrites);
        for (gint i = 0; i < nwrites; i++) {
            writes[i].op = pick(6);
            writes[i].async = pick(4) == 0;
            writes[i].elsewhere = pick(15) == 0;
            writes[i].paths = random_paths();
            writes[i].message = random_message();
        }
        for (int remote = 0; remote < 2; remote++) {
            GString* outs[2];
            for (int side = 0; side < 2; side++) {
                outs[side] = g_string_new(NULL);
                const gchar* root = remote ? mount[side] : local[side];
                const gchar* dir = remote ? real[side] : local[side];
                for (gint i = 0; i < nwrites; i++) run_write(side, &writes[i], root, remote, dir, outs[side]);
            }
            /* the mount points differ */
            gchar* fixed = g_strdup(outs[1]->str);
            for (gchar* p = fixed; (p = strstr(p, "/virtual/g1")) != NULL; p++) p[10] = '0';
            g_string_assign(outs[1], fixed);
            g_free(fixed);
            if (verbose) printf("round %d remote %d:%s\n", round, remote, outs[0]->str);
            compare(remote ? "remote" : "local", round, outs[0], outs[1]);
            g_string_free(outs[0], TRUE);
            g_string_free(outs[1], TRUE);
        }
        for (gint i = 0; i < nwrites; i++) {
            g_strfreev(writes[i].paths);
            g_free(writes[i].message);
        }
        g_free(writes);
        pure_round(round);
    }
    vfs_shutdown();
    printf("%d rounds, %d comparisons, %d differences\n", rounds, comparisons, differences);
    return differences == 0 ? 0 : 1;
}

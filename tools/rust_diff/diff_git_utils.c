/* Differential test of git_utils (tools/rust_difftest.sh src/git/git_utils.c):
 * the old C (c_*) and the Rust on the same repositories and inputs.
 *
 * Each round makes, with a shell script of random steps, a repository:
 * commits adding, changing, deleting, renaming (moves across folders too)
 * and copying files, binary files, long and UTF-8 names (diffstat cut),
 * big changes (graph scaling), messages with blank lines, trailing spaces
 * or none, a merge commit, branches, a clone with an upstream ahead and
 * behind, a detached HEAD, a merge conflict, staged, modified, deleted,
 * untracked and ignored files, a worktree (its .git a "gitdir:" file), a
 * nested repository. Compared on it:
 * - find_git_root, git_relative_path, git_resolve_dir, git_read_branch,
 *   git_read_head_blob of random paths (missing, relative, ".git" inside,
 *   doubled or trailing separators, outside any repository);
 * - scan_git_statuses (of the repositories, of the folder above them),
 *   git_list_branches, git_read_ahead_behind;
 * - git_show_commit of every commit and of random revisions;
 * - git_list_files_by_kind and git_list_files, with and without ignored
 *   files, stopped after 0 to n files or not;
 * - git_checkout_branch on two copies of the clone (local, remote, missing
 *   branches; a dirty tree that blocks it), then the branch and statuses.
 * Pure inputs: git_path_prefix, git_relative_date, git_parse_porcelain of
 * random porcelain (cut short, renames, every XY pair, branch lines).
 *
 * usage: run <rounds> <seed> <work dir> */
#include "git/git_utils.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gchar* c_find_git_root(const gchar* start_dir);
gchar* c_git_relative_path(const gchar* path);
gchar* c_git_path_prefix(const gchar* top, const gchar* path);
gchar* c_git_resolve_dir(const gchar* git_root);
gchar* c_git_read_branch(const gchar* dir);
GPtrArray* c_git_list_branches(const gchar* dir);
gboolean c_git_checkout_branch(const gchar* dir, const gchar* branch_name, gchar** error_msg);
gboolean c_git_read_ahead_behind(const gchar* dir, guint* ahead, guint* behind);
GHashTable* c_scan_git_statuses(const gchar* dir);
GHashTable* c_git_parse_porcelain(const gchar* git_root, const gchar* data, gsize len, gchar** branch,
                                  gboolean* has_upstream, guint* ahead, guint* behind);
gchar* c_git_read_head_blob(const gchar* path, gsize* len);
gchar* c_git_show_commit(const gchar* root, const gchar* hash);
gchar* c_git_relative_date(gint64 seconds);
gboolean c_git_list_files(const gchar* root, gboolean with_ignored, GitFileFunc func, gpointer data);
gboolean c_git_list_files_by_kind(const gchar* root, gboolean with_ignored, GitKindFunc func, gpointer data);
void c_git_branch_info_free(gpointer data);

static GRand* rnd;
static gint failures;
static gint checks;
static gint seen_rename, seen_bin, seen_cut, seen_merge, seen_conflict, seen_detached;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

static void fail(const gchar* what, const gchar* input, const gchar* c, const gchar* r) {
    if (failures++ < 20) {
        fprintf(stderr, "DIFF %s (%s)\n--- C:\n%s\n--- Rust:\n%s\n", what, input, c != NULL ? c : "(NULL)",
                r != NULL ? r : "(NULL)");
    }
}

/* Compare two new strings and free them */
static void same_str(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) fail(what, input, c, r);
    g_free(c);
    g_free(r);
}

static void sh(const gchar* dir, const gchar* script) {
    gchar* argv[] = { "sh", "-c", (gchar*)script, NULL };
    gint status = 0;
    g_spawn_sync(dir, argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL,
                 NULL, NULL, NULL, &status, NULL);
}

static gchar* sh_out(const gchar* dir, const gchar* script) {
    gchar* argv[] = { "sh", "-c", (gchar*)script, NULL };
    gchar* out = NULL;
    g_spawn_sync(dir, argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, &out, NULL, NULL,
                 NULL);
    return out != NULL ? out : g_strdup("");
}

static gint by_text(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

/* A table as sorted "key=value" lines */
static gchar* table_text(GHashTable* t) {
    if (t == NULL) return NULL;
    GPtrArray* lines = g_ptr_array_new_with_free_func(g_free);
    GHashTableIter it;
    gpointer k, v;
    g_hash_table_iter_init(&it, t);
    while (g_hash_table_iter_next(&it, &k, &v)) g_ptr_array_add(lines, g_strdup_printf("%s=%s", (gchar*)k, (gchar*)v));
    g_ptr_array_sort(lines, by_text);
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < lines->len; i++) g_string_append_printf(s, "%s\n", (gchar*)lines->pdata[i]);
    g_ptr_array_free(lines, TRUE);
    g_hash_table_destroy(t);
    return g_string_free(s, FALSE);
}

static gchar* branches_text(GPtrArray* b) {
    if (b == NULL) return NULL;
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < b->len; i++) {
        const GitBranchInfo* info = b->pdata[i];
        g_string_append_printf(s, "%s %d %d\n", info->name, info->is_head, info->is_remote);
    }
    g_ptr_array_free(b, TRUE);
    return g_string_free(s, FALSE);
}

/* ---- file lists ---- */

typedef struct {
    GString* log;
    gint stop_after; /* -1: never */
    gint calls;
} ListLog;

static gboolean log_kind(const gchar* rel, GitFileKind kind, gpointer data) {
    ListLog* l = data;
    g_string_append_printf(l->log, "%d %s\n", kind, rel);
    l->calls++;
    return l->stop_after < 0 || l->calls < l->stop_after;
}

static gboolean log_file(const gchar* rel, gpointer data) {
    return log_kind(rel, 9, data);
}

static void compare_lists(const gchar* root) {
    gboolean ignored = pick(2);
    gint stop = pick(3) == 0 ? pick(12) : -1;
    gboolean by_kind = pick(3) != 0;
    ListLog c = { g_string_new(NULL), stop, 0 }, r = { g_string_new(NULL), stop, 0 };
    gboolean ok_c = by_kind ? c_git_list_files_by_kind(root, ignored, log_kind, &c)
                            : c_git_list_files(root, ignored, log_file, &c);
    gboolean ok_r = by_kind ? git_list_files_by_kind(root, ignored, log_kind, &r)
                            : git_list_files(root, ignored, log_file, &r);
    g_string_append_printf(c.log, "-> %d", ok_c);
    g_string_append_printf(r.log, "-> %d", ok_r);
    gchar* input = g_strdup_printf("%s ignored=%d stop=%d kind=%d", root, ignored, stop, by_kind);
    same_str("list_files", input, g_string_free(c.log, FALSE), g_string_free(r.log, FALSE));
    g_free(input);
}

/* ---- repositories ---- */

static const gchar* const DIRS[] = { "", "src/", "src/deep/", "docs/", "a/b/c/", "très/", "build/" };
static const gchar* const NAMES[] = { "main.c", "x", "README.md", "a.txt", "données.csv", "img.bin",
                                      "a_rather_long_file_name_that_will_need_cutting_in_the_diffstat_view_x.txt",
                                      "ünïcödé_nämé_lóng_ënough_tö_bë_cüt_ïn_thë_stät_vïëw_fröm_ä_släsh.md" };

static gchar* rand_path(void) {
    return g_strconcat(DIRS[pick(G_N_ELEMENTS(DIRS))], NAMES[pick(G_N_ELEMENTS(NAMES))], NULL);
}

/* Shell lines writing random contents to path */
static void write_file(GString* s, const gchar* path) {
    gchar* dir = g_path_get_dirname(path);
    g_string_append_printf(s, "mkdir -p '%s'\n", dir);
    g_free(dir);
    switch (pick(6)) {
    case 0: g_string_append_printf(s, "head -c %d /dev/urandom > '%s'\n", pick(3) * 500, path); break;
    case 1: g_string_append_printf(s, "seq %d %d > '%s'\n", pick(50), pick(3000), path); break;
    case 2: g_string_append_printf(s, ": > '%s'\n", path); break;
    case 3: g_string_append_printf(s, "printf 'line\\r\\nsans fin' > '%s'\n", path); break;
    default: g_string_append_printf(s, "seq %d %d | sed 's/5/five/' >> '%s'\n", pick(20), pick(200), path); break;
    }
}

static const gchar* const MESSAGES[] = {
    "Plain subject", "Subject\n\nBody line\n\n\nafter blanks   \n", "", "  \n", "Trailing\t \n\n",
    "Multi\nline\nwithout blank", "Ünïcode méssage\n\n\xff\xfe invalid bytes",
};

static void commit(GString* s) {
    const gchar* m = MESSAGES[pick(G_N_ELEMENTS(MESSAGES))];
    gchar* q = g_strescape(m, NULL);
    g_string_append_printf(s, "g add -A . && printf '%%b' \"%s\" > ../msg && g commit -q --allow-empty "
                              "--allow-empty-message --cleanup=verbatim -F ../msg\n", q);
    g_free(q);
}

static gchar* make_script(void) {
    GString* s = g_string_new("export GIT_AUTHOR_DATE='2026-01-01T00:00:00+0130' "
                              "GIT_COMMITTER_DATE='2026-01-01T00:00:00+0130'\n"
                              "g() { git -c user.name='Ann Ö' -c user.email=a@x -c commit.gpgsign=false "
                              "-c init.defaultBranch=main -c core.quotepath=false \"$@\"; }\n"
                              "mkdir repo && cd repo && g init -q\n"
                              "printf '*.log\\nbuild/\\nignored_dir/\\n' > .gitignore\n");
    gint commits = 2 + pick(6);
    for (gint i = 0; i < commits; i++) {
        gint steps = i == 0 ? 4 + pick(6) : 1 + pick(6);
        for (gint k = 0; k < steps; k++) {
            gchar* p = rand_path();
            gint nth = 1 + pick(9);
            const gchar* tracked = "f=$(g ls-files | sed -n '%dp'); [ -n \"$f\" ] || f=$(g ls-files | head -1); ";
            switch (i == 0 ? 9 : pick(7)) {
            case 0: g_string_append_printf(s, tracked, nth); g_string_append(s, "g rm -q \"$f\"\n"); break;
            case 1: {
                gchar* q = rand_path();
                gchar* d = g_path_get_dirname(q);
                g_string_append_printf(s, tracked, nth);
                if (pick(2)) { /* the same name in another folder: "a/{b => }/c" */
                    g_string_append_printf(s, "q='%s'\"$(basename \"$f\")\"; ", DIRS[pick(G_N_ELEMENTS(DIRS))]);
                } else {
                    g_string_append_printf(s, "q='%s'; ", q);
                }
                g_string_append(s, "mkdir -p \"$(dirname \"$q\")\" && g mv -f \"$f\" \"$q\"");
                if (pick(2)) g_string_append(s, " && echo tail >> \"$q\"");
                g_string_append_c(s, '\n');
                g_free(d);
                g_free(q);
                break;
            }
            case 2: {
                gchar* q = rand_path();
                g_string_append_printf(s, tracked, nth);
                g_string_append_printf(s, "mkdir -p \"$(dirname '%s')\" && cp \"$f\" '%s' && echo more >> '%s'\n", q,
                                       q, q);
                g_free(q);
                break;
            }
            default: write_file(s, p); break;
            }
            g_free(p);
        }
        commit(s);
        if (i == 1 && pick(2)) {
            g_string_append(s, "g checkout -q -b side && echo side > side.txt && g add side.txt && "
                               "g commit -qm side && g checkout -q main && echo m >> main_only.txt && g add -A && "
                               "g commit -qm main2 && g merge -q --no-edit side\n");
        }
    }
    if (pick(3) != 0) { /* moves of every shape git prints: "src/{ => deep}/m.c", "a/{b/c => }/x.txt" */
        static const gchar* const MOVES[][2] = { { "src/m.c", "src/deep/m.c" }, { "a/b/c/x.txt", "a/x.txt" },
                                                 { "top.txt", "d/top.txt" },     { "p/q/r.txt", "p/s/r.txt" },
                                                 { "k/l.txt", "k/l2.txt" },      { "u/v.txt", "w/v.txt" } };
        GString* moves = g_string_new(NULL);
        for (guint k = 0; k < G_N_ELEMENTS(MOVES); k++) {
            if (pick(2)) continue;
            g_string_append_printf(s, "mkdir -p \"$(dirname %s)\" && seq %u 300 > %s\n", MOVES[k][0], k, MOVES[k][0]);
            g_string_append_printf(moves, "mkdir -p \"$(dirname %s)\" && g mv %s %s\n", MOVES[k][1], MOVES[k][0],
                                   MOVES[k][1]);
        }
        g_string_append_printf(s, "g add -A && g commit -qm pre\n%sg commit -qm moves\n", moves->str);
        g_string_free(moves, TRUE);
    }
    if (pick(2)) g_string_append(s, "g branch feature && g branch Zeta && g branch alpha\n");
    if (pick(2)) g_string_append(s, "g tag v1\n");
    /* the clone: upstream ahead and behind */
    g_string_append(s, "cd .. && g clone -q repo clone && cd repo && echo up >> up.txt && g add up.txt && "
                       "g commit -qm up && cd ../clone && g fetch -q\n");
    if (pick(2)) g_string_append(s, "echo local >> local.txt && g add local.txt && g commit -qm local\n");
    if (pick(3) == 0) g_string_append(s, "g checkout -q --detach HEAD~0\n");
    g_string_append(s, "cd ../repo\n");
    /* work tree state */
    gint dirt = pick(8);
    for (gint k = 0; k < dirt; k++) {
        gchar* p = rand_path();
        switch (pick(7)) {
        case 0: g_string_append_printf(s, "rm -f '%s'\n", p); break;
        case 3: /* deleted from the index, left in the work tree */
            g_string_append_printf(s, "f=$(git ls-files | sed -n '%dp'); [ -n \"$f\" ] && git rm -q --cached \"$f\"\n",
                                   1 + pick(9));
            break;
        case 1: write_file(s, p); g_string_append_printf(s, "g add '%s'\n", p); break;
        case 2:
            g_string_append_printf(s, "f=$(git ls-files | sed -n '%dp'); [ -n \"$f\" ] && git mv -f \"$f\" renamed_%d.txt\n",
                                   1 + pick(9), k);
            break;
        default: write_file(s, p); break;
        }
        g_free(p);
    }
    g_string_append(s, "mkdir -p ignored_dir/in untracked/deep && echo i > ignored_dir/in/f && echo l > x.log && "
                       "echo u > untracked/deep/u.txt\n");
    if (pick(3) == 0) {
        g_string_append(s, "g stash -q -u; g checkout -q -b conflict && echo a > cf.txt && g add cf.txt && "
                           "g commit -qm a && g checkout -q main && echo b > cf.txt && g add cf.txt && "
                           "g commit -qm b && g merge -q conflict\n");
    }
    if (pick(2)) g_string_append(s, "g worktree add -q ../wt feature 2>/dev/null || g worktree add -q ../wt -b wtb\n");
    if (pick(2)) g_string_append(s, "mkdir -p nested && cd nested && g init -q && echo n > n.txt && cd ..\n");
    if (pick(3) == 0) g_string_append(s, "g checkout -q --detach\n");
    return g_string_free(s, FALSE);
}

static const gchar* const SUBS[] = { "", "/", "/src", "/src/deep/", "/missing", "/.git", "/.git/refs",
                                     "//src", "/nested", "/untracked/deep", "/a/b/c", "/build", "/très",
                                     "/main.c", "/src/main.c", "/x", "/README.md", "/données.csv", "/up.txt" };
static const gchar* const BASES[] = { "repo", "clone", "wt", "", "repo/nested" };

static gchar* rand_repo_path(const gchar* work) {
    if (pick(15) == 0) {
        static const gchar* const ODD[] = { "", "/", ".", "relative/path", "/nonexistent/x", "/proc", ".git" };
        return g_strdup(ODD[pick(G_N_ELEMENTS(ODD))]);
    }
    return g_strconcat(work, "/", BASES[pick(G_N_ELEMENTS(BASES))], SUBS[pick(G_N_ELEMENTS(SUBS))], NULL);
}

static void compare_paths(const gchar* work) {
    for (gint i = 0; i < 40; i++) {
        gchar* p = rand_repo_path(work);
        same_str("find_git_root", p, c_find_git_root(p), find_git_root(p));
        same_str("relative_path", p, c_git_relative_path(p), git_relative_path(p));
        same_str("resolve_dir", p, c_git_resolve_dir(p), git_resolve_dir(p));
        same_str("read_branch", p, c_git_read_branch(p), git_read_branch(p));
        gsize lc = 99, lr = 98;
        gchar* bc = c_git_read_head_blob(p, &lc);
        gchar* br = git_read_head_blob(p, &lr);
        if (lc != lr) fail("head_blob len", p, "", "");
        same_str("head_blob", p, bc, br);
        if (pick(4) == 0) {
            gchar* st = table_text(c_scan_git_statuses(p));
            seen_conflict += st != NULL && strstr(st, ">!<") != NULL;
            same_str("statuses", p, st, table_text(scan_git_statuses(p)));
            gchar* bt = branches_text(c_git_list_branches(p));
            seen_detached += bt != NULL && strstr(bt, "detached") != NULL;
            same_str("branches", p, bt, branches_text(git_list_branches(p)));
            guint ac = 7, bhc = 7, ar = 8, bhr = 8;
            gboolean oc = c_git_read_ahead_behind(p, &ac, &bhc), orr = git_read_ahead_behind(p, &ar, &bhr);
            same_str("ahead_behind", p, g_strdup_printf("%d %u %u", oc, ac, bhc),
                     g_strdup_printf("%d %u %u", orr, ar, bhr));
        }
        g_free(p);
    }
    same_str("head_blob NULL", "", c_git_read_head_blob(NULL, &(gsize){0}), git_read_head_blob(NULL, &(gsize){0}));
    same_str("statuses NULL", "", table_text(c_scan_git_statuses(NULL)), table_text(scan_git_statuses(NULL)));
    same_str("branches NULL", "", branches_text(c_git_list_branches(NULL)), branches_text(git_list_branches(NULL)));
}

static void compare_show(const gchar* work) {
    gchar* root = g_strconcat(work, "/repo", NULL);
    gchar* revs = sh_out(root, "git rev-list --all 2>/dev/null; git stash list --format=%H 2>/dev/null");
    gchar** lines = g_strsplit(revs, "\n", -1);
    for (gint i = 0; lines[i] != NULL; i++) {
        if (lines[i][0] == '\0') continue;
        gchar* c = c_git_show_commit(root, lines[i]);
        if (c != NULL) {
            seen_rename += strstr(c, " => ") != NULL;
            seen_bin += strstr(c, " Bin ") != NULL;
            seen_cut += strstr(c, " .../") != NULL || strstr(c, " ...") != NULL;
            seen_merge += strstr(c, "\nMerge:") != NULL;
        }
        same_str("show_commit", lines[i], c, git_show_commit(root, lines[i]));
    }
    static const gchar* const SPECS[] = { "HEAD", "HEAD~1", "main", "v1", "nope", "", "HEAD^{tree}", "side" };
    const gchar* spec = SPECS[pick(G_N_ELEMENTS(SPECS))];
    same_str("show_commit spec", spec, c_git_show_commit(root, spec), git_show_commit(root, spec));
    same_str("show_commit NULL", "", c_git_show_commit(root, NULL), git_show_commit(root, NULL));
    gchar* bad = g_strconcat(work, "/nowhere", NULL);
    same_str("show_commit bad root", bad, c_git_show_commit(bad, "HEAD"), git_show_commit(bad, "HEAD"));
    g_free(bad);
    g_strfreev(lines);
    g_free(revs);
    g_free(root);
}

static void compare_checkout(const gchar* work) {
    sh(work, "rm -rf co_c co_r && cp -a clone co_c && cp -a clone co_r");
    static const gchar* const BRANCHES[] = { "main", "origin/main", "origin/side", "side", "feature",
                                             "origin/feature", "nope", "", "HEAD", "origin/nope" };
    if (pick(2)) sh(work, "for d in co_c co_r; do seq 1 9 > $d/up.txt; done"); /* blocks a checkout */
    gint n = 1 + pick(3);
    for (gint k = 0; k < n; k++) {
        const gchar* b = BRANCHES[pick(G_N_ELEMENTS(BRANCHES))];
        gchar* sub = pick(4) == 0 ? g_strdup("/missing") : g_strdup("");
        gchar* dc = g_strconcat(work, "/co_c", sub, NULL);
        gchar* dr = g_strconcat(work, "/co_r", sub, NULL);
        gchar* ec = NULL;
        gchar* er = NULL;
        gboolean null_branch = pick(10) == 0;
        gboolean give_err = pick(5) != 0;
        gboolean oc = c_git_checkout_branch(dc, null_branch ? NULL : b, give_err ? &ec : NULL);
        gboolean orr = git_checkout_branch(dr, null_branch ? NULL : b, give_err ? &er : NULL);
        if (g_getenv("DIFF_TRACE") != NULL) printf("checkout %s%s: %d %s\n", b, sub, oc, ec != NULL ? ec : "-");
        same_str("checkout", b, g_strdup_printf("%d %s", oc, ec != NULL ? ec : "-"),
                 g_strdup_printf("%d %s", orr, er != NULL ? er : "-"));
        g_free(ec);
        g_free(er);
        same_str("checkout branch", b, c_git_read_branch(dc), git_read_branch(dr));
        g_free(sub);
        g_free(dc);
        g_free(dr);
    }
    gchar* dc = g_strconcat(work, "/co_c", NULL);
    gchar* dr = g_strconcat(work, "/co_r", NULL);
    gchar* tc = table_text(c_scan_git_statuses(dc));
    gchar* tr = table_text(scan_git_statuses(dr));
    /* the same statuses, the folder name aside */
    gchar** parts = tc != NULL ? g_strsplit(tc, "/co_c", -1) : NULL;
    gchar* fix = parts != NULL ? g_strjoinv("/co_r", parts) : NULL;
    g_strfreev(parts);
    same_str("checkout statuses", "", fix, tr);
    g_free(tc);
    g_free(dc);
    g_free(dr);
}

/* ---- pure inputs ---- */

static void compare_prefix(void) {
    static const gchar* const T[] = { "", "/", "/a", "/a/", "/a/b", "/ab", "//", "/a//b/", "/a\\b", "a" };
    for (gint i = 0; i < 30; i++) {
        gchar* top = g_strdup(T[pick(G_N_ELEMENTS(T))]);
        gchar* path = g_strconcat(T[pick(G_N_ELEMENTS(T))], T[pick(G_N_ELEMENTS(T))], NULL);
        gchar* input = g_strdup_printf("%s | %s", top, path);
        same_str("path_prefix", input, c_git_path_prefix(top, path), git_path_prefix(top, path));
        g_free(input);
        g_free(top);
        g_free(path);
    }
}

static void compare_dates(void) {
    for (gint i = 0; i < 60; i++) {
        gint64 s;
        switch (pick(6)) {
        case 0: s = pick(200) - 20; break;
        case 1: s = pick(200000); break;
        case 2: s = (gint64)pick(400) * 86400 + pick(86400); break;
        case 3: s = (gint64)pick(2200) * 86400 + pick(86400); break;
        case 4: s = (gint64)g_rand_int(rnd) * pick(100000); break;
        default: {
            static const gint64 EDGE[] = { 89, 90, 5369, 5370, 5400, 127800, 129600, 1166400, 1209600, 6004800,
                                           6048000, 31492800, 31536000, 157680000, 157723200, G_MAXINT64 / 2 };
            s = EDGE[pick(G_N_ELEMENTS(EDGE))] + pick(3) - 1;
        }
        }
        gchar* input = g_strdup_printf("%" G_GINT64_FORMAT, s);
        same_str("relative_date", input, c_git_relative_date(s), git_relative_date(s));
        g_free(input);
    }
}

static void compare_porcelain(const gchar* work) {
    static const gchar XY[] = " MADRCU?!T";
    static const gchar* const BRANCH[] = {
        "## main", "## main...origin/main", "## main...origin/main [ahead 1, behind 22]",
        "## No commits yet on dev", "## Initial commit on x...y [behind 3]", "## HEAD (no branch)",
        "## feat [gone]", "## a...b [ahead 18446744073709551617]", "## ", "##x", "## a b...c",
    };
    static const gchar* const P[] = { "f.c", "src/a.c", "dir/", "a/b/c/", "/", "", "très/ü.txt", "x\\y", "./z" };
    for (gint i = 0; i < 20; i++) {
        GString* d = g_string_new(NULL);
        gint n = pick(12);
        for (gint k = 0; k < n; k++) {
            if (pick(5) == 0) {
                g_string_append(d, BRANCH[pick(G_N_ELEMENTS(BRANCH))]);
            } else {
                g_string_append_c(d, XY[pick(sizeof XY - 1)]);
                g_string_append_c(d, XY[pick(sizeof XY - 1)]);
                g_string_append_c(d, pick(10) == 0 ? 'x' : ' ');
                if (pick(10) != 0) g_string_append(d, P[pick(G_N_ELEMENTS(P))]);
                if (pick(3) == 0) {
                    g_string_append_c(d, '\0');
                    g_string_append(d, P[pick(G_N_ELEMENTS(P))]);
                }
            }
            g_string_append_c(d, '\0');
        }
        gsize len = d->len;
        if (len > 0 && pick(4) == 0) len -= 1 + pick((gint)len);
        static const gchar* const ROOTS[] = { "/r", "/r/", "rel", "/r//s" };
        gchar* root = pick(3) == 0 ? g_strdup(ROOTS[pick(G_N_ELEMENTS(ROOTS))]) : g_strconcat(work, "/repo", NULL);
        gchar *bc = NULL, *br = NULL;
        gboolean uc = 5, ur = 6;
        guint ac = 1, hc = 1, ar = 2, hr = 2;
        gchar* tc = table_text(c_git_parse_porcelain(root, d->str, len, &bc, &uc, &ac, &hc));
        gchar* tr = table_text(git_parse_porcelain(root, d->str, len, &br, &ur, &ar, &hr));
        gchar* input = g_strescape(d->str, NULL);
        same_str("porcelain", input, tc, tr);
        same_str("porcelain branch", input, g_strdup_printf("%s %d %u %u", bc ? bc : "-", uc, ac, hc),
                 g_strdup_printf("%s %d %u %u", br ? br : "-", ur, ar, hr));
        g_free(bc);
        g_free(br);
        g_free(input);
        g_free(root);
        g_string_free(d, TRUE);
    }
}

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rounds> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    g_setenv("GIT_CONFIG_NOSYSTEM", "1", TRUE);
    g_setenv("TZ", "UTC", TRUE);
    gchar* work = g_canonicalize_filename(argv[3], NULL);
    g_mkdir_with_parents(work, 0755);
    gchar* home = g_strconcat(work, "/home", NULL);
    g_mkdir_with_parents(home, 0755);
    g_setenv("HOME", home, TRUE);
    for (gint round = 0; round < rounds; round++) {
        gchar* dir = g_strdup_printf("%s/r%d", work, round % 2);
        gchar* clean = g_strdup_printf("chmod -R u+rwx '%s' 2>/dev/null; rm -rf '%s'; mkdir -p '%s'", dir, dir, dir);
        sh(NULL, clean);
        g_free(clean);
        gchar* script = make_script();
        if (g_getenv("DIFF_SCRIPT") != NULL) printf("%s\n", script);
        sh(dir, script);
        g_free(script);
        compare_prefix();
        compare_dates();
        compare_porcelain(dir);
        compare_paths(dir);
        compare_show(dir);
        for (gint k = 0; k < 4; k++) {
            gchar* root = g_strconcat(dir, "/", BASES[pick(G_N_ELEMENTS(BASES))], NULL);
            compare_lists(root);
            g_free(root);
        }
        compare_checkout(dir);
        g_free(dir);
    }
    printf("%d rounds, %d checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) {
        printf("seen: rename %d, binary %d, cut %d, merge %d, conflict %d, detached %d\n", seen_rename, seen_bin,
               seen_cut, seen_merge, seen_conflict, seen_detached);
    }
    g_free(home);
    g_free(work);
    return failures == 0 ? 0 : 1;
}

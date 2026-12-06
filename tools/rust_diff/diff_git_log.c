/* Differential test of git_log (tools/rust_difftest.sh src/git/git_log.c):
 * the old C (c_git_log_words, c_git_read_log) and the Rust on the same
 * inputs. git_log_words() on random text (spaces, tabs, UTF-8 with case,
 * invalid bytes). Each round builds a repository with libgit2: 0 to 40
 * commits (300 in some rounds, past the cancellable's step) on HEAD and
 * side branches, merges of 2 or 3 parents, messages with words, UTF-8,
 * invalid bytes and trailing blanks (\v too), authors with or without
 * name and email, dates from 1990 to two days ago (equal ones too), files
 * and folders added, changed, renamed, removed, and merges taking a file
 * from one parent; lightweight tags on commits and on a blob, remote refs.
 * Then 1 to 6 reads: root (the repository, NULL, a plain folder, a bare
 * repository, one without commits), skip, max, words from git_log_words()
 * (words of the messages, authors, hash prefixes), a path (NULL, a file, a
 * folder, a missing one, ""), all branches or not, a cancellable (NULL,
 * live, cancelled), more asked or not. Every field of every commit, the
 * order, NULL results and *more must be the same.
 *
 * usage: run <rounds> <seed> */
#include "git/git_log.h"

#include <git2.h>

#include <glib/gstdio.h>
#include <string.h>

gchar** c_git_log_words(const gchar* text);
GPtrArray* c_git_read_log(const gchar* root, guint skip, guint max, gchar** words, const gchar* path,
                          gboolean all_branches, GCancellable* cancellable, gboolean* more);

static GRand* rnd;
static guint64 checks, differences;
static gchar* tmp;
static guint64 logs_null, logs_empty, logs_full, commits_seen, merges_seen, with_more; /* DIFF_VERBOSE */

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 10) g_print("DIFF %s round %u\n  C:    %s\n  Rust: %s\n", what, round, c, r);
    }
}

static const gchar* vocab[] = { "fix", "Fix", "ÉTÉ", "été", "bug", "add", "readme", "Alice", "bob", "@example",
                                "merge", "x", "ß", "SS", "İ", "\xff", "\t", " ", "  " };

static gchar* random_text(gint words) {
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < words; i++) {
        if (i > 0) g_string_append_c(s, pick(4) == 0 ? '\t' : ' ');
        g_string_append(s, vocab[pick(G_N_ELEMENTS(vocab))]);
    }
    return g_string_free(s, FALSE);
}

static gchar* strv_text(gchar** v) {
    if (v == NULL) return g_strdup("NULL");
    GString* s = g_string_new(NULL);
    for (gchar** w = v; *w != NULL; w++) g_string_append_printf(s, "[%s]", *w);
    return g_string_free(s, FALSE);
}

static void test_words(guint round) {
    gchar* text = pick(10) == 0 ? NULL : random_text(pick(6));
    gchar** a = c_git_log_words(text);
    gchar** b = git_log_words(text);
    gchar* ta = strv_text(a);
    gchar* tb = strv_text(b);
    same("words", round, ta, tb);
    g_free(ta);
    g_free(tb);
    g_strfreev(a);
    g_strfreev(b);
    g_free(text);
}

/* --- A random repository --------------------------------------------- */

static const gchar* paths[] = { "a.txt", "dir/b.txt", "dir/sub/c.txt", "d.txt", "dir/e.txt" };

typedef struct {
    git_repository* repo;
    GArray* commits; /* git_oid */
    GPtrArray* hashes;
    gint64 now;
} Repo;

/* A tree from the current files: files[i] NULL = absent */
static void write_tree(Repo* r, gchar** files, git_oid* out) {
    git_index* idx = NULL;
    git_index_new(&idx);
    for (guint i = 0; i < G_N_ELEMENTS(paths); i++) {
        if (files[i] == NULL) continue;
        git_oid blob;
        git_blob_create_from_buffer(&blob, r->repo, files[i], strlen(files[i]));
        git_index_entry e;
        memset(&e, 0, sizeof e);
        e.mode = GIT_FILEMODE_BLOB;
        e.path = paths[i];
        e.id = blob;
        git_index_add(idx, &e);
    }
    git_index_write_tree_to(out, idx, r->repo);
    git_index_free(idx);
}

static gchar* message(void) {
    GString* m = g_string_new(NULL);
    g_string_append(m, vocab[pick(11)]);
    g_string_append_c(m, ' ');
    g_string_append(m, vocab[pick(G_N_ELEMENTS(vocab))]);
    if (pick(3) == 0) g_string_append(m, "\n\nbody with Été and \xc3 bytes\n");
    static const gchar* tails[] = { " \n", "\n\n", "\t\v", "\v\n", " \r\n" };
    if (pick(3) == 0) g_string_append(m, tails[pick(5)]);
    else g_string_append_c(m, '\n');
    return g_string_free(m, FALSE);
}

static void commit(Repo* r, gchar** files, const git_oid* parents, gint n_parents, const gchar* ref, git_oid* out) {
    git_oid tree_id;
    write_tree(r, files, &tree_id);
    git_tree* tree = NULL;
    git_tree_lookup(&tree, r->repo, &tree_id);
    static const gchar* names[] = { "Alice", "bob", "Ève", "", "x\xff" };
    static const gchar* emails[] = { "alice@example.org", "bob@example", "", "E@EXAMPLE.ORG" };
    gint64 when = pick(4) == 0 && r->commits->len > 0 ? 1600000000 : 631152000 + (gint64)g_rand_double_range(rnd, 0, r->now - 2 * 86400 - 631152000);
    git_signature* sig = NULL;
    if (git_signature_new(&sig, names[pick(G_N_ELEMENTS(names))], emails[pick(G_N_ELEMENTS(emails))], when, pick(1000) - 500) != 0)
        git_signature_new(&sig, "fallback", "f@example.org", when, 0);
    const git_commit* ps[3] = { NULL, NULL, NULL };
    for (gint i = 0; i < n_parents; i++) git_commit_lookup((git_commit**)&ps[i], r->repo, &parents[i]);
    gchar* msg = message();
    git_commit_create(out, r->repo, NULL, sig, sig, NULL, msg, tree, (size_t)n_parents, ps);
    git_reference* moved = NULL; /* forced: the ref's tip need not be the first parent */
    git_reference_create(&moved, r->repo, ref, out, 1, NULL);
    git_reference_free(moved);
    g_free(msg);
    for (gint i = 0; i < n_parents; i++) git_commit_free((git_commit*)ps[i]);
    git_signature_free(sig);
    git_tree_free(tree);
    g_array_append_val(r->commits, *out);
    g_ptr_array_add(r->hashes, g_strdup(git_oid_tostr_s(out)));
}

static gchar* make_repo(Repo* r, guint round) {
    gchar* dir = g_strdup_printf("%s/r%u", tmp, round);
    git_repository_init(&r->repo, dir, 0);
    git_repository_set_head(r->repo, "refs/heads/main");
    r->commits = g_array_new(FALSE, FALSE, sizeof(git_oid));
    r->hashes = g_ptr_array_new_with_free_func(g_free);
    r->now = g_get_real_time() / G_USEC_PER_SEC;
    gint n = pick(20) == 0 ? 300 : pick(41);
    gchar* files[G_N_ELEMENTS(paths)] = { NULL };
    git_oid head = { 0 }, side = { 0 };
    gboolean has_head = FALSE, has_side = FALSE;
    for (gint i = 0; i < n; i++) {
        /* Change the files */
        for (gint k = pick(3); k >= 0; k--) {
            guint f = (guint)pick(G_N_ELEMENTS(paths));
            gint op = pick(4);
            g_free(files[f]);
            files[f] = op == 0 ? NULL : g_strdup_printf("content %d", pick(op == 1 ? 3 : 1000));
        }
        if (pick(8) == 0) { /* a rename */
            guint a = (guint)pick(G_N_ELEMENTS(paths)), b = (guint)pick(G_N_ELEMENTS(paths));
            if (a != b && files[a] != NULL) {
                g_free(files[b]);
                files[b] = files[a];
                files[a] = NULL;
            }
        }
        gint branch = has_head ? pick(4) : 0;
        git_oid out;
        if (branch == 1 || (branch == 2 && !has_side)) { /* side branch from HEAD or from side */
            git_oid p = has_side && pick(2) ? side : head;
            commit(r, files, &p, 1, "refs/heads/side", &out);
            side = out;
            has_side = TRUE;
        } else if (branch == 2 && has_side) { /* a merge */
            git_oid ps[3] = { head, side, r->commits->len > 0 ? g_array_index(r->commits, git_oid, pick((gint)r->commits->len)) : head };
            gint np = pick(3) == 0 ? 3 : 2;
            if (np == 3 && (git_oid_equal(&ps[2], &head) || git_oid_equal(&ps[2], &side))) np = 2;
            commit(r, files, ps, np, "refs/heads/main", &out);
            head = out;
        } else {
            commit(r, files, has_head ? &head : NULL, has_head ? 1 : 0, "refs/heads/main", &out);
            head = out;
            has_head = TRUE;
        }
    }
    for (guint i = 0; i < G_N_ELEMENTS(paths); i++) g_free(files[i]);
    /* Refs */
    if (r->commits->len > 0) {
        for (gint t = pick(3); t > 0; t--) {
            git_object* obj = NULL;
            git_object_lookup(&obj, r->repo, &g_array_index(r->commits, git_oid, pick((gint)r->commits->len)), GIT_OBJECT_COMMIT);
            gchar* name = g_strdup_printf("v%d", t);
            git_oid tag;
            git_tag_create_lightweight(&tag, r->repo, name, obj, 1);
            g_free(name);
            git_object_free(obj);
        }
        if (pick(3) == 0) { /* a tag on a blob: not a commit */
            git_oid blob;
            git_blob_create_from_buffer(&blob, r->repo, "blob", 4);
            git_object* obj = NULL;
            git_object_lookup(&obj, r->repo, &blob, GIT_OBJECT_BLOB);
            git_oid tag;
            git_tag_create_lightweight(&tag, r->repo, "blobtag", obj, 1);
            git_object_free(obj);
        }
        if (pick(3) == 0) {
            git_reference* ref = NULL;
            git_reference_create(&ref, r->repo, "refs/remotes/origin/main",
                                 &g_array_index(r->commits, git_oid, pick((gint)r->commits->len)), 1, NULL);
            git_reference_free(ref);
        }
    }
    return dir;
}

/* --- Reads ----------------------------------------------------------- */

static gchar* describe(GPtrArray* log, gboolean more, gboolean want_more) {
    if (log == NULL) return g_strdup_printf("NULL more=%d", want_more ? more : -1);
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%u more=%d", log->len, want_more ? more : -1);
    for (guint i = 0; i < log->len; i++) {
        GitCommitInfo* ci = g_ptr_array_index(log, i);
        gchar* msg = g_strescape(ci->message, NULL);
        gchar* subj = g_strescape(ci->subject, NULL);
        g_string_append_printf(s, "\n%s %s [%s] [%s] [%s] %s %" G_GINT64_FORMAT " <", ci->hash, ci->short_hash, subj, msg,
                               ci->author, ci->date, ci->time);
        for (gchar** p = ci->parents; *p != NULL; p++) g_string_append_printf(s, " %s", *p);
        g_string_append_c(s, '>');
        g_free(msg);
        g_free(subj);
    }
    return g_string_free(s, FALSE);
}

static void test_log(guint round) {
    Repo r = { 0 };
    gchar* dir = make_repo(&r, round);
    gchar* plain = g_strdup_printf("%s/plain%u", tmp, round);
    g_mkdir_with_parents(plain, 0700);
    gchar* empty = g_strdup_printf("%s/empty%u", tmp, round);
    git_repository* er = NULL;
    git_repository_init(&er, empty, pick(2));
    git_repository_free(er);
    for (gint reads = pick(6) + 1; reads > 0; reads--) {
        gint k = pick(12);
        const gchar* root = k == 0 ? NULL : k == 1 ? plain : k == 2 ? empty : dir;
        guint skip = pick(3) == 0 ? (guint)pick(400) : pick(2) ? 0 : (guint)pick(10);
        guint max = (guint)(pick(4) == 0 ? pick(3) : pick(3) == 0 ? 1000 : pick(30));
        gchar* text = NULL;
        switch (pick(4)) {
        case 0: break;
        case 1: text = random_text(pick(3) + 1); break;
        case 2:
            if (r.hashes->len > 0) {
                const gchar* h = g_ptr_array_index(r.hashes, pick((gint)r.hashes->len));
                text = g_strndup(h, (gsize)pick(12) + 1);
                if (pick(2)) {
                    gchar* up = g_ascii_strup(text, -1);
                    g_free(text);
                    text = up;
                }
            }
            break;
        default: text = g_strdup(vocab[pick(11)]); break;
        }
        gchar** words = git_log_words(text);
        static const gchar* ps[] = { "a.txt", "dir", "dir/sub", "dir/b.txt", "missing", "", "d.txt", "dir/e.txt" };
        const gchar* path = pick(3) == 0 ? NULL : ps[pick(G_N_ELEMENTS(ps))];
        gboolean all = pick(2);
        gint ck = pick(4);
        GCancellable* cancel = ck == 0 ? NULL : g_cancellable_new();
        if (ck == 3) g_cancellable_cancel(cancel);
        gboolean want_more = pick(4) > 0;
        gboolean more[2] = { 7, 7 };
        GPtrArray* a = c_git_read_log(root, skip, max, words, path, all, cancel, want_more ? &more[0] : NULL);
        GPtrArray* b = git_read_log(root, skip, max, words, path, all, cancel, want_more ? &more[1] : NULL);
        if (a == NULL) logs_null++;
        else if (a->len == 0) logs_empty++;
        else {
            logs_full++;
            commits_seen += a->len;
            for (guint i = 0; i < a->len; i++)
                if (g_strv_length(((GitCommitInfo*)g_ptr_array_index(a, i))->parents) > 1) merges_seen++;
        }
        if (want_more && more[0] == TRUE) with_more++;
        gchar* da = describe(a, more[0], want_more);
        gchar* db = describe(b, more[1], want_more);
        same("read_log", round, da, db);
        g_free(da);
        g_free(db);
        if (a != NULL) g_ptr_array_unref(a);
        if (b != NULL) g_ptr_array_unref(b);
        if (cancel != NULL) g_object_unref(cancel);
        g_strfreev(words);
        g_free(text);
    }
    git_repository_free(r.repo);
    g_array_free(r.commits, TRUE);
    g_ptr_array_unref(r.hashes);
    g_free(dir);
    g_free(plain);
    g_free(empty);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    git_libgit2_init();
    tmp = g_dir_make_tmp("diff-git-log-XXXXXX", NULL);
    for (guint round = 0; round < rounds; round++) {
        for (gint i = 0; i < 5; i++) test_words(round);
        test_log(round);
    }
    const gchar* rm_argv[] = { "rm", "-rf", tmp, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    if (g_getenv("DIFF_VERBOSE") != NULL)
        g_print("logs NULL %" G_GUINT64_FORMAT ", empty %" G_GUINT64_FORMAT ", with commits %" G_GUINT64_FORMAT
                " (%" G_GUINT64_FORMAT " commits, %" G_GUINT64_FORMAT " merges), more %" G_GUINT64_FORMAT "\n",
                logs_null, logs_empty, logs_full, commits_seen, merges_seen, with_more);
    return differences == 0 ? 0 : 1;
}

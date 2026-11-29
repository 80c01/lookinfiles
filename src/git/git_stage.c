/* The writes of the Changes view (see git_stage.h) */
#include "git/git_stage.h"
#include "core/i18n.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "git/git_lib.h"

#include <git2.h>
#include <glib/gstdio.h>
#include <string.h>

/* error set from libgit2's last error, prefixed by what failed */
static void set_git_error(GError** error, const gchar* what) {
    const git_error* e = git_error_last();
    if (e != NULL && e->message != NULL && e->message[0] != '\0') {
        g_set_error(error, G_IO_ERROR, G_IO_ERROR_FAILED, "%s: %s", what, e->message);
    } else {
        g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_FAILED, what);
    }
}

static git_repository* open_repo(const gchar* root, GError** error) {
    git_repository* repo = git_lib_open(root);
    if (repo == NULL) g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_NOT_FOUND, _("Not a git work tree"));
    return repo;
}

/* ---- Remote machines: git run there ---- */

/* "git <verb> -- 'a' 'b' 2>&1" */
static gchar* paths_command(const gchar* verb, const gchar* const* paths) {
    GString* s = g_string_new("git ");
    g_string_append(s, verb);
    g_string_append(s, " --");
    for (gint i = 0; paths != NULL && paths[i] != NULL; i++) {
        gchar* q = ssh_session_quote(paths[i]);
        g_string_append_c(s, ' ');
        g_string_append(s, q);
        g_free(q);
    }
    g_string_append(s, " 2>&1");
    return g_string_free(s, FALSE);
}

gchar* git_stage_remote_command(const gchar* const* paths) {
    return paths_command("add -A", paths);
}

gchar* git_unstage_remote_command(const gchar* const* paths) {
    return paths_command("reset -q", paths);
}

gchar* git_discard_remote_command(const gchar* const* paths) {
    return paths_command("checkout -q", paths);
}

gchar* git_commit_remote_command(gboolean amend) {
    return g_strdup_printf("git commit -q --cleanup=strip%s -F - 2>&1 && git rev-parse --short HEAD",
                           amend ? " --amend" : "");
}

/* Run command at the remote root, input on its standard input: its output
 * (stripped), NULL with error (git's own message) when it failed */
static gchar* run_remote(const gchar* root, const gchar* command, const gchar* input, GError** error) {
    gint status = 0;
    GBytes* out = NULL;
    GBytes* in = input != NULL ? g_bytes_new(input, strlen(input)) : NULL;
    gboolean ran = vfs_exec(root, command, in, NULL, &status, &out, error);
    if (in != NULL) g_bytes_unref(in);
    if (!ran) return NULL;
    gsize len = 0;
    const gchar* data = out != NULL ? g_bytes_get_data(out, &len) : NULL;
    gchar* text = g_utf8_make_valid(data != NULL ? data : "", (gssize)len);
    g_strstrip(text);
    if (out != NULL) g_bytes_unref(out);
    if (status != 0) {
        g_set_error(error, G_IO_ERROR, G_IO_ERROR_FAILED, "%s",
                    text[0] != '\0' ? text : _("git failed on the remote machine"));
        g_free(text);
        return NULL;
    }
    return text;
}

static gboolean run_remote_paths(const gchar* root, gchar* command, GError** error) {
    gchar* out = run_remote(root, command, NULL, error);
    g_free(command);
    g_free(out);
    return out != NULL;
}

/* ---- Local work trees: libgit2 ---- */

static gboolean no_paths(const gchar* const* paths) {
    return paths == NULL || paths[0] == NULL;
}

gboolean git_stage_paths(const gchar* root, const gchar* const* paths, GError** error) {
    if (no_paths(paths)) return TRUE;
    if (vfs_is_remote(root)) return run_remote_paths(root, git_stage_remote_command(paths), error);
    git_repository* repo = open_repo(root, error);
    if (repo == NULL) return FALSE;
    git_index* index = NULL;
    gboolean ok = git_repository_index(&index, repo) == 0;
    for (gint i = 0; ok && paths[i] != NULL; i++) {
        gchar* full = g_build_filename(root, paths[i], NULL);
        GStatBuf st;
        if (g_lstat(full, &st) != 0) {
            /* Gone from the work tree: gone from the index (no entry is fine) */
            if (git_index_remove_bypath(index, paths[i]) != 0) ok = FALSE;
        } else if (S_ISDIR(st.st_mode)) {
            gchar* spec = g_strdup(paths[i]);
            git_strarray arr = { &spec, 1 };
            if (git_index_add_all(index, &arr, GIT_INDEX_ADD_DISABLE_PATHSPEC_MATCH, NULL, NULL) != 0) ok = FALSE;
            g_free(spec);
        } else if (git_index_add_bypath(index, paths[i]) != 0) {
            ok = FALSE;
        }
        g_free(full);
    }
    if (ok && git_index_write(index) != 0) ok = FALSE;
    if (!ok) set_git_error(error, _("Could not stage the files"));
    git_index_free(index);
    git_repository_free(repo);
    return ok;
}

gboolean git_unstage_paths(const gchar* root, const gchar* const* paths, GError** error) {
    if (no_paths(paths)) return TRUE;
    if (vfs_is_remote(root)) return run_remote_paths(root, git_unstage_remote_command(paths), error);
    git_repository* repo = open_repo(root, error);
    if (repo == NULL) return FALSE;
    git_object* head = NULL;
    if (git_revparse_single(&head, repo, "HEAD^{commit}") != 0) head = NULL; /* no commit: out of the index */
    git_strarray arr = { (gchar**)paths, g_strv_length((gchar**)paths) };
    gboolean ok = git_reset_default(repo, head, &arr) == 0;
    if (!ok) set_git_error(error, _("Could not unstage the files"));
    git_object_free(head);
    git_repository_free(repo);
    return ok;
}

gboolean git_discard_paths(const gchar* root, const gchar* const* paths, GError** error) {
    if (no_paths(paths)) return TRUE;
    if (vfs_is_remote(root)) return run_remote_paths(root, git_discard_remote_command(paths), error);
    git_repository* repo = open_repo(root, error);
    if (repo == NULL) return FALSE;
    git_checkout_options opts;
    git_checkout_options_init(&opts, GIT_CHECKOUT_OPTIONS_VERSION);
    opts.checkout_strategy = GIT_CHECKOUT_FORCE | GIT_CHECKOUT_DISABLE_PATHSPEC_MATCH;
    opts.paths.strings = (gchar**)paths;
    opts.paths.count = g_strv_length((gchar**)paths);
    gboolean ok = git_checkout_index(repo, NULL, &opts) == 0;
    if (!ok) set_git_error(error, _("Could not discard the changes"));
    git_repository_free(repo);
    return ok;
}

gchar* git_stage_clean_message(const gchar* text) {
    git_buf buf = GIT_BUF_INIT;
    if (git_message_prettify(&buf, text != NULL ? text : "", 1, '#') != 0) return g_strdup("");
    gchar* out = g_strdup(buf.ptr != NULL ? buf.ptr : "");
    git_buf_dispose(&buf);
    return out;
}

typedef struct {
    git_repository* repo;
    GPtrArray* parents; /* git_commit*, owned */
} MergeParents;

static int add_merge_head(const git_oid* oid, void* data) {
    MergeParents* mp = data;
    git_commit* c = NULL;
    if (git_commit_lookup(&c, mp->repo, oid) != 0) return -1;
    g_ptr_array_add(mp->parents, c);
    return 0;
}

static void commit_unref(gpointer c) {
    git_commit_free(c);
}

/* The local commit of git_commit_staged() */
static gchar* commit_local(const gchar* root, const gchar* message, gboolean amend, GError** error) {
    git_repository* repo = open_repo(root, error);
    if (repo == NULL) return NULL;
    gchar* result = NULL;
    git_index* index = NULL;
    git_tree* tree = NULL;
    git_signature* sig = NULL;
    git_commit* head = NULL;
    git_object* head_obj = NULL;
    GPtrArray* parents = g_ptr_array_new_with_free_func(commit_unref);
    git_oid tree_id;
    git_oid id;

    if (git_repository_index(&index, repo) != 0) {
        set_git_error(error, _("Could not read the index"));
        goto out;
    }
    if (git_index_has_conflicts(index)) {
        g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_FAILED,
                            _("Some files still have conflicts: stage them once resolved"));
        goto out;
    }
    if (git_revparse_single(&head_obj, repo, "HEAD^{commit}") == 0) head = (git_commit*)head_obj;
    if (amend && head == NULL) {
        g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_FAILED, _("There is no commit to amend"));
        goto out;
    }
    if (git_index_write_tree(&tree_id, index) != 0 || git_tree_lookup(&tree, repo, &tree_id) != 0) {
        set_git_error(error, _("Could not write the tree"));
        goto out;
    }
    gboolean merging = git_repository_state(repo) == GIT_REPOSITORY_STATE_MERGE;
    gboolean unchanged = head != NULL ? git_oid_equal(&tree_id, git_commit_tree_id(head))
                                      : git_index_entrycount(index) == 0;
    if (!amend && !merging && unchanged) {
        g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_FAILED, _("Nothing is staged to commit"));
        goto out;
    }
    if (git_signature_default(&sig, repo) != 0) {
        g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_FAILED,
                            _("No identity: set user.name and user.email in the git configuration"));
        goto out;
    }
    if (amend) {
        /* The author and the parents of the commit amended are kept */
        if (git_commit_amend(&id, head, "HEAD", NULL, sig, NULL, message, tree) != 0) {
            set_git_error(error, _("Could not amend the commit"));
            goto out;
        }
    } else {
        if (head != NULL) {
            git_commit* self = NULL;
            git_commit_dup(&self, head);
            g_ptr_array_add(parents, self);
        }
        if (merging) {
            MergeParents mp = { repo, parents };
            git_repository_mergehead_foreach(repo, add_merge_head, &mp);
        }
        if (git_commit_create(&id, repo, "HEAD", sig, sig, NULL, message, tree, parents->len,
                              (const git_commit**)parents->pdata) != 0) {
            set_git_error(error, _("Could not commit"));
            goto out;
        }
        if (merging) git_repository_state_cleanup(repo);
    }
    git_object* made = NULL;
    if (git_object_lookup(&made, repo, &id, GIT_OBJECT_COMMIT) == 0) {
        result = git_lib_short_id(made);
        git_object_free(made);
    } else {
        gchar hex[GIT_OID_HEXSZ + 1];
        git_oid_tostr(hex, sizeof hex, &id);
        result = g_strndup(hex, 7);
    }
out:
    g_ptr_array_unref(parents);
    git_signature_free(sig);
    git_tree_free(tree);
    git_object_free(head_obj);
    git_index_free(index);
    git_repository_free(repo);
    return result;
}

gchar* git_commit_staged(const gchar* root, const gchar* message, gboolean amend, GError** error) {
    gchar* clean = git_stage_clean_message(message);
    if (clean[0] == '\0') {
        g_free(clean);
        g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT, _("Write a commit message"));
        return NULL;
    }
    gchar* result = NULL;
    if (vfs_is_remote(root)) {
        gchar* command = git_commit_remote_command(amend);
        gchar* out = run_remote(root, command, clean, error);
        g_free(command);
        if (out != NULL) {
            const gchar* last = strrchr(out, '\n'); /* hooks may print before the hash */
            result = g_strdup(last != NULL ? last + 1 : out);
            g_free(out);
        }
    } else {
        result = commit_local(root, clean, amend, error);
    }
    g_free(clean);
    return result;
}

gchar* git_head_message(const gchar* root) {
    if (vfs_is_remote(root)) {
        gchar* out = run_remote(root, "git log -1 --format=%B 2>/dev/null", NULL, NULL);
        if (out != NULL && out[0] == '\0') g_clear_pointer(&out, g_free);
        return out;
    }
    git_repository* repo = git_lib_open(root);
    if (repo == NULL) return NULL;
    gchar* msg = NULL;
    git_object* head = NULL;
    if (git_revparse_single(&head, repo, "HEAD^{commit}") == 0) {
        msg = g_strdup(git_commit_message((git_commit*)head));
        g_strchomp(msg);
        git_object_free(head);
    }
    git_repository_free(repo);
    return msg;
}

/* ---- On a worker thread ---- */

typedef struct {
    gchar* root;
    GitWriteOp op;
    gchar** paths;
    gchar* message;
} WriteTask;

static void write_task_free(gpointer data) {
    WriteTask* t = data;
    g_free(t->root);
    g_strfreev(t->paths);
    g_free(t->message);
    g_free(t);
}

static void write_thread(GTask* task, gpointer source, gpointer data, GCancellable* cancel) {
    (void)source;
    (void)cancel;
    WriteTask* t = data;
    const gchar* const* paths = (const gchar* const*)t->paths;
    GError* error = NULL;
    gchar* result = NULL;
    switch (t->op) {
    case GIT_WRITE_STAGE:
        if (git_stage_paths(t->root, paths, &error)) result = g_strdup("");
        break;
    case GIT_WRITE_UNSTAGE:
        if (git_unstage_paths(t->root, paths, &error)) result = g_strdup("");
        break;
    case GIT_WRITE_DISCARD:
        if (git_discard_paths(t->root, paths, &error)) result = g_strdup("");
        break;
    case GIT_WRITE_COMMIT:
    case GIT_WRITE_AMEND:
        result = git_commit_staged(t->root, t->message, t->op == GIT_WRITE_AMEND, &error);
        break;
    case GIT_WRITE_HEAD_MESSAGE:
        result = git_head_message(t->root);
        if (result == NULL) result = g_strdup("");
        break;
    }
    if (result != NULL) {
        g_task_return_pointer(task, result, g_free);
    } else {
        if (error == NULL) error = g_error_new_literal(G_IO_ERROR, G_IO_ERROR_FAILED, _("git failed"));
        g_task_return_error(task, error);
    }
}

void git_write_async(const gchar* root, GitWriteOp op, const gchar* const* paths, const gchar* message,
                     GCancellable* cancel, GAsyncReadyCallback callback, gpointer data) {
    WriteTask* t = g_new0(WriteTask, 1);
    t->root = g_strdup(root);
    t->op = op;
    t->paths = g_strdupv((gchar**)paths);
    t->message = g_strdup(message);
    GTask* task = g_task_new(NULL, cancel, callback, data);
    g_task_set_task_data(task, t, write_task_free);
    g_task_run_in_thread(task, write_thread);
    g_object_unref(task);
}

gchar* git_write_finish(GAsyncResult* res, GError** error) {
    return g_task_propagate_pointer(G_TASK(res), error);
}

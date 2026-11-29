#ifndef GIT_STAGE_H
#define GIT_STAGE_H

/* The writes of the Changes view of the Git tab: stage and unstage files,
 * discard their changes, commit what is staged. A local work tree through
 * libgit2 (no git program), a remote machine's (vfs.h) by git run there.
 * No AppData and no widgets; blocking: worker threads only (each call opens
 * its own repository). Unit-tested. */
#include <gio/gio.h>

/* Stage paths (from the work tree root, '/' separators; NULL-terminated):
 * a file still there is added to the index as it is, a missing one is
 * removed from it (`git add -A -- paths`) */
gboolean git_stage_paths(const gchar* root, const gchar* const* paths, GError** error);

/* Unstage paths: their index entries back to HEAD (`git reset -- paths`;
 * before the first commit, out of the index) */
gboolean git_unstage_paths(const gchar* root, const gchar* const* paths, GError** error);

/* Discard the unstaged changes of paths: the work tree files back to their
 * index entries (`git checkout -- paths`). Untracked files are left alone. */
gboolean git_discard_paths(const gchar* root, const gchar* const* paths, GError** error);

/* Commit the index on HEAD with message (cleaned as git does: no trailing
 * blanks, no '#' lines, no empty lines at the ends), author and committer
 * from the configuration; amend: replace the HEAD commit instead (its
 * parents kept). An ongoing merge adds its other parents and ends.
 * The new commit's short hash, NULL with error (empty message, nothing
 * staged, a conflict left, no identity). Caller frees. */
gchar* git_commit_staged(const gchar* root, const gchar* message, gboolean amend, GError** error);

/* The message of the HEAD commit (to amend it), NULL before the first
 * commit. Caller frees. */
gchar* git_head_message(const gchar* root);

/* The message git would commit for text ("" when nothing is left), as
 * git_commit_staged() cleans it. Caller frees. */
gchar* git_stage_clean_message(const gchar* text);

/* The writes run on a worker thread, for the views */
typedef enum {
    GIT_WRITE_STAGE,        /* git_stage_paths() */
    GIT_WRITE_UNSTAGE,      /* git_unstage_paths() */
    GIT_WRITE_DISCARD,      /* git_discard_paths() */
    GIT_WRITE_COMMIT,       /* git_commit_staged() */
    GIT_WRITE_AMEND,        /* git_commit_staged(), amend */
    GIT_WRITE_HEAD_MESSAGE  /* git_head_message() (a read) */
} GitWriteOp;

/* Run op at root on a worker thread (paths for the first three, message
 * for a commit; both copied); callback in the main loop, which calls
 * git_write_finish() */
void git_write_async(const gchar* root, GitWriteOp op, const gchar* const* paths, const gchar* message,
                     GCancellable* cancel, GAsyncReadyCallback callback, gpointer data);
/* The result: "" for the path writes, the short hash of a commit, the HEAD
 * message ("" before the first commit); NULL with error (G_IO_ERROR_CANCELLED
 * when cancel was cancelled: the caller's data may be gone). Caller frees. */
gchar* git_write_finish(GAsyncResult* res, GError** error);

/* The shell lines run on a remote machine for the same writes: paths
 * quoted for a POSIX shell (unit-tested). Caller frees. */
gchar* git_stage_remote_command(const gchar* const* paths);
gchar* git_unstage_remote_command(const gchar* const* paths);
gchar* git_discard_remote_command(const gchar* const* paths);
/* The message comes on the standard input */
gchar* git_commit_remote_command(gboolean amend);

#endif /* GIT_STAGE_H */

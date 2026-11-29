#ifndef GIT_COMMIT_BOX_H
#define GIT_COMMIT_BOX_H

#include "core/app_types.h"

/* The commit box below the list of the Changes view (git_changes): the
 * message, Amend, the Commit button and what the last commit said.
 * Ctrl+Enter commits what is staged (git_stage, on a worker thread); Esc
 * gives the focus back to the list. Freed with its widget. */
typedef struct GitCommitBox GitCommitBox;

/* After a commit: its short hash */
typedef void (*GitCommittedFunc)(const gchar* short_id, gpointer data);
/* Esc in the message: the focus back to the list */
typedef void (*GitCommitLeaveFunc)(gpointer data);

GitCommitBox* git_commit_box_new(AppData* app, GitCommittedFunc committed, GitCommitLeaveFunc leave,
                                 gpointer data);
GtkWidget* git_commit_box_widget(GitCommitBox* b);

/* The work tree committed to (NULL: none, the box is insensitive); a new
 * one empties the message */
void git_commit_box_set_root(GitCommitBox* b, const gchar* root);

/* How many files are staged: the button says it, and is insensitive at 0
 * (unless amending) */
void git_commit_box_set_staged(GitCommitBox* b, guint n);

/* Focus the message */
void git_commit_box_focus(GitCommitBox* b);

/* Show text under the message (a write that failed): error colour */
void git_commit_box_show_error(GitCommitBox* b, const gchar* text);

#endif /* GIT_COMMIT_BOX_H */

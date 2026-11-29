#ifndef TASK_RUN_H
#define TASK_RUN_H

/* Build and test tasks (make, cargo, npm run...; task_detect.h) run in the
 * project of the focused editor tab, else of the explorer's folder: F7 runs
 * the task chosen last in that project (at first its default one),
 * Shift+F7 chooses one in a list, Ctrl+F7 stops it. The output is read as it
 * comes, its messages (task_parse.h) listed in the Build page (task_page.h);
 * F8 / Shift+F8 go to the next / previous one. One task runs at a time: a
 * new one stops the one running. On a remote machine the task runs there
 * (task_remote.h). From a .tex file, the LaTeX tasks of its document come
 * first (task_latex.h): its messages are read from its .log, its PDF shown
 * in the preview. */
#include "core/app_types.h"

/* F7: run the task chosen last in the current project, or its default one */
void task_run_again(AppData* app);

/* How a build asked by task_run_build_then() went */
typedef enum {
    TASK_RUN_NO_TASK, /* the project has no task: nothing was run */
    TASK_RUN_OK,      /* the task succeeded */
    TASK_RUN_FAILED   /* it failed, was stopped or replaced by another */
} TaskRunResult;
typedef void (*TaskRunDoneFunc)(AppData* app, TaskRunResult result, gpointer data);

/* F7, then done once the task ends (the debugger builds before it starts):
 * from the Build page the task it shows, else the task of the focused
 * editor tab's project; done is always called once, in the main loop */
void task_run_build_then(AppData* app, TaskRunDoneFunc done, gpointer data);

/* Shift+F7: choose the task to run among the project's */
void task_run_choose(AppData* app);

/* Ctrl+F7: stop the running task (and what it started). FALSE when none runs. */
gboolean task_run_stop(AppData* app);

/* A .tex file was saved while compiling on save is on
 * (APP_EVENT_LATEX_SAVED, app->latex_saved_path): compile its document
 * with the LaTeX task chosen in its project, else the first one, the Build
 * tab left behind the PDF; not in place of another task running */
void task_run_latex_saved(AppData* app);

/* Stop the running task without a word (at exit) */
void task_run_free(AppData* app);

#endif /* TASK_RUN_H */

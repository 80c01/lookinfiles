//! task_run: finding the project's tasks (on a worker thread), then F7,
//! Shift+F7, Ctrl+F7, Run Again and the other entry points of tasks/task_run.rs

use super::*;

struct FindJob {
    app: *mut AppData,
    cancellable: *mut gio::GCancellable,
    /// the folder searched from
    start: *mut c_char,
    /// the .tex file of the focused tab, or NULL
    start_file: *mut c_char,
    /// Shift+F7: ask which task
    choose: bool,
    /// start_file was saved: compile it, quietly
    quiet: bool,
    /// found: the main document of start_file, or NULL
    tex_root: *mut c_char,
    /// the LaTeX tasks among tasks (first)
    n_latex: c_uint,
    /// found: the project's folder, or NULL
    project: *mut c_char,
    tasks: Vec<TaskDef>,
    /// what is wrong with its tasks file
    problem: Option<std::ffi::CString>,
}

unsafe extern "C" fn find_job_free(data: *mut c_void) {
    let mut job = Box::from_raw(data as *mut FindJob);
    clear_object(&mut job.cancellable);
    gffi::g_free(job.start.cast());
    gffi::g_free(job.start_file.cast());
    gffi::g_free(job.tex_root.cast());
    gffi::g_free(job.project.cast());
}

/// The processors of the remote machine of dir, 0 for this computer's (or
/// when the machine does not say)
unsafe fn remote_processors(dir: *const c_char) -> c_uint {
    if !vfs_is_remote(crate::glib::cstr(dir).unwrap_or_default()) {
        return 0;
    }
    let mut status: c_int = 0;
    let mut out: *mut c_void = null_mut();
    let mut n = 0;
    if vfs_exec(dir, c"nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null".as_ptr(), null_mut(),
                null_mut(), &mut status, &mut out, null_mut())
        != 0
        && status == 0
    {
        let mut len: usize = 0;
        let data = gffi::g_bytes_get_data(out.cast(), &mut len);
        let text = gffi::g_strndup(data.cast(), len);
        let v = gffi::g_ascii_strtoll(text, null_mut(), 10);
        n = if v > 0 && v < 4096 { v as c_uint } else { 0 };
        gffi::g_free(text.cast());
    }
    if !out.is_null() {
        gffi::g_bytes_unref(out.cast());
    }
    n
}

unsafe extern "C" fn find_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 _cancellable: *mut gio::GCancellable) {
    let job = &mut *(data as *mut FindJob);
    // A .tex file: the tasks of its document first
    job.tex_root = if job.start_file.is_null() { null_mut() } else { task_latex_root(CStr::from_ptr(job.start_file).to_bytes()).map_or(null_mut(), |r| crate::glib::strdup(&r)) };
    let latex = task_latex_tasks((!job.tex_root.is_null()).then(|| CStr::from_ptr(job.tex_root)));
    if !job.quiet {
        if let Some(project) = task_detect_project_dir(CStr::from_ptr(job.start).to_bytes()) {
            job.project = crate::glib::strdup(&project);
            let (tasks, problem) = task_detect(&project, remote_processors(job.project));
            job.tasks = tasks;
            job.problem = problem.map(|p| crate::glib::cstring(&p));
        }
    }
    if !latex.is_empty() {
        if job.project.is_null() {
            job.project = gffi::g_path_get_dirname(job.tex_root);
        }
        job.n_latex = latex.len() as c_uint;
        job.tasks.splice(0..0, latex);
    }
    gio::g_task_return_boolean(task, 1);
}

unsafe extern "C" fn on_found(_source: *mut gobject::GObject, result: *mut gio::GAsyncResult, _data: *mut c_void) {
    let job = gio::g_task_get_task_data(result.cast()) as *mut FindJob;
    if gio::g_cancellable_is_cancelled((*job).cancellable) != 0 {
        return; // another search, or at exit
    }
    found(&mut *job);
    // No run started for the one waiting (task_run_build_then()): no task
    if !(*job).choose && !(*job).quiet {
        tell_pending((*job).app, TASK_RUN_NO_TASK);
    }
}

unsafe fn found(job: &mut FindJob) {
    let app = job.app;
    let st = run_state(app);
    clear_object(&mut (*st).finding);
    let tasks: &[TaskDef] = &job.tasks;
    if !job.start_file.is_null() && job.n_latex == 0 && (job.quiet || tasks.is_empty()) {
        if job.tex_root.is_null() {
            let name = gffi::g_path_get_basename(job.start_file);
            let msg = gffi::g_strdup_printf(
                tr("%s: no main document found (add a “%% !TEX root = main.tex” line)").as_ptr(), name);
            notice(app, msg);
            gffi::g_free(msg.cast());
            gffi::g_free(name.cast());
        } else if !(*st).told_no_tex || !job.quiet {
            (*st).told_no_tex = true;
            notice(app, tr("No LaTeX compiler found: install latexmk (TeX Live) or Tectonic (the Diagnostics tab of the + menu gives the command)").as_ptr());
        }
        return;
    }
    if job.quiet {
        // A save compiles the document: the LaTeX task chosen in the project,
        // else its first; never in place of another task running
        let cur = (*st).current;
        if !cur.is_null() && (*cur).def.tex_root.is_none() {
            let msg = gffi::g_strdup_printf(tr("%s is running: the document is compiled with F7 once it ends").as_ptr(),
                                            (*cur).def.label.as_ptr());
            notice(app, msg);
            gffi::g_free(msg.cast());
            return;
        }
        let chosen = (*st).chosen.get(CStr::from_ptr(job.project).to_bytes()).cloned();
        let mut def = &tasks[0];
        if chosen.is_some() {
            for t in &tasks[..job.n_latex as usize] {
                if t.tex_root.is_some() && task_def_equal(Some(t), chosen.as_ref()) {
                    def = t;
                }
            }
        }
        start_run(app, def, job.project, true);
        return;
    }
    if let Some(problem) = &job.problem {
        // Said, and the other tasks still offered
        let msg = gffi::g_strdup_printf(tr("Tasks file left out: %s").as_ptr(), problem.as_ptr());
        notice(app, msg);
        gffi::g_free(msg.cast());
        if tasks.is_empty() {
            return;
        }
    }
    if job.project.is_null() || tasks.is_empty() {
        let msg = gffi::g_strdup_printf(
            tr("No build file in %s or above (Makefile, Cargo.toml, package.json, go.mod…)").as_ptr(), job.start);
        notice(app, msg);
        gffi::g_free(msg.cast());
        return;
    }
    let chosen = (*st).chosen.get(CStr::from_ptr(job.project).to_bytes()).cloned();
    if job.choose {
        let run = |app: *mut AppData, def: &TaskDef, project: &CStr| run_chosen(app, def, project.as_ptr());
        task_picker_show(app, CStr::from_ptr(job.project), tasks, chosen.as_ref(), run);
        return;
    }
    // The task chosen last in this project when it is still there, else the
    // default one
    let mut def = &tasks[0];
    if chosen.is_some() {
        for t in tasks {
            // The task as found now: its matcher too, which is not kept
            if task_def_equal(Some(t), chosen.as_ref()) {
                def = t;
            }
        }
    }
    start_run(app, def, job.project, false);
}

/// The folder whose project F7 builds: the focused editor tab's file's, else
/// the explorer's; *tex: the tab's file when it is a .tex file
unsafe fn start_dir(app: *mut AppData, tex: &mut *mut c_char) -> *mut c_char {
    *tex = null_mut();
    let mut info: FocusInfo = std::mem::zeroed();
    focus_route_get(app, &mut info);
    if info.area == FOCUS_AREA_EDITOR && !info.tab.is_null() && !(*info.tab).path.is_null()
       && (*info.tab).is_buffer == 0
    {
        let path = (*info.tab).path;
        if gffi::g_str_has_suffix(path, c".tex".as_ptr()) != 0 {
            *tex = gffi::g_strdup(path);
        }
        return gffi::g_path_get_dirname(path);
    }
    gffi::g_strdup((*app).base_dir)
}

/// Find the tasks from the folder start (taken) and the .tex file tex
/// (taken, may be NULL), then run one or (choose) ask which
unsafe fn find_tasks_from(app: *mut AppData, start: *mut c_char, tex: *mut c_char, choose: bool, quiet: bool) {
    let st = run_state(app);
    if start.is_null() {
        gffi::g_free(tex.cast());
        return;
    }
    if !(*st).finding.is_null() {
        gio::g_cancellable_cancel((*st).finding);
        clear_object(&mut (*st).finding);
    }
    let cancellable = gio::g_cancellable_new();
    let job = Box::into_raw(Box::new(FindJob { app, cancellable, start, start_file: tex, choose, quiet,
                                               tex_root: null_mut(), n_latex: 0, project: null_mut(),
                                               tasks: Vec::new(), problem: None }));
    (*st).finding = gobject::g_object_ref(cancellable.cast()).cast();
    let task = gio::g_task_new(null_mut(), cancellable, Some(on_found), null_mut());
    gio::g_task_set_task_data(task, job.cast(), Some(find_job_free));
    gio::g_task_run_in_thread(task, Some(find_thread));
    gobject::g_object_unref(task.cast());
}

unsafe fn find_tasks(app: *mut AppData, choose: bool) {
    let mut tex = null_mut();
    let start = start_dir(app, &mut tex);
    find_tasks_from(app, start, tex, choose, false);
}

/// The header's Run Again button: the task run last, wherever it was
unsafe extern "C" fn run_last(app: *mut AppData) {
    let st = run_state(app);
    let Some(def) = (*st).last.clone() else {
        find_tasks(app, false);
        return;
    };
    let project = gffi::g_strdup((*st).last_project);
    start_run(app, &def, project, false);
    gffi::g_free(project.cast());
}

unsafe extern "C" fn stop_action(app: *mut AppData) {
    task_run_stop(app);
}

fn ensure_actions() {
    task_page_set_actions(Some(run_last), Some(stop_action));
}

/// The focus is in the Build page
unsafe fn in_build_page(app: *mut AppData) -> bool {
    let focus = if (*app).window.is_null() { null_mut() } else { gtk::gtk_window_get_focus((*app).window.cast()) };
    !(*app).build_page.is_null() && !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, (*app).build_page) != 0
}

/// F7: run the task chosen last in the current project, or its default one
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn task_run_again(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    ensure_actions();
    // From the Build page: the task it shows
    if in_build_page(app) {
        run_last(app);
        return;
    }
    find_tasks(app, false);
}

/// F7, then done once the task ends; done is always called once, in the
/// main loop
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn task_run_build_then(app: *mut AppData, done: TaskRunDoneFunc, data: *mut c_void) {
    if app.is_null() {
        return;
    }
    ensure_actions();
    let st = run_state(app);
    tell_pending(app, TASK_RUN_FAILED); // an older wait, replaced
    (*st).then = done;
    (*st).then_data = data;
    if in_build_page(app) && (*st).last.is_some() {
        run_last(app);
        return;
    }
    find_tasks(app, false);
}

/// A .tex file was saved while compiling on save is on: compile its document
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn task_run_latex_saved(app: *mut AppData) {
    if app.is_null() || (*app).latex_saved_path.is_null() {
        return;
    }
    ensure_actions();
    let path = std::mem::replace(&mut (*app).latex_saved_path, null_mut());
    find_tasks_from(app, gffi::g_path_get_dirname(path), path, false, true);
}

/// Shift+F7: choose the task to run among the project's
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn task_run_choose(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    ensure_actions();
    find_tasks(app, true);
}

/// Stop the running task without a word (at exit)
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn task_run_free(app: *mut AppData) {
    if app.is_null() || (*app).task_run.is_null() {
        return;
    }
    let st: *mut TaskRun = (*app).task_run.cast();
    if !(*st).finding.is_null() {
        gio::g_cancellable_cancel((*st).finding);
        gobject::g_object_unref((*st).finding.cast());
    }
    (*st).then = None; // at exit: nobody waits any more
    drop_current(app, true);
    let st = Box::from_raw(st);
    gffi::g_free(st.last_project.cast());
    (*app).task_run = null_mut();
}

//! task_run: finding the project's tasks (on a worker thread), then F7,
//! Shift+F7, Ctrl+F7, Run Again and the other entry points of tasks/task_run.rs

use crate::core::app_types::app_static;
use super::*;

/// What a search for the project's tasks found
#[derive(Default)]
struct Found {
    /// the main document of the .tex file searched from, or None
    tex_root: Option<Vec<u8>>,
    /// the LaTeX tasks among tasks (first)
    n_latex: usize,
    /// the project's folder, or None
    project: Option<Vec<u8>>,
    tasks: Vec<TaskDef>,
    /// what is wrong with its tasks file
    problem: Option<Vec<u8>>,
}

/// A search for the project's tasks
struct FindJob {
    /// the folder searched from
    start: Vec<u8>,
    /// the .tex file of the focused tab, or None
    start_file: Option<Vec<u8>>,
    /// Shift+F7: ask which task
    choose: bool,
    /// start_file was saved: compile it, quietly
    quiet: bool,
}

/// g_ascii_strtoll() in base 10 of text, 0 when it holds no number
fn leading_number(text: &[u8]) -> i64 {
    let start = text.iter().position(|c| !matches!(*c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')).unwrap_or(text.len());
    let text = &text[start..];
    let (negative, digits) = match text.first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let n = digits.iter().take_while(|c| c.is_ascii_digit())
        .fold(0i64, |n, &c| n.saturating_mul(10).saturating_add((c - b'0') as i64));
    if negative { -n } else { n }
}

/// The processors of the remote machine of dir, 0 for this computer's (or
/// when the machine does not say)
fn remote_processors(dir: &[u8]) -> c_uint {
    if !vfs_is_remote(dir) {
        return 0;
    }
    match vfs_exec_bytes(dir, b"nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null", None, None) {
        Ok((out, 0)) => {
            let v = out.map_or(0, |out| leading_number(&out));
            if v > 0 && v < 4096 { v as c_uint } else { 0 }
        }
        _ => 0,
    }
}

/// The search, on a worker thread
fn find_thread(job: &FindJob) -> Found {
    let mut found = Found::default();
    // A .tex file: the tasks of its document first
    found.tex_root = job.start_file.as_deref().and_then(task_latex_root);
    let root = found.tex_root.as_deref().map(cstring);
    let latex = task_latex_tasks(root.as_deref());
    if !job.quiet {
        if let Some(project) = task_detect_project_dir(&job.start) {
            let (tasks, problem) = task_detect(&project, remote_processors(&project));
            found.project = Some(project);
            found.tasks = tasks;
            found.problem = problem;
        }
    }
    if !latex.is_empty() {
        if found.project.is_none() {
            found.project = found.tex_root.as_deref().map(dirname);
        }
        found.n_latex = latex.len();
        found.tasks.splice(0..0, latex);
    }
    found
}

fn found(app: *mut AppData, job: &FindJob, f: Found) {
    run_state(app_static(app)).borrow_mut().finding = None;
    let tasks: &[TaskDef] = &f.tasks;
    if let Some(start_file) = job.start_file.as_deref().filter(|_| f.n_latex == 0 && (job.quiet || tasks.is_empty())) {
        if f.tex_root.is_none() {
            notice(app_static(app), &printf_s(&tr("%s: no main document found (add a “%% !TEX root = main.tex” line)"),
                                  basename(start_file)));
        } else {
            let tell = {
                let rs = run_state(app_static(app));
                let mut st = rs.borrow_mut();
                let tell = !st.told_no_tex || !job.quiet;
                st.told_no_tex |= tell;
                tell
            };
            if tell {
                notice(app_static(app), tr("No LaTeX compiler found: install latexmk (TeX Live) or Tectonic (the Diagnostics tab of the + menu gives the command)").to_bytes());
            }
        }
        return;
    }
    let project = f.project.clone().unwrap_or_default();
    if job.quiet {
        // A save compiles the document: the LaTeX task chosen in the project,
        // else its first; never in place of another task running
        let running = run_state(app_static(app)).borrow().current.as_ref().filter(|c| c.def.tex_root.is_none())
            .map(|c| c.def.label.to_bytes().to_vec());
        if let Some(label) = running {
            notice(app_static(app), &printf_s(&tr("%s is running: the document is compiled with F7 once it ends"), &label));
            return;
        }
        let chosen = run_state(app_static(app)).borrow().chosen.get(&project).cloned();
        let mut def = &tasks[0];
        if chosen.is_some() {
            for t in &tasks[..f.n_latex] {
                if t.tex_root.is_some() && task_def_equal(Some(t), chosen.as_ref()) {
                    def = t;
                }
            }
        }
        start_run(app_static(app), def, &project, true);
        return;
    }
    if let Some(problem) = &f.problem {
        // Said, and the other tasks still offered
        notice(app_static(app), &printf_s(&tr("Tasks file left out: %s"), problem));
        if tasks.is_empty() {
            return;
        }
    }
    if f.project.is_none() || tasks.is_empty() {
        notice(app_static(app), &printf_s(&tr("No build file in %s or above (Makefile, Cargo.toml, package.json, go.mod…)"),
                              &job.start));
        return;
    }
    let chosen = run_state(app_static(app)).borrow().chosen.get(&project).cloned();
    if job.choose {
        let run = |app: *mut AppData, def: &TaskDef, project: &CStr| run_chosen(app_static(app), def, project.to_bytes());
        task_picker_show(app, &cstring(&project), tasks, chosen.as_ref(), run);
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
    start_run(app_static(app), def, &project, false);
}

/// The folder whose project F7 builds: the focused editor tab's file's, else
/// the explorer's; and the tab's file when it is a .tex file
fn start_dir(app: App) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    // SAFETY: the application's data; the focused tab one of its tabs
    unsafe {
        let mut info: FocusInfo = std::mem::zeroed();
        focus_route_get(app.as_raw(), &mut info);
        if info.area == FOCUS_AREA_EDITOR && !info.tab.is_null() && !(*info.tab).is_buffer.get() {
            if let Some(path) = (*info.tab).path.get().as_deref() {
                let tex = path.ends_with(b".tex").then(|| path.to_vec());
                return (Some(dirname(path)), tex);
            }
        }
        (app.base_dir.get(), None)
    }
}

/// Find the tasks from the folder start and the .tex file tex (may be
/// None), then run one or (choose) ask which
fn find_tasks_from(app: App, start: Option<Vec<u8>>, tex: Option<Vec<u8>>, choose: bool, quiet: bool) {
    let Some(start) = start else { return };
    let older = run_state(app).borrow_mut().finding.take();
    if let Some(older) = older {
        older.cancel();
    }
    let cancellable = gio::Cancellable::new();
    run_state(app).borrow_mut().finding = Some(cancellable.clone());
    let job = std::sync::Arc::new(FindJob { start, start_file: tex, choose, quiet });
    let worker_job = job.clone();
    let handle = gio::spawn_blocking(move || find_thread(&worker_job));
    glib::MainContext::default().spawn_local(async move {
        let result = handle.await;
        if cancellable.is_cancelled() {
            return; // another search, or at exit
        }
        if let Ok(f) = result {
            found(app.as_raw(), &job, f);
        }
        // No run started for the one waiting (task_run_build_then()): no task
        if !job.choose && !job.quiet {
            tell_pending(app, TASK_RUN_NO_TASK);
        }
    });
}

fn find_tasks(app: App, choose: bool) {
    let (start, tex) = start_dir(app);
    find_tasks_from(app, start, tex, choose, false);
}

/// The header's Run Again button: the task run last, wherever it was
fn run_last(app: App) {
    let (last, project) = {
        let rs = run_state(app);
        let st = rs.borrow();
        (st.last.clone(), st.last_project.clone().unwrap_or_default())
    };
    match last {
        Some(def) => start_run(app, &def, &project, false),
        None => find_tasks(app, false),
    }
}

fn stop_action(app: App) {
    // SAFETY: the application's data
    unsafe { task_run_stop(app.as_raw()) };
}

fn ensure_actions() {
    task_page_set_actions(Some(|app| run_last(app_static(app))), Some(|app| stop_action(app_static(app))));
}

/// The focus is in the Build page
fn in_build_page(app: App) -> bool {
    // SAFETY: the application's data, its widgets NULL or live
    let (window, page) = { (app.window.ptr(), app.build_page.ptr()) };
    if window.is_null() || page.is_null() {
        return false;
    }
    // SAFETY: live widgets of the application (plain references)
    let (window, page): (Widget, Widget) = unsafe {
        (glib::translate::from_glib_none(window.cast::<gtk4::ffi::GtkWidget>()), glib::translate::from_glib_none(page))
    };
    let focus = window.downcast_ref::<gtk4::Window>().and_then(GtkWindowExt::focus);
    focus.is_some_and(|f| f.is_ancestor(&page))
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
    if in_build_page(app_static(app)) {
        run_last(app_static(app));
        return;
    }
    find_tasks(app_static(app), false);
}

/// F7, then done once the task ends; done is always called once, in the
/// main loop
///
/// # Safety
/// `app` is NULL or the application's data; `done` takes data.
pub unsafe extern "C" fn task_run_build_then(app: *mut AppData, done: TaskRunDoneFunc, data: *mut c_void) {
    if app.is_null() {
        return;
    }
    ensure_actions();
    tell_pending(app_static(app), TASK_RUN_FAILED); // an older wait, replaced
    let has_last = {
        let rs = run_state(app_static(app));
        let mut st = rs.borrow_mut();
        st.then = done;
        st.then_data = data;
        st.last.is_some()
    };
    if in_build_page(app_static(app)) && has_last {
        run_last(app_static(app));
        return;
    }
    find_tasks(app_static(app), false);
}

/// A .tex file was saved while compiling on save is on: compile its document
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn task_run_latex_saved(app: *mut AppData) {
    if app.is_null() || !(*app).latex_saved_path.is_set() {
        return;
    }
    ensure_actions();
    let Some(path) = (*app).latex_saved_path.take() else { return };
    find_tasks_from(app_static(app), Some(dirname(&path)), Some(path), false, true);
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
    find_tasks(app_static(app), true);
}

/// Stop the running task without a word (at exit)
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn task_run_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    if !has_state(app) {
        return;
    }
    let finding = {
        let rs = run_state(app_static(app));
        let mut st = rs.borrow_mut();
        st.then = None; // at exit: nobody waits any more
        st.finding.take()
    };
    if let Some(finding) = finding {
        finding.cancel();
    }
    drop_current(app_static(app), true);
    drop(app_static(app).ext.take::<RefCell<TaskRun>>());
}

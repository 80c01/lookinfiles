//! task_latex: the LaTeX tasks of a .tex file.

use crate::support::{borrowed, cstr, owned, tmp_dir, Suite};
use glib::ffi::{g_ptr_array_unref, GPtrArray};
use lookin::tasks::task_def::TaskDef;
use lookin::tasks::task_latex::{task_latex_output, task_latex_root, task_latex_tasks};
use std::cell::RefCell;
use std::ffi::c_char;
use std::path::PathBuf;
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "task_latex",
    display: false,
    cases: &[("root", root), ("tasks", tasks)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static TMP: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    TMP.set(Some(tmp_dir("task-latex-XXXXXX")));
}

fn fini() {
    if let Some(tmp) = TMP.take() {
        let _ = std::fs::remove_dir_all(tmp);
    }
}

fn tmp() -> PathBuf {
    TMP.with_borrow(|t| t.clone().unwrap())
}

fn put(rel: &str, text: &str) -> String {
    let path = tmp().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path.to_str().unwrap().to_string()
}

fn latex_root(path: &str) -> Option<String> {
    let p = cstr(path);
    // SAFETY: a C string; the result is handed over
    unsafe { owned(task_latex_root(p.as_ptr())) }
}

fn root() {
    let main_tex = put("thesis/main.tex", "\\documentclass{book}\n\\begin{document}\n\\include{chapters/one}\n\\end{document}\n");
    let one = put("thesis/chapters/one.tex", "\\chapter{One}\n");
    let magic = put("thesis/appendix.tex", "% !TEX root = main.tex\n\\section{A}\n");
    let lonely = put("other/notes.tex", "just text\n");

    assert_eq!(latex_root(&main_tex).as_deref(), Some(main_tex.as_str()));
    // A chapter: the document of the folder above that includes it
    assert_eq!(latex_root(&one).as_deref(), Some(main_tex.as_str()));
    assert_eq!(latex_root(&magic).as_deref(), Some(main_tex.as_str()));
    assert_eq!(latex_root(&lonely), None);
    assert_eq!(latex_root("/no/such/file.tex"), None);
    assert_eq!(latex_root(tmp().to_str().unwrap()), None); // not a .tex file

    let m = cstr(&main_tex);
    // SAFETY: C strings; the result is handed over
    let pdf = unsafe { owned(task_latex_output(m.as_ptr(), c".pdf".as_ptr())) };
    let want = tmp().join("thesis").join("main.pdf");
    assert_eq!(pdf.as_deref(), want.to_str());
}

fn task(tasks: *mut GPtrArray, i: usize) -> &'static TaskDef {
    // SAFETY: i < len; the task lives until the array is freed (the case
    // stops using it before)
    unsafe { &*(*(*tasks).pdata.add(i) as *const TaskDef) }
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: a string of a live task
    unsafe { borrowed(p) }
}

fn arg(def: &TaskDef, i: usize) -> Option<&'static str> {
    // SAFETY: argv has more than i items
    text(unsafe { *def.argv.add(i) })
}

fn tasks() {
    let main_tex = put("x/main.tex", "\\documentclass{article}\n\\usepackage{fontspec}\n");
    let m = cstr(&main_tex);
    // SAFETY: a C string; the array is freed at the end
    let tasks = unsafe { task_latex_tasks(m.as_ptr()) }.cast::<GPtrArray>();
    // SAFETY: a live array
    let len = unsafe { (*tasks).len };
    if glib::find_program_in_path("latexmk").is_some() {
        assert_eq!(len, 2);
        let build = task(tasks, 0);
        assert_eq!(text(build.label), Some("latexmk main.tex"));
        assert_eq!(arg(build, 0), Some("latexmk"));
        assert_eq!(arg(build, 1), Some("-pdfxe")); // fontspec needs XeLaTeX
        // SAFETY: argv is NULL-terminated
        assert!(unsafe { glib::ffi::g_strv_contains(build.argv as *const *const c_char, c"-synctex=1".as_ptr()) } != 0);
        assert_eq!(text(build.tex_root), Some(main_tex.as_str()));
        let dir = std::path::Path::new(&main_tex).parent().unwrap().to_str().unwrap().to_string();
        assert_eq!(text(build.dir), Some(dir.as_str()));
        let clean = task(tasks, 1);
        assert_eq!(text(clean.label), Some("latexmk -C main.tex"));
        assert!(clean.tex_root.is_null());
    } else {
        // Tectonic or an engine, or nothing installed
        assert!(len <= 1);
        if len == 1 {
            assert_eq!(text(task(tasks, 0).tex_root), Some(main_tex.as_str()));
        }
    }
    // SAFETY: the array returned
    unsafe { g_ptr_array_unref(tasks) };
    // SAFETY: NULL is allowed
    let tasks = unsafe { task_latex_tasks(null()) }.cast::<GPtrArray>();
    // SAFETY: a live array
    assert_eq!(unsafe { (*tasks).len }, 0);
    // SAFETY: the array returned
    unsafe { g_ptr_array_unref(tasks) };
}

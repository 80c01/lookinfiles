//! task_latex: the LaTeX tasks of a .tex file.

use crate::support::utf8::AsUtf8;
use crate::support::{tmp_dir, Suite};
use lookin::tasks::task_def::TaskDef;
use lookin::tasks::task_latex::{task_latex_output, task_latex_root, task_latex_tasks};
use std::cell::RefCell;
use std::path::PathBuf;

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
    task_latex_root(path.as_bytes()).map(|r| String::from_utf8(r).unwrap())
}

fn root() {
    let main_tex =
        put("thesis/main.tex", "\\documentclass{book}\n\\begin{document}\n\\include{chapters/one}\n\\end{document}\n");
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

    let pdf = String::from_utf8(task_latex_output(main_tex.as_bytes(), b".pdf")).ok();
    let want = tmp().join("thesis").join("main.pdf");
    assert_eq!(pdf.as_deref(), want.to_str());
}

fn task(tasks: &[TaskDef], i: usize) -> &TaskDef {
    &tasks[i]
}

fn text<T: AsUtf8 + ?Sized>(p: &T) -> Option<&str> {
    p.as_utf8()
}

fn arg(def: &TaskDef, i: usize) -> Option<&str> {
    def.argv.get(i).and_then(|a| std::str::from_utf8(a).ok())
}

fn tasks() {
    let main_tex = put("x/main.tex", "\\documentclass{article}\n\\usepackage{fontspec}\n");
    let tasks = task_latex_tasks(Some(main_tex.as_bytes()));
    let len = tasks.len();
    if glib::find_program_in_path("latexmk").is_some() {
        assert_eq!(len, 2);
        let build = task(&tasks, 0);
        assert_eq!(text(&build.label), Some("latexmk main.tex"));
        assert_eq!(arg(build, 0), Some("latexmk"));
        assert_eq!(arg(build, 1), Some("-pdfxe")); // fontspec needs XeLaTeX
        assert!(build.argv.iter().any(|a| a == b"-synctex=1"));
        assert_eq!(build.tex_root.as_deref().and_then(text), Some(main_tex.as_str()));
        let dir = std::path::Path::new(&main_tex).parent().unwrap().to_str().unwrap().to_string();
        assert_eq!(text(&build.dir), Some(dir.as_str()));
        let clean = task(&tasks, 1);
        assert_eq!(text(&clean.label), Some("latexmk -C main.tex"));
        assert!(clean.tex_root.is_none());
        assert!(build.without_rc.is_none() && clean.without_rc.is_none());
        // Never an option, whatever the name of the file
        assert_eq!(build.argv.last().and_then(text), Some("./main.tex"));
        let odd = put("x/-pdflatex=touch x;.tex", "\\documentclass{article}\n");
        let odd = task_latex_tasks(Some(odd.as_bytes()));
        assert_eq!(odd[0].argv.last().and_then(text), Some("./-pdflatex=touch x;.tex"));
        // The latexmkrc of the project, and the command without it
        let rc = put("rc/main.tex", "\\documentclass{article}\n");
        put("rc/.latexmkrc", "$pdf_mode = 4;\n");
        for def in task_latex_tasks(Some(rc.as_bytes())) {
            let without = def.without_rc.expect("a command without it");
            assert!(!def.argv.iter().any(|a| a == b"-norc") && without[1] == b"-norc");
        }
    } else {
        // Tectonic or an engine, or nothing installed
        assert!(len <= 1);
        if len == 1 {
            assert_eq!(task(&tasks, 0).tex_root.as_deref().and_then(text), Some(main_tex.as_str()));
        }
    }
    assert_eq!(task_latex_tasks(None).len(), 0);
}
